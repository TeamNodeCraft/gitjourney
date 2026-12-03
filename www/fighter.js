// gitFighter: two of a repository's authors fight through its history, early-arcade style.
//
// The rules, the playback of a fight and the arena are Rust: core/src/fighter.rs (the rules and
// the scene, tested natively) drawn by viz/src/arena.rs with wgpu (WebGPU, or WebGL2), the same
// wasm the history playback loads. This file feeds it the history the playback has downloaded,
// and draws the HUD over the picture: the bars, names, scores, announcer and captions.

import { fightHistory, ensureHistory, historyCost, loadViz, faceOf } from './history.js';
import { CALLS } from './fighter-calls.js';
import { audioStart, audioPause, audioFrame, audioReset, setRoom as audioRoom, setSound, setMusic, soundEnabled, musicEnabled, setVoice, audioPrepare, audioWarm, audioCommentary, audioReadyFor, audioSayNow, audioPrepareFirst } from './fighter-audio.js';
import { commentary } from './fighter-commentary.js';

const fmt = new Intl.NumberFormat();
const el = (id) => document.getElementById(id);
const METER_PER_COMMIT = 10;
const ROOM_NAMES = [
  'Server room · it’s always DNS',
  'Basement · where the legacy code lives',
  'Coffee shop · on café Wi-Fi',
  'Bedroom · 3 a.m. hotfix',
  'Gaming PC · RGB adds 10 fps',
  'Rooftop · San Francisco, allegedly',
];
const KIND = ['round', 'charge', 'punch', 'kick', 'sweep', 'special', 'super', 'final', 'rebase', 'forcepush', 'revert', 'undo', 'hotfix', 'fumble'];
const KO_EXTRA = 1.8;
/** When in the final scene (seconds) the end card comes up, how its rows follow, how long it's
 *  up before the instant replays and the next fight take its place. */
const CARD_AT = 3.8, ROW_EVERY = 0.16, COUNT_S = 0.7, STATS_S = 5, SWAP_AT = CARD_AT + STATS_S;

let viz = null, arena = null, creating = null, raf = 0, lastT = 0, visible = true;
let hist = { gen: -1, upTo: 0, done: false, total: 0, repo: '' };
let msgs = []; // each commit's message, by its index in the history
let shas = []; // and its hash (a link to it upstream, when the history came from GitHub)
let fighting = false, names = ['Player 1', 'Player 2'];
let resume = null; // the fight to pick up again when the history reloads (the playback started over)
let sharedTarget = null; // a shared fight URL (?fight=... or ?battle=...) waiting to auto-start
let shareTimer = 0;
let shownHud = '', shownCaption = -2;
// the fights found in the history (see core's find_fights), the one playing, when last looked for
let fights = [], current = null, fightsAt = -1, fightsTime = 0;
// the arena's battles (3+ contributors: see core's find_battles), and which list the picker shows
let battles = [], mode = 'pair';
/** The arena's room (the wrestling ring: core's RING), and its name for the caption. */
const RING = 6, RING_NAME = 'The ring · battle royal';
/** Everyone in fight `f`: a pair's two, a battle's cast. */
const castOf = (f) => f.cast ?? [f.a, f.b];

async function ensureArena() {
  if (arena) return arena;
  if (!creating) {
    creating = (async () => {
      viz = await loadViz();
      setVoice(viz);
      // (the people's bodies: MakeHuman's, fitted to each fighter; until it's here, or if it can't
      // be had, the procedural ones)
      fetch('fighter-body.bin')
        .then((r) => (r.ok ? r.arrayBuffer() : Promise.reject(new Error(`status ${r.status}`))))
        .then((b) => viz.set_human_base(new Uint8Array(b)))
        .catch((e) => console.warn('gitFighter: the MakeHuman bodies could not be loaded, so the procedural ones stay:', e));
      sizeCanvas();
      // (a phone: no multisampling, drawn lite, at the screen's own pixels, not twice them)
      viz.set_low_power?.(PHONE);
      const a = await viz.create_arena(el('gf-canvas'));
      if (PHONE) a.set_lite?.(true);
      a.set_room(scene);
      el('gf-backend').textContent = `Drawn with wgpu on ${a.backend()}`;
      el('gf-backend').hidden = false;
      audioRoom(scene);
      return a;
    })();
  }
  try {
    arena = await creating;
  } catch (e) {
    creating = null;
    throw e;
  }
  return arena;
}

/** The canvas's size in CSS pixels, kept by a ResizeObserver: read every frame, clientWidth would
 *  make the browser lay the page out again whenever anything on it had changed. */
let canvasBox = null;
/** A phone or tablet (an iPad says it's a Mac, but has a touch screen): drawn for its GPU from the
 *  start (see ensureArena), and its announcer the light Rust voice, not the Kokoro model. */
const PHONE = /iPhone|iPad|iPod|Android/i.test(navigator.userAgent) || (navigator.maxTouchPoints > 1 && /Macintosh/.test(navigator.userAgent));
/** How much of the screen's pixels the fight's drawn at (the governor's, see `govern`): a phone
 *  at one pixel a pixel, a computer up to twice; turned down while frames are slow, back up while
 *  they're quick. */
let renderScale = 1;
const baseDpr = () => (PHONE ? 1 : Math.min(window.devicePixelRatio || 1, 2));
function sizeCanvas() {
  const c = el('gf-canvas');
  if (!canvasBox) {
    canvasBox = { w: c.clientWidth, h: c.clientHeight };
    new ResizeObserver(([e]) => { canvasBox = { w: e.contentRect.width, h: e.contentRect.height }; }).observe(c);
  }
  const dpr = baseDpr() * renderScale;
  const w = Math.max(1, Math.round(canvasBox.w * dpr)), h = Math.max(1, Math.round(canvasBox.h * dpr));
  if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
  arena?.resize(w, h, dpr);
}

// ---- the scene: chosen in the fight list (or left to chance), a new one at random when a fight
// plays on by itself; the picture and the music always change together

let scene = 0; // the room showing now
/** The fight list's scene choice: a room's index, or -1 for random (remembered). */
function scenePref() {
  try {
    const v = localStorage.getItem('gitfighter-room');
    return v === null || v === 'random' ? -1 : Math.min(ROOM_NAMES.length - 1, Math.max(0, +v || 0));
  } catch { return -1; }
}
/** A room at random, not the one showing. */
const randomScene = () => (scene + 1 + Math.floor(Math.random() * (ROOM_NAMES.length - 1))) % ROOM_NAMES.length;
/** Shows room `i`: the arena's picture and the music and ambience with it. */
function applyScene(i) {
  scene = i;
  arena?.set_room(i);
  audioRoom(i);
}

/** Feeds the arena what has come in since the last look. */
function pull() {
  let h = fightHistory(hist.upTo);
  if (h.gen !== hist.gen) {
    // (another repository, or a new load: start over)
    h = fightHistory(0);
    hist = { gen: h.gen, upTo: 0, done: false, total: 0, repo: h.repo ?? '' };
    msgs = [];
    shas = [];
    arena.reset();
    if (fighting) { const again = current; backToPicker(); resume = again; }
  }
  for (const c of h.commits) {
    arena.add_commit(c.ts, c.author, c.msg ?? '', !!c.rebased, c.paths, Uint8Array.from(c.actions));
    msgs.push(c.msg);
    shas.push(c.sha ?? '');
  }
  hist.upTo = h.upTo;
  hist.total = h.total;
  hist.repo = h.repo ?? hist.repo;
  const finished = h.done && !hist.done;
  if (finished) arena.set_done(true);
  hist.done = h.done;
  showProgress();
  // (all in: the list and its note once more, though no commit came with it)
  refreshFights(finished);
  if (resume) {
    const f = fights.find((x) => x.a === resume.a && x.b === resume.b && x.start === resume.start);
    if (f && hist.done) { resume = null; startFight(f); }
  }
}

const fmtShort = (ts) => new Date(ts * 1000).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
const base = (p) => p.split('/').pop();

