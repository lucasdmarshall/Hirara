//! The decision engine.
//!
//! evaluate  → allow / approval_required / deny, before a tool runs
//! register  → bind a human approval request to one exact call
//! redeem    → check a human answer against that binding, once
//! observe   → after a tool runs: redact secrets, taint the session
//! record    → append the outcome to the audit chain

use crate::catalog::{self, Tier};
use crate::{audit::Audit, canonical, dlp};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const APPROVAL_KEY: &str = "_approval";
const MAX_SESSIONS: usize = 10_000;
const MAX_PENDING: usize = 1_024;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// "enforce" (default) or "audit" (decide and log, never block).
    pub mode: Option<String>,
    /// Per-tool tier overrides: {"file_read": "read"}.
    pub tiers: HashMap<String, String>,
    /// Tools refused outright.
    pub deny: Vec<String>,
    /// Ingest tools whose output is trusted and does not taint.
    pub trusted_ingest: Vec<String>,
    /// Tiers that need approval once a session has read untrusted content.
    /// Default: write, egress.
    pub taint_gates: Option<Vec<String>>,
    /// "connection_id:tool_name" pairs known to be read-only upstream.
    pub connector_readonly: Vec<String>,
    /// Seconds a bound approval stays redeemable. Default 900.
    pub approval_ttl_secs: Option<u64>,
    /// JSONL audit file. None keeps a bounded in-memory chain.
    pub audit_path: Option<String>,
}

#[derive(Default)]
struct Session {
    tainted_by: Vec<String>,
    last_seen: u64,
}

struct Pending {
    session: String,
    digest: String,
    tool: String,
    expires: u64,
}

pub struct Engine {
    enforce: bool,
    tiers: HashMap<String, Tier>,
    deny: HashSet<String>,
    trusted_ingest: HashSet<String>,
    taint_gates: Vec<Tier>,
    connector_readonly: HashSet<String>,
    ttl: u64,
    sessions: HashMap<String, Session>,
    pending: HashMap<String, Pending>,
    audit: Audit,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Arguments with the approval reference removed.
pub fn strip(args: &Value) -> Value {
    let mut a = if args.is_object() {
        args.clone()
    } else {
        json!({})
    };
    a.as_object_mut().unwrap().remove(APPROVAL_KEY);
    a
}

/// What an approval is bound to: this tool with exactly these arguments.
pub fn digest(tool: &str, args: &Value) -> String {
    let body = json!({"tool": tool, "args": strip(args)});
    hex::encode(Sha256::digest(canonical(&body).as_bytes()))
}

/// A batch approval is bound to the ordered list of per-call digests, not to
/// a looser description of the batch.
pub fn batch_digest(calls: &[(&str, &Value)]) -> String {
    let parts: Vec<String> = calls.iter().map(|(tool, args)| digest(tool, args)).collect();
    hex::encode(Sha256::digest(canonical(&json!(parts)).as_bytes()))
}

impl Engine {
    pub fn new(config: Config) -> Result<Engine, String> {
        let mut tiers = HashMap::new();
        for (tool, t) in &config.tiers {
            tiers.insert(
                tool.clone(),
                Tier::parse(t).ok_or(format!("unknown tier {t:?} for {tool}"))?,
            );
        }
        let taint_gates = match &config.taint_gates {
            None => vec![Tier::Write, Tier::Egress],
            Some(v) => v
                .iter()
                .map(|t| Tier::parse(t).ok_or(format!("unknown tier {t:?}")))
                .collect::<Result<_, _>>()?,
        };
        let enforce = match config.mode.as_deref() {
            None | Some("enforce") => true,
            Some("audit") => false,
            Some(m) => return Err(format!("unknown policy mode {m:?}")),
        };
        Ok(Engine {
            enforce,
            tiers,
            deny: config.deny.into_iter().collect(),
            trusted_ingest: config.trusted_ingest.into_iter().collect(),
            taint_gates,
            connector_readonly: config.connector_readonly.into_iter().collect(),
            ttl: config.approval_ttl_secs.unwrap_or(900).clamp(30, 86_400),
            sessions: HashMap::new(),
            pending: HashMap::new(),
            audit: Audit::open(config.audit_path.map(PathBuf::from))?,
        })
    }

    /// Effective tier and whether the tool reaches the network.
    pub fn classify(&self, tool: &str, args: &Value) -> (Tier, bool) {
        let (base, network) = catalog::base(tool).unwrap_or((Tier::Irreversible, true));
        let mut tier = catalog::escalate(tool, base, args);
        if tool == "connector_call" {
            let key = format!(
                "{}:{}",
                args.get("connection_id")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                args.get("tool_name").and_then(Value::as_str).unwrap_or("")
            );
            if self.connector_readonly.contains(&key) {
                tier = Tier::Ingest;
            }
        }
        if let Some(t) = self.tiers.get(tool) {
            tier = *t;
        }
        (tier, network)
    }

    fn touch(&mut self, session: &str) -> &mut Session {
        if !self.sessions.contains_key(session)
            && self.sessions.len() >= MAX_SESSIONS
            && let Some(oldest) = self
                .sessions
                .iter()
                .min_by_key(|(_, s)| s.last_seen)
                .map(|(k, _)| k.clone())
        {
            self.sessions.remove(&oldest);
        }
        let s = self.sessions.entry(session.to_string()).or_default();
        s.last_seen = now();
        s
    }

