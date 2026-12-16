import pytest

from hiraratools.tools import TOOL_NAMES, call_tool, tool_schemas


def test_schemas_cover_the_registered_names():
    assert [item["name"] for item in tool_schemas()] == list(TOOL_NAMES)


def test_language_and_diff_round_trip():
    pytest.importorskip("hirara_tools")
    zawgyi = call_tool("language_normalize", {"text": "\u1031\u1019"})
    assert zawgyi["script"] == "zawgyi"
    assert zawgyi["text"] == "\u1019\u1031"
    diff = call_tool("text_diff", {"a": "Pay within ten days.", "b": "Pay within thirty days.", "granularity": "sentence"})
    assert diff["error"] is None
    assert diff["similarity"] < 100
    posted = call_tool("invoice_post_accounting", {"matches": [], "dry_run": True})
    assert posted["status"] == "draft"
