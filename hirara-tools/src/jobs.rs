//! A recurring job runner. `schedule` only stores reminders; this records due
//! runs and their results. The caller supplies the tool result after it runs.
use crate::util::with_db;
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime, UtcOffset};

pub fn run(v: &Value) -> Result<Value, String> {
    let db = v
        .get("db")
        .and_then(Value::as_str)
        .ok_or("db is required")?;
    with_db(db, |conn| {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS jobs (
            name TEXT PRIMARY KEY,
            tool TEXT NOT NULL,
            args TEXT NOT NULL,
            schedule TEXT NOT NULL,
            next_run TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS job_runs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            started_at TEXT NOT NULL,
            status TEXT NOT NULL,
            result TEXT
        );",
        )
        .map_err(|e| e.to_string())?;
        match v.get("op").and_then(Value::as_str).unwrap_or("create") {
            "tick" => tick(conn, v),
            "complete" => complete(conn, v),
            "history" => history(conn, v),
            _ => create(conn, v),
        }
    })
}

fn create(conn: &rusqlite::Connection, v: &Value) -> Result<Value, String> {
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .ok_or("name is required")?;
    let tool = v
        .get("tool")
        .and_then(Value::as_str)
        .ok_or("tool is required")?;
    let args = v.get("args").cloned().unwrap_or(json!({}));
    let schedule = if let Some(secs) = v.get("interval_secs").and_then(Value::as_u64) {
        format!("interval:{secs}")
    } else {
        v.get("cron")
            .and_then(Value::as_str)
            .unwrap_or("0 * * * *")
            .to_string()
    };
    let now = parse_now(v.get("now").and_then(Value::as_str))?;
    let next = next_after(&schedule, now)?;
    conn.execute(
        "INSERT INTO jobs (name, tool, args, schedule, next_run) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(name) DO UPDATE SET tool = excluded.tool, args = excluded.args, schedule = excluded.schedule, next_run = excluded.next_run",
        (name, tool, args.to_string(), schedule, stamp(next)?),
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({"name": name, "tool": tool, "next_run": stamp(next)?, "error": null}))
}

