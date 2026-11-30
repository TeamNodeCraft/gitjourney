// GitHub tracker: fetches a public repo's stats from the GitHub API, builds its timeline in wasm
// (gitjourney_web.wasm: timeline_build, see core/src/timeline.rs) and draws it on a canvas.

import { initPlayback, resetPlayback, playbackTokenChanged, playLocal } from './playback.js';
import { onHistory } from './history.js';
import { initFighter, resetFighter } from './fighter.js';
import { gitDirFromHandle, gitDirFromFiles, filesFromDrop, readHistory } from './localgit.js';
import { exportReport, exportCsv, exportImage, exportArcade, shapeOf } from './board-export.js';

const $ = (s) => document.querySelector(s);
const API = 'https://api.github.com';
const CACHE_MS = 60 * 60 * 1000; // GitHub's answers, kept on this device for an hour
const LANES = 12; // contributor rows drawn
// the wasm result's layout (Timeline::encode)
const HEADER = 8, WEEK_FIELDS = 7, CONTRIB_FIELDS = 6; // (Timeline::encode: keep in step with core/src/timeline.rs)
const WEEK_S = 7 * 86400;
const ENTRY_FIELDS = 5; // a leaderboard entry (timeline::encode_board)
const BOARD_TOP = 25; // rows shown before "Show all"
// the leaderboard's period: mode, and the week / month index per mode
const board = { mode: 'week', week: 0, month: 0, showAll: false, open: null };
// the commit list under the leaderboard: which period (and author) it shows, and its rows
const commits = { key: null, author: null, items: null, capped: false, loading: false };

let wasm = null;
let model = null; // the shown repo: { repo, weeksTs, tl, packed, contribs, releases, hasChurn, timing }
let layout = null; // the last drawing's geometry, for hover
let rate = null; // the API's rate-limit headers, last seen

const fmt = new Intl.NumberFormat();
const compact = new Intl.NumberFormat(undefined, { notation: 'compact', maximumFractionDigits: 1 });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const dateStr = (ts, opts = { year: 'numeric', month: 'short', day: 'numeric' }) => new Date(ts * 1000).toLocaleDateString(undefined, opts);

function setStatus(text, error = false) {
  const s = $('#status');
  s.textContent = text;
  s.classList.toggle('error', error);
}

/** While loading: just the git-pipes throbber (the playback loader's), its words for screen readers only. */
const THROBBER = `<svg class="pl-graph" viewBox="0 0 160 34" role="img">
  <path class="pl-line" d="M8 24 H152" /><path class="pl-branch" d="M44 24 C56 24 56 8 68 8 H104 C116 8 116 24 128 24" />
  <circle class="pl-dot main" style="--i:0" cx="8" cy="24" r="4" /><circle class="pl-dot main" style="--i:1" cx="26" cy="24" r="4" />
  <circle class="pl-dot main" style="--i:2" cx="44" cy="24" r="4" /><circle class="pl-dot side" style="--i:3" cx="68" cy="8" r="4" />
  <circle class="pl-dot main" style="--i:3.5" cx="86" cy="24" r="4" /><circle class="pl-dot side" style="--i:4.5" cx="104" cy="8" r="4" />
  <circle class="pl-dot main" style="--i:5.5" cx="128" cy="24" r="4" /><circle class="pl-dot main" style="--i:6.5" cx="152" cy="24" r="4" />
</svg>`;
function setBusy(label) {
  const s = $('#status');
  s.classList.remove('error');
  s.innerHTML = THROBBER;
  s.firstElementChild.setAttribute('aria-label', label);
}

/** "owner/repo" from an address: owner/repo, github.com/owner/repo/..., https://…, git@github.com:owner/repo.git */
export function parseRepo(input) {
  const s = input.trim().replace(/\/+$/, '').replace(/\.git$/i, '');
  const m =
    s.match(/^(?:https?:\/\/)?(?:www\.)?github\.com\/([\w.-]+)\/([\w.-]+)/i) ||
    s.match(/^(?:ssh:\/\/)?git@github\.com[:/]([\w.-]+)\/([\w.-]+)/i) ||
    s.match(/^([\w.-]+)\/([\w.-]+)$/);
  return m ? `${m[1]}/${m[2]}` : null;
}

// ------------------------------------------------------------ GitHub token (optional, the visitor's own)

// Each visitor may add their own token: GitHub then allows 5,000 requests an hour instead of 60.
// It is sent only to api.github.com, kept in sessionStorage (this tab) or, when they ask, in
// localStorage (this device), and never written into the page or a URL.
const TOKEN_KEY = 'gh-token';
let token = '';
try { token = sessionStorage.getItem(TOKEN_KEY) || localStorage.getItem(TOKEN_KEY) || ''; } catch {}

function storeToken(value, remember) {
  token = value;
  try {
    sessionStorage.removeItem(TOKEN_KEY);
    localStorage.removeItem(TOKEN_KEY);
    if (value) (remember ? localStorage : sessionStorage).setItem(TOKEN_KEY, value);
  } catch {}
}

function apiHeaders(t = token) {
  const h = { Accept: 'application/vnd.github+json', 'X-GitHub-Api-Version': '2022-11-28' };
  if (t) h.Authorization = `Bearer ${t}`;
  return h;
}

function tokenRemembered() {
  try { return !!localStorage.getItem(TOKEN_KEY); } catch { return false; }
}

function showTokenState() {
  const state = $('#token-state');
  state.innerHTML = '';
  const s = document.createElement('span');
  if (token) {
    s.className = 'on';
    s.textContent = rate && rate.limit > 60 ? `Using your GitHub token · ${fmt.format(rate.rem)}/${fmt.format(rate.limit)} requests left this hour.` : 'Using your GitHub token.';
  } else {
    s.textContent = rate ? `No token: ${rate.rem}/${rate.limit} requests left this hour.` : 'No token: 60 requests an hour.';
  }
  state.append(s);
  $('#token-toggle').textContent = token ? 'Change' : 'Add a token';
  playbackTokenChanged();
  $('#token-clear').disabled = !token;
}

/** Checks a token with GitHub (/rate_limit costs nothing) before keeping it. */
async function saveTokenFromForm() {
  const value = $('#token-input').value.trim();
  const msg = $('#token-msg');
  msg.className = 'small';
  if (!value) { msg.textContent = 'Paste a token first.'; msg.classList.add('err'); return; }
  if (!/^[A-Za-z0-9_]{20,255}$/.test(value)) { msg.textContent = 'That doesn’t look like a GitHub token.'; msg.classList.add('err'); return; }
  $('#token-save').disabled = true;
  msg.textContent = 'Checking with GitHub…';
  try {
    const r = await fetch(API + '/rate_limit', { headers: apiHeaders(value), cache: 'no-store' });
    if (r.status === 401) throw new Error('GitHub rejected this token (wrong, expired or revoked).');
    if (!r.ok) throw new Error(`GitHub could not check the token (${r.status}).`);
    const core = (await r.json()).resources?.core;
    storeToken(value, $('#token-remember').checked);
    if (core) rate = { rem: core.remaining, limit: core.limit, reset: core.reset };
    $('#token-input').value = '';
    msg.textContent = core ? `Saved. ${fmt.format(core.remaining)} of ${fmt.format(core.limit)} requests left this hour.` : 'Saved.';
    msg.classList.add('ok');
    showTokenState();
    if (model) showTiming();
  } catch (e) {
    msg.textContent = e.message || String(e);
    msg.classList.add('err');
  } finally {
    $('#token-save').disabled = false;
  }
}

// ------------------------------------------------------------ GitHub API

// (in IndexedDB, so a new tab, a reload or a later visit within the hour asks GitHub nothing
// again; a copy in memory for this page)
const answers = new Map();
const answersDb = (() => {
  let p = null;
  return () => (p ??= new Promise((resolve) => {
    try {
      const r = indexedDB.open('gitjourney-api', 1);
      r.onupgradeneeded = () => r.result.createObjectStore('answers');
      r.onsuccess = () => resolve(r.result);
      r.onerror = r.onblocked = () => resolve(null);
    } catch { resolve(null); }
  }));
})();
async function cacheEntry(key) {
  let c = answers.get(key);
  if (!c) {
    const d = await answersDb();
    if (d) {
      c = await new Promise((resolve) => {
        try {
          const q = d.transaction('answers').objectStore('answers').get(key);
          q.onsuccess = () => resolve(q.result);
          q.onerror = () => resolve(undefined);
        } catch { resolve(undefined); }
      });
      if (c) answers.set(key, c);
    }
  }
  return c;
}
async function cacheSet(key, d, etag = null) {
  const c = { t: Date.now(), etag, d };
  answers.set(key, c);
  const db = await answersDb();
  if (!db) return;
  try {
    const st = db.transaction('answers', 'readwrite').objectStore('answers');
    st.put(c, key);
    // (keep stale entries with an ETag for up to 7 days so conditional 304 checks cost 0 quota!)
    if (Math.random() < 0.05) {
      const q = st.openCursor();
      q.onsuccess = () => {
        const cur = q.result;
        if (!cur) return;
        const maxAge = cur.value.etag ? 7 * 86400 * 1000 : CACHE_MS;
        if (Date.now() - cur.value.t >= maxAge) cur.delete();
        cur.continue();
      };
    }
  } catch {}
}

/** GET path; `stats` endpoints answer 202 while GitHub computes them: retried with backoff. */
// (`accept`: another media type, such as a compare's patch; `text`: the answer as text, not JSON)
// (`maxBytes`: a text answer read as it streams in, given up past this size: status 413;
// `onText`: handed the text piece by piece as it arrives, instead of all of it at the end)
async function gh(path, { stats = false, onWait, cache = true, accept = null, text = false, maxBytes = 0, onText = null } = {}) {
  const key = 'gh:' + path;
  const entry = cache ? await cacheEntry(key) : undefined;
  if (entry && Date.now() - entry.t < CACHE_MS) return { data: entry.d, cached: true, requests: 0 };
  let requests = 0;
  for (let attempt = 0; ; attempt++) {
    const headers = apiHeaders();
    if (accept) headers.Accept = accept;
    // Conditional request via ETag: GitHub's 304 Not Modified costs ZERO rate-limit quota!
    if (cache && entry?.etag) headers['If-None-Match'] = entry.etag;
    const ctl = maxBytes || onText ? new AbortController() : null;
    const r = await fetch(API + path, { headers, signal: ctl?.signal });
    const rem = r.headers.get('x-ratelimit-remaining');
    if (rem !== null) {
      rate = { rem: +rem, limit: +r.headers.get('x-ratelimit-limit'), reset: +r.headers.get('x-ratelimit-reset') };
      showTokenState();
    }
    if (r.status === 304 && entry) {
      cacheSet(key, entry.d, r.headers.get('etag') || entry.etag);
      return { data: entry.d, cached: true, requests: 0 };
    }
    requests++;
    if (r.status === 202 && stats) {
      if (attempt >= 4) throw new Error('GitHub is still computing this repo’s stats. Try again in a minute.');
      onWait?.(attempt);
      await sleep([2500, 4500, 7000, 10000][attempt] ?? 10000);
      continue;
    }
    if (r.status === 204) return { data: [], cached: false, requests };
    if (r.status === 401 && token) throw new Error('GitHub rejected your saved token (expired or revoked). Remove it or add a new one.');
    if (r.status === 404) {
      const err = new Error(/\/compare\//.test(path) ? 'GitHub found no common ancestor for that comparison.' : 'Repository not found (it may be private).');
      err.status = 404;
      throw err;
    }
    if (r.status === 403 || r.status === 429) {
      throw new Error(rate && rate.rem === 0
        ? (token
          ? `GitHub API rate limit reached (${fmt.format(rate.limit)}/hour). It resets at ${new Date(rate.reset * 1000).toLocaleTimeString()}.`
          : `GitHub’s limit of ${rate.limit} requests an hour without a token is used up. It resets at ${new Date(rate.reset * 1000).toLocaleTimeString()}. Add a token to get 5,000 an hour.`)
        : `GitHub refused the request (${r.status}).`);
    }
    if (!r.ok) {
      // (422 on a compare: too big or too slow for GitHub to make; the caller asks for less)
      const err = new Error(r.status === 422 ? `GitHub could not make that comparison (${(await r.text()).slice(0, 120)}).` : `GitHub API error ${r.status}.`);
      err.status = r.status;
      throw err;
    }
    let data;
    if (text && (maxBytes || onText) && r.body) {
      const reader = r.body.getReader(), parts = [];
      const dec = onText ? new TextDecoder() : null;
      let n = 0;
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        n += value.length;
        if (maxBytes && n > maxBytes) {
          ctl.abort();
          throw Object.assign(new Error(`GitHub's answer passed ${Math.round(maxBytes / 1e6)} MB.`), { status: 413 });
        }
        if (dec) {
          if (onText(dec.decode(value, { stream: true })) === false) {
            ctl.abort();
            throw Object.assign(new Error('A single commit patch exceeded the size limit.'), { status: 413 });
          }
        } else parts.push(value);
      }
      if (dec) { onText(dec.decode()); data = ''; } else data = await new Blob(parts).text();
    } else data = text ? await r.text() : await r.json();
    if (cache) cacheSet(key, data, r.headers.get('etag'));
    return { data, cached: false, requests, link: r.headers.get('link') };
  }
}

// ------------------------------------------------------------ processing (wasm)

