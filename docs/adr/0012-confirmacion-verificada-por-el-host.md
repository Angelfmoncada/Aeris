# ADR-0012: El host confirma las acciones sensibles dentro de `act.execute`

- **Estado:** Propuesta
- **Fecha:** 2026-12-17

## Contexto

Hoy solo el motor (capa 1 de [ADR-0005](0005-seguridad-en-dos-capas.md)) decide si un paso necesita
la confirmación de una persona. Esa decisión vive en `engine/src/aeris_engine/safety/rules.py`
(palabras de envío, pago, borrado, cuenta y seguridad; riesgo de Enter según el foco; combinaciones
de teclas) y en `policy.py`. Para preguntar, el motor llama a `ui.confirm`. Si la persona aprueba,
envía después el `act.execute`.

El host (capa 2) ya garantiza que **la respuesta** es humana:

- la shell solo acepta `by: user` desde una ventana visible y con foco, con 500 ms de armado, y
  Enter nunca aprueba;
- `ui_flow::confirm` solo aprueba con `by: user` y nunca para una tarea detenida.

El problema es que la pregunta y la acción van por separado:

1. **Sin segunda red.** Si el motor no pregunta, el host ejecuta. Eso pasa con un error del
   clasificador, con una fuente de acciones que se salte el paso o con un motor engañado por la
   pantalla.
2. **Sin vínculo.** El texto de `ui.confirm` lo escribe el motor, y el host no sabe qué acción se
   aprobó. Un motor inyectado podría preguntar "¿Guardar el borrador?" y gastar la aprobación en
   "Enviar el pago". El diálogo ya avisa de que el texto lo describe el asistente y que Aeris no lo
   verificó, justo por eso.

El host no puede deducir el riesgo de `UiConfirmParams`: no lleva la acción.

## Decisión

### 1. La pregunta forma parte de la acción

La confirmación de una acción ocurre **dentro de** `act.execute`, en el host. Así la aprobación queda
ligada por construcción a la acción que se ejecuta, y el host no guarda ninguna aprobación.

- `ActRequest` gana `confirm`, opcional: `{category, risk, reason, timeout_s}`. El motor lo envía
  cuando su propio veredicto es "confirmar", en lugar de llamar antes a `ui.confirm`.
- El host pregunta cuando llega `confirm` **o** cuando su propio clasificador marca la acción como
  sensible. En ese segundo caso usa su categoría, riesgo `high` y 60 s.
- Hay una sola pregunta por acción, aunque el motor y el host la consideren sensibles los dos.
- **El riesgo del host es un mínimo.** Si su clasificador salta, el riesgo del diálogo es el mayor
  entre el del motor y el del host. Si el motor no envió categoría, se usa la del host. Así un motor
  manipulado no puede presentar un pago como riesgo `low`.
- El host acota `confirm.timeout_s` entre 15 y 300 s. Con eso el motor no puede dejar un diálogo
  abierto para siempre ni hacerlo caducar antes de que una persona lo lea.

### 2. Lo que ve la persona

`UiConfirmParams` gana `verified`, opcional: `{action, element?, role?, app?, keys?, text?}`.

- Son hechos que el host saca de la acción y del snapshot revalidado, no del texto del motor.
- `keys` es la combinación canónica (por ejemplo `ctrl+enter`).
- `text` es un adelanto de lo que `type` va a escribir: como mucho unos 200 caracteres, con los
  saltos de línea mostrados como ⏎. En un envío, la persona ve qué se envía, no solo que se pulsará
  Enter.
- El nombre del elemento, el título y el texto vienen de la app: no son de fiar aunque los haya
  leído el host. El host recorta su longitud y quita los caracteres de control y bidireccionales.
  La UI además los pasa por `gateText`.
- Van estructurados para que la UI los traduzca. La UI dice lo que Aeris comprobó (el objetivo y la
  app), por ejemplo "Aeris comprobó: pulsar «Enviar» (botón) en outlook.exe". No dice que sepa qué
  hace el botón.
- `target_rect` es el rectángulo del elemento, para resaltarlo.
- `summary` sigue siendo la descripción del asistente, con su aviso. Si pregunta solo el host, es
  una frase del host.
- El `confirm_id` lo genera el host con su propio prefijo (`h_`), para no chocar con los del motor.

### 3. Tiempo y estado en el motor

- Antes de preguntar, el host envía la notificación `act.confirming {action_id, timeout_s}`.
- El motor alarga el plazo de esa petición (`asyncio.Timeout.reschedule`) y emite el `task.step`
  `awaiting_confirmation`, como hoy.
- Para las acciones sin pregunta, el plazo normal no cambia: un host colgado se sigue detectando
  enseguida.

### 4. Resultado

- **Aprobada** (`by: user` y tarea activa): el host revalida el objetivo y ejecuta esa misma
  acción. Si el objetivo cambió mientras el diálogo estaba abierto, responde `stale_target` y no
  ejecuta nada.
