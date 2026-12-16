# Rust port plan

Hirara already runs the policy gate, the Obscura browser, the connector service,
and several tools in Rust. This note is the inventory of everything else, what
a Rust port would actually buy, and what phase 1 changed.

Rust is the implementation. Python is the wheel-less fallback and the SDK.
A tool stays in Python only when no maintained crate can do the job without
changing the result in a way the tests cannot accept. Those cases are listed
at the end.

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

## Phase 2 and 3, measured

Switched on only where the whole call, envelope included, was clearly faster.
Numbers are in [phase2.json](benchmarks/phase2.json). Python path resolution
and root checks still run first for files and logs; Rust does the walk or the
scan. `schema_validate` uses Rust only when the document is valid. An invalid
document, a schema with `$ref` / `unevaluated*` / `dynamicRef`, or a regex with
lookahead, lookbehind, or backreferences stays on Python, so those error
strings and match positions do not change.

| Case | Python | Rust | Ratio |
|---|---:|---:|---:|
| `file_search`, 400 files | 6.92 ms | 0.88 ms | **7.9×** |
| `file_list` recursive, same tree | 13.40 ms | 1.61 ms | **8.3×** |
| `schema_validate`, 4000 objects, valid | 96.0 ms | 5.41 ms | **17.7×** |
| `application_logs`, ~2 MB window, pattern | 103 ms | 45.3 ms | **2.3×** |
| `file_read`, 1 MB | 0.27 ms | — | left on Python |
| `time_now` | 0.02 ms | — | left on Python |
| `date_calc` | 0.02 ms | — | left on Python |
| SQLite `SELECT`, 20k rows | 0.96 ms | — | left on Python |
| `archive_list`, 2000 zip entries | 12.5 ms | — | left on Python |

`file_read`, `file_write`, and `file_edit` are one file and a couple of
syscalls. 0.27 ms for a 1 MB read is already the disk. A second implementation
of the root gate is not worth that.

`time_now` and `date_calc` are 0.02 ms. They stay on `zoneinfo`. The DST tests
were not reimplemented in Rust, because there is no speed to gain.

SQLite through the stdlib is already the C library. 20k rows came back in
0.96 ms, and `rusqlite` would still have to build the same JSON rows. The
statement allowlist stays in Python.

Those phase 2 timings predate the phase 5 ports. Archives, SQLite, file
write and edit, the calendar, QR and barcodes, and CSV/JSON profiling now
run in Rust. The phase 5 section has the current numbers and the differences.

Lookaround, backreferences, and `[seq]` globs now run in Rust. See the
crate table below. The phase 2 paragraph above is the measurement from before
that switch.

## Rust-first choices

| Tool | Crate | Why |
|---|---|---|
| `file_search`, `file_list`, `application_logs` patterns with lookaround or backreferences | `fancy-regex` 0.14 | The `regex` crate refuses those patterns. `fancy-regex` runs them in Rust. A 200-file lookahead search was 23.5 ms versus 35.0 ms in Python. |
| Character-class globs | in-tree `fnmatch` | `*`, `?`, and `[seq]` / `[!seq]` stay off Python's `fnmatch`. |
| `schema_validate`, including `$ref` | `jsonschema` 0.33 | Local `$ref` is validated in Rust. An invalid document still uses Python so the error text stays the reference wording. `unevaluatedProperties` and `unevaluatedItems` stay on Python; the two crates disagree there. |
| SSRF `check_ip` | std `IpAddr` | Same accept/reject as CPython's `ipaddress`, including v4-mapped, 6to4, and Teredo. DNS and the pinned HTTP connection stay in Python: the tests inject a resolver, and httpx already connects to the vetted IP with the original Host and SNI. A second reqwest client would duplicate that. |
| `file_read` | std `fs` | The root gate stays in Python. Rust reads and decodes. A ~600 KB file was 3.7 ms through the JSON envelope, slower than a direct Python read (0.27 ms for 1 MB). It is the default anyway. |
| `decode`, `hash`, `jwt_inspect`, `jwt_decode` | existing codec (`sha2`, `hmac`, `base64`) | Default whenever the wheel is installed. Phase 1 measured hash and base64 slower than OpenSSL and `binascii` once the envelope is built. That cost is accepted so there is one implementation. |

