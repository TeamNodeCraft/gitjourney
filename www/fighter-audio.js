// gitFighter's sound: everything synthesised live with the Web Audio API (no files to download).
//
// - Fight sounds, from the moment the HUD reports: whooshes, punches, kicks, a sweep's slide,
//   charge-ups and energy blasts, blocks and hits that land on flesh (on a robot, metal: a tink, a clang), a body slammed into the
//   floor, the camera's lens cracking, the
//   K.O., the round bell, a victory fanfare and the crowd cheering as the confetti falls; an announcer (a voice made in Rust, core/src/voice.rs, the same everywhere)
//   (its words, in git's language, are www/fighter-calls.js: the banner shows the same).
// - Each room's own ambience, quiet under the fight: the server room's air conditioning, hard drives
//   and UPS beep; the basement's echoing drips, furnace and pipes; the café's grinder, steam wand,
//   till and door bell; a clock, crickets and a passing car at 3 a.m.; the gaming rig's fans, coil
//   whine, clicky keys and chat pings; gulls, a breeze and a far foghorn on the rooftop. (The café
//   cheers the big hits.)
// - Music: a tune for each room in its own style (techno, dark, lo-fi, synthwave, an arcade fight
//   theme), 32 bars in sections over two chord progressions, with now and then a frill of saw
//   chip arpeggio (as Martin Galway's C64 tunes had), scheduled a little ahead on the audio clock.
//
// Nothing plays until the visitor clicks (browsers need a gesture), and both can be switched off.

import { CALLS } from './fighter-calls.js';
import { commentaryBusy } from './fighter-commentary.js';

const KIND = ['round', 'charge', 'punch', 'kick', 'sweep', 'special', 'super', 'final', 'rebase', 'forcepush', 'revert', 'undo', 'hotfix', 'fumble'];
const DUR = { punch: 0.9, kick: 0.95, sweep: 0.95, special: 1.2, super: 1.5, rebase: 1.25, forcepush: 1.8, revert: 1.15 };
const IMPACT = { punch: 0.45, kick: 0.48, sweep: 0.5, special: 0.62, super: 0.62, rebase: 0.55, forcepush: 0.5, revert: 0.6 };
const KO_EXTRA = 1.8;

let ctx = null, master = null, sfxBus = null, ambBus = null, musicBus = null, noise = null;
let soundOn = true, musicOn = true, room = 0, active = false, unlockArmed = false;
// (an instant replay's slow motion: the fight's sounds slowed with it, lower and longer; no announcer)
let slow = 1;
let ambience = null; // the running room ambience: { stop() }
let seq = null; // the music sequencer's state
const st = { idx: -1, impact: false, ko: false, fight: false, confetti: false, talk: false, lastSfx: 0 };
// (the commentator's line for each move, if any: www/fighter-commentary.js, set per fight)
let talk = null;
// (when in the final scene the confetti starts coming down: core/src/fighter.rs, the final scene)
const CONFETTI_AT = 1.4;

function load(key, dflt) {
  try { const v = localStorage.getItem(key); return v == null ? dflt : v === '1'; } catch { return dflt; }
}
function save(key, on) {
  try { localStorage.setItem(key, on ? '1' : '0'); } catch { /* (private mode: this time only) */ }
}
soundOn = load('gitfighter-sound', true);
musicOn = load('gitfighter-music', true);

/** If the browser blocked autoplay (e.g. an auto-opened shared fight URL), resume on the first gesture. */
function armUnlock() {
  if (unlockArmed) return;
  unlockArmed = true;
  const unlock = () => {
    unlockArmed = false;
    window.removeEventListener('pointerdown', unlock, true);
    window.removeEventListener('keydown', unlock, true);
    if (active && (soundOn || musicOn) && ctx && ctx.state === 'suspended') {
      ctx.resume().catch(() => {});
    }
  };
  window.addEventListener('pointerdown', unlock, true);
  window.addEventListener('keydown', unlock, true);
}

/** Starts the audio (browsers need a user gesture; if blocked on auto-open, arms a first-gesture unlock). */
export function audioStart() {
  if (!soundOn && !musicOn) return;
  try {
    if (!ctx) {
      ctx = new (window.AudioContext || window.webkitAudioContext)();
      const comp = ctx.createDynamicsCompressor();
      comp.threshold.value = -14;
      comp.ratio.value = 4;
      master = gain(0.8, comp);
      comp.connect(ctx.destination);
      sfxBus = gain(soundOn ? 0.9 : 0, master);
      ambBus = gain(soundOn ? 0.2 : 0, master);
      musicBus = gain(musicOn ? 0.32 : 0, master);
      // two seconds of white noise, for everything noisy
      noise = ctx.createBuffer(1, ctx.sampleRate * 2, ctx.sampleRate);
      const d = noise.getChannelData(0);
      for (let i = 0; i < d.length; i++) d[i] = Math.random() * 2 - 1;
    }
    if (ctx.state === 'suspended') {
      ctx.resume().then(() => { if (ctx && ctx.state !== 'running') armUnlock(); }).catch(armUnlock);
      armUnlock();
    }
    if (!active) {
      active = true;
      startRoom();
      startMusic();
    }
    warmCrowd();
  } catch { /* (no Web Audio: silent) */ }
}
/** The crowd's two takes made while the page is idle (each tens of milliseconds in Rust, on this
 *  thread): not at the moment they're first wanted, the winner's confetti, a frame held while they
 *  were made. */
function warmCrowd() {
  const later = window.requestIdleCallback ?? ((f) => setTimeout(f, 200));
  for (const k of [0, 1]) if (!crowds[k]) later(() => { if (ctx && soundOn) crowdBuffer(k); });
}

/** The panel scrolled out of view, or the page hidden: everything pauses. */
export function audioPause(paused) {
  if (!ctx) return;
  if (paused) { ctx.suspend(); return; }
  if ((soundOn || musicOn) && active) ctx.resume();
}

