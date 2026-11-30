// ------------------------------------------------------------ the skinned body
//
// (included into fighter.rs: it shares the rig, the looks and the matrices)
//
// A human fighter's body is one skinned mesh, made procedurally for their look. It is built in
// sections (the torso, each arm, each leg, the head), each a set of shapes on the skeleton's bones
// (tapered limbs, muscles, the skull, the jaw, the nose…) blended smoothly into one surface by
// their signed distances, then meshed (surface nets on a grid; the head's finer, for the face).
// The sections overlap at the shoulders and hips rather than blending there, so an arm never
// webs onto the torso. Clothing is the surface's colour (each point takes the nearest shape's):
// trouser legs, sleeves, the gi open at the chest. Every vertex is weighted to the bones of the
// shapes near it, so knees and elbows bend smoothly and the waist twists between the pelvis and
// the chest; the GPU deforms it from the same bones the IK and the poses drive. Hard things
// (shoes, gloves, belts, glasses, headwear, hair spikes; robots altogether) stay rigid parts.

pub const BONES: usize = 13;
const B_HIP: usize = 0;
const B_TORSO: usize = 1;
const B_HEAD: usize = 2;
const B_THIGH: [usize; 2] = [3, 6];
const B_SHIN: [usize; 2] = [4, 7];
const B_FOOT: [usize; 2] = [5, 8];
const B_UPPER: [usize; 2] = [9, 11];
const B_FORE: [usize; 2] = [10, 12];
/// each fighter's room in the scene's list of bone matrices
pub const BONE_SLOTS: usize = 16;

/// A vertex of a skinned body: where it is in the bind pose, its normal, its colour (alpha: the
/// material, see M_), the bones it follows and how much.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkinVert {
    pub pos: V3,
    pub nor: V3,
    pub col: [f32; 4],
    pub bones: [f32; 4],
    pub weights: [f32; 4],
}

/// A body: its vertices and triangles, and the inverse of each bone in the pose it was made in.
pub struct SkinMesh {
    pub verts: Vec<SkinVert>,
    pub indices: Vec<u32>,
    pub bind_inv: [M4; BONES],
    /// (the look it was made for)
    pub key: u64,
}

// the surface's materials (the shader's table): cloth, skin, hair, shiny cloth, wool
const M_CLOTH: f32 = 0.0;
const M_SKIN: f32 = 1.0;
const M_HAIR: f32 = 2.0;
const M_SHINY: f32 = 3.0;
const M_WOOL: f32 = 4.0;

#[derive(Clone, Copy, Debug)]
enum Shape {
    /// an ellipsoid: its centre and radii
    Ell { c: V3, r: V3 },
    /// a tapered limb: from a (radius ra) to b (radius rb), rounded
    Cone { a: V3, b: V3, ra: f32, rb: f32 },
}

struct Prim {
    bone: usize,
    shape: Shape,
    col: V3,
    mat: f32,
    /// the bone's bind pose, inverted: a point of the bind pose into the bone's own frame
    inv: M4,
    /// a sphere round it in the bind pose (to skip it far away)
    centre: V3,
    radius: f32,
}

struct Section {
    prims: Vec<Prim>,
    /// the grid's spacing, and how softly the shapes blend
    cell: f32,
    soft: f32,
}

