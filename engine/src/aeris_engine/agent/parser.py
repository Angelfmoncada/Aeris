"""Streaming parser: turns model text deltas into validated planner lines as soon as each completes."""

from __future__ import annotations

import json
import re
from dataclasses import dataclass
from typing import Any

from pydantic import ValidationError

from aeris_engine.agent.actions import parse_line

_BULLET = re.compile(r"^\s*(?:[-*•]|\d{1,3}[.)])\s+")
_MAX_OBJECT_CHARS = 20000


@dataclass(frozen=True)
class Parsed:
    line: Any
    raw: str


@dataclass(frozen=True)
class Rejected:
    raw: str
    reason: str


@dataclass(frozen=True)
class Noise:
    raw: str


Item = Parsed | Rejected | Noise


def _balance(text: str) -> int:
    """Bracket depth of ``text`` ignoring brackets inside JSON strings."""
    depth = 0
    in_str = False
    escape = False
    for ch in text:
        if in_str:
            if escape:
                escape = False
            elif ch == "\\":
                escape = True
            elif ch == '"':
                in_str = False
            continue
        if ch == '"':
            in_str = True
        elif ch in "{[":
            depth += 1
        elif ch in "}]":
            depth -= 1
    return depth


def _validation_reason(exc: ValidationError) -> str:
    errors = exc.errors()
    if not errors:
        return "invalid action"
    first = errors[0]
    loc = ".".join(str(p) for p in first.get("loc", ()) if not isinstance(p, int))
    msg = str(first.get("msg", "invalid"))
    return f"{loc}: {msg}" if loc else msg


class LineParser:
    """Feed text deltas; get back complete items in order."""

    def __init__(self) -> None:
        self._buf = ""
        self._obj = ""  # accumulating a multi-line JSON object/array
        self._in_think = False
        self.items_seen = 0

    def feed(self, delta: str) -> list[Item]:
        self._buf += delta
        out: list[Item] = []
        while "\n" in self._buf:
            line, self._buf = self._buf.split("\n", 1)
            out.extend(self._line(line))
        return out

    def finish(self) -> list[Item]:
        out: list[Item] = []
        if self._buf:
            out.extend(self._line(self._buf))
            self._buf = ""
        if self._obj.strip():
            out.append(Rejected(self._obj.strip()[:500], "unterminated JSON object"))
            self._obj = ""
        return out

    def _strip_think(self, line: str) -> str:
        # Reasoning models may emit <think>...</think>; never treat it as output.
        result = ""
        rest = line
        while rest:
            if self._in_think:
                end = rest.find("</think>")
                if end < 0:
                    return result
                rest = rest[end + len("</think>") :]
                self._in_think = False
            else:
                start = rest.find("<think>")
                if start < 0:
                    return result + rest
                result += rest[:start]
                rest = rest[start + len("<think>") :]
                self._in_think = True
        return result

    def _line(self, line: str) -> list[Item]:
        line = self._strip_think(line).rstrip("\r")
        if self._obj:
            self._obj += "\n" + line
            if len(self._obj) > _MAX_OBJECT_CHARS:
                bad = self._obj[:200]
                self._obj = ""
                return [Rejected(bad, "JSON object too long")]
            if _balance(self._obj) <= 0:
                text, self._obj = self._obj, ""
                return self._decode(text)
            return []
        stripped = line.strip()
        if not stripped or stripped.startswith("```"):
            return []
        stripped = _BULLET.sub("", stripped)
        if stripped.startswith(("{", "[")):
            if _balance(stripped) > 0:
                self._obj = stripped
                return []
            return self._decode(stripped)
        return [Noise(stripped[:500])]

    def _decode(self, text: str) -> list[Item]:
        text = text.strip().rstrip(",")
        try:
            obj = json.loads(text)
        except json.JSONDecodeError as exc:
            return [Rejected(text[:500], f"not valid JSON ({exc.msg})")]
        objs = obj if isinstance(obj, list) else [obj]
        out: list[Item] = []
        for item in objs:
            self.items_seen += 1
            raw = json.dumps(item, ensure_ascii=False)[:500]
            try:
                out.append(Parsed(parse_line(item), raw))
            except ValidationError as exc:
                out.append(Rejected(raw, _validation_reason(exc)))
        return out
