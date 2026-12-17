# ADR-0008: Motor empaquetado con PyInstaller onefile como `externalBin` de Tauri, solo en release

- **Estado:** Aceptada
- **Fecha:** 2026-12-17

## Contexto

El instalador de Aeris no puede exigir que el usuario tenga Python instalado. El motor tiene que
distribuirse como un ejecutable que el shell de Tauri pueda lanzar como *sidecar*
([ADR-0001](0001-modelo-de-procesos.md)).

A la vez, el workspace de desarrollo tiene que compilar y arrancar **sin** ese binario: en
desarrollo, el motor se ejecuta desde el venv.

## Decisión

- El motor se congela con **PyInstaller** en modo **onefile**: un ejecutable `aeris-engine` por
  *target triple*.
  - PyInstaller viene del extra `build` de `engine/pyproject.toml` (`pyinstaller>=6.22,<7`).
    `engine/uv.lock` fija la 6.22.3.
- El ejecutable se declara en `bundle.externalBin` **solo** en
  `desktop/src-tauri/tauri.release.conf.json`. Esa configuración de release se fusiona con la
  base.
  - `tauri.conf.json` no lo exige. Así, `cargo build --workspace` y `pnpm tauri dev` funcionan
    sin el binario.
- El schema del protocolo va dentro del paquete del motor (`force-include` en `pyproject.toml`).
- El script de build del motor vive en `scripts/` y lo mantiene el agente de scripts/CI.
- El arranque en frío del ejecutable onefile (que se descomprime en una carpeta temporal en cada
  arranque) se mide en `docs/benchmarks.md`. Esta ADR no adelanta cifras.

## Alternativas consideradas

| Alternativa | Valoración |
|---|---|
| PyInstaller onedir | Arranca más rápido (no descomprime), pero el instalador lleva muchos más archivos. **Candidata** si el benchmark muestra un arranque onefile lento. |
| Nuitka | Compila a C. Builds lentos, y algunas funciones requieren licencia comercial. Posible en el futuro. |
| Python embebido + venv dentro del instalador | Más archivos, y las actualizaciones parciales son frágiles. |
| Exigir Python al usuario | Inaceptable para el usuario final. |

## Consecuencias

- ✅ Un solo binario del motor por plataforma.
- ➖ El arranque en frío paga la descompresión. Se mide (Fase 11) antes de dar por terminada la
  Fase 12 (Instaladores y preparación para producción).
- ➖ Algunos antivirus marcan los ejecutables de PyInstaller sin firmar. Hace falta firma de
  código, que hoy está ⛔ bloqueada por falta de certificados.
- ➖ El bootloader de PyInstaller es GPL-2.0-or-later con una excepción que permite distribuir el
  ejecutable resultante bajo cualquier licencia. Queda registrado en `THIRD_PARTY_NOTICES.md` y
  se debe verificar la licencia exacta de la versión usada al empaquetar.

## Verificación

- ⏳ `desktop/src-tauri/tauri.release.conf.json` y el script de build: trabajo en curso de otros
  agentes.
- ⏳ Tiempo de arranque: `docs/benchmarks.md`.
