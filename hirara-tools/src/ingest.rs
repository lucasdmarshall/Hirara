//! Deduped intake. Plain text and mbox bodies are read here. PDF, images,
//! Office files and .eml are routed to the existing Python readers.
use crate::util::{sha256_hex, with_db};
use serde_json::{Value, json};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub fn run(v: &Value) -> Result<Value, String> {
    let path = v
        .get("path")
        .and_then(Value::as_str)
        .ok_or("path is required")?;
    let since = v.get("since").and_then(Value::as_str);
    let texts = v.get("texts").cloned().unwrap_or(json!({}));
    let roots: Vec<PathBuf> = v
        .get("roots")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|r| r.as_str().map(PathBuf::from))
                .collect()
        })
        .unwrap_or_default();
    if roots.is_empty() {
        return Err("roots is required".into());
    }
    let mut items = Vec::new();
    let mut seen_here = std::collections::HashSet::new();
    collect(
        Path::new(path),
        Path::new(path),
        since,
        &texts,
        &roots,
        &mut items,
    )?;
    let db = v.get("dedupe_db").and_then(Value::as_str);
    let mut duplicates = 0;
    if let Some(db) = db {
        with_db(db, |conn| {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS ingested (sha256 TEXT PRIMARY KEY, path TEXT NOT NULL)",
            )
            .map_err(|e| e.to_string())?;
            for item in &mut items {
                let hash = item["sha256"].as_str().unwrap_or("");
                if !seen_here.insert(hash.to_string()) {
                    item["duplicate_of"] = json!("batch");
                    duplicates += 1;
                    continue;
                }
                let known: Result<String, _> = conn.query_row(
                    "SELECT path FROM ingested WHERE sha256 = ?1",
                    [hash],
                    |row| row.get(0),
                );
                if let Ok(first) = known {
                    item["duplicate_of"] = json!(first);
                    duplicates += 1;
                } else {
                    conn.execute(
                        "INSERT INTO ingested (sha256, path) VALUES (?1, ?2)",
                        (hash, item["path"].as_str().unwrap_or("")),
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        })?;
    }
    Ok(json!({
        "items": items,
        "count": items.len(),
        "duplicates": duplicates,
        "error": null,
    }))
}

fn allowed(path: &Path, roots: &[PathBuf]) -> Result<(), String> {
    let canon = path.canonicalize().map_err(|e| e.to_string())?;
    if roots.iter().any(|root| {
        root.canonicalize()
            .ok()
            .is_some_and(|root| canon.starts_with(&root))
    }) {
        Ok(())
    } else {
        Err("path is outside the allowed roots".into())
    }
}

fn collect(
    root: &Path,
    current: &Path,
    since: Option<&str>,
    texts: &Value,
    roots: &[PathBuf],
    out: &mut Vec<Value>,
) -> Result<(), String> {
    allowed(current, roots)?;
    let meta = fs::metadata(current).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        for entry in fs::read_dir(current).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            collect(root, &entry.path(), since, texts, roots, out)?;
        }
        return Ok(());
    }
    if let Some(since) = since
        && let Some(modified) = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        && let Ok(cutoff) =
            time::OffsetDateTime::parse(since, &time::format_description::well_known::Rfc3339)
        && (modified.as_secs() as i64) < cutoff.unix_timestamp()
    {
        return Ok(());
    }
    let name = current.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.ends_with(".zip") {
        return collect_zip(root, current, texts, out);
    }
    if name.ends_with(".mbox") {
        return collect_mbox(root, current, texts, out);
    }
    push_file(root, current, texts, out)
}

