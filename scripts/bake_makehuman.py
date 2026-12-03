#!/usr/bin/env python3
"""Packs raw MakeHuman CC0 assets into www/fighter-body.bin (format GJMH v3).

    python3 scripts/bake_makehuman.py [assets-src/makehuman] [www/fighter-body.bin]

This script is a pure asset packer with no game logic: it writes MakeHuman's untouched base body
mesh, raw skeleton bones (names, heads, tails), raw per-vertex MakeHuman bone weights, fit joint
positions, and macro morph targets. All processing (curling hands into fists, folding & smoothing
skinning weights, armpit graduation, facial sculpting, lip/hand masks, clothing, shoes) happens in
Rust inside `core/src/fighter_mh.rs`.

Format (little-endian):
  b"GJMH", u32 version=3, u32 n_verts, u32 n_tris, u32 n_targets, u32 n_joints, u32 n_bones
  verts:       n_verts * (f32 x 3)
  bones:       n_bones * (u8 name_len, name_bytes, head f32 x 3, tail f32 x 3)
  raw_weights: n_verts * (u8 x 4 bone_ids, u8 x 4 weights summing to 255)
  tris:        n_tris * (u16 x 3)
  joints:      n_joints * (f32 x 3)
  targets:     n_targets * (u8 name_len, name_bytes, u32 n_moves, varint-delta + zigzag(dx,dy,dz) in 1/400 dm, n_joints * f32 x 3)
Version 4 adds, after n_bones, u32 n_body (the vertices after it are anchors only: helper vertices
MakeHuman's proxies are fitted to, in no triangle), and after the targets MakeHuman's own mouth
(its teeth, teeth_base, and tongue, tongue01; CC0, from its system assets, see
scripts/fetch_makehuman.sh), each as MakeHuman's proxies (.mhclo) are fitted:
  u32 n_proxies, each: u8 name_len, name_bytes; 3 * (u32 vertex a, u32 vertex b, f32 length): the
  x, y and z scales (|a - b| along the axis, over the length); u32 n_pverts; n_pverts * (u32 x 3
  vertices, f32 x 3 weights, f32 x 3 offset); n_pverts * (u8 x 3 colour, sRGB, from its texture);
  u32 n_ptris; n_ptris * (u16 x 3)
"""

PROXIES = [
    ('teeth', 'system/teeth/teeth_base/teeth_base', True),
    ('tongue', 'system/tongue/tongue01/tongue01', True),
    ('gi_top', 'cc0/clothes/rehmanpolanski_viking_tunic/rehmanpolanski_viking_tunic', False),
    ('gi_pants', 'cc0/clothes/toigo_wool_pants/toigo_wool_pants', False),
]

import json
import os
import struct
import sys

SRC = sys.argv[1] if len(sys.argv) > 1 else 'assets-src/makehuman'
OUT = sys.argv[2] if len(sys.argv) > 2 else 'www/fighter-body.bin'

LEVELS = ['min', 'average', 'max']
TARGETS = []
for g in ('female', 'male'):
    for a in ('young', 'old'):
        for m in LEVELS:
            for w in LEVELS:
                if (a, m, w) != ('young', 'average', 'average'):
                    TARGETS.append((f'universal-{g}-{a}-{m}muscle-{w}weight', f'universal-{g}-{a}-{m}muscle-{w}weight'))
        for e in ('african', 'asian', 'caucasian'):
            TARGETS.append((f'{e}-{g}-{a}', f'{e}-{g}-{a}'))
        for h in ('min', 'max'):
            TARGETS.append((f'{g}-{a}-{h}height', f'{g}-{a}-averagemuscle-averageweight-{h}height'))

# the face's targets (fetched into targets/face/, see scripts/makehuman_face_targets.txt), each
# fighter's own face mixed from them (fighter_mh.rs's `face_mix`); named face/<group>/<target>
FACE_LIST = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'makehuman_face_targets.txt')
if os.path.exists(FACE_LIST):
    for f in open(FACE_LIST).read().split():
        if os.path.exists(os.path.join(SRC, 'targets', 'face', f + '.target')):
            TARGETS.append(('face/' + f, 'face/' + f))