/** Looks for fights again when the history has grown (at most once a second while it loads). */
function refreshFights(force = false) {
  if (!arena) return;
  const now = performance.now();
  if (!force && (hist.upTo === fightsAt || (!hist.done && now - fightsTime < 1000))) return;
  fightsAt = hist.upTo;
  fightsTime = now;
  fights = arena.fights().split('\n').filter(Boolean).map((l) => {
    const [i, a, b, start, end, ex, ha, hb, commits, files] = l.split('\t');
    return { i: +i, a, b, start: +start, end: +end, ex: +ex, hits: [+ha, +hb], commits: +commits, files: files ? files.split('|') : [] };
  });
  battles = arena.battles().split('\n').filter(Boolean).map((l) => {
    const [i, cast, authors, start, end, ex, hits, commits, files] = l.split('\t');
    const c = cast.split('|');
    return { arena: true, i: +i, cast: c, a: c[0], b: c[1], authors: +authors, start: +start, end: +end, ex: +ex, hits: hits.split('|').map(Number), commits: +commits, files: files ? files.split('|') : [] };
  });
  el('gf-mode-arena').textContent = `Arena · ${fmt.format(battles.length)}`;
  el('gf-mode-pair').textContent = `Pair fights · ${fmt.format(fights.length)}`;
  // (the player filter: everyone in a fight of the list shown, most fights first)
  const count = new Map();
  for (const f of listed()) for (const n of castOf(f)) count.set(n, (count.get(n) ?? 0) + 1);
  const who = el('gf-who');
  const keep = who.value;
  const people = [...count].sort((x, y) => y[1] - x[1]);
  who.textContent = '';
  who.append(new Option(`Everyone (${fmt.format(people.length)})`, ''));
  for (const [n, c] of people) who.append(new Option(`${label(n)} · ${fmt.format(c)}`, n));
  who.value = count.has(keep) ? keep : '';
  syncVs();
  renderFights();
  // Auto-launch a shared fight URL (?fight=a|b|start or ?battle=start) as soon as it arrives
  if (sharedTarget && !fighting) {
    const t = sharedTarget;
    const match = t.arena
      ? battles.find((f) => f.start === t.start)
      : fights.find((f) => f.start === t.start && ((f.a === t.a && f.b === t.b) || (f.a === t.b && f.b === t.a)))
        ?? fights.find((f) => f.start === t.start);
    if (match) {
      const forcedRoom = t.room;
      sharedTarget = null;
      startFight(match, false, forcedRoom);
    }
  }
}

/** The opponent filter: whoever the chosen player fought (or everyone, if no one is chosen). */
function syncVs() {
  const who = el('gf-who').value, vs = el('gf-vs');
  const keep = vs.value;
  const count = new Map();
  for (const f of listed()) {
    const c = castOf(f);
    if (who && !c.includes(who)) continue;
    for (const n of c) if (n !== who) count.set(n, (count.get(n) ?? 0) + 1);
  }
  vs.textContent = '';
  vs.append(new Option('anyone', ''));
  for (const [n, c] of [...count].sort((x, y) => y[1] - x[1])) if (n !== who) vs.append(new Option(`${label(n)} · ${fmt.format(c)}`, n));
  vs.value = count.has(keep) && keep !== who ? keep : '';
}

const SORTS = {
  big: (x, y) => y.ex - x.ex,
  close: (x, y) => (Math.max(...x.hits) - Math.min(...x.hits)) / x.ex - (Math.max(...y.hits) - Math.min(...y.hits)) / y.ex || y.ex - x.ex,
  latest: (x, y) => y.end - x.end,
  earliest: (x, y) => x.start - y.start,
  long: (x, y) => (y.end - y.start) - (x.end - x.start),
};

/** The fights the picker's filters let through, in its order; and whether any filter is set. */
/** The list the picker shows: the pair fights, or the arena's battles. */
const listed = () => (mode === 'arena' ? battles : fights);

function filtered() {
  const who = el('gf-who').value, vs = el('gf-vs').value;
  const file = el('gf-file').value.trim().toLowerCase();
  const list = listed().filter((f) => (!who || castOf(f).includes(who))
    && (!vs || castOf(f).includes(vs))
    && (!file || f.files.some((p) => p.toLowerCase().includes(file))))
    .sort(SORTS[el('gf-sort').value] ?? SORTS.big);
  return { list, chosen: !!(who || vs || file) };
}

// ---- the fights watched (in this browser, per repository), and the next one to play

const fightKey = (f) => `${castOf(f).join('\u0000')}\u0000${f.start}`;
const seenKey = () => `gitfighter-seen:${hist.repo}`;
function seenSet() {
  try { return new Set(JSON.parse(localStorage.getItem(seenKey()) ?? '[]')); } catch { return new Set(); }
}
function markSeen(f) {
  const seen = seenSet();
  seen.add(fightKey(f));
  // (the most recent few thousand are plenty)
  try { localStorage.setItem(seenKey(), JSON.stringify([...seen].slice(-3000))); } catch { /* private mode: forget */ }
}

/** The next fight: the ones the user filtered for first (a player, an opponent, a file), in the
 *  picker's order; then a good one they haven't seen, at random but favouring the long, close
 *  ones; once everything's been seen, any other. */
function nextFight() {
  const seen = seenSet();
  const fresh = (f) => f !== current && !seen.has(fightKey(f)) && !(current && fightKey(f) === fightKey(current));
  const { list, chosen } = filtered();
  if (chosen && mode === (current?.arena ? 'arena' : 'pair')) {
    const mine = list.find(fresh);
    if (mine) return { f: mine, why: 'from your filter' };
  }
  // (the same kind of fight as the one just shown: a pair fight, or the arena)
  const all = current?.arena ? battles : current ? fights : listed();
  let pool = all.filter(fresh), why = 'not seen yet';
  if (!pool.length) { pool = all.filter((f) => !current || fightKey(f) !== fightKey(current)); why = 'a rematch'; }
  if (!pool.length) return null;
  // (how good a fight is: its exchanges, more so when close; a weighted draw)
  const worth = (f) => f.ex * (1.5 - (Math.max(...f.hits) - Math.min(...f.hits)) / Math.max(1, f.ex));
  const total = pool.reduce((t, f) => t + worth(f), 0);
  let r = Math.random() * total;
  for (const f of pool) { r -= worth(f); if (r <= 0) return { f, why }; }
  return { f: pool[pool.length - 1], why };
}

const NEXT_S = 10;
let next = null; // { f, why, start, tick } while the countdown shows; 'cancelled' once dismissed
function showNext(on) {
  const box = el('gf-next');
  el('gf-stage').classList.toggle('gf-next-on', on && !!next && next !== 'cancelled');
  if (!on) {
    // (scrubbed back from the end: the countdown, or its dismissal, starts over next time)
    next = null;
    if (!box.hidden) box.hidden = true;
    return;
  }
  if (next === 'cancelled') return;
  if (!next) {
    const pick = nextFight();
    if (!pick) return;
    next = { ...pick, start: performance.now(), tick: performance.now() };
    const f = pick.f;
    const days = Math.max(1, Math.round((f.end - f.start) / 86400));
    box.querySelector('.gf-next-vs .p1').textContent = f.arena ? castOf(f).map(label).join(' · ') : label(f.a);
    box.querySelector('.gf-next-vs .p2').textContent = f.arena ? '' : label(f.b);
    box.querySelector('.gf-next-vs .vs').textContent = f.arena ? '' : ' vs ';
    box.querySelector('.gf-next-meta').textContent = `${fmt.format(f.ex)} exchanges · ${f.hits[0]}–${f.hits[1]} · ${fmtShort(f.start)} (${fmt.format(days)} day${days === 1 ? '' : 's'})`;
    box.querySelector('.gf-next-why').textContent = pick.why;
    box.querySelector('.gf-next-files').textContent = f.files.slice(0, 3).map(base).join(', ');
    box.hidden = false;
    // (its two's bodies made now, a frame or two after this one, not as their fight begins)
    if (!f.arena) setTimeout(() => { if (next?.f === f) castOf(f).slice(0, 2).forEach((n, k) => arena?.prepare_body?.(n, k)); }, 50);
  }
  // (held while the pointer or the keyboard is on the boxes: choosing a best moment, say)
  const now = performance.now();
  if (el('gf-end').matches(':hover, :focus-within')) next.start += now - next.tick;
  next.tick = now;
  const left = Math.max(0, NEXT_S - (now - next.start) / 1000);
  const n = String(Math.ceil(left));
  const count = box.querySelector('.gf-next-count');
  if (count.textContent !== n) count.textContent = n;
  box.style.setProperty('--left', String(left / NEXT_S));
  if (left <= 0) playNext();
}
function playNext() {
  const f = next && next !== 'cancelled' ? next.f : null;
  next = null;
  el('gf-next').hidden = true;
  if (f) startFight(f, true);
}
/** The announcer's likely calls in this fight, asked for now (in the order they'll come) so each is
 *  ready, spoken, when the fight gets to it. */
function prepareCalls(f) {
  const cast = castOf(f);
  const say = (c) => c.say;
  const texts = [
    f.arena ? say(CALLS.royal()) : say(CALLS.round(1)),
    say(CALLS.fight()),
    ...[2, 3].map((n) => say(CALLS.round(n))),
    ...[3, 4, 5].map((n) => say(CALLS.streak(n))),
    say(CALLS.super()), say(CALLS.forcepush()), say(CALLS.rebase()), say(CALLS.revert()),
    say(CALLS.undo()), say(CALLS.hotfix()), say(CALLS.fumble()),
    say(CALLS.wipeOut(false)), say(CALLS.wipeOut(true)),
    ...(f.arena ? cast.map((n) => say(CALLS.eliminated(n))) : []),
    ...cast.map((n) => say(CALLS.winner(n))), say(CALLS.draw()),
  ];
  audioPrepare([...new Set(texts)]);
}

