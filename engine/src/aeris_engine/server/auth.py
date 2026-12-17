"""Mutual HMAC-SHA256 authentication for local clients and the control-token file.

Both sides prove knowledge of the role token over a fresh engine nonce:
  client proof = HMAC(token, "aeris/v1/client\\n" + role + "\\n" + nonce)
  engine proof = HMAC(token, "aeris/v1/engine\\n" + role + "\\n" + nonce)
"""

from __future__ import annotations

import hashlib
import hmac
import json
import logging
import os
import secrets
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from aeris_engine.config.paths import restrict_permissions
from aeris_engine.util.redact import register_secret

log = logging.getLogger(__name__)

ROLES = ("host", "control")


def new_token() -> str:
    token = secrets.token_hex(32)
    register_secret(token)
    return token


def new_nonce() -> str:
    return secrets.token_hex(32)


def _proof(side: str, token: str, role: str, nonce: str) -> str:
    message = f"aeris/v1/{side}\n{role}\n{nonce}".encode()
    return hmac.new(token.encode("utf-8"), message, hashlib.sha256).hexdigest()


def client_proof(token: str, role: str, nonce: str) -> str:
    return _proof("client", token, role, nonce)


def engine_proof(token: str, role: str, nonce: str) -> str:
    return _proof("engine", token, role, nonce)


def proofs_match(expected: str, given: str) -> bool:
    return hmac.compare_digest(expected.encode("ascii", "replace"), given.encode("ascii", "replace"))


@dataclass(frozen=True)
class Tokens:
    host: str | None
    control: str | None

    def for_role(self, role: str) -> str | None:
        if role == "host":
            return self.host
        if role == "control":
            return self.control
        return None


class AuthThrottle:
    """Slows down repeated failed handshakes (loopback only, but still never free to brute force)."""

    def __init__(self, window_s: float = 60.0, free_failures: int = 5) -> None:
        self.window_s = window_s
        self.free_failures = free_failures
        self._failures: list[float] = []

    def delay(self) -> float:
        now = time.monotonic()
        self._failures = [t for t in self._failures if now - t < self.window_s]
        extra = len(self._failures) - self.free_failures
        return 0.0 if extra < 0 else min(5.0, 0.25 * (2 ** min(extra, 5)))

    def failed(self) -> None:
        self._failures.append(time.monotonic())


def write_control_file(path: Path, port: int, token: str) -> None:
    """Atomically write the control endpoint for local MCP/CLI clients of the same user."""
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(".tmp")
    data = {"port": port, "token": token, "pid": os.getpid(), "path": "/aeris/v1"}
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as fh:
        json.dump(data, fh)
    restrict_permissions(tmp)
    tmp.replace(path)


def read_control_file(path: Path) -> dict[str, Any]:
    with path.open("r", encoding="utf-8") as fh:
        data: dict[str, Any] = json.load(fh)
    if not isinstance(data.get("port"), int) or not isinstance(data.get("token"), str):
        raise ValueError("control file is malformed")
    register_secret(data["token"])
    return data


def remove_control_file(path: Path) -> None:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        if data.get("pid") == os.getpid():
            path.unlink()
    except (OSError, ValueError):
        pass
