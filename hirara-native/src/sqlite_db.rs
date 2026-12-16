//! SQLite execution. The caller has already resolved the path inside the roots.
//! This re-checks the statement allowlist so a direct native call cannot skip it.
use crate::text;
use base64::Engine;
use regex::Regex;
use rusqlite::{Connection, OpenFlags, types::Value as SqlValue};
use serde_json::{Value, json};
use std::sync::OnceLock;
use std::time::Instant;

fn write_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*(INSERT|UPDATE|DELETE|REPLACE|DROP|ALTER|CREATE|TRUNCATE|ATTACH|DETACH|VACUUM|REINDEX|ANALYZE|PRAGMA)\b",
        )
        .expect("write pattern")
    })
}

fn multi_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r";\s*\S").expect("multi pattern"))
}

pub fn run(action: &str, v: &Value) -> Result<Value, String> {
    match action {
        "sqlite_query" => query(v),
        "sqlite_schema" => schema(v),
        _ => Err("unknown native action".into()),
    }
}

fn validate(sql: &str, readonly: bool, max_chars: usize) -> Result<String, String> {
    let cleaned = sql.trim();
    if cleaned.is_empty() {
        return Err("sql is required".into());
    }
    if cleaned.len() > max_chars {
        return Err(format!(
            "sql exceeds max_sql_chars ({} > {max_chars})",
            cleaned.len()
        ));
    }
    if multi_re().is_match(cleaned) {
        return Err("multiple SQL statements are not allowed".into());
    }
    let body = cleaned.trim_end().trim_end_matches(';').trim();
    if body.is_empty() {
        return Err("sql is required".into());
    }
    if readonly && let Some(found) = write_re().captures(body) {
        let word = found.get(1).map(|m| m.as_str()).unwrap_or("?");
        return Err(format!(
            "write/DDL statements are blocked while readonly=true (starts with {word})"
        ));
    }
    Ok(body.to_string())
}

fn open(path: &str, readonly: bool) -> Result<Connection, String> {
    let conn = if path == ":memory:" {
        Connection::open_in_memory()
    } else if readonly {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
    } else {
        Connection::open(path)
    }
    .map_err(|e| format!("connect failed: {e}"))?;
    if readonly {
        let _ = conn.pragma_update(None, "query_only", "ON");
    }
    Ok(conn)
}

fn to_sql(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .map(SqlValue::Integer)
            .or_else(|| n.as_f64().map(SqlValue::Real))
            .unwrap_or_else(|| SqlValue::Text(n.to_string())),
        Value::String(s) => SqlValue::Text(s.clone()),
        other => SqlValue::Text(other.to_string()),
    }
}

fn from_sql(v: SqlValue) -> Value {
    match v {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(n) => json!(n),
        SqlValue::Real(n) => json!(n),
        SqlValue::Text(s) => Value::String(s),
        SqlValue::Blob(b) => json!({
            "__type__": "bytes",
            "base64": base64::engine::general_purpose::STANDARD.encode(b),
        }),
    }
}

type SqlRows = (Vec<String>, Vec<Vec<Value>>, bool, i64);

