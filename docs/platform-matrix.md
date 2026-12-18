# Matriz de plataformas

Estado real por capacidad y sistema operativo, a **2026-12-17**.

Leyenda (la misma que [`docs/PROGRESS.md`](PROGRESS.md)):

| Símbolo | Significado |
|---|---|
| ✅ | Verificado en el SO, con evidencia |
| 🟡 | Implementado, sin verificar |
| ⏳ | Pendiente o en curso |
| ⛔ | Bloqueado |
| — | No aplica |

**Evidencia en Windows:**

- *Unit*: `cargo test -p aeris-platform-windows`, 24 pruebas con consultas reales al SO.
- *E2E*: `cargo test -p aeris-testbed -- --ignored --test-threads=1`, contra la app de pruebas
  propia. Lo reportó la responsable del núcleo el 2026-12-17 en esta máquina (Windows 11 Pro
  10.0.26200 x64).

**macOS:** no hay Mac disponible, así que nada está verificado en hardware (⛔). El adaptador
`native/aeris-platform-macos` lo escribe otro agente (⏳), y la API indicada es la prevista
([ADR-0010](adr/0010-adaptador-macos-objc2.md)).

## Percepción

| Capacidad | Windows: API | Windows: estado | macOS: API prevista | macOS: estado |
|---|---|---|---|---|
| Captura de monitor | Desktop Duplication (DXGI) después de dos `DwmFlush` (`win/capture_dxgi.rs`); GDI `BitBlt` con `SRCCOPY \| CAPTUREBLT` de respaldo, por monitor (`win/capture_gdi.rs`) | ✅ E2E (GDI); ✅ M1 con un monitor (Desktop Duplication, E-037, E-038); 🟡 varios monitores, rotación, GPU híbrida, escritorio seguro, 60 Hz | ScreenCaptureKit | ⏳ / ⛔ |
| Captura de una ventana, aunque esté tapada | Windows Graphics Capture, una sesión por captura y con el borde amarillo (`win/capture_wgc.rs`); `PrintWindow` con `PW_RENDERFULLCONTENT` de respaldo (`win/capture_gdi.rs`). Las dos devuelven el marco visible según DWM; las ventanas excluidas de la captura y las minimizadas se rechazan | ✅ E2E (`PrintWindow`); ✅ M1 (Windows Graphics Capture, marco visible y rechazos, E-037) | ScreenCaptureKit (filtro por ventana) | ⏳ / ⛔ |
| Captura con regiones sucias (alto rendimiento) | Desktop Duplication (DXGI): la última imagen se queda en la GPU y solo se copia el área pedida | ✅ M1 con un monitor (E-037, E-038); ⏳ las regiones sucias (`GetFrameDirtyRects`) aún no se leen; 🟡 varios monitores, rotación, GPU híbrida | — (ScreenCaptureKit entrega cambios) | ⏳ |
| Captura de ventanas compuestas por GPU | Windows Graphics Capture + Direct3D 11 | ✅ M1 (E-037: coincide con `PrintWindow` en la ventana de prueba); 🟡 una aplicación real dibujada por GPU que `PrintWindow` deje en negro | ScreenCaptureKit | ⏳ / ⛔ |
| Excluir las ventanas de Aeris de la captura | `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` | ✅ E2E (ventanas del testbed); ✅ M1 con Desktop Duplication, Windows Graphics Capture y `PrintWindow`: fuera de la imagen, y `capture_window` las rechaza con `Denied` (E-037); ⏳ ventanas webview de Desktop | `NSWindow.sharingType = .none` | ⛔ |
| Contenido protegido | El SO lo entrega en negro; Aeris no lo evita | ✅ M1 con `WDA_MONITOR`: negro con Desktop Duplication, Windows Graphics Capture y `capture_window` (E-037); 🟡 DRM real (vídeo protegido) | ScreenCaptureKit | ⏳ |
| Detección de cambios y estabilización | Diferencia de miniaturas, independiente del SO (`aeris-platform/src/pixels.rs`, `settle.rs`) | ✅ lógica (unit); ⏳ integración en `aeris-host` | La misma lógica | ⏳ |
| Monitores, áreas de trabajo y escala | `EnumDisplayMonitors`, `GetMonitorInfoW`, `GetDpiForMonitor` (DPI *per-monitor v2*) (`win/display.rs`) | 🟡 lo usan las pruebas de captura; sin prueba específica con varios monitores o DPI mixto | `NSScreen` / CoreGraphics | ⛔ |
| Aviso de cambio de pantallas | Ventana oculta que escucha `WM_DISPLAYCHANGE` y `WM_SETTINGCHANGE` (`SPI_SETWORKAREA`) (`win/events.rs`) | 🟡 | Notificaciones de pantalla | ⛔ |
| Árbol de accesibilidad acotado | UI Automation en un hilo MTA, timeout 12 s, 8 snapshots (`win/uia.rs`) | ✅ E2E (botón, checkbox, edit, document, contraseña oculta) | AX (`AXUIElement`) | ⛔ |
| Detección de campos de contraseña | UIA `IsPassword`; el valor nunca se lee | ✅ E2E | `AXSecureTextField` | ⛔ |
| Revalidación de elementos (obsoleto, deshabilitado) | Identidad rol + `automation_id` + nombre, rect fresco (`aeris-platform/src/elements.rs`) | ✅ E2E (obsoleto tras renombrar; ventana cerrada → `stale`) | La misma lógica + AX | ⛔ |
| Revalidación por parche de píxeles (24 px) | `aeris-platform/src/pixels.rs`; se aplica en `aeris-host/src/executor.rs` | ✅ lógica (unit); ⏳ host | La misma lógica | ⏳ |

