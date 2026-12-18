# Protocolo Aeris v1

Este documento se deriva del contrato real. Si este documento y el schema difieren, **manda el
schema**.

| Fuente | Ruta |
|---|---|
| Contrato (JSON Schema 2020-12) | [`protocol/aeris-protocol.v1.schema.json`](../protocol/aeris-protocol.v1.schema.json) |
| Ejemplos de mensajes | [`protocol/examples/messages.json`](../protocol/examples/messages.json) |
| Ejemplos de media binaria | [`protocol/examples/media.json`](../protocol/examples/media.json) |
| Implementación Python | `engine/src/aeris_engine/protocol/` (`rpc.py`, `media.py`, `schema.py`), `server/` |
| Implementación Rust | `native/aeris-protocol/src/` (`auth.rs`, `methods.rs`, tipos) |
| Pruebas de contrato | `engine/tests/test_protocol_contract.py`, `native/aeris-protocol/tests/contract.rs` |

Las decisiones de diseño están en [ADR-0002](adr/0002-protocolo-jsonrpc-websocket-hmac.md).

## 1. Transporte

- **Endpoint** (`x-endpoint`): `ws://127.0.0.1:{port}/aeris/v1`. Escucha solo en loopback, en un
  puerto efímero.
- **Versión** (`x-version`): 1.
- **Opciones del servidor** (`engine/src/aeris_engine/server/ws_server.py`):
  - sin compresión;
  - tamaño máximo de mensaje = tamaño máximo de trama binaria + 64 KiB;
  - cola de entrada de 64 mensajes;
  - ping cada 20 s.
- **Rechazos antes del handshake**:
  - cualquier petición con cabecera `Origin`, es decir, iniciada desde un navegador (defensa
    contra *Cross-Site WebSocket Hijacking*);
  - una cabecera `Host` que no sea loopback → HTTP 403;
  - una ruta distinta de `/aeris/v1` → HTTP 404.
- **Concurrencia**: como máximo 16 peticiones en curso por conexión. A partir de ahí, el motor
  responde `-32003 busy`. Las notificaciones salientes se encolan, con un máximo de 256.

### Descubrimiento del puerto y tokens

| Rol | Cómo obtiene el cliente el puerto y el token |
|---|---|
| `host` | El host lanza el motor y le pasa por stdin una primera línea `{"host_token":"<64 hex>"}`. Alternativas de desarrollo: variable `AERIS_HOST_TOKEN` (`--host-token env`) o sin token (`--host-token none`). El motor escribe `AERIS_READY {"port":…,"pid":…,"version":"…"}` en stdout y **termina cuando se cierra su stdin**. |
| `control` | El motor genera un token aleatorio y lo escribe de forma atómica en `%LOCALAPPDATA%\Aeris\control.json` como `{port, token, pid, path}`. En POSIX el archivo tiene permisos 0600. Al salir, el motor lo borra si el `pid` coincide. `--no-control` lo desactiva. |

CLI del motor: `aeris-engine serve|mcp|doctor|version`. `serve` acepta `--port`,
`--host-token stdin|env|none`, `--no-control`, `--mock` y `--log-level`.

## 2. Autenticación mutua (HMAC-SHA256)

```mermaid
sequenceDiagram
  participant C as Cliente (host o control)
  participant E as Aeris Engine
  C->>E: WebSocket upgrade (sin Origin, Host loopback, /aeris/v1)
  E-->>C: auth.challenge {nonce (64 hex), engine_version, protocol {min:1, max:1}}
  C->>E: session.hello {protocol, role, client, proof, capabilities, displays}
  Note over E: proof == HMAC(token_rol, "aeris/v1/client\n"+role+"\n"+nonce)?<br/>comparación en tiempo constante
  E-->>C: result {session_id, engine_version, proof, capabilities, default_mode}
  Note over C: verifica proof == HMAC(token_rol, "aeris/v1/engine\n"+role+"\n"+nonce)
```

- `client_proof = hex(HMAC-SHA256(token_del_rol, "aeris/v1/client\n" + role + "\n" + nonce))`
- `engine_proof = hex(HMAC-SHA256(token_del_rol, "aeris/v1/engine\n" + role + "\n" + nonce))`
- El cliente tiene **5 s** para enviar `session.hello`, y tiene que ser su **primer** mensaje.
- Si el handshake falla, el motor responde con un error JSON-RPC y cierra con el código
  WebSocket **1008**:

  | Fallo | Error |
  |---|---|
  | El primer mensaje no es `session.hello` | `-32600 invalid_request` |
  | `session.hello` no cumple el schema, o la versión de protocolo no está soportada | `-32602 invalid_params` |
  | Prueba incorrecta, o rol sin token configurado | `-32001 unauthorized` |

