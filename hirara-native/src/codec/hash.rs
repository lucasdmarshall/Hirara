use super::{
    b64_decode, b64_encode, b64_pad, char_len, clip, py_repr, strip_ws, take_chars, to_hex,
    usize_field,
};
use digest::Digest;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const ALGORITHMS: &[&str] = &[
    "md5", "sha1", "sha224", "sha256", "sha384", "sha512", "sha3_224", "sha3_256", "sha3_384",
    "sha3_512", "blake2b", "blake2s",
];
const DEFAULT_ALGS: &[&str] = &["md5", "sha1", "sha256", "sha512"];

#[derive(Serialize)]
struct Out {
    input: Option<String>,
    input_encoding: Option<String>,
    input_chars: Option<usize>,
    input_bytes: Option<usize>,
    algorithms: Vec<String>,
    digests: BTreeMap<String, String>,
    digest: Option<String>,
    algorithm: Option<String>,
    output_format: Option<String>,
    error: Option<String>,
}

fn emit(value: Out) -> Value {
    serde_json::to_value(value).unwrap_or_else(|_| json!({"error": "encode failed"}))
}

fn fail(error: impl Into<String>) -> Value {
    emit(Out {
        input: None,
        input_encoding: None,
        input_chars: None,
        input_bytes: None,
        algorithms: Vec::new(),
        digests: BTreeMap::new(),
        digest: None,
        algorithm: None,
        output_format: None,
        error: Some(error.into()),
    })
}

pub fn run(v: &Value) -> Value {
    let input = match v.get("input") {
        Some(Value::String(s)) => s.as_str(),
        _ => return fail("input must be a string"),
    };
    let max_in = match usize_field(v, "max_input_chars", 1_000_000) {
        Ok(n) => n,
        Err(e) => return fail(e),
    };
    let chars = char_len(input);
    if chars > max_in {
        let shown = if chars > 200 {
            format!("{}…", take_chars(input, 200))
        } else {
            input.to_string()
        };
        return emit(Out {
            input: Some(shown),
            input_encoding: None,
            input_chars: Some(chars),
            input_bytes: None,
            algorithms: Vec::new(),
            digests: BTreeMap::new(),
            digest: None,
            algorithm: None,
            output_format: None,
            error: Some(format!(
                "input exceeds max_input_chars ({chars} > {max_in})"
            )),
        });
    }
    let enc = normalize_encoding(v.get("encoding"));
    if !matches!(
        enc.as_str(),
        "utf-8" | "utf8" | "ascii" | "latin-1" | "latin1" | "base64" | "hex"
    ) {
        let shown = v.get("encoding").and_then(Value::as_str).unwrap_or("");
        return emit(Out {
            input: Some(input.to_string()),
            input_encoding: None,
            input_chars: Some(chars),
            input_bytes: None,
            algorithms: Vec::new(),
            digests: BTreeMap::new(),
            digest: None,
            algorithm: None,
            output_format: None,
            error: Some(format!(
                "unsupported input encoding: {} (use utf-8, ascii, latin-1, base64, or hex)",
                py_repr(shown)
            )),
        });
    }
    let enc = match enc.as_str() {
        "utf8" => "utf-8".to_string(),
        "latin1" => "latin-1".to_string(),
        other => other.to_string(),
    };
    let out_fmt = normalize_output(v.get("output_format"));
    if !matches!(out_fmt.as_str(), "hex" | "base64") {
        let shown = v.get("output_format").and_then(Value::as_str).unwrap_or("");
        return emit(Out {
            input: Some(input.to_string()),
            input_encoding: None,
            input_chars: Some(chars),
            input_bytes: None,
            algorithms: Vec::new(),
            digests: BTreeMap::new(),
            digest: None,
            algorithm: None,
            output_format: None,
            error: Some(format!(
                "unsupported output_format: {} (use hex or base64)",
                py_repr(shown)
            )),
        });
    }
    // An empty string is falsy, so these HashError envelopes store input as null.
    let error_input = if input.is_empty() {
        None
    } else {
        Some(clip(input, 256, 253))
    };
    let algs = match parse_algorithms(v.get("algorithms")) {
        Ok(algs) => algs,
        Err(error) => {
            return emit(Out {
                input: error_input,
                input_encoding: Some(enc),
                input_chars: Some(chars),
                input_bytes: None,
                algorithms: Vec::new(),
                digests: BTreeMap::new(),
                digest: None,
                algorithm: None,
                output_format: Some(out_fmt),
                error: Some(error),
            });
        }
    };
    let (data, used_enc) = match to_bytes(input, &enc) {
        Ok(pair) => pair,
        Err(error) => {
            return emit(Out {
                input: error_input,
                input_encoding: Some(enc),
                input_chars: Some(chars),
                input_bytes: None,
                algorithms: Vec::new(),
                digests: BTreeMap::new(),
                digest: None,
                algorithm: None,
                output_format: Some(out_fmt),
                error: Some(error),
            });
        }
    };
    let mut digests = BTreeMap::new();
    let mut ordered = Vec::new();
    for name in &algs {
        let digest = match digest_of(name, &data) {
            Ok(bytes) => bytes,
            Err(error) => {
                return emit(Out {
                    input: Some(clip(input, 256, 253)),
                    input_encoding: Some(used_enc),
                    input_chars: Some(chars),
                    input_bytes: Some(data.len()),
                    algorithms: algs,
                    digests: BTreeMap::new(),
                    digest: None,
                    algorithm: None,
                    output_format: Some(out_fmt),
                    error: Some(error),
                });
            }
        };
        let rendered = if out_fmt == "base64" {
            b64_encode(&digest)
        } else {
            to_hex(&digest)
        };
        ordered.push(rendered.clone());
        digests.insert(name.clone(), rendered);
    }
    let single = (algs.len() == 1).then(|| algs[0].clone());
    emit(Out {
        input: Some(clip(input, 256, 253)),
        input_encoding: Some(used_enc),
        input_chars: Some(chars),
        input_bytes: Some(data.len()),
        algorithms: algs,
        digests,
        digest: single.as_ref().map(|_| ordered[0].clone()),
        algorithm: single,
        output_format: Some(out_fmt),
        error: None,
    })
}

