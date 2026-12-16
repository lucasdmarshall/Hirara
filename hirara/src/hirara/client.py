"""The Hirara Python client — call the hub's tools like functions.

    import hirara
    hirara.configure("http://localhost:8080", token="...")   # or env HIRARA_HUB_URL
    print(hirara.web_search("rust borrow checker", max_results=5))
    print(hirara.office_read(path="deck.pptx")["markdown"])

Or with an explicit client::

    from hirara import Client
    hub = Client("http://localhost:8080")
    hub.pdf_read(path="report.pdf")

The client is thin: it talks to a running hub over HTTP. When you pass a local
``path=``, the client reads the file and sends it as base64 — so it works even
when the hub has no access to your filesystem (the default for a networked hub).
"""

from __future__ import annotations

import base64 as _b64
import os
from urllib.parse import urlsplit

import httpx
from hirara_core.policy import tool_allowed
from hirara_core.local_connectors import discover, verify_hub

from ._local import LocalBackends

DEFAULT_URL = "http://localhost:8080"

# Discovered once per process: the in-process tool backends installed here
# (see hirara._local). Shared by every Client — it reflects the environment,
# not any one connection.
_BACKENDS = LocalBackends()


class HiraraError(RuntimeError):
    """Transport-level failure: the hub is unreachable or returned junk."""


class HiraraToolError(RuntimeError):
    """A tool ran but reported an error (e.g. blocked URL, bad input)."""

    def __init__(self, tool: str, error: str, response: dict) -> None:
        super().__init__(f"{tool}: {error}")
        self.tool = tool
        self.error = error
        self.response = response


def _encode_file(path: str) -> str:
    with open(os.path.expanduser(path), "rb") as fh:
        return _b64.b64encode(fh.read()).decode("ascii")


