# Avisos de terceros

Aeris se publica bajo la licencia MIT (ver [`LICENSE`](LICENSE)). Usa componentes de terceros
bajo sus propias licencias, que se listan aquí. **Este archivo es el único lugar del repositorio
con atribuciones a terceros** (ver `CLAUDE.md`).

**Sin código de proyectos de referencia.** La investigación previa, que vive fuera de este
repositorio, analizó otros productos. De ellos no se ha copiado código, texto, imágenes ni UI;
solo se reimplementaron ideas. Por eso no aparecen aquí.

**Atribución exigida (Independent JPEG Group).** Aeris Engine incluye libjpeg-turbo dentro de
Pillow (ver §2.3). Como exige la licencia del IJG: this software is based in part on the work
of the Independent JPEG Group.

## Cómo se obtuvo esta lista

| Ecosistema | Fecha | Fuente |
|---|---|---|
| Rust | 2026-12-17 | `cargo metadata --format-version 1 --locked --offline` sobre el workspace raíz. Licencia = campo `license` (SPDX) de cada crate en `Cargo.lock` |
| Python | 2026-12-18 | Cierre transitivo de `engine/uv.lock` desde las dependencias de ejecución del motor, con los marcadores de Windows x86_64 y macOS (arm64 y x86_64) y CPython 3.12, contrastado con el contenido real del ejecutable del motor para Windows. Licencia = `License-Expression`; si falta, `License`; si falta, los clasificadores `License ::`, leídos con `importlib.metadata`. Los casos ambiguos se comprobaron en el archivo de licencia del dist-info (sección 2) |
| Frontend | 2026-12-17 | Recorrido de `dependencies` desde `desktop/package.json` sobre `desktop/node_modules`; licencia = campo `license` de cada paquete (sección 6) |

Antes de distribuir un instalador hay que:

- regenerar esta lista;
- incluir el `LICENSE` de Aeris en el paquete (por ejemplo con `bundle.licenseFile` de Tauri);
- incluir los textos completos de las licencias en el paquete;
- revisar las licencias marcadas "sin verificar localmente";
- motor (secciones 2 a 4): incluir en el instalador los archivos de licencia de los paquetes de
  Python empaquetados, que están en sus `*.dist-info` (dentro del ejecutable solo viajan los de
  11 paquetes, y el usuario no los ve), el `LICENSE.txt` de CPython con los avisos de su
  `license.html`, el `COPYING.txt` de PyInstaller y el texto de Apache-2.0;
- poner en la documentación de Aeris (por ejemplo, en "Acerca de") la frase que exige el código
  del IJG que incluye Pillow: "this software is based in part on the work of the Independent
  JPEG Group" (sección 2.3);
- cumplir las condiciones de CPython para el código distribuible de Microsoft y revisar los
  términos de redistribución de la UCRT (sección 3);
- resolver los pendientes del motor: la licencia de libaom dentro de `PIL._avif`, los crates de
  Rust enlazados en `pydantic_core`, `rpds-py` y `cryptography`, SQLite y liblzma del runtime, y
  todo el ejecutable de macOS;
- volver a inspeccionar el ejecutable final del motor, porque PyInstaller decide qué entra según
  los imports: el del 2026-12-17 lleva `setuptools` y `packaging`, y no lleva `PyJWT`.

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
| `tracing-subscriber` | 0.3.24 | MIT | Logs de la shell de escritorio |
| `tokio` | 1.54.2 | MIT | `aeris-host` y shell de escritorio |
| `tokio-tungstenite` | 0.30.0 | MIT | `aeris-host` |
| `futures-util` | 0.3.34 | MIT OR Apache-2.0 | `aeris-host` |
| `getrandom` | 0.4.4 | MIT OR Apache-2.0 | `aeris-host` |
| `windows` | 0.101.0 | MIT OR Apache-2.0 | Solo en Windows |
| `windows-core` | 0.101.0 | MIT OR Apache-2.0 | Solo en Windows |
| `tauri` | 2.13.1 | Apache-2.0 OR MIT | Shell de escritorio |
| `tauri-build` | 2.8.1 | Apache-2.0 OR MIT | Solo en compilación |
| `tauri-plugin-single-instance` | 2.5.5 | Apache-2.0 OR MIT | Shell de escritorio |
| `sys-locale` | 0.3.2 | MIT OR Apache-2.0 | Idioma del sistema |
| `objc2` | 0.6.5 | MIT | Solo en macOS |
| `objc2-foundation` | 0.3.2 | MIT | Solo en macOS |
| `objc2-app-kit`, `objc2-application-services`, `objc2-avf-audio`, `objc2-core-foundation`, `objc2-core-graphics`, `objc2-screen-capture-kit` | 0.3.2 | Zlib OR Apache-2.0 OR MIT | Solo en macOS. Se elige MIT/Apache-2.0 |
| `block2` | 0.6.2 | MIT | Solo en macOS |
| `dispatch2` | 0.3.1 | Zlib OR Apache-2.0 OR MIT | Solo en macOS. Se elige MIT/Apache-2.0 |
| `libc` | 0.2.191 | MIT OR Apache-2.0 | Solo en macOS |
| `jsonschema` | 0.66.1 | MIT | Solo pruebas; no se distribuye |

