// gitJourney's page is Rust (web/src, built to www/web by ./build.sh): this only loads it and starts
// it. It wires the page, talks to GitHub, draws the chart and the panels, and drives the playback
// (playback.js), the fight (fighter.js) and the exports (board-export.js), which it imports itself.

import init, { start } from './web/gitjourney_web.js';

try {
  await init();
  start();
} catch (e) {
  const s = document.querySelector('#status');
  s.textContent = `Could not load the wasm (run ./build.sh, then ./serve.sh): ${e?.message ?? e}`;
  s.classList.add('error');
  console.error('gitJourney:', e);
}
