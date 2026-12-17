"""Loopback WebSocket server: origin/host checks, mutual HMAC handshake, then JSON-RPC per connection."""

from __future__ import annotations

import asyncio
import json
import logging
from http import HTTPStatus
from typing import TYPE_CHECKING, Any

from websockets.asyncio.server import Server, ServerConnection, serve
from websockets.http11 import Request, Response

from aeris_engine import __version__
from aeris_engine.protocol import media
from aeris_engine.protocol.rpc import INVALID_PARAMS, INVALID_REQUEST, UNAUTHORIZED, RpcPeer
from aeris_engine.protocol.schema import PROTOCOL_VERSION, first_error, methods
from aeris_engine.server.auth import AuthThrottle, Tokens, client_proof, engine_proof, new_nonce, proofs_match
from aeris_engine.util.ids import new_id

if TYPE_CHECKING:
    from aeris_engine.app import EngineApp

log = logging.getLogger(__name__)

PATH = "/aeris/v1"
HELLO_TIMEOUT_S = 5.0
_LOOPBACK_HOSTS = ("127.0.0.1", "localhost", "[::1]", "::1")
CLOSE_POLICY = 1008


def _host_ok(value: str) -> bool:
    host = value.strip().lower()
    if host.startswith("["):
        host = host[: host.find("]") + 1]
    else:
        host = host.rsplit(":", 1)[0] if host.count(":") == 1 else host
    return host in _LOOPBACK_HOSTS


class EngineServer:
    def __init__(self, app: EngineApp, tokens: Tokens, port: int = 0) -> None:
        self.app = app
        self.tokens = tokens
        self.port = port
        self.throttle = AuthThrottle()
        self._server: Server | None = None

    async def start(self) -> int:
        self._server = await serve(
            self._handle,
            "127.0.0.1",
            self.port,
            origins=[None],  # browsers always send Origin: refuse them (cross-site WebSocket hijacking)
            process_request=self._check_request,
            compression=None,
            max_size=media.MAX_FRAME_BYTES + 65536,
            max_queue=64,
            ping_interval=20,
            ping_timeout=20,
            server_header=None,
        )
        sockets = list(self._server.sockets)
        self.port = int(sockets[0].getsockname()[1])
        log.info("listening on 127.0.0.1:%d%s", self.port, PATH)
        return self.port

    async def close(self) -> None:
        if self._server is not None:
            self._server.close()
            await self._server.wait_closed()

    def _check_request(self, connection: ServerConnection, request: Request) -> Response | None:
        if request.path != PATH:
            return connection.respond(HTTPStatus.NOT_FOUND, "not found\n")
        if not _host_ok(request.headers.get("Host", "")):
            return connection.respond(HTTPStatus.FORBIDDEN, "forbidden\n")
        return None

    async def _send(self, connection: ServerConnection, obj: dict[str, Any]) -> None:
        await connection.send(json.dumps(obj, separators=(",", ":")))

    async def _handshake(self, connection: ServerConnection) -> tuple[str, dict[str, Any], str] | None:
        """Returns (role, hello params, session id) or None after rejecting the client."""
        nonce = new_nonce()
        await self._send(
            connection,
            {
                "jsonrpc": "2.0",
                "method": "auth.challenge",
                "params": {
                    "nonce": nonce,
                    "engine_version": __version__,
                    "protocol": {"min": PROTOCOL_VERSION, "max": PROTOCOL_VERSION},
                },
            },
        )
        try:
            async with asyncio.timeout(HELLO_TIMEOUT_S):
                raw = await connection.recv()
        except Exception:  # timeout, disconnect or protocol error before hello
            return None
        req_id: Any = None
        try:
            msg = json.loads(raw) if isinstance(raw, str) else None
            if not isinstance(msg, dict) or msg.get("method") != "session.hello" or "id" not in msg:
                raise ValueError("expected session.hello")
            req_id = msg["id"]
            params = msg.get("params")
            problem = first_error(methods()["session.hello"].params, params)
            if problem:
                await self._reject(connection, req_id, INVALID_PARAMS, f"invalid hello: {problem}")
                return None
        except ValueError:
            await self._reject(connection, req_id, INVALID_REQUEST, "expected session.hello")
            return None
        assert isinstance(params, dict)
        role = params["role"]
        token = self.tokens.for_role(role)
        delay = self.throttle.delay()
        if delay:
            await asyncio.sleep(delay)
        if token is None or not proofs_match(client_proof(token, role, nonce), params["proof"]):
            self.throttle.failed()
            log.warning("rejected %s client: bad proof", role)
            await self._reject(connection, req_id, UNAUTHORIZED, "authentication failed")
            return None
        if params["protocol"] != PROTOCOL_VERSION:
            await self._reject(connection, req_id, INVALID_PARAMS, f"protocol {params['protocol']} not supported")
            return None
        session_id = new_id("s")
        result = {
            "session_id": session_id,
            "engine_version": __version__,
            "proof": engine_proof(token, role, nonce),
            "capabilities": self.app.engine_capabilities(),
            "default_mode": self.app.settings.current.agent.default_mode,
        }
        await self._send(connection, {"jsonrpc": "2.0", "id": req_id, "result": result})
        return role, params, session_id

    async def _reject(self, connection: ServerConnection, req_id: Any, code: int, message: str) -> None:
        try:
            await self._send(connection, {"jsonrpc": "2.0", "id": req_id, "error": {"code": code, "message": message}})
            await connection.close(CLOSE_POLICY, "authentication failed")
        except Exception as exc:
            log.debug("could not send the rejection: %s", type(exc).__name__)

    async def _handle(self, connection: ServerConnection) -> None:
        accepted = await self._handshake(connection)
        if accepted is None:
            return
        role, hello, session_id = accepted
        peer = RpcPeer(connection, side="engine", role=role, strict_outbound=self.app.strict_outbound)
        await self.app.attach(peer, role, hello, session_id)
        try:
            await peer.run()
        finally:
            await self.app.detach(peer)
