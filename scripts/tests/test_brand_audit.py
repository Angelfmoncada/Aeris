"""Tests for scripts/brand_audit.py. Run with: python -m unittest discover -s scripts/tests -v

The forbidden names are built at runtime from the audited module, never written in this file.
"""

from __future__ import annotations

import codecs
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))

import brand_audit  # noqa: E402

(FIRST_A, FIRST_B), (SECOND_A, SECOND_B) = brand_audit.forbidden_names()
NAME_1 = FIRST_A + FIRST_B
NAME_2 = SECOND_A + SECOND_B


class TreeTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="aeris-brand-")
        self.root = Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def write(self, rel: str, content: str | bytes) -> Path:
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, bytes):
            path.write_bytes(content)
        else:
            path.write_text(content, encoding="utf-8", newline="\n")
        return path

    def findings(self) -> list[brand_audit.Finding]:
        return brand_audit.audit(self.root).findings


class ContentTests(TreeTest):
    def test_clean_tree_has_no_findings(self) -> None:
        self.write("README.md", "# Aeris\n\nAgente de escritorio.\n")
        self.write("engine/src/app.py", "print('aeris')\n")
        report = brand_audit.audit(self.root)
        self.assertTrue(report.ok)
        self.assertEqual(report.scanned_files, 2)

    def test_reports_line_column_and_excerpt(self) -> None:
        self.write("docs/notes.md", f"line one\n  see the {NAME_1.title()} project\n")
        (finding,) = self.findings()
        self.assertEqual((finding.path, finding.kind, finding.line, finding.col), ("docs/notes.md", "content", 2, 11))
        self.assertEqual(finding.match, NAME_1.title())
        self.assertEqual(finding.excerpt, f"see the {NAME_1.title()} project")
        self.assertEqual(finding.render(), f"docs/notes.md:2:11: see the {NAME_1.title()} project")

    def test_variants_are_case_insensitive_and_allow_separators(self) -> None:
        variants = [
            NAME_1.upper(),
            f"{FIRST_A} {FIRST_B}",
            f"{FIRST_A.upper()}_{FIRST_B}",
            f"{FIRST_A.title()}-{FIRST_B.title()}",
            f"{FIRST_A}\t{FIRST_B}",
            NAME_2.title(),
            f"{SECOND_A} {SECOND_B}",
            f"{SECOND_A}_{SECOND_B[:-1]}ing",
        ]
        lines = [f"x {v} y" for v in variants] + [f"class My{SECOND_A.title()}{SECOND_B.title()}Engine:"]
        self.write("src/variants.txt", "\n".join(lines) + "\n")
        found = [f.match for f in self.findings()]
        self.assertEqual(found, [*variants, SECOND_A.title() + SECOND_B.title()])

    def test_unrelated_words_do_not_match(self) -> None:
        text = f"{FIRST_A}dom {FIRST_B}back\n{SECOND_A}-high {SECOND_B}\n{FIRST_A}--{FIRST_B}\n"
        self.write("src/clean.txt", text)
        self.assertEqual(self.findings(), [])

    def test_several_matches_on_one_line(self) -> None:
        self.write("a.txt", f"{NAME_1} and {NAME_2}\n")
        self.assertEqual([(f.line, f.col) for f in self.findings()], [(1, 1), (1, len(NAME_1) + 6)])

    def test_crlf_and_long_lines(self) -> None:
        long_line = "x" * 300 + f" {NAME_2} " + "y" * 300
        self.write("win.txt", f"first\r\n{long_line}\r\n")
        (finding,) = self.findings()
        self.assertEqual((finding.line, finding.col), (2, 302))
        self.assertIn(NAME_2, finding.excerpt)
        self.assertLessEqual(len(finding.excerpt), 166)
        self.assertTrue(finding.excerpt.startswith("...") and finding.excerpt.endswith("..."))

    def test_utf16_text_is_decoded(self) -> None:
        self.write("ps-output.txt", codecs.BOM_UTF16_LE + f"hola {NAME_1}\r\n".encode("utf-16-le"))
        self.assertEqual([f.match for f in self.findings()], [NAME_1])

    def test_svg_is_scanned_as_text(self) -> None:
        self.write("brand/logo.svg", f'<svg xmlns="http://www.w3.org/2000/svg"><title>{NAME_2}</title></svg>\n')
        self.assertEqual([f.path for f in self.findings()], ["brand/logo.svg"])

    def test_binary_content_is_skipped(self) -> None:
        self.write("icon.png", b"\x89PNG\r\n" + NAME_1.encode())
        self.write("blob.data", b"\x00\x01" + NAME_2.encode())
        report = brand_audit.audit(self.root)
        self.assertTrue(report.ok)
        self.assertEqual(report.skipped_binary, 2)


