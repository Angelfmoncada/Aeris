import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { createBridge, type Bridge, type Transport } from "./client";

export * from "./types";
export { BridgeFailure, parseBridgeError, redactSecret, RPC_CODES } from "./errors";
export { ENGINE_METHODS, isAllowedMethod } from "./methods";
export type { EngineMethod, EngineParams, EngineResult } from "./methods";
export { collectUnlisteners, createBridge } from "./client";
export type { Bridge, Transport, Unlisten } from "./client";

/** True only inside the Aeris Desktop webview (never in a plain browser). */
export function inTauri(): boolean {
  try {
    return isTauri();
  } catch {
    return false;
  }
}

/**
 * Events are listened to on the current webview window only: with Tauri's default target a
 * listener would also receive events addressed to other windows (e.g. another monitor's overlay).
 */
export function tauriTransport(): Transport {
  return {
    invoke: (command, args) => invoke(command, args),
    listen: (event, handler) =>
      getCurrentWebviewWindow().listen<unknown>(event, (message) => handler(message.payload)),
  };
}

let shared: Bridge | null = null;

/** The bridge of this window; only call it after `inTauri()` returned true. */
export function getBridge(): Bridge {
  shared ??= createBridge(tauriTransport());
  return shared;
}

/** Label of the current window (`main`, `assistant`, `overlay-<n>`). */
export function currentWindowLabel(): string {
  return getCurrentWebviewWindow().label;
}
