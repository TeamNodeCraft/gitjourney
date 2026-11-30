// History playback: a Gource-style animation of which files each commit touched, simulated in
// Rust (core/src/journeyview.rs) and drawn with wgpu (viz/), both loaded only when someone opens it.
//
// It covers the repository's whole history (its default branch), all loaded lazily:
// - The commit list: GitHub's first answer says how many pages of 100 there are, and the oldest
//   page comes next, so 2 requests give the whole time range. Further pages are listed (pinned to
//   the head commit, so the pages stay put) only as the loading below needs them.
// - Each commit's files (1 request per commit): always as one run from the oldest commit (the
//   picture at any moment is everything before it), and only
//   - while playing: just ahead of the playhead (a few seconds of playback, at most MAX_AHEAD);
//   - when the playhead is moved past what has loaded: up to there, then it jumps there;
//   - while paused: never.
// A commit's files never change, so each one fetched is kept on this device (IndexedDB) and never
// asked for again, here or on a later visit. The density bars come from the tracker's weekly
// stats, so the whole range shows without listing it.

const $ = (s) => document.querySelector(s);
/** real seconds of playback to have loaded ahead of the playhead: at least MIN_AHEAD commits,
 * at most MAX_AHEAD (a buffer, so a slow request never stalls the picture) */
const LOOKAHEAD_S = 10;
const MIN_AHEAD = 16;
const MAX_AHEAD = 250;
/** the auto speed: commits a second, on average */
const AUTO_RATE = 10;
const PENDING = Symbol('pending');

let deps = null; // { gh, fmt, hasToken, getRate, weekly }
let viz = null; // the wasm-bindgen module
let player = null;
let creating = null;
let repo = null;
let local = null; // a local repository's history (localgit.js), when one is open: no GitHub at all
let gen = 0; // bumped to drop a history (another repository, or a new load)
let raf = 0, last = 0, visible = true;
let frameMs = 0, spd = 1, autoSpeed = true;

// the listing: the head commit it is pinned to, the next page to list (pages count from the
// newest; 0: all listed), the newest page kept from the first request, and the commit total
const listing = { head: null, nextPage: 0, total: 0, busy: false };
// the whole range (oldest and newest commit times), known after the first 2 requests
let range = null;
// the listed commits, oldest first: { sha, ts, k, author, msg } (k: ts, kept non-decreasing, for
// lookups); got[i]: undefined (not asked), PENDING, the commit's files, or false (skipped)
let plan = [];
let got = [];
let fed = 0; // plan[0..fed) are in the player
let nextAsk = 0; // asks go in order: the first not yet asked
let inflight = 0;
// what the loader works toward: every listed commit up to time `ts`, and at least `min` commits,
// but no more than `max` (the playing lookahead's cap)
let goal = { ts: -Infinity, min: 0, max: Infinity };
let failed = null; // a rate-limit (or token) error: loading stops until the next play or move
let started = false;
// a playhead position past the loaded history: while it loads the picture plays on toward it as
// fast as the commits arrive (catch-up), then stops there (or plays on if it was playing)
let pendingSeek = null, pendWasPlaying = false;
/** real seconds the catch-up takes to reach what has loaded, whatever the distance */
const CATCH_UP_S = 0.75;
let userPaused = false;
// the scrubber: pointer state, hover x, a seek waiting for the next frame, and (while dragging
// past the loaded history) where the drag is
const scrub = { down: false, wasPlaying: false, hoverX: null, pending: null, ghost: null };
// the strip's window on the history (null: all of it), set with the range bar under it
let view = null;
// every commit fed to the renderer, in order: replayed into a fresh one if the GPU is lost
let fedLog = [];
let recovering = false;

export function initPlayback(d) {
  deps = d;
  $('#play-load').addEventListener('click', () => load());
  $('#play-toggle').addEventListener('click', togglePlay);
  $('#play-live').addEventListener('click', () => { if (live) liveOptOut = true; setLive(!live); });
  $('#play-restart').addEventListener('click', () => {
    if (!player || !range) return;
    seekTo(range.t0 - 1);
    setUserPlaying(true);
  });
  initScrubber();
  initView3d();
  initLog();
  initLogResize();
  initNames();
  initFullscreen();
  initRecord();
  // (a resize may change the date's size (smaller on narrow pictures): it's measured afresh, then
  // the toolbar's fit)
  new ResizeObserver(() => { dateShape = ''; fitTools(); }).observe($('#play-stage'));
  syncToggle();
  $('#play-speed').addEventListener('change', applySpeed);
  new ResizeObserver(resize).observe($('#play-stage'));
  new IntersectionObserver((es) => { visible = es[0].isIntersecting; if (visible) tick(); }).observe($('#play-stage'));
}

function clearHistory() {
  gen++;
  Object.assign(listing, { head: null, nextPage: 0, total: 0, busy: false });
  chunks = [];
  fromCache = 0;
  cachedSeen = new Set();
  unansweredCount = 0;
  mapped = false;
  feedAt = -1;
  loadingChunks = 0;
  budget = Infinity; spent = skipped = slow = 0; overBudget = null;
  planIndex.clear();
  range = null;
  plan = [];
  got = [];
  fed = nextAsk = inflight = 0;
  goal = { ts: -Infinity, min: 0, max: Infinity };
  failed = null;
  started = false;
  pendingSeek = null;
  userPaused = false;
  scrub.ghost = scrub.pending = null;
  view = null;
  fedLog = [];
  stopRecording();
  setLive(false);
  knownShas = null;
  labelNames = [];
  labelWidths = [];
  resetLog();
  if (player) player.reset();
}

/** A new repository is shown: drop the old playback and offer this one's. */
export function resetPlayback(newRepo) {
  clearHistory();
  hideLoader(false);
  repo = newRepo;
  local = null;
  $('#play-stage').hidden = true;
  $('#play-controls').hidden = true;
  $('#play-scrub-wrap').hidden = true;
  $('#play-intro').hidden = false;
  $('#play-load').disabled = false;
  $('#play-msg').textContent = '';
  showCost();
}

/** A local repository's history (read on this computer): plays at once, nothing asked of GitHub. */
export function playLocal(name, commits) {
  resetPlayback(`${name} (local)`);
  local = commits;
  $('#play-cost').textContent = `${deps.fmt.format(commits.length)} commits, read from this computer: no requests to GitHub.`;
  load();
}

/** GitHub requests a whole history should take: a map step and a patch per 300 commits, and a few. */
const estimate = (commits) => Math.ceil(commits / 300) * 2 + 3;

async function showCost() {
  const rate = deps.getRate();
  const fmt = deps.fmt.format;
  // (the overview's weekly counts: about how many commits, before anything is asked)
  const w = deps.weekly?.();
  const about = w ? w.commits.reduce((n, c) => n + c, 0) : 0;
  const saved = repo ? await cacheGet(`map:${repo.toLowerCase()}`) : null;
  if (local) return;
  let text = saved
    ? 'Saved in this browser from an earlier visit: only the commits since then download (usually 1 or 2 requests)'
    : `The whole history downloads at once${about ? `: about ${fmt(estimate(about))} GitHub requests for its ~${fmt(about)} commits` : ': about 2 GitHub requests per 300 commits'} (with their files: a few MB per 300). It is then saved in this browser, so it won’t download again`;
  if (rate) text += `. You have ${fmt(rate.rem)} left this hour`;
  text += deps.hasToken() ? '.' : '. Add a token above for 5,000 an hour.';
  $('#play-cost').textContent = text;
}

/** Status of the tracker changed (a token was added or removed, or a request was made). */
export function playbackTokenChanged() {
  if (deps) showCost();
}

let vizReady = null;
/** The renderers' wasm (the playback's and gitFighter's), fetched and started once: two inits at
 *  the same moment would each start their own instance and break the other's callbacks. */
export function loadViz() {
  vizReady ??= (async () => {
    const m = await import('./viz/gitjourney_viz.js');
    await m.default();
    return m;
  })().catch((e) => { vizReady = null; throw e; });
  return vizReady;
}

