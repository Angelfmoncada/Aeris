# Puente UI ↔ shell ↔ host de Aeris Desktop

Contrato entre la webview (React/TypeScript, `desktop/src/`), el shell nativo
(`desktop/src-tauri/`, Rust, Tauri 2) y `aeris-host` (biblioteca Rust: cliente del motor,
ejecutor seguro, captura, audio, hotkeys de plataforma). La webview **nunca** habla con el
motor directamente, **nunca** recibe tokens ni claves y **nunca** concede una confirmación
o el modo Control sin una acción humana explícita en su propia interfaz.

Los tipos de carga útil (`UiConfirmParams`, `TaskStep`, `AgentStatus`, …) son los de
`protocol/aeris-protocol.v1.schema.json` (`$defs`). Este documento define el transporte
Tauri (comandos `invoke` y eventos `listen`), la API de `aeris-host` que usa el shell y los
tipos propios.

## 1. API de `aeris-host` (la usa el shell)

```rust
pub type UiFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

pub trait UiBridge: Send + Sync + 'static {
    /// Notificaciones para la UI: agent.status, task.updated, task.step, say, transcript,
    /// engine.error, audio.stop, ui.point, ui.clear, y las propias del host:
    /// "ui.dismiss" {kind: "confirm"|"control", confirm_id?, task_id} y
    /// "host.hotkey" {action: "push_to_talk"|"toggle_assistant", pressed: bool}.
    fn notify(&self, method: &str, params: &serde_json::Value);
    /// ui.confirm: solo una persona responde. El host aplica timeout_s y la cancelación.
    fn confirm(&self, params: UiConfirmParams) -> UiFuture<UiConfirmResult>;
    /// ui.request_control: autorización explícita del modo Control para una tarea.
    fn request_control(&self, params: UiRequestControlParams) -> UiFuture<UiRequestControlResult>;
    /// Estado del host (enlace con el motor, indicadores de captura/micrófono, interrupciones).
    fn host_status(&self, status: &HostStatus);
}

pub fn start(config: HostConfig, ui: Arc<dyn UiBridge>) -> Result<HostHandle, HostError>;
// Se llama dentro del runtime tokio de Tauri y vuelve enseguida; el estado del enlace
// llega después por UiBridge::host_status.

impl HostHandle {
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, HostError>;
    // Solo métodos del rol host; nunca screen.capture / screen.elements / action.execute.
    // voice.start / voice.stop los intercepta el host (consentimiento de micrófono,
    // captura cpal, frames audio_in) y luego los reenvía al motor.
    pub fn emergency_stop(&self);
    pub fn exclude_from_capture(&self, native_window: isize) -> Result<(), HostError>;
    pub fn set_consent(&self, screen: bool, microphone: bool);
    pub fn set_hotkeys(&self, map: HotkeyMap) -> Vec<HotkeyFailure>;
    // acciones: "emergency_stop", "pause", "push_to_talk", "toggle_assistant".
    pub fn status(&self) -> HostStatus;
    pub async fn shutdown(self);
}
```

Cuando una confirmación o solicitud de control vence o su tarea termina, el host responde
al motor (`by: "timeout"` / `"stopped"`) y llama `notify("ui.dismiss", …)`: el shell
descarta la petición pendiente y cierra el diálogo en todas las ventanas.

**Hotkeys:** todas las registra el host a nivel de plataforma (funcionan aunque la webview
esté oculta o bloqueada). `emergency_stop` y `pause` los gestiona el host; `push_to_talk` y
`toggle_assistant` llegan al shell como `host.hotkey` y el shell actúa por sí mismo
(mostrar/ocultar el asistente; `voice.start`/`voice.stop` al pulsar/soltar). El shell **no**
registra atajos globales por su cuenta.

## 2. Ventanas

