# ADR-0004: Captura y accesibilidad en Windows

- **Estado:** Aceptada e implementada. Desktop Duplication captura las regiones, Windows Graphics
  Capture + Direct3D 11 captura las ventanas, y GDI y PrintWindow quedan de respaldo (brecha G2,
  cerrada el 2026-12-17). Verificado en M1 con un monitor (E-037, E-038). Varios monitores,
  rotación, GPU híbrida, escritorio seguro y pantallas de 60 Hz siguen 🟡.
- **Fecha:** 2026-12-17

## Contexto

En Windows, Aeris tiene que cumplir cinco requisitos:

- percibir la pantalla (píxeles) y su estructura (árbol de accesibilidad) con baja latencia;
- respetar el DPI de cada monitor;
- no capturar nunca sus propias ventanas (invariante 7);
- actuar en segundo plano sin mover el cursor del usuario;
- distinguir su propio input del input físico, para detectar cuándo el usuario toma el control.

## Decisión

**Objetivo, fijado por la especificación del usuario:** capturar con **Windows Graphics Capture
(WGC) + Direct3D 11 + Desktop Duplication (DXGI)**. GDI y PrintWindow quedan como respaldo para
los casos que esas APIs no cubran.

Este es el estado real del código en `native/aeris-platform-windows/src/win/`:

- **DPI**: el proceso declara conciencia DPI *per-monitor v2*. Todas las coordenadas internas son
  píxeles físicos.
- **Captura de regiones** (`capture.rs`, `capture_dxgi.rs`): Desktop Duplication (DXGI 1.2), en un
  hilo de captura propio que guarda todos los objetos de la GPU.
  - Hay una duplicación por monitor, sobre un dispositivo del adaptador que muestra ese monitor
    (así funcionan los equipos con varias GPU).
  - La última imagen se queda en la GPU; a memoria solo se copia el área pedida.
  - Antes de leer se llama dos veces a `DwmFlush`, para que la imagen no sea anterior a la
    petición. Con una sola llamada, 25 de 40 capturas tomadas justo después de un repintado no lo
    mostraban; con dos, 0 de 80, igual que con GDI (E-037).
  - Una región que cruza monitores se compone monitor a monitor; lo que queda fuera de todos sale
    negro.
  - GDI `BitBlt` con `SRCCOPY | CAPTUREBLT` (`capture_gdi.rs`) sirve cada monitor que Desktop
    Duplication no pueda servir: escritorio seguro (UAC, bloqueo), salida rotada, pérdida de
    acceso, sin GPU. No se intenta evitar ninguna de esas restricciones.
- **Captura de ventana** (`capture_wgc.rs`): Windows Graphics Capture sobre Direct3D 11, con una
  sesión por captura.
  - El borde amarillo de captura nunca se desactiva: es el indicador visible de captura.
  - No se captura el cursor.
  - El rectángulo devuelto es el marco visible de la ventana según DWM
    (`DWMWA_EXTENDED_FRAME_BOUNDS`), leído antes y después de la captura. Si la ventana se movió
    entretanto, se captura una vez más.
  - `PrintWindow` con `PW_RENDERFULLCONTENT` sirve de respaldo, recortado al mismo marco; funciona
    aunque la ventana esté tapada.
  - Antes de cualquier ruta, `capture_window` rechaza las ventanas con `WDA_EXCLUDEFROMCAPTURE`
    (`Denied`, también si no se puede leer su afinidad) y las minimizadas (`Unsupported`).
- **Contenido protegido**: sale en negro, y Aeris no lo evita.
- **Límites**: 16 384 píxeles por lado y 64 Mi píxeles por captura.
- **Sin captura en segundo plano**: el hilo de captura suelta las duplicaciones, las imágenes
  guardadas y las texturas de lectura a los 5 s sin peticiones, y los dispositivos a los 60 s.
  Si no responde en 3 s, GDI sirve la petición y la ruta por hardware descansa 30 s. No arranca
  otro hilo mientras el anterior siga vivo.
- **Exclusión propia**: `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` sobre las ventanas de
  Aeris. El SO las deja fuera en las tres APIs.
