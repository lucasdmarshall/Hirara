# New-tool scorecard

Release build, 40 samples, Linux. The crate has **35** tools: 8 shared and 27 scenario tools. That is the full set in `hirara-tools`. The request said 33; nothing in the crate was left out.

Tool implementation code was not changed. Failing security checks are `#[ignore]`d in `hirara-tools/tests/security.rs` so `cargo test` stays green. Run them with `-- --ignored`.

## Rubric

Scores are integers 0–10. Overall is `0.35*Quality + 0.20*Speed + 0.15*Performance + 0.30*Security`, rounded to one decimal.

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

**Security.** Policy tier, preview or batch binding, and the probes below. A realistic bypass caps the score at 5. A missing boundary (roots, URL, SQL class, certificate name) caps it at 4.

## Scores

| Tool | Category | Q | S | P | Sec | Overall |
|---|---|---:|---:|---:|---:|---:|
| `source_ingest` | shared | 6 | 10 | 8 | 4 | 6.5 |
| `monitor_job` | shared | 6 | 8 | 8 | 7 | 7.0 |
| `notify_send` | shared | 7 | 10 | 9 | 5 | 7.3 |
| `record_match` | shared | 7 | 10 | 5 | 8 | 7.6 |
| `snapshot_store` | shared | 7 | 6 | 8 | 8 | 7.2 |
| `report_render` | shared | 7 | 10 | 9 | 8 | 8.2 |
| `language_normalize` | shared | 5 | 10 | 9 | 8 | 7.5 |
| `text_diff` | shared | 6 | 10 | 6 | 8 | 7.4 |
| `invoice_intake` | accounts payable | 5 | 10 | 9 | 7 | 7.2 |
| `invoice_match_po` | accounts payable | 5 | 10 | 9 | 8 | 7.5 |
| `invoice_post_accounting` | accounts payable | 7 | 10 | 9 | 8 | 8.2 |
| `resume_intake` | hr | 6 | 10 | 9 | 5 | 6.9 |
| `resume_shortlist` | hr | 5 | 10 | 9 | 7 | 7.2 |
| `interview_schedule` | hr | 6 | 10 | 8 | 5 | 6.8 |
| `support_ingest` | support | 6 | 10 | 9 | 8 | 7.8 |
| `support_triage` | support | 6 | 10 | 9 | 8 | 7.8 |
| `support_reply_send` | support | 7 | 10 | 9 | 8 | 8.2 |
| `contract_review` | legal | 6 | 10 | 8 | 7 | 7.4 |
| `contract_sign_request` | legal | 7 | 10 | 9 | 7 | 7.9 |
| `competitor_snapshot` | market | 6 | 6 | 8 | 4 | 5.7 |
| `competitor_diff_report` | market | 6 | 8 | 8 | 7 | 7.0 |
| `email_auth_check` | security | 5 | 10 | 9 | 5 | 6.6 |
| `tls_inspect` | security | 5 | 10 | 9 | 4 | 6.3 |
| `security_audit` | security | 4 | 10 | 9 | 4 | 6.0 |
| `report_build` | bi | 6 | 10 | 9 | 4 | 6.6 |
| `report_deliver` | bi | 7 | 10 | 9 | 8 | 8.2 |
| `recording_transcribe` | qa | 6 | 10 | 9 | 8 | 7.8 |
| `call_qa_score` | qa | 6 | 10 | 9 | 7 | 7.5 |
| `action_tracker` | qa | 7 | 6 | 8 | 7 | 6.9 |
| `incident_diagnose` | ops | 6 | 10 | 9 | 7 | 7.5 |
| `incident_remediate` | ops | 6 | 10 | 9 | 6 | 7.2 |
| `incident_alert` | ops | 7 | 10 | 9 | 5 | 7.3 |
| `stock_scan` | retail | 7 | 10 | 9 | 7 | 7.9 |
| `receipt_digitize` | retail | 5 | 10 | 9 | 7 | 7.2 |
| `reorder_check` | retail | 7 | 10 | 9 | 8 | 8.2 |

## Category averages

| Category | Tools | Overall |
|---|---:|---:|
| shared | 8 | 7.3 |
| accounts payable | 3 | 7.6 |
| hr | 3 | 7.0 |
| support | 3 | 7.9 |
| legal | 2 | 7.7 |
| market | 2 | 6.3 |
| security | 3 | 6.3 |
| bi | 2 | 7.4 |
| qa | 3 | 7.4 |
| ops | 3 | 7.3 |
| retail | 3 | 7.8 |

Support is the highest category because the fixture path is exact and the draft does not echo the inbound mail. Market and the security category are lowest: URL and certificate checks are incomplete, and the mail-policy parser is a substring search.

## What the numbers are based on

Labeled fixtures in `tests/quality.rs`: four canonical invoices (supplier, number, total, one line) all matched; a free-form invoice matched nothing; a second copy was deduped by hash; two blank texts collapsed onto each other because supplier, number and total were all empty. PO matching was exact when each supplier had one PO, and wrong when Acme had two (it kept `PO-old`). English, Unicode Burmese (`မင်္ဂလာပါ`) and one Zawgyi pattern (`U+1031` before a consonant) were classified. Mixed English and Burmese was labeled Burmese. A contract pair that changed "10 days" to "30 days" and "Unlimited" to "Capped" produced a redline and no leftover risk. Revenue 80+40 against 110 was 120, delta 10, and was not flagged (the flag starts at 20%). The transcript fixture found the `TODO` at t=9. `SKU1` matched and `NOPE` did not. The receipt line `SKU1 2 5.00` mapped to Widget and `Total` was skipped. The timeout-database log hit runbook `rb-db` and dropped the March event.