JOINTS = []
for side in 'LR':
    JOINTS += [
        (f'hip.{side}', f'upperleg01.{side}____head'),
        (f'knee.{side}', f'lowerleg01.{side}____head'),
        (f'ankle.{side}', f'foot.{side}____head'),
        (f'ball.{side}', f'toe3-1.{side}____head'),
        (f'shoulder.{side}', f'upperarm01.{side}____head'),
        (f'elbow.{side}', f'lowerarm01.{side}____head'),
        (f'wrist.{side}', f'wrist.{side}____head'),
        (f'eye.{side}', f'eye.{side}____head'),
    ]
JOINTS += [
    ('neck', 'neck01____head'),
    ('head', 'head____head'),
    ('crown', 'head____tail'),
    ('waist', 'spine04____head'),
    ('chest', 'spine02____head'),
    # (the mouth's corners: where the lips meet, each side; the facial hair keeps clear of them)
    ('mouth.L', 'oris03.L____tail'),
    ('mouth.R', 'oris03.R____tail'),
]

Q = 400


def varint(n, out):
    while True:
        b, n = n & 0x7F, n >> 7
        out.append(b | 0x80 if n else b)
        if not n:
            return


def zigzag(v):
    return v * 2 if v >= 0 else -v * 2 - 1


def read_target(path):
    d = {}
    for line in open(path):
        if not line.strip() or line.startswith('#'):
            continue
        i, x, y, z = line.split()
        d[int(i)] = (float(x), float(y), float(z))
    return d


