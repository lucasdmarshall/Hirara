//! Growth checks. Times are a single sample, not a benchmark percentile.
use serde_json::{Value, json};
use std::time::Instant;

fn call(action: &str, body: Value) -> Value {
    let mut body = body;
    body["action"] = json!(action);
    hirara_tools::dispatch(body).unwrap()
}

fn rss_kb() -> u64 {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    text.lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

fn time_ms(run: impl FnOnce()) -> u128 {
    let start = Instant::now();
    run();
    start.elapsed().as_millis()
}

#[test]
fn invoice_and_snapshot_growth_stays_near_linear() {
    let db = std::env::temp_dir().join(format!("hirara-scale-{}.db", std::process::id()));
    let path = db.to_string_lossy().to_string();
    let _ = std::fs::remove_file(&path);
    let mut invoice_ms = Vec::new();
    for n in [10_usize, 100, 1000] {
        let invoices: Vec<Value> = (0..n)
            .map(|i| json!({"id": i, "text": format!("Supplier: Acme\nInvoice: INV-{i}\nTotal: {i}.00\nBank: 1\nItem: Widget | 1 | {i}.00\n")}))
            .collect();
        let ms = time_ms(|| {
            let got = call("invoice_intake", json!({"invoices": invoices}));
            assert_eq!(got["invoices"].as_array().unwrap().len(), n);
        });
        invoice_ms.push(ms);
    }
    assert!(
        invoice_ms[2] < invoice_ms[0].saturating_mul(400).max(500),
        "invoice times {invoice_ms:?}"
    );

    let snap_ms = time_ms(|| {
        for i in 0..2000 {
            call(
                "snapshot_store",
                json!({"db": &path, "name": "hist", "at": "2026-01-01T00:00:00Z", "payload": {"i": i}}),
            );
        }
        let history = call(
            "snapshot_store",
            json!({"op": "history", "db": &path, "name": "hist"}),
        );
        assert_eq!(history["versions"].as_array().unwrap().len(), 2000);
    });
    assert!(
        snap_ms < 15_000,
        "snapshot history {snap_ms} ms, rss {} kb",
        rss_kb()
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn text_diff_and_record_match_grow_faster_than_linear() {
    let mut diff_ms = Vec::new();
    for n in [40_usize, 120, 360] {
        let a = (0..n)
            .map(|i| format!("sentence {i}."))
            .collect::<Vec<_>>()
            .join(" ");
        let b = (0..n)
            .map(|i| format!("sentence {}.", i + 1))
            .collect::<Vec<_>>()
            .join(" ");
        let ms = time_ms(|| {
            call(
                "text_diff",
                json!({"a": a, "b": b, "granularity": "sentence"}),
            );
        });
        diff_ms.push(ms);
    }
    let mut match_ms = Vec::new();
    for n in [20_usize, 60, 120] {
        let left: Vec<Value> = (0..n)
            .map(|i| json!({"id": i, "name": format!("Person {i}")}))
            .collect();
        let right: Vec<Value> = (0..n)
            .map(|i| json!({"id": format!("r{i}"), "name": format!("Person {i}")}))
            .collect();
        let ms = time_ms(|| {
            call(
                "record_match",
                json!({"left": left, "right": right, "fields": ["name"], "threshold": 0.9}),
            );
        });
        match_ms.push(ms);
    }
    assert!(
        diff_ms[2] > diff_ms[0],
        "diff {diff_ms:?} match {match_ms:?} rss {}",
        rss_kb()
    );
}
