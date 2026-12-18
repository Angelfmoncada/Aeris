"""Opt-in tests against real systems, deselected by default (see addopts in pyproject.toml).

uv run pytest -m windows_e2e   # the Windows Credential Manager
uv run pytest -m live_ollama   # a local Ollama server with at least one model
"""

from __future__ import annotations

import secrets as pysecrets
import sys

import pytest

from aeris_engine.config.secrets import SecretStore
from aeris_engine.config.settings import Settings
from aeris_engine.providers.base import GenerationConfig, Message, ProviderError
from aeris_engine.providers.registry import create_provider
from aeris_engine.util.redact import redact


@pytest.mark.windows_e2e
@pytest.mark.skipif(sys.platform != "win32", reason="needs the Windows Credential Manager")
def test_secrets_roundtrip_through_the_windows_credential_manager() -> None:
    import keyring

    assert type(keyring.get_keyring()).__name__ == "WinVaultKeyring"
    service = f"Aeris-test-{pysecrets.token_hex(6)}"  # its own entries, never the user's keys
    store = SecretStore(service=service)
    value = f"test-{pysecrets.token_hex(16)}"
    try:
        store.set("deepgram", value)
        assert keyring.get_password(service, "deepgram") == value  # really in the OS store
        assert store.get("deepgram") == value
        assert store.source("deepgram") == "keystore"
        assert value not in redact(f"key {value}")  # a stored value never reaches a log
    finally:
        store.delete("deepgram")
    assert keyring.get_password(service, "deepgram") is None


@pytest.mark.live_ollama
async def test_ollama_lists_models_and_answers() -> None:
    settings = Settings()
    store = SecretStore(use_keyring=False)
    try:
        models = await create_provider("ollama:probe", settings, store).list_models()
    except ProviderError as exc:
        pytest.skip(f"no Ollama server at {settings.providers.ollama_base} ({exc.kind})")
    if not models:
        pytest.skip("the Ollama server has no models")
    provider = create_provider(f"ollama:{models[0].id}", settings, store)
    reply = await provider.complete(
        [Message.text("user", "Reply with the single word OK.")], GenerationConfig(max_tokens=16, temperature=0.0)
    )
    assert reply.strip()
