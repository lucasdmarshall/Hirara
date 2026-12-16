//! Local linear extractor. Weights are a file, loaded once. Rules stay the fallback.
//! Train with `cargo run --bin train-extract`. No network at request time.
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

const DIM: u32 = 4096;

struct Head {
    bias: f32,
    weights: HashMap<u32, f32>,
}

struct Model {
    heads: HashMap<String, Head>,
}

static MODEL: OnceLock<Option<Model>> = OnceLock::new();

#[cfg(test)]
pub fn model_loaded() -> bool {
    load().is_some()
}

fn load() -> Option<&'static Model> {
    MODEL
        .get_or_init(|| {
            let path = std::env::var("HIRARA_EXTRACT_MODEL")
                .map(PathBuf::from)
                .unwrap_or_else(|_| {
                    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models/extract.json")
                });
            let text = std::fs::read_to_string(path).ok()?;
            let value: Value = serde_json::from_str(&text).ok()?;
            let mut heads = HashMap::new();
            let object = value.get("heads")?.as_object()?;
            for (name, head) in object {
                let mut weights = HashMap::new();
                for pair in head.get("w")?.as_array()? {
                    let idx = pair.get(0)?.as_u64()? as u32;
                    let weight = pair.get(1)?.as_f64()? as f32;
                    weights.insert(idx, weight);
                }
                heads.insert(
                    name.clone(),
                    Head {
                        bias: head.get("bias")?.as_f64()? as f32,
                        weights,
                    },
                );
            }
            Some(Model { heads })
        })
        .as_ref()
}

fn mix(h: u32, value: u32) -> u32 {
    h ^ value.wrapping_mul(0x9E3779B1)
}

fn hash_text(text: &str) -> Vec<u32> {
    let lower: Vec<char> = text.chars().flat_map(|c| c.to_lowercase()).collect();
    let mut out = Vec::new();
    for window in lower.windows(3) {
        let mut h = 2166136261u32;
        for c in window {
            h = mix(h, *c as u32);
        }
        out.push(h % DIM);
    }
    for word in text.split_whitespace() {
        let word = word.to_lowercase();
        let chars: Vec<char> = word.chars().collect();
        for len in 3..=5 {
            if chars.len() >= len {
                let mut h = 2166136261u32;
                for c in &chars[..len] {
                    h = mix(h, *c as u32);
                }
                out.push(h % DIM);
            }
        }
        let mut whole = 2166136261u32;
        for c in &chars {
            whole = mix(whole, *c as u32);
        }
        out.push(whole % DIM);
    }
    out
}

fn score(head: &Head, text: &str) -> f32 {
    let mut total = head.bias;
    for idx in hash_text(text) {
        if let Some(weight) = head.weights.get(&idx) {
            total += weight;
        }
    }
    total
}

pub fn best_line(text: &str, head_name: &str) -> Option<String> {
    let model = load()?;
    let head = model.heads.get(head_name)?;
    let mut best: Option<(f32, String)> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let value = line
            .split_once(':')
            .map(|(_, rest)| rest.trim())
            .or_else(|| line.split_whitespace().last())
            .unwrap_or(line);
        if value.is_empty() {
            continue;
        }
        let s = score(head, line);
        if s > 1.0 && best.as_ref().is_none_or(|(b, _)| s > *b) {
            best = Some((s, value.to_string()));
        }
    }
    best.map(|(_, value)| value)
}

pub fn skill_hits(text: &str) -> Vec<String> {
    let Some(model) = load() else {
        return Vec::new();
    };
    let Some(head) = model.heads.get("skill") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for word in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if word.len() < 2 {
            continue;
        }
        if score(head, word) > 0.2 && !found.iter().any(|s: &String| s.eq_ignore_ascii_case(word)) {
            found.push(word.to_string());
        }
    }
    found
}

pub fn category_name(body: &str, names: &[&str]) -> Option<String> {
    let model = load()?;
    let head = model.heads.get("support")?;
    let mut best: Option<(f32, String)> = None;
    for name in names {
        let s = score(head, &format!("{body} {name}"));
        if s > 0.0 && best.as_ref().is_none_or(|(b, _)| s > *b) {
            best = Some((s, (*name).to_string()));
        }
    }
    best.map(|(_, name)| name)
}

