"""Contract tests: every documented example must validate against the JSON Schema (source of truth)."""

from __future__ import annotations

import asyncio
import json
import logging
from pathlib import Path
from typing import Any

import pytest

from aeris_engine.protocol import media, schema
from aeris_engine.protocol.rpc import FORBIDDEN, INVALID_PARAMS, RpcError, RpcPeer
from aeris_engine.protocol.schema import def_validator, first_error, first_error_location, load_schema, methods

EXAMPLES = Path(__file__).resolve().parents[2] / "protocol" / "examples"
MESSAGES = json.loads((EXAMPLES / "messages.json").read_text(encoding="utf-8"))
MEDIA = json.loads((EXAMPLES / "media.json").read_text(encoding="utf-8"))
MEDIA_HEADERS = {1: "FrameHeader", 2: "AudioInHeader", 3: "AudioOutHeader"}


def test_schema_loads_and_declares_methods() -> None:
    schema = load_schema()
    assert schema["$schema"].endswith("2020-12/schema")
    assert len(methods()) == len(schema["x-methods"])


def test_every_method_has_an_example() -> None:
    documented = {m["method"] for m in MESSAGES}
    assert set(methods()) <= documented, sorted(set(methods()) - documented)


@pytest.mark.parametrize("example", MESSAGES, ids=lambda m: m["method"])
def test_message_examples_validate(example: dict) -> None:
    spec = methods()[example["method"]]
    assert first_error(spec.params, example["params"]) is None
    if "result" in example:
        assert spec.result is not None, f"{example['method']} is a notification but has a result example"
        assert first_error(spec.result, example["result"]) is None


@pytest.mark.parametrize("example", MEDIA, ids=lambda m: str(m["kind"]))
def test_media_examples_validate_and_roundtrip(example: dict) -> None:
    validator = def_validator(MEDIA_HEADERS[example["kind"]])
    assert first_error(validator, example["header"]) is None
    payload = b"\x00\x01" * 10
    frame = media.decode(media.encode(media.MediaKind(example["kind"]), example["header"], payload))
    assert frame.header == example["header"]
    assert frame.payload == payload


def test_media_rejects_garbage() -> None:
    with pytest.raises(media.MediaError):
        media.decode(b"XX\x01\x01\x00\x00\x00\x02{}")
    with pytest.raises(media.MediaError):
        media.decode(b"AM\x09\x01\x00\x00\x00\x02{}")
    with pytest.raises(media.MediaError):
        media.decode(b"AM\x01\x07\x00\x00\x00\x02{}")
    with pytest.raises(media.MediaError):
        media.decode(b"AM\x01\x01\x00\x00\xff\xff{}")
    with pytest.raises(media.MediaError):
        media.encode(media.MediaKind.SCREEN_FRAME, {"x": "y" * 20000}, b"")


def test_invalid_params_are_reported() -> None:
    spec = methods()["task.start"]
    assert first_error(spec.params, {"text": "", "mode": "control"}) is not None
    assert first_error(spec.params, {"text": "hola", "mode": "turbo"}) is not None
    assert first_error(spec.params, {"text": "hola", "mode": "guide", "extra": 1}) is not None


def test_action_schema_rejects_unsafe_urls_and_bad_keys() -> None:
    validator = def_validator("Action")
    assert first_error(validator, {"op": "open_url", "url": "https://example.com"}) is None
    assert first_error(validator, {"op": "open_url", "url": "file:///C:/Windows/System32"}) is not None
    assert first_error(validator, {"op": "open_url", "url": "javascript:alert(1)"}) is not None
    assert first_error(validator, {"op": "key", "keys": "ctrl+s"}) is None
    assert first_error(validator, {"op": "key", "keys": "Ctrl S"}) is not None


class _Pipe:
    """One end of an in-memory message channel (a stand-in for the WebSocket)."""

    def __init__(self) -> None:
        self.inbox: asyncio.Queue[str | bytes] = asyncio.Queue()
        self.other: _Pipe | None = None
        self.closed = False

    async def send(self, message: str | bytes) -> None:
        assert self.other is not None
        await self.other.inbox.put(message)

    async def recv(self) -> str | bytes:
        if self.closed:
            raise ConnectionError("closed")
        return await self.inbox.get()

    async def close(self, code: int = 1000, reason: str = "") -> None:
        self.closed = True


def _pipes() -> tuple[_Pipe, _Pipe]:
    a, b = _Pipe(), _Pipe()
    a.other, b.other = b, a
    return a, b


def test_error_location_never_quotes_the_value() -> None:
    validator = def_validator("WindowInfo")
    window = {"window_id": "w1", "app": {"pid": 1, "process_name": "x.exe"}, "bounds": 7, "title": "TOPSECRET"}
    assert "7" in (first_error(validator, window) or "")
    assert first_error_location(validator, window) == "bounds (type)"
    assert first_error_location(validator, {**window, "bounds": {"x": 0, "y": 0, "w": 1, "h": 1}}) is None


async def test_invalid_host_messages_are_refused_and_logged_without_values(caplog: pytest.LogCaptureFixture) -> None:
    engine_end, host_end = _pipes()
    engine = RpcPeer(engine_end, side="engine", role="host")
    host = RpcPeer(host_end, side="client", role="host")

    async def answer(method: str, params: dict[str, Any]) -> Any:
        return {"windows": [{"window_id": "w1", "title": "TOPSECRET-TITLE"}]}  # app and bounds missing

    host.on_request = answer
    runners = [asyncio.create_task(engine.run()), asyncio.create_task(host.run())]
    caplog.set_level(logging.WARNING, logger="aeris_engine.protocol.rpc")
    try:
        with pytest.raises(RpcError) as err:
            await engine.request("apps.list", {}, timeout=5)
        assert err.value.code == INVALID_PARAMS
        await host.notify("host.state", {"foreground": {"window_id": "w1", "title": "TOPSECRET-STATE"}})
        async with asyncio.timeout(5):
            while "dropping notification host.state" not in caplog.text:
                await asyncio.sleep(0.01)
    finally:
        for task in runners:
            task.cancel()
    assert "invalid apps.list result from the peer at windows/0 (required)" in caplog.text
    assert "invalid params at foreground (oneOf)" in caplog.text
    assert "TOPSECRET" not in caplog.text


async def test_an_engine_peer_without_a_role_refuses_role_restricted_methods() -> None:
    engine_end, client_end = _pipes()
    engine = RpcPeer(engine_end, side="engine", role=None)
    client = RpcPeer(client_end, side="client", role="host")
    handled: list[str] = []

    async def handler(method: str, params: dict[str, Any]) -> Any:
        handled.append(method)
        return {"items": []}

    engine.on_request = handler
    runners = [asyncio.create_task(engine.run()), asyncio.create_task(client.run())]
    try:
        with pytest.raises(RpcError) as err:
            await client.request("task.list", {}, timeout=5)
        assert err.value.code == FORBIDDEN
        assert handled == []  # fail-closed: a peer whose role is unknown reaches no handler
    finally:
        for task in runners:
            task.cancel()


def test_schema_lookup_survives_a_shallow_install(monkeypatch: pytest.MonkeyPatch) -> None:
    shallow = Path(Path.cwd().anchor) / "schema.py"
    monkeypatch.setattr(schema, "__file__", str(shallow))
    assert schema._candidates()[0] == shallow.parent / schema.SCHEMA_NAME  # no IndexError
    monkeypatch.undo()
    assert any(path.is_file() for path in schema._candidates())  # the checkout still finds it