export function soundEnabled() { return soundOn; }
export function musicEnabled() { return musicOn; }

export function setSound(on) {
  soundOn = on;
  save('gitfighter-sound', on);
  if (!on) {
    hush();
    if (sfxBus) sfxBus.gain.setTargetAtTime(0, ctx.currentTime, 0.05);
    if (ambBus) ambBus.gain.setTargetAtTime(0, ctx.currentTime, 0.05);
    if (!musicOn && ctx) ctx.suspend();
  } else {
    if (sfxBus) sfxBus.gain.setTargetAtTime(0.9, ctx.currentTime, 0.05);
    if (ambBus) ambBus.gain.setTargetAtTime(0.2, ctx.currentTime, 0.05);
    audioStart();
  }
}

export function setMusic(on) {
  musicOn = on;
  save('gitfighter-music', on);
  if (!on) {
    if (musicBus) musicBus.gain.setTargetAtTime(0, ctx.currentTime, 0.2);
    if (!soundOn && ctx) ctx.suspend();
  } else {
    if (musicBus) musicBus.gain.setTargetAtTime(0.32, ctx.currentTime, 0.2);
    audioStart();
  }
}

/** The room changed: its ambience and its music. */
/** The room whose ambience and music play (they follow the picture's: www/fighter.js sets both). */
export const audioScene = () => room;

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
  if (out === sfxBus && slow < 1) { freq *= slow; if (to) to *= slow; dur /= slow; attack /= slow; }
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
  if (out === sfxBus && slow < 1) { freq *= slow; if (to) to *= slow; dur /= slow; attack /= slow; }
  const src = ctx.createBufferSource();
  src.buffer = noise;
  src.playbackRate.value = (0.8 + Math.random() * 0.4) * (out === sfxBus ? slow : 1);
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
    // (a fist landing on a body: the thump, the smack of it on skin and cloth; nothing bright or
    // ringing, which sounded like metal)
    const k = Math.min(1.5, 0.6 + dmg / 15);
    tone(160, 'sine', t, 0.18, 0.9 * k, sfxBus, { to: 45 });
    hiss(t, 0.09, 0.7 * k, sfxBus, { type: 'lowpass', freq: 2500, to: 300 });
    hiss(t, 0.045, 0.45, sfxBus, { freq: 1100, to: 600, q: 0.9, attack: 0.002 });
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
  block(t, metal = false) {
    if (metal) {
      // (a robot's guard: a tink off metal)
      hiss(t, 0.08, 0.5, sfxBus, { freq: 2200, q: 4 });
      tone(1250, 'triangle', t, 0.12, 0.15, sfxBus);
      return;
    }
    // (a person's: the blow taken on the forearms, a dull slap and thud)
    tone(140, 'sine', t, 0.1, 0.5, sfxBus, { to: 70 });
    hiss(t, 0.06, 0.5, sfxBus, { type: 'lowpass', freq: 1400, to: 250 });
    hiss(t, 0.03, 0.25, sfxBus, { freq: 900, q: 0.8 });
  },
  slam(t, dmg) {
    // (thrown down flat on the floor: a deep body-thud with the boards rattling)
    sfx.kick(t, dmg + 8);
    tone(60, 'sine', t, 0.45, 1.0, sfxBus, { to: 28 });
    hiss(t + 0.02, 0.35, 0.5, sfxBus, { type: 'lowpass', freq: 900, to: 120 });
  },
  glass(t) {
    // (into the camera: a thud on the lens, then it cracking, shards tinkling down)
    tone(110, 'sine', t, 0.2, 0.8, sfxBus, { to: 50 });
    hiss(t, 0.05, 0.9, sfxBus, { type: 'highpass', freq: 3000 });
    hiss(t + 0.01, 0.4, 0.5, sfxBus, { freq: 5200, to: 2600, q: 1.5 });
    for (let i = 0; i < 9; i++) {
      const at = t + 0.04 + i * 0.035 + Math.random() * 0.05;
      tone(2600 + Math.random() * 3800, 'sine', at, 0.12, 0.05 + Math.random() * 0.05, sfxBus, { attack: 0.001 });
    }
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
  rewind(t) {
    // (a tape spun backwards: a wobbling glide down)
    const o = tone(1400, 'sawtooth', t, 0.5, 0.05, sfxBus, { to: 180, attack: 0.02 });
    const l = ctx.createOscillator(); l.frequency.value = 22; const lg = gain(120); l.connect(lg); lg.connect(o.frequency); l.start(t); l.stop(t + 0.55);
  },
  timewarp(t) {
    // (a rebase: a whoosh that runs backwards, swelling into the hit)
    hiss(t, 0.35, 0.3, sfxBus, { freq: 3000, to: 400, q: 3, attack: 0.3 });
    tone(220, 'sine', t, 0.4, 0.15, sfxBus, { to: 880, attack: 0.3 });
  },
  shockwave(t) {
    tone(55, 'sawtooth', t, 1.2, 0.25, sfxBus, { to: 30, attack: 0.05 });
    hiss(t, 1.0, 0.9, sfxBus, { type: 'lowpass', freq: 1500, to: 60 });
  },
  heal(t) {
    for (const [i, f] of [523, 659, 784, 1047].entries()) tone(f, 'sine', t + i * 0.07, 0.5, 0.06, sfxBus, { attack: 0.01 });
  },
  slip(t) {
    tone(1200, 'sine', t, 0.35, 0.06, sfxBus, { to: 300 });
    tone(110, 'sine', t + 0.35, 0.15, 0.4, sfxBus, { to: 60 });
    hiss(t + 0.35, 0.08, 0.3, sfxBus, { type: 'lowpass', freq: 900 });
  },
  fanfare(t) {
    const notes = [[523, 0, 0.16], [659, 0.16, 0.16], [784, 0.32, 0.16], [1047, 0.48, 0.7]];
    for (const [f, d, len] of notes) {
      tone(f, 'square', t + d, len, 0.08, sfxBus);
      tone(f / 2, 'triangle', t + d, len, 0.12, sfxBus);
    }
  },
};

