// History playback: a Gource-style animation of which files each commit touched, simulated in
// Rust (core/src/gource.rs) and drawn with wgpu (viz/), both loaded only when someone opens it.
//
// Data: GitHub lists commits 100 at a time (cheap: the whole range is known up front), but which
// files a commit touched needs one request per commit (/commits/{sha}). So files load on demand,
// always as one run from the oldest commit (the picture at any moment is everything before it):
// - while playing, just ahead of the playhead (the next few seconds of playback);
// - when the playhead is moved past what has loaded, up to that point, then it jumps there;
// - while paused, nothing.
// A commit's files never change, so each one fetched is kept on this device (IndexedDB) and never
// asked for again, here or on a later visit.

const $ = (s) => document.querySelector(s);
const CONCURRENCY = 6;
/** real seconds of playback to have loaded ahead of the playhead, and at least this many commits */
const LOOKAHEAD_S = 6;
const MIN_AHEAD = 8;
const PENDING = Symbol('pending');

let deps = null; // { gh, fmt, hasToken, getRate }
let viz = null; // the wasm-bindgen module
let player = null;
let creating = null;
let repo = null;
let gen = 0; // bumped to drop a history (another repository, or a new load)
let raf = 0, last = 0, visible = true;
let frameMs = 0, spd = 1, autoSpeed = true;

// the history: plan[i] = { sha, ts, author, msg }, oldest first, from the commit list;
// got[i]: undefined (not asked), PENDING, the commit's files ({ ts, author, paths, actions }),
// or false (skipped)
let plan = [];
let got = [];
let fed = 0; // plan[0..fed) are in the player
let target = 0; // the loader works until plan[0..target) are in hand
let nextAsk = 0; // asks go in order: the first not yet asked
let inflight = 0;
let failed = null; // a rate-limit (or token) error: loading stops until the next play or move
let started = false;
let fromCache = 0, fromNet = 0;
// a playhead position past the loaded history: the player jumps there once it has loaded
let pendingSeek = null, pendWasPlaying = false;
let userPaused = false;
// the scrubber: pointer state, hover x, a seek waiting for the next frame, and (while dragging
// past the loaded history) where the drag is
const scrub = { down: false, wasPlaying: false, hoverX: null, pending: null, ghost: null };

export function initPlayback(d) {
  deps = d;
  $('#play-load').addEventListener('click', () => load(+$('#play-n').value));
  $('#play-n').addEventListener('change', showCost);
  $('#play-toggle').addEventListener('click', () => {
    if (!player) return;
    if (pendingSeek != null) cancelPending();
    else setUserPlaying(!player.playing());
  });
  $('#play-restart').addEventListener('click', () => {
    if (!player || !plan.length) return;
    seekTo(plan[0].ts - 1);
    setUserPlaying(true);
  });
  initScrubber();
  $('#play-speed').addEventListener('change', applySpeed);
  new ResizeObserver(resize).observe($('#play-stage'));
  new IntersectionObserver((es) => { visible = es[0].isIntersecting; if (visible) tick(); }).observe($('#play-stage'));
}

function clearHistory() {
  gen++;
  plan = [];
  got = [];
  fed = target = nextAsk = inflight = 0;
  failed = null;
  started = false;
  fromCache = fromNet = 0;
  pendingSeek = null;
  userPaused = false;
  scrub.ghost = scrub.pending = null;
  if (player) player.reset();
}

/** A new repository is shown: drop the old playback and offer this one's. */
export function resetPlayback(newRepo) {
  clearHistory();
  repo = newRepo;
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
  const opts = deps.hasToken() ? [100, 250, 500, 1000, 2000, 5000] : [50, 100, 200];
  sel.innerHTML = '';
  for (const n of opts) {
    const o = document.createElement('option');
    o.value = n;
    o.textContent = `latest ${deps.fmt.format(n)} commits`;
    sel.append(o);
  }
  sel.value = opts.includes(prev) ? prev : deps.hasToken() ? 1000 : 100;
  showCost();
}

