// gitFighter's sound: everything synthesised live with the Web Audio API (no files to download).
//
// - Fight sounds, from the moment the HUD reports: whooshes, punches, kicks, a sweep's slide,
//   charge-ups and energy blasts, block clangs (a metal clang when a robot takes the hit), the
//   K.O., the round bell, a victory fanfare; an announcer through the browser's speech, if it has one.
// - Each room's ambience: server fans and beeps, the basement's boiler and drips, a coffee shop's
//   chatter and cups, typing in the bedroom, the gaming PC's fans and clicky keys, wind and a
//   crowd on the rooftop (the crowd and the chatter react to the big hits).
// - Music: a loop made from a chord progression, with a style for each room (techno, dark, lo-fi,
//   synthwave, an arcade fight theme), scheduled a little ahead on the audio clock.
//
// Nothing plays until the visitor clicks (browsers need a gesture), and both can be switched off.

const KIND = ['round', 'charge', 'punch', 'kick', 'sweep', 'special', 'super', 'final'];
const DUR = { punch: 0.9, kick: 0.95, sweep: 0.95, special: 1.2, super: 1.5 };
const IMPACT = { punch: 0.45, kick: 0.48, sweep: 0.5, special: 0.62, super: 0.62 };
const KO_EXTRA = 1.8;

let ctx = null, master = null, sfxBus = null, ambBus = null, musicBus = null, noise = null;
let soundOn = true, musicOn = true, room = 0, active = false;
let ambience = null; // the running room ambience: { stop() }
let seq = null; // the music sequencer's state
const st = { idx: -1, impact: false, ko: false, fight: false, lastSfx: 0 };

function load(key, dflt) {
  try { const v = localStorage.getItem(key); return v == null ? dflt : v === '1'; } catch { return dflt; }
}
function save(key, on) {
  try { localStorage.setItem(key, on ? '1' : '0'); } catch { /* (private mode: this time only) */ }
}
soundOn = load('gitfighter-sound', true);
musicOn = load('gitfighter-music', true);

/** Starts the audio (on a click: browsers need one). */
export function audioStart() {
  if (!soundOn) return;
  try {
    if (!ctx) {
      ctx = new (window.AudioContext || window.webkitAudioContext)();
      const comp = ctx.createDynamicsCompressor();
      comp.threshold.value = -14;
      comp.ratio.value = 4;
      master = gain(0.8, comp);
      comp.connect(ctx.destination);
      sfxBus = gain(0.9, master);
      ambBus = gain(0.45, master);
      musicBus = gain(musicOn ? 0.32 : 0, master);
      // two seconds of white noise, for everything noisy
      noise = ctx.createBuffer(1, ctx.sampleRate * 2, ctx.sampleRate);
      const d = noise.getChannelData(0);
      for (let i = 0; i < d.length; i++) d[i] = Math.random() * 2 - 1;
    }
    if (ctx.state === 'suspended') ctx.resume();
    active = true;
    startRoom();
    startMusic();
  } catch { /* (no Web Audio: silent) */ }
}

/** The panel scrolled out of view, or the page hidden: everything pauses. */
export function audioPause(paused) {
  if (!ctx) return;
  if (paused) { ctx.suspend(); return; }
  if (soundOn && active) ctx.resume();
}

export function soundEnabled() { return soundOn; }
export function musicEnabled() { return musicOn; }

export function setSound(on) {
  soundOn = on;
  save('gitfighter-sound', on);
  if (!on) {
    if (ctx) ctx.suspend();
    if (window.speechSynthesis) speechSynthesis.cancel();
  } else audioStart();
}

export function setMusic(on) {
  musicOn = on;
  save('gitfighter-music', on);
  if (musicBus) musicBus.gain.setTargetAtTime(on ? 0.32 : 0, ctx.currentTime, 0.2);
}

/** The room changed: its ambience and its music. */
export function setRoom(i) {
  room = i;
  if (!ctx || !active) return;
  startRoom();
  startMusic();
}

// ------------------------------------------------------------ building blocks

function gain(v, to) {
  const g = ctx.createGain();
  g.gain.value = v;
  if (to) g.connect(to);
  return g;
}