/** Per-contributor weeks → one week axis and the packed u32s timeline_build reads. */
function pack(contribs) {
  const all = new Set();
  for (const c of contribs) for (const w of c.weeks) all.add(w.w);
  const weeksTs = [...all].sort((a, b) => a - b);
  const at = new Map(weeksTs.map((w, i) => [w, i]));
  const W = weeksTs.length, C = contribs.length;
  const data = new Uint32Array(W * C * 3);
  contribs.forEach((c, ci) => {
    const base = ci * W * 3;
    for (const w of c.weeks) {
      const o = base + at.get(w.w) * 3;
      data[o] = w.c; data[o + 1] = w.a; data[o + 2] = w.d;
    }
  });
  return { weeksTs, data, W, C };
}

function buildTimeline(p) {
  const n = p.data.length;
  const ptr = wasm.alloc_u32(n);
  // (a view made after alloc: alloc may grow memory, which detaches older views)
  new Uint32Array(wasm.memory.buffer, ptr, n).set(p.data);
  const t = performance.now();
  const len = wasm.timeline_build(ptr, n, p.W, p.C);
  const ms = performance.now() - t;
  wasm.dealloc_u32(ptr, n);
  if (len < 0) throw new Error('timeline_build refused the packed stats');
  const out = new Float64Array(wasm.memory.buffer, wasm.timeline_ptr(), len).slice();
  const h = out.subarray(0, HEADER);
  const opt = (v) => (v < 0 ? null : v);
  const weeks = [];
  for (let i = 0; i < p.W; i++) {
    const o = HEADER + i * WEEK_FIELDS;
    weeks.push({ commits: out[o], additions: out[o + 1], deletions: out[o + 2], active: out[o + 3], smooth: out[o + 4], cumulative: out[o + 5], netLines: out[o + 6] });
  }
  const contributors = [];
  for (let i = 0; i < p.C; i++) {
    const o = HEADER + p.W * WEEK_FIELDS + i * CONTRIB_FIELDS;
    contributors.push({ index: out[o], commits: out[o + 1], additions: out[o + 2], deletions: out[o + 3], first: opt(out[o + 4]), last: opt(out[o + 5]) });
  }
  return {
    tl: {
      busiest: opt(h[0]), firstActive: opt(h[1]), lastActive: opt(h[2]),
      maxCommits: h[3], maxAdditions: h[4], maxDeletions: h[5], maxActive: h[6], total: h[7],
      weeks, contributors,
    },
    ms,
  };
}

// ------------------------------------------------------------ load a repo