class Client:
    """A connection to a Hirara hub."""

    def __init__(
        self,
        url: str | None = None,
        *,
        token: str | None = None,
        timeout: float = 120.0,
        local: bool | str = "auto",
    ) -> None:
        self.url = (url or os.getenv("HIRARA_HUB_URL") or DEFAULT_URL).rstrip("/")
        # Did the caller actually name a hub, or are we on the default? In "auto"
        # mode an explicit hub wins (if you told us your hub, we use it); with no
        # hub configured we run tools in-process instead.
        self._hub_explicit = url is not None or os.getenv("HIRARA_HUB_URL") is not None
        self.token = token if token is not None else os.getenv("HIRARA_HUB_TOKEN")
        self.timeout = timeout
        # local=True  → run tools in-process only (error if no local backend);
        # local=False → always go to the hub over HTTP (the original behaviour);
        # local="auto" (default) → run in-process when a backend is installed for
        #   the tool, otherwise fall through to the hub. A plain `pip install
        #   hirara` installs no backends, so "auto" behaves exactly like the old
        #   HTTP client until you `pip install hirara[local]`.
        self.local = local
        self._client: httpx.Client | None = None

    # allow dependency injection in tests
    def _http(self, *, pin_local: bool = False) -> httpx.Client:
        if self._client is not None:
            return self._client
        headers = {"Authorization": f"Bearer {self.token}"} if self.token else {}
        base_url = httpx.URL(self.url)
        if pin_local and base_url.scheme == "http" and base_url.host == "localhost":
            base_url = base_url.copy_with(host="127.0.0.1")
        return httpx.Client(base_url=base_url, headers=headers, timeout=self.timeout,
                            trust_env=urlsplit(self.url).hostname not in {"localhost", "127.0.0.1", "::1"})

    # --- low level ---

    def _use_local(self, name: str) -> bool:
        """Whether ``name`` should run in-process for this client."""
        if self.local is True:
            return _BACKENDS.has(name)
        if self.local is False:
            return False
        # "auto": an explicitly configured hub takes precedence; with no hub
        # configured, run in-process when a backend is installed for this tool.
        if self._hub_explicit:
            return False
        return _BACKENDS.has(name)

    def call(self, name: str, arguments: dict | None = None, *, raise_on_error: bool = True) -> dict:
        """Invoke a tool by name with a raw arguments dict.

        Runs in-process when a local backend is installed for the tool (unless
        ``local=False``); otherwise forwards to the hub over HTTP.
        """
        if not tool_allowed(name):
            data = {"error": f"tool '{name}' disabled by HIRARA_ALLOWED_TOOLS", "tool": name}
            if raise_on_error:
                raise HiraraToolError(name, data["error"], data)
            return data
        if self._use_local(name):
            data = _BACKENDS.call(name, arguments)
            if raise_on_error and isinstance(data, dict) and data.get("error"):
                raise HiraraToolError(name, data["error"], data)
            return data
        if self.local is True:
            raise HiraraError(
                f"{name!r} has no in-process backend installed and local mode is "
                f"forced (local=True). Install one (e.g. pip install "
                f"hirara[local]) or point at a hub (hirara.configure('http://…'))."
            )
        return self._call_http(name, arguments, raise_on_error=raise_on_error)

    def _call_http(self, name: str, arguments: dict | None = None, *, raise_on_error: bool = True) -> dict:
        local = (discover() if name.startswith("connector_") and not self.token
                 and urlsplit(self.url).hostname in {"localhost", "127.0.0.1"} else None)
        client = self._http(pin_local=True) if local else self._http()
        try:
            headers = {}
            if local:
                verify_hub(client, local, self.url)
                headers["Authorization"] = f"Bearer {local.token}"
            resp = client.post("/call", json={"name": name, "arguments": arguments or {}}, headers=headers)
            resp.raise_for_status()
            data = resp.json()
        except httpx.HTTPStatusError as exc:
            if exc.response.status_code == 401:
                raise HiraraError("unauthorized — set the hub token (HIRARA_HUB_TOKEN)") from exc
            raise HiraraError(f"hub returned HTTP {exc.response.status_code}") from exc
        except httpx.HTTPError as exc:
            raise HiraraError(f"could not reach hub at {self.url}: {exc}") from exc
        except ValueError as exc:
            raise HiraraError("hub returned a non-JSON response") from exc
        finally:
            if self._client is None:
                client.close()

        if raise_on_error and isinstance(data, dict) and data.get("error"):
            raise HiraraToolError(name, data["error"], data)
        return data

    def tools(self) -> list[dict]:
        """The aggregated tool schemas: in-process backends plus the hub.

        Local schemas come first and win on name collisions (that is the backend
        that would actually run). When local mode can answer, a hub that is down
        is not fatal — the local tools are still listed.
        """
        # Mirror _use_local so tools() lists what would actually run.
        local_active = self.local is True or (self.local == "auto" and not self._hub_explicit)
        hub_active = self.local is not True

        local = _BACKENDS.schemas() if local_active else []
        remote: list[dict] = []
        if hub_active:
            try:
                remote = self._get("/schemas").get("tools", [])
            except HiraraError:
                # If local can answer, an unreachable hub is not fatal; otherwise
                # preserve the original behaviour and surface the error.
                if not local_active:
                    raise
                remote = []

        seen: set = set()
        merged: list[dict] = []
        for schema in [*local, *remote]:
            name = schema.get("name")
            if name in seen:
                continue
            seen.add(name)
            merged.append(schema)
        return [s for s in merged if tool_allowed(s["name"])]

    def health(self) -> dict:
        return self._get("/health")

    def _get(self, path: str) -> dict:
        client = self._http()
        try:
            resp = client.get(path)
            resp.raise_for_status()
            return resp.json()
        except httpx.HTTPError as exc:
            raise HiraraError(f"could not reach hub at {self.url}: {exc}") from exc
        finally:
            if self._client is None:
                client.close()

    # --- file helper ---

    def _source(self, prefix: str, path, url, base64) -> dict:
        given = [x for x in (path, url, base64) if x]
        if len(given) != 1:
            raise ValueError("provide exactly one of path=, url=, or base64=")
        if path:
            return {f"{prefix}_base64": _encode_file(path)}
        if url:
            return {f"{prefix}_url": url}
        return {f"{prefix}_base64": base64}

    # --- typed tools ---

    def web_search(self, query: str, *, max_results: int | None = None, **extra) -> dict:
        args = {"query": query, **extra}
        if max_results is not None:
            args["max_results"] = max_results
        return self.call("web_search", args)

    def web_fetch(self, url: str, *, max_chars: int | None = None, **extra) -> dict:
        args = {"url": url, **extra}
        if max_chars is not None:
            args["max_chars"] = max_chars
        return self.call("web_fetch", args)

    def pdf_read(self, *, path=None, url=None, base64=None, **extra) -> dict:
        return self.call("pdf_read", {**self._source("pdf", path, url, base64), **extra})

    def pdf_info(self, *, path=None, url=None, base64=None, **extra) -> dict:
        return self.call("pdf_info", {**self._source("pdf", path, url, base64), **extra})

    def pdf_create(self, content: str, *, format: str = "markdown", **extra) -> dict:
        return self.call("pdf_create", {"content": content, "format": format, **extra})

    def html_to_pdf(
        self,
        html: str,
        *,
        css: str | None = None,
        images: dict[str, str] | None = None,
        title: str | None = None,
        author: str | None = None,
        subject: str | None = None,
        page_size: str | None = None,
        output_path: str | None = None,
        **extra,
    ) -> dict:
        args = {"html": html, **extra}
        if css is not None:
            args["css"] = css
        if images is not None:
            args["images"] = images
        if title is not None:
            args["title"] = title
        if author is not None:
            args["author"] = author
        if subject is not None:
            args["subject"] = subject
        if page_size is not None:
            args["page_size"] = page_size
        if output_path is not None:
            args["output_path"] = output_path
        return self.call("html_to_pdf", args)

    def execute_code(self, language: str, code: str, **extra) -> dict:
        return self.call("execute_code", {"language": language, "code": code, **extra})

    def ocr_read(self, *, path=None, url=None, base64=None, **extra) -> dict:
        return self.call("ocr_read", {**self._source("file", path, url, base64), **extra})

    def form_extract(self, *, path=None, url=None, base64=None, **extra) -> dict:
        return self.call("form_extract", {**self._source("file", path, url, base64), **extra})

    def office_read(self, *, path=None, url=None, base64=None, **extra) -> dict:
        args = {**self._source("file", path, url, base64), **extra}
        if path and "filename" not in args:
            args["filename"] = os.path.basename(path)
        return self.call("office_read", args)

    def transcribe(self, *, path=None, url=None, base64=None, **extra) -> dict:
        args = {**self._source("audio", path, url, base64), **extra}
        # The original name helps the backend pick a decoder for base64 audio.
        if path and "filename" not in args:
            args["filename"] = os.path.basename(path)
        return self.call("transcribe", args)

    def dns_lookup(
        self,
        name: str,
        *,
        record_types: list[str] | None = None,
        nameserver: str | None = None,
        **extra,
    ) -> dict:
        args = {"name": name, **extra}
        if record_types is not None:
            args["record_types"] = record_types
        if nameserver is not None:
            args["nameserver"] = nameserver
        return self.call("dns_lookup", args)

    def port_scan(
        self,
        host: str,
        *,
        ports: list[int | str] | str | None = None,
        timeout: float | None = None,
        concurrency: int | None = None,
        **extra,
    ) -> dict:
        args = {"host": host, **extra}
        if ports is not None:
            args["ports"] = ports
        if timeout is not None:
            args["timeout"] = timeout
        if concurrency is not None:
            args["concurrency"] = concurrency
        return self.call("port_scan", args)

    def service_enum(
        self,
        host: str,
        *,
        ports: list[int | str] | str | None = None,
        timeout: float | None = None,
        concurrency: int | None = None,
        tls: bool | None = None,
        **extra,
    ) -> dict:
        args = {"host": host, **extra}
        if ports is not None:
            args["ports"] = ports
        if timeout is not None:
            args["timeout"] = timeout
        if concurrency is not None:
            args["concurrency"] = concurrency
        if tls is not None:
            args["tls"] = tls
        return self.call("service_enum", args)

    def browser_open(
        self,
        url: str,
        *,
        session_id: str | None = None,
        timeout: float | None = None,
        include_text: bool = False,
        **extra,
    ) -> dict:
        args = {"url": url, "include_text": include_text, **extra}
        if session_id is not None:
            args["session_id"] = session_id
        if timeout is not None:
            args["timeout"] = timeout
        return self.call("browser_open", args)

    def browser_click(
        self,
        session_id: str,
        selector: str,
        *,
        timeout: float | None = None,
        button: str = "left",
        click_count: int = 1,
        **extra,
    ) -> dict:
        args = {
            "session_id": session_id,
            "selector": selector,
            "button": button,
            "click_count": click_count,
            **extra,
        }
        if timeout is not None:
            args["timeout"] = timeout
        return self.call("browser_click", args)

    def browser_type(
        self,
        session_id: str,
        selector: str,
        text: str,
        *,
        timeout: float | None = None,
        clear: bool = True,
        press_enter: bool = False,
        delay_ms: float | None = None,
        **extra,
    ) -> dict:
        args = {
            "session_id": session_id,
            "selector": selector,
            "text": text,
            "clear": clear,
            "press_enter": press_enter,
            **extra,
        }
        if timeout is not None:
            args["timeout"] = timeout
        if delay_ms is not None:
            args["delay_ms"] = delay_ms
        return self.call("browser_type", args)

    def browser_screenshot(
        self,
        session_id: str,
        *,
        full_page: bool = False,
        selector: str | None = None,
        image_format: str = "png",
        quality: int | None = None,
        timeout: float | None = None,
        **extra,
    ) -> dict:
        args = {
            "session_id": session_id,
            "full_page": full_page,
            "image_format": image_format,
            **extra,
        }
        if selector is not None:
            args["selector"] = selector
        if quality is not None:
            args["quality"] = quality
        if timeout is not None:
            args["timeout"] = timeout
        return self.call("browser_screenshot", args)

    def http_request(
        self,
        url: str,
        *,
        method: str = "GET",
        headers: dict[str, str] | None = None,
        body: str | None = None,
        timeout: float | None = None,
        follow_redirects: bool = True,
        max_redirects: int | None = None,
        max_bytes: int | None = None,
        **extra,
    ) -> dict:
        args = {
            "url": url,
            "method": method,
            "follow_redirects": follow_redirects,
            **extra,
        }
        if headers is not None:
            args["headers"] = headers
        if body is not None:
            args["body"] = body
        if timeout is not None:
            args["timeout"] = timeout
        if max_redirects is not None:
            args["max_redirects"] = max_redirects
        if max_bytes is not None:
            args["max_bytes"] = max_bytes
        return self.call("http_request", args)

    def http_history(
        self,
        *,
        limit: int = 20,
        offset: int = 0,
        id: str | None = None,
        include_body: bool = False,
        clear: bool = False,
        **extra,
    ) -> dict:
        args = {
            "limit": limit,
            "offset": offset,
            "include_body": include_body,
            "clear": clear,
            **extra,
        }
        if id is not None:
            args["id"] = id
        return self.call("http_history", args)

    def inspect_headers(
        self,
        *,
        id: str | None = None,
        which: str = "response",
        headers: dict[str, str] | None = None,
        **extra,
    ) -> dict:
        args = {"which": which, **extra}
        if id is not None:
            args["id"] = id
        if headers is not None:
            args["headers"] = headers
        return self.call("inspect_headers", args)

    def inspect_cookies(
        self,
        *,
        id: str | None = None,
        which: str = "response",
        headers: dict[str, str] | None = None,
        **extra,
    ) -> dict:
        args = {"which": which, **extra}
        if id is not None:
            args["id"] = id
        if headers is not None:
            args["headers"] = headers
        return self.call("inspect_cookies", args)

    def inspect_response(
        self,
        *,
        id: str | None = None,
        include_body: bool = False,
        preview_chars: int = 512,
        status: int | None = None,
        body: str | None = None,
        headers: dict[str, str] | None = None,
        body_encoding: str | None = None,
        **extra,
    ) -> dict:
        args = {"include_body": include_body, "preview_chars": preview_chars, **extra}
        if id is not None:
            args["id"] = id
        if status is not None:
            args["status"] = status
        if body is not None:
            args["body"] = body
        if headers is not None:
            args["headers"] = headers
        if body_encoding is not None:
            args["body_encoding"] = body_encoding
        return self.call("inspect_response", args)

    def directory_enum(
        self,
        url: str,
        *,
        paths: list[str] | str | None = None,
        method: str = "HEAD",
        timeout: float | None = None,
        concurrency: int | None = None,
        include_not_found: bool = False,
        **extra,
    ) -> dict:
        args = {
            "url": url,
            "method": method,
            "include_not_found": include_not_found,
            **extra,
        }
        if paths is not None:
            args["paths"] = paths
        if timeout is not None:
            args["timeout"] = timeout
        if concurrency is not None:
            args["concurrency"] = concurrency
        return self.call("directory_enum", args)

    def request_replay(
        self,
        id: str,
        *,
        url: str | None = None,
        method: str | None = None,
        headers: dict[str, str] | None = None,
        body: str | None = None,
        merge_headers: bool = True,
        timeout: float | None = None,
        follow_redirects: bool = True,
        max_redirects: int | None = None,
        max_bytes: int | None = None,
        **extra,
    ) -> dict:
        args = {
            "id": id,
            "merge_headers": merge_headers,
            "follow_redirects": follow_redirects,
            **extra,
        }
        if url is not None:
            args["url"] = url
        if method is not None:
            args["method"] = method
        if headers is not None:
            args["headers"] = headers
        if body is not None:
            args["body"] = body
        if timeout is not None:
            args["timeout"] = timeout
        if max_redirects is not None:
            args["max_redirects"] = max_redirects
        if max_bytes is not None:
            args["max_bytes"] = max_bytes
        return self.call("request_replay", args)

    def parameter_test(
        self,
        location: str,
        name: str,
        values: list[str] | str,
        *,
        id: str | None = None,
        url: str | None = None,
        method: str | None = None,
        headers: dict[str, str] | None = None,
        body: str | None = None,
        timeout: float | None = None,
        follow_redirects: bool = True,
        max_redirects: int | None = None,
        max_bytes: int | None = None,
        concurrency: int | None = None,
        include_body: bool = False,
        body_preview_chars: int = 200,
        **extra,
    ) -> dict:
        args = {
            "location": location,
            "name": name,
            "values": values,
            "follow_redirects": follow_redirects,
            "include_body": include_body,
            "body_preview_chars": body_preview_chars,
            **extra,
        }
        if id is not None:
            args["id"] = id
        if url is not None:
            args["url"] = url
        if method is not None:
            args["method"] = method
        if headers is not None:
            args["headers"] = headers
        if body is not None:
            args["body"] = body
        if timeout is not None:
            args["timeout"] = timeout
        if max_redirects is not None:
            args["max_redirects"] = max_redirects
        if max_bytes is not None:
            args["max_bytes"] = max_bytes
        if concurrency is not None:
            args["concurrency"] = concurrency
        return self.call("parameter_test", args)

    def response_compare(
        self,
        *,
        left_id: str | None = None,
        right_id: str | None = None,
        left_status: int | None = None,
        right_status: int | None = None,
        left_headers: dict[str, str] | None = None,
        right_headers: dict[str, str] | None = None,
        left_body: str | None = None,
        right_body: str | None = None,
        compare_headers: bool = True,
        compare_body: bool = True,
        ignore_headers: list[str] | str | None = None,
        **extra,
    ) -> dict:
        args = {
            "compare_headers": compare_headers,
            "compare_body": compare_body,
            **extra,
        }
        if left_id is not None:
            args["left_id"] = left_id
        if right_id is not None:
            args["right_id"] = right_id
        if left_status is not None:
            args["left_status"] = left_status
        if right_status is not None:
            args["right_status"] = right_status
        if left_headers is not None:
            args["left_headers"] = left_headers
        if right_headers is not None:
            args["right_headers"] = right_headers
        if left_body is not None:
            args["left_body"] = left_body
        if right_body is not None:
            args["right_body"] = right_body
        if ignore_headers is not None:
            args["ignore_headers"] = ignore_headers
        return self.call("response_compare", args)

    def file_read(
        self,
        path: str,
        *,
        encoding: str | None = None,
        max_bytes: int | None = None,
        offset: int = 0,
        **extra,
    ) -> dict:
        args = {"path": path, "offset": offset, **extra}
        if encoding is not None:
            args["encoding"] = encoding
        if max_bytes is not None:
            args["max_bytes"] = max_bytes
        return self.call("file_read", args)

    def file_write(
        self,
        path: str,
        content: str,
        *,
        encoding: str | None = None,
        append: bool = False,
        create_parents: bool = False,
        overwrite: bool = True,
        max_bytes: int | None = None,
        **extra,
    ) -> dict:
        args = {
            "path": path,
            "content": content,
            "append": append,
            "create_parents": create_parents,
            "overwrite": overwrite,
            **extra,
        }
        if encoding is not None:
            args["encoding"] = encoding
        if max_bytes is not None:
            args["max_bytes"] = max_bytes
        return self.call("file_write", args)

    def decode(
        self,
        input: str,
        *,
        format: str = "auto",
        **extra,
    ) -> dict:
        return self.call("decode", {"input": input, "format": format, **extra})

    def hash(
        self,
        input: str,
        *,
        algorithms: list[str] | str | None = None,
        encoding: str | None = None,
        output_format: str | None = None,
        **extra,
    ) -> dict:
        args = {"input": input, **extra}
        if algorithms is not None:
            args["algorithms"] = algorithms
        if encoding is not None:
            args["encoding"] = encoding
        if output_format is not None:
            args["output_format"] = output_format
        return self.call("hash", args)

    def jwt_inspect(
        self,
        input: str,
        *,
        include_claims: bool = False,
        **extra,
    ) -> dict:
        return self.call(
            "jwt_inspect",
            {"input": input, "include_claims": include_claims, **extra},
        )

    def jwt_decode(
        self,
        input: str,
        *,
        verify: bool = False,
        secret: str | None = None,
        include_signature: bool = False,
        **extra,
    ) -> dict:
        args = {
            "input": input,
            "verify": verify,
            "include_signature": include_signature,
            **extra,
        }
        if secret is not None:
            args["secret"] = secret
        return self.call("jwt_decode", args)

    def database_query(
        self,
        sql: str,
        *,
        params: list | dict | None = None,
        database: str | None = None,
        path: str | None = None,
        max_rows: int | None = None,
        readonly: bool | None = None,
        **extra,
    ) -> dict:
        args = {"sql": sql, **extra}
        if params is not None:
            args["params"] = params
        if database is not None:
            args["database"] = database
        if path is not None:
            args["path"] = path
        if max_rows is not None:
            args["max_rows"] = max_rows
        if readonly is not None:
            args["readonly"] = readonly
        return self.call("database_query", args)

    def database_schema(
        self,
        *,
        database: str | None = None,
        path: str | None = None,
        table: str | None = None,
        include_views: bool = True,
        include_indexes: bool = False,
        include_foreign_keys: bool = False,
        include_sql: bool = False,
        max_tables: int | None = None,
        **extra,
    ) -> dict:
        args = {
            "include_views": include_views,
            "include_indexes": include_indexes,
            "include_foreign_keys": include_foreign_keys,
            "include_sql": include_sql,
            **extra,
        }
        if database is not None:
            args["database"] = database
        if path is not None:
            args["path"] = path
        if table is not None:
            args["table"] = table
        if max_tables is not None:
            args["max_tables"] = max_tables
        return self.call("database_schema", args)

    def application_logs(
        self,
        *,
        path: str | None = None,
        source: str | None = None,
        lines: int | None = None,
        from_end: bool = True,
        pattern: str | None = None,
        level: str | None = None,
        max_bytes: int | None = None,
        **extra,
    ) -> dict:
        args = {"from_end": from_end, **extra}
        if path is not None:
            args["path"] = path
        if source is not None:
            args["source"] = source
        if lines is not None:
            args["lines"] = lines
        if pattern is not None:
            args["pattern"] = pattern
        if level is not None:
            args["level"] = level
        if max_bytes is not None:
            args["max_bytes"] = max_bytes
        return self.call("application_logs", args)

    def process_list(
        self,
        *,
        pattern: str | None = None,
        user: str | None = None,
        pid: int | None = None,
        max_processes: int | None = None,
        include_cmdline: bool = True,
        **extra,
    ) -> dict:
        args = {"include_cmdline": include_cmdline, **extra}
        if pattern is not None:
            args["pattern"] = pattern
        if user is not None:
            args["user"] = user
        if pid is not None:
            args["pid"] = pid
        if max_processes is not None:
            args["max_processes"] = max_processes
        return self.call("process_list", args)

    def environment_read(
        self,
        *,
        pid: int | None = None,
        keys: list[str] | str | None = None,
        pattern: str | None = None,
        include_values: bool = True,
        redact: bool | None = None,
        max_vars: int | None = None,
        **extra,
    ) -> dict:
        args = {"include_values": include_values, **extra}
        if pid is not None:
            args["pid"] = pid
        if keys is not None:
            args["keys"] = keys
        if pattern is not None:
            args["pattern"] = pattern
        if redact is not None:
            args["redact"] = redact
        if max_vars is not None:
            args["max_vars"] = max_vars
        return self.call("environment_read", args)

    # --- audio (hiraraaudio) ---
    # path= is read here and sent as base64 so it works against a hub that
    # cannot see your disk. Arguments that name hub-side files (output_path,
    # output_dir, audio_fingerprint's paths) pass through unchanged.

    def _audio(self, tool: str, path, url, base64, extra: dict) -> dict:
        args = {**self._source("audio", path, url, base64), **extra}
        if path and "filename" not in args:
            args["filename"] = os.path.basename(path)
        return self.call(tool, args)

    def audio_info(self, *, path=None, url=None, base64=None, **extra) -> dict:
        return self._audio("audio_info", path, url, base64, extra)

    def audio_profile(self, *, path=None, url=None, base64=None, **extra) -> dict:
        return self._audio("audio_profile", path, url, base64, extra)

    def audio_check(self, *, path=None, url=None, base64=None, preset: str = "podcast",
                    **extra) -> dict:
        return self._audio("audio_check", path, url, base64, {"preset": preset, **extra})

    def audio_fix(self, *, path=None, url=None, base64=None, **extra) -> dict:
        return self._audio("audio_fix", path, url, base64, extra)

    def audio_compare(self, *, a_path=None, a_url=None, a_base64=None, b_path=None,
                      b_url=None, b_base64=None, **extra) -> dict:
        args = {**self._source("a", a_path, a_url, a_base64),
                **self._source("b", b_path, b_url, b_base64), **extra}
        return self.call("audio_compare", args)

    def audio_find(self, *, path=None, url=None, base64=None, clip_path=None, clip_url=None,
                   clip_base64=None, **extra) -> dict:
        if clip_path or clip_url or clip_base64:
            extra = {**self._source("clip", clip_path, clip_url, clip_base64), **extra}
        return self._audio("audio_find", path, url, base64, extra)

    def audio_fingerprint(self, paths: list[str] | None = None, *,
                          urls: list[str] | None = None, **extra) -> dict:
        args = dict(extra)
        if paths is not None:
            args["audio_paths"] = list(paths)
        if urls is not None:
            args["audio_urls"] = list(urls)
        return self.call("audio_fingerprint", args)

    def audio_split(self, *, path=None, url=None, base64=None, **extra) -> dict:
        return self._audio("audio_split", path, url, base64, extra)

    def audio_tighten(self, *, path=None, url=None, base64=None, **extra) -> dict:
        return self._audio("audio_tighten", path, url, base64, extra)

    def audio_spectrogram(self, *, path=None, url=None, base64=None, **extra) -> dict:
        return self._audio("audio_spectrogram", path, url, base64, extra)

    def audio_tones(self, *, path=None, url=None, base64=None, **extra) -> dict:
        return self._audio("audio_tones", path, url, base64, extra)

    def audio_speak(self, text: str | None = None, **extra) -> dict:
        args = dict(extra)
        if text is not None:
            args["text"] = text
        return self.call("audio_speak", args)

    def audio_sonify(self, values: list | None = None, **extra) -> dict:
        args = dict(extra)
        if values is not None:
            args["values"] = list(values)
        return self.call("audio_sonify", args)

    def audio_watch(self, action: str, **extra) -> dict:
        return self.call("audio_watch", {"action": action, **extra})

    # --- external MCP connectors (Rust service; hub required) ---

    def connector_search(self, query: str = "", *, source: str = "official", category: str | None = None, cursor: str | None = None, limit: int = 20) -> dict:
        return self.call("connector_search", {k: v for k, v in dict(query=query, source=source, category=category, cursor=cursor, limit=limit).items() if v is not None})

    def connector_details(self, source: str, server_id: str) -> dict:
        return self.call("connector_details", dict(source=source, server_id=server_id))

    def connector_connect(self, connection_id: str | None = None, *, source: str | None = None, server_id: str | None = None, endpoint: str | None = None, reauthorize: bool = False) -> dict:
        return self.call("connector_connect", {k: v for k, v in dict(connection_id=connection_id, source=source, server_id=server_id, endpoint=endpoint, reauthorize=reauthorize).items() if v is not None})

    def connector_status(self, connection_id: str | None = None) -> dict:
        return self.call("connector_status", {} if connection_id is None else {"connection_id": connection_id})

    def connector_tools(self, connection_id: str) -> dict:
        return self.call("connector_tools", {"connection_id": connection_id})

    def connector_call(self, connection_id: str, tool_name: str, arguments: dict | None = None) -> dict:
        return self.call("connector_call", dict(connection_id=connection_id, tool_name=tool_name, arguments=arguments or {}))

    def connector_disconnect(self, connection_id: str) -> dict:
        return self.call("connector_disconnect", {"connection_id": connection_id})

    # --- files (hirarafs): paths are on the backend's filesystem ---

    def document_index(self, path: str | None = None, *, collection: str = "default", text: str | None = None, doc_id: str | None = None, source: str | None = None, metadata: dict | None = None, **extra) -> dict:
        return self.call("document_index", {key: value for key, value in {'collection': collection, 'path': path, 'text': text, 'doc_id': doc_id, 'source': source, 'metadata': metadata, **extra}.items() if value is not None})

    def document_search(self, query: str, collection: str = "default", max_results: int = 5, filter: dict | None = None, **extra) -> dict:
        return self.call("document_search", {key: value for key, value in {'query': query, 'collection': collection, 'max_results': max_results, 'filter': filter, **extra}.items() if value is not None})

    def document_remove(self, doc_id: str, collection: str = "default", **extra) -> dict:
        return self.call("document_remove", {key: value for key, value in {'doc_id': doc_id, 'collection': collection, **extra}.items() if value is not None})

    def symbolic_math(self, operation: str, expression: str, variable: str = "x", variables: dict[str, float] | None = None, order: int = 1, **extra) -> dict:
        return self.call("symbolic_math", {key: value for key, value in {'operation': operation, 'expression': expression, 'variable': variable, 'variables': variables, 'order': order, **extra}.items() if value is not None})

    def stackexchange_search(self, query: str, site: str = "stackoverflow", max_results: int = 5, page: int = 1, include_answers: bool = True, **extra) -> dict:
        return self.call("stackexchange_search", {key: value for key, value in {'query': query, 'site': site, 'max_results': max_results, 'page': page, 'include_answers': include_answers, **extra}.items() if value is not None})

    def books_search(self, query: str, max_results: int = 5, start: int = 0, **extra) -> dict:
        return self.call("books_search", {key: value for key, value in {'query': query, 'max_results': max_results, 'start': start, **extra}.items() if value is not None})

    def weather(self, location: str | None = None, latitude: float | None = None, longitude: float | None = None, forecast_days: int = 3, units: str = "metric", **extra) -> dict:
        return self.call("weather", {key: value for key, value in {'location': location, 'latitude': latitude, 'longitude': longitude, 'forecast_days': forecast_days, 'units': units, **extra}.items() if value is not None})


    def file_copy(self, path: str, dest: str, **extra) -> dict:
        return self.call("file_copy", {"path": path, "dest": dest, **extra})

    def file_move(self, path: str, dest: str, **extra) -> dict:
        return self.call("file_move", {"path": path, "dest": dest, **extra})

    def file_rename(self, path: str, name: str, **extra) -> dict:
        return self.call("file_rename", {"path": path, "name": name, **extra})

    def file_delete(self, path: str) -> dict:
        return self.call("file_delete", {"path": path})

    def json_query(self, input, expression: str, **extra) -> dict:
        return self.call("json_query", {"input": input, "expression": expression, **extra})

    def arxiv_search(self, query: str, **extra) -> dict:
        return self.call("arxiv_search", {"query": query, **extra})

    def pubmed_search(self, query: str, **extra) -> dict:
        return self.call("pubmed_search", {"query": query, **extra})

    def file_edit(self, path: str, old_string: str | None = None,
                  new_string: str | None = None, **extra) -> dict:
        args = {"path": path, **extra}
        if old_string is not None:
            args["old_string"] = old_string
        if new_string is not None:
            args["new_string"] = new_string
        return self.call("file_edit", args)

    def file_search(self, pattern: str, **extra) -> dict:
        return self.call("file_search", {"pattern": pattern, **extra})

    def file_list(self, path: str | None = None, **extra) -> dict:
        return self.call("file_list", {**({"path": path} if path else {}), **extra})

    def archive_list(self, path: str, **extra) -> dict:
        return self.call("archive_list", {"path": path, **extra})

    def archive_extract(self, path: str, dest: str, **extra) -> dict:
        return self.call("archive_extract", {"path": path, "dest": dest, **extra})

    # --- time and validation (hirarautil) ---

    def time_now(self, timezones: list[str] | str | None = None) -> dict:
        return self.call("time_now", {} if timezones is None else {"timezones": timezones})

    def date_calc(self, operation: str, **extra) -> dict:
        return self.call("date_calc", {"operation": operation, **extra})

    def schema_validate(self, instance, schema, **extra) -> dict:
        return self.call("schema_validate", {"instance": instance, "schema": schema, **extra})

    # --- web checks and secrets (hirarahttp) ---

    def link_check(self, url: str, **extra) -> dict:
        return self.call("link_check", {"url": url, **extra})

    def site_map(self, url: str, **extra) -> dict:
        return self.call("site_map", {"url": url, **extra})

    def web_watch(self, url: str | None = None, *, action: str = "check", **extra) -> dict:
        return self.call("web_watch", {"action": action, **({"url": url} if url else {}), **extra})

    def secret_list(self) -> dict:
        return self.call("secret_list", {})

    # --- background jobs (hiraracode) ---

    def job_start(self, language: str, code: str, **extra) -> dict:
        return self.call("job_start", {"language": language, "code": code, **extra})

    def job_status(self, job_id: str | None = None, **extra) -> dict:
        return self.call("job_status", {**({"job_id": job_id} if job_id else {}), **extra})

    def job_stop(self, job_id: str) -> dict:
        return self.call("job_stop", {"job_id": job_id})

    # --- email (hirarareader) ---

    def email_read(self, *, path=None, url=None, base64=None, **extra) -> dict:
        args = {**self._source("file", path, url, base64), **extra}
        if path and "filename" not in args:
            args["filename"] = os.path.basename(path)
        return self.call("email_read", args)

    # --- data (hiraradata) ---

    def data_profile(self, *, path=None, url=None, base64=None, data=None, **extra) -> dict:
        if data is not None:
            return self.call("data_profile", {"data": data, **extra})
        args = {**self._source("file", path, url, base64), **extra}
        if path and "filename" not in args:
            args["filename"] = os.path.basename(path)
        return self.call("data_profile", args)

    def chart_render(self, type: str, **extra) -> dict:
        return self.call("chart_render", {"type": type, **extra})

    def diagram_render(self, source: str, **extra) -> dict:
        return self.call("diagram_render", {"source": source, **extra})

    # --- media (hiraramedia) ---

    def video_profile(self, *, path=None, url=None, base64=None, **extra) -> dict:
        args = {**self._source("file", path, url, base64), **extra}
        if path and "filename" not in args:
            args["filename"] = os.path.basename(path)
        return self.call("video_profile", args)

    def image_compare(self, *, a_path=None, a_url=None, a_base64=None, b_path=None,
                      b_url=None, b_base64=None, **extra) -> dict:
        args = {**self._source("a", a_path, a_url, a_base64),
                **self._source("b", b_path, b_url, b_base64), **extra}
        return self.call("image_compare", args)

    def barcode_read(self, *, path=None, url=None, base64=None, **extra) -> dict:
        args = {**self._source("file", path, url, base64), **extra}
        if path and "filename" not in args:
            args["filename"] = os.path.basename(path)
        return self.call("barcode_read", args)

    def qr_generate(self, data: str, **extra) -> dict:
        return self.call("qr_generate", {"data": data, **extra})

    # --- agent state (hiraraagent) ---

    def memory(self, action: str, **extra) -> dict:
        return self.call("memory", {"action": action, **extra})

    def ask_human(self, action: str, **extra) -> dict:
        return self.call("ask_human", {"action": action, **extra})

    def schedule(self, action: str, **extra) -> dict:
        return self.call("schedule", {"action": action, **extra})

    def wait_until(self, **extra) -> dict:
        return self.call("wait_until", dict(extra))

    # --- scenario tools (hiraratools) ---

    def source_ingest(self, **extra) -> dict:
        return self.call("source_ingest", dict(extra))

    def monitor_job(self, **extra) -> dict:
        return self.call("monitor_job", dict(extra))

    def notify_send(self, **extra) -> dict:
        return self.call("notify_send", dict(extra))

    def record_match(self, **extra) -> dict:
        return self.call("record_match", dict(extra))

    def snapshot_store(self, **extra) -> dict:
        return self.call("snapshot_store", dict(extra))

    def report_render(self, **extra) -> dict:
        return self.call("report_render", dict(extra))

    def language_normalize(self, **extra) -> dict:
        return self.call("language_normalize", dict(extra))

    def text_diff(self, **extra) -> dict:
        return self.call("text_diff", dict(extra))

    def invoice_intake(self, **extra) -> dict:
        return self.call("invoice_intake", dict(extra))

    def invoice_match_po(self, **extra) -> dict:
        return self.call("invoice_match_po", dict(extra))

    def invoice_post_accounting(self, **extra) -> dict:
        return self.call("invoice_post_accounting", dict(extra))

    def support_ingest(self, **extra) -> dict:
        return self.call("support_ingest", dict(extra))

    def support_triage(self, **extra) -> dict:
        return self.call("support_triage", dict(extra))

    def support_reply_send(self, **extra) -> dict:
        return self.call("support_reply_send", dict(extra))

    def email_auth_check(self, **extra) -> dict:
        return self.call("email_auth_check", dict(extra))

    def tls_inspect(self, **extra) -> dict:
        return self.call("tls_inspect", dict(extra))

    def security_audit(self, **extra) -> dict:
        return self.call("security_audit", dict(extra))

    def recording_transcribe(self, **extra) -> dict:
        return self.call("recording_transcribe", dict(extra))

    def call_qa_score(self, **extra) -> dict:
        return self.call("call_qa_score", dict(extra))

    def action_tracker(self, **extra) -> dict:
        return self.call("action_tracker", dict(extra))

    def resume_intake(self, **extra) -> dict:
        return self.call("resume_intake", dict(extra))

    def resume_shortlist(self, **extra) -> dict:
        return self.call("resume_shortlist", dict(extra))

    def interview_schedule(self, **extra) -> dict:
        return self.call("interview_schedule", dict(extra))

    def contract_review(self, **extra) -> dict:
        return self.call("contract_review", dict(extra))

    def contract_sign_request(self, **extra) -> dict:
        return self.call("contract_sign_request", dict(extra))

    def competitor_snapshot(self, **extra) -> dict:
        return self.call("competitor_snapshot", dict(extra))

    def competitor_diff_report(self, **extra) -> dict:
        return self.call("competitor_diff_report", dict(extra))

    def report_build(self, **extra) -> dict:
        return self.call("report_build", dict(extra))

    def report_deliver(self, **extra) -> dict:
        return self.call("report_deliver", dict(extra))

    def incident_diagnose(self, **extra) -> dict:
        return self.call("incident_diagnose", dict(extra))

    def incident_remediate(self, **extra) -> dict:
        return self.call("incident_remediate", dict(extra))

    def incident_alert(self, **extra) -> dict:
        return self.call("incident_alert", dict(extra))

    def stock_scan(self, **extra) -> dict:
        return self.call("stock_scan", dict(extra))

    def receipt_digitize(self, **extra) -> dict:
        return self.call("receipt_digitize", dict(extra))

    def reorder_check(self, **extra) -> dict:
        return self.call("reorder_check", dict(extra))