| Etiqueta | Página | Rol | Propiedades |
|---|---|---|---|
| `main` | `index.html` | Conversación, tareas, historial, ajustes, onboarding | Barra de título propia, redimensionable |
| `assistant` | `assistant.html` | Asistente flotante compacto (estado, entrada rápida, pausar/detener, confirmaciones) | Sin marco, transparente, siempre encima, sin barra de tareas |
| `overlay-<n>` | `overlay.html` | Señalización (`ui.point` / `ui.clear`) sobre el monitor `n` | Transparente, siempre encima, ignora el cursor, sin foco, sin barra de tareas |

- **Una ventana overlay por monitor** (cada una con su factor de escala). El shell enruta
  cada `ui.point` al overlay cuyo monitor contiene el punto o el centro del rectángulo
  (`ui.clear` a todos). Las coordenadas de `UiPoint` son **píxeles físicos de pantalla**
  en Windows y **puntos globales** en macOS (espacio de entrada del SO); la página overlay
  las convierte a píxeles CSS con su posición exterior y su `scaleFactor`.
- **Todas** las ventanas de Aeris se excluyen de la captura (invariante 7): opción de
  ventana `contentProtected` de Tauri y, con el host enlazado, además
  `HostHandle::exclude_from_capture(hwnd)`. Si cualquiera de las dos falla, el shell emite
  `aeris://warning` con `code: "capture_exclusion_failed"` y la UI lo muestra.

## 3. Comandos (`invoke`)

Todos devuelven `Promise`. Los errores llegan como `BridgeError`:

```ts
type BridgeErrorCode =
  | "engine_unavailable"   // no hay host/motor enlazado o conectado
  | "forbidden_method"     // método fuera de la lista permitida
  | "rpc_error"            // error JSON-RPC del motor (ver rpc_code)
  | "timeout"
  | "not_found"            // confirm_id / request_id desconocido o ya resuelto
  | "invalid_params"
  | "internal";
interface BridgeError { code: BridgeErrorCode; message: string; rpc_code?: number }
```

| Comando | Argumentos | Resultado | Notas |
|---|---|---|---|
| `engine_call` | `{ method, params }` | resultado JSON-RPC | Lista permitida: `task.start`, `task.cancel`, `task.pause`, `task.resume`, `task.get`, `task.list`, `plan.approve`, `screen.describe`, `voice.start`, `voice.stop`, `settings.get`, `settings.update`, `secrets.set`, `secrets.delete`, `secrets.status`, `models.list`, `history.list`, `history.clear`, `telemetry.summary`, `session.status`. Otro → `forbidden_method`. |
| `confirm_reply` | `{ confirm_id, approved }` | `null` | Responde un `ui.confirm` pendiente (`by: "user"`). |
| `control_reply` | `{ request_id, granted }` | `null` | Responde un `ui.request_control` pendiente. |
| `emergency_stop` | `{}` | `null` | Cancela la tarea, suelta teclas/botones, revoca el control. |
| `host_status` | `{}` | `HostStatus` | También llega por evento. |
| `set_consent` | `{ screen, microphone }` | `HostStatus` | Consentimiento explícito; el shell lo persiste y lo aplica al host. Sin consentimiento no hay captura ni micrófono. |
| `get_desktop_config` | `{}` | `DesktopConfig` | Preferencias locales de la UI. |
| `set_desktop_config` | `{ patch }` | `{ config: DesktopConfig, hotkey_failures: HotkeyFailure[] }` | Fusiona, valida, persiste (JSON en el directorio de configuración); si cambian los atajos llama `set_hotkeys`, y si cambia `capture_target` llama `set_capture_target`. |
| `restart_engine` | `{}` | `null` | Reintenta arrancar el motor (`HostHandle::restart_engine`) cuando `engine.state` es `failed`. |
| `app_info` | `{}` | `{ version, platform: "windows"\|"macos"\|"linux", arch }` | |
| `show_window` / `hide_window` | `{ label: "main" \| "assistant" }` | `null` | |
| `quit_app` | `{}` | `null` | Apaga el host (y el motor) y sale. |

`secrets.set` es el único camino por el que una clave cruza la webview, y solo de ida (el
usuario la escribe). Ningún comando devuelve valores de secretos: `secrets.status` solo
informa `configured` y `source`.

## 4. Eventos (`listen`)

