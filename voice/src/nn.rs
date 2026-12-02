//! The network's pieces as plain loops over `[channels][time]` (or `[time][features]`) arrays of
//! f32, batch of one: convolutions (dilated, strided, grouped, transposed), linear layers, LSTMs,
//! the norms, the activations.

/// A 2-D array, row-major: `rows` rows of `cols`.
#[derive(Clone, Debug, Default)]
pub struct M {
    pub rows: usize,
    pub cols: usize,
    pub d: Vec<f32>,
}

impl M {
    pub fn zeros(rows: usize, cols: usize) -> M {
        M { rows, cols, d: vec![0.0; rows * cols] }
    }
    pub fn from(rows: usize, cols: usize, d: Vec<f32>) -> M {
        debug_assert_eq!(d.len(), rows * cols);
        M { rows, cols, d }
    }
    pub fn row(&self, r: usize) -> &[f32] {
        &self.d[r * self.cols..(r + 1) * self.cols]
    }
    pub fn row_mut(&mut self, r: usize) -> &mut [f32] {
        &mut self.d[r * self.cols..(r + 1) * self.cols]
    }
    pub fn t(&self) -> M {
        let mut o = M::zeros(self.cols, self.rows);
        for r in 0..self.rows {
            for c in 0..self.cols {
                o.d[c * self.rows + r] = self.d[r * self.cols + c];
            }
        }
        o
    }
    /// Rows stacked: `self` then `other` (same columns).
    pub fn vcat(&self, other: &M) -> M {
        assert_eq!(self.cols, other.cols, "vcat");
        let mut d = self.d.clone();
        d.extend_from_slice(&other.d);
        M::from(self.rows + other.rows, self.cols, d)
    }
    /// Columns side by side: `self` then `other` (same rows).
    pub fn hcat(&self, other: &M) -> M {
        assert_eq!(self.rows, other.rows, "hcat");
        let mut o = M::zeros(self.rows, self.cols + other.cols);
        for r in 0..self.rows {
            o.row_mut(r)[..self.cols].copy_from_slice(self.row(r));
            o.row_mut(r)[self.cols..].copy_from_slice(other.row(r));
        }
        o
    }
    pub fn map(mut self, f: impl Fn(f32) -> f32) -> M {
        for v in self.d.iter_mut() {
            *v = f(*v);
        }
        self
    }
    pub fn add(mut self, o: &M) -> M {
        assert_eq!(self.d.len(), o.d.len(), "add {}x{} + {}x{}", self.rows, self.cols, o.rows, o.cols);
        for (a, b) in self.d.iter_mut().zip(&o.d) {
            *a += b;
        }
        self
    }
    pub fn scale(self, k: f32) -> M {
        self.map(|v| v * k)
    }
    /// `self @ other`.
    pub fn matmul(&self, o: &M) -> M {
        assert_eq!(self.cols, o.rows, "matmul");
        let mut out = M::zeros(self.rows, o.cols);
        for r in 0..self.rows {
            let orow = &mut out.d[r * o.cols..(r + 1) * o.cols];
            for (k, &a) in self.row(r).iter().enumerate() {
                if a == 0.0 {
                    continue;
                }
                axpy(orow, a, o.row(k));
            }
        }
        out
    }
}

/// y += a x
#[inline]
pub fn axpy(y: &mut [f32], a: f32, x: &[f32]) {
    for (y, x) in y.iter_mut().zip(x) {
        *y += a * x;
    }
}

#[inline]
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0.0f32; 8];
    let n = a.len().min(b.len());
    let chunks = n / 8;
    for c in 0..chunks {
        for k in 0..8 {
            s[k] += a[c * 8 + k] * b[c * 8 + k];
        }
    }
    let mut t: f32 = s.iter().sum();
    for i in chunks * 8..n {
        t += a[i] * b[i];
    }
    t
}

/// `w` against four vectors at once (each as long as `w`), each read of `w` used four times.
#[inline]
pub fn dot4(w: &[f32], x: [&[f32]; 4]) -> [f32; 4] {
    let n = w.len();
    let mut s = [[0.0f32; 8]; 4];
    let chunks = n / 8;
    for c in 0..chunks {
        let wc = &w[c * 8..c * 8 + 8];
        for (k, xk) in x.iter().enumerate() {
            let xc = &xk[c * 8..c * 8 + 8];
            for l in 0..8 {
                s[k][l] += wc[l] * xc[l];
            }
        }
    }
    let mut out = [0.0f32; 4];
    for k in 0..4 {
        let mut t: f32 = s[k].iter().sum();
        for i in chunks * 8..n {
            t += w[i] * x[k][i];
        }
        out[k] = t;
    }
    out
}