/** The crowd going up as the confetti comes down for the winner (in every room): voices yelling and
 *  screaming, applause, the roar of the room (made in Rust, two takes kept, played in turn). */
const crowds = [];
let crowdTake = 0;
function crowdBuffer(k) {
  if (!synth) return null;
  crowds[k] ??= buffer(synth.crowd(6, 0x51A5 + k * 977));
  return crowds[k];
}
function crowd(t, size = 1, secs = 6) {
  const b = crowdBuffer(crowdTake++ % 2);
  if (!b) return;
  const src = ctx.createBufferSource();
  src.buffer = b;
  src.playbackRate.value = slow;
  if (slow < 1) secs /= slow;
  const g = gain(0, sfxBus);
  g.gain.setValueAtTime(0.0001, t);
  g.gain.linearRampToValueAtTime(0.75 * size, t + 0.05);
  // (a short one fades out early)
  if (secs < 6) { g.gain.setValueAtTime(0.75 * size, t + secs * 0.6); g.gain.linearRampToValueAtTime(0.0001, t + secs); }
  src.connect(g);
  src.start(t);
  src.stop(t + secs);
}
/** The coffee shop cheering a big hit: a short burst of the crowd. */
function cheer(t, size = 1) {
  if (room !== 2) return;
  crowd(t, 0.35 * size, 1.2 + size);
}


/** The voice and the crowd, made in Rust (core/src/voice.rs, through the wasm module): the same on
 *  every machine, unlike the browser's speech. Given by www/fighter.js once the module's loaded. */
let synth = null; // { speak(text) -> Float32Array, crowd(secs, seed) -> Float32Array, voice_rate() }
export function setVoice(v) { synth = v; }
let voiceBus = null;
// (the lines queued and playing: each waits for the one before to finish, none cut off; and when the
// last ends, on the audio clock)
let voiceSrcs = [];
let voiceEnd = 0;
/** Quiets the announcer: every line playing or queued. */
function hush() {
  for (const v of voiceSrcs) { try { v.stop(); } catch { /* (already over) */ } }
  voiceSrcs = [];
  voiceEnd = 0;
}
/** Samples as a buffer, ready to play. */
function buffer(pcm) {
  const b = ctx.createBuffer(1, pcm.length, synth.voice_rate());
  b.copyToChannel(pcm, 0);
  return b;
}
/** The announcer: Kokoro's voice made in Rust in a worker (www/voice-worker.js), each line asked for
 *  ahead (a fight's likely calls, as it starts: audioPrepare) and kept; only if it can't be had at all,
 *  the small Rust formant voice. Over the arena's PA (compressed, in a big hall),
 *  one call at a time. */
let voiceWorker = null, voiceReady = false, voiceFailed = false, voiceRate = 24000;
const lines = new Map(); // text -> AudioBuffer, or 'asked'
let wanted = null; // { text, at }: a call waiting for its line
/** A phone or tablet: the Kokoro model (90 MB, a few hundred MB of memory, its CPU flat out
 *  where WebGPU isn't in workers) left out; the light Rust voice says the calls. */
const PHONE = /iPhone|iPad|iPod|Android/i.test(navigator.userAgent) || (navigator.maxTouchPoints > 1 && /Macintosh/.test(navigator.userAgent));
function startVoice() {
  if (voiceWorker || voiceFailed) return;
  if (PHONE) { voiceFailed = true; return; }
  try {
    voiceWorker = new Worker(new URL('./voice-worker.js', import.meta.url), { type: 'module' });
  } catch { voiceFailed = true; return; }
  voiceWorker.onmessage = (e) => {
    const m = e.data;
    if (m.type === 'ready') {
      // (no GPU for it: on the CPU a line takes many seconds, the processor flat out the whole fight;
      // the light Rust voice instead)
      if (!m.gpu) { voiceFailed = true; voiceWorker.terminate(); voiceWorker = null; console.info('gitFighter: no WebGPU in workers here, so the light announcer voice'); return; }
      voiceReady = true;
      voiceRate = m.rate;
    }
    else if (m.type === 'error') { voiceFailed = true; console.warn('gitFighter: the announcer voice is unavailable:', m.message); }
    else if (m.type === 'said' && ctx) {
      const b = ctx.createBuffer(1, m.pcm.length, voiceRate);
      b.copyToChannel(m.pcm, 0);
      lines.set(m.text, b);
      // (the call it was wanted for, if it's still just now)
      if (wanted && wanted.text === m.text && ctx.currentTime - wanted.at < wanted.late) { const late = wanted.late - (ctx.currentTime - wanted.at); wanted = null; play(b, late); }
    } else if (m.type === 'failed') lines.delete(m.text);
  };
  voiceWorker.onerror = () => { voiceFailed = true; };
}
function ask(text, urgent = false) {
  if (!voiceWorker) return;
  // (asked already: only to hurry it along)
  if (lines.has(text)) { if (urgent && lines.get(text) === 'asked') voiceWorker.postMessage({ text, urgent }); return; }
  lines.set(text, 'asked');
  voiceWorker.postMessage({ text, urgent });
}
/** Starts the announcer's voice loading (the first time: the model from Hugging Face), as soon as
 *  gitFighter's open with its sound on, so it's ready by the first call. */
export function audioWarm() {
  if (soundOn) startVoice();
}
/** Resolves once `text`'s line is made (true), after `ms` without it, or at once if there's no voice
 *  to wait for (false): the fight's opening is held for it. */
