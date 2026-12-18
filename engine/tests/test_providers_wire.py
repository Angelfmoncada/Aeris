"""Provider adapters against recorded wire formats (httpx MockTransport, no network)."""

from __future__ import annotations

import json
from collections.abc import Callable
from typing import Any

import httpx
import pytest

from aeris_engine.providers import common, openai_compat
from aeris_engine.providers.anthropic import AnthropicProvider
from aeris_engine.providers.base import GenerationConfig, ImagePart, Message, ProviderError, TextPart, kind_for_status
from aeris_engine.providers.gemini import GeminiProvider
from aeris_engine.providers.openai_compat import OpenAICompatProvider
from aeris_engine.providers.registry import parse_spec

Handler = Callable[[httpx.Request], httpx.Response]
KEY = "sk-test-0123456789abcdefghijklmnop"


class Recorder:
    def __init__(self, *responses: httpx.Response | Handler) -> None:
        self.responses = list(responses)
        self.requests: list[httpx.Request] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        self.requests.append(request)
        item = self.responses.pop(0) if len(self.responses) > 1 else self.responses[0]
        return item(request) if callable(item) else item

    def body(self, index: int = 0) -> dict[str, Any]:
        data: dict[str, Any] = json.loads(self.requests[index].content)
        return data


@pytest.fixture
def wire(monkeypatch: pytest.MonkeyPatch) -> Callable[..., Recorder]:
    def install(*responses: httpx.Response | Handler) -> Recorder:
        recorder = Recorder(*responses)
        client = httpx.AsyncClient(transport=httpx.MockTransport(recorder))
        monkeypatch.setattr(common, "client_for", lambda url, timeout=60.0: client)
        monkeypatch.setattr(openai_compat, "client_for", lambda url, timeout=60.0: client)
        return recorder

    return install


def sse(*events: tuple[str, Any] | Any) -> httpx.Response:
    chunks = []
    for item in events:
        if isinstance(item, tuple):
            name, data = item
            chunks.append(f"event: {name}\ndata: {json.dumps(data)}\n\n")
        elif item == "[DONE]":
            chunks.append("data: [DONE]\n\n")
        else:
            chunks.append(f": keep-alive\ndata: {json.dumps(item)}\n\n")
    return httpx.Response(200, headers={"content-type": "text/event-stream"}, content="".join(chunks).encode())


MESSAGES = [
    Message.text("system", "You are a test."),
    Message("user", (ImagePart(b"\xff\xd8jpeg"), TextPart("¿Qué ves?"))),
]


async def collect(provider: Any) -> str:
    return "".join([chunk async for chunk in provider.stream(MESSAGES, GenerationConfig(max_tokens=100))])


async def test_openai_stream(wire: Callable[..., Recorder]) -> None:
    rec = wire(
        sse(
            {"choices": [{"delta": {"role": "assistant", "content": ""}}]},
            {"choices": [{"delta": {"content": "Hola"}}]},
            {"choices": [{"delta": {"content": " mundo"}}]},
            {"choices": [], "usage": {"prompt_tokens": 12, "completion_tokens": 3}},
            "[DONE]",
        )
    )
    provider = OpenAICompatProvider("openai", "gpt-test", "https://api.openai.com/v1", KEY)
    assert await collect(provider) == "Hola mundo"
    request = rec.requests[0]
    assert str(request.url) == "https://api.openai.com/v1/chat/completions"
    assert request.headers["authorization"] == f"Bearer {KEY}"
    body = rec.body()
    assert body["stream"] is True and body["max_completion_tokens"] == 100
    assert body["messages"][0] == {"role": "system", "content": "You are a test."}
    image = body["messages"][1]["content"][0]
    assert image["type"] == "image_url" and image["image_url"]["url"].startswith("data:image/jpeg;base64,")
    assert provider.stats.input_tokens == 12 and provider.stats.output_tokens == 3
    assert provider.stats.ttft_ms >= 0


