"""Identifier and clock helpers."""

from __future__ import annotations

import itertools
import secrets
import threading
import time


def now_ms() -> float:
    """Wall-clock Unix epoch milliseconds (shared clock with the native host)."""
    return time.time() * 1000.0


def mono_ms() -> float:
    """Monotonic milliseconds, for measuring durations."""
    return time.perf_counter() * 1000.0


class Counter:
    """Thread-safe prefixed sequence: ``Counter('a').next() -> 'a1'``."""

    def __init__(self, prefix: str, start: int = 1) -> None:
        self._prefix = prefix
        self._it = itertools.count(start)
        self._lock = threading.Lock()

    def next(self) -> str:
        with self._lock:
            return f"{self._prefix}{next(self._it)}"


def new_id(prefix: str) -> str:
    return f"{prefix}_{secrets.token_hex(6)}"