export function audioReadyFor(text, ms) {
  return new Promise((resolve) => {
    if (!soundOn || voiceFailed || !text) { resolve(false); return; }
    startVoice();
    ask(text, true);
    const t0 = performance.now();
    const tick = () => {
      if (lines.get(text) instanceof AudioBuffer) resolve(true);
      else if (voiceFailed || !soundOn || performance.now() - t0 > ms) resolve(false);
      else setTimeout(tick, 100);
    };
    tick();
  });
}
/** Says `text` now (if it's made), resolving when it's been said (true), or at once if it can't be
 *  (false): the intro's opening line, said over the tale of the tape before the fight begins. */
export function audioSayNow(text) {
  return new Promise((resolve) => {
    const b = lines.get(text);
    if (!soundOn || !ctx || !(b instanceof AudioBuffer)) { resolve(false); return; }
    play(b, 30);
    setTimeout(() => resolve(true), Math.max(0, (voiceEnd - ctx.currentTime) * 1000) + 300);
  });
}
/** A fight's likely calls, asked for now so they're ready when it comes to them. */
export function audioPrepare(texts) {
  if (!soundOn) return;
  startVoice();
  for (const t of texts) ask(t);
}
/** Lines wanted before all the others (the opening, the round calls), in this order, at the front
 *  of the voice's queue. */
export function audioPrepareFirst(texts) {
  if (!soundOn) return;
  startVoice();
  for (const t of [...texts].reverse()) ask(t, true);
}
/** Plays a line after the one before it, if it can start within `late` seconds; else it's let go
 *  (a commentator's line is said at its moment or not at all). */
function play(buffer, late = 4) {
  if (!voiceBus) {
    voiceBus = ctx.createDynamicsCompressor();
    voiceBus.threshold.value = -20;
    voiceBus.knee.value = 8;
    voiceBus.ratio.value = 4;
    voiceBus.attack.value = 0.004;
    voiceBus.release.value = 0.18;
    voiceBus.connect(gain(1.15, sfxBus));
    const len = Math.floor(ctx.sampleRate * 1.6);
    const ir = ctx.createBuffer(2, len, ctx.sampleRate);
    for (let c = 0; c < 2; c++) {
      const d = ir.getChannelData(c);
      let lp = 0;
      for (let i = 0; i < len; i++) {
        const t = i / ctx.sampleRate;
        const env = t < 0.025 ? 0 : Math.exp(-(t - 0.025) / 0.38);
        lp += ((Math.random() * 2 - 1) - lp) * (0.55 - 0.4 * Math.min(1, t / 1.2));
        d[i] = lp * env;
      }
    }
    const hall = ctx.createConvolver();
    hall.buffer = ir;
    voiceBus.connect(hall);
    hall.connect(gain(0.22, sfxBus));
  }
  // (after the line before, a breath between; a backlog of more than a few seconds is let go rather
  // than said long after its moment)
  const now = ctx.currentTime;
  const at = Math.max(now + 0.02, voiceEnd + 0.15);
  if (at - now > late) return;
  const src = ctx.createBufferSource();
  src.buffer = buffer;
  src.connect(voiceBus);
  src.start(at);
  voiceEnd = at + buffer.duration;
  voiceSrcs.push(src);
  src.onended = () => { voiceSrcs = voiceSrcs.filter((v) => v !== src); };
}
function say(text, late = 1.5) {
  if (!soundOn || !ctx || slow < 1) return;
  startVoice();
  const b = lines.get(text);
  if (b instanceof AudioBuffer) { play(b, late); return; }
  if (!voiceFailed) {
    // (not made yet, or the voice still loading: played when it comes, if that's soon; the call's
    // asked for ahead of the others waiting)
    wanted = { text, at: ctx.currentTime, late };
    ask(text, true);
    return;
  }
  // (no Kokoro to be had: the formant voice)
  if (!synth) return;
  try {
    const pcm = synth.speak(text);
    if (pcm.length) play(buffer(pcm));
  } catch { /* (no voice: just the sounds) */ }
}

/** The fight's commentary, one entry per move (or null): see www/fighter-commentary.js. */
export function audioCommentary(list) {
  talk = list ?? null;
}

/**
 * Called every frame with the HUD (see Arena.hud): plays what has just happened. `names` are the
 * two fighters, `robot(name)` whether a fighter is a robot.
 * Moving along by one move plays its sounds; a jump (the scrubber) plays nothing.
 */
