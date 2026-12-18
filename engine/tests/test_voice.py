"""Voice pipeline: PCM helpers, VAD, wake word, push-to-talk and spoken replies over the real protocol."""

from __future__ import annotations

import asyncio
import json
import math
import struct
import wave
from collections.abc import AsyncGenerator
from io import BytesIO
from typing import Any

import pytest

from aeris_engine.protocol import media
from aeris_engine.protocol.rpc import FORBIDDEN, UNAVAILABLE, RpcError
from aeris_engine.voice.audio import PcmAligner, duration_ms, rms_db, to_wav
from aeris_engine.voice.manager import strip_wake_word
from aeris_engine.voice.stt import SttResult
from aeris_engine.voice.vad import EnergyVad
from tests.conftest import EngineFactory
from tests.fakes import FakeHost

RATE = 16000


def tone(ms: int, amplitude: int = 8000, freq: float = 220.0) -> bytes:
    n = RATE * ms // 1000
    return b"".join(struct.pack("<h", int(amplitude * math.sin(2 * math.pi * freq * i / RATE))) for i in range(n))


def silence(ms: int) -> bytes:
    return b"\x00\x00" * (RATE * ms // 1000)


def test_pcm_helpers() -> None:
    assert rms_db(silence(20)) == -100.0
    assert -10.0 < rms_db(tone(20, 32000)) < 0.0
    assert duration_ms(silence(500), RATE) == 500.0
    with wave.open(BytesIO(to_wav(tone(100), RATE))) as wav:
        assert (wav.getframerate(), wav.getnchannels(), wav.getnframes()) == (RATE, 1, 1600)


def test_pcm_aligner_keeps_whole_samples() -> None:
    aligner = PcmAligner(7)
    assert aligner.push(b"\x01\x02\x03") == []
    assert aligner.push(b"\x04\x05\x06\x07") == [b"\x01\x02\x03\x04\x05\x06"]
    assert aligner.flush() == b""  # one dangling byte is not a sample
    assert aligner.push(b"\x08\x09") == []


def test_vad_detects_speech_and_ignores_clicks() -> None:
    vad = EnergyVad(sample_rate=RATE, hangover_ms=300)
    assert vad.process(silence(400)) == []
    assert vad.process(tone(40)) == []  # shorter than min_speech_ms
    assert vad.process(silence(100)) == []
    events = []
    for chunk in (tone(600), silence(500)):
        for i in range(0, len(chunk), 640):  # 20 ms pieces, like a microphone
            events += vad.process(chunk[i : i + 640])
    assert events == ["start", "end"]
    assert not vad.speaking


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        ("Aeris, abre el bloc de notas", "abre el bloc de notas"),
        ("Oye Aeris abre Excel", "abre Excel"),
        ("hey AERIS: open notepad", "open notepad"),
        ("Ok, Aéris, copia esto", "copia esto"),
        ("abre Excel", "abre Excel"),
        ("Aerisito no cuenta", "Aerisito no cuenta"),
        ("\u2026Aeris, abre Excel", "abre Excel"),  # NFKD turns the ellipsis into three characters
    ],
)
def test_strip_wake_word(text: str, expected: str) -> None:
    assert strip_wake_word(text, "aeris") == expected


class FakeStt:
    streaming = False

    def __init__(self, text: str, language: str = "es") -> None:
        self.text = text
        self.language = language
        self.calls: list[tuple[int, int, str | None]] = []

    async def transcribe(self, pcm: bytes, sample_rate: int, language: str | None) -> SttResult:
        self.calls.append((len(pcm), sample_rate, language))
        return SttResult(self.text, True, self.language, True)


class FakeTts:
    sample_rate = 24000

    def __init__(self) -> None:
        self.texts: list[str] = []

    async def stream(self, text: str, language: str | None) -> AsyncGenerator[bytes, None]:
        self.texts.append(text)
        for _ in range(3):
            await asyncio.sleep(0)
            yield b"\x10\x00" * 1500  # 62.5 ms per chunk at 24 kHz


