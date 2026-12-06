"""Obscura engine: a Rust headless browser driven over CDP.

Obscura replaces Chromium for the browser tools. Fewer moving parts (no
Chromium sandbox, GPU or profile directory), ~30 MB per process instead of
200+ MB, and instant startup.

Egress is held by three independent layers. Any one of them alone keeps the
page off the network:

1. **Hirara egress.** Every request Obscura issues is paused over CDP
   (``Fetch.requestPaused``) and fulfilled by :class:`BrowserEgress`, which
   resolves, validates and pins the destination exactly as for Chromium. A
   request that cannot be handled is aborted, never continued.
2. **Dead proxy.** Obscura itself is started with ``--proxy`` pointing at a
   closed loopback port, so a request that somehow escapes interception has
   nowhere to go.
3. **Obscura's own private-network guard.** ``--allow-private-network`` is
   never passed, and ``OBSCURA_ALLOW_PRIVATE_NETWORK`` / ``OBSCURA_PROXY`` /
   proxy environment variables are stripped from the child process.

The stealth build and ``--stealth`` are deliberately not used. The server
binds to 127.0.0.1 on a random port and is owned by this process.

If request interception cannot be installed, the engine refuses to open the
page (fail closed) instead of browsing unguarded.
"""
from __future__ import annotations

import asyncio
import logging
import os
import shutil
import socket
from typing import Any

import httpx

from .config import BrowserConfig
from .session import Session

log = logging.getLogger(__name__)

DEAD_PROXY = "http://127.0.0.1:9"
_STRIPPED_ENV = {"OBSCURA_ALLOW_PRIVATE_NETWORK", "OBSCURA_PROXY", "HTTP_PROXY",
                 "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"}


class ObscuraUnavailable(RuntimeError):
    """The obscura binary is missing or did not start."""


def _free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def command(binary: str, port: int) -> list[str]:
    """The exact server command. Kept separate so tests can pin it."""
    return [binary, "serve", "--host", "127.0.0.1", "--port", str(port),
            "--proxy", DEAD_PROXY, "--quiet"]


def child_environment(base: dict[str, str] | None = None) -> dict[str, str]:
    env = dict(os.environ if base is None else base)
    return {k: v for k, v in env.items() if k.upper() not in _STRIPPED_ENV}


