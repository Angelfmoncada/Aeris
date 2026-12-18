"""Loads the Aeris protocol JSON Schema and builds per-method validators."""

from __future__ import annotations

import json
import sys
from dataclasses import dataclass
from functools import cache
from pathlib import Path
from typing import Any

from jsonschema import Draft202012Validator
from jsonschema.exceptions import ValidationError

SCHEMA_NAME = "aeris-protocol.v1.schema.json"
PROTOCOL_VERSION = 1


def _candidates() -> list[Path]:
    here = Path(__file__).resolve()
    out = [here.parent / SCHEMA_NAME]  # wheel / frozen build
    bundle = getattr(sys, "_MEIPASS", None)
    if bundle:
        out.append(Path(bundle) / "aeris_engine" / "protocol" / SCHEMA_NAME)
    # Development checkout: <repo>/engine/src/aeris_engine/protocol -> <repo>/protocol. Slicing
    # (not indexing) keeps a shallow install path from raising IndexError.
    out.extend(parent / "protocol" / SCHEMA_NAME for parent in here.parents[3:5])
    return out


@cache
def load_schema() -> dict[str, Any]:
    for path in _candidates():
        if path.is_file():
            with path.open("r", encoding="utf-8") as fh:
                data: dict[str, Any] = json.load(fh)
            return data
    raise FileNotFoundError(f"protocol schema {SCHEMA_NAME} not found in {_candidates()}")


@dataclass(frozen=True)
class MethodSpec:
    name: str
    direction: str  # "client" or "engine": who sends the call
    kind: str  # "request" or "notification"
    roles: tuple[str, ...]
    params: Draft202012Validator
    result: Draft202012Validator | None


def _validator_for(ref: str) -> Draft202012Validator:
    schema = load_schema()
    sub = {"$schema": schema["$schema"], "$defs": schema["$defs"], "$ref": ref}
    return Draft202012Validator(sub)


@cache
def methods() -> dict[str, MethodSpec]:
    schema = load_schema()
    out: dict[str, MethodSpec] = {}
    for name, spec in schema["x-methods"].items():
        out[name] = MethodSpec(
            name=name,
            direction=spec["from"],
            kind=spec["kind"],
            roles=tuple(spec.get("roles", ())),
            params=_validator_for(spec["params"]),
            result=_validator_for(spec["result"]) if "result" in spec else None,
        )
    return out


@cache
def def_validator(name: str) -> Draft202012Validator:
    return _validator_for(f"#/$defs/{name}")


def first_error(validator: Draft202012Validator, instance: Any) -> str | None:
    """Return a short description of the first validation error, or None if valid."""
    error: ValidationError | None = next(iter(validator.iter_errors(instance)), None)
    if error is None:
        return None
    where = "/".join(str(p) for p in error.absolute_path) or "(root)"
    return f"{where}: {error.message[:300]}"


def first_error_location(validator: Draft202012Validator, instance: Any) -> str | None:
    """Where the first validation error is and which rule failed, without the offending value.

    Safe for logs: jsonschema messages quote the instance, which may be screen content.
    """
    error: ValidationError | None = next(iter(validator.iter_errors(instance)), None)
    if error is None:
        return None
    where = "/".join(str(p)[:40] for p in error.absolute_path) or "(root)"
    return f"{where} ({error.validator})"
