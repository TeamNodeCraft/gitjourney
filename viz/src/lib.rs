//! The Gource-inspired playback's renderer: gitjourney_core::journeyview::Sim drawn with wgpu, on WebGPU where
//! the browser has it and WebGL2 elsewhere. Every frame is one instanced draw: each instance is a
//! disc or a line (a quad shaped in the fragment shader, anti-aliased), so tens of thousands of
//! files cost one buffer upload and one draw call.
//!
//! The page (www/playback.js) creates a Player with `create_player(canvas)`, feeds it commits
//! oldest first with `add_commit`, and calls `frame(dt)` from requestAnimationFrame. Author names
//! are drawn by the page on a 2D canvas above this one, at the positions `labels()` gives.

use wasm_bindgen::prelude::*;

mod arena;
mod history;
use gitjourney_core::journeyview::{Action, Instance, Sim};

const SHADER: &str = r#"
struct U {
    center: vec2<f32>,  // world point at the middle of the view
    ppw: f32,           // device pixels per world unit
    _pad0: f32,
    viewport: vec2<f32>,// device pixels
    _pad1: vec2<f32>,
};
@group(0) @binding(0) var<uniform> u: U;

struct I {
    @location(0) a: vec2<f32>,
    @location(1) b: vec2<f32>,
    @location(2) width: f32,
    @location(3) shape: f32,
    @location(4) color: vec4<f32>,
};

struct V {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,                    // pixels from the shape's centre line
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) half: f32,     // half width in pixels
    @location(3) @interpolate(flat) shape: f32,
};

fn to_clip(p: vec2<f32>) -> vec4<f32> {
    let n = p / (u.viewport * 0.5);
    return vec4<f32>(n.x, -n.y, 0.0, 1.0);
}

@vertex
fn vs(@builtin(vertex_index) vi: u32, i: I) -> V {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let c = corners[vi];
    let a = (i.a - u.center) * u.ppw;
    let b = (i.b - u.center) * u.ppw;
    var out: V;
    out.color = i.color;
    out.shape = i.shape;
    if (i.shape < 0.5 || i.shape > 1.5) {
        // disc, or glow (a disc's square, faded in the fragment shader): at least 2 px across
        let half = max(i.width * u.ppw, 2.0) * 0.5;
        let r = half + 1.0;
        out.half = half;
        out.uv = c * r;
        out.pos = to_clip(a + c * r);
    } else {
        // line: at least 1 px thick
        let d = b - a;
        let len = length(d);
        var dir = vec2<f32>(1.0, 0.0);
        if (len > 0.0001) { dir = d / len; }
        let nrm = vec2<f32>(-dir.y, dir.x);
        let half = max(i.width * u.ppw, 1.0) * 0.5;
        let h = half + 1.0;
        out.half = half;
        out.uv = vec2<f32>(0.0, c.y * h);
        out.pos = to_clip(mix(a, b, (c.x + 1.0) * 0.5) + nrm * (c.y * h));
    }
    return out;
}

@fragment
fn fs(v: V) -> @location(0) vec4<f32> {
    if (v.shape > 1.5) {
        // glow: full at the middle, smoothly to nothing at the edge
        let k = 1.0 - clamp(length(v.uv) / max(v.half, 1.0), 0.0, 1.0);
        return vec4<f32>(v.color.rgb, v.color.a * k * k * (3.0 - 2.0 * k));
    }
    var d = abs(v.uv.y);
    if (v.shape < 0.5) { d = length(v.uv); }
    let cover = clamp(v.half - d + 0.5, 0.0, 1.0);
    return vec4<f32>(v.color.rgb, v.color.a * cover);
}
"#;

