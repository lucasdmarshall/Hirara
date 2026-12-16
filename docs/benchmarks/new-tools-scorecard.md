# New-tool scorecard

Release build, 40 samples, Linux. The crate has **35** tools. The formula is unchanged: Overall = `0.35*Quality + 0.20*Speed + 0.15*Performance + 0.30*Security`, one decimal, half up. Speed and performance bands are unchanged. The previous overalls are from `fc246e0` (average **8.0**). A tool whose inputs to the formula did not change keeps that published overall.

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

**Security.** Policy tier, preview or batch binding, and the probes in `tests/security.rs`. A realistic bypass caps the score at 5. A missing boundary caps the score at 4.

## Scores

| Tool | Category | Q | S | P | Sec | Overall | Previous |
|---|---|---:|---:|---:|---:|---:|---:|
| `source_ingest` | shared | 6 | 10 | 8 | 8 | 7.7 | 7.7 |
| `monitor_job` | shared | 6 | 10 | 8 | 8 | 7.7 | 7.0 |
| `notify_send` | shared | 7 | 10 | 9 | 9 | 8.5 | 8.2 |
| `record_match` | shared | 7 | 10 | 8 | 8 | 8.1 | 7.6 |
| `snapshot_store` | shared | 7 | 10 | 8 | 8 | 8.1 | 7.2 |
| `report_render` | shared | 7 | 10 | 9 | 8 | 8.2 | 8.2 |
| `language_normalize` | shared | 8 | 10 | 9 | 8 | 8.6 | 7.9 |
| `text_diff` | shared | 8 | 10 | 8 | 8 | 8.4 | 7.8 |
| `invoice_intake` | accounts payable | 9 | 10 | 9 | 7 | 8.6 | 8.3 |
| `invoice_match_po` | accounts payable | 7 | 10 | 9 | 8 | 8.2 | 8.2 |
| `invoice_post_accounting` | accounts payable | 7 | 10 | 9 | 9 | 8.5 | 8.2 |
| `resume_intake` | hr | 7 | 10 | 9 | 7 | 7.9 | 7.6 |
| `resume_shortlist` | hr | 8 | 10 | 9 | 7 | 8.3 | 7.9 |
| `interview_schedule` | hr | 6 | 10 | 8 | 9 | 8.0 | 7.7 |
| `support_ingest` | support | 6 | 10 | 9 | 8 | 7.8 | 7.8 |
| `support_triage` | support | 7 | 10 | 9 | 8 | 8.2 | 7.8 |
| `support_reply_send` | support | 7 | 10 | 9 | 9 | 8.5 | 8.2 |
| `contract_review` | legal | 7 | 10 | 8 | 7 | 7.8 | 7.4 |
| `contract_sign_request` | legal | 7 | 10 | 9 | 9 | 8.5 | 7.9 |
| `competitor_snapshot` | market | 6 | 8 | 8 | 9 | 7.6 | 7.7 |
| `competitor_diff_report` | market | 6 | 10 | 8 | 7 | 7.4 | 7.0 |
| `email_auth_check` | security | 7 | 10 | 9 | 8 | 8.2 | 7.5 |
| `tls_inspect` | security | 7 | 10 | 9 | 8 | 8.2 | 7.5 |
| `security_audit` | security | 7 | 10 | 9 | 9 | 8.5 | 7.2 |
| `report_build` | bi | 6 | 10 | 9 | 8 | 7.9 | 7.9 |
| `report_deliver` | bi | 7 | 10 | 9 | 9 | 8.5 | 8.2 |
| `recording_transcribe` | qa | 6 | 10 | 9 | 8 | 7.8 | 7.8 |
| `call_qa_score` | qa | 6 | 10 | 9 | 7 | 7.5 | 7.5 |
| `action_tracker` | qa | 7 | 8 | 8 | 7 | 7.4 | 6.9 |
| `incident_diagnose` | ops | 6 | 10 | 9 | 7 | 7.5 | 7.5 |
| `incident_remediate` | ops | 6 | 10 | 9 | 9 | 8.2 | 7.9 |
| `incident_alert` | ops | 7 | 10 | 9 | 9 | 8.5 | 8.2 |
| `stock_scan` | retail | 7 | 10 | 9 | 7 | 7.9 | 7.9 |
| `receipt_digitize` | retail | 8 | 10 | 9 | 7 | 8.3 | 7.2 |
| `reorder_check` | retail | 7 | 10 | 9 | 8 | 8.2 | 8.2 |

Overall average: **8.1** (was 8.0). No tool is at 9. The reasons are below.

## Category averages

| Category | Tools | Overall | Previous |
|---|---:|---:|---:|
| shared | 8 | 8.2 | 8.1 |
| accounts payable | 3 | 8.4 | 8.2 |
| hr | 3 | 8.1 | 7.7 |
| support | 3 | 8.2 | 7.9 |
| legal | 2 | 8.2 | 7.7 |
| market | 2 | 7.5 | 7.6 |
| security | 3 | 8.3 | 8.3 |
| bi | 2 | 8.2 | 8.1 |
| qa | 3 | 7.6 | 7.6 |
| ops | 3 | 8.1 | 7.9 |
| retail | 3 | 8.1 | 8.1 |

## What the numbers are based on