# --- module-level convenience: `import hirara; hirara.web_search(...)` ---

_default: Client | None = None


def configure(
    url: str | None = None,
    *,
    token: str | None = None,
    timeout: float = 120.0,
    local: bool | str = "auto",
) -> Client:
    """Configure how the module-level functions run tools.

    Pass a hub ``url`` to forward tools over HTTP. Leave it out and install
    ``hirara[local]`` to run tools in this process with no hub. ``local`` may be
    ``"auto"`` (default: in-process when available, else the hub), ``True``
    (in-process only), or ``False`` (always the hub).
    """
    global _default
    _default = Client(url, token=token, timeout=timeout, local=local)
    return _default


def _get_default() -> Client:
    global _default
    if _default is None:
        _default = Client()
    return _default


def _delegate(name):
    def method(*args, **kwargs):
        return getattr(_get_default(), name)(*args, **kwargs)

    method.__name__ = name
    return method


connector_search = _delegate("connector_search")
connector_details = _delegate("connector_details")
connector_connect = _delegate("connector_connect")
connector_status = _delegate("connector_status")
connector_tools = _delegate("connector_tools")
connector_call = _delegate("connector_call")
connector_disconnect = _delegate("connector_disconnect")

document_index = _delegate("document_index")
document_search = _delegate("document_search")
document_remove = _delegate("document_remove")
symbolic_math = _delegate("symbolic_math")
stackexchange_search = _delegate("stackexchange_search")
books_search = _delegate("books_search")
weather = _delegate("weather")

