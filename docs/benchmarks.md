# Benchmarks de Aeris

Cifras **medidas**, con fecha, máquina y condiciones. Lo que no se ha medido figura al final como
pendiente; nada de lo que aparece aquí es una estimación. Los decimales usan punto, igual que la
salida de las herramientas, para poder cotejar con los JSON.

Estado: 🟡 parcial. Hay números reales de una máquina Windows con carga de fondo alta (ver
«Condiciones»); faltan macOS, la captura fuera de M1 (60 Hz, varios monitores), voz, modelos reales
y el consumo del host nativo y de la UI.

## Máquina (M1)

| Campo | Valor |
|---|---|
| CPU | AMD Ryzen 7 5800XT, 8 núcleos / 16 hilos (WMI informa 3801 MHz) |
| RAM | 32 GB (2 × 16 GiB a 3600 MT/s), 31.9 GiB visibles |
| GPU | NVIDIA GeForce RTX 5070 Ti, controlador 32.0.16.1088 (solo la usa la captura de pantalla, §4) |
| Pantalla | Un monitor (`\\.\DISPLAY1`), 1920×1080 a 360 Hz |
| Disco | NVMe WD_BLACK SN770 2 TB (SSD) |
| SO | Windows 11 Pro 10.0.26200, x64; plan de energía «Equilibrado»; antivirus Microsoft Defender con protección en tiempo real |
| Herramientas | Python 3.12.10, uv 0.13.7, PyInstaller 6.22.3 (hooks-contrib 2026.11), Rust 1.100.1 |

## Condiciones

Todas las mediciones son del **2026-12-17**. El equipo estaba ocupado por otras sesiones de
desarrollo en paralelo (decenas de procesos `node` y `python`, compilaciones de Cargo): la carga de
CPU de todo el sistema, muestreada durante un segundo, estuvo entre el **41 % y el 96 %**. Cada
tabla indica la carga de su ejecución. Con esa carga los números son pesimistas y más dispersos
que en un equipo en reposo; antes de usarlos como referencia hay que repetirlos con el equipo
libre (los scripts registran la carga automáticamente).

## Cómo reproducir

```powershell
# Variables del entorno de desarrollo (venvs y builds fuera de la carpeta sincronizada)
. scripts/dev-env.ps1            # en bash/zsh: . scripts/dev-env.sh

# 1. Motor: micro benchmarks y bucle de tareas (entorno del motor ya sincronizado)
cd engine
uv run --offline --no-sync python ../scripts/bench_engine.py --samples 300 --tasks 30 --json bench.json --md bench.md
cd ..

# 2. Sidecar: construir, comprobar y medir el arranque (crea su propio venv de build)
python scripts/build_engine.py --check --bench 10 --cold-runs 5 --report sidecar.json
# solo medir un sidecar ya construido:
python scripts/build_engine.py --skip-build --no-sync --bench 10 --cold-runs 5 --report sidecar.json

# 3. Host nativo contra el motor real (escritorio falso: no inyecta entrada en el SO)
$env:AERIS_ENGINE_PROGRAM = "$PWD\desktop\src-tauri\binaries\aeris-engine-x86_64-pc-windows-msvc.exe"
cargo test -p aeris-host --test engine_e2e -- --ignored --nocapture
```

`bench_engine.py --quick` (20 muestras, 3 tareas) es la prueba de humo que ejecuta CI.

## Metodología

- **Reloj:** `time.perf_counter` (QueryPerformanceCounter, resolución de 100 ns en M1).
- **Percentiles:** rango más cercano (*nearest rank*), la misma definición que la telemetría del
  motor (`aeris_engine.telemetry.metrics.percentile`).
- **Micro benchmarks:** cada muestra cronometra un lote de llamadas con el recolector de basura
  en pausa, tras 5 lotes de calentamiento; se informa el tiempo por llamada.
