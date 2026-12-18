"""Audio Engine orchestration: microphone streams, VAD, recognition, turn-taking, speech output, barge-in.

The microphone is only heard after the user starts a stream in the desktop app (push-to-talk or
continuous mode with explicit consent); the host shows a visible indicator while it is open.
"""

from __future__ import annotations

import asyncio
import logging
import re
from collections import deque
from contextlib import aclosing, suppress
from typing import TYPE_CHECKING, Any

from aeris_engine.agent.decision import DecisionEngine
from aeris_engine.config.settings import Settings
from aeris_engine.protocol.rpc import FORBIDDEN, UNAVAILABLE, RpcError
from aeris_engine.providers.base import ProviderError
from aeris_engine.util.ids import Counter, mono_ms
from aeris_engine.util.text import clean_untrusted, fold
from aeris_engine.voice.audio import PcmAligner, duration_ms
from aeris_engine.voice.stt import BatchTranscriber, DeepgramStream, LocalWhisper, SttResult
from aeris_engine.voice.tts import CartesiaTts, ElevenLabsTts, OpenAITts
from aeris_engine.voice.vad import EnergyVad

if TYPE_CHECKING:
    from aeris_engine.app import EngineApp

log = logging.getLogger(__name__)

MAX_UTTERANCE_MS = 60_000
_PREROLL_FRAMES = 15


def strip_wake_word(text: str, wake_word: str) -> str:
    if not wake_word:
        return text.strip()
    pattern = re.compile(rf"^\W*(?:hey|oye|hola|ok)?\W*{re.escape(fold(wake_word))}(?![^\W_])\W*", re.IGNORECASE)
    # Folding can change the length (casefold "ß" -> "ss", NFKD ligatures): map folded positions back.
    folded_chars: list[str] = []
    origin: list[int] = []
    for index, ch in enumerate(text):
        for folded_ch in fold(ch):
            folded_chars.append(folded_ch)
            origin.append(index)
    match = pattern.match("".join(folded_chars))
    if not match or match.end() == 0:
        return text.strip()
    return text[origin[match.end() - 1] + 1 :].strip()


class MicStream:
    def __init__(
        self,
        voice: VoiceManager,
        stream_id: str,
        mode: str,
        language: str | None,
        sample_rate: int,
        stt: Any,
        hangover_ms: int,
    ) -> None:
        self.voice = voice
        self.stream_id = stream_id
        self.mode = mode
        self.language = language
        self.sample_rate = sample_rate
        self.stt = stt
        self.vad = EnergyVad(sample_rate=sample_rate, hangover_ms=hangover_ms)
        self.queue: asyncio.Queue[bytes | None] = asyncio.Queue(maxsize=500)
        self.buffer = bytearray()
        self.preroll: deque[bytes] = deque(maxlen=_PREROLL_FRAMES)
        self.in_speech = False
        self.dropped = 0
        self.cancelled = False
        self.task: asyncio.Task[None] | None = None

    def push(self, pcm: bytes) -> None:
        try:
            self.queue.put_nowait(pcm)
        except asyncio.QueueFull:
            self.dropped += 1

    async def run(self) -> None:
        try:
            if self.stt.streaming:
                await self.stt.open(self.sample_rate, self.language, self._on_stream_result)
            while True:
                chunk = await self.queue.get()
                if chunk is None:
                    break
                await self._chunk(chunk)
            if not self.cancelled:
                await self._end_utterance(final_flush=True)
        except ProviderError as exc:
            await self.voice.report_error(exc)
        except asyncio.CancelledError:
            raise
        except Exception:
            log.exception("voice stream failed")
        finally:
            if self.stt.streaming:
                with suppress(Exception):
                    await self.stt.close()

    async def _chunk(self, chunk: bytes) -> None:
        for event in self.vad.process(chunk):
            if event == "start":
                self.in_speech = True
                await self.voice.on_speech_start()
                if not self.stt.streaming and self.mode == "continuous":
                    self.buffer = bytearray(b"".join(self.preroll))
            elif event == "end" and self.mode == "continuous":
                self.in_speech = False
                if not self.stt.streaming:
                    self.buffer.extend(chunk)
                    await self._end_utterance()
                    return
        if self.stt.streaming:
            await self.stt.feed(chunk)
            return
        if self.mode == "push_to_talk" or self.in_speech:
            self.buffer.extend(chunk)
            if duration_ms(bytes(self.buffer), self.sample_rate) > MAX_UTTERANCE_MS:
                await self._end_utterance()
        else:
            self.preroll.append(chunk)

    async def _end_utterance(self, final_flush: bool = False) -> None:
        if self.stt.streaming:
            if final_flush:
                await self.stt.finish()
            return
        pcm = bytes(self.buffer)
        self.buffer = bytearray()
        if duration_ms(pcm, self.sample_rate) < 250:
            return
        started = mono_ms()
        result = await self.stt.transcribe(pcm, self.sample_rate, self.language)
        self.voice.app.telemetry.observe("stt_ms", mono_ms() - started)
        await self.voice.on_result(self, result)

    async def _on_stream_result(self, result: SttResult) -> None:
        await self.voice.on_result(self, result)


