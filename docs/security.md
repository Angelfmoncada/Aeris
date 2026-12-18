# Seguridad y privacidad de Aeris

Este documento describe lo que hace hoy el código, con referencias a los archivos. Lo que aún no
existe o no está verificado se marca con la leyenda de [`docs/PROGRESS.md`](PROGRESS.md):
✅ verificado en el SO con evidencia, 🟡 implementado sin verificar, ⏳ pendiente o en curso,
⛔ bloqueo real.

Decisiones relacionadas: [ADR-0005](adr/0005-seguridad-en-dos-capas.md) (dos capas),
[ADR-0002](adr/0002-protocolo-jsonrpc-websocket-hmac.md) (canal autenticado) y
[ADR-0009](adr/0009-puente-ui-shell-host.md) (webview sin secretos).

## 1. Modelo de amenazas

**Activos que se protegen:**

- control del ratón y del teclado del usuario;
- contenido de la pantalla;
- claves de API;
- historial;
- integridad de las apps del usuario, en especial operaciones destructivas, de pago o de cuenta.

| # | Amenaza | Mitigación principal | Dónde |
|---|---|---|---|
| T1 | **Inyección de prompt** desde contenido en pantalla (web, correo, documento) | Detección heurística, texto no confiable etiquetado en el prompt, subida de riesgo, alineación con la petición, confirmación humana | `engine/.../safety/injection.py`, `safety/policy.py`, `agent/executor.py` |
| T2 | Proceso local que se conecta al puerto del motor | Loopback, HMAC mutuo por rol, limitación de intentos | `engine/.../server/auth.py`, `ws_server.py` |
| T3 | Página web que intenta abrir el WebSocket (CSWSH) | Rechazo de toda petición con `Origin`, `Host` solo loopback, ruta fija | `server/ws_server.py` |
| T4 | Impostor que ocupa el puerto antes que el motor | El motor también prueba que conoce el token (`engine_proof`) | `server/auth.py`, `native/aeris-protocol/src/auth.rs` |
| T5 | Motor con un bug o manipulado | Invariantes del host que no dependen del motor | `native/aeris-platform/src/policy.rs` + adaptadores |
| T6 | Actuar sobre una UI que ya cambió | Revalidación de elementos y de parches de píxeles antes de actuar | `aeris-platform/src/elements.rs`, `pixels.rs`, `aeris-host/src/executor.rs` (⏳) |
| T7 | Escalada a procesos con más privilegios (UIPI) | Rechazo de objetivos con integridad mayor o desconocida | `aeris-platform-windows/src/win/process.rs`, `policy.rs` |
| T8 | Cliente MCP/CLI abusivo | Rol `control` restringido, captura y acciones desactivadas por defecto, sin aprobaciones | `server/handlers.py`, `mcp/server.py` |
| T9 | Fuga de secretos por logs, protocolo o webview | Almacén del SO, redacción en todos los logs, `secrets.status` sin valores, webview sin tokens | `config/secrets.py`, `util/redact.py`, `util/logsetup.py` |
| T10 | Captura o micrófono ocultos | Consentimiento, indicador visible, exclusión de las ventanas propias; las ventanas con `WDA_EXCLUDEFROMCAPTURE` se rechazan antes de capturarlas | `docs/ui-bridge.md`, `win/capture.rs`, `capture_dxgi.rs`, `capture_wgc.rs`, `capture_gdi.rs` |
| T11 | El usuario pierde el control del equipo | Toma de control física, Esc×2, hotkey de parada, parada de emergencia, liberación de teclas | `win/events.rs`, `aeris-platform/src/policy.rs` |
| T12 | Lanzar ejecutables arbitrarios o URLs peligrosas | `open_app` solo por nombre; `open_url` solo `http(s)` y `mailto` | `win/launch.rs`, `safety/rules.py` |

## 2. Dos capas independientes

