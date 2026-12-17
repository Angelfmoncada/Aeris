"""Base class for HTTP streaming chat providers: retries before the first token, timing stats."""

from __future__ import annotations

import asyncio
import logging
import random
from collections.abc import AsyncIterator
from typing import Any, Literal

import httpx

from aeris_engine.providers.base import GenerationConfig, Message, ModelInfo, ProviderError, StreamStats
from aeris_engine.providers.http import client_for, map_transport_error, raise_for_response, sse_json
from aeris_engine.util.ids import mono_ms

log = logging.getLogger(__name__)


class HttpChatProvider:
    name = "http"
    supports_vision = True
    coord_space: Literal["pixels", "norm1000"] = "pixels"
    max_attempts = 3

    def __init__(self, model: str, base_url: str, api_key: str | None, timeout: float = 60.0) -> None:
        self.model = model
        self.base_url = base_url.rstrip("/")
        self.api_key = api_key
        self.timeout = timeout
        self.stats = StreamStats()

    # Subclasses implement these three.
    def _request(self, messages: list[Message], config: GenerationConfig) -> tuple[str, dict[str, str], dict[str, Any]]:
        raise NotImplementedError

    def _extract(self, event: str, obj: dict[str, Any]) -> str:
        """Return text from one stream event; raise ProviderError for in-stream errors."""
        raise NotImplementedError

    async def list_models(self) -> list[ModelInfo]:
        raise NotImplementedError

    def _require_key(self) -> str:
        if not self.api_key:
            raise ProviderError("auth", "no API key configured", provider=self.name)
        return self.api_key

    async def stream(self, messages: list[Message], config: GenerationConfig) -> AsyncIterator[str]:
        self.stats = StreamStats(started_ms=mono_ms())
        url, headers, body = self._request(messages, config)
        client = client_for(url, self.timeout)
        delay = 0.6
        attempt = 0
        while True:
            attempt += 1
            self.stats.attempts = attempt
            try:
                async with client.stream("POST", url, headers=headers, json=body) as response:
                    self.stats.headers_ms = mono_ms()
                    await raise_for_response(response, self.name)
                    async for event, obj in sse_json(response, self.name):
                        text = self._extract(event, obj)
                        if text:
                            if not self.stats.first_token_ms:
                                self.stats.first_token_ms = mono_ms()
                            yield text
                self.stats.done_ms = mono_ms()
                return
            except (ProviderError, httpx.HTTPError) as raw:
                exc = map_transport_error(raw, self.name)
                # Never retry after output started: lines may already have been executed.
                if self.stats.first_token_ms or not exc.retryable or attempt >= self.max_attempts:
                    self.stats.done_ms = mono_ms()
                    raise exc from raw
                wait = exc.retry_after if exc.retry_after is not None else delay * (0.75 + random.random() * 0.5)
                wait = min(wait, 20.0)
                log.warning("%s %s: %s, retry %d in %.1fs", self.name, self.model, exc.kind, attempt, wait)
                await asyncio.sleep(wait)
                delay *= 2

    async def complete(self, messages: list[Message], config: GenerationConfig) -> str:
        parts: list[str] = []
        async for chunk in self.stream(messages, config):
            parts.append(chunk)
        return "".join(parts)

    async def _get_json(self, url: str, headers: dict[str, str]) -> Any:
        client = client_for(url, self.timeout)
        try:
            response = await client.get(url, headers=headers)
        except httpx.HTTPError as exc:
            raise map_transport_error(exc, self.name) from exc
        await raise_for_response(response, self.name)
        return response.json()