fn bind_and_rows(
    conn: &Connection,
    sql: &str,
    params: &Value,
    limit: usize,
) -> Result<SqlRows, String> {
    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| format!("query failed: {e}"))?;
    let values: Vec<SqlValue> = match params {
        Value::Array(items) => items.iter().map(to_sql).collect(),
        Value::Null => Vec::new(),
        Value::Object(map) => {
            for (key, value) in map {
                let name = if key.starts_with([':', '@', '$']) {
                    key.clone()
                } else {
                    format!(":{key}")
                };
                let index = stmt
                    .parameter_index(&name)
                    .map_err(|e| format!("query failed: {e}"))?
                    .ok_or_else(|| format!("query failed: unknown parameter {name}"))?;
                stmt.raw_bind_parameter(index, to_sql(value))
                    .map_err(|e| format!("query failed: {e}"))?;
            }
            if stmt.column_count() == 0 {
                let n = stmt
                    .raw_execute()
                    .map_err(|e| format!("query failed: {e}"))?;
                return Ok((Vec::new(), Vec::new(), false, n as i64));
            }
            let columns: Vec<String> = stmt
                .column_names()
                .iter()
                .map(|s| (*s).to_string())
                .collect();
            let mut rows_iter = stmt.raw_query();
            let mut out = Vec::new();
            let mut truncated = false;
            while let Some(row) = rows_iter.next().map_err(|e| format!("query failed: {e}"))? {
                if out.len() == limit {
                    truncated = true;
                    break;
                }
                let mut cells = Vec::with_capacity(columns.len());
                for i in 0..columns.len() {
                    cells.push(from_sql(
                        row.get(i).map_err(|e| format!("query failed: {e}"))?,
                    ));
                }
                out.push(cells);
            }
            let row_count = out.len() as i64;
            return Ok((columns, out, truncated, row_count));
        }
        _ => return Err("params must be a list or object".into()),
    };
    if stmt.column_count() == 0 {
        let n = stmt
            .execute(rusqlite::params_from_iter(values.iter()))
            .map_err(|e| format!("query failed: {e}"))?;
        return Ok((Vec::new(), Vec::new(), false, n as i64));
    }
    let columns: Vec<String> = stmt
        .column_names()
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let mut rows = stmt
        .query(rusqlite::params_from_iter(values.iter()))
        .map_err(|e| format!("query failed: {e}"))?;
    let mut out = Vec::new();
    let mut truncated = false;
    while let Some(row) = rows.next().map_err(|e| format!("query failed: {e}"))? {
        if out.len() == limit {
            truncated = true;
            break;
        }
        let mut cells = Vec::with_capacity(columns.len());
        for i in 0..columns.len() {
            cells.push(from_sql(
                row.get(i).map_err(|e| format!("query failed: {e}"))?,
            ));
        }
        out.push(cells);
    }
    let row_count = out.len() as i64;
    Ok((columns, out, truncated, row_count))
}

fn query(v: &Value) -> Result<Value, String> {
    let started = Instant::now();
    let sql = v.get("sql").and_then(Value::as_str).unwrap_or("");
    let readonly = v.get("readonly").and_then(Value::as_bool).unwrap_or(true);
    let max_chars = v
        .get("max_sql_chars")
        .and_then(Value::as_u64)
        .unwrap_or(100_000) as usize;
    let limit = v.get("max_rows").and_then(Value::as_u64).unwrap_or(200) as usize;
    let path = text(v, "path").unwrap_or("");
    let body = match validate(sql, readonly, max_chars) {
        Ok(body) => body,
        Err(error) => {
            return Ok(
                json!({"error": error, "duration_ms": started.elapsed().as_millis() as u64}),
            );
        }
    };
    if limit == 0 {
        return Ok(json!({"error": "max_rows must be > 0", "sql": body}));
    }
    let params = v.get("params").cloned().unwrap_or(Value::Array(vec![]));
    let conn = match open(path, readonly) {
        Ok(conn) => conn,
        Err(error) => return Ok(json!({"error": error, "sql": body})),
    };
    match bind_and_rows(&conn, &body, &params, limit) {
        Ok((columns, rows, truncated, row_count)) => Ok(json!({
            "sql": body,
            "columns": columns,
            "rows": rows,
            "row_count": row_count,
            "truncated": truncated,
            "duration_ms": started.elapsed().as_millis() as u64,
            "error": null,
        })),
        Err(error) => Ok(json!({
            "sql": body,
            "columns": [],
            "rows": [],
            "row_count": 0,
            "truncated": false,
            "duration_ms": started.elapsed().as_millis() as u64,
            "error": error,
        })),
    }
}

fn quote_ident(name: &str) -> Result<String, String> {
    if name.trim().is_empty() || name.contains('\0') {
        return Err(format!("invalid table name: {name:?}"));
    }
    Ok(format!("\"{}\"", name.replace('"', "\"\"")))
}

