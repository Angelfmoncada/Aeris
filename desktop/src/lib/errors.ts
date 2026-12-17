import { parseBridgeError, RPC_CODES } from "../bridge/errors";
import type { BridgeError } from "../bridge/types";
import type { MessageKey, Translate, Vars } from "../i18n";

export interface LocalizedText {
  key: MessageKey;
  vars?: Vars;
}

function rpcText(error: BridgeError): LocalizedText {
  const vars = { message: error.message };
  switch (error.rpc_code) {
    case RPC_CODES.safetyBlocked:
      return { key: "error.rpc.safety_blocked", vars };
    case RPC_CODES.busy:
      return { key: "error.rpc.busy" };
    case RPC_CODES.unavailable:
      return { key: "error.rpc.unavailable", vars };
    case RPC_CODES.forbiddenForRole:
      return { key: "error.rpc.forbidden", vars };
    case RPC_CODES.cancelled:
      return { key: "error.rpc.cancelled" };
    case RPC_CODES.invalidParams:
      return { key: "error.invalid_params", vars };
    case RPC_CODES.timeout:
      return { key: "error.timeout" };
    case RPC_CODES.notFound:
      return { key: "error.not_found" };
    default:
      return { key: "error.rpc_error", vars };
  }
}

/** Localized description of a failed bridge call (any thrown value is accepted). */
export function errorText(raw: unknown): LocalizedText {
  const error = parseBridgeError(raw);
  if (error.code === "rpc_error") return rpcText(error);
  return { key: `error.${error.code}`, vars: { message: error.message } };
}

export function describeError(t: Translate, raw: unknown): string {
  const { key, vars } = errorText(raw);
  return t(key, vars);
}

/** The host refused because a consent (screen or microphone) is missing (`rpc_code` -32002). */
export function isConsentRefusal(raw: unknown): boolean {
  const error = parseBridgeError(raw);
  return error.code === "rpc_error" && error.rpc_code === RPC_CODES.forbiddenForRole;
}

/** The feature is not available in this build (`rpc_code` -32008). */
export function isUnavailable(raw: unknown): boolean {
  const error = parseBridgeError(raw);
  return error.code === "rpc_error" && error.rpc_code === RPC_CODES.unavailable;
}

/** The confirmation or control request was unknown or already answered. */
export function isNotFound(raw: unknown): boolean {
  return parseBridgeError(raw).code === "not_found";
}