/** An oscillator note: frequency (gliding to `to`), shape, start, length, peak, attack. */
function tone(freq, type, t, dur, peak, out, { to = null, attack = 0.005, detune = 0 } = {}) {
  const o = ctx.createOscillator();
  o.type = type;
  o.frequency.setValueAtTime(freq, t);
  if (to) o.frequency.exponentialRampToValueAtTime(Math.max(to, 1), t + dur);
  o.detune.value = detune;
  const g = gain(0, out);
  g.gain.setValueAtTime(0, t);
  g.gain.linearRampToValueAtTime(peak, t + attack);
  g.gain.exponentialRampToValueAtTime(0.0001, t + dur);
  o.connect(g);
  o.start(t);
  o.stop(t + dur + 0.05);
  return o;
}

/** A burst of filtered noise: filter type, its frequency (gliding to `to`), Q. */
function hiss(t, dur, peak, out, { type = 'bandpass', freq = 1000, to = null, q = 1, attack = 0.003 } = {}) {
  const src = ctx.createBufferSource();
  src.buffer = noise;
  src.playbackRate.value = 0.8 + Math.random() * 0.4;
  const f = ctx.createBiquadFilter();
  f.type = type;
  f.frequency.setValueAtTime(freq, t);
  if (to) f.frequency.exponentialRampToValueAtTime(Math.max(to, 20), t + dur);
  f.Q.value = q;
  const g = gain(0, out);
  g.gain.setValueAtTime(0, t);
  g.gain.linearRampToValueAtTime(peak, t + attack);
  g.gain.exponentialRampToValueAtTime(0.0001, t + dur);
  src.connect(f);
  f.connect(g);
  src.start(t, Math.random() * 1.5);
  src.stop(t + dur + 0.05);
}

// ------------------------------------------------------------ fight sounds

const sfx = {
  whoosh(t, size = 1) { hiss(t, 0.22 * size, 0.35, sfxBus, { freq: 600, to: 2600, q: 2.5, attack: 0.08 }); },
  punch(t, dmg) {
    const k = Math.min(1.5, 0.6 + dmg / 15);
    tone(160, 'sine', t, 0.18, 0.9 * k, sfxBus, { to: 45 });
    hiss(t, 0.09, 0.7 * k, sfxBus, { type: 'lowpass', freq: 2500, to: 300 });
    hiss(t, 0.03, 0.4, sfxBus, { type: 'highpass', freq: 3000 });
  },
  kick(t, dmg) {
    const k = Math.min(1.6, 0.7 + dmg / 14);
    tone(120, 'sine', t, 0.28, 1.0 * k, sfxBus, { to: 35 });
    hiss(t, 0.14, 0.8 * k, sfxBus, { type: 'lowpass', freq: 1800, to: 200 });
  },
  sweep(t, dmg) {
    hiss(t - 0.25, 0.3, 0.3, sfxBus, { freq: 400, to: 1200, q: 1.5, attack: 0.15 });
    sfx.kick(t, dmg);
  },
  charge(t, big = false) {
    tone(big ? 110 : 220, 'sawtooth', t, big ? 0.9 : 0.3, big ? 0.18 : 0.06, sfxBus, { to: big ? 880 : 660, attack: big ? 0.4 : 0.1 });
    tone(big ? 220 : 440, 'sine', t, big ? 0.9 : 0.3, big ? 0.2 : 0.08, sfxBus, { to: big ? 1760 : 990, attack: big ? 0.4 : 0.1 });
  },
  blast(t, dmg) {
    // (a deep boom with a crackle on top)
    tone(90, 'sine', t, 0.6, 1.1, sfxBus, { to: 30 });
    hiss(t, 0.5, 0.9, sfxBus, { type: 'lowpass', freq: 4000, to: 120 });
    hiss(t, 0.25, 0.4, sfxBus, { type: 'highpass', freq: 5000 });
    sfx.punch(t, dmg);
  },
  block(t) {
    hiss(t, 0.08, 0.5, sfxBus, { freq: 2200, q: 4 });
    tone(1250, 'triangle', t, 0.12, 0.15, sfxBus);
  },
  clang(t) {
    // (metal: inharmonic partials ringing)
    for (const [f, a] of [[523, 0.25], [1397, 0.15], [2093, 0.1], [3100, 0.06]]) tone(f, 'sine', t, 0.6, a, sfxBus, { attack: 0.001 });
  },
  ko(t) {
    tone(70, 'sine', t, 1.4, 1.2, sfxBus, { to: 25 });
    hiss(t, 1.2, 0.8, sfxBus, { type: 'lowpass', freq: 3000, to: 80 });
    for (const [i, f] of [392, 330, 262].entries()) tone(f, 'square', t + 0.5 + i * 0.22, 0.4, 0.07, sfxBus);
  },
  bell(t) {
    for (const [f, a] of [[880, 0.3], [1760, 0.12], [2640, 0.06]]) tone(f, 'sine', t, 1.6, a, sfxBus, { attack: 0.002 });
    for (const [f, a] of [[880, 0.3], [1760, 0.12]]) tone(f, 'sine', t + 0.35, 1.6, a, sfxBus, { attack: 0.002 });
  },
  stab(t) {
    // ("FIGHT!": a brass-like chord)
    for (const f of [220, 277, 330, 440]) tone(f, 'sawtooth', t, 0.5, 0.07, sfxBus, { attack: 0.02, detune: Math.random() * 10 - 5 });
  },
  fanfare(t) {
    const notes = [[523, 0, 0.16], [659, 0.16, 0.16], [784, 0.32, 0.16], [1047, 0.48, 0.7]];
    for (const [f, d, len] of notes) {
      tone(f, 'square', t + d, len, 0.08, sfxBus);
      tone(f / 2, 'triangle', t + d, len, 0.12, sfxBus);
    }
  },
};

