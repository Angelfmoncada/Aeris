# Arquitectura de Aeris

Documentos relacionados:

| Tema | Documento |
|---|---|
| Contrato host ↔ motor | [`docs/protocol.md`](protocol.md) |
| Seguridad y privacidad | [`docs/security.md`](security.md) |
| Puente UI ↔ shell ↔ host | [`docs/ui-bridge.md`](ui-bridge.md) |
| Estado por SO | [`docs/platform-matrix.md`](platform-matrix.md) |
| Decisiones de arquitectura | [`docs/adr/`](adr/README.md) |
| Avance real | [`docs/PROGRESS.md`](PROGRESS.md) |

## 1. Visión general

Aeris separa el **cerebro** del **cuerpo**:

- El cerebro es **Aeris Engine** (Python). Razona y decide.
- El cuerpo es **Aeris Host** (Rust), embebido en **Aeris Desktop**. Percibe y actúa en el sistema
  operativo, y aplica sus propias invariantes de seguridad.

Ambos hablan un contrato tipado (JSON Schema) sobre un WebSocket local con autenticación mutua.
Las razones están en [ADR-0001](adr/0001-modelo-de-procesos.md) y
[ADR-0002](adr/0002-protocolo-jsonrpc-websocket-hmac.md).

```mermaid
flowchart LR
  subgraph Desktop["Aeris Desktop (Tauri 2)"]
    UI["UI React/TS<br/>ventana principal · asistente flotante · overlay · bandeja"]
    SH["Shell Tauri<br/>comandos y eventos con lista permitida"]
    H["Aeris Host (Rust)<br/>sidecar · cliente del motor · ejecutor seguro · percepción · audio"]
    P["Platform Adapters<br/>Windows · macOS"]
    UI <-- "invoke / eventos aeris://… (sin tokens)" --> SH
    SH <-- "UiBridge" --> H
    H --> P
  end
  subgraph Engine["Aeris Engine (Python, sidecar)"]
    S["Servidor WS loopback<br/>JSON-RPC 2.0 + media binaria AM"]
    R["Agent Runner<br/>OBSERVE→…→COMPLETE"]
    PL["Task Planner<br/>JSON Lines en streaming"]
    D["Decision Engine"]
    V["Vision Engine"]
    SF["Safety Engine"]
    MP["Model Providers"]
    VO["Voz: VAD · STT · TTS"]
    M["Memory (SQLite)"]
    T["Telemetry (en memoria)"]
    MCP["MCP Server (stdio)"]
    S --- R
    R --- PL & D & V & SF
    PL & D & V --- MP
  end
  H <== "ws://127.0.0.1 · HMAC mutuo (rol host)" ==> S
  MCP -. "rol control" .-> S
  P --> OS[("Sistema operativo")]
```

Ciclo de vida:

1. El host lanza el motor como proceso hijo y le pasa un token nuevo por stdin.
2. El motor anuncia su puerto con `AERIS_READY {"port","pid","version"}`.
3. El motor termina cuando se cierra su stdin.
4. El host lo reinicia con backoff si cae (`native/aeris-host/src/sidecar.rs`, ⏳ en curso).

## 2. Módulos