fn push_file(root: &Path, path: &Path, texts: &Value, out: &mut Vec<Value>) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    let route = route_for(&rel);
    let override_text = texts.get(&rel).and_then(Value::as_str).map(str::to_string);
    let (text, needs) = if route == "text" {
        (Some(String::from_utf8_lossy(&bytes).into_owned()), None)
    } else if let Some(text) = override_text {
        (Some(text), Some(route))
    } else {
        (None, Some(route))
    };
    out.push(json!({
        "path": rel,
        "sha256": sha256_hex(&bytes),
        "route": route,
        "needs_reader": needs,
        "text": text,
        "duplicate_of": null,
    }));
    Ok(())
}

pub fn route_for(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".pdf") {
        "pdf_read"
    } else if lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".tif")
        || lower.ends_with(".tiff")
        || lower.ends_with(".webp")
    {
        "ocr_read"
    } else if lower.ends_with(".docx") || lower.ends_with(".xlsx") || lower.ends_with(".pptx") {
        "office_read"
    } else if lower.ends_with(".eml") || lower.ends_with(".msg") {
        "email_read"
    } else {
        "text"
    }
}

fn collect_zip(
    root: &Path,
    path: &Path,
    texts: &Value,
    out: &mut Vec<Value>,
) -> Result<(), String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let rel_root = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().map_err(|e| e.to_string())?.replace('\\', "/");
        if name.split('/').any(|p| p == "..") || name.starts_with('/') {
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        let rel = format!("{rel_root}/{name}");
        let route = route_for(&name);
        let text = texts.get(&rel).and_then(Value::as_str).map(str::to_string);
        let (body, needs) = if route == "text" {
            (Some(String::from_utf8_lossy(&bytes).into_owned()), None)
        } else {
            (text, Some(route))
        };
        out.push(json!({
            "path": rel,
            "sha256": sha256_hex(&bytes),
            "route": route,
            "needs_reader": needs,
            "text": body,
            "duplicate_of": null,
        }));
    }
    Ok(())
}

fn collect_mbox(
    root: &Path,
    path: &Path,
    texts: &Value,
    out: &mut Vec<Value>,
) -> Result<(), String> {
    let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    for (i, message) in split_mbox(&raw).into_iter().enumerate() {
        let key = format!("{rel}#{i}");
        let body = texts
            .get(&key)
            .and_then(Value::as_str)
            .unwrap_or(&message)
            .to_string();
        out.push(json!({
            "path": key,
            "sha256": sha256_hex(message.as_bytes()),
            "route": "email_read",
            "needs_reader": "email_read",
            "text": body,
            "duplicate_of": null,
        }));
    }
    Ok(())
}

fn split_mbox(raw: &str) -> Vec<String> {
    let mut messages = Vec::new();
    let mut current = String::new();
    for line in raw.lines() {
        if line.starts_with("From ") && !current.is_empty() {
            messages.push(std::mem::take(&mut current));
        }
        current.push_str(line);
        current.push('\n');
    }
    if !current.trim().is_empty() {
        messages.push(current);
    }
    messages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_and_dedupes_a_folder() {
        let dir = std::env::temp_dir().join(format!("hirara-ingest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("note.txt"), "hello").unwrap();
        fs::write(dir.join("scan.pdf"), b"%PDF-1.4").unwrap();
        let db = dir.join("dedupe.db");
        let v = run(&json!({
            "path": dir.to_string_lossy(),
            "roots": [dir.to_string_lossy()],
            "dedupe_db": db.to_string_lossy(),
            "texts": {"scan.pdf": "Invoice 1"}
        }))
        .unwrap();
        assert_eq!(v["count"], 2);
        let pdf = v["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["route"] == "pdf_read")
            .unwrap();
        assert_eq!(pdf["text"], "Invoice 1");
        assert_eq!(pdf["needs_reader"], "pdf_read");
        let again = run(&json!({
            "path": dir.to_string_lossy(),
            "roots": [dir.to_string_lossy()],
            "dedupe_db": db.to_string_lossy()
        }))
        .unwrap();
        assert_eq!(again["duplicates"], 2);
        let _ = fs::remove_dir_all(&dir);
    }
}
