// ------------------------------------------------------------ the skinned body
//
// (included into fighter.rs: it shares the rig, the looks and the matrices)
//
// A human fighter's body is one skinned mesh, made procedurally for their look. It is built in
// sections (the torso, each arm, each leg, the head), each a set of shapes on the skeleton's bones
// (tapered limbs, muscles, the skull, the jaw, the nose…) blended smoothly into one surface by
// their signed distances, then meshed (surface nets on a grid; the head's finer, for the face).
// The sections overlap at the shoulders and hips rather than blending there, so an arm never
// webs onto the torso. The body is bare; garments are surfaces of their own over it (trousers,
// shorts, tops, sleeves), a little larger, cut where the skin shows (a neckline, the gi's V,
// armholes), skinned to the same bones so they bend with it. Loose cloth and long hair are
// simulated (fighter_cloth.rs). Every vertex is weighted to the bones of the
// shapes near it, so knees and elbows bend smoothly and the waist twists between the pelvis and
// the chest; the GPU deforms it from the same bones the IK and the poses drive. Hard things
// (shoes, gloves, belts, glasses, headwear, hair spikes; robots altogether) stay rigid parts.

pub const BONES: usize = 24;
const B_HIP: usize = 0;
const B_TORSO: usize = 1;
const B_HEAD: usize = 2;
const B_THIGH: [usize; 2] = [3, 6];
const B_SHIN: [usize; 2] = [4, 7];
const B_FOOT: [usize; 2] = [5, 8];
const B_UPPER: [usize; 2] = [9, 11];
const B_FORE: [usize; 2] = [10, 12];
/// the shoulders, as a body's: each collarbone (from the breastbone out to the shoulder's tip) and
/// its shoulder blade (from the tip to the arm's joint), carrying MakeHuman's own skin for them
/// (the collar, the trapezius, the top of the shoulder, the back of the armpit); the arm hangs from
/// the end of them, and they turn with it as a body's do (see `shoulder_rhythm`)
const B_CLAV: [usize; 2] = [13, 14];
const B_SCAP: [usize; 2] = [15, 16];
/// the face's: the jaw (hinged below the ears: the chin and the lower lip), each corner of the
/// mouth (the cheek with it), each brow; MakeHuman's own skin for them, moved for expressions
const B_JAW: usize = 17;
const B_MOUTH: [usize; 2] = [18, 19];
const B_BROW: [usize; 2] = [20, 21];
/// the spine and the neck, as a body's: the abdomen (the lumbar spine, from the pelvis up to the
/// bottom of the ribs) takes part of a lean or a twist, the chest (B_TORSO) the rest, so a body
/// bends through its back rather than at one hinge; the neck takes part of a nod, a turn or a tilt,
/// the head the rest, so it nods through its neck. Each pivots at its own joint, and in the bind
/// pose is where B_TORSO and B_HEAD always were (their offsets measured as before)
const B_BELLY: usize = 22;
const B_NECK: usize = 23;
/// each fighter's room in the scene's list of bone matrices: its bones, its corrective shapes'
/// activations (CORR_SLOT), its flesh's (FLESH_SLOT)
pub const BONE_SLOTS: usize = 26;

/// A vertex of a skinned body: where it is in the bind pose, its normal, its colour (alpha: the
/// material, see M_), the bones it follows and how much, and its corrective blend shape (see
/// fighter_mh.rs's `corrective_shapes`): how far it moves in the bind pose as a joint bends (xyz)
/// and which joint drives it (w: a driver, see DRIVERS; -1 none).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkinVert {
    pub pos: V3,
    pub nor: V3,
    pub col: [f32; 4],
    pub bones: [f32; 4],
    pub weights: [f32; 4],
    pub corr: [f32; 4],
    /// its flesh (see fighter_mh.rs's `flesh_of`): how much fat it carries (x, 0..1), the joint whose
    /// bend creases it (y: a FOLD_ joint, 0 none), how far along from that joint's crease it is (z,
    /// m: negative towards the body), and how far it's on the bend's inside (w, -1..1)
    pub fold: [f32; 4],
    /// its facial hair (see fighter_mh.rs's `mh_facial_hair`): on the skin, how dense the beard's
    /// stubble is there (x, 0..1) and the hair's colour (yzw, drawn as a texture in the shader); on a
    /// beard's shell, how dense the beard is (x), which of its layers this is (y, 0 at the skin to
    /// 1 at the tips), how thick it is there (z, m), and -1 (w: a shell, not skin)
    pub hair: [f32; 4],
}

