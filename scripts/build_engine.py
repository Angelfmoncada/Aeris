#!/usr/bin/env python3
"""Build the Aeris Engine sidecar for Aeris Desktop: one PyInstaller ``--onefile`` executable.

    python scripts/build_engine.py [--target TRIPLE] [--check] [--bench N] [--report FILE]

Output: ``desktop/src-tauri/binaries/aeris-engine-<target-triple>[.exe]``, the name Tauri expects
for ``bundle.externalBin: ["binaries/aeris-engine"]``. The triple comes from ``rustc -vV`` unless
``--target`` is given; PyInstaller cannot cross-compile, so it must match this machine.

Safety rules:
* The build uses its own virtual environment (default ``<dev home>/engine-build-venv``, synced with
  ``uv sync --extra build --locked``) and refuses to sync the development venv.
* PyInstaller work files go to a temporary folder outside the repository (OneDrive cannot hold
  hard links) and are removed afterwards unless ``--keep-work`` is given.
* Only the engine package, its dependencies and the protocol schema are bundled. ``--check``
  verifies it: required modules present, no key/settings/.env files and no key-like text in data
  files. Secret-looking environment variables are removed before running uv and PyInstaller.

``--check`` runs the binary (``version``, ``doctor``, ``serve --mock`` until ``AERIS_READY``, ``mcp``)
with ``AERIS_HOME`` pointing to a temporary folder. ``--bench N`` measures size, ``version`` start
time (cold: fresh copies run once; warm: N runs) and time to ``AERIS_READY`` (N runs).
Every process started here is stopped by its PID; nothing else is touched.
"""

from __future__ import annotations

import argparse
import contextlib
import json
import math
import os
import platform
import queue
import re
import secrets
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
from collections.abc import Iterator, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
ENGINE = ROOT / "engine"
SCHEMA = ROOT / "protocol" / "aeris-protocol.v1.schema.json"
DEFAULT_OUT = ROOT / "desktop" / "src-tauri" / "binaries"
READY_PREFIX = "AERIS_READY "

_ARCHES = {"x86_64": "x86_64", "amd64": "x86_64", "x64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}
_SECRET_ENV = re.compile(r"API_KEY|TOKEN|SECRET|PASSWORD|PASSPHRASE|PRIVATE_KEY|CERTIFICATE", re.IGNORECASE)
# Optional or unused heavy modules that must never be bundled.
_EXCLUDES = ("tkinter", "faster_whisper", "ctranslate2", "numpy", "torch", "pytest", "IPython")
_REQUIRED_COMMON = (
    "anyio._backends._asyncio",
    "websockets.asyncio.server",
    "websockets.asyncio.client",
    "httpx",
    "pydantic_core",
    "jsonschema",
    "jsonschema_specifications",
    "PIL.JpegImagePlugin",
    "PIL.PngImagePlugin",
    "psutil",
    "tomli_w",
    "sqlite3",
    "mcp.server.mcpserver",
    "keyring.backends.fail",
)
_REQUIRED_BY_OS = {
    "win32": ("keyring.backends.Windows", "win32ctypes.core.ctypes"),
    "darwin": ("keyring.backends.macOS",),
}


class BuildError(RuntimeError):
    pass


@dataclass(frozen=True)
class Target:
    triple: str
    os: str  # sys.platform value: win32, darwin or linux
    arch: str  # x86_64 or aarch64

    @property
    def binary_name(self) -> str:
        return f"aeris-engine-{self.triple}" + (".exe" if self.os == "win32" else "")


# ----------------------------------------------------------------------------- target and paths
def parse_target(triple: str) -> Target:
    arch = _ARCHES.get(triple.split("-", 1)[0].lower())
    if "-windows-" in triple:
        os_name = "win32"
    elif triple.endswith("-apple-darwin"):
        os_name = "darwin"
    elif "-linux-" in triple:
        os_name = "linux"
    else:
        os_name = ""
    if arch is None or not os_name:
        raise BuildError(f"unsupported target triple: {triple}")
    return Target(triple, os_name, arch)


def host_triple() -> str:
    try:
        out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True, timeout=60).stdout
    except (OSError, subprocess.SubprocessError) as exc:
        raise BuildError("rustc not found: install Rust or pass --target <triple>") from exc
    for line in out.splitlines():
        if line.startswith("host:"):
            return line.split(":", 1)[1].strip()
    raise BuildError("could not read the host triple from `rustc -vV`")


