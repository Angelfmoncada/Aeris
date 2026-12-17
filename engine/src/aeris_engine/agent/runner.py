"""Agent Orchestrator loop for one task.

OBSERVE → UNDERSTAND → PLAN → VALIDATE → EXECUTE → VERIFY → REPLAN → COMPLETE, with bounded
turns, time, retries and no-progress detection so a task can never loop forever.
"""

from __future__ import annotations

import asyncio
import logging
from collections.abc import Callable
from contextlib import aclosing, suppress
from dataclasses import dataclass
from typing import Any

from aeris_engine.agent import instant
from aeris_engine.agent.actions import describe, is_transition
from aeris_engine.agent.deps import AgentDeps
from aeris_engine.agent.executor import ActionExecutor, StepOutcome
from aeris_engine.agent.observation import Observation, observe, render_elements
from aeris_engine.agent.parser import Noise, Rejected
from aeris_engine.agent.planner import Planner
from aeris_engine.agent.prompts import TurnContext, system_prompt, user_message
from aeris_engine.agent.task import Task
from aeris_engine.protocol.rpc import UNAVAILABLE, RpcError
from aeris_engine.providers.base import GenerationConfig, Message, ProviderError
from aeris_engine.util.ids import mono_ms, new_id, now_ms

log = logging.getLogger(__name__)

_TEXT: dict[str, tuple[str, str]] = {
    "cancelled": ("Tarea cancelada.", "Task cancelled."),
    "host_gone": ("Se perdió la conexión con Aeris Desktop.", "Lost the connection to Aeris Desktop."),
    "no_progress": (
        "No logro avanzar con esta tarea. ¿Puedes darme más detalles?",
        "I can't make progress on this task. Can you give me more details?",
    ),
    "step_limit": ("Alcancé el límite de pasos sin terminar la tarea.", "I reached the step limit without finishing."),
    "time_limit": ("Se agotó el tiempo máximo de la tarea.", "The task ran out of time."),
    "repeated": (
        "La misma acción falla una y otra vez, así que me detengo.",
        "The same action keeps failing, so I stopped.",
    ),
    "internal": (
        "Ocurrió un error interno en Aeris. Revisa los registros.",
        "Aeris hit an internal error. Check the logs.",
    ),
    "done": ("Listo.", "Done."),
    "preview": (
        "Plan listo: {n} pasos. Revísalo y apruébalo para ejecutarlo.",
        "Plan ready: {n} steps. Review and approve it to run.",
    ),
    "control_denied": (
        "No se autorizó el modo Control; continúo en segundo plano.",
        "Control mode was not authorized; continuing in the background.",
    ),
    "control_reason": (
        "Aeris usará tu mouse y teclado para: {goal}",
        "Aeris will use your mouse and keyboard to: {goal}",
    ),
    "interrupted": ("Detenido. Tienes el control.", "Stopped. You are in control."),
    "safety_suspended": (
        "La comprobación de seguridad falló, así que suspendí la tarea sin actuar. Reanúdala o cancélala.",
        "The safety check failed, so I suspended the task without acting. Resume it or cancel it.",
    ),
    "config": ("La configuración del modelo no es válida: {detail}", "The model configuration is invalid: {detail}"),
    "auth": (
        "Falta una clave de API válida para {provider}. Agrégala en Ajustes → Modelos.",
        "No valid API key for {provider}. Add it in Settings → Models.",
    ),
    "rate_limit": (
        "{provider} está limitando las solicitudes. Inténtalo de nuevo en un momento.",
        "{provider} is rate limiting requests. Try again in a moment.",
    ),
    "network": ("No se pudo conectar con {provider}.{hint}", "Could not connect to {provider}.{hint}"),
    "context_length": (
        "La pantalla tiene demasiado contenido para el modelo {provider}.",
        "The screen has too much content for the {provider} model.",
    ),
    "model_error": (
        "El modelo {provider} devolvió un error ({kind}): {detail}",
        "The {provider} model returned an error ({kind}): {detail}",
    ),
}


