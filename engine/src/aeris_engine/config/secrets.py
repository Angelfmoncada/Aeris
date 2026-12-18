"""Secret storage: OS keystore (Windows Credential Manager / macOS Keychain) with env fallback.

Secret values never leave this module except to the provider adapters that use them,
and every value read is registered with the log redactor.
"""

from __future__ import annotations

import logging
import os
from typing import Any, Literal

from aeris_engine.util.redact import forget_secret, register_secret

log = logging.getLogger(__name__)

SERVICE = "Aeris"
SecretName = Literal[
    "openai", "anthropic", "gemini", "openrouter", "deepgram", "cartesia", "elevenlabs", "openai_compatible"
]
SECRET_NAMES: tuple[str, ...] = (
    "openai",
    "anthropic",
    "gemini",
    "openrouter",
    "deepgram",
    "cartesia",
    "elevenlabs",
    "openai_compatible",
)
ENV_VARS: dict[str, tuple[str, ...]] = {
    "openai": ("OPENAI_API_KEY",),
    "anthropic": ("ANTHROPIC_API_KEY",),
    "gemini": ("GEMINI_API_KEY", "GOOGLE_API_KEY"),
    "openrouter": ("OPENROUTER_API_KEY",),
    "deepgram": ("DEEPGRAM_API_KEY",),
    "cartesia": ("CARTESIA_API_KEY",),
    "elevenlabs": ("ELEVENLABS_API_KEY",),
    "openai_compatible": ("AERIS_COMPATIBLE_API_KEY",),
}


class SecretStore:
    def __init__(self, use_keyring: bool = True, service: str = SERVICE) -> None:
        self._use_keyring = use_keyring
        self._service = service  # keystore entry prefix; tests use their own, never the user's
        self._keyring_ok: bool | None = None

    def _keyring(self) -> Any:
        if not self._use_keyring:
            return None
        try:
            import keyring

            if self._keyring_ok is None:
                backend = keyring.get_keyring()
                self._keyring_ok = "fail" not in type(backend).__module__
                if not self._keyring_ok:
                    log.warning("no OS keystore available; secrets fall back to environment variables")
            return keyring if self._keyring_ok else None
        except Exception as exc:
            log.warning("keyring unavailable: %s", type(exc).__name__)
            self._keyring_ok = False
            return None

    def get(self, name: str) -> str | None:
        if name not in SECRET_NAMES:
            raise ValueError(f"unknown secret {name}")
        kr = self._keyring()
        if kr is not None:
            try:
                value = kr.get_password(self._service, name)
            except Exception as exc:
                log.warning("keystore read failed for %s: %s", name, type(exc).__name__)
                value = None
            if value:
                secret = str(value)
                register_secret(secret)
                return secret
        for var in ENV_VARS.get(name, ()):
            value = os.environ.get(var)
            if value:
                register_secret(value)
                return value
        return None

    def source(self, name: str) -> Literal["keystore", "environment", "none"]:
        kr = self._keyring()
        if kr is not None:
            try:
                if kr.get_password(self._service, name):
                    return "keystore"
            except Exception as exc:
                log.debug("keystore lookup failed: %s", type(exc).__name__)
        if any(os.environ.get(var) for var in ENV_VARS.get(name, ())):
            return "environment"
        return "none"

    def set(self, name: str, value: str) -> None:
        if name not in SECRET_NAMES:
            raise ValueError(f"unknown secret {name}")
        value = value.strip()
        if not value or len(value) > 4096 or any(ch in value for ch in "\r\n\x00"):
            raise ValueError("invalid secret value")
        kr = self._keyring()
        if kr is None:
            raise RuntimeError("no OS keystore available to store secrets")
        register_secret(value)
        kr.set_password(self._service, name, value)

    def delete(self, name: str) -> None:
        if name not in SECRET_NAMES:
            raise ValueError(f"unknown secret {name}")
        kr = self._keyring()
        if kr is None:
            return
        try:
            old = kr.get_password(self._service, name)
            kr.delete_password(self._service, name)
            if old:
                forget_secret(old)
        except Exception as exc:  # PasswordDeleteError when missing
            log.debug("delete %s: %s", name, type(exc).__name__)