def dev_home() -> Path:
    if os.environ.get("AERIS_DEV_HOME"):
        return Path(os.environ["AERIS_DEV_HOME"])
    if sys.platform == "win32":
        return Path(os.environ.get("LOCALAPPDATA", Path.home() / "AppData" / "Local")) / "Aeris-dev"
    if sys.platform == "darwin":
        return Path.home() / "Library" / "Caches" / "Aeris-dev"
    return Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "Aeris-dev"


def venv_python(venv: Path) -> Path:
    return venv / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")


def engine_version() -> str:
    with (ENGINE / "pyproject.toml").open("rb") as fh:
        return str(tomllib.load(fh)["project"]["version"])


def clean_env(**extra: str) -> dict[str, str]:
    """The current environment without secret-looking variables, plus ``extra``."""
    env = {k: v for k, v in os.environ.items() if not _SECRET_ENV.search(k)}
    env.update(extra)
    return env


def _same_path(a: Path, b: Path) -> bool:
    return os.path.normcase(os.path.abspath(a)) == os.path.normcase(os.path.abspath(b))


# ----------------------------------------------------------------------------- build
def sync_build_venv(venv: Path, python: str) -> None:
    protected = [dev_home() / "engine-venv", ENGINE / ".venv"]
    if os.environ.get("UV_PROJECT_ENVIRONMENT"):
        protected.append(Path(os.environ["UV_PROJECT_ENVIRONMENT"]))
    if any(_same_path(venv, p) for p in protected):
        raise BuildError(f"refusing to sync {venv}: it is a development venv; pick another --venv")
    cmd = ["uv", "sync", "--project", str(ENGINE), "--extra", "build", "--locked", "--python", python]
    print(f"[build] uv sync -> {venv}", flush=True)
    env = clean_env(UV_PROJECT_ENVIRONMENT=str(venv), UV_LINK_MODE="copy")
    if subprocess.run(cmd, env=env, check=False).returncode != 0:
        raise BuildError("uv sync failed")


def check_interpreter(python: Path, target: Target) -> None:
    probe = "import platform, sys; print(sys.platform, platform.machine(), sys.version.split()[0])"
    out = subprocess.run([str(python), "-c", probe], capture_output=True, text=True, check=True).stdout.split()
    os_name, machine, version = out[0], _ARCHES.get(out[1].lower(), out[1]), out[2]
    if (os_name, machine) != (target.os, target.arch):
        raise BuildError(
            f"target {target.triple} needs a {target.os}/{target.arch} Python, but the build venv runs "
            f"{os_name}/{machine}: PyInstaller cannot cross-compile"
        )
    print(f"[build] Python {version} ({os_name}/{machine})", flush=True)


def _version_tuple(version: str) -> tuple[int, int, int, int]:
    parts = [int(p) for p in re.findall(r"\d+", version)[:4]]
    padded = [*parts, 0, 0, 0, 0][:4]
    return padded[0], padded[1], padded[2], padded[3]


def write_version_file(path: Path, target: Target, version: str) -> None:
    """Windows version resource, so the process shows up as Aeris Engine."""
    vt = _version_tuple(version)
    strings = {
        "CompanyName": "Aeris",
        "FileDescription": "Aeris Engine",
        "FileVersion": version,
        "InternalName": "aeris-engine",
        "OriginalFilename": target.binary_name,
        "ProductName": "Aeris",
        "ProductVersion": version,
    }
    table = ",\n          ".join(f"StringStruct({k!r}, {v!r})" for k, v in strings.items())
    path.write_text(
        f"""VSVersionInfo(
  ffi=FixedFileInfo(filevers={vt}, prodvers={vt}, mask=0x3f, flags=0x0, OS=0x40004,
                    fileType=0x1, subtype=0x0, date=(0, 0)),
  kids=[
    StringFileInfo([StringTable('040904B0', [
          {table}])]),
    VarFileInfo([VarStruct('Translation', [1033, 1200])])
  ]
)
""",
        encoding="utf-8",
    )


