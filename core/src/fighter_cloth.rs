// ------------------------------------------------------------ cloth and hair, simulated
//
// (included into fighter.rs)
//
// What hangs and swings is simulated, each fighter's own: long hair and ponytails, the tails of a
// belt and a headband, a hoodie's drawstrings (strands: chains of points), and a gi's skirt below
// the belt and a suit jacket's tails (sheets: grids of points). Verlet integration under gravity
// with a little drag, then constraints: each link keeps its length, the first row is held where
// it's sewn on (to the bones), the points near the roots are drawn toward their rest shape (hair
// keeps its style at the head and falls freely at the tips), and nothing passes into the body
// (the head, the torso, the thighs and the upper arms, as spheres and capsules). It runs in the
// world, so a fighter's steps and blows swing it; a jump of the playhead starts it afresh.

/// a strand: a chain hung from a bone
struct Strand {
    pts: Vec<V3>,
    prev: Vec<V3>,
    /// its rest shape in the bone's frame (point 0 is where it's fixed)
    rest: Vec<V3>,
    bone: usize,
    seg: f32,
    /// how strongly each point keeps its rest shape (falling off toward the tip)
    hold: f32,
    /// thickness at the root and the tip (and flattening: a ribbon), colour, material (draw mode)
    w0: f32,
    w1: f32,
    flat: f32,
    col: V3,
    mode: f32,
}

/// a sheet: a grid of points (`w` across, `h` down), its top row sewn to a bone
struct Sheet {
    w: usize,
    h: usize,
    pts: Vec<V3>,
    prev: Vec<V3>,
    rest: Vec<V3>,
    bone: usize,
    /// the links: (a, b, length)
    links: Vec<(usize, usize, f32)>,
    /// whether the first and last columns join (a ring round the waist)
    ring: bool,
    /// whether this sheet is a draped hoodie hood (sewn to the collar, resting over the upper back)
    hood: bool,
    col: V3,
    mat: f32,
}

/// One fighter's simulated cloth and hair.
#[derive(Default)]
pub struct Cloth {
    key: u64,
    strands: Vec<Strand>,
    sheets: Vec<Sheet>,
    /// where the fighter was last frame (a jump: start afresh)
    last_root: Option<V3>,
    fresh: bool,
    /// how much bigger the head is than the procedural one the roots were placed on (MakeHuman's
    /// skull: see BodyFit's head; none: 0, as 1)
    head: V3,
    /// the waist the gi skirt / suit tails were fitted to (see BodyFit's waist: [wc, wr, wz])
    waist: [f32; 3],
}

/// A body part the cloth can't pass into: a capsule from a to b, radius r (a sphere: a == b).
struct Collider {
    a: V3,
    b: V3,
    r: f32,
}

