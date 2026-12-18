# ADR-0013: Modo en vivo: conversación de voz y pantalla en tiempo real

- **Estado:** Propuesta
- **Fecha:** 2026-12-17

## Contexto

Hoy la voz de Aeris va por turnos:

1. el micrófono del host envía `audio_in`;
2. el motor detecta el final del turno (VAD) y transcribe (STT);
3. el planner observa la pantalla y decide las acciones;
4. el TTS responde.

Cada paso suma latencia. La persona solo puede interrumpir de dos formas:

- cortando la voz (barge-in);
- iniciando otra tarea.

No hay conversación mientras Aeris trabaja.

Existen modelos *realtime* que reciben audio e imágenes y devuelven audio y llamadas a funciones,
con detección de turnos en el servidor. Datos comprobados en la documentación de los proveedores el
2026-12-17:

| | OpenAI Realtime API | Gemini Live API |
|---|---|---|
| Transporte | WebSocket `wss://…/v1/realtime?model=…`, cabecera `Authorization: Bearer` | WebSocket `…BidiGenerateContent?key=…`; el primer mensaje es `setup` |
| Configuración | `session.update` con `type: "realtime"`, `instructions`, `audio.input/output.format`, `turn_detection`, `tools` | `setup` con modelo, modalidades, instrucciones, `tools.functionDeclarations` |
| Audio de entrada | PCM 16 bits, **solo 24 000 Hz**, `input_audio_buffer.append` en base64 | PCM 16 bits LE, cualquier frecuencia declarada en el MIME (`audio/pcm;rate=…`) |
| Audio de salida | `response.output_audio.delta` (PCM 24 kHz) | `serverContent.modelTurn.parts[].inlineData` (PCM 24 kHz) |
| Imágenes | `conversation.item.create` con `input_image` (data URL PNG/JPEG); `conversation.item.delete` borra ítems | `realtimeInput.video` con JPEG |
| Funciones | Llamadas en la respuesta; resultado con `function_call_output` + `response.create` | `toolCall` → `toolResponse`; `toolCallCancellation` anula llamadas |
| Interrupción | `input_audio_buffer.speech_started`; `response.cancel` | `serverContent.interrupted` |
| Límites | — | Sin `contextWindowCompression`, audio+video dura **2 min** (solo audio, 15 min); la conexión dura unos 10 min y avisa con `goAway` |

Una trampa importante: OpenAI emite `response.function_call_arguments.done` **también cuando la
respuesta se interrumpe o se cancela**. Ejecutar al recibirlo actuaría sobre una orden que la
persona acaba de cortar.

Las invariantes que no pueden romperse:

- el motor nunca inyecta input;
- todas las fuentes de acciones van por el mismo motor de seguridad y el mismo canal;
- solo una persona en la UI del host confirma y autoriza;
- nada de captura oculta;
- fallo cerrado.

## Decisión

### 1. El motor es dueño de la sesión en vivo

El motor abre la conexión con el proveedor. Ahí viven las claves y la capa 1 de seguridad
([ADR-0005](0005-seguridad-en-dos-capas.md)). El host no gana capacidades nuevas y hace lo de
siempre:

- micrófono (`audio_in`);
- reproducción (`audio_out`);
- captura bajo petición (`observe.frame`, `observe.elements`);
- ejecución (`act.execute`), con sus propias invariantes.

### 2. Inicio y fin

- `voice.start {mode: "live", sample_rate: 24000}` abre una sesión ligada al stream del micrófono.
  El enum de `mode` crece; `voice.start` ya es solo del rol `host`, así que un cliente MCP o la CLI
  nunca abren una sesión en vivo.
- El motor rechaza el inicio en estos casos:
  - `FORBIDDEN` sin `live.consent`;
  - `UNAVAILABLE` sin modelo `models.live`, sin clave del proveedor o sin las capacidades del host
    `audio.in` y `capture`;
  - `INVALID_PARAMS` si la frecuencia no es 24 000 Hz.
- `voice.stop` termina la sesión. La parada de emergencia ya cierra el micrófono en el host y manda
  `voice.stop {cancel: true}`.
- **Nuevo** `voice.ended {stream_id, reason}` (motor → host). El motor lo envía cuando termina la
  sesión por su cuenta:
  - error del proveedor;
  - tiempo máximo;
  - inactividad;
  - `goAway` sin reanudación.

  El host cierra entonces el micrófono y avisa a la UI. Sin este mensaje, el micrófono seguiría
  abierto sin nadie que lo escuche.

### 3. Adaptadores propios, sin SDK

Paquete `engine/src/aeris_engine/live/`:

