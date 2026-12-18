# ADR-0005: Seguridad en dos capas independientes con fallo cerrado

- **Estado:** Aceptada
- **Fecha:** 2026-12-17

## Contexto

Un agente que actúa sobre el sistema operativo puede fallar de tres maneras:

- ser **manipulado** por contenido de la pantalla (inyección de prompt en una web, un correo o un
  documento);
- **equivocarse** al actuar sobre coordenadas o elementos que ya no existen;
- ser **usado** por clientes externos (MCP, CLI) con intenciones distintas a las del usuario.

Ninguna capa por sí sola cubre las tres.

## Decisión

### Capa 1 — Safety Engine del motor

Vive en `engine/src/aeris_engine/safety/` y en el executor de `agent/executor.py`. Aplica:

- política por modo y por app;
- clasificación de riesgo por reglas y por el texto del objetivo;
- alineación con la petición del usuario: para riesgo alto o crítico se consulta al modelo de
  decisión;
- detección de inyección de prompt;
- confirmación humana;
- límite de frecuencia de acciones.

`SafetyEngine.assess` **nunca lanza excepciones**: si algo falla internamente, devuelve `block`
con riesgo crítico y motivo `safety_error`.

### Capa 2 — Invariantes del host

Viven en `native/aeris-platform/src/policy.rs`, `elements.rs`, `pixels.rs` y `keys.rs`, más los
adaptadores por SO. Comprueban:

- que el modo permita la acción;
- campos de contraseña;
- apps excluidas;
- ventanas de Aeris;
- integridad del proceso objetivo (UIPI): una integridad desconocida se trata como elevada y se
  rechaza;
- la autorización del modo Control;
- la guarda de ventana y proceso de la tarea;
- revalidación de elementos y de parches de píxeles;
- parada de emergencia;
- combinaciones de teclas prohibidas (ctrl+alt+supr).

Estas invariantes **no dependen del motor**.

### Reglas comunes

- **Un solo canal.** El planner, los comandos instantáneos, MCP (`action.execute`) y la UI pasan
  por el mismo `ActionExecutor` del motor y el mismo `act.execute` del host.
- **Aprobaciones solo humanas.** Las peticiones `ui.confirm` y `ui.request_control` solo las
  responde el host, desde su UI. El rol `control` no tiene ningún método para aprobar.
- **Fallo cerrado** ante cualquier duda:

  | Situación | Resultado |
  |---|---|
  | Error del motor de seguridad | La acción se bloquea y la tarea se suspende (`paused`) hasta que la persona la reanude; implementado y verificado (brecha G1 cerrada, E-016 en `docs/PROGRESS.md`) |
  | No se pueden instalar los ganchos de entrada | Modo Control bloqueado |
  | Integridad del proceso desconocida | Rechazo |
  | No hay UI para confirmar (`no_ui`) | Denegado |
  | La confirmación agota su tiempo (60 s) | Denegado |

## Alternativas consideradas

| Alternativa | Por qué se descartó |
|---|---|
| Seguridad solo en el motor | Un motor comprometido o con un bug lo anula todo. |
| Seguridad solo en el host | El host no tiene el contexto semántico (petición del usuario, texto del objetivo) para valorar el riesgo. |
| *Sandbox* del SO (cuenta aparte, AppContainer) | Incompatible con automatizar las apps del usuario. Queda como posible endurecimiento futuro. |

## Consecuencias

- ✅ Defensa en profundidad. Cada capa se prueba por separado.
- ➖ Algunas reglas se repiten a propósito en las dos capas (contraseña, apps excluidas, modo).
- ➖ Los falsos positivos se traducen en confirmaciones adicionales para el usuario.

## Verificación

| Capa | Estado | Evidencia |
|---|---|---|
| Capa 1 | ✅ | `engine/tests/test_safety.py`, 29 pruebas |
| Capa 2, lógica pura | ✅ | `aeris-platform`, 33 pruebas |
| Capa 2, rechazos reales | ✅ | E2E en `aeris-testbed`: contraseña, rutas, URLs y argumentos |
| Integración en `aeris-host` | ⏳ | En curso |

Más detalle en [`docs/security.md`](../security.md).
