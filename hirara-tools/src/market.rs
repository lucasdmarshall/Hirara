//! Competitor snapshots and the diff between stored versions.
use crate::report;
use crate::snapshot;
use serde_json::{Value, json};

pub fn snapshot_one(v: &Value) -> Result<Value, String> {
    let db = v
        .get("db")
        .and_then(Value::as_str)
        .ok_or("db is required")?;
    let at = v
        .get("at")
        .and_then(Value::as_str)
        .unwrap_or("2026-04-01T00:00:00Z");
    let competitors = v
        .get("competitors")
        .and_then(Value::as_array)
        .ok_or("competitors must be a list")?;
    let news = v
        .get("news")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut stored = Vec::new();
    for competitor in competitors {
        let name = competitor
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("competitor");
        let pages = competitor
            .get("pages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut prices = Vec::new();
        let mut features = Vec::new();
        let mut missing = Vec::new();
        for page in &pages {
            let mut text = page
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if text.is_empty() {
                match page.get("url").and_then(Value::as_str) {
                    Some(url) if crate::ssrf::public_http_url(url) => {
                        if let Ok((body, _ip)) = crate::pin::fetch_text(url) {
                            text = body;
                        }
                    }
                    Some(_) => {}
                    None => missing.push(Value::Null),
                }
                if text.is_empty() {
                    continue;
                }
            }
            for token in text.split_whitespace() {
                if let Some(amount) = token
                    .trim_start_matches('$')
                    .strip_suffix("/month")
                    .or_else(|| token.strip_prefix('$'))
                    && let Ok(parsed) = amount.parse::<f64>()
                {
                    prices.push(json!({"url": page.get("url"), "amount": parsed}));
                }
            }
            for line in text.lines() {
                if let Some(feature) = line.trim().strip_prefix("Feature:") {
                    features.push(feature.trim().to_string());
                }
            }
        }
        let related: Vec<Value> = news
            .iter()
            .filter(|item| item.get("competitor").and_then(Value::as_str) == Some(name))
            .cloned()
            .collect();
        let payload = json!({"prices": prices, "features": features, "news": related});
        let saved = snapshot::run(&json!({"db": db, "name": name, "at": at, "payload": payload}))?;
        stored.push(json!({"name": name, "version": saved["version"], "prices": prices, "features": features, "news": related, "needs_fetch": missing}));
    }
    Ok(
        json!({"snapshots": stored, "callouts": [{"tool": "web_fetch", "why": "pages without text"}], "error": null}),
    )
}

pub fn diff_report(v: &Value) -> Result<Value, String> {
    let db = v
        .get("db")
        .and_then(Value::as_str)
        .ok_or("db is required")?;
    let name = v
        .get("competitor")
        .and_then(Value::as_str)
        .ok_or("competitor is required")?;
    let history = snapshot::run(&json!({"op": "history", "db": db, "name": name}))?;
    let versions = history["versions"].as_array().cloned().unwrap_or_default();
    if versions.len() < 2 {
        return Ok(json!({"error": "need two stored snapshots", "history": versions}));
    }
    let from = versions[versions.len() - 2]["version"]
        .as_i64()
        .unwrap_or(1);
    let to = versions[versions.len() - 1]["version"]
        .as_i64()
        .unwrap_or(2);
    let diff =
        snapshot::run(&json!({"op": "diff", "db": db, "name": name, "from": from, "to": to}))?;
    let threshold = v.get("threshold").and_then(Value::as_f64).unwrap_or(0.0);
    let changes: Vec<Value> = diff["changes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|change| price_delta(change) >= threshold)
        .collect();
    let rendered = report::run(&json!({
        "title": format!("{name} changes"),
        "sections": [{"title": "Changes", "body": format!("{} keys changed", changes.len()), "chart": {"type": "line", "series": [from, to]}}],
        "format": v.get("format").and_then(Value::as_str).unwrap_or("html")
    }))?;
    Ok(
        json!({"from": from, "to": to, "changes": changes, "html": rendered["html"], "callouts": rendered["callouts"], "error": null}),
    )
}

fn price_amount(value: Option<&Value>) -> Option<f64> {
    value?.as_array()?.first()?.get("amount")?.as_f64()
}

fn price_delta(change: &Value) -> f64 {
    match (
        price_amount(change.get("from")),
        price_amount(change.get("to")),
    ) {
        (Some(before), Some(after)) => (after - before).abs(),
        _ => f64::MAX,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_a_price_and_reports_the_change() {
        let path = std::env::temp_dir().join(format!("hirara-mkt-{}.db", std::process::id()));
        let db = path.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&db);
        let page = "Pro $12/month\nFeature: SSO";
        snapshot_one(&json!({"db": db, "at": "2026-04-01T00:00:00Z", "competitors": [{"name": "Acme", "pages": [{"url": "https://acme.example", "text": page}]}], "news": [{"competitor": "Acme", "title": "launch"}]})).unwrap();
        snapshot_one(&json!({"db": db, "at": "2026-05-01T00:00:00Z", "competitors": [{"name": "Acme", "pages": [{"url": "https://acme.example", "text": "Pro $18/month\nFeature: SSO"}]}]})).unwrap();
        let report =
            diff_report(&json!({"db": db, "competitor": "Acme", "threshold": 1.0})).unwrap();
        assert!(!report["changes"].as_array().unwrap().is_empty());
        assert!(report["html"].as_str().unwrap().contains("Acme"));
        let _ = std::fs::remove_file(&db);
    }
}
