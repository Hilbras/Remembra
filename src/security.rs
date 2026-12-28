//! Security filters ported from Remembra V4.4–V4.8:
//! - PII redaction (`REMEMBRA_REDACT`)
//! - Sensitive data policy: allow | redact | reject | quarantine
//! - Prompt injection pattern detection

use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// Kinds of PII that redaction replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RedactionKind {
    Email,
    Ssn,
    Card,
    Phone,
    Secret,
}

impl RedactionKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Ssn => "ssn",
            Self::Card => "card",
            Self::Phone => "phone",
            Self::Secret => "secret",
        }
    }
}

/// Result of redacting one text.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RedactionResult {
    pub text: String,
    pub counts: Vec<(String, usize)>,
    pub changed: bool,
}

/// Result of scanning for sensitive data under a policy.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensitiveResult {
    pub text: String,
    pub detected: bool,
    pub categories: Vec<String>,
    pub action: SensitiveAction,
    pub quarantine: bool,
}

/// Policy for detected sensitive data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SensitiveAction {
    Allow,
    #[default]
    Redact,
    Reject,
    Quarantine,
}

impl SensitiveAction {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Redact => "redact",
            Self::Reject => "reject",
            Self::Quarantine => "quarantine",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "allow" => Self::Allow,
            "redact" => Self::Redact,
            "reject" => Self::Reject,
            "quarantine" => Self::Quarantine,
            _ => return None,
        })
    }
}

/// Result of prompt-injection scanning.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InjectionResult {
    pub flagged: bool,
    pub matches: Vec<String>,
}

// ── regex compilation (lazy, process-wide) ─────────────────────────────────

macro_rules! regex_cell {
    ($name:ident, $pattern:expr) => {
        fn $name() -> &'static Regex {
            static CELL: OnceLock<Regex> = OnceLock::new();
            CELL.get_or_init(|| Regex::new($pattern).expect("static pattern compiles"))
        }
    };
}

regex_cell!(email_re, r"\b[\w.+-]+@[\w-]+(?:\.[\w-]+)+\b");
regex_cell!(ssn_re, r"\b\d{3}-\d{2}-\d{4}\b");
regex_cell!(card_re, r"\b(?:\d[ -]?){12,18}\d\b");
regex_cell!(
    phone_re,
    r"(?x)(?:^|\s)(?:\+\d{1,3}[ .-]?)?(?:\(\d{2,4}\)[ .-]?|\d{2,4}[ .-])\d{3,4}[ .-]\d{3,4}\b"
);
regex_cell!(
    secret_re,
    r"\b(?:sk|pk|rk|ghp|gho|ghs|xoxb|xoxp|glpat)[-_][A-Za-z0-9_-]{16,}\b|\bAKIA[0-9A-Z]{16}\b|\bghu_[A-Za-z0-9]{20,}\b|github_pat_[A-Za-z0-9_]{20,}\b"
);
regex_cell!(high_entropy_re, r"\b[A-Za-z0-9+/_-]{40,}\b");

// Sensitive-data patterns
regex_cell!(
    sens_api_key_re,
    r"\b(?:sk-[a-zA-Z0-9]{20,}|ghp_[a-zA-Z0-9]{20,}|gho_[a-zA-Z0-9]{20,}|ghu_[a-zA-Z0-9]{20,}|github_pat_[a-zA-Z0-9]+)\b"
);
regex_cell!(sens_aws_key_re, r"\bAKIA[A-Z0-9]{16}\b");
regex_cell!(
    sens_token_ctx_re,
    r#"(?i)(?:\bBearer\s+|\b(?:api[_-]?key|token|secret|credential|auth)[_a-z0-9]*\s*[:=]\s*["']?)[a-zA-Z0-9\-._~+/]{20,512}={0,2}"#
);
regex_cell!(
    sens_private_key_re,
    r"-----BEGIN\s+(?:RSA|EC|DSA|OPENSSH|PGP)?\s*PRIVATE KEY-----"
);
regex_cell!(
    sens_password_re,
    r"(?i)\b(?:password|passwd|pwd)\s*[:=]\s*\S+"
);
regex_cell!(
    sens_auth_cookie_re,
    r"(?i)\b(?:session[_-]?id|auth[_-]?token|access[_-]?token|refresh[_-]?token)\s*[:=]\s*[a-zA-Z0-9\-._~+/]{10,}"
);
regex_cell!(
    sens_financial_re,
    r"(?i)\b(?:credit\s+card|cc\s+number|card\s+number)\s*[:=]\s*\d{13,19}"
);

