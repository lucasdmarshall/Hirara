"""Rust log scan matches the Python scanner, including the root gate."""

from __future__ import annotations

import hiraraops.logs as logs
from hiraraops.config import OpsConfig


def _python(fn):
    real = logs._native_log_scan
    logs._native_log_scan = lambda *args, **kwargs: None
    try:
        return fn()
    finally:
        logs._native_log_scan = real


def test_log_scan_matches_python(tmp_path):
    f = tmp_path / "app.log"
    f.write_text(
        "INFO ok\nERROR boom timeout\nWARN slow\nERROR other\n" + "\n".join(f"line {i}" for i in range(100)),
        encoding="utf-8",
    )
    cfg = OpsConfig(allow_any_path=True)

    def calls():
        return [
            logs.application_logs(path=str(f), lines=3, config=cfg),
            logs.application_logs(path=str(f), lines=2, from_end=False, config=cfg),
            logs.application_logs(path=str(f), level="ERROR", pattern="timeout", config=cfg),
            logs.application_logs(path=str(f), pattern="(?=ERROR)", config=cfg),
        ]

    rust, py = calls(), _python(calls)
    for left, right in zip(rust, py, strict=True):
        assert left == right
