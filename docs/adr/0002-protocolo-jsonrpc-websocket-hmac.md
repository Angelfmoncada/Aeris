# ADR-0002: Protocolo — JSON-RPC 2.0 sobre WebSocket loopback, media binaria `AM` y HMAC mutuo con roles

- **Estado:** Aceptada
- **Fecha:** 2026-12-17

## Contexto

El host y el motor necesitan un canal **bidireccional**:

- El host pide trabajo al motor (`task.start`, `voice.start`…).
- El motor pide percepción y acción al host (`observe.frame`, `act.execute`, `ui.confirm`…).
- Ambos emiten notificaciones de progreso en streaming.
- Viajan frames de pantalla y audio, que son binarios y grandes.

Además, clientes externos (servidor MCP, CLI) deben poder usar el motor con menos privilegios
que el host.

Cualquier proceso local puede intentar conectarse a un puerto de loopback, y una página web
puede intentar un *Cross-Site WebSocket Hijacking*.

## Decisión

- **Transporte**: WebSocket en `ws://127.0.0.1:{puerto}/aeris/v1`, solo loopback, puerto
  efímero, sin compresión y con pings cada 20 s (`engine/src/aeris_engine/server/ws_server.py`).
- **Mensajes de texto**: JSON-RPC 2.0, validados en ambos extremos contra
  `protocol/aeris-protocol.v1.schema.json` (JSON Schema 2020-12).
  - La extensión `x-methods` declara para cada método su dirección, si es petición o
    notificación, y qué roles lo pueden usar.
  - El motor valida también lo que envía (`strict_outbound`).
- **Media binaria**: trama `'AM' | versión u8 (=1) | kind u8 | header_len u32 BE | cabecera JSON | payload`.
  - `kind`: 1 `screen_frame` (host → motor), 2 `audio_in` (host → motor), 3 `audio_out` (motor → host).
  - Cabecera de 16 KiB como máximo; trama de 16 MiB como máximo.
- **Autenticación mutua** por desafío-respuesta HMAC-SHA256 con un token por rol:
  1. El motor envía `auth.challenge` con un nonce.
  2. El cliente responde con `session.hello` y su prueba.
  3. El motor devuelve su propia prueba, de modo que el cliente detecta a un impostor que haya
     ocupado el puerto.
  - Las pruebas se comparan en tiempo constante.
- **Roles**:
  - `host`: el cuerpo, con la UI de confianza.
  - `control`: MCP y CLI, con un subconjunto de métodos.
  - Las aprobaciones humanas (`ui.confirm`, `ui.request_control`) son peticiones del motor que
    solo responde el host. Ningún método permite a `control` aprobarlas.
- **Defensa de origen**: se rechaza cualquier conexión con cabecera `Origin` (navegadores), con
  `Host` que no sea loopback (403) o con una ruta distinta de `/aeris/v1` (404).
- **Versionado**: `auth.challenge` anuncia `protocol.min`/`protocol.max`. Hoy ambos valen 1.

Detalle completo en [`docs/protocol.md`](../protocol.md).

## Alternativas consideradas

| Alternativa | Por qué se descartó |
|---|---|
| gRPC / HTTP/2 | Exige generación de código y es más pesado de auditar. Un esquema JSON legible permite validar cada mensaje en ambos lados con la misma fuente de verdad. |
| Named pipes / sockets Unix | Las ACL varían por SO y complican compartir el canal con MCP/CLI. WebSocket en loopback + HMAC es uniforme. Se puede reconsiderar como endurecimiento. |
| Solo stdin/stdout del sidecar | Sin clientes `control`. Mezcla el canal con los logs y complica el binario. |
| Token *bearer* en una cabecera | Sin autenticación mutua: no prueba la identidad del motor y el secreto viaja en cada conexión. |

## Consecuencias

- ✅ Un único contrato, con pruebas de contrato en los dos lenguajes, incluidos vectores HMAC
  compartidos Python↔Rust (`native/aeris-protocol/tests/contract.rs`,
  `engine/tests/test_protocol_contract.py`).
- ✅ El mismo servidor atiende al host y a MCP con privilegios distintos.
- ➖ Hay que mantener un *framing* binario propio (`AM`).
- ➖ Disciplina de cambios (regla de `CLAUDE.md`): primero el schema y el ejemplo, luego Python y
  Rust, y por último las pruebas de contrato.

## Verificación

- ✅ Motor: pruebas de autenticación, servidor y contrato (`test_server_auth.py`,
  `test_protocol_contract.py`).
- ✅ `aeris-protocol`: 9 pruebas unitarias + 5 de contrato.
- ⏳ Cliente del protocolo en `aeris-host`: en curso.