/** Each fighter's background as the fight began (see Arena.backgrounds), or none. */
function backgroundsNow() {
  try { return JSON.parse(arena.backgrounds?.() ?? '[]'); } catch { return []; }
}

/** The commentator's lines for this fight (www/fighter-commentary.js, rules and templates, from
 *  the arena's own numbers): given to the voice, and asked for ahead in move order, after the calls. */
function prepareCommentary() {
  try {
    const count = arena.move_hud(0)[1];
    const f = current;
    const list = commentary({
      names: names.slice(),
      count,
      move: (i) => arena.move_hud(i),
      files: (i) => arena.move_files(i).split('\n').filter(Boolean),
      msg: (i) => { const c = arena.move_hud(i)[14]; return c >= 0 ? msgs[c] ?? '' : ''; },
      about: f ? { exchanges: f.ex, files: f.files ?? [], days: Math.max(1, Math.round((f.end - f.start) / 86400)), place: scene === RING ? RING_NAME : ROOM_NAMES[scene], backgrounds: backgroundsNow() } : null,
    });
    audioCommentary(list);
    audioPrepare([...new Set(list.filter(Boolean).map((c) => c.text))]);
    return list;
  } catch (e) {
    audioCommentary(null);
    console.warn('gitFighter: no commentary for this fight:', e);
    return null;
  }
}

/** The fight's best moments (the busiest runs of moves: blows, big techniques, throws, specials,
 *  K.O.s), offered as the fight ends, each with a picture of it, to see again in slow motion. */
const SLOW = 0.45;
let best = null; // { key, json, list, thumbs: Map of each one's picture } for the fight shown
let replay = null; // the best moment playing, slowed: { from, to }
const clock = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`;
const tkey = (m) => `${m.from}-${m.to}`;
const THUMB = 160;
/** The picture as it is now: a square from its middle, small, as a JPEG. */
function snap() {
  const c = el('gf-canvas');
  const t = document.createElement('canvas');
  t.width = t.height = THUMB;
  const side = Math.min(c.width, c.height) * 0.86;
  try {
    t.getContext('2d').drawImage(c, (c.width - side) / 2, (c.height - side) / 2, side, side, 0, 0, THUMB, THUMB);
    return t.toDataURL('image/jpeg', 0.82);
  } catch { return ''; }
}
/** The best moments of the fight just started, and a picture of each: drawn now, before it plays
 *  (each at its biggest blow, the camera settled on it), then back to the start. */
function prepareBest() {
  let json = '[]';
  try { json = arena.highlights(3); } catch { /* none */ }
  let list = [];
  try { list = JSON.parse(json); } catch { list = []; }
  best = { key: current ? fightKey(current) : '', json, list, thumbs: new Map() };
  el('gf-best').querySelector('.gf-best-list').textContent = '';
  if (!list.length) return;
  sizeCanvas();
  const playing = arena.playing();
  arena.set_playing(false);
  try {
    for (const m of list) {
      arena.set_replay(m.from, m.to);
      arena.seek_at(m.peak, m.peak_s);
      for (let k = 0; k < 18; k++) arena.frame(1 / 30);
      const pic = snap();
      if (pic) best.thumbs.set(tkey(m), pic);
    }
  } finally {
    arena.set_replay(1, 0);
    arena.seek(0);
    for (let k = 0; k < 4; k++) arena.frame(1 / 30);
    arena.set_playing(playing);
  }
}
function showBest(on) {
  const box = el('gf-best');
  if (!on || !best) { if (!box.hidden) box.hidden = true; return; }
  const ol = box.querySelector('.gf-best-list');
  // (the fight grown while it played, as more history came in: its moments again; any new one
  // without a picture)
  let json = best.json;
  try { json = arena.highlights(3); } catch { /* as it was */ }
  if (json !== best.json) {
    best.json = json;
    try { best.list = JSON.parse(json); } catch { best.list = []; }
    ol.textContent = '';
  }
  if (!ol.childElementCount) {
    for (const m of best.list) {
      const li = document.createElement('li');
      const b = document.createElement('button');
      b.type = 'button';
      const shot = document.createElement('span');
      shot.className = 'shot';
      const pic = best.thumbs.get(tkey(m));
      if (pic) {
        const img = document.createElement('img');
        img.src = pic;
        img.alt = '';
        shot.append(img);
      }
      // (under it: when, the round; what's in it; how many moves)
      const when = document.createElement('span');
      when.className = 'when';
      when.append(clock(m.at));
      const i = document.createElement('i');
      i.textContent = ` · round ${m.round}`;
      when.append(i);
      const what = document.createElement('span');
      what.className = 'what';
      what.textContent = m.tags.slice(0, 2).join(' · ') || 'a busy exchange';
      const many = document.createElement('span');
      many.className = 'many';
      many.textContent = `${m.moves} moves`;
      b.append(shot, when, what, many);
      b.title = `Instant replay, in slow motion: ${m.tags.join(', ') || 'a busy exchange'} (${m.moves} moves, round ${m.round})`;
      b.addEventListener('click', () => playBest(m));
      li.append(b);
      ol.append(li);
    }
  }
  if (box.hidden === !!best.list.length) box.hidden = !best.list.length;
}
function playBest(m) {
  if (!arena) return;
  replay = { from: m.from, to: m.to };
  next = null;
  el('gf-next').hidden = true;
  el('gf-best').hidden = true;
  el('gf-slowmo').querySelector('b').textContent = m.tags[0] ?? `round ${m.round}`;
  el('gf-slowmo').hidden = false;
  el('gf-stage').classList.add('gf-slow');
  audioReset();
  arena.set_replay(m.from, m.to);
  arena.seek(m.from);
  arena.set_speed(SLOW);
  arena.set_playing(true);
  shownCaption = -2;
  syncPlay();
  el('gf-stage').focus({ preventScroll: true });
}
/** Back from a best moment: full speed, at the fight's end again (the boxes come back). */
function endBest(toEnd = true) {
  if (!replay) return;
  replay = null;
  arena?.set_speed(1);
  // (a lens cracked in it is whole again)
  arena?.set_replay(1, 0);
  el('gf-slowmo').hidden = true;
  el('gf-stage').classList.remove('gf-slow');
  if (toEnd && arena) { audioReset(); arena.seek_end(); shownCaption = -2; }
}
function cancelNext() {
  next = 'cancelled';
  el('gf-next').hidden = true;
  el('gf-stage').focus({ preventScroll: true });
}

function renderFights() {
  const { list: shown } = filtered();
  const list = el('gf-list');
  list.textContent = '';
  for (const f of shown.slice(0, 100)) {
    const li = document.createElement('li');
    const b = document.createElement('button');
    b.type = 'button';
    const days = Math.max(1, Math.round((f.end - f.start) / 86400));
    b.innerHTML = '<span class="gf-vs"></span><span class="gf-meta2"></span><span class="gf-files"></span>';
    // (a pair: who vs whom; a battle: its cast, each in their colour, and how many more took part)
    const vsLine = b.querySelector('.gf-vs');
    castOf(f).forEach((n, k) => {
      if (k) vsLine.append(f.arena ? ' · ' : ' vs ');
      const nb = document.createElement('b');
      nb.className = `p${(k % 4) + 1}`;
      nb.textContent = label(n);
      vsLine.append(nb);
    });
    if (f.arena && f.authors > f.cast.length) vsLine.append(` +${f.authors - f.cast.length}`);
    if (f.arena) b.classList.add('multi');
    b.querySelector('.gf-meta2').textContent = `${fmt.format(f.ex)} exchanges · ${f.hits.join('–')} · ${fmtShort(f.start)} – ${fmtShort(f.end)} (${fmt.format(days)} day${days === 1 ? '' : 's'})`;
    b.querySelector('.gf-files').textContent = f.files.slice(0, 3).map(base).join(', ');
    b.title = f.files.join('\n');
    b.addEventListener('click', () => startFight(f));
    // Hovering updates the HUD names without generating 3D fighter meshes until the user clicks
    const peek = () => { if (!fighting) { el('gf-name1').textContent = label(f.a); el('gf-name2').textContent = label(f.b); } };
    b.addEventListener('pointerenter', peek);
    b.addEventListener('focus', peek);
    li.append(b);
    list.append(li);
  }
  // (before a fight, the arena shows the first listed fight's fighters)
  if (!fighting && shown[0] && !shown[0].arena && el('gf-name1').textContent === 'Player 1') {
    arena.preview(shown[0].a, shown[0].b);
    el('gf-name1').textContent = label(shown[0].a);
    el('gf-name2').textContent = label(shown[0].b);
  }
  showProgress();
  // (the list only when there's something in it: no empty box over the notes)
  list.hidden = !shown.length;
  const all = listed(), what = mode === 'arena' ? 'battles' : 'fights';
  const yet = hist.done ? '' : ' yet';
  el('gf-status').textContent = !hist.upTo ? ''
    : !all.length ? (mode === 'arena'
      ? `No battles${yet}: three or more contributors overwriting each other's work, each hitting and being hit (6 exchanges, no pause over 3 weeks).`
      : `No fights${yet}: nobody has overwritten the same work back and forth (each landing 2 blows at least, no pause over 3 weeks).`)
      : `${fmt.format(shown.length)} of ${fmt.format(all.length)} ${what}${shown.length > 100 ? ' (the first 100 shown)' : ''}`;
}