### 1.2 Árbol transitivo

El árbol transitivo tiene 465 crates: dependencias normales y de build de todos los *targets*,
incluidos los de Linux y macOS (2026-12-17, `Cargo.lock` con la shell de escritorio y el
adaptador de macOS). Cada instalador lleva solo el subconjunto de su sistema, y parte de estos
crates solo se usa al compilar.

| Licencia | Crates |
|---|---|
| `MIT OR Apache-2.0` (en cualquier orden) | 262 |
| `MIT` | 113 |
| `Apache-2.0` (`tao`, `sync_wrapper`) | 2 |
| Otras (tabla siguiente) | 88 |

Licencias distintas de MIT/Apache-2.0:

| Crates | Licencia | Obligación práctica |
|---|---|---|
| `objc2-*` (27 crates, incluidos los que trae Tauri), `dispatch2`, `bytemuck` | Zlib OR Apache-2.0 OR MIT | Se elige MIT/Apache-2.0 |
| `raw-window-handle`, `static_vcruntime`, `zune-core`, `zune-jpeg`, `miniz_oxide` (0.8.9 y 0.9.1) | MIT OR Apache-2.0 OR Zlib | Se elige MIT/Apache-2.0 |
| `aho-corasick`, `byteorder`, `byteorder-lite`, `memchr`, `same-file`, `walkdir`, `winapi-util` | Unlicense OR MIT | Se elige MIT |
| `adler2` | 0BSD OR MIT OR Apache-2.0 | Se elige MIT/Apache-2.0 |
| `num_enum`, `num_enum_derive` | BSD-3-Clause OR MIT OR Apache-2.0 | Se elige MIT/Apache-2.0 |
| `brotli-decompressor` | BSD-3-Clause OR MIT | Se elige MIT |
| `moxcms`, `pxfm` | BSD-3-Clause OR Apache-2.0 | Se elige Apache-2.0 o se incluye el aviso BSD |
| `dunce` | CC0-1.0 OR MIT-0 OR Apache-2.0 | Sin obligación de aviso (MIT-0 o CC0) |
| `rustix`, `linux-raw-sys`, `wasi`, `wasip2`, `wit-bindgen` | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | Se elige MIT/Apache-2.0 |
| `target-lexicon` | Apache-2.0 WITH LLVM-exception | Solo al compilar en Linux. Incluir el texto de Apache-2.0 si llegara a distribuirse |
| `r-efi` (5.3.0 y 7.2.0) | MIT OR Apache-2.0 OR LGPL-2.1-or-later | Se elige MIT/Apache-2.0 (solo *targets* UEFI) |
| `dpi` | Apache-2.0 AND MIT | Incluir ambos avisos |
| `brotli` | BSD-3-Clause AND MIT | Incluir ambos avisos |
| `alloc-no-stdlib`, `alloc-stdlib` | BSD-3-Clause | Incluir el aviso de copyright y la licencia |
| `libloading` | ISC | Incluir el aviso (solo Linux, vía el icono de bandeja) |
| `unicode-ident` | (MIT OR Apache-2.0) AND Unicode-3.0 | Incluir también el aviso Unicode-3.0 |
| `icu_*` (7 crates), `litemap`, `potential_utf`, `tinystr`, `writeable`, `yoke`, `yoke-derive`, `zerofrom`, `zerofrom-derive`, `zerotrie`, `zerovec`, `zerovec-derive` | Unicode-3.0 | Incluir el aviso Unicode-3.0 |
| `foldhash`, `zlib-rs` | Zlib | Conservar el aviso de copyright |
| `cssparser`, `cssparser-macros`, `dtoa-short`, `selectors`, `option-ext` | **MPL-2.0** | Copyleft por archivo. Se usan sin modificar (los cuatro primeros los usan las utilidades de compilación de Tauri; `option-ext` llega al binario vía `dirs`). Al distribuir hay que incluir la licencia e indicar dónde obtener su código fuente (crates.io). Si se modificaran, esos archivos tendrían que publicarse bajo MPL-2.0 |

