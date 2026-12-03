// gitFighter's commentator: a sports commentator for the fight, in git's own language. No AI, no
// network: rules pick the moments worth a line (the opening, a KO, a force push, a combo, a
// comeback...), templates say them, varied (openers, the facts of the moment added: health left,
// files held, the commit's own message), and between the big moments the commentator talks
// through the state of play. Deterministic: the same fight always gets the same lines.
// www/fighter-audio.js speaks each line at its point in the move, in the announcer's voice.

const KIND = ['round', 'charge', 'punch', 'kick', 'sweep', 'special', 'super', 'final', 'rebase', 'forcepush', 'revert', 'undo', 'hotfix', 'fumble'];
const ATTACK = new Set(['punch', 'kick', 'sweep', 'special', 'super', 'rebase', 'forcepush', 'revert']);
/** the moments a line is never held back for by the spacing below */
const FORCED = new Set(['intro', 'final', 'round', 'ko']);
/** the hud's slots: the pair's health 18 and 19, commits 27 and 28, files held 32 and 33, at most
 *  34 and 35; 36 the arena's count, then each fighter's 7 from 37 */
const SLOT = 37, PER = 7;
const WORDS = ['zero', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten', 'eleven', 'twelve'];
const num = (n) => (n >= 0 && n < WORDS.length ? WORDS[n] : String(n));
/** where in a move a line starts (see fighter-audio.js) */
const offsetOf = (at, dur) => (at === 'impact' ? dur * 0.5 : at === 'after' ? Math.max(dur * 0.6, dur - 1.0) : 0);
/** a rough length of a spoken line, in seconds, to keep the next one from starting on top of it */
const speechOf = (text) => text.replace(/\[laugh\]/g, '').split(' ').length * 0.42 + 0.5 + (text.match(/\[laugh\]/g) ?? []).length * 1.1;
/** the most words a line (with its opener and fact) may run to; the opening may run longer */
const MAX_WORDS = 20;

/** A small integer hash, so the picks look random but are the same each time. */
function mix(x) {
  x = Math.imul(x ^ (x >>> 15), 0x2c1b3c6d);
  x = Math.imul(x ^ (x >>> 12), 0x297a2d39);
  return (x ^ (x >>> 15)) >>> 0;
}

/** A name or file as plain words for the voice: no symbols, no extension. */
function speak(s) {
  return String(s ?? '')
    .replace(/\.[A-Za-z0-9]+$/, '')
    // (camelCase, snake_case and kebab-case as words: historyCache, git_cache, git-cache)
    .replace(/([a-z])([A-Z])/g, '$1 $2')
    .replace(/[_-]+/g, ' ')
    .replace(/[^\p{L}\p{N}' ]+/gu, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

/** A commit message as a few plain words to quote ("fix the parser crash"), or '' if it won't say
 *  well: its first line, without a conventional prefix (feat:, fix(x):), up to seven words. */
function quote(msg) {
  let m = String(msg ?? '').split('\n')[0].replace(/^[a-z]+(\([^)]*\))?!?:\s*/i, '').replace(/^\[[^\]]*\]\s*/, '');
  m = m.replace(/https?:\S+/g, '').replace(/#\d+/g, '').replace(/[^\p{L}\p{N}' ]+/gu, ' ').replace(/\s+/g, ' ').trim();
  const words = m.split(' ').filter(Boolean);
  if (words.length < 2 || words.some((w) => w.length > 18)) return '';
  return words.slice(0, 7).join(' ').toLowerCase();
}

/** Fills a template's {names}, then tidies the spacing and capitals. */
function fill(tpl, vars) {
  const s = tpl.replace(/\{(\w+)\}/g, (_, k) => vars[k] ?? '').replace(/\s+([!,.?])/g, '$1').replace(/\s+/g, ' ').trim();
  // (each sentence's first letter a capital)
  return s.replace(/(^|[.!?]\s+)(\p{Ll})/gu, (_, a, b) => a + b.toUpperCase());
}

/** How long, said: "nine days", "three weeks", "five months", "two years". */
function howLong(secs) {
  const d = Math.max(1, Math.round(secs / 86400));
  const say = (n, unit) => `${num(n)} ${unit}${n === 1 ? '' : 's'}`;
  if (d < 14) return say(d, 'day');
  if (d < 60) return say(Math.round(d / 7), 'week');
  if (d < 730) return say(Math.round(d / 30.4), 'month');
  return say(Math.round(d / 365), 'year');
}

/** A fighter's background as their fight began (from Arena.backgrounds: their commits before it,
 *  since when, their place among everyone, where they mostly work), as a few ways to say it in a
 *  sentence; none if there's nothing to say. */
function background(who, b) {
  if (!b) return null;
  // (the folder they work in, unless it says nothing (src, lib): then the file they work on most)
  const folder = String(b.area || '').split('/').pop();
  const file = String(b.file || '').split('/').pop().replace(/\.[^.]+$/, '');
  const area = speak(folder && !/^(src|lib|libs|source|app|apps|pkg|packages|crates|core|main|test|tests|docs?)$/i.test(folder) ? folder : file || folder);
  const at = Number.isFinite(b.atTs) ? b.atTs : b.lastTs;
  const since = Number.isFinite(b.firstTs) && Number.isFinite(at) ? howLong(at - b.firstTs) : '';
  const c = String(b.commits);
  if (!b.commits) {
    return [`${who} has never committed here before tonight!`, `${who} is brand new, not one commit to their name yet!`, `A debut for ${who}, no history here at all!`];
  }
  if (b.commits < 8) {
    return [
      `${who} is the new kid, just ${c} commits so far!`,
      since ? `${who} only turned up ${since} ago, ${c} commits in!` : `${who}, only ${c} commits in!`,
      `${who} is fresh off the first pull request, ${c} commits!`,
    ];
  }
  const rank = b.rank === 1 ? 'the top contributor here' : b.rank <= 3 && b.authors > 3 ? `number ${num(b.rank)} of ${b.authors} contributors` : '';
  return [
    `${who}: ${since ? `${since} on the project, ` : ''}${c} commits${area ? `, mostly in ${area}` : ''}.`,
    rank ? `${who}, ${rank}, ${c} commits${since ? ` over ${since}` : ''}!` : `${who} brings ${c} commits${since ? ` from ${since}` : ''}!`,
    area ? `${who} has been at it ${since || 'a while'}, and ${area} is home turf!` : `${who} has been at it ${since || 'a while'}, ${c} commits deep!`,
  ];
}

/** Openers, said before a line now and then: for the big moments, the commentator's reactions. */
const OPENERS = {
  big: ['Oh my!', 'Look at that!', 'Unbelievable!', 'Wow!', 'Would you look at that!', 'Here it comes!', 'Oh, that hurts!', 'What a moment!', 'What the...', 'Wow, wow, wow!', 'Oh no!', 'No way!', 'Holy merge conflict!', 'Folks, look at that!', 'Are you kidding me?', 'Boom!', 'Unreal!', 'Good grief!', 'Oh, come on!', 'Whoa!', 'Bang!', 'Did that just happen?', 'Sweet mother of git!'],
  calm: ['And', 'Now,', 'Meanwhile,', 'Right now,', 'So,', 'Well,', 'Okay,', 'Alright,', 'Folks,'],
};
/** After a big line, now and then: the commentator's afterthought. */
const TAGS = [
  'Can you believe it?', 'Amazing!', 'Wow!', 'Unreal!', 'Incredible!', 'Unbelievable!',
  'Did you see that?', 'What a moment!', 'So clean!', 'Textbook!', 'Brutal.',
  'I can\'t look!', 'Somebody call a code reviewer!', 'You saw it here, folks!',
  'That\'s going in the highlights!', 'Ouch.', 'Locked in!', 'Just like that!',
];

/** A line's delivery, varied: for a big moment a reaction before it ("What the... "), suspense ("And...
 *  it's a revert!"), its first cry said twice ("Rebase! Rebase!"), or an afterthought ("Brutal.");
 *  for a calm one, now and then an "And" or a "Well,". Kept short enough to say. */
function deliver(text, big, r, names) {
  const words = (t) => t.split(' ').length;
  // (lower-cased after an opener, unless it starts with a fighter's name)
  const lc = (t) => (names.some((n) => n && t.startsWith(n)) || /^I\b/.test(t) ? t : t.charAt(0).toLowerCase() + t.slice(1));
  const d = r % 100;
  const fit = (t) => (words(t) <= MAX_WORDS ? t : text);
  if (big) {
    if (d < 30) {
      const o = OPENERS.big[(r >>> 8) % OPENERS.big.length];
      return fit(o.endsWith('...') ? `${o} ${lc(text)}` : `${o} ${text}`);
    }
    if (d < 40) return fit(`And... ${lc(text)}`);
    if (d < 50) {
      const first = text.split(/(?<=!)\s/)[0];
      if (first !== text && words(first) <= 2) return fit(`${first} ${text}`);
    }
    if (d < 64) return fit(`${text} ${TAGS[(r >>> 12) % TAGS.length]}`);
    return text;
  }
  if (d < 14) {
    const o = OPENERS.calm[(r >>> 8) % OPENERS.calm.length];
    return fit(o.endsWith(',') || o === 'And' ? `${o} ${lc(text)}` : `${o} ${text}`);
  }
  return text;
}

/** A line come round again, delivered naturally as a human commentator would (`n`: how many times
 *  it's been said): weaving "again" into the phrase + a varied reaction, never repeating verbatim. */
function redeliver(text, n, r, names, calm = false) {
  const words = (t) => t.split(' ').length;
  const lc = (t) => (names.some((x) => x && t.startsWith(x)) || /^I\b/.test(t) ? t : t.charAt(0).toLowerCase() + t.slice(1));
  // Naturally weave "again" before the final punctuation when the phrase doesn't already say it
  const again = (t) => (/\bagain\b/i.test(t) ? t : t.replace(/([!?.])$/, ' again$1'));
  const tag = TAGS[(r >>> 12) % TAGS.length];
  const opener = OPENERS.big[(r >>> 8) % OPENERS.big.length];
  const calmOpener = OPENERS.calm[(r >>> 4) % OPENERS.calm.length];
  const ways = [
    (t) => `${again(t)} ${tag}`,
    (t) => `${opener} ${again(t)}`,
    (t) => `${again(t)}`,
    (t) => `And... ${lc(again(t))}`,
    (t) => `${calmOpener} ${lc(again(t))}`,
    (t) => `${t} ${tag}`,
    (t) => `Here we git again! ${t}`,
  ];
  // (bored, it's said flatly: no excitement)
  const pool = calm ? [ways[2], ways[4], (t) => t] : ways;
  for (let k = 0; k < pool.length; k++) {
    const out = pool[(n - 1 + k + (r % 3)) % pool.length](text);
    if (words(out) <= MAX_WORDS) return out;
  }
  return text;
}

/** The presenter's lol at git's funny moments (a typo fix, an own goal, a Friday deploy): before
 *  the line, or after it. */
// (not laughing: a lol, said as a word: loll)
const LAUGH = {
  before: ['lol!', 'lol! Oh dear!', 'Oh, lol!'],
  after: ['lol!', 'Classic! lol!', 'I love it! lol!', 'lol! Brilliant!', 'Oh dear. lol!'],
};
/** the moments worth a laugh */
const FUNNY = new Set(['fumble', 'undo', 'egg']);

/** A line laughed at, now and then (`r`: the line's hash): a laugh before it or after it. */
function laugh(text, r) {
  const d = (r >>> 3) % 100;
  if (d >= 70) return text;
  const words = (t) => t.split(' ').length;
  const out = d < 35 ? `${LAUGH.before[(r >>> 9) % LAUGH.before.length]} ${text}` : `${text} ${LAUGH.after[(r >>> 9) % LAUGH.after.length]}`;
  return words(out) <= MAX_WORDS ? out : text;
}

/** For an event said too often, the commentator's boredom showing ({k}: how many there've been). */
const BORED = {
  rebase: ['Another rebase. Of course.', 'Rebasing again? {W} really loves a linear history!', 'I\'ve stopped counting the rebases! That\'s {k}!', 'Rebase number {k}! Yawn!', 'Oh look, a rebase. What a surprise.', '{W} rebases. Again. Shocking.', 'More history rewriting from {W}! Does anyone remember what really happened?'],
  revert: ['Another revert! Make up your minds!', 'Reverting again! This history is a mess!', 'Revert number {k}! Somebody\'s unsure!', 'And revert. Of course. Again.'],
  forcepush: ['Force push, again! Does nobody protect their branches?', 'Another force push! The reflog is crying!', 'That\'s {k} force pushes! Somebody take {W}\'s keyboard away!'],
  overwrite: ['More overwrites! Same old story!', '{W} overwrites {F}\'s files. Again.', 'Is anybody keeping track of these overwrites? I\'m not!', 'Overwrite, overwrite, overwrite! Repetitive, but it works!'],
  combo: ['Another streak! {W} just keeps committing!', 'Combo after combo! This is getting silly!'],
  blocks: ['Blocked again! The reviewer has had enough!', 'Another block! Nothing\'s getting merged today!'],
  hotfix: ['Another hotfix! Production must be on fire!', 'Hotfix number {k}! Maybe test before you ship?'],
  fumble: ['Another typo fix! Spell check, anyone?', 'Fumble number {k}! Somebody needs a linter!'],
  super: ['Another squash! The history keeps shrinking!'],
  tale: ['More commits, more messages!', 'The commits keep coming!'],
  colour: ['Commit, commit, commit! Relentless!', 'And the commits keep flying!'],
};

/** What part of the code a path is, said as a commentator would ("in the tests", "in the Rust code"),
 *  and the folder it's in. */
function fileTalk(path) {
  const p = String(path ?? '');
  const lower = p.toLowerCase();
  const base = lower.split('/').pop();
  const dirs = p.split('/').slice(0, -1).filter((d) => d && !['src', 'lib', 'app'].includes(d.toLowerCase()));
  const area = speak(dirs[dirs.length - 1] ?? '');
  const kind =
    /(^|\/)(tests?|spec|__tests__)\/|[._]test\.|_spec\./.test(lower) ? 'the tests'
    : /^readme/.test(base) ? 'the readme'
    : /(^|\/)(package-lock\.json|yarn\.lock|cargo\.lock|pnpm-lock\.yaml|gemfile\.lock|poetry\.lock)$/.test(lower) ? 'the lockfile'
    : /\.github\/workflows|\.gitlab-ci|(^|\/)ci\//.test(lower) ? 'the CI config'
    : /dockerfile/.test(base) ? 'the Dockerfile'
    : /\.(md|rst|txt)$/.test(base) ? 'the docs'
    : /\.(css|scss|sass|less)$/.test(base) ? 'the styles'
    : /\.(html?|vue|svelte)$/.test(base) ? 'the front end'
    : /\.rs$/.test(base) ? 'the Rust code'
    : /\.(ts|tsx)$/.test(base) ? 'the TypeScript'
    : /\.(js|jsx|mjs)$/.test(base) ? 'the JavaScript'
    : /\.py$/.test(base) ? 'the Python'
    : /\.go$/.test(base) ? 'the Go code'
    : /\.(c|h|cc|cpp|hpp)$/.test(base) ? 'the C code'
    : /\.(java|kt)$/.test(base) ? 'the Java'
    : /\.swift$/.test(base) ? 'the Swift code'
    : /\.(sql)$|migrations?\//.test(lower) ? 'the database migrations'
    : /\.(sh|bash|zsh)$/.test(base) ? 'the shell scripts'
    : /\.(toml|ya?ml|json|ini|cfg|conf)$/.test(base) ? 'the config'
    : /\.(png|jpe?g|svg|gif|webp)$/.test(base) ? 'the images'
    : '';
  return { kind, area, deep: dirs.length >= 2 };
}

/** The coding easter eggs: things the commentator can't help remarking on, from a commit's time, its
 *  message, its files. Each a key (said once a fight) and its lines. */
function eggs(ts, raw, paths, nf) {
  const out = [];
  const msg = String(raw ?? '').split('\n')[0];
  const m = msg.toLowerCase();
  const add = (key, lines) => out.push({ key, lines });
  if (Number.isFinite(ts) && ts > 0) {
    const d = new Date(ts * 1000);
    const day = d.getDay(), hour = d.getHours(), month = d.getMonth(), date = d.getDate();
    if (day === 5 && hour >= 15) add('friday-late', ['Pushing on a Friday afternoon? Bold!', 'A Friday afternoon deploy! Somebody\'s weekend is ruined!', 'Never ship on a Friday! And here we are!']);
    else if (day === 5) add('friday', ['Don\'t ship on a Friday!', 'A Friday push! Living dangerously!', 'It\'s Friday, and {W} is still shipping!']);
    if (hour >= 0 && hour < 5) add('night', ['A commit at {hour} in the morning! Get some sleep, {W}!', '{hour} a.m. commits! Nothing good happens after midnight!', 'Coding at {hour} in the morning! That\'s dedication, or desperation!']);
    if (day === 0 || day === 6) add('weekend', ['A weekend commit! No rest for {W}!', 'Committing on a {dayname}! Go outside, {W}!', 'Weekend work! Somebody\'s manager is happy!']);
    if (day === 1 && hour >= 6 && hour < 10) add('monday', ['Monday morning code! The coffee hasn\'t kicked in yet!', 'A Monday morning commit! Brave!']);
    if (month === 11 && date >= 24 && date <= 26) add('christmas', ['Committing at Christmas! Santa\'s checking that diff twice!']);
    if (month === 0 && date === 1) add('newyear', ['Coding on New Year\'s Day! Resolutions already!']);
  }
  if (/\bwip\b|work in progress/.test(m)) add('wip', ['Work in progress! It\'s always work in progress!', 'Work in progress, says the commit! The classic!', 'A work in progress commit! Ship it anyway!']);
  if (/\blgtm\b|looks good/.test(m)) add('lgtm', ['Looks good to me! Ship it!', 'L G T M! Famous last words!']);
  if (/renam|naming|variable/.test(m)) add('naming', ['Naming variables must be hard!', 'Renaming things! The hardest problem in computer science!']);
  if (/final.*final/.test(m)) add('finalfinal', ['Final final! It\'s never the final one!']);
  else if (/\bfinal\b/.test(m)) add('final', ['Final version! It\'s never the final version!']);
  if (/\bplease\b|\bpls\b|hopefully|fingers crossed/.test(m)) add('please', ['Please work, says the commit! It\'s begging!', 'A commit message that\'s a prayer! Hope it works!']);
  if (/\btodo\b|\bfixme\b/.test(m)) add('todo', ['A to do in there! That\'s tomorrow\'s problem!']);
  if (/\bworks\b|\bworking\b|works now/.test(m)) add('works', ['It just works!', 'It works on my machine!', 'Works now, apparently! Ship it!']);
  if (/fix.*\bfix\b|fix (the )?fix/.test(m)) add('fixfix', ['Fixing the fix! Classic!']);
  if (/refactor/.test(m)) add('refactor', ['A refactor! Same behaviour, different everything!', 'Refactoring mid-fight! Bold!']);
  if (/\bhack\b|workaround|\btemp\b|\btmp\b|temporary/.test(m)) add('temp', ['A temporary fix! Nothing\'s more permanent!', 'A hack! That\'ll be there for ten years!']);
  if (/\bbump\b|release|version/.test(m)) add('bump', ['A version bump! Somebody\'s shipping!']);
  if (/dependenc|\bdeps\b|upgrade/.test(m)) add('deps', ['Updating dependencies! What could possibly go wrong?']);
  if (/security|\bcve\b|vulnerab/.test(m)) add('security', ['A security fix! Rotate those keys!']);
  if (/perf|faster|optimi[sz]|speed/.test(m)) add('perf', ['Performance work! It\'s faster now, apparently!']);
  if (/\bcss\b|\bstyle|\bui\b|pixel|align/.test(m)) add('pixels', ['Pixel pushing! Move it one pixel to the left!']);
  if (/^merge\b/.test(m)) add('merge', ['A merge commit in the middle of a fight!']);
  if (/initial commit|first commit/.test(m)) add('initial', ['The initial commit! Where it all began!']);
  if (/\bsorry\b|apolog/.test(m)) add('sorry', ['An apology in the commit message! Accepted!']);
  if (/!!/.test(msg)) add('bangs', ['All those exclamation marks! Must be important!']);
  if (msg.length >= 12 && /[A-Z]/.test(msg) && msg === msg.toUpperCase()) add('caps', ['An all caps commit message! Somebody\'s angry!']);
  if (msg.length > 120) add('essay', ['That commit message is an essay!']);
  const words = msg.trim().split(/\s+/).filter(Boolean);
  if (words.length === 1 && /^[a-z]+$/i.test(words[0])) add('oneword', ['A one word commit message! Very descriptive!', 'Commit message: {word}. That\'s it? Very descriptive!']);
  const ps = paths.map((x) => x.toLowerCase());
  if (/\btests?\b/.test(m) || ps.some((x) => /(^|\/)(tests?|spec)\/|[._]test\./.test(x))) add('tests', ['Tests! Somebody\'s actually writing tests!', 'Writing tests in the middle of a fight! Respect!']);
  if (/\breadme\b|\bdocs?\b|documentation/.test(m) || ps.some((x) => /readme/.test(x))) add('docs', ['Documentation! Somebody actually wrote docs!', 'Updating the readme! Nobody reads the readme!']);
  if (ps.some((x) => /(package-lock\.json|yarn\.lock|cargo\.lock|pnpm-lock\.yaml)$/.test(x))) add('lockfile', ['The lockfile again! Nobody reads those!']);
  if (ps.some((x) => /\.gitignore$/.test(x))) add('gitignore', ['Editing the git ignore! Hide the evidence!']);
  if (ps.some((x) => /(^|\/)\.env/.test(x))) add('env', ['Careful! That\'s the env file!']);
  if (ps.some((x) => /dockerfile/.test(x))) add('docker', ['It works in the container!']);
  if (ps.some((x) => /(^|\/)licen[cs]e/.test(x))) add('licence', ['Changing the licence mid-fight!']);
  if (nf >= 10) add('review', ['Who\'s going to review all that?', 'That\'s a lot of files! Good luck with the code review!']);
  return out;
}

/**
 * The commentary for a fight. `fight` = { names (by slot), count, move(i) -> the hud array for move
 * i as it lands (arena.move_hud), files(i) -> its overwritten file paths, msg(i) -> the move's
 * commit message ('' for none), about: { exchanges, files (the most fought over), days, place } }.
 * Returns one entry per move: null, or { at ('start' | 'impact' | 'after'), s (seconds into the
 * move it's said), text, until (the last move it's still being said in) }.
 */
export function commentary(fight) {
  const { names, count } = fight;
  const moves = [];
  for (let i = 0; i < count; i++) moves.push(fight.move(i));
  // (when each move starts, in seconds from the fight's start)
  const T = [0];
  for (let i = 0; i < count; i++) T.push(T[i] + (Number.isFinite(moves[i][3]) ? moves[i][3] : 0));
  const out = new Array(count).fill(null);
  const recent = new Map(); // event -> the templates used for it lately (none again till the rest have had a turn)
  // (the commentator's memory of the fight so far: how often each thing's happened, the easter eggs
  // already said)
  const memory = { seen: new Map(), eggs: new Map(), uses: new Map(), eggCount: 0, lastEgg: -99 };

  /** Picks one of `tpls` for event `ev`, from the move's seed, not one said lately. */
  const pick = (ev, tpls, seed) => {
    const salt = [...ev].reduce((a, c) => a + c.charCodeAt(0), 0);
    const used = recent.get(ev) ?? [];
    let k = mix(seed * 31 + salt) % tpls.length;
    for (let tries = 0; tries < tpls.length && used.includes(tpls[k]); tries++) k = (k + 1) % tpls.length;
    used.push(tpls[k]);
    while (used.length > Math.max(1, tpls.length - 1)) used.shift();
    recent.set(ev, used);
    return tpls[k];
  };

  // (every move's candidate line, in the fight's order so the picks come out the same each time)
  const cands = [];
  for (let i = 0; i < count; i++) {
    for (const ev of describe(i, moves, names, fight, pick, memory)) {
      const dur = Number.isFinite(moves[i][3]) ? moves[i][3] : 0;
      const s = offsetOf(ev.at, dur);
      const abs = T[i] + s;
      cands.push({ i, ev: ev.ev, at: ev.at, s, text: ev.text, tpl: ev.tpl, pool: ev.pool, render: ev.render, abs, est: speechOf(ev.text), forced: FORCED.has(ev.ev), weight: WEIGHT[ev.ev] ?? 10 });
    }
  }
  // (the best moments first: each gets its line if it doesn't start while another is still being
  // said, and, unless it's the opening, a KO, a round or the final bell, if it's four moves or more
  // from the lines picked already; one line a move)
  const picked = [];
  // (room to breathe: an ordinary line a second and a half clear of the others, and four moves; the
  // opening, a KO, a round and the final bell only need not to overlap)
  const clear = (c) => picked.every((p) => {
    const quiet = c.forced || p.forced ? 0.3 : 1.5;
    return p.i !== c.i && (c.abs + c.est + quiet <= p.abs || p.abs + p.est + quiet <= c.abs) && (c.forced || p.forced || Math.abs(p.i - c.i) >= 4);
  });
  for (const c of [...cands].sort((a, b) => b.weight - a.weight || a.i - b.i)) if (clear(c)) picked.push(c);
  // Deduplicate actually-spoken templates in chronological order so the commentator NEVER repeats
  // the same phrase back-to-back (e.g. "takes it on the arms" twice in a row) even when
  // intermediate moves were skipped by spacing!
  picked.sort((a, b) => a.i - b.i);
  const spokenWindow = [];
  const spokenUses = new Map();
  for (const c of picked) {
    if (c.render && c.pool && c.pool.length > 1) {
      let tpl = c.tpl;
      if (spokenWindow.includes(tpl)) {
        const fresh = c.pool.filter((t) => !spokenWindow.includes(t));
        if (fresh.length) {
          tpl = fresh[mix(c.i * 97 + spokenWindow.length * 17) % fresh.length];
        }
      }
      const used = spokenUses.get(tpl) ?? 0;
      spokenUses.set(tpl, used + 1);
      c.tpl = tpl;
      c.text = c.render(tpl, used);
      c.est = speechOf(c.text);
    }
    if (c.tpl) {
      spokenWindow.push(c.tpl);
      if (spokenWindow.length > 8) spokenWindow.shift();
    }
  }
  for (const c of picked) {
    let u = c.i;
    while (u + 1 < count && T[u + 1] < c.abs + c.est) u++;
    out[c.i] = { at: c.at, s: c.s, text: c.text, until: u };
  }
  return out;
}

/** How much a line is worth when they can't all be said: the opening, a KO or the final bell over
 *  a blow, a blow over talk. */
const WEIGHT = {
  intro: 120, final: 100, ko: 98, round: 95, forcepush: 70, toss: 70, comeback: 64, undo: 62, hotfix: 60, fumble: 62, revert: 60,
  rebase: 60, super: 60, special: 52, bighit: 50, combo: 48, overwrite: 42, blow: 40, guard: 38, blocks: 36, egg: 34, review: 26, dodge: 32, close: 30, tale: 22, colour: 18,
};

/** Whether a line from `list` is still being said at move `i` (so the fixed calls keep quiet). */
export function commentaryBusy(list, i) {
  for (let j = i; j >= 0 && j >= i - 16; j--) {
    const c = list[j];
    if (c && c.until >= i) return true;
  }
  return false;
}

/** Every event move `i` is worth a line for (the best first), as { ev, at, text }. */
function describe(i, moves, names, fight, pick, memory) {
  const h = moves[i];
  const p = i > 0 ? moves[i - 1] : null;
  const K = KIND[h[4]] ?? '';
  const w = h[5];
  const block = !!h[8];
  const seed = (h[14] >= 0 ? h[14] : 0) * 13 + i;
  const n = h[36] ?? 2;
  const many = n > 2;
  const tgt = h[65] ?? 1 - w;
  const W = speak(names[w]), F = speak(names[tgt]);
  const files = (fight.files(i) ?? []).map((f) => speak(f.split('/').pop())).filter(Boolean);
  const file = files[0] || 'the branch';
  const nf = h[6] | 0;
  const dmg = Math.abs(h[7] | 0);
  const combo = h[30] ?? 1;
  const attack = ATTACK.has(K);
  const healed = Math.abs(h[29] | 0);
  const hpOf = (k) => (many ? h[SLOT + PER * k] : h[18 + k]) | 0;
  const heldOf = (k) => (many ? h[SLOT + PER * k + 1] : h[32 + k]) | 0;
  const rawMsg = fight.msg ? fight.msg(i) : '';
  const msg = quote(rawMsg);
  const rawPaths = fight.files(i) ?? [];
  const ft = fileTalk(rawPaths[0]);
  const vars = {
    W, F, file, n: num(nf), nw: num(nf), dmg: String(dmg), c: num(combo), heal: healed ? `${num(healed)} health` : 'some health',
    hpF: String(hpOf(tgt)), hpW: String(hpOf(w)), heldW: num(heldOf(w)), heldF: num(heldOf(tgt)), msg,
    where: ft.kind ? `in ${ft.kind}` : ft.area ? `in ${ft.area}` : `in ${file}`, area: ft.area || file,
  };
  // (what they just did, in git: for "Mind the camera! Admin just force pushed over the parser!")
  {
    const of = nf > 1 ? `${num(nf)} of ${F}'s files` : `${F}'s ${file}`;
    const did = {
      punch: `overwrote ${of}`,
      kick: `refactored ${file}`,
      sweep: `deleted ${file}`,
      special: `dropped a big diff on ${file}`,
      super: 'squashed ten commits into one',
      rebase: `rebased onto ${file}`,
      forcepush: `force pushed over ${file}`,
      revert: `reverted ${F}'s commit`,
    }[K];
    const said = msg && (mix(seed * 3 + 41) % 100) < 40 ? `committed ${msg}` : '';
    vars.did = said || did || `committed to ${file}`;
  }
  const out = [];
  // (a line: maybe an opener before it, maybe a fact after it, kept short enough to say)
  const say = (ev, at, tpls, { big = false, facts = [] } = {}) => {
    // (how many of these there've been: the fourth rebase on, the commentator may be bored of them)
    const k = (memory.seen.get(ev) ?? 0) + 1;
    memory.seen.set(ev, k);
    vars.k = num(k);
    const r = mix(seed * 7 + ev.length * 131 + k * 977);
    const bored = BORED[ev] && k >= 4 && r % 100 < 55;
    const pool = bored ? BORED[ev] : tpls;
    const tpl = pick(bored ? `${ev}~bored` : ev, pool, seed);
    const snapVars = { ...vars };
    const spokenNames = names.map(speak);
    const usable = facts.filter((f) => f);
    const render = (chosenTpl, used) => {
      let t = fill(chosenTpl, snapVars);
      if (used > 0) t = redeliver(t, used, r, spokenNames, bored);
      else if (!bored) t = deliver(t, big, r, spokenNames);
      if (FUNNY.has(ev) || (bored && (r >>> 5) % 100 < 30) || (ev === 'forcepush' && block)) t = laugh(t, r);
      if (usable.length && (r >>> 16) % 100 < 55) {
        const f = fill(usable[(r >>> 20) % usable.length], snapVars);
        if (t.split(' ').length + f.split(' ').length <= MAX_WORDS) t = `${t} ${f}`;
      }
      return t;
    };
    const text = render(tpl, 0);
    out.push({ ev, at, text, tpl, pool, render });
  };
  const healthFacts = many ? [] : ['{F} is down to {hpF} health.', '{F} has {hpF} health left.', 'That leaves {F} on {hpF}.'];
  const heldFacts = many ? [] : ['{W} holds {heldW} files now.', '{F} is down to {heldF} files.'];
  const msgFacts = msg ? ['The commit says {msg}.', 'Commit message: {msg}!', 'And it\'s {msg}.'] : [];
  const whereFacts = rawPaths.length ? ['That\'s {where}.', 'Right {where}!', ft.deep && ft.area ? 'Deep in {area}, too!' : '', ft.kind ? '{W} is all over {where}.' : ''] : [];

  // the opening: who, how much, over what, how long, where; then the bell
  if (i === 0 && fight.about) {
    const a = fight.about;
    const v = {
      A: speak(names[0]), B: speak(names[1]), all: names.map(speak).slice(0, -1).join(', ') + ' and ' + speak(names[names.length - 1]),
      ex: String(a.exchanges ?? ''), f1: speak(String(a.files?.[0] ?? '').split('/').pop()), f2: speak(String(a.files?.[1] ?? '').split('/').pop()),
      days: a.days === 1 ? 'one day' : `${num(a.days ?? 0)} days`, place: speak(a.place ?? ''),
      ca: String(moves[moves.length - 1][27] ?? ""), cb: String(moves[moves.length - 1][28] ?? ""),
    };
    const over = v.f2 ? '{f1} and {f2}' : '{f1}';
    const tpls = many
      ? ['Welcome to the battle royal! {all}, all fighting over ' + over + '!', 'It\'s an octopus merge! {all} in the ring, over ' + over + '!']
      : [
        'Welcome to gitFighter! {A} versus {B}, {ex} exchanges over ' + over + '! Let\'s get ready to merge!',
        'Live from the {place}! It\'s {A} versus {B}, {days} of overwrites in ' + over + '!',
        'Tonight it\'s {A} versus {B}, fighting over ' + over + ' for {days}!',
        'Tonight\'s fight: {A}, {ca} commits, versus {B}, {cb}! {ex} exchanges over ' + over + '!',
        'Welcome, friends! {A} versus {B}! {days}, {ex} exchanges, all over ' + over + '!',
      ];
    let text = fill(pick('intro', tpls, seed), v);
    // (then a word on each of the two, as they were when it began: how long on the project, how
    // much, where they work)
    if (!many) for (const [k, b] of (a.backgrounds ?? []).slice(0, 2).entries()) {
      const line = background(speak(names[k]), b);
      if (line) text = `${text} ${fill(pick(`bg-${b.commits ? (b.commits < 8 ? 'new' : 'vet') : 'none'}`, line, seed + k * 7), {})}`;
    }
    // (and last of all, the call to begin)
    out.push({ ev: 'intro', at: 'start', text: `${text} ${pick('intro-go', ['Here we git!', 'It\'s time to git!'], seed)}` });
    return out;
  }
  if (K === 'final') {
    const winner = h[12];
    if (winner < 0) {
      say('final', 'start', ['Nothing to merge! It\'s a draw, and no branch makes it into main!', 'A draw! Neither branch makes it into main!', 'The final bell, and it\'s a draw! What a fight!', 'All square! Nobody merges today!']);
      return out;
    }
    vars.W = speak(names[winner]);
    vars.F = speak(names[winner === 0 ? 1 : 0]);
    vars.hpW = String(hpOf(winner));
    const by = h[13];
    const tpls = by === 1
      ? ['{W} wins on rounds, and merges into main!', 'Merged into main! {W} wins on rounds!', 'That\'s the fight! {W} wins on rounds, and {F} goes home!', '{W} is merged into main! The rounds tell the story!']
      : by === 2
        ? ['Merged into main! {W} wins on health left!', '{W} wins on health, and merges into main!', 'Close one! {W} wins on health left, and merges into main!']
        : ['Merged into main! {W} wins on points!', 'The final merge! {W} wins on points!', '{W} wins on points, and the branch goes into main!', 'And {W} gets the merge! What a fight that was!', 'That\'s the fight, folks! {W} merges into main!'];
    say('final', 'start', tpls, { big: true });
    return out;
  }
  if (K === 'round') {
    const rs = [];
    for (let k = 0; k < Math.min(n, 4); k++) rs.push(many ? h[SLOT + PER * k + 4] | 0 : h[24 + k] | 0);
    vars.r = num(h[11]);
    if (many) say('round', 'start', ['Round {r}! Everyone\'s branch is fair game!', 'Round {r}! Every fighter still has files to lose!', 'On to round {r}! Who\'s getting deleted next?']);
    else {
      const [a, b] = rs;
      if (a === b) say('round', 'start', ['Round {r}! Level on rounds, so it\'s all to play for!', 'Round {r}! Still level, and this round could decide it!', 'Round {r}! Nothing between them on rounds!', 'Round {r}! All square, and everything to fight for!', 'Round {r}, folks! Still level!']);
      else {
        const ls = a > b ? 0 : 1;
        vars.L = speak(names[ls]);
        vars.F = speak(names[1 - ls]);
        vars.x = num(Math.max(a, b));
        vars.y = num(Math.min(a, b));
        say('round', 'start', ['Round {r}! {L} leads on rounds, {x} to {y}!', 'Round {r}! {L} is ahead {x} to {y}, and {F} needs a comeback!', 'Round {r}! {L} has the lead on rounds, {x} to {y}!', 'Round {r}! Can {F} claw one back? It\'s {x} to {y} to {L}!']);
      }
    }
    return out;
  }
  // (a K.O.: the one wiped out, or in the arena, eliminated)
  if (h[9]) {
    if (many) say('ko', 'after', ['{F} is eliminated! Branch deleted!', 'Out! {F} is eliminated, and {W} takes the last file!', 'Git branch delete! {F} is out of this one!', 'And {F} is gone! Deleted by {W}!'], { big: true });
    else if (h[10]) say('ko', 'after', ['Working tree clean! {W} wipes {F} out, a perfect round!', 'And it\'s a clean working tree, a perfect round for {W}!', 'Not a file left! {W} has a clean working tree!', 'Perfect! {W} didn\'t lose a single file!'], { big: true });
    else say('ko', 'after', ['{F} is wiped out! Every file overwritten by {W}!', 'Wipe-out! {W} took the last of {F}\'s files!', 'That\'s the wipe-out! {F} has no files left!', 'Down goes {F}! Every last file overwritten!', 'It\'s over! {W} overwrites the last of {F}\'s work!'], { big: true, facts: msgFacts });
    return out;
  }
  // (a squash throw that lands: the wall, the floor or the camera)
  if (attack && !block && h[66]) {
    if (h[66] === 3) say('toss', 'impact', ['{W} throws {F} into the camera! Somebody fix that lens!', 'Into the camera! {F} is wrecked, and the lens cracks!', 'Mind the camera! {W} just {did}!', 'Right into our lens! {W} {did}, and {F} pays for it!', 'Mind the camera! {W} {did}, and {F} comes flying at us!'], { big: true, facts: healthFacts });
    else if (h[66] === 2) say('toss', 'impact', ['{F} hits the floor! A hard reset on the main branch!', 'Floored! {W} {did}, and slams {F} down!', 'Up and over, and down! {W} just {did}!', 'A body slam! {W} {did}, and {F} is reset to the floor!'], { big: true, facts: healthFacts });
    else say('toss', 'impact', ['{F} slammed into the wall! A hard reset!', 'Into the wall! {W} just {did}!', 'Splat! {W} {did}, and {F} is up against the wall!', 'Thrown into the wall! {W} {did}, and {F} won\'t like that diff!'], { big: true, facts: healthFacts });
  }
  if (K === 'forcepush') {
    if (block) say('forcepush', 'impact', ['{F} blocks the force push! The protected branch holds!', 'Blocked! {F} keeps the branch protected!', 'Branch protection on! {F} stops the force push!']);
    else if (nf >= 1) say('forcepush', 'impact', ['Force push! {W} overwrites {nw} files in {file}, and {F} can\'t merge fast enough!', 'A force push on {file}! {nw} files of {F}\'s, gone!', '{W} force pushes over {file}! History rewritten!'], { big: true, facts: [...healthFacts, ...msgFacts] });
    else say('forcepush', 'impact', ['Wow, what a force push! That\'s a complete wipe-out!', 'Wow, what a force push! {W} wipes out {F}\'s work!', 'A force push! {W} rewrites {F}\'s history!', 'Push dash dash force! {F}\'s work is gone!'], { big: true, facts: healthFacts });
  }
  if (K === 'super') {
    if (block) say('super', 'impact', ['{F} blocks the squash, but only just!', 'The squash is blocked! {F} saw that one coming!', 'Ten commits of charge, and {F} blocks it!']);
    else say('super', 'impact', ['Squash! {W} rolls ten commits into one!', 'A squash! {W} hits {F} with the whole charge in one commit!', 'Ten commits squashed into one by {W}! Gone!', 'The meter\'s full, and {W} squashes it all into {F}!'], { big: true, facts: healthFacts });
  }
  if (K === 'revert' && !block) say('revert', 'impact', ['A revert! {W} rolls that commit right back!', 'Revert! {W} undoes {F}\'s commit on {file}!', '{W} reverts {F}\'s work, back to square one!', 'Git revert! {F}\'s change on {file} is history!'], { facts: msgFacts });
  if (K === 'rebase' && !block) say('rebase', 'impact', ['Rebase! {W} rewrites history on top of {F}\'s work!', '{W} rebases in from the past, and it\'s hard to follow!', 'A rebase from {W}! The commits move, and {F} is lost in them!', 'Out of nowhere, a rebase! {W} replays it all on {file}!'], { facts: healthFacts });
  if (K === 'undo') say('undo', 'start', ['Revert head! {W} takes their own commit back!', 'An own goal! {W} reverts their own commit on HEAD!', 'Undo! {W} reverts their own work!', '{W} thinks better of it, and reverts!'], { facts: msgFacts });
  if (K === 'hotfix') say('hotfix', 'start', ['Hotfix! {W} patches main, and is back up by {heal}!', 'An emergency hotfix from {W}, straight to main!', '{W} ships a hotfix and gets {heal} back!', 'Production\'s on fire, and {W} hotfixes it!'], { facts: msgFacts });
  if (K === 'fumble') say('fumble', 'start', ['Typo fix... a fumble! That\'s going to cost them.', 'A fixup! {W} trips over their own commit, and loses {heal}!', 'Oops! {W} needs a typo fix, and that\'s a fumble!', 'A typo! {W} commits a fix for their own mistake!'], { facts: msgFacts });
  if (K === 'special' && !block && dmg >= 25) say('special', 'impact', ['A big diff from {W}! {dmg} health gone for {F}!', '{W} lands a big diff on {F}! That\'s a heavy merge!', 'Huge commit from {W}! {nw} files changed in one go!', 'That\'s a monster diff, and {F} feels it!'], { big: true, facts: [...healthFacts, ...msgFacts, ...whereFacts] });
  if (attack && !block && [3, 5, 8, 10].includes(combo)) say('combo', 'impact', ['That\'s {c} commits in a row, a combo!', '{c} overwrites in a row! {W} is on a streak!', 'A combo! {c} in a row, and {F} can\'t get a commit in!', '{W} won\'t stop! That\'s {c} straight commits!', 'No reply from {F}! {c} in a row from {W}!'], { big: combo >= 5, facts: [...healthFacts, ...heldFacts] });
  // (the health lead changes hands: a fighter behind turns it round)
  if (attack && p && !block && dmg > 0 && n === 2) {
    const before = leader(p, n), now = leader(h, n);
    if (before >= 0 && now === w && before !== w) say('comeback', 'impact', ['{W} turns it round! The lead is theirs now!', 'A comeback! {W} takes the health lead from {F}!', 'The tables have turned! {W} is in front!', '{W} hits back, and takes the lead!'], { big: true, facts: healthFacts });
  }
  if (attack && (block || h[31] > 0)) {
    // (blocks and dodges, the run of them)
    let run = 1;
    for (let j = i - 1; j >= 0 && run < 12; j--) {
      const q = moves[j];
      if (!ATTACK.has(KIND[q[4]] ?? '') || !(q[8] || q[31] > 0)) break;
      run++;
    }
    vars.n = num(run);
    if (block && run >= 3) say('blocks', 'impact', ['{n} blocks in a row! {F}\'s branch is holding strong!', 'Another block from {F}! Nothing gets through!', '{F} keeps on blocking! That\'s {n} in a row!', 'Code review rejects it again! {F} blocks!']);
    else if (block) say('review', 'impact', ['Changes requested! Blocked!', 'Code review says no!', 'Looks good to me? Not today! Blocked!', 'Blocked! That pull request isn\'t getting merged!', 'Request changes! {F} isn\'t having it!', 'Needs work! {F} blocks it!']);
    if (!block && run >= 2) say('dodge', 'impact', [h[31] === 2 ? '{F} jumps the sweep! Nothing gets merged!' : '{F} ducks under it! Nothing gets merged!', 'Dodged! {F} keeps the branch clean!', 'Missed! {F} is too quick for {W}!']);
  }
  if (attack && !block && dmg >= 35 && !h[9]) say('bighit', 'impact', ['A huge hit! {F} loses {dmg} health!', 'That\'s {dmg} health gone for {F}! Ouch!', '{W} lands a big one! {dmg} health off {F}!', 'What a commit! {dmg} damage to {F}!', '{W} just {did}! That\'s {dmg} damage!', 'Huge! {W} {did}, and {F} feels every line of it!'], { big: true, facts: [...healthFacts, ...msgFacts] });
  if (attack && nf >= 3 && (K === 'punch' || K === 'kick' || K === 'sweep') && !block) say('overwrite', 'impact', ['{W} overwrites {nw} files in {file}, and {F} can\'t merge fast enough!', '{nw} files overwritten in {file}! {F} is in a merge conflict!', '{W} rewrites {nw} of {F}\'s files, starting with {file}!', 'A big edit on {file}! {nw} of {F}\'s files gone!', '{W} rewrites {nw} files {where}!', 'Trouble {where}! {nw} of {F}\'s files gone!', '{W} goes after {F}\'s work {where}!', '{W} tears through {area}! {nw} files!'], { facts: [...heldFacts, ...msgFacts, ...whereFacts] });
  // (blow by blow: what the move is, as it lands, is blocked, or misses; with how the fight's going)
  if (attack && !h[66] && !h[9]) {
    let landed = 0;
    for (let j = Math.max(0, i - 4); j < i; j++) {
      const q = moves[j];
      if (ATTACK.has(KIND[q[4]] ?? '') && q[5] === w && !q[8] && !(q[31] > 0)) landed++;
    }
    vars.lastN = num(landed + 1);
    const momentum = landed >= 2 ? ['{W} is landing everything right now!', 'That\'s {lastN} of the last five for {W}!', '{W} has the momentum!', '{F} needs to answer, and fast!'] : [];
    if (block) say('guard', 'impact', [
      '{F} blocks it!',
      'Good guard from {F}!',
      '{F} takes it on the arms!',
      'Blocked! Nothing gets through!',
      '{F} covers up, and it holds!',
      'Tight defence from {F}!',
      '{F} gets the gloves up just in time!',
      'Solid parry from {F}!',
      'Brushed aside by {F}!',
      '{F} reads it all the way and blocks!',
      'Hands up from {F}, clean stop!',
      'Not getting through {F}\'s guard!',
      '{F} absorbs that one cleanly!',
      'High guard from {F}, shut right down!',
      '{F} sees it coming and shuts the door!',
      'No way through! {F} holds firm!',
    ]);
    else if (h[31] === 2) say('guard', 'impact', ['{F} jumps over the sweep!', 'Up and over! {F} hops the sweep!', '{F} skips over it!']);
    else if (h[31] > 0) say('guard', 'impact', ['{F} ducks under it!', 'Slips it! {F} is quick!', '{F} bobs under, and it misses!']);
    else if (K === 'punch') say('blow', 'impact', ['{W} lands a jab!', 'A straight right from {W}!', 'Left hook! {F} felt that!', '{W} goes to the body!', 'Jab, jab! {W} finds the range!', '{W} connects! {dmg} damage!', 'A sharp one from {W}!', '{F} eats a right hand!', 'Uppercut! {W} catches {F} clean!', 'A body shot from {W}!'], { facts: [...momentum, ...healthFacts] });
    else if (K === 'kick') say('blow', 'impact', ['A roundhouse from {W}!', '{W} kicks {F} in the ribs!', 'Front kick! {F} is pushed back!', 'A spinning kick, and it lands!', 'Big kick to the body!', '{W} with the high kick!', 'Thud! {W} kicks {F} square in the chest!'], { facts: [...momentum, ...healthFacts] });
    else if (K === 'sweep') say('blow', 'impact', ['{W} sweeps the legs!', 'Leg sweep! {F} goes down!', 'Down goes {F}, swept off their feet!', 'A low sweep from {W}!', '{W} takes the legs out from under {F}!'], { facts: [...momentum, ...healthFacts] });
    else if (K === 'special') say('blow', 'impact', ['An energy blast from {W}!', 'A big diff from {W} lights {F} up!', '{W} fires one off! Direct hit!', 'Here comes the big diff! It hits!'], { big: dmg >= 20, facts: [...momentum, ...healthFacts] });
  }
  // (close: level on health, or on files)
  if (n === 2 && attack && (block || dmg > 0) && hpOf(0) > 0 && hpOf(1) > 0 && Math.abs(hpOf(0) - hpOf(1)) <= 10) {
    const level = heldOf(0) === heldOf(1);
    say('close', 'impact', level
      ? ['We\'re level on files, this one could go either way!', 'Neck and neck! This one could go either way!', 'Not a file between them!']
      : ['Health\'s level, and this one could go either way!', 'Neck and neck! This one could go either way!', 'Barely anything between them on health!']);
  }
  // (the tale of the commit: what it was, in its own words)
  // (an easter egg: the time it was pushed, its message, its files; each said once or twice a fight)
  if (h[14] >= 0 && !many) {
    const d = Number.isFinite(h[15]) && h[15] > 0 ? new Date(h[15] * 1000) : null;
    vars.hour = d ? num(d.getHours() || 12) : '';
    vars.dayname = d ? ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'][d.getDay()] : '';
    vars.word = speak(String(rawMsg).trim().split(/\s+/)[0] ?? '');
    // (now and then, not often: three a fight at most, each kind once, far apart)
    const due = memory.eggCount < 3 && i - memory.lastEgg >= 25 && mix(seed * 5 + 77) % 100 < 50;
    for (const e of due ? eggs(h[15], rawMsg, rawPaths, nf) : []) {
      if (memory.eggs.has(e.key)) continue;
      memory.eggs.set(e.key, 1);
      memory.eggCount++;
      memory.lastEgg = i;
      out.push({ ev: 'egg', at: attack ? 'impact' : 'start', text: laugh(fill(pick(`egg-${e.key}`, e.lines, seed), vars), mix(seed * 11 + 5)) });
      break;
    }
  }
  if (attack && msg && !block) say('tale', 'impact', ['{W} commits {msg}, and it lands!', '{msg}, says {W}, and {F} pays for it!', 'That one was {msg}, from {W}!', '{W} with {msg}, straight at {F}!', '{W} is busy {where}!', 'Another change {where} from {W}!', 'Over in {area}, {W} with {msg}!']);
  // (colour: the state of play, for the quieter moments)
  if (n === 2 && (attack || K === 'charge')) {
    const lead = leader(h, n);
    vars.L = lead >= 0 ? speak(names[lead]) : W;
    vars.T = lead >= 0 ? speak(names[1 - lead]) : F;
    vars.hl = String(hpOf(lead >= 0 ? lead : w));
    vars.ht = String(hpOf(lead >= 0 ? 1 - lead : tgt));
    const tpls = K === 'charge'
      ? ['{W} is charging up, a commit at a time!', '{W} builds the meter. Something big is coming!', 'Quiet commit from {W}, but the meter is filling!']
      : lead >= 0
        ? ['{L} is in front, {hl} health to {ht}!', '{L} leads this one, and {T} needs to answer!', '{T} has work to do, down to {ht} health!', 'The edits keep coming! {L} is ahead!', '{L} holds the advantage, {hl} to {ht}!']
        : ['Nothing between them right now!', 'Commit after commit, and still level!'];
    say('colour', K === 'charge' ? 'start' : 'impact', tpls, { facts: K === 'charge' ? msgFacts : [] });
  }
  return out;
}

/** The slot with the most health left among the fighters still in (-1 if none, or a tie). */
function leader(h, n) {
  let best = -1, bestHp = 0, tie = false;
  for (let k = 0; k < Math.min(n, 4); k++) {
    const many = n > 2;
    if (many && h[SLOT + PER * k + 3]) continue; // (out)
    const hp = many ? h[SLOT + PER * k] : h[18 + k];
    if (hp > bestHp) { best = k; bestHp = hp; tie = false; }
    else if (hp === bestHp && hp > 0) tie = true;
  }
  return tie ? -1 : best;
}
