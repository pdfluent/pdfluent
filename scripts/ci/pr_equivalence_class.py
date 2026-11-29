#!/usr/bin/env python3
"""Require a class A or B in the description of a library-code pull request.

Read JSON with a body and a list of changed repository-relative paths on stdin.
The caller should include both paths of a rename.
"""

import argparse
import json
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys


SECTION = re.compile(
    r"^ {0,3}##[ \t]+Equivalence[ \t]+class(?:[ \t]+#+)?[ \t]*\n"
    r"(.*?)(?=^ {0,3}#{1,2}[ \t]+|\Z)",
    re.IGNORECASE | re.MULTILINE | re.DOTALL,
)
FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})(.*)$")


def library_path(path):
    """The native library and the editor's shared frontend modules."""
    parts = PurePosixPath(path).parts
    if len(parts) < 3 or "tests" in parts or "__tests__" in parts:
        return False
    if parts[:2] == ("src-tauri", "src"):
        return parts[2] not in {"bin", "main.rs"}
    if len(parts) >= 5 and parts[:2] == ("src-tauri", "crates") and parts[3] == "src":
        return parts[4] not in {"bin", "main.rs"}
    return parts[0] == "src" and parts[1] in {"core", "lib", "platform"}


def class_section(body):
    visible = []
    fence = ""
    for line in re.sub(r"<!--.*?(?:-->|\Z)", "", body, flags=re.DOTALL).splitlines():
        marker = FENCE.match(line)
        if fence:
            if marker and marker[1].startswith(fence) and not marker[2].strip():
                fence = ""
            continue
        if marker:
            fence = marker[1]
            continue
        visible.append(line)
    sections = SECTION.findall("\n".join(visible))
    return sections[0].strip() if len(sections) == 1 else ""


def github_payload(event_file):
    pull_request = json.loads(event_file.read_text(encoding="utf-8"))["pull_request"]
    base = pull_request["base"]["sha"]
    head = pull_request["head"]["sha"]
    if any(not isinstance(sha, str) or not re.fullmatch(r"[0-9a-f]{40}", sha)
           for sha in (base, head)):
        raise ValueError("pull request base and head must be full commit SHAs")

    # Disable rename detection so a move out of a library path still counts.
    output = subprocess.check_output([
        "git", "diff", "--name-only", "-z", "--no-renames", f"{base}...{head}", "--",
    ])
    paths = output.decode("utf-8", errors="surrogateescape").rstrip("\0").split("\0") if output else []
    return {"body": pull_request["body"], "paths": paths}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--github-event", type=Path, help="read GitHub event JSON and compare its base and head")
    args = parser.parse_args()
    try:
        payload = github_payload(args.github_event) if args.github_event else json.load(sys.stdin)
        paths = payload["paths"]
        body = payload["body"]
        if not isinstance(paths, list) or not all(isinstance(path, str) and path for path in paths):
            raise ValueError("paths must be a list of non-empty strings")
        if body is not None and not isinstance(body, str):
            raise ValueError("body must be a string or null")
    except (KeyError, OSError, TypeError, ValueError, subprocess.CalledProcessError) as exc:
        print(f"Cannot read pull request metadata: {exc}", file=sys.stderr)
        return 2

    if any(map(library_path, paths)) and class_section(body or "") not in {"A", "B"}:
        print("Library change: fill in ## Equivalence class with A or B.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
