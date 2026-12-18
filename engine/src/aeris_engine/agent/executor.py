"""VALIDATE + EXECUTE: safety verdict, goal alignment, confirmation, rate limit and host execution.

Every action source (planner, instant commands, MCP) goes through ``ActionExecutor.execute``.
"""

from __future__ import annotations

import asyncio
import logging
from dataclasses import dataclass
from typing import Any

from aeris_engine.agent.actions import TargetError, describe, to_wire
from aeris_engine.agent.deps import AgentDeps
from aeris_engine.agent.observation import Observation
from aeris_engine.agent.task import Task
from aeris_engine.protocol.rpc import UNAVAILABLE, RpcError
from aeris_engine.safety.policy import SAFETY_ERROR, SafetyContext, Verdict, safety_failure
from aeris_engine.session.host_link import HostUnavailable
from aeris_engine.util.ids import mono_ms, new_id
from aeris_engine.util.text import clean_untrusted

log = logging.getLogger(__name__)

_LAUNCH_OPS = frozenset({"open_app", "open_url", "switch_window", "wait"})
_FATAL_CODES = frozenset({"emergency_stopped"})

_TITLES = {
    "es": {
        "send": "¿Enviar esto?",
        "payment": "¿Confirmar el pago?",
        "delete": "¿Eliminar?",
        "account": "¿Cambiar la cuenta?",
        "security": "¿Cambiar la seguridad?",
        "scope": "¿Actuar en otra app?",
        "execute": "¿Ejecutar en la terminal?",
        "close": "¿Cerrar la ventana?",
        "legal": "¿Aceptar las condiciones?",
        "": "¿Permitir esta acción?",
    },
    "en": {
        "send": "Send this?",
        "payment": "Confirm payment?",
        "delete": "Delete?",
        "account": "Change the account?",
        "security": "Change security settings?",
        "scope": "Act in another app?",
        "execute": "Run in the terminal?",
        "close": "Close the window?",
        "legal": "Accept the terms?",
        "": "Allow this action?",
    },
}
_REFUSED_HINTS = {
    "password_field": "it is a password field; ask the user to type it",
    "excluded_app": "the user excluded this app from Aeris",
    "aeris_window": "that is an Aeris window",
    "elevated_target": "the app runs as administrator and Windows blocks Aeris from controlling it; ask the user",
    "permission_denied": "the operating system has not given Aeris a permission it needs; do not retry, tell the user",
    "mode_forbidden": "not allowed in the current mode",
    "control_not_authorized": "the user has not authorized Control mode",
    "off_target": "the expected window is no longer in front",
}


@dataclass(frozen=True)
class StepOutcome:
    status: str
    summary: str
    feedback: str
    risk: str = "safe"
    via: str = ""
    exec_ms: float = 0.0
    foreground: dict[str, Any] | None = None
    stop_turn: bool = False
    fatal: str = ""
    # Set when the task must be suspended until the user resumes it (the safety check failed).
    suspend: str = ""

    @property
    def ok(self) -> bool:
        return self.status == "ok"


class _Step:
    """Emits task.step notifications for one action and stores its final state."""

    def __init__(self, deps: AgentDeps, task: Task, index: int, op: str, summary: str, why: str) -> None:
        self.deps, self.task, self.index, self.op, self.summary, self.why = deps, task, index, op, summary, why

    async def emit(self, status: str, risk: str, *, error: str = "", via: str = "", exec_ms: float = 0.0) -> None:
        params: dict[str, Any] = {
            "task_id": self.task.task_id,
            "index": self.index,
            "op": self.op[:32],
            "summary": self.summary[:500],
            "status": status,
            "risk": risk,
        }
        if self.why:
            params["why"] = self.why[:300]
        if error:
            params["error"] = error[:500]
        if via:
            params["via"] = via[:32]
        if exec_ms:
            params["exec_ms"] = round(max(exec_ms, 0.0), 1)
        await self.deps.emit("task.step", params)
        if status not in ("running", "awaiting_confirmation"):
            await self.deps.memory.save_step(params)