Los textos completos de estas licencias se incluirán en los instaladores (Fase 12; ver la lista
del inicio).

## 2. Python (Aeris Engine)

El motor se distribuye como un único ejecutable de PyInstaller (`--onefile`,
[ADR-0008](docs/adr/0008-motor-sidecar-pyinstaller.md)). `scripts/build_engine.py` lo construye
en un venv propio, sincronizado con `uv sync --extra build --locked`: las dependencias de
ejecución más el extra `build`, que solo añade PyInstaller. Los extras `dev` y `local-stt` no se
instalan, y el build excluye además `faster_whisper`, `ctranslate2`, `numpy`, `torch`, `pytest`,
`IPython` y `tkinter`.

Cómo se determinó qué se empaqueta (2026-12-18, máquina M1):

1. **Cierre del lock.** Desde las 9 dependencias de ejecución de `engine/pyproject.toml` se
   recorrió `engine/uv.lock` (sin bifurcaciones de resolución), evaluando los marcadores de cada
   sistema con CPython 3.12: **42 paquetes en Windows** y **40 en macOS** (los mismos, sin
   `pywin32` ni `pywin32-ctypes`).
2. **Ejecutable real.** Se leyó el ejecutable del motor para Windows
   (`desktop/src-tauri/binaries/aeris-engine-x86_64-pc-windows-msvc.exe`, 29 853 943 bytes,
   construido el 2026-12-17 después del último cambio de `uv.lock`) con el lector de archivos de
   PyInstaller (`PyInstaller.archive.readers.CArchiveReader`). Lleva 41 de los 42 paquetes del
   cierre: falta `PyJWT`, porque ningún módulo incluido lo importa. Lleva además `setuptools` y
   `packaging`, que en el lock son solo del extra `build`: entran porque
   `cffi._shimmed_dist_utils` importa `setuptools`.
3. **Licencias.** Se leyeron los metadatos instalados (`importlib.metadata`): los del venv del
   motor para las dependencias de ejecución y los del venv de build para `setuptools` y
   PyInstaller. Las versiones instaladas coinciden con las del lock en los 48 paquetes de
   Windows (42 de ejecución y 6 del extra `build`). Las bibliotecas nativas se identificaron por
   sus cadenas de versión en los archivos instalados en el venv de build, que son los que se
   empaquetan.

Estos avisos cubren **44 paquetes en Windows**: los 42 del cierre, más `setuptools` y
`packaging`. En macOS se esperan 42 (sin `pywin32` ni `pywin32-ctypes`), pero **no hay ejecutable
de macOS con el que comprobarlo**. Para macOS valen las licencias leídas en Windows para las
mismas versiones; el código nativo de las *wheels* de macOS no se ha revisado.

### 2.1 Dependencias directas de ejecución

| Paquete | Versión | Licencia | Notas |
|---|---|---|---|
| `websockets` | 17.4 | BSD-3-Clause | Con la extensión C `speedups` |
| `httpx` | 0.29.0 | BSD-3-Clause | |
| `pydantic` | 2.14.4 | MIT | |
| `jsonschema` | 4.26.0 | MIT | |
| `keyring` | 25.7.0 | MIT | |
| `pillow` | 13.0.0 | MIT-CMU | Incluye bibliotecas nativas con licencia propia (sección 2.3) |
| `psutil` | 7.2.2 | BSD-3-Clause | Licencia tomada del campo `License` |
| `tomli_w` | 1.2.0 | MIT | Sin `License-Expression` ni `License`: clasificador `MIT License`, confirmado con su archivo `LICENSE` |
| `mcp` | 2.3.0 | MIT | Licencia tomada del campo `License`. De él llega la mayor parte del árbol transitivo |

### 2.2 Árbol transitivo

| Licencia | Windows (44 paquetes) | macOS (42) |
|---|---|---|
| `MIT` | 22 | 22 |
| `BSD-3-Clause` | 13 | 12 |
| `Apache-2.0` | 2 | 2 |
| `Apache-2.0 OR BSD-3-Clause` (`cryptography`) | 1 | 1 |
| `Apache-2.0 OR BSD-2-Clause` (`packaging`) | 1 | 1 |
| `MIT-0` (`cffi`) | 1 | 1 |
| `MIT-CMU` (`pillow`) | 1 | 1 |
| `MPL-2.0` (`certifi`) | 1 | 1 |
| `PSF-2.0` (`typing_extensions`) | 1 | 1 |
| `PSF`, sin identificador SPDX (`pywin32`; sección 2.3) | 1 | 0 |

