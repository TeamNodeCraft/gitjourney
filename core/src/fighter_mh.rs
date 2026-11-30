// ------------------------------------------------------------ MakeHuman's body
//
// (included into fighter.rs, after fighter_body.rs: it shares the rig, the looks and the bodies)
//
// A human fighter's skin can be MakeHuman's body (its base mesh, skeleton weights and macro
// targets, CC0: scripts/bake_makehuman.py bakes them into www/fighter-body.bin, which the page
// hands over with `set_human_base`). Until it's there (or natively, without it), the body is the
// procedural one (fighter_body.rs).
//
// Each body is made at run time from MakeHuman's macro sliders, as MakeHuman's own modifiers mix
// its targets (`BodyShape`, `mh_mix`): gender, age (young adult to old), muscle, weight, height and
// the ethnic mix. Every fighter has theirs in their look (`look_for`: one gender for everyone, towards
// male, so no one's gender is guessed from their name; their own muscle, weight and height), and
// the page can set anyone's (`Game::set_body_shape`). Then it's fitted onto the fighter's rig, which the poses, the
// IK, the knockdowns and the rigid parts (fists and gloves, shoes, headwear, glasses, eyes) are
// all made for: every one of MakeHuman's bones is folded onto one of the rig's 13 (when baked),
// and each of the rig's bones takes its stretch of MakeHuman's body to where that bone is: a limb
// rotated onto the rig's limb and stretched to its length (its girth scaled with the body), the
// hips placed on the rig's hips, the chest widened up to the rig's broad shoulders, the head
// placed by its eyes. Each vertex follows its bones' fits by its weights, so the body comes out
// in the rig's bind pose, standing straight, arms down, ready to skin. Over it go the clothes and
// the hair, as before (fighter_body.rs's garments; the hair a surface of its own over the scalp).

/// MakeHuman's body, baked (see scripts/bake_makehuman.py for the format): its base shape, and each
/// of its macro targets.
struct MhBody {
    verts: Vec<V3>,
    bones: Vec<[u8; 4]>,
    weights: Vec<[u8; 4]>,
    marks: Vec<u8>,
    tris: Vec<[u16; 3]>,
    /// the joints (see MH_JOINTS), in the base shape
    joints: Vec<V3>,
    targets: Vec<MhTarget>,
    /// vertex deltas in MakeHuman space from curled fist -> open splayed palm facing forward
    /// (driven on the GPU by corrective driver 8 during Force Push / Special / Super blasts)
    open_hand_deltas: Vec<(u16, V3)>,
}

/// One of MakeHuman's targets: the vertices it moves and how far, and how far it moves each joint.
struct MhTarget {
    name: String,
    moves: Vec<(u16, V3)>,
    joints: Vec<V3>,
}

/// A body, as MakeHuman's macro sliders make it: age in years (25, MakeHuman's young adult, to 90,
/// its old one), and the rest 0..1: gender (0 female, 1 male), muscle and weight (0.5 average), height (0.5 average; the fit to the rig keeps the fighter's own height,
/// so it's the body's proportions), and the ethnic mix (African, Asian, Caucasian: their shares,
/// in any proportion; MakeHuman's own default is a third each).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyShape {
    pub age: f32,
    pub gender: f32,
    pub muscle: f32,
    pub weight: f32,
    pub height: f32,
    pub african: f32,
    pub asian: f32,
    pub caucasian: f32,
}

impl Default for BodyShape {
    fn default() -> Self {
        BodyShape { age: 25.0, gender: 0.5, muscle: 0.5, weight: 0.5, height: 0.5, african: 1.0 / 3.0, asian: 1.0 / 3.0, caucasian: 1.0 / 3.0 }
    }
}

// the joints, in the baked order
const MJ_HIP: [usize; 2] = [0, 8];
const MJ_KNEE: [usize; 2] = [1, 9];
const MJ_ANKLE: [usize; 2] = [2, 10];
const MJ_BALL: [usize; 2] = [3, 11];
const MJ_SHOULDER: [usize; 2] = [4, 12];
const MJ_ELBOW: [usize; 2] = [5, 13];
const MJ_WRIST: [usize; 2] = [6, 14];
const MJ_EYE: [usize; 2] = [7, 15];
const MJ_NECK: usize = 16;
const MJ_HEAD: usize = 17;
const MJ_CROWN: usize = 18;
const MJ_WAIST: usize = 19;
const MH_JOINTS: usize = 21;

thread_local! {
    static MH_BODY: std::cell::RefCell<Option<std::rc::Rc<MhBody>>> = const { std::cell::RefCell::new(None) };
}

/// Hands over MakeHuman's baked body (www/fighter-body.bin): human fighters are made from it from
/// now on. A file that isn't one is refused, and the bodies stay procedural.
pub fn set_human_base(bytes: &[u8]) -> Result<(), String> {
    let body = parse_mh(bytes)?;
    MH_BODY.with(|b| *b.borrow_mut() = Some(std::rc::Rc::new(body)));
    Ok(())
}

/// Whether MakeHuman's body is here (the bodies are made from it).
pub fn has_human_base() -> bool {
    MH_BODY.with(|b| b.borrow().is_some())
}

struct RawBone {
    name: String,
    head: V3,
    tail: V3,
}

fn rodrigues(p: V3, origin: V3, axis: V3, angle: f32) -> V3 {
    let v = sub(p, origin);
    let (c, s) = (angle.cos(), angle.sin());
    let kv = cross(axis, v);
    let kd = dot3(axis, v);
    add3(origin, add3(add3(mul3(v, c), mul3(kv, s)), mul3(axis, kd * (1.0 - c))))
}

/// Curls MakeHuman's raw open hands into anatomical fists in Rust using the raw MakeHuman
/// finger bones and per-vertex weights.
fn mh_make_fists(verts: &mut [V3], raw_bones: &[RawBone], raw_bi: &[[u8; 4]], raw_bw: &[[u8; 4]]) {
    let by_name = |name: &str| -> Option<usize> { raw_bones.iter().position(|b| b.name == name) };
    let head = |name: &str| -> V3 { by_name(name).map_or([0.0; 3], |i| raw_bones[i].head) };
    let tail = |name: &str| -> V3 { by_name(name).map_or([0.0; 3], |i| raw_bones[i].tail) };
    type Turn = (V3, V3, f32);
    let mut bone_turns: Vec<Option<Vec<Turn>>> = vec![None; raw_bones.len()];

    for side in ['L', 'R'] {
        let wrist = head(&format!("wrist.{side}"));
        let along = norm(sub(head(&format!("finger3-1.{side}")), wrist));
        let across = norm(sub(head(&format!("finger5-1.{side}")), head(&format!("finger2-1.{side}"))));
        let mut n = norm(cross(along, across));
        let thumb = sub(tail(&format!("finger1-3.{side}")), wrist);
        if dot3(thumb, n) < 0.0 {
            n = mul3(n, -1.0);
        }
        let mut bends: HashMap<String, Vec<Turn>> = HashMap::new();
        for f in 2..=5 {
            let mut prev: Vec<Turn> = Vec::new();
            for (seg, ang) in [(1, 1.4f32), (2, 1.65), (3, 1.05)] {
                let bname = format!("finger{f}-{seg}.{side}");
                let (h, t) = (head(&bname), tail(&bname));
                let d = norm(sub(t, h));
                let axis = norm(cross(d, n));
                let mut turns = vec![(h, axis, ang)];
                turns.extend_from_slice(&prev);
                bends.insert(bname, turns.clone());
                prev = turns;
            }
        }
        let moved_by = |bname: &str, mut q: V3| -> V3 {
            if let Some(ts) = bends.get(bname) {
                for &(o, axis, ang) in ts {
                    q = rodrigues(q, o, axis, ang);
                }
            }
            q
        };
        let pip0 = moved_by(&format!("finger2-1.{side}"), head(&format!("finger2-2.{side}")));
        let pip1 = moved_by(&format!("finger3-1.{side}"), head(&format!("finger3-2.{side}")));
        let dip0 = moved_by(&format!("finger2-2.{side}"), head(&format!("finger2-3.{side}")));
        let dip1 = moved_by(&format!("finger3-2.{side}"), head(&format!("finger3-3.{side}")));
        let knuckle = mid3(head(&format!("finger2-1.{side}")), head(&format!("finger3-1.{side}")));
        let front = mul3(add3(add3(pip0, pip1), add3(dip0, dip1)), 0.25);
        let out = norm(sub(front, knuckle));
        let target = add3(front, mul3(out, 0.12));
        let root = head(&format!("finger1-1.{side}"));
        let u = norm(sub(tail(&format!("finger1-3.{side}")), root));
        let v = norm(sub(target, root));
        let aim_axis = norm(cross(u, v));
        let aim_ang = dot3(u, v).clamp(-1.0, 1.0).acos();
        let aim = (root, aim_axis, aim_ang);
        let inward = rodrigues(sub(knuckle, out), root, aim_axis, -aim_ang);
        let mut prev = vec![aim];
        bends.insert(format!("finger1-1.{side}"), prev.clone());
        for (seg, ang) in [(2, 0.35f32), (3, 0.45)] {
            let bname = format!("finger1-{seg}.{side}");
            let (h, t) = (head(&bname), tail(&bname));
            let d = norm(sub(t, h));
            let c = norm(sub(inward, h));
            let mut turns = vec![(h, norm(cross(d, c)), ang)];
            turns.extend_from_slice(&prev);
            bends.insert(bname, turns.clone());
            prev = turns;
        }
        for (bname, turns) in bends {
            if let Some(bi) = by_name(&bname) {
                bone_turns[bi] = Some(turns);
            }
        }
    }

    for (i, p0) in verts.iter_mut().enumerate() {
        let mut delta = [0.0f32; 3];
        let mut any = false;
        for k in 0..4 {
            let w = raw_bw[i][k] as f32 / 255.0;
            if w <= 0.0 {
                continue;
            }
            if let Some(turns) = &bone_turns[raw_bi[i][k] as usize] {
                let mut q = *p0;
                for &(o, axis, ang) in turns {
                    q = rodrigues(q, o, axis, ang);
                }
                delta = add3(delta, mul3(sub(q, *p0), w));
                any = true;
            }
        }
        if any {
            *p0 = add3(*p0, delta);
        }
    }
}

/// Poses MakeHuman's raw open hands with wrists cocked back (~68° extension) so the open palms
/// face straight forward toward the opponent when arms are thrust out (Force Push / energy blasts).
fn mh_open_palms(verts: &mut [V3], raw_bones: &[RawBone], raw_bi: &[[u8; 4]], raw_bw: &[[u8; 4]]) {
    let by_name = |name: &str| -> Option<usize> { raw_bones.iter().position(|b| b.name == name) };
    let head = |name: &str| -> V3 { by_name(name).map_or([0.0; 3], |i| raw_bones[i].head) };
    let tail = |name: &str| -> V3 { by_name(name).map_or([0.0; 3], |i| raw_bones[i].tail) };
    let mut wrist_rot: Vec<Option<(V3, V3, f32)>> = vec![None; raw_bones.len()];

    for side in ['L', 'R'] {
        let wrist = head(&format!("wrist.{side}"));
        let along = norm(sub(head(&format!("finger3-1.{side}")), wrist));
        let across = norm(sub(head(&format!("finger5-1.{side}")), head(&format!("finger2-1.{side}"))));
        let mut palm_n = norm(cross(along, across));
        let thumb = sub(tail(&format!("finger1-3.{side}")), wrist);
        if dot3(thumb, palm_n) < 0.0 {
            palm_n = mul3(palm_n, -1.0);
        }
        // Wrist extension axis: rotating by -1.18 rad bends the back of the hand back toward the
        // forearm so the open palm faces forward along the thrust direction!
        let ext_axis = norm(cross(along, palm_n));
        let rot = (wrist, ext_axis, -1.18f32);
        for (bi, rb) in raw_bones.iter().enumerate() {
            let matches_side = rb.name.ends_with(&format!(".{side}"));
            let base = rb.name.split('.').next().unwrap_or("");
            if matches_side && (base.starts_with("wrist") || base.starts_with("metacarpal") || base.starts_with("finger")) {
                wrist_rot[bi] = Some(rot);
            }
        }
    }

    for (i, p0) in verts.iter_mut().enumerate() {
        let mut delta = [0.0f32; 3];
        let mut any = false;
        for k in 0..4 {
            let w = raw_bw[i][k] as f32 / 255.0;
            if w <= 0.0 {
                continue;
            }
            if let Some((o, axis, ang)) = wrist_rot[raw_bi[i][k] as usize] {
                let q = rodrigues(*p0, o, axis, ang);
                delta = add3(delta, mul3(sub(q, *p0), w));
                any = true;
            }
        }
        if any {
            *p0 = add3(*p0, delta);
        }
    }
}