/** Plays fight `f`. Chosen from the list, it's in the list's scene (or a random one); played on by
 *  itself (`auto`: the countdown, N), in a new random one. `forcedRoom` overrides for shared links. */
function startFight(f, auto = false, forcedRoom = null) {
  if (!arena || !f) return;
  // (the arena is always fought in the ring)
  const pref = scenePref();
  const room = f.arena
    ? RING
    : forcedRoom != null && forcedRoom >= 0 && forcedRoom < ROOM_NAMES.length
      ? forcedRoom
      : auto || pref < 0 || pref === RING ? randomScene() : pref;
  applyScene(room);
  audioStart();
  audioReset();
  pull();
  if (!(f.arena ? arena.start_battle(f.i) : arena.start_fight(f.i))) return;
  endBest(false);
  current = f;
  markSeen(f);
  next = null;
  el('gf-next').hidden = true;
  el('gf-best').hidden = true;
  begin(castOf(f));
  // (the commentary asked for first, in the order it's said, then the fixed calls)
  const talk = prepareCommentary();
  prepareCalls(f);
  // (and ahead of them all: the opening line, then each round's call, so no round's called after
  // it's begun)
  audioPrepareFirst([talk?.[0]?.text, f.arena ? CALLS.royal().say : CALLS.round(1).say, CALLS.fight().say,
    ...(f.arena ? [] : [2, 3, 4, 5].map((n) => CALLS.round(n).say))].filter(Boolean));
  prepareBest();
  // (before it begins, the intro: close-ups of each in the dark, their faces, their fists punched
  // together; then the tale of the tape, the camera round the two warming up; long enough for the
  // commentator's opening line, and the next few, to be made: the fight begins with it, not in silence)
  // (the opening line's said in the intro, over the tale of the tape, not at the first move: the
  // fight begins once it's said, and round one with its own call)
  const intro = talk?.[0]?.text;
  if (talk?.[0]) talk[0] = null;
  lockIntro(false);
  if (!f.arena && arena.playing()) {
    const token = ++opening;
    lockIntro(true);
    arena.set_playing(false);
    arena.set_intro(true);
    syncPlay();
    el('gf-stage').classList.add('gf-intro');
    const wide = (viz?.Arena?.intro_wide?.() ?? 6.8) * 1000;
    const live = () => token === opening && current === f && fighting;
    const voice = intro && soundEnabled() ? audioReadyFor(intro, 12000) : Promise.resolve(false);
    const atWide = new Promise((r) => setTimeout(r, wide));
    atWide.then(() => { if (live()) showTape(f); });
    // (from the wide shot: the opening line said as soon as it's made, then the bell; without it,
    // a couple of seconds of the wide shot)
    Promise.all([voice, atWide])
      .then(([ready]) => (ready && live() ? audioSayNow(intro) : new Promise((r) => setTimeout(r, 2500))))
      .then(() => {
        if (!live()) return;
        lockIntro(false);
        hideTape();
        arena.set_intro(false);
        audioReset();
        arena.seek(0);
        arena.set_playing(true);
        syncPlay();
      });
  }
}
/** The tale of the tape: each fighter's picture, name and commits, what the fight's about. */
function showTape(f) {
  const box = el('gf-tape');
  const last = arena.move_hud(Math.max(0, arena.move_hud(0)[1] - 1));
  const cast = castOf(f);
  const days = Math.max(1, Math.round((f.end - f.start) / 86400));
  [['.p1', cast[0], last[27]], ['.p2', cast[1], last[28]]].forEach(([at, name, commits]) => {
    const plate = box.querySelector(at);
    plate.querySelector('b').textContent = label(name);
    plate.querySelector('span').textContent = `${fmt.format(commits ?? 0)} commits`;
    // (their GitHub picture, if the listing gave one; a robot or agent keeps just its badge)
    const img = plate.querySelector('.gf-tape-face');
    const url = faceOf(name);
    img.hidden = true;
    img.onload = () => { img.hidden = false; };
    img.onerror = () => { img.hidden = true; };
    if (url) img.src = `${url}${url.includes('?') ? '&' : '?'}s=160`;
    else img.removeAttribute('src');
  });
  box.querySelector('.gf-tape-about').textContent = `${fmt.format(f.ex)} exchanges over ${(f.files ?? []).slice(0, 2).map(base).join(', ')} · ${days} day${days === 1 ? '' : 's'} · ${scene === RING ? RING_NAME : ROOM_NAMES[scene]}`;
  box.classList.remove('leaving');
  // (the paused first move's banner and caption kept out of it)
  el('gf-stage').classList.add('gf-intro');
  // (its animations from the start each time)
  box.hidden = true;
  void box.offsetWidth;
  box.hidden = false;
}
function hideTape() {
  const box = el('gf-tape');
  el('gf-stage').classList.remove('gf-intro');
  if (box.hidden) return;
  box.classList.add('leaving');
  setTimeout(() => { if (box.classList.contains('leaving')) { box.hidden = true; box.classList.remove('leaving'); } }, 360);
}
let opening = 0;
/** The intro running: nothing to pause, play or scrub until the fight begins. */
let introing = false;
function lockIntro(on) {
  introing = on;
  for (const id of ['gf-play', 'gf-scrub']) el(id).disabled = on;
}

/** Builds a shareable URL for the current repo and fight, updates the address bar, and copies it. */
async function shareFight() {
  if (!current) return;
  const repo = hist.repo || new URLSearchParams(location.search).get('repo') || '';
  const q = new URLSearchParams();
  if (repo) q.set('repo', repo);
  if (current.arena) {
    q.set('battle', String(current.start));
  } else {
    q.set('fight', `${current.a}|${current.b}|${current.start}`);
  }
  q.set('room', String(scene));
  const url = `${location.origin}${location.pathname}?${q.toString()}`;
  history.replaceState(null, '', `?${q.toString()}`);
  let copied = false;
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(url);
      copied = true;
    }
  } catch { /* clipboard may be blocked in non-HTTPS or embedded views */ }
  const btn = el('gf-share');
  if (btn) {
    btn.textContent = copied ? 'Copied!' : 'Link updated';
    clearTimeout(shareTimer);
    shareTimer = setTimeout(() => { btn.textContent = 'Share fight'; }, 1800);
  }
}

/** Parses any shared fight query parameters (?fight=a|b|start or ?battle=start) from the URL. */
function readSharedTarget() {
  const q = new URLSearchParams(location.search);
  const roomRaw = q.get('room');
  const room = roomRaw != null && roomRaw !== '' && Number.isFinite(+roomRaw) ? +roomRaw : null;
  if (q.has('battle')) {
    const start = Number(q.get('battle'));
    if (Number.isFinite(start)) return { arena: true, start, room: RING };
  }
  if (q.has('fight')) {
    const parts = q.get('fight').split('|');
    if (parts.length >= 3) {
      const start = Number(parts.pop());
      const b = parts.pop();
      const a = parts.join('|');
      if (a && b && Number.isFinite(start)) return { arena: false, a, b, start, room };
    }
  }
  return null;
}

/** The HUD for a fight just started in the arena. */
function begin(cast) {
  names = cast;
  fighting = true;
  shownCaption = -2;
  shownPair = '';
  el('gf-name1').textContent = label(cast[0]);
  el('gf-name2').textContent = label(cast[1]);
  makeRoster(cast);
  el('gf-pick').hidden = true;
  el('gf-controls').hidden = false;
  el('gf-stage').focus({ preventScroll: true });
  syncPlay();
}

function backToPicker(clearUrl = true) {
  opening++;
  lockIntro(false);
  arena?.set_intro(false);
  el('gf-tape').hidden = true;
  el('gf-stage').classList.remove('gf-intro');
  endBest(false);
  el('gf-best').hidden = true;
  fighting = false;
  resume = null;
  arena?.stop();
  el('gf-pick').hidden = false;
  el('gf-controls').hidden = true;
  el('gf-announce').textContent = '';
  el('gf-card').hidden = true;
  el('gf-stage').classList.remove('gf-ending');
  // (back in the list: in the scene chosen there, if one was)
  if (mode === 'arena') { if (scene !== RING) applyScene(RING); } else if (scenePref() >= 0 && scenePref() !== scene) applyScene(scenePref());
  el('gf-roster').hidden = true;
  card = null;
  next = null;
  el('gf-next').hidden = true;
  el('gf-caption').textContent = '';
  el('gf-wait').hidden = true;
  current = null;
  // Keep ?repo=... clean when returning to the fight picker
  if (clearUrl) {
    const q = new URLSearchParams(location.search);
    if (q.has('fight') || q.has('battle') || q.has('room')) {
      q.delete('fight'); q.delete('battle'); q.delete('room');
      history.replaceState(null, '', q.toString() ? `?${q.toString()}` : location.pathname);
    }
  }
  if (arena) refreshFights(true);
}

