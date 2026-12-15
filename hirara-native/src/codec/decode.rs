use super::html_entities::HTML5;
use super::name_aliases::ALIASES;
use super::{
    b64_decode, b64_encode, b64_pad, char_len, clip, py_repr, strip_ws, take_chars, usize_field,
    utf8_ignore,
};
use serde::Serialize;
use serde_json::{Value, json};

const FORMATS: &[&str] = &[
    "auto",
    "base64",
    "base64url",
    "hex",
    "url",
    "html",
    "unicode_escape",
];

#[derive(Serialize)]
struct Out {
    input: Option<String>,
    format: Option<String>,
    detected_format: Option<String>,
    output: Option<String>,
    output_encoding: Option<String>,
    is_binary: Option<bool>,
    input_chars: Option<usize>,
    output_bytes: Option<usize>,
    truncated: bool,
    error: Option<String>,
}

fn out(error: impl Into<String>) -> Value {
    to(Out {
        input: None,
        format: None,
        detected_format: None,
        output: None,
        output_encoding: None,
        is_binary: None,
        input_chars: None,
        output_bytes: None,
        truncated: false,
        error: Some(error.into()),
    })
}

fn to(value: Out) -> Value {
    serde_json::to_value(value).unwrap_or_else(|_| json!({"error": "encode failed"}))
}

pub fn run(v: &Value) -> Value {
    let input = match v.get("input") {
        Some(Value::String(s)) => s.as_str(),
        _ => return out("input must be a string"),
    };
    let format_raw = match v.get("format") {
        None | Some(Value::Null) => "auto",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return out("format must be a string"),
    };
    let max_in = match usize_field(v, "max_input_chars", 1_000_000) {
        Ok(n) => n,
        Err(e) => return out(e),
    };
    let max_out = match usize_field(v, "max_output_bytes", 2_000_000) {
        Ok(n) => n,
        Err(e) => return out(e),
    };
    if input.is_empty() {
        return to(Out {
            input: Some(String::new()),
            format: Some(format_raw.to_string()),
            detected_format: None,
            output: None,
            output_encoding: None,
            is_binary: None,
            input_chars: Some(0),
            output_bytes: None,
            truncated: false,
            error: Some("input is required".into()),
        });
    }
    let fmt = format_raw.trim().to_lowercase();
    let chars = char_len(input);
    if !FORMATS.contains(&fmt.as_str()) {
        return to(Out {
            input: Some(input.to_string()),
            format: Some(fmt),
            detected_format: None,
            output: None,
            output_encoding: None,
            is_binary: None,
            input_chars: Some(chars),
            output_bytes: None,
            truncated: false,
            error: Some(format!(
                "unsupported format: {} (use {})",
                py_repr(format_raw),
                FORMATS.join(", ")
            )),
        });
    }
    if chars > max_in {
        let shown = if chars > 200 {
            format!("{}…", take_chars(input, 200))
        } else {
            input.to_string()
        };
        return to(Out {
            input: Some(shown),
            format: Some(fmt),
            detected_format: None,
            output: None,
            output_encoding: None,
            is_binary: None,
            input_chars: Some(chars),
            output_bytes: None,
            truncated: false,
            error: Some(format!(
                "input exceeds max_input_chars ({chars} > {max_in})"
            )),
        });
    }

    let (detected, use_fmt) = if fmt == "auto" {
        match auto_format(input) {
            Some(found) => (Some(found.to_string()), found.to_string()),
            None => {
                return to(Out {
                    input: Some(input.to_string()),
                    format: Some("auto".into()),
                    detected_format: None,
                    output: None,
                    output_encoding: None,
                    is_binary: None,
                    input_chars: Some(chars),
                    output_bytes: None,
                    truncated: false,
                    error: Some("could not detect encoding; pass format= explicitly".into()),
                });
            }
        }
    } else {
        (None, fmt.clone())
    };
    let detected_or_use = detected.clone().unwrap_or_else(|| use_fmt.clone());

    let decoded = match use_fmt.as_str() {
        "base64" => decode_b64(input, false)
            .map(Decoded::Bytes)
            .map_err(Fail::Invalid),
        "base64url" => decode_b64(input, true)
            .map(Decoded::Bytes)
            .map_err(Fail::Invalid),
        "hex" => decode_hex(input).map(Decoded::Bytes).map_err(Fail::Invalid),
        "url" => Ok(Decoded::Bytes(unquote(input))),
        "html" => Ok(Decoded::Text(unescape_html(input))),
        "unicode_escape" => unicode_escape(input).map(Decoded::Text),
        _ => Err(Fail::Invalid(format!("unsupported format: {use_fmt}"))),
    };
    let data = match decoded {
        Ok(data) => data,
        Err(Fail::Encode(error)) => {
            return to(Out {
                input: Some(input.to_string()),
                format: Some(format_raw.to_string()),
                detected_format: None,
                output: None,
                output_encoding: None,
                is_binary: None,
                input_chars: None,
                output_bytes: None,
                truncated: false,
                error: Some(format!("decode failed: {error}")),
            });
        }
        Err(Fail::Invalid(error)) => {
            return to(Out {
                input: Some(input.to_string()),
                format: Some(fmt),
                detected_format: Some(detected_or_use),
                output: None,
                output_encoding: None,
                is_binary: None,
                input_chars: Some(chars),
                output_bytes: None,
                truncated: false,
                error: Some(error),
            });
        }
    };
    let (output, encoding, binary, nbytes, truncated) = finish(data, max_out);
    to(Out {
        input: Some(clip(input, 256, 253)),
        format: Some(fmt),
        detected_format: Some(detected_or_use),
        output: Some(output),
        output_encoding: Some(encoding),
        is_binary: Some(binary),
        input_chars: Some(chars),
        output_bytes: Some(nbytes),
        truncated,
        error: None,
    })
}