class ObscuraEngine:
    """Engine protocol implementation backed by one shared ``obscura serve``.

    Each tool session gets its own browser context (cookies and storage are not
    shared). Closing a session closes its context, not the shared server.
    """

    name = "obscura"

    def __init__(self, config: BrowserConfig, *, startup_timeout: float = 15.0) -> None:
        self.config = config
        self.startup_timeout = startup_timeout
        self._lock = asyncio.Lock()
        self._proc: asyncio.subprocess.Process | None = None
        self._playwright = None
        self._browser = None

    def binary(self) -> str:
        found = self.config.obscura_path or shutil.which("obscura")
        if not found or not os.path.isfile(found):
            raise ObscuraUnavailable(
                "obscura binary not found: install it or set CBRO_OBSCURA_PATH")
        return found

    async def _spawn(self) -> str:
        port = _free_port()
        self._proc = await asyncio.create_subprocess_exec(
            *command(self.binary(), port), env=child_environment(),
            stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.DEVNULL,
            stderr=asyncio.subprocess.DEVNULL)
        endpoint = f"http://127.0.0.1:{port}"
        deadline = asyncio.get_running_loop().time() + self.startup_timeout
        async with httpx.AsyncClient(trust_env=False, timeout=1.0) as client:
            while True:
                if self._proc.returncode is not None:
                    raise ObscuraUnavailable(f"obscura exited during startup ({self._proc.returncode})")
                try:
                    if (await client.get(endpoint + "/json/version")).status_code == 200:
                        return endpoint
                except httpx.HTTPError:
                    pass
                if asyncio.get_running_loop().time() > deadline:
                    raise ObscuraUnavailable("obscura did not become ready")
                await asyncio.sleep(0.05)

    async def _ensure(self):
        alive = (self._browser is not None and self._browser.is_connected()
                 and self._proc is not None and self._proc.returncode is None)
        if alive:
            return self._browser
        await self._shutdown()
        try:
            endpoint = await self._spawn()
            from playwright.async_api import async_playwright
            self._playwright = await async_playwright().start()
            self._browser = await self._playwright.chromium.connect_over_cdp(
                endpoint, timeout=self.startup_timeout * 1000)
        except BaseException:
            await self._shutdown()
            raise
        return self._browser

    async def open_page(self, url: str, *, timeout: float) -> tuple[Any, Any, Any, int | None]:
        from .browser import BrowserError
        from .egress import BrowserEgress
        async with self._lock:
            browser = await self._ensure()
        egress = BrowserEgress(allow_private=self.config.allow_private_urls, timeout=timeout)
        context = None
        try:
            context = await browser.new_context()
            try:
                await context.route("**/*", egress.handle)
            except Exception as exc:  # noqa: BLE001
                raise BrowserError(
                    f"request interception unavailable; refusing unguarded browsing ({exc})") from exc
            context.on("close", lambda _: asyncio.create_task(egress.close()))
            page = await context.new_page()
            response = await page.goto(url, wait_until="domcontentloaded",
                                       timeout=int(timeout * 1000))
            status = response.status if response is not None else None
            # No per-session browser handle: the server is shared.
            return None, context, page, status
        except BaseException:
            await egress.close()
            if context is not None:
                try:
                    await context.close()
                except Exception:  # noqa: BLE001
                    pass
            raise

    async def close_session(self, session: Session) -> None:
        for obj in (session.page, session.context):
            close = getattr(obj, "close", None)
            if callable(close):
                try:
                    await close()
                except Exception:  # noqa: BLE001
                    pass

    async def _shutdown(self) -> None:
        browser, pw, proc = self._browser, self._playwright, self._proc
        self._browser = self._playwright = self._proc = None
        for step in (getattr(browser, "close", None), getattr(pw, "stop", None)):
            if callable(step):
                try:
                    await step()
                except Exception:  # noqa: BLE001
                    pass
        if proc is not None and proc.returncode is None:
            proc.terminate()
            try:
                await asyncio.wait_for(proc.wait(), 5)
            except asyncio.TimeoutError:
                proc.kill()
                await proc.wait()

    async def close(self) -> None:
        async with self._lock:
            await self._shutdown()


# True when CSS shows the element (no display:none / visibility:hidden on it or
# an ancestor). Used to tell Obscura's zero-size layout boxes apart from
# elements a page really hid.
SHOWN_BY_CSS = """el => {
  for (let n = el; n && n.nodeType === 1; n = n.parentElement) {
    const s = getComputedStyle(n);
    if (s.display === 'none' || s.visibility === 'hidden' || s.visibility === 'collapse') return false;
  }
  return el.isConnected;
}"""


async def click_with_layout_fallback(page, selector: str, *, timeout_ms: int, button: str,
                                     click_count: int) -> bool:
    """Click in Obscura. Returns True when the DOM fallback was used.

    Obscura 0.2.8 gives an inline element that directly follows an <img> a
    0x0 layout box, so Playwright's visibility check never passes. When the
    element is attached and CSS shows it, click it through the DOM
    (``el.click()``, which follows links). A truly hidden element is refused,
    as Playwright would.
    """
    await page.wait_for_selector(selector, timeout=timeout_ms, state="attached")
    target = page.locator(selector).first
    if await target.is_visible():
        await page.click(selector, timeout=timeout_ms, button=button, click_count=click_count)
        return False
    if not await target.evaluate(SHOWN_BY_CSS):
        raise RuntimeError(f"element {selector!r} is hidden")
    if button != "left":
        raise RuntimeError("only left clicks are supported on elements without a layout box")
    for _ in range(click_count):
        await target.evaluate("el => el.click()")
    try:
        await page.wait_for_load_state("domcontentloaded", timeout=timeout_ms)
    except Exception:  # noqa: BLE001 - no navigation is fine
        pass
    return True


__all__ = ["DEAD_PROXY", "SHOWN_BY_CSS", "click_with_layout_fallback", "ObscuraEngine", "ObscuraUnavailable", "child_environment", "command"]