fn add3(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale3(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

impl Collider {
    fn push(&self, p: V3) -> V3 {
        let ab = sub(self.b, self.a);
        let l2 = dot3(ab, ab);
        let t = if l2 < 1e-9 { 0.0 } else { (dot3(sub(p, self.a), ab) / l2).clamp(0.0, 1.0) };
        let c = add3(self.a, scale3(ab, t));
        let d = sub(p, c);
        let dl = len3(d);
        if dl < self.r && dl > 1e-6 {
            add3(c, scale3(d, self.r / dl))
        } else {
            p
        }
    }
}

/// A chain hanging from `root` (in the bone's frame), `n` links of `seg` leaving in direction `dir`
/// and curving down under gravity at rest.
fn strand(bone: usize, root: V3, dir: V3, n: usize, seg: f32, hold: f32, (w0, w1, flat): (f32, f32, f32), col: V3, mode: f32) -> Strand {
    let mut rest = vec![root];
    let mut d = norm(dir);
    for _ in 0..n {
        let last = *rest.last().unwrap();
        rest.push(add3(last, scale3(d, seg)));
        // (bending down a little each link)
        d = norm(add3(d, [0.0, -0.35, 0.0]));
    }
    Strand { pts: Vec::new(), prev: Vec::new(), rest, bone, seg, hold, w0, w1, flat, col, mode }
}

/// A sheet hanging from an arc round the bone: `w` points across from angle a0 to a1 on an ellipse
/// (radii rx, rz) at height y, `h` rows of `drop` down, flaring out by `flare` a row.
#[allow(clippy::too_many_arguments)]
fn sheet(bone: usize, y: f32, (rx, rz): (f32, f32), (a0, a1): (f32, f32), w: usize, h: usize, drop: f32, flare: f32, ring: bool, col: V3, mat: f32) -> Sheet {
    let mut rest = Vec::with_capacity(w * h);
    for row in 0..h {
        for i in 0..w {
            let t = if ring { i as f32 / w as f32 } else { i as f32 / (w - 1) as f32 };
            let a = a0 + (a1 - a0) * t;
            let grow = 1.0 + flare * row as f32;
            rest.push([a.cos() * rx * grow, y - drop * row as f32, a.sin() * rz * grow]);
        }
    }
    let mut links = Vec::new();
    let at = |r: usize, c: usize| r * w + c;
    let dist = |a: usize, b: usize, rest: &Vec<V3>| len3(sub(rest[a], rest[b]));
    for r in 0..h {
        for c in 0..w {
            let nc = if c + 1 < w { Some(c + 1) } else if ring { Some(0) } else { None };
            if let Some(nc) = nc {
                links.push((at(r, c), at(r, nc), dist(at(r, c), at(r, nc), &rest)));
            }
            if r + 1 < h {
                links.push((at(r, c), at(r + 1, c), dist(at(r, c), at(r + 1, c), &rest)));
                if let Some(nc) = nc {
                    // (shear: it keeps its weave square)
                    links.push((at(r, c), at(r + 1, nc), dist(at(r, c), at(r + 1, nc), &rest)));
                }
            }
            if r + 2 < h {
                // (bending: it resists folding sharply)
                links.push((at(r, c), at(r + 2, c), dist(at(r, c), at(r + 2, c), &rest)));
            }
        }
    }
    Sheet { w, h, pts: Vec::new(), prev: Vec::new(), rest, bone, links, ring, hood: false, col, mat }
}

/// A real 3D draped hoodie hood sewn around the collar (row 0 pinned to `B_TORSO`), arching softly
/// over the nape and draping down the upper back with Verlet cloth physics so it bounces, lifts,
/// and sways naturally whenever the fighter moves their upper body.
fn hood_sheet(b: f32, col: V3) -> Sheet {
    let (w, h) = (13usize, 6usize);
    let mut rest = Vec::with_capacity(w * h);
    // Angle spans around the back & sides of the neck: from front-right (+0.45π) around back (π) to front-left (+1.55π)
    let (a0, a1) = (PI * 0.45, PI * 1.55);
    for row in 0..h {
        let rf = row as f32 / (h - 1) as f32;
        // Row 0 hugs the collar seam snugly; middle rows arch outward & back over the shoulders;
        // final rows drape down the upper back and taper gently into the rounded hood pocket.
        let arch = (rf * PI).sin();
        let drop = rf.powf(1.25) * 0.235;
        let back_push = (0.045 * arch + 0.088 * rf) * b.max(0.95);
        // Width across the shoulders flares then tapers slightly toward the hood's rounded crown tip
        let z_scale = 1.0 + 0.55 * arch - 0.18 * rf * rf;
        let rx = 0.092 * b.clamp(0.9, 1.15);
        let rz = 0.098 * b.clamp(0.9, 1.15) * z_scale;
        for i in 0..w {
            let t = i as f32 / (w - 1) as f32;
            let a = a0 + (a1 - a0) * t;
            // Center of the hood back (t = 0.5, a = π) hangs slightly lower and fuller than the side edges
            let mid = (t * PI).sin();
            let px = -0.008 + a.cos() * rx - back_push * (0.35 + 0.65 * mid);
            let py = 0.662 - drop * (0.65 + 0.35 * mid) + 0.018 * arch * mid;
            let pz = a.sin() * rz;
            rest.push([px, py, pz]);
        }
    }
    let mut links = Vec::new();
    let at = |r: usize, c: usize| r * w + c;
    let dist = |a: usize, b: usize, rest: &Vec<V3>| len3(sub(rest[a], rest[b]));
    for r in 0..h {
        for c in 0..w {
            if c + 1 < w {
                links.push((at(r, c), at(r, c + 1), dist(at(r, c), at(r, c + 1), &rest)));
            }
            if r + 1 < h {
                links.push((at(r, c), at(r + 1, c), dist(at(r, c), at(r + 1, c), &rest)));
                if c + 1 < w {
                    links.push((at(r, c), at(r + 1, c + 1), dist(at(r, c), at(r + 1, c + 1), &rest)));
                    links.push((at(r, c + 1), at(r + 1, c), dist(at(r, c + 1), at(r + 1, c), &rest)));
                }
            }
            if r + 2 < h {
                links.push((at(r, c), at(r + 2, c), dist(at(r, c), at(r + 2, c), &rest)));
            }
        }
    }
    Sheet { w, h, pts: Vec::new(), prev: Vec::new(), rest, bone: B_TORSO, links, ring: false, hood: true, col, mat: M_KNIT }
}

/// What a look has that hangs and swings.
fn cloth_for(look: &Look) -> Cloth {
    let mut c = Cloth { key: look_key(look), ..Default::default() };
    if look.robot || look.elite {
        return c;
    }
    let suit = look.agent;
    let b = look.bulk;
    let outfit = if suit { 99 } else { look.outfit };
    let hd = B_HEAD;
    let style = if suit { 1 } else { look.hair_style };
    // long hair: strands from the back and sides of the scalp
    if style == 6 {
        for i in 0..13 {
            // (round the back of the head, ear to ear: the middle strand at the back (-x), the
            // last ones by the ears; never over the face)
            let a = -1.85 + i as f32 / 12.0 * 3.7;
            let root = [-0.02 - a.cos() * 0.095, 0.05 - (a.cos() * 0.5 + 0.5) * 0.02, a.sin() * 0.1];
            let out = [-a.cos() * 0.6 - 0.3, -0.8, a.sin() * 0.6];
            c.strands.push(strand(hd, root, out, 6, 0.05, 0.75, (0.05, 0.025, 0.45), look.hair, 8.0));
        }
    }
    // a ponytail from the back of the head
    if style == 2 {
        c.strands.push(strand(hd, [-0.11, 0.06, 0.0], [-0.8, -0.6, 0.0], 6, 0.05, 0.55, (0.065, 0.02, 1.0), look.hair, 8.0));
    }
    let accent = look.accent;
    // a headband's tails
    if !suit && look.headwear == 0 {
        let wide = if style == 5 { 1.38 } else { 1.0 };
        for z in [-0.03f32, 0.03] {
            c.strands.push(strand(hd, [-0.117 * wide, 0.055, z], [-0.7, -0.6, z * 4.0], 5, 0.065, 0.25, (0.05, 0.045, 0.3), accent, LIT));
        }
    }
    // a belt's knot tails, a hoodie's drawstrings (skip procedural gi belt/skirt when CC0 gi proxy is loaded)
    if matches!(outfit, 0 | 1) && !has_cc0_gi() {
        for z in [-0.045f32, 0.045] {
            c.strands.push(strand(B_TORSO, [0.16 * b, 0.06, z], [0.3, -1.0, z * 3.0], 4, 0.055, 0.35, (0.05, 0.05, 0.4), look.belt, LIT));
        }
    }
    if outfit == 3 {
        for z in [-0.04f32, 0.04] {
            c.strands.push(strand(B_TORSO, [0.155 * b, 0.6, z], [0.4, -1.0, 0.0], 3, 0.055, 0.4, (0.014, 0.014, 1.0), [0.8, 0.8, 0.78], LIT));
        }
        // Real cloth-physics hoodie hood draped from the back/side collar over the upper back
        c.sheets.push(hood_sheet(b, shade(look.top, 0.94)));
    }
    // a gi's skirt below the belt (procedural fallback only when CC0 gi proxy isn't loaded), a suit jacket's tails
    if matches!(outfit, 0 | 1) && !has_cc0_gi() {
        c.sheets.push(sheet(B_TORSO, 0.06, (0.175 * b, 0.22 * b), (0.0, PI * 2.0), 20, 6, 0.046, 0.075, true, look.gi, M_CLOTH));
    }
    if outfit == 99 {
        c.sheets.push(sheet(B_TORSO, 0.1, (0.15 * b, 0.215 * b), (PI * 0.55, PI * 1.45), 9, 4, 0.065, 0.04, false, [0.014, 0.014, 0.017], M_WOOL));
    }
    c
}

impl Cloth {
    /// Sizes what hangs from the head to the skull it's on: the roots of the hair and the headband's
    /// tails moved out from the head's middle as the skull is bigger (on it, not inside it, where a
    /// swing would bring them out through the face), and the head it can't pass into as big.
    fn fit_head(&mut self, k: V3) {
        let was = if self.head == [0.0; 3] { [1.0; 3] } else { self.head };
        if (0..3).all(|i| (was[i] - k[i]).abs() < 1e-4) {
            self.head = k;
            return;
        }
        let c = [-0.01f32, 0.03, 0.0];
        for s in self.strands.iter_mut().filter(|s| s.bone == B_HEAD) {
            for p in &mut s.rest {
                *p = [0, 1, 2].map(|i| c[i] + (p[i] - c[i]) / was[i] * k[i]);
            }
        }
        self.head = k;
        self.fresh = false;
    }

    /// Seats any waist-sewn sheet (gi skirt, suit tails) and belt tails snugly into the body's
    /// actual measured waist (`BodyFit::waist = [wc, wr, wz]`) right under the black belt so there
    /// is never a gap behind or around the waist.
    fn fit_waist(&mut self, waist: Option<[f32; 3]>) {
        let Some([wc, wr, wz]) = waist else { return };
        if (0..3).all(|i| (self.waist[i] - [wc, wr, wz][i]).abs() < 1e-4) {
            return;
        }
        let (rx, rz) = (wr * 0.94, wz * 0.94);
        for sh in self.sheets.iter_mut().filter(|s| s.bone == B_TORSO && !s.hood) {
            let (a0, a1) = if sh.ring { (0.0f32, PI * 2.0) } else { (PI * 0.55, PI * 1.45) };
            let y0 = if sh.ring { 0.048 } else { 0.1 };
            let drop = if sh.ring { 0.046 } else { 0.065 };
            let flare = if sh.ring { 0.055 } else { 0.06 };
            for row in 0..sh.h {
                for c in 0..sh.w {
                    let t = if sh.ring { c as f32 / sh.w as f32 } else { c as f32 / (sh.w - 1) as f32 };
                    let a = a0 + (a1 - a0) * t;
                    let grow = 1.0 + flare * row as f32;
                    sh.rest[row * sh.w + c] = [wc + a.cos() * rx * grow, y0 - drop * row as f32, a.sin() * rz * grow];
                }
            }
            for (a, b, l) in &mut sh.links {
                *l = len3(sub(sh.rest[*a], sh.rest[*b]));
            }
        }
        // Seat the belt knot tails directly onto the front of the belt
        for s in self.strands.iter_mut().filter(|s| s.bone == B_TORSO && s.rest[0][1] < 0.2) {
            let dx = (wc + wr + 0.01) - s.rest[0][0];
            for p in &mut s.rest {
                p[0] += dx;
            }
        }
        self.waist = [wc, wr, wz];
        self.fresh = false;
    }

    /// One frame: `bones` the fighter's bones in the world, `dt` real seconds.
    fn step(&mut self, bones: &[M4; BONES], look: &Look, dt: f32) {
        let root = world(&bones[B_HIP], [0.0; 3]);
        let jumped = self.last_root.is_none_or(|r| len3(sub(r, root)) > 0.5);
        self.last_root = Some(root);
        if jumped || !self.fresh {
            self.reset(bones);
            self.fresh = true;
            return;
        }
        let b = look.bulk;
        let at = |bone: usize, p: V3| world(&bones[bone], p);
        let hk = if self.head == [0.0; 3] { 1.0 } else { self.head.iter().cloned().fold(0f32, f32::max) };
        let colliders = [
            Collider { a: at(B_HEAD, [-0.01, 0.03, 0.0]), b: at(B_HEAD, [0.03, -0.05, 0.0]), r: 0.11 * hk },
            // (the face, kept clear: hair falling over it rests a little off it, not through it)
            Collider { a: at(B_HEAD, [0.065, 0.05, 0.0]), b: at(B_HEAD, [0.075, -0.07, 0.0]), r: 0.085 * hk },
            Collider { a: at(B_HIP, [0.0, 0.0, 0.0]), b: at(B_TORSO, [-0.01, 0.5, 0.0]), r: 0.19 * b },
            Collider { a: at(B_TORSO, [0.0, 0.58, -0.26 * b]), b: at(B_TORSO, [0.0, 0.58, 0.26 * b]), r: 0.1 * b },
            Collider { a: at(B_THIGH[0], [0.0, 0.0, 0.0]), b: at(B_THIGH[0], [0.0, -0.4, 0.0]), r: 0.13 * b },
            Collider { a: at(B_THIGH[1], [0.0, 0.0, 0.0]), b: at(B_THIGH[1], [0.0, -0.4, 0.0]), r: 0.13 * b },
            Collider { a: at(B_UPPER[0], [0.0, 0.0, 0.0]), b: at(B_UPPER[0], [0.0, -0.28, 0.0]), r: 0.08 * b },
            Collider { a: at(B_UPPER[1], [0.0, 0.0, 0.0]), b: at(B_UPPER[1], [0.0, -0.28, 0.0]), r: 0.08 * b },
        ];
        // Clothed pelvis & thigh colliders for the gi skirt / suit tails: positioned well below
        // the belt seam (y = -0.10) so row 1 drops smoothly downward from under the belt without
        // ever snagging into a horizontal shelf, while keeping full clearance over the loose gi pants.
        let skirt_colliders = [
            Collider { a: at(B_HIP, [-0.015, -0.10, -0.05 * b]), b: at(B_HIP, [-0.015, -0.10, 0.05 * b]), r: 0.128 * b },
            Collider { a: at(B_THIGH[0], [0.0, -0.06, 0.0]), b: at(B_THIGH[0], [0.0, -0.38, 0.0]), r: 0.132 * b },
            Collider { a: at(B_THIGH[1], [0.0, -0.06, 0.0]), b: at(B_THIGH[1], [0.0, -0.38, 0.0]), r: 0.132 * b },
        ];
        let dt = dt.clamp(0.0, 1.0 / 30.0);
        let steps = 2;
        let h = dt / steps as f32;
        let gravity = [0.0, -9.8 * h * h, 0.0];
        for _ in 0..steps {
            for s in &mut self.strands {
                let n = s.pts.len();
                for i in 1..n {
                    let v = scale3(sub(s.pts[i], s.prev[i]), 0.97);
                    s.prev[i] = s.pts[i];
                    s.pts[i] = add3(add3(s.pts[i], v), gravity);
                }
                for _ in 0..4 {
                    s.pts[0] = at(s.bone, s.rest[0]);
                    for i in 1..n {
                        // (the rest shape near the root, falling off to the tip)
                        let k = s.hold * (1.0 - i as f32 / n as f32).powi(2) * 0.5;
                        if k > 0.0 {
                            // (its styled shape, given up for simply hanging the further that shape
                            // has turned from down: the head thrown back, long hair falls behind it,
                            // not forward over the face, where the head's own "down" now points)
                            let root = at(s.bone, s.rest[0]);
                            let mut target = at(s.bone, s.rest[i]);
                            let off = sub(target, root);
                            let l = len3(off);
                            if l > 1e-5 {
                                let up = (0.5 + 0.5 * off[1] / l).clamp(0.0, 1.0);
                                let hang = add3(root, [0.0, -l, 0.0]);
                                target = add3(target, scale3(sub(hang, target), up * up));
                            }
                            s.pts[i] = add3(s.pts[i], scale3(sub(target, s.pts[i]), k));
                        }
                        let d = sub(s.pts[i], s.pts[i - 1]);
                        let l = len3(d).max(1e-6);
                        s.pts[i] = add3(s.pts[i - 1], scale3(d, s.seg / l));
                        for c in &colliders {
                            s.pts[i] = c.push(s.pts[i]);
                        }
                    }
                }
            }
            for sh in &mut self.sheets {
                let n = sh.pts.len();
                for i in sh.w..n {
                    let v = scale3(sub(sh.pts[i], sh.prev[i]), 0.96);
                    sh.prev[i] = sh.pts[i];
                    sh.pts[i] = add3(add3(sh.pts[i], v), gravity);
                }
                for _ in 0..5 {
                    for i in 0..sh.w {
                        sh.pts[i] = at(sh.bone, sh.rest[i]);
                    }
                    for &(a, bb, l) in &sh.links {
                        let d = sub(sh.pts[bb], sh.pts[a]);
                        let dl = len3(d).max(1e-6);
                        let fix = scale3(d, (dl - l) / dl * 0.5);
                        let (pa, pb) = (a < sh.w, bb < sh.w);
                        match (pa, pb) {
                            (true, true) => {}
                            (true, false) => sh.pts[bb] = sub(sh.pts[bb], scale3(fix, 2.0)),
                            (false, true) => sh.pts[a] = add3(sh.pts[a], scale3(fix, 2.0)),
                            _ => {
                                sh.pts[a] = add3(sh.pts[a], fix);
                                sh.pts[bb] = sub(sh.pts[bb], fix);
                            }
                        }
                    }
                    for i in sh.w..n {
                        let row = i / sh.w;
                        let target = at(sh.bone, sh.rest[i]);
                        if sh.hood {
                            // Fleece hoodie hood: keeps cozy draped cowl volume near the collar while
                            // bouncing, lifting, and swaying freely with upper-body motion!
                            let k = 0.16 / (row as f32).powf(1.35);
                            sh.pts[i] = add3(sh.pts[i], scale3(sub(target, sh.pts[i]), k));
                            // Collide with head & upper torso so the hood never clips into the neck or back
                            for c in [&colliders[0], &colliders[2], &colliders[3]] {
                                sh.pts[i] = c.push(sh.pts[i]);
                            }
                        } else {
                            // Free-flowing cloth skirt/tails: hangs naturally under world gravity &
                            // inertia over the clothed pelvis/thigh colliders (no tilted B_TORSO
                            // rest-shape pull sticking the back hem out like a shelf, and no pants poke-through)
                            for c in &skirt_colliders {
                                sh.pts[i] = c.push(sh.pts[i]);
                            }
                            if row == 1 {
                                let above_y = sh.pts[i - sh.w][1] - 0.012;
                                if sh.pts[i][1] > above_y {
                                    sh.pts[i][1] = above_y;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn reset(&mut self, bones: &[M4; BONES]) {
        for s in &mut self.strands {
            s.pts = s.rest.iter().map(|&p| world(&bones[s.bone], p)).collect();
            s.prev = s.pts.clone();
        }
        for sh in &mut self.sheets {
            sh.pts = sh.rest.iter().map(|&p| world(&bones[sh.bone], p)).collect();
            sh.prev = sh.pts.clone();
        }
    }
}

/// The world bones of a fighter (as `rig` places them, without the reflection).
fn world_bones(spot: &Spot, pose: &Pose, rig_time: f32, height: f32) -> [M4; BONES] {
    let place = spot.place();
    rig_bones(pose, rig_time, height).map(|m| mul(&place, &m))
}

/// Draws a fighter's simulated cloth: strands as tapered links (hair with the hair's shading), the
/// sheets as a mesh of their own (in the fighter's space, drawn where they stand and reflected).
fn draw_cloth(s: &mut Scene, k: usize, cloth: &Cloth, spot: &Spot, glow: f32) {
    let place = spot.place();
    let unplace = invert(&place);
    for (mirror, dim) in [(false, 1.0f32), (true, 0.55)] {
        let m = if mirror { sc(&I4, 1.0, -1.0, 1.0) } else { I4 };
        let mut pen = Pen { s: &mut *s, glow, dim };
        for st in &cloth.strands {
            let n = st.pts.len();
            for i in 1..n {
                let t = i as f32 / (n - 1) as f32;
                let w = st.w0 + (st.w1 - st.w0) * t;
                let mt = Mat { c: st.col, mode: st.mode, spec: if st.mode == 8.0 { 0.5 } else { 0.1 }, glow: 0.0 };
                link(&mut pen, &m, st.pts[i - 1], st.pts[i], w, st.flat, mt);
            }
        }
    }
    // the sheets: a mesh, its normals from its neighbours
    let (verts, idx) = &mut s.cloth[k];
    verts.clear();
    idx.clear();
    for sh in &cloth.sheets {
        let base = verts.len() as u32;
        let at = |r: usize, c: usize| r * sh.w + c;
        for r in 0..sh.h {
            for c in 0..sh.w {
                let p = sh.pts[at(r, c)];
                let left = sh.pts[at(r, if c > 0 { c - 1 } else if sh.ring { sh.w - 1 } else { c })];
                let right = sh.pts[at(r, if c + 1 < sh.w { c + 1 } else if sh.ring { 0 } else { c })];
                let up = sh.pts[at(r.saturating_sub(1), c)];
                let down = sh.pts[at((r + 1).min(sh.h - 1), c)];
                let nrm = norm(cross(sub(right, left), sub(down, up)));
                let lp = world(&unplace, p);
                // (the normal into the fighter's space too: turned back, and flipped if they are)
                let u = &unplace;
                let ln = norm([u[0] * nrm[0] + u[4] * nrm[1] + u[8] * nrm[2], u[1] * nrm[0] + u[5] * nrm[1] + u[9] * nrm[2], u[2] * nrm[0] + u[6] * nrm[1] + u[10] * nrm[2]]);
                verts.push(SkinVert { pos: lp, nor: ln, col: [sh.col[0], sh.col[1], sh.col[2], sh.mat], bones: [IDENTITY_BONE as f32, 0.0, 0.0, 0.0], weights: [1.0, 0.0, 0.0, 0.0], corr: NO_CORR, fold: NO_FOLD, hair: NO_HAIR });
            }
        }
        let cols = if sh.ring { sh.w } else { sh.w - 1 };
        for r in 0..sh.h - 1 {
            for c in 0..cols {
                let c2 = (c + 1) % sh.w;
                let (a, b, cc, d) = (at(r, c), at(r, c2), at(r + 1, c2), at(r + 1, c));
                idx.extend([a, b, cc, a, cc, d].map(|v| base + v as u32));
            }
        }
    }
    if !idx.is_empty() {
        for mirror in [false, true] {
            let m = if mirror { mul(&sc(&I4, 1.0, -1.0, 1.0), &place) } else { place };
            let dim = if mirror { 0.55 } else { 1.0 };
            s.skins.push((MAX_FIGHTERS + k, Part { m, color: [dim, dim, dim, 1.0], p: [glow, 0.0, 0.0, 0.0] }));
        }
    }
}

/// A link of a strand: a tube from a to b, `w` across (flattened sideways by `flat`: a ribbon).
fn link(p: &mut Pen, m: &M4, a: V3, b: V3, w: f32, flat: f32, mt: Mat) {
    let d = sub(b, a);
    let len = len3(d).max(1e-4);
    let yaw = (-d[2]).atan2(d[0]);
    let pitch = (d[0] * d[0] + d[2] * d[2]).sqrt().atan2(d[1]);
    let f = rz(&ry(&tr(m, (a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0), yaw), -pitch);
    p.put(SPHERE, &f, [0.0; 3], [w * flat.max(0.2), len * 1.35, w], mt);
}
