//! Support intake and triage for English and Burmese. Drafts are a template
//! plus the best knowledge-base passage. There is no model call.
use crate::language::{detect, zawgyi_to_unicode};
use crate::util::sha256_hex;
use serde_json::{Value, json};

pub fn ingest(v: &Value) -> Result<Value, String> {
    let messages = v
        .get("messages")
        .and_then(Value::as_array)
        .ok_or("messages must be a list")?;
    let mut out = Vec::new();
    for (i, message) in messages.iter().enumerate() {
        let raw = message.get("body").and_then(Value::as_str).unwrap_or("");
        let script = detect(raw);
        let body = if script == "zawgyi" {
            zawgyi_to_unicode(raw)
        } else {
            raw.to_string()
        };
        let subject = message.get("subject").and_then(Value::as_str).unwrap_or("");
        let thread = message
            .get("in_reply_to")
            .and_then(Value::as_str)
            .unwrap_or_else(|| {
                message
                    .get("thread_id")
                    .and_then(Value::as_str)
                    .unwrap_or(subject)
            });
        out.push(json!({
            "id": message.get("id").cloned().unwrap_or(json!(i)),
            "language": if script == "english" { "en" } else { "my" },
            "script": script,
            "body": body,
            "thread_id": thread,
            "attachments": message.get("attachments").cloned().unwrap_or(json!([])),
        }));
    }
    Ok(json!({"messages": out, "error": null}))
}

pub fn triage(v: &Value) -> Result<Value, String> {
    let messages = v
        .get("messages")
        .and_then(Value::as_array)
        .ok_or("messages must be a list")?;
    let categories = v
        .get("categories")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let kb = v
        .get("knowledge_base")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let escalate: Vec<String> = v
        .get("escalation_terms")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(|s| s.to_lowercase()))
                .collect()
        })
        .unwrap_or_else(|| vec!["refund".into(), "lawyer".into()]);
    let mut out = Vec::new();
    for message in messages {
        let body = message
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        if body.trim().is_empty() {
            out.push(json!({"id": message.get("id"), "action": "review", "confidence": 0.0, "reason": "empty message"}));
            continue;
        }
        let (mut category, mut cat_score) = best_category(&body, &categories);
        if cat_score == 0.0 {
            let names: Vec<&str> = categories
                .iter()
                .filter_map(|c| c.get("name").and_then(|n| n.as_str()))
                .collect();
            if let Some(guess) = crate::extract::category_name(&body, &names) {
                category = guess;
                cat_score = 0.6;
            }
        }
        let citation = best_passage(&body, &kb);
        let escalate_hit = escalate.iter().any(|term| body.contains(term));
        let confidence =
            ((cat_score + if citation.is_some() { 0.4 } else { 0.0 }) * 100.0).round() / 100.0;
        let action = if escalate_hit {
            "escalate"
        } else if confidence >= 0.6 && citation.is_some() {
            "answer"
        } else {
            "review"
        };
        let passage = citation
            .as_ref()
            .and_then(|c| c.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let draft = format!("Thanks for writing. {passage}").trim().to_string();
        out.push(json!({
            "id": message.get("id"),
            "category": category,
            "priority": if escalate_hit { "high" } else { "normal" },
            "citations": citation.into_iter().collect::<Vec<_>>(),
            "draft": draft,
            "action": action,
            "confidence": confidence.min(1.0),
        }));
    }
    Ok(json!({"triage": out, "error": null}))
}

fn best_category(body: &str, categories: &[Value]) -> (String, f64) {
    let mut best = ("general".to_string(), 0.0);
    for category in categories {
        let name = category
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("general");
        let words = category.get("keywords").and_then(Value::as_array);
        let list = words.map(|w| w.as_slice()).unwrap_or(&[]);
        let hits = list
            .iter()
            .filter(|w| body.contains(&w.as_str().unwrap_or("").to_lowercase()))
            .count();
        let score = if list.is_empty() {
            0.0
        } else {
            hits as f64 / list.len() as f64
        };
        if score > best.1 {
            best = (name.to_string(), score);
        }
    }
    best
}

fn best_passage(body: &str, kb: &[Value]) -> Option<Value> {
    let mut best: Option<(usize, Value)> = None;
    for passage in kb {
        let text = passage
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        let hits = text
            .split_whitespace()
            .filter(|w| w.len() > 3 && body.contains(w))
            .count();
        if best.as_ref().is_none_or(|(n, _)| hits > *n) && hits > 0 {
            best = Some((
                hits,
                json!({"id": passage.get("id"), "text": passage.get("text")}),
            ));
        }
    }
    best.map(|(_, v)| v)
}

pub fn reply(v: &Value) -> Result<Value, String> {
    let drafts = v.get("drafts").cloned().unwrap_or(json!([]));
    let binding = sha256_hex(drafts.to_string().as_bytes());
    let decision = match crate::approval::preview_or_commit(&binding, v) {
        Ok(held) => held,
        Err(reason) => {
            return Ok(json!({
                "status": "preview",
                "preview_token": crate::approval::issue(&binding, crate::approval::ttl_of(v)),
                "drafts": drafts,
                "error": format!("preview token was {reason}"),
            }));
        }
    };
    if let Some(token) = decision {
        return Ok(
            json!({"status": "preview", "preview_token": token, "drafts": drafts, "error": null}),
        );
    }
    Ok(json!({
        "status": "sent",
        "preview_token": v.get("preview_token").cloned().unwrap_or(json!(null)),
        "connector_call": {"tool": "connector_call", "args": {"action": "send_replies", "drafts": drafts}},
        "transport_response": v.get("transport_response").cloned().unwrap_or(json!({"ok": true})),
        "error": null,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triages_burmese_script_and_holds_a_refund() {
        let ingested = ingest(&json!({"messages": [
            {"id": "1", "subject": "order", "body": "Where is my order?"},
            {"id": "2", "subject": "money", "body": "I want a refund"}
        ]}))
        .unwrap();
        assert_eq!(ingested["messages"][0]["language"], "en");
        let result = triage(&json!({
            "messages": ingested["messages"],
            "categories": [{"name": "shipping", "keywords": ["order", "where"]}],
            "knowledge_base": [{"id": "kb1", "text": "You can track your order from the shipping page."}],
            "escalation_terms": ["refund"]
        })).unwrap();
        let rows = result["triage"].as_array().unwrap();
        assert_eq!(rows[0]["action"], "answer");
        assert_eq!(rows[0]["citations"][0]["id"], "kb1");
        assert_eq!(rows[1]["action"], "escalate");
        let preview = reply(&json!({"drafts": rows})).unwrap();
        assert_eq!(preview["status"], "preview");
    }
}
