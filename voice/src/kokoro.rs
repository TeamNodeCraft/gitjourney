//! Kokoro-82M's forward pass (hexgrad/kokoro: model.py, modules.py, istftnet.py), batch of one:
//! phoneme ids and a voice's style vector in, 24 kHz samples out.

use crate::nn::{gelu, instance_norm, layer_norm, leaky, Conv, ConvT, Linear, Lstm, M};
use crate::weights::W;
use std::f32::consts::PI;

type R<T> = Result<T, String>;

/// (stage timings, natively, when KOKORO_PROFILE is set)
#[cfg(not(target_arch = "wasm32"))]
fn lap(what: &str, t: &mut std::time::Instant) {
    if std::env::var("KOKORO_PROFILE").is_ok() {
        eprintln!("  {what}: {:?}", t.elapsed());
    }
    *t = std::time::Instant::now();
}
#[cfg(target_arch = "wasm32")]
fn lap(_: &str, _: &mut ()) {}
#[cfg(target_arch = "wasm32")]
fn clock() {}
#[cfg(not(target_arch = "wasm32"))]
fn clock() -> std::time::Instant {
    std::time::Instant::now()
}

pub const SAMPLE_RATE: u32 = 24000;

/// ALBERT's layer (the same weights for all twelve).
struct Albert {
    word: M,
    pos: M,
    tok: M,
    emb_ln: (Vec<f32>, Vec<f32>),
    map_in: Linear,
    q: Linear,
    k: Linear,
    v: Linear,
    dense: Linear,
    attn_ln: (Vec<f32>, Vec<f32>),
    ffn: Linear,
    ffn_out: Linear,
    full_ln: (Vec<f32>, Vec<f32>),
}

/// AdaIN: instance norm, then a scale and shift from the style.
pub(crate) struct AdaIn {
    fc: Linear,
}

impl AdaIn {
    /// The style's 1 + gamma for each channel, then beta.
    pub(crate) fn params(&self, s: &[f32]) -> Vec<f32> {
        let mut h = self.fc.vec(s);
        let c = h.len() / 2;
        h[..c].iter_mut().for_each(|v| *v += 1.0);
        h
    }
    fn run(&self, x: &M, s: &[f32]) -> M {
        let h = self.fc.vec(s);
        let c = x.rows;
        let mut y = x.clone();
        instance_norm(&mut y, &[], &[], 1e-5);
        for r in 0..c {
            let (g, b) = (1.0 + h[r], h[c + r]);
            y.row_mut(r).iter_mut().for_each(|v| *v = *v * g + b);
        }
        y
    }
}

/// StyleTTS 2's AdainResBlk1d: norm, LeakyReLU(0.2), (upsample: a depthwise transposed conv),
/// conv, norm, LeakyReLU, conv; plus the shortcut (upsampled, 1x1-convolved if the width changes);
/// over √2.
pub(crate) struct AdainRes {
    pub(crate) norm1: AdaIn,
    pub(crate) norm2: AdaIn,
    pub(crate) conv1: Conv,
    pub(crate) conv2: Conv,
    pub(crate) sc: Option<Conv>,
    pub(crate) pool: Option<ConvT>,
}

impl AdainRes {
    fn load(w: &W, scope: &str) -> R<AdainRes> {
        Ok(AdainRes {
            norm1: AdaIn { fc: w.linear(&format!("{scope}norm1/fc/"))? },
            norm2: AdaIn { fc: w.linear(&format!("{scope}norm2/fc/"))? },
            conv1: w.conv(&format!("{scope}conv1/"))?,
            conv2: w.conv(&format!("{scope}conv2/"))?,
            sc: w.conv(&format!("{scope}conv1x1/")).ok(),
            pool: w.conv_t(&format!("{scope}pool/")).ok(),
        })
    }
    fn run(&self, x: &M, s: &[f32]) -> M {
        let mut h = leaky(self.norm1.run(x, s), 0.2);
        if let Some(p) = &self.pool {
            h = p.run(&h);
        }
        let h = self.conv1.run(&h);
        let h = leaky(self.norm2.run(&h, s), 0.2);
        let h = self.conv2.run(&h);
        let mut sc = if self.pool.is_some() { upsample_nearest(x, 2) } else { x.clone() };
        if let Some(c) = &self.sc {
            sc = c.run(&sc);
        }
        h.add(&sc).scale(std::f32::consts::FRAC_1_SQRT_2)
    }
}

