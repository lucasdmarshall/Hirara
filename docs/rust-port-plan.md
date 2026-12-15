# Rust port plan

Hirara already runs the policy gate, the Obscura browser, the connector service,
and several tools in Rust. This note is the inventory of everything else, what
a Rust port would actually buy, and what phase 1 changed.

A port is worth doing when the tool spends time in Python rather than in a C
library, a model, or the network. A Rust wrapper around that library does not
make the tool faster, and a different library usually changes the output.

The optional-native rule stays: `pip install hirara` without the native extra
keeps working. Docker images already install the wheel. Missing native support
for tools that have no Python body still returns the install error. Nothing in
this pass touches the policy gate, the SSRF guard, URL provenance, DLP, or the
audit log.

## Already Rust

| Tool | Where | Notes |
|---|---|---|
| Policy classify / taint / approval / DLP / audit | `hirara-policy` | Not a tool. Stays the gate in front of every call. |
| `browser_open`, `browser_click`, `browser_type`, `browser_screenshot` | `hirarabrowser` (Obscura) | Headless browser. Page network goes through the pinned egress. |
| `connector_search`, `connector_details`, `connector_connect`, `connector_status`, `connector_tools`, `connector_call`, `connector_disconnect` | `hirara-connectors` | MCP connector service. |
| `file_copy`, `file_move`, `file_rename`, `file_delete` | `hirara-native` | Capability-relative. No Python body. |
| `json_query` | `hirara-native` | JMESPath and JSON Pointer. No Python body. |
| `symbolic_math` | `hirara-native` | Bounded CAS. No Python body. |
| `document_index`, `document_search`, `document_remove` | `hirara-native` (Gyrfalcon) | Retrieval. No Python body. |
| `arxiv_search`, `pubmed_search` | `hirara-native` plus Python HTTP | Query build/parse is Rust. Fetch stays on the shared SSRF client. |
| `stackexchange_search`, `books_search`, `weather` | `hirara-native` plus Python HTTP | Same split as research search. |
| `database_query`, `database_schema` for PostgreSQL and MySQL | `hirara-native` | Named DSNs only. SQLite is still Python. |

## Phase 1, this run

`decode`, `hash`, `jwt_inspect`, and `jwt_decode` are implemented in
`hirara-native` (`codec` module, `run` and `codec_call`). Envelopes match the
Python functions, including base64 padding, HTML5 unescape, unicode-escape,
and HMAC. `hirarautil/tests/test_codec_parity.py` compares them. The Python
functions stay in tree.

Measured with `scripts/bench_codec.py` (release build, median, one core).
`rust_over_python` above 1 is a Rust win. Full rows are in
[codec-phase1.json](benchmarks/codec-phase1.json).

| Case | Python | Rust `codec_call` | Rust / Python |
|---|---:|---:|---:|
| `hash` sha256, 32 B | 0.003 ms | 0.005 ms | 0.68× |
| `hash` sha256, 1 KB | 0.004 ms | 0.007 ms | 0.61× |
| `hash` sha256, 100 KB | 0.072 ms | 0.089 ms | 0.81× |
| `hash` sha256, 1 MB | 0.70 ms | 1.53 ms | 0.46× |
| `decode` base64, 32 B | 0.003 ms | 0.004 ms | 0.73× |
| `decode` base64, 1 KB | 0.007 ms | 0.011 ms | 0.58× |
| `decode` base64, 100 KB | 0.34 ms | 0.62 ms | 0.55× |
| `decode` base64, 1 MB | 3.34 ms | 6.61 ms | 0.51× |
| `decode` HTML entities, 360 KB | 29.8 ms | 11.9 ms | **2.5×** |
| `decode` unicode-escape, 400 KB | 0.36 ms | 1.29 ms | 0.28× |
| `jwt_inspect` | 0.007 ms | 0.007 ms | 1.03× |

`hashlib` is OpenSSL, base64 is `binascii`, and `unicode-escape` is a C codec.
A direct SHA-256 of 1 MB in Rust (no envelope) was 0.64 ms against hashlib's
0.68 ms, so the digest itself is not the loss. Building the result envelope
makes the tool slower. HTML unescape is a Python regex, and that one is faster
in Rust.

The tool therefore calls Rust only for `decode` with `format=html`. `hash`,
the other decode formats, and both JWT tools stay on Python so the Docker
image, which always installs the wheel, does not get slower. `codec_call` is
the switch: point those methods at it when a borrowed buffer beats the C
codec. JWT JSON-parser wording differs from CPython if you call `run` directly;
the live tool still uses the Python JWT code, so callers see the same errors.

