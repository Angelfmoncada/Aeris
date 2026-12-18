"""Speech adapters against their wire formats: batch transcription, streaming TTS and Deepgram live."""

from __future__ import annotations

import asyncio
import base64
import json
from collections.abc import Callable
from typing import Any
from urllib.parse import parse_qs, urlsplit

import httpx
import pytest
from websockets.asyncio.server import ServerConnection, serve

from aeris_engine.providers.base import ProviderError
from aeris_engine.voice import stt as stt_mod
from aeris_engine.voice import tts as tts_mod
from aeris_engine.voice.stt import (
    BatchTranscriber,
    DeepgramStream,
    GeminiTranscriber,
    LocalWhisper,
    SttResult,
    gemini_transcript,
)
from aeris_engine.voice.tts import CartesiaTts, ElevenLabsTts, OpenAITts

KEY = "test-key-0123456789abcdef"


@pytest.fixture
def transport(
    monkeypatch: pytest.MonkeyPatch,
) -> Callable[[Callable[[httpx.Request], httpx.Response]], list[httpx.Request]]:
    def install(handler: Callable[[httpx.Request], httpx.Response]) -> list[httpx.Request]:
        seen: list[httpx.Request] = []

        def record(request: httpx.Request) -> httpx.Response:
            seen.append(request)
            return handler(request)

        client = httpx.AsyncClient(transport=httpx.MockTransport(record))
        monkeypatch.setattr(stt_mod, "client_for", lambda url, timeout=60.0: client)
        monkeypatch.setattr(tts_mod, "client_for", lambda url, timeout=60.0: client)
        return seen

    return install


PCM = b"\x01\x00" * 8000  # 500 ms at 16 kHz


async def test_batch_transcription_openai(transport: Any) -> None:
    seen = transport(lambda r: httpx.Response(200, json={"text": " hola mundo ", "languages": [{"code": "es"}]}))
    stt = BatchTranscriber("https://api.openai.com/v1/", KEY, "gpt-transcribe")
    result = await stt.transcribe(PCM, 16000, "es")
    assert result == SttResult("hola mundo", True, "es", True)
    request = seen[0]
    assert str(request.url) == "https://api.openai.com/v1/audio/transcriptions"
    assert request.headers["authorization"] == f"Bearer {KEY}"
    body = request.content
    assert b'name="model"' in body and b"gpt-transcribe" in body
    assert b'name="language"' not in body  # only whisper models take a language hint
    assert b"RIFF" in body and b'filename="speech.wav"' in body


async def test_batch_transcription_local_whisper_server(transport: Any) -> None:
    seen = transport(lambda r: httpx.Response(200, json={"text": "open notepad", "language": "en"}))
    stt = BatchTranscriber("http://127.0.0.1:8178/v1", None, "whisper-1", "whisper_server")
    result = await stt.transcribe(PCM, 16000, "en")
    assert result.text == "open notepad" and result.language == "en"
    assert "authorization" not in seen[0].headers
    assert b'name="language"' in seen[0].content


async def test_batch_transcription_errors(transport: Any) -> None:
    transport(lambda r: httpx.Response(401, json={"error": {"message": "bad key"}}))
    with pytest.raises(ProviderError) as info:
        await BatchTranscriber("https://api.openai.com/v1", KEY, "gpt-transcribe").transcribe(PCM, 16000, None)
    assert info.value.kind == "auth"


async def test_local_whisper_requires_16k() -> None:
    with pytest.raises(ProviderError):
        await LocalWhisper("tiny").transcribe(PCM, 48000, None)


GEMINI = "https://generativelanguage.googleapis.com/v1beta"


def gemini_reply(*parts: dict[str, Any]) -> dict[str, Any]:
    return {"candidates": [{"content": {"role": "model", "parts": list(parts)}, "finishReason": "STOP"}]}


async def test_gemini_transcription_wire(transport: Any) -> None:
    seen = transport(lambda r: httpx.Response(200, json=gemini_reply({"text": " Abre el bloc de notas "})))
    stt = GeminiTranscriber(GEMINI + "/", KEY, ["gemini-3.5-transcribe"])
    assert stt.streaming is False
    result = await stt.transcribe(PCM, 16000, "es")
    assert result == SttResult("Abre el bloc de notas", True, "es", True)
    request = seen[0]
    assert request.method == "POST"
    assert str(request.url) == f"{GEMINI}/models/gemini-3.5-transcribe:generateContent"
    assert request.headers["x-goog-api-key"] == KEY
    assert KEY not in str(request.url)  # the key never goes in the URL, where proxies log it
    body = json.loads(request.content)
    (part,) = body["contents"][0]["parts"]
    assert part["inline_data"]["mime_type"] == "audio/wav"
    assert base64.b64decode(part["inline_data"]["data"]).startswith(b"RIFF")
    assert body["generationConfig"] == {"audioTranscriptionConfig": {"mode": "SMART", "languageCodes": ["es"]}}

    await stt.transcribe(PCM, 16000, None)  # no language: the model detects it
    assert json.loads(seen[1].content)["generationConfig"] == {"audioTranscriptionConfig": {"mode": "SMART"}}


