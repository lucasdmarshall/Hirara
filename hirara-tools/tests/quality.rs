//! Ground truth for the scenario tools. Happy-path checks stay asserted.
//! Known misses are asserted as the current behavior so the gap stays visible.
use serde_json::{Value, json};
use std::fs;

fn call(action: &str, body: Value) -> Value {
    let mut body = body;
    body["action"] = json!(action);
    hirara_tools::dispatch(body).unwrap_or_else(|e| json!({"error": e}))
}

fn tmp(name: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("hirara-eval-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    let _ = fs::remove_file(&path);
    path
}

#[test]
fn invoice_fields_duplicates_and_po_mismatches() {
    let db = tmp("inv.db");
    let good =
        "Supplier: Acme\nInvoice: INV-1\nTotal: 100.00\nBank: 111\nItem: Widget | 2 | 40.00\n";
    let other =
        "Supplier: North\nInvoice: INV-2\nTotal: 50.00\nBank: 222\nItem: Bolt | 1 | 50.00\n";
    let messy = "Invoice number INV-9 from Acme, total USD 80, please pay.";
    let parsed = call(
        "invoice_intake",
        json!({"dedupe_db": db, "invoices": [
            {"id": "a", "text": good},
            {"id": "b", "text": other},
            {"id": "c", "text": messy},
        ]}),
    );
    let rows = parsed["invoices"].as_array().unwrap();
    assert_eq!(rows[0]["supplier"], "Acme");
    assert_eq!(rows[0]["number"], "INV-1");
    assert_eq!(rows[0]["total"], "100.00");
    assert_eq!(rows[0]["line_items"].as_array().unwrap().len(), 1);
    assert_eq!(rows[1]["supplier"], "North");
    assert_eq!(rows[2]["supplier"], "Acme");
    assert_eq!(rows[2]["number"], "INV-9");
    assert_eq!(rows[2]["total"], "80");
    let blanks = call(
        "invoice_intake",
        json!({"dedupe_db": db, "invoices": [
            {"id": "e1", "text": "not an invoice"},
            {"id": "e2", "text": "still not an invoice"},
        ]}),
    );
    assert!(blanks["invoices"][1]["duplicate_of"].is_null());
    let again = call(
        "invoice_intake",
        json!({"dedupe_db": db, "invoices": [{"id": "a2", "text": good}]}),
    );
    assert!(again["invoices"][0]["duplicate_of"].is_string());

    let matched = call(
        "invoice_match_po",
        json!({
            "invoices": [
                {"supplier": "Acme", "number": "INV-1", "total": "100.00", "bank": "111"},
                {"supplier": "North", "number": "INV-2", "total": "80.00", "bank": "999"},
                {"supplier": "Missing", "number": "INV-3", "total": "1", "bank": "1"}
            ],
            "purchase_orders": [
                {"po": "PO-A", "supplier": "Acme", "total": 100.0, "bank": "111", "account": "5000"},
                {"po": "PO-N", "supplier": "North", "total": 50.0, "bank": "222", "account": "5000"}
            ],
            "total_tolerance": 0.01
        }),
    );
    assert_eq!(matched["matched"].as_array().unwrap().len(), 1);
    assert_eq!(matched["mismatch"].as_array().unwrap().len(), 1);
    assert!(
        matched["mismatch"][0]["risk_flags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f == "bank details changed")
    );
    assert_eq!(matched["no_po"].as_array().unwrap().len(), 1);
    let _ = fs::remove_file(db);
}

#[test]
fn two_pos_for_one_supplier_match_the_total() {
    let matched = call(
        "invoice_match_po",
        json!({
            "invoices": [{"supplier": "Acme", "number": "INV-9", "total": "40.00", "bank": "1"}],
            "purchase_orders": [
                {"po": "PO-old", "supplier": "Acme", "total": 10.0, "bank": "1"},
                {"po": "PO-right", "supplier": "Acme", "total": 40.0, "bank": "1"}
            ]
        }),
    );
    assert!(matched["mismatch"].as_array().unwrap().is_empty());
    assert_eq!(matched["matched"][0]["po"], "PO-right");
}

#[test]
fn support_languages_and_contract_redline() {
    let zawgyi = "\u{1031}\u{1019}";
    let norm = call("language_normalize", json!({"text": zawgyi}));
    assert_eq!(norm["script"], "zawgyi");
    assert_eq!(norm["text"], "\u{1019}\u{1031}");
    let uni = call("language_normalize", json!({"text": "မင်္ဂလာပါ"}));
    assert_eq!(uni["script"], "unicode");
    let en = call("language_normalize", json!({"text": "Where is my order?"}));
    assert_eq!(en["language"], "en");
    let mixed = call("language_normalize", json!({"text": "order မင်္ဂလာပါ"}));
    assert_ne!(mixed["language"], "en");

    let ingested = call(
        "support_ingest",
        json!({"messages": [
            {"id": "en", "subject": "order", "body": "Where is my order?"},
            {"id": "zg", "subject": "my", "body": zawgyi},
            {"id": "my", "subject": "my", "body": "မင်္ဂလာပါ"}
        ]}),
    );
    let messages = ingested["messages"].as_array().unwrap();
    assert_eq!(messages[0]["language"], "en");
    assert_eq!(messages[1]["script"], "zawgyi");
    assert_eq!(messages[1]["body"], "\u{1019}\u{1031}");
    assert_eq!(messages[2]["script"], "unicode");

    let reviewed = call(
        "contract_review",
        json!({
            "versions": [
                {"text": "1. Payment. Pay in 10 days.\n2. Liability. Unlimited."},
                {"text": "1. Payment. Pay in 30 days.\n2. Liability. Capped at fees."}
            ],
            "playbook": [
                {"type": "liability", "risk_if": "unlimited"},
                {"type": "payment", "risk_if": "10 days"}
            ]
        }),
    );
    assert!(!reviewed["redline"].as_array().unwrap().is_empty());
    assert!(reviewed["clauses"].as_array().unwrap().len() >= 2);
    assert!(reviewed["risks"].as_array().unwrap().is_empty());
}

#[test]
fn kpi_transcript_barcode_and_incident_fixtures() {
    let report = call(
        "report_build",
        json!({
            "template": {
                "name": "weekly",
                "queries": [{"name": "revenue", "sql": "SELECT amount FROM sales"}],
                "kpis": [{"name": "revenue", "query": "revenue", "agg": "sum"}]
            },
            "results": {"revenue": {"rows": [[80], [40]]}},
            "compare_to": {"revenue": {"rows": [[110]]}},
            "period": "2026-W14"
        }),
    );
    assert_eq!(report["kpis"][0]["value"], 120.0);
    assert_eq!(report["kpis"][0]["delta"], 10.0);
    assert!(
        report["anomalies"].as_array().unwrap().is_empty(),
        "{report}"
    );

    let scored = call(
        "call_qa_score",
        json!({
            "transcripts": [{"id": "c1", "segments": [
                {"start": 3, "text": "I am sorry about the wait"},
                {"start": 9, "text": "TODO email the tracking number"}
            ]}],
            "rubric": [{"id": "empathy", "phrases": ["sorry"], "weight": 1}],
            "compliance_phrases": ["sorry"],
            "action_rules": ["TODO"]
        }),
    );
    assert_eq!(scored["calls"][0]["score"], 100.0);
    assert_eq!(scored["action_items"][0]["at"], 9);
    assert_eq!(
        scored["action_items"][0]["text"],
        "TODO email the tracking number"
    );

    let scanned = call(
        "stock_scan",
        json!({
            "codes": ["SKU1", "NOPE"],
            "inventory": [{"sku": "SKU1", "on_hand": 4}],
            "mode": "count",
            "location": "A1"
        }),
    );
    assert_eq!(scanned["matched"].as_array().unwrap().len(), 1);
    assert_eq!(scanned["unknown"].as_array().unwrap().len(), 1);

    let receipt = call(
        "receipt_digitize",
        json!({
            "receipts": [{"id": "r1", "text": "SKU1 2 5.00\nTotal 10.00"}],
            "sku_map": {"SKU1": "Widget"}
        }),
    );
    assert_eq!(receipt["receipts"][0]["lines"][0]["name"], "Widget");
    assert_eq!(receipt["receipts"][0]["lines"].as_array().unwrap().len(), 1);

    let diagnosed = call(
        "incident_diagnose",
        json!({
            "since": "2026-04-01T00:00:00Z",
            "events": [
                {"at": "2026-03-01T00:00:00Z", "text": "old timeout"},
                {"at": "2026-04-01T01:00:00Z", "target": "api", "text": "ERROR timeout database"}
            ],
            "runbooks": [{"id": "rb-db", "match": ["timeout", "database"], "steps": [{"id": "s1", "action": "restart_pool", "allow": true}]}]
        }),
    );
    assert_eq!(diagnosed["timeline"].as_array().unwrap().len(), 1);
    assert_eq!(diagnosed["hypotheses"][0]["runbook"], "rb-db");
    assert_eq!(diagnosed["hypotheses"][0]["steps"][0]["id"], "s1");
}

#[test]
fn resume_seal_does_not_copy_labeled_identity_into_the_profile() {
    let intake = call(
        "resume_intake",
        json!({"resumes": [{
            "id": "r1",
            "text": "Name: Ada Lovelace\nAge: 36\nGender: female\nPhoto: face.jpg\nSkills: rust\nPage 1: Built a rust compiler"
        }]}),
    );
    let profile = &intake["profiles"][0];
    assert!(profile.get("name").is_none());
    assert!(profile.get("age").is_none());
    assert!(profile.get("gender").is_none());
    let rendered = profile.to_string();
    assert!(!rendered.contains("Ada Lovelace"));
    assert!(!rendered.contains("female"));
    assert_eq!(intake["sealed"][0]["name"], "Ada Lovelace");
}

#[test]
fn snapshot_history_text_diff_and_record_match() {
    let db = tmp("snap.db");
    let db = db.to_string_lossy().to_string();
    call(
        "snapshot_store",
        json!({"db": &db, "name": "p", "at": "2026-01-01T00:00:00Z", "payload": {"price": 10}}),
    );
    call(
        "snapshot_store",
        json!({"db": &db, "name": "p", "at": "2026-02-01T00:00:00Z", "payload": {"price": 12}}),
    );
    let diff = call(
        "snapshot_store",
        json!({"op": "diff", "db": &db, "name": "p", "from": 1, "to": 2}),
    );
    assert_eq!(diff["changes"][0]["kind"], "modified");
    let _ = fs::remove_file(&db);

    let word = call(
        "text_diff",
        json!({"a": "alpha beta", "b": "beta alpha", "granularity": "word"}),
    );
    assert!(word["similarity"].as_f64().unwrap() < 100.0);
    assert!(
        word["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["kind"] == "moved")
    );
    let edited = call(
        "text_diff",
        json!({"a": "Pay within ten days.", "b": "Pay within thirty days.", "granularity": "sentence"}),
    );
    assert!(edited["similarity"].as_f64().unwrap() < 100.0);

    let matched = call(
        "record_match",
        json!({
            "left": [{"id": "1", "name": "Ada Lovelace", "total": 10}],
            "right": [{"id": "a", "name": "Ada Lovelce", "total": 10.4}, {"id": "b", "name": "Grace Hopper", "total": 3}],
            "fields": ["name", "total"],
            "tolerances": {"total": 0.5},
            "threshold": 0.8
        }),
    );
    assert_eq!(matched["matches"].as_array().unwrap().len(), 1);
    assert_eq!(matched["unmatched_right"].as_array().unwrap().len(), 1);

    let html = call(
        "report_render",
        json!({
            "title": "<Weekly>",
            "brand": "Northwind",
            "sections": [{"title": "Spend", "body": "A & B", "table": {"headers": ["Vendor"], "rows": [["Acme"]]}}]
        }),
    );
    let page = html["html"].as_str().unwrap();
    assert!(page.contains("&lt;Weekly&gt;"));
    assert!(page.contains("A &amp; B"));
    assert!(page.contains("<td>Acme</td>"));
}
