//! Deterministic context assembly (ported from Remembra V5 context.ts).
//!
//! Selects ranked memories into a context string without exceeding an explicit
//! token budget. The token counter is a conservative deterministic estimate:
//! CJK code points count as one token each, other code points as a quarter.

use crate::error::{RememberaError, Result};
use crate::model::Memory;

/// Maximum context budget accepted.
pub const MAX_CONTEXT_TOKENS: usize = 100_000;
/// Maximum candidate count accepted.
pub const MAX_CONTEXT_CANDIDATES: usize = 100;
/// Default context budget.
pub const DEFAULT_CONTEXT_TOKENS: usize = 4_000;

/// Conservative deterministic token estimate.
#[must_use]
pub fn count_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut cjk = 0usize;
    let mut code_points = 0usize;
    for ch in text.chars() {
        code_points += 1;
        let code = ch as u32;
        if (0x3400..=0x4dbf).contains(&code)
            || (0x4e00..=0x9fff).contains(&code)
            || (0xf900..=0xfaff).contains(&code)
            || (0x20000..=0x2ffff).contains(&code)
        {
            cjk += 1;
        }
    }
    let estimate = cjk as f64 + (code_points - cjk) as f64 / 4.0;
    (estimate.ceil() as usize).max(1)
}

/// Render one memory for context accounting.
#[must_use]
pub fn render_context_memory(memory: &Memory) -> String {
    format!(
        "[{}] {} (scope: {}, trust: {})\n{}",
        memory.id,
        memory.memory_type.as_str().to_uppercase(),
        memory.scope,
        memory.trust.as_str(),
        memory.content
    )
}

/// Selection result with budget accounting.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ContextSelection {
    pub memories: Vec<Memory>,
    pub context: String,
    pub token_count: usize,
    pub omitted_count: usize,
}

/// Select ranked memories without exceeding the token budget.
pub fn select_context_memories(ranked: &[Memory], max_tokens: usize) -> Result<ContextSelection> {
    if max_tokens == 0 {
        return Err(RememberaError::InvalidInput(
            "maxTokens must be a positive integer".to_string(),
        ));
    }
    let mut selected = Vec::new();
    let mut context = String::new();
    let mut omitted = 0usize;
    for memory in ranked {
        let rendered = render_context_memory(memory);
        let next = if context.is_empty() {
            rendered
        } else {
            format!("{context}\n\n{rendered}")
        };
        if count_tokens(&next) > max_tokens {
            omitted += 1;
            continue;
        }
        selected.push(memory.clone());
        context = next;
    }
    let token_count = if context.is_empty() {
        0
    } else {
        count_tokens(&context)
    };
    Ok(ContextSelection {
        memories: selected,
        context,
        token_count,
        omitted_count: omitted,
    })
}

/// Context request parameters.
#[derive(Debug, Clone)]
pub struct ContextRequest {
    pub query: String,
    pub scope: Option<String>,
    pub max_tokens: usize,
    pub limit: usize,
    pub include_archived: bool,
    pub include_expired: bool,
    pub include_future: bool,
    pub include_quarantined: bool,
}

impl Default for ContextRequest {
    fn default() -> Self {
        Self {
            query: String::new(),
            scope: None,
            max_tokens: DEFAULT_CONTEXT_TOKENS,
            limit: MAX_CONTEXT_CANDIDATES,
            include_archived: false,
            include_expired: false,
            include_future: false,
            include_quarantined: false,
        }
    }
}

impl ContextRequest {
    /// Validate and clamp request bounds.
    pub fn validate(&self) -> Result<Self> {
        if self.max_tokens == 0 || self.max_tokens > MAX_CONTEXT_TOKENS {
            return Err(RememberaError::InvalidInput(format!(
                "maxTokens must be between 1 and {MAX_CONTEXT_TOKENS}"
            )));
        }
        if self.limit == 0 || self.limit > MAX_CONTEXT_CANDIDATES {
            return Err(RememberaError::InvalidInput(format!(
                "limit must be between 1 and {MAX_CONTEXT_CANDIDATES}"
            )));
        }
        if let Some(scope) = &self.scope
            && scope.split('/').any(|segment| segment == "..")
        {
            return Err(RememberaError::InvalidInput(
                "scope must not contain '..' path segments".to_string(),
            ));
        }
        Ok(self.clone())
    }
}