let loading = false;
async function track(input) {
  if (loading || !wasm) return;
  // (file://name: a local repository this browser has opened, by its folder's name)
  const local = /^file:\/\/\/?([^/].*?)\/*$/i.exec(input.trim());
  if (local) return openNamed(local[1]);
  const repo = parseRepo(input);
  if (!repo) {
    setStatus('Enter a GitHub project: owner/repo or a github.com address.', true);
    return;
  }
  loading = true;
  document.body.classList.remove('local');
  $('#go').disabled = true;
  $('#repo').value = repo;
  $('#repo2').value = repo;
  const curParams = new URLSearchParams(location.search);
  const nextParams = new URLSearchParams({ repo });
  if (curParams.get('repo')?.toLowerCase() === repo.toLowerCase()) {
    for (const k of ['fight', 'battle', 'room']) {
      if (curParams.has(k)) nextParams.set(k, curParams.get(k));
    }
  }
  history.replaceState(null, '', `?${nextParams.toString()}`);
  setBusy(`Fetching ${repo}`);
  const t0 = performance.now();
  try {
    const [info, stats, releases] = await Promise.all([
      gh(`/repos/${repo}`),
      gh(`/repos/${repo}/stats/contributors`, {
        stats: true,
        onWait: (n) => setStatus(`GitHub is computing ${repo}’s stats… (${n + 1})`),
      }),
      gh(`/repos/${repo}/releases?per_page=100`),
    ]);
    const fetched = [info, stats, releases];
    const tFetch = performance.now() - t0;
    const contribs = Array.isArray(stats.data) ? stats.data.filter((c) => c && Array.isArray(c.weeks)) : [];
    present(repo, info.data, contribs, releases.data, {
      fetch: tFetch, requests: fetched.reduce((n, f) => n + f.requests, 0), cached: fetched.every((f) => f.cached),
    });
    setStatus(contribs.length ? '' : 'No commit stats for this repo yet (empty, or GitHub has not computed them).');
  } catch (e) {
    setStatus(e.message || String(e), true);
  } finally {
    loading = false;
    $('#go').disabled = !$('#repo').value.trim();
  }
}

// ------------------------------------------------------------ a local repository's overview

/** The Sunday (00:00 UTC) a time falls in the week of, as GitHub's stats count weeks. */
const sundayOf = (ts) => { const d = Math.floor(ts / DAY_S); return (d - ((d + 4) % 7)) * DAY_S; };

/** A local history (localgit.js) as GitHub would give it: the repository, its contributors'
 *  weeks, its tags as releases, the last year by day, and weekday × hour (in each author's own
 *  time, which git keeps). Lines added and removed, and languages, need the files: not read. */
function localOverview(name, hist) {
  const cs = hist.commits;
  const iso = (ts) => new Date(ts * 1000).toISOString();
  const w0 = sundayOf(cs[0].ts), nW = (sundayOf(cs[cs.length - 1].ts) - w0) / WEEK_S + 1;
  const by = new Map();
  for (const c of cs) {
    let a = by.get(c.author);
    if (!a) by.set(c.author, (a = new Uint32Array(nW)));
    a[(sundayOf(c.ts) - w0) / WEEK_S]++;
  }
  const contribs = [...by].map(([login, counts]) => ({
    author: { login, avatar_url: null, html_url: null },
    total: counts.reduce((n, c) => n + c, 0),
    weeks: Array.from(counts, (c, i) => ({ w: w0 + i * WEEK_S, a: 0, d: 0, c })),
  })).sort((a, b) => a.total - b.total);
  // (the last 52 weeks by day, to this week, as GitHub's commit_activity)
  const start = sundayOf(Date.now() / 1000) - 51 * WEEK_S;
  const daily = Array.from({ length: 52 }, (_, i) => ({ week: start + i * WEEK_S, days: [0, 0, 0, 0, 0, 0, 0], total: 0 }));
  const punchCells = new Uint32Array(168);
  for (const c of cs) {
    const i = Math.floor((c.ts - start) / WEEK_S);
    if (i >= 0 && i < 52) { daily[i].days[Math.floor((c.ts - daily[i].week) / DAY_S)]++; daily[i].total++; }
    const t = c.ts + (c.tz ?? 0) * 60;
    const day = ((Math.floor(t / DAY_S) + 4) % 7 + 7) % 7;
    punchCells[day * 24 + Math.floor((((t % DAY_S) + DAY_S) % DAY_S) / 3600)]++;
  }
  const punch = Array.from(punchCells, (n, k) => [Math.floor(k / 24), k % 24, n]);
  const last = cs[cs.length - 1].ts;
  return {
    info: {
      full_name: `${name} (local)`, name, html_url: null, description: 'A local repository, read on this computer.',
      language: null, license: null, archived: false, default_branch: hist.branch ?? 'HEAD', pushed_at: iso(last),
    },
    contribs,
    releases: hist.tags.map((t) => ({ name: t.name, tag_name: t.name, published_at: iso(t.ts), prerelease: false, html_url: null })),
    extras: { daily, punch, languages: null },
  };
}

/** Shows a repository: the timeline from its contributors' weeks (GitHub's stats, or counted from a
 *  local history), its releases, and the panels. `local`: a local repository's history. */
function present(repo, info, contribs, releasesData, timing, local = null) {

  const tp = performance.now();
  const packed = pack(contribs);
  const tPack = performance.now() - tp;
  const { tl, ms: tWasm } = buildTimeline(packed);

  const weeksTs = packed.weeksTs;
  const weekOf = (ts) => {
    // the last week starting at or before ts
    let lo = 0, hi = weeksTs.length - 1, ans = -1;
    while (lo <= hi) { const mid = (lo + hi) >> 1; if (weeksTs[mid] <= ts) { ans = mid; lo = mid + 1; } else hi = mid - 1; }
    return ans;
  };
  const rel = (Array.isArray(releasesData) ? releasesData : [])
    .filter((r) => !r.draft && r.published_at)
    .map((r) => {
      const ts = Date.parse(r.published_at) / 1000;
      return { name: r.name || r.tag_name, tag: r.tag_name, ts, week: weekOf(ts), pre: r.prerelease, url: r.html_url };
    })
    .filter((r) => r.week >= 0);

  model = {
    repo, info, local, weeksTs, tl, packed, contribs, releases: rel,
    releasesCapped: Array.isArray(releasesData) && releasesData.length === 100,
    hasChurn: tl.maxAdditions + tl.maxDeletions > 0,
    // (per-author lines come only from GitHub's stats; counted lines are per commit)
    authorChurn: tl.maxAdditions + tl.maxDeletions > 0,
    timing: { ...timing, pack: tPack, wasm: tWasm, render: 0, cells: packed.W * packed.C },
  };
  model.months = monthsOf(weeksTs);
  board.open = null;
  Object.assign(commits, { key: null, author: null, items: null, capped: false });
  const latest = tl.lastActive ?? Math.max(weeksTs.length - 1, 0);
  board.week = latest;
  board.month = Math.max(0, model.months.findIndex((m) => latest >= m.from && latest < m.to));
  board.showAll = false;
  leave();
  zoom = null;
  if (local) playLocal(local.name, local.commits); else resetPlayback(repo);
  resetFighter();
  showSummary();
  $('#result').hidden = false;
  document.body.classList.add('loaded');
  renderBoard();
  draw();
  // the detail panels load lazily (languages at once; heavy stats panels only when scrolled into
  // view, or filled for free from the downloaded history — saving 2–14 GitHub requests on page load!)
  model.extras = {};
  if (local) {
    for (const name of Object.keys(EXTRAS)) fetchExtra(model, name);
  } else {
    if (!rate || rate.rem >= 15 || token) fetchExtra(model, 'languages');
    scheduleLazyExtras(model);
  }
  // line counts per commit: a saved count shows at once; otherwise the two ways to count
  restoreLines(model);
  renderLinesBox();
}

function showSummary() {
  const { info, tl, releases, weeksTs, contribs } = model;
  const a = $('#r-name');
  a.textContent = info.full_name;
  if (info.html_url) a.href = info.html_url; else a.removeAttribute('href');
  $('#r-desc').textContent = info.description || '';
  $('#r-meta').textContent = [info.language, info.license?.spdx_id && info.license.spdx_id !== 'NOASSERTION' ? info.license.spdx_id : null, info.archived ? 'archived' : null]
    .filter(Boolean).join(' · ');
  const span = tl.firstActive != null ? `${dateStr(weeksTs[tl.firstActive], { year: 'numeric', month: 'short' })} – ${dateStr(weeksTs[tl.lastActive], { year: 'numeric', month: 'short' })}` : '–';
  const busiest = tl.busiest != null ? `${fmt.format(tl.weeks[tl.busiest].commits)}` : '–';
  const busiestWhen = tl.busiest != null ? `busiest week (${dateStr(weeksTs[tl.busiest])})` : 'busiest week';
  // (the stats endpoint lists the top authors only: 100 or 500 depending on GitHub's limit)
  const capped = contribs.length >= 100;
  const items = [
    // (stars, forks and issues are GitHub's: not for a local repository)
    ...(model.local ? [] : [
      [compact.format(info.stargazers_count), 'stars'],
      [compact.format(info.forks_count), 'forks'],
      [compact.format(info.open_issues_count), 'open issues + PRs'],
    ]),
    [fmt.format(tl.total), capped ? `commits (top ${contribs.length} authors)` : 'commits on ' + info.default_branch],
    [fmt.format(contribs.length) + (capped ? '+' : ''), 'contributors'],
    [busiest, busiestWhen],
    [fmt.format(releases.length) + (model.releasesCapped ? '+' : ''), model.local ? 'tags' : 'releases'],
    [span, 'active'],
    [dateStr(Date.parse(info.pushed_at) / 1000), model.local ? 'last commit' : 'last push'],
  ];
  $('#r-stats').innerHTML = '';
  for (const [v, k] of items) {
    const d = document.createElement('div');
    d.className = 'stat';
    d.innerHTML = '<div class="v"></div><div class="k"></div>';
    d.firstChild.textContent = v;
    d.lastChild.textContent = k;
    $('#r-stats').append(d);
  }
  $('#lg-churn').hidden = !model.hasChurn;
}

// ------------------------------------------------------------ leaderboard

/** Calendar months (UTC) as week ranges: a week belongs to the month it starts in. */
function monthsOf(weeksTs) {
  const months = [];
  weeksTs.forEach((ts, i) => {
    const d = new Date(ts * 1000);
    const key = d.getUTCFullYear() * 12 + d.getUTCMonth();
    const last = months[months.length - 1];
    if (last && last.key === key) last.to = i + 1;
    else months.push({ key, from: i, to: i + 1, label: d.toLocaleDateString(undefined, { year: 'numeric', month: 'long', timeZone: 'UTC' }) });
  });
  return months;
}

/** The selected period: weeks from..to and its label. */
function period() {
  const W = model.weeksTs.length;
  if (board.mode === 'week' && W) {
    const i = Math.min(board.week, W - 1);
    return { from: i, to: i + 1, label: `Week of ${dateStr(model.weeksTs[i])}`, at: i, count: W };
  }
  if (board.mode === 'month' && model.months.length) {
    const i = Math.min(board.month, model.months.length - 1);
    const m = model.months[i];
    return { from: m.from, to: m.to, label: m.label, at: i, count: model.months.length };
  }
  const first = model.tl.firstActive, last = model.tl.lastActive;
  const label = first == null ? 'All time' : `All time · ${dateStr(model.weeksTs[first], { year: 'numeric', month: 'short' })} – ${dateStr(model.weeksTs[last], { year: 'numeric', month: 'short' })}`;
  return { from: 0, to: W, label, at: 0, count: 1 };
}

let lastBoard = null;

// the leaderboard's export menu
for (const b of document.querySelectorAll('#board-export button')) {
  b.addEventListener('click', async () => {
    $('#board-export').open = false;
    if (!lastBoard?.rows.length) return;
    const status = (t) => { $('#board-export-status').textContent = t; };
    try {
      if (b.dataset.kind === 'text') {
        const skip = $('#export-skip').value.split(',').map((l) => l.trim()).filter(Boolean);
        await exportReport(lastBoard, { gh, hasToken: () => !!token, getRate: () => rate }, skip, status);
        status('Report copied and saved.');
        setTimeout(() => status(''), 4000);
      } else if (b.dataset.kind === 'csv') {
        await exportCsv(lastBoard);
      } else {
        const shape = shapeOf($('#export-aspect').value, $('#export-w').value, $('#export-h').value);
        await (b.dataset.kind === 'image' ? exportImage : exportArcade)(lastBoard, { shape });
      }
    } catch (e) {
      status(`Export failed: ${e?.message ?? e}`);
      console.warn('gitJourney: export failed:', e);
    }
  });
}
// (the image size: a shape, or custom pixels; remembered on this device)
{
  const sel = $('#export-aspect'), custom = $('#export-custom'), w = $('#export-w'), h = $('#export-h');
  try {
    const saved = JSON.parse(localStorage.getItem('gitjourney-export-size') || 'null');
    if (saved) { sel.value = saved.choice; w.value = saved.w; h.value = saved.h; }
  } catch {}
  const sync = () => {
    custom.hidden = sel.value !== 'custom';
    try { localStorage.setItem('gitjourney-export-size', JSON.stringify({ choice: sel.value, w: w.value, h: h.value })); } catch {}
  };
  for (const el of [sel, w, h]) el.addEventListener('change', sync);
  sync();
}
// (the labels to leave out of the open-bug count, remembered per repository)
$('#board-export')?.addEventListener('toggle', () => {
  if (!$('#board-export').open) return;
  try { $('#export-skip').value = localStorage.getItem(`gitjourney-skip:${model?.repo}`) ?? ''; } catch {}
});
$('#export-skip')?.addEventListener('change', () => {
  try { localStorage.setItem(`gitjourney-skip:${model?.repo}`, $('#export-skip').value); } catch {}
});
document.addEventListener('click', (e) => { const d = $('#board-export'); if (d?.open && !d.contains(e.target)) d.open = false; });

function renderBoard() {
  if (!model) return;
  const p = period();
  for (const b of document.querySelectorAll('#board-period button')) b.setAttribute('aria-selected', String(b.dataset.mode === board.mode));
  $('#period-label').textContent = p.label;
  $('#prev').disabled = p.at <= 0;
  $('#next').disabled = p.at >= p.count - 1;

  const t = performance.now();
  const len = wasm.leaderboard_build(p.from, p.to);
  const ms = performance.now() - t;
  const out = len > 0 ? new Float64Array(wasm.memory.buffer, wasm.leaderboard_ptr(), len).slice() : new Float64Array(0);
  const rows = [];
  for (let o = 0; o < out.length; o += ENTRY_FIELDS) {
    rows.push({ index: out[o], commits: out[o + 1], additions: out[o + 2], deletions: out[o + 3], weeks: out[o + 4] });
  }
  const total = rows.reduce((s, r) => s + r.commits, 0);
  const top = rows[0]?.commits || 1;
  const shown = board.showAll ? rows : rows.slice(0, BOARD_TOP);
  const periodWeeks = p.to - p.from;

  const body = $('#board-body');
  body.innerHTML = '';
  $('table.board').classList.toggle('no-churn', !model.authorChurn);
  if (!rows.length) {
    const tr = document.createElement('tr');
    tr.className = 'board-empty';
    tr.innerHTML = '<td colspan="6"></td>';
    tr.firstChild.textContent = board.mode === 'week' ? 'No commits this week.' : 'No commits in this period.';
    body.append(tr);
  }
  let rank = 0, prev = -1;
  rows.forEach((r, i) => {
    // (equal commits share a rank: 1, 2, 2, 4)
    if (r.commits !== prev) { rank = i + 1; prev = r.commits; }
    r.rank = rank;
  });
  // (what the export menu exports: this period, every author)
  const W = model.weeksTs.length;
  lastBoard = {
    repo: model.repo, name: model.info?.name ?? model.repo, local: !!model.local, mode: board.mode, period: p.label, churn: model.authorChurn, periodWeeks,
    fromTs: model.weeksTs[p.from] ?? 0, toTs: p.to < W ? model.weeksTs[p.to] : (model.weeksTs[W - 1] ?? 0) + 7 * 86400,
    rows: rows.map((r) => {
      const a = model.contribs[r.index].author;
      return { rank: r.rank, login: a?.login ?? 'unknown', avatar: a?.avatar_url ?? null, commits: r.commits,
        share: total ? (r.commits / total) * 100 : 0, additions: r.additions, deletions: r.deletions, weeks: r.weeks };
    }),
  };
  for (const r of shown) {
    const author = model.contribs[r.index].author;
    const tr = document.createElement('tr');
    if (r.rank <= 3) tr.classList.add('top');
    if (board.open === r.index) tr.classList.add('open');
    tr.title = 'Show this author’s detail';
    tr.addEventListener('click', (e) => {
      if (e.target.closest('a')) return;
      board.open = board.open === r.index ? null : r.index;
      renderBoard();
    });
    tr.innerHTML = `<td class="rank"></td><td><div class="who"><img alt="" loading="lazy"><a target="_blank" rel="noopener"></a></div></td>
      <td class="num"></td><td class="share"><div class="bar"><span></span><em></em></div></td>
      <td class="num churn"><span class="add"></span> <span class="del"></span></td><td class="num weeks"></td>`;
    const td = tr.children;
    td[0].textContent = r.rank;
    const img = td[1].querySelector('img'), a = td[1].querySelector('a');
    if (author?.avatar_url) img.src = author.avatar_url + (author.avatar_url.includes('?') ? '&' : '?') + 's=48';
    else img.remove();
    a.textContent = author?.login ?? 'unknown';
    if (author?.html_url) a.href = author.html_url; else a.removeAttribute('href');
    td[2].textContent = fmt.format(r.commits);
    td[3].querySelector('span').style.width = `${Math.max(2, (r.commits / top) * 70)}%`;
    const share = (r.commits / total) * 100;
    td[3].querySelector('em').textContent = share < 0.1 ? '<0.1%' : `${share.toFixed(share < 10 ? 1 : 0)}%`;
    td[3].querySelector('em').style.fontStyle = 'normal';
    if (model.authorChurn) {
      td[4].querySelector('.add').textContent = '+' + compact.format(r.additions);
      td[4].querySelector('.del').textContent = '−' + compact.format(r.deletions);
    }
    td[5].textContent = periodWeeks > 1 ? `${fmt.format(r.weeks)} / ${fmt.format(periodWeeks)}` : r.weeks ? '✓' : '';
    body.append(tr);
    if (board.open === r.index) {
      const row = detailRow(r.index, p);
      body.append(row);
      // (drawn once the row is in the page and has a width)
      const spark = row.querySelector('canvas');
      if (spark) drawSpark(spark, r.index, p);
    }
  }
  const more = $('#board-more');
  more.hidden = rows.length <= BOARD_TOP;
  more.textContent = board.showAll ? `Show top ${BOARD_TOP}` : `Show all ${fmt.format(rows.length)}`;
  renderCommits();
  $('#board-timing').textContent = `${fmt.format(rows.length)} author${rows.length === 1 ? '' : 's'}, ${fmt.format(total)} commits · ranked in ${ms < 0.1 ? 'under 0.1' : ms < 10 ? ms.toFixed(1) : ms.toFixed(0)} ms (wasm)`;
}

// ------------------------------------------------------------ detail: author rows, commits

/** The expanded row under an author: their weekly commits over all time and their numbers. */
function detailRow(index, p) {
  const t = performance.now();
  const len = wasm.author_detail(index);
  const ms = performance.now() - t;
  const tr = document.createElement('tr');
  tr.className = 'detail';
  const td = document.createElement('td');
  td.colSpan = 6;
  tr.append(td);
  if (len < 0) return tr;
  const v = new Float64Array(wasm.memory.buffer, wasm.result_ptr(), len).slice();
  const [commitsN, adds, dels, active, streak, first, last, bestWeek, best] = v;
  const login = model.contribs[index].author?.login ?? 'unknown';
  const ws = model.weeksTs;
  const span = first >= 0 ? Math.round(last - first + 1) : 0;
  const facts = [
    ['Commits', fmt.format(commitsN)],
    model.authorChurn ? ['Lines', `+${compact.format(adds)} / −${compact.format(dels)}`] : null,
    model.authorChurn && commitsN ? ['Lines per commit', fmt.format(Math.round((adds + dels) / commitsN))] : null,
    ['Active weeks', `${fmt.format(active)} of ${fmt.format(span)}`],
    ['Per active week', (commitsN / Math.max(active, 1)).toFixed(1)],
    ['Longest streak', `${fmt.format(streak)} week${streak === 1 ? '' : 's'}`],
    bestWeek >= 0 ? ['Best week', `${fmt.format(best)} (${dateStr(ws[bestWeek])})`] : null,
    first >= 0 ? ['First / last', `${dateStr(ws[first], { year: 'numeric', month: 'short' })} – ${dateStr(ws[last], { year: 'numeric', month: 'short' })}`] : null,
  ].filter(Boolean);
  td.innerHTML = '<canvas></canvas><div class="facts"></div><button type="button"></button> <span class="muted small"></span>';
  const f = td.querySelector('.facts');
  for (const [k, val] of facts) {
    const s = document.createElement('span');
    s.innerHTML = '<span class="muted"></span> <b></b>';
    s.firstChild.textContent = k;
    s.lastChild.textContent = val;
    f.append(s);
  }
  const btn = td.querySelector('button');
  btn.textContent = board.mode === 'all' ? `Show ${login}’s latest commits` : `Show ${login}’s commits in this ${board.mode}`;
  btn.addEventListener('click', (e) => { e.stopPropagation(); loadCommits(login); });
  td.querySelector('.small').textContent = `summarised in ${ms < 0.1 ? 'under 0.1' : ms.toFixed(1)} ms (wasm)`;
  return tr;
}

/** An author's commits per week, all time, with the leaderboard's period shaded. */
function drawSpark(canvas, index, p) {
  const c = colors();
  const dpr = window.devicePixelRatio || 1;
  const w = canvas.clientWidth, h = canvas.clientHeight;
  if (!w) return;
  canvas.width = Math.round(w * dpr);
  canvas.height = Math.round(h * dpr);
  const ctx = canvas.getContext('2d');
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  const W = model.packed.W, base = index * W * 3, d = model.packed.data;
  let max = 1;
  for (let i = 0; i < W; i++) max = Math.max(max, d[base + i * 3]);
  const step = w / Math.max(W, 1), bw = Math.max(1, step > 3 ? step - 1 : step);
  if (board.mode !== 'all') {
    ctx.fillStyle = withAlpha(c.accent, 0.14);
    ctx.fillRect(p.from * step, 0, Math.max((p.to - p.from) * step, 2), h);
  }
  ctx.fillStyle = withAlpha(c.accent, 0.8);
  for (let i = 0; i < W; i++) {
    const v = d[base + i * 3];
    if (!v) continue;
    const bh = Math.max(1.5, (v / max) * (h - 4));
    ctx.fillRect(i * step, h - bh, bw, bh);
  }
  ctx.fillStyle = c.muted;
  ctx.font = '10px system-ui, sans-serif';
  ctx.textBaseline = 'top';
  ctx.fillText(`${fmt.format(max)} / week`, 2, 1);
}

function commitsKey(p, author) {
  return `${board.mode}:${p.from}:${p.to}:${author ?? ''}`;
}

/** The commit list's heading and button for the current period; a list for another period goes. */
function renderCommits() {
  const p = period();
  if (commits.items && commits.key !== commitsKey(p, commits.author)) {
    Object.assign(commits, { key: null, author: null, items: null, capped: false });
  }
  const what = board.mode === 'all' ? 'Latest commits' : `Commits · ${p.label}`;
  $('#commits-title').textContent = commits.author ? `${what} · by ${commits.author}` : what;
  const btn = $('#load-commits');
  btn.hidden = !!commits.items;
  btn.disabled = commits.loading;
  btn.textContent = commits.loading ? 'Loading…' : board.mode === 'all' ? 'Show the latest 100 (1 API request)' : 'Show them (1 API request)';
  const list = $('#commit-list');
  list.innerHTML = '';
  $('#commits-note').textContent = '';
  if (!commits.items) return;
  for (const cm of commits.items) {
    const li = document.createElement('li');
    li.innerHTML = '<time></time><img alt="" loading="lazy"><span class="login"></span><a class="msg" target="_blank" rel="noopener"></a><code></code>';
    const when = Date.parse(cm.commit?.author?.date ?? cm.commit?.committer?.date ?? '');
    li.querySelector('time').textContent = Number.isNaN(when) ? '' : new Date(when).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
    const av = cm.author?.avatar_url;
    if (av) li.querySelector('img').src = av + (av.includes('?') ? '&' : '?') + 's=40';
    else li.querySelector('img').style.visibility = 'hidden';
    li.querySelector('.login').textContent = cm.author?.login ?? cm.commit?.author?.name ?? 'unknown';
    const msg = li.querySelector('.msg');
    msg.textContent = (cm.commit?.message ?? '').split('\n')[0];
    msg.title = cm.commit?.message ?? '';
    if (cm.html_url) msg.href = cm.html_url;
    li.querySelector('code').textContent = (cm.sha ?? '').slice(0, 7);
    list.append(li);
  }
  const n = commits.items.length;
  $('#commits-note').textContent = n === 0
    ? 'No commits on the default branch in this period.'
    : commits.capped ? `Showing the newest ${n} (the API's page size).` : `${fmt.format(n)} commit${n === 1 ? '' : 's'} on ${model.info.default_branch}.`;
}

async function loadCommits(author = null) {
  if (!model || commits.loading) return;
  const p = period();
  const q = new URLSearchParams({ per_page: '100' });
  if (board.mode !== 'all') {
    q.set('since', new Date(model.weeksTs[p.from] * 1000).toISOString());
    q.set('until', new Date((model.weeksTs[p.to - 1] + WEEK_S) * 1000).toISOString());
  }
  if (author) q.set('author', author);
  Object.assign(commits, { loading: true, author, items: null, key: commitsKey(p, author) });
  renderCommits();
  if (model.local) {
    // (a local repository: the period's commits from its history, newest first, all of them)
    const from = board.mode === 'all' ? -Infinity : model.weeksTs[p.from], to = board.mode === 'all' ? Infinity : model.weeksTs[p.to - 1] + WEEK_S;
    commits.items = model.local.commits.filter((c) => c.ts >= from && c.ts < to && (!author || c.author === author)).reverse()
      .map((c) => ({ sha: c.sha, commit: { author: { name: c.author, date: new Date(c.ts * 1000).toISOString() }, message: c.msg }, author: { login: c.author } }));
    commits.capped = false;
    commits.loading = false;
    renderCommits();
    $('#commit-list').scrollIntoView({ block: 'nearest', behavior: 'smooth' });
    return;
  }
  try {
    const r = await gh(`/repos/${model.repo}/commits?${q}`);
    if (commits.key !== commitsKey(period(), author)) return; // (the period changed meanwhile)
    commits.items = Array.isArray(r.data) ? r.data : [];
    commits.capped = commits.items.length === 100;
  } catch (e) {
    commits.key = null;
    $('#commits-note').textContent = e.message || String(e);
    commits.loading = false;
    $('#load-commits').disabled = false;
    $('#load-commits').textContent = 'Try again';
    return;
  } finally {
    commits.loading = false;
  }
  renderCommits();
  if (model.timing) showTiming();
  $('#commit-list').scrollIntoView({ block: 'nearest', behavior: 'smooth' });
}

// ------------------------------------------------------------ detail: days, hours, languages

/** Copies u32s into wasm, runs `fn(ptr, len)`, and returns its f64s at result_ptr (or null). */
function withU32(values, fn) {
  const n = values.length;
  const ptr = wasm.alloc_u32(n);
  new Uint32Array(wasm.memory.buffer, ptr, n).set(values);
  const len = fn(ptr, n);
  wasm.dealloc_u32(ptr, n);
  return len > 0 ? new Float64Array(wasm.memory.buffer, wasm.result_ptr(), len).slice() : null;
}

/** stats/commit_activity (52 weeks × 7 days) → daily counts up to today, summarised in wasm. */
function processDaily(data) {
  if (!Array.isArray(data) || !data.length || !Array.isArray(data[0].days)) return null;
  const startTs = data[0].week;
  const all = data.flatMap((w) => w.days);
  const today = Math.floor(Date.now() / 86400000) - Math.floor(startTs / 86400);
  const counts = Uint32Array.from(all.slice(0, Math.max(0, Math.min(all.length, today + 1))));
  const v = withU32(counts, (p, n) => wasm.days_summary(p, n));
  if (!v) return null;
  // (the chart's 7-day average line, when it shows days)
  const smooth = withU32(counts, (p, n) => wasm.rolling_mean(p, n, 7));
  const o = (x) => (x < 0 ? null : x);
  return {
    startTs, counts, cells: all.length, smooth,
    total: v[0], active: v[1], longest: v[2], longestEnd: o(v[3]), current: v[4], busiest: o(v[5]), max: v[6],
  };
}

/** stats/punch_card ([day, hour, commits] × 168) → summarised in wasm. */
function processPunch(data) {
  if (!Array.isArray(data) || data.length !== 168) return null;
  const cells = new Uint32Array(168);
  for (const [d, h, c] of data) if (d >= 0 && d < 7 && h >= 0 && h < 24) cells[d * 24 + h] = c;
  const v = withU32(cells, (p, n) => wasm.punch_summary(p, n));
  if (!v) return null;
  return {
    cells, total: v[0], peakDay: v[1] < 0 ? null : v[1], peakHour: v[2] < 0 ? null : v[2], max: v[3], weekend: v[4],
    byDay: Array.from(v.subarray(5, 12)), byHour: Array.from(v.subarray(12, 36)),
  };
}

function statsInto(el, items) {
  el.innerHTML = '';
  for (const [v, k] of items) {
    const d = document.createElement('div');
    d.className = 'stat';
    d.innerHTML = '<div class="v"></div><div class="k"></div>';
    d.firstChild.textContent = v;
    d.lastChild.textContent = k;
    el.append(d);
  }
}

const dayTs = (i) => model.daily.startTs + i * 86400;
const dayStr = (i, o = { weekday: 'short', year: 'numeric', month: 'short', day: 'numeric', timeZone: 'UTC' }) =>
  new Date(dayTs(i) * 1000).toLocaleDateString(undefined, o);

function renderCalendar() {
  const el = $('#cal');
  el.innerHTML = '';
  const d = model.daily;
  if (extraPlaceholder(el, 'daily', 'GitHub gave no daily activity for this repo.') || !d) {
    statsInto($('#cal-stats'), []);
    return;
  }
  const cols = Math.ceil(d.cells / 7);
  const months = document.createElement('div');
  months.className = 'months';
  months.style.setProperty('--cols', cols);
  let lastMonth = -1;
  for (let wk = 0; wk < cols; wk++) {
    const m = new Date(dayTs(wk * 7) * 1000).getUTCMonth();
    if (m !== lastMonth && wk < cols - 2) {
      const s = document.createElement('span');
      s.style.gridColumn = `${wk + 1} / span 3`;
      s.textContent = new Date(dayTs(wk * 7) * 1000).toLocaleDateString(undefined, { month: 'short', timeZone: 'UTC' });
      if (wk > 0 || new Date(dayTs(0) * 1000).getUTCDate() <= 7) months.append(s);
      lastMonth = m;
    }
  }
  const wd = document.createElement('div');
  wd.className = 'wd';
  ['', 'Mon', '', 'Wed', '', 'Fri', ''].forEach((t) => { const s = document.createElement('span'); s.textContent = t; wd.append(s); });
  const days = document.createElement('div');
  days.className = 'days';
  for (let i = 0; i < d.cells; i++) {
    const cell = document.createElement('i');
    if (i >= d.counts.length) {
      cell.className = 'future';
    } else {
      const c = d.counts[i];
      cell.className = 'lv' + (c ? Math.min(4, Math.max(1, Math.ceil(4 * Math.sqrt(c / d.max)))) : 0);
      cell.title = `${dayStr(i)}: ${fmt.format(c)} commit${c === 1 ? '' : 's'}`;
      cell.dataset.i = i;
    }
    days.append(cell);
  }
  days.addEventListener('click', (e) => {
    const i = e.target.dataset?.i;
    if (i === undefined) return;
    const ts = dayTs(+i);
    let w = -1;
    for (let k = 0; k < model.weeksTs.length && model.weeksTs[k] <= ts; k++) w = k;
    if (w < 0) return;
    const month = Math.max(0, model.months.findIndex((m) => w >= m.from && w < m.to));
    setBoard({ mode: 'week', week: w, month, showAll: false });
    $('#board-panel').scrollIntoView({ behavior: 'smooth', block: 'start' });
  });
  el.append(document.createElement('span'), months, wd, days);
  statsInto($('#cal-stats'), [
    [fmt.format(d.total), 'commits in 12 months'],
    [`${fmt.format(d.active)} / ${fmt.format(d.counts.length)}`, 'active days'],
    [`${fmt.format(d.longest)} day${d.longest === 1 ? '' : 's'}`, d.longestEnd != null ? `longest streak (to ${dayStr(d.longestEnd, { month: 'short', day: 'numeric', timeZone: 'UTC' })})` : 'longest streak'],
    [`${fmt.format(d.current)} day${d.current === 1 ? '' : 's'}`, 'current streak'],
    d.busiest != null ? [fmt.format(d.max), `busiest day (${dayStr(d.busiest, { year: 'numeric', month: 'short', day: 'numeric', timeZone: 'UTC' })})`] : ['–', 'busiest day'],
  ]);
}

const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
const hourStr = (h) => `${String(h).padStart(2, '0')}:00`;

function renderPunch() {
  const el = $('#punch');
  el.innerHTML = '';
  const p = model.punch;
  if (extraPlaceholder(el, 'punch', 'GitHub gave no hourly activity for this repo.') || !p) {
    statsInto($('#punch-stats'), []);
    return;
  }
  el.append(document.createElement('span'));
  for (let h = 0; h < 24; h++) {
    const s = document.createElement('span');
    s.className = 'h';
    s.textContent = h % 3 === 0 ? String(h).padStart(2, '0') : '';
    el.append(s);
  }
  // Monday first, Sunday last
  for (const d of [1, 2, 3, 4, 5, 6, 0]) {
    const lab = document.createElement('span');
    lab.textContent = WEEKDAYS[d];
    el.append(lab);
    for (let h = 0; h < 24; h++) {
      const c = p.cells[d * 24 + h];
      const cell = document.createElement('div');
      cell.className = 'cell';
      cell.title = `${WEEKDAYS[d]} ${hourStr(h)}–${hourStr((h + 1) % 24)}: ${fmt.format(c)} commit${c === 1 ? '' : 's'}`;
      if (c) {
        const dot = document.createElement('span');
        const size = Math.max(3, Math.round(16 * Math.sqrt(c / p.max)));
        dot.style.width = dot.style.height = size + 'px';
        dot.style.opacity = String(0.35 + 0.65 * Math.sqrt(c / p.max));
        cell.append(dot);
      }
      el.append(cell);
    }
  }
  const weekdayShare = p.total ? Math.round(((p.total - p.weekend) / p.total) * 100) : 0;
  // the busiest 8-hour window, wrapping midnight
  let bestStart = 0, best = -1;
  for (let h = 0; h < 24; h++) {
    let sum = 0;
    for (let k = 0; k < 8; k++) sum += p.byHour[(h + k) % 24];
    if (sum > best) { best = sum; bestStart = h; }
  }
  statsInto($('#punch-stats'), [
    [p.peakDay != null ? WEEKDAYS[p.peakDay] : '–', 'busiest weekday'],
    [p.peakHour != null ? hourStr(p.peakHour) : '–', 'busiest hour'],
    [p.total ? `${hourStr(bestStart)}–${hourStr((bestStart + 8) % 24)}` : '–', `busiest 8 hours (${p.total ? Math.round((best / p.total) * 100) : 0}%)`],
    [`${weekdayShare}%`, 'on weekdays'],
  ]);
}

// The detail panels' data: fetched after the main view, each panel showing its own state
// (loading / ok / empty / error with a retry).
const EXTRAS = {
  daily: {
    path: (repo) => `/repos/${repo}/stats/commit_activity`, stats: true,
    process: processDaily, render: () => { renderCalendar(); draw(); },
  },
  punch: {
    path: (repo) => `/repos/${repo}/stats/punch_card`, stats: true,
    process: processPunch, render: () => renderPunch(),
  },
  languages: {
    path: (repo) => `/repos/${repo}/languages`, stats: false,
    process: (d) => (d && typeof d === 'object' && Object.keys(d).length ? d : null), render: () => renderLanguages(),
  },
};

let extrasObserver = null;
/** Observes the calendar and punch-card panels so their GitHub /stats/* calls only fire if the
 *  visitor actually scrolls to them (and if the history finishes first, they fill for 0 requests!). */
function scheduleLazyExtras(m) {
  extrasObserver?.disconnect();
  const targets = [
    ['daily', $('#cal')?.closest('section') ?? $('#cal')],
    ['punch', $('#punch')?.closest('section') ?? $('#punch')],
  ];
  for (const [name] of targets) {
    m.extras[name] = { state: 'idle' };
    EXTRAS[name].render();
  }
  if (!window.IntersectionObserver) {
    for (const [name] of targets) fetchExtra(m, name);
    return;
  }
  extrasObserver = new IntersectionObserver((entries) => {
    if (model !== m) { extrasObserver?.disconnect(); return; }
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      const name = e.target.dataset.extraPanel;
      extrasObserver.unobserve(e.target);
      if (name && m.extras[name]?.state === 'idle') fetchExtra(m, name);
    }
  }, { rootMargin: '120px' });
  for (const [name, node] of targets) {
    if (!node) continue;
    node.dataset.extraPanel = name;
    extrasObserver.observe(node);
  }
}