```mermaid
flowchart TB
  SRC["Planner · comandos instantáneos · MCP action.execute · UI"] --> EX["ActionExecutor (motor)"]
  EX --> SA{"SafetyEngine.assess<br/>(nunca lanza; error → block)"}
  SA -- block --> X1["bloqueado"]
  SA -- allow/confirm --> AL{"riesgo high/critical:<br/>¿alineado con la petición?"}
  AL -- no --> X1
  AL -- sí --> CF{"¿confirm?"}
  CF -- sí --> UC["ui.confirm → persona en la UI del host<br/>(timeout 60 s = denegado)"]
  UC -- denegado --> X2["denegado"]
  UC -- aprobado --> RL
  CF -- no --> RL["rate limit (5/s, ráfaga 3)"] --> PT["ui.point intent"] --> ACT["act.execute + guard"]
  ACT --> HP{"Invariantes del host<br/>modo · ventana · guarda · revalidación"}
  HP -- rechazo --> X3["refused / stale / needs_control"]
  HP -- ok --> OS[("SO")]
```

Todas las fuentes de acciones pasan por el **mismo** `ActionExecutor`
(`engine/src/aeris_engine/agent/executor.py`) y el **mismo** `act.execute` del host.

## 3. Capa 1 — Safety Engine del motor

### 3.1 Evaluación de riesgo

`SafetyEngine.assess` está en `engine/src/aeris_engine/safety/policy.py`. Si falla internamente,
devuelve `block` con riesgo `critical` y motivo `safety_error` en lugar de lanzar una excepción.

| Situación | Resultado |
|---|---|
| Operaciones solo del motor (`say`, `plan`, `point`, `ask`, `done`, `fail`) | Permitidas: no producen input |
| Modo `guide` | **block** |
| App en primer plano excluida (salvo `open_app`, `open_url` y `switch_window`) | **block** (alto) |
| `type`/`set_value` en un campo de contraseña | **block** (crítico) |
| Texto con un comando peligroso (`rules.denied_typed_text`) | **block** (crítico) |
| Escribir en un terminal | medio |
| `type` con salto de línea o tecla Enter | según el control enfocado (`enter_risk`) |
| Otras teclas | `key_risk` |
| `open_url` con `allow_open_url = false` | **block** |
| `open_url` permitida | `url_risk` |
| `open_app` | `open_app_risk`: más riesgo para las herramientas del sistema |
| Cerrar una ventana | medio (puede perder trabajo sin guardar) |
| Clics, invoke, select, toggle, expand | `classify_text` del nombre del objetivo: envío, pago, borrado, cuenta o seguridad → alto; legal → medio. El título de la ventana suma, con un tope de medio |
| Arrastrar en el explorador de archivos | medio |
| Proceso fuera del ámbito de la tarea | alto (`scope`) |
| Cualquier otra acción | bajo; seguro solo para `wait`, `move`, `hover`, `scroll` y `focus` |
| Sospecha de inyección | sube un nivel el riesgo bajo, medio o alto |

Cómo se traduce el riesgo final en una decisión:

| Riesgo | Decisión |
|---|---|
| `critical` | **block** |
| `high` | **confirm** |
| `medium` | **confirm** solo si `safety.confirm_medium_risk = true` (por defecto `false`); si no, allow |
| `low` / `safe` | **allow** |

### 3.2 Alineación con la petición del usuario

Para riesgo alto o crítico, si `safety.goal_alignment_check = true` (por defecto) y hay un modelo
de decisión, el executor pregunta si la acción se sigue de la petición. Si la respuesta es no, la
acción se bloquea con el motivo "the action does not follow from the user's request"
(`agent/executor.py`, `agent/decision.py`).

### 3.3 Inyección de prompt

Lo implementa `engine/src/aeris_engine/safety/injection.py`:

- **Detección**: patrones en inglés, español, francés y alemán sobre el título de la ventana y los
  nombres y valores de los elementos.
- **Limpieza** (`clean_untrusted`): normaliza NFKC, elimina caracteres de ancho cero, bidi y de
  control, y trunca.
- **Prompt**: el árbol de elementos va dentro de `<elements untrusted="true">`. Si se sospecha una
  inyección, se añade una advertencia al mensaje.
- **Efecto**: sube un nivel el riesgo de las acciones (sección 3.1).
- La detección es **heurística**: reduce el riesgo, pero no lo elimina. La protección real son la
  confirmación humana y las invariantes del host.

