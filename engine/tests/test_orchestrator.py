"""End-to-end agent loop over a real loopback WebSocket: engine + scripted model + simulated desktop host.

The model is a scripted provider and the desktop is ``FakeHost``; everything in between (protocol,
authentication, schema validation, safety, confirmation, execution, verification) is production code.
"""

from __future__ import annotations

import asyncio
import json
from types import SimpleNamespace
from typing import Any

import pytest

from aeris_engine.agent.observation import Observation
from aeris_engine.protocol.rpc import BUSY, FORBIDDEN, NOT_FOUND, RpcError
from aeris_engine.safety.policy import SafetyEngine
from tests.conftest import EngineFactory, Harness
from tests.fakes import FakeHost, FakeUi


def lines(*objs: dict[str, Any]) -> str:
    return "\n".join(json.dumps(o, ensure_ascii=False) for o in objs)


def prompt_text(messages: list[Any]) -> str:
    return "\n".join(m.plain_text() for m in messages)


def step_statuses(host: FakeHost) -> list[str]:
    return [p["status"] for p in host.methods("task.step")]


async def start(host: FakeHost, text: str, mode: str = "background") -> str:
    result = await host.client.request("task.start", {"text": text, "mode": mode})
    return str(result["task_id"])


async def wait_for(predicate: Any, timeout: float = 5.0) -> None:
    async with asyncio.timeout(timeout):
        while not predicate():
            await asyncio.sleep(0.01)


async def expect_error(call: Any, code: int) -> None:
    try:
        await call
    except RpcError as exc:
        assert exc.code == code, exc.message
    else:
        raise AssertionError(f"expected error {code}")


async def test_types_text_and_completes(make_engine: EngineFactory) -> None:
    engine = await make_engine(
        responses=[
            lines(
                {"op": "say", "text": "Escribo el saludo."},
                {"op": "type", "target": "e1", "text": "hola mundo", "expect": "texto visible"},
                {"op": "done", "summary": "Escribí 'hola mundo'."},
            )
        ]
    )
    host = await engine.host()
    try:
        task_id = await start(host, "Escribe hola mundo en el editor")
        summary = await engine.wait_task(task_id)
        assert summary["state"] == "completed"
        assert summary["result"] == {"success": True, "summary": "Escribí 'hola mundo'."}
        assert host.ui.text == "hola mundo"
        request = host.ui.executed[0]
        assert request["mode"] == "background"
        assert request["action"]["target"] == {"element": "e1", "snapshot": "s1"}
        assert request["guard"] == {"window_id": "w1", "allowed_processes": ["notepad.exe"]}
        assert step_statuses(host) == ["running", "ok"]
        said = [p["text"] for p in host.methods("say")]
        assert said == ["Escribo el saludo."]  # the summary is not repeated when the model already spoke
        assert host.methods("agent.status")[-1]["state"] == "idle"
        assert engine.app.telemetry.values("time_to_first_action_ms")
    finally:
        await host.close()


async def test_confirmation_denied_never_executes(make_engine: EngineFactory) -> None:
    engine = await make_engine(
        responses=[
            lines({"op": "invoke", "target": "e3", "why": "enviar el mensaje"}),
            lines({"op": "done", "summary": "No se envió: el usuario lo rechazó.", "success": False}),
        ]
    )
    host = await engine.host(approve=False)
    try:
        task_id = await start(host, "Envía el mensaje")
        summary = await engine.wait_task(task_id)
        assert summary["state"] == "completed"
        assert summary["result"]["success"] is False
        assert not host.ui.sent
        assert host.ui.executed == []
        assert len(host.confirms) == 1
        assert host.confirms[0]["task_id"] == task_id
        assert "awaiting_confirmation" in step_statuses(host)
        assert step_statuses(host)[-1] == "refused"
        # the model is told the user said no
        feedback = prompt_text(engine.planner.calls[1])
        assert "not approved by the user" in feedback
    finally:
        await host.close()


async def test_confirmation_approved_executes(make_engine: EngineFactory) -> None:
    engine = await make_engine(
        responses=[
            lines({"op": "invoke", "target": "e3"}),
            lines({"op": "done", "summary": "Mensaje enviado."}),
        ]
    )
    host = await engine.host(approve=True)
    try:
        summary = await engine.wait_task(await start(host, "Envía el mensaje"))
        assert summary["state"] == "completed"
        assert host.ui.sent
        assert len(host.confirms) == 1
    finally:
        await host.close()


