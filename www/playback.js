// History playback: a Gource-style animation of which files each commit touched, simulated in
// Rust (core/src/gource.rs) and drawn with wgpu (viz/), both loaded only when someone opens it.
//
// Data: GitHub lists commits 100 at a time, but which files a commit touched needs one request
// per commit (/commits/{sha}). So the playback covers the latest N commits; it starts as soon as
// the oldest few arrive and keeps going while the rest load.

const $ = (s) => document.querySelector(s);
const CONCURRENCY = 6;

let deps = null; // { gh, fmt, hasToken, getRate }
let viz = null; // the wasm-bindgen module
let player = null;
let creating = null;
let repo = null;
let gen = 0; // bumped to cancel a load (another repo, or a new load)
let raf = 0, last = 0, visible = true, dragging = false;
let loaded = 0, wanted = 0, autoSpeed = true;
let frameMs = 0;

export function initPlayback(d) {
  deps = d;
  $('#play-load').addEventListener('click', () => load(+$('#play-n').value));
  $('#play-n').addEventListener('change', showCost);
  $('#play-toggle').addEventListener('click', () => {
    if (!player) return;
    player.set_playing(!player.playing());
    syncToggle();
  });
  $('#play-restart').addEventListener('click', () => { if (player) { player.seek(player.start() - 1); player.set_playing(true); syncToggle(); } });
  const seek = $('#play-seek');
  seek.addEventListener('input', () => { dragging = true; if (player) player.seek(+seek.value); });
  seek.addEventListener('change', () => { dragging = false; });
  $('#play-speed').addEventListener('change', applySpeed);
  new ResizeObserver(resize).observe($('#play-stage'));
  new IntersectionObserver((es) => { visible = es[0].isIntersecting; if (visible) tick(); }).observe($('#play-stage'));
}

/** A new repository is shown: drop the old playback and offer this one's. */
export function resetPlayback(newRepo) {
  gen++;
  repo = newRepo;
  loaded = wanted = 0;
  if (player) player.reset();
  $('#play-stage').hidden = true;
  $('#play-controls').hidden = true;
  $('#play-intro').hidden = false;
  $('#play-load').disabled = false;
  $('#play-msg').textContent = '';
  fillCounts();
}

function fillCounts() {
  const sel = $('#play-n');
  const prev = +sel.value;
  const opts = deps.hasToken() ? [100, 250, 500, 1000, 2000] : [10, 20, 40];
  sel.innerHTML = '';
  for (const n of opts) {
    const o = document.createElement('option');
    o.value = n;
    o.textContent = `latest ${deps.fmt.format(n)} commits`;
    sel.append(o);
  }
  sel.value = opts.includes(prev) ? prev : deps.hasToken() ? 500 : 20;
  showCost();
}

function showCost() {
  const n = +$('#play-n').value;
  const cost = n + Math.ceil(n / 100);
  const rate = deps.getRate();
  let text = `${deps.fmt.format(cost)} API requests`;
  if (rate) text += ` (you have ${deps.fmt.format(rate.rem)} left this hour)`;
  if (!deps.hasToken()) text += '. Add a token above for up to 2,000 commits.';
  $('#play-cost').textContent = text;
}

/** Status of the tracker changed (a token was added or removed). */
let hadToken = null;
export function playbackTokenChanged() {
  if (!deps) return;
  // (called on every API response: rebuild the choices only when the token came or went)
  if (deps.hasToken() !== hadToken) { hadToken = deps.hasToken(); fillCounts(); } else showCost();
}

async function ensurePlayer() {
  if (player) return player;
  if (!creating) {
    creating = (async () => {
      viz = await import('./viz/webapp_viz.js');
      await viz.default();
      const canvas = $('#play-canvas');
      sizeCanvas();
      const p = await viz.create_player(canvas);
      $('#play-backend').textContent = `Drawn with wgpu on ${p.backend()}`;
      return p;
    })();
  }
  try {
    player = await creating;
  } catch (e) {
    creating = null;
    throw e;
  }
  resize();
  return player;
}

