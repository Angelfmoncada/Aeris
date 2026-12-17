"""Planner action lines: what models write, validated, classified and converted to wire actions.

Models write one JSON object per line. Targets are either an element id from the current
snapshot (``"target": "e12"``) or a point in screenshot pixels (``"at": [x, y]``).
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Annotated, Any, Literal

from pydantic import (
    BaseModel,
    ConfigDict,
    Field,
    StringConstraints,
    TypeAdapter,
    field_validator,
    model_validator,
)

ElementId = Annotated[str, Field(pattern=r"^e[0-9]{1,5}$")]
PixelPoint = Annotated[list[float], Field(min_length=2, max_length=2)]
Short = Annotated[str, Field(max_length=300)]
# Text typed into applications is payload: keep leading/trailing whitespace and newlines.
Verbatim = StringConstraints(strip_whitespace=False)

MODIFIERS = ("ctrl", "alt", "shift", "win")
_KEY_ALIASES = {
    "control": "ctrl",
    "ctl": "ctrl",
    "cmd": "win",
    "command": "win",
    "super": "win",
    "meta": "win",
    "windows": "win",
    "option": "alt",
    "opt": "alt",
    "return": "enter",
    "escape": "esc",
    "del": "delete",
    "ins": "insert",
    "pgup": "pageup",
    "pgdn": "pagedown",
    "page_up": "pageup",
    "page_down": "pagedown",
    "arrowup": "up",
    "arrowdown": "down",
    "arrowleft": "left",
    "arrowright": "right",
    "spacebar": "space",
    "bksp": "backspace",
    "back": "backspace",
    "prtsc": "printscreen",
    "+": "plus",
    "-": "minus",
    ",": "comma",
    ".": "period",
    "/": "slash",
    "\\": "backslash",
    ";": "semicolon",
    "'": "quote",
    "[": "bracketleft",
    "]": "bracketright",
    "`": "backquote",
    "=": "equal",
}
NAMED_KEYS = {
    "enter",
    "tab",
    "esc",
    "space",
    "backspace",
    "delete",
    "insert",
    "home",
    "end",
    "pageup",
    "pagedown",
    "up",
    "down",
    "left",
    "right",
    "capslock",
    "printscreen",
    "menu",
    "plus",
    "minus",
    "comma",
    "period",
    "slash",
    "backslash",
    "semicolon",
    "quote",
    "bracketleft",
    "bracketright",
    "backquote",
    "equal",
    "volumeup",
    "volumedown",
    "volumemute",
    "mediaplaypause",
    "medianext",
    "mediaprev",
    *(f"f{i}" for i in range(1, 25)),
}


def normalize_keys(combo: str) -> str:
    """Normalize 'Ctrl + Shift + S' -> 'ctrl+shift+s'. Raises ValueError on unknown keys."""
    raw = combo.strip().lower().replace(" ", "")
    if not raw:
        raise ValueError("empty key combination")
    parts = [p for p in raw.split("+") if p] if raw != "+" else ["+"]
    if raw.endswith("++"):
        parts.append("+")
    keys: list[str] = []
    for part in parts:
        key = _KEY_ALIASES.get(part, part)
        if not (key in MODIFIERS or key in NAMED_KEYS or (len(key) == 1 and key.isalnum() and key.isascii())):
            raise ValueError(f"unknown key '{part}'")
        if key in keys:
            continue
        keys.append(key)
    mods = [k for k in MODIFIERS if k in keys]
    rest = [k for k in keys if k not in MODIFIERS]
    if len(rest) > 1:
        raise ValueError("only one non-modifier key per combination")
    return "+".join(mods + rest)


class _Line(BaseModel):
    model_config = ConfigDict(extra="forbid", str_strip_whitespace=True)
    why: Short | None = None
    expect: Short | None = None


class _Targeted(_Line):
    target: ElementId | None = None
    at: PixelPoint | None = None

    @model_validator(mode="after")
    def _one_target(self) -> _Targeted:
        if self.target is not None and self.at is not None:
            raise ValueError("use either 'target' or 'at', not both")
        return self


class _NeedsTarget(_Targeted):
    @model_validator(mode="after")
    def _required(self) -> _NeedsTarget:
        if self.target is None and self.at is None:
            raise ValueError("needs 'target' (element id) or 'at' ([x, y])")
        return self


class Click(_NeedsTarget):
    op: Literal["click", "double_click", "right_click"]
    button: Literal["left", "right", "middle"] = "left"
    count: int = Field(1, ge=1, le=3)


class Move(_NeedsTarget):
    op: Literal["move", "hover"]


class Drag(_Line):
    op: Literal["drag"]
    from_: ElementId | PixelPoint = Field(alias="from")
    to: ElementId | PixelPoint
    model_config = ConfigDict(extra="forbid", populate_by_name=True)


class Scroll(_Targeted):
    op: Literal["scroll"]
    direction: Literal["up", "down", "left", "right"]
    amount: int = Field(3, ge=1, le=30)


class TypeText(_Targeted):
    op: Literal["type"]
    text: Annotated[str, Verbatim, Field(min_length=1, max_length=4000)]


class SetValue(_Line):
    op: Literal["set_value"]
    target: ElementId
    text: Annotated[str, Verbatim, Field(max_length=4000)]


class Key(_Line):
    op: Literal["key", "press", "hotkey"]
    keys: Annotated[str, Field(min_length=1, max_length=64)]
    repeat: int = Field(1, ge=1, le=20)

    @field_validator("keys")
    @classmethod
    def _norm(cls, value: str) -> str:
        return normalize_keys(value)


class ElementOp(_Line):
    op: Literal["invoke", "toggle", "select", "expand", "collapse", "focus"]
    target: ElementId


class OpenApp(_Line):
    op: Literal["open_app"]
    name: Annotated[str, Field(min_length=1, max_length=200)]


class OpenUrl(_Line):
    op: Literal["open_url"]
    url: Annotated[str, Field(min_length=4, max_length=2048)]

    @field_validator("url")
    @classmethod
    def _scheme(cls, value: str) -> str:
        low = value.lower()
        if not (low.startswith("http://") or low.startswith("https://") or low.startswith("mailto:")):
            raise ValueError("only http, https and mailto links can be opened")
        return value


class SwitchWindow(_Line):
    op: Literal["switch_window"]
    title: Annotated[str, Field(max_length=200)] | None = None
    process: Annotated[str, Field(max_length=260)] | None = None

    @model_validator(mode="after")
    def _some(self) -> SwitchWindow:
        if not self.title and not self.process:
            raise ValueError("switch_window needs 'title' or 'process'")
        return self


class WindowOp(_Line):
    op: Literal["window"]
    action: Literal["minimize", "maximize", "restore", "close"]


class Wait(_Line):
    op: Literal["wait"]
    ms: int = Field(500, ge=0, le=10000)


class Say(_Line):
    op: Literal["say"]
    text: Annotated[str, Field(min_length=1, max_length=4000)]


class Plan(_Line):
    op: Literal["plan"]
    steps: Annotated[list[Annotated[str, Field(max_length=300)]], Field(min_length=1, max_length=30)]


class Point(_NeedsTarget):
    op: Literal["point"]
    label: Annotated[str, Field(max_length=120)] = ""


class Ask(_Line):
    op: Literal["ask"]
    question: Annotated[str, Field(min_length=1, max_length=1000)]


class Done(_Line):
    op: Literal["done"]
    summary: Annotated[str, Field(max_length=4000)] = ""
    success: bool = True


class Fail(_Line):
    op: Literal["fail"]
    reason: Annotated[str, Field(min_length=1, max_length=1000)]


PlannerLine = Annotated[
    Click
    | Move
    | Drag
    | Scroll
    | TypeText
    | SetValue
    | Key
    | ElementOp
    | OpenApp
    | OpenUrl
    | SwitchWindow
    | WindowOp
    | Wait
    | Say
    | Plan
    | Point
    | Ask
    | Done
    | Fail,
    Field(discriminator="op"),
]
LINE_ADAPTER: TypeAdapter[Any] = TypeAdapter(PlannerLine)

ENGINE_ONLY_OPS = frozenset({"say", "plan", "point", "ask", "done", "fail"})
INPUT_OPS = frozenset(
    {
        "click",
        "double_click",
        "right_click",
        "move",
        "hover",
        "drag",
        "scroll",
        "type",
        "set_value",
        "key",
        "press",
        "hotkey",
        "invoke",
        "toggle",
        "select",
        "expand",
        "collapse",
        "focus",
        "open_app",
        "open_url",
        "switch_window",
        "window",
        "wait",
    }
)
_CHAIN_SAFE_KEYS = frozenset(
    {
        "backspace",
        "delete",
        "left",
        "right",
        "home",
        "end",
        "ctrl+a",
        "ctrl+c",
        "ctrl+x",
        "ctrl+v",
        "ctrl+z",
        "shift+left",
        "shift+right",
        "shift+home",
        "shift+end",
        "ctrl+left",
        "ctrl+right",
        "space",
    }
)


def parse_line(obj: Any) -> Any:
    """Validate one decoded JSON object as a planner line (raises pydantic.ValidationError)."""
    if isinstance(obj, dict) and isinstance(obj.get("op"), str):
        obj = {**obj, "op": obj["op"].strip().lower()}
    return LINE_ADAPTER.validate_python(obj)


def is_transition(line: Any) -> bool:
    """True when the action can change what is on screen, so the turn must stop and observe."""
    op = line.op
    if op in ENGINE_ONLY_OPS:
        return op in ("done", "fail", "ask")
    if op in ("type", "set_value", "focus", "toggle", "wait", "move", "hover"):
        if op == "type" and "\n" in line.text:
            return True
        return False
    if op in ("key", "press", "hotkey"):
        return line.keys not in _CHAIN_SAFE_KEYS
    return True


@dataclass(frozen=True)
class ObservationRef:
    """What the model saw: needed to turn element ids and pixels into wire targets."""

    snapshot_id: str | None
    element_ids: frozenset[str]
    frame_id: str | None
    frame_width: int
    frame_height: int


class TargetError(ValueError):
    pass


def _target(ref: ObservationRef, element: str | None, at: list[float] | None) -> dict[str, Any]:
    if element is not None:
        if ref.snapshot_id is None or element not in ref.element_ids:
            raise TargetError(f"element {element} is not in the current element list")
        return {"element": element, "snapshot": ref.snapshot_id}
    if at is not None:
        if ref.frame_id is None or ref.frame_width <= 0 or ref.frame_height <= 0:
            raise TargetError("no screenshot available to place a point")
        x, y = at
        if not (0 <= x <= ref.frame_width and 0 <= y <= ref.frame_height):
            raise TargetError(f"point {at} is outside the {ref.frame_width}x{ref.frame_height} screenshot")
        nx = min(max(x / ref.frame_width, 0.0), 1.0)
        ny = min(max(y / ref.frame_height, 0.0), 1.0)
        return {"point": {"x": round(nx, 5), "y": round(ny, 5)}, "frame": ref.frame_id}
    raise TargetError("missing target")


def _either(ref: ObservationRef, value: str | list[float]) -> dict[str, Any]:
    if isinstance(value, str):
        return _target(ref, value, None)
    return _target(ref, None, value)


def to_wire(line: Any, ref: ObservationRef) -> dict[str, Any]:
    """Convert a validated planner line into a protocol ``Action`` object."""
    op = line.op
    if op in ("click", "double_click", "right_click"):
        button = "right" if op == "right_click" else line.button
        count = 2 if op == "double_click" else line.count
        return {"op": "click", "target": _target(ref, line.target, line.at), "button": button, "count": count}
    if op in ("move", "hover"):
        return {"op": "move", "target": _target(ref, line.target, line.at)}
    if op == "drag":
        return {"op": "drag", "from": _either(ref, line.from_), "to": _either(ref, line.to)}
    if op == "scroll":
        out: dict[str, Any] = {"op": "scroll", "direction": line.direction, "amount": line.amount}
        if line.target is not None or line.at is not None:
            out["target"] = _target(ref, line.target, line.at)
        return out
    if op == "type":
        out = {"op": "type", "text": line.text}
        if line.target is not None or line.at is not None:
            out["target"] = _target(ref, line.target, line.at)
        return out
    if op == "set_value":
        return {"op": "set_value", "target": _target(ref, line.target, None), "text": line.text}
    if op in ("key", "press", "hotkey"):
        out = {"op": "key", "keys": line.keys}
        if line.repeat > 1:
            out["repeat"] = line.repeat
        return out
    if op in ("invoke", "toggle", "select", "expand", "collapse", "focus"):
        return {"op": op, "target": _target(ref, line.target, None)}
    if op == "open_app":
        return {"op": "open_app", "name": line.name}
    if op == "open_url":
        return {"op": "open_url", "url": line.url}
    if op == "switch_window":
        out = {"op": "switch_window"}
        if line.title:
            out["title"] = line.title
        if line.process:
            out["process"] = line.process
        return out
    if op == "window":
        return {"op": "window", "action": line.action}
    if op == "wait":
        return {"op": "wait", "ms": line.ms}
    raise TargetError(f"{op} is not an input action")


def describe(line: Any) -> str:
    """Short human-readable summary used in task steps and confirmations."""
    op = line.op
    target = getattr(line, "target", None) or (getattr(line, "at", None) and f"({line.at[0]:.0f},{line.at[1]:.0f})")
    if op in ("type", "set_value"):
        text = line.text if len(line.text) <= 60 else line.text[:57] + "…"
        return f"{op} “{text}”" + (f" → {target}" if target else "")
    if op in ("key", "press", "hotkey"):
        return f"key {line.keys}" + (f" ×{line.repeat}" if line.repeat > 1 else "")
    if op == "open_app":
        return f"open app {line.name}"
    if op == "open_url":
        return f"open {line.url[:80]}"
    if op == "switch_window":
        return f"switch to {line.title or line.process}"
    if op == "scroll":
        return f"scroll {line.direction} ×{line.amount}"
    if op == "wait":
        return f"wait {line.ms} ms"
    if op == "window":
        return f"{line.action} window"
    if op == "drag":
        return "drag"
    return f"{op} {target}" if target else op