- **Bucle de tareas:** el motor real (servidor WebSocket en loopback, autenticación HMAC,
  validación estricta del esquema, motor de seguridad, ejecutor) contra el modelo simulado
  `MockProvider` y el host simulado de `engine/tests/fakes.py`, importado sin cambios. Mide la
  sobrecarga del motor y del canal, **no** la latencia de un modelo ni del sistema operativo.
  30 tareas por escenario. La primera tarea (fría) se informa aparte y no entra en p50/p95. Entre
  tareas hay 100 ms de pausa fuera de la medición, para que el limitador de acciones (ráfaga de 3,
  50 acciones/s en el benchmark) empiece lleno, como cuando una persona pide una cosa cada vez.
  El tiempo «completada» se toma cuando el host recibe el `task.updated` final.
- **Sidecar:** tiempo de pared de procesos completos, con un `AERIS_HOME` temporal (no toca la
  configuración real). «Frío» es una copia recién creada del ejecutable que nunca se ha ejecutado:
  incluye el análisis antivirus de un binario nuevo y la extracción, pero no vacía la caché de
  disco del SO (eso exige reiniciar o privilegios de administrador). «Caliente» es el mismo
  ejecutable repetido tras un calentamiento. `serve --mock` se mide desde el lanzamiento hasta la
  línea `AERIS_READY` (el token del host llega por stdin, como desde Aeris Desktop). La memoria es
  el RSS tras `AERIS_READY`, leído con `tasklist`.
- **Línea base:** los mismos comandos con el intérprete del venv de build sin congelar
  (`python -m aeris_engine`), para separar el coste del empaquetado del coste del motor.

## 1. Sidecar del motor (PyInstaller, un solo archivo)

Objetivo `x86_64-pc-windows-msvc`, motor 0.1.0.

- **Build:** 80.2 s (con la carga descrita; un build anterior tardó 64.1 s).
- **Tamaño:** 29 853 943 bytes (28.47 MiB).
- **Contenido verificado** (`--check`): 201 entradas en el paquete, 1312 módulos Python, 104
  ficheros de datos; esquema del protocolo y metadatos de `keyring` incluidos; ningún fichero con
  forma de secreto (`.env`, `control.json`, `settings.toml`, claves) ni texto con forma de clave.
  Avisos inocuos de PyInstaller: `tzdata`, `pycparser.lextab` y `pycparser.yacctab` no encontrados.
- **Funcionamiento verificado:** `version` → `0.1.0`; `doctor` → protocolo «ok (44 methods)»,
  almacén de claves `WinVaultKeyring`; `serve --mock` emite `AERIS_READY` y sale con código 0 al
  cerrar stdin; `mcp` arranca y sale con 0; `serve --help` incluye `--mock-script`.

Arranque (ms; carga del sistema 60.8 % antes y 40.9 % después):

| Medida | n | p50 | p95 | máx | media |
|---|---:|---:|---:|---:|---:|
| `version`, copia nueva nunca ejecutada (frío) | 5 | 1785.3 | 2066.9 | 2066.9 | 1812.9 |
| `version`, repetido (caliente) | 10 | 1551.6 | 1908.4 | 1908.4 | 1573.7 |
| `serve --mock` hasta `AERIS_READY` | 10 | 1499.6 | 2392.0 | 2392.0 | 1662.0 |
| salida tras cerrar stdin | 10 | 522.0 | 567.6 | 567.6 | 509.1 |
| línea base sin congelar: `version` | 10 | 246.3 | 436.1 | 436.1 | 282.4 |
| línea base sin congelar: `serve --mock` hasta `AERIS_READY` | 10 | 648.0 | 1136.5 | 1136.5 | 713.4 |
| línea base sin congelar: salida tras cerrar stdin | 10 | 68.6 | 102.0 | 102.0 | 72.0 |

Memoria tras `AERIS_READY`: motor 56.75 MiB de RSS (p50; máx. 56.9) más 8.2 MiB del proceso
lanzador del ejecutable de un solo archivo. Sin congelar: 47.6 MiB (más 4.1 MiB del lanzador del
venv de Windows).

