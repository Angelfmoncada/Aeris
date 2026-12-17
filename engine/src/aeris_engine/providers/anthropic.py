"""Anthropic Messages API (streaming)."""

from __future__ import annotations

from typing import Any

from aeris_engine.providers.base import GenerationConfig, ImagePart, Message, ModelInfo, ProviderError, TextPart
from aeris_engine.providers.common import HttpChatProvider

_ERROR_KINDS = {
    "overloaded_error": "overloaded",
    "rate_limit_error": "rate_limit",
    "api_error": "server",
    "invalid_request_error": "bad_request",
    "authentication_error": "auth",
    "permission_error": "auth",
    "not_found_error": "not_found",
    "request_too_large": "context_length",
}
API_VERSION = "2023-06-01"


class AnthropicProvider(HttpChatProvider):
    name = "anthropic"
    supports_vision = True

    def _headers(self) -> dict[str, str]:
        return {
            "x-api-key": self._require_key(),
            "anthropic-version": API_VERSION,
            "content-type": "application/json",
            "accept": "text/event-stream",
        }

    @staticmethod
    def _blocks(message: Message) -> list[dict[str, Any]]:
        images = [p for p in message.parts if isinstance(p, ImagePart)]
        texts = [p for p in message.parts if isinstance(p, TextPart)]
        blocks: list[dict[str, Any]] = [
            {"type": "image", "source": {"type": "base64", "media_type": p.media_type, "data": p.b64()}} for p in images
        ]
        blocks.extend({"type": "text", "text": p.text} for p in texts if p.text)
        return blocks

    def _request(self, messages: list[Message], config: GenerationConfig) -> tuple[str, dict[str, str], dict[str, Any]]:
        system = "\n\n".join(m.plain_text() for m in messages if m.role == "system")
        convo = [{"role": m.role, "content": self._blocks(m)} for m in messages if m.role != "system"]
        body: dict[str, Any] = {
            "model": self.model,
            "max_tokens": config.max_tokens,
            "messages": convo,
            "stream": True,
            "temperature": config.temperature,
        }
        if system:
            body["system"] = system
        if config.stop:
            body["stop_sequences"] = config.stop[:4]
        return f"{self.base_url}/messages", self._headers(), body

    def _extract(self, event: str, obj: dict[str, Any]) -> str:
        kind = obj.get("type", event)
        if kind == "content_block_delta":
            delta = obj.get("delta") or {}
            if delta.get("type") == "text_delta":
                return str(delta.get("text", ""))
            return ""
        if kind == "message_start":
            usage = (obj.get("message") or {}).get("usage") or {}
            self.stats.input_tokens = int(usage.get("input_tokens") or 0)
        elif kind == "message_delta":
            usage = obj.get("usage") or {}
            self.stats.output_tokens = int(usage.get("output_tokens") or 0)
        elif kind == "error":
            err = obj.get("error") or {}
            raise ProviderError(
                _ERROR_KINDS.get(str(err.get("type")), "server"),  # type: ignore[arg-type]
                str(err.get("message", "stream error")),
                provider=self.name,
            )
        return ""

    async def list_models(self) -> list[ModelInfo]:
        headers = {k: v for k, v in self._headers().items() if k != "accept"}
        data = await self._get_json(f"{self.base_url}/models?limit=1000", headers)
        items = data.get("data", []) if isinstance(data, dict) else []
        return sorted(
            (ModelInfo(i["id"], True) for i in items if isinstance(i, dict) and "id" in i), key=lambda m: m.id
        )