/// 4D: the feedback pass. The last frame (a texture) drawn again over the whole view, shrunk toward
/// a vanishing point and faded, under the new frame; and the copy of the result to the screen.
const FEEDBACK: &str = r#"
struct F {
    vp: vec2<f32>,  // the vanishing point (0..1, y down)
    scale: f32,     // this frame's shrink toward it (just under 1)
    fade: f32,      // how much of a bright (just left behind) trail stays this frame
    tail: f32,      // how much of a dim (older) trail stays: the long tail
    floor: f32,     // the least taken off each frame (so a trail always ends)
    _p1: vec2<f32>,
};
@group(0) @binding(0) var<uniform> f: F;
@group(0) @binding(1) var last: texture_2d<f32>;
@group(0) @binding(2) var smp: sampler;

struct V {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> V {
    // one triangle over the whole view
    let p = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u)) * 2.0 - 1.0;
    var out: V;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_recede(v: V) -> @location(0) vec4<f32> {
    // (what was at q last frame is now at vp + (q - vp) * scale)
    let q = f.vp + (v.uv - f.vp) / f.scale;
    let c = textureSample(last, smp, clamp(q, vec2<f32>(0.0), vec2<f32>(1.0)));
    let inside = select(0.0, 1.0, all(q >= vec2<f32>(0.0)) && all(q <= vec2<f32>(1.0)));
    // (brightness is age here: a trail still bright fades fast, one already dim lingers, so it
    // drops away quickly and then trails off)
    let back = vec3<f32>(0.035, 0.04, 0.055);
    let above = max(c.rgb - back, vec3<f32>(0.0)) * inside;
    // (bright drops fast to about a fifth, then the long, see-through tail)
    let keep = mix(f.tail, f.fade, smoothstep(0.16, 0.45, max(max(above.r, above.g), above.b)));
    // (and at least `floor` off each frame: in 8 bits a dim trail faded by a fraction rounds back
    // to itself and would stick around as a smudge)
    let left = max(above * keep - vec3<f32>(f.floor), vec3<f32>(0.0));
    return vec4<f32>(back + left, 1.0);
}

@fragment
fn fs_copy(v: V) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(last, smp, v.uv).rgb, 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct FeedbackUniforms {
    vp: [f32; 2],
    scale: f32,
    fade: f32,
    tail: f32,
    floor: f32,
    _pad: [f32; 2],
}

/// 4D: two textures the size of the view, taking turns as last frame and this one.
struct Feedback {
    size: (u32, u32),
    views: [wgpu::TextureView; 2],
    /// bind group i reads texture i
    groups: [wgpu::BindGroup; 2],
    /// which texture holds the last frame
    last: usize,
    /// the last frame holds nothing yet (cleared on a resize or on entering 4D)
    empty: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Uniforms {
    center: [f32; 2],
    ppw: f32,
    _pad0: f32,
    viewport: [f32; 2],
    _pad1: [f32; 2],
}

fn bytes_of<T: Copy>(v: &[T]) -> &[u8] {
    // (T is a #[repr(C)] struct of f32s here: no padding, any bit pattern valid)
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

struct Gpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    capacity: usize,
    backend: &'static str,
    // 4D feedback: its pipelines, uniforms, sampler, layout, and the textures (made when first needed)
    recede: wgpu::RenderPipeline,
    /// the feedback textures' format, and the shapes' pipeline for drawing into them
    fb_format: wgpu::TextureFormat,
    fb_shapes: wgpu::RenderPipeline,
    copy: wgpu::RenderPipeline,
    fb_uniforms: wgpu::Buffer,
    fb_sampler: wgpu::Sampler,
    fb_layout: wgpu::BindGroupLayout,
    feedback: Option<Feedback>,
    /// a lost device or a GPU error, reported in the background (WebGPU doesn't throw): the
    /// page rebuilds the player when it sees one, instead of drawing nothing from then on
    problem: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("instances"),
        size: (capacity * std::mem::size_of::<Instance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn js_err(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

/// The playback: the simulation and the GPU state that draws it.
#[wasm_bindgen]
pub struct Player {
    sim: Sim,
    gpu: Gpu,
    scratch: Vec<Instance>,
    dpr: f32,
    /// 4D: where the past recedes to (0..1 of the view, y down); dragging moves it
    vp: [f32; 2],
}

impl Gpu {
    /// The 4D textures, made (or remade at a new size) when needed.
    fn feedback(&mut self) -> &mut Feedback {
        let size = (self.config.width, self.config.height);
        if self.feedback.as_ref().is_none_or(|f| f.size != size) {
            let make = |i: usize| {
                let t = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(if i == 0 { "feedback 0" } else { "feedback 1" }),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.fb_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                t.create_view(&wgpu::TextureViewDescriptor::default())
            };
            let views = [make(0), make(1)];
            let group = |v: &wgpu::TextureView| {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("feedback"),
                    layout: &self.fb_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: self.fb_uniforms.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(v) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.fb_sampler) },
                    ],
                })
            };
            let groups = [group(&views[0]), group(&views[1])];
            self.feedback = Some(Feedback { size, views, groups, last: 0, empty: true });
        }
        self.feedback.as_mut().unwrap()
    }
}

