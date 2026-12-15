use super::{b64_decode, b64_pad, char_len, py_repr, take_chars, usize_field};
use hmac::{Hmac, Mac};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Sha256, Sha384, Sha512};

#[derive(Serialize)]
struct Inspect {
    input: Option<String>,
    input_chars: Option<usize>,
    segment_count: Option<usize>,
    signed: Option<bool>,
    algorithm: Option<String>,
    typ: Option<String>,
    kid: Option<String>,
    header: Value,
    claim_keys: Vec<String>,
    claims: Option<Value>,
    exp: Option<Value>,
    iat: Option<Value>,
    nbf: Option<Value>,
    expired: Option<bool>,
    not_yet_valid: Option<bool>,
    seconds_to_expiry: Option<f64>,
    error: Option<String>,
}

#[derive(Serialize)]
struct Decoded {
    input: Option<String>,
    input_chars: Option<usize>,
    segment_count: Option<usize>,
    signed: Option<bool>,
    header: Value,
    payload: Value,
    signature: Option<String>,
    algorithm: Option<String>,
    verified: Option<bool>,
    verify_attempted: bool,
    error: Option<String>,
}

fn emit<T: Serialize>(value: T) -> Value {
    serde_json::to_value(value).unwrap_or_else(|_| json!({"error": "encode failed"}))
}

pub fn inspect(v: &Value) -> Value {
    let input = match v.get("input") {
        Some(Value::String(s)) => s.as_str(),
        _ => {
            return emit(inspect_err(None, None, "input must be a string"));
        }
    };
    let max_in = match usize_field(v, "max_input_chars", 1_000_000) {
        Ok(n) => n,
        Err(e) => return emit(inspect_err(None, None, e)),
    };
    let include_claims = flag(v, "include_claims");
    let chars = char_len(input);
    if chars > max_in {
        return emit(inspect_err(
            Some(take_chars(input, 200).to_string()),
            Some(chars),
            format!("input exceeds max_input_chars ({chars} > {max_in})"),
        ));
    }
    let (cleaned, parts, header, payload) = match parse_token(input) {
        Ok(parsed) => parsed,
        Err(error) => {
            return emit(inspect_err(
                Some(take_chars(input, 200).to_string()),
                Some(chars),
                error,
            ));
        }
    };
    let signed = parts.len() == 3 && !parts[2].is_empty();
    let exp = time_claim(payload.get("exp"));
    let iat = time_claim(payload.get("iat"));
    let nbf = time_claim(payload.get("nbf"));
    let clock = now_secs(v);
    let (expired, seconds) = match exp.as_ref().and_then(Value::as_f64) {
        Some(exp) => (Some(clock >= exp), Some(exp - clock)),
        None => (None, None),
    };
    let not_yet = nbf.as_ref().and_then(Value::as_f64).map(|nbf| clock < nbf);
    let mut claim_keys: Vec<String> = payload
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    claim_keys.sort();
    emit(Inspect {
        input: Some(cleaned),
        input_chars: Some(char_len(&parts.join("."))),
        segment_count: Some(parts.len()),
        signed: Some(signed),
        algorithm: json_string(&header, "alg"),
        typ: json_string(&header, "typ"),
        kid: json_string(&header, "kid"),
        header,
        claim_keys,
        claims: include_claims.then_some(payload),
        exp,
        iat,
        nbf,
        expired,
        not_yet_valid: not_yet,
        seconds_to_expiry: seconds,
        error: None,
    })
}

