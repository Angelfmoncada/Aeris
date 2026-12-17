# Avisos de terceros

Aeris es software propietario (`LicenseRef-Aeris-Proprietary`). Usa componentes de terceros
bajo sus propias licencias, que se listan aquí. **Este archivo es el único lugar del repositorio
con atribuciones a terceros** (ver `CLAUDE.md`).

**Sin código de proyectos de referencia.** La investigación previa, que vive fuera de este
repositorio, analizó otros productos. De ellos no se ha copiado código, texto, imágenes ni UI;
solo se reimplementaron ideas. Por eso no aparecen aquí.

## Cómo se obtuvo esta lista (2026-12-17)

| Ecosistema | Fuente |
|---|---|
| Rust | `cargo metadata --format-version 1 --locked --offline` sobre el workspace raíz. Licencia = campo `license` (SPDX) de cada crate en `Cargo.lock` |
| Python | Metadatos de los paquetes instalados en el venv del motor (`importlib.metadata`). Los extras no instalados se toman de `engine/uv.lock`, y su licencia queda **sin verificar localmente** |
| Frontend | Pendiente (sección 6) |

Antes de distribuir un instalador hay que:

- regenerar esta lista;
- incluir los textos completos de las licencias en el paquete;
- revisar las licencias marcadas "sin verificar localmente".

Ese trabajo pertenece a la Fase 12, "Instaladores y preparación para producción"
([`docs/roadmap.md`](docs/roadmap.md)).

## 1. Rust

### 1.1 Dependencias directas

| Crate | Versión | Licencia | Notas |
|---|---|---|---|
| `serde` | 1.0.230 | MIT OR Apache-2.0 | |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | |
| `thiserror` | 2.0.21 | MIT OR Apache-2.0 | |
| `hmac` | 0.13.0 | MIT OR Apache-2.0 | Autenticación del protocolo |
| `sha2` | 0.11.3 | MIT OR Apache-2.0 | Autenticación del protocolo |
| `hex` | 0.4.3 | MIT OR Apache-2.0 | |
| `image` | 0.25.10 | MIT OR Apache-2.0 | Codificación de capturas |
| `tracing` | 0.1.45 | MIT | |
| `windows` | 0.101.0 | MIT OR Apache-2.0 | Solo en Windows |
| `windows-core` | 0.101.0 | MIT OR Apache-2.0 | Solo en Windows |
| `tokio` | 1.54.2 | MIT | `aeris-host` (en desarrollo) |
| `tokio-tungstenite` | 0.30.0 | MIT | `aeris-host` (en desarrollo) |
| `futures-util` | 0.3.34 | MIT OR Apache-2.0 | `aeris-host` (en desarrollo) |
| `getrandom` | 0.4.4 | MIT OR Apache-2.0 | `aeris-host` (en desarrollo) |
| `jsonschema` | 0.66.1 | MIT | Solo pruebas; no se distribuye |

### 1.2 Árbol transitivo

El árbol transitivo tiene 98 crates (dependencias normales y de build, todos los *targets*):

| Licencia | Crates |
|---|---|
| `MIT OR Apache-2.0` | 67 |
| `MIT` | 12 |
| `Apache-2.0 OR MIT` | 5 |
| Otras (tabla siguiente) | 14 |

Licencias distintas de MIT/Apache-2.0:

| Crate | Versión | Licencia | Obligación práctica |
|---|---|---|---|
| `adler2` | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | Se elige MIT/Apache-2.0 |
| `bytemuck` | 1.25.2 | Zlib OR Apache-2.0 OR MIT | Se elige MIT/Apache-2.0 |
| `byteorder-lite` | 0.1.0 | Unlicense OR MIT | Se elige MIT |
| `memchr` | 2.8.4 | Unlicense OR MIT | Se elige MIT |
| `miniz_oxide` | 0.9.1 y 0.8.9 | MIT OR Zlib OR Apache-2.0 | Se elige MIT/Apache-2.0 |
| `moxcms` | 0.8.2 | BSD-3-Clause OR Apache-2.0 | Se elige Apache-2.0 o se incluye el aviso BSD |
| `pxfm` | 0.2.2 | BSD-3-Clause OR Apache-2.0 | Ídem |
| `r-efi` | 7.2.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | Se elige MIT/Apache-2.0 (solo *targets* UEFI) |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | Hay que incluir también el aviso Unicode-3.0 |
| `wasi` | 0.11.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | Se elige MIT/Apache-2.0 (solo *targets* WASI) |
| `zlib-rs` | 0.6.10 | Zlib | Conservar el aviso de copyright |
| `zune-core` | 0.5.5 | MIT OR Apache-2.0 OR Zlib | Se elige MIT/Apache-2.0 |
| `zune-jpeg` | 0.5.17 | MIT OR Apache-2.0 OR Zlib | Se elige MIT/Apache-2.0 |