Una medición anterior del mismo día, con más carga (95.7 % antes y 72.4 % después) y el build
previo, dio p50 de 2158.7 ms (frío), 1462.8 ms (caliente), 1606.3 ms (`serve` hasta
`AERIS_READY`) y 528.3 ms (salida): las medianas variaron entre un 1 % y un 17 % de una
ejecución a otra.

**Lectura.** El ejecutable de un solo archivo añade unos **1.3 s a cada arranque** (`version`:
1.55 s frente a 0.25 s) y unos 0.45 s a la salida. Cada arranque extrae unos 28 MiB a
`%TEMP%\_MEI*`, el antivirus analiza las DLL y PYD recién extraídas y, al salir, el lanzador borra
esa carpeta. Propuesta (no aplicada): evaluar `--onedir` distribuido como recurso de Tauri, que
evita la extracción en cada arranque; exige cambiar cómo el host localiza y lanza el motor.

## 2. Host nativo contra el sidecar (E2E)

Prueba `the_real_engine_drives_the_host_end_to_end` de `native/aeris-host/tests/engine_e2e.rs`:
el host lanza el motor como lo hace Aeris Desktop (token por stdin, `AERIS_READY`, HMAC mutuo),
con un planificador guionizado (`serve --mock-script`) y un escritorio falso.

| Ejecución | Motor | Resultado | Tiempo de la prueba |
|---|---|---|---:|
| 1.ª tras reconstruir el sidecar | sidecar `.exe` | 1 passed | 20.17 s |
| 2.ª | sidecar `.exe` | 1 passed | 5.90 s |
| 3.ª | sidecar `.exe` | 1 passed | 5.68 s |
| 1.ª | código fuente (`uv run`, sin congelar) | 1 passed | 5.15 s |
| 2.ª | código fuente (`uv run`, sin congelar) | 1 passed | 6.17 s |

Llamadas al escritorio falso en todas las ejecuciones: `Invoke` sobre e1, `TypeText("hola")` sobre
e2, voz «Formulario listo.», indicador de control activado, movimiento a 240,215, clic izquierdo
(abajo y arriba), voz «Hecho con el ratón.», indicador desactivado y fin de la voz. Avisos del
motor: ninguno. La primera ejecución incluye el primer lanzamiento de los binarios recién creados
(el sidecar y el ejecutable de la prueba, compilado justo antes en 69 s); no se aisló qué parte de
los 14 s adicionales corresponde a cada uno. Carga del sistema al terminar: 68 %.

## 3. Motor (`scripts/bench_engine.py`)

Ejecución 2026-12-17T16:54:42Z, motor 0.1.0, 300 muestras por micro benchmark y 30 tareas por
escenario, 12.4 s en total. Carga del sistema: 64 % antes y 76 % de media durante la ejecución
(la media incluye el propio benchmark: un núcleo ocupado equivale a unos 6 % de 16 CPU lógicas).