async function ensurePlayer() {
  if (player) return player;
  if (!creating) {
    creating = (async () => {
      viz = await loadViz();
      const canvas = $('#play-canvas');
      sizeCanvas();
      const p = await viz.create_player(canvas);
      p.set_mode3d(dim === '3');
      p.set_mode4d(dim === '4');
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
        const r = indexedDB.open('gitjourney-playback', 1);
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
  const author = c.commit?.author?.name ?? c.author?.login ?? 'unknown';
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
  const r = await api(`/repos/${repo}/commits/${sha}`, { cache: false });
  const d = strip(r.data);
  cachePut(key, d);
  return d;
}

// ------------------------------------------------------------ the listing

function entryOf(c) {
  return {
    sha: c.sha,
    ts: Date.parse(c.commit?.author?.date ?? c.commit?.committer?.date ?? '') / 1000,
    // (git's author name, as the patches give it: one name per person throughout)
    author: c.commit?.author?.name ?? c.author?.login ?? 'unknown',
    merge: (c.parents?.length ?? 1) > 1,
    msg: (c.commit?.message ?? '').split('\n')[0],
  };
}

const seen = new Set();
/** Adds a page of the listing (newest first, as GitHub gives it) to the end of the plan. */
function appendPage(items) {
  const page = items.map(entryOf).filter((c) => !Number.isNaN(c.ts) && !seen.has(c.sha)).sort((a, b) => a.ts - b.ts);
  let k = plan.length ? plan[plan.length - 1].k : -Infinity;
  for (const c of page) {
    seen.add(c.sha);
    k = Math.max(k, c.ts);
    c.k = k;
    planIndex.set(c.sha, plan.length);
    plan.push(c);
  }
}

function lastPageOf(link) {
  const m = /[?&]page=(\d+)>;\s*rel="last"/.exec(link ?? '');
  return m ? +m[1] : 1;
}

// ------------------------------------------------------------ the patch loader
//
// The files come from GitHub's compare in `format-patch` form: one request gives ~300 commits,
// each with the files it touched (the page reads the file headers and skips the code).
//
// First the history is mapped, from the newest commit back: each boundary is the commit 300 down
// the previous boundary's own listing, so it is that boundary's ancestor, and the oldest is the
// last commit of the last listing. Consecutive boundaries then cut the history into chunks with
// nothing missed and nothing twice: a chunk is everything the newer boundary has that the older
// one hasn't (a two-dot range, as the compare of an ancestor gives). Merge-heavy histories, and
// several roots, are fine that way; date order, which the listing uses, would not be.
//
// The whole history downloads at once, CONCURRENT chunks at a time, from as soon as the map finds
// them (it walks from the newest); once it reaches the oldest, the oldest still waiting go first,
// so the picture can start. They are fed to the player strictly oldest first. What came is kept
// on this device: the map, and each range's commits (or how it split); a range ends at commits,
// so what it holds never changes, and a later visit only asks for what is new. A chunk GitHub can't make in time (422) splits into exact parts (splitParts); a
// part whose ends share no ancestor (404) loads as a history of its own.
// Merges have no files of their own, as in git log, and don't join the plan.

const PATCH = 'application/vnd.github.patch';
const STEP = 3; // listing pages (100 commits) between boundaries
// Brakes: a load stops at a budget of requests (about twice what its size should need), a part
// GitHub can't make is skipped rather than asked for again, and splitting has limits.
const MAX_DEPTH = 16, MAX_SPLITS = 40;
const PIECES = 6; // a refused part splits into about this many along its main line
// A patch carries the code, and binary files in full (fonts, images): past this size it is given
// up and the part split; a part of at most PER_COMMIT_MAX commits still too big comes commit by
// commit instead (GitHub's answer for one commit lists binary files without their contents).
const PATCH_MAX = 8e6, PER_COMMIT_MAX = 30;
const PARTS_AT_ONCE = 4;
let slow = 0; // parts GitHub refused, being split now (said under the picture)
let budget = Infinity, spent = 0, skipped = 0, overBudget = null;

/** A request to GitHub for the playback, counted against the load's budget. */
async function api(path, opts) {
  for (let attempt = 0; ; attempt++) {
    if (overBudget) throw overBudget;
    if (spent >= budget) {
      overBudget = new Error(`Stopped after ${deps.fmt.format(spent)} requests: more than this history should need, so something is wrong. Nothing more will be asked for this load.`);
      throw overBudget;
    }
    spent++;
    try {
      return await deps.gh(path, opts);
    } catch (e) {
      // (GitHub failing for a moment (5xx), or the network: asked again twice, after 1 s and 3 s;
      // not a patch, where a 5xx means it's too much to make, and the part splits)
      const passing = e.status >= 500 || e instanceof TypeError;
      if (!passing || opts?.accept === PATCH || attempt >= 2) throw e;
      await new Promise((r) => setTimeout(r, attempt ? 3000 : 1000));
    }
  }
}
const CONCURRENT = 4; // chunks downloading at once
// the chunks, in the order the map finds them (newest first): { older, newer } or { root } (the
// oldest commit), each 'queued', 'loading' or 'done', with its commits in `sink` until fed
let chunks = [];
let mapped = false; // the map is whole (its oldest end found)
let fromCache = 0; // commits this load took from the device (each once)
// requests that failed outright this load (split like refusals, up to a few: see loadRange)
let unansweredCount = 0;
const UNANSWERED_MAX = 4;
let cachedSeen = new Set();
/** Counts commits taken from the device, each once (saved stretches can overlap, a merge's parts
 *  sharing commits). */
function tookFromCache(commits) {
  for (const c of commits) if (!cachedSeen.has(c.sha)) { cachedSeen.add(c.sha); fromCache++; }
}
let feedAt = -1; // the next chunk to feed, counting down to the newest (0)
let loadingChunks = 0;
const planIndex = new Map(); // sha → index in plan

/** A git path as a diff header writes it: bare, or "quoted" with C escapes (octal bytes). */
function unquote(s) {
  if (!s.startsWith('"')) return s;
  const bytes = [];
  for (let i = 1; i < s.length - 1; i++) {
    const ch = s[i];
    if (ch !== '\\') { for (const b of new TextEncoder().encode(ch)) bytes.push(b); continue; }
    const n = s[++i];
    if (/[0-7]/.test(n)) { bytes.push(parseInt(s.substr(i, 3), 8)); i += 2; }
    else bytes.push(({ n: 10, t: 9, r: 13, '"': 34, '\\': 92, a: 7, b: 8, f: 12, v: 11 })[n] ?? n.charCodeAt(0));
  }
  return new TextDecoder().decode(new Uint8Array(bytes));
}

/** The path in `diff --git a/P b/P` (renames and copies name theirs on their own lines). */
function diffPath(rest) {
  if (rest.endsWith('"')) {
    const q = rest.lastIndexOf(' "');
    return unquote(rest.slice(q + 1)).replace(/^b\//, '');
  }
  // (a/P b/P with the same P: the space in the middle splits them, even if P has spaces)
  const mid = (rest.length - 1) / 2;
  if (Number.isInteger(mid) && rest[mid] === ' ' && rest.slice(2, mid) === rest.slice(mid + 3)) return rest.slice(mid + 3);
  const b = rest.lastIndexOf(' b/');
  return b >= 0 ? rest.slice(b + 3) : rest;
}

/** An RFC 2047 header word (=?UTF-8?q?…?= or ?b?), as format-patch writes non-ASCII names. */
function mimeWords(s) {
  return s.replace(/=\?([^?]+)\?([qQbB])\?([^?]*)\?=\s*/g, (_, cs, enc, txt) => {
    try {
      const bytes = /b/i.test(enc)
        ? Uint8Array.from(atob(txt), (c) => c.charCodeAt(0))
        : Uint8Array.from(txt.replace(/_/g, ' ').replace(/=([0-9A-Fa-f]{2})/g, (m, h) => String.fromCharCode(parseInt(h, 16))), (c) => c.charCodeAt(0));
      return new TextDecoder(cs).decode(bytes);
    } catch { return txt; }
  });
}

/** format-patch text → [{ sha, ts, author, msg, paths, actions }], in the patch's order. */
/** format-patch text, read as it streams in: `push(text)` pieces in, each commit handed to `emit`
 *  once it is whole (the next commit's header has begun, or the text has ended: `end()`).
 *  `current` is the sha of the commit being read (whole or not). */
export class PatchStream {
  constructor(emit) {
    this.emit = emit;
    this.rest = '';
    this.cur = null; this.head = false; this.field = ''; this.file = null;
    this.current = null;
  }
  endFile() {
    const { file, cur } = this;
    if (!file || !cur) return;
    if (file.from != null && file.to != null) {
      if (file.copy) { cur.paths.push(file.to); cur.actions.push(0); }
      else { cur.paths.push(file.from, file.to); cur.actions.push(2, 0); }
    } else { cur.paths.push(file.path); cur.actions.push(file.act); }
    this.file = null;
  }
  endCommit() {
    this.endFile();
    const c = this.cur;
    if (!c) return;
    c.msg = mimeWords(c.msg).replace(/^\[PATCH[^\]]*\]\s*/, '').trim();
    c.author = c.author || 'unknown';
    this.cur = null;
    this.emit(c);
  }
  line(l) {
    if (l.startsWith('From ') && /^From [0-9a-f]{40} /.test(l)) {
      this.endCommit();
      this.cur = { sha: l.slice(5, 45), ts: NaN, author: '', msg: '', paths: [], actions: [] };
      this.current = this.cur.sha;
      this.head = true; this.field = '';
      return;
    }
    const cur = this.cur;
    if (!cur) return;
    if (this.head) {
      if (l === '') { this.head = false; return; }
      if (l[0] === ' ' || l[0] === '\t') { if (this.field === 'msg') cur.msg += l.replace(/^\s+/, ' '); return; }
      if (l.startsWith('From: ')) { this.field = 'author'; cur.author = mimeWords(l.slice(6)).replace(/\s*<[^>]*>\s*$/, '').replace(/^"(.*)"$/, '$1'); }
      else if (l.startsWith('Date: ')) { this.field = 'date'; cur.ts = Date.parse(l.slice(6)) / 1000; }
      else if (l.startsWith('Subject: ')) { this.field = 'msg'; cur.msg = l.slice(9); }
      else this.field = '';
      return;
    }
    if (l.startsWith('diff --git ')) { this.endFile(); this.file = { path: diffPath(l.slice(11)), act: 1, from: null, to: null, copy: false }; return; }
    const file = this.file;
    if (!file) return;
    // (the header lines before the hunks; hunk lines all start with ' ', '+', '-', '@' or '\\')
    if (l.startsWith('new file mode')) file.act = 0;
    else if (l.startsWith('deleted file mode')) file.act = 2;
    else if (l.startsWith('rename from ')) file.from = unquote(l.slice(12));
    else if (l.startsWith('rename to ')) file.to = unquote(l.slice(10));
    else if (l.startsWith('copy from ')) { file.from = unquote(l.slice(10)); file.copy = true; }
    else if (l.startsWith('copy to ')) { file.to = unquote(l.slice(8)); file.copy = true; }
  }
  push(text) {
    const lines = (this.rest + text).split('\n');
    this.rest = lines.pop(); // (a line not yet whole waits for the next piece)
    for (const l of lines) this.line(l);
  }
  end() {
    if (this.rest) { this.line(this.rest); this.rest = ''; }
    this.endCommit();
  }
}

/** format-patch text → [{ sha, ts, author, msg, paths, actions }], in the patch's order. */
export function parsePatch(text) {
  const out = [];
  const p = new PatchStream((c) => out.push(c));
  p.push(text);
  p.end();
  return out;
}

/** The oldest commit (or an extra root), by its own request, as a patch gives a commit. */
async function rootCommit(item) {
  const d = await commitFiles(item.sha);
  const e = entryOf(item);
  return { sha: item.sha, ts: e.ts, author: e.author, msg: e.msg, paths: d.paths ? d.paths.split('\n') : [], actions: d.actions ?? [] };
}

/** A patch's commits into the plan: those listed already get their files, the rest join it. */
function addPatched(commits) {
  const fresh = [];
  // (a commit a day older than the one before it, in the order the patch gave them (parents
  // first), was placed there later: rebased or cherry-picked; gitFighter makes it a move. A local
  // repository's commits know it exactly, from their parents.)
  let lastTs = -Infinity;
  for (const c of commits) {
    const rebased = c.rebased ?? (lastTs - c.ts > 86400);
    if (!Number.isNaN(c.ts)) lastTs = c.ts;
    const d = { ts: Number.isNaN(c.ts) ? null : c.ts, author: c.author, paths: c.paths.join('\n'), actions: c.actions, rebased };
    const at = planIndex.get(c.sha);
    if (at !== undefined) {
      if (got[at] === undefined || got[at] === PENDING) got[at] = d;
    } else if (!seen.has(c.sha) && !Number.isNaN(c.ts)) {
      fresh.push({ c, d });
    }
  }
  fresh.sort((a, b) => a.c.ts - b.c.ts);
  let k = plan.length ? plan[plan.length - 1].k : -Infinity;
  for (const { c, d } of fresh) {
    seen.add(c.sha);
    k = Math.max(k, c.ts);
    planIndex.set(c.sha, plan.length);
    got[plan.length] = d;
    plan.push({ sha: c.sha, ts: c.ts, k, author: c.author, msg: c.msg });
  }
}

/** Walks back from the head, a boundary every STEP pages: [head, …, the oldest boundary], and
 *  the oldest commit (the last of the last listing). */
async function mapHistory(my, onStep = () => {}, head = listing.head, onChunk = null) {
  const chain = [head];
  let tail = null;
  for (;;) {
    const b = chain[chain.length - 1];
    const r = await api(`/repos/${repo}/commits?sha=${b}&per_page=100&page=${STEP}`, { cache: false });
    if (my !== gen) return null;
    const items = Array.isArray(r.data) ? r.data : [];
    if (items.length === 100) { chain.push(items[99].sha); onStep(chain.length); onChunk?.(items[99].sha, b); continue; }
    if (items.length) { tail = items[items.length - 1]; break; }
    // (fewer than 200 behind it: the last of its last page)
    for (let p = STEP - 1; p >= 1 && !tail; p--) {
      const q = await api(`/repos/${repo}/commits?sha=${b}&per_page=100&page=${p}`, { cache: false });
      if (my !== gen) return null;
      const it = Array.isArray(q.data) ? q.data : [];
      if (it.length) tail = it[it.length - 1];
    }
    break;
  }
  return tail ? { chain, tail } : null;
}

/** Whether `old` is in `head`'s history (the head only moved on since): 1 request. */
async function isBehind(old, head) {
  try {
    const r = await api(`/repos/${repo}/compare/${old}...${head}?per_page=1`, { cache: false });
    return r.data?.status === 'ahead' || r.data?.status === 'identical';
  } catch { return false; }
}

/** Whether `base` is in `head`'s history (1 small request; no common ancestor: no). */
async function contains(base, head) {
  if (base === head) return true;
  try {
    const r = await api(`/repos/${repo}/compare/${base}...${head}?per_page=1`, { cache: false });
    return r.data?.status === 'ahead' || r.data?.status === 'identical';
  } catch (e) {
    if (e.status === 404) return false;
    throw e;
  }
}

/** Everything `newer` has that the merge base of the two hasn't: one patch, or in parts. */
async function loadRange(older, newer, my, depth, sink, path = null) {
  if (older === newer) return;
  if (depth > MAX_DEPTH) throw Object.assign(new Error('GitHub could not make a patch for part of this history.'), { skip: true });
  const key = `range2:${repo.toLowerCase()}:${older}...${newer}`;
  const saved = await cacheGet(key);
  if (my !== gen) return;
  if (saved?.commits) { tookFromCache(saved.commits); sink.out.push(...saved.commits); return; }
  // (saved in parts: each a stretch of its own. A part that leads back to this very stretch (it,
  // or one of the stretches this one is a part of) was saved by a version that could write one,
  // and following it would loop for ever, freezing the page: such an entry is passed over and
  // this stretch asked for again. A stretch reached twice by different ways (a merge's parts can
  // share one) is no loop; an empty part is fine too: it's nothing to load)
  const within = new Set(path ?? []).add(key);
  const keyOf = (a, b) => `range2:${repo.toLowerCase()}:${a}...${b}`;
  const loops = saved?.parts?.some(([a, b]) => within.has(keyOf(a, b)));
  if (saved?.parts && !loops) return loadParts(saved, my, depth, sink, within);
  if (saved?.list) return loadList(older, newer, my, sink, key);
  // the patch, read as it streams in: each commit into the sink (and on to the picture) as soon
  // as it is whole
  const got = [];
  const ps = new PatchStream((c) => { got.push(c); sink.out.push(c); feedSoon(); });
  try {
    await api(`/repos/${repo}/compare/${older}...${newer}`, { cache: false, accept: PATCH, text: true, maxBytes: PATCH_MAX, onText: (t) => ps.push(t) });
    ps.end();
  } catch (e) {
    if (my !== gen) return;
    if (e.status === 413) {
      // Past the size (binary files come in full): what came is kept, and the rest is asked for
      // from the last whole commit on: exact, since a patch gives parents before children. A
      // commit bigger than it all by itself comes by its own (small) answer instead.
      let from = got.length ? got[got.length - 1].sha : null;
      if (!from && ps.current) {
        const c = ps.cur ?? { sha: ps.current, ts: NaN, author: 'unknown', msg: '' };
        const d = await commitFiles(ps.current);
        if (my !== gen) return;
        const one = { sha: c.sha, ts: Number.isNaN(c.ts) ? d.ts : c.ts, author: c.author || d.author, msg: mimeWords(c.msg).replace(/^\[PATCH[^\]]*\]\s*/, '').trim(), paths: d.paths ? d.paths.split('\n') : [], actions: d.actions ?? [] };
        got.push(one); sink.out.push(one); feedSoon();
        from = one.sha;
      }
      // (everything up to `newer` came (before the cut, or the one big commit by itself): that's
      // the whole stretch, kept as it is, not as parts: the second would be empty and the first
      // this very stretch, a loop for whoever loads it from this device later)
      if (from === newer) {
        cachePut(key, { commits: got });
        return;
      }
      if (from) {
        cachePut(`range2:${repo.toLowerCase()}:${older}...${from}`, { commits: got });
        cachePut(key, { parts: [[older, from], [from, newer]] });
        return loadRange(from, newer, my, depth, sink);
      }
    }
    let how = null;
    // (refused, or GitHub failing on it: in smaller parts)
    // (a request that fails outright, with no answer to read, is most often GitHub giving up on a
    // slow patch (a gateway timeout the browser can't show): it's split like a refusal)
    // A few at most: more failing like that in one load is the network itself, and the load stops
    // (as when the hour's requests run out) instead of splitting everything into ever more requests
    const unanswered = e.status == null && /fetch|network|load failed/i.test(e?.message ?? '');
    if (unanswered && ++unansweredCount > UNANSWERED_MAX) throw Object.assign(new Error('The network failed: GitHub could not be reached.'), { network: true });
    const refused = e.status === 422 || e.status === 406 || e.status === 413 || e.status >= 500 || unanswered;
    if (e.status === 404) how = await historyParts(newer, my); // (no common ancestor: its own history)
    else if (refused) {
      if (++sink.ctx.splits > MAX_SPLITS) throw Object.assign(new Error('GitHub could not make a patch for part of this history.'), { skip: true });
      slow++; // (said under the picture until this part is in)
    } else throw e;
    try {
      if (refused) how = await splitParts(older, newer, my);
      if (my !== gen) return;
      if (!how) throw Object.assign(e, { skip: true });
      cachePut(key, how);
      if (how.list) return await loadList(older, newer, my, sink, key);
      return await loadParts(how, my, depth + 1, sink);
    } finally {
      if (refused && my === gen) slow--;
    }
  }
  if (my !== gen) return;
  cachePut(key, { commits: got });
}

/** A range commit by commit: its commits (the compare's own list), each by its own request (kept
 *  on this device), PARTS_AT_ONCE … at a time. */
async function loadList(older, newer, my, sink, key = null) {
  const items = [];
  for (let page = 1; page <= 10; page++) {
    const r = await api(`/repos/${repo}/compare/${older}...${newer}?per_page=100&page=${page}`, { cache: false });
    if (my !== gen) return;
    const cs = r.data?.commits ?? [];
    items.push(...cs);
    if (cs.length < 100) break;
  }
  const keep = items.filter((c) => (c.parents?.length ?? 1) < 2); // (merges: no files of their own)
  const out = new Array(keep.length);
  let next = 0;
  const worker = async () => {
    while (next < keep.length && my === gen) {
      const i = next++, it = keep[i];
      const d = await commitFiles(it.sha);
      const e = entryOf(it);
      out[i] = { sha: it.sha, ts: e.ts, author: e.author, msg: e.msg, paths: d.paths ? d.paths.split('\n') : [], actions: d.actions ?? [] };
    }
  };
  await Promise.all(Array.from({ length: Math.min(PARTS_AT_ONCE * 2, keep.length) }, worker));
  const got = out.filter(Boolean);
  sink.out.push(...got);
  // (all of it in: kept as the stretch's commits, so a later load needs no request for it at all,
  // not even for its list)
  if (key && my === gen && got.length === keep.length) cachePut(key, { commits: got });
}

/** A range in parts: any commits of their own first (an extra root), then each part in order. */
async function loadParts(how, my, depth, sink, path = null) {
  for (const item of how.adds ?? []) if (my === gen) sink.out.push(await rootCommit(item));
  // (the parts at once, PARTS_AT_ONCE at a time, each into its own list, then in order: a part
  // GitHub refuses costs it ~7.5 s, and those waits overlap instead of queueing)
  // (the first part straight into this sink, so it streams on to the picture; the others wait)
  const lists = how.parts.map((_, i) => (i === 0 ? sink : { out: [], ctx: sink.ctx }));
  let next = 0;
  const worker = async () => {
    while (next < how.parts.length && my === gen) {
      const i = next++;
      await loadRange(how.parts[i][0], how.parts[i][1], my, depth, lists[i], path);
    }
  };
  await Promise.all(Array.from({ length: Math.min(PARTS_AT_ONCE, how.parts.length) }, worker));
  for (const l of lists.slice(1)) sink.out.push(...l.out);
}

/** A whole history of its own (a branch from another root, merged in): mapped like the main one. */
async function historyParts(head, my) {
  const map = await mapHistory(my, undefined, head);
  if (my !== gen || !map) return null;
  const bounds = [map.tail.sha, ...map.chain.slice().reverse()];
  const parts = [];
  for (let i = 0; i + 1 < bounds.length; i++) parts.push([bounds[i], bounds[i + 1]]);
  return { adds: [map.tail], parts };
}

/** A part too big for one patch, in exact parts: every part is a range from a commit to one with
 *  it in its history, so no part takes in what came before its start (which, split after split,
 *  would load the old history again and again).
 *  - A branch (older not in newer's history): the same commits from where it forked.
 *  - Along newer's first-parent line, which has `older` in its history for a stretch and then
 *    doesn't: a few probes find how far, and the parts end at points on that stretch.
 *  - Newer a merge whose first parent lacks `older`: older up to the parent that has it, and the
 *    other parents' branches against that one. */
async function splitParts(older, newer, my) {
  let r;
  try { r = await api(`/repos/${repo}/compare/${older}...${newer}?per_page=1`, { cache: false }); } catch (e) { if (e.status === 404) return null; throw e; }
  if (my !== gen) return null;
  if (r.data?.status !== 'ahead' && r.data?.status !== 'identical') {
    const mb = r.data?.merge_base_commit?.sha;
    return mb && mb !== older ? { parts: [[mb, newer]] } : null;
  }
  if ((r.data?.total_commits ?? Infinity) <= PER_COMMIT_MAX) return { list: true };
  const items = [];
  // (the line down from `newer`, a page at a time, only as far as it needs: to `older`, or past as
  // many commits as the stretch has)
  const total = r.data?.total_commits ?? Infinity;
  for (let page = 1; page <= STEP; page++) {
    const q = await api(`/repos/${repo}/commits?sha=${newer}&per_page=100&page=${page}`, { cache: false });
    if (my !== gen) return null;
    const it = Array.isArray(q.data) ? q.data : [];
    items.push(...it);
    if (it.length < 100 || it.some((c) => c.sha === older) || items.length > total + 1) break;
  }
  const byId = new Map(items.map((c) => [c.sha, c]));
  const line = [];
  for (let c = byId.get(newer); c; c = byId.get(c.parents?.[0]?.sha)) line.push(c.sha);
  const parentsOf = (sha) => (byId.get(sha)?.parents ?? []).map((p) => p.sha);
  // (about PIECES parts, ending at points down the line from `from` to newer)
  const along = (start, from) => {
    const at = new Set([from, 0]);
    for (let i = 1; i < PIECES - 1; i++) at.add(from - Math.round((i * from) / (PIECES - 1)));
    const seq = [start, ...[...at].sort((a, b) => b - a).map((i) => line[i])];
    const parts = [];
    for (let i = 0; i + 1 < seq.length; i++) if (seq[i] !== seq[i + 1]) parts.push([seq[i], seq[i + 1]]);
    return { parts };
  };
  const on = line.indexOf(older);
  if (on >= 2) return along(older, on);
  if (on === 1) { const ps = parentsOf(newer).slice(1).map((q) => [line[1], q]); return ps.length ? { parts: ps } : null; }
  // how far down the line still has `older` in its history
  let k;
  if (await contains(older, line[line.length - 1])) k = line.length - 1;
  else {
    let lo = 0, hi = line.length - 1;
    while (hi - lo > 1) {
      const m = (lo + hi) >> 1;
      if (await contains(older, line[m])) lo = m; else hi = m;
      if (my !== gen) return null;
    }
    k = lo;
  }
  if (my !== gen) return null;
  if (k >= 2) return along(older, k);
  if (k === 1) return { parts: [[older, line[1]], [line[1], newer]] };
  const ps = parentsOf(newer);
  for (const p of ps) {
    if (await contains(older, p)) return { parts: [[older, p], ...ps.filter((q) => q !== p).map((q) => [p, q])] };
    if (my !== gen) return null;
  }
  return null;
}

/** Starts chunks downloading, up to CONCURRENT: the ones the map has found, and once it is whole,
 *  the oldest still waiting first. */
function fill() {
  if (failed) return;
  const my = gen;
  // (while the map is walked, one chunk at a time: the walk comes first, since the picture can't
  // start before it reaches the oldest commit; after, CONCURRENT, and the chunk the picture waits
  // on, or the next, starts at once whatever else is downloading)
  for (;;) {
    let i = -1;
    if (mapped) { for (let j = chunks.length - 1; j >= 0; j--) if (chunks[j].state === 'queued') { i = j; break; } }
    else i = chunks.findIndex((c) => c.state === 'queued');
    if (i < 0) return;
    const urgent = mapped && i >= feedAt - 1;
    if (loadingChunks >= (mapped ? CONCURRENT : 1) && !urgent) return;
    const c = chunks[i];
    c.state = 'loading';
    c.sink = { out: [], ctx: { splits: 0 } };
    c.taken = 0;
    loadingChunks++;
    (c.root ? rootCommit(c.root).then((x) => { c.sink.out.push(x); }) : loadRange(c.older, c.newer, my, 0, c.sink)).then(
      () => { if (my === gen) c.state = 'done'; },
      (e) => {
        if (my !== gen) return;
        // (only running out of requests stops the load: the hour's, or this load's budget; any
        // other failure leaves this part out, with a note, and the rest carries on)
        const stop = e === overBudget || e?.network || /rate limit|refused|token|limit/i.test(e?.message ?? '');
        if (e.skip || !stop) {
          // (a part GitHub can't give: left out, not asked for again)
          skipped++;
          console.warn('gitJourney: skipped part of the history:', c.older, c.newer, e);
          c.sink.out = [];
          c.state = 'done';
        } else {
          c.state = 'queued'; // (asked again on the next play or move)
          failed ??= e;
        }
      },
    ).finally(() => {
      if (my !== gen) return;
      loadingChunks--;
      feed();
      fill();
      showProgress();
    });
  }
}

/** Feeds the player the chunks that are in, strictly oldest first. */
/** Feeds soon (a few times a second while commits stream in, not per commit). */
let feedTimer = 0;
function feedSoon() {
  if (feedTimer) return;
  const my = gen;
  feedTimer = setTimeout(() => { feedTimer = 0; if (my === gen) { feed(); showProgress(); } }, 200);
}

function feed() {
  if (!mapped) return;
  // (the oldest unfinished chunk as far as it has come: its commits arrive in order)
  while (feedAt >= 0) {
    const c = chunks[feedAt];
    const out = c.sink?.out;
    if (out && (c.taken ?? 0) < out.length) { addPatched(out.slice(c.taken ?? 0)); c.taken = out.length; }
    if (c.state !== 'done') break;
    c.sink = null;
    feedAt--;
  }
  listing.nextPage = feedAt + 1;
  nextAsk = plan.length;
  listing.total = feedAt < 0 ? plan.length : Math.max(listing.total, plan.length);
  if (feedAt < 0) budget = Infinity; // (all in: live mode asks as it needs)
  if (skipped) $('#play-msg').textContent = `GitHub could not give ${skipped === 1 ? 'one part' : `${skipped} parts`} of this history; the rest is here.`;
  flush();
}

// ------------------------------------------------------------ the loader

/** listed commits at or before `ts` */
function countUpTo(ts) {
  let lo = 0, hi = plan.length;
  while (lo < hi) { const mid = (lo + hi) >> 1; if (plan[mid].k <= ts) lo = mid + 1; else hi = mid; }
  return lo;
}
/** how many commits (from the oldest) the goal needs, of those listed */
function goalCount() {
  return Math.min(Math.max(countUpTo(goal.ts), goal.min), goal.max, plan.length);
}
/** whether the goal reaches past the listed commits */
function goalPastListing() {
  if (listing.nextPage < 1) return false;
  const lastK = plan.length ? plan[plan.length - 1].k : -Infinity;
  return goal.min > plan.length || (lastK < goal.ts && plan.length < goal.max);
}
/** whether everything up to `ts` is in the player */
function loadedThrough(ts) {
  const lastK = plan.length ? plan[plan.length - 1].k : -Infinity;
  return (listing.nextPage < 1 || lastK >= ts) && fed >= countUpTo(ts);
}

/** Carries on downloading (after a stop, on the next play or move). */
function pump() {
  if (failed) return;
  fill();
}

/** Feeds the player the commits that have arrived, in order. */
function flush() {
  // (commits landing behind a playhead put ahead of them: the player shows those only after a
  // seek, so the picture is rebuilt where the playhead is, once, after this batch)
  let behind = false;
  while (fed < plan.length && got[fed] !== undefined && got[fed] !== PENDING) {
    const d = got[fed];
    if (d && d.paths) {
      const c = { ts: d.ts ?? plan[fed].ts, k: plan[fed].k, sha: plan[fed].sha, msg: d.msg ?? plan[fed].msg ?? '', author: plan[fed].author ?? d.author, paths: d.paths, actions: d.actions, rebased: !!d.rebased };
      if (started && c.ts <= player.time()) behind = true;
      player.add_commit(c.ts, c.author, c.paths, Uint8Array.from(c.actions));
      fedLog.push(c);
    }
    got[fed] = null;
    fed++;
  }
  if (behind) player.seek(player.time());
  if (!started && player.commit_count() > 0) {
    started = true;
    player.seek(range.t0 - 1);
    player.set_playing(pendingSeek != null || !userPaused);
    syncToggle();
    tick();
  }
  settlePending();
  if (failed) {
    $('#play-msg').textContent = `Loading stopped at ${deps.fmt.format(fed)} commits: ${failed.message}`;
    if (pendingSeek != null) cancelPending();
  }
}

/** Sets what the loader works toward; `explicit` (a move by the user) also clears a stop. */
function aim(g, explicit = false) {
  if (explicit) { failed = null; $('#play-msg').textContent = ''; }
  goal = { ts: -Infinity, min: 0, max: Infinity, ...g };
  pump();
  showProgress();
}

/** Stops asking for more (what is already on its way still lands). */
function freeze() {
  goal = { ts: -Infinity, min: Math.max(fed, nextAsk), max: Infinity };
}

/** The catch-up has played everything up to the chosen point: stop there, or play on. */
function settlePending() {
  if (pendingSeek == null || !started || !loadedThrough(pendingSeek) || !player.at_end()) return;
  const ts = pendingSeek;
  pendingSeek = null;
  applySpeed();
  if (pendWasPlaying && !userPaused) {
    player.set_playing(true);
  } else {
    player.set_playing(false);
    player.advance_to(ts);
  }
  syncToggle();
  showProgress();
  drawScrub();
}

/** Each frame of a catch-up: fast enough to reach what has loaded in about CATCH_UP_S. */
function catchUp() {
  const remaining = loadedEnd() - player.time();
  player.set_seconds_per_day(remaining > 0 ? Math.min(spd, (86400 * CATCH_UP_S) / remaining) : spd);
  player.set_playing(true);
}

function cancelPending() {
  pendingSeek = null;
  // (stops where the catch-up got to, paused)
  userPaused = true;
  applySpeed();
  if (player) player.set_playing(false);
  freeze();
  syncToggle();
  showProgress();
  drawScrub();
}

async function load() {
  if (!repo) return;
  clearHistory();
  seen.clear();
  const my = gen;
  const msg = $('#play-msg');
  msg.textContent = '';
  $('#play-load').disabled = true;
  // (the stage and its loader first: the renderer starts on a canvas that has its size)
  $('#play-intro').hidden = true;
  $('#play-stage').hidden = false;
  $('#play-controls').hidden = false;
  $('#play-scrub-wrap').hidden = false;
  showLoader('Starting the GPU renderer…');
  try {
    await ensurePlayer();
  } catch (e) {
    stopWith(new Error(`The playback needs WebGPU or WebGL2, which this browser could not give: ${e?.message ?? e}`));
    return;
  }
  if (my !== gen) return;
  msg.textContent = '';
  player.reset();
  resize();
  // a local repository: its whole history is here already
  if (local) {
    addPatched(local);
    if (!plan.length) { stopWith(new Error('This repository has no commits on its current branch.')); return; }
    mapped = true;
    nextAsk = plan.length;
    listing.nextPage = 0;
    listing.total = plan.length;
    range = { t0: plan[0].ts, t1: Math.max(plan[plan.length - 1].k, plan[0].ts + 60) };
    applySpeed();
    showDate(range.t0);
    drawScrub();
    tick();
    flush();
    return;
  }
  showLoading('Finding the start of the history…');

  // the newest page (the head, and about how many commits there are), then the map
  try {
    const first = await api(`/repos/${repo}/commits?per_page=100`, { cache: false });
    if (my !== gen) return;
    const items = Array.isArray(first.data) ? first.data : [];
    if (!items.length) { stopWith(new Error('This repository has no commits.')); return; }
    listing.head = items[0].sha;
    const lastPage = lastPageOf(first.link);
    const about = lastPage > 1 ? (lastPage - 1) * 100 + 50 : items.length;
    // (a map step and a patch per 300 commits, with room for splits: relax, whose one chunk
    // GitHub can't make, needs 112 of its 175)
    budget = Math.ceil(about / 300) * 5 + 60 + Math.ceil(about / 4); // (and a quarter, commit by commit)
    const newest = Math.max(...items.map((c) => entryOf(c).ts).filter((t) => !Number.isNaN(t)));
    // the map, each chunk downloading as soon as it is known (while the walk goes on)
    const found = (older, newer) => { if (older !== newer) { chunks.push({ older, newer, state: 'queued' }); fill(); } };
    // (saved on this device from an earlier visit, and extended by the commits since when the old
    // head is behind the new one; else walked afresh)
    const mapKey = `map:${repo.toLowerCase()}`;
    const saved = await cacheGet(mapKey);
    if (my !== gen) return;
    let map = null;
    if (saved?.chain?.length && saved.tail) {
      if (saved.chain[0] === listing.head) map = saved;
      else if (items.some((c) => c.sha === saved.chain[0]) || (await isBehind(saved.chain[0], listing.head))) map = { chain: [listing.head, ...saved.chain], tail: saved.tail };
      if (my !== gen) return;
    }
    if (map) for (let i = 0; i + 1 < map.chain.length; i++) found(map.chain[i + 1], map.chain[i]);
    else {
      const f = deps.fmt.format;
      const say = (n) => showLoading(`Mapping the history… ${f(Math.min(n * STEP * 100, about))} of about ${f(about)} commits\nabout ${f(estimate(about))} requests in all, ${f(spent)} so far · saved in this browser, so it downloads once`);
      say(1);
      map = await mapHistory(my, say, listing.head, found);
    }
    if (my !== gen) return;
    if (!map) { stopWith(new Error('This repository has no commits.')); return; }
    cachePut(mapKey, { chain: map.chain, tail: map.tail });
    // (the last stretch, from the oldest commit to the oldest boundary, then that commit itself)
    found(map.tail.sha, map.chain[map.chain.length - 1]);
    chunks.push({ root: map.tail, state: 'queued' });
    const t0 = entryOf(map.tail).ts;
    if (Number.isNaN(t0)) { stopWith(new Error('This repository has no dated commits.')); return; }
    mapped = true;
    feedAt = chunks.length - 1;
    listing.nextPage = chunks.length;
    listing.total = about;
    range = { t0, t1: Math.max(newest, t0 + 60) };
    fill();
  } catch (e) {
    if (my === gen) stopWith(e);
    return;
  }
  got = [];
  applySpeed();
  showDate(range.t0);
  drawScrub();
  tick();
  // (chunks that came in while the map was walked: in now; the rest arriving)
  feed();
  aim({ min: MIN_AHEAD });
}

function stopWith(e) {
  hideLoader(false);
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
  // (while the loader is up it says what is happening; the corner label waits behind it)
  if (loaderUp) {
    if (text) $('#play-loader-msg').textContent = text;
    $('#play-loading').hidden = true;
    return;
  }
  $('#play-loading').textContent = text;
  $('#play-loading').hidden = !text;
}

// The loader over the stage: up from "Load playback" until the first picture is drawn, then it
// fades out.
let loaderUp = false;
function showLoader(text) {
  const el = $('#play-loader');
  loaderUp = true;
  el.hidden = false;
  el.classList.remove('done');
  $('#play-loader-msg').textContent = text;
}
function hideLoader(fade = true) {
  if (!loaderUp) return;
  loaderUp = false;
  const el = $('#play-loader');
  if (!fade) { el.hidden = true; el.classList.remove('done'); return; }
  el.classList.add('done');
  const gone = () => { if (!loaderUp) el.hidden = true; };
  el.addEventListener('transitionend', gone, { once: true });
  setTimeout(gone, 900); // (no transition when motion is reduced, or the tab is hidden)
}

function showProgress() {
  if (!range) return;
  const f = deps.fmt.format;
  if (pendingSeek != null) {
    const listed = listing.nextPage < 1 || (plan.length && plan[plan.length - 1].k >= pendingSeek);
    showLoading(`Loading history up to ${fmtPlayhead(pendingSeek)}: ${f(fed)}${listed ? ` of ${f(countUpTo(pendingSeek))}` : ''} commits`);
  } else if (player && player.playing() && player.at_end() && fed < listing.total && !failed) {
    showLoading(`Loading ahead… ${f(fed)} commits in`);
  } else if (fed === 0 && !failed) {
    showLoading('Loading the first commits…');
  } else {
    showLoading('');
  }
}

// ------------------------------------------------------------ playing

/** The play button (and Space): pause, or play; at the end of the whole history, play starts
 * again from the beginning. */
function togglePlay() {
  if (!player) return;
  // (live is the end: play leaves it and, as at the end, starts again from the beginning)
  if (live) { liveOptOut = true; setLive(false); if (range) seekTo(range.t0 - 1); return setUserPlaying(true); }
  if (pendingSeek != null) return cancelPending();
  if (player.playing()) return setUserPlaying(false);
  if (range && started && player.at_end() && fed >= listing.total && listing.nextPage < 1) seekTo(range.t0 - 1);
  setUserPlaying(true);
}

function setUserPlaying(play) {
  if (!player) return;
  userPaused = !play;
  if (play) {
    failed = null;
    $('#play-msg').textContent = '';
  } else {
    freeze();
  }
  player.set_playing(play && pendingSeek == null);
  syncToggle();
  showProgress();
  tick();
}

const ICONS = {
  play: '<svg viewBox="0 0 16 16" aria-hidden="true"><path fill="currentColor" d="M4 2.5v11a.5.5 0 0 0 .77.42l8.5-5.5a.5.5 0 0 0 0-.84l-8.5-5.5A.5.5 0 0 0 4 2.5Z"/></svg>',
  pause: '<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="3" y="2" width="3.6" height="12" rx="1" fill="currentColor"/><rect x="9.4" y="2" width="3.6" height="12" rx="1" fill="currentColor"/></svg>',
  cancel: '<svg viewBox="0 0 16 16" aria-hidden="true"><path stroke="currentColor" stroke-width="2.2" stroke-linecap="round" d="M4 4l8 8M12 4l-8 8"/></svg>',
};

function syncToggle() {
  const t = $('#play-toggle');
  const state = pendingSeek != null ? 'cancel' : player?.playing() ? 'pause' : 'play';
  if (t.dataset.state === state) return;
  t.dataset.state = state;
  t.innerHTML = ICONS[state];
  const label = { cancel: 'Cancel loading', pause: 'Pause', play: 'Play' }[state];
  t.setAttribute('aria-label', label);
  t.title = state === 'cancel' ? label : `${label} (Space)`;
  t.setAttribute('aria-pressed', String(state === 'pause'));
}

/** Seconds per day: the chosen one, or (auto) about AUTO_RATE commits a second on average. */
function applySpeed() {
  if (!player) return;
  const v = $('#play-speed').value;
  autoSpeed = v === 'auto';
  spd = +v;
  if (autoSpeed) {
    const days = Math.max(planSpan() / 86400, 1);
    const perDay = Math.max(listing.total, 1) / days;
    spd = Math.min(Math.max(perDay / AUTO_RATE, 0.005), 20);
  }
  player.set_seconds_per_day(spd);
}

const fmtDate = (ts) => new Date(ts * 1000).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
const fmtDateTime = (ts) => new Date(ts * 1000).toLocaleString(undefined, { year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
/** the playhead's label: with the time of day when the history spans only a few days */
const fmtPlayhead = (ts) => (planSpan() < 4 * 86400 ? fmtDateTime(ts) : fmtDate(ts));
// The playhead's date, top left: each part (day, month, year; the time on a short history) in its
// own place, numbers digit by digit. A digit (or the month's word) that changes drops in from
// above, fading in, as the old one drops out below, fading out: 20 to 21 moves only the 1. Updated
// every frame, but the page is only touched when something changes.
// (the date and time, as the commit log shows a commit's: every part drops as it changes)
const dateFmt = new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' });
let dateShape = '', dateParts = [], dateAt = null;

/** The widest each part of a date gets, in the label's own font (px): every day, every month's
 * name in this locale, any year and time digits. */
function datePartWidths(el, fmt) {
  // (measured with the label's own text: its font, its fixed-width digits)
  const probe = document.createElement('span');
  probe.style.cssText = 'position:absolute;visibility:hidden;white-space:pre;font:inherit;font-variant-numeric:tabular-nums';
  el.append(probe);
  const width = (t) => { probe.textContent = t; return probe.getBoundingClientRect().width; };
  const digits = (n) => width('0'.repeat(n));
  const widest = {};
  for (let m = 0; m < 12; m++) {
    for (const d of [1, 28]) {
      for (const p of fmt.formatToParts(new Date(2000, m, d, 23, 59))) {
        if (p.type === 'literal') continue;
        const w = /^\d+$/.test(p.value) ? digits(Math.max(p.value.length, p.type === 'year' ? 4 : 2)) : width(p.value);
        widest[p.type] = Math.max(widest[p.type] ?? 0, w);
      }
    }
  }
  probe.remove();
  return widest;
}

/** A slot showing `text`, which can drop a new value in over the old. */
function dateSlot(text, animate, down) {
  const slot = document.createElement('span');
  slot.className = 'date-slot';
  slot.append(dateVal(text, animate, down));
  return slot;
}
function dateVal(text, animate, down) {
  const v = document.createElement('span');
  v.className = animate ? `date-val in ${down ? 'down' : 'up'}` : 'date-val';
  v.textContent = text;
  return v;
}
/** A slot's new value: dropped in, the old one dropping out; only one at a time (anything still
 * on its way out goes at once). Changing again within a quarter second (fast playback), it just
 * switches: a stack of overlapping drops reads as a smear. */
const DROP_GAP_MS = 250;
function dropInto(slot, text, down) {
  const now = performance.now();
  const quick = now - (slot._changed ?? -Infinity) < DROP_GAP_MS;
  slot._changed = now;
  for (const gone of slot.querySelectorAll('.date-val.out')) gone.remove();
  if (quick) {
    slot.replaceChildren(dateVal(text, false, down));
    return;
  }
  for (const old of slot.querySelectorAll('.date-val')) {
    old.className = `date-val out ${down ? 'down' : 'up'}`;
    old.addEventListener('animationend', () => old.remove(), { once: true });
    setTimeout(() => old.remove(), 600);
  }
  slot.append(dateVal(text, true, down));
}

function showDate(ts) {
  const el = $('#play-date');
  if (ts == null) { el.textContent = ''; dateShape = ''; dateParts = []; return; }
  const fmt = dateFmt;
  const parts = fmt.formatToParts(new Date(ts * 1000));
  // (later in time drops in from above; earlier, after a jump back, rises from below)
  const down = !(dateAt > ts);
  const first = dateAt == null;
  dateAt = ts;
  const shape = parts.map((p) => (p.type === 'literal' ? `'${p.value}'` : p.type)).join(' ');
  if (shape !== dateShape) {
    // (a new layout, e.g. another repository: built afresh, nothing animated)
    dateShape = shape;
    el.textContent = '';
    const widths = datePartWidths(el, fmt);
    dateParts = parts.map((p) => {
      if (p.type === 'literal') {
        // (in its own span: a flex row drops bare whitespace between items)
        const lit = document.createElement('span');
        lit.className = 'date-lit';
        lit.textContent = p.value;
        el.append(lit);
        return null;
      }
      const box = document.createElement('span');
      box.className = /^\d+$/.test(p.value) ? 'date-part num' : 'date-part';
      if (widths[p.type]) box.style.width = `${Math.ceil(widths[p.type] + 1)}px`;
      el.append(box);
      const part = { box, value: '', slots: [] };
      setPart(part, p.value, false, down);
      return part;
    });
    fitTools();
    return;
  }
  parts.forEach((p, i) => {
    const part = dateParts[i];
    if (part && part.value !== p.value) setPart(part, p.value, !first, down);
  });
}

/** A part takes a new value: a number digit by digit (only the changed digits drop; a change of
 * length drops them all), a word as a whole. */
function setPart(part, value, animate, down) {
  const numeric = /^\d+$/.test(value);
  const chars = numeric ? [...value] : [value];
  if (!animate || chars.length !== part.slots.length || !numeric !== !part.numeric) {
    part.box.textContent = '';
    part.slots = chars.map((ch) => { const s = dateSlot(ch, animate, down); part.box.append(s); return { slot: s, ch }; });
  } else {
    chars.forEach((ch, k) => {
      const s = part.slots[k];
      if (s.ch !== ch) { s.ch = ch; dropInto(s.slot, ch, down); }
    });
  }
  part.value = value;
  part.numeric = numeric;
}

/** where the playhead is: before the first commits arrive the player has no clock, so the start */
function playheadTs() {
  if (scrub.down && scrub.ghost != null) return scrub.ghost;
  if (started) return Math.max(player.time(), range.t0);
  return range ? range.t0 : null;
}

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
    if (pendingSeek != null && started && !scrub.down) catchUp();
    // live: the clock follows real time (new commits, stamped as they arrive, play in), and the
    // timeline reaches to now
    if (live && started && pendingSeek == null && !scrub.down) {
      const now = Date.now() / 1000;
      player.advance_to(now);
      if (now > range.t1 + 5) range.t1 = Math.floor(now);
    }
    // playing: keep the next few seconds loaded (the only loading that happens on its own)
    if (started && player.playing() && !userPaused && !scrub.down && pendingSeek == null && !failed) {
      const base = countUpTo(player.time());
      const horizon = player.time() + LOOKAHEAD_S * (86400 / Math.max(spd, 1e-3));
      const g = { ts: horizon, min: base + MIN_AHEAD, max: base + MAX_AHEAD };
      if (g.ts > goal.ts || g.min > goal.min || g.max !== goal.max) aim(g);
    }
    const t0 = performance.now();
    try {
      player.frame(dt);
    } catch (e) {
      $('#play-msg').textContent = `Rendering stopped: ${e?.message ?? e}`;
      return;
    }
    frameMs = frameMs * 0.9 + (performance.now() - t0) * 0.1;
    // a lost or failing GPU draws nothing from then on: rebuild the renderer instead
    const problem = player.gpu_problem();
    if (problem) { recover(problem); return; }
    if (loaderUp && started && player.instance_count() > 0) hideLoader();
    settlePending();
    // (the range bar's window stays where it was put: playing never moves it)
    drawLabels();
    if (rec) {
      recordFrame();
      if (!rec.started) {
        rec.started = true;
        rec.t0 = performance.now();
        rec.recorder.start(1000);
      }
      syncRecordButton();
    }
    syncLiveButton();
    syncLog();
    drawScrub();
    showProgress();
    const at = playheadTs();
    showDate(at);
    const stats =
      `${deps.fmt.format(fed)} of ${deps.fmt.format(listing.total)} commits loaded (${local ? 'read from this computer' : `${deps.fmt.format(fromCache)} from this device, ${deps.fmt.format(spent)} request${spent === 1 ? '' : 's'}`})${slow ? ' · GitHub is slow on part of this history: loading it in smaller pieces' : ''} · ` +
      `${deps.fmt.format(player.live_files())} files · ${deps.fmt.format(player.instance_count())} shapes · ${frameMs.toFixed(1)} ms/frame`;
    if ($('#play-stats').textContent !== stats) $('#play-stats').textContent = stats;
    if (player.at_end() && fed >= listing.total && listing.nextPage < 1 && player.playing() && !scrub.down) {
      player.set_playing(false);
      syncToggle();
      // (a recording ends with the history)
      if (rec) stopRecording();
    }
    // the playhead at the right end (played there, or moved there): live, by itself
    if (!live && started && range && !scrub.down && pendingSeek == null) {
      // (past the last commit, all of it loaded: the timeline's end may be later, where a live
      // session left it)
      const atEnd = player.at_end() && fed >= listing.total && listing.nextPage < 1;
      if (!atEnd) liveOptOut = false;
      else if (!liveOptOut && !player.playing() && liveReady()) setLive(true);
    }
    raf = requestAnimationFrame(loop);
  };
  raf = requestAnimationFrame(loop);
}

// Contributor names over the picture: shown unless the eye is turned off (remembered on this device).
let showNames = true;
try { showNames = localStorage.getItem('gitjourney-names') !== '0'; } catch {}
// Recording: a video of the picture as it plays. Each frame the picture, the contributor names,
// the date and a small mark are copied into a canvas whose stream a MediaRecorder encodes (MP4
// where the browser can, else WebM); stopping saves the file. It stops by itself at the end of
// the history.
let rec = null; // { recorder, chunks, canvas, ctx, mime, t0 }

function recordingType() {
  if (typeof MediaRecorder === 'undefined') return null;
  for (const t of ['video/mp4;codecs=avc1.640028', 'video/mp4;codecs=avc1', 'video/mp4', 'video/webm;codecs=vp9', 'video/webm;codecs=vp8', 'video/webm']) {
    if (MediaRecorder.isTypeSupported(t)) return t;
  }
  return null;
}

function initRecord() {
  const b = $('#rec-toggle');
  const can = !!recordingType() && !!HTMLCanvasElement.prototype.captureStream;
  b.hidden = !can;
  if (can) b.addEventListener('click', () => (rec ? stopRecording() : startRecording()));
}

function startRecording() {
  if (rec || !player || !started) return;
  const mime = recordingType();
  const src = $('#play-canvas');
  const canvas = document.createElement('canvas');
  canvas.width = src.width;
  canvas.height = src.height;
  const ctx = canvas.getContext('2d');
  const stream = canvas.captureStream(60);
  const recorder = new MediaRecorder(stream, { mimeType: mime, videoBitsPerSecond: 10_000_000 });
  const chunks = [];
  recorder.ondataavailable = (e) => { if (e.data.size) chunks.push(e.data); };
  recorder.onstop = () => {
    const type = mime.split(';')[0];
    const blob = new Blob(chunks, { type });
    const slug = String(repo).replace(/[^A-Za-z0-9]+/g, '-');
    const day = new Date().toISOString().slice(0, 10);
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = `${slug}-gitjourney-${day}.${type === 'video/mp4' ? 'mp4' : 'webm'}`;
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 4000);
  };
  // (the encoder starts in the frame loop, once a real frame is in the canvas: copying the
  // picture now, outside a frame, gives a blank first frame)
  rec = { recorder, chunks, canvas, ctx, mime, t0: performance.now(), started: false };
  if (!player.playing()) {
    if (live) setLive(false);
    setUserPlaying(true);
  }
  syncRecordButton();
}

/** Stops a recording and saves the file. */
function stopRecording() {
  if (!rec) return;
  const r = rec;
  rec = null;
  // (stopped before its first frame: nothing to save)
  if (r.started) { try { r.recorder.stop(); } catch {} }
  syncRecordButton();
}

// the gitJourney wordmark, for the logo in a recording's corner
const wordmark = new Image();
wordmark.src = 'brand/gitjourney-dark.svg';

/** This frame into the recording: the picture, the names over it, the date, the logo and repository. */
function recordFrame() {
  if (!rec) return;
  const src = $('#play-canvas'), c = rec.canvas, g = rec.ctx;
  if (c.width !== src.width || c.height !== src.height) { c.width = src.width; c.height = src.height; }
  g.fillStyle = '#090a0e';
  g.fillRect(0, 0, c.width, c.height);
  g.drawImage(src, 0, 0);
  g.drawImage($('#play-labels'), 0, 0, c.width, c.height);
  const k = c.width / Math.max(1, $('#play-stage').clientWidth);
  if (logOpen && !$('#play-log').hidden) drawLogInto(g, k);
  drawDateInto(g, k);
  // the gitJourney logo with the repository beside it: bottom left on a wide picture (the commit
  // log takes the right side, full height); top right on a narrow one (the log takes the bottom)
  g.save();
  g.scale(k, k);
  const wide = getComputedStyle($('.stage-tools')).display !== 'grid';
  const lw = 96, lh = lw * (619 / 2012);
  g.globalAlpha = 0.9;
  g.font = '600 12px system-ui, -apple-system, sans-serif';
  g.fillStyle = 'rgba(255,255,255,0.7)';
  g.shadowColor = '#000';
  g.shadowBlur = 3;
  g.textBaseline = 'middle';
  if (wide) {
    const left = 14, top = c.height / k - 12 - lh;
    if (wordmark.complete && wordmark.naturalWidth) g.drawImage(wordmark, left, top, lw, lh);
    g.textAlign = 'left';
    g.fillText(repo, left + lw + 10, top + lh / 2 + 1);
  } else {
    const right = c.width / k - 14, top = 10;
    if (wordmark.complete && wordmark.naturalWidth) g.drawImage(wordmark, right - lw, top, lw, lh);
    g.textAlign = 'right';
    g.fillText(repo, right - lw - 10, top + lh / 2 + 1);
  }
  g.restore();
}

/** The date, as the page shows it, into the recording: each digit (and the month) at its place
 * this moment, mid-drop and as faded as it is, inside its slot; so the video has the same
 * dropping date as the page. */
function drawDateInto(g, k) {
  const el = $('#play-date');
  const stage = $('#play-stage').getBoundingClientRect();
  const cs = getComputedStyle(el);
  const px = (v) => v * k;
  g.save();
  g.font = `${cs.fontWeight} ${parseFloat(cs.fontSize) * k}px ${cs.fontFamily}`;
  g.fillStyle = '#fff';
  g.shadowColor = '#000';
  g.shadowBlur = 3 * k;
  g.shadowOffsetY = 1 * k;
  g.textBaseline = 'middle';
  const slots = el.querySelectorAll('.date-slot');
  if (!slots.length) {
    const r = el.getBoundingClientRect();
    g.fillText(el.textContent, px(r.left - stage.left), px(r.top - stage.top + r.height / 2));
  }
  // (the separators: the comma, the colon, the spaces)
  for (const lit of el.querySelectorAll('.date-lit')) {
    const r = lit.getBoundingClientRect();
    if (lit.textContent.trim()) g.fillText(lit.textContent, px(r.left - stage.left), px(r.top - stage.top + r.height / 2));
  }
  for (const slot of slots) {
    const sr = slot.getBoundingClientRect();
    g.save();
    g.beginPath();
    g.rect(px(sr.left - stage.left), px(sr.top - stage.top), px(sr.width), px(sr.height));
    g.clip();
    for (const v of slot.children) {
      const vr = v.getBoundingClientRect();
      const alpha = +getComputedStyle(v).opacity;
      if (alpha <= 0.01) continue;
      g.globalAlpha = alpha;
      g.fillText(v.textContent, px(vr.left - stage.left), px(vr.top - stage.top + vr.height / 2));
    }
    g.restore();
  }
  g.restore();
}

/** The commit log, as the page shows it, into the recording: the panel (its blur over the
 * picture, tint, border) and the entries in view, where and as faded as they are on screen.
 * Just the panel: the buttons over the picture stay out of the video. */
function drawLogInto(g, k) {
  const stage = $('#play-stage').getBoundingClientRect();
  const panel = $('#play-log'), box = panel.getBoundingClientRect();
  // (beside the picture, the panel starts under the buttons on screen; they aren't recorded, so
  // in the video it runs the full height: from the top margin, its entries moved up to match,
  // the ones just below its bottom edge coming into view)
  const beside = box.left - stage.left > 20;
  const vTop = beside ? stage.top + 10 : box.top;
  const dy = box.top - vTop;
  const x = (box.left - stage.left) * k, y = (vTop - stage.top) * k, w = box.width * k, h = (box.bottom - vTop) * k, r = 10 * k;
  const round = () => {
    g.beginPath();
    g.moveTo(x + r, y); g.arcTo(x + w, y, x + w, y + h, r); g.arcTo(x + w, y + h, x, y + h, r);
    g.arcTo(x, y + h, x, y, r); g.arcTo(x, y, x + w, y, r); g.closePath();
  };
  g.save();
  round();
  g.clip();
  // (the blur: what's under the panel, copied back blurred; where a browser can't filter, the
  // tint alone)
  if ('filter' in g) {
    g.filter = `blur(${Math.round(14 * k)}px) saturate(1.3)`;
    g.drawImage(g.canvas, x, y, w, h, x, y, w, h);
    g.filter = 'none';
  }
  g.fillStyle = 'rgba(14,16,24,0.62)';
  g.fillRect(x, y, w, h);
  // the entries in view, faded towards the bottom as on screen
  const scroller = panel.querySelector('.log-scroll');
  const fadeTop = vTop + (box.bottom - vTop) * (scroller.classList.contains('at-end') ? 1 : 0.84);
  for (const li of panel.querySelectorAll('li')) {
    const q = li.getBoundingClientRect();
    const rb = { top: q.top - dy, bottom: q.bottom - dy };
    if (rb.bottom < vTop || rb.top > box.bottom) continue;
    const a = li.querySelector('a');
    if (!a) continue;
    let alpha = +getComputedStyle(li).opacity;
    if (rb.top > fadeTop) alpha *= Math.max(0, 1 - (rb.top - fadeTop) / (box.bottom - fadeTop));
    if (alpha <= 0.01) continue;
    g.globalAlpha = alpha;
    const at = (el) => { const q = el.getBoundingClientRect(); return { x: (q.left - stage.left) * k, y: (q.top - dy - stage.top) * k, w: q.width * k, h: q.height * k }; };
    const dot = li.querySelector('.dot'), who = li.querySelector('.who'), when = li.querySelector('.when'), what = li.querySelector('.what');
    const d = at(dot);
    g.fillStyle = dot.style.background;
    g.beginPath();
    g.arc(d.x + d.w / 2, d.y + d.h / 2, d.w / 2, 0, Math.PI * 2);
    g.fill();
    const text = (el, font, colour, align = 'left') => {
      const b = at(el);
      g.font = font;
      g.fillStyle = colour;
      g.textAlign = align;
      g.textBaseline = 'middle';
      let t = el.textContent;
      if (g.measureText(t).width > b.w) { while (t.length > 1 && g.measureText(t + '…').width > b.w) t = t.slice(0, -1); t += '…'; }
      g.fillText(t, align === 'right' ? b.x + b.w : b.x, b.y + b.h / 2);
    };
    text(who, `600 ${12 * k}px system-ui, -apple-system, sans-serif`, who.style.color);
    text(when, `400 ${11 * k}px system-ui, -apple-system, sans-serif`, '#8b90a0', 'right');
    text(what, `400 ${12 * k}px system-ui, -apple-system, sans-serif`, '#b9bdc9');
  }
  g.restore();
  g.save();
  round();
  g.strokeStyle = 'rgba(255,255,255,0.1)';
  g.lineWidth = k;
  g.stroke();
  g.restore();
}

function syncRecordButton() {
  const b = $('#rec-toggle');
  if (!b) return;
  b.setAttribute('aria-pressed', String(!!rec));
  if (rec) {
    const s = Math.floor((performance.now() - rec.t0) / 1000);
    const text = `REC ${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
    const t = b.querySelector('.rec-time');
    if (t.textContent !== text) t.textContent = text;
    b.title = 'Stop recording and save the video';
  } else {
    b.querySelector('.rec-time').textContent = 'Record';
    b.title = 'Record a video of the playback';
  }
}

/** On a narrow picture the text controls (2D/3D/4D, Commits) share the top line with the date
 * when there's room, and go just under it when there isn't. */
function fitTools() {
  const stage = $('#play-stage'), tools = $('.stage-tools');
  if (!stage || !tools) return;
  const narrow = getComputedStyle(tools).display === 'grid';
  let below = false;
  if (narrow) {
    const s = stage.getBoundingClientRect();
    const date = [...$('#play-date').children].reduce((r, c) => Math.max(r, c.getBoundingClientRect().right), s.left);
    const row = $('#play-dim').getBoundingClientRect().width + 6 + $('#log-toggle').getBoundingClientRect().width;
    below = date + 10 > s.right - 10 - row;
  }
  stage.classList.toggle('tools-below', below);
}

/** Full screen: just the picture (date, eye, log and this button stay on it); Esc or the button
 * comes back. Where the browser can't, the button isn't shown. */
function initFullscreen() {
  const b = $('#fs-toggle'), stage = $('#play-stage');
  const can = !!(stage.requestFullscreen || stage.webkitRequestFullscreen);
  b.hidden = !can;
  if (!can) return;
  const current = () => document.fullscreenElement ?? document.webkitFullscreenElement;
  b.addEventListener('click', () => {
    if (current()) (document.exitFullscreen ?? document.webkitExitFullscreen).call(document);
    else (stage.requestFullscreen ?? stage.webkitRequestFullscreen).call(stage).catch?.(() => {});
  });
  const sync = () => {
    const on = current() === stage;
    b.setAttribute('aria-pressed', String(on));
    b.setAttribute('aria-label', on ? 'Leave full screen' : 'Full screen');
    b.title = on ? 'Leave full screen (Esc)' : 'Full screen';
    tick();
  };
  document.addEventListener('fullscreenchange', sync);
  document.addEventListener('webkitfullscreenchange', sync);
}

function initNames() {
  const b = $('#names-toggle');
  const show = () => {
    b.setAttribute('aria-pressed', String(showNames));
    const label = showNames ? 'Hide contributor names' : 'Show contributor names';
    b.setAttribute('aria-label', label);
    b.title = label;
    if (player) drawLabels();
  };
  b.addEventListener('click', () => {
    showNames = !showNames;
    try { localStorage.setItem('gitjourney-names', showNames ? '1' : '0'); } catch {}
    show();
    tick();
  });
  show();
}

// author names and their label widths, by index (an index's name never changes; cleared with the
// history): fetched from wasm and measured once, not every frame
let labelNames = [], labelWidths = [];

function drawLabels() {
  const c = $('#play-labels');
  const ctx = c.getContext('2d');
  const dpr = c.width / Math.max(c.clientWidth, 1);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, c.width, c.height);
  if (!showNames) return;
  ctx.font = '600 12px system-ui, sans-serif';
  ctx.textBaseline = 'middle';
  const v = player.labels();
  for (let i = 0; i < v.length; i += 4) {
    const name = (labelNames[v[i]] ??= player.author_name(v[i]));
    ctx.globalAlpha = v[i + 3];
    ctx.fillStyle = 'rgba(0,0,0,0.55)';
    const w = (labelWidths[v[i]] ??= ctx.measureText(name).width);
    ctx.fillRect(v[i + 1] + 9, v[i + 2] - 8, w + 8, 16);
    ctx.fillStyle = '#fff';
    ctx.fillText(name, v[i + 1] + 13, v[i + 2]);
  }
  ctx.globalAlpha = 1;
}

/** The GPU was lost (sleep, a display change, a driver reset) or failed: a fresh canvas and
 * renderer, the history replayed into it, back at the same moment. */
async function recover(why) {
  if (recovering || !player) return;
  recovering = true;
  console.warn('gitJourney: rebuilding the playback renderer:', why);
  const at = started ? player.time() : null, wasPlaying = player.playing();
  try { player.free(); } catch {}
  player = null;
  creating = null;
  const old = $('#play-canvas'), fresh = old.cloneNode(false);
  old.replaceWith(fresh);
  try {
    await ensurePlayer();
    for (const c of fedLog) player.add_commit(c.ts, c.author, c.paths, Uint8Array.from(c.actions));
    applySpeed();
    if (at != null) player.seek(at);
    player.set_playing(wasPlaying && pendingSeek == null);
    $('#play-msg').textContent = '';
  } catch (e) {
    $('#play-msg').textContent = `The GPU stopped and the playback couldn’t restart: ${e?.message ?? e}`;
  } finally {
    recovering = false;
  }
  syncToggle();
  tick();
}

// ------------------------------------------------------------ 2D / 3D / 4D

// 3D: the tree grows in depth, seen by a camera that turns slowly by itself. 4D: the 2D tree in
// perspective with its recent past trailing behind it into the distance (time is the depth).
// In both, drag on the picture to turn it; pinch (or Ctrl + scroll) to zoom. The choice is
// remembered on this device.
let dim = '2';
try { dim = localStorage.getItem('gitjourney-dim') || (localStorage.getItem('gitjourney-3d') === '1' ? '3' : '2'); } catch {}
if (!['2', '3', '4'].includes(dim)) dim = '2';

function setDim(d) {
  dim = d;
  try { localStorage.setItem('gitjourney-dim', d); } catch {}
  for (const b of document.querySelectorAll('#play-dim button')) b.setAttribute('aria-selected', String(b.dataset.dim === d));
  $('#play-stage').classList.toggle('three-d', d !== '2');
  if (player) {
    player.set_mode3d(d === '3');
    player.set_mode4d(d === '4');
  }
  tick();
}

function initView3d() {
  for (const b of document.querySelectorAll('#play-dim button')) b.addEventListener('click', () => setDim(b.dataset.dim));
  setDim(dim);
  // (on the stage, so they outlive a canvas swapped in by recover)
  const stage = $('#play-stage');
  let turn = null;
  stage.addEventListener('pointerdown', (e) => {
    if (dim === '2' || !player || e.target.id !== 'play-canvas') return;
    turn = { x: e.clientX, y: e.clientY };
    stage.setPointerCapture(e.pointerId);
    $('#play-canvas').classList.add('turning');
  });
  stage.addEventListener('pointermove', (e) => {
    if (!turn || !player) return;
    player.orbit(e.clientX - turn.x, e.clientY - turn.y);
    turn = { x: e.clientX, y: e.clientY };
    tick();
  });
  const end = () => { turn = null; $('#play-canvas').classList.remove('turning'); };
  stage.addEventListener('pointerup', end);
  stage.addEventListener('pointercancel', end);
  // (pinch on a trackpad arrives as Ctrl + wheel; a plain wheel still scrolls the page)
  stage.addEventListener('wheel', (e) => {
    if (dim === '2' || !player || !e.ctrlKey || e.target.id !== 'play-canvas') return;
    e.preventDefault();
    player.zoom_by(Math.exp(-e.deltaY * 0.01));
    tick();
  }, { passive: false });
}

// ------------------------------------------------------------ live

// Live: jump to the latest commit, then the clock follows real time and new commits are asked for
// every 2 min (1 request, plus 1 per new commit). They play in as they arrive. Play, the timeline or the button leave it.
const LIVE_POLL_MS = 120_000;
let live = false, liveTimer = 0, liveBusy = false, liveJumping = false, knownShas = null;
// (turned off at the end by hand: it stays off until the playhead leaves the end and comes back)
let liveOptOut = false;

const LIVE_HELP = 'Live: follow the repository in real time, new commits as they come in';
const LIVE_NEEDS = 'Live needs the whole history at hand: play or move to the end first so it loads.';
/** Live works once the history is loaded to the end. */
function liveReady() {
  return !local && !!(player && started && range) && fed >= listing.total && listing.nextPage < 1;
}
/** The button greyed out, with the reason on hover, while live can't run. */
function syncLiveButton() {
  const btn = $('#play-live');
  if (!btn) return;
  const ready = live || liveReady();
  const title = live ? 'Live: following in real time (click to stop)' : ready ? LIVE_HELP : local ? 'Live follows repositories on GitHub (open the folder again for new commits)' : LIVE_NEEDS;
  if (btn.getAttribute('aria-disabled') !== String(!ready)) btn.setAttribute('aria-disabled', String(!ready));
  if (btn.title !== title) btn.title = title;
}

function setLive(on) {
  if (on === live) return;
  const btn = $('#play-live');
  if (on) {
    if (!liveReady()) {
      if (!local) $('#play-msg').textContent = LIVE_NEEDS;
      return;
    }
    $('#play-msg').textContent = '';
    if (player.playing()) setUserPlaying(false);
    liveJumping = true;
    seekTo(range.t1);
    liveJumping = false;
    live = true;
    pollLive();
    liveTimer = setInterval(pollLive, LIVE_POLL_MS);
  } else {
    live = false;
    clearInterval(liveTimer);
    liveTimer = 0;
  }
  if (btn) btn.setAttribute('aria-pressed', String(live));
  syncLiveButton();
  syncToggle();
  tick();
}

async function pollLive() {
  if (!live || liveBusy || !plan.length) return;
  liveBusy = true;
  const g = gen;
  try {
    const last = plan[plan.length - 1];
    let fresh = [];
    {
      const rate = deps.getRate();
      if (rate && rate.rem < 15) return;
      const since = new Date((last.ts + 1) * 1000).toISOString();
      const r = await deps.gh(`/repos/${repo}/commits?since=${encodeURIComponent(since)}&per_page=20`, { cache: false });
      for (const item of (r.data ?? []).map(entryOf).reverse()) {
        if ((knownShas ??= new Set(plan.map((p) => p.sha))).has(item.sha)) continue;
        const d = await commitFiles(item.sha);
        fresh.push({ sha: item.sha, ts: d.ts ?? item.ts, author: item.author ?? d.author, msg: item.msg, paths: d.paths, actions: d.actions });
      }
    }
    if (g === gen && live) appendLive(fresh);
  } catch (e) {
    console.warn('gitJourney: live check failed:', e);
  } finally {
    liveBusy = false;
  }
}

/** New commits on the end of the history, fed to the player stamped "now" (an author date a
 * little in the past would otherwise land behind the clock and never play). */
function appendLive(commits) {
  knownShas ??= new Set(plan.map((p) => p.sha));
  const now = Math.max(player.time(), Date.now() / 1000);
  let k = plan.length ? plan[plan.length - 1].k : -Infinity;
  let added = 0;
  for (const c of commits) {
    if (!c.sha || knownShas.has(c.sha)) continue;
    knownShas.add(c.sha);
    const ts = Math.max(c.ts, now + added * 0.05);
    k = Math.max(k, ts);
    plan.push({ sha: c.sha, ts, k, author: c.author, msg: c.msg });
    got[plan.length - 1] = { ts, author: c.author, msg: c.msg, paths: c.paths, actions: c.actions };
    added++;
  }
  if (!added) return;
  nextAsk = plan.length;
  listing.total = plan.length;
  range.t1 = Math.max(range.t1, k);
  flush();
}

// ------------------------------------------------------------ the commit log

// A blurred panel over the picture listing the commits as the playhead passes them, newest on
// top: each new one slides in and pushes the rest down. A jump redraws it at once. Opened and
// closed with the triangle (closed at first); the choice is remembered on this device.
const LOG_KEEP = 200;  // entries kept in the panel (it scrolls)
const LOG_BURST = 6;   // at most this many slide in per frame (fast playback): the rest just appear
let logOpen = false;
try { logOpen = localStorage.getItem('gitjourney-log') === '1'; } catch {}
let logNext = 0;       // fedLog index of the next commit to show
let logAt = -Infinity; // the playhead when the log was last synced
// scrolling the log scrubs the history: paused at the commit at the top of the panel (newer ones
// dimmed) until play or the timeline moves the playhead, when the log is redrawn from there
let logHeld = false, logHeldAt = 0, logTouched = 0;

function resetLog() {
  logNext = 0;
  logAt = -Infinity;
  logHeld = false;
  const ol = document.querySelector('#play-log ol');
  if (ol) ol.textContent = '';
}

/** The log panel's inner edge drags it smaller or larger (up to half the picture): the left edge
 * beside the picture, the top edge along the bottom (thin views). Remembered for each layout;
 * arrow keys on the grip work too. */
function initLogResize() {
  const grip = $('#play-log .log-grip'), panel = $('#play-log'), stage = $('#play-stage');
  const along = () => panel.getBoundingClientRect().left - stage.getBoundingClientRect().left < 20; // along the bottom
  try {
    const w = localStorage.getItem('gitjourney-log-w'), h = localStorage.getItem('gitjourney-log-h');
    if (w) stage.style.setProperty('--log-w', w);
    if (h) stage.style.setProperty('--log-h', h);
  } catch {}
  const set = (px) => {
    const s = stage.getBoundingClientRect();
    if (along()) {
      const h = Math.round(Math.min(Math.max(px, 90), s.height / 2));
      stage.style.setProperty('--log-h', `${h}px`);
      try { localStorage.setItem('gitjourney-log-h', `${h}px`); } catch {}
    } else {
      const w = Math.round(Math.min(Math.max(px, 200), s.width / 2));
      stage.style.setProperty('--log-w', `${w}px`);
      try { localStorage.setItem('gitjourney-log-w', `${w}px`); } catch {}
    }
  };
  let drag = false;
  grip.addEventListener('pointerdown', (e) => {
    e.preventDefault();
    e.stopPropagation();
    try { grip.setPointerCapture(e.pointerId); } catch {}
    grip.classList.add('dragging');
    drag = true;
  });
  grip.addEventListener('pointermove', (e) => {
    if (!drag) return;
    const s = stage.getBoundingClientRect();
    // (the panel sits 10 px in from the picture's edge)
    set(along() ? s.bottom - 10 - e.clientY : s.right - 10 - e.clientX);
  });
  const end = () => { drag = false; grip.classList.remove('dragging'); };
  grip.addEventListener('pointerup', end);
  grip.addEventListener('pointercancel', end);
  grip.addEventListener('keydown', (e) => {
    const grow = { ArrowLeft: 1, ArrowUp: 1, ArrowRight: -1, ArrowDown: -1 }[e.key];
    if (!grow) return;
    e.preventDefault();
    const r = panel.getBoundingClientRect();
    set((along() ? r.height : r.width) + grow * 24);
  });
}

function initLog() {
  const t = $('#log-toggle');
  const show = () => {
    t.setAttribute('aria-expanded', String(logOpen));
    t.title = logOpen ? 'Hide the commit log' : 'Show the commit log: each commit as the playhead passes it';
    $('#play-log').hidden = !logOpen;
    if (logOpen) { logAt = -Infinity; syncLog(); }
  };
  // (the fade at the bottom goes once you've scrolled to the end)
  const log = $('#play-log .log-scroll');
  // (only scrolling the user does moves the playhead, not the page's own adjustments)
  const touched = () => { logTouched = performance.now(); };
  for (const e of ['wheel', 'touchstart', 'touchmove', 'pointerdown', 'keydown']) log.addEventListener(e, touched, { passive: true });
  // (any scroll gesture over the log stops the playback, even where the panel can't move:
  // at the top, at the end, or too short to scroll)
  const stop = () => { if (player && player.playing()) setUserPlaying(false); };
  log.addEventListener('wheel', stop, { passive: true });
  log.addEventListener('touchmove', stop, { passive: true });
  log.addEventListener('keydown', (e) => { if (['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' '].includes(e.key)) stop(); });
  log.addEventListener('scroll', () => {
    log.classList.toggle('at-end', log.scrollTop + log.clientHeight >= log.scrollHeight - 2);
    if (performance.now() - logTouched < 1200) scrubFromLog();
  }, { passive: true });
  t.addEventListener('click', () => {
    logOpen = !logOpen;
    try { localStorage.setItem('gitjourney-log', logOpen ? '1' : '0'); } catch {}
    show();
  });
  show();
}

// (a commit's time is its author time, an exact moment: shown in the viewer's time zone, the full
// date, with the zone, on hover)
const logTimeFmt = new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'short', year: 'numeric', hour: 'numeric', minute: '2-digit' });
const logTimeFull = new Intl.DateTimeFormat(undefined, { dateStyle: 'full', timeStyle: 'long' });
const fmtLogTime = (ts) => logTimeFmt.format(new Date(ts * 1000));

function logEntry(i, animate) {
  const c = fedLog[i];
  const li = document.createElement('li');
  if (animate) li.className = 'in';
  const a = document.createElement('a');
  a.href = `https://github.com/${repo}/commit/${c.sha}`;
  a.target = '_blank';
  a.rel = 'noopener';
  const colour = player.author_css(c.author);
  const dot = document.createElement('span'); dot.className = 'dot'; dot.style.background = colour;
  const who = document.createElement('span'); who.className = 'who'; who.style.color = colour; who.textContent = c.author;
  const when = document.createElement('span'); when.className = 'when'; when.textContent = fmtLogTime(c.ts);
  when.title = `Committed ${logTimeFull.format(new Date(c.ts * 1000))} (author time)`;
  const what = document.createElement('span'); what.className = 'what'; what.textContent = c.msg || '(no message)';
  what.title = c.msg;
  a.append(dot, who, when, what);
  li.append(a);
  li.dataset.i = String(i);
  return li;
}

/** How many fed commits the playhead has passed (fedLog is in history order: k never drops). */
function passedCount(at) {
  let lo = 0, hi = fedLog.length;
  while (lo < hi) { const m = (lo + hi) >> 1; if ((fedLog[m].k ?? fedLog[m].ts) <= at) lo = m + 1; else hi = m; }
  return lo;
}

/** The commit at the top of the panel becomes the playhead (paused). */
function scrubFromLog() {
  const box = $('#play-log .log-scroll');
  const items = box.querySelectorAll('li');
  if (!items.length || !player || !started) return;
  const top = box.getBoundingClientRect().top + 4;
  let li = items[0];
  if (box.scrollTop > 2) for (const it of items) { if (it.getBoundingClientRect().bottom > top) { li = it; break; } }
  const i = +li.dataset.i;
  if (!(i >= 0)) return;
  if (player.playing()) setUserPlaying(false);
  logHeld = true;
  logHeldAt = fedLog[i].ts;
  seekTo(fedLog[i].ts, true);
  for (const it of items) it.classList.toggle('ahead', +it.dataset.i > i);
}

function syncLog() {
  if (!logOpen || !player || !started) return;
  if (logHeld) {
    // (play, the timeline or the arrow keys move the playhead away: the log follows again)
    const moved = scrub.pending == null && Math.abs(player.time() - Math.min(Math.max(logHeldAt, range.t0 - 1), range.t1)) > 1;
    if (!player.playing() && !scrub.down && !moved) return;
    logHeld = false;
    logNext = Infinity; // (redraw from the playhead)
  }
  const box = $('#play-log .log-scroll');
  const ol = box.querySelector('ol');
  const at = player.time();
  const upTo = passedCount(at);
  if (at < logAt || upTo < logNext || upTo - logNext > LOG_KEEP * 4) {
    // a jump: the last commits before the playhead, at once, from the top
    const frag = document.createDocumentFragment();
    for (let i = upTo - 1; i >= Math.max(0, upTo - LOG_KEEP); i--) frag.append(logEntry(i, false));
    ol.replaceChildren(frag);
    box.scrollTop = 0;
  } else if (upTo > logNext) {
    // (scrolled down to read: new ones go in above without moving what you're reading)
    const reading = box.scrollTop > 2;
    const before = box.scrollHeight;
    for (let i = logNext; i < upTo; i++) ol.prepend(logEntry(i, !reading && upTo - i <= LOG_BURST));
    while (ol.children.length > LOG_KEEP) ol.lastElementChild.remove();
    if (reading) box.scrollTop += box.scrollHeight - before;
  }
  logNext = upTo;
  logAt = at;
}

// ------------------------------------------------------------ the scrubber

const SCRUB_PAD = 10;

function planRange() {
  return range ? [range.t0, range.t1] : [0, 1];
}
/** what the strip shows: the range bar's window, or all of it */
function viewRange() {
  return view && range ? [view.t0, view.t1] : planRange();
}
/** Sets the strip's window (clamped to the history, at least an hour or 0.5% of it). */
function setView(t0, t1) {
  if (!range) return;
  const [f0, f1] = planRange();
  const min = Math.max(3600, (f1 - f0) * 0.005);
  if (t1 - t0 < min) { const m = (t0 + t1) / 2; t0 = m - min / 2; t1 = m + min / 2; }
  if (t0 < f0) { t1 += f0 - t0; t0 = f0; }
  if (t1 > f1) { t0 -= t1 - f1; t1 = f1; }
  t0 = Math.max(t0, f0);
  view = t0 <= f0 && t1 >= f1 ? null : { t0, t1 };
  drawScrub();
}
function planSpan() {
  const [t0, t1] = planRange();
  return t1 - t0;
}
function xOf(ts, w) {
  const [t0, t1] = viewRange();
  return SCRUB_PAD + ((ts - t0) / (t1 - t0)) * (w - 2 * SCRUB_PAD);
}
function tsAt(x, w) {
  const [t0, t1] = viewRange();
  const f = Math.min(Math.max((x - SCRUB_PAD) / Math.max(w - 2 * SCRUB_PAD, 1), 0), 1);
  return t0 + f * (t1 - t0);
}
/** the time of the last commit in the player (-Infinity: none yet) */
function loadedEnd() {
  return fed > 0 ? plan[fed - 1].k : -Infinity;
}
/** the listed commit nearest `ts`, or null past the listing */
function nearestCommit(ts) {
  if (!plan.length) return null;
  if (listing.nextPage >= 1 && ts > plan[plan.length - 1].k + 86400) return null;
  let lo = 0, hi = plan.length - 1;
  while (lo < hi) { const mid = (lo + hi) >> 1; if (plan[mid].k < ts) lo = mid + 1; else hi = mid; }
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
  if (!player || !range) return;
  if (live && !liveJumping) setLive(false);
  ts = Math.min(Math.max(ts, range.t0 - 1), range.t1);
  // The playhead goes where it is put, quiet stretches and all, also past what has loaded so
  // far: the picture is as of the last commit before it, and commits that come in for before it
  // join it as they land (flush seeks again). The whole history downloads by itself meanwhile.
  scrub.ghost = null;
  if (pendingSeek != null) { pendingSeek = null; applySpeed(); syncToggle(); }
  if (!started) return;
  if (coalesce) { scrub.pending = ts; tick(); return; }
  scrub.pending = null;
  player.seek(ts);
  drawScrub();
  showDate(player.time());
  tick();
}

// The range bar: drag a handle to move that end of the window, drag the window to move it, click
// the bar elsewhere to centre the window there, double-click for the whole history.
let rangeDrag = null;
function initRange() {
  const bar = $('#play-range'), win = $('#play-range-win');
  const tsAtX = (x) => {
    const r = bar.getBoundingClientRect();
    const [f0, f1] = planRange();
    return f0 + (Math.min(Math.max(x - r.left, 0), r.width) / r.width) * (f1 - f0);
  };
  bar.addEventListener('pointerdown', (e) => {
    if (!range) return;
    const [v0, v1] = viewRange();
    const edge = e.target.dataset?.edge;
    let mode = edge ?? (e.target === win ? 'pan' : null);
    if (!mode) {
      // (outside the window: centre it there, then drag it)
      const span = v1 - v0, at = tsAtX(e.clientX);
      setView(at - span / 2, at + span / 2);
      mode = 'pan';
    }
    const [s0, s1] = viewRange();
    rangeDrag = { mode, x: e.clientX, t0: s0, t1: s1 };
    bar.setPointerCapture(e.pointerId);
    win.classList.toggle('dragging', mode === 'pan');
    e.preventDefault();
  });
  bar.addEventListener('pointermove', (e) => {
    if (!rangeDrag) return;
    const r = bar.getBoundingClientRect();
    const [f0, f1] = planRange();
    const dt = ((e.clientX - rangeDrag.x) / r.width) * (f1 - f0);
    const { mode, t0, t1 } = rangeDrag;
    if (mode === 'pan') setView(t0 + dt, t1 + dt);
    else if (mode === 'l') setView(Math.min(t0 + dt, t1 - 1), t1);
    else setView(t0, Math.max(t1 + dt, t0 + 1));
  });
  const end = () => { rangeDrag = null; win.classList.remove('dragging'); };
  bar.addEventListener('pointerup', end);
  bar.addEventListener('pointercancel', end);
  bar.addEventListener('dblclick', () => setView(-Infinity, Infinity));
  new ResizeObserver(() => drawScrub()).observe(bar);
}

function initScrubber() {
  initRange();
  const c = $('#play-scrub');
  const xIn = (e) => e.clientX - c.getBoundingClientRect().left;
  c.addEventListener('pointerdown', (e) => {
    if (!player || !range) return;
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
      player.set_playing(true);
    }
    syncToggle();
    showTip();
  };
  c.addEventListener('pointerup', release);
  c.addEventListener('pointercancel', release);
  c.addEventListener('pointerleave', () => { scrub.hoverX = null; showTip(); if (!raf) drawScrub(); });
  c.addEventListener('keydown', (e) => {
    if (!player || !range) return;
    const [k0, k1] = viewRange();
    const span = k1 - k0;
    const stepBy = (f) => seekTo((scrub.pending ?? pendingSeek ?? playheadTs()) + f * span);
    switch (e.key) {
      case 'ArrowRight': stepBy(e.shiftKey ? 0.1 : 0.01); break;
      case 'ArrowLeft': stepBy(e.shiftKey ? -0.1 : -0.01); break;
      case 'Home': seekTo(range.t0 - 1); break;
      // (End: the end of what has loaded; further is a click or a drag away)
      case 'End': if (fed) seekTo(loadedEnd()); break;
      case ' ': togglePlay(); break;
      default: return;
    }
    e.preventDefault();
  });
  new ResizeObserver(() => drawScrub()).observe(c);
}

function showTip() {
  const tip = $('#play-tip');
  const c = $('#play-scrub');
  if (scrub.hoverX == null || !range) { tip.hidden = true; return; }
  const ts = tsAt(scrub.hoverX, c.clientWidth);
  const near = nearestCommit(ts);
  tip.innerHTML = '<b></b> <span class="muted"></span><span class="msg"></span>';
  tip.querySelector('b').textContent = fmtDateTime(scrub.down && scrub.ghost == null && started ? playheadTs() : ts);
  let note = '';
  if (!loadedThrough(ts)) {
    const listed = listing.nextPage < 1 || (plan.length && plan[plan.length - 1].k >= ts);
    const more = countUpTo(ts) - fed;
    note = ` · ${scrub.down ? 'let go' : 'click'} to load ${listed ? `${deps.fmt.format(more)} more commit${more === 1 ? '' : 's'}` : 'the history'} up to here`;
  }
  const counted = near ? deps.lineCounts?.(near.sha) : null;
  const lines = counted ? ` · +${deps.fmt.format(counted[0])} −${deps.fmt.format(counted[1])}` : '';
  tip.querySelector('.muted').textContent = near ? `· ${near.author}${lines}${note}` : note;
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

/** Commits per bin over [t0, t1]. Best: the commits themselves, when every one is known (a
 * finished listing). Else the tracker's counts, spread over the time they cover: by
 * day where its daily data reaches (the last 12 months), by week before that. */
function densityBins(t0, t1, nb) {
  const bins = new Float64Array(nb);
  const binOf = (ts) => Math.min(nb - 1, Math.max(0, Math.floor(((ts - t0) / (t1 - t0)) * nb)));
  const add = (ts) => { if (ts >= t0 && ts <= t1) bins[binOf(ts)]++; };
  const spread = (from, span, n) => {
    if (!n || from + span <= t0 || from >= t1) return;
    const a = Math.max(from, t0), b = Math.min(from + span, t1);
    const i0 = binOf(a), i1 = binOf(b - 1e-6);
    for (let i = i0; i <= i1; i++) {
      const lo = Math.max(a, t0 + (i / nb) * (t1 - t0)), hi = Math.min(b, t0 + ((i + 1) / nb) * (t1 - t0));
      bins[i] += (n * Math.max(0, hi - lo)) / span;
    }
  };
  const weekly = deps.weekly(), daily = deps.daily();
  if (plan.length && listing.nextPage < 1) {
    for (const cm of plan) add(cm.ts);
  } else if (weekly && weekly.weeksTs.length) {
    const dailyFrom = daily ? daily.startTs : Infinity;
    weekly.weeksTs.forEach((ws, i) => {
      // (weeks the daily data covers are drawn from it instead)
      const end = Math.min(ws + 7 * 86400, dailyFrom);
      if (end > ws) spread(ws, end - ws, (weekly.commits[i] * (end - ws)) / (7 * 86400));
    });
    if (daily) daily.counts.forEach((n, i) => spread(daily.startTs + i * 86400, 86400, n));
  } else {
    for (const cm of plan) add(cm.ts);
  }
  return bins;
}

/** The range bar: the whole history's density, what has loaded, and the strip's window on it. */
function drawRange() {
  const c = $('#play-range-bg');
  const w = c.clientWidth, h = c.clientHeight;
  if (!w || !h || !range) return;
  const dpr = window.devicePixelRatio || 1;
  if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
    c.width = Math.round(w * dpr);
    c.height = Math.round(h * dpr);
  }
  const ctx = c.getContext('2d');
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const { accent, grid, muted, fg } = colours();
  const [f0, f1] = planRange();
  const doneTo = loadedEnd();
  const key = [w, h, dpr, f0, f1, doneTo, plan.length, listing.nextPage, accent, grid].join('|');
  ctx.drawImage(layer(rangeLayer, key, w, h, dpr, (ctx) => {
    ctx.fillStyle = grid;
    ctx.fillRect(0, 0, w, h);
    const nb = Math.max(12, Math.floor(w / 3));
    const bins = densityBins(f0, f1, nb);
    let max = 1;
    for (const b of bins) max = Math.max(max, b);
    const bw = w / nb;
    for (let i = 0; i < nb; i++) {
      if (!bins[i]) continue;
      const bh = Math.max(1, Math.sqrt(bins[i] / max) * (h - 4));
      const loaded = f0 + ((i + 1) / nb) * (f1 - f0) <= doneTo + (f1 - f0) / nb;
      ctx.globalAlpha = loaded ? 0.55 : 0.25;
      ctx.fillStyle = loaded ? accent : muted;
      ctx.fillRect(i * bw, h - 2 - bh, Math.max(1, bw - 0.5), bh);
    }
    ctx.globalAlpha = 1;
  }), 0, 0, w, h);
  // the playhead, as a thin line
  if (player && started) {
    ctx.fillStyle = fg;
    ctx.fillRect(Math.round(((playheadTs() - f0) / (f1 - f0)) * w), 1, 1.5, h - 2);
  }
  const [v0, v1] = viewRange();
  const win = $('#play-range-win');
  const left = `${((v0 - f0) / (f1 - f0)) * 100}%`, width = `${((v1 - v0) / (f1 - f0)) * 100}%`;
  if (win.style.left !== left) win.style.left = left;
  if (win.style.width !== width) win.style.width = width;
}

// The strip and the range bar redraw every frame, but only the playhead (and hover line) move
// most of the time: what's under them (bars, rails, ticks) is drawn once into an offscreen layer
// and copied each frame, redrawn when what it shows changes. The theme's colours are read once.
let themeColours = null;
function colours() {
  if (!themeColours) {
    const cs = getComputedStyle(document.documentElement);
    const v = (n) => cs.getPropertyValue(n).trim();
    themeColours = { accent: v('--accent'), muted: v('--muted'), grid: v('--grid'), fg: v('--fg'), line: v('--line') };
  }
  return themeColours;
}
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => { themeColours = null; });

/** An offscreen layer `w` x `h` CSS px, redrawn by `paint(ctx)` only when `key` changes. */
function layer(store, key, w, h, dpr, paint) {
  if (store.key !== key) {
    const c = (store.canvas ??= document.createElement('canvas'));
    c.width = Math.round(w * dpr);
    c.height = Math.round(h * dpr);
    const ctx = c.getContext('2d');
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    paint(ctx);
    store.key = key;
  }
  return store.canvas;
}
const scrubLayer = {}, rangeLayer = {};
let ariaNow = null;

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
  drawRange();
  const { accent, muted, grid, fg, line } = colours();
  if (!range) {
    ctx.fillStyle = grid;
    ctx.fillRect(0, 0, w, h - 18);
    ctx.fillStyle = muted;
    ctx.font = '12px system-ui, sans-serif';
    ctx.textBaseline = 'middle';
    ctx.fillText('Listing commits…', SCRUB_PAD, (h - 18) / 2);
    return;
  }
  const [t0, t1] = viewRange();
  const top = 6, barsH = h - 18 - top - 4, base = top + barsH;
  const doneTo = loadedEnd();
  const headed = pendingSeek ?? (nextAsk > fed ? plan[nextAsk - 1].k : null);
  const key = [w, h, dpr, t0, t1, doneTo, headed, plan.length, listing.nextPage, accent, grid].join('|');
  ctx.drawImage(layer(scrubLayer, key, w, h, dpr, (ctx) => {
    ctx.fillStyle = grid;
    ctx.fillRect(0, 0, w, h - 18);
    // commit density over the window: loaded bins bright, the rest dim
    const nb = Math.max(12, Math.floor((w - 2 * SCRUB_PAD) / 4));
    const bins = densityBins(t0, t1, nb);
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
      ctx.fillRect(SCRUB_PAD, base + 1, Math.min(Math.max(0, xOf(doneTo, w) - SCRUB_PAD), w - 2 * SCRUB_PAD), 3);
    }
    // what is on its way: the rail from the loaded end to where the loader is headed, faint
    if (headed != null && headed > doneTo) {
      const from = doneTo > -Infinity ? xOf(doneTo, w) : SCRUB_PAD;
      ctx.globalAlpha = 0.4;
      ctx.fillStyle = accent;
      ctx.fillRect(from, base + 1, Math.max(2, xOf(headed, w) - from), 3);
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
  }), 0, 0, w, h);

  // hover line
  if (scrub.hoverX != null && !scrub.down) {
    ctx.fillStyle = muted;
    ctx.globalAlpha = 0.6;
    ctx.fillRect(Math.round(scrub.hoverX), top, 1, barsH);
    ctx.globalAlpha = 1;
  }
  // the playhead (one: where the picture is, or where a drag is)
  if (player && (started || (scrub.down && scrub.ghost != null)) && playheadTs() >= t0 && playheadTs() <= t1) {
    const now = playheadTs();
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
    ctx.globalAlpha = 1;
    // (for screen readers; only touched when it changes, to the minute)
    const aria = `${Math.round(t0)}|${Math.round(t1)}|${Math.floor(now / 60)}`;
    if (aria !== ariaNow) {
      ariaNow = aria;
      c.setAttribute('aria-valuemin', String(Math.round(t0)));
      c.setAttribute('aria-valuemax', String(Math.round(t1)));
      c.setAttribute('aria-valuenow', String(Math.round(now)));
      c.setAttribute('aria-valuetext', fmtDateTime(now));
    }
  }
}

