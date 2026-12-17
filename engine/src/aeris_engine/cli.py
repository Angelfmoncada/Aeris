"""Command line: `serve` (sidecar for Aeris Desktop), `mcp` (stdio MCP server), `doctor`, `version`."""

from __future__ import annotations

import argparse
import asyncio
import json
import logging
import os
import re
import sys
import threading
from pathlib import Path
from typing import Any

from aeris_engine import __version__

log = logging.getLogger("aeris_engine")
_HEX64 = re.compile(r"^[0-9a-f]{64}$")
READY_PREFIX = "AERIS_READY "


def _read_host_token(source: str) -> str | None:
    """The desktop host passes its token on the first stdin line: {"host_token": "<64 hex>"}."""
    if source == "none":
        return None
    if source == "env":
        token = os.environ.get("AERIS_HOST_TOKEN", "")
    else:
        line = sys.stdin.readline()
        try:
            token = str(json.loads(line).get("host_token", ""))
        except (ValueError, AttributeError):
            token = ""
    if not _HEX64.match(token):
        raise SystemExit("invalid host token (expected 64 lowercase hex characters)")
    from aeris_engine.util.redact import register_secret

    register_secret(token)
    return token


def _watch_stdin(loop: asyncio.AbstractEventLoop, stop: asyncio.Event) -> None:
    """Lifetime coupling: when the desktop host exits, our stdin closes and the engine stops."""

    def wait() -> None:
        try:
            while sys.stdin.readline():
                pass
        except (OSError, ValueError):
            pass
        loop.call_soon_threadsafe(stop.set)

    threading.Thread(target=wait, name="aeris-stdin-watch", daemon=True).start()


async def serve(args: argparse.Namespace) -> int:
    from aeris_engine.app import EngineApp
    from aeris_engine.config.paths import default_paths
    from aeris_engine.config.secrets import SecretStore
    from aeris_engine.config.settings import SettingsStore
    from aeris_engine.memory.store import MemoryStore
    from aeris_engine.providers.mock import MockProvider, load_script
    from aeris_engine.server.auth import Tokens, new_token, remove_control_file, write_control_file
    from aeris_engine.server.ws_server import EngineServer
    from aeris_engine.util.logsetup import configure_logging

    paths = default_paths().ensure()
    configure_logging(paths.log_dir, args.log_level, to_stderr=True)
    script: list[str] | None = None
    if args.mock_script is not None:
        try:
            script = load_script(args.mock_script)
        except (OSError, ValueError) as exc:
            log.error("cannot load the mock script: %s", exc)
            return 2
    host_token = _read_host_token(args.host_token)
    settings = SettingsStore(paths.settings_file)
    memory = MemoryStore(paths.database, enabled=settings.current.privacy.store_history)
    overrides: dict[str, Any] | None = None
    if script is not None:
        overrides = {"planner": MockProvider("script", responses=script), "decision": None, "vision": None}
    elif args.mock:
        overrides = {"planner": MockProvider("demo"), "decision": None, "vision": None}
    app = EngineApp(settings=settings, secrets=SecretStore(), memory=memory, provider_overrides=overrides)
    await app.startup()
    control_token = None if args.no_control else new_token()
    server = EngineServer(app, Tokens(host_token, control_token), port=args.port or settings.current.server.port)
    port = await server.start()
    if control_token:
        write_control_file(paths.control_file, port, control_token)
    stop = asyncio.Event()
    if args.host_token == "stdin":  # noqa: S105 - token source name, not a secret
        _watch_stdin(asyncio.get_running_loop(), stop)
    sys.stdout.write(READY_PREFIX + json.dumps({"port": port, "pid": os.getpid(), "version": __version__}) + "\n")
    sys.stdout.flush()
    log.info("Aeris Engine %s ready (pid %d)", __version__, os.getpid())
    try:
        await stop.wait()
    finally:
        log.info("Aeris Engine stopping")
        remove_control_file(paths.control_file)
        await server.close()
        await app.shutdown()
    return 0


def doctor() -> int:
    from aeris_engine.config.paths import default_paths
    from aeris_engine.config.secrets import SECRET_NAMES, SecretStore
    from aeris_engine.config.settings import SettingsStore
    from aeris_engine.protocol.schema import load_schema, methods

    paths = default_paths()
    report: dict[str, Any] = {"version": __version__, "python": sys.version.split()[0], "platform": sys.platform}
    report["paths"] = {"config": str(paths.config_dir), "data": str(paths.data_dir), "logs": str(paths.log_dir)}
    try:
        load_schema()
        report["protocol"] = f"ok ({len(methods())} methods)"
    except Exception as exc:
        report["protocol"] = f"error: {exc}"
    settings = SettingsStore(paths.settings_file).current
    report["models"] = settings.models.model_dump()
    secrets = SecretStore()
    report["keys"] = {name: secrets.source(name) for name in SECRET_NAMES}
    try:
        import keyring

        report["keystore"] = type(keyring.get_keyring()).__name__
    except Exception as exc:
        report["keystore"] = f"unavailable ({type(exc).__name__})"
    try:
        import httpx

        base = settings.providers.ollama_base.rsplit("/v1", 1)[0]
        response = httpx.get(f"{base}/api/version", timeout=2.0, trust_env=False)
        report["ollama"] = response.json().get("version", "?") if response.status_code == 200 else response.status_code
    except Exception as exc:
        report["ollama"] = f"not reachable ({type(exc).__name__})"
    print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="aeris-engine", description="Aeris Engine")
    sub = parser.add_subparsers(dest="command", required=True)
    p_serve = sub.add_parser("serve", help="run the engine for Aeris Desktop")
    p_serve.add_argument("--port", type=int, default=0)
    p_serve.add_argument(
        "--host-token",
        choices=("stdin", "env", "none"),
        default="stdin",
        help="where the desktop host token comes from (default: first stdin line)",
    )
    p_serve.add_argument("--no-control", action="store_true", help="do not accept MCP/CLI control clients")
    p_serve.add_argument("--mock", action="store_true", help="use the scripted demo model (no API keys needed)")
    p_serve.add_argument(
        "--mock-script",
        type=Path,
        default=None,
        metavar="FILE",
        help="replay planner replies from a JSON file (scripted end-to-end tests; implies --mock)",
    )
    p_serve.add_argument("--log-level", default=os.environ.get("AERIS_LOG_LEVEL", "INFO"))
    sub.add_parser("mcp", help="run the Aeris MCP server on stdio")
    sub.add_parser("doctor", help="print a diagnostic report")
    sub.add_parser("version", help="print the version")
    args = parser.parse_args(argv)
    if args.command == "version":
        print(__version__)
        return 0
    if args.command == "doctor":
        return doctor()
    if args.command == "mcp":
        from aeris_engine.mcp.server import run

        run()
        return 0
    try:
        return asyncio.run(serve(args))
    except KeyboardInterrupt:
        return 0


if __name__ == "__main__":
    raise SystemExit(main())