### 3.4 Confirmaciones humanas

- El motor envía `ui.confirm` al host con `title`, `summary`, `risk`, `category`, `target_rect` y
  `timeout_s` (60 s).
- El resultado es `{approved, by}`, donde `by` vale `user`, `timeout`, `no_ui` o `stopped`.
  Cualquier valor distinto de una aprobación de la persona cuenta como **denegado**.
- Si se aprueba una confirmación de categoría `scope`, el proceso pasa a formar parte del ámbito
  de la tarea.
- Los clientes `control` **no tienen ningún método** para responder confirmaciones (invariante 3).

### 3.5 Límite de frecuencia y ámbito

- **Frecuencia**: *token bucket* de 5 acciones por segundo (`safety.rate_limit_per_sec`,
  configurable entre 0,5 y 50) con ráfaga de 3.
- **Ámbito de la tarea** (`allowed_processes`): el proceso de la ventana inicial, más las apps que
  la tarea abre o a las que cambia. En modo `background` se fija además `target_window`. El host
  recibe ambos como `ActGuard`.
- Antes de cada acción, el motor emite `ui.point` con estilo `intent` (1,5 s) para que la persona
  vea dónde va a actuar.

### 3.6 Si el sistema de seguridad falla

- **Requisito** (especificación del usuario e invariante 6 de `CLAUDE.md`): si el sistema de
  seguridad falla, **se suspende la ejecución**. Un fallo interno del Safety Engine (una
  excepción, que acaba en `safety_error`) debe suspender la tarea.
- **Implementado** (brecha G1 cerrada el 2026-12-17): si el Safety Engine lanza una excepción
  (en las reglas o al construir el contexto), el veredicto es `safety_error`:
  - el paso queda `blocked` y **nada** llega al host;
  - el motor emite `engine.error {code: "safety_error", task_id}` y avisa a la persona (`say`);
  - la tarea pasa a `paused`, sin más llamadas al planner hasta `task.resume`; al reanudar,
    vuelve a observar y replanifica con ese aviso;
  - lo mismo ocurre en el camino de los comandos instantáneos.
- Código: `safety/policy.py` (`safety_failure`, `SAFETY_ERROR`), `agent/executor.py`
  (evaluación con fallo cerrado + `StepOutcome.suspend`) y `agent/runner.py` (`_suspend`).
  Prueba: `engine/tests/test_orchestrator.py::test_a_failing_safety_check_suspends_the_task` (casos `rules` y `context`).

## 4. Capa 2 — Invariantes del host

Las invariantes del host no dependen de lo que pida el motor. La lógica pura vive en
`native/aeris-platform/src/`; la aplicación sobre el SO, en los adaptadores y en
`native/aeris-host` (⏳ en curso).

| Invariante | Regla | Archivo |
|---|---|---|
| Modo | `guide` y `preview` solo permiten `wait`. `control` exige una autorización vigente | `policy.rs` (`mode_gate`) |
| Ventanas de Aeris | Actuar sobre una ventana propia → `aeris_window` | `policy.rs` (`check_window`) |
| Apps excluidas | → `excluded_app` | `policy.rs` |
| Integridad (UIPI) | Integridad elevada **o desconocida** → `elevated_target` (fallo cerrado) | `policy.rs`, `win/process.rs` |
| Guarda de la tarea | Proceso fuera de `allowed_processes` → `refused`/`off_target`. Otra ventana del mismo pid vale. Si la ventana cambió por otro motivo → `stale`/`off_target` | `policy.rs` (`check_guard`) |
| Revalidación de elementos | La identidad es rol + `automation_id` (si se vio) + nombre, y se actúa sobre el rect **fresco**. Fuera de pantalla o rect vacío → `stale`. Deshabilitado → `element_disabled`. Contraseña → `refused` (`password_field`) | `elements.rs` (`revalidate`) |
| Revalidación por píxeles | Para objetivos por punto se compara un parche de radio 24 px alrededor del punto entre el frame que vio el motor y una captura fresca. Si la fracción cambiada supera 0,15 o la diferencia media supera 20 → `stale` | `pixels.rs` (`patch_bounds`, `compare_patch`, `PatchCheck::is_stale`); aplicado en `aeris-host/src/executor.rs` (⏳) |
| Teclas prohibidas | ctrl+alt+supr se deniega siempre | `keys.rs` (`host_denied_reason`) |
| Contraseñas en lectura | El valor de los campos de contraseña nunca se lee. Además, el motor borra `value` de esos campos al recibir el snapshot | `win/uia.rs`, `engine/.../session/host_link.py` (`scrub_snapshot`) |
| Lanzar apps | `open_app` busca en este orden: App Paths (HKCU/HKLM), solo los directorios **absolutos** del PATH (**nunca** el directorio actual) y el menú Inicio (`shell:AppsFolder`). Rechaza rutas, URLs, argumentos y los caracteres `\ / : " < > \| * ? % ^ &`. `ShellExecuteEx` con el verbo `open` y sin argumentos | `win/launch.rs` |
| Abrir URLs | Solo `http://`, `https://` y `mailto:`, sin espacios ni comillas | `win/launch.rs` |
| Segundo plano | `focus` y `key` → `needs_control`. `switch_window` no activa la ventana. La escritura usa `WM_CHAR` (Edit/RichEdit clásicos) o `ValuePattern` (Edit sin saltos de línea y con un valor actual de ≤ 2000 caracteres); si no es posible → `needs_control`, y el motor pide autorización de Control | `win/input.rs`, `win/uia.rs` |

