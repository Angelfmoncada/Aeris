"""Memory: SQLite history of tasks, steps and conversation, with retention and full deletion.

Screenshots and audio are never stored. Text is redacted before it is written.
"""

from __future__ import annotations

import asyncio
import json
import logging
import sqlite3
import threading
from pathlib import Path
from typing import Any

from aeris_engine.util.ids import now_ms
from aeris_engine.util.redact import redact

log = logging.getLogger(__name__)

_SCHEMA = """
CREATE TABLE IF NOT EXISTS tasks (
    task_id TEXT PRIMARY KEY,
    text TEXT NOT NULL,
    mode TEXT NOT NULL,
    state TEXT NOT NULL,
    phase TEXT,
    steps INTEGER NOT NULL DEFAULT 0,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL,
    plan TEXT,
    result TEXT,
    source TEXT
);
CREATE INDEX IF NOT EXISTS tasks_created ON tasks(created_ms);
CREATE TABLE IF NOT EXISTS steps (
    task_id TEXT NOT NULL,
    idx INTEGER NOT NULL,
    op TEXT NOT NULL,
    summary TEXT,
    status TEXT NOT NULL,
    risk TEXT,
    error TEXT,
    via TEXT,
    exec_ms REAL,
    updated_ms INTEGER NOT NULL,
    PRIMARY KEY (task_id, idx)
);
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id TEXT,
    role TEXT NOT NULL,
    text TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS messages_created ON messages(created_ms);
"""


