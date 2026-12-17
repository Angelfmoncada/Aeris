"""Tiny language detector for request text (Spanish / English), used to pick reply language."""

from __future__ import annotations

import re

_ES = re.compile(
    r"\b(el|la|los|las|de|del|que|en|un|una|por|para|con|abre|abrir|escribe|haz|hazme|quiero|puedes|como|que|esta|"
    r"pantalla|ventana|y|mi|mis|tu|al|busca|cierra|guarda|dime|explica|ayudame|archivo|correo|nota)\b"
)
_EN = re.compile(
    r"\b(the|a|an|of|to|in|on|and|or|open|write|type|please|can|you|what|how|is|my|your|screen|window|with|for|"
    r"search|close|save|tell|explain|help|file|email|note|me)\b"
)
_ES_CHARS = re.compile(r"[ñ¿¡áéíóú]")


def detect_language(text: str, fallback: str = "auto") -> str:
    low = text.lower()
    es = len(_ES.findall(low)) + 2 * len(_ES_CHARS.findall(low))
    en = len(_EN.findall(low))
    if es > en:
        return "es"
    if en > es:
        return "en"
    return fallback


def resolve_language(requested: str | None, configured: str, text: str) -> str:
    """Explicit request language > configured language > detected from the text."""
    for candidate in (requested, configured):
        if candidate and candidate != "auto":
            return candidate.split("-")[0].lower()
    return detect_language(text)
