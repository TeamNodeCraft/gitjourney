//! A native harness for the processing: `relax run webapp-core` runs this under the JIT, so an edit
//! to lib.rs or timeline.rs patches into the running loop. Each pass times the image filters on a
//! 1920x1080 image and the timeline on synthetic repos (contributors x weeks), and prints a
//! checksum so a change in the output shows.

use std::time::{Duration, Instant};
use webapp_core::{timeline, Filter};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// A repo's packed stats: `contribs` contributors over `weeks` weeks, some weeks idle.
fn synthetic_repo(contribs: usize, weeks: usize) -> Vec<u32> {
    let mut seed = 0x9e37_79b9_u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let mut data = vec![0u32; contribs * weeks * timeline::FIELDS];
    for c in 0..contribs {
        for w in 0..weeks {
            if next() % (c as u32 + 2) == 0 {
                let o = (c * weeks + w) * timeline::FIELDS;
                data[o] = next() % 20 + 1;
                data[o + 1] = next() % 2000;
                data[o + 2] = next() % 800;
            }
        }
    }
    data
}

fn main() {
    let (w, h) = (1920usize, 1080usize);
    let image: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [(x * 255 / w) as u8, (y * 255 / h) as u8, ((x ^ y) & 0xff) as u8, 255]
        })
        .collect();
    let filters = [Filter::Grayscale, Filter::Invert, Filter::Brightness(40)];
    // (GitHub's stats endpoint gives at most 100 contributors; 20 years is ~1040 weeks)
    let repos: Vec<(usize, usize, Vec<u32>)> =
        [(12, 150), (100, 520), (100, 1040)].into_iter().map(|(c, wk)| (c, wk, synthetic_repo(c, wk))).collect();
    let passes: usize = std::env::var("PASSES").ok().and_then(|v| v.parse().ok()).unwrap_or(5);

    let mut out = Vec::new();
    for pass in 0..passes {
        for f in filters {
            let mut px = image.clone();
            let t = Instant::now();
            f.apply(&mut px);
            let dt = ms(t);
            let sum: u64 = px.iter().map(|&b| b as u64).sum();
            println!("pass {pass} {f:?}: {dt:.2} ms, checksum {sum}");
        }
        for (c, wk, data) in &repos {
            let t = Instant::now();
            let tl = timeline::build(*wk, *c, data).expect("packed length");
            tl.encode(&mut out);
            let dt = ms(t);
            let sum: f64 = out.iter().sum();
            println!("pass {pass} timeline {c} contributors x {wk} weeks: {dt:.3} ms, {} commits, checksum {sum:.1}", tl.weeks.last().map_or(0, |w| w.cumulative));
        }
        if pass + 1 < passes {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}
