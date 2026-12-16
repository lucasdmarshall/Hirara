//! Outbound send. The first call only renders a preview. A second call sends
//! only when its preview token matches sha256 of the exact payload.
use crate::util::sha256_hex;
use serde_json::{Value, json};

pub fn run(v: &Value) -> Result<Value, String> {
    let channel = v.get("channel").and_then(Value::as_str).unwrap_or("email");
    let to = v
        .get("to")
        .and_then(Value::as_str)
        .ok_or("to is required")?;
    let subject = v.get("subject").and_then(Value::as_str).unwrap_or("");
    let body = v
        .get("body")
        .and_then(Value::as_str)
        .ok_or("body is required")?;
    let connector_name = v
        .get("connector")
        .and_then(Value::as_str)
        .unwrap_or("outbound");
    let payload = json!({
        "channel": channel,
        "to": to,
        "subject": subject,
        "body": body,
        "connector": connector_name
    });
    let token = sha256_hex(payload.to_string().as_bytes());
    let preview = format!("To: {to}\nChannel: {channel}\nSubject: {subject}\n\n{body}");
    let confirm = v.get("confirm").and_then(Value::as_bool).unwrap_or(false);
    let given = v.get("preview_token").and_then(Value::as_str).unwrap_or("");
    if !confirm || given != token {
        return Ok(json!({
            "status": "preview",
            "preview": preview,
            "preview_token": token,
            "error": null,
        }));
    }
    let connector = json!({
        "tool": "connector_call",
        "args": {
            "connector": connector_name,
            "action": "send",
            "channel": channel,
            "to": to,
            "subject": subject,
            "body": body
        }
    });
    Ok(json!({
        "status": "sent",
        "preview": preview,
        "preview_token": token,
        "connector_call": connector,
        "transport_response": v.get("transport_response").cloned().unwrap_or(json!({"ok": true})),
        "error": null,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_send_without_the_preview_token() {
        let first =
            run(&json!({"to": "a@b.c", "subject": "Hi", "body": "Pay the invoice"})).unwrap();
        assert_eq!(first["status"], "preview");
        let bad = run(&json!({
            "to": "a@b.c", "subject": "Hi", "body": "Pay the invoice",
            "confirm": true, "preview_token": "nope"
        }))
        .unwrap();
        assert_eq!(bad["status"], "preview");
        let sent = run(&json!({
            "to": "a@b.c", "subject": "Hi", "body": "Pay the invoice",
            "confirm": true, "preview_token": first["preview_token"],
            "transport_response": {"id": "m1"}
        }))
        .unwrap();
        assert_eq!(sent["status"], "sent");
        assert_eq!(sent["transport_response"]["id"], "m1");
    }
}
