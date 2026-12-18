"""Speech recognition engines: Deepgram (streaming), OpenAI-compatible and Gemini transcription, local Whisper."""

from __future__ import annotations

import asyncio
import base64
import importlib.util
import json
import logging
import re
from collections.abc import Awaitable, Callable, Sequence
from dataclasses import dataclass
from typing import Any, ClassVar
from urllib.parse import urlencode

import httpx
from websockets.asyncio.client import ClientConnection, connect

from aeris_engine.providers.base import ProviderError
from aeris_engine.providers.http import client_for, map_transport_error, raise_for_response
from aeris_engine.voice.audio import samples, to_wav

log = logging.getLogger(__name__)


@dataclass(frozen=True)
class SttResult:
    text: str
    final: bool
    language: str | None = None
    end_of_turn: bool = False


OnResult = Callable[[SttResult], Awaitable[None]]


class BatchTranscriber:
    """OpenAI ``/audio/transcriptions`` or any OpenAI-compatible Whisper server."""

    streaming = False

    def __init__(self, base_url: str, api_key: str | None, model: str, provider: str = "openai") -> None:
        self.base_url = base_url.rstrip("/")
        self.api_key = api_key
        self.model = model
        self.provider = provider

    async def transcribe(self, pcm: bytes, sample_rate: int, language: str | None) -> SttResult:
        url = f"{self.base_url}/audio/transcriptions"
        headers = {"Authorization": f"Bearer {self.api_key}"} if self.api_key else {}
        data: dict[str, str] = {"model": self.model}
        if language and self.model.startswith("whisper"):
            data["language"] = language
        files = {"file": ("speech.wav", to_wav(pcm, sample_rate), "audio/wav")}
        client = client_for(url, 60.0)
        try:
            response = await client.post(url, headers=headers, data=data, files=files)
        except httpx.HTTPError as exc:
            raise map_transport_error(exc, self.provider) from exc
        await raise_for_response(response, self.provider)
        body = response.json()
        detected = None
        langs = body.get("languages")
        if isinstance(langs, list) and langs and isinstance(langs[0], dict):
            detected = langs[0].get("code")
        detected = detected or body.get("language")
        return SttResult(str(body.get("text", "")).strip(), True, detected, True)


class GeminiTranscriber:
    """Gemini ``generateContent`` with the recording inline: push-to-talk, not streaming.

    Models named ``*transcribe*`` get the transcription settings; any other model gets an
    instruction to transcribe. When a model is missing or refuses the request, the next one is
    tried; any other failure (a bad key, the rate limit) ends the attempt.
    """

    streaming = False
    TRANSCRIBE_MODEL = "gemini-3.5-transcribe"
    INSTRUCTION = (
        "Transcribe the speech in this audio word for word, in the language spoken. Reply with the "
        "transcript only: no quotes, notes, translation, or answer to what is said. If nobody speaks, "
        "reply with nothing."
    )
    _MODEL_NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$")

    def __init__(self, base_url: str, api_key: str | None, models: Sequence[str]) -> None:
        if not api_key:
            raise ProviderError("auth", "no Gemini API key configured", provider="gemini")
        self.base_url = base_url.rstrip("/")
        self.api_key = api_key
        # Model names go into the URL path: anything but a plain name is dropped.
        valid = [m for m in models if self._MODEL_NAME.match(m)]
        self.models = list(dict.fromkeys(valid)) or [self.TRANSCRIBE_MODEL]

    async def transcribe(self, pcm: bytes, sample_rate: int, language: str | None) -> SttResult:
        audio = {
            "inline_data": {
                "mime_type": "audio/wav",
                "data": base64.b64encode(to_wav(pcm, sample_rate)).decode("ascii"),
            }
        }
        refusal: ProviderError | None = None
        for model in self.models:
            try:
                text = await self._ask(model, audio, language)
            except ProviderError as exc:
                if exc.kind not in ("not_found", "bad_request"):
                    raise
                log.info("gemini model %s did not transcribe (%s); trying the next one", model, exc.kind)
                refusal = exc
                continue
            return SttResult(text, True, language, True)
        raise refusal or ProviderError("bad_request", "no Gemini model could transcribe", provider="gemini")

    async def _ask(self, model: str, audio: dict[str, Any], language: str | None) -> str:
        parts: list[dict[str, Any]]
        generation: dict[str, Any]
        if "transcribe" in model:
            config: dict[str, Any] = {"mode": "SMART"}
            if language:
                config["languageCodes"] = [language]
            parts = [audio]
            generation = {"audioTranscriptionConfig": config}
        else:
            hint = f" The speaker most likely uses the language with code {language}." if language else ""
            parts = [{"text": self.INSTRUCTION + hint}, audio]
            generation = {"temperature": 0.0, "maxOutputTokens": 2048}
        url = f"{self.base_url}/models/{model}:generateContent"
        headers = {"x-goog-api-key": self.api_key, "Content-Type": "application/json"}
        body = {"contents": [{"role": "user", "parts": parts}], "generationConfig": generation}
        client = client_for(url, 60.0)
        try:
            response = await client.post(url, headers=headers, json=body)
        except httpx.HTTPError as exc:
            raise map_transport_error(exc, "gemini") from exc
        await raise_for_response(response, "gemini")
        return gemini_transcript(response.json())