| Benchmark | Unidad | n | p50 | p95 | máx | Notas |
|---|---|---:|---:|---:|---:|---|
| LineParser: respuesta de 42 líneas en fragmentos de 4 caracteres | µs | 300 | 825.30 | 1263.20 | 1821.20 | 2.7 MB/s; 50,891 líneas/s (p50) |
| LineParser: respuesta de 42 líneas en fragmentos de 32 caracteres | µs | 300 | 758.00 | 1109.40 | 1630.40 | 2.9 MB/s; 55,409 líneas/s (p50) |
| parse_line: 10 líneas válidas + 3 inválidas | µs | 300 | 3.19 | 4.15 | 15.95 | por línea |
| SafetyEngine.assess: 10 escenarios | µs | 300 | 6.50 | 14.56 | 95.42 | por acción; decisiones cubiertas: allow, block, confirm |
| scan (inyección): snapshot de UI (251 textos cortos) | µs | 300 | 1753.80 | 4213.90 | 34643.70 | 1.8 MB/s; sospechoso=False |
| scan (inyección): documento limpio de 20 KB | µs | 300 | 6358.50 | 10542.80 | 17645.70 | 3.2 MB/s; sospechoso=False |
| scan (inyección): documento de 20 KB con inyección al final | µs | 300 | 1475.50 | 2268.90 | 2848.30 | 13.8 MB/s; sospechoso=True |
| media.encode: pantalla 64 KiB | µs | 300 | 7.90 | 8.60 | 48.10 | 8.30 GB/s de carga útil (p50) |
| media.decode: pantalla 64 KiB | µs | 300 | 9.40 | 19.10 | 279.80 | 6.97 GB/s de carga útil (p50) |
| media.encode: pantalla 512 KiB | µs | 300 | 17.10 | 29.20 | 52.90 | 30.66 GB/s de carga útil (p50) |
| media.decode: pantalla 512 KiB | µs | 300 | 52.10 | 69.10 | 300.60 | 10.06 GB/s de carga útil (p50) |
| media.encode: pantalla 2 MiB | µs | 300 | 378.60 | 547.80 | 903.20 | 5.54 GB/s de carga útil (p50) |
| media.decode: pantalla 2 MiB | µs | 300 | 389.00 | 549.90 | 773.90 | 5.39 GB/s de carga útil (p50) |
| media.encode: audio_in 20 ms (640 B) | µs | 300 | 3.50 | 7.20 | 37.20 | 0.18 GB/s de carga útil (p50) |
| media.decode: audio_in 20 ms (640 B) | µs | 300 | 3.40 | 5.40 | 12.00 | 0.19 GB/s de carga útil (p50) |
| media.encode: audio_out 100 ms (4800 B) | µs | 300 | 3.20 | 6.50 | 13.50 | 1.50 GB/s de carga útil (p50) |
| media.decode: audio_out 100 ms (4800 B) | µs | 300 | 3.40 | 7.50 | 49.00 | 1.41 GB/s de carga útil (p50) |
| Validación JSON Schema por mensaje (96 ejemplos del protocolo) | µs | 30 | 133.37 | 154.20 | 158.00 | por mensaje |
| Tarea (modelo simulado: say + type + done): task.start → primera acción en el host | ms | 29 | 11.44 | 15.90 | 16.22 | primera tarea (fría): 42.77 ms |
| Tarea (modelo simulado): task.start → completada | ms | 29 | 13.77 | 19.28 | 19.36 | hasta el `task.updated` final en el host |
| Telemetría (modelo simulado): time_to_first_action_ms | ms | 29 | 11.69 | 16.93 | 16.99 | sin la primera tarea |
| Telemetría (modelo simulado): task_total_ms | ms | 29 | 13.02 | 18.42 | 18.93 | sin la primera tarea |
| Telemetría (modelo simulado): plan_turn_ms | ms | 29 | 6.21 | 8.59 | 11.23 | sin la primera tarea |
| Telemetría (modelo simulado): model_ttft_ms | ms | 29 | 0.01 | 0.02 | 0.03 | modelo simulado: no es un TTFT real |
| Telemetría (modelo simulado): observe_ms | ms | 29 | 3.74 | 5.59 | 6.49 | sin la primera tarea |
| Telemetría (modelo simulado): safety_ms | ms | 29 | 0.05 | 0.10 | 0.15 | sin la primera tarea |
| Telemetría (modelo simulado): act_roundtrip_ms | ms | 29 | 3.84 | 5.62 | 6.26 | sin la primera tarea |
| Tarea (comando instantáneo «copia esto», sin modelo): task.start → primera acción en el host | ms | 29 | 7.61 | 8.94 | 11.06 | primera tarea (fría): 9.73 ms |
| Tarea (comando instantáneo): task.start → completada | ms | 29 | 10.87 | 12.11 | 14.13 | hasta el `task.updated` final en el host |
| Telemetría (comando instantáneo): time_to_first_action_ms | ms | 29 | 8.11 | 9.35 | 11.00 | sin la primera tarea |
| Telemetría (comando instantáneo): instant_command_ms | ms | 29 | 8.12 | 9.35 | 11.00 | sin la primera tarea |
| Telemetría (comando instantáneo): task_total_ms | ms | 29 | 10.02 | 11.83 | 12.90 | sin la primera tarea |
| Telemetría (comando instantáneo): safety_ms | ms | 29 | 0.05 | 0.09 | 0.10 | sin la primera tarea |
| Telemetría (comando instantáneo): act_roundtrip_ms | ms | 29 | 3.01 | 4.28 | 4.55 | sin la primera tarea |

