"""Loopback server security: mutual HMAC handshake, path/Origin/Host checks, roles and the control file."""

from __future__ import annotations

import json
import os
from pathlib import Path

import pytest
from websockets.asyncio.client import connect
from websockets.exceptions import InvalidStatus

from aeris_engine.client import EngineClient
from aeris_engine.protocol.rpc import FORBIDDEN, UNAUTHORIZED, RpcError
from aeris_engine.server import auth
from aeris_engine.server.ws_server import _host_ok
from tests.conftest import EngineFactory, Harness


async def test_host_handshake_and_status(engine: Harness) -> None:
    host = await engine.host()
    try:
        assert host.client.hello["engine_version"]
        assert host.client.hello["default_mode"] == "background"
        status = await host.client.request("session.status")
        assert status["host_connected"] is True
        assert status["foreground"]["window_id"] == "w1"
    finally:
        await host.close()


async def test_wrong_token_is_rejected(engine: Harness) -> None:
    client = EngineClient(engine.url, "host", "0" * 64)
    with pytest.raises(RpcError) as info:
        await client.connect()
    assert info.value.code == UNAUTHORIZED


async def test_control_token_cannot_claim_host_role(engine: Harness) -> None:
    assert engine.tokens.control is not None
    client = EngineClient(engine.url, "host", engine.tokens.control)
    with pytest.raises(RpcError):
        await client.connect()


async def test_control_client_is_limited_by_role(engine: Harness) -> None:
    assert engine.tokens.control is not None
    control = EngineClient(engine.url, "control", engine.tokens.control)
    await control.connect()
    try:
        with pytest.raises(RpcError) as info:
            await control.request("settings.get")
        assert info.value.code == FORBIDDEN
        with pytest.raises(RpcError) as info:
            await control.request("plan.approve", {"task_id": "t_1", "mode": "background"})
        assert info.value.code == FORBIDDEN
        with pytest.raises(RpcError) as info:
            await control.request("screen.capture", {})
        assert info.value.code == FORBIDDEN  # disabled by default in privacy settings
        status = await control.request("session.status")
        assert status["host_connected"] is False
    finally:
        await control.close()


async def test_engine_without_control_token_refuses_control_clients(make_engine: EngineFactory) -> None:
    harness = await make_engine()
    harness.server.tokens = auth.Tokens(harness.tokens.host, None)
    client = EngineClient(harness.url, "control", "f" * 64)
    with pytest.raises(RpcError):
        await client.connect()


async def test_wrong_path_is_404(engine: Harness) -> None:
    with pytest.raises(InvalidStatus) as info:
        async with connect(f"ws://127.0.0.1:{engine.server.port}/other"):
            pass
    assert info.value.response.status_code == 404


async def test_browser_origin_is_rejected(engine: Harness) -> None:
    with pytest.raises(InvalidStatus) as info:
        async with connect(engine.url, additional_headers={"Origin": "https://evil.example"}):
            pass
    assert info.value.response.status_code == 403


async def test_client_must_send_hello_first(engine: Harness) -> None:
    async with connect(engine.url) as ws:
        challenge = json.loads(await ws.recv())
        assert challenge["method"] == "auth.challenge"
        assert len(challenge["params"]["nonce"]) == 64
        await ws.send(json.dumps({"jsonrpc": "2.0", "id": 1, "method": "task.list", "params": {}}))
        reply = json.loads(await ws.recv())
        assert "error" in reply


@pytest.mark.parametrize(
    ("value", "ok"),
    [
        ("127.0.0.1:5000", True),
        ("localhost:1", True),
        ("[::1]:80", True),
        ("evil.example", False),
        ("127.0.0.1.evil.example:80", False),
        ("", False),
    ],
)
def test_host_header_check(value: str, ok: bool) -> None:
    assert _host_ok(value) is ok


def test_proofs_are_role_and_side_bound() -> None:
    token, nonce = "a" * 64, "b" * 64
    client = auth.client_proof(token, "host", nonce)
    assert client != auth.engine_proof(token, "host", nonce)
    assert client != auth.client_proof(token, "control", nonce)
    assert client != auth.client_proof(token, "host", "c" * 64)
    assert auth.proofs_match(client, client)
    assert not auth.proofs_match(client, client[:-1] + "0")
    assert not auth.proofs_match(client, "ñ")


def test_auth_throttle_backs_off() -> None:
    throttle = auth.AuthThrottle(window_s=60.0, free_failures=2)
    assert throttle.delay() == 0.0
    for _ in range(2):
        throttle.failed()
    assert throttle.delay() == 0.25
    for _ in range(10):
        throttle.failed()
    assert throttle.delay() == 5.0


def test_control_file_roundtrip(tmp_path: Path) -> None:
    path = tmp_path / "sub" / "control.json"
    token = auth.new_token()
    auth.write_control_file(path, 4321, token)
    data = auth.read_control_file(path)
    assert data == {"port": 4321, "token": token, "pid": os.getpid(), "path": "/aeris/v1"}
    auth.remove_control_file(path)
    assert not path.exists()


def test_control_file_of_another_process_is_kept(tmp_path: Path) -> None:
    path = tmp_path / "control.json"
    path.write_text(json.dumps({"port": 1, "token": "x", "pid": os.getpid() + 1}), encoding="utf-8")
    auth.remove_control_file(path)
    assert path.exists()
    path.write_text("{}", encoding="utf-8")
    with pytest.raises(ValueError):
        auth.read_control_file(path)
