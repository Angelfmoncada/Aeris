from __future__ import annotations

import asyncio
import secrets
from collections.abc import AsyncIterator, Awaitable, Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import pytest

from aeris_engine.app import EngineApp
from aeris_engine.config.secrets import SecretStore
from aeris_engine.config.settings import SettingsStore
from aeris_engine.memory.store import MemoryStore
from aeris_engine.providers.mock import MockProvider
from aeris_engine.server.auth import Tokens
from aeris_engine.server.ws_server import PATH, EngineServer
from tests.fakes import FakeHost, FakeUi

TERMINAL = ("completed", "failed", "cancelled", "waiting_user")


@dataclass
class Harness:
    app: EngineApp
    server: EngineServer
    tokens: Tokens
    planner: MockProvider
    hosts: list[FakeHost] = field(default_factory=list)

    @property
    def url(self) -> str:
        return f"ws://127.0.0.1:{self.server.port}{PATH}"

    async def host(self, ui: FakeUi | None = None, **kwargs: Any) -> FakeHost:
        assert self.tokens.host is not None
        host = await FakeHost(self.url, self.tokens.host, ui or FakeUi(), **kwargs).start()
        self.hosts.append(host)
        return host

    async def wait_task(self, task_id: str, timeout: float = 10.0) -> dict[str, Any]:
        async with asyncio.timeout(timeout):
            while True:
                summary = await self.app.tasks.get(task_id)
                if summary["state"] in TERMINAL and self.app.tasks.active is None:
                    break
                await asyncio.sleep(0.02)
            # The engine is done, but a host handles notifications in a worker that can run behind
            # the replies it gets: wait until the run's last notification reached every live host.
            for host in self.hosts:
                while host.connected and not host.saw_end_of(task_id):
                    await asyncio.sleep(0.01)
        return summary


EngineFactory = Callable[..., Awaitable[Harness]]


@pytest.fixture
async def make_engine(tmp_path: Path) -> AsyncIterator[EngineFactory]:
    created: list[Harness] = []

    async def factory(
        responses: list[str] | None = None,
        responder: Any = None,
        settings: dict[str, Any] | None = None,
        decision: Any = None,
    ) -> Harness:
        store = SettingsStore(tmp_path / f"settings{len(created)}.toml")
        patch: dict[str, Any] = {
            "agent": {"verify_with_model": False, "max_steps": 8, "max_seconds": 30},
            "safety": {"rate_limit_per_sec": 50.0},
            "models": {"planner": "mock:test", "decision": "mock:test"},
        }
        for key, value in (settings or {}).items():
            patch.setdefault(key, {}).update(value)
        store.update(patch)
        planner = MockProvider("test", responses=responses, responder=responder)
        app = EngineApp(
            settings=store,
            secrets=SecretStore(use_keyring=False),
            memory=MemoryStore(None),
            provider_overrides={"planner": planner, "decision": decision, "vision": planner},
            strict=True,
        )
        tokens = Tokens(secrets.token_hex(32), secrets.token_hex(32))
        server = EngineServer(app, tokens)
        await server.start()
        harness = Harness(app, server, tokens, planner)
        created.append(harness)
        return harness

    yield factory
    for harness in created:
        await harness.server.close()
        await harness.app.shutdown()


@pytest.fixture
async def engine(make_engine: EngineFactory) -> Harness:
    return await make_engine()
