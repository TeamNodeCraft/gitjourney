// gitFighter: two of a repository's authors fight through its history, early-arcade style.
//
// The fight is the history replayed: every commit by either fighter is a move. Overwriting the
// other's work (changing or deleting a file they touched last) is an attack, harder the more
// files it takes and the higher the attacker stands on the leaderboard at that moment; any other
// commit charges the super meter, and a full meter makes the next commit a super. Points come
// from commits and hits. A K.O. wins the round; the history's end is the final bell.
//
// The rules (`fight`) are plain functions of the history, so the same history always gives the
// same fight and the scrubber can jump anywhere. The arena is WebGL2: boxes, one shader.

import { fightHistory, ensureHistory } from './playback.js';

const $ = (s) => document.querySelector(s);
const fmt = new Intl.NumberFormat();
const COLORS = [[0.30, 0.62, 1.0], [1.0, 0.33, 0.28]];
const CSS_COLORS = ['#4d9eff', '#ff5447'];
const HP = 100;
const BLOCK_S = 3 * 86400; // a file its owner touched this recently is defended
const METER_PER_COMMIT = 10;

// ------------------------------------------------------------ the rules

/** A fresh fight between two authors (names as git gives them). */
export function newFight(p1, p2) {
  return {
    names: [p1, p2],
    owner: new Map(), // path → { who: author, ts }
    counts: new Map(), // author → commits so far (the running leaderboard)
    last: [null, null], // each fighter's previous commit ts
    st: { hp: [HP, HP], score: [0, 0], meter: [0, 0], rounds: [0, 0], round: 1, hits: [0, 0], commits: [0, 0] },
    moves: [{ kind: 'round', round: 1, st: null }],
    over: false,
  };
}

const snap = (st) => ({ hp: [...st.hp], score: [...st.score], meter: [...st.meter], rounds: [...st.rounds], round: st.round, hits: [...st.hits], commits: [...st.commits] });

function rankOf(counts, who) {
  const mine = counts.get(who) ?? 0;
  let r = 1;
  for (const n of counts.values()) if (n > mine) r++;
  return r;
}

/** Plays one commit (oldest first) into the fight. */
export function step(f, c) {
  const { st } = f;
  f.counts.set(c.author, (f.counts.get(c.author) ?? 0) + 1);
  const w = f.names.indexOf(c.author);
  const paths = c.paths ?? [];
  const actions = c.actions ?? [];
  if (w >= 0 && !f.over) {
    const o = 1 - w;
    const foe = f.names[o];
    // the files of the other's this commit changes or deletes
    const hit = [], gone = [];
    let defended = false;
    for (let k = 0; k < paths.length; k++) {
      if (actions[k] === 0) continue;
      const own = f.owner.get(paths[k]);
      if (own?.who !== foe) continue;
      hit.push(paths[k]);
      if (actions[k] === 2) gone.push(paths[k]);
      if (c.ts - own.ts < BLOCK_S) defended = true;
    }
    const mine = f.counts.get(c.author), theirs = f.counts.get(foe) ?? 0;
    const rank = rankOf(f.counts, c.author);
    // (higher on the leaderboard, harder hits)
    const power = 1 + (mine > theirs ? 0.25 : 0) + (rank === 1 ? 0.25 : rank <= 3 ? 0.15 : rank <= 10 ? 0.05 : 0);
    st.commits[w]++;
    st.score[w] += Math.round(10 * power);
    const move = { kind: 'charge', w, ts: c.ts, sha: c.sha, msg: c.msg, author: c.author, n: hit.length, files: hit.slice(0, 3), rank, power, dmg: 0, block: false, ko: false };
    const superReady = st.meter[w] >= 100;
    if (hit.length || superReady) {
      const n = hit.length;
      let dmg = n ? Math.min(28, (4 + 3 * Math.sqrt(n)) * power) : 0;
      if (superReady) { move.kind = 'super'; dmg += 12 * power; st.meter[w] = 0; }
      else if (gone.length && gone.length * 2 >= n) move.kind = 'sweep';
      else if (n >= 8) move.kind = 'special';
      else if (n >= 3) move.kind = 'kick';
      else move.kind = 'punch';
      if (defended && move.kind !== 'super') { move.block = true; dmg *= 0.3; }
      dmg = Math.max(1, Math.round(dmg));
      move.dmg = dmg;
      st.hp[o] = Math.max(0, st.hp[o] - dmg);
      st.hits[w]++;
      st.score[w] += dmg * 10;
      st.meter[o] = Math.min(100, st.meter[o] + 4); // (taking a hit builds meter, as in the arcades)
      if (!superReady) st.meter[w] = Math.min(100, st.meter[w] + 3);
      if (st.hp[o] === 0) {
        move.ko = true;
        st.rounds[w]++;
        st.score[w] += 1000 + (st.hp[w] === HP ? 2000 : 0);
        move.perfect = st.hp[w] === HP;
      }
    } else {
      st.meter[w] = Math.min(100, st.meter[w] + METER_PER_COMMIT);
    }
    move.st = snap(st);
    f.moves.push(move);
    f.last[w] = c.ts;
    if (move.ko) {
      st.round++;
      st.hp = [HP, HP];
      f.moves.push({ kind: 'round', round: st.round, ts: c.ts, st: snap(st) });
    }
  }
  // who touched each file last (everyone's commits count: a third author's change frees a file)
  for (let k = 0; k < paths.length; k++) {
    if (actions[k] === 2) f.owner.delete(paths[k]);
    else f.owner.set(paths[k], { who: c.author, ts: c.ts });
  }
}

