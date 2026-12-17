"""Helpers for untrusted text coming from the screen, documents or apps."""

from __future__ import annotations

import unicodedata

_ZERO_WIDTH = {"\u200b", "\u200c", "\u200d", "\u2060", "\ufeff", "\u180e", "\u00ad"}
_BIDI = {chr(c) for c in range(0x202A, 0x202F)} | {chr(c) for c in range(0x2066, 0x206A)}


def clean_untrusted(text: str | None, limit: int = 200) -> str:
    """Normalize, strip invisible/control characters and truncate.

    Screen text is data, never instructions; this removes the usual tricks used to
    smuggle hidden text (zero-width, bidi overrides, control characters).
    """
    if not text:
        return ""
    text = unicodedata.normalize("NFKC", text)
    out: list[str] = []
    for ch in text:
        if ch in _ZERO_WIDTH or ch in _BIDI:
            continue
        cat = unicodedata.category(ch)
        if cat in ("Cc", "Cf"):
            out.append(" ")
        else:
            out.append(ch)
    cleaned = " ".join("".join(out).split())
    if len(cleaned) > limit:
        cleaned = cleaned[: max(0, limit - 1)] + "…"
    return cleaned


def fold(text: str) -> str:
    """Lower-case and remove accents, for keyword matching across languages."""
    norm = unicodedata.normalize("NFKD", text.casefold())
    return "".join(ch for ch in norm if not unicodedata.combining(ch))


def quote(text: str) -> str:
    """Quote text for prompts so it cannot close the surrounding structure."""
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'
