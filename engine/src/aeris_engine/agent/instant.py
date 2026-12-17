"""Instant commands: common requests (es/en) resolved locally without a model call.

They produce ordinary planner lines, so they go through the same safety engine and executor.
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from typing import Any

from aeris_engine.agent.actions import parse_line
from aeris_engine.util.text import fold

APPS: dict[str, str] = {
    "bloc de notas": "notepad",
    "notepad": "notepad",
    "notas": "notepad",
    "calculadora": "calc",
    "calculator": "calc",
    "calc": "calc",
    "explorador de archivos": "explorer",
    "explorador": "explorer",
    "file explorer": "explorer",
    "explorer": "explorer",
    "paint": "mspaint",
    "word": "winword",
    "excel": "excel",
    "powerpoint": "powerpnt",
    "outlook": "outlook",
    "edge": "msedge",
    "microsoft edge": "msedge",
    "navegador": "msedge",
    "browser": "msedge",
    "chrome": "chrome",
    "google chrome": "chrome",
    "firefox": "firefox",
    "configuracion": "ms-settings:",
    "ajustes": "ms-settings:",
    "settings": "ms-settings:",
    "terminal": "wt",
    "textedit": "TextEdit",
    "safari": "Safari",
    "finder": "Finder",
}

_LEAD = re.compile(r"^(?:aeris[,:]?\s+)?(?:(?:por favor|please|porfa)[,]?\s+)?")
_TRAIL = re.compile(r"[\s,]*(?:por favor|please)?[\s.!?]*$")
_ART = r"(?:(?:el|la|los|las|un|una|the|an?|my|mi)\s+)?"


@dataclass(frozen=True)
class InstantCommand:
    lines: tuple[Any, ...]
    reply: dict[str, str]
    language: str

    def reply_for(self, language: str) -> str:
        return self.reply.get(language) or self.reply.get(self.language) or next(iter(self.reply.values()))


def _cmd(lang: str, lines: list[dict[str, Any]], es: str, en: str) -> InstantCommand:
    return InstantCommand(tuple(parse_line(obj) for obj in lines), {"es": es, "en": en}, lang)


_KEYS: tuple[tuple[str, str, str, str, str], ...] = (
    # pattern, language, keys, reply es, reply en
    (r"(copia|copiar)( eso| esto| lo seleccionado)?", "es", "ctrl+c", "Copiado.", "Copied."),
    (r"copy( this| that| it)?", "en", "ctrl+c", "Copiado.", "Copied."),
    (r"(pega|pegar)( eso| esto| aqui)?", "es", "ctrl+v", "Pegado.", "Pasted."),
    (r"paste( it| here)?", "en", "ctrl+v", "Pegado.", "Pasted."),
    (r"(deshaz|deshacer)( eso| lo ultimo)?", "es", "ctrl+z", "Deshecho.", "Undone."),
    (r"undo( that)?", "en", "ctrl+z", "Deshecho.", "Undone."),
    (r"(rehaz|rehacer)", "es", "ctrl+y", "Rehecho.", "Redone."),
    (r"redo", "en", "ctrl+y", "Rehecho.", "Redone."),
    (r"(guarda|guardar)( el archivo| esto| los cambios)?", "es", "ctrl+s", "Guardado.", "Saved."),
    (r"save( the file| this| changes)?", "en", "ctrl+s", "Guardado.", "Saved."),
    (r"selecciona(r)? todo", "es", "ctrl+a", "Todo seleccionado.", "Selected all."),
    (r"select all", "en", "ctrl+a", "Todo seleccionado.", "Selected all."),
    (r"(nueva pestana|abre una pestana nueva|abre una nueva pestana)", "es", "ctrl+t", "Nueva pestaña.", "New tab."),
    (r"(open a )?new tab", "en", "ctrl+t", "Nueva pestaña.", "New tab."),
    (r"(recarga|actualiza)( la pagina)?", "es", "f5", "Recargado.", "Reloaded."),
    (r"(reload|refresh)( the page)?", "en", "f5", "Recargado.", "Reloaded."),
    (r"(sube|subir) (el )?volumen", "es", "volumeup", "Volumen arriba.", "Volume up."),
    (r"(turn )?(the )?volume up", "en", "volumeup", "Volumen arriba.", "Volume up."),
    (r"(baja|bajar) (el )?volumen", "es", "volumedown", "Volumen abajo.", "Volume down."),
    (r"(turn )?(the )?volume down", "en", "volumedown", "Volumen abajo.", "Volume down."),
    (r"(silencia|silenciar|quita el sonido)", "es", "volumemute", "Silencio alternado.", "Mute toggled."),
    (r"mute", "en", "volumemute", "Silencio alternado.", "Mute toggled."),
)
_KEY_PATTERNS = tuple((re.compile(rf"^{p}$"), lang, keys, es, en) for p, lang, keys, es, en in _KEYS)

_OPEN = re.compile(
    rf"^(?P<verb>abre|abrir|inicia|iniciar|ejecuta|lanza|open|launch|start|run)\s+{_ART}(?P<app>.{{2,40}})$"
)
_SWITCH = re.compile(
    rf"^(?:(?P<es>cambia|cambiate|ve|vete|pasa|ir)\s+(?:a|al)\s+(?:la\s+)?ventana\s+(?:de\s+)?{_ART}"
    rf"|(?P<en>switch|go)\s+to\s+(?:the\s+)?(?:window\s+(?:of\s+)?)?{_ART})(?P<name>.{{2,60}})$"
)
_WINDOW = re.compile(
    r"^(?:(?P<es>minimiza|maximiza|restaura|cierra)(?:r)?\s+(?:la\s+|esta\s+)?ventana"
    r"|(?P<en>minimize|maximize|restore|close)\s+(?:the\s+|this\s+)?window)$"
)
_SCROLL = re.compile(
    r"^(?:(?:desplazate|desplazar|haz scroll|scroll|baja|sube)\s+(?:hacia\s+)?(?P<es>abajo|arriba)"
    r"|scroll\s+(?P<en>down|up))$"
)
_WINDOW_ACTIONS = {"minimiza": "minimize", "maximiza": "maximize", "restaura": "restore", "cierra": "close"}
_WINDOW_REPLY = {
    "minimize": ("Ventana minimizada.", "Window minimized."),
    "maximize": ("Ventana maximizada.", "Window maximized."),
    "restore": ("Ventana restaurada.", "Window restored."),
    "close": ("Ventana cerrada.", "Window closed."),
}


def normalize(text: str) -> str:
    folded = fold(text).strip()
    folded = _LEAD.sub("", folded)
    folded = _TRAIL.sub("", folded)
    return re.sub(r"\s+", " ", folded)


def match(text: str) -> InstantCommand | None:
    """Return a local command for ``text`` or None when a model should plan it."""
    if len(text) > 80 or "\n" in text:
        return None
    t = normalize(text)
    for pattern, lang, keys, es, en in _KEY_PATTERNS:
        if pattern.match(t):
            return _cmd(lang, [{"op": "key", "keys": keys}], es, en)
    if m := _OPEN.match(t):
        app = APPS.get(m.group("app").strip())
        if app is None:
            return None
        lang = "en" if m.group("verb") in ("open", "launch", "start", "run") else "es"
        return _cmd(
            lang, [{"op": "open_app", "name": app}], f"Abriendo {m.group('app')}.", f"Opening {m.group('app')}."
        )
    if m := _SWITCH.match(t):
        name = m.group("name").strip()
        lang = "es" if m.group("es") else "en"
        app = APPS.get(name)
        line = (
            {"op": "switch_window", "process": app}
            if app and not app.endswith(":")
            else {"op": "switch_window", "title": name}
        )
        return _cmd(lang, [line], f"Cambiando a {name}.", f"Switching to {name}.")
    if m := _WINDOW.match(t):
        verb = m.group("es") or m.group("en")
        action = _WINDOW_ACTIONS.get(verb, verb)
        es, en = _WINDOW_REPLY[action]
        return _cmd("es" if m.group("es") else "en", [{"op": "window", "action": action}], es, en)
    if m := _SCROLL.match(t):
        word = m.group("es") or m.group("en")
        direction = {"abajo": "down", "arriba": "up"}.get(word, word)
        return _cmd(
            "es" if m.group("es") else "en",
            [{"op": "scroll", "direction": direction, "amount": 5}],
            "Desplazado.",
            "Scrolled.",
        )
    return None
