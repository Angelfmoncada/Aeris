"""OBSERVE / UNDERSTAND: collect a frame and an element snapshot and render them for the model."""

from __future__ import annotations

import asyncio
import logging
from dataclasses import dataclass, field
from typing import Any

from aeris_engine.agent.actions import ObservationRef
from aeris_engine.protocol.rpc import RpcError
from aeris_engine.safety.injection import InjectionReport, scan
from aeris_engine.session.frames import Frame
from aeris_engine.session.host_link import HostLink
from aeris_engine.util.ids import mono_ms
from aeris_engine.util.text import clean_untrusted, quote

log = logging.getLogger(__name__)

_INTERACTIVE = (
    "button",
    "edit",
    "combobox",
    "checkbox",
    "radio",
    "link",
    "hyperlink",
    "menuitem",
    "menu",
    "tabitem",
    "listitem",
    "treeitem",
    "slider",
    "spinner",
    "splitbutton",
    "document",
    "dataitem",
    "cell",
    "scrollbar",
)
_CONTEXT = (
    "text",
    "header",
    "headeritem",
    "image",
    "statusbar",
    "titlebar",
    "toolbar",
    "group",
    "pane",
    "window",
    "list",
    "tree",
    "tab",
    "table",
    "menubar",
)


@dataclass
class Observation:
    frame: Frame | None = None
    snapshot: dict[str, Any] | None = None
    window: dict[str, Any] | None = None
    elements: dict[str, dict[str, Any]] = field(default_factory=dict)
    injection: InjectionReport = field(default_factory=InjectionReport)
    observe_ms: float = 0.0
    errors: list[str] = field(default_factory=list)

    @property
    def foreground_process(self) -> str:
        app = (self.window or {}).get("app") or {}
        return str(app.get("process_name", "")).lower()

    @property
    def window_title(self) -> str:
        return clean_untrusted((self.window or {}).get("title", ""), 160)

    def ref(self) -> ObservationRef:
        return ObservationRef(
            snapshot_id=self.snapshot["snapshot_id"] if self.snapshot else None,
            element_ids=frozenset(self.elements),
            frame_id=self.frame.frame_id if self.frame else None,
            frame_width=self.frame.width if self.frame else 0,
            frame_height=self.frame.height if self.frame else 0,
        )

    def element(self, element_id: str | None) -> dict[str, Any] | None:
        return self.elements.get(element_id) if element_id else None

    def focused(self) -> dict[str, Any] | None:
        return next((e for e in self.elements.values() if e.get("focused")), None)

    def center_in_frame(self, el: dict[str, Any]) -> tuple[int, int] | None:
        if self.frame is None:
            return None
        r = el["rect"]
        fx, fy = self.frame.physical_to_frame(r["x"] + r["w"] / 2, r["y"] + r["h"] / 2)
        if 0 <= fx <= self.frame.width and 0 <= fy <= self.frame.height:
            return round(fx), round(fy)
        return None


async def observe(
    host: HostLink,
    *,
    max_edge: int,
    quality: int,
    max_nodes: int,
    want_frame: bool = True,
    window_id: str | None = None,
) -> Observation:
    started = mono_ms()
    obs = Observation()

    async def get_frame() -> None:
        if not (want_frame and host.has("capture")):
            return
        try:
            obs.frame = await host.observe_frame(max_edge=max_edge, quality=quality)
        except (RpcError, TimeoutError) as exc:
            obs.errors.append(f"screenshot unavailable: {getattr(exc, 'message', exc)}")

    async def get_elements() -> None:
        if not host.has("elements"):
            return
        try:
            snap = await host.observe_elements(window_id=window_id, max_nodes=max_nodes)
        except (RpcError, TimeoutError) as exc:
            obs.errors.append(f"element tree unavailable: {getattr(exc, 'message', exc)}")
            return
        obs.snapshot = snap
        obs.window = snap.get("window")
        obs.elements = {e["id"]: e for e in snap.get("elements", [])}

    await asyncio.gather(get_frame(), get_elements())
    if obs.window is None:
        obs.window = host.state.get("foreground")
    texts = [("window title", str((obs.window or {}).get("title", "")))]
    texts += [(f"element {e['id']}", f"{e.get('name', '')} {e.get('value', '')}") for e in obs.elements.values()]
    obs.injection = scan(texts)
    obs.observe_ms = mono_ms() - started
    return obs


def _rank(el: dict[str, Any]) -> int:
    role = el.get("role", "")
    if role in _INTERACTIVE and el.get("enabled", True):
        return 0
    if role in _INTERACTIVE:
        return 1
    if el.get("name"):
        return 2
    return 3


def render_elements(obs: Observation, limit: int) -> tuple[str, int]:
    """Compact, sanitized element list for the prompt. Returns (text, omitted count)."""
    items = [e for e in obs.elements.values() if e.get("role") not in ("unknown",)]
    items.sort(key=lambda e: (_rank(e), e["rect"]["y"], e["rect"]["x"]))
    shown = [e for e in items if _rank(e) < 3][:limit]
    lines: list[str] = []
    for el in sorted(shown, key=lambda e: int(e["id"][1:])):
        parts = [el["id"], el.get("role", "?")]
        name = clean_untrusted(el.get("name"), 80)
        if name:
            parts.append(quote(name))
        value = clean_untrusted(el.get("value"), 60)
        if value and value != name:
            parts.append(f"value={quote(value)}")
        flags = [f for f in ("focused", "checked", "expanded", "selected") if el.get(f)]
        if not el.get("enabled", True):
            flags.append("disabled")
        if el.get("password"):
            flags.append("password-field")
        if flags:
            parts.append("(" + ",".join(flags) + ")")
        center = obs.center_in_frame(el)
        if center:
            parts.append(f"@{center[0]},{center[1]}")
        acts = [a for a in el.get("actions", []) if a not in ("focus",)]
        if acts:
            parts.append("[" + ",".join(acts) + "]")
        lines.append(" ".join(parts))
    return "\n".join(lines), max(0, len(items) - len(shown))
