// GitHub tracker: fetches a public repo's stats from the GitHub API, builds its timeline in wasm
// (webapp_web.wasm: timeline_build, see core/src/timeline.rs) and draws it on a canvas.

const $ = (s) => document.querySelector(s);
const API = 'https://api.github.com';
const CACHE_MS = 10 * 60 * 1000;
const LANES = 12; // contributor rows drawn
// the wasm result's layout (Timeline::encode)
const HEADER = 8, WEEK_FIELDS = 6, CONTRIB_FIELDS = 6;
const WEEK_S = 7 * 86400;
const ENTRY_FIELDS = 5; // a leaderboard entry (timeline::encode_board)
const BOARD_TOP = 25; // rows shown before "Show all"
// the leaderboard's period: mode, and the week / month index per mode
const board = { mode: 'week', week: 0, month: 0, showAll: false };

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

/** "owner/repo" from an address: owner/repo, github.com/owner/repo/..., https://…, git@github.com:owner/repo.git */
export function parseRepo(input) {
  const s = input.trim().replace(/\/+$/, '').replace(/\.git$/i, '');
  const m =
    s.match(/^(?:https?:\/\/)?(?:www\.)?github\.com\/([\w.-]+)\/([\w.-]+)/i) ||
    s.match(/^(?:ssh:\/\/)?git@github\.com[:/]([\w.-]+)\/([\w.-]+)/i) ||
    s.match(/^([\w.-]+)\/([\w.-]+)$/);
  return m ? `${m[1]}/${m[2]}` : null;
}

// ------------------------------------------------------------ GitHub API

function cacheGet(key) {
  try {
    const c = JSON.parse(sessionStorage.getItem(key));
    if (c && Date.now() - c.t < CACHE_MS) return c.d;
  } catch {}
  return undefined;
}
function cacheSet(key, d) {
  try { sessionStorage.setItem(key, JSON.stringify({ t: Date.now(), d })); } catch {}
}

/** GET path; `stats` endpoints answer 202 while GitHub computes them: retried with backoff. */
async function gh(path, { stats = false, onWait } = {}) {
  const key = 'gh:' + path;
  const hit = cacheGet(key);
  if (hit !== undefined) return { data: hit, cached: true, requests: 0 };
  let requests = 0;
  for (let attempt = 0; ; attempt++) {
    const r = await fetch(API + path, { headers: { Accept: 'application/vnd.github+json' } });
    requests++;
    const rem = r.headers.get('x-ratelimit-remaining');
    if (rem !== null) rate = { rem: +rem, limit: +r.headers.get('x-ratelimit-limit'), reset: +r.headers.get('x-ratelimit-reset') };
    if (r.status === 202 && stats) {
      if (attempt >= 6) throw new Error('GitHub is still computing this repo’s stats. Try again in a minute.');
      onWait?.(attempt);
      await sleep(1500 + attempt * 1000);
      continue;
    }
    if (r.status === 204) return { data: [], cached: false, requests };
    if (r.status === 404) throw new Error('Repository not found (it may be private).');
    if (r.status === 403 || r.status === 429) {
      throw new Error(rate && rate.rem === 0
        ? `GitHub API rate limit reached (${rate.limit}/hour without sign-in). It resets at ${new Date(rate.reset * 1000).toLocaleTimeString()}.`
        : `GitHub refused the request (${r.status}).`);
    }
    if (!r.ok) throw new Error(`GitHub API error ${r.status}.`);
    const data = await r.json();
    cacheSet(key, data);
    return { data, cached: false, requests };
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
    weeks.push({ commits: out[o], additions: out[o + 1], deletions: out[o + 2], active: out[o + 3], smooth: out[o + 4], cumulative: out[o + 5] });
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
  const repo = parseRepo(input);
  if (!repo) {
    setStatus('Enter a GitHub project: owner/repo or a github.com address.', true);
    return;
  }
  loading = true;
  $('#go').disabled = true;
  $('#repo').value = repo;
  history.replaceState(null, '', `?repo=${encodeURIComponent(repo)}`);
  setStatus(`Fetching ${repo}…`);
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
    const tFetch = performance.now() - t0;
    const contribs = Array.isArray(stats.data) ? stats.data.filter((c) => c && Array.isArray(c.weeks)) : [];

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
    const rel = (Array.isArray(releases.data) ? releases.data : [])
      .filter((r) => !r.draft && r.published_at)
      .map((r) => {
        const ts = Date.parse(r.published_at) / 1000;
        return { name: r.name || r.tag_name, tag: r.tag_name, ts, week: weekOf(ts), pre: r.prerelease, url: r.html_url };
      })
      .filter((r) => r.week >= 0);

    model = {
      repo, info: info.data, weeksTs, tl, packed, contribs, releases: rel,
      releasesCapped: Array.isArray(releases.data) && releases.data.length === 100,
      hasChurn: tl.maxAdditions + tl.maxDeletions > 0,
      timing: {
        fetch: tFetch, pack: tPack, wasm: tWasm, render: 0,
        requests: info.requests + stats.requests + releases.requests,
        cached: info.cached && stats.cached && releases.cached,
        cells: packed.W * packed.C,
      },
    };
    model.months = monthsOf(weeksTs);
    const latest = tl.lastActive ?? Math.max(weeksTs.length - 1, 0);
    board.week = latest;
    board.month = Math.max(0, model.months.findIndex((m) => latest >= m.from && latest < m.to));
    board.showAll = false;
    leave();
    showSummary();
    $('#result').hidden = false;
    document.body.classList.add('loaded');
    renderBoard();
    draw();
    setStatus(contribs.length ? '' : 'No commit stats for this repo yet (empty, or GitHub has not computed them).');
  } catch (e) {
    setStatus(e.message || String(e), true);
  } finally {
    loading = false;
    $('#go').disabled = !$('#repo').value.trim();
  }
}