/** Derives daily calendar and punch-card data locally from downloaded commits (0 GitHub requests!). */
function fillExtrasFromHistory(cs) {
  const m = model;
  if (!m || m.local || !cs?.length) return;
  const needDaily = m.extras.daily?.state === 'idle' || m.extras.daily?.state === 'error';
  const needPunch = m.extras.punch?.state === 'idle' || m.extras.punch?.state === 'error';
  if (!needDaily && !needPunch) return;
  const start = sundayOf(Date.now() / 1000) - 51 * WEEK_S;
  const daily = needDaily ? Array.from({ length: 52 }, (_, i) => ({ week: start + i * WEEK_S, days: [0, 0, 0, 0, 0, 0, 0], total: 0 })) : null;
  const punchCells = needPunch ? new Uint32Array(168) : null;
  for (const c of cs) {
    if (!Number.isFinite(c.ts)) continue;
    if (daily) {
      const i = Math.floor((c.ts - start) / WEEK_S);
      if (i >= 0 && i < 52) {
        const d = Math.floor((c.ts - daily[i].week) / DAY_S);
        if (d >= 0 && d < 7) { daily[i].days[d]++; daily[i].total++; }
      }
    }
    if (punchCells) {
      const day = ((Math.floor(c.ts / DAY_S) + 4) % 7 + 7) % 7;
      punchCells[day * 24 + Math.floor((((c.ts % DAY_S) + DAY_S) % DAY_S) / 3600)]++;
    }
  }
  if (daily) {
    m.daily = EXTRAS.daily.process(daily);
    m.extras.daily = { state: m.daily ? 'ok' : 'empty' };
    EXTRAS.daily.render();
  }
  if (punchCells) {
    m.punch = EXTRAS.punch.process(Array.from(punchCells, (n, k) => [Math.floor(k / 24), k % 24, n]));
    m.extras.punch = { state: m.punch ? 'ok' : 'empty' };
    EXTRAS.punch.render();
  }
}

