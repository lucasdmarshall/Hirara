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
    let (changes, lcs) = diff(&left, &right);
    let denom = left.len() + right.len();
    let similarity = if denom == 0 {
        100.0
    } else {
        (200.0 * f64::from(lcs) / denom as f64).round()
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

fn diff(a: &[String], b: &[String]) -> (Vec<Value>, u32) {
    // Histogram anchors plus a linear scan. Unique lines are matched in order
    // with one pass, so the cost stays linear in the number of segments.
    let mut count_a: HashMap<&String, usize> = HashMap::new();
    let mut count_b: HashMap<&String, usize> = HashMap::new();
    for token in a {
        *count_a.entry(token).or_insert(0) += 1;
    }
    for token in b {
        *count_b.entry(token).or_insert(0) += 1;
    }
    let mut only_b: HashMap<&String, usize> = HashMap::new();
    for (index, token) in b.iter().enumerate() {
        if count_a.get(token) == Some(&1) && count_b.get(token) == Some(&1) {
            only_b.insert(token, index);
        }
    }
    let mut anchor_b = vec![None; a.len()];
    let mut last = None;
    let mut in_order = 0u32;
    for (index, token) in a.iter().enumerate() {
        if let Some(&pos) = only_b.get(token)
            && last.is_none_or(|prev| pos > prev)
        {
            anchor_b[index] = Some(pos);
            last = Some(pos);
            in_order += 1;
        }
    }
    let mut matched_b = vec![false; b.len()];
    for pos in anchor_b.iter().flatten() {
        matched_b[*pos] = true;
    }
    let mut removed = Vec::new();
    let mut added = Vec::new();
    let mut spare_b: HashMap<&String, Vec<usize>> = HashMap::new();
    for (index, token) in b.iter().enumerate() {
        if !matched_b[index] {
            spare_b.entry(token).or_default().push(index);
        }
    }
    for (index, token) in a.iter().enumerate() {
        if anchor_b[index].is_some() {
            continue;
        }
        if let Some(spots) = spare_b.get_mut(token)
            && let Some(pos) = spots.pop()
        {
            matched_b[pos] = true;
            removed.push((index, token.clone(), true));
        } else {
            removed.push((index, token.clone(), false));
        }
    }
    for (index, token) in b.iter().enumerate() {
        if !matched_b[index] {
            added.push((index, token.clone()));
        }
    }
    let mut changes = Vec::new();
    for (section, text, moved) in &removed {
        if *moved {
            changes.push(json!({"kind": "moved", "section": format!("s{section}"), "text": text}));
        } else {
            changes
                .push(json!({"kind": "removed", "section": format!("s{section}"), "text": text}));
        }
    }
    for (section, text) in &added {
        changes.push(json!({"kind": "added", "section": format!("s{section}"), "text": text}));
    }
    let lcs = in_order;
    let folded = fold_changes(&changes);
    (folded, lcs)
}

fn fold_changes(changes: &[Value]) -> Vec<Value> {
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
        let kinds: Vec<_> = v["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["kind"].as_str().unwrap())
            .collect();
        assert!(kinds.contains(&"moved"));
        assert!(v["similarity"].as_f64().unwrap() < 100.0);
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