async def send_audio(host: FakeHost, stream_id: str, pcm: bytes, chunk_ms: int = 100) -> None:
    size = RATE * chunk_ms // 1000 * 2
    assert host.client.peer is not None
    for seq, offset in enumerate(range(0, len(pcm), size)):
        header = {
            "stream_id": stream_id,
            "seq": seq,
            "ts_ms": seq * chunk_ms,
            "sample_rate": RATE,
            "channels": 1,
            "encoding": "pcm_s16le",
        }
        await host.client.peer.send_binary(media.encode(media.MediaKind.AUDIO_IN, header, pcm[offset : offset + size]))


async def test_stt_off_is_reported(make_engine: EngineFactory) -> None:
    engine = await make_engine()
    host = await engine.host()
    try:
        with pytest.raises(RpcError) as info:
            await host.client.request("voice.start", {"mode": "push_to_talk"})
        assert info.value.code == UNAVAILABLE
    finally:
        await host.close()


async def test_continuous_listening_needs_consent(make_engine: EngineFactory) -> None:
    engine = await make_engine(settings={"voice": {"stt": "whisper_server"}})
    host = await engine.host()
    try:
        with pytest.raises(RpcError) as info:
            await host.client.request("voice.start", {"mode": "continuous"})
        assert info.value.code == FORBIDDEN
    finally:
        await host.close()


async def test_push_to_talk_starts_a_task(make_engine: EngineFactory, monkeypatch: pytest.MonkeyPatch) -> None:
    engine = await make_engine(
        responses=[json.dumps({"op": "done", "summary": "Hecho por voz."})],
        settings={"voice": {"stt": "whisper_server"}},
    )
    stt = FakeStt("Escribe hola en el documento")
    monkeypatch.setattr(engine.app.voice, "_make_stt", lambda: stt)
    host = await engine.host()
    try:
        started = await host.client.request("voice.start", {"mode": "push_to_talk", "language": "es"})
        stream_id = started["stream_id"]
        await send_audio(host, stream_id, silence(200) + tone(600) + silence(200))
        await asyncio.sleep(0.05)
        assert await host.client.request("voice.stop", {"stream_id": stream_id}) == {"ok": True}
        assert stt.calls == [(RATE * 2, RATE, "es")]  # all 1000 ms of audio, nothing dropped
        transcripts = host.methods("transcript")
        assert transcripts == [
            {"text": "Escribe hola en el documento", "final": True, "stream_id": stream_id, "language": "es"}
        ]
        task = engine.app.tasks.current
        assert task is not None and task.source == "voice" and task.language == "es"
        summary = await engine.wait_task(task.task_id)
        assert summary["state"] == "completed"
        assert engine.app.telemetry.values("stt_ms")
    finally:
        await host.close()


async def test_cancelled_push_to_talk_is_discarded(make_engine: EngineFactory, monkeypatch: pytest.MonkeyPatch) -> None:
    engine = await make_engine(settings={"voice": {"stt": "whisper_server"}})
    stt = FakeStt("no debería oírse")
    monkeypatch.setattr(engine.app.voice, "_make_stt", lambda: stt)
    host = await engine.host()
    try:
        stream_id = (await host.client.request("voice.start", {"mode": "push_to_talk"}))["stream_id"]
        await send_audio(host, stream_id, tone(800))
        await asyncio.sleep(0.05)
        await host.client.request("voice.stop", {"stream_id": stream_id, "cancel": True})
        assert stt.calls == []
        assert engine.app.tasks.current is None
    finally:
        await host.close()


