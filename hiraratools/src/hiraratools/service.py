"""HTTP front for the Rust scenario tools."""

from __future__ import annotations

from fastapi import FastAPI
from fastapi.responses import JSONResponse

from .tools import TOOL_NAMES, call_tool, tool_schemas

app = FastAPI(title="hiraratools", version="0.1.0")


@app.get("/health")
def health() -> dict:
    return {"status": "ok"}


@app.get("/schemas")
def schemas() -> dict:
    return {"tools": tool_schemas()}


@app.post("/{name}")
def invoke(name: str, body: dict) -> JSONResponse:
    if name not in TOOL_NAMES:
        return JSONResponse({"error": f"unknown tool: {name}"}, status_code=404)
    return JSONResponse(call_tool(name, body))
