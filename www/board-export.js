// Exports the leaderboard: plain text (copied and saved), CSV, a clean image, and an arcade-style
// high-score card. Everything is made in the tab; images are drawn on a canvas (avatars come from
// GitHub, which serves them for drawing; one that won't load becomes the author's initials).
//
// data: { repo, period, rows: [{ rank, login, avatar, commits, share, additions, deletions, weeks }],
//         churn (lines known per author), periodWeeks }

const compact = new Intl.NumberFormat(undefined, { notation: 'compact', maximumFractionDigits: 1 });
const whole = new Intl.NumberFormat();

function fileBase(data) {
  const slug = (s) => String(s).toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
  return `${slug(data.repo)}-leaderboard-${slug(data.period)}`;
}

function save(blob, name) {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(a.href), 2000);
}

const pct = (s) => (s < 0.1 ? '<0.1%' : `${s.toFixed(s < 10 ? 1 : 0)}%`);

// ------------------------------------------------------------ text and CSV

export function boardText(data) {
  const head = ['#', 'Author', 'Commits', 'Share', ...(data.churn ? ['Lines +/-'] : []), 'Active weeks'];
  const body = data.rows.map((r) => [
    String(r.rank), r.login, whole.format(r.commits), pct(r.share),
    ...(data.churn ? [`+${compact.format(r.additions)} / -${compact.format(r.deletions)}`] : []),
    data.periodWeeks > 1 ? `${r.weeks} / ${data.periodWeeks}` : r.weeks ? 'yes' : '',
  ]);
  const widths = head.map((h, i) => Math.max(h.length, ...body.map((row) => [...row[i]].length)));
  const right = new Set([0, 2, 3]);
  const line = (row) => row.map((c, i) => (right.has(i) ? c.padStart(widths[i]) : c.padEnd(widths[i]))).join('  ').trimEnd();
  const total = data.rows.reduce((s, r) => s + r.commits, 0);
  return [
    `${data.repo} — leaderboard, ${data.period}`,
    `${whole.format(data.rows.length)} authors, ${whole.format(total)} commits`,
    '',
    line(head),
    line(widths.map((w) => '-'.repeat(w))),
    ...body.map(line),
    '',
    'Made with gitJourney',
  ].join('\n');
}

