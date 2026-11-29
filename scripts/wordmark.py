#!/usr/bin/env python3
"""Cleans a bitmap-traced wordmark SVG (paths of straight steps) into smooth curves.

    python3 scripts/wordmark.py brand-source/gitJourney-traced.svg www/brand/gitjourney [--font F]

With --font (a .woff or .ttf with TrueType outlines: gitJourney uses Baloo 2 ExtraBold, SIL Open
Font License, e.g. @fontsource/baloo-2's baloo-2-latin-800-normal.woff), the first shape ("git")
is set in that font instead of cleaned from the trace: fitted to the box the traced one fills
(same height and left edge; the letter spacing evened out to the same width).

writes <out>.svg (as drawn) and <out>-dark.svg (the dark first colour made light, for dark
backgrounds). Each outline is de-stepped (the trace's pixel staircase averaged away), simplified,
and redrawn as Catmull-Rom curves (cubic Béziers), keeping sharp turns as corners; the canvas is
trimmed to the letters plus a small margin.
"""
import math, re, sys

args = sys.argv[1:]
font_path = None
if "--font" in args:
    i = args.index("--font")
    font_path = args[i + 1]
    del args[i : i + 2]
src, out = args[0], args[1]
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


# ------------------------------------------------------------ a TrueType font's outlines


def font_tables(path):
    import struct, zlib

    data = open(path, "rb").read()
    tables = {}
    if data[:4] == b"wOFF":
        n = struct.unpack(">H", data[12:14])[0]
        for k in range(n):
            tag, off, clen, olen, _ = struct.unpack(">4sIIII", data[44 + 20 * k : 64 + 20 * k])
            raw = data[off : off + clen]
            tables[tag.decode()] = zlib.decompress(raw) if clen < olen else raw
    else:
        n = struct.unpack(">H", data[4:6])[0]
        for k in range(n):
            tag, _, off, ln = struct.unpack(">4sIII", data[12 + 16 * k : 28 + 16 * k])
            tables[tag.decode()] = data[off : off + ln]
    return tables


def font_glyphs(path, text):
    """Each character's contours (lists of (x, y, on_curve), font units, y up) and advance."""
    import struct

    t = font_tables(path)
    head, maxp, hhea, hmtx, loca, glyf, cmap = (t[k] for k in ("head", "maxp", "hhea", "hmtx", "loca", "glyf", "cmap"))
    long_loca = struct.unpack(">h", head[50:52])[0] == 1
    nglyphs = struct.unpack(">H", maxp[4:6])[0]
    nmetrics = struct.unpack(">H", hhea[34:36])[0]
    offs = struct.unpack(f">{nglyphs + 1}{'I' if long_loca else 'H'}", loca[: (nglyphs + 1) * (4 if long_loca else 2)])
    offs = offs if long_loca else [o * 2 for o in offs]

    def char_to_glyph(ch):
        nsub = struct.unpack(">H", cmap[2:4])[0]
        for k in range(nsub):
            pid, eid, off = struct.unpack(">HHI", cmap[4 + 8 * k : 12 + 8 * k])
            fmt = struct.unpack(">H", cmap[off : off + 2])[0]
            if fmt == 4:
                segx2 = struct.unpack(">H", cmap[off + 6 : off + 8])[0]
                seg = segx2 // 2
                ends = struct.unpack(f">{seg}H", cmap[off + 14 : off + 14 + segx2])
                starts = struct.unpack(f">{seg}H", cmap[off + 16 + segx2 : off + 16 + 2 * segx2])
                deltas = struct.unpack(f">{seg}h", cmap[off + 16 + 2 * segx2 : off + 16 + 3 * segx2])
                ro_at = off + 16 + 3 * segx2
                ros = struct.unpack(f">{seg}H", cmap[ro_at : ro_at + segx2])
                c = ord(ch)
                for j in range(seg):
                    if starts[j] <= c <= ends[j]:
                        if ros[j] == 0:
                            return (c + deltas[j]) & 0xFFFF
                        g = struct.unpack(">H", cmap[ro_at + 2 * j + ros[j] + 2 * (c - starts[j]) : ro_at + 2 * j + ros[j] + 2 * (c - starts[j]) + 2])[0]
                        return (g + deltas[j]) & 0xFFFF if g else 0
            elif fmt == 12:
                ngroups = struct.unpack(">I", cmap[off + 12 : off + 16])[0]
                for j in range(ngroups):
                    a, b, g = struct.unpack(">III", cmap[off + 16 + 12 * j : off + 28 + 12 * j])
                    if a <= ord(ch) <= b:
                        return g + ord(ch) - a
        raise SystemExit(f"no glyph for {ch!r}")

    def contours(g, dx=0, dy=0):
        b = glyf[offs[g] : offs[g + 1]]
        if not b:
            return []
        nc = struct.unpack(">h", b[:2])[0]
        if nc < 0:  # composite: its parts, each offset
            out, p = [], 10
            while True:
                flags, part = struct.unpack(">HH", b[p : p + 4])
                p += 4
                if flags & 1:
                    a1, a2 = struct.unpack(">hh", b[p : p + 4])
                    p += 4
                else:
                    a1, a2 = struct.unpack(">bb", b[p : p + 2])
                    p += 2
                if flags & 8:
                    p += 2
                elif flags & 0x40:
                    p += 4
                elif flags & 0x80:
                    p += 8
                out += contours(part, dx + (a1 if flags & 2 else 0), dy + (a2 if flags & 2 else 0))
                if not flags & 0x20:
                    return out
        ends = struct.unpack(f">{nc}H", b[10 : 10 + 2 * nc])
        p = 10 + 2 * nc
        ilen = struct.unpack(">H", b[p : p + 2])[0]
        p += 2 + ilen
        npts = ends[-1] + 1
        flags = []
        while len(flags) < npts:
            f = b[p]
            p += 1
            flags.append(f)
            if f & 8:
                r = b[p]
                p += 1
                flags += [f] * r
        def coords(short_bit, same_bit):
            nonlocal p
            v, out = 0, []
            for f in flags:
                if f & short_bit:
                    d = b[p]
                    p += 1
                    v += d if f & same_bit else -d
                elif not f & same_bit:
                    v += struct.unpack(">h", b[p : p + 2])[0]
                    p += 2
                out.append(v)
            return out
        xs = coords(2, 16)
        ys = coords(4, 32)
        out, s0 = [], 0
        for e in ends:
            out.append([(xs[k] + dx, ys[k] + dy, bool(flags[k] & 1)) for k in range(s0, e + 1)])
            s0 = e + 1
        return out

    res = []
    for ch in text:
        g = char_to_glyph(ch)
        adv = struct.unpack(">H", hmtx[4 * min(g, nmetrics - 1) : 4 * min(g, nmetrics - 1) + 2])[0]
        res.append((contours(g), adv))
    return res