enum Fail {
    Invalid(String),
    Encode(String),
}

enum Decoded {
    Text(String),
    Bytes(Vec<u8>),
}

fn finish(data: Decoded, max_out: usize) -> (String, String, bool, usize, bool) {
    match data {
        // A Python str is always emitted as UTF-8 text, even when the cap splits a code point.
        Decoded::Text(text) => {
            let encoded = text.as_bytes();
            if encoded.len() > max_out {
                (
                    utf8_ignore(&encoded[..max_out]),
                    "utf-8".into(),
                    false,
                    max_out,
                    true,
                )
            } else {
                let n = encoded.len();
                (text, "utf-8".into(), false, n, false)
            }
        }
        Decoded::Bytes(bytes) => {
            let truncated = bytes.len() > max_out;
            let chunk = if truncated {
                &bytes[..max_out]
            } else {
                bytes.as_slice()
            };
            if let Ok(text) = std::str::from_utf8(chunk) {
                let output = if truncated {
                    utf8_ignore(chunk)
                } else {
                    text.to_string()
                };
                (output, "utf-8".into(), false, chunk.len(), truncated)
            } else {
                (
                    b64_encode(chunk),
                    "base64".into(),
                    true,
                    chunk.len(),
                    truncated,
                )
            }
        }
    }
}

fn decode_b64(raw: &str, urlsafe: bool) -> Result<Vec<u8>, String> {
    let cleaned = strip_ws(raw);
    if cleaned.is_empty() {
        return Err("input is empty after whitespace strip".into());
    }
    b64_decode(&b64_pad(&cleaned), urlsafe).map_err(|e| format!("invalid base64: {e}"))
}

fn without_0x(s: &str) -> &str {
    let b = s.as_bytes();
    if b.len() >= 2 && b[0] == b'0' && (b[1] == b'x' || b[1] == b'X') {
        &s[2..]
    } else {
        s
    }
}

fn decode_hex(raw: &str) -> Result<Vec<u8>, String> {
    let cleaned = without_0x(&strip_ws(raw)).to_string();
    let nchars = char_len(&cleaned);
    if cleaned.is_empty() {
        return Err("hex input is empty".into());
    }
    if nchars % 2 == 1 {
        return Err("hex input must have an even number of digits".into());
    }
    if !cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("hex input contains non-hex characters".into());
    }
    let mut out = Vec::with_capacity(cleaned.len() / 2);
    let bytes = cleaned.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let hi = (bytes[i] as char).to_digit(16).unwrap();
        let lo = (bytes[i + 1] as char).to_digit(16).unwrap();
        out.push(((hi << 4) | lo) as u8);
    }
    Ok(out)
}

fn unquote(raw: &str) -> Vec<u8> {
    let mut parts = raw.split('%');
    let mut out = parts.next().unwrap_or("").as_bytes().to_vec();
    for item in parts {
        let bytes = item.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_hexdigit() && bytes[1].is_ascii_hexdigit() {
            let hi = (bytes[0] as char).to_digit(16).unwrap();
            let lo = (bytes[1] as char).to_digit(16).unwrap();
            out.push(((hi << 4) | lo) as u8);
            out.extend_from_slice(&bytes[2..]);
        } else {
            out.push(b'%');
            out.extend_from_slice(bytes);
        }
    }
    out
}

