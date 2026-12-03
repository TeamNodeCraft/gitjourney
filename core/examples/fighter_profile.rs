//! Profiles gitFighter's simulation, a frame as the page drives it (advance, then build the scene),
//! on a real history, with no GitHub requests:
//!
//!     git log --reverse --topo-order --no-merges --no-renames --name-status \
//!       --format='@@%H%x09%at%x09%an%x09%s' | cargo run --release -p gitjourney-core --example fighter_profile
//!
//! Times finding the fights, then the busiest pair fight's frames: the intro, playing, and the
//! instant replays' slow motion (each its own section), with MakeHuman's bodies if baked.

use gitjourney_core::fighter::{set_human_base, Game};
use std::io::Read;
use std::time::Instant;

struct Stat(Vec<f64>);
impl Stat {
    fn show(&mut self, name: &str) {
        self.0.sort_by(f64::total_cmp);
        let n = self.0.len().max(1);
        let avg = self.0.iter().sum::<f64>() / n as f64;
        let p95 = self.0[(n * 95 / 100).min(n - 1)];
        let max = self.0.last().copied().unwrap_or(0.0);
        println!("  {name:<24} avg {avg:7.3} ms   p95 {p95:7.3} ms   max {max:7.3} ms   ({n} frames)");
    }
}

fn run(g: &mut Game, frames: usize, dt: f64) -> (Stat, Stat, usize) {
    let (mut adv, mut build, mut parts) = (Stat(vec![]), Stat(vec![]), 0);
    for _ in 0..frames {
        let t = Instant::now();
        g.advance(dt);
        adv.0.push(t.elapsed().as_secs_f64() * 1e3);
        let t = Instant::now();
        g.build(16.0 / 9.0);
        build.0.push(t.elapsed().as_secs_f64() * 1e3);
        parts = parts.max(g.scene.parts.len());
    }
    (adv, build, parts)
}

fn main() {
    let body = concat!(env!("CARGO_MANIFEST_DIR"), "/../www/fighter-body.bin");
    match std::fs::read(body) {
        Ok(b) => set_human_base(&b).expect("fighter-body.bin"),
        Err(_) => println!("(no fighter-body.bin: the rigid bodies)"),
    }
    let mut text = String::new();
    if std::env::args().nth(1).as_deref() == Some("--synthetic") {
        // (two people taking turns at the same few files, an hour or so apart: a long fight)
        let mut ts = 1_700_000_000u64;
        for i in 0..800u64 {
            let who = if (i / 3 + i % 2) % 2 == 0 { "Ann Lee" } else { "Bob Stone" };
            ts += 1800 + (i * 7919 % 5400);
            text.push_str(&format!("@@{i:040x}\t{ts}\t{who}\tfix: tweak parser part {i}\n"));
            for f in 0..1 + i % 3 {
                text.push_str(&format!("M\tsrc/{}.rs\n", ["parser", "lexer", "main", "ast", "eval"][((i + f) % 5) as usize]));
            }
        }
    } else {
        std::io::stdin().read_to_string(&mut text).unwrap();
    }
    let mut g = Game::new();
    let mut cur: Option<(f64, String, String, Vec<(String, u8)>)> = None;
    let mut n = 0;
    let t = Instant::now();
    let mut flush = |c: Option<(f64, String, String, Vec<(String, u8)>)>, g: &mut Game| {
        if let Some((ts, a, msg, ch)) = c {
            let ch: Vec<(&str, u8)> = ch.iter().map(|(p, x)| (p.as_str(), *x)).collect();
            g.add_commit_full(ts, &a, &msg, false, &ch);
            n += 1;
        }
    };
    for l in text.lines() {
        if let Some(r) = l.strip_prefix("@@") {
            flush(cur.take(), &mut g);
            let f: Vec<&str> = r.split('\t').collect();
            cur = Some((f[1].parse().unwrap(), f[2].to_string(), f.get(3).unwrap_or(&"").to_string(), Vec::new()));
        } else if let (Some(c), Some((st, p))) = (cur.as_mut(), l.split_once('\t')) {
            c.3.push((p.to_string(), match st.as_bytes()[0] { b'A' => 0, b'D' => 2, _ => 1 }));
        }
    }
    flush(cur.take(), &mut g);
    g.set_done(true);
    println!("{n} commits loaded in {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let t = Instant::now();
    let fights = g.fights().len();
    println!("{fights} fights found in {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let t = Instant::now();
    let battles = g.battles().len();
    println!("{battles} battles found in {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let Some(best) = (0..fights).max_by_key(|&i| g.fights()[i].exchanges) else { return };
    let t = Instant::now();
    g.start_episode(best);
    println!("fight {best} started in {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let t = Instant::now();
    let h = g.highlights(3);
    println!("highlights in {:.1} ms: {}", t.elapsed().as_secs_f64() * 1e3, h.replace('\n', " | "));

    let t = Instant::now();
    let c = gitjourney_core::voice::crowd(6.0, 0x51A5);
    for (name, slot) in [("Ann Lee", 0usize), ("Bob Stone", 1)] {
        let mut look = gitjourney_core::fighter::look_for(name, slot);
        look.robot = false;
        look.elite = false;
        let t = Instant::now();
        let m = gitjourney_core::fighter::human_mesh(&look);
        println!("{name}'s body: {} vertices, {} triangles, made in {:.1} ms", m.verts.len(), m.indices.len() / 3, t.elapsed().as_secs_f64() * 1e3);
    }
    println!("crowd, 6 s ({} samples) made in {:.1} ms", c.len(), t.elapsed().as_secs_f64() * 1e3);
    // (the room's baked backdrop: made again only when its key changes; every frame would be six
    // more passes of the room a frame)
    for room in 0..7 {
        g.room = room;
        g.scene.bake_world = true;
        let mut keys = std::collections::HashSet::new();
        let mut changes = 0;
        let mut last = 0;
        g.seek(0);
        g.playing = true;
        for _ in 0..600 {
            g.advance(1.0 / 60.0);
            g.build(16.0 / 9.0);
            if g.scene.world_key != last {
                changes += 1;
                last = g.scene.world_key;
            }
            keys.insert(g.scene.world_key);
        }
        println!("room {room}: backdrop baked {changes} times in 600 frames ({} keys)", keys.len());
    }
    g.scene.bake_world = false;
    println!("frames:");
    g.intro = true;
    g.intro_t = 0.0;
    g.playing = false;
    let (mut a, mut b, p) = run(&mut g, 600, 1.0 / 60.0);
    a.show("intro advance");
    b.show(&format!("intro build ({p} parts)"));
    g.intro = false;
    g.seek(0);
    g.playing = true;
    let (mut a, mut b, p) = run(&mut g, 3000, 1.0 / 60.0);
    a.show("play advance");
    b.show(&format!("play build ({p} parts)"));
    g.seek(0);
    g.speed = 0.25;
    g.replay = Some((0, usize::MAX));
    let (mut a, mut b, p) = run(&mut g, 1200, 1.0 / 60.0);
    a.show("slow-mo advance");
    b.show(&format!("slow-mo build ({p} parts)"));
}