/// No flesh to speak of: no fat, no crease.
pub const NO_FOLD: [f32; 4] = [0.0; 4];
/// No facial hair.
pub const NO_HAIR: [f32; 4] = [0.0; 4];

/// No corrective shape.
pub const NO_CORR: [f32; 4] = [0.0, 0.0, 0.0, -1.0];
/// The joints that drive the corrective shapes, by index: each elbow, shoulder, knee and hip (the
/// left one first), and the fighter's bone slot their activations are sent in (one matrix's 16
/// floats, the first 8 used; the rig uses the slots before it).
pub const DRIVERS: usize = 8;
pub const CORR_SLOT: usize = 24;
/// The fighter's slot the flesh's activations are sent in (see `flesh`): the folds of the bends the
/// correctives don't drive (the belly crunched, the back arched, the chin down), and the fat's
/// jiggle, each region's offset.
pub const FLESH_SLOT: usize = 25;

/// A body: its vertices and triangles, and the inverse of each bone in the pose it was made in.
pub struct SkinMesh {
    pub verts: Vec<SkinVert>,
    pub indices: Vec<u32>,
    pub bind_inv: [M4; BONES],
    /// (the look it was made for)
    pub key: u64,
    /// what MakeHuman's body measures where the rigid parts go (none: the procedural body, which
    /// they were made for)
    pub fit: Option<BodyFit>,
}

// the surface's materials (the shader's table): cotton canvas (a gi), skin, hair, satin or nylon
// (trunks, a tracksuit), wool (a suit), denim, knit jersey (a T-shirt, a hoodie), cotton twill
// (cargo trousers)
const M_CLOTH: f32 = 0.0;
const M_SKIN: f32 = 1.0;
const M_HAIR: f32 = 2.0;
const M_SHINY: f32 = 3.0;
const M_WOOL: f32 = 4.0;
const M_DENIM: f32 = 5.0;
const M_KNIT: f32 = 6.0;
const M_TWILL: f32 = 7.0;

#[derive(Clone, Copy, Debug)]
enum Shape {
    /// an ellipsoid: its centre and radii
    Ell { c: V3, r: V3 },
    /// a tapered limb: from a (radius ra) to b (radius rb), rounded
    Cone { a: V3, b: V3, ra: f32, rb: f32 },
    /// everything on the far side of a plane through o facing n (cut away: a hem, straight)
    Half { o: V3, n: V3 },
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
    /// shapes cut out of it (a garment's neckline, the gi's V)
    cuts: Vec<Prim>,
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

pub fn invert(m: &M4) -> M4 {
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
        Shape::Half { o, n } => dot3(sub(q, o), n),
    }
}

fn bound(shape: &Shape) -> (V3, f32) {
    match *shape {
        Shape::Ell { c, r } => (c, r[0].max(r[1]).max(r[2])),
        Shape::Cone { a, b, ra, rb } => {
            let c = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0];
            (c, len3(sub(b, a)) / 2.0 + ra.max(rb))
        }
        Shape::Half { o, .. } => (o, 10.0),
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
        for cut in &self.cuts {
            if len3(sub(p, cut.centre)) - cut.radius > -d {
                continue;
            }
            d = d.max(-sdf(&cut.shape, world(&cut.inv, p)));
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
        self.verts.push(SkinVert { pos: p, nor, col: [best.1[0], best.1[1], best.1[2], best.2], bones, weights, corr: NO_CORR, fold: NO_FOLD, hair: NO_HAIR });
    }
}