function showCost() {
  const n = +$('#play-n').value;
  const rate = deps.getRate();
  let text = `${deps.fmt.format(Math.ceil(n / 100))} requests to list them; each commit’s files then load as the playhead reaches them (1 request each, kept on this device)`;
  if (rate) text += `. You have ${deps.fmt.format(rate.rem)} left this hour`;
  text += deps.hasToken() ? '.' : '. Add a token above for 5,000 an hour.';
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

// ------------------------------------------------------------ the device cache (IndexedDB)

const memo = new Map();
let dbOpen = null;
function db() {
  if (!dbOpen) {
    dbOpen = new Promise((resolve) => {
      try {
        const r = indexedDB.open('gh-tracker-playback', 1);
        r.onupgradeneeded = () => r.result.createObjectStore('commits');
        r.onsuccess = () => resolve(r.result);
        r.onerror = () => resolve(null);
        r.onblocked = () => resolve(null);
      } catch {
        resolve(null);
      }
    });
  }
  return dbOpen;
}
async function cacheGet(key) {
  if (memo.has(key)) return memo.get(key);
  const d = await db();
  if (!d) return undefined;
  return new Promise((resolve) => {
    try {
      const q = d.transaction('commits').objectStore('commits').get(key);
      q.onsuccess = () => { if (q.result) memo.set(key, q.result); resolve(q.result); };
      q.onerror = () => resolve(undefined);
    } catch {
      resolve(undefined);
    }
  });
}
async function cachePut(key, value) {
  memo.set(key, value);
  const d = await db();
  if (!d) return;
  try { d.transaction('commits', 'readwrite').objectStore('commits').put(value, key); } catch {}
}

function statusOf(file) {
  switch (file.status) {
    case 'added': return 0;
    case 'removed': return 2;
    default: return 1;
  }
}

/** A commit's API answer → what the player needs (renames are a removal and an addition). */
function strip(c) {
  const when = Date.parse(c.commit?.author?.date ?? c.commit?.committer?.date ?? '');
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
  return { ts: Number.isNaN(when) ? null : when / 1000, author, paths: paths.join('\n'), actions };
}

/** A commit's files: from this device if it has them, else one request. */
async function commitFiles(sha) {
  const key = `${repo}@${sha}`;
  const hit = await cacheGet(key);
  if (hit) { fromCache++; return hit; }
  const r = await deps.gh(`/repos/${repo}/commits/${sha}`, { cache: false });
  const d = strip(r.data);
  fromNet++;
  cachePut(key, d);
  return d;
}

// ------------------------------------------------------------ the loader

/** commits at or before `ts` */
function countUpTo(ts) {
  let lo = 0, hi = plan.length;
  while (lo < hi) { const mid = (lo + hi) >> 1; if (plan[mid].ts <= ts) lo = mid + 1; else hi = mid; }
  return lo;
}

/** Asks for the next commits below the target, a few at a time. */
function pump() {
  const my = gen;
  while (!failed && inflight < CONCURRENCY && nextAsk < target) {
    const i = nextAsk++;
    got[i] = PENDING;
    inflight++;
    commitFiles(plan[i].sha).then(
      (d) => { if (my === gen) got[i] = d; },
      (e) => {
        if (my !== gen) return;
        if (/rate limit|refused|token|limit/i.test(e.message)) {
          // (asked again later: the next play or move retries from here)
          failed = e;
          got[i] = undefined;
          nextAsk = Math.min(nextAsk, i);
        } else {
          got[i] = false; // (skipped)
        }
      },
    ).finally(() => {
      if (my !== gen) return;
      inflight--;
      flush();
      pump();
      showProgress();
    });
  }
}

/** Feeds the player the commits that have arrived, in order. */
function flush() {
  while (fed < plan.length && got[fed] !== undefined && got[fed] !== PENDING) {
    const d = got[fed];
    if (d && d.paths) player.add_commit(d.ts ?? plan[fed].ts, d.author, d.paths, Uint8Array.from(d.actions));
    got[fed] = null;
    fed++;
  }
  if (!started && player.commit_count() > 0) {
    started = true;
    applySpeed();
    player.seek(plan[0].ts - 1);
    player.set_playing(!userPaused && pendingSeek == null);
    syncToggle();
    tick();
  }
  if (pendingSeek != null && fed >= countUpTo(pendingSeek)) {
    const ts = pendingSeek;
    pendingSeek = null;
    if (started) {
      player.seek(ts);
      player.set_playing(pendWasPlaying && !userPaused);
    }
    syncToggle();
    drawScrub();
  }
  if (failed) {
    $('#play-msg').textContent = `Loading stopped at ${deps.fmt.format(fed)} commits: ${failed.message}`;
    if (pendingSeek != null) cancelPending();
  }
}

/** Raises the target (and starts loading); `explicit` (a move by the user) also clears a stop. */
function want(n, explicit = false) {
  if (explicit) { failed = null; $('#play-msg').textContent = ''; }
  n = Math.min(n, plan.length);
  if (n > target) target = n;
  pump();
  showProgress();
}

function cancelPending() {
  pendingSeek = null;
  target = Math.max(fed, Math.min(target, nextAsk));
  syncToggle();
  showProgress();
  drawScrub();
}

async function load(n) {
  clearHistory();
  const my = gen;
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
  autoSpeed = $('#play-speed').value === 'auto';
  $('#play-intro').hidden = true;
  $('#play-stage').hidden = false;
  $('#play-controls').hidden = false;
  $('#play-scrub-wrap').hidden = false;
  resize();
  showLoading(`Listing the latest ${deps.fmt.format(n)} commits…`);

  // the commits, newest first, 100 a page: the whole range, before any files load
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
  plan = list
    .slice(0, n)
    .map((c) => ({
      sha: c.sha,
      ts: Date.parse(c.commit?.author?.date ?? c.commit?.committer?.date ?? '') / 1000,
      author: c.author?.login ?? c.commit?.author?.name ?? 'unknown',
      msg: (c.commit?.message ?? '').split('\n')[0],
    }))
    .filter((c) => !Number.isNaN(c.ts))
    .sort((a, b) => a.ts - b.ts);
  got = new Array(plan.length);
  if (!plan.length) { stopWith(new Error('This repository has no commits.')); return; }
  applySpeed();
  drawScrub();
  tick();
  // the first few, to start playing
  want(MIN_AHEAD);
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

function showProgress() {
  if (!plan.length) return;
  const f = deps.fmt.format;
  if (pendingSeek != null) {
    const need = countUpTo(pendingSeek);
    showLoading(`Loading history up to ${fmtPlayhead(pendingSeek)}: ${f(fed)} of ${f(need)} commits`);
  } else if (player && player.playing() && player.at_end() && fed < plan.length && !failed) {
    showLoading(`Loading ahead… ${f(fed)} of ${f(plan.length)} commits`);
  } else if (fed === 0 && !failed) {
    showLoading('Loading the first commits…');
  } else {
    showLoading('');
  }
}

// ------------------------------------------------------------ playing

function setUserPlaying(play) {
  if (!player) return;
  userPaused = !play;
  if (play) {
    failed = null;
    $('#play-msg').textContent = '';
  } else {
    // paused: nothing more is asked for (what is already on its way still lands)
    target = Math.max(fed, Math.min(target, nextAsk));
  }
  player.set_playing(play && pendingSeek == null);
  syncToggle();
  showProgress();
  tick();
}

function syncToggle() {
  const t = $('#play-toggle');
  if (pendingSeek != null) {
    t.textContent = 'Cancel loading';
    t.setAttribute('aria-pressed', 'false');
    return;
  }
  const playing = player?.playing();
  t.textContent = playing ? 'Pause' : 'Play';
  t.setAttribute('aria-pressed', String(!!playing));
}

/** Seconds per day: the chosen one, or (auto) the whole range in about a minute. */
function applySpeed() {
  if (!player) return;
  const v = $('#play-speed').value;
  autoSpeed = v === 'auto';
  spd = +v;
  if (autoSpeed) {
    const days = Math.max(planSpan() / 86400, 1);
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
    if (scrub.pending != null) {
      player.seek(scrub.pending);
      scrub.pending = null;
    }
    // playing: keep the next few seconds loaded (the only loading that happens on its own)
    if (started && player.playing() && !userPaused && !scrub.down && pendingSeek == null && !failed) {
      const horizon = player.time() + LOOKAHEAD_S * (86400 / Math.max(spd, 1e-3));
      // (counted from the playhead, not from what has loaded, or it would run ahead of itself)
      const n = Math.max(countUpTo(horizon), countUpTo(player.time()) + MIN_AHEAD);
      if (n > target) want(n);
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
    showProgress();
    $('#play-date').textContent = fmtPlayhead(pendingSeek ?? player.time());
    $('#play-stats').textContent =
      `${deps.fmt.format(fed)} of ${deps.fmt.format(plan.length)} commits loaded (${deps.fmt.format(fromCache)} from this device) · ` +
      `${deps.fmt.format(player.live_files())} files · ${deps.fmt.format(player.instance_count())} shapes · ${frameMs.toFixed(1)} ms/frame`;
    if (player.at_end() && fed >= plan.length && player.playing() && !scrub.down) {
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
/** the time of the last commit in the player (-Infinity: none yet) */
function loadedEnd() {
  return fed > 0 ? plan[fed - 1].ts : -Infinity;
}
/** the plan's commit nearest `ts` */
function nearestCommit(ts) {
  let lo = 0, hi = plan.length - 1;
  while (lo < hi) { const mid = (lo + hi) >> 1; if (plan[mid].ts < ts) lo = mid + 1; else hi = mid; }
  if (lo > 0 && Math.abs(plan[lo - 1].ts - ts) <= Math.abs(plan[lo].ts - ts)) lo--;
  return plan[lo];
}

/** Moves the playhead to `ts`, anywhere in the range.
 * - Within the loaded history: at once, or (`coalesce`, while dragging) at the next frame, so a
 *   fast drag replays the history once a frame rather than once a pointer event.
 * - Past it: the history loads up to `ts` (cached commits cost nothing), then the playhead jumps
 *   there and plays on if it was playing (`wasPlaying`). A drag only marks the spot; the load
 *   starts when it is let go. */
function seekTo(ts, coalesce = false, wasPlaying = null) {
  if (!player || !plan.length) return;
  ts = Math.min(Math.max(ts, plan[0].ts - 1), plan[plan.length - 1].ts);
  const need = countUpTo(ts);
  if (need <= fed) {
    scrub.ghost = null;
    if (pendingSeek != null) { pendingSeek = null; syncToggle(); }
    // (an earlier far move stops loading; playing asks for its few seconds ahead again)
    target = Math.max(fed, Math.min(target, nextAsk));
    if (!started) return;
    if (coalesce) { scrub.pending = ts; tick(); return; }
    scrub.pending = null;
    player.seek(ts);
    drawScrub();
    $('#play-date').textContent = fmtPlayhead(player.time());
    return;
  }
  if (coalesce) { scrub.ghost = ts; drawScrub(); return; }
  scrub.ghost = null;
  if (pendingSeek == null) pendWasPlaying = wasPlaying ?? (player.playing() && !userPaused);
  pendingSeek = ts;
  player.set_playing(false);
  target = Math.max(fed, Math.min(target, nextAsk));
  want(need, true);
  syncToggle();
  drawScrub();
  tick();
}

function initScrubber() {
  const c = $('#play-scrub');
  const xIn = (e) => e.clientX - c.getBoundingClientRect().left;
  c.addEventListener('pointerdown', (e) => {
    if (!player || !plan.length) return;
    c.setPointerCapture(e.pointerId);
    scrub.down = true;
    scrub.wasPlaying = pendingSeek != null ? pendWasPlaying : player.playing() && !userPaused;
    player.set_playing(false);
    seekTo(tsAt(xIn(e), c.clientWidth), true);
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
    if (scrub.ghost != null) {
      // let go past the loaded history: load up to there
      const g = scrub.ghost;
      seekTo(g, false, scrub.wasPlaying);
    } else if (scrub.wasPlaying && pendingSeek == null && !userPaused && player) {
      if (scrub.pending != null) { player.seek(scrub.pending); scrub.pending = null; }
      if (!(player.at_end() && fed >= plan.length)) player.set_playing(true);
    }
    syncToggle();
    showTip();
  };
  c.addEventListener('pointerup', release);
  c.addEventListener('pointercancel', release);
  c.addEventListener('pointerleave', () => { scrub.hoverX = null; showTip(); if (!raf) drawScrub(); });
  c.addEventListener('keydown', (e) => {
    if (!player || !plan.length) return;
    const span = planSpan();
    const stepBy = (f) => seekTo((scrub.pending ?? pendingSeek ?? player.time()) + f * span);
    switch (e.key) {
      case 'ArrowRight': stepBy(e.shiftKey ? 0.1 : 0.01); break;
      case 'ArrowLeft': stepBy(e.shiftKey ? -0.1 : -0.01); break;
      case 'Home': seekTo(plan[0].ts - 1); break;
      // (End: the end of what has loaded; further is a click or a drag away)
      case 'End': if (fed) seekTo(loadedEnd()); break;
      case ' ': if (pendingSeek != null) cancelPending(); else setUserPlaying(!player.playing()); break;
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
  const more = countUpTo(ts) - fed;
  tip.innerHTML = '<b></b> <span class="muted"></span><span class="msg"></span>';
  tip.querySelector('b').textContent = fmtDateTime(scrub.down && scrub.ghost == null && player ? player.time() : ts);
  const note = more > 0 ? ` · ${scrub.down ? 'let go' : 'click'} to load ${deps.fmt.format(more)} more commit${more === 1 ? '' : 's'} up to here` : '';
  tip.querySelector('.muted').textContent = near ? `· ${near.author}${note}` : note;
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
  const doneTo = loadedEnd();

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
    const isLoaded = binEnd <= doneTo + (t1 - t0) / nb;
    ctx.globalAlpha = isLoaded ? 0.75 : 0.25;
    ctx.fillStyle = isLoaded ? accent : muted;
    ctx.fillRect(SCRUB_PAD + i * bw, base - bh, Math.max(1, bw - 1), bh);
  }
  ctx.globalAlpha = 1;
  // the loaded part of the range, as a rail under the bars
  ctx.fillStyle = line;
  ctx.fillRect(SCRUB_PAD, base + 1, w - 2 * SCRUB_PAD, 3);
  if (doneTo > -Infinity) {
    ctx.fillStyle = accent;
    ctx.fillRect(SCRUB_PAD, base + 1, Math.max(0, xOf(doneTo, w) - SCRUB_PAD), 3);
  }
  // what is on its way: the rail from the loaded end to the target, faint
  if (target > fed && target > 0) {
    const from = doneTo > -Infinity ? xOf(doneTo, w) : SCRUB_PAD;
    ctx.globalAlpha = 0.4;
    ctx.fillStyle = accent;
    ctx.fillRect(from, base + 1, Math.max(2, xOf(plan[target - 1].ts, w) - from), 3);
    ctx.globalAlpha = 1;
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
  // where the playhead is going (past the loaded history): a hollow marker
  const ghost = scrub.ghost ?? pendingSeek;
  if (ghost != null) {
    const gx = Math.round(xOf(ghost, w)) + 0.5;
    ctx.strokeStyle = accent;
    ctx.lineWidth = 2;
    ctx.setLineDash([3, 3]);
    ctx.beginPath();
    ctx.moveTo(gx, top + 6);
    ctx.lineTo(gx, base + 4);
    ctx.stroke();
    ctx.setLineDash([]);
    ctx.beginPath();
    ctx.arc(gx, top + 1, 6, 0, Math.PI * 2);
    ctx.fillStyle = grid;
    ctx.fill();
    ctx.stroke();
  }
  // the playhead
  if (player && started) {
    const now = player.time();
    const x = Math.round(xOf(now, w)) + 0.5;
    ctx.globalAlpha = ghost != null ? 0.45 : 1;
    ctx.fillStyle = fg;
    ctx.fillRect(x - 1, top - 2, 2, barsH + 6);
    ctx.beginPath();
    ctx.arc(x, top + 1, scrub.down ? 7 : 6, 0, Math.PI * 2);
    ctx.fillStyle = accent;
    ctx.fill();
    ctx.lineWidth = 2;
    ctx.strokeStyle = '#fff';
    ctx.stroke();
    ctx.globalAlpha = 1;
    c.setAttribute('aria-valuemin', String(Math.round(t0)));
    c.setAttribute('aria-valuemax', String(Math.round(t1)));
    c.setAttribute('aria-valuenow', String(Math.round(now)));
    c.setAttribute('aria-valuetext', fmtDateTime(now));
  }
}