file_copy = _delegate("file_copy")
file_move = _delegate("file_move")
file_rename = _delegate("file_rename")
file_delete = _delegate("file_delete")
json_query = _delegate("json_query")
arxiv_search = _delegate("arxiv_search")
pubmed_search = _delegate("pubmed_search")

web_search = _delegate("web_search")
web_fetch = _delegate("web_fetch")
pdf_read = _delegate("pdf_read")
pdf_info = _delegate("pdf_info")
pdf_create = _delegate("pdf_create")
html_to_pdf = _delegate("html_to_pdf")
execute_code = _delegate("execute_code")
ocr_read = _delegate("ocr_read")
form_extract = _delegate("form_extract")
office_read = _delegate("office_read")
transcribe = _delegate("transcribe")
dns_lookup = _delegate("dns_lookup")
port_scan = _delegate("port_scan")
service_enum = _delegate("service_enum")
browser_open = _delegate("browser_open")
browser_click = _delegate("browser_click")
browser_type = _delegate("browser_type")
browser_screenshot = _delegate("browser_screenshot")
http_request = _delegate("http_request")
http_history = _delegate("http_history")
inspect_headers = _delegate("inspect_headers")
inspect_cookies = _delegate("inspect_cookies")
inspect_response = _delegate("inspect_response")
directory_enum = _delegate("directory_enum")
request_replay = _delegate("request_replay")
parameter_test = _delegate("parameter_test")
response_compare = _delegate("response_compare")
file_read = _delegate("file_read")
file_write = _delegate("file_write")
decode = _delegate("decode")
hash = _delegate("hash")
jwt_inspect = _delegate("jwt_inspect")
jwt_decode = _delegate("jwt_decode")
database_query = _delegate("database_query")
database_schema = _delegate("database_schema")
application_logs = _delegate("application_logs")
process_list = _delegate("process_list")
environment_read = _delegate("environment_read")
audio_info = _delegate("audio_info")
audio_profile = _delegate("audio_profile")
audio_check = _delegate("audio_check")
audio_fix = _delegate("audio_fix")
audio_compare = _delegate("audio_compare")
audio_find = _delegate("audio_find")
audio_fingerprint = _delegate("audio_fingerprint")
audio_split = _delegate("audio_split")
audio_tighten = _delegate("audio_tighten")
audio_spectrogram = _delegate("audio_spectrogram")
audio_tones = _delegate("audio_tones")
audio_speak = _delegate("audio_speak")
audio_sonify = _delegate("audio_sonify")
audio_watch = _delegate("audio_watch")
file_edit = _delegate("file_edit")
file_search = _delegate("file_search")
file_list = _delegate("file_list")
archive_list = _delegate("archive_list")
archive_extract = _delegate("archive_extract")
time_now = _delegate("time_now")
date_calc = _delegate("date_calc")
schema_validate = _delegate("schema_validate")
link_check = _delegate("link_check")
site_map = _delegate("site_map")
web_watch = _delegate("web_watch")
secret_list = _delegate("secret_list")
job_start = _delegate("job_start")
job_status = _delegate("job_status")
job_stop = _delegate("job_stop")
email_read = _delegate("email_read")
data_profile = _delegate("data_profile")
chart_render = _delegate("chart_render")
diagram_render = _delegate("diagram_render")
video_profile = _delegate("video_profile")
image_compare = _delegate("image_compare")
barcode_read = _delegate("barcode_read")
qr_generate = _delegate("qr_generate")
memory = _delegate("memory")
ask_human = _delegate("ask_human")
schedule = _delegate("schedule")
wait_until = _delegate("wait_until")

