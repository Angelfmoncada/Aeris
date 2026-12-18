# Hoja de ruta de Aeris (fases 1–12)

Las 12 fases, su orden y sus nombres son los de la **especificación del usuario (§19)**. Este
documento fija **qué** entra en cada fase y **cuándo** se da por terminada.

El estado detallado, con evidencias, vive en [`docs/PROGRESS.md`](PROGRESS.md), que es la única
fuente de verdad sobre el avance.

Leyenda: ✅ verificado en el SO con evidencia · 🟡 implementado sin verificar · ⏳ pendiente o en
curso · ⛔ bloqueo real.

## Reglas comunes a todas las fases

- **Implementación ejecutable.** Regla del usuario: "Mantén una implementación ejecutable al
  finalizar cada fase". Ninguna fase se cierra si deja el proyecto sin compilar o sin arrancar.
- **Verificación en el SO.** Una fase solo es ✅ cuando **todos** sus criterios de salida están
  verificados en el SO correspondiente, con evidencia registrada en `PROGRESS.md`.
- **Auditoría de marca.** `python scripts/brand_audit.py` tiene que pasar.
- **Brechas.** Los requisitos de la especificación que aún faltan se registran como brecha ⏳ en
  su fase, con su responsable. Nunca se marcan como hechos.

## Resumen

| Fase | Nombre | Estado (2026-12-17) |
|---|---|---|
| 1 | Análisis e ingeniería inversa | ✅ (análisis fuera del repositorio, por la regla de identidad) |
| 2 | Arquitectura y contratos entre componentes | ✅ contrato y documentación · ⏳ CI de la auditoría de marca y scripts de entorno |
| 3 | Núcleo compartido de Aeris | ✅ motor y lógica compartida (incluida la suspensión ante un fallo de seguridad) · 🟡 almacén de secretos real |
| 4 | Captura de pantalla y accesibilidad en Windows | ✅ GDI/PrintWindow, UIA y exclusión E2E · ✅ Desktop Duplication + WGC + Direct3D 11 con E2E y benchmark en un monitor · 🟡 varios monitores, rotación y escritorio seguro · ⏳ percepción en `aeris-host` |
| 5 | Ejecución segura de acciones en Windows | ✅ acciones en segundo plano, apps, hotkeys y rechazos E2E · 🟡 entrada real (repetir) · ⏳ ejecutor de `aeris-host` |
| 6 | Integración con inteligencia artificial | ✅ con modelos simulados · ⏳ Ollama · ⛔ nube sin claves |
| 7 | Sistema multimodal y de voz | ✅ formato de red · 🟡 voz nativa audible · ⏳ audio del host · ⛔ nube sin claves |
| 8 | Interfaz gráfica de Aeris | ⏳ en curso |
| 9 | Integración completa con macOS | ⏳ adaptador en curso · ⛔ sin Mac |
| 10 | MCP y funcionalidades avanzadas | ✅ MCP con pruebas del motor · ⏳ cliente MCP real |
| 11 | Pruebas, optimización y corrección de errores | ⏳ benchmarks · 🟡 inestabilidad corregida, falta repetir con la CPU al máximo |
| 12 | Instaladores y preparación para producción | ⏳ en curso · ⛔ sin certificados de firma |

## Fase 1 — Análisis e ingeniería inversa

**Alcance:**

- análisis de ingeniería inversa de productos de referencia;
- decisiones propias derivadas de ese análisis.

**Regla de identidad:** el análisis vive **fuera** del repositorio
(`../Aeris-research/ANALISIS-INGENIERIA-INVERSA.md`). Dentro del repositorio no se copia nada de
él: ni código, ni textos, ni imágenes, ni UI, ni nombres. Solo entran ideas reimplementadas.

**Criterios de salida:**

- el análisis existe fuera del repositorio;
- `brand_audit.py` pasa sobre todo el repositorio.

## Fase 2 — Arquitectura y contratos entre componentes

**Alcance:**