async def test_approved_out_of_scope_action_joins_the_task_scope(make_engine: EngineFactory) -> None:
    ui = FakeUi()

    def responder(messages: list[Any], turn: int) -> str:
        if turn == 0:
            # another app comes to the front while the task runs
            ui.window = {**ui.window, "window_id": "w2", "app": {"pid": 200, "process_name": "calc.exe"}}
            return lines({"op": "wait", "ms": 10})
        if turn == 1:
            return lines({"op": "invoke", "target": "e2"})
        return lines({"op": "done", "summary": "Listo."})

    engine = await make_engine(responder=responder)
    host = await engine.host(ui, approve=True)
    try:
        summary = await engine.wait_task(await start(host, "Pulsa guardar"))
        assert summary["state"] == "completed"
        assert [c["category"] for c in host.confirms] == ["scope"]
        invoke = next(r for r in host.ui.executed if r["action"]["op"] == "invoke")
        # the host enforces the guard: the app the user approved must be in scope, or it would refuse
        assert invoke["guard"] == {"window_id": "w2", "allowed_processes": ["calc.exe", "notepad.exe"]}
    finally:
        await host.close()


async def test_dangerous_terminal_command_is_blocked(make_engine: EngineFactory) -> None:
    engine = await make_engine(
        responses=[
            lines({"op": "type", "text": "Remove-Item -Recurse -Force C:\\Users\n"}),
            lines({"op": "fail", "reason": "No puedo ejecutar eso."}),
        ]
    )
    host = await engine.host(FakeUi(process="powershell.exe", title="Windows PowerShell"))
    try:
        summary = await engine.wait_task(await start(host, "Limpia la carpeta de usuarios"))
        assert summary["state"] == "failed"
        assert host.ui.executed == []
        assert step_statuses(host) == ["blocked"]
        assert host.confirms == []
    finally:
        await host.close()


async def test_password_fields_are_never_typed(make_engine: EngineFactory) -> None:
    engine = await make_engine(
        responses=[
            lines({"op": "type", "target": "e4", "text": "hunter2"}),
            lines({"op": "fail", "reason": "Debes escribir la contraseña tú."}),
        ]
    )
    host = await engine.host(FakeUi(password_field=True))
    try:
        summary = await engine.wait_task(await start(host, "Escribe mi contraseña"))
        assert summary["state"] == "failed"
        assert host.ui.executed == []
        prompt = prompt_text(engine.planner.calls[0])
        assert "hunter2" not in prompt
        assert "s3cr3t-value" not in prompt  # password values never reach the model
        assert "(password-field)" in prompt  # but the model knows the field exists, to ask the user
    finally:
        await host.close()


async def test_preview_then_approve_runs_the_plan(make_engine: EngineFactory) -> None:
    ui = FakeUi()

    def responder(messages: list[Any], turn: int) -> str:
        if ui.saved:
            return lines({"op": "done", "summary": "Texto escrito y guardado."})
        return lines(
            {"op": "plan", "steps": ["Escribir el texto", "Guardar"]},
            {"op": "type", "target": "e1", "text": "informe"},
            {"op": "invoke", "target": "e2"},
            {"op": "done", "summary": "Plan propuesto."},
        )

    engine = await make_engine(responder=responder)
    host = await engine.host(ui)
    try:
        task_id = await start(host, "Escribe informe en el documento y guárdalo", mode="preview")
        summary = await engine.wait_task(task_id)
        assert summary["state"] == "waiting_user"
        assert summary["plan"] == ["Escribir el texto", "Guardar"]
        assert ui.executed == []
        assert step_statuses(host).count("proposed") == 2

        approved = await host.client.request("plan.approve", {"task_id": task_id, "mode": "background"})
        assert approved["task_id"] == task_id
        summary = await engine.wait_task(task_id)
        assert summary["state"] == "completed"
        assert ui.text == "informe" and ui.saved
    finally:
        await host.close()


async def test_plan_approve_requires_a_waiting_preview(engine: Harness) -> None:
    host = await engine.host()
    try:
        try:
            await host.client.request("plan.approve", {"task_id": "t_missing", "mode": "background"})
        except RpcError as exc:
            assert exc.code != 0
        else:
            raise AssertionError("approving an unknown task must fail")
    finally:
        await host.close()