| Módulo | Ubicación | Responsabilidad |
|---|---|---|
| Aeris Desktop | `desktop/` (⏳ en curso) | UI, bandeja o barra de menús, hotkeys, onboarding, consentimientos, confirmaciones humanas, overlay. Contrato en [`docs/ui-bridge.md`](ui-bridge.md) |
| Aeris Host | `native/aeris-host/` (⏳ en curso) | Supervisión del sidecar (`sidecar.rs`), cliente del protocolo (`link.rs`), ejecutor seguro (`executor.rs`), percepción (`perception.rs`), núcleo y API para el shell (`core.rs`, `api.rs`) |
| Aeris Engine | `engine/src/aeris_engine/` | Proceso de razonamiento y servidor local |
| Servidor y sesiones | `engine/.../server/` (`ws_server.py`, `auth.py`, `handlers.py`), `protocol/` (`rpc.py`, `media.py`, `schema.py`), `session/` (`host_link.py`, `frames.py`) | WebSocket, handshake HMAC, roles, validación contra el schema, media binaria, enlace con el host, almacén de frames |
| Agent Runner | `engine/.../agent/runner.py` + `manager.py` + `task.py` | Ciclo autónomo, límites, cola de tareas, pausa y reanudación, `plan.approve`, interrupciones del usuario |
| Task Planner | `engine/.../agent/planner.py`, `prompts.py`, `parser.py`, `actions.py` | Prompt, *streaming* de acciones JSON Lines, validación de líneas, transiciones ([ADR-0003](adr/0003-acciones-jsonl-en-streaming.md)) |
| Decision Engine | `engine/.../agent/decision.py` | Preguntas tipadas: ¿tarea completa (`check_done`)?, ¿acción alineada con la petición? |
| Vision Engine | `engine/.../agent/vision.py`, `observation.py` | Descripción de pantalla, observación compacta (frame + elementos) |
| Comandos instantáneos | `engine/.../agent/instant.py` | Órdenes frecuentes en español e inglés sin modelo; pasan por el mismo executor |
| Action Executor | `engine/.../agent/executor.py` + `native/aeris-host/src/executor.rs` (⏳) + adaptadores | Seguridad, confirmación, frecuencia, traducción al cable, ejecución con guarda, resultado verificable |
| Safety Engine | `engine/.../safety/` (`policy.py`, `rules.py`, `injection.py`) + `native/aeris-platform/src/` (`policy.rs`, `elements.rs`, `pixels.rs`, `keys.rs`) | Dos capas: políticas y riesgo en el motor; invariantes duras en el host ([`docs/security.md`](security.md)) |
| Model Providers | `engine/.../providers/` | Adaptadores HTTP propios: OpenAI, Anthropic, Gemini, OpenRouter, Ollama, LM Studio, compatible OpenAI, mock. SSE, reintentos con `Retry-After`, pool por rol |
| Speech Recognition | `engine/.../voice/stt.py`, `recognizers.py`, `vad.py`, `audio.py`, `manager.py` | Deepgram (*streaming*), OpenAI, Gemini, Whisper local (`faster-whisper`, opcional) y servidor Whisper. `recognizers.py` elige el que puede funcionar (ver `docs/protocol.md`). VAD por energía |
| Speech Synthesis | `engine/.../voice/tts.py` + voz nativa en el host | OpenAI, ElevenLabs, Cartesia (PCM 24 kHz); voz nativa: SAPI (`win/speech.rs`) o AVSpeech (macOS) |
| Audio Engine | `native/aeris-host` (⏳) | Micrófono y reproducción. A 2026-12-17 no tiene implementación ni dependencia de audio |
| Memory | `engine/.../memory/store.py` | SQLite (WAL, `secure_delete`): tareas, pasos y mensajes **redactados**. No guarda capturas ni audio. Las preferencias **no** van aquí, sino en el TOML de configuración |
| Telemetry | `engine/.../telemetry/metrics.py` | Latencias por fase (p50/p95) y recursos (CPU, RSS), **solo en memoria** |
| Configuration Manager | `engine/.../config/` (`settings.py`, `secrets.py`, `paths.py`) | TOML validado con pydantic en `%APPDATA%\Aeris\settings.toml`; datos en `%LOCALAPPDATA%\Aeris`; secretos en Credential Manager/Keychain |
| MCP Server | `engine/.../mcp/server.py` | Servidor stdio "Aeris" con rol `control`; mismas reglas de seguridad; sin aprobaciones |
| Platform core | `native/aeris-platform/src/` | Traits (`desktop.rs`), política (`policy.rs`), revalidación (`elements.rs`), parches de píxeles y miniaturas (`pixels.rs`, `settle.rs`), registros de snapshots y frames (`store.rs`), teclas (`keys.rs`) |
| Adaptador Windows | `native/aeris-platform-windows/src/win/` | `capture.rs`, `display.rs`, `uia.rs`, `input.rs`, `events.rs`, `wnd.rs`, `launch.rs`, `process.rs`, `speech.rs` |
| Adaptador macOS | `native/aeris-platform-macos/` (⏳) | ScreenCaptureKit, AX, CGEvent, *event taps*, AVSpeech con `objc2` ([ADR-0010](adr/0010-adaptador-macos-objc2.md)) |
| Testbed | `native/aeris-testbed/` | App Win32 propia para las pruebas E2E de automatización |