async def test_gemini_transcription_falls_back_to_a_general_model(transport: Any) -> None:
    def reply(request: httpx.Request) -> httpx.Response:
        if "transcribe" in request.url.path:
            return httpx.Response(
                404, json={"error": {"code": 404, "message": "model not found", "status": "NOT_FOUND"}}
            )
        return httpx.Response(200, json=gemini_reply({"text": "pensando...", "thought": True}, {"text": "copia esto"}))

    seen = transport(reply)
    stt = GeminiTranscriber(GEMINI, KEY, ["gemini-3.5-transcribe", "gemini-3.8-flash"])
    result = await stt.transcribe(PCM, 16000, "es")
    assert result.text == "copia esto"  # the thought part is not the transcript
    assert [r.url.path for r in seen] == [
        "/v1beta/models/gemini-3.5-transcribe:generateContent",
        "/v1beta/models/gemini-3.8-flash:generateContent",
    ]
    body = json.loads(seen[1].content)
    instruction, audio = body["contents"][0]["parts"]
    assert instruction["text"].startswith("Transcribe the speech") and "code es" in instruction["text"]
    assert audio["inline_data"]["mime_type"] == "audio/wav"
    assert body["generationConfig"]["temperature"] == 0.0


async def test_gemini_transcription_errors(transport: Any) -> None:
    seen = transport(lambda r: httpx.Response(403, json={"error": {"code": 403, "message": "permission denied"}}))
    stt = GeminiTranscriber(GEMINI, KEY, ["gemini-3.5-transcribe", "gemini-3.8-flash"])
    with pytest.raises(ProviderError) as refused:
        await stt.transcribe(PCM, 16000, None)
    assert refused.value.kind == "auth" and len(seen) == 1  # a refused key is not tried on another model

    invalid = {
        "error": {
            "code": 400,
            "message": "API key not valid. Please pass a valid API key.",
            "status": "INVALID_ARGUMENT",
        }
    }
    seen = transport(lambda r: httpx.Response(400, json=invalid))
    with pytest.raises(ProviderError) as bad_key:
        await stt.transcribe(PCM, 16000, None)
    assert bad_key.value.kind == "auth" and len(seen) == 1
    assert KEY not in str(bad_key.value)

    with pytest.raises(ProviderError) as missing:
        GeminiTranscriber(GEMINI, None, ["gemini-3.5-transcribe"])
    assert missing.value.kind == "auth"
    # Model names go into the URL path: anything but a plain name is dropped.
    assert GeminiTranscriber(GEMINI, KEY, ["../keys", "a b", "", "gemini-3.8-flash"]).models == ["gemini-3.8-flash"]
    assert GeminiTranscriber(GEMINI, KEY, ["x?y"]).models == ["gemini-3.5-transcribe"]


def test_gemini_transcript_parsing() -> None:
    words = {"audioTranscription": {"words": [{"word": "hola"}, {"word": " mundo "}, "noise"]}}
    assert gemini_transcript(gemini_reply(words)) == "hola mundo"
    assert gemini_transcript(gemini_reply({"text": "uno"}, {"text": "dos"})) == "uno dos"
    assert gemini_transcript({"candidates": []}) == ""
    assert gemini_transcript({"candidates": [{"finishReason": "STOP"}]}) == ""  # nobody spoke
    assert gemini_transcript("not json") == ""
    with pytest.raises(ProviderError) as blocked:
        gemini_transcript({"promptFeedback": {"blockReason": "SAFETY"}})
    assert blocked.value.kind == "content_filter"


async def _collect(engine: Any, text: str = "Hola", language: str | None = "es") -> bytes:
    return b"".join([chunk async for chunk in engine.stream(text, language)])


async def test_openai_tts_wire(transport: Any) -> None:
    seen = transport(lambda r: httpx.Response(200, content=b"\x00\x01" * 100))
    audio = await _collect(OpenAITts("https://api.openai.com/v1", KEY))
    assert len(audio) == 200
    body = json.loads(seen[0].content)
    assert body == {"model": "gpt-4o-mini-tts", "input": "Hola", "voice": "alloy", "response_format": "pcm"}
    assert str(seen[0].url) == "https://api.openai.com/v1/audio/speech"