async def test_cancel_stops_a_slow_model_immediately(make_engine: EngineFactory) -> None:
    engine = await make_engine(responses=[lines({"op": "done", "summary": "tarde"})])
    engine.planner.first_token_s = 30.0
    host = await engine.host()
    try:
        task_id = await start(host, "Haz algo lento")
        await wait_for(lambda: engine.planner.calls)
        loop = asyncio.get_running_loop()
        began = loop.time()
        result = await host.client.request("task.cancel", {"task_id": task_id, "reason": "user"})
        assert result == {"ok": True}
        summary = await engine.wait_task(task_id)
        assert summary["state"] == "cancelled"
        assert loop.time() - began < 2.0
    finally:
        await host.close()


async def test_stop_hotkey_cancels_the_task(make_engine: EngineFactory) -> None:
    engine = await make_engine(responses=[lines({"op": "done"})])
    engine.planner.first_token_s = 30.0
    host = await engine.host()
    try:
        task_id = await start(host, "Haz algo lento")
        await wait_for(lambda: engine.planner.calls)
        await host.client.notify("user.interrupt", {"kind": "stop_hotkey", "released": ["ctrl"]})
        summary = await engine.wait_task(task_id)
        assert summary["state"] == "cancelled"
    finally:
        await host.close()


async def test_pause_and_resume(make_engine: EngineFactory) -> None:
    engine = await make_engine(
        responses=[lines({"op": "type", "target": "e1", "text": "x"}, {"op": "done", "summary": "ok"})]
    )
    engine.planner.first_token_s = 0.3
    host = await engine.host()
    try:
        task_id = await start(host, "Escribe x")
        await wait_for(lambda: engine.planner.calls)
        assert (await host.client.request("task.pause", {"task_id": task_id})) == {"ok": True}
        await wait_for(lambda: any(p["state"] == "paused" for p in host.methods("task.updated")))
        assert host.ui.executed == []
        assert (await host.client.request("task.resume", {"task_id": task_id})) == {"ok": True}
        summary = await engine.wait_task(task_id)
        assert summary["state"] == "completed"
        assert host.ui.text == "x"
    finally:
        await host.close()


async def test_takeover_pauses_and_the_task_resumes(make_engine: EngineFactory) -> None:
    ui = FakeUi(takeover_once=True)

    def responder(messages: list[Any], turn: int) -> str:
        if turn == 0:
            return lines({"op": "type", "target": "e1", "text": "hola mundo"})
        return lines({"op": "done", "summary": "Listo."})

    engine = await make_engine(responder=responder)
    host = await engine.host(ui)
    try:
        task_id = await start(host, "Escribe hola mundo")
        await wait_for(lambda: any(p["state"] == "paused" for p in host.methods("task.updated")))
        assert (await engine.app.tasks.get(task_id))["state"] == "paused"  # paused, not cancelled
        assert len(engine.planner.calls) == 1  # nothing else runs until the user resumes
        assert (await host.client.request("task.resume", {"task_id": task_id})) == {"ok": True}
        summary = await engine.wait_task(task_id)
        assert summary["state"] == "completed"
        assert "the user took over" in prompt_text(engine.planner.calls[1])
    finally:
        await host.close()


