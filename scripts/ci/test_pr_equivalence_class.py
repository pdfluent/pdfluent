#!/usr/bin/env python3
"""Exercise the PR equivalence decision at the guard's CLI boundary."""

import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest


GUARD = Path(__file__).with_name("pr_equivalence_class.py")
LIBRARY_FILE = "src-tauri/src/lib.rs"


class PullRequestEquivalenceTests(unittest.TestCase):
    def check(self, body, paths=None):
        payload = {"body": body, "paths": [LIBRARY_FILE] if paths is None else paths}
        return subprocess.run(
            [sys.executable, str(GUARD)],
            input=json.dumps(payload),
            text=True,
            capture_output=True,
        )

    def test_library_change_requires_a_real_class(self):
        for body in (
            "## What this changes\nLibrary behavior",
            "## Equivalence class\n<!-- Enter A or B -->",
            "## Equivalence class\nC",
            "```md\n## Equivalence class\nA\n```",
            "## Equivalence class\nA\n\n## Equivalence class\nB",
        ):
            with self.subTest(body=body):
                result = self.check(body)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn("Equivalence class", result.stderr)

    def test_library_change_accepts_a_or_b(self):
        for choice in ("A", "B"):
            result = self.check(f"## Equivalence class\n\n{choice}\n\n## Review record\n")
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_docs_and_test_changes_may_omit_the_class(self):
        result = self.check(None, ["docs/guide.md", "src-tauri/tests/api.rs"])
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_github_event_uses_the_diff_and_reports_renamed_library_paths(self):
        with TemporaryDirectory() as directory:
            repo = Path(directory)
            subprocess.run(["git", "init", "-q", str(repo)], check=True)

            def git(*args):
                return subprocess.check_output(
                    ["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                     "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", *args],
                    cwd=repo,
                    text=True,
                ).strip()

            library = repo / LIBRARY_FILE
            library.parent.mkdir(parents=True)
            library.write_text("pub struct Doc;\n")
            git("add", ".")
            git("commit", "-qm", "Base")
            base = git("rev-parse", "HEAD")
            (repo / "docs").mkdir()
            git("mv", LIBRARY_FILE, "docs/example.rs")
            git("commit", "-qm", "Move a library implementation into docs")
            head = git("rev-parse", "HEAD")
            event = repo / "event.json"

            def result(body):
                event.write_text(json.dumps({"pull_request": {
                    "body": body, "base": {"sha": base}, "head": {"sha": head},
                }}))
                return subprocess.run(
                    [sys.executable, str(GUARD), "--github-event", str(event)],
                    cwd=repo,
                    capture_output=True,
                    text=True,
                )

            refused = result("")
            self.assertEqual(refused.returncode, 1, refused.stderr)
            self.assertIn("Equivalence class", refused.stderr)
            allowed = result("## Equivalence class\nA")
            self.assertEqual(allowed.returncode, 0, allowed.stderr)

    def test_embedded_native_crate_requires_a_class_for_production_code(self):
        for path in (
            "src-tauri/crates/macos-secure/src/lib.rs",
            "src-tauri/crates/macos-secure/src/print.rs",
        ):
            with self.subTest(path=path):
                denied = self.check("", [path])
                self.assertEqual(denied.returncode, 1, denied.stderr)
                self.assertIn("Equivalence class", denied.stderr)
                allowed = self.check("## Equivalence class\nA", [path])
                self.assertEqual(allowed.returncode, 0, allowed.stderr)
        tests_only = self.check(None, ["src-tauri/crates/macos-secure/tests/bookmark_round_trip.rs"])
        self.assertEqual(tests_only.returncode, 0, tests_only.stderr)

    def test_editor_shared_library_is_library_code(self):
        result = self.check("", ["src/lib/cache.ts"])
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("Equivalence class", result.stderr)


if __name__ == "__main__":
    unittest.main()
