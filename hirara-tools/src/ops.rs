//! Incident diagnosis and allowlisted remediation. A step with a free-form
//! command is refused. The only actions are the ids in the runbook.
use crate::notify;
use serde_json::{Value, json};

pub fn diagnose(v: &Value) -> Result<Value, String> {
    let mut events = v
        .get("events")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let since = v.get("since").and_then(Value::as_str).unwrap_or("");
    events.retain(|event| event.get("at").and_then(Value::as_str).unwrap_or("") >= since);
    events.sort_by(|a, b| {
        a["at"]
            .as_str()
            .unwrap_or("")
            .cmp(b["at"].as_str().unwrap_or(""))
    });
    let runbooks = v
        .get("runbooks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut hypotheses = Vec::new();
    for book in &runbooks {
        let needles: Vec<String> = book
            .get("match")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| i.as_str().map(|s| s.to_lowercase()))
                    .collect()
            })
            .unwrap_or_default();
        let mut hits = Vec::new();
        for event in &events {
            let text = event
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            if needles.iter().all(|needle| text.contains(needle)) {
                hits.push(event.clone());
            }
        }
        if !hits.is_empty() {
            hypotheses.push(json!({"runbook": book.get("id"), "score": hits.len(), "evidence": hits, "steps": book.get("steps").cloned().unwrap_or(json!([]))}));
        }
    }
    hypotheses.sort_by(|a, b| {
        b["score"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["score"].as_i64().unwrap_or(0))
    });
    Ok(json!({"timeline": events, "hypotheses": hypotheses, "error": null}))
}

pub fn remediate(v: &Value) -> Result<Value, String> {
    let step_id = v
        .get("runbook_step_id")
        .and_then(Value::as_str)
        .ok_or("runbook_step_id is required")?;
    let runbooks = v
        .get("runbooks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut chosen = None;
    for book in &runbooks {
        let steps = book
            .get("steps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for step in steps {
            if step.get("id").and_then(Value::as_str) == Some(step_id) {
                chosen = Some(step.clone());
            }
        }
    }
    let Some(step) = chosen else {
        return Ok(json!({"error": format!("runbook step {step_id} is not allowlisted")}));
    };
    if step.get("command").is_some() {
        return Ok(json!({"error": "free-form commands are not allowed"}));
    }
    if step.get("allow").and_then(Value::as_bool) != Some(true) {
        return Ok(json!({"error": "runbook step is not marked allow"}));
    }
    let before = v.get("before").cloned().unwrap_or(json!({}));
    let after = v.get("after").cloned().unwrap_or(json!({}));
    let checks = v
        .get("verify_checks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut failed = Vec::new();
    for check in &checks {
        let key = check.as_str().unwrap_or("");
        if after.get(key) != Some(&json!("ok"))
            && after.get(key).and_then(Value::as_str) != Some("ok")
        {
            failed.push(key);
        }
    }
    let token_body = json!({
        "incident_id": v.get("incident_id"),
        "step": step_id,
        "target": v.get("target"),
        "action": step.get("action"),
    });
    let binding = crate::util::sha256_hex(token_body.to_string().as_bytes());
    let decision = match crate::approval::preview_or_commit(&binding, v) {
        Ok(held) => held,
        Err(reason) => {
            return Ok(json!({
                "status": "preview",
                "before": before,
                "action": step.get("action"),
                "preview_token": crate::approval::issue(&binding, crate::approval::ttl_of(v)),
                "error": format!("preview token was {reason}"),
            }));
        }
    };
    if let Some(token) = decision {
        return Ok(json!({
            "status": "preview",
            "before": before,
            "action": step.get("action"),
            "preview_token": token,
            "error": null,
        }));
    }
    Ok(json!({
        "status": "applied",
        "before": before,
        "after": after,
        "result": step.get("action"),
        "verification": {"ok": failed.is_empty(), "failed": failed},
        "rollback": {"step_id": v.get("rollback_step_id"), "suggestion": "run the rollback step if verification failed"},
        "error": null,
    }))
}

pub fn alert(v: &Value) -> Result<Value, String> {
    let incident = v
        .get("incident_id")
        .and_then(Value::as_str)
        .ok_or("incident_id is required")?;
    let severity = v.get("severity").and_then(Value::as_str).unwrap_or("high");
    let message = v
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("incident");
    notify::run(&json!({
        "to": v.get("channel").and_then(Value::as_str).unwrap_or("ops"),
        "channel": "chat",
        "subject": format!("{severity} {incident}"),
        "body": message,
        "confirm": v.get("confirm").cloned().unwrap_or(json!(false)),
        "preview_token": v.get("preview_token").cloned().unwrap_or(json!(null)),
        "connector": v.get("connector").and_then(Value::as_str).unwrap_or("chat"),
        "transport_response": v.get("transport_response").cloned().unwrap_or(json!({"ok": true})),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_a_runbook_and_refuses_a_shell_command() {
        let books = json!([{"id": "rb1", "match": ["timeout", "database"], "steps": [
            {"id": "s1", "action": "restart_pool", "allow": true},
            {"id": "s2", "action": "shell", "allow": true, "command": "rm -rf /"}
        ]}]);
        let diagnosed = diagnose(&json!({
            "since": "2026-04-01T00:00:00Z",
            "events": [
                {"at": "2026-03-01T00:00:00Z", "text": "old"},
                {"at": "2026-04-01T01:00:00Z", "text": "ERROR timeout database"}
            ],
            "runbooks": books
        }))
        .unwrap();
        assert_eq!(diagnosed["timeline"].as_array().unwrap().len(), 1);
        assert_eq!(diagnosed["hypotheses"][0]["runbook"], "rb1");
        let refused = remediate(&json!({"incident_id": "i1", "runbook_step_id": "s2", "runbooks": books, "target": "api"})).unwrap();
        assert!(refused["error"].as_str().unwrap().contains("free-form"));
        let preview = remediate(&json!({"incident_id": "i1", "runbook_step_id": "s1", "runbooks": books, "target": "api", "before": {"health": "fail"}})).unwrap();
        assert_eq!(preview["status"], "preview");
    }
}