- un protocolo neutral `LiveConnection`:
  - órdenes `send_audio`, `send_frame`, `send_text`, `send_tool_result`, `cancel`, `close`;
  - eventos: audio, voz de la persona detectada, transcripciones, llamada a función, fin de turno,
    interrupción, aviso de cierre y error;
- dos adaptadores sobre el cliente de `websockets`, que el motor ya usa:
  - OpenAI y compatibles con su protocolo realtime;
  - Gemini Live, siempre con `contextWindowCompression.slidingWindow`.

Las URL salen de `providers.*_base`, con la misma regla de esquema seguro que el resto de
proveedores. La clave de Gemini va en la URL, como manda su API, así que esa URL nunca se escribe en
un log.

Los proveedores sin API realtime (Anthropic, OpenRouter, Ollama, LM Studio) no ofrecen modo en vivo.
La voz por turnos sigue disponible con ellos.

### 4. Pantalla

El motor muestrea la pantalla durante la sesión con `observe.frame`. El host solo captura con
consentimiento y con el indicador visible, y deja fuera las apps excluidas y las ventanas de Aeris.

- Cada `live.frame_interval_ms` (1000 por defecto, entre 500 y 5000).
- Tamaño `live.frame_max_edge` (1024) y JPEG de calidad `live.frame_quality` (60).
- Solo se envía si la imagen cambió (hash del JPEG).
- Además, se envía una captura nueva:
  - después de cada acción ejecutada;
  - cuando la persona empieza a hablar.
- Sin colas: si el envío anterior sigue en curso, la captura se descarta (gana la última).
- En OpenAI cada captura es un ítem propio. El adaptador borra los anteriores y deja los dos últimos,
  para acotar contexto y coste.

### 5. Herramientas

Nombres y esquemas propios. Los argumentos son salida de un modelo que ve contenido no fiable:
se validan con los mismos modelos pydantic del planner (`parse_line`).

| Herramienta | Qué hace | Modos |
|---|---|---|
| `observe_elements` | Lee los elementos de la ventana en primer plano (`observe.elements`) y devuelve la lista compacta con ids `eN`. Esa observación queda como la vista actual de la sesión. El texto de pantalla va saneado y con el aviso de inyección si el escáner lo marca | todos |
| `point_at` | `ui.point` sobre un elemento de la vista actual o un punto de la última captura enviada | todos |
| `act` | Una acción del esquema del planner, ejecutada con `ActionExecutor.execute`. Pasa por la política, las reglas, el límite de ritmo, la confirmación humana y `act.execute`. Devuelve `{status, detail}` | `background`, `control` |
| `start_task` | Pasa un objetivo de varios pasos al planner (`tasks.start`). Al terminar, el motor envía el resultado a la sesión como texto, para que el modelo lo cuente | todos (en `preview` devuelve el plan para aprobar) |
| `stop_task` | Cancela la tarea en curso | todos |

- En `guide` y `preview` la herramienta `act` ni se declara: el modelo no puede intentarlo.
- Ninguna herramienta confirma, autoriza el modo Control ni toca la configuración.
- Las coordenadas de `act` y `point_at` se refieren a la última captura enviada, con su
  `frame_id`. Si la pantalla cambió desde esa captura, el host revalida y devuelve `stale_target`.

### 6. Cuándo se ejecuta una llamada

- **OpenAI.** Las llamadas de una respuesta se guardan y solo se ejecutan con `response.done` y
  `status: "completed"`. Una respuesta cancelada, interrumpida o incompleta no ejecuta nada.
- **Gemini.** Las llamadas entran en una cola. Una `toolCallCancellation` o una interrupción quita
  las que aún no empezaron.
- Una acción a la vez y en orden.
- Mientras una tarea del planner está activa, `act` responde que está ocupado. Son dos fuentes de
  acciones y nunca actúan a la vez.

### 7. Audio de salida e interrupción

- Cada respuesta del modelo es un stream `audio_out` propio (`live1`, `live2`, …) en trozos de
  100 ms; termina con `last: true`.
- La transcripción de la persona sale como `transcript`.
- Lo que dice Aeris sale como `say` con `utterance_id`.
- Si la persona empieza a hablar mientras Aeris habla:
  - el motor envía `audio.stop` del stream en curso;
  - con OpenAI, además, `response.cancel`.
- Sin cancelación de eco, la voz de Aeris entraría por el micrófono y se interrumpiría sola. Por eso
  `live.interrupt_by_voice` es `false` por defecto: mientras Aeris habla, el micrófono no llega al
  modelo, más una cola de 300 ms. Los auriculares permiten activarlo. Esc×2, el botón y el atajo de
  parada siempre cortan.

### 8. Paradas

