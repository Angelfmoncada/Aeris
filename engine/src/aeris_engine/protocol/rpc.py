"""Bidirectional JSON-RPC 2.0 peer over a WebSocket, validated against the protocol schema."""

from __future__ import annotations

import asyncio
import contextlib
import itertools
import json
import logging
from collections.abc import Awaitable, Callable
from typing import Any, Protocol

from aeris_engine.protocol import media
from aeris_engine.protocol.schema import first_error, first_error_location, methods
from aeris_engine.util.redact import redact

log = logging.getLogger(__name__)

# JSON-RPC and Aeris application error codes (see x-error-codes in the schema).
PARSE_ERROR = -32700
INVALID_REQUEST = -32600
METHOD_NOT_FOUND = -32601
INVALID_PARAMS = -32602
INTERNAL_ERROR = -32603
UNAUTHORIZED = -32001
FORBIDDEN = -32002
BUSY = -32003
NOT_FOUND = -32004
SAFETY_BLOCKED = -32005
TIMEOUT = -32006
CANCELLED = -32007
UNAVAILABLE = -32008


class RpcError(Exception):
    def __init__(self, code: int, message: str, data: dict[str, Any] | None = None) -> None:
        super().__init__(message)
        self.code = code
        self.message = message
        self.data = data

    def to_json(self) -> dict[str, Any]:
        err: dict[str, Any] = {"code": self.code, "message": redact(self.message)[:2000]}
        if self.data:
            err["data"] = self.data
        return err


def _loggable(method: str, params: Any, problem: RpcError) -> str:
    """A log line for a rejected message: schema problems by location only, never by value."""
    spec = methods().get(method)
    if problem.code == INVALID_PARAMS and spec is not None and isinstance(params, dict):
        return f"invalid params at {first_error_location(spec.params, params)}"
    return problem.message[:200]


class Transport(Protocol):
    async def send(self, message: str | bytes) -> None: ...
    async def recv(self) -> str | bytes: ...
    async def close(self, code: int = 1000, reason: str = "") -> None: ...


RequestHandler = Callable[[str, dict[str, Any]], Awaitable[Any]]
NotificationHandler = Callable[[str, dict[str, Any]], Awaitable[None]]
BinaryHandler = Callable[[media.MediaFrame], None]


