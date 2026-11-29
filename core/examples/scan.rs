//! Scans a history for moments the picture breaks: at many points it jumps there and plays a
//! little, then checks every shape is finite and the camera frames the shapes.
//!
//!     cargo run --release -p gitjourney-core --example scan -- solidcraft.hist [3d]

use gitjourney_core::journeyview::{Action, Sim};

fn main() {
    let path = std::env::args().nth(1).expect("a history file");
    let three = std::env::args().nth(2).as_deref() == Some("3d");
    let text = std::fs::read_to_string(&path).expect("readable");
    let mut sim = Sim::new();
    let mut cur: Option<(f64, String, Vec<(String, Action)>)> = None;
    let flush = |sim: &mut Sim, c: Option<(f64, String, Vec<(String, Action)>)>| {
        if let Some((ts, a, ch)) = c {
            let refs: Vec<(&str, Action)> = ch.iter().map(|(p, a)| (p.as_str(), *a)).collect();
            sim.add_commit(ts, &a, &refs);
        }
    };
    for line in text.lines() {
        let mut f = line.split('\t');
        match f.next() {
            Some("C") => {
                flush(&mut sim, cur.take());
                let (_, ts, a) = (f.next(), f.next().unwrap_or("0"), f.next().unwrap_or(""));
                cur = Some((ts.parse().unwrap_or(0.0), a.to_string(), Vec::new()));
            }
            Some(k @ ("A" | "M" | "D")) => {
                if let (Some(c), Some(p)) = (cur.as_mut(), f.next()) {
                    c.2.push((p.to_string(), match k { "A" => Action::Add, "M" => Action::Modify, _ => Action::Delete }));
                }
            }
            _ => {}
        }
    }
    flush(&mut sim, cur.take());
    sim.set_aspect(1.6);
    sim.set_mode3d(three);
    let (start, end) = (sim.start(), sim.end());
    let mut out = Vec::new();
    let mut bad = 0;
    let n = 400;
    for k in 0..=n {
        let at = start + (end - start) * k as f64 / n as f64;
        sim.seek(at);
        sim.playing = true;
        sim.seconds_per_day = 0.25;
        for _ in 0..30 {
            sim.step(1.0 / 60.0);
        }
        sim.draw(&mut out);
        let cam = sim.camera();
        let finite = out.iter().all(|i| i.a.iter().chain(i.b.iter()).chain(i.color.iter()).all(|v| v.is_finite()) && i.width.is_finite());
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for i in &out {
            for p in [i.a, i.b] {
                lo = [lo[0].min(p[0]), lo[1].min(p[1])];
                hi = [hi[0].max(p[0]), hi[1].max(p[1])];
            }
        }
        // shapes within the camera's view (a little slack); the view not far bigger than them
        let (cx, cy, hw, hh) = (cam[0], cam[1], cam[2], cam[3]);
        let inside = out.iter().filter(|i| (i.a[0] - cx).abs() <= hw * 1.2 && (i.a[1] - cy).abs() <= hh * 1.2).count();
        let frac = inside as f32 / out.len().max(1) as f32;
        // (and the view not far bigger than where most shapes are: one stray shape far away
        // makes the camera frame it and the tree shrinks to nothing)
        let mut xs: Vec<f32> = out.iter().map(|i| (i.a[0] - cx).abs().max((i.a[1] - cy).abs())).collect();
        xs.sort_by(f32::total_cmp);
        let bulk = xs.get(xs.len() * 95 / 100).copied().unwrap_or(0.0).max(50.0);
        let framed = hw.max(hh) < bulk * 6.0;
        let ok = finite && cam.iter().all(|v| v.is_finite()) && frac > 0.5 && framed;
        if !ok || k % 50 == 0 {
            let d = (at - start) / 86400.0;
            println!(
                "{} {k:3}/{n} day {d:7.1}: {} shapes, finite {finite}, in view {:.0}%, cam ({cx:.0},{cy:.0}) half {hw:.0}x{hh:.0}, extent x {:.0}..{:.0} y {:.0}..{:.0}, heals {}",
                if ok { "  " } else { "!!" }, out.len(), frac * 100.0, lo[0], hi[0], lo[1], hi[1], sim.heals()
            );
        }
        if !ok {
            bad += 1;
        }
    }
    println!("{bad} bad points of {}", n + 1);
}