pub fn decode(v: &Value) -> Value {
    let input = match v.get("input") {
        Some(Value::String(s)) => s.as_str(),
        _ => return emit(decode_err(None, None, false, "input must be a string")),
    };
    let max_in = match usize_field(v, "max_input_chars", 1_000_000) {
        Ok(n) => n,
        Err(e) => return emit(decode_err(None, None, false, e)),
    };
    let verify = flag(v, "verify");
    let include_signature = flag(v, "include_signature");
    let chars = char_len(input);
    if chars > max_in {
        return emit(decode_err(
            Some(take_chars(input, 200).to_string()),
            Some(chars),
            false,
            format!("input exceeds max_input_chars ({chars} > {max_in})"),
        ));
    }
    let (cleaned, parts, header, payload) = match parse_token(input) {
        Ok(parsed) => parsed,
        Err(error) => {
            return emit(decode_err(
                Some(take_chars(input, 200).to_string()),
                Some(chars),
                false,
                error,
            ));
        }
    };
    let signature = if parts.len() == 3 {
        Some(parts[2].clone())
    } else {
        None
    };
    let signed = signature.as_ref().is_some_and(|s| !s.is_empty());
    let algorithm = json_string(&header, "alg");
    let shown_sig = if include_signature {
        signature.clone()
    } else {
        None
    };
    let cleaned_chars = char_len(&cleaned);
    if verify {
        let secret = match v.get("secret") {
            Some(Value::String(s)) if !s.is_empty() => s.as_str(),
            _ => {
                return emit(Decoded {
                    input: Some(cleaned),
                    input_chars: Some(cleaned_chars),
                    segment_count: Some(parts.len()),
                    signed: Some(signed),
                    header,
                    payload,
                    signature: shown_sig,
                    algorithm,
                    verified: None,
                    verify_attempted: true,
                    error: Some("secret is required when verify=true".into()),
                });
            }
        };
        if !signed {
            return emit(Decoded {
                input: Some(cleaned),
                input_chars: Some(cleaned_chars),
                segment_count: Some(parts.len()),
                signed: Some(false),
                header,
                payload,
                signature: None,
                algorithm,
                verified: Some(false),
                verify_attempted: true,
                error: Some("token has no signature to verify".into()),
            });
        }
        if algorithm.as_deref() == Some("none") {
            return emit(Decoded {
                input: Some(cleaned),
                input_chars: Some(cleaned_chars),
                segment_count: Some(parts.len()),
                signed: Some(signed),
                header,
                payload,
                signature: shown_sig,
                algorithm,
                verified: Some(false),
                verify_attempted: true,
                error: Some("refusing to verify alg=none".into()),
            });
        }
        let alg = algorithm.clone().unwrap_or_default();
        let verified = match verify_hmac(
            &parts[0],
            &parts[1],
            signature.as_deref().unwrap_or(""),
            &alg,
            secret,
        ) {
            Ok(ok) => ok,
            Err(error) => {
                return emit(Decoded {
                    input: Some(cleaned),
                    input_chars: Some(cleaned_chars),
                    segment_count: Some(parts.len()),
                    signed: Some(signed),
                    header,
                    payload,
                    signature: shown_sig,
                    algorithm,
                    verified: None,
                    verify_attempted: true,
                    error: Some(error),
                });
            }
        };
        if !verified {
            return emit(Decoded {
                input: Some(cleaned),
                input_chars: Some(cleaned_chars),
                segment_count: Some(parts.len()),
                signed: Some(signed),
                header,
                payload,
                signature: shown_sig,
                algorithm,
                verified: Some(false),
                verify_attempted: true,
                error: Some("signature verification failed".into()),
            });
        }
        return emit(Decoded {
            input: Some(cleaned),
            input_chars: Some(cleaned_chars),
            segment_count: Some(parts.len()),
            signed: Some(signed),
            header,
            payload,
            signature: shown_sig,
            algorithm,
            verified: Some(true),
            verify_attempted: true,
            error: None,
        });
    }
    emit(Decoded {
        input: Some(cleaned),
        input_chars: Some(cleaned_chars),
        segment_count: Some(parts.len()),
        signed: Some(signed),
        header,
        payload,
        signature: shown_sig,
        algorithm,
        verified: None,
        verify_attempted: false,
        error: None,
    })
}

fn inspect_err(
    input: Option<String>,
    input_chars: Option<usize>,
    error: impl Into<String>,
) -> Inspect {
    Inspect {
        input,
        input_chars,
        segment_count: None,
        signed: None,
        algorithm: None,
        typ: None,
        kid: None,
        header: json!({}),
        claim_keys: Vec::new(),
        claims: None,
        exp: None,
        iat: None,
        nbf: None,
        expired: None,
        not_yet_valid: None,
        seconds_to_expiry: None,
        error: Some(error.into()),
    }
}

