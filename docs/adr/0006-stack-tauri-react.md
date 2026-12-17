# ADR-0006: Aeris Desktop con Tauri 2 + React/TypeScript

- **Estado:** Aceptada (validación parcial)
- **Fecha:** 2026-12-17

## Contexto

Aeris Desktop necesita:

- una ventana principal, un asistente flotante, un overlay transparente por monitor que deje
  pasar los clics y un icono en la bandeja o la barra de menús;
- funcionar en Windows y en macOS;
- alojar el host Rust en el mismo proceso que la UI.

La webview es la parte con más superficie de ataque, porque renderiza contenido. Por eso no debe
recibir nunca tokens ni claves.

## Decisión

- El shell es **Tauri 2**, escrito en Rust, y usa la webview del sistema: WebView2 en Windows y
  WKWebView en macOS.
- La UI se escribe en **React** con **TypeScript** en modo `strict: true`.
- El host Rust (`native/aeris-host`) se enlaza dentro del proceso del shell.
- La webview solo habla con el shell por comandos y eventos con lista permitida (ver
  [ADR-0009](0009-puente-ui-shell-host.md) y [`docs/ui-bridge.md`](../ui-bridge.md)).

## Qué está validado y qué no (2026-12-17, esta máquina)

| Elemento | Estado | Evidencia |
|---|---|---|
| Toolchain Rust 1.100.1 y crates nativos del workspace | ✅ | `cargo test` de `aeris-protocol`, `aeris-platform` y `aeris-platform-windows` |
| WebView2 Runtime instalado | ✅ | Versión 159.0.4402.55, según la clave de registro de EdgeUpdate en HKLM |
| Node 22.22.1, pnpm 12.23.0 | ✅ | `node --version`, `pnpm --version` |
| Versiones fijadas en `desktop/package.json` | ⏳ | `@tauri-apps/api` 2.13.0, `@tauri-apps/cli` 2.13.1, React 19.3.1, TypeScript 7.0.2, Vite 8.4.4; trabajo de otro agente |
| Compilación y arranque de la app Tauri (`desktop/src-tauri`) | ⏳ | En curso |
| Overlay transparente con clics pasantes, uno por monitor | ⏳ | Sin verificar |
| Ventanas de la webview excluidas de la captura (`contentProtected` + `WDA_EXCLUDEFROMCAPTURE`) | ⏳ | Sin verificar. La exclusión a nivel Win32 sí está verificada E2E con ventanas propias del testbed. |
| Instaladores MSI/NSIS (Windows) y DMG (macOS) | ⏳ / ⛔ | Sin certificados de firma; sin Mac |
| Tamaño del instalador, memoria y arranque | ⏳ | Corresponden a `docs/benchmarks.md` |

## Alternativas consideradas

| Alternativa | Por qué se descartó |
|---|---|
| Electron | Empaqueta su propio Chromium y Node, con instaladores y memoria mayores. El host Rust tendría que ser un addon nativo o un proceso aparte. |
| UI nativa por SO (Win32/WinUI + AppKit) | Habría que mantener dos UIs. |
| UI en Rust puro (egui, iced, slint) | Ecosistema menos maduro en accesibilidad de la propia UI, i18n y estilos. |
| Flutter | Otro runtime y otro lenguaje, sin ventaja para embeber el host Rust. |

## Consecuencias

- ✅ Binario pequeño. La UI y el host comparten proceso, y el IPC de Tauri tiene tipos.
- ✅ La webview queda sin secretos por diseño.
- ➖ En Windows depende de WebView2. En Windows 11 viene preinstalado; para otras versiones, el
  instalador debe gestionar su ausencia.
- ➖ WebView2 y WKWebView se comportan de forma distinta en transparencia, foco y atajos.