def text_for(key: str, language: str, **values: Any) -> str:
    es, en = _TEXT[key]
    template = es if language == "es" else en
    return template.format(**values) if values else template


def provider_message(exc: ProviderError, language: str) -> str:
    provider = exc.provider or "el proveedor"
    if exc.kind == "auth":
        return text_for("auth", language, provider=provider)
    if exc.kind == "rate_limit":
        return text_for("rate_limit", language, provider=provider)
    if exc.kind in ("network", "timeout"):
        hint = ""
        if exc.provider in ("ollama", "lmstudio"):
            hint = " ¿Está el servidor local en ejecución?" if language == "es" else " Is the local server running?"
        return text_for("network", language, provider=provider, hint=hint)
    if exc.kind == "context_length":
        return text_for("context_length", language, provider=provider)
    return text_for("model_error", language, provider=provider, kind=exc.kind, detail=exc.clean_message[:200])


class TaskAbort(Exception):
    def __init__(self, message: str, state: str = "failed", say: bool = True) -> None:
        super().__init__(message)
        self.message = message
        self.state = state
        self.say = say


@dataclass
class TurnResult:
    finished: str = ""
    payload: Any = None
    actions: int = 0
    ok: int = 0
    failed: int = 0
    transition: bool = False
    said: bool = False
    valid_lines: int = 0
    last_action_wall_ms: float = 0.0


_PHASE_STATE = {"validate": "acting", "execute": "acting"}


