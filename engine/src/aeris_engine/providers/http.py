"""Shared HTTP plumbing: pooled clients, SSE parsing, retries with backoff and Retry-After."""

from __future__ import annotations

import asyncio
import contextlib
import email.utils
import json
import logging
import random
import time
from collections.abc import AsyncIterator, Awaitable, Callable
from typing import Any
from urllib.parse import urlsplit

import httpx

from aeris_engine.providers.base import ProviderError, kind_for_status
from aeris_engine.util.redact import redact

log = logging.getLogger(__name__)

_clients: dict[tuple[int, str], httpx.AsyncClient] = {}


def is_loopback(url: str) -> bool:
    host = (urlsplit(url).hostname or "").lower()
    return host in ("localhost", "127.0.0.1", "::1") or host.startswith("127.")


def client_for(base_url: str, timeout: float = 60.0) -> httpx.AsyncClient:
    """One pooled client per event loop and origin (TLS and connections are reused)."""
    parts = urlsplit(base_url)
    origin = f"{parts.scheme}://{parts.netloc}"
    loop_id = id(asyncio.get_running_loop())
    key = (loop_id, origin)
    client = _clients.get(key)
    if client is None or client.is_closed:
        client = httpx.AsyncClient(
            timeout=httpx.Timeout(connect=10.0, read=timeout, write=30.0, pool=10.0),
            limits=httpx.Limits(max_connections=16, max_keepalive_connections=8, keepalive_expiry=60.0),
            # Local model servers must not go through a system proxy.
            trust_env=not is_loopback(base_url),
            follow_redirects=False,
        )
        _clients[key] = client
    return client


async def close_all() -> None:
    for client in list(_clients.values()):
        with contextlib.suppress(Exception):
            await client.aclose()
    _clients.clear()


def _retry_after(response: httpx.Response) -> float | None:
    value = response.headers.get("retry-after")
    if not value:
        return None
    try:
        return max(0.0, float(value))
    except ValueError:
        parsed = email.utils.parsedate_to_datetime(value)
        return max(0.0, parsed.timestamp() - time.time()) if parsed else None


async def raise_for_response(response: httpx.Response, provider: str) -> None:
    if response.status_code < 400:
        return
    body = ""
    with contextlib.suppress(Exception):
        body = (await response.aread()).decode("utf-8", "replace")
    message = body
    with contextlib.suppress(Exception):
        data = json.loads(body)
        err = data.get("error", data) if isinstance(data, dict) else data
        if isinstance(err, dict):
            message = str(err.get("message") or err.get("type") or body)
        elif isinstance(err, str):
            message = err
    raise ProviderError(
        kind_for_status(response.status_code, body),
        f"HTTP {response.status_code}: {redact(message)[:400]}",
        provider=provider,
        status=response.status_code,
        retry_after=_retry_after(response),
    )


def map_transport_error(exc: Exception, provider: str) -> ProviderError:
    if isinstance(exc, ProviderError):
        return exc
    if isinstance(exc, httpx.TimeoutException):
        return ProviderError("timeout", f"request timed out ({type(exc).__name__})", provider=provider)
    if isinstance(exc, httpx.TransportError):
        return ProviderError("network", f"connection failed ({type(exc).__name__})", provider=provider)
    return ProviderError("unknown", f"{type(exc).__name__}: {exc}", provider=provider)


async def with_retries[T](
    call: Callable[[], Awaitable[T]], *, provider: str, attempts: int = 3, max_delay: float = 20.0
) -> T:
    """Retry transient failures with exponential backoff, jitter and Retry-After."""
    delay = 0.6
    for attempt in range(1, attempts + 1):
        try:
            return await call()
        except Exception as raw:
            exc = map_transport_error(raw, provider)
            if not exc.retryable or attempt == attempts:
                raise exc from raw
            wait = exc.retry_after if exc.retry_after is not None else delay * (0.75 + random.random() * 0.5)
            wait = min(wait, max_delay)
            log.warning("%s: %s (attempt %d/%d), retrying in %.1fs", provider, exc.kind, attempt, attempts, wait)
            await asyncio.sleep(wait)
            delay *= 2
    raise AssertionError("unreachable")


async def sse_events(response: httpx.Response) -> AsyncIterator[tuple[str, str]]:
    """Yield (event, data) pairs from a text/event-stream response."""
    event = ""
    data_lines: list[str] = []
    async for line in response.aiter_lines():
        if line == "":
            if data_lines:
                yield event, "\n".join(data_lines)
            event, data_lines = "", []
            continue
        if line.startswith(":"):
            continue
        field, _, value = line.partition(":")
        value = value[1:] if value.startswith(" ") else value
        if field == "event":
            event = value
        elif field == "data":
            data_lines.append(value)
    if data_lines:
        yield event, "\n".join(data_lines)


async def sse_json(response: httpx.Response, provider: str) -> AsyncIterator[tuple[str, dict[str, Any]]]:
    async for event, data in sse_events(response):
        if data.strip() == "[DONE]":
            return
        try:
            obj = json.loads(data)
        except json.JSONDecodeError as exc:
            raise ProviderError("server", f"invalid stream data: {data[:120]}", provider=provider) from exc
        if isinstance(obj, dict):
            yield event, obj
