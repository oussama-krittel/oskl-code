#!/usr/bin/env python3
"""Builds the docs site: docs/src/*.md become docs/*.html, with the sidebar, the search index
and the shortcuts page. Only Python's standard library, nothing to install.

    python3 docs/build.py

Each source starts with `title:` and `order:` lines, then a blank line, then the page in a small
Markdown (\\\\ for a backslash, \\` for a backtick): # and ## headings, paragraphs, - lists (two spaces nest one level), | tables |,
``` code blocks, `code`, **bold**, [links](page.html), ![pictures](img/x.png) and
<video> lines passed through as they are. GitHub Pages serves the HTML as it is.
"""

import html
import json
import re
import sys
from pathlib import Path

DOCS = Path(__file__).resolve().parent
SRC = DOCS / "src"
VERSION = re.search(r'^version = "([^"]+)"', (DOCS.parent / "Cargo.toml").read_text(), re.M).group(1)
BACKSLASH, BACKTICK = "\x01", "\x02"
REPO = "https://github.com/oussama-krittel/oskl-code"


def slug(text):
    return re.sub(r"[^a-z0-9]+", "-", re.sub(r"<[^>]+>", "", text).lower()).strip("-")


def restore(text):
    return text.replace(BACKSLASH, "\\").replace(BACKTICK, "`")


def inline(text):
    parts = re.split(r"(`[^`]+`)", text)
    out = []
    for p in parts:
        if p.startswith("`") and p.endswith("`") and len(p) > 1:
            out.append("<code>" + html.escape(p[1:-1]) + "</code>")
            continue
        p = html.escape(p, quote=False)
        p = re.sub(r"!\[([^\]]*)\]\(([^)]+)\)", r'<img src="\2" alt="\1" loading="lazy">', p)
        p = re.sub(r"\[([^\]]+)\]\(([^)]+)\)", r'<a href="\2">\1</a>', p)
        p = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", p)
        p = re.sub(r"(?<![\w*])\*([^*\n]+)\*(?![\w*])", r"<em>\1</em>", p)
        out.append(p)
    return "".join(out)


def render(md):
    """The page's HTML, its sections (heading, anchor, text) for the search, and its h2s."""
    # `\\` is a backslash and `\`` a backtick: set aside while the page is read (see `main`).
    lines = md.replace("\\\\", BACKSLASH).replace("\\`", BACKTICK).split("\n")
    out, sections, toc = [], [], []
    current = {"heading": "", "anchor": "", "text": []}
    i = 0

    def close_section():
        if current["heading"] or current["text"]:
            sections.append({"heading": current["heading"], "anchor": current["anchor"], "text": " ".join(current["text"])})

    def plain(s):
        return re.sub(r"[`*]|!?\[([^\]]*)\]\([^)]*\)", lambda m: m.group(1) or "", s)

    while i < len(lines):
        line = lines[i]
        if not line.strip():
            i += 1
            continue
        if line.startswith("```"):
            block = []
            i += 1
            while i < len(lines) and not lines[i].startswith("```"):
                block.append(lines[i])
                i += 1
            i += 1
            out.append("<pre><code>" + html.escape("\n".join(block)) + "</code></pre>")
            current["text"].append(" ".join(block))
            continue
        m = re.match(r"^(#{1,3}) (.+)$", line)
        if m:
            level, text = len(m.group(1)), m.group(2).strip()
            if level == 1:
                out.append(f"<h1>{inline(text)}</h1>")
            else:
                close_section()
                anchor = slug(text)
                current.update(heading=plain(text), anchor=anchor, text=[])
                if level == 2:
                    toc.append((anchor, plain(text)))
                out.append(f'<h{level} id="{anchor}"><a class="anchor" href="#{anchor}">#</a>{inline(text)}</h{level}>')
            i += 1
            continue
        if line.startswith("<"):
            out.append(line)
            i += 1
            continue
        if line.startswith("|"):
            rows = []
            while i < len(lines) and lines[i].startswith("|"):
                cells = [c.strip() for c in lines[i].strip().strip("|").split("|")]
                if not all(re.fullmatch(r":?-+:?", c) for c in cells):
                    rows.append(cells)
                i += 1
            head, body = rows[0], rows[1:]
            out.append("<table><thead><tr>" + "".join(f"<th>{inline(c)}</th>" for c in head) + "</tr></thead><tbody>")
            for r in body:
                out.append("<tr>" + "".join(f"<td>{inline(c)}</td>" for c in r) + "</tr>")
                current["text"].append(" ".join(plain(c) for c in r))
            out.append("</tbody></table>")
            continue
        if re.match(r"^\s*(- |\d+\. )", line):
            ordered = bool(re.match(r"^\d+\. ", line))
            tag = "ol" if ordered else "ul"
            out.append(f"<{tag}>")
            depth = 0
            while i < len(lines) and re.match(r"^\s*(- |\d+\. )", lines[i]):
                indent = len(lines[i]) - len(lines[i].lstrip())
                level = 1 if indent >= 2 else 0
                item = re.sub(r"^\s*(- |\d+\. )", "", lines[i])
                # A line that goes on below it, indented further, belongs to it.
                while i + 1 < len(lines) and lines[i + 1].startswith("    ") and not re.match(r"^\s*(- |\d+\. )", lines[i + 1]):
                    i += 1
                    item += " " + lines[i].strip()
                if level > depth:
                    out.append("<ul>")
                elif level < depth:
                    out.append("</ul>")
                depth = level
                out.append(f"<li>{inline(item)}</li>")
                current["text"].append(plain(item))
                i += 1
            if depth:
                out.append("</ul>")
            out.append(f"</{tag}>")
            continue
        para = [line.strip()]
        i += 1
        while i < len(lines) and lines[i].strip() and not re.match(r"^(#|```|\||<|\s*- |\d+\. )", lines[i]):
            para.append(lines[i].strip())
            i += 1
        text = " ".join(para)
        out.append(f"<p>{inline(text)}</p>")
        current["text"].append(plain(text))
    close_section()
    return "\n".join(out), sections, toc


