//! Profiles the playback's simulation on a real history, as the page drives it:
//!
//!     curl 'http://127.0.0.1:8787/history?repo=bevyengine/bevy' > bevy.hist
//!     cargo run --release -p gitjourney-core --example profile -- bevy.hist
//!
//! Times loading the commits, jumps (seek), and frames while playing and paused (step and draw
//! separately), in 2D and 3D.

use gitjourney_core::journeyview::{Action, Sim};
use std::time::Instant;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

struct Stat(Vec<f64>);
impl Stat {
    fn show(&mut self, name: &str) {
        self.0.sort_by(f64::total_cmp);
        let n = self.0.len().max(1);
        let avg = self.0.iter().sum::<f64>() / n as f64;
        let p95 = self.0[(n * 95 / 100).min(n - 1)];
        let max = self.0.last().copied().unwrap_or(0.0);
        println!("  {name:<22} avg {avg:7.3} ms   p95 {p95:7.3} ms   max {max:7.3} ms");
    }
}

fn frames(sim: &mut Sim, n: usize) {
    let (mut step, mut draw, mut out) = (Stat(vec![]), Stat(vec![]), Vec::new());
    for _ in 0..n {
        let t = Instant::now();
        sim.step(1.0 / 60.0);
        step.0.push(ms(t));
        let t = Instant::now();
        sim.draw(&mut out);
        draw.0.push(ms(t));
    }
    step.show("step");
    draw.show(&format!("draw ({} shapes)", out.len()));
}

fn main() {
    let path = std::env::args().nth(1).expect("a history file (the helper's /history output)");
    let text = std::fs::read_to_string(&path).expect("readable");
    let mut sim = Sim::new();
    let t = Instant::now();
    let (mut commits, mut cur): (usize, Option<(f64, String, Vec<(String, Action)>)>) = (0, None);
    let flush = |sim: &mut Sim, c: Option<(f64, String, Vec<(String, Action)>)>| {
        if let Some((ts, author, ch)) = c {
            let refs: Vec<(&str, Action)> = ch.iter().map(|(p, a)| (p.as_str(), *a)).collect();
            sim.add_commit(ts, &author, &refs);
        }
    };
    for line in text.lines() {
        let mut f = line.split('\t');
        match f.next() {
            Some("C") => {
                flush(&mut sim, cur.take());
                let (_, ts, author) = (f.next(), f.next().unwrap_or("0"), f.next().unwrap_or(""));
                cur = Some((ts.parse().unwrap_or(0.0), author.to_string(), Vec::new()));
                commits += 1;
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
    println!("{path}: {commits} commits, add_commit all {:.1} ms", ms(t));
    let (start, end) = (sim.start(), sim.end());
    sim.set_aspect(1.6);

    for (name, at) in [("seek to the end", end), ("seek to the middle", (start + end) / 2.0), ("seek to 90%", start + (end - start) * 0.9)] {
        let t = Instant::now();
        sim.seek(at);
        println!("{name:<22} {:8.1} ms   ({} files)", ms(t), sim.live_files());
    }

    for (mode, three) in [("2D", false), ("3D", true)] {
        sim.set_mode3d(three);
        sim.seek(start + (end - start) * 0.9);
        sim.playing = true;
        sim.seconds_per_day = 0.25;
        println!("{mode} playing (1 day = 0.25 s), 300 frames:");
        frames(&mut sim, 300);
        sim.playing = false;
        println!("{mode} paused, 120 frames:");
        frames(&mut sim, 120);
    }
}
