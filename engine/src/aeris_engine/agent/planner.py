"""Task Planner: streams model output and yields validated planner lines as soon as each completes."""

from __future__ import annotations

from collections.abc import AsyncGenerator
from contextlib import aclosing
from typing import Any

from aeris_engine.agent.parser import Item, LineParser
from aeris_engine.providers.base import GenerationConfig, Message
from aeris_engine.telemetry.metrics import Telemetry
from aeris_engine.util.ids import mono_ms


class Planner:
    def __init__(self, provider: Any, telemetry: Telemetry, config: GenerationConfig) -> None:
        self.provider = provider
        self.telemetry = telemetry
        self.config = config

    @property
    def supports_vision(self) -> bool:
        return bool(getattr(self.provider, "supports_vision", False))

    @property
    def coord_space(self) -> str:
        return str(getattr(self.provider, "coord_space", "pixels"))

    async def items(self, messages: list[Message]) -> AsyncGenerator[Item, None]:
        """Yield parsed items while the model is still generating (streaming dispatch).

        Closing this generator early closes the HTTP stream, which stops generation upstream.
        """
        parser = LineParser()
        started = mono_ms()
        first = True
        async with aclosing(self.provider.stream(messages, self.config)) as deltas:
            async for delta in deltas:
                if first:
                    self.telemetry.observe("model_ttft_ms", mono_ms() - started)
                    first = False
                for item in parser.feed(delta):
                    yield item
        for item in parser.finish():
            yield item
        self.telemetry.observe("model_total_ms", mono_ms() - started)