/// A straight hem: cut away what's below `y` down a limb bone (its -y).
fn hem(bone: usize, y: f32) -> (usize, Shape, V3, f32) {
    (bone, Shape::Half { o: [0.0, y, 0.0], n: [0.0, 1.0, 0.0] }, [0.0; 3], 0.0)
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

/// One section to mesh: its shapes, the shapes cut out of it, its grid and how softly it blends.
struct SectionSpec {
    parts: Parts,
    cuts: Parts,
    cell: f32,
    soft: f32,
    /// a garment (over the body; the body under it isn't drawn)
    garment: bool,
}

fn section(parts: Parts, cell: f32, soft: f32) -> SectionSpec {
    SectionSpec { parts, cuts: Vec::new(), cell, soft, garment: false }
}

fn garment(parts: Parts, cuts: Parts, cell: f32) -> SectionSpec {
    SectionSpec { parts, cuts, cell, soft: 0.03, garment: true }
}

/// A human's body for their look, in sections (see the top of this file). The body first, with
/// its anatomy: skin, and a skin-tight garment (a T-shirt, jeans) painted on it as its fabric.
/// Then the loose garments, each its own surface over it (a little larger, cut straight at the
/// hems and where the skin shows), skinned to the same bones so they bend with it.
fn human_sections(look: &Look) -> Vec<SectionSpec> {
    let suit = look.agent;
    // (build: heavier or lighter than average, within what people are)
    let b = 1.0 + (look.bulk - 1.0) * 0.6;
    let outfit = if suit { 99 } else { look.outfit };
    let skin = look.skin;
    let lip = [look.skin[0] * 0.8 + 0.06, look.skin[1] * 0.55, look.skin[2] * 0.55];
    let hair = if suit { [0.02, 0.016, 0.014] } else { look.hair };
    let s = M_SKIN;
    // (what's painted on the body: jeans on the legs, a T-shirt on the torso, its shoulders and its sleeves' tops)
    let legs = if outfit == 3 { (look.bottom, M_DENIM) } else { (skin, s) };
    let chest = if outfit == 2 { (look.top, M_KNIT) } else { (skin, s) };
    let mut out = Vec::new();

    // the legs: the thigh (quadriceps, the teardrop above the knee, hamstrings, adductors), the
    // knee (its cap), the shin (two-headed calf, the shin's ridge, the Achilles tendon), the ankle
    // (its bones), the foot (heel, arch, toes)
    for i in 0..2 {
        let (th, sh, ft) = (B_THIGH[i], B_SHIN[i], B_FOOT[i]);
        let inner = if i == 0 { 1.0 } else { -1.0 };
        let (lc, lm) = legs;
        out.push(section(
            vec![
                limb_shape(th, 0.03, -0.44, 0.185 * b, 0.11 * b, lc, lm),
                blob(th, [0.03, -0.2, 0.0], [0.12 * b, 0.3, 0.13 * b], lc, lm),
                blob(th, [0.02, -0.35, 0.03 * inner], [0.06 * b, 0.1, 0.065 * b], lc, lm),
                blob(th, [-0.035, -0.2, 0.0], [0.1 * b, 0.28, 0.11 * b], lc, lm),
                blob(th, [0.0, -0.1, 0.045 * inner], [0.09 * b, 0.18, 0.07 * b], lc, lm),
                blob(sh, [0.055, 0.005, 0.0], [0.045, 0.055, 0.06], lc, lm),
                limb_shape(sh, 0.0, -0.41, 0.105 * b, 0.065 * b, lc, lm),
                blob(sh, [-0.035, -0.11, 0.02], [0.06 * b, 0.16, 0.055 * b], lc, lm),
                blob(sh, [-0.035, -0.11, -0.02], [0.06 * b, 0.16, 0.055 * b], lc, lm),
                (sh, Shape::Cone { a: [0.035, -0.05, 0.0], b: [0.027, -0.37, 0.0], ra: 0.02, rb: 0.018 }, lc, lm),
                (sh, Shape::Cone { a: [-0.035, -0.26, 0.0], b: [-0.03, -0.43, 0.0], ra: 0.022, rb: 0.018 }, skin, s),
                limb_shape(sh, -0.37, -0.445, 0.07, 0.065, skin, s),
                blob(sh, [0.0, -0.425, 0.03], [0.03, 0.03, 0.025], skin, s),
                blob(sh, [0.0, -0.43, -0.03], [0.03, 0.03, 0.025], skin, s),
                blob(ft, [0.07, -0.035, 0.0], [0.24, 0.065, 0.1], skin, s),
                blob(ft, [-0.03, -0.035, 0.0], [0.085, 0.07, 0.075], skin, s),
                blob(ft, [0.06, -0.022, 0.0], [0.14, 0.04, 0.08], skin, s),
                blob(ft, [0.175, -0.05, 0.0], [0.07, 0.04, 0.105], skin, s),
            ],
            0.011,
            0.025,
        ));
    }
    // the torso: pelvis and glutes, the lower belly, the obliques, the ribcage, the lats, the
    // pectorals, the abs, the trapezius sloping to the shoulders, the collarbones, the shoulders'
    // caps, the neck and its side muscles
    if !matches!(outfit, 3 | 5 | 99) {
        let (cc, cm) = chest;
        let (lc, lm) = legs;
        // (proportions of a real person's: the pelvis about as wide as the ribcage, the waist
        // narrower, the shoulders' line a little wider than both; the muscles low over them)
        let mut p = vec![
            blob(B_HIP, [0.0, 0.03, 0.0], [0.22 * b, 0.2, 0.34 * b], lc, lm),
            blob(B_HIP, [0.01, 0.15, 0.0], [0.2 * b, 0.16, 0.29 * b], cc, cm),
            blob(B_TORSO, [-0.005, 0.42, 0.0], [0.23 * b, 0.36, 0.34 * b], cc, cm),
            blob(B_TORSO, [0.01, 0.22, 0.0], [0.2 * b, 0.24, 0.28 * b], cc, cm),
            (B_TORSO, Shape::Cone { a: [-0.01, 0.57, -0.19 * b], b: [-0.01, 0.57, 0.19 * b], ra: 0.065, rb: 0.065 }, cc, cm),
        ];
        for z in [-1.0f32, 1.0] {
            p.push(blob(B_HIP, [-0.06, -0.03, z * 0.07 * b], [0.12 * b, 0.16, 0.13 * b], lc, lm)); // (glutes)
            p.push(blob(B_TORSO, [0.0, 0.24, z * 0.1 * b], [0.14 * b, 0.2, 0.1 * b], cc, cm)); // (obliques)
            p.push(blob(B_TORSO, [-0.04, 0.42, z * 0.12 * b], [0.1 * b, 0.26, 0.12 * b], cc, cm)); // (lats)
            p.push(blob(B_TORSO, [0.07 * b, 0.5, z * 0.075 * b], [0.07 * b, 0.12, 0.14 * b], cc, cm)); // (pecs)
            for row in 0..3 {
                p.push(blob(B_TORSO, [0.09 * b, 0.35 - row as f32 * 0.065, z * 0.032], [0.03, 0.055, 0.055], cc, cm)); // (abs)
            }
            // (the traps: under a T-shirt, its shoulders)
            let (tc, tm) = if outfit == 2 { chest } else { (skin, s) };
            p.push((B_TORSO, Shape::Cone { a: [-0.02, 0.71, z * 0.03], b: [-0.01, 0.6, z * 0.16 * b], ra: 0.045, rb: 0.03 }, tc, tm)); // (traps)
            p.push((B_TORSO, Shape::Cone { a: [0.075, 0.625, z * 0.02], b: [0.005, 0.635, z * 0.19 * b], ra: 0.014, rb: 0.014 }, skin, s)); // (collarbones)
            p.push((B_TORSO, Shape::Cone { a: [-0.01, 0.79, z * 0.045], b: [0.06, 0.645, z * 0.02], ra: 0.015, rb: 0.013 }, skin, s)); // (the neck's sides)
        }
        if b > 1.07 {
            p.push(blob(B_TORSO, [0.04, 0.2, 0.0], [0.18 * b, 0.2, 0.28 * b], cc, cm));
        }
        p.push(limb_shape(B_TORSO, 0.6, 0.8, 0.12 * b.sqrt(), 0.105, skin, s));
        out.push(section(p, 0.012, 0.03));
    } else {
        out.push(section(vec![limb_shape(B_TORSO, 0.6, 0.8, 0.12 * b.sqrt(), 0.105, skin, s)], 0.012, 0.03));
    }
    // the arms: the shoulder's cap, biceps, triceps; the elbow's point; the forearm's muscles
    // tapering to the wrist
    for i in 0..2 {
        let (up, fo) = (B_UPPER[i], B_FORE[i]);
        let side = if i == 0 { -1.0 } else { 1.0 };
        out.push(section(
            vec![
                // (the deltoid: a cap over the joint, tapering down the arm's outside)
                // (under a T-shirt, its sleeve)
                blob(up, [0.0, -0.045, side * 0.012], [0.11 * b, 0.17, 0.105 * b], if outfit == 2 { chest.0 } else { skin }, if outfit == 2 { chest.1 } else { s }),
                limb_shape(up, 0.0, -0.29, 0.095 * b, 0.074 * b, skin, s),
                blob(up, [0.022, -0.15, 0.0], [0.06 * b, 0.15, 0.065 * b], skin, s),
                blob(up, [-0.025, -0.13, 0.0], [0.065 * b, 0.17, 0.07 * b], skin, s),
                blob(fo, [-0.022, 0.0, 0.0], [0.06, 0.065, 0.06], skin, s),
                limb_shape(fo, 0.0, -0.255, 0.08 * b, 0.055 * b, skin, s),
                blob(fo, [0.01, -0.07, 0.01], [0.075 * b, 0.14, 0.07 * b], skin, s),
                blob(fo, [-0.008, -0.09, -0.01], [0.06 * b, 0.14, 0.06 * b], skin, s),
                blob(fo, [0.0, -0.255, 0.0], [0.055, 0.04, 0.072], skin, s),
            ],
            0.01,
            0.022,
        ));
    }
    // the head: skull, jaw, chin, cheekbones, brow, nose, lips, ears; the hair that lies on it
    // (drawn with the hair's texture: long hair and ponytails hang from it, simulated); facial hair
    let hd = B_HEAD;
    let mut p: Parts = vec![
        blob(hd, [-0.01, 0.03, 0.0], [0.2, 0.22, 0.18], skin, s),
        blob(hd, [0.035, -0.055, 0.0], [0.15, 0.13, 0.145], skin, s),
        blob(hd, [0.083, -0.1, 0.0], [0.05, 0.05, 0.07], skin, s),
        (hd, Shape::Cone { a: [0.095, 0.015, 0.0], b: [0.112, -0.035, 0.0], ra: 0.011, rb: 0.017 }, skin, s),
        blob(hd, [0.095, -0.066, 0.0], [0.022, 0.018, 0.052], lip, s),
    ];
    for z in [-0.05f32, 0.05] {
        p.push(blob(hd, [0.075, -0.005, z], [0.05, 0.04, 0.05], skin, s));
        p.push(blob(hd, [-0.005, -0.01, z * 1.84], [0.045, 0.065, 0.02], skin, s));
        p.push(blob(hd, [0.083, 0.035, z * 0.8], [0.03, 0.02, 0.05], skin, s));
    }
    let style = if suit { 1 } else { look.hair_style };
    let hm = M_HAIR;
    match style {
        0 | 4 => p.push(blob(hd, [-0.03, 0.075, 0.0], [0.21, 0.16, 0.195], if style == 4 { shade(hair, 0.4) } else { hair }, hm)),
        1 | 2 | 6 | 8 => {
            p.push(blob(hd, [-0.025, 0.075, 0.0], [0.215, 0.17, 0.198], hair, hm));
            p.push(blob(hd, [-0.065, 0.0, 0.0], [0.13, 0.17, 0.185], hair, hm));
            if style == 8 {
                p.push(blob(hd, [-0.07, 0.16, 0.0], [0.1, 0.09, 0.1], hair, hm));
            }
        }
        3 => p.push(blob(hd, [-0.06, -0.01, 0.0], [0.12, 0.1, 0.186], shade(hair, 0.7), hm)),
        5 => p.push(blob(hd, [-0.035, 0.08, 0.0], [0.3, 0.28, 0.3], hair, hm)),
        _ => p.push(blob(hd, [-0.02, 0.05, 0.0], [0.205, 0.185, 0.188], shade(hair, 0.8), hm)),
    }
    match if suit { 0 } else { look.facial } {
        1 => p.push(blob(hd, [0.025, -0.08, 0.0], [0.157, 0.105, 0.152], shade(hair, 0.9), hm)),
        2 => {
            // Fitted beard hugging the jawline and chin (not extending back across the neck!)
            p.push(blob(hd, [0.052, -0.082, 0.0], [0.118, 0.118, 0.148], hair, hm));
            p.push(blob(hd, [0.084, -0.115, 0.0], [0.068, 0.075, 0.088], hair, hm));
            p.push(blob(hd, [0.108, -0.052, 0.0], [0.02, 0.018, 0.065], hair, hm));
        }
        3 => p.push(blob(hd, [0.107, -0.052, 0.0], [0.02, 0.018, 0.068], hair, hm)),
        4 => {
            p.push(blob(hd, [0.107, -0.052, 0.0], [0.02, 0.016, 0.06], hair, hm));
            p.push(blob(hd, [0.092, -0.105, 0.0], [0.045, 0.06, 0.05], hair, hm));
        }
        _ => {}
    }
    out.push(section(p, 0.0055, 0.012));

    // the loose garments, over the body
    let (top, top_m, bottom, bottom_m) = match outfit {
        99 => ([0.014, 0.014, 0.017], M_WOOL, [0.014, 0.014, 0.017], M_WOOL),
        0 | 1 => (look.gi, M_CLOTH, look.gi, M_CLOTH),
        2 => (look.top, M_KNIT, look.bottom, M_TWILL),
        3 => (look.top, M_KNIT, look.bottom, M_DENIM),
        4 => (skin, s, look.bottom, M_SHINY),
        _ => (look.gi, M_SHINY, look.gi, M_SHINY),
    };
    let trim = look.trim;
    // the bottoms (not jeans: they're painted on): each leg a straight tube to its hem (the
    // trunks' short and flared), and the seat (the trunks with a waistband)
    if outfit != 3 {
        // (the thigh's top and bottom widths, below the knee's, where the hem is)
        let (tw0, tw1, sw0, sw1, end) = match outfit {
            0 | 1 => (0.25, 0.21, 0.22, 0.24, -0.37),
            2 => (0.235, 0.195, 0.2, 0.205, -0.385),
            5 => (0.225, 0.18, 0.17, 0.155, -0.405),
            99 => (0.215, 0.17, 0.165, 0.158, -0.415),
            _ => (0.27, 0.3, 0.0, 0.0, -0.23),
        };
        for i in 0..2 {
            let (th, sh) = (B_THIGH[i], B_SHIN[i]);
            if outfit == 4 {
                out.push(garment(vec![limb_shape(th, 0.03, -0.3, tw0 * b, tw1 * b, bottom, bottom_m)], vec![hem(th, end)], 0.012));
            } else {
                out.push(garment(
                    vec![
                        // (from below the hip's joint: a tube's top above it swings out behind the
                        // seat as the leg goes back; the seat covers the hip itself)
                        limb_shape(th, -0.03, -0.44, tw0 * b, tw1 * b, bottom, bottom_m),
                        blob(th, [0.022, -0.2, 0.0], [tw0 * 0.76 * b, 0.3, tw0 * 0.74 * b], bottom, bottom_m),
                        limb_shape(sh, 0.04, end - 0.06, sw0 * b, sw1 * b, bottom, bottom_m),
                    ],
                    vec![hem(sh, end)],
                    0.012,
                ));
            }
        }
        // (the seat follows the hips and the glutes under it, a little looser: not one round ball)
        let mut seat = vec![blob(B_HIP, [0.01, 0.03, 0.0], [0.25 * b, 0.24, 0.37 * b], bottom, bottom_m)];
        for z in [-1.0f32, 1.0] {
            seat.push(blob(B_HIP, [-0.06, -0.03, z * 0.07 * b], [0.145 * b, 0.18, 0.155 * b], bottom, bottom_m));
        }
        if outfit == 4 {
            seat.push(blob(B_HIP, [0.01, 0.1, 0.0], [0.255 * b, 0.075, 0.37 * b], trim, M_KNIT)); // (the waistband)
        }
        out.push(garment(seat, Vec::new(), 0.012));
    }
    // the top (not a T-shirt: it's painted on; the trunks have none): the torso and shoulders,
    // sleeves as the outfit has them (cut straight at their hems), cut at the neck (open at the
    // chest for a gi; a suit's V for the shirt and tie)
    if !matches!(outfit, 2 | 4) {
        let mut p = vec![
            blob(B_TORSO, [0.005, 0.2, 0.0], [0.27 * b, 0.35, 0.36 * b], top, top_m),
            blob(B_TORSO, [-0.01, 0.46, 0.0], [0.3 * b, 0.36, 0.47 * b], top, top_m),
            blob(B_TORSO, [-0.035, 0.4, 0.0], [0.23 * b, 0.33, 0.45 * b], top, top_m),
            blob(B_TORSO, [-0.02, 0.62, 0.0], [0.2 * b, 0.14, 0.43 * b], top, top_m),
        ];
        if b > 1.07 {
            p.push(blob(B_TORSO, [0.055, 0.2, 0.0], [0.26 * b, 0.28, 0.37 * b], top, top_m));
        }
        for z in [-1.0f32, 1.0] {
            p.push(blob(B_TORSO, [0.0, 0.565, z * (SHOULDER - 0.02)], [0.15 * b, 0.16, 0.16 * b], top, top_m));
        }
        let mut cuts = vec![blob(B_TORSO, [0.0, 0.69, 0.0], [0.15, 0.08, 0.17], top, top_m)];
        match outfit {
            0 | 1 => {
                let open = if outfit == 0 { 1.0 } else { 0.7 };
                cuts.push(blob(B_TORSO, [0.16 * b, 0.45, 0.0], [0.12 * open, 0.44 * open, 0.16 * open], top, top_m));
            }
            99 => cuts.push(blob(B_TORSO, [0.16 * b, 0.48, 0.0], [0.11, 0.32, 0.13], top, top_m)),
            5 => p.push(blob(B_TORSO, [0.02, 0.67, 0.0], [0.2, 0.07, 0.22], top, top_m)), // (the collar)
            _ => {}
        }
        out.push(garment(p, cuts, 0.012));
        let sleeves = match outfit {
            99 | 3 | 5 => 2,
            1 => 1,
            _ => 0,
        };
        if sleeves > 0 {
            for i in 0..2 {
                let (up, fo) = (B_UPPER[i], B_FORE[i]);
                let mut p = vec![limb_shape(up, 0.02, -0.3, 0.15 * b, 0.135 * b, top, top_m)];
                let cut = if sleeves == 2 {
                    p.push(limb_shape(fo, 0.0, -0.29, 0.13 * b, 0.112 * b, top, top_m));
                    hem(fo, -0.235)
                } else {
                    p.push(limb_shape(fo, 0.0, -0.14, 0.15 * b, 0.145 * b, top, top_m));
                    hem(fo, -0.08)
                };
                out.push(garment(p, vec![cut], 0.011));
            }
        }
    }
    out
}

/// Fast zero-allocation FNV-1a hash of a fighter's Look + MakeHuman availability (called every frame).
fn look_key(look: &Look) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    let mut v3 = |c: V3| {
        for x in c {
            mix(&x.to_bits().to_le_bytes());
        }
    };
    v3(look.gi);
    v3(look.trim);
    v3(look.accent);
    v3(look.skin);
    v3(look.hair);
    v3(look.belt);
    v3(look.top);
    v3(look.bottom);
    mix(&[
        look.hair_style, look.outfit, look.hands, look.headwear, look.facial, look.glasses as u8, look.robot_head,
        look.robot as u8, look.agent as u8, look.elite as u8, look.moves, look.victory, look.lefty as u8, has_human_base() as u8,
    ]);
    for x in [
        look.height, look.bulk, look.sway, look.tempo,
        look.body.age, look.body.gender, look.body.muscle, look.body.weight,
        look.body.height, look.body.african, look.body.asian, look.body.caucasian, f32::from_bits(look.body.face),
    ] {
        mix(&x.to_bits().to_le_bytes());
    }
    h
}