async def test_ollama_without_vision_drops_images(wire: Callable[..., Recorder]) -> None:
    rec = wire(sse({"choices": [{"delta": {"content": "ok"}}]}, "[DONE]"))
    provider = OpenAICompatProvider("ollama", "qwen2.5:7b", "http://127.0.0.1:11434/v1", None)
    assert provider.supports_vision is False
    assert await collect(provider) == "ok"
    assert "authorization" not in rec.requests[0].headers
    body = rec.body()
    assert body["messages"][1]["content"] == [{"type": "text", "text": "¿Qué ves?"}]
    assert body["max_tokens"] == 100 and body["reasoning_effort"] == "none"


async def test_anthropic_stream(wire: Callable[..., Recorder]) -> None:
    rec = wire(
        sse(
            ("message_start", {"type": "message_start", "message": {"usage": {"input_tokens": 20}}}),
            ("content_block_start", {"type": "content_block_start", "index": 0}),
            ("ping", {"type": "ping"}),
            ("content_block_delta", {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "Veo "}}),
            ("content_block_delta", {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "texto"}}),
            ("message_delta", {"type": "message_delta", "usage": {"output_tokens": 4}}),
            ("message_stop", {"type": "message_stop"}),
        )
    )
    provider = AnthropicProvider("claude-sonnet-5-5", "https://api.anthropic.com/v1", KEY)
    assert await collect(provider) == "Veo texto"
    request = rec.requests[0]
    assert str(request.url) == "https://api.anthropic.com/v1/messages"
    assert request.headers["x-api-key"] == KEY and request.headers["anthropic-version"] == "2023-06-01"
    body = rec.body()
    assert body["system"] == "You are a test."
    assert [b["type"] for b in body["messages"][0]["content"]] == ["image", "text"]
    assert provider.stats.input_tokens == 20 and provider.stats.output_tokens == 4