/// Maps one raw MakeHuman bone name to our 22-bone fighter rig.
fn mh_fold_bone(bone: &str) -> [(usize, f32); 2] {
    let side = if bone.ends_with(".L") { 0 } else { 1 };
    let name = bone.split('.').next().unwrap_or(bone);
    if matches!(bone, "root" | "spine05") || name == "pelvis" {
        return [(B_HIP, 1.0), (0, 0.0)];
    }
    if bone == "spine04" {
        return [(B_HIP, 0.5), (B_TORSO, 0.5)];
    }
    if name == "clavicle" {
        return [(B_CLAV[side], 1.0), (0, 0.0)];
    }
    if name == "shoulder01" {
        return [(B_SCAP[side], 1.0), (0, 0.0)];
    }
    if matches!(bone, "spine03" | "spine02" | "spine01" | "neck01") || name == "breast" {
        return [(B_TORSO, 1.0), (0, 0.0)];
    }
    if bone == "neck02" {
        return [(B_TORSO, 0.5), (B_HEAD, 0.5)];
    }
    if name.starts_with("upperleg") {
        return [(B_THIGH[side], 1.0), (0, 0.0)];
    }
    if name.starts_with("lowerleg") {
        return [(B_SHIN[side], 1.0), (0, 0.0)];
    }
    if name.starts_with("foot") || name.starts_with("toe") {
        return [(B_FOOT[side], 1.0), (0, 0.0)];
    }
    if name.starts_with("upperarm") {
        return [(B_UPPER[side], 1.0), (0, 0.0)];
    }
    if name.starts_with("lowerarm") || name.starts_with("wrist") || name.starts_with("metacarpal") || name.starts_with("finger") {
        return [(B_FORE[side], 1.0), (0, 0.0)];
    }
    if matches!(name, "jaw" | "special04" | "oris01" | "oris02") || name.starts_with("tongue") || name.starts_with("oris07") || name.starts_with("oris06") {
        return [(B_JAW, 1.0), (0, 0.0)];
    }
    if name.starts_with("risorius") || name.starts_with("oris03") || name.starts_with("oris04") || name.starts_with("levator05") {
        return [(B_MOUTH[side], 1.0), (0, 0.0)];
    }
    if name.starts_with("oculi") {
        return [(B_BROW[side], 1.0), (0, 0.0)];
    }
    [(B_HEAD, 1.0), (0, 0.0)]
}

/// Folds raw MakeHuman per-vertex bone weights onto our 22-bone fighter rig in Rust, with smooth
/// armpit graduation, Laplacian shoulder transition smoothing, and precise lip/hand marks.
fn mh_fold_weights(
    verts: &[V3],
    tris: &[[u16; 3]],
    joints: &[V3],
    raw_bones: &[RawBone],
    raw_bi: &[[u8; 4]],
    raw_bw: &[[u8; 4]],
) -> (Vec<[u8; 4]>, Vec<[u8; 4]>, Vec<u8>) {
    let nv = verts.len();
    let fold_map: Vec<[(usize, f32); 2]> = raw_bones.iter().map(|b| mh_fold_bone(&b.name)).collect();
    let is_hand: Vec<bool> = raw_bones
        .iter()
        .map(|b| {
            let n = b.name.split('.').next().unwrap_or("");
            n.starts_with("wrist") || n.starts_with("metacarpal") || n.starts_with("finger")
        })
        .collect();
    let is_lip: Vec<bool> = raw_bones.iter().map(|b| matches!(b.name.as_str(), "oris01" | "oris05")).collect();

    let mut folded: Vec<[f32; BONES]> = vec![[0.0; BONES]; nv];
    let mut marks = vec![0u8; nv];
    let ghs = [joints[MJ_SHOULDER[0]], joints[MJ_SHOULDER[1]]];

    for i in 0..nv {
        let mut hw = 0.0f32;
        let mut lw = 0.0f32;
        for k in 0..4 {
            let w = raw_bw[i][k] as f32 / 255.0;
            if w <= 0.0 {
                continue;
            }
            let rb = raw_bi[i][k] as usize;
            for (b, share) in fold_map[rb] {
                if share > 0.0 {
                    folded[i][b] += w * share;
                }
            }
            if is_hand[rb] {
                hw += w;
            }
            if is_lip[rb] {
                lw += w;
            }
        }
        // Only mark strict inner vermilion lips (> 0.78) so we never paint a wide lipstick ring
        marks[i] = (if lw > 0.78 { 1 } else { 0 }) | (if hw > 0.5 { 2 } else { 0 });

        // Keep B_SCAP strictly on the upper shoulder/scapula cap (above gh[1] - 0.12):
        // lower armpit/lat vertices below the shoulder joint must follow B_TORSO so raising the
        // arm overhead never swings the lower ribcage/armpit wall outward like a bat-wing!
        let p = verts[i];
        for side in 0..2 {
            let gh = ghs[side];
            let w_sc = folded[i][B_SCAP[side]];
            if w_sc > 0.0 {
                if p[1] < gh[1] - 0.12 {
                    let drop = ((gh[1] - 0.12 - p[1]) / 0.35).clamp(0.0, 1.0);
                    folded[i][B_SCAP[side]] = w_sc * (1.0 - drop);
                    folded[i][B_TORSO] += w_sc * drop;
                }
                let w_rem = folded[i][B_SCAP[side]];
                if w_rem > 0.0 && p[2] > gh[2] + 0.15 {
                    let front = ((p[2] - gh[2] - 0.15) / 0.3).clamp(0.0, 1.0);
                    folded[i][B_SCAP[side]] = w_rem * (1.0 - front);
                    folded[i][B_CLAV[side]] += w_rem * front;
                }
            }
        }

        // Smooth B_TORSO <-> B_HEAD transition across the neck (including the back of the neck,
        // where MakeHuman's raw neck01 meets head directly with no neck02 overlap), so nodding or
        // turning the head bends the nape smoothly instead of pinching a hard seam.
        let neck_y = joints[MJ_NECK][1];
        let head_y = joints[MJ_HEAD][1];
        if p[1] >= neck_y - 0.1 && p[1] <= head_y + 0.25 {
            let w_th = folded[i][B_TORSO] + folded[i][B_HEAD];
            if w_th > 0.5 {
                let u = ((p[1] - neck_y) / (head_y - neck_y).max(0.2)).clamp(0.0, 1.0);
                let hb = ease(u);
                folded[i][B_HEAD] = w_th * hb;
                folded[i][B_TORSO] = w_th * (1.0 - hb);
            }
        }

        // Gentle graduation for torso-wall vertices well below the shoulder socket (keeping
        // MakeHuman's native A-pose armpit weights intact right around the glenohumeral joint!)
        for side in 0..2 {
            let gh = ghs[side];
            let w_up = folded[i][B_UPPER[side]];
            if w_up <= 0.0 {
                continue;
            }
            let inward = if side == 0 { gh[0] - p[0] } else { p[0] - gh[0] };
            let below = gh[1] - p[1];
            if below > 0.25 && inward > 0.0 {
                let t_in = (inward / 0.5).clamp(0.0, 1.0);
                let t_dn = ((below - 0.25) / 0.45).clamp(0.0, 1.0);
                let moved = w_up * (t_in * t_dn).clamp(0.0, 1.0);
                folded[i][B_UPPER[side]] = w_up - moved;
                folded[i][B_TORSO] += moved;
            }
        }
    }

    // 1 light Laplacian weight-smoothing pass strictly within 0.65 dm of the shoulder joint
    // (enough to prevent sharp single-ring creases without smearing B_UPPER down onto the ribcage).
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); nv];
    for t in tris {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            adj[a as usize].push(b as usize);
            adj[b as usize].push(a as usize);
        }
    }
    let is_sh_bone = |b: usize| b == B_TORSO || B_CLAV.contains(&b) || B_SCAP.contains(&b) || B_UPPER.contains(&b);
    let transition: Vec<usize> = (0..nv)
        .filter(|&i| {
            let near_gh = (0..2).any(|s| len3(sub(verts[i], ghs[s])) < 0.72);
            let has_up = folded[i][B_UPPER[0]] > 0.02 || folded[i][B_UPPER[1]] > 0.02;
            let has_tr = folded[i][B_TORSO] > 0.02
                || folded[i][B_CLAV[0]] > 0.02
                || folded[i][B_CLAV[1]] > 0.02
                || folded[i][B_SCAP[0]] > 0.02
                || folded[i][B_SCAP[1]] > 0.02;
            near_gh && has_up && has_tr
        })
        .collect();
    {
        let snap = folded.clone();
        for &i in &transition {
            if adj[i].is_empty() {
                continue;
            }
            if adj[i].iter().any(|&nb| (0..BONES).any(|b| !is_sh_bone(b) && snap[nb][b] > 0.05)) {
                continue;
            }
            let inv_n = 0.25 / adj[i].len() as f32;
            let mut acc = [0.0f32; BONES];
            for b in 0..BONES {
                acc[b] = snap[i][b] * 0.75;
            }
            for &nb in &adj[i] {
                for b in 0..BONES {
                    acc[b] += snap[nb][b] * inv_n;
                }
            }
            folded[i] = acc;
        }
    }

    // Quantize top-4 bones per vertex summing to 255
    let mut bones_out = Vec::with_capacity(nv);
    let mut weights_out = Vec::with_capacity(nv);
    for f in &folded {
        let mut pairs: Vec<(usize, f32)> = f.iter().enumerate().filter(|(_, &w)| w > 1e-5).map(|(b, &w)| (b, w)).collect();
        pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
        pairs.truncate(4);
        if pairs.is_empty() {
            pairs.push((B_HIP, 1.0));
        }
        let total: f32 = pairs.iter().map(|(_, w)| *w).sum::<f32>().max(1e-6);
        let mut bs = [0u8; 4];
        let mut ws = [0u8; 4];
        let mut sum = 0i32;
        for (k, &(b, w)) in pairs.iter().enumerate() {
            bs[k] = b as u8;
            let q = (255.0 * w / total).round() as i32;
            ws[k] = q.clamp(0, 255) as u8;
            sum += ws[k] as i32;
        }
        ws[0] = (ws[0] as i32 + (255 - sum)).clamp(0, 255) as u8;
        bones_out.push(bs);
        weights_out.push(ws);
    }
    (bones_out, weights_out, marks)
}

fn parse_mh(b: &[u8]) -> Result<MhBody, String> {
    let mut at = 0usize;
    let mut take = |n: usize| -> Result<&[u8], String> {
        let s = b.get(at..at + n).ok_or("the body file ends too soon")?;
        at += n;
        Ok(s)
    };
    if take(4)? != b"GJMH" {
        return Err("not a gitFighter body file".into());
    }
    let mut u32s = [0u32; 5];
    for v in &mut u32s {
        *v = u32::from_le_bytes(take(4)?.try_into().unwrap());
    }
    let [version, nv, nt, ntargets, nj] = u32s.map(|v| v as usize);
    if !matches!(version, 2 | 3) || nj != MH_JOINTS || nv == 0 || nv > 65535 {
        return Err(format!("an unexpected body file (version {version}, {nv} vertices, {nj} joints)"));
    }
    let f32s = |s: &[u8]| -> Vec<f32> { s.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    let v3s = |f: Vec<f32>| -> Vec<V3> { f.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect() };

    let (mut verts, bones, weights, marks, tris, joints, open_hand_deltas) = if version == 3 {
        let nbones = u32::from_le_bytes(take(4)?.try_into().unwrap()) as usize;
        let mut verts = v3s(f32s(take(nv * 12)?));
        let mut raw_bones = Vec::with_capacity(nbones);
        for _ in 0..nbones {
            let len = take(1)?[0] as usize;
            let name = String::from_utf8_lossy(take(len)?).into_owned();
            let ht = f32s(take(24)?);
            raw_bones.push(RawBone { name, head: [ht[0], ht[1], ht[2]], tail: [ht[3], ht[4], ht[5]] });
        }
        let bw = take(nv * 8)?;
        let raw_bi: Vec<[u8; 4]> = bw.chunks_exact(8).map(|c| [c[0], c[1], c[2], c[3]]).collect();
        let raw_bw: Vec<[u8; 4]> = bw.chunks_exact(8).map(|c| [c[4], c[5], c[6], c[7]]).collect();
        if raw_bi.iter().flatten().any(|&x| x as usize >= nbones) {
            return Err("a vertex follows a MakeHuman bone that isn't there".into());
        }
        let tris: Vec<[u16; 3]> = take(nt * 6)?.chunks_exact(6).map(|c| [0, 1, 2].map(|k| u16::from_le_bytes([c[k * 2], c[k * 2 + 1]]))).collect();
        if tris.iter().flatten().any(|&i| i as usize >= nv) {
            return Err("a triangle with a corner that isn't there".into());
        }
        let joints = v3s(f32s(take(nj * 12)?));
        // Compute open palm-forward pose BEFORE curling into fists so GPU driver 8 can smoothly
        // open the hands during Force Push / Special / Super blasts!
        let mut open_verts = verts.clone();
        mh_open_palms(&mut open_verts, &raw_bones, &raw_bi, &raw_bw);
        mh_make_fists(&mut verts, &raw_bones, &raw_bi, &raw_bw);
        let (bones, weights, marks) = mh_fold_weights(&verts, &tris, &joints, &raw_bones, &raw_bi, &raw_bw);
        let open_hand_deltas: Vec<(u16, V3)> = (0..nv)
            .filter(|&i| marks[i] & 2 != 0)
            .filter_map(|i| {
                let d = sub(open_verts[i], verts[i]);
                if dot3(d, d) > 1e-8 { Some((i as u16, d)) } else { None }
            })
            .collect();
        (verts, bones, weights, marks, tris, joints, open_hand_deltas)
    } else {
        let verts = v3s(f32s(take(nv * 12)?));
        let bw = take(nv * 8)?;
        let bones = bw.chunks_exact(8).map(|c| [c[0], c[1], c[2], c[3]]).collect::<Vec<_>>();
        let weights = bw.chunks_exact(8).map(|c| [c[4], c[5], c[6], c[7]]).collect::<Vec<_>>();
        if bones.iter().flatten().any(|&x| x as usize >= BONES) {
            return Err("a vertex follows a bone the rig hasn't".into());
        }
        let marks = take(nv)?.to_vec();
        let tris: Vec<[u16; 3]> = take(nt * 6)?.chunks_exact(6).map(|c| [0, 1, 2].map(|k| u16::from_le_bytes([c[k * 2], c[k * 2 + 1]]))).collect();
        if tris.iter().flatten().any(|&i| i as usize >= nv) {
            return Err("a triangle with a corner that isn't there".into());
        }
        let joints = v3s(f32s(take(nj * 12)?));
        (verts, bones, weights, marks, tris, joints, Vec::new())
    };
    let _ = &mut verts;
    let mut targets = Vec::with_capacity(ntargets);
    for _ in 0..ntargets {
        let len = take(1)?[0] as usize;
        let name = String::from_utf8_lossy(take(len)?).into_owned();
        let n = u32::from_le_bytes(take(4)?.try_into().unwrap()) as usize;
        // (varints: the step to the next vertex moved, then the move, zigzagged, in 1/400 dm)
        let mut varint = || -> Result<u32, String> {
            let mut v = 0u32;
            for shift in (0..35).step_by(7) {
                let b = take(1)?[0];
                v |= ((b & 0x7F) as u32) << shift;
                if b & 0x80 == 0 {
                    return Ok(v);
                }
            }
            Err("a number too long in the body file".into())
        };
        let mut moves = Vec::with_capacity(n);
        let mut last: i64 = -1;
        for _ in 0..n {
            last += varint()? as i64 + 1;
            if last as usize >= nv {
                return Err(format!("target {name} moves a vertex that isn't there"));
            }
            let mut d = [0f32; 3];
            for c in &mut d {
                let z = varint()?;
                *c = (if z & 1 == 0 { (z >> 1) as i32 } else { -(((z + 1) >> 1) as i32) }) as f32 / 400.0;
            }
            moves.push((last as u16, d));
        }
        let joints = v3s(f32s(take(nj * 12)?));
        targets.push(MhTarget { name, moves, joints });
    }
    Ok(MhBody { verts, bones, weights, marks, tris, joints, targets, open_hand_deltas })
}

/// How much of each of MakeHuman's targets a body takes, as MakeHuman's macro modifiers mix them:
/// each slider's share between its ends (gender: female and male; age: young, 25, and old, 90;
/// muscle and weight: min, average and max, the average halfway; height: min and max either side
/// of average), and a target the product of its sliders' shares:
/// `universal-{gender}-{age}-{muscle}-{weight}` (young, average and average is the base itself),
/// `{ethnic}-{gender}-{age}` (by the ethnic mix, its shares adding up to 1), and
/// `{gender}-{age}-{min|max}height`.
fn mh_mix(mh: &MhBody, b: &BodyShape) -> Vec<(usize, f32)> {
    let levels = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        if v < 0.5 { [1.0 - 2.0 * v, 2.0 * v, 0.0] } else { [0.0, 2.0 - 2.0 * v, 2.0 * v - 1.0] }
    };
    const LEVEL: [&str; 3] = ["min", "average", "max"];
    let g = b.gender.clamp(0.0, 1.0);
    let genders = [("female", 1.0 - g), ("male", g)];
    let a = ((b.age - 25.0) / 65.0).clamp(0.0, 1.0);
    let ages = [("young", 1.0 - a), ("old", a)];
    let (ml, wl) = (levels(b.muscle), levels(b.weight));
    let eth = [b.african.max(0.0), b.asian.max(0.0), b.caucasian.max(0.0)];
    let total: f32 = eth.iter().sum();
    let eth = if total > 0.0 { eth.map(|e| e / total) } else { [1.0 / 3.0; 3] };
    let h = b.height.clamp(0.0, 1.0);
    let heights = [("min", ((0.5 - h) * 2.0).max(0.0)), ("max", ((h - 0.5) * 2.0).max(0.0))];
    let mut want: Vec<(String, f32)> = Vec::new();
    for (gn, gw) in genders {
        for (an, aw) in ages {
            let ga = gw * aw;
            for (mi, m) in LEVEL.iter().enumerate() {
                for (wi, w) in LEVEL.iter().enumerate() {
                    want.push((format!("universal-{gn}-{an}-{m}muscle-{w}weight"), ga * ml[mi] * wl[wi]));
                }
            }
            for (e, ew) in ["african", "asian", "caucasian"].iter().zip(eth) {
                want.push((format!("{e}-{gn}-{an}"), ga * ew));
            }
            for (hn, hw) in heights {
                want.push((format!("{gn}-{an}-{hn}height"), ga * hw));
            }
        }
    }
    want.into_iter()
        .filter(|(_, w)| *w > 1e-4)
        .filter_map(|(name, w)| mh.targets.iter().position(|t| t.name == name).map(|k| (k, w)))
        .collect()
}

