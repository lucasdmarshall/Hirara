//! Hash-chained, append-only audit log.
//!
//! Each line is a JSON record carrying the SHA-256 of the previous line's hash
//! and its own content. Editing, deleting or reordering any line breaks every
//! hash after it, which `verify` reports. Arguments are never written, only
//! their digest, so the log does not become a second copy of private data.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

pub struct Audit {
    path: Option<PathBuf>,
    last: String,
    seq: u64,
    memory: Vec<Value>,
}

fn hash(prev: &str, body: &Value) -> String {
    let mut h = Sha256::new();
    h.update(prev.as_bytes());
    h.update(b"\n");
    h.update(crate::canonical(body).as_bytes());
    hex::encode(h.finalize())
}

impl Audit {
    pub fn open(path: Option<PathBuf>) -> Result<Audit, String> {
        let mut audit = Audit {
            path,
            last: GENESIS.into(),
            seq: 0,
            memory: Vec::new(),
        };
        if let Some(p) = &audit.path
            && p.exists()
        {
            let (last, seq) = verify(p)?;
            audit.last = last;
            audit.seq = seq;
        }
        Ok(audit)
    }

    pub fn append(&mut self, mut body: Value) -> Result<String, String> {
        self.seq += 1;
        body["seq"] = json!(self.seq);
        body["prev"] = json!(self.last);
        let h = hash(&self.last, &body);
        body["hash"] = json!(h);
        if let Some(p) = &self.path {
            let mut f = OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
                .map_err(|e| format!("audit log: {e}"))?;
            writeln!(f, "{}", body)
                .and_then(|_| f.sync_data())
                .map_err(|e| format!("audit log: {e}"))?;
        } else {
            if self.memory.len() >= 10_000 {
                self.memory.remove(0);
            }
            self.memory.push(body);
        }
        self.last = h.clone();
        Ok(h)
    }

    pub fn recent(&self, n: usize) -> Vec<Value> {
        if let Some(p) = &self.path {
            let Ok(f) = File::open(p) else { return vec![] };
            let lines: Vec<Value> = BufReader::new(f)
                .lines()
                .map_while(Result::ok)
                .filter_map(|l| serde_json::from_str(&l).ok())
                .collect();
            return lines[lines.len().saturating_sub(n)..].to_vec();
        }
        self.memory[self.memory.len().saturating_sub(n)..].to_vec()
    }
}

/// Check the whole chain; returns (last hash, last seq).
pub fn verify(path: &Path) -> Result<(String, u64), String> {
    let f = File::open(path).map_err(|e| format!("audit log: {e}"))?;
    let mut prev = GENESIS.to_string();
    let mut seq = 0u64;
    for (i, line) in BufReader::new(f).lines().enumerate() {
        let line = line.map_err(|e| format!("audit log: {e}"))?;
        if line.trim().is_empty() {
            continue;
        }
        let mut rec: Value = serde_json::from_str(&line)
            .map_err(|_| format!("audit log line {} is not JSON", i + 1))?;
        let claimed = rec
            .get("hash")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if rec.get("prev").and_then(Value::as_str) != Some(prev.as_str()) {
            return Err(format!(
                "audit chain broken at line {}: prev mismatch",
                i + 1
            ));
        }
        let n = rec.get("seq").and_then(Value::as_u64).unwrap_or(0);
        if n != seq + 1 {
            return Err(format!(
                "audit chain broken at line {}: sequence gap",
                i + 1
            ));
        }
        rec.as_object_mut().unwrap().remove("hash");
        if hash(&prev, &rec) != claimed {
            return Err(format!(
                "audit chain broken at line {}: content altered",
                i + 1
            ));
        }
        prev = claimed;
        seq = n;
    }
    Ok((prev, seq))
}
