//! (needs KOKORO_DIR: model_quantized.onnx, vocab.txt, a voice's .bin; skipped without)

fn wav(path: &str, s: &[f32]) {
    let mut f = Vec::new();
    let n = s.len() as u32;
    f.extend(b"RIFF"); f.extend((36 + n * 2).to_le_bytes()); f.extend(b"WAVEfmt "); f.extend(16u32.to_le_bytes()); f.extend(1u16.to_le_bytes()); f.extend(1u16.to_le_bytes()); f.extend(24000u32.to_le_bytes()); f.extend(48000u32.to_le_bytes()); f.extend(2u16.to_le_bytes()); f.extend(16u16.to_le_bytes()); f.extend(b"data"); f.extend((n * 2).to_le_bytes());
    for v in s { f.extend(((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()); }
    std::fs::write(path, f).unwrap();
}

#[test]
fn speaks() {
    let Ok(dir) = std::env::var("KOKORO_DIR") else { return };
    let voice_name = std::env::var("VOICE").unwrap_or("am_michael".into());
    let text = std::env::var("PHONEMES").unwrap_or("mˈɜɹʤd ˈɪntu mˈAn! ˈIvən lˈuɡO wˈɪnz!".into());
    let speed: f32 = std::env::var("SPEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let t = std::time::Instant::now();
    let k = gitjourney_voice::kokoro::Kokoro::load(&std::fs::read(format!("{dir}/model_quantized.onnx")).unwrap()).unwrap();
    eprintln!("loaded in {:?}", t.elapsed());
    let vocab: std::collections::HashMap<char, i64> = std::fs::read_to_string(format!("{dir}/vocab.txt")).unwrap().lines().filter_map(|l| { let (a, b) = l.split_once('\t')?; Some((a.chars().next()?, b.parse().ok()?)) }).collect();
    let mut ids = vec![0i64];
    ids.extend(text.chars().filter_map(|c| vocab.get(&c).copied()));
    let n = ids.len() - 1;
    ids.push(0);
    let v: Vec<f32> = std::fs::read(format!("{dir}/{voice_name}.bin")).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let t = std::time::Instant::now();
    let audio = k.speak(&ids, &v[n * 256..(n + 1) * 256], speed);
    let secs = audio.len() as f32 / 24000.0;
    let peak = audio.iter().fold(0f32, |m, x| m.max(x.abs()));
    let bad = audio.iter().filter(|x| !x.is_finite()).count();
    eprintln!("spoke {} samples ({secs:.2} s) in {:?}; peak {peak:.3}, non-finite {bad}", audio.len(), t.elapsed());
    if let Ok(out) = std::env::var("OUT") { wav(&out, &audio); }
    assert!(bad == 0 && peak > 0.01);
}

#[test]
fn speaks_on_the_gpu() {
    let Ok(dir) = std::env::var("KOKORO_DIR") else { return };
    let text = std::env::var("PHONEMES").unwrap_or("mˈɜɹʤd ˈɪntu mˈAn! ˈIvən lˈuɡO wˈɪnz!".into());
    let k = gitjourney_voice::kokoro::Kokoro::load(&std::fs::read(format!("{dir}/model_quantized.onnx")).unwrap()).unwrap();
    let vocab: std::collections::HashMap<char, i64> = std::fs::read_to_string(format!("{dir}/vocab.txt")).unwrap().lines().filter_map(|l| { let (a, b) = l.split_once('\t')?; Some((a.chars().next()?, b.parse().ok()?)) }).collect();
    let mut ids = vec![0i64];
    ids.extend(text.chars().filter_map(|c| vocab.get(&c).copied()));
    let n = ids.len() - 1;
    ids.push(0);
    let v: Vec<f32> = std::fs::read(format!("{dir}/am_michael.bin")).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let style = &v[n * 256..(n + 1) * 256];
    let gpu = pollster::block_on(gitjourney_voice::gpu::Gpu::new()).unwrap();
    let t = std::time::Instant::now();
    let gen = gitjourney_voice::gpu::GpuGen::new(&gpu, &k);
    eprintln!("weights up in {:?}", t.elapsed());
    let (x, s, f0) = k.front(&ids, style, 1.0);
    for round in 0..2 {
        let t = std::time::Instant::now();
        let g = pollster::block_on(gen.generate(&gpu, &k, &x, &s, &f0));
        eprintln!("gpu generator (run {round}): {:?}, {} samples", t.elapsed(), g.len());
        if round == 1 {
            let t = std::time::Instant::now();
            let c = k.generate(&x, &s, &f0);
            eprintln!("cpu generator: {:?}", t.elapsed());
            let (mut err, mut mag) = (0f32, 0f32);
            for (a, b) in g.iter().zip(&c) { err = err.max((a - b).abs()); mag = mag.max(b.abs()); }
            eprintln!("max difference {err:.2e} against a peak of {mag:.3}");
            if let Ok(out) = std::env::var("OUT") { wav(&out, &g); }
            assert_eq!(g.len(), c.len());
            assert!(err < 1e-2 * mag.max(1e-3), "gpu and cpu differ: {err}");
        }
    }
}

#[test]
fn announces() {
    let Ok(dir) = std::env::var("KOKORO_DIR") else { return };
    let Ok(out) = std::env::var("ANNOUNCE_OUT") else { return };
    let k = gitjourney_voice::kokoro::Kokoro::load(&std::fs::read(format!("{dir}/model_quantized.onnx")).unwrap()).unwrap();
    let v: Vec<f32> = std::fs::read(format!("{dir}/am_fenrir.bin")).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let gpu = pollster::block_on(gitjourney_voice::gpu::Gpu::new()).unwrap();
    let gen = gitjourney_voice::gpu::GpuGen::new(&gpu, &k);
    let custom = std::env::var("ANNOUNCE_LINES").ok();
    let lines: Vec<String> = custom.map(|c| c.split('|').map(String::from).collect()).unwrap_or_default();
    for (i, t) in lines.iter().map(|s| s.as_str()).chain(if !lines.is_empty() { vec![] } else { vec!["Round 2. New branch.", "Merge conflict!", "Merged into main. moorbrook wins!", "Force push!", "17 in a row!", "Welcome to gitFighter! Admin against moorbrook, 44 exchanges over run and native! Round one!", "Look at that! Admin throws moorbrook into the camera! moorbrook is down to 38 health."] }).enumerate() {
        let t0 = std::time::Instant::now();
        let a = pollster::block_on(gitjourney_voice::announcer::say_gpu(&k, &gpu, &gen, &v, t));
        eprintln!("{t:?}: {:.2} s of audio in {:?}  [{}]", a.len() as f32 / 24000.0, t0.elapsed(), gitjourney_voice::g2p::phonemes(t));
        wav(&format!("{out}/announcer-{i}.wav"), &a);
    }
}

/// (where the high ringing sits: narrow peaks in the averaged spectrum above 3 kHz)
#[test]
fn ringing() {
    let Ok(dir) = std::env::var("KOKORO_DIR") else { return };
    let Ok(_) = std::env::var("RINGING") else { return };
    let k = gitjourney_voice::kokoro::Kokoro::load(&std::fs::read(format!("{dir}/model_quantized.onnx")).unwrap()).unwrap();
    let v: Vec<f32> = std::fs::read(format!("{dir}/am_michael.bin")).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let gpu = pollster::block_on(gitjourney_voice::gpu::Gpu::new()).unwrap();
    let gen = gitjourney_voice::gpu::GpuGen::new(&gpu, &k);
    let mut a = vec![];
    for t in ["Merged into main. moorbrook wins!", "Round 2. New branch.", "Force push!"] {
        a.extend(pollster::block_on(gitjourney_voice::announcer::say_gpu(&k, &gpu, &gen, &v, t)));
    }
    const N: usize = 2048;
    let mut spec = vec![0f64; N / 2];
    let mut frames = 0;
    let mut i = 0;
    while i + N <= a.len() {
        for (b, s) in spec.iter_mut().enumerate() {
            let (mut re, mut im) = (0f64, 0f64);
            if b * 24000 / N < 2500 { continue; }
            for n in 0..N {
                let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * n as f64 / N as f64).cos();
                let ang = -2.0 * std::f64::consts::PI * (b * n) as f64 / N as f64;
                let x = a[i + n] as f64 * w;
                re += x * ang.cos();
                im += x * ang.sin();
            }
            *s += re * re + im * im;
        }
        frames += 1;
        i += N;
    }
    let hz = |b: usize| b as f64 * 24000.0 / N as f64;
    let mut peaks = vec![];
    for b in 260..N / 2 - 30 {
        let mut nb: Vec<f64> = (b - 25..b + 25).filter(|&j| (j as i64 - b as i64).abs() > 3).map(|j| spec[j]).collect();
        nb.sort_by(|x, y| x.partial_cmp(y).unwrap());
        let med = nb[nb.len() / 2];
        if spec[b] > 4.0 * med && spec[b] >= spec[b - 1] && spec[b] >= spec[b + 1] {
            peaks.push((10.0 * (spec[b] / med).log10(), hz(b)));
        }
    }
    peaks.sort_by(|x, y| y.partial_cmp(x).unwrap());
    eprintln!("{frames} frames; narrow peaks (dB over their surroundings, Hz): {:?}", peaks.iter().take(12).map(|(d, f)| (format!("{d:.1}"), f.round())).collect::<Vec<_>>());
}

/// (whether a line's end is cut off: its level in the last 40 ms against its loudest)
#[test]
fn endings() {
    let Ok(dir) = std::env::var("KOKORO_DIR") else { return };
    let Ok(_) = std::env::var("ENDINGS") else { return };
    let k = gitjourney_voice::kokoro::Kokoro::load(&std::fs::read(format!("{dir}/model_quantized.onnx")).unwrap()).unwrap();
    let v: Vec<f32> = std::fs::read(format!("{dir}/am_fenrir.bin")).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let gpu = pollster::block_on(gitjourney_voice::gpu::Gpu::new()).unwrap();
    let gen = gitjourney_voice::gpu::GpuGen::new(&gpu, &k);
    for t in ["Force push!", "Merged into main. moorbrook wins!", "That leaves moorbrook on 38.", "Nothing gets through!", "Admin holds nine files now.", "Round two!"] {
        let a = pollster::block_on(gitjourney_voice::announcer::say_gpu(&k, &gpu, &gen, &v, t));
        let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt();
        let win = 24000 / 25;
        let peak = a.chunks(win).map(rms).fold(0f32, f32::max);
        let tail = rms(&a[a.len() - win..]);
        eprintln!("{t:?}: tail at {:.0} dB of its loudest", 20.0 * (tail / peak).log10());
    }
}