/// A body's joints, its targets mixed in (see `mh_mix`).
fn mh_joints(mh: &MhBody, mix: &[(usize, f32)]) -> Vec<V3> {
    let mut joints = mh.joints.clone();
    for &(k, w) in mix {
        for (j, d) in joints.iter_mut().zip(&mh.targets[k].joints) {
            *j = add3(*j, mul3(*d, w));
        }
    }
    joints
}

/// How far out someone's shoulder joints are, each side, in the rig's measure: their MakeHuman
/// body's, scaled as their body is fitted (its legs onto the rig's); 0 if their body isn't
/// MakeHuman's (a robot, or before the file's here), where the rig's own is used. The rig is
/// built to this (see SHW), so the chest isn't stretched to reach the rig's shoulders: stretched,
/// a raised arm pulls the stretched skin out flat.
pub fn body_shoulder(look: &Look) -> f32 {
    if look.robot || look.elite {
        return 0.0;
    }
    let Some(mh) = MH_BODY.with(|b| b.borrow().clone()) else { return 0.0 };
    let j = mh_joints(&mh, &mh_mix(&mh, &look.body));
    let bind = bind_pose();
    let o = |m: &M4| world(m, [0.0; 3]);
    let rig = (o(&bind[B_THIGH[0]])[1] - o(&bind[B_FOOT[0]])[1]) / ((j[MJ_HIP[0]][1] + j[MJ_HIP[1]][1]) / 2.0 - (j[MJ_ANKLE[0]][1] + j[MJ_ANKLE[1]][1]) / 2.0);
    ((j[MJ_SHOULDER[0]][0] - j[MJ_SHOULDER[1]][0]).abs() * 0.5 * rig).clamp(0.14, 0.3)
}

/// MakeHuman's axes to the rig's: its face is towards +z and its left towards +x; the rig's face
/// is towards +x, and its left (the first leg, the first arm) towards -z.
fn mh_axes(v: V3) -> V3 {
    [v[2], v[1], -v[0]]
}