function sizeCanvas() {
  const stage = $('#play-stage');
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const w = Math.max(1, Math.round(stage.clientWidth * dpr)), h = Math.max(1, Math.round(stage.clientHeight * dpr));
  for (const c of [$('#play-canvas'), $('#play-labels')]) {
    c.width = w;
    c.height = h;
  }
  return { w, h, dpr };
}

function resize() {
  if (!player || $('#play-stage').hidden) return;
  const { w, h, dpr } = sizeCanvas();
  player.resize(w, h, dpr);
}

function statusOf(file) {
  switch (file.status) {
    case 'added': return 0;
    case 'removed': return 2;
    default: return 1;
  }
}

/** One commit's detail → the player (renames are a removal and an addition). */
function feed(c) {
  const when = Date.parse(c.commit?.author?.date ?? c.commit?.committer?.date ?? '');
  if (Number.isNaN(when)) return;
  const author = c.author?.login ?? c.commit?.author?.name ?? 'unknown';
  const paths = [], actions = [];
  for (const f of c.files ?? []) {
    if (f.status === 'renamed' && f.previous_filename) {
      paths.push(f.previous_filename); actions.push(2);
      paths.push(f.filename); actions.push(0);
    } else {
      paths.push(f.filename); actions.push(statusOf(f));
    }
  }
  if (!paths.length) return;
  player.add_commit(when / 1000, author, paths.join('\n'), Uint8Array.from(actions));
}

async function load(n) {
  const my = ++gen;
  const msg = $('#play-msg');
  msg.textContent = '';
  $('#play-load').disabled = true;
  try {
    msg.textContent = 'Starting the GPU renderer…';
    await ensurePlayer();
  } catch (e) {
    msg.textContent = `The playback needs WebGPU or WebGL2, which this browser could not give: ${e?.message ?? e}`;
    $('#play-load').disabled = false;
    return;
  }
  if (my !== gen) return;
  msg.textContent = '';
  player.reset();
  loaded = 0;
  wanted = n;
  autoSpeed = $('#play-speed').value === 'auto';
  $('#play-intro').hidden = true;
  $('#play-stage').hidden = false;
  $('#play-controls').hidden = false;
  resize();
  showLoading(`Listing the latest ${deps.fmt.format(n)} commits…`);

  // 1. the commits, newest first, 100 a page
  const list = [];
  try {
    for (let page = 1; list.length < n; page++) {
      const r = await deps.gh(`/repos/${repo}/commits?per_page=100&page=${page}`, { cache: false });
      if (my !== gen) return;
      const items = Array.isArray(r.data) ? r.data : [];
      list.push(...items);
      if (items.length < 100) break;
    }
  } catch (e) {
    if (my === gen) stopWith(e);
    return;
  }
  const shas = list.slice(0, n).map((c) => c.sha).reverse(); // oldest first
  wanted = shas.length;
  if (!shas.length) { stopWith(new Error('This repository has no commits.')); return; }

  // 2. each commit's files, a few at a time, fed to the player in order
  const results = new Array(shas.length);
  let next = 0, fed = 0, failed = null, started = false;
  const flush = () => {
    while (fed < results.length && results[fed] !== undefined) {
      if (results[fed]) feed(results[fed]);
      results[fed] = null;
      fed++;
      loaded = fed;
    }
    if (!started && loaded > 0 && player.commit_count() > 0) {
      started = true;
      player.seek(player.start() - 1);
      player.set_playing(true);
      syncToggle();
      tick();
    }
  };
  const worker = async () => {
    while (next < shas.length && !failed && my === gen) {
      const i = next++;
      try {
        const r = await deps.gh(`/repos/${repo}/commits/${shas[i]}`, { cache: false });
        results[i] = r.data;
      } catch (e) {
        if (/rate limit|refused|token/i.test(e.message)) failed = e;
        results[i] = false; // (skipped)
      }
      if (my !== gen) return;
      flush();
      showLoading(`Loaded ${deps.fmt.format(loaded)} of ${deps.fmt.format(wanted)} commits`);
    }
  };
  await Promise.all(Array.from({ length: CONCURRENCY }, worker));
  if (my !== gen) return;
  flush();
  if (failed) {
    showLoading('');
    $('#play-msg').textContent = `Stopped after ${deps.fmt.format(loaded)} commits: ${failed.message}`;
  } else {
    showLoading('');
  }
  if (!started) stopWith(new Error('None of these commits changed files.'));
  applySpeed();
}

