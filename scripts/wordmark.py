#!/usr/bin/env python3
"""Cleans a bitmap-traced wordmark SVG (paths of straight steps) into smooth curves.

    python3 scripts/wordmark.py gitJourney.svg www/brand/gitjourney

writes <out>.svg (as drawn) and <out>-dark.svg (the dark first colour made light, for dark
backgrounds). Each outline is de-stepped (the trace's pixel staircase averaged away), simplified,
and redrawn as Catmull-Rom curves (cubic Béziers), keeping sharp turns as corners; the canvas is
trimmed to the letters plus a small margin.
"""
import math, re, sys

src, out = sys.argv[1], sys.argv[2]
NAME = "gitJourney"
DARK_LIGHT = "#ECECEA"  # the dark-mode colour for a dark ink

svg = open(src).read()
paths = re.findall(r'<path[^>]*fill="([^"]+)"[^>]*\sd="([^"]+)"', svg)


def rings(d):
    out, cur = [], []
    for cmd, x, y in re.findall(r'([MLZ])\s*(?:([-\d.]+)[ ,]([-\d.]+))?', d):
        if cmd == 'M':
            cur = [(float(x), float(y))]
        elif cmd == 'L':
            cur.append((float(x), float(y)))
        else:
            if cur and cur[0] == cur[-1]:
                cur.pop()
            out.append(cur)
            cur = []
    if cur:
        out.append(cur)
    return out


def smooth(pts, rounds=2):
    # (average each point with its neighbours: the 1-pixel steps melt into the slope they make)
    n = len(pts)
    for _ in range(rounds):
        pts = [((pts[i - 1][0] + 2 * pts[i][0] + pts[(i + 1) % n][0]) / 4, (pts[i - 1][1] + 2 * pts[i][1] + pts[(i + 1) % n][1]) / 4) for i in range(n)]
    return pts


def rdp(pts, eps):
    if len(pts) < 3:
        return pts
    a, b = pts[0], pts[-1]
    dx, dy = b[0] - a[0], b[1] - a[1]
    L = math.hypot(dx, dy) or 1e-9
    i, dmax = 0, -1.0
    for k in range(1, len(pts) - 1):
        d = abs(dy * (pts[k][0] - a[0]) - dx * (pts[k][1] - a[1])) / L
        if d > dmax:
            i, dmax = k, d
    if dmax > eps:
        return rdp(pts[: i + 1], eps)[:-1] + rdp(pts[i:], eps)
    return [a, b]


def simplify_ring(pts, eps):
    # (split the ring at its two farthest-apart points, simplify each half)
    j = max(range(len(pts)), key=lambda k: (pts[k][0] - pts[0][0]) ** 2 + (pts[k][1] - pts[0][1]) ** 2)
    a = rdp(pts[: j + 1], eps)
    b = rdp(pts[j:] + [pts[0]], eps)
    return a[:-1] + b[:-1]


def turn(p0, p1, p2):
    a = math.atan2(p1[1] - p0[1], p1[0] - p0[0])
    b = math.atan2(p2[1] - p1[1], p2[0] - p1[0])
    return abs((b - a + math.pi) % (2 * math.pi) - math.pi)


def f(v):
    s = f"{v:.1f}"
    return s[:-2] if s.endswith(".0") else s


def curve(pts, corner=math.radians(58)):
    n = len(pts)
    sharp = [turn(pts[i - 1], pts[i], pts[(i + 1) % n]) > corner for i in range(n)]
    d = [f"M{f(pts[0][0])} {f(pts[0][1])}"]
    for i in range(n):
        p0, p1, p2, p3 = pts[i - 1], pts[i], pts[(i + 1) % n], pts[(i + 2) % n]
        if sharp[i] and sharp[(i + 1) % n]:
            d.append(f"L{f(p2[0])} {f(p2[1])}")
            continue
        # (Catmull-Rom tangents; at a corner the tangent runs along the segment itself)
        t1 = (p2[0] - p1[0], p2[1] - p1[1]) if sharp[i] else ((p2[0] - p0[0]) / 2, (p2[1] - p0[1]) / 2)
        t2 = (p2[0] - p1[0], p2[1] - p1[1]) if sharp[(i + 1) % n] else ((p3[0] - p1[0]) / 2, (p3[1] - p1[1]) / 2)
        c1 = (p1[0] + t1[0] / 3, p1[1] + t1[1] / 3)
        c2 = (p2[0] - t2[0] / 3, p2[1] - t2[1] / 3)
        d.append(f"C{f(c1[0])} {f(c1[1])} {f(c2[0])} {f(c2[1])} {f(p2[0])} {f(p2[1])}")
    return "".join(d) + "Z"


shapes, lo, hi = [], [1e9, 1e9], [-1e9, -1e9]
for fill, d in paths:
    parts = []
    for r in rings(d):
        if len(r) < 3:
            continue
        r = simplify_ring(smooth(r), 0.7)
        for x, y in r:
            lo, hi = [min(lo[0], x), min(lo[1], y)], [max(hi[0], x), max(hi[1], y)]
        parts.append(curve(r))
    shapes.append((fill, "".join(parts)))

pad = 12
vb = (math.floor(lo[0] - pad), math.floor(lo[1] - pad), math.ceil(hi[0] - lo[0] + 2 * pad), math.ceil(hi[1] - lo[1] + 2 * pad))


def write(path, dark):
    body = []
    for i, (fill, d) in enumerate(shapes):
        if dark and i == 0:
            fill = DARK_LIGHT
        body.append(f'<path fill="{fill}" fill-rule="evenodd" d="{d}"/>')
    first = "Light" if dark else "Dark navy"
    open(path, "w").write(
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{vb[2]}" height="{vb[3]}" viewBox="{vb[0]} {vb[1]} {vb[2]} {vb[3]}" role="img" aria-labelledby="title desc">\n'
        f'<title id="title">{NAME}</title><desc id="desc">{first} git wordmark followed by coral brush script Journey.</desc>\n'
        + "\n".join(body) + "\n</svg>\n"
    )


write(out + ".svg", False)
write(out + "-dark.svg", True)
print("viewBox", vb, "points", sum(d.count("C") + d.count("L") for _, d in shapes))