@dataclass(frozen=True)
class SignOptions:
    identity: str | None = None
    entitlements: Path | None = None


def pyinstaller_args(target: Target, work: Path, version: str, sign: SignOptions) -> list[str]:
    launcher = work / "aeris_engine_main.py"
    launcher.write_text("from aeris_engine.cli import main\n\nraise SystemExit(main())\n", encoding="utf-8")
    args = [
        str(launcher),
        "--onefile",
        "--console",  # stdin/stdout are the host link; the desktop host starts it without a window
        "--noconfirm",
        "--noupx",
        "--icon",
        "NONE",  # no third-party default icon in the executable
        "--name",
        Path(target.binary_name).stem if target.os == "win32" else target.binary_name,
        "--distpath",
        str(work / "dist"),
        "--workpath",
        str(work / "build"),
        "--specpath",
        str(work / "spec"),
        "--paths",
        str(ENGINE / "src"),
        "--add-data",
        f"{SCHEMA}{os.pathsep}aeris_engine/protocol",  # read via sys._MEIPASS/aeris_engine/protocol
        "--collect-submodules",
        "aeris_engine",
        "--log-level",
        "WARN",
    ]
    for module in _EXCLUDES:
        args += ["--exclude-module", module]
    if target.os == "win32":
        version_file = work / "version-info.txt"
        write_version_file(version_file, target, version)
        args += ["--version-file", str(version_file)]
    if target.os == "darwin" and sign.identity:
        args += ["--codesign-identity", sign.identity]
        if sign.entitlements:
            args += ["--osx-entitlements-file", str(sign.entitlements)]
    return args


def build(target: Target, python: Path, work: Path, out_dir: Path, sign: SignOptions) -> Path:
    if not SCHEMA.is_file():
        raise BuildError(f"protocol schema not found: {SCHEMA}")
    version = engine_version()
    args = pyinstaller_args(target, work, version, sign)
    print(f"[build] PyInstaller -> {target.binary_name} (engine {version})", flush=True)
    started = time.perf_counter()
    env = clean_env(PYTHONDONTWRITEBYTECODE="1")
    if subprocess.run([str(python), "-m", "PyInstaller", *args], env=env, check=False).returncode != 0:
        raise BuildError("PyInstaller failed")
    built = work / "dist" / target.binary_name
    if not built.is_file():
        raise BuildError(f"PyInstaller did not produce {built}")
    out_dir.mkdir(parents=True, exist_ok=True)
    final = out_dir / target.binary_name
    shutil.copy2(built, final)
    print(f"[build] done in {time.perf_counter() - started:.1f} s: {final} ({final.stat().st_size / 2**20:.1f} MiB)")
    return final


# ----------------------------------------------------------------------------- bundle inspection
_INSPECT = r"""
import json, re, sys
from PyInstaller.archive.readers import CArchiveReader
KEYS = {
    "private_key": rb"-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----",
    "openai_or_anthropic_key": rb"\bsk-(?:ant-|proj-)?[A-Za-z0-9_-]{32,}",
    "google_api_key": rb"\bAIza[0-9A-Za-z_-]{35}",
    "aws_access_key": rb"\bAKIA[0-9A-Z]{16}\b",
    "github_token": rb"\bgh[pousr]_[A-Za-z0-9]{36,}",
}
LIBRARIES = (".dll", ".pyd", ".so", ".dylib", ".exe")
pkg = CArchiveReader(sys.argv[1])
report = {"pkg": [], "pyz": [], "key_hits": []}
for name, entry in pkg.toc.items():
    typecode = entry[-1]
    report["pkg"].append([name, typecode])
    if typecode == "z":
        report["pyz"].extend(pkg.open_embedded_archive(name).toc.keys())
    elif typecode in ("b", "x") and not name.lower().endswith(LIBRARIES) and ".so." not in name:
        data = pkg.extract(name) or b""
        for label, pattern in KEYS.items():
            if re.search(pattern, data):
                report["key_hits"].append([name, label])
print(json.dumps(report))
"""
_SECRET_FILES = re.compile(
    r"(^|/)(\.env(\..*)?|control\.json|settings\.toml|aeris\.db|id_(rsa|ed25519|ecdsa)[^/]*|credentials[^/]*)$"
    r"|\.(key|p12|pfx|p8|keystore|jks|pem)$",
    re.IGNORECASE,
)
_ALLOWED_PEM = re.compile(r"(^|/)certifi/cacert\.pem$")  # public CA bundle used by httpx
_LIBRARIES = re.compile(r"\.(dll|pyd|so|dylib|exe)$|\.so\.", re.IGNORECASE)