La licencia sale de `License-Expression` en 35 paquetes, del campo `License` en 7 (`certifi`,
`h11`, `mcp`, `mcp-types`, `psutil`, `pywin32`, `pywin32-ctypes`) y de los clasificadores en 2
(`jaraco.classes` y `tomli_w`, confirmados con su archivo `LICENSE`). Ninguna quedó desconocida.

Paquetes transitivos, agrupados por licencia:

| Paquete | Versión | Licencia | Llega por | Notas |
|---|---|---|---|---|
| `annotated-types` | 0.8.0 | MIT | `pydantic` | |
| `anyio` | 4.16.0 | MIT | `httpx`, `mcp` y otros | |
| `attrs` | 26.1.0 | MIT | `jsonschema`, `referencing` | |
| `h11` | 0.16.0 | MIT | `httpcore`, `httpcore2`, `uvicorn` | |
| `jaraco.classes` | 3.4.0 | MIT | `keyring` | |
| `jaraco.context` | 6.1.2 | MIT | `keyring` | |
| `jaraco.functools` | 4.6.0 | MIT | `keyring` | |
| `jsonschema-specifications` | 2025.9.1 | MIT | `jsonschema` | |
| `mcp-types` | 2.3.0 | MIT | `mcp` | |
| `more-itertools` | 11.2.1 | MIT | `jaraco.classes`, `jaraco.functools` | |
| `pydantic_core` | 2.50.5 | MIT | `pydantic` | Extensión en Rust (sección 2.3) |
| `PyJWT` | 2.15.1 | MIT | `mcp` | Está en el lock, pero **no** en el ejecutable del 2026-12-17 |
| `referencing` | 0.37.0 | MIT | `jsonschema` | |
| `rpds-py` | 2026.9.1 | MIT | `jsonschema`, `referencing` | Extensión en Rust (sección 2.3) |
| `setuptools` | 84.2.1 | MIT | Extra `build` (PyInstaller) | Entra en el ejecutable por `cffi`, con siete paquetes vendorizados (sección 2.3) |
| `truststore` | 0.10.5 | MIT | `httpcore2`, `httpx2` | |
| `typing-inspection` | 0.4.5 | MIT | `mcp`, `pydantic` | |
| `click` | 8.5.1 | BSD-3-Clause | `uvicorn` | |
| `httpcore` | 1.0.9 | BSD-3-Clause | `httpx` | |
| `httpcore2` | 2.18.1 | BSD-3-Clause | `httpx2` | |
| `httpx2` | 2.18.1 | BSD-3-Clause | `mcp` | |
| `idna` | 3.22 | BSD-3-Clause | `anyio`, `httpx`, `httpx2` | |
| `pycparser` | 3.12 | BSD-3-Clause | `cffi` | |
| `pywin32-ctypes` | 0.2.3 | BSD-3-Clause | `keyring` | Solo en Windows |
| `sse-starlette` | 4.0.1 | BSD-3-Clause | `mcp` | |
| `starlette` | 1.10.0 | BSD-3-Clause | `mcp`, `sse-starlette` | |
| `uvicorn` | 0.58.0 | BSD-3-Clause | `mcp` | |
| `opentelemetry-api` | 1.46.1 | Apache-2.0 | `mcp` | |
| `python-multipart` | 0.0.34 | Apache-2.0 | `mcp` | |
| `cryptography` | 51.0.1 | Apache-2.0 OR BSD-3-Clause | `mcp`, vía `PyJWT[crypto]` | En el ejecutable lo importa `mcp.server.request_state`. Lleva OpenSSL enlazado (sección 2.3) |
| `packaging` | 26.4 | Apache-2.0 OR BSD-2-Clause | Extra `build` (PyInstaller) | Entra en el ejecutable junto con `setuptools` |
| `cffi` | 2.1.1 | MIT-0 | `cryptography` | |
| `certifi` | 2026.11.20 | **MPL-2.0** | `httpcore`, `httpx` | Incluye `cacert.pem` (sección 2.3) |
| `typing_extensions` | 4.16.0 | PSF-2.0 | `pydantic`, `mcp` y otros | |
| `pywin32` | 312 | `PSF` (ambigua) | `mcp` | Solo en Windows (sección 2.3) |

### 2.3 Licencias especiales