class VoiceManager:
    def __init__(self, app: EngineApp) -> None:
        self.app = app
        self._ids = Counter("mic")
        self._tts_ids = Counter("tts")
        self.stream: MicStream | None = None
        self._speech: asyncio.Task[None] | None = None
        self._speech_id: str | None = None
        # The last speech handed to the host. Streaming ends long before playback does, so the
        # host may still be playing it: stop_speaking() always tells the host to stop it.
        self._played_id: str | None = None

    @property
    def settings(self) -> Settings:
        return self.app.settings.current

    # ------------------------------------------------------------------ microphone
    def _make_stt(self) -> Any:
        v = self.settings.voice
        secrets = self.app.secrets
        if v.stt == "deepgram":
            return DeepgramStream(secrets.get("deepgram"), v.stt_model or "nova-3")
        if v.stt == "openai":
            return BatchTranscriber(
                self.settings.providers.openai_base, secrets.get("openai"), v.stt_model or "gpt-transcribe", "openai"
            )
        if v.stt == "whisper_server":
            return BatchTranscriber(v.whisper_server_url, None, v.stt_model or "whisper-1", "whisper_server")
        if v.stt == "whisper_local":
            return LocalWhisper(v.local_whisper_model)
        raise RpcError(UNAVAILABLE, "speech recognition is off; choose a provider in Settings → Voice")

    async def start(self, mode: str, language: str | None, sample_rate: int) -> str:
        v = self.settings.voice
        if mode == "continuous" and not v.continuous_consent:
            raise RpcError(FORBIDDEN, "continuous listening needs your consent in Settings → Voice")
        stt = self._make_stt()
        if self.stream is not None:
            await self.stop(self.stream.stream_id, cancel=True)
        lang = language or (None if v.stt_language == "auto" else v.stt_language)
        stream = MicStream(self, self._ids.next(), mode, lang, sample_rate, stt, v.vad_hangover_ms)
        stream.task = asyncio.create_task(stream.run(), name=f"aeris-voice-{stream.stream_id}")
        self.stream = stream
        await self.app.emit("agent.status", {"state": "listening"})
        return stream.stream_id

    async def stop(self, stream_id: str, cancel: bool = False) -> bool:
        stream = self.stream
        if stream is None or stream.stream_id != stream_id:
            return False
        self.stream = None
        stream.cancelled = cancel
        try:
            stream.queue.put_nowait(None)
        except asyncio.QueueFull:
            if stream.task is not None:
                stream.task.cancel()
        if stream.task is not None:
            done, _ = await asyncio.wait({stream.task}, timeout=30.0)
            if not done:
                stream.task.cancel()
        if stream.dropped:
            log.warning("voice stream %s dropped %d audio chunks", stream_id, stream.dropped)
        if self.app.tasks.active is None:
            await self.app.emit("agent.status", {"state": "idle"})
        return True

    def on_audio(self, header: dict[str, Any], pcm: bytes) -> None:
        stream = self.stream
        if stream is None or header.get("stream_id") != stream.stream_id:
            return
        if header.get("sample_rate") != stream.sample_rate:
            return
        stream.push(pcm)

    async def on_speech_start(self) -> None:
        if self.settings.voice.barge_in:
            await self.stop_speaking()

    async def on_result(self, stream: MicStream, result: SttResult) -> None:
        text = clean_untrusted(result.text, 4000)
        params: dict[str, Any] = {"text": text, "final": result.final, "stream_id": stream.stream_id}
        if result.language:
            params["language"] = result.language[:16]
        await self.app.emit("transcript", params)
        if not (result.final and text):
            return
        if stream.mode == "continuous":
            decision = DecisionEngine(self.app.providers.try_get("decision"))
            judged = await decision.is_addressed(text, self.settings.voice.wake_word)
            if not judged.yes:
                log.info("utterance not addressed to Aeris; ignored")
                return
            text = strip_wake_word(text, self.settings.voice.wake_word)
            if not text:
                return
        try:
            await self.app.tasks.start(
                text,
                self.settings.agent.default_mode,
                source="voice",
                language=result.language or stream.language,
                origin_role="host",
            )
        except RpcError as exc:
            await self.app.emit("engine.error", {"code": "voice_task", "message": exc.message[:1000]})

    async def report_error(self, exc: ProviderError) -> None:
        log.warning("speech recognition error: %s", exc)
        await self.app.emit("engine.error", {"code": "stt_error", "message": exc.clean_message[:1000]})

    # ------------------------------------------------------------------ speech output
    def _make_tts(self) -> Any:
        v = self.settings.voice
        secrets = self.app.secrets
        if v.tts == "openai":
            return OpenAITts(self.settings.providers.openai_base, secrets.get("openai"), v.tts_voice, v.tts_model)
        if v.tts == "elevenlabs":
            return ElevenLabsTts(secrets.get("elevenlabs"), v.tts_voice, v.tts_model)
        if v.tts == "cartesia":
            return CartesiaTts(secrets.get("cartesia"), v.tts_voice, v.tts_model)
        return None

    async def speak(self, text: str, language: str) -> None:
        v = self.settings.voice
        host = self.app.host
        if not v.speak_replies or v.tts == "off" or host is None or not host.connected:
            return
        await self.stop_speaking()
        lang = None if language in ("", "auto") else language
        if v.tts == "native":
            if host.has("speech.native"):
                # An id for audio.stop, so barge-in and stops also silence the system voice.
                self._played_id = self._tts_ids.next()
                with suppress(RpcError):
                    await host.speak_native(text, lang)
            return
        if not host.has("audio.out"):
            return
        try:
            engine = self._make_tts()
        except ProviderError as exc:
            await self.app.emit("engine.error", {"code": "tts_error", "message": exc.clean_message[:1000]})
            return
        speech_id = self._tts_ids.next()
        self._speech_id = speech_id
        self._played_id = speech_id
        self._speech = asyncio.create_task(self._play(engine, speech_id, text, lang))

    async def _play(self, engine: Any, speech_id: str, text: str, language: str | None) -> None:
        host = self.app.host
        if host is None:
            return
        aligner = PcmAligner(engine.sample_rate // 10 * 2)  # 100 ms chunks
        seq = 0
        started = mono_ms()
        first = True
        try:
            await self.app.emit("agent.status", {"state": "speaking"})
            async with aclosing(engine.stream(text, language)) as chunks:
                async for data in chunks:
                    if first:
                        self.app.telemetry.observe("tts_first_audio_ms", mono_ms() - started)
                        first = False
                    for chunk in aligner.push(data):
                        await host.send_audio(speech_id, seq, chunk, engine.sample_rate, False)
                        seq += 1
            await host.send_audio(speech_id, seq, aligner.flush(), engine.sample_rate, True)
        except ProviderError as exc:
            await self.app.emit("engine.error", {"code": "tts_error", "message": exc.clean_message[:1000]})
        except Exception:
            log.exception("speech playback failed")
        finally:
            if self._speech_id == speech_id:
                self._speech_id = None
                if self.app.tasks.active is None:
                    with suppress(Exception):
                        await self.app.emit("agent.status", {"state": "idle"})

    async def stop_speaking(self) -> None:
        task, speech_id = self._speech, self._speech_id or self._played_id
        self._speech, self._speech_id, self._played_id = None, None, None
        if task is not None and not task.done():
            task.cancel()
            with suppress(asyncio.CancelledError, Exception):
                await task
        if speech_id is not None:
            await self.app.emit("audio.stop", {"stream_id": speech_id})

    async def stop_all(self) -> None:
        if self.stream is not None:
            await self.stop(self.stream.stream_id, cancel=True)
        await self.stop_speaking()
