"""Publish docs/wiki to the GitHub wiki (Platinum-Saber/Chibi-Agent.wiki.git).

    python docs/wiki/tools/publish_wiki.py [--dry-run]

docs/wiki stays the source; the GitHub wiki is a copy. Run this again after editing the docs.
README.md becomes Home.md (the wiki's front page), links between pages lose their `.md`
(wiki pages are linked by name), and media/ goes along unchanged. The tools/ scripts stay out.
"""
from __future__ import annotations

import argparse
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

WIKI = Path(__file__).resolve().parents[1]
REMOTE = "https://github.com/Platinum-Saber/Chibi-Agent.wiki.git"
LINK = re.compile(r"\]\((?!https?://)([\w./-]+?)\.md(#[^)]*)?\)")


def page_name(md: str) -> str:
    stem = Path(md).stem
    return "Home" if stem.lower() == "readme" else stem


def rewrite(text: str) -> str:
    return LINK.sub(lambda m: f"]({page_name(m.group(1))}{m.group(2) or ''})", text)


def git(*args: str, cwd: Path) -> str:
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--dry-run", action="store_true", help="build the wiki copy and show the changes, don't push")
    args = ap.parse_args()
    out = Path(tempfile.mkdtemp(prefix="chibi-wiki-"))
    git("clone", "--quiet", REMOTE, str(out), cwd=WIKI)
    for p in out.iterdir():  # the wiki becomes exactly docs/wiki's pages and media
        if p.name != ".git":
            shutil.rmtree(p) if p.is_dir() else p.unlink()
    for md in sorted(WIKI.glob("*.md")):
        (out / f"{page_name(md.name)}.md").write_text(rewrite(md.read_text(encoding="utf-8")), encoding="utf-8")
    if (WIKI / "media").is_dir():
        shutil.copytree(WIKI / "media", out / "media")
    git("add", "-A", cwd=out)
    status = git("status", "--short", cwd=out)
    if not status.strip():
        print("The wiki is already up to date.")
        return 0
    print(status)
    if args.dry_run:
        print(f"Dry run: the wiki copy is in {out}")
        return 0
    src = git("rev-parse", "--short", "HEAD", cwd=WIKI).strip()
    git("commit", "--quiet", "-m", f"Publish docs/wiki from {src}", cwd=out)
    git("push", "--quiet", "origin", "HEAD", cwd=out)
    print(f"Published to {REMOTE.removesuffix('.git')}")
    shutil.rmtree(out, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