async def test_elevenlabs_tts_wire(transport: Any) -> None:
    seen = transport(lambda r: httpx.Response(200, content=b"\x00\x02" * 10))
    await _collect(ElevenLabsTts(KEY, "voice123"))
    request = seen[0]
    assert request.url.path == "/v1/text-to-speech/voice123/stream"
    assert request.url.params["output_format"] == "pcm_24000"
    assert request.headers["xi-api-key"] == KEY
    assert json.loads(request.content) == {"text": "Hola", "model_id": "eleven_flash_v2_5", "language_code": "es"}


async def test_cartesia_tts_wire(transport: Any) -> None:
    seen = transport(lambda r: httpx.Response(200, content=b"\x00\x03" * 10))
    await _collect(CartesiaTts(KEY, "voice-abc"), language=None)
    request = seen[0]
    assert str(request.url) == "https://api.cartesia.ai/tts/bytes"
    assert request.headers["cartesia-version"] == "2026-08-14"
    body = json.loads(request.content)
    assert body["model_id"] == "sonic-3.6" and body["voice"] == "voice-abc" and "language" not in body
    assert body["output_format"] == {"container": "raw", "encoding": "pcm_s16le", "sample_rate": 24000}


async def test_tts_errors(transport: Any) -> None:
    transport(lambda r: httpx.Response(429, headers={"retry-after": "1"}, json={"error": "slow"}))
    with pytest.raises(ProviderError) as info:
        await _collect(OpenAITts("https://api.openai.com/v1", KEY))
    assert info.value.kind == "rate_limit"
    for make in (
        lambda: OpenAITts("https://x", None),
        lambda: ElevenLabsTts(None, "v"),
        lambda: ElevenLabsTts(KEY, ""),
        lambda: CartesiaTts(KEY, ""),
        lambda: DeepgramStream(None),
    ):
        with pytest.raises(ProviderError):
            make()


async def test_deepgram_live_protocol() -> None:
    received: dict[str, Any] = {"audio": 0}

    def results(text: str, is_final: bool, speech_final: bool = False) -> str:
        return json.dumps(
            {
                "type": "Results",
                "is_final": is_final,
                "speech_final": speech_final,
                "channel": {"alternatives": [{"transcript": text, "languages": ["es"]}]},
            }
        )

    async def fake_deepgram(ws: ServerConnection) -> None:
        assert ws.request is not None
        received["query"] = parse_qs(urlsplit(ws.request.path).query)
        received["auth"] = ws.request.headers.get("Authorization")
        async for message in ws:
            if isinstance(message, bytes):
                received["audio"] += len(message)
                if received["audio"] == 3200:
                    await ws.send(results("abre", False))
                    await ws.send(results("abre el bloc", True))
                    await ws.send(results("de notas", True, speech_final=True))
                    await ws.send(json.dumps({"type": "SpeechStarted"}))
                continue
            if json.loads(message).get("type") == "CloseStream":
                await ws.send(results("y escribe", True))
                await ws.send(json.dumps({"type": "UtteranceEnd"}))
                await ws.close()
                return

    async with serve(fake_deepgram, "127.0.0.1", 0) as server:
        port = next(iter(server.sockets)).getsockname()[1]
        events: list[SttResult] = []

        async def on_result(result: SttResult) -> None:
            events.append(result)

        stream = DeepgramStream(KEY, "nova-3")
        stream.URL = f"ws://127.0.0.1:{port}/v1/listen"
        await stream.open(16000, None, on_result)
        await stream.feed(b"\x00" * 1600)
        await stream.feed(b"\x00" * 1600)
        async with asyncio.timeout(5):
            while not any(e.final for e in events):
                await asyncio.sleep(0.01)
        await stream.finish()

    assert received["auth"] == f"Token {KEY}"
    query = received["query"]
    assert query["model"] == ["nova-3"] and query["language"] == ["multi"] and query["encoding"] == ["linear16"]
    assert query["interim_results"] == ["true"] and query["sample_rate"] == ["16000"]
    assert [(e.text, e.final) for e in events] == [
        ("abre", False),
        ("abre el bloc", False),
        ("abre el bloc de notas", True),
        ("y escribe", False),  # final segment, turn still open: shown as a partial
        ("y escribe", True),  # UtteranceEnd closes the turn
    ]
    assert events[2].language == "es" and events[2].end_of_turn


async def test_deepgram_unreachable() -> None:
    stream = DeepgramStream(KEY)
    stream.URL = "ws://127.0.0.1:9/v1/listen"

    async def ignore(result: SttResult) -> None:
        return None

    with pytest.raises(ProviderError) as info:
        await stream.open(16000, "es", ignore)
    assert info.value.kind == "network"