fn upsample_nearest(x: &M, f: usize) -> M {
    let mut o = M::zeros(x.rows, x.cols * f);
    for r in 0..x.rows {
        let src = x.row(r).to_vec();
        for (i, v) in o.row_mut(r).iter_mut().enumerate() {
            *v = src[i / f];
        }
    }
    o
}

/// HiFi-GAN's resblock with AdaIN and Snake: three times, x += conv2(snake(adain2(conv1(snake(adain1(x)))))).
pub(crate) struct AdaInRes1 {
    pub(crate) c1: Vec<Conv>,
    pub(crate) c2: Vec<Conv>,
    pub(crate) n1: Vec<AdaIn>,
    pub(crate) n2: Vec<AdaIn>,
    /// (alpha1[j], alpha2[j]) for each j
    pub(crate) alphas: Vec<(Vec<f32>, Vec<f32>)>,
}

fn snake(mut x: M, a: &[f32]) -> M {
    let t = x.cols;
    for r in 0..x.rows {
        let al = a[r];
        let inv = 1.0 / al;
        for v in x.d[r * t..(r + 1) * t].iter_mut() {
            let s = (al * *v).sin();
            *v += inv * s * s;
        }
    }
    x
}

impl AdaInRes1 {
    fn load(w: &W, scope: &str) -> R<AdaInRes1> {
        let al = w.snake_alphas(scope)?;
        let mut r = AdaInRes1 { c1: vec![], c2: vec![], n1: vec![], n2: vec![], alphas: vec![] };
        for j in 0..3 {
            r.c1.push(w.conv(&format!("{scope}convs1.{j}/"))?);
            r.c2.push(w.conv(&format!("{scope}convs2.{j}/"))?);
            r.n1.push(AdaIn { fc: w.linear(&format!("{scope}adain1.{j}/fc/"))? });
            r.n2.push(AdaIn { fc: w.linear(&format!("{scope}adain2.{j}/fc/"))? });
            r.alphas.push((al[2 * j].clone(), al[2 * j + 1].clone()));
        }
        Ok(r)
    }
    fn run(&self, x: &M, s: &[f32]) -> M {
        let mut x = x.clone();
        for j in 0..3 {
            let xt = snake(self.n1[j].run(&x, s), &self.alphas[j].0);
            let xt = self.c1[j].run(&xt);
            let xt = snake(self.n2[j].run(&xt, s), &self.alphas[j].1);
            let xt = self.c2[j].run(&xt);
            x = xt.add(&x);
        }
        x
    }
}

pub struct Kokoro {
    bert: Albert,
    bert_enc: Linear,
    // the prosody predictor
    dur_lstms: Vec<Lstm>,
    dur_norms: Vec<Linear>,
    lstm: Lstm,
    dur_proj: Linear,
    shared: Lstm,
    pub(crate) f0: Vec<AdainRes>,
    pub(crate) n: Vec<AdainRes>,
    pub(crate) f0_proj: Conv,
    pub(crate) n_proj: Conv,
    // the text encoder
    emb: M,
    cnn: Vec<(Conv, Vec<f32>, Vec<f32>)>,
    t_lstm: Lstm,
    // the decoder
    pub(crate) f0_conv: Conv,
    pub(crate) n_conv: Conv,
    pub(crate) encode: AdainRes,
    pub(crate) asr_res: Conv,
    pub(crate) decode: Vec<AdainRes>,
    // the generator
    l_linear: Linear,
    pub(crate) ups: Vec<ConvT>,
    pub(crate) noise_convs: Vec<Conv>,
    pub(crate) noise_res: Vec<AdaInRes1>,
    pub(crate) resblocks: Vec<AdaInRes1>,
    pub(crate) conv_post: Conv,
}

