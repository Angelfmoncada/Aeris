"""Cloud speech synthesis streaming raw PCM (s16le mono). Native OS voices are spoken by the host."""

from __future__ import annotations

from collections.abc import AsyncGenerator
from contextlib import aclosing
from typing import Any

import httpx

from aeris_engine.providers.base import ProviderError
from aeris_engine.providers.http import client_for, map_transport_error, raise_for_response

PCM_RATE = 24000


async def _stream_post(
    url: str, headers: dict[str, str], body: dict[str, Any], provider: str
) -> AsyncGenerator[bytes, None]:
    client = client_for(url, 60.0)
    try:
        async with client.stream("POST", url, headers=headers, json=body) as response:
            await raise_for_response(response, provider)
            async for chunk in response.aiter_bytes():
                if chunk:
                    yield chunk
    except httpx.HTTPError as exc:
        raise map_transport_error(exc, provider) from exc


class OpenAITts:
    """OpenAI Speech API. The vendor deprecated these models (shutdown announced for 2027-01-06)."""

    sample_rate = PCM_RATE

    def __init__(self, base_url: str, api_key: str | None, voice: str = "", model: str = "") -> None:
        if not api_key:
            raise ProviderError("auth", "no OpenAI API key configured", provider="openai")
        self.url = f"{base_url.rstrip('/')}/audio/speech"
        self.api_key = api_key
        self.voice = voice or "alloy"
        self.model = model or "gpt-4o-mini-tts"

    async def stream(self, text: str, language: str | None) -> AsyncGenerator[bytes, None]:
        body = {"model": self.model, "input": text[:4096], "voice": self.voice, "response_format": "pcm"}
        headers = {"Authorization": f"Bearer {self.api_key}"}
        async with aclosing(_stream_post(self.url, headers, body, "openai")) as chunks:
            async for chunk in chunks:
                yield chunk


class ElevenLabsTts:
    sample_rate = PCM_RATE
    BASE = "https://api.elevenlabs.io/v1"

    def __init__(self, api_key: str | None, voice: str, model: str = "") -> None:
        if not api_key:
            raise ProviderError("auth", "no ElevenLabs API key configured", provider="elevenlabs")
        if not voice:
            raise ProviderError(
                "bad_request", "choose an ElevenLabs voice id in Settings → Voice", provider="elevenlabs"
            )
        self.api_key = api_key
        self.voice = voice
        self.model = model or "eleven_flash_v2_5"

    async def stream(self, text: str, language: str | None) -> AsyncGenerator[bytes, None]:
        url = f"{self.BASE}/text-to-speech/{self.voice}/stream?output_format=pcm_24000"
        body: dict[str, Any] = {"text": text[:5000], "model_id": self.model}
        if language:
            body["language_code"] = language
        headers = {"xi-api-key": self.api_key}
        async with aclosing(_stream_post(url, headers, body, "elevenlabs")) as chunks:
            async for chunk in chunks:
                yield chunk


class CartesiaTts:
    sample_rate = PCM_RATE
    URL = "https://api.cartesia.ai/tts/bytes"
    VERSION = "2026-08-14"

    def __init__(self, api_key: str | None, voice: str, model: str = "") -> None:
        if not api_key:
            raise ProviderError("auth", "no Cartesia API key configured", provider="cartesia")
        if not voice:
            raise ProviderError("bad_request", "choose a Cartesia voice id in Settings → Voice", provider="cartesia")
        self.api_key = api_key
        self.voice = voice
        self.model = model or "sonic-3.6"

    async def stream(self, text: str, language: str | None) -> AsyncGenerator[bytes, None]:
        body: dict[str, Any] = {
            "model_id": self.model,
            "transcript": text[:5000],
            "voice": self.voice,
            "output_format": {"container": "raw", "encoding": "pcm_s16le", "sample_rate": PCM_RATE},
        }
        if language:
            body["language"] = language
        headers = {"Authorization": f"Bearer {self.api_key}", "Cartesia-Version": self.VERSION}
        async with aclosing(_stream_post(self.URL, headers, body, "cartesia")) as chunks:
            async for chunk in chunks:
                yield chunk