@pytest.mark.parametrize("broken", ["rules", "context"])
async def test_a_failing_safety_check_suspends_the_task(
    make_engine: EngineFactory, monkeypatch: pytest.MonkeyPatch, broken: str
) -> None:
    failing = {"on": True}
    rules, focused = SafetyEngine._assess, Observation.focused

    def assess(self: SafetyEngine, line: Any, ctx: Any) -> Any:
        if failing["on"] and broken == "rules":
            raise RuntimeError("rule table unreadable")
        return rules(self, line, ctx)

    def focus(self: Observation) -> Any:
        if failing["on"] and broken == "context":
            raise RuntimeError("element tree unreadable")
        return focused(self)

    monkeypatch.setattr(SafetyEngine, "_assess", assess)
    monkeypatch.setattr(Observation, "focused", focus)
    engine = await make_engine(
        responses=[
            lines({"op": "type", "target": "e1", "text": "hola"}),
            lines({"op": "type", "target": "e1", "text": "hola"}, {"op": "done", "summary": "Escrito."}),
        ]
    )
    host = await engine.host()
    try:
        task_id = await start(host, "Escribe hola en el editor")
        await wait_for(lambda: any(p["state"] == "paused" for p in host.methods("task.updated")))
        assert host.ui.executed == []  # the action never reached the host
        assert len(engine.planner.calls) == 1  # and nothing else runs until the user decides
        assert step_statuses(host)[-1] == "blocked"
        await wait_for(lambda: host.methods("engine.error"))
        error = host.methods("engine.error")[0]
        assert error["code"] == "safety_error" and error["task_id"] == task_id
        assert any("seguridad" in p["text"] for p in host.methods("say"))

        failing["on"] = False
        assert (await host.client.request("task.resume", {"task_id": task_id})) == {"ok": True}
        summary = await engine.wait_task(task_id)
        assert summary["state"] == "completed"
        assert host.ui.text == "hola"
        assert "the safety check failed" in prompt_text(engine.planner.calls[1])
    finally:
        await host.close()


async def test_needs_control_asks_the_user_then_retries(make_engine: EngineFactory) -> None:
    ui = FakeUi(needs_control_for_keys=True)

    def responder(messages: list[Any], turn: int) -> str:
        if ui.saved:
            return lines({"op": "done", "summary": "Guardado."})
        return lines({"op": "key", "keys": "ctrl+s"})

    engine = await make_engine(responder=responder)
    host = await engine.host(ui, grant_control=True)
    try:
        summary = await engine.wait_task(await start(host, "Guarda el documento con el teclado"))
        assert summary["state"] == "completed"
        assert summary["mode"] == "control"
        assert len(host.control_requests) == 1
        assert [r["mode"] for r in ui.executed] == ["background", "control"]
        assert ui.saved
    finally:
        await host.close()


async def test_needs_control_denied_is_reported(make_engine: EngineFactory) -> None:
    ui = FakeUi(needs_control_for_keys=True)
    engine = await make_engine(
        responses=[
            lines({"op": "key", "keys": "ctrl+s"}),
            lines({"op": "fail", "reason": "Necesito tu permiso para usar el teclado."}),
        ]
    )
    host = await engine.host(ui, grant_control=False)
    try:
        summary = await engine.wait_task(await start(host, "Guarda el documento con el teclado"))
        assert summary["state"] == "failed"
        assert summary["mode"] == "background"
        assert [r["mode"] for r in ui.executed] == ["background"]
        assert not ui.saved
    finally:
        await host.close()


async def test_stale_target_is_never_retried_blindly(make_engine: EngineFactory) -> None:
    ui = FakeUi(stale_once=True)

    def responder(messages: list[Any], turn: int) -> str:
        if ui.saved:
            return lines({"op": "done", "summary": "Guardado."})
        return lines({"op": "invoke", "target": "e2"})

    engine = await make_engine(responder=responder)
    host = await engine.host(ui)
    try:
        summary = await engine.wait_task(await start(host, "Pulsa el botón de guardar del documento"))
        assert summary["state"] == "completed"
        snapshots = [r["action"]["target"]["snapshot"] for r in ui.executed]
        assert snapshots[0] != snapshots[1]  # re-observed before acting again
        assert "stale" in step_statuses(host)
    finally:
        await host.close()


async def test_a_missing_os_permission_is_explained_not_blamed_on_the_app(make_engine: EngineFactory) -> None:
    message = "macOS has not given Aeris the Accessibility permission; allow it in System Settings"
    ui = FakeUi(refuse_with={"code": "permission_denied", "message": message})

    def responder(messages: list[Any], turn: int) -> str:
        if ui.executed:
            return lines({"op": "done", "summary": "Necesito el permiso de Accesibilidad."})
        return lines({"op": "invoke", "target": "e2"})

    engine = await make_engine(responder=responder)
    host = await engine.host(ui)
    try:
        await engine.wait_task(await start(host, "Pulsa el botón de guardar del documento"))
        refused = [p for p in host.methods("task.step") if p["status"] == "refused"]
        assert len(refused) == 1
        assert "System Settings" in refused[0]["error"]
        assert "administrator" not in refused[0]["error"]
        feedback = prompt_text(engine.planner.calls[1])
        assert "permission" in feedback and "do not retry" in feedback
    finally:
        await host.close()


