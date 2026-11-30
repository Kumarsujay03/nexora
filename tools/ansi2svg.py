#!/usr/bin/env python3
"""Turn coloured terminal output into an SVG "screenshot" for the README.

    FORCE_COLOR=1 nexora status | tools/ansi2svg.py "nexora status" > docs/status.svg
"""
import html
import re
import sys

PALETTE = {"87": "#5ef0ff", "30": "#2f8f96", "215": "#ffb547", "203": "#ff4d6a", "195": "#e6fdff"}
FG, BG, EDGE = "#bfeff5", "#030c0f", "#5ef0ff"
CW, LH, PAD, TOP = 8.4, 19, 22, 50


def spans(line):
    out, color, bold = [], None, False
    for part in re.split(r"(\033\[[0-9;]*m)", line):
        m = re.fullmatch(r"\033\[([0-9;]*)m", part)
        if not m:
            if part:
                out.append((part, color, bold))
            continue
        codes = (m.group(1) or "0").split(";")
        i = 0
        while i < len(codes):
            c = codes[i]
            if c == "0":
                color, bold = None, False
            elif c == "1":
                bold = True
            elif c == "38" and i + 2 < len(codes) and codes[i + 1] == "5":
                color = PALETTE.get(codes[i + 2], FG)
                i += 2
            i += 1
    return out


def main():
    title = sys.argv[1] if len(sys.argv) > 1 else ""
    lines = sys.stdin.read().rstrip("\n").split("\n")
    cols = max((len(re.sub(r"\033\[[0-9;]*m", "", l)) for l in lines), default=40)
    w = int(PAD * 2 + max(cols, 60) * CW)
    h = int(TOP + len(lines) * LH + PAD)
    o = [f'<svg xmlns="http://www.w3.org/2000/svg" xml:space="preserve" style="white-space:pre" width="{w}" height="{h}" viewBox="0 0 {w} {h}">',
         f'<rect width="{w}" height="{h}" rx="8" fill="{BG}"/>',
         f'<rect x="0.5" y="0.5" width="{w-1}" height="{h-1}" rx="8" fill="none" stroke="{EDGE}" stroke-opacity="0.25"/>']
    for x, y, dx, dy in ((6, 6, 1, 1), (w - 6, 6, -1, 1), (6, h - 6, 1, -1), (w - 6, h - 6, -1, -1)):
        o.append(f'<path d="M{x} {y + 14 * dy} V{y} H{x + 14 * dx}" fill="none" stroke="{EDGE}" stroke-width="2"/>')
    for i, c in enumerate(("#ff4d6a", "#ffb547", "#5ef0ff")):
        o.append(f'<circle cx="{PAD + i * 16}" cy="22" r="5" fill="{c}" fill-opacity="0.8"/>')
    if title:
        o.append(f'<text x="{w / 2}" y="26" fill="{FG}" fill-opacity="0.6" font-family="DejaVu Sans Mono, Menlo, Consolas, monospace" '
                 f'font-size="12" text-anchor="middle">$ {html.escape(title)}</text>')
    o.append(f'<g font-family="DejaVu Sans Mono, Menlo, Consolas, monospace" font-size="13.5" xml:space="preserve" style="white-space:pre">')
    for n, line in enumerate(lines):
        y = TOP + n * LH
        col = 0
        for text, color, bold in spans(line):
            weight = ' font-weight="bold"' if bold else ""
            # every word at its exact column: renderers differ in how they treat runs of spaces
            for m in re.finditer(r"\S+", text):
                word = m.group(0)
                o.append(f'<text x="{PAD + (col + m.start()) * CW:.1f}" y="{y}" fill="{color or FG}"{weight} '
                         f'textLength="{len(word) * CW:.1f}" lengthAdjust="spacingAndGlyphs">{html.escape(word)}</text>')
            col += len(text)
    o.append("</g></svg>")
    print("\n".join(o))


if __name__ == "__main__":
    main()
