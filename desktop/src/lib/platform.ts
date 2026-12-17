import type { AppInfo, Platform } from "../bridge/types";

/** Platform reported by the shell; before it answers, a best guess from the webview. */
export function platformOf(info: AppInfo | null): Platform {
  if (info) return info.platform;
  if (typeof navigator === "undefined") return "windows";
  const agent = navigator.userAgent;
  if (/Mac OS X|Macintosh/.test(agent)) return "macos";
  if (/Linux/.test(agent) && !/Windows/.test(agent)) return "linux";
  return "windows";
}