## Inventory

| Tool | Package | Language now | Rust port | Expected gain | Recommendation |
|---|---|---|---|---|---|
| `web_search` | `hirara-web` | Python HTTP to SearXNG | No | None. Bound by SearXNG. | Leave. |
| `web_fetch` | `hirara-web` | Python + trafilatura | Guard only, later | Fetch is network. Extract time is trafilatura. | Do not replace trafilatura. A Rust readability port would change the markdown. Port the SSRF guard only as a line-for-line move with `test_ssrf.py`. |
| `dns_lookup` | `hiraranet` | Python | Low value | Resolver and RTT. | Leave. `hickory-dns` does not make a lookup faster. |
| `port_scan` | `hiraranet` | Python | Low value | TCP handshake. | Leave. |
| `service_enum` | `hiraranet` | Python | Low value | Banner read. | Leave. |
| `browser_*` | `hirarabrowser` | Rust | Done | | |
| `http_request` | `hirarahttp` | Python httpx + SSRF | Low value | RTT and body size. | Keep the shared guard. A second HTTP stack would fork the pin/redirect rules. |
| `http_history` | `hirarahttp` | Python | No | Memory list. | Leave. |
| `inspect_headers` | `hirarahttp` | Python | Low value | Tiny strings. | Phase 3 if the HTTP package is moving anyway. |
| `inspect_cookies` | `hirarahttp` | Python | Low value | Tiny strings. | Same. |
| `inspect_response` | `hirarahttp` | Python | Low value | One body. | Same. |
| `directory_enum` | `hirarahttp` | Python | No | Many HTTP probes. | Leave. |
| `request_replay` | `hirarahttp` | Python | No | A stored HTTP call. | Leave. |
| `parameter_test` | `hirarahttp` | Python | No | Many HTTP calls. | Leave. |
| `response_compare` | `hirarahttp` | Python | Modest | Diff of large bodies. | Phase 3. Easy to get wrong on header order. |
| `link_check` | `hirarahttp` | Python | No | Crawl plus HTTP. | Leave the guard where it is. |
| `site_map` | `hirarahttp` | Python | No | Crawl. | Leave. |
| `web_watch` | `hirarahttp` | Python | No | Fetch plus a diff. | Leave. |
| `secret_list` | `hirarahttp` | Python | No | Config read. | Leave. Must not start returning secret values. |
| `execute_code` | `hiraracode` | Python Docker SDK | No | Container start. | Leave. The SDK is not the cost. |
| `job_start`, `job_status`, `job_stop` | `hiraracode` | Python Docker SDK | No | Docker. | Leave. |
| `file_read` | `hirarafs` | Python | Modest | Disk. Path checks matter more than speed. | Phase 2, same `cap-std` rules as `file_copy`. |
| `file_write` | `hirarafs` | Python | Modest | Disk. | Phase 2. Do not weaken the root gate. |
| `file_edit` | `hirarafs` | Python | Low | One file. | Phase 2 with the read/write move. |
| `file_search` | `hirarafs` | Python `re` | High on big trees | Walking and matching. | Phase 2. Rust `regex` drops lookahead and backreferences. Reject those patterns with a clear error, or keep Python `re`. |
| `file_list` | `hirarafs` | Python | Modest | `scandir`. | Phase 2. |
| `archive_list`, `archive_extract` | `hirarafs` | Python zip/tar | Modest | Decompression is zlib. Checks are the point. | Phase 2. Keep zip-slip, link, and size caps. |
| `file_copy`, `file_move`, `file_rename`, `file_delete` | `hirarafs` + native | Rust | Done | | |
| `document_*` | `hirarafs` + native | Rust | Done | | |
| `decode` | `hirarautil` | Python, HTML in Rust when the wheel is installed | Done, gated | HTML 2.5×. Other formats slower than C. | See phase 1. |
| `hash` | `hirarautil` | Python hashlib | Implemented, not switched | Slower than OpenSSL once enveloped. | Leave on Python. |
| `jwt_inspect`, `jwt_decode` | `hirarautil` | Python | Implemented, not switched | Same speed as Python. | Leave on Python until the call is free. |
| `json_query`, `symbolic_math` | `hirarautil` + native | Rust | Done | | |
| `time_now`, `date_calc` | `hirarautil` | Python zoneinfo | Low | Calendar, not CPU. | Phase 2 only with the existing DST cases. `chrono-tz` must match zoneinfo. Easy to get a fold wrong. |
| `schema_validate` | `hirarautil` | Python jsonschema | High | The validator is pure Python. | Phase 2. `jsonschema` crate will not emit the same error strings. Paths, `valid`, and draft name must match; message text will not. |
| `database_query`, `database_schema` (SQLite) | `hiraradb` | Python sqlite3 | Modest | SQLite is C. | Phase 3 via `rusqlite`. Keep the statement allowlist. Do not treat the parser as authorization. |
| `database_*` (PostgreSQL, MySQL) | `hiraradb` + native | Rust | Done | | |
| `application_logs` | `hiraraops` | Python | High on large files | Scanning. | Phase 2. Same `re` caveat as `file_search`. |
| `process_list` | `hiraraops` | Python `/proc` | Low | A few files. | Phase 3. |
| `environment_read` | `hiraraops` | Python | Low | `environ`. | Phase 3. Redaction must stay. |
| `pdf_read`, `pdf_info` | `hirarapdf` | Python pypdf | Low | pypdf is the parser. | Leave. `lopdf` would drop form and outline behavior. |
| `pdf_create` | `hirarapdf` | Python reportlab | No | Layout engine. | Leave. A Rust layout crate changes the PDF. |
| `html_to_pdf` | `hirarapdf` | Python xhtml2pdf | No | Layout engine. | Leave. |
| `ocr_read`, `form_extract` | `hiraraocr` | Python + Paddle/Tesseract/TrOCR | No | The model. | Leave. A Rust wrapper does not move the time. |
| `office_read` | `hirarareader` | Python docx/pptx/openpyxl | Modest | XML parse. | Phase 4 with `quick-xml` only if the markdown matches. |
| `email_read` | `hirarareader` | Python + extract_msg | Modest | MIME parse. | Phase 4. `.msg` is OLE; a Rust reader can drop fields. |
| `transcribe` | `hirarastt` | Python faster-whisper | No as a wrapper | The model. | Leave. `whisper.cpp` can be faster on CPU and can also change timestamps and VAD. That is a product change, not a port. |
| `audio_*` | `hiraraaudio` | Python + FFmpeg + NumPy | DSP only, later | Decode is FFmpeg. | Do not wrap FFmpeg in Rust. A DSP port can be faster and can change speech/music labels. Phase 5, with the existing audio fixtures. |
| `data_profile` | `hiraradata` | Python csv + NumPy | High on wide CSV | The scan. | Phase 3. Quantiles and outlier rules have to match NumPy. |
| `chart_render` | `hiraradata` | Python matplotlib | No | Matplotlib. | Leave. Another plotter changes the PNG. |
| `diagram_render` | `hiraradata` | Python + Graphviz | No | The `dot` binary. | Leave. |
| `video_profile` | `hiraramedia` | Python + FFmpeg | No | FFmpeg. | Leave. |
| `image_compare` | `hiraramedia` | Python Pillow/NumPy | Modest | Pixel loop. | Phase 4. Box coordinates must match. |
| `barcode_read` | `hiraramedia` | Python zbar | No | libzbar. | Leave. |
| `qr_generate` | `hiraramedia` | Python segno | Low | A small matrix. | Leave unless segno shows up in a profile. |
| `memory`, `ask_human`, `schedule`, `wait_until` | `hiraraagent` | Python | Low | Waiting and a store. | Leave. |
| Hub gateway | `hirara-hub` | Python | Low | Forwarding. | Leave. The gate is already Rust. |

