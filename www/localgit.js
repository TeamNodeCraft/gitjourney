// Reads a local git repository in the browser: the folder the visitor picks (or drops), read on
// this computer, nothing uploaded. Only git's own data is read (.git: HEAD, refs, and the commit
// and tree objects, loose or packed); never the project's files.
//
// The history comes out as the playback takes it: every commit reachable from HEAD that isn't a
// merge (as in git log), oldest first, each with the files it added, changed or deleted against
// its first parent (renames are a deletion and an addition, as without rename detection).

/** A picked folder as git's files: { file(path) → File | null, list(dir) → names }, at its .git. */
export async function gitDirFromHandle(dir) {
  // (the folder itself may be the git dir: a bare repository, or the .git folder picked directly)
  const isGitDir = async (h) => { try { await h.getFileHandle('HEAD'); await h.getDirectoryHandle('objects'); return true; } catch { return false; } };
  let g = null;
  try { g = await dir.getDirectoryHandle('.git'); } catch {}
  if (!g) {
    try {
      await dir.getFileHandle('.git');
      throw new Error('This folder is a git worktree or submodule (its .git is a file pointing elsewhere): open the main repository instead.');
    } catch (e) { if (e.message?.startsWith('This folder')) throw e; }
    if (await isGitDir(dir)) g = dir;
  }
  if (!g) throw new Error('This folder is not a git repository (it has no .git folder).');
  const walk = async (path) => {
    let h = g;
    const parts = path.split('/').filter(Boolean);
    for (const p of parts.slice(0, -1)) h = await h.getDirectoryHandle(p);
    return { h, name: parts[parts.length - 1] };
  };
  return {
    name: dir.name,
    handle: dir, // (the picked folder: a browser that can, remembers it, to open it again by name)
    async file(path) {
      try { const { h, name } = await walk(path); return await (await h.getFileHandle(name)).getFile(); } catch { return null; }
    },
    async list(path) {
      try {
        let h = g;
        for (const p of path.split('/').filter(Boolean)) h = await h.getDirectoryHandle(p);
        const out = [];
        for await (const [n] of h.entries()) out.push(n);
        return out;
      } catch { return []; }
    },
  };
}

/** A folder from a file input (webkitdirectory) or a drop: its files by path, at its .git. */
export function gitDirFromFiles(files) {
  const all = [...files];
  if (!all.length) throw new Error('That folder is empty.');
  const root = (all[0].webkitRelativePath || all[0].relPath || all[0].name).split('/')[0];
  const map = new Map();
  let prefix = null;
  for (const f of all) {
    const p = f.webkitRelativePath || f.relPath || f.name;
    const i = p.indexOf('/.git/');
    if (i >= 0) { prefix ??= p.slice(0, i + 6); if (p.startsWith(prefix)) map.set(p.slice(prefix.length), f); }
  }
  if (!map.size) {
    // (a bare repository, or the .git folder itself)
    for (const f of all) { const p = f.webkitRelativePath || f.relPath || f.name; map.set(p.slice(root.length + 1), f); }
    if (!map.has('HEAD') || ![...map.keys()].some((k) => k.startsWith('objects/'))) throw new Error('This folder is not a git repository (it has no .git folder).');
  }
  return {
    name: root,
    async file(path) { return map.get(path) ?? null; },
    async list(path) {
      const d = path.endsWith('/') ? path : `${path}/`;
      const out = new Set();
      for (const k of map.keys()) if (k.startsWith(d)) out.add(k.slice(d.length).split('/')[0]);
      return [...out];
    },
  };
}

/** A dropped folder (DataTransfer) as files with their paths, for gitDirFromFiles; only its .git
 *  is read (and the folder's top level, to find it). */
