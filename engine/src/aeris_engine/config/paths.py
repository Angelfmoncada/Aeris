"""Per-user directories for configuration, data and logs."""

from __future__ import annotations

import os
import sys
from dataclasses import dataclass
from pathlib import Path

APP_DIR = "Aeris"


@dataclass(frozen=True)
class AppPaths:
    config_dir: Path
    data_dir: Path
    log_dir: Path

    @property
    def settings_file(self) -> Path:
        return self.config_dir / "settings.toml"

    @property
    def database(self) -> Path:
        return self.data_dir / "aeris.db"

    @property
    def control_file(self) -> Path:
        return self.data_dir / "control.json"

    def ensure(self) -> AppPaths:
        for path in (self.config_dir, self.data_dir, self.log_dir):
            path.mkdir(parents=True, exist_ok=True)
            restrict_permissions(path)
        return self


def restrict_permissions(path: Path) -> None:
    """Best effort: owner-only access on POSIX. Windows profile folders are already per-user."""
    if os.name == "posix":
        try:
            path.chmod(0o700 if path.is_dir() else 0o600)
        except OSError:
            pass


def default_paths() -> AppPaths:
    override = os.environ.get("AERIS_HOME")
    if override:
        base = Path(override)
        return AppPaths(base / "config", base / "data", base / "logs")
    if sys.platform == "win32":
        roaming = Path(os.environ.get("APPDATA", Path.home() / "AppData" / "Roaming"))
        local = Path(os.environ.get("LOCALAPPDATA", Path.home() / "AppData" / "Local"))
        return AppPaths(roaming / APP_DIR, local / APP_DIR, local / APP_DIR / "logs")
    if sys.platform == "darwin":
        support = Path.home() / "Library" / "Application Support" / APP_DIR
        return AppPaths(support, support, Path.home() / "Library" / "Logs" / APP_DIR)
    config = Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config")) / "aeris"
    data = Path(os.environ.get("XDG_DATA_HOME", Path.home() / ".local" / "share")) / "aeris"
    return AppPaths(config, data, data / "logs")
