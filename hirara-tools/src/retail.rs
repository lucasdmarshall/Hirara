//! Stock counts, receipt lines, and reorder drafts.
//! Barcode pixels stay with barcode_read. Receipt images stay with ocr_read.
use crate::matching;
use crate::report;
use serde_json::{Value, json};

pub fn stock(v: &Value) -> Result<Value, String> {
    let codes = v
        .get("codes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if codes.is_empty() {
        return Ok(json!({"needs_reader": "barcode_read", "error": null}));
    }
    let inventory = v
        .get("inventory")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let left: Vec<Value> = codes
        .iter()
        .map(|code| json!({"id": code, "name": code}))
        .collect();
    let right: Vec<Value> = inventory.iter().map(|item| {
        let sku = item.get("sku").cloned().unwrap_or(Value::Null);
        json!({"id": sku, "name": sku, "on_hand": item.get("on_hand").cloned().unwrap_or(json!(0))})
    }).collect();
    let paired = matching::run(
        &json!({"left": left, "right": right, "fields": ["name"], "threshold": 1.0}),
    )?;
    let mode = v.get("mode").and_then(Value::as_str).unwrap_or("count");
    let location = v.get("location").and_then(Value::as_str).unwrap_or("");
    let movements: Vec<Value> = paired["matches"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|hit| {
            json!({
                "sku": hit["right"],
                "location": location,
                "mode": mode,
                "draft": true,
            })
        })
        .collect();
    Ok(json!({
        "matched": movements,
        "unknown": paired["unmatched_left"],
        "mode": mode,
        "error": null,
    }))
}

pub fn receipt(v: &Value) -> Result<Value, String> {
    let receipts = v
        .get("receipts")
        .and_then(Value::as_array)
        .ok_or("receipts must be a list")?;
    let sku_map = v.get("sku_map").cloned().unwrap_or(json!({}));
    let mut out = Vec::new();
    for item in receipts {
        let text = item.get("text").and_then(Value::as_str).unwrap_or("");
        if text.is_empty() {
            out.push(json!({"id": item.get("id"), "needs_reader": "ocr_read"}));
            continue;
        }
        let mut lines = Vec::new();
        for line in text.lines() {
            if let Some((sku, qty, price)) = receipt_line(line) {
                lines.push(json!({"sku": sku, "name": sku_map.get(&sku).cloned().unwrap_or(json!(sku)), "qty": qty, "price": price}));
            }
        }
        out.push(json!({"id": item.get("id"), "lines": lines, "draft": true}));
    }
    Ok(json!({"receipts": out, "error": null}))
}

fn receipt_line(line: &str) -> Option<(String, String, String)> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.is_empty()
        || parts[0].eq_ignore_ascii_case("total")
        || parts[0].eq_ignore_ascii_case("subtotal")
    {
        return None;
    }
    let price_at = parts.iter().rposition(|part| looks_like_price(part))?;
    if price_at == 0 {
        return None;
    }
    let price = parts[price_at].trim_start_matches('$').to_string();
    let qty_at = parts[..price_at]
        .iter()
        .rposition(|part| looks_like_qty(part))?;
    let qty = parts[qty_at]
        .trim_start_matches('x')
        .trim_start_matches('X')
        .to_string();
    let sku = parts[..qty_at].join(" ");
    if sku.is_empty() {
        return None;
    }
    Some((sku, qty, price))
}

fn looks_like_price(token: &str) -> bool {
    let token = token.trim_start_matches('$').trim_end_matches(',');
    let mut seen_dot = false;
    !token.is_empty()
        && token.chars().all(|c| {
            if c == '.' {
                if seen_dot {
                    return false;
                }
                seen_dot = true;
                true
            } else {
                c.is_ascii_digit()
            }
        })
}

fn looks_like_qty(token: &str) -> bool {
    let token = token.trim_start_matches(['x', 'X']);
    !token.is_empty() && token.chars().all(|c| c.is_ascii_digit())
}

pub fn reorder(v: &Value) -> Result<Value, String> {
    let window = v
        .get("sales_window_days")
        .and_then(Value::as_f64)
        .unwrap_or(14.0)
        .max(1.0);
    let inventory = v
        .get("inventory")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let leads = v.get("lead_times").cloned().unwrap_or(json!({}));
    let contacts = v.get("supplier_contacts").cloned().unwrap_or(json!({}));
    let mut low = Vec::new();
    let mut orders = Vec::new();
    for item in inventory {
        let sku = item.get("sku").and_then(Value::as_str).unwrap_or("");
        let on_hand = item
            .get("on_hand")
            .and_then(Value::as_f64)
            .or_else(|| {
                item.get("on_hand")
                    .and_then(Value::as_i64)
                    .map(|n| n as f64)
            })
            .unwrap_or(0.0);
        let sold = item
            .get("sold")
            .and_then(Value::as_f64)
            .or_else(|| item.get("sold").and_then(Value::as_i64).map(|n| n as f64))
            .unwrap_or(0.0);
        let lead = leads
            .get(sku)
            .and_then(Value::as_f64)
            .or_else(|| leads.get(sku).and_then(Value::as_i64).map(|n| n as f64))
            .unwrap_or(7.0);
        let cover = sold / window * lead;
        if on_hand < cover {
            let qty = (cover - on_hand).ceil();
            low.push(json!({"sku": sku, "on_hand": on_hand, "cover": cover, "qty": qty}));
            orders.push(json!({"sku": sku, "qty": qty, "supplier": contacts.get(sku).cloned().unwrap_or(Value::Null), "draft": true}));
        }
    }
    let rendered = report::run(&json!({
        "title": "Reorder",
        "sections": [{"title": "Suggested", "chart": {"type": "bar", "series": low.iter().map(|row| row["qty"].clone()).collect::<Vec<_>>()}}]
    }))?;
    Ok(
        json!({"low_stock": low, "purchase_orders": orders, "html": rendered["html"], "callouts": rendered["callouts"], "error": null}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_a_sku_and_drafts_a_reorder() {
        let scanned = stock(&json!({"codes": ["SKU1", "NOPE"], "inventory": [{"sku": "SKU1", "on_hand": 4}], "mode": "count", "location": "A1"})).unwrap();
        assert_eq!(scanned["matched"].as_array().unwrap().len(), 1);
        assert_eq!(scanned["unknown"].as_array().unwrap().len(), 1);
        let digitized = receipt(&json!({"receipts": [{"id": "r1", "text": "SKU1 2 5.00\nTotal 10.00"}], "sku_map": {"SKU1": "Widget"}})).unwrap();
        assert_eq!(digitized["receipts"][0]["lines"][0]["name"], "Widget");
        let priced =
            receipt(&json!({"receipts": [{"id": "r2", "text": "Widget 2 $5.00\nTotal 10.00"}]}))
                .unwrap();
        assert_eq!(priced["receipts"][0]["lines"][0]["sku"], "Widget");
        assert_eq!(priced["receipts"][0]["lines"][0]["price"], "5.00");
        assert_eq!(priced["receipts"][0]["lines"].as_array().unwrap().len(), 1);
        let order = reorder(&json!({"inventory": [{"sku": "SKU1", "on_hand": 2, "sold": 14}], "sales_window_days": 14, "lead_times": {"SKU1": 7}, "supplier_contacts": {"SKU1": "acme@example.com"}})).unwrap();
        assert_eq!(order["low_stock"][0]["qty"], 5.0);
        assert_eq!(order["purchase_orders"][0]["supplier"], "acme@example.com");
    }
}
