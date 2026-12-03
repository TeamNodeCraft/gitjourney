//! Native character & rigging inspector for gitFighter.
//! Excluded from the Wasm build; serves an interactive 3D studio UI on http://127.0.0.1:8021
//! backed directly by gitjourney-core's MakeHuman mesh generator, rig, facial hair, and poses.

use gitjourney_core::fighter::{
    inspect::{apply_style, build_mesh, pose_bones, skin_eval},
    look_for, set_human_base, BodyShape, Look, SkinMesh,
};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;

const UI_HTML: &str = include_str!("ui.html");

const SKIN_PALETTE: [[f32; 3]; 9] = [
    [0.82, 0.62, 0.50],
    [0.78, 0.56, 0.42],
    [0.72, 0.50, 0.36],
    [0.68, 0.45, 0.31],
    [0.60, 0.40, 0.26],
    [0.55, 0.33, 0.22],
    [0.45, 0.27, 0.16],
    [0.36, 0.20, 0.11],
    [0.24, 0.13, 0.07],
];

const HAIR_PALETTE: [[f32; 3]; 8] = [
    [0.015, 0.012, 0.012], // Jet Black
    [0.030, 0.020, 0.015], // Espresso
    [0.060, 0.030, 0.015], // Dark Brown
    [0.180, 0.090, 0.030], // Chestnut
    [0.550, 0.400, 0.150], // Honey Blonde
    [0.700, 0.580, 0.320], // Platinum Blonde
    [0.350, 0.080, 0.020], // Auburn / Ginger
    [0.450, 0.450, 0.470], // Silver Grey
];

struct Cache {
    key: String,
    mesh: Option<SkinMesh>,
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.to_string(), v.replace("%20", " "));
        }
    }
    map
}

fn f32_p(m: &HashMap<String, String>, k: &str, d: f32) -> f32 {
    m.get(k).and_then(|v| v.parse::<f32>().ok()).unwrap_or(d)
}

fn u8_p(m: &HashMap<String, String>, k: &str, d: u8) -> u8 {
    m.get(k).and_then(|v| v.parse::<u8>().ok()).unwrap_or(d)
}