export async function filesFromDrop(item) {
  const entry = item.webkitGetAsEntry?.();
  if (!entry || !entry.isDirectory) throw new Error('Drop a folder: the repository’s folder.');
  const out = [];
  const read = (dir) => new Promise((resolve, reject) => {
    const r = dir.createReader(), got = [];
    const more = () => r.readEntries((es) => { if (!es.length) resolve(got); else { got.push(...es); more(); } }, reject);
    more();
  });
  const fileOf = (e) => new Promise((resolve, reject) => e.file(resolve, reject));
  const walk = async (dir, path, deep) => {
    for (const e of await read(dir)) {
      const p = `${path}/${e.name}`;
      if (e.isDirectory) { if (deep || e.name === '.git') await walk(e, p, true); }
      else if (deep || e.name === 'HEAD') { const f = await fileOf(e); f.relPath = p; out.push(f); }
    }
  };
  await walk(entry, entry.name, false);
  if (!out.length) throw new Error('This folder is not a git repository (it has no .git folder).');
  return out;
}

// ------------------------------------------------------------ objects

const TYPES = { 1: 'commit', 2: 'tree', 3: 'blob', 4: 'tag', 6: 'ofs', 7: 'ref' };
const dec = new TextDecoder();
const hex = (b, o = 0) => { let s = ''; for (let i = o; i < o + 20; i++) s += b[i].toString(16).padStart(2, '0'); return s; };

async function inflate(bytes) {
  const s = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('deflate'));
  return new Uint8Array(await new Response(s).arrayBuffer());
}

/** Git's delta format: the target from its base (copies from it, and inserted bytes). */
function applyDelta(base, d) {
  let i = 0;
  const varint = () => { let v = 0, s = 0, c; do { c = d[i++]; v |= (c & 0x7f) << s; s += 7; } while (c & 0x80); return v; };
  varint(); // (the base's size)
  const out = new Uint8Array(varint());
  let o = 0;
  while (i < d.length) {
    const op = d[i++];
    if (op & 0x80) {
      let off = 0, size = 0;
      if (op & 1) off |= d[i++]; if (op & 2) off |= d[i++] << 8; if (op & 4) off |= d[i++] << 16; if (op & 8) off |= d[i++] * 0x1000000;
      if (op & 16) size |= d[i++]; if (op & 32) size |= d[i++] << 8; if (op & 64) size |= d[i++] << 16;
      if (!size) size = 0x10000;
      out.set(base.subarray(off, off + size), o); o += size;
    } else if (op) {
      out.set(d.subarray(i, i + op), o); o += op; i += op;
    } else throw new Error('A corrupt delta in a pack.');
  }
  return out;
}

class Pack {
  constructor(idx, pack) { this.pack = pack; this.idxBytes = idx; this.whole = null; }

  async open() {
    const b = this.idxBytes;
    const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
    if (v.getUint32(0) !== 0xff744f63 || v.getUint32(4) !== 2) throw new Error('A pack index git no longer writes (not version 2).');
    this.n = v.getUint32(8 + 255 * 4);
    this.fan = 8;
    this.shas = 8 + 256 * 4;
    const offs = this.shas + this.n * 24; // (after the shas and the CRCs)
    const large = offs + this.n * 4;
    this.offsets = new Float64Array(this.n);
    for (let k = 0; k < this.n; k++) {
      const x = v.getUint32(offs + k * 4);
      this.offsets[k] = x & 0x80000000 ? Number(v.getBigUint64(large + (x & 0x7fffffff) * 8)) : x;
    }
    this.sorted = Float64Array.from(this.offsets).sort();
    this.v = v;
    // (a pack small enough is read whole: one read instead of one per object)
    if (this.pack.size <= 384 * 1024 * 1024) this.whole = new Uint8Array(await this.pack.arrayBuffer());
  }

