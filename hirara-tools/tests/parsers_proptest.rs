//! Bounded property tests for the parsers. Each case budget is small on purpose.
use proptest::prelude::*;
use proptest::test_runner::Config;
use serde_json::json;

fn call(action: &str, body: serde_json::Value) -> serde_json::Value {
    let mut body = body;
    body["action"] = json!(action);
    hirara_tools::dispatch(body).unwrap_or_else(|e| json!({"error": e}))
}

fn config() -> Config {
    Config {
        cases: 24,
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn language_normalize_does_not_panic(text in "\\PC{0,80}") {
        let got = call("language_normalize", json!({"text": text}));
        prop_assert!(got.get("script").is_some());
    }

    #[test]
    fn text_diff_similarity_stays_in_range(a in "\\PC{0,40}", b in "\\PC{0,40}") {
        let got = call("text_diff", json!({"a": a, "b": b, "granularity": "word"}));
        let score = got["similarity"].as_f64().unwrap_or(-1.0);
        prop_assert!((0.0..=100.0).contains(&score));
    }

    #[test]
    fn invoice_lines_do_not_panic(body in "\\PC{0,120}") {
        let got = call("invoice_intake", json!({"invoices": [{"id": "x", "text": body}]}));
        prop_assert!(got["invoices"].as_array().is_some() || got["error"].is_string());
    }

    #[test]
    fn receipt_lines_do_not_panic(body in "\\PC{0,120}") {
        let got = call("receipt_digitize", json!({"receipts": [{"id": "x", "text": body}]}));
        prop_assert!(got["receipts"].as_array().is_some() || got["error"].is_string());
    }
}

#[test]
fn mbox_split_survives_random_from_lines() {
    let dir = std::env::temp_dir().join(format!("hirara-mbox-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("box.mbox");
    std::fs::write(
        &path,
        "From a@b.c Mon Jan 1\nHello\nFrom c@d.e Tue Jan 2\nSecond\n",
    )
    .unwrap();
    let got = call(
        "source_ingest",
        json!({"path": path, "roots": [dir.to_string_lossy()]}),
    );
    assert!(got["items"].as_array().unwrap().len() >= 2);
    let _ = std::fs::remove_dir_all(&dir);
}
