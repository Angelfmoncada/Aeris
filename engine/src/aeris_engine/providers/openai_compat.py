"""OpenAI Chat Completions wire format: OpenAI, OpenRouter, Ollama, LM Studio and compatible servers."""

from __future__ import annotations

import re
from typing import Any

import httpx

from aeris_engine.providers.base import GenerationConfig, Message, ModelInfo, ProviderError, TextPart
from aeris_engine.providers.common import HttpChatProvider
from aeris_engine.providers.http import client_for, map_transport_error

_VISION_HINT = re.compile(
    r"(vision|vl\b|-vl|llava|gemma3|gemma-3|pixtral|minicpm-v|moondream|gpt-4o|gpt-4\.1|gpt-5|omni)"
)


class OpenAICompatProvider(HttpChatProvider):
    def __init__(
        self,
        vendor: str,
        model: str,
        base_url: str,
        api_key: str | None,
        timeout: float = 60.0,
        vision: bool | None = None,
    ) -> None:
        super().__init__(model, base_url, api_key, timeout)
        self.vendor = vendor
        self.name = vendor
        if vision is None:
            vision = vendor in ("openai", "openrouter") or bool(_VISION_HINT.search(model.lower()))
        self.supports_vision = vision

    def _headers(self) -> dict[str, str]:
        headers = {"Content-Type": "application/json", "Accept": "text/event-stream"}
        if self.vendor in ("openai", "openrouter"):
            headers["Authorization"] = f"Bearer {self._require_key()}"
        elif self.api_key:
            headers["Authorization"] = f"Bearer {self.api_key}"
        if self.vendor == "openrouter":
            headers["X-Title"] = "Aeris"
        return headers

    @staticmethod
    def _content(message: Message, vision: bool) -> Any:
        if all(isinstance(p, TextPart) for p in message.parts):
            return message.plain_text()
        parts: list[dict[str, Any]] = []
        for part in message.parts:
            if isinstance(part, TextPart):
                parts.append({"type": "text", "text": part.text})
            elif vision:
                parts.append({"type": "image_url", "image_url": {"url": f"data:{part.media_type};base64,{part.b64()}"}})
        return parts

    def _request(self, messages: list[Message], config: GenerationConfig) -> tuple[str, dict[str, str], dict[str, Any]]:
        body: dict[str, Any] = {
            "model": self.model,
            "messages": [{"role": m.role, "content": self._content(m, self.supports_vision)} for m in messages],
            "stream": True,
            "temperature": config.temperature,
        }
        if self.vendor == "openai":
            body["max_completion_tokens"] = config.max_tokens
            body["stream_options"] = {"include_usage": True}
        else:
            body["max_tokens"] = config.max_tokens
            if self.vendor in ("openrouter", "ollama"):
                body["stream_options"] = {"include_usage": True}
        if self.vendor == "ollama":
            body["reasoning_effort"] = "none"  # keep reasoning models fast; ignored by others
        if self.vendor == "openrouter":
            body["usage"] = {"include": True}
        if config.stop:
            body["stop"] = config.stop[:4]
        if config.json_mode and self.vendor in ("openai", "openrouter"):
            body["response_format"] = {"type": "json_object"}
        return f"{self.base_url}/chat/completions", self._headers(), body

    def _extract(self, event: str, obj: dict[str, Any]) -> str:
        if obj.get("error"):
            err = obj["error"]
            message = err.get("message", str(err)) if isinstance(err, dict) else str(err)
            raise ProviderError("server", f"stream error: {message}", provider=self.name)
        usage = obj.get("usage")
        if isinstance(usage, dict):
            self.stats.input_tokens = int(usage.get("prompt_tokens") or 0)
            self.stats.output_tokens = int(usage.get("completion_tokens") or 0)
        choices = obj.get("choices") or []
        if not choices:
            return ""
        delta = choices[0].get("delta") or {}
        content = delta.get("content")
        return content if isinstance(content, str) else ""

    async def list_models(self) -> list[ModelInfo]:
        headers = {k: v for k, v in self._headers().items() if k != "Accept"}
        data = await self._get_json(f"{self.base_url}/models", headers)
        items = data.get("data", []) if isinstance(data, dict) else []
        models = []
        for item in items:
            if isinstance(item, dict) and isinstance(item.get("id"), str):
                arch = item.get("architecture") or {}
                modalities = arch.get("input_modalities") if isinstance(arch, dict) else None
                vision = ("image" in modalities) if isinstance(modalities, list) else None
                models.append(ModelInfo(item["id"], vision))
        if self.vendor == "ollama":
            models = [ModelInfo(m.id, await self.ollama_vision(m.id)) for m in models]
        return sorted(models, key=lambda m: m.id)

    async def ollama_vision(self, model: str | None = None) -> bool | None:
        """Ask Ollama's native API whether a model accepts images."""
        root = self.base_url.removesuffix("/v1")
        client = client_for(root, self.timeout)
        try:
            response = await client.post(f"{root}/api/show", json={"model": model or self.model})
        except httpx.HTTPError as exc:
            raise map_transport_error(exc, self.name) from exc
        if response.status_code >= 400:
            return None
        caps = response.json().get("capabilities")
        return ("vision" in caps) if isinstance(caps, list) else None
