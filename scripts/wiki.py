#!/usr/bin/env python3
"""Makes the GitHub wiki from docs/.

    python3 scripts/wiki.py <folder of the wiki> <owner/repository>

Replaces every page in the wiki's folder with the ones in docs/. Links between
pages (`Keys.md#sharing`) become links to the wiki, and links to other files in
the repository (`../SECURITY.md`) links to the main branch. Fails, before
changing anything, if a link leads nowhere.

.github/workflows/wiki.yml runs this after every change to docs/. To only check
the links, leave out the arguments.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
# text, or an image; the target; no title, which docs/ doesn't use
LINK = re.compile(r"(!?)\[((?:[^\[\]]|\[[^\]]*\])*)\]\(([^()\s]+)\)")


def lines(text):
    """Every line, and whether it's in a code block."""
    code = False
    for line in text.split("\n"):
        fence = line.lstrip("> ").startswith("```")
        yield line, code or fence
        code ^= fence


def anchors(page):
    """The anchors GitHub gives the headings of a page."""
    found = set()
    for line, code in lines(page.read_text("utf-8")):
        if not code and (heading := re.match(r"#{1,6} (.+)", line)):
            name = re.sub(r"[^\w\- ]", "", heading[1].strip().lower()).replace(" ", "-")
            number = 0
            while (anchor := f"{name}-{number}" if number else name) in found:
                number += 1
            found.add(anchor)
    return found


def convert(page, repository, problems):
    site = f"https://github.com/{repository}"

    def link(match):
        image, text, target = match.groups()
        if re.match(r"[a-z]+:", target):
            return match[0]
        path, _, anchor = target.partition("#")
        file = (page.parent / path).resolve() if path else page
        if not file.is_relative_to(ROOT) or not file.exists():
            problems.append(f"{page.name}: {target} doesn't exist")
            return match[0]
        if anchor and file.suffix == ".md" and anchor not in anchors(file):
            problems.append(f"{page.name}: {target} has no such heading")
        end = f"#{anchor}" if anchor else ""
        if file.parent == DOCS and file.suffix == ".md":
            return f"[{text}]({site}/wiki/{file.stem}{end})"
        inside = file.relative_to(ROOT).as_posix()
        if image:
            return f"![{text}](https://raw.githubusercontent.com/{repository}/main/{inside})"
        return f"[{text}]({site}/{'tree' if file.is_dir() else 'blob'}/main/{inside}{end})"

    # not inside `code`
    def outside_code(line):
        return "".join(part if i % 2 else LINK.sub(link, part) for i, part in enumerate(re.split(r"(`[^`]*`)", line)))

    text = page.read_text("utf-8")
    # a link's text may hold `code`, so those lines are taken whole
    return "\n".join(
        line if code else LINK.sub(link, line) if re.search(r"\[[^\]]*`[^\]]*\]\(", line) else outside_code(line)
        for line, code in lines(text)
    )


def main():
    if len(sys.argv) not in (1, 3):
        sys.exit("usage: wiki.py [<folder of the wiki> <owner/repository>]")
    repository = sys.argv[2] if len(sys.argv) == 3 else "owner/repository"
    problems = []
    pages = {page.name: convert(page, repository, problems) for page in sorted(DOCS.glob("*.md"))}
    if "Home.md" not in pages:
        problems.append("docs/Home.md is missing")
    if problems:
        sys.exit("\n".join(problems))
    if len(sys.argv) == 3:
        wiki = Path(sys.argv[1])
        for old in wiki.glob("*.md"):
            old.unlink()
        for name, text in pages.items():
            (wiki / name).write_text(text, "utf-8", newline="\n")
    print(f"{len(pages)} pages")


if __name__ == "__main__":
    main()