/** The history's end: the winner on rounds, then points. */
export function finish(f) {
  if (f.over) return;
  f.over = true;
  const { st } = f;
  const by = st.rounds[0] !== st.rounds[1] ? 'rounds' : 'points';
  const winner = st.rounds[0] !== st.rounds[1] ? (st.rounds[0] > st.rounds[1] ? 0 : 1)
    : st.score[0] !== st.score[1] ? (st.score[0] > st.score[1] ? 0 : 1) : -1;
  const lastTs = f.moves.findLast((m) => m.ts)?.ts;
  f.moves.push({ kind: 'final', winner, by, ts: lastTs, st: snap(st) });
}

// ------------------------------------------------------------ matrices (column-major)

const I4 = () => { const m = new Float32Array(16); m[0] = m[5] = m[10] = m[15] = 1; return m; };
function mul(a, b) {
  const o = new Float32Array(16);
  for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) {
    o[c * 4 + r] = a[r] * b[c * 4] + a[4 + r] * b[c * 4 + 1] + a[8 + r] * b[c * 4 + 2] + a[12 + r] * b[c * 4 + 3];
  }
  return o;
}
const tr = (m, x, y, z) => { const t = I4(); t[12] = x; t[13] = y; t[14] = z; return mul(m, t); };
const sc = (m, x, y, z) => { const t = I4(); t[0] = x; t[5] = y; t[10] = z; return mul(m, t); };
function rz(m, a) { const t = I4(), c = Math.cos(a), s = Math.sin(a); t[0] = c; t[1] = s; t[4] = -s; t[5] = c; return mul(m, t); }
function ry(m, a) { const t = I4(), c = Math.cos(a), s = Math.sin(a); t[0] = c; t[2] = -s; t[8] = s; t[10] = c; return mul(m, t); }
function rx(m, a) { const t = I4(), c = Math.cos(a), s = Math.sin(a); t[5] = c; t[6] = s; t[9] = -s; t[10] = c; return mul(m, t); }
function persp(fovy, asp, n, f) {
  const m = new Float32Array(16), t = 1 / Math.tan(fovy / 2);
  m[0] = t / asp; m[5] = t; m[10] = (f + n) / (n - f); m[11] = -1; m[14] = (2 * f * n) / (n - f);
  return m;
}
function lookAt(e, a) {
  const sub = (p, q) => [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
  const norm = (v) => { const l = Math.hypot(...v); return v.map((x) => x / l); };
  const cross = (p, q) => [p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0]];
  const z = norm(sub(e, a)), x = norm(cross([0, 1, 0], z)), y = cross(z, x);
  const m = I4();
  m[0] = x[0]; m[4] = x[1]; m[8] = x[2];
  m[1] = y[0]; m[5] = y[1]; m[9] = y[2];
  m[2] = z[0]; m[6] = z[1]; m[10] = z[2];
  m[12] = -(x[0] * e[0] + x[1] * e[1] + x[2] * e[2]);
  m[13] = -(y[0] * e[0] + y[1] * e[1] + y[2] * e[2]);
  m[14] = -(z[0] * e[0] + z[1] * e[1] + z[2] * e[2]);
  return m;
}

// ------------------------------------------------------------ the renderer

const VS = `#version 300 es
in vec3 aPos; in vec3 aNor;
uniform mat4 uVP, uM;
out vec3 vN; out vec3 vW;
void main() { vec4 w = uM * vec4(aPos, 1.0); vW = w.xyz; vN = mat3(uM) * aNor; gl_Position = uVP * w; }`;
const FS = `#version 300 es
precision highp float;
in vec3 vN; in vec3 vW;
uniform vec4 uColor; uniform float uMode, uGlow; uniform vec3 uEye, uFog;
out vec4 o;
void main() {
  float dist = length(vW - uEye);
  if (uMode > 1.5) { o = uColor; return; }
  if (uMode > 0.5) {
    vec2 q = vW.xz;
    vec2 g = abs(fract(q - 0.5) - 0.5) / fwidth(q);
    float line = 1.0 - min(min(g.x, g.y), 1.0);
    float ring = smoothstep(0.06, 0.0, abs(length(q * vec2(0.55, 1.6)) - 3.4));
    vec3 c = uColor.rgb + vec3(0.25, 0.4, 1.0) * line * 0.35 * exp(-abs(q.x) * 0.1 - abs(q.y) * 0.25) + vec3(0.9, 0.5, 0.2) * ring * 0.25;
    o = vec4(mix(c, uFog, smoothstep(8.0, 34.0, dist)), 1.0);
    return;
  }
  vec3 n = normalize(vN);
  vec3 V = normalize(uEye - vW);
  if (dot(n, V) < 0.0) n = -n;
  float dif = max(dot(n, normalize(vec3(0.45, 0.9, 0.55))), 0.0);
  float back = max(dot(n, normalize(vec3(-0.6, 0.3, -0.7))), 0.0);
  float rim = pow(1.0 - max(dot(n, V), 0.0), 3.0);
  vec3 c = uColor.rgb * (0.22 + 0.85 * dif) + vec3(0.35, 0.45, 0.9) * back * 0.25 + rim * 0.3 * vec3(0.7, 0.8, 1.0) + uColor.rgb * uGlow;
  o = vec4(mix(c, uFog, smoothstep(10.0, 42.0, dist)), uColor.a);
}`;