fn decode_err(
    input: Option<String>,
    input_chars: Option<usize>,
    verify: bool,
    error: impl Into<String>,
) -> Decoded {
    Decoded {
        input,
        input_chars,
        segment_count: None,
        signed: None,
        header: json!({}),
        payload: json!({}),
        signature: None,
        algorithm: None,
        verified: None,
        verify_attempted: verify,
        error: Some(error.into()),
    }
}

fn flag(v: &Value, key: &str) -> bool {
    matches!(v.get(key), Some(Value::Bool(true)))
}

fn now_secs(v: &Value) -> f64 {
    match v.get("now") {
        Some(Value::Number(n)) => n.as_f64().unwrap_or_else(clock),
        _ => clock(),
    }
}

fn clock() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn json_string(obj: &Value, key: &str) -> Option<String> {
    obj.get(key).and_then(Value::as_str).map(str::to_string)
}

fn parse_token(input: &str) -> Result<(String, Vec<String>, Value, Value), String> {
    let trimmed = input.trim();
    let cleaned = if trimmed.len() >= 7 && trimmed.as_bytes()[..7].eq_ignore_ascii_case(b"bearer ")
    {
        trimmed[7..].trim().to_string()
    } else {
        trimmed.to_string()
    };
    if cleaned.is_empty() {
        return Err("input is required".into());
    }
    let parts: Vec<String> = cleaned.split('.').map(str::to_string).collect();
    if parts.len() != 2 && parts.len() != 3 {
        return Err(format!(
            "JWT must have 2 or 3 dot-separated segments, got {}",
            parts.len()
        ));
    }
    let header = parse_segment(&parts[0], "header")?;
    let payload = parse_segment(&parts[1], "payload")?;
    Ok((cleaned, parts, header, payload))
}

fn parse_segment(segment: &str, label: &str) -> Result<Value, String> {
    let bytes = b64_decode(&b64_pad(segment.trim()), true)
        .map_err(|e| format!("invalid base64url segment: {e}"))?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("invalid JWT {label} JSON: {e}"))?;
    if !value.is_object() {
        return Err(format!("JWT {label} must be a JSON object"));
    }
    Ok(value)
}

fn time_claim(value: Option<&Value>) -> Option<Value> {
    match value? {
        Value::Bool(_) | Value::Null => None,
        Value::Number(n) => Some(Value::Number(n.clone())),
        Value::String(s) => parse_time_string(s),
        _ => None,
    }
}

fn parse_time_string(s: &str) -> Option<Value> {
    if s.contains('.') {
        let f: f64 = s.parse().ok()?;
        if !f.is_finite() {
            return None;
        }
        serde_json::Number::from_f64(f).map(Value::Number)
    } else if let Ok(i) = s.parse::<i64>() {
        Some(Value::Number(i.into()))
    } else if let Ok(u) = s.parse::<u64>() {
        Some(Value::Number(u.into()))
    } else {
        None
    }
}

fn verify_hmac(
    header: &str,
    payload: &str,
    signature: &str,
    algorithm: &str,
    secret: &str,
) -> Result<bool, String> {
    let actual = match b64_decode(&b64_pad(signature.trim()), true) {
        Ok(bytes) => bytes,
        Err(_) => return Ok(false),
    };
    let signing = format!("{header}.{payload}");
    let secret = secret.as_bytes();
    let msg = signing.as_bytes();
    let ok = match algorithm {
        "HS256" => {
            let mut mac = Hmac::<Sha256>::new_from_slice(secret).map_err(|e| e.to_string())?;
            mac.update(msg);
            mac.verify_slice(&actual).is_ok()
        }
        "HS384" => {
            let mut mac = Hmac::<Sha384>::new_from_slice(secret).map_err(|e| e.to_string())?;
            mac.update(msg);
            mac.verify_slice(&actual).is_ok()
        }
        "HS512" => {
            let mut mac = Hmac::<Sha512>::new_from_slice(secret).map_err(|e| e.to_string())?;
            mac.update(msg);
            mac.verify_slice(&actual).is_ok()
        }
        _ => {
            return Err(format!(
                "HMAC verification only supports HS256, HS384, HS512; got {}",
                py_repr(algorithm)
            ));
        }
    };
    Ok(ok)
}