Python remains the body, with the reason, for:

| Tool | Why there is no acceptable Rust body |
|---|---|
| `web_fetch` extraction, `web_search` | trafilatura decides the markdown. No crate reproduces it. The SSRF decision is Rust; the bytes still move through httpx. |
| `pdf_read`, `pdf_info` | pypdf's form fields and outline. `lopdf` drops both. |
| `pdf_create`, `html_to_pdf` | reportlab and xhtml2pdf are the layout. A Rust layout crate changes the PDF. |
| `ocr_read`, `form_extract` | PaddleOCR and Tesseract are the model and the binary. |
| `transcribe` | faster-whisper. `whisper.cpp` changes timestamps and VAD. |
| `audio_*`, `video_profile` | The work is FFmpeg plus NumPy. Wrapping the binary does not change the tool. |
| `chart_render` | matplotlib draws the PNG. `plotters` would not match the pixels. |
| `diagram_render` | Graphviz `dot`. |
| `barcode_read` | libzbar. |
| `data_profile` xlsx and parquet loaders | openpyxl and pyarrow still read those files. Column stats for CSV, JSON and JSONL are Rust. |
| `execute_code`, `job_*` | The Docker sandbox. `bollard` exists; swapping it without the sandbox tests in this environment would risk the isolation. |
| `image_compare` | The box algorithm is NumPy. An `image` port that does not match the boxes would fail the media tests. Not switched. |
| Office and email | python-docx, python-pptx, openpyxl, and extract_msg own the markdown. `calamine` reads cells, not this markdown. |
| Hub, `memory`, `ask_human`, `schedule`, `wait_until` | Orchestration and a store. Not a hot loop. |

## New scenario tools

Shared tools (`source_ingest`, `monitor_job`, `notify_send`, `record_match`, `snapshot_store`, `report_render`, `language_normalize`, `text_diff`) are Rust. Python is called only for an existing reader or renderer. The list, the tier, and the reason for each call-out are in [new-tools.md](new-tools.md).

## Phase 5

These are the default when the wheel is installed. Python remains the fallback when it is not. Numbers are in [phase5.json](benchmarks/phase5.json).

| Tool | Crate | Difference from the Python body |
|---|---|---|
| `archive_list`, `archive_extract` | `zip` 2.2, `tar` 0.4, `flate2`, `bzip2`, `xz2`, `rustix` | Same slip, symlink, hardlink, and size checks. Directory creation uses `O_NOFOLLOW`. A 2000-entry zip list was 7.4 ms versus 12.3 ms. |
| SQLite `database_query`, `database_schema` | `rusqlite` 0.32, bundled | The statement allowlist and `query_only` are unchanged. A 100-row select was 0.67 ms either way; both call SQLite. |
| `file_write` | std `fs` | Root checks stay in Python. The write is truncate or append, as before. |
| `file_edit` | std `fs` plus a temp file and `rename` | Atomic replace, and the previous mode is kept. |
| `time_now`, `date_calc` | `chrono` and `chrono-tz` 0.10 | A missing local time is pushed forward the way `zoneinfo` does. An ambiguous time keeps the first occurrence (`fold=0`). |
| `qr_generate` | `qrcode` 0.14 | The module layout can differ from segno. Decoding the PNG returns the same payload. |
| `barcode_read`, linear generate | `rxing` 0.7 | Decode retries greyscale and a 2× upscale. A Code 128 round trip is covered. Type names are `QRCODE` and `CODE128`. |
| `data_profile` for CSV, TSV, JSON, JSONL | in-tree scan | Below 20,000 numeric values the quantile uses every value and linear interpolation, so it matches NumPy on small columns. Above that, the reservoir is not CPython's `random.Random`. Compare those quantiles with a relative tolerance of 0.05. xlsx and parquet still load in Python. |

## How to re-measure

```sh
python scripts/bench_phase2.py
python scripts/bench_codec.py
cargo test --manifest-path hirara-native/Cargo.toml --locked
python scripts/test_all.py
```
