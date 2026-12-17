import type { BridgeError, BridgeErrorCode } from "./types";

export const BRIDGE_ERROR_CODES: readonly BridgeErrorCode[] = [
  "engine_unavailable",
  "forbidden_method",
  "rpc_error",
  "timeout",
  "not_found",
  "invalid_params",
  "internal",
];

const MAX_MESSAGE = 1000;

/** JSON-RPC error codes of the engine (protocol `x-error-codes`). */
export const RPC_CODES = {
  invalidParams: -32602,
  forbiddenForRole: -32002,
  busy: -32003,
  notFound: -32004,
  safetyBlocked: -32005,
  timeout: -32006,
  cancelled: -32007,
  unavailable: -32008,
} as const;

/** Error thrown by every bridge call; carries the shell's `BridgeError` fields. */
export class BridgeFailure extends Error implements BridgeError {
  readonly code: BridgeErrorCode;
  readonly rpc_code?: number;

  constructor(error: BridgeError) {
    super(error.message);
    this.name = "BridgeFailure";
    this.code = error.code;
    if (error.rpc_code !== undefined) {
      this.rpc_code = error.rpc_code;
    }
  }

  toJSON(): BridgeError {
    return this.rpc_code === undefined
      ? { code: this.code, message: this.message }
      : { code: this.code, message: this.message, rpc_code: this.rpc_code };
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isCode(value: unknown): value is BridgeErrorCode {
  return typeof value === "string" && (BRIDGE_ERROR_CODES as readonly string[]).includes(value);
}

function clip(message: string): string {
  const trimmed = message.trim();
  return trimmed.length > MAX_MESSAGE ? `${trimmed.slice(0, MAX_MESSAGE - 1)}…` : trimmed;
}

function fromRecord(value: Record<string, unknown>): BridgeError | null {
  const message = typeof value.message === "string" ? clip(value.message) : "";
  if (isCode(value.code)) {
    const out: BridgeError = { code: value.code, message };
    if (typeof value.rpc_code === "number" && Number.isInteger(value.rpc_code)) {
      out.rpc_code = value.rpc_code;
    }
    return out;
  }
  if (message) {
    return { code: "internal", message };
  }
  return null;
}

/**
 * Normalizes whatever a rejected `invoke` produced into a `BridgeError`. The shell rejects with
 * a serialized `BridgeError`; Tauri itself rejects with plain strings (unknown command, denied by
 * the capability ACL, argument deserialization) and JavaScript can throw `Error`s.
 */
export function parseBridgeError(raw: unknown): BridgeError {
  if (raw instanceof BridgeFailure) {
    return raw.toJSON();
  }
  if (isRecord(raw)) {
    const parsed = fromRecord(raw);
    if (parsed) {
      return parsed;
    }
  }
  if (typeof raw === "string") {
    const text = raw.trim();
    if (text.startsWith("{")) {
      try {
        const decoded: unknown = JSON.parse(text);
        if (isRecord(decoded)) {
          const parsed = fromRecord(decoded);
          if (parsed) {
            return parsed;
          }
        }
      } catch {
        // Not JSON: fall through and keep the text as the message.
      }
    }
    return { code: "internal", message: clip(text) || "Unknown error" };
  }
  if (raw instanceof Error) {
    return { code: "internal", message: clip(raw.message) || raw.name };
  }
  return { code: "internal", message: "Unknown error" };
}

export function toBridgeFailure(raw: unknown): BridgeFailure {
  return raw instanceof BridgeFailure ? raw : new BridgeFailure(parseBridgeError(raw));
}

/** Removes every occurrence of `secret` from a message before it is shown anywhere. */
export function redactSecret(message: string, secret: string): string {
  if (secret.length < 4) {
    return message;
  }
  return message.split(secret).join("•••");
}