## 5. Modos de operación

| Modo | Qué hace | Quién lo aplica |
|---|---|---|
| `guide` | Explica, señala (`ui.point`) y habla. **Nunca** inyecta input | Prompt + runner + `SafetyEngine` (block) + host (`mode_gate`) |
| `preview` | Genera el plan completo sin ejecutar nada (pasos `proposed`). La tarea queda en `waiting_user`, y `plan.approve` (solo el host) la relanza en `background` o `control` | Executor + host (`mode_gate`) |
| `background` (por defecto) | Solo patrones de accesibilidad y escritura en segundo plano. El cursor del usuario queda libre | Host |
| `control` | Ratón y teclado reales. Exige que la persona lo autorice para la tarea (`ui.request_control`). Si se deniega, la tarea baja a `background`. Si en `background` algo devuelve `needs_control`, el motor pide la autorización y reintenta | Host (autorización) + motor (petición) |

## 6. Toma de control física y parada de emergencia

Implementado en `native/aeris-platform-windows/src/win/events.rs` (ganchos y hotkeys) y
`native/aeris-platform/src/policy.rs` (`InterruptState`).

| Evento | Detección | Efecto |
|---|---|---|
| **Toma de control** | Ratón desplazado ≥ 6 px en una ráfaga de 300 ms, clic, rueda o tecla física | Pausa la tarea (`user.interrupt` `takeover`). **No** la cancela **ni** revoca la autorización de Control |
| **Esc×2** | Dos pulsaciones de Esc en 600 ms | Cancela la tarea (`escape`) |
| **Hotkey de parada** | Hotkey global registrada con `RegisterHotKey` y `MOD_NOREPEAT` | Cancela la tarea (`stop_hotkey`) |
| **Hotkey de pausa** | Hotkey global | Alterna pausa y reanudación (`pause_hotkey`) |
| **Parada de emergencia** | Hotkey (por defecto ctrl+alt+end) o comando `emergency_stop` de la UI | Cancela la tarea, **revoca** el modo Control y aplica una gracia de 1,5 s (`STOP_GRACE_MS`) durante la cual se rechaza toda acción (`emergency_stopped`). Para el motor es un error fatal y cancela la tarea |

Cómo se separa el input de Aeris del input físico:

- **Ganchos LL** (ratón y teclado): solo se arman mientras hay una tarea. Si no se pueden instalar,
  el modo Control queda **bloqueado** (fallo cerrado).
- **Input propio**: cada evento de `SendInput` lleva `dwExtraInfo = 0xAE150001`, y el monitor de
  entrada lo ignora.
- **Teclas atascadas**: el adaptador puede soltar todas las teclas que Aeris tenga pulsadas
  (`release_all`, en `win/input.rs`). El schema prevé comunicarlas al motor en
  `user.interrupt.released`. Que el host lo haga en cada interrupción está ⏳ en curso en
  `aeris-host`.

