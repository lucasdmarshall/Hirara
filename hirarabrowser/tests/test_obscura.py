"""Obscura engine: launch flags, environment, engine selection and fail-closed routing."""
import pytest

from hirarabrowser.browser import PlaywrightEngine, browser_open, make_engine
from hirarabrowser.config import BrowserConfig
from hirarabrowser.obscura import (DEAD_PROXY, ObscuraEngine, ObscuraUnavailable,
                                   child_environment, command)
from hirarabrowser.session import SessionStore


def test_obscura_is_the_default_engine():
    assert BrowserConfig().browser_channel == "obscura"
    assert isinstance(make_engine(BrowserConfig()), ObscuraEngine)
    assert isinstance(make_engine(BrowserConfig(browser_channel="chromium")), PlaywrightEngine)


def test_unknown_engine_is_rejected(monkeypatch):
    monkeypatch.setenv("CBRO_BROWSER", "netscape")
    with pytest.raises(ValueError):
        BrowserConfig.from_env()
    monkeypatch.setenv("CBRO_BROWSER", "obscura")
    monkeypatch.setenv("CBRO_OBSCURA_PATH", "/opt/obscura/obscura")
    cfg = BrowserConfig.from_env()
    assert cfg.browser_channel == "obscura" and cfg.obscura_path == "/opt/obscura/obscura"


def test_server_command_is_loopback_dead_proxied_and_unprivileged():
    cmd = command("/bin/obscura", 41234)
    assert cmd[:2] == ["/bin/obscura", "serve"]
    assert cmd[cmd.index("--host") + 1] == "127.0.0.1"
    assert cmd[cmd.index("--proxy") + 1] == DEAD_PROXY == "http://127.0.0.1:9"
    for flag in ("--allow-private-network", "--stealth", "--allow-file-access", "--storage-dir"):
        assert flag not in cmd


def test_child_environment_cannot_reopen_egress():
    env = child_environment({"OBSCURA_ALLOW_PRIVATE_NETWORK": "1", "OBSCURA_PROXY": "http://x",
                             "https_proxy": "http://x", "HTTP_PROXY": "http://x", "all_proxy": "x",
                             "OBSCURA_NAV_TIMEOUT_MS": "1000", "PATH": "/bin"})
    assert env == {"OBSCURA_NAV_TIMEOUT_MS": "1000", "PATH": "/bin"}


@pytest.mark.asyncio
async def test_missing_binary_is_a_clear_tool_error(tmp_path):
    cfg = BrowserConfig(obscura_path=str(tmp_path / "missing"))
    with pytest.raises(ObscuraUnavailable):
        ObscuraEngine(cfg).binary()
    result = await browser_open("https://example.com", config=cfg, engine=ObscuraEngine(cfg),
                                store=SessionStore(max_sessions=1, session_ttl=60))
    assert "obscura binary not found" in result.error


class FakeContext:
    def __init__(self, route_error=None):
        self.route_error, self.closed, self.routes, self.pages = route_error, False, [], []
    async def route(self, pattern, handler):
        if self.route_error:
            raise self.route_error
        self.routes.append(pattern)
    def on(self, event, cb): pass
    async def new_page(self):
        ctx = self
        class Page:
            url = "https://example.com/"
            closed = False
            async def goto(self, url, **kw):
                assert ctx.routes == ["**/*"], "navigation before interception"
                class R: status = 200
                return R()
            async def title(self): return "Example"
            async def close(self): self.closed = True
        page = Page()
        self.pages.append(page)
        return page
    async def close(self): self.closed = True


class FakeBrowser:
    def __init__(self, context): self.context, self.closed = context, False
    def is_connected(self): return True
    async def new_context(self): return self.context
    async def close(self): self.closed = True


class LiveProc:
    returncode = None


def engine_with(context):
    engine = ObscuraEngine(BrowserConfig())
    engine._browser, engine._proc = FakeBrowser(context), LiveProc()
    return engine


@pytest.mark.asyncio
async def test_pages_are_routed_before_navigation_and_sessions_keep_the_server():
    context = FakeContext()
    engine = engine_with(context)
    store = SessionStore(max_sessions=2, session_ttl=60)
    result = await browser_open("https://93.184.216.34/", config=BrowserConfig(), engine=engine, store=store)
    assert result.error is None and result.title == "Example"
    await engine.close_session(store.get(result.session_id))
    assert context.closed and context.pages[0].closed
    assert engine._browser.closed is False, "closing a session must not stop the shared server"


@pytest.mark.asyncio
async def test_interception_failure_fails_closed():
    context = FakeContext(route_error=RuntimeError("Fetch.enable unsupported"))
    engine = engine_with(context)
    result = await browser_open("https://93.184.216.34/", config=BrowserConfig(), engine=engine,
                                store=SessionStore(max_sessions=1, session_ttl=60))
    assert "refusing unguarded browsing" in result.error
    assert context.pages == [], "no page may be opened without interception"
    assert context.closed


@pytest.mark.asyncio
async def test_private_targets_are_refused_before_the_engine():
    context = FakeContext()
    engine = engine_with(context)
    for url in ("http://127.0.0.1/", "http://169.254.169.254/latest/meta-data", "file:///etc/passwd"):
        result = await browser_open(url, config=BrowserConfig(), engine=engine,
                                    store=SessionStore(max_sessions=1, session_ttl=60))
        assert result.error, url
    assert context.pages == []


class LayoutPage:
    """Obscura-like page: `#ghost` has no layout box but CSS shows it."""
    def __init__(self):
        self.events = []
        self.url = "https://example.com/"
    async def wait_for_selector(self, sel, **kw): self.events.append(("wait", sel, kw["state"]))
    def locator(self, sel):
        page = self
        class Loc:
            first = None
            async def is_visible(self): return sel == "#shown"
            async def evaluate(self, js):
                if "getComputedStyle" in js:
                    return sel != "#hidden"
                page.events.append(("dom-click", sel))
        loc = Loc(); loc.first = loc
        return loc
    async def click(self, sel, **kw): self.events.append(("click", sel))
    async def wait_for_load_state(self, *a, **kw): pass
    async def title(self): return "T"


@pytest.mark.asyncio
async def test_obscura_click_uses_dom_fallback_only_for_layoutless_elements():
    from hirarabrowser.browser import browser_click
    store = SessionStore(max_sessions=1, session_ttl=60)
    page = LayoutPage()
    session = store.create(page=page)
    session.engine = "obscura"
    ok = await browser_click(session.session_id, "#shown", config=BrowserConfig(), store=store)
    assert ok.clicked and ("click", "#shown") in page.events
    ok = await browser_click(session.session_id, "#ghost", config=BrowserConfig(), store=store)
    assert ok.clicked and ("dom-click", "#ghost") in page.events
    hidden = await browser_click(session.session_id, "#hidden", config=BrowserConfig(), store=store)
    assert not hidden.clicked and "hidden" in hidden.error
    right = await browser_click(session.session_id, "#ghost", button="right", config=BrowserConfig(), store=store)
    assert not right.clicked
    assert all(e[0] == "wait" and e[2] == "attached" for e in page.events if e[0] == "wait")
