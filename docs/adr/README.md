# Registro de decisiones de arquitectura (ADR)

Cada ADR documenta una decisión con su contexto, las alternativas consideradas y sus
consecuencias. Una ADR aceptada no se reescribe: si la decisión cambia, se crea una ADR nueva que
la sustituye y se marca la anterior como "Sustituida por ADR-XXXX".

| ADR | Decisión | Estado | Fecha |
|---|---|---|---|
| [0001](0001-modelo-de-procesos.md) | Motor Python como sidecar + host Rust embebido en Tauri; el motor nunca inyecta input | Aceptada | 2026-12-17 |
| [0002](0002-protocolo-jsonrpc-websocket-hmac.md) | JSON-RPC 2.0 sobre WebSocket loopback, media binaria `AM`, HMAC mutuo con roles | Aceptada | 2026-12-17 |
| [0003](0003-acciones-jsonl-en-streaming.md) | Acciones del planner en JSON Lines en streaming, con acciones de transición y encadenables | Aceptada | 2026-12-17 |
| [0004](0004-captura-y-accesibilidad-windows.md) | Captura con Desktop Duplication y WGC + Direct3D 11, con respaldo GDI/PrintWindow, y UI Automation en Windows | Aceptada e implementada | 2026-12-17 |
| [0005](0005-seguridad-en-dos-capas.md) | Seguridad en dos capas independientes con fallo cerrado | Aceptada | 2026-12-17 |
| [0006](0006-stack-tauri-react.md) | Aeris Desktop con Tauri 2 + React/TypeScript (validación parcial) | Aceptada | 2026-12-17 |
| [0007](0007-entorno-de-desarrollo-fuera-de-onedrive.md) | venv, `target` y `node_modules` fuera de la carpeta sincronizada por OneDrive | Aceptada | 2026-12-17 |
| [0008](0008-motor-sidecar-pyinstaller.md) | Motor empaquetado con PyInstaller onefile como `externalBin`, solo en la config de release | Aceptada | 2026-12-17 |
| [0009](0009-puente-ui-shell-host.md) | Puente UI ↔ shell ↔ host definido en `docs/ui-bridge.md` | Aceptada | 2026-12-17 |
| [0010](0010-adaptador-macos-objc2.md) | Adaptador macOS con `objc2`, comprobado por compilación cruzada, sin verificar en hardware | Aceptada | 2026-12-17 |
| [0011](0011-audio-del-host-wasapi.md) | Audio del host con un contrato neutral (`Desktop::open_microphone` / `open_speaker`) y WASAPI compartido en Windows; política de voz en el host | Aceptada | 2026-12-17 |
| [0012](0012-confirmacion-verificada-por-el-host.md) | El host confirma las acciones sensibles dentro de `act.execute`: una sola pregunta, ligada a la acción, con hechos comprobados en el snapshot; lista de términos compartida con el motor | Propuesta | 2026-12-17 |
| [0013](0013-modo-en-vivo.md) | Modo en vivo: el motor abre una sesión realtime de voz y pantalla (OpenAI, Gemini) cuyas herramientas pasan por el ejecutor común; llamadas solo de respuestas completas; `voice.ended` | Propuesta | 2026-12-17 |

## Plantilla

```markdown
# ADR-NNNN: Título

- **Estado:** Propuesta | Aceptada | Sustituida por ADR-XXXX
- **Fecha:** AAAA-MM-DD

## Contexto
## Decisión
## Alternativas consideradas
## Consecuencias
## Verificación
```

Los estados de verificación usan la misma leyenda que [`docs/PROGRESS.md`](../PROGRESS.md):
✅ verificado en el SO con evidencia, 🟡 implementado sin verificar, ⏳ pendiente o en curso,
⛔ bloqueo real.