async function fetchExtra(m, name) {
  const spec = EXTRAS[name];
  m.extras[name] = { state: 'loading' };
  m[name] = null;
  spec.render();
  try {
    const r = m.local ? { data: m.local.extras[name] ?? null, requests: 0 } : spec.fetch ? { data: await spec.fetch(m.repo), requests: 0 } : await gh(spec.path(m.repo), { stats: spec.stats });
    if (model !== m) return;
    m.timing.extraRequests = (m.timing.extraRequests ?? 0) + r.requests;
    const t = performance.now();
    m[name] = spec.process(r.data);
    m.timing.detail = (m.timing.detail ?? 0) + performance.now() - t;
    m.extras[name] = { state: m[name] ? 'ok' : 'empty' };
  } catch (e) {
    if (model !== m) return;
    m.extras[name] = { state: 'error', error: e.message || String(e) };
  }
  spec.render();
  showTiming();
}

/** A panel's placeholder for a state other than ok; false when the data is there. */
function extraPlaceholder(el, name, empty) {
  const st = model.extras?.[name]?.state;
  if (st === 'ok') return false;
  el.innerHTML = '';
  const msg = document.createElement('div');
  msg.className = 'muted small';
  msg.style.padding = '8px 0';
  msg.textContent = st === 'loading' ? 'Loading…' : st === 'idle' ? 'Scroll here (or load history) to display.' : st === 'error' ? model.extras[name].error : empty;
  el.append(msg);
  if (st === 'error') {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = 'Try again';
    b.className = 'retry';
    b.addEventListener('click', () => fetchExtra(model, name));
    el.append(b);
  }
  return true;
}

const LANG_COLORS = ['#2f6fde', '#2e9e5b', '#c98a12', '#d0483f', '#8a5cd6', '#1b9aaa', '#d96aa6', '#7a8a3a', '#9a9a93'];
/** average bytes per line, for estimating lines from GitHub's byte counts (rough, by language) */
const BYTES_PER_LINE = {
  Rust: 40, C: 28, 'C++': 31, 'Objective-C': 35, 'Objective-C++': 35, 'C#': 33, Go: 26, Java: 34, Kotlin: 33,
  Swift: 33, JavaScript: 31, TypeScript: 32, Python: 33, Ruby: 28, PHP: 33, Lua: 30, Shell: 30,
  HTML: 45, CSS: 25, SCSS: 25, Vue: 35, Svelte: 35, Makefile: 30, CMake: 33, Dockerfile: 35, WGSL: 30,
  GLSL: 30, HLSL: 30, Metal: 30, Assembly: 22, Zig: 30, Haskell: 30, Scala: 32, Dart: 32,
};

/** Lines of code by language, estimated from GitHub's byte counts. */
function renderLanguages() {
  const box = $('#r-langs');
  let rows = [], note = '';
  if (model.languages) {
    rows = Object.entries(model.languages)
      .filter(([, b]) => b > 0)
      .map(([name, bytes]) => ({ name, lines: Math.round(bytes / (BYTES_PER_LINE[name] ?? 32)), est: true }));
    note = 'lines of code, estimated from GitHub’s byte counts.';
  }
  rows = rows.filter((r) => r.lines > 0).sort((a, b) => b.lines - a.lines);
  box.hidden = !rows.length;
  if (!rows.length) return;
  const total = rows.reduce((s, r) => s + r.lines, 0);
  const shown = rows.slice(0, 8);
  const rest = rows.slice(8).reduce((s, r) => s + r.lines, 0);
  if (rest) shown.push({ name: 'Other', lines: rest });
  $('#code-total').textContent = `≈ ${fmt.format(total)}`;
  $('#code-note').textContent = note;
  const bar = $('#lang-bar'), legend = $('#lang-legend');
  bar.innerHTML = legend.innerHTML = '';
  shown.forEach((r, i) => {
    const pct = (r.lines / total) * 100;
    const color = LANG_COLORS[Math.min(i, LANG_COLORS.length - 1)];
    const seg = document.createElement('span');
    seg.style.width = pct + '%';
    seg.style.background = color;
    seg.title = `${r.name}: ≈ ${fmt.format(r.lines)} lines${r.files ? ` in ${fmt.format(r.files)} files` : ''} (${pct.toFixed(1)}%)`;
    bar.append(seg);
    const l = document.createElement('span');
    l.innerHTML = '<i></i><b></b> <span></span>';
    l.querySelector('i').style.background = color;
    l.querySelector('b').textContent = r.name;
    l.querySelector('b').style.fontWeight = '500';
    l.querySelector('span').textContent = `≈ ${compact.format(r.lines)} · ${pct < 0.1 ? '<0.1' : pct.toFixed(1)}%`;
    l.title = seg.title;
    legend.append(l);
  });
}

function setBoard(change) {
  Object.assign(board, change);
  renderBoard();
  draw();
}

// ------------------------------------------------------------ line counts per commit

// Lines added and removed per commit:
// - GitHub GraphQL: each commit's additions/deletions, 100 commits a request, several date ranges
//   at once. Fast, nothing downloaded but the numbers; needs the visitor's token.
// Either way the counts fill the churn bars and the lines-of-code band (all authors, any repository
// size: GitHub's own stats stop at 10,000 commits) and the playback strip's tooltips.

let linesJob = null; // the count running: { kind, abort }

const linesDbOpen = (() => {
  let p = null;
  return () => (p ??= new Promise((resolve) => {
    try {
      const r = indexedDB.open('gitjourney-lines', 1);
      r.onupgradeneeded = () => r.result.createObjectStore('counts');
      r.onsuccess = () => resolve(r.result);
      r.onerror = r.onblocked = () => resolve(null);
    } catch { resolve(null); }
  }));
})();
async function linesCache(repo, value) {
  const d = await linesDbOpen();
  if (!d) return undefined;
  return new Promise((resolve) => {
    try {
      const st = d.transaction('counts', value === undefined ? 'readonly' : 'readwrite').objectStore('counts');
      const q = value === undefined ? st.get(repo.toLowerCase()) : st.put(value, repo.toLowerCase());
      q.onsuccess = () => resolve(q.result);
      q.onerror = () => resolve(undefined);
    } catch { resolve(undefined); }
  });
}

/** Puts counts into the chart: weekly added/removed and the running lines of code, all authors. */
function applyLines(m, result, source) {
  if (m !== model || !result?.commits?.length) return;
  m.lines = { ...result, source, map: new Map(result.commits.map((c) => [c.sha, [c.a, c.d]])) };
  const W = m.weeksTs.length;
  const adds = new Float64Array(W), dels = new Float64Array(W);
  for (const c of result.commits) {
    const i = Math.min(Math.max(weekIndexAt(c.ts), 0), W - 1);
    adds[i] += c.a;
    dels[i] += c.d;
  }
  let net = 0;
  m.tl.weeks.forEach((w, i) => {
    w.additions = adds[i];
    w.deletions = dels[i];
    net += adds[i] - dels[i];
    w.netLines = net;
  });
  m.tl.maxAdditions = Math.max(0, ...adds);
  m.tl.maxDeletions = Math.max(0, ...dels);
  m.hasChurn = true;
  $('#lg-churn').hidden = false;
  renderLinesBox();
  draw();
}

/** A saved count, from this browser (GraphQL). */
async function restoreLines(m) {
  if (m.local) return; // (counted with GitHub: not for a local repository)
  const cached = await linesCache(m.repo);
  if (m !== model || m.lines) return;
  if (cached) applyLines(m, { ...cached, kind: 'graphql' }, 'graphql');
}
function renderLinesBox() {
  const box = $('#lines-box');
  if (!model || model.local) { box.hidden = true; return; }
  box.hidden = false;
  const running = !!linesJob;
  const est = Math.max(1, Math.ceil(model.tl.total / 100));
  const l = model.lines;
  $('#lines-state').textContent = l
    ? `· counted with GitHub GraphQL${l.at ? ` on ${new Date(l.at * 1000).toLocaleDateString(undefined, { day: 'numeric', month: 'short' })}` : ''}, ${fmt.format(l.commits.length)} commits`
    : model.authorChurn ? '· GitHub’s stats give these by week for its top authors; count every commit for all of them' : '· GitHub gives none for this repository (10,000+ commits)';
  const g = $('#lines-gql');
  g.textContent = `${l ? 'Recount' : 'Count'} with GitHub (GraphQL)`;
  g.disabled = running || !token;
  $('#lines-gql-note').textContent = token
    ? `Fast: GitHub sends only the numbers, 100 commits a request (about ${fmt.format(est)} requests of your token’s 5,000 an hour).`
    : 'Needs your GitHub token (add one above). About 1 request per 100 commits.';
}

/** The progress bar, in the column of the way of counting that runs (under its button). */
function linesProgress(frac, text, kind = linesJob?.kind) {
  const p = $('#lines-progress');
  if (kind) {
    const opt = $('#lines-gql').parentElement;
    if (p.parentElement !== opt) opt.insertBefore(p, opt.querySelector('.muted'));
  }
  p.hidden = frac == null;
  if (frac == null) return;
  $('#lines-bar').style.width = `${Math.round(Math.min(Math.max(frac, 0), 1) * 100)}%`;
  $('#lines-status').textContent = text;
}

const HISTORY_Q = `query($owner:String!,$name:String!,$cursor:String,$since:GitTimestamp,$until:GitTimestamp){
  repository(owner:$owner,name:$name){defaultBranchRef{target{... on Commit{
    history(first:100,after:$cursor,since:$since,until:$until){
      totalCount pageInfo{hasNextPage endCursor} nodes{oid authoredDate additions deletions}}}}}}}`;

async function graphql(variables, signal) {
  const r = await fetch(API + '/graphql', { method: 'POST', headers: { ...apiHeaders(), 'Content-Type': 'application/json' }, body: JSON.stringify({ query: HISTORY_Q, variables }), signal });
  if (r.status === 401) throw new Error('GitHub rejected the token.');
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.message || `GitHub GraphQL answered ${r.status}`);
  if (j.errors && !j.data?.repository) throw new Error(j.errors[0]?.message || 'GraphQL error');
  return j.data?.repository?.defaultBranchRef?.target?.history;
}

/** Date ranges of about `per` commits each, from the weekly counts (so they can load at once). */
function windowsOf(m, per = 700) {
  const cuts = [];
  let acc = 0;
  m.tl.weeks.forEach((w, i) => {
    acc += w.commits;
    if (acc >= per && i + 1 < m.weeksTs.length) { cuts.push(m.weeksTs[i + 1]); acc = 0; }
  });
  const iso = (ts) => new Date(ts * 1000).toISOString();
  const out = [];
  let since = null;
  for (const c of cuts) { out.push({ since, until: iso(c - 1) }); since = iso(c); }
  out.push({ since, until: null });
  return out;
}