fn mul3(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn mid3(a: V3, b: V3) -> V3 {
    mul3(add3(a, b), 0.5)
}

/// How one of the rig's bones takes its stretch of MakeHuman's body into the bind pose.
#[derive(Clone)]
enum Fit {
    /// a limb: from MakeHuman's joint `from` along `axis` (in the rig's axes), stretched by `along`
    /// that way and by `girth` across it, rotated by `rot` (rows) onto the rig's bone from `to`
    Limb { from: V3, axis: V3, along: f32, girth: f32, len: f32, rot: [V3; 3], to: V3 },
    /// the hips and the chest: from MakeHuman's `from` to the rig's `to`, `s` everywhere but up,
    /// `up` upward; the chest's sides widened by up to `wide` at the shoulders' height, from the
    /// waist and back to none at the neck (heights in MakeHuman's); above the shoulders it also
    /// blends smoothly (`neck_dx`, `neck_dy`) so the neck meets `Fit::Head` seamlessly at `head_y`.
    Trunk { from: V3, to: V3, s: f32, up: f32, wide: f32, waist: f32, shoulder: f32, neck: f32, head_y: f32, neck_dx: f32, neck_dy: f32 },
    /// the head: scaled by `s` from MakeHuman's `from` (between the eyes) to the rig's `to`
    Head { from: V3, to: V3, s: f32 },
}

impl Fit {
    fn apply(&self, p: V3) -> V3 {
        match self {
            &Fit::Limb { from, axis, along, girth, len, rot, to } => {
                let q = mh_axes(sub(p, from));
                let a = dot3(q, axis);
                let across = sub(q, mul3(axis, a));
                // (stretched to the rig's limb as far as its joint; past it (a fist past the wrist)
                // its own size, as the body's)
                let a = if a > len { len * along + (a - len) * girth } else { a * along };
                let q = add3(mul3(axis, a), mul3(across, girth));
                add3(to, [dot3(rot[0], q), dot3(rot[1], q), dot3(rot[2], q)])
            }
            &Fit::Trunk { from, to, s, up, wide, waist, shoulder, neck, head_y, neck_dx, neck_dy } => {
                let q = mh_axes(sub(p, from));
                let k = if p[1] < shoulder {
                    1.0 + (wide - 1.0) * ease((p[1] - waist) / (shoulder - waist))
                } else {
                    1.0 + (wide - 1.0) * (1.0 - ease((p[1] - shoulder) / (neck - shoulder)))
                };
                let nt = if p[1] > shoulder { ease(((p[1] - shoulder) / (head_y - shoulder).max(0.2)).clamp(0.0, 1.0)) } else { 0.0 };
                add3(to, [q[0] * s + neck_dx * nt, q[1] * up + neck_dy * nt, q[2] * s * k])
            }
            &Fit::Head { from, to, s } => add3(to, mul3(mh_axes(sub(p, from)), s)),
        }
    }
}

/// The rotation taking a frame along `a` (with `ref_` as near its second axis as it can be) onto
/// one along `b` (likewise): rows, for `[dot(row, q)…]`.
fn align(a: V3, b: V3, ref_: V3) -> [V3; 3] {
    let frame = |d: V3| {
        let e1 = norm(d);
        let r = if dot3(e1, ref_).abs() > 0.95 { [0.0, 1.0, 0.0] } else { ref_ };
        let e2 = norm(sub(r, mul3(e1, dot3(r, e1))));
        (e1, e2, cross(e1, e2))
    };
    let (a1, a2, a3) = frame(a);
    let (b1, b2, b3) = frame(b);
    // (R = B · Aᵀ: a's frame onto b's)
    let col = |i: usize| [a1[i], a2[i], a3[i]];
    let row = |r: usize| {
        let bt = [b1[r], b2[r], b3[r]];
        [dot3(bt, col(0)), dot3(bt, col(1)), dot3(bt, col(2))]
    };
    [row(0), row(1), row(2)]
}

/// A fighter's skin from MakeHuman's body, in the rig's bind pose: positions, normals, colours
/// (alpha: the material), bones and weights, and its triangles; and its neck's base.
fn mh_skin(mh: &MhBody, look: &Look, bind: &[M4; BONES]) -> (Vec<SkinVert>, Vec<u32>, V3) {
    // their body, from MakeHuman's sliders: its targets mixed in, the vertices and the joints
    let mix = mh_mix(mh, &look.body);
    let mut verts = mh.verts.clone();
    for &(k, w) in &mix {
        for &(i, d) in &mh.targets[k].moves {
            verts[i as usize] = add3(verts[i as usize], mul3(d, w));
        }
    }
    let joints = mh_joints(mh, &mix);
    let joint = |j: usize| joints[j];

    // the rig's joints, in the bind pose
    let o = |m: &M4| world(m, [0.0; 3]);
    let fits = {
        let hips = mid3(joint(MJ_HIP[0]), joint(MJ_HIP[1]));
        let ankles = mid3(joint(MJ_ANKLE[0]), joint(MJ_ANKLE[1]));
        let rig_hips = mid3(o(&bind[B_THIGH[0]]), o(&bind[B_THIGH[1]]));
        let rig_ankles = mid3(o(&bind[B_FOOT[0]]), o(&bind[B_FOOT[1]]));
        // (one scale for the body: its legs' length onto the rig's)
        let s = (rig_hips[1] - rig_ankles[1]) / (hips[1] - ankles[1]);
        let shoulders = mid3(joint(MJ_SHOULDER[0]), joint(MJ_SHOULDER[1]));
        let rig_shoulders = mid3(o(&bind[B_UPPER[0]]), o(&bind[B_UPPER[1]]));
        let up = (rig_shoulders[1] - rig_hips[1]) / (shoulders[1] - hips[1]);
        let half = (joint(MJ_SHOULDER[0])[0] - joint(MJ_SHOULDER[1])[0]).abs() * 0.5 * s;
        let rig_half = (o(&bind[B_UPPER[0]])[2] - o(&bind[B_UPPER[1]])[2]).abs() * 0.5;
        // (the head by its eyes, onto the rig's: as tall from them to the crown as the rig's head)
        let eyes = mid3(joint(MJ_EYE[0]), joint(MJ_EYE[1]));
        let rig_eyes = world(&bind[B_HEAD], [0.083, 0.01, 0.0]);
        let rig_crown = world(&bind[B_HEAD], [0.0, 0.14, 0.0]);
        let head = Fit::Head { from: eyes, to: rig_eyes, s: (rig_crown[1] - rig_eyes[1]) / (joint(MJ_CROWN)[1] - eyes[1]) };
        // Align Fit::Trunk's neck seamlessly with Fit::Head at MJ_HEAD so there is zero step/overhang at the back of the head!
        let mh_head_j = joint(MJ_HEAD);
        let raw_trunk = Fit::Trunk { from: hips, to: rig_hips, s, up, wide: (rig_half / half).max(1.0), waist: joint(MJ_WAIST)[1], shoulder: shoulders[1], neck: joint(MJ_NECK)[1], head_y: mh_head_j[1], neck_dx: 0.0, neck_dy: 0.0 };
        let head_at = head.apply(mh_head_j);
        let trunk_at = raw_trunk.apply(mh_head_j);
        let trunk = Fit::Trunk {
            from: hips,
            to: rig_hips,
            s,
            up,
            wide: (rig_half / half).max(1.0),
            waist: joint(MJ_WAIST)[1],
            shoulder: shoulders[1],
            neck: joint(MJ_NECK)[1],
            head_y: mh_head_j[1],
            neck_dx: head_at[0] - trunk_at[0],
            neck_dy: head_at[1] - trunk_at[1],
        };
        let hip = Fit::Trunk { from: hips, to: rig_hips, s, up: s, wide: 1.0, waist: 0.0, shoulder: 1.0, neck: 2.0, head_y: 3.0, neck_dx: 0.0, neck_dy: 0.0 };
        let limb = |a: V3, b: V3, ra: V3, rb: V3, ref_: V3| {
            let axis = norm(mh_axes(sub(b, a)));
            let along = len3(sub(rb, ra)) / len3(sub(b, a));
            Fit::Limb { from: a, axis, along, girth: s, len: len3(sub(b, a)), rot: align(mh_axes(sub(b, a)), sub(rb, ra), ref_), to: ra }
        };
        let fwd = [1.0, 0.0, 0.0];
        let mut fits: Vec<Fit> = vec![hip, trunk, head];
        for i in 0..2 {
            let (th, sh, ft) = (B_THIGH[i], B_SHIN[i], B_FOOT[i]);
            fits.push(limb(joint(MJ_HIP[i]), joint(MJ_KNEE[i]), o(&bind[th]), o(&bind[sh]), fwd));
            fits.push(limb(joint(MJ_KNEE[i]), joint(MJ_ANKLE[i]), o(&bind[sh]), o(&bind[ft]), fwd));
            fits.push(limb(joint(MJ_ANKLE[i]), joint(MJ_BALL[i]), o(&bind[ft]), world(&bind[ft], [0.13, -0.05, 0.0]), [0.0, 1.0, 0.0]));
        }
        for i in 0..2 {
            let (up_, fo) = (B_UPPER[i], B_FORE[i]);
            fits.push(limb(joint(MJ_SHOULDER[i]), joint(MJ_ELBOW[i]), o(&bind[up_]), o(&bind[fo]), fwd));
            fits.push(limb(joint(MJ_ELBOW[i]), joint(MJ_WRIST[i]), o(&bind[fo]), world(&bind[fo], [0.0, -0.27, 0.0]), fwd));
        }
        // (and the shoulders' helpers, between the chest and each arm)
        // (the collarbones and the shoulder blades: the chest's skin, placed as the chest's; the
        // face's bones: the head's skin, as the head's)
        let chest = fits[B_TORSO].clone();
        fits.extend((0..4).map(|_| chest.clone()));
        let head = fits[B_HEAD].clone();
        fits.extend((0..5).map(|_| head.clone()));
        // (in the rig's bone order: hip, torso, head, then each leg's thigh, shin, foot, then each
        // arm's upper and fore, then the collarbones, then the shoulder blades)
        fits
    };
    let fit_of = |bone: usize| -> &Fit { &fits[bone] };

    // each vertex, placed by its bones' fits
    let mut out: Vec<SkinVert> = verts
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let (bs, ws) = (mh.bones[i], mh.weights[i]);
            let mut pos = [0.0; 3];
            for k in 0..4 {
                if ws[k] > 0 {
                    pos = add3(pos, mul3(fit_of(bs[k] as usize).apply(p), ws[k] as f32 / 255.0));
                }
            }
            SkinVert { pos, nor: [0.0; 3], col: [0.0; 4], bones: bs.map(|b| b as f32), weights: ws.map(|w| w as f32 / 255.0), corr: NO_CORR }
        })
        .collect();

    // Masculine facial bone structure: MakeHuman's young male base has a fairly soft jaw, brow,
    // and cheeks. Scaled by `look.body.gender` so male fighters have natural, grounded anatomy:
    // prominent supraorbital brow ridge, squarer mandibular/gonial jaw angles, defined chin,
    // subtle cheek hollow below the zygoma, and a straighter nasal bridge.
    let masc = ((look.body.gender - 0.35) / 0.65).clamp(0.0, 1.0);
    if masc > 0.01 {
        let head_inv = invert(&bind[B_HEAD]);
        let head_m = &bind[B_HEAD];
        let bell = |d: f32, half: f32| {
            let t = (d / half).abs();
            if t >= 1.0 { 0.0 } else { (1.0 - t * t).powi(2) }
        };
        for v in out.iter_mut() {
            let hw = (0..4)
                .filter(|&k| matches!(v.bones[k] as usize, B_HEAD | B_JAW | 18 | 19 | 20 | 21))
                .map(|k| v.weights[k])
                .sum::<f32>();
            if hw < 0.5 {
                continue;
            }
            let mut q = world(&head_inv, v.pos);
            let az = q[2].abs();
            let sz = q[2].signum();
            // 1. Supraorbital brow ridge: project slightly forward and lower over the eye sockets
            let brow = bell(q[1] - 0.042, 0.026) * bell(az, 0.068) * ((q[0] - 0.05) / 0.05).clamp(0.0, 1.0);
            q[0] += 0.0065 * masc * brow;
            q[1] -= 0.0028 * masc * brow;
            // 2. Square mandibular jaw & gonial angle (sides of lower jaw, wider and stronger)
            let jaw_side = bell(q[1] + 0.072, 0.042) * bell(az - 0.058, 0.036) * bell(q[0] - 0.018, 0.065);
            q[2] += sz * 0.0075 * masc * jaw_side;
            q[0] += 0.0025 * masc * jaw_side;
            // 3. Defined, slightly squarer chin
            let chin = bell(q[1] + 0.105, 0.032) * bell(az, 0.042) * ((q[0] - 0.045) / 0.05).clamp(0.0, 1.0);
            q[0] += 0.006 * masc * chin;
            q[1] -= 0.003 * masc * chin;
            q[2] += sz * 0.003 * masc * chin * (az / 0.035).clamp(0.0, 1.0);
            // 4. Subtle buccal/cheek hollowing below cheekbones to remove soft roundness
            let cheek = bell(q[1] + 0.042, 0.032) * bell(az - 0.056, 0.026) * bell(q[0] - 0.058, 0.035);
            q[2] -= sz * 0.0032 * masc * cheek;
            q[0] -= 0.0018 * masc * cheek;
            // 5. Stronger, straighter nasal bridge
            let nose = bell(q[1] - 0.005, 0.026) * bell(az, 0.018) * ((q[0] - 0.075) / 0.04).clamp(0.0, 1.0);
            q[0] += 0.0035 * masc * nose;
            // 6. Slightly wider, more muscular neck base
            let neck_w = bell(q[1] + 0.145, 0.045) * bell(az - 0.05, 0.045);
            q[2] += sz * 0.004 * masc * neck_w;
            let sculpted = world(head_m, q);
            v.pos = add3(v.pos, mul3(sub(sculpted, v.pos), hw));
        }

        // Masculine athletic torso anatomy: flatten/square MakeHuman's rounded droopy lower pecs
        // into broad, flat male pectoralis major plates, and sculpt prominent rectus abdominis
        // (6-pack abs), linea alba, external obliques (V-taper), and serratus anterior!
        let torso_inv = invert(&bind[B_TORSO]);
        let torso_m = &bind[B_TORSO];
        let musc = look.body.muscle.clamp(0.3, 1.0);
        for v in out.iter_mut() {
            let tw = (0..4)
                .filter(|&k| matches!(v.bones[k] as usize, B_TORSO | B_HIP | 13 | 14 | 15 | 16))
                .map(|k| v.weights[k])
                .sum::<f32>();
            if tw < 0.5 {
                continue;
            }
            let mut q = world(&torso_inv, v.pos);
            let az = q[2].abs();
            // Front torso only (q[0] > 0.02)
            if q[0] > 0.02 {
                let front = ((q[0] - 0.02) / 0.07).clamp(0.0, 1.0);
                // 1. Male Pectoralis Major:
                //    - Remove rounded lower-breast droop right under the nipple line (y ~ 0.36..0.41)
                let droop = bell(q[1] - 0.375, 0.042) * bell(az - 0.095, 0.068) * front;
                q[0] -= 0.013 * masc * droop;
                q[1] += 0.009 * masc * droop;
                //    - Build broad, flat, angular upper & mid pectoral plate (y ~ 0.42..0.55)
                let pec_plate = bell(q[1] - 0.475, 0.075) * bell(az - 0.092, 0.082) * front;
                let sternal_cleft = 1.0 - 0.72 * bell(az, 0.024);
                q[0] += 0.012 * masc * musc * pec_plate * sternal_cleft;
                //    - Crisp lower pectoral border groove (y ~ 0.39)
                let pec_groove = bell(q[1] - 0.395, 0.018) * bell(az - 0.09, 0.08) * front;
                q[0] -= 0.0045 * masc * musc * pec_groove;

                // 2. Prominent Rectus Abdominis (6-pack abs) + Linea Alba + Tendinous Intersections:
                if q[1] > 0.05 && q[1] < 0.39 && az < 0.13 {
                    let ab_z = bell(az - 0.042, 0.042);
                    // Three pairs of sculpted abdominal blocks (upper, mid, lower)
                    let ab1 = bell(q[1] - 0.325, 0.044);
                    let ab2 = bell(q[1] - 0.235, 0.044);
                    let ab3 = bell(q[1] - 0.145, 0.048);
                    let ab_blocks = ab1.max(ab2).max(ab3);
                    // Vertical linea alba indentation down the midline
                    let linea = bell(az, 0.017) * bell(q[1] - 0.23, 0.15);
                    // Horizontal tendinous intersections between ab pairs
                    let inter = (bell(q[1] - 0.28, 0.014) + bell(q[1] - 0.19, 0.014)).min(1.0) * bell(az, 0.085);
                    q[0] += (0.016 * ab_blocks * ab_z - 0.006 * linea - 0.005 * inter) * masc * musc * front;
                }

                // 3. External Obliques & Iliac V-taper (lateral abdomen, y ~ 0.08..0.32, az ~ 0.11..0.18)
                let obliq = bell(q[1] - 0.19, 0.11) * bell(az - 0.135, 0.045) * front;
                q[0] += 0.008 * masc * musc * obliq;
                q[2] += q[2].signum() * 0.005 * masc * musc * obliq;
                // Trim soft lower-belly pouch below the navel
                let pouch = bell(q[1] - 0.08, 0.055) * bell(az, 0.085) * front;
                q[0] -= 0.007 * masc * musc * pouch;

                let sculpted = world(torso_m, q);
                v.pos = add3(v.pos, mul3(sub(sculpted, v.pos), tw));
            }
        }
    }

    // Relax the A-pose -> bind-pose shoulder/armpit crease: `Fit::Limb` rotates the arm ~45° down
    // while `Fit::Trunk` stays unrotated, so vertices with mixed upper-arm and torso/scapula weights
    // can pinch in the bind pose. Two gentle Laplacian passes on that transition band smooth it out
    // before normals and garments are computed.
    {
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); out.len()];
        for t in &mh.tris {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                adj[a as usize].push(b as usize);
                adj[b as usize].push(a as usize);
            }
        }
        let is_axilla: Vec<f32> = out
            .iter()
            .map(|v| {
                let wu: f32 = (0..4)
                    .filter(|&k| B_UPPER.contains(&(v.bones[k] as usize)))
                    .map(|k| v.weights[k])
                    .sum();
                let wt: f32 = (0..4)
                    .filter(|&k| v.bones[k] as usize == B_TORSO || B_SCAP.contains(&(v.bones[k] as usize)) || B_CLAV.contains(&(v.bones[k] as usize)))
                    .map(|k| v.weights[k])
                    .sum();
                if wu > 0.05 && wt > 0.05 { (wu.min(wt) * 2.0).clamp(0.0, 1.0) } else { 0.0 }
            })
            .collect();
        for _ in 0..2 {
            let prev: Vec<V3> = out.iter().map(|v| v.pos).collect();
            for (i, v) in out.iter_mut().enumerate() {
                let s = is_axilla[i];
                if s <= 0.0 || adj[i].is_empty() {
                    continue;
                }
                let mut avg = [0.0f32; 3];
                for &j in &adj[i] {
                    avg = add3(avg, prev[j]);
                }
                avg = mul3(avg, 1.0 / adj[i].len() as f32);
                v.pos = add3(prev[i], mul3(sub(avg, prev[i]), 0.35 * s));
            }
        }
    }

    // normals: the triangles' round each vertex, by their areas
    for t in &mh.tris {
        let [a, b, c] = t.map(|i| out[i as usize].pos);
        let n = cross(sub(b, a), sub(c, a));
        for &i in t {
            out[i as usize].nor = add3(out[i as usize].nor, n);
        }
    }
    // the colours: natural skin, and a very subtle muted lip tint (never lipstick-red)
    let lip = [look.skin[0] * 0.91, look.skin[1] * 0.84, look.skin[2] * 0.82];
    for (i, v) in out.iter_mut().enumerate() {
        v.nor = norm(v.nor);
        let col = if mh.marks[i] & 1 != 0 { lip } else { look.skin };
        v.col = [col[0], col[1], col[2], M_SKIN];
    }
    // Attach open-palm blend shape (driver 8) to hand vertices so bare hands smoothly open and
    // push palms-forward during Force Push / Special / Super energy blasts!
    for &(idx, d_mh) in &mh.open_hand_deltas {
        let i = idx as usize;
        let p_open = add3(verts[i], d_mh);
        let (bs, ws) = (mh.bones[i], mh.weights[i]);
        let mut open_pos = [0.0; 3];
        for k in 0..4 {
            if ws[k] > 0 {
                open_pos = add3(open_pos, mul3(fit_of(bs[k] as usize).apply(p_open), ws[k] as f32 / 255.0));
            }
        }
        let bd = sub(open_pos, out[i].pos);
        out[i].corr = [bd[0], bd[1], bd[2], 8.0];
    }
    let indices = mh.tris.iter().flat_map(|t| t.map(|i| i as u32)).collect();
    // (the neck's base, in the bind pose: where a collar sits)
    let neck = fit_of(B_TORSO).apply(joint(MJ_NECK));
    (out, indices, neck)
}