/** A crowd's reaction (the rooftop, the coffee shop): a swell of voices. */
function cheer(t, size = 1) {
  if (room !== 5 && room !== 2) return;
  const peak = room === 5 ? 0.5 * size : 0.18 * size;
  for (const f of [500, 900, 1500]) hiss(t, 1.4 * size, peak / 2, ambBus, { freq: f, q: 0.8, attack: 0.15 });
}

let voices = null;
function say(text) {
  if (!soundOn || !window.speechSynthesis) return;
  try {
    speechSynthesis.cancel();
    const u = new SpeechSynthesisUtterance(text);
    voices ??= speechSynthesis.getVoices();
    const v = voices.find((x) => /en[-_](US|GB)/i.test(x.lang) && /male|daniel|alex|fred|google uk english male/i.test(x.name)) ?? voices.find((x) => /^en/i.test(x.lang));
    if (v) u.voice = v;
    u.pitch = 0.5;
    u.rate = 0.85;
    u.volume = 0.9;
    speechSynthesis.speak(u);
  } catch { /* (no speech: just the sounds) */ }
}

/**
 * Called every frame with the HUD (see Arena.hud): plays what has just happened. `names` are the
 * two fighters, `robot(name)` whether a fighter is a robot, `speed` the playback's.
 * Moving along by one move plays its sounds; a jump (the scrubber) plays nothing.
 */
export function audioFrame(h, names, robot, speed, playing) {
  if (!ctx || !soundOn || !active) return;
  const [i, , s, dur, kindN, w, , dmg, block, ko, perfect, round, winner] = h;
  const kind = KIND[kindN];
  const t = ctx.currentTime;
  const fast = speed >= 8;
  if (i !== st.idx) {
    const next = i === st.idx + 1;
    st.idx = i;
    st.impact = st.ko = st.fight = false;
    if (!next || !playing) { st.impact = st.ko = st.fight = true; return; }
    if (kind === 'round') {
      sfx.bell(t);
      say(`Round ${round}`);
    } else if (kind === 'final') {
      sfx.fanfare(t);
      cheer(t, 1.4);
      say(winner < 0 ? 'Draw game' : `${names[winner]} wins`);
    } else if (kind === 'charge') {
      if (!fast && Math.random() < 0.6) sfx.charge(t);
    } else if (kind === 'special' || kind === 'super') {
      sfx.charge(t, true);
      if (kind === 'super' && !fast) say('Super');
    } else if (kind in DUR && !fast) {
      sfx.whoosh(t + DUR[kind] * IMPACT[kind] * 0.4 / speed, kind === 'kick' ? 1.3 : 1);
    }
  }
  if (!playing) return;
  if (kind === 'round' && !st.fight && s >= 1.1) {
    st.fight = true;
    sfx.stab(t);
    say('Fight!');
  }
  if (kind in IMPACT && !st.impact && s >= DUR[kind] * IMPACT[kind]) {
    st.impact = true;
    // (at high speed, only the bigger blows, and not too many at once)
    if (fast && dmg < 8 && !ko) return;
    if (t - st.lastSfx < 0.04) return;
    st.lastSfx = t;
    const foe = names[1 - w];
    if (block) sfx.block(t);
    else if (kind === 'punch') sfx.punch(t, dmg);
    else if (kind === 'kick') sfx.kick(t, dmg);
    else if (kind === 'sweep') sfx.sweep(t, dmg);
    else sfx.blast(t, dmg);
    if (!block && robot(foe)) sfx.clang(t);
    if (!block && dmg >= 10) cheer(t, Math.min(1.2, dmg / 20));
  }
  if (ko && !st.ko && s >= dur - KO_EXTRA) {
    st.ko = true;
    sfx.ko(t);
    cheer(t, 1.5);
    say(perfect ? 'Perfect! K.O.' : 'K.O.');
  }
}

