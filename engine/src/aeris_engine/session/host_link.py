"""Typed client for the native host: perception, actions, confirmations and UI notifications."""

from __future__ import annotations

import logging
from typing import Any

from aeris_engine.protocol import media
from aeris_engine.protocol.rpc import UNAVAILABLE, RpcError, RpcPeer
from aeris_engine.session.frames import Frame, FrameStore

log = logging.getLogger(__name__)


def scrub_snapshot(snapshot: dict[str, Any]) -> dict[str, Any]:
    """Drop the contents of password fields, whatever the host sent.

    The native host never reads them, but this is the single point where element trees enter the
    engine, so a value here can never reach a model, a log, the history or an external client.
    """
    elements = snapshot.get("elements")
    if not isinstance(elements, list) or not any(isinstance(e, dict) and e.get("password") for e in elements):
        return snapshot
    clean = [
        {k: v for k, v in e.items() if k != "value"} if isinstance(e, dict) and e.get("password") else e
        for e in elements
    ]
    return {**snapshot, "elements": clean}


class HostUnavailable(RpcError):
    def __init__(self) -> None:
        super().__init__(UNAVAILABLE, "Aeris Desktop is not connected")


class HostLink:
    def __init__(self, peer: RpcPeer, session_id: str, capabilities: list[str], displays: list[dict[str, Any]]) -> None:
        self.peer = peer
        self.session_id = session_id
        self.capabilities = set(capabilities)
        self.displays = displays
        self.frames = FrameStore()
        self.state: dict[str, Any] = {}

    @property
    def connected(self) -> bool:
        return not self.peer.closed.is_set()

    def has(self, capability: str) -> bool:
        return capability in self.capabilities

    # ---------------------------------------------------------------- perception
    async def observe_frame(
        self,
        *,
        max_edge: int = 1280,
        quality: int = 80,
        fmt: str = "jpeg",
        window_id: str | None = None,
        display_id: str | None = None,
        timeout: float = 8.0,
    ) -> Frame:
        params: dict[str, Any] = {"max_edge": max_edge, "quality": quality, "format": fmt}
        if window_id:
            params["window_id"] = window_id
        if display_id:
            params["display_id"] = display_id
        ref = await self.peer.request("observe.frame", params, timeout=timeout)
        return await self.frames.wait_for(ref["frame_id"], timeout=timeout)

    async def observe_elements(
        self, *, window_id: str | None = None, max_nodes: int = 300, timeout: float = 8.0
    ) -> dict[str, Any]:
        params: dict[str, Any] = {"max_nodes": max_nodes}
        if window_id:
            params["window_id"] = window_id
        result: dict[str, Any] = await self.peer.request("observe.elements", params, timeout=timeout)
        return scrub_snapshot(result)

    async def settle(self, since_ms: float, timeout_ms: int = 2000, quiet_ms: int = 300) -> dict[str, Any]:
        result: dict[str, Any] = await self.peer.request(
            "observe.settle",
            {"since_ms": since_ms, "timeout_ms": timeout_ms, "quiet_ms": quiet_ms},
            timeout=timeout_ms / 1000 + 5,
        )
        return result

    async def apps(self) -> list[dict[str, Any]]:
        result = await self.peer.request("apps.list", {}, timeout=5)
        windows: list[dict[str, Any]] = result.get("windows", [])
        return windows

    # ------------------------------------------------------------------- actions
    async def act(self, request: dict[str, Any], timeout: float = 30.0) -> dict[str, Any]:
        result: dict[str, Any] = await self.peer.request("act.execute", request, timeout=timeout)
        return result

    async def confirm(self, params: dict[str, Any]) -> dict[str, Any]:
        if not self.has("confirm"):
            return {"approved": False, "by": "no_ui"}
        result: dict[str, Any] = await self.peer.request("ui.confirm", params, timeout=params["timeout_s"] + 5)
        return result

    async def request_control(self, task_id: str, reason: str, apps: list[str] | None = None) -> bool:
        if not self.has("confirm"):
            return False
        params: dict[str, Any] = {"task_id": task_id, "reason": reason[:500]}
        if apps:
            params["apps"] = apps[:16]
        result = await self.peer.request("ui.request_control", params, timeout=125)
        return bool(result.get("granted"))

    async def speak_native(self, text: str, language: str | None = None) -> None:
        params: dict[str, Any] = {"text": text[:4000]}
        if language:
            params["language"] = language
        await self.peer.request("speech.native", params, timeout=10)

    # ------------------------------------------------------------- notifications
    async def notify(self, method: str, params: dict[str, Any]) -> None:
        await self.peer.notify(method, params)

    async def send_audio(self, stream_id: str, seq: int, pcm: bytes, sample_rate: int, last: bool) -> None:
        header = {
            "stream_id": stream_id,
            "seq": seq,
            "sample_rate": sample_rate,
            "channels": 1,
            "encoding": "pcm_s16le",
            "last": last,
        }
        await self.peer.send_binary(media.encode(media.MediaKind.AUDIO_OUT, header, pcm))