/// A linear layer: `w` is `[out][in]`.
#[derive(Clone, Debug)]
pub struct Linear {
    pub w: M,
    pub b: Vec<f32>,
}

impl Linear {
    /// Over rows: `x` is `[n][in]`, out `[n][out]`.
    pub fn rows(&self, x: &M) -> M {
        assert_eq!(x.cols, self.w.cols, "linear in");
        let (n, outs) = (x.rows, self.w.rows);
        let mut o = M::zeros(n, outs);
        // (output by output, each weight row read once for every row of x, four rows at a time: the
        // weights, megabytes, streamed through once, not once a row; x, small, stays in cache)
        for j in 0..outs {
            let wj = self.w.row(j);
            let b = self.b.get(j).copied().unwrap_or(0.0);
            let mut r = 0;
            while r + 4 <= n {
                let s = dot4(wj, [x.row(r), x.row(r + 1), x.row(r + 2), x.row(r + 3)]);
                for (k, v) in s.iter().enumerate() {
                    o.d[(r + k) * outs + j] = v + b;
                }
                r += 4;
            }
            while r < n {
                o.d[r * outs + j] = dot(wj, x.row(r)) + b;
                r += 1;
            }
        }
        o
    }
    pub fn vec(&self, x: &[f32]) -> Vec<f32> {
        (0..self.w.rows).map(|j| dot(self.w.row(j), x) + self.b.get(j).copied().unwrap_or(0.0)).collect()
    }
}

/// A 1-D convolution: `w` is `[out][in / groups][k]`.
#[derive(Clone, Debug)]
pub struct Conv {
    pub w: Vec<f32>,
    pub b: Vec<f32>,
    pub cout: usize,
    pub cin_g: usize,
    pub k: usize,
    pub stride: usize,
    pub pad: (usize, usize),
    pub dil: usize,
    pub groups: usize,
}

impl Conv {
    /// `x` is `[in][t]`.
    pub fn run(&self, x: &M) -> M {
        self.run_plain(x)
    }

    fn run_plain(&self, x: &M) -> M {
        let (cin, t) = (x.rows, x.cols);
        assert_eq!(cin, self.cin_g * self.groups, "conv in channels");
        let span = (self.k - 1) * self.dil + 1;
        let tp = t + self.pad.0 + self.pad.1;
        let tout = if tp >= span { (tp - span) / self.stride + 1 } else { 0 };
        let mut out = M::zeros(self.cout, tout);
        let cout_g = self.cout / self.groups;
        for co in 0..self.cout {
            let g = co / cout_g;
            let orow = &mut out.d[co * tout..(co + 1) * tout];
            if let Some(&b) = self.b.get(co) {
                orow.iter_mut().for_each(|v| *v = b);
            }
            for ci in 0..self.cin_g {
                let xrow = x.row(g * self.cin_g + ci);
                let wbase = (co * self.cin_g + ci) * self.k;
                for kk in 0..self.k {
                    let w = self.w[wbase + kk];
                    if w == 0.0 {
                        continue;
                    }
                    // (output to: in at to * stride + kk * dil - pad.0, inside 0..t)
                    let off = kk * self.dil;
                    if self.stride == 1 {
                        let lo = self.pad.0.saturating_sub(off);
                        let hi = (t + self.pad.0).saturating_sub(off).min(tout);
                        if lo < hi {
                            let src = &xrow[lo + off - self.pad.0..hi + off - self.pad.0];
                            axpy(&mut orow[lo..hi], w, src);
                        }
                    } else {
                        for (to, o) in orow.iter_mut().enumerate() {
                            let ti = to * self.stride + off;
                            if ti >= self.pad.0 && ti - self.pad.0 < t {
                                *o += w * xrow[ti - self.pad.0];
                            }
                        }
                    }
                }
            }
        }
        out
    }
}

/// A transposed 1-D convolution: `w` is `[in][out / groups][k]`.
#[derive(Clone, Debug)]
pub struct ConvT {
    pub w: Vec<f32>,
    pub b: Vec<f32>,
    pub cin: usize,
    pub cout_g: usize,
    pub k: usize,
    pub stride: usize,
    pub pad: usize,
    pub out_pad: usize,
    pub groups: usize,
}

