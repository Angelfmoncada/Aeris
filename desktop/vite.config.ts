/// <reference types="vitest/config" />
import { realpathSync } from "node:fs";
import { resolve } from "node:path";
import { defineConfig, searchForWorkspaceRoot } from "vite";

const root = import.meta.dirname;

// node_modules may be a junction/symlink that lives outside the project folder (the repo sits in
// a synced folder). Vite serves dependencies by their real path, so that path must be allowed.
function realNodeModules(): string[] {
  try {
    return [realpathSync(resolve(root, "node_modules"))];
  } catch {
    return [];
  }
}

const tauriPlatform = process.env.TAURI_ENV_PLATFORM;

export default defineConfig({
  root,
  appType: "mpa",
  clearScreen: false,
  envPrefix: ["VITE_", "TAURI_ENV_"],
  oxc: {
    jsx: { runtime: "automatic" },
  },
  input: {
    main: resolve(root, "index.html"),
    assistant: resolve(root, "assistant.html"),
    overlay: resolve(root, "overlay.html"),
  },
  server: {
    port: 1420,
    strictPort: true,
    fs: {
      allow: [searchForWorkspaceRoot(root), ...realNodeModules()],
    },
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    // WebView2 is evergreen Chromium; WKWebView follows the installed macOS Safari.
    target: tauriPlatform === "windows" ? "chrome120" : "safari16",
    sourcemap: false,
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.{ts,tsx}"],
  },
});