| Paquete o componente | Licencia | Qué exige |
|---|---|---|
| `certifi` 2026.11.20 | **MPL-2.0** | Copyleft por archivo. En el ejecutable van su código y `certifi/cacert.pem` (certificados raíz extraídos del almacén de Mozilla, según su `LICENSE`), sin modificar. Al distribuir hay que incluir la licencia e indicar dónde obtener su código fuente (PyPI). Si se modificaran, esos archivos tendrían que publicarse bajo MPL-2.0 |
| `typing_extensions` 4.16.0 | PSF-2.0 | Conservar el aviso de copyright de la PSF y el texto de la licencia. Su `LICENSE` incluye además la historia de Python y las licencias BeOpen, CNRI y CWI: incluirlo completo |
| `pywin32` 312 | `PSF` en el campo `License` y clasificador "Python Software Foundation License", sin identificador SPDX | **Ambigua**: el paquete declara ocho archivos de licencia distintos (`License-File`). Lo que va en el ejecutable sale del directorio `win32`: `win32api`, `win32cred`, `win32evtlog`, `win32job`, `_win32sysloader`, `pywintypes312.dll` y los módulos `pywintypes`, `win32con`, `winerror` y `win32evtlogutil`. Su `win32/License.txt` es un texto BSD de 3 cláusulas (© Mark Hammond): reproducir el aviso, las condiciones y la renuncia en la documentación. Las partes con otras licencias, como `adodbapi` (LGPL-2.1), no están en el ejecutable |
| `pillow` 13.0.0 | MIT-CMU, más las bibliotecas que incluye | MIT-CMU: el aviso de copyright y el de permiso deben aparecer en la documentación. Su `LICENSE` (1629 líneas) añade los textos de las bibliotecas que traen sus *wheels*: brotli 1.2.0, freetype 2.14.3 (FTL o GPL-2.0, a elegir), harfbuzz 14.5.0, lcms2 2.19.1, libavif 1.4.2, libjpeg-turbo 3.2.0, libpng 1.6.58, libwebp 1.6.0, openjpeg 2.5.4, tiff 4.7.2, xz 5.8.4 y zlib-ng 2.3.3. Hay que incluirlo completo. En el ejecutable de Windows van `_imaging` (con cadenas de libjpeg-turbo 3.2.0, LIBTIFF 4.7.2, OpenJPEG, zlib, liblzma y libwebp), `_webp`, `_avif`, `_imagingcms` e `_imagingtk`; **no** va `_imagingft` (FreeType y HarfBuzz). Por libjpeg-turbo, la licencia del IJG exige que, si solo se distribuye código ejecutable, la documentación diga "this software is based in part on the work of the Independent JPEG Group" |
| libaom 3.14.1, dentro de `PIL/_avif` | **Desconocida** | `_avif.cp312-win_amd64.pyd` contiene la cadena "AOMedia Project AV1 Encoder 3.14.1", pero el `LICENSE` de Pillow no tiene sección de libaom (solo la de libavif). Antes de distribuir hay que verificar su licencia, incluida cualquier licencia de patentes, o quitar el soporte AVIF del ejecutable |
| `cryptography` 51.0.1 | Apache-2.0 OR BSD-3-Clause | Se elige una y se incluye su texto (`LICENSE.APACHE` o `LICENSE.BSD`). `cryptography/hazmat/bindings/_rust.pyd` lleva OpenSSL 4.1.1 enlazado (cadena "OpenSSL 4.1.1 1 Dec 2026"), cuyo texto de licencia no viene en el dist-info. La documentación de CPython indica que a OpenSSL 3.0 y posteriores se aplica Apache-2.0, así que hay que incluir ese texto. Crates de Rust visibles en el binario: `asn1`, `base64`, `itoa`, `once_cell`, `openssl`, `openssl-sys`, `pem`, `pyo3` y `pyo3-ffi`. Sus licencias están **sin verificar**, salvo `base64` 0.23.1, `itoa` 1.0.19 y `once_cell` 1.21.4 (MIT OR Apache-2.0 en el registro local de Cargo) |
| `pydantic_core` 2.50.5, `rpds-py` 2026.9.1 | MIT | Extensiones en Rust: los avisos de los crates que enlazan no vienen en el dist-info. Visibles en `_pydantic_core`: `aho-corasick`, `base64`, `hashbrown`, `hex`, `icu_normalizer` 1.5.0, `idna` 1.1.0, `indexmap`, `jiter`, `lexical-parse-float`, `lru`, `memchr`, `num-bigint`, `num-integer`, `once_cell`, `percent-encoding`, `pyo3`, `pyo3-ffi`, `regex`, `regex-automata`, `regex-syntax`, `serde_json`, `smallvec`, `speedate`, `url` y `uuid`. En `rpds`: `once_cell`, `pyo3`, `pyo3-ffi`, `rpds`, `smallvec` y `triomphe`. La lista es incompleta (solo salen los crates con rutas dentro del binario) y sus licencias están **sin verificar**, salvo `base64` 0.23.1, `hex` 0.4.3, `idna` 1.1.0 y `percent-encoding` 2.3.2 (MIT OR Apache-2.0). `icu_normalizer` es de la familia `icu_*`, que en el árbol de Rust (sección 1) es Unicode-3.0; la versión 1.5.0 está **sin verificar** |
| `setuptools` 84.2.1 | MIT, más sus paquetes vendorizados | Entra en el ejecutable por `cffi`, con siete paquetes vendorizados: `backports.tarfile` 1.2.0 (MIT, clasificador), `importlib_metadata` 8.7.1 (Apache-2.0), `jaraco.text` 4.0.0 (MIT, clasificador), `packaging` 26.3 (Apache-2.0 OR BSD-2-Clause), `tomli` 2.4.0 (MIT), `wheel` 0.46.3 (MIT) y `zipp` 3.23.0 (MIT). Hay que incluir sus avisos. `setuptools` vendoriza también `autocommand` 2.2.2, con licencia **LGPLv3**, que no está en el ejecutable; si llegara a entrar, habría que cumplir la LGPL |
| `opentelemetry-api`, `python-multipart`, `importlib_metadata` (vendorizado), OpenSSL, los *runtime hooks* de PyInstaller (sección 4) y, si se elige esa opción, `cryptography` y `packaging` | Apache-2.0 | Incluir una copia de la licencia. Ninguno de estos dist-info trae archivo `NOTICE` |
| `cffi` 2.1.1 | MIT-0 | Sin obligación de aviso |
| El resto: BSD-3-Clause, BSD-2-Clause y MIT | | Incluir el aviso de copyright y el texto de la licencia de cada paquete; en las BSD, en la documentación que acompaña al ejecutable |