impl ConvT {
    pub fn run(&self, x: &M) -> M {
        let (cin, t) = (x.rows, x.cols);
        assert_eq!(cin, self.cin, "convT in channels");
        let cout = self.cout_g * self.groups;
        let full = (t - 1) * self.stride + self.k + self.out_pad;
        let tout = full - 2 * self.pad;
        let mut out = M::zeros(cout, tout);
        for co in 0..cout {
            if let Some(&b) = self.b.get(co) {
                out.row_mut(co).iter_mut().for_each(|v| *v = b);
            }
        }
        let cin_g = self.cin / self.groups;
        for ci in 0..self.cin {
            let g = ci / cin_g;
            let xrow = x.row(ci);
            for oc in 0..self.cout_g {
                let co = g * self.cout_g + oc;
                let wbase = (ci * self.cout_g + oc) * self.k;
                let orow = &mut out.d[co * tout..(co + 1) * tout];
                for (ti, &xv) in xrow.iter().enumerate() {
                    if xv == 0.0 {
                        continue;
                    }
                    let base = ti * self.stride;
                    for kk in 0..self.k {
                        let p = base + kk;
                        if p >= self.pad && p - self.pad < tout {
                            orow[p - self.pad] += xv * self.w[wbase + kk];
                        }
                    }
                }
            }
        }
        out
    }
}

/// A bidirectional (or forward) LSTM, ONNX's layout: per direction `w` `[4h][in]`, `r` `[4h][h]`,
/// `b` `[8h]` (the input's biases then the recurrence's), gates in the order i, o, f, c.
#[derive(Clone, Debug)]
pub struct Lstm {
    pub dirs: Vec<(M, M, Vec<f32>)>,
    pub h: usize,
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

impl Lstm {
    /// `x` is `[t][in]`; out `[t][dirs * h]`.
    pub fn run(&self, x: &M) -> M {
        let (t, h) = (x.rows, self.h);
        let nd = self.dirs.len();
        let mut out = M::zeros(t, nd * h);
        for (d, (w, r, b)) in self.dirs.iter().enumerate() {
            // (the input's part of every gate, for every step, at once)
            let mut xw = M::zeros(t, 4 * h);
            for s in 0..t {
                let xr = x.row(s);
                let row = xw.row_mut(s);
                for g in 0..4 * h {
                    row[g] = dot(w.row(g), xr) + b[g] + b[4 * h + g];
                }
            }
            let (mut hs, mut cs) = (vec![0.0f32; h], vec![0.0f32; h]);
            let mut gates = vec![0.0f32; 4 * h];
            for step in 0..t {
                let s = if d == 0 { step } else { t - 1 - step };
                for g in 0..4 * h {
                    gates[g] = xw.d[s * 4 * h + g] + dot(r.row(g), &hs);
                }
                for j in 0..h {
                    let i = sigmoid(gates[j]);
                    let o = sigmoid(gates[h + j]);
                    let f = sigmoid(gates[2 * h + j]);
                    let c = gates[3 * h + j].tanh();
                    cs[j] = f * cs[j] + i * c;
                    hs[j] = o * cs[j].tanh();
                }
                out.row_mut(s)[d * h..(d + 1) * h].copy_from_slice(&hs);
            }
        }
        out
    }
}

/// Layer norm over each row (`[n][features]`), with or without its own scale and shift.
pub fn layer_norm(x: &mut M, gamma: Option<&[f32]>, beta: Option<&[f32]>, eps: f32) {
    let c = x.cols;
    for r in 0..x.rows {
        let row = x.row_mut(r);
        let mean = row.iter().sum::<f32>() / c as f32;
        let var = row.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / c as f32;
        let inv = 1.0 / (var + eps).sqrt();
        for (j, v) in row.iter_mut().enumerate() {
            *v = (*v - mean) * inv * gamma.map_or(1.0, |g| g[j]) + beta.map_or(0.0, |b| b[j]);
        }
    }
}

/// Instance norm: each channel (row of `[c][t]`) over time, then its own scale and shift.
pub fn instance_norm(x: &mut M, gamma: &[f32], beta: &[f32], eps: f32) {
    let t = x.cols;
    for r in 0..x.rows {
        let row = x.row_mut(r);
        let mean = row.iter().sum::<f32>() / t as f32;
        let var = row.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / t as f32;
        let inv = 1.0 / (var + eps).sqrt();
        let (g, b) = (gamma.get(r).copied().unwrap_or(1.0), beta.get(r).copied().unwrap_or(0.0));
        for v in row.iter_mut() {
            *v = (*v - mean) * inv * g + b;
        }
    }
}

pub fn leaky(x: M, slope: f32) -> M {
    x.map(|v| if v >= 0.0 { v } else { v * slope })
}

/// GELU, as ALBERT's "gelu_new" (tanh's approximation).
pub fn gelu(x: M) -> M {
    x.map(|v| 0.5 * v * (1.0 + (0.797_884_6 * (v + 0.044715 * v * v * v)).tanh()))
}

