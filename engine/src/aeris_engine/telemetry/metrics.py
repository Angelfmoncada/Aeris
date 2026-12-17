"""Telemetry: in-process latency reservoirs with p50/p95 and process resource usage.

Nothing here leaves the machine; values are durations in milliseconds, never content.
"""

from __future__ import annotations

import math
import threading
from collections import deque
from collections.abc import Iterator
from contextlib import contextmanager
from typing import Any

import psutil

from aeris_engine.util.ids import mono_ms


def percentile(sorted_values: list[float], p: float) -> float:
    """Nearest-rank percentile of an already sorted list (0 for an empty list)."""
    if not sorted_values:
        return 0.0
    rank = max(0, math.ceil(p / 100.0 * len(sorted_values)) - 1)
    return sorted_values[min(rank, len(sorted_values) - 1)]


class Telemetry:
    def __init__(self, window: int = 1000) -> None:
        self._window = window
        self._data: dict[str, deque[float]] = {}
        self._lock = threading.Lock()
        self._process = psutil.Process()
        self._process.cpu_percent(None)  # prime the CPU counter

    def observe(self, name: str, value_ms: float) -> None:
        if not math.isfinite(value_ms) or value_ms < 0:
            return
        with self._lock:
            series = self._data.get(name)
            if series is None:
                series = deque(maxlen=self._window)
                self._data[name] = series
            series.append(float(value_ms))

    @contextmanager
    def timer(self, name: str) -> Iterator[None]:
        start = mono_ms()
        try:
            yield
        finally:
            self.observe(name, mono_ms() - start)

    def values(self, name: str) -> list[float]:
        with self._lock:
            return list(self._data.get(name, ()))

    def summary(self) -> dict[str, Any]:
        with self._lock:
            snapshot = {name: sorted(series) for name, series in self._data.items() if series}
        metrics = [
            {
                "name": name[:64],
                "count": len(values),
                "p50_ms": round(percentile(values, 50), 2),
                "p95_ms": round(percentile(values, 95), 2),
            }
            for name, values in sorted(snapshot.items())[:64]
        ]
        out: dict[str, Any] = {"metrics": metrics}
        try:
            out["process"] = {
                "cpu_percent": round(self._process.cpu_percent(None), 1),
                "rss_mb": round(self._process.memory_info().rss / 1_048_576, 1),
            }
        except psutil.Error:
            pass
        return out