fn schema(v: &Value) -> Result<Value, String> {
    let started = Instant::now();
    let path = text(v, "path")?;
    let include_views = v
        .get("include_views")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let include_indexes = v
        .get("include_indexes")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_fks = v
        .get("include_foreign_keys")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_sql = v
        .get("include_sql")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cap = v.get("max_tables").and_then(Value::as_u64).unwrap_or(200) as usize;
    let table = v
        .get("table")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let conn = match open(path, true) {
        Ok(conn) => conn,
        Err(error) => return Ok(json!({"error": error})),
    };
    let types = if include_views {
        vec!["table", "view"]
    } else {
        vec!["table"]
    };
    let mut sql = format!(
        "SELECT name, type, sql FROM sqlite_master WHERE type IN ({}) AND name NOT LIKE 'sqlite_%'",
        types.iter().map(|_| "?").collect::<Vec<_>>().join(",")
    );
    let mut args: Vec<SqlValue> = types
        .into_iter()
        .map(|t| SqlValue::Text(t.into()))
        .collect();
    if let Some(name) = table {
        sql.push_str(" AND name = ?");
        args.push(SqlValue::Text(name.into()));
    }
    sql.push_str(" ORDER BY type, name");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let mapped = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(|e| format!("schema failed: {e}"))?;
    let mut objects = Vec::new();
    for item in mapped {
        objects.push(item.map_err(|e| format!("schema failed: {e}"))?);
    }
    if table.is_some() && objects.is_empty() {
        return Ok(json!({
            "error": format!("table not found: {}", table.unwrap_or("")),
            "tables": [],
            "table_count": 0,
            "truncated": false,
            "duration_ms": started.elapsed().as_millis() as u64,
        }));
    }
    let truncated = objects.len() > cap;
    objects.truncate(cap);
    let mut tables = Vec::new();
    for (name, kind, ddl) in objects {
        let q = quote_ident(&name)?;
        let mut info = json!({
            "name": name,
            "type": kind,
            "columns": columns(&conn, &q)?,
        });
        if include_indexes && kind == "table" {
            info["indexes"] = indexes(&conn, &q)?;
        }
        if include_fks && kind == "table" {
            info["foreign_keys"] = foreign_keys(&conn, &q)?;
        }
        if include_sql {
            info["sql"] = json!(ddl);
        }
        tables.push(info);
    }
    Ok(json!({
        "tables": tables,
        "table_count": tables.len(),
        "truncated": truncated,
        "duration_ms": started.elapsed().as_millis() as u64,
        "error": null,
    }))
}

fn columns(conn: &Connection, quoted: &str) -> Result<Value, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({quoted})"))
        .map_err(|e| format!("schema failed: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok(json!({
                "name": row.get::<_, String>(1)?,
                "type": row.get::<_, Option<String>>(2)?,
                "notnull": row.get::<_, i64>(3)? != 0,
                "pk": row.get::<_, i64>(5)?,
                "default": row.get::<_, Option<String>>(4)?,
            }))
        })
        .map_err(|e| format!("schema failed: {e}"))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| format!("schema failed: {e}"))?);
    }
    Ok(Value::Array(out))
}

fn indexes(conn: &Connection, quoted: &str) -> Result<Value, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA index_list({quoted})"))
        .map_err(|e| format!("schema failed: {e}"))?;
    let listed = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)? != 0,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|e| format!("schema failed: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("schema failed: {e}"))?;
    let mut out = Vec::new();
    for (name, unique, origin) in listed {
        let q = quote_ident(&name)?;
        let mut info = conn
            .prepare(&format!("PRAGMA index_info({q})"))
            .map_err(|e| format!("schema failed: {e}"))?;
        let cols = info
            .query_map([], |row| {
                Ok(json!({"name": row.get::<_, String>(2)?, "seq": row.get::<_, i64>(0)?}))
            })
            .map_err(|e| format!("schema failed: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("schema failed: {e}"))?;
        out.push(json!({"name": name, "unique": unique, "origin": origin, "columns": cols}));
    }
    Ok(Value::Array(out))
}

fn foreign_keys(conn: &Connection, quoted: &str) -> Result<Value, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA foreign_key_list({quoted})"))
        .map_err(|e| format!("schema failed: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "seq": row.get::<_, i64>(1)?,
                "table": row.get::<_, String>(2)?,
                "from": row.get::<_, String>(3)?,
                "to": row.get::<_, String>(4)?,
                "on_update": row.get::<_, String>(5)?,
                "on_delete": row.get::<_, String>(6)?,
            }))
        })
        .map_err(|e| format!("schema failed: {e}"))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| format!("schema failed: {e}"))?);
    }
    Ok(Value::Array(out))
}