async function countWithGraphql() {
  const m = model;
  const [owner, name] = m.repo.split('/');
  const ctl = new AbortController();
  linesJob = { kind: 'graphql', abort: () => ctl.abort() };
  renderLinesBox();
  const windows = windowsOf(m);
  const totals = new Array(windows.length).fill(null);
  const commits = new Map();
  let requests = 0;
  const show = () => {
    const known = totals.every((t) => t != null) ? totals.reduce((s, t) => s + t, 0) : Math.max(m.tl.total, commits.size);
    linesProgress(commits.size / Math.max(known, 1), `${fmt.format(commits.size)} of ${fmt.format(known)} commits · ${fmt.format(requests)} requests`);
  };
  show();
  try {
    let next = 0;
    const worker = async () => {
      while (next < windows.length) {
        const wi = next++;
        let cursor = null;
        do {
          const h = await graphql({ owner, name, cursor, since: windows[wi].since, until: windows[wi].until }, ctl.signal);
          requests++;
          if (!h) throw new Error('No history: the repository or its default branch was not found.');
          totals[wi] = h.totalCount;
          for (const n of h.nodes) commits.set(n.oid, { sha: n.oid, ts: Date.parse(n.authoredDate) / 1000, a: n.additions ?? 0, d: n.deletions ?? 0 });
          cursor = h.pageInfo.hasNextPage ? h.pageInfo.endCursor : null;
          if (m !== model) return;
          show();
        } while (cursor);
      }
    };
    await Promise.all(Array.from({ length: Math.min(6, windows.length) }, worker));
    if (m !== model) return;
    const result = { head: '', at: Math.floor(Date.now() / 1000), commits: [...commits.values()].sort((a, b) => a.ts - b.ts) };
    linesCache(m.repo, result);
    linesJob = null;
    linesProgress(null);
    applyLines(m, result, 'graphql');
    showTiming();
  } catch (e) {
    linesJob = null;
    if (m === model) {
      linesProgress(1, ctl.signal.aborted ? 'Cancelled.' : `Stopped: ${e.message || e}`);
      renderLinesBox();
    }
  }
}

// ------------------------------------------------------------ drawing

function niceMax(v) {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10]) if (m * p >= v) return m * p;
  return 10 * p;
}

function colors() {
  const cs = getComputedStyle(document.documentElement);
  const v = (n) => cs.getPropertyValue(n).trim();
  return { fg: v('--fg'), muted: v('--muted'), line: v('--line'), grid: v('--grid'), accent: v('--accent'), add: v('--add'), del: v('--del'), release: v('--release'), panel: v('--panel') };
}

