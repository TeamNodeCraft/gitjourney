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
let raf = 0, last = 0, visible = true;
// the commits the playback will cover, oldest first, from the commit list (before their files
// load): { ts, author, msg }; the scrubber draws their density over the whole range
let plan = [];
// the scrubber: pointer state, hover x, and a seek waiting for the next frame
const scrub = { down: false, wasPlaying: false, hoverX: null, pending: null };
// The user's pause holds the loader too: no new GitHub requests (and none of the visitor's token
// quota) while paused; requests already sent finish. Play releases it. (A drag on the scrubber
// pauses only the animation, not the loading.)
let userPaused = false;
let resumeWaiters = [];
function releaseWaiters() {
  for (const r of resumeWaiters.splice(0)) r();
}
/** Waits while the user has paused; false when this load was cancelled meanwhile. */
async function holdWhilePaused(my) {
  while (userPaused && my === gen) await new Promise((r) => resumeWaiters.push(r));
  return my === gen;
}
function setUserPlaying(play) {
  userPaused = !play;
  if (player) player.set_playing(play);
  syncToggle();
  if (play) releaseWaiters();
  showProgress();
}
function showProgress() {
  if (!wanted || loaded >= wanted) { if (!userPaused || loaded >= wanted) showLoading(''); return; }
  const of = `${deps.fmt.format(loaded)} of ${deps.fmt.format(wanted)} commits`;
  showLoading(userPaused ? `Paused: loaded ${of}. No requests while paused.` : `Loaded ${of}`);
}
let loaded = 0, wanted = 0, autoSpeed = true;
let frameMs = 0;

export function initPlayback(d) {
  deps = d;
  $('#play-load').addEventListener('click', () => load(+$('#play-n').value));
  $('#play-n').addEventListener('change', showCost);
  $('#play-toggle').addEventListener('click', () => {
    if (player) setUserPlaying(!player.playing());
  });
  $('#play-restart').addEventListener('click', () => { if (player) { player.seek(player.start() - 1); setUserPlaying(true); } });
  initScrubber();
  $('#play-speed').addEventListener('change', applySpeed);
  new ResizeObserver(resize).observe($('#play-stage'));
  new IntersectionObserver((es) => { visible = es[0].isIntersecting; if (visible) tick(); }).observe($('#play-stage'));
}