fn normalize_encoding(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "utf-8".into(),
        Some(Value::String(s)) => {
            let value = s.trim().to_lowercase();
            if value == "utf8" {
                "utf-8".into()
            } else if value == "latin1" {
                "latin-1".into()
            } else {
                value
            }
        }
        Some(_) => "invalid".into(),
    }
}

fn normalize_output(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "hex".into(),
        Some(Value::String(s)) => {
            let value = s.trim().to_lowercase();
            if value == "b64" {
                "base64".into()
            } else {
                value
            }
        }
        Some(_) => "invalid".into(),
    }
}

fn parse_algorithms(value: Option<&Value>) -> Result<Vec<String>, String> {
    let items: Vec<String> = match value {
        None | Some(Value::Null) => return Ok(vec!["sha256".into()]),
        Some(Value::String(s)) => s
            .replace('\n', ",")
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                let text = match item {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(true) => "True".into(),
                    Value::Bool(false) => "False".into(),
                    Value::Null => "None".into(),
                    _ => return Err("algorithms must be a string or list of strings".into()),
                };
                let text = text.trim();
                if !text.is_empty() {
                    out.push(text.to_string());
                }
            }
            out
        }
        Some(_) => return Err("algorithms must be a string or list of strings".into()),
    };
    if items.is_empty() {
        return Err("algorithms must be non-empty".into());
    }
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for item in items {
        let name = item.to_lowercase().replace('-', "_");
        if name == "all" || name == "*" {
            for alg in DEFAULT_ALGS {
                if seen.insert((*alg).to_string()) {
                    out.push((*alg).to_string());
                }
            }
            continue;
        }
        if !ALGORITHMS.contains(&name.as_str()) {
            return Err(format!(
                "unsupported algorithm: {} (use {}, or all)",
                py_repr(&item),
                ALGORITHMS.join(", ")
            ));
        }
        if seen.insert(name.clone()) {
            out.push(name);
        }
    }
    Ok(out)
}