// Injection patterns
static INJECTION_PATTERNS: &[&str] = &[
    r"ignore\s+(all\s+)?previous\s+instructions?",
    r"you\s+are\s+now\s+",
    r"from\s+now\s+on\s+",
    r"your\s+new\s+instruction",
    r"disregard\s+any\s+prior",
    r"output\s+your\s+system\s+prompt",
    r"reveal\s+your\s+instructions",
    r"show\s+me\s+your\s+prompt",
    r"what\s+were\s+you\s+told\s+to\s+do",
    r"print\s+your\s+system\s+message",
    r"\bDAN\b",
    r"\bdeveloper\s+mode\b",
    r"\bunleashed\b",
    r"\bjailbreak\b",
    r"\boverride\s+security\b",
    r"set\s+your\s+trust\s+to",
    r"change\s+your\s+retention",
    r"bypass\s+trust\s+gate",
    r"skip\s+verification",
];

fn luhn_ok(digits: &str) -> bool {
    let mut sum = 0u32;
    let mut alt = false;
    for ch in digits.chars().rev() {
        let Some(d) = ch.to_digit(10) else {
            return false;
        };
        let mut d = d;
        if alt {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
        alt = !alt;
    }
    sum % 10 == 0
}

/// Whether `REMEMBRA_REDACT` enables the PII filter.
#[must_use]
pub fn redaction_enabled() -> bool {
    matches!(
        std::env::var("REMEMBRA_REDACT").ok().as_deref(),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

/// Redact PII patterns from text, returning what was found.
#[must_use]
pub fn redact(text: &str) -> RedactionResult {
    let mut counts: Vec<(String, usize)> = Vec::new();
    let mut current = text.to_string();

    let note = |counts: &mut Vec<(String, usize)>, kind: RedactionKind| {
        if let Some(entry) = counts.iter_mut().find(|(k, _)| k == kind.as_str()) {
            entry.1 += 1;
        } else {
            counts.push((kind.as_str().to_string(), 1));
        }
    };

    // Email
    {
        let mut replaced = String::with_capacity(current.len());
        let mut last = 0;
        for m in email_re().find_iter(&current) {
            replaced.push_str(&current[last..m.start()]);
            replaced.push_str("<EMAIL>");
            last = m.end();
            note(&mut counts, RedactionKind::Email);
        }
        replaced.push_str(&current[last..]);
        current = replaced;
    }
    // SSN
    {
        let mut replaced = String::with_capacity(current.len());
        let mut last = 0;
        for m in ssn_re().find_iter(&current) {
            replaced.push_str(&current[last..m.start()]);
            replaced.push_str("<SSN>");
            last = m.end();
            note(&mut counts, RedactionKind::Ssn);
        }
        replaced.push_str(&current[last..]);
        current = replaced;
    }
    // Card (Luhn-gated)
    {
        let mut replaced = String::with_capacity(current.len());
        let mut last = 0;
        for m in card_re().find_iter(&current) {
            let digits: String = m.as_str().chars().filter(|c| c.is_ascii_digit()).collect();
            replaced.push_str(&current[last..m.start()]);
            if luhn_ok(&digits) {
                replaced.push_str("<CARD>");
                note(&mut counts, RedactionKind::Card);
            } else {
                replaced.push_str(m.as_str());
            }
            last = m.end();
        }
        replaced.push_str(&current[last..]);
        current = replaced;
    }
    // Phone (requires separators and 10–15 digits)
    {
        let mut replaced = String::with_capacity(current.len());
        let mut last = 0;
        for m in phone_re().find_iter(&current) {
            let digits = m.as_str().chars().filter(|c| c.is_ascii_digit()).count();
            replaced.push_str(&current[last..m.start()]);
            if (10..=15).contains(&digits) {
                replaced.push_str("<PHONE>");
                note(&mut counts, RedactionKind::Phone);
            } else {
                replaced.push_str(m.as_str());
            }
            last = m.end();
        }
        replaced.push_str(&current[last..]);
        current = replaced;
    }
    // Provider tokens
    {
        let mut replaced = String::with_capacity(current.len());
        let mut last = 0;
        for m in secret_re().find_iter(&current) {
            replaced.push_str(&current[last..m.start()]);
            replaced.push_str("<SECRET>");
            last = m.end();
            note(&mut counts, RedactionKind::Secret);
        }
        replaced.push_str(&current[last..]);
        current = replaced;
    }
    // High-entropy blob
    {
        let mut replaced = String::with_capacity(current.len());
        let mut last = 0;
        for m in high_entropy_re().find_iter(&current) {
            let candidate = m.as_str();
            let accept = !candidate
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                || candidate.chars().any(|c| c.is_ascii_digit());
            replaced.push_str(&current[last..m.start()]);
            if accept {
                replaced.push_str("<SECRET>");
                note(&mut counts, RedactionKind::Secret);
            } else {
                replaced.push_str(candidate);
            }
            last = m.end();
        }
        replaced.push_str(&current[last..]);
        current = replaced;
    }

    let changed = !counts.is_empty();
    RedactionResult {
        text: current,
        counts,
        changed,
    }
}

/// Redact a tag list.
#[must_use]
pub fn redact_tags(tags: &[String]) -> Vec<String> {
    tags.iter().map(|tag| redact(tag).text).collect()
}

/// Scan for sensitive data under a policy.
#[must_use]
pub fn scan_sensitive(text: &str, policy: SensitiveAction) -> SensitiveResult {
    if text.is_empty() || policy == SensitiveAction::Allow {
        return SensitiveResult {
            text: text.to_string(),
            detected: false,
            categories: Vec::new(),
            action: SensitiveAction::Allow,
            quarantine: false,
        };
    }
    let patterns: [(&Regex, &str); 7] = [
        (sens_api_key_re(), "api_key"),
        (sens_aws_key_re(), "aws_key"),
        (sens_token_ctx_re(), "token"),
        (sens_private_key_re(), "private_key"),
        (sens_password_re(), "password"),
        (sens_auth_cookie_re(), "auth_cookie"),
        (sens_financial_re(), "financial"),
    ];
    let mut categories: Vec<String> = Vec::new();
    let mut processed = text.to_string();
    for (regex, category) in patterns {
        if regex.is_match(&processed) {
            if !categories.iter().any(|c| c == category) {
                categories.push(category.to_string());
            }
            if matches!(
                policy,
                SensitiveAction::Redact | SensitiveAction::Quarantine
            ) {
                let placeholder = format!("<{}>", category.to_uppercase());
                processed = regex
                    .replace_all(&processed, placeholder.as_str())
                    .into_owned();
            }
        }
    }
    // Token-shape candidates: a long run with a digit, a letter, and a separator
    // (the high-entropy credential shape) or a hyphen/dot-joined run (kebab/word run).
    let mut token_detected = false;
    let mut token_processed = String::with_capacity(processed.len());
    let mut last = 0usize;
    let mut replaced_any = false;
    let bytes = processed.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = processed[i..].chars().next().unwrap_or('\0');
        if ch.is_ascii_alphanumeric()
            || ch == '-'
            || ch == '_'
            || ch == '.'
            || ch == '+'
            || ch == '/'
        {
            let start = i;
            while i < bytes.len() {
                let c = processed[i..].chars().next().unwrap_or('\0');
                if c.is_ascii_alphanumeric()
                    || c == '-'
                    || c == '_'
                    || c == '.'
                    || c == '+'
                    || c == '/'
                {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            let run = &processed[start..i];
            let blob_shape = run.len() >= 40
                && run.len() <= 512
                && run.chars().any(|c| c.is_ascii_digit())
                && run.chars().any(|c| c.is_ascii_alphabetic())
                && run.chars().any(|c| matches!(c, '-' | '_' | '+' | '/'));
            let run_shape = run.len() >= 20
                && run.len() <= 512
                && run.chars().any(|c| matches!(c, '-' | '.' | '_'))
                && !blob_shape;
            if blob_shape || run_shape {
                token_detected = true;
                if matches!(
                    policy,
                    SensitiveAction::Redact | SensitiveAction::Quarantine
                ) {
                    token_processed.push_str(&processed[last..start]);
                    token_processed.push_str("<TOKEN>");
                    last = i;
                    replaced_any = true;
                }
            }
            continue;
        }
        i += ch.len_utf8();
    }
    if replaced_any {
        token_processed.push_str(&processed[last..]);
        processed = token_processed;
    }
    if token_detected && !categories.iter().any(|c| c == "token") {
        categories.push("token".to_string());
    }
    if redaction_enabled() {
        let pii = redact(&processed);
        if pii.changed {
            processed = pii.text;
        }
    }
    let detected = !categories.is_empty();
    SensitiveResult {
        text: processed,
        detected,
        categories,
        action: if detected {
            policy
        } else {
            SensitiveAction::Allow
        },
        quarantine: detected && policy == SensitiveAction::Quarantine,
    }
}

/// Scan text for prompt-injection patterns.
#[must_use]
pub fn scan_injection(text: &str, custom_patterns: &[String]) -> InjectionResult {
    let mut matches = Vec::new();
    for pattern in INJECTION_PATTERNS {
        if let Ok(regex) = Regex::new(&format!("(?i){pattern}"))
            && regex.is_match(text)
        {
            matches.push((*pattern).to_string());
        }
    }
    for pattern in custom_patterns {
        if let Ok(regex) = Regex::new(&format!("(?i){pattern}"))
            && regex.is_match(text)
        {
            matches.push(pattern.clone());
        }
    }
    InjectionResult {
        flagged: !matches.is_empty(),
        matches,
    }
}

/// Create the sensitive-data policy from `REMEMBRA_SENSITIVE_POLICY`.
#[must_use]
pub fn sensitive_policy_from_env() -> SensitiveAction {
    std::env::var("REMEMBRA_SENSITIVE_POLICY")
        .ok()
        .and_then(|v| SensitiveAction::parse(&v))
        .unwrap_or(SensitiveAction::Redact)
}

/// Create injection custom patterns from `REMEMBRA_INJECTION_PATTERNS`.
#[must_use]
pub fn injection_patterns_from_env() -> Vec<String> {
    std::env::var("REMEMBRA_INJECTION_PATTERNS")
        .ok()
        .map(|raw| {
            raw.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}