class RpcPeer:
    """One JSON-RPC connection. ``side`` is 'engine' or 'client' (who we are)."""

    def __init__(
        self,
        transport: Transport,
        *,
        side: str,
        role: str | None = None,
        strict_outbound: bool = False,
        max_inflight: int = 16,
    ) -> None:
        if side not in ("engine", "client"):
            raise ValueError("side must be 'engine' or 'client'")
        self._t = transport
        self.side = side
        self.role = role
        self.strict_outbound = strict_outbound
        self._ids = itertools.count(1)
        self._pending: dict[int | str, asyncio.Future[Any]] = {}
        self._pending_method: dict[int | str, str] = {}
        self._sem = asyncio.Semaphore(max_inflight)
        self._notify_q: asyncio.Queue[tuple[str, dict[str, Any]]] = asyncio.Queue(maxsize=256)
        self._tasks: set[asyncio.Task[Any]] = set()
        self._send_lock = asyncio.Lock()
        self.on_request: RequestHandler | None = None
        self.on_notification: NotificationHandler | None = None
        self.on_binary: BinaryHandler | None = None
        self.closed = asyncio.Event()

    # ------------------------------------------------------------------ sending
    async def _send_json(self, obj: dict[str, Any]) -> None:
        text = json.dumps(obj, separators=(",", ":"), ensure_ascii=False)
        async with self._send_lock:
            await self._t.send(text)

    async def send_binary(self, data: bytes) -> None:
        async with self._send_lock:
            await self._t.send(data)

    def _check_outbound(self, method: str, params: dict[str, Any]) -> None:
        if not self.strict_outbound:
            return
        spec = methods().get(method)
        if spec is None:
            raise RpcError(METHOD_NOT_FOUND, f"unknown outbound method {method}")
        err = first_error(spec.params, params)
        if err:
            raise RpcError(INVALID_PARAMS, f"outbound {method} params invalid: {err}")

    async def notify(self, method: str, params: dict[str, Any]) -> None:
        self._check_outbound(method, params)
        if self.closed.is_set():
            return
        try:
            await self._send_json({"jsonrpc": "2.0", "method": method, "params": params})
        except Exception as exc:  # connection gone: notifications are best effort
            log.debug("notify %s failed: %s", method, exc)

    async def request(self, method: str, params: dict[str, Any], timeout: float = 30.0) -> Any:
        self._check_outbound(method, params)
        if self.closed.is_set():
            raise RpcError(UNAVAILABLE, "connection closed")
        req_id = next(self._ids)
        fut: asyncio.Future[Any] = asyncio.get_running_loop().create_future()
        self._pending[req_id] = fut
        self._pending_method[req_id] = method
        try:
            await self._send_json({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params})
            async with asyncio.timeout(timeout):
                return await fut
        except TimeoutError as exc:
            raise RpcError(TIMEOUT, f"{method} timed out after {timeout:.1f}s") from exc
        finally:
            self._pending.pop(req_id, None)
            self._pending_method.pop(req_id, None)

    # ---------------------------------------------------------------- receiving
    async def run(self) -> None:
        """Read until the connection closes. Never raises for protocol errors."""
        worker = asyncio.create_task(self._notification_worker())
        try:
            while True:
                try:
                    message = await self._t.recv()
                except Exception:
                    break
                if isinstance(message, bytes | bytearray | memoryview):
                    self._handle_binary(bytes(message))
                else:
                    await self._handle_text(message)
        finally:
            self.closed.set()
            worker.cancel()
            for fut in self._pending.values():
                if not fut.done():
                    fut.set_exception(RpcError(UNAVAILABLE, "connection closed"))
            for task in list(self._tasks):
                task.cancel()

    def _handle_binary(self, data: bytes) -> None:
        if self.on_binary is None:
            return
        try:
            frame = media.decode(data)
        except media.MediaError as exc:
            log.warning("dropping invalid media frame: %s", exc)
            return
        try:
            self.on_binary(frame)
        except Exception:
            log.exception("media handler failed")

    async def _handle_text(self, text: str) -> None:
        try:
            msg = json.loads(text)
        except json.JSONDecodeError:
            await self._send_json(
                {"jsonrpc": "2.0", "id": None, "error": {"code": PARSE_ERROR, "message": "parse error"}}
            )
            return
        if not isinstance(msg, dict) or msg.get("jsonrpc") != "2.0":
            await self._send_json(
                {"jsonrpc": "2.0", "id": None, "error": {"code": INVALID_REQUEST, "message": "invalid request"}}
            )
            return
        if "method" in msg:
            await self._handle_call(msg)
        elif "id" in msg:
            self._handle_response(msg)

    def _handle_response(self, msg: dict[str, Any]) -> None:
        req_id = msg.get("id")
        if not isinstance(req_id, int | str):
            return
        fut = self._pending.get(req_id)
        if fut is None or fut.done():
            return
        if "error" in msg and isinstance(msg["error"], dict):
            err = msg["error"]
            data = err.get("data")
            fut.set_exception(
                RpcError(
                    int(err.get("code", INTERNAL_ERROR)),
                    str(err.get("message", "error")),
                    data if isinstance(data, dict) else None,
                )
            )
            return
        result = msg.get("result")
        method = self._pending_method.get(req_id, "")
        spec = methods().get(method)
        if spec is not None and spec.result is not None:
            problem = first_error(spec.result, result)
            if problem:
                log.warning("invalid %s result from the peer at %s", method, first_error_location(spec.result, result))
                fut.set_exception(RpcError(INVALID_PARAMS, f"invalid {method} result: {problem}"))
                return
        fut.set_result(result)

    def _inbound_spec_error(self, method: str, params: Any, is_request: bool) -> RpcError | None:
        spec = methods().get(method)
        if spec is None:
            return RpcError(METHOD_NOT_FOUND, f"method not found: {method}")
        expected_from = "client" if self.side == "engine" else "engine"
        if spec.direction != expected_from or (spec.kind == "request") != is_request:
            return RpcError(METHOD_NOT_FOUND, f"method not allowed in this direction: {method}")
        if self.side == "engine" and spec.roles and (self.role is None or self.role not in spec.roles):
            return RpcError(FORBIDDEN, f"{method} is not allowed for role {self.role}")
        if not isinstance(params, dict):
            return RpcError(INVALID_PARAMS, "params must be an object")
        problem = first_error(spec.params, params)
        if problem:
            return RpcError(INVALID_PARAMS, f"invalid params: {problem}")
        return None

    async def _handle_call(self, msg: dict[str, Any]) -> None:
        method = msg.get("method")
        params = msg.get("params", {})
        is_request = "id" in msg
        req_id = msg.get("id")
        if not isinstance(method, str):
            if is_request:
                await self._send_json(
                    {"jsonrpc": "2.0", "id": req_id, "error": {"code": INVALID_REQUEST, "message": "bad method"}}
                )
            return
        problem = self._inbound_spec_error(method, params, is_request)
        if problem is not None:
            if is_request:
                await self._send_json({"jsonrpc": "2.0", "id": req_id, "error": problem.to_json()})
            else:
                log.warning("dropping notification %s: %s", method, _loggable(method, params, problem))
            return
        if not is_request:
            try:
                self._notify_q.put_nowait((method, params))
            except asyncio.QueueFull:
                log.warning("notification queue full, dropping %s", method)
            return
        task = asyncio.create_task(self._serve_request(req_id, method, params))
        self._tasks.add(task)
        task.add_done_callback(self._tasks.discard)

    async def _serve_request(self, req_id: Any, method: str, params: dict[str, Any]) -> None:
        if self._sem.locked():
            await self._send_json(
                {"jsonrpc": "2.0", "id": req_id, "error": {"code": BUSY, "message": "too many requests"}}
            )
            return
        async with self._sem:
            try:
                if self.on_request is None:
                    raise RpcError(METHOD_NOT_FOUND, f"no handler for {method}")
                result = await self.on_request(method, params)
                await self._send_json({"jsonrpc": "2.0", "id": req_id, "result": result})
            except RpcError as exc:
                await self._send_json({"jsonrpc": "2.0", "id": req_id, "error": exc.to_json()})
            except asyncio.CancelledError:
                with contextlib.suppress(Exception):
                    await self._send_json(
                        {"jsonrpc": "2.0", "id": req_id, "error": {"code": CANCELLED, "message": "cancelled"}}
                    )
                raise
            except Exception as exc:
                log.exception("handler for %s failed", method)
                await self._send_json(
                    {
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "error": {"code": INTERNAL_ERROR, "message": redact(str(exc))[:500]},
                    }
                )

    async def _notification_worker(self) -> None:
        while True:
            method, params = await self._notify_q.get()
            if self.on_notification is None:
                continue
            try:
                await self.on_notification(method, params)
            except Exception:
                log.exception("notification handler for %s failed", method)

    async def close(self) -> None:
        with contextlib.suppress(Exception):
            await self._t.close()