export function boardCsv(data) {
  const q = (v) => (/[",\n]/.test(String(v)) ? `"${String(v).replace(/"/g, '""')}"` : String(v));
  const head = ['rank', 'author', 'commits', 'share_percent', 'lines_added', 'lines_removed', 'active_weeks', 'period_weeks'];
  const rows = data.rows.map((r) => [r.rank, r.login, r.commits, r.share.toFixed(2),
    data.churn ? r.additions : '', data.churn ? r.deletions : '', r.weeks, data.periodWeeks]);
  return [head, ...rows].map((r) => r.map(q).join(',')).join('\n') + '\n';
}

// ------------------------------------------------------------ the report (plain text)

// The period's activity, as a post: totals (issues reported and closed, PRs merged, commits,
// triage comments, open bugs with no reply), then the top 10 for commits written, issues triaged
// (comments on issues) and PRs merged. Commits come from the leaderboard; the rest from GitHub's
// API, which needs a token for a busy period (search answers 1,000 results at most per question,
// so a period with more is asked about in smaller date ranges).
const DAY = 86400;
const isoDay = (ts) => new Date(ts * 1000).toISOString().slice(0, 10);
const shortDay = (ts) => new Date(ts * 1000).toLocaleDateString('en-US', { weekday: 'short', month: 'short', day: 'numeric', timeZone: 'UTC' }).replace(',', '');

async function searchTotal(gh, q) {
  const r = await gh(`/search/issues?q=${encodeURIComponent(q)}&per_page=1`, { cache: false });
  return r.data.total_count ?? 0;
}

/** Who authored the items a search finds over [from, to) (days, UTC), with `field` the date
 * qualifier: { counts, total, partial }. */
async function searchAuthors(gh, base, field, from, to, budget) {
  const counts = new Map();
  let total = 0, partial = false;
  const run = async (a, b) => {
    const q = `${base} ${field}:${isoDay(a)}..${isoDay(b - DAY)}`;
    if (budget.left <= 0) { partial = true; return; }
    budget.left--;
    const first = await gh(`/search/issues?q=${encodeURIComponent(q)}&per_page=100&page=1`, { cache: false });
    const n = first.data.total_count ?? 0;
    if (n > 1000 && b - a > DAY) {
      const mid = a + Math.floor((b - a) / DAY / 2) * DAY;
      await run(a, mid);
      await run(mid, b);
      return;
    }
    const take = (items) => { for (const it of items) { const who = it.user?.login ?? 'unknown'; counts.set(who, (counts.get(who) ?? 0) + 1); total++; } };
    take(first.data.items ?? []);
    for (let page = 2; page <= Math.min(10, Math.ceil(n / 100)); page++) {
      if (budget.left <= 0) { partial = true; return; }
      budget.left--;
      take((await gh(`/search/issues?q=${encodeURIComponent(q)}&per_page=100&page=${page}`, { cache: false })).data.items ?? []);
    }
    if (n > 1000) partial = true;
  };
  await run(from, to);
  return { counts, total, partial };
}

/** Comments on issues (not pull requests) made over [from, to): { counts, total, partial }. */
async function issueComments(gh, repo, from, to, budget) {
  const counts = new Map();
  let total = 0, partial = false;
  for (let page = 1; ; page++) {
    if (budget.left <= 0) { partial = true; break; }
    budget.left--;
    const since = new Date(from * 1000).toISOString();
    const items = (await gh(`/repos/${repo}/issues/comments?since=${since}&sort=created&direction=asc&per_page=100&page=${page}`, { cache: false })).data ?? [];
    let past = false;
    for (const c of items) {
      const t = Date.parse(c.created_at) / 1000;
      if (t >= to) { past = true; continue; }
      if (t < from || /\/pull\//.test(c.html_url ?? '')) continue;
      const who = c.user?.login ?? 'unknown';
      counts.set(who, (counts.get(who) ?? 0) + 1);
      total++;
    }
    if (past || items.length < 100) break;
  }
  return { counts, total, partial };
}

const top10 = (pairs) => pairs.slice(0, 10).map(([who, n], i) => `${i + 1}. ${who} — ${n}`).join('\n');
const ranked = (counts) => [...counts.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));

/**
 * data: the leaderboard (with fromTs, toTs, mode, name); api: { gh, hasToken, getRate };
 * skip: labels to leave out of the open-bug count; status(text): progress.
 */
export async function boardReport(data, api, skip = [], status = () => {}) {
  const { repo, fromTs: from, toTs: to } = data;
  const when = { week: 'week', month: 'month', all: 'time' }[data.mode] ?? 'period';
  const title = { week: 'Weekly', month: 'Monthly', all: 'All-time' }[data.mode] ?? '';
  const range = data.mode === 'all' ? data.period.replace(/^All time · /, '') : `${shortDay(from)} - ${shortDay(to - DAY)}`;
  const commits = data.rows.reduce((s, r) => s + r.commits, 0);
  const lines = [`🏆 ${data.name} ${title} Leaderboard — ${range}`, ''];
  const commitsBlock = [
    `✍️ Commits written (new work that ${when}) — ${commits} total from ${data.rows.length} ${data.rows.length === 1 ? 'person' : 'people'}`,
    '',
    top10(data.rows.map((r) => [r.login, r.commits])),
  ];
  // (a local repository: its commits; issues, triage and merges are GitHub's)
  if (data.local) { lines.push(`🛠️ ${commits} new commits written`, '', ...commitsBlock); return lines.join('\n'); }
  const rate = api.getRate();
  if (!api.hasToken() || (rate && rate.rem < 40)) {
    lines.push(`🛠️ ${commits} new commits written`, '', ...commitsBlock, '',
      '(Issues, triage and merges need more GitHub requests than are left: add a token above for the full report.)');
    return lines.join('\n');
  }
  const budget = { left: Math.min(200, (rate?.rem ?? 200) - 10) };
  const d = `${isoDay(from)}..${isoDay(to - DAY)}`;
  status('Counting issues…');
  const [reported, closed, merged] = [
    await searchTotal(api.gh, `repo:${repo} is:issue created:${d}`),
    await searchTotal(api.gh, `repo:${repo} is:issue closed:${d}`),
    await searchTotal(api.gh, `repo:${repo} is:pr is:merged merged:${d}`),
  ];
  budget.left -= 3;
  status('Counting open bugs with no reply…');
  let bugLabel = true;
  try { await api.gh(`/repos/${repo}/labels/bug`, { cache: false }); } catch { bugLabel = false; }
  const leaveOut = skip.map((l) => ` -label:"${l}"`).join('');
  const quiet = await searchTotal(api.gh, `repo:${repo} is:issue is:open comments:0${bugLabel ? ' label:bug' : ''}${leaveOut}`);
  budget.left -= 2;
  status('Reading issue comments…');
  const triage = await issueComments(api.gh, repo, from, to, budget);
  status('Reading merged pull requests…');
  const mergers = await searchAuthors(api.gh, `repo:${repo} is:pr is:merged`, 'merged', from, to, budget);
  status('');
  const people = (n) => `${n} ${n === 1 ? 'person' : 'people'}`;
  const part = (x) => (x.partial ? ' (partial: GitHub’s limits)' : '');
  lines.push(
    `📈 This ${when}: ${reported} issues reported · ${closed} closed · ${merged} PRs merged`,
    `🛠️ ${commits} new commits written · ${triage.total} triage comments posted`,
    `🧹 Open ${bugLabel ? 'bugs' : 'issues'} with no reply${skip.length ? ` (excl. ${skip.join(', ')})` : ''}: ${quiet}`,
    '',
    ...commitsBlock,
    '',
    ` 🔍 Issues triaged (comments on issues that ${when}) — ${triage.total} total from ${people(triage.counts.size)}${part(triage)}`,
    '',
    top10(ranked(triage.counts)) || '(none)',
    '',
    ` ✅ Merged to main — ${mergers.total} total from ${people(mergers.counts.size)}${part(mergers)}`,
    '',
    top10(ranked(mergers.counts)) || '(none)',
  );
  return lines.join('\n');
}

export async function exportReport(data, api, skip, status) {
  const text = await boardReport(data, api, skip, status);
  try { await navigator.clipboard.writeText(text); } catch {}
  save(new Blob([text], { type: 'text/plain;charset=utf-8' }), `${fileBase(data)}.txt`);
  return text;
}

export async function exportText(data) {
  const text = boardText(data);
  try { await navigator.clipboard.writeText(text); } catch {}
  save(new Blob([text], { type: 'text/plain;charset=utf-8' }), `${fileBase(data)}.txt`);
}

export function exportCsv(data) {
  save(new Blob([boardCsv(data)], { type: 'text/csv;charset=utf-8' }), `${fileBase(data)}.csv`);
}

// ------------------------------------------------------------ images: shared

function loadAvatar(url, size) {
  if (!url) return Promise.resolve(null);
  return new Promise((resolve) => {
    const img = new Image();
    img.crossOrigin = 'anonymous';
    const done = (v) => { clearTimeout(t); resolve(v); };
    const t = setTimeout(() => done(null), 4000);
    img.onload = () => done(img);
    img.onerror = () => done(null);
    img.src = url + (url.includes('?') ? '&' : '?') + `s=${size}`;
  });
}

const initials = (login) => (login.match(/[A-Za-z0-9]/g) ?? ['?']).slice(0, 2).join('').toUpperCase();

function canvasOf(w, h) {
  const c = document.createElement('canvas');
  c.width = w;
  c.height = h;
  return c;
}

/** The image's frame. `shape` null: the content's own size (drawn at 2x). Else { w, h } pixels:
 * the background fills it all and the content is scaled to fit, centred. Returns the canvas, its
 * context set up for the background (`bg`: its width and height in content units), and `content()`
 * to call before drawing the content in its own units (0..W, 0..H). */
function frame(W, H, shape) {
  const cw = shape ? shape.w : W * 2, ch = shape ? shape.h : H * 2;
  const c = canvasOf(cw, ch);
  const g = c.getContext('2d');
  const s = Math.min(cw / W, ch / H);
  g.scale(s, s);
  const bg = { w: cw / s, h: ch / s };
  // (content(): into the content's units; toFrame(): back to the whole frame's, for what sits at
  // its edges, like the wordmark along the bottom)
  return { c, g, bg, content: () => g.translate((bg.w - W) / 2, (bg.h - H) / 2), toFrame: () => g.setTransform(s, 0, 0, s, 0, 0) };
}

/** An image size from the menu: 'auto' (null: the content's size), a ratio 'w:h' (the longer
 * side 2,000 px), or custom pixels. */
export function shapeOf(choice, customW, customH) {
  if (!choice || choice === 'auto') return null;
  if (choice === 'custom') {
    const w = Math.round(+customW), h = Math.round(+customH);
    return w >= 64 && h >= 64 && w <= 8192 && h <= 8192 ? { w, h } : null;
  }
  const [a, b] = choice.split(':').map(Number);
  if (!(a > 0 && b > 0)) return null;
  const long = 2000;
  return a >= b ? { w: long, h: Math.round((long * b) / a) } : { w: Math.round((long * a) / b), h: long };
}

/** The gitJourney wordmark (light git, for dark backgrounds), for the images' footers. */
let wordmarkImg = null;
function wordmark() {
  wordmarkImg ??= new Promise((resolve) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => resolve(null);
    img.src = 'brand/gitjourney-dark.svg';
  });
  return wordmarkImg;
}
/** The wordmark `w` wide, centred on x, its top at y (nothing if it didn't load). */
function drawWordmark(g, img, cx, y, w) {
  if (img) g.drawImage(img, cx - w / 2, y, w, w * (619 / 2012));
}

async function savePng(canvas, name) {
  const blob = await new Promise((r) => canvas.toBlob(r, 'image/png'));
  if (blob) save(blob, name);
}

// ------------------------------------------------------------ the clean image

export async function exportImage(data, { top = 10, shape = null } = {}) {
  const rows = data.rows.slice(0, top);
  const W = 900, rowH = 64, headH = 120, footH = 96;
  const H = headH + rows.length * rowH + footH;
  const { c, g, bg, content, toFrame } = frame(W, H, shape);
  const font = (w, px) => `${w} ${px}px system-ui, -apple-system, "Segoe UI", sans-serif`;
  g.fillStyle = '#0e1016';
  g.fillRect(0, 0, bg.w, bg.h);
  content();
  g.fillStyle = '#e8eaf0';
  g.font = font(700, 28);
  g.fillText(data.repo, 40, 58);
  g.fillStyle = '#8b90a0';
  g.font = font(500, 16);
  const total = data.rows.reduce((s, r) => s + r.commits, 0);
  g.fillText(`Leaderboard · ${data.period} · ${whole.format(data.rows.length)} authors, ${whole.format(total)} commits`, 40, 88);
  const avatars = await Promise.all(rows.map((r) => loadAvatar(r.avatar, 96)));
  const topCommits = rows[0]?.commits || 1;
  const medal = ['#f2c14e', '#c8ccd6', '#d08a52'];
  rows.forEach((r, i) => {
    const y = headH + i * rowH;
    if (i % 2 === 0) { g.fillStyle = 'rgba(255,255,255,0.03)'; g.fillRect(24, y, W - 48, rowH); }
    g.fillStyle = r.rank <= 3 ? medal[r.rank - 1] : '#8b90a0';
    g.font = font(700, 20);
    g.textAlign = 'right';
    g.fillText(String(r.rank), 70, y + 39);
    g.textAlign = 'left';
    // avatar, round
    const ax = 86, ay = y + 12, as = 40;
    g.save();
    g.beginPath();
    g.arc(ax + as / 2, ay + as / 2, as / 2, 0, Math.PI * 2);
    g.clip();
    if (avatars[i]) g.drawImage(avatars[i], ax, ay, as, as);
    else { g.fillStyle = '#2a2f3d'; g.fillRect(ax, ay, as, as); g.fillStyle = '#e8eaf0'; g.font = font(700, 15); g.textAlign = 'center'; g.fillText(initials(r.login), ax + as / 2, ay + 26); g.textAlign = 'left'; }
    g.restore();
    g.fillStyle = '#e8eaf0';
    g.font = font(600, 18);
    g.fillText(r.login, 142, y + 30, 260);
    g.fillStyle = '#8b90a0';
    g.font = font(500, 13);
    const sub = [`${pct(r.share)} of commits`, data.churn ? `+${compact.format(r.additions)} / −${compact.format(r.deletions)} lines` : null].filter(Boolean).join(' · ');
    g.fillText(sub, 142, y + 50, 260);
    // bar
    const bx = 420, bw = 330, bh = 12, by = y + 26;
    g.fillStyle = 'rgba(255,255,255,0.07)';
    g.fillRect(bx, by, bw, bh);
    g.fillStyle = '#7c9cf0';
    g.fillRect(bx, by, Math.max(3, (r.commits / topCommits) * bw), bh);
    g.fillStyle = '#e8eaf0';
    g.font = font(700, 18);
    g.textAlign = 'right';
    g.fillText(whole.format(r.commits), W - 40, y + 38);
    g.textAlign = 'left';
  });
  // the gitJourney wordmark, centred along the bottom of the whole image; the date small on the right
  toFrame();
  drawWordmark(g, await wordmark(), bg.w / 2, bg.h - 70, 170);
  g.fillStyle = '#5d6272';
  g.font = font(500, 13);
  g.textAlign = 'right';
  g.fillText(new Date().toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' }), bg.w - 40, bg.h - 22);
  await savePng(c, `${fileBase(data)}.png`);
}

// ------------------------------------------------------------ the arcade card

// Clean 3D lettering: the text drawn again and again a pixel further down-right in a dark side
// colour (the extrusion), then an outline, the face in a vertical gradient, and a thin highlight
// along the top. Vector all the way, at whatever size; any script the system font has.
const DISPLAY = '"Arial Black", "Helvetica Neue", system-ui, -apple-system, "Segoe UI", sans-serif';

function text3D(g, text, x, y, o) {
  const { size = 40, depth = 6, face = ['#fff3b0', '#ffb400'], side = '#7a1f2b', outline = '#14081f',
    align = 'left', italic = true, weight = 900, maxW = Infinity, glow = null } = o;
  let px = size;
  const fontOf = (p) => `${italic ? 'italic ' : ''}${weight} ${p}px ${DISPLAY}`;
  g.font = fontOf(px);
  while (px > 10 && g.measureText(text).width > maxW) g.font = fontOf(--px);
  g.textAlign = align;
  g.textBaseline = 'alphabetic';
  g.lineJoin = 'round';
  const w = g.measureText(text).width;
  if (glow) { g.save(); g.shadowColor = glow; g.shadowBlur = px * 0.6; g.fillStyle = glow; g.fillText(text, x, y); g.restore(); }
  // the extrusion: dark layers stepping down-right
  for (let d = depth; d >= 1; d--) {
    g.fillStyle = side;
    g.strokeStyle = side;
    g.lineWidth = Math.max(2, px * 0.08);
    g.strokeText(text, x + d, y + d);
    g.fillText(text, x + d, y + d);
  }
  // the outline, then the face
  g.strokeStyle = outline;
  g.lineWidth = Math.max(2, px * 0.1);
  g.strokeText(text, x, y);
  const grad = g.createLinearGradient(0, y - px * 0.8, 0, y + px * 0.1);
  grad.addColorStop(0, face[0]);
  grad.addColorStop(1, face[1]);
  g.fillStyle = grad;
  g.fillText(text, x, y);
  // a thin highlight across the upper part of the letters
  g.save();
  const left = align === 'center' ? x - w / 2 : align === 'right' ? x - w : x;
  g.beginPath();
  g.rect(left - 4, y - px * 0.78, w + 8, px * 0.16);
  g.clip();
  g.fillStyle = 'rgba(255,255,255,0.45)';
  g.fillText(text, x, y);
  g.restore();
  return w;
}

function roundRect(g, x, y, w, h, r) {
  g.beginPath();
  g.moveTo(x + r, y);
  g.arcTo(x + w, y, x + w, y + h, r);
  g.arcTo(x + w, y + h, x, y + h, r);
  g.arcTo(x, y + h, x, y, r);
  g.arcTo(x, y, x + w, y, r);
  g.closePath();
}

const ordinal = (n) => {
  const s = ['TH', 'ST', 'ND', 'RD'], v = n % 100;
  return n + (s[(v - 20) % 10] || s[v] || s[0]);
};

/** The arcade card's night sky, stars, sun glow and grid floor, over the whole frame (W x H). */
function arcadeBackdrop(g, W, H) {
  const sky = g.createLinearGradient(0, 0, 0, H);
  sky.addColorStop(0, '#0f0a2a');
  sky.addColorStop(0.6, '#2a1050');
  sky.addColorStop(1, '#5a1450');
  g.fillStyle = sky;
  g.fillRect(0, 0, W, H);
  let seed = 7;
  const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  for (let i = 0; i < 160; i++) {
    g.fillStyle = rnd() > 0.85 ? 'rgba(255,233,168,0.9)' : 'rgba(255,255,255,0.65)';
    g.beginPath();
    g.arc(rnd() * W, rnd() * (H - 150), rnd() > 0.9 ? 1.6 : 0.9, 0, Math.PI * 2);
    g.fill();
  }
  const horizon = H - 115;
  const sun = g.createRadialGradient(W / 2, horizon, 10, W / 2, horizon, 260);
  sun.addColorStop(0, 'rgba(255,120,80,0.45)');
  sun.addColorStop(1, 'rgba(255,120,80,0)');
  g.fillStyle = sun;
  g.fillRect(0, horizon - 260, W, 260);
  g.strokeStyle = 'rgba(255, 80, 200, 0.55)';
  g.lineWidth = 1.5;
  for (let i = 0; i <= 9; i++) {
    const yy = horizon + Math.pow(i / 9, 2) * (H - horizon);
    g.beginPath(); g.moveTo(0, yy); g.lineTo(W, yy); g.stroke();
  }
  for (let i = -14; i <= 14; i++) {
    g.beginPath(); g.moveTo(W / 2 + i * 14, horizon); g.lineTo(W / 2 + i * 120, H); g.stroke();
  }

}

export async function exportArcade(data, { top = 8, shape = null } = {}) {
  const rows = data.rows.slice(0, top);
  const W = 960, headH = 220, rowH = 96, footH = 190;
  const H = headH + rows.length * rowH + footH;
  const { c, g, bg, content, toFrame } = frame(W, H, shape);
  arcadeBackdrop(g, bg.w, bg.h);
  content();

  // title
  text3D(g, 'TOP CONTRIBUTORS', W / 2, 100, { size: 72, depth: 8, align: 'center', maxW: W - 70, glow: 'rgba(255,90,60,0.35)' });
  text3D(g, data.repo.toUpperCase(), W / 2, 152, { size: 28, depth: 3, align: 'center', maxW: W - 100, face: ['#c8fbff', '#3ad6f0'], side: '#123a66', italic: false, weight: 800 });
  g.font = `600 16px ${DISPLAY}`;
  g.fillStyle = '#c9b8ff';
  g.textAlign = 'center';
  g.fillText(data.period.toUpperCase(), W / 2, 186);

  const avatars = await Promise.all(rows.map((r) => loadAvatar(r.avatar, 160)));
  const topCommits = rows[0]?.commits || 1;
  const medal = [['#fff3b0', '#ffb400'], ['#ffffff', '#aeb8c8'], ['#ffd7b0', '#d9772f']];
  const rim = ['#ffc53d', '#d9e2ef', '#e8894a'];
  rows.forEach((r, i) => {
    const y = headH + i * rowH;
    const col = r.rank <= 3 ? rim[r.rank - 1] : '#6fe39a';
    const rankFace = r.rank <= 3 ? medal[r.rank - 1] : ['#d9ffe6', '#3ddc84'];
    text3D(g, ordinal(r.rank), 44, y + 52, { size: 34, depth: 4, face: rankFace, side: '#1d0f3d', maxW: 90 });
    // portrait: the avatar at full resolution, in a rounded frame
    const px = 150, py = y + 8, ps = 72;
    g.save();
    g.shadowColor = 'rgba(0,0,0,0.5)';
    g.shadowBlur = 10;
    g.shadowOffsetY = 3;
    roundRect(g, px - 4, py - 4, ps + 8, ps + 8, 14);
    g.fillStyle = col;
    g.fill();
    g.restore();
    g.save();
    roundRect(g, px, py, ps, ps, 10);
    g.clip();
    if (avatars[i]) g.drawImage(avatars[i], px, py, ps, ps);
    else {
      g.fillStyle = '#1b1035';
      g.fillRect(px, py, ps, ps);
      g.fillStyle = col;
      g.font = `800 26px ${DISPLAY}`;
      g.textAlign = 'center';
      g.fillText(initials(r.login), px + ps / 2, py + ps / 2 + 9);
    }
    g.restore();
    // name, and a segmented power bar
    text3D(g, r.login, 250, y + 36, { size: 26, depth: 3, face: ['#ffffff', '#d7d0ff'], side: '#1d0f3d', italic: false, weight: 800, maxW: 400 });
    const segs = 20, segW = 17, gap = 4, bx = 250, by = y + 54;
    const lit = Math.max(1, Math.round((r.commits / topCommits) * segs));
    for (let s = 0; s < segs; s++) {
      const t = s / (segs - 1);
      roundRect(g, bx + s * (segW + gap), by, segW, 16, 4);
      if (s < lit) {
        const sg = g.createLinearGradient(0, by, 0, by + 16);
        const base = t < 0.5 ? ['#8ff5b8', '#22b866'] : t < 0.8 ? ['#ffe98a', '#f0a800'] : ['#ff9aa2', '#e0283c'];
        sg.addColorStop(0, base[0]);
        sg.addColorStop(1, base[1]);
        g.fillStyle = sg;
      } else g.fillStyle = 'rgba(255,255,255,0.1)';
      g.fill();
    }
    text3D(g, whole.format(r.commits), W - 46, y + 46, { size: 34, depth: 4, align: 'right', maxW: 180 });
    g.font = `600 15px ${DISPLAY}`;
    g.fillStyle = '#c9b8ff';
    g.textAlign = 'right';
    g.fillText(data.churn ? `+${compact.format(r.additions)}  −${compact.format(r.deletions)}` : 'COMMITS', W - 46, y + 70);
  });

  // footer
  text3D(g, 'PRESS START', W / 2, H - 118, { size: 30, depth: 4, align: 'center', face: ['#ffffff', '#ffd1f0'], side: '#7a1f5b' });
  // the gitJourney wordmark along the bottom of the whole image
  toFrame();
  drawWordmark(g, await wordmark(), bg.w / 2, bg.h - 92, 220);
  await savePng(c, `${fileBase(data)}-arcade.png`);
}