// a unit cube centred on the origin: 6 faces × 4 corners, with normals
function cube() {
  const P = [], N = [], X = [];
  const faces = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];
  for (const n of faces) {
    const [a, b] = n[0] ? [[0, 1, 0], [0, 0, 1]] : n[1] ? [[0, 0, 1], [1, 0, 0]] : [[1, 0, 0], [0, 1, 0]];
    const base = P.length / 3;
    for (const [s, t] of [[-1, -1], [1, -1], [1, 1], [-1, 1]]) {
      for (let k = 0; k < 3; k++) P.push(0.5 * (n[k] + s * a[k] + t * b[k]));
      N.push(...n);
    }
    X.push(base, base + 1, base + 2, base, base + 2, base + 3);
  }
  return { P: new Float32Array(P), N: new Float32Array(N), X: new Uint16Array(X) };
}

class Arena {
  constructor(canvas) {
    const gl = canvas.getContext('webgl2', { antialias: true, alpha: false });
    if (!gl) throw new Error('This browser has no WebGL2.');
    this.gl = gl;
    this.canvas = canvas;
    const sh = (type, src) => {
      const s = gl.createShader(type);
      gl.shaderSource(s, src); gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
      return s;
    };
    const p = gl.createProgram();
    gl.attachShader(p, sh(gl.VERTEX_SHADER, VS));
    gl.attachShader(p, sh(gl.FRAGMENT_SHADER, FS));
    gl.bindAttribLocation(p, 0, 'aPos');
    gl.bindAttribLocation(p, 1, 'aNor');
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p));
    this.p = p;
    this.u = {};
    for (const n of ['uVP', 'uM', 'uColor', 'uMode', 'uGlow', 'uEye', 'uFog']) this.u[n] = gl.getUniformLocation(p, n);
    const c = cube();
    this.vao = gl.createVertexArray();
    gl.bindVertexArray(this.vao);
    const buf = (data, loc) => {
      gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
      gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, 3, gl.FLOAT, false, 0, 0);
    };
    buf(c.P, 0); buf(c.N, 1);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, c.X, gl.STATIC_DRAW);
    this.count = c.X.length;
    this.fog = [0.035, 0.04, 0.07];
    // the skyline behind the ring: fixed, from a seeded hash
    this.city = [];
    let h = 2166136261;
    const rnd = () => { h ^= h << 13; h ^= h >>> 17; h ^= h << 5; return ((h >>> 0) % 10000) / 10000; };
    for (let i = 0; i < 70; i++) {
      const x = -26 + i * 0.75 + rnd() * 0.5;
      this.city.push({ x, z: -9 - rnd() * 10, w: 0.5 + rnd() * 1.2, h: 1.5 + rnd() * rnd() * 9, lit: rnd() });
    }
  }

  resize() {
    const dpr = Math.min(devicePixelRatio || 1, 2);
    const w = Math.round(this.canvas.clientWidth * dpr), h = Math.round(this.canvas.clientHeight * dpr);
    if (w && h && (this.canvas.width !== w || this.canvas.height !== h)) { this.canvas.width = w; this.canvas.height = h; }
  }

  begin(cam) {
    const { gl } = this;
    this.resize();
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.clearColor(...this.fog, 1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);
    gl.disable(gl.CULL_FACE);
    gl.useProgram(this.p);
    gl.bindVertexArray(this.vao);
    const asp = this.canvas.width / Math.max(1, this.canvas.height);
    const eye = [cam.at[0] + Math.sin(cam.yaw) * cam.dist, cam.at[1] + cam.lift, cam.at[2] + Math.cos(cam.yaw) * cam.dist];
    this.vp = mul(persp(asp < 1 ? 0.95 : 0.62, asp, 0.1, 100), lookAt(eye, cam.at));
    gl.uniformMatrix4fv(this.u.uVP, false, this.vp);
    gl.uniform3fv(this.u.uEye, eye);
    gl.uniform3fv(this.u.uFog, this.fog);
  }

  box(m, color, { glow = 0, mode = 0, alpha = 1 } = {}) {
    const { gl, u } = this;
    gl.uniformMatrix4fv(u.uM, false, m);
    gl.uniform4f(u.uColor, color[0], color[1], color[2], alpha);
    gl.uniform1f(u.uGlow, glow);
    gl.uniform1f(u.uMode, mode);
    gl.drawElements(gl.TRIANGLES, this.count, gl.UNSIGNED_SHORT, 0);
  }

  blend(on, additive = false) {
    const { gl } = this;
    if (on) { gl.enable(gl.BLEND); gl.blendFunc(gl.SRC_ALPHA, additive ? gl.ONE : gl.ONE_MINUS_SRC_ALPHA); gl.depthMask(false); }
    else { gl.disable(gl.BLEND); gl.depthMask(true); }
  }

  /** world → CSS pixels on the canvas */
  project(x, y, z) {
    const m = this.vp;
    const cx = m[0] * x + m[4] * y + m[8] * z + m[12], cy = m[1] * x + m[5] * y + m[9] * z + m[13];
    const cw = m[3] * x + m[7] * y + m[11] * z + m[15];
    return [(cx / cw * 0.5 + 0.5) * this.canvas.clientWidth, (0.5 - cy / cw * 0.5) * this.canvas.clientHeight];
  }

  stage(t) {
    // the floor, the ring's edge and the skyline
    this.box(sc(tr(I4(), 0, -0.05, -4), 80, 0.1, 60), [0.07, 0.075, 0.11], { mode: 1 });
    for (const b of this.city) {
      this.box(sc(tr(I4(), b.x, b.h / 2, b.z), b.w, b.h, b.w), [0.09, 0.1, 0.16]);
      if (b.lit > 0.55) {
        const flick = 0.5 + 0.5 * Math.sin(t * 0.7 + b.x);
        this.box(sc(tr(I4(), b.x, b.h * 0.6, b.z + b.w / 2 + 0.01), b.w * 0.6, b.h * 0.5, 0.02), [0.9, 0.6, 0.25], { glow: 0.3 + flick * 0.3, alpha: 1 });
      }
    }
    // ropes and corner posts
    for (const s of [-1, 1]) {
      this.box(sc(tr(I4(), s * 5.4, 0.7, -1.4), 0.18, 1.4, 0.18), [0.75, 0.75, 0.8]);
      this.box(sc(tr(I4(), s * 5.4, 0.7, 1.4), 0.18, 1.4, 0.18), [0.75, 0.75, 0.8]);
      this.box(sc(tr(I4(), s * 5.4, 1.15, 0), 0.04, 0.04, 2.8), COLORS[s < 0 ? 0 : 1], { glow: 0.6 });
    }
    this.box(sc(tr(I4(), 0, 1.15, -1.4), 10.8, 0.04, 0.04), [0.85, 0.85, 0.9], { glow: 0.2 });
  }
}