## 7. Secretos

| Qué | Cómo |
|---|---|
| Claves de API | Almacén del SO con `keyring` (Credential Manager en Windows, Keychain en macOS), servicio `Aeris` (`engine/src/aeris_engine/config/secrets.py`). Si no hay almacén, se leen de variables de entorno, pero `secrets.set` exige el almacén |
| Variables de entorno reconocidas | `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`/`GOOGLE_API_KEY`, `OPENROUTER_API_KEY`, `DEEPGRAM_API_KEY`, `CARTESIA_API_KEY`, `ELEVENLABS_API_KEY`, `AERIS_COMPATIBLE_API_KEY` |
| Protocolo de salida | `secrets.status` solo devuelve `configured: true/false` y la fuente. **Nunca** el valor |
| Logs | `RedactingFilter` en todos los handlers (`util/logsetup.py`). Redacta los valores registrados y los patrones de clave (`util/redact.py`). Rotación: `engine.log`, 5 MB × 3. `httpx`, `httpcore` y `websockets` quedan en nivel WARNING para no volcar cabeceras |
| Token del host | Viaja por stdin, nunca por argumentos ni por el entorno en producción, y es nuevo en cada arranque |
| Token de `control` | `%LOCALAPPDATA%\Aeris\control.json`, escrito de forma atómica. En POSIX con permisos 0600; en Windows hereda la ACL del perfil del usuario. Se borra al salir |
| Webview | Nunca recibe tokens ni claves. Puede **enviar** una clave (`secrets.set`) pero no leerla |
| Clientes HTTP de proveedores | Sin redirecciones automáticas. Para loopback (Ollama/LM Studio) no se usa la configuración de proxy del entorno (`trust_env=false`) |

## 8. Privacidad y consentimiento

- **Sin captura oculta** (invariante 8):
  - La captura y el micrófono solo se activan con consentimiento (`set_consent`, ver
    `docs/ui-bridge.md`) y con un indicador visible.
  - El estado se publica en `host.state` (`capture_active`, `mic_active`).
- **Ventanas propias fuera de la captura** (invariante 7):
  - `WDA_EXCLUDEFROMCAPTURE` en Windows (✅ verificado E2E con ventanas del testbed);
  - `sharingType = .none` en macOS (⛔ sin Mac).
- **Voz continua**: exige `voice.continuous_consent = true` y que la frase vaya dirigida a Aeris
  (palabra de activación `aeris`, o el juicio `is_addressed`).
- **A dónde va la voz** (`engine/src/aeris_engine/voice/recognizers.py`): el micrófono solo se
  abre cuando la persona lo pide. El audio va al reconocedor que nombra `VoiceStream.stt`, y la
  UI lo muestra. Con `stt = auto` (por defecto) es el proveedor del modelo principal, que ya
  recibe la pantalla, o Whisper local. Si el reconocedor elegido está en la nube y no tiene
  clave, lo sustituye ese mismo proveedor. Una elección local (`whisper_local`,
  `whisper_server`) nunca se sustituye por la nube. `stt = off` desactiva el reconocimiento.
- **Historial** (`engine/src/aeris_engine/memory/store.py`):
  - SQLite con WAL y `secure_delete`, en `%LOCALAPPDATA%\Aeris\aeris.db`;
  - guarda tareas, pasos y mensajes **redactados**; **nunca** capturas ni audio;
  - se poda a `privacy.history_days` (30);
  - `history.clear` lo borra todo y ejecuta `VACUUM`;
  - `privacy.store_history = false` lo desactiva.
- **Telemetría**: solo en memoria (latencias y recursos). No se persiste ni sale del equipo.
- **Apps excluidas por defecto**: `keepass.exe`, `keepassxc.exe`, `1password.exe`,
  `bitwarden.exe`, `lastpass.exe`.