## Acción

| Capacidad | Windows: API | Windows: estado | macOS: API prevista | macOS: estado |
|---|---|---|---|---|
| Invoke y Toggle en segundo plano | Patrones UIA Invoke / Toggle | ✅ E2E, sin mover el ratón | `AXPress` y acciones AX | ⛔ |
| Select, Expand y Collapse en segundo plano | Patrones UIA SelectionItem / ExpandCollapse | 🟡 | Acciones AX | ⛔ |
| Fijar un valor (`set_value`) | UIA ValuePattern | ✅ E2E | `AXValue` | ⛔ |
| Escribir en segundo plano | `WM_CHAR` (Edit/RichEdit clásicos) o ValuePattern (Edit sin `\n`, valor ≤ 2000 caracteres). Si no es posible → `needs_control` | ✅ E2E (`WM_CHAR` Unicode) | `AXValue` | ⛔ |
| Ratón real (clic, mover, rueda, arrastre) | `SendInput` con `dwExtraInfo = 0xAE150001` (`win/input.rs`) | 🟡 el E2E falló porque el equipo estaba en uso; hay que repetirlo con el escritorio inactivo | `CGEvent` | ⛔ |
| Teclado real (Unicode, teclas, combinaciones) | `SendInput` (Unicode y virtual-key) | 🟡 ídem | `CGEvent` | ⛔ |
| Soltar todas las teclas (`release_all`) | `SendInput` key-up | 🟡 ídem | `CGEvent` | ⛔ |
| Combinaciones prohibidas | ctrl+alt+supr denegada (`aeris-platform/src/keys.rs`) | ✅ unit | La misma lógica | ✅ lógica |
| Listar ventanas y ventana en un punto | `EnumWindows`, `WindowFromPoint` + raíz (`win/wnd.rs`) | ✅ E2E | CGWindowList + AX | ⛔ |
| Activar, minimizar, maximizar, restaurar | `SetForegroundWindow`, `ShowWindow` | 🟡 | AX / NSRunningApplication | ⛔ |
| Cerrar una ventana | `PostMessageW(WM_CLOSE)` | ✅ E2E (cerrar → `stale`) | AX | ⛔ |
| Abrir una app por nombre | App Paths (HKCU/HKLM), `SearchPathW` solo en directorios absolutos del PATH, menú Inicio (`shell:AppsFolder`), `ShellExecuteEx` con `open` y sin argumentos (`win/launch.rs`) | ✅ E2E (por comando y por nombre del menú Inicio; rechazo de rutas, URLs y argumentos) y unit (220 apps del menú Inicio) | NSWorkspace | ⛔ |
| Abrir una URL (`http`, `https`, `mailto`) | `ShellExecuteEx` | 🟡 | NSWorkspace | ⛔ |