class NameTests(TreeTest):
    def test_file_and_folder_names_are_checked(self) -> None:
        self.write(f"docs/{FIRST_A}-{FIRST_B}-notes/readme.md", "ok\n")
        self.write(f"assets/{NAME_2.upper()}.png", b"\x89PNG")
        found = sorted((f.kind, f.path, f.col) for f in self.findings())
        self.assertEqual(
            found,
            [
                ("name", f"assets/{NAME_2.upper()}.png", 8),
                ("name", f"docs/{FIRST_A}-{FIRST_B}-notes", 6),
            ],
        )

    def test_folder_name_is_reported_once(self) -> None:
        for i in range(3):
            self.write(f"{NAME_1}/file{i}.txt", "ok\n")
        self.assertEqual([f.path for f in self.findings()], [NAME_1])


class ExclusionTests(TreeTest):
    def test_generated_and_vendored_folders_are_skipped(self) -> None:
        for folder in (
            ".git",
            "node_modules/pkg",
            "desktop/node_modules",
            ".venv/lib",
            "target",
            "target-ui/release",
            "engine/.mypy_cache",
            "engine/.pytest_cache",
            "src/__pycache__",
            "desktop/dist",
            "desktop/src-tauri/binaries",
            "desktop/src-tauri/gen/schemas",
        ):
            self.write(f"{folder}/{NAME_1}.txt", f"{NAME_2}\n")
        self.assertEqual(self.findings(), [])

    def test_similar_source_folders_are_still_scanned(self) -> None:
        self.write("src/targets/a.rs", f"// {NAME_1}\n")
        self.write("src/distance/b.rs", f"// {NAME_2}\n")
        self.assertEqual([f.path for f in self.findings()], ["src/distance/b.rs", "src/targets/a.rs"])

    def test_only_the_root_notices_file_is_exempt(self) -> None:
        self.write("THIRD_PARTY_NOTICES.md", f"Ideas inspired by {NAME_1}.\n")
        self.write("docs/THIRD_PARTY_NOTICES.md", f"{NAME_2}\n")
        self.assertEqual([f.path for f in self.findings()], ["docs/THIRD_PARTY_NOTICES.md"])

    def test_links_are_not_followed(self) -> None:
        with tempfile.TemporaryDirectory(prefix="aeris-brand-outside-") as outside:
            (Path(outside) / "leak.txt").write_text(f"{NAME_1}\n", encoding="utf-8")
            link = self.root / "linked"
            try:
                if sys.platform == "win32":
                    import _winapi

                    _winapi.CreateJunction(outside, str(link))
                else:
                    os.symlink(outside, link, target_is_directory=True)
            except OSError as exc:  # pragma: no cover - depends on OS privileges
                self.skipTest(f"cannot create a link here: {exc}")
            try:
                self.assertEqual(self.findings(), [])
            finally:
                if sys.platform == "win32":
                    os.rmdir(link)
                else:
                    link.unlink()


class CliTests(TreeTest):
    def run_main(self, *args: str) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = brand_audit.main(["--root", str(self.root), *args])
        return code, out.getvalue(), err.getvalue()

    def test_exit_code_zero_when_clean(self) -> None:
        self.write("a.txt", "Aeris\n")
        code, out, err = self.run_main()
        self.assertEqual((code, out), (0, ""))
        self.assertIn("OK", err)

    def test_exit_code_one_and_file_line_col_output(self) -> None:
        self.write("pkg/mod.py", f"x = 1\nname = '{NAME_2}'\n")
        code, out, err = self.run_main()
        self.assertEqual(code, 1)
        self.assertEqual(out.splitlines(), [f"pkg/mod.py:2:9: name = '{NAME_2}'"])
        self.assertIn("1 finding(s)", err)

    def test_json_report(self) -> None:
        self.write("pkg/mod.py", f"# {NAME_1}\n")
        code, out, _ = self.run_main("--json")
        data = json.loads(out)
        self.assertEqual(code, 1)
        self.assertFalse(data["ok"])
        self.assertEqual(data["scanned_files"], 1)
        self.assertEqual(
            data["findings"],
            [
                {
                    "path": "pkg/mod.py",
                    "kind": "content",
                    "line": 1,
                    "col": 3,
                    "match": NAME_1,
                    "excerpt": f"# {NAME_1}",
                }
            ],
        )


class SelfTests(unittest.TestCase):
    def test_scripts_folder_passes_its_own_audit(self) -> None:
        report = brand_audit.audit(SCRIPTS)
        self.assertEqual(report.findings, [])
        self.assertGreaterEqual(report.scanned_files, 2)

    def test_names_are_not_stored_in_clear(self) -> None:
        source = (SCRIPTS / "brand_audit.py").read_text(encoding="utf-8").lower()
        for first, second in brand_audit.forbidden_names():
            self.assertNotIn(first + second, source)


if __name__ == "__main__":
    unittest.main()