def gemini_transcript(body: Any) -> str:
    """The text of a Gemini answer: its text parts (thoughts left out), else the transcribed words."""
    data = body if isinstance(body, dict) else {}
    candidates = data.get("candidates")
    if not isinstance(candidates, list) or not candidates:
        feedback = data.get("promptFeedback")
        if isinstance(feedback, dict) and feedback.get("blockReason"):
            raise ProviderError("content_filter", f"audio blocked: {feedback['blockReason']}", provider="gemini")
        return ""
    first = candidates[0] if isinstance(candidates[0], dict) else {}
    content = first.get("content")
    raw_parts = content.get("parts") if isinstance(content, dict) else None
    parts = [p for p in raw_parts or [] if isinstance(p, dict)]
    texts = [str(p["text"]).strip() for p in parts if isinstance(p.get("text"), str) and not p.get("thought")]
    if any(texts):
        return " ".join(t for t in texts if t)
    words: list[str] = []
    for part in parts:
        transcription = part.get("audioTranscription")
        if isinstance(transcription, dict):
            words += [str(w.get("word", "")).strip() for w in transcription.get("words") or [] if isinstance(w, dict)]
    return " ".join(w for w in words if w)


class LocalWhisper:
    """faster-whisper running on this machine (optional dependency, loaded on first use)."""

    streaming = False
    _models: ClassVar[dict[str, Any]] = {}

    def __init__(self, model: str = "base") -> None:
        self.model_name = model

    @staticmethod
    def installed() -> bool:
        return importlib.util.find_spec("faster_whisper") is not None

    def _model(self) -> Any:
        model = self._models.get(self.model_name)
        if model is None:
            try:
                from faster_whisper import WhisperModel
            except ImportError as exc:
                raise ProviderError(
                    "bad_request", "local Whisper is not installed in this build", provider="whisper_local"
                ) from exc
            model = WhisperModel(self.model_name, device="auto", compute_type="int8")
            self._models[self.model_name] = model
        return model

    def _run(self, pcm: bytes, language: str | None) -> SttResult:
        import numpy as np

        audio = np.asarray(samples(pcm), dtype=np.float32) / 32768.0
        segments, info = self._model().transcribe(
            audio, language=language, beam_size=1, vad_filter=False, condition_on_previous_text=False
        )
        text = " ".join(segment.text.strip() for segment in segments).strip()
        return SttResult(text, True, getattr(info, "language", None), True)

    async def transcribe(self, pcm: bytes, sample_rate: int, language: str | None) -> SttResult:
        if sample_rate != 16000:
            raise ProviderError("bad_request", "local Whisper needs 16 kHz audio", provider="whisper_local")
        return await asyncio.to_thread(self._run, pcm, language)


