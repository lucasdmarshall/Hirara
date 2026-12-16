# New-tool scorecard

Release build, 40 samples, Linux, after the fixes from the previous scorecard. The crate has **35** tools: 8 shared and 27 scenario tools.

The formula is unchanged: Overall = `0.35*Quality + 0.20*Speed + 0.15*Performance + 0.30*Security`, one decimal. Speed and performance bands are unchanged, so the new numbers compare with the previous run (overall average **7.3**).

## Rubric

Scores are integers 0–10.

**Quality.** Fraction of a labeled offline fixture the tool gets right, plus the edges it misses.

| Score | Meaning |
|---:|---|
| 10 | Field-level F1 at least 0.95 on a realistic mix, and malformed input is rejected cleanly. |
| 8 | F1 at least 0.8, or the happy path is exact and the format is documented as narrow. |
| 6 | The labeled template is exact. Realistic variants or an important rule are wrong. |
| 4 | Several labeled cases are wrong. |
| 2 | Smoke only. |
| 0 | Panics or the happy path is wrong. |

**Speed.** p95 of one typical call, release build.

| Score | p95 |
|---:|---|
| 10 | under 50 µs |
| 8 | under 250 µs |
| 6 | under 1 ms |
| 4 | under 5 ms |
| 2 | under 50 ms |
| 0 | slower |

**Performance.** How time and RSS behave as the input grows. A quadratic algorithm scores at most 6 even if the measured sizes are still small.

| Score | Meaning |
|---:|---|
| 10 | Linear through 1000 items and RSS stays flat. |
| 8 | Linear, with a disk or allocation cost. |
| 6 | Super-linear in the code, not painful at a few hundred items. |
| 4 | Clearly quadratic and already slow at 100. |
| 2 | Unusable at 1000. |
| 0 | Exhausts memory or does not finish. |

**Security.** Policy tier, preview or batch binding, and the probes in `tests/security.rs`. A realistic bypass caps the score at 5. A missing boundary (roots, URL, SQL class, certificate name) caps it at 4.

## Scores

Previous scores are the ones from the first scorecard. Speed and performance did not change band.

| Tool | Category | Q | S | P | Sec | Overall | Previous |
|---|---|---:|---:|---:|---:|---:|---:|
| `source_ingest` | shared | 6 | 10 | 8 | 8 | 7.7 | 6.5 |
| `monitor_job` | shared | 6 | 8 | 8 | 7 | 7.0 | 7.0 |
| `notify_send` | shared | 7 | 10 | 9 | 8 | 8.2 | 7.3 |
| `record_match` | shared | 7 | 10 | 5 | 8 | 7.6 | 7.6 |
| `snapshot_store` | shared | 7 | 6 | 8 | 8 | 7.2 | 7.2 |
| `report_render` | shared | 7 | 10 | 9 | 8 | 8.2 | 8.2 |
| `language_normalize` | shared | 6 | 10 | 9 | 8 | 7.9 | 7.5 |
| `text_diff` | shared | 7 | 10 | 6 | 8 | 7.8 | 7.4 |
| `invoice_intake` | accounts payable | 6 | 10 | 9 | 7 | 7.6 | 7.2 |
| `invoice_match_po` | accounts payable | 7 | 10 | 9 | 8 | 8.2 | 7.5 |
| `invoice_post_accounting` | accounts payable | 7 | 10 | 9 | 8 | 8.2 | 8.2 |
| `resume_intake` | hr | 6 | 10 | 9 | 7 | 7.6 | 6.9 |
| `resume_shortlist` | hr | 5 | 10 | 9 | 7 | 7.2 | 7.2 |
| `interview_schedule` | hr | 6 | 10 | 8 | 5 | 6.8 | 6.8 |
| `support_ingest` | support | 6 | 10 | 9 | 8 | 7.8 | 7.8 |
| `support_triage` | support | 6 | 10 | 9 | 8 | 7.8 | 7.8 |
| `support_reply_send` | support | 7 | 10 | 9 | 8 | 8.2 | 8.2 |
| `contract_review` | legal | 6 | 10 | 8 | 7 | 7.4 | 7.4 |
| `contract_sign_request` | legal | 7 | 10 | 9 | 7 | 7.9 | 7.9 |
| `competitor_snapshot` | market | 6 | 6 | 8 | 7 | 6.6 | 5.7 |
| `competitor_diff_report` | market | 6 | 8 | 8 | 7 | 7.0 | 7.0 |
| `email_auth_check` | security | 5 | 10 | 9 | 8 | 7.5 | 6.6 |
| `tls_inspect` | security | 5 | 10 | 9 | 8 | 7.5 | 6.3 |
| `security_audit` | security | 5 | 10 | 9 | 7 | 7.2 | 6.0 |
| `report_build` | bi | 6 | 10 | 9 | 8 | 7.9 | 6.6 |
| `report_deliver` | bi | 7 | 10 | 9 | 8 | 8.2 | 8.2 |
| `recording_transcribe` | qa | 6 | 10 | 9 | 8 | 7.8 | 7.8 |
| `call_qa_score` | qa | 6 | 10 | 9 | 7 | 7.5 | 7.5 |
| `action_tracker` | qa | 7 | 6 | 8 | 7 | 6.9 | 6.9 |
| `incident_diagnose` | ops | 6 | 10 | 9 | 7 | 7.5 | 7.5 |
| `incident_remediate` | ops | 6 | 10 | 9 | 8 | 7.9 | 7.2 |
| `incident_alert` | ops | 7 | 10 | 9 | 8 | 8.2 | 7.3 |
| `stock_scan` | retail | 7 | 10 | 9 | 7 | 7.9 | 7.9 |
| `receipt_digitize` | retail | 5 | 10 | 9 | 7 | 7.2 | 7.2 |
| `reorder_check` | retail | 7 | 10 | 9 | 8 | 8.2 | 8.2 |