**Pendiente:** las dependencias `objc2*`, `block2`, `dispatch2` y `libc` del adaptador macOS.
Se registrarán cuando el crate entre en el workspace y en `Cargo.lock`. Lo mismo vale para
`tauri` y sus dependencias cuando exista `desktop/src-tauri`.

## 2. Python (Aeris Engine)

### 2.1 Dependencias directas de ejecución

| Paquete | Versión | Licencia |
|---|---|---|
| `websockets` | 17.4 | BSD-3-Clause |
| `httpx` | 0.29.0 | BSD-3-Clause |
| `pydantic` | 2.14.4 | MIT |
| `pydantic_core` (vía pydantic) | 2.50.5 | MIT |
| `jsonschema` | 4.26.0 | MIT |
| `keyring` | 25.7.0 | MIT |
| `pillow` | 13.0.0 | MIT-CMU |
| `psutil` | 7.2.2 | BSD-3-Clause |
| `tomli_w` | 1.2.0 | MIT |
| `mcp` | 2.3.0 | MIT |

### 2.2 Dependencias transitivas de ejecución

Son las que se instalan en Windows.

| Paquete | Versión | Licencia | Notas |
|---|---|---|---|
| `annotated-types` | 0.8.0 | MIT | |
| `anyio` | 4.16.0 | MIT | |
| `attrs` | 26.1.0 | MIT | |
| `certifi` | 2026.11.20 | **MPL-2.0** | Se distribuye sin modificar, con su aviso. Si se modificara, sus archivos tendrían que publicarse bajo MPL-2.0 |
| `click` | 8.5.1 | BSD-3-Clause | |
| `h11` | 0.16.0 | MIT | |
| `httpcore` | 1.0.9 | BSD-3-Clause | |
| `httpcore2` | 2.18.1 | BSD-3-Clause | |
| `httpx2` | 2.18.1 | BSD-3-Clause | |
| `idna` | 3.22 | BSD-3-Clause | |
| `jaraco.classes` | 3.4.0 | MIT | |
| `jaraco.context` | 6.1.2 | MIT | |
| `jaraco.functools` | 4.6.0 | MIT | |
| `jsonschema-specifications` | 2025.9.1 | MIT | |
| `mcp-types` | 2.3.0 | MIT | |
| `more-itertools` | 11.2.1 | MIT | |
| `opentelemetry-api` | 1.46.1 | Apache-2.0 | |
| `PyJWT` | 2.15.1 | MIT | |
| `python-multipart` | 0.0.34 | Apache-2.0 | |
| `pywin32` | 312 | PSF | Solo en Windows |
| `pywin32-ctypes` | 0.2.3 | BSD-3-Clause | Solo en Windows |
| `referencing` | 0.37.0 | MIT | |
| `rpds-py` | 2026.9.1 | MIT | |
| `sse-starlette` | 4.0.1 | BSD-3-Clause | |
| `starlette` | 1.10.0 | BSD-3-Clause | |
| `truststore` | 0.10.5 | MIT | |
| `typing_extensions` | 4.16.0 | PSF-2.0 | |
| `typing-inspection` | 0.4.5 | MIT | |
| `uvicorn` | 0.58.0 | BSD-3-Clause | |

### 2.3 Extras opcionales

No estaban instalados en el entorno de verificación, así que las versiones vienen de
`engine/uv.lock` y las licencias **no se han verificado localmente**.