fn ln_params(w: &W, p: &str) -> R<(Vec<f32>, Vec<f32>)> {
    Ok((w.values(&format!("{p}.weight")).or_else(|_| w.values(&format!("{p}.gamma")))?, w.values(&format!("{p}.bias")).or_else(|_| w.values(&format!("{p}.beta")))?))
}

impl Kokoro {
    /// From the model's ONNX file's bytes.
    pub fn load(onnx: &[u8]) -> R<Kokoro> {
        let w = W::new(onnx)?;
        let l = "/encoder/bert/encoder/albert_layer_groups.0/albert_layers.0/";
        let lp = "encoder.bert.encoder.albert_layer_groups.0.albert_layers.0";
        let bert = Albert {
            word: w.embedding("/encoder/bert/embeddings/word_embeddings/")?,
            pos: w.embedding("/encoder/bert/embeddings/position_embeddings/")?,
            tok: w.embedding("/encoder/bert/embeddings/token_type_embeddings/")?,
            emb_ln: ln_params(&w, "encoder.bert.embeddings.LayerNorm")?,
            map_in: w.linear("/encoder/bert/encoder/embedding_hidden_mapping_in/")?,
            q: w.linear(&format!("{l}attention/query/"))?,
            k: w.linear(&format!("{l}attention/key/"))?,
            v: w.linear(&format!("{l}attention/value/"))?,
            dense: w.linear(&format!("{l}attention/dense/"))?,
            attn_ln: ln_params(&w, &format!("{lp}.attention.LayerNorm"))?,
            ffn: {
                let mut f = w.linear(&format!("{l}ffn/"))?;
                if f.b.is_empty() {
                    f.b = w.values(&format!("{lp}.ffn.bias"))?;
                }
                f
            },
            ffn_out: w.linear(&format!("{l}ffn_output/"))?,
            full_ln: ln_params(&w, &format!("{lp}.full_layer_layer_norm"))?,
        };
        let pt = "/encoder/predictor/text_encoder/";
        let mut dur_lstms = vec![];
        let mut dur_norms = vec![];
        for i in 0..3 {
            dur_lstms.push(w.lstm(&format!("{pt}lstms.{}/", 2 * i))?);
            dur_norms.push(w.linear(&format!("{pt}lstms.{}/fc/", 2 * i + 1))?);
        }
        let mut cnn = vec![];
        for i in 0..3 {
            let (g, b) = ln_params(&w, &format!("encoder.text_encoder.cnn.{i}.1"))?;
            cnn.push((w.conv(&format!("/encoder/text_encoder/cnn.{i}/cnn.{i}.0/"))?, g, b));
        }
        let g = "/decoder/decoder/generator/";
        let dils = |_: usize| ();
        let _ = dils;
        Ok(Kokoro {
            bert,
            bert_enc: w.linear("/encoder/bert_encoder/")?,
            dur_lstms,
            dur_norms,
            lstm: w.lstm("/encoder/predictor/lstm/")?,
            dur_proj: w.linear("/encoder/predictor/duration_proj/")?,
            shared: w.lstm("/encoder/shared/")?,
            f0: (0..3).map(|i| AdainRes::load(&w, &format!("/encoder/F0.{i}/"))).collect::<R<_>>()?,
            n: (0..3).map(|i| AdainRes::load(&w, &format!("/encoder/N.{i}/"))).collect::<R<_>>()?,
            f0_proj: w.conv("/encoder/F0_proj/")?,
            n_proj: w.conv("/encoder/N_proj/")?,
            emb: w.embedding("/encoder/text_encoder/embedding/")?,
            cnn,
            t_lstm: w.lstm("/encoder/text_encoder/lstm/")?,
            f0_conv: w.conv("/decoder/decoder/F0_conv/")?,
            n_conv: w.conv("/decoder/decoder/N_conv/")?,
            encode: AdainRes::load(&w, "/decoder/decoder/encode/")?,
            asr_res: w.conv("/decoder/decoder/asr_res/")?,
            decode: (0..4).map(|i| AdainRes::load(&w, &format!("/decoder/decoder/decode.{i}/"))).collect::<R<_>>()?,
            l_linear: w.linear(&format!("{g}m_source/l_linear/"))?,
            ups: (0..2).map(|i| w.conv_t(&format!("{g}ups.{i}/"))).collect::<R<_>>()?,
            noise_convs: (0..2).map(|i| w.conv(&format!("{g}noise_convs.{i}/"))).collect::<R<_>>()?,
            noise_res: (0..2).map(|i| AdaInRes1::load(&w, &format!("{g}noise_res.{i}/"))).collect::<R<_>>()?,
            resblocks: (0..6).map(|i| AdaInRes1::load(&w, &format!("{g}resblocks.{i}/"))).collect::<R<_>>()?,
            conv_post: w.conv(&format!("{g}conv_post/"))?,
        })
    }

