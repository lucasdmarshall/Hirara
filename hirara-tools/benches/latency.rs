//! Percentile latency for one typical call of each tool. Forty samples.
use serde_json::{Value, json};
use std::time::Instant;

fn call(action: &str, body: Value) -> Value {
    let mut body = body;
    body["action"] = json!(action);
    hirara_tools::dispatch(body).unwrap_or_else(|e| json!({"error": e}))
}

fn percentiles(action: &str, body: Value) -> (u128, u128) {
    let mut samples = Vec::with_capacity(40);
    for _ in 0..40 {
        let started = Instant::now();
        let _ = call(action, body.clone());
        samples.push(started.elapsed().as_micros());
    }
    samples.sort_unstable();
    (samples[20], samples[38])
}

fn main() {
    let pem = {
        let key = rcgen::KeyPair::generate().unwrap();
        let params = rcgen::CertificateParams::new(vec!["example.com".into()]).unwrap();
        params.self_signed(&key).unwrap().pem()
    };
    let db = std::env::temp_dir().join(format!("hirara-bench-{}.db", std::process::id()));
    let path = db.to_string_lossy().to_string();
    let _ = std::fs::remove_file(&path);
    hirara_tools::install_scope_key("hub-scope-key");
    let mut audit = json!({"client": "North", "domain": "example.com", "records": {"spf": "v=spf1 -all", "dmarc": "v=DMARC1; p=none"}});
    audit["scope_authorization"] =
        json!(hirara_tools::security_scope_authorization(&audit).unwrap());
    let cases = vec![
        ("language_normalize", json!({"text": "Where is my order?"})),
        (
            "text_diff",
            json!({"a": "Pay within ten days. Thanks.", "b": "Pay within thirty days. Thanks.", "granularity": "sentence"}),
        ),
        (
            "record_match",
            json!({"left": [{"id": "1", "name": "Ada Lovelace", "total": 10}], "right": [{"id": "a", "name": "Ada Lovelce", "total": 10}], "fields": ["name", "total"], "tolerances": {"total": 1.0}}),
        ),
        (
            "snapshot_store",
            json!({"db": path, "name": "bench", "payload": {"price": 10}}),
        ),
        (
            "monitor_job",
            json!({"db": path, "op": "history", "name": "missing"}),
        ),
        (
            "notify_send",
            json!({"to": "a@b.c", "subject": "Hi", "body": "Pay the invoice"}),
        ),
        (
            "report_render",
            json!({"title": "Weekly", "sections": [{"title": "Spend", "table": {"headers": ["Vendor"], "rows": [["Acme"]]}}]}),
        ),
        (
            "invoice_intake",
            json!({"invoices": [{"id": "a", "text": "Supplier: Acme\nInvoice: INV-1\nTotal: 100.00\nBank: 111\nItem: Widget | 2 | 40\n"}]}),
        ),
        (
            "invoice_match_po",
            json!({"invoices": [{"supplier": "Acme", "total": "100", "bank": "1"}], "purchase_orders": [{"po": "PO", "supplier": "Acme", "total": 100.0, "bank": "1"}]}),
        ),
        (
            "invoice_post_accounting",
            json!({"matches": [{"invoice": "INV-1", "ledger": {"account": "5000", "amount": 10}}], "dry_run": true}),
        ),
        (
            "resume_intake",
            json!({"resumes": [{"id": "r", "text": "Name: Ada\nSkills: rust\nPage 1: Built rust"}]}),
        ),
        (
            "resume_shortlist",
            json!({"profiles": [{"id": "r", "status": "parsed", "skills": ["rust"], "evidence": [{"page": "1", "quote": "Built rust"}]}], "rubric": {"must_haves": ["rust"], "weights": {"rust": 1}}}),
        ),
        (
            "interview_schedule",
            json!({"shortlist": ["r"], "duration_min": 30, "window": {"start": "2026-04-06T09:00:00Z", "end": "2026-04-06T12:00:00Z"}}),
        ),
        (
            "support_ingest",
            json!({"messages": [{"id": "1", "subject": "order", "body": "Where is my order?"}]}),
        ),
        (
            "support_triage",
            json!({"messages": [{"id": "1", "body": "Where is my order?"}], "categories": [{"name": "shipping", "keywords": ["order"]}], "knowledge_base": [{"id": "kb", "text": "Orders ship in three days."}]}),
        ),
        (
            "support_reply_send",
            json!({"drafts": [{"id": "1", "draft": "Thanks"}]}),
        ),
        (
            "contract_review",
            json!({"versions": [{"text": "1. Payment. Pay in 10 days."}, {"text": "1. Payment. Pay in 30 days."}], "playbook": []}),
        ),
        (
            "contract_sign_request",
            json!({"document": "msa.pdf", "signers": [{"email": "a@b.c"}]}),
        ),
        (
            "email_auth_check",
            json!({"domain": "example.com", "records": {"spf": "v=spf1 -all", "dkim": "v=DKIM1; p=abc", "dmarc": "v=DMARC1; p=reject"}}),
        ),
        (
            "tls_inspect",
            json!({"pem": pem, "host": "example.com", "now": 0}),
        ),
        ("security_audit", audit),
        (
            "report_build",
            json!({"template": {"queries": [{"name": "revenue", "sql": "SELECT amount FROM sales"}], "kpis": [{"name": "revenue", "query": "revenue"}]}, "results": {"revenue": {"rows": [[10], [12]]}}, "compare_to": {"revenue": {"rows": [[20]]}}}),
        ),
        (
            "report_deliver",
            json!({"recipients": ["cfo@example.com"], "message": "Weekly"}),
        ),
        (
            "recording_transcribe",
            json!({"files": [{"path": "a.wav", "transcript": "hello", "duration": 1, "language": "en"}]}),
        ),
        (
            "call_qa_score",
            json!({"transcripts": [{"id": "c", "segments": [{"start": 1, "text": "sorry, TODO call"}]}], "rubric": [{"id": "e", "phrases": ["sorry"], "weight": 1}]}),
        ),
        (
            "action_tracker",
            json!({"db": path, "now": "2026-04-02", "items": [{"title": "call", "owner": "sam", "due": "2026-04-01"}]}),
        ),
        (
            "incident_diagnose",
            json!({"since": "2026-04-01T00:00:00Z", "events": [{"at": "2026-04-01T01:00:00Z", "text": "timeout database"}], "runbooks": [{"id": "rb", "match": ["timeout"], "steps": []}]}),
        ),
        (
            "incident_remediate",
            json!({"incident_id": "i", "runbook_step_id": "s", "target": "api", "runbooks": [{"steps": [{"id": "s", "action": "restart_pool", "allow": true}]}]}),
        ),
        (
            "incident_alert",
            json!({"incident_id": "i", "message": "timeout", "severity": "high"}),
        ),
        (
            "stock_scan",
            json!({"codes": ["SKU1"], "inventory": [{"sku": "SKU1", "on_hand": 1}], "mode": "count"}),
        ),
        (
            "receipt_digitize",
            json!({"receipts": [{"id": "r", "text": "SKU1 2 5.00\nTotal 10.00"}]}),
        ),
        (
            "reorder_check",
            json!({"inventory": [{"sku": "SKU1", "on_hand": 2, "sold": 14}], "sales_window_days": 14, "lead_times": {"SKU1": 7}}),
        ),
    ];
    println!("tool,p50_us,p95_us");
    for (action, body) in cases {
        let (p50, p95) = percentiles(action, body);
        println!("{action},{p50},{p95}");
    }
    let dir = std::env::temp_dir().join(format!("hirara-bench-in-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("note.txt"), "hello").unwrap();
    let (p50, p95) = percentiles(
        "source_ingest",
        json!({"path": dir.join("note.txt"), "roots": [dir.to_string_lossy()]}),
    );
    println!("source_ingest,{p50},{p95}");
    call(
        "competitor_snapshot",
        json!({"db": &path, "at": "2026-04-01T00:00:00Z", "competitors": [{"name": "Acme", "pages": [{"url": "https://acme.example", "text": "Pro $12/month\nFeature: SSO"}]}]}),
    );
    call(
        "competitor_snapshot",
        json!({"db": &path, "at": "2026-05-01T00:00:00Z", "competitors": [{"name": "Acme", "pages": [{"url": "https://acme.example", "text": "Pro $18/month\nFeature: SSO"}]}]}),
    );
    let (p50, p95) = percentiles(
        "competitor_diff_report",
        json!({"db": &path, "competitor": "Acme", "threshold": 1.0}),
    );
    println!("competitor_diff_report,{p50},{p95}");
    let (p50, p95) = percentiles(
        "competitor_snapshot",
        json!({"db": &path, "at": "2026-06-01T00:00:00Z", "competitors": [{"name": "Other", "pages": [{"url": "https://other.example", "text": "Pro $9/month\nFeature: API"}]}]}),
    );
    println!("competitor_snapshot,{p50},{p95}");

    println!("scale");
    for n in [10_usize, 100, 1000] {
        let invoices: Vec<Value> = (0..n).map(|i| json!({"id": i, "text": format!("Supplier: Acme\nInvoice: INV-{i}\nTotal: {i}.00\nBank: 1\n")})).collect();
        let started = Instant::now();
        call("invoice_intake", json!({"invoices": invoices}));
        println!(
            "invoice_intake,{n},{}ms,rss {}",
            started.elapsed().as_millis(),
            rss_kb()
        );
    }
    let started = Instant::now();
    for i in 0..2000 {
        call(
            "snapshot_store",
            json!({"db": &path, "name": "grow", "payload": {"i": i}}),
        );
    }
    println!(
        "snapshot_store,2000,{}ms,rss {}",
        started.elapsed().as_millis(),
        rss_kb()
    );
    for n in [40_usize, 160, 640] {
        let a = (0..n)
            .map(|i| format!("sentence {i}."))
            .collect::<Vec<_>>()
            .join(" ");
        let b = (0..n)
            .map(|i| format!("sentence {}.", i + 3))
            .collect::<Vec<_>>()
            .join(" ");
        let started = Instant::now();
        call(
            "text_diff",
            json!({"a": a, "b": b, "granularity": "sentence"}),
        );
        println!(
            "text_diff,{n},{}ms,rss {}",
            started.elapsed().as_millis(),
            rss_kb()
        );
    }
    for n in [25_usize, 75, 150] {
        let left: Vec<Value> = (0..n)
            .map(|i| json!({"id": i, "name": format!("Person {i} Lee")}))
            .collect();
        let right: Vec<Value> = (0..n)
            .map(|i| json!({"id": format!("r{i}"), "name": format!("Person {i} Lee")}))
            .collect();
        let started = Instant::now();
        call(
            "record_match",
            json!({"left": left, "right": right, "fields": ["name"], "threshold": 0.9}),
        );
        println!(
            "record_match,{n},{}ms,rss {}",
            started.elapsed().as_millis(),
            rss_kb()
        );
    }
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(&dir);
}

fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}