- **Clientes externos** (rol `control`: MCP/CLI): `privacy.mcp_allow_capture = false` y
  `privacy.mcp_allow_actions = false` por defecto, y el motor aplica (`server/handlers.py`):
  - `task.start` exige `mcp_allow_capture` en cualquier modo y además `mcp_allow_actions` en
    `background` y `control`; si falta → `-32002`.
  - `session.status` omite la ventana en primer plano sin `mcp_allow_capture`, y omite
    `active_task` cuando la tarea la inició la persona.
  - `task.get`, `task.list` y `task.cancel` solo ven las tareas que inició un cliente `control`
    en la ejecución actual del motor: `task.get` → `-32004`, `task.list` sin historial,
    `task.cancel` → `ok: false`.
  - Las confirmaciones y la autorización del modo Control siguen siendo exclusivas de la
    persona en la UI del host (invariante 3).
  - Los métodos solo-host (`plan.approve`, `task.pause`, `task.resume`, `settings.*`,
    `secrets.*`, etc.) rechazan a un cliente `control` en tres capas: el `RpcPeer` (roles del
    schema), `Handlers.dispatch` (repite ese chequeo) y el propio handler (`plan_approve`,
    `task_pause` y `task_resume` aplican las mismas puertas y el filtro por origen que
    `task.start`). Un par del motor **sin rol** se niega a servir métodos con roles: el fallo es
    cerrado.
- **Respuestas a confirmaciones y a la petición de Control** (shell, `desktop/src-tauri`):
  - Las comprobaciones no viven solo en la página. La shell solo acepta una aprobación si llega
    desde `main` o `assistant`, con esa ventana visible y enfocada, y como pronto 500 ms después
    de mostrar la pregunta. Así, un script en una webview no puede aprobar una pregunta que nadie
    está mirando.
  - Una confirmación que reutiliza el id de otra pendiente se deniega sin mostrarse. Así, el texto
    en pantalla siempre corresponde a la pregunta que responde el clic.
  - Intro nunca aprueba, sea cual sea el riesgo, porque el riesgo lo informa el motor.
  - Los textos del motor se muestran como «descritos por el asistente», sin caracteres de control
    ni bidi y sin saltos de línea.
- **Consentimiento guardado**: `consent.json` (en `%APPDATA%\app.aeris.desktop`) no tiene
  protección de integridad. Un proceso del mismo usuario podría marcar el consentimiento como dado
  antes del siguiente arranque. El indicador de captura sigue visible y la revocación es
  inmediata. Está pendiente pedir la reconfirmación o firmar el archivo con DPAPI/Keychain.
- **Motor alternativo**: `AERIS_ENGINE_PROGRAM` y `AERIS_ENGINE_ARGS` solo se aceptan en builds de
  desarrollo. En release se ignoran, para que un cambio de entorno no sustituya el programa que
  recibe el secreto del handshake.
- **Lo que ve el motor de la ventana activa**: el host filtra `host.state.foreground` y
  `ActResult.foreground` con el mismo criterio (`perception::visible_window` en
  `native/aeris-host`): nada sin consentimiento de pantalla, nunca ventanas de Aeris, y sin
  título ni `exe_path` para apps excluidas.
- **Proveedores en la nube**: si se usan, reciben las capturas y el árbol de elementos de cada
  turno. Para no enviar nada fuera del equipo, hay que usar proveedores locales (Ollama,
  LM Studio) y STT/TTS locales o nativos.

## 9. Verificación

