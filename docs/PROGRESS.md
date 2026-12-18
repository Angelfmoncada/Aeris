# Progreso de Aeris

**Última actualización:** 2026-12-18 10:15 (UTC), sesión de voz. Evidencias E-001 a E-046.

Este es el seguimiento **real** del proyecto. El alcance de cada fase está en
[`docs/roadmap.md`](roadmap.md) y el estado por plataforma, en
[`docs/platform-matrix.md`](platform-matrix.md).

## Leyenda

| Símbolo | Significado |
|---|---|
| ✅ | Verificado en el SO correspondiente, con evidencia: comando, resultado, fecha y máquina |
| 🟡 | Implementado, pero sin verificar (o verificado solo en parte) |
| ⏳ | Pendiente o en curso. Lo que hacen otros agentes queda así hasta que reporten resultados. Las brechas frente a la especificación también son ⏳ |
| ⛔ | Bloqueo real, ajeno al código |

## Cómo actualizar este archivo

1. **Cambia solo la fila afectada**, con un Edit puntual: estado y columna de evidencia. No
   reescribas el archivo entero, porque varias sesiones lo editan en paralelo.
2. **Cada ✅ necesita una evidencia.** Añade una fila a la [tabla de evidencias](#evidencias) con
   el siguiente id libre (`E-015`, `E-016`…). Incluye el comando exacto, el resultado literal
   (números reales), la fecha y hora UTC, la máquina y quién lo ejecutó.
3. **Las evidencias no se borran.** Si un resultado nuevo sustituye a otro, añade el nuevo y
   escribe "sustituida por E-0NN" en el antiguo.
4. **Si un resultado empeora** (por ejemplo, una prueba que pasaba ahora falla), baja el estado
   de la fila y enlaza la evidencia del fallo.
5. **Actualiza la línea "Última actualización"** con la fecha, quién y el último id de evidencia.
6. **Para cerrar una fase**, hacen falta tres cosas:
   - todos sus criterios verificados;
   - una implementación **ejecutable** (regla del usuario);
   - `python scripts/brand_audit.py` en verde.

## Máquinas de verificación

| Id | Máquina |
|---|---|
| **M1** | Windows 11 Pro 10.0.26200 (build 26200) x64, es-MX · AMD Ryzen 7 5800XT (8 núcleos / 16 hilos) · 31,9 GB RAM · Python 3.12.10 · uv 0.13.7 · rustc/cargo 1.100.1 · Node 22.22.1 · pnpm 12.23.0 · npm 10.9.4 · WebView2 Runtime 159.0.4402.55. Repositorio dentro de OneDrive; venv y `target` fuera ([ADR-0007](adr/0007-entorno-de-desarrollo-fuera-de-onedrive.md)) |
| — | No hay ningún Mac disponible (bloqueo B1) |

## Resumen por fase

| Fase | Estado | Siguiente hito verificable |
|---|---|---|
| 1. Análisis e ingeniería inversa | ✅ | — |
| 2. Arquitectura y contratos entre componentes | ✅ | — |
| 3. Núcleo compartido de Aeris | ✅ (G1 cerrada; secretos en el Credential Manager real, E-021) | — |
| 4. Captura de pantalla y accesibilidad en Windows | ✅ GDI/PrintWindow/UIA · ✅ G2 en M1 con un monitor (E-037, E-038) · 🟡 G2 con varios monitores, rotación, GPU híbrida, escritorio seguro y 60 Hz · ⏳ percepción del host | G2 con varios monitores y en una pantalla de 60 Hz |
| 5. Ejecución segura de acciones en Windows | ✅ mayoría E2E · 🟡 entrada real · ⏳ ejecutor del host | Repetir los E2E de entrada con el escritorio inactivo |
| 6. Integración con inteligencia artificial | ✅ simulado · ⏳ Ollama · ⛔ nube | Tarea real con Ollama sobre el testbed |
| 7. Sistema multimodal y de voz | ✅ formato de red · ✅ audio del host en Windows: micrófono y reproducción con dispositivos reales (E-028, E-029, E-030) · ✅ reconocedor con respaldo y STT de Gemini, simulado (E-046) · 🟡 audible · ⛔ nube | Voz audible verificada por una persona; STT/TTS reales |
| 8. Interfaz gráfica de Aeris | 🟡 UI y shell compilan, pasan pruebas y arrancan con el motor simulado (E-025, E-026) · ⏳ pruebas manuales de diálogos, consentimiento e indicador | App Tauri que arranca y conecta con el motor |
| 9. Integración completa con macOS | 🟡 adaptador compila para macOS (E-024) · ⏳ conexión con la shell y permisos en la UI · ⛔ hardware | Compilación cruzada limpia |
| 10. MCP y funcionalidades avanzadas | ✅ pruebas del motor · ⏳ cliente real | Sesión con un cliente MCP real |
| 11. Pruebas, optimización y corrección de errores | ⏳ · 🟡 inestabilidad de E-008 corregida, falta repetir con la CPU al máximo | `docs/benchmarks.md` + repetir la suite bajo carga total |
| 12. Instaladores y preparación para producción | ✅ sidecar · 🟡 CI escrita, sin ejecutar en GitHub · ⏳ instaladores · ⛔ firma | Primer run de CI en GitHub y `tauri build` de release |

## Bloqueos

| Id | Bloqueo | Impacto | Qué lo desbloquea |
|---|---|---|---|
| ⛔ B1 | **No hay Mac** para verificar macOS | Todo lo funcional de macOS queda sin verificar: captura, AX, CGEvent, *event taps*, permisos TCC, voz y DMG | Acceso a un Mac (Apple Silicon y, a ser posible, Intel) |
| ⛔ B2 | **No hay certificados de firma** (Authenticode; Apple Developer ID + notarización) | Instaladores sin firmar: avisos de SmartScreen y Gatekeeper, y falsos positivos de antivirus con el ejecutable de PyInstaller | Comprar o emitir los certificados, y una cuenta de Apple Developer |
| ⛔ B3 | **No hay claves de API en la nube**, salvo una de Gemini (la persona la guardará en los ajustes de Aeris; cuenta comprobada en E-039). El único proveedor local es Ollama | No se pueden verificar con servicios reales OpenAI, Anthropic, OpenRouter, Deepgram, ElevenLabs ni Cartesia. Gemini, sí, cuando la clave esté en los ajustes; con ella también se transcribe la voz (F7.10) | Claves de prueba con límite de gasto |
| ⛔ B4 | **La toma de control física y Esc×2 físico solo se verifican a mano.** El input sintético va marcado (`dwExtraInfo = 0xAE150001`) y se ignora por diseño | No se puede automatizar en CI | Una sesión manual guiada, registrada con fecha, máquina y resultado |

## Brechas frente a la especificación

| Id | Fase | Requisito de la especificación | Estado actual | Responsable | Estado |
|---|---|---|---|---|---|
| G1 | 3 | "Si el sistema de seguridad falla, suspende la ejecución." Un fallo **interno** del Safety Engine (excepción → `safety_error`) debe suspender la tarea | `SafetyEngine.assess` bloquea la acción (`block`, crítico, `safety_error`), y ese fallo de fallo cerrado está verificado (E-001, `test_fail_closed`). Pero el runner devuelve el bloqueo al planner y **replanifica**: la tarea no se suspende. Solo se aborta en los comandos instantáneos o tras fallos repetidos del mismo paso (`agent/runner.py`). **Cerrada el 2026-12-17:** ahora `safety_error` deja el paso `blocked`, emite `engine.error`, avisa a la persona y pausa la tarea hasta `task.resume` (también en comandos instantáneos) | Sesión dueña de `engine/` | ✅ E-016 |
| G2 | 4 | Captura con **Windows Graphics Capture + Direct3D 11 + Desktop Duplication** | **Cerrada en M1, con un monitor, el 2026-12-17.** `Desktop::capture` lee las regiones con Desktop Duplication (`capture_dxgi.rs`) después de dos `DwmFlush`, y `Desktop::capture_window` lee la ventana con Windows Graphics Capture (`capture_wgc.rs`) sin quitar el borde amarillo. GDI `BitBlt` y `PrintWindow` (`capture_gdi.rs`) siguen como respaldo, por monitor o por ventana. `capture_window` rechaza las ventanas excluidas de la captura (`Denied`) y las minimizadas (`Unsupported`), y en las dos rutas devuelve el marco visible de la ventana según DWM. Sin verificar: varios monitores, rotación, GPU híbrida, escritorio seguro, DRM real y pantallas de 60 Hz. Ver [ADR-0004](adr/0004-captura-y-accesibilidad-windows.md) | Sesión dueña de `native/*` | ✅ E-037, E-038 · 🟡 lo no verificado |

## Evidencias

| Id | Fecha (UTC) | Máquina | Comando | Resultado | Quién |
|---|---|---|---|---|---|
| E-001 | 2026-12-17 08:26 | M1 | `cd engine; uv run --offline --no-sync pytest -p no:cacheprovider --cov=aeris_engine --cov-report=term`, con `UV_LINK_MODE=copy` y `UV_PROJECT_ENVIRONMENT=%LOCALAPPDATA%\Aeris-dev\engine-venv` | **265 passed in 18.00s**. Cobertura total **84 %** (5088 sentencias, 819 sin cubrir). Pruebas por archivo: `test_actions_parser` 35, `test_cli_mcp` 6, `test_handlers` 6, `test_orchestrator` 23, `test_protocol_contract` 62, `test_providers_wire` 21, `test_safety` 29, `test_server_auth` 18, `test_speech_wire` 10, `test_units` 38, `test_voice` 17. Coberturas bajas: `util/logsetup.py` 0 %, `util/redact.py` 74 % | Agente de documentación |
| E-002 | 2026-12-17 08:26 | M1 | `uv run --offline --no-sync ruff check --no-cache .` | `All checks passed!` | Agente de documentación |
| E-003 | 2026-12-17 08:26 | M1 | `uv run --offline --no-sync mypy src` (caché fuera del repositorio) | `Success: no issues found in 67 source files` | Agente de documentación |
| E-004 | 2026-12-17 08:24 | M1 | `cargo test --locked -p aeris-protocol -p aeris-platform -p aeris-platform-windows`, con `CARGO_TARGET_DIR` fuera de OneDrive | `aeris-protocol`: 9 passed + `contract` 5 passed. `aeris-platform`: 33 passed. `aeris-platform-windows`: 24 passed. 0 failed. Avisos de dependencias del workspace sin usar: `aeris-host`, `aeris-platform-macos`, `anyhow`, `base64`, `rand`, `tracing-subscriber` | Agente de documentación |
| E-005 | 2026-12-17 | M1 | `cargo clippy` sobre `aeris-protocol`, `aeris-platform` y `aeris-platform-windows`. No se reportó el comando exacto; el de referencia es `cargo clippy --workspace --all-targets -- -D warnings` | Limpio, según el reporte. El agente de documentación no lo volvió a ejecutar | Responsable del núcleo (reporte) |
| E-006 | 2026-12-17 | M1 | `cargo test -p aeris-testbed -- --ignored --test-threads=1` (9 pruebas en `native/aeris-testbed/tests/automation.rs`) | **Pasan** las pruebas que cubren: snapshot UIA (botón, checkbox, edit, document, contraseña oculta); Invoke, Toggle, SetValue y `WM_CHAR` Unicode en segundo plano sin mover el ratón; elemento obsoleto tras renombrarlo; rechazo en campo de contraseña; captura GDI y PrintWindow; `WDA_EXCLUDEFROMCAPTURE`; listado de ventanas, `window_at` y cerrar → `stale`; `open_app` por comando y por nombre del menú Inicio, con rechazo de rutas, URLs y argumentos; hotkeys globales (registro, disparo, conflicto). **Fallan**, porque la persona usaba el equipo durante la prueba, las de entrada real (clic, Unicode, teclas, rueda, arrastre, `release_all`) y monitor de entrada (`real_input_clicks_types_scrolls_and_drags`, `input_monitor_arms_and_ignores_aeris_input`) | Responsable del núcleo (reporte) |
| E-007 | 2026-12-17 | M1 | Detalle de las 24 pruebas de `aeris-platform-windows`, incluidas en E-004 | Consultas reales al SO: integridad del proceso, PATH, menú Inicio (220 apps), voces SAPI (la API lista voces), lógica de toma de control y de Esc×2 | Responsable del núcleo (reporte) |
| E-008 | 2026-12-17 08:24 | M1 | La misma suite de E-001, ejecutada mientras Cargo compilaba en paralelo | **2 failed**: `test_orchestrator.py::test_types_text_and_completes` y `::test_guide_mode_points_but_never_acts` (la lista de `ui.point` llega vacía). Repetición aislada de `tests/test_orchestrator.py`: 23 passed. Repetición completa: 265 passed (E-001). El código no cambió entre ejecuciones. Hipótesis: carrera de tiempos bajo carga de CPU | Agente de documentación |
| E-009 | 2026-12-17 | M1 | `curl` a `http://127.0.0.1:11434` | `curl: (7) Failed to connect to 127.0.0.1 port 11434`. Ollama está instalado, pero su servidor no estaba en marcha y no se arrancó | Agente de documentación |
| E-010 | 2026-12-17 | M1 | Inventario del entorno: `node --version`, `pnpm --version`, versión de WebView2 en el registro (HKLM, EdgeUpdate), `cargo tauri --version` | Node 22.22.1, pnpm 12.23.0, WebView2 159.0.4402.55. `cargo tauri` responde "no such command": la CLI de Tauri va como dependencia de desarrollo de `desktop/` | Agente de documentación |
| E-011 | 2026-12-17 08:49 | M1 | `python scripts/brand_audit.py` | `brand audit: OK (205 text files scanned)`, exit 0. Sustituida por E-012 | Agente de documentación |
| E-012 | 2026-12-17 08:55 | M1 | `python scripts/brand_audit.py`, tras escribir la documentación | `brand audit: OK (223 text files scanned)`, exit 0 | Agente de documentación |
| E-013 | 2026-12-17 08:58 | M1 | `ls -la ../Aeris-research/ANALISIS-INGENIERIA-INVERSA.md` (fuera del repositorio; su contenido no se copia) | El archivo existe: 18 473 bytes, 311 líneas, modificado el 2026-12-16 a las 23:55 (hora local) | Agente de documentación |
| E-014 | 2026-12-17 09:01 | M1 | `python scripts/brand_audit.py`, tras reorganizar las fases | `brand audit: OK (253 text files scanned)`, exit 0 | Agente de documentación |
| E-015 | 2026-12-17, antes de las 17:02 | M1 | `uv run --offline --no-sync pytest -q -k "test_control_client_rules or test_mcp_bridge_uses_the_same_rules"` y `cargo test -p aeris-host the_engine_sees_no_own_window_and_no_excluded_details` | Motor: 2 passed. Host: `perception::tests::the_engine_sees_no_own_window_and_no_excluded_details ... ok` | Coordinador |
| E-016 | 2026-12-17 17:02 | M1 | `uv run --offline --no-sync pytest -q "tests/test_orchestrator.py::test_a_failing_safety_check_suspends_the_task"` | 2 passed (casos `rules` y `context`) | Coordinador |
| E-017 | 2026-12-17 17:05 | M1 | `source scripts/dev-env.sh` y `. scripts/dev-env.ps1` en shells hijos; `pytest -q scripts/tests` (venv compartido, `--no-sync`); `python scripts/brand_audit.py`; `desktop/src-tauri/binaries/aeris-engine-x86_64-pc-windows-msvc.exe version` | Ambos scripts fijan `UV_LINK_MODE=copy`, `UV_PROJECT_ENVIRONMENT` y `CARGO_TARGET_DIR` bajo `%LOCALAPPDATA%\Aeris-dev`; `desktop/node_modules` es *Junction*. 20 passed. `brand audit: OK (307 text files scanned)`. Sidecar de 29 853 943 bytes; `version` → `0.1.0` | Coordinador |
| E-018 | 2026-12-17 | M1 | `python scripts/build_engine.py --check --bench` (venv propio `engine-build-venv`) | Build en 80,2 s; 28,47 MiB; `doctor` → ok (44 methods), keyring `WinVaultKeyring`; arranque p50 con el equipo cargado: `version` 1785 ms en frío / 1552 ms en caliente, `serve --mock` hasta `AERIS_READY` 1500 ms, salida tras cerrar stdin 522 ms. Detalle en `docs/benchmarks.md` | Agente de scripts |
| E-019 | 2026-12-17 | M1 | `AERIS_ENGINE_PROGRAM=<sidecar> cargo test -p aeris-host --test engine_e2e -- --ignored` (escritorio falso: no inyecta entrada) | 3 passed en tres ejecuciones (20,17 s la primera tras reconstruir; 5,90 s y 5,68 s después); sin avisos del motor | Agente de scripts |
| E-020 | 2026-12-17 | M1 | Validación de `.github/workflows/ci.yml` y `release.yml`: pyyaml 6.0.5 + actionlint 1.7.12 con shellcheck | YAML válido; sin avisos (se corrigió antes un SC2337 real) | Agente de scripts |
| E-021 | 2026-12-17 17:08 | M1 | `uv run --offline pytest -p no:cacheprovider -m windows_e2e -rs` y `... -m live_ollama -rs` | `1 passed, 278 deselected`: ida y vuelta real en el Credential Manager (`WinVaultKeyring`), y `cmdkey /list` sin restos `Aeris-test-*`. Ollama: `1 skipped` — "no Ollama server at http://127.0.0.1:11434/v1 (network)" | Sesión dueña de `engine/` |
| E-022 | 2026-12-17 17:08 | M1 | `uv run --offline pytest -p no:cacheprovider --cov=aeris_engine --cov-report=term` | **277 passed, 2 deselected in 16.84s**. Cobertura total **85 %** (5191 sentencias, 784 sin cubrir); `util/logsetup.py` 100 %, `util/redact.py` 88 % | Sesión dueña de `engine/` |
| E-023 | 2026-12-17 17:08 | M1 | `pytest` de `test_host_only_methods_refuse_control_clients_at_every_layer`, `test_an_engine_peer_without_a_role_refuses_role_restricted_methods`, `test_schema_lookup_survives_a_shallow_install` y `test_logging_redacts_secrets_in_the_file_and_on_stderr` | `4 passed in 0.21s` | Sesión dueña de `engine/` |
| E-024 | 2026-12-17 17:30 | M1 | Agente de macOS (`target-mac`): `cargo check`/`clippy -D warnings` de `aeris-platform-macos` con `--target aarch64-apple-darwin` y `x86_64-apple-darwin`; `clippy --all-targets` y `cargo test` en Windows; `cargo metadata --locked`. Repetido por el coordinador: `cargo check --locked -p aeris-platform-macos --target aarch64-apple-darwin` y `cargo test --locked -p aeris-platform-macos` | Compilación cruzada limpia en ambos destinos, sin avisos; **40 passed** (lógica portable: coordenadas, teclado, roles, reglas de entrada, lanzamiento, voz, toma de control). Repetición: `Finished` y `40 passed; 0 failed`. Solo aviso del manifiesto: `unused workspace dependency aeris-platform-macos` (desaparece al conectarlo a la shell). **No se ha ejecutado en un Mac** | Agente de macOS + coordinador |
| E-025 | 2026-12-17 17:31 | M1 | Agente de frontend y repetido por el coordinador: `pnpm -C desktop typecheck`, `pnpm -C desktop test`, `pnpm -C desktop build` (Node 22.22.1, pnpm 12.23.0, TypeScript 7.0.2, Vite 8.4.4, Vitest 5.1.2) | typecheck exit 0; **9 archivos, 125 passed** (reducers, i18n es/en, atajos, coordenadas del overlay con 150 % y Retina, lista permitida de `engine_call`, `ConfirmDialog`: foco inicial en Denegar, Enter nunca aprueba riesgo alto, Escape deniega); build exit 0 con `index.html`, `assistant.html` y `overlay.html`, sin scripts inline (CSP `script-src 'self'`), JS base 304,76 kB (92,78 kB gzip) | Agente de frontend + coordinador |
| E-026 | 2026-12-17 18:14 | M1 | Agente de la shell (`target-ui`): `cargo build`, `clippy --all-targets -D warnings`, `cargo test` y `fmt --check` de `aeris-desktop`; `cargo metadata --locked`; arranque de 30 s dos veces (build con `tauri/custom-protocol`, `AERIS_ENGINE_MOCK=1`) inspeccionado con `EnumWindows` y `GetWindowDisplayAffinity` | Todo limpio; **69 passed**. Arranque: motor resuelto por `uv run --offline --no-sync aeris-engine serve --mock`, "the Aeris host is running", "engine ready", "linked with the engine"; ventanas `main` (visible), `assistant` (oculto, esquina inferior derecha) y `overlay-0` (1×1, `TOPMOST`/`TRANSPARENT`/`LAYERED`/`NOACTIVATE`), con afinidad **0x11 (`WDA_EXCLUDEFROMCAPTURE`)** en las tres; sin panic; ningún proceso tras cerrar. Aviso real: `hotkey_unavailable` (otro programa ya registra Ctrl+Alt+Space). En la 2.ª ejecución el motor registró dos "user interrupt: stop_hotkey" sin entrada del agente: en estudio por la sesión del host. La repetición del coordinador quedó pendiente: `aeris-platform-windows` estaba a medio editar por el trabajo de G2 | Agente de la shell |
| E-027 | 2026-12-17 18:40 | M1 | `cargo metadata --format-version 1 --no-deps --offline --locked` (campo `license` de cada crate del workspace) y `uv build --wheel --offline` del motor (fuera del repositorio), leyendo `METADATA` del wheel | Los 7 crates declaran `MIT`; el wheel trae `Metadata-Version: 2.5` y `License-Expression: MIT`. Con el mismo `cargo metadata` (sin `--no-deps`), el árbol de dependencias normales y de build de todos los *targets* tiene 465 crates; su desglose por licencia está en `THIRD_PARTY_NOTICES.md` §1 | Coordinador |
| E-028 | 2026-12-17 | M1 | `cargo test -p aeris-platform-windows --test microphone -- --ignored --nocapture` (micrófono real; el audio solo se mide en memoria) | `microphones: 2`. 16 kHz: abre en 269 ms, 15 649 muestras en 1,27 s. 48 kHz: abre en 222 ms, 47 040 muestras en 1,22 s. Unos 250 ms de apertura y luego ~1 s de audio por segundo. Nivel de pico −25,3 / −25,6 dBFS. Tras cerrar no llega audio. **Pasa** | Sesión de voz |
| E-029 | 2026-12-17 | M1 | `cargo test -p aeris-platform-windows --test speaker -- --ignored --nocapture`: altavoz real, reproduce **silencio digital**, no se oye nada | `speakers: 3`, predeterminado "Realtek Digital Output (Realtek(R) Audio)". 24 kHz: abre en 19 ms; 1,00 s de audio se reproduce en 1,01 s; cortar con 5 s en cola tarda 5 ms. 44,1 kHz: abre en 11 ms; 1,01 s; corta en 11 ms. **Pasa**. Nadie lo escuchó (F7.8) | Sesión de voz |
| E-030 | 2026-12-17 18:41 | M1 | `cargo test -p aeris-platform -p aeris-platform-windows -p aeris-host`; `cargo clippy -p aeris-host -p aeris-platform -p aeris-platform-windows --all-targets -- -D warnings` | `aeris-host`: 12 unitarias, 7 de `host_link` (entre ellas `the_microphone_follows_consent_stops_and_the_device` y `engine_speech_plays_in_order_and_stops_when_told`, con motor guionizado y dispositivos falsos) y 1 de arranque **pasan**; 1 ignorada (E2E con el motor real). `aeris-platform`: 41. `aeris-platform-windows`: 36 pasan, 12 ignoradas (dispositivos y captura reales). Clippy sin avisos | Sesión de voz |
| E-031 | 2026-12-17 | M1 | Motor: `uv run --offline pytest -q`, `ruff check .`, `ruff format --check .`, `mypy src` | **278 passed**. Ruff y mypy limpios (67 archivos). Las dos pruebas nuevas de `test_voice.py` (corte de una respuesta que ya terminó de enviarse; corte de la voz nativa) **fallaban antes del cambio** en `voice/manager.py` y pasan después | Sesión de voz |
| E-032 | 2026-12-17 18:57 | M1 | `cargo test -p aeris-protocol -p aeris-platform -p aeris-host -p aeris-platform-windows`; `cargo clippy` de esos 4 con `--all-targets -- -D warnings`; motor: `pytest`, `ruff check .`, `ruff format --check .`, `mypy src` | Nuevo código `permission_denied` (falta un permiso de privacidad del SO; ya no se confunde con `elevated_target`): esquema, ejemplo `a23` y prueba de contrato **pasan**; `aeris-platform`: 42; `aeris-host`: 12 unitarias, 7 de `host_link` y 1 de arranque; `aeris-platform-windows`: 36 pasan, 12 ignoradas. Exclusiones: el motor compara procesos como el host (nombre base, minúsculas, sin `.exe`) y los dos excluyen por defecto `passwords` y `keychain access` (macOS); las 5 pruebas nuevas de `test_safety.py` y `test_units.py` **fallaban antes del cambio**. Motor **285 passed**. Clippy, ruff y mypy limpios | Sesión de voz |
| E-033 | 2026-12-17 18:59 | M1 | `cargo clippy --locked -p aeris-platform-macos --all-targets --target aarch64-apple-darwin -- -D warnings` y lo mismo con `x86_64-apple-darwin` (`target-mac`); `cargo test --locked -p aeris-platform-macos` en Windows (lógica pura) | Clippy limpio en ambos destinos; 40 passed. Los permisos TCC que faltan (Grabación de pantalla, Accesibilidad, publicar eventos, Monitorización de entrada) devuelven ahora `PermissionDenied` → `permission_denied`, con el panel donde concederlos. Negarse a capturar las ventanas de Aeris sigue siendo `Denied`. Sin ejecutar en un Mac (B1) | Coordinador |
| E-034 | 2026-12-18 00:05–00:13 | M1 | Verificación previa al commit (coordinador, `target-ui`): `cargo clippy --locked --workspace --all-targets -- -D warnings`; `cargo test --locked --workspace`; `cargo fmt --all -- --check`; motor `uv run --offline --no-sync pytest -q`, `ruff check .`, `ruff format --check .`, `mypy src`; `pnpm -C desktop typecheck`, `test` y `build`; `python scripts/brand_audit.py`. A las 00:12 se repitieron `cargo fmt --all -- --check` y clippy tras los últimos cambios de documentación | Todo en verde. Clippy exit 0, con un solo aviso del manifiesto (`unused workspace dependency aeris-platform-macos`). Pruebas Rust: aeris-desktop 73 passed; aeris-host 13 + 9 (`host_link`) + 1 (`engine_e2e`) passed, 1 ignorada; aeris-platform 42; aeris-platform-macos 40; aeris-platform-windows 38 passed (ignoradas: 15 unitarias, 5 `capture_backends`, 1 `microphone`, 1 `speaker`); aeris-protocol 9 + 5 de contrato; aeris-testbed 9 ignoradas. Motor: 286 passed, `All checks passed!`, `82 files already formatted`, `Success: no issues found in 67 source files`. UI: 128 passed en 9 archivos; build correcto. Marca: OK. Repetición de las 00:12: fmt exit 0 y clippy exit 0 | Coordinador |
| E-035 | 2026-12-17 23:32 | M1 | `cargo test -p aeris-host --test engine_e2e -- --ignored` (motor real con `uv run --offline --no-sync`; escritorio falso: no inyecta entrada) | `the_real_engine_drives_the_host_end_to_end` **pasa** (6,23 s) con los cambios del día: audio del host, exclusiones alineadas y `permission_denied` | Sesión de voz |
| E-036 | 2026-12-17 23:50 | M1 | Revisión de código (solo lectura) del audio del host y de los cambios del motor; después `cargo test -p aeris-host`, `cargo clippy -p aeris-host --all-targets -- -D warnings`, `cargo test -p aeris-host --test engine_e2e -- --ignored` y en el motor `pytest`, `ruff check .`, `ruff format --check .`, `mypy src` | Corregido lo que encontró la revisión: los ids de voz se olvidan al reconectar (un motor reiniciado vuelve a usar `tts1` y antes quedaba mudo); una parada durante la apertura lenta del dispositivo no deja sonar nada; la cola hacia el reproductor tiene límite; el dispositivo se cierra 200 ms después de la última muestra o tras 10 s sin audio; una respuesta terminada no se repite; la parada corta la voz antes de liberar teclas. `aeris-host`: 13 unitarias, 9 de `host_link` (2 nuevas: `a_stop_while_the_speaker_opens_plays_nothing`, `a_restarted_engine_can_reuse_its_stream_ids`) y el E2E con el motor real **pasan**; clippy limpio. Motor **286 passed**. Las pruebas nuevas se escribieron después del arreglo: no se ejecutaron contra el código anterior | Sesión de voz |
| E-037 | 2026-12-17, antes de las 23:55 | M1 | `cargo clippy --locked -p aeris-platform-windows --all-targets -- -D warnings`; `cargo test --locked -p aeris-platform-windows`; en el escritorio real, `cargo test --locked -p aeris-platform-windows --lib -- --ignored --test-threads=1 --nocapture --skip bench capture` y `cargo test --locked -p aeris-platform-windows --test capture_backends -- --ignored --test-threads=1`; `cargo fmt -p aeris-platform-windows -- --check`; `cargo test --locked -p aeris-host`; `python scripts/brand_audit.py` | Clippy y formato limpios; 38 pasan y 15 ignoradas. En el escritorio, **14 de 14** y **5 de 5** pasan. Desktop Duplication y GDI coinciden en el 100 % de la pantalla principal. Capturas tomadas justo después de un repintado que no lo muestran: 19 de 40 con Desktop Duplication sin `DwmFlush`, 0 de 40 con GDI y **0 de 40 después de dos `DwmFlush`** (con uno solo fallaban 25 de 40). Ventana excluida: 0,000 del patrón con Desktop Duplication y PrintWindow, WGC no entrega fotograma y `capture_window` devuelve `Denied`. Contenido protegido (`WDA_MONITOR`): negro (1,000). Ventana con marco: WGC, PrintWindow y la ruta pública devuelven el marco visible de DWM (distinto de `GetWindowRect`) y coinciden en el 97,96 % de los píxeles. Ventana minimizada: `Unsupported`. Borde de captura: 0,0000 de píxeles cambiados 250 ms después. `aeris-host`: 13 unitarias, 1 de arranque y 9 de `host_link` pasan. `brand audit: OK (376 text files scanned)`. Las pruebas nuevas se escribieron junto con los arreglos; solo la de fotogramas viejos muestra el comportamiento anterior (variante sin `DwmFlush`). Con el equipo cargado, en 2 de unas 20 ejecuciones una captura de ventana con WGC tardó más de 3 s: la sirvió PrintWindow y la ruta por hardware descansó 30 s; causa sin encontrar | Agente de captura (G2) |
| E-038 | 2026-12-17 23:52 | M1 (CPU al 97 % antes y al 76 % después, por otras sesiones; 2,8 GB libres de 32 GB) | `cargo test --locked --release -p aeris-platform-windows --lib -- --ignored --test-threads=1 --nocapture bench_capture_backends` | p50/p95 en ms. Pantalla de 1920×1080: GDI 23,37/26,21; `Desktop::capture` 9,11/10,22; Desktop Duplication sin `DwmFlush` 4,43/5,98. Región de 64×64: GDI 4,52/5,84; `Desktop::capture` 4,76/7,13; sin `DwmFlush` 0,60/1,52. Un `DwmFlush`: 1,97/3,48. Ventana de 64×64: WGC 103,63/138,66; PrintWindow 4,76/7,88; `Desktop::capture_window` 142,17/428,60. Duplicación y dispositivo nuevos: 241–285 de p50. Tabla completa en [benchmarks](benchmarks.md#4-captura-de-pantalla-en-windows-g2) | Agente de captura (G2) |
| E-039 | 2026-12-18 00:14–00:15 | M1 | Script de comprobación fuera del repositorio, con la clave de Gemini de la persona leída de una variable de entorno (no se escribe en disco ni en registros): `models.list` y un turno de texto en vivo por modelo (`BidiGenerateContent` por WebSocket, clave en la cabecera `x-goog-api-key`, nunca en la URL) | `models.list`: HTTP 200, 73 modelos, 12 con modo en vivo. `gemini-3.8-live`: `setupComplete` en 656 ms; primer audio 625 ms después del turno; 72 963 bytes de PCM a 24 kHz; transcripción «Hola, funciono.». `gemini-4-live`: `setupComplete` en 734 ms; primer audio a los 500 ms; 60 483 bytes; la misma transcripción. El servicio acepta el `setup` de la [ADR-0013](adr/0013-modo-en-vivo.md) (salida de audio, instrucciones, herramientas, transcripción de entrada y salida, compresión por ventana deslizante). Envía además `sessionResumptionUpdate` sin pedirlo y mensajes `{}` vacíos. `gemini-3.5-transcribe-live` cierra con 1007 porque no admite salida de audio. Prueba la cuenta y el formato, no Aeris: el adaptador aún no existe | Sesión de voz |
| E-040 | 2026-12-18 07:41–09:14 | M1 | `cargo test -p aeris-host`; `cargo clippy -p aeris-host --all-targets -- -D warnings`; `rustfmt --edition 2024 --check` de `native/aeris-host` | Parada del host corregida. (1) Si varios hosts usan el mismo adaptador, solo el último que arrancó quita al parar el receptor de eventos, los atajos, el monitor de entrada y la voz. `release_all` se ejecuta siempre. (2) El supervisor ya no espera a que conecte el motor (hasta 20 s) ni a que arranque su proceso (hasta 90 s) si llega la parada, y cierra el proceso que aún arranca. Antes del cambio fallaban las 3 pruebas nuevas de `shared_desktop`: atajos de un host parado seguían registrados; el host viejo dejaba sin monitor a su sucesor (`["monitor false","stop speaking"]`); «shutdown waited 9.6918822s». Después **pasan**: 15 unitarias (2 nuevas de propiedad), 9 de `host_link`, 1 de arranque (1 ignorada) y las 3 de `shared_desktop` en 0,32 s. Clippy y formato limpios | Sesión de voz |
| E-041 | 2026-12-18 07:30–07:35 | M1 | Integración de la ronda 2 de la shell y la UI, verificada en un worktree aislado (`HEAD` 33c9f03 más los 50 archivos de la ronda) con `target-wave2`: `pnpm -C desktop typecheck`, `test` y `build`; `cargo fmt --all -- --check`; `cargo clippy --locked --workspace --all-targets -- -D warnings`; `cargo test --locked --workspace`; `python scripts/brand_audit.py`. Después se copiaron al árbol real, comprobando antes que cada archivo seguía igual que en la base de la ronda | typecheck exit 0; vitest 13 archivos, **205 passed**; build correcto. fmt exit 0; clippy exit 0 **sin avisos** (desaparece `unused workspace dependency`). aeris-desktop **112 passed**; aeris-host 13 + 9 (`host_link`) + 1 (`engine_e2e`, 1 ignorada); aeris-platform 42; aeris-platform-macos 40; aeris-platform-windows 38 (22 ignoradas); aeris-protocol 9 + 5 de contrato; aeris-testbed 9 ignoradas. Marca OK. Copia: 50 archivos idénticos (`cmp`) | Coordinador |
| E-042 | 2026-12-18 00:15–00:21 | GitHub Actions (`windows-latest`, `macos-latest`, `ubuntu-latest`) | Workflow `CI` (ejecución 50190603802) disparado por el push de 33c9f03 a `main`; resultados leídos con `gh run view` | Windows: Rust ✅ (00:15–00:21), motor ✅, frontend ✅. macOS: motor ✅, frontend ✅, **Rust falla** (00:15–00:17; causa sin investigar). Marca y pruebas de scripts (Ubuntu) ✅ | Coordinador |
| E-043 | 2026-12-18 07:42–07:44 | M1 | `cargo test --locked -p aeris-testbed -- --ignored --test-threads=1`, en el worktree de E-041 (el código nativo es el de 33c9f03). La persona aceptó no tocar el equipo durante la prueba | **9 passed** en 11,26 s. Incluye `real_input_clicks_types_scrolls_and_drags` (clic, Unicode, teclas, rueda, arrastre, `release_all`) e `input_monitor_arms_and_ignores_aeris_input`, que en E-006 fallaron porque se usaba el equipo | Coordinador |
| E-044 | 2026-12-18 09:18–09:43 | M1 | `. scripts/dev-env.sh`; en `engine/`, con `uv run --offline --no-sync`: cierre de `uv.lock` con los marcadores de Windows x86_64 y macOS arm64/x86_64 (CPython 3.12), licencias con `importlib.metadata` (`License-Expression`, luego `License`, luego clasificadores) y lectura de `desktop/src-tauri/binaries/aeris-engine-x86_64-pc-windows-msvc.exe` con `CArchiveReader` de PyInstaller (venv de build, solo lectura); `grep -a` de cadenas de versión en las extensiones nativas; `python scripts/brand_audit.py` | Cierre: 42 paquetes en Windows y 40 en macOS; versiones instaladas = lock (48/48). Ejecutable del 2026-12-17 (29 853 943 bytes; 201 entradas, 1312 módulos): 41 de 42 (falta `PyJWT`) más `setuptools` 84.2.1 y `packaging` 26.4 (los arrastra `cffi`). Licencias de los 44 en Windows: MIT 22, BSD-3-Clause 13, Apache-2.0 2, Apache-2.0 OR BSD-3-Clause 1, Apache-2.0 OR BSD-2-Clause 1, MIT-0 1, MIT-CMU 1, MPL-2.0 1, PSF-2.0 1, `PSF` 1; ninguna desconocida. Pendientes: libaom 3.14.1 en `PIL._avif`, crates de Rust enlazados, SQLite/liblzma, UCRT y macOS. `brand audit: OK (404 text files scanned)` | Coordinador (subagente de avisos) |
| E-045 | 2026-12-18 07:45–07:52 | GitHub Actions (`windows-latest`, `macos-latest`, `ubuntu-latest`) | Workflow `CI` (ejecución 50250768437) disparado por el push de 04f99ec a `main`; resultados y registros leídos con `gh run view` y `gh api .../jobs/<id>/logs` | Los 7 trabajos en verde. Rust en macOS (trabajo 154985306574): `cargo clippy --workspace --all-targets --locked -- -D warnings` pasa y `cargo test --workspace --locked` da 237 superadas, 0 fallos y 1 ignorada (la e2e con motor real, ignorada a propósito). Causa del fallo de E-042: 14 errores `dead_code` en `aeris-desktop`, porque en 33c9f03 el arranque del host solo existía con `#[cfg(windows)]`; 04f99ec conecta el host de macOS. Quedan 2 avisos no fatales de dependencias sin usar en macOS: `tracing` (`aeris-platform-windows`) y `serde_json` (`aeris-testbed`) | Coordinador |
| E-046 | 2026-12-18 10:08–10:13 | M1 | Contenido exacto del commit (el trabajo del enmascarado de contraseñas, apartado): `cargo build --locked --workspace`; `cargo test --locked -p aeris-host -p aeris-protocol`; `cargo test --locked -p aeris-desktop --lib`; `cargo clippy --locked --workspace --all-targets -- -D warnings`; `cargo fmt --all -- --check`; en `engine/`, con `uv run --offline --no-sync`: `pytest`, `ruff check .`, `ruff format --check .`, `mypy src`; `python scripts/brand_audit.py` | Voz con solo una clave de Gemini. Antes, `voice.start` fallaba con una traza («deepgram: no Deepgram API key configured») si el reconocedor elegido no tenía clave. Ahora `voice/recognizers.py` elige uno que pueda funcionar: el elegido; si es de la nube y no puede, el proveedor del modelo principal (Gemini u OpenAI) y después Whisper local; una elección local nunca pasa a la nube. Nuevo transcriptor de Gemini (`generateContent` con el audio en línea, modelo `gemini-3.5-transcribe` y, si no está, un modelo general; clave en `x-goog-api-key`). `voice.start` devuelve `stt`; sin reconocedor responde `-32008` con `data.reason = "stt_unconfigured"`, sin traza. El host pasa ese motivo a la UI (`HostError::Rpc.reason`, `BridgeError.rpc_reason`) y añade los suyos (`microphone_unavailable`, `stopped`). Un 400 «API key not valid» de Gemini cuenta como error de clave. Antes del cambio fallaban 9 pruebas de `test_voice.py`. Después **pasan**: motor 299 (2 deseleccionadas por marcador); host 16 unitarias, 9 `host_link`, 3 `shared_desktop`, 2 `voice_errors`, 1 de arranque (1 ignorada); protocolo 14; shell 112. Clippy, formato, ruff, mypy y marca limpios. Sin la API real: falta que la persona lo pruebe con su clave | Sesión de voz |

## Seguimiento por fase

### Fase 1 — Análisis e ingeniería inversa

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F1.1 | Análisis de ingeniería inversa | Existe **fuera** del repositorio (`../Aeris-research/`), según la regla de identidad | ✅ | E-013 |
| F1.2 | Ningún nombre ni contenido del análisis dentro del repositorio | `brand_audit.py` sale con 0 | ✅ | E-014 |

### Fase 2 — Arquitectura y contratos entre componentes

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F2.1 | Schema JSON 2020-12 + ejemplos (`protocol/`) | Los ejemplos validan en Python y en Rust | ✅ | E-001 (`test_protocol_contract`), E-004 (`contract`) |
| F2.2 | Vectores HMAC compartidos | Las mismas pruebas de cliente y de motor en Python y Rust | ✅ | E-001, E-004 |
| F2.3 | `aeris-protocol` (tipos, auth, `methods.rs`) | `cargo test` + clippy limpio | ✅ | E-004, E-005 |
| F2.4 | Traits neutrales de plataforma (`aeris-platform/src/desktop.rs`) | Compilan y los usa el adaptador Windows | ✅ | E-004 |
| F2.5 | Contrato UI ↔ shell ↔ host (`docs/ui-bridge.md`) | Documento publicado; lista `UI_FORWARDABLE` en `methods.rs` | ✅ documento · ✅ implementado en la shell y la UI, con pruebas en Windows · 🟡 la parte de macOS sin compilar en un Mac | E-041 |
| F2.6 | ADR 0001–0010, arquitectura, protocolo, seguridad, matriz, hoja de ruta, progreso | Derivados del código, con referencias a archivos; auditoría de marca OK | ✅ | E-014 |
| F2.7 | Entorno fuera de OneDrive (`scripts/dev-env.ps1`, `dev-env.sh`) | Variables y *junction* correctas | ✅ | E-001, E-004, E-017 |

### Fase 3 — Núcleo compartido de Aeris

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F3.1 | WebSocket loopback; rechazo de `Origin`, `Host` y ruta | `test_server_auth.py` | ✅ | E-001 |
| F3.2 | Handshake HMAC mutuo, roles, limitación de intentos, cierre 1008 | `test_server_auth.py` | ✅ | E-001 |
| F3.3 | Par JSON-RPC con validación de entrada y salida, máximo de peticiones en curso, media `AM` | `test_protocol_contract.py` | ✅ | E-001 |
| F3.4 | CLI y sidecar: token por stdin, `AERIS_READY`, salida al cerrar stdin, rechazo de token incorrecto, `control.json` | `test_cli_mcp.py` (proceso real) | ✅ | E-001 |
| F3.5 | Safety Engine: reglas, niveles de riesgo y decisiones | `test_safety.py` | ✅ | E-001 |
| F3.6 | Detección de inyección y texto no confiable | `test_safety.py` | ✅ | E-001 |
| F3.7 | Fallo cerrado del Safety Engine: la acción se bloquea (`safety_error`) | `test_safety.py::test_fail_closed` | ✅ | E-001 |
| F3.8 | **Brecha G1:** suspender la ejecución si falla el sistema de seguridad | La tarea queda suspendida tras un `safety_error` | ✅ | E-016 |
| F3.9 | Historial SQLite redactado, poda, `history.clear` | `test_handlers.py`, `test_units.py` | ✅ | E-001 |
| F3.10 | Telemetría en memoria (p50/p95, CPU, RSS) | Pruebas del motor | ✅ | E-001 |
| F3.11 | Configuración TOML validada y rutas por SO | `test_handlers.py` (*roundtrip*), `test_cli_mcp.py` | ✅ Windows | E-001 |
| F3.12 | Los secretos nunca salen del motor | `test_handlers.py::test_secrets_never_leave_the_engine` | ✅ | E-001 |
| F3.13 | Secretos en el Credential Manager real | Guardar, leer y borrar con `keyring` real | ✅ con una entrada temporal propia (`Aeris-test-…`), nunca las claves del usuario | E-021 |
| F3.14 | Lógica compartida del host: `policy.rs`, `elements.rs`, `pixels.rs`, `settle.rs`, `keys.rs`, `InterruptState` | `cargo test -p aeris-platform` | ✅ | E-004 |

### Fase 4 — Captura de pantalla y accesibilidad en Windows

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F4.1 | Captura GDI `BitBlt` y `PrintWindow` | E2E | ✅ | E-006 |
| F4.2 | **Brecha G2:** Windows Graphics Capture + Direct3D 11 + Desktop Duplication | Implementado + E2E + benchmark | ✅ M1 con un monitor (pruebas en el escritorio real; el testbed no se ejecutó) · 🟡 varios monitores, rotación, GPU híbrida, escritorio seguro, 60 Hz | E-037, E-038 |
| F4.3 | Exclusión de captura (`WDA_EXCLUDEFROMCAPTURE`) | E2E | ✅ | E-006 |
| F4.4 | Monitores, áreas de trabajo, DPI *per-monitor v2*, aviso de cambio de pantallas | Prueba específica con varios monitores o DPI mixto | 🟡 | — |
| F4.5 | Snapshot UIA, con el campo de contraseña oculto | E2E | ✅ | E-006 |
| F4.6 | Revalidación: elemento obsoleto o ventana cerrada → `stale` | E2E | ✅ | E-006 |
| F4.7 | Listado de ventanas y `window_at` | E2E | ✅ | E-006 |
| F4.8 | Percepción en `aeris-host`: frames y `settle` (`src/perception.rs`) | Pruebas del host contra el motor | ⏳ en curso | — |

### Fase 5 — Ejecución segura de acciones en Windows

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F5.1 | Invoke, Toggle, SetValue y `WM_CHAR` en segundo plano | E2E sin mover el ratón | ✅ | E-006 |
| F5.2 | Select, Expand, Collapse | E2E | 🟡 | — |
| F5.3 | Rechazos reales: contraseña, obsoleto, `open_app` con rutas, URLs o argumentos | E2E | ✅ | E-006 |
| F5.4 | Cerrar una ventana → `stale` | E2E | ✅ | E-006 |
| F5.5 | Activar, minimizar, maximizar, restaurar | E2E | 🟡 | — |
| F5.6 | `open_app` por comando y por nombre del menú Inicio | E2E + unit | ✅ | E-006, E-007 |
| F5.7 | `open_url` (`http`, `https`, `mailto`) | E2E | 🟡 | — |
| F5.8 | Hotkeys globales: registro, disparo, conflicto | E2E | ✅ | E-006 |
| F5.9 | Entrada real con `SendInput`: clic, Unicode, teclas, rueda, arrastre, `release_all` | E2E con el escritorio inactivo | ✅ con el escritorio inactivo | E-006 (falló por uso del equipo), E-043 |
| F5.10 | Monitor de entrada: ganchos LL que ignoran el input propio | E2E con el escritorio inactivo | ✅ | E-006, E-007, E-043 |
| F5.11 | Toma de control física y Esc×2 físico | Sesión manual registrada | 🟡 · ⛔ B4 | — |
| F5.12 | Integridad del proceso (UIPI) | Unit con consultas reales | ✅ | E-007 |
| F5.13 | `aeris-host`: sidecar (token por stdin, `AERIS_READY`, reinicio con backoff; `src/sidecar.rs`) | Pruebas del host con el motor real | ⏳ en curso | — |
| F5.14 | `aeris-host`: cliente del protocolo (`src/link.rs`) | Handshake y verificación de la prueba del motor | ⏳ en curso | — |
| F5.15 | `aeris-host`: ejecutor seguro con invariantes y revalidación de 24 px (`src/executor.rs`) | Pruebas + E2E sobre el testbed | ⏳ en curso | — |
| F5.16 | clippy limpio | `cargo clippy --workspace --all-targets -- -D warnings` | ✅ (reporte) | E-005 |

### Fase 6 — Integración con inteligencia artificial

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F6.1 | Adaptadores OpenAI, Anthropic, Gemini, OpenRouter, Ollama, LM Studio, compatible y mock | `test_providers_wire.py` (HTTP simulado) | ✅ simulado | E-001 |
| F6.2 | Runner: ciclo, límites, pausa y reanudación, interrupciones | `test_orchestrator.py` | ✅ simulado · 🟡 estabilidad bajo carga total pendiente (F11.2) | E-001, E-008 |
| F6.3 | Parser JSON Lines en *streaming*; transiciones y encadenables | `test_actions_parser.py` | ✅ | E-001 |
| F6.4 | Executor único para planner, comandos instantáneos y MCP | `test_orchestrator.py`, `test_cli_mcp.py` | ✅ | E-001 |
| F6.5 | Modos `guide`, `preview`, `background`, `control` y `plan.approve` | `test_orchestrator.py` | ✅ simulado | E-001 |
| F6.6 | Comandos instantáneos en español e inglés | Pruebas del motor | ✅ | E-001 |
| F6.7 | Ollama local con visión | Llamada real con *streaming* | ⏳ | E-009 (Ollama parado) |
| F6.8 | Tarea real con Ollama sobre el testbed | Tarea completada, registrada con fecha y modelo | ⏳ | E-009 |
| F6.9 | Proveedores en la nube reales y tarea real | Una llamada con *streaming* por proveedor | ⛔ B3 | — |

### Fase 7 — Sistema multimodal y de voz

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F7.1 | STT/TTS (formato de red), VAD, gestor de voz | `test_speech_wire.py`, `test_voice.py` | ✅ simulado | E-001 |
| F7.2 | Voz nativa SAPI: API | Lista las voces instaladas | ✅ | E-007 |
| F7.3 | Voz nativa SAPI: salida audible | Se escucha en el equipo (prueba manual registrada) | 🟡 | — |
| F7.4 | Audio del host: micrófono (WASAPI, `audio_in`) | Graba del micrófono real a la tasa pedida; consentimiento, parada, parada de emergencia y desconexión cierran el dispositivo | ✅ Windows | E-028, E-030 |
| F7.7 | Audio del host: reproducción de voz en streaming (WASAPI, `audio_out`) | Suena al ritmo real del dispositivo; `audio.stop`, la parada de emergencia y una voz nueva cortan al instante; frames tardíos descartados | ✅ Windows (con silencio digital) | E-029, E-030 |
| F7.8 | Voz en streaming audible | Una persona oye una respuesta TTS en el altavoz (`AERIS_AUDIBLE_TEST=1` en `tests/speaker.rs` reproduce un tono sin claves) | 🟡 sin escuchar; la TTS en la nube depende de B3 | — |
| F7.9 | Barge-in e interrupciones cortan la voz aunque ya terminó de enviarse, también la nativa | `test_voice.py` | ✅ simulado | E-031 |
| F7.5 | STT/TTS reales en la nube | Transcripción y síntesis reales | ⛔ B3 | — |
| F7.6 | Whisper local (`faster-whisper`, extra `local-stt`) | Transcripción local | ⏳ el extra no está instalado en el venv | — |
| F7.10 | Reconocedor que puede funcionar: respaldo al proveedor del modelo principal o a Whisper local; transcripción con Gemini; error tipado sin reconocedor | `test_voice.py`, `test_speech_wire.py`, `voice_errors.rs` | ✅ simulado · 🟡 sin la API real de Gemini (la persona lo probará con su clave) | E-046 |

### Fase 8 — Interfaz gráfica de Aeris

Trabajo en curso de otros agentes. No se adelantan resultados.

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F8.1 | Frontend React/TS (`main`, `assistant`, `overlay`) | `pnpm typecheck` y `pnpm test` | ✅ typecheck, 205 pruebas y build · 🟡 sin probar dentro de la app real (ventanas transparentes, arrastre, overlay con varios DPI) | E-025, E-041 |
| F8.2 | Shell Tauri (`desktop/src-tauri`) según `docs/ui-bridge.md` | `cargo build` + la app arranca | ✅ compila, 112 pruebas, arranca y enlaza con el motor · 🟡 sin probar con interacción (diálogos, tray, push-to-talk, salida ordenada, bundle release) | E-026, E-041 |
| F8.3 | API del host para el shell (`aeris-host/src/api.rs`, `core.rs`, `UiBridge`) | Contrato de `docs/ui-bridge.md` | ⏳ | — |
| F8.4 | Ventanas webview excluidas de la captura | E2E o prueba manual con captura | ✅ afinidad `WDA_EXCLUDEFROMCAPTURE` (0x11) comprobada en `main`, `assistant` y `overlay-0` · 🟡 sin captura de prueba sobre la webview | E-026 |
| F8.5 | Confirmación y concesión de Control por una persona en la UI real; parada de emergencia | Prueba manual registrada | ⏳ | — |
| F8.6 | Consentimiento e indicador visible de captura y micrófono | Prueba manual registrada | ⏳ | — |

### Fase 9 — Integración completa con macOS

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F9.1 | `aeris-platform-macos` con `objc2` | Crate en el workspace | 🟡 en `members`; `MacDesktop` implementa los 29 métodos de `Desktop` (ScreenCaptureKit, AX, CGEvent, event tap de solo escucha, Carbon para atajos, AVSpeechSynthesizer). Compila, pero no se ha ejecutado | E-024 |
| F9.2 | Compilación cruzada (`aarch64-apple-darwin`, `x86_64-apple-darwin`) | Sin errores ni avisos | ✅ `check` y `clippy -D warnings` limpios en ambos destinos (el enlazado real será en el job macOS del CI) | E-024 |
| F9.3 | Verificación funcional en un Mac | Captura, AX, acciones, toma de control, exclusión, voz | ⛔ B1 | — |
| F9.4 | Shell de escritorio con `MacDesktop` (`start_with_desktop`) | `aeris-desktop` compila para macOS con el adaptador | 🟡 implementado: el shell arranca el host con `MacDesktop` (`start_with_desktop`) y lleva `Entitlements.plist` · sin compilar para macOS: la compilación cruzada se para en `objc2-exception-helper`, que necesita el `cc` de Apple (B1) | E-041 |
| F9.5 | Permisos de macOS en la UI (`docs/ui-bridge.md` §3.1) e `Info.plist`/entitlements (micrófono) | Bienvenida y Ajustes muestran y piden los tres permisos | 🟡 implementado en la shell (`privacy.rs`) y la UI (bienvenida y Ajustes), con pruebas en Windows · sin compilar ni probar en un Mac (B1) | E-041 |

### Fase 10 — MCP y funcionalidades avanzadas

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F10.1 | Servidor MCP stdio (rol `control`) con las mismas reglas de seguridad | `test_cli_mcp.py` (`test_mcp_bridge_uses_the_same_rules`, `test_mcp_bridge_without_engine`) | ✅ | E-001 |
| F10.2 | Captura y acciones para clientes externos desactivadas por defecto (`mcp_allow_capture`, `mcp_allow_actions`); clientes `control` solo ven sus propias tareas; el host filtra la ventana activa | `test_control_client_rules`, `test_mcp_bridge_uses_the_same_rules` (motor) y `perception::tests::the_engine_sees_no_own_window_and_no_excluded_details` (host) pasan; los métodos solo-host rechazan a `control` en la capa RPC, el despachador y el propio handler | ✅ | E-015, E-023 |
| F10.3 | Sesión con un cliente MCP real contra el motor en marcha | Sesión registrada | ⏳ | — |

### Fase 11 — Pruebas, optimización y corrección de errores

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F11.1 | Benchmarks reproducibles | `docs/benchmarks.md` con fecha y máquina | 🟡 parcial: motor y sidecar (E-018) y captura de pantalla (E-038) medidos con el equipo cargado; falta repetir con el equipo libre y medir STT, TTFT real y recursos del host | E-018, E-038, `docs/benchmarks.md` |
| F11.2 | Estabilizar `test_orchestrator.py` bajo carga | La suite pasa con la CPU ocupada (por ejemplo, con una compilación en paralelo) | 🟡 corregido: `wait_task` (`tests/conftest.py`) espera el último `agent.status` de la tarea en cada host (`FakeHost.saw_end_of`); la sesión del núcleo la vio pasar con Cargo compilando en paralelo; falta repetirla con la CPU al máximo | E-008 |
| F11.3 | Cobertura de piezas críticas | `util/logsetup.py` (instala el filtro de redacción) > 0 %; `util/redact.py` ≥ 80 % | ✅ `logsetup.py` 100 %, `redact.py` 88 % (total 85 %) | E-001, E-022 |
| F11.4 | Marcadores `live_ollama` y `windows_e2e` | Usados por pruebas reales o eliminados de `engine/pyproject.toml` | ✅ usados por `engine/tests/test_live.py`; deseleccionados por defecto (`addopts`), se corren con `-m windows_e2e` o `-m live_ollama` (Ollama: omitida, sin servidor local) | E-021 |
| F11.5 | Dependencias del workspace sin usar | Sin avisos de Cargo | ✅ clippy del workspace sin avisos: `aeris-desktop` ya usa `aeris-platform-macos` | E-004, E-041 |

### Fase 12 — Instaladores y preparación para producción

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F12.1 | Build del motor con PyInstaller onefile | El ejecutable pasa `aeris-engine version` | ✅ (y pasa el E2E del host) | E-017, E-018, E-019 |
| F12.2 | `externalBin` solo en `desktop/src-tauri/tauri.release.conf.json` | `cargo build --workspace` funciona sin el binario y la release lo incluye | ⏳ | — |
| F12.3 | CI: Rust, Python, frontend y `brand_audit.py` | Workflows en verde | ✅ en GitHub Actions, en Windows y macOS: Rust (clippy con `-D warnings` y pruebas), motor, frontend y marca, todo en verde con 04f99ec | E-020, E-042, E-045 |
| F12.4 | Instaladores MSI/NSIS (Windows) y DMG (macOS) | Instala y arranca en una máquina limpia | ⏳ · ⛔ DMG (B1) | — |
| F12.5 | Firma de código | Instalador firmado | ⛔ B2 | — |
| F12.6 | `THIRD_PARTY_NOTICES.md` | Dependencias directas de Rust, Python y frontend con licencia y versión | ✅ Rust (465 crates del `Cargo.lock`, con Tauri y objc2), frontend (dependencias de ejecución) y Python en Windows (44 paquetes del motor: cierre de `uv.lock` contrastado con el ejecutable real; CPython 3.12.10 y bootloader de PyInstaller con su excepción) · 🟡 Python en macOS (sin ejecutable), licencia de libaom en `PIL._avif`, crates de Rust de `pydantic_core`, `rpds-py` y `cryptography`, SQLite y liblzma del runtime, términos de la UCRT · ⏳ textos completos dentro de los instaladores | E-027, E-044 |
| F12.7 | Licencia del proyecto | `LICENSE` en la raíz y el mismo SPDX en Cargo, `pyproject.toml` y `package.json` | ✅ MIT, © 2026 Aeris contributors · ⏳ incluir `LICENSE` en los instaladores | E-027 |
