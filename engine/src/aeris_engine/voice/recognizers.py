"""Which speech recognizer serves a microphone stream.

The one chosen in Settings → Voice, when it can run here (its API key is set, or it is installed).
A cloud recognizer that cannot run is replaced by the main model's vendor, when that vendor also
transcribes (it already receives the screen and the requests), and then by local Whisper, when it
is installed. A local choice is never replaced by a cloud service. ``auto`` starts at the main
model's vendor; ``off`` turns speech recognition off.
"""

from __future__ import annotations

import logging
from dataclasses import dataclass
from typing import Any

from aeris_engine.config.secrets import SecretStore
from aeris_engine.config.settings import Settings
from aeris_engine.providers.spec import parse_spec
from aeris_engine.voice.stt import BatchTranscriber, DeepgramStream, GeminiTranscriber, LocalWhisper

log = logging.getLogger(__name__)

LABELS = {
    "deepgram": "Deepgram",
    "openai": "OpenAI",
    "gemini": "Gemini",
    "whisper_local": "local Whisper",
    "whisper_server": "the Whisper server",
}
# Main-model vendors that also transcribe speech.
_TRANSCRIBING_VENDORS = ("gemini", "openai")
# Recognizers that keep the voice on this computer, or on a server the user runs.
_LOCAL = ("whisper_local", "whisper_server")
OPENAI_MODEL = "gpt-transcribe"
# A general Gemini model that hears audio, for when the transcription model cannot be used.
GEMINI_GENERAL_MODEL = "gemini-3.8-flash"


@dataclass(frozen=True)
class Recognizer:
    name: str
    engine: Any


class NoRecognizer(Exception):
    """No speech recognizer can run here; the message says what to change."""


def choose(settings: Settings, secrets: SecretStore) -> Recognizer:
    v = settings.voice
    if v.stt == "off":
        raise NoRecognizer("Speech recognition is off. Choose a recognizer in Settings → Voice.")
    order: list[str] = [] if v.stt == "auto" else [v.stt]
    if v.stt not in _LOCAL:
        for name in (_main_vendor(settings), "whisper_local"):
            if name and name not in order:
                order.append(name)
    for name in order:
        engine = _build(name, settings, secrets, chosen=name == v.stt)
        if engine is not None:
            if v.stt not in ("auto", name):
                log.info("%s cannot run here; %s transcribes instead", v.stt, name)
            return Recognizer(name, engine)
    why = ""
    if v.stt in ("deepgram", "openai", "gemini"):
        why = f" ({LABELS[v.stt]} has no API key)"
    elif v.stt == "whisper_local":
        why = " (local Whisper is not installed)"
    raise NoRecognizer(
        f"Aeris has no speech recognizer it can use{why}. "
        "Choose one in Settings → Voice, with its API key if it needs one."
    )


def _main_vendor(settings: Settings) -> str | None:
    try:
        vendor = parse_spec(settings.models.planner).vendor
    except ValueError:
        return None
    return vendor if vendor in _TRANSCRIBING_VENDORS else None


def _build(name: str, settings: Settings, secrets: SecretStore, *, chosen: bool) -> Any | None:
    """Recognizer `name`, or None when it cannot run here. The model setting applies only to the
    recognizer the user chose."""
    v = settings.voice
    model = v.stt_model if chosen else ""
    if name == "deepgram":
        key = secrets.get("deepgram")
        return DeepgramStream(key, model or "nova-3") if key else None
    if name == "openai":
        key = secrets.get("openai")
        return BatchTranscriber(settings.providers.openai_base, key, model or OPENAI_MODEL, "openai") if key else None
    if name == "gemini":
        key = secrets.get("gemini")
        return GeminiTranscriber(settings.providers.gemini_base, key, _gemini_models(settings, model)) if key else None
    if name == "whisper_server":
        return BatchTranscriber(v.whisper_server_url, None, model or "whisper-1", "whisper_server")
    if name == "whisper_local":
        return LocalWhisper(v.local_whisper_model) if LocalWhisper.installed() else None
    return None


def _gemini_models(settings: Settings, chosen: str) -> list[str]:
    """The chosen model, then the transcription model, then a general model that hears audio: the
    main model when it is a Gemini model."""
    general = GEMINI_GENERAL_MODEL
    try:
        spec = parse_spec(settings.models.planner)
    except ValueError:
        spec = None
    if spec is not None and spec.vendor == "gemini":
        general = spec.model
    return [m for m in (chosen, GeminiTranscriber.TRANSCRIBE_MODEL, general) if m]
