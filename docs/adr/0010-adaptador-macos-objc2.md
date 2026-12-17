# ADR-0010: Adaptador macOS con `objc2`, comprobado por compilación cruzada y sin verificar en hardware

- **Estado:** Aceptada
- **Fecha:** 2026-12-17

## Contexto

macOS es la segunda plataforma de Aeris y comparte el núcleo (motor, protocolo,
`aeris-platform`). **No hay ningún Mac disponible** para verificar el adaptador.

Aun así, conviene implementar los traits de `aeris-platform` contra un segundo sistema operativo
cuanto antes, para detectar a tiempo supuestos de diseño que solo valgan para Windows.

## Decisión

- `native/aeris-platform-macos` implementa los traits de `aeris-platform` en Rust, con los
  *bindings* `objc2`:
  - `objc2` 0.6.5;
  - `objc2-foundation`, `objc2-app-kit`, `objc2-core-foundation`, `objc2-core-graphics`,
    `objc2-screen-capture-kit`, `objc2-application-services` y `objc2-avf-audio`, todos 0.3.2;
  - `block2`, `dispatch2` y `libc`.
- APIs previstas:

  | Función | API |
  |---|---|
  | Captura | ScreenCaptureKit (permiso de Grabación de pantalla) |
  | Accesibilidad | AX / Accessibility API (permiso de Accesibilidad) |
  | Entrada | `CGEvent` |
  | Monitor de entrada | *event taps* |
  | Hotkeys | Hotkeys globales |
  | Voz nativa | AVSpeechSynthesizer |
  | Ventanas propias fuera de la captura | `sharingType = .none` |

- Sin hardware, la única verificación posible es la **compilación cruzada**: comprobación de
  tipos para `aarch64-apple-darwin` / `x86_64-apple-darwin`. Esa comprobación no enlaza, porque
  enlazar requiere el SDK de macOS. Se complementa con las pruebas de la lógica pura en
  `aeris-platform`.
- Todo lo funcional de macOS queda en 🟡 o ⛔ en `docs/PROGRESS.md` hasta que haya un Mac.

## Alternativas consideradas

| Alternativa | Por qué se descartó |
|---|---|
| Swift + FFI | Requiere el SDK y la toolchain de Apple incluso para compilar. Sin Mac no se puede ni comprobar. |
| Crates antiguos de *bindings* Cocoa/CoreGraphics | Peor mantenidos y con menos cobertura que `objc2` para ScreenCaptureKit y AX. |
| Posponer macOS | Los traits podrían esconder supuestos de Windows que costaría más corregir después. |

## Consecuencias

- ✅ Todo el código nativo es Rust, y los traits se contrastan con una segunda implementación.
- ➖ Sin verificar en hardware: permisos TCC, comportamiento real de ScreenCaptureKit, *event
  taps*, foco y voz.
- ➖ Firmar y notarizar requiere una cuenta de Apple Developer y un Mac (⛔).

## Verificación

- ⏳ El crate lo escribe otro agente. A 2026-12-17 todavía no está en `members` del workspace
  raíz. El resultado de la compilación cruzada lo reportará ese agente.
- ⛔ Verificación funcional: no hay Mac.
