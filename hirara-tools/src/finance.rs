//! Accounts payable. Invoice text is already extracted (pdf_read / ocr_read /
//! office_read). This module parses, matches and drafts the ledger entry.
use crate::util::{sha256_hex, with_db};
use serde_json::{Value, json};

pub fn intake(v: &Value) -> Result<Value, String> {
    let invoices = v
        .get("invoices")
        .and_then(Value::as_array)
        .ok_or("invoices must be a list")?;
    let db = v.get("dedupe_db").and_then(Value::as_str);
    let mut out = Vec::new();
    let record = |conn: Option<&rusqlite::Connection>,
                  out: &mut Vec<Value>|
     -> Result<(), String> {
        if let Some(conn) = conn {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS invoices (
                    sha256 TEXT PRIMARY KEY,
                    supplier TEXT,
                    number TEXT,
                    total TEXT
                )",
            )
            .map_err(|e| e.to_string())?;
        }
        for invoice in invoices {
            let text = invoice.get("text").and_then(Value::as_str).unwrap_or("");
            let parsed = parse_invoice(text);
            let hash = sha256_hex(text.as_bytes());
            let mut duplicate_of = Value::Null;
            if let Some(conn) = conn {
                let known: Result<(String,), _> = conn.query_row(
                    "SELECT sha256 FROM invoices WHERE sha256 = ?1 OR (?2 != '' AND ?3 != '' AND ?4 != '' AND supplier = ?2 AND number = ?3 AND total = ?4)",
                    (&hash, &parsed.supplier, &parsed.number, &parsed.total),
                    |row| Ok((row.get(0)?,)),
                );
                if let Ok((first,)) = known {
                    duplicate_of = json!(first);
                } else {
                    conn.execute(
                        "INSERT INTO invoices (sha256, supplier, number, total) VALUES (?1, ?2, ?3, ?4)",
                        (&hash, &parsed.supplier, &parsed.number, &parsed.total),
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            out.push(json!({
                "id": invoice.get("id").cloned().unwrap_or(json!(hash)),
                "sha256": hash,
                "supplier": parsed.supplier,
                "number": parsed.number,
                "total": parsed.total,
                "bank": parsed.bank,
                "line_items": parsed.lines,
                "confidence": parsed.confidence,
                "duplicate_of": duplicate_of,
            }));
        }
        Ok(())
    };
    if let Some(db) = db {
        with_db(db, |conn| record(Some(conn), &mut out))?;
    } else {
        record(None, &mut out)?;
    }
    Ok(json!({"invoices": out, "error": null}))
}

struct Parsed {
    supplier: String,
    number: String,
    total: String,
    bank: String,
    lines: Vec<Value>,
    confidence: f64,
}

fn parse_invoice(text: &str) -> Parsed {
    let supplier = field(text, "Supplier");
    let number = field(text, "Invoice");
    let total = field(text, "Total");
    let bank = field(text, "Bank");
    let mut lines = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("Item:") else {
            continue;
        };
        let parts: Vec<&str> = rest.split('|').map(str::trim).collect();
        if parts.len() == 3 {
            lines.push(json!({"description": parts[0], "qty": parts[1], "price": parts[2]}));
        }
    }
    let supplier = if supplier.is_empty() {
        crate::extract::best_line(text, "supplier").unwrap_or_default()
    } else {
        supplier
    };
    let number = if number.is_empty() {
        crate::extract::best_line(text, "number").unwrap_or_default()
    } else {
        number
    };
    let total = if total.is_empty() {
        crate::extract::best_line(text, "total").unwrap_or_default()
    } else {
        total
    };
    let found = [&supplier, &number, &total, &bank]
        .iter()
        .filter(|s| !s.is_empty())
        .count();
    Parsed {
        supplier,
        number,
        total,
        bank,
        lines,
        confidence: (found as f64 / 4.0 * 100.0).round() / 100.0,
    }
}

fn field(text: &str, label: &str) -> String {
    let labeled = text.lines().find_map(|line| {
        let line = line.trim();
        let rest = line
            .strip_prefix(&format!("{label}:"))
            .or_else(|| line.strip_prefix(&format!("{label} -")))
            .or_else(|| line.strip_prefix(&format!("{label} #")))?;
        let value = rest.trim().trim_start_matches('$').trim();
        if value.is_empty() {
            None
        } else {
            Some(value.to_string())
        }
    });
    if let Some(value) = labeled {
        return value;
    }
    if label == "Invoice" {
        return capture_after(text, &["invoice number ", "invoice no ", "invoice # "]);
    }
    if label == "Supplier" {
        return capture_after(text, &["from "]);
    }
    if label == "Total" {
        let raw = capture_after(text, &["total usd ", "total $", "amount due "]);
        return raw
            .trim_start_matches('$')
            .trim_end_matches(['.', ','])
            .to_string();
    }
    String::new()
}

fn capture_after(text: &str, prefixes: &[&str]) -> String {
    let lower = text.to_lowercase();
    for prefix in prefixes {
        if let Some(start) = lower.find(prefix) {
            let rest = text[start + prefix.len()..].trim();
            let token = rest
                .split(|c: char| c.is_whitespace() || c == ',')
                .find(|part| !part.is_empty())
                .unwrap_or("");
            if !token.is_empty() {
                return token.to_string();
            }
        }
    }
    String::new()
}

pub fn match_po(v: &Value) -> Result<Value, String> {
    let invoices = v
        .get("invoices")
        .and_then(Value::as_array)
        .ok_or("invoices must be a list")?;
    let pos = v
        .get("purchase_orders")
        .and_then(Value::as_array)
        .ok_or("purchase_orders must be a list")?;
    let total_tol = v
        .get("total_tolerance")
        .and_then(Value::as_f64)
        .unwrap_or(0.01);
    let mut matched = Vec::new();
    let mut mismatch = Vec::new();
    let mut no_po = Vec::new();
    for invoice in invoices {
        let supplier = invoice
            .get("supplier")
            .and_then(Value::as_str)
            .unwrap_or("");
        let invoice_total = invoice
            .get("total")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
        let po = pos
            .iter()
            .filter(|po| po.get("supplier").and_then(Value::as_str) == Some(supplier))
            .min_by(|a, b| {
                let da =
                    (invoice_total - a.get("total").and_then(Value::as_f64).unwrap_or(0.0)).abs();
                let db =
                    (invoice_total - b.get("total").and_then(Value::as_f64).unwrap_or(0.0)).abs();
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            });
        let Some(po) = po else {
            no_po.push(invoice.clone());
            continue;
        };
        let mut diffs = Vec::new();
        let po_total = po.get("total").and_then(Value::as_f64).unwrap_or(0.0);
        if (invoice_total - po_total).abs() > total_tol {
            diffs.push(json!({"field": "total", "invoice": invoice_total, "po": po_total}));
        }
        let mut flags = Vec::new();
        let invoice_bank = invoice.get("bank").and_then(Value::as_str).unwrap_or("");
        let po_bank = po.get("bank").and_then(Value::as_str).unwrap_or("");
        if !invoice_bank.is_empty() && !po_bank.is_empty() && invoice_bank != po_bank {
            flags.push("bank details changed");
        }
        let item = json!({
            "invoice": invoice.get("number"),
            "po": po.get("po"),
            "differences": diffs,
            "risk_flags": flags,
            "ledger": {"account": po.get("account").and_then(Value::as_str).unwrap_or("5000"), "amount": invoice_total},
        });
        if diffs.is_empty() && flags.is_empty() {
            matched.push(item);
        } else {
            mismatch.push(item);
        }
    }
    Ok(json!({"matched": matched, "mismatch": mismatch, "no_po": no_po, "error": null}))
}

pub fn post(v: &Value) -> Result<Value, String> {
    let matches = v
        .get("matches")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let dry = v.get("dry_run").and_then(Value::as_bool).unwrap_or(true);
    let drafts: Vec<Value> = matches
        .iter()
        .map(|m| json!({
            "memo": format!("Invoice {}", m.get("invoice").and_then(Value::as_str).unwrap_or("")),
            "account": m.get("ledger").and_then(|l| l.get("account")).cloned().unwrap_or(json!("5000")),
            "amount": m.get("ledger").and_then(|l| l.get("amount")).cloned().unwrap_or(json!(0)),
        }))
        .collect();
    let binding = sha256_hex(
        serde_json::to_string(&drafts)
            .unwrap_or_default()
            .as_bytes(),
    );
    if dry {
        return Ok(json!({
            "status": "draft",
            "entries": drafts,
            "preview_token": crate::approval::issue(&binding, crate::approval::ttl_of(v)),
            "error": null,
        }));
    }
    let mut confirm = v.clone();
    confirm["confirm"] = json!(true);
    let decision = match crate::approval::preview_or_commit(&binding, &confirm) {
        Ok(held) => held,
        Err(reason) => {
            return Ok(json!({
                "status": "draft",
                "entries": drafts,
                "preview_token": crate::approval::issue(&binding, crate::approval::ttl_of(v)),
                "error": format!("preview token was {reason}"),
            }));
        }
    };
    if decision.is_some() {
        return Ok(json!({
            "status": "draft",
            "entries": drafts,
            "preview_token": decision,
            "error": "preview token does not match the draft entries",
        }));
    }
    Ok(json!({
        "status": "posted",
        "entries": drafts,
        "preview_token": v.get("preview_token").cloned().unwrap_or(json!(null)),
        "connector_call": {"tool": "connector_call", "args": {"action": "post_journal", "entries": drafts}},
        "transport_response": v.get("transport_response").cloned().unwrap_or(json!({"ok": true})),
        "error": null,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intake_match_and_dry_run() {
        let dir = std::env::temp_dir().join(format!("hirara-ap-{}.db", std::process::id()));
        let db = dir.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&db);
        let text =
            "Supplier: Acme\nInvoice: INV-9\nTotal: 120.00\nBank: 111\nItem: Widgets | 2 | 50.00\n";
        let first =
            intake(&json!({"dedupe_db": db, "invoices": [{"id": "a", "text": text}]})).unwrap();
        assert_eq!(first["invoices"][0]["number"], "INV-9");
        assert!(first["invoices"][0]["confidence"].as_f64().unwrap() > 0.9);
        let again =
            intake(&json!({"dedupe_db": db, "invoices": [{"id": "b", "text": text}]})).unwrap();
        assert!(again["invoices"][0]["duplicate_of"].is_string());
        let matched = match_po(&json!({
            "invoices": first["invoices"],
            "purchase_orders": [{"po": "PO-1", "supplier": "Acme", "total": 100.0, "bank": "999", "account": "6100"}]
        })).unwrap();
        assert_eq!(matched["mismatch"].as_array().unwrap().len(), 1);
        assert!(
            matched["mismatch"][0]["risk_flags"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f == "bank details changed")
        );
        let draft = post(&json!({"matches": matched["mismatch"], "dry_run": true})).unwrap();
        assert_eq!(draft["status"], "draft");
        let _ = std::fs::remove_file(&db);
    }
}