/** A #rgb / #rrggbb token at alpha `a`, as rgba() (canvas fill styles). */
function withAlpha(color, a) {
  let h = color.replace('#', '');
  if (h.length === 3) h = [...h].map((ch) => ch + ch).join('');
  const n = parseInt(h.slice(0, 6), 16);
  if (Number.isNaN(n)) return color;
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${a})`;
}

/** The chart's view: the whole history, or the range dragged out (null). */
let zoom = null;
const DAY_S = 86400;

/** the whole history's range: first week to the end of the last week (or today, for daily data) */
function fullRange() {
  const ws = model.weeksTs;
  const t1 = ws.length ? ws[ws.length - 1] + WEEK_S : Date.now() / 1000;
  return [ws.length ? ws[0] : t1 - WEEK_S, t1];
}

/** Time ticks for [t0, t1] over `width` px: hours, days, weeks, months or years, labelled.
 * `utc`: days and hours by UTC (the daily bars are UTC days, as GitHub counts them); a day
 * tick's label then sits under the middle of its day (`mid`). */
function timeTicks(t0, t1, width, utc = false) {
  const span = t1 - t0, H = 3600, D = DAY_S;
  const steps = [6 * H, 12 * H, D, 2 * D, 7 * D, 14 * D, 30.44 * D, 91.3 * D, 182.6 * D, 365.25 * D, 2 * 365.25 * D, 5 * 365.25 * D];
  const step = steps.find((st) => (st / span) * width >= 70) ?? steps[steps.length - 1];
  const out = [];
  const d0 = new Date(t0 * 1000);
  let t;
  if (utc && step < 28 * D) {
    // (whole UTC days or hours: plain arithmetic on the epoch)
    // (week steps start on Sundays, as GitHub's weeks do: day 0 of the epoch was a Thursday)
    const off = step % (7 * D) === 0 ? 3 * D : 0;
    for (let ts = Math.ceil((t0 - off) / step) * step + off; ts <= t1 && out.length < 500; ts += step) {
      const d = new Date(ts * 1000);
      const label = step < D
        ? (d.getUTCHours() === 0 ? d.toLocaleDateString(undefined, { month: 'short', day: 'numeric', timeZone: 'UTC' }) : `${String(d.getUTCHours()).padStart(2, '0')}:00`)
        : (d.getUTCDate() === 1 || out.length === 0 ? d.toLocaleDateString(undefined, { month: 'short', day: 'numeric', timeZone: 'UTC' }) : String(d.getUTCDate()));
      out.push({ ts, label, mid: step === D ? ts + D / 2 : ts });
    }
    return out;
  }
  if (step < D) t = new Date(d0.getFullYear(), d0.getMonth(), d0.getDate(), Math.ceil(d0.getHours() / (step / H)) * (step / H));
  else if (step < 28 * D) t = new Date(d0.getFullYear(), d0.getMonth(), d0.getDate() + 1);
  else if (step < 365 * D) {
    // (every n months, on months that divide the year evenly: quarters on Jan/Apr/Jul/Oct)
    const n = Math.round(step / (30.44 * D));
    t = new Date(d0.getFullYear(), Math.ceil((d0.getMonth() + 1) / n) * n, 1);
  } else t = new Date(d0.getFullYear() + 1, 0, 1);
  for (let guard = 0; t.getTime() / 1000 <= t1 && guard < 500; guard++) {
    let label;
    if (step < D) label = t.getHours() === 0 ? t.toLocaleDateString(undefined, { month: 'short', day: 'numeric' }) : `${String(t.getHours()).padStart(2, '0')}:00`;
    else if (step < 28 * D) label = t.getDate() === 1 || out.length === 0 ? t.toLocaleDateString(undefined, { month: 'short', day: 'numeric' }) : String(t.getDate());
    else if (step < 365 * D) label = t.getMonth() === 0 ? String(t.getFullYear()) : step > 60 * D ? t.toLocaleDateString(undefined, { month: 'short', year: 'numeric' }) : t.toLocaleDateString(undefined, { month: 'short' });
    else label = String(t.getFullYear());
    out.push({ ts: t.getTime() / 1000, label });
    if (step < D) t = new Date(t.getTime() + step * 1000);
    else if (step < 28 * D) t = new Date(t.getFullYear(), t.getMonth(), t.getDate() + Math.round(step / D));
    else if (step < 365 * D) t = new Date(t.getFullYear(), t.getMonth() + Math.round(step / (30.44 * D)), 1);
    else t = new Date(t.getFullYear() + Math.round(step / (365.25 * D)), 0, 1);
  }
  return out;
}

/** the week starting at or before `ts` (-1: before the first) */
function weekIndexAt(ts) {
  const ws = model.weeksTs;
  let lo = 0, hi = ws.length - 1, ans = -1;
  while (lo <= hi) { const mid = (lo + hi) >> 1; if (ws[mid] <= ts) { ans = mid; lo = mid + 1; } else hi = mid - 1; }
  return ans;
}

/** Bars for the view: by day where the daily data (the last 52 weeks) covers most of it and there
 * is room, else by week. Weeks before the daily data, in a daily view, are per-day averages
 * (`avg`), drawn lighter. { daily, items: [{ ts, span, commits, smooth, avg? }] } */
function seriesFor(v0, v1, plotW) {
  const d = model.daily;
  const days = (v1 - v0) / DAY_S;
  const covered = d ? (v1 - Math.max(v0, d.startTs)) / (v1 - v0) : 0;
  if (d && d.smooth && covered >= 0.5 && plotW / days >= 2) {
    const items = [];
    model.tl.weeks.forEach((w, i) => {
      const ts = model.weeksTs[i];
      if (ts >= d.startTs || ts + WEEK_S <= v0 || ts >= v1) return;
      items.push({ ts, span: Math.min(WEEK_S, d.startTs - ts), commits: w.commits / 7, smooth: w.smooth / 7, avg: true, week: i });
    });
    for (let i = 0; i < d.counts.length; i++) {
      const ts = d.startTs + i * DAY_S;
      if (ts + DAY_S <= v0 || ts >= v1) continue;
      items.push({ ts, span: DAY_S, commits: d.counts[i], smooth: d.smooth[i] });
    }
    return { daily: true, items };
  }
  const items = [];
  model.tl.weeks.forEach((w, i) => {
    const ts = model.weeksTs[i];
    if (ts + WEEK_S <= v0 || ts >= v1) return;
    items.push({ ts, span: WEEK_S, commits: w.commits, smooth: w.smooth, week: i });
  });
  return { daily: false, items };
}

function draw() {
  if (!model) return;
  const t0 = performance.now();
  const { tl, weeksTs, packed, contribs, releases, hasChurn } = model;
  const c = colors();
  const canvas = $('#canvas');
  const ctx = canvas.getContext('2d');
  const cssW = $('#chart').clientWidth;
  const dpr = window.devicePixelRatio || 1;
  const narrow = cssW < 600;
  const L = narrow ? 86 : 132, R = 10;
  const lanes = tl.contributors.filter((x) => x.commits > 0).slice(0, LANES);
  const H_COM = narrow ? 170 : 220, H_CH = hasChurn ? (narrow ? 70 : 90) : 0, LANE = 16, AX = 24, GAP = 16;
  // (lines of code over time: from the weekly churn, so only where GitHub gives it)
  const H_LOC = hasChurn ? (narrow ? 48 : 60) : 0;
  // (releases get a thin strip of dots above the bars)
  const yRel = 8, yCom = releases.length ? 22 : 8, yCh = yCom + H_COM + GAP, yLoc = yCh + H_CH + (hasChurn ? GAP : 0);
  const yLanes = yLoc + H_LOC + (H_LOC ? GAP : 0) + 6;
  const yAx = yLanes + lanes.length * LANE + 4;
  const cssH = yAx + AX;
  canvas.width = Math.round(cssW * dpr);
  canvas.height = Math.round(cssH * dpr);
  canvas.style.height = cssH + 'px';
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, cssW, cssH);
  const plotW = cssW - L - R;
  const [f0, f1] = fullRange();
  const [v0, v1] = zoom ? [zoom.t0, zoom.t1] : [f0, f1];
  const xT = (ts) => L + ((ts - v0) / (v1 - v0)) * plotW;
  /** a span's bar: x and width, a pixel apart when there is room */
  const bar = (ts, span) => {
    const a = xT(ts), b = xT(ts + span), w = b - a;
    return [a, Math.max(1, w > 3 ? w - 1 : w)];
  };
  const series = seriesFor(v0, v1, plotW);
  const unit = series.daily ? 'day' : 'week';
  ctx.font = '11px system-ui, sans-serif';
  ctx.textBaseline = 'middle';
  // (the data is clipped to the plot; labels sit outside it)
  const clipPlot = () => { ctx.save(); ctx.beginPath(); ctx.rect(L, 0, plotW, cssH); ctx.clip(); };

  // the leaderboard's period, shaded behind everything
  clipPlot();
  if (board.mode !== 'all' && model.months) {
    const p = period();
    const a = xT(weeksTs[p.from]), b = xT(weeksTs[p.to - 1] + WEEK_S);
    ctx.fillStyle = withAlpha(c.accent, 0.12);
    ctx.fillRect(a, yCom, Math.max(b - a, 2), yAx - yCom);
  }
  ctx.restore();

  // commits per day or week: grid, bars, average
  const top = niceMax(series.items.reduce((m, it) => Math.max(m, it.commits), 0));
  const yC = (v) => yCom + H_COM - (v / top) * H_COM;
  ctx.strokeStyle = c.grid;
  ctx.fillStyle = c.muted;
  ctx.textAlign = 'right';
  ctx.lineWidth = 1;
  for (let k = 0; k <= 4; k++) {
    const v = (top * k) / 4, y = Math.round(yC(v)) + 0.5;
    ctx.beginPath(); ctx.moveTo(L, y); ctx.lineTo(cssW - R, y); ctx.stroke();
    ctx.fillText(compact.format(v), L - 6, y);
  }
  ctx.save();
  ctx.translate(12, yCom + H_COM / 2);
  ctx.rotate(-Math.PI / 2);
  ctx.textAlign = 'center';
  ctx.fillText(`commits / ${unit}`, 0, 0);
  ctx.restore();

  clipPlot();
  for (const it of series.items) {
    if (!it.commits) continue;
    ctx.fillStyle = withAlpha(c.accent, it.avg ? 0.2 : 0.45);
    const [x, w] = bar(it.ts, it.span);
    const y = yC(it.commits);
    ctx.fillRect(x, y, w, yCom + H_COM - y);
  }
  ctx.strokeStyle = c.accent;
  ctx.lineWidth = 1.5;
  ctx.lineJoin = 'round';
  ctx.beginPath();
  series.items.forEach((it, i) => { const px = xT(it.ts + it.span / 2), py = yC(it.smooth); i ? ctx.lineTo(px, py) : ctx.moveTo(px, py); });
  ctx.stroke();

  ctx.restore();

  // releases: dots in a strip above the bars, merged where they crowd (a bigger dot for more);
  // stable releases solid, pre-releases faint. Hovering a day or week with releases shows them.
  clipPlot();
  const groups = [];
  for (const r of [...releases].sort((a, b) => a.ts - b.ts)) {
    if (r.ts < v0 || r.ts > v1) continue;
    const px = xT(r.ts), g = groups[groups.length - 1];
    if (g && px - g.x0 < 7) { g.n++; g.x1 = px; g.stable ||= !r.pre; } else groups.push({ x0: px, x1: px, n: 1, stable: !r.pre });
  }
  for (const g of groups) {
    const px = (g.x0 + g.x1) / 2;
    ctx.fillStyle = withAlpha(c.release, g.stable ? 0.95 : 0.45);
    ctx.beginPath(); ctx.arc(px, yRel + 2, Math.min(2.5 + Math.log2(g.n), 5), 0, Math.PI * 2); ctx.fill();
  }
  ctx.restore();

  // churn (weekly: GitHub gives lines by week only): added up, removed down, square-root scale
  if (hasChurn) {
    const mid = yCh + H_CH / 2;
    const s = Math.sqrt(Math.max(tl.maxAdditions, tl.maxDeletions, 1));
    const h = (v) => (Math.sqrt(v) / s) * (H_CH / 2);
    ctx.strokeStyle = c.grid;
    ctx.beginPath(); ctx.moveTo(L, Math.round(mid) + 0.5); ctx.lineTo(cssW - R, Math.round(mid) + 0.5); ctx.stroke();
    clipPlot();
    tl.weeks.forEach((w, i) => {
      const ts = weeksTs[i];
      if (ts + WEEK_S <= v0 || ts >= v1) return;
      const [x, bw] = bar(ts, WEEK_S);
      if (w.additions) { ctx.fillStyle = withAlpha(c.add, 0.75); const hh = h(w.additions); ctx.fillRect(x, mid - hh, bw, hh); }
      if (w.deletions) { ctx.fillStyle = withAlpha(c.del, 0.75); const hh = h(w.deletions); ctx.fillRect(x, mid, bw, hh); }
    });
    ctx.restore();
    ctx.fillStyle = c.muted;
    ctx.textAlign = 'right';
    ctx.fillText('+' + compact.format(Math.max(tl.maxAdditions, tl.maxDeletions)), L - 6, yCh + 6);
    ctx.fillText('−' + compact.format(Math.max(tl.maxAdditions, tl.maxDeletions)), L - 6, yCh + H_CH - 6);
    ctx.fillText(series.daily ? 'lines/wk √' : 'lines √', L - 6, mid);
  }

  // lines of code over time: the running total of lines added minus removed, week by week
  if (H_LOC) {
    const vals = tl.weeks.map((w) => w.netLines);
    const lo = Math.min(0, ...vals), hi = Math.max(1, ...vals);
    const yL = (v) => yLoc + H_LOC - ((v - lo) / (hi - lo)) * H_LOC;
    const LOC_COLOR = '#8a5cd6';
    ctx.strokeStyle = c.grid;
    ctx.lineWidth = 1;
    ctx.beginPath(); ctx.moveTo(L, Math.round(yL(0)) + 0.5); ctx.lineTo(cssW - R, Math.round(yL(0)) + 0.5); ctx.stroke();
    clipPlot();
    ctx.beginPath();
    let started = false;
    tl.weeks.forEach((w, i) => {
      const a = xT(weeksTs[i]), b = xT(weeksTs[i] + WEEK_S), y = yL(w.netLines);
      if (!started) { ctx.moveTo(a, yL(0)); started = true; }
      ctx.lineTo(a, y);
      ctx.lineTo(b, y);
    });
    if (started) {
      ctx.lineTo(xT(weeksTs[weeksTs.length - 1] + WEEK_S), yL(0));
      ctx.closePath();
      ctx.fillStyle = withAlpha(LOC_COLOR, 0.35);
      ctx.fill();
    }
    ctx.strokeStyle = withAlpha(LOC_COLOR, 0.9);
    ctx.lineWidth = 1.25;
    ctx.beginPath();
    tl.weeks.forEach((w, i) => {
      const a = xT(weeksTs[i]), b = xT(weeksTs[i] + WEEK_S), y = yL(w.netLines);
      i ? ctx.lineTo(a, y) : ctx.moveTo(a, y);
      ctx.lineTo(b, y);
    });
    ctx.stroke();
    ctx.restore();
    ctx.fillStyle = c.muted;
    ctx.textAlign = 'right';
    ctx.fillText(compact.format(hi), L - 6, yLoc + 6);
    ctx.fillText('lines of code', L - 6, yLoc + H_LOC - 6);
  }

  // contributor lanes (weekly): one row per top author, each week shaded by their commits
  const W0 = packed.W;
  lanes.forEach((ct, li) => {
    const y = yLanes + li * LANE;
    const login = contribs[ct.index].author?.login ?? 'unknown';
    ctx.fillStyle = c.fg;
    ctx.textAlign = 'right';
    const label = login.length > (narrow ? 11 : 18) ? login.slice(0, narrow ? 10 : 17) + '…' : login;
    ctx.fillText(label, L - 6, y + LANE / 2);
    if (li % 2 === 0) { ctx.fillStyle = withAlpha(c.grid, 0.6); ctx.fillRect(L, y, plotW, LANE); }
    let maxC = 1;
    const base = ct.index * W0 * 3;
    for (let i = 0; i < W0; i++) maxC = Math.max(maxC, packed.data[base + i * 3]);
    clipPlot();
    for (let i = 0; i < W0; i++) {
      const v = packed.data[base + i * 3];
      const ts = weeksTs[i];
      if (!v || ts + WEEK_S <= v0 || ts >= v1) continue;
      const [x, bw] = bar(ts, WEEK_S);
      ctx.fillStyle = withAlpha(c.accent, 0.2 + 0.8 * Math.sqrt(v / maxC));
      ctx.fillRect(x, y + 2, bw, LANE - 4);
    }
    ctx.restore();
  });

  // the time axis
  ctx.fillStyle = c.muted;
  ctx.strokeStyle = c.line;
  ctx.textAlign = 'center';
  ctx.beginPath(); ctx.moveTo(L, yAx + 0.5); ctx.lineTo(cssW - R, yAx + 0.5); ctx.stroke();
  let lastX = -1e9;
  for (const tk of timeTicks(v0, v1, plotW, series.daily)) {
    const px = xT(tk.ts), lx = xT(tk.mid ?? tk.ts);
    if (lx < L + 4 || lx > cssW - R - 8 || lx - lastX < 30) continue;
    if (px >= L) { ctx.beginPath(); ctx.moveTo(Math.round(px) + 0.5, yAx); ctx.lineTo(Math.round(px) + 0.5, yAx + 4); ctx.stroke(); }
    ctx.fillText(tk.label, lx, yAx + 14);
    lastX = lx;
  }

  layout = { L, R, plotW, v0, v1, series, yCom, H_COM, yLanes, lanes, LANE, cssW, cssH, yAx };
  $('#cursor').style.height = yAx + 'px';
  const zoomed = !!zoom;
  $('#zoom-reset').hidden = !zoomed;
  $('#lg-bars').textContent = `commits / ${unit}`;
  $('#lg-loc').hidden = !hasChurn;
  $('#lg-avg').textContent = series.daily ? '7-day average' : '4-week average';
  $('#chart-res').textContent = `${series.daily ? 'Daily' : 'Weekly'} · ${zoomed ? 'double-click or Reset to zoom out' : 'drag across to zoom in'}`;
  model.timing.render = performance.now() - t0;
  showTiming();
}

function showTiming() {
  const t = model.timing;
  const f = (ms) => (ms < 0.1 ? 'under 0.1' : ms < 10 ? ms.toFixed(1) : ms.toFixed(0)) + ' ms';
  const fetchPart = (t.cached ? 'from this tab’s cache' : `${t.requests} request${t.requests === 1 ? '' : 's'}`) +
    (t.extraRequests ? `, then ${t.extraRequests} for the detail panels` : '');
  const parts = [
    model.local ? `Read <b>${f(t.fetch)}</b> (from this computer, no requests)` : `Fetch <b>${f(t.fetch)}</b> (${fetchPart})`,
    `pack <b>${f(t.pack)}</b>`,
    `wasm <b>${f(t.wasm)}</b> (${fmt.format(t.cells)} contributor-weeks)`,
    `draw <b>${f(t.render)}</b>`,
  ];
  if (t.detail != null) parts.splice(3, 0, `days + hours <b>${f(t.detail)}</b>`);
  if (rate) parts.push(`API ${rate.rem}/${rate.limit} left this hour`);
  let note = '';
  if (model.lines) note = `<br>Lines added and removed: counted with GitHub GraphQL, ${fmt.format(model.lines.commits.length)} commits (all authors).`;
  else if (!model.hasChurn && model.tl.total > 0) note = '<br>No line counts: GitHub omits them for repositories with 10,000 or more commits. Count them below.';
  $('#timing').innerHTML = parts.join(' · ') + note;
}

// ------------------------------------------------------------ hover

function hover(e) {
  if (!model || !layout) return;
  const rect = $('#canvas').getBoundingClientRect();
  const mx = e.clientX - rect.left, my = e.clientY - rect.top;
  if (drag) return showDrag(mx);
  const { L, plotW, v0, v1, series, yLanes, lanes, LANE, cssW, yAx } = layout;
  if (mx < L || mx > L + plotW || my > yAx) return leave();
  const ts = v0 + ((mx - L) / plotW) * (v1 - v0);
  const wi = weekIndexAt(ts);
  if (wi < 0) return leave();
  const w = model.tl.weeks[wi];
  // the bar under the pointer: a day or a week
  const item = series.items.find((it) => ts >= it.ts && ts < it.ts + it.span);
  const cur = $('#cursor');
  cur.style.display = 'block';
  const centre = item ? item.ts + item.span / 2 : model.weeksTs[wi] + WEEK_S / 2;
  cur.style.left = Math.round(L + ((centre - v0) / (v1 - v0)) * plotW) + 'px';
  const rows = [];
  let title;
  if (series.daily && item && item.avg) {
    title = `Week of ${dateStr(model.weeksTs[wi])}`;
    rows.push(['Commits / day (week’s average)', item.commits.toFixed(1)], ['Commits (week)', fmt.format(w.commits)], ['Day by day', 'only for the last 12 months']);
  } else if (series.daily && item) {
    title = new Date(item.ts * 1000).toLocaleDateString(undefined, { weekday: 'short', year: 'numeric', month: 'short', day: 'numeric', timeZone: 'UTC' });
    rows.push(['Commits', fmt.format(item.commits)], ['7-day average', item.smooth.toFixed(1)]);
    rows.push([`Week of ${dateStr(model.weeksTs[wi])}`, `${fmt.format(w.commits)} commits`]);
  } else {
    title = `Week of ${dateStr(model.weeksTs[wi])}`;
    rows.push(['Commits', fmt.format(w.commits)], ['4-week average', w.smooth.toFixed(1)]);
  }
  rows.push(['Active authors (week)', fmt.format(w.active)]);
  if (model.hasChurn) {
    rows.push(['Lines (week)', `+${fmt.format(w.additions)} / −${fmt.format(w.deletions)}`]);
    rows.push(['Lines of code (net)', fmt.format(w.netLines)]);
  }
  rows.push(['Total so far', fmt.format(w.cumulative)]);
  const li = Math.floor((my - yLanes) / LANE);
  let who = '';
  if (my >= yLanes && li >= 0 && li < lanes.length) {
    const ct = lanes[li];
    const v = model.packed.data[(ct.index * model.packed.W + wi) * 3];
    who = `${model.contribs[ct.index].author?.login ?? 'unknown'}: ${fmt.format(v)} commit${v === 1 ? '' : 's'} that week, ${fmt.format(ct.commits)} in all`;
  }
  const lo = item ? item.ts : model.weeksTs[wi], hi = lo + (item ? item.span : WEEK_S);
  const rel = model.releases.filter((r) => r.ts >= lo && r.ts < hi);
  // (the cursor turns release-coloured where there are releases)
  cur.classList.toggle('rel', rel.length > 0);
  const tip = $('#tip');
  tip.innerHTML = '';
  const b = document.createElement('b');
  b.textContent = title;
  tip.append(b);
  for (const [k, v] of rows) {
    const d = document.createElement('div');
    d.className = 'row';
    d.innerHTML = '<span class="muted"></span><span></span>';
    d.firstChild.textContent = k;
    d.lastChild.textContent = v;
    tip.append(d);
  }
  if (who) { const d = document.createElement('div'); d.style.marginTop = '4px'; d.textContent = who; tip.append(d); }
  if (rel.length) {
    const d = document.createElement('div');
    d.style.marginTop = '4px';
    d.style.color = 'var(--release)';
    d.textContent = 'Released: ' + rel.slice(0, 4).map((r) => r.name).join(', ') + (rel.length > 4 ? ` +${rel.length - 4}` : '');
    tip.append(d);
  }
  tip.style.display = 'block';
  const tw = tip.offsetWidth;
  const left = mx + 14 + tw > cssW ? mx - 14 - tw : mx + 14;
  tip.style.left = Math.max(0, left) + 'px';
  tip.style.top = Math.max(0, Math.min(my - 20, layout.cssH - tip.offsetHeight)) + 'px';
}

// ------------------------------------------------------------ zoom: drag across the chart

/** a drag in progress: where it started (px); a short one is a click (it picks the week) */
let drag = null;

function tsAtX(x) {
  const { L, plotW, v0, v1 } = layout;
  return v0 + (Math.min(Math.max(x - L, 0), plotW) / plotW) * (v1 - v0);
}

function showDrag(mx) {
  const sel = $('#zoom-sel');
  const { L, plotW, yAx } = layout;
  const a = Math.min(Math.max(Math.min(drag.x, mx), L), L + plotW), b = Math.min(Math.max(Math.max(drag.x, mx), L), L + plotW);
  drag.moved = drag.moved || Math.abs(mx - drag.x) > 6;
  sel.hidden = !drag.moved;
  sel.style.left = a + 'px';
  sel.style.width = b - a + 'px';
  sel.style.height = yAx + 'px';
  $('#tip').style.display = 'none';
}

function setZoom(t0, t1) {
  const [f0, f1] = fullRange();
  t0 = Math.max(t0, f0);
  t1 = Math.min(t1, f1);
  // (at least two days on screen)
  if (t1 - t0 < 2 * DAY_S) { const m = (t0 + t1) / 2; t0 = m - DAY_S; t1 = m + DAY_S; }
  zoom = t0 <= f0 && t1 >= f1 ? null : { t0, t1 };
  leave();
  draw();
}

function pickWeekAt(x) {
  const wi = weekIndexAt(tsAtX(x));
  if (wi < 0) return;
  const month = Math.max(0, model.months.findIndex((m) => wi >= m.from && wi < m.to));
  setBoard({ mode: board.mode === 'all' ? 'week' : board.mode, week: wi, month, showAll: false });
}

function leave() {
  $('#cursor').style.display = 'none';
  $('#tip').style.display = 'none';
}

// ------------------------------------------------------------ wiring

$('#form').addEventListener('submit', (e) => { e.preventDefault(); track($('#repo').value); });

// ------------------------------------------------------------ a local repository

// On a desktop browser that can hand the page a folder: Open (next to Track), or a folder dropped
// on the page. Its .git is read here (localgit.js), nothing goes anywhere, and the playback plays
// it; the other panels come from GitHub, so they stay hidden.
const canOpen = ('showDirectoryPicker' in window || 'webkitdirectory' in document.createElement('input')) && matchMedia('(pointer: fine)').matches;
if (canOpen) {
  $('#open').hidden = $('#open2').hidden = false;
  $('#repo').placeholder = $('#repo2').placeholder = 'github.com/owner/repo, or open a folder';
}

async function openLocal(getDir) {
  if (loading) return;
  loading = true;
  try {
    setStatus('Opening the repository…');
    const dir = await getDir();
    if (!dir) { if ($('#status').textContent === 'Opening the repository…') setStatus(''); return; }
    const t0 = performance.now();
    const hist = await readHistory(dir, (t) => setStatus(t));
    const { commits } = hist;
    if (!commits.length) throw new Error('This repository has no commits on its current branch.');
    const readMs = performance.now() - t0;
    setStatus(`${dir.name}: ${fmt.format(commits.length)} commits, read from this computer.`);
    // (shown as file://name: a page only ever learns a folder's name, not where it is)
    const address = `file://${dir.name}`;
    $('#repo').value = $('#repo2').value = address;
    $('#go').disabled = false;
    history.replaceState(null, '', `?repo=${encodeURIComponent(address)}`);
    if (dir.handle) rememberFolder(dir.name, dir.handle);
    // the whole overview from the history, as for a repository on GitHub, and its playback
    const o = localOverview(dir.name, hist);
    document.body.classList.add('local');
    present(address, o.info, o.contribs, o.releases, { fetch: readMs, requests: 0, cached: false }, { name: dir.name, commits, extras: o.extras });
    $('#result').scrollIntoView({ behavior: 'smooth', block: 'start' });
  } catch (e) {
    if (e?.name === 'AbortError') setStatus(''); // (the picker closed)
    else if (e?.name === 'SecurityError' || e?.name === 'NotAllowedError') setStatus('The browser opens a folder only on a click: press Open to choose it.', true);
    else setStatus(e?.message || String(e), true);
  } finally {
    loading = false;
  }
}