- arquitectura de procesos y decisiones registradas como ADR (`docs/adr/`);
- contrato JSON Schema 2020-12 con sus ejemplos (`protocol/`);
- tipos Rust del contrato y autenticación HMAC (`native/aeris-protocol`);
- traits neutrales de plataforma (`native/aeris-platform/src/desktop.rs`);
- puente UI ↔ shell ↔ host (`docs/ui-bridge.md`);
- documentación técnica: arquitectura, protocolo, seguridad, matriz de plataformas y progreso;
- entorno de desarrollo fuera de OneDrive ([ADR-0007](adr/0007-entorno-de-desarrollo-fuera-de-onedrive.md)).

**Criterios de salida:**

- el schema valida todos los ejemplos;
- los vectores HMAC coinciden entre Python y Rust;
- `cargo test -p aeris-protocol` y `pytest tests/test_protocol_contract.py` pasan;
- el workspace compila.

## Fase 3 — Núcleo compartido de Aeris

**Alcance:**

- **Motor: servidor y sesiones.**
  - WebSocket en loopback con handshake HMAC mutuo y roles `host` y `control`;
  - defensa de origen y limitación de intentos;
  - par JSON-RPC con validación de entrada y salida, y media binaria `AM`;
  - CLI, ciclo de vida acoplado a stdin, `AERIS_READY` y `control.json`.
- **Motor: Safety Engine.** Riesgo, inyección, alineación, confirmaciones, frecuencia y fallo
  cerrado.
- **Motor: memoria, telemetría y configuración.** Historial SQLite redactado, telemetría en
  memoria, configuración TOML y secretos en el almacén del SO.
- **Lógica compartida del host** (`native/aeris-platform`): política, revalidación, parches de
  píxeles, miniaturas, teclas prohibidas e `InterruptState`.

**Criterios de salida:**

- pruebas del motor y de `aeris-platform` en verde;
- el sidecar arranca de extremo a extremo con un token por stdin y rechaza un token incorrecto;
- si el sistema de seguridad falla, **se suspende la ejecución** (requisito de la
  especificación).

## Fase 4 — Captura de pantalla y accesibilidad en Windows

**Alcance:**

- captura de monitor y de ventana;
- exclusión de las ventanas propias de la captura;
- detección de cambios y estabilización;
- monitores y DPI;
- árbol UI Automation acotado, con campos de contraseña ocultos;
- revalidación de elementos;
- percepción en `aeris-host`: frames bajo demanda y en *streaming*, *settle*;
- app de pruebas `aeris-testbed`.

**Exigido por la especificación:** captura con **Windows Graphics Capture + Direct3D 11 +
Desktop Duplication**. Implementada el 2026-12-17, con GDI `BitBlt` y `PrintWindow` de respaldo
([ADR-0004](adr/0004-captura-y-accesibilidad-windows.md); evidencias E-037 y E-038 en
`docs/PROGRESS.md`).

**Criterios de salida:**

- E2E de captura, exclusión y UIA en verde;
- WGC + D3D11 + Desktop Duplication implementados, con E2E y benchmark;
- percepción del host probada contra el motor.

## Fase 5 — Ejecución segura de acciones en Windows

**Alcance:**

- acciones en segundo plano (patrones UIA, `WM_CHAR`);
- entrada real con `SendInput`;
- monitor de entrada (ganchos LL), toma de control física, Esc×2 y parada de emergencia;
- hotkeys globales;
- operaciones de ventana;
- `open_app` y `open_url` con sus rechazos;
- integridad UIPI;
- en `aeris-host`: supervisión del sidecar, cliente del protocolo y ejecutor seguro con
  invariantes y revalidación de 24 px.

**Criterios de salida:**

- los E2E `--ignored` del testbed pasan con el escritorio inactivo, incluida la entrada real;
- toma de control física y Esc×2 verificados a mano;
- invariantes aplicadas dentro de `aeris-host` con pruebas;
- clippy limpio.

## Fase 6 — Integración con inteligencia artificial

**Alcance:**

