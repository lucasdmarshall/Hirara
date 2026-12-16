//! Preview tokens with a TTL and one-time use. The MAC key stays in this process.
use crate::util::hmac_sha256_hex;
use std::cell::Cell;
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_TTL: u64 = 900;
const MIN_TTL: u64 = 60;
const MAX_TTL: u64 = 86_400;

thread_local! {
    static CLOCK: Cell<Option<u64>> = const { Cell::new(None) };
}

static NONCE: AtomicU64 = AtomicU64::new(1);
static USED: std::sync::LazyLock<Mutex<(HashSet<String>, VecDeque<String>)>> =
    std::sync::LazyLock::new(|| Mutex::new((HashSet::new(), VecDeque::new())));

#[cfg(test)]
pub fn set_clock_for_tests(unix: Option<u64>) {
    CLOCK.with(|clock| clock.set(unix));
}

#[cfg(test)]
pub struct ClockGuard;
#[cfg(test)]
impl Drop for ClockGuard {
    fn drop(&mut self) {
        set_clock_for_tests(None);
    }
}

fn now() -> u64 {
    CLOCK.with(|clock| clock.get()).unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    })
}

fn key() -> &'static [u8] {
    static KEY: OnceLock<Vec<u8>> = OnceLock::new();
    KEY.get_or_init(|| {
        let mut buf = vec![0u8; 32];
        if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
            use std::io::Read;
            let _ = file.read_exact(&mut buf);
        }
        buf
    })
}

pub fn ttl_of(v: &serde_json::Value) -> u64 {
    v.get("approval_ttl_secs")
        .and_then(|n| n.as_u64())
        .unwrap_or(DEFAULT_TTL)
        .clamp(MIN_TTL, MAX_TTL)
}

pub fn issue(binding: &str, ttl: u64) -> String {
    let exp = now().saturating_add(ttl.clamp(MIN_TTL, MAX_TTL));
    let nonce = format!("{:016x}", NONCE.fetch_add(1, Ordering::Relaxed));
    let mac = hmac_sha256_hex(key(), format!("{binding}|{exp}|{nonce}").as_bytes());
    format!("v1.{exp}.{nonce}.{mac}")
}

pub fn accept(binding: &str, token: &str) -> Result<(), &'static str> {
    let mut parts = token.split('.');
    let (Some("v1"), Some(exp), Some(nonce), Some(mac), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return Err("tampered");
    };
    let exp_n: u64 = exp.parse().map_err(|_| "tampered")?;
    let expect = hmac_sha256_hex(key(), format!("{binding}|{exp}|{nonce}").as_bytes());
    if !constant_eq(mac.as_bytes(), expect.as_bytes()) {
        return Err("tampered");
    }
    if now() >= exp_n {
        return Err("expired");
    }
    let mut used = USED.lock().map_err(|_| "tampered")?;
    if !used.0.insert(nonce.to_string()) {
        return Err("replayed");
    }
    used.1.push_back(nonce.to_string());
    if used.1.len() > 10_000
        && let Some(old) = used.1.pop_front()
    {
        used.0.remove(&old);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn expired_replayed_and_tampered_tokens_do_not_send() {
        let _guard = ClockGuard;
        set_clock_for_tests(Some(1_700_000_000));
        let preview = crate::notify::run(&json!({"to": "a@b.c", "body": "hello"})).unwrap();
        let token = preview["preview_token"].as_str().unwrap().to_string();
        set_clock_for_tests(Some(1_700_000_000 + 5_000));
        let expired = crate::notify::run(&json!({
            "to": "a@b.c", "body": "hello", "confirm": true, "preview_token": token
        }))
        .unwrap();
        assert_ne!(expired["status"], "sent");
        assert!(
            expired["error"].as_str().unwrap().contains("expired"),
            "{expired}"
        );

        set_clock_for_tests(Some(1_700_000_000));
        let preview = crate::notify::run(&json!({"to": "a@b.c", "body": "again"})).unwrap();
        let token = preview["preview_token"].as_str().unwrap().to_string();
        let sent = crate::notify::run(&json!({
            "to": "a@b.c", "body": "again", "confirm": true, "preview_token": token
        }))
        .unwrap();
        assert_eq!(sent["status"], "sent");
        let replayed = crate::notify::run(&json!({
            "to": "a@b.c", "body": "again", "confirm": true, "preview_token": token
        }))
        .unwrap();
        assert_ne!(replayed["status"], "sent");
        assert!(
            replayed["error"].as_str().unwrap().contains("replayed"),
            "{replayed}"
        );

        let preview = crate::notify::run(&json!({"to": "a@b.c", "body": "third"})).unwrap();
        let mut bad = preview["preview_token"].as_str().unwrap().to_string();
        let last = bad.pop().unwrap_or('a');
        bad.push(if last == 'a' { 'b' } else { 'a' });
        let tampered = crate::notify::run(&json!({
            "to": "a@b.c", "body": "third", "confirm": true, "preview_token": bad
        }))
        .unwrap();
        assert_ne!(tampered["status"], "sent");
        assert!(
            tampered["error"].as_str().unwrap().contains("tampered"),
            "{tampered}"
        );

        let books =
            json!([{"id": "rb", "steps": [{"id": "s1", "action": "restart_pool", "allow": true}]}]);
        let preview = crate::ops::remediate(&json!({
            "incident_id": "i", "runbook_step_id": "s1", "target": "db", "runbooks": books.clone()
        }))
        .unwrap();
        set_clock_for_tests(Some(1_700_000_000 + 5_000));
        let expired = crate::ops::remediate(&json!({
            "incident_id": "i", "runbook_step_id": "s1", "target": "db", "runbooks": books,
            "confirm": true, "preview_token": preview["preview_token"]
        }))
        .unwrap();
        assert_ne!(expired["status"], "applied");
        assert!(
            expired["error"].as_str().unwrap().contains("expired"),
            "{expired}"
        );
    }
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// `Ok(Some(token))` is a preview. `Ok(None)` means the token was consumed.
pub fn preview_or_commit(
    binding: &str,
    v: &serde_json::Value,
) -> Result<Option<String>, &'static str> {
    let confirm = v.get("confirm").and_then(|b| b.as_bool()).unwrap_or(false);
    if !confirm {
        return Ok(Some(issue(binding, ttl_of(v))));
    }
    let given = v
        .get("preview_token")
        .and_then(|s| s.as_str())
        .unwrap_or("");
    accept(binding, given)?;
    Ok(None)
}
