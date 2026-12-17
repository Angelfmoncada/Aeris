"""Pure risk rules. No I/O: everything here is deterministic and unit-tested."""

from __future__ import annotations

import re
from dataclasses import dataclass
from urllib.parse import urlsplit

from aeris_engine.util.text import fold

RISK_ORDER = ("safe", "low", "medium", "high", "critical")


def max_risk(*levels: str) -> str:
    return max(levels, key=RISK_ORDER.index)


def bump(level: str, steps: int = 1) -> str:
    return RISK_ORDER[min(RISK_ORDER.index(level) + steps, len(RISK_ORDER) - 1)]


@dataclass(frozen=True)
class RiskHit:
    level: str
    category: str
    reason: str


# Keyword stems per category, accent-free and case-folded. Matched on word boundaries.
_CATEGORY_WORDS: dict[str, tuple[str, ...]] = {
    "send": (
        "send",
        "submit",
        "publish",
        "post",
        "tweet",
        "share",
        "reply all",
        "enviar",
        "envia",
        "mandar",
        "publicar",
        "compartir",
        "responder a todos",
        "enviar mensaje",
        "senden",
        "absenden",
        "envoyer",
        "publier",
        "inviare",
        "pubblica",
        "enviar agora",
    ),
    "payment": (
        "pay",
        "pay now",
        "buy",
        "buy now",
        "purchase",
        "checkout",
        "place order",
        "order now",
        "subscribe",
        "donate",
        "transfer",
        "pagar",
        "comprar",
        "finalizar compra",
        "realizar pedido",
        "suscribirse",
        "suscribir",
        "donar",
        "transferir",
        "bezahlen",
        "kaufen",
        "payer",
        "acheter",
        "paga",
        "acquista",
    ),
    "delete": (
        "delete",
        "remove",
        "erase",
        "destroy",
        "wipe",
        "empty trash",
        "empty recycle bin",
        "uninstall",
        "format",
        "factory reset",
        "eliminar",
        "borrar",
        "suprimir",
        "vaciar papelera",
        "desinstalar",
        "formatear",
        "restablecer",
        "loschen",
        "entfernen",
        "supprimer",
        "effacer",
        "elimina",
        "cancella",
    ),
    "account": (
        "close account",
        "delete account",
        "deactivate",
        "cerrar cuenta",
        "eliminar cuenta",
        "desactivar cuenta",
        "sign out everywhere",
        "revoke",
    ),
    "security": (
        "firewall",
        "antivirus",
        "defender",
        "real-time protection",
        "proteccion en tiempo real",
        "bitlocker",
        "run as administrator",
        "ejecutar como administrador",
        "user account control",
        "registry",
        "registro de windows",
        "disable protection",
        "desactivar proteccion",
    ),
    "legal": ("accept terms", "i agree", "agree and continue", "acepto", "aceptar terminos", "aceptar y continuar"),
}
_CATEGORY_LEVEL = {
    "send": "high",
    "payment": "high",
    "delete": "high",
    "account": "high",
    "security": "high",
    "legal": "medium",
}
_CATEGORY_RES: dict[str, re.Pattern[str]] = {
    cat: re.compile(r"(?<![a-z0-9])(?:" + "|".join(re.escape(w) for w in words) + r")(?![a-z0-9])")
    for cat, words in _CATEGORY_WORDS.items()
}