class ActionExecutor:
    def __init__(self, deps: AgentDeps) -> None:
        self.deps = deps

    # ------------------------------------------------------------------ helpers
    @staticmethod
    def target_element(line: Any, obs: Observation) -> dict[str, Any] | None:
        target = getattr(line, "target", None)
        if isinstance(target, str):
            return obs.element(target)
        source = getattr(line, "from_", None)
        if isinstance(source, str):
            return obs.element(source)
        return None

    def assess(self, task: Task, line: Any, obs: Observation, target: dict[str, Any] | None) -> Verdict:
        """The safety verdict; any failure while checking blocks the action (fail-closed)."""
        started = mono_ms()
        try:
            s = self.deps.settings
            ctx = SafetyContext(
                mode=task.mode,
                goal=task.text,
                foreground_process=obs.foreground_process,
                window_title=obs.window_title,
                target_element=target,
                focused_element=obs.focused(),
                injection_suspected=obs.injection.suspicious,
                excluded_apps=frozenset(s.privacy.excluded_apps),
                allowed_processes=frozenset(task.allowed_processes) if task.allowed_processes else None,
                confirm_medium=s.safety.confirm_medium_risk,
                allow_open_url=s.safety.allow_open_url,
            )
            verdict = self.deps.safety.assess(line, ctx)
        except Exception:
            log.exception("task %s: the safety check failed; blocking", task.task_id)
            verdict = safety_failure()
        self.deps.telemetry.observe("safety_ms", mono_ms() - started)
        return verdict

    # ------------------------------------------------------------------ main path
    async def execute(self, task: Task, line: Any, obs: Observation) -> StepOutcome:
        index = task.steps
        task.steps += 1
        summary = describe(line)
        step = _Step(self.deps, task, index, line.op, summary, getattr(line, "why", None) or "")
        target = self.target_element(line, obs)
        verdict = self.assess(task, line, obs, target)

        if verdict.category == SAFETY_ERROR:
            await step.emit("blocked", verdict.risk, error=verdict.reason)
            return StepOutcome(
                "blocked",
                summary,
                "the safety check failed, so this action did not run and the user had to resume the task",
                verdict.risk,
                stop_turn=True,
                suspend=SAFETY_ERROR,
            )
        if verdict.decision == "block":
            await step.emit("blocked", verdict.risk, error=verdict.reason)
            return StepOutcome(
                "blocked", summary, f"blocked by safety: {verdict.reason}; do not retry it", verdict.risk
            )
        if task.mode == "preview":
            await step.emit("proposed", verdict.risk)
            task.proposed.append(summary)
            return StepOutcome("proposed", summary, "proposed only (preview mode)", verdict.risk)
        if verdict.risk in ("high", "critical") and not await self._aligned(task, summary, target):
            reason = "the action does not follow from the user's request"
            await step.emit("blocked", verdict.risk, error=reason)
            return StepOutcome("blocked", summary, f"blocked: {reason}", verdict.risk)
        if verdict.decision == "confirm":
            await step.emit("awaiting_confirmation", verdict.risk)
            approved, by = await self._confirm(task, summary, verdict, target)
            if not approved:
                error = "not approved by the user" if by == "user" else f"no approval ({by})"
                await step.emit("refused", verdict.risk, error=error)
                return StepOutcome(
                    "denied",
                    summary,
                    f"{error}; do not repeat it, ask the user or finish",
                    verdict.risk,
                    stop_turn=True,
                )
            if verdict.category == "scope" and obs.foreground_process:
                # The user approved acting in this app: it joins the task scope the host enforces.
                task.allowed_processes.add(obs.foreground_process)

        try:
            wire = to_wire(line, obs.ref())
        except TargetError as exc:
            await step.emit("failed", verdict.risk, error=str(exc))
            return StepOutcome("failed", summary, f"invalid target: {exc}", verdict.risk, stop_turn=True)

        await self._rate_limit()
        await self._show_intent(task, target)
        await step.emit("running", verdict.risk)
        result = await self._dispatch(task, wire, obs)

        if result.get("status") == "needs_control" and task.mode == "background":
            if await self._request_control(task, summary, obs):
                task.mode = "control"
                task.touch()
                await self.deps.emit("task.updated", task.summary())
                result = await self._dispatch(task, wire, obs)
            else:
                await step.emit("refused", verdict.risk, error="Control mode not authorized")
                return StepOutcome(
                    "denied",
                    summary,
                    "this step needs the real mouse/keyboard and the user did not authorize Control mode; use element "
                    "actions (invoke, set_value, select, toggle) or ask the user to do it",
                    verdict.risk,
                    stop_turn=True,
                )
        return await self._outcome(step, summary, verdict, result)

    async def _aligned(self, task: Task, summary: str, target: dict[str, Any] | None) -> bool:
        decision = self.deps.decision
        if not (self.deps.settings.safety.goal_alignment_check and decision.available):
            return True
        name = clean_untrusted((target or {}).get("name"), 120)
        judged = await decision.goal_alignment(task.text, summary, name)
        self.deps.telemetry.observe("alignment_ms", judged.latency_ms)
        return not judged.no

    async def _confirm(
        self, task: Task, summary: str, verdict: Verdict, target: dict[str, Any] | None
    ) -> tuple[bool, str]:
        lang = "es" if task.language == "es" else "en"
        titles = _TITLES[lang]
        params: dict[str, Any] = {
            "confirm_id": new_id("c"),
            "task_id": task.task_id,
            "title": titles.get(verdict.category, titles[""]),
            "summary": f"{summary} — {verdict.reason}"[:1000],
            "risk": verdict.risk,
            "category": verdict.category[:32],
            "timeout_s": 60,
        }
        if target and target.get("rect"):
            params["target_rect"] = target["rect"]
        previous = task.state
        task.state = "waiting_user"
        task.touch()
        await self.deps.emit("task.updated", task.summary())
        await self.deps.emit(
            "agent.status",
            {"state": "waiting_user", "task_id": task.task_id, "phase": "validate", "detail": summary[:300]},
        )
        started = mono_ms()
        try:
            result = await self.deps.host.confirm(params)
        except RpcError as exc:
            if exc.code == UNAVAILABLE:
                raise HostUnavailable() from exc
            log.warning("confirmation failed: %s", exc.message)
            return False, "error"
        finally:
            self.deps.telemetry.observe("confirm_wait_ms", mono_ms() - started)
            task.state = previous if previous != "waiting_user" else "running"
            task.touch()
            await self.deps.emit("task.updated", task.summary())
        return bool(result.get("approved")), str(result.get("by", ""))

    async def _request_control(self, task: Task, summary: str, obs: Observation) -> bool:
        lang = "es" if task.language == "es" else "en"
        app = obs.foreground_process or "this app"
        reason = (
            f"{app} no permite automatización en segundo plano para: {summary}. Aeris necesita usar el mouse y el "
            "teclado reales."
            if lang == "es"
            else f"{app} does not support background automation for: {summary}. "
            "Aeris needs the real mouse and keyboard."
        )
        try:
            return await self.deps.host.request_control(task.task_id, reason, [app] if obs.foreground_process else None)
        except RpcError as exc:
            if exc.code == UNAVAILABLE:
                raise HostUnavailable() from exc
            return False

    async def _rate_limit(self) -> None:
        wait = self.deps.limiter.acquire()
        if wait > 0:
            await asyncio.sleep(wait)

    async def _show_intent(self, task: Task, target: dict[str, Any] | None) -> None:
        if target is None or not target.get("rect") or not self.deps.host.has("overlay"):
            return
        await self.deps.emit(
            "ui.point", {"task_id": task.task_id, "rect": target["rect"], "style": "intent", "ttl_ms": 1500}
        )

    def _guard(self, task: Task, wire: dict[str, Any], obs: Observation) -> dict[str, Any]:
        guard: dict[str, Any] = {}
        if wire["op"] in _LAUNCH_OPS:
            return guard
        window_id = (obs.window or {}).get("window_id")
        if window_id:
            guard["window_id"] = str(window_id)
        if task.allowed_processes:
            guard["allowed_processes"] = sorted(task.allowed_processes)[:32]
        return guard

    async def _dispatch(self, task: Task, wire: dict[str, Any], obs: Observation) -> dict[str, Any]:
        request: dict[str, Any] = {
            "action_id": self.deps.action_ids.next(),
            "task_id": task.task_id,
            "mode": task.mode,
            "action": wire,
        }
        guard = self._guard(task, wire, obs)
        if guard:
            request["guard"] = guard
        text = wire.get("text", "")
        timeout = 20.0 + len(text) / 40.0 + (wire.get("ms", 0) / 1000.0)
        started = mono_ms()
        try:
            result = await self.deps.host.act(request, timeout=timeout)
        except RpcError as exc:
            if exc.code == UNAVAILABLE:
                raise HostUnavailable() from exc
            return {
                "action_id": request["action_id"],
                "status": "failed",
                "error": {
                    "code": "timeout" if "timed out" in exc.message else "platform_error",
                    "message": exc.message[:500],
                },
            }
        finally:
            self.deps.telemetry.observe("act_roundtrip_ms", mono_ms() - started)
        if "exec_ms" in result:
            self.deps.telemetry.observe("exec_ms", float(result["exec_ms"]))
        return result

    async def _outcome(self, step: _Step, summary: str, verdict: Verdict, result: dict[str, Any]) -> StepOutcome:
        status = str(result.get("status", "failed"))
        error = result.get("error") or {}
        code = str(error.get("code", ""))
        message = clean_untrusted(error.get("message"), 300)
        via = str(result.get("via", ""))
        exec_ms = float(result.get("exec_ms", 0.0))
        foreground = result.get("foreground")
        if status == "ok":
            await step.emit("ok", verdict.risk, via=via, exec_ms=exec_ms)
            return StepOutcome("ok", summary, "ok", verdict.risk, via, exec_ms, foreground)
        if code in _FATAL_CODES:
            await step.emit("failed", verdict.risk, error=code, exec_ms=exec_ms)
            return StepOutcome("failed", summary, code, verdict.risk, via, exec_ms, foreground, True, fatal=code)
        if code == "user_interrupted":
            # The user took the mouse/keyboard back: the task pauses (user.interrupt) instead of ending.
            await step.emit("failed", verdict.risk, error=code, exec_ms=exec_ms)
            return StepOutcome(
                "failed",
                summary,
                "the user took over the mouse/keyboard while this step ran; it may be partly done. "
                "Look at the screen again before continuing",
                verdict.risk,
                via,
                exec_ms,
                foreground,
                True,
            )
        if status == "stale":
            await step.emit("stale", verdict.risk, error=message or code, exec_ms=exec_ms)
            return StepOutcome(
                "stale",
                summary,
                "the target changed before acting; look at the new screen and choose again",
                verdict.risk,
                via,
                exec_ms,
                foreground,
                True,
            )
        if status in ("refused", "needs_control"):
            hint = _REFUSED_HINTS.get(code, message or "refused by the desktop")
            if code == "permission_denied" and message:
                # The host names the exact permission and where the user grants it.
                hint = f"{hint} ({message})"
            await step.emit("refused", verdict.risk, error=hint, exec_ms=exec_ms)
            return StepOutcome("refused", summary, f"refused: {hint}", verdict.risk, via, exec_ms, foreground, True)
        detail = message or code or "unknown error"
        await step.emit("failed", verdict.risk, error=detail, via=via, exec_ms=exec_ms)
        return StepOutcome("failed", summary, f"failed: {detail}", verdict.risk, via, exec_ms, foreground, True)