En lo verificado, ninguna parte con licencia GPL o LGPL entra en el ejecutable del motor; quedan
por verificar libaom y los crates de Rust. El único copyleft es `certifi` (MPL-2.0, por archivo).
PyInstaller es GPL, pero su excepción cubre lo que queda dentro del ejecutable (sección 4). El
`LICENSE` de Pillow contiene el texto de GPL-2.0 solo como alternativa a FTL para FreeType, que no
va en el ejecutable.

### 2.4 Paquetes del lock que no se distribuyen

**Extra `build`.** Solo sirve para construir el ejecutable. Licencias leídas en el venv de build:

| Paquete | Versión | Licencia | Notas |
|---|---|---|---|
| `pyinstaller` | 6.22.3 | Campo `License`: "GPLv2-or-later with a special exception which allows to use PyInstaller to build and distribute non-free programs (including commercial ones)" | Su bootloader, su cargador y sus *runtime hooks* sí van en el ejecutable (sección 4) |
| `pyinstaller-hooks-contrib` | 2026.11 | Clasificadores Apache y GPLv2. Su `LICENSE` asigna GPL-2.0-or-later a los hooks y Apache-2.0 a los *runtime hooks* | Dos *runtime hooks* van en el ejecutable (sección 4) |
| `altgraph` | 0.17.5 | MIT | |
| `pefile` | 2024.8.26 | MIT | Solo en Windows |
| `macholib` | 1.16.4 | **Desconocida**: no está instalado en M1 | Solo en macOS |

`setuptools` y `packaging` también son de este extra, pero entran en el ejecutable (sección 2.2).

**Extra `local-stt`.** El build no lo instala y excluye `faster_whisper`, `ctranslate2` y `numpy`.
Sus paquetes no están instalados en M1, así que las versiones vienen del lock y las licencias
están **sin verificar**: `av` 19.1.0, `ctranslate2` 4.9.3, `faster-whisper` 1.2.1, `filelock`
4.6.1, `flatbuffers` 26.12.11, `fsspec` 2026.9.0, `hf-xet` 1.8.2, `huggingface-hub` 2.7.0,
`numpy` 2.5.5, `onnxruntime` 1.32.0, `protobuf` 7.37.0, `pyyaml` 6.0.5, `tokenizers` 0.23.3 y
`tqdm` 4.70.2, más `colorama` 0.4.6 en Windows. Si algún día se empaquetaran habría que revisarlos
uno por uno; las *wheels* de `av` traen bibliotecas de FFmpeg, cuya licencia depende de cómo se
compilen (sin verificar aquí).

**Extra `dev`.** Herramientas de desarrollo; no se distribuyen.

| Paquete | Versión | Licencia |
|---|---|---|
| `pytest` | 9.2.0 | MIT |
| `pytest-asyncio` | 1.5.0 | Apache-2.0 |
| `pytest-cov` | 7.1.0 | MIT |
| `ruff` | 0.17.7 | MIT |
| `mypy` | 2.5.0 | MIT |