/// Sets up wgpu on `canvas` (WebGPU, else WebGL2) and returns a Player.
#[wasm_bindgen]
pub async fn create_player(canvas: web_sys::HtmlCanvasElement) -> Result<Player, JsValue> {
    let (width, height) = (canvas.width().max(1), canvas.height().max(1));
    let instance = wgpu::util::new_instance_with_webgpu_detection(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL,
        ..Default::default()
    })
    .await;
    let surface = instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas)).map_err(js_err)?;
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
        })
        .await
        .ok_or_else(|| JsValue::from_str("no WebGPU or WebGL2 adapter in this browser"))?;
    let backend = match adapter.get_info().backend {
        wgpu::Backend::BrowserWebGpu => "WebGPU",
        wgpu::Backend::Gl => "WebGL2",
        _ => "GPU",
    };
    let (device, queue) = adapter
        .request_device(
            &wgpu::DeviceDescriptor {
                label: Some("playback"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::default(),
            },
            None,
        )
        .await
        .map_err(js_err)?;
    let problem = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    {
        let p = problem.clone();
        device.on_uncaptured_error(Box::new(move |e| {
            let mut p = p.lock().unwrap_or_else(|e| e.into_inner());
            if p.is_none() {
                *p = Some(format!("GPU error: {e}"));
            }
        }));
        let p = problem.clone();
        device.set_device_lost_callback(move |reason, message| {
            *p.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("GPU device lost ({reason:?}): {message}"));
        });
    }

    let caps = surface.get_capabilities(&adapter);
    // (a non-sRGB target: the colours are given in sRGB already)
    let format = caps.formats.iter().copied().find(|f| !f.is_srgb()).unwrap_or(caps.formats[0]);
    let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) { wgpu::CompositeAlphaMode::Opaque } else { caps.alpha_modes[0] };
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width,
        height,
        present_mode: wgpu::PresentMode::Fifo,
        desired_maximum_frame_latency: 2,
        alpha_mode,
        view_formats: vec![],
    };
    surface.configure(&device, &config);

    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("playback"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
    let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("uniforms"),
        size: std::mem::size_of::<Uniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("uniforms"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        }],
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("uniforms"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() }],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("playback"), bind_group_layouts: &[&layout], push_constant_ranges: &[] });
    let attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32, 3 => Float32, 4 => Float32x4];
    let shapes_pipeline = |format: wgpu::TextureFormat| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("playback"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Instance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attributes,
            }],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview: None,
        cache: None,
    });
    let pipeline = shapes_pipeline(format);
    // 4D's textures: 16-bit float on WebGPU, so faint trails fade smoothly and slowly (8 bits
    // round a slow fade back to itself); WebGL2 keeps the screen's format
    let fb_format = if backend == "WebGPU" { wgpu::TextureFormat::Rgba16Float } else { format };
    let fb_shapes = shapes_pipeline(fb_format);
    let capacity = 4096;
    let instances = instance_buffer(&device, capacity);

    // 4D feedback
    let fb_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("feedback"), source: wgpu::ShaderSource::Wgsl(FEEDBACK.into()) });
    let fb_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("feedback uniforms"),
        size: std::mem::size_of::<FeedbackUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let fb_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("feedback"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let fb_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("feedback"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
        ],
    });
    let fb_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("feedback"), bind_group_layouts: &[&fb_layout], push_constant_ranges: &[] });
    let fullscreen = |entry: &str, blend: Option<wgpu::BlendState>, format: wgpu::TextureFormat| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry),
            layout: Some(&fb_pipeline_layout),
            vertex: wgpu::VertexState { module: &fb_module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &fb_module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview: None,
            cache: None,
        })
    };
    // (it writes the whole view, the past faded towards the background: no blending)
    let recede = fullscreen("fs_recede", None, fb_format);
    let copy = fullscreen("fs_copy", None, format);

    let gpu = Gpu {
        surface, device, queue, config, pipeline, uniforms, bind_group, instances, capacity, backend, problem,
        recede, copy, fb_uniforms, fb_sampler, fb_layout, feedback: None, fb_format, fb_shapes,
    };
    Ok(Player { sim: Sim::new(), gpu, scratch: Vec::new(), dpr: 1.0, vp: [0.5, 0.18] })
}

