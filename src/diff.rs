//! Line-level unified diff used by memory history (ported from Remembra's diff.ts).

/// Produce a compact line-level unified diff between two texts.
#[must_use]
pub fn unified_diff(prev: &str, next: &str, from_label: &str, to_label: &str) -> String {
    if prev == next {
        return String::new();
    }
    let old: Vec<&str> = prev.lines().collect();
    let new: Vec<&str> = next.lines().collect();

    // LCS table (line-level) for a stable minimal diff.
    let n = old.len();
    let m = new.len();
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old[i] == new[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }

    let mut ops: Vec<(char, &str)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if old[i] == new[j] {
            ops.push((' ', old[i]));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            ops.push(('-', old[i]));
            i += 1;
        } else {
            ops.push(('+', new[j]));
            j += 1;
        }
    }
    while i < n {
        ops.push(('-', old[i]));
        i += 1;
    }
    while j < m {
        ops.push(('+', new[j]));
        j += 1;
    }

    let mut out = String::new();
    out.push_str(&format!("--- {from_label}\n+++ {to_label}\n"));
    // Group into hunks with a small context window.
    let context = 3usize;
    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, (tag, _))| *tag != ' ')
        .map(|(idx, _)| idx)
        .collect();
    if changed.is_empty() {
        return String::new();
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for &idx in &changed {
        let start = idx.saturating_sub(context);
        let end = (idx + context + 1).min(ops.len());
        match ranges.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => ranges.push((start, end)),
        }
    }
    for (start, end) in ranges {
        let old_start = ops[..start].iter().filter(|(t, _)| *t != '+').count() + 1;
        let new_start = ops[..start].iter().filter(|(t, _)| *t != '-').count() + 1;
        out.push_str(&format!("@@ -{old_start} +{new_start} @@\n"));
        for (tag, line) in &ops[start..end] {
            out.push(*tag);
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}
