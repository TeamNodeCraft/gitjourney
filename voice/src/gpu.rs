//! Kokoro's vocoder (the generator: its upsamplings and resblocks, nearly all of the work) on the GPU,
//! through wgpu (WebGPU in the browser, Metal and so on natively): its weights uploaded once, each
//! layer a compute pass, the signal staying on the GPU between them; only the result read back.

use crate::kokoro::{AdaInRes1, Kokoro};
use crate::kokoro::AdainRes;
use crate::nn::{Conv, ConvT, M};
use std::sync::{Arc, Mutex};
use wgpu::util::DeviceExt;

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    pipes: std::collections::HashMap<&'static str, wgpu::ComputePipeline>,
    dummy: wgpu::Buffer,
    /// while a line's being made, every buffer made for it, destroyed once it's read back: in the
    /// browser a dropped buffer is only freed when the garbage collector gets to it, which in the
    /// worker is hardly ever, and each line's are hundreds of megabytes (left, they filled the
    /// GPU's memory, and the machine's, a fight's lines in)
    scratch: std::cell::RefCell<Option<Vec<wgpu::Buffer>>>,
    /// the arithmetic (multiply-adds) recorded since the last submission: past WORK_SLICE, the
    /// commands so far are sent and waited for before more are recorded (see `breathe`)
    work: std::cell::Cell<f64>,
}

/// How much of a line's work goes to the GPU at once (multiply-adds; a few milliseconds of it):
/// a whole line in one go is half a second the GPU can't draw a frame of the fight in.
const WORK_SLICE: f64 = 1.0e9;
/// The most of one convolution dispatched at once (multiply-adds): the generator's biggest are
/// three billion, one dispatch the GPU can't draw a frame in the middle of.
const CONV_SLICE: f64 = 0.6e9;

/// A buffer on the GPU: `rows` by `cols` f32s.
pub struct G {
    b: wgpu::Buffer,
    rows: usize,
    cols: usize,
}

struct GConv {
    w: wgpu::Buffer,
    b: wgpu::Buffer,
    c: Conv,
}
struct GConvT {
    w: wgpu::Buffer,
    b: wgpu::Buffer,
    c: ConvT,
}
/// StyleTTS 2's AdainResBlk1d's convolutions, on the GPU (its norms' style from the CPU's).
struct GAdainRes {
    conv1: GConv,
    conv2: GConv,
    sc: Option<GConv>,
    pool: Option<GConvT>,
}
struct GRes {
    c1: Vec<GConv>,
    c2: Vec<GConv>,
}

/// The generator's weights on the GPU.
pub struct GpuGen {
    // the pitch and energy, and the decoder
    f0: Vec<GAdainRes>,
    n: Vec<GAdainRes>,
    f0_proj: GConv,
    n_proj: GConv,
    f0_conv: GConv,
    n_conv: GConv,
    encode: GAdainRes,
    asr_res: GConv,
    decode: Vec<GAdainRes>,
    // the generator
    ups: Vec<GConvT>,
    noise_convs: Vec<GConv>,
    noise_res: Vec<GRes>,
    resblocks: Vec<GRes>,
    conv_post: GConv,
}

const KERNELS: [&str; 8] = ["conv", "conv_t", "stats", "adain", "axpby", "leaky", "pad1", "up2"];