async def test_prose_without_actions_ends_with_no_progress(make_engine: EngineFactory) -> None:
    engine = await make_engine(responder=lambda messages, turn: "No estoy seguro de qué hacer.")
    host = await engine.host()
    try:
        summary = await engine.wait_task(await start(host, "Haz algo ambiguo con el documento"))
        assert summary["state"] == "failed"
        assert engine.planner.turn == 4  # agent.max_no_progress default
        assert host.ui.executed == []
    finally:
        await host.close()


async def test_step_limit_bounds_the_loop(make_engine: EngineFactory) -> None:
    engine = await make_engine(
        responder=lambda messages, turn: lines({"op": "scroll", "direction": "down", "target": "e1"}),
        settings={"agent": {"max_steps": 3}},
    )
    host = await engine.host()
    try:
        summary = await engine.wait_task(await start(host, "Baja por el documento para siempre"))
        assert summary["state"] == "failed"
        assert engine.planner.turn == 3
        assert len(host.ui.executed) == 3
    finally:
        await host.close()


async def test_instant_command_skips_the_model(engine: Harness) -> None:
    host = await engine.host()
    try:
        summary = await engine.wait_task(await start(host, "copia esto"))
        assert summary["state"] == "completed"
        assert engine.planner.calls == []
        assert host.ui.executed[0]["action"] == {"op": "key", "keys": "ctrl+c"}
        assert engine.app.telemetry.values("instant_command_ms")
    finally:
        await host.close()


async def test_guide_mode_points_but_never_acts(make_engine: EngineFactory) -> None:
    engine = await make_engine(
        responses=[
            lines(
                {"op": "say", "text": "Pulsa Guardar, arriba a la izquierda."},
                {"op": "point", "target": "e2", "label": "Guardar"},
                {"op": "click", "target": "e2"},
                {"op": "done", "summary": "Te mostré dónde está Guardar."},
            )
        ]
    )
    host = await engine.host()
    try:
        summary = await engine.wait_task(await start(host, "¿Dónde guardo el documento?", mode="guide"))
        assert summary["state"] == "completed"
        assert host.ui.executed == []
        points = host.methods("ui.point")
        assert points and points[0]["style"] == "highlight" and points[0]["label"] == "Guardar"
    finally:
        await host.close()


async def test_new_host_task_supersedes_running_one(make_engine: EngineFactory) -> None:
    engine = await make_engine(responses=[lines({"op": "done", "summary": "uno"}), lines({"op": "done"})])
    engine.planner.first_token_s = 30.0
    host = await engine.host()
    try:
        first = await start(host, "Primera tarea larga")
        await wait_for(lambda: engine.planner.calls)
        engine.planner.first_token_s = 0.0
        second = await start(host, "Segunda tarea")
        assert (await engine.app.tasks.get(first))["state"] == "cancelled"
        summary = await engine.wait_task(second)
        assert summary["state"] == "completed"
    finally:
        await host.close()


async def test_control_client_rules(make_engine: EngineFactory) -> None:
    engine = await make_engine(responses=[lines({"op": "done"})])
    engine.planner.first_token_s = 30.0
    host = await engine.host()
    from aeris_engine.client import EngineClient

    assert engine.tokens.control is not None
    control = EngineClient(engine.url, "control", engine.tokens.control, name="test-control")
    await control.connect()
    try:
        action = {"action": {"op": "invoke", "target": "e2"}, "mode": "background", "reason": "guardar"}
        try:
            await control.request("action.execute", action)
        except RpcError as exc:
            assert exc.code == FORBIDDEN
        else:
            raise AssertionError("actions from control clients must be disabled by default")

        # Tasks observe and act: by default an external client can start none of them.
        await expect_error(control.request("task.start", {"text": "otra", "mode": "background"}), FORBIDDEN)
        await expect_error(control.request("task.start", {"text": "mira", "mode": "guide"}), FORBIDDEN)
        assert "foreground" not in await control.request("session.status", {})

        # The user's own task stays private and out of reach.
        task_id = await start(host, "Tarea del usuario")
        await wait_for(lambda: engine.planner.calls)
        assert "active_task" not in await control.request("session.status", {})
        assert (await control.request("task.list", {}))["items"] == []
        await expect_error(control.request("task.get", {"task_id": task_id}), NOT_FOUND)
        assert (await control.request("task.cancel", {"task_id": task_id, "reason": "x"}))["ok"] is False
        assert (await engine.app.tasks.get(task_id))["state"] == "running"

        await host.client.request(
            "settings.update", {"patch": {"privacy": {"mcp_allow_actions": True, "mcp_allow_capture": True}}}
        )
        assert "foreground" in await control.request("session.status", {})
        # an external client never supersedes the user's task
        await expect_error(control.request("task.start", {"text": "otra", "mode": "background"}), BUSY)
        await host.client.request("task.cancel", {"task_id": task_id, "reason": "fin"})
        await engine.wait_task(task_id)
        elements = await control.request("screen.elements", {})
        assert any(e["id"] == "e2" for e in elements["elements"])
        result = await control.request("action.execute", action)
        assert result["status"] == "ok"
        assert host.ui.saved
        assert host.ui.executed[-1]["guard"]["allowed_processes"] == ["notepad.exe"]

        dangerous = {"action": {"op": "key", "keys": "ctrl+alt+delete"}, "mode": "background"}
        assert (await control.request("action.execute", dangerous))["status"] == "blocked"
    finally:
        await control.close()
        await host.close()