/** The fight was reset or jumped: forget where it was. */
export function audioReset() {
  st.idx = -1;
}

// ------------------------------------------------------------ room ambience

/** A loop of filtered noise, its loudness wavering. */
function bed(out, { type = 'lowpass', freq = 400, q = 0.7, level = 0.3, wobble = 0, rate = 0.1 }) {
  const src = ctx.createBufferSource();
  src.buffer = noise;
  src.loop = true;
  const f = ctx.createBiquadFilter();
  f.type = type;
  f.frequency.value = freq;
  f.Q.value = q;
  const g = gain(level, out);
  src.connect(f);
  f.connect(g);
  src.start();
  let lfo = null;
  if (wobble) {
    lfo = ctx.createOscillator();
    lfo.frequency.value = rate;
    const lg = gain(level * wobble);
    lfo.connect(lg);
    lg.connect(g.gain);
    lfo.start();
  }
  return () => { src.stop(); lfo?.stop(); };
}

function drone(out, freq, type, level) {
  const o = ctx.createOscillator();
  o.type = type;
  o.frequency.value = freq;
  const g = gain(level, out);
  o.connect(g);
  o.start();
  return () => o.stop();
}

/** Something now and then: `fn(t)` every `min`..`max` seconds while the room lasts. */
function every(min, max, fn) {
  let timer = 0, live = true;
  const go = () => {
    if (!live) return;
    if (ctx.state === 'running') fn(ctx.currentTime + 0.05);
    timer = setTimeout(go, (min + Math.random() * (max - min)) * 1000);
  };
  timer = setTimeout(go, min * 1000);
  return () => { live = false; clearTimeout(timer); };
}

function typing(t, keys, loud = 0.12, clicky = false) {
  let at = t;
  for (let k = 0; k < keys; k++) {
    at += 0.06 + Math.random() * 0.12;
    hiss(at, 0.03, loud * (0.6 + Math.random() * 0.6), ambBus, { type: 'highpass', freq: clicky ? 3500 : 2000 });
    if (clicky) tone(2500 + Math.random() * 800, 'square', at, 0.012, 0.015, ambBus);
  }
}