fn bytes(v: &[f32]) -> &[u8] {
    // (f32s as their bytes, little-endian on every target wgpu runs on)
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

impl Gpu {
    /// A GPU to compute on, if there is one (WebGPU in the browser).
    pub async fn new() -> Result<Gpu, String> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor { backends: wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::METAL | wgpu::Backends::VULKAN | wgpu::Backends::DX12, ..Default::default() });
        let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() }).await.ok_or("no GPU adapter")?;
        let limits = wgpu::Limits { max_storage_buffer_binding_size: adapter.limits().max_storage_buffer_binding_size, max_buffer_size: adapter.limits().max_buffer_size, ..wgpu::Limits::downlevel_defaults() };
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor { label: Some("voice"), required_features: wgpu::Features::empty(), required_limits: limits, memory_hints: wgpu::MemoryHints::Performance }, None).await.map_err(|e| e.to_string())?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("voice"), source: wgpu::ShaderSource::Wgsl(include_str!("gpu.wgsl").into()) });
        let storage = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("voice"),
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
                storage(1, true),
                storage(2, true),
                storage(3, true),
                storage(4, false),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("voice"), bind_group_layouts: &[&layout], push_constant_ranges: &[] });
        let mut pipes = std::collections::HashMap::new();
        for k in KERNELS {
            pipes.insert(k, device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(k), layout: Some(&pl), module: &module, entry_point: Some(k), compilation_options: Default::default(), cache: None }));
        }
        let dummy = device.create_buffer(&wgpu::BufferDescriptor { label: Some("none"), size: 16, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
        Ok(Gpu { device, queue, layout, pipes, dummy, scratch: Default::default(), work: Default::default() })
    }

    /// A buffer made for the line being made (kept to be destroyed with the rest of them).
    fn made(&self, b: wgpu::Buffer) -> wgpu::Buffer {
        if let Some(list) = self.scratch.borrow_mut().as_mut() {
            list.push(b.clone());
        }
        b
    }
    /// From here, every buffer made is the line's own (see `scratch`).
    fn begin_line(&self) {
        *self.scratch.borrow_mut() = Some(Vec::new());
    }
    /// The line's buffers, all destroyed (its sound read back by now).
    fn end_line(&self) {
        for b in self.scratch.borrow_mut().take().unwrap_or_default() {
            b.destroy();
        }
    }
    fn upload(&self, v: &[f32]) -> wgpu::Buffer {
        let v: Vec<f32> = if v.is_empty() { vec![0.0; 4] } else { v.to_vec() };
        self.made(self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytes(&v), usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC }))
    }
    fn put(&self, m: &M) -> G {
        G { b: self.upload(&m.d), rows: m.rows, cols: m.cols }
    }
    fn alloc(&self, rows: usize, cols: usize) -> G {
        let size = ((rows * cols).max(4) * 4) as u64;
        G { b: self.made(self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })), rows, cols }
    }

    /// One kernel's pass: its numbers, its buffers, how many workgroups.
    #[allow(clippy::too_many_arguments)]
    fn run(&self, enc: &mut wgpu::CommandEncoder, k: &str, u: [u32; 8], f: [f32; 4], x: Option<&wgpu::Buffer>, w: Option<&wgpu::Buffer>, z: Option<&wgpu::Buffer>, o: &wgpu::Buffer, groups: (u32, u32)) {
        let mut data = [0u8; 48];
        for (i, v) in u.iter().enumerate() {
            data[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in f.iter().enumerate() {
            data[32 + i * 4..36 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let ub = self.made(self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: &data, usage: wgpu::BufferUsages::UNIFORM }));
        let d = &self.dummy;
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: x.unwrap_or(d).as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: w.unwrap_or(d).as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: z.unwrap_or(d).as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: o.as_entire_binding() },
            ],
        });
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(k), timestamp_writes: None });
        pass.set_pipeline(&self.pipes[k]);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(groups.0.max(1), groups.1.max(1), 1);
    }

    /// (elementwise kernels: 256 an invocation group, spread over y past the limit)
    fn flat(n: usize) -> (u32, u32) {
        let g = n.div_ceil(256) as u32;
        if g <= 65535 {
            (g, 1)
        } else {
            (65535, g.div_ceil(65535))
        }
    }

    fn conv(&self, enc: &mut wgpu::CommandEncoder, c: &GConv, x: &G) -> G {
        let k = &c.c;
        let span = (k.k - 1) * k.dil + 1;
        let tp = x.cols + k.pad.0 + k.pad.1;
        let tout = if tp >= span { (tp - span) / k.stride + 1 } else { 0 };
        let o = self.alloc(k.cout, tout);
        self.work.set(self.work.get() + (x.rows * k.cout * k.k * tout) as f64);
        self.run(enc, "conv", [x.rows as u32, k.cout as u32, x.cols as u32, tout as u32, k.k as u32, k.stride as u32, k.dil as u32, k.pad.0 as u32], [0.0; 4], Some(&x.b), Some(&c.w), Some(&c.b), &o.b, ((tout.div_ceil(4)).div_ceil(64) as u32, k.cout.div_ceil(4) as u32));
        o
    }
    /// A convolution made a stretch of time at a time, each stretch at most CONV_SLICE of work,
    /// the GPU let go between (see `breathe`): the same as `conv`, in slices the page's frames fit
    /// between.
    async fn conv_sliced(&self, enc: &mut wgpu::CommandEncoder, c: &GConv, x: &G) -> G {
        self.conv_sliced_by(enc, c, x, CONV_SLICE).await
    }
    async fn conv_sliced_by(&self, enc: &mut wgpu::CommandEncoder, c: &GConv, x: &G, slice: f64) -> G {
        let k = &c.c;
        let span = (k.k - 1) * k.dil + 1;
        let tp = x.cols + k.pad.0 + k.pad.1;
        let tout = if tp >= span { (tp - span) / k.stride + 1 } else { 0 };
        let per_step = (x.rows * k.cout * k.k) as f64;
        let total = per_step * tout as f64;
        if total <= slice {
            return self.conv(enc, c, x);
        }
        let o = self.alloc(k.cout, tout);
        let pieces = (total / slice).ceil() as usize;
        // (each a whole number of workgroups' worth of steps: 64 invocations of four; stride one
        // reads from the step it makes, so any start does)
        let len = tout.div_ceil(pieces).div_ceil(4).max(1) * 4;
        let mut from = 0;
        while from < tout {
            let n = len.min(tout - from);
            self.work.set(self.work.get() + per_step * n as f64);
            self.run(enc, "conv", [x.rows as u32, k.cout as u32, x.cols as u32, tout as u32, k.k as u32, k.stride as u32, k.dil as u32, k.pad.0 as u32], [from as f32, 0.0, 0.0, 0.0], Some(&x.b), Some(&c.w), Some(&c.b), &o.b, ((n.div_ceil(4)).div_ceil(64) as u32, k.cout.div_ceil(4) as u32));
            self.breathe(enc).await;
            from += n;
        }
        o
    }
    /// A transposed convolution in slices of at most CONV_SLICE of work (see `conv_sliced`).
    async fn conv_t_sliced(&self, enc: &mut wgpu::CommandEncoder, c: &GConvT, x: &G) -> G {
        let k = &c.c;
        let cout = k.cout_g * k.groups;
        let tout = (x.cols - 1) * k.stride + k.k + k.out_pad - 2 * k.pad;
        // (each output step sums its channels' taps that land on it: about k / stride of them)
        let per_step = (k.cin / k.groups.max(1) * cout * k.k.div_ceil(k.stride)) as f64;
        let total = per_step * tout as f64;
        if total <= CONV_SLICE {
            return self.conv_t(enc, c, x);
        }
        let o = self.alloc(cout, tout);
        let len = tout.div_ceil((total / CONV_SLICE).ceil() as usize).div_ceil(64) * 64;
        let mut from = 0;
        while from < tout {
            let n = len.min(tout - from);
            self.work.set(self.work.get() + per_step * n as f64);
            self.run(enc, "conv_t", [k.cin as u32, cout as u32, x.cols as u32, tout as u32, k.k as u32, k.stride as u32, k.groups as u32, k.pad as u32], [from as f32, 0.0, 0.0, 0.0], Some(&x.b), Some(&c.w), Some(&c.b), &o.b, (n.div_ceil(64) as u32, cout as u32));
            self.breathe(enc).await;
            from += n;
        }
        o
    }
    fn conv_t(&self, enc: &mut wgpu::CommandEncoder, c: &GConvT, x: &G) -> G {
        let k = &c.c;
        let cout = k.cout_g * k.groups;
        let tout = (x.cols - 1) * k.stride + k.k + k.out_pad - 2 * k.pad;
        let o = self.alloc(cout, tout);
        self.work.set(self.work.get() + (k.cin / k.groups.max(1) * cout * k.k * x.cols) as f64);
        self.run(enc, "conv_t", [k.cin as u32, cout as u32, x.cols as u32, tout as u32, k.k as u32, k.stride as u32, k.groups as u32, k.pad as u32], [0.0; 4], Some(&x.b), Some(&c.w), Some(&c.b), &o.b, (tout.div_ceil(64) as u32, cout as u32));
        o
    }
    /// AdaIN (then Snake with `alpha`): `ab` is the style's 1 + gamma, then beta, for `x`'s rows.
    fn adain(&self, enc: &mut wgpu::CommandEncoder, x: &G, ab: &[f32], alpha: &[f32]) -> G {
        self.adain_snake(enc, x, ab, Some(alpha))
    }
    /// AdaIN, then Snake if there's an `alpha`.
    fn adain_snake(&self, enc: &mut wgpu::CommandEncoder, x: &G, ab: &[f32], alpha: Option<&[f32]>) -> G {
        let st = self.alloc(x.rows, 2);
        self.run(enc, "stats", [x.cols as u32, 0, 0, 0, 0, 0, 0, 0], [0.0; 4], Some(&x.b), None, None, &st.b, (x.rows as u32, 1));
        let mut z = ab.to_vec();
        z.extend_from_slice(alpha.unwrap_or(&[]));
        let zb = self.upload(&z);
        let o = self.alloc(x.rows, x.cols);
        self.run(enc, "adain", [x.rows as u32, x.cols as u32, alpha.is_some() as u32, 0, 0, 0, 0, 0], [0.0; 4], Some(&x.b), Some(&st.b), Some(&zb), &o.b, Self::flat(x.rows * x.cols));
        o
    }
    /// o = a x + b o
    fn axpby(&self, enc: &mut wgpu::CommandEncoder, a: f32, x: &G, b: f32, o: &G) {
        let n = o.rows * o.cols;
        self.run(enc, "axpby", [n as u32, 0, 0, 0, 0, 0, 0, 0], [a, b, 0.0, 0.0], Some(&x.b), None, None, &o.b, Self::flat(n));
    }
    /// o *= k
    fn scale(&self, enc: &mut wgpu::CommandEncoder, o: &G, k: f32) {
        let n = o.rows * o.cols;
        self.run(enc, "axpby", [n as u32, 0, 0, 0, 0, 0, 0, 0], [0.0, k, 0.0, 0.0], None, None, None, &o.b, Self::flat(n));
    }
    fn leaky(&self, enc: &mut wgpu::CommandEncoder, o: &G, slope: f32) {
        let n = o.rows * o.cols;
        self.run(enc, "leaky", [n as u32, 0, 0, 0, 0, 0, 0, 0], [slope, 0.0, 0.0, 0.0], None, None, None, &o.b, Self::flat(n));
    }
    /// Rows stacked, each part after the one before (the same columns).
    fn vcat(&self, enc: &mut wgpu::CommandEncoder, parts: &[&G]) -> G {
        let cols = parts[0].cols;
        let o = self.alloc(parts.iter().map(|p| p.rows).sum(), cols);
        let mut at = 0u64;
        for p in parts {
            assert_eq!(p.cols, cols, "vcat");
            let n = (p.rows * p.cols * 4) as u64;
            enc.copy_buffer_to_buffer(&p.b, 0, &o.b, at, n);
            at += n;
        }
        o
    }
    /// Each column twice (nearest-neighbour upsampling).
    fn up2(&self, enc: &mut wgpu::CommandEncoder, x: &G) -> G {
        let o = self.alloc(x.rows, x.cols * 2);
        self.run(enc, "up2", [x.rows as u32, x.cols as u32, 0, 0, 0, 0, 0, 0], [0.0; 4], Some(&x.b), None, None, &o.b, Self::flat(o.rows * o.cols));
        o
    }
    fn copy(&self, enc: &mut wgpu::CommandEncoder, x: &G) -> G {
        let o = self.alloc(x.rows, x.cols);
        enc.copy_buffer_to_buffer(&x.b, 0, &o.b, 0, (x.rows * x.cols * 4) as u64);
        o
    }

    /// If a slice of work's been recorded: it's sent, and waited for, and recording goes on in a new
    /// encoder. The GPU is shared with the page's drawing: between slices, its frames get in.
    async fn breathe(&self, enc: &mut wgpu::CommandEncoder) {
        if self.work.get() < WORK_SLICE {
            return;
        }
        self.work.set(0.0);
        let mut full = std::mem::replace(enc, self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("voice") }));
        // (waited for by mapping a little buffer the slice clears last: wgpu's WebGPU backend has
        // no on_submitted_work_done)
        let mark = self.made(self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("slice done"), size: 4, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }));
        full.clear_buffer(&mark, 0, None);
        self.queue.submit(Some(full.finish()));
        let done: Shared = Arc::new(Mutex::new((None, None)));
        let d2 = done.clone();
        mark.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let mut d = d2.lock().unwrap();
            d.0 = Some(r);
            if let Some(w) = d.1.take() {
                w.wake();
            }
        });
        #[cfg(not(target_arch = "wasm32"))]
        self.device.poll(wgpu::Maintain::Wait);
        Mapped(done).await;
        mark.unmap();
    }

    /// A buffer's values, read back (waiting for the GPU).
    async fn read(&self, enc: wgpu::CommandEncoder, x: &G) -> Vec<f32> {
        let mut enc = enc;
        let size = (x.rows * x.cols * 4) as u64;
        let staging = self.made(self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("read"), size, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }));
        enc.copy_buffer_to_buffer(&x.b, 0, &staging, 0, size);
        self.queue.submit(Some(enc.finish()));
        self.work.set(0.0);
        let done: Shared = Arc::new(Mutex::new((None, None)));
        let d2 = done.clone();
        staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let mut d = d2.lock().unwrap();
            d.0 = Some(r);
            if let Some(w) = d.1.take() {
                w.wake();
            }
        });
        #[cfg(not(target_arch = "wasm32"))]
        self.device.poll(wgpu::Maintain::Wait);
        Mapped(done).await;
        let data = staging.slice(..).get_mapped_range();
        let out: Vec<f32> = data.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        drop(data);
        staging.unmap();
        out
    }
}