fn tick(conn: &rusqlite::Connection, v: &Value) -> Result<Value, String> {
    let now = parse_now(v.get("now").and_then(Value::as_str))?;
    let mut stmt = conn
        .prepare("SELECT name, tool, args, schedule, next_run FROM jobs")
        .map_err(|e| e.to_string())?;
    let jobs = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut due = Vec::new();
    for (name, tool, args, schedule, next_run) in jobs {
        let next = parse_rfc3339(&next_run)?;
        if next > now {
            continue;
        }
        conn.execute(
            "INSERT INTO job_runs (name, started_at, status, result) VALUES (?1, ?2, 'running', NULL)",
            (&name, stamp(now)?),
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        let following = next_after(&schedule, now)?;
        conn.execute(
            "UPDATE jobs SET next_run = ?1 WHERE name = ?2",
            (stamp(following)?, &name),
        )
        .map_err(|e| e.to_string())?;
        due.push(json!({"run_id": id, "name": name, "tool": tool, "args": redact_args(&args)}));
    }
    Ok(json!({"due": due, "error": null}))
}

fn complete(conn: &rusqlite::Connection, v: &Value) -> Result<Value, String> {
    let id = v
        .get("run_id")
        .and_then(Value::as_i64)
        .ok_or("run_id is required")?;
    let result = v.get("result").cloned().unwrap_or(json!({}));
    let status = v.get("status").and_then(Value::as_str).unwrap_or("ok");
    let changed = conn
        .execute(
            "UPDATE job_runs SET status = ?1, result = ?2 WHERE id = ?3",
            (status, result.to_string(), id),
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err(format!("run {id} was not found"));
    }
    Ok(json!({"run_id": id, "status": status, "error": null}))
}

fn history(conn: &rusqlite::Connection, v: &Value) -> Result<Value, String> {
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .ok_or("name is required")?;
    let mut stmt = conn
        .prepare("SELECT id, started_at, status, result FROM job_runs WHERE name = ?1 ORDER BY id")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([name], |row| {
            Ok(json!({
                "run_id": row.get::<_, i64>(0)?,
                "started_at": row.get::<_, String>(1)?,
                "status": row.get::<_, String>(2)?,
                "result": row.get::<_, Option<String>>(3)?,
            }))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(json!({"name": name, "runs": rows, "error": null}))
}

fn parse_rfc3339(text: &str) -> Result<OffsetDateTime, String> {
    OffsetDateTime::parse(text, &Rfc3339)
        .map(|t| t.to_offset(UtcOffset::UTC))
        .map_err(|e| e.to_string())
}

fn stamp(t: OffsetDateTime) -> Result<String, String> {
    t.format(&Rfc3339).map_err(|e| e.to_string())
}

fn redact_args(raw: &str) -> Value {
    let mut value = serde_json::from_str::<Value>(raw).unwrap_or(json!({}));
    if let Some(object) = value.as_object_mut() {
        for key in ["password", "secret", "token", "api_key", "authorization"] {
            if object.contains_key(key) {
                object.insert(key.to_string(), json!("[redacted]"));
            }
        }
    }
    value
}

fn parse_now(raw: Option<&str>) -> Result<OffsetDateTime, String> {
    match raw {
        Some(text) => parse_rfc3339(text),
        None => Ok(OffsetDateTime::now_utc()),
    }
}

fn next_after(schedule: &str, now: OffsetDateTime) -> Result<OffsetDateTime, String> {
    if let Some(secs) = schedule.strip_prefix("interval:") {
        let secs: i64 = secs
            .parse()
            .map_err(|_| format!("bad interval {schedule}"))?;
        return now
            .checked_add(Duration::seconds(secs.max(1)))
            .ok_or_else(|| "interval overflow".into());
    }
    let mut cursor = now
        .checked_add(Duration::minutes(1))
        .ok_or("schedule overflow")?;
    for _ in 0..60 * 24 * 8 {
        if cron_match(schedule, cursor) {
            return Ok(cursor);
        }
        cursor = cursor
            .checked_add(Duration::minutes(1))
            .ok_or("schedule overflow")?;
    }
    Err(format!("cron {schedule} did not match within 8 days"))
}

fn cron_match(cron: &str, ts: OffsetDateTime) -> bool {
    let parts: Vec<&str> = cron.split_whitespace().collect();
    if parts.len() != 5 {
        return false;
    }
    field_match(parts[0], u32::from(ts.minute()))
        && field_match(parts[1], u32::from(ts.hour()))
        && parts[2] == "*"
        && parts[3] == "*"
        && parts[4] == "*"
}

fn field_match(field: &str, value: u32) -> bool {
    if field == "*" {
        return true;
    }
    if let Some(step) = field.strip_prefix("*/") {
        let n: u32 = step.parse().unwrap_or(0);
        return n > 0 && value.is_multiple_of(n);
    }
    field.parse::<u32>().ok() == Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_job_runs_and_keeps_history() {
        let db = std::env::temp_dir().join(format!("hirara-jobs-{}.db", std::process::id()));
        let path = db.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&path);
        run(&json!({
            "db": path, "name": "digest", "tool": "report_build", "args": {"period": "day"},
            "interval_secs": 3600, "now": "2026-03-01T00:00:00Z"
        }))
        .unwrap();
        let early = run(&json!({"op": "tick", "db": path, "now": "2026-03-01T00:30:00Z"})).unwrap();
        assert!(early["due"].as_array().unwrap().is_empty());
        let due = run(&json!({"op": "tick", "db": path, "now": "2026-03-01T01:00:01Z"})).unwrap();
        let id = due["due"][0]["run_id"].as_i64().unwrap();
        run(&json!({"op": "complete", "db": path, "run_id": id, "result": {"ok": true}})).unwrap();
        let history = run(&json!({"op": "history", "db": path, "name": "digest"})).unwrap();
        assert_eq!(history["runs"][0]["status"], "ok");
        let _ = std::fs::remove_file(&path);
    }
}
