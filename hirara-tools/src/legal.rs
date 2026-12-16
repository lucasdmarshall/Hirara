//! Contract redline and signature requests. The redline is text_diff.
//! The memo is report_render. Signing goes out through connector_call.
use crate::diff;
use crate::notify;
use crate::report;
use hirara_policy::engine::batch_digest;
use serde_json::{Value, json};

pub fn review(v: &Value) -> Result<Value, String> {
    let versions = v
        .get("versions")
        .and_then(Value::as_array)
        .ok_or("versions must be a list")?;
    if versions.len() < 2 {
        return Ok(json!({"error": "contract_review needs two versions"}));
    }
    let older = versions[0]
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("");
    let newer = versions[1]
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("");
    let redline = diff::run(&json!({"a": older, "b": newer, "granularity": "clause"}))?;
    let clauses = clause_table(newer);
    let playbook = v
        .get("playbook")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut risks = Vec::new();
    for clause in &clauses {
        let body = clause["body"].as_str().unwrap_or("").to_lowercase();
        for rule in &playbook {
            let kind = rule.get("type").and_then(Value::as_str).unwrap_or("");
            let risk_if = rule
                .get("risk_if")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let learned = crate::extract::risk_score(&body, &risk_if) > 1.0;
            if clause["type"].as_str() == Some(kind)
                && !risk_if.is_empty()
                && (body.contains(&risk_if) || learned)
            {
                risks.push(json!({"clause": clause["section"], "type": kind, "page": clause["page"], "because": risk_if}));
            }
        }
    }
    let memo = report::run(&json!({
        "title": "Contract memo",
        "brand": v.get("language").and_then(Value::as_str).unwrap_or("en"),
        "format": "pdf",
        "sections": [{"title": "Redline", "body": format!("{} changes", redline["changes"].as_array().map(|c| c.len()).unwrap_or(0))}, {"title": "Risks", "body": format!("{} flags", risks.len())}]
    }))?;
    Ok(json!({
        "redline": redline["changes"],
        "similarity": redline["similarity"],
        "clauses": clauses,
        "risks": risks,
        "memo_html": memo["html"],
        "callouts": memo["callouts"],
        "error": null,
    }))
}

fn clause_table(text: &str) -> Vec<Value> {
    text.lines().filter_map(|line| {
        let line = line.trim();
        let (n, rest) = line.split_once('.')?;
        if !n.chars().all(|c| c.is_ascii_digit()) || n.is_empty() {
            return None;
        }
        let (title, body) = rest.trim().split_once('.').unwrap_or((rest.trim(), ""));
        let kind = title.trim().to_lowercase();
        Some(json!({"section": n, "type": kind, "body": format!("{title}. {body}").trim(), "page": "1"}))
    }).collect()
}

pub fn sign(v: &Value) -> Result<Value, String> {
    let document = v
        .get("document")
        .and_then(Value::as_str)
        .ok_or("document is required")?;
    let signers = v
        .get("signers")
        .and_then(Value::as_array)
        .ok_or("signers must be a list")?;
    let reminder_days = v.get("reminder_days").and_then(Value::as_i64).unwrap_or(3);
    let previews: Vec<Value> = signers
        .iter()
        .map(|signer| {
            notify::run(&json!({
                "to": signer.get("email").and_then(Value::as_str).unwrap_or(""),
                "subject": format!("Please sign {document}"),
                "body": format!("Reminder every {reminder_days} days"),
                "connector": v.get("connector").and_then(Value::as_str).unwrap_or("esign"),
            }))
            .unwrap_or(json!({}))
        })
        .collect();
    let calls: Vec<Value> = signers
        .iter()
        .map(|signer| json!({"document": document, "signer": signer}))
        .collect();
    let refs: Vec<(&str, &Value)> = calls
        .iter()
        .map(|call| ("contract_sign_request", call))
        .collect();
    let digest = batch_digest(&refs);
    let decision = match crate::approval::preview_or_commit(&digest, v) {
        Ok(held) => held,
        Err(reason) => {
            return Ok(json!({
                "status": "draft",
                "envelope": {"document": document, "signers": signers},
                "previews": previews,
                "preview_token": crate::approval::issue(&digest, crate::approval::ttl_of(v)),
                "error": format!("preview token was {reason}"),
            }));
        }
    };
    if let Some(token) = decision {
        return Ok(json!({
            "status": "draft",
            "envelope": {"document": document, "signers": signers},
            "previews": previews,
            "preview_token": token,
            "error": null,
        }));
    }
    Ok(json!({
        "status": "sent",
        "batch_hash": digest,
        "envelope": {"document": document, "signers": signers, "state": "awaiting_signature"},
        "connector_call": {"tool": "connector_call", "args": {"action": "create_envelope", "document": document, "signers": signers}},
        "reminder": {"tool": "monitor_job", "interval_secs": reminder_days * 86400, "name": format!("sign-{document}")},
        "error": null,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redlines_a_risky_clause_and_holds_the_envelope() {
        let reviewed = review(&json!({
            "versions": [
                {"id": "v1", "text": "1. Payment. Pay in 10 days.\n2. Liability. Unlimited."},
                {"id": "v2", "text": "1. Payment. Pay in 30 days.\n2. Liability. Unlimited."}
            ],
            "playbook": [{"type": "liability", "risk_if": "unlimited"}],
            "language": "en"
        }))
        .unwrap();
        assert!(!reviewed["redline"].as_array().unwrap().is_empty());
        assert_eq!(reviewed["risks"][0]["type"], "liability");
        assert!(
            reviewed["memo_html"]
                .as_str()
                .unwrap()
                .contains("Contract memo")
        );
        let draft = sign(&json!({"document": "msa.pdf", "signers": [{"name": "Ada", "email": "a@b.c"}], "reminder_days": 3})).unwrap();
        assert_eq!(draft["status"], "draft");
        assert!(draft["preview_token"].is_string());
    }
}