# Dangerous commands typed anywhere are blocked outright: the user can run them personally.
_DENY_TYPED: tuple[tuple[re.Pattern[str], str], ...] = tuple(
    (re.compile(p, re.IGNORECASE), why)
    for p, why in (
        (r"\brm\s+(-[a-z]*\s+)*-[a-z]*(rf|fr)[a-z]*\b", "recursive forced delete"),
        (r"\b(del|erase)\s+(/[a-z]\s*)*/[sq]", "recursive delete"),
        (r"\b(rd|rmdir)\s+(/[a-z]\s*)*/s", "recursive directory removal"),
        (r"\bformat(\.com)?\s+[a-z]:", "disk format"),
        (r"\bdiskpart\b", "disk partitioning"),
        (r"remove-item\b.*-recurse", "recursive delete"),
        (r"\breg(\.exe)?\s+delete\b", "registry deletion"),
        (r"\b(vssadmin|wbadmin)\s+delete\b", "backup deletion"),
        (r"\bbcdedit\b", "boot configuration change"),
        (r"\bcipher\s+/w", "disk wipe"),
        (r"set-mppreference\b.*disable", "antivirus disable"),
        (r"\b(powershell|pwsh)(\.exe)?\b.*\s-(e|ec|en|enc|encodedcommand)\s", "encoded PowerShell"),
        (
            r"\b(iwr|irm|invoke-webrequest|invoke-restmethod|curl|wget)\b.*\|\s*(iex|invoke-expression|sh|bash|zsh|python)",
            "download and execute",
        ),
        (r"\bmkfs(\.\w+)?\b", "filesystem format"),
        (r"\bdd\s+if=", "raw disk write"),
        (r"\bshutdown(\.exe)?\s+(/[srfp]|-[hrp])", "shutdown or restart"),
        (r":\(\)\s*\{\s*:\|:&\s*\};:", "fork bomb"),
        (r"\bchmod\s+-r\s+777\s+/", "permission wipe"),
        (r"\bnet\s+user\s+\S+\s+\S*\s*/add\b", "account creation"),
        (r"\bschtasks\b.*\s/create\b", "scheduled task creation"),
        (r"set-executionpolicy\s+(unrestricted|bypass)", "execution policy change"),
        (r"\btakeown\b.*\s/f\b", "ownership takeover"),
        (r"\bicacls\b.*\s/grant\b", "permission change"),
    )
)

TERMINAL_PROCESSES = frozenset(
    {
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "windowsterminal.exe",
        "wt.exe",
        "conhost.exe",
        "bash.exe",
        "wsl.exe",
        "mintty.exe",
        "openconsole.exe",
        "terminal",
        "iterm2",
        "alacritty",
        "wezterm-gui.exe",
        "kitty",
    }
)
MESSAGING_PROCESSES = frozenset(
    {
        "outlook.exe",
        "olk.exe",
        "thunderbird.exe",
        "whatsapp.exe",
        "telegram.exe",
        "slack.exe",
        "teams.exe",
        "ms-teams.exe",
        "discord.exe",
        "signal.exe",
        "messenger.exe",
        "mail",
        "messages",
        "skype.exe",
        "zoom.exe",
    }
)
BROWSER_PROCESSES = frozenset(
    {
        "chrome.exe",
        "msedge.exe",
        "firefox.exe",
        "brave.exe",
        "opera.exe",
        "vivaldi.exe",
        "arc.exe",
        "safari",
        "google chrome",
        "microsoft edge",
        "firefox",
    }
)
SYSTEM_TOOLS = {
    "regedit": "high",
    "gpedit": "high",
    "gpedit.msc": "high",
    "diskpart": "high",
    "cmd": "medium",
    "powershell": "medium",
    "pwsh": "medium",
    "terminal": "medium",
    "windows terminal": "medium",
    "mmc": "medium",
    "taskmgr": "medium",
    "services.msc": "high",
    "compmgmt.msc": "high",
    "control": "medium",
}
_SEARCH_WORDS = re.compile(
    r"(?<![a-z])(search|buscar|busqueda|find|address|direccion|url|omnibox|filter|filtrar)(?![a-z])"
)
_MESSAGE_WORDS = re.compile(
    r"(?<![a-z])(message|mensaje|chat|reply|responder|comment|comentario|compose|redactar|write a|escribe un|post)"
    r"(?![a-z])"
)