    /// ALBERT over the ids: `[n][768]`.
    fn bert(&self, ids: &[i64]) -> M {
        let b = &self.bert;
        let n = ids.len();
        let mut x = M::zeros(n, b.word.cols);
        for (t, &id) in ids.iter().enumerate() {
            let row = x.row_mut(t);
            for (j, v) in row.iter_mut().enumerate() {
                *v = b.word.d[id as usize * b.word.cols + j] + b.pos.d[t * b.pos.cols + j] + b.tok.d[j];
            }
        }
        layer_norm(&mut x, Some(&b.emb_ln.0), Some(&b.emb_ln.1), 1e-12);
        let mut h = b.map_in.rows(&x);
        let (heads, hd) = (12, h.cols / 12);
        let scale = 1.0 / (hd as f32).sqrt();
        for _ in 0..12 {
            let (q, k, v) = (b.q.rows(&h), b.k.rows(&h), b.v.rows(&h));
            let mut ctx = M::zeros(n, h.cols);
            let mut sc = vec![0.0f32; n];
            for hh in 0..heads {
                let o = hh * hd;
                for i in 0..n {
                    let qi = &q.row(i)[o..o + hd];
                    let mut mx = f32::MIN;
                    for (j, s) in sc.iter_mut().enumerate() {
                        *s = crate::nn::dot(qi, &k.row(j)[o..o + hd]) * scale;
                        mx = mx.max(*s);
                    }
                    let mut sum = 0.0;
                    for s in sc.iter_mut() {
                        *s = (*s - mx).exp();
                        sum += *s;
                    }
                    let out = &mut ctx.row_mut(i)[o..o + hd];
                    for (j, s) in sc.iter().enumerate() {
                        crate::nn::axpy(out, s / sum, &v.row(j)[o..o + hd]);
                    }
                }
            }
            let mut a = b.dense.rows(&ctx).add(&h);
            layer_norm(&mut a, Some(&b.attn_ln.0), Some(&b.attn_ln.1), 1e-12);
            let f = b.ffn_out.rows(&gelu(b.ffn.rows(&a)));
            let mut o = f.add(&a);
            layer_norm(&mut o, Some(&b.full_ln.0), Some(&b.full_ln.1), 1e-12);
            h = o;
        }
        h
    }

    /// Speaks phoneme `ids` (with the 0s at each end) in `voice` (its style for this many phonemes,
    /// 256), `speed` times as fast: 24 kHz samples.
    pub fn speak(&self, ids: &[i64], voice: &[f32], speed: f32) -> Vec<f32> {
        let (x, s, f0) = self.front(ids, voice, speed);
        self.generate(&x, &s, &f0)
    }

    /// The same, on the GPU from the pitch and energy on: the predictor's and the text encoder's
    /// recurrent parts here, the convolutions there.
    pub async fn speak_gpu(&self, gpu: &crate::gpu::Gpu, gen: &crate::gpu::GpuGen, ids: &[i64], voice: &[f32], speed: f32) -> Vec<f32> {
        let (sh, asr) = self.front_rec(ids, voice, speed);
        gen.speak(gpu, self, &sh, &asr, &voice[128..256], &voice[..128]).await
    }

