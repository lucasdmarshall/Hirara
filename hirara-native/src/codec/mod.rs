//! Byte and token codecs. Python still applies permissions and size config.
mod decode;
mod hash;
mod html_entities;
mod jwt;
mod name_aliases;

use serde_json::Value;

pub fn run(action: &str, request: &Value) -> Result<Value, String> {
    match action {
        "decode" => Ok(decode::run(request)),
        "hash" => Ok(hash::run(request)),
        "jwt_inspect" => Ok(jwt::inspect(request)),
        "jwt_decode" => Ok(jwt::decode(request)),
        _ => Err("unknown native action".into()),
    }
}

pub(super) fn char_len(s: &str) -> usize {
    s.chars().count()
}

pub(super) fn take_chars(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map(|(i, _)| &s[..i]).unwrap_or(s)
}

/// Python `s if len(s) <= full else s[:keep] + "…"`.
pub(super) fn clip(s: &str, full: usize, keep: usize) -> String {
    if char_len(s) <= full {
        s.to_string()
    } else {
        format!("{}…", take_chars(s, keep))
    }
}

pub(super) fn strip_ws(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

pub(super) fn usize_field(v: &Value, key: &str, default: usize) -> Result<usize, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(n)) => n
            .as_u64()
            .map(|n| n as usize)
            .ok_or_else(|| format!("{key} must be a non-negative integer")),
        Some(_) => Err(format!("{key} must be a non-negative integer")),
    }
}

pub(super) fn py_repr(s: &str) -> String {
    let double = s.contains('\'') && !s.contains('"');
    let quote = if double { '"' } else { '\'' };
    let mut out = String::from(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' if !double => out.push_str("\\'"),
            '"' if double => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if py_printable(c) => out.push(c),
            c if (c as u32) < 0x100 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) < 0x10000 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push_str(&format!("\\U{:08x}", c as u32)),
        }
    }
    out.push(quote);
    out
}

fn py_printable(c: char) -> bool {
    if c == ' ' {
        return true;
    }
    let u = c as u32;
    if u < 32 || u == 0x7f || (0x80..=0x9f).contains(&u) {
        return false;
    }
    // Format, surrogate, private-use and unassigned characters are not printable.
    // Space separators other than U+0020 (nbsp, and the like) are not either.
    if c.is_control() {
        return false;
    }
    !matches!(
        u,
        0xa0 | 0xad | 0x200b..=0x200f | 0x2028..=0x202f | 0x2060..=0x206f | 0xfeff
    )
}

/// `errors="ignore"`: drop invalid and truncated sequences, do not insert U+FFFD.
pub(super) fn utf8_ignore(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        match std::str::from_utf8(&bytes[i..]) {
            Ok(s) => {
                out.push_str(s);
                break;
            }
            Err(err) => {
                let valid = err.valid_up_to();
                out.push_str(std::str::from_utf8(&bytes[i..i + valid]).unwrap());
                match err.error_len() {
                    Some(len) => i += valid + len,
                    None => break,
                }
            }
        }
    }
    out
}

pub(super) fn b64_pad(s: &str) -> String {
    let n = char_len(s) % 4;
    let pad = if n == 0 { 0 } else { 4 - n };
    let mut out = String::with_capacity(s.len() + pad);
    out.push_str(s);
    out.extend(std::iter::repeat_n('=', pad));
    out
}

/// Python `binascii.a2b_base64` with `validate=False`.
/// `urlsafe` translates `-`/`_`; the standard alphabet ignores them.
/// Padding that completes a quantum stops the decode and drops the tail.
pub(super) fn b64_decode(s: &str, urlsafe: bool) -> Result<Vec<u8>, String> {
    if !s.is_ascii() {
        return Err("string argument should contain only ASCII characters".into());
    }
    let mut out = Vec::new();
    let mut quad_pos: u8 = 0;
    let mut left: u8 = 0;
    let mut pads: u8 = 0;
    for &byte in s.as_bytes() {
        if byte == b'=' {
            if quad_pos >= 2 {
                pads += 1;
                if quad_pos + pads >= 4 {
                    return Ok(out);
                }
            }
            continue;
        }
        let Some(val) = b64_val(byte as char, urlsafe) else {
            continue;
        };
        let val = val as u8;
        pads = 0;
        match quad_pos {
            0 => {
                quad_pos = 1;
                left = val;
            }
            1 => {
                quad_pos = 2;
                out.push((left << 2) | (val >> 4));
                left = val & 0x0f;
            }
            2 => {
                quad_pos = 3;
                out.push((left << 4) | (val >> 2));
                left = val & 0x03;
            }
            _ => {
                quad_pos = 0;
                out.push((left << 6) | val);
                left = 0;
            }
        }
    }
    if quad_pos == 1 {
        let n = (out.len() / 3) * 4 + 1;
        return Err(format!(
            "Invalid base64-encoded string: number of data characters ({n}) cannot be 1 more than a multiple of 4"
        ));
    }
    if quad_pos != 0 {
        return Err("Incorrect padding".into());
    }
    Ok(out)
}

fn b64_val(ch: char, urlsafe: bool) -> Option<u32> {
    Some(match ch {
        'A'..='Z' => ch as u32 - 'A' as u32,
        'a'..='z' => ch as u32 - 'a' as u32 + 26,
        '0'..='9' => ch as u32 - '0' as u32 + 52,
        '+' => 62,
        '/' => 63,
        '-' if urlsafe => 62,
        '_' if urlsafe => 63,
        _ => return None,
    })
}

pub(super) fn b64_encode(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(data)
}

pub(super) fn to_hex(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(data.len() * 2);
    for b in data {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0xf) as usize] as char);
    }
    s
}