/// Corrective blend shapes, as a rig's are: how the skin moves as a joint bends, beyond what its
/// bones' skinning does, each vertex's move made in the bind pose and driven by one joint (see
/// DRIVERS; the shader adds it, times how far that joint is bent, before skinning). The elbow bent:
/// the biceps bulges, the skin creases in at the inner elbow, the elbow's point shows. An arm
/// raised: the deltoid bunches, the armpit hollows. The knee bent: the skin creases in behind it,
/// the kneecap shows, the calf and the hamstring bulge against each other. The hip flexed: the
/// groin creases in. Each vertex takes its largest. The clothes made from the skin take its
/// shapes too, so a sleeve bunches at the elbow. (Each up to about 2 cm: a fighter is seen from a
/// few metres.)
fn corrective_shapes(verts: &mut [SkinVert], bind: &[M4; BONES]) {
    // (a bump 1 at the middle, 0 at `half` from it)
    let bell = |d: f32, half: f32| {
        let t = (d / half).abs();
        if t >= 1.0 { 0.0 } else { (1.0 - t * t).powi(2) }
    };
    let inv: Vec<M4> = bind.iter().map(invert).collect();
    let on = |v: &SkinVert, bones: &[usize]| (0..4).filter(|&k| bones.contains(&(v.bones[k] as usize))).map(|k| v.weights[k]).sum::<f32>();
    for v in verts.iter_mut() {
        // Preserve hand open-palm blend shape (driver 8)
        if v.corr[3] >= 7.5 {
            continue;
        }
        let mut best: (f32, f32) = (0.0, -1.0);
        let mut offer = |amount: f32, driver: usize| {
            if amount.abs() > best.0.abs() {
                best = (amount, driver as f32);
            }
        };
        for i in 0..2 {
            let side = if i == 0 { -1.0 } else { 1.0 };
            // the arm: in the upper arm's frame (x its front, y down it negative, the elbow at -0.29)
            if on(v, &[B_UPPER[i], B_FORE[i]]) > 0.5 {
                let q = world(&inv[B_UPPER[i]], v.pos);
                let front = (q[0] / 0.03).clamp(-1.0, 1.0);
                // (the biceps brachii peak on the front of the upper arm — driver 0/1)
                offer(0.02 * bell(q[1] + 0.15, 0.1) * front.max(0.0), i);
                // (the brachioradialis on the upper-outer forearm when elbow flexes — driver 0/1)
                offer(0.011 * bell(q[1] + 0.36, 0.08) * front.max(0.0), i);
                // (the inner elbow, creasing in; the elbow's point, behind — driver 0/1)
                offer(-0.016 * bell(q[1] + 0.29, 0.05) * front.max(0.0), i);
                offer(0.009 * bell(q[1] + 0.29, 0.04) * (-front).max(0.0), i);
                // (the triceps brachii on the back of the upper arm when extending a punch — driver 12/13)
                offer(0.015 * bell(q[1] + 0.14, 0.095) * (-front).max(0.0), 12 + i);
                // (compact anatomical deltoid cap as the arm rises — driver 2/3)
                let out = (q[2] * side / 0.04).clamp(0.0, 1.0);
                offer(0.008 * bell(q[1] + 0.01, 0.075) * out, 2 + i);
            }
            // Subtle concave armpit hollow on mixed torso/upper-arm vertices under the shoulder
            let wu = on(v, &[B_UPPER[i]]);
            let wt = on(v, &[B_TORSO, B_SCAP[i], B_CLAV[i]]);
            if wu > 0.15 && wt > 0.15 {
                let q = world(&inv[B_UPPER[i]], v.pos);
                let mix_w = (wu.min(wt) * 2.0).clamp(0.0, 1.0);
                if q[1] < -0.02 {
                    offer(-0.009 * mix_w * bell(q[1] + 0.06, 0.07), 2 + i);
                }
            }
            // the leg: in the shin's frame (x its front, the knee at 0)
            if on(v, &[B_THIGH[i], B_SHIN[i]]) > 0.5 {
                let q = world(&inv[B_SHIN[i]], v.pos);
                let front = (q[0] / 0.03).clamp(-1.0, 1.0);
                // (behind the knee, creasing in; the kneecap showing; the calf and the hamstring
                // bulging against each other — driver 4/5)
                offer(-0.017 * bell(q[1], 0.06) * (-front).max(0.0), 4 + i);
                offer(0.009 * bell(q[1] + 0.01, 0.05) * front.max(0.0), 4 + i);
                offer(0.014 * bell(q[1] + 0.13, 0.1) * (-front).max(0.0), 4 + i);
                offer(0.011 * bell(q[1] - 0.15, 0.1) * (-front).max(0.0), 4 + i);
            }
            // the thigh & groin: quadriceps flexing on kicks/lunges + groin crease — driver 6/7
            if on(v, &[B_HIP, B_THIGH[i]]) > 0.5 && on(v, &[B_THIGH[i]]) > 0.15 {
                let q = world(&inv[B_THIGH[i]], v.pos);
                let front = (q[0] / 0.03).clamp(0.0, 1.0);
                offer(-0.014 * bell(q[1] + 0.02, 0.055) * front, 6 + i);
                // Quadriceps (rectus femoris + vastus lateralis/medialis) popping on leg drive
                offer(0.015 * bell(q[1] + 0.22, 0.13) * front, 6 + i);
            }
        }
        // Torso anatomical muscle groups (in B_TORSO frame): pecs, lats, 6-pack abs, obliques, traps, breathing
        if on(v, &[B_TORSO, B_HIP, B_CLAV[0], B_CLAV[1], B_SCAP[0], B_SCAP[1]]) > 0.55 {
            let qt = world(&inv[B_TORSO], v.pos);
            let az = qt[2].abs();
            let side_i = if qt[2] < 0.0 { 0usize } else { 1usize };
            // Pectoralis major flexing/lifting with its side's arm (driver 2/3)
            if qt[0] > 0.04 && qt[1] > 0.39 && qt[1] < 0.57 && az > 0.02 && az < 0.18 {
                let pec = bell(qt[1] - 0.48, 0.075) * bell(az - 0.095, 0.08);
                offer(0.011 * pec, 2 + side_i);
            }
            // Latissimus dorsi flaring along the upper lateral back with arm elevation (driver 2/3)
            if qt[0] < 0.01 && qt[1] > 0.28 && qt[1] < 0.54 && az > 0.08 {
                let lat = bell(qt[1] - 0.42, 0.11) * bell(az - 0.15, 0.075);
                offer(0.011 * lat, 2 + side_i);
            }
            // Rectus abdominis (6-pack) & external obliques bracing on strikes, twists, and crouches (driver 9)
            if qt[0] > 0.03 && qt[1] > 0.08 && qt[1] < 0.38 && az < 0.17 {
                let ab_blk = bell(qt[1] - 0.325, 0.042).max(bell(qt[1] - 0.235, 0.042)).max(bell(qt[1] - 0.145, 0.045));
                let ab_col = bell(az - 0.042, 0.04);
                let obliq = bell(qt[1] - 0.2, 0.1) * bell(az - 0.13, 0.042);
                offer(0.012 * (ab_blk * ab_col).max(obliq * 0.75), 9);
            }
            // Upper trapezius flexing when raising arms / guarding / throwing blows (driver 10)
            if qt[1] > 0.55 && qt[1] < 0.72 && az > 0.03 && az < 0.19 {
                let trap = bell(qt[1] - 0.63, 0.075) * bell(az - 0.1, 0.08);
                offer(0.012 * trap, 10);
            }
            // Thoracic breathing ribcage expansion on inhale (driver 11)
            if qt[1] > 0.32 && qt[1] < 0.58 {
                let chest_b = bell(qt[1] - 0.45, 0.13) * ((qt[0] + 0.06) / 0.16).clamp(0.0, 1.0);
                offer(0.007 * chest_b, 11);
            }
        }
        if best.1 >= 0.0 {
            let d = mul3(v.nor, best.0);
            v.corr = [d[0], d[1], d[2], best.1];
        }
    }
}

/// Ambient occlusion for MakeHuman's skin, from the points of everything round it (the skin
/// itself, its clothes and hair): how near the nearest of them comes to a point a little way out
/// along each vertex's normal, at four steps, against how far out it is (an armpit, between the
/// legs, under a chin, a collar's edge). Kept in the colour's alpha as fighter_body.rs keeps it.
fn mh_occlusion(verts: &mut [SkinVert], others: &[SkinVert]) {
    const CELL: f32 = 0.05;
    let key = |p: V3| [0, 1, 2].map(|k| (p[k] / CELL).floor() as i32);
    let mut grid: HashMap<[i32; 3], Vec<V3>> = HashMap::new();
    for v in verts.iter().chain(others) {
        grid.entry(key(v.pos)).or_default().push(v.pos);
    }
    let nearest = |p: V3, within: f32| {
        let c = key(p);
        let r = (within / CELL).ceil() as i32;
        let mut best = within * within;
        for dx in -r..=r {
            for dy in -r..=r {
                for dz in -r..=r {
                    if let Some(pts) = grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) {
                        for q in pts {
                            let d = sub(*q, p);
                            best = best.min(dot3(d, d));
                        }
                    }
                }
            }
        }
        best.sqrt()
    };
    const STEPS: [(f32, f32); 4] = [(0.02, 1.0), (0.045, 0.6), (0.085, 0.35), (0.14, 0.2)];
    let total: f32 = STEPS.iter().map(|s| s.1).sum();
    // (the points are a vertex's spacing apart: a point out in the open finds its own surface a
    // little nearer than the step)
    const SPACING: f32 = 0.006;
    let occ: Vec<f32> = verts
        .iter()
        .map(|v| {
            let mut occ = 0.0;
            for (d, w) in STEPS {
                let p = add3(v.pos, mul3(v.nor, d));
                occ += w * ((d - SPACING - nearest(p, d)) / d).clamp(0.0, 1.0);
            }
            (occ / total * 1.8).clamp(0.0, 0.95)
        })
        .collect();
    for (v, o) in verts.iter_mut().zip(occ) {
        v.col[3] = v.col[3].round() + o * 0.5;
    }
}

/// What a body measures where the rigid parts go on it (in the bones' own frames, the clothes
/// on it counted): the waist at the belt (its front, back and half-width, in the chest's frame at
/// the belt's height), the chest's front at the lapels' and a pocket's heights, and how much bigger
/// the skull is than the procedural head the headwear and hair were made for (back, top, sides).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyFit {
    pub waist: [f32; 3],
    pub chest: f32,
    pub belly: f32,
    pub head: V3,
}

/// One garment made from the skin: which of the skin's vertices it covers, how far out from the
/// skin it lies there, and its colour and fabric there.
struct Garment {
    on: Vec<Option<(f32, V3, f32)>>,
    /// how much it drapes (smoothing passes): a gi hangs over the muscles, a T-shirt shows them a
    /// little, jeans hug them
    drape: u32,
}