function syncPlay() {
  const on = !!arena?.playing();
  el('gf-play').textContent = on ? '❚❚' : '▶';
  el('gf-play').setAttribute('aria-label', on ? 'Pause' : 'Play');
  el('gf-play').setAttribute('aria-pressed', String(on));
}

const fmtDay = (ts) => new Date(ts * 1000).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
/** A name as shown: top AIs and bots with a robot arm, other AIs and bots with a robot, agents
 *  with sunglasses. */
const label = (name) => (!name ? '' : arena?.is_elite(name) ? `🦾 ${name}` : viz?.is_bot(name) ? `🤖 ${name}` : viz?.is_agent(name) ? `🕶️ ${name}` : name);
const short = (p) => (p.length > 38 ? '…' + p.slice(-37) : p);

/** The arena's figures from the HUD (see Arena.hud): how many fight, then for fighter k its
 *  health, files held, most held, whether out, eliminations, commits, score; and the move's target. */
const arenaN = (h) => h[36] ?? 2;
const arenaOf = (h, k) => { const a = 37 + 7 * k; return { hp: h[a], held: h[a + 1], most: h[a + 2], out: !!h[a + 3], elims: h[a + 4], commits: h[a + 5], score: h[a + 6] }; };
const targetOf = (h) => h[65] ?? 1 - h[5];

let shownPair = '';
/** The arena's roster: everyone in the ring, a small bar each, struck through once eliminated. */
function makeRoster(cast) {
  const box = el('gf-roster');
  box.replaceChildren();
  box.hidden = cast.length <= 2;
  cast.forEach((n, k) => {
    const item = document.createElement('div');
    item.className = `gf-ro p${k + 1}`;
    item.innerHTML = '<span class="gf-ro-name"></span><span class="gf-ro-bar"><i></i></span>';
    item.querySelector('.gf-ro-name').textContent = label(n);
    box.append(item);
  });
}

function showHud(h) {
  const st = h.slice(18);
  const key = st.join(',') + ',' + h[5];
  if (key === shownHud) return;
  shownHud = key;
  const [hp0, hp1, sc0, sc1, m0, m1, r0, r1, , c0, c1] = st;
  const v = { hp: [hp0, hp1], score: [sc0, sc1], meter: [m0, m1], rounds: [r0, r1], commits: [c0, c1] };
  const n = arenaN(h);
  if (n > 2 && fighting) {
    // the arena: the two bars are the two at it (the mover on the left), the roster everyone
    // (at the final bell: the winner and the last one down)
    const pair = KIND[h[4]] === 'final' && h[12] >= 0 ? [h[12], targetOf(h)] : [h[5], targetOf(h)];
    const pk = pair.join();
    if (pk !== shownPair) {
      shownPair = pk;
      el('gf-name1').textContent = label(names[pair[0]] ?? '');
      el('gf-name2').textContent = label(names[pair[1]] ?? '');
    }
    pair.forEach((k, side) => {
      const a = arenaOf(h, k), id = side + 1;
      el(`gf-hp${id}`).style.width = `${a.hp}%`;
      el(`gf-trail${id}`).style.width = `${a.hp}%`;
      el(`gf-hp${id}`).classList.toggle('low', a.hp <= 25);
      el(`gf-meter${id}`).style.width = '0%';
      el(`gf-score${id}`).textContent = String(a.score).padStart(7, '0');
      el(`gf-wins${id}`).textContent = a.elims ? '✖'.repeat(Math.min(a.elims, 3)) : '';
      el(`gf-commits${id}`).textContent = `${fmt.format(a.commits)} commits${a.most ? ` · ${a.held}/${a.most} files` : ''}`;
    });
    [...el('gf-roster').children].forEach((item, k) => {
      const a = arenaOf(h, k);
      item.querySelector('i').style.width = `${a.out ? 0 : a.hp}%`;
      item.classList.toggle('out', a.out);
      item.classList.toggle('on', pair.includes(k));
    });
    return;
  }
  for (const k of [0, 1]) {
    const n = k + 1;
    el(`gf-hp${n}`).style.width = `${v.hp[k]}%`;
    el(`gf-trail${n}`).style.width = `${v.hp[k]}%`;
    el(`gf-hp${n}`).classList.toggle('low', v.hp[k] <= 25);
    el(`gf-meter${n}`).style.width = `${v.meter[k]}%`;
    el(`gf-meter${n}`).classList.toggle('full', v.meter[k] >= 100);
    el(`gf-score${n}`).textContent = String(v.score[k]).padStart(7, '0');
    el(`gf-wins${n}`).textContent = v.rounds[k] ? '★'.repeat(Math.min(v.rounds[k], 8)) + (v.rounds[k] > 8 ? ` ×${v.rounds[k]}` : '') : '';
    // (their health is the files they hold: shown beside their commits)
    const held = h[32 + k] ?? 0, most = h[34 + k] ?? 0;
    el(`gf-commits${n}`).textContent = `${fmt.format(v.commits[k])} commits${most ? ` · ${held}/${most} files` : ''}`;
  }
}

function caption(h) {
  const [i, , , , kind, w, n, dmg, block, , , , winner, byRounds, commit] = h;
  const [heal, combo] = [h[29] ?? 0, h[30] ?? 1];
  const k = KIND[kind];
  if (k === 'final' && arenaN(h) > 2) {
    // (the arena: the last one standing; else the most files held, then points)
    if (winner < 0) return 'Level on files held and points.';
    const a = arenaOf(h, winner);
    return byRounds === 1 ? `the last one standing · ${a.elims} eliminated` : byRounds === 2 ? `on files held · ${a.held} of ${a.most}` : `on points · ${fmt.format(a.score)}`;
  }
  if (k === 'final') {
    const st = h.slice(18);
    const held = (k) => `${h[32 + k] ?? 0} of ${h[34 + k] ?? 0}`;
    const by = byRounds === 1 ? `on wipe-outs · ${st[6]}–${st[7]}` : byRounds === 2 ? `on files held · ${held(0)} vs ${held(1)}` : `on points · ${fmt.format(st[2])} vs ${fmt.format(st[3])}`;
    return winner < 0 ? 'Level on rounds, health and points.' : by;
  }
  if (commit < 0) {
    // (the opening: what the fight is about)
    if (k === 'round' && i === 0 && current) {
      return `${castOf(current).join(current.arena ? ' · ' : ' vs ')} · ${fmt.format(current.ex)} exchanges over ${current.files.slice(0, 2).map(base).join(', ')} · ${fmtShort(current.start)} – ${fmtShort(current.end)} · ${scene === RING ? RING_NAME : ROOM_NAMES[scene]}`;
    }
    return '';
  }
  const who = names[w], foe = names[targetOf(h)];
  const msg = msgs[commit] ?? '';
  const said = msg ? `“${msg.length > 90 ? msg.slice(0, 89) + '…' : msg}”` : '';
  if (k === 'charge') return `git commit · ${who} · meter +${METER_PER_COMMIT}  ${said}`;
  const healed = heal > 0 ? ` · +${heal}` : heal < 0 ? ` · ${heal}` : '';
  if (k === 'undo') return `UNDO · ${who} reverted their own commit${healed}  ${said}`;
  if (k === 'hotfix') return `HOTFIX · ${who} patches up${healed}  ${said}`;
  if (k === 'fumble') return `OOPS · ${who} trips over their own commit${healed}  ${said}`;
  const files = arena.move_files(i).split('\n').filter(Boolean);
  const them = n ? `${n === 1 ? 'a file' : `${fmt.format(n)} files`} of ${foe}’s${files[0] ? `: ${short(files[0])}${n > 1 ? ' …' : ''}` : ''}` : '';
  const what = {
    rebase: `rebased in out of the past${n ? `, onto ${them}` : ''}`,
    forcepush: `wiped out ${them || `${foe}’s work`}`,
    revert: `reverted ${foe}’s commit${n ? `, ${them}` : ''}`,
  }[k] ?? (n ? `overwrote ${them}` : 'squashes ten commits’ charge into one');
  const tag = { punch: 'EDIT', kick: 'REFACTOR', sweep: 'git rm', special: 'BIG DIFF', super: 'SQUASH', rebase: 'git rebase', forcepush: 'git push --force', revert: 'git revert' }[k];
  const evade = h[31] ?? 0;
  const how = !block ? '' : evade === 1 ? ` (${foe} ducked)` : evade === 2 ? ` (${foe} jumped it)` : ' (blocked)';
  const wiped = !h[9] ? '' : arenaN(h) > 2 ? ` · took the last of ${foe}’s files: ELIMINATED` : ` · took the last of ${foe}’s files: WIPED OUT`;
  return `${tag} · ${who} ${what}${dmg ? ` · −${dmg}` : ''}${how}${combo > 1 ? ` · ${combo} overwrites in a row` : ''}${wiped}  ${said}`;
}