| Área | Estado | Evidencia |
|---|---|---|
| Safety Engine, inyección, reglas, bloqueo ante fallo interno | ✅ | `engine/tests/test_safety.py` (29 pruebas, incluida `test_fail_closed`), 2026-12-17 |
| Suspender la ejecución si falla el sistema de seguridad | ✅ | `engine/tests/test_orchestrator.py::test_a_failing_safety_check_suspends_the_task`: 2 passed (`rules`, `context`), 2026-12-17 (E-016) |
| Handshake HMAC, roles, rechazos de origen | ✅ | `engine/tests/test_server_auth.py` (18), `test_protocol_contract.py` (62), `aeris-protocol` (9 + 5) |
| Lógica de invariantes del host | ✅ | `aeris-platform` (33 pruebas) |
| Permisos de clientes `control` (captura/acciones, visibilidad de tareas, MCP con las mismas reglas) | ✅ | `test_control_client_rules` y `test_mcp_bridge_uses_the_same_rules`: 2 passed, 2026-12-17 (E-015) |
| Métodos solo-host cerrados a `control` en las tres capas; par sin rol → rechazo | ✅ | `test_orchestrator.py::test_host_only_methods_refuse_control_clients_at_every_layer` y `test_protocol_contract.py::test_an_engine_peer_without_a_role_refuses_role_restricted_methods`: passed, 2026-12-17 (E-023; repetido por la sesión de UI y docs a las 17:10 UTC) |
| Filtro de ventana activa del host (consentimiento, ventanas propias, apps excluidas) | ✅ | `aeris-host` `perception::tests::the_engine_sees_no_own_window_and_no_excluded_details`: ok, 2026-12-17 |
| Rechazo en campo de contraseña, elemento obsoleto, rutas/URLs/argumentos en `open_app` | ✅ | E2E `aeris-testbed` (reportado por la responsable del núcleo, 2026-12-17) |
| Exclusión de captura (`WDA_EXCLUDEFROMCAPTURE`) | ✅ | E2E `aeris-testbed` |
| Monitor de entrada y entrada real | 🟡 | Hay que repetirlo con el escritorio inactivo |
| Toma de control física y Esc×2 físico | 🟡 | Solo verificable a mano |
| Integración de las invariantes en `aeris-host` | ⏳ | En curso |
| Respuestas a confirmaciones y Control: ventana visible y enfocada, 500 ms, id duplicado denegado | ✅ | `aeris-desktop`: `approvals_wait_for_the_arming_delay`, `a_repeated_pending_confirm_id_is_refused_and_the_first_stays`, `a_reused_pending_confirm_id_is_refused_and_never_shown`, `only_the_visible_focused_dialog_window_may_approve` (73 passed, 2026-12-17); UI: Intro nunca aprueba y texto saneado (128 passed) |
| Ventanas webview excluidas de la captura | ✅ / 🟡 | `GetWindowDisplayAffinity` = 0x11 (`WDA_EXCLUDEFROMCAPTURE`) en `main`, `assistant` y `overlay-0` al arrancar la app (E-026). Falta una captura de prueba sobre la webview |
| Todo macOS | ⛔ | Sin hardware |

## 10. Riesgos residuales conocidos

- La detección de inyección es heurística. La última barrera es la confirmación humana para el
  riesgo alto.
- En modo Control, el input real va a la ventana en primer plano. Si el usuario cambia de ventana
  sin tocar ratón ni teclado (por ejemplo, porque otra app roba el foco), la protección es la
  guarda de ventana y proceso del host.
- La captura usa Desktop Duplication y Windows Graphics Capture, con GDI/PrintWindow de
  respaldo ([ADR-0004](adr/0004-captura-y-accesibilidad-windows.md)). Riesgos residuales:
  - WGC muestra el borde amarillo del sistema unos 100 ms en cada captura de ventana;
  - si el hilo de captura se bloquea más de 3 s, la captura usa GDI/PrintWindow durante 30 s.
    Con ese respaldo, algunas apps compuestas por GPU pueden salir en negro: el agente "no ve"
    esas ventanas y no actúa con información visual;
  - sin verificar: el escritorio seguro (UAC, pantalla de bloqueo), varios monitores, salidas
    rotadas y contenido DRM real.
- Sin firma de código (⛔), el sistema operativo no puede comprobar la integridad de los binarios
  distribuidos.
- Una webview comprometida que esté visible y enfocada todavía podría aprobar después de 500 ms.
  La defensa es que no haya ejecución de scripts: CSP `script-src 'self'`, ningún HTML sin
  escapar y ningún contenido remoto.
- macOS: `macOSPrivateApi` (ventanas transparentes) usa APIs privadas. Impide distribuir por la
  Mac App Store y puede romperse con una actualización del sistema.
- En macOS 15, `NSWindow.sharingType = none` ya no impide que otras apps de grabación capturen
  las ventanas de Aeris. Las capturas del propio Aeris sí excluyen su app (ScreenCaptureKit
  filtra por aplicación). No está verificado en hardware (⛔ B1).