| Extra | Paquete | Versión | Licencia declarada por el proyecto |
|---|---|---|---|
| `local-stt` | `faster-whisper` | 1.2.1 | MIT |
| `local-stt` | `ctranslate2` | 4.9.3 | MIT |
| `local-stt` | `numpy` | 2.5.5 | BSD-3-Clause |
| `local-stt` | `onnxruntime` | 1.32.0 | MIT |
| `local-stt` | `av` | 19.1.0 | BSD-3-Clause. Sus *wheels* incluyen bibliotecas de FFmpeg con licencia propia (LGPL o GPL según el build): **verificar antes de distribuir** |
| `local-stt` | `tokenizers` | 0.23.3 | Apache-2.0 |
| `local-stt` | `huggingface-hub` | 2.7.0 | Apache-2.0 |
| `build` | `pyinstaller` | 6.22.3 | GPL-2.0-or-later con excepción para el bootloader (sección 4) |
| `build` | `pyinstaller-hooks-contrib` | 2026.11 | GPL-2.0-or-later OR Apache-2.0 |
| `build` | `altgraph` | 0.17.5 | MIT |
| `build` | `pefile` | 2024.8.26 | MIT |

### 2.4 Herramientas de desarrollo

No se distribuyen.

| Paquete | Versión | Licencia |
|---|---|---|
| `pytest` | 9.2.0 | MIT |
| `pytest-asyncio` | 1.5.0 | Apache-2.0 |
| `pytest-cov` | 7.1.0 | MIT |
| `ruff` | 0.17.7 | MIT |
| `mypy` | 2.5.0 | MIT |

## 3. Runtime de Python

El ejecutable del motor ([ADR-0008](docs/adr/0008-motor-sidecar-pyinstaller.md)) incluye
**CPython 3.12**, bajo la *Python Software Foundation License Version 2* (PSF-2.0).

El runtime trae además componentes con licencias propias (por ejemplo OpenSSL, SQLite, zlib,
libffi y expat). Su lista exacta depende del build de CPython que se empaquete, y se generará al
hacer el instalador. **Estado: pendiente de verificar.**

## 4. Bootloader de PyInstaller

PyInstaller (6.22.3 según `engine/uv.lock`) se usa **solo para construir** el ejecutable del
motor, pero su bootloader queda embebido en el binario distribuido.

PyInstaller se publica bajo **GPL-2.0-or-later con una excepción especial**: permite distribuir
el ejecutable resultante bajo cualquier licencia, también propietaria, siempre que no se
modifique el propio PyInstaller. **Estado: pendiente de verificar el texto exacto de la versión
usada al empaquetar.**

## 5. Shell de escritorio y webview

| Componente | Versión | Licencia | Estado |
|---|---|---|---|
| Tauri 2 (crates del shell) | Pendiente: `desktop/src-tauri` en desarrollo | MIT OR Apache-2.0, según declara el proyecto | Pendiente |
| `@tauri-apps/api` | 2.13.0 (declarada en `desktop/package.json`) | MIT OR Apache-2.0, según declara el proyecto | Pendiente de verificar |
| Microsoft Edge WebView2 Runtime | Componente del sistema (159.0.4402.55 en la máquina de desarrollo) | Términos de Microsoft | Aeris no lo redistribuye. Si el instalador llegara a incluir el *bootstrapper* o el runtime, se aplicarán los términos de distribución de Microsoft |
| WKWebView (macOS) | Componente del sistema | Términos de Apple | No se redistribuye |

## 6. Desktop (frontend)

**PENDIENTE.** Esta sección se completará a partir de `desktop/pnpm-lock.yaml` cuando el
frontend fije sus dependencias. Incluirá todas las dependencias de ejecución, directas y
transitivas, con versión y licencia.

A 2026-12-17, `desktop/package.json` declara estas dependencias de ejecución (licencias sin
verificar):

- `@tauri-apps/api` 2.13.0
- `react` 19.3.1
- `react-dom` 19.3.1

Las dependencias de desarrollo (Vite, TypeScript, Vitest, Testing Library, jsdom) no se
distribuyen.