async def test_anthropic_in_stream_error(wire: Callable[..., Recorder]) -> None:
    wire(sse(("error", {"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}})))
    provider = AnthropicProvider("claude-haiku-5-5", "https://api.anthropic.com/v1", KEY)
    provider.max_attempts = 1
    with pytest.raises(ProviderError) as info:
        await collect(provider)
    assert info.value.kind == "overloaded"


async def test_gemini_stream_skips_thoughts(wire: Callable[..., Recorder]) -> None:
    rec = wire(
        sse(
            {"candidates": [{"content": {"parts": [{"text": "pienso...", "thought": True}]}}]},
            {"candidates": [{"content": {"parts": [{"text": "Un botón"}]}}]},
            {
                "candidates": [{"content": {"parts": [{"text": " azul"}]}, "finishReason": "STOP"}],
                "usageMetadata": {"promptTokenCount": 7, "candidatesTokenCount": 2},
            },
        )
    )
    provider = GeminiProvider("gemini-test", "https://generativelanguage.googleapis.com/v1beta", "AIza" + "x" * 30)
    assert provider.coord_space == "norm1000"
    assert await collect(provider) == "Un botón azul"
    request = rec.requests[0]
    assert request.url.path.endswith("/models/gemini-test:streamGenerateContent")
    assert request.url.params["alt"] == "sse"
    body = rec.body()
    assert body["systemInstruction"] == {"parts": [{"text": "You are a test."}]}
    assert "inline_data" in body["contents"][0]["parts"][0]


async def test_gemini_blocked_prompt(wire: Callable[..., Recorder]) -> None:
    wire(sse({"promptFeedback": {"blockReason": "SAFETY"}}))
    provider = GeminiProvider("gemini-test", "https://generativelanguage.googleapis.com/v1beta", "AIza" + "x" * 30)
    with pytest.raises(ProviderError) as info:
        await collect(provider)
    assert info.value.kind == "content_filter"


async def test_auth_error_is_not_retried_and_is_redacted(wire: Callable[..., Recorder]) -> None:
    rec = wire(httpx.Response(401, json={"error": {"message": f"Incorrect API key provided: {KEY}"}}))
    provider = OpenAICompatProvider("openai", "gpt-test", "https://api.openai.com/v1", KEY)
    with pytest.raises(ProviderError) as info:
        await collect(provider)
    assert info.value.kind == "auth" and info.value.status == 401
    assert KEY not in str(info.value)
    assert len(rec.requests) == 1


async def test_rate_limit_is_retried_with_retry_after(wire: Callable[..., Recorder]) -> None:
    rec = wire(
        httpx.Response(429, headers={"retry-after": "0"}, json={"error": {"message": "slow down"}}),
        sse({"choices": [{"delta": {"content": "ok"}}]}, "[DONE]"),
    )
    provider = OpenAICompatProvider("openrouter", "some/model", "https://openrouter.ai/api/v1", KEY)
    assert await collect(provider) == "ok"
    assert len(rec.requests) == 2 and provider.stats.attempts == 2
    assert rec.requests[0].headers["x-title"] == "Aeris"


async def test_no_retry_after_output_started(wire: Callable[..., Recorder]) -> None:
    rec = wire(sse({"choices": [{"delta": {"content": "parcial"}}]}, {"error": {"message": "server exploded"}}))
    provider = OpenAICompatProvider("openai", "gpt-test", "https://api.openai.com/v1", KEY)
    chunks: list[str] = []
    with pytest.raises(ProviderError) as info:
        async for chunk in provider.stream(MESSAGES, GenerationConfig()):
            chunks.append(chunk)
    assert chunks == ["parcial"]
    assert info.value.kind == "server"
    assert len(rec.requests) == 1  # lines may already have been executed: never replay


async def test_network_errors_are_mapped(wire: Callable[..., Recorder]) -> None:
    def refuse(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("refused", request=request)

    rec = wire(refuse)
    provider = OpenAICompatProvider("lmstudio", "local", "http://127.0.0.1:1234/v1", None)
    provider.max_attempts = 2
    with pytest.raises(ProviderError) as info:
        await collect(provider)
    assert info.value.kind == "network"
    assert len(rec.requests) == 2


async def test_missing_key_fails_before_any_request(wire: Callable[..., Recorder]) -> None:
    rec = wire(httpx.Response(200))
    provider = AnthropicProvider("claude-sonnet-5-5", "https://api.anthropic.com/v1", None)
    with pytest.raises(ProviderError) as info:
        await collect(provider)
    assert info.value.kind == "auth"
    assert rec.requests == []


async def test_list_models(wire: Callable[..., Recorder]) -> None:
    wire(
        httpx.Response(
            200,
            json={
                "data": [{"id": "b-model"}, {"id": "a-model", "architecture": {"input_modalities": ["text", "image"]}}]
            },
        )
    )
    provider = OpenAICompatProvider("openrouter", "x/y", "https://openrouter.ai/api/v1", KEY)
    models = await provider.list_models()
    assert [(m.id, m.vision) for m in models] == [("a-model", True), ("b-model", None)]


@pytest.mark.parametrize(
    ("status", "body", "kind"),
    [
        (401, "", "auth"),
        (404, "", "not_found"),
        (413, "", "context_length"),
        (400, "prompt is too long", "context_length"),
        (429, "", "rate_limit"),
        (529, "", "overloaded"),
        (500, "", "server"),
        (400, "bad", "bad_request"),
        # Gemini answers a wrong API key with 400 INVALID_ARGUMENT, not 401.
        (400, '{"error": {"message": "API key not valid. Please pass a valid API key."}}', "auth"),
    ],
)
def test_kind_for_status(status: int, body: str, kind: str) -> None:
    assert kind_for_status(status, body) == kind


def test_parse_spec() -> None:
    assert str(parse_spec("claude:claude-haiku-5-5")) == "anthropic:claude-haiku-5-5"
    assert str(parse_spec("google:gemini-x")) == "gemini:gemini-x"
    assert str(parse_spec("ollama:qwen2.5:7b")) == "ollama:qwen2.5:7b"
    assert str(parse_spec("mock:")) == "mock:demo"
    for bad in ("nope:model", "openai", "openai:"):
        with pytest.raises(ValueError):
            parse_spec(bad)
