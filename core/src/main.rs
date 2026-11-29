//! A native harness for the processing: `relax run webapp-core` runs this under the JIT, so an edit
//! to lib.rs patches into the running loop. It filters a synthetic image over and over and prints
//! a checksum and the time per pass.

use std::time::{Duration, Instant};
use webapp_core::Filter;

fn main() {
    let (w, h) = (1920usize, 1080usize);
    let source: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [(x * 255 / w) as u8, (y * 255 / h) as u8, ((x ^ y) & 0xff) as u8, 255]
        })
        .collect();
    let filters = [Filter::Grayscale, Filter::Invert, Filter::Brightness(40)];
    let passes: usize = std::env::var("PASSES").ok().and_then(|v| v.parse().ok()).unwrap_or(5);

    for pass in 0..passes {
        for f in filters {
            let mut px = source.clone();
            let t = Instant::now();
            f.apply(&mut px);
            let dt = t.elapsed();
            let sum: u64 = px.iter().map(|&b| b as u64).sum();
            println!("pass {pass} {f:?}: {:.2} ms, checksum {sum}", dt.as_secs_f64() * 1e3);
        }
        if pass + 1 < passes {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}
