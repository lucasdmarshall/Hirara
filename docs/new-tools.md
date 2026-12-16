# New tools

The logic lives in the `hirara-tools` crate. The `hiraratools` package is the HTTP and MCP front, and the hub forwards each name to that service. A missing native module returns an error instead of a Python reimplementation.

Read-only composites are `ingest` when they read caller content, and `read` when they only transform text already in the arguments. Local SQLite history is `write` (the same class as `file_write`). Sending, posting, or a scan that must be approved is `irreversible` or `egress`.

## Shared

| Tool | Tier | Inputs | Outputs | Python call-out |
|---|---|---|---|---|
| `source_ingest` | ingest | path, roots, since, dedupe_db, texts | deduped items with route, sha256, text | `pdf_read`, `ocr_read`, `office_read`, `email_read` when `needs_reader` is set. Those readers are the existing parsers; this tool only routes and dedupes. Plain text and mbox splitting stay in Rust. `roots` is required; a path is read only after it resolves inside one of those directories. |
| `monitor_job` | write | name, tool, args, cron or interval_secs, db | next run, due runs, history | None. The caller executes the named tool and posts the result back. |
| `notify_send` | irreversible | channel, to, subject, body, connector, then confirm and preview_token | preview, then a `connector_call` payload | None. Delivery is the existing `connector_call`. The preview token is an HMAC of the payload, expires (default 900 seconds, `approval_ttl_secs` from 60 to 86400), and can be used once. The same wrapper covers remediate, deliver, sign, schedule, reply, and post. |
| `record_match` | read | left, right, fields, tolerances, threshold | matches, mismatches, unmatched, confidence | None. |
| `snapshot_store` | write | db, name, payload, or op history/diff | version, history, key diff | None. |
| `report_render` | read | title, brand, sections, format | HTML, plus callouts | `chart_render` and `html_to_pdf` when a section has a chart or format is pdf. Layout stays in Rust. |
| `language_normalize` | read | text | language, script, Unicode text | None. Zawgyi detection is the e-vowel sign before a consonant. |
| `text_diff` | read | a, b, granularity, ignore | changes and similarity | None. `file:` prefixes are read directly. |

Approvals already bind to `sha256` of the canonical `{tool, args}`. `batch_digest` in `hirara-policy` hashes the ordered list of those digests for a batch.

## Accounts payable

| Tool | Tier | Inputs | Outputs | Python call-out |
|---|---|---|---|---|
| `invoice_intake` | write | invoices (text already extracted), dedupe_db | fields, line items, confidence, duplicate_of | The text comes from `source_ingest`, which calls `pdf_read`, `ocr_read` or `office_read`. This tool does not parse PDF or images. Empty fields are filled by the local linear model when `models/extract.json` is present. Labeled rules win when they already extracted a value. |
| `invoice_match_po` | read | invoices, purchase_orders, total_tolerance | matched, mismatch, no_po, risk flags, ledger coding | None. |
| `invoice_post_accounting` | irreversible | matches, dry_run, preview_token | draft entries, then a connector post | Posting is `connector_call`. The draft itself is Rust. |

## Support

| Tool | Tier | Inputs | Outputs | Python call-out |
|---|---|---|---|---|
| `support_ingest` | ingest | messages with body, subject, attachments | language, script, normalized body, thread_id | None. Mailbox files arrive through `source_ingest` and `email_read`. |
| `support_triage` | read | messages, categories, knowledge_base, escalation_terms | category, priority, citations, draft, action, confidence | None. Drafts are the template plus the best passage. There is no model. |
| `support_reply_send` | irreversible | drafts, confirm, preview_token | preview, then a connector send | Delivery is `connector_call`. |

## Security

| Tool | Tier | Inputs | Outputs | Python call-out |
|---|---|---|---|---|
| `email_auth_check` | egress | domain, records or live, dkim selectors | pass/warn/fail and a fix per check | None. Live TXT lookup uses `hickory-resolver`. Tests pass the records in. |
| `tls_inspect` | egress | pem, host, now | subject, issuer, SANs, days to expiry, grade | None. Parsing uses `x509-parser`. A live handshake is not required for the grade. |
| `security_audit` | egress, raised to irreversible | client, records, optional pem, scope_authorization | findings, score, HTML memo | `html_to_pdf` for the branded PDF. `scope_authorization` must be the HMAC-SHA256 of `client`, `domain`, `domains` and `hosts` under the key the hub installed (`HIRARA_SCOPE_KEY` or `install_scope_key`). The request cannot carry the key. The hub still requires approval because the tool is irreversible. |

## Meeting and call QA

| Tool | Tier | Inputs | Outputs | Python call-out |
|---|---|---|---|---|
| `recording_transcribe` | ingest | files with an optional transcript, language, duration, improve_audio | segments, quality notes, needs_reader | `transcribe` when no transcript is supplied. `audio_fix` is named in the notes when improve_audio is set. This tool does not run Whisper. |
| `call_qa_score` | read | transcripts, rubric, compliance phrases, action rules | per-call scores with quotes and timestamps, action items, summary | `chart_render` and `html_to_pdf` for the team pack. Scoring is phrase matching. |
| `action_tracker` | write | db, items, now, done_id | open, done, overdue | None. Reminders are a `monitor_job` the caller can create from the overdue list. |