const ROOMS = [
  // server room: fans, a coil's whine, beeps
  () => [
    bed(ambBus, { freq: 260, level: 0.5, wobble: 0.1, rate: 0.3 }),
    bed(ambBus, { type: 'bandpass', freq: 1200, q: 0.5, level: 0.08 }),
    drone(ambBus, 7800, 'sine', 0.004),
    drone(ambBus, 120, 'sine', 0.05),
    every(3, 9, (t) => { const f = [880, 1320, 1760][Math.floor(Math.random() * 3)]; tone(f, 'square', t, 0.08, 0.03, ambBus); if (Math.random() < 0.4) tone(f, 'square', t + 0.14, 0.08, 0.03, ambBus); }),
  ],
  // basement: the boiler's rumble, drips, a knock in the pipes
  () => [
    bed(ambBus, { freq: 120, level: 0.55, wobble: 0.3, rate: 0.07 }),
    drone(ambBus, 50, 'sine', 0.06),
    every(1.5, 5, (t) => tone(1800 + Math.random() * 1400, 'sine', t, 0.18, 0.05, ambBus, { to: 900, attack: 0.001 })),
    every(8, 20, (t) => { for (let k = 0; k < 3; k++) { tone(90, 'sine', t + k * 0.18, 0.2, 0.25, ambBus, { to: 50 }); hiss(t + k * 0.18, 0.08, 0.15, ambBus, { type: 'lowpass', freq: 800 }); } }),
  ],
  // coffee shop: chatter, cups and spoons, the espresso machine
  () => [
    bed(ambBus, { type: 'bandpass', freq: 600, q: 0.6, level: 0.22, wobble: 0.4, rate: 0.23 }),
    bed(ambBus, { type: 'bandpass', freq: 1300, q: 0.8, level: 0.1, wobble: 0.5, rate: 0.37 }),
    every(1.5, 4.5, (t) => { const f = 2600 + Math.random() * 2000; tone(f, 'sine', t, 0.3, 0.035, ambBus, { attack: 0.001 }); tone(f * 1.51, 'sine', t, 0.2, 0.015, ambBus, { attack: 0.001 }); }),
    every(14, 30, (t) => hiss(t, 2.5, 0.12, ambBus, { type: 'highpass', freq: 3000, attack: 0.3 })),
    every(4, 10, (t) => typing(t, 4 + Math.floor(Math.random() * 8), 0.05)),
  ],
  // bedroom, 3 a.m.: the room's hush, a computer's fan, typing in bursts, a crackle
  () => [
    bed(ambBus, { freq: 500, level: 0.1 }),
    drone(ambBus, 98, 'sine', 0.02),
    every(2, 6, (t) => typing(t, 6 + Math.floor(Math.random() * 14), 0.1)),
    every(0.3, 1.2, (t) => hiss(t, 0.01, 0.06, ambBus, { type: 'highpass', freq: 4000 })),
  ],
  // gaming PC: big fans, a clicky keyboard, mouse clicks
  () => [
    bed(ambBus, { freq: 380, level: 0.35, wobble: 0.15, rate: 0.5 }),
    drone(ambBus, 147, 'sine', 0.02),
    every(1.5, 4, (t) => typing(t, 5 + Math.floor(Math.random() * 10), 0.12, true)),
    every(0.8, 2.5, (t) => { hiss(t, 0.015, 0.15, ambBus, { type: 'highpass', freq: 2500 }); hiss(t + 0.09, 0.015, 0.12, ambBus, { type: 'highpass', freq: 2500 }); }),
  ],
  // rooftop: the wind, the city below, the crowd murmuring
  () => [
    bed(ambBus, { type: 'bandpass', freq: 500, q: 0.4, level: 0.35, wobble: 0.6, rate: 0.08 }),
    bed(ambBus, { freq: 180, level: 0.2 }),
    bed(ambBus, { type: 'bandpass', freq: 900, q: 0.7, level: 0.07, wobble: 0.5, rate: 0.2 }),
    every(10, 25, (t) => { tone(440, 'square', t, 0.25, 0.012, ambBus); tone(554, 'square', t + 0.3, 0.3, 0.012, ambBus); }),
  ],
];

function startRoom() {
  if (ambience) ambience.forEach((stop) => { try { stop(); } catch { /* (already stopped) */ } });
  ambience = (ROOMS[room] ?? ROOMS[0])();
}

// ------------------------------------------------------------ music

const MINOR = [[0, 'm'], [8, 'M'], [3, 'M'], [10, 'M']]; // i VI III VII
const MAJOR = [[0, 'M7'], [9, 'm7'], [2, 'm7'], [7, '7']]; // Imaj7 vi7 ii7 V7
const TONES = { m: [0, 3, 7, 10], M: [0, 4, 7, 12], M7: [0, 4, 7, 11], m7: [0, 3, 7, 10], 7: [0, 4, 7, 10] };
// the rooms' styles: key (MIDI of the root), tempo, progression, swing, instruments
const STYLES = [
  { key: 45, bpm: 128, prog: MINOR, swing: 0, bass: 'square', arp: 'sawtooth', lead: false, four: true, pad: false, hats: 16 }, // techno
  { key: 40, bpm: 96, prog: MINOR, swing: 0, bass: 'sine', arp: 'triangle', lead: false, four: false, pad: true, hats: 8, sparse: true }, // dark
  { key: 53, bpm: 82, prog: MAJOR, swing: 0.62, bass: 'triangle', arp: 'triangle', lead: false, four: false, pad: true, hats: 8, soft: true }, // lo-fi
  { key: 50, bpm: 76, prog: MAJOR, swing: 0.62, bass: 'sine', arp: 'sine', lead: false, four: false, pad: true, hats: 8, soft: true }, // lo-fi, later
  { key: 48, bpm: 110, prog: MINOR, swing: 0, bass: 'sawtooth', arp: 'sawtooth', lead: true, four: false, pad: true, hats: 16 }, // synthwave
  { key: 50, bpm: 150, prog: MINOR, swing: 0, bass: 'square', arp: 'square', lead: true, four: false, pad: false, hats: 8 }, // arcade
];
const hz = (midi) => 440 * 2 ** ((midi - 69) / 12);

