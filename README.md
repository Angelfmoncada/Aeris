# Aeris

Aeris es un **agente de escritorio multimodal**: atiende por voz y por texto, observa la
pantalla, entiende lo que hay en ella y actúa sobre el sistema operativo en nombre del usuario,
siempre con límites de seguridad que no dependen del modelo de IA.

- **Windows** es la plataforma prioritaria.
- **macOS** comparte el núcleo, pero su adaptador todavía no se ha verificado en hardware.

El diseño se divide en dos partes:

- **Aeris Engine** (Python) es el **cerebro**: planifica, decide y habla con los modelos.
- **Aeris Host** (Rust), dentro de **Aeris Desktop** (Tauri 2 + React), es el **cuerpo**: percibe
  y actúa. Es el único componente que toca el ratón y el teclado, y aplica sus propias reglas
  aunque el motor le pida otra cosa.

Más detalle en [`docs/architecture.md`](docs/architecture.md).

## Estado (2026-12-17)

> **Aeris aún no es utilizable por usuarios finales.** No hay instalador ni versión publicada.
> El seguimiento real, con evidencias, está en [`docs/PROGRESS.md`](docs/PROGRESS.md).

| Parte | Estado |
|---|---|
| Contrato del protocolo (`protocol/`, `native/aeris-protocol`) | ✅ Pruebas de contrato Python↔Rust en verde |
| Aeris Engine (`engine/`) | ✅ 265 pruebas, ruff y mypy limpios, cobertura 84 %. Verificado con modelos y host **simulados**; con modelos reales, sin verificar |
| Lógica de plataforma (`native/aeris-platform`) | ✅ 33 pruebas |
| Adaptador Windows (`native/aeris-platform-windows`) + testbed | ✅ 24 pruebas unitarias y E2E reales: UIA, acciones en segundo plano, captura, exclusión de captura, ventanas, apps, hotkeys. 🟡 Entrada real de ratón y teclado: hay que repetir la prueba |
| Aeris Host (`native/aeris-host`) | ⏳ En desarrollo |
| Aeris Desktop (`desktop/`) | ⏳ En desarrollo |
| Adaptador macOS | ⏳ En desarrollo · ⛔ sin Mac para verificarlo |
| Empaquetado, firma y CI | ⏳ · ⛔ sin certificados de firma |

Leyenda: ✅ verificado en el SO con evidencia · 🟡 implementado sin verificar · ⏳ pendiente o en
curso · ⛔ bloqueado.

## Requisitos de desarrollo

| Herramienta | Versión |
|---|---|
| Sistema operativo | Windows 11 x64 (la única plataforma verificada). Para macOS solo hay código, sin verificar |
| Rust | `rust-version` mínimo 1.88, edition 2024 (verificado con 1.100.1) |
| Python | 3.12 (`>=3.12,<3.14`) |
| uv | Gestiona el entorno del motor |
| Node.js | `>=22.12.0` |
| pnpm | Gestiona el frontend |
| WebView2 Runtime | Viene preinstalado en Windows 11 |
| Ollama | Opcional, para modelos locales (`http://127.0.0.1:11434`) |