def quad_path(cs, tx):
    """TrueType contours (quadratic, implied on-curve midpoints) as SVG, through tx(x, y)."""
    d = []
    for c in cs:
        n = len(c)
        k0 = next((k for k in range(n) if c[k][2]), None)
        if k0 is None:  # all off-curve: start at a midpoint
            c = [((c[0][0] + c[1][0]) / 2, (c[0][1] + c[1][1]) / 2, True)] + c[1:] + [c[0]]
            n, k0 = len(c), 0
        pts = c[k0:] + c[:k0]
        x, y = tx(pts[0][0], pts[0][1])
        d.append(f"M{f(x)} {f(y)}")
        k = 1
        while k <= n:
            p = pts[k % n]
            if p[2]:
                x, y = tx(p[0], p[1])
                d.append(f"L{f(x)} {f(y)}")
                k += 1
            else:
                q = pts[(k + 1) % n]
                end = (q[0], q[1]) if q[2] else ((p[0] + q[0]) / 2, (p[1] + q[1]) / 2)
                cx, cy = tx(p[0], p[1])
                ex, ey = tx(*end)
                d.append(f"Q{f(cx)} {f(cy)} {f(ex)} {f(ey)}")
                k += 2 if q[2] else 1
        d.append("Z")
    return "".join(d)


def set_in_font(text, box):
    """`text` in the font, fitted to box (x0, y0, x1, y1): its height, left edge and width."""
    glyphs = font_glyphs(font_path, text)
    pen, placed = 0, []
    for cs, adv in glyphs:
        placed.append((cs, pen))
        pen += adv
    allp = [(x + o, y) for cs, o in placed for c in cs for x, y, _ in c]
    gx0, gx1 = min(p[0] for p in allp), max(p[0] for p in allp)
    gy0, gy1 = min(p[1] for p in allp), max(p[1] for p in allp)
    s = (box[3] - box[1]) / (gy1 - gy0)
    # (spacing: whatever width is left over or short is shared out between the letters)
    extra = ((box[2] - box[0]) - (gx1 - gx0) * s) / max(len(placed) - 1, 1)
    out = []
    for i, (cs, o) in enumerate(placed):
        shift = box[0] + (o - gx0) * s + i * extra
        out.append(quad_path(cs, lambda x, y, shift=shift: (shift + x * s, box[1] + (gy1 - y) * s)))
    return "".join(out)


shapes, lo, hi = [], [1e9, 1e9], [-1e9, -1e9]
for n_shape, (fill, d) in enumerate(paths):
    if font_path and n_shape == 0:
        pts = [p for r in rings(d) for p in r]
        box = (min(p[0] for p in pts), min(p[1] for p in pts), max(p[0] for p in pts), max(p[1] for p in pts))
        lo, hi = [min(lo[0], box[0]), min(lo[1], box[1])], [max(hi[0], box[2]), max(hi[1], box[3])]
        shapes.append((fill, set_in_font("git", box)))
        continue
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
        # (font outlines fill nonzero: overlapping parts mustn't cut holes in each other)
        rule = "nonzero" if font_path and i == 0 else "evenodd"
        body.append(f'<path fill="{fill}" fill-rule="{rule}" d="{d}"/>')
    first = "Light" if dark else "Dark navy"
    open(path, "w").write(
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{vb[2]}" height="{vb[3]}" viewBox="{vb[0]} {vb[1]} {vb[2]} {vb[3]}" role="img" aria-labelledby="title desc">\n'
        f'<title id="title">{NAME}</title><desc id="desc">{first} git wordmark followed by coral brush script Journey.</desc>\n'
        + "\n".join(body) + "\n</svg>\n"
    )


write(out + ".svg", False)
write(out + "-dark.svg", True)
print("viewBox", vb, "points", sum(d.count("C") + d.count("L") for _, d in shapes))