type Shared = Arc<Mutex<(Option<Result<(), wgpu::BufferAsyncError>>, Option<std::task::Waker>)>>;
struct Mapped(Shared);
impl std::future::Future for Mapped {
    type Output = ();
    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        let mut d = self.0.lock().unwrap();
        if d.0.is_some() {
            std::task::Poll::Ready(())
        } else {
            d.1 = Some(cx.waker().clone());
            std::task::Poll::Pending
        }
    }
}

impl GpuGen {
    /// The generator's weights, uploaded.
    pub fn new(gpu: &Gpu, k: &Kokoro) -> GpuGen {
        let conv = |c: &Conv| GConv { w: gpu.upload(&c.w), b: gpu.upload(&if c.b.is_empty() { vec![0.0; c.cout] } else { c.b.clone() }), c: c.clone() };
        let conv_t = |c: &ConvT| GConvT { w: gpu.upload(&c.w), b: gpu.upload(&if c.b.is_empty() { vec![0.0; c.cout_g * c.groups] } else { c.b.clone() }), c: c.clone() };
        let res = |r: &AdaInRes1| GRes { c1: r.c1.iter().map(conv).collect(), c2: r.c2.iter().map(conv).collect() };
        let ares = |r: &AdainRes| GAdainRes { conv1: conv(&r.conv1), conv2: conv(&r.conv2), sc: r.sc.as_ref().map(conv), pool: r.pool.as_ref().map(conv_t) };
        GpuGen {
            f0: k.f0.iter().map(ares).collect(),
            n: k.n.iter().map(ares).collect(),
            f0_proj: conv(&k.f0_proj),
            n_proj: conv(&k.n_proj),
            f0_conv: conv(&k.f0_conv),
            n_conv: conv(&k.n_conv),
            encode: ares(&k.encode),
            asr_res: conv(&k.asr_res),
            decode: k.decode.iter().map(ares).collect(),
            ups: k.ups.iter().map(conv_t).collect(),
            noise_convs: k.noise_convs.iter().map(conv).collect(),
            noise_res: k.noise_res.iter().map(res).collect(),
            resblocks: k.resblocks.iter().map(res).collect(),
            conv_post: conv(&k.conv_post),
        }
    }

