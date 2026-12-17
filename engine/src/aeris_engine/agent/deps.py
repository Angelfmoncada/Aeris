"""Everything a running task needs, bundled so the runner and executor stay testable."""

from __future__ import annotations

from collections.abc import Awaitable, Callable
from dataclasses import dataclass
from typing import Any

from aeris_engine.agent.decision import DecisionEngine
from aeris_engine.agent.vision import VisionEngine
from aeris_engine.config.settings import Settings
from aeris_engine.memory.store import MemoryStore
from aeris_engine.providers.pool import ProviderPool
from aeris_engine.safety.policy import RateLimiter, SafetyEngine
from aeris_engine.session.host_link import HostLink
from aeris_engine.telemetry.metrics import Telemetry
from aeris_engine.util.ids import Counter

Emit = Callable[[str, dict[str, Any]], Awaitable[None]]
Speak = Callable[[str, str], Awaitable[None]]


async def _no_speech(text: str, language: str) -> None:
    return None


@dataclass
class AgentDeps:
    host: HostLink
    settings: Settings
    safety: SafetyEngine
    limiter: RateLimiter
    telemetry: Telemetry
    memory: MemoryStore
    providers: ProviderPool
    decision: DecisionEngine
    vision: VisionEngine
    emit: Emit
    action_ids: Counter
    platform: str = "windows"
    speak: Speak = _no_speech
