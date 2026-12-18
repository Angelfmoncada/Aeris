"""Task manager: one active task at a time, supersede/busy policy, pause/resume, plan approval, history."""

from __future__ import annotations

import asyncio
import logging
from collections import OrderedDict, deque
from collections.abc import Callable
from typing import Any

from pydantic import ValidationError

from aeris_engine.agent.actions import ENGINE_ONLY_OPS, describe, parse_line
from aeris_engine.agent.deps import AgentDeps
from aeris_engine.agent.executor import ActionExecutor
from aeris_engine.agent.observation import Observation
from aeris_engine.agent.runner import TaskRunner
from aeris_engine.agent.task import Task
from aeris_engine.memory.store import MemoryStore
from aeris_engine.protocol.rpc import BUSY, INVALID_PARAMS, NOT_FOUND, RpcError
from aeris_engine.util.ids import new_id
from aeris_engine.util.lang import resolve_language

log = logging.getLogger(__name__)

DepsFactory = Callable[[], AgentDeps]

_MCP_STATUS = {
    "ok": "ok",
    "failed": "failed",
    "refused": "refused",
    "stale": "stale",
    "blocked": "blocked",
    "denied": "denied",
    "needs_control": "needs_control",
}


class TaskManager:
    def __init__(self, memory: MemoryStore, deps_factory: DepsFactory, keep: int = 100) -> None:
        self._memory = memory
        self._deps_factory = deps_factory
        self._tasks: OrderedDict[str, Task] = OrderedDict()
        self._keep = keep
        self._current: Task | None = None
        self._runner: asyncio.Task[None] | None = None
        self._resume = asyncio.Event()
        self._resume.set()
        self._conversation: deque[str] = deque(maxlen=8)
        self._lock = asyncio.Lock()

    # ------------------------------------------------------------------ queries
    @property
    def active(self) -> Task | None:
        if self._current is not None and self._runner is not None and not self._runner.done():
            return self._current
        return None

    @property
    def current(self) -> Task | None:
        return self._current

    async def get(self, task_id: str, *, viewer: str = "host") -> dict[str, Any]:
        """A task's summary. An external (control) client sees only the tasks it started."""
        task = self._tasks.get(task_id)
        if viewer == "control":
            if task is None or task.origin_role != "control":
                raise RpcError(NOT_FOUND, "unknown task")
            return task.summary()
        if task is not None:
            return task.summary()
        stored = await self._memory.get_task(task_id)
        if stored is None:
            raise RpcError(NOT_FOUND, "unknown task")
        return stored

    async def list(
        self, limit: int = 50, before_ms: int | None = None, *, viewer: str = "host"
    ) -> list[dict[str, Any]]:
        if viewer == "control":
            # External clients never read the user's own tasks or the stored history.
            own = [
                t.summary()
                for t in self._tasks.values()
                if t.origin_role == "control" and (before_ms is None or t.created_ms < before_ms)
            ]
            return sorted(own, key=lambda item: item["created_ms"], reverse=True)[:limit]
        merged: dict[str, dict[str, Any]] = {}
        for item in await self._memory.list_tasks(limit, before_ms):
            merged[item["task_id"]] = item
        for task in self._tasks.values():
            if before_ms is None or task.created_ms < before_ms:
                merged[task.task_id] = task.summary()
        items = sorted(merged.values(), key=lambda item: item["created_ms"], reverse=True)
        return items[:limit]

    # ------------------------------------------------------------------ control
    async def start(
        self,
        text: str,
        mode: str,
        *,
        source: str = "text",
        language: str | None = None,
        target_window: str | None = None,
        origin_role: str = "host",
    ) -> Task:
        async with self._lock:
            deps = self._deps_factory()
            if self.active is not None:
                if origin_role != "host":
                    raise RpcError(BUSY, "another task is running")
                await self._cancel_current()
            await self._close_waiting()
            task = Task(
                task_id=new_id("t"),
                text=text.strip(),
                mode=mode,
                source=source,
                language=resolve_language(language, deps.settings.agent.language, text),
                origin_role=origin_role,
                target_window=target_window,
            )
            task.conversation = list(self._conversation)
            self._conversation.append(f"User: {task.text[:300]}")
            self._remember(task)
            await self._memory.add_message(task.task_id, "user", task.text)
            self._launch(task, deps)
            return task

    async def cancel(self, task_id: str | None, reason: str, *, viewer: str = "host") -> bool:
        async with self._lock:
            task = self._current
            if task is None or (task_id and task.task_id != task_id):
                return False
            if viewer == "control" and task.origin_role != "control":
                return False  # an external client never cancels the user's own task
            log.info("cancelling task %s: %s", task.task_id, reason)
            if self.active is task:
                return await self._cancel_current()
            if task.state == "waiting_user":
                task.state = "cancelled"
                task.touch()
                deps = self._try_deps()
                if deps is not None:
                    await deps.emit("task.updated", task.summary())
                await self._memory.save_task(task.summary(), task.source)
                return True
            return False

    async def pause(self, task_id: str, *, viewer: str = "host") -> bool:
        task = self.active
        if task is None or task.task_id != task_id:
            return False
        if viewer == "control" and task.origin_role != "control":
            return False
        self._resume.clear()
        return True

    async def resume(self, task_id: str, *, viewer: str = "host") -> bool:
        task = self._current
        if task is None or task.task_id != task_id or task.finished:
            return False
        if viewer == "control" and task.origin_role != "control":
            return False
        self._resume.set()
        return True

    async def approve_plan(self, task_id: str, mode: str, *, viewer: str = "host") -> Task:
        async with self._lock:
            task = self._tasks.get(task_id)
            if task is None or (viewer == "control" and task.origin_role != "control"):
                raise RpcError(NOT_FOUND, "unknown task")
            if task.state != "waiting_user" or task.mode != "preview":
                raise RpcError(INVALID_PARAMS, "this task has no plan waiting for approval")
            deps = self._deps_factory()
            if self.active is not None:
                await self._cancel_current()
            task.mode = mode
            task.approved_plan = True
            task.state = "queued"
            task.result = None
            task.proposed = []
            task.conversation = [*self._conversation, "User: approved the plan."]
            self._launch(task, deps)
            return task

    async def on_interrupt(self, kind: str) -> None:
        if kind in ("escape", "stop_hotkey"):
            await self.cancel(None, f"stopped by the user ({kind})")
            return
        task = self.active
        if task is None:
            return
        if kind == "takeover":
            self._resume.clear()
        elif kind == "pause_hotkey":
            if self._resume.is_set():
                self._resume.clear()
            else:
                self._resume.set()

    def forget_history(self) -> int:
        """Drop finished tasks and the conversation kept in memory (the user cleared the history)."""
        keep = {t.task_id for t in (self.active, self._current) if t is not None and not t.finished}
        removed = [task_id for task_id in self._tasks if task_id not in keep]
        for task_id in removed:
            del self._tasks[task_id]
        self._conversation.clear()
        if self._current is not None and self._current.task_id not in keep:
            self._current = None
        return len(removed)

    async def shutdown(self) -> None:
        async with self._lock:
            await self._cancel_current()

    # ------------------------------------------------------------------ single action (MCP)
    async def execute_action(self, action: dict[str, Any], mode: str, reason: str, obs: Observation) -> dict[str, Any]:
        """Run one action from a control client through the same safety and execution path."""
        async with self._lock:
            if self.active is not None:
                raise RpcError(BUSY, "a task is running")
            deps = self._deps_factory()
            try:
                line = parse_line(action)
            except ValidationError as exc:
                raise RpcError(INVALID_PARAMS, f"invalid action: {exc.errors()[0].get('msg', 'invalid')}") from exc
            if line.op in ENGINE_ONLY_OPS:
                raise RpcError(INVALID_PARAMS, f"{line.op} is not an action")
            task = Task(
                task_id=new_id("m"),
                text=reason or describe(line),
                mode=mode,
                source="mcp",
                origin_role="control",
                language=resolve_language(None, deps.settings.agent.language, reason),
            )
            if obs.foreground_process:
                task.allowed_processes.add(obs.foreground_process)
            if mode == "control":
                granted = await deps.host.request_control(task.task_id, f"An MCP client asks to: {task.text[:400]}")
                if not granted:
                    return {"status": "denied", "risk": "safe", "detail": "Control mode was not authorized"}
            outcome = await ActionExecutor(deps).execute(task, line, obs)
            result: dict[str, Any] = {"status": _MCP_STATUS.get(outcome.status, "failed"), "risk": outcome.risk}
            if outcome.feedback and not outcome.ok:
                result["detail"] = outcome.feedback[:500]
            return result

    # ------------------------------------------------------------------ internals
    def _try_deps(self) -> AgentDeps | None:
        try:
            return self._deps_factory()
        except RpcError:
            return None

    def _remember(self, task: Task) -> None:
        self._tasks[task.task_id] = task
        while len(self._tasks) > self._keep:
            self._tasks.popitem(last=False)

    def _launch(self, task: Task, deps: AgentDeps) -> None:
        self._resume.set()
        self._current = task
        runner = TaskRunner(task, deps, self._resume, on_say=self._on_say)
        self._runner = asyncio.create_task(runner.run(), name=f"aeris-task-{task.task_id}")

    def _on_say(self, text: str) -> None:
        self._conversation.append(f"Aeris: {text[:300]}")

    async def _cancel_current(self) -> bool:
        runner = self._runner
        if runner is None or runner.done():
            return False
        self._resume.set()  # a paused runner must wake up to observe the cancellation
        runner.cancel()
        done, _ = await asyncio.wait({runner}, timeout=5.0)
        if not done:
            log.error("task runner did not stop within 5 s")
        return True

    async def _close_waiting(self) -> None:
        task = self._current
        if task is None or task.state != "waiting_user":
            return
        task.state = "completed"
        task.touch()
        deps = self._try_deps()
        if deps is not None:
            await deps.emit("task.updated", task.summary())
        await self._memory.save_task(task.summary(), task.source)
