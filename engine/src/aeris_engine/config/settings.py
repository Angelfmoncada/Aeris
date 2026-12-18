"""Configuration Manager: typed settings persisted as TOML in the user's config directory."""

from __future__ import annotations

import logging
import threading
import tomllib
from pathlib import Path
from typing import Any, Literal

import tomli_w
from pydantic import BaseModel, ConfigDict, Field, ValidationError, field_validator

from aeris_engine.providers.spec import parse_spec

log = logging.getLogger(__name__)

Mode = Literal["guide", "preview", "background", "control"]


class _Section(BaseModel):
    model_config = ConfigDict(extra="forbid", validate_assignment=True)


class AgentSettings(_Section):
    default_mode: Mode = "background"
    max_steps: int = Field(40, ge=1, le=200)
    max_seconds: int = Field(300, ge=10, le=3600)
    max_actions_per_turn: int = Field(8, ge=1, le=20)
    max_no_progress: int = Field(4, ge=1, le=20)
    max_retries_per_step: int = Field(2, ge=0, le=5)
    language: str = Field("auto", max_length=16)
    screenshots_to_model: bool = True
    max_image_edge: int = Field(1280, ge=512, le=2560)
    image_quality: int = Field(80, ge=40, le=95)
    elements_max: int = Field(250, ge=20, le=1500)
    verify_with_model: bool = True
    instant_commands: bool = True
    settle_timeout_ms: int = Field(2500, ge=200, le=15000)


class ModelSettings(_Section):
    planner: str = Field("anthropic:claude-sonnet-5-5", max_length=200)
    decision: str = Field("anthropic:claude-haiku-5-5", max_length=200)
    vision: str = Field("", max_length=200, description="Empty: use the planner model.")
    temperature: float = Field(0.2, ge=0.0, le=1.5)
    max_tokens: int = Field(1200, ge=128, le=16000)
    request_timeout_s: float = Field(60.0, ge=5.0, le=600.0)

    @field_validator("planner", "decision", "vision")
    @classmethod
    def _spec(cls, value: str) -> str:
        if value:
            parse_spec(value)  # raises ValueError for unknown providers or a missing model name
        return value


class ProviderSettings(_Section):
    openai_base: str = "https://api.openai.com/v1"
    anthropic_base: str = "https://api.anthropic.com/v1"
    gemini_base: str = "https://generativelanguage.googleapis.com/v1beta"
    openrouter_base: str = "https://openrouter.ai/api/v1"
    ollama_base: str = "http://127.0.0.1:11434/v1"
    lmstudio_base: str = "http://127.0.0.1:1234/v1"
    compatible_base: str = ""
    ollama_keep_alive: str = "30m"


class VoiceSettings(_Section):
    # "auto": the main model's vendor when it transcribes (Gemini, OpenAI), else local Whisper.
    stt: Literal["auto", "deepgram", "openai", "gemini", "whisper_local", "whisper_server", "off"] = "auto"
    stt_model: str = Field("", max_length=100)
    stt_language: str = Field("auto", max_length=16)
    whisper_server_url: str = "http://127.0.0.1:8178/v1"
    local_whisper_model: str = Field("base", max_length=64)
    tts: Literal["native", "openai", "elevenlabs", "cartesia", "off"] = "native"
    tts_voice: str = Field("", max_length=128)
    tts_model: str = Field("", max_length=100)
    speak_replies: bool = False
    continuous_consent: bool = False
    wake_word: str = Field("aeris", max_length=32)
    vad_hangover_ms: int = Field(700, ge=200, le=3000)
    barge_in: bool = True


class PrivacySettings(_Section):
    # Password managers, kept out of capture and actions by default. The last two are macOS
    # (the Passwords app and Keychain Access), named as the macOS adapter reports processes.
    excluded_apps: list[str] = Field(
        default_factory=lambda: [
            "keepass.exe",
            "keepassxc.exe",
            "1password.exe",
            "bitwarden.exe",
            "lastpass.exe",
            "passwords",
            "keychain access",
        ]
    )
    store_history: bool = True
    history_days: int = Field(30, ge=0, le=3650)
    mcp_allow_capture: bool = False
    mcp_allow_actions: bool = False

    @field_validator("excluded_apps")
    @classmethod
    def _lower(cls, value: list[str]) -> list[str]:
        return sorted({v.strip().lower() for v in value if v.strip()})


class SafetySettings(_Section):
    confirm_medium_risk: bool = False
    rate_limit_per_sec: float = Field(5.0, ge=0.5, le=50.0)
    allow_open_url: bool = True
    goal_alignment_check: bool = True


class ServerSettings(_Section):
    port: int = Field(0, ge=0, le=65535, description="0 picks a free port.")


class Settings(_Section):
    agent: AgentSettings = Field(default_factory=AgentSettings)
    models: ModelSettings = Field(default_factory=ModelSettings)
    providers: ProviderSettings = Field(default_factory=ProviderSettings)
    voice: VoiceSettings = Field(default_factory=VoiceSettings)
    privacy: PrivacySettings = Field(default_factory=PrivacySettings)
    safety: SafetySettings = Field(default_factory=SafetySettings)
    server: ServerSettings = Field(default_factory=ServerSettings)


def _merge(base: dict[str, Any], patch: dict[str, Any]) -> dict[str, Any]:
    out = dict(base)
    for key, value in patch.items():
        if isinstance(value, dict) and isinstance(out.get(key), dict):
            out[key] = _merge(out[key], value)
        else:
            out[key] = value
    return out


class SettingsStore:
    """Thread-safe settings holder with atomic persistence."""

    def __init__(self, path: Path | None) -> None:
        self._path = path
        self._lock = threading.Lock()
        self._settings = self._load()

    def _load(self) -> Settings:
        if self._path is None or not self._path.is_file():
            return Settings()
        try:
            with self._path.open("rb") as fh:
                data = tomllib.load(fh)
            return Settings.model_validate(data)
        except (OSError, tomllib.TOMLDecodeError, ValidationError) as exc:
            log.error("settings file is invalid, using defaults: %s", exc)
            return Settings()

    @property
    def current(self) -> Settings:
        with self._lock:
            return self._settings

    def update(self, patch: dict[str, Any]) -> Settings:
        with self._lock:
            merged = _merge(self._settings.model_dump(), patch)
            new = Settings.model_validate(merged)  # raises ValidationError on bad input
            self._settings = new
            self._save(new)
            return new

    def _save(self, settings: Settings) -> None:
        if self._path is None:
            return
        self._path.parent.mkdir(parents=True, exist_ok=True)
        tmp = self._path.with_suffix(".tmp")
        with tmp.open("wb") as fh:
            tomli_w.dump(settings.model_dump(), fh)
        tmp.replace(self._path)
