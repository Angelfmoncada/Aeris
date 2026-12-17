"""Engine API surface used by Aeris Desktop: settings, secrets, models, history, screen description."""

from __future__ import annotations

import json
from typing import Any

import pytest

from aeris_engine.protocol.rpc import INVALID_PARAMS, UNAVAILABLE, RpcError
from tests.conftest import EngineFactory


async def test_settings_roundtrip_and_validation(make_engine: EngineFactory) -> None:
    engine = await make_engine()
    host = await engine.host()
    try:
        settings = await host.client.request("settings.get")
        assert settings["agent"]["max_steps"] == 8
        updated = await host.client.request("settings.update", {"patch": {"voice": {"speak_replies": True}}})
        assert updated["voice"]["speak_replies"] is True
        with pytest.raises(RpcError) as info:
            await host.client.request("settings.update", {"patch": {"agent": {"max_steps": 9999}}})
        assert info.value.code == INVALID_PARAMS and "agent.max_steps" in info.value.message
        assert (await host.client.request("settings.get"))["agent"]["max_steps"] == 8
    finally:
        await host.close()


async def test_secrets_never_leave_the_engine(make_engine: EngineFactory, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("GEMINI_API_KEY", "AIzaSy-secret-value-0123456789abcdef")
    engine = await make_engine()
    host = await engine.host()
    try:
        status = await host.client.request("secrets.status")
        gemini = next(item for item in status["items"] if item["name"] == "gemini")
        assert gemini == {"name": "gemini", "configured": True, "source": "environment"}
        assert "secret-value" not in json.dumps(status)
        with pytest.raises(RpcError) as info:  # the test engine has no OS keystore
            await host.client.request("secrets.set", {"name": "openai", "value": "sk-x"})
        assert info.value.code == UNAVAILABLE
        deleted = await host.client.request("secrets.delete", {"name": "openai"})
        assert deleted["name"] == "openai"
    finally:
        await host.close()


async def test_models_list(make_engine: EngineFactory) -> None:
    engine = await make_engine()
    host = await engine.host()
    try:
        models = await host.client.request("models.list", {"provider": "mock"})
        assert {"id": "demo", "vision": True} in models["models"]
        with pytest.raises(RpcError) as info:
            await host.client.request("models.list", {"provider": "unknown"})
        assert info.value.code == INVALID_PARAMS
    finally:
        await host.close()


async def test_history_list_and_clear(make_engine: EngineFactory) -> None:
    engine = await make_engine(responses=[json.dumps({"op": "done", "summary": "uno"})])
    host = await engine.host()
    try:
        task = await host.client.request("task.start", {"text": "Una tarea", "mode": "background"})
        await engine.wait_task(task["task_id"])
        assert len((await host.client.request("history.list", {"limit": 5}))["items"]) == 1
        assert (await host.client.request("history.clear"))["count"] == 1
        assert (await host.client.request("history.list", {}))["items"] == []
        assert engine.app.tasks.current is None
    finally:
        await host.close()


async def test_screen_describe(make_engine: EngineFactory) -> None:
    def responder(messages: list[Any], turn: int) -> str:
        return "Veo un editor de texto con botones Guardar y Enviar."

    engine = await make_engine(responder=responder)
    host = await engine.host()
    try:
        answer = await host.client.request("screen.describe", {"question": "¿Qué hay en pantalla?"})
        assert answer["text"].startswith("Veo un editor")
        assert answer["frame_id"].startswith("f")
        prompt = engine.planner.calls[-1][-1]
        assert any(type(part).__name__ == "ImagePart" for part in prompt.parts)
        assert "Guardar" in prompt.plain_text()
    finally:
        await host.close()


async def test_session_status_with_active_task(make_engine: EngineFactory) -> None:
    engine = await make_engine(responses=[json.dumps({"op": "done"})])
    engine.planner.first_token_s = 30.0
    host = await engine.host()
    try:
        task = await host.client.request("task.start", {"text": "Algo largo", "mode": "background"})
        status = await host.client.request("session.status")
        assert status["active_task"]["task_id"] == task["task_id"]
        assert status["control_authorized"] is False
        await host.client.request("task.cancel", {"reason": "fin"})
        assert (await engine.wait_task(task["task_id"]))["state"] == "cancelled"
    finally:
        await host.close()