/// The bind pose the bodies are made in: the limbs straight down, standing straight.
fn bind_pose() -> [M4; BONES] {
    rig_bones(&[0.0; 22], 0.0, 1.0)
}

/// The bind pose for someone's body: their own shoulders' width (see SHW).
/// For MakeHuman bodies, the arms stay in MakeHuman's native ~40° A-pose (ABL/ABR = 0.69 rad) so
/// Fit::Limb never folds the armpit mesh inside-out against the ribcage, and overhead raises only
/// rotate ~100° from bind instead of ~160°.
fn bind_pose_of(look: &Look) -> [M4; BONES] {
    let mut p = [0.0; 22];
    p[SHW] = body_shoulder(look);
    if has_human_base() {
        p[ABL] = 0.69;
        p[ABR] = 0.69;
    }
    rig_bones(&p, 0.0, 1.0)
}

/// A human fighter's skinned body, for their look.
/// Ambient occlusion, baked into each vertex: how much of the body (and its clothes) closes in
/// over it, from the distance field a little way out along its normal at four steps (an armpit,
/// between the legs, under a chin, a collar's edge). Kept in the colour's alpha beside the
/// material's code: code + occlusion / 2, so a whole number is unoccluded.
fn bake_occlusion(verts: &mut [SkinVert], secs: Vec<&Section>) {
    let boxes: Vec<(V3, V3)> = secs
        .iter()
        .map(|sec| {
            let (mut lo, mut hi) = ([1e9f32; 3], [-1e9f32; 3]);
            for pr in &sec.prims {
                for i in 0..3 {
                    lo[i] = lo[i].min(pr.centre[i] - pr.radius);
                    hi[i] = hi[i].max(pr.centre[i] + pr.radius);
                }
            }
            (lo, hi)
        })
        .collect();
    let field = |p: V3| {
        let mut d = 1e9f32;
        for (sec, (lo, hi)) in secs.iter().zip(&boxes) {
            let out = [0, 1, 2].map(|i| (lo[i] - p[i]).max(p[i] - hi[i]).max(0.0));
            if len3(out) > d {
                continue;
            }
            d = d.min(sec.field(p));
        }
        d
    };
    const STEPS: [(f32, f32); 4] = [(0.02, 1.0), (0.045, 0.6), (0.085, 0.35), (0.14, 0.2)];
    let total: f32 = STEPS.iter().map(|s| s.1).sum();
    for v in verts.iter_mut() {
        let mut occ = 0.0;
        for (d, w) in STEPS {
            let p = [v.pos[0] + v.nor[0] * d, v.pos[1] + v.nor[1] * d, v.pos[2] + v.nor[2] * d];
            occ += w * ((d - field(p)) / d).clamp(0.0, 1.0);
        }
        let occ = (occ / total * 1.6).clamp(0.0, 0.95);
        v.col[3] = v.col[3].round() + occ * 0.5;
    }
}