function stopWith(e) {
  $('#play-msg').textContent = e.message || String(e);
  showLoading('');
  $('#play-load').disabled = false;
  if (!player || player.commit_count() === 0) {
    $('#play-stage').hidden = true;
    $('#play-controls').hidden = true;
    $('#play-intro').hidden = false;
  }
}

function showLoading(text) {
  $('#play-loading').textContent = text;
  $('#play-loading').hidden = !text;
}

function syncToggle() {
  const playing = player?.playing();
  $('#play-toggle').textContent = playing ? 'Pause' : 'Play';
  $('#play-toggle').setAttribute('aria-pressed', String(!!playing));
}

/** Seconds per day: the chosen one, or (auto) the loaded span in about a minute. */
function applySpeed() {
  if (!player) return;
  const v = $('#play-speed').value;
  autoSpeed = v === 'auto';
  let spd = +v;
  if (autoSpeed) {
    const days = Math.max((player.end() - player.start()) / 86400, 1);
    spd = Math.min(Math.max(60 / days, 0.02), 8);
  }
  player.set_seconds_per_day(spd);
}

const fmtDate = (ts) => new Date(ts * 1000).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });

function tick() {
  if (raf || !player || !visible || $('#play-stage').hidden) return;
  last = performance.now();
  const loop = (now) => {
    raf = 0;
    if (!player || !visible || $('#play-stage').hidden) return;
    const dt = Math.min((now - last) / 1000, 0.1);
    last = now;
    if (autoSpeed && wanted && loaded < wanted) applySpeed();
    const t0 = performance.now();
    try {
      player.frame(dt);
    } catch (e) {
      $('#play-msg').textContent = `Rendering stopped: ${e?.message ?? e}`;
      return;
    }
    frameMs = frameMs * 0.9 + (performance.now() - t0) * 0.1;
    drawLabels();
    const seek = $('#play-seek');
    seek.min = player.start();
    seek.max = Math.max(player.end(), player.start() + 1);
    if (!dragging) seek.value = player.time();
    $('#play-date').textContent = fmtDate(player.time());
    $('#play-stats').textContent =
      `${deps.fmt.format(player.commit_count())} commits · ${deps.fmt.format(player.live_files())} files · ` +
      `${deps.fmt.format(player.instance_count())} shapes · ${frameMs.toFixed(1)} ms/frame`;
    if (player.at_end() && loaded >= wanted && player.playing()) {
      player.set_playing(false);
      syncToggle();
    }
    raf = requestAnimationFrame(loop);
  };
  raf = requestAnimationFrame(loop);
}

function drawLabels() {
  const c = $('#play-labels');
  const ctx = c.getContext('2d');
  const dpr = c.width / Math.max(c.clientWidth, 1);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, c.width, c.height);
  ctx.font = '600 12px system-ui, sans-serif';
  ctx.textBaseline = 'middle';
  const v = player.labels();
  for (let i = 0; i < v.length; i += 4) {
    const name = player.author_name(v[i]);
    ctx.globalAlpha = v[i + 3];
    ctx.fillStyle = 'rgba(0,0,0,0.55)';
    const w = ctx.measureText(name).width;
    ctx.fillRect(v[i + 1] + 9, v[i + 2] - 8, w + 8, 16);
    ctx.fillStyle = '#fff';
    ctx.fillText(name, v[i + 1] + 13, v[i + 2]);
  }
  ctx.globalAlpha = 1;
}