class MemoryStore:
    """Synchronous SQLite core with async wrappers (run in a worker thread)."""

    def __init__(self, path: Path | None, enabled: bool = True) -> None:
        self.enabled = enabled
        self._lock = threading.Lock()
        target = str(path) if path is not None else ":memory:"
        if path is not None:
            path.parent.mkdir(parents=True, exist_ok=True)
        self._db = sqlite3.connect(target, check_same_thread=False, isolation_level=None)
        self._db.row_factory = sqlite3.Row
        with self._lock:
            self._db.execute("PRAGMA journal_mode=WAL")
            self._db.execute("PRAGMA secure_delete=ON")
            self._db.executescript(_SCHEMA)
            self._db.execute("PRAGMA user_version=1")

    def close(self) -> None:
        with self._lock:
            self._db.close()

    # ------------------------------------------------------------------ sync core
    def _exec(self, sql: str, args: tuple[Any, ...] = ()) -> sqlite3.Cursor:
        with self._lock:
            return self._db.execute(sql, args)

    def save_task_sync(self, summary: dict[str, Any], source: str = "") -> None:
        if not self.enabled:
            return
        self._exec(
            """INSERT INTO tasks(task_id, text, mode, state, phase, steps, created_ms, updated_ms, plan, result, source)
               VALUES (?,?,?,?,?,?,?,?,?,?,?)
               ON CONFLICT(task_id) DO UPDATE SET mode=excluded.mode, state=excluded.state, phase=excluded.phase,
               steps=excluded.steps, updated_ms=excluded.updated_ms, plan=excluded.plan, result=excluded.result""",
            (
                summary["task_id"],
                redact(summary["text"]),
                summary["mode"],
                summary["state"],
                summary.get("phase"),
                summary.get("steps", 0),
                summary["created_ms"],
                summary["updated_ms"],
                json.dumps(summary.get("plan") or [], ensure_ascii=False),
                json.dumps(summary["result"], ensure_ascii=False) if summary.get("result") else None,
                source,
            ),
        )

    def save_step_sync(self, step: dict[str, Any]) -> None:
        if not self.enabled:
            return
        self._exec(
            """INSERT INTO steps(task_id, idx, op, summary, status, risk, error, via, exec_ms, updated_ms)
               VALUES (?,?,?,?,?,?,?,?,?,?)
               ON CONFLICT(task_id, idx) DO UPDATE SET status=excluded.status, risk=excluded.risk,
               error=excluded.error, via=excluded.via, exec_ms=excluded.exec_ms, updated_ms=excluded.updated_ms""",
            (
                step["task_id"],
                step["index"],
                step["op"],
                redact(step.get("summary", "")),
                step["status"],
                step.get("risk"),
                redact(step.get("error", "")) or None,
                step.get("via"),
                step.get("exec_ms"),
                int(now_ms()),
            ),
        )

    def add_message_sync(self, task_id: str | None, role: str, text: str) -> None:
        if not self.enabled or not text:
            return
        self._exec(
            "INSERT INTO messages(task_id, role, text, created_ms) VALUES (?,?,?,?)",
            (task_id, role, redact(text)[:4000], int(now_ms())),
        )

    @staticmethod
    def _row_summary(row: sqlite3.Row) -> dict[str, Any]:
        out: dict[str, Any] = {
            "task_id": row["task_id"],
            "text": row["text"],
            "mode": row["mode"],
            "state": row["state"],
            "steps": int(row["steps"]),
            "created_ms": int(row["created_ms"]),
            "updated_ms": int(row["updated_ms"]),
        }
        if row["phase"]:
            out["phase"] = row["phase"]
        plan = json.loads(row["plan"]) if row["plan"] else []
        if plan:
            out["plan"] = plan
        if row["result"]:
            out["result"] = json.loads(row["result"])
        return out

    def list_tasks_sync(self, limit: int = 50, before_ms: int | None = None) -> list[dict[str, Any]]:
        if before_ms is None:
            cur = self._exec("SELECT * FROM tasks ORDER BY created_ms DESC LIMIT ?", (limit,))
        else:
            cur = self._exec(
                "SELECT * FROM tasks WHERE created_ms < ? ORDER BY created_ms DESC LIMIT ?", (before_ms, limit)
            )
        return [self._row_summary(row) for row in cur.fetchall()]

    def get_task_sync(self, task_id: str) -> dict[str, Any] | None:
        row = self._exec("SELECT * FROM tasks WHERE task_id = ?", (task_id,)).fetchone()
        return self._row_summary(row) if row else None

    def steps_sync(self, task_id: str) -> list[dict[str, Any]]:
        cur = self._exec("SELECT * FROM steps WHERE task_id = ? ORDER BY idx", (task_id,))
        return [dict(row) for row in cur.fetchall()]

    def recent_messages_sync(self, limit: int = 8) -> list[dict[str, Any]]:
        cur = self._exec("SELECT task_id, role, text, created_ms FROM messages ORDER BY id DESC LIMIT ?", (limit,))
        return [dict(row) for row in reversed(cur.fetchall())]

    def clear_sync(self) -> int:
        with self._lock:
            count = int(self._db.execute("SELECT COUNT(*) FROM tasks").fetchone()[0])
            self._db.execute("DELETE FROM steps")
            self._db.execute("DELETE FROM messages")
            self._db.execute("DELETE FROM tasks")
            self._db.execute("VACUUM")
        return count

    def prune_sync(self, days: int) -> int:
        if days <= 0:
            return 0
        cutoff = int(now_ms()) - days * 86_400_000
        with self._lock:
            ids = [r[0] for r in self._db.execute("SELECT task_id FROM tasks WHERE created_ms < ?", (cutoff,))]
            for task_id in ids:
                self._db.execute("DELETE FROM steps WHERE task_id = ?", (task_id,))
                self._db.execute("DELETE FROM tasks WHERE task_id = ?", (task_id,))
            self._db.execute("DELETE FROM messages WHERE created_ms < ?", (cutoff,))
        return len(ids)

    # ------------------------------------------------------------------ async API
    async def save_task(self, summary: dict[str, Any], source: str = "") -> None:
        await self._safe(self.save_task_sync, summary, source)

    async def save_step(self, step: dict[str, Any]) -> None:
        await self._safe(self.save_step_sync, step)

    async def add_message(self, task_id: str | None, role: str, text: str) -> None:
        await self._safe(self.add_message_sync, task_id, role, text)

    async def list_tasks(self, limit: int = 50, before_ms: int | None = None) -> list[dict[str, Any]]:
        return await asyncio.to_thread(self.list_tasks_sync, limit, before_ms)

    async def get_task(self, task_id: str) -> dict[str, Any] | None:
        return await asyncio.to_thread(self.get_task_sync, task_id)

    async def recent_messages(self, limit: int = 8) -> list[dict[str, Any]]:
        return await asyncio.to_thread(self.recent_messages_sync, limit)

    async def clear(self) -> int:
        return await asyncio.to_thread(self.clear_sync)

    async def prune(self, days: int) -> int:
        return await asyncio.to_thread(self.prune_sync, days)

    @staticmethod
    async def _safe(fn: Any, *args: Any) -> None:
        # History must never break a task: log and continue on storage errors.
        try:
            await asyncio.to_thread(fn, *args)
        except sqlite3.Error as exc:
            log.error("history write failed: %s", exc)