| Evento | Carga | Destino |
|---|---|---|
| `aeris://notify` | `{ method, params }`, `method` ∈ `agent.status`, `task.updated`, `task.step`, `say`, `transcript`, `engine.error`, `audio.stop`, `host.hotkey` | `main`, `assistant` |
| `aeris://overlay` | `{ method: "ui.point" \| "ui.clear", params }` | el `overlay-<n>` que corresponda (`ui.clear` a todos) |
| `aeris://confirm` | `{ params: UiConfirmParams }` | `main`, `assistant` (el shell muestra y enfoca `assistant`) |
| `aeris://control` | `{ request_id, params: UiRequestControlParams }` | `main`, `assistant` |
| `aeris://resolved` | `{ kind: "confirm" \| "control", id, outcome: "approved" \| "denied" \| "dismissed" }` | `main`, `assistant` (cierra el diálogo en todas las ventanas) |
| `aeris://host-status` | `HostStatus` | todas |
| `aeris://warning` | `{ code, message }` | `main`, `assistant` |

- `host.hotkey` llega **siempre** con `pressed: true` (`RegisterHotKey` no informa las
  sueltas): `push_to_talk` es un **conmutador** (pulsar = `voice.start`, pulsar otra vez =
  `voice.stop`), tanto en el atajo global como en el botón de la UI.
- Los avisos del host (`host.warning {code, message}`, p. ej. `input_monitor_failed`: sin
  detección de toma de control el modo Control se deniega) los reemite el shell como
  `aeris://warning`, igual que `capture_exclusion_failed` y los fallos de atajos. La UI los
  muestra de forma visible hasta que el usuario los cierra.
- Errores conocidos de `engine_call` que la UI trata explícitamente: `rpc_code` -32002 en
  `voice.start` / `screen.describe` = falta el consentimiento de micrófono / pantalla;
  -32008 en `voice.start` = entrada de voz aún no disponible en esta build.

## 5. Tipos

```ts
type EngineState = "starting" | "connected" | "reconnecting" | "stopped" | "failed";

interface HostStatus {                         // lo serializa aeris-host
  engine: { state: EngineState; message?: string; version?: string };
  consent: { screen: boolean; microphone: boolean };
  capture_active: boolean;                     // indicador visible obligatorio
  mic_active: boolean;                         // indicador visible obligatorio
  control_task_id?: string;                    // tarea con autorización de Control vigente
  input_monitor_armed: boolean;
  paused_task_id?: string;                     // tarea pausada por toma de control física
  last_interrupt?: { kind: string; [k: string]: unknown };
}

type HotkeyAction = "emergency_stop" | "pause" | "push_to_talk" | "toggle_assistant";
type HotkeyMap = Record<HotkeyAction, string>;  // formato de teclas del protocolo
interface HotkeyFailure { action: HotkeyAction; combo: string; message: string }

interface DesktopConfig {
  theme: "system" | "light" | "dark";
  language: "auto" | "es" | "en";
  onboarding_done: boolean;
  default_mode: "guide" | "preview" | "background" | "control";
  hotkeys: HotkeyMap;
  assistant_position?: { x: number; y: number };
  capture_target: { kind: "auto" } | { kind: "display"; id: string } | { kind: "window"; id: string };
}
```

Valores por defecto de atajos: `toggle_assistant` = `ctrl+alt+space`, `push_to_talk` =
`ctrl+alt+v`, `pause` = `ctrl+alt+p`, `emergency_stop` = `ctrl+alt+end` (formato canónico
del protocolo `^[a-z0-9]+(\+[a-z0-9]+)*$`, modificadores en orden `ctrl`, `alt`, `shift`,
`win`). La UI debe tolerar campos adicionales en `HostStatus`.

## 6. Estado sin host o sin motor

Mientras `aeris-host` no esté enlazado, o el motor no arranque, `engine_call` devuelve
`engine_unavailable` y `HostStatus.engine.state` es `stopped` o `failed` con un `message`
saneado. La UI lo muestra con claridad y no simula respuestas.
