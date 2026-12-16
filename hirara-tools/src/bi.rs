//! KPI reports from read-only query results. The SQL itself runs in
//! database_query. This tool checks the statement, computes deltas, and renders.
use crate::notify;
use crate::report;
use hirara_policy::engine::batch_digest;
use serde_json::{Value, json};

pub fn build(v: &Value) -> Result<Value, String> {
    let template = v.get("template").ok_or("template is required")?;
    let queries = template
        .get("queries")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut log = Vec::new();
    for query in &queries {
        let sql = query.get("sql").and_then(Value::as_str).unwrap_or("");
        if let Err(error) = readonly_sql(sql) {
            return Ok(json!({"error": error, "query_log": log}));
        }
        log.push(json!({"name": query.get("name"), "sql": sql}));
    }
    let results = v.get("results").cloned().unwrap_or(json!({}));
    let compare = v.get("compare_to").cloned().unwrap_or(json!({}));
    if results.as_object().is_some_and(|map| map.is_empty()) {
        return Ok(json!({"needs_reader": "database_query", "query_log": log, "error": null}));
    }
    let mut kpis = Vec::new();
    let mut anomalies = Vec::new();
    for kpi in template
        .get("kpis")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = kpi.get("name").and_then(Value::as_str).unwrap_or("kpi");
        let query = kpi.get("query").and_then(Value::as_str).unwrap_or(name);
        let current = aggregate(
            results.get(query),
            kpi.get("agg").and_then(Value::as_str).unwrap_or("sum"),
        );
        let previous = aggregate(
            compare.get(query),
            kpi.get("agg").and_then(Value::as_str).unwrap_or("sum"),
        );
        let delta = current - previous;
        let pct = if previous.abs() < f64::EPSILON {
            0.0
        } else {
            (delta / previous * 100.0).round()
        };
        if pct.abs() >= 20.0 {
            anomalies.push(json!({"kpi": name, "delta_pct": pct}));
        }
        kpis.push(json!({"name": name, "value": current, "previous": previous, "delta": delta, "delta_pct": pct}));
    }
    let rendered = report::run(&json!({
        "title": template.get("name").and_then(Value::as_str).unwrap_or("Report"),
        "sections": [{"title": v.get("period").and_then(Value::as_str).unwrap_or("period"), "table": {"headers": ["KPI", "Value", "Delta %"], "rows": kpis.iter().map(|k| json!([k["name"], k["value"], k["delta_pct"]])).collect::<Vec<_>>()}, "chart": template.get("charts").and_then(Value::as_array).and_then(|c| c.first()).cloned().unwrap_or(json!({"type": "bar"}))}],
        "format": v.get("format").and_then(Value::as_str).unwrap_or("html")
    }))?;
    Ok(
        json!({"kpis": kpis, "anomalies": anomalies, "html": rendered["html"], "query_log": log, "callouts": rendered["callouts"], "error": null}),
    )
}

fn readonly_sql(sql: &str) -> Result<(), String> {
    let body = sql.trim().trim_end_matches(';').trim();
    if body.is_empty() {
        return Err("sql is required".into());
    }
    if body.to_ascii_lowercase().contains("load_extension") {
        return Err("report queries must be read-only SELECT".into());
    }
    let dialect = sqlparser::dialect::SQLiteDialect {};
    let ast = sqlparser::parser::Parser::parse_sql(&dialect, body)
        .map_err(|_| "report queries must be read-only SELECT".to_string())?;
    if ast.len() != 1 || !statement_readonly(&ast[0]) {
        return Err("report queries must be read-only SELECT".into());
    }
    Ok(())
}

fn statement_readonly(stmt: &sqlparser::ast::Statement) -> bool {
    match stmt {
        sqlparser::ast::Statement::Query(query) => query_readonly(query),
        _ => false,
    }
}

fn query_readonly(query: &sqlparser::ast::Query) -> bool {
    if let Some(with) = &query.with {
        for cte in &with.cte_tables {
            if !query_readonly(&cte.query) {
                return false;
            }
        }
    }
    set_readonly(&query.body)
}

