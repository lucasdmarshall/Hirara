//! file_write bytes and file_edit. Python has already confined the path.
use crate::text;
use base64::Engine;
use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

pub fn run(action: &str, v: &Value) -> Result<Value, String> {
    match action {
        "file_put" => file_put(v),
        "file_edit_native" => file_edit(v),
        _ => Err("unknown native action".into()),
    }
}

fn file_put(v: &Value) -> Result<Value, String> {
    let path = text(v, "path")?;
    let append = v.get("append").and_then(Value::as_bool).unwrap_or(false);
    let raw = v.get("data_b64").and_then(Value::as_str).unwrap_or("");
    let data = base64::engine::general_purpose::STANDARD
        .decode(raw)
        .map_err(|e| format!("write failed: {e}"))?;
    let mut opts = OpenOptions::new();
    opts.create(true);
    if append {
        opts.append(true);
    } else {
        opts.write(true).truncate(true);
    }
    match opts.open(path).and_then(|mut file| file.write_all(&data)) {
        Ok(()) => {
            let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            Ok(json!({"bytes_written": data.len(), "size": size, "error": null}))
        }
        Err(e) => Ok(json!({"error": format!("write failed: {e}")})),
    }
}

fn file_edit(v: &Value) -> Result<Value, String> {
    let path = Path::new(text(v, "path")?);
    let max_bytes = v
        .get("max_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(2_000_000) as usize;
    let dry = v.get("dry_run").and_then(Value::as_bool).unwrap_or(false);
    let plan = match edits_of(v) {
        Ok(plan) => plan,
        Err(error) => return Ok(json!({"error": error})),
    };
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(e) => return Ok(json!({"error": format!("read failed: {e}")})),
    };
    if raw.len() > max_bytes {
        return Ok(
            json!({"error": format!("file is larger than CFS_MAX_WRITE_BYTES ({max_bytes})")}),
        );
    }
    if raw.contains(&0) {
        return Ok(
            json!({"error": "file looks binary (contains NUL bytes); file_edit only edits text files"}),
        );
    }
    let text = match String::from_utf8(raw) {
        Ok(text) => text,
        Err(_) => {
            return Ok(json!({"error": "file is not utf-8 text; file_edit only edits text files"}));
        }
    };
    let crlf = text.contains("\r\n") && text.matches("\r\n").count() == text.matches('\n').count();
    let mut work = if crlf {
        text.replace("\r\n", "\n")
    } else {
        text.clone()
    };
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let mut applied = Vec::new();
    for (i, edit) in plan.iter().enumerate() {
        let old = if crlf {
            edit.old.replace("\r\n", "\n")
        } else {
            edit.old.clone()
        };
        let new = if crlf {
            edit.new.replace("\r\n", "\n")
        } else {
            edit.new.clone()
        };
        let count = work.matches(&old).count();
        if count == 0 {
            return Ok(
                json!({"error": format!("edits[{i}].old was not found in {name}; nothing was changed")}),
            );
        }
        if count > 1 && !edit.replace_all {
            return Ok(json!({"error": format!(
                "edits[{i}].old occurs {count} times in {name}; quote more context to make it unique, or set replace_all. Nothing was changed"
            )}));
        }
        let first_line = work[..work.find(&old).unwrap_or(0)].matches('\n').count() + 1;
        if edit.replace_all {
            work = work.replace(&old, &new);
        } else if let Some(pos) = work.find(&old) {
            work.replace_range(pos..pos + old.len(), &new);
        }
        applied.push(json!({
            "index": i,
            "replacements": if edit.replace_all { count } else { 1 },
            "first_line": first_line,
        }));
    }
    let result_text = if crlf {
        work.replace('\n', "\r\n")
    } else {
        work.clone()
    };
    let data = result_text.into_bytes();
    if data.len() > max_bytes {
        return Ok(
            json!({"error": format!("edited file would exceed CFS_MAX_WRITE_BYTES ({max_bytes})")}),
        );
    }
    let original = if crlf {
        text.replace("\r\n", "\n")
    } else {
        text
    };
    let (diff, truncated) = unified(&original, &work, name);
    if !dry && let Err(error) = atomic_write(path, &data) {
        return Ok(json!({"error": error}));
    }
    let replacements: u64 = applied
        .iter()
        .filter_map(|e| e.get("replacements").and_then(Value::as_u64))
        .sum();
    Ok(json!({
        "edits": applied,
        "replacements": replacements,
        "size": data.len(),
        "dry_run": dry,
        "diff": diff,
        "diff_truncated": truncated,
        "error": null,
    }))
}