  /** The offset of `sha` in this pack, or -1. */
  find(sha) {
    const b = this.idxBytes;
    const first = parseInt(sha.slice(0, 2), 16);
    let lo = first ? this.v.getUint32(this.fan + (first - 1) * 4) : 0, hi = this.v.getUint32(this.fan + first * 4);
    const want = new Uint8Array(20);
    for (let k = 0; k < 20; k++) want[k] = parseInt(sha.slice(k * 2, k * 2 + 2), 16);
    while (lo < hi) {
      const mid = (lo + hi) >> 1, at = this.shas + mid * 20;
      let c = 0;
      for (let k = 0; k < 20 && !c; k++) c = b[at + k] - want[k];
      if (!c) return this.offsets[mid];
      if (c < 0) lo = mid + 1; else hi = mid;
    }
    return -1;
  }

  async bytes(start, end) {
    if (this.whole) return this.whole.subarray(start, end);
    return new Uint8Array(await this.pack.slice(start, end).arrayBuffer());
  }

  /** The object at `off`: { type, data }, its delta resolved. */
  async at(off, repo) {
    const hit = repo.byOffset.get(this)?.get(off);
    if (hit) return hit;
    // (it ends where the next object starts, or at the pack's trailing checksum)
    let lo = 0, hi = this.sorted.length;
    while (lo < hi) { const m = (lo + hi) >> 1; if (this.sorted[m] <= off) lo = m + 1; else hi = m; }
    const end = lo < this.sorted.length ? this.sorted[lo] : this.pack.size - 20;
    const b = await this.bytes(off, end);
    let i = 0, c = b[i++];
    const type = (c >> 4) & 7;
    while (c & 0x80) c = b[i++];
    let obj;
    if (type === 6) {
      c = b[i++];
      let rel = c & 0x7f;
      while (c & 0x80) { c = b[i++]; rel = ((rel + 1) * 128) + (c & 0x7f); }
      const base = await this.at(off - rel, repo);
      obj = { type: base.type, data: applyDelta(base.data, await inflate(b.subarray(i))) };
    } else if (type === 7) {
      const base = await repo.read(hex(b, i));
      i += 20;
      obj = { type: base.type, data: applyDelta(base.data, await inflate(b.subarray(i))) };
    } else {
      obj = { type: TYPES[type], data: await inflate(b.subarray(i)) };
    }
    // (kept for delta bases: trees and commits are small; a few thousand at most)
    let m = repo.byOffset.get(this);
    if (!m) repo.byOffset.set(this, (m = new Map()));
    if (m.size > 4000) m.clear();
    if (obj.type !== 'blob') m.set(off, obj);
    return obj;
  }
}

class Repo {
  constructor(fs) { this.fs = fs; this.packs = []; this.byOffset = new Map(); }

  async open() {
    const names = await this.fs.list('objects/pack');
    for (const n of names.filter((x) => x.endsWith('.idx'))) {
      const idx = await this.fs.file(`objects/pack/${n}`);
      const pack = await this.fs.file(`objects/pack/${n.slice(0, -4)}.pack`);
      if (!idx || !pack) continue;
      const p = new Pack(new Uint8Array(await idx.arrayBuffer()), pack);
      await p.open();
      this.packs.push(p);
    }
  }

  /** An object by its sha: { type, data }, or null when this repository doesn't have it. */
  async read(sha) {
    for (const p of this.packs) {
      const off = p.find(sha);
      if (off >= 0) return p.at(off, this);
    }
    const f = await this.fs.file(`objects/${sha.slice(0, 2)}/${sha.slice(2)}`);
    if (!f) return null;
    const raw = await inflate(new Uint8Array(await f.arrayBuffer()));
    const nul = raw.indexOf(0);
    return { type: dec.decode(raw.subarray(0, nul)).split(' ')[0], data: raw.subarray(nul + 1) };
  }