- Limitación de intentos: 5 fallos libres en 60 s; después, espera creciente de hasta 5 s.
- El cliente **debe** verificar la prueba del motor. Así detecta a un proceso que haya ocupado el
  puerto haciéndose pasar por el motor.
- Los vectores de prueba HMAC son los mismos en Python y en Rust (pruebas de contrato).

## 3. Roles y sesiones

| | `host` | `control` |
|---|---|---|
| Quién | Aeris Host, dentro de Aeris Desktop | Servidor MCP (`aeris-engine mcp`), CLI y agentes externos |
| Token | El del sidecar (stdin), nuevo en cada arranque | El de `control.json` |
| Sesiones | Una. Un host nuevo sustituye al anterior (el motor lo registra en el log) | Varias |
| Recibe notificaciones del motor | Sí, todas | No: consulta el estado con `task.get` / `task.list` |
| Responde a peticiones del motor | Sí: `observe.*`, `act.execute`, `ui.*`, `speech.native` | No |
| Puede aprobar confirmaciones o conceder Control | Solo como respuesta a `ui.confirm` / `ui.request_control`, emitida por una persona en la UI | **Nunca** |

Si un cliente invoca un método fuera de su rol, recibe `-32002 forbidden_for_role`.

`task.start` con rol `control` devuelve `-32003 busy` si ya hay una tarea activa. En cambio, una
`task.start` del host sustituye la tarea activa.

## 4. Métodos

La columna "Roles" sale de `x-methods.*.roles`. "Petición" espera una respuesta; "Notificación",
no.

### 4.1 Cliente → motor: peticiones

| Método | Roles | Params → Result | Para qué |
|---|---|---|---|
| `session.hello` | host, control | `SessionHelloParams` → `SessionHelloResult` | Handshake (sección 2) |
| `session.status` | host, control | `Empty` → `SessionStatus` | Si hay host conectado, modo por defecto, tarea activa, ventana en primer plano, autorización de Control |
| `task.start` | host, control | `TaskStartParams` → `TaskRef` | Inicia una tarea: `text` (≤ 4000), `mode`, `source` (`text`/`voice`/`mcp`/`ui`), `language`, `target_window` |
| `task.cancel` | host, control | `TaskCancelParams` → `OkResult` | Cancela una tarea |
| `task.get` | host, control | `TaskRef` → `TaskSummary` | Estado de una tarea |
| `task.list` | host, control | `ListParams` → `TaskList` | Tareas en memoria |
| `screen.describe` | host, control | `DescribeParams` → `DescribeResult` | Describe la pantalla, con una pregunta opcional |
| `telemetry.summary` | host, control | `Empty` → `TelemetrySummary` | Latencias p50/p95 y recursos |
| `task.pause` / `task.resume` | host | `TaskRef` → `OkResult` | Pausa o reanuda la tarea |
| `plan.approve` | host | `PlanApproveParams` → `TaskRef` | Aprueba el plan de una tarea en modo `preview` y la ejecuta en `background` o `control` |
| `voice.start` / `voice.stop` | host | `VoiceStartParams` → `VoiceStream` / `VoiceStopParams` → `OkResult` | Voz: `push_to_talk` o `continuous`. `VoiceStream.stt` dice qué reconocedor transcribe (puede no ser el elegido; ver abajo). Sin ninguno utilizable: `-32008` con `data.reason = "stt_unconfigured"` |
| `settings.get` / `settings.update` | host | `Empty` / `SettingsPatch` → `SettingsDoc` | Configuración (TOML) |
| `secrets.set` / `secrets.delete` | host | `SecretSetParams` / `SecretRef` → `SecretStatus` | Guarda o borra una clave en el almacén del SO |
| `secrets.status` | host | `Empty` → `SecretStatusList` | Solo `configured` y la fuente; **nunca** el valor |
| `models.list` | host | `ModelsListParams` → `ModelsList` | Modelos de un proveedor |
| `history.list` / `history.clear` | host | `ListParams` → `TaskList` / `Empty` → `CountResult` | Historial persistente |
| `screen.capture` | control | `ScreenCaptureParams` → `ScreenCaptureResult` | Captura de pantalla para clientes externos (`max_edge` ≤ 2560) |
| `screen.elements` | control | `ObserveElementsParams` → `ElementSnapshot` | Árbol de accesibilidad para clientes externos |
| `action.execute` | control | `ActionExecuteParams` → `ActionExecuteResult` | Ejecuta una línea de acción del planner a través del **mismo** executor y motor de seguridad |

