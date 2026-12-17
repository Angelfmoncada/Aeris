# ADR-0009: Puente UI ↔ shell ↔ host

- **Estado:** Aceptada
- **Fecha:** 2026-12-17

## Contexto

La UI (webview) tiene que hacer cuatro cosas:

- mostrar el estado del agente;
- lanzar órdenes;
- pedir y mostrar confirmaciones;
- conceder el modo Control.

Pero la webview es el componente con más superficie, porque renderiza contenido. Por tanto:

- no debe tener tokens;
- no debe poder hablar directamente con el motor;
- no debe poder fabricar aprobaciones sin una persona delante.

## Decisión

El contrato completo y normativo está en [`docs/ui-bridge.md`](../ui-bridge.md). Esta ADR solo
registra la decisión y no lo duplica. Sus puntos clave:

- La webview solo habla con el shell de Tauri, mediante comandos `invoke` y eventos
  `aeris://…`. Nunca abre el WebSocket del motor.
- El comando `engine_call` solo reenvía al motor los métodos de la lista permitida
  `UI_FORWARDABLE` (`native/aeris-protocol/src/methods.rs`):
  - sesión y tareas: `session.status`, `task.*` y `plan.approve`;
  - pantalla y voz: `screen.describe` y `voice.*`;
  - configuración y secretos: `settings.*`, `secrets.*` y `models.list`;
  - historial y telemetría: `history.*` y `telemetry.summary`.
- Las peticiones del motor `ui.confirm` y `ui.request_control` llegan a la UI como eventos. La
  UI responde con `confirm_reply` / `control_reply`, y el host empareja la respuesta por id.
- Las órdenes de seguridad tienen comandos propios, nunca reenviados al motor: `emergency_stop`
  y `set_consent`.
- El shell registra hotkeys globales por defecto:

  | Acción | Hotkey |
  |---|---|
  | Mostrar u ocultar el asistente | ctrl+alt+space |
  | Pulsar para hablar | ctrl+alt+v |
  | Pausa | ctrl+alt+p |
  | Parada de emergencia | ctrl+alt+end |

- Hay tres tipos de ventana: `main`, `assistant` y `overlay-<n>` (uno por monitor). Todas se
  crean con `contentProtected` y se excluyen de la captura.
- El trait `UiBridge` desacopla el host del shell, lo que permite probar el host sin Tauri.
- La webview puede **enviar** un secreto (`secrets.set`), pero nunca lo **recibe**:
  `secrets.status` solo devuelve `configured` y la fuente.

## Alternativas consideradas

| Alternativa | Por qué se descartó |
|---|---|
| La webview se conecta al WebSocket del motor | Expondría el token a la webview. Una UI comprometida podría hablar con el motor como `host` y aprobar acciones. |
| Darle a la webview un token con permisos limitados | Mismo riesgo, con más complejidad. |

## Consecuencias

- ✅ Webview sin secretos, como exige `CLAUDE.md` para TypeScript.
- ✅ Lista permitida explícita y en un solo sitio (`UI_FORWARDABLE`).
- ➖ Cada función nueva de la UI necesita su comando o evento. Si además llega al motor, hay que
  ampliar `UI_FORWARDABLE`.

## Verificación

- ⏳ Implementación en `aeris-host` y `desktop/`: en curso. Se verificará en la Fase 8, "Interfaz gráfica de Aeris" (ver
  [`docs/roadmap.md`](../roadmap.md)).
