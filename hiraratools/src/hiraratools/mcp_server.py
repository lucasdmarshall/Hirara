"""MCP front for the scenario tools. The hub MCP also advertises them."""

from __future__ import annotations

import json

from mcp.server.lowlevel import Server
from mcp.server.stdio import stdio_server
from mcp import types

from .tools import TOOL_NAMES, call_tool, tool_schemas

server = Server("hiraratools")
_SCHEMAS = {item["name"]: item for item in tool_schemas()}


@server.list_tools()
async def list_tools() -> list[types.Tool]:
    return [
        types.Tool(
            name=item["name"],
            description=item["description"],
            inputSchema=item["input_schema"],
        )
        for item in tool_schemas()
    ]


@server.call_tool()
async def call(name: str, arguments: dict) -> dict:
    if name not in TOOL_NAMES:
        return {"error": f"unknown tool: {name}"}
    return call_tool(name, arguments)


async def main() -> None:
    async with stdio_server() as (read, write):
        await server.run(read, write, server.create_initialization_options())


if __name__ == "__main__":
    import asyncio

    asyncio.run(main())