- **Proveedores**: OpenAI, Anthropic, Gemini, OpenRouter, Ollama, LM Studio, compatible OpenAI y
  mock. SSE, reintentos con `Retry-After`, pool por rol.
- **Agente**:
  - runner (OBSERVE → PLAN → VALIDATE/EXECUTE → VERIFY → COMPLETE);
  - planner en JSON Lines con *streaming*;
  - decisión (`check_done`, alineación) y visión;
  - comandos instantáneos en español e inglés;
  - modos `guide`, `preview`, `background` y `control`;
  - límites de pasos, tiempo, falta de progreso y reintentos.

**Criterios de salida:**

- pruebas del ciclo con host y modelo simulados;
- una tarea real de extremo a extremo con Ollama sobre el testbed;
- una llamada real con *streaming* por proveedor en la nube (requiere claves).

## Fase 7 — Sistema multimodal y de voz

**Alcance:**

- VAD;
- STT: Deepgram, OpenAI, Whisper local y servidor Whisper;
- TTS: OpenAI, ElevenLabs, Cartesia y voz nativa (SAPI/AVSpeech);
- modos *push-to-talk* y continuo, con consentimiento, palabra de activación y *barge-in*;
- audio del host: micrófono y reproducción.

**Criterios de salida:**

- pruebas de formato de red;
- transcripción y síntesis reales escuchadas en el equipo;
- latencias `stt_ms` y `tts_first_audio_ms` registradas en `docs/benchmarks.md`.

## Fase 8 — Interfaz gráfica de Aeris

**Alcance:**

- shell Tauri 2 con ventanas `main`, `assistant` y `overlay-<n>`, y bandeja;
- UI React/TypeScript;
- puente según [`docs/ui-bridge.md`](ui-bridge.md) (`api.rs` / `UiBridge` en el host);
- onboarding y consentimientos;
- confirmaciones y concesión de Control;
- hotkeys e indicador visible de captura y micrófono.

**Criterios de salida:**

- `pnpm typecheck` y `pnpm test` pasan, y el shell compila;
- la app arranca y conecta con el motor;
- las ventanas propias son invisibles en la captura;
- una confirmación humana y una parada de emergencia funcionan en la app real.

## Fase 9 — Integración completa con macOS

**Alcance:**

- `aeris-platform-macos` con `objc2`: ScreenCaptureKit, AX, CGEvent, *event taps*, hotkeys y
  AVSpeech;
- permisos TCC;
- `sharingType = .none`;
- build.

**Criterios de salida:**

- compilación cruzada limpia;
- en un Mac real: captura, árbol AX, acciones, toma de control, exclusión de captura y voz
  verificadas.

## Fase 10 — MCP y funcionalidades avanzadas

**Alcance:**

- servidor MCP stdio con rol `control`, con las mismas reglas de seguridad y sin aprobaciones;
- permisos de captura y acciones para clientes externos (desactivados por defecto).

**Criterios de salida:**

- pruebas del motor en verde;
- sesión real con un cliente MCP contra el motor en marcha.

## Fase 11 — Pruebas, optimización y corrección de errores

**Alcance:**

- benchmarks reproducibles (`docs/benchmarks.md`);
- estabilidad de las suites;
- cobertura de las piezas críticas;
- limpieza de dependencias;
- corrección de los errores encontrados.

**Criterios de salida:**

- suites estables también bajo carga;
- benchmarks con fecha y máquina;
- cobertura ≥ 80 % en el motor, sin módulos críticos al 0 %.

## Fase 12 — Instaladores y preparación para producción

**Alcance:**

- motor congelado con PyInstaller onefile como `externalBin` (solo en release);
- instaladores MSI/NSIS y DMG;
- firma de código;
- CI: Rust, Python, frontend y auditoría de marca;
- `THIRD_PARTY_NOTICES.md` completo.

**Criterios de salida:**

- CI en verde;
- un instalador firmado que se instala y arranca en una máquina limpia;
- avisos de terceros completos, incluido el frontend.