// ------------------------------------------------------------ the fighters

const STANCE = { lean: 0.12, y: 0, crouch: 0, fall: 0, shL: 0.95, elL: 1.75, shR: 0.55, elR: 2.1, hipL: 0.35, knL: -0.35, hipR: -0.25, knR: -0.25, spin: 0 };
const POSES = {
  punch: { lean: 0.3, shR: 1.6, elR: 0.05, shL: 0.6, elL: 1.9 },
  kick: { lean: -0.3, hipR: 1.55, knR: -0.05, hipL: -0.1, knL: -0.1, shL: 0.4, elL: 1.4, shR: 0.2, elR: 1.2 },
  sweep: { crouch: 0.45, lean: 0.25, hipR: 1.45, knR: -0.05, hipL: 1.2, knL: -2.2, shL: 1.2, elL: 1.2 },
  special: { lean: 0.25, shL: 1.55, elL: 0.1, shR: 1.55, elR: 0.1, hipL: 0.5, knL: -0.6, hipR: -0.45, knR: -0.1 },
  super: { y: 0.9, lean: -0.15, shR: 2.9, elR: 0.15, shL: 0.6, elL: 1.6, hipL: 0.9, knL: -1.4, hipR: 0.2, knR: -0.6 },
  hit: { lean: -0.5, shL: -0.3, elL: 0.6, shR: -0.2, elR: 0.5, hipL: 0.2, knL: -0.1 },
  block: { lean: 0.05, crouch: 0.15, shL: 1.9, elL: 2.5, shR: 1.8, elR: 2.6 },
  charge: { crouch: 0.2, lean: 0.05, shL: 0.35, elL: 1.2, shR: 0.35, elR: 1.2, hipL: 0.45, hipR: -0.45, knL: -0.4, knR: -0.4 },
  ko: { fall: -1.45, lean: -0.2, shL: 2.6, elL: 0.2, shR: 2.4, elR: 0.3, hipL: 0.3, knL: -0.2, hipR: 0.1 },
  win: { shR: 3.0, elR: 0.1, shL: 0.4, elL: 1.6, lean: -0.05 },
};
const mix = (a, b, t) => { const o = {}; for (const k in STANCE) o[k] = (a[k] ?? STANCE[k]) + ((b[k] ?? STANCE[k]) - (a[k] ?? STANCE[k])) * t; return o; };
const ease = (t) => (t <= 0 ? 0 : t >= 1 ? 1 : t * t * (3 - 2 * t));
const bump = (t, a, b, c) => (t < a ? 0 : t < b ? ease((t - a) / (b - a)) : t < c ? 1 - ease((t - b) / (c - b)) : 0);