- **Control de cambios**: se compara una miniatura del frame, con independencia de la API de
  captura (`native/aeris-platform/src/pixels.rs` y `settle.rs`; `MOTION_FRACTION` = 0,001,
  `THUMB_EDGE` = 192 px).
- **Accesibilidad**: UI Automation (`uia.rs`).
  - Se ejecuta en un hilo MTA dedicado, con un timeout de 12 s.
  - Entrega un árbol acotado, con ids `eN` dentro de cada snapshot `sN`. Se conservan los 8
    snapshots más recientes.
  - El valor de los campos de contraseña nunca se lee.
- **Acciones en segundo plano**:
  - patrones UIA: Invoke, Toggle, SelectionItem, ExpandCollapse y Value;
  - `WM_CHAR` para los controles Edit y RichEdit clásicos.
  - En ningún caso se mueve el cursor.
- **Entrada real** (modo Control): `SendInput`, marcando cada evento con
  `dwExtraInfo = 0xAE150001` para que el monitor de entrada lo ignore.

## Alternativas consideradas

| Alternativa | Valoración |
|---|---|
| Solo GDI / PrintWindow (lo que había antes de G2) | Sencillo y ya verificado E2E. Pero es más lento a resoluciones altas y deja en negro algunas ventanas compuestas por GPU. **No cumple la especificación**: se mantiene solo como respaldo. |
| Solo Desktop Duplication | Rápido y con *dirty rects*. Pero no captura ventanas individuales tapadas, y obliga a gestionar la pérdida de acceso en cambios de modo, el escritorio seguro y equipos con varias GPU. Por eso se combina con WGC. |
| Una sesión de WGC abierta mientras se observa una ventana | Evitaría abrir una sesión en cada captura, pero mantendría la captura y el borde activos sin una petición. Queda como propuesta: reutilizar la sesión unos segundos como máximo. |
| Solo visión, sin árbol de accesibilidad | Más tokens y menos precisión. Además, impide actuar en segundo plano. |
| MSAA / IAccessible | API heredada; UI Automation ya cubre su función. |

## Consecuencias

- ✅ GDI, PrintWindow, la exclusión de captura, el snapshot UIA y las acciones en segundo plano
  siguen verificados de extremo a extremo contra `aeris-testbed`.
- ✅ La pantalla completa se lee en 9.11 ms de p50 con `Desktop::capture`, frente a 23.37 ms con
  GDI, con el equipo cargado (E-038). Una región de 64×64 cuesta lo mismo que con GDI (4.76 frente
  a 4.52 ms), porque domina la espera de los dos `DwmFlush`.
- ➖ En una pantalla de 60 Hz, los dos `DwmFlush` pueden sumar hasta unos 33 ms por captura. No se
  ha medido.
- ➖ Windows Graphics Capture tarda unos 100 ms por ventana (PrintWindow, unos 5 ms) y el borde
  amarillo aparece en cada captura.
- ➖ Un proceso solo puede tener una duplicación por salida, así que debe haber un único
  `WindowsDesktop` por proceso.
- ➖ Con el equipo cargado, en 2 de unas 20 ejecuciones una captura de ventana con WGC tardó más de
  3 s. La sirvió PrintWindow y la ruta por hardware descansó 30 s. La causa no se ha encontrado.
- ℹ️ La tabla de estructura de `CLAUDE.md` describe `aeris-platform-windows` como "DXGI/WGC/GDI",
  y ahora coincide con el código.

## Verificación

- ✅ E2E con `cargo test -p aeris-testbed -- --ignored --test-threads=1`, reportado el 2026-12-17
  por la responsable del núcleo: snapshot UIA, acciones en segundo plano, capturas, exclusión de
  captura, ventanas y apertura de apps. Esa prueba no se ha repetido con G2.
- ✅ G2 en M1 con un monitor: 14 pruebas de cada ruta y 5 del contrato público, en el escritorio
  real, solo capturando (E-037), y benchmark de las rutas (E-038, `docs/benchmarks.md` §4).
- 🟡 Entrada real (`SendInput`) y monitor de entrada: hay que repetirlos con el escritorio
  inactivo.
- 🟡 G2 con varios monitores, salidas rotadas, GPU híbrida, escritorio seguro, DRM real y
  pantallas de 60 Hz.
