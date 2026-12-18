"""Provider-neutral chat types, streaming events and error taxonomy."""

from __future__ import annotations

import base64
from collections.abc import AsyncIterator
from dataclasses import dataclass, field
from typing import Literal, Protocol

from aeris_engine.util.redact import redact

Role = Literal["system", "user", "assistant"]


@dataclass(frozen=True)
class TextPart:
    text: str


@dataclass(frozen=True)
class ImagePart:
    data: bytes
    media_type: str = "image/jpeg"

    def b64(self) -> str:
        return base64.b64encode(self.data).decode("ascii")


Part = TextPart | ImagePart


@dataclass(frozen=True)
class Message:
    role: Role
    parts: tuple[Part, ...]

    @staticmethod
    def text(role: Role, text: str) -> Message:
        return Message(role, (TextPart(text),))

    def plain_text(self) -> str:
        return "".join(p.text for p in self.parts if isinstance(p, TextPart))


@dataclass
class StreamStats:
    started_ms: float = 0.0
    headers_ms: float = 0.0
    first_token_ms: float = 0.0
    done_ms: float = 0.0
    input_tokens: int = 0
    output_tokens: int = 0
    attempts: int = 1

    @property
    def ttft_ms(self) -> float:
        return self.first_token_ms - self.started_ms if self.first_token_ms else 0.0

    @property
    def total_ms(self) -> float:
        return self.done_ms - self.started_ms if self.done_ms else 0.0


ErrorKind = Literal[
    "auth",
    "rate_limit",
    "overloaded",
    "bad_request",
    "context_length",
    "not_found",
    "content_filter",
    "network",
    "timeout",
    "server",
    "unknown",
]
RETRYABLE: frozenset[str] = frozenset({"rate_limit", "overloaded", "network", "timeout", "server"})


class ProviderError(Exception):
    def __init__(
        self,
        kind: ErrorKind,
        message: str,
        *,
        provider: str = "",
        status: int | None = None,
        retry_after: float | None = None,
    ) -> None:
        clean = redact(message)[:600]
        super().__init__(f"{provider or 'provider'}: {clean}")
        self.kind = kind
        self.provider = provider
        self.status = status
        self.retry_after = retry_after
        self.clean_message = clean

    @property
    def retryable(self) -> bool:
        return self.kind in RETRYABLE


def kind_for_status(status: int, body: str = "") -> ErrorKind:
    low = body.lower()
    # Gemini answers a wrong API key with 400 INVALID_ARGUMENT.
    if status in (401, 403) or (status == 400 and ("api key not valid" in low or "api_key_invalid" in low)):
        return "auth"
    if status == 404:
        return "not_found"
    if status == 408:
        return "timeout"
    if status == 413 or "context length" in low or "too many tokens" in low or "prompt is too long" in low:
        return "context_length"
    if status == 429:
        return "rate_limit"
    if status in (529, 503) or "overloaded" in low:
        return "overloaded"
    if status >= 500:
        return "server"
    if status == 400:
        return "bad_request"
    return "unknown"


@dataclass(frozen=True)
class ModelInfo:
    id: str
    vision: bool | None = None


@dataclass
class GenerationConfig:
    max_tokens: int = 1200
    temperature: float = 0.2
    stop: list[str] = field(default_factory=list)
    json_mode: bool = False


class Provider(Protocol):
    """A chat model that streams text. Adapters are thin HTTP clients (no vendor SDKs)."""

    name: str
    model: str
    supports_vision: bool
    coord_space: Literal["pixels", "norm1000"]
    stats: StreamStats

    def stream(self, messages: list[Message], config: GenerationConfig) -> AsyncIterator[str]: ...

    async def list_models(self) -> list[ModelInfo]: ...
