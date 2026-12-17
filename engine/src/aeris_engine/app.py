"""Aeris Engine composition root: wires settings, secrets, providers, safety, tasks, voice and sessions."""

from __future__ import annotations

import logging
import sys
from typing import Any

from aeris_engine.agent.decision import DecisionEngine
from aeris_engine.agent.deps import AgentDeps
from aeris_engine.agent.manager import TaskManager
from aeris_engine.agent.vision import VisionEngine
from aeris_engine.config.secrets import SecretStore
from aeris_engine.config.settings import SettingsStore
from aeris_engine.memory.store import MemoryStore
from aeris_engine.protocol import media
from aeris_engine.protocol.rpc import RpcError, RpcPeer
from aeris_engine.providers import http as provider_http
from aeris_engine.providers.pool import ProviderPool
from aeris_engine.safety.policy import RateLimiter, SafetyEngine
from aeris_engine.server.handlers import ControlView, Handlers
from aeris_engine.session.frames import FrameError
from aeris_engine.session.host_link import HostLink, HostUnavailable
from aeris_engine.telemetry.metrics import Telemetry
from aeris_engine.util.ids import Counter
from aeris_engine.voice.manager import VoiceManager

log = logging.getLogger(__name__)


def current_platform() -> str:
    if sys.platform == "win32":
        return "windows"
    if sys.platform == "darwin":
        return "macos"
    return "linux"


class EngineApp:
    def __init__(
        self,
        *,
        settings: SettingsStore,
        secrets: SecretStore,
        memory: MemoryStore,
        telemetry: Telemetry | None = None,
        provider_overrides: dict[str, Any] | None = None,
        strict: bool = False,
    ) -> None:
        self.settings = settings
        self.secrets = secrets
        self.memory = memory
        self.telemetry = telemetry or Telemetry()
        self.strict = strict
        self.strict_outbound = True
        self.platform = current_platform()
        self.safety = SafetyEngine()
        self.providers = ProviderPool(settings, secrets, provider_overrides)
        self.limiter = RateLimiter(settings.current.safety.rate_limit_per_sec)
        self.action_ids = Counter("a")
        self.host: HostLink | None = None
        self._views: dict[int, ControlView] = {}
        self.tasks = TaskManager(memory, self.deps)
        self.voice = VoiceManager(self)
        self.handlers = Handlers(self)
        self.memory.enabled = settings.current.privacy.store_history

    # ------------------------------------------------------------------ wiring
    def engine_capabilities(self) -> list[str]:
        return ["tasks", "guide", "preview", "background", "control", "instant", "describe", "voice", "history"]

    def deps(self) -> AgentDeps:
        host = self.host
        if host is None or not host.connected:
            raise HostUnavailable()
        return AgentDeps(
            host=host,
            settings=self.settings.current,
            safety=self.safety,
            limiter=self.limiter,
            telemetry=self.telemetry,
            memory=self.memory,
            providers=self.providers,
            decision=DecisionEngine(self.providers.try_get("decision")),
            vision=VisionEngine(self.providers.try_get("vision")),
            emit=self.emit,
            action_ids=self.action_ids,
            platform=self.platform,
            speak=self.voice.speak,
        )

    async def emit(self, method: str, params: dict[str, Any]) -> None:
        host = self.host
        if host is None or not host.connected:
            return
        try:
            await host.notify(method, params)
        except RpcError as exc:
            if self.strict:
                raise
            log.error("dropped invalid %s notification: %s", method, exc.message)

    def control_view(self, peer: RpcPeer) -> ControlView:
        view = self._views.get(id(peer))
        if view is None:
            view = ControlView()
            self._views[id(peer)] = view
        return view

    def on_settings_changed(self) -> None:
        current = self.settings.current
        self.providers.invalidate()
        self.limiter = RateLimiter(current.safety.rate_limit_per_sec)
        self.memory.enabled = current.privacy.store_history

    # ------------------------------------------------------------------ sessions
    async def attach(self, peer: RpcPeer, role: str, hello: dict[str, Any], session_id: str) -> None:
        async def on_request(method: str, params: dict[str, Any]) -> Any:
            return await self.handlers.dispatch(peer, method, params)

        peer.on_request = on_request
        if role != "host":
            self._views[id(peer)] = ControlView()
            log.info("control client connected (%s)", str(hello["client"]["name"])[:64])
            return
        link = HostLink(peer, session_id, list(hello["capabilities"]), list(hello.get("displays", [])))
        peer.on_binary = self._binary_handler(link)

        async def on_notification(method: str, params: dict[str, Any]) -> None:
            await self._host_notification(link, method, params)

        peer.on_notification = on_notification
        previous = self.host
        self.host = link
        self.platform = hello["client"]["platform"]
        log.info(
            "desktop host connected: %s %s (%s)", hello["client"]["name"], hello["client"]["version"], self.platform
        )
        if previous is not None and previous.peer is not peer:
            log.warning("a new desktop host replaced the previous connection")
            await previous.peer.close()

    async def detach(self, peer: RpcPeer) -> None:
        self._views.pop(id(peer), None)
        host = self.host
        if host is not None and host.peer is peer:
            self.host = None
            log.info("desktop host disconnected")
            await self.tasks.cancel(None, "Aeris Desktop disconnected")
            await self.voice.stop_all()

    def _binary_handler(self, link: HostLink) -> Any:
        def handle(frame: media.MediaFrame) -> None:
            if frame.kind == media.MediaKind.SCREEN_FRAME:
                try:
                    link.frames.add(frame.header, frame.payload)
                except FrameError as exc:
                    log.warning("dropping screen frame: %s", exc)
            elif frame.kind == media.MediaKind.AUDIO_IN:
                self.voice.on_audio(frame.header, frame.payload)

        return handle

    async def _host_notification(self, link: HostLink, method: str, params: dict[str, Any]) -> None:
        if method == "host.state":
            link.state.update(params)
        elif method == "user.interrupt":
            log.info("user interrupt: %s", params["kind"])
            await self.tasks.on_interrupt(params["kind"])  # first: stop or pause the task right away
            if params["kind"] in ("escape", "stop_hotkey", "takeover"):
                await self.voice.stop_speaking()

    # ------------------------------------------------------------------ lifecycle
    async def startup(self) -> None:
        days = self.settings.current.privacy.history_days
        if days:
            removed = await self.memory.prune(days)
            if removed:
                log.info("history retention removed %d old tasks", removed)

    async def shutdown(self) -> None:
        await self.tasks.shutdown()
        await self.voice.stop_all()
        await provider_http.close_all()
        self.memory.close()
