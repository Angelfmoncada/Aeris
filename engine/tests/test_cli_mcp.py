"""The real entry points: the `aeris-engine` sidecar process, its CLI commands and the MCP bridge."""

from __future__ import annotations

import asyncio
import json
import os
import secrets
import sys
from pathlib import Path
from typing import Any

import pytest

from aeris_engine import __version__
from aeris_engine.cli import READY_PREFIX, main
from aeris_engine.client import EngineClient
from aeris_engine.mcp import server as mcp_server
from aeris_engine.server.auth import write_control_file
from tests.conftest import EngineFactory
from tests.fakes import FakeHost, FakeUi


def test_version(capsys: pytest.CaptureFixture[str]) -> None:
    assert main(["version"]) == 0
    assert capsys.readouterr().out.strip() == __version__


def test_doctor_reports_without_secrets(
    capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    monkeypatch.setenv("AERIS_HOME", str(tmp_path))
    monkeypatch.setenv("OPENAI_API_KEY", "sk-proj-doctorsecret0123456789")
    assert main(["doctor"]) == 0
    out = capsys.readouterr().out
    report = json.loads(out)
    assert report["version"] == __version__
    assert report["protocol"].startswith("ok (")
    assert report["keys"]["openai"] in ("environment", "keystore")
    assert "doctorsecret" not in out
    assert report["paths"]["config"] == str(tmp_path / "config")


async def test_sidecar_process_end_to_end(tmp_path: Path) -> None:
    """Start the engine like Aeris Desktop does: token on stdin, ready line on stdout, exit on stdin EOF."""
    env = {**os.environ, "AERIS_HOME": str(tmp_path), "PYTHONIOENCODING": "utf-8"}
    proc = await asyncio.create_subprocess_exec(
        sys.executable,
        "-m",
        "aeris_engine",
        "serve",
        "--mock",
        "--log-level",
        "WARNING",
        stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.PIPE,
        env=env,
    )
    assert proc.stdin is not None and proc.stdout is not None
    token = secrets.token_hex(32)
    host: FakeHost | None = None
    try:
        proc.stdin.write((json.dumps({"host_token": token}) + "\n").encode())
        await proc.stdin.drain()
        async with asyncio.timeout(60):
            line = (await proc.stdout.readline()).decode()
        assert line.startswith(READY_PREFIX), line
        ready = json.loads(line[len(READY_PREFIX) :])
        # On Windows a venv's python.exe is a launcher that starts the real interpreter as a child.
        assert ready["pid"] > 0 and ready["version"] == __version__

        control_file = tmp_path / "data" / "control.json"
        control = json.loads(control_file.read_text(encoding="utf-8"))
        assert control["port"] == ready["port"] and control["pid"] == ready["pid"] and len(control["token"]) == 64

        url = f"ws://127.0.0.1:{ready['port']}/aeris/v1"
        host = await FakeHost(url, token, FakeUi()).start()
        task = await host.client.request("task.start", {"text": "Muéstrame la demo", "mode": "background"})
        async with asyncio.timeout(20):
            while True:
                summary = await host.client.request("task.get", {"task_id": task["task_id"]})
                if summary["state"] in ("completed", "failed", "cancelled"):
                    break
                await asyncio.sleep(0.05)
        assert summary["state"] == "completed"
        assert host.ui.executed == []  # the demo model never touches the computer
        assert any("demo" in p["text"].lower() for p in host.methods("say"))

        external = EngineClient(url, "control", control["token"])
        await external.connect()
        assert (await external.request("session.status"))["host_connected"] is True
        await external.close()
        await host.close()
        host = None

        proc.stdin.close()  # Aeris Desktop exited
        async with asyncio.timeout(20):
            code = await proc.wait()
        assert code == 0
        assert not control_file.exists()
        assert (tmp_path / "data" / "aeris.db").exists()
        log_text = (tmp_path / "logs" / "engine.log").read_text(encoding="utf-8")
        assert token not in log_text and control["token"] not in log_text
    finally:
        if host is not None:
            await host.close()
        if proc.returncode is None:
            proc.kill()
            await proc.wait()


async def test_sidecar_replays_a_mock_script(tmp_path: Path) -> None:
    """--mock-script drives real actions through the host link: the same safety path as a model."""
    script = tmp_path / "script.json"
    script.write_text(
        json.dumps(
            [
                [{"op": "type", "text": "hola", "target": "e1"}, {"op": "click", "target": "e2"}],
                {"op": "done", "summary": "Guardado.", "success": True},
            ]
        ),
        encoding="utf-8",
    )
    env = {**os.environ, "AERIS_HOME": str(tmp_path), "PYTHONIOENCODING": "utf-8"}
    proc = await asyncio.create_subprocess_exec(
        sys.executable,
        "-m",
        "aeris_engine",
        "serve",
        "--mock-script",
        str(script),
        "--log-level",
        "WARNING",
        stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.PIPE,
        env=env,
    )
    assert proc.stdin is not None and proc.stdout is not None
    token = secrets.token_hex(32)
    host: FakeHost | None = None
    try:
        proc.stdin.write((json.dumps({"host_token": token}) + "\n").encode())
        await proc.stdin.drain()
        async with asyncio.timeout(60):
            line = (await proc.stdout.readline()).decode()
        assert line.startswith(READY_PREFIX), line
        ready = json.loads(line[len(READY_PREFIX) :])
        ui = FakeUi()
        host = await FakeHost(f"ws://127.0.0.1:{ready['port']}/aeris/v1", token, ui).start()
        task = await host.client.request("task.start", {"text": "Escribe hola y guarda", "mode": "background"})
        async with asyncio.timeout(20):
            while True:
                summary = await host.client.request("task.get", {"task_id": task["task_id"]})
                if summary["state"] in ("completed", "failed", "cancelled"):
                    break
                await asyncio.sleep(0.05)
        assert summary["state"] == "completed", summary
        assert [r["action"]["op"] for r in ui.executed] == ["type", "click"]
        assert ui.text == "hola" and ui.saved
    finally:
        if host is not None:
            await host.close()
        proc.stdin.close()
        async with asyncio.timeout(20):
            await proc.wait()


async def test_sidecar_refuses_a_bad_mock_script(tmp_path: Path) -> None:
    script = tmp_path / "script.json"
    script.write_text(json.dumps([42]), encoding="utf-8")
    env = {**os.environ, "AERIS_HOME": str(tmp_path)}
    proc = await asyncio.create_subprocess_exec(
        sys.executable,
        "-m",
        "aeris_engine",
        "serve",
        "--mock-script",
        str(script),
        stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.PIPE,
        env=env,
    )
    async with asyncio.timeout(60):
        _, err = await proc.communicate()
    assert proc.returncode == 2
    assert b"mock script reply 0" in err


async def test_sidecar_rejects_a_bad_token(tmp_path: Path) -> None:
    env = {**os.environ, "AERIS_HOME": str(tmp_path)}
    proc = await asyncio.create_subprocess_exec(
        sys.executable,
        "-m",
        "aeris_engine",
        "serve",
        "--mock",
        stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.PIPE,
        env=env,
    )
    assert proc.stdin is not None
    proc.stdin.write(b'{"host_token": "not-hex"}\n')
    await proc.stdin.drain()
    proc.stdin.close()
    async with asyncio.timeout(60):
        code = await proc.wait()
    assert code != 0


async def _call(name: str, arguments: dict[str, Any]) -> str:
    result = await mcp_server.mcp.call_tool(name, arguments)
    content = result.content  # type: ignore[union-attr]
    first = content[0]
    return str(getattr(first, "text", "")) or str(getattr(first, "mime_type", ""))


async def test_mcp_bridge_uses_the_same_rules(
    make_engine: EngineFactory, monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    engine = await make_engine(responses=[json.dumps({"op": "done", "summary": "Hecho desde MCP."})])
    monkeypatch.setenv("AERIS_HOME", str(tmp_path))
    assert engine.tokens.control is not None
    write_control_file(tmp_path / "data" / "control.json", engine.server.port, engine.tokens.control)
    monkeypatch.setattr(mcp_server, "bridge", mcp_server.Bridge())
    host = await engine.host()
    try:
        status = json.loads(await _call("aeris_status", {}))
        assert status["host_connected"] is True
        assert "foreground" not in status  # no screen details without the capture opt-in

        with pytest.raises(Exception, match="disabled"):
            await _call("aeris_start_task", {"text": "Haz algo simple", "mode": "background"})
        with pytest.raises(Exception, match="disabled"):
            await _call("aeris_capture_screen", {})
        with pytest.raises(Exception, match="disabled"):
            await _call("aeris_execute_action", {"action": {"op": "invoke", "target": "e2"}})
        with pytest.raises(Exception, match="mode must be"):
            await _call("aeris_start_task", {"text": "x", "mode": "turbo"})

        await host.client.request(
            "settings.update", {"patch": {"privacy": {"mcp_allow_capture": True, "mcp_allow_actions": True}}}
        )
        started = json.loads(await _call("aeris_start_task", {"text": "Haz algo simple", "mode": "background"}))
        finished = json.loads(await _call("aeris_wait_task", {"task_id": started["task_id"], "timeout_s": 10}))
        assert finished["state"] == "completed"
        assert started["task_id"] in await _call("aeris_list_tasks", {"limit": 5})
        assert await _call("aeris_capture_screen", {"max_edge": 640}) == "image/jpeg"
        listing = await _call("aeris_list_elements", {})
        assert "e2 button 'Guardar'" in listing
        result = json.loads(await _call("aeris_execute_action", {"action": {"op": "invoke", "target": "e2"}}))
        assert result["status"] == "ok" and host.ui.saved
        assert "metrics" in json.loads(await _call("aeris_telemetry", {}))
        assert json.loads(await _call("aeris_cancel_task", {}))["ok"] is False
    finally:
        client = mcp_server.bridge.client
        if client is not None:
            await client.close()
        await host.close()


async def test_mcp_bridge_without_engine(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    monkeypatch.setenv("AERIS_HOME", str(tmp_path))
    monkeypatch.setattr(mcp_server, "bridge", mcp_server.Bridge())
    with pytest.raises(Exception, match="not running"):
        await _call("aeris_status", {})
