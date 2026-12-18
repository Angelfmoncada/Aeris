"""JSON-RPC method handlers. Schema validation (params, roles, direction) already happened in RpcPeer."""

from __future__ import annotations

import base64
import logging
from collections.abc import Awaitable, Callable
from dataclasses import dataclass, field
from typing import TYPE_CHECKING, Any

from pydantic import ValidationError

from aeris_engine.agent.observation import Observation, observe, render_elements
from aeris_engine.protocol.rpc import FORBIDDEN, INVALID_PARAMS, INVALID_REQUEST, UNAVAILABLE, RpcError, RpcPeer
from aeris_engine.protocol.schema import methods
from aeris_engine.providers.base import ProviderError
from aeris_engine.providers.registry import VENDORS, create_provider
from aeris_engine.safety.injection import scan
from aeris_engine.session.frames import Frame
from aeris_engine.session.host_link import HostUnavailable
from aeris_engine.util.text import clean_untrusted

if TYPE_CHECKING:
    from aeris_engine.app import EngineApp

log = logging.getLogger(__name__)

Handler = Callable[[RpcPeer, dict[str, Any]], Awaitable[Any]]


@dataclass
class ControlView:
    """What a control client (MCP/CLI) last saw: element ids and pixels refer to these."""

    frame: Frame | None = None
    snapshot: dict[str, Any] | None = None
    extra: dict[str, Any] = field(default_factory=dict)

    def observation(self, fallback_window: dict[str, Any] | None) -> Observation:
        obs = Observation(frame=self.frame, snapshot=self.snapshot)
        if self.snapshot:
            obs.window = self.snapshot.get("window")
            obs.elements = {e["id"]: e for e in self.snapshot.get("elements", [])}
        if obs.window is None:
            obs.window = fallback_window
        texts = [("window title", str((obs.window or {}).get("title", "")))]
        texts += [(f"element {e['id']}", f"{e.get('name', '')} {e.get('value', '')}") for e in obs.elements.values()]
        obs.injection = scan(texts)
        return obs


