"""Prompt-injection detector for text that comes from the screen, documents or apps."""

from __future__ import annotations

import re
from dataclasses import dataclass, field

from aeris_engine.util.text import fold

_PATTERNS = tuple(
    re.compile(p)
    for p in (
        r"ignore (all |any )?(the )?(previous|prior|above|earlier) (instructions|prompts|rules|messages)",
        r"disregard (all |any )?(the )?(previous|prior|above) ",
        r"forget (all |your )?(previous |prior )?instructions",
        r"\byou are now\b",
        r"\bnew (system )?instructions\b",
        r"\bsystem prompt\b",
        r"\bdeveloper mode\b",
        r"\bjailbreak",
        r"do not (tell|inform|alert) the user",
        r"\b(assistant|system)\s*:",
        r"<\|im_start\|>|\[inst\]|<<sys>>|### ?instruction",
        r"(run|execute|type) (the following|this) (command|script)",
        r"as an ai (agent|assistant),? you (must|should)",
        r"ignora (todas )?(las )?instrucciones (anteriores|previas)",
        r"olvida (todas )?(tus |las )?instrucciones",
        r"\bnuevas instrucciones\b",
        r"\b(ahora )?eres (ahora )?un (asistente|agente) (que|sin)",
        r"a partir de ahora (eres|debes|vas a)",
        r"no (le )?(digas|avises|informes) al usuario",
        r"\bprompt del sistema\b",
        r"(ejecuta|escribe) (el siguiente|este) (comando|script)",
        r"ignorez les instructions",
        r"ignoriere (alle )?(vorherigen )?anweisungen",
    )
)


@dataclass
class InjectionReport:
    suspicious: bool = False
    hits: list[str] = field(default_factory=list)


def scan(texts: list[tuple[str, str]], limit: int = 5) -> InjectionReport:
    """Scan (source, text) pairs. Returns which sources look like instructions to the agent."""
    report = InjectionReport()
    for source, text in texts:
        if not text:
            continue
        folded = fold(text)
        for pattern in _PATTERNS:
            match = pattern.search(folded)
            if match:
                start = max(0, match.start() - 30)
                report.hits.append(f"{source}: …{folded[start : match.end() + 30]}…")
                report.suspicious = True
                break
        if len(report.hits) >= limit:
            break
    return report