/** "owner/repo" when the history is GitHub's (a local folder has no upstream to link to). */
const upstream = () => (/^[\w.-]+\/[\w.-]+$/.test(hist.repo) ? hist.repo : '');

/** The caption, and the move's commit as a link to it upstream: click it to see the diff. */
function showCaption(h) {
  const box = el('gf-caption');
  box.textContent = caption(h);
  const commit = h[14], sha = commit >= 0 ? shas[commit] : '', repo = upstream();
  if (!sha) return;
  const a = document.createElement(repo ? 'a' : 'span');
  a.className = 'gf-sha';
  a.textContent = sha.slice(0, 7);
  if (repo) {
    a.href = `https://github.com/${repo}/commit/${sha}`;
    a.target = '_blank';
    a.rel = 'noopener';
    a.title = `Open this commit on GitHub (${sha.slice(0, 12)})`;
    // (pause the fight while they look)
    a.addEventListener('click', () => { if (arena?.playing() && !introing) { arena.set_playing(false); syncPlay(); } });
  }
  box.prepend(a, ' ');
}

function announce(h) {
  const [, , s, dur, kind, , , , , ko, perfect, round, winner] = h;
  const combo = h[30] ?? 1;
  const k = KIND[kind];
  let text = '', cls = '';
  // (the words are the announcer's, www/fighter-calls.js: the voice says the same)
  const many = arenaN(h) > 2;
  if (k === 'round') { text = s < 1.1 ? (many ? CALLS.royal() : CALLS.round(round)).text : s < 1.9 ? CALLS.fight().text : ''; cls = s < 1.1 ? 'cmd' : 'go'; }
  else if (ko && s > dur - KO_EXTRA) { text = (many ? CALLS.eliminated(names[targetOf(h)]) : CALLS.wipeOut(perfect)).text; cls = many ? 'ko cmd' : 'ko'; }
  else if (k === 'final') { text = (winner < 0 ? CALLS.draw() : CALLS.winner(names[winner])).text; cls = s > CARD_AT - 0.4 ? 'win top' : 'win'; }
  else if (k === 'super' && s < 0.6) { text = CALLS.super().text; cls = 'super'; }
  else if (k === 'forcepush' && s < 1.0) { text = CALLS.forcepush().text; cls = 'ko cmd'; }
  else if (k === 'rebase' && s < 0.7) { text = CALLS.rebase().text; cls = 'super cmd'; }
  else if (k === 'revert' && s < 0.7) { text = CALLS.revert().text; cls = 'super cmd'; }
  else if (k === 'hotfix' && s < 0.6) { text = CALLS.hotfix().text; cls = 'heal'; }
  else if (k === 'undo' && s < 0.6) { text = CALLS.undo().text; cls = 'heal cmd'; }
  else if (k === 'fumble' && s > 0.3 && s < 0.9) { text = CALLS.fumble().text; cls = 'oops cmd'; }
  else if (combo > 1 && s > dur * 0.4) { text = CALLS.streak(combo).text; cls = 'combo'; }
  const a = el('gf-announce');
  if (a.textContent !== text) a.textContent = text;
  if (a.className !== cls) a.className = cls;
}

/** The end card: each fighter's fight in numbers, the better of each in gold. Rows come in one
 *  after another and count up, on the fight's clock (paused, it waits; scrubbed back, it goes). */
const ago = (sec) => {
  if (!(sec >= 0)) return '—';
  const m = sec / 60, h = m / 60, d = h / 24;
  return d >= 2 ? `${Math.round(d)} days` : h >= 2 ? `${Math.round(h)} h` : m >= 2 ? `${Math.round(m)} min` : `${Math.round(sec)} s`;
};
// [label, value, extra text, lower is better, shown only if either has one, how to show it]:
// just the ones that tell the fight (the rest are in the captions as it plays)
const CARD_ROWS = [
  ['Wipe-outs', (s) => s.wipeOuts],
  ['Files held', (s) => s.held, (s) => ` / ${fmt.format(s.stake)}`],
  ['Commits', (s) => s.commits],
  ['Overwrites', (s) => s.overwrites],
  ['Fastest reply', (s) => (s.fastestReply < 0 ? Infinity : s.fastestReply), null, true, false, ago],
  ['Force pushes', (s) => s.forcePushes, null, false, true],
];
let card = null; // { index, stats, rows, winner }
function endCard(h) {
  const [i, , s, , kind, , , , , , , , winner] = h;
  const box = el('gf-card');
  const ending = KIND[kind] === 'final' && s >= CARD_AT;
  el('gf-stage').classList.toggle('gf-ending', ending);
  // (its numbers for STATS_S, then they go: the instant replays and the next fight take their place)
  const swap = ending && s >= SWAP_AT;
  box.classList.toggle('leaving', ending && s >= SWAP_AT - 0.35);
  if (!ending || swap) {
    if (!box.hidden) { box.hidden = true; box.replaceChildren(); card = null; }
    return swap;
  }
  if (!card || card.index !== i) {
    let stats;
    try { stats = JSON.parse(arena.final_stats()); } catch { stats = []; }
    if (stats.length < 2) return false;
    // (rows with nothing on any side are left out: no rebases, no row)
    const rows = CARD_ROWS.filter(([, get, , , minor]) => !minor || stats.some((x) => get(x)));
    box.replaceChildren();
    const head = document.createElement('h4');
    head.textContent = stats.length > 2 ? 'BATTLE STATS' : 'FIGHT STATS';
    box.append(head);
    box.classList.toggle('multi', stats.length > 2);
    if (stats.length > 2) {
      // (the arena: a column a fighter, the label first)
      const cols = `minmax(6.5em, auto) repeat(${stats.length}, minmax(0, 1fr))`;
      const top = document.createElement('div');
      top.className = 'gf-row head on';
      top.style.gridTemplateColumns = cols;
      top.append(document.createElement('span'));
      names.forEach((nm, j) => {
        const c = document.createElement('span');
        c.textContent = label(nm);
        if (winner >= 0) c.className = j === winner ? 'won' : 'lost';
        top.append(c);
      });
      box.append(top);
      const made = rows.map(([name, get, extra, lowWins, minor, show]) => {
        const row = document.createElement('div');
        row.className = `gf-row${minor ? ' minor' : ''}`;
        row.style.gridTemplateColumns = cols;
        const v = stats.map(get);
        const top2 = lowWins ? Math.min(...v) : Math.max(...v);
        const best = v.filter((x) => x === top2).length === 1 ? v.indexOf(top2) : -1;
        const mid = document.createElement('span');
        mid.textContent = name;
        row.append(mid);
        const cells = v.map((_, k) => {
          const c = document.createElement('span');
          const b = document.createElement('b');
          if (k === best) b.className = 'best';
          const x = document.createElement('small');
          x.textContent = extra ? extra(stats[k]) : '';
          c.append(b, x);
          row.append(c);
          return { c, b, x };
        });
        box.append(row);
        return { row, cells, v, show };
      });
      card = { index: i, rows: made };
      box.hidden = false;
    } else {
      // (a pair fight: their two columns either side of the labels)
      const names2 = [label(names[0]), label(names[1])];
      const top = document.createElement('div');
      top.className = 'gf-row head on';
      for (const [j, t] of [[0, names2[0]], [-1, 'vs'], [1, names2[1]]]) {
        const c = document.createElement('span');
        c.textContent = t;
        if (j >= 0 && winner >= 0) c.className = j === winner ? 'won' : 'lost';
        top.append(c);
      }
      box.append(top);
      const made = rows.map(([name, get, extra, lowWins, minor, show]) => {
        const row = document.createElement('div');
        row.className = `gf-row${minor ? ' minor' : ''}`;
        const v = [get(stats[0]), get(stats[1])];
        const best = v[0] === v[1] ? -1 : (v[0] > v[1]) !== !!lowWins ? 0 : 1;
        const cells = [0, 1].map((k) => {
          const c = document.createElement('span');
          const b = document.createElement('b');
          if (k === best) b.className = 'best';
          const x = document.createElement('small');
          x.textContent = extra ? extra(stats[k]) : '';
          c.append(b, x);
          return { c, b, x };
        });
        const mid = document.createElement('span');
        mid.textContent = name;
        row.append(cells[0].c, mid, cells[1].c);
        box.append(row);
        return { row, cells, v, show };
      });
      card = { index: i, rows: made };
      box.hidden = false;
    }
  }
  const t = s - CARD_AT;
  card.rows.forEach(({ row, cells, v, show }, j) => {
    const at = 0.25 + j * ROW_EVERY;
    row.classList.toggle('on', t >= at);
    const k = Math.min(1, Math.max(0, (t - at) / COUNT_S));
    const e = 1 - (1 - k) ** 3;
    // (counts count up; a time is shown as it is)
    cells.forEach(({ b }, n) => { const shown = show ? (t >= at ? show(Number.isFinite(v[n]) ? v[n] : -1) : '') : fmt.format(Math.round(v[n] * e)); if (b.textContent !== shown) b.textContent = shown; });
  });
  return false;
}

