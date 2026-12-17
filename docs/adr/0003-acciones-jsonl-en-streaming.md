# ADR-0003: Acciones del planner en JSON Lines en streaming, con acciones de transición y encadenables

- **Estado:** Aceptada
- **Fecha:** 2026-12-17

## Contexto

- Los modelos generan despacio. Esperar la respuesta completa antes de actuar añade toda la
  latencia de generación.
- Una acción que cambia la pantalla invalida las siguientes del mismo turno, porque se
  planificaron sobre una UI que ya no existe.
- El *tool calling* nativo cambia entre proveedores (OpenAI, Anthropic, Gemini, OpenRouter, Ollama,
  LM Studio…). Además, los modelos locales lo soportan de forma desigual.

## Decisión

- El planner pide al modelo **una acción JSON por línea** (JSON Lines).
- `LineParser` (`engine/src/aeris_engine/agent/parser.py`) analiza el stream sobre la marcha:
  - descarta los bloques `<think>`, las viñetas y los *fences* de código;
  - acepta objetos multilínea (de hasta 20 000 caracteres) y arrays.
- Cada línea se valida con pydantic (`agent/actions.py`) y se ejecuta en cuanto llega.
- `is_transition` decide si una acción corta el turno:
  - `done`, `fail` y `ask` terminan el turno.
  - Se pueden encadenar sin observar `type` (si el texto no lleva `\n`), `set_value`, `focus`,
    `toggle`, `wait`, `move` y `hover`.
  - Las teclas solo encadenan si están en `_CHAIN_SAFE_KEYS`: edición y navegación de texto
    (backspace, delete, flechas, home/end, ctrl+a/c/x/v/z, shift+flechas, ctrl+izquierda/derecha,
    space).
  - Todo lo demás es una **transición**: clics, arrastre, scroll, invoke, select, expand,
    collapse, `open_app`, `open_url`, `switch_window`, `window`, teclas no seguras y `type` con
    salto de línea. Tras una transición se corta el stream, se espera a que la pantalla se
    estabilice (`observe.settle`), se observa y se replanifica.
- Como máximo se ejecutan `max_actions_per_turn` acciones por turno (8 por defecto).
- **Objetivos**:
  - `"target":"eN"` (elemento del último snapshot), o
  - `"at":[x,y]` en píxeles de la captura que vio el modelo.
  - El motor los traduce al cable como `ElementTarget {element, snapshot}` o
    `PointTarget {point normalizado [0,1], frame}`.
  - Con Gemini se usa una rejilla 0–1000 (`coord_space = norm1000`) que se reescala.
- No se usa el *tool calling* nativo de ningún proveedor.

## Alternativas consideradas

| Alternativa | Por qué se descartó |
|---|---|
| *Tool calling* nativo por proveedor | Semántica y streaming distintos en cada proveedor. Más tokens de esquema. Soporte irregular en modelos locales. |
| Plan completo por turno, ejecutado al final | Más latencia, y acciones sobre una UI obsoleta. |
| Una sola acción por turno | Robusto, pero lento y caro en tokens. |

## Consecuencias

- ✅ La primera acción se ejecuta mientras el modelo sigue generando, lo que reduce el tiempo
  hasta la primera acción (métrica `time_to_first_action_ms`).
- ✅ Se desperdician menos tokens: el stream se corta tras una transición.
- ➖ Hace falta un parser tolerante a la salida ruidosa de los modelos.
- ➖ El modelo puede encadenar acciones que creía seguras. Lo mitigan la lista conservadora de
  encadenables y la revalidación del host antes de cada acción.

## Verificación

- ✅ `engine/tests/test_actions_parser.py` (35 pruebas) y `test_orchestrator.py` (23 pruebas)
  pasan (2026-12-17; ver [`docs/PROGRESS.md`](../PROGRESS.md)).
- ⏳ Rendimiento con modelos reales: sin medir (no había claves de API en la nube y Ollama no
  estaba en ejecución durante la verificación).