// ------------------------------------------------------------ for gitFighter

/** The history as far as it has come in, oldest first: what the renderer has been given (gitFighter
 *  replays it; `paths` '\n'-separated, as the renderers take them). `gen` changes with another repository. */
export function fightHistory(from = 0) {
  const out = [];
  for (let i = from; i < fedLog.length; i++) {
    const c = fedLog[i];
    out.push({ sha: c.sha, ts: c.ts, author: c.author, msg: c.msg ?? '', paths: c.paths ?? '', actions: c.actions ?? [], rebased: !!c.rebased });
  }
  const done = mapped && feedAt < 0 && fed >= plan.length && plan.length > 0;
  return { gen, repo, commits: out, upTo: fedLog.length, done, total: Math.max(listing.total, plan.length) };
}

/** What downloading the whole history would cost, for gitFighter to ask before it does: whether
 *  it's started already or saved on this device (then little is asked), about how many commits and
 *  GitHub requests it is, and how many requests are left this hour (null: not known yet). */
export async function historyCost() {
  if (!repo || !deps) return null;
  const started = !!local || plan.length > 0 || $('#play-load').disabled;
  const saved = !!(await cacheGet(`map:${repo.toLowerCase()}`));
  const w = deps.weekly?.();
  const commits = w ? w.commits.reduce((n, c) => n + c, 0) : 0;
  return { started, saved, commits, requests: estimate(commits), left: deps.getRate()?.rem ?? null, token: deps.hasToken() };
}

/** Starts the playback's download if it hasn't started (gitFighter needs the history too). */
export function ensureHistory() {
  if (repo && !plan.length && !$('#play-load').disabled) load();
}