#[wasm_bindgen]
impl Player {
    /// A GPU problem (device lost, or an error), once there has been one: the page rebuilds the
    /// player then.
    pub fn gpu_problem(&self) -> Option<String> {
        self.gpu.problem.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// How many times the simulation rebuilt its picture after an invalid number (0 normally).
    pub fn heals(&self) -> u32 {
        self.sim.heals()
    }

    /// "WebGPU" or "WebGL2".
    pub fn backend(&self) -> String {
        self.gpu.backend.to_string()
    }

    /// Forgets the history (another repository), keeping the GPU set up.
    pub fn reset(&mut self) {
        let (playing, spd) = (self.sim.playing, self.sim.seconds_per_day);
        let (mode3d, mode4d) = (self.sim.mode3d(), self.sim.mode4d());
        self.sim = Sim::new();
        self.sim.set_mode3d(mode3d);
        self.sim.set_mode4d(mode4d);
        self.sim.set_aspect(self.gpu.config.width as f32 / self.gpu.config.height.max(1) as f32);
        self.sim.playing = playing;
        self.sim.seconds_per_day = spd;
    }

    /// A commit: `paths` separated by '\n', `actions` one per path (0 added, 1 modified, 2 removed).
    pub fn add_commit(&mut self, ts: f64, author: &str, paths: &str, actions: &[u8]) {
        let changes: Vec<(&str, Action)> =
            paths.split('\n').zip(actions.iter().copied().chain(std::iter::repeat(1))).map(|(p, a)| (p, Action::from_code(a))).collect();
        self.sim.add_commit(ts, author, &changes);
    }

    /// The canvas's size in device pixels, and the device pixel ratio.
    pub fn resize(&mut self, width: u32, height: u32, dpr: f32) {
        self.dpr = dpr.max(0.5);
        let (w, h) = (width.max(1), height.max(1));
        // (the layout stretches to the view's shape)
        self.sim.set_aspect(w as f32 / h as f32);
        if (w, h) != (self.gpu.config.width, self.gpu.config.height) {
            self.gpu.config.width = w;
            self.gpu.config.height = h;
            self.gpu.surface.configure(&self.gpu.device, &self.gpu.config);
        }
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.sim.playing = playing;
    }
    pub fn playing(&self) -> bool {
        self.sim.playing
    }
    /// Real seconds one day of history takes.
    pub fn set_seconds_per_day(&mut self, s: f64) {
        self.sim.seconds_per_day = s;
    }
    /// 3D mode on or off (the tree eases into its new shape).
    pub fn set_mode3d(&mut self, on: bool) {
        self.sim.set_mode3d(on);
    }
    pub fn mode3d(&self) -> bool {
        self.sim.mode3d()
    }
    /// 4D mode on or off: the 2D tree with its recent past trailing behind it into the distance.
    pub fn set_mode4d(&mut self, on: bool) {
        if on && !self.sim.mode4d() {
            if let Some(f) = self.gpu.feedback.as_mut() {
                f.empty = true;
            }
        }
        self.sim.set_mode4d(on);
    }
    pub fn mode4d(&self) -> bool {
        self.sim.mode4d()
    }
    /// Turns the 3D view by a drag of (dx, dy) CSS pixels.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        if self.sim.mode4d() {
            // (4D: the drag moves where the past recedes to, the opposite way: dragging right
            // swings the trail out to the left, as if turning the tree to look along it)
            let (w, h) = (self.gpu.config.width as f32 / self.dpr, self.gpu.config.height as f32 / self.dpr);
            self.vp = [(self.vp[0] - dx / w.max(1.0)).clamp(-0.5, 1.5), (self.vp[1] - dy / h.max(1.0)).clamp(-0.5, 1.5)];
            return;
        }
        self.sim.orbit(dx, dy);
    }
    /// Zooms the 3D view in (f > 1) or out.
    pub fn zoom_by(&mut self, f: f32) {
        self.sim.zoom_by(f);
    }

    /// Moves the clock forward to `ts`, playing the events on the way (see Sim::advance_to).
    pub fn advance_to(&mut self, ts: f64) {
        self.sim.advance_to(ts);
    }
    pub fn seek(&mut self, ts: f64) {
        self.sim.seek(ts);
    }
    pub fn time(&self) -> f64 {
        self.sim.time()
    }
    pub fn start(&self) -> f64 {
        self.sim.start()
    }
    pub fn end(&self) -> f64 {
        self.sim.end()
    }
    pub fn at_end(&self) -> bool {
        self.sim.at_end()
    }
    pub fn commit_count(&self) -> u32 {
        self.sim.commit_count() as u32
    }
    pub fn live_files(&self) -> u32 {
        self.sim.live_files() as u32
    }
    /// An author's colour in the picture, as CSS (`rgb(r g b)`).
    pub fn author_css(&self, name: &str) -> String {
        let c = gitjourney_core::journeyview::author_colour(name);
        format!("rgb({} {} {})", (c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8)
    }
    pub fn author_name(&self, i: u32) -> String {
        self.sim.author_name(i as usize).to_string()
    }
    /// Instances drawn in the last frame.
    pub fn instance_count(&self) -> u32 {
        self.scratch.len() as u32
    }

    /// device pixels per world unit, so the camera's extents fill the view
    fn ppw(&self) -> f32 {
        let cam = self.sim.camera();
        let (w, h) = (self.gpu.config.width as f32, self.gpu.config.height as f32);
        (w / (2.0 * cam[2])).min(h / (2.0 * cam[3]))
    }

    /// The authors on screen for their name labels: [index, x, y, opacity] each, x and y in CSS
    /// pixels from the canvas's top left.
    pub fn labels(&self) -> Vec<f32> {
        let cam = self.sim.camera();
        let ppw = self.ppw();
        let (w, h) = (self.gpu.config.width as f32, self.gpu.config.height as f32);
        let mut out = Vec::new();
        for (i, p, alpha) in self.sim.labels() {
            let x = ((p[0] - cam[0]) * ppw + w / 2.0) / self.dpr;
            let y = ((p[1] - cam[1]) * ppw + h / 2.0) / self.dpr;
            out.extend([i as f32, x, y, alpha]);
        }
        out
    }

    /// Advances `dt` real seconds and draws.
    pub fn frame(&mut self, dt: f32) -> Result<(), JsValue> {
        self.sim.step(dt);
        let (dots_from, dots_to) = self.sim.draw(&mut self.scratch);
        let (dots_from, tree) = (dots_from as u32, dots_to as u32);
        let cam = self.sim.camera();
        let u = Uniforms {
            center: [cam[0], cam[1]],
            ppw: self.ppw(),
            _pad0: 0.0,
            viewport: [self.gpu.config.width as f32, self.gpu.config.height as f32],
            _pad1: [0.0; 2],
        };
        let gpu = &mut self.gpu;
        gpu.queue.write_buffer(&gpu.uniforms, 0, bytes_of(&[u]));
        if self.scratch.len() > gpu.capacity {
            gpu.capacity = self.scratch.len().next_power_of_two();
            gpu.instances = instance_buffer(&gpu.device, gpu.capacity);
        }
        if !self.scratch.is_empty() {
            gpu.queue.write_buffer(&gpu.instances, 0, bytes_of(&self.scratch));
        }
        // (an outdated or lost surface is configured again and drawn to in the same frame,
        // rather than skipping it)
        let frame = match gpu.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                gpu.surface.configure(&gpu.device, &gpu.config);
                match gpu.surface.get_current_texture() {
                    Ok(f) => f,
                    Err(e) => {
                        *gpu.problem.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("the drawing surface was lost: {e}"));
                        return Ok(());
                    }
                }
            }
            Err(e) => return Err(js_err(e)),
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        if self.sim.mode4d() {
            // 4D: this frame = the last one receding (shrunk toward vp, faded) + the folder and file
            // dots now, drawn into the spare texture; then that copied to the screen and kept as the
            // last frame, and the whole live picture drawn over it on the screen (cables, dots
            // again so they sit on the cables, beams, authors): only the dots trail.
            // (shrink and fade per real second: the flow runs at the same speed at any frame rate)
            let dt = dt.clamp(0.0, 0.1);
            // (fast while bright, 9 per second, then a long see-through tail at 0.8; the least step
            // per frame tiny in 16-bit float, 1.5/255 in 8 bits)
            let floor = if gpu.fb_format == wgpu::TextureFormat::Rgba16Float { 0.0006 } else { 0.006 };
            let fu = FeedbackUniforms { vp: self.vp, scale: (-dt * 0.4).exp(), fade: (-dt * 9.0).exp(), tail: (-dt * 0.8).exp(), floor, _pad: [0.0; 2] };
            gpu.queue.write_buffer(&gpu.fb_uniforms, 0, bytes_of(&[fu]));
            let n = self.scratch.len() as u32;
            // (the textures, made at the view's size on first use; then the fields borrowed apart)
            gpu.feedback();
            let Gpu { pipeline, bind_group, instances, recede, copy, feedback, fb_shapes, .. } = &mut *gpu;
            let fb = feedback.as_mut().expect("made above");
            let (last, next) = (fb.last, 1 - fb.last);
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("4d"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &fb.views[next],
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.035, g: 0.04, b: 0.055, a: 1.0 }), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                if !fb.empty {
                    pass.set_pipeline(recede);
                    pass.set_bind_group(0, &fb.groups[last], &[]);
                    pass.draw(0..3, 0..1);
                }
                if tree > dots_from {
                    pass.set_pipeline(&*fb_shapes);
                    pass.set_bind_group(0, &*bind_group, &[]);
                    pass.set_vertex_buffer(0, instances.slice(..));
                    pass.draw(0..6, dots_from..tree.min(n));
                }
            }
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("4d to screen"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(copy);
                pass.set_bind_group(0, &fb.groups[next], &[]);
                pass.draw(0..3, 0..1);
                if n > 0 {
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &*bind_group, &[]);
                    pass.set_vertex_buffer(0, instances.slice(..));
                    pass.draw(0..6, 0..n);
                }
            }
            fb.last = next;
            fb.empty = false;
            gpu.queue.submit(Some(encoder.finish()));
            frame.present();
            return Ok(());
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.035, g: 0.04, b: 0.055, a: 1.0 }), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            if !self.scratch.is_empty() {
                pass.set_pipeline(&gpu.pipeline);
                pass.set_bind_group(0, &gpu.bind_group, &[]);
                pass.set_vertex_buffer(0, gpu.instances.slice(..));
                pass.draw(0..6, 0..self.scratch.len() as u32);
            }
        }
        gpu.queue.submit(Some(encoder.finish()));
        frame.present();
        Ok(())
    }
}
