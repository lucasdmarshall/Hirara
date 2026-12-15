//! Scan one log file the caller has already resolved and gated.
use fancy_regex::Regex;
use serde_json::{Value, json};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

fn level_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static LEVEL: OnceLock<Regex> = OnceLock::new();
    LEVEL.get_or_init(|| {
        Regex::new(r"(?i)\b(CRITICAL|FATAL|ERROR|WARN(?:ING)?|INFO|DEBUG|TRACE)\b")
            .expect("level pattern")
    })
}

pub fn run(v: &Value) -> Result<Value, String> {
    let path = v
        .get("resolved_path")
        .and_then(Value::as_str)
        .ok_or("resolved_path must be a string")?;
    let lines = v.get("lines").and_then(Value::as_u64).unwrap_or(100) as usize;
    let from_end = v.get("from_end").and_then(Value::as_bool).unwrap_or(true);
    let cap = v
        .get("max_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(2_000_000) as usize;
    let pattern = v
        .get("pattern")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let level = v.get("level").and_then(Value::as_str);
    let regex = match pattern {
        Some(pattern) => match Regex::new(pattern) {
            Ok(regex) => Some(regex),
            Err(_) => return Ok(json!({"fallback": true})),
        },
        None => None,
    };
    let (data, file_size, byte_trunc) = read_window(path, cap, from_end)?;
    let text = decode_chunk(&data, from_end, byte_trunc);
    let raw_lines = split_lines(&text);
    let mut matched = Vec::new();
    for (idx, line) in raw_lines.iter().enumerate() {
        let detected = detect_level(line);
        if level.is_some() && detected.as_deref() != level {
            continue;
        }
        if regex
            .as_ref()
            .is_some_and(|regex| regex.find(line).ok().flatten().is_none())
        {
            continue;
        }
        matched.push(json!({
            "line_number": idx + 1,
            "text": line,
            "level": detected,
        }));
    }
    let line_trunc = matched.len() > lines;
    if from_end && matched.len() > lines {
        matched = matched.split_off(matched.len() - lines);
    } else if !from_end && matched.len() > lines {
        matched.truncate(lines);
    }
    Ok(json!({
        "lines": matched,
        "line_count": matched.len(),
        "total_lines_scanned": raw_lines.len(),
        "truncated": byte_trunc || line_trunc,
        "bytes_read": data.len(),
        "file_size": file_size,
    }))
}

fn read_window(
    path: &str,
    max_bytes: usize,
    from_end: bool,
) -> Result<(Vec<u8>, u64, bool), String> {
    let mut file = File::open(path).map_err(|e| format!("read failed: {e}"))?;
    let size = file
        .metadata()
        .map_err(|e| format!("read failed: {e}"))?
        .len();
    if size == 0 {
        return Ok((Vec::new(), 0, false));
    }
    let read_size = (size as usize).min(max_bytes);
    let truncated = size > max_bytes as u64;
    if from_end && truncated {
        file.seek(SeekFrom::Start(size - read_size as u64))
            .map_err(|e| format!("read failed: {e}"))?;
    }
    let mut data = vec![0; read_size];
    file.read_exact(&mut data)
        .map_err(|e| format!("read failed: {e}"))?;
    Ok((data, size, truncated))
}

fn decode_chunk(data: &[u8], from_end: bool, byte_truncated: bool) -> String {
    let data = if from_end && byte_truncated {
        match data.iter().position(|b| *b == b'\n') {
            Some(nl) if nl + 1 < data.len() => &data[nl + 1..],
            _ => data,
        }
    } else {
        data
    };
    String::from_utf8_lossy(data).into_owned()
}

fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' || bytes[i] == b'\r' {
            lines.push(&text[start..i]);
            if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
            start = i;
        } else {
            i += 1;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

fn detect_level(text: &str) -> Option<String> {
    let caps = level_regex().captures(text).ok()??;
    let raw = caps.get(1)?.as_str().to_ascii_uppercase();
    Some(match raw.as_str() {
        "WARNING" => "WARN".to_string(),
        "FATAL" => "CRITICAL".to_string(),
        other => other.to_string(),
    })
}
