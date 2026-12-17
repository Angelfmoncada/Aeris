# ADR-0004: Captura y accesibilidad en Windows

- **Estado:** Aceptada. Implementación parcial: GDI, PrintWindow y UIA existen. Windows Graphics
  Capture + Direct3D 11 + Desktop Duplication, exigidos por la especificación, son una brecha
  ⏳ de la Fase 4.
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
- **Captura de monitor o escritorio**: GDI `BitBlt` con `SRCCOPY | CAPTUREBLT` (`capture.rs`).
- **Captura de ventana**: `PrintWindow` con `PW_RENDERFULLCONTENT`, que funciona aunque la ventana
  esté tapada. El contenido protegido sale en negro.
- **Exclusión propia**: `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` sobre las ventanas de
  Aeris.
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
- **Brecha ⏳ (Fase 4)**: Desktop Duplication (regiones sucias, más velocidad) y Windows Graphics
  Capture sobre Direct3D 11 (ventanas que se componen por GPU) son obligatorios según la
  especificación, pero a 2026-12-17 no existen en el código. Responsable: la sesión dueña de
  `native/*`.

## Alternativas consideradas

| Alternativa | Valoración |
|---|---|
| Solo GDI / PrintWindow (lo que existe hoy) | Sencillo y ya verificado E2E. Pero es más lento a resoluciones altas y deja en negro algunas ventanas compuestas por GPU. **No cumple la especificación**: se mantiene solo como respaldo. |
| Solo Desktop Duplication | Rápido y con *dirty rects*. Pero no captura ventanas individuales tapadas, y obliga a gestionar la pérdida de acceso en cambios de modo, el escritorio seguro y equipos con varias GPU. Por eso se combina con WGC. |
| Solo visión, sin árbol de accesibilidad | Más tokens y menos precisión. Además, impide actuar en segundo plano. |
| MSAA / IAccessible | API heredada; UI Automation ya cubre su función. |

## Consecuencias

- ✅ Implementación sencilla, verificada de extremo a extremo contra `aeris-testbed`: captura GDI
  y PrintWindow, exclusión de captura, snapshot UIA y acciones en segundo plano.
- ➖ Mientras exista la brecha, la captura depende de GDI `BitBlt`, que a resoluciones altas es
  previsiblemente más lento que Desktop Duplication. Las cifras reales van en
  `docs/benchmarks.md`.
- ➖ Algunas apps compuestas por GPU pueden salir en negro con `BitBlt`/`PrintWindow`. Lo
  resolverá WGC.
- ℹ️ La tabla de estructura de `CLAUDE.md` describe `aeris-platform-windows` como "DXGI/WGC/GDI".
  Eso coincide con el objetivo de la especificación; lo que falta es la implementación. La
  brecha está registrada como G2 en `docs/PROGRESS.md`.

## Verificación

- ✅ E2E con `cargo test -p aeris-testbed -- --ignored --test-threads=1`, reportado el 2026-12-17
  por la responsable del núcleo: snapshot UIA, acciones en segundo plano, capturas, exclusión de
  captura, ventanas y apertura de apps.
- 🟡 Entrada real (`SendInput`) y monitor de entrada: hay que repetirlos con el escritorio
  inactivo.
- ⏳ WGC + Direct3D 11 + Desktop Duplication: brecha G2 de la Fase 4.
