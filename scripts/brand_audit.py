#!/usr/bin/env python3
"""Aeris brand audit: fail when a forbidden third-party product name appears in the repository.

Checks the text content of every file and the name of every file and folder, case-insensitively.
A name matches with nothing, a space, a tab, a hyphen or an underscore between its two words
(``-ing`` forms included). The forbidden names are never written literally in this file: they are
stored rot13-encoded and split into words, and decoded at runtime, so the audit passes over its
own source.

Skipped: generated and vendored folders (``.git``, ``target*``, ``node_modules``, ``.venv``,
``*_cache``, ``__pycache__``, ``dist``, ``desktop/src-tauri/binaries``, ``desktop/src-tauri/gen``),
the content of binary files and images (their names are still checked; SVG is XML text and is
scanned), and the content of the root ``THIRD_PARTY_NOTICES.md``, the only place where
third-party attributions may appear.

Usage:
    python scripts/brand_audit.py [--root PATH] [--json]

Exit codes: 0 = clean, 1 = findings, 2 = usage error.
"""

from __future__ import annotations

import argparse
import codecs
import json
import os
import re
import sys
from collections.abc import Iterator, Sequence
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import TextIO

# rot13-encoded words of each forbidden name. Never store them decoded in a repository file.
_ENCODED_NAMES: tuple[tuple[str, str], ...] = (("serr", "snyy"), ("fxl", "qvir"))
_SEPARATOR = r"[ \t_-]?"

EXCLUDED_DIR_NAMES = frozenset({".git", "node_modules", ".venv", "__pycache__", "dist"})
_EXCLUDED_DIR_PATTERNS = (
    re.compile(r"^target(?:[-_.].*)?$", re.IGNORECASE),  # target, target-ui, target_x ...
    re.compile(r"^.+_cache$", re.IGNORECASE),  # .mypy_cache, .pytest_cache, .ruff_cache ...
)
EXCLUDED_REL_DIRS = frozenset({"desktop/src-tauri/binaries", "desktop/src-tauri/gen"})
ALLOWED_FILES = frozenset({"THIRD_PARTY_NOTICES.md"})  # paths relative to the root, exact

BINARY_EXTENSIONS = frozenset(
    {
        # images (SVG is text and is scanned)
        ".png", ".jpg", ".jpeg", ".gif", ".bmp", ".ico", ".icns", ".webp", ".tif", ".tiff",
        ".avif", ".heic", ".psd",
        # archives and packages
        ".zip", ".gz", ".tgz", ".bz2", ".xz", ".zst", ".7z", ".rar", ".tar", ".jar", ".whl",
        ".msi", ".dmg", ".pkg", ".appx", ".msix",
        # compiled code
        ".exe", ".dll", ".so", ".dylib", ".pyd", ".pyc", ".pyo", ".obj", ".o", ".a", ".lib",
        ".pdb", ".rlib", ".rmeta", ".node", ".wasm", ".bin",
        # fonts, media, documents, databases
        ".woff", ".woff2", ".ttf", ".otf", ".eot", ".mp3", ".wav", ".ogg", ".flac", ".m4a",
        ".mp4", ".mov", ".webm", ".avi", ".pdf", ".db", ".sqlite", ".sqlite3",
    }
)  # fmt: skip
_SNIFF_BYTES = 8192
_EXCERPT_WIDTH = 160


@dataclass(frozen=True)
class Finding:
    path: str  # relative to the root, "/" separators
    kind: str  # "content" or "name"
    line: int  # 1-based; 0 for file and folder names
    col: int  # 1-based column of the match (in characters)
    match: str
    excerpt: str

    def render(self) -> str:
        if self.kind == "name":
            return f"{self.path}:0:{self.col}: (name) {self.excerpt}"
        return f"{self.path}:{self.line}:{self.col}: {self.excerpt}"


@dataclass
class Report:
    root: str
    scanned_files: int = 0
    skipped_binary: int = 0
    findings: list[Finding] = field(default_factory=list)
    unreadable: list[str] = field(default_factory=list)

    @property
    def ok(self) -> bool:
        return not self.findings

    def to_json(self) -> dict[str, object]:
        return {
            "root": self.root,
            "ok": self.ok,
            "scanned_files": self.scanned_files,
            "skipped_binary": self.skipped_binary,
            "findings": [asdict(f) for f in self.findings],
            "unreadable": self.unreadable,
        }


def forbidden_names() -> tuple[tuple[str, str], ...]:
    """The forbidden names as word pairs, decoded at runtime."""
    return tuple((codecs.decode(a, "rot13"), codecs.decode(b, "rot13")) for a, b in _ENCODED_NAMES)


def _word(word: str) -> str:
    # Words that end in a silent "e" also match their "-ing" form.
    if word.endswith("e"):
        return re.escape(word[:-1]) + "(?:e|ing)"
    return re.escape(word)


def build_pattern() -> re.Pattern[str]:
    alternatives = (_word(first) + _SEPARATOR + _word(second) for first, second in forbidden_names())
    return re.compile("|".join(alternatives), re.IGNORECASE)