    /// Everything before the generator: its input `[512][frames]`, the decoder's style, F0.
    pub fn front(&self, ids: &[i64], voice: &[f32], speed: f32) -> (M, Vec<f32>, Vec<f32>) {
        let (s_dec, s_pred) = (&voice[..128], &voice[128..256]);
        let (sh, asr) = self.front_rec(ids, voice, speed);
        #[allow(clippy::let_unit_value)]
        let mut t = clock();
        // pitch and energy
        let mut f0 = sh.clone();
        for b in &self.f0 {
            f0 = b.run(&f0, s_pred);
        }
        let f0 = self.f0_proj.run(&f0); // [1][2 frames]
        let mut nn_ = sh;
        for b in &self.n {
            nn_ = b.run(&nn_, s_pred);
        }
        let nrg = self.n_proj.run(&nn_);
        lap("pitch and energy", &mut t);
        (self.decode(&asr, &f0, &nrg, s_dec), s_dec.to_vec(), f0.row(0).to_vec())
    }

    /// The recurrent parts before the generator (ALBERT, the durations, the LSTMs): the shared
    /// LSTM's out `[512][frames]`, for the pitch and energy, and the aligned text `[512][frames]`.
    pub fn front_rec(&self, ids: &[i64], voice: &[f32], speed: f32) -> (M, M) {
        let n = ids.len();
        let s_pred = &voice[128..256];
        #[allow(clippy::let_unit_value)]
        let mut t = clock();
        // durations
        let bert = self.bert(ids);
        lap("bert", &mut t);
        let d_en = self.bert_enc.rows(&bert); // [n][512]
        let sty = M::from(n, 128, (0..n).flat_map(|_| s_pred.iter().copied()).collect());
        let mut x = d_en.hcat(&sty); // [n][640]
        for (lstm, norm) in self.dur_lstms.iter().zip(&self.dur_norms) {
            let mut y = lstm.run(&x); // [n][512]
            let h = norm.vec(s_pred);
            let c = y.cols;
            layer_norm(&mut y, None, None, 1e-5);
            for r in 0..n {
                for (j, v) in y.row_mut(r).iter_mut().enumerate() {
                    *v = *v * (1.0 + h[j]) + h[c + j];
                }
            }
            x = y.hcat(&sty);
        }
        let d = x; // [n][640]
        let xl = self.lstm.run(&d);
        let proj = self.dur_proj.rows(&xl); // [n][50]
        let dur: Vec<usize> = (0..n)
            .map(|r| {
                let s: f32 = proj.row(r).iter().map(|v| 1.0 / (1.0 + (-v).exp())).sum::<f32>() / speed;
                (s.round() as i64).max(1) as usize
            })
            .collect();
        let frames: usize = dur.iter().sum();
        lap("durations", &mut t);
        // (each phoneme's columns repeated for its frames)
        let align = |m: &M| -> M {
            // m: [n][c] -> [c][frames]
            let mut o = M::zeros(m.cols, frames);
            let mut f = 0;
            for (r, &k) in dur.iter().enumerate() {
                for c in 0..m.cols {
                    let v = m.d[r * m.cols + c];
                    o.d[c * frames + f..c * frames + f + k].iter_mut().for_each(|x| *x = v);
                }
                f += k;
            }
            o
        };
        let en = align(&d); // [640][frames]
        let sh = self.shared.run(&en.t()).t(); // [512][frames]
        // the text encoder
        let mut te = M::zeros(n, self.emb.cols);
        for (t, &id) in ids.iter().enumerate() {
            te.row_mut(t).copy_from_slice(self.emb.row(id as usize));
        }
        let mut te = te.t(); // [512][n]
        for (conv, g, b) in &self.cnn {
            let mut y = conv.run(&te).t();
            layer_norm(&mut y, Some(g), Some(b), 1e-5);
            te = leaky(y.t(), 0.2);
        }
        let t_en = self.t_lstm.run(&te.t()); // [n][512]
        let asr = align(&t_en); // [512][frames]
        lap("shared lstm, text encoder", &mut t);
        (sh, asr)
    }

