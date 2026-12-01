#!/usr/bin/env python3
"""Single version authority: root Cargo.toml [package].version.
Fails if libs/portable, flutter/pubspec.yaml, flutter-build.yml VERSION or the release tag disagree.
Usage: check_version.py [--root DIR] [--tag vX.Y.Z[-beta.N]]"""
import argparse, re, sys
from pathlib import Path

def first(pattern, text, what):
    m = re.search(pattern, text, re.M)
    if not m:
        sys.exit(f"cannot find {what}")
    return m.group(1)

def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=".")
    ap.add_argument("--tag", default="")
    a = ap.parse_args(argv)
    r = Path(a.root)
    read = lambda p: (r / p).read_text(encoding="utf-8")
    auth = first(r'^version\s*=\s*"([^"]+)"', read("Cargo.toml"), "Cargo.toml version")
    found = {
        "libs/portable/Cargo.toml": first(r'^version\s*=\s*"([^"]+)"', read("libs/portable/Cargo.toml"), "portable version"),
        "flutter/pubspec.yaml": first(r"^version:\s*([^\s+]+)", read("flutter/pubspec.yaml"), "pubspec version"),
        ".github/workflows/flutter-build.yml": first(r'^\s*VERSION:\s*"([^"]+)"', read(".github/workflows/flutter-build.yml"), "workflow VERSION"),
    }
    bad = [f"{k}: {v} != {auth}" for k, v in found.items() if v != auth]
    if a.tag:
        tag = a.tag.removeprefix("refs/tags/")
        if tag != f"v{auth}":
            bad.append(f"tag {tag} != v{auth}")
    if bad:
        sys.exit("version mismatch (authority Cargo.toml=%s):\n  %s" % (auth, "\n  ".join(bad)))
    print(f"version ok: {auth}")

if __name__ == "__main__":
    main()