Permisos de los clientes `control` (`engine/src/aeris_engine/server/handlers.py`):

- Si `privacy.mcp_allow_capture` es `false` (valor por defecto), `screen.capture`,
  `screen.elements`, `screen.describe` y `task.start` (en cualquier modo: toda tarea observa la
  pantalla) responden `-32002`, y `session.status` omite `foreground`.
- Si `privacy.mcp_allow_actions` es `false` (valor por defecto), `action.execute` y `task.start`
  en modo `background` o `control` responden `-32002`.
- Un cliente `control` solo ve y cancela las tareas que inició un cliente `control` durante la
  ejecución actual del motor: `task.get` responde `-32004` para las demás, `task.list` las omite
  (y nunca incluye el historial guardado), `task.cancel` devuelve `ok: false` y `session.status`
  omite `active_task` si la tarea activa es de la persona.
- Sin host conectado, los métodos que lo necesitan responden `-32008 unavailable`.

Reconocedor de voz de `voice.start` (`engine/src/aeris_engine/voice/recognizers.py`):

- Se usa el elegido en `voice.stt` si puede funcionar: tiene su clave o está instalado. Si es
  un servicio en la nube y no puede, lo sustituye el proveedor del modelo principal
  (`models.planner`), si también transcribe (Gemini u OpenAI): ya recibe la pantalla y las
  peticiones. Después, Whisper local, si está instalado. Una elección local (`whisper_local`,
  `whisper_server`) nunca se sustituye por un servicio en la nube. Con `auto` (valor por
  defecto) se empieza por el proveedor principal; con `off` no hay reconocimiento.
- `VoiceStream.stt` dice cuál transcribe, para que la UI muestre a qué servicio va el audio.
- Si ninguno puede funcionar, responde `-32008` con `data.reason = "stt_unconfigured"`, y el
  mensaje remite a Ajustes → Voz.

El estado de `ActionExecuteResult` puede ser `ok`, `failed`, `refused`, `stale`,
`needs_control`, `blocked` (motor de seguridad) o `denied` (la persona no lo aprobó).

### 4.2 Cliente → motor: notificaciones (solo `host`)

| Método | Params | Para qué |
|---|---|---|
| `host.state` | `HostState` | Ventana en primer plano, cursor, monitores, `control_authorized`, `capture_active`, `mic_active` |
| `user.interrupt` | `UserInterrupt` | `kind`: `takeover` (el usuario tomó el control físico → pausa), `escape` (Esc×2 → cancela), `stop_hotkey` (→ cancela), `pause_hotkey` (alterna pausa). `released`: teclas que el host soltó |

### 4.3 Motor → host: peticiones

| Método | Params → Result | Para qué |
|---|---|---|
| `observe.frame` | `ObserveFrameParams` → `FrameRef` | Pide un frame (`display_id` o `window_id`, `max_edge` 256–4096, `format`, `quality` 30–100). El host envía la imagen como media binaria `screen_frame` y responde con su `frame_id`. El motor espera la imagen en su `FrameStore`, que conserva los 16 últimos frames |
| `observe.elements` | `ObserveElementsParams` → `ElementSnapshot` | Snapshot de accesibilidad acotado (`max_nodes` 10–2000, `max_depth` 1–64). El motor borra `value` en los campos de contraseña (`scrub_snapshot`) |
| `observe.settle` | `ObserveSettleParams` → `SettleResult` | Espera a que la pantalla se estabilice desde `since_ms` (`timeout_ms` ≤ 15000, `quiet_ms` ≤ 5000) |
| `apps.list` | `Empty` → `WindowList` | Ventanas de nivel superior |
| `act.execute` | `ActRequest` → `ActResult` | Ejecuta una acción (sección 5) |
| `ui.confirm` | `UiConfirmParams` → `UiConfirmResult` | Confirmación humana: `approved` y `by` (`user`, `timeout`, `no_ui`, `stopped`) |
| `ui.request_control` | `UiRequestControlParams` → `UiRequestControlResult` | Pide a la persona autorización para el modo Control en esta tarea |
| `speech.native` | `SpeechNativeParams` → `OkResult` | Voz nativa del SO (SAPI / AVSpeech) |

### 4.4 Motor → cliente: notificaciones