class DeepgramStream:
    """Deepgram live transcription over WebSocket with interim results and end-of-turn events."""

    streaming = True
    URL = "wss://api.deepgram.com/v1/listen"

    def __init__(self, api_key: str | None, model: str = "nova-3") -> None:
        if not api_key:
            raise ProviderError("auth", "no Deepgram API key configured", provider="deepgram")
        self.api_key = api_key
        self.model = model or "nova-3"
        self._ws: ClientConnection | None = None
        self._reader: asyncio.Task[None] | None = None
        self._finals: list[str] = []
        self._language: str | None = None

    async def open(self, sample_rate: int, language: str | None, on_result: OnResult) -> None:
        query = {
            "model": self.model,
            "encoding": "linear16",
            "sample_rate": str(sample_rate),
            "channels": "1",
            "interim_results": "true",
            "endpointing": "300",
            "utterance_end_ms": "1000",
            "vad_events": "true",
            "smart_format": "true",
            "punctuate": "true",
            "language": language or "multi",
        }
        try:
            self._ws = await connect(
                f"{self.URL}?{urlencode(query)}",
                additional_headers={"Authorization": f"Token {self.api_key}"},
                open_timeout=10,
                max_size=2**20,
            )
        except Exception as exc:
            raise ProviderError(
                "network", f"could not connect to Deepgram: {type(exc).__name__}", provider="deepgram"
            ) from exc
        self._reader = asyncio.create_task(self._read(on_result))

    async def _read(self, on_result: OnResult) -> None:
        assert self._ws is not None
        try:
            async for raw in self._ws:
                if not isinstance(raw, str):
                    continue
                msg = json.loads(raw)
                kind = msg.get("type")
                if kind == "Results":
                    await self._on_results(msg, on_result)
                elif kind == "UtteranceEnd":
                    await self._end_turn(on_result)
                elif kind == "Error":
                    log.warning("deepgram error: %s", str(msg.get("description", ""))[:200])
        except Exception as exc:
            log.info("deepgram stream closed: %s", type(exc).__name__)

    async def _on_results(self, msg: dict[str, Any], on_result: OnResult) -> None:
        alternatives = (msg.get("channel") or {}).get("alternatives") or [{}]
        text = str(alternatives[0].get("transcript", "")).strip()
        langs = alternatives[0].get("languages")
        if isinstance(langs, list) and langs:
            self._language = str(langs[0])
        if msg.get("is_final"):
            if text:
                self._finals.append(text)
            if msg.get("speech_final"):
                await self._end_turn(on_result)
            elif self._finals:
                await on_result(SttResult(" ".join(self._finals), False, self._language))
        elif text:
            await on_result(SttResult(" ".join([*self._finals, text]), False, self._language))

    async def _end_turn(self, on_result: OnResult) -> None:
        if not self._finals:
            return
        text = " ".join(self._finals)
        self._finals = []
        await on_result(SttResult(text, True, self._language, True))

    async def feed(self, pcm: bytes) -> None:
        if self._ws is not None:
            await self._ws.send(pcm)

    async def finish(self) -> None:
        """Flush pending audio and wait briefly for the last results, then close."""
        if self._ws is None:
            return
        try:
            await self._ws.send(json.dumps({"type": "CloseStream"}))
            if self._reader is not None:
                async with asyncio.timeout(3.0):
                    await self._reader
        except Exception as exc:
            log.debug("deepgram stream did not close cleanly: %s", type(exc).__name__)
        finally:
            await self.close()

    async def close(self) -> None:
        if self._reader is not None and not self._reader.done():
            self._reader.cancel()
        if self._ws is not None:
            try:
                await self._ws.close()
            except Exception as exc:
                log.debug("deepgram close failed: %s", type(exc).__name__)
            self._ws = None