source_ingest = _delegate("source_ingest")
monitor_job = _delegate("monitor_job")
notify_send = _delegate("notify_send")
record_match = _delegate("record_match")
snapshot_store = _delegate("snapshot_store")
report_render = _delegate("report_render")
language_normalize = _delegate("language_normalize")
text_diff = _delegate("text_diff")
invoice_intake = _delegate("invoice_intake")
invoice_match_po = _delegate("invoice_match_po")
invoice_post_accounting = _delegate("invoice_post_accounting")
support_ingest = _delegate("support_ingest")
support_triage = _delegate("support_triage")
support_reply_send = _delegate("support_reply_send")
email_auth_check = _delegate("email_auth_check")
tls_inspect = _delegate("tls_inspect")
security_audit = _delegate("security_audit")
recording_transcribe = _delegate("recording_transcribe")
call_qa_score = _delegate("call_qa_score")
action_tracker = _delegate("action_tracker")
resume_intake = _delegate("resume_intake")
resume_shortlist = _delegate("resume_shortlist")
interview_schedule = _delegate("interview_schedule")
contract_review = _delegate("contract_review")
contract_sign_request = _delegate("contract_sign_request")
competitor_snapshot = _delegate("competitor_snapshot")
competitor_diff_report = _delegate("competitor_diff_report")
report_build = _delegate("report_build")
report_deliver = _delegate("report_deliver")
incident_diagnose = _delegate("incident_diagnose")
incident_remediate = _delegate("incident_remediate")
incident_alert = _delegate("incident_alert")
stock_scan = _delegate("stock_scan")
receipt_digitize = _delegate("receipt_digitize")
reorder_check = _delegate("reorder_check")
call = _delegate("call")
tools = _delegate("tools")
health = _delegate("health")


