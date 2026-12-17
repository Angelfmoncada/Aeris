"""Aeris MCP server (stdio). A thin bridge to the running engine with the `control` role.

Every tool goes through the engine, so MCP requests use the same permissions, safety engine and
confirmations as the desktop app. MCP clients can never approve confirmations or grant Control
mode: only the person at the Aeris Desktop window can.
"""

from __future__ import annotations

import asyncio
import base64
import json
from typing import Any

from mcp.server.mcpserver import Image, MCPServer
from mcp.server.mcpserver.exceptions import ToolError

from aeris_engine.client import EngineClient
from aeris_engine.config.paths import default_paths
from aeris_engine.protocol.rpc import RpcError
from aeris_engine.server.auth import read_control_file

TERMINAL = ("completed", "failed", "cancelled", "waiting_user")


class Bridge:
    def __init__(self) -> None:
        self.client: EngineClient | None = None
        self._lock = asyncio.Lock()

    async def get(self) -> EngineClient:
        async with self._lock:
            if self.client is not None and self.client.connected:
                return self.client
            path = default_paths().control_file
            try:
                info = read_control_file(path)
            except (OSError, ValueError) as exc:
                raise ToolError("Aeris is not running (start Aeris Desktop first)") from exc
            client = EngineClient(
                f"ws://127.0.0.1:{info['port']}{info.get('path', '/aeris/v1')}",
                "control",
                info["token"],
                name="aeris-mcp",
            )
            try:
                await client.connect()
            except (OSError, RpcError, TimeoutError) as exc:
                raise ToolError(f"could not connect to Aeris: {exc}") from exc
            self.client = client
            return client

    async def call(self, method: str, params: dict[str, Any] | None = None, timeout: float = 120.0) -> Any:
        client = await self.get()
        try:
            return await client.request(method, params or {}, timeout=timeout)
        except RpcError as exc:
            raise ToolError(exc.message) from exc


bridge = Bridge()
mcp = MCPServer("Aeris")


def _dump(value: Any) -> str:
    return json.dumps(value, ensure_ascii=False, indent=1)


@mcp.tool()
async def aeris_status() -> str:
    """Aeris status: whether the desktop app is connected, the active task and the foreground window."""
    return _dump(await bridge.call("session.status"))


@mcp.tool()
async def aeris_start_task(text: str, mode: str = "background") -> str:
    """Ask Aeris to do something on this computer.

    mode: guide (only explains), preview (plans without acting), background (acts through accessibility,
    the user keeps mouse and keyboard) or control (needs the user's authorization in Aeris Desktop).
    Risky steps always ask the person at the computer for confirmation.
    """
    if mode not in ("guide", "preview", "background", "control"):
        raise ToolError("mode must be guide, preview, background or control")
    result = await bridge.call("task.start", {"text": text, "mode": mode, "source": "mcp"})
    return _dump(result)


@mcp.tool()
async def aeris_get_task(task_id: str) -> str:
    """State, plan and result of a task."""
    return _dump(await bridge.call("task.get", {"task_id": task_id}))


@mcp.tool()
async def aeris_wait_task(task_id: str, timeout_s: int = 120) -> str:
    """Wait until a task finishes (or needs the user) and return its summary."""
    deadline = asyncio.get_running_loop().time() + max(1, min(timeout_s, 600))
    while True:
        summary = await bridge.call("task.get", {"task_id": task_id})
        if summary.get("state") in TERMINAL or asyncio.get_running_loop().time() > deadline:
            return _dump(summary)
        await asyncio.sleep(0.5)


@mcp.tool()
async def aeris_list_tasks(limit: int = 20) -> str:
    """Recent tasks, newest first."""
    return _dump(await bridge.call("task.list", {"limit": max(1, min(limit, 500))}))


@mcp.tool()
async def aeris_cancel_task(task_id: str = "") -> str:
    """Cancel a task (or the active one when task_id is empty)."""
    params: dict[str, Any] = {"reason": "cancelled by an MCP client"}
    if task_id:
        params["task_id"] = task_id
    return _dump(await bridge.call("task.cancel", params))


@mcp.tool()
async def aeris_capture_screen(max_edge: int = 1280) -> Image:
    """Screenshot of the user's screen (only if the user allowed screen access for MCP in Aeris settings)."""
    result = await bridge.call("screen.capture", {"max_edge": max(256, min(max_edge, 2560))})
    fmt = "png" if result["media_type"] == "image/png" else "jpeg"
    return Image(data=base64.b64decode(result["data_base64"]), format=fmt)


@mcp.tool()
async def aeris_list_elements(max_nodes: int = 300) -> str:
    """UI elements of the foreground window (ids like e12 can be used with aeris_execute_action)."""
    snapshot = await bridge.call("screen.elements", {"max_nodes": max(10, min(max_nodes, 2000))})
    lines = [f"snapshot {snapshot['snapshot_id']} window: {(snapshot.get('window') or {}).get('title', '')!r}"]
    for el in snapshot.get("elements", []):
        flags = [k for k in ("focused", "checked", "selected", "expanded", "password") if el.get(k)]
        if not el.get("enabled", True):
            flags.append("disabled")
        lines.append(f"{el['id']} {el['role']} {el.get('name', '')!r}" + (f" ({','.join(flags)})" if flags else ""))
    return "\n".join(lines)


@mcp.tool()
async def aeris_execute_action(action: dict[str, Any], mode: str = "background", reason: str = "") -> str:
    """Run one action, e.g. {"op":"invoke","target":"e12"} or {"op":"type","text":"hi"}.

    Element ids refer to the last aeris_list_elements call; "at":[x,y] refers to the last screenshot.
    Only works if the user allowed MCP actions in Aeris settings; risky actions need their confirmation.
    """
    if mode not in ("background", "control"):
        raise ToolError("mode must be background or control")
    return _dump(await bridge.call("action.execute", {"action": action, "mode": mode, "reason": reason[:300]}))


@mcp.tool()
async def aeris_describe_screen(question: str = "") -> str:
    """Describe what is on the screen or answer a question about it."""
    result = await bridge.call("screen.describe", {"question": question[:1000]})
    return str(result.get("text", ""))


@mcp.tool()
async def aeris_telemetry() -> str:
    """Latency percentiles (p50/p95) and engine resource usage."""
    return _dump(await bridge.call("telemetry.summary"))


def run() -> None:
    mcp.run()
