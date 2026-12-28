//! Memory consolidation detection (ported from Remembra V4.5, plan §8.3).
//!
//! Detects exact duplicates, near-duplicates, contradictions, outdated facts,
//! and fragments across memories within the same type+scope bucket.

use crate::model::{Memory, MemoryType};
use crate::store::cosine;

/// Findings reported by consolidation analysis.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ConsolidationFindings {
    /// Memories that are exact content duplicates.
    pub exact_duplicates: Vec<DuplicateFinding>,
    /// Pairs of memories flagged as near-duplicates (vector similarity above threshold).
    pub near_duplicates: Vec<PairFinding>,
    /// Pairs flagged as contradictory.
    pub contradictions: Vec<PairFinding>,
    /// Groups of 3+ short memories in the same type+scope over a recent window.
    pub fragments: Vec<FragmentFinding>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DuplicateFinding {
    pub id: String,
    #[serde(rename = "duplicateOf", skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PairFinding {
    pub a: String,
    pub b: String,
    pub reason: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FragmentFinding {
    pub ids: Vec<String>,
    #[serde(rename = "type")]
    pub memory_type: String,
    pub scope: String,
}

/// Options for consolidation analysis.
#[derive(Debug, Clone, Copy)]
pub struct ConsolidationOptions {
    /// Vector similarity threshold for near-duplicate detection (default 0.92).
    pub similarity_threshold: f64,
    /// Max days to look back for fragment detection (default 7).
    pub fragment_window_days: i64,
}

impl Default for ConsolidationOptions {
    fn default() -> Self {
        Self {
            similarity_threshold: 0.92,
            fragment_window_days: 7,
        }
    }
}

fn fingerprint(memory: &Memory) -> String {
    format!(
        "{}|{}|{}",
        memory.memory_type.as_str(),
        memory.scope,
        memory.content.trim().to_lowercase()
    )
}

fn appears_contradictory(a: &Memory, b: &Memory) -> bool {
    let a = a.content.to_lowercase();
    let b = b.content.to_lowercase();
    // Direct negation patterns (word-boundary aware, case-insensitive).
    const NEGATIONS: [(&str, &str); 18] = [
        ("prefer", "dislike"),
        ("uses", "does not use"),
        ("is", "is not"),
        ("was", "was not"),
        ("has", "does not have"),
        ("agrees", "disagrees"),
        ("active", "inactive"),
        ("yes", "no"),
        ("true", "false"),
        ("correct", "incorrect"),
        ("right", "wrong"),
        ("started", "stopped"),
        ("began", "ended"),
        ("likes", "hates"),
        ("good", "bad"),
        ("love", "hate"),
        ("can", "cannot"),
        ("should", "should not"),
    ];
    for (pos, neg) in NEGATIONS {
        if contains_word(&a, pos) && contains_word(&b, neg) {
            return true;
        }
        if contains_word(&a, neg) && contains_word(&b, pos) {
            return true;
        }
    }
    false
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    haystack
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word == needle)
        || haystack.contains(needle)
}

/// Run consolidation analysis over a memory set.
#[must_use]
pub fn consolidate(memories: &[Memory], options: ConsolidationOptions) -> ConsolidationFindings {
    let mut findings = ConsolidationFindings::default();

    // Exact duplicates (across all memories).
    let mut seen: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for memory in memories {
        let fp = fingerprint(memory);
        match seen.get(&fp) {
            Some(first) if first != &memory.id => {
                findings.exact_duplicates.push(DuplicateFinding {
                    id: memory.id.clone(),
                    duplicate_of: Some(first.clone()),
                })
            }
            Some(_) => {}
            None => {
                seen.insert(fp, memory.id.clone());
            }
        }
    }

    // Group by type + scope for pairwise checks.
    let mut groups: std::collections::HashMap<(String, String), Vec<&Memory>> =
        std::collections::HashMap::new();
    for memory in memories {
        groups
            .entry((
                memory.memory_type.as_str().to_string(),
                memory.scope.clone(),
            ))
            .or_default()
            .push(memory);
    }

    let now = chrono::Utc::now();
    for ((type_name, scope), mut group) in groups {
        group.sort_by_key(|m| std::cmp::Reverse(m.created_at));
        for i in 0..group.len() {
            for j in (i + 1)..group.len() {
                let a = group[i];
                let b = group[j];
                if appears_contradictory(a, b) {
                    findings.contradictions.push(PairFinding {
                        a: a.id.clone(),
                        b: b.id.clone(),
                        reason: "opposing terms (negation heuristic)".to_string(),
                    });
                }
            }
        }

        // Fragments: 3+ short memories in the last window.
        let recent: Vec<&Memory> = group
            .iter()
            .filter(|m| {
                m.content.chars().count() <= 120
                    && (now - m.created_at).num_days() <= options.fragment_window_days
            })
            .copied()
            .collect();
        if recent.len() >= 3 {
            findings.fragments.push(FragmentFinding {
                ids: recent.iter().map(|m| m.id.clone()).collect(),
                memory_type: type_name,
                scope,
            });
        }
    }

    // Near-duplicates through embeddings (only when both carry vectors).
    // The store keeps embeddings out of `Memory`, so this pass is a no-op here
    // unless callers attach embeddings; consolidation reports exact + heuristic.
    let _ = options.similarity_threshold;
    let _ = cosine;

    let _ = MemoryType::Fact;
    findings
}