  /** HEAD's commit sha (through its branch, loose or in packed-refs), and the branch's name. */
  async head() {
    const h = await this.fs.file('HEAD');
    if (!h) throw new Error('This repository has no HEAD.');
    const text = (await h.text()).trim();
    if (/^[0-9a-f]{40}$/.test(text)) return { sha: text, branch: null };
    const ref = text.replace(/^ref:\s*/, '');
    const branch = ref.replace(/^refs\/heads\//, '');
    const loose = await this.fs.file(ref);
    if (loose) return { sha: (await loose.text()).trim(), branch };
    const packed = await this.fs.file('packed-refs');
    if (packed) for (const l of (await packed.text()).split('\n')) { const [sha, name] = l.split(' '); if (name === ref) return { sha, branch }; }
    throw new Error(`The current branch (${branch}) has no commits yet.`);
  }

  /** The tags: [{ name, sha (of what it tags, a commit), ts (the tag's date, or its commit's) }]. */
  async tags() {
    const refs = new Map();
    const packed = await this.fs.file('packed-refs');
    if (packed) {
      for (const l of (await packed.text()).split('\n')) {
        const [sha, name] = l.split(' ');
        if (name?.startsWith('refs/tags/') && /^[0-9a-f]{40}$/.test(sha)) refs.set(name.slice(10), sha);
      }
    }
    const walk = async (dir) => {
      for (const n of await this.fs.list(dir)) {
        const p = `${dir}/${n}`;
        const f = await this.fs.file(p);
        if (f) { const sha = (await f.text()).trim(); if (/^[0-9a-f]{40}$/.test(sha)) refs.set(p.slice(10), sha); }
        else await walk(p);
      }
    };
    await walk('refs/tags');
    const out = [];
    for (const [name, sha] of refs) {
      let o = await this.read(sha), target = sha, ts = NaN;
      // (an annotated tag: its own date, and what it points at, through any tags of tags)
      for (let hop = 0; o?.type === 'tag' && hop < 5; hop++) {
        const t = dec.decode(o.data);
        const m = /^tagger .* (\d+) [+-]\d{4}$/m.exec(t);
        if (m && Number.isNaN(ts)) ts = +m[1];
        target = /^object ([0-9a-f]{40})$/m.exec(t)?.[1];
        o = target ? await this.read(target) : null;
      }
      if (o?.type !== 'commit') continue;
      if (Number.isNaN(ts)) ts = parseCommit(o.data).ts;
      if (!Number.isNaN(ts)) out.push({ name, sha: target, ts });
    }
    return out.sort((a, b) => a.ts - b.ts);
  }
}

function parseCommit(data) {
  const text = dec.decode(data);
  const cut = text.indexOf('\n\n');
  const head = cut < 0 ? text : text.slice(0, cut);
  const msg = cut < 0 ? '' : text.slice(cut + 2).split('\n')[0];
  let tree = null, author = 'unknown', ts = NaN, tz = 0;
  const parents = [];
  for (const l of head.split('\n')) {
    if (l.startsWith('tree ')) tree = l.slice(5);
    else if (l.startsWith('parent ')) parents.push(l.slice(7));
    else if (l.startsWith('author ')) {
      const m = /^author (.*) <[^>]*> (\d+) ([+-])(\d\d)(\d\d)$/.exec(l);
      if (m) { author = m[1]; ts = +m[2]; tz = (m[3] === '-' ? -1 : 1) * (+m[4] * 60 + +m[5]); }
    }
  }
  return { tree, parents, author, ts, tz, msg };
}

function parseTree(data) {
  const out = new Map();
  let i = 0;
  while (i < data.length) {
    const sp = data.indexOf(0x20, i), nul = data.indexOf(0, sp);
    const mode = dec.decode(data.subarray(i, sp));
    const name = dec.decode(data.subarray(sp + 1, nul));
    out.set(name, { dir: mode === '40000', sha: hex(data, nul + 1), mode });
    i = nul + 21;
  }
  return out;
}

/**
 * The repository's history: { head, branch, tags, commits }, the commits oldest first:
 * [{ sha, ts, tz (the author's offset from UTC, minutes), author, msg, paths: [], actions: [] }]
 * (actions: 0 added, 1 changed, 2 deleted), for the commits reachable from HEAD that aren't merges.
 * `progress(text)` hears how far it is.
 */
export async function readHistory(fs, progress = () => {}) {
  const repo = new Repo(fs);
  progress('Opening the repository…');
  await repo.open();
  const { sha: head, branch } = await repo.head();
  // (a shallow clone: the commits where its history was cut count as having no parents, as git
  // treats them)
  const shallowFile = await fs.file('shallow');
  const shallow = new Set(shallowFile ? (await shallowFile.text()).split('\n').filter(Boolean) : []);

  // every commit reachable from HEAD
  const commits = new Map();
  const todo = [head];
  while (todo.length) {
    const sha = todo.pop();
    if (commits.has(sha)) continue;
    const o = await repo.read(sha);
    if (!o) { commits.set(sha, null); continue; }
    if (o.type !== 'commit') throw new Error(`${sha.slice(0, 7)} is not a commit.`);
    const c = parseCommit(o.data);
    if (shallow.has(sha)) c.parents = [];
    commits.set(sha, c);
    for (const p of c.parents) if (!commits.has(p)) todo.push(p);
    if (commits.size % 500 === 0) progress(`Reading commits… ${commits.size.toLocaleString()}`);
  }

  // what each commit changed, against its first parent (only where their trees differ)
  const trees = new Map();
  const tree = async (sha) => {
    if (!sha) return new Map();
    let t = trees.get(sha);
    if (!t) {
      const o = await repo.read(sha);
      if (!o) throw new Error('Part of this repository’s history is missing (a partial clone without trees?).');
      t = parseTree(o.data);
      if (trees.size > 20000) trees.clear();
      trees.set(sha, t);
    }
    return t;
  };
  const diff = async (a, b, prefix, paths, actions) => {
    if (a === b) return;
    const [ta, tb] = await Promise.all([tree(a), tree(b)]);
    for (const [name, eb] of tb) {
      const ea = ta.get(name);
      const p = prefix + name;
      if (!ea) {
        if (eb.dir) await diff(null, eb.sha, `${p}/`, paths, actions);
        else { paths.push(p); actions.push(0); }
      } else if (ea.dir && eb.dir) {
        if (ea.sha !== eb.sha) await diff(ea.sha, eb.sha, `${p}/`, paths, actions);
      } else if (ea.dir !== eb.dir) {
        if (ea.dir) await diff(ea.sha, null, `${p}/`, paths, actions); else { paths.push(p); actions.push(2); }
        if (eb.dir) await diff(null, eb.sha, `${p}/`, paths, actions); else { paths.push(p); actions.push(0); }
      } else if (ea.sha !== eb.sha || ea.mode !== eb.mode) {
        paths.push(p); actions.push(1);
      }
    }
    for (const [name, ea] of ta) {
      if (tb.has(name)) continue;
      const p = prefix + name;
      if (ea.dir) await diff(ea.sha, null, `${p}/`, paths, actions);
      else { paths.push(p); actions.push(2); }
    }
  };

  const out = [];
  let n = 0;
  const total = [...commits.values()].filter((c) => c && c.parents.length < 2).length;
  for (const [sha, c] of commits) {
    if (!c || c.parents.length > 1 || Number.isNaN(c.ts)) continue;
    const parent = c.parents[0] ? commits.get(c.parents[0]) : null;
    const paths = [], actions = [];
    await diff(parent?.tree ?? null, c.tree, '', paths, actions);
    // (older than its parent by an hour: placed there later, rebased or cherry-picked)
    const rebased = !!parent && !Number.isNaN(parent.ts) && parent.ts - c.ts > 3600;
    out.push({ sha, ts: c.ts, tz: c.tz, author: c.author, msg: c.msg, paths, actions, rebased });
    if (++n % 250 === 0) progress(`Working out what each commit changed… ${n.toLocaleString()} of ${total.toLocaleString()}`);
  }
  out.sort((x, y) => x.ts - y.ts);
  progress('Reading the tags…');
  let tags = [];
  try { tags = await repo.tags(); } catch {}
  return { head, branch, commits: out, tags };
}