__all__ = [
    "connector_search",
    "connector_details",
    "connector_connect",
    "connector_status",
    "connector_tools",
    "connector_call",
    "connector_disconnect",

    "document_index",
    "document_search",
    "document_remove",
    "symbolic_math",
    "stackexchange_search",
    "books_search",
    "weather",

    "file_copy",
    "file_move",
    "file_rename",
    "file_delete",
    "json_query",
    "arxiv_search",
    "pubmed_search",

    "Client",
    "HiraraError",
    "HiraraToolError",
    "configure",
    "call",
    "tools",
    "health",
    "web_search",
    "web_fetch",
    "pdf_read",
    "pdf_info",
    "pdf_create",
    "html_to_pdf",
    "execute_code",
    "ocr_read",
    "form_extract",
    "office_read",
    "transcribe",
    "dns_lookup",
    "port_scan",
    "service_enum",
    "browser_open",
    "browser_click",
    "browser_type",
    "browser_screenshot",
    "http_request",
    "http_history",
    "inspect_headers",
    "inspect_cookies",
    "inspect_response",
    "directory_enum",
    "request_replay",
    "parameter_test",
    "response_compare",
    "file_read",
    "file_write",
    "decode",
    "hash",
    "jwt_inspect",
    "jwt_decode",
    "database_query",
    "database_schema",
    "application_logs",
    "process_list",
    "environment_read",
    "audio_info",
    "audio_profile",
    "audio_check",
    "audio_fix",
    "audio_compare",
    "audio_find",
    "audio_fingerprint",
    "audio_split",
    "audio_tighten",
    "audio_spectrogram",
    "audio_tones",
    "audio_speak",
    "audio_sonify",
    "audio_watch",
    "file_edit",
    "file_search",
    "file_list",
    "archive_list",
    "archive_extract",
    "time_now",
    "date_calc",
    "schema_validate",
    "link_check",
    "site_map",
    "web_watch",
    "secret_list",
    "job_start",
    "job_status",
    "job_stop",
    "email_read",
    "data_profile",
    "chart_render",
    "diagram_render",
    "video_profile",
    "image_compare",
    "barcode_read",
    "qr_generate",
    "memory",
    "ask_human",
    "schedule",
    "wait_until",
]