function drawFighter(ar, x, face, pose, color, { glow = 0, flash = 0, time = 0 } = {}) {
  const skin = [0.93, 0.76, 0.62], dark = color.map((v) => v * 0.35), glove = [0.95, 0.95, 0.97];
  const o = { glow: glow + flash };
  const bob = Math.sin(time * 4) * 0.03 * (1 - Math.abs(pose.fall));
  const hipY = 0.95 - pose.crouch * 0.5 + pose.y + bob;
  let root = tr(I4(), x, 0, 0);
  root = sc(root, face, 1, 1); // (local +x is forward)
  root = ry(root, pose.spin);
  if (pose.fall) { root = tr(root, -0.4 * Math.abs(pose.fall) / 1.45, 0.12 * Math.abs(pose.fall), 0); root = rz(root, -pose.fall); root = tr(root, 0, 0, 0); }
  const hip = tr(root, 0, hipY, 0);
  // legs
  for (const [z, h, k] of [[-0.13, pose.hipL, pose.knL], [0.13, pose.hipR, pose.knR]]) {
    let m = rz(tr(hip, 0, 0, z), h);
    ar.box(sc(tr(m, 0, -0.23, 0), 0.17, 0.46, 0.17), dark, o);
    m = rz(tr(m, 0, -0.46, 0), k);
    ar.box(sc(tr(m, 0, -0.22, 0), 0.14, 0.44, 0.14), dark, o);
    ar.box(sc(tr(m, 0.07, -0.47, 0), 0.26, 0.08, 0.14), [0.15, 0.15, 0.18], o);
  }
  // torso, belt, head
  const torso = rz(hip, -pose.lean);
  ar.box(sc(tr(torso, 0, 0.05, 0), 0.26, 0.12, 0.42), [0.12, 0.12, 0.14], o);
  ar.box(sc(tr(torso, 0, 0.36, 0), 0.3, 0.55, 0.46), color, o);
  ar.box(sc(tr(torso, 0.02, 0.8, 0), 0.24, 0.26, 0.22), skin, o);
  ar.box(sc(tr(torso, 0.0, 0.9, 0), 0.26, 0.07, 0.25), color, { glow: 0.4 + o.glow }); // (the headband)
  // arms
  for (const [z, s, e] of [[-0.29, pose.shL, pose.elL], [0.29, pose.shR, pose.elR]]) {
    let m = rz(tr(torso, 0, 0.6, z), s);
    ar.box(sc(tr(m, 0, -0.15, 0), 0.13, 0.32, 0.13), color, o);
    m = rz(tr(m, 0, -0.3, 0), e);
    ar.box(sc(tr(m, 0, -0.14, 0), 0.11, 0.28, 0.11), skin, o);
    ar.box(sc(tr(m, 0, -0.32, 0), 0.17, 0.17, 0.17), glove, o);
  }
}

// ------------------------------------------------------------ playing a fight

const DUR = { round: 1.9, charge: 0.4, punch: 0.9, kick: 0.95, sweep: 0.95, special: 1.2, super: 1.5, final: 4 };
const IMPACT = { punch: 0.45, kick: 0.48, sweep: 0.5, special: 0.62, super: 0.62 };
const KO_EXTRA = 1.8;
const durOf = (m) => (DUR[m.kind] ?? 0.6) + (m.ko ? KO_EXTRA : 0);
const GAP = 1.3; // each fighter's distance from the centre at rest

let arena = null, fightState = null, raf = 0, lastT = 0, clock = 0, cur = 0, playing = false, speed = 2;
let hist = { gen: -1, upTo: 0 };
let cam = { yaw: 0, dist: 7.2, lift: 1.25, at: [0, 1.15, 0] };
let shownSnap = null, seen = -1, visible = true;
let roster = [];

function el(id) { return document.getElementById(id); }

/** Reads what has come in since the last look, and plays it into the fight. */
function pull() {
  const h = fightHistory(hist.gen === -1 ? 0 : hist.upTo);
  if (h.gen !== hist.gen) {
    // (another repository: start over)
    const fresh = fightHistory(0);
    hist = { gen: fresh.gen, upTo: 0, counts: new Map(), done: false, total: 0, repo: fresh.repo };
    if (fightState) backToPicker();
    return pull();
  }
  for (const c of h.commits) {
    hist.counts.set(c.author, (hist.counts.get(c.author) ?? 0) + 1);
    if (fightState) step(fightState, c);
  }
  hist.upTo = h.upTo;
  hist.total = h.total;
  hist.done = h.done;
  if (fightState && h.done) finish(fightState);
  if (h.commits.length || roster.length === 0) refreshRoster();
}

function refreshRoster() {
  const list = [...hist.counts.entries()].sort((a, b) => b[1] - a[1]).slice(0, 60);
  const same = list.length === roster.length && list.every(([n], i) => roster[i][0] === n);
  roster = list;
  for (const [k, sel] of [[0, el('gf-p1')], [1, el('gf-p2')]]) {
    if (!sel) continue;
    const keep = sel.value;
    if (!same || !sel.options.length) {
      sel.textContent = '';
      for (const [name] of list) sel.append(new Option(name, name));
    }
    list.forEach(([name, n], i) => { const op = sel.options[i]; if (op) op.textContent = `#${i + 1} ${name} · ${fmt.format(n)}`; });
    if (keep && list.some(([n]) => n === keep)) sel.value = keep;
    else if (list[k]) sel.value = list[k][0];
  }
  const ok = list.length >= 2;
  el('gf-fight').disabled = !ok || el('gf-p1').value === el('gf-p2').value;
  const status = hist.done ? `${fmt.format(hist.upTo)} commits, ${fmt.format(list.length === 60 ? hist.counts.size : list.length)} authors.`
    : `History loading: ${fmt.format(hist.upTo)} of about ${fmt.format(hist.total || hist.upTo)} commits (the fight replays as it comes in).`;
  el('gf-status').textContent = ok || hist.upTo ? status : 'Loading the history…';
}

function startFight() {
  const a = el('gf-p1').value, b = el('gf-p2').value;
  if (!a || !b || a === b) return;
  pull(); // (in step with what has come in; later commits come through pull)
  fightState = newFight(a, b);
  for (const c of fightHistory(0).commits.slice(0, hist.upTo)) step(fightState, c);
  if (hist.done) finish(fightState);
  cur = 0; clock = 0; shownSnap = null; seen = -1;
  playing = true;
  el('gf-name1').textContent = a;
  el('gf-name2').textContent = b;
  el('gf-pick').hidden = true;
  el('gf-controls').hidden = false;
  syncPlay();
}