def read_png(path):
    """An 8-bit RGB or RGBA PNG (not interlaced) as (width, height, channels, bytes): enough for
    MakeHuman's textures, without an imaging library."""
    import zlib
    data = open(path, 'rb').read()
    assert data[:8] == b'\x89PNG\r\n\x1a\n', path
    at, idat, w = 8, b'', None
    while at < len(data):
        n, kind = struct.unpack('>I4s', data[at:at + 8])
        body = data[at + 8:at + 8 + n]
        if kind == b'IHDR':
            w, h, depth, ctype, _, _, inter = struct.unpack('>IIBBBBB', body)
            assert depth == 8 and ctype in (2, 6) and inter == 0, f'{path}: an unhandled PNG'
            ch = 3 if ctype == 2 else 4
        elif kind == b'IDAT':
            idat += body
        at += 12 + n
    raw = zlib.decompress(idat)
    stride = w * ch
    out = bytearray(h * stride)
    prev = bytearray(stride)
    for y in range(h):
        f, row = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for x in range(stride):
            a = row[x - ch] if x >= ch else 0
            b, c = prev[x], (prev[x - ch] if x >= ch else 0)
            if f == 1:
                row[x] = (row[x] + a) & 255
            elif f == 2:
                row[x] = (row[x] + b) & 255
            elif f == 3:
                row[x] = (row[x] + (a + b) // 2) & 255
            elif f == 4:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                row[x] = (row[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        out[y * stride:(y + 1) * stride] = row
        prev = row
    return w, h, ch, bytes(out)


def read_proxy(base, read_tex=True):
    """A MakeHuman proxy: its .mhclo (each vertex's three base vertices, weights and offset, or one
    vertex exactly; the scales), its .obj (triangles; each vertex's colour from its texture at its
    UVs, averaged), as (scales, refs, colours, tris)."""
    scales, refs, in_verts = {}, [], False
    tex = None
    obj_path = base + '.obj'
    for line in open(base + '.mhclo'):
        p = line.split()
        if not p or p[0].startswith('#'):
            continue
        if p[0] == 'obj_file':
            obj_path = os.path.join(os.path.dirname(base), p[1])
        elif p[0] in ('x_scale', 'y_scale', 'z_scale'):
            scales[p[0][0]] = (int(p[1]), int(p[2]), float(p[3]))
        elif p[0] == 'material' and read_tex:
            mat_path = os.path.join(os.path.dirname(base), p[1])
            if os.path.exists(mat_path):
                for m in open(mat_path):
                    q = m.split()
                    if q and q[0] == 'diffuseTexture':
                        tex = os.path.join(os.path.dirname(base), q[1])
        elif p[0] == 'verts':
            in_verts = True
        elif in_verts and len(p) == 9:
            refs.append(([int(x) for x in p[:3]], [float(x) for x in p[3:6]], [float(x) for x in p[6:9]]))
        elif in_verts and len(p) == 1 and p[0].lstrip('-').isdigit():
            i = int(p[0])
            refs.append(([i, i, i], [1.0, 0.0, 0.0], [0.0, 0.0, 0.0]))
        elif in_verts:
            in_verts = False
    vt, uses, tris = [], {}, []
    nv = 0
    for line in open(obj_path):
        if line.startswith('v '):
            nv += 1
        elif line.startswith('vt '):
            vt.append([float(x) for x in line.split()[1:3]])
        elif line.startswith('f '):
            corner = [t.split('/') for t in line.split()[1:]]
            vs = [int(c[0]) - 1 for c in corner]
            for c in corner:
                if len(c) > 1 and c[1]:
                    uses.setdefault(int(c[0]) - 1, []).append(int(c[1]) - 1)
            for k in range(1, len(vs) - 1):
                tris.append([vs[0], vs[k], vs[k + 1]])
    assert nv == len(refs), f'{base}: {nv} vertices, {len(refs)} in its .mhclo'
    cols = [[200, 200, 200]] * nv
    if tex and os.path.exists(tex):
        w, h, ch, px = read_png(tex)
        def at(u, v):
            x = min(w - 1, max(0, int(u % 1.0 * w)))
            y = min(h - 1, max(0, int((1.0 - v % 1.0) * h)))
            o = (y * w + x) * ch
            return px[o:o + ch]
        cols = []
        for i in range(nv):
            # (the texture's transparent texels left out: no colour there)
            got = [c[:3] for c in (at(*vt[t]) for t in uses.get(i, [])) if ch == 3 or c[3] > 0]
            cols.append([round(sum(c[k] for c in got) / len(got)) for k in range(3)] if got else [200, 200, 200])
    return scales, refs, cols, tris


def main():
    V, faces, group = [], [], None
    for line in open(os.path.join(SRC, 'base.obj')):
        if line.startswith('v '):
            V.append([float(x) for x in line.split()[1:4]])
        elif line.startswith('g '):
            group = line.split()[1]
        elif line.startswith('f ') and group == 'body':
            faces.append([int(t.split('/')[0]) - 1 for t in line.split()[1:]])

    targets = [(name, read_target(os.path.join(SRC, 'targets', f + '.target'))) for name, f in TARGETS]
    skel = json.load(open(os.path.join(SRC, 'default.mhskel')))
    raw_w = json.load(open(os.path.join(SRC, 'default_weights.mhw')))['weights']

    def joint_pos(jname):
        ids = skel['joints'][jname]
        return [sum(V[i][a] for i in ids) / len(ids) for a in range(3)]

    bone_names = sorted(skel['bones'].keys())
    assert len(bone_names) < 255
    bone_id = {name: idx for idx, name in enumerate(bone_names)}
    bones = [
        (name, joint_pos(skel['bones'][name]['head']), joint_pos(skel['bones'][name]['tail']))
        for name in bone_names
    ]

    # Collect raw per-vertex MakeHuman weights (untouched)
    per_vert = {}
    for bname, vw in raw_w.items():
        bi = bone_id[bname]
        for i, w in vw:
            if w > 0.0:
                per_vert.setdefault(i, []).append((bi, w))

    # Fit joints in base pose + per-target deltas
    joints = []
    for _, j in JOINTS:
        ids = skel['joints'][j]
        at = [sum(V[i][a] for i in ids) / len(ids) for a in range(3)]
        moves = [[sum(d.get(i, (0, 0, 0))[a] for i in ids) / len(ids) for a in range(3)] for _, d in targets]
        joints.append((at, moves))

    # MakeHuman's mouth + CC0 clothing proxies (fitted to its helper vertices), when fetched
    proxies = []
    for name, rel, read_tex in PROXIES:
        base = os.path.join(SRC, rel)
        if os.path.exists(base + '.mhclo'):
            proxies.append((name,) + read_proxy(base, read_tex))
        else:
            print(f'(no {rel}: the body is baked without it; run scripts/fetch_makehuman.sh)')
    body = sorted({i for f in faces for i in f})
    anchors = sorted(({i for _, sc, refs, _, _ in proxies for r in refs for i in r[0]} | {i for _, sc, _, _, _ in proxies for a, b, _ in sc.values() for i in (a, b)}) - set(body))
    keep = body + anchors
    new = {i: k for k, i in enumerate(keep)}
    tris = []
    for f in faces:
        q = [new[i] for i in f]
        tris.append(q[:3])
        if len(q) == 4:
            tris.append([q[0], q[2], q[3]])
    assert len(keep) < 65536

    root_id = bone_id.get('root', 0)
    out = bytearray(b'GJMH')
    out += struct.pack('<6I', 4, len(keep), len(tris), len(targets), len(joints), len(bones))
    out += struct.pack('<I', len(body))
    for i in keep:
        out += struct.pack('<3f', *V[i])
    for name, head, tail in bones:
        nb = name.encode()
        out += bytes([len(nb)]) + nb + struct.pack('<6f', *head, *tail)
    for i in keep:
        ws = sorted(per_vert.get(i, [(root_id, 1.0)]), key=lambda x: -x[1])[:4]
        total = sum(w for _, w in ws) or 1.0
        q = [round(255 * w / total) for _, w in ws]
        q[0] += 255 - sum(q)
        bs = [b for b, _ in ws] + [0] * (4 - len(ws))
        q += [0] * (4 - len(q))
        out += bytes(bs) + bytes(q)
    for tr in tris:
        out += struct.pack('<3H', *tr)
    for at, _ in joints:
        out += struct.pack('<3f', *at)
    for k, (name, d) in enumerate(targets):
        moved = sorted((new[i], [round(x * Q) for x in v]) for i, v in d.items() if i in new)
        moved = [(i, q) for i, q in moved if any(q)]
        nb = name.encode()
        out += bytes([len(nb)]) + nb + struct.pack('<I', len(moved))
        last = -1
        for i, q in moved:
            varint(i - last - 1, out)
            last = i
            for x in q:
                varint(zigzag(x), out)
        for _, moves in joints:
            out += struct.pack('<3f', *moves[k])
    out += struct.pack('<I', len(proxies))
    for name, sc, refs, cols, ptris in proxies:
        nb = name.encode()
        out += bytes([len(nb)]) + nb
        for axis in 'xyz':
            a, b_, l = sc[axis]
            out += struct.pack('<IIf', new[a], new[b_], l)
        out += struct.pack('<I', len(refs))
        for vs, ws, off in refs:
            out += struct.pack('<3I3f3f', *[new[i] for i in vs], *ws, *off)
        for c in cols:
            out += bytes(c)
        out += struct.pack('<I', len(ptris))
        for t in ptris:
            out += struct.pack('<3H', *t)
        print(f'  {name}: {len(refs)} vertices, {len(ptris)} triangles')
    open(OUT, 'wb').write(out)
    print(f'{OUT}: v4 raw ({len(keep)} verts, {len(tris)} tris, {len(bones)} bones, {len(targets)} targets, {len(out) / 1e6:.2f} MB)')


if __name__ == '__main__':
    main()
