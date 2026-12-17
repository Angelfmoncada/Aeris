# Progreso de Aeris

**Última actualización:** 2026-12-17. Agente de documentación: reorganización según las fases
oficiales (especificación §19). Evidencias E-001 a E-014.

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
| 2. Arquitectura y contratos entre componentes | ✅ · ⏳ scripts de entorno | Reporte del agente de scripts sobre `dev-env.*` |
| 3. Núcleo compartido de Aeris | ✅ · ⏳ brecha G1 · 🟡 almacén de secretos real | Suspender la ejecución ante un fallo del sistema de seguridad (G1) |
| 4. Captura de pantalla y accesibilidad en Windows | ✅ GDI/PrintWindow/UIA · ⏳ brecha G2 · ⏳ percepción del host | WGC + Direct3D 11 + Desktop Duplication (G2) |
| 5. Ejecución segura de acciones en Windows | ✅ mayoría E2E · 🟡 entrada real · ⏳ ejecutor del host | Repetir los E2E de entrada con el escritorio inactivo |
| 6. Integración con inteligencia artificial | ✅ simulado · ⏳ Ollama · ⛔ nube | Tarea real con Ollama sobre el testbed |
| 7. Sistema multimodal y de voz | ✅ formato de red · 🟡 audible · ⏳ audio del host · ⛔ nube | Audio del host y voz audible verificada |
| 8. Interfaz gráfica de Aeris | ⏳ en curso | App Tauri que arranca y conecta con el motor |
| 9. Integración completa con macOS | ⏳ adaptador · ⛔ hardware | Compilación cruzada limpia |
| 10. MCP y funcionalidades avanzadas | ✅ pruebas del motor · ⏳ cliente real | Sesión con un cliente MCP real |
| 11. Pruebas, optimización y corrección de errores | ⏳ · 🟡 inestabilidad conocida | `docs/benchmarks.md` + estabilizar E-008 |
| 12. Instaladores y preparación para producción | ⏳ · ⛔ firma | Build del sidecar y workflows de CI |

## Bloqueos

| Id | Bloqueo | Impacto | Qué lo desbloquea |
|---|---|---|---|
| ⛔ B1 | **No hay Mac** para verificar macOS | Todo lo funcional de macOS queda sin verificar: captura, AX, CGEvent, *event taps*, permisos TCC, voz y DMG | Acceso a un Mac (Apple Silicon y, a ser posible, Intel) |
| ⛔ B2 | **No hay certificados de firma** (Authenticode; Apple Developer ID + notarización) | Instaladores sin firmar: avisos de SmartScreen y Gatekeeper, y falsos positivos de antivirus con el ejecutable de PyInstaller | Comprar o emitir los certificados, y una cuenta de Apple Developer |
| ⛔ B3 | **No hay claves de API en la nube.** Solo hay un proveedor local (Ollama) | No se pueden verificar con servicios reales OpenAI, Anthropic, Gemini, OpenRouter, Deepgram, ElevenLabs ni Cartesia | Claves de prueba con límite de gasto |
| ⛔ B4 | **La toma de control física y Esc×2 físico solo se verifican a mano.** El input sintético va marcado (`dwExtraInfo = 0xAE150001`) y se ignora por diseño | No se puede automatizar en CI | Una sesión manual guiada, registrada con fecha, máquina y resultado |

## Brechas frente a la especificación