async def test_continuous_mode_requires_the_wake_word(
    make_engine: EngineFactory, monkeypatch: pytest.MonkeyPatch
) -> None:
    engine = await make_engine(settings={"voice": {"stt": "whisper_server", "continuous_consent": True}})
    stt = FakeStt("y entonces le dije que copie el informe")
    monkeypatch.setattr(engine.app.voice, "_make_stt", lambda: stt)
    host = await engine.host()
    try:
        stream_id = (await host.client.request("voice.start", {"mode": "continuous"}))["stream_id"]
        await send_audio(host, stream_id, silence(400) + tone(700) + silence(1000))
        await asyncio.sleep(0.1)
        assert len(stt.calls) == 1
        assert engine.app.tasks.current is None  # a conversation in the room is not a command

        stt.text = "Aeris, copia esto"
        await send_audio(host, stream_id, tone(700) + silence(1000))
        await asyncio.sleep(0.1)
        await host.client.request("voice.stop", {"stream_id": stream_id})
        task = engine.app.tasks.current
        assert task is not None and task.text == "copia esto"
        assert (await engine.wait_task(task.task_id))["state"] == "completed"
        assert host.ui.executed[0]["action"] == {"op": "key", "keys": "ctrl+c"}
    finally:
        await host.close()


async def test_spoken_reply_streams_audio_and_barge_in_stops_it(
    make_engine: EngineFactory, monkeypatch: pytest.MonkeyPatch
) -> None:
    engine = await make_engine(settings={"voice": {"tts": "openai", "speak_replies": True}})
    tts = FakeTts()
    monkeypatch.setattr(engine.app.voice, "_make_tts", lambda: tts)
    host = await engine.host()
    try:
        await engine.app.voice.speak("Hola, ya terminé.", "es")
        await asyncio.sleep(0.2)
        assert tts.texts == ["Hola, ya terminé."]
        headers: list[dict[str, Any]] = host.audio_out
        assert [h["seq"] for h in headers] == list(range(len(headers)))
        assert headers[-1]["last"] is True and all(h["sample_rate"] == 24000 for h in headers)
        assert engine.app.telemetry.values("tts_first_audio_ms")
        assert host.methods("agent.status")[-1]["state"] == "idle"

        await engine.app.voice.speak("Otra respuesta más larga.", "es")
        await engine.app.voice.on_speech_start()  # the user talks over Aeris
        await asyncio.sleep(0.05)
        assert host.methods("audio.stop")
    finally:
        await host.close()


async def until(predicate: Any, timeout: float = 5.0) -> None:
    """Wait for background streaming instead of sleeping a fixed time (slow CI machines)."""
    async with asyncio.timeout(timeout):
        while not predicate():
            await asyncio.sleep(0.01)


async def test_barge_in_stops_a_reply_that_already_finished_streaming(
    make_engine: EngineFactory, monkeypatch: pytest.MonkeyPatch
) -> None:
    engine = await make_engine(settings={"voice": {"tts": "openai", "speak_replies": True}})
    monkeypatch.setattr(engine.app.voice, "_make_tts", FakeTts)
    host = await engine.host()
    try:
        await engine.app.voice.speak("Hola, ya terminé.", "es")
        # Streaming is faster than playback: the host may still be playing the whole reply.
        await until(lambda: bool(host.audio_out) and host.audio_out[-1]["last"] is True)
        stream_id = host.audio_out[0]["stream_id"]
        await engine.app.voice.on_speech_start()
        await until(lambda: bool(host.methods("audio.stop")))
        assert host.methods("audio.stop") == [{"stream_id": stream_id}]
        await engine.app.voice.on_speech_start()
        await asyncio.sleep(0.05)
        assert len(host.methods("audio.stop")) == 1  # nothing left to stop
    finally:
        await host.close()


async def test_native_speech_uses_the_host(make_engine: EngineFactory) -> None:
    engine = await make_engine(settings={"voice": {"tts": "native", "speak_replies": True}})
    host = await engine.host()
    try:
        await engine.app.voice.speak("Listo.", "es")
        assert host.spoken == ["Listo."]
        # The user talks over it: the host is told to stop the system voice too.
        await engine.app.voice.on_speech_start()
        await asyncio.sleep(0.05)
        stops = host.methods("audio.stop")
        assert len(stops) == 1 and stops[0]["stream_id"].startswith("tts")
    finally:
        await host.close()
