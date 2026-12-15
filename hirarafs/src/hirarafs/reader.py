"""Read a file from an allowlisted path.

Resolves the path, enforces CFS_ROOTS (or allow_any_path), caps bytes, and
returns text or base64 content in a structured result.
"""

from __future__ import annotations

import base64
import mimetypes
from dataclasses import dataclass

from .config import FsConfig
from .paths import PathError, resolve_existing_file

_TEXT_ENCODINGS = frozenset({"utf-8", "utf8", "ascii", "latin-1", "latin1", "cp1252"})
_BINARY_ENCODINGS = frozenset({"base64", "b64"})
_AUTO = frozenset({"auto", ""})


class ReadError(ValueError):
    """Caller-facing file_read validation / access failure."""


@dataclass
class ReadResult:
    path: str | None = None
    resolved_path: str | None = None
    content: str | None = None
    encoding: str | None = None
    size: int | None = None
    bytes_read: int | None = None
    offset: int = 0
    truncated: bool = False
    content_type: str | None = None
    is_binary: bool | None = None
    error: str | None = None


def result_to_dict(result: ReadResult) -> dict:
    return {
        "path": result.path,
        "resolved_path": result.resolved_path,
        "content": result.content,
        "encoding": result.encoding,
        "size": result.size,
        "bytes_read": result.bytes_read,
        "offset": result.offset,
        "truncated": result.truncated,
        "content_type": result.content_type,
        "is_binary": result.is_binary,
        "error": result.error,
    }


def _normalize_encoding(raw: str | None, default: str) -> str:
    value = (raw if raw is not None else default or "auto").strip().lower()
    if value in {"utf8"}:
        return "utf-8"
    if value in {"latin1"}:
        return "latin-1"
    if value in {"b64"}:
        return "base64"
    return value


def resolve_path(path: str, *, config: FsConfig):
    """Expand, resolve, and gate ``path`` against configured roots."""
    try:
        return resolve_existing_file(path, config=config)
    except PathError as exc:
        raise ReadError(str(exc)) from exc


def _native_read(resolved, *, offset: int, cap: int, encoding: str) -> dict | None:
    try:
        from hirara_native import run
    except ImportError:
        return None
    try:
        import json
        result = json.loads(run(json.dumps({
            "action": "file_read",
            "path": str(resolved),
            "offset": offset,
            "cap": cap,
            "encoding": encoding,
        })))
    except (TypeError, ValueError, RuntimeError):
        return None
    if not isinstance(result, dict) or result.get("fallback"):
        return None
    return result


def file_read(
    path: str,
    *,
    encoding: str | None = None,
    max_bytes: int | None = None,
    offset: int = 0,
    config: FsConfig | None = None,
) -> ReadResult:
    """Read bytes from ``path`` and return a structured result."""
    cfg = config or FsConfig()
    requested = (path or "").strip() or None

    try:
        resolved = resolve_path(path, config=cfg)
    except ReadError as exc:
        return ReadResult(path=requested, error=str(exc))

    if offset < 0:
        return ReadResult(
            path=requested,
            resolved_path=str(resolved),
            error="offset must be >= 0",
        )

    cap = cfg.max_bytes if max_bytes is None else min(cfg.max_bytes, int(max_bytes))
    if cap <= 0:
        return ReadResult(
            path=requested,
            resolved_path=str(resolved),
            error="max_bytes must be > 0",
        )

    enc = _normalize_encoding(encoding, cfg.default_encoding)
    if enc not in _AUTO | _TEXT_ENCODINGS | _BINARY_ENCODINGS:
        return ReadResult(
            path=requested,
            resolved_path=str(resolved),
            error=(
                f"unsupported encoding: {encoding!r} "
                "(use auto, utf-8, ascii, latin-1, or base64)"
            ),
        )

    native = _native_read(resolved, offset=offset, cap=cap, encoding=enc)
    if native is not None:
        ctype, _ = mimetypes.guess_type(str(resolved))
        if native.get("error") and native.get("content") is None and "decode failed" not in str(native.get("error")):
            return ReadResult(
                path=requested, resolved_path=str(resolved), size=native.get("size"),
                offset=offset, error=native["error"],
            )
        content_type = ctype
        if enc in _AUTO:
            content_type = ctype or ("text/plain" if native.get("encoding") == "utf-8" else "application/octet-stream")
        elif enc not in _BINARY_ENCODINGS:
            content_type = ctype or "text/plain"
        return ReadResult(
            path=requested,
            resolved_path=str(resolved),
            content=native.get("content"),
            encoding=native.get("encoding"),
            size=native.get("size"),
            bytes_read=native.get("bytes_read"),
            offset=offset,
            truncated=bool(native.get("truncated")),
            content_type=content_type,
            is_binary=native.get("is_binary"),
            error=native.get("error"),
        )

    try:
        size = resolved.stat().st_size
    except OSError as exc:
        return ReadResult(
            path=requested,
            resolved_path=str(resolved),
            error=f"stat failed: {exc}",
        )

    try:
        with resolved.open("rb") as fh:
            if offset:
                fh.seek(offset)
            # Read one extra byte to detect truncation without a second pass.
            chunk = fh.read(cap + 1)
    except OSError as exc:
        return ReadResult(
            path=requested,
            resolved_path=str(resolved),
            size=size,
            offset=offset,
            error=f"read failed: {exc}",
        )

    truncated = len(chunk) > cap
    data = chunk[:cap]
    ctype, _ = mimetypes.guess_type(str(resolved))
    content_type = ctype

    if enc in _BINARY_ENCODINGS:
        return ReadResult(
            path=requested,
            resolved_path=str(resolved),
            content=base64.b64encode(data).decode("ascii"),
            encoding="base64",
            size=size,
            bytes_read=len(data),
            offset=offset,
            truncated=truncated,
            content_type=content_type,
            is_binary=True,
        )

    if enc in _AUTO:
        try:
            text = data.decode("utf-8")
            return ReadResult(
                path=requested,
                resolved_path=str(resolved),
                content=text,
                encoding="utf-8",
                size=size,
                bytes_read=len(data),
                offset=offset,
                truncated=truncated,
                content_type=content_type or "text/plain",
                is_binary=False,
            )
        except UnicodeDecodeError:
            return ReadResult(
                path=requested,
                resolved_path=str(resolved),
                content=base64.b64encode(data).decode("ascii"),
                encoding="base64",
                size=size,
                bytes_read=len(data),
                offset=offset,
                truncated=truncated,
                content_type=content_type or "application/octet-stream",
                is_binary=True,
            )

    # Explicit text encoding.
    codec = "utf-8" if enc == "utf-8" else enc
    try:
        text = data.decode(codec)
    except UnicodeDecodeError as exc:
        return ReadResult(
            path=requested,
            resolved_path=str(resolved),
            size=size,
            bytes_read=len(data),
            offset=offset,
            truncated=truncated,
            content_type=content_type,
            is_binary=True,
            error=f"decode failed as {codec}: {exc}; retry with encoding=base64",
        )

    return ReadResult(
        path=requested,
        resolved_path=str(resolved),
        content=text,
        encoding=codec,
        size=size,
        bytes_read=len(data),
        offset=offset,
        truncated=truncated,
        content_type=content_type or "text/plain",
        is_binary=False,
    )


__all__ = [
    "ReadError",
    "ReadResult",
    "file_read",
    "resolve_path",
    "result_to_dict",
]
