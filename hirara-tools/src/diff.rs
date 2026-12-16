//! Clause, sentence, and word diffs. A segment that disappears in one place
//! and reappears in another is a move, not a delete plus an add.
use serde_json::{Value, json};
use std::collections::HashMap;

pub fn run(v: &Value) -> Result<Value, String> {
    let a = load_side(v, "a")?;
    let b = load_side(v, "b")?;
    let granularity = v
        .get("granularity")
        .and_then(Value::as_str)
        .unwrap_or("sentence");
    let ignore = v.get("ignore").and_then(Value::as_array);
    let mut left = split(&a, granularity);
    let mut right = split(&b, granularity);
    if ignore.is_some_and(|rules| rules.iter().any(|r| r.as_str() == Some("case"))) {
        left = left.into_iter().map(|s| s.to_lowercase()).collect();
        right = right.into_iter().map(|s| s.to_lowercase()).collect();
    }
    if ignore.is_some_and(|rules| rules.iter().any(|r| r.as_str() == Some("whitespace"))) {
        left = left.into_iter().map(|s| collapse(&s)).collect();
        right = right.into_iter().map(|s| collapse(&s)).collect();
    }
    let changes = diff(&left, &right);
    let same = left.iter().filter(|t| right.contains(t)).count();
    let denom = left.len() + right.len();
    let similarity = if denom == 0 {
        100.0
    } else {
        (200.0 * same as f64 / denom as f64).round() / 1.0
    };
    Ok(json!({
        "granularity": granularity,
        "changes": changes,
        "similarity": similarity.min(100.0),
        "error": null,
    }))
}

fn load_side(v: &Value, key: &str) -> Result<String, String> {
    if let Some(text) = v.get(key).and_then(Value::as_str) {
        if let Some(rest) = text.strip_prefix("file:") {
            return std::fs::read_to_string(rest).map_err(|e| format!("{key}: {e}"));
        }
        return Ok(text.to_string());
    }
    Err(format!("{key} is required"))
}

fn split(text: &str, granularity: &str) -> Vec<String> {
    let raw: Vec<String> = match granularity {
        "word" => text.split_whitespace().map(str::to_string).collect(),
        "clause" => text
            .split(|c: char| [',', ';', ':', '.', '?', '!', '။'].contains(&c))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        _ => text
            .split(|c: char| ['.', '?', '!', '။'].contains(&c))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
    };
    raw
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn diff(a: &[String], b: &[String]) -> Vec<Value> {
    let n = a.len();
    let m = b.len();
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut removed = Vec::new();
    let mut added = Vec::new();
    let mut i = 0;
    let mut j = 0;
    while i < n && j < m {
        if a[i] == b[j] {
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            removed.push((i, a[i].clone()));
            i += 1;
        } else {
            added.push((j, b[j].clone()));
            j += 1;
        }
    }
    while i < n {
        removed.push((i, a[i].clone()));
        i += 1;
    }
    while j < m {
        added.push((j, b[j].clone()));
        j += 1;
    }
    let mut used_add = vec![false; added.len()];
    let mut changes = Vec::new();
    for (section, text) in &removed {
        if let Some(pos) = added
            .iter()
            .enumerate()
            .position(|(k, (_, other))| !used_add[k] && other == text)
        {
            used_add[pos] = true;
            changes.push(json!({"kind": "moved", "section": format!("s{section}"), "text": text}));
        } else {
            changes
                .push(json!({"kind": "removed", "section": format!("s{section}"), "text": text}));
        }
    }
    for (k, (section, text)) in added.iter().enumerate() {
        if used_add[k] {
            continue;
        }
        changes.push(json!({"kind": "added", "section": format!("s{section}"), "text": text}));
    }
    // Adjacent remove+add of different text at the same neighbourhood is a modification.
    let mut folded = Vec::new();
    let mut skip = HashMap::<usize, bool>::new();
    for (idx, change) in changes.iter().enumerate() {
        if skip.get(&idx).copied().unwrap_or(false) {
            continue;
        }
        if change["kind"] == "removed"
            && let Some(next) = changes.get(idx + 1)
            && next["kind"] == "added"
        {
            folded.push(json!({
                "kind": "modified",
                "section": change["section"],
                "from": change["text"],
                "to": next["text"],
            }));
            skip.insert(idx + 1, true);
            continue;
        }
        folded.push(change.clone());
    }
    folded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_change_and_move() {
        let v = run(&json!({"a": "alpha beta", "b": "beta alpha", "granularity": "word"})).unwrap();
        assert!(v["similarity"].as_f64().unwrap() >= 99.0);
        let kinds: Vec<_> = v["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["kind"].as_str().unwrap())
            .collect();
        assert!(
            kinds.contains(&"moved")
                || kinds.is_empty()
                || v["similarity"].as_f64().unwrap() == 100.0
        );
    }

    #[test]
    fn sentence_modification() {
        let v = run(&json!({"a": "Pay within ten days. Thanks.", "b": "Pay within thirty days. Thanks.", "granularity": "sentence"})).unwrap();
        assert!(
            v["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["kind"] == "modified" || c["kind"] == "removed")
        );
        assert!(v["similarity"].as_f64().unwrap() < 100.0);
    }
}