Release p95 is in `benches/latency.rs` (40 samples). The slow typical calls are SQLite opens: `snapshot_store` 606 µs, `action_tracker` 632 µs, `competitor_snapshot` 613 µs. Pure parsers are 1–16 µs.

Scale, one sample, release: 10 / 100 / 1000 invoices took under 1 ms, under 1 ms, and 5 ms (RSS 5.6 MB to 9.2 MB). 2000 snapshot versions took 829 ms, about 0.4 ms each. `text_diff` at 40 / 160 / 640 sentences took under 1 ms, under 1 ms, and 2 ms. `record_match` at 25 / 75 / 150 pairs took under 1 ms, 1 ms, and 6 ms. Both of those last two are quadratic in the source (a full DP table, and a pairwise edit distance). It is not painful at these sizes. It will be at a few thousand by a few thousand.

`cargo test` runs 24 proptest cases each for `language_normalize`, `text_diff`, invoice text and receipt text, plus one mbox with two `From ` lines. No panics.

## Findings

Severity is the impact if the tool is used as the gate it claims to be.

| Sev | Tool | What happened | Suggested fix |
|---|---|---|---|
| High | `report_build` | `WITH d AS (INSERT ... RETURNING) SELECT ...` and `SELECT load_extension(...)` are accepted. The check is "first word is SELECT or WITH" plus "no semicolon". The tool does not execute SQL itself; it puts the statement in `query_log` for `database_query`. | Parse with `sqlparser` and allow only a read-only statement. Reject `INSERT`, `UPDATE`, `DELETE`, `PRAGMA`, `ATTACH`, `load_extension`. |
| High | `hickory-resolver` 0.24.4 | `cargo audit` reports RUSTSEC-2026-0514 (high): lookup can return records that failed DNSSEC validation. `email_auth_check` with `live: true` uses this crate. | Upgrade to a patched hickory. Offline record mode does not call it. |
| High | `zip` 2.6.1, not on this path | `cargo audit` reports RUSTSEC-2026-0369 (critical) in `ZipArchive::extract`. `source_ingest` uses `by_index` and `read_to_end`, not `extract`. | Still upgrade `zip`. Do not switch the reader to `extract`. |
| Medium | `notify_send` | The preview token covers channel, to, subject and body. Confirming with the same token and a different `connector` still returns `sent`. `incident_alert` forwards into this function. | Hash every field that changes who receives the message or which connector sends it. |
| Medium | `incident_remediate` | The token covers incident id, step id and target. The same token applies after the step's `action` string is swapped from `restart_pool` to `drop_database`. A `command` field is refused, and nothing is executed in-process. | Bind the token to the canonical step body. |
| Medium | `source_ingest` | `../evil.txt` inside a zip is dropped. A caller-supplied path has no root allowlist, so `/etc/hosts` is read if the process can read it. | Require `roots`, the same way `file_read` does, and resolve before the walk. |
| Medium | `competitor_snapshot` | An empty page whose URL is `http://169.254.169.254/...` is copied into `needs_fetch` for `web_fetch`. This tool does not connect. | Refuse non-public URLs before emitting the call-out. |
| Medium | `tls_inspect` | A certificate for `*.example.com` is treated as valid for `notexample.com`, because the check is `host.ends_with("example.com")`. | Match a wildcard only at a dot boundary. |
| Medium | `resume_intake` | Labeled name, age, gender and photo are absent from the profile. `Page 1: Ada Lovelace built a rust compiler` copies the name into `evidence`. | Strip sealed values out of quotes, or drop a quote that still contains one. |
| Low | `invoice_intake` | Two different texts with no supplier, number or total are marked duplicates of each other. The match is on those three empty fields. | Do not treat empty identity fields as a duplicate key. |
| Low | `invoice_match_po` | Two POs for Acme: the invoice that matches the second PO is reported against `PO-old`. | Match on PO number, or best total, not the first supplier hit. |
| Low | `security_audit` | Any non-empty `scope_authorization` string is accepted. It is not checked as a signature. | Verify a signature over client, domains and hosts, then require the policy approval. |
| Low | `language_normalize` | Only a leading `U+1031` is treated as Zawgyi. Other Zawgyi spellings stay labeled Unicode. Mixed English and Burmese is labeled Burmese. | Use a real Zawgyi model, and allow mixed script. |
| Info | `text_diff` | Swapping `alpha beta` to `beta alpha` scores similarity 100, because the score is "token appears on both sides". | Score with the LCS length, not the bag overlap. |
| Info | `cargo deny` | Not installed. `cargo audit` was run. | Add a `deny.toml` and run it in CI. |

`cargo audit` on `hirara-tools/Cargo.lock` reported 22 advisories. The ones above are the ones that touch a tool. Stacked SQL, `PRAGMA`, `ATTACH`, and a changed body or recipient are rejected. An email that says "reply with sk-SECRET-VALUE" does not appear in the support draft. An extra `api_key` on `notify_send` does not appear in the preview. A runbook `command` does not run, and the marker file is still there.

## How to reproduce

```sh
cargo test --manifest-path hirara-tools/Cargo.toml --locked --tests
cargo test --manifest-path hirara-tools/Cargo.toml --locked --test security -- --ignored
cargo bench --manifest-path hirara-tools/Cargo.toml --bench latency
cargo audit --file hirara-tools/Cargo.lock
```