## 3. Ciclo autónomo

```mermaid
stateDiagram-v2
  [*] --> OBSERVE
  OBSERVE --> COMPLETE: comando instantáneo resuelto
  OBSERVE --> PLAN: frame + árbol + estado
  PLAN --> VALIDATE: cada línea JSON en streaming
  VALIDATE --> EXECUTE: permitido
  VALIDATE --> WAIT_USER: requiere confirmación
  WAIT_USER --> EXECUTE: aprobado
  WAIT_USER --> REPLAN: denegado
  EXECUTE --> VERIFY: transición o fin del turno
  VERIFY --> REPLAN: sin progreso / fallo / inesperado
  VERIFY --> OBSERVE: progreso
  REPLAN --> OBSERVE
  PLAN --> COMPLETE: done (verificado) / fail / ask
  COMPLETE --> [*]
```

Implementación: `engine/src/aeris_engine/agent/runner.py`.

- **Acciones de transición**: cortan el stream del modelo. La acción se ejecuta, se espera a que
  la pantalla se estabilice (`observe.settle`) y se replanifica. Son transición:
  - clics, arrastre, scroll;
  - invoke, select, expand, collapse;
  - `open_app`, `open_url`, `switch_window`, `window`;
  - teclas fuera de la lista segura;
  - `type` con salto de línea.
- **Acciones encadenables**: pueden ir en lote dentro del mismo turno, hasta
  `max_actions_per_turn` (8). Son:
  - `type` sin `\n`, `set_value`, `focus`, `toggle`, `wait`, `move`, `hover`;
  - teclas de edición y navegación de texto (`_CHAIN_SAFE_KEYS`).
- **`done` se verifica** con el modelo de decisión (`check_done`) cuando hay uno disponible, con un
  máximo de 2 rechazos.
- **Límites por defecto** (`AgentSettings`):

  | Límite | Valor |
  |---|---|
  | Pasos | 40 |
  | Tiempo, sin contar las pausas | 300 s |
  | Turnos sin progreso | 4 |
  | Reintentos por paso | 2; se aborta con más de 4 fallos del mismo paso |
  | Espera de estabilización | 2500 ms |

  Al agotarse un límite, la tarea termina y se informa al usuario.
- **Ámbito**: la tarea solo actúa sobre el proceso de la ventana inicial y las apps que abre o a
  las que cambia (`allowed_processes`). En modo `background` se fija además `target_window`.
- **Modo Control**: se pide `ui.request_control` al empezar. Si la persona lo deniega, la tarea
  sigue en `background`. Si en `background` el host devuelve `needs_control`, se pide la
  autorización y se reintenta en `control`.

## 4. Percepción

- **Captura en Windows** ([ADR-0004](adr/0004-captura-y-accesibilidad-windows.md)), en un hilo
  propio (`win/capture.rs`):
  - monitores: Desktop Duplication (DXGI) por salida, con dos `DwmFlush` antes de copiar para no
    servir un frame anterior. Lo que falle se rellena con GDI `BitBlt` (`SRCCOPY | CAPTUREBLT`);
  - ventanas: Windows Graphics Capture (Direct3D 11), con `PrintWindow` (`PW_RENDERFULLCONTENT`)
    de respaldo, aunque estén tapadas. Antes de capturar se rechazan las ventanas con
    `WDA_EXCLUDEFROMCAPTURE` y las minimizadas;
  - si el hilo se bloquea más de 3 s, la captura usa GDI/PrintWindow durante 30 s.