function showSummary() {
  const { info, tl, releases, weeksTs, contribs } = model;
  const a = $('#r-name');
  a.textContent = info.full_name;
  a.href = info.html_url;
  $('#r-desc').textContent = info.description || '';
  $('#r-meta').textContent = [info.language, info.license?.spdx_id && info.license.spdx_id !== 'NOASSERTION' ? info.license.spdx_id : null, info.archived ? 'archived' : null]
    .filter(Boolean).join(' · ');
  const span = tl.firstActive != null ? `${dateStr(weeksTs[tl.firstActive], { year: 'numeric', month: 'short' })} – ${dateStr(weeksTs[tl.lastActive], { year: 'numeric', month: 'short' })}` : '–';
  const busiest = tl.busiest != null ? `${fmt.format(tl.weeks[tl.busiest].commits)}` : '–';
  const busiestWhen = tl.busiest != null ? `busiest week (${dateStr(weeksTs[tl.busiest])})` : 'busiest week';
  // (the stats endpoint lists the top authors only: 100 or 500 depending on GitHub's limit)
  const capped = contribs.length >= 100;
  const items = [
    [compact.format(info.stargazers_count), 'stars'],
    [compact.format(info.forks_count), 'forks'],
    [compact.format(info.open_issues_count), 'open issues + PRs'],
    [fmt.format(tl.total), capped ? `commits (top ${contribs.length} authors)` : 'commits on ' + info.default_branch],
    [fmt.format(contribs.length) + (capped ? '+' : ''), 'contributors'],
    [busiest, busiestWhen],
    [fmt.format(releases.length) + (model.releasesCapped ? '+' : ''), 'releases'],
    [span, 'active'],
    [dateStr(Date.parse(info.pushed_at) / 1000), 'last push'],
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

function renderBoard() {
  if (!model) return;
  const p = period();
  for (const b of document.querySelectorAll('.seg button')) b.setAttribute('aria-selected', String(b.dataset.mode === board.mode));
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
  $('table.board').classList.toggle('no-churn', !model.hasChurn);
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
  for (const r of shown) {
    const author = model.contribs[r.index].author;
    const tr = document.createElement('tr');
    if (r.rank <= 3) tr.className = 'top';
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
    if (model.hasChurn) {
      td[4].querySelector('.add').textContent = '+' + compact.format(r.additions);
      td[4].querySelector('.del').textContent = '−' + compact.format(r.deletions);
    }
    td[5].textContent = periodWeeks > 1 ? `${fmt.format(r.weeks)} / ${fmt.format(periodWeeks)}` : r.weeks ? '✓' : '';
    body.append(tr);
  }
  const more = $('#board-more');
  more.hidden = rows.length <= BOARD_TOP;
  more.textContent = board.showAll ? `Show top ${BOARD_TOP}` : `Show all ${fmt.format(rows.length)}`;
  $('#board-timing').textContent = `${fmt.format(rows.length)} author${rows.length === 1 ? '' : 's'}, ${fmt.format(total)} commits · ranked in ${ms < 0.1 ? 'under 0.1' : ms < 10 ? ms.toFixed(1) : ms.toFixed(0)} ms (wasm)`;
}

function setBoard(change) {
  Object.assign(board, change);
  renderBoard();
  draw();
}

// ------------------------------------------------------------ drawing

function niceMax(v) {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 2, 2.5, 5, 10]) if (m * p >= v) return m * p;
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
  const yCom = 8, yCh = yCom + H_COM + GAP, yLanes = yCh + H_CH + (hasChurn ? GAP : 0) + 6;
  const yAx = yLanes + lanes.length * LANE + 4;
  const cssH = yAx + AX;
  canvas.width = Math.round(cssW * dpr);
  canvas.height = Math.round(cssH * dpr);
  canvas.style.height = cssH + 'px';
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, cssW, cssH);
  const W = Math.max(tl.weeks.length, 1);
  const plotW = cssW - L - R;
  const step = plotW / W;
  const x = (i) => L + i * step;
  const bw = Math.max(1, step > 3 ? step - 1 : step);
  ctx.font = '11px system-ui, sans-serif';
  ctx.textBaseline = 'middle';

  // the leaderboard's period, shaded behind everything
  if (board.mode !== 'all' && model.months) {
    const p = period();
    ctx.fillStyle = withAlpha(c.accent, 0.12);
    ctx.fillRect(x(p.from), yCom, Math.max(x(p.to) - x(p.from), 2), yAx - yCom);
  }

  // commits per week: grid, bars, 4-week average
  const top = niceMax(tl.maxCommits);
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
  ctx.fillText('commits / week', 0, 0);
  ctx.restore();

  ctx.fillStyle = withAlpha(c.accent, 0.45);
  tl.weeks.forEach((w, i) => {
    if (w.commits > 0) { const y = yC(w.commits); ctx.fillRect(x(i), y, bw, yCom + H_COM - y); }
  });
  ctx.strokeStyle = c.accent;
  ctx.lineWidth = 1.5;
  ctx.lineJoin = 'round';
  ctx.beginPath();
  tl.weeks.forEach((w, i) => { const px = x(i) + bw / 2, py = yC(w.smooth); i ? ctx.lineTo(px, py) : ctx.moveTo(px, py); });
  ctx.stroke();

  // releases: a tick through the commit chart, a dot on top (stable brighter than pre-release)
  ctx.lineWidth = 1;
  for (const r of releases) {
    const px = Math.round(x(r.week) + bw / 2) + 0.5;
    ctx.strokeStyle = withAlpha(c.release, r.pre ? 0.25 : 0.55);
    ctx.beginPath(); ctx.moveTo(px, yCom); ctx.lineTo(px, yCom + H_COM); ctx.stroke();
    ctx.fillStyle = withAlpha(c.release, r.pre ? 0.5 : 1);
    ctx.beginPath(); ctx.arc(px, yCom + 2, 2.5, 0, Math.PI * 2); ctx.fill();
  }

  // churn: lines added up, removed down, on a square-root scale (a few huge weeks would flatten the rest)
  if (hasChurn) {
    const mid = yCh + H_CH / 2;
    const s = Math.sqrt(Math.max(tl.maxAdditions, tl.maxDeletions, 1));
    const h = (v) => (Math.sqrt(v) / s) * (H_CH / 2);
    ctx.strokeStyle = c.grid;
    ctx.beginPath(); ctx.moveTo(L, Math.round(mid) + 0.5); ctx.lineTo(cssW - R, Math.round(mid) + 0.5); ctx.stroke();
    tl.weeks.forEach((w, i) => {
      if (w.additions) { ctx.fillStyle = withAlpha(c.add, 0.75); const hh = h(w.additions); ctx.fillRect(x(i), mid - hh, bw, hh); }
      if (w.deletions) { ctx.fillStyle = withAlpha(c.del, 0.75); const hh = h(w.deletions); ctx.fillRect(x(i), mid, bw, hh); }
    });
    ctx.fillStyle = c.muted;
    ctx.textAlign = 'right';
    ctx.fillText('+' + compact.format(Math.max(tl.maxAdditions, tl.maxDeletions)), L - 6, yCh + 6);
    ctx.fillText('−' + compact.format(Math.max(tl.maxAdditions, tl.maxDeletions)), L - 6, yCh + H_CH - 6);
    ctx.fillText('lines √', L - 6, mid);
  }

  // contributor lanes: one row per top author, each week shaded by their commits that week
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
    for (let i = 0; i < W0; i++) {
      const v = packed.data[base + i * 3];
      if (!v) continue;
      ctx.fillStyle = withAlpha(c.accent, 0.2 + 0.8 * Math.sqrt(v / maxC));
      ctx.fillRect(x(i), y + 2, bw, LANE - 4);
    }
  });

  // time axis: years, or months for spans under two years
  ctx.fillStyle = c.muted;
  ctx.strokeStyle = c.line;
  ctx.textAlign = 'center';
  ctx.beginPath(); ctx.moveTo(L, yAx + 0.5); ctx.lineTo(cssW - R, yAx + 0.5); ctx.stroke();
  if (weeksTs.length) {
    const t0s = weeksTs[0], t1s = weeksTs[weeksTs.length - 1] + WEEK_S;
    const xt = (ts) => L + ((ts - t0s) / WEEK_S) * step;
    const d0 = new Date(t0s * 1000), years = (t1s - t0s) / (365.25 * 86400);
    const monthly = years < 2;
    const every = monthly ? (years < 1 ? 1 : 3) : Math.max(1, Math.ceil(years / (plotW / 60)));
    let d = monthly ? new Date(d0.getFullYear(), d0.getMonth() + 1, 1) : new Date(d0.getFullYear() + 1, 0, 1);
    let lastX = -1e9;
    while (d.getTime() / 1000 < t1s) {
      const px = xt(d.getTime() / 1000);
      const show = monthly ? d.getMonth() % every === 0 : d.getFullYear() % every === 0;
      if (show && px - lastX > 34 && px < cssW - R - 8) {
        ctx.beginPath(); ctx.moveTo(Math.round(px) + 0.5, yAx); ctx.lineTo(Math.round(px) + 0.5, yAx + 4); ctx.stroke();
        const label = monthly
          ? (d.getMonth() === 0 ? String(d.getFullYear()) : d.toLocaleDateString(undefined, { month: 'short' }))
          : String(d.getFullYear());
        ctx.fillText(label, px, yAx + 14);
        lastX = px;
      }
      d = monthly ? new Date(d.getFullYear(), d.getMonth() + 1, 1) : new Date(d.getFullYear() + 1, 0, 1);
    }
  }

  layout = { L, R, step, W: tl.weeks.length, yCom, yLanes, lanes, LANE, cssW, cssH, yAx };
  $('#cursor').style.height = yAx + 'px';
  model.timing.render = performance.now() - t0;
  showTiming();
}