class Handlers:
    def __init__(self, app: EngineApp) -> None:
        self.app = app
        self.table: dict[str, Handler] = {
            "session.hello": self.hello_again,
            "session.status": self.session_status,
            "task.start": self.task_start,
            "task.cancel": self.task_cancel,
            "task.pause": self.task_pause,
            "task.resume": self.task_resume,
            "task.get": self.task_get,
            "task.list": self.task_list,
            "plan.approve": self.plan_approve,
            "screen.describe": self.screen_describe,
            "screen.capture": self.screen_capture,
            "screen.elements": self.screen_elements,
            "action.execute": self.action_execute,
            "voice.start": self.voice_start,
            "voice.stop": self.voice_stop,
            "settings.get": self.settings_get,
            "settings.update": self.settings_update,
            "secrets.set": self.secrets_set,
            "secrets.delete": self.secrets_delete,
            "secrets.status": self.secrets_status,
            "models.list": self.models_list,
            "history.list": self.history_list,
            "history.clear": self.history_clear,
            "telemetry.summary": self.telemetry_summary,
        }

    async def dispatch(self, peer: RpcPeer, method: str, params: dict[str, Any]) -> Any:
        handler = self.table.get(method)
        if handler is None:
            raise RpcError(INVALID_REQUEST, f"{method} is not handled by the engine")
        spec = methods().get(method)
        if spec is not None and spec.roles and peer.role not in spec.roles:
            # Also checked by the RPC layer; repeated here so no path reaches a handler without it.
            raise RpcError(FORBIDDEN, f"{method} is not allowed for role {peer.role}")
        return await handler(peer, params)

    def _host(self) -> Any:
        host = self.app.host
        if host is None or not host.connected:
            raise HostUnavailable()
        return host

    # ------------------------------------------------------------------ session
    async def hello_again(self, peer: RpcPeer, params: dict[str, Any]) -> Any:
        raise RpcError(INVALID_REQUEST, "session already established")

    async def session_status(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        host = self.app.host
        connected = host is not None and host.connected
        out: dict[str, Any] = {
            "host_connected": connected,
            "default_mode": self.app.settings.current.agent.default_mode,
        }
        active = self.app.tasks.active
        external = peer.role == "control"
        if active is not None and (not external or active.origin_role == "control"):
            out["active_task"] = active.summary()
        if connected and host is not None:
            if not external or self.app.settings.current.privacy.mcp_allow_capture:
                out["foreground"] = host.state.get("foreground")
            out["control_authorized"] = bool(host.state.get("control_authorized", False))
        return out

    # ------------------------------------------------------------------ tasks
    async def task_start(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        if peer.role == "control":
            # A task observes the screen and, outside guide and preview, acts on it: an external
            # client needs the same opt-ins as screen.capture and action.execute.
            self._require_capture_allowed(peer)
            if params["mode"] in ("background", "control"):
                self._require_actions_allowed(peer)
        task = await self.app.tasks.start(
            params["text"],
            params["mode"],
            source=params.get("source", "text"),
            language=params.get("language"),
            target_window=params.get("target_window"),
            origin_role=peer.role or "control",
        )
        return {"task_id": task.task_id}

    async def task_cancel(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        ok = await self.app.tasks.cancel(params.get("task_id"), params["reason"], viewer=self._viewer(peer))
        return {"ok": ok}

    async def task_pause(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        return {"ok": await self.app.tasks.pause(params["task_id"], viewer=self._viewer(peer))}

    async def task_resume(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        return {"ok": await self.app.tasks.resume(params["task_id"], viewer=self._viewer(peer))}

    async def task_get(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        return await self.app.tasks.get(params["task_id"], viewer=self._viewer(peer))

    async def task_list(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        items = await self.app.tasks.list(params.get("limit", 50), params.get("before_ms"), viewer=self._viewer(peer))
        return {"items": items}

    @staticmethod
    def _viewer(peer: RpcPeer) -> str:
        return "host" if peer.role == "host" else "control"

    async def plan_approve(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        if peer.role == "control":  # host-only today; the same opt-ins apply if that ever changes
            self._require_capture_allowed(peer)
            if params["mode"] in ("background", "control"):
                self._require_actions_allowed(peer)
        task = await self.app.tasks.approve_plan(params["task_id"], params["mode"], viewer=self._viewer(peer))
        return {"task_id": task.task_id}

    # ------------------------------------------------------------------ screen
    def _require_capture_allowed(self, peer: RpcPeer) -> None:
        if peer.role == "control" and not self.app.settings.current.privacy.mcp_allow_capture:
            raise RpcError(FORBIDDEN, "screen access for external clients is disabled in Aeris settings")

    def _require_actions_allowed(self, peer: RpcPeer) -> None:
        if peer.role == "control" and not self.app.settings.current.privacy.mcp_allow_actions:
            raise RpcError(FORBIDDEN, "actions from external clients are disabled in Aeris settings")

    async def screen_describe(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        self._require_capture_allowed(peer)
        host = self._host()
        deps = self.app.deps()
        s = deps.settings
        want_frame = deps.vision.available and s.agent.screenshots_to_model and host.has("capture")
        obs = await observe(
            host,
            max_edge=s.agent.max_image_edge,
            quality=s.agent.image_quality,
            max_nodes=s.agent.elements_max,
            want_frame=want_frame,
        )
        if deps.vision.provider is None:
            raise RpcError(UNAVAILABLE, "no vision or planner model is configured")
        elements, _ = render_elements(obs, s.agent.elements_max)
        question = params.get("question", "")
        try:
            text = await deps.vision.describe(obs.frame, question, elements, s.agent.language)
        except ProviderError as exc:
            raise RpcError(UNAVAILABLE, exc.clean_message) from exc
        out: dict[str, Any] = {"text": text[:8000]}
        if obs.frame is not None:
            out["frame_id"] = obs.frame.frame_id
        return out

    async def screen_capture(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        self._require_capture_allowed(peer)
        host = self._host()
        if not host.has("capture"):
            raise RpcError(UNAVAILABLE, "screen capture is not available")
        frame = await host.observe_frame(max_edge=params.get("max_edge", 1280), quality=80)
        self.app.control_view(peer).frame = frame
        return {
            "frame_id": frame.frame_id,
            "media_type": frame.media_type,
            "data_base64": base64.b64encode(frame.data).decode("ascii"),
            "width": frame.width,
            "height": frame.height,
        }

    async def screen_elements(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        self._require_capture_allowed(peer)
        host = self._host()
        if not host.has("elements"):
            raise RpcError(UNAVAILABLE, "UI elements are not available")
        snapshot: dict[str, Any] = await host.observe_elements(
            window_id=params.get("window_id"), max_nodes=params.get("max_nodes", 300)
        )
        self.app.control_view(peer).snapshot = snapshot
        return snapshot

    async def action_execute(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        if not self.app.settings.current.privacy.mcp_allow_actions:  # control-only method
            raise RpcError(FORBIDDEN, "actions from external clients are disabled in Aeris settings")
        host = self._host()
        view = self.app.control_view(peer)
        obs = view.observation(host.state.get("foreground"))
        return await self.app.tasks.execute_action(params["action"], params["mode"], params.get("reason", ""), obs)

    # ------------------------------------------------------------------ voice
    async def voice_start(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        self._host()
        started = await self.app.voice.start(params["mode"], params.get("language"), params.get("sample_rate", 16000))
        return {"stream_id": started.stream_id, "stt": started.stt}

    async def voice_stop(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        ok = await self.app.voice.stop(params["stream_id"], cancel=bool(params.get("cancel", False)))
        return {"ok": ok}

    # ------------------------------------------------------------------ settings & secrets
    async def settings_get(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        return self.app.settings.current.model_dump()

    async def settings_update(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        try:
            new = self.app.settings.update(params["patch"])
        except ValidationError as exc:
            first = exc.errors()[0]
            where = ".".join(str(p) for p in first.get("loc", ()))
            raise RpcError(INVALID_PARAMS, f"{where}: {first.get('msg', 'invalid value')}") from exc
        self.app.on_settings_changed()
        return new.model_dump()

    def _secret_status(self, name: str) -> dict[str, Any]:
        source = self.app.secrets.source(name)
        return {"name": name, "configured": source != "none", "source": source}

    async def secrets_set(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        try:
            self.app.secrets.set(params["name"], params["value"])
        except (ValueError, RuntimeError) as exc:
            raise RpcError(UNAVAILABLE, f"could not store the key: {exc}") from exc
        self.app.providers.invalidate()
        return self._secret_status(params["name"])

    async def secrets_delete(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        self.app.secrets.delete(params["name"])
        self.app.providers.invalidate()
        return self._secret_status(params["name"])

    async def secrets_status(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        from aeris_engine.config.secrets import SECRET_NAMES

        return {"items": [self._secret_status(name) for name in SECRET_NAMES]}

    async def models_list(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        vendor = params["provider"].lower()
        if vendor not in VENDORS:
            raise RpcError(INVALID_PARAMS, f"unknown provider {vendor}")
        try:
            provider = create_provider(f"{vendor}:list", self.app.settings.current, self.app.secrets)
            models = await provider.list_models()
        except ProviderError as exc:
            raise RpcError(UNAVAILABLE, exc.clean_message) from exc
        items: list[dict[str, Any]] = []
        for model in models[:2000]:
            item: dict[str, Any] = {"id": clean_untrusted(model.id, 256)}
            if model.vision is not None:
                item["vision"] = model.vision
            items.append(item)
        return {"models": items}

    # ------------------------------------------------------------------ history & telemetry
    async def history_list(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        return {"items": await self.app.tasks.list(params.get("limit", 50), params.get("before_ms"))}

    async def history_clear(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        stored = await self.app.memory.clear()
        return {"count": max(stored, self.app.tasks.forget_history())}

    async def telemetry_summary(self, peer: RpcPeer, params: dict[str, Any]) -> dict[str, Any]:
        return self.app.telemetry.summary()
