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

async function savePng(canvas, name) {
  const blob = await new Promise((r) => canvas.toBlob(r, 'image/png'));
  if (blob) save(blob, name);
}

// ------------------------------------------------------------ the clean image

export async function exportImage(data, top = 10) {
  const rows = data.rows.slice(0, top);
  const S = 2; // drawn at 2x for sharpness
  const W = 900, rowH = 64, headH = 120, footH = 50;
  const H = headH + rows.length * rowH + footH;
  const c = canvasOf(W * S, H * S);
  const g = c.getContext('2d');
  g.scale(S, S);
  const font = (w, px) => `${w} ${px}px system-ui, -apple-system, "Segoe UI", sans-serif`;
  g.fillStyle = '#0e1016';
  g.fillRect(0, 0, W, H);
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
  g.fillStyle = '#5d6272';
  g.font = font(500, 13);
  g.fillText('gitJourney', 40, H - 22);
  g.textAlign = 'right';
  g.fillText(new Date().toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' }), W - 40, H - 22);
  await savePng(c, `${fileBase(data)}.png`);
}

// ------------------------------------------------------------ the arcade card

// Pixel text for any script: drawn small, its edges hardened (alpha 0 or 1), then scaled up with
// no smoothing, so every letter is made of square pixels.
function pixelText(g, text, x, y, { px = 8, scale = 4, color = '#fff', shadow = null, align = 'left', weight = 700, maxW = Infinity }) {
  const probe = canvasOf(1, 1).getContext('2d');
  const f = `${weight} ${px}px ui-monospace, Menlo, Consolas, monospace`;
  probe.font = f;
  let t = String(text);
  while (t.length > 1 && probe.measureText(t).width * scale > maxW) t = t.slice(0, -1);
  if (t !== String(text)) t = t.slice(0, -1) + '…';
  const w = Math.ceil(probe.measureText(t).width) + 2, h = Math.ceil(px * 1.4) + 2;
  const small = canvasOf(w, h);
  const s = small.getContext('2d');
  s.font = f;
  s.textBaseline = 'top';
  s.fillStyle = '#fff';
  s.fillText(t, 1, 1);
  const img = s.getImageData(0, 0, w, h);
  for (let i = 3; i < img.data.length; i += 4) img.data[i] = img.data[i] > 110 ? 255 : 0;
  s.putImageData(img, 0, 0);
  // (coloured copies: the hardened shape filled with a colour)
  const tint = (col) => {
    const k = canvasOf(w, h), kc = k.getContext('2d');
    kc.drawImage(small, 0, 0);
    kc.globalCompositeOperation = 'source-in';
    kc.fillStyle = col;
    kc.fillRect(0, 0, w, h);
    return k;
  };
  const left = align === 'center' ? x - (w * scale) / 2 : align === 'right' ? x - w * scale : x;
  g.imageSmoothingEnabled = false;
  if (shadow) g.drawImage(tint(shadow), left + scale, y + scale, w * scale, h * scale);
  g.drawImage(tint(color), left, y, w * scale, h * scale);
  return w * scale;
}

const ordinal = (n) => {
  const s = ['TH', 'ST', 'ND', 'RD'], v = n % 100;
  return n + (s[(v - 20) % 10] || s[v] || s[0]);
};

export async function exportArcade(data, top = 8) {
  const rows = data.rows.slice(0, top);
  const W = 960, headH = 210, rowH = 92, footH = 120;
  const H = headH + rows.length * rowH + footH;
  const c = canvasOf(W, H);
  const g = c.getContext('2d');
  g.imageSmoothingEnabled = false;

  // night sky, stars, and a grid floor running to the horizon
  const sky = g.createLinearGradient(0, 0, 0, H);
  sky.addColorStop(0, '#120a2e');
  sky.addColorStop(0.65, '#2a0f4a');
  sky.addColorStop(1, '#4a1240');
  g.fillStyle = sky;
  g.fillRect(0, 0, W, H);
  let seed = 7;
  const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  for (let i = 0; i < 140; i++) {
    g.fillStyle = rnd() > 0.85 ? '#ffe9a8' : 'rgba(255,255,255,0.7)';
    const s = rnd() > 0.9 ? 4 : 2;
    g.fillRect(Math.floor(rnd() * W / 2) * 2, Math.floor(rnd() * (H - 140) / 2) * 2, s, s);
  }
  const horizon = H - 110;
  g.strokeStyle = 'rgba(255, 70, 190, 0.55)';
  g.lineWidth = 2;
  for (let i = 0; i <= 8; i++) {
    const yy = horizon + Math.pow(i / 8, 2) * (H - horizon);
    g.beginPath(); g.moveTo(0, yy); g.lineTo(W, yy); g.stroke();
  }
  for (let i = -12; i <= 12; i++) {
    g.beginPath(); g.moveTo(W / 2 + i * 14, horizon); g.lineTo(W / 2 + i * 130, H); g.stroke();
  }

  // title
  pixelText(g, 'TOP CONTRIBUTORS', W / 2, 34, { px: 10, scale: 6, color: '#ffd23f', shadow: '#d7263d', align: 'center' });
  pixelText(g, data.repo.toUpperCase(), W / 2, 122, { px: 8, scale: 3, color: '#5ef2ff', align: 'center', maxW: W - 80 });
  pixelText(g, data.period.toUpperCase(), W / 2, 160, { px: 8, scale: 2, color: '#c9b8ff', align: 'center', maxW: W - 80 });

  const avatars = await Promise.all(rows.map((r) => loadAvatar(r.avatar, 64)));
  const topCommits = rows[0]?.commits || 1;
  const frame = ['#ffd23f', '#d9e2ef', '#ff9b54'];
  rows.forEach((r, i) => {
    const y = headH + i * rowH;
    const col = r.rank <= 3 ? frame[r.rank - 1] : '#7cf29c';
    pixelText(g, ordinal(r.rank), 46, y + 20, { px: 8, scale: 4, color: col, shadow: '#000' });
    // portrait: the avatar at 16 px, scaled up square by square, in a thick frame
    const px = 150, py = y + 6, ps = 72;
    g.fillStyle = '#000';
    g.fillRect(px - 6, py - 6, ps + 12, ps + 12);
    g.fillStyle = col;
    g.fillRect(px - 4, py - 4, ps + 8, ps + 8);
    if (avatars[i]) {
      const tiny = canvasOf(16, 16);
      tiny.getContext('2d').drawImage(avatars[i], 0, 0, 16, 16);
      g.drawImage(tiny, px, py, ps, ps);
    } else {
      g.fillStyle = '#1b1035';
      g.fillRect(px, py, ps, ps);
      pixelText(g, initials(r.login), px + ps / 2, py + 22, { px: 8, scale: 3, color: col, align: 'center' });
    }
    // name, and a segmented power bar
    pixelText(g, r.login.toUpperCase(), 250, y + 6, { px: 8, scale: 3, color: '#ffffff', shadow: '#000', maxW: 420 });
    const segs = 20, segW = 18, gap = 4, bx = 250, by = y + 50;
    const lit = Math.max(1, Math.round((r.commits / topCommits) * segs));
    for (let s = 0; s < segs; s++) {
      const t = s / (segs - 1);
      g.fillStyle = s < lit ? (t < 0.5 ? '#3ddc84' : t < 0.8 ? '#ffd23f' : '#ff4f5e') : 'rgba(255,255,255,0.12)';
      g.fillRect(bx + s * (segW + gap), by, segW, 16);
    }
    pixelText(g, `${whole.format(r.commits)}`, W - 46, y + 6, { px: 8, scale: 4, color: '#ffd23f', shadow: '#000', align: 'right' });
    pixelText(g, data.churn ? `+${compact.format(r.additions)} -${compact.format(r.deletions)}` : 'COMMITS', W - 46, y + 52, { px: 8, scale: 2, color: '#c9b8ff', align: 'right' });
  });

  // footer
  pixelText(g, 'PRESS START', W / 2, H - 92, { px: 8, scale: 3, color: '#ffffff', shadow: '#d7263d', align: 'center' });
  pixelText(g, 'GITJOURNEY', W / 2, H - 46, { px: 8, scale: 2, color: '#5ef2ff', align: 'center' });

  // scanlines over everything
  g.fillStyle = 'rgba(0,0,0,0.18)';
  for (let yy = 0; yy < H; yy += 3) g.fillRect(0, yy, W, 1);
  await savePng(c, `${fileBase(data)}-arcade.png`);
}
