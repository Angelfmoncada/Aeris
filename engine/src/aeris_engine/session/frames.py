"""Recent screen frames received from the host (binary media) indexed by frame id."""

from __future__ import annotations

import asyncio
from collections import OrderedDict
from dataclasses import dataclass
from typing import Any

from aeris_engine.protocol.schema import def_validator, first_error
from aeris_engine.util.ids import now_ms


@dataclass(frozen=True)
class Frame:
    frame_id: str
    header: dict[str, Any]
    data: bytes
    received_ms: float

    @property
    def width(self) -> int:
        return int(self.header["width"])

    @property
    def height(self) -> int:
        return int(self.header["height"])

    @property
    def media_type(self) -> str:
        return "image/png" if self.header.get("format") == "png" else "image/jpeg"

    @property
    def captured_ms(self) -> float:
        return float(self.header["captured_ms"])

    @property
    def region(self) -> dict[str, float]:
        region: dict[str, float] = self.header["region"]
        return region

    def to_physical(self, nx: float, ny: float) -> tuple[float, float]:
        """Normalized frame coordinates -> physical virtual-desktop pixels."""
        r = self.region
        return r["x"] + nx * r["w"], r["y"] + ny * r["h"]

    def physical_to_frame(self, x: float, y: float) -> tuple[float, float]:
        r = self.region
        return (x - r["x"]) / r["w"] * self.width, (y - r["y"]) / r["h"] * self.height


class FrameError(ValueError):
    pass


class FrameStore:
    def __init__(self, keep: int = 16) -> None:
        self._keep = keep
        self._frames: OrderedDict[str, Frame] = OrderedDict()
        self._waiters: dict[str, list[asyncio.Future[Frame]]] = {}
        self._validator = def_validator("FrameHeader")
        self.received = 0

    def add(self, header: dict[str, Any], data: bytes) -> Frame:
        """Store a frame. Must run on the event loop thread (called from the RPC reader)."""
        problem = first_error(self._validator, header)
        if problem:
            raise FrameError(f"invalid frame header: {problem}")
        if not data:
            raise FrameError("empty frame payload")
        frame = Frame(str(header["frame_id"]), header, data, now_ms())
        self._frames[frame.frame_id] = frame
        self._frames.move_to_end(frame.frame_id)
        while len(self._frames) > self._keep:
            self._frames.popitem(last=False)
        self.received += 1
        for fut in self._waiters.pop(frame.frame_id, []):
            if not fut.done():
                fut.set_result(frame)
        return frame

    def get(self, frame_id: str) -> Frame | None:
        return self._frames.get(frame_id)

    def latest(self) -> Frame | None:
        if not self._frames:
            return None
        return next(reversed(self._frames.values()))

    async def wait_for(self, frame_id: str, timeout: float = 5.0) -> Frame:
        frame = self._frames.get(frame_id)
        if frame is not None:
            return frame
        fut: asyncio.Future[Frame] = asyncio.get_running_loop().create_future()
        self._waiters.setdefault(frame_id, []).append(fut)
        try:
            async with asyncio.timeout(timeout):
                return await fut
        finally:
            waiters = self._waiters.get(frame_id)
            if waiters and fut in waiters:
                waiters.remove(fut)
                if not waiters:
                    self._waiters.pop(frame_id, None)

    def clear(self) -> None:
        self._frames.clear()
