//! The announcer: Kokoro's am_michael at 1.5×, excited (its exclamations doubled, the last stressed
//! vowel before each held), from text. (A broadcast chain, `broadcast`, is here too, unused: the
//! plain sound was the one liked.)

use crate::g2p;
use crate::kokoro::Kokoro;
use std::f32::consts::PI;

pub const SPEED: f32 = 1.5;
pub const RATE: u32 = crate::kokoro::SAMPLE_RATE;

/// An exclamation, said as a presenter does: "!" doubled, its last stressed vowel held.
pub fn excite(phonemes: &str) -> String {
    let chars: Vec<char> = phonemes.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len() + 8);
    let vowels = "ɑæʌəɔWIɛɜAɪiOYʊu";
    for (i, &c) in chars.iter().enumerate() {
        if c == '!' {
            // (the last stressed vowel since the phrase began, held)
            let start = out.iter().rposition(|&x| matches!(x, '.' | '!' | '?' | ',' | ';' | ':')).map_or(0, |p| p + 1);
            if let Some(m) = out[start..].iter().rposition(|&x| x == 'ˈ').map(|p| start + p) {
                if let Some(v) = (m + 1..out.len()).find(|&j| vowels.contains(out[j])) {
                    if out.get(v + 1) != Some(&'ː') {
                        out.insert(v + 1, 'ː');
                    }
                }
            }
            out.push('!');
            if chars.get(i + 1) != Some(&'!') {
                out.push('!');
            }
        } else {
            out.push(c);
        }
    }
    out.into_iter().collect()
}

struct Bq {
    b: [f32; 3],
    a: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
}

impl Bq {
    fn new(kind: &str, f: f32, q: f32, db: f32) -> Bq {
        let fs = RATE as f32;
        let w = 2.0 * PI * f / fs;
        let (sn, cs) = (w.sin(), w.cos());
        let al = sn / (2.0 * q);
        let a = 10f32.powf(db / 40.0);
        let (b0, b1, b2, a0, a1, a2) = match kind {
            "hp" => ((1.0 + cs) / 2.0, -(1.0 + cs), (1.0 + cs) / 2.0, 1.0 + al, -2.0 * cs, 1.0 - al),
            "lp" => ((1.0 - cs) / 2.0, 1.0 - cs, (1.0 - cs) / 2.0, 1.0 + al, -2.0 * cs, 1.0 - al),
            "peak" => (1.0 + al * a, -2.0 * cs, 1.0 - al * a, 1.0 + al / a, -2.0 * cs, 1.0 - al / a),
            _ => {
                let sa = 2.0 * a.sqrt() * al;
                (a * ((a + 1.0) - (a - 1.0) * cs + sa), 2.0 * a * ((a - 1.0) - (a + 1.0) * cs), a * ((a + 1.0) - (a - 1.0) * cs - sa), (a + 1.0) + (a - 1.0) * cs + sa, -2.0 * ((a - 1.0) + (a + 1.0) * cs), (a + 1.0) + (a - 1.0) * cs - sa)
            }
        };
        Bq { b: [b0 / a0, b1 / a0, b2 / a0], a: [a1 / a0, a2 / a0], x: [0.0; 2], y: [0.0; 2] }
    }
    fn run(&mut self, v: &mut [f32]) {
        for s in v.iter_mut() {
            let x = *s;
            let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1] - self.a[0] * self.y[0] - self.a[1] * self.y[1];
            self.x = [x, self.x[0]];
            self.y = [y, self.y[0]];
            *s = y;
        }
    }
}

/// The broadcast chain, in place.
#[allow(dead_code)]
pub fn broadcast(v: &mut [f32]) {
    if v.is_empty() {
        return;
    }
    for mut f in [Bq::new("hp", 90.0, 0.7, 0.0), Bq::new("shelf", 180.0, 0.7, 4.0), Bq::new("peak", 2900.0, 0.9, 5.0), Bq::new("peak", 6750.0, 4.0, -10.0), Bq::new("lp", 8500.0, 0.7, 0.0)] {
        f.run(v);
    }
    let peak = v.iter().fold(1e-6f32, |m, x| m.max(x.abs()));
    v.iter_mut().for_each(|s| *s /= peak);
    let fs = RATE as f32;
    let (att, rel) = ((-1.0 / (0.003 * fs)).exp(), (-1.0 / (0.12 * fs)).exp());
    let (thr, ratio) = (10f32.powf(-18.0 / 20.0), 4.0);
    let mut env = 0.0f32;
    for s in v.iter_mut() {
        let a = s.abs();
        env = if a > env { att * env + (1.0 - att) * a } else { rel * env + (1.0 - rel) * a };
        if env > thr {
            *s *= (thr * (env / thr).powf(1.0 / ratio)) / env;
        }
    }
    let peak = v.iter().fold(1e-6f32, |m, x| m.max(x.abs()));
    let k = 1.6f32;
    v.iter_mut().for_each(|s| *s = (*s / peak * k).tanh() / k.tanh() * 0.95);
}

/// What the model's given for `text` with this voice: its ids, and the voice's style for that many
/// phonemes.
pub fn prepare(text: &str, voice: &[f32]) -> (Vec<i64>, Vec<f32>) {
    let ph = excite(&g2p::phonemes(text));
    let ids = g2p::ids(&ph);
    let n = (ids.len() - 2).min(voice.len() / 256 - 1);
    (ids, voice[n * 256..(n + 1) * 256].to_vec())
}

/// The announcer saying `text` (on the CPU): 24 kHz samples.
pub fn say(k: &Kokoro, voice: &[f32], text: &str) -> Vec<f32> {
    let (ids, style) = prepare(text, voice);
    let mut a = k.speak(&ids, &style, SPEED);
    level(&mut a);
    a
}

/// The vocoder's ring taken out: narrow notches at its frame rate (24 kHz / hop 5 = 4.8 kHz) and
/// twice it (9.6 kHz, the loudest: 16 dB over its surroundings), the top above 9 kHz rolled off;
/// then its peak at 0.9.
fn level(a: &mut [f32]) {
    for mut f in [Bq::new("peak", 9600.0, 3.0, -30.0), Bq::new("peak", 4800.0, 6.0, -9.0), Bq::new("lp", 9000.0, 0.6, 0.0)] {
        f.run(a);
    }
    let peak = a.iter().fold(1e-6f32, |m, x| m.max(x.abs()));
    a.iter_mut().for_each(|v| *v *= 0.9 / peak);
}

/// The same with the generator on the GPU.
pub async fn say_gpu(k: &Kokoro, gpu: &crate::gpu::Gpu, gen: &crate::gpu::GpuGen, voice: &[f32], text: &str) -> Vec<f32> {
    let (ids, style) = prepare(text, voice);
    let mut a = k.speak_gpu(gpu, gen, &ids, &style, SPEED).await;
    level(&mut a);
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclamations_are_excited() {
        assert_eq!(excite("fˈɔɹs pˈʊʃ!"), "fˈɔɹs pˈʊːʃ!!");
        assert_eq!(excite("mˈɜɹʤd ˈɪntu mˈAn."), "mˈɜɹʤd ˈɪntu mˈAn.");
    }
}
