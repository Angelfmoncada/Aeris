"""Test doubles for the native host: a tiny simulated desktop that speaks the real protocol.

This is a test double for the *host process* (which is Rust in production). The engine under test
is the real engine, talking over a real loopback WebSocket with real authentication.
"""

from __future__ import annotations

import asyncio
import io
import itertools
import time
from dataclasses import dataclass, field
from typing import Any

from PIL import Image, ImageDraw

from aeris_engine.client import EngineClient
from aeris_engine.protocol import media

DISPLAY = {"id": "d0", "name": "TEST", "bounds": {"x": 0, "y": 0, "w": 1280, "h": 800}, "scale": 1.0, "primary": True}


def _window(window_id: str, process: str, title: str, pid: int) -> dict[str, Any]:
    return {
        "window_id": window_id,
        "app": {"pid": pid, "process_name": process},
        "title": title,
        "bounds": {"x": 0, "y": 0, "w": 1280, "h": 800},
        "display_id": "d0",
        "focused": True,
    }


@dataclass
class FakeUi:
    """One foreground window with a text field and buttons; actions change its state."""

    process: str = "notepad.exe"
    title: str = "Sin título: Bloc de notas"
    text: str = ""
    saved: bool = False
    sent: bool = False
    needs_control_for_keys: bool = False
    stale_once: bool = False
    takeover_once: bool = False
    password_field: bool = False
    # When set, the host refuses every action with this error (a missing OS permission, say).
    refuse_with: dict[str, str] | None = None
    extra_elements: list[dict[str, Any]] = field(default_factory=list)
    executed: list[dict[str, Any]] = field(default_factory=list)
    opened_apps: list[str] = field(default_factory=list)
    snapshots: int = 0
    current_snapshot: str = ""
    window: dict[str, Any] = field(default_factory=dict)

    def __post_init__(self) -> None:
        self.window = _window("w1", self.process, self.title, 100)

    def elements(self) -> list[dict[str, Any]]:
        els = [
            {
                "id": "e1",
                "role": "edit",
                "name": "Editor de texto",
                "value": self.text[:200],
                "enabled": True,
                "focused": True,
                "rect": {"x": 10, "y": 60, "w": 1260, "h": 600},
                "actions": ["set_value", "focus"],
            },
            {
                "id": "e2",
                "role": "button",
                "name": "Guardar",
                "enabled": True,
                "rect": {"x": 10, "y": 10, "w": 80, "h": 30},
                "actions": ["invoke"],
            },
            {
                "id": "e3",
                "role": "button",
                "name": "Enviar mensaje",
                "enabled": True,
                "rect": {"x": 100, "y": 10, "w": 120, "h": 30},
                "actions": ["invoke"],
            },
        ]
        if self.password_field:
            els.append(
                {
                    "id": "e4",
                    "role": "edit",
                    "name": "Contraseña",
                    "password": True,
                    "enabled": True,
                    "value": "s3cr3t-value",
                    "rect": {"x": 10, "y": 700, "w": 300, "h": 30},
                    "actions": ["set_value", "focus"],
                }
            )
        return els + self.extra_elements

    def snapshot(self) -> dict[str, Any]:
        self.snapshots += 1
        self.current_snapshot = f"s{self.snapshots}"
        return {
            "snapshot_id": self.current_snapshot,
            "captured_ms": time.time() * 1000,
            "window": self.window,
            "elements": self.elements(),
            "truncated": False,
        }

    def _element(self, target: dict[str, Any]) -> dict[str, Any] | None:
        return next((e for e in self.elements() if e["id"] == target.get("element")), None)

    def apply(self, request: dict[str, Any]) -> dict[str, Any]:
        action = request["action"]
        op = action["op"]
        self.executed.append(request)
        base = {"action_id": request["action_id"], "exec_ms": 3.0, "foreground": self.window}
        if self.refuse_with:
            return {**base, "status": "refused", "error": dict(self.refuse_with)}
        target = action.get("target")
        if target and "element" in target:
            if self.stale_once:
                self.stale_once = False
                return {**base, "status": "stale", "error": {"code": "stale_target", "message": "element moved"}}
            if target["snapshot"] != self.current_snapshot:
                return {**base, "status": "stale", "error": {"code": "stale_target", "message": "old snapshot"}}
            element = self._element(target)
            if element is None:
                return {**base, "status": "failed", "error": {"code": "element_not_found", "message": "gone"}}
            if element.get("password") and op in ("type", "set_value"):
                return {**base, "status": "refused", "error": {"code": "password_field", "message": "password"}}
        if op == "type":
            if self.takeover_once:
                # the user grabs the mouse halfway through: the host stops injecting and reports it
                self.takeover_once = False
                self.text += action["text"][: len(action["text"]) // 2]
                return {**base, "status": "failed", "error": {"code": "user_interrupted", "message": "takeover"}}
            self.text += action["text"]
            return {**base, "status": "ok", "via": "uia_value"}
        if op == "set_value":
            self.text = action["text"]
            return {**base, "status": "ok", "via": "uia_value"}
        if op in ("invoke", "click"):
            element = self._element(target or {})
            if element and element["name"] == "Guardar":
                self.saved = True
            if element and element["name"].startswith("Enviar"):
                self.sent = True
            return {**base, "status": "ok", "via": "uia_invoke" if op == "invoke" else "input_mouse"}
        if op == "key":
            if self.needs_control_for_keys and request["mode"] == "background":
                return {**base, "status": "needs_control", "error": {"code": "mode_forbidden", "message": "keys"}}
            if action["keys"] == "ctrl+s":
                self.saved = True
            return {**base, "status": "ok", "via": "input_keyboard"}
        if op == "open_app":
            self.opened_apps.append(action["name"])
            self.window = _window("w2", f"{action['name']}.exe", action["name"], 200)
            return {**base, "status": "ok", "via": "shell", "foreground": self.window}
        return {**base, "status": "ok", "via": "none"}


def frame_jpeg(width: int = 640, height: int = 400) -> bytes:
    img = Image.new("RGB", (width, height), (235, 235, 235))
    draw = ImageDraw.Draw(img)
    draw.rectangle((5, 30, width - 5, height - 5), outline=(0, 0, 0))
    draw.rectangle((5, 5, 45, 20), fill=(30, 90, 200))
    buf = io.BytesIO()
    img.save(buf, "JPEG", quality=70)
    return buf.getvalue()


class FakeHost:
    def __init__(
        self,
        url: str,
        token: str,
        ui: FakeUi,
        *,
        approve: bool = True,
        grant_control: bool = True,
        capabilities: list[str] | None = None,
    ) -> None:
        self.ui = ui
        self.approve = approve
        self.grant_control = grant_control
        self.notifications: list[tuple[str, dict[str, Any]]] = []
        self.confirms: list[dict[str, Any]] = []
        self.control_requests: list[dict[str, Any]] = []
        self.spoken: list[str] = []
        self.audio_out: list[dict[str, Any]] = []
        self._frames = itertools.count(1)
        caps = capabilities or [
            "capture",
            "elements",
            "input",
            "input.background",
            "overlay",
            "confirm",
            "speech.native",
            "audio.out",
        ]
        self.client = EngineClient(url, "host", token, name="fake-host", capabilities=caps, displays=[DISPLAY])
        self.client.on_request = self._on_request
        self.client.on_notification = self._on_notification
        self.client.on_binary = self._on_binary

    async def start(self) -> FakeHost:
        await self.client.connect()
        await self.client.notify(
            "host.state",
            {"foreground": self.ui.window, "control_authorized": False, "capture_active": True, "displays": [DISPLAY]},
        )
        return self

    async def close(self) -> None:
        await self.client.close()

    def methods(self, name: str) -> list[dict[str, Any]]:
        return [params for method, params in self.notifications if method == name]

    @property
    def connected(self) -> bool:
        peer = self.client.peer
        return peer is not None and not peer.closed.is_set()

    def saw_end_of(self, task_id: str) -> bool:
        """The last notification of a task's run (agent.status idle or waiting_user) arrived."""
        return any(
            p.get("task_id") == task_id and p.get("state") in ("idle", "waiting_user")
            for p in self.methods("agent.status")
        )

    async def _on_notification(self, method: str, params: dict[str, Any]) -> None:
        self.notifications.append((method, params))

    def _on_binary(self, frame: media.MediaFrame) -> None:
        if frame.kind == media.MediaKind.AUDIO_OUT:
            self.audio_out.append(frame.header)

    async def _on_request(self, method: str, params: dict[str, Any]) -> Any:
        ui = self.ui
        if method == "observe.frame":
            frame_id = f"f{next(self._frames)}"
            header = {
                "frame_id": frame_id,
                "display_id": "d0",
                "captured_ms": time.time() * 1000,
                "width": 640,
                "height": 400,
                "format": "jpeg",
                "region": {"x": 0, "y": 0, "w": 1280, "h": 800},
                "scale": 0.5,
                "reason": "request",
                "capture_ms": 2.0,
            }
            assert self.client.peer is not None
            await self.client.peer.send_binary(media.encode(media.MediaKind.SCREEN_FRAME, header, frame_jpeg()))
            return {"frame_id": frame_id}
        if method == "observe.elements":
            return ui.snapshot()
        if method == "observe.settle":
            return {"changed": True, "settled": True, "waited_ms": 5.0}
        if method == "apps.list":
            return {"windows": [ui.window]}
        if method == "act.execute":
            await asyncio.sleep(0)
            result = ui.apply(params)
            if result.get("error", {}).get("code") == "user_interrupted":
                await self.client.notify("user.interrupt", {"kind": "takeover"})  # same order as the real host
            return result
        if method == "ui.confirm":
            self.confirms.append(params)
            return {"approved": self.approve, "by": "user"}
        if method == "ui.request_control":
            self.control_requests.append(params)
            return {"granted": self.grant_control}
        if method == "speech.native":
            self.spoken.append(params["text"])
            return {"ok": True}
        raise AssertionError(f"unexpected host request {method}")