def read(path):
    head, _, body = path.read_text().partition("\n\n")
    meta = dict(l.split(":", 1) for l in head.splitlines() if ":" in l)
    return {k.strip(): v.strip() for k, v in meta.items()}, body


def shortcuts_page():
    """The shortcuts, from the app's own list (`cargo test write_shortcuts_for_the_docs`)."""
    data = DOCS / "src" / "shortcuts.json"
    if not data.exists():
        return None
    groups = json.loads(data.read_text())
    # The ones everyone needs first.
    first = ["General", "Editor", "Panes & splits"]
    groups.sort(key=lambda g: first.index(g["section"]) if g["section"] in first else len(first))
    md = ["# Shortcuts", "", "Every shortcut, as the app has them out of the box. Change any of them in **Settings › Shortcuts** (⌘K ⌘S), where this list is searchable too.", ""]
    for g in groups:
        md += ["", f"## {g['section']}", "", "| Keys | What it does |", "|---|---|"]
        for keys, desc in g["rows"]:
            md.append(f"| {keys.replace('|', '/')} | {desc.replace('|', '/')} |")
    return "\n".join(md)


def page(meta, body, nav, toc, name):
    title = meta.get("title", "OSKL Code")
    summary = meta.get("summary", "How to use OSKL Code, a fast, light code editor for macOS.")
    source = name.replace(".html", ".md")
    edit = f'<a href="{REPO}/blob/main/docs/src/{source}">Edit this page</a> · ' if (SRC / source).exists() else ""
    on_page = "".join(f'<li><a href="#{a}">{html.escape(t)}</a></li>' for a, t in toc)
    here = ' class="here"'
    links = "".join(f'<li><a href="{n}"{here if n == name else ""}>{html.escape(t)}</a></li>' for n, t in nav)
    toc_html = '<p>On this page</p><ul>' + on_page + '</ul>' if on_page else ''
    return f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{html.escape(title)} · OSKL Code docs</title>
<meta name="description" content="{html.escape(summary)}">
<link rel="icon" href="img/icon.png">
<link rel="stylesheet" href="style.css">
</head>
<body>
<header class="top">
  <a class="brand" href="index.html"><img src="img/icon.png" alt="">OSKL Code <span>docs</span></a>
  <span class="version" title="These docs are for this version">{VERSION}</span>
  <input id="search" type="search" placeholder="Search the docs" autocomplete="off" aria-label="Search the docs">
  <div id="results" hidden></div>
  <nav class="links"><a href="{REPO}/releases/latest/download/OSKL-Code-macOS.dmg">Download</a><a href="{REPO}">GitHub</a></nav>
</header>
<div class="frame">
<aside class="side"><ul>{links}</ul></aside>
<main>
{body}
<footer>Docs for OSKL Code {VERSION} · {edit}<a href="{REPO}/releases">All releases</a></footer>
</main>
<aside class="toc">{toc_html}</aside>
</div>
<script src="search.js"></script>
</body>
</html>
"""


def main():
    pages = []
    for src in SRC.glob("*.md"):
        meta, body = read(src)
        pages.append((float(meta.get("order", 99)), src.stem + ".html", meta, body))
    shortcuts = shortcuts_page()
    if shortcuts:
        pages.append((90, "shortcuts.html", {"title": "Shortcuts", "summary": "Every keyboard shortcut of OSKL Code."}, shortcuts))
    pages.sort()
    nav = [(name, meta.get("nav", meta.get("title"))) for _, name, meta, _ in pages]
    index = []
    for _, name, meta, body in pages:
        html_body, sections, toc = render(body)
        (DOCS / name).write_text(restore(page(meta, html_body, nav, toc, name)))
        for s in sections:
            index.append({"page": name, "title": meta.get("title"), **{k: restore(v) for k, v in s.items()}})
    (DOCS / "search-index.json").write_text(json.dumps(index, ensure_ascii=False))
    print(f"{len(pages)} pages, {len(index)} sections, version {VERSION}")


if __name__ == "__main__":
    sys.exit(main())