function backToPicker() {
  fightState = null;
  playing = false;
  el('gf-pick').hidden = false;
  el('gf-controls').hidden = true;
  el('gf-announce').textContent = '';
  el('gf-caption').textContent = '';
  refreshRoster();
}

function syncPlay() {
  const b = el('gf-play');
  b.textContent = playing ? 'Pause' : 'Play';
  b.setAttribute('aria-pressed', String(playing));
}

function showHud(st) {
  const s = st ?? { hp: [HP, HP], score: [0, 0], meter: [0, 0], rounds: [0, 0], round: 1, commits: [0, 0] };
  const key = JSON.stringify(s);
  if (key === shownSnap) return;
  shownSnap = key;
  for (const k of [0, 1]) {
    const n = k + 1;
    el(`gf-hp${n}`).style.width = `${s.hp[k]}%`;
    el(`gf-trail${n}`).style.width = `${s.hp[k]}%`;
    el(`gf-hp${n}`).classList.toggle('low', s.hp[k] <= 25);
    el(`gf-meter${n}`).style.width = `${s.meter[k]}%`;
    el(`gf-meter${n}`).classList.toggle('full', s.meter[k] >= 100);
    el(`gf-score${n}`).textContent = String(s.score[k]).padStart(7, '0');
    el(`gf-wins${n}`).textContent = s.rounds[k] ? '★'.repeat(Math.min(s.rounds[k], 8)) + (s.rounds[k] > 8 ? ` ×${s.rounds[k]}` : '') : '';
    el(`gf-commits${n}`).textContent = `${fmt.format(s.commits[k])} commits`;
  }
}

const fmtDay = (ts) => new Date(ts * 1000).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
const short = (p) => (p.length > 38 ? '…' + p.slice(-37) : p);

function caption(m, names) {
  if (!m || !m.author) return '';
  const who = names[m.w], foe = names[1 - m.w];
  const said = m.msg ? `“${m.msg.length > 90 ? m.msg.slice(0, 89) + '…' : m.msg}”` : '';
  if (m.kind === 'charge') return `${who} commits · meter +${METER_PER_COMMIT}  ${said}`;
  const files = m.n ? `overwrote ${m.n === 1 ? 'a file' : `${fmt.format(m.n)} files`} of ${foe}’s${m.files[0] ? `: ${short(m.files[0])}${m.n > 1 ? ' …' : ''}` : ''}` : 'unleashes a full meter';
  const tag = { punch: 'PUNCH', kick: 'KICK', sweep: 'SWEEP (deleted)', special: 'COMMIT BLAST', super: 'SUPER' }[m.kind];
  return `${tag} · ${who} ${files} · −${m.dmg}${m.block ? ' (blocked)' : ''}  ${said}`;
}

function frame(now) {
  raf = 0;
  const dt = Math.min(0.1, (now - (lastT || now)) / 1000);
  lastT = now;
  if (!arena || !visible) return;
  pull();
  const f = fightState;
  const moves = f?.moves ?? [];
  if (f && playing && moves.length) {
    clock += dt * speed;
    while (cur < moves.length && clock >= durOf(moves[cur])) {
      if (cur === moves.length - 1) { clock = durOf(moves[cur]); break; }
      clock -= durOf(moves[cur]);
      cur++;
    }
  }
  const m = moves[cur];
  const t = m ? Math.min(1, clock / durOf(m)) : 0;
  const tSec = m ? clock : 0;
  const time = now / 1000;
  render(m, tSec, time, f);
  // HUD: the state before this move until it lands
  if (f) {
    const prev = moves.slice(0, cur).findLast((x) => x.st)?.st ?? null;
    const landed = m && (m.kind === 'round' || m.kind === 'final' || m.kind === 'charge' || tSec >= (IMPACT[m.kind] ?? 0) * DUR[m.kind]);
    showHud(landed ? m.st ?? prev : prev);
    const slider = el('gf-scrub');
    slider.max = String(Math.max(0, moves.length - 1));
    if (document.activeElement !== slider) slider.value = String(cur);
    if (m?.ts) el('gf-date').textContent = fmtDay(m.ts);
    else if (!m?.ts && moves[cur + 1]?.ts) el('gf-date').textContent = fmtDay(moves[cur + 1].ts);
    if (seen !== cur) { seen = cur; el('gf-caption').textContent = caption(m, f.names); }
    announce(m, tSec, f);
    const atEnd = cur === moves.length - 1 && t >= 1;
    el('gf-wait').hidden = !(atEnd && !f.over);
    el('gf-round').textContent = `ROUND ${m?.st?.round ?? m?.round ?? 1}`;
  } else {
    showHud(null);
  }
  raf = requestAnimationFrame(frame);
}

function announce(m, s, f) {
  const a = el('gf-announce');
  let text = '', cls = '';
  if (m?.kind === 'round') { text = s < 1.1 ? `ROUND ${m.round}` : s < 1.9 ? 'FIGHT!' : ''; cls = s < 1.1 ? '' : 'go'; }
  else if (m?.ko && s > DUR[m.kind]) { text = m.perfect ? 'PERFECT K.O.' : 'K.O.'; cls = 'ko'; }
  else if (m?.kind === 'final') {
    text = m.winner < 0 ? 'DRAW GAME' : `${f.names[m.winner]} WINS`;
    cls = 'win';
    el('gf-caption').textContent = m.winner < 0 ? 'Level on rounds and points.' : `on ${m.by} · ${m.st.rounds[0]}–${m.st.rounds[1]} rounds · ${fmt.format(m.st.score[0])} vs ${fmt.format(m.st.score[1])} points`;
  } else if (m?.kind === 'super' && s < 0.6) { text = 'SUPER!'; cls = 'super'; }
  if (a.textContent !== text) a.textContent = text;
  a.className = cls;
}