**Lectura.**

- El motor tarda unos **11 ms** desde `task.start` hasta que la primera acción llega al host con
  un modelo instantáneo, y unos **8 ms** con un comando instantáneo; casi todo es el ida y vuelta
  por WebSocket con el host (observar unos 3.7 ms, actuar unos 3.8 ms) y el turno de planificación
  (6.2 ms). En uso real dominará la latencia del modelo, que aquí no se mide.
- Seguridad (6.5 µs por acción) y validación de líneas (3.2 µs) son despreciables.
- El análisis de inyección es la comprobación más cara medida: 1.8 ms por snapshot de UI de 251
  textos y 6.4 ms por documento limpio de 20 KB (3.2 MB/s); conviene vigilarlo si se analizan
  documentos grandes en cada paso.
- La validación estricta del esquema cuesta unos 133 µs por mensaje (unos 7500 mensajes/s por
  núcleo); el audio y los fotogramas viajan en binario y no pasan por ella.
- El empaquetado binario de medios trabaja a GB/s: un fotograma de 2 MiB se empaqueta en 0.38 ms.

**Historial de la metodología.** Una ejecución anterior del mismo día, sin pausa entre tareas,
mostró un p95 bimodal de 32–36 ms en el bucle de tareas. La causa fue el limitador de acciones,
vaciado por tareas encadenadas sin pausa, sumado a la granularidad de 15.6 ms de los temporizadores
de `asyncio` en Windows con Python 3.12 (`time.monotonic` usa `GetTickCount64`). Con la pausa de
100 ms el p95 bajó a 15.9 ms. Las cifras de esa ejecución no se usan.

## 4. Captura de pantalla en Windows (G2)

Prueba `bench_capture_backends` de `native/aeris-platform-windows/src/win/capture_tests.rs`,
compilada en `release`:

```powershell
cargo test --locked --release -p aeris-platform-windows --lib -- --ignored --test-threads=1 --nocapture bench_capture_backends
```

Ejecución del 2026-12-17 a las 23:52 UTC (E-038). Carga del sistema: 97 % antes y 76 % después;
2.8 GB libres de 32 GB. Cada fila son 30 capturas (10 en las lentas), con una pausa de 20 ms entre
ellas, cronometradas con `Instant` (QueryPerformanceCounter); percentiles por rango más cercano. La
prueba muestra una ventana de 64×64 que no toma el foco en una esquina de la pantalla principal, y
las capturas se quedan en memoria.