def _is_excluded_dir(name: str, rel: str) -> bool:
    if name in EXCLUDED_DIR_NAMES or rel in EXCLUDED_REL_DIRS:
        return True
    return any(pattern.match(name) for pattern in _EXCLUDED_DIR_PATTERNS)


def _is_link(entry: os.DirEntry[str]) -> bool:
    if entry.is_symlink():
        return True
    is_junction = getattr(entry, "is_junction", None)  # Python 3.12+, Windows junctions
    return bool(is_junction()) if callable(is_junction) else False


def decode_text(data: bytes) -> str | None:
    """Decode file bytes as text, or return None when the file looks binary."""
    if data.startswith(codecs.BOM_UTF8):
        return data[len(codecs.BOM_UTF8) :].decode("utf-8", errors="replace")
    if data.startswith((codecs.BOM_UTF32_LE, codecs.BOM_UTF32_BE)):
        return data.decode("utf-32", errors="replace")
    if data.startswith((codecs.BOM_UTF16_LE, codecs.BOM_UTF16_BE)):
        return data.decode("utf-16", errors="replace")
    if b"\x00" in data[:_SNIFF_BYTES]:
        return None
    return data.decode("utf-8", errors="replace")


def _excerpt(line: str, start: int, end: int) -> str:
    text = line.strip()
    if len(text) <= _EXCERPT_WIDTH:
        return text
    offset = len(line) - len(line.lstrip())
    start, end = start - offset, end - offset
    lo = max(0, min(start - (_EXCERPT_WIDTH - (end - start)) // 2, len(text) - _EXCERPT_WIDTH))
    hi = lo + _EXCERPT_WIDTH
    return ("..." if lo else "") + text[lo:hi] + ("..." if hi < len(text) else "")


def scan_text(rel: str, text: str, pattern: re.Pattern[str]) -> list[Finding]:
    findings: list[Finding] = []
    for number, raw in enumerate(text.split("\n"), start=1):
        line = raw.rstrip("\r")
        for match in pattern.finditer(line):
            findings.append(
                Finding(rel, "content", number, match.start() + 1, match.group(0), _excerpt(line, *match.span()))
            )
    return findings


def _name_finding(rel: str, name: str, pattern: re.Pattern[str]) -> Finding | None:
    match = pattern.search(name)
    if match is None:
        return None
    col = len(rel) - len(name) + match.start() + 1
    return Finding(rel, "name", 0, col, match.group(0), rel)


def _entries(root: Path) -> Iterator[tuple[os.DirEntry[str], str]]:
    """Every entry under ``root`` (relative path with "/"), without following links or excluded folders."""
    pending: list[tuple[Path, str]] = [(root, "")]
    while pending:
        folder, prefix = pending.pop()
        try:
            with os.scandir(folder) as it:
                entries = sorted(it, key=lambda e: e.name)
        except OSError as exc:
            print(f"brand audit: cannot list {prefix or '.'}: {exc.strerror}", file=sys.stderr)
            continue
        for entry in entries:
            rel = f"{prefix}{entry.name}"
            yield entry, rel
            if not _is_link(entry) and entry.is_dir(follow_symlinks=False) and not _is_excluded_dir(entry.name, rel):
                pending.append((Path(entry.path), rel + "/"))


def audit(root: Path) -> Report:
    root = root.resolve()
    pattern = build_pattern()
    report = Report(root=str(root))
    for entry, rel in _entries(root):
        name_hit = _name_finding(rel, entry.name, pattern)
        if name_hit is not None:
            report.findings.append(name_hit)
        if _is_link(entry) or not entry.is_file(follow_symlinks=False) or rel in ALLOWED_FILES:
            continue
        if Path(entry.name).suffix.lower() in BINARY_EXTENSIONS:
            report.skipped_binary += 1
            continue
        try:
            data = Path(entry.path).read_bytes()
        except OSError as exc:
            report.unreadable.append(rel)
            print(f"brand audit: cannot read {rel}: {exc.strerror}", file=sys.stderr)
            continue
        text = decode_text(data)
        if text is None:
            report.skipped_binary += 1
            continue
        report.scanned_files += 1
        report.findings.extend(scan_text(rel, text, pattern))
    report.findings.sort(key=lambda f: (f.path, f.line, f.col))
    return report


def _print_report(report: Report, out: TextIO, err: TextIO) -> None:
    for finding in report.findings:
        print(finding.render(), file=out)
    if report.ok:
        print(f"brand audit: OK ({report.scanned_files} text files scanned)", file=err)
    else:
        files = len({f.path for f in report.findings})
        print(
            f"brand audit: {len(report.findings)} finding(s) in {files} path(s) "
            f"({report.scanned_files} text files scanned)",
            file=err,
        )


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Fail when a forbidden third-party name appears in the repo.")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent, help="repository root")
    parser.add_argument("--json", action="store_true", help="print a JSON report on stdout")
    args = parser.parse_args(argv)
    if not args.root.is_dir():
        parser.error(f"not a directory: {args.root}")
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if callable(reconfigure):  # never crash on a console that cannot encode a file's text
            reconfigure(errors="backslashreplace")
    report = audit(args.root)
    if args.json:
        print(json.dumps(report.to_json(), indent=2))
    else:
        _print_report(report, sys.stdout, sys.stderr)
    return 0 if report.ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