/** A new repository is shown: drop the old playback and offer this one's. */
export function resetPlayback(newRepo) {
  gen++;
  userPaused = false;
  releaseWaiters();
  repo = newRepo;
  loaded = wanted = 0;
  if (player) player.reset();
  plan = [];
  $('#play-stage').hidden = true;
  $('#play-controls').hidden = true;
  $('#play-scrub-wrap').hidden = true;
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
  userPaused = false;
  releaseWaiters();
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
  plan = [];
  $('#play-stage').hidden = false;
  $('#play-controls').hidden = false;
  $('#play-scrub-wrap').hidden = false;
  resize();
  showLoading(`Listing the latest ${deps.fmt.format(n)} commits…`);

  // 1. the commits, newest first, 100 a page
  const list = [];
  try {
    for (let page = 1; list.length < n; page++) {
      if (!(await holdWhilePaused(my))) return;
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
  const chosen = list.slice(0, n).reverse(); // oldest first
  const shas = chosen.map((c) => c.sha);
  plan = chosen
    .map((c) => ({
      ts: Date.parse(c.commit?.author?.date ?? c.commit?.committer?.date ?? '') / 1000,
      author: c.author?.login ?? c.commit?.author?.name ?? 'unknown',
      msg: (c.commit?.message ?? '').split('\n')[0],
    }))
    .filter((c) => !Number.isNaN(c.ts))
    .sort((a, b) => a.ts - b.ts);
  drawScrub();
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
      player.set_playing(!userPaused);
      syncToggle();
      tick();
    }
  };
  const worker = async () => {
    while (next < shas.length && !failed && my === gen) {
      if (!(await holdWhilePaused(my)) || next >= shas.length || failed) return;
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
      showProgress();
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
    $('#play-scrub-wrap').hidden = true;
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
const fmtDateTime = (ts) => new Date(ts * 1000).toLocaleString(undefined, { year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
/** the playhead's label: with the time of day when the history spans only a few days */
const fmtPlayhead = (ts) => (planSpan() < 4 * 86400 ? fmtDateTime(ts) : fmtDate(ts));

function tick() {
  if (raf || !player || !visible || $('#play-stage').hidden) return;
  last = performance.now();
  const loop = (now) => {
    raf = 0;
    if (!player || !visible || $('#play-stage').hidden) return;
    const dt = Math.min((now - last) / 1000, 0.1);
    last = now;
    if (autoSpeed && wanted && loaded < wanted) applySpeed();
    if (scrub.pending != null) {
      player.seek(scrub.pending);
      scrub.pending = null;
    }
    const t0 = performance.now();
    try {
      player.frame(dt);
    } catch (e) {
      $('#play-msg').textContent = `Rendering stopped: ${e?.message ?? e}`;
      return;
    }
    frameMs = frameMs * 0.9 + (performance.now() - t0) * 0.1;
    drawLabels();
    drawScrub();
    $('#play-date').textContent = fmtPlayhead(player.time());
    $('#play-stats').textContent =
      `${deps.fmt.format(player.commit_count())} commits · ${deps.fmt.format(player.live_files())} files · ` +
      `${deps.fmt.format(player.instance_count())} shapes · ${frameMs.toFixed(1)} ms/frame`;
    if (player.at_end() && loaded >= wanted && player.playing() && !scrub.down) {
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

// ------------------------------------------------------------ the scrubber

const SCRUB_PAD = 10;

function planRange() {
  if (!plan.length) return [0, 1];
  const t0 = plan[0].ts, t1 = plan[plan.length - 1].ts;
  return [t0, Math.max(t1, t0 + 60)];
}
function planSpan() {
  const [t0, t1] = planRange();
  return t1 - t0;
}
function xOf(ts, w) {
  const [t0, t1] = planRange();
  return SCRUB_PAD + ((ts - t0) / (t1 - t0)) * (w - 2 * SCRUB_PAD);
}
function tsAt(x, w) {
  const [t0, t1] = planRange();
  const f = Math.min(Math.max((x - SCRUB_PAD) / Math.max(w - 2 * SCRUB_PAD, 1), 0), 1);
  return t0 + f * (t1 - t0);
}
/** the playback can only go where its files have loaded */
function clampLoaded(ts) {
  if (!player || player.commit_count() === 0) return null;
  return Math.min(Math.max(ts, player.start() - 1), player.end());
}
/** the plan's commit nearest `ts` */
function nearestCommit(ts) {
  let lo = 0, hi = plan.length - 1;
  while (lo < hi) { const mid = (lo + hi) >> 1; if (plan[mid].ts < ts) lo = mid + 1; else hi = mid; }
  if (lo > 0 && Math.abs(plan[lo - 1].ts - ts) <= Math.abs(plan[lo].ts - ts)) lo--;
  return plan[lo];
}

/** Seeks: at once (a click, a key), or (`coalesce`, while dragging) at the next frame, so a fast
 * drag replays the history once a frame rather than once a pointer event. */
function seekTo(ts, coalesce = false) {
  const t = clampLoaded(ts);
  if (t == null) return;
  if (coalesce) {
    scrub.pending = t;
    tick();
    return;
  }
  scrub.pending = null;
  player.seek(t);
  drawScrub();
  $('#play-date').textContent = fmtPlayhead(player.time());
}

function initScrubber() {
  const c = $('#play-scrub');
  const xIn = (e) => e.clientX - c.getBoundingClientRect().left;
  c.addEventListener('pointerdown', (e) => {
    if (!player || !plan.length) return;
    c.setPointerCapture(e.pointerId);
    scrub.down = true;
    scrub.wasPlaying = player.playing();
    player.set_playing(false);
    seekTo(tsAt(xIn(e), c.clientWidth));
    e.preventDefault();
  });
  c.addEventListener('pointermove', (e) => {
    scrub.hoverX = xIn(e);
    if (scrub.down) seekTo(tsAt(scrub.hoverX, c.clientWidth), true);
    showTip();
    if (!raf) drawScrub();
  });
  const release = () => {
    if (!scrub.down) return;
    scrub.down = false;
    if (scrub.wasPlaying && player && !player.at_end()) player.set_playing(true);
    syncToggle();
  };
  c.addEventListener('pointerup', release);
  c.addEventListener('pointercancel', release);
  c.addEventListener('pointerleave', () => { scrub.hoverX = null; showTip(); if (!raf) drawScrub(); });
  c.addEventListener('keydown', (e) => {
    if (!player || !plan.length) return;
    const span = planSpan();
    const stepBy = (f) => seekTo((scrub.pending ?? player.time()) + f * span);
    switch (e.key) {
      case 'ArrowRight': stepBy(e.shiftKey ? 0.1 : 0.01); break;
      case 'ArrowLeft': stepBy(e.shiftKey ? -0.1 : -0.01); break;
      case 'Home': seekTo(player.start() - 1); break;
      case 'End': seekTo(player.end()); break;
      case ' ': setUserPlaying(!player.playing()); break;
      default: return;
    }
    e.preventDefault();
  });
  new ResizeObserver(() => drawScrub()).observe(c);
}

function showTip() {
  const tip = $('#play-tip');
  const c = $('#play-scrub');
  if (scrub.hoverX == null || !plan.length) { tip.hidden = true; return; }
  const ts = tsAt(scrub.hoverX, c.clientWidth);
  const near = nearestCommit(ts);
  const loadedEnd = player && player.commit_count() ? player.end() : -Infinity;
  tip.innerHTML = '<b></b> <span class="muted"></span><span class="msg"></span>';
  tip.querySelector('b').textContent = fmtDateTime(scrub.down && player ? player.time() : ts);
  tip.querySelector('.muted').textContent = near ? `· ${near.author}${near.ts > loadedEnd ? ' · not loaded yet' : ''}` : '';
  tip.querySelector('.msg').textContent = near ? near.msg : '';
  tip.hidden = false;
  const w = c.clientWidth, tw = tip.offsetWidth;
  tip.style.left = Math.min(Math.max(scrub.hoverX, tw / 2), w - tw / 2) + 'px';
}

/** Tick spacing (seconds) and label for the range: hours, days, weeks, months or years. */
function ticksFor(t0, t1, width) {
  const span = t1 - t0, H = 3600, D = 86400;
  const steps = [H, 3 * H, 6 * H, 12 * H, D, 2 * D, 7 * D, 14 * D, 30.44 * D, 91.3 * D, 365.25 * D, 2 * 365.25 * D, 5 * 365.25 * D];
  const step = steps.find((s) => (s / span) * width >= 78) ?? steps[steps.length - 1];
  const out = [];
  const d = new Date(t0 * 1000);
  let t;
  if (step < D) {
    const hours = step / H;
    t = new Date(d.getFullYear(), d.getMonth(), d.getDate(), Math.ceil((d.getHours() + d.getMinutes() / 60) / hours) * hours);
  } else if (step < 28 * D) {
    t = new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1);
  } else if (step < 365 * D) {
    t = new Date(d.getFullYear(), d.getMonth() + 1, 1);
  } else {
    t = new Date(d.getFullYear() + 1, 0, 1);
  }
  for (let guard = 0; t.getTime() / 1000 <= t1 && guard < 400; guard++) {
    const ts = t.getTime() / 1000;
    let label;
    if (step < D) label = t.getHours() === 0 ? t.toLocaleDateString(undefined, { month: 'short', day: 'numeric' }) : `${String(t.getHours()).padStart(2, '0')}:00`;
    else if (step < 28 * D) label = t.toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
    else if (step < 365 * D) label = t.getMonth() === 0 ? String(t.getFullYear()) : t.toLocaleDateString(undefined, { month: 'short' });
    else label = String(t.getFullYear());
    out.push({ ts, label });
    if (step < D) t = new Date(t.getTime() + step * 1000);
    else if (step < 28 * D) t = new Date(t.getFullYear(), t.getMonth(), t.getDate() + Math.round(step / D));
    else if (step < 365 * D) t = new Date(t.getFullYear(), t.getMonth() + Math.round(step / (30.44 * D)), 1);
    else t = new Date(t.getFullYear() + Math.round(step / (365.25 * D)), 0, 1);
  }
  return out;
}

function drawScrub() {
  const c = $('#play-scrub');
  if ($('#play-scrub-wrap').hidden) return;
  const w = c.clientWidth, h = c.clientHeight;
  if (!w || !h) return;
  const dpr = window.devicePixelRatio || 1;
  if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
    c.width = Math.round(w * dpr);
    c.height = Math.round(h * dpr);
  }
  const ctx = c.getContext('2d');
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const cs = getComputedStyle(document.documentElement);
  const v = (n) => cs.getPropertyValue(n).trim();
  const accent = v('--accent'), muted = v('--muted'), grid = v('--grid'), fg = v('--fg'), line = v('--line');
  ctx.fillStyle = grid;
  ctx.fillRect(0, 0, w, h - 18);
  if (!plan.length) {
    ctx.fillStyle = muted;
    ctx.font = '12px system-ui, sans-serif';
    ctx.textBaseline = 'middle';
    ctx.fillText('Listing commits…', SCRUB_PAD, (h - 18) / 2);
    return;
  }
  const [t0, t1] = planRange();
  const top = 6, barsH = h - 18 - top - 4, base = top + barsH;
  const loadedEnd = player && player.commit_count() ? player.end() : -Infinity;

  // commit density over the whole range: loaded bins bright, the rest dim
  const nb = Math.max(12, Math.floor((w - 2 * SCRUB_PAD) / 4));
  const bins = new Uint32Array(nb);
  for (const cm of plan) bins[Math.min(nb - 1, Math.floor(((cm.ts - t0) / (t1 - t0)) * nb))]++;
  let max = 1;
  for (const b of bins) max = Math.max(max, b);
  const bw = (w - 2 * SCRUB_PAD) / nb;
  for (let i = 0; i < nb; i++) {
    if (!bins[i]) continue;
    const bh = Math.max(2, Math.sqrt(bins[i] / max) * barsH);
    const binEnd = t0 + ((i + 1) / nb) * (t1 - t0);
    ctx.globalAlpha = binEnd <= loadedEnd + (t1 - t0) / nb ? 0.75 : 0.25;
    ctx.fillStyle = binEnd <= loadedEnd + (t1 - t0) / nb ? accent : muted;
    ctx.fillRect(SCRUB_PAD + i * bw, base - bh, Math.max(1, bw - 1), bh);
  }
  ctx.globalAlpha = 1;
  // the loaded part of the range, as a rail under the bars
  ctx.fillStyle = line;
  ctx.fillRect(SCRUB_PAD, base + 1, w - 2 * SCRUB_PAD, 3);
  if (loadedEnd > -Infinity) {
    ctx.fillStyle = accent;
    ctx.fillRect(SCRUB_PAD, base + 1, Math.max(0, xOf(loadedEnd, w) - SCRUB_PAD), 3);
  }

  // time ticks
  ctx.font = '10.5px system-ui, sans-serif';
  ctx.textBaseline = 'top';
  ctx.textAlign = 'center';
  ctx.fillStyle = muted;
  let lastX = -1e9;
  for (const tk of ticksFor(t0, t1, w - 2 * SCRUB_PAD)) {
    const x = xOf(tk.ts, w);
    if (x - lastX < 40 || x < SCRUB_PAD + 12 || x > w - SCRUB_PAD - 12) continue;
    ctx.fillRect(Math.round(x), base + 4, 1, 3);
    ctx.fillText(tk.label, x, h - 13);
    lastX = x;
  }

  // hover line
  if (scrub.hoverX != null && !scrub.down) {
    ctx.fillStyle = muted;
    ctx.globalAlpha = 0.6;
    ctx.fillRect(Math.round(scrub.hoverX), top, 1, barsH);
    ctx.globalAlpha = 1;
  }
  // the playhead
  if (player && player.commit_count()) {
    const now = player.time();
    const x = Math.round(xOf(now, w)) + 0.5;
    ctx.fillStyle = fg;
    ctx.fillRect(x - 1, top - 2, 2, barsH + 6);
    ctx.beginPath();
    ctx.arc(x, top + 1, scrub.down ? 7 : 6, 0, Math.PI * 2);
    ctx.fillStyle = accent;
    ctx.fill();
    ctx.lineWidth = 2;
    ctx.strokeStyle = '#fff';
    ctx.stroke();
    c.setAttribute('aria-valuemin', String(Math.round(t0)));
    c.setAttribute('aria-valuemax', String(Math.round(t1)));
    c.setAttribute('aria-valuenow', String(Math.round(now)));
    c.setAttribute('aria-valuetext', fmtDateTime(now));
  }
}