| Ruta | Área | Capturas | p50 (ms) | p95 (ms) |
|---|---|---:|---:|---:|
| GDI `BitBlt` | pantalla de 1920×1080 | 30 | 23.37 | 26.21 |
| GDI `BitBlt` | región de 64×64 | 30 | 4.52 | 5.84 |
| Desktop Duplication, duplicación abierta, con los dos `DwmFlush` | pantalla | 30 | 10.20 | 15.30 |
| Desktop Duplication, duplicación abierta, con los dos `DwmFlush` | región de 64×64 | 30 | 7.33 | 8.26 |
| Desktop Duplication, duplicación abierta, sin `DwmFlush` | pantalla | 30 | 4.43 | 5.98 |
| Desktop Duplication, duplicación abierta, sin `DwmFlush` | región de 64×64 | 30 | 0.60 | 1.52 |
| Un `DwmFlush` | — | 30 | 1.97 | 3.48 |
| Desktop Duplication, duplicación nueva, dispositivo ya creado | pantalla | 10 | 18.67 | 24.16 |
| Desktop Duplication, duplicación nueva, dispositivo ya creado | región de 64×64 | 10 | 12.59 | 16.18 |
| Desktop Duplication, duplicación y dispositivo nuevos | pantalla | 10 | 285.28 | 397.67 |
| Desktop Duplication, duplicación y dispositivo nuevos | región de 64×64 | 10 | 241.47 | 278.50 |
| `Desktop::capture` (ruta pública) | pantalla | 30 | 9.11 | 10.22 |
| `Desktop::capture` (ruta pública) | región de 64×64 | 30 | 4.76 | 7.13 |
| Windows Graphics Capture, una sesión por captura | pantalla | 10 | 96.81 | 129.69 |
| Windows Graphics Capture, una sesión por captura | ventana de 64×64 | 30 | 103.63 | 138.66 |
| `PrintWindow` | ventana de 64×64 | 30 | 4.76 | 7.88 |
| `Desktop::capture_window` (ruta pública) | ventana de 64×64 | 30 | 142.17 | 428.60 |

Lectura:

- Con la duplicación abierta, leer la imagen cuesta poco: 0.60 ms una región de 64×64 y 4.43 ms la
  pantalla entera. En `Desktop::capture` domina la espera de los dos `DwmFlush` (unos 2 ms cada uno
  a 360 Hz). Esa espera garantiza que la captura no sea anterior a la petición: sin ella, 19 de 40
  capturas tomadas justo después de un repintado no lo mostraban; con ella, 0 de 40, como con GDI
  (E-037).
- En una pantalla de 60 Hz cada `DwmFlush` puede esperar hasta 16.7 ms, así que una región pequeña
  podría tardar más con Desktop Duplication que con GDI. No se ha medido.
- Crear el dispositivo Direct3D cuesta 240–290 ms con esta carga. Por eso el hilo de captura lo
  conserva 60 s sin peticiones, y suelta a los 5 s las duplicaciones, que sí guardan píxeles.
- Windows Graphics Capture tarda unos 100 ms por ventana porque abre una sesión en cada captura, y
  el borde amarillo aparece mientras tanto; `PrintWindow` tarda unos 5 ms. `Desktop::capture_window`
  añade la comprobación de la afinidad y la lectura del marco antes y después; su p95 con esta carga
  fue de 428.60 ms, sin causa aislada.
- Una ejecución anterior del mismo día (18:44 UTC, antes de los arreglos de la revisión, con carga
  del 41 % al 94 %) dio 3.30 ms la pantalla y 0.31 ms la región de 64×64 con la duplicación abierta
  y sin `DwmFlush`, y 94.57 ms de p50 en `Desktop::capture_window`.

## Pendiente de medir

Nada de lo siguiente se ha medido todavía:

- captura de pantalla: ScreenCaptureKit en macOS; en Windows, fps sostenidos, CPU/GPU, pantallas de
  60 Hz y varios monitores (la latencia en M1 está en §4);
- voz: `stt_ms` (faster-whisper local y proveedores remotos) y `tts_first_audio_ms`;
- TTFT y rendimiento de modelos reales (Ollama local y APIs);
- CPU, RAM y GPU del host nativo y de Aeris Desktop (Tauri y WebView2), en reposo y durante una tarea;
- macOS (todo), Windows ARM64 y los ejecutores de GitHub Actions;
- arranque realmente en frío (tras reiniciar, sin caché de disco) y repetición de todo lo anterior
  con el equipo en reposo;
- instaladores firmados y notarizados: los workflows están preparados, pero no hay certificados y
  no se han ejecutado.