/// Generates realistic, layered 3D sculpted hair directly onto MakeHuman's fitted skull:
/// a snug hairline cap derived from the scalp vertices plus style-specific tapered 3D hair locks
/// with root-to-tip shading (darker at the roots, brighter sheen along the locks) for all 9 styles.
fn mh_generate_hair(
    out: &mut SkinMeshBuilder,
    skin: &[SkinVert],
    indices: &[u32],
    look: &Look,
    bind: &[M4; BONES],
    head_inv: &M4,
    skull_k: V3,
) {
    let head_m = &bind[B_HEAD];
    let style = if look.agent { 1 } else { look.hair_style };
    let base_col = if look.agent { [0.02, 0.016, 0.014] } else { look.hair };
    let shade_c = |c: V3, k: f32| [c[0] * k, c[1] * k, c[2] * k];
    let head_bones = [B_HEAD as f32, 0.0, 0.0, 0.0];
    let head_weights = [1.0f32, 0.0, 0.0, 0.0];

    // Hairline mask on MakeHuman's skull (in head-local space): realistic male hairline curving
    // above the forehead, dipping slightly at the sideburns, curving behind the ears to the nape.
    let hairline_y = |q: V3| -> f32 {
        let az = q[2].abs();
        if q[0] > 0.04 {
            // Forehead hairline (higher for style 3 receding)
            let base = if style == 3 { 0.088 } else { 0.068 };
            base + 0.012 * ((az - 0.03) / 0.05).clamp(0.0, 1.0)
        } else if q[0] > -0.02 {
            // Temples & sideburns (stay clear of ears)
            if az > 0.072 { 0.025 } else { 0.045 }
        } else {
            // Back of skull down to nape
            -0.055 + 0.045 * ((az - 0.045) / 0.045).clamp(0.0, 1.0)
        }
    };

    // 1. Snug scalp hairline cap (directly offset from MakeHuman's scalp vertices)
    let cap_offset = match style {
        7 => 0.0028,
        3 => 0.004,
        4 => 0.0032,
        _ => 0.0055,
    };
    let cap_col = match style {
        4 => shade_c(base_col, 0.55),
        7 => shade_c(base_col, 0.78),
        _ => shade_c(base_col, 0.72),
    };
    let mut cap_at = vec![u32::MAX; skin.len()];
    for (i, v) in skin.iter().enumerate() {
        if v.bones[0] as usize != B_HEAD || v.weights[0] < 0.85 {
            continue;
        }
        let q = world(head_inv, v.pos);
        // Exclude ears & face
        if q[0] > 0.082 && q[1] < 0.062 {
            continue;
        }
        if q[2].abs() > 0.088 * skull_k[2] && q[1] < 0.038 {
            continue;
        }
        if q[1] < hairline_y(q) {
            continue;
        }
        // Subtle fade darkening near the hairline edge
        let edge_t = ((q[1] - hairline_y(q)) / 0.03).clamp(0.0, 1.0);
        let col = shade_c(cap_col, 0.75 + 0.25 * edge_t);
        let off = cap_offset * (0.45 + 0.55 * edge_t);
        cap_at[i] = out.verts.len() as u32;
        out.verts.push(SkinVert {
            pos: add3(v.pos, mul3(v.nor, off)),
            nor: v.nor,
            col: [col[0], col[1], col[2], M_HAIR],
            bones: head_bones,
            weights: head_weights,
            corr: NO_CORR,
        });
    }
    for t in indices.chunks(3) {
        if t.iter().all(|&i| cap_at[i as usize] != u32::MAX) {
            out.indices.extend_from_slice(&[cap_at[t[0] as usize], cap_at[t[1] as usize], cap_at[t[2] as usize]]);
        }
    }

    // Helper: emit a smooth, curved, 3D tapered hair lock (4-sided diamond/ribbon cross-section,
    // 6 segments along a quadratic curve, tapering cleanly to a tip, with root-to-tip shading)
    let mut push_lock = |p0: V3, p1: V3, p2: V3, width: f32, thick: f32, tint: f32| {
        let segs = 6usize;
        let base_v = out.verts.len() as u32;
        let c_root = shade_c(base_col, 0.62 * tint);
        let c_tip = shade_c(base_col, 1.12 * tint);
        let eval = |t: f32| -> V3 {
            let u = 1.0 - t;
            [
                u * u * p0[0] + 2.0 * u * t * p1[0] + t * t * p2[0],
                u * u * p0[1] + 2.0 * u * t * p1[1] + t * t * p2[1],
                u * u * p0[2] + 2.0 * u * t * p1[2] + t * t * p2[2],
            ]
        };
        let sc_c = [-0.01f32, 0.03, 0.0];
        for s in 0..=segs {
            let t = s as f32 / segs as f32;
            let pt = eval(t);
            let tang = norm(sub(eval((t + 0.05).min(1.0)), eval((t - 0.05).max(0.0))));
            // Radial outward direction from skull centre
            let out_dir = norm(sub(pt, sc_c));
            let side_dir = norm(cross(tang, out_dir));
            let up_dir = norm(cross(side_dir, tang));
            // Smooth taper: full near base/mid, pointed at tip
            let prof = if t < 0.25 { 0.8 + 0.2 * (t / 0.25) } else { (1.0 - ((t - 0.25) / 0.75).powf(1.5)).max(0.04) };
            let rw = width * prof;
            let rt = thick * prof;
            let col = [
                c_root[0] + (c_tip[0] - c_root[0]) * t,
                c_root[1] + (c_tip[1] - c_root[1]) * t,
                c_root[2] + (c_tip[2] - c_root[2]) * t,
            ];
            let offsets = [
                (mul3(up_dir, rt), up_dir),
                (mul3(side_dir, rw), side_dir),
                (mul3(up_dir, -rt * 0.65), mul3(up_dir, -1.0)),
                (mul3(side_dir, -rw), mul3(side_dir, -1.0)),
            ];
            for (off, ln) in offsets {
                let lp = add3(pt, off);
                let wp = world(head_m, lp);
                let wn = norm(sub(world(head_m, add3(lp, ln)), wp));
                out.verts.push(SkinVert {
                    pos: wp,
                    nor: wn,
                    col: [col[0], col[1], col[2], M_HAIR],
                    bones: head_bones,
                    weights: head_weights,
                    corr: NO_CORR,
                });
            }
        }
        for s in 0..segs {
            let r0 = base_v + (s * 4) as u32;
            let r1 = r0 + 4;
            for k in 0..4u32 {
                let kn = (k + 1) % 4;
                out.indices.extend_from_slice(&[r0 + k, r1 + k, r1 + kn, r0 + k, r1 + kn, r0 + kn]);
            }
        }
    };

    // Skull surface point in head-local space given azimuth (0 = front +x, pi = back -x) and elevation
    let skull_pt = |az: f32, el: f32, lift: f32| -> V3 {
        let rx = 0.098 * skull_k[0] + lift;
        let ry = 0.106 * skull_k[1] + lift;
        let rz = 0.088 * skull_k[2] + lift;
        [-0.01 + az.cos() * el.cos() * rx, 0.032 + el.sin() * ry, az.sin() * el.cos() * rz]
    };
    let hval = |idx: u32| -> f32 {
        let x = idx.wrapping_mul(0x9E37_79B9) ^ (style as u32).wrapping_mul(0x85EB_CA6B);
        ((x ^ (x >> 13)).wrapping_mul(0x27D4_EB2F) >> 16) as f32 / 65535.0
    };

    // 2. Style-specific 3D hair locks
    match style {
        0 => {
            // Textured spiky / messy athletic crop (replaces boxy rigid spikes!)
            for i in 0..30u32 {
                let row = (i / 6) as f32;
                let col_i = (i % 6) as f32 - 2.5;
                let az = col_i * 0.44 + (hval(i * 3) - 0.5) * 0.18 + if row > 2.5 { PI * 0.18 * col_i.signum() } else { 0.0 };
                let el = 0.52 + row * 0.21 + (hval(i * 5 + 1) - 0.5) * 0.08;
                let p0 = skull_pt(az, el.min(1.42), 0.002);
                let up_l = 0.048 + 0.028 * hval(i * 7 + 2);
                let fwd = 0.032 - row * 0.014;
                let p1 = add3(p0, [fwd * 0.5, up_l * 0.65, col_i * 0.008]);
                let p2 = add3(p0, [fwd, up_l, col_i * 0.016 + (hval(i * 11) - 0.5) * 0.015]);
                push_lock(p0, p1, p2, 0.02 + 0.007 * hval(i * 13), 0.012, 0.88 + 0.24 * hval(i * 17));
            }
        }
        1 => {
            // Classic short styled side-part / swept crop (clean, grounded modern male haircut)
            let part_side = if look.lefty { -1.0f32 } else { 1.0 };
            for i in 0..28u32 {
                let row = (i / 7) as f32;
                let u = (i % 7) as f32 / 6.0;
                let az = -1.6 + u * 3.2 + (hval(i * 3) - 0.5) * 0.14;
                let el = 0.42 + row * 0.24;
                let p0 = skull_pt(az, el.min(1.38), 0.003);
                let sweep_z = part_side * (0.028 + 0.014 * (1.0 - row / 4.0));
                let sweep_x = -0.024 + (1.0 - u) * 0.015;
                let p1 = add3(skull_pt(az - 0.15, (el + 0.08).min(1.45), 0.018), [sweep_x * 0.35, 0.01, sweep_z * 0.5]);
                let p2 = add3(skull_pt(az - 0.32, (el - 0.06).max(0.25), 0.012), [sweep_x, -0.004, sweep_z]);
                push_lock(p0, p1, p2, 0.022 + 0.006 * hval(i * 7), 0.011, 0.88 + 0.22 * hval(i * 11));
            }
        }
        2 => {
            // Slicked-back hair into ponytail at the back
            let tie = [-0.115 * skull_k[0], 0.058 * skull_k[1], 0.0];
            for i in 0..24u32 {
                let u = i as f32 / 23.0;
                let az = -1.55 + u * 3.1;
                let el = 0.36 + 0.55 * (i % 3) as f32 * 0.5;
                let p0 = skull_pt(az, el.min(1.3), 0.003);
                let p1 = add3(mid3(p0, tie), [0.0, 0.022, 0.0]);
                push_lock(p0, p1, tie, 0.021, 0.01, 0.9 + 0.18 * hval(i * 5));
            }
        }
        3 => {
            // Short cropped / receding hairline: subtle short textured tufts at crown & sides
            for i in 0..16u32 {
                let u = i as f32 / 15.0;
                let az = 0.9 + u * (2.0 * PI - 1.8);
                let el = 0.25 + 0.55 * hval(i * 3);
                let p0 = skull_pt(az, el, 0.002);
                let p1 = add3(p0, [-0.012, -0.008, az.sin() * 0.006]);
                let p2 = add3(p0, [-0.02, -0.022, az.sin() * 0.01]);
                push_lock(p0, p1, p2, 0.018, 0.008, 0.85 + 0.2 * hval(i * 7));
            }
        }
        4 => {
            // Textured mohawk: overlapping upward-swept tufts along the center crest (no rigid boxes!)
            for i in 0..18u32 {
                let u = i as f32 / 17.0;
                let el = 0.52 + u * 1.45; // sweeps from front forehead over crown to back
                let (az, e) = if el <= PI * 0.5 { (0.0, el) } else { (PI, PI - el) };
                let jitter = (hval(i * 5) - 0.5) * 0.014;
                let p0 = add3(skull_pt(az, e, 0.002), [0.0, 0.0, jitter]);
                let out = norm(sub(p0, [-0.01, 0.03, 0.0]));
                let h_len = 0.068 + 0.022 * (u * PI).sin();
                let p1 = add3(p0, mul3(out, h_len * 0.55));
                let p2 = add3(add3(p0, mul3(out, h_len)), [-0.012, 0.006, jitter * 0.6]);
                push_lock(p0, p1, p2, 0.019, 0.014, 0.88 + 0.24 * hval(i * 9));
            }
        }
        5 => {
            // Natural textured afro / tight coils: organic layered curl tufts (NOT a giant smooth sphere!)
            for i in 0..56u32 {
                // Fibonacci sphere distribution over the upper/back scalp
                let g = (i as f32 + 0.5) / 56.0;
                let el = 0.18 + g * 1.32;
                let az = i as f32 * 2.39996;
                // Keep forehead & face clear
                if az.cos() > 0.55 && el < 0.52 {
                    continue;
                }
                let p0 = skull_pt(az, el, 0.006);
                let out = norm(sub(p0, [-0.01, 0.03, 0.0]));
                let r_puff = 0.034 + 0.014 * hval(i * 7);
                let curl = [out[2] * 0.016, 0.014 * (hval(i * 11) - 0.3), -out[0] * 0.016];
                let p1 = add3(add3(p0, mul3(out, r_puff * 0.85)), curl);
                let p2 = add3(add3(p0, mul3(out, r_puff * 0.55)), mul3(curl, 1.5));
                push_lock(p0, p1, p2, 0.026 + 0.008 * hval(i * 13), 0.02, 0.8 + 0.32 * hval(i * 17));
            }
        }
        6 => {
            // Long layered hair: natural parted crown + face-framing side locks + back cascade
            for i in 0..32u32 {
                let u = i as f32 / 31.0;
                let az = -2.75 + u * 5.5;
                let side = az.sin().signum();
                let el = 0.45 + 0.55 * (i % 2) as f32;
                let p0 = skull_pt(az, el, 0.004);
                let drop = 0.14 + 0.07 * (1.0 - az.cos().max(0.0));
                let p1 = add3(skull_pt(az, (el - 0.35).max(-0.1), 0.022), [-0.018, -drop * 0.35, side * 0.015]);
                let p2 = add3(p1, [-0.028, -drop * 0.72, side * 0.012 + (hval(i * 7) - 0.5) * 0.018]);
                push_lock(p0, p1, p2, 0.023 + 0.006 * hval(i * 5), 0.011, 0.85 + 0.25 * hval(i * 11));
            }
        }
        8 => {
            // Undercut man bun / top knot: swept-up locks + sculpted twisted bun at the crown
            let bun = [-0.068 * skull_k[0], 0.148 * skull_k[1], 0.0];
            for i in 0..20u32 {
                let u = i as f32 / 19.0;
                let az = -1.6 + u * 3.2;
                let p0 = skull_pt(az, 0.52 + 0.25 * (i % 2) as f32, 0.003);
                let p1 = add3(mid3(p0, bun), [0.0, 0.024, 0.0]);
                push_lock(p0, p1, bun, 0.02, 0.01, 0.88 + 0.2 * hval(i * 5));
            }
            // Twisted bun coils
            for i in 0..10u32 {
                let a0 = i as f32 / 10.0 * 2.0 * PI;
                let a1 = a0 + 1.1;
                let a2 = a0 + 2.2;
                let r = 0.036;
                let pt = |a: f32, dy: f32| add3(bun, [a.cos() * r, dy, a.sin() * r]);
                push_lock(pt(a0, -0.014), pt(a1, 0.012), pt(a2, 0.022), 0.018, 0.015, 0.84 + 0.24 * hval(i * 9));
            }
        }
        _ => {
            // Style 7: Clean buzz cut (snug scalp cap already generated above!)
        }
    }
}
/// it: each garment is the skin it covers, set out from it by the fabric's looseness (a little
/// more down a wide trouser leg) and cut at its hems, so it follows the body (a seat, a chest, a
/// thigh) as cloth does; the skin under a garment isn't drawn. The hair over it, a surface of its
/// own fitted to the skull. The skin's occlusion from all of them. And what the body measures
/// where the rigid parts go (see `BodyFit`).
fn mh_mesh(mh: &MhBody, look: &Look, bind: &[M4; BONES], bind_inv: [M4; BONES], hair: Parts, prim: &dyn Fn((usize, Shape, V3, f32)) -> Prim) -> SkinMesh {
    let (mut skin, indices, neck) = mh_skin(mh, look, bind);
    corrective_shapes(&mut skin, bind);
    let o = |m: &M4| world(m, [0.0; 3]);
    let outfit = if look.agent { 99 } else { look.outfit };
    let (hip, ankle, knee, _shoulder) = (o(&bind[B_HIP])[1], o(&bind[B_FOOT[0]])[1], o(&bind[B_SHIN[0]])[1], o(&bind[B_UPPER[0]])[1]);
    let head_inv = invert(&bind[B_HEAD]);
    let torso_inv = invert(&bind[B_TORSO]);

    // the clothes: what each covers, how loose, in what (see human_sections for the outfits)
    let dark = [0.014, 0.014, 0.017];
    // (top: colour, fabric, how loose, sleeves' length down the arm from the shoulder, how far
    // below the hips it hangs, a V (its depth) at the neck; bottom: colour, fabric, how loose, how
    // much wider at the hem, the hem's height, the waistband's colour)
    struct Top { col: V3, mat: f32, loose: f32, sleeve: f32, low: f32, v: f32, band: Option<V3>, drape: u32 }
    struct Bottom { col: V3, mat: f32, loose: f32, flare: f32, hem: f32, band: Option<V3>, drape: u32 }
    let shade_ = |c: V3, k: f32| [c[0] * k, c[1] * k, c[2] * k];
    let (top, bottom) = match outfit {
        0 => (Some(Top { col: look.gi, mat: M_CLOTH, loose: 0.03, sleeve: 0.07, low: 0.06, v: 0.24, band: None, drape: 12 }), Some(Bottom { col: look.gi, mat: M_CLOTH, loose: 0.026, flare: 0.035, hem: ankle + 0.08, band: None, drape: 10 })),
        1 => (Some(Top { col: look.gi, mat: M_CLOTH, loose: 0.03, sleeve: 0.42, low: 0.06, v: 0.2, band: None, drape: 12 }), Some(Bottom { col: look.gi, mat: M_CLOTH, loose: 0.026, flare: 0.035, hem: ankle + 0.08, band: None, drape: 10 })),
        2 => (Some(Top { col: look.top, mat: M_KNIT, loose: 0.012, sleeve: 0.15, low: -0.03, v: 0.0, band: Some(shade_(look.top, 0.6)), drape: 5 }), Some(Bottom { col: look.bottom, mat: M_TWILL, loose: 0.02, flare: 0.02, hem: ankle + 0.06, band: None, drape: 8 })),
        3 => (Some(Top { col: look.top, mat: M_KNIT, loose: 0.024, sleeve: 0.55, low: 0.01, v: 0.0, band: Some(shade_(look.top, 0.78)), drape: 10 }), Some(Bottom { col: look.bottom, mat: M_DENIM, loose: 0.007, flare: 0.004, hem: ankle + 0.05, band: None, drape: 2 })),
        4 => (None, Some(Bottom { col: look.bottom, mat: M_SHINY, loose: 0.022, flare: 0.0, hem: knee + 0.14, band: Some(look.trim), drape: 6 })),
        99 => (Some(Top { col: dark, mat: M_WOOL, loose: 0.018, sleeve: 0.55, low: 0.05, v: 0.2, band: None, drape: 10 }), Some(Bottom { col: dark, mat: M_WOOL, loose: 0.014, flare: 0.004, hem: ankle + 0.05, band: None, drape: 8 })),
        _ => (Some(Top { col: look.gi, mat: M_SHINY, loose: 0.02, sleeve: 0.55, low: 0.01, v: 0.0, band: Some(look.trim), drape: 8 }), Some(Bottom { col: look.gi, mat: M_SHINY, loose: 0.018, flare: 0.006, hem: ankle + 0.05, band: None, drape: 6 })),
    };
    // High, snug waistband on boxer trunks (outfit 4) so the glutes are completely covered;
    // slightly higher natural waist on trousers too so no bum crack ever shows.
    let waist_top = if outfit == 4 { hip + 0.165 } else { hip + 0.115 };
    // Keep collars at the anatomical base of the neck so no top ever culls back-of-neck/head skin
    let collar = |v: &SkinVert| neck[1] - 0.012 - 0.045 * ((v.pos[0] - neck[0]) / 0.09).clamp(0.0, 1.0);
    let mut cloths: Vec<Garment> = Vec::new();
    let bottom_loose_top = bottom.as_ref().map_or(0.0, |b| b.loose);
    if let Some(b) = &bottom {
        let on = skin
            .iter()
            .map(|v| {
                let main = v.bones[0] as usize;
                let legs = main == B_HIP || B_THIGH.contains(&main) || B_SHIN.contains(&main) || (main == B_TORSO && v.pos[1] < waist_top);
                if !legs || v.pos[1] >= waist_top || v.pos[1] <= b.hem || B_FOOT.contains(&main) {
                    return None;
                }
                let down = ((hip - v.pos[1]) / (hip - b.hem)).clamp(0.0, 1.0);
                let band_h = if outfit == 4 { 0.052 } else { 0.035 };
                let mut col = match b.band {
                    Some(c) if v.pos[1] > waist_top - band_h => c,
                    _ => b.col,
                };
                let mut extra_loose = 0.0f32;
                // Cargo trouser side pockets: sculpted directly into the outer thigh cloth (no floating bricks)
                if outfit == 2 && B_THIGH.contains(&main) {
                    let py = hip - v.pos[1];
                    if py > 0.16 && py < 0.30 && v.pos[0].abs() < 0.055 && v.pos[2].abs() > 0.135 {
                        col = shade_(b.col, 0.84);
                        extra_loose = 0.005;
                    }
                }
                // Tracksuit side stripes: smooth outer-seam stripe painted on the skinned trouser leg
                if outfit == 5 && v.pos[1] < hip + 0.04 && v.pos[0].abs() < 0.014 && v.pos[2].abs() > 0.125 {
                    col = look.trim;
                }
                // Taper waistband snugly onto the waist (elastic boxer waistband hugs tightly; trouser waistbars tuck under tops)
                let top_taper = if outfit == 4 && v.pos[1] > waist_top - 0.08 {
                    1.0 - 0.62 * ((v.pos[1] - (waist_top - 0.08)) / 0.08).clamp(0.0, 1.0)
                } else if top.is_some() && v.pos[1] > hip - 0.04 {
                    1.0 - 0.25 * ((v.pos[1] - (hip - 0.04)) / 0.13).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                Some(((b.loose * top_taper) + b.flare * down + extra_loose, col, b.mat))
            })
            .collect();
        cloths.push(Garment { on, drape: b.drape });
    }
    if let Some(t) = &top {
        let up_inv = [invert(&bind[B_UPPER[0]]), invert(&bind[B_UPPER[1]])];
        let on = skin
            .iter()
            .map(|v| {
                let main = v.bones[0] as usize;
                let arm = (0..4).filter(|&k| B_UPPER.contains(&(v.bones[k] as usize)) || B_FORE.contains(&(v.bones[k] as usize))).map(|k| v.weights[k]).sum::<f32>();
                let body = matches!(main, B_HIP | B_TORSO) || B_UPPER.contains(&main) || B_FORE.contains(&main) || B_CLAV.contains(&main) || B_SCAP.contains(&main);
                // Measure distance down the arm in the arm's own A-pose bone frame (-y runs down the arm)
                let side_i = if v.pos[2] < 0.0 { 0usize } else { 1usize };
                let arm_q = world(&up_inv[side_i], v.pos);
                let arm_down = -arm_q[1];
                if !body || v.pos[1] < hip - t.low || v.pos[1] >= collar(v) || (arm >= 0.3 && arm_down >= t.sleeve) {
                    return None;
                }
                // (a gi's or a suit's V, open down the chest)
                let below = neck[1] - v.pos[1];
                let v_half = if t.v > 0.0 { 0.085 * (1.0 - below / t.v) } else { 0.0 };
                if t.v > 0.0 && v.pos[0] > neck[0] + 0.03 && below < t.v && v.pos[2].abs() < v_half {
                    return None;
                }
                let mut col = match t.band {
                    Some(c) if v.pos[1] > collar(v) - 0.022 || (arm >= 0.3 && arm_down > t.sleeve - 0.02) => c,
                    _ => t.col,
                };
                let mut extra_loose = 0.0f32;
                // Gi lapels & suit lapels: contoured directly onto the chest cloth along the V-opening
                // (no floating straight diagonal planks!)
                if matches!(outfit, 0 | 1) && v.pos[0] > neck[0] + 0.03 && below > 0.0 && below < t.v + 0.22 {
                    let edge_z = if below < t.v { v_half } else { 0.0 };
                    let dz = v.pos[2].abs() - edge_z;
                    if dz >= -0.005 && dz < 0.036 {
                        col = look.trim;
                        extra_loose = 0.004;
                    }
                } else if outfit == 99 && v.pos[0] > neck[0] + 0.03 && below > 0.0 && below < t.v + 0.08 {
                    let edge_z = if below < t.v { v_half } else { 0.0 };
                    let dz = v.pos[2].abs() - edge_z;
                    if dz >= -0.005 && dz < 0.038 {
                        col = shade_(dark, 1.35);
                        extra_loose = 0.004;
                    }
                }
                // Hoodie kangaroo pocket: authentic contoured trapezoid pouch on the lower belly
                // (wider at the bottom, slanted side hand-entry openings with subtle shadow trim)
                if outfit == 3 && arm < 0.3 && v.pos[0] > 0.04 {
                    let py = v.pos[1] - (hip + 0.025);
                    let ph = 0.145f32;
                    if py >= 0.0 && py <= ph {
                        let half_w = 0.125 - 0.045 * (py / ph);
                        let az = v.pos[2].abs();
                        if az <= half_w {
                            let edge_d = (half_w - az).min(ph - py);
                            if edge_d < 0.014 {
                                // darker shadowed side hand-entry slit & top stitch seam
                                col = shade_(look.top, 0.62);
                                extra_loose = 0.003;
                            } else {
                                col = shade_(look.top, 0.91);
                                extra_loose = 0.007;
                            }
                        }
                    }
                    // ribbed bottom hem band
                    if v.pos[1] < hip - t.low + 0.032 {
                        col = shade_(look.top, 0.78);
                    }
                }
                // Tracksuit front zipper & outer sleeve stripe: contoured onto the skinned jacket
                if outfit == 5 {
                    if arm < 0.3 && v.pos[0] > 0.04 && v.pos[2].abs() < 0.011 && v.pos[1] > hip - 0.02 {
                        col = look.trim;
                        extra_loose = 0.002;
                    } else if arm >= 0.3 && arm_q[0].abs() < 0.014 && arm_q[2].abs() > 0.025 {
                        col = look.trim;
                    }
                }
                // Taper long sleeve cuffs snugly toward the wrist so cuffs don't flare into loose rings
                let sleeve_taper = if arm >= 0.3 && t.sleeve > 0.35 && arm_down > t.sleeve - 0.09 {
                    0.55 + 0.45 * ((t.sleeve - arm_down) / 0.09).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                // Guarantee clean clearance over trousers in the waist overlap zone (no z-fighting)
                let mut loose = t.loose * sleeve_taper + extra_loose;
                if v.pos[1] < waist_top + 0.025 && arm < 0.3 {
                    let over_w = ((waist_top + 0.025 - v.pos[1]) / 0.06).clamp(0.0, 1.0);
                    let min_clear = bottom_loose_top * 0.8 + 0.009;
                    loose = loose.max(loose + (min_clear - loose).max(0.0) * over_w);
                }
                Some((loose, col, t.mat))
            })
            .collect();
        cloths.push(Garment { on, drape: t.drape });
    }

    // the skin under a garment, not drawn (a triangle stays if any of its corners is uncovered, so
    // the skin meets the hems); also hide bare feet when wearing shoes/trainers/boots so bare toes
    // never poke through footwear
    let shod = !matches!(outfit, 0 | 1);
    let under: Vec<bool> = (0..skin.len())
        .map(|i| {
            let v = &skin[i];
            let main = v.bones[0] as usize;
            let in_shoe = shod && (B_FOOT.contains(&main) || (B_SHIN.contains(&main) && v.pos[1] < ankle + 0.025));
            in_shoe || cloths.iter().any(|c| c.on[i].is_some())
        })
        .collect();
    let mut out = SkinMeshBuilder { verts: Vec::new(), indices: Vec::new() };
    // (and a gloved fist, under its glove)
    let gloved = look.hands == 0 && !look.agent;
    for t in indices.chunks(3) {
        let hand = gloved && t.iter().all(|&i| mh.marks[i as usize] & 2 != 0);
        if !t.iter().all(|&i| under[i as usize]) && !hand {
            out.indices.extend_from_slice(t);
        }
    }

    // the hair: fitted to the skull (its back, top and sides; not the ears, which stick out, and
    // the hair would come out over them like a bowl)
    let (sc, sr) = ([-0.01f32, 0.03, 0.0], [0.1f32, 0.11, 0.09]);
    let mut reach = [0f32; 3];
    for v in skin.iter().filter(|v| v.bones[0] as usize == B_HEAD && v.weights[0] > 0.95) {
        let q = world(&head_inv, v.pos);
        if q[1] > sc[1] {
            reach[0] = reach[0].max(sc[0] - q[0]);
            reach[1] = reach[1].max(q[1] - sc[1]);
        }
        if q[1] > 0.07 {
            reach[2] = reach[2].max(q[2].abs());
        }
    }
    // (the sides measured above the ears, where the skull is narrowing: as wide there as the
    // procedural head is at its widest)
    let k = [(reach[0] / sr[0]).clamp(0.9, 1.4), (reach[1] / sr[1]).clamp(0.9, 1.4), (reach[2] / (sr[2] * 0.85)).clamp(0.9, 1.3)];
    // Facial hair (beards, mustaches, goatees: shapes below y = -0.02) stays in `over`;
    // scalp hair is generated directly on MakeHuman's fitted skull by `mh_generate_hair`!
    let mut over: Vec<Section> = Vec::new();
    let facial_hair: Vec<_> = hair
        .into_iter()
        .filter(|(_, sh, _, _)| match *sh {
            Shape::Ell { c, .. } => c[1] < -0.02,
            Shape::Cone { a, b, .. } => a[1] < -0.02 && b[1] < -0.02,
            _ => false,
        })
        .collect();
    if !facial_hair.is_empty() {
        let fit = |p: V3| [0, 1, 2].map(|i| sc[i] + (p[i] - sc[i]) * k[i]);
        let parts = facial_hair.into_iter().map(|(bone, sh, col, m)| {
            let sh = match sh {
                Shape::Ell { c, r } => Shape::Ell { c: fit(c), r: [0, 1, 2].map(|i| r[i] * k[i]) },
                Shape::Cone { a, b, ra, rb } => {
                    let g = (k[0] + k[1] + k[2]) / 3.0;
                    Shape::Cone { a: fit(a), b: fit(b), ra: ra * g, rb: rb * g }
                }
                other => other,
            };
            prim((bone, sh, col, m))
        });
        over.push(Section { prims: parts.collect(), cuts: Vec::new(), cell: 0.007, soft: 0.015 });
    }

    // (stubble: the jaw and chin, darkened with the hair's colour)
    if look.facial == 1 && !look.agent {
        for v in skin.iter_mut() {
            let q = world(&head_inv, v.pos);
            let e = [(q[0] - 0.025) / 0.0785, (q[1] + 0.08) / 0.0525, q[2] / 0.076];
            if dot3(e, e) < 1.0 {
                let k = 0.55;
                for c in 0..3 {
                    v.col[c] = v.col[c] * (1.0 - k) + look.hair[c] * 0.9 * k;
                }
            }
        }
    }

    // what it measures where the rigid parts go: the waist at the belt, the chest at the lapels
    // and the pocket (the clothes over it counted), in the chest's frame
    let loose_at = |i: usize| cloths.iter().filter_map(|c| c.on[i].map(|x| x.0)).fold(0f32, f32::max);
    let band = |y: f32| {
        let (mut front, mut back, mut side) = (-9f32, 9f32, 0f32);
        for (i, v) in skin.iter().enumerate() {
            if v.bones.iter().zip(&v.weights).any(|(&b, &w)| w > 0.3 && (B_UPPER.contains(&(b as usize)) || B_FORE.contains(&(b as usize)))) {
                continue;
            }
            let q = world(&torso_inv, v.pos);
            if (q[1] - y).abs() < 0.015 {
                let l = loose_at(i);
                front = front.max(q[0] + l);
                back = back.min(q[0] - l);
                side = side.max(q[2].abs() + l);
            }
        }
        (front, back, side)
    };
    let (wf, wb, ws) = band(0.07);
    let fit = BodyFit { waist: [(wf + wb) / 2.0, (wf - wb) / 2.0, ws], chest: band(0.42).0, belly: band(0.22).0, head: k };

    // the skin, then the clothes made from it (each covered vertex set out along its normal), then
    // the hair
    out.verts = skin;
    let bare = out.verts.len();
    for c in &cloths {
        let mut at = vec![u32::MAX; bare];
        let first = out.verts.len();
        for i in 0..bare {
            if let Some((loose, col, mat)) = c.on[i] {
                at[i] = out.verts.len() as u32;
                let v = out.verts[i];
                out.verts.push(SkinVert { pos: add3(v.pos, mul3(v.nor, loose)), col: [col[0], col[1], col[2], mat], ..v });
            }
        }
        let tris: Vec<[u32; 3]> = indices.chunks(3).filter(|t| t.iter().all(|&i| at[i as usize] != u32::MAX)).map(|t| [t[0], t[1], t[2]]).collect();
        // (draped: smoothed over the body's detail (the muscles under a gi), each pass every
        // vertex halfway to its neighbours' middle; then kept off the skin by at least half its
        // looseness, along the skin's normal, so it never sinks into the body)
        let mut near: Vec<Vec<u32>> = vec![Vec::new(); bare];
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        for t in &tris {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                near[a as usize].push(b);
                near[b as usize].push(a);
                *edges.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        // Track directed boundary edges so we can smooth jagged hems/cuffs/collars along their loops
        // and emit solidified turned-under thickness rims (no hollow paper-thin gaps!).
        let mut edge = vec![false; bare];
        let mut dir_edges: HashMap<(u32, u32), u32> = HashMap::new();
        for t in &tris {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *dir_edges.entry((a, b)).or_default() += 1;
            }
        }
        let mut boundary_edges: Vec<(u32, u32)> = Vec::new();
        let mut b_near: Vec<Vec<u32>> = vec![Vec::new(); bare];
        for &(a, b) in dir_edges.keys() {
            if !dir_edges.contains_key(&(b, a)) {
                edge[a as usize] = true;
                edge[b as usize] = true;
                boundary_edges.push((a, b));
                b_near[a as usize].push(b);
                b_near[b as usize].push(a);
            }
        }
        // Smooth boundary loops gently along their edge so MakeHuman's triangle grid doesn't create
        // sawtooth hems/cuffs/collars, while keeping them at their garment clearance off the skin.
        for _ in 0..3 {
            let was: Vec<V3> = (0..bare).map(|i| if at[i] == u32::MAX { [0.0; 3] } else { out.verts[at[i] as usize].pos }).collect();
            for i in 0..bare {
                if !edge[i] || b_near[i].len() < 2 {
                    continue;
                }
                let mut m = [0.0f32; 3];
                for &j in &b_near[i] {
                    m = add3(m, was[j as usize]);
                }
                m = mul3(m, 1.0 / b_near[i].len() as f32);
                let v = &mut out.verts[at[i] as usize];
                v.pos = add3(v.pos, mul3(sub(m, v.pos), 0.45));
                let (skin_at, n, loose) = (out.verts[i].pos, out.verts[i].nor, c.on[i].unwrap().0);
                let v = &mut out.verts[at[i] as usize];
                let d = dot3(sub(v.pos, skin_at), n);
                if d < loose * 0.65 {
                    v.pos = add3(v.pos, mul3(n, loose * 0.65 - d));
                }
            }
        }
        for _ in 0..c.drape {
            let was: Vec<V3> = (0..bare).map(|i| if at[i] == u32::MAX { [0.0; 3] } else { out.verts[at[i] as usize].pos }).collect();
            for i in 0..bare {
                if at[i] == u32::MAX || near[i].is_empty() || edge[i] {
                    continue;
                }
                let mut m = [0.0f32; 3];
                for &j in &near[i] {
                    m = add3(m, was[j as usize]);
                }
                let m = mul3(m, 1.0 / near[i].len() as f32);
                let v = &mut out.verts[at[i] as usize];
                v.pos = mul3(add3(v.pos, m), 0.5);
                let (skin_at, n, loose) = (out.verts[i].pos, out.verts[i].nor, c.on[i].unwrap().0);
                let v = &mut out.verts[at[i] as usize];
                let d = dot3(sub(v.pos, skin_at), n);
                if d < loose * 0.5 {
                    v.pos = add3(v.pos, mul3(n, loose * 0.5 - d));
                }
            }
        }
        // (its own normals, as draped)
        for v in &mut out.verts[first..] {
            v.nor = [0.0; 3];
        }
        for t in &tris {
            let [a, b, c] = t.map(|i| out.verts[at[i as usize] as usize].pos);
            let n = cross(sub(b, a), sub(c, a));
            for &i in t {
                let v = &mut out.verts[at[i as usize] as usize];
                v.nor = add3(v.nor, n);
            }
        }
        for v in &mut out.verts[first..] {
            v.nor = norm(v.nor);
        }
        out.indices.extend(tris.iter().flat_map(|t| t.map(|i| at[i as usize])));

        // Emit solidified turned-under thickness rims along every garment boundary loop (hems,
        // cuffs, collars, V-necks) so garments look like thick tailored fabric, never paper shells.
        let mut inner_at = vec![u32::MAX; bare];
        for &(a, b) in &boundary_edges {
            for idx in [a, b] {
                if inner_at[idx as usize] == u32::MAX {
                    let sv = out.verts[idx as usize];
                    let ov = out.verts[at[idx as usize] as usize];
                    let loose = c.on[idx as usize].unwrap().0;
                    // Turn cleanly inward toward the skin surface, slightly darkened for hem shadow
                    let inner_pos = add3(sv.pos, mul3(sv.nor, (loose * 0.1).min(0.002)));
                    let rim_nor = norm(sub(inner_pos, ov.pos));
                    let mut col = ov.col;
                    col[0] *= 0.72;
                    col[1] *= 0.72;
                    col[2] *= 0.72;
                    inner_at[idx as usize] = out.verts.len() as u32;
                    out.verts.push(SkinVert { pos: inner_pos, nor: rim_nor, col, ..sv });
                }
            }
            let (oa, ob) = (at[a as usize], at[b as usize]);
            let (ia, ib) = (inner_at[a as usize], inner_at[b as usize]);
            // Winding matches outer surface continuity (directed edge a->b turns under to ib->ia)
            out.indices.extend_from_slice(&[oa, ib, ob, oa, ia, ib]);
        }
    }
    for sec in &over {
        sec.mesh(&mut out);
    }
    // Generate realistic 3D sculpted scalp hair locks for all 9 styles directly on the fitted skull
    let skin_snap: Vec<SkinVert> = out.verts[..bare].to_vec();
    mh_generate_hair(&mut out, &skin_snap, &indices, look, bind, &head_inv, k);

    // Real SDF-meshed seamless footwear on B_FOOT[0..2] for shod outfits: organically blends heel
    // counter, midfoot arch, sloped vamp, rounded toe box, padded collar, and flat sole into one
    // continuous solid shoe (no detached flat skate soles or floating primitive sticks).
    if shod {
        let base_col = match outfit {
            99 => [0.015, 0.015, 0.018],
            4 => [0.024, 0.024, 0.03],
            3 => [0.84, 0.84, 0.82],
            _ => shade_(look.top, 0.65),
        };
        let shoe_mat = if outfit == 99 { M_SHINY } else { M_TWILL };
        for i in 0..2 {
            let ft = B_FOOT[i];
            let sh = B_SHIN[i];
            let mut parts: Vec<(usize, Shape, V3, f32)> = vec![
                // Heel counter & ankle cup
                (ft, Shape::Ell { c: [-0.004, -0.022, 0.0], r: [0.056, 0.048, 0.047] }, base_col, shoe_mat),
                // Midfoot & arch bridge
                (ft, Shape::Cone { a: [0.0, -0.034, 0.0], b: [0.115, -0.044, 0.0], ra: 0.048, rb: 0.046 }, base_col, shoe_mat),
                // Rounded toe box (slightly tapered for dress shoes, fuller for sneakers)
                (
                    ft,
                    Shape::Ell {
                        c: [0.138, -0.046, 0.0],
                        r: if outfit == 99 { [0.068, 0.026, 0.042] } else { [0.062, 0.031, 0.048] },
                    },
                    base_col,
                    shoe_mat,
                ),
                // Padded ankle collar & raised tongue bridging smoothly up the shin/ankle
                (ft, Shape::Cone { a: [-0.004, 0.022, 0.0], b: [0.004, -0.026, 0.0], ra: 0.043, rb: 0.047 }, base_col, shoe_mat),
                (ft, Shape::Ell { c: [0.036, -0.004, 0.0], r: [0.036, 0.026, 0.033] }, base_col, shoe_mat),
            ];
            if outfit == 4 {
                // High-top boxing boot shaft hugging the lower shin
                parts.push((sh, Shape::Cone { a: [0.0, -0.27, 0.0], b: [0.0, -0.44, 0.0], ra: 0.051, rb: 0.046 }, base_col, shoe_mat));
            }
            let cuts = vec![
                // Flat bottom sole cut right at ground level (cuts away y < -0.068 in B_FOOT space)
                prim((ft, Shape::Half { o: [0.0, -0.068, 0.0], n: [0.0, 1.0, 0.0] }, base_col, shoe_mat)),
            ];
            let sec = Section { prims: parts.into_iter().map(prim).collect(), cuts, cell: 0.0085, soft: 0.016 };
            let shoe_start = out.verts.len();
            sec.mesh(&mut out);
            // Paint crisp shoe details (outsole, midsole, collar, accent flash, laces) onto the seamless mesh
            let finv = &bind_inv[ft];
            for v in &mut out.verts[shoe_start..] {
                let q = world(finv, v.pos);
                match outfit {
                    99 => {
                        if q[1] < -0.055 {
                            v.col = [0.022, 0.016, 0.012, M_TWILL];
                        }
                    }
                    4 => {
                        if q[1] < -0.057 {
                            v.col = [0.012, 0.012, 0.014, M_TWILL];
                        } else if q[1] > 0.14 {
                            v.col = [look.accent[0], look.accent[1], look.accent[2], M_SHINY];
                        } else if q[0] > 0.028 && q[2].abs() < 0.017 && q[1] > -0.028 && q[1] < 0.12 {
                            let stripe = ((q[1] * 75.0).sin() > 0.2) as usize;
                            if stripe == 1 {
                                v.col = [0.8, 0.8, 0.78, M_CLOTH];
                            }
                        }
                    }
                    _ => {
                        // Outsole rubber tread
                        let sole_h = -0.057;
                        // Slightly thicker heel midsole tapering sleekly toward the toe
                        let mid_h = -0.039 - (q[0].clamp(0.0, 0.18) / 0.18) * 0.008;
                        if q[1] < sole_h {
                            v.col = [0.024, 0.024, 0.028, M_TWILL];
                        } else if q[1] < mid_h {
                            v.col = [0.86, 0.86, 0.84, M_TWILL];
                        } else if q[1] > 0.005 && q[0] < 0.028 {
                            // Darker padded ankle collar lining
                            let d = shade_(base_col, 0.45);
                            v.col = [d[0], d[1], d[2], M_KNIT];
                        } else if q[2].abs() > 0.032 && q[0] > 0.0 && q[0] < 0.115 && (q[1] + 0.024 - (q[0] - 0.05) * 0.24).abs() < 0.0085 {
                            // Sleek contoured side accent stripe flush on the upper
                            v.col = [look.accent[0], look.accent[1], look.accent[2], M_SHINY];
                        } else if q[0] > 0.035 && q[0] < 0.115 && q[2].abs() < 0.022 && q[1] > -0.028 {
                            // Subtle crisp lace cross-bars across the vamp
                            if ((q[0] - 0.035) * 145.0).sin() > 0.25 {
                                v.col = [0.88, 0.88, 0.86, M_CLOTH];
                            }
                        }
                    }
                }
            }
        }
    }

    let (skin, rest) = out.verts.split_at_mut(bare);
    mh_occlusion(skin, rest);
    SkinMesh { verts: out.verts, indices: out.indices, bind_inv, key: look_key(look), fit: Some(fit) }
}