    /// A resblock: x plus three times conv2(snake(adain2(conv1(snake(adain1(x)))))), into a new buffer.
    async fn res(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, r: &GRes, cpu: &AdaInRes1, s: &[f32], x: &G) -> G {
        let mut x = gpu.copy(enc, x);
        for j in 0..3 {
            let ab1 = cpu.n1[j].params(s);
            let xt = gpu.adain(enc, &x, &ab1, &cpu.alphas[j].0);
            let xt = gpu.conv_sliced(enc, &r.c1[j], &xt).await;
            gpu.breathe(enc).await;
            let ab2 = cpu.n2[j].params(s);
            let xt = gpu.adain(enc, &xt, &ab2, &cpu.alphas[j].1);
            let xt = gpu.conv_sliced(enc, &r.c2[j], &xt).await;
            gpu.axpby(enc, 1.0, &xt, 1.0, &x);
            gpu.breathe(enc).await;
            let _ = &mut x;
        }
        x
    }

    /// An AdainResBlk1d: (leaky(adain1 x), upsampled) -> conv1 -> leaky(adain2) -> conv2, plus the
    /// shortcut (upsampled, 1x1-convolved), over √2.
    async fn ares(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, r: &GAdainRes, cpu: &AdainRes, s: &[f32], x: &G) -> G {
        let mut h = gpu.adain_snake(enc, x, &cpu.norm1.params(s), None);
        gpu.leaky(enc, &h, 0.2);
        if let Some(p) = &r.pool {
            h = gpu.conv_t(enc, p, &h);
        }
        let h = gpu.conv_sliced(enc, &r.conv1, &h).await;
        gpu.breathe(enc).await;
        let h = gpu.adain_snake(enc, &h, &cpu.norm2.params(s), None);
        gpu.leaky(enc, &h, 0.2);
        let h = gpu.conv_sliced(enc, &r.conv2, &h).await;
        let mut sc = if r.pool.is_some() { gpu.up2(enc, x) } else { gpu.copy(enc, x) };
        if let Some(c) = &r.sc {
            sc = gpu.conv(enc, c, &sc);
        }
        let k = std::f32::consts::FRAC_1_SQRT_2;
        gpu.axpby(enc, k, &sc, k, &h);
        gpu.breathe(enc).await;
        h
    }

