import { BridgeFailure, toBridgeFailure } from "./errors";
import {
  parseAppInfo,
  parseConfirmRequest,
  parseControlRequest,
  parseDesktopConfig,
  parseHostStatus,
  parseHotkeyFailures,
  parseNotification,
  parseOverlayCommand,
  parseResolution,
  parseWarning,
  isRecord,
} from "./guards";
import { isAllowedMethod, type EngineMethod, type EngineParams, type EngineResult } from "./methods";
import {
  EVENTS,
  type AppInfo,
  type ConfirmRequest,
  type ControlRequest,
  type DesktopConfig,
  type DesktopConfigPatch,
  type HostStatus,
  type Notification,
  type OverlayCommand,
  type Resolution,
  type SetDesktopConfigResult,
  type Warning,
  type WindowLabel,
} from "./types";

export type Unlisten = () => void;

/** Minimal surface of Tauri used by the bridge; tests provide their own implementation. */
export interface Transport {
  invoke(command: string, args: Record<string, unknown>): Promise<unknown>;
  listen(event: string, handler: (payload: unknown) => void): Promise<Unlisten>;
}

export interface Bridge {
  engineCall<M extends EngineMethod>(method: M, params: EngineParams<M>): Promise<EngineResult<M>>;
  confirmReply(confirmId: string, approved: boolean): Promise<void>;
  controlReply(requestId: string, granted: boolean): Promise<void>;
  emergencyStop(): Promise<void>;
  /** Restarts the engine sidecar (offered when `HostStatus.engine.state` is `failed`). */
  restartEngine(): Promise<void>;
  hostStatus(): Promise<HostStatus>;
  setConsent(screen: boolean, microphone: boolean): Promise<HostStatus>;
  getDesktopConfig(): Promise<DesktopConfig>;
  setDesktopConfig(patch: DesktopConfigPatch): Promise<SetDesktopConfigResult>;
  appInfo(): Promise<AppInfo>;
  showWindow(label: WindowLabel): Promise<void>;
  hideWindow(label: WindowLabel): Promise<void>;
  quitApp(): Promise<void>;
  onNotify(handler: (notification: Notification) => void): Promise<Unlisten>;
  onOverlay(handler: (command: OverlayCommand) => void): Promise<Unlisten>;
  onConfirm(handler: (request: ConfirmRequest) => void): Promise<Unlisten>;
  onControl(handler: (request: ControlRequest) => void): Promise<Unlisten>;
  onResolved(handler: (resolution: Resolution) => void): Promise<Unlisten>;
  onHostStatus(handler: (status: HostStatus) => void): Promise<Unlisten>;
  onWarning(handler: (warning: Warning) => void): Promise<Unlisten>;
}

function invalid(what: string): BridgeFailure {
  return new BridgeFailure({ code: "internal", message: `The shell returned an invalid ${what}.` });
}

export function createBridge(transport: Transport): Bridge {
  async function call(command: string, args: Record<string, unknown> = {}): Promise<unknown> {
    try {
      return await transport.invoke(command, args);
    } catch (error: unknown) {
      throw toBridgeFailure(error);
    }
  }

  async function callVoid(command: string, args: Record<string, unknown> = {}): Promise<void> {
    await call(command, args);
  }

  function subscribe<T>(
    event: string,
    parse: (payload: unknown) => T | null,
    handler: (value: T) => void,
  ): Promise<Unlisten> {
    return transport.listen(event, (payload) => {
      const parsed = parse(payload);
      if (parsed !== null) handler(parsed);
    });
  }

  async function hostStatusFrom(value: unknown): Promise<HostStatus> {
    const status = parseHostStatus(value);
    if (!status) throw invalid("host status");
    return status;
  }

  return {
    async engineCall<M extends EngineMethod>(method: M, params: EngineParams<M>): Promise<EngineResult<M>> {
      // Defense in depth: the shell enforces the same allowlist.
      if (!isAllowedMethod(method)) {
        throw new BridgeFailure({ code: "forbidden_method", message: `${String(method)} is not allowed` });
      }
      return (await call("engine_call", { method, params })) as EngineResult<M>;
    },
    confirmReply: (confirmId, approved) =>
      callVoid("confirm_reply", { confirm_id: confirmId, approved }),
    controlReply: (requestId, granted) =>
      callVoid("control_reply", { request_id: requestId, granted }),
    emergencyStop: () => callVoid("emergency_stop"),
    restartEngine: () => callVoid("restart_engine"),
    hostStatus: async () => hostStatusFrom(await call("host_status")),
    setConsent: async (screen, microphone) =>
      hostStatusFrom(await call("set_consent", { screen, microphone })),
    async getDesktopConfig() {
      const config = parseDesktopConfig(await call("get_desktop_config"));
      if (!config) throw invalid("desktop configuration");
      return config;
    },
    async setDesktopConfig(patch) {
      const result = await call("set_desktop_config", { patch });
      const config = isRecord(result) ? parseDesktopConfig(result.config) : null;
      if (!config || !isRecord(result)) throw invalid("desktop configuration");
      return { config, hotkey_failures: parseHotkeyFailures(result.hotkey_failures) };
    },
    async appInfo() {
      const info = parseAppInfo(await call("app_info"));
      if (!info) throw invalid("application info");
      return info;
    },
    showWindow: (label) => callVoid("show_window", { label }),
    hideWindow: (label) => callVoid("hide_window", { label }),
    quitApp: () => callVoid("quit_app"),
    onNotify: (handler) => subscribe(EVENTS.notify, parseNotification, handler),
    onOverlay: (handler) => subscribe(EVENTS.overlay, parseOverlayCommand, handler),
    onConfirm: (handler) => subscribe(EVENTS.confirm, parseConfirmRequest, handler),
    onControl: (handler) => subscribe(EVENTS.control, parseControlRequest, handler),
    onResolved: (handler) => subscribe(EVENTS.resolved, parseResolution, handler),
    onHostStatus: (handler) => subscribe(EVENTS.hostStatus, parseHostStatus, handler),
    onWarning: (handler) => subscribe(EVENTS.warning, parseWarning, handler),
  };
}

/**
 * Collects pending subscriptions and returns a synchronous disposer, safe to call before the
 * subscriptions have resolved (React effects clean up synchronously).
 */
export function collectUnlisteners(
  pending: ReadonlyArray<Promise<Unlisten>>,
  onError: (error: unknown) => void,
): Unlisten {
  let disposed = false;
  const active: Unlisten[] = [];
  for (const subscription of pending) {
    subscription.then(
      (unlisten) => {
        if (disposed) unlisten();
        else active.push(unlisten);
      },
      (error: unknown) => {
        if (!disposed) onError(error);
      },
    );
  }
  return () => {
    disposed = true;
    for (const unlisten of active.splice(0)) unlisten();
  };
}