fn dot3(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn len3(a: V3) -> f32 {
    dot3(a, a).sqrt()
}

fn invert(m: &M4) -> M4 {
    let mut inv = [0f32; 16];
    inv[0] = m[5] * m[10] * m[15] - m[5] * m[11] * m[14] - m[9] * m[6] * m[15] + m[9] * m[7] * m[14] + m[13] * m[6] * m[11] - m[13] * m[7] * m[10];
    inv[4] = -m[4] * m[10] * m[15] + m[4] * m[11] * m[14] + m[8] * m[6] * m[15] - m[8] * m[7] * m[14] - m[12] * m[6] * m[11] + m[12] * m[7] * m[10];
    inv[8] = m[4] * m[9] * m[15] - m[4] * m[11] * m[13] - m[8] * m[5] * m[15] + m[8] * m[7] * m[13] + m[12] * m[5] * m[11] - m[12] * m[7] * m[9];
    inv[12] = -m[4] * m[9] * m[14] + m[4] * m[10] * m[13] + m[8] * m[5] * m[14] - m[8] * m[6] * m[13] - m[12] * m[5] * m[10] + m[12] * m[6] * m[9];
    inv[1] = -m[1] * m[10] * m[15] + m[1] * m[11] * m[14] + m[9] * m[2] * m[15] - m[9] * m[3] * m[14] - m[13] * m[2] * m[11] + m[13] * m[3] * m[10];
    inv[5] = m[0] * m[10] * m[15] - m[0] * m[11] * m[14] - m[8] * m[2] * m[15] + m[8] * m[3] * m[14] + m[12] * m[2] * m[11] - m[12] * m[3] * m[10];
    inv[9] = -m[0] * m[9] * m[15] + m[0] * m[11] * m[13] + m[8] * m[1] * m[15] - m[8] * m[3] * m[13] - m[12] * m[1] * m[11] + m[12] * m[3] * m[9];
    inv[13] = m[0] * m[9] * m[14] - m[0] * m[10] * m[13] - m[8] * m[1] * m[14] + m[8] * m[2] * m[13] + m[12] * m[1] * m[10] - m[12] * m[2] * m[9];
    inv[2] = m[1] * m[6] * m[15] - m[1] * m[7] * m[14] - m[5] * m[2] * m[15] + m[5] * m[3] * m[14] + m[13] * m[2] * m[7] - m[13] * m[3] * m[6];
    inv[6] = -m[0] * m[6] * m[15] + m[0] * m[7] * m[14] + m[4] * m[2] * m[15] - m[4] * m[3] * m[14] - m[12] * m[2] * m[7] + m[12] * m[3] * m[6];
    inv[10] = m[0] * m[5] * m[15] - m[0] * m[7] * m[13] - m[4] * m[1] * m[15] + m[4] * m[3] * m[13] + m[12] * m[1] * m[7] - m[12] * m[3] * m[5];
    inv[14] = -m[0] * m[5] * m[14] + m[0] * m[6] * m[13] + m[4] * m[1] * m[14] - m[4] * m[2] * m[13] - m[12] * m[1] * m[6] + m[12] * m[2] * m[5];
    inv[3] = -m[1] * m[6] * m[11] + m[1] * m[7] * m[10] + m[5] * m[2] * m[11] - m[5] * m[3] * m[10] - m[9] * m[2] * m[7] + m[9] * m[3] * m[6];
    inv[7] = m[0] * m[6] * m[11] - m[0] * m[7] * m[10] - m[4] * m[2] * m[11] + m[4] * m[3] * m[10] + m[8] * m[2] * m[7] - m[8] * m[3] * m[6];
    inv[11] = -m[0] * m[5] * m[11] + m[0] * m[7] * m[9] + m[4] * m[1] * m[11] - m[4] * m[3] * m[9] - m[8] * m[1] * m[7] + m[8] * m[3] * m[5];
    inv[15] = m[0] * m[5] * m[10] - m[0] * m[6] * m[9] - m[4] * m[1] * m[10] + m[4] * m[2] * m[9] + m[8] * m[1] * m[6] - m[8] * m[2] * m[5];
    let det = m[0] * inv[0] + m[1] * inv[4] + m[2] * inv[8] + m[3] * inv[12];
    let d = if det.abs() < 1e-12 { 0.0 } else { 1.0 / det };
    inv.map(|v| v * d)
}

/// A shape's signed distance at q (in its bone's frame): negative inside.
fn sdf(shape: &Shape, q: V3) -> f32 {
    match *shape {
        Shape::Ell { c, r } => {
            let p = sub(q, c);
            let k0 = len3([p[0] / r[0], p[1] / r[1], p[2] / r[2]]);
            let k1 = len3([p[0] / (r[0] * r[0]), p[1] / (r[1] * r[1]), p[2] / (r[2] * r[2])]);
            if k1 < 1e-9 {
                -r[0].min(r[1]).min(r[2])
            } else {
                k0 * (k0 - 1.0) / k1
            }
        }
        Shape::Cone { a, b, ra, rb } => {
            // (Inigo Quilez's round cone)
            let ba = sub(b, a);
            let l2 = dot3(ba, ba).max(1e-9);
            let rr = ra - rb;
            let a2 = l2 - rr * rr;
            let il2 = 1.0 / l2;
            let pa = sub(q, a);
            let y = dot3(pa, ba);
            let z = y - l2;
            let w = [pa[0] * l2 - ba[0] * y, pa[1] * l2 - ba[1] * y, pa[2] * l2 - ba[2] * y];
            let x2 = dot3(w, w);
            let y2 = y * y * l2;
            let z2 = z * z * l2;
            let k = rr.signum() * rr * rr * x2;
            if z.signum() * a2 * z2 > k {
                return (x2 + z2).sqrt() * il2 - rb;
            }
            if y.signum() * a2 * y2 < k {
                return (x2 + y2).sqrt() * il2 - ra;
            }
            ((x2 * a2 * il2).sqrt() + y * rr) * il2 - ra
        }
    }
}

fn bound(shape: &Shape) -> (V3, f32) {
    match *shape {
        Shape::Ell { c, r } => (c, r[0].max(r[1]).max(r[2])),
        Shape::Cone { a, b, ra, rb } => {
            let c = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0];
            (c, len3(sub(b, a)) / 2.0 + ra.max(rb))
        }
    }
}