pub fn human_mesh(look: &Look) -> SkinMesh {
    let bind = bind_pose_of(look);
    let bind_inv = bind.map(|m| invert(&m));
    let mut out = SkinMeshBuilder { verts: Vec::new(), indices: Vec::new() };
    let prim = |(bone, shape, col, mat): (usize, Shape, V3, f32)| {
        let (c, r) = bound(&shape);
        Prim { bone, shape, col, mat, inv: bind_inv[bone], centre: world(&bind[bone], c), radius: r }
    };
    let mh = MH_BODY.with(|b| b.borrow().clone());
    let (mut body, mut garments) = (Vec::new(), Vec::new());
    let mut hair = Vec::new();
    for mut spec in human_sections(look) {
        if mh.is_some() && !spec.garment {
            // (MakeHuman's skin instead of the body's; its hair kept, as a surface over the scalp,
            // but stubble, which is painted on)
            let stubble = |sh: &Shape| look.facial == 1 && matches!(sh, Shape::Ell { c, .. } if *c == [0.025, -0.08, 0.0]);
            hair.extend(spec.parts.iter().filter(|p| p.3 == M_HAIR && !stubble(&p.1)).copied());
            spec.parts.retain(|p| p.3 != M_HAIR);
        }
        let sec = Section { prims: spec.parts.into_iter().map(prim).collect(), cuts: spec.cuts.into_iter().map(prim).collect(), cell: spec.cell, soft: spec.soft };
        if spec.garment { garments.push(sec) } else { body.push(sec) }
    }
    if let Some(mh) = mh {
        drop((body, garments));
        return mh_mesh(&mh, look, &bind, bind_inv, hair, &prim);
    }
    for sec in &body {
        sec.mesh(&mut out);
    }
    // (the body where a garment covers it isn't drawn: nothing under the clothes to cut through
    // them at a bend; a triangle stays if any of its corners is uncovered, so the skin meets the
    // hems)
    let covered: Vec<bool> = out.verts.iter().map(|v| garments.iter().any(|g| g.field(v.pos) < -0.006)).collect();
    let mut kept = Vec::with_capacity(out.indices.len());
    for t in out.indices.chunks(3) {
        if !t.iter().all(|&i| covered[i as usize]) {
            kept.extend_from_slice(t);
        }
    }
    out.indices = kept;
    let bare = out.verts.len();
    for sec in &garments {
        sec.mesh(&mut out);
    }
    // (the skin is closed in by the body and its clothes; a garment isn't: what's near it is the
    // body inside it, or its own pieces where they're sewn, and neither is a hollow; its folds and
    // creases are shaded as cavities in the shader)
    bake_occlusion(&mut out.verts[..bare], body.iter().chain(garments.iter()).collect());
    SkinMesh { verts: out.verts, indices: out.indices, bind_inv, key: look_key(look), fit: None }
}
