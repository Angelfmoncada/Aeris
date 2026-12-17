"""Provider pool: one cached provider per role (planner, decision, vision), rebuilt on config change."""

from __future__ import annotations

import logging
from typing import Any, Literal

from aeris_engine.config.secrets import SecretStore
from aeris_engine.config.settings import SettingsStore
from aeris_engine.providers.base import ProviderError
from aeris_engine.providers.registry import base_url_for, create_provider, parse_spec

log = logging.getLogger(__name__)

Role = Literal["planner", "decision", "vision"]


class ProviderPool:
    def __init__(self, settings: SettingsStore, secrets: SecretStore, overrides: dict[str, Any] | None = None) -> None:
        self._settings = settings
        self._secrets = secrets
        self._cache: dict[str, Any] = {}
        self._probed: set[int] = set()
        self.overrides: dict[str, Any] = dict(overrides or {})

    def spec(self, role: Role) -> str:
        models = self._settings.current.models
        if role == "planner":
            return models.planner
        if role == "decision":
            return models.decision or models.planner
        return models.vision or models.planner

    def get(self, role: Role) -> Any:
        """Provider for ``role``. Raises ValueError/ProviderError when it cannot be built."""
        if role in self.overrides:
            return self.overrides[role]
        spec = self.spec(role)
        settings = self._settings.current
        vendor = parse_spec(spec).vendor
        key = f"{spec}|{base_url_for(vendor, settings)}|{settings.models.request_timeout_s}"
        provider = self._cache.get(key)
        if provider is None:
            provider = create_provider(spec, settings, self._secrets)
            self._cache[key] = provider
        return provider

    def try_get(self, role: Role) -> Any | None:
        try:
            return self.get(role)
        except (ValueError, ProviderError) as exc:
            log.info("%s model unavailable: %s", role, exc)
            return None

    async def prepare(self, provider: Any) -> Any:
        """Resolve capabilities that need a network probe (local Ollama vision support), once."""
        if id(provider) in self._probed:
            return provider
        self._probed.add(id(provider))
        probe = getattr(provider, "ollama_vision", None)
        if getattr(provider, "name", "") == "ollama" and probe is not None:
            try:
                vision = await probe()
            except ProviderError as exc:
                log.info("could not probe local model capabilities: %s", exc)
                vision = None
            if vision is not None:
                provider.supports_vision = vision
        return provider

    def invalidate(self) -> None:
        self._cache.clear()
        self._probed.clear()
