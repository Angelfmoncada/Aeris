# CLAUDE.md — Instrucciones permanentes del proyecto Aeris

Aeris es un agente de escritorio multimodal (voz + texto + pantalla) que observa, comprende e
interactúa con el sistema operativo. Windows es la plataforma prioritaria; macOS comparte el núcleo.

## Identidad (obligatorio)

- Marca única: **Aeris**. Ningún otro nombre de producto de terceros en código, nombres de
  archivo, prompts, logs, ejecutables, configuraciones ni recursos.
- La investigación previa vive **fuera** de este repositorio (`../Aeris-research/`). No copiar
  código, textos, imágenes ni UI de proyectos de referencia; solo ideas reimplementadas.
- `python scripts/brand_audit.py` debe pasar antes de dar una fase por terminada (lo ejecuta CI).
- Atribuciones legales de terceros solo en `THIRD_PARTY_NOTICES.md`.

## Estructura

| Ruta | Qué es |
|---|---|
| `protocol/` | Contrato JSON Schema 2020-12 (fuente de verdad) + ejemplos |
| `engine/` | **Aeris Engine** (Python 3.12): orquestador, planner, decisión, visión, seguridad, proveedores, voz, memoria, telemetría, config, MCP, servidor WS |
| `native/aeris-protocol` | Tipos Rust del contrato |
| `native/aeris-platform` | Traits y tipos neutrales de plataforma + lógica pura (mapeo, cambios, guardas) |
| `native/aeris-platform-windows` | Adaptador Windows (DXGI/WGC/GDI, UIA, SendInput, hooks, SAPI) |
| `native/aeris-platform-macos` | Adaptador macOS (ScreenCaptureKit/CG, AX, CGEvent, AVSpeech) |
| `native/aeris-host` | Runtime nativo: cliente del motor, ejecutor seguro, captura continua, audio |
| `native/aeris-testbed` | App de pruebas propia (Win32 nativo) para automatización |
| `desktop/` | **Aeris Desktop** (Tauri 2 + React + TypeScript) |
| `scripts/` | Utilidades (auditoría de marca, build del motor, benchmarks) |
| `docs/` | Arquitectura, ADRs, roadmap, **PROGRESS.md** (seguimiento real) |

## Comandos

```powershell
# Rust (workspace raíz)
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Motor Python
cd engine; uv sync --extra dev; uv run pytest; uv run ruff check .; uv run mypy src

# Desktop
cd desktop; pnpm install; pnpm tauri dev      # desarrollo
pnpm tauri build                               # instaladores (MSI/NSIS o DMG)

# Auditoría de marca
python scripts/brand_audit.py
```

## Entorno de desarrollo

El repositorio está en OneDrive. Ahí fallan los enlaces duros, y las carpetas generadas se
sincronizan y se bloquean. Por eso todo lo generado vive **fuera** del repositorio
([ADR-0007](docs/adr/0007-entorno-de-desarrollo-fuera-de-onedrive.md)).

- Carga el entorno en cada terminal antes de compilar o probar: `. .\scripts\dev-env.ps1`
  (PowerShell) o `. scripts/dev-env.sh` (bash/zsh/Git Bash). Es idempotente.
- `UV_LINK_MODE=copy` y `UV_PROJECT_ENVIRONMENT=<base>/engine-venv`: el venv del motor, fuera
  del repositorio.
- `CARGO_TARGET_DIR=<base>/target`. Fuera de OneDrive siempre. Las sesiones en paralelo pueden
  usar su propio `target-*` para no bloquearse.
- `desktop/node_modules` es una *junction* a `<base>/desktop-node_modules` (solo en Windows).
- `<base>` es `$AERIS_DEV_HOME` si está definido; si no, `%LOCALAPPDATA%\Aeris-dev` en Windows.

## Invariantes de arquitectura (no romper)

1. El **motor nunca inyecta input**. Solo el host nativo ejecuta acciones, y aplica sus propias
   invariantes (modo, campos de contraseña, apps excluidas, ventanas de Aeris, integridad UIPI,
   autorización de control) aunque el motor pida otra cosa.
2. Toda fuente de acciones (planner, comandos instantáneos, MCP, UI) pasa por el **mismo** motor
   de seguridad y el mismo canal de ejecución.
3. Las confirmaciones y la autorización del modo Control **solo** las concede una persona en la UI
   del host. Ningún cliente `control` (MCP/CLI) puede aprobarlas.
4. Servidor solo en loopback; autenticación mutua HMAC; secretos nunca en logs ni en el protocolo
   de salida (solo `configured: true/false`).
5. Nunca actuar sobre coordenadas o elementos obsoletos: revalidar elemento o parche de píxeles.
6. Si el motor de seguridad falla → bloquear y suspender la tarea (fail-closed).
7. Las ventanas de Aeris se excluyen de la captura (`WDA_EXCLUDEFROMCAPTURE` / `sharingType=.none`).
8. Sin captura oculta: captura y micrófono solo con consentimiento y con indicador visible.

## Convenciones

- Código, identificadores y comentarios en inglés; documentación en español.
- Rust: edition 2024, `clippy -D warnings`, sin `unwrap()` en rutas de producción, `unsafe` solo en
  adaptadores de plataforma y siempre con comentario `// SAFETY:`.
- Python: tipado estricto, pydantic para datos de frontera, `asyncio.timeout` (no `wait_for`),
  ruff + mypy, sin imprimir secretos (usar `aeris_engine.util.redact`).
- TypeScript: `strict: true`; la webview nunca recibe tokens ni claves.
- Cambios de protocolo: primero el schema + ejemplo, luego Python/Rust, luego pruebas de contrato.

## Reglas de honestidad

- No declarar nada como completado sin verificarlo en el SO correspondiente.
- No inventar resultados de pruebas ni benchmarks; registrar números reales con fecha y máquina.
- Lo no verificado se marca 🟡 en `docs/PROGRESS.md`; los bloqueos reales se marcan ⛔.
- Registrar decisiones de arquitectura en `docs/adr/`.
