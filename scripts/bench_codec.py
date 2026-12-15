#!/usr/bin/env python3
"""Time the Python codecs against the Rust wheel on the same inputs.

Records one JSON file. Install hirara-native first; without it only the
Python column is filled.
"""

from __future__ import annotations

import json
import statistics
import time
from pathlib import Path

from hirarautil.decode import decode
from hirarautil.hashing import hash_input
from hirarautil.jwt import jwt_inspect

try:
    import hirara_native
except ImportError:
    hirara_native = None

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "docs" / "benchmarks" / "codec-phase1.json"


def _native(action: str, payload: str, **kwargs) -> None:
    hirara_native.codec_call(action, payload, json.dumps(kwargs))


def median_ns(fn, repeats: int, warmup: int = 3) -> int:
    for _ in range(warmup):
        fn()
    samples = []
    for _ in range(repeats):
        start = time.perf_counter_ns()
        fn()
        samples.append(time.perf_counter_ns() - start)
    return int(statistics.median(samples))


def main() -> None:
    token_header = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9"
    token_payload = "eyJzdWIiOiJ1c2VyIiwiZXhwIjoxNzAwMDAzNjAwfQ"
    token = f"{token_header}.{token_payload}.c2ln"
    html = "&amp;&lt;&gt;&#65;" * 20_000
    escaped = r"\u0041\n" * 50_000
    cases = []

    def add(name: str, nbytes: int, py, rust, repeats: int) -> None:
        py_ns = median_ns(py, repeats)
        rust_ns = median_ns(rust, repeats) if hirara_native is not None else None
        cases.append({
            "name": name,
            "input_bytes": nbytes,
            "python_ns": py_ns,
            "rust_ns": rust_ns,
            "rust_over_python": None if rust_ns is None else round(py_ns / rust_ns, 3),
        })

    for size in (32, 1024, 100_000, 1_000_000):
        text = "a" * size
        add(
            f"hash_sha256_{size}",
            size,
            lambda text=text: hash_input(text, algorithms="sha256"),
            lambda text=text: _native("hash", text, algorithms="sha256"),
            20 if size < 1_000_000 else 7,
        )
        payload = ("abcd" * ((size // 4) + 1))[: size - (size % 4)]
        add(
            f"decode_base64_{len(payload)}",
            len(payload),
            lambda payload=payload: decode(payload, format="base64"),
            lambda payload=payload: _native("decode", payload, format="base64"),
            20 if len(payload) < 1_000_000 else 7,
        )

    add(
        "decode_html_entities",
        len(html),
        lambda: decode(html, format="html"),
        lambda: _native("decode", html, format="html"),
        15,
    )
    add(
        "decode_unicode_escape",
        len(escaped),
        lambda: decode(escaped, format="unicode_escape"),
        lambda: _native("decode", escaped, format="unicode_escape"),
        15,
    )
    add(
        "jwt_inspect",
        len(token),
        lambda: jwt_inspect(token, now=1_700_000_000.0),
        lambda: _native("jwt_inspect", token, now=1_700_000_000),
        50,
    )

    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps({
        "note": "Median of a warm process on one x86_64 core. Rust times call codec_call (bulk string passed directly, small options JSON). python_ns is the Python function. rust_over_python is python_ns/rust_ns, so above 1.0 is a Rust win. The tool enables Rust only for decode format=html; the other rows are measured and left on Python because the C codecs are faster.",
        "native": hirara_native is not None,
        "cases": cases,
    }, indent=2) + "\n")
    print(OUT)
    for case in cases:
        print(f"{case['name']:28} py {case['python_ns']/1e6:8.3f} ms  rust {None if case['rust_ns'] is None else round(case['rust_ns']/1e6, 3)} ms  x{case['rust_over_python']}")


if __name__ == "__main__":
    main()