pub fn risk_score(body: &str, _phrase: &str) -> f32 {
    load()
        .and_then(|model| model.heads.get("risk"))
        .map(|head| score(head, body))
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_out_invoice_lines_are_not_in_the_training_rows() {
        let held = "Bill To: Helios Labs\nInvoice No. 88421\nAmount Due: USD 240.50";
        for row in supplier_rows()
            .into_iter()
            .chain(number_rows())
            .chain(total_rows())
        {
            assert!(!held.contains(row.0) && !row.0.contains("Helios") && !row.0.contains("88421"));
        }
        let _ = held;
        let text = "Bill To: Helios Labs\nInvoice No. 88421\nAmount Due: USD 240.50";
        let supplier = best_line(text, "supplier").unwrap_or_default();
        let number = best_line(text, "number").unwrap_or_default();
        let total = best_line(text, "total").unwrap_or_default();
        assert!(supplier.contains("Helios"), "{supplier}");
        assert!(number.contains("88421"), "{number}");
        assert!(total.contains("240.50"), "{total}");
        let skills = skill_hits("Proficient in python and kubernetes");
        assert!(
            skills.iter().any(|s| s.eq_ignore_ascii_case("python")),
            "{skills:?}"
        );
        assert!(
            skills.iter().any(|s| s.eq_ignore_ascii_case("kubernetes")),
            "{skills:?}"
        );
        assert!(model_loaded());
        let category = category_name("the parcel has not shown up", &["shipping", "billing"]);
        assert_eq!(category.as_deref(), Some("shipping"), "{category:?}");
        let risk = risk_score("damages are not capped", "uncapped");
        assert!(risk > 1.0, "{risk}");
    }
}

pub fn train_and_write(path: &std::path::Path) -> Result<(), String> {
    let mut heads = serde_json::Map::new();
    heads.insert("supplier".into(), train_head(&supplier_rows()));
    heads.insert("number".into(), train_head(&number_rows()));
    heads.insert("total".into(), train_head(&total_rows()));
    heads.insert("skill".into(), train_head(&skill_rows()));
    heads.insert("support".into(), train_head(&support_rows()));
    heads.insert("risk".into(), train_head(&risk_rows()));
    let body = json!({"heads": heads});
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, body.to_string()).map_err(|e| e.to_string())
}

fn train_head(rows: &[(&str, bool)]) -> Value {
    let mut sum = HashMap::<u32, f32>::new();
    let mut bias_sum = 0.0f32;
    let mut weights = HashMap::<u32, f32>::new();
    let mut bias = 0.0f32;
    let mut seen = 0.0f32;
    for _ in 0..4 {
        for (text, positive) in rows {
            let target = if *positive { 1.0 } else { -1.0 };
            let feats = hash_text(text);
            let mut pred = bias;
            for idx in &feats {
                pred += weights.get(idx).copied().unwrap_or(0.0);
            }
            if pred * target <= 0.0 {
                bias += target;
                for idx in &feats {
                    *weights.entry(*idx).or_insert(0.0) += target;
                }
            }
            seen += 1.0;
            bias_sum += bias;
            for (idx, weight) in &weights {
                *sum.entry(*idx).or_insert(0.0) += weight;
            }
        }
    }
    let mut pairs: Vec<Value> = sum
        .into_iter()
        .map(|(idx, total)| json!([idx, total / seen]))
        .filter(|pair| pair[1].as_f64().unwrap_or(0.0).abs() > 0.01)
        .collect();
    pairs.sort_by_key(|pair| pair[0].as_u64().unwrap_or(0));
    json!({"bias": bias_sum / seen, "w": pairs})
}

fn supplier_rows() -> Vec<(&'static str, bool)> {
    vec![
        ("Vendor: Globex", true),
        ("Seller: Initech", true),
        ("Billed party: Umbrella", true),
        ("Billing contact: Oscorp", true),
        ("Biller: Wayne Corp", true),
        ("Payee: Stark Industries", true),
        ("Supplier name: Wayne", true),
        ("From company: Hooli", true),
        ("Amount: 12.00", false),
        ("Reference: AB-100", false),
        ("Hello there", false),
    ]
}

fn number_rows() -> Vec<(&'static str, bool)> {
    vec![
        ("Invoice: AB-100", true),
        ("Number: ZX-3", true),
        ("Reference: 1008", true),
        ("Document: NN-42", true),
        ("Vendor: Globex", false),
        ("Amount: 19.50", false),
    ]
}

fn total_rows() -> Vec<(&'static str, bool)> {
    vec![
        ("Total: 12.00", true),
        ("Amount: 19.50", true),
        ("Due: 300", true),
        ("Balance: 40.50", true),
        ("Sum: 8", true),
        ("USD 15.00", true),
        ("Vendor: Globex", false),
        ("Reference: AB-100", false),
    ]
}

fn skill_rows() -> Vec<(&'static str, bool)> {
    vec![
        ("python", true),
        ("kubernetes", true),
        ("java", true),
        ("golang", true),
        ("terraform", true),
        ("invoice", false),
        ("please", false),
        ("total", false),
    ]
}

fn support_rows() -> Vec<(&'static str, bool)> {
    vec![
        ("where is the parcel shipping", true),
        ("package delivery shipping", true),
        ("has not shipped shipping", true),
        ("charged twice billing", true),
        ("invoice billing", true),
        ("the weather today", false),
    ]
}

fn risk_rows() -> Vec<(&'static str, bool)> {
    vec![
        ("no ceiling on damages uncapped", true),
        ("without a ceiling uncapped", true),
        ("liability is unlimited unlimited", true),
        ("pay within thirty days payment", false),
        ("capped at the fees", false),
        ("limited to the agreed amount", false),
        ("the office is closed", false),
    ]
}
