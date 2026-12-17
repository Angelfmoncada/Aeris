"""Python client for the engine protocol (used by the MCP bridge, the CLI and integration tests)."""

from __future__ import annotations

import asyncio
import json
import platform as _platform
from contextlib import suppress
from typing import Any

from websockets.asyncio.client import ClientConnection, connect

from aeris_engine import __version__
from aeris_engine.protocol import media
from aeris_engine.protocol.rpc import (
    UNAUTHORIZED,
    BinaryHandler,
    NotificationHandler,
    RequestHandler,
    RpcError,
    RpcPeer,
)
from aeris_engine.protocol.schema import PROTOCOL_VERSION
from aeris_engine.server.auth import client_proof, engine_proof, proofs_match


def _platform_name() -> str:
    system = _platform.system().lower()
    return {"windows": "windows", "darwin": "macos"}.get(system, "linux")


class EngineClient:
    def __init__(
        self,
        url: str,
        role: str,
        token: str,
        *,
        name: str = "aeris-client",
        capabilities: list[str] | None = None,
        displays: list[dict[str, Any]] | None = None,
    ) -> None:
        self.url = url
        self.role = role
        self.token = token
        self.name = name
        self.capabilities = capabilities or []
        self.displays = displays or []
        self.ws: ClientConnection | None = None
        self.peer: RpcPeer | None = None
        # Set these before connect() so no early message is missed.
        self.on_request: RequestHandler | None = None
        self.on_notification: NotificationHandler | None = None
        self.on_binary: BinaryHandler | None = None
        self.hello: dict[str, Any] = {}
        self._runner: asyncio.Task[None] | None = None

    async def connect(self, timeout: float = 10.0) -> dict[str, Any]:
        async with asyncio.timeout(timeout):
            ws = await connect(self.url, max_size=media.MAX_FRAME_BYTES + 65536, compression=None)
            challenge = json.loads(await ws.recv())
            if challenge.get("method") != "auth.challenge":
                await ws.close()
                raise RpcError(UNAUTHORIZED, "engine did not send an auth challenge")
            nonce = str(challenge["params"]["nonce"])
            params: dict[str, Any] = {
                "protocol": PROTOCOL_VERSION,
                "role": self.role,
                "client": {"name": self.name, "version": __version__, "platform": _platform_name()},
                "proof": client_proof(self.token, self.role, nonce),
                "capabilities": self.capabilities,
            }
            if self.displays:
                params["displays"] = self.displays
            await ws.send(json.dumps({"jsonrpc": "2.0", "id": 0, "method": "session.hello", "params": params}))
            reply = json.loads(await ws.recv())
        if "error" in reply:
            await ws.close()
            raise RpcError(int(reply["error"]["code"]), str(reply["error"]["message"]))
        result: dict[str, Any] = reply["result"]
        if not proofs_match(engine_proof(self.token, self.role, nonce), str(result.get("proof", ""))):
            await ws.close()
            raise RpcError(UNAUTHORIZED, "engine failed to prove its identity")
        self.ws = ws
        self.hello = result
        peer = RpcPeer(ws, side="client", role=self.role)
        peer.on_request = self.on_request
        peer.on_notification = self.on_notification
        peer.on_binary = self.on_binary
        self.peer = peer
        self._runner = asyncio.create_task(peer.run())
        return result

    async def request(self, method: str, params: dict[str, Any] | None = None, timeout: float = 60.0) -> Any:
        if self.peer is None:
            raise RpcError(-32008, "not connected")
        return await self.peer.request(method, params or {}, timeout=timeout)

    async def notify(self, method: str, params: dict[str, Any]) -> None:
        if self.peer is not None:
            await self.peer.notify(method, params)

    @property
    def connected(self) -> bool:
        return self.peer is not None and not self.peer.closed.is_set()

    async def close(self) -> None:
        if self.ws is not None:
            with suppress(Exception):
                await self.ws.close()
        if self._runner is not None:
            done, _ = await asyncio.wait({self._runner}, timeout=2.0)
            if not done:
                self._runner.cancel()