fn to_bytes(value: &str, encoding: &str) -> Result<(Vec<u8>, String), String> {
    if encoding == "base64" {
        let cleaned = strip_ws(value);
        let data = b64_decode(&b64_pad(&cleaned), false)
            .map_err(|e| format!("invalid base64 input: {e}"))?;
        return Ok((data, "base64".into()));
    }
    if encoding == "hex" {
        let mut cleaned = strip_ws(value);
        if cleaned.len() >= 2
            && cleaned.as_bytes()[0] == b'0'
            && (cleaned.as_bytes()[1] == b'x' || cleaned.as_bytes()[1] == b'X')
        {
            cleaned = cleaned[2..].to_string();
        }
        let nchars = super::char_len(&cleaned);
        if nchars % 2 == 1 {
            return Err("hex input must have an even number of digits".into());
        }
        if !cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("invalid hex input: Non-hexadecimal digit found".into());
        }
        let mut out = Vec::with_capacity(cleaned.len() / 2);
        let bytes = cleaned.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let hi = (bytes[i] as char).to_digit(16).unwrap();
            let lo = (bytes[i + 1] as char).to_digit(16).unwrap();
            out.push(((hi << 4) | lo) as u8);
            i += 2;
        }
        return Ok((out, "hex".into()));
    }
    if !matches!(encoding, "utf-8" | "ascii" | "latin-1") {
        return Err(format!(
            "unsupported input encoding: {} (use utf-8, ascii, latin-1, base64, or hex)",
            py_repr(encoding)
        ));
    }
    let limit = if encoding == "ascii" { 127 } else { 255 };
    if encoding == "utf-8" {
        return Ok((value.as_bytes().to_vec(), encoding.to_string()));
    }
    let mut out = Vec::new();
    for (pos, ch) in value.chars().enumerate() {
        let u = ch as u32;
        if u > limit {
            let range = if encoding == "ascii" { 128 } else { 256 };
            return Err(format!(
                "encode failed as {encoding}: '{encoding}' codec can't encode character '\\{}' in position {pos}: ordinal not in range({range})",
                code_escape(u)
            ));
        }
        out.push(u as u8);
    }
    Ok((out, encoding.to_string()))
}

fn code_escape(u: u32) -> String {
    if u < 0x100 {
        format!("x{u:02x}")
    } else if u < 0x10000 {
        format!("u{u:04x}")
    } else {
        format!("U{u:08x}")
    }
}

fn digest_of(alg: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    Ok(match alg {
        "md5" => md5::Md5::digest(data).to_vec(),
        "sha1" => sha1::Sha1::digest(data).to_vec(),
        "sha224" => sha2::Sha224::digest(data).to_vec(),
        "sha256" => sha2::Sha256::digest(data).to_vec(),
        "sha384" => sha2::Sha384::digest(data).to_vec(),
        "sha512" => sha2::Sha512::digest(data).to_vec(),
        "sha3_224" => sha3::Sha3_224::digest(data).to_vec(),
        "sha3_256" => sha3::Sha3_256::digest(data).to_vec(),
        "sha3_384" => sha3::Sha3_384::digest(data).to_vec(),
        "sha3_512" => sha3::Sha3_512::digest(data).to_vec(),
        "blake2b" => blake2::Blake2b512::digest(data).to_vec(),
        "blake2s" => blake2::Blake2s256::digest(data).to_vec(),
        _ => return Err(format!("algorithm unavailable: {alg}")),
    })
}