struct Edit {
    old: String,
    new: String,
    replace_all: bool,
}

fn edits_of(v: &Value) -> Result<Vec<Edit>, String> {
    if v.get("edits").is_some() && v.get("old_string").and_then(Value::as_str).is_some() {
        return Err("give either edits or old_string/new_string, not both".into());
    }
    let list = if let Some(edits) = v.get("edits").and_then(Value::as_array) {
        if edits.is_empty() {
            return Err("edits must be a non-empty list".into());
        }
        edits.clone()
    } else if let Some(old) = v.get("old_string").and_then(Value::as_str) {
        vec![json!({
            "old": old,
            "new": v.get("new_string").and_then(Value::as_str).unwrap_or(""),
            "replace_all": v.get("replace_all").and_then(Value::as_bool).unwrap_or(false),
        })]
    } else {
        return Err("old_string (or edits) is required".into());
    };
    let mut out = Vec::new();
    for (i, edit) in list.iter().enumerate() {
        let Some(obj) = edit.as_object() else {
            return Err(format!("edits[{i}] must be an object with old and new"));
        };
        let old = obj.get("old").and_then(Value::as_str).unwrap_or("");
        if old.is_empty() {
            return Err(format!("edits[{i}].old must be a non-empty string"));
        }
        let Some(new) = obj.get("new").and_then(Value::as_str) else {
            return Err(format!("edits[{i}].new must be a string"));
        };
        if old == new {
            return Err(format!("edits[{i}] changes nothing (old == new)"));
        }
        out.push(Edit {
            old: old.to_string(),
            new: new.to_string(),
            replace_all: obj
                .get("replace_all")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    }
    Ok(out)
}

fn atomic_write(target: &Path, data: &[u8]) -> Result<(), String> {
    let mode = fs::metadata(target)
        .map(|m| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                m.permissions().mode() & 0o7777
            }
            #[cfg(not(unix))]
            {
                let _ = m;
                0o644
            }
        })
        .unwrap_or(0o644);
    let parent = target.parent().unwrap_or(Path::new("."));
    let mut tmp =
        tempfile::NamedTempFile::new_in(parent).map_err(|e| format!("write failed: {e}"))?;
    tmp.write_all(data)
        .map_err(|e| format!("write failed: {e}"))?;
    tmp.as_file().sync_all().ok();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = tmp
            .as_file()
            .metadata()
            .map_err(|e| e.to_string())?
            .permissions();
        perms.set_mode(mode);
        tmp.as_file()
            .set_permissions(perms)
            .map_err(|e| format!("write failed: {e}"))?;
    }
    tmp.persist(target)
        .map_err(|e| format!("write failed: {}", e.error))?;
    Ok(())
}

fn splitlines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

fn unified(old: &str, new: &str, name: &str) -> (String, bool) {
    let a = splitlines(old);
    let b = splitlines(new);
    let mut lines = vec![format!("--- a/{name}"), format!("+++ b/{name}")];
    if a.len() * b.len() <= 250_000 {
        for op in lcs_ops(&a, &b) {
            match op {
                Op::Same => {}
                Op::Del(s) => lines.push(format!("-{s}")),
                Op::Ins(s) => lines.push(format!("+{s}")),
            }
        }
    } else {
        for line in a.iter().filter(|l| !b.contains(l)) {
            lines.push(format!("-{line}"));
        }
        for line in b.iter().filter(|l| !a.contains(l)) {
            lines.push(format!("+{line}"));
        }
    }
    let truncated = lines.len() > 400;
    lines.truncate(400);
    (lines.join("\n"), truncated)
}

enum Op<'a> {
    Same,
    Del(&'a str),
    Ins(&'a str),
}

fn lcs_ops<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<Op<'a>> {
    let n = a.len();
    let m = b.len();
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            out.push(Op::Same);
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            out.push(Op::Del(a[i]));
            i += 1;
        } else {
            out.push(Op::Ins(b[j]));
            j += 1;
        }
    }
    while i < n {
        out.push(Op::Del(a[i]));
        i += 1;
    }
    while j < m {
        out.push(Op::Ins(b[j]));
        j += 1;
    }
    out
}
