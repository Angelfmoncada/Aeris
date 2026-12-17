"""Deterministic scripted provider for tests, demos and running without API keys."""

from __future__ import annotations

import asyncio
import json
from collections.abc import AsyncIterator, Callable
from pathlib import Path
from typing import Literal

from aeris_engine.providers.base import GenerationConfig, Message, ModelInfo, StreamStats
from aeris_engine.util.ids import mono_ms

Responder = Callable[[list[Message], int], str]


def _demo(messages: list[Message], turn: int) -> str:
    """A safe scripted session: explains itself and finishes without touching anything."""
    return "\n".join(
        json.dumps(line, ensure_ascii=False)
        for line in (
            {"op": "say", "text": "Modo demo: no hay modelo configurado, así que no actuaré sobre tu equipo."},
            {"op": "done", "summary": "Demostración completada sin acciones.", "success": True},
        )
    )


SCRIPTS: dict[str, Responder] = {"demo": _demo}

MAX_SCRIPT_BYTES = 1024 * 1024


def load_script(path: Path) -> list[str]:
    """Planner replies for scripted end-to-end tests, read from a JSON file.

    The file holds a non-empty list; each item is one reply: a string (sent as is), an op object,
    or a list of op objects (sent as JSON lines). Scripted actions go through the same safety
    checks and host invariants as any model's.
    """
    raw = path.read_bytes()
    if len(raw) > MAX_SCRIPT_BYTES:
        raise ValueError(f"the mock script is larger than {MAX_SCRIPT_BYTES} bytes")
    data = json.loads(raw.decode("utf-8"))
    if not isinstance(data, list) or not data:
        raise ValueError("the mock script must be a non-empty JSON list of replies")
    replies: list[str] = []
    for i, item in enumerate(data):
        if isinstance(item, str):
            replies.append(item)
        elif isinstance(item, dict):
            replies.append(json.dumps(item, ensure_ascii=False))
        elif isinstance(item, list) and item and all(isinstance(op, dict) for op in item):
            replies.append("\n".join(json.dumps(op, ensure_ascii=False) for op in item))
        else:
            raise ValueError(f"mock script reply {i} must be a string, an op object or a list of op objects")
    return replies


class MockProvider:
    """Replays scripted replies. ``responses`` are used in order; ``responder`` computes each reply."""

    name = "mock"
    coord_space: Literal["pixels", "norm1000"] = "pixels"

    def __init__(
        self,
        model: str = "demo",
        *,
        responses: list[str] | None = None,
        responder: Responder | None = None,
        chunk: int = 7,
        first_token_s: float = 0.0,
        delay_s: float = 0.0,
        vision: bool = True,
    ) -> None:
        self.model = model
        self.responses = list(responses or [])
        self.responder = responder or SCRIPTS.get(model)
        self.chunk = max(1, chunk)
        self.first_token_s = first_token_s
        self.delay_s = delay_s
        self.supports_vision = vision
        self.turn = 0
        self.calls: list[list[Message]] = []
        self.stats = StreamStats()

    def _next_text(self, messages: list[Message]) -> str:
        turn = self.turn
        self.turn += 1
        if self.responses:
            return self.responses.pop(0)
        if self.responder is not None:
            return self.responder(messages, turn)
        return json.dumps({"op": "fail", "reason": "mock provider has no scripted reply"})

    async def stream(self, messages: list[Message], config: GenerationConfig) -> AsyncIterator[str]:
        self.stats = StreamStats(started_ms=mono_ms())
        self.calls.append(list(messages))
        text = self._next_text(messages)
        if self.first_token_s:
            await asyncio.sleep(self.first_token_s)
        self.stats.headers_ms = mono_ms()
        for i in range(0, len(text), self.chunk):
            if i and self.delay_s:
                await asyncio.sleep(self.delay_s)
            if not self.stats.first_token_ms:
                self.stats.first_token_ms = mono_ms()
            yield text[i : i + self.chunk]
        self.stats.output_tokens = max(1, len(text) // 4)
        self.stats.done_ms = mono_ms()

    async def complete(self, messages: list[Message], config: GenerationConfig) -> str:
        return "".join([c async for c in self.stream(messages, config)])

    async def list_models(self) -> list[ModelInfo]:
        return [ModelInfo(name, True) for name in sorted(SCRIPTS)]