fn auto_format(raw: &str) -> Option<&'static str> {
    let stripped = raw.trim();
    if stripped.is_empty() {
        return None;
    }
    if has_percent_byte(stripped) {
        return Some("url");
    }
    if stripped.contains('&') && stripped.contains(';') && has_html_ref(stripped) {
        return Some("html");
    }
    if stripped.contains("\\u") || stripped.contains("\\x") || stripped.contains("\\n") {
        return Some("unicode_escape");
    }
    if looks_like_hex(stripped) && hex_body_len(stripped) >= 8 {
        return Some("hex");
    }
    if looks_like_base64(stripped) {
        let cleaned = strip_ws(stripped);
        if cleaned.contains('-') || cleaned.contains('_') {
            return Some("base64url");
        }
        return Some("base64");
    }
    if looks_like_hex(stripped) {
        return Some("hex");
    }
    None
}

fn has_percent_byte(s: &str) -> bool {
    let b = s.as_bytes();
    b.windows(3)
        .any(|w| w[0] == b'%' && w[1].is_ascii_hexdigit() && w[2].is_ascii_hexdigit())
}

fn has_html_ref(s: &str) -> bool {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i + 3 < chars.len() {
        if chars[i] == '&' {
            if chars[i + 1] == '#' {
                let hex = chars.get(i + 2).copied() == Some('x');
                let start = if hex { i + 3 } else { i + 2 };
                let mut j = start;
                let is_digit = |c: char| {
                    if hex {
                        c.is_ascii_hexdigit()
                    } else {
                        c.is_ascii_digit()
                    }
                };
                if j < chars.len() && is_digit(chars[j]) {
                    while j < chars.len() && is_digit(chars[j]) {
                        j += 1;
                    }
                    if j < chars.len() && chars[j] == ';' {
                        return true;
                    }
                }
            } else {
                let mut j = i + 1;
                while j < chars.len() && (chars[j] == '_' || chars[j].is_alphanumeric()) {
                    j += 1;
                }
                if j > i + 1 && j < chars.len() && chars[j] == ';' {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn hex_body_len(stripped: &str) -> usize {
    let cleaned = strip_ws(stripped);
    cleaned
        .strip_prefix("0x")
        .or_else(|| cleaned.strip_prefix("0X"))
        .unwrap_or(&cleaned)
        .chars()
        .count()
}

fn looks_like_hex(raw: &str) -> bool {
    let stripped = strip_ws(raw);
    let cleaned = without_0x(&stripped);
    let n = cleaned.len();
    n >= 2 && n.is_multiple_of(2) && cleaned.bytes().all(|b| b.is_ascii_hexdigit())
}

fn looks_like_base64(raw: &str) -> bool {
    let cleaned = strip_ws(raw);
    if cleaned.len() < 4 {
        return false;
    }
    let bytes = cleaned.as_bytes();
    let mut i = 0;
    while i < bytes.len() && is_b64_char(bytes[i]) {
        i += 1;
    }
    if i == 0 {
        return false;
    }
    let mut eq = 0;
    while i < bytes.len() && bytes[i] == b'=' {
        eq += 1;
        i += 1;
    }
    i == bytes.len() && eq <= 2
}

fn is_b64_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_')
}

fn unescape_html(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '&' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        if let Some(end) = match_charref(&chars, i) {
            let body: String = chars[i + 1..end].iter().collect();
            out.push_str(&replace_charref(&body));
            i = end;
        } else {
            out.push('&');
            i += 1;
        }
    }
    out
}

fn match_charref(chars: &[char], i: usize) -> Option<usize> {
    let rest = i + 1;
    if rest >= chars.len() {
        return None;
    }
    if chars[rest] == '#' {
        let hex = chars
            .get(rest + 1)
            .map(|c| *c == 'x' || *c == 'X')
            .unwrap_or(false);
        let mut j = if hex { rest + 2 } else { rest + 1 };
        let start = j;
        while j < chars.len()
            && (if hex {
                chars[j].is_ascii_hexdigit()
            } else {
                chars[j].is_ascii_digit()
            })
        {
            j += 1;
        }
        if j == start {
            return None;
        }
        if j < chars.len() && chars[j] == ';' {
            j += 1;
        }
        return Some(j);
    }
    let mut j = rest;
    let mut n = 0;
    while j < chars.len()
        && n < 32
        && !matches!(
            chars[j],
            '\t' | '\n' | '\u{0c}' | ' ' | '<' | '&' | '#' | ';'
        )
    {
        j += 1;
        n += 1;
    }
    if n == 0 {
        return None;
    }
    if j < chars.len() && chars[j] == ';' {
        j += 1;
    }
    Some(j)
}

fn replace_charref(body: &str) -> String {
    let mut chars = body.chars();
    if chars.next() == Some('#') {
        let hex = matches!(body.chars().nth(1), Some('x' | 'X'));
        let digits = if hex { &body[2..] } else { &body[1..] };
        let digits = digits.trim_end_matches(';');
        let num = if hex {
            parse_radix(digits, 16)
        } else {
            parse_radix(digits, 10)
        };
        return numeric_char(num.unwrap_or(0x110000));
    }
    if let Some(value) = html_entity(body) {
        return value.to_string();
    }
    let owned: Vec<char> = body.chars().collect();
    for x in (2..owned.len()).rev() {
        let prefix: String = owned[..x].iter().collect();
        if let Some(value) = html_entity(&prefix) {
            let rest: String = owned[x..].iter().collect();
            return format!("{value}{rest}");
        }
    }
    format!("&{body}")
}

fn html_entity(name: &str) -> Option<&'static str> {
    HTML5
        .binary_search_by_key(&name, |&(k, _)| k)
        .ok()
        .map(|i| HTML5[i].1)
}

fn parse_radix(s: &str, radix: u32) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    let mut n: u64 = 0;
    for c in s.chars() {
        let d = c.to_digit(radix)?;
        n = n.saturating_mul(radix as u64).saturating_add(d as u64);
        if n > 0x10FFFF {
            return Some(0x110000);
        }
    }
    Some(n as u32)
}

fn numeric_char(num: u32) -> String {
    if let Some(ch) = windows_charref(num) {
        return ch.to_string();
    }
    if (0xD800..=0xDFFF).contains(&num) || num > 0x10FFFF {
        return "\u{FFFD}".to_string();
    }
    if invalid_codepoint(num) {
        return String::new();
    }
    char::from_u32(num)
        .map(|c| c.to_string())
        .unwrap_or_else(|| "\u{FFFD}".into())
}

fn windows_charref(num: u32) -> Option<char> {
    Some(match num {
        0x00 => '\u{FFFD}',
        0x0d => '\r',
        0x80 => '\u{20ac}',
        0x81 => '\u{81}',
        0x82 => '\u{201a}',
        0x83 => '\u{0192}',
        0x84 => '\u{201e}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02c6}',
        0x89 => '\u{2030}',
        0x8a => '\u{0160}',
        0x8b => '\u{2039}',
        0x8c => '\u{0152}',
        0x8d => '\u{8d}',
        0x8e => '\u{017d}',
        0x8f => '\u{8f}',
        0x90 => '\u{90}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201c}',
        0x94 => '\u{201d}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02dc}',
        0x99 => '\u{2122}',
        0x9a => '\u{0161}',
        0x9b => '\u{203a}',
        0x9c => '\u{0153}',
        0x9d => '\u{9d}',
        0x9e => '\u{017e}',
        0x9f => '\u{0178}',
        _ => return None,
    })
}

fn invalid_codepoint(n: u32) -> bool {
    matches!(n, 0x1..=0x8 | 0xb | 0xe..=0x1f | 0x7f..=0x9f | 0xfdd0..=0xfdef)
        || (n <= 0x10FFFF && (n & 0xFFFF) >= 0xFFFE)
}

fn unicode_escape(input: &str) -> Result<String, Fail> {
    let data = input.as_bytes();
    let mut i = 0;
    let mut units: Vec<u32> = Vec::new();
    while i < data.len() {
        if data[i] != b'\\' {
            units.push(data[i] as u32);
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        if i >= data.len() {
            return Err(Fail::Invalid(format!(
                "invalid unicode_escape: 'unicodeescape' codec can't decode byte 0x5c in position {start}: \\ at end of string"
            )));
        }
        let esc = data[i];
        match esc {
            b'\\' | b'\'' | b'"' => {
                units.push(esc as u32);
                i += 1;
            }
            b'n' => {
                units.push(0x0a);
                i += 1;
            }
            b'r' => {
                units.push(0x0d);
                i += 1;
            }
            b't' => {
                units.push(0x09);
                i += 1;
            }
            b'b' => {
                units.push(0x08);
                i += 1;
            }
            b'f' => {
                units.push(0x0c);
                i += 1;
            }
            b'a' => {
                units.push(0x07);
                i += 1;
            }
            b'v' => {
                units.push(0x0b);
                i += 1;
            }
            b'\n' => {
                i += 1;
            }
            b'x' => {
                i += 1;
                let value = read_hex(data, &mut i, 2);
                match value {
                    Ok(v) => units.push(v),
                    Err(()) => {
                        return Err(Fail::Invalid(ue_err(
                            start,
                            i - 1,
                            "truncated \\xXX escape",
                        )));
                    }
                }
            }
            b'u' => {
                i += 1;
                match read_hex(data, &mut i, 4) {
                    Ok(v) => units.push(v),
                    Err(()) => {
                        return Err(Fail::Invalid(ue_err(
                            start,
                            i - 1,
                            "truncated \\uXXXX escape",
                        )));
                    }
                }
            }
            b'U' => {
                i += 1;
                match read_hex(data, &mut i, 8) {
                    Ok(v) if v <= 0x10FFFF => units.push(v),
                    Ok(_) => {
                        return Err(Fail::Invalid(ue_err(
                            start,
                            i - 1,
                            "illegal Unicode character",
                        )));
                    }
                    Err(()) => {
                        return Err(Fail::Invalid(ue_err(
                            start,
                            i - 1,
                            "truncated \\UXXXXXXXX escape",
                        )));
                    }
                }
            }
            b'N' => {
                i += 1;
                if i >= data.len() || data[i] != b'{' {
                    return Err(Fail::Invalid(ue_err(
                        start,
                        i - 1,
                        "malformed \\N character escape",
                    )));
                }
                i += 1;
                let name_start = i;
                while i < data.len() && data[i] != b'}' {
                    i += 1;
                }
                if i >= data.len() {
                    return Err(Fail::Invalid(ue_err(
                        start,
                        i - 1,
                        "malformed \\N character escape",
                    )));
                }
                let name = latin1_string(&data[name_start..i]);
                i += 1;
                match lookup_name(&name) {
                    Some(ch) => units.push(ch as u32),
                    None => {
                        return Err(Fail::Invalid(ue_err(
                            start,
                            i - 1,
                            "unknown Unicode character name",
                        )));
                    }
                }
            }
            b'0'..=b'7' => {
                let mut value = (esc - b'0') as u32;
                i += 1;
                let mut count = 1;
                while count < 3 && i < data.len() && (b'0'..=b'7').contains(&data[i]) {
                    value = value * 8 + (data[i] - b'0') as u32;
                    i += 1;
                    count += 1;
                }
                units.push(value);
            }
            other => {
                units.push(b'\\' as u32);
                units.push(other as u32);
                i += 1;
            }
        }
    }
    units_to_string(&units)
}

fn read_hex(data: &[u8], i: &mut usize, width: usize) -> Result<u32, ()> {
    let mut value = 0u32;
    for _ in 0..width {
        if *i >= data.len() || !data[*i].is_ascii_hexdigit() {
            return Err(());
        }
        value = (value << 4) | (data[*i] as char).to_digit(16).unwrap();
        *i += 1;
    }
    Ok(value)
}

fn ue_err(start: usize, end: usize, reason: &str) -> String {
    format!(
        "invalid unicode_escape: 'unicodeescape' codec can't decode bytes in position {start}-{end}: {reason}"
    )
}

fn latin1_string(bytes: &[u8]) -> String {
    bytes.iter().map(|b| char::from(*b)).collect()
}

fn lookup_name(raw: &str) -> Option<char> {
    if raw != raw.trim() || raw.contains('_') || raw.contains("  ") || raw.is_empty() {
        return None;
    }
    let upper = raw.to_ascii_uppercase();
    if let Ok(i) = ALIASES.binary_search_by_key(&upper.as_str(), |&(n, _)| n) {
        return Some(ALIASES[i].1);
    }
    let ch = unicode_names2::character(&upper)?;
    let official = unicode_names2::name(ch)?.to_string();
    (official == upper).then_some(ch)
}

fn units_to_string(units: &[u32]) -> Result<String, Fail> {
    let mut out = String::new();
    let mut i = 0;
    while i < units.len() {
        let u = units[i];
        if (0xD800..=0xDFFF).contains(&u) {
            let start = i;
            let mut end = i;
            while end + 1 < units.len() && (0xD800..=0xDFFF).contains(&units[end + 1]) {
                end += 1;
            }
            let message = if start == end {
                format!(
                    "'utf-8' codec can't encode character '\\u{u:04x}' in position {start}: surrogates not allowed"
                )
            } else {
                format!(
                    "'utf-8' codec can't encode characters in position {start}-{end}: surrogates not allowed"
                )
            };
            return Err(Fail::Encode(message));
        }
        let Some(ch) = char::from_u32(u) else {
            return Err(Fail::Invalid(
                "invalid unicode_escape: 'unicodeescape' codec can't decode bytes in position 0-0: illegal Unicode character".into(),
            ));
        };
        out.push(ch);
        i += 1;
    }
    Ok(out)
}