## Seguridad e interacción con el usuario

| Capacidad | Windows: API | Windows: estado | macOS: API prevista | macOS: estado |
|---|---|---|---|---|
| Integridad del proceso objetivo (UIPI) | Token del proceso, `TokenIntegrityLevel`; desconocida = elevada (`win/process.rs`) | ✅ unit (consultas reales) | — (en macOS no hay UIPI; aplican los permisos TCC) | — |
| Monitor de entrada física (toma de control) | Ganchos `WH_MOUSE_LL` / `WH_KEYBOARD_LL` armados solo durante una tarea; ≥ 6 px en 300 ms, clic, rueda o tecla (`win/events.rs`) | ✅ lógica (unit); 🟡 E2E por repetir; 🟡 físico solo a mano | *Event taps* (`CGEventTap`) | ⛔ |
| Esc×2 (600 ms) cancela | Ganchos LL | ✅ lógica (unit); 🟡 físico a mano | *Event taps* | ⛔ |
| Hotkeys globales | `RegisterHotKey` con `MOD_NOREPEAT` | ✅ E2E (registro, disparo, conflicto) | Por definir en el adaptador | ⛔ |
| Parada de emergencia (revoca Control, gracia de 1,5 s) | `InterruptState` (`aeris-platform/src/policy.rs`) | ✅ lógica (unit); ⏳ host y UI | La misma lógica | ✅ lógica; ⛔ integración |
| Almacén de secretos | Credential Manager vía `keyring` (motor) | 🟡 las pruebas usan `use_keyring=False` | Keychain vía `keyring` | ⛔ |
| Rutas de datos | `%APPDATA%\Aeris` (config), `%LOCALAPPDATA%\Aeris` (datos, logs, `control.json`) | ✅ (pytest con `AERIS_HOME`) | `~/Library/Application Support/Aeris`, `~/Library/Logs/Aeris` | 🟡 código; ⛔ hardware |

## Voz y audio

| Capacidad | Windows: API | Windows: estado | macOS: API prevista | macOS: estado |
|---|---|---|---|---|
| Voz nativa (TTS) | SAPI (`ISpVoice`) en su propio hilo, ≤ 5000 caracteres (`win/speech.rs`) | 🟡 la API está verificada (lista voces); la salida audible no | AVSpeechSynthesizer | ⛔ |
| Captura de micrófono | En `aeris-host` (en curso). No hay dependencia de audio en su `Cargo.toml` a 2026-12-17 | ⏳ | Ídem | ⏳ |
| Reproducción de audio (TTS en la nube) | Ídem | ⏳ | Ídem | ⏳ |
| STT y TTS en la nube o locales | Motor (Python): Deepgram, OpenAI, Gemini, Whisper local o servidor; OpenAI, ElevenLabs, Cartesia | ✅ formato de red con pruebas simuladas (`test_speech_wire.py`, `test_voice.py`); 🟡 sin claves reales | El mismo motor | 🟡 |

## Escritorio, empaquetado y distribución

| Capacidad | Windows | Estado | macOS | Estado |
|---|---|---|---|---|
| Webview | WebView2 (Runtime 159.0.4402.55 instalado) | ✅ presente; ⏳ app | WKWebView | ⛔ |
| App Tauri (ventanas, overlay, bandeja) | Tauri 2 | ⏳ en curso | Tauri 2 | ⏳ / ⛔ |
| Motor como sidecar | PyInstaller onefile + `externalBin` (release) | ⏳ | Ídem | ⛔ |
| Instaladores | MSI / NSIS (bundler de Tauri) | ⏳ | DMG | ⛔ |
| Firma de código | Authenticode | ⛔ sin certificado | Developer ID + notarización | ⛔ sin cuenta ni Mac |