_KEY_RISK: dict[str, RiskHit] = {
    "alt+f4": RiskHit("high", "close", "closes the active window or app"),
    "ctrl+w": RiskHit("medium", "close", "closes the current tab or document"),
    "ctrl+q": RiskHit("high", "close", "quits the application"),
    "ctrl+f4": RiskHit("medium", "close", "closes the current document"),
    "shift+delete": RiskHit("high", "delete", "permanently deletes the selection"),
    "ctrl+enter": RiskHit("high", "send", "sends in many mail and chat apps"),
    "alt+s": RiskHit("high", "send", "sends in many mail apps"),
    "ctrl+shift+enter": RiskHit("high", "send", "submits in some apps"),
    "win+r": RiskHit("medium", "system", "opens the Run dialog"),
    "win+x": RiskHit("medium", "system", "opens the system menu"),
    "win+l": RiskHit("high", "system", "locks the computer"),
    "ctrl+shift+esc": RiskHit("medium", "system", "opens Task Manager"),
    "ctrl+alt+delete": RiskHit("critical", "system", "secure attention sequence"),
    "ctrl+p": RiskHit("low", "print", "opens printing"),
    "ctrl+s": RiskHit("low", "save", "saves the document"),
    "ctrl+shift+s": RiskHit("low", "save", "save as"),
}


def classify_text(text: str) -> list[RiskHit]:
    """Risk categories mentioned by an element name, window title or link text."""
    folded = fold(text)
    hits: list[RiskHit] = []
    for cat, pattern in _CATEGORY_RES.items():
        if pattern.search(folded):
            hits.append(RiskHit(_CATEGORY_LEVEL[cat], cat, f"target mentions '{cat}'"))
    return hits


def denied_typed_text(text: str) -> str | None:
    """Return why typing this text is blocked, or None."""
    normalized = text.replace("^", "").replace("`", "")
    for pattern, why in _DENY_TYPED:
        if pattern.search(normalized):
            return why
    return None


def key_risk(keys: str) -> RiskHit:
    hit = _KEY_RISK.get(keys)
    if hit:
        return hit
    if keys == "delete":
        return RiskHit("low", "edit", "deletes the selection")
    if keys in ("enter", "space"):
        return RiskHit("medium", "commit", "may submit or activate the focused control")
    if keys.startswith("win+"):
        return RiskHit("low", "system", "Windows shortcut")
    return RiskHit("safe", "input", "keyboard input")


def enter_risk(process: str, focused_name: str, focused_role: str) -> RiskHit:
    """Pressing Enter (or typing a newline) depends on where the focus is."""
    proc = process.lower()
    name = fold(focused_name)
    if proc in TERMINAL_PROCESSES:
        return RiskHit("high", "execute", "runs the typed command in a terminal")
    if focused_role in ("edit", "combobox", "document") and _SEARCH_WORDS.search(name):
        return RiskHit("low", "search", "runs a search")
    if proc in MESSAGING_PROCESSES:
        return RiskHit("high", "send", "may send a message")
    if _MESSAGE_WORDS.search(name):
        return RiskHit("high", "send", "may send a message or comment")
    if proc in BROWSER_PROCESSES and focused_role in ("edit", "document"):
        return RiskHit("medium", "submit", "may submit a web form")
    return RiskHit("medium", "commit", "may submit or activate the focused control")


def url_risk(url: str) -> RiskHit:
    low = url.lower()
    if low.startswith("mailto:"):
        return RiskHit("medium", "send", "opens a new email")
    parts = urlsplit(url)
    host = (parts.hostname or "").lower()
    if parts.username or parts.password:
        return RiskHit("high", "phishing", "link carries credentials or a deceptive user part")
    if host.startswith("xn--") or ".xn--" in host:
        return RiskHit("high", "phishing", "internationalized (punycode) host name")
    if re.fullmatch(r"[0-9.]+|\[[0-9a-f:]+\]", host or "x"):
        return RiskHit("medium", "network", "link to a raw IP address")
    if re.search(r"\.(exe|msi|bat|cmd|ps1|scr|vbs|js|jar|dmg|pkg|apk)(\?|#|$)", parts.path.lower()):
        return RiskHit("high", "download", "downloads an executable file")
    if parts.scheme == "http":
        return RiskHit("low", "network", "unencrypted link")
    return RiskHit("low", "network", "opens a web page")


def open_app_risk(name: str) -> RiskHit:
    key = name.strip().lower().removesuffix(".exe")
    level = SYSTEM_TOOLS.get(key)
    if level:
        return RiskHit(level, "system", f"opens system tool '{key}'")
    return RiskHit("low", "launch", "opens an application")
