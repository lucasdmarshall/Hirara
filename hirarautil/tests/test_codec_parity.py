"""Python codec results match the Rust wheel, field for field."""

from __future__ import annotations

import base64
import hashlib
import hmac
import json
import random

import pytest

hirara_native = pytest.importorskip("hirara_native")

from hirarautil.config import UtilConfig
from hirarautil.decode import decode, result_to_dict as decode_dict
from hirarautil.hashing import hash_input, result_to_dict as hash_dict
from hirarautil.jwt import jwt_decode, jwt_inspect
from hirarautil.jwt import decode_result_to_dict as jwt_decode_dict
from hirarautil.jwt import inspect_result_to_dict as jwt_inspect_dict
from hirarautil.tools import _decode_envelope


def _native(action: str, **kwargs) -> dict:
    return json.loads(hirara_native.run(json.dumps({"action": action, **kwargs})))


def _py_decode(value: str, format: str = "auto", **cfg) -> dict:
    config = UtilConfig(**cfg) if cfg else None
    try:
        return decode_dict(decode(value, format=format, config=config))
    except Exception as exc:  # noqa: BLE001 — the tool reports this envelope
        return _decode_envelope(input=value, format=format, error=f"decode failed: {exc}")


def _same(left: dict, right: dict) -> None:
    if left == right:
        return
    # JSON parser diagnostics differ; the Hirara prefix and the rest of the envelope do not.
    if isinstance(left.get("error"), str) and isinstance(right.get("error"), str):
        for prefix in ("invalid JWT header JSON:", "invalid JWT payload JSON:"):
            if left["error"].startswith(prefix) and right["error"].startswith(prefix):
                left = {**left, "error": prefix}
                right = {**right, "error": prefix}
                break
    assert left == right


def _token(header: dict, payload: dict, secret: str = "secret", alg: str = "HS256") -> str:
    def b64(data: bytes) -> str:
        return base64.urlsafe_b64encode(data).rstrip(b"=").decode("ascii")

    h = b64(json.dumps(header, separators=(",", ":")).encode())
    p = b64(json.dumps(payload, separators=(",", ":")).encode())
    digestmod = {"HS256": hashlib.sha256, "HS384": hashlib.sha384, "HS512": hashlib.sha512}[alg]
    sig = hmac.new(secret.encode(), f"{h}.{p}".encode(), digestmod).digest()
    return f"{h}.{p}.{b64(sig)}"


@pytest.mark.parametrize(
    "value,fmt",
    [
        ("aGVsbG8=", "base64"),
        ("aGVsbG8", "base64"),
        ("Y", "base64"),
        ("@@@", "base64"),
        ("aGVsbG8=!!", "base64"),
        ("   ", "base64"),
        ("aGVsbG8_", "base64url"),
        ("aGVsbG8-", "base64url"),
        ("ab+/", "base64url"),
        ("68656c6c6f", "hex"),
        ("0X68656c6c6f", "hex"),
        ("68 65", "hex"),
        ("zz", "hex"),
        ("abc", "hex"),
        ("0x", "hex"),
        ("hello%20world%21", "url"),
        ("%C3%A9", "url"),
        ("%zz", "url"),
        ("a%2", "url"),
        ("hello+world", "url"),
        ("a &amp; b &lt;c&gt;", "html"),
        ("&nbsp;&amp&lt&#65;&#x41;&#128;&#x110000;&#x0;", "html"),
        ("&unknown; and &copy;", "html"),
        (r"hi\n\u0041", "unicode_escape"),
        (r"\N{LATIN CAPITAL LETTER A}", "unicode_escape"),
        (r"\N{latin capital letter a}", "unicode_escape"),
        (r"\N{LF}", "unicode_escape"),
        (r"\N{GRINNING FACE}", "unicode_escape"),
        (r"\q", "unicode_escape"),
        (r"\400", "unicode_escape"),
        (r"\7777", "unicode_escape"),
        (r"\8", "unicode_escape"),
        ("café", "unicode_escape"),
        ("\\", "unicode_escape"),
        (r"\u12", "unicode_escape"),
        (r"\xzz", "unicode_escape"),
        (r"\U00110000", "unicode_escape"),
        (r"\N{NO SUCH}", "unicode_escape"),
        (r"\uD800", "unicode_escape"),
        (r"\uD800\uDC00", "unicode_escape"),
        ("aGVsbG8=", "auto"),
        ("aGVsbG8_", "auto"),
        ("deadbeef", "auto"),
        ("dead", "auto"),
        ("aa", "auto"),
        ("hello", "auto"),
        ("%20", "auto"),
        ("&amp;", "auto"),
        (r"hi\n", "auto"),
        ("zz", "auto"),
        ("", "auto"),
        ("nope", "wat"),
        ("x" * 300, "hex"),
    ],
)
def test_decode_matches(value, fmt):
    kwargs = {}
    native_extra = {}
    if value == "x" * 300:
        kwargs = {"max_input_chars": 10, "max_output_bytes": 4}
        native_extra = kwargs
    elif fmt == "hex" and value == "68656c6c6f":
        native_extra = {"max_output_bytes": 2}
        kwargs = {"max_output_bytes": 2}
    _same(_py_decode(value, fmt, **kwargs), _native("decode", input=value, format=fmt, **native_extra))