/// the blend of two distances (a polynomial smooth minimum)
fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

impl Section {
    fn field(&self, p: V3) -> f32 {
        let mut d = 1e9f32;
        for pr in &self.prims {
            if len3(sub(p, pr.centre)) - pr.radius > d + self.soft {
                continue;
            }
            let q = world(&pr.inv, p);
            d = smin(d, sdf(&pr.shape, q), self.soft);
        }
        d
    }

    /// The section meshed: surface nets on its grid; each vertex's normal (the field's gradient),
    /// colour and material (the nearest shape's), and its bones and their weights.
    fn mesh(&self, out: &mut SkinMeshBuilder) {
        let (mut lo, mut hi) = ([1e9f32; 3], [-1e9f32; 3]);
        for pr in &self.prims {
            for i in 0..3 {
                lo[i] = lo[i].min(pr.centre[i] - pr.radius);
                hi[i] = hi[i].max(pr.centre[i] + pr.radius);
            }
        }
        let h = self.cell;
        for i in 0..3 {
            lo[i] -= 2.0 * h;
            hi[i] += 2.0 * h;
        }
        let n = [0, 1, 2].map(|i| ((hi[i] - lo[i]) / h).ceil() as usize + 1);
        let at = |x: usize, y: usize, z: usize| (z * n[1] + y) * n[0] + x;
        let pos = |x: usize, y: usize, z: usize| [lo[0] + x as f32 * h, lo[1] + y as f32 * h, lo[2] + z as f32 * h];
        // (a narrow band: the field on every other point first; a point well away from the
        // surface there keeps its neighbour's value, as only the sign matters away from it; the
        // field changes no faster than the distance, so the sign is right)
        let mut f = vec![0f32; n[0] * n[1] * n[2]];
        let even = |v: usize, last: usize| ((v + 1) / 2 * 2).min(last / 2 * 2);
        for z in (0..n[2]).step_by(2) {
            for y in (0..n[1]).step_by(2) {
                for x in (0..n[0]).step_by(2) {
                    f[at(x, y, z)] = self.field(pos(x, y, z));
                }
            }
        }
        for z in 0..n[2] {
            for y in 0..n[1] {
                for x in 0..n[0] {
                    if x % 2 == 0 && y % 2 == 0 && z % 2 == 0 {
                        continue;
                    }
                    let near = f[at(even(x, n[0] - 1), even(y, n[1] - 1), even(z, n[2] - 1))];
                    f[at(x, y, z)] = if near.abs() > 2.2 * h { near } else { self.field(pos(x, y, z)) };
                }
            }
        }
        // a vertex in each cell the surface passes through: the mean of its edges' crossings
        let cells = [n[0] - 1, n[1] - 1, n[2] - 1];
        let cat = |x: usize, y: usize, z: usize| (z * cells[1] + y) * cells[0] + x;
        let mut vert_of = vec![u32::MAX; cells[0] * cells[1] * cells[2]];
        const CORNERS: [[usize; 3]; 8] = [[0, 0, 0], [1, 0, 0], [0, 1, 0], [1, 1, 0], [0, 0, 1], [1, 0, 1], [0, 1, 1], [1, 1, 1]];
        const EDGES: [[usize; 2]; 12] = [[0, 1], [2, 3], [4, 5], [6, 7], [0, 2], [1, 3], [4, 6], [5, 7], [0, 4], [1, 5], [2, 6], [3, 7]];
        let base = out.verts.len() as u32;
        let mut made: Vec<V3> = Vec::new();
        for z in 0..cells[2] {
            for y in 0..cells[1] {
                for x in 0..cells[0] {
                    let v = CORNERS.map(|c| f[at(x + c[0], y + c[1], z + c[2])]);
                    let inside = v.iter().filter(|&&d| d < 0.0).count();
                    if inside == 0 || inside == 8 {
                        continue;
                    }
                    let (mut sum, mut k) = ([0f32; 3], 0.0);
                    for e in EDGES {
                        let (a, b) = (v[e[0]], v[e[1]]);
                        if (a < 0.0) != (b < 0.0) {
                            let t = a / (a - b);
                            let (ca, cb) = (CORNERS[e[0]], CORNERS[e[1]]);
                            for i in 0..3 {
                                sum[i] += ca[i] as f32 + (cb[i] as f32 - ca[i] as f32) * t;
                            }
                            k += 1.0;
                        }
                    }
                    let p = [lo[0] + (x as f32 + sum[0] / k) * h, lo[1] + (y as f32 + sum[1] / k) * h, lo[2] + (z as f32 + sum[2] / k) * h];
                    vert_of[cat(x, y, z)] = base + made.len() as u32;
                    made.push(p);
                }
            }
        }
        for p in made {
            out.vertex(self, p);
        }
        // a quad across each grid edge the surface crosses, joining the four cells around it
        let mut quad = |a: usize, b: usize, c: usize, d: usize| {
            let q = [vert_of[a], vert_of[b], vert_of[c], vert_of[d]];
            if q.iter().all(|&v| v != u32::MAX) {
                out.indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
            }
        };
        for z in 1..cells[2] {
            for y in 1..cells[1] {
                for x in 0..cells[0] {
                    if (f[at(x, y, z)] < 0.0) != (f[at(x + 1, y, z)] < 0.0) {
                        quad(cat(x, y - 1, z - 1), cat(x, y, z - 1), cat(x, y, z), cat(x, y - 1, z));
                    }
                }
            }
        }
        for z in 1..cells[2] {
            for y in 0..cells[1] {
                for x in 1..cells[0] {
                    if (f[at(x, y, z)] < 0.0) != (f[at(x, y + 1, z)] < 0.0) {
                        quad(cat(x - 1, y, z - 1), cat(x, y, z - 1), cat(x, y, z), cat(x - 1, y, z));
                    }
                }
            }
        }
        for z in 0..cells[2] {
            for y in 1..cells[1] {
                for x in 1..cells[0] {
                    if (f[at(x, y, z)] < 0.0) != (f[at(x, y, z + 1)] < 0.0) {
                        quad(cat(x - 1, y - 1, z), cat(x, y - 1, z), cat(x, y, z), cat(x - 1, y, z));
                    }
                }
            }
        }
    }
}

