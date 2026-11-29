//! A native harness for the processing: `scripts/relax.sh run gitjourney-core` (from core/) runs this
//! under the JIT, so an edit to timeline.rs or journeyview.rs patches into the running loop. Each pass
//! times the timeline on synthetic repositories (contributors x weeks) and the playback's
//! simulation on a synthetic history, and prints checksums so a change in the output shows.

use gitjourney_core::journeyview::{Action, Sim};
use gitjourney_core::timeline;
use std::time::{Duration, Instant};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

/// A repo's packed stats: `contribs` contributors over `weeks` weeks, some weeks idle.
fn synthetic_repo(contribs: usize, weeks: usize) -> Vec<u32> {
    let mut rng = Rng(0x9e37_79b9);
    let mut data = vec![0u32; contribs * weeks * timeline::FIELDS];
    for c in 0..contribs {
        for w in 0..weeks {
            if rng.next() % (c as u32 + 2) == 0 {
                let o = (c * weeks + w) * timeline::FIELDS;
                data[o] = rng.next() % 20 + 1;
                data[o + 1] = rng.next() % 2000;
                data[o + 2] = rng.next() % 800;
            }
        }
    }
    data
}

/// A history: `commits` commits by 12 authors over a year, touching a nested tree of files.
fn synthetic_history(commits: usize) -> Sim {
    let mut rng = Rng(7);
    let mut sim = Sim::new();
    let mut files = Vec::new();
    for c in 0..commits {
        let mut changes = Vec::new();
        for _ in 0..(rng.next() % 12 + 1) {
            if files.is_empty() || rng.next() % 10 < 7 {
                let depth = rng.next() % 4 + 1;
                let mut path = String::new();
                for d in 0..depth {
                    path.push_str(&format!("d{}/", rng.next() % if d == 0 { 8 } else { 5 }));
                }
                path.push_str(&format!("f{}.{}", files.len(), ["rs", "md", "js", "toml"][(rng.next() % 4) as usize]));
                files.push(path.clone());
                changes.push((path, Action::Add));
            } else {
                let f = files[(rng.next() as usize) % files.len()].clone();
                changes.push((f, Action::Modify));
            }
        }
        let refs: Vec<(&str, Action)> = changes.iter().map(|(p, a)| (p.as_str(), *a)).collect();
        sim.add_commit(1.7e9 + c as f64 * 3000.0, &format!("dev{}", c % 12), &refs);
    }
    sim
}

fn main() {
    // (GitHub's stats endpoint gives at most 500 contributors; 20 years is ~1040 weeks)
    let repos: Vec<(usize, usize, Vec<u32>)> =
        [(12, 150), (100, 520), (500, 1040)].into_iter().map(|(c, wk)| (c, wk, synthetic_repo(c, wk))).collect();
    let passes: usize = std::env::var("PASSES").ok().and_then(|v| v.parse().ok()).unwrap_or(5);

    let mut out = Vec::new();
    let mut shapes = Vec::new();
    for pass in 0..passes {
        for (c, wk, data) in &repos {
            let t = Instant::now();
            let tl = timeline::build(*wk, *c, data).expect("packed length");
            tl.encode(&mut out);
            let dt = ms(t);
            let sum: f64 = out.iter().sum();
            println!("pass {pass} timeline {c} contributors x {wk} weeks: {dt:.3} ms, {} commits, checksum {sum:.1}", tl.weeks.last().map_or(0, |w| w.cumulative));
        }
        let t = Instant::now();
        let mut sim = synthetic_history(2000);
        sim.seek(sim.end());
        let build = ms(t);
        let t = Instant::now();
        for _ in 0..60 {
            sim.step(1.0 / 60.0);
            sim.draw(&mut shapes);
        }
        println!("pass {pass} playback: 2,000 commits, {} files: seek {build:.1} ms, 60 frames {:.2} ms, {} shapes", sim.live_files(), ms(t), shapes.len());
        if pass + 1 < passes {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}
