/**
 * Component tests only (never imported by the application): renders a tree inside the real
 * store and bridge, with a fake shell that answers commands and can emit events.
 */
import { render } from "@testing-library/react";
import { StrictMode, type ReactNode } from "react";
import { createBridge, type Bridge, type Transport, type Unlisten } from "../bridge/client";
import type { AppInfo, DesktopConfig, HostStatus } from "../bridge/types";
import { AppStoreProvider } from "../state/AppStore";
import { desktopConfig, hostStatus } from "./fixtures";

/** Answers one shell command; throw or reject to fail it (e.g. with a `BridgeError`). */
export type CommandHandler = (args: Record<string, unknown>) => unknown;

export interface FakeShell extends Transport {
  calls: { command: string; args: Record<string, unknown> }[];
  /** Arguments of every call to `command`, in order. */
  callsTo(command: string): Record<string, unknown>[];
  emit(event: string, payload: unknown): void;
}

export function fakeShell(handlers: Readonly<Record<string, CommandHandler>>): FakeShell {
  const listeners = new Map<string, ((payload: unknown) => void)[]>();
  const calls: FakeShell["calls"] = [];
  return {
    calls,
    callsTo: (command) => calls.filter((call) => call.command === command).map((call) => call.args),
    async invoke(command, args) {
      calls.push({ command, args });
      const handler = Object.prototype.hasOwnProperty.call(handlers, command) ? handlers[command] : undefined;
      if (!handler) throw { code: "internal", message: `unexpected command ${command}` };
      return handler(args);
    },
    async listen(event, handler): Promise<Unlisten> {
      listeners.set(event, [...(listeners.get(event) ?? []), handler]);
      return () => listeners.set(event, (listeners.get(event) ?? []).filter((item) => item !== handler));
    },
    emit(event, payload) {
      for (const handler of listeners.get(event) ?? []) handler(payload);
    },
  };
}

export interface ShellSetup {
  /** Defaults to a host whose engine is stopped (no engine calls at startup). */
  host?: HostStatus;
  config?: DesktopConfig;
  info?: AppInfo;
  /** Extra commands, or replacements of the defaults. */
  handlers?: Readonly<Record<string, CommandHandler>>;
  /** Wraps the tree in StrictMode, so effects run twice as in development. */
  strict?: boolean;
}

export const WINDOWS: AppInfo = { version: "0.1.0", platform: "windows", arch: "x86_64" };
export const MACOS: AppInfo = { version: "0.1.0", platform: "macos", arch: "aarch64" };

export function renderWithShell(ui: ReactNode, setup: ShellSetup = {}): ReturnType<typeof render> & {
  shell: FakeShell;
  bridge: Bridge;
} {
  const shell = fakeShell({
    host_status: () => setup.host ?? hostStatus({ engine: { state: "stopped" } }),
    get_desktop_config: () => setup.config ?? desktopConfig(),
    app_info: () => setup.info ?? WINDOWS,
    pending_questions: () => [],
    ...setup.handlers,
  });
  const bridge = createBridge(shell);
  const tree = <AppStoreProvider bridge={bridge}>{ui}</AppStoreProvider>;
  const view = render(setup.strict ? <StrictMode>{tree}</StrictMode> : tree);
  return { ...view, shell, bridge };
}