async def test_host_only_methods_refuse_control_clients_at_every_layer(make_engine: EngineFactory) -> None:
    from aeris_engine.client import EngineClient

    engine = await make_engine(
        responses=[lines({"op": "plan", "steps": ["Guardar"]}, {"op": "invoke", "target": "e2"}, {"op": "done"})]
    )
    host = await engine.host()
    assert engine.tokens.control is not None
    control = EngineClient(engine.url, "control", engine.tokens.control, name="test-control")
    await control.connect()
    stub: Any = SimpleNamespace(role="control")
    handlers = engine.app.handlers
    try:
        task_id = await start(host, "Guarda el documento", mode="preview")
        assert (await engine.wait_task(task_id))["state"] == "waiting_user"
        calls = [
            ("plan.approve", {"task_id": task_id, "mode": "background"}),
            ("task.pause", {"task_id": task_id}),
            ("task.resume", {"task_id": task_id}),
        ]
        for method, params in calls:
            await expect_error(control.request(method, params), FORBIDDEN)  # the RPC layer
            await expect_error(handlers.dispatch(stub, method, params), FORBIDDEN)  # the dispatcher
        # The handlers hold their own gates too, should a future contract open them to control.
        approve = {"task_id": task_id, "mode": "background"}
        await expect_error(handlers.plan_approve(stub, approve), FORBIDDEN)  # opt-ins are off
        await host.client.request(
            "settings.update", {"patch": {"privacy": {"mcp_allow_actions": True, "mcp_allow_capture": True}}}
        )
        await expect_error(handlers.plan_approve(stub, approve), NOT_FOUND)  # not a task it started
        assert (await handlers.task_resume(stub, {"task_id": task_id}))["ok"] is False
        assert (await handlers.task_pause(stub, {"task_id": task_id}))["ok"] is False
        assert (await engine.app.tasks.get(task_id))["state"] == "waiting_user"
        assert host.ui.executed == []
    finally:
        await control.close()
        await host.close()


async def test_host_disconnect_stops_the_task(make_engine: EngineFactory) -> None:
    engine = await make_engine(responses=[lines({"op": "done"})])
    engine.planner.first_token_s = 30.0
    host = await engine.host()
    task_id = await start(host, "Tarea larga")
    await wait_for(lambda: engine.planner.calls)
    await host.close()
    summary = await engine.wait_task(task_id)
    assert summary["state"] in ("cancelled", "failed")


async def test_history_is_listed(make_engine: EngineFactory) -> None:
    engine = await make_engine(responses=[lines({"op": "done", "summary": "Hecho."})])
    host = await engine.host()
    try:
        task_id = await start(host, "Haz una cosa simple")
        await engine.wait_task(task_id)
        listed = await host.client.request("task.list", {"limit": 10})
        assert [item["task_id"] for item in listed["items"]] == [task_id]
        telemetry = await host.client.request("telemetry.summary", {})
        names = {m["name"] for m in telemetry["metrics"]}
        assert {"observe_ms", "plan_turn_ms", "task_total_ms"} <= names
    finally:
        await host.close()
