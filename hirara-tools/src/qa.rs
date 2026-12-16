//! Call QA on transcripts the existing transcribe tool already produced.
use crate::util::with_db;
use serde_json::{Value, json};

pub fn transcribe(v: &Value) -> Result<Value, String> {
    let files = v
        .get("files")
        .and_then(Value::as_array)
        .ok_or("files must be a list")?;
    let mut out = Vec::new();
    for file in files {
        let path = file.get("path").and_then(Value::as_str).unwrap_or("");
        let transcript = file.get("transcript").and_then(Value::as_str);
        let mut notes = Vec::new();
        if transcript.unwrap_or("").trim().is_empty() {
            notes.push("needs transcribe");
        }
        if file
            .get("improve_audio")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            notes.push("audio_fix should run before transcribe");
        }
        let segments = file.get("segments").cloned().unwrap_or_else(|| {
            json!([{"start": 0, "end": file.get("duration").cloned().unwrap_or(json!(0)), "text": transcript.unwrap_or("")}])
        });
        out.push(json!({
            "path": path,
            "language": file.get("language").and_then(Value::as_str).unwrap_or("und"),
            "duration": file.get("duration").cloned().unwrap_or(json!(0)),
            "segments": segments,
            "quality_notes": notes,
            "needs_reader": if transcript.is_none() { Some("transcribe") } else { None::<&str> },
        }));
    }
    Ok(json!({"files": out, "error": null}))
}

pub fn score(v: &Value) -> Result<Value, String> {
    let calls = v
        .get("transcripts")
        .and_then(Value::as_array)
        .ok_or("transcripts must be a list")?;
    let rubric = v
        .get("rubric")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let compliance: Vec<String> = v
        .get("compliance_phrases")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(|s| s.to_lowercase()))
                .collect()
        })
        .unwrap_or_default();
    let rules: Vec<String> = v
        .get("action_rules")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_else(|| vec!["TODO".into(), "action:".into()]);
    let mut scored = Vec::new();
    let mut actions = Vec::new();
    for call in calls {
        let segments = call
            .get("segments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut criteria = Vec::new();
        let mut earned = 0.0;
        let mut weight = 0.0;
        for item in &rubric {
            let phrases: Vec<String> = item
                .get("phrases")
                .and_then(Value::as_array)
                .map(|p| {
                    p.iter()
                        .filter_map(|s| s.as_str().map(|s| s.to_lowercase()))
                        .collect()
                })
                .unwrap_or_default();
            let w = item.get("weight").and_then(Value::as_f64).unwrap_or(1.0);
            weight += w;
            let hit = segments.iter().find(|seg| {
                let text = seg
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_lowercase();
                phrases.iter().any(|p| text.contains(p))
            });
            if hit.is_some() {
                earned += w;
            }
            criteria.push(json!({
                "id": item.get("id"),
                "met": hit.is_some(),
                "quote": hit.and_then(|s| s.get("text")).cloned().unwrap_or(Value::Null),
                "at": hit.and_then(|s| s.get("start")).cloned().unwrap_or(Value::Null),
            }));
        }
        let mut missing = Vec::new();
        let blob = segments
            .iter()
            .filter_map(|s| s.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        for phrase in &compliance {
            if !blob.contains(phrase) {
                missing.push(phrase.clone());
            }
        }
        for seg in &segments {
            let text = seg.get("text").and_then(Value::as_str).unwrap_or("");
            if rules
                .iter()
                .any(|rule| text.to_lowercase().contains(&rule.to_lowercase()))
            {
                actions.push(json!({
                    "call": call.get("id"),
                    "text": text,
                    "at": seg.get("start"),
                }));
            }
        }
        let points = if weight == 0.0 {
            0.0
        } else {
            (earned / weight * 100.0).round()
        };
        scored.push(json!({
            "id": call.get("id"),
            "score": points,
            "criteria": criteria,
            "missing_compliance": missing,
        }));
    }
    let summary = format!("{} calls, {} action items", scored.len(), actions.len());
    Ok(json!({
        "calls": scored,
        "action_items": actions,
        "summary": summary,
        "callouts": [{"tool": "chart_render", "why": "score distribution"}, {"tool": "html_to_pdf", "why": "team PDF"}],
        "error": null,
    }))
}

pub fn tracker(v: &Value) -> Result<Value, String> {
    let db = v
        .get("db")
        .and_then(Value::as_str)
        .ok_or("db is required")?;
    with_db(db, |conn| {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS actions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            title TEXT NOT NULL,
            owner TEXT,
            due TEXT,
            status TEXT NOT NULL
        )",
        )
        .map_err(|e| e.to_string())?;
        if let Some(items) = v.get("items").and_then(Value::as_array) {
            for item in items {
                conn.execute(
                    "INSERT INTO actions (title, owner, due, status) VALUES (?1, ?2, ?3, 'open')",
                    (
                        item.get("title").and_then(Value::as_str).unwrap_or(""),
                        item.get("owner").and_then(Value::as_str).unwrap_or(""),
                        item.get("due").and_then(Value::as_str).unwrap_or(""),
                    ),
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if let Some(id) = v.get("done_id").and_then(Value::as_i64) {
            conn.execute("UPDATE actions SET status = 'done' WHERE id = ?1", [id])
                .map_err(|e| e.to_string())?;
        }
        let now = v.get("now").and_then(Value::as_str).unwrap_or("");
        let mut stmt = conn
            .prepare("SELECT id, title, owner, due, status FROM actions ORDER BY id")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let mut open = Vec::new();
        let mut done = Vec::new();
        let mut overdue = Vec::new();
        for (id, title, owner, due, status) in rows {
            let item =
                json!({"id": id, "title": title, "owner": owner, "due": due, "status": status});
            if status == "done" {
                done.push(item);
            } else if !now.is_empty() && !due.is_empty() && due.as_str() < now {
                overdue.push(item);
            } else {
                open.push(item);
            }
        }
        Ok(json!({"open": open, "done": done, "overdue": overdue, "error": null}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_a_quoted_phrase_and_tracks_the_action() {
        let scored = score(&json!({
            "transcripts": [{"id": "c1", "segments": [
                {"start": 12, "text": "I am sorry about the delay"},
                {"start": 40, "text": "TODO call the warehouse"}
            ]}],
            "rubric": [{"id": "empathy", "phrases": ["sorry"], "weight": 1}],
            "compliance_phrases": ["sorry"],
            "action_rules": ["TODO"]
        }))
        .unwrap();
        assert_eq!(scored["calls"][0]["score"], 100.0);
        assert_eq!(scored["calls"][0]["criteria"][0]["at"], 12);
        assert_eq!(scored["action_items"][0]["text"], "TODO call the warehouse");
        let db = std::env::temp_dir().join(format!("hirara-qa-{}.db", std::process::id()));
        let path = db.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&path);
        let listed = tracker(&json!({
            "db": path,
            "now": "2026-04-02",
            "items": [
                {"title": "call warehouse", "owner": "sam", "due": "2026-04-01"},
                {"title": "send recap", "owner": "sam", "due": "2026-04-10"}
            ]
        }))
        .unwrap();
        assert_eq!(listed["overdue"].as_array().unwrap().len(), 1);
        assert_eq!(listed["open"].as_array().unwrap().len(), 1);
        let _ = std::fs::remove_file(&path);
    }
}
