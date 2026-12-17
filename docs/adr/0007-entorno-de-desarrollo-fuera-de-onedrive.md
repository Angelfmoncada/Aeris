# ADR-0007: Entorno de desarrollo fuera de la carpeta sincronizada por OneDrive

- **Estado:** Aceptada
- **Fecha:** 2026-12-17

## Contexto

El repositorio vive en una carpeta sincronizada por OneDrive (`…\OneDrive\Escritorio\Aeris`).
Esto causa tres problemas en el desarrollo:

- En esa carpeta **fallan los enlaces duros** (os error 396), que uv usa por defecto para poblar
  los entornos virtuales.
- Las carpetas generadas (entorno virtual de Python, `target` de Cargo, `node_modules`) contienen
  decenas de miles de archivos. OneDrive intenta sincronizarlas, lo que produce lentitud,
  bloqueos de archivo durante los builds y archivos "solo en la nube".
- Varios agentes y sesiones compilan a la vez, y un único directorio `target` compartido se
  bloquea.

## Decisión

Todo lo generado vive fuera del repositorio, bajo una carpeta base `<base>`:

| Plataforma | `<base>` |
|---|---|
| Cualquiera, si está definida | `$AERIS_DEV_HOME` |
| Windows | `%LOCALAPPDATA%\Aeris-dev` |
| macOS | `~/Library/Caches/Aeris-dev` |
| Linux | `${XDG_CACHE_HOME:-~/.cache}/Aeris-dev` |

Dentro de `<base>` se configura lo siguiente:

| Qué | Valor |
|---|---|
| Modo de enlace de uv | `UV_LINK_MODE=copy` |
| Entorno virtual del motor | `UV_PROJECT_ENVIRONMENT=<base>/engine-venv` |
| Salida de Cargo | `CARGO_TARGET_DIR=<base>/target`. Una sesión paralela puede usar su propio directorio (por ejemplo `<base>/target-docs`) para no bloquear a las demás. |
| Dependencias del frontend | `desktop/node_modules` es una *junction* a `<base>/desktop-node_modules` (solo en Windows) |

`scripts/dev-env.ps1` y `scripts/dev-env.sh` aplican toda esta configuración. Hay que
cargarlos con *dot-source* en la sesión: `. .\scripts\dev-env.ps1` o `. scripts/dev-env.sh`.
Son idempotentes y nunca tocan una carpeta `node_modules` real ni un enlace que apunte a otro
sitio.

Además, `.gitignore` y la auditoría de marca excluyen `target*`, `node_modules` y `.venv`.

## Alternativas consideradas

| Alternativa | Valoración |
|---|---|
| Mover el repositorio fuera de OneDrive | Es la solución más limpia, pero la decide el usuario. Recomendada a medio plazo. |
| Ajustar OneDrive en cada máquina | Frágil y no reproducible. Además, no resuelve que fallen los enlaces duros. |
| Dejarlo todo dentro del repositorio | Lento, con errores intermitentes, y uv falla sin `UV_LINK_MODE=copy`. |

## Consecuencias

- ✅ Builds y pruebas sin bloqueos de OneDrive.
- ✅ Cada sesión paralela puede tener su propio `CARGO_TARGET_DIR`.
- ➖ Hay que cargar `scripts/dev-env.*` (o exportar las variables a mano) antes de compilar o
  probar.
- ➖ Las carpetas de `<base>` se limpian a mano.

## Verificación

- ✅ 2026-12-17, en esta máquina: la suite del motor y las pruebas de Rust se ejecutaron con el
  venv en `%LOCALAPPDATA%\Aeris-dev\engine-venv` y `CARGO_TARGET_DIR` en
  `%LOCALAPPDATA%\Aeris-dev\target-docs`.
- ✅ La *junction* `desktop/node_modules → %LOCALAPPDATA%\Aeris-dev\desktop-node_modules` existe.
- ⏳ Los scripts `dev-env.*` los mantiene el agente de scripts/CI; su verificación va en
  `docs/PROGRESS.md`.