def engine_modules() -> list[str]:
    src = ENGINE / "src"
    modules = []
    for path in sorted((src / "aeris_engine").rglob("*.py")):
        parts = list(path.relative_to(src).with_suffix("").parts)
        if parts[-1] == "__init__":
            parts.pop()
        modules.append(".".join(parts))
    return modules


def inspect_bundle(python: Path, binary: Path, target: Target) -> dict[str, Any]:
    out = subprocess.run([str(python), "-c", _INSPECT, str(binary)], capture_output=True, text=True, check=False)
    if out.returncode != 0:
        raise BuildError(f"cannot read the bundle: {out.stderr.strip()[-500:]}")
    raw = json.loads(out.stdout)
    names = {str(n).replace("\\", "/") for n, _ in raw["pkg"]}
    modules = set(raw["pyz"]) | {n.removesuffix(".py") for n in names}
    required = [*engine_modules(), *_REQUIRED_COMMON, *_REQUIRED_BY_OS.get(target.os, ())]
    # PyInstaller 6 stores data files like libraries ("b"); tell them apart by name.
    files = [str(n).replace("\\", "/") for n, code in raw["pkg"] if code in ("b", "x")]
    data = sorted(n for n in files if not _LIBRARIES.search(n))
    report = {
        "entries": len(raw["pkg"]),
        "modules": len(raw["pyz"]),
        "data_files": len(data),
        "missing_modules": [m for m in required if m not in modules],
        "schema_bundled": "aeris_engine/protocol/aeris-protocol.v1.schema.json" in names,
        "keyring_metadata": any(n.startswith("keyring-") and ".dist-info/" in n for n in data),
        "secret_like_files": [n for n in data if _SECRET_FILES.search(n) and not _ALLOWED_PEM.search(n)],
        "key_like_text": raw["key_hits"],
    }
    report["ok"] = (
        not report["missing_modules"]
        and report["schema_bundled"]
        and report["keyring_metadata"]
        and not report["secret_like_files"]
        and not report["key_like_text"]
    )
    return report


# ----------------------------------------------------------------------------- running the binary
def _stop(proc: subprocess.Popen[bytes], extra_pid: int | None = None) -> None:
    """Stop a process we started (and the engine child it reported), by PID only."""
    for pid in (extra_pid, proc.pid):
        if pid is None:
            continue
        with contextlib.suppress(OSError):
            os.kill(pid, signal.SIGTERM)  # TerminateProcess on Windows
    with contextlib.suppress(subprocess.TimeoutExpired):
        proc.wait(timeout=10)


def run_once(cmd: Sequence[str], env: dict[str, str], timeout: float = 60.0) -> tuple[float, str]:
    """Run a command to completion; returns (wall time in ms, stdout)."""
    started = time.perf_counter()
    proc = subprocess.run(list(cmd), capture_output=True, text=True, env=env, timeout=timeout, check=False)
    elapsed = (time.perf_counter() - started) * 1000.0
    if proc.returncode != 0:
        raise BuildError(f"`{' '.join(cmd)}` exited {proc.returncode}: {proc.stderr.strip()[-800:]}")
    return elapsed, proc.stdout


@dataclass(frozen=True)
class ServeResult:
    ready_ms: float
    exit_ms: float
    exit_code: int | None
    ready: dict[str, Any]
    rss_mib: dict[str, float]


def _reader(stream: Any, lines: queue.Queue[str | None]) -> None:
    for raw in iter(stream.readline, b""):
        lines.put(raw.decode("utf-8", "replace"))
    lines.put(None)


