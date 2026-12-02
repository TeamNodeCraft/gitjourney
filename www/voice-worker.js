// gitFighter's announcer, off the page's thread: Kokoro-82M (hexgrad, Apache-2.0) written in Rust
// (www/voice/, from voice/), its vocoder on the GPU where there's WebGPU; am_fenrir at 1.25×, an excited sports presenter. The model (int8 ONNX, about
// 90 MB) and the voice (am_fenrir) come from Hugging Face the first time and are kept in this
// browser's Cache Storage after. Asked for a line ({ text }), it answers with its samples.

import init, { Announcer } from './voice/gitjourney_voice.js';

const BASE = 'https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/resolve/main/';
const MODEL = `${BASE}onnx/model_quantized.onnx`;
const VOICE = `${BASE}voices/am_fenrir.bin`;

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

// (each line said kept in this browser, its audio as 16-bit samples, keyed by the voice's settings
// and its words: a fight watched again, or rewound, says them at once; new settings, a new cache)
const SAID = 'gitfighter-said-fenrir-1.25-v4';
// (the lines kept by an older voice: let go)
try { for (const old of ['gitfighter-said-fenrir-1.25-v1', 'gitfighter-said-fenrir-1.25-v2', 'gitfighter-said-fenrir-1.25-v3']) caches.delete(old).catch(() => {}); } catch { /* (no Cache Storage) */ }
const keyOf = (text) => `https://gitfighter.invalid/said/${encodeURIComponent(text)}`;
let saidCache = null;
async function said() {
  if (saidCache === null) {
    try { saidCache = await caches.open(SAID); } catch { saidCache = false; }
  }
  return saidCache || null;
}
async function recall(text) {
  const c = await said();
  const r = c ? await c.match(keyOf(text)).catch(() => undefined) : undefined;
  if (!r) return null;
  const i16 = new Int16Array(await r.arrayBuffer());
  const f = new Float32Array(i16.length);
  for (let k = 0; k < i16.length; k++) f[k] = i16[k] / 32767;
  return f;
}
async function keep(text, pcm) {
  const c = await said();
  if (!c) return;
  const i16 = new Int16Array(pcm.length);
  for (let k = 0; k < pcm.length; k++) i16[k] = Math.max(-1, Math.min(1, pcm[k])) * 32767;
  await c.put(keyOf(text), new Response(i16.buffer, { headers: { 'content-type': 'application/octet-stream' } })).catch(() => {});
}

// (one line at a time, in the order asked; one wanted now goes ahead of those asked for ahead)
const queue = [];
let busy = false;
async function work() {
  if (busy) return;
  busy = true;
  // (lines already kept are answered at once, even before the model's loaded)
  for (let k = 0; k < queue.length; k++) {
    const pcm = await recall(queue[k]);
    if (pcm) {
      postMessage({ type: 'said', text: queue[k], pcm }, [pcm.buffer]);
      queue.splice(k, 1);
      k--;
    }
  }
  await ready;
  while (announcer && queue.length) {
    const text = queue.shift();
    try {
      let pcm = await recall(text);
      if (!pcm) {
        pcm = await announcer.say(text);
        await keep(text, pcm);
      }
      postMessage({ type: 'said', text, pcm }, [pcm.buffer]);
    } catch (err) {
      postMessage({ type: 'failed', text, message: String(err?.message ?? err) });
    }
  }
  busy = false;
}
onmessage = (e) => {
  const { text, urgent } = e.data;
  const at = queue.indexOf(text);
  if (at >= 0) queue.splice(at, 1);
  if (urgent) queue.unshift(text);
  else if (at < 0) queue.push(text);
  else queue.splice(at, 0, text);
  work();
};