Sus dependencias (`coverage`, `iniconfig`, `pluggy`, `pygments`, `mypy-extensions`, `pathspec`,
`librt`, `ast-serialize` y `colorama`) tampoco se distribuyen y no se han revisado.

## 3. Runtime de Python

El ejecutable del motor incluye el intérprete con el que se construye. El de Windows del
2026-12-17 lleva **CPython 3.12.10**, el de la instalación de Windows en la que se basa el venv de
build en M1, bajo la *Python Software Foundation License Version 2* (PSF-2.0). La tabla sale del
contenido del ejecutable y de los archivos de licencia de esa instalación (`LICENSE.txt` y
`Doc/html/license.html`):

| Componente | En el ejecutable | Versión | Licencia |
|---|---|---|---|
| CPython | `python312.dll`, `python3.dll`, `base_library.zip`, la biblioteca estándar y 19 extensiones `.pyd` | 3.12.10 | PSF-2.0. `LICENSE.txt` incluye también las licencias históricas (BeOpen, CNRI, CWI) y la 0BSD del código de la documentación |
| OpenSSL | `libcrypto-3.dll`, `libssl-3.dll` (para `_ssl` y `_hashlib`) | 3.0.16 | Apache-2.0: según `license.html`, se aplica a OpenSSL 3.0 y posteriores |
| libffi | `libffi-8.dll` (para `_ctypes`) | Sin dato | MIT (texto en `LICENSE.txt`) |
| bzip2 | `_bz2.pyd` | 1.0.8 | Licencia propia de bzip2 (texto en `LICENSE.txt`) |
| expat | `pyexpat.pyd`, `_elementtree.pyd` | Sin dato | Texto en `license.html` |
| zlib | Integrado en `python312.dll` | Sin dato | Texto en `license.html` |
| libmpdec | `_decimal.pyd` | Sin dato | Texto en `license.html` |
| Otro código incorporado | Mersenne Twister, sockets, SipHash24, `strtod` y `dtoa`, cfuhash, `asyncio` (partes de uvloop) y otros | — | Avisos de `license.html`, apartado "Licenses and Acknowledgements for Incorporated Software": incluirlo completo |
| SQLite | `sqlite3.dll` (para `_sqlite3`) | 3.49.1 | **Sin verificar**: no aparece ni en `LICENSE.txt` ni en `license.html` |
| liblzma (XZ) | `_lzma.pyd` | Sin dato | **Sin verificar**: no aparece en esos archivos |
| Runtime de Microsoft | `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll`, `ucrtbase.dll` y 38 `api-ms-win-*.dll` | — | Términos de Microsoft (ver abajo) |

Tcl/Tk, que también aparecen en `LICENSE.txt`, no van en el ejecutable: `tkinter` está excluido.

**Código distribuible de Microsoft.** Según el `LICENSE.txt` de CPython, cada `.exe`, `.dll` y
`.pyd` de su build de Windows lleva código distribuible de Microsoft enlazado, y quien lo
redistribuya debe cumplir las restricciones de Microsoft. Ese texto indica que redistribuir el
build de Windows de CPython las cumple siempre que no se alteren los avisos de copyright, marca o
patente de Microsoft, no se usen sus marcas en el nombre del programa ni para sugerir su respaldo,
no se distribuya para plataformas que no sean de Microsoft y no se incluya en programas
maliciosos, engañosos o ilegales. `ucrtbase.dll` y los `api-ms-win-*.dll` no están en la
instalación de CPython: vienen del sistema de build. **Estado: revisar sus términos de
redistribución antes de distribuir.**

**macOS.** El ejecutable de macOS aún no se ha construido. Llevará el CPython 3.12 de la máquina de
build con sus bibliotecas; su lista y sus licencias quedan **pendientes de verificar en un Mac**.

## 4. Bootloader de PyInstaller

PyInstaller 6.22.3 (extra `build`) se usa **solo para construir** el ejecutable del motor, pero
parte de sus archivos queda dentro del binario que se distribuye. Su campo `License` dice
"GPLv2-or-later with a special exception which allows to use PyInstaller to build and distribute
non-free programs (including commercial ones)". El texto completo está en
`pyinstaller-6.22.3.dist-info/licenses/COPYING.txt` (verificado el 2026-12-18). La excepción dice:

> In addition to the permissions in the GNU General Public License, the authors give you
> unlimited permission to link or embed compiled bootloader and related files into combinations
> with other programs, and to distribute those combinations without any restriction coming from
> the use of those files. (The General Public License restrictions do apply in other respects;
> for example, they cover modification of the files, and distribution when not linked into a
> combined executable.)

Es decir: el ejecutable del motor, que combina el bootloader con el código de Aeris y sus
dependencias, se puede distribuir bajo cualquier licencia (Aeris usa MIT) sin que esos archivos
impongan condiciones de la GPL. La GPL sí se aplica si se modifican esos archivos o si se
distribuyen sueltos, fuera de un ejecutable combinado. `scripts/build_engine.py` no recompila el
bootloader: usa el precompilado que trae la *wheel* de PyInstaller.

Archivos de PyInstaller dentro del ejecutable de Windows del 2026-12-17:

| Archivo | Origen | Licencia |
|---|---|---|
| Bootloader de consola para Windows x86_64 (`run.exe`) | `PyInstaller/bootloader/Windows-64bit-intel/` | GPL-2.0-or-later con la excepción del bootloader. Lleva zlib dentro (cadena "inflate 1.3.2 Copyright 1995-2026 Mark Adler") |
| `pyiboot01_bootstrap`, `pyimod01_archive`, `pyimod02_importers`, `pyimod03_ctypes`, `pyimod04_pywin32` | `PyInstaller/loader` | La misma excepción: `COPYING.txt` cuenta ese directorio entre los *related files*. Los tres primeros declaran `SPDX-License-Identifier: (GPL-2.0-or-later WITH Bootloader-exception)` y los otros dos remiten a `COPYING.txt` |
| *Runtime hooks* `pyi_rth_inspect`, `pyi_rth_pkgutil`, `pyi_rth_multiprocessing`, `pyi_rth_setuptools` | `PyInstaller/hooks/rthooks` | Apache-2.0, según `COPYING.txt` y la cabecera SPDX de cada archivo |
| *Runtime hooks* `pyi_rth_pywintypes`, `pyi_rth_cryptography_openssl` | `_pyinstaller_hooks_contrib/rthooks` (`pyinstaller-hooks-contrib` 2026.11) | Apache-2.0, según su `LICENSE` y la cabecera SPDX de cada archivo |

Obligaciones: gracias a la excepción, el bootloader y el cargador no exigen avisos; conviene
incluir `COPYING.txt` por transparencia. Los *runtime hooks* son Apache-2.0: hay que incluir el
texto de esa licencia. La licencia de zlib no exige aviso en distribuciones binarias (su texto
está en el `license.html` de CPython). El ejecutable de macOS llevará el bootloader de macOS:
**pendiente de verificar**.

## 5. Shell de escritorio y webview

| Componente | Versión | Licencia | Estado |
|---|---|---|---|
| Tauri 2 (crates del shell) | `tauri` 2.13.1, `tauri-build` 2.8.1, `tauri-plugin-single-instance` 2.5.5 | Apache-2.0 OR MIT | Verificada en `Cargo.lock` (sección 1) |
| `@tauri-apps/api` | 2.13.0 | Apache-2.0 OR MIT | Verificada (sección 6) |
| Microsoft Edge WebView2 Runtime | Componente del sistema (159.0.4402.55 en la máquina de desarrollo) | Términos de Microsoft | Aeris no lo redistribuye. Si el instalador llegara a incluir el *bootstrapper* o el runtime, se aplicarán los términos de distribución de Microsoft |
| WKWebView (macOS) | Componente del sistema | Términos de Apple | No se redistribuye |

## 6. Desktop (frontend)

Dependencias de ejecución que quedan dentro del bundle de la webview, directas y transitivas.
Se obtuvieron el 2026-12-17 recorriendo `dependencies` desde `desktop/package.json` sobre
`desktop/node_modules` (versiones fijadas en `desktop/pnpm-lock.yaml`). La licencia es el campo
`license` de cada `package.json`, y los archivos de licencia se comprobaron en cada paquete.

| Paquete | Versión | Licencia | Archivo de licencia | Notas |
|---|---|---|---|---|
| `@tauri-apps/api` | 2.13.0 | Apache-2.0 OR MIT | `LICENSE-APACHE-2.0`, `LICENSE-MIT` | Directa |
| `react` | 19.3.1 | MIT | `LICENSE` | Directa |
| `react-dom` | 19.3.1 | MIT | `LICENSE` | Directa |
| `scheduler` | 0.28.0 | MIT | `LICENSE` | Vía `react-dom` |

Las dependencias de desarrollo no se distribuyen: Vite, TypeScript, Vitest, Testing Library,
jsdom, `@tauri-apps/cli` y los tipos `@types/*`.