fn set_readonly(expr: &sqlparser::ast::SetExpr) -> bool {
    match expr {
        sqlparser::ast::SetExpr::Select(_)
        | sqlparser::ast::SetExpr::Values(_)
        | sqlparser::ast::SetExpr::Table(_) => true,
        sqlparser::ast::SetExpr::Query(query) => query_readonly(query),
        sqlparser::ast::SetExpr::SetOperation { left, right, .. } => {
            set_readonly(left) && set_readonly(right)
        }
        sqlparser::ast::SetExpr::Insert(_)
        | sqlparser::ast::SetExpr::Update(_)
        | sqlparser::ast::SetExpr::Delete(_)
        | sqlparser::ast::SetExpr::Merge(_) => false,
    }
}

fn aggregate(result: Option<&Value>, agg: &str) -> f64 {
    let rows = result.and_then(|v| v.get("rows")).and_then(Value::as_array);
    let nums: Vec<f64> = rows
        .into_iter()
        .flatten()
        .filter_map(|row| {
            row.as_array()
                .and_then(|cells| cells.first())
                .and_then(Value::as_f64)
                .or_else(|| {
                    row.as_array()
                        .and_then(|cells| cells.first())
                        .and_then(Value::as_i64)
                        .map(|n| n as f64)
                })
        })
        .collect();
    match agg {
        "count" => nums.len() as f64,
        _ => nums.iter().sum(),
    }
}

pub fn deliver(v: &Value) -> Result<Value, String> {
    let recipients = v
        .get("recipients")
        .and_then(Value::as_array)
        .ok_or("recipients must be a list")?;
    let message = v
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Report attached");
    let previews: Vec<Value> = recipients.iter().map(|to| {
        notify::run(&json!({"to": to.as_str().unwrap_or(""), "subject": "Report", "body": message, "connector": v.get("connector").and_then(Value::as_str).unwrap_or("mail")})).unwrap_or(json!({}))
    }).collect();
    let calls: Vec<Value> = recipients
        .iter()
        .map(|to| json!({"to": to, "message": message}))
        .collect();
    let refs: Vec<(&str, &Value)> = calls.iter().map(|call| ("report_deliver", call)).collect();
    let digest = batch_digest(&refs);
    let decision = match crate::approval::preview_or_commit(&digest, v) {
        Ok(held) => held,
        Err(reason) => {
            return Ok(json!({
                "status": "preview",
                "preview_token": crate::approval::issue(&digest, crate::approval::ttl_of(v)),
                "previews": previews,
                "error": format!("preview token was {reason}"),
            }));
        }
    };
    if let Some(token) = decision {
        return Ok(json!({
            "status": "preview",
            "preview_token": token,
            "previews": previews,
            "error": null,
        }));
    }
    Ok(
        json!({"status": "delivered", "batch_hash": digest, "connector_call": {"tool": "connector_call", "args": {"action": "deliver_report", "recipients": recipients}}, "error": null}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_a_revenue_jump_and_blocks_a_write() {
        let blocked = build(&json!({"template": {"queries": [{"name": "x", "sql": "DELETE FROM sales"}]}, "results": {"x": {"rows": [[1]]}}})).unwrap();
        assert!(blocked["error"].as_str().unwrap().contains("read-only"));
        let report = build(&json!({
            "template": {"name": "weekly", "queries": [{"name": "revenue", "sql": "SELECT amount FROM sales"}], "kpis": [{"name": "revenue", "query": "revenue", "agg": "sum"}]},
            "results": {"revenue": {"rows": [[80], [40]]}},
            "compare_to": {"revenue": {"rows": [[50]]}},
            "period": "2026-W14"
        })).unwrap();
        assert_eq!(report["kpis"][0]["value"], 120.0);
        assert_eq!(report["anomalies"][0]["kpi"], "revenue");
        assert!(!report["query_log"].as_array().unwrap().is_empty());
        let preview =
            deliver(&json!({"recipients": ["cfo@example.com"], "message": "Weekly"})).unwrap();
        assert_eq!(preview["status"], "preview");
    }
}
