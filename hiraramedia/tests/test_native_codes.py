"""QR and linear barcode round trips through the Rust codecs."""

from __future__ import annotations

import json

import pytest

from hiraramedia.barcodes import read
from hiraramedia.config import MediaConfig
from hiraramedia.tools import Toolset


@pytest.fixture
def ts():
    return Toolset(MediaConfig())


def _native():
    pytest.importorskip("hirara_native")


async def test_qr_round_trip_without_zbar(ts, tmp_path):
    _native()
    out = tmp_path / "q.png"
    generated = await ts.qr_generate(data="https://example.com/hello?x=1", output_path=str(out))
    assert generated["error"] is None and generated["kind"] == "url"
    found = read(None, path=str(out))
    assert found["count"] == 1
    assert found["codes"][0]["data"] == "https://example.com/hello?x=1"
    assert found["codes"][0]["type"] == "QRCODE"


def test_code128_round_trip(tmp_path):
    native = pytest.importorskip("hirara_native")
    path = tmp_path / "code.png"
    result = json.loads(native.run(json.dumps({
        "action": "barcode_generate",
        "format": "CODE128",
        "data": "ABC-123",
        "path": str(path),
    })))
    assert result.get("error") is None
    found = read(None, path=str(path))
    assert found["count"] == 1
    assert found["codes"][0]["data"] == "ABC-123"
