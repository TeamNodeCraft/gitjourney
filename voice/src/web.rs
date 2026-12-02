//! The page's handle on the announcer (in a worker, www/voice-worker.js): made from the model's and
//! the voice's bytes, its generator on the GPU where there's WebGPU; it says a line as a promise of
//! samples.

use crate::announcer;
use crate::gpu::{Gpu, GpuGen};
use crate::kokoro::Kokoro;
use std::rc::Rc;
use wasm_bindgen::prelude::*;

struct Inner {
    k: Kokoro,
    voice: Vec<f32>,
    gpu: Option<(Gpu, GpuGen)>,
}

#[wasm_bindgen]
pub struct Announcer {
    inner: Rc<Inner>,
}

#[wasm_bindgen]
impl Announcer {
    /// From the model's ONNX file and a voice's style file (Kokoro's .bin), each as bytes.
    pub async fn create(model: Vec<u8>, voice: Vec<u8>) -> Result<Announcer, JsValue> {
        let k = Kokoro::load(&model).map_err(|e| JsValue::from_str(&e))?;
        drop(model);
        let voice: Vec<f32> = voice.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let gpu = match Gpu::new().await {
            Ok(g) => {
                let gen = GpuGen::new(&g, &k);
                Some((g, gen))
            }
            Err(_) => None,
        };
        Ok(Announcer { inner: Rc::new(Inner { k, voice, gpu }) })
    }

    /// Whether the generator's on the GPU.
    pub fn gpu(&self) -> bool {
        self.inner.gpu.is_some()
    }

    /// The samples' rate.
    pub fn rate() -> u32 {
        announcer::RATE
    }

    /// `text`, said: a promise of a Float32Array of samples.
    pub fn say(&self, text: String) -> js_sys::Promise {
        let i = self.inner.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let a = match &i.gpu {
                Some((g, gen)) => announcer::say_gpu(&i.k, g, gen, &i.voice, &text).await,
                None => announcer::say(&i.k, &i.voice, &text),
            };
            Ok(js_sys::Float32Array::from(&a[..]).into())
        })
    }

    /// `text`, said all on the CPU even with a GPU: to check the two against each other.
    pub fn say_on_cpu(&self, text: String) -> js_sys::Float32Array {
        js_sys::Float32Array::from(&announcer::say(&self.inner.k, &self.inner.voice, &text)[..])
    }
}