function drum(kind, t, soft) {
  const k = soft ? 0.5 : 1;
  if (kind === 'kick') { tone(140, 'sine', t, 0.25, 0.9 * k, musicBus, { to: 40 }); }
  else if (kind === 'snare') { hiss(t, 0.15, 0.4 * k, musicBus, { freq: 1800, q: 0.8 }); tone(190, 'triangle', t, 0.08, 0.2 * k, musicBus); }
  else hiss(t, 0.035, 0.12 * k, musicBus, { type: 'highpass', freq: 7000 });
}

function startMusic() {
  if (seq) clearInterval(seq.timer);
  const style = STYLES[room] ?? STYLES[0];
  // (a melody for the room, the same each time: a seeded walk through the chord tones)
  let r = 1234567 + room * 7919;
  const rnd = () => { r ^= r << 13; r ^= r >>> 17; r ^= r << 5; return ((r >>> 0) % 1000) / 1000; };
  const melody = Array.from({ length: 32 }, (_, i) => (i % 2 === 0 && rnd() < 0.7) || rnd() < 0.2 ? Math.floor(rnd() * 4) + (rnd() < 0.3 ? 4 : 0) : -1);
  seq = { step: 0, next: ctx.currentTime + 0.1, style, melody, timer: 0 };
  seq.timer = setInterval(schedule, 25);
}

function schedule() {
  if (!ctx || !seq || ctx.state !== 'running') return;
  const { style } = seq;
  const sixteenth = 60 / style.bpm / 4;
  while (seq.next < ctx.currentTime + 0.12) {
    const s = seq.step;
    const bar = Math.floor(s / 16) % 4;
    const pos = s % 16;
    // (swing: the off sixteenths late)
    const t = seq.next + (pos % 2 === 1 && style.swing ? (style.swing - 0.5) * sixteenth * 2 : 0);
    const [root, q] = style.prog[bar];
    const chord = TONES[q].map((x) => style.key + root + x);
    // drums
    if (style.four ? pos % 4 === 0 : pos === 0 || pos === 10 || (style.sparse ? false : pos === 8 && bar % 2 === 1)) drum('kick', t, style.soft);
    if (pos === 4 || pos === 12) drum('snare', t, style.soft);
    if (style.hats === 16 || pos % 2 === 0) if (!style.sparse || pos % 4 === 2) drum('hat', t, style.soft);
    // bass
    if (style.sparse ? pos % 8 === 0 : style.bpm > 120 ? pos % 2 === 0 : pos % 4 === 0 || pos === 14) {
      const n = chord[0] - 12 + (pos === 14 || pos === 6 && !style.sparse ? 7 : 0);
      tone(hz(n), style.bass, t, sixteenth * (style.sparse ? 6 : 1.8), style.soft ? 0.25 : 0.2, musicBus, { attack: 0.01 });
    }
    // the arpeggio
    if (!style.sparse || pos % 4 === 0) {
      const n = chord[(pos >> (style.bpm > 120 ? 0 : 1)) % chord.length] + 12;
      tone(hz(n), style.arp, t, sixteenth * 1.5, style.soft ? 0.05 : 0.035, musicBus, { attack: 0.004 });
    }
    // a pad at each chord change
    if (style.pad && pos === 0) for (const n of chord.slice(0, 3)) for (const d of [-7, 7]) tone(hz(n), 'sawtooth', t, sixteenth * 15, style.soft ? 0.02 : 0.015, musicBus, { attack: sixteenth * 4, detune: d });
    // the lead melody
    if (style.lead) {
      const m = seq.melody[s % 32];
      if (m >= 0) tone(hz(chord[m % 4] + 24 + (m >= 4 ? 12 : 0)), 'square', t, sixteenth * 1.8, 0.04, musicBus, { attack: 0.005 });
    }
    seq.step++;
    seq.next += sixteenth;
  }
}