export function audioFrame(h, names, robot, playing, speed = 1) {
  if (!ctx || !soundOn || !active) return;
  slow = speed;
  const [i, , s, dur, kindN, w, , dmg, block, ko, perfect, round, winner] = h;
  const kind = KIND[kindN];
  const t = ctx.currentTime;
  // (while the commentator is saying something about this moment, its fixed calls keep quiet: one voice)
  const quiet = talk ? commentaryBusy(talk, i) : false;
  const fixed = (text) => { if (!quiet) say(text); };
  if (i !== st.idx && talk && voiceWorker) {
    // (the lines coming up in the next dozen moves made first, the nearest first of all, so each is
    // ready at its moment)
    for (let j = Math.min(talk.length - 1, i + 12); j > i; j--) {
      const c = talk[j];
      if (c && !(lines.get(c.text) instanceof AudioBuffer)) ask(c.text, true);
    }
  }
  if (i !== st.idx) {
    const next = i === st.idx + 1;
    st.idx = i;
    st.impact = st.ko = st.fight = st.confetti = st.talk = false;
    if (!next || !playing) {
      // (a jump, or paused: whatever the announcer was saying stops; this move's sounds aren't
      // played, but its commentator's line still is if its moment's still ahead)
      if (!next) hush();
      const c = talk?.[i];
      st.impact = st.ko = st.fight = st.confetti = true;
      st.talk = !(c && s < c.s);
      return;
    }
    if (kind === 'round') {
      sfx.bell(t);
      fixed(((h[36] ?? 2) > 2 ? CALLS.royal() : CALLS.round(round)).say);
    } else if (kind === 'final') {
      sfx.fanfare(t);
      fixed((winner < 0 ? CALLS.draw() : CALLS.winner(names[winner])).say);
    } else if (kind === 'charge') {
      if (Math.random() < 0.6) sfx.charge(t);
    } else if (kind === 'special' || kind === 'super') {
      sfx.charge(t, true);
      if (kind === 'super') fixed(CALLS.super().say);
    } else if (kind === 'forcepush') {
      sfx.charge(t, true);
      fixed(CALLS.forcepush().say);
    } else if (kind === 'rebase') {
      sfx.timewarp(t);
      fixed(CALLS.rebase().say);
    } else if (kind === 'revert') {
      sfx.rewind(t);
      fixed(CALLS.revert().say);
    } else if (kind === 'undo' || kind === 'hotfix') {
      sfx.heal(t);
      fixed((kind === 'undo' ? CALLS.undo() : CALLS.hotfix()).say);
    } else if (kind === 'fumble') {
      sfx.slip(t + 0.1);
      fixed(CALLS.fumble().say);
    } else if (kind in DUR) {
      sfx.whoosh(t + DUR[kind] * IMPACT[kind] * 0.4 / slow, kind === 'kick' ? 1.3 : 1);
    }
  }
  if (!playing) return;
  // (the commentator's line for this moment, once, at its point in the move; a jump (above) or a
  // pause past it says nothing)
  const c = talk?.[i];
  if (c && !st.talk && s >= c.s) {
    st.talk = true;
    // (at its moment, or within a beat of it; later than that it's not said)
    if (s < c.s + 0.6) say(c.text, 0.8);
  }
  // (the crowd going up as the confetti comes down)
  if (kind === 'final' && !st.confetti && s >= CONFETTI_AT) {
    st.confetti = true;
    crowd(t);
  }
  if (kind === 'round' && !st.fight && s >= 1.1) {
    st.fight = true;
    sfx.stab(t);
    fixed(CALLS.fight().say);
  }
  if (kind in IMPACT && !st.impact && s >= DUR[kind] * IMPACT[kind]) {
    st.impact = true;
    // (not too many at once)
    if (t - st.lastSfx < 0.04) return;
    st.lastSfx = t;
    // (whom the blow is aimed at: in the arena, the move's target, not simply 'the other one')
    const foe = names[h[65] ?? 1 - w] ?? '';
    const metal = robot(foe);
    if (block && h[31] > 0) sfx.whoosh(t - 0.05, 1.2);
    else if (block) sfx.block(t, metal);
    else if (h[66] === 3) { sfx.punch(t, dmg); sfx.glass(t); }
    else if (h[66] === 2) sfx.slam(t, dmg);
    else if (kind === 'punch') sfx.punch(t, dmg);
    else if (kind === 'kick') sfx.kick(t, dmg);
    else if (kind === 'sweep') sfx.sweep(t, dmg);
    else if (kind === 'rebase') sfx.punch(t, dmg + 4);
    else if (kind === 'forcepush') { sfx.shockwave(t); sfx.blast(t, dmg); }
    else sfx.blast(t, dmg);
    const combo = h[30] ?? 1;
    if (combo >= 3) fixed(CALLS.streak(combo).say);
    if (!block && metal) sfx.clang(t);
    if (!block && dmg >= 10) cheer(t, Math.min(1.2, dmg / 20));
  }
  if (ko && !st.ko && s >= dur - KO_EXTRA) {
    st.ko = true;
    sfx.ko(t);
    cheer(t, 1.5);
    // (the arena: the one wiped out is eliminated)
    fixed(((h[36] ?? 2) > 2 ? CALLS.eliminated(names[h[65] ?? 1 - w]) : CALLS.wipeOut(perfect)).say);
  }
}