    fn decode(&self, asr: &M, f0_curve: &M, n_curve: &M, s: &[f32]) -> M {
        #[allow(clippy::let_unit_value)]
        let mut t0 = clock();
        let f0 = self.f0_conv.run(f0_curve);
        let nn_ = self.n_conv.run(n_curve);
        let x = asr.vcat(&f0).vcat(&nn_);
        let mut x = self.encode.run(&x, s);
        let asr_res = self.asr_res.run(asr);
        let mut res = true;
        for b in &self.decode {
            if res {
                x = x.vcat(&asr_res).vcat(&f0).vcat(&nn_);
            }
            x = b.run(&x, s);
            if b.pool.is_some() {
                res = false;
            }
        }
        lap("decoder blocks", &mut t0);
        x
    }

    /// The harmonic source's spectrum for the generator: magnitude then phase, `[22][frames]`.
    pub(crate) fn harmonics(&self, f0: &[f32]) -> M {
        let (mag, ph) = stft(&self.source(f0), 20, 5);
        mag.vcat(&ph)
    }
    pub(crate) fn istft_of(&self, x: &M) -> Vec<f32> {
        istft(x, 20, 5)
    }

    /// The harmonic source: nine harmonics of F0 as sines (phase summed frame by frame, then
    /// interpolated to the sample rate), silent where unvoiced, merged by a linear layer, tanh.
    fn source(&self, f0: &[f32]) -> Vec<f32> {
        const UP: usize = 300;
        let frames = f0.len();
        let total = frames * UP;
        let mut out = vec![0.0f32; total];
        let mut sines = vec![[0.0f32; 9]; total];
        for (h, hs) in (0..9).map(|h| (h, h as f32 + 1.0)) {
            // (per frame: the phase step, as a fraction of a turn; summed)
            let mut phase = Vec::with_capacity(frames);
            let mut acc = 0.0f64;
            for &f in f0 {
                let r = f * hs / SAMPLE_RATE as f32;
                acc += (r - r.floor()) as f64;
                phase.push((acc * 2.0 * std::f64::consts::PI * UP as f64) as f32);
            }
            // (to the sample rate, linearly, half-pixel)
            for (i, s) in sines.iter_mut().enumerate() {
                let xpos = (i as f32 + 0.5) / UP as f32 - 0.5;
                let i0 = xpos.floor();
                let fr = xpos - i0;
                let a = phase[(i0.max(0.0) as usize).min(frames - 1)];
                let b = phase[((i0 + 1.0).max(0.0) as usize).min(frames - 1)];
                s[h] = (a + (b - a) * fr).sin() * 0.1;
            }
        }
        for (i, o) in out.iter_mut().enumerate() {
            let voiced = f0[i / UP] > 10.0;
            let v: Vec<f32> = sines[i].iter().map(|x| if voiced { *x } else { 0.0 }).collect();
            *o = self.l_linear.vec(&v)[0].tanh();
        }
        out
    }

