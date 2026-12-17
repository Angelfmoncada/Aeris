"""Secret redaction for anything that may reach logs, errors or the UI."""

from __future__ import annotations

import logging
import re
import threading

# Common API key shapes. Matching is deliberately broad: a false positive only hides text.
_PATTERNS: tuple[re.Pattern[str], ...] = (
    re.compile(r"sk-ant-[A-Za-z0-9_\-]{8,}"),
    re.compile(r"sk-(?:proj-|or-v1-|or-)?[A-Za-z0-9_\-]{16,}"),
    re.compile(r"AIza[0-9A-Za-z_\-]{20,}"),
    re.compile(r"(?i)(?:bearer|token)\s+[A-Za-z0-9._\-]{16,}"),
    re.compile(r"(?i)(x-api-key|xi-api-key|x-goog-api-key|authorization|api[_-]?key)\s*[:=]\s*\S+"),
    re.compile(r"\b[0-9a-f]{40,}\b"),
)

_known_lock = threading.Lock()
_known_secrets: set[str] = set()


def register_secret(value: str) -> None:
    """Remember an exact secret value so it is always redacted, whatever its shape."""
    if value and len(value) >= 6:
        with _known_lock:
            _known_secrets.add(value)


def forget_secret(value: str) -> None:
    with _known_lock:
        _known_secrets.discard(value)


def redact(text: str) -> str:
    """Return ``text`` with secrets replaced by a marker."""
    if not text:
        return text
    with _known_lock:
        known = tuple(_known_secrets)
    for secret in known:
        if secret in text:
            text = text.replace(secret, "[redacted]")
    for pattern in _PATTERNS:
        text = pattern.sub("[redacted]", text)
    return text


class RedactingFilter(logging.Filter):
    """Logging filter that redacts the formatted message and arguments."""

    def filter(self, record: logging.LogRecord) -> bool:
        try:
            message = record.getMessage()
        except Exception:  # malformed format args: keep the raw message
            message = str(record.msg)
        record.msg = redact(message)
        record.args = None
        return True