`auth.challenge` va a cualquier cliente que se conecte. El resto solo va a la sesión `host`.

| Método | Params | Para qué |
|---|---|---|
| `auth.challenge` | `AuthChallenge` | Inicio del handshake |
| `ui.point` / `ui.clear` | `UiPoint` / `Empty` | Overlay: `pointer`, `highlight`, `pulse` o `intent` (la intención antes de actuar) |
| `agent.status` | `AgentStatus` | `idle`, `listening`, `thinking`, `acting`, `waiting_user`, `paused`, `speaking`, `error`, y la fase del ciclo |
| `task.updated` | `TaskSummary` | Cambios de estado de una tarea (`queued`, `running`, `waiting_user`, `paused`, `completed`, `failed`, `cancelled`) |
| `task.step` | `TaskStep` | Un paso: `proposed`, `blocked`, `awaiting_confirmation`, `running`, `ok`, `failed`, `refused`, `stale` o `skipped`, más riesgo, vía y `exec_ms` |
| `say` | `Say` | Texto que Aeris dice o muestra. Hoy el motor envía cada mensaje completo (`final: true`) con un `utterance_id` nuevo (`agent/runner.py`), sin streaming. La UI agrupa por `utterance_id` |
| `transcript` | `Transcript` | Transcripción parcial o final del micrófono |
| `audio.stop` | `AudioStop` | Corta la reproducción (*barge-in*) |
| `engine.error` | `EngineError` | Error del motor no ligado a una petición |

## 5. Acciones (`act.execute`)

`ActRequest = {action_id: "a<n>", task_id, mode, action, guard?}`

| `op` | Campos | Notas |
|---|---|---|
| `click` | `target`, `button` (`left`/`right`/`middle`), `count` | |
| `move` | `target` | |
| `drag` | `from`, `to` | |
| `scroll` | `direction` (`up`/`down`/`left`/`right`), `amount`, `target?` | |
| `type` | `text`, `target?` | |
| `key` | `keys` (p. ej. `ctrl+s`), `repeat?` | El host rechaza combinaciones prohibidas (ctrl+alt+supr) |
| `invoke`, `toggle`, `select`, `expand`, `collapse`, `focus` | `target` (`ElementTarget`) | Patrones de accesibilidad |
| `set_value` | `target` (`ElementTarget`), `text` | |
| `open_app` | `name` | Sin rutas, URLs ni argumentos (ver la sección 4 de [`docs/security.md`](security.md)) |
| `open_url` | `url` | Solo `http://`, `https://` y `mailto:` |
| `switch_window` | `window_id` / `title` / `process` | |
| `window` | `action` (`minimize`/`maximize`/`restore`/`close`), `window_id?` | |
| `wait` | `ms` | |

**Objetivos** (`Target`):

- `ElementTarget {element: "e<n>", snapshot: "s<n>"}`: un elemento de un snapshot concreto.
- `PointTarget {point: [x, y] normalizado a [0,1], frame: "f<n>"}`: un punto de un frame
  concreto. El host lo convierte a píxeles físicos con su registro de frames.

**Guarda** (`ActGuard`): `{window_id?, allowed_processes?}` es el ámbito de la tarea. Si el
objetivo cae fuera, el host devuelve `refused` / `off_target`, o `stale` si cambió la ventana.

**Resultado** (`ActResult`):

- `status`:
  - `ok`;
  - `failed`;
  - `refused` (una invariante del host lo impidió);
  - `stale` (el objetivo ya no es válido);
  - `needs_control` (en segundo plano no se puede hacer; hace falta el modo Control).
- `via`: `uia_invoke`, `uia_toggle`, `uia_select`, `uia_expand`, `uia_collapse`, `uia_focus`,
  `uia_value`, `uia_scroll`, `input_mouse`, `input_keyboard`, `shell`, `window_api` o `none`.
- `error.code` (`ActErrorCode`):