class TaskRunner:
    def __init__(
        self, task: Task, deps: AgentDeps, resume: asyncio.Event, on_say: Callable[[str], None] | None = None
    ) -> None:
        self.task = task
        self.deps = deps
        self.resume = resume
        self.on_say = on_say
        self.executor = ActionExecutor(deps)
        self.progress: list[str] = []
        self.feedback: list[str] = []
        self.failures: dict[str, int] = {}
        self.started = mono_ms()
        self.first_action_done = False
        self.coord_space = "pixels"

    @property
    def lang(self) -> str:
        return self.task.language

    # ================================================================ lifecycle
    async def run(self) -> None:
        t = self.task
        try:
            await self._run()
        except asyncio.CancelledError:
            with suppress(Exception):
                await self._finish("cancelled", False, text_for("cancelled", self.lang), say=False)
            raise
        except TaskAbort as exc:
            await self._finish(exc.state, False, exc.message, say=exc.say)
        except RpcError as exc:
            log.warning("task %s: host error %s", t.task_id, exc.message)
            key = "host_gone" if exc.code == UNAVAILABLE else "internal"
            await self._finish("failed", False, text_for(key, self.lang), say=exc.code != UNAVAILABLE)
        except ProviderError as exc:
            log.warning("task %s: provider error %s", t.task_id, exc)
            await self._finish("failed", False, provider_message(exc, self.lang), say=True)
        except Exception:
            log.exception("task %s crashed", t.task_id)
            await self._finish("failed", False, text_for("internal", self.lang), say=True)
        finally:
            with suppress(Exception):
                if self.deps.host.has("overlay"):
                    await self.deps.emit("ui.clear", {})
                state = "waiting_user" if t.state == "waiting_user" else "idle"
                await self.deps.emit("agent.status", {"state": state, "task_id": t.task_id})
            self.deps.telemetry.observe("task_total_ms", mono_ms() - self.started)

    async def _finish(self, state: str, success: bool, summary: str, *, say: bool) -> None:
        t = self.task
        t.state = state
        if state == "completed":
            t.phase = "complete"
        t.result = {"success": success, "summary": summary}
        t.touch()
        if say and summary:
            await self._say(summary)
        await self.deps.emit("task.updated", t.summary())
        await self.deps.memory.save_task(t.summary(), t.source)

    # ================================================================ main loop
    async def _run(self) -> None:
        t, d, s = self.task, self.deps, self.deps.settings
        t.state = "running"
        t.result = None
        t.touch()
        await d.emit("task.updated", t.summary())
        await d.memory.save_task(t.summary(), t.source)
        await self._phase("observe")
        await self._init_scope()
        if t.mode == "control":
            await self._ensure_control()
        if s.agent.instant_commands and t.mode != "guide" and not t.approved_plan and await self._try_instant():
            return

        try:
            provider = d.providers.get("planner")
        except ValueError as exc:
            raise TaskAbort(text_for("config", self.lang, detail=str(exc)[:200])) from exc
        provider = await d.providers.prepare(provider)
        planner = Planner(
            provider, d.telemetry, GenerationConfig(max_tokens=s.models.max_tokens, temperature=s.models.temperature)
        )
        self.coord_space = planner.coord_space
        vision = planner.supports_vision and s.agent.screenshots_to_model and d.host.has("capture")
        system = system_prompt(d.platform, t.mode, vision, planner.coord_space)
        ctx = TurnContext(
            goal=t.text, language=t.language, turn=0, max_turns=s.agent.max_steps, conversation=list(t.conversation)
        )
        if t.approved_plan and t.plan:
            self.feedback.append("The user approved the plan. Execute it now, step by step.")
        no_progress = 0
        done_rejections = 0
        for turn in range(1, s.agent.max_steps + 1):
            await self._checkpoint()
            ctx.turn = turn
            await self._phase("observe")
            obs = await self._observe(vision)
            await self._phase("plan" if turn == 1 else "replan")
            ctx.plan, ctx.progress, ctx.feedback = list(t.plan), list(self.progress), self.feedback
            self.feedback = []
            user = user_message(ctx, obs, include_image=vision, elements_limit=s.agent.elements_max)
            turn_started = mono_ms()
            result = await self._turn(planner, system, user, obs)
            d.telemetry.observe("plan_turn_ms", mono_ms() - turn_started)

            if t.mode == "preview":
                await self._finish_preview(result)
                return
            if result.finished == "fail":
                raise TaskAbort(result.payload.reason)
            if result.finished == "ask":
                await self._finish_ask(result.payload.question, result.said)
                return
            if result.finished == "done":
                accepted, why = await self._accept_done(result, done_rejections)
                if accepted:
                    line = result.payload
                    summary = line.summary or text_for("done", self.lang)
                    await self._finish("completed", line.success, summary, say=not result.said)
                    return
                done_rejections += 1
                self.feedback.append(why)
                continue
            if result.actions == 0:
                no_progress += 1
                self.feedback.append("Your reply had no valid action. Reply only with JSON lines.")
            elif result.ok == 0:
                no_progress += 1
            elif result.transition:
                changed = await self._settle(result.last_action_wall_ms)
                if changed is False:
                    no_progress += 1
                    self.feedback.append("The screen did not visibly change after your last action.")
                else:
                    no_progress = 0
            else:
                no_progress = 0
            if no_progress >= s.agent.max_no_progress:
                raise TaskAbort(text_for("no_progress", self.lang))
        raise TaskAbort(text_for("step_limit", self.lang))

    # ================================================================ one turn
    async def _turn(self, planner: Planner, system: str, user: Message, obs: Observation) -> TurnResult:
        t, s = self.task, self.deps.settings
        res = TurnResult()
        noise = 0
        async with aclosing(planner.items([Message.text("system", system), user])) as items:
            async for item in items:
                if isinstance(item, Noise):
                    noise += 1
                    continue
                if isinstance(item, Rejected):
                    self.feedback.append(f"Ignored an invalid line ({item.reason}): {item.raw[:120]}")
                    continue
                line = self._to_pixels(item.line, obs)
                res.valid_lines += 1
                op = line.op
                if op == "say":
                    await self._say(line.text)
                    res.said = True
                    continue
                if op == "plan":
                    t.plan = [step for step in line.steps]
                    t.touch()
                    await self.deps.emit("task.updated", t.summary())
                    continue
                if op == "point":
                    await self._point(line, obs)
                    continue
                if op in ("done", "fail", "ask"):
                    res.finished, res.payload = op, line
                    break
                if t.mode == "guide":
                    self.feedback.append("Guide mode: you cannot act. Explain with say and point at elements.")
                    continue
                if res.actions >= s.agent.max_actions_per_turn:
                    self.feedback.append(f"Only {s.agent.max_actions_per_turn} actions run per reply; continue now.")
                    res.transition = True
                    break
                await self._checkpoint()
                res.actions += 1
                await self._phase("execute")
                wall = now_ms()
                outcome = await self.executor.execute(t, line, obs)
                self._record(line, outcome)
                if outcome.fatal:
                    raise TaskAbort(text_for("interrupted", self.lang), state="cancelled", say=False)
                if outcome.suspend:
                    await self._suspend(outcome.suspend)
                    res.failed += 1
                    break
                if t.mode == "preview":
                    continue
                if outcome.ok:
                    res.ok += 1
                    res.last_action_wall_ms = wall
                    self._after_ok(line, outcome)
                    if not self.first_action_done:
                        self.first_action_done = True
                        self.deps.telemetry.observe("time_to_first_action_ms", mono_ms() - self.started)
                else:
                    res.failed += 1
                    self._track_failure(line, outcome)
                    break
                if is_transition(line) or outcome.stop_turn:
                    res.transition = True
                    break
        if noise and res.valid_lines == 0:
            self.feedback.append("Prose is ignored: write one JSON object per line.")
        return res

    # ================================================================ phases
    async def _checkpoint(self) -> None:
        t, s = self.task, self.deps.settings
        if mono_ms() - self.started > s.agent.max_seconds * 1000:
            raise TaskAbort(text_for("time_limit", self.lang))
        if not self.resume.is_set():
            previous = t.state
            t.state = "paused"
            t.touch()
            await self.deps.emit("task.updated", t.summary())
            await self.deps.emit("agent.status", {"state": "paused", "task_id": t.task_id})
            paused_at = mono_ms()
            await self.resume.wait()
            self.started += mono_ms() - paused_at  # paused time does not count against the budget
            t.state = previous if previous != "paused" else "running"
            t.touch()
            await self.deps.emit("task.updated", t.summary())

    async def _phase(self, phase: str) -> None:
        t = self.task
        t.phase = phase
        await self.deps.emit(
            "agent.status", {"state": _PHASE_STATE.get(phase, "thinking"), "task_id": t.task_id, "phase": phase}
        )

    async def _init_scope(self) -> None:
        """Task scope: the window the task starts on (or the one the user picked) and its process."""
        t, host = self.task, self.deps.host
        window: dict[str, Any] | None = None
        if t.target_window:
            with suppress(RpcError):
                window = next((w for w in await host.apps() if w.get("window_id") == t.target_window), None)
        if window is None:
            window = host.state.get("foreground")
            if t.target_window and window is not None:
                t.target_window = None
        if window:
            proc = str(window.get("app", {}).get("process_name", "")).lower()
            if proc:
                t.allowed_processes.add(proc)
            window_id = window.get("window_id")
            if t.mode == "background" and not t.target_window and window_id:
                t.target_window = str(window_id)

    async def _ensure_control(self) -> None:
        t, host = self.task, self.deps.host
        reason = text_for("control_reason", self.lang, goal=t.text[:300])
        try:
            granted = await host.request_control(t.task_id, reason)
        except RpcError as exc:
            if exc.code == UNAVAILABLE:
                raise
            granted = False
        if not granted:
            t.mode = "background"
            t.touch()
            await self.deps.emit("task.updated", t.summary())
            await self._say(text_for("control_denied", self.lang))

    async def _observe(self, want_frame: bool) -> Observation:
        t, d, s = self.task, self.deps, self.deps.settings
        window_id = t.target_window if t.mode == "background" else None
        kwargs: dict[str, Any] = {
            "max_edge": s.agent.max_image_edge,
            "quality": s.agent.image_quality,
            "max_nodes": min(2000, s.agent.elements_max * 2),
            "want_frame": want_frame,
        }
        obs = await observe(d.host, window_id=window_id, **kwargs)
        if window_id and obs.snapshot is None and obs.errors:
            t.target_window = None
            self.feedback.append("The task window is gone; you now see the window in front.")
            obs = await observe(d.host, window_id=None, **kwargs)
        d.telemetry.observe("observe_ms", obs.observe_ms)
        if obs.frame is not None and "capture_ms" in obs.frame.header:
            d.telemetry.observe("capture_ms", float(obs.frame.header["capture_ms"]))
        if obs.injection.suspicious:
            log.warning("task %s: possible prompt injection on screen (%d hits)", t.task_id, len(obs.injection.hits))
        return obs

    async def _settle(self, since_wall_ms: float) -> bool | None:
        d, s = self.deps, self.deps.settings
        await self._phase("verify")
        if not d.host.has("capture"):
            await asyncio.sleep(0.3)
            return None
        try:
            result = await d.host.settle(since_wall_ms, timeout_ms=s.agent.settle_timeout_ms, quiet_ms=300)
        except RpcError as exc:
            if exc.code == UNAVAILABLE:
                raise
            return None
        d.telemetry.observe("settle_ms", float(result.get("waited_ms", 0.0)))
        return bool(result.get("changed"))

    async def _accept_done(self, result: TurnResult, rejections: int) -> tuple[bool, str]:
        d, s = self.deps, self.deps.settings
        if result.failed:
            return False, "You wrote done, but an action in that reply failed. Check the screen and continue."
        if result.ok == 0 or rejections >= 2 or not (s.agent.verify_with_model and d.decision.available):
            return True, ""
        if result.transition:
            await self._settle(result.last_action_wall_ms)
        await self._phase("verify")
        started = mono_ms()
        vision_ok = bool(getattr(d.decision.provider, "supports_vision", False)) and d.host.has("capture")
        obs = await self._observe(vision_ok)
        elements, _ = render_elements(obs, 120)
        judged = await d.decision.check_done(self.task.text, result.payload.summary, obs.frame, elements)
        d.telemetry.observe("verify_ms", mono_ms() - started)
        if judged.no:
            return False, f"Verification: the goal does not look achieved yet ({judged.reason}). Continue."
        return True, ""

    # ================================================================ endings
    async def _finish_preview(self, result: TurnResult) -> None:
        t = self.task
        if result.finished == "fail":
            raise TaskAbort(result.payload.reason)
        steps = len(t.plan) or len(t.proposed)
        if not result.said:
            await self._say(text_for("preview", self.lang, n=steps))
        t.state = "waiting_user"
        t.result = {"success": True, "summary": "; ".join(t.proposed)[:4000] or "; ".join(t.plan)[:4000]}
        t.touch()
        await self.deps.emit("task.updated", t.summary())
        await self.deps.memory.save_task(t.summary(), t.source)

    async def _finish_ask(self, question: str, said: bool) -> None:
        t = self.task
        if not said:
            await self._say(question)
        t.state = "waiting_user"
        t.result = {"success": False, "summary": question}
        t.touch()
        await self.deps.emit("task.updated", t.summary())
        await self.deps.memory.save_task(t.summary(), t.source)

    # ================================================================ instant
    async def _try_instant(self) -> bool:
        t, d = self.task, self.deps
        cmd = instant.match(t.text)
        if cmd is None:
            return False
        obs = await observe(d.host, max_edge=640, quality=60, max_nodes=50, want_frame=False)
        for line in cmd.lines:
            await self._phase("execute")
            outcome = await self.executor.execute(t, line, obs)
            self._record(line, outcome)
            if outcome.fatal:
                raise TaskAbort(text_for("interrupted", self.lang), state="cancelled", say=False)
            if outcome.suspend:
                await self._suspend(outcome.suspend)
                return False
            if outcome.ok:
                self._after_ok(line, outcome)
                if not self.first_action_done:
                    self.first_action_done = True
                    d.telemetry.observe("time_to_first_action_ms", mono_ms() - self.started)
                continue
            if outcome.status in ("blocked", "refused", "denied"):
                raise TaskAbort(f"{outcome.summary}: {outcome.feedback}")
            if outcome.status == "proposed":
                continue
            self.feedback.append(f"A quick command failed ({outcome.summary}: {outcome.feedback}). Plan it instead.")
            return False
        d.telemetry.observe("instant_command_ms", mono_ms() - self.started)
        if t.mode == "preview":
            t.plan = [o for o in t.proposed]
            await self._finish_preview(TurnResult())
            return True
        await self._finish("completed", True, cmd.reply_for(self.lang), say=True)
        return True

    # ================================================================ helpers
    async def _suspend(self, code: str) -> None:
        """A safety check failed: nothing else runs until the user resumes the task (fail-closed)."""
        t = self.task
        log.error("task %s suspended: %s", t.task_id, code)
        self.resume.clear()  # the next checkpoint pauses the task and waits for task.resume
        message = text_for("safety_suspended", self.lang)
        with suppress(Exception):
            await self.deps.emit("engine.error", {"code": code, "message": message, "task_id": t.task_id})
        await self._say(message)

    async def _say(self, text: str) -> None:
        t, d = self.task, self.deps
        text = text.strip()
        if not text:
            return
        await d.emit("say", {"text": text[:8000], "final": True, "task_id": t.task_id, "utterance_id": new_id("u")})
        await d.memory.add_message(t.task_id, "assistant", text)
        if self.on_say is not None:
            self.on_say(text)
        try:
            await d.speak(text, t.language)
        except Exception:
            log.exception("speech output failed")

    async def _point(self, line: Any, obs: Observation) -> None:
        d = self.deps
        if not d.host.has("overlay"):
            return
        params: dict[str, Any] = {"task_id": self.task.task_id, "label": (line.label or "")[:120], "ttl_ms": 20000}
        if line.target:
            element = obs.element(line.target)
            if element is None:
                self.feedback.append(f"point: {line.target} is not in the element list")
                return
            params.update(rect=element["rect"], style="highlight")
        elif line.at is not None and obs.frame is not None:
            x, y = line.at
            px, py = obs.frame.to_physical(x / obs.frame.width, y / obs.frame.height)
            params.update(point={"x": round(px, 1), "y": round(py, 1)}, style="pointer")
        else:
            return
        await d.emit("ui.point", params)

    def _to_pixels(self, line: Any, obs: Observation) -> Any:
        """Models with a 0-1000 grid (Gemini) get their points rescaled to screenshot pixels."""
        if self.coord_space != "norm1000" or obs.frame is None:
            return line
        sx, sy = obs.frame.width / 1000.0, obs.frame.height / 1000.0
        update: dict[str, Any] = {}
        if getattr(line, "at", None) is not None:
            update["at"] = [line.at[0] * sx, line.at[1] * sy]
        if line.op == "drag":
            for key in ("from_", "to"):
                value = getattr(line, key)
                if isinstance(value, list):
                    update[key] = [value[0] * sx, value[1] * sy]
        return line.model_copy(update=update) if update else line

    def _record(self, line: Any, outcome: StepOutcome) -> None:
        entry = f"{len(self.progress) + 1}. {outcome.summary} → {outcome.status}"
        if not outcome.ok and outcome.feedback:
            entry += f" ({outcome.feedback})"
        expect = getattr(line, "expect", None)
        if outcome.ok and expect:
            entry += f"; expected: {expect}"
        self.progress.append(entry[:400])

    def _after_ok(self, line: Any, outcome: StepOutcome) -> None:
        t = self.task
        fg = outcome.foreground
        if not fg:
            return
        proc = str(fg.get("app", {}).get("process_name", "")).lower()
        window_id = str(fg.get("window_id", "")) or None
        if line.op in ("open_app", "switch_window", "open_url"):
            if proc:
                t.allowed_processes.add(proc)
            if t.mode == "background":
                t.target_window = window_id
        elif t.mode == "background" and proc in t.allowed_processes and window_id != t.target_window:
            t.target_window = window_id

    def _track_failure(self, line: Any, outcome: StepOutcome) -> None:
        s = self.deps.settings
        key = describe(line)
        count = self.failures.get(key, 0) + 1
        self.failures[key] = count
        if count > s.agent.max_retries_per_step + 2:
            raise TaskAbort(text_for("repeated", self.lang))
        if count > s.agent.max_retries_per_step:
            self.feedback.append(f"STOP repeating '{key}': it failed {count} times. Use a different approach.")
