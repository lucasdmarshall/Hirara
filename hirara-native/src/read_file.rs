//! Read bytes from a path Python has already resolved inside the roots.
use base64::Engine;
use serde_json::{Value, json};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

pub fn run(v: &Value) -> Result<Value, String> {
    let path = v.get("path").and_then(Value::as_str).unwrap_or("");
    let offset = v.get("offset").and_then(Value::as_u64).unwrap_or(0);
    let cap = v.get("cap").and_then(Value::as_u64).unwrap_or(0) as usize;
    let encoding = v.get("encoding").and_then(Value::as_str).unwrap_or("auto");
    if encoding == "cp1252" {
        return Ok(json!({"fallback": true}));
    }
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) => return Ok(json!({"error": format!("read failed: {e}")})),
    };
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    if offset > 0 {
        file.seek(SeekFrom::Start(offset)).ok();
    }
    let mut chunk = vec![0; cap + 1];
    let n = file.read(&mut chunk).unwrap_or(0);
    chunk.truncate(n);
    let truncated = chunk.len() > cap;
    if truncated {
        chunk.truncate(cap);
    }
    let (content, encoding, is_binary, error) = encode(&chunk, encoding);
    Ok(json!({
        "content": content,
        "encoding": encoding,
        "size": size,
        "bytes_read": chunk.len(),
        "truncated": truncated,
        "is_binary": is_binary,
        "error": error,
    }))
}

fn encode(
    data: &[u8],
    encoding: &str,
) -> (Option<String>, Option<String>, Option<bool>, Option<String>) {
    match encoding {
        "base64" | "b64" => (
            Some(base64::engine::general_purpose::STANDARD.encode(data)),
            Some("base64".into()),
            Some(true),
            None,
        ),
        "auto" | "" => match std::str::from_utf8(data) {
            Ok(text) => (Some(text.into()), Some("utf-8".into()), Some(false), None),
            Err(_) => (
                Some(base64::engine::general_purpose::STANDARD.encode(data)),
                Some("base64".into()),
                Some(true),
                None,
            ),
        },
        "utf-8" | "ascii" | "latin-1" => decode_text(data, encoding),
        _ => (
            None,
            None,
            None,
            Some(format!("unsupported encoding: {encoding}")),
        ),
    }
}

fn decode_text(
    data: &[u8],
    encoding: &str,
) -> (Option<String>, Option<String>, Option<bool>, Option<String>) {
    let text = match encoding {
        "utf-8" => match std::str::from_utf8(data) {
            Ok(t) => t.to_string(),
            Err(e) => {
                return (
                    None,
                    None,
                    Some(true),
                    Some(format!(
                        "decode failed as utf-8: {e}; retry with encoding=base64"
                    )),
                );
            }
        },
        "ascii" => {
            if data.iter().any(|b| *b > 127) {
                return (
                    None,
                    None,
                    Some(true),
                    Some("decode failed as ascii: ordinal not in range(128); retry with encoding=base64".into()),
                );
            }
            String::from_utf8_lossy(data).into_owned()
        }
        "latin-1" => data.iter().map(|b| char::from(*b)).collect(),
        _ => return (None, None, None, Some("fallback".into())),
    };
    (Some(text), Some(encoding.into()), Some(false), None)
}