fn u32_p(m: &HashMap<String, String>, k: &str, d: u32) -> u32 {
    m.get(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(d)
}

fn look_from_query(q: &HashMap<String, String>) -> (Look, String) {
    let mut look = look_for("Inspector", 0);
    look.robot = false;
    look.elite = false;
    look.agent = false;

    let outfit = u8_p(q, "outfit", 4);
    let skin_i = (u8_p(q, "skin", 2) as usize).min(SKIN_PALETTE.len() - 1);
    let hair_i = (u8_p(q, "hair_col", 2) as usize).min(HAIR_PALETTE.len() - 1);
    apply_style(&mut look, SKIN_PALETTE[skin_i], HAIR_PALETTE[hair_i], [0.16, 0.62, 0.96], outfit);

    look.hair_style = u8_p(q, "hair_style", 1).min(8);
    look.facial = u8_p(q, "facial", 2).min(4);
    look.headwear = u8_p(q, "headwear", 1).min(3);
    look.hands = u8_p(q, "hands", 2);
    look.glasses = u8_p(q, "glasses", 0) != 0;

    let body = BodyShape {
        age: f32_p(q, "age", 30.0).clamp(20.0, 85.0),
        gender: f32_p(q, "gender", 1.0).clamp(0.0, 1.0),
        muscle: f32_p(q, "muscle", 0.72).clamp(0.0, 1.0),
        weight: f32_p(q, "weight", 0.48).clamp(0.0, 1.0),
        height: f32_p(q, "height", 0.52).clamp(0.0, 1.0),
        african: f32_p(q, "african", 0.33).clamp(0.0, 1.0),
        asian: f32_p(q, "asian", 0.33).clamp(0.0, 1.0),
        caucasian: f32_p(q, "caucasian", 0.34).clamp(0.0, 1.0),
        face: u32_p(q, "face", 1),
    };
    look.body = body;
    look.height = 0.92 + body.height * 0.16;
    look.bulk = 0.88 + body.muscle * 0.22 + body.weight * 0.18;

    let key = format!(
        "{}:{}:{}:{}:{}:{}:{}:{}:{:.2}:{:.2}:{:.2}:{:.2}:{:.2}:{:.2}:{:.2}:{:.2}:{}",
        look.outfit,
        look.hair_style,
        look.facial,
        look.headwear,
        look.hands,
        look.glasses,
        skin_i,
        hair_i,
        body.age,
        body.gender,
        body.muscle,
        body.weight,
        body.height,
        body.african,
        body.asian,
        body.caucasian,
        body.face
    );
    (look, key)
}

fn build_payload(q: &HashMap<String, String>, cache: &Mutex<Cache>) -> Vec<u8> {
    let (look, key) = look_from_query(q);
    let pose_name = q.get("pose").map(|s| s.as_str()).unwrap_or("tpose");
    let expr = [
        f32_p(q, "jaw", 0.0),
        f32_p(q, "smile", 0.0),
        f32_p(q, "brow", 0.0),
        f32_p(q, "turn", 0.0),
        f32_p(q, "nod", 0.0),
        f32_p(q, "tilt", 0.0),
    ];

    let mut guard = cache.lock().unwrap();
    if guard.key != key || guard.mesh.is_none() {
        guard.mesh = Some(build_mesh(&look));
        guard.key = key;
    }
    let mesh = guard.mesh.as_ref().unwrap();
    let (pose, bones, segs) = pose_bones(pose_name, expr, look.height);
    let posed = skin_eval(mesh, &pose, &bones);

    let n_verts = posed.len() as u32;
    let n_indices = mesh.indices.len() as u32;
    let n_segs = segs.len() as u32;

    // Header (3 u32) + Verts (18 f32 each) + Indices (u32) + Segs (7 f32 each)
    let mut bytes = Vec::with_capacity(
        12 + (n_verts as usize) * 18 * 4 + (n_indices as usize) * 4 + (n_segs as usize) * 7 * 4,
    );
    bytes.extend_from_slice(&n_verts.to_le_bytes());
    bytes.extend_from_slice(&n_indices.to_le_bytes());
    bytes.extend_from_slice(&n_segs.to_le_bytes());

    for (v, orig) in posed.iter().zip(mesh.verts.iter()) {
        // Dominant bone for muscle/anatomy region coloring
        let mut best_k = 0usize;
        for k in 1..4 {
            if v.weights[k] > v.weights[best_k] {
                best_k = k;
            }
        }
        let dom_bone = v.bones[best_k];
        let vals: [f32; 18] = [
            v.pos[0],
            v.pos[1],
            v.pos[2],
            v.nor[0],
            v.nor[1],
            v.nor[2],
            v.col[0],
            v.col[1],
            v.col[2],
            v.col[3],
            v.hair[0],
            v.hair[1],
            v.hair[2],
            v.hair[3],
            orig.pos[0],
            orig.pos[1],
            orig.pos[2],
            dom_bone,
        ];
        for f in vals {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
    }
    for &idx in &mesh.indices {
        bytes.extend_from_slice(&idx.to_le_bytes());
    }
    for &(a, b, bone_id) in &segs {
        for f in [a[0], a[1], a[2], b[0], b[1], b[2], bone_id as f32] {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
    }
    bytes
}

fn handle(mut stream: TcpStream, cache: &Mutex<Cache>) {
    let mut buf = [0u8; 4096];
    let n = match stream.read(&mut buf) {
        Ok(n) if n > 0 => n,
        _ => return,
    };
    let req = String::from_utf8_lossy(&buf[..n]);
    let path = req
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/");

    if let Some(qstr) = path.strip_prefix("/api/mesh?") {
        let q = parse_query(qstr);
        let body = build_payload(&q, cache);
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(hdr.as_bytes());
        let _ = stream.write_all(&body);
    } else if path == "/" || path.starts_with("/?") {
        let body = UI_HTML.as_bytes();
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(hdr.as_bytes());
        let _ = stream.write_all(body);
    } else {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
}

fn main() {
    // Load MakeHuman base binary from www/fighter-body.bin
    let bin_path = std::env::var("MH_BIN")
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../www/fighter-body.bin").to_string());
    match std::fs::read(&bin_path) {
        Ok(bytes) => {
            set_human_base(&bytes).expect("invalid fighter-body.bin");
            eprintln!("gitFighter Inspector: loaded MakeHuman base ({} bytes)", bytes.len());
        }
        Err(e) => {
            eprintln!("gitFighter Inspector: warning — could not load {bin_path}: {e}");
        }
    }

    let port: u16 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(8021);
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).expect("failed to bind inspector port");
    eprintln!("gitFighter Character Inspector running at http://{addr}");

    let cache = Mutex::new(Cache { key: String::new(), mesh: None });
    for stream in listener.incoming().flatten() {
        handle(stream, &cache);
    }
}