/** One frame of the arena and its HUD. An error in it is reported once and the next frame still
 *  comes: one bad moment mustn't stop the whole fight (it would look frozen). */
let frameError = '';
function frame(now) {
  raf = 0;
  try {
    frameBody(now);
  } catch (e) {
    const what = String(e?.stack ?? e);
    if (what !== frameError) { frameError = what; console.error('gitFighter: a frame failed:', e); }
    if (!raf && arena && visible) raf = requestAnimationFrame(frame);
  }
}

function frameBody(now) {
  if (!arena || !visible) return;
  const raw = (now - (lastT || now)) / 1000;
  const dt = Math.min(0.1, raw);
  lastT = now;
  govern(raw);
  const problem = arena.gpu_problem();
  if (problem) { el('gf-status').textContent = `gitFighter stopped: ${problem}`; return; }
  pull();
  sizeCanvas();
  try { arena.frame(dt); } catch (e) { el('gf-status').textContent = `gitFighter stopped: ${e?.message ?? e}`; return; }
  const h = arena.hud();
  showHud(h);
  audioFrame(h, names, (n) => !!n && !!viz?.is_bot(n), fighting && arena.playing(), replay ? SLOW : 1);
  if (fighting) {
    const [i, count, , , , , , , , , , round, , , , ts, over, waiting] = h;
    // (a best moment played out, or scrubbed away from: back to full speed, and the end)
    if (replay && (i > replay.to || i < replay.from || (i === replay.to && h[2] >= h[3] - 0.02))) endBest(i >= replay.to);
    // (the page touched only when something's changed: every frame it would be restyled)
    const slider = el('gf-scrub');
    const max = String(Math.max(0, count - 1));
    if (slider.max !== max) slider.max = max;
    // (it follows the fight, except while it's held: focus alone, after a click, mustn't stop it)
    if (!scrubbing && slider.value !== String(i)) slider.value = String(i);
    // (the gauge's gold fill, up to where the fight is)
    const fill = `${count > 1 ? (+slider.value / (count - 1)) * 100 : 0}%`;
    if (fill !== shownFill) { shownFill = fill; slider.style.setProperty('--p', fill); }
    if (Number.isFinite(ts) && ts !== shownTs) { shownTs = ts; el('gf-date').textContent = fmtDay(ts); }
    setText(el('gf-round'), `ROUND ${h[18 + 8] ?? round}`);
    if (shownCaption !== i) { shownCaption = i; showCaption(h); }
    announce(h);
    const swapped = endCard(h);
    showBest(swapped && !replay);
    // (once the stats have gone, or at the final bell's end: the next fight counts down, Netflix style)
    showNext(over && i === count - 1 && (swapped || h[2] >= h[3] - 0.05) && !waiting);
    if (el('gf-wait').hidden !== !waiting) el('gf-wait').hidden = !waiting;
    if (over && !arena.playing()) syncPlay();
  }
  const d = arena.damage();
  const dmg = el('gf-dmg');
  if (d[2] > 1) { if (!dmg.hidden) dmg.hidden = true; }
  else {
    dmg.hidden = false;
    // (a heal floats up green, +N; damage and a fumble's cost, −N)
    dmg.textContent = d[3] < 0 ? `+${-d[3]}` : `−${d[3]}`;
    dmg.classList.toggle('heal', d[3] < 0);
    dmg.style.transform = `translate(${d[0]}px, ${d[1]}px) translate(-50%, -50%) scale(${1 + (1 - d[2]) * 0.4})`;
    dmg.style.opacity = String(1 - d[2] * d[2]);
  }
  raf = requestAnimationFrame(frame);
}

let shownFill = '', shownTs = NaN;
/** Sets an element's text only if it's different (a write, even of the same text, restyles it). */
function setText(e, t) { if (e.textContent !== t) e.textContent = t; }

/** The quality governor: frames timed over a second and a half at a time; slow (under ~22 a
 *  second), the fight's drawn at fewer pixels, then lite (no depth of field, fewer lamps, no floor
 *  reflection); quick for a while (over ~45), back up. A frame far longer than any (the tab hidden,
 *  a stall) isn't counted. */
const gov = { t: 0, n: 0, good: 0 };
const SHOW_FPS = new URLSearchParams(location.search).has('fps');
function govern(dt) {
  if (!arena || dt <= 0 || dt > 0.5) return;
  gov.t += dt;
  gov.n++;
  if (gov.t < 1.5) return;
  const avg = gov.t / gov.n;
  gov.t = 0;
  gov.n = 0;
  // (with ?fps in the address: how it's running, in the status line, for checking on a phone)
  if (SHOW_FPS) {
    const st = el('gf-status');
    st.hidden = false;
    st.textContent = `${Math.round(1 / avg)} fps · drawn at ${Math.round(baseDpr() * renderScale * 100)}% of the screen's pixels${arena.lite?.() ? ' · lite' : ''}${PHONE ? ' · phone' : ''} · ${arena.backend?.() ?? ''}`;
  }
  if (avg > 1 / 22) {
    gov.good = 0;
    if (renderScale > 0.5) renderScale = Math.max(0.5, renderScale * 0.8);
    else if (!arena.lite?.()) arena.set_lite?.(true);
  } else if (avg < 1 / 45 && ++gov.good >= 3 && renderScale < 1) {
    gov.good = 0;
    renderScale = Math.min(1, renderScale * 1.15);
  }
}

function kick() { if (!raf && visible && arena) { lastT = 0; raf = requestAnimationFrame(frame); } }

/** A history bigger than this (in GitHub requests to download it) is asked about first. */
const ASK_OVER = 50;
/** The history loading bar: how many commits are in of how many (sweeping until that's known);
 *  gone once it's all in, or while the download waits to be asked for. */
let progressShown = '';
function showProgress() {
  const box = el('gf-progress');
  const on = !hist.done && !askingHistory;
  // (called every frame: the page touched only when something changed)
  const key = `${on}|${hist.upTo}|${hist.total}`;
  if (key === progressShown) return;
  progressShown = key;
  box.hidden = !on;
  if (!on) return;
  const total = Math.max(hist.total || 0, hist.upTo);
  const known = hist.total > 0;
  const pct = known ? Math.min(100, Math.round((hist.upTo / total) * 100)) : null;
  box.querySelector('.gf-progress-bar').classList.toggle('busy', !known);
  box.querySelector('.gf-progress-bar i').style.width = known ? `${Math.max(2, pct)}%` : '';
  el('gf-progress-count').textContent = known ? `${fmt.format(hist.upTo)} of ~${fmt.format(total)} commits · ${pct}%` : (hist.upTo ? `${fmt.format(hist.upTo)} commits` : 'starting…');
  if (known) box.setAttribute('aria-valuenow', String(pct)); else box.removeAttribute('aria-valuenow');
}

let askingHistory = false;
/** Before a big download: what it costs, and a button to start it (gitFighter fights with what's
 *  loaded; nothing is asked of GitHub until then). */
function askHistory(cost) {
  askingHistory = true;
  const f = fmt.format;
  const short = cost.left != null && cost.requests > cost.left;
  el('gf-ask-text').textContent = `gitFighter needs this project's whole history: about ${f(cost.commits)} commits, about ${f(cost.requests)} GitHub requests`
    + (cost.left != null ? ` (you have ${f(cost.left)} left this hour)` : '')
    + '. It is saved in this browser afterwards, so it downloads once.'
    + (short ? ` That's more than you have left: it will stop partway${cost.token ? '' : ' (a token gives 5,000 an hour)'}.` : '')
    + ' Big commits can take a request each, so it may take more.';
  el('gf-ask').hidden = false;
  renderFights();
}

async function open() {
  audioStart();
  audioWarm();
  el('gf-intro').hidden = true;
  el('gf-main').hidden = false;
  // (the history: at once if it's here, saved, or small; else asked about first)
  const cost = await historyCost().catch(() => null);
  if (cost && !cost.started && !cost.saved && cost.requests > ASK_OVER) askHistory(cost);
  else ensureHistory();
  try { await ensureArena(); }
  catch (e) { el('gf-status').textContent = `gitFighter needs WebGPU or WebGL2: ${e?.message ?? e}`; return; }
  pull();
  kick();
}