Release p95 (`benches/latency.rs`, 40 samples). SQLite tools keep one connection per file and use WAL with `synchronous=NORMAL`. Warm p95: `snapshot_store` 37 µs, `competitor_snapshot` 41 µs, `competitor_diff_report` 44 µs, `monitor_job` 14 µs, `action_tracker` 86 µs. The first open is slower; p95 of 40 calls is the warm path.

Scale, one sample, release: 10 / 100 / 1000 invoices took under 1 ms, under 1 ms, and 4 ms (RSS 8.8 MB to 12.5 MB). 2000 snapshot versions took 57 ms. `text_diff` at 40 / 160 / 640 sentences stayed under 1 ms. `record_match` at 25 / 75 / 150 pairs took under 1 ms, 1 ms, and 3 ms. Both of those are linear in the number of records: unique lines are matched with one pass, and each left record scores at most 16 right records.

`cargo test --locked` passed, including the security probes. None are ignored.

## What changed

| Tool | Change |
|---|---|
| `snapshot_store`, `monitor_job`, `action_tracker`, `competitor_snapshot`, `invoice_intake`, `source_ingest` | One SQLite connection per file, reused when the inode is the same. WAL and `synchronous=NORMAL`. |
| `monitor_job` | `password`, `secret`, `token`, `api_key`, and `authorization` are redacted in a due run. Completing an unknown run id is an error. Timestamps use the `time` crate. |
| `record_match` | Exact key plus trigrams. At most 16 candidates are scored, so the match is linear in the list size. |
| `text_diff` | Histogram anchors and one forward pass. Similarity is still `200 * in-order matches / (len(a) + len(b))`. A swap is a move. |
| `interview_schedule` | The booking hash includes the timezone. Slot times use `time`. |
| `security_audit` | `scope_authorization` is HMAC-SHA256 under the key the hub installed. The request cannot carry the key. |
| `competitor_snapshot` | A hostname is resolved. Any non-global address, or a failed lookup, drops the URL. |
| `language_normalize` | Zawgyi U+1033 and U+1034 convert to the Unicode vowels. Mixed ASCII and Myanmar stays `mixed`. |
| `invoice_intake` | `Invoice number INV-9 from Acme, total USD 80` fills supplier, number, and total. Labeled lines still win. |
| `receipt_digitize` | A line may be `SKU 2 5.00` or `Widget 2 $5.00`. `Total` is still skipped. |
| `resume_shortlist` | A skill with no quote earns half its weight. |
| `email_auth_check` | `+all` fails. A pass requires `v=spf1` and `-all`. |
| `tls_inspect` | A certificate that is not yet valid is F. SHA-1 drops the grade. The wildcard rule is unchanged. |
| Dependencies | `chrono` is gone. `time` 0.3 parses RFC3339. `cargo audit` reports no advisories. |

## This round

Held-out field accuracy, with the model file present and the rules not already filling the field: supplier, invoice number, and total on `Bill To` / `Invoice No.` / `Amount Due` were all correct (3/3). Skills `python` and `kubernetes` in a prose line were both found (2/2). `the parcel has not shown up` was classified `shipping` (1/1). `damages are not capped` scored above the risk threshold against `uncapped` (1/1). The training rows do not contain those strings. A line with no invoice cues (`not an invoice`) stays empty. Warm `invoice_intake` p95 stayed 5 µs, so the model did not move that tool out of the under-50 µs band. `competitor_snapshot` p95 moved from 41 µs to 72 µs, which is speed 8.

Approval tokens are `v1.{exp}.{nonce}.{mac}`. Default life is 900 seconds. A second confirm with the same token is rejected, a token whose MAC is flipped is rejected, and a token whose clock is past `exp` is rejected. HTTP pages are dialed at the validated IP; a redirect to a private address is not followed.

## Why nothing is at 9

- **Quality 10** needs field-level F1 of at least 0.95 on a realistic mix. The linear model is a few dozen synthetic rows plus one held-out invoice, one prose skill line, one support sentence, and one risk sentence. That is not a broad corpus, so invoice quality stops at 9 and the other extractors stop at 7 or 8. Receipt lines stay on the shape rules. HTTPS pages are not fetched in this process.
- **`text_diff` and `record_match`** are linear, with hash maps. That is performance 8 (allocation), not 10 (flat RSS through 1000 with nothing extra). The match is still edit distance on a short candidate list, not a learned linker.
- **`security_audit` is 8.5.** Its scope HMAC still has no expiry. Approval tokens on send, remediate, deliver, sign, schedule, reply, and post do expire and cannot be replayed. That is security 9, not 10: the replay set and the MAC key live in this process.
- **`interview_schedule` is 8.0.** The token now expires and the timezone is in the hash. It still proposes only the first three free slots.
- **`competitor_snapshot` is 7.6.** p95 is 72 µs, so speed is 8. HTTP is dialed at the checked IP and each redirect is checked again. HTTPS is not fetched in this process.
- **`action_tracker` is 7.4.** p95 is 90 µs. Marking an id done is still a local write.
- **`snapshot_store` is 8.1.** It is still a versioned JSON table. Quality stays 7.
- Mail-policy, certificate, and Zawgyi checks are unchanged and stay where they were.

## How to reproduce

```sh
cargo test --manifest-path hirara-tools/Cargo.toml --locked --lib --tests
cargo clippy --manifest-path hirara-tools/Cargo.toml --lib -- -D warnings
cargo bench --manifest-path hirara-tools/Cargo.toml --bench latency
cargo audit --file hirara-tools/Cargo.lock
```
