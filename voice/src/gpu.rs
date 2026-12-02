//! Kokoro's vocoder (the generator: its upsamplings and resblocks, nearly all of the work) on the GPU,
//! through wgpu (WebGPU in the browser, Metal and so on natively): its weights uploaded once, each
//! layer a compute pass, the signal staying on the GPU between them; only the result read back.

use crate::kokoro::{AdaInRes1, Kokoro};
use crate::nn::{Conv, ConvT, M};
use std::sync::{Arc, Mutex};
use wgpu::util::DeviceExt;

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    pipes: std::collections::HashMap<&'static str, wgpu::ComputePipeline>,
    dummy: wgpu::Buffer,
}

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
struct GRes {
    c1: Vec<GConv>,
    c2: Vec<GConv>,
}

/// The generator's weights on the GPU.
pub struct GpuGen {
    ups: Vec<GConvT>,
    noise_convs: Vec<GConv>,
    noise_res: Vec<GRes>,
    resblocks: Vec<GRes>,
    conv_post: GConv,
}

const KERNELS: [&str; 7] = ["conv", "conv_t", "stats", "adain", "axpby", "leaky", "pad1"];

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
        Ok(Gpu { device, queue, layout, pipes, dummy })
    }

    fn upload(&self, v: &[f32]) -> wgpu::Buffer {
        let v: Vec<f32> = if v.is_empty() { vec![0.0; 4] } else { v.to_vec() };
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytes(&v), usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC })
    }
    fn put(&self, m: &M) -> G {
        G { b: self.upload(&m.d), rows: m.rows, cols: m.cols }
    }
    fn alloc(&self, rows: usize, cols: usize) -> G {
        let size = ((rows * cols).max(4) * 4) as u64;
        G { b: self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }), rows, cols }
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
        let ub = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: &data, usage: wgpu::BufferUsages::UNIFORM });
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
        self.run(enc, "conv", [x.rows as u32, k.cout as u32, x.cols as u32, tout as u32, k.k as u32, k.stride as u32, k.dil as u32, k.pad.0 as u32], [0.0; 4], Some(&x.b), Some(&c.w), Some(&c.b), &o.b, ((tout.div_ceil(4)).div_ceil(64) as u32, k.cout as u32));
        o
    }
    fn conv_t(&self, enc: &mut wgpu::CommandEncoder, c: &GConvT, x: &G) -> G {
        let k = &c.c;
        let cout = k.cout_g * k.groups;
        let tout = (x.cols - 1) * k.stride + k.k + k.out_pad - 2 * k.pad;
        let o = self.alloc(cout, tout);
        self.run(enc, "conv_t", [k.cin as u32, cout as u32, x.cols as u32, tout as u32, k.k as u32, k.stride as u32, 0, k.pad as u32], [0.0; 4], Some(&x.b), Some(&c.w), Some(&c.b), &o.b, (tout.div_ceil(64) as u32, cout as u32));
        o
    }
    /// AdaIN (then Snake with `alpha`): `ab` is the style's 1 + gamma, then beta, for `x`'s rows.
    fn adain(&self, enc: &mut wgpu::CommandEncoder, x: &G, ab: &[f32], alpha: &[f32]) -> G {
        let st = self.alloc(x.rows, 2);
        self.run(enc, "stats", [x.cols as u32, 0, 0, 0, 0, 0, 0, 0], [0.0; 4], Some(&x.b), None, None, &st.b, (x.rows as u32, 1));
        let mut z = ab.to_vec();
        z.extend_from_slice(alpha);
        let zb = self.upload(&z);
        let o = self.alloc(x.rows, x.cols);
        self.run(enc, "adain", [x.rows as u32, x.cols as u32, 1, 0, 0, 0, 0, 0], [0.0; 4], Some(&x.b), Some(&st.b), Some(&zb), &o.b, Self::flat(x.rows * x.cols));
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
    fn copy(&self, enc: &mut wgpu::CommandEncoder, x: &G) -> G {
        let o = self.alloc(x.rows, x.cols);
        enc.copy_buffer_to_buffer(&x.b, 0, &o.b, 0, (x.rows * x.cols * 4) as u64);
        o
    }

    /// A buffer's values, read back (waiting for the GPU).
    async fn read(&self, enc: wgpu::CommandEncoder, x: &G) -> Vec<f32> {
        let mut enc = enc;
        let size = (x.rows * x.cols * 4) as u64;
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("read"), size, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        enc.copy_buffer_to_buffer(&x.b, 0, &staging, 0, size);
        self.queue.submit(Some(enc.finish()));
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
        GpuGen {
            ups: k.ups.iter().map(conv_t).collect(),
            noise_convs: k.noise_convs.iter().map(conv).collect(),
            noise_res: k.noise_res.iter().map(res).collect(),
            resblocks: k.resblocks.iter().map(res).collect(),
            conv_post: conv(&k.conv_post),
        }
    }

    /// A resblock: x plus three times conv2(snake(adain2(conv1(snake(adain1(x)))))), into a new buffer.
    fn res(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, r: &GRes, cpu: &AdaInRes1, s: &[f32], x: &G) -> G {
        let mut x = gpu.copy(enc, x);
        for j in 0..3 {
            let ab1 = cpu.n1[j].params(s);
            let xt = gpu.adain(enc, &x, &ab1, &cpu.alphas[j].0);
            let xt = gpu.conv(enc, &r.c1[j], &xt);
            let ab2 = cpu.n2[j].params(s);
            let xt = gpu.adain(enc, &xt, &ab2, &cpu.alphas[j].1);
            let xt = gpu.conv(enc, &r.c2[j], &xt);
            gpu.axpby(enc, 1.0, &xt, 1.0, &x);
            let _ = &mut x;
        }
        x
    }

    /// The generator: `x` `[512][frames]` from the decoder, the style, F0; then (on the CPU) the iSTFT.
    pub async fn generate(&self, gpu: &Gpu, k: &Kokoro, x: &M, s: &[f32], f0: &[f32]) -> Vec<f32> {
        let har = k.harmonics(f0);
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("generator") });
        let har = gpu.put(&har);
        let mut x = gpu.put(x);
        for i in 0..2 {
            gpu.leaky(&mut enc, &x, 0.1);
            let xs = gpu.conv(&mut enc, &self.noise_convs[i], &har);
            let xs = self.res(gpu, &mut enc, &self.noise_res[i], &k.noise_res[i], s, &xs);
            x = gpu.conv_t(&mut enc, &self.ups[i], &x);
            if i == 1 {
                let o = gpu.alloc(x.rows, x.cols + 1);
                gpu.run(&mut enc, "pad1", [x.rows as u32, x.cols as u32, 0, 0, 0, 0, 0, 0], [0.0; 4], Some(&x.b), None, None, &o.b, Gpu::flat(o.rows * o.cols));
                x = o;
            }
            gpu.axpby(&mut enc, 1.0, &xs, 1.0, &x);
            let acc = self.res(gpu, &mut enc, &self.resblocks[i * 3], &k.resblocks[i * 3], s, &x);
            for j in 1..3 {
                let y = self.res(gpu, &mut enc, &self.resblocks[i * 3 + j], &k.resblocks[i * 3 + j], s, &x);
                gpu.axpby(&mut enc, 1.0, &y, 1.0, &acc);
            }
            gpu.scale(&mut enc, &acc, 1.0 / 3.0);
            x = acc;
        }
        gpu.leaky(&mut enc, &x, 0.01);
        let post = gpu.conv(&mut enc, &self.conv_post, &x);
        let v = gpu.read(enc, &post).await;
        k.istft_of(&M::from(post.rows, post.cols, v))
    }
}