Para usar proveedores en la nube hacen falta sus claves de API. Se guardan desde la app en el
almacén de credenciales del sistema, o se definen como variables de entorno (ver
[`docs/security.md`](docs/security.md#7-secretos)). Para probar sin claves, existe un modelo
simulado (`--mock`).

## Estructura

| Ruta | Qué es |
|---|---|
| `protocol/` | Contrato JSON Schema 2020-12 (fuente de verdad) y ejemplos |
| `engine/` | **Aeris Engine** (Python 3.12): agente, planner, decisión, visión, seguridad, proveedores, voz, memoria, telemetría, configuración, MCP y servidor WebSocket |
| `native/aeris-protocol` | Tipos Rust del contrato y autenticación HMAC |
| `native/aeris-platform` | Traits neutrales de plataforma y lógica pura: política, revalidación, píxeles, teclas |
| `native/aeris-platform-windows` | Adaptador Windows: GDI/PrintWindow, UI Automation, SendInput, ganchos, hotkeys, lanzador, SAPI |
| `native/aeris-platform-macos` | Adaptador macOS: ScreenCaptureKit, AX, CGEvent, AVSpeech (en desarrollo) |
| `native/aeris-host` | Runtime nativo: sidecar del motor, cliente del protocolo, ejecutor seguro, percepción (en desarrollo) |
| `native/aeris-testbed` | App de pruebas propia (Win32) para los E2E de automatización |
| `desktop/` | **Aeris Desktop** (Tauri 2 + React + TypeScript) |
| `scripts/` | Auditoría de marca, entorno de desarrollo, build y benchmarks |
| `docs/` | Arquitectura, protocolo, seguridad, ADR, hoja de ruta y progreso |

## Cómo desarrollar

### 1. Entorno fuera de OneDrive

Si el repositorio está en una carpeta sincronizada (OneDrive), el venv, la salida de Cargo y
`node_modules` deben vivir fuera de ella ([ADR-0007](docs/adr/0007-entorno-de-desarrollo-fuera-de-onedrive.md)).
Carga el entorno en cada sesión de terminal:

```powershell
. .\scripts\dev-env.ps1        # PowerShell
```

```bash
. scripts/dev-env.sh           # bash / zsh / Git Bash
```

Esto define `UV_LINK_MODE=copy`, `UV_PROJECT_ENVIRONMENT`, `CARGO_TARGET_DIR` (bajo
`%LOCALAPPDATA%\Aeris-dev` en Windows) y la *junction* `desktop\node_modules`.

### 2. Compilar y probar

```powershell
# Rust (workspace raíz)
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# E2E de automatización en Windows: mueven el ratón y escriben.
# Ejecútalos con el escritorio inactivo.
cargo test -p aeris-testbed -- --ignored --test-threads=1

# Motor Python
cd engine; uv sync --extra dev; uv run pytest; uv run ruff check .; uv run mypy src

# Motor en solitario, con el modelo simulado. Sin token de host: solo admite
# clientes de rol control (por ejemplo, MCP vía control.json). Solo para desarrollo.
cd engine; uv run aeris-engine serve --mock --host-token none

# Desktop
cd desktop; pnpm install; pnpm tauri dev      # desarrollo
pnpm tauri build                               # instaladores (MSI/NSIS o DMG)

# Auditoría de marca (obligatoria antes de cerrar una fase)
python scripts/brand_audit.py
```

### 3. Reglas del proyecto

Las reglas permanentes están en [`CLAUDE.md`](CLAUDE.md): identidad, invariantes de arquitectura,
convenciones y honestidad. Las más importantes:

- el motor nunca inyecta input;
- todas las acciones pasan por el mismo motor de seguridad;
- las aprobaciones solo las da una persona en la UI del host;
- nada se declara terminado sin verificarlo en el SO;
- cada una de las 12 fases ([`docs/roadmap.md`](docs/roadmap.md)) termina con una
  implementación ejecutable.

## Documentación

| Documento | Contenido |
|---|---|
| [`docs/architecture.md`](docs/architecture.md) | Arquitectura, módulos, ciclo autónomo, percepción y acción |
| [`docs/protocol.md`](docs/protocol.md) | Protocolo host ↔ motor: transporte, autenticación, roles, métodos, media y errores |
| [`docs/security.md`](docs/security.md) | Modelo de amenazas, dos capas, invariantes, modos, secretos y privacidad |
| [`docs/ui-bridge.md`](docs/ui-bridge.md) | Contrato UI ↔ shell ↔ host |
| [`docs/platform-matrix.md`](docs/platform-matrix.md) | Capacidades por SO, con la API usada y su estado |
| [`docs/roadmap.md`](docs/roadmap.md) | Fases 1–12: alcance y criterios de salida |
| [`docs/PROGRESS.md`](docs/PROGRESS.md) | Seguimiento real: tareas, estado, evidencias y bloqueos |
| [`docs/adr/`](docs/adr/README.md) | Decisiones de arquitectura |
| `docs/benchmarks.md` | Mediciones de rendimiento con fecha y máquina (en preparación) |

## Licencia y terceros

Aeris es código abierto bajo la [licencia MIT](LICENSE), © 2026 Aeris contributors. Las
dependencias de terceros y sus licencias se listan en
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
