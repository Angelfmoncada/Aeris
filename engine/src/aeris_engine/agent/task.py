"""Task record shared by the runner, the task manager and the history store."""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any

from aeris_engine.util.ids import now_ms

TERMINAL_STATES = frozenset({"completed", "failed", "cancelled"})


@dataclass
class Task:
    task_id: str
    text: str
    mode: str
    source: str = "text"
    language: str = "auto"
    origin_role: str = "host"
    target_window: str | None = None
    created_ms: int = field(default_factory=lambda: int(now_ms()))
    updated_ms: int = 0
    state: str = "queued"
    phase: str | None = None
    steps: int = 0
    plan: list[str] = field(default_factory=list)
    result: dict[str, Any] | None = None
    allowed_processes: set[str] = field(default_factory=set)
    conversation: list[str] = field(default_factory=list)
    proposed: list[str] = field(default_factory=list)
    approved_plan: bool = False

    def touch(self) -> None:
        self.updated_ms = int(now_ms())

    @property
    def finished(self) -> bool:
        return self.state in TERMINAL_STATES

    @property
    def active(self) -> bool:
        return self.state in ("queued", "running", "paused")

    def summary(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "task_id": self.task_id,
            "text": self.text[:4000],
            "mode": self.mode,
            "state": self.state,
            "steps": self.steps,
            "created_ms": self.created_ms,
            "updated_ms": self.updated_ms or self.created_ms,
        }
        if self.phase:
            out["phase"] = self.phase
        if self.plan:
            out["plan"] = [step[:300] for step in self.plan[:50]]
        if self.result is not None:
            out["result"] = {
                "success": bool(self.result.get("success")),
                "summary": str(self.result.get("summary", ""))[:4000],
            }
        return out
