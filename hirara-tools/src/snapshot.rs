//! Versioned JSON snapshots in SQLite.
use crate::util::with_db;
use serde_json::{Value, json};

pub fn run(v: &Value) -> Result<Value, String> {
    let db = v
        .get("db")
        .and_then(Value::as_str)
        .ok_or("db is required")?;
    with_db(db, |conn| {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS snapshots (
            name TEXT NOT NULL,
            version INTEGER NOT NULL,
            taken_at TEXT NOT NULL,
            payload TEXT NOT NULL,
            PRIMARY KEY (name, version)
        )",
        )
        .map_err(|e| e.to_string())?;
        match v.get("op").and_then(Value::as_str).unwrap_or("put") {
            "history" => history(conn, v),
            "diff" => diff(conn, v),
            _ => put(conn, v),
        }
    })
}

fn put(conn: &rusqlite::Connection, v: &Value) -> Result<Value, String> {
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .ok_or("name is required")?;
    let at = v
        .get("at")
        .and_then(Value::as_str)
        .unwrap_or("1970-01-01T00:00:00Z");
    let payload = v.get("payload").cloned().unwrap_or(json!({}));
    let version: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM snapshots WHERE name = ?1",
            [name],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO snapshots (name, version, taken_at, payload) VALUES (?1, ?2, ?3, ?4)",
        (name, version, at, payload.to_string()),
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({"name": name, "version": version, "taken_at": at, "error": null}))
}

fn history(conn: &rusqlite::Connection, v: &Value) -> Result<Value, String> {
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .ok_or("name is required")?;
    let mut stmt = conn
        .prepare("SELECT version, taken_at FROM snapshots WHERE name = ?1 ORDER BY version")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([name], |row| {
            Ok(json!({"version": row.get::<_, i64>(0)?, "taken_at": row.get::<_, String>(1)?}))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(json!({"name": name, "versions": rows, "error": null}))
}

fn diff(conn: &rusqlite::Connection, v: &Value) -> Result<Value, String> {
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .ok_or("name is required")?;
    let from = v
        .get("from")
        .and_then(Value::as_i64)
        .ok_or("from is required")?;
    let to = v
        .get("to")
        .and_then(Value::as_i64)
        .ok_or("to is required")?;
    let left = load(conn, name, from)?;
    let right = load(conn, name, to)?;
    Ok(
        json!({"name": name, "from": from, "to": to, "changes": object_diff(&left, &right), "error": null}),
    )
}

fn load(conn: &rusqlite::Connection, name: &str, version: i64) -> Result<Value, String> {
    let text: String = conn
        .query_row(
            "SELECT payload FROM snapshots WHERE name = ?1 AND version = ?2",
            (name, version),
            |row| row.get(0),
        )
        .map_err(|_| format!("snapshot {name} version {version} was not found"))?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn object_diff(left: &Value, right: &Value) -> Vec<Value> {
    let empty = serde_json::Map::new();
    let a = left.as_object().unwrap_or(&empty);
    let b = right.as_object().unwrap_or(&empty);
    let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
    keys.sort();
    keys.dedup();
    let mut out = Vec::new();
    for key in keys {
        match (a.get(key), b.get(key)) {
            (Some(x), Some(y)) if x == y => {}
            (Some(x), Some(y)) => {
                out.push(json!({"kind": "modified", "key": key, "from": x, "to": y}))
            }
            (Some(x), None) => out.push(json!({"kind": "removed", "key": key, "from": x})),
            (None, Some(y)) => out.push(json!({"kind": "added", "key": key, "to": y})),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_history_and_diff() {
        let path = std::env::temp_dir().join(format!("hirara-snap-{}.db", std::process::id()));
        let db = path.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&db);
        run(&json!({"db": db, "name": "prices", "at": "2026-01-01T00:00:00Z", "payload": {"sku": 10}})).unwrap();
        run(&json!({"db": db, "name": "prices", "at": "2026-02-01T00:00:00Z", "payload": {"sku": 12}})).unwrap();
        let history = run(&json!({"op": "history", "db": db, "name": "prices"})).unwrap();
        assert_eq!(history["versions"].as_array().unwrap().len(), 2);
        let diff =
            run(&json!({"op": "diff", "db": db, "name": "prices", "from": 1, "to": 2})).unwrap();
        assert_eq!(diff["changes"][0]["kind"], "modified");
        let _ = std::fs::remove_file(&db);
    }
}