function showTiming() {
  const t = model.timing;
  const f = (ms) => (ms < 10 ? ms.toFixed(2) : ms.toFixed(0)) + ' ms';
  const fetchPart = t.cached ? 'from this tab’s cache' : `${t.requests} request${t.requests === 1 ? '' : 's'}`;
  const parts = [
    `Fetch <b>${f(t.fetch)}</b> (${fetchPart})`,
    `pack <b>${f(t.pack)}</b>`,
    `wasm <b>${f(t.wasm)}</b> (${fmt.format(t.cells)} contributor-weeks)`,
    `draw <b>${f(t.render)}</b>`,
  ];
  if (rate) parts.push(`API ${rate.rem}/${rate.limit} left this hour`);
  let note = '';
  if (!model.hasChurn && model.tl.total > 0) note = '<br>No line counts: GitHub omits them for repositories with 10,000 or more commits.';
  $('#timing').innerHTML = parts.join(' · ') + note;
}

// ------------------------------------------------------------ hover

function hover(e) {
  if (!model || !layout) return;
  const rect = $('#canvas').getBoundingClientRect();
  const mx = e.clientX - rect.left, my = e.clientY - rect.top;
  const { L, step, W, yLanes, lanes, LANE, cssW, yAx } = layout;
  const i = Math.floor((mx - L) / step);
  if (mx < L || i < 0 || i >= W || my > yAx) return leave();
  const w = model.tl.weeks[i];
  const cur = $('#cursor');
  cur.style.display = 'block';
  cur.style.left = Math.round(L + (i + 0.5) * step) + 'px';
  const rows = [
    ['Commits', fmt.format(w.commits)],
    ['4-week average', w.smooth.toFixed(1)],
    ['Active authors', fmt.format(w.active)],
  ];
  if (model.hasChurn) rows.push(['Lines', `+${fmt.format(w.additions)} / −${fmt.format(w.deletions)}`]);
  rows.push(['Total so far', fmt.format(w.cumulative)]);
  const li = Math.floor((my - yLanes) / LANE);
  let who = '';
  if (my >= yLanes && li >= 0 && li < lanes.length) {
    const ct = lanes[li];
    const v = model.packed.data[(ct.index * model.packed.W + i) * 3];
    who = `${model.contribs[ct.index].author?.login ?? 'unknown'}: ${fmt.format(v)} commit${v === 1 ? '' : 's'} this week, ${fmt.format(ct.commits)} in all`;
  }
  const rel = model.releases.filter((r) => r.week === i);
  const tip = $('#tip');
  tip.innerHTML = '';
  const b = document.createElement('b');
  b.textContent = `Week of ${dateStr(model.weeksTs[i])}`;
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

function leave() {
  $('#cursor').style.display = 'none';
  $('#tip').style.display = 'none';
}

// ------------------------------------------------------------ wiring

$('#form').addEventListener('submit', (e) => { e.preventDefault(); track($('#repo').value); });
$('#repo').addEventListener('input', () => { $('#go').disabled = loading || !wasm || !$('#repo').value.trim(); });
for (const b of document.querySelectorAll('.examples button')) b.addEventListener('click', () => track(b.dataset.repo));
$('#canvas').addEventListener('mousemove', hover);
$('#canvas').addEventListener('mouseleave', leave);
// a click on the timeline picks that week (or its month) for the leaderboard
$('#canvas').addEventListener('click', (e) => {
  if (!model || !layout) return;
  const rect = $('#canvas').getBoundingClientRect();
  const i = Math.floor((e.clientX - rect.left - layout.L) / layout.step);
  if (i < 0 || i >= layout.W) return;
  const month = Math.max(0, model.months.findIndex((m) => i >= m.from && i < m.to));
  setBoard({ mode: board.mode === 'all' ? 'week' : board.mode, week: i, month, showAll: false });
});
for (const b of document.querySelectorAll('.seg button')) {
  b.addEventListener('click', () => setBoard({ mode: b.dataset.mode, showAll: false }));
}
const stepPeriod = (d) => {
  if (!model) return;
  if (board.mode === 'week') setBoard({ week: Math.max(0, Math.min(model.weeksTs.length - 1, board.week + d)), showAll: false });
  else if (board.mode === 'month') setBoard({ month: Math.max(0, Math.min(model.months.length - 1, board.month + d)), showAll: false });
};
$('#prev').addEventListener('click', () => stepPeriod(-1));
$('#next').addEventListener('click', () => stepPeriod(1));
$('#board-more').addEventListener('click', () => { board.showAll = !board.showAll; renderBoard(); });
let resizeFrame = 0;
new ResizeObserver(() => { cancelAnimationFrame(resizeFrame); resizeFrame = requestAnimationFrame(draw); }).observe($('#chart'));
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', draw);

try {
  const { instance } = await WebAssembly.instantiateStreaming(fetch('webapp_web.wasm'), {});
  wasm = instance.exports;
  setStatus('');
  $('#go').disabled = !$('#repo').value.trim();
  const q = new URLSearchParams(location.search).get('repo');
  if (q) track(q);
} catch (e) {
  setStatus(`Could not load the wasm (run ./build.sh, then ./serve.sh): ${e.message}`, true);
}
