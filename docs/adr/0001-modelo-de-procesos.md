# ADR-0001: Modelo de procesos — motor Python sidecar + host Rust embebido en Tauri

- **Estado:** Aceptada
- **Fecha:** 2026-12-17

## Contexto

Aeris tiene que hacer dos cosas muy distintas:

1. **Razonar**: hablar con proveedores de modelos (en la nube y locales), planificar, verificar,
   transcribir y sintetizar voz, exponer un servidor MCP. El ecosistema Python es el más maduro
   para esto y permite iterar rápido.
2. **Percibir y actuar** sobre el sistema operativo: capturar pantalla, leer el árbol de
   accesibilidad, inyectar ratón y teclado, instalar ganchos de entrada de bajo nivel, excluir
   ventanas propias de la captura. Esto exige APIs nativas, latencia baja y garantías fuertes de
   seguridad.

Mezclar ambas cosas en un mismo proceso significaría que un fallo de razonamiento (o una
inyección de prompt) tendría acceso directo a la capacidad de actuar.

## Decisión

- **Aeris Engine** (`engine/`, Python 3.12) se ejecuta como proceso hijo (*sidecar*) de Aeris
  Desktop. Expone un servidor WebSocket solo en loopback (ver [ADR-0002](0002-protocolo-jsonrpc-websocket-hmac.md)).
  - Lee el token del rol `host` de la primera línea de stdin (`{"host_token":"<64 hex>"}`) y
    termina cuando stdin se cierra: su vida está acoplada a la del host
    (`engine/src/aeris_engine/cli.py`, `app.py`).
  - Anuncia el puerto en stdout con `AERIS_READY {"port":…,"pid":…,"version":…}`.
- **Aeris Host** (`native/aeris-host`, Rust) se enlaza dentro del proceso de Aeris Desktop
  (Tauri 2). Es el único componente que percibe y actúa sobre el SO, a través de los traits de
  `native/aeris-platform` que implementa cada adaptador (`aeris-platform-windows`,
  `aeris-platform-macos`).
  - Arranca el motor con un token nuevo en cada arranque, lo supervisa y lo reinicia con backoff
    (`native/aeris-host/src/sidecar.rs`, en curso).
- **El motor nunca inyecta input.** `engine/` no contiene código de entrada (ni SendInput,
  ni CGEvent, ni librerías de automatización). Cada acción viaja como petición `act.execute` al
  host, que aplica sus propias invariantes aunque el motor pida otra cosa
  (`native/aeris-platform/src/policy.rs`).

## Alternativas consideradas

| Alternativa | Por qué se descartó |
|---|---|
| Todo en Rust, incluido el razonamiento | Reimplementar clientes de proveedores, STT/TTS y MCP cuesta mucho y ralentiza la iteración. |
| Todo en Python, con librerías de automatización para el input | Junta razonamiento y capacidad de actuar en el mismo proceso. Rompe la separación de privilegios y dificulta las invariantes duras y los ganchos de baja latencia. |
| Motor como servicio o daemon independiente | Proceso persistente con puerto abierto y sin UI. Ciclo de vida más complejo y más superficie de ataque. |
| Motor embebido en el host (PyO3) | Un fallo del intérprete tumbaría la UI y el host. Empaquetado y aislamiento más difíciles. |

## Consecuencias

- ✅ Separación de privilegios: aunque el motor (o un modelo manipulado) pida una acción indebida,
  el host la rechaza con sus propias reglas.
- ✅ El motor se prueba sin SO real: las pruebas usan un host simulado (`engine/tests/`).
- ➖ Dos runtimes y dos toolchains. El motor se distribuye como binario
  ([ADR-0008](0008-motor-sidecar-pyinstaller.md)).
- ➖ Latencia añadida por el IPC en loopback. La mide `docs/benchmarks.md` (otro equipo); esta ADR
  no adelanta cifras.
- ➖ Hace falta un contrato tipado y probado en ambos lenguajes ([ADR-0002](0002-protocolo-jsonrpc-websocket-hmac.md)).

## Verificación

- ✅ Motor: suite pytest completa (ver [`docs/PROGRESS.md`](../PROGRESS.md)).
- ✅ Búsqueda en `engine/src`: sin código de inyección de entrada (2026-12-17).
- ⏳ Supervisión del sidecar por `aeris-host`: en curso.