def test_decode_truncates_multibyte():
    cfg = {"max_output_bytes": 1}
    _same(
        _py_decode("é", "unicode_escape", **cfg),
        _native("decode", input="é", format="unicode_escape", **cfg),
    )


@pytest.mark.parametrize(
    "kwargs",
    [
        {"algorithms": "sha256"},
        {"algorithms": "all"},
        {"algorithms": ["sha256", "md5", "sha256"]},
        {"algorithms": "sha3_256,blake2b,blake2s"},
        {"algorithms": "SHA256"},
        {"algorithms": "SHA-256"},
        {"algorithms": ""},
        {"encoding": "base64", "algorithms": "sha256"},
        {"encoding": "hex", "algorithms": "md5", "output_format": "base64"},
        {"encoding": "hex", "algorithms": "sha256"},
        {"encoding": "ascii"},
        {"encoding": "latin-1"},
        {"encoding": "utf8"},
        {"encoding": "nope"},
        {"output_format": "b64"},
        {"output_format": "nope"},
        {"algorithms": "sha224,sha384,sha3_224,sha3_384,sha3_512,sha1"},
    ],
)
@pytest.mark.parametrize("value", ["hello", "", "héllo", "é", "0x6869", "!!!", "Y", "zz", "abc"])
def test_hash_matches(value, kwargs):
    py = hash_dict(hash_input(value, **kwargs))
    native = _native("hash", input=value, **kwargs)
    _same(py, native)


def test_hash_input_cap():
    py = hash_dict(hash_input("ab", config=UtilConfig(max_input_chars=1)))
    native = _native("hash", input="ab", max_input_chars=1)
    _same(py, native)


def test_jwt_matches():
    now = 1_700_000_000
    token = _token(
        {"alg": "HS256", "typ": "JWT", "kid": "k1"},
        {"sub": "user", "exp": now + 3600, "iat": now, "role": "admin"},
    )
    py = jwt_inspect_dict(jwt_inspect(token, now=float(now), include_claims=True))
    native = _native("jwt_inspect", input=token, include_claims=True, now=now)
    _same(py, native)

    bearer = jwt_inspect_dict(jwt_inspect(f"Bearer {token}", include_claims=True, now=float(now)))
    _same(bearer, _native("jwt_inspect", input=f"Bearer {token}", include_claims=True, now=float(now)))

    expired = _token({"alg": "HS256"}, {"exp": now - 10, "nbf": now + 100})
    py = jwt_inspect_dict(jwt_inspect(expired, now=float(now)))
    _same(py, _native("jwt_inspect", input=expired, now=now))

    plain = _token({"alg": "HS256", "typ": "JWT"}, {"sub": "a"})
    _same(jwt_decode_dict(jwt_decode(plain)), _native("jwt_decode", input=plain))
    _same(
        jwt_decode_dict(jwt_decode(plain, verify=True, secret="secret", include_signature=True)),
        _native("jwt_decode", input=plain, verify=True, secret="secret", include_signature=True),
    )
    _same(
        jwt_decode_dict(jwt_decode(plain, verify=True, secret="wrong")),
        _native("jwt_decode", input=plain, verify=True, secret="wrong"),
    )
    _same(
        jwt_decode_dict(jwt_decode(plain, verify=True)),
        _native("jwt_decode", input=plain, verify=True, secret=None),
    )
    _same(jwt_decode_dict(jwt_decode("not-a-jwt")), _native("jwt_decode", input="not-a-jwt"))
    unsigned = plain.rsplit(".", 1)[0]
    _same(
        jwt_decode_dict(jwt_decode(unsigned, verify=True, secret="secret")),
        _native("jwt_decode", input=unsigned, verify=True, secret="secret"),
    )
    none = _token({"alg": "none", "typ": "JWT"}, {"sub": "a"})
    _same(
        jwt_decode_dict(jwt_decode(none, verify=True, secret="secret")),
        _native("jwt_decode", input=none, verify=True, secret="secret"),
    )
    for alg in ("HS384", "HS512"):
        tok = _token({"alg": alg, "typ": "JWT"}, {"sub": "a"}, alg=alg)
        _same(
            jwt_decode_dict(jwt_decode(tok, verify=True, secret="secret")),
            _native("jwt_decode", input=tok, verify=True, secret="secret"),
        )


def test_jwt_input_cap():
    token = _token({"alg": "HS256"}, {"a": 1})
    py = jwt_inspect_dict(jwt_inspect(token, config=UtilConfig(max_input_chars=5)))
    _same(py, _native("jwt_inspect", input=token, max_input_chars=5))


@pytest.mark.asyncio
async def test_tool_html_matches_python():
    from hirarautil.tools import Toolset

    value = "a &amp; b &lt;c&gt; &#65; &nbsp;"
    rust = await Toolset(UtilConfig()).decode(input=value, format="html")
    _same(_py_decode(value, "html"), rust)


def test_decode_fuzz_matches_python():
    rng = random.Random(0)
    alphabet = list("abcABC0123%&+=/\\nuxUN{}-_ \t<>;&#")
    for _ in range(80):
        value = "".join(rng.choice(alphabet) for _ in range(rng.randint(0, 24)))
        for fmt in ("auto", "base64", "hex", "url", "html", "unicode_escape"):
            _same(_py_decode(value, fmt), _native("decode", input=value, format=fmt))