| Evento | Efecto |
|---|---|
| `escape`, `stop_hotkey`, botón de parada, `voice.stop` | Fin de la sesión: cierre del proveedor, `audio.stop`, cancelación de la tarea, `agent.status idle` |
| `takeover` (la persona usa ratón o teclado) | Se cancela la respuesta en curso y se avisa al modelo. `act` queda bloqueado hasta que la persona vuelva a hablar |
| `pause_hotkey` | No sale audio ni imagen hacia el proveedor hasta reanudar |
| Fallo del motor de seguridad | La sesión termina (fallo cerrado) |

### 9. Privacidad y límites

- `live.consent` es un consentimiento aparte. Dice en claro que pantalla y micrófono se envían de
  forma continua al proveedor elegido mientras la sesión esté abierta.
- Los indicadores del host (micrófono y captura) cubren la sesión entera.
- Aeris no guarda audio ni imágenes de la sesión. El historial guarda las transcripciones y los
  pasos, como una tarea, solo si `privacy.store_history` está activo.
- Límites con valor por defecto y rango:
  - `live.max_minutes`: 30 (1–120);
  - `live.idle_minutes`: 5 (1–60). La sesión termina tras ese tiempo sin que la persona hable.
- Los logs no llevan audio, imágenes, transcripciones ni URL con clave.

### 10. Cambios de protocolo

Se harán en este orden: schema y ejemplo, luego Python y Rust, luego pruebas de contrato.

1. `VoiceStartParams.mode` admite `live`.
2. Notificación nueva `voice.ended` (motor → host) con `stream_id` y
   `reason` ∈ {`provider_error`, `max_duration`, `idle`, `provider_closed`, `safety`}.
3. Capacidad del motor `live` en `session.hello`.
4. Sección `live` y rol `models.live` en los ajustes. `SettingsDoc` es libre; los valida el motor.

## Alternativas consideradas

- **Sesión realtime en el host (Rust).** Descartada. Las claves y la capa 1 viven en el motor, y el
  host tendría que llamar al motor por cada herramienta.
- **Acelerar la cadena STT → planner → TTS.** Se mantiene como camino por defecto, local y sin
  proveedores realtime. No da interrupción natural y su latencia mínima es mayor.
- **SDK de los proveedores.** Descartados: más dependencias y más peso en el binario del motor
  ([ADR-0008](0008-motor-sidecar-pyinstaller.md)).
- **Vídeo continuo con todos los frames.** Descartado por coste, ancho de banda y el límite de
  2 minutos. Se usa muestreo por cambio.
- **Ejecutar en cuanto llegan los argumentos.** Descartado: también llegan en respuestas cortadas.
- **Herramienta de confirmación para el modelo.** Descartada por la invariante 3.
- **WebRTC.** Descartado en esta versión. Necesita ICE y DTLS en el motor, y WebSocket basta en un
  cliente de escritorio.

## Consecuencias

- Menos latencia y conversación con interrupción, sin abrir un segundo camino de ejecución.
- Solo con proveedores en la nube que tengan API realtime. No hay modo en vivo local.
- Coste por tokens de audio e imagen; los ajustes lo explican.
- **OpenAI y la transcripción.** El modelo puede creer que dijo más de lo que se oyó. Falta
  `conversation.item.truncate` con la posición real de reproducción, y el host aún no la informa.
  Queda como mejora.
- **Gemini y las sesiones largas.** Dependen de la compresión de contexto. La reanudación
  (`sessionResumption`) queda como mejora; sin ella, un `goAway` termina la sesión con
  `voice.ended`.
- **Trabajo de UI (sesión de la shell):**
  - el botón del modo en vivo y su atajo;
  - el consentimiento y la elección de modelo y voz;
  - las transcripciones y `say` en directo;
  - el manejo de `voice.ended`.
- **Siguientes pasos, aparte de esta ADR:**
  - anotaciones (`ui.annotate`: círculo, recuadro, flecha, texto);
  - velocidad visible del puntero en modo Control;
  - benchmark de tiempo de reacción;
  - preobservación con parciales en la voz por turnos.

## Verificación

| Prueba | Estado |
|---|---|
| Adaptadores contra servidores realtime falsos en loopback: configuración, audio, capturas, llamada y resultado, interrupción, error, `goAway`, ausencia de ejecución con respuesta cancelada | ⏳ |
| Sesión con proveedor falso y host falso: herramienta → ejecutor → `act.execute`; barge-in → `audio.stop`; parada → fin y `voice.ended`; sin consentimiento → `FORBIDDEN`; `guide` sin `act`; `takeover` bloquea `act`; pausa sin envío; inactividad | ⏳ |
| Contrato: `voice.start` con `live`, `voice.ended`, ejemplos | ⏳ |
| Proveedor real (OpenAI y Gemini) | ⛔ sin claves de API en esta máquina |