function render(m, s, time, f) {
  const ar = arena;
  // positions and poses
  const x = [-GAP, GAP], pose = [{ ...STANCE }, { ...STANCE }], glow = [0, 0], flash = [0, 0];
  let shake = 0, proj = null, sparks = null;
  const kind = m?.kind;
  if (kind && IMPACT[kind] !== undefined) {
    const w = m.w, o = 1 - w, face = w === 0 ? 1 : -1;
    const d = DUR[kind], t = Math.min(1, s / d), imp = IMPACT[kind];
    const reach = kind === 'kick' ? 1.35 : kind === 'sweep' ? 1.4 : 1.05;
    const ranged = kind === 'special' || kind === 'super' && m.n === 0;
    if (!ranged) x[w] = -face * GAP + (face * GAP - face * reach - -face * GAP) * bump(t, 0, imp * 0.7, 1.0);
    const strike = POSES[kind];
    pose[w] = mix(STANCE, strike, bump(t, imp * 0.55, imp, Math.min(1, imp + 0.35)));
    if (kind === 'super') pose[w] = mix(STANCE, strike, bump(t, 0.1, imp, 0.95));
    if (kind === 'super') glow[w] = 0.5 + 0.5 * Math.sin(time * 30);
    if (ranged) {
      const p = (t - imp * 0.4) / (imp * 0.6);
      if (p > 0 && p < 1) proj = { x: x[w] + face * 0.7 + (x[o] - x[w] - face * 1.1) * p, y: 1.45, w };
    }
    if (t >= imp) {
      const after = (t - imp) / (1 - imp);
      const kb = m.block ? 0.25 : 0.5 + m.dmg / 30;
      x[o] = x[o] + face * kb * ease(Math.min(1, after * 2.5)) * (m.ko ? 1 : 1 - ease(Math.max(0, after * 1.4 - 0.4)));
      if (m.block) pose[o] = mix(STANCE, POSES.block, bump(t, imp - 0.1, imp + 0.05, 1));
      else pose[o] = mix(STANCE, POSES.hit, m.ko ? 1 : bump(t, imp - 0.01, imp + 0.05, Math.min(1, imp + 0.4)));
      flash[o] = m.block ? 0 : Math.max(0, 1 - after * 5) * 1.2;
      shake = Math.max(0, 1 - after * 4) * (m.block ? 0.02 : 0.05 + m.dmg / 400);
      const sa = Math.max(0, after * d);
      if (sa < 0.35) sparks = { x: (x[o] + x[w]) / 2 + face * 0.15, y: kind === 'sweep' ? 0.35 : kind === 'kick' ? 1.1 : 1.45, a: sa / 0.35, block: m.block, seed: m.dmg + (m.ts | 0) };
      if (sa < 0.9 && !m.block) floatDamage(ar, x[o], m.dmg, sa / 0.9);
      else floatDamage(ar, 0, 0, 2);
    } else floatDamage(ar, 0, 0, 2);
    if (m.ko && s > d) {
      const k = Math.min(1, (s - d) / 0.8);
      pose[o] = mix(POSES.hit, POSES.ko, ease(k));
      x[o] += face * 0.6 * ease(k);
      pose[w] = mix(STANCE, POSES.win, ease(Math.min(1, (s - d) / 0.6)));
    }
  } else {
    floatDamage(ar, 0, 0, 2);
    if (kind === 'charge') {
      const w = m.w;
      const t = s / DUR.charge;
      pose[w] = mix(STANCE, POSES.charge, bump(t, 0, 0.3, 1));
      glow[w] = bump(t, 0, 0.3, 1) * 0.6;
    } else if (kind === 'final' && m.winner >= 0) {
      pose[m.winner] = mix(STANCE, POSES.win, ease(Math.min(1, s / 0.6)));
      pose[1 - m.winner] = mix(STANCE, POSES.ko, ease(Math.min(1, s / 0.8)));
      x[1 - m.winner] += (m.winner === 0 ? 1 : -1) * 0.4 * ease(Math.min(1, s / 0.8));
    } else if (kind === 'round' && s < 1.0) {
      // (walking in from the corners)
      const k = ease(s / 1.0);
      x[0] = -4 + (4 - GAP) * k;
      x[1] = 4 - (4 - GAP) * k;
    }
  }
  // the camera follows the fighters, a little shake on hits
  const mid = (x[0] + x[1]) / 2, span = Math.abs(x[1] - x[0]);
  cam.at = [mid * 0.8 + (Math.sin(time * 90) * shake), 1.15 + Math.cos(time * 77) * shake, 0];
  const dist = Math.max(5.6, 4.2 + span * 1.1);
  cam.dist += (dist - cam.dist) * 0.08;
  ar.begin(cam);
  ar.stage(time);
  for (const k of [0, 1]) drawFighter(ar, x[k], k === 0 ? 1 : -1, pose[k], COLORS[k], { glow: glow[k], flash: flash[k], time: time + k * 1.7 });
  // shadows, auras, projectile, sparks
  ar.blend(true);
  for (const k of [0, 1]) ar.box(sc(tr(I4(), x[k] - (k === 0 ? 1 : -1) * Math.abs(pose[k].fall) * 0.5, 0.005, 0), 0.9 + Math.abs(pose[k].fall) * 0.9, 0.01, 0.55), [0, 0, 0], { mode: 2, alpha: 0.45 / (1 + pose[k].y) });
  ar.blend(true, true);
  for (const k of [0, 1]) if (glow[k] > 0.05) {
    for (let r = 0; r < 3; r++) {
      const a = time * 3 + r * 2.1;
      ar.box(rz(ry(sc(tr(I4(), x[k], 1.1 + pose[k].y, 0), 1.0 + r * 0.15, 1.9 + r * 0.1, 0.9), a), 0.1), COLORS[k], { mode: 2, alpha: 0.05 * glow[k] });
    }
  }
  if (proj) {
    const c = COLORS[proj.w];
    for (let k = 0; k < 6; k++) {
      const back = (proj.w === 0 ? -1 : 1) * k * 0.14;
      const s2 = 0.34 - k * 0.045;
      ar.box(rx(ry(sc(tr(I4(), proj.x + back, proj.y, 0), s2, s2, s2), time * 9 + k), time * 7), k ? c : [1, 1, 1], { mode: 2, alpha: k ? 0.5 - k * 0.07 : 0.9 });
    }
  }
  if (sparks) {
    const n = sparks.block ? 8 : 14;
    for (let k = 0; k < n; k++) {
      const ang = (k / n) * Math.PI * 2 + sparks.seed;
      const r = 0.1 + sparks.a * (0.5 + ((k * 37) % 7) / 14);
      const s2 = 0.09 * (1 - sparks.a);
      ar.box(sc(tr(I4(), sparks.x + Math.cos(ang) * r * 0.6, sparks.y + Math.sin(ang) * r, Math.sin(ang * 3) * r * 0.5), s2, s2, s2),
        sparks.block ? [0.6, 0.8, 1] : [1, 0.85, 0.4], { mode: 2, alpha: 1 - sparks.a });
    }
  }
  ar.blend(false);
}