struct SkinMeshBuilder {
    verts: Vec<SkinVert>,
    indices: Vec<u32>,
}

impl SkinMeshBuilder {
    fn vertex(&mut self, sec: &Section, p: V3) {
        // the normal: the field's gradient
        let e = sec.cell * 0.5;
        let g = [
            sec.field([p[0] + e, p[1], p[2]]) - sec.field([p[0] - e, p[1], p[2]]),
            sec.field([p[0], p[1] + e, p[2]]) - sec.field([p[0], p[1] - e, p[2]]),
            sec.field([p[0], p[1], p[2] + e]) - sec.field([p[0], p[1], p[2] - e]),
        ];
        let nor = norm(g);
        // the nearest shape's colour; each bone's nearest shape, for the weights
        let mut best = (1e9f32, [0.5f32; 3], M_SKIN);
        let mut by_bone = [1e9f32; BONES];
        for pr in &sec.prims {
            if len3(sub(p, pr.centre)) - pr.radius > best.0 + 0.12 {
                continue;
            }
            let d = sdf(&pr.shape, world(&pr.inv, p));
            if d < best.0 {
                best = (d, pr.col, pr.mat);
            }
            by_bone[pr.bone] = by_bone[pr.bone].min(d);
        }
        let near = by_bone.iter().cloned().fold(1e9f32, f32::min);
        let mut w: Vec<(usize, f32)> = by_bone
            .iter()
            .enumerate()
            .filter(|(_, &d)| d - near < 0.09)
            .map(|(b, &d)| (b, (-(d - near) / 0.022).exp()))
            .collect();
        w.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        w.truncate(4);
        let total: f32 = w.iter().map(|x| x.1).sum();
        let mut bones = [0f32; 4];
        let mut weights = [0f32; 4];
        for (i, &(b, x)) in w.iter().enumerate() {
            bones[i] = b as f32;
            weights[i] = x / total.max(1e-9);
        }
        self.verts.push(SkinVert { pos: p, nor, col: [best.1[0], best.1[1], best.1[2], best.2], bones, weights });
    }
}