    /// From the recurrent parts' outs (see Kokoro::front_rec): the pitch and energy, the decoder
    /// and the generator, all on the GPU (only the pitch read back between, for the harmonic
    /// source); then (on the CPU) the iSTFT.
    pub async fn speak(&self, gpu: &Gpu, k: &Kokoro, sh: &M, asr: &M, s_pred: &[f32], s_dec: &[f32]) -> Vec<f32> {
        gpu.begin_line();
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("pitch and energy") });
        let shg = gpu.put(sh);
        let mut f0 = gpu.copy(&mut enc, &shg);
        for (g, c) in self.f0.iter().zip(&k.f0) {
            f0 = self.ares(gpu, &mut enc, g, c, s_pred, &f0).await;
        }
        let f0 = gpu.conv(&mut enc, &self.f0_proj, &f0);
        let mut nn_ = shg;
        for (g, c) in self.n.iter().zip(&k.n) {
            nn_ = self.ares(gpu, &mut enc, g, c, s_pred, &nn_).await;
        }
        let nrg = gpu.conv(&mut enc, &self.n_proj, &nn_);
        let f0_curve = gpu.read(enc, &f0).await;
        // the decoder
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("decoder") });
        let asrg = gpu.put(asr);
        let f0c = gpu.conv(&mut enc, &self.f0_conv, &f0);
        let nc = gpu.conv(&mut enc, &self.n_conv, &nrg);
        let x = gpu.vcat(&mut enc, &[&asrg, &f0c, &nc]);
        let mut x = self.ares(gpu, &mut enc, &self.encode, &k.encode, s_dec, &x).await;
        let asr_res = gpu.conv(&mut enc, &self.asr_res, &asrg);
        let mut res = true;
        for (g, c) in self.decode.iter().zip(&k.decode) {
            if res {
                x = gpu.vcat(&mut enc, &[&x, &asr_res, &f0c, &nc]);
            }
            x = self.ares(gpu, &mut enc, g, c, s_dec, &x).await;
            if c.pool.is_some() {
                res = false;
            }
        }
        let out = self.generate_from(gpu, k, enc, x, s_dec, &f0_curve).await;
        gpu.end_line();
        out
    }

    /// The generator: `x` `[512][frames]` from the decoder, the style, F0; then (on the CPU) the iSTFT.
    pub async fn generate(&self, gpu: &Gpu, k: &Kokoro, x: &M, s: &[f32], f0: &[f32]) -> Vec<f32> {
        gpu.begin_line();
        let enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("generator") });
        let x = gpu.put(x);
        let out = self.generate_from(gpu, k, enc, x, s, f0).await;
        gpu.end_line();
        out
    }

    /// The generator from `x` already on the GPU (its commands after `enc`'s).
    async fn generate_from(&self, gpu: &Gpu, k: &Kokoro, enc: wgpu::CommandEncoder, x: G, s: &[f32], f0: &[f32]) -> Vec<f32> {
        let mut enc = enc;
        let har = k.harmonics(f0);
        let har = gpu.put(&har);
        let mut x = x;
        for i in 0..2 {
            gpu.leaky(&mut enc, &x, 0.1);
            let xs = gpu.conv_sliced(&mut enc, &self.noise_convs[i], &har).await;
            let xs = self.res(gpu, &mut enc, &self.noise_res[i], &k.noise_res[i], s, &xs).await;
            x = gpu.conv_t_sliced(&mut enc, &self.ups[i], &x).await;
            if i == 1 {
                let o = gpu.alloc(x.rows, x.cols + 1);
                gpu.run(&mut enc, "pad1", [x.rows as u32, x.cols as u32, 0, 0, 0, 0, 0, 0], [0.0; 4], Some(&x.b), None, None, &o.b, Gpu::flat(o.rows * o.cols));
                x = o;
            }
            gpu.axpby(&mut enc, 1.0, &xs, 1.0, &x);
            let acc = self.res(gpu, &mut enc, &self.resblocks[i * 3], &k.resblocks[i * 3], s, &x).await;
            for j in 1..3 {
                let y = self.res(gpu, &mut enc, &self.resblocks[i * 3 + j], &k.resblocks[i * 3 + j], s, &x).await;
                gpu.axpby(&mut enc, 1.0, &y, 1.0, &acc);
            }
            gpu.scale(&mut enc, &acc, 1.0 / 3.0);
            x = acc;
        }
        gpu.leaky(&mut enc, &x, 0.01);
        let post = gpu.conv_sliced(&mut enc, &self.conv_post, &x).await;
        let v = gpu.read(enc, &post).await;
        k.istft_of(&M::from(post.rows, post.cols, v))
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// The GPU's convolution against the CPU's, on made-up weights (no model needed): strided,
    /// dilated, padded, channel counts not a multiple of four, lengths not of four.
    #[test]
    fn conv_matches_the_cpu() {
        let Ok(gpu) = pollster::block_on(Gpu::new()) else { return };
        let mut seed = 1u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
        };
        for (cin, cout, t, k, stride, dil, pad) in [(5, 7, 37, 3, 1, 1, (1, 1)), (8, 6, 50, 7, 1, 3, (9, 9)), (3, 9, 41, 11, 1, 5, (25, 25)), (6, 5, 33, 4, 2, 1, (1, 1))] {
            let c = Conv { w: (0..cout * cin * k).map(|_| rnd()).collect(), b: (0..cout).map(|_| rnd()).collect(), cin_g: cin, cout, k, stride, dil, pad, groups: 1 };
            let x = M::from(cin, t, (0..cin * t).map(|_| rnd()).collect());
            let want = c.run(&x);
            let g = GConv { w: gpu.upload(&c.w), b: gpu.upload(&c.b), c: c.clone() };
            let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            let xg = gpu.put(&x);
            let o = gpu.conv(&mut enc, &g, &xg);
            assert_eq!((o.rows, o.cols), (want.rows, want.cols));
            let got = pollster::block_on(gpu.read(enc, &o));
            let worst = got.iter().zip(&want.d).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
            assert!(worst < 1e-4, "conv {cin}->{cout} k{k} s{stride} d{dil}: off by {worst}");
            // (and made in slices, as the big ones are: tiny slices here, so it's cut up)
            gpu.work.set(0.0);
            let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            let o = pollster::block_on(gpu.conv_sliced_by(&mut enc, &g, &xg, 300.0));
            let got = pollster::block_on(gpu.read(enc, &o));
            let worst = got.iter().zip(&want.d).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
            assert!(worst < 1e-4, "sliced conv {cin}->{cout} k{k}: off by {worst}");
        }
    }

    /// The grouped transposed convolution (the decoder's upsampling) and nearest-neighbour
    /// upsampling against the CPU's.
    #[test]
    fn conv_t_and_up2_match_the_cpu() {
        let Ok(gpu) = pollster::block_on(Gpu::new()) else { return };
        let mut seed = 3u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
        };
        for (cin, cout_g, groups, t, k, stride, pad, out_pad) in [(6, 1, 6, 29, 3, 2, 1, 1), (4, 3, 1, 17, 7, 3, 2, 0), (8, 2, 4, 21, 4, 2, 1, 0)] {
            let c = ConvT { w: (0..cin * cout_g * k).map(|_| rnd()).collect(), b: (0..cout_g * groups).map(|_| rnd()).collect(), cin, cout_g, k, stride, pad, out_pad, groups };
            let x = M::from(cin, t, (0..cin * t).map(|_| rnd()).collect());
            let want = c.run(&x);
            let g = GConvT { w: gpu.upload(&c.w), b: gpu.upload(&c.b), c: c.clone() };
            let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            let xg = gpu.put(&x);
            let o = gpu.conv_t(&mut enc, &g, &xg);
            assert_eq!((o.rows, o.cols), (want.rows, want.cols));
            let got = pollster::block_on(gpu.read(enc, &o));
            let worst = got.iter().zip(&want.d).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
            assert!(worst < 1e-4, "conv_t {cin}/{groups} k{k} s{stride}: off by {worst}");
        }
        let x = M::from(3, 5, (0..15).map(|i| i as f32).collect());
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        let xg = gpu.put(&x);
        let o = gpu.up2(&mut enc, &xg);
        let got = pollster::block_on(gpu.read(enc, &o));
        let want: Vec<f32> = (0..30).map(|i| ((i / 10) * 5 + (i % 10) / 2) as f32).collect();
        assert_eq!(got, want);
    }

    /// How long a generator-sized convolution takes (`cargo test --release conv_speed -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn conv_speed() {
        let gpu = pollster::block_on(Gpu::new()).expect("a GPU");
        for (ch, t, k, dil) in [(256usize, 2740usize, 7usize, 3usize), (128, 16441, 11, 5)] {
            let c = Conv { w: vec![0.01; ch * ch * k], b: vec![0.0; ch], cin_g: ch, cout: ch, k, stride: 1, dil, pad: ((k - 1) * dil / 2, (k - 1) * dil / 2), groups: 1 };
            let g = GConv { w: gpu.upload(&c.w), b: gpu.upload(&c.b), c };
            let xg = gpu.put(&M::from(ch, t, vec![0.5; ch * t]));
            let mut best = f64::MAX;
            for _ in 0..5 {
                let t0 = std::time::Instant::now();
                let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
                let mut o = gpu.conv(&mut enc, &g, &xg);
                for _ in 0..9 {
                    o = gpu.conv(&mut enc, &g, &o);
                }
                let _ = pollster::block_on(gpu.read(enc, &o));
                best = best.min(t0.elapsed().as_secs_f64() * 100.0);
            }
            println!("conv {ch}x{t} k{k}: {best:.2} ms each");
        }
    }
}
