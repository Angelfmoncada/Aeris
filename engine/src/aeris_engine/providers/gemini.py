"""Google Gemini API (generateContent streaming over SSE)."""

from __future__ import annotations

from typing import Any, Literal

from aeris_engine.providers.base import GenerationConfig, ImagePart, Message, ModelInfo, ProviderError, TextPart
from aeris_engine.providers.common import HttpChatProvider


class GeminiProvider(HttpChatProvider):
    name = "gemini"
    supports_vision = True
    # Gemini models localize on a 0-1000 grid; the planner converts before acting.
    coord_space: Literal["pixels", "norm1000"] = "norm1000"

    def _headers(self) -> dict[str, str]:
        return {"x-goog-api-key": self._require_key(), "Content-Type": "application/json"}

    @staticmethod
    def _parts(message: Message) -> list[dict[str, Any]]:
        parts: list[dict[str, Any]] = []
        for part in message.parts:
            if isinstance(part, ImagePart):
                parts.append({"inline_data": {"mime_type": part.media_type, "data": part.b64()}})
            elif isinstance(part, TextPart) and part.text:
                parts.append({"text": part.text})
        return parts

    def _request(self, messages: list[Message], config: GenerationConfig) -> tuple[str, dict[str, str], dict[str, Any]]:
        system = "\n\n".join(m.plain_text() for m in messages if m.role == "system")
        contents = [
            {"role": "model" if m.role == "assistant" else "user", "parts": self._parts(m)}
            for m in messages
            if m.role != "system"
        ]
        gen: dict[str, Any] = {"temperature": config.temperature, "maxOutputTokens": config.max_tokens}
        if config.stop:
            gen["stopSequences"] = config.stop[:5]
        if config.json_mode:
            gen["responseMimeType"] = "application/json"
        body: dict[str, Any] = {"contents": contents, "generationConfig": gen}
        if system:
            body["systemInstruction"] = {"parts": [{"text": system}]}
        url = f"{self.base_url}/models/{self.model}:streamGenerateContent?alt=sse"
        return url, self._headers(), body

    def _extract(self, event: str, obj: dict[str, Any]) -> str:
        if "error" in obj:
            err = obj["error"] or {}
            raise ProviderError("server", str(err.get("message", "stream error")), provider=self.name)
        usage = obj.get("usageMetadata") or {}
        if usage:
            self.stats.input_tokens = int(usage.get("promptTokenCount") or 0)
            self.stats.output_tokens = int(usage.get("candidatesTokenCount") or 0)
        candidates = obj.get("candidates") or []
        if not candidates:
            feedback = obj.get("promptFeedback") or {}
            if feedback.get("blockReason"):
                raise ProviderError("content_filter", f"prompt blocked: {feedback['blockReason']}", provider=self.name)
            return ""
        content = candidates[0].get("content") or {}
        text = "".join(
            str(p.get("text", "")) for p in content.get("parts") or [] if isinstance(p, dict) and not p.get("thought")
        )
        if not text and candidates[0].get("finishReason") in ("SAFETY", "BLOCKLIST", "PROHIBITED_CONTENT"):
            raise ProviderError("content_filter", "response blocked by safety filters", provider=self.name)
        return text

    async def list_models(self) -> list[ModelInfo]:
        data = await self._get_json(f"{self.base_url}/models?pageSize=1000", self._headers())
        out = []
        for item in data.get("models", []) if isinstance(data, dict) else []:
            methods = item.get("supportedGenerationMethods") or []
            if "generateContent" in methods:
                out.append(ModelInfo(str(item.get("name", "")).removeprefix("models/"), True))
        return sorted(out, key=lambda m: m.id)