Overall average: **7.6** (was 7.3).

## Category averages

| Category | Tools | Overall | Previous |
|---|---:|---:|---:|
| shared | 8 | 7.7 | 7.3 |
| accounts payable | 3 | 8.0 | 7.6 |
| hr | 3 | 7.2 | 7.0 |
| support | 3 | 7.9 | 7.9 |
| legal | 2 | 7.7 | 7.7 |
| market | 2 | 6.8 | 6.3 |
| security | 3 | 7.4 | 6.3 |
| bi | 2 | 8.1 | 7.4 |
| qa | 3 | 7.4 | 7.4 |
| ops | 3 | 7.9 | 7.3 |
| retail | 3 | 7.8 | 7.8 |

## What the numbers are based on

The seven probes that were `#[ignore]`d now run in `cargo test` and pass. They were not weakened.

Release p95 (`benches/latency.rs`, 40 samples) stayed in the same band as the first run. The slow calls are still SQLite opens: `action_tracker` 544 µs, `competitor_snapshot` 508 µs, `snapshot_store` 415 µs. `report_build` went from 16 µs to 22 µs because the SQL is parsed. That is still under 50 µs.

Scale, one sample, release: 10 / 100 / 1000 invoices took under 1 ms, under 1 ms, and 3 ms (RSS 8.7 MB to 12.3 MB). 2000 snapshot versions took 672 ms. `text_diff` at 40 / 160 / 640 sentences took under 1 ms, under 1 ms, and 1 ms. `record_match` at 25 / 75 / 150 pairs took under 1 ms, 1 ms, and 6 ms. Both of those last two are still quadratic. Performance stays at most 6 for `text_diff` and 5 for `record_match`.

`cargo test` runs 24 proptest cases each for `language_normalize`, `text_diff`, invoice text and receipt text, plus one mbox with two `From ` lines. No panics.

## What changed, and what is still open

| Was | Tool | Now |
|---|---|---|
| High | `report_build` | `sqlparser` accepts one statement, and only a SELECT (a WITH is accepted when every CTE and the body are selects). `load_extension` is rejected. The tool still does not execute SQL. |
| High | `hickory-resolver` 0.24.4 | 0.26.4. `email_auth_check` with `live: true` uses `TokioResolver::txt_lookup`. Offline records do not call it. RUSTSEC-2026-0514 is gone. |
| High | `zip` 2.6.1 | 9.9.0. `source_ingest` still reads with `by_index` and `read_to_end`. It does not call `ZipArchive::extract`. |
| Medium | `notify_send` | The preview token includes the connector. `incident_alert` goes through the same function. |
| Medium | `incident_remediate` | The preview token includes the step action. A `command` field is still refused. |
| Medium | `source_ingest` | `roots` is required. Each path is canonicalized and must sit inside one root. Zip entries with `..` or a leading `/` are still skipped. |
| Medium | `competitor_snapshot` | A non-public URL is not copied into `needs_fetch`. The check is the same IP classification as the native SSRF guard, plus localhost. Hostnames are not resolved here. |
| Medium | `tls_inspect` | A wildcard matches one label only, at a dot boundary. `*.example.com` does not match `notexample.com`. |
| Medium | `resume_intake` | Name, age, gender and photo of two or more characters are replaced inside evidence quotes. |
| Low | `invoice_intake` | An empty supplier, number or total is not a duplicate key. |
| Low | `invoice_match_po` | Among one supplier's POs, the closest total wins. |
| Low | `security_audit` | `scope_authorization` must be the sha256 of client, domain, domains and hosts. It is a digest of those fields, not a signature under a key the tool holds. The hub still treats the tool as irreversible. |
| Low | `language_normalize` | Mixed ASCII and Myanmar is `mul` / `mixed`. Zawgyi also includes U+1033, U+1034 and U+1050–U+109F. Conversion still only moves a leading U+1031. This is not a statistical Zawgyi model. |
| Info | `text_diff` | Similarity is `200 * LCS / (len(a) + len(b))`. A swap of `alpha` and `beta` is a move and scores below 100. The algorithm is still the quadratic DP. |

`cargo audit` on `hirara-tools/Cargo.lock` reports one warning: `chrono` 0.4.46, RUSTSEC-2026-0543, unmaintained, no fixed upgrade. `source_ingest` and `interview_schedule` use it to parse RFC3339 timestamps. The 22 advisories from the first scorecard (hickory, zip, libsqlite3-sys 0.30.1, pyo3 0.27.2) are gone: hickory-proto/resolver 0.26.4, zip 9.9.0, libsqlite3-sys 0.41.0, pyo3 0.29.3.

`cargo deny` is still not installed, and there is no `deny.toml`. `cargo audit` is the check that was run.

`interview_schedule` still hashes the slot times and the shortlist, not the timezone string. The invite body, which does include the timezone, is covered by `notify_send`. Security stays 5.

## How to reproduce

```sh
cargo test --manifest-path hirara-tools/Cargo.toml --locked --lib --tests
cargo clippy --manifest-path hirara-tools/Cargo.toml --lib -- -D warnings
cargo bench --manifest-path hirara-tools/Cargo.toml --bench latency
cargo audit --file hirara-tools/Cargo.lock
```
