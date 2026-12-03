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
    /// the vertices that are the body's (those after it are anchors only: helper vertices
    /// MakeHuman's proxies are fitted to)
    n_body: usize,
    /// MakeHuman's own mouth: its teeth and tongue (see MhProxy)
    proxies: Vec<MhProxy>,
}

/// One of MakeHuman's proxies (a .mhclo: its teeth, its tongue), fitted to the body as MakeHuman
/// fits them: each vertex its three base vertices by their weights, plus its offset scaled by the
/// body's own measures (the distance between two vertices along each axis, over its length then).
struct MhProxy {
    name: String,
    /// x, y, z: (vertex a, vertex b, length)
    scales: [(u16, u16, f32); 3],
    refs: Vec<([u16; 3], [f32; 3], V3)>,
    /// each vertex's colour (sRGB), from its texture
    cols: Vec<[u8; 3]>,
    tris: Vec<[u16; 3]>,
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
    /// the face: a seed for its own mix of MakeHuman's face targets (the nose, the mouth, the chin,
    /// the eyes, the ears, the cheeks, the brows, the head's shape; see `face_mix`); 0 none,
    /// MakeHuman's average face
    pub face: u32,
}

impl Default for BodyShape {
    fn default() -> Self {
        BodyShape { age: 25.0, gender: 0.5, muscle: 0.5, weight: 0.5, height: 0.5, african: 1.0 / 3.0, asian: 1.0 / 3.0, caucasian: 1.0 / 3.0, face: 0 }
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
/// the mouth's corners, where the lips meet (in files baked with them: 23 joints, not 21)
const MJ_MOUTH: [usize; 2] = [21, 22];
const MH_JOINTS: usize = 23;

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

/// Maps one raw MakeHuman bone name to our fighter rig's: its spine (pelvis, the lumbar spine onto
/// the abdomen, the thoracic onto the chest) and neck as a body's.
fn mh_fold_bone(bone: &str) -> [(usize, f32); 2] {
    let side = if bone.ends_with(".L") { 0 } else { 1 };
    let name = bone.split('.').next().unwrap_or(bone);
    if matches!(bone, "root" | "spine05") || name == "pelvis" {
        return [(B_HIP, 1.0), (0, 0.0)];
    }
    if bone == "spine04" {
        return [(B_BELLY, 0.65), (B_HIP, 0.35)];
    }
    if bone == "spine03" {
        return [(B_BELLY, 1.0), (0, 0.0)];
    }
    if bone == "spine02" {
        return [(B_TORSO, 0.6), (B_BELLY, 0.4)];
    }
    if bone == "neck01" {
        return [(B_NECK, 0.5), (B_TORSO, 0.5)];
    }
    if bone == "neck03" {
        return [(B_NECK, 0.5), (B_HEAD, 0.5)];
    }
    if name == "clavicle" {
        return [(B_CLAV[side], 1.0), (0, 0.0)];
    }
    if name == "shoulder01" {
        return [(B_SCAP[side], 1.0), (0, 0.0)];
    }
    if bone == "spine01" || name == "breast" {
        return [(B_TORSO, 1.0), (0, 0.0)];
    }
    if bone == "neck02" {
        return [(B_NECK, 1.0), (0, 0.0)];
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
    // (each arm's axis in MakeHuman's A-pose, the joint to the elbow; and the way from it, across
    // the arm, towards the body: its armpit's side)
    let arm_axis = [0, 1].map(|s| norm(sub(joints[MJ_ELBOW[s]], ghs[s])));
    let arm_in = [0, 1].map(|s| {
        let a = arm_axis[s];
        let c = norm([-a[1], a[0], 0.0]);
        if c[0] * ghs[s][0] < 0.0 { c } else { mul3(c, -1.0) }
    });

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

        // The shoulder, as a game rig weights it. The shoulder blade's own skin fades in from the
        // spine out to the shoulder (the trapezius by the neck stays with the chest: turned with
        // the blade it folded through itself). And the arm takes the skin below and inside its
        // joint (the armpit, the side of the chest, the lats) only from the armpit's crease down
        // the arm: MakeHuman's weights, made in its A-pose, run the arm a long way down the side of
        // the chest, and all of that swung out with an arm raised overhead, the chest's side
        // ballooning into wings. Above and outside the joint (the deltoid, the cap of the shoulder)
        // the arm keeps its skin: it lifts with the arm, as it does.
        let p = verts[i];
        for side in 0..2 {
            let gh = ghs[side];
            let lat = ease(((p[0] / gh[0] - 0.35) / 0.4).clamp(0.0, 1.0));
            let w_sc = folded[i][B_SCAP[side]];
            if w_sc > 0.0 {
                folded[i][B_SCAP[side]] = w_sc * lat;
                folded[i][B_TORSO] += w_sc * (1.0 - lat);
            }
            // Keep clavicle influence on the collarbone and outer shoulder, but fade it smoothly
            // into B_TORSO across the front chest so raising the arms overhead never shears across
            // MakeHuman's breast.L/R (B_TORSO) island and pulls the surrounding chest up around it.
            let w_cl = folded[i][B_CLAV[side]];
            if w_cl > 0.0 {
                let hi = ease(((p[1] - (gh[1] - 0.35)) / 0.55).clamp(0.0, 1.0));
                let out_lat = ease(((p[0] / gh[0] - 0.65) / 0.30).clamp(0.0, 1.0));
                let keep_cl = hi.max(out_lat);
                folded[i][B_CLAV[side]] = w_cl * keep_cl;
                folded[i][B_TORSO] += w_cl * (1.0 - keep_cl);
            }
            let u = folded[i][B_UPPER[side]];
            if u <= 0.0 {
                continue;
            }
            let rel = sub(p, gh);
            let t = dot3(rel, arm_axis[side]);
            let radial = sub(rel, mul3(arm_axis[side], t));
            let r = len3(radial);
            if r < 1e-4 {
                continue;
            }
            // (how much it's on the armpit's side of the arm, not the deltoid's)
            let inside = ease(((dot3(radial, arm_in[side]) / r - 0.15) / 0.5).clamp(0.0, 1.0));
            // (how far down the arm: none at the joint, all of MakeHuman's by 7.5 cm along)
            let along = ease(((t - 0.05) / 0.7).clamp(0.0, 1.0));
            let keep = 1.0 - inside * (1.0 - along);
            let moved = u * (1.0 - keep);
            folded[i][B_UPPER[side]] = u - moved;
            folded[i][B_TORSO] += moved;
        }
        // Smooth B_TORSO <-> B_HEAD transition across the neck (including the back of the neck,
        // where MakeHuman's raw neck01 meets head directly with no neck02 overlap), so nodding or
        // turning the head bends the nape smoothly instead of pinching a hard seam.
        let neck_y = joints[MJ_NECK][1];
        let head_y = joints[MJ_HEAD][1];
        // (the neck's column only: not the face in front of it, the chin, the lips, the mouth's
        // inside, which are the head's, and the jaw's, wholly; given the torso they stayed behind
        // as the head turned, the lips tearing and the teeth slipping out of line)
        // (fading out smoothly towards the face, and with what the jaw and the mouth move: a hard
        // edge there would shear the throat as the head turns)
        let jawed = ((folded[i][B_JAW] + folded[i][B_MOUTH[0]] + folded[i][B_MOUTH[1]]) / 0.35).clamp(0.0, 1.0);
        let face = ((p[2] - joints[MJ_NECK][2] - 0.55) / 0.3).clamp(0.0, 1.0).max(jawed);
        if p[1] >= neck_y - 0.1 && p[1] <= head_y + 0.25 && face < 1.0 {
            let w_th = folded[i][B_TORSO] + folded[i][B_HEAD];
            if w_th > 0.5 {
                let u = ((p[1] - neck_y) / (head_y - neck_y).max(0.2)).clamp(0.0, 1.0);
                let hb = ease(u) + (1.0 - ease(u)) * face;
                // (towards the front, as MakeHuman has it: its head's share kept)
                let hb = hb.max(folded[i][B_HEAD] / w_th * face);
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

    // Smooth bone weights across the front chest/pectoral zone (6 Laplacian passes) so MakeHuman's
    // breast.L/R (100% B_TORSO) vertices never form a sharp island inside surrounding clavicle /
    // scapula / upper-arm weights when the arms are raised overhead!
    let chest_zone: Vec<usize> = (0..nv)
        .filter(|&i| {
            let p = verts[i];
            let sh_y = 0.5 * (ghs[0][1] + ghs[1][1]);
            let sh_x = ghs[0][0].abs().max(ghs[1][0].abs());
            p[2] > 0.0 && p[1] > sh_y - 2.4 && p[1] < sh_y + 0.15 && p[0].abs() < sh_x * 0.88
        })
        .collect();
    for _ in 0..6 {
        let snap = folded.clone();
        for &i in &chest_zone {
            if adj[i].is_empty() {
                continue;
            }
            if adj[i].iter().any(|&nb| (0..BONES).any(|b| !is_sh_bone(b) && snap[nb][b] > 0.05)) {
                continue;
            }
            let inv_n = 0.5 / adj[i].len() as f32;
            let mut acc = [0.0f32; BONES];
            for b in 0..BONES {
                acc[b] = snap[i][b] * 0.5;
            }
            for &nb in &adj[i] {
                for b in 0..BONES {
                    acc[b] += snap[nb][b] * inv_n;
                }
            }
            folded[i] = acc;
        }
    }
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
    if !matches!(version, 2..=4) || !(nj == MH_JOINTS || nj == 21) || nv == 0 || nv > 65535 {
        return Err(format!("an unexpected body file (version {version}, {nv} vertices, {nj} joints)"));
    }
    let f32s = |s: &[u8]| -> Vec<f32> { s.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    let v3s = |f: Vec<f32>| -> Vec<V3> { f.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect() };

    let mut n_body = nv;
    let (mut verts, bones, weights, marks, tris, joints, open_hand_deltas) = if version >= 3 {
        let nbones = u32::from_le_bytes(take(4)?.try_into().unwrap()) as usize;
        if version == 4 {
            n_body = (u32::from_le_bytes(take(4)?.try_into().unwrap()) as usize).min(nv);
        }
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
    let mut proxies = Vec::new();
    if version == 4 {
        let u32_ = |s: &[u8]| u32::from_le_bytes(s.try_into().unwrap());
        let n = u32_(take(4)?) as usize;
        for _ in 0..n {
            let len = take(1)?[0] as usize;
            let name = String::from_utf8_lossy(take(len)?).into_owned();
            let mut scales = [(0u16, 0u16, 1f32); 3];
            for sc in &mut scales {
                let s = take(12)?;
                *sc = (u32_(&s[0..4]) as u16, u32_(&s[4..8]) as u16, f32::from_le_bytes(s[8..12].try_into().unwrap()));
            }
            let np = u32_(take(4)?) as usize;
            let mut refs = Vec::with_capacity(np);
            for _ in 0..np {
                let r = take(36)?;
                let f = |k: usize| f32::from_le_bytes(r[12 + k * 4..16 + k * 4].try_into().unwrap());
                refs.push(([0, 1, 2].map(|k| u32_(&r[k * 4..k * 4 + 4]) as u16), [f(0), f(1), f(2)], [f(3), f(4), f(5)]));
            }
            let cols = take(np * 3)?.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
            let nt = u32_(take(4)?) as usize;
            let tris: Vec<[u16; 3]> = take(nt * 6)?.chunks_exact(6).map(|c| [0, 1, 2].map(|k| u16::from_le_bytes([c[k * 2], c[k * 2 + 1]]))).collect();
            let bad = refs.iter().any(|r| r.0.iter().any(|&i| i as usize >= nv)) || scales.iter().any(|s| s.0 as usize >= nv || s.1 as usize >= nv) || tris.iter().flatten().any(|&i| i as usize >= np);
            if bad {
                return Err(format!("proxy {name} refers to a vertex that isn't there"));
            }
            proxies.push(MhProxy { name, scales, refs, cols, tris });
        }
    }
    Ok(MhBody { verts, bones, weights, marks, tris, joints, targets, open_hand_deltas, n_body, proxies })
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
    let mut mix: Vec<(usize, f32)> = want
        .into_iter()
        .filter(|(_, w)| *w > 1e-4)
        .filter_map(|(name, w)| mh.targets.iter().position(|t| t.name == name).map(|k| (k, w)))
        .collect();
    mix.extend(face_mix(mh, b.face));
    mix
}

/// A face of its own, from `seed` (0: none): MakeHuman's face modifiers, each a set of targets
/// (`face/<part>/<what>-<option>`: a nose's width narrower or wider, a chin's prominence, the head
/// oval or square…), each set given one of its options, or none, by a small amount, most small,
/// a few marked (a strong nose, wide-set eyes): everyone's features their own, none grotesque. The
/// two sides alike (a left eye's modifier the same as the right's), a little apart, as faces are.
fn face_mix(mh: &MhBody, seed: u32) -> Vec<(usize, f32)> {
    if seed == 0 {
        return Vec::new();
    }
    // (each modifier's options, by its name less the last part: "nose-width-decr", "nose-width-incr")
    let mut sets: Vec<(String, Vec<usize>)> = Vec::new();
    for (k, t) in mh.targets.iter().enumerate() {
        let Some(rest) = t.name.strip_prefix("face/") else { continue };
        let set = rest.rsplit_once('-').map_or(rest, |(a, _)| a).to_string();
        match sets.iter_mut().find(|(n, _)| *n == set) {
            Some((_, v)) => v.push(k),
            None => sets.push((set, vec![k])),
        }
    }
    let h = |s: &str, i: u32| {
        let mut x = seed ^ 0x9E37_79B9;
        for b in s.bytes() {
            x = (x ^ b as u32).wrapping_mul(0x0100_0193);
        }
        hash(x ^ i.wrapping_mul(0x27D4_EB2F))
    };
    // (one or two features that make the face: a big nose, a heavy jaw, wide-set eyes, a
    // prominent chin, full lips, strong cheekbones; a little more than the rest)
    const DEFINING: [&str; 12] = ["nose/nose-scale", "nose/nose-nostrils-width", "nose/nose-hump", "chin/chin-prominent", "chin/chin-width", "chin/chin-bones", "mouth/mouth-lowerlip-volume", "mouth/mouth-upperlip-volume", "cheek/l-cheek-bones", "nose/nose-curve", "eyes/l-eye-eyefold-angle", "cheek/l-cheek-volume"];
    let defining = [DEFINING[(h("defining", 1) * 12.0) as usize % 12], DEFINING[(h("defining", 2) * 12.0) as usize % 12]];
    let mut out = Vec::new();
    for (set, opts) in &sets {
        // (a side's modifier given its other side's value: "eyes/r-eye-height" as "eyes/l-eye-height")
        let both = set.replace("/r-", "/l-");
        // (not the eyes moved or scaled in their sockets: the eyeballs are their own, and the lids
        // would leave them)
        if ["eyes/l-eye-trans", "eyes/l-eye-scale", "eyes/l-eye-push"].iter().any(|e| both.starts_with(e)) {
            continue;
        }
        // (nor the head's own shape, size, age or place, nor the forehead's height: the skull's
        // the body's; a face is its features. Grown, aged or reshaped, a head looks a child's or a
        // caricature's, not another man's)
        if ["head/", "forehead/forehead-scale-vert", "forehead/forehead-nubian"].iter().any(|e| both.starts_with(e)) {
            continue;
        }
        let marked = defining.iter().any(|d| both.starts_with(d));
        if !marked && h(&both, 1) < 0.4 {
            continue;
        }
        // (how much: a little, a defining feature a little more; the head's shape barely (pushed, it's a caricature);
        // a side a touch off the other)
        let u = h(&both, 2);
        let mut amount = if marked { 0.45 + 0.1 * u } else { 0.15 + 0.25 * u };
        if both.starts_with("head/") {
            amount = amount.min(0.2);
        }
        if set.contains("/r-") {
            amount *= 0.92 + 0.16 * h(set, 4);
        }
        let opt = opts[(h(&both, 5) * opts.len() as f32) as usize % opts.len()];
        out.push((opt, amount.min(1.0)));
    }
    out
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
/// The mouth MakeHuman made (its proxies), fitted: vertices and triangles.
/// How far down the arm (from the shoulder joint, along the upper arm) outfit 0's gi sleeves reach.
const GI_SHORT_SLEEVE: f32 = 0.2;

/// Whether the loaded MakeHuman body pack includes the CC0 karate gi proxy meshes (`gi_top` & `gi_pants`).
fn has_cc0_gi() -> bool {
    MH_BODY.with(|b| {
        b.borrow()
            .as_ref()
            .is_some_and(|m| m.proxies.iter().any(|p| p.name == "gi_top") && m.proxies.iter().any(|p| p.name == "gi_pants"))
    })
}

type Mouth = (Vec<SkinVert>, Vec<u32>);
type GiProxies = Vec<(Vec<SkinVert>, Vec<u32>)>;

fn mh_skin(mh: &MhBody, look: &Look, bind: &[M4; BONES]) -> (Vec<SkinVert>, Vec<u32>, V3, Mouth, GiProxies, Option<f32>) {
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
    // (the head sized by the body's own joints, without the face's: a face changes its shape, never
    // the head's size, as moving its eyes or its crown would by the head's fit)
    let plain = mh_joints(mh, &mh_mix(mh, &BodyShape { face: 0, ..look.body }));
    let fat = mh_fat(mh, look);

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
        let eyes = mid3(plain[MJ_EYE[0]], plain[MJ_EYE[1]]);
        let rig_eyes = world(&bind[B_HEAD], [0.083, 0.01, 0.0]);
        let rig_crown = world(&bind[B_HEAD], [0.0, 0.14, 0.0]);
        let head = Fit::Head { from: eyes, to: rig_eyes, s: (rig_crown[1] - rig_eyes[1]) / (plain[MJ_CROWN][1] - eyes[1]) };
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
        // (the abdomen and the neck: placed as the trunk's, which blends into the head's up the
        // neck already)
        fits.extend((0..2).map(|_| chest.clone()));
        // (in the rig's bone order: hip, torso, head, then each leg's thigh, shin, foot, then each
        // arm's upper and fore, then the collarbones, then the shoulder blades, the face's bones,
        // the abdomen, the neck)
        debug_assert_eq!(fits.len(), BONES);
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
            SkinVert { pos, nor: [0.0; 3], col: [0.0; 4], bones: bs.map(|b| b as f32), weights: ws.map(|w| w as f32 / 255.0), corr: NO_CORR, fold: [fat[i], 0.0, 0.0, 0.0], hair: NO_HAIR }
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
                .filter(|&k| matches!(v.bones[k] as usize, B_TORSO | B_BELLY | B_HIP | 13 | 14 | 15 | 16))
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
                // 1. Prominent Rectus Abdominis (6-pack abs) + Linea Alba + Tendinous Intersections:
                if q[1] > 0.05 && q[1] < 0.37 && az < 0.13 {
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
                    q[0] += (0.014 * ab_blocks * ab_z - 0.005 * linea - 0.004 * inter) * masc * musc * front;
                }

                // 2. External Obliques & Iliac V-taper (lateral abdomen, y ~ 0.08..0.32, az ~ 0.11..0.18)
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

        // Preserve MakeHuman's natural broad male pectorals, while erasing the dense 3D nipple
        // clusters (~40 tiny vertices packed in 1.5 cm) and the small rounded breast mounds under
        // them: triangle-area weighting prevents the dense nipple cluster from outvoting the chest
        // around it, and a tighter kernel targeted to the nipple/lower-breast band keeps the upper
        // and outer pectoral volume intact.
        let qs: Vec<V3> = out.iter().take(mh.n_body).map(|v| world(&torso_inv, v.pos)).collect();
        let mut v_area = vec![0.0f32; qs.len()];
        for t in &mh.tris {
            let [a, b, c] = t.map(|idx| idx as usize);
            if a < qs.len() && b < qs.len() && c < qs.len() {
                let ab = sub(qs[b], qs[a]);
                let ac = sub(qs[c], qs[a]);
                let area = 0.5 * len3(cross(ab, ac)) / 3.0;
                v_area[a] += area;
                v_area[b] += area;
                v_area[c] += area;
            }
        }
        let weight: Vec<f32> = qs
            .iter()
            .map(|q| {
                let az = q[2].abs();
                if q[0] <= 0.02 {
                    return 0.0;
                }
                let across = ((az - 0.025) / 0.03).clamp(0.0, 1.0) * (1.0 - ((az - 0.135) / 0.035).clamp(0.0, 1.0));
                let down_up = ((q[1] - 0.33) / 0.05).clamp(0.0, 1.0) * (1.0 - ((q[1] - 0.49) / 0.05).clamp(0.0, 1.0));
                masc * across * down_up
            })
            .collect();
        let region: Vec<usize> = (0..qs.len())
            .filter(|&i| {
                weight[i] > 0.0 || {
                    let q = qs[i];
                    q[0] > 0.02 && q[2].abs() < 0.22 && q[1] > 0.27 && q[1] < 0.57
                }
            })
            .collect();
        let mut depth: Vec<f32> = qs.iter().map(|q| q[0]).collect();
        for _ in 0..3 {
            let was = depth.clone();
            for &i in &region {
                if weight[i] <= 0.0 {
                    continue;
                }
                let (yi, zi) = (qs[i][1], qs[i][2]);
                let (mut sum, mut wsum) = (0.0f32, 0.0f32);
                for &j in &region {
                    let (dy, dz) = (qs[j][1] - yi, qs[j][2] - zi);
                    let d2 = dy * dy + dz * dz;
                    if d2 < 0.038 * 0.038 {
                        let w = v_area[j] * (-d2 / (2.0 * 0.017 * 0.017)).exp();
                        sum += was[j] * w;
                        wsum += w;
                    }
                }
                if wsum > 0.0 {
                    depth[i] = sum / wsum;
                }
            }
        }
        for (i, v) in out.iter_mut().enumerate().take(qs.len()) {
            let k = weight[i];
            if k <= 0.0 {
                continue;
            }
            let q = qs[i];
            let mut p = q;
            p[0] = q[0] + (depth[i] - q[0]) * k;
            v.pos = world(torso_m, p);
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
                    .filter(|&k| matches!(v.bones[k] as usize, B_TORSO | B_BELLY) || B_SCAP.contains(&(v.bones[k] as usize)) || B_CLAV.contains(&(v.bones[k] as usize)))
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
    // the eyebrows, in the skin's own colour, on the brow ridge above each of MakeHuman's eyes (as
    // a game's face paints them in its texture; boxes set on the rig's head floated off this face
    // or sank into it, a fair-haired one's showing as patches): each an arch, fullest at its
    // inner end, highest a little outward, tapering to its tail, a shade darker than the hair; on
    // the skin, so the brows' bones move them with the expression
    let head_inv = invert(&bind[B_HEAD]);
    let eyes = [0, 1].map(|k| world(&head_inv, fit_of(B_HEAD).apply(joint(MJ_EYE[k]))));
    let brow = [look.hair[0] * 0.6, look.hair[1] * 0.58, look.hair[2] * 0.56];
    for v in out.iter_mut().take(mh.n_body) {
        let q = world(&head_inv, v.pos);
        for e in &eyes {
            let side = if e[2] < 0.0 { -1.0 } else { 1.0 };
            let u = (q[2] - e[2]) * side;
            if !(-0.02..0.03).contains(&u) || q[0] < e[0] - 0.012 {
                continue;
            }
            let arch = 0.017 + 0.004 * (1.0 - ((u - 0.004) / 0.022).powi(2)).max(0.0);
            let half = 0.0042 - 0.002 * ((u + 0.016) / 0.042).clamp(0.0, 1.0);
            let dy = (q[1] - e[1] - arch).abs();
            let band = 1.0 - ((dy - half * 0.6) / (half * 0.7)).clamp(0.0, 1.0);
            let ends = ((u + 0.018) / 0.006).clamp(0.0, 1.0) * (1.0 - ((u - 0.02) / 0.007).clamp(0.0, 1.0));
            let w = 0.85 * band * ends;
            if w > 0.0 {
                for c in 0..3 {
                    v.col[c] = v.col[c] * (1.0 - w) + brow[c] * w;
                }
            }
        }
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
    // MakeHuman's mouth: each proxy's vertices placed as MakeHuman places them (their base
    // vertices by their weights, the offset scaled by this body's measures), then by the bones of
    // the base vertex they follow most (the head's for the upper teeth, the jaw's for the lower
    // and the tongue), as the skin is
    let mut mouth: Mouth = (Vec::new(), Vec::new());
    let mut gi_proxies: GiProxies = Vec::new();
    let want_gi = !look.agent && matches!(look.outfit, 0 | 1);
    for px in &mh.proxies {
        if matches!(px.name.as_str(), "gi_top" | "gi_pants") {
            if !want_gi {
                continue;
            }
            let sc: [f32; 3] = [0, 1, 2].map(|a| {
                let (i, j, l) = px.scales[a];
                (verts[i as usize][a] - verts[j as usize][a]).abs() / l.max(1e-6)
            });
            // Identify connected mesh components so `gi_top`'s sculpted belt & buckle are colored
            // cleanly in `look.belt` with zero color bleed onto the tunic fabric (`look.gi`).
            let nv = px.refs.len();
            let mut is_belt = vec![false; nv];
            let mut is_ring = vec![false; nv];
            if px.name == "gi_top" && nv > 0 {
                let mut adj: Vec<Vec<usize>> = vec![Vec::new(); nv];
                for t in &px.tris {
                    for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                        adj[a as usize].push(b as usize);
                        adj[b as usize].push(a as usize);
                    }
                }
                let mut seen = vec![false; nv];
                let mut comps: Vec<Vec<usize>> = Vec::new();
                for start in 0..nv {
                    if seen[start] {
                        continue;
                    }
                    let mut q = vec![start];
                    let mut c = Vec::new();
                    seen[start] = true;
                    while let Some(u) = q.pop() {
                        c.push(u);
                        for &nb in &adj[u] {
                            if !seen[nb] {
                                seen[nb] = true;
                                q.push(nb);
                            }
                        }
                    }
                    comps.push(c);
                }
                comps.sort_by_key(|c| std::cmp::Reverse(c.len()));
                // Largest component = tunic + skirt; smaller components = sculpted belt/tail & ring
                for (ci, comp) in comps.iter().enumerate().skip(1) {
                    for &idx in comp {
                        if ci == 1 {
                            is_belt[idx] = true;
                        } else {
                            is_ring[idx] = true;
                        }
                    }
                }
            }
            let mut pverts: Vec<SkinVert> = Vec::with_capacity(nv);
            for (k, (r, w, off)) in px.refs.iter().enumerate() {
                let mut p = [off[0] * sc[0], off[1] * sc[1], off[2] * sc[2]];
                for m in 0..3 {
                    p = add3(p, mul3(verts[r[m] as usize], w[m]));
                }
                let main = r[(0..3).max_by(|&a, &b| w[a].total_cmp(&w[b])).unwrap_or(0)] as usize;
                let (bs, ws) = (mh.bones[main], mh.weights[main]);
                let mut pos = [0.0; 3];
                for j in 0..4 {
                    if ws[j] > 0 {
                        pos = add3(pos, mul3(fit_of(bs[j] as usize).apply(p), ws[j] as f32 / 255.0));
                    }
                }
                let (col, mat) = if is_ring[k] {
                    (look.belt, M_SHINY)
                } else if is_belt[k] {
                    (look.belt, M_TWILL)
                } else {
                    (look.gi, M_CLOTH)
                };
                pverts.push(SkinVert {
                    pos,
                    nor: [0.0; 3],
                    col: [col[0], col[1], col[2], mat],
                    bones: bs.map(|b| b as f32),
                    weights: ws.map(|ww| ww as f32 / 255.0),
                    corr: NO_CORR,
                    // (the cloth over the body moves with its flesh: its fat, the body's under it)
                    fold: [(0..3).map(|m| fat[r[m] as usize] * w[m]).sum::<f32>().max(0.0), 0.0, 0.0, 0.0],
                    hair: NO_HAIR,
                });
            }
            let mut pidx: Vec<u32> = Vec::with_capacity(px.tris.len() * 3);
            for t in &px.tris {
                let [a, b, c] = t.map(|i| i as usize);
                let n = cross(sub(pverts[b].pos, pverts[a].pos), sub(pverts[c].pos, pverts[a].pos));
                for i in [a, b, c] {
                    pverts[i].nor = add3(pverts[i].nor, n);
                }
                pidx.extend_from_slice(&[a as u32, b as u32, c as u32]);
            }
            for v in &mut pverts {
                v.nor = norm(v.nor);
            }
            // Keep `gi_pants` cleanly tucked inside `gi_top`'s belted waist & skirt so the trouser
            // waistband/glutes never poke through the back of the tunic or black belt!
            if px.name == "gi_pants" {
                let hip_y = o(&bind[B_HIP])[1];
                for v in &mut pverts {
                    if v.pos[1] > hip_y - 0.16 {
                        let tuck = ((v.pos[1] - (hip_y - 0.16)) / 0.18).clamp(0.0, 1.0);
                        v.pos = sub(v.pos, mul3(v.nor, 0.018 * tuck));
                    }
                }
                // Drop trouser triangles completely hidden above the belt line
                let keep_y = hip_y + 0.02;
                let mut kept = Vec::with_capacity(pidx.len());
                for t in pidx.chunks_exact(3) {
                    if t.iter().any(|&i| pverts[i as usize].pos[1] < keep_y) {
                        kept.extend_from_slice(t);
                    }
                }
                pidx = kept;
            } else if px.name == "gi_top" {
                // (a gi is heavy cotton: it doesn't show the abs and pecs under it, as the tunic,
                // fitted to the body's every contour, did. Its cloth is smoothed (Taubin, so it
                // keeps its size: the skirt's ragged front hem with it) and stood a little off the
                // body; the belt and the bands just above and below it stay where they are, so the
                // cloth never passes through it)
                let belt: Vec<f32> = (0..nv).filter(|&k| is_belt[k]).map(|k| pverts[k].pos[1]).collect();
                if !belt.is_empty() {
                    let belt_y = belt.iter().sum::<f32>() / belt.len() as f32;
                    let free: Vec<f32> = (0..nv).map(|k| if is_belt[k] || is_ring[k] { 0.0 } else { (((pverts[k].pos[1] - belt_y).abs() - 0.03) / 0.06).clamp(0.0, 1.0) }).collect();
                    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); nv];
                    for t in pidx.chunks_exact(3) {
                        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                            adj[a as usize].push(b as usize);
                            adj[b as usize].push(a as usize);
                        }
                    }
                    for k in 0..40 {
                        let lam = if k % 2 == 0 { 0.55 } else { -0.58 };
                        let prev: Vec<V3> = pverts.iter().map(|v| v.pos).collect();
                        for i in 0..nv {
                            if free[i] <= 0.0 || adj[i].is_empty() {
                                continue;
                            }
                            let mid = mul3(adj[i].iter().fold([0.0f32; 3], |a, &j| add3(a, prev[j])), 1.0 / adj[i].len() as f32);
                            pverts[i].pos = add3(prev[i], mul3(sub(mid, prev[i]), lam * free[i]));
                        }
                    }
                    for i in 0..nv {
                        pverts[i].pos = add3(pverts[i].pos, mul3(pverts[i].nor, 0.004 * free[i]));
                    }
                    for v in &mut pverts {
                        v.nor = [0.0; 3];
                    }
                    for t in pidx.chunks_exact(3) {
                        let [a, b, c] = [t[0], t[1], t[2]].map(|i| i as usize);
                        let n = cross(sub(pverts[b].pos, pverts[a].pos), sub(pverts[c].pos, pverts[a].pos));
                        for i in [a, b, c] {
                            pverts[i].nor = add3(pverts[i].nor, n);
                        }
                    }
                    for v in &mut pverts {
                        v.nor = norm(v.nor);
                    }
                }
                // Lift the sculpted belt & buckle slightly proud so the black belt stays unbroken all around
                for (k, v) in pverts.iter_mut().enumerate() {
                    if is_belt[k] || is_ring[k] {
                        v.pos = add3(v.pos, mul3(v.nor, 0.005));
                    }
                }
            }
            gi_proxies.push((pverts, pidx));
            continue;
        }
        let first = mouth.0.len() as u32;
        let sc: [f32; 3] = [0, 1, 2].map(|a| {
            let (i, j, l) = px.scales[a];
            (verts[i as usize][a] - verts[j as usize][a]).abs() / l.max(1e-6)
        });
        // (the tongue a little lower, lying in the floor of the mouth: at MakeHuman's own height its
        // top showed as a pink strip between the teeth whenever the jaw dropped)
        let shift = if px.name == "tongue" { [0.0, -0.05, -0.03] } else { [0.0; 3] };
        for (k, (r, w, off)) in px.refs.iter().enumerate() {
            let mut p = add3([off[0] * sc[0], off[1] * sc[1], off[2] * sc[2]], shift);
            for m in 0..3 {
                p = add3(p, mul3(verts[r[m] as usize], w[m]));
            }
            // (rigid, as teeth are: wholly on the jaw if what it hangs on follows the jaw most,
            // else wholly on the head; MakeHuman's helpers carry some of the neck, which would
            // leave the upper teeth behind as the head turns)
            let main = r[(0..3).max_by(|&a, &b| w[a].total_cmp(&w[b])).unwrap_or(0)] as usize;
            let (bs, ws) = (mh.bones[main], mh.weights[main]);
            let jaw: u32 = (0..4).filter(|&q| bs[q] as usize == B_JAW).map(|q| ws[q] as u32).sum();
            let bone = if jaw * 2 >= 255 { B_JAW } else { B_HEAD };
            let pos = fit_of(bone).apply(p);
            let mut c = px.cols[k].map(|v| (v as f32 / 255.0).powf(2.2));
            if px.name == "teeth" {
                // (the enamel brighter than its texture's shaded grey; the gums as they are)
                let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
                if hi - lo < 0.25 * hi {
                    c = c.map(|v| (v * 1.9).min(0.8));
                }
            }
            mouth.0.push(SkinVert { pos, nor: [0.0; 3], col: [c[0], c[1], c[2], M_SKIN], bones: [bone as f32, 0.0, 0.0, 0.0], weights: [1.0, 0.0, 0.0, 0.0], corr: NO_CORR, fold: NO_FOLD, hair: NO_HAIR });
        }
        for t in &px.tris {
            let [a, b, c] = t.map(|i| first as usize + i as usize);
            let n = cross(sub(mouth.0[b].pos, mouth.0[a].pos), sub(mouth.0[c].pos, mouth.0[a].pos));
            for i in [a, b, c] {
                mouth.0[i].nor = add3(mouth.0[i].nor, n);
            }
            mouth.1.extend_from_slice(&[a as u32, b as u32, c as u32]);
        }
        let _ = &px.name;
    }
    for v in &mut mouth.0 {
        v.nor = norm(v.nor);
    }
    // (the anchors, no part of the skin)
    out.truncate(mh.n_body);
    // (how far out the mouth's corners are, in the head's frame, where the file has them)
    let corner = (joints.len() > MJ_MOUTH[1]).then(|| {
        let head_inv = invert(&bind[B_HEAD]);
        MJ_MOUTH.iter().map(|&j| world(&head_inv, fit_of(B_HEAD).apply(joint(j)))[2].abs()).sum::<f32>() * 0.5
    });
    (out, indices, neck, mouth, gi_proxies, corner)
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
        if on(v, &[B_TORSO, B_BELLY, B_HIP, B_CLAV[0], B_CLAV[1], B_SCAP[0], B_SCAP[1]]) > 0.55 {
            let qt = world(&inv[B_TORSO], v.pos);
            let az = qt[2].abs();
            let side_i = if qt[2] < 0.0 { 0usize } else { 1usize };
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
    /// a neckline: how far each skin vertex is below it (positive: covered), to lay the garment's
    /// edge exactly along it rather than along the mesh's triangles
    collar: Option<Vec<f32>>,
    /// how much it drapes (smoothing passes): a gi hangs over the muscles, a T-shirt shows them a
    /// little, jeans hug them
    drape: u32,
}

/// Generates realistic, layered 3D sculpted hair directly onto MakeHuman's fitted skull:
/// a snug hairline cap derived from the scalp vertices plus style-specific tapered 3D hair locks
/// with root-to-tip shading (darker at the roots, brighter sheen along the locks) for all 9 styles.
/// The old facial hair, shapes placed for the procedural head (see `mh_facial_hair`): off.
const MH_BLOB_BEARDS: bool = false;

/// Facial hair made from the face itself, wherever its features are (`look.facial`: 1 stubble, 2 a
/// full beard, 3 a moustache, 4 a moustache and goatee). The mouth is found from its lips (MakeHuman's
/// lip vertices, `marks`): their top and bottom, their corners, how far forward. Each style is a
/// region of the face's skin by them, its edges soft: the full beard in front of the ears, below a
/// cheek line rising to them, down under the chin to the throat; the moustache a band from the
/// upper lip up to under the nose, out past the corners; the goatee from under the lower lip over
/// the chin; and never over the lips or the mouth's opening. As real games' facial hair is at
/// this cost: stubble a texture, the skin's own (each skin vertex's density, `SkinVert::hair`, the
/// shader's dots of the hair's colour), and under a beard its shadow; the beards themselves
/// shells, layers of the face's own triangles in the region set out along their normals, each
/// layer's hairs the ones that reach it (the shader keeps a pixel where a hair grows that long),
/// skinned as the skin under them, so they move with the jaw.
fn mh_facial_hair(out: &mut SkinMeshBuilder, bare: usize, indices: &[u32], marks: &[u8], look: &Look, bind: &[M4; BONES], mouth_corner: Option<f32>) {
    let style = if look.agent { 0 } else { look.facial };
    if style == 0 {
        return;
    }
    let head_inv = invert(&bind[B_HEAD]);
    let q_of = |v: &SkinVert| world(&head_inv, v.pos);
    // (the mouth, by its lips)
    let lips: Vec<V3> = (0..bare.min(marks.len())).filter(|&i| marks[i] & 1 != 0).map(|i| q_of(&out.verts[i])).collect();
    if lips.len() < 8 {
        return;
    }
    let top = lips.iter().map(|q| q[1]).fold(f32::MIN, f32::max);
    let bot = lips.iter().map(|q| q[1]).fold(f32::MAX, f32::min);
    let front = lips.iter().map(|q| q[0]).fold(f32::MIN, f32::max);
    // (the corners: MakeHuman's lip marks are the lips' middle only; the corners are the skin the
    // mouth's corners move (B_MOUTH), at the lips' height, in front)
    let middle = lips.iter().map(|q| q[2].abs()).fold(0f32, f32::max);
    let corner = mouth_corner.unwrap_or(middle * 2.6).max(middle);
    let mid = (top + bot) * 0.5;
    let on_head = |v: &SkinVert| (0..4).filter(|&k| matches!(v.bones[k] as usize, B_HEAD | B_JAW | B_NECK) || B_MOUTH.contains(&(v.bones[k] as usize)) || B_BROW.contains(&(v.bones[k] as usize))).map(|k| v.weights[k]).sum::<f32>();
    // (the chin's lowest point, in front)
    let chin = (0..bare)
        .map(|i| &out.verts[i])
        .filter(|v| on_head(v) > 0.7 && v.col[3].floor() as i32 == M_SKIN as i32)
        .map(q_of)
        .filter(|q| q[0] > front - 0.035 && q[2].abs() < 0.025)
        .map(|q| q[1])
        .fold(f32::MAX, f32::min);
    let soft = |d: f32, w: f32| ((d / w) * 0.5 + 0.5).clamp(0.0, 1.0);
    // Crisp back boundary strictly in front of the ear (adapts to head size via `front`)
    let ear_x = front - 0.080;
    // (each skin vertex's density for each region: positive inside, its edge soft over `w`)
    let beard = |q: V3| -> (f32, f32) {
        // Strictly in front of the ear & earlobe, angling slightly forward below the jaw corner
        let jaw_drop = ((bot - 0.01 - q[1]) / 0.05).clamp(0.0, 1.0);
        let back = soft(q[0] - (ear_x + 0.010 * jaw_drop), 0.006);
        // Sculpted concave cheek line with a wide, semi-transparent cheek-fade gradient so skin
        // shows warmly through sparse hairs on the upper cheeks and thickens cleanly into the jaw.
        let u_back = ((front - 0.018 - q[0]) / 0.064).clamp(0.0, 1.0);
        let cheek_top = mid + 0.006 + 0.030 * u_back.powf(1.85);
        let cheek = soft(cheek_top - q[1], 0.018);
        // Clean neckline tucked neatly under the chin and rising along the jaw toward the ear
        let throat = soft(q[1] - (chin - 0.022 + 0.016 * u_back), 0.009);
        (back * cheek * throat, cheek)
    };
    let moustache = |q: V3| -> f32 {
        // (across the upper lip, from just above it to below the nostrils, out to the corners and
        // a little down past them, as a moustache grows; not up under the nose)
        let w = (q[2].abs() / (corner + 1e-3)).clamp(0.0, 1.4);
        let droop = 0.006 * (w - 0.7).max(0.0) / 0.7;
        let above = soft(q[1] - (top + 0.001 - droop), 0.0025);
        let under_nose = soft(top + 0.0135 - 0.003 * w - q[1], 0.003);
        let wide = soft(corner + 0.007 - q[2].abs(), 0.004);
        let forward = soft(q[0] - (front - 0.04), 0.008);
        above * under_nose * wide * forward
    };
    let goatee = |q: V3| -> f32 {
        let below = soft(bot - 0.004 - q[1], 0.003);
        let over_chin = soft(q[1] - (chin - 0.012), 0.006);
        let narrow = soft(corner * 0.8 + 0.25 * (bot - q[1]).max(0.0) - q[2].abs(), 0.006);
        let forward = soft(q[0] - (front - 0.05), 0.01);
        below * over_chin * narrow * forward
    };
    // (the mouth kept clear: the lips, and an ellipse round them a little larger)
    let clear = |i: usize, q: V3| -> f32 {
        if i < marks.len() && marks[i] & 1 != 0 {
            return 0.0;
        }
        let e = [(q[1] - mid) / ((top - bot) * 0.5 + 0.0035), q[2] / (corner + 0.0035)];
        let inside = (e[0] * e[0] + e[1] * e[1]).sqrt();
        // (none inside it; past it, soft)
        if q[0] > front - 0.03 { if inside < 1.0 { 0.0 } else { soft(inside - 1.2, 0.3) } } else { 1.0 }
    };
    let col = look.hair;
    let mut shell = vec![0.0f32; bare];
    let mut thick = vec![0.0f32; bare];
    for i in 0..bare {
        let v = &out.verts[i];
        if v.col[3].floor() as i32 != M_SKIN as i32 || on_head(v) < 0.5 {
            continue;
        }
        let q = q_of(v);
        let c = clear(i, q);
        let (b_raw, cheek_mask) = beard(q);
        let (b, m, g) = (b_raw * c, moustache(q) * c, goatee(q) * c);
        // (the stubble on the skin, and the hair's own colour for it)
        let cheek_grad = cheek_mask * cheek_mask;
        let (stubble, s) = match style {
            1 => (b * 0.75, 0.0),
            // Semi-transparent cheek fade: sparse follicles + soft skin shadow near the cheeks,
            // building smoothly into dense coverage along the lower jaw and chin.
            2 => (
                (b * (0.28 + 0.42 * cheek_grad)).max(m * 0.65),
                (b * (0.18 + 0.82 * cheek_grad)).max(m),
            ),
            3 => ((m * 0.9).max(b * 0.3), m),
            _ => ((m.max(g) * 0.9).max(b * 0.3), m.max(g)),
        };
        out.verts[i].hair = [stubble, col[0], col[1], col[2]];
        shell[i] = s;
        // Graduated full-beard thickness: tight fade on upper cheeks & sideburns (~1.4-2.5 mm),
        // neat trimmed jawline (~3.8 mm), fuller sculpted chin (~9.2 mm), clean mustache (~3.8 mm).
        thick[i] = match style {
            2 => {
                let v_low = ((top - q[1]) / (top - chin + 1e-3)).clamp(0.0, 1.0);
                let v_fwd = ((q[0] - ear_x) / (front - ear_x + 1e-3)).clamp(0.0, 1.0);
                let edge_fade = 0.35 + 0.65 * cheek_mask.powf(0.6);
                let beard_t = (0.0014 + 0.0024 * v_low + 0.0056 * v_low.powf(1.3) * v_fwd.powf(1.2)) * edge_fade;
                if m > 0.35 && q[1] > mid {
                    beard_t.max(0.0038 * m)
                } else {
                    beard_t
                }
            }
            3 => 0.0042,
            _ => if q[1] > top { 0.0042 } else { 0.0085 },
        };
    }
    if style == 1 {
        return;
    }
    // the shells: the skin's triangles in the beard, set out in layers along their normals
    const LAYERS: usize = 4;
    let tris: Vec<[u32; 3]> = indices
        .chunks_exact(3)
        .map(|t| [t[0], t[1], t[2]])
        .filter(|t| t.iter().all(|&i| (i as usize) < bare && shell[i as usize] > 0.02))
        .collect();
    let mut at = vec![u32::MAX; bare];
    let mut used: Vec<usize> = Vec::new();
    for t in &tris {
        for &i in t {
            if at[i as usize] == u32::MAX {
                at[i as usize] = used.len() as u32;
                used.push(i as usize);
            }
        }
    }
    for layer in 0..LAYERS {
        let t = layer as f32 / (LAYERS - 1) as f32;
        let first = out.verts.len() as u32;
        for &i in &used {
            let v = out.verts[i];
            let lift = 0.0006 + thick[i] * t;
            out.verts.push(SkinVert {
                pos: add3(v.pos, mul3(v.nor, lift)),
                // (the hair's own colour; a little shade at the roots, no more: darkened
                // further, a beard is a black shape on the face)
                col: [col[0], col[1], col[2], M_HAIR + 0.5 * (0.12 * (1.0 - t))],
                hair: [shell[i], t, thick[i], -1.0],
                ..v
            });
        }
        for tri in &tris {
            out.indices.extend(tri.iter().map(|&i| first + at[i as usize]));
        }
    }
}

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

    // No blocky sawtooth scalp cap! Style 3 is clean bald; style 4 (mohawk) has clean shaved sides;
    // all haired styles (including style 7 short crop / crew cut) use proper 3D sculpted locks so
    // the hairline is never a jagged MakeHuman triangle cutout across the forehead.
    let hair_start = out.verts.len();
    if style != 3 {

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
                    fold: NO_FOLD,
                    hair: NO_HAIR,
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
            // Classic short styled side-part / swept crop (full 3D layered coverage over crown, sides & nape)
            let part_side = if look.lefty { -1.0f32 } else { 1.0 };
            for i in 0..42u32 {
                let row = (i / 7) as f32;
                let u = (i % 7) as f32 / 6.0;
                let az = -2.4 + u * 4.8 + (hval(i * 3) - 0.5) * 0.14;
                let el = 0.24 + row * 0.22;
                let p0 = skull_pt(az, el.min(1.42), 0.002);
                let sweep_z = part_side * (0.024 + 0.012 * (1.0 - row / 6.0));
                let sweep_x = -0.022 + (1.0 - u) * 0.012;
                let p1 = add3(skull_pt(az - 0.12, (el + 0.06).min(1.45), 0.015), [sweep_x * 0.35, 0.008, sweep_z * 0.45]);
                let p2 = add3(skull_pt(az - 0.28, (el - 0.08).max(0.18), 0.010), [sweep_x, -0.005, sweep_z]);
                push_lock(p0, p1, p2, 0.025 + 0.006 * hval(i * 7), 0.011, 0.88 + 0.22 * hval(i * 11));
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
                let front = az.cos();
                if front > 0.35 {
                    // (over the forehead: a fringe swept aside from the parting, over the temple,
                    // never down over the eyes; it ends above the brows)
                    let p1 = add3(skull_pt(az + side * 0.45, (el - 0.12).max(0.3), 0.016), [0.0, -0.01, side * 0.012]);
                    let p2 = add3(skull_pt(az + side * 0.95, 0.28, 0.02), [-0.01, -0.012, side * 0.02]);
                    let p2 = [p2[0], p2[1].max(0.078), p2[2]];
                    push_lock(p0, p1, p2, 0.021 + 0.005 * hval(i * 5), 0.012, 0.85 + 0.25 * hval(i * 11));
                    continue;
                }
                let drop = 0.14 + 0.07 * (1.0 - front.max(0.0));
                let p1 = add3(skull_pt(az, (el - 0.35).max(-0.1), 0.022), [-0.018, -drop * 0.35, side * 0.015]);
                // (the locks by the temples hang outside the face, whatever its width: out past the
                // cheeks, and back of the eyes)
                let mut p2 = add3(p1, [-0.028, -drop * 0.72, side * 0.012 + (hval(i * 7) - 0.5) * 0.018]);
                if front > -0.3 {
                    p2[2] = side * p2[2].abs().max(0.092 * skull_k[2]);
                    p2[0] = p2[0].min(0.035);
                }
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
            // Style 7: Proper 3D short textured crew-cut / buzz-crop (dense flat-lying overlapping
            // 3D tufts across the crown, forehead hairline, temples, and back)
            for i in 0..72u32 {
                let g = (i as f32 + 0.5) / 72.0;
                let el = 0.18 + g * 1.32;
                let az = i as f32 * 2.39996;
                // Keep lower forehead & face cleanly clear
                if az.cos() > 0.45 && el < 0.40 {
                    continue;
                }
                let p0 = skull_pt(az, el, 0.001);
                let out_d = norm(sub(p0, [-0.01, 0.03, 0.0]));
                let len = if el > 0.65 { 0.018 + 0.006 * hval(i * 5) } else { 0.013 + 0.004 * hval(i * 5) };
                let flow = [0.014 * (el - 0.35).max(0.0), -0.004 * (1.0 - el / 1.5), az.sin() * 0.005];
                let p1 = add3(add3(p0, mul3(out_d, len * 0.55)), mul3(flow, 0.5));
                let p2 = add3(add3(p0, mul3(out_d, len * 0.75)), flow);
                push_lock(p0, p1, p2, 0.026 + 0.005 * hval(i * 9), 0.011, 0.84 + 0.22 * hval(i * 13));
            }
        }
    }
    }

    // Procedural elastic shrink-wrap 3D cloth headband:
    // Starts larger (R = 0.16 m) and shrinks iteratively onto this character's exact head triangles
    // with cloth tension, then builds a solid closed 3D band with real thickness (~6.8 mm) and
    // compresses any hair vertices inside the band zone underneath it so hair NEVER pokes through.
    let hair_end = out.verts.len();
    if !look.agent && look.headwear == 0 {
        const N_SEG: usize = 48;
        const N_ROW: usize = 5;
        const N_PROF: usize = 10;
        let row_dy: [f32; N_ROW] = [0.0175, 0.0088, 0.0, -0.0088, -0.0175];
        let center = [-0.01f32, 0.062, 0.0];
        let y_lo = center[1] - 0.034;
        let y_hi = center[1] + 0.034;

        // 1. Collect head-local triangles & vertices in the headband vertical band
        let mut head_tris: Vec<[V3; 3]> = Vec::new();
        let mut head_r = [[0.075f32; N_SEG]; N_ROW];
        let mut head_verts_local: Vec<V3> = Vec::new();
        for v in skin {
            if v.bones[0] as usize != B_HEAD || v.weights[0] < 0.5 {
                continue;
            }
            let q = world(head_inv, v.pos);
            if q[1] >= y_lo && q[1] <= y_hi {
                head_verts_local.push(q);
            }
        }
        for tri in indices.chunks_exact(3) {
            let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            if i0 >= skin.len() || i1 >= skin.len() || i2 >= skin.len() {
                continue;
            }
            let is_head = |v: &SkinVert| v.bones[0] as usize == B_HEAD && v.weights[0] >= 0.5;
            if !(is_head(&skin[i0]) || is_head(&skin[i1]) || is_head(&skin[i2])) {
                continue;
            }
            let p0 = world(head_inv, skin[i0].pos);
            let p1 = world(head_inv, skin[i1].pos);
            let p2 = world(head_inv, skin[i2].pos);
            let min_y = p0[1].min(p1[1]).min(p2[1]);
            let max_y = p0[1].max(p1[1]).max(p2[1]);
            if max_y < y_lo || min_y > y_hi {
                continue;
            }
            head_tris.push([p0, p1, p2]);
        }

        // 2. Ray-cast outward from head centerline against actual head triangles for each (row, seg)
        for row in 0..N_ROW {
            let y = center[1] + row_dy[row];
            let o = [center[0], y, center[2]];
            for seg in 0..N_SEG {
                let ang = seg as f32 / N_SEG as f32 * 2.0 * PI;
                let d = [ang.cos(), 0.0, ang.sin()];
                let mut max_t = 0.075f32;
                for &[v0, v1, v2] in &head_tris {
                    if v0[1].max(v1[1]).max(v2[1]) < y - 0.002 || v0[1].min(v1[1]).min(v2[1]) > y + 0.002 {
                        continue;
                    }
                    let e1 = sub(v1, v0);
                    let e2 = sub(v2, v0);
                    let h = cross(d, e2);
                    let det = dot3(e1, h);
                    if det.abs() < 1e-7 {
                        continue;
                    }
                    let f = 1.0 / det;
                    let s = sub(o, v0);
                    let u = f * dot3(s, h);
                    if u < -0.002 || u > 1.002 {
                        continue;
                    }
                    let q = cross(s, e1);
                    let v = f * dot3(d, q);
                    if v < -0.002 || u + v > 1.002 {
                        continue;
                    }
                    let t = f * dot3(e2, q);
                    if t > 0.03 && t < 0.16 {
                        max_t = max_t.max(t);
                    }
                }
                head_r[row][seg] = max_t;
            }
            // Fold in nearby head vertices so no brow ridge or feature between rays can protrude
            for &q in &head_verts_local {
                if (q[1] - y).abs() > 0.009 {
                    continue;
                }
                let dx = q[0] - center[0];
                let dz = q[2] - center[2];
                let vr = (dx * dx + dz * dz).sqrt();
                let ang = dz.atan2(dx).rem_euclid(2.0 * PI);
                let fidx = ang / (2.0 * PI) * N_SEG as f32;
                let i0 = (fidx.floor() as usize) % N_SEG;
                let i1 = (i0 + 1) % N_SEG;
                head_r[row][i0] = head_r[row][i0].max(vr);
                head_r[row][i1] = head_r[row][i1].max(vr);
            }
        }

        // 3. Elastic shrink-wrap: start larger (0.16 m) and shrink onto the head with cloth tension
        let mut r_band = [[0.16f32; N_SEG]; N_ROW];
        const CLEARANCE: f32 = 0.0020;
        for _ in 0..50 {
            let prev = r_band;
            for row in 0..N_ROW {
                let ru = row.saturating_sub(1);
                let rd = (row + 1).min(N_ROW - 1);
                for seg in 0..N_SEG {
                    let sl = (seg + N_SEG - 1) % N_SEG;
                    let sr = (seg + 1) % N_SEG;
                    let shrunk = prev[row][seg] - 0.0038;
                    let tension = 0.50 * shrunk
                        + 0.18 * prev[row][sl]
                        + 0.18 * prev[row][sr]
                        + 0.07 * prev[ru][seg]
                        + 0.07 * prev[rd][seg];
                    r_band[row][seg] = tension.max(head_r[row][seg] + CLEARANCE);
                }
            }
        }

        // 4. Hair <-> headband interaction: compress hair vertices inside the band zone underneath
        // the band so zero hair spikes or curls can poke through the cloth
        let sample_r = |dy: f32, ang: f32| -> f32 {
            let t_row = ((row_dy[0] - dy) / (row_dy[0] - row_dy[N_ROW - 1])).clamp(0.0, 1.0) * (N_ROW - 1) as f32;
            let r0 = (t_row.floor() as usize).min(N_ROW - 2);
            let rf = t_row - r0 as f32;
            let t_seg = (ang.rem_euclid(2.0 * PI) / (2.0 * PI)) * N_SEG as f32;
            let s0 = (t_seg.floor() as usize) % N_SEG;
            let s1 = (s0 + 1) % N_SEG;
            let sf = t_seg - t_seg.floor();
            let a0 = r_band[r0][s0] * (1.0 - sf) + r_band[r0][s1] * sf;
            let a1 = r_band[r0 + 1][s0] * (1.0 - sf) + r_band[r0 + 1][s1] * sf;
            a0 * (1.0 - rf) + a1 * rf
        };
        for v in &mut out.verts[hair_start..hair_end] {
            let q = world(head_inv, v.pos);
            let dy = q[1] - center[1];
            let ady = dy.abs();
            if ady < 0.028 {
                let dx = q[0] - center[0];
                let dz = q[2] - center[2];
                let r_hair = (dx * dx + dz * dz).sqrt();
                if r_hair > 1e-4 {
                    let ang = dz.atan2(dx);
                    let r_max = sample_r(dy, ang) + 0.0004;
                    if r_hair > r_max {
                        let w = if ady <= 0.0195 {
                            1.0
                        } else {
                            let u = (0.028 - ady) / (0.028 - 0.0195);
                            u * u * (3.0 - 2.0 * u)
                        };
                        let r_new = r_hair * (1.0 - w) + r_max * w;
                        let sc = r_new / r_hair;
                        let q_new = [center[0] + dx * sc, q[1], center[2] + dz * sc];
                        v.pos = world(head_m, q_new);
                    }
                }
            }
        }

        // 5. Emit solid, closed 3D cloth headband with plush thickness (~6.8 mm) and rounded hems
        let mut ring_pts = [[[0.0f32; 3]; N_PROF]; N_SEG];
        for seg in 0..N_SEG {
            let ang = seg as f32 / N_SEG as f32 * 2.0 * PI;
            let (ca, sa) = (ang.cos(), ang.sin());
            let (r0, r1, r2, r3, r4) = (
                r_band[0][seg],
                r_band[1][seg],
                r_band[2][seg],
                r_band[3][seg],
                r_band[4][seg],
            );
            let prof: [(f32, f32); N_PROF] = [
                (row_dy[0],          r0 + 0.0036), // top outer bevel
                (0.0115,             r1 + 0.0062), // outer upper
                (0.0,                r2 + 0.0068), // outer center
                (-0.0115,            r3 + 0.0062), // outer lower
                (row_dy[4],          r4 + 0.0036), // bottom outer bevel
                (row_dy[4] - 0.0005, r4 + 0.0005), // bottom inner bevel
                (-0.0115,            r3 - 0.0006), // inner lower (snug to skull)
                (0.0,                r2 - 0.0006), // inner center
                (0.0115,             r1 - 0.0006), // inner upper
                (row_dy[0] + 0.0005, r0 + 0.0005), // top inner bevel
            ];
            for k in 0..N_PROF {
                let (dy, rr) = prof[k];
                ring_pts[seg][k] = [center[0] + ca * rr, center[1] + dy, center[2] + sa * rr];
            }
        }
        let col = look.accent;
        let base_v = out.verts.len() as u32;
        for seg in 0..N_SEG {
            let sp = (seg + N_SEG - 1) % N_SEG;
            let sn = (seg + 1) % N_SEG;
            for k in 0..N_PROF {
                let kp = (k + N_PROF - 1) % N_PROF;
                let kn = (k + 1) % N_PROF;
                let lp = ring_pts[seg][k];
                let t_ang = sub(ring_pts[sn][k], ring_pts[sp][k]);
                let t_prof = sub(ring_pts[seg][kn], ring_pts[seg][kp]);
                let ln = norm(cross(t_ang, t_prof));
                let wp = world(head_m, lp);
                let wn = norm(sub(world(head_m, add3(lp, ln)), wp));
                out.verts.push(SkinVert {
                    pos: wp,
                    nor: wn,
                    col: [col[0], col[1], col[2], M_CLOTH],
                    bones: head_bones,
                    weights: head_weights,
                    corr: NO_CORR,
                    fold: NO_FOLD,
                    hair: NO_HAIR,
                });
            }
        }
        for seg in 0..N_SEG as u32 {
            let sn = (seg + 1) % N_SEG as u32;
            for k in 0..N_PROF as u32 {
                let kn = (k + 1) % N_PROF as u32;
                let a = base_v + seg * N_PROF as u32 + k;
                let b = base_v + sn * N_PROF as u32 + k;
                let c = base_v + seg * N_PROF as u32 + kn;
                let d = base_v + sn * N_PROF as u32 + kn;
                out.indices.extend_from_slice(&[a, b, d, a, d, c]);
            }
        }
        // 6. Flush woven-cloth back knot seated directly onto the back of the headband
        let r_back = r_band[2][N_SEG / 2];
        let knot_c = [center[0] - (r_back + 0.008), center[1], center[2]];
        let knot_r = [0.014f32, 0.017, 0.024];
        let (ks, kr) = (12usize, 8usize);
        let k_base = out.verts.len() as u32;
        for j in 0..=kr {
            let v = j as f32 / kr as f32 * PI;
            let (sv, cv) = (v.sin(), v.cos());
            for i in 0..ks {
                let u = i as f32 / ks as f32 * 2.0 * PI;
                let (su, cu) = (u.sin(), u.cos());
                let dir = [sv * cu, cv, sv * su];
                let lp = [
                    knot_c[0] + dir[0] * knot_r[0],
                    knot_c[1] + dir[1] * knot_r[1],
                    knot_c[2] + dir[2] * knot_r[2],
                ];
                let ln = norm([dir[0] / knot_r[0], dir[1] / knot_r[1], dir[2] / knot_r[2]]);
                let wp = world(head_m, lp);
                let wn = norm(sub(world(head_m, add3(lp, ln)), wp));
                out.verts.push(SkinVert {
                    pos: wp,
                    nor: wn,
                    col: [col[0], col[1], col[2], M_CLOTH],
                    bones: head_bones,
                    weights: head_weights,
                    corr: NO_CORR,
                    fold: NO_FOLD,
                    hair: NO_HAIR,
                });
            }
        }
        for j in 0..kr as u32 {
            for i in 0..ks as u32 {
                let ni = (i + 1) % ks as u32;
                let a = k_base + j * ks as u32 + i;
                let b = k_base + j * ks as u32 + ni;
                let c = k_base + (j + 1) * ks as u32 + i;
                let d = k_base + (j + 1) * ks as u32 + ni;
                out.indices.extend_from_slice(&[a, b, d, a, d, c]);
            }
        }
    }
}
/// it: each garment is the skin it covers, set out from it by the fabric's looseness (a little
/// more down a wide trouser leg) and cut at its hems, so it follows the body (a seat, a chest, a
/// thigh) as cloth does; the skin under a garment isn't drawn. The hair over it, a surface of its
/// own fitted to the skull. The skin's occlusion from all of them. And what the body measures
/// where the rigid parts go (see `BodyFit`).
/// A garment draped by physics, as a game's cloth is (position-based dynamics: particles and
/// constraints, solved a few dozen times over, fast and light): each edge keeps its length, each
/// pair of triangles keeps its bend (the points across it their distance: a little stiff, so the
/// fabric bridges a hollow, the navel, the grooves of the abs, rather than sinking into it),
/// gravity hangs it a little, and the body holds it out (each particle 3 mm off the skin under it,
/// along that skin's normal); its cut edges stay where they're cut. Solved once, on the body in
/// its bind pose; the skinning moves it after. `at[i]`: skin vertex i's garment vertex (or none).
fn drape_solve(verts: &mut [SkinVert], at: &[u32], tris: &[[u32; 3]], edge: &[bool], bare: usize, under: Option<&[u32]>) {
    if std::env::var("MH_DRAPE").is_ok() {
        let lo = (0..bare).filter(|&i| edge[i] && at[i] != u32::MAX).map(|i| verts[i].pos).filter(|p| p[1] > 0.9 && p[1] < 1.2 && p[0] > 0.05 && p[2].abs() < 0.05).count();
        let all = (0..bare).filter(|&i| edge[i] && at[i] != u32::MAX).count();
        eprintln!("drape: {all} edge vertices, {lo} of them on the belly's front");
        for i in 0..bare {
            let p = verts[i].pos;
            if edge[i] && at[i] != u32::MAX && p[0] > 0.08 && p[1] > 1.03 && p[1] < 1.2 && p[2].abs() < 0.04 {
                eprintln!("  pinned on the belly: skin {i} at {:?} nor {:?}", p.map(|v| (v * 1000.0).round() / 1000.0), verts[i].nor.map(|v| (v * 100.0).round() / 100.0));
            }
        }
    }
    const THICK: f32 = 0.003;
    const ITERS: usize = 30;
    // (the particles: the garment's vertices, by their skin vertex)
    let idx: Vec<usize> = (0..bare).filter(|&i| at[i] != u32::MAX).collect();
    let mut x: Vec<V3> = vec![[0.0; 3]; bare];
    for &i in &idx {
        x[i] = verts[at[i] as usize].pos;
    }
    // stretch: each edge; bend: across each edge two triangles share, their far corners
    let mut stretch: HashMap<(u32, u32), f32> = HashMap::new();
    let mut opposite: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    for t in tris {
        for (a, b, o) in [(t[0], t[1], t[2]), (t[1], t[2], t[0]), (t[2], t[0], t[1])] {
            let key = (a.min(b), a.max(b));
            stretch.entry(key).or_insert_with(|| len3(sub(x[a as usize], x[b as usize])));
            opposite.entry(key).or_default().push(o);
        }
    }
    let stretch: Vec<(u32, u32, f32)> = stretch.into_iter().map(|((a, b), l)| (a, b, l)).collect();
    let bend: Vec<(u32, u32, f32)> = opposite
        .values()
        .filter(|o| o.len() == 2)
        .map(|o| (o[0], o[1], len3(sub(x[o[0] as usize], x[o[1] as usize]))))
        .collect();
    let pinned = |i: usize| edge[i];
    // (which way is out from each skin point: the way the cloth starts from it, over the smoothed
    // body; the skin's own normal turns sideways, even inwards, down in the navel, and the cloth
    // was dragged in after it)
    let out_dir: Vec<V3> = (0..bare).map(|i| if at[i] == u32::MAX { [0.0; 3] } else { let d = sub(x[i], verts[i].pos); if len3(d) > 1e-6 { norm(d) } else { verts[i].nor } }).collect();
    let project = |x: &mut Vec<V3>, a: usize, b: usize, rest: f32, k: f32| {
        let d = sub(x[b], x[a]);
        let l = len3(d);
        if l < 1e-7 {
            return;
        }
        let (wa, wb) = (if pinned(a) { 0.0 } else { 1.0 }, if pinned(b) { 0.0 } else { 1.0 });
        let w = wa + wb;
        if w == 0.0 {
            return;
        }
        let c = mul3(d, k * (l - rest) / (l * w));
        x[a] = add3(x[a], mul3(c, wa));
        x[b] = sub(x[b], mul3(c, wb));
    };
    for _ in 0..ITERS {
        // (gravity: just a little hang; more, and it bunched up over the hem it hangs from)
        for &i in &idx {
            if !pinned(i) {
                x[i][1] -= 0.00013;
            }
        }
        for &(a, b, rest) in &stretch {
            project(&mut x, a as usize, b as usize, rest, 1.0);
        }
        for &(a, b, rest) in &bend {
            project(&mut x, a as usize, b as usize, rest, 0.6);
        }
        // (the body: never closer to the skin than its thickness; nor to the garment under it,
        // where there's one (a top over the trousers' waistband, which poked through it))
        for &i in &idx {
            let n = out_dir[i];
            let mut floor = |s: V3| {
                let d = dot3(sub(x[i], s), n);
                if d < THICK {
                    x[i] = add3(x[i], mul3(n, THICK - d));
                }
            };
            floor(verts[i].pos);
            if let Some(u) = under {
                if u[i] != u32::MAX {
                    floor(verts[u[i] as usize].pos);
                }
            }
        }
    }
    // (stiffness at the scale of a dent: the bends hold across one edge, and where the skin's
    // triangles crowd (the navel's ring) a few millimetres' pucker passed them all. Cloth this
    // stiff bridges a hollow; so each particle below its neighbours' middle is lifted to it, out
    // only, never in, so it neither sinks into the body nor smooths the folds away)
    let mut nbrs: Vec<Vec<u32>> = vec![vec![]; bare];
    for &(a, b, _) in &stretch {
        nbrs[a as usize].push(b);
        nbrs[b as usize].push(a);
    }
    for _ in 0..60 {
        let prev = x.clone();
        for &i in &idx {
            if pinned(i) || nbrs[i].is_empty() {
                continue;
            }
            let mid = mul3(nbrs[i].iter().fold([0.0f32; 3], |a, &j| add3(a, prev[j as usize])), 1.0 / nbrs[i].len() as f32);
            let d = dot3(sub(mid, prev[i]), out_dir[i]);
            if d > 0.0 {
                x[i] = add3(x[i], mul3(out_dir[i], d));
            }
        }
    }
    // (and the navel's inner rings, lifted out of its hollow onto the bridge over it, were
    // folded over each other: each corner of a triangle facing in is moved to its neighbours'
    // middle along the cloth too, till none does)
    for _ in 0..40 {
        let mut folded = vec![false; bare];
        for t in tris {
            let [a, b, c] = t.map(|i| i as usize);
            let (u, w) = (sub(x[b], x[a]), sub(x[c], x[a]));
            let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
            let out = add3(add3(out_dir[a], out_dir[b]), out_dir[c]);
            if dot3(n, out) <= 0.0 {
                folded[a] = true;
                folded[b] = true;
                folded[c] = true;
            }
        }
        if !folded.iter().any(|&f| f) {
            break;
        }
        let prev = x.clone();
        for &i in &idx {
            if folded[i] && !pinned(i) && !nbrs[i].is_empty() {
                let mid = mul3(nbrs[i].iter().fold([0.0f32; 3], |a, &j| add3(a, prev[j as usize])), 1.0 / nbrs[i].len() as f32);
                let d = sub(mid, prev[i]);
                let up = dot3(d, out_dir[i]);
                x[i] = add3(prev[i], if up < 0.0 { sub(d, mul3(out_dir[i], up)) } else { d });
            }
        }
    }
    if std::env::var("MH_DRAPE").is_ok() {
        // (the navel: the deepest point of the belly's front, and the cloth over it and round it)
        let navel = idx.iter().copied().filter(|&i| { let p = verts[i].pos; p[0] > 0.05 && p[1] > 1.0 && p[1] < 1.2 && p[2].abs() < 0.012 }).min_by(|&a, &b| verts[a].pos[0].total_cmp(&verts[b].pos[0]));
        if let Some(n) = navel {
            let s = verts[n].pos;
            eprintln!("navel skin {:?} nor {:?}; cloth there {:?} (edge {})", s, verts[n].nor, x[n], edge[n]);
            for &i in &idx {
                let p = verts[i].pos;
                if (p[1] - s[1]).abs() < 0.004 && (p[2] - s[2]).abs() < 0.05 {
                    eprintln!("   z {:+.3}: skin x {:.3}, cloth x {:.3}", p[2], p[0], x[i][0]);
                }
            }
        }
    }
    if std::env::var("MH_DRAPE").is_ok() {
        // (the pucker: the particle furthest in from its neighbours' middle, on the belly)
        let mut worst = (0f32, 0usize);
        for &i in &idx {
            let p = verts[i].pos;
            if !(p[0] > 0.05 && p[1] > 0.98 && p[1] < 1.25 && p[2].abs() < 0.08) {
                continue;
            }
            let nb: Vec<usize> = stretch.iter().filter(|e| e.0 as usize == i || e.1 as usize == i).map(|e| if e.0 as usize == i { e.1 as usize } else { e.0 as usize }).collect();
            if nb.is_empty() {
                continue;
            }
            let mid = mul3(nb.iter().fold([0.0f32; 3], |a, &j| add3(a, x[j])), 1.0 / nb.len() as f32);
            let dent = mid[0] - x[i][0];
            if dent > worst.0 {
                worst = (dent, i);
            }
        }
        let i = worst.1;
        let nb: Vec<usize> = stretch.iter().filter(|e| e.0 as usize == i || e.1 as usize == i).map(|e| if e.0 as usize == i { e.1 as usize } else { e.0 as usize }).collect();
        eprintln!("  pucker {:.1} mm: skin {i} at {:?} nor {:?}; cloth {:?}; out {:?}; pinned {}; neighbours {:?}", worst.0 * 1000.0, verts[i].pos, verts[i].nor, x[i], out_dir[i], edge[i], nb.iter().map(|&j| (j, x[j][0])).collect::<Vec<_>>());
        for &i in &idx {
            let p = verts[i].pos;
            if p[0] > 0.08 && p[1] > 1.0 && p[1] < 1.2 && p[2].abs() < 0.05 && len3(sub(x[i], p)) < 0.012 && false {
                let nb: Vec<usize> = stretch.iter().filter(|e| e.0 as usize == i || e.1 as usize == i).map(|e| if e.0 as usize == i { e.1 as usize } else { e.0 as usize }).collect();
                eprintln!("  hugging: skin {i} at {:?} nor {:?}, cloth {:?}, out {:?}, {} edges, pinned {}", p.map(|v| (v * 1000.0).round() / 1000.0), verts[i].nor.map(|v| (v * 100.0).round() / 100.0), x[i].map(|v| (v * 1000.0).round() / 1000.0), out_dir[i].map(|v| (v * 100.0).round() / 100.0), nb.len(), edge[i]);
            }
        }
    }
    for &i in &idx {
        let v = &mut verts[at[i] as usize];
        v.pos = x[i];
        // (cloth doesn't flex muscles or breathe: of the skin's corrective shapes, only the
        // joints' creases (the elbows, the shoulders, the knees, the hips) bend it; the abs'
        // took it down into the navel. Nor, over the torso, the shoulders' (2, 3): they swell
        // the pecs as the arms come up, and in the guard a top grew little breasts)
        let main = v.bones[0] as usize;
        let shoulder = (1.5..=3.5).contains(&v.corr[3]);
        if !(0.0..=7.5).contains(&v.corr[3]) || (shoulder && matches!(main, B_TORSO | B_BELLY | B_HIP)) {
            v.corr = NO_CORR;
        }
    }
}

/// The mouth's inside. MakeHuman's own teeth and tongue (its proxies, fitted in mh_skin), the
/// upper teeth on the head, the lower and the tongue on the jaw; and, since its body has no mouth
/// of its own (MakeHuman paints the inside dark with its skin texture), a dark lining behind them,
/// made here in the head's frame (x forward, y up, z across) from where the lips are: half an
/// ellipsoid opening forward, its roof on the head and its floor on the jaw, as wide as a smile
/// opens the lips. Without them a dropped jaw (a laugh, a shout, a blow's pain) showed the head's
/// own inside.
fn mh_mouth(verts: &mut Vec<SkinVert>, indices: &mut Vec<u32>, marks: &[u8], bare: usize, head: &M4, mouth: Mouth) {
    let head_inv = invert(head);
    let lips: Vec<V3> = (0..bare.min(marks.len())).filter(|&i| marks[i] & 1 != 0).map(|i| world(&head_inv, verts[i].pos)).collect();
    if lips.len() < 8 {
        return;
    }
    // (where the lips meet: the widest gap up the middle of them; each lip's front there; their
    // half width, the corners not marked, at least a mouth's)
    let mut ys: Vec<f32> = lips.iter().filter(|q| q[2].abs() < 0.01).map(|q| q[1]).collect();
    ys.sort_by(|a, b| a.total_cmp(b));
    if ys.len() < 4 {
        return;
    }
    let gap = (1..ys.len()).max_by(|&a, &b| (ys[a] - ys[a - 1]).total_cmp(&(ys[b] - ys[b - 1]))).expect("some");
    let mid_y = (ys[gap] + ys[gap - 1]) / 2.0;
    let front_of = |upper: bool| {
        lips.iter().filter(|q| q[2].abs() < 0.01 && (q[1] > mid_y) == upper).map(|q| q[0]).fold(f32::MIN, f32::max)
    };
    let (front_up, front_lo) = (front_of(true), front_of(false));
    let front_lo = if front_lo == f32::MIN { front_up - 0.004 } else { front_lo };
    let half = lips.iter().map(|q| q[2].abs()).fold(0f32, f32::max).clamp(0.022, 0.03);
    if std::env::var("MH_MOUTH").is_ok() {
        eprintln!("mouth: meet {mid_y:.4} upper front {front_up:.4} lower front {front_lo:.4} half {half:.4}");
    }
    // (the lining's front just behind the upper lip)
    let x0 = front_up - 0.0075;
    // the upper lip raised by a smile (driver 14): its middle lifted a few millimetres off the front
    // teeth, most at the lip's edge, fading out up towards the nose and round to the corners
    let up_dir = sub(world(head, [0.0, 1.0, 0.0]), world(head, [0.0; 3]));
    let fwd_dir = sub(world(head, [1.0, 0.0, 0.0]), world(head, [0.0; 3]));
    for v in verts[..bare].iter_mut() {
        if v.corr[3] >= 0.0 {
            continue;
        }
        let q = world(&head_inv, v.pos);
        let above = q[1] - mid_y;
        // (the inner edge too, curled in just below where the lips meet)
        if q[0] < front_up - 0.025 || !(-0.007..0.02).contains(&above) || q[2].abs() > half * 1.15 {
            continue;
        }
        let k = (1.0 - (above / 0.02).max(0.0)).powi(2) * (1.0 - (q[2].abs() / (half * 1.15)).powi(2));
        if k <= 0.01 {
            continue;
        }
        let d = add3(mul3(up_dir, 0.0045 * k), mul3(fwd_dir, 0.0008 * k));
        v.corr = [d[0], d[1], d[2], 14.0];
    }
    let to_rig = |q: V3| world(head, q);
    let dir = |n: V3| norm(sub(world(head, n), world(head, [0.0; 3])));
    let push = |verts: &mut Vec<SkinVert>, q: V3, n: V3, col: V3, ao: f32, jaw: f32| -> u32 {
        // (on the head, or the jaw, or between near the lips' line)
        let (bones, weights) = if jaw >= 1.0 {
            ([B_JAW as f32, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0])
        } else if jaw <= 0.0 {
            ([B_HEAD as f32, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0])
        } else {
            ([B_HEAD as f32, B_JAW as f32, 0.0, 0.0], [1.0 - jaw, jaw, 0.0, 0.0])
        };
        verts.push(SkinVert { pos: to_rig(q), nor: dir(n), col: [col[0], col[1], col[2], M_SKIN + 0.5 * (1.0 - ao).clamp(0.0, 0.98)], bones, weights, corr: NO_CORR, fold: NO_FOLD, hair: NO_HAIR });
        (verts.len() - 1) as u32
    };
    let quad = |indices: &mut Vec<u32>, a: u32, b: u32, c: u32, d: u32| indices.extend_from_slice(&[a, b, c, a, c, d]);
    // the lining: half an ellipsoid opening forward, its rim round the teeth's backs; the roof on
    // the head, the floor (and the tongue) on the jaw
    let dark = [0.075, 0.022, 0.024];
    // (as wide as a smile opens the lips, its rim bent back at the sides to stay inside the cheeks)
    let (cx, ry, rz, rx) = (x0 - 0.003, 0.017, (half * 1.55).max(0.034), 0.034);
    const LAT: usize = 10;
    const LON: usize = 24;
    let mut grid: Vec<Vec<u32>> = Vec::new();
    for i in 0..=LAT {
        // (from the rim (forward) to the back of the throat)
        let a = std::f32::consts::FRAC_PI_2 * i as f32 / LAT as f32;
        let mut row = Vec::new();
        for j in 0..=LON {
            let b = std::f32::consts::TAU * j as f32 / LON as f32;
            let (y, z) = (b.sin() * a.cos(), b.cos() * a.cos());
            let x = -a.sin();
            let q = [cx + rx * x - 0.02 * z * z, mid_y + ry * y, rz * z];
            // (inward)
            let n = norm([-x / rx, -y / ry, -z / rz]);
            let jaw = (0.5 - y * 3.0).clamp(0.0, 1.0);
            let deep = 0.4 + 0.6 * (1.0 - i as f32 / LAT as f32);
            row.push(push(verts, q, n, dark, 0.3 * deep, jaw));
        }
        grid.push(row);
    }
    for i in 0..LAT {
        for j in 0..LON {
            quad(indices, grid[i][j], grid[i + 1][j], grid[i + 1][j + 1], grid[i][j + 1]);
        }
    }
    // MakeHuman's teeth and tongue, darker the further back they are (the mouth's shadow)
    let (mv, mi) = mouth;
    if std::env::var("MH_MOUTH").is_ok() {
        let qs: Vec<V3> = mv.iter().map(|v| world(&head_inv, v.pos)).collect();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for q in &qs {
            for a in 0..3 {
                lo[a] = lo[a].min(q[a]);
                hi[a] = hi[a].max(q[a]);
            }
        }
        let mut by: std::collections::BTreeMap<String, usize> = Default::default();
        for v in &mv {
            let key = (0..4).filter(|&k| v.weights[k] > 0.0).map(|k| format!("{}:{:.2}", v.bones[k], v.weights[k])).collect::<Vec<_>>().join(" ");
            *by.entry(key).or_default() += 1;
        }
        eprintln!("  mouth bones: {by:?}");
        // (the skin round the mouth: what it follows)
        let mut skin_by: std::collections::BTreeMap<String, usize> = Default::default();
        for v in &verts[..bare] {
            let q = world(&head_inv, v.pos);
            if q[0] > 0.03 && q[1] > -0.11 && q[1] < -0.03 && q[2].abs() < 0.05 {
                let torso: f32 = (0..4).filter(|&k| matches!(v.bones[k] as usize, B_TORSO | B_BELLY)).map(|k| v.weights[k]).sum();
                let key = format!("torso {:.1}, x {:.2}", torso, (q[0] * 50.0).round() / 50.0);
                *skin_by.entry(key).or_default() += 1;
            }
        }
        eprintln!("  mouth skin: {skin_by:?}");
        eprintln!("  mouth parts (head frame): x {:.4}..{:.4} y {:.4}..{:.4} z {:.4}..{:.4}; lips front {front_up:.4}/{front_lo:.4}, meet {mid_y:.4}, half {half:.4}", lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]);
    }
    let first = verts.len() as u32;
    for mut v in mv {
        let q = world(&head_inv, v.pos);
        let dark = ((front_up - 0.006 - q[0]) / 0.04).clamp(0.0, 1.0) * 0.75;
        v.col[3] = M_SKIN + 0.5 * dark;
        verts.push(v);
    }
    indices.extend(mi.into_iter().map(|i| first + i));
}

/// How much fat each of MakeHuman's vertices carries on this body (0..1): where its heavier body
/// (its maximum weight's target, for their gender) puts on the most, by how much it's put on there
/// (the most anywhere: 1), times how heavy they are (their weight slider: a lean fighter's little).
fn mh_fat(mh: &MhBody, look: &Look) -> Vec<f32> {
    let mut fat = vec![0.0f32; mh.verts.len()];
    let g = if look.body.gender >= 0.5 { "male" } else { "female" };
    let name = format!("universal-{g}-young-averagemuscle-maxweight");
    let Some(t) = mh.targets.iter().find(|t| t.name == name) else { return fat };
    let mut most = 0.0f32;
    for &(i, d) in &t.moves {
        let l = len3(d);
        fat[i as usize] = l;
        most = most.max(l);
    }
    // (a lean fighter, 0.36 on the slider, a little; an average one, 0.5, a fair amount; heavy, all)
    let heavy = (0.25 + 2.0 * (look.body.weight - 0.4)).clamp(0.08, 1.0);
    let k = heavy / most.max(1e-6);
    for f in &mut fat {
        *f = (*f * k).min(1.0);
    }
    fat
}

/// Each vertex's crease (see SkinVert's `fold`): the nearest of the joints whose bend folds skin the
/// correctives don't (the belly bent forward or arched back, the chin down or the head back), or
/// that rolls fat out either side of its crease (the elbows, the knees, the groin): which joint,
/// how far along from its crease, and how far on the bend's inside (the side it closes on).
fn fold_shapes(verts: &mut [SkinVert], bind: &[M4; BONES]) {
    let o = |m: &M4, p: V3| world(m, p);
    // (code, the bones it's between, the crease's point, the way along (from the crease towards
    // the far bone), the bend's inside, how far it reaches)
    let mut joints: Vec<(f32, Vec<usize>, V3, V3, V3, f32)> = vec![
        (1.0, vec![B_HIP, B_BELLY, B_TORSO], o(&bind[B_BELLY], [0.0, 0.12, 0.0]), [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 0.16),
        (2.0, vec![B_NECK, B_TORSO, B_HEAD], o(&bind[B_NECK], [0.03, SKULL - 0.04, 0.0]), [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 0.07),
    ];
    for i in 0..2 {
        joints.push((3.0 + i as f32, vec![B_UPPER[i], B_FORE[i]], o(&bind[B_FORE[i]], [0.0; 3]), [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], 0.12));
        joints.push((5.0 + i as f32, vec![B_THIGH[i], B_SHIN[i]], o(&bind[B_SHIN[i]], [0.0; 3]), [0.0, -1.0, 0.0], [-1.0, 0.0, 0.0], 0.12));
        joints.push((7.0 + i as f32, vec![B_HIP, B_BELLY, B_THIGH[i]], o(&bind[B_THIGH[i]], [0.0, -0.02, 0.0]), [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], 0.12));
    }
    for v in verts.iter_mut() {
        let on = |bones: &[usize]| (0..4).filter(|&k| bones.contains(&(v.bones[k] as usize))).map(|k| v.weights[k]).sum::<f32>();
        let mut best: Option<(f32, f32, f32, f32)> = None;
        for (code, bones, at, along, inside, reach) in &joints {
            if on(bones) < 0.6 {
                continue;
            }
            // (the neck's only for the neck, not the face; the groin's only its own side)
            if *code == 2.0 && on(&[B_NECK]) < 0.15 {
                continue;
            }
            if (*code == 7.0 || *code == 8.0) && on(&[B_THIGH[(*code as usize - 7) % 2]]) < 0.05 {
                continue;
            }
            let d = sub(v.pos, *at);
            let z = dot3(d, *along);
            if z.abs() > *reach {
                continue;
            }
            // (how far round on the inside: its normal towards the inside, and it isn't off to the
            // side of the joint, as the arm is beside the belly)
            let side = (dot3(v.nor, *inside) * 1.6).clamp(-1.0, 1.0);
            if best.is_none_or(|b| z.abs() < b.2.abs()) {
                best = Some((v.fold[0], *code, z, side));
            }
        }
        if let Some((f, code, z, side)) = best {
            v.fold = [f, code, z, side];
        }
    }
}

fn mh_mesh(mh: &MhBody, look: &Look, bind: &[M4; BONES], bind_inv: [M4; BONES], hair: Parts, prim: &dyn Fn((usize, Shape, V3, f32)) -> Prim) -> SkinMesh {
    let (mut skin, indices, neck, mouth, mut gi_proxies, mouth_corner) = mh_skin(mh, look, bind);
    corrective_shapes(&mut skin, bind);
    fold_shapes(&mut skin, bind);
    for (gv, _) in &mut gi_proxies {
        corrective_shapes(gv, bind);
        fold_shapes(gv, bind);
    }
    let use_cc0_gi = matches!(if look.agent { 99 } else { look.outfit }, 0 | 1) && !gi_proxies.is_empty();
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
        0 | 1 if use_cc0_gi => (None, None),
        0 => (Some(Top { col: look.gi, mat: M_CLOTH, loose: 0.03, sleeve: 0.07, low: 0.06, v: 0.24, band: None, drape: 12 }), Some(Bottom { col: look.gi, mat: M_CLOTH, loose: 0.026, flare: 0.035, hem: ankle + 0.08, band: None, drape: 10 })),
        1 => (Some(Top { col: look.gi, mat: M_CLOTH, loose: 0.03, sleeve: 0.42, low: 0.06, v: 0.2, band: None, drape: 12 }), Some(Bottom { col: look.gi, mat: M_CLOTH, loose: 0.026, flare: 0.035, hem: ankle + 0.08, band: None, drape: 10 })),
        2 => (Some(Top { col: look.top, mat: M_KNIT, loose: 0.018, sleeve: 0.15, low: -0.03, v: 0.0, band: None, drape: 5 }), Some(Bottom { col: look.bottom, mat: M_TWILL, loose: 0.02, flare: 0.02, hem: ankle + 0.06, band: None, drape: 8 })),
        3 => (Some(Top { col: look.top, mat: M_KNIT, loose: 0.03, sleeve: 0.55, low: 0.01, v: 0.0, band: None, drape: 10 }), Some(Bottom { col: look.bottom, mat: M_DENIM, loose: 0.007, flare: 0.004, hem: ankle + 0.05, band: None, drape: 2 })),
        4 => (None, Some(Bottom { col: look.bottom, mat: M_SHINY, loose: 0.022, flare: 0.0, hem: knee + 0.14, band: None, drape: 6 })),
        99 => (Some(Top { col: dark, mat: M_WOOL, loose: 0.022, sleeve: 0.55, low: 0.05, v: 0.2, band: None, drape: 10 }), Some(Bottom { col: dark, mat: M_WOOL, loose: 0.014, flare: 0.004, hem: ankle + 0.05, band: None, drape: 8 })),
        _ => (Some(Top { col: look.gi, mat: M_TWILL, loose: 0.024, sleeve: 0.55, low: 0.01, v: 0.0, band: None, drape: 8 }), Some(Bottom { col: look.gi, mat: M_TWILL, loose: 0.018, flare: 0.006, hem: ankle + 0.05, band: None, drape: 6 })),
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
                let legs = main == B_HIP || B_THIGH.contains(&main) || B_SHIN.contains(&main) || (matches!(main, B_TORSO | B_BELLY) && v.pos[1] < waist_top);
                if !legs || v.pos[1] >= waist_top || v.pos[1] <= b.hem || B_FOOT.contains(&main) {
                    return None;
                }
                let down = ((hip - v.pos[1]) / (hip - b.hem)).clamp(0.0, 1.0);
                let band_h = if outfit == 4 { 0.052 } else { 0.035 };
                let col = match b.band {
                    Some(c) if v.pos[1] > waist_top - band_h => c,
                    _ => b.col,
                };
                // (Cargo pockets & tracksuit stripes are emitted below as clean 3D skinned trim)
                let extra_loose = 0.0f32;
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
        cloths.push(Garment { on, drape: b.drape, collar: None });
    }
    if let Some(t) = &top {
        let up_inv = [invert(&bind[B_UPPER[0]]), invert(&bind[B_UPPER[1]])];
        let on: Vec<Option<(f32, V3, f32)>> = skin
            .iter()
            .map(|v| {
                let main = v.bones[0] as usize;
                let arm = (0..4).filter(|&k| B_UPPER.contains(&(v.bones[k] as usize)) || B_FORE.contains(&(v.bones[k] as usize))).map(|k| v.weights[k]).sum::<f32>();
                let body = matches!(main, B_HIP | B_TORSO | B_BELLY | B_NECK) || B_UPPER.contains(&main) || B_FORE.contains(&main) || B_CLAV.contains(&main) || B_SCAP.contains(&main);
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
                let col = match t.band {
                    Some(c) if v.pos[1] > collar(v) - 0.022 || (arm >= 0.3 && arm_down > t.sleeve - 0.02) => c,
                    _ => t.col,
                };
                // (Gi/suit lapels, hoodie kangaroo pocket, and tracksuit zipper/stripes are emitted
                // below as clean medium-res 3D skinned trim instead of jagged per-vertex paint)
                let extra_loose = 0.0f32;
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
        let below_collar: Vec<f32> = skin.iter().map(|v| collar(v) - v.pos[1]).collect();
        // (snug at the neck, as a crew neck is: drawn in over its last 4 cm, so there's no gap
        // between it and the neck to see its inside through)
        let on: Vec<Option<(f32, V3, f32)>> = on.into_iter().zip(&below_collar).map(|(o, &g)| o.map(|(l, c, m)| (l * (0.3 + 0.7 * (g / 0.04).clamp(0.0, 1.0)), c, m))).collect();
        if std::env::var("MH_DRAPE").is_ok() {
            for (i, v) in skin.iter().enumerate() {
                if on[i].is_none() && v.pos[1] > 0.9 && v.pos[1] < 1.2 && v.pos[0] > 0.05 && v.pos[2].abs() < 0.05 {
                    eprintln!("top misses skin {i} at {:?}: bones {:?} weights {:?}", v.pos.map(|x| (x * 1000.0).round() / 1000.0), v.bones, v.weights.map(|w| (w * 100.0).round() / 100.0));
                }
            }
        }
        cloths.push(Garment { on, drape: t.drape, collar: Some(below_collar) });
    }

    // the skin under a garment, not drawn (a triangle stays if any of its corners is uncovered, so
    // the skin meets the hems); also hide bare feet when wearing shoes/trainers/boots so bare toes
    // never poke through footwear
    let shod = !matches!(outfit, 0 | 1);
    let up_inv_cc0 = [invert(&bind[B_UPPER[0]]), invert(&bind[B_UPPER[1]])];
    let under: Vec<bool> = (0..skin.len())
        .map(|i| {
            let v = &skin[i];
            let main = v.bones[0] as usize;
            let in_shoe = shod && (B_FOOT.contains(&main) || (B_SHIN.contains(&main) && v.pos[1] < ankle + 0.025));
            let in_cc0_gi = if use_cc0_gi {
                let is_leg = main == B_HIP || B_THIGH.contains(&main) || (B_SHIN.contains(&main) && v.pos[1] > ankle + 0.08);
                let is_torso = (matches!(main, B_TORSO | B_BELLY) || B_CLAV.contains(&main) || B_SCAP.contains(&main)) && v.pos[1] < neck[1] - 0.115;
                let is_arm = if B_UPPER.contains(&main) || B_FORE.contains(&main) {
                    let side_i = if v.pos[2] < 0.0 { 0usize } else { 1usize };
                    -world(&up_inv_cc0[side_i], v.pos)[1] < if outfit == 0 { GI_SHORT_SLEEVE - 0.03 } else { 0.50 }
                } else {
                    false
                };
                is_leg || is_torso || is_arm
            } else {
                false
            };
            in_shoe || in_cc0_gi || cloths.iter().any(|c| c.on[i].is_some())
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
    // (made the old way, from shapes placed for the procedural head, they missed the mouth on
    // MakeHuman's faces: the facial hair's made from the face itself now, `mh_facial_hair`)
    let facial_hair: Vec<(usize, Shape, V3, f32)> = if MH_BLOB_BEARDS { facial_hair } else { Vec::new() };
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

    // (stubble: the jaw and chin, darkened with the hair's colour; the old way, see `mh_facial_hair`)
    if MH_BLOB_BEARDS && look.facial == 1 && !look.agent {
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
    // (each garment's vertex for each skin vertex, as made: the one under the next)
    let mut under: Option<Vec<u32>> = None;
    // (and where its triangles are in the indices, by their skin corners)
    let mut under_tris: Option<(usize, Vec<[u32; 3]>, Vec<u32>)> = None;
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
        // A neckline laid exactly along its line: each edge vertex by it moved over the skin to where
        // the line crosses, towards its neighbours past it (as a sewn neckline is a clean curve;
        // cut along MakeHuman's triangles it was a staircase, its hem showing in dark wedges)
        if let Some(g) = &c.collar {
            let mut skin_near: Vec<Vec<u32>> = vec![Vec::new(); bare];
            for t in indices.chunks(3) {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    if (a as usize) < bare && (b as usize) < bare {
                        skin_near[a as usize].push(b);
                        skin_near[b as usize].push(a);
                    }
                }
            }
            for i in 0..bare {
                if !edge[i] || at[i] == u32::MAX || !(0.0..0.03).contains(&g[i]) {
                    continue;
                }
                let loose = c.on[i].map_or(0.0, |x| x.0);
                let here = add3(out.verts[i].pos, mul3(out.verts[i].nor, loose));
                let (mut sum, mut n) = ([0.0f32; 3], 0);
                for &j in &skin_near[i] {
                    let j = j as usize;
                    if at[j] != u32::MAX || g[j] > 0.0 {
                        continue;
                    }
                    let t = g[i] / (g[i] - g[j]);
                    let there = add3(out.verts[j].pos, mul3(out.verts[j].nor, loose));
                    sum = add3(sum, add3(here, mul3(sub(there, here), t)));
                    n += 1;
                }
                if n > 0 {
                    out.verts[at[i] as usize].pos = mul3(sum, 1.0 / n as f32);
                }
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
        // A top hangs over the body rather than following it (laid over the smoothed body, above),
        // then draped a little, each pass a step in and a slightly bigger one back (Taubin's: no
        // shrinking), and kept off the skin only enough not to pass through it: it rests on the
        // chest, the shoulders and the shoulder blades and bridges the hollows between (the abs,
        // under the pecs, the spine), a little stiff, as cloth is. Held half its looseness off
        // every point of the skin it followed every muscle, shrink-wrapped. (Trousers as before:
        // jeans hug.)
        let top = c.collar.is_some();
        if top {
            // (stiff: laid over the body's broad shape, not its detail: the skin it covers smoothed
            // hard (Taubin's, many passes: the muscles, the grooves between them, the crevices
            // gone, the torso's shape and size kept), the top hung its looseness off that, along
            // that smooth surface's own normals; its cut edges where they are)
            let mut smooth: Vec<V3> = (0..bare).map(|i| out.verts[i].pos).collect();
            for _ in 0..100 {
                for &lambda in &[0.6f32, -0.62] {
                    let was = smooth.clone();
                    for i in 0..bare {
                        if at[i] == u32::MAX || near[i].is_empty() || edge[i] {
                            continue;
                        }
                        let mut m = [0.0f32; 3];
                        for &j in &near[i] {
                            m = add3(m, was[j as usize]);
                        }
                        let m = mul3(m, 1.0 / near[i].len() as f32);
                        smooth[i] = add3(was[i], mul3(sub(m, was[i]), lambda));
                    }
                }
            }
            // (and over the torso, its hollows filled: smoothing takes out the small detail, but
            // the broad hollows (under the pecs, down the breastbone, the navel, the small of the
            // back) were too wide for it, and the top showed them: little breasts and a belly
            // button. Each point of the torso below the middle of the points round it is lifted to
            // it, out only, until nothing is: the surface cloth spanning the body would rest on.
            // Only where the skin is all the torso's: the armpits, between the arms and the
            // body, stay as they are, or the cloth would web across them)
            {
                let mut n0 = vec![[0.0f32; 3]; bare];
                for t in &tris {
                    let [a, b, d] = t.map(|i| smooth[i as usize]);
                    let n = cross(sub(b, a), sub(d, a));
                    for &i in t {
                        n0[i as usize] = add3(n0[i as usize], n);
                    }
                }
                let agree: f32 = (0..bare).filter(|&i| at[i] != u32::MAX).map(|i| dot3(n0[i], out.verts[i].nor).signum()).sum();
                let sign = if agree < 0.0 { -1.0 } else { 1.0 };
                let torso_only = |i: usize| {
                    let v = &out.verts[i];
                    (0..4).filter(|&k| { let b = v.bones[k] as usize; b == B_TORSO || b == B_BELLY || b == B_HIP }).map(|k| v.weights[k]).sum::<f32>() > 0.92
                };
                let lift: Vec<usize> = (0..bare).filter(|&i| at[i] != u32::MAX && !edge[i] && !near[i].is_empty() && torso_only(i)).collect();
                let dir: Vec<V3> = (0..bare).map(|i| mul3(norm(n0[i]), sign)).collect();
                for _ in 0..160 {
                    let was = smooth.clone();
                    for &i in &lift {
                        let mut m = [0.0f32; 3];
                        for &j in &near[i] {
                            m = add3(m, was[j as usize]);
                        }
                        let m = mul3(m, 1.0 / near[i].len() as f32);
                        let d = dot3(sub(m, was[i]), dir[i]);
                        if d > 0.0 {
                            smooth[i] = add3(was[i], mul3(dir[i], d));
                        }
                    }
                }
            }
            let mut sn = vec![[0.0f32; 3]; bare];
            for t in &tris {
                let [a, b, d] = t.map(|i| smooth[i as usize]);
                let n = cross(sub(b, a), sub(d, a));
                for &i in t {
                    sn[i as usize] = add3(sn[i as usize], n);
                }
            }
            // (the smooth surface's normals turned out, all of them one way: the way most of the
            // skin's face; vertex by vertex, the navel's, which face into it, turned the cloth in)
            let agree: f32 = (0..bare).filter(|&i| at[i] != u32::MAX).map(|i| dot3(sn[i], out.verts[i].nor).signum()).sum();
            let out_sign = if agree < 0.0 { -1.0 } else { 1.0 };
            for i in 0..bare {
                if at[i] == u32::MAX || edge[i] {
                    continue;
                }
                let loose = c.on[i].unwrap().0;
                let n = mul3(norm(sn[i]), out_sign);
                out.verts[at[i] as usize].pos = add3(smooth[i], mul3(n, loose));
            }
            drape_solve(&mut out.verts, &at, &tris, &edge, bare, under.as_deref());
        }
        // (a top's drape is the solver's, above)
        let (passes, steps): (u32, &[f32]) = if top { (0, &[]) } else { (c.drape, &[0.5]) };
        for _ in 0..passes {
            for &lambda in steps {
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
                    v.pos = add3(v.pos, mul3(sub(m, v.pos), lambda));
                    let (skin_at, n, loose) = (out.verts[i].pos, out.verts[i].nor, c.on[i].unwrap().0);
                    let floor = if top { 0.003 } else { loose * 0.5 };
                    let v = &mut out.verts[at[i] as usize];
                    let d = dot3(sub(v.pos, skin_at), n);
                    if d < floor {
                        v.pos = add3(v.pos, mul3(n, floor - d));
                    }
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
        if top {
            // (and smoothed over each vertex's neighbours: where the skin's triangles crowd (the
            // navel's rings, the nipples'), the cloth over them is flat but its tiny triangles
            // tilt this way and that, and lit by their normals a flat front showed a navel)
            for _ in 0..4 {
                let was: Vec<V3> = out.verts.iter().map(|v| v.nor).collect();
                for i in 0..bare {
                    if at[i] == u32::MAX || near[i].is_empty() {
                        continue;
                    }
                    let mut n = was[at[i] as usize];
                    for &j in &near[i] {
                        if at[j as usize] != u32::MAX {
                            n = add3(n, was[at[j as usize] as usize]);
                        }
                    }
                    out.verts[at[i] as usize].nor = norm(n);
                }
            }
        }
        // (the garment under a top, where the top wholly covers it, not drawn: as a game hides
        // what's tucked under a shirt; there it only ever showed through, the trousers' waist
        // poking out through a T-shirt's front. A band under the top's hem stays: no gap)
        if c.collar.is_some() {
            if let Some((start, utris, uat)) = under_tris.take() {
                let inside = |i: u32| at[i as usize] != u32::MAX && !edge[i as usize];
                let kept: Vec<u32> = utris.iter().filter(|t| !t.iter().all(|&i| inside(i))).flat_map(|t| t.map(|i| uat[i as usize])).collect();
                out.indices.splice(start..start + utris.len() * 3, kept);
            }
        }
        let start = out.indices.len();
        out.indices.extend(tris.iter().flat_map(|t| t.map(|i| at[i as usize])));
        under = Some(at.clone());
        under_tris = Some((start, tris.clone(), at.clone()));

        // Emit solidified turned-under thickness rims along every garment boundary loop (hems,
        // cuffs, collars, V-necks) so garments look like thick tailored fabric, never paper shells.
        let mut inner_at = vec![u32::MAX; bare];
        for &(a, b) in &boundary_edges {
            for idx in [a, b] {
                if inner_at[idx as usize] == u32::MAX {
                    let sv = out.verts[idx as usize];
                    let ov = out.verts[at[idx as usize] as usize];
                    let loose = c.on[idx as usize].unwrap().0;
                    // Turn cleanly inward toward the skin surface, slightly darkened for hem shadow:
                    // straight in from the edge as it lies (a neckline's moved along its line), to
                    // just off the skin, an even narrow band
                    let _ = loose;
                    let depth = (dot3(sub(ov.pos, sv.pos), sv.nor) - 0.0015).max(0.0);
                    let inner_pos = sub(ov.pos, mul3(sv.nor, depth));
                    let rim_nor = norm(sub(inner_pos, ov.pos));
                    let mut col = ov.col;
                    // (the turned-under inside, in its own shadow)
                    col[0] *= 0.45;
                    col[1] *= 0.45;
                    col[2] *= 0.45;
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
    // Emit CC0 MakeHuman belted tunic (`gi_top`) & loose trousers (`gi_pants`) for karate gi
    // outfits (before the trim, which lays the gi's lapels on the tunic). Outfit 0's sleeves are
    // short: the tunic's sleeve past GI_SHORT_SLEEVE down the arm is drawn up onto that line (its
    // hem there straight, not the sawtooth cutting its triangles left), and goes with the upper
    // arm; the skin shows below it (see `under`)
    if use_cc0_gi {
        for (mut gv, gi) in gi_proxies {
            if outfit == 0 {
                for v in &mut gv {
                    let main = v.bones[0] as usize;
                    if !(B_UPPER.contains(&main) || B_FORE.contains(&main)) {
                        continue;
                    }
                    let side_i = if v.pos[2] < 0.0 { 0usize } else { 1usize };
                    let mut q = world(&up_inv_cc0[side_i], v.pos);
                    if -q[1] > GI_SHORT_SLEEVE {
                        q[1] = -GI_SHORT_SLEEVE;
                        v.pos = world(&bind[B_UPPER[side_i]], q);
                        v.bones = [B_UPPER[side_i] as f32, 0.0, 0.0, 0.0];
                        v.weights = [1.0, 0.0, 0.0, 0.0];
                        v.corr = NO_CORR;
                    }
                }
            }
            let first = out.verts.len() as u32;
            out.verts.extend(gv);
            out.indices.extend(gi.into_iter().map(|i| first + i));
        }
    }
    // Clean medium-res 3D skinned costume trim across all outfits (replaces jagged per-vertex
    // painting on coarse garment triangles): gi/suit lapels, cargo pockets, hoodie kangaroo pouch,
    // boxer waistband, and tracksuit racing stripes + zipper.
    if out.verts.len() > bare {
        let cloth_verts: Vec<SkinVert> = out.verts[bare..].to_vec();
        // (and its triangles: the front of the clothes is found on them)
        let cloth_tris: Vec<[usize; 3]> = out.indices.chunks_exact(3).map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]).filter(|t| t.iter().all(|&i| i >= bare)).collect();
        let mut add_ribbon = |stations: &[(V3, V3, V3, SkinVert)], half_w: f32, lift: f32, col: V3, mat: f32| {
            if stations.len() < 2 {
                return;
            }
            let base = out.verts.len() as u32;
            for &(pos, nor, tang, ref src) in stations {
                let n = norm(nor);
                let t = norm(tang);
                for s in [-1.0f32, 1.0f32] {
                    let p = add3(add3(pos, mul3(n, lift)), mul3(t, s * half_w));
                    out.verts.push(SkinVert {
                        pos: p,
                        nor: n,
                        col: [col[0], col[1], col[2], mat],
                        bones: src.bones,
                        weights: src.weights,
                        corr: src.corr,
                        fold: src.fold,
                        hair: src.hair,
                    });
                }
            }
            for i in 0..(stations.len() as u32 - 1) {
                let a = base + i * 2;
                let b = a + 1;
                let c = a + 2;
                let d = a + 3;
                let ab = sub(out.verts[b as usize].pos, out.verts[a as usize].pos);
                let ac = sub(out.verts[c as usize].pos, out.verts[a as usize].pos);
                if dot3(cross(ab, ac), stations[i as usize].1) >= 0.0 {
                    out.indices.extend_from_slice(&[a, b, c, b, d, c]);
                } else {
                    out.indices.extend_from_slice(&[a, c, b, b, c, d]);
                }
            }
        };

        // The front of the clothes at (y, z): where a ray from in front meets them first (their
        // outermost layer: a top over trousers, a tunic over the skin's), on the cloth's own
        // triangles, its normal and skinning interpolated there; so a strip laid along it follows
        // the cloth exactly (taken from the nearest vertex, or an average of those round it, it
        // stepped in and out, dipping under the cloth on a curve: a zip in dashes, a pocket sunk)
        let front_torso = |y: f32, z: f32| -> Option<SkinVert> {
            let mut best: Option<(f32, SkinVert)> = None;
            for t in &cloth_tris {
                let [a, b, c] = t.map(|i| &cloth_verts[i - bare]);
                if [a, b, c].iter().any(|v| { let m = v.bones[0] as usize; B_UPPER.contains(&m) || B_FORE.contains(&m) || B_THIGH.contains(&m) || B_SHIN.contains(&m) }) {
                    continue;
                }
                // (barycentric in the (y, z) plane)
                let (ay, az, by, bz, cy, cz) = (a.pos[1], a.pos[2], b.pos[1], b.pos[2], c.pos[1], c.pos[2]);
                let det = (by - ay) * (cz - az) - (cy - ay) * (bz - az);
                if det.abs() < 1e-10 {
                    continue;
                }
                let u = ((y - ay) * (cz - az) - (cy - ay) * (z - az)) / det;
                let v = ((by - ay) * (z - az) - (y - ay) * (bz - az)) / det;
                if u < -1e-4 || v < -1e-4 || u + v > 1.0 + 1e-4 {
                    continue;
                }
                let w = [1.0 - u - v, u, v];
                let x = a.pos[0] * w[0] + b.pos[0] * w[1] + c.pos[0] * w[2];
                if x < 0.03 || best.as_ref().is_some_and(|(bx, _)| *bx >= x) {
                    continue;
                }
                let k = (0..3).max_by(|&i, &j| w[i].total_cmp(&w[j])).unwrap_or(0);
                let mut s = *[a, b, c][k];
                s.pos = [x, y, z];
                s.nor = norm(add3(add3(mul3(a.nor, w[0]), mul3(b.nor, w[1])), mul3(c.nor, w[2])));
                best = Some((x, s));
            }
            best.map(|(_, s)| s)
        };

        match outfit {
            // Gi (0, 1) & Agent Suit (99): clean V-neck lapels following the chest opening
            0 | 1 | 99 => {
                let v_depth = if outfit == 0 { 0.24 } else { 0.20 };
                let lap_col = if outfit == 99 { shade_(dark, 1.45) } else { look.trim };
                let lap_mat = if outfit == 99 { M_SHINY } else { M_CLOTH };
                let n_steps = 30usize;
                for side in [-1.0f32, 1.0f32] {
                    let mut st: Vec<(V3, V3, V3, SkinVert)> = Vec::new();
                    for k in 0..=n_steps {
                        let f = k as f32 / n_steps as f32;
                        let below = 0.02 + f * (v_depth - 0.01);
                        let y = neck[1] - below;
                        let z = side * (0.085 * (1.0 - below / v_depth).max(0.0) + 0.018);
                        if let Some(v) = front_torso(y, z) {
                            let mut p = v.pos;
                            p[1] = y;
                            p[2] = z;
                            st.push((p, v.nor, [0.0, 0.0, 1.0], v));
                        }
                    }
                    for _ in 0..2 {
                        let prev: Vec<f32> = st.iter().map(|s| s.0[0]).collect();
                        for i in 1..st.len().saturating_sub(1) {
                            st[i].0[0] = 0.25 * prev[i - 1] + 0.5 * prev[i] + 0.25 * prev[i + 1];
                        }
                    }
                    add_ribbon(&st, 0.017, 0.0042, lap_col, lap_mat);
                }
                // Gi center crossover strip below the V down to the belt
                if matches!(outfit, 0 | 1) {
                    let mut st: Vec<(V3, V3, V3, SkinVert)> = Vec::new();
                    let y0 = neck[1] - v_depth;
                    let y1 = hip + 0.04;
                    for k in 0..=24usize {
                        let y = y0 + (y1 - y0) * (k as f32 / 24.0);
                        if let Some(v) = front_torso(y, 0.0) {
                            let mut p = v.pos;
                            p[1] = y;
                            p[2] = 0.0;
                            st.push((p, v.nor, [0.0, 0.0, 1.0], v));
                        }
                    }
                    add_ribbon(&st, 0.018, 0.0042, lap_col, lap_mat);
                }
            }
            // Cargo trousers (2): clean outer-thigh cargo pockets with top flap
            2 => {
                let pkt_col = shade_(look.bottom, 0.84);
                let flap_col = shade_(look.bottom, 0.72);
                for side in [-1.0f32, 1.0f32] {
                    let mut st: Vec<(V3, V3, V3, SkinVert)> = Vec::new();
                    for k in 0..=6usize {
                        let y = hip - 0.16 - 0.14 * (k as f32 / 6.0);
                        let best = cloth_verts
                            .iter()
                            .filter(|v| {
                                let main = v.bones[0] as usize;
                                B_THIGH.contains(&main) && (v.pos[1] - y).abs() < 0.04 && v.pos[0].abs() < 0.045 && v.pos[2] * side > 0.08
                            })
                            .max_by(|a, b| (a.pos[2] * side).total_cmp(&(b.pos[2] * side)));
                        if let Some(v) = best {
                            let mut p = v.pos;
                            p[0] = 0.0;
                            p[1] = y;
                            st.push((p, [0.0, 0.0, side], [1.0, 0.0, 0.0], *v));
                        }
                    }
                    add_ribbon(&st, 0.052, 0.0055, pkt_col, M_TWILL);
                    if st.len() >= 2 {
                        add_ribbon(&st[..2], 0.054, 0.0072, flap_col, M_TWILL);
                    }
                }
            }
            // Hoodie (3): clean trapezoid kangaroo pouch on lower front belly
            3 => {
                // (the pouch a shade off the hoodie, its seams darker; on a near-black hoodie,
                // where darker shows nothing, lighter: the stitching catching the light)
                let dark_top = look.top[0] * 0.3 + look.top[1] * 0.59 + look.top[2] * 0.11 < 0.12;
                let (pouch_col, trim_col) = if dark_top {
                    (look.top.map(|c| c + 0.007), look.top.map(|c| c + 0.04))
                } else {
                    (shade_(look.top, 0.88), shade_(look.top, 0.68))
                };
                let y_bot = hip + 0.03;
                let ph = 0.14f32;
                let (cols, rows) = (8usize, 4usize);
                let mut grid: Vec<Option<SkinVert>> = vec![None; (cols + 1) * (rows + 1)];
                for r in 0..=rows {
                    let fy = r as f32 / rows as f32;
                    let y = y_bot + fy * ph;
                    let half_w = 0.118 - 0.038 * fy;
                    for c in 0..=cols {
                        let fz = c as f32 / cols as f32 * 2.0 - 1.0;
                        let z = fz * half_w;
                        if let Some(mut v) = front_torso(y, z) {
                            // (a pouch of the same cloth sewn on: a little proud of the front, as
                            // it curves; lit as it is)
                            let lift = if r == 0 || r == rows || c == 0 || c == cols { 0.003 } else { 0.007 };
                            v.pos = add3(v.pos, mul3(v.nor, lift));
                            let edge = c == 0 || c == cols || r == rows;
                            let col = if edge { trim_col } else { pouch_col };
                            v.col = [col[0], col[1], col[2], M_KNIT];
                            grid[r * (cols + 1) + c] = Some(v);
                        }
                    }
                }
                let mut vmap: Vec<u32> = vec![u32::MAX; grid.len()];
                for (idx, g) in grid.iter().enumerate() {
                    if let Some(v) = g {
                        vmap[idx] = out.verts.len() as u32;
                        out.verts.push(*v);
                    }
                }
                for r in 0..rows {
                    for c in 0..cols {
                        let i00 = vmap[r * (cols + 1) + c];
                        let i10 = vmap[r * (cols + 1) + c + 1];
                        let i01 = vmap[(r + 1) * (cols + 1) + c];
                        let i11 = vmap[(r + 1) * (cols + 1) + c + 1];
                        if i00 != u32::MAX && i10 != u32::MAX && i01 != u32::MAX && i11 != u32::MAX {
                            // (wound to face out, the way the cloth under it does)
                            let (p0, p1, p2) = (out.verts[i00 as usize].pos, out.verts[i01 as usize].pos, out.verts[i10 as usize].pos);
                            if dot3(cross(sub(p1, p0), sub(p2, p0)), out.verts[i00 as usize].nor) >= 0.0 {
                                out.indices.extend_from_slice(&[i00, i01, i10, i10, i01, i11]);
                            } else {
                                out.indices.extend_from_slice(&[i00, i10, i01, i10, i11, i01]);
                            }
                        }
                    }
                }
            }
            // Boxer trunks (4): clean elastic waistband ring around top of shorts
            4 => {
                let n_seg = 24usize;
                let y_mid = waist_top - 0.022;
                let mut ring: Vec<(V3, V3, V3, SkinVert)> = Vec::new();
                for k in 0..=n_seg {
                    let ang = (k % n_seg) as f32 / n_seg as f32 * PI * 2.0;
                    let (dx, dz) = (ang.cos(), ang.sin());
                    let best = cloth_verts
                        .iter()
                        .filter(|v| (v.pos[1] - y_mid).abs() < 0.045)
                        .max_by(|a, b| {
                            let da = a.pos[0] * dx + a.pos[2] * dz;
                            let db = b.pos[0] * dx + b.pos[2] * dz;
                            da.total_cmp(&db)
                        });
                    if let Some(v) = best {
                        let mut p = v.pos;
                        p[1] = y_mid;
                        ring.push((p, [dx, 0.0, dz], [0.0, 1.0, 0.0], *v));
                    }
                }
                add_ribbon(&ring, 0.022, 0.004, look.trim, M_SHINY);
            }
            // Tracksuit (5): crisp medium-res 3D dual racing stripes + front center zipper
            5 => {
                let stripe_col = look.trim;
                let zip_tape = shade_(look.gi, 0.45);
                let zip_metal = [0.78, 0.80, 0.84];

                // 1. Dual outer trouser leg stripes
                let leg_top = hip + 0.02;
                let leg_bot = ankle + 0.065;
                for side in [-1.0f32, 1.0f32] {
                    let n_steps = 16usize;
                    for &x_off in &[-0.0085f32, 0.0085f32] {
                        let mut st: Vec<(V3, V3, V3, SkinVert)> = Vec::new();
                        for k in 0..=n_steps {
                            let y = leg_top + (leg_bot - leg_top) * (k as f32 / n_steps as f32);
                            let best = cloth_verts
                                .iter()
                                .filter(|v| {
                                    let main = v.bones[0] as usize;
                                    let is_leg = main == B_HIP || B_THIGH.contains(&main) || B_SHIN.contains(&main);
                                    is_leg && (v.pos[1] - y).abs() < 0.05 && (v.pos[0] - x_off).abs() < 0.045 && v.pos[2] * side > 0.05
                                })
                                .max_by(|a, b| {
                                    let sa = a.pos[2] * side - (a.pos[0] - x_off).abs() * 0.6 - (a.pos[1] - y).abs() * 0.5;
                                    let sb = b.pos[2] * side - (b.pos[0] - x_off).abs() * 0.6 - (b.pos[1] - y).abs() * 0.5;
                                    sa.total_cmp(&sb)
                                });
                            if let Some(v) = best {
                                let mut p = v.pos;
                                p[0] = x_off;
                                p[1] = y;
                                st.push((p, [0.0, 0.0, side], [1.0, 0.0, 0.0], *v));
                            }
                        }
                        for _ in 0..2 {
                            let prev: Vec<f32> = st.iter().map(|s| s.0[2]).collect();
                            for i in 1..st.len().saturating_sub(1) {
                                st[i].0[2] = 0.25 * prev[i - 1] + 0.5 * prev[i] + 0.25 * prev[i + 1];
                            }
                        }
                        add_ribbon(&st, 0.0048, 0.0032, stripe_col, M_SHINY);
                    }
                }

                // 2. Dual outer sleeve stripes
                let up_inv = [invert(&bind[B_UPPER[0]]), invert(&bind[B_UPPER[1]])];
                for side_i in 0..2 {
                    let side = if side_i == 0 { -1.0f32 } else { 1.0f32 };
                    let n_steps = 14usize;
                    for &x_off in &[-0.0075f32, 0.0075f32] {
                        let mut st: Vec<(V3, V3, V3, SkinVert)> = Vec::new();
                        for k in 0..=n_steps {
                            let d_arm = 0.02 + 0.51 * (k as f32 / n_steps as f32);
                            let best = cloth_verts
                                .iter()
                                .filter(|v| {
                                    let main = v.bones[0] as usize;
                                    if main != B_UPPER[side_i] && main != B_FORE[side_i] {
                                        return false;
                                    }
                                    let q = world(&up_inv[side_i], v.pos);
                                    (-q[1] - d_arm).abs() < 0.045 && (q[0] - x_off).abs() < 0.035 && q[2] * side > 0.015
                                })
                                .max_by(|a, b| {
                                    let qa = world(&up_inv[side_i], a.pos);
                                    let qb = world(&up_inv[side_i], b.pos);
                                    let sa = qa[2] * side - (qa[0] - x_off).abs() * 0.6 - (-qa[1] - d_arm).abs() * 0.5;
                                    let sb = qb[2] * side - (qb[0] - x_off).abs() * 0.6 - (-qb[1] - d_arm).abs() * 0.5;
                                    sa.total_cmp(&sb)
                                });
                            if let Some(v) = best {
                                let mut q = world(&up_inv[side_i], v.pos);
                                q[0] = x_off;
                                q[1] = -d_arm;
                                let p = world(&bind[B_UPPER[side_i]], q);
                                let n = norm(sub(world(&bind[B_UPPER[side_i]], [q[0], q[1], q[2] + side]), p));
                                let t = norm(sub(world(&bind[B_UPPER[side_i]], [q[0] + 1.0, q[1], q[2]]), p));
                                st.push((p, n, t, *v));
                            }
                        }
                        for _ in 0..2 {
                            let prev: Vec<V3> = st.iter().map(|s| s.0).collect();
                            for i in 1..st.len().saturating_sub(1) {
                                st[i].0 = add3(mul3(prev[i], 0.5), mul3(add3(prev[i - 1], prev[i + 1]), 0.25));
                            }
                        }
                        add_ribbon(&st, 0.0042, 0.0032, stripe_col, M_SHINY);
                    }
                }

                // 3. Crisp center front zipper
                let zip_top = neck[1] - 0.062;
                let zip_bot = hip + 0.005;
                let n_zip = 48usize;
                let mut zip_st: Vec<(V3, V3, V3, SkinVert)> = Vec::new();
                for k in 0..=n_zip {
                    let y = zip_top + (zip_bot - zip_top) * (k as f32 / n_zip as f32);
                    if let Some(v) = front_torso(y, 0.0) {
                        let mut p = v.pos;
                        p[1] = y;
                        p[2] = 0.0;
                        zip_st.push((p, v.nor, [0.0, 0.0, 1.0], v));
                    }
                }
                for _ in 0..2 {
                    let prev: Vec<f32> = zip_st.iter().map(|s| s.0[0]).collect();
                    for i in 1..zip_st.len().saturating_sub(1) {
                        zip_st[i].0[0] = 0.25 * prev[i - 1] + 0.5 * prev[i] + 0.25 * prev[i + 1];
                    }
                }
                add_ribbon(&zip_st, 0.009, 0.0028, zip_tape, M_TWILL);
                add_ribbon(&zip_st, 0.0032, 0.0040, zip_metal, M_SHINY);
            }
            _ => {}
        }
    }
    for sec in &over {
        sec.mesh(&mut out);
    }
    // Generate realistic 3D sculpted scalp hair locks for all 9 styles directly on the fitted skull
    let skin_snap: Vec<SkinVert> = out.verts[..bare].to_vec();
    mh_generate_hair(&mut out, &skin_snap, &indices, look, bind, &head_inv, k);
    mh_facial_hair(&mut out, bare, &indices, &mh.marks, look, bind, mouth_corner);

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
                        }
                    }
                }
            }
        }
    }

    let (skin, rest) = out.verts.split_at_mut(bare);
    mh_occlusion(skin, rest);
    if !look.agent {
        mh_mouth(&mut out.verts, &mut out.indices, &mh.marks, bare, &bind[B_HEAD], mouth);
    }
    SkinMesh { verts: out.verts, indices: out.indices, bind_inv, key: look_key(look), fit: Some(fit) }
}
