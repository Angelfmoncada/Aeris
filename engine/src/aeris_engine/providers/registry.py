"""Model spec parsing ('provider:model') and provider construction."""

from __future__ import annotations

from typing import Any

from aeris_engine.config.secrets import SecretStore
from aeris_engine.config.settings import Settings
from aeris_engine.providers.anthropic import AnthropicProvider
from aeris_engine.providers.base import ProviderError
from aeris_engine.providers.gemini import GeminiProvider
from aeris_engine.providers.mock import MockProvider
from aeris_engine.providers.openai_compat import OpenAICompatProvider
from aeris_engine.providers.spec import ALIASES, VENDORS, ModelSpec, parse_spec

__all__ = ["ALIASES", "VENDORS", "ModelSpec", "base_url_for", "create_provider", "parse_spec"]

_SECRET_FOR = {
    "openai": "openai",
    "anthropic": "anthropic",
    "gemini": "gemini",
    "openrouter": "openrouter",
    "compatible": "openai_compatible",
}


def base_url_for(vendor: str, settings: Settings) -> str:
    p = settings.providers
    return {
        "openai": p.openai_base,
        "anthropic": p.anthropic_base,
        "gemini": p.gemini_base,
        "openrouter": p.openrouter_base,
        "ollama": p.ollama_base,
        "lmstudio": p.lmstudio_base,
        "compatible": p.compatible_base,
    }.get(vendor, "")


def create_provider(spec: str | ModelSpec, settings: Settings, secrets: SecretStore) -> Any:
    ms = spec if isinstance(spec, ModelSpec) else parse_spec(spec)
    timeout = settings.models.request_timeout_s
    if ms.vendor == "mock":
        return MockProvider(ms.model)
    base = base_url_for(ms.vendor, settings)
    if not base:
        raise ProviderError("bad_request", f"no base URL configured for {ms.vendor}", provider=ms.vendor)
    key_name = _SECRET_FOR.get(ms.vendor)
    key = secrets.get(key_name) if key_name else None
    if ms.vendor == "anthropic":
        return AnthropicProvider(ms.model, base, key, timeout)
    if ms.vendor == "gemini":
        return GeminiProvider(ms.model, base, key, timeout)
    return OpenAICompatProvider(ms.vendor, ms.model, base, key, timeout)
