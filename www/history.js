// A repository's history: every commit on its default branch with the files it touched, oldest
// first, downloaded once and kept in this browser. The history playback (playback.js) and gitFighter
// (fighter.js) both take their commits from here, so it downloads once for both, and gitFighter
// doesn't need the playback's renderer to get it.
//
// The loader itself is Rust (core/src/history.rs, run in the page through viz/src/history.rs): how
// the history is mapped, cut into chunks, split when GitHub won't give a chunk whole, and the brakes
// on what it asks. This file is its I/O, the "shell": GitHub (through the tracker's `gh`, which
// counts the hour's requests), this device's saved copy (IndexedDB, the same keys and values the
// loader has always saved, so what's saved from earlier visits still counts), and the clock.

let deps = null; // { gh, fmt, getRate, hasToken, weekly }
export function initHistory(d) { deps = d; }

let vizReady = null;
/** The renderers' wasm (the playback's, gitFighter's, and the loader's), fetched and started once:
 *  two inits at the same moment would each start their own instance and break the other's callbacks. */
export function loadViz() {
  vizReady ??= (async () => {
    const m = await import('./viz/gitjourney_viz.js');
    await m.default();
    return m;
  })().catch((e) => { vizReady = null; throw e; });
  return vizReady;
}

// ------------------------------------------------------------ the device's copy (IndexedDB)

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
export async function cacheGet(key) {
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
export async function cachePut(key, value) {
  memo.set(key, value);
  const d = await db();
  if (!d) return;
  try { d.transaction('commits', 'readwrite').objectStore('commits').put(value, key); } catch {}
}

// ------------------------------------------------------------ GitHub's answers, plainly

const PATCH = 'application/vnd.github.patch';
// Streamed with O(1) memory: allow up to 80 MB total so heavy 600-commit patches (e.g. solidcore's
// 45 MB / 599 commits) finish in 1 request, while aborting if any single commit exceeds 12 MB!
const PATCH_MAX = 80e6;
const PATCH_COMMIT_MAX = 12e6;

/** Adaptive chunk size (pages of 100 commits) matching core/src/history.rs's `step_for`. */
export const stepFor = (commits) => (commits > 8000 ? 8 : commits > 1800 ? 6 : 3);
/** GitHub requests a whole history should take: a map step and a patch per adaptive chunk, and a few. */
export const estimate = (commits) => Math.max(1, Math.ceil(commits / (stepFor(commits) * 100))) * 2 + 2;

function lastPageOf(link) {
  const m = /[?&]page=(\d+)>;\s*rel="last"/.exec(link ?? '');
  return m ? +m[1] : 1;
}

/** Each author's GitHub picture (by the git name they commit as), as GitHub's listings gave it:
 *  only GitHub's own avatar host, the one the page's CSP lets in. */
const faces = new Map();
function noteFace(name, url) {
  if (!name || typeof url !== 'string' || faces.has(name)) return;
  try { if (new URL(url).host === 'avatars.githubusercontent.com') faces.set(name, url); } catch { /* (not a URL) */ }
}
/** A commit author's GitHub picture, if a listing has given one. */
export function faceOf(name) {
  return faces.get(name) ?? null;
}
export { noteFace };
/** A listed commit, as the loader takes it: { sha, ts, author, msg, parents } (from GitHub's JSON,
 *  as the map and its parts were saved, or already plain). */
function itemOf(c) {
  if (!c) return null;
  if (c.commit) {
    noteFace(c.commit.author?.name ?? c.author?.login, c.author?.avatar_url);
    return {
      sha: c.sha,
      ts: Date.parse(c.commit.author?.date ?? c.commit.committer?.date ?? '') / 1000,
      // (git's author name, as the patches give it: one name per person throughout)
      author: c.commit.author?.name ?? c.author?.login ?? 'unknown',
      msg: (c.commit.message ?? '').split('\n')[0],
      parents: (c.parents ?? []).map((p) => p.sha),
    };
  }
  return { sha: c.sha, ts: c.ts ?? NaN, author: c.author ?? 'unknown', msg: c.msg ?? '', parents: c.parents ?? [] };
}
/** …and back to GitHub's shape to be saved, as it always was (an older page reads it too). */
function rawOf(c) {
  const date = Number.isFinite(c.ts) ? new Date(c.ts * 1000).toISOString() : undefined;
  const face = faces.get(c.author);
  return { sha: c.sha, commit: { author: { name: c.author, date }, message: c.msg }, ...(face ? { author: { avatar_url: face } } : {}), parents: (c.parents ?? []).map((sha) => ({ sha })) };
}

/** A commit's own answer → its files (renames are a removal and an addition). */
function strip(c) {
  const when = Date.parse(c.commit?.author?.date ?? c.commit?.committer?.date ?? '');
  const author = c.commit?.author?.name ?? c.author?.login ?? 'unknown';
  const paths = [], actions = [];
  for (const f of c.files ?? []) {
    if (f.status === 'renamed' && f.previous_filename) {
      paths.push(f.previous_filename); actions.push(2);
      paths.push(f.filename); actions.push(0);
    } else {
      paths.push(f.filename); actions.push(f.status === 'added' ? 0 : f.status === 'removed' ? 2 : 1);
    }
  }
  return { ts: Number.isNaN(when) ? null : when / 1000, author, paths: paths.join('\n'), actions };
}

/** A commit's files ({ ts, author, paths ('\n'-separated), actions, cached }): from this device if
 *  it has them, else one request. */
export async function commitFiles(repo, sha) {
  const key = `${repo}@${sha}`;
  const hit = await cacheGet(key);
  if (hit) return { ...hit, cached: true };
  const r = await deps.gh(`/repos/${repo}/commits/${sha}`, { cache: false });
  const d = strip(r.data);
  cachePut(key, d);
  return d;
}

/** The shell the Rust loader calls: each answer a promise; a failure { status, message } (no
 *  status: no answer at all, or the hour's requests used up). */
function shellFor(s) {
  const { repo } = s;
  const gh = async (path, opts) => {
    try {
      return await deps.gh(path, { cache: false, ...opts });
    } catch (e) {
      throw { status: e?.status, message: e instanceof TypeError ? `Failed to fetch (${e.message})` : e?.message ?? String(e) };
    }
  };
  // (a patch's commits are handed on as they stream in, a few times a second)
  let nudge = 0;
  const feedSoon = () => {
    if (nudge) return;
    nudge = setTimeout(() => { nudge = 0; if (s === cur) s.load?.feed(); }, 200);
  };
  const listMemo = new Map();
  return {
    async list(sha, page) {
      const k = `${sha || ''}:${page}`;
      if (listMemo.has(k)) return listMemo.get(k);
      const r = await gh(`/repos/${repo}/commits?${sha ? `sha=${sha}&` : ''}per_page=100${page > 1 || sha ? `&page=${page}` : ''}`);
      const res = { items: (Array.isArray(r.data) ? r.data : []).map(itemOf), last: lastPageOf(r.link) };
      listMemo.set(k, res);
      return res;
    },
    async compare(base, head) {
      const r = await gh(`/repos/${repo}/compare/${base}...${head}?per_page=1`);
      return { status: r.data?.status ?? '', total: r.data?.total_commits, mergeBase: r.data?.merge_base_commit?.sha };
    },
    async compareList(base, head, page) {
      const r = await gh(`/repos/${repo}/compare/${base}...${head}?per_page=100&page=${page}`);
      return (r.data?.commits ?? []).map(itemOf);
    },
    async patch(base, head, onText) {
      let sinceCommit = 0;
      await gh(`/repos/${repo}/compare/${base}...${head}`, {
        accept: PATCH,
        text: true,
        maxBytes: PATCH_MAX,
        onText: (t) => {
          onText(t);
          feedSoon();
          if (/(?:^|\n)From [0-9a-f]{40} /.test(t)) sinceCommit = 0;
          else sinceCommit += t.length;
          if (sinceCommit > PATCH_COMMIT_MAX) return false;
        },
      });
    },
    async commit(sha) {
      try {
        return await commitFiles(repo, sha);
      } catch (e) {
        throw { status: e?.status, message: e instanceof TypeError ? `Failed to fetch (${e.message})` : e?.message ?? String(e) };
      }
    },
    async get(key) {
      const v = await cacheGet(key);
      if (!v) return null;
      if (v.chain) return { chain: v.chain, tail: itemOf(v.tail) };
      if (v.parts) return { parts: v.parts, adds: (v.adds ?? []).map(itemOf) };
      return v;
    },
    put(key, v) {
      if (s !== cur) return;
      if (v.chain) v = { chain: v.chain, tail: rawOf(v.tail) };
      else if (v.parts) v = v.adds?.length ? { parts: v.parts, adds: v.adds.map(rawOf) } : { parts: v.parts };
      cachePut(key, v);
    },
    sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
    commits(batch) {
      if (s !== cur) return;
      const from = s.commits.length;
      for (const c of batch) s.commits.push(c);
      s.progress = s.load.progress();
      tell({ from, commits: batch, progress: s.progress });
    },
    progress() {
      if (s !== cur || !s.load) return;
      s.progress = s.load.progress();
      tell({ from: s.commits.length, commits: [], progress: s.progress });
    },
  };
}

// ------------------------------------------------------------ the history, shared

// the repository shown, and its history so far: { repo, gen, local, load (the wasm loader), commits
// (as handed on: { sha, ts, author, msg, paths ('\n'-separated), actions, rebased }), progress }
let cur = null;
let gen = 0;
const listeners = new Set();
function tell(e) {
  for (const f of listeners) {
    try { f(e); } catch (err) { console.error('gitJourney: a history listener failed:', err); }
  }
}

const NOTHING = { mapped: false, done: false, total: 0, loaded: 0, t0: 0, t1: 0, chunksLeft: 0, requests: 0, fromDevice: 0, skipped: 0, slow: 0, mapping: 0, failed: null };

function fresh(repo, local = null) {
  cur?.load?.cancel();
  gen++;
  cur = { repo, gen, local, load: null, starting: null, commits: [], progress: { ...NOTHING } };
  tell({ reset: true, from: 0, commits: [], progress: cur.progress });
}

/** Another repository is shown (nothing is asked until the history is wanted). */
export function setHistoryRepo(repo) {
  if (cur && cur.repo === repo && !cur.local) return;
  fresh(repo);
}

/** A local repository's whole history (read on this computer): here at once, nothing asked. */
export function setHistoryLocal(name, commits) {
  fresh(`${name} (local)`, commits);
  return startHistory();
}

/** Starts the download if it hasn't started, or carries on after a stop (the hour's requests, the
 *  network). */
export function startHistory() {
  const s = cur;
  if (!s || !deps) return Promise.resolve();
  if (s.load) {
    if (s.progress.failed) {
      s.progress = { ...s.progress, failed: null };
      s.load.resume();
    }
    return Promise.resolve();
  }
  s.starting ??= (async () => {
    const viz = await loadViz();
    if (s !== cur) return;
    s.load = new viz.HistoryLoad(s.repo, shellFor(s));
    if (s.local) s.load.local(s.local);
    else s.load.start();
  })().catch((e) => {
    s.starting = null;
    if (s === cur) {
      s.progress = { ...s.progress, failed: `The history loader could not start: ${e?.message ?? e}` };
      tell({ from: s.commits.length, commits: [], progress: s.progress });
    }
  });
  return s.starting;
}

/** Hears of the history: `f({ reset, from, commits, progress })` with each step (the commits
 *  handed on since, from index `from`); at once with all of it so far. Returns the way to stop. */
export function onHistory(f) {
  listeners.add(f);
  if (cur) f({ reset: true, from: 0, commits: cur.commits.slice(), progress: cur.progress });
  return () => listeners.delete(f);
}

/** Where it stands. */
export function historyState() {
  return cur ? { repo: cur.repo, gen: cur.gen, local: !!cur.local, started: !!(cur.load || cur.starting), count: cur.commits.length, ...cur.progress } : null;
}

/** New commits on the end (live). */
export function appendHistory(commits) {
  cur?.load?.append(commits);
}

/** The history as far as it has come in, from `from` on (gitFighter replays it): `gen` changes with
 *  another repository. */
export function fightHistory(from = 0) {
  if (!cur) return { gen: 0, repo: '', commits: [], upTo: 0, done: false, total: 0 };
  const p = cur.progress;
  return { gen: cur.gen, repo: cur.repo, commits: cur.commits.slice(from), upTo: cur.commits.length, done: p.done && cur.commits.length > 0, total: Math.max(p.total, cur.commits.length) };
}

/** What downloading the whole history would cost, for gitFighter to ask before it does: whether
 *  it's started already or saved on this device (then little is asked), about how many commits and
 *  GitHub requests it is, and how many requests are left this hour (null: not known yet). */
export async function historyCost() {
  if (!cur || !deps) return null;
  const started = !!(cur.local || cur.load || cur.starting);
  const saved = !!(await cacheGet(`map:${cur.repo.toLowerCase()}`));
  const w = deps.weekly?.();
  const commits = w ? w.commits.reduce((n, c) => n + c, 0) : 0;
  return { started, saved, commits, requests: estimate(commits), left: deps.getRate()?.rem ?? null, token: deps.hasToken() };
}

/** Starts the history if it hasn't started (gitFighter needs it too). */
export function ensureHistory() {
  return startHistory();
}