// The folders opened here, kept by name (Chrome and Edge can keep a folder: its handle, in
// IndexedDB), so file://name opens one again; the browser asks for permission again when it must.
const foldersDb = (() => {
  let p = null;
  return () => (p ??= new Promise((resolve) => {
    try {
      const r = indexedDB.open('gitjourney-local', 1);
      r.onupgradeneeded = () => r.result.createObjectStore('folders');
      r.onsuccess = () => resolve(r.result);
      r.onerror = r.onblocked = () => resolve(null);
    } catch { resolve(null); }
  }));
})();
async function rememberFolder(name, handle) {
  const d = await foldersDb();
  try { d?.transaction('folders', 'readwrite').objectStore('folders').put(handle, name.toLowerCase()); } catch {}
}
async function folderNamed(name) {
  const d = await foldersDb();
  if (!d) return null;
  return new Promise((resolve) => {
    try {
      const q = d.transaction('folders').objectStore('folders').get(name.toLowerCase());
      q.onsuccess = () => resolve(q.result ?? null);
      q.onerror = () => resolve(null);
    } catch { resolve(null); }
  });
}

/** file://name: the folder this browser opened under that name (asking for permission again if
 *  it must), else the picker to choose it. `auto` (the page opening with it in its address): only
 *  if the browser still allows it without asking, since asking needs a click. */
function openNamed(name, auto = false) {
  $('#repo').value = $('#repo2').value = `file://${name}`;
  $('#go').disabled = !wasm;
  return openLocal(async () => {
    const h = await folderNamed(name);
    if (h) {
      let p = await h.queryPermission?.({ mode: 'read' });
      if (p !== 'granted' && !auto) p = await h.requestPermission?.({ mode: 'read' });
      if (p === 'granted') return gitDirFromHandle(h);
      if (auto) { setStatus(`Press Track to open file://${name} again (the browser asks first).`); return null; }
      throw new Error(`The browser didn’t give access to ${name}. Press Track to ask again, or Open to pick it.`);
    }
    if (auto) { setStatus(`This browser hasn’t opened a folder called ${name}: press Open to pick it.`); return null; }
    if (!canOpen) throw new Error('Opening a local repository needs a desktop browser.');
    if ('showDirectoryPicker' in window) {
      setStatus(`Choose the folder ${name} (this browser hasn’t opened it before)…`);
      return gitDirFromHandle(await window.showDirectoryPicker({ id: 'gitjourney-repo', mode: 'read' }));
    }
    $('#open-input').click();
    return null;
  });
}

/** Open (in the hero, or the top bar's folder button): the folder picker. */
function pickFolder() {
  if ('showDirectoryPicker' in window) openLocal(async () => gitDirFromHandle(await window.showDirectoryPicker({ id: 'gitjourney-repo', mode: 'read' })));
  else $('#open-input').click();
}
$('#open').addEventListener('click', pickFolder);
$('#open2').addEventListener('click', pickFolder);
$('#open-input').addEventListener('change', (e) => {
  const files = e.target.files;
  if (files?.length) openLocal(async () => gitDirFromFiles(files));
  e.target.value = '';
});

if (canOpen) {
  let depth = 0;
  const hasFiles = (e) => [...(e.dataTransfer?.types ?? [])].includes('Files');
  addEventListener('dragenter', (e) => { if (hasFiles(e)) { depth++; document.body.classList.add('drop-over'); } });
  addEventListener('dragleave', () => { if (--depth <= 0) { depth = 0; document.body.classList.remove('drop-over'); } });
  addEventListener('dragover', (e) => { if (hasFiles(e)) e.preventDefault(); });
  addEventListener('drop', (e) => {
    depth = 0;
    document.body.classList.remove('drop-over');
    const item = [...(e.dataTransfer?.items ?? [])].find((i) => i.kind === 'file');
    if (!item) return;
    e.preventDefault();
    // (both asked for now: a drop's items are only readable during the event)
    const handle = item.getAsFileSystemHandle?.();
    const files = handle ? null : filesFromDrop(item);
    openLocal(async () => {
      if (handle) {
        const h = await handle;
        if (h?.kind !== 'directory') throw new Error('Drop a folder: the repository’s folder.');
        return gitDirFromHandle(h);
      }
      return gitDirFromFiles(await files);
    });
  });
}
// the top bar: shown once the main repo box has scrolled away; its box and the main one stay in step
$('#form2').addEventListener('submit', (e) => { e.preventDefault(); track($('#repo2').value); });
$('#repo2').addEventListener('input', () => { $('#repo').value = $('#repo2').value; $('#go').disabled = loading || !wasm || !$('#repo').value.trim(); });
$('#topbar-logo').addEventListener('click', (e) => { e.preventDefault(); window.scrollTo({ top: 0, behavior: 'smooth' }); });
// (the bar's show / hide and the flight into it: header.js)
$('#repo').addEventListener('input', () => {
  $('#repo2').value = $('#repo').value; $('#go').disabled = loading || !wasm || !$('#repo').value.trim(); });
for (const b of document.querySelectorAll('.examples button')) b.addEventListener('click', () => track(b.dataset.repo));
$('#canvas').addEventListener('mousemove', hover);
$('#canvas').addEventListener('mouseleave', leave);
// on the timeline: a drag zooms into that range; a click picks the week (or its month) for the
// leaderboard; a double-click zooms out
$('#canvas').addEventListener('pointerdown', (e) => {
  if (!model || !layout || e.button !== 0) return;
  const x = e.clientX - $('#canvas').getBoundingClientRect().left;
  if (x < layout.L || x > layout.L + layout.plotW) return;
  $('#canvas').setPointerCapture(e.pointerId);
  drag = { x, moved: false };
});
$('#canvas').addEventListener('pointermove', (e) => { if (drag) hover(e); });
$('#canvas').addEventListener('pointerup', (e) => {
  if (!drag) return;
  const x = e.clientX - $('#canvas').getBoundingClientRect().left;
  const d = drag;
  drag = null;
  $('#zoom-sel').hidden = true;
  if (d.moved) setZoom(tsAtX(Math.min(d.x, x)), tsAtX(Math.max(d.x, x)));
  else pickWeekAt(x);
});
$('#canvas').addEventListener('pointercancel', () => { drag = null; $('#zoom-sel').hidden = true; });
$('#canvas').addEventListener('dblclick', () => { if (zoom) { zoom = null; leave(); draw(); } });
$('#zoom-reset').addEventListener('click', () => { zoom = null; leave(); draw(); });
for (const b of document.querySelectorAll('#board-period button')) {
  b.addEventListener('click', () => setBoard({ mode: b.dataset.mode, showAll: false }));
}
const stepPeriod = (d) => {
  if (!model) return;
  if (board.mode === 'week') setBoard({ week: Math.max(0, Math.min(model.weeksTs.length - 1, board.week + d)), showAll: false });
  else if (board.mode === 'month') setBoard({ month: Math.max(0, Math.min(model.months.length - 1, board.month + d)), showAll: false });
};
$('#prev').addEventListener('click', () => stepPeriod(-1));
$('#next').addEventListener('click', () => stepPeriod(1));
$('#load-commits').addEventListener('click', () => loadCommits(null));
$('#lines-gql').addEventListener('click', () => { if (!linesJob && model) countWithGraphql(); });
$('#lines-cancel').addEventListener('click', () => linesJob?.abort());
$('#token-toggle').addEventListener('click', () => {
  const panel = $('#token-panel');
  panel.hidden = !panel.hidden;
  $('#token-toggle').setAttribute('aria-expanded', String(!panel.hidden));
  $('#token-remember').checked = tokenRemembered();
  $('#token-msg').textContent = '';
  if (!panel.hidden) $('#token-input').focus();
});
$('#token-panel').addEventListener('submit', (e) => { e.preventDefault(); saveTokenFromForm(); });
$('#token-clear').addEventListener('click', () => {
  storeToken('', false);
  rate = null;
  $('#token-input').value = '';
  $('#token-msg').className = 'small';
  $('#token-msg').textContent = 'Removed from this browser.';
  showTokenState();
  if (model) showTiming();
});
initPlayback({
  gh, fmt, hasToken: () => !!token, getRate: () => rate,
  // (the tracker's weekly commit counts: the playback's density bars over all time, free)
  weekly: () => (model ? { weeksTs: model.weeksTs, commits: model.tl.weeks.map((w) => w.commits) } : null),
  daily: () => (model && model.daily ? { startTs: model.daily.startTs, counts: model.daily.counts } : null),
  // (a commit's counted lines, for the strip's tooltip)
  lineCounts: (sha) => model?.lines?.map.get(sha) ?? null,
});
initFighter();
{
  let histCommits = [];
  onHistory((e) => {
    if (e.reset) histCommits = e.commits.slice();
    else if (e.commits.length) histCommits.push(...e.commits);
    if (e.progress?.done && histCommits.length) fillExtrasFromHistory(histCommits);
  });
}
$('#token-remember').addEventListener('change', (e) => { if (token) storeToken(token, e.target.checked); });
showTokenState();
$('#board-more').addEventListener('click', () => { board.showAll = !board.showAll; renderBoard(); });
let resizeFrame = 0;
new ResizeObserver(() => {
  cancelAnimationFrame(resizeFrame);
  resizeFrame = requestAnimationFrame(() => {
    draw();
    const spark = document.querySelector('tr.detail canvas');
    if (spark && board.open != null) drawSpark(spark, board.open, period());
  });
}).observe($('#chart'));
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', draw);

try {
  const { instance } = await WebAssembly.instantiateStreaming(fetch('gitjourney_web.wasm'), {});
  wasm = instance.exports;
  setStatus('');
  $('#go').disabled = !$('#repo').value.trim();
  const q = new URLSearchParams(location.search).get('repo');
  const named = q && /^file:\/\/\/?([^/].*?)\/*$/i.exec(q);
  if (named) openNamed(named[1], true);
  else if (q) track(q);
} catch (e) {
  setStatus(`Could not load the wasm (run ./build.sh, then ./serve.sh): ${e.message}`, true);
}