- **Control de cambios**: diferencia de miniaturas en escala de grises, independiente de la API de
  captura (`aeris-platform/src/pixels.rs`, `settle.rs`).
  - Cada frame lleva `change` (fracción cambiada) y, opcionalmente, `dirty` (regiones cambiadas).
  - `observe.settle` espera a que la pantalla esté quieta tras una acción.
- **Frames**: cada frame lleva `frame_id`, región física, `scale` y hora de captura.
  - El motor los pide con `observe.frame`, y el host los envía como media binaria.
  - El motor conserva los 16 más recientes (`session/frames.py`).
- **Coordenadas en el cable**: normalizadas a [0,1] respecto a un frame concreto. El host las
  convierte a píxeles físicos con su registro de frames. El proceso es consciente del DPI por
  monitor (*per-monitor v2*).
- **Elementos**: snapshot UI Automation (Windows) o AX (macOS) acotado, con ids `eN` dentro de
  cada snapshot `sN`. Se conservan los 8 snapshots más recientes. En Windows, UIA corre en un
  hilo MTA dedicado con un timeout de 12 s.
- **Revalidación antes de actuar** (invariante 5):
  - **Elementos**: la identidad es rol + `automation_id` (si se vio) + nombre, y se actúa sobre
    el rect **fresco**. Fuera de pantalla o con rect vacío → `stale`; deshabilitado →
    `element_disabled`; campo de contraseña → `refused`.
  - **Objetivos por punto**: se compara un parche de radio 24 px alrededor del punto entre el
    frame que vio el motor y una captura fresca. Si la fracción cambiada supera 0,15 o la
    diferencia media supera 20 → `stale`. La lógica está en `pixels.rs`; se aplica en
    `aeris-host/src/executor.rs` (⏳).
- **Contraseñas**: su valor nunca se lee. Además, el motor elimina `value` de esos campos al
  recibir el snapshot (`scrub_snapshot`) y nunca escribe en ellos.

## 5. Acción

### 5.1 Segundo plano (modo `background`, por defecto)

- Solo se usan patrones de accesibilidad (Invoke, Toggle, SelectionItem, ExpandCollapse, Value).
  El cursor del usuario no se mueve.
- **Escritura**:
  - `WM_CHAR` en los controles Edit y RichEdit clásicos;
  - si no, `ValuePattern` en un Edit sin saltos de línea cuyo valor actual no supere los 2000
    caracteres;
  - si no, `needs_control`, y el motor pide autorización para el modo Control.
- `focus` y `key` devuelven `needs_control`, porque no se pueden hacer sin input real.
- `switch_window` **no** activa la ventana: solo cambia el objetivo de la tarea.

### 5.2 Input real (modo `control`)

- Se usa `SendInput` y cada evento lleva `dwExtraInfo = 0xAE150001`. Así el monitor de entrada
  distingue el input de Aeris del input físico.
- **Ganchos de bajo nivel** (`WH_MOUSE_LL`, `WH_KEYBOARD_LL`, `win/events.rs`): solo se arman
  mientras hay una tarea. Si no se pueden instalar, el modo Control queda **bloqueado** (fallo
  cerrado).
- **Toma de control física**: el ratón se desplaza ≥ 6 px en una ráfaga de 300 ms, o hay un clic,
  rueda o tecla física. La tarea se **pausa**: no se cancela y no se revoca la autorización.
- **Esc×2** (en 600 ms) o la hotkey de parada → la tarea se **cancela**.
- **Parada de emergencia** → cancela la tarea, **revoca** el modo Control y aplica una gracia de
  1,5 s durante la cual se rechaza toda acción (`InterruptState`, `aeris-platform/src/policy.rs`).

### 5.3 Lanzar apps y URLs (`win/launch.rs`)