| Código | Significado |
|---|---|
| `stale_target` | El elemento o el parche de píxeles cambió |
| `element_not_found` | El id no existe en el snapshot |
| `element_disabled` | El elemento está deshabilitado |
| `password_field` | Escribir o leer en un campo de contraseña |
| `excluded_app` | La app está en la lista de exclusión |
| `aeris_window` | El objetivo es una ventana de Aeris |
| `elevated_target` | El proceso objetivo tiene una integridad mayor o desconocida (UIPI) |
| `permission_denied` | El sistema no concedió a Aeris un permiso de privacidad: Accesibilidad, Grabación de pantalla o Micrófono en macOS; micrófono en Windows. El mensaje dice cuál falta y dónde concederlo |
| `mode_forbidden` | El modo no permite la acción (`guide`/`preview` solo admiten `wait`) |
| `control_not_authorized` | Modo Control sin autorización vigente |
| `off_target` | Fuera de la ventana o de los procesos de la guarda |
| `user_interrupted` | El usuario tomó el control (la tarea se pausa) |
| `emergency_stopped` | Parada de emergencia (la tarea se cancela) |
| `timeout` | El host no completó la acción a tiempo |
| `invalid_action` | Acción mal formada |
| `not_supported` | Sin implementación en este SO o en este modo |
| `platform_error` | Error de la API del SO |
| `launch_failed` | `open_app`/`open_url` no se pudo lanzar |

## 6. Media binaria

Los mensajes binarios del WebSocket usan esta trama (`x-media`):

```
'A' 'M' | version u8 = 1 | kind u8 | header_len u32 big-endian | cabecera JSON UTF-8 | payload
```

| `kind` | Nombre | Dirección | Cabecera |
|---|---|---|---|
| 1 | `screen_frame` | host → motor | `FrameHeader`: `frame_id`, `captured_ms` (epoch ms), `width`, `height`, `format` (`jpeg`/`png`), `region` (rect físico), `scale` (píxeles de frame por píxel físico), `change`, `dirty[]`, `cursor`, `reason` (`stream`/`request`/`heartbeat`), `display_id`/`window_id` |
| 2 | `audio_in` | host → motor | `AudioInHeader`: `stream_id`, `seq`, `ts_ms`, `sample_rate` (16000/24000/48000), `channels` = 1, `encoding` = `pcm_s16le`, `level_db` |
| 3 | `audio_out` | motor → host | `AudioOutHeader`: `stream_id`, `seq`, `sample_rate` (16000/22050/24000/44100/48000), `channels` = 1, `encoding` = `pcm_s16le`, `last` |

Límites: la cabecera ocupa como máximo **16 KiB** (16384 bytes) y la trama completa como máximo
**16 MiB** (16777216 bytes). Una trama mal formada (firma, versión, tipo, longitud o cabecera
inválidos) se descarta y queda registrada en el log. La conexión no se cierra.

## 7. Errores JSON-RPC (`x-error-codes`)

| Código | Nombre | Cuándo |
|---|---|---|
| -32700 | `parse_error` | JSON inválido |
| -32600 | `invalid_request` | No es JSON-RPC 2.0 válido, o sesión ya establecida |
| -32601 | `method_not_found` | Método desconocido, o en la dirección equivocada |
| -32602 | `invalid_params` | Los params no cumplen el schema, o la operación no aplica |
| -32603 | `internal_error` | Error interno |
| -32001 | `unauthorized` | Prueba HMAC incorrecta, o rol sin token |
| -32002 | `forbidden_for_role` | Método no permitido para el rol, o desactivado para clientes `control` por la configuración de privacidad |
| -32003 | `busy` | Demasiadas peticiones en curso, o ya hay una tarea (rol `control`) |
| -32004 | `not_found` | Tarea u objeto inexistente |
| -32005 | `safety_blocked` | Bloqueado por el motor de seguridad |
| -32006 | `timeout` | Se agotó el tiempo |
| -32007 | `cancelled` | Cancelado |
| -32008 | `unavailable` | Función no disponible: sin host conectado ("Aeris Desktop is not connected"), sin modelo configurado o sin almacén de claves |

## 8. Capacidades

| Lado | Capacidades |
|---|---|
| Cliente (`session.hello.capabilities`) | `capture`, `capture.window`, `elements`, `input`, `input.background`, `audio.in`, `audio.out`, `speech.native`, `overlay`, `confirm` |
| Motor (`SessionHelloResult.capabilities`) | `tasks`, `guide`, `preview`, `background`, `control`, `instant`, `describe`, `voice`, `history` |

Un host sin `confirm` no puede mostrar confirmaciones. En ese caso el motor trata las acciones que
las necesitan como no aprobadas (`no_ui`).

## 9. Reglas de cambio

1. Primero se cambian el schema y los ejemplos de `protocol/`.
2. Después, Python (`engine/`) y Rust (`native/aeris-protocol`).
3. Por último, las pruebas de contrato de los dos lados.
4. Si el cambio no es compatible, se sube `protocol.max` y se mantiene la compatibilidad con
   `protocol.min` mientras haga falta.