## Remaining phases

1. **Phase 2 — CPU that is still Python, with parity tests.** `schema_validate`
   (accept that message text changes; lock paths, draft, and `valid`).
   `file_search` / `file_list` / archives under the same root rules as
   `file_copy`, with an explicit error for Python-only regex features.
   `application_logs` the same way. `time_now` / `date_calc` only if the DST
   tests stay green.
2. **Phase 3 — data and SQLite.** `data_profile` against the NumPy numbers.
   SQLite `database_query` / `database_schema` on `rusqlite` with the current
   allowlist. `response_compare` and the inspect tools if a profile says so.
3. **Phase 4 — parsers, not engines.** Office and email if the markdown
   matches. `image_compare` if the boxes match. The SSRF guard moved into Rust
   only with the existing resolve-then-pin and redirect tests, and only so
   there is one implementation. Do not rewrite `web_fetch` extraction.
4. **Do not port for speed.** Whisper, OCR, trafilatura, FFmpeg, Docker,
   matplotlib, Graphviz, reportlab, xhtml2pdf, pypdf, zbar, eSpeak. The time
   is in the model, the binary, or the layout engine. Replacing it changes
   the output.

## How to re-measure

```sh
python scripts/bench_codec.py
cargo test --manifest-path hirara-native/Cargo.toml --locked
python scripts/test_all.py
```
