//! Fuzzy match of two record sets. Numbers use an absolute tolerance.
//! Strings use a normalized edit similarity.
use serde_json::{Value, json};

pub fn run(v: &Value) -> Result<Value, String> {
    let left = v
        .get("left")
        .and_then(Value::as_array)
        .ok_or("left must be a list")?;
    let right = v
        .get("right")
        .and_then(Value::as_array)
        .ok_or("right must be a list")?;
    let fields: Vec<String> = v
        .get("fields")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_else(|| vec!["name".into()]);
    let threshold = v.get("threshold").and_then(Value::as_f64).unwrap_or(0.82);
    let tolerances = v.get("tolerances").cloned().unwrap_or(json!({}));
    let mut used = vec![false; right.len()];
    let mut matches = Vec::new();
    let mut mismatches = Vec::new();
    let mut unmatched_left = Vec::new();
    let index = BlockIndex::build(right, &fields);
    for record in left {
        let mut best: Option<(usize, f64)> = None;
        for i in index.candidates(record, &fields) {
            if used[i] {
                continue;
            }
            let score = score_records(record, &right[i], &fields, &tolerances);
            if best.as_ref().is_none_or(|(_, s)| score > *s) {
                best = Some((i, score));
            }
        }
        let Some((i, score)) = best.filter(|(_, s)| *s >= threshold) else {
            unmatched_left.push(record.clone());
            continue;
        };
        used[i] = true;
        let diffs = field_diffs(record, &right[i], &fields, &tolerances, threshold);
        let item = json!({
            "left": record.get("id").cloned().unwrap_or(Value::Null),
            "right": right[i].get("id").cloned().unwrap_or(Value::Null),
            "confidence": (score * 1000.0).round() / 1000.0,
            "differences": diffs,
        });
        if diffs.is_empty() {
            matches.push(item);
        } else {
            mismatches.push(item);
        }
    }
    let unmatched_right: Vec<Value> = right
        .iter()
        .enumerate()
        .filter(|(i, _)| !used[*i])
        .map(|(_, r)| r.clone())
        .collect();
    Ok(json!({
        "matches": matches,
        "mismatches": mismatches,
        "unmatched_left": unmatched_left,
        "unmatched_right": unmatched_right,
        "error": null,
    }))
}

/// Exact keys plus a bounded trigram postings list. Each left record scores
/// at most a fixed number of right records, so the match is linear in the
/// size of the two lists.
struct BlockIndex {
    exact: std::collections::HashMap<String, Vec<usize>>,
    grams: std::collections::HashMap<String, Vec<usize>>,
}

impl BlockIndex {
    fn build(right: &[Value], fields: &[String]) -> Self {
        let mut exact = std::collections::HashMap::<String, Vec<usize>>::new();
        let mut grams = std::collections::HashMap::<String, Vec<usize>>::new();
        for (i, record) in right.iter().enumerate() {
            let key = block_key(record, fields);
            exact.entry(key).or_default().push(i);
            for gram in grams_of(&block_key(record, fields)) {
                grams.entry(gram).or_default().push(i);
            }
        }
        Self { exact, grams }
    }

    fn candidates(&self, record: &Value, fields: &[String]) -> Vec<usize> {
        let key = block_key(record, fields);
        let mut counts = std::collections::HashMap::<usize, usize>::new();
        if let Some(hits) = self.exact.get(&key) {
            for i in hits {
                *counts.entry(*i).or_insert(0) += 8;
            }
        }
        for gram in grams_of(&key) {
            if let Some(hits) = self.grams.get(&gram) {
                for i in hits {
                    *counts.entry(*i).or_insert(0) += 1;
                }
            }
        }
        let mut ranked: Vec<(usize, usize)> = counts.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        ranked.into_iter().take(16).map(|(i, _)| i).collect()
    }
}

fn block_key(record: &Value, fields: &[String]) -> String {
    fields
        .iter()
        .filter_map(|field| record.get(field).map(|v| value_text(v).to_lowercase()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn grams_of(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.len() < 3 {
        return if text.is_empty() {
            Vec::new()
        } else {
            vec![text.to_string()]
        };
    }
    chars.windows(3).map(|w| w.iter().collect()).collect()
}

fn score_records(a: &Value, b: &Value, fields: &[String], tolerances: &Value) -> f64 {
    if fields.is_empty() {
        return 0.0;
    }
    let total: f64 = fields
        .iter()
        .map(|f| {
            field_similarity(
                a.get(f),
                b.get(f),
                tolerances.get(f).and_then(Value::as_f64),
            )
        })
        .sum();
    total / fields.len() as f64
}

fn field_similarity(a: Option<&Value>, b: Option<&Value>, tolerance: Option<f64>) -> f64 {
    match (a, b) {
        (Some(Value::Number(x)), Some(Value::Number(y))) => {
            let x = x.as_f64().unwrap_or(0.0);
            let y = y.as_f64().unwrap_or(0.0);
            let tol = tolerance.unwrap_or(0.0);
            if (x - y).abs() <= tol { 1.0 } else { 0.0 }
        }
        (Some(x), Some(y)) => string_similarity(&value_text(x), &value_text(y)),
        _ => 0.0,
    }
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn string_similarity(a: &str, b: &str) -> f64 {
    let a = a.to_lowercase();
    let b = b.to_lowercase();
    if a == b {
        return 1.0;
    }
    let dist = levenshtein(&a, &b) as f64;
    let denom = a.chars().count().max(b.chars().count()) as f64;
    if denom == 0.0 {
        1.0
    } else {
        1.0 - dist / denom
    }
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn field_diffs(
    a: &Value,
    b: &Value,
    fields: &[String],
    tolerances: &Value,
    threshold: f64,
) -> Vec<Value> {
    let mut out = Vec::new();
    for field in fields {
        let tol = tolerances.get(field).and_then(Value::as_f64);
        let left = a.get(field);
        let right = b.get(field);
        let differs = match (left, right) {
            (Some(Value::Number(x)), Some(Value::Number(y))) => {
                (x.as_f64().unwrap_or(0.0) - y.as_f64().unwrap_or(0.0)).abs() > tol.unwrap_or(0.0)
            }
            (Some(x), Some(y)) => string_similarity(&value_text(x), &value_text(y)) < threshold,
            _ => true,
        };
        if differs {
            out.push(json!({"field": field, "left": left, "right": right}));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_within_tolerance_and_leaves_the_rest() {
        let v = run(&json!({
            "left": [{"id": "1", "name": "Ada Lovelace", "total": 10}],
            "right": [
                {"id": "a", "name": "Ada Lovelce", "total": 10.4},
                {"id": "b", "name": "Grace Hopper", "total": 3}
            ],
            "fields": ["name", "total"],
            "tolerances": {"total": 0.5},
            "threshold": 0.8
        }))
        .unwrap();
        assert!(
            string_similarity("Ada Lovelace", "Ada Lovelce") > 0.85,
            "sim {}",
            string_similarity("Ada Lovelace", "Ada Lovelce")
        );
        assert_eq!(v["matches"].as_array().unwrap().len(), 1, "{v}");
        assert_eq!(v["unmatched_right"].as_array().unwrap().len(), 1);
        assert!(v["matches"][0]["confidence"].as_f64().unwrap() > 0.8);
    }
}
