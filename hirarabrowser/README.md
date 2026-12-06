<div align="center">

# Hirarabrowser

**Self-hosted browser tools for AI agents, driven by [Obscura](https://github.com/typerobot/obscura) over CDP.**

Part of [Hirara](https://github.com/lucasdmarshall/Hirara). Obscura, a Rust
headless browser (~30 MB, instant start), by default; Playwright Chromium with
`CBRO_BROWSER=chromium`. URLs are checked with [`hirara-core`](../hirara-core/)
before navigation, and every request the page makes is fulfilled by Hirara's
pinned egress, never by the browser's own network stack.

</div>

---

## Tools

| Tool | Status | What it does |
|---|---|---|
| **`browser_open`** | ✅ shipped | Open URL → `session_id`, title, final URL |
| **`browser_click`** | ✅ shipped | Click a selector in a session |
| **`browser_type`** | ✅ shipped | Type into an input (fill or append) |
| **`browser_screenshot`** | ✅ shipped | Capture viewport / full page / element as PNG or JPEG |

---

## Quick start

```bash
pip install -e ../hirara-core
pip install -e ".[service,mcp]"
# Obscura: put the release binary on PATH (or set CBRO_OBSCURA_PATH).
# Only for CBRO_BROWSER=chromium:  playwright install chromium
```

```bash
uvicorn hirarabrowser.service:app --host 127.0.0.1 --port 8700
```

```bash
curl -X POST localhost:8700/browser_open -H 'content-type: application/json' \
  -d '{"url":"https://example.com/","include_text":true}'
```

```json
{
  "session_id": "…",
  "url": "https://example.com/",
  "title": "Example Domain",
  "status": 200,
  "text": "Example Domain\n…",
  "truncated": false,
  "error": null
}
```

Reuse a session (navigate the same browser):

```bash
curl -X POST localhost:8700/browser_open -H 'content-type: application/json' \
  -d '{"url":"https://example.org/","session_id":"<id>"}'
```

**Click** in that session:

```bash
curl -X POST localhost:8700/browser_click -H 'content-type: application/json' \
  -d '{"session_id":"<id>","selector":"a#more-information"}'
```

**Type** into an input:

```bash
curl -X POST localhost:8700/browser_type -H 'content-type: application/json' \
  -d '{"session_id":"<id>","selector":"input[name=q]","text":"hirara","press_enter":true}'
```

**Screenshot** the page (or pass `"selector"` / `"full_page":true`):

```bash
curl -X POST localhost:8700/browser_screenshot -H 'content-type: application/json' \
  -d '{"session_id":"<id>","full_page":false}'
```

MCP:

```bash
python -m hirarabrowser.mcp_server
```

Docker (loopback):

```bash
docker compose up -d --build
```

---

## Configuration

| Variable | Default | Notes |
|---|---|---|
| `CBRO_HEADLESS` | `true` | Headless (Chromium engine only) |
| `CBRO_NAV_TIMEOUT` | `30` | Navigation timeout (seconds) |
| `CBRO_MAX_SESSIONS` | `8` | Concurrent sessions |
| `CBRO_SESSION_TTL` | `600` | Idle session TTL (seconds) |
| `CBRO_MAX_TEXT_CHARS` | `50000` | Cap on `include_text` body |
| `CBRO_MAX_SCREENSHOT_BYTES` | `5000000` | Cap on raw screenshot bytes |
| `CBRO_ALLOW_PRIVATE_URLS` | `true` (lib) / `false` (image) | Permit RFC1918 / loopback |
| `CBRO_BROWSER` | `obscura` | `obscura` / `chromium` (`firefox` / `webkit` are refused by the egress guard) |
| `CBRO_OBSCURA_PATH` | `obscura` on PATH | Path to the Obscura binary |
| `CBRO_PORT` | `8700` | Compose host port |

---

## Security

- **URL check** via `hirara-core.resolve_target` before navigate.
- **Loopback bind** in compose. Put auth in front before exposing.
- **Session cap + TTL** so abandoned browsers do not pile up.
- Playwright still does its own DNS for the actual navigation — the pre-check
  rejects obviously private/reserved destinations when private URLs are off.

---

## Testing

```bash
pip install -e ../hirara-core
pip install -e ".[dev]"
pytest -q
```

Unit tests use `FakeEngine` and fake CDP objects; no browser download is required.

### How Obscura is contained

1. Every request is paused over CDP (`Fetch.requestPaused`) and fulfilled by the
   pinned Hirara egress; anything it cannot handle is aborted.
2. `obscura serve` runs on 127.0.0.1 with `--proxy http://127.0.0.1:9` (a dead
   proxy), so a request that escaped interception would go nowhere.
3. `--allow-private-network`, `--stealth` and `--allow-file-access` are never
   passed, and `OBSCURA_ALLOW_PRIVATE_NETWORK` / `OBSCURA_PROXY` / proxy variables
   are stripped from its environment.

If interception cannot be installed, `browser_open` fails instead of browsing
unguarded.

---

## License

Apache License 2.0 — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