    pub fn evaluate(&mut self, session: &str, tool: &str, args: &Value) -> Value {
        let clean = strip(args);
        let (tier, network) = self.classify(tool, &clean);
        let d = digest(tool, &clean);
        let tainted_by = self.touch(session).tainted_by.clone();
        let leaked = if network {
            dlp::find(&dlp::flatten(&clean))
        } else {
            Vec::new()
        };
        let mut reasons: Vec<String> = Vec::new();
        let verdict = if self.deny.contains(tool) {
            reasons.push("tool is on the operator deny list".into());
            "deny"
        } else if !leaked.is_empty() {
            reasons.push(format!(
                "secret in outbound arguments: {}",
                leaked.join(", ")
            ));
            "deny"
        } else if tier == Tier::Irreversible {
            reasons.push("irreversible action".into());
            "approval_required"
        } else if !tainted_by.is_empty() && self.taint_gates.contains(&tier) {
            reasons.push(format!(
                "session has read untrusted content (from {})",
                tainted_by.join(", ")
            ));
            "approval_required"
        } else {
            "allow"
        };
        json!({
            "verdict": verdict,
            "enforced": self.enforce,
            "tier": tier,
            "network": network,
            "digest": d,
            "reasons": reasons,
            "tainted_by": tainted_by,
        })
    }

    pub fn register(
        &mut self,
        request_id: &str,
        session: &str,
        tool: &str,
        args: &Value,
    ) -> Result<(), String> {
        let t = now();
        self.pending.retain(|_, p| p.expires > t);
        if self.pending.len() >= MAX_PENDING {
            return Err("too many pending approvals".into());
        }
        if self.pending.contains_key(request_id) {
            return Err("approval request already registered".into());
        }
        self.pending.insert(
            request_id.to_string(),
            Pending {
                session: session.to_string(),
                digest: digest(tool, args),
                tool: tool.to_string(),
                expires: t + self.ttl,
            },
        );
        Ok(())
    }

    /// `status`/`answer` come from the human side of the approval store, read
    /// by the hub, never from the agent.
    pub fn redeem(
        &mut self,
        request_id: &str,
        session: &str,
        tool: &str,
        args: &Value,
        status: &str,
        answer: Option<&str>,
    ) -> Result<(), String> {
        let t = now();
        let Some(p) = self.pending.get(request_id) else {
            return Err(
                "approval reference is unknown, already used, or was not issued by the hub".into(),
            );
        };
        if p.expires <= t {
            self.pending.remove(request_id);
            return Err("approval expired; ask again".into());
        }
        if p.session != session {
            return Err("approval belongs to another session".into());
        }
        if p.tool != tool || p.digest != digest(tool, args) {
            return Err(
                "approval was granted for a different action or different arguments".into(),
            );
        }
        match (status, answer) {
            ("answered", Some("approve")) => {
                self.pending.remove(request_id);
                Ok(())
            }
            ("answered", _) | ("expired", _) | ("cancelled", _) => {
                self.pending.remove(request_id);
                Err(format!(
                    "approval not granted (status {status}, answer {})",
                    answer.unwrap_or("none")
                ))
            }
            _ => Err("approval still pending; wait for the person to answer".into()),
        }
    }

    pub fn observe(&mut self, session: &str, tool: &str, args: &Value, mut result: Value) -> Value {
        // Whatever came back over the network is outside content, whatever
        // tier the call itself had: a POST, a replayed request or an unknown
        // tool can return an injection as easily as a fetch can.
        let (tier, network) = self.classify(tool, &strip(args));
        let failed = result.get("error").map(|e| !e.is_null()).unwrap_or(false);
        let text = dlp::flatten(&result);
        let markers = dlp::injection_markers(&text);
        let mut tainted = false;
        if (tier == Tier::Ingest || network) && !failed && !self.trusted_ingest.contains(tool) {
            let s = self.touch(session);
            if !s.tainted_by.iter().any(|t| t == tool) {
                s.tainted_by.push(tool.to_string());
            }
            tainted = true;
        }
        let redactions = dlp::redact(&mut result);
        json!({"result": result, "redactions": redactions, "injection_markers": markers, "tainted": tainted})
    }

    pub fn record(&mut self, mut event: Value) -> Result<String, String> {
        if !event.is_object() {
            return Err("audit event must be an object".into());
        }
        event["ts"] = json!(now());
        self.audit.append(event)
    }

    pub fn recent_audit(&self, n: usize) -> Vec<Value> {
        self.audit.recent(n)
    }

    pub fn session(&self, session: &str) -> Value {
        let s = self.sessions.get(session);
        json!({"session": session, "tainted_by": s.map(|s| s.tainted_by.clone()).unwrap_or_default()})
    }

    /// Operator action only (the hub exposes it behind the human token).
    pub fn clear_taint(&mut self, session: &str) {
        if let Some(s) = self.sessions.get_mut(session) {
            s.tainted_by.clear();
        }
    }
}