    pub fn generate(&self, x: &M, s: &[f32], f0: &[f32]) -> Vec<f32> {
        const NFFT: usize = 20;
        const HOP: usize = 5;
        #[allow(clippy::let_unit_value)]
        let mut t = clock();
        let har_source = self.source(f0);
        lap("  source", &mut t);
        let (mag, ph) = stft(&har_source, NFFT, HOP);
        lap("  stft", &mut t);
        let har = mag.vcat(&ph); // [22][frames]
        let mut x = x.clone();
        for i in 0..2 {
            x = leaky(x, 0.1);
            let xs = self.noise_res[i].run(&self.noise_convs[i].run(&har), s);
            x = self.ups[i].run(&x);
            if i == 1 {
                // (reflection pad: one on the left)
                let mut p = M::zeros(x.rows, x.cols + 1);
                for r in 0..x.rows {
                    let src = x.row(r).to_vec();
                    let row = p.row_mut(r);
                    row[0] = src[1];
                    row[1..].copy_from_slice(&src);
                }
                x = p;
            }
            x = x.add(&xs);
            let mut acc: Option<M> = None;
            for j in 0..3 {
                let y = self.resblocks[i * 3 + j].run(&x, s);
                acc = Some(match acc {
                    None => y,
                    Some(a) => a.add(&y),
                });
            }
            x = acc.unwrap().scale(1.0 / 3.0);
            lap(&format!("  stage {i} ({} x {})", x.rows, x.cols), &mut t);
        }
        let x = self.conv_post.run(&leaky(x, 0.01));
        let y = istft(&x, NFFT, HOP);
        lap("  post + istft", &mut t);
        y
    }
}

fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos()).collect()
}

/// torch.stft (centred, reflect-padded, Hann): magnitude and phase, `[nfft/2 + 1][frames]` each.
fn stft(x: &[f32], nfft: usize, hop: usize) -> (M, M) {
    let pad = nfft / 2;
    let n = x.len();
    let at = |i: isize| -> f32 {
        let j = if i < 0 { -i } else if i as usize >= n { 2 * (n as isize - 1) - i } else { i };
        x[j as usize]
    };
    let frames = n / hop + 1;
    let bins = nfft / 2 + 1;
    let w = hann(nfft);
    let (mut mag, mut ph) = (M::zeros(bins, frames), M::zeros(bins, frames));
    let tw: Vec<(f32, f32)> = (0..nfft * nfft).map(|i| { let a = -2.0 * PI * (i % nfft) as f32 / nfft as f32; (a.cos(), a.sin()) }).collect();
    for f in 0..frames {
        let start = (f * hop) as isize - pad as isize;
        let frame: Vec<f32> = (0..nfft).map(|i| at(start + i as isize) * w[i]).collect();
        for k in 0..bins {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, v) in frame.iter().enumerate() {
                let (c, s) = tw[(k * i) % nfft];
                re += v * c;
                im += v * s;
            }
            mag.d[k * frames + f] = (re * re + im * im).sqrt();
            ph.d[k * frames + f] = im.atan2(re);
        }
    }
    (mag, ph)
}

/// torch.istft of exp(x[..bins]) · e^{i·sin(x[bins..])}: centred, Hann, normalised by the
/// windows' overlap.
fn istft(x: &M, nfft: usize, hop: usize) -> Vec<f32> {
    let bins = nfft / 2 + 1;
    let frames = x.cols;
    let w = hann(nfft);
    let len = nfft + hop * (frames - 1);
    let (mut y, mut wsum) = (vec![0.0f32; len], vec![0.0f32; len]);
    for f in 0..frames {
        let spec: Vec<(f32, f32)> = (0..bins)
            .map(|k| {
                let m = x.d[k * frames + f].exp();
                let p = x.d[(bins + k) * frames + f].sin();
                (m * p.cos(), m * p.sin())
            })
            .collect();
        for i in 0..nfft {
            // (the inverse real DFT; the DC's and Nyquist's imaginary parts ignored)
            let mut v = spec[0].0 + spec[bins - 1].0 * if i % 2 == 0 { 1.0 } else { -1.0 };
            for (k, &(re, im)) in spec.iter().enumerate().take(bins - 1).skip(1) {
                let a = 2.0 * PI * (k * i) as f32 / nfft as f32;
                v += 2.0 * (re * a.cos() - im * a.sin());
            }
            v /= nfft as f32;
            y[f * hop + i] += v * w[i];
            wsum[f * hop + i] += w[i] * w[i];
        }
    }
    let pad = nfft / 2;
    let out_len = hop * (frames - 1);
    (0..out_len).map(|i| { let j = i + pad; if wsum[j] > 1e-11 { y[j] / wsum[j] } else { y[j] } }).collect()
}
