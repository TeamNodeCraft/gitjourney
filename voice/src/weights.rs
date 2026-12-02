//! The network's weights, found in the ONNX graph by each layer's module path (the node names
//! keep PyTorch's: `/decoder/decoder/generator/resblocks.0/convs1.0/Conv_quant`), and made plain f32
//! (the int8 ones dequantised: per column for linear layers, per tensor for convolutions, per
//! direction for LSTMs).

use crate::nn::{Conv, ConvT, Linear, Lstm, M};
use crate::onnx::{Init, Model, Node};

pub struct W {
    pub m: Model,
}

type R<T> = Result<T, String>;

fn transpose_last2(v: &[f32], a: usize, b: usize, c: usize) -> Vec<f32> {
    // [a][b][c] -> [a][c][b]
    let mut o = vec![0.0; a * b * c];
    for i in 0..a {
        for j in 0..b {
            for k in 0..c {
                o[i * c * b + k * b + j] = v[i * b * c + j * c + k];
            }
        }
    }
    o
}

impl W {
    pub fn new(bytes: &[u8]) -> R<W> {
        Ok(W { m: Model::parse(bytes)? })
    }

    fn in_scope<'a>(&'a self, scope: &'a str, op: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.m.nodes.iter().filter(move |n| n.op == op && n.name.starts_with(scope))
    }
    fn one(&self, scope: &str, ops: &[&str]) -> R<&Node> {
        self.m.nodes.iter().find(|n| ops.contains(&n.op.as_str()) && n.name.starts_with(scope)).ok_or_else(|| format!("no {ops:?} in {scope}"))
    }
    fn init(&self, name: &str) -> R<&Init> {
        self.m.init(name)
    }
    fn maybe_init(&self, name: &str) -> Option<&Init> {
        self.m.inits.get(name)
    }
    /// The PyTorch parameter a module path names: `/decoder/decoder/x.0/conv1/` + `bias` ->
    /// `decoder.decoder.x.0.conv1.bias`.
    fn param(scope: &str, leaf: &str) -> String {
        format!("{}.{leaf}", scope.trim_matches('/').replace('/', "."))
    }

    /// A linear layer (quantised or not) at `scope` (e.g. `/encoder/bert_encoder/`).
    pub fn linear(&self, scope: &str) -> R<Linear> {
        if let Ok(q) = self.one(scope, &["MatMulInteger"]) {
            let w = self.init(&q.inputs[1])?;
            let (din, dout) = (w.dims[0], w.dims[1]);
            let wv = w.f32s();
            let zp = q.inputs.get(3).and_then(|z| self.maybe_init(z)).map(|z| z.f32s()).unwrap_or_default();
            let sn = self.in_scope(scope, "Mul").find(|n| { let leaf = n.name.rsplit('/').next().unwrap_or(""); leaf.contains("scales_mul") && !leaf.contains("output_scale") }).ok_or_else(|| format!("no scales in {scope}"))?;
            let sc = self.init(&sn.inputs[1])?.f32s();
            let mut m = M::zeros(dout, din);
            for i in 0..din {
                for o in 0..dout {
                    let z = if zp.len() == dout { zp[o] } else { zp.first().copied().unwrap_or(0.0) };
                    let s = if sc.len() == dout { sc[o] } else { sc[0] };
                    m.d[o * din + i] = (wv[i * dout + o] - z) * s;
                }
            }
            return Ok(Linear { w: m, b: self.bias_add(scope, dout) });
        }
        let mm = self.one(scope, &["MatMul", "Gemm"])?;
        let w = self.init(&mm.inputs[1])?;
        let (din, dout) = (w.dims[0], w.dims[1]);
        let m = M::from(din, dout, w.f32s()).t();
        let b = if mm.op == "Gemm" { mm.inputs.get(2).and_then(|b| self.maybe_init(b)).map(|b| b.f32s()).unwrap_or_default() } else { self.bias_add(scope, dout) };
        Ok(Linear { w: m, b })
    }
    /// The bias a layer adds after its product (an Add with a weight of the right size).
    fn bias_add(&self, scope: &str, n: usize) -> Vec<f32> {
        for a in self.in_scope(scope, "Add") {
            for i in &a.inputs {
                if let Some(t) = self.maybe_init(i) {
                    if t.len() == n && n > 1 {
                        return t.f32s();
                    }
                }
            }
        }
        vec![]
    }

    /// A convolution at `scope` (e.g. `/decoder/decoder/generator/conv_post/`).
    pub fn conv(&self, scope: &str) -> R<Conv> {
        let n = self.one(scope, &["ConvInteger", "Conv"])?;
        let k = n.ints("kernel_shape");
        let pads = n.ints("pads");
        let stride = n.ints("strides").first().copied().unwrap_or(1) as usize;
        let dil = n.ints("dilations").first().copied().unwrap_or(1) as usize;
        let groups = n.int("group", 1) as usize;
        let w = self.init(&n.inputs[1])?;
        let (cout, cin_g, kk) = (w.dims[0], w.dims[1], w.dims[2]);
        let (wv, b) = if n.op == "ConvInteger" {
            let zp = n.inputs.get(3).and_then(|z| self.maybe_init(z)).map(|z| z.f32s()[0]).unwrap_or(0.0);
            // (the weight's scale: the scalar weight in the Mul making the output's scale)
            let out = self.in_scope(scope, "Mul").find(|m| m.name.rsplit('/').next().unwrap_or("").contains("output_scale_mul")).ok_or_else(|| format!("no output scale in {scope}"))?;
            let sname = &out.inputs[1];
            let sp = self.m.producer.get(sname).map(|&i| &self.m.nodes[i]).ok_or_else(|| format!("no scale producer {sname}"))?;
            let ws = sp.inputs.iter().find_map(|i| self.maybe_init(i)).map(|t| t.f32s()[0]).ok_or("no weight scale")?;
            let b = self.maybe_init(&Self::param(scope, "bias")).map(|t| t.f32s()).unwrap_or_default();
            (w.f32s().iter().map(|v| (v - zp) * ws).collect(), b)
        } else {
            (w.f32s(), n.inputs.get(2).and_then(|b| self.maybe_init(b)).map(|b| b.f32s()).unwrap_or_default())
        };
        Ok(Conv {
            w: wv,
            b,
            cout,
            cin_g,
            k: k.first().map(|&v| v as usize).unwrap_or(kk),
            stride,
            pad: (pads.first().copied().unwrap_or(0) as usize, pads.get(1).copied().unwrap_or(0) as usize),
            dil,
            groups,
        })
    }

    pub fn conv_t(&self, scope: &str) -> R<ConvT> {
        let n = self.one(scope, &["ConvTranspose"])?;
        let w = self.init(&n.inputs[1])?;
        let (cin, cout_g, k) = (w.dims[0], w.dims[1], w.dims[2]);
        Ok(ConvT {
            w: w.f32s(),
            b: n.inputs.get(2).and_then(|b| self.maybe_init(b)).map(|b| b.f32s()).unwrap_or_default(),
            cin,
            cout_g,
            k,
            stride: n.ints("strides").first().copied().unwrap_or(1) as usize,
            pad: n.ints("pads").first().copied().unwrap_or(0) as usize,
            out_pad: n.ints("output_padding").first().copied().unwrap_or(0) as usize,
            groups: n.int("group", 1) as usize,
        })
    }

    /// A (bidirectional) LSTM at `scope`, in ONNX's layout.
    pub fn lstm(&self, scope: &str) -> R<Lstm> {
        let n = self.one(scope, &["DynamicQuantizeLSTM", "LSTM"])?;
        let h = n.int("hidden_size", 0) as usize;
        let b = self.init(&n.inputs[3])?.f32s();
        let (w, r, quant) = (self.init(&n.inputs[1])?, self.init(&n.inputs[2])?, n.op == "DynamicQuantizeLSTM");
        let dirs = w.dims[0];
        let deq = |t: &Init, s: usize, z: usize| -> (Vec<f32>, usize) {
            // quantised: [dirs][in][4h], a scale and zero point per direction; as [dirs][4h][in]
            let v = t.f32s();
            if !quant {
                return (v, t.dims[2]);
            }
            let (sc, zp) = (self.m.inits.get(&n.inputs[s]).map(|x| x.f32s()).unwrap_or_default(), self.m.inits.get(&n.inputs[z]).map(|x| x.f32s()).unwrap_or_default());
            let (din, h4) = (t.dims[1], t.dims[2]);
            let mut o = Vec::with_capacity(v.len());
            for d in 0..dirs {
                let (s, z) = (sc[d.min(sc.len() - 1)], zp[d.min(zp.len() - 1)]);
                let part: Vec<f32> = v[d * din * h4..(d + 1) * din * h4].iter().map(|x| (x - z) * s).collect();
                o.extend(transpose_last2(&part, 1, din, h4));
            }
            (o, din)
        };
        let (wv, din) = deq(w, 8, 9);
        let (rv, _) = deq(r, 10, 11);
        let mut out = Vec::new();
        for d in 0..dirs {
            out.push((
                M::from(4 * h, din, wv[d * 4 * h * din..(d + 1) * 4 * h * din].to_vec()),
                M::from(4 * h, h, rv[d * 4 * h * h..(d + 1) * 4 * h * h].to_vec()),
                b[d * 8 * h..(d + 1) * 8 * h].to_vec(),
            ));
        }
        Ok(Lstm { dirs: out, h })
    }

    /// A layer norm's scale, shift and epsilon.
    pub fn layer_norm(&self, scope: &str) -> R<(Vec<f32>, Vec<f32>, f32)> {
        let n = self.one(scope, &["LayerNormalization"])?;
        let g = n.inputs.get(1).and_then(|x| self.maybe_init(x)).map(|t| t.f32s()).unwrap_or_default();
        let b = n.inputs.get(2).and_then(|x| self.maybe_init(x)).map(|t| t.f32s()).unwrap_or_default();
        Ok((g, b, n.float("epsilon", 1e-5)))
    }

    /// An embedding table (quantised or not): `[n][dim]`.
    pub fn embedding(&self, scope: &str) -> R<M> {
        let g = self.one(scope, &["Gather"])?;
        let t = self.init(&g.inputs[0])?;
        let mut v = t.f32s();
        if let Some(dq) = self.in_scope(scope, "DequantizeLinear").next() {
            let s = self.init(&dq.inputs[1])?.f32s()[0];
            let z = dq.inputs.get(2).and_then(|x| self.maybe_init(x)).map(|t| t.f32s()[0]).unwrap_or(0.0);
            v.iter_mut().for_each(|x| *x = (*x - z) * s);
        }
        Ok(M::from(t.dims[0], t.dims[1], v))
    }

    /// The Snake activations' alphas in a resblock, in the order they're used: each the constant the
    /// signal's multiplied by before a sine.
    pub fn snake_alphas(&self, scope: &str) -> R<Vec<Vec<f32>>> {
        let mut out = vec![];
        for s in self.in_scope(scope, "Sin") {
            let p = self.m.producer.get(&s.inputs[0]).map(|&i| &self.m.nodes[i]).ok_or("no sine input")?;
            let a = p.inputs.iter().find_map(|i| self.maybe_init(i)).ok_or("no alpha")?;
            out.push(a.f32s());
        }
        Ok(out)
    }

    /// A named weight's values.
    pub fn values(&self, name: &str) -> R<Vec<f32>> {
        Ok(self.init(name)?.f32s())
    }
    /// The first weight in `scope`'s node `op` (by input position).
    pub fn node_init(&self, scope: &str, op: &str, input: usize) -> R<Vec<f32>> {
        let n = self.one(scope, &[op])?;
        Ok(self.init(&n.inputs[input])?.f32s())
    }
}