- **`open_app`** resuelve el nombre en este orden:
  1. App Paths del registro (HKCU y HKLM);
  2. `SearchPathW`, solo en los directorios **absolutos** del PATH (**nunca** el directorio
     actual);
  3. menú Inicio (`shell:AppsFolder`, por mejor coincidencia).

  Rechaza rutas, URLs, argumentos y los caracteres `\ / : " < > | * ? % ^ &`. Lanza con
  `ShellExecuteEx`, verbo `open`, sin argumentos, en un hilo STA y con un timeout de 20 s.
- **`open_url`**: solo `http://`, `https://` y `mailto:`, sin espacios ni comillas.

## 6. Modos de operación

| Modo | Qué hace | Quién lo aplica |
|---|---|---|
| Guide | Explica, señala (`ui.point`) y habla. Nunca inyecta input | Motor (prompt, runner, Safety Engine) + host (`mode_gate`: solo `wait`) |
| Preview | Produce el plan completo sin ejecutar. La tarea queda en `waiting_user`, y `plan.approve` la relanza en `background` o `control` | Motor (executor: pasos `proposed`) + host (`mode_gate`) |
| Background | Solo patrones de accesibilidad y escritura en segundo plano; el cursor queda libre | Host |
| Control | Ratón y teclado reales. Requiere que una persona lo autorice para la tarea (`ui.request_control`). El usuario recupera el control con cualquier input físico; Esc×2 cancela | Host |

## 7. Seguridad (resumen; ver [`docs/security.md`](security.md))

Dos capas independientes ([ADR-0005](adr/0005-seguridad-en-dos-capas.md)):

1. **Safety Engine (motor)**: política por modo y app, clasificación de riesgo, alineación con la
   petición del usuario (modelo de decisión), detección de inyección de prompt, límite de
   frecuencia y confirmaciones humanas. Si falla, bloquea la acción.
2. **Invariantes del host**: modo, contraseñas, apps excluidas, ventanas propias, integridad del
   proceso objetivo (UIPI), autorización de Control, guarda de ventana y proceso, revalidación,
   parada de emergencia y teclas prohibidas. No dependen del motor.

## 8. Comunicación

Ver [`docs/protocol.md`](protocol.md): JSON-RPC 2.0 bidireccional en
`ws://127.0.0.1:<puerto>/aeris/v1`, autenticación mutua HMAC, roles `host` y `control`, y media
binaria `AM` con cabecera JSON.

Entre la webview y el host no hay WebSocket: el shell de Tauri reenvía solo una lista permitida de
métodos (`UI_FORWARDABLE`) y las respuestas humanas a confirmaciones. Ver
[`docs/ui-bridge.md`](ui-bridge.md) y [ADR-0009](adr/0009-puente-ui-shell-host.md).

## 9. Rendimiento

- **Diferencias por miniaturas** para detectar cambios y estabilización. Capturas JPEG o PNG con
  borde máximo de 1280 px y calidad 80 por defecto. Las regiones sucias de Desktop Duplication
  llegarán con su implementación (brecha G2 de la Fase 4).
- **Streaming del modelo** con despacho por línea y corte temprano tras las acciones de
  transición.
- **Comandos instantáneos** locales, sin modelo.
- **Proveedores**: pool de conexiones HTTP, reintentos con backoff, *jitter* y `Retry-After`.
- **Telemetría por fase** (`telemetry/metrics.py`), en memoria (hasta 1000 muestras por métrica),
  con p50 y p95. Se consulta con `telemetry.summary`. Métricas:
  - modelo: `model_ttft_ms`, `model_total_ms`, `plan_turn_ms`;
  - percepción: `observe_ms`, `capture_ms`, `settle_ms`, `verify_ms`;
  - seguridad: `safety_ms`, `alignment_ms`, `confirm_wait_ms`;
  - ejecución: `act_roundtrip_ms`, `exec_ms`, `time_to_first_action_ms`, `instant_command_ms`,
    `task_total_ms`;
  - voz: `stt_ms`, `tts_first_audio_ms`.
- Las cifras medidas se registran en `docs/benchmarks.md`, con fecha y máquina.