## HR

| Tool | Tier | Inputs | Outputs | Python call-out |
|---|---|---|---|---|
| `resume_intake` | ingest | resumes with extracted text | anonymized profile, sealed name/photo/age/gender, evidence with page refs | `pdf_read` or `office_read` when the text is missing. Ranking never sees the sealed fields. Those values are also stripped from evidence quotes. |
| `resume_shortlist` | read | profiles, rubric must-haves and weights | ranked, borderline, review, fairness note | None. A parse failure is review, never a rejection. |
| `interview_schedule` | irreversible | shortlist, panel, duration, window, timezone, busy | proposed slots and draft invites, then bookings | Draft invites go through `notify_send`. Booking is `connector_call`. Reminders are a `monitor_job`. The batch hash covers the slot and the timezone. |

## Legal

| Tool | Tier | Inputs | Outputs | Python call-out |
|---|---|---|---|---|
| `contract_review` | ingest | two versions, clause types, playbook, language | redline, clause table with page refs, risk flags, memo HTML | The redline is `text_diff`. The memo is `report_render`, and PDF is `html_to_pdf`. |
| `contract_sign_request` | irreversible | document, signers, connector, reminder_days | draft envelope, then sent status and a reminder job | Invites go through `notify_send`. The envelope is `connector_call`. Reminders are a `monitor_job`. The batch hash is `batch_digest`. |

## Market

| Tool | Tier | Inputs | Outputs | Python call-out |
|---|---|---|---|---|
| `competitor_snapshot` | write | competitors with page text, news, db, at | stored version, prices, features, news | An empty http page is fetched by dialing the resolved, validated IP with the original Host header. Each redirect is resolved and checked again before the next dial. A non-global address is not fetched and is not returned. `web_fetch` remains the call-out for https. Parsing the price and feature lines is Rust. Storage is `snapshot_store`. |
| `competitor_diff_report` | read | db, competitor, threshold, format | changes above the threshold, HTML, chart callout | `report_render` builds the digest. `chart_render` draws the trend when format asks for it. |

## BI

| Tool | Tier | Inputs | Outputs | Python call-out |
|---|---|---|---|---|
| `report_build` | read | template of named SELECT queries, results, compare_to, period, format | KPI deltas, anomaly notes, HTML, query log | `database_query` runs the SQL. This tool parses the statement and accepts only a read-only SELECT, including a WITH whose every part is a SELECT. `report_render` and `chart_render` draw the page. |
| `report_deliver` | irreversible | recipients, message, connector, preview token | preview, then delivery status | Each preview is `notify_send`. The send is `connector_call`. The batch hash is `batch_digest`. |

## Ops

| Tool | Tier | Inputs | Outputs | Python call-out |
|---|---|---|---|---|
| `incident_diagnose` | ingest | events, since, runbooks | timeline, ranked hypotheses, matching steps | None. Logs are passed in. `application_logs` can supply them. |
| `incident_remediate` | irreversible | incident_id, runbook_step_id, target, verify_checks, rollback_step_id | preview, then before/after, verification, rollback suggestion | None. A step that carries a `command` is refused. Only `allow: true` steps run. The preview token covers the step action. |
| `incident_alert` | irreversible | incident_id, channel, severity, message | preview, then send | `notify_send` renders and sends. The channel is `connector_call`. |

## Retail

| Tool | Tier | Inputs | Outputs | Python call-out |
|---|---|---|---|---|
| `stock_scan` | ingest | codes or images, inventory, mode, location | matched SKUs, unknown codes, draft movements | `barcode_read` when no codes are supplied. Matching uses `record_match`. Nothing is posted to the inventory database. |
| `receipt_digitize` | ingest | receipt text or images, sku_map | structured lines and draft entries | `ocr_read` when the receipt has no text. |
| `reorder_check` | read | inventory, sales_window_days, lead_times, supplier_contacts | low-stock list, suggested quantities, draft POs, chart | `report_render` and `chart_render`. The purchase order stays a draft. |

## Local extractor

`hirara-tools/models/extract.json` is a linear model (hashed character n-grams, 4096 buckets). It is loaded on the first extraction and never downloaded during a request. Invoice fields that the rules leave empty, resume skills when there is no `Skills:` line, a support category when no keyword hits, and a contract risk paraphrase use it. If the file is missing or fails to parse, those calls stay on the rules.

Rebuild the file offline with `cargo run --manifest-path hirara-tools/Cargo.toml --bin train-extract`. Point `HIRARA_EXTRACT_MODEL` at a replacement file. The training rows are synthetic and are not the held-out fixtures in `extract.rs`.