def process_rss_mib(pid: int) -> float | None:
    """Resident memory of a process in MiB (working set on Windows), or None if unknown."""
    try:
        if sys.platform == "win32":
            cmd = ["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"]
            raw = subprocess.run(cmd, capture_output=True, timeout=30, check=True).stdout
            fields = raw.decode("ascii", "replace").strip().split('","')
            kib = int(re.sub(r"\D", "", fields[-1])) if len(fields) >= 5 else None
        else:
            cmd = ["ps", "-o", "rss=", "-p", str(pid)]
            out = subprocess.run(cmd, capture_output=True, text=True, timeout=30, check=False).stdout
            kib = int(out.strip()) if out.strip() else None
    except (OSError, subprocess.SubprocessError, ValueError):
        return None
    return round(kib / 1024.0, 1) if kib else None


def serve_until_ready(cmd: Sequence[str], env: dict[str, str], log: Path, timeout: float = 90.0) -> ServeResult:
    """Start ``<cmd> serve --mock``, send the host token, time AERIS_READY, then close stdin."""
    token = secrets.token_hex(32)
    started = time.perf_counter()
    with log.open("ab") as err:
        proc = subprocess.Popen(
            [*cmd, "serve", "--mock"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err, env=env
        )
    assert proc.stdin is not None and proc.stdout is not None
    lines: queue.Queue[str | None] = queue.Queue()
    threading.Thread(target=_reader, args=(proc.stdout, lines), daemon=True).start()
    child: int | None = None
    try:
        proc.stdin.write((json.dumps({"host_token": token}) + "\n").encode())
        proc.stdin.flush()
        ready = _wait_ready(lines, started + timeout)
        ready_ms = (time.perf_counter() - started) * 1000.0
        child = int(ready["pid"])
        rss = {"engine": process_rss_mib(child), "launcher": process_rss_mib(proc.pid) if child != proc.pid else None}
        closing = time.perf_counter()
        proc.stdin.close()  # the engine exits when the host closes its stdin
        code = proc.wait(timeout=30)
        exit_ms = (time.perf_counter() - closing) * 1000.0
        return ServeResult(ready_ms, exit_ms, code, ready, {k: v for k, v in rss.items() if v is not None})
    except BaseException:
        _stop(proc, child)
        raise


def _wait_ready(lines: queue.Queue[str | None], deadline: float) -> dict[str, Any]:
    while True:
        remaining = deadline - time.perf_counter()
        if remaining <= 0:
            raise BuildError("timed out waiting for AERIS_READY")
        try:
            line = lines.get(timeout=remaining)
        except queue.Empty as exc:
            raise BuildError("timed out waiting for AERIS_READY") from exc
        if line is None:
            raise BuildError("the engine exited before AERIS_READY (see the log)")
        if line.startswith(READY_PREFIX):
            ready: dict[str, Any] = json.loads(line[len(READY_PREFIX) :])
            return ready


@contextlib.contextmanager
def engine_home() -> Iterator[tuple[Path, dict[str, str]]]:
    with tempfile.TemporaryDirectory(prefix="aeris-engine-check-", ignore_cleanup_errors=True) as tmp:
        home = Path(tmp)
        yield home, clean_env(AERIS_HOME=str(home / "home"), AERIS_LOG_LEVEL="INFO")


def check_binary(binary: Path, python: Path, target: Target) -> dict[str, Any]:
    result: dict[str, Any] = {"bundle": inspect_bundle(python, binary, target)}
    exe = [str(binary)]
    with engine_home() as (home, env):
        _, out = run_once([*exe, "version"], env)
        result["version"] = out.strip()
        _, out = run_once([*exe, "doctor"], env, timeout=120)
        doctor = json.loads(out)
        result["doctor"] = {k: doctor.get(k) for k in ("version", "python", "platform", "protocol", "keystore")}
        serve = serve_until_ready(exe, env, home / "serve.log")
        result["serve"] = {"ready": serve.ready, "exit_code": serve.exit_code}
        result["mcp"] = _mcp_smoke(binary, env)
    expected = engine_version()
    problems = []
    if result["version"] != expected:
        problems.append(f"version prints {result['version']!r}, expected {expected!r}")
    if not str(result["doctor"]["protocol"]).startswith("ok"):
        problems.append(f"doctor protocol: {result['doctor']['protocol']}")
    keystore = str(result["doctor"]["keystore"])
    if keystore.startswith("unavailable") or keystore in ("Keyring", "fail"):
        problems.append(f"doctor keystore: {keystore}")
    if result["serve"]["exit_code"] != 0 or result["serve"]["ready"].get("version") != expected:
        problems.append(f"serve --mock: {result['serve']}")
    if not result["mcp"]["ok"]:
        problems.append(f"mcp: {result['mcp']}")
    if not result["bundle"]["ok"]:
        problems.append(f"bundle: {result['bundle']}")
    result["ok"] = not problems
    result["problems"] = problems
    return result


def _mcp_smoke(binary: Path, env: dict[str, str]) -> dict[str, Any]:
    """`mcp` with stdin closed must start (all imports resolve) and exit by itself."""
    proc = subprocess.Popen(
        [str(binary), "mcp"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env
    )
    try:
        _, err = proc.communicate(timeout=60)
    except subprocess.TimeoutExpired:
        _stop(proc)
        return {"ok": False, "error": "did not exit after stdin closed"}
    text = err.decode("utf-8", "replace")
    failed = "Traceback" in text or "ModuleNotFoundError" in text or "ImportError" in text
    return {"ok": not failed, "exit_code": proc.returncode, "stderr_tail": text.strip()[-300:] if failed else ""}


# ----------------------------------------------------------------------------- benchmarks
def summarize(values: Sequence[float]) -> dict[str, float | int]:
    ordered = sorted(values)

    def nearest_rank(p: float) -> float:
        rank = max(1, math.ceil(p / 100.0 * len(ordered)))
        return ordered[min(rank, len(ordered)) - 1]

    return {
        "n": len(ordered),
        "p50_ms": round(nearest_rank(50), 1),
        "p95_ms": round(nearest_rank(95), 1),
        "max_ms": round(ordered[-1], 1),
        "mean_ms": round(statistics.fmean(ordered), 1),
    }


def _serve_summary(serves: Sequence[ServeResult]) -> dict[str, Any]:
    engine = [s.rss_mib["engine"] for s in serves if "engine" in s.rss_mib]
    launcher = [s.rss_mib["launcher"] for s in serves if "launcher" in s.rss_mib]
    return {
        "ready": summarize([s.ready_ms for s in serves]),
        "exit_after_stdin_close": summarize([s.exit_ms for s in serves]),
        "engine_rss_mib": {"p50": statistics.median(engine), "max": max(engine)} if engine else None,
        "launcher_rss_mib": statistics.median(launcher) if launcher else None,
        "exit_codes": sorted({str(s.exit_code) for s in serves}),
    }


_LOAD_PROBE = "import psutil; print(psutil.cpu_percent(interval=1.0))"


def system_load(python: Path) -> float | None:
    """System-wide CPU use (%) over one second, read with the build venv's psutil (an engine dependency)."""
    try:
        proc = subprocess.run(
            [str(python), "-c", _LOAD_PROBE], capture_output=True, text=True, timeout=30, check=True, env=clean_env()
        )
        return float(proc.stdout.strip())
    except (subprocess.SubprocessError, OSError, ValueError):
        return None


def bench_binary(binary: Path, python: Path, runs: int, cold_runs: int) -> dict[str, Any]:
    """Start-up of the frozen sidecar, plus the same commands on the build venv's Python as a baseline."""
    exe, baseline = [str(binary)], [str(python), "-m", "aeris_engine"]
    result: dict[str, Any] = {"binary": binary.name, "size_bytes": binary.stat().st_size}
    result["size_mib"] = round(binary.stat().st_size / 2**20, 2)
    load_before = system_load(python)
    with engine_home() as (home, env):
        cold = []
        for i in range(cold_runs):  # a fresh copy never executed before: first-launch cost
            copy = home / f"cold{i}" / binary.name
            copy.parent.mkdir()
            shutil.copy2(binary, copy)
            cold.append(run_once([str(copy), "version"], env)[0])
            shutil.rmtree(copy.parent, ignore_errors=True)
        run_once([*exe, "version"], env)  # warm-up
        warm = [run_once([*exe, "version"], env)[0] for _ in range(runs)]
        serves = [serve_until_ready(exe, env, home / "serve.log") for _ in range(runs)]
        run_once([*baseline, "version"], env)  # warm-up
        base_version = [run_once([*baseline, "version"], env)[0] for _ in range(runs)]
        base_serves = [serve_until_ready(baseline, env, home / "serve-py.log") for _ in range(runs)]
    result["version_cold"] = summarize(cold) if cold else None
    result["version_warm"] = summarize(warm)
    result["serve_mock"] = _serve_summary(serves)
    result["baseline_python"] = {"version": summarize(base_version), "serve_mock": _serve_summary(base_serves)}
    result["cpu_load_pct"] = {"before": load_before, "after": system_load(python)}  # 1 s samples, whole system
    return result


def machine_info() -> dict[str, Any]:
    return {
        "os": f"{platform.system()} {platform.release()} ({platform.version()})",
        "machine": platform.machine(),
        "processor": platform.processor(),
        "cpu_logical": os.cpu_count(),
        "python_for_script": sys.version.split()[0],
    }


# ----------------------------------------------------------------------------- CLI
def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Build the Aeris Engine sidecar with PyInstaller.")
    parser.add_argument("--target", help="Rust target triple (default: host triple from `rustc -vV`)")
    parser.add_argument("--venv", type=Path, help="build venv (default: <dev home>/engine-build-venv)")
    parser.add_argument("--python", default="3.12", help="Python request passed to uv (default: 3.12)")
    parser.add_argument("--no-sync", action="store_true", help="use the build venv as it is")
    parser.add_argument("--out-dir", type=Path, default=DEFAULT_OUT, help="where the sidecar is written")
    parser.add_argument("--work-dir", type=Path, help="PyInstaller work folder (default: a temporary folder)")
    parser.add_argument("--keep-work", action="store_true", help="keep the PyInstaller work folder")
    parser.add_argument("--skip-build", action="store_true", help="only --check/--bench an existing sidecar")
    parser.add_argument("--check", action="store_true", help="smoke-test the built binary and its contents")
    parser.add_argument("--bench", type=int, metavar="N", default=0, help="measure start-up times with N runs")
    parser.add_argument("--cold-runs", type=int, default=5, help="fresh-copy runs for the cold measurement")
    parser.add_argument("--report", type=Path, help="write the check/bench results as JSON")
    parser.add_argument("--codesign-identity", help="macOS: sign the bundled binaries with this identity")
    parser.add_argument("--entitlements", type=Path, help="macOS: entitlements for --codesign-identity")
    args = parser.parse_args(argv)
    try:
        return _run(args)
    except (BuildError, subprocess.SubprocessError, OSError) as exc:
        print(f"[build] error: {exc}", file=sys.stderr)
        return 1


def _run(args: argparse.Namespace) -> int:
    target = parse_target(args.target or host_triple())
    venv = args.venv or dev_home() / "engine-build-venv"
    python = venv_python(venv)
    if not args.no_sync and not args.skip_build:
        sync_build_venv(venv, args.python)
    if not python.is_file():
        raise BuildError(f"build venv has no Python: {python}")
    check_interpreter(python, target)
    binary = args.out_dir / target.binary_name
    if not args.skip_build:
        binary = _build_in_workdir(args, target, python)
    elif not binary.is_file():
        raise BuildError(f"no sidecar to check: {binary}")
    report: dict[str, Any] = {"target": target.triple, "engine_version": engine_version(), "machine": machine_info()}
    report["size_bytes"] = binary.stat().st_size
    if args.check:
        report["check"] = check_binary(binary, python, target)
        print(json.dumps(report["check"], indent=2))
    if args.bench > 0:
        report["bench"] = bench_binary(binary, python, args.bench, args.cold_runs)
        print(json.dumps(report["bench"], indent=2))
    if args.report:
        args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    if args.check and not report["check"]["ok"]:
        print("[build] check FAILED: " + "; ".join(report["check"]["problems"]), file=sys.stderr)
        return 1
    return 0


def _build_in_workdir(args: argparse.Namespace, target: Target, python: Path) -> Path:
    sign = SignOptions(args.codesign_identity, args.entitlements)
    if args.work_dir:
        args.work_dir.mkdir(parents=True, exist_ok=True)
        return build(target, python, args.work_dir, args.out_dir, sign)
    work = Path(tempfile.mkdtemp(prefix="aeris-engine-build-"))
    try:
        return build(target, python, work, args.out_dir, sign)
    finally:
        if args.keep_work:
            print(f"[build] work folder kept: {work}")
        else:
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