/** Wires the panel (index.html's #fight-panel). */
export function initFighter() {
  // (the control bar is one row wide, two on a phone: what sits above it (the caption, the fight
  // list, the next fight) is placed by its height, kept in --gf-dock)
  if (window.ResizeObserver && el('gf-dock')) {
    new ResizeObserver(([e]) => el('gf-stage').style.setProperty('--gf-dock', `${Math.round(e.borderBoxSize?.[0]?.blockSize ?? e.target.offsetHeight)}px`)).observe(el('gf-dock'));
  }
  if (!el('fight-panel')) return;
  // the scene, in the fight list: random, or a room (shown at once behind the list)
  const rooms = el('gf-scene');
  rooms.append(new Option('random', 'random'));
  ROOM_NAMES.forEach((n, i) => rooms.append(new Option(n, String(i))));
  const pref = scenePref();
  rooms.value = pref < 0 ? 'random' : String(pref);
  scene = pref < 0 ? Math.floor(Math.random() * ROOM_NAMES.length) : pref;
  rooms.addEventListener('change', () => {
    try { localStorage.setItem('gitfighter-room', rooms.value); } catch { /* (private mode: this time only) */ }
    applyScene(rooms.value === 'random' ? randomScene() : +rooms.value);
  });
  // sound (SFX + voiceover + ambience) and music (independent, remembered)
  const soundBtn = el('gf-sound'), musicBtn = el('gf-music');
  const syncAudioBtns = () => {
    soundBtn.setAttribute('aria-pressed', String(soundEnabled()));
    musicBtn.setAttribute('aria-pressed', String(musicEnabled()));
  };
  syncAudioBtns();
  soundBtn.addEventListener('click', () => {
    setSound(!soundEnabled());
    syncAudioBtns();
  });
  musicBtn.addEventListener('click', () => {
    setMusic(!musicEnabled());
    syncAudioBtns();
  });
  el('gf-open').addEventListener('click', open);
  el('gf-next-play').addEventListener('click', playNext);
  el('gf-ask-load').addEventListener('click', () => {
    askingHistory = false;
    el('gf-ask').hidden = true;
    ensureHistory();
    renderFights();
  });
  // pair fights or the arena: which list the picker shows
  const setMode = (m) => {
    mode = m;
    el('gf-mode-pair').setAttribute('aria-pressed', String(m === 'pair'));
    el('gf-mode-arena').setAttribute('aria-pressed', String(m === 'arena'));
    el('gf-pick').classList.toggle('arena', m === 'arena');
    // (the arena is the ring: shown behind the list straight away; back to the chosen scene for pairs)
    if (m === 'arena') applyScene(RING);
    else if (scene === RING) applyScene(scenePref() >= 0 ? scenePref() : randomScene());
    refreshFights(true);
  };
  el('gf-mode-pair').addEventListener('click', () => setMode('pair'));
  el('gf-mode-arena').addEventListener('click', () => setMode('arena'));
  el('gf-next-cancel').addEventListener('click', cancelNext);
  el('gf-slowmo-stop').addEventListener('click', () => endBest());
  el('gf-who').addEventListener('change', () => { syncVs(); renderFights(); });
  for (const id of ['gf-vs', 'gf-sort']) el(id).addEventListener('change', renderFights);
  el('gf-file').addEventListener('input', renderFights);
  el('gf-play').addEventListener('click', () => { if (arena && fighting && !introing) { arena.set_playing(!arena.playing()); syncPlay(); } });
  el('gf-scrub').addEventListener('input', (e) => { if (introing) return; arena?.seek(+e.target.value); shownCaption = -2; });
  el('gf-scrub').addEventListener('pointerdown', () => { scrubbing = true; });
  for (const ev of ['pointerup', 'pointercancel', 'lostpointercapture', 'blur']) el('gf-scrub').addEventListener(ev, () => { scrubbing = false; });
  // (let go somewhere else)
  window.addEventListener('pointerup', () => { scrubbing = false; }, true);
  el('gf-new').addEventListener('click', backToPicker);
  el('gf-share')?.addEventListener('click', shareFight);
  initFullscreen();
  const c = el('gf-canvas');
  let down = null;
  c.addEventListener('pointerdown', (e) => { down = e.clientX; c.setPointerCapture(e.pointerId); });
  c.addEventListener('pointermove', (e) => { if (down != null && arena) { arena.orbit(e.clientX - down); down = e.clientX; } });
  c.addEventListener('pointerup', () => { down = null; });
  c.addEventListener('dblclick', () => arena?.reset_view());
  new IntersectionObserver((es) => { visible = es[0].isIntersecting; audioPause(!visible || document.hidden); kick(); }).observe(el('gf-stage'));
  document.addEventListener('visibilitychange', () => audioPause(!visible || document.hidden));
}

// ------------------------------------------------------------ full screen, keys, the bar hiding

const fsElement = () => document.fullscreenElement ?? document.webkitFullscreenElement ?? null;
// (where the browser won't go full screen (an embedded browser, a refusal), the arena fills the
// window instead)
let filled = false;
let syncFs = () => {};
const isFull = () => fsElement() === el('gf-stage') || filled;

function setFilled(on) {
  filled = on;
  el('gf-stage').classList.toggle('gf-filled', on);
  document.documentElement.classList.toggle('gf-filling', on);
  syncFs();
}

function toggleFullscreen() {
  const stage = el('gf-stage');
  if (fsElement()) (document.exitFullscreen ?? document.webkitExitFullscreen)?.call(document);
  else if (filled) setFilled(false);
  else {
    const req = stage.requestFullscreen ?? stage.webkitRequestFullscreen;
    if (!req) { setFilled(true); return; }
    try { Promise.resolve(req.call(stage)).catch(() => setFilled(true)); } catch { setFilled(true); }
  }
}

/** One move along (or back) through the fight, paused there. */
/** The scrub bar held by the pointer: it isn't moved to follow the fight meanwhile. */
let scrubbing = false;

function stepMove(d) {
  if (!arena || !fighting || introing) return;
  if (arena.playing()) { arena.set_playing(false); syncPlay(); }
  const s = el('gf-scrub');
  const i = Math.max(0, Math.min(+s.max, +s.value + d));
  s.value = String(i);
  arena.seek(i);
  shownCaption = -2;
}

function initFullscreen() {
  const stage = el('gf-stage');
  const fs = el('gf-fs');
  el('gf-fs').addEventListener('click', toggleFullscreen);
  const sync = () => {
    const on = isFull();
    fs.setAttribute('aria-label', on ? 'Leave full screen' : 'Full screen');
    fs.title = on ? 'Leave full screen (F, Esc)' : 'Full screen (F)';
    fs.innerHTML = on
      ? '<svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M5 1v4H1M13 5H9V1M9 13V9h4M1 9h4v4"/></svg>'
      : '<svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M1 5V1h4M9 1h4v4M13 9v4H9M5 13H1V9"/></svg>';
    if (!on) stage.classList.remove('idle');
    wake();
  };
  syncFs = sync;
  document.addEventListener('fullscreenchange', sync);
  document.addEventListener('webkitfullscreenchange', sync);
  // (in full screen, the bar and the cursor hide while the mouse rests and a fight plays)
  let idleTimer = 0;
  function wake() {
    stage.classList.remove('idle');
    clearTimeout(idleTimer);
    if (!isFull()) return;
    idleTimer = setTimeout(() => {
      const busy = stage.querySelector('#gf-dock:hover, #gf-dock :focus, .gf-card:hover');
      if (isFull() && fighting && arena?.playing() && !busy) stage.classList.add('idle');
      else wake();
    }, 2500);
  }
  stage.addEventListener('pointermove', wake);
  stage.addEventListener('pointerdown', wake);
  // keys, while the arena has the focus (a click gives it) or fills the screen
  stage.addEventListener('pointerdown', (e) => { if (e.target === el('gf-canvas')) stage.focus({ preventScroll: true }); });
  stage.addEventListener('keydown', (e) => {
    if (e.target.matches('select, input') && e.key !== 'f' && e.key !== 'F') return;
    const counting = next && next !== 'cancelled';
    if (counting && e.key === 'Enter') {
      e.preventDefault();
      playNext();
    } else if (counting && e.key === 'Escape') {
      e.preventDefault();
      cancelNext();
    } else if ((e.key === 'n' || e.key === 'N') && fighting) {
      // (straight on to the next fight)
      e.preventDefault();
      const pick = nextFight();
      if (pick) startFight(pick.f, true);
    } else if (e.key === ' ' || e.key === 'k') {
      if (!arena || !fighting) return;
      e.preventDefault();
      if (introing) return;
      arena.set_playing(!arena.playing());
      syncPlay();
    } else if (e.key === 'Escape' && filled) {
      setFilled(false);
    } else if (e.key === 'f' || e.key === 'F') {
      e.preventDefault();
      toggleFullscreen();
    } else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
      e.preventDefault();
      stepMove(e.key === 'ArrowRight' ? 1 : -1);
    }
    wake();
  });
}

/** A new repository: back to the panel's start (or auto-open if a shared fight URL was loaded). */
export function resetFighter() {
  if (!el('fight-panel')) return;
  sharedTarget = readSharedTarget();
  backToPicker(!sharedTarget);
  fights = [];
  battles = [];
  fightsAt = -1;
  askingHistory = false;
  el('gf-ask').hidden = true;
  el('gf-list').textContent = '';
  el('gf-name1').textContent = 'Player 1';
  el('gf-name2').textContent = 'Player 2';
  el('gf-intro').hidden = false;
  el('gf-main').hidden = true;
  if (sharedTarget) {
    el('fight-panel').scrollIntoView({ behavior: 'smooth', block: 'start' });
    open();
  }
}
