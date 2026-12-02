// gitFighter's announcer, off the page's thread: Kokoro-82M (hexgrad, Apache-2.0) written in Rust
// (www/voice/, from voice/), its vocoder on the GPU where there's WebGPU; am_michael at 1.5×, excited. The model (int8 ONNX, about
// 90 MB) and the voice (am_michael) come from Hugging Face the first time and are kept in this
// browser's Cache Storage after. Asked for a line ({ text }), it answers with its samples.

import init, { Announcer } from './voice/gitjourney_voice.js';

const BASE = 'https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/resolve/main/';
const MODEL = `${BASE}onnx/model_quantized.onnx`;
const VOICE = `${BASE}voices/am_michael.bin`;

async function fetchKept(url) {
  let cache = null;
  try { cache = await caches.open('gitfighter-voice-1'); } catch { /* (no Cache Storage: fetched each time) */ }
  let r = cache ? await cache.match(url) : undefined;
  if (!r) {
    r = await fetch(url);
    if (!r.ok) throw new Error(`${url}: ${r.status}`);
    if (cache) await cache.put(url, r.clone()).catch(() => {});
  }
  return new Uint8Array(await r.arrayBuffer());
}

let announcer = null;
const ready = (async () => {
  await init();
  const [model, voice] = await Promise.all([fetchKept(MODEL), fetchKept(VOICE)]);
  announcer = await Announcer.create(model, voice);
  postMessage({ type: 'ready', gpu: announcer.gpu(), rate: Announcer.rate() });
})().catch((e) => postMessage({ type: 'error', message: String(e?.message ?? e) }));

// (one line at a time, in the order asked)
let queue = Promise.resolve();
onmessage = (e) => {
  const { text } = e.data;
  queue = queue.then(async () => {
    await ready;
    if (!announcer) return;
    try {
      const pcm = await announcer.say(text);
      postMessage({ type: 'said', text, pcm }, [pcm.buffer]);
    } catch (err) {
      postMessage({ type: 'failed', text, message: String(err?.message ?? err) });
    }
  });
};