| Id | Fase | Requisito de la especificación | Estado actual | Responsable | Estado |
|---|---|---|---|---|---|
| G1 | 3 | "Si el sistema de seguridad falla, suspende la ejecución." Un fallo **interno** del Safety Engine (excepción → `safety_error`) debe suspender la tarea | `SafetyEngine.assess` bloquea la acción (`block`, crítico, `safety_error`), y ese fallo de fallo cerrado está verificado (E-001, `test_fail_closed`). Pero el runner devuelve el bloqueo al planner y **replanifica**: la tarea no se suspende. Solo se aborta en los comandos instantáneos o tras fallos repetidos del mismo paso (`agent/runner.py`) | Sesión dueña de `engine/` (ya avisada) | ⏳ |
| G2 | 4 | Captura con **Windows Graphics Capture + Direct3D 11 + Desktop Duplication** | Solo existen GDI `BitBlt` y `PrintWindow` (`native/aeris-platform-windows/src/win/capture.rs`). Ver [ADR-0004](adr/0004-captura-y-accesibilidad-windows.md) | Sesión dueña de `native/*` | ⏳ |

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
| F2.5 | Contrato UI ↔ shell ↔ host (`docs/ui-bridge.md`) | Documento publicado; lista `UI_FORWARDABLE` en `methods.rs` | ✅ documento · ⏳ implementación (Fase 8) | — |
| F2.6 | ADR 0001–0010, arquitectura, protocolo, seguridad, matriz, hoja de ruta, progreso | Derivados del código, con referencias a archivos; auditoría de marca OK | ✅ | E-014 |
| F2.7 | Entorno fuera de OneDrive (`scripts/dev-env.ps1`, `dev-env.sh`) | Variables y *junction* correctas | ✅ venv y `target` en uso (E-001, E-004) · ⏳ scripts: agente de scripts (la *junction* ya existe en M1) | E-001, E-004 |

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
| F3.8 | **Brecha G1:** suspender la ejecución si falla el sistema de seguridad | La tarea queda suspendida tras un `safety_error` | ⏳ sesión dueña de `engine/` | — |
| F3.9 | Historial SQLite redactado, poda, `history.clear` | `test_handlers.py`, `test_units.py` | ✅ | E-001 |
| F3.10 | Telemetría en memoria (p50/p95, CPU, RSS) | Pruebas del motor | ✅ | E-001 |
| F3.11 | Configuración TOML validada y rutas por SO | `test_handlers.py` (*roundtrip*), `test_cli_mcp.py` | ✅ Windows | E-001 |
| F3.12 | Los secretos nunca salen del motor | `test_handlers.py::test_secrets_never_leave_the_engine` | ✅ | E-001 |
| F3.13 | Secretos en el Credential Manager real | Guardar, leer y borrar con `keyring` real | 🟡 las pruebas usan `use_keyring=False` | — |
| F3.14 | Lógica compartida del host: `policy.rs`, `elements.rs`, `pixels.rs`, `settle.rs`, `keys.rs`, `InterruptState` | `cargo test -p aeris-platform` | ✅ | E-004 |

### Fase 4 — Captura de pantalla y accesibilidad en Windows

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F4.1 | Captura GDI `BitBlt` y `PrintWindow` | E2E | ✅ | E-006 |
| F4.2 | **Brecha G2:** Windows Graphics Capture + Direct3D 11 + Desktop Duplication | Implementado + E2E + benchmark | ⏳ sesión dueña de `native/*`; no existe en el código | — |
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
| F5.9 | Entrada real con `SendInput`: clic, Unicode, teclas, rueda, arrastre, `release_all` | E2E con el escritorio inactivo | 🟡 repetir | E-006 (falló por uso del equipo) |
| F5.10 | Monitor de entrada: ganchos LL que ignoran el input propio | E2E con el escritorio inactivo | 🟡 repetir · lógica ✅ | E-006, E-007 |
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
| F6.2 | Runner: ciclo, límites, pausa y reanudación, interrupciones | `test_orchestrator.py` | ✅ simulado · 🟡 inestable bajo carga (F11.2) | E-001, E-008 |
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
| F7.4 | Audio del host: micrófono y reproducción | Pruebas del host | ⏳ en curso; aún sin dependencia de audio | — |
| F7.5 | STT/TTS reales en la nube | Transcripción y síntesis reales | ⛔ B3 | — |
| F7.6 | Whisper local (`faster-whisper`, extra `local-stt`) | Transcripción local | ⏳ el extra no está instalado en el venv | — |

### Fase 8 — Interfaz gráfica de Aeris

