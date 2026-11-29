// Loads webapp_web.wasm and runs its filters on the canvas pixels, all in this tab.

const $ = (s) => document.querySelector(s);
const canvas = $('#canvas');
const ctx = canvas.getContext('2d', { willReadFrequently: true });
const status = $('#status');
const buttons = [...document.querySelectorAll('button')];
let wasm = null;
let original = null; // ImageData as loaded, for Reset

async function loadWasm() {
  const { instance } = await WebAssembly.instantiateStreaming(fetch('webapp_web.wasm'), {});
  return instance.exports;
}

// Copies the pixels into wasm memory, filters them there, copies them back.
function run(code, amount) {
  const img = ctx.getImageData(0, 0, canvas.width, canvas.height);
  const len = img.data.length;
  const ptr = wasm.alloc(len);
  // (a view made after alloc: alloc may grow memory, which detaches older views)
  new Uint8Array(wasm.memory.buffer, ptr, len).set(img.data);
  const t = performance.now();
  const rc = wasm.process(ptr, len, code, amount);
  const ms = performance.now() - t;
  if (rc === 0) img.data.set(new Uint8Array(wasm.memory.buffer, ptr, len));
  wasm.dealloc(ptr, len);
  if (rc !== 0) throw new Error(`unknown filter ${code}`);
  ctx.putImageData(img, 0, 0);
  status.textContent = `${canvas.width}×${canvas.height}: ${ms.toFixed(1)} ms in wasm`;
}

async function openFile(file) {
  if (!file || !file.type.startsWith('image/')) return;
  const bmp = await createImageBitmap(file);
  canvas.width = bmp.width;
  canvas.height = bmp.height;
  ctx.drawImage(bmp, 0, 0);
  original = ctx.getImageData(0, 0, canvas.width, canvas.height);
  canvas.hidden = false;
  $('#hint').hidden = true;
  buttons.forEach((b) => (b.disabled = false));
  status.textContent = `${file.name}: ${bmp.width}×${bmp.height}`;
}

for (const b of buttons) {
  b.addEventListener('click', () => {
    if (b.id === 'reset') {
      ctx.putImageData(original, 0, 0);
      status.textContent = 'Reset';
      return;
    }
    run(Number(b.dataset.op), Number(b.dataset.amount ?? 0));
  });
}
$('#file').addEventListener('change', (e) => openFile(e.target.files[0]));
const drop = $('#drop');
drop.addEventListener('dragover', (e) => { e.preventDefault(); drop.classList.add('over'); });
drop.addEventListener('dragleave', () => drop.classList.remove('over'));
drop.addEventListener('drop', (e) => {
  e.preventDefault();
  drop.classList.remove('over');
  openFile(e.dataTransfer.files[0]);
});

try {
  wasm = await loadWasm();
  status.textContent = 'Ready: open or drop an image';
} catch (e) {
  status.textContent = `Could not load the wasm (run ./build.sh, then ./serve.sh): ${e.message}`;
}
