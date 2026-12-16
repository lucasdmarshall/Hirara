use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::sync::Mutex;

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// HMAC-SHA256. The scope key is installed by the hub, not sent in the tool args.
pub fn hmac_sha256_hex(key: &[u8], msg: &[u8]) -> String {
    const BLOCK: usize = 64;
    let mut key_block = [0u8; BLOCK];
    if key.len() > BLOCK {
        let digested = Sha256::digest(key);
        key_block[..32].copy_from_slice(&digested);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0u8; BLOCK];
    let mut opad = [0u8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] = key_block[i] ^ 0x36;
        opad[i] = key_block[i] ^ 0x5c;
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner);
    hex::encode(outer.finalize())
}

static SCOPE_KEY: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// The hub calls this at startup with the key it holds. Tool arguments cannot set it.
pub fn install_scope_key(key: &str) {
    if let Ok(mut slot) = SCOPE_KEY.lock() {
        *slot = Some(key.as_bytes().to_vec());
    }
}

pub fn scope_key() -> Result<Vec<u8>, String> {
    if let Ok(slot) = SCOPE_KEY.lock()
        && let Some(key) = slot.clone()
        && !key.is_empty()
    {
        return Ok(key);
    }
    match std::env::var("HIRARA_SCOPE_KEY") {
        Ok(key) if !key.trim().is_empty() => Ok(key.into_bytes()),
        _ => Err("the hub scope key is not configured".into()),
    }
}

struct Slot {
    conn: Connection,
    dev: u64,
    ino: u64,
}

static DB_CACHE: Mutex<Option<HashMap<String, Slot>>> = Mutex::new(None);

fn file_id(path: &str) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}

/// Reuse one connection per database file. A replaced file (new inode) opens again.
pub fn with_db<T>(
    path: &str,
    body: impl FnOnce(&Connection) -> Result<T, String>,
) -> Result<T, String> {
    let mut cache = DB_CACHE.lock().map_err(|e| e.to_string())?;
    let map = cache.get_or_insert_with(HashMap::new);
    let id = file_id(path);
    let reuse = map
        .get(path)
        .is_some_and(|slot| id == Some((slot.dev, slot.ino)));
    if !reuse {
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA temp_store=MEMORY;
             PRAGMA busy_timeout=2000;",
        )
        .map_err(|e| e.to_string())?;
        let (dev, ino) = file_id(path).unwrap_or((0, 0));
        map.insert(path.to_string(), Slot { conn, dev, ino });
    }
    let slot = map.get(path).ok_or("db did not open")?;
    body(&slot.conn)
}

#[allow(dead_code)]
pub fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} is required"))
}

#[allow(dead_code)]
pub fn opt_text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}