/** The fight was reset or jumped: forget where it was. */
export function audioReset() {
  st.idx = -1;
  hush();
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

/** An echo for one room's sounds (a basement's drips): returns its input and how to remove it. */
function echo(delay, feedback, wet) {
  const input = gain(1, ambBus);
  const d = ctx.createDelay(1);
  d.delayTime.value = delay;
  const fb = gain(feedback);
  const out = gain(wet, ambBus);
  input.connect(d);
  d.connect(fb);
  fb.connect(d);
  d.connect(out);
  return [input, () => { input.disconnect(); d.disconnect(); fb.disconnect(); out.disconnect(); }];
}

/** A swell of filtered noise: up over `rise`, down over `fall` (a gust, a car passing, a furnace). */
function swell(t, rise, fall, peak, out, { type = 'bandpass', freq = 500, to = null, q = 0.6 } = {}) {
  const src = ctx.createBufferSource();
  src.buffer = noise;
  src.loop = true;
  const f = ctx.createBiquadFilter();
  f.type = type;
  f.Q.value = q;
  f.frequency.setValueAtTime(freq, t);
  if (to) f.frequency.exponentialRampToValueAtTime(to, t + rise + fall);
  const g = gain(0, out);
  g.gain.setValueAtTime(0.0001, t);
  g.gain.exponentialRampToValueAtTime(peak, t + rise);
  g.gain.exponentialRampToValueAtTime(0.0001, t + rise + fall);
  src.connect(f);
  f.connect(g);
  src.start(t, Math.random());
  src.stop(t + rise + fall + 0.1);
}

// Each room's own sound: a quiet bed, and the few things that make it that place.
const ROOMS = [
  // server room: the air conditioning's drone, fan blades beating, hard drives seeking, the UPS beeping
  () => [
    bed(ambBus, { freq: 140, level: 0.35, wobble: 0.15, rate: 0.13 }),
    bed(ambBus, { type: 'bandpass', freq: 900, q: 0.7, level: 0.05, wobble: 0.5, rate: 23 }),
    drone(ambBus, 60, 'sine', 0.03),
    drone(ambBus, 7400, 'sine', 0.0025),
    every(1.5, 4, (t) => { const n = 3 + Math.floor(Math.random() * 6); for (let k = 0; k < n; k++) hiss(t + k * (0.02 + Math.random() * 0.05), 0.006, 0.12, ambBus, { type: 'highpass', freq: 4500 }); }),
    every(22, 40, (t) => tone(2048, 'square', t, 0.12, 0.02, ambBus)),
  ],
  // basement: drips into a puddle (echoing), the furnace firing up now and then, a pipe's clank
  () => {
    const [drips, stopEcho] = echo(0.21, 0.35, 0.5);
    return [
      bed(ambBus, { freq: 90, level: 0.3, wobble: 0.2, rate: 0.05 }),
      stopEcho,
      every(0.9, 2.6, (t) => { const f = 1400 + Math.random() * 900; tone(f, 'sine', t, 0.09, 0.05, drips, { to: f * 1.6, attack: 0.001 }); }),
      every(25, 45, (t) => { tone(48, 'sine', t, 4.5, 0.12, ambBus, { attack: 0.6 }); swell(t, 0.5, 4.0, 0.12, ambBus, { type: 'lowpass', freq: 300 }); }),
      every(12, 28, (t) => { tone(310, 'triangle', t, 0.5, 0.05, ambBus, { attack: 0.001 }); tone(467, 'sine', t, 0.4, 0.03, ambBus, { attack: 0.001 }); }),
    ];
  },
  // coffee shop: a low murmur, cups, the grinder, the steam wand, the till, the door's bell
  () => [
    bed(ambBus, { type: 'bandpass', freq: 550, q: 0.7, level: 0.12, wobble: 0.35, rate: 0.21 }),
    every(2, 5, (t) => { const f = 2800 + Math.random() * 1800; tone(f, 'sine', t, 0.25, 0.02, ambBus, { attack: 0.001 }); }),
    every(25, 45, (t) => { tone(170, 'sawtooth', t, 2.6, 0.012, ambBus, { attack: 0.15 }); swell(t, 0.2, 2.4, 0.06, ambBus, { freq: 2200, q: 1.2 }); }),
    every(30, 55, (t) => swell(t, 0.4, 2.6, 0.05, ambBus, { type: 'highpass', freq: 3500 })),
    every(35, 70, (t) => { tone(2637, 'sine', t, 0.6, 0.025, ambBus, { attack: 0.001 }); tone(3136, 'sine', t + 0.12, 0.8, 0.02, ambBus, { attack: 0.001 }); }),
    every(40, 80, (t) => { tone(1319, 'sine', t, 1.2, 0.02, ambBus, { attack: 0.001 }); tone(1047, 'sine', t + 0.25, 1.4, 0.02, ambBus, { attack: 0.001 }); }),
  ],
  // bedroom at 3 a.m.: a clock ticking, crickets outside, a car passing now and then, typing
  () => {
    let tock = false;
    return [
      bed(ambBus, { freq: 400, level: 0.04 }),
      every(1, 1, (t) => { tock = !tock; hiss(t, 0.012, 0.05, ambBus, { freq: tock ? 2600 : 3400, q: 6 }); }),
      every(0.7, 2.2, (t) => { for (let c = 0; c < 3; c++) for (let p = 0; p < 4; p++) tone(4600, 'sine', t + c * 0.12 + p * 0.018, 0.012, 0.012, ambBus, { attack: 0.002 }); }),
      every(25, 50, (t) => swell(t, 2.5, 3.0, 0.05, ambBus, { type: 'lowpass', freq: 250, to: 600 })),
      every(5, 12, (t) => typing(t, 5 + Math.floor(Math.random() * 12), 0.05)),
    ];
  },
  // gaming PC: the rig's fans, its coil whine, a clicky keyboard, mouse clicks, a chat ping
  () => [
    bed(ambBus, { freq: 320, level: 0.14, wobble: 0.1, rate: 0.4 }),
    drone(ambBus, 6150, 'sine', 0.002),
    every(1.2, 3.5, (t) => typing(t, 4 + Math.floor(Math.random() * 8), 0.07, true)),
    every(0.8, 2.4, (t) => { hiss(t, 0.012, 0.08, ambBus, { type: 'highpass', freq: 2500 }); hiss(t + 0.08, 0.012, 0.06, ambBus, { type: 'highpass', freq: 2500 }); }),
    every(18, 40, (t) => { tone(880, 'sine', t, 0.18, 0.03, ambBus); tone(1320, 'sine', t + 0.1, 0.3, 0.03, ambBus); }),
  ],
  // rooftop over the bay: a breeze, the city's hum below, gulls, a foghorn far off
  () => [
    bed(ambBus, { freq: 170, level: 0.1 }),
    every(5, 12, (t) => swell(t, 1.5 + Math.random(), 2.5 + Math.random() * 2, 0.07, ambBus, { freq: 350 + Math.random() * 300, to: 650, q: 0.5 })),
    every(4, 11, (t) => { for (let k = 0; k < 1 + Math.floor(Math.random() * 3); k++) { const f = 1500 + Math.random() * 500; tone(f, 'sine', t + k * 0.35, 0.3, 0.012, ambBus, { to: f * 0.7, attack: 0.03 }); tone(f * 2.02, 'sine', t + k * 0.35, 0.25, 0.004, ambBus, { to: f * 1.4, attack: 0.03 }); } }),
    every(40, 75, (t) => { for (const f of [87, 116]) tone(f, 'sawtooth', t, 3.2, 0.018, ambBus, { attack: 0.6 }); }),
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
// the second progression, for the middle of each tune
const MINOR_B = [[5, 'm'], [8, 'M'], [10, 'M'], [0, 'm']]; // iv VI VII i
const MAJOR_B = [[5, 'M7'], [4, 'm7'], [2, 'm7'], [7, '7']]; // IVmaj7 iii7 ii7 V7
// the rooms' styles: key (MIDI of the root), tempo, progression, swing, instruments; and the saw
// frills' voice: how loud, how bright, how much vibrato, which octave (0: two above the key)
const STYLES = [
  { key: 45, bpm: 128, prog: MINOR, swing: 0, bass: 'square', arp: 'sawtooth', four: true, pad: false, hats: 16, lead: { peak: 0.081, bright: 1, vib: 1, oct: 0 } }, // techno
  { key: 40, bpm: 96, prog: MINOR, swing: 0, bass: 'sine', arp: 'triangle', four: false, pad: true, hats: 8, sparse: true, lead: { peak: 0.072, bright: 0.7, vib: 1.4, oct: 0 } }, // dark
  { key: 53, bpm: 82, prog: MAJOR, swing: 0.62, bass: 'triangle', arp: 'triangle', four: false, pad: true, hats: 8, soft: true, lead: { peak: 0.058, bright: 0.55, vib: 0.8, oct: -1 } }, // lo-fi
  { key: 50, bpm: 76, prog: MAJOR, swing: 0.62, bass: 'sine', arp: 'sine', four: false, pad: true, hats: 8, soft: true, lead: { peak: 0.054, bright: 0.5, vib: 0.8, oct: -1 } }, // lo-fi, later
  { key: 48, bpm: 110, prog: MINOR, swing: 0, bass: 'sawtooth', arp: 'sawtooth', four: false, pad: true, hats: 16, lead: { peak: 0.090, bright: 1.1, vib: 1.1, oct: 0 } }, // synthwave
  { key: 50, bpm: 150, prog: MINOR, swing: 0, bass: 'square', arp: 'square', four: false, pad: false, hats: 8, lead: { peak: 0.090, bright: 1.2, vib: 1, oct: 0 } }, // arcade (the rooftop)
];
const hz = (midi) => 440 * 2 ** ((midi - 69) / 12);

function drum(kind, t, soft) {
  const k = soft ? 0.5 : 1;
  if (kind === 'kick') { tone(140, 'sine', t, 0.25, 0.9 * k, musicBus, { to: 40 }); }
  else if (kind === 'snare') { hiss(t, 0.15, 0.4 * k, musicBus, { freq: 1800, q: 0.8 }); tone(190, 'triangle', t, 0.08, 0.2 * k, musicBus); }
  else hiss(t, 0.035, 0.12 * k, musicBus, { type: 'highpass', freq: 7000 });
}

// ---- the tune: each room's own, the same each time, 32 bars in sections: intro (4: drums light),
//   A (8), B (8: the other progression), breakdown (4: no kick, a pad), A again (8: a tone
//   higher). A drum fill ends each section. Over it, now and then, a frill: a held saw note
//   played as a fast chip arpeggio of its chord, as the C64 tunes did (Martin Galway's), at the
//   ends of phrases, and more of them in B.
function compose(style, seed) {
  let r = seed;
  const rnd = () => { r ^= r << 13; r ^= r >>> 17; r ^= r << 5; return ((r >>> 0) % 10000) / 10000; };
  const progB = style.prog === MINOR ? MINOR_B : MAJOR_B;
  const base = style.key + 24 + 12 * (style.lead.oct ?? 0);
  const song = [];
  const sec = (prog, n, opt) => { for (let i = 0; i < n; i++) song.push({ chord: prog[i % 4], ...opt, fill: false, lead: [] }); };
  sec(style.prog, 4, { drums: 'light', tr: 0 });
  sec(style.prog, 8, { drums: 'full', tr: 0, frills: true });
  sec(progB, 8, { drums: 'full', tr: 0, frills: true, chip: true });
  sec(progB, 4, { drums: 'none', tr: 0 });
  sec(style.prog, 8, { drums: 'full', tr: 2, frills: true });
  for (const k of [3, 11, 19, 23, 31]) song[k].fill = true;
  song.forEach((b, i) => {
    if (!b.frills) return;
    const end = i % 4 === 3;
    if (!(end ? rnd() < 0.8 : b.chip && i % 2 === 1 && rnd() < 0.5)) return;
    const [root, q] = b.chord;
    const minor3 = TONES[q][1] === 3;
    const arp = rnd() < 0.5 ? (minor3 ? [0, 3, 7, 12] : [0, 4, 7, 12]) : (minor3 ? [0, 7, 3, 12, 7, 3] : [0, 7, 4, 12, 7, 4]);
    // (on the chord, as high up as the lead's octave puts it; half a bar, or a whole one to end a section)
    const len = b.fill ? 12 : 8;
    b.lead.push({ pos: 16 - len, len, midi: base + root + (rnd() < 0.3 ? 12 : 0), glide: null, arp });
  });
  return song;
}

/** The saw lead, a note: two saws a little apart; a scoop up into it, or a glide from the note
 *  before; vibrato coming in once it's held; its filter closing as it sounds; a chip arpeggio
 *  (the chord's notes, a 32nd each) if it has one. */
function leadNote(t, midi, dur, out, { glide = null, arp = null, vib = 1, bright = 1, peak = 0.045 } = {}) {
  const f = hz(midi);
  const oscs = [0, 9].map((det) => {
    const o = ctx.createOscillator();
    o.type = 'sawtooth';
    o.detune.value = det;
    if (glide != null) {
      o.frequency.setValueAtTime(hz(glide), t);
      o.frequency.exponentialRampToValueAtTime(f, t + 0.06);
    } else {
      o.frequency.setValueAtTime(f * 0.96, t);
      o.frequency.exponentialRampToValueAtTime(f, t + 0.03);
    }
    if (arp) {
      const step = 0.042;
      for (let k = 0, at = t + 0.03; at < t + dur * 0.85; k++, at += step) o.frequency.setValueAtTime(f * 2 ** (arp[k % arp.length] / 12), at);
      o.frequency.setValueAtTime(f, t + dur * 0.85);
    }
    return o;
  });
  const lfo = ctx.createOscillator();
  lfo.frequency.value = 5.6;
  const depth = ctx.createGain();
  const late = Math.min(0.2, dur * 0.45);
  depth.gain.setValueAtTime(0, t);
  depth.gain.setValueAtTime(0, t + late);
  depth.gain.linearRampToValueAtTime(26 * vib, t + late + 0.25);
  lfo.connect(depth);
  const lp = ctx.createBiquadFilter();
  lp.type = 'lowpass';
  lp.Q.value = 3;
  lp.frequency.setValueAtTime(5500 * bright, t);
  lp.frequency.exponentialRampToValueAtTime(1500 * bright + 400, t + Math.min(dur, 0.5));
  const g = ctx.createGain();
  g.gain.setValueAtTime(0, t);
  g.gain.linearRampToValueAtTime(peak, t + 0.006);
  g.gain.setTargetAtTime(peak * 0.72, t + 0.01, 0.09);
  g.gain.setTargetAtTime(0, t + dur * 0.92, 0.03);
  g.connect(out);
  lp.connect(g);
  for (const o of oscs) { depth.connect(o.detune); o.connect(lp); o.start(t); o.stop(t + dur + 0.25); }
  lfo.start(t);
  lfo.stop(t + dur + 0.25);
}

function startMusic() {
  if (seq) { clearInterval(seq.timer); seq.stopEcho?.(); }
  const style = STYLES[room] ?? STYLES[0];
  const song = compose(style, 1234567 + room * 7919);
  const sixteenth = 60 / style.bpm / 4;
  // (the lead's bus, and its echo: a dotted eighth, fading, darker each time round)
  const lead = gain(1, musicBus);
  const d = ctx.createDelay(1);
  d.delayTime.value = sixteenth * 3;
  const fb = gain(0.32);
  const dark = ctx.createBiquadFilter();
  dark.type = 'lowpass';
  dark.frequency.value = 2400;
  const wet = gain(0.3, musicBus);
  lead.connect(d);
  d.connect(dark);
  dark.connect(fb);
  fb.connect(d);
  dark.connect(wet);
  const stopEcho = () => { for (const n of [lead, d, fb, dark, wet]) n.disconnect(); };
  seq = { step: 0, next: ctx.currentTime + 0.1, style, song, lead, stopEcho, timer: 0 };
  seq.timer = setInterval(schedule, 25);
}

function schedule() {
  if (!ctx || !seq || ctx.state !== 'running') return;
  if (seq.next < ctx.currentTime - 0.2) seq.next = ctx.currentTime + 0.05;
  const { style, song } = seq;
  const sixteenth = 60 / style.bpm / 4;
  while (seq.next < ctx.currentTime + 0.35) {
    const s = seq.step;
    const b = song[Math.floor(s / 16) % song.length];
    const pos = s % 16;
    // (swing: the off sixteenths late)
    const t = seq.next + (pos % 2 === 1 && style.swing ? (style.swing - 0.5) * sixteenth * 2 : 0);
    const [root, q] = b.chord;
    const chord = TONES[q].map((x) => style.key + b.tr + root + x);
    // drums: all of them, light (no snare), or only the hats; a fill to end a section
    if (b.drums !== 'none' && (style.four ? pos % 4 === 0 : pos === 0 || pos === 10 || (style.sparse ? false : pos === 8 && s % 32 >= 16))) drum('kick', t, style.soft);
    if (b.drums === 'full' && (pos === 4 || pos === 12) && !(b.fill && pos === 12)) drum('snare', t, style.soft);
    if (b.fill && pos >= 12 && (style.bpm > 100 || pos % 2 === 0)) drum('snare', t, true);
    if (style.hats === 16 || pos % 2 === 0) if (!style.sparse || pos % 4 === 2) drum('hat', t, style.soft || b.drums === 'none');
    // bass
    if (style.sparse || b.drums === 'none' ? pos % 8 === 0 : style.bpm > 120 ? pos % 2 === 0 : pos % 4 === 0 || pos === 14) {
      const n = chord[0] - 12 + (pos === 14 || pos === 6 && !style.sparse ? 7 : 0);
      tone(hz(n), style.bass, t, sixteenth * (style.sparse || b.drums === 'none' ? 6 : 1.8), style.soft ? 0.25 : 0.2, musicBus, { attack: 0.01 });
    }
    // the arpeggio
    if (!style.sparse || pos % 4 === 0) {
      const n = chord[(pos >> (style.bpm > 120 ? 0 : 1)) % chord.length] + 12;
      tone(hz(n), style.arp, t, sixteenth * 1.5, style.soft ? 0.05 : 0.035, musicBus, { attack: 0.004 });
    }
    // a pad at each chord change
    if ((style.pad || b.drums === 'none') && pos === 0) for (const n of chord.slice(0, 3)) for (const d of [-7, 7]) tone(hz(n), 'sawtooth', t, sixteenth * 15, style.soft ? 0.02 : 0.015, musicBus, { attack: sixteenth * 4, detune: d });
    // the lead
    for (const n of b.lead) {
      if (n.pos !== pos) continue;
      const L = style.lead;
      leadNote(t, n.midi + b.tr, n.len * sixteenth * 0.96, seq.lead, { arp: n.arp, vib: L.vib, bright: L.bright, peak: L.peak * 0.75 });
    }
    seq.step++;
    seq.next += sixteenth;
  }
}
