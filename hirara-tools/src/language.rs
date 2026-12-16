//! English, Unicode Burmese, and Zawgyi. Zawgyi is the e-vowel (U+1031) before
//! its consonant, or a code point Zawgyi uses in the extended block. Unicode
//! puts that vowel after the consonant. Conversion moves only that vowel.
//! A string with both ASCII letters and Myanmar is mixed.
use serde_json::{Value, json};

pub fn run(v: &Value) -> Result<Value, String> {
    let text = v.get("text").and_then(Value::as_str).unwrap_or("");
    let script = detect(text);
    let normalized = if script == "zawgyi" {
        zawgyi_to_unicode(text)
    } else {
        text.to_string()
    };
    Ok(json!({
        "language": match script {
            "english" => "en",
            "empty" => "und",
            "mixed" => "mul",
            _ => "my",
        },
        "script": script,
        "text": normalized,
        "changed": normalized != text,
        "error": null,
    }))
}

pub fn detect(text: &str) -> &'static str {
    if text.trim().is_empty() {
        return "empty";
    }
    let myanmar = text.chars().any(is_myanmar);
    let latin = text.chars().any(|c| c.is_ascii_alphabetic());
    if !myanmar {
        return "english";
    }
    if is_zawgyi(text) {
        return "zawgyi";
    }
    if latin { "mixed" } else { "unicode" }
}

fn is_myanmar(c: char) -> bool {
    ('\u{1000}'..='\u{109F}').contains(&c)
}

fn is_consonant(c: char) -> bool {
    ('\u{1000}'..='\u{1021}').contains(&c)
}

fn is_zawgyi(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars
        .windows(2)
        .any(|w| w[0] == '\u{1031}' && is_consonant(w[1]))
        || chars
            .iter()
            .any(|c| matches!(c, '\u{1033}' | '\u{1034}' | '\u{1050}'..='\u{109F}'))
}

pub fn zawgyi_to_unicode(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\u{1033}' {
            out.push('\u{102F}');
            i += 1;
        } else if chars[i] == '\u{1034}' {
            out.push('\u{1030}');
            i += 1;
        } else if chars[i] == '\u{1031}' && chars.get(i + 1).is_some_and(|c| is_consonant(*c)) {
            let mut j = i + 1;
            out.push(chars[j]);
            j += 1;
            while j < chars.len()
                && matches!(chars[j], '\u{103B}' | '\u{103C}' | '\u{103D}' | '\u{103E}')
            {
                out.push(chars[j]);
                j += 1;
            }
            out.push('\u{1031}');
            i = j;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_and_converts() {
        assert_eq!(detect("invoice 12"), "english");
        assert_eq!(detect("မင်္ဂလာပါ"), "unicode");
        assert_eq!(detect("order မင်္ဂလာပါ"), "mixed");
        assert_eq!(detect("\u{1033}"), "zawgyi");
        assert_eq!(zawgyi_to_unicode("\u{1019}\u{1033}"), "\u{1019}\u{102F}");
        let zawgyi = "\u{1031}\u{1019}";
        assert_eq!(detect(zawgyi), "zawgyi");
        assert_eq!(zawgyi_to_unicode(zawgyi), "\u{1019}\u{1031}");
        let v = run(&json!({"text": zawgyi})).unwrap();
        assert_eq!(v["language"], "my");
        assert_eq!(v["changed"], true);
    }
}
