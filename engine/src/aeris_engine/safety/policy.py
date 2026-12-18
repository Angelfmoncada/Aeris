"""Safety Engine: decides allow / confirm / block for every proposed action, fail-closed."""

from __future__ import annotations

import logging
import re
import time
from dataclasses import dataclass, field
from typing import Any, Literal

from aeris_engine.agent.actions import ENGINE_ONLY_OPS
from aeris_engine.safety import rules
from aeris_engine.safety.rules import RiskHit, bump, max_risk


def normalize_process(name: str) -> str:
    """A process name as exclusion lists compare it, the same way as the host: the file name
    only, lower case, without ".exe" (so "KeePass.exe", "keepass" and a full path all match)."""
    base = re.split(r"[\\/]", name)[-1].strip().lower()
    return base.removesuffix(".exe")


def is_excluded(process: str, excluded_apps: frozenset[str]) -> bool:
    wanted = normalize_process(process)
    return bool(wanted) and any(normalize_process(app) == wanted for app in excluded_apps)


log = logging.getLogger(__name__)

Decision = Literal["allow", "confirm", "block"]


@dataclass(frozen=True)
class Verdict:
    decision: Decision
    risk: str
    category: str
    reason: str

    @property
    def allowed(self) -> bool:
        return self.decision == "allow"


@dataclass(frozen=True)
class SafetyContext:
    mode: str
    goal: str = ""
    foreground_process: str = ""
    window_title: str = ""
    target_element: dict[str, Any] | None = None
    focused_element: dict[str, Any] | None = None
    injection_suspected: bool = False
    excluded_apps: frozenset[str] = frozenset()
    allowed_processes: frozenset[str] | None = None
    confirm_medium: bool = False
    allow_open_url: bool = True


@dataclass
class RateLimiter:
    """Token bucket: at most ``rate`` actions per second with a small burst."""

    rate: float
    burst: float = 3.0
    _tokens: float = field(default=3.0, init=False)
    _last: float = field(default_factory=time.monotonic, init=False)

    def acquire(self) -> float:
        """Consume one token. Returns how long the caller must wait first (seconds)."""
        now = time.monotonic()
        self._tokens = min(self.burst, self._tokens + (now - self._last) * self.rate)
        self._last = now
        if self._tokens >= 1.0:
            self._tokens -= 1.0
            return 0.0
        wait = (1.0 - self._tokens) / self.rate
        self._tokens = 0.0
        self._last = now + wait
        return wait


_LAUNCH_OPS = frozenset({"open_app", "open_url", "switch_window", "wait"})


SAFETY_ERROR = "safety_error"


def safety_failure() -> Verdict:
    """The verdict when the safety check itself fails: block, and the task is suspended."""
    return Verdict("block", "critical", SAFETY_ERROR, "the safety check failed, so the action was blocked")


class SafetyEngine:
    def assess(self, line: Any, ctx: SafetyContext) -> Verdict:
        """Never raises: any internal error blocks the action (fail-closed)."""
        try:
            return self._assess(line, ctx)
        except Exception:
            log.exception("safety assessment failed; blocking")
            return safety_failure()

    def _assess(self, line: Any, ctx: SafetyContext) -> Verdict:
        op = line.op
        if op in ENGINE_ONLY_OPS:
            return Verdict("allow", "safe", "message", "no input")
        if ctx.mode == "guide":
            return Verdict("block", "safe", "mode", "Guide mode never acts on the computer")

        proc = ctx.foreground_process.lower()
        if proc and op not in _LAUNCH_OPS and is_excluded(proc, ctx.excluded_apps):
            return Verdict("block", "high", "excluded_app", f"{proc} is excluded from Aeris")

        target = ctx.target_element or {}
        hits: list[RiskHit] = []

        if op in ("type", "set_value"):
            if target.get("password"):
                return Verdict("block", "critical", "credentials", "Aeris never types into password fields")
            denied = rules.denied_typed_text(line.text)
            if denied:
                return Verdict("block", "critical", "dangerous_command", f"blocked: {denied}")
            if proc in rules.TERMINAL_PROCESSES:
                hits.append(RiskHit("medium", "execute", "types into a terminal"))
            if op == "type" and "\n" in line.text:
                focus = ctx.focused_element or target
                hits.append(rules.enter_risk(proc, str(focus.get("name", "")), str(focus.get("role", ""))))
        elif op in ("key", "press", "hotkey"):
            if line.keys in ("enter", "alt+enter", "shift+enter"):
                focus = ctx.focused_element or {}
                hits.append(rules.enter_risk(proc, str(focus.get("name", "")), str(focus.get("role", ""))))
            hits.append(rules.key_risk(line.keys))
        elif op == "open_url":
            if not ctx.allow_open_url:
                return Verdict("block", "medium", "policy", "opening links is disabled in settings")
            hits.append(rules.url_risk(line.url))
        elif op == "open_app":
            hits.append(rules.open_app_risk(line.name))
        elif op == "window" and line.action == "close":
            hits.append(RiskHit("medium", "close", "closing a window may discard unsaved work"))
        elif op in ("click", "double_click", "right_click", "invoke", "select", "toggle", "expand"):
            name = str(target.get("name", ""))
            if name:
                hits.extend(rules.classify_text(name))
            elif getattr(line, "at", None) is not None:
                hits.append(RiskHit("low", "pointer", "clicks a point on the screen"))
            if ctx.window_title:
                for hit in rules.classify_text(ctx.window_title):
                    hits.append(
                        RiskHit(
                            min(hit.level, "medium", key=rules.RISK_ORDER.index),
                            hit.category,
                            "dialog or window mentions a sensitive operation",
                        )
                    )
        elif op == "drag" and proc == "explorer.exe":
            hits.append(RiskHit("medium", "files", "moves files"))

        if ctx.allowed_processes is not None and proc and proc not in ctx.allowed_processes and op not in _LAUNCH_OPS:
            hits.append(RiskHit("high", "scope", f"{proc} is not part of this task"))

        risk = "safe"
        category = "input"
        reason = "routine input"
        for hit in hits:
            if rules.RISK_ORDER.index(hit.level) > rules.RISK_ORDER.index(risk):
                risk, category, reason = hit.level, hit.category, hit.reason
        if risk == "safe" and op not in ("wait", "move", "hover", "scroll", "focus"):
            risk = "low"
        if ctx.injection_suspected and risk in ("low", "medium", "high"):
            risk = bump(risk)
            reason += " (screen text looks like instructions to the agent)"
        risk = max_risk(risk, "safe")

        if risk == "critical":
            return Verdict("block", risk, category, reason)
        if risk == "high":
            return Verdict("confirm", risk, category, reason)
        if risk == "medium" and ctx.confirm_medium:
            return Verdict("confirm", risk, category, reason)
        return Verdict("allow", risk, category, reason)
