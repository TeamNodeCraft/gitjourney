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
"""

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

    keep = sorted({i for f in faces for i in f})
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
    out += struct.pack('<6I', 3, len(keep), len(tris), len(targets), len(joints), len(bones))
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
    open(OUT, 'wb').write(out)
    print(f'{OUT}: v3 raw ({len(keep)} verts, {len(tris)} tris, {len(bones)} bones, {len(targets)} targets, {len(out) / 1e6:.2f} MB)')


if __name__ == '__main__':
    main()