/// Shapes for a section, in their bones' frames: (bone, shape, colour, material).
type Parts = Vec<(usize, Shape, V3, f32)>;

fn blob(bone: usize, c: V3, d: V3, col: V3, mat: f32) -> (usize, Shape, V3, f32) {
    (bone, Shape::Ell { c, r: [d[0] / 2.0, d[1] / 2.0, d[2] / 2.0] }, col, mat)
}
/// a limb down the bone's y, from y0 to y1, w0 then w1 across (and `x` forward of the line)
fn limb_shape(bone: usize, y0: f32, y1: f32, w0: f32, w1: f32, col: V3, mat: f32) -> (usize, Shape, V3, f32) {
    (bone, Shape::Cone { a: [0.0, y0, 0.0], b: [0.0, y1, 0.0], ra: w0 / 2.0, rb: w1 / 2.0 }, col, mat)
}

/// A human's body for their look, in sections (see the top of this file).
fn human_sections(look: &Look) -> Vec<(Parts, f32, f32)> {
    let suit = look.agent;
    let b = look.bulk;
    let outfit = if suit { 99 } else { look.outfit };
    let skin = look.skin;
    let lip = [look.skin[0] * 0.8 + 0.06, look.skin[1] * 0.55, look.skin[2] * 0.55];
    let black = [0.014, 0.014, 0.017];
    let (top, top_m, bottom, bottom_m) = match outfit {
        99 => (black, M_WOOL, black, M_WOOL),
        0 | 1 => (look.gi, M_CLOTH, look.gi, M_CLOTH),
        2 => (look.top, M_CLOTH, look.bottom, M_CLOTH),
        3 => (look.top, M_CLOTH, look.bottom, M_CLOTH),
        4 => (skin, M_SKIN, look.bottom, M_SHINY),
        _ => (look.gi, M_SHINY, look.gi, M_SHINY),
    };
    let hair = if suit { [0.02, 0.016, 0.014] } else { look.hair };
    let wf = match outfit {
        99 => 0.82,
        3 => 0.86,
        5 => 0.92,
        _ => 1.0,
    } * b;
    let sleeves = match outfit {
        99 | 3 | 5 => 2,
        1 => 1,
        _ => 0,
    };
    let mut sections = Vec::new();

    // the legs: thigh, knee, calf and shin in the trousers (or bare under trunks), ankle, a bare
    // foot where there are no shoes
    for i in 0..2 {
        let (th, sh, ft) = (B_THIGH[i], B_SHIN[i], B_FOOT[i]);
        let mut p: Parts = Vec::new();
        if outfit == 4 {
            p.push(limb_shape(th, 0.02, -0.44, 0.23 * b, 0.15 * b, skin, M_SKIN));
            p.push(blob(th, [0.025, -0.18, 0.0], [0.2 * b, 0.3, 0.19 * b], skin, M_SKIN));
            p.push(limb_shape(th, 0.02, -0.2, 0.27 * b, 0.255 * b, bottom, bottom_m));
            p.push(limb_shape(sh, 0.0, -0.42, 0.14 * b, 0.085 * b, skin, M_SKIN));
            p.push(blob(sh, [-0.028, -0.13, 0.0], [0.13 * b, 0.22, 0.12 * b], skin, M_SKIN));
        } else {
            p.push(limb_shape(th, 0.02, -0.44, 0.25 * wf, 0.17 * wf, bottom, bottom_m));
            p.push(blob(th, [0.02, -0.17, 0.0], [0.235 * wf, 0.3, 0.225 * wf], bottom, bottom_m));
            match outfit {
                0 | 1 | 2 => p.push(limb_shape(sh, 0.0, -0.36, 0.175 * b, 0.2 * b, bottom, bottom_m)),
                _ => {
                    p.push(limb_shape(sh, 0.0, -0.41, 0.165 * wf, 0.13 * wf, bottom, bottom_m));
                    p.push(blob(sh, [-0.02, -0.13, 0.0], [0.15 * wf, 0.22, 0.14 * wf], bottom, bottom_m));
                }
            }
        }
        if matches!(outfit, 0 | 1) {
            // barefoot: ankle, foot, heel, toes
            p.push(limb_shape(sh, -0.34, -0.44, 0.08, 0.072, skin, M_SKIN));
            p.push(blob(ft, [0.07, -0.035, 0.0], [0.25, 0.07, 0.11], skin, M_SKIN));
            p.push(blob(ft, [-0.025, -0.03, 0.0], [0.09, 0.08, 0.085], skin, M_SKIN));
            p.push(blob(ft, [0.18, -0.05, 0.0], [0.07, 0.045, 0.1], skin, M_SKIN));
        }
        sections.push((p, 0.012, 0.03));
    }

    // the torso: pelvis, waist, ribcage, chest and lats, the shoulders, the neck
    let mut p: Parts = Vec::new();
    p.push(blob(B_HIP, [0.0, 0.02, 0.0], [0.29 * b, 0.24, 0.4 * b], bottom, bottom_m));
    p.push(blob(B_TORSO, [0.0, 0.2, 0.0], [0.25 * b, 0.34, 0.34 * b], top, top_m));
    p.push(blob(B_TORSO, [-0.01, 0.46, 0.0], [0.29 * b, 0.36, 0.47 * b], top, top_m));
    p.push(blob(B_TORSO, [-0.035, 0.4, 0.0], [0.22 * b, 0.32, 0.44 * b], top, top_m));
    p.push(blob(B_TORSO, [-0.02, 0.62, 0.0], [0.19 * b, 0.13, 0.42 * b], top, top_m));
    if b > 1.12 {
        p.push(blob(B_TORSO, [0.05, 0.2, 0.0], [0.24 * b, 0.27, 0.36 * b], top, top_m));
    }
    let delt = if sleeves > 0 { (top, top_m) } else { (skin, M_SKIN) };
    for z in [-1.0f32, 1.0] {
        p.push(blob(B_TORSO, [0.0, 0.575, z * 0.3 * b], [0.19 * b, 0.19, 0.18 * b], delt.0, delt.1));
    }
    match outfit {
        0 | 1 => {
            // the gi open at the chest: pectorals, sternum, the top of the abs
            let open = if outfit == 0 { 1.0 } else { 0.6 };
            for z in [-0.085f32, 0.085] {
                p.push(blob(B_TORSO, [0.085 * b + 0.012, 0.5, z * b], [0.12 * open, 0.14 * open, 0.15 * open], skin, M_SKIN));
            }
            p.push(blob(B_TORSO, [0.1 * b + 0.01, 0.43, 0.0], [0.09 * open, 0.22 * open, 0.1 * open], skin, M_SKIN));
            if outfit == 0 {
                p.push(blob(B_TORSO, [0.105 * b + 0.01, 0.31, 0.0], [0.07, 0.12, 0.08], skin, M_SKIN));
            }
        }
        2 => p.push(blob(B_TORSO, [0.1 * b + 0.01, 0.58, 0.0], [0.1, 0.12, 0.16], skin, M_SKIN)), // (the tank top's neckline)
        4 => {
            // bare-chested: pecs, abs
            for z in [-0.085f32, 0.085] {
                p.push(blob(B_TORSO, [0.09 * b + 0.01, 0.5, z * b], [0.13, 0.13, 0.16], skin, M_SKIN));
                for row in 0..3 {
                    p.push(blob(B_TORSO, [0.11 * b, 0.36 - row as f32 * 0.07, z * 0.5], [0.05, 0.06, 0.07], skin, M_SKIN));
                }
            }
        }
        _ => {}
    }
    p.push(limb_shape(B_TORSO, 0.62, 0.8, 0.125 * b.sqrt(), 0.11, skin, M_SKIN));
    sections.push((p, 0.014, 0.035));

    // each arm: upper arm (biceps, triceps), elbow, forearm and its muscle; bare or in sleeves
    for i in 0..2 {
        let (up, fo) = (B_UPPER[i], B_FORE[i]);
        let mut p: Parts = Vec::new();
        if sleeves == 0 {
            p.push(limb_shape(up, 0.0, -0.29, 0.125 * b, 0.09 * b, skin, M_SKIN));
            p.push(blob(up, [0.03, -0.14, 0.0], [0.085 * b, 0.19, 0.1 * b], skin, M_SKIN));
            p.push(blob(up, [-0.03, -0.11, 0.0], [0.09 * b, 0.2, 0.1 * b], skin, M_SKIN));
        } else {
            p.push(limb_shape(up, 0.0, -0.29, 0.15 * b, 0.13 * b, top, top_m));
        }
        if sleeves == 2 {
            p.push(limb_shape(fo, 0.0, -0.25, 0.125 * b, 0.105 * b, top, top_m));
        } else {
            if sleeves == 1 {
                p.push(limb_shape(fo, 0.0, -0.07, 0.15 * b, 0.145 * b, top, top_m));
            }
            p.push(limb_shape(fo, 0.0, -0.26, 0.1 * b, 0.07 * b, skin, M_SKIN));
            p.push(blob(fo, [0.01, -0.07, 0.0], [0.11 * b, 0.14, 0.105 * b], skin, M_SKIN));
        }
        sections.push((p, 0.011, 0.025));
    }

    // the head: skull, jaw, chin, cheekbones, nose, lips, ears; hair; facial hair
    let hd = B_HEAD;
    let mut p: Parts = Vec::new();
    p.push(blob(hd, [-0.01, 0.03, 0.0], [0.2, 0.22, 0.18], skin, M_SKIN));
    p.push(blob(hd, [0.035, -0.055, 0.0], [0.15, 0.13, 0.145], skin, M_SKIN));
    p.push(blob(hd, [0.083, -0.1, 0.0], [0.05, 0.05, 0.07], skin, M_SKIN));
    for z in [-0.05f32, 0.05] {
        p.push(blob(hd, [0.075, -0.005, z], [0.05, 0.04, 0.05], skin, M_SKIN));
        p.push(blob(hd, [-0.005, -0.01, z * 1.84], [0.045, 0.065, 0.02], skin, M_SKIN));
        // (the brow ridge, over each eye)
        p.push(blob(hd, [0.083, 0.035, z * 0.8], [0.03, 0.02, 0.05], skin, M_SKIN));
    }
    p.push((hd, Shape::Cone { a: [0.095, 0.015, 0.0], b: [0.112, -0.035, 0.0], ra: 0.011, rb: 0.017 }, skin, M_SKIN));
    p.push(blob(hd, [0.095, -0.066, 0.0], [0.022, 0.018, 0.052], lip, M_SKIN));
    let style = if suit { 1 } else { look.hair_style };
    match style {
        0 | 4 => p.push(blob(hd, [-0.03, 0.075, 0.0], [0.21, 0.16, 0.195], if style == 4 { shade(hair, 0.4) } else { hair }, M_HAIR)),
        1 | 2 | 8 => {
            p.push(blob(hd, [-0.025, 0.075, 0.0], [0.215, 0.17, 0.198], hair, M_HAIR));
            p.push(blob(hd, [-0.065, 0.0, 0.0], [0.13, 0.17, 0.185], hair, M_HAIR));
            if style == 8 {
                p.push(blob(hd, [-0.07, 0.16, 0.0], [0.1, 0.09, 0.1], hair, M_HAIR));
            }
        }
        3 => p.push(blob(hd, [-0.06, -0.01, 0.0], [0.12, 0.1, 0.186], shade(hair, 0.7), M_HAIR)),
        5 => p.push(blob(hd, [-0.035, 0.08, 0.0], [0.3, 0.28, 0.3], hair, M_HAIR)),
        6 => {
            p.push(blob(hd, [-0.025, 0.075, 0.0], [0.215, 0.17, 0.2], hair, M_HAIR));
            p.push(blob(hd, [-0.08, -0.05, 0.0], [0.12, 0.32, 0.21], hair, M_HAIR));
            for z in [-0.088f32, 0.088] {
                p.push(blob(hd, [-0.02, -0.05, z], [0.1, 0.24, 0.035], hair, M_HAIR));
            }
        }
        _ => p.push(blob(hd, [-0.02, 0.05, 0.0], [0.205, 0.185, 0.188], shade(hair, 0.8), M_HAIR)),
    }
    match if suit { 0 } else { look.facial } {
        1 => p.push(blob(hd, [0.025, -0.08, 0.0], [0.157, 0.105, 0.152], [skin[0] * 0.55 + hair[0] * 0.3, skin[1] * 0.5 + hair[1] * 0.3, skin[2] * 0.5 + hair[2] * 0.3], M_SKIN)),
        2 => {
            p.push(blob(hd, [0.03, -0.085, 0.0], [0.165, 0.13, 0.16], hair, M_HAIR));
            p.push(blob(hd, [0.08, -0.12, 0.0], [0.07, 0.08, 0.09], hair, M_HAIR));
            p.push(blob(hd, [0.108, -0.052, 0.0], [0.02, 0.018, 0.065], hair, M_HAIR));
        }
        3 => p.push(blob(hd, [0.107, -0.052, 0.0], [0.02, 0.018, 0.068], hair, M_HAIR)),
        4 => {
            p.push(blob(hd, [0.107, -0.052, 0.0], [0.02, 0.016, 0.06], hair, M_HAIR));
            p.push(blob(hd, [0.092, -0.105, 0.0], [0.045, 0.06, 0.05], hair, M_HAIR));
        }
        _ => {}
    }
    sections.push((p, 0.0055, 0.012));
    sections
}

fn look_key(look: &Look) -> u64 {
    let text = format!("{look:?}");
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The bind pose the bodies are made in: the limbs straight down, standing straight.
fn bind_pose() -> [M4; BONES] {
    rig_bones(&[0.0; 13], 0.0, 1.0)
}

/// A human fighter's skinned body, for their look.
pub fn human_mesh(look: &Look) -> SkinMesh {
    let bind = bind_pose();
    let bind_inv = bind.map(|m| invert(&m));
    let mut out = SkinMeshBuilder { verts: Vec::new(), indices: Vec::new() };
    for (parts, cell, soft) in human_sections(look) {
        let prims = parts
            .into_iter()
            .map(|(bone, shape, col, mat)| {
                let (c, r) = bound(&shape);
                Prim { bone, shape, col, mat, inv: bind_inv[bone], centre: world(&bind[bone], c), radius: r }
            })
            .collect();
        Section { prims, cell, soft }.mesh(&mut out);
    }
    SkinMesh { verts: out.verts, indices: out.indices, bind_inv, key: look_key(look) }
}