Trabajo en curso de otros agentes. No se adelantan resultados.

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F8.1 | Frontend React/TS (`main`, `assistant`, `overlay`) | `pnpm typecheck` y `pnpm test` | ⏳ | — |
| F8.2 | Shell Tauri (`desktop/src-tauri`) según `docs/ui-bridge.md` | `cargo build` + la app arranca | ⏳ | — |
| F8.3 | API del host para el shell (`aeris-host/src/api.rs`, `core.rs`, `UiBridge`) | Contrato de `docs/ui-bridge.md` | ⏳ | — |
| F8.4 | Ventanas webview excluidas de la captura | E2E o prueba manual con captura | ⏳ | — |
| F8.5 | Confirmación y concesión de Control por una persona en la UI real; parada de emergencia | Prueba manual registrada | ⏳ | — |
| F8.6 | Consentimiento e indicador visible de captura y micrófono | Prueba manual registrada | ⏳ | — |

### Fase 9 — Integración completa con macOS

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F9.1 | `aeris-platform-macos` con `objc2` | Crate en el workspace | ⏳ otro agente; aún no está en `members` | — |
| F9.2 | Compilación cruzada (`aarch64-apple-darwin`, `x86_64-apple-darwin`) | Sin errores ni avisos | ⏳ | — |
| F9.3 | Verificación funcional en un Mac | Captura, AX, acciones, toma de control, exclusión, voz | ⛔ B1 | — |

### Fase 10 — MCP y funcionalidades avanzadas

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F10.1 | Servidor MCP stdio (rol `control`) con las mismas reglas de seguridad | `test_cli_mcp.py` (`test_mcp_bridge_uses_the_same_rules`, `test_mcp_bridge_without_engine`) | ✅ | E-001 |
| F10.2 | Captura y acciones para clientes externos desactivadas por defecto (`mcp_allow_capture`, `mcp_allow_actions`) | Comprobación en `server/handlers.py` → `-32002` | 🟡 implementado; sin prueba específica identificada | — |
| F10.3 | Sesión con un cliente MCP real contra el motor en marcha | Sesión registrada | ⏳ | — |

### Fase 11 — Pruebas, optimización y corrección de errores

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F11.1 | Benchmarks reproducibles | `docs/benchmarks.md` con fecha y máquina | ⏳ agente de scripts | — |
| F11.2 | Estabilizar `test_orchestrator.py` bajo carga | La suite pasa con la CPU ocupada (por ejemplo, con una compilación en paralelo) | 🟡 inestable | E-008 |
| F11.3 | Cobertura de piezas críticas | `util/logsetup.py` (instala el filtro de redacción) > 0 %; `util/redact.py` ≥ 80 % | ⏳ hoy 0 % y 74 % | E-001 |
| F11.4 | Marcadores `live_ollama` y `windows_e2e` | Usados por pruebas reales o eliminados de `engine/pyproject.toml` | ⏳ declarados sin uso | — |
| F11.5 | Dependencias del workspace sin usar | Sin avisos de Cargo | ⏳ | E-004 |

### Fase 12 — Instaladores y preparación para producción

| Id | Tarea | Criterio de aceptación | Estado | Evidencia |
|---|---|---|---|---|
| F12.1 | Build del motor con PyInstaller onefile | El ejecutable pasa `aeris-engine version` | ⏳ agente de scripts | — |
| F12.2 | `externalBin` solo en `desktop/src-tauri/tauri.release.conf.json` | `cargo build --workspace` funciona sin el binario y la release lo incluye | ⏳ | — |
| F12.3 | CI: Rust, Python, frontend y `brand_audit.py` | Workflows en verde | ⏳ `.github/workflows/` aún vacío | — |
| F12.4 | Instaladores MSI/NSIS (Windows) y DMG (macOS) | Instala y arranca en una máquina limpia | ⏳ · ⛔ DMG (B1) | — |
| F12.5 | Firma de código | Instalador firmado | ⛔ B2 | — |
| F12.6 | `THIRD_PARTY_NOTICES.md` | Dependencias directas de Rust, Python y frontend con licencia y versión | 🟡 Rust y Python listadas · ⏳ frontend | — |
