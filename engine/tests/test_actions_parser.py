from __future__ import annotations

import json

import pytest
from pydantic import ValidationError

from aeris_engine.agent.actions import (
    ObservationRef,
    TargetError,
    describe,
    is_transition,
    normalize_keys,
    parse_line,
    to_wire,
)
from aeris_engine.agent.parser import LineParser, Noise, Parsed, Rejected
from aeris_engine.protocol.schema import def_validator, first_error

REF = ObservationRef("s7", frozenset({"e1", "e2"}), "f3", 1000, 500)
ACTION = def_validator("Action")


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("Ctrl + Shift + S", "ctrl+shift+s"),
        ("cmd+c", "win+c"),
        ("Return", "enter"),
        ("alt+F4", "alt+f4"),
        ("shift+ctrl+tab", "ctrl+shift+tab"),
        ("ctrl++", "ctrl+plus"),
    ],
)
def test_normalize_keys(raw: str, expected: str) -> None:
    assert normalize_keys(raw) == expected


@pytest.mark.parametrize("raw", ["", "ctrl+a+b", "hyper+x", "ctrl+ñ"])
def test_normalize_keys_rejects(raw: str) -> None:
    with pytest.raises(ValueError):
        normalize_keys(raw)


def test_parse_line_variants() -> None:
    assert parse_line({"op": "CLICK", "target": "e1"}).op == "click"
    assert parse_line({"op": "drag", "from": "e1", "to": [10, 20]}).from_ == "e1"
    with pytest.raises(ValidationError):
        parse_line({"op": "click"})
    with pytest.raises(ValidationError):
        parse_line({"op": "click", "target": "e1", "at": [1, 2]})
    with pytest.raises(ValidationError):
        parse_line({"op": "open_url", "url": "file:///etc/passwd"})
    with pytest.raises(ValidationError):
        parse_line({"op": "type", "text": "x", "unexpected": True})
    with pytest.raises(ValidationError):
        parse_line({"op": "switch_window"})


def test_transitions() -> None:
    assert is_transition(parse_line({"op": "click", "target": "e1"}))
    assert not is_transition(parse_line({"op": "type", "text": "hola"}))
    assert is_transition(parse_line({"op": "type", "text": "hola\n"}))
    assert not is_transition(parse_line({"op": "key", "keys": "ctrl+a"}))
    assert is_transition(parse_line({"op": "key", "keys": "enter"}))
    assert not is_transition(parse_line({"op": "say", "text": "hola"}))
    assert is_transition(parse_line({"op": "done"}))


@pytest.mark.parametrize(
    "line",
    [
        {"op": "click", "target": "e1"},
        {"op": "right_click", "at": [500, 250]},
        {"op": "double_click", "target": "e2"},
        {"op": "move", "at": [0, 0]},
        {"op": "drag", "from": "e1", "to": [100, 100]},
        {"op": "scroll", "direction": "down", "amount": 4},
        {"op": "scroll", "direction": "up", "target": "e2"},
        {"op": "type", "text": "hola mundo", "target": "e1"},
        {"op": "set_value", "target": "e1", "text": ""},
        {"op": "key", "keys": "ctrl+s", "repeat": 2},
        {"op": "invoke", "target": "e2"},
        {"op": "open_app", "name": "notepad"},
        {"op": "open_url", "url": "https://example.com/a?b=c"},
        {"op": "switch_window", "title": "Inbox"},
        {"op": "window", "action": "maximize"},
        {"op": "wait", "ms": 300},
    ],
)
def test_to_wire_produces_schema_valid_actions(line: dict) -> None:
    wire = to_wire(parse_line(line), REF)
    assert first_error(ACTION, wire) is None, wire
    assert describe(parse_line(line))


def test_to_wire_targets() -> None:
    wire = to_wire(parse_line({"op": "click", "at": [500, 250]}), REF)
    assert wire["target"] == {"point": {"x": 0.5, "y": 0.5}, "frame": "f3"}
    assert to_wire(parse_line({"op": "double_click", "target": "e1"}), REF)["count"] == 2
    with pytest.raises(TargetError):
        to_wire(parse_line({"op": "click", "target": "e9"}), REF)
    with pytest.raises(TargetError):
        to_wire(parse_line({"op": "click", "at": [1001, 10]}), REF)
    no_frame = ObservationRef("s1", frozenset({"e1"}), None, 0, 0)
    with pytest.raises(TargetError):
        to_wire(parse_line({"op": "click", "at": [1, 1]}), no_frame)


def _feed_all(text: str, chunk: int) -> list:
    parser = LineParser()
    items = []
    for i in range(0, len(text), chunk):
        items.extend(parser.feed(text[i : i + chunk]))
    items.extend(parser.finish())
    return items


@pytest.mark.parametrize("chunk", [1, 3, 17, 1000])
def test_parser_streams_lines(chunk: int) -> None:
    text = (
        '<think>I should click\n the button {"op":"click"}</think>\n'
        "```json\n"
        '{"op":"say","text":"Voy a guardar"}\n'
        '- {"op":"invoke","target":"e2"}\n'
        '{\n  "op": "type",\n  "text": "a { b } c"\n}\n'
        '[{"op":"key","keys":"ctrl+s"},{"op":"done","summary":"ok"}]\n'
        "```\n"
        "Some prose that is ignored\n"
        '{"op":"click"}\n'
        "{not json}\n"
    )
    items = _feed_all(text, chunk)
    parsed = [i.line.op for i in items if isinstance(i, Parsed)]
    assert parsed == ["say", "invoke", "type", "key", "done"]
    rejected = [i for i in items if isinstance(i, Rejected)]
    assert len(rejected) == 2
    assert any(isinstance(i, Noise) for i in items)


def test_parser_reports_unterminated_object() -> None:
    parser = LineParser()
    parser.feed('{"op": "type",\n "text": "abc"')
    items = parser.finish()
    assert len(items) == 1 and isinstance(items[0], Rejected)


def test_parser_handles_unicode_and_escapes() -> None:
    line = json.dumps({"op": "type", "text": 'Línea "uno"\nlínea } dos'}, ensure_ascii=False)
    items = _feed_all(line + "\n", 5)
    assert isinstance(items[0], Parsed)
    assert items[0].line.text == 'Línea "uno"\nlínea } dos'
