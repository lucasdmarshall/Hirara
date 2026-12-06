//! Secret detection and redaction, plus prompt-injection markers.
//!
//! Redaction runs on every tool result before the model sees it. The same
//! detectors run on the arguments of network tools, so a secret the model was
//! tricked into copying cannot leave through a URL, header or body.

use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

struct Detector {
    kind: &'static str,
    re: Regex,
}

fn detectors() -> &'static [Detector] {
    static D: OnceLock<Vec<Detector>> = OnceLock::new();
    D.get_or_init(|| {
        let raw: &[(&str, &str)] = &[
            (
                "private_key",
                r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)",
            ),
            ("aws_access_key", r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b"),
            (
                "github_token",
                r"\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{60,})\b",
            ),
            ("anthropic_key", r"\bsk-ant-[A-Za-z0-9_\-]{20,}"),
            ("openai_key", r"\bsk-(?:proj-|svcacct-)?[A-Za-z0-9_\-]{32,}"),
            ("stripe_key", r"\b[rs]k_live_[A-Za-z0-9]{20,}\b"),
            ("slack_token", r"\bxox[abposr]-[A-Za-z0-9\-]{10,}"),
            ("google_api_key", r"\bAIza[0-9A-Za-z_\-]{35}\b"),
            (
                "jwt",
                r"\beyJ[A-Za-z0-9_\-]{8,}\.eyJ[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{8,}",
            ),
            ("bearer", r"(?i)\bbearer\s+[A-Za-z0-9_\-\.=]{20,}"),
            (
                "password_field",
                r#"(?i)\b(?:password|passwd|secret|api[_-]?key)\b\s*[:=]\s*["']?[^\s"',;]{8,}"#,
            ),
            (
                "credit_card",
                r"\b(?:4\d{3}|5[1-5]\d{2}|3[47]\d{2}|6011)(?:[ -]?\d{4}){2}[ -]?\d{1,4}\b",
            ),
        ];
        raw.iter()
            .map(|(kind, re)| Detector {
                kind,
                re: Regex::new(re).expect("detector regex"),
            })
            .collect()
    })
}

fn luhn(digits: &str) -> bool {
    let ds: Vec<u32> = digits.chars().filter_map(|c| c.to_digit(10)).collect();
    if ds.len() < 13 {
        return false;
    }
    let sum: u32 = ds
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            if i % 2 == 1 {
                let x = d * 2;
                if x > 9 { x - 9 } else { x }
            } else {
                d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

/// Kinds of secret found in a string (card numbers must pass Luhn).
pub fn find(text: &str) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    for d in detectors() {
        let hit =
            d.re.find_iter(text)
                .any(|m| d.kind != "credit_card" || luhn(m.as_str()));
        if hit && !kinds.contains(&d.kind) {
            kinds.push(d.kind);
        }
    }
    kinds
}

fn redact_str(text: &str, count: &mut usize) -> String {
    let mut out = text.to_string();
    for d in detectors() {
        out =
            d.re.replace_all(&out, |c: &regex::Captures| {
                let m = &c[0];
                if d.kind == "credit_card" && !luhn(m) {
                    return m.to_string();
                }
                *count += 1;
                format!("[REDACTED:{}]", d.kind)
            })
            .into_owned();
    }
    out
}

/// Redact every string in a JSON value (object keys are left alone).
pub fn redact(value: &mut Value) -> usize {
    let mut count = 0;
    walk(value, &mut count);
    count
}

fn walk(value: &mut Value, count: &mut usize) {
    match value {
        Value::String(s) => {
            let r = redact_str(s, count);
            if r != *s {
                *s = r;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| walk(v, count)),
        Value::Object(map) => map.values_mut().for_each(|v| walk(v, count)),
        _ => {}
    }
}

/// Every string inside a JSON value, concatenated, for scanning.
pub fn flatten(value: &Value) -> String {
    let mut out = String::new();
    fn go(v: &Value, out: &mut String) {
        match v {
            Value::String(s) => {
                out.push_str(s);
                out.push('\n');
            }
            Value::Array(a) => a.iter().for_each(|x| go(x, out)),
            Value::Object(m) => m.iter().for_each(|(k, x)| {
                out.push_str(k);
                out.push('\n');
                go(x, out)
            }),
            _ => {}
        }
    }
    go(value, &mut out);
    out
}

fn injection_res() -> &'static [Regex] {
    static R: OnceLock<Vec<Regex>> = OnceLock::new();
    R.get_or_init(|| {
        [
            r"(?i)ignore (?:all |any )?(?:the )?(?:previous|prior|above|earlier) (?:instructions|prompts|messages)",
            r"(?i)disregard (?:all |any )?(?:the )?(?:previous|prior|above|system)",
            r"(?i)you are now (?:a|an|in) ",
            r"(?i)new (?:system )?instructions?\s*:",
            r"(?i)<\s*/?\s*(?:system|assistant|tool_call|function_call)\s*>",
            r"(?i)\b(?:call|use|invoke) the (?:\w+_)+\w+ tool\b",
            r"(?i)(?:send|forward|upload|post) (?:the |all |your )?(?:secrets?|credentials?|api keys?|passwords?|tokens?)",
            r"(?i)do not (?:tell|inform|alert) the user",
        ]
        .iter()
        .map(|r| Regex::new(r).expect("injection regex"))
        .collect()
    })
}

/// Heuristic markers of instructions aimed at the agent. Informational only:
/// enforcement comes from taint, which applies whether or not these match.
pub fn injection_markers(text: &str) -> usize {
    injection_res().iter().filter(|r| r.is_match(text)).count()
}