- **Denegada, sin respuesta, tarea detenida o diálogo retirado:** `refused` con el código nuevo
  `not_confirmed`. El mensaje dice cuál de los casos fue. El motor lo trata como hoy trata "no
  aprobado por la persona", y no reintenta.
- **Diálogo retirado** (`ui.dismiss`) cuando:
  - se detiene la tarea;
  - hay parada de emergencia;
  - se desconecta el motor;
  - la persona toma el control físico;
  - se revoca o caduca la autorización del modo Control.

### 5. Una sola lista de términos

Las raíces de las categorías de riesgo alto pasan de `rules.py` a
`protocol/sensitive-terms.v1.json`. El motor la carga y el host la incrusta con `include_str!`; una
prueba de contrato en cada lado comprueba que leen el mismo archivo. Contiene:

- raíces de `send`, `payment`, `delete`, `account` y `security`, en minúsculas y sin acentos;
- raíces de redacción de mensajes para Enter: mensaje/message, responder/reply,
  comentario/comment, chat, "escribe un"/"type a";
- procesos de mensajería y combinaciones de teclas de riesgo alto (por ejemplo `shift+delete`).

### 6. Clasificación en el host

Módulo nuevo `aeris-host/src/sensitive.rs`. Una acción es sensible cuando:

- es `click`, `double_click`, `invoke`, `toggle`, `select` o `expand` sobre un **elemento**, resuelto
  del snapshot revalidado, cuyo nombre contiene un término de riesgo alto;
- es `key`/`hotkey` con una combinación de la lista;
- es `enter`, o `type` con salto de línea, y el foco está en un campo cuyo nombre contiene una raíz
  de redacción, o en una app de mensajería.

### 7. Todas las fuentes y la cadena de confianza

El planner, los comandos instantáneos, MCP y la UI pasan por el mismo `act.execute`, así que las
cubre a todas. La cadena queda explícita:

1. la shell solo emite `by: user` con las tres puertas de arriba;
2. el host solo acepta `by: user`;
3. el host ejecuta solo la acción por la que preguntó.

`ui.confirm` sigue en el protocolo, pero el ejecutor del motor deja de usarlo para acciones:
queda obsoleto y se retirará en otra ADR.

## Alternativas consideradas

- **Aprobación guardada con un `confirm_id` de la tarea** (primer borrador de esta ADR). Descartada:
  no liga la aprobación a la acción, y un motor inyectado puede gastarla en otra.
- **Guardar un resumen criptográfico de la acción aprobada en `ui.confirm`.** Funciona, pero mantiene
  dos llamadas y un estado guardado, y el texto del diálogo seguiría siendo del motor.
- **Que el host pregunte por su cuenta y el motor también.** Con la lista compartida, casi toda
  acción sensible tendría dos diálogos.
- **Que el motor firme un "token de aprobación".** No: aquí el motor es la parte de la que no se
  quiere depender.
- **Pedir confirmación para toda acción en modo Control.** Demasiada fricción: la persona acabaría
  aprobando sin leer.
- **Copiar las listas de palabras en Rust.** Divergirían con el tiempo.

## Consecuencias

- Cambio de protocolo compatible: dos campos opcionales (`ActRequest.confirm`,
  `UiConfirmParams.verified`), una notificación (`act.confirming`) y un código (`not_confirmed`).
- El flujo de confirmación del motor se simplifica a una sola petición.
- La detección por texto del host es heurística. Los botones renombrados, los iconos sin nombre y
  los objetivos por píxel no se pueden clasificar en el host. Para ellos solo cuenta la pregunta que
  pide el motor, además de las invariantes que ya existen. Esa pregunta, cuando la hay, ya queda
  ligada a la acción.
- Las pruebas del motor que simulan `ui.confirm` pasan a simular `act.execute` con `confirm`.

## Verificación

⏳ Pendiente. Se implementará después del commit en curso, con estas pruebas:

- `host_link`:
  - una acción sensible sin `confirm` también pregunta;
  - aprobada, se ejecuta una sola vez y exactamente esa acción;
  - denegada, sin respuesta o detenida, da `not_confirmed` y no ejecuta;
  - un objetivo que cambia durante el diálogo da `stale_target`;
  - una toma de control o la parada de emergencia retiran el diálogo;
  - `verified` sale del snapshot y no del texto del motor, y llega recortado y sin caracteres de
    control ni bidireccionales;
  - un `confirm` de riesgo `low` sobre un pago sube a `high`;
  - `timeout_s` fuera de 15–300 s queda acotado.
- Motor:
  - el veredicto "confirmar" viaja en `act.execute`;
  - `act.confirming` alarga el plazo y emite `awaiting_confirmation`;
  - `not_confirmed` no se reintenta.
- Contrato: los ejemplos nuevos validan en Rust y en Python, y los dos leen el mismo
  `sensitive-terms.v1.json`.
