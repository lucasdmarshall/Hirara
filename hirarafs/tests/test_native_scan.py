"""Rust file_search / file_list match the Python walk on the same tree."""

from __future__ import annotations

import hirarafs.search as search
from hirarafs.config import FsConfig


def _python(fn):
    real = search._native_run
    search._native_run = lambda *args, **kwargs: None
    try:
        return fn()
    finally:
        search._native_run = real


def test_search_and_list_match_python(tmp_path):
    src = tmp_path / "src"
    src.mkdir()
    (src / "app.py").write_text("def main():\n    return 1\n\nprint(main())\n")
    (src / "util.py").write_text("X = 1\nY = 2\nX = 3\n")
    (tmp_path / "README.md").write_text("# Demo\nTODO: write docs\n")
    (tmp_path / "node_modules").mkdir()
    (tmp_path / "node_modules" / "dep.js").write_text("TODO hidden in deps\n")
    (tmp_path / ".hidden").write_text("TODO secret\n")
    (tmp_path / "blob.bin").write_bytes(b"\0\1TODO\2")
    cfg = FsConfig(roots=(str(tmp_path),), allow_any_path=False)

    def search_calls():
        return [
            search.file_search("todo", config=cfg),
            search.file_search("todo", include_hidden=True, config=cfg),
            search.file_search("X = ", glob="*.py", context=1, regex=False, config=cfg),
            search.file_search("main", path=str(src / "app.py"), config=cfg),
            search.file_search("(?=todo)", config=cfg),
        ]

    def list_calls():
        return [
            search.file_list(None, config=cfg),
            search.file_list(None, recursive=True, pattern="*.py", config=cfg),
            search.file_list(None, recursive=True, config=cfg),
        ]

    rust_search, py_search = search_calls(), _python(search_calls)
    rust_list, py_list = list_calls(), _python(list_calls)
    assert rust_search == py_search
    assert rust_list == py_list