function floatDamage(ar, x, dmg, a) {
  const d = el('gf-dmg');
  if (a > 1) { if (!d.hidden) d.hidden = true; return; }
  const [px, py] = ar.project(x, 2.15 + a * 0.5, 0);
  d.hidden = false;
  d.textContent = `−${dmg}`;
  d.style.transform = `translate(${px}px, ${py}px) translate(-50%, -50%) scale(${1 + (1 - a) * 0.4})`;
  d.style.opacity = String(1 - a * a);
}

function kick() { if (!raf && visible) { lastT = 0; raf = requestAnimationFrame(frame); } }

function open() {
  el('gf-intro').hidden = true;
  el('gf-main').hidden = false;
  ensureHistory();
  if (!arena) {
    try { arena = new Arena(el('gf-canvas')); }
    catch (e) { el('gf-status').textContent = `gitFighter needs WebGL2: ${e.message}`; return; }
    initCamera();
  }
  pull();
  kick();
}

function initCamera() {
  const c = el('gf-canvas');
  let down = null;
  c.addEventListener('pointerdown', (e) => { down = { x: e.clientX, yaw: cam.yaw }; c.setPointerCapture(e.pointerId); });
  c.addEventListener('pointermove', (e) => { if (down) cam.yaw = Math.max(-1.1, Math.min(1.1, down.yaw - (e.clientX - down.x) * 0.006)); });
  c.addEventListener('pointerup', () => { down = null; });
  c.addEventListener('dblclick', () => { cam.yaw = 0; });
}

/** Wires the panel (index.html's #fight-panel). */
export function initFighter() {
  if (!el('fight-panel')) return;
  el('gf-open').addEventListener('click', open);
  el('gf-fight').addEventListener('click', startFight);
  el('gf-swap').addEventListener('click', () => {
    const a = el('gf-p1').value; el('gf-p1').value = el('gf-p2').value; el('gf-p2').value = a; refreshRoster();
  });
  for (const id of ['gf-p1', 'gf-p2']) el(id).addEventListener('change', refreshRoster);
  el('gf-play').addEventListener('click', () => {
    if (!fightState) return;
    const moves = fightState.moves;
    if (!playing && cur === moves.length - 1 && clock >= durOf(moves[cur]) && fightState.over) { cur = 0; clock = 0; }
    playing = !playing; syncPlay();
  });
  el('gf-speed').addEventListener('change', (e) => { speed = +e.target.value; });
  el('gf-scrub').addEventListener('input', (e) => { cur = +e.target.value; clock = 0; seen = -1; });
  el('gf-new').addEventListener('click', backToPicker);
  new IntersectionObserver((es) => { visible = es[0].isIntersecting; if (visible && arena) kick(); }).observe(el('gf-stage'));
  speed = +el('gf-speed').value;
}

/** A new repository: back to the panel's start. */
export function resetFighter() {
  fightState = null;
  playing = false;
  roster = [];
  hist = { gen: -1, upTo: 0 };
  if (!el('fight-panel')) return;
  el('gf-intro').hidden = false;
  el('gf-main').hidden = true;
  el('gf-pick').hidden = false;
  el('gf-controls').hidden = true;
  el('gf-announce').textContent = '';
  el('gf-caption').textContent = '';
}
