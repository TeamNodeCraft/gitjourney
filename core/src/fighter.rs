//! gitFighter: two of a repository's authors fight through its history, early-arcade style.
//!
//! The fight is the history replayed: every commit by either fighter is a move. Overwriting the
//! other's work (changing or deleting a file they touched last) is an attack, harder the more files
//! it takes and the higher the attacker stands on the leaderboard at that moment; a file its owner
//! touched in the last 3 days is blocked. Any other commit charges the super meter, and a full meter
//! makes the next commit a super. Points come from commits and hits; a K.O. wins the round; the
//! history's end decides on rounds, then points.
//!
//! [`Fight`] is the rules (plain functions of the history: the same history, the same fight).
//! [`Game`] plays a fight back on a clock and builds each frame's [`Scene`]: the arena, the
//! fighters and the effects as transformed boxes, spheres and quads with a material each, which
//! viz/ draws with wgpu. Nothing here knows about the web or the GPU.

use std::collections::HashMap;
use std::f32::consts::PI;

pub const HP: i32 = 100;
const BLOCK_S: f64 = 3.0 * 86400.0;
/// A wipe-out (a K.O.): the one wiped out held at least this many files this round, and now none
/// (with fewer at stake, losing them all leaves a sliver of health: too little to be wiped out).
pub const KO_MIN: u32 = 3;
const SLIVER: i32 = 8;
pub const METER_PER_COMMIT: i32 = 10;

/// JavaScript's Math.round for the non-negative numbers here (half up)
fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

// ------------------------------------------------------------ the history

/// The history as it has come in, oldest first: authors and paths interned.
#[derive(Default)]
pub struct History {
    authors: Vec<String>,
    author_ix: HashMap<String, u32>,
    paths: Vec<String>,
    path_ix: HashMap<String, u32>,
    commits: Vec<Commit>,
    counts: Vec<u32>,
}

struct Commit {
    ts: f64,
    author: u32,
    /// its subject line
    msg: String,
    /// placed after a newer commit than itself: rebased or cherry-picked
    rebased: bool,
    /// (path, action: 0 added, 1 modified, 2 removed)
    changes: Vec<(u32, u8)>,
}

impl History {
    pub fn add(&mut self, ts: f64, author: &str, changes: &[(&str, u8)]) {
        self.add_full(ts, author, "", false, changes);
    }
    /// A commit with its subject, and whether it was placed after a newer commit than itself
    /// (rebased or cherry-picked: an older commit than its parent in the history's order).
    pub fn add_full(&mut self, ts: f64, author: &str, msg: &str, rebased: bool, changes: &[(&str, u8)]) {
        let a = match self.author_ix.get(author) {
            Some(&a) => a,
            None => {
                let a = self.authors.len() as u32;
                self.authors.push(author.to_string());
                self.author_ix.insert(author.to_string(), a);
                self.counts.push(0);
                a
            }
        };
        self.counts[a as usize] += 1;
        let changes = changes
            .iter()
            .filter(|(p, _)| !p.is_empty())
            .map(|&(p, act)| {
                let id = match self.path_ix.get(p) {
                    Some(&id) => id,
                    None => {
                        let id = self.paths.len() as u32;
                        self.paths.push(p.to_string());
                        self.path_ix.insert(p.to_string(), id);
                        id
                    }
                };
                (id, act)
            })
            .collect();
        self.commits.push(Commit { ts, author: a, msg: msg.to_string(), rebased, changes });
    }
    pub fn len(&self) -> usize {
        self.commits.len()
    }
    pub fn is_empty(&self) -> bool {
        self.commits.is_empty()
    }
    pub fn path(&self, i: u32) -> &str {
        &self.paths[i as usize]
    }
    pub fn author(&self, i: u32) -> &str {
        &self.authors[i as usize]
    }
    pub fn author_index(&self, name: &str) -> Option<u32> {
        self.author_ix.get(name).copied()
    }
    /// The all-time leaderboard so far: (name, commits), most first (ties in order of appearance).
    pub fn roster(&self, limit: usize) -> Vec<(&str, u32)> {
        let mut v: Vec<(&str, u32)> = self.authors.iter().map(String::as_str).zip(self.counts.iter().copied()).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.truncate(limit);
        v
    }
}

// ------------------------------------------------------------ the rules

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Round = 0,
    Charge = 1,
    Punch = 2,
    Kick = 3,
    Sweep = 4,
    Special = 5,
    Super = 6,
    Final = 7,
    /// a rebased or cherry-picked commit: a dash out of the past
    Rebase = 8,
    /// wiping out the other's work (20+ of their files, or 10+ deleted, or "force push")
    ForcePush = 9,
    /// reverting the other's commit
    Revert = 10,
    /// reverting your own commit: it heals
    Undo = 11,
    /// a hotfix, urgent, critical or security commit: it heals
    Hotfix = 12,
    /// "fix typo", "oops", "fixup!", "forgot…": a stumble
    Fumble = 13,
}

impl Kind {
    pub fn dur(self) -> f64 {
        match self {
            Kind::Round => 1.9,
            Kind::Charge => 0.4,
            Kind::Punch => 0.9,
            Kind::Kick | Kind::Sweep => 0.95,
            Kind::Special => 1.2,
            Kind::Super => 1.5,
            Kind::Final => FINAL_S as f64,
            Kind::Rebase => 1.25,
            Kind::ForcePush => 1.8,
            Kind::Revert => 1.15,
            Kind::Undo | Kind::Hotfix => 0.9,
            Kind::Fumble => 0.95,
        }
    }
    /// where in the move (0..1) the blow lands
    pub fn impact(self) -> Option<f64> {
        match self {
            Kind::Punch => Some(0.45),
            Kind::Kick => Some(0.48),
            Kind::Sweep => Some(0.5),
            Kind::Special | Kind::Super => Some(0.62),
            Kind::Rebase => Some(0.55),
            Kind::ForcePush => Some(0.5),
            Kind::Revert => Some(0.6),
            _ => None,
        }
    }
}

impl Kind {
    /// a blow at the other fighter
    pub fn attack(self) -> bool {
        self.impact().is_some()
    }
}

pub const KO_EXTRA: f64 = 1.8;
/// the final bell's scene: the loser goes down, the camera moves in on the winner under a
/// spotlight, confetti, their celebration; the stats come up over it (www/fighter.js)
pub const FINAL_S: f32 = 11.0;
const COMBO_S: f64 = 1800.0; // (attacks this close, with no reply between, chain into a combo)

/// The most contributors in one fight: two in a pair fight, up to this many in the arena.
pub const MAX_FIGHTERS: usize = 4;
/// The bones' slots: BONE_SLOTS a fighter, then one identity bone (the cloth's vertices are placed
/// already), the last.
pub const IDENTITY_BONE: usize = MAX_FIGHTERS * BONE_SLOTS;
pub const BONE_TOTAL: usize = IDENTITY_BONE + 1;

/// Each fighter's state, in slots 0..n (a pair fight: 0 and 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    /// how many are fighting
    pub n: usize,
    pub hp: [i32; MAX_FIGHTERS],
    pub score: [i64; MAX_FIGHTERS],
    pub meter: [i32; MAX_FIGHTERS],
    /// a pair fight's rounds won; in the arena, the others each has eliminated
    pub rounds: [u32; MAX_FIGHTERS],
    pub round: u32,
    pub hits: [u32; MAX_FIGHTERS],
    pub commits: [u32; MAX_FIGHTERS],
    /// in the arena: eliminated (wiped out: their branch deleted)
    pub out: [bool; MAX_FIGHTERS],
    /// the ground (files either has committed to in the fight): how many; how many of their own
    /// each is still the last to have touched; and the most each has held this round (their
    /// health is held ÷ that)
    pub ground: u32,
    pub held: [u32; MAX_FIGHTERS],
    pub peak: [u32; MAX_FIGHTERS],
}

impl Default for State {
    fn default() -> Self {
        State { n: 2, hp: [HP; MAX_FIGHTERS], score: [0; MAX_FIGHTERS], meter: [0; MAX_FIGHTERS], rounds: [0; MAX_FIGHTERS], round: 1, hits: [0; MAX_FIGHTERS], commits: [0; MAX_FIGHTERS], out: [false; MAX_FIGHTERS], ground: 0, held: [0; MAX_FIGHTERS], peak: [0; MAX_FIGHTERS] }
    }
}

#[derive(Clone, Debug)]
pub struct Move {
    pub kind: Kind,
    /// who moves (a slot: 0 or 1 in a pair fight, up to MAX_FIGHTERS - 1 in the arena)
    pub w: usize,
    /// whom it's aimed at (the one whose files it changed most; a pair fight: the other)
    pub t: usize,
    pub ts: f64,
    /// the commit's index in the history (u32::MAX for rounds and the final bell)
    pub commit: u32,
    /// files of the other's it overwrote
    pub n: u32,
    pub dmg: i32,
    pub block: bool,
    pub ko: bool,
    pub perfect: bool,
    pub round: u32,
    /// the final bell: 0, 1, or -1 for a draw; and whether rounds decided it (else points)
    pub winner: i32,
    pub by_rounds: bool,
    /// (no K.O.s to tell them apart: the health left decided it, if it differed)
    pub by_health: bool,
    /// the first few overwritten files
    pub files: Vec<u32>,
    /// hit points the mover gained (an undo, a hotfix), or lost to their own fumble (negative)
    pub heal: i32,
    /// a blocked blow, got out of the way of instead: 1 ducked under, 2 jumped over (a sweep)
    pub evade: u8,
    /// the hit's place in a combo (1: no combo)
    pub combo: u32,
    /// of the other's files it changed, how many it deleted; and how old the newest of their work
    /// it overwrote was (seconds; NaN: none)
    pub gone: u32,
    pub reply: f64,
    /// the state after the move
    pub st: State,
}

impl Move {
    fn marker(kind: Kind, ts: f64, st: State) -> Move {
        Move { kind, w: 0, t: 1, ts, commit: u32::MAX, n: 0, dmg: 0, block: false, ko: false, perfect: false, round: st.round, winner: -1, by_rounds: false, by_health: false, files: Vec::new(), heal: 0, evade: 0, combo: 1, gone: 0, reply: f64::NAN, st }
    }
    pub fn dur(&self) -> f64 {
        self.kind.dur() + if self.ko { KO_EXTRA } else { 0.0 }
    }
}

pub struct Fight {
    /// the authors fighting, by slot (two: a pair fight; more: the arena)
    pub fighters: Vec<u32>,
    /// per path: who touched it last, and when
    owner: Vec<Option<(u32, f64)>>,
    counts: Vec<u32>,
    st: State,
    pub moves: Vec<Move>,
    pub over: bool,
    /// commits played so far
    stepped: usize,
    /// each subject's author, the latest (a revert names the subject it reverts)
    subjects: HashMap<String, u32>,
    /// the combo going: who, their last hit's time, how many
    chain: Option<(usize, f64, u32)>,
    /// a window of the history: commits before `from` only set the scene (who owns what, the
    /// leaderboard); the fight ends after commit `until` (exclusive)
    from: usize,
    until: usize,
    /// ordinary commits charge the meter without a move of their own (a fight's replay: only the
    /// exchanges, heals, fumbles and supers play)
    quiet: bool,
    /// the files each fighter has committed to (those both have are the contested ground)
    played: Vec<std::collections::HashSet<u32>>,
    /// (kept as ownership changes, not counted again each commit: a long history stays quick)
    /// for each file in play, which fighters have it at stake (a bit each); how many are in play;
    /// how many of their stake each holds
    stake_of: HashMap<u32, u8>,
    ground: u32,
    held: [u32; MAX_FIGHTERS],
    /// whom each fighter last fought (the arena: a blow that hits no one's files aims there)
    last_foe: [Option<usize>; MAX_FIGHTERS],
}

impl Fight {
    pub fn new(a: u32, b: u32) -> Fight {
        Fight::cast(vec![a, b])
    }

    /// A fight between these authors: two, a pair fight; three or four, the arena (a battle royal:
    /// a wipe-out eliminates, the last one standing wins).
    pub fn cast(fighters: Vec<u32>) -> Fight {
        let n = fighters.len().clamp(2, MAX_FIGHTERS);
        let st = State { n, ..State::default() };
        Fight { played: vec![Default::default(); n], stake_of: HashMap::new(), ground: 0, held: [0; MAX_FIGHTERS], last_foe: [None; MAX_FIGHTERS], fighters, owner: Vec::new(), counts: Vec::new(), st, moves: vec![Move::marker(Kind::Round, f64::NAN, st)], over: false, stepped: 0, subjects: HashMap::new(), chain: None, from: 0, until: usize::MAX, quiet: false }
    }

    /// The arena: more than two fighting at once.
    pub fn arena(&self) -> bool {
        self.fighters.len() > 2
    }

    /// A fight over one stretch of the history, commits `from..until`: what came before sets the
    /// scene, and the fight ends with the stretch.
    pub fn window(a: u32, b: u32, from: usize, until: usize) -> Fight {
        Fight::window_cast(vec![a, b], from, until)
    }
    pub fn window_cast(fighters: Vec<u32>, from: usize, until: usize) -> Fight {
        Fight { from, until, quiet: true, ..Fight::cast(fighters) }
    }

    /// Plays the history's commits not yet played (up to the window's end, where it finishes).
    pub fn catch_up(&mut self, h: &History) {
        while self.stepped < h.commits.len().min(self.until) {
            self.step(h, self.stepped);
            self.stepped += 1;
        }
        if self.stepped == self.until {
            self.finish();
        }
    }

    fn step(&mut self, h: &History, ci: usize) {
        let c = &h.commits[ci];
        if self.counts.len() < h.authors.len() {
            self.counts.resize(h.authors.len(), 0);
        }
        if self.owner.len() < h.paths.len() {
            self.owner.resize(h.paths.len(), None);
        }
        self.counts[c.author as usize] += 1;
        let w = self.fighters.iter().position(|&f| f == c.author);
        if let (Some(w), false) = (w, self.over || ci < self.from || w.is_some_and(|w| self.st.out[w])) {
            // (the target: whoever of the others still standing it overwrites most; reverting
            // someone's commit aims at them; else whoever it last fought)
            let n = self.fighters.len();
            let reverted_author = c.msg.strip_prefix("Revert \"").and_then(|r| r.strip_suffix('"')).and_then(|subject| self.subjects.get(subject).copied());
            let o = if n == 2 {
                1 - w
            } else {
                let mut best = (0u32, usize::MAX);
                for j in (0..n).filter(|&j| j != w && !self.st.out[j]) {
                    let hits = c.changes.iter().filter(|&&(p, act)| act != 0 && self.owner.get(p as usize).copied().flatten().is_some_and(|(who, _)| who == self.fighters[j])).count() as u32;
                    if hits > best.0 {
                        best = (hits, j);
                    }
                }
                let last = self.last_foe[w];
                let reverted = reverted_author.and_then(|a| self.fighters.iter().position(|&f| f == a)).filter(|&j| j != w && !self.st.out[j]);
                if best.0 > 0 {
                    best.1
                } else if let Some(j) = reverted.or(last.filter(|&j| !self.st.out[j])) {
                    j
                } else {
                    (1..n).map(|d| (w + d) % n).find(|&j| !self.st.out[j]).unwrap_or((w + 1) % n)
                }
            };
            let foe = self.fighters[o];
            let (mut hit, mut gone, mut defended, mut reply) = (Vec::new(), 0u32, false, f64::NAN);
            for &(p, act) in &c.changes {
                if act == 0 {
                    continue;
                }
                match self.owner[p as usize] {
                    Some((who, ts)) if who == foe => {
                        hit.push(p);
                        if act == 2 {
                            gone += 1;
                        }
                        if c.ts - ts < BLOCK_S {
                            defended = true;
                        }
                        if !(reply <= c.ts - ts) {
                            reply = c.ts - ts;
                        }
                    }
                    _ => {}
                }
            }
            // (the commit lands: who touched what last, and the contested ground, then each
            // fighter's hold on it)
            self.take(c, true);
            let held = self.holdings();
            let mine = self.counts[c.author as usize];
            let theirs = self.counts.get(foe as usize).copied().unwrap_or(0);
            let rank = 1 + self.counts.iter().filter(|&&n| n > mine).count();
            // (higher on the leaderboard, harder hits)
            let power = 1.0 + if mine > theirs { 0.25 } else { 0.0 } + if rank == 1 { 0.25 } else if rank <= 3 { 0.15 } else if rank <= 10 { 0.05 } else { 0.0 };
            let n = hit.len() as u32;
            // what the commit's message says it is
            let low = c.msg.to_lowercase();
            let words: Vec<&str> = low.split(|ch: char| !ch.is_alphanumeric()).filter(|x| !x.is_empty()).collect();
            let has = |w: &[&str]| words.iter().any(|x| w.contains(x));
            let reverted = reverted_author;
            let forced = n >= 20 || gone >= 10 || (n > 0 && (low.contains("force push") || low.contains("force-push") || low.contains("push --force") || low.contains("push -f")));
            let hotfix = has(&["hotfix", "urgent", "critical", "security"]) || low.contains("hot fix") || low.contains("hot-fix");
            let fumble = has(&["typo", "typos", "oops", "whoops", "forgot", "oopsie"]) || low.starts_with("fixup!") || low.starts_with("squash!");
            let base = if n > 0 { (28f64).min((4.0 + 3.0 * (n as f64).sqrt()) * power) } else { 0.0 };

            let quiet = self.quiet;
            let st = &mut self.st;
            st.commits[w] += 1;
            // (in a fight's replay, ordinary commits neither score nor charge: only the exchanges do)
            let commit_points = round(10.0 * power) as i64;
            if !quiet {
                st.score[w] += commit_points;
            }
            let mut mv = Move { kind: Kind::Charge, w, t: o, ts: c.ts, commit: ci as u32, n, dmg: 0, block: false, ko: false, perfect: false, round: st.round, winner: -1, by_rounds: false, by_health: false, files: hit.iter().take(3).copied().collect(), heal: 0, evade: 0, combo: 1, gone, reply, st: *st };
            let super_ready = st.meter[w] >= 100;
            // (the move, and its damage before blocks and combos)
            let mut dmg = 0.0;
            if reverted == Some(foe) {
                mv.kind = Kind::Revert;
                dmg = base.max(10.0 * power);
            } else if reverted == Some(c.author) {
                mv.kind = Kind::Undo;
                mv.heal = 10;
            } else if forced {
                mv.kind = Kind::ForcePush;
                dmg = (40f64).min((16.0 + 3.0 * (n as f64).sqrt()) * power);
            } else if super_ready {
                mv.kind = Kind::Super;
                dmg = base + 12.0 * power;
                st.meter[w] = 0;
            } else if c.rebased {
                mv.kind = Kind::Rebase;
                dmg = (30f64).min(base + 6.0 * power);
                st.meter[w] = (st.meter[w] + 8).min(100);
            } else if n > 0 {
                dmg = base;
                mv.kind = if gone > 0 && gone * 2 >= n {
                    Kind::Sweep
                } else if n >= 8 {
                    Kind::Special
                } else if n >= 3 {
                    Kind::Kick
                } else {
                    Kind::Punch
                };
            } else if hotfix {
                mv.kind = Kind::Hotfix;
                mv.heal = 6;
            } else if fumble {
                mv.kind = Kind::Fumble;
                mv.heal = -2;
            }
            if mv.kind.attack() {
                // (only an ordinary blow can be blocked: a force push, a rebase out of the past,
                // a revert or a super can't)
                if defended && matches!(mv.kind, Kind::Punch | Kind::Kick | Kind::Sweep | Kind::Special) {
                    mv.block = true;
                    dmg *= 0.3;
                    // (often the defender gets out of the way instead: under a high blow, over a
                    // sweep; the same move always the same way)
                    if hash(ci as u32 ^ 0x5BD1_E995) < 0.6 {
                        mv.evade = if mv.kind == Kind::Sweep { 2 } else { 1 };
                    }
                }
                // (a combo: hits by the same fighter close together, no reply between)
                mv.combo = match self.chain {
                    Some((who, last, k)) if who == w && c.ts - last <= COMBO_S => k + 1,
                    _ => 1,
                };
                self.chain = Some((w, c.ts, mv.combo));
                dmg *= 1.0 + 0.15 * (mv.combo.min(4) - 1) as f64;
                // (the power of the blow (its size, the leaderboard, a combo) scores; the health
                // it costs is the code the other lost)
                let power_pts = (round(dmg) as i32).max(1);
                let before = st.hp[o];
                Self::hold(st, held);
                let dmg = before - st.hp[o];
                mv.dmg = dmg.max(0);
                st.hits[w] += 1;
                st.score[w] += power_pts as i64 * 10 + if mv.combo > 1 { 50 * mv.combo as i64 } else { 0 };
                // (taking a hit builds meter, as in the arcades)
                st.meter[o] = (st.meter[o] + 4).min(100);
                if mv.kind != Kind::Super {
                    st.meter[w] = (st.meter[w] + 3).min(100);
                }
                // a wipe-out: none of the files the other fought over (at least KO_MIN of them
                // held this round) still last touched by them. In the arena it eliminates (and
                // anyone else it left with nothing goes out with them)
                if st.n > 2 {
                    for j in 0..st.n {
                        if j != w && !st.out[j] && st.held[j] == 0 && st.peak[j] >= KO_MIN {
                            st.out[j] = true;
                            st.hp[j] = 0;
                            st.rounds[w] += 1;
                            st.score[w] += 1000;
                            if j == o {
                                mv.ko = true;
                                mv.perfect = st.hp[w] == HP;
                            }
                        }
                    }
                } else if st.held[o] == 0 && st.peak[o] >= KO_MIN {
                    mv.ko = true;
                    st.hp[o] = 0;
                    st.rounds[w] += 1;
                    mv.perfect = st.hp[w] == HP;
                    st.score[w] += 1000 + if mv.perfect { 2000 } else { 0 };
                }
            } else {
                self.chain = None;
                // (no blow: what it did to the ground is still health, theirs: taking back files
                // nobody holds heals, a typo fix or an undo heals or costs only that way)
                let before = st.hp[w];
                Self::hold(st, held);
                mv.heal = st.hp[w] - before;
                match mv.kind {
                    Kind::Undo | Kind::Hotfix => st.meter[w] = (st.meter[w] + METER_PER_COMMIT / 2).min(100),
                    Kind::Fumble => st.meter[w] = (st.meter[w] + 5).min(100),
                    _ if quiet => {}
                    _ => st.meter[w] = (st.meter[w] + METER_PER_COMMIT).min(100),
                }
            }
            if quiet && mv.kind != Kind::Charge {
                st.score[w] += commit_points;
            }
            // (a finishing blow isn't got out of the way of: they go down)
            if mv.ko {
                mv.evade = 0;
            }
            mv.st = *st;
            let ko = mv.ko;
            if mv.kind.attack() {
                self.last_foe[w] = Some(o);
                self.last_foe[o] = Some(w);
            }
            if !(self.quiet && mv.kind == Kind::Charge) {
                self.moves.push(mv);
            }
            if st.n > 2 {
                // (the arena: the last one standing has won)
                if (0..st.n).filter(|&j| !st.out[j]).count() <= 1 {
                    self.finish();
                }
            } else if ko {
                // (the next round: each starts from what they hold now)
                self.chain = None;
                st.round += 1;
                st.peak = st.held;
                st.hp = [HP; MAX_FIGHTERS];
                self.moves.push(Move::marker(Kind::Round, c.ts, *st));
            }
        } else {
            self.take(c, ci >= self.from && !self.over);
            if ci + 1 == self.from {
                // (where the fight starts: what each holds is their full health)
                let (ground, held) = self.holdings();
                self.st.ground = ground;
                self.st.held = held;
                self.st.peak = held;
                self.st.hp = [HP; MAX_FIGHTERS];
            } else if ci >= self.from && !self.over {
                // (a third author: the ground shifts under them)
                let held = self.holdings();
                Self::hold(&mut self.st, held);
            }
        }
        if !c.msg.is_empty() {
            self.subjects.insert(c.msg.clone(), c.author);
        }
    }

    /// A commit lands. In the fight, the files it changes join its author's stake, and any of
    /// the other's it changes join theirs (what's taken from you was yours); the most each holds
    /// counts what they held just before it. Then who touched each file last (everyone's commits
    /// count: a third author takes a file from both).
    fn take(&mut self, c: &Commit, in_fight: bool) {
        let k = self.fighters.iter().position(|&f| f == c.author);
        if let (Some(k), true) = (k, in_fight) {
            for &(p, _) in &c.changes {
                self.add_stake(k, p);
                if let Some((who, _)) = self.owner[p as usize] {
                    if let Some(j) = self.fighters.iter().position(|&f| f == who).filter(|&j| j != k) {
                        self.add_stake(j, p);
                    }
                }
            }
            for j in 0..self.fighters.len() {
                self.st.peak[j] = self.st.peak[j].max(self.held[j]);
            }
        }
        for &(p, act) in &c.changes {
            let new = if act == 2 { None } else { Some((c.author, c.ts)) };
            // (the files held follow the change of hands)
            if let Some(&mask) = self.stake_of.get(&p) {
                let (was, now) = (self.owner[p as usize].map(|o| o.0), new.map(|o| o.0));
                if was != now {
                    for j in (0..self.fighters.len()).filter(|&j| mask & (1 << j) != 0) {
                        if was == Some(self.fighters[j]) {
                            self.held[j] -= 1;
                        }
                        if now == Some(self.fighters[j]) {
                            self.held[j] += 1;
                        }
                    }
                }
            }
            self.owner[p as usize] = new;
        }
    }

    /// File `p` joins fighter `j`'s stake (counted as held if it's theirs now).
    fn add_stake(&mut self, j: usize, p: u32) {
        if !self.played[j].insert(p) {
            return;
        }
        let mask = self.stake_of.entry(p).or_insert(0);
        if *mask == 0 {
            self.ground += 1;
        }
        *mask |= 1 << j;
        if self.owner[p as usize].is_some_and(|(who, _)| who == self.fighters[j]) {
            self.held[j] += 1;
        }
    }

    /// The ground (every file in either fighter's stake) and each one's hold on their stake: how
    /// many of those files they're still the last to have touched.
    fn holdings(&self) -> (u32, [u32; MAX_FIGHTERS]) {
        (self.ground, self.held)
    }

    /// Health from the ground: each fighter's hold on it against the most they've held this round
    /// (full while they've held none).
    fn hold(st: &mut State, (ground, held): (u32, [u32; MAX_FIGHTERS])) {
        st.ground = ground;
        st.held = held;
        for k in 0..st.n {
            if st.out[k] {
                continue;
            }
            st.peak[k] = st.peak[k].max(held[k]);
            st.hp[k] = if st.peak[k] == 0 {
                HP
            } else if held[k] == 0 && st.peak[k] < KO_MIN {
                SLIVER
            } else {
                (HP as u32 * held[k] / st.peak[k]) as i32
            };
        }
    }

    /// The history's end: the winner on rounds, then points.
    pub fn finish(&mut self) {
        if self.over {
            return;
        }
        self.over = true;
        let st = self.st;
        let ts = self.moves.iter().rev().map(|m| m.ts).find(|t| !t.is_nan()).unwrap_or(f64::NAN);
        if st.n > 2 {
            // the arena: the last one standing; else, of those still in, the most files held (their
            // health), then points
            let alive: Vec<usize> = (0..st.n).filter(|&k| !st.out[k]).collect();
            let mut m = Move::marker(Kind::Final, ts, st);
            if alive.len() == 1 {
                m.winner = alive[0] as i32;
                m.by_rounds = true;
            } else {
                let key = |k: usize| (st.hp[k], st.score[k]);
                let best = alive.iter().copied().max_by_key(|&k| key(k)).unwrap_or(0);
                let tied = alive.iter().filter(|&&k| key(k) == key(best)).count() > 1;
                m.winner = if tied { -1 } else { best as i32 };
                m.by_health = alive.iter().filter(|&&k| st.hp[k] == st.hp[best]).count() == 1;
            }
            // (the one who went out last, or the runner-up: shown going down)
            m.t = self.moves.iter().rev().find(|x| x.ko).map(|x| x.t).unwrap_or_else(|| alive.iter().copied().find(|&k| k as i32 != m.winner).unwrap_or(0));
            self.moves.push(m);
            return;
        }
        let by_rounds = st.rounds[0] != st.rounds[1];
        let by_health = !by_rounds && st.hp[0] != st.hp[1];
        let winner = if by_rounds {
            if st.rounds[0] > st.rounds[1] { 0 } else { 1 }
        } else if by_health {
            if st.hp[0] > st.hp[1] { 0 } else { 1 }
        } else if st.score[0] != st.score[1] {
            if st.score[0] > st.score[1] { 0 } else { 1 }
        } else {
            -1
        };
        let mut m = Move::marker(Kind::Final, ts, st);
        m.winner = winner;
        m.by_rounds = by_rounds;
        m.by_health = by_health;
        self.moves.push(m);
    }

    pub fn state(&self) -> &State {
        &self.st
    }

    /// Each fighter's numbers for the end card, in git's terms, over the moves so far.
    pub fn stats(&self) -> Vec<Stats> {
        let mut out = vec![Stats::default(); self.fighters.len()];
        for m in &self.moves {
            if m.commit == u32::MAX {
                continue;
            }
            let st = &mut out[m.w];
            match m.kind {
                Kind::Rebase => st.rebases += 1,
                Kind::ForcePush => st.force_pushes += 1,
                Kind::Revert => st.reverts += 1,
                Kind::Undo => st.undos += 1,
                Kind::Hotfix => st.hotfixes += 1,
                Kind::Fumble => st.typo_fixes += 1,
                _ => {}
            }
            if m.n > 0 {
                st.overwrites += 1;
                st.files += m.n;
                st.deleted += m.gone;
                st.best_streak = st.best_streak.max(m.combo);
                if m.block {
                    st.edit_war += 1;
                }
                if m.reply.is_finite() && (st.fastest_reply < 0.0 || m.reply < st.fastest_reply) {
                    st.fastest_reply = m.reply;
                }
            }
        }
        for k in 0..self.fighters.len() {
            out[k].commits = self.st.commits[k];
            out[k].wipe_outs = self.st.rounds[k];
            out[k].held = self.st.held[k];
            out[k].stake = self.played[k].len() as u32;
        }
        out
    }
}

/// A fighter's fight in git's terms (the end card's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    /// their commits in the fight; those that changed the other's files, how many files, how
    /// many of them deleted
    pub commits: u32,
    pub overwrites: u32,
    pub files: u32,
    pub deleted: u32,
    /// times they took every last file of the other's (rounds won)
    pub wipe_outs: u32,
    /// at the end: how many of the files they committed to (or had taken from them) are still
    /// last touched by them, of how many
    pub held: u32,
    pub stake: u32,
    /// overwrites of the other's work less than three days old (an edit war), and the quickest
    /// (seconds since the other touched it; -1: none)
    pub edit_war: u32,
    pub fastest_reply: f64,
    /// most overwrites in a row with no reply between (each within 30 minutes)
    pub best_streak: u32,
    pub force_pushes: u32,
    pub rebases: u32,
    /// reverts of the other's commits; of their own
    pub reverts: u32,
    pub undos: u32,
    pub hotfixes: u32,
    pub typo_fixes: u32,
}

impl Default for Stats {
    fn default() -> Self {
        Stats { commits: 0, overwrites: 0, files: 0, deleted: 0, wipe_outs: 0, held: 0, stake: 0, edit_war: 0, fastest_reply: -1.0, best_streak: 0, force_pushes: 0, rebases: 0, reverts: 0, undos: 0, hotfixes: 0, typo_fixes: 0 }
    }
}

// ------------------------------------------------------------ the fights in a history

/// A fight found in the history: two authors changing or deleting files the other touched last,
/// back and forth, with no long pause between.
#[derive(Clone, Debug, PartialEq)]
pub struct Episode {
    /// who struck first, and who answered
    pub a: u32,
    pub b: u32,
    /// the commits it spans (`from..until`) and its dates
    pub from: usize,
    pub until: usize,
    pub start: f64,
    pub end: f64,
    /// commits that overwrote the other's work, and each side's share
    pub exchanges: u32,
    pub hits: [u32; 2],
    /// the files fought over most: (path, times)
    pub files: Vec<(u32, u32)>,
}

/// how long a fight can pause and still be the same fight
pub const EPISODE_GAP_S: f64 = 21.0 * 86400.0;
/// the fewest exchanges that make a fight (each side landing at least one)
pub const EPISODE_MIN: u32 = 3;
/// A pair fight's most exchanges: a longer run carries on as their next fight (a busy repository
/// gives many fights a few minutes long, not one that lasts an hour).
pub const EPISODE_MAX: u32 = 60;

/// The fights in a history, oldest first: each run of exchanges between the same two authors
/// (one changing or deleting files the other touched last) with no pause over three weeks,
/// three exchanges at least and both sides landing one. Lockfiles don't count.
/// Files everyone's builds rewrite (lockfiles): changing one isn't taking on anyone's work.
fn churn(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    matches!(name, "Cargo.lock" | "package-lock.json" | "yarn.lock" | "pnpm-lock.yaml" | "Gemfile.lock" | "poetry.lock" | "composer.lock" | "go.sum" | "Pipfile.lock" | "flake.lock" | "bun.lockb" | "uv.lock")
}

/// A battle in the history: three or more authors overwriting each other's work in the same area of
/// the code (a folder, see `area`), no pause over EPISODE_GAP_S, at most BATTLE_MAX exchanges, each of at least three both hitting and being hit. The arena
/// fights it out between the most involved (up to MAX_FIGHTERS).
#[derive(Clone, Debug, PartialEq)]
pub struct Battle {
    /// the authors in the ring, most involved first
    pub cast: Vec<u32>,
    /// how many authors took part in all
    pub authors: u32,
    pub from: usize,
    pub until: usize,
    pub start: f64,
    pub end: f64,
    pub exchanges: u32,
    /// each of the cast's overwrites of the others' work
    pub hits: Vec<u32>,
    /// the files most fought over, and how often
    pub files: Vec<(u32, u32)>,
}

/// A battle needs at least this many exchanges, and has at most this many (a longer one carries on
/// as the next battle).
pub const BATTLE_MIN: u32 = 6;
pub const BATTLE_MAX: u32 = 120;

/// The area of the code a file is in, for battles: its folder (the top two levels of it).
fn area(path: &str) -> &str {
    let mut cut = 0;
    for (n, (i, _)) in path.match_indices('/').enumerate() {
        if n >= 2 {
            break;
        }
        cut = i;
    }
    &path[..cut]
}

/// The battles in a history (see Battle), in the order they started.
pub fn find_battles(h: &History) -> Vec<Battle> {
    struct Open {
        b: Battle,
        /// the area it's fought over
        area: String,
        files: HashMap<u32, u32>,
        /// each author's (hits, been hit, first seen)
        people: HashMap<u32, (u32, u32, usize)>,
    }
    let close = |o: Open, done: &mut Vec<Battle>| {
        let both = o.people.values().filter(|p| p.0 > 0 && p.1 > 0).count();
        if o.b.exchanges < BATTLE_MIN || both < 3 {
            return;
        }
        let mut people: Vec<(u32, (u32, u32, usize))> = o.people.into_iter().collect();
        people.sort_by(|x, y| (y.1 .0 + y.1 .1).cmp(&(x.1 .0 + x.1 .1)).then(x.1 .2.cmp(&y.1 .2)));
        let mut b = o.b;
        b.authors = people.len() as u32;
        people.truncate(MAX_FIGHTERS);
        b.cast = people.iter().map(|p| p.0).collect();
        b.hits = people.iter().map(|p| p.1 .0).collect();
        let mut f: Vec<(u32, u32)> = o.files.into_iter().collect();
        f.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
        f.truncate(5);
        b.files = f;
        done.push(b);
    };
    let mut owner: Vec<Option<u32>> = vec![None; h.paths.len()];
    let mut open: Vec<Open> = Vec::new();
    let mut done: Vec<Battle> = Vec::new();
    for (ci, c) in h.commits.iter().enumerate() {
        // (battles gone quiet, or long enough, are over)
        let mut i = 0;
        while i < open.len() {
            if c.ts - open[i].b.end > EPISODE_GAP_S || open[i].b.exchanges >= BATTLE_MAX {
                close(open.remove(i), &mut done);
            } else {
                i += 1;
            }
        }
        let mut victims: Vec<(u32, Vec<u32>)> = Vec::new();
        for &(p, act) in &c.changes {
            if act == 0 || churn(&h.paths[p as usize]) {
                continue;
            }
            if let Some(y) = owner[p as usize] {
                if y != c.author {
                    match victims.iter_mut().find(|v| v.0 == y) {
                        Some(v) => v.1.push(p),
                        None => victims.push((y, vec![p])),
                    }
                }
            }
        }
        for (y, paths) in victims {
            // (the battle it belongs to: the one over this area of the code)
            let here = area(&h.paths[paths[0] as usize]);
            let at = open.iter().position(|o| o.area == here);
            let o = match at {
                Some(i) => &mut open[i],
                None => {
                    open.push(Open {
                        b: Battle { cast: Vec::new(), authors: 0, from: ci, until: ci + 1, start: c.ts, end: c.ts, exchanges: 0, hits: Vec::new(), files: Vec::new() },
                        area: here.to_string(),
                        files: HashMap::new(),
                        people: HashMap::new(),
                    });
                    open.last_mut().unwrap()
                }
            };
            o.b.until = ci + 1;
            o.b.end = c.ts;
            o.b.exchanges += 1;
            o.people.entry(c.author).or_insert((0, 0, ci)).0 += 1;
            o.people.entry(y).or_insert((0, 0, ci)).1 += 1;
            for p in paths {
                *o.files.entry(p).or_insert(0) += 1;
            }
        }
        for &(p, act) in &c.changes {
            owner[p as usize] = if act == 2 { None } else { Some(c.author) };
        }
    }
    for o in open {
        close(o, &mut done);
    }
    done.sort_by(|x, y| x.from.cmp(&y.from));
    done
}

pub fn find_fights(h: &History) -> Vec<Episode> {
    struct Open {
        e: Episode,
        files: HashMap<u32, u32>,
    }
    let mut owner: Vec<Option<u32>> = vec![None; h.paths.len()];
    let mut open: HashMap<(u32, u32), Open> = HashMap::new();
    let mut done: Vec<Episode> = Vec::new();
    let close = |o: Open, done: &mut Vec<Episode>| {
        let mut e = o.e;
        if e.exchanges >= EPISODE_MIN && e.hits[0] > 0 && e.hits[1] > 0 {
            let mut f: Vec<(u32, u32)> = o.files.into_iter().collect();
            f.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
            f.truncate(5);
            e.files = f;
            done.push(e);
        }
    };
    for (ci, c) in h.commits.iter().enumerate() {
        // whose work this commit overwrites, and which of their files
        let mut victims: Vec<(u32, Vec<u32>)> = Vec::new();
        for &(p, act) in &c.changes {
            if act == 0 || churn(&h.paths[p as usize]) {
                continue;
            }
            if let Some(y) = owner[p as usize] {
                if y != c.author {
                    match victims.iter_mut().find(|v| v.0 == y) {
                        Some(v) => v.1.push(p),
                        None => victims.push((y, vec![p])),
                    }
                }
            }
        }
        for (y, paths) in victims {
            let key = (c.author.min(y), c.author.max(y));
            if open.get(&key).is_some_and(|o| c.ts - o.e.end > EPISODE_GAP_S || o.e.exchanges >= EPISODE_MAX) {
                close(open.remove(&key).unwrap(), &mut done);
            }
            let o = open.entry(key).or_insert_with(|| Open {
                e: Episode { a: c.author, b: y, from: ci, until: ci + 1, start: c.ts, end: c.ts, exchanges: 0, hits: [0, 0], files: Vec::new() },
                files: HashMap::new(),
            });
            o.e.until = ci + 1;
            o.e.end = c.ts;
            o.e.exchanges += 1;
            o.e.hits[if c.author == o.e.a { 0 } else { 1 }] += 1;
            for p in paths {
                *o.files.entry(p).or_insert(0) += 1;
            }
        }
        for &(p, act) in &c.changes {
            owner[p as usize] = if act == 2 { None } else { Some(c.author) };
        }
    }
    for (_, o) in open {
        close(o, &mut done);
    }
    done.sort_by(|x, y| x.from.cmp(&y.from).then(x.a.cmp(&y.a)).then(x.b.cmp(&y.b)));
    done
}

// ------------------------------------------------------------ matrices (column-major)

pub type M4 = [f32; 16];
const I4: M4 = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

fn mul(a: &M4, b: &M4) -> M4 {
    let mut o = [0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = a[r] * b[c * 4] + a[4 + r] * b[c * 4 + 1] + a[8 + r] * b[c * 4 + 2] + a[12 + r] * b[c * 4 + 3];
        }
    }
    o
}
fn tr(m: &M4, x: f32, y: f32, z: f32) -> M4 {
    let mut t = I4;
    t[12] = x;
    t[13] = y;
    t[14] = z;
    mul(m, &t)
}
fn sc(m: &M4, x: f32, y: f32, z: f32) -> M4 {
    let mut t = I4;
    t[0] = x;
    t[5] = y;
    t[10] = z;
    mul(m, &t)
}
fn rz(m: &M4, a: f32) -> M4 {
    let (s, c) = a.sin_cos();
    let mut t = I4;
    t[0] = c;
    t[1] = s;
    t[4] = -s;
    t[5] = c;
    mul(m, &t)
}
fn ry(m: &M4, a: f32) -> M4 {
    let (s, c) = a.sin_cos();
    let mut t = I4;
    t[0] = c;
    t[2] = -s;
    t[8] = s;
    t[10] = c;
    mul(m, &t)
}
fn rx(m: &M4, a: f32) -> M4 {
    let (s, c) = a.sin_cos();
    let mut t = I4;
    t[5] = c;
    t[6] = s;
    t[9] = -s;
    t[10] = c;
    mul(m, &t)
}
fn at(x: f32, y: f32, z: f32) -> M4 {
    tr(&I4, x, y, z)
}
fn persp(fovy: f32, asp: f32, n: f32, f: f32) -> M4 {
    let t = 1.0 / (fovy / 2.0).tan();
    let mut m = [0f32; 16];
    m[0] = t / asp;
    m[5] = t;
    // (depth 0..1, as wgpu wants)
    m[10] = f / (n - f);
    m[11] = -1.0;
    m[14] = f * n / (n - f);
    m
}
type V3 = [f32; 3];
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn norm(v: V3) -> V3 {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / l, v[1] / l, v[2] / l]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn look_at(e: V3, a: V3) -> (M4, V3, V3) {
    let z = norm(sub(e, a));
    let x = norm(cross([0., 1., 0.], z));
    let y = cross(z, x);
    let mut m = I4;
    m[0] = x[0];
    m[4] = x[1];
    m[8] = x[2];
    m[1] = y[0];
    m[5] = y[1];
    m[9] = y[2];
    m[2] = z[0];
    m[6] = z[1];
    m[10] = z[2];
    m[12] = -(x[0] * e[0] + x[1] * e[1] + x[2] * e[2]);
    m[13] = -(y[0] * e[0] + y[1] * e[1] + y[2] * e[2]);
    m[14] = -(z[0] * e[0] + z[1] * e[1] + z[2] * e[2]);
    (m, x, y)
}

// ------------------------------------------------------------ the scene

/// One shape to draw: its transform, colour (linear, with alpha) and material
/// (`p`: glow, mode, specular, variant). Modes: 0 lit, 1 floor (variant 0 boards, 1 stone),
/// 2 unlit, 3 soft disc (a quad, fading to its edge), 4 sky, 5 building (lit windows).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub m: M4,
    pub color: [f32; 4],
    pub p: [f32; 4],
}

pub const OPAQUE: usize = 0;
pub const BLEND: usize = 1;
pub const ADD: usize = 2;
pub const CUBE: usize = 0;
pub const SPHERE: usize = 1;
pub const QUAD: usize = 2;
pub const CYL: usize = 3;
pub const MESHES: usize = 4;

const LIT: f32 = 0.0;
const FLOOR: f32 = 1.0;
const UNLIT: f32 = 2.0;
const DISC: f32 = 3.0;
const SKY: f32 = 4.0;
const BUILDING: f32 = 5.0;
const SKIN: f32 = 6.0;
const METAL: f32 = 7.0;

/// A room's light, as the shader takes it: fog (rgb, how far it reaches), the key light's
/// direction (w: a hit's flash) and colour, the ambient from above and below (w: the time), and
/// up to 8 point lights (position and reach; colour).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Env {
    pub fog: [f32; 4],
    pub key_dir: [f32; 4],
    pub key: [f32; 4],
    pub sky: [f32; 4],
    pub ground: [f32; 4],
    pub lights: [[f32; 4]; 8],
    pub light_cols: [[f32; 4]; 8],
    /// spheres (centre, radius) roughly filling the fighters' bodies: what the floor and the
    /// walls are shaded as hidden by (their ambient occlusion, a soft contact shadow)
    pub occ: [[f32; 4]; 16],
}

impl Env {
    fn new(fog: V3, far: f32, key_dir: V3, key: V3, sky: V3, ground: V3) -> Env {
        let d = norm(key_dir);
        Env { fog: [fog[0], fog[1], fog[2], far], key_dir: [d[0], d[1], d[2], 0.0], key: [key[0], key[1], key[2], 0.0], sky: [sky[0], sky[1], sky[2], 0.0], ground: [ground[0], ground[1], ground[2], 0.0], ..Default::default() }
    }
    fn light(&mut self, p: V3, reach: f32, c: V3) {
        if let Some(i) = self.light_cols.iter().position(|l| l[3] == 0.0) {
            self.lights[i] = [p[0], p[1], p[2], reach];
            self.light_cols[i] = [c[0], c[1], c[2], 1.0];
        }
    }
}

/// A frame: the parts by pass (opaque, blended, additive) and mesh (cube, sphere, quad), drawn in
/// that order, and the camera.
#[derive(Default)]
pub struct Scene {
    /// all the parts, each pass's meshes one after another
    pub parts: Vec<Part>,
    /// [pass][mesh]: (first, count) in `parts`
    pub ranges: [[(u32, u32); MESHES]; 3],
    /// the room's light
    pub env: Env,
    pub vp: M4,
    pub eye: V3,
    /// a hit's flash (0..1): the light brightens for a moment
    pub flash: f32,
    pub time: f32,
    /// the damage number: clip x, y, its age (0..1; above 1 none) and the damage
    pub dmg: [f32; 4],
    buckets: [[Vec<Part>; MESHES]; 3],
    /// the human fighters' skinned bodies (made for their looks), the bones that deform them
    /// (BONE_SLOTS a fighter), and their draws: (whose body, its placing, colour and glow; p.w is
    /// the first of its bones)
    pub skin_meshes: [Option<std::rc::Rc<SkinMesh>>; MAX_FIGHTERS],
    pub bones: Vec<M4>,
    pub skins: Vec<(usize, Part)>,
    /// each fighter's simulated cloth sheets as a mesh this frame (in their own space), drawn as
    /// skins 2 and 3
    pub cloth: [(Vec<SkinVert>, Vec<u32>); MAX_FIGHTERS],
    right: V3,
    up: V3,
}

impl Scene {
    fn put(&mut self, pass: usize, mesh: usize, m: M4, color: [f32; 4], p: [f32; 4]) {
        self.buckets[pass][mesh].push(Part { m, color, p });
    }
    fn lit(&mut self, mesh: usize, m: M4, c: V3, glow: f32, spec: f32) {
        self.put(OPAQUE, mesh, m, [c[0], c[1], c[2], 1.0], [glow, LIT, spec, 0.0]);
    }
    /// a soft glowing disc facing the camera
    fn glow(&mut self, p: V3, size: f32, c: V3, alpha: f32) {
        let (r, u) = (self.right, self.up);
        let m = [r[0] * size, r[1] * size, r[2] * size, 0., u[0] * size, u[1] * size, u[2] * size, 0., 0., 0., size, 0., p[0], p[1], p[2], 1.];
        self.put(ADD, QUAD, m, [c[0], c[1], c[2], alpha], [0., DISC, 0., 0.]);
    }
    fn finish(&mut self) {
        self.parts.clear();
        for pass in 0..3 {
            for mesh in 0..MESHES {
                let b = &mut self.buckets[pass][mesh];
                self.ranges[pass][mesh] = (self.parts.len() as u32, b.len() as u32);
                self.parts.append(b);
            }
        }
    }
}

// ------------------------------------------------------------ the fighters

const LEAN: usize = 0;
const Y: usize = 1;
const CROUCH: usize = 2;
const FALL: usize = 3;
const SHL: usize = 4;
const ELL: usize = 5;
const SHR: usize = 6;
const ELR: usize = 7;
const HIPL: usize = 8;
const KNL: usize = 9;
const HIPR: usize = 10;
const KNR: usize = 11;
const TWIST: usize = 12;
type Pose = [f32; 13];

const STANCE: Pose = [0.12, 0.0, 0.08, 0.0, 0.95, 1.75, 0.55, 2.1, 0.4, -0.45, -0.3, -0.3, 0.0];

fn pose_of(name: &str) -> Pose {
    let mut p = STANCE;
    let set: &[(usize, f32)] = match name {
        "punch" => &[(LEAN, 0.32), (SHR, 1.6), (ELR, 0.05), (SHL, 0.6), (ELL, 1.9), (TWIST, -0.35), (HIPL, 0.55), (KNL, -0.5)],
        "kick" => &[(LEAN, -0.3), (HIPR, 1.6), (KNR, -0.05), (HIPL, -0.1), (KNL, -0.1), (SHL, 0.4), (ELL, 1.4), (SHR, 0.2), (ELR, 1.2), (TWIST, 0.3)],
        "sweep" => &[(CROUCH, 0.55), (LEAN, 0.35), (HIPR, 1.45), (KNR, -0.05), (HIPL, 1.3), (KNL, -2.3), (SHL, 1.2), (ELL, 1.2), (SHR, 0.2), (ELR, 0.4)],
        "special" => &[(LEAN, 0.28), (SHL, 1.55), (ELL, 0.1), (SHR, 1.55), (ELR, 0.1), (HIPL, 0.6), (KNL, -0.7), (HIPR, -0.5), (KNR, -0.1), (CROUCH, 0.2)],
        "windup" => &[(LEAN, -0.1), (SHL, -0.4), (ELL, 1.9), (SHR, -0.5), (ELR, 1.9), (CROUCH, 0.3), (TWIST, 0.5), (HIPL, 0.5), (KNL, -0.7)],
        "super" => &[(Y, 0.9), (LEAN, -0.15), (SHR, 2.95), (ELR, 0.15), (SHL, 0.6), (ELL, 1.6), (HIPL, 1.0), (KNL, -1.5), (HIPR, 0.2), (KNR, -0.6), (TWIST, -0.4)],
        "hit" => &[(LEAN, -0.55), (SHL, -0.3), (ELL, 0.6), (SHR, -0.2), (ELR, 0.5), (HIPL, 0.2), (KNL, -0.1), (CROUCH, 0.1)],
        "block" => &[(LEAN, 0.05), (CROUCH, 0.2), (SHL, 1.95), (ELL, 2.5), (SHR, 1.85), (ELR, 2.6)],
        "duck" => &[(CROUCH, 0.85), (LEAN, 0.5), (TWIST, 0.2), (SHL, 1.75), (ELL, 2.45), (SHR, 1.6), (ELR, 2.55)],
        "hop" => &[(Y, 0.42), (HIPL, 1.0), (KNL, -1.5), (HIPR, 0.7), (KNR, -1.6), (LEAN, 0.15), (SHL, 1.3), (ELL, 2.0), (SHR, 1.1), (ELR, 2.1)],
        "charge" => &[(CROUCH, 0.3), (LEAN, 0.05), (SHL, 0.3), (ELL, 1.3), (SHR, 0.3), (ELR, 1.3), (HIPL, 0.5), (HIPR, -0.5), (KNL, -0.5), (KNR, -0.5)],
        "ko" => &[(FALL, -1.5), (LEAN, -0.2), (SHL, 2.6), (ELL, 0.2), (SHR, 2.4), (ELR, 0.3), (HIPL, 0.3), (KNL, -0.2), (HIPR, 0.1)],
        "win" => &[(SHR, 3.0), (ELR, 0.1), (SHL, 0.4), (ELL, 1.7), (LEAN, -0.08), (CROUCH, 0.0), (HIPL, 0.15), (HIPR, -0.15), (KNL, 0.0), (KNR, 0.0)],
        _ => &[],
    };
    for &(i, v) in set {
        p[i] = v;
    }
    p
}

/// how many ways to celebrate a win there are
const VICTORIES: u8 = 10;

/// A win celebrated, `c` seconds in: each character's own way (their look's `victory`), at their
/// own `tempo`, leading with their own arm (`lefty`), turned `turn` (-1 or 1) towards the crowd.
/// Up to 1.4 s it's the celebration's opening pose, coming in; after, it moves, looping.
/// 0 the fist pump, 1 a jumping V, 2 the double-biceps flex, 3 a bow to the crowd, 4 pointing to
/// the sky, 5 a dance, 6 arms crossed and a nod, 7 high kicks, 8 raising the roof, 9 shadowboxing.
fn victory(style: u8, c: f32, tempo: f32, lefty: bool, turn: f32) -> Pose {
    let mut p = STANCE;
    let set = |p: &mut Pose, v: &[(usize, f32)]| {
        for &(i, x) in v {
            p[i] = x;
        }
    };
    // (the opening pose, then the moving: `q` its time, `on` how far it has come in)
    let q = (c - 1.4).max(0.0) * tempo;
    let on = ease(((c - 1.4) / 0.5).clamp(0.0, 1.0));
    let tau = std::f32::consts::TAU;
    match style % VICTORIES {
        1 => {
            set(&mut p, &[(SHL, 2.6), (ELL, 0.15), (SHR, 2.6), (ELR, 0.15), (LEAN, -0.12), (CROUCH, 0.0), (HIPL, 0.1), (HIPR, -0.1), (KNL, 0.0), (KNR, 0.0)]);
            // (a jump every 0.9 s: down, up with the knees tucked, down again)
            let j = (q / 0.9).fract();
            let air = (((j - 0.2) / 0.45) * PI).sin().max(0.0) * if j > 0.2 && j < 0.65 { 1.0 } else { 0.0 };
            let dip = bump(j, 0.0, 0.1, 0.2) + bump(j, 0.65, 0.75, 0.9);
            p[Y] += on * 0.32 * air;
            p[CROUCH] += on * 0.22 * dip;
            for (h, k) in [(HIPL, KNL), (HIPR, KNR)] {
                p[h] += on * 0.8 * air;
                p[k] -= on * 1.3 * air;
            }
            p[SHL] += on * 0.2 * air;
            p[SHR] += on * 0.2 * air;
        }
        2 => {
            set(&mut p, &[(SHL, 1.55), (ELL, 2.45), (SHR, 1.55), (ELR, 2.45), (LEAN, -0.06), (CROUCH, 0.1), (HIPL, 0.3), (KNL, -0.3), (HIPR, -0.15), (KNR, -0.1)]);
            // (squeezing every second, turning one side then the other to the crowd)
            let squeeze = (q * tau).sin().max(0.0);
            p[ELL] += on * 0.25 * squeeze;
            p[ELR] += on * 0.25 * squeeze;
            p[CROUCH] += on * 0.05 * squeeze;
            p[TWIST] += on * 0.45 * (q * 0.6).sin();
        }
        3 => {
            set(&mut p, &[(SHL, 0.25), (ELL, 0.3), (SHR, 0.75), (ELR, 2.5), (LEAN, 0.0), (CROUCH, 0.0), (HIPL, 0.0), (HIPR, 0.0), (KNL, 0.0), (KNR, 0.0)]);
            // (a deep bow every 2.4 s, the other hand behind the back)
            let b = bump((q / 2.4).fract(), 0.1, 0.35, 0.7);
            p[LEAN] += on * 0.9 * b;
            p[SHL] -= on * 0.6 * b;
            p[ELL] += on * 0.9 * b;
            p[HIPL] -= on * 0.15 * b;
            p[HIPR] -= on * 0.15 * b;
        }
        4 => {
            set(&mut p, &[(SHR, 2.7), (ELR, 0.0), (SHL, 1.2), (ELL, 2.4), (LEAN, -0.22), (CROUCH, 0.02), (HIPL, 0.4), (KNL, -0.12), (HIPR, -0.2), (KNR, 0.0)]);
            // (held, swaying a little, the pointing arm stabbing upward now and then)
            p[TWIST] += on * 0.15 * (q * 1.4).sin();
            p[SHR] += on * 0.18 * bump((q / 1.6).fract(), 0.0, 0.1, 0.3);
            p[LEAN] -= on * 0.04 * (q * 1.4).sin();
        }
        5 => {
            set(&mut p, &[(SHL, 1.0), (ELL, 1.8), (SHR, 1.0), (ELR, 1.8), (LEAN, 0.05), (CROUCH, 0.06)]);
            // (on the beat: knees in turn, arms swinging against them, a bob, the hips twisting)
            let beat = q * 2.0 * tau;
            let sw = beat.sin();
            p[Y] += on * 0.05 * sw.abs();
            p[HIPL] += on * 0.45 * sw.max(0.0);
            p[KNL] -= on * 0.7 * sw.max(0.0);
            p[HIPR] += on * 0.45 * (-sw).max(0.0);
            p[KNR] -= on * 0.7 * (-sw).max(0.0);
            p[SHL] += on * 0.5 * sw;
            p[SHR] -= on * 0.5 * sw;
            p[TWIST] += on * 0.3 * (beat * 0.5).sin();
        }
        6 => {
            set(&mut p, &[(SHL, 1.15), (ELL, 2.7), (SHR, 1.25), (ELR, 2.7), (LEAN, -0.14), (CROUCH, 0.0), (HIPL, 0.15), (KNL, 0.0), (HIPR, -0.15), (KNR, 0.0)]);
            // (a nod now and then, unimpressed)
            p[LEAN] += on * 0.1 * bump((q / 2.0).fract(), 0.0, 0.12, 0.3);
            p[TWIST] += on * 0.12 * (q * 0.5).sin();
        }
        7 => {
            // (a high kick, back to guard, a punch, back: every 1.8 s)
            let t = (q / 1.8).fract();
            let kick = on * bump(t, 0.05, 0.2, 0.45);
            let punch = on * bump(t, 0.55, 0.65, 0.85);
            p = mix(&p, &pose_of("kick"), kick);
            p[HIPR] += 0.4 * kick;
            p = mix(&p, &pose_of("punch"), punch);
        }
        8 => {
            set(&mut p, &[(SHL, 2.45), (ELL, 1.3), (SHR, 2.45), (ELR, 1.3), (LEAN, -0.1), (CROUCH, 0.05), (HIPL, 0.2), (KNL, -0.2), (HIPR, -0.1), (KNR, -0.15)]);
            // (pushing up on the beat, the knees bouncing with it)
            let push = (q * 2.2 * PI).sin().abs();
            p[ELL] -= on * 1.1 * push;
            p[ELR] -= on * 1.1 * push;
            p[SHL] += on * 0.2 * push;
            p[SHR] += on * 0.2 * push;
            p[CROUCH] += on * 0.1 * (1.0 - push);
        }
        9 => {
            set(&mut p, &[(LEAN, 0.18), (CROUCH, 0.12)]);
            // (jabs in turn, three a second, light on the feet)
            let t = q * 3.0;
            let jab = |k: f32| on * bump((t + k).fract(), 0.0, 0.35, 0.8);
            let (l, r) = (jab(0.0), jab(0.5));
            p[SHL] += (1.6 - p[SHL]) * l;
            p[ELL] += (0.1 - p[ELL]) * l;
            p[SHR] += (1.6 - p[SHR]) * r;
            p[ELR] += (0.1 - p[ELR]) * r;
            p[TWIST] += 0.3 * (r - l);
            p[Y] += on * 0.04 * (t * PI).sin().abs();
        }
        _ => {
            // the fist pump: one fist up, pumping it, the other joining in, a hop every so often
            p = pose_of("win");
            let pump = (q * 6.5).sin();
            p[SHR] += on * 0.22 * pump;
            p[ELR] += on * 0.35 * pump.max(0.0);
            p[SHL] += on * (0.6 * ease(q / 0.8) + 0.15 * (q * 6.5 + 1.2).sin());
            let hop = (q / 1.7).fract();
            p[Y] += on * 0.16 * (hop / 0.3 * PI).sin().max(0.0) * if hop < 0.3 { 1.0 } else { 0.0 };
            p[CROUCH] += on * 0.12 * bump(hop, 0.8, 0.95, 1.0);
        }
    }
    p[TWIST] += turn * 0.35 * ease(q / tempo / 1.2);
    if lefty {
        // (leading with the other arm and leg: the sides swapped, the twist the other way)
        for (a, b) in [(SHL, SHR), (ELL, ELR), (HIPL, HIPR), (KNL, KNR)] {
            p.swap(a, b);
        }
    }
    p
}

/// A knockdown, as physics. The blow tips the body back over its heels: a rod pivoting on them
/// under gravity (θ'' = 3g/2L · sin θ), the knees buckling as it goes; it lands on its back,
/// bounces (losing most of its speed) and settles. The feet slide back under friction. The arms
/// are a rag doll's: each upper arm and forearm a damped pendulum under gravity, thrown about by
/// the body's swing, stopped by the floor and the elbow's limits, so they fall where gravity
/// takes them and come to rest on the floor. The legs and the head lag behind the swing and flop
/// when it lands: damped springs driven by its angular acceleration. `t` is seconds since the blow, `power` how hard it was
/// (0..1), `from` the pose it starts in. Integrated from the blow each time, so the same moment
/// always looks the same (scrubbing, replays). Returns the pose and how far the feet slid.
fn knockdown(t: f32, power: f32, from: &Pose) -> (Pose, f32) {
    const DT: f32 = 1.0 / 240.0;
    const LIE: f32 = 1.5;
    let g = 3.0 * 9.8 / (2.0 * 1.85);
    let (mut th, mut w) = (0.0f32, 1.1 + 1.4 * power);
    // (each spring: its offset and speed; stiffness, damping, how hard the swing drives it)
    // ([0] is unused: the arms are pendulums of their own, below)
    let mut springs = [(0.0f32, 0.0f32, 55.0f32, 4.5f32, 0.22f32), (0.0, 0.0, 38.0, 5.0, 0.12), (0.0, 0.0, 90.0, 9.0, 0.08)];
    let mut down = false;
    // (the arms: [shoulder angle, its speed, elbow angle, its speed], left and right, from how
    // they were held; a little different each side, so they don't move as one)
    // (and whether the forearm is sliding off sideways: see below)
    let mut arms = [[from[SHL], 0.0f32, from[ELL], 0.0f32, 0.0f32], [from[SHR], 0.0, from[ELR], 0.0, 0.0]];
    const ARM_G: [f32; 2] = [30.0, 27.0]; // (g over the arm's length: a quick fall)
    const FORE_G: f32 = 44.0;
    const ARM_DAMP: f32 = 3.2;
    for _ in 0..((t.max(0.0) / DT) as usize).min(4000) {
        let mut acc = if down && w == 0.0 { 0.0 } else { g * th.sin().max(0.02) };
        w += acc * DT;
        th += w * DT;
        if th >= LIE && w > 0.0 {
            // (the floor: a thud, a small bounce; the limbs carry on and flop)
            th = LIE;
            let hit = w;
            w = if hit > 0.6 { -hit * 0.22 } else { 0.0 };
            down = true;
            springs[0].1 += hit * 1.6;
            springs[1].1 += hit * 2.4;
            springs[2].1 -= hit * 1.2;
            acc = -hit / DT * 0.02;
        }
        for sp in springs.iter_mut() {
            let a = -sp.2 * sp.0 - sp.3 * sp.1 - sp.4 * acc;
            sp.1 += a * DT;
            sp.0 += sp.1 * DT;
        }
        // the arms. In the torso's frame an arm at shoulder angle a points (sin a, −cos a) (0 hangs
        // along the body, more raises it forward); with the body tipped back by θ, down is
        // (−sin θ, −cos θ) there, so gravity swings it towards a = −θ: a'' = −g/L·sin(a + θ), and
        // the forearm's weight pulls on it too (a double pendulum, roughly). The body's swing
        // throws them the other way (−θ''). Once it's lying the floor stops an arm on either side
        // of the shoulder: along the body (a + θ ≥ π/2) or above the head (a + θ ≤ 3π/2); the
        // forearm the same, about an elbow that bends 0.05 to 2.5.
        let (lo, hi) = (PI / 2.0 - th - 0.04, 1.5 * PI - th + 0.04);
        let lying = th > 0.6;
        for (side, arm) in arms.iter_mut().enumerate() {
            let [a, va, e, ve, mut slide] = *arm;
            let fore = -(a + e + th).sin();
            let mut aa = -ARM_G[side] * (a + th).sin() + 0.6 * ARM_G[side] * fore - acc - ARM_DAMP * va;
            let mut va = va + aa * DT;
            let mut a = a + va * DT;
            if lying && (a < lo || a > hi) {
                // (held by the floor: it isn't moving, so the forearm feels no pull from it)
                a = a.clamp(lo, hi);
                va = -va * 0.25;
                aa = 0.0;
            }
            let mut ae = FORE_G * fore - acc - aa - ARM_DAMP * 1.2 * ve;
            // (lying, a forearm jammed against the elbow's limit with its weight still pushing it
            // on would roll off sideways onto the floor (the joint here bends one way only): it
            // slides off, straightening, until gravity takes it down flat)
            if lying && e > 2.3 && fore > 0.0 {
                slide = 1.0;
            }
            if slide > 0.0 {
                // (until it's past upright (a + e + θ < π): then gravity lays it down)
                if a + e + th < PI - 0.05 {
                    slide = 0.0;
                } else {
                    ae = -18.0 - ARM_DAMP * ve;
                }
            }
            let mut ve = ve + ae * DT;
            let mut e = e + ve * DT;
            if e < 0.05 || e > 2.5 {
                e = e.clamp(0.05, 2.5);
                ve = -ve * 0.2;
            }
            if lying && (a + e < lo || a + e > hi) {
                e = ((a + e).clamp(lo, hi) - a).clamp(0.05, 2.5);
                ve = -ve * 0.25;
            }
            *arm = [a, va, e, ve, slide];
        }
    }
    let u = (th / LIE).clamp(0.0, 1.0);
    let mut lying = pose_of("ko");
    lying[LEAN] = 0.05;
    let mut p = mix(from, &lying, ease(u));
    p[FALL] = -th;
    // (the knees give way first, then straighten out along the floor)
    let buckle = bump(u, 0.0, 0.35, 1.0);
    p[KNL] -= 0.7 * buckle;
    p[KNR] -= 0.55 * buckle;
    p[HIPL] += 0.35 * buckle;
    p[HIPR] += 0.25 * buckle;
    // (the arms as they fell, not a pose: limp)
    p[SHL] = arms[0][0];
    p[ELL] = arms[0][2];
    p[SHR] = arms[1][0];
    p[ELR] = arms[1][2];
    p[HIPL] += springs[1].0;
    p[HIPR] += springs[1].0 * 0.8;
    p[KNL] -= springs[1].0.max(0.0) * 0.6;
    p[KNR] -= springs[1].0.max(0.0) * 0.5;
    p[LEAN] += springs[2].0;
    // (the feet slide back as it goes, slowed by friction)
    let v0 = 0.5 + 1.1 * power;
    let decel = 3.2;
    let ts = t.clamp(0.0, v0 / decel);
    (p, v0 * ts - 0.5 * decel * ts * ts)
}

fn mix(a: &Pose, b: &Pose, t: f32) -> Pose {
    let mut o = *a;
    for i in 0..o.len() {
        o[i] = a[i] + (b[i] - a[i]) * t;
    }
    o
}
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// up over a..b, down over b..c
fn bump(t: f32, a: f32, b: f32, c: f32) -> f32 {
    if t < a {
        0.0
    } else if t < b {
        ease((t - a) / (b - a))
    } else if t < c {
        1.0 - ease((t - b) / (c - b))
    } else {
        0.0
    }
}

/// a fighter's colours (linear), build, outfit and features
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    gi: V3,
    trim: V3,
    accent: V3,
    skin: V3,
    hair: V3,
    belt: V3,
    /// the outfit's top and bottom (a gi uses `gi` for both); a robot's second paint
    top: V3,
    bottom: V3,
    /// 0 spiky, 1 short, 2 ponytail, 3 bald, 4 mohawk, 5 afro, 6 long, 7 buzz cut, 8 bun
    pub hair_style: u8,
    /// 0 sleeveless gi, 1 full gi, 2 tank top and cargo trousers, 3 hoodie and jeans,
    /// 4 boxer's trunks, 5 tracksuit
    pub outfit: u8,
    /// 0 boxing gloves, 1 hand wraps, 2 bare fists, 3 fingerless MMA gloves
    pub hands: u8,
    /// 0 headband, 1 nothing, 2 bandana, 3 cap turned backwards
    pub headwear: u8,
    /// 0 clean-shaven, 1 stubble, 2 beard, 3 moustache, 4 goatee
    pub facial: u8,
    pub glasses: bool,
    /// height and build (1: average; a robot's too)
    pub height: f32,
    pub bulk: f32,
    /// a robot's head: 0 helmet and visor, 1 one big eye, 2 a box with two eyes, 3 a glass dome
    pub robot_head: u8,
    /// an AI or a bot: drawn as a robot
    pub robot: bool,
    /// an "Agent …": a black suit, a white shirt and tie, sunglasses
    pub agent: bool,
    /// a top AI or bot (top 3, or a tenth of the commits): the chrome battle endoskeleton
    pub elite: bool,
    /// how they celebrate a win (see [`victory`]), how fast, and with which arm leading
    pub victory: u8,
    pub tempo: f32,
    pub lefty: bool,
}

/// the slots' own colours, for the headbands, gloves and effects: Player 1 blue, Player 2 orange
const ACCENTS: [V3; 2] = [[0.2, 0.55, 1.0], [1.0, 0.42, 0.08]];
const fn default_look(slot: usize) -> Look {
    let (gi, trim, skin, hair) = if slot == 0 {
        ([0.05, 0.12, 0.42], [0.75, 0.72, 0.62], [0.55, 0.33, 0.22], [0.015, 0.012, 0.012])
    } else {
        ([0.48, 0.04, 0.03], [0.85, 0.6, 0.18], [0.68, 0.45, 0.31], [0.32, 0.17, 0.05])
    };
    Look {
        gi, trim, accent: ACCENTS[slot], skin, hair, belt: [0.02, 0.02, 0.025], top: gi, bottom: gi,
        hair_style: 0, outfit: 0, hands: 0, headwear: 0, facial: 0, glasses: false, height: 1.0, bulk: 1.0, robot_head: 0,
        robot: false, agent: false, elite: false, victory: 0, tempo: 1.0, lefty: false,
    }
}
const LOOKS: [Look; 2] = [default_look(0), default_look(1)];

/// An AI or an automated account, by its git name: Claude, ChatGPT, Copilot, Codex, Gemini, Devin,
/// dependabot, renovate, github-actions, anything "[bot]" or "…bot", a lone "AI" word, and generic
/// accounts that aren't a person ("Admin", "root", "Your Name", "ubuntu", "jenkins"…).
pub fn is_bot(name: &str) -> bool {
    let n = name.to_lowercase();
    const ANYWHERE: [&str; 17] = [
        "[bot]", "chatgpt", "openai", "copilot", "codex", "anthropic", "github-actions", "renovate", "greenkeeper",
        "snyk", "deepseek", "mistral", "llama", "cursor agent", "sweep ai", "coderabbit", "aider",
    ];
    if ANYWHERE.iter().any(|w| n.contains(w)) {
        return true;
    }
    let words: Vec<&str> = n.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    // (AIs with names people have too, Claude, Devin, Gemini: the whole name, or with a word that
    // says it's the AI: "Claude Code", "Devin AI", "claude-bot")
    const AI_NAMES: [&str; 3] = ["claude", "devin", "gemini"];
    if words.len() == 1 && AI_NAMES.contains(&words[0]) {
        return true;
    }
    if words.iter().any(|w| AI_NAMES.contains(w)) && words.iter().any(|w| matches!(*w, "bot" | "ai" | "code" | "agent" | "assistant" | "anthropic" | "cognition" | "google")) {
        return true;
    }
    // (a generic account, not a person: every word of the name is one of these, "Admin", "root",
    // "Your Name", "Local User", "ubuntu", "jenkins"…)
    const GENERIC: [&str; 66] = [
        "admin", "administrator", "admins", "root", "user", "users", "unknown", "system", "sys", "sysadmin", "git", "github", "gitlab", "bitbucket",
        "build", "builder", "builds", "deploy", "deployer", "deployment", "release", "releases", "jenkins", "travis", "circleci", "buildkite",
        "server", "dev", "devs", "developer", "default", "test", "tester", "testing", "nobody", "noreply", "no", "reply", "ubuntu", "debian",
        "ec2", "vagrant", "docker", "localhost", "local", "your", "name", "anonymous", "anon", "owner", "maintainer", "maintainers", "team",
        "staff", "ops", "devops", "infra", "service", "account", "guest", "project", "repo", "codespace", "codespaces", "machine", "host",
    ];
    // (numbers on the end don't count: "user1", "admin 2")
    let stems: Vec<&str> = words.iter().map(|w| w.trim_end_matches(|c: char| c.is_ascii_digit())).collect();
    if stems.iter().any(|w| !w.is_empty()) && stems.iter().all(|w| w.is_empty() || GENERIC.contains(w)) {
        return true;
    }
    words.iter().any(|w| {
        matches!(*w, "ai" | "gpt" | "llm" | "bot" | "bots" | "robot" | "automation" | "autobot" | "ci")
            || (w.len() > 3 && w.ends_with("bot"))
            || (w.starts_with("gpt") && w[3..].chars().all(|c| c.is_ascii_digit() || c == 'o'))
    })
}

/// An "Agent …" (a word "agent" in the name, and not an AI or a bot): fights in a black suit and
/// sunglasses.
pub fn is_agent(name: &str) -> bool {
    !is_bot(name) && name.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == "agent" || w == "agents")
}

fn name_hash(name: &str) -> u32 {
    let mut h: u32 = 2166136261;
    for b in name.trim().to_lowercase().bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    h
}

/// A contributor's fighter: the same look every time for the same name. Their build and height,
/// outfit and its colours, skin, hair and its style, facial hair, glasses, what's on their hands
/// and head; the slot's colour on the gloves, wraps or headwear. A robot for an AI or a bot (its
/// head, paint and build vary too).
pub fn look_for(name: &str, slot: usize) -> Look {
    let h = name_hash(name);
    let pick = |i: u32| hash(h ^ i.wrapping_mul(0x27D4_EB2F));
    let choose = |i: u32, n: usize| (pick(i) * n as f32) as usize % n;
    let lin = |c: V3| [c[0] * c[0], c[1] * c[1], c[2] * c[2]];
    let robot = is_bot(name);
    let colour = |i: u32| {
        let r = pick(i);
        if r < 0.16 { [0.72, 0.7, 0.66] } else if r < 0.3 { [0.03, 0.03, 0.035] } else if r < 0.4 { [0.2, 0.2, 0.21] } else { lin(hsv(pick(i + 50), 0.4 + 0.45 * pick(i + 51), 0.45 + 0.35 * pick(i + 52))) }
    };
    let gi = if robot {
        // the robot's plating: chrome, gunmetal, white, or a colour
        let r = pick(1);
        if r < 0.25 { [0.55, 0.57, 0.6] } else if r < 0.45 { [0.16, 0.17, 0.2] } else if r < 0.7 { [0.72, 0.72, 0.75] } else { lin(hsv(pick(2), 0.55, 0.8)) }
    } else {
        colour(1)
    };
    const SKIN: [V3; 9] = [
        [0.82, 0.62, 0.5], [0.78, 0.56, 0.42], [0.72, 0.5, 0.36], [0.68, 0.45, 0.31], [0.6, 0.4, 0.26], [0.55, 0.33, 0.22], [0.45, 0.27, 0.16], [0.36, 0.2, 0.11], [0.24, 0.13, 0.07],
    ];
    const HAIR: [V3; 10] = [
        [0.015, 0.012, 0.012], [0.03, 0.02, 0.015], [0.06, 0.03, 0.015], [0.18, 0.09, 0.03], [0.55, 0.4, 0.15], [0.7, 0.58, 0.32], [0.35, 0.08, 0.02], [0.45, 0.45, 0.47],
        [0.05, 0.15, 0.6], [0.6, 0.1, 0.4],
    ];
    const TRIM: [V3; 3] = [[0.75, 0.72, 0.62], [0.85, 0.6, 0.18], [0.03, 0.03, 0.035]];
    // (the unusual hair colours, blue and pink, less often; grey more with no hair to speak of)
    let mut hair_i = choose(4, 10);
    if hair_i >= 8 && pick(9) < 0.65 {
        hair_i -= 8;
    }
    let outfit = choose(10, 6) as u8;
    let mut hair_style = choose(7, 9) as u8;
    let mut headwear = [0u8, 0, 1, 1, 2, 3][choose(12, 6)];
    let mut hands = [0u8, 0, 1, 2, 3][choose(11, 5)];
    // (a gi gets a headband or nothing; nothing sits on an afro but a headband)
    if outfit <= 1 && headwear >= 2 {
        headwear = 0;
    }
    if hair_style == 5 && headwear >= 2 {
        headwear = 0;
    }
    // (the player's colour shows somewhere: gloves, wraps or headwear)
    if hands == 2 && headwear == 1 {
        headwear = 0;
    }
    if outfit == 4 && hands == 2 {
        hands = 0; // (a boxer boxes in gloves)
    }
    if headwear == 3 && matches!(hair_style, 0 | 4 | 8) {
        hair_style = 1;
    }
    let bottom = match outfit {
        0 | 1 => gi,
        2 => [[0.2, 0.18, 0.1], [0.1, 0.12, 0.06], [0.03, 0.03, 0.03], [0.25, 0.2, 0.14]][choose(13, 4)],
        3 => [[0.04, 0.07, 0.16], [0.02, 0.03, 0.06], [0.1, 0.12, 0.16], [0.03, 0.03, 0.03]][choose(13, 4)],
        4 => colour(14),
        _ => gi,
    };
    let top = if robot { colour(15) } else { match outfit { 0 | 1 | 5 => gi, _ => colour(15) } };
    Look {
        gi,
        trim: if outfit == 5 { [0.8, 0.8, 0.78] } else { TRIM[choose(5, 3)] },
        accent: ACCENTS[slot.min(1)],
        skin: SKIN[choose(3, 9)],
        hair: HAIR[hair_i],
        belt: if pick(6) < 0.75 { [0.02, 0.02, 0.025] } else { [0.3, 0.17, 0.06] },
        top,
        bottom,
        hair_style,
        outfit,
        hands,
        headwear,
        facial: if pick(16) < 0.5 { 0 } else { 1 + choose(17, 4) as u8 },
        glasses: pick(18) < 0.14,
        height: if robot { 0.95 + pick(19) * 0.17 } else { 0.91 + pick(19) * 0.17 },
        bulk: 0.86 + pick(20) * pick(21).max(0.4) * 0.5,
        robot_head: choose(22, 4) as u8,
        robot,
        agent: is_agent(name),
        elite: false,
        victory: choose(23, VICTORIES as usize) as u8,
        tempo: 0.85 + pick(24) * 0.35,
        lefty: pick(25) < 0.5,
    }
}

/// the players' colours for the HUD and effects (linear)
pub const COLORS: [V3; 2] = [[0.25, 0.6, 1.0], [1.0, 0.3, 0.2]];

fn shade(c: V3, k: f32) -> V3 {
    [c[0] * k, c[1] * k, c[2] * k]
}

struct Opts {
    glow: f32,
    flash: f32,
    time: f32,
    mirror: bool,
}

/// A fighter's skeleton in the pose: the frames the body parts hang from (in the world). Each limb
/// frame sits at its joint with local -y running down the bone and +x forward; a foot's frame sits
/// at the ankle, flat to the floor while the foot is down. `local` are the same bones before the
/// fighter's place in the world (`place`: where they stand, which way they face, the reflection):
/// what the skinned body is deformed by.
struct Rig {
    hip: M4,
    torso: M4,
    head: M4,
    /// thigh (at the hip joint) and shin (at the knee), left then right
    legs: [(M4, M4); 2],
    /// the feet, at the ankles
    feet: [M4; 2],
    /// upper arm (at the shoulder) and forearm (at the elbow), left then right
    arms: [(M4, M4); 2],
    /// which side each limb is on (-1 left, 1 right: the z of its joint)
    side: [f32; 2],
    local: [M4; BONES],
    place: M4,
}

/// The skeleton's bones for a pose, relative to where the fighter stands: hip, torso, head, then
/// each leg's thigh, shin and foot, then each arm's upper arm and forearm (see the B_ constants).
/// A foot lies flat while it's near the floor, and follows the shin when the leg is raised.
/// How far the shoulder joints sit from the spine (about a quarter of the height across both,
/// as an athletic person's are).
pub const SHOULDER: f32 = 0.25;

fn rig_bones(pose: &Pose, rig_time: f32, height: f32) -> [M4; BONES] {
    let bob = (rig_time * 4.0).sin() * 0.025 * (1.0 - pose[FALL].abs().min(1.0));
    let hip_y = 0.98 - pose[CROUCH] * 0.5 + pose[Y] + bob;
    let mut root = sc(&I4, height, height, height);
    if pose[FALL] != 0.0 {
        // (a fall pivots on the heels; lying, the body rests on its back, not through the floor)
        let f = (pose[FALL].abs() / 1.5).min(1.2);
        root = tr(&root, 0.0, 0.11 * f * f, 0.0);
        root = rz(&root, -pose[FALL]);
    }
    let hip = tr(&root, 0.0, hip_y, 0.0);
    let torso = ry(&rz(&hip, -pose[LEAN]), pose[TWIST]);
    let mut b = [I4; BONES];
    b[B_HIP] = hip;
    b[B_TORSO] = torso;
    b[B_HEAD] = tr(&torso, 0.03, 0.84, 0.0);
    for (i, (z, hi, ki)) in [(-0.12f32, HIPL, KNL), (0.12, HIPR, KNR)].into_iter().enumerate() {
        let (h, kn) = (pose[hi], pose[ki]);
        let thigh = rz(&tr(&hip, 0.0, 0.0, z), h);
        let shin = rz(&tr(&thigh, 0.0, -THIGH, 0.0), kn);
        let above = hip_y + ankle_at(h, kn).1 - ANKLE_UP;
        let flat = 1.0 - ((above - 0.08) / 0.2).clamp(0.0, 1.0);
        b[B_THIGH[i]] = thigh;
        b[B_SHIN[i]] = shin;
        b[B_FOOT[i]] = rz(&tr(&shin, 0.0, -SHIN, 0.0), -(h + kn) * flat);
    }
    for (i, (z, si, ei)) in [(-SHOULDER, SHL, ELL), (SHOULDER, SHR, ELR)].into_iter().enumerate() {
        let upper = rz(&tr(&torso, 0.0, 0.58, z), pose[si]);
        b[B_UPPER[i]] = upper;
        b[B_FORE[i]] = rz(&tr(&upper, 0.0, -0.29, 0.0), pose[ei]);
    }
    b
}

/// Where a fighter stands and which way they face: on the floor at (x, z), turned `yaw` about the
/// vertical, and `flip`ped to face −x (as a pair fight's right-hand fighter always has been: a
/// mirror image, so the two square up). Local +x is forward.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    pub flip: bool,
}

impl Spot {
    /// A pair fight's place: fighter 0 facing +x, fighter 1 facing −x, along x.
    pub fn lane(k: usize, x: f32) -> Spot {
        Spot { x, z: 0.0, yaw: 0.0, flip: k == 1 }
    }
    /// Standing at (x, z), facing the way (dx, dz).
    pub fn facing(x: f32, z: f32, dx: f32, dz: f32) -> Spot {
        let flip = dx < 0.0;
        let yaw = if flip { dz.atan2(-dx) } else { (-dz).atan2(dx) };
        Spot { x, z, yaw, flip }
    }
    pub fn place(&self) -> M4 {
        sc(&ry(&tr(&I4, self.x, 0.0, self.z), self.yaw), if self.flip { -1.0 } else { 1.0 }, 1.0, 1.0)
    }
    /// the way they face, on the floor (x, z)
    pub fn forward(&self) -> [f32; 2] {
        let f = if self.flip { -1.0 } else { 1.0 };
        [f * self.yaw.cos(), -f * self.yaw.sin()]
    }
}

fn rig(spot: &Spot, pose: &Pose, o: &Opts, height: f32) -> Rig {
    let place = if o.mirror { mul(&sc(&I4, 1.0, -1.0, 1.0), &spot.place()) } else { spot.place() };
    let local = rig_bones(pose, o.time, height);
    let w = |i: usize| mul(&place, &local[i]);
    Rig {
        hip: w(B_HIP),
        torso: w(B_TORSO),
        head: w(B_HEAD),
        legs: [(w(B_THIGH[0]), w(B_SHIN[0])), (w(B_THIGH[1]), w(B_SHIN[1]))],
        feet: [w(B_FOOT[0]), w(B_FOOT[1])],
        arms: [(w(B_UPPER[0]), w(B_FORE[0])), (w(B_UPPER[1]), w(B_FORE[1]))],
        side: [-1.0, 1.0],
        local,
        place,
    }
}

/// a material: its colour and mode (LIT, SKIN or METAL) and its specular
#[derive(Clone, Copy)]
struct Mat {
    c: V3,
    mode: f32,
    spec: f32,
    glow: f32,
}

fn mat(c: V3, mode: f32, spec: f32) -> Mat {
    Mat { c, mode, spec, glow: 0.0 }
}

/// Draws into the scene with a fighter's own glow (a super, a hit's flash) and dimming (the
/// reflection).
struct Pen<'a> {
    s: &'a mut Scene,
    glow: f32,
    dim: f32,
}

impl Pen<'_> {
    fn put(&mut self, mesh: usize, m: &M4, p: V3, d: V3, mt: Mat) {
        self.put_t(mesh, m, p, d, 0.0, mt);
    }
    /// `taper`: how much narrower the bottom of a cylinder is than its top (the shader narrows it)
    fn put_t(&mut self, mesh: usize, m: &M4, p: V3, d: V3, taper: f32, mt: Mat) {
        let c = shade(mt.c, self.dim);
        self.s.put(OPAQUE, mesh, sc(&tr(m, p[0], p[1], p[2]), d[0], d[1], d[2]), [c[0], c[1], c[2], 1.0], [self.glow + mt.glow, mt.mode, mt.spec, taper]);
    }
    /// a smooth limb down the frame's y from y0 to y1: a tapered cylinder, `w0` thick at the top and
    /// `w1` at the bottom (`depth`: its thickness front to back, relative), rounded at both ends
    fn seg(&mut self, m: &M4, y0: f32, y1: f32, w0: f32, w1: f32, depth: f32, mt: Mat) {
        let h = (y0 - y1).abs();
        self.put_t(CYL, m, [0.0, (y0 + y1) / 2.0, 0.0], [w0 * depth, h, w0], 1.0 - w1 / w0, mt);
        self.el(m, [0.0, y0, 0.0], [w0 * depth, w0, w0], mt);
        self.el(m, [0.0, y1, 0.0], [w1 * depth, w1, w1], mt);
    }
    /// an ellipsoid at `p` in frame `m`, `d` across
    fn el(&mut self, m: &M4, p: V3, d: V3, mt: Mat) {
        self.put(SPHERE, m, p, d, mt);
    }
    fn bx(&mut self, m: &M4, p: V3, d: V3, mt: Mat) {
        self.put(CUBE, m, p, d, mt);
    }
    /// a cylinder along the frame's y
    fn cy(&mut self, m: &M4, p: V3, d: V3, mt: Mat) {
        self.put(CYL, m, p, d, mt);
    }
    /// a cylinder across the frame (along z): an axle, an actuator
    fn axle(&mut self, m: &M4, p: V3, w: f32, len: f32, mt: Mat) {
        let f = rx(&tr(m, p[0], p[1], p[2]), PI / 2.0);
        self.put(CYL, &f, [0.0; 3], [w, len, w], mt);
    }
    /// A hydraulic piston between two pins in the world (each on its own part): a barrel of
    /// length `barrel` from a, and from b a chrome rod sliding into it. Between two parts the pins'
    /// distance changes as the joint turns, so the rod runs out and back in: it extends and
    /// retracts with the joint. Clevises at both pins, a gland where the rod enters.
    fn piston(&mut self, a: V3, b: V3, barrel: f32, r: f32, body: Mat, rod: Mat) {
        let d = sub(b, a);
        let len = len3(d).max(1e-4);
        let u = [d[0] / len, d[1] / len, d[2] / len];
        let along = |p: V3, k: f32| [p[0] + u[0] * k, p[1] + u[1] * k, p[2] + u[2] * k];
        let bl = barrel.min(len - 0.015).max(0.02);
        let end = along(a, bl);
        self.bar(&I4, along(a, 0.012), end, r * 2.0, body);
        self.bar(&I4, along(end, -0.012), along(end, 0.008), r * 2.5, body);
        self.bar(&I4, along(end, -0.03), along(b, -0.01), r * 0.9, rod);
        self.el(&I4, a, [r * 2.6; 3], body);
        self.el(&I4, b, [r * 2.2; 3], body);
        self.bar(&I4, along(b, -0.012), along(b, 0.012), r * 1.4, rod);
    }
    /// a bar from a to b (in frame `m`), `w` thick
    fn bar(&mut self, m: &M4, a: V3, b: V3, w: f32, mt: Mat) {
        let d = sub(b, a);
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-4);
        // (turn y onto the bar: first about z, then about y)
        let yaw = (-d[2]).atan2(d[0]);
        let pitch = (d[0] * d[0] + d[2] * d[2]).sqrt().atan2(d[1]);
        let f = rz(&ry(&tr(m, (a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0), yaw), -pitch);
        self.put(CYL, &f, [0.0; 3], [w, len, w], mt);
    }
}

/// The foot frame of the leg whose shin frame is `shin`.
fn foot_of(r: &Rig, shin: &M4) -> M4 {
    if *shin == r.legs[0].1 { r.feet[0] } else { r.feet[1] }
}

fn world(m: &M4, p: V3) -> V3 {
    [m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12], m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13], m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14]]
}

/// A fighter's body as eight spheres (hips, belly, chest, head, knees, feet), from its bones in
/// the world: the ambient occlusion they cast on the floor and the walls.
fn occluders(b: &[M4; BONES], height: f32) -> [[f32; 4]; 8] {
    let ball = |m: &M4, p: V3, r: f32| {
        let c = world(m, p);
        [c[0], c[1], c[2], r * height]
    };
    [
        ball(&b[B_HIP], [0.0, 0.0, 0.0], 0.17),
        ball(&b[B_TORSO], [0.0, 0.3, 0.0], 0.19),
        ball(&b[B_TORSO], [0.0, 0.56, 0.0], 0.21),
        ball(&b[B_HEAD], [0.0, 0.12, 0.0], 0.12),
        ball(&b[B_SHIN[0]], [0.0, 0.0, 0.0], 0.08),
        ball(&b[B_SHIN[1]], [0.0, 0.0, 0.0], 0.08),
        ball(&b[B_FOOT[0]], [0.07, -0.05, 0.0], 0.075),
        ball(&b[B_FOOT[1]], [0.07, -0.05, 0.0], 0.075),
    ]
}

fn draw_fighter(s: &mut Scene, k: usize, spot: &Spot, pose: &Pose, o: &Opts, look: &Look) {
    let r = rig(spot, pose, o, if look.elite { 1.05 } else { look.height });
    let dim = if o.mirror { 0.55 } else { 1.0 };
    if !look.elite && !look.robot {
        // the skinned body: its bones (pose × bind pose⁻¹), and a draw of it where they stand
        if let Some(mesh) = s.skin_meshes[k].clone() {
            if s.bones.len() < BONE_TOTAL {
                s.bones.resize(BONE_TOTAL, I4);
            }
            for i in 0..BONES {
                s.bones[k * BONE_SLOTS + i] = mul(&r.local[i], &mesh.bind_inv[i]);
            }
            s.skins.push((k, Part { m: r.place, color: [dim, dim, dim, 1.0], p: [o.glow + o.flash, 0.0, 0.0, (k * BONE_SLOTS) as f32] }));
        }
    }
    let mut pen = Pen { s, glow: o.glow + o.flash, dim };
    if look.elite {
        draw_endo(&mut pen, &r, o, look);
    } else if look.robot {
        draw_robot(&mut pen, &r, o, look);
    } else {
        draw_human(&mut pen, &r, look);
    }
}

/// A human fighter's hard parts, over their skinned body (see fighter_body.rs): shoes and boots on
/// the feet, gloves or wraps or fists, the belt and lapels and the other details of their outfit
/// (a suit's shirt and tie), eyes and brows, glasses or sunglasses, hair spikes, headwear.
fn draw_human(p: &mut Pen, r: &Rig, look: &Look) {
    let suit = look.agent;
    let b = look.bulk;
    let outfit = if suit { 99 } else { look.outfit };
    let skin = mat(look.skin, SKIN, 0.4);
    let top = match outfit {
        99 => mat([0.014, 0.014, 0.017], LIT, 0.08),
        0 | 1 | 5 => mat(look.gi, LIT, 0.06),
        _ => mat(look.top, LIT, 0.05),
    };
    let trim = if suit { mat([0.8, 0.8, 0.78], LIT, 0.2) } else { mat(look.trim, LIT, 0.1) };
    let hair = mat(if suit { [0.02, 0.016, 0.014] } else { look.hair }, LIT, 0.55);
    let belt = mat(look.belt, LIT, 0.3);
    let black = mat([0.006, 0.006, 0.007], METAL, 1.0);
    let accent = Mat { glow: 0.2, ..mat(look.accent, LIT, 0.6) };
    let white = mat([0.8, 0.8, 0.78], LIT, 0.3);
    let wf = match outfit {
        99 => 0.82,
        3 => 0.86,
        5 => 0.92,
        _ => 1.0,
    } * b;

    // the feet: shoes, trainers or boots on the ankle joint (flat on the floor while planted)
    for (i, &(m, m2)) in r.legs.iter().enumerate() {
        let z = r.side[i];
        let f = r.feet[i];
        match outfit {
            99 => {
                p.el(&f, [0.07, -0.025, 0.0], [0.29, 0.1, 0.12], black);
                p.bx(&f, [0.07, -0.062, 0.0], [0.28, 0.016, 0.11], mat([0.02, 0.015, 0.01], LIT, 0.2));
            }
            0 | 1 => {}
            4 => {
                let boot = mat([0.03, 0.03, 0.035], LIT, 0.5);
                p.seg(&m2, -0.26, -0.44, 0.13, 0.12, 1.0, boot);
                p.el(&f, [0.07, -0.025, 0.0], [0.28, 0.1, 0.13], boot);
            }
            _ => {
                let upper = if outfit == 3 { white } else { mat(shade(look.top, 0.7), LIT, 0.3) };
                p.el(&f, [0.07, -0.02, 0.0], [0.3, 0.11, 0.135], upper);
                p.bx(&f, [0.07, -0.0575, 0.0], [0.3, 0.025, 0.13], white);
                p.bx(&f, [0.06, -0.025, 0.0], [0.12, 0.02, 0.14], accent);
            }
        }
        if outfit == 2 {
            p.bx(&m, [0.0, -0.24, z * 0.12 * wf], [0.12, 0.13, 0.03], mat(shade(look.bottom, 0.8), LIT, 0.05)); // (a cargo pocket)
        }
        if outfit == 5 {
            for mm in [&m, &m2] {
                p.bx(mm, [0.0, -0.2, z * 0.1 * wf], [0.03, 0.4, 0.012], trim); // (the stripes)
            }
        }
    }
    // the outfit's details
    let t = &r.torso;
    match outfit {
        99 => {
            // shirt, thin tie, lapels, a pocket square in the side's colour, a buckle
            p.el(t, [0.1, 0.5, 0.0], [0.18, 0.26, 0.17], trim);
            let tie = mat([0.008, 0.008, 0.01], LIT, 0.8);
            p.bx(&rz(&tr(t, 0.188, 0.46, 0.0), -0.12), [0.0; 3], [0.02, 0.3, 0.045], tie);
            p.el(t, [0.18, 0.6, 0.0], [0.04, 0.04, 0.05], tie);
            for z in [-0.1f32, 0.1] {
                p.bx(&rx(&tr(t, 0.162, 0.5, z), z.signum() * 0.25), [0.0; 3], [0.03, 0.3, 0.06], top);
            }
            p.bx(t, [0.16, 0.56, -0.18], [0.02, 0.04, 0.07], accent);
            p.el(t, [0.03, 0.66, 0.0], [0.17, 0.08, 0.17], trim);
            p.bx(t, [0.13, 0.08, 0.0], [0.02, 0.035, 0.05], mat([0.7, 0.7, 0.72], METAL, 1.0));
        }
        0 | 1 => {
            // the gi's lapels; belt and knot
            let open = if outfit == 0 { 1.0 } else { 0.6 };
            for z in [-0.085f32, 0.085] {
                p.bx(&rx(&tr(t, 0.142 * b, 0.42, z * 0.9 * open), -z.signum() * 0.42), [0.0; 3], [0.03, 0.42, 0.05], trim);
            }
            p.el(t, [0.0, 0.08, 0.0], [0.315 * b, 0.08, 0.41 * b], belt);
            p.el(t, [0.155 * b, 0.08, 0.0], [0.05, 0.06, 0.07], belt); // (the knot; its tails are simulated)
        }
        2 => p.el(t, [0.0, 0.06, 0.0], [0.305 * b, 0.05, 0.41 * b], mat([0.05, 0.03, 0.02], LIT, 0.4)),
        3 => {
            // a hoodie: the hood behind the neck, the front pocket, drawstrings
            p.el(t, [-0.1, 0.66, 0.0], [0.2, 0.15, 0.36], top);
            p.bx(t, [0.14 * b, 0.22, 0.0], [0.03, 0.14, 0.26], mat(shade(look.top, 0.85), LIT, 0.05));
        }
        4 => {}
        _ => p.bx(t, [0.155 * b, 0.36, 0.0], [0.02, 0.5, 0.025], trim), // (the zip)
    }
    // the face: eyes and brows, or sunglasses and an earpiece; glasses
    let hd = &r.head;
    if suit {
        let shade_ = mat([0.004, 0.004, 0.005], METAL, 1.0);
        for z in [-0.04f32, 0.04] {
            p.bx(hd, [0.1, 0.012, z], [0.02, 0.04, 0.062], shade_);
            p.bx(hd, [0.025, 0.02, z * 2.3], [0.15, 0.012, 0.01], shade_);
        }
        p.bx(hd, [0.105, 0.02, 0.0], [0.015, 0.012, 0.03], shade_);
        p.el(hd, [-0.005, -0.02, 0.1], [0.03, 0.03, 0.02], mat([0.6, 0.6, 0.6], LIT, 0.8));
        p.cy(hd, [-0.025, -0.14, 0.095], [0.008, 0.22, 0.008], mat([0.5, 0.5, 0.5], LIT, 0.5));
    } else {
        for z in [-0.038f32, 0.038] {
            p.el(hd, [0.083, 0.01, z], [0.022, 0.018, 0.026], mat([0.85, 0.84, 0.8], LIT, 1.0));
            p.el(hd, [0.094, 0.01, z], [0.006, 0.013, 0.013], mat([0.03, 0.02, 0.015], LIT, 1.5));
            p.bx(&rx(&tr(hd, 0.097, 0.044, z), -z.signum() * 0.15), [0.0; 3], [0.015, 0.012, 0.045], hair);
        }
        if look.glasses {
            let frame = mat([0.03, 0.03, 0.035], METAL, 1.2);
            for z in [-0.04f32, 0.04] {
                p.bx(hd, [0.106, 0.03, z], [0.006, 0.006, 0.05], frame);
                p.bx(hd, [0.106, -0.008, z], [0.006, 0.006, 0.05], frame);
                for dz in [-0.025f32, 0.025] {
                    p.bx(hd, [0.106, 0.011, z + dz], [0.006, 0.04, 0.006], frame);
                }
                p.bx(hd, [0.03, 0.02, z * 2.3], [0.15, 0.008, 0.008], frame);
            }
            p.bx(hd, [0.108, 0.018, 0.0], [0.006, 0.006, 0.03], frame);
        }
    }
    // hair that sticks out: spikes, a mohawk's fin, a ponytail
    let style = if suit { 1 } else { look.hair_style };
    match style {
        0 => {
            for i in 0..6 {
                let f = i as f32;
                let m = rz(&tr(hd, 0.04 - f * 0.035, 0.13, (f - 2.5) * 0.03), 0.6 - f * 0.25);
                p.bx(&rx(&m, (f - 2.5) * 0.2), [0.0, 0.05, 0.0], [0.045, 0.12, 0.045], hair);
            }
        }
        2 => p.cy(&rz(&tr(hd, -0.105, 0.06, 0.0), 1.2), [0.0; 3], [0.05, 0.03, 0.05], accent), // (the ponytail's band; the tail is simulated)
        4 => {
            for i in 0..5 {
                let m = rz(&tr(hd, 0.06 - i as f32 * 0.05, 0.13, 0.0), 0.3 - i as f32 * 0.15);
                p.bx(&m, [0.0, 0.05, 0.0], [0.05, 0.13, 0.035], hair);
            }
        }
        _ => {}
    }
    // headwear: the headband and its tails, a bandana, a cap turned backwards
    match if suit { 1 } else { look.headwear } {
        0 => {
            let wide = if style == 5 { 1.38 } else { 1.0 };
            p.el(hd, [-0.01, 0.06, 0.0], [0.222 * wide, 0.045, 0.206 * wide], accent);
            p.el(hd, [-0.117 * wide, 0.055, 0.0], [0.03, 0.045, 0.07], accent); // (the knot; the tails are simulated)
        }
        2 => {
            p.el(hd, [-0.02, 0.085, 0.0], [0.23, 0.172, 0.214], accent);
            for z in [-0.02f32, 0.02] {
                p.bx(&rz(&tr(hd, -0.122, 0.06, z), -0.6), [0.0, -0.05, 0.0], [0.02, 0.1, 0.035], accent);
            }
        }
        3 => {
            p.el(hd, [-0.015, 0.1, 0.0], [0.228, 0.152, 0.215], accent);
            p.bx(&rz(&tr(hd, -0.14, 0.07, 0.0), 0.15), [0.0; 3], [0.11, 0.012, 0.16], accent);
            p.el(hd, [-0.015, 0.176, 0.0], [0.025, 0.015, 0.025], accent);
        }
        _ => {}
    }
    // the hands
    for (i, &(_, e)) in r.arms.iter().enumerate() {
        let z = r.side[i];
        let fist = |p: &mut Pen, m: Mat| {
            p.el(&e, [0.0, -0.315, 0.0], [0.1, 0.11, 0.09], m);
            for f in 0..4 {
                p.el(&e, [0.05, -0.345 + (f as f32 - 1.5).abs() * 0.004, (f as f32 - 1.5) * 0.024], [0.04, 0.04, 0.026], m);
            }
            p.el(&e, [0.045, -0.3, -z * 0.04], [0.035, 0.06, 0.03], m);
        };
        match if suit { 2 } else { look.hands } {
            0 => {
                p.el(&e, [0.012, -0.33, 0.0], [0.15, 0.15, 0.13], accent);
                p.el(&e, [0.06, -0.35, 0.0], [0.06, 0.1, 0.115], accent);
                p.cy(&e, [0.0, -0.27, 0.0], [0.11, 0.05, 0.11], mat(shade(look.accent, 0.4), LIT, 0.3));
            }
            1 => {
                fist(p, skin);
                p.seg(&e, -0.24, -0.29, 0.085, 0.09, 1.0, accent);
                p.bx(&e, [0.01, -0.32, 0.0], [0.105, 0.04, 0.095], accent);
            }
            3 => {
                fist(p, skin);
                p.el(&e, [0.045, -0.33, 0.0], [0.07, 0.11, 0.12], accent);
                p.el(&e, [-0.01, -0.315, 0.0], [0.08, 0.1, 0.1], accent);
                p.cy(&e, [0.0, -0.27, 0.0], [0.095, 0.05, 0.095], mat(shade(look.accent, 0.4), LIT, 0.3));
            }
            _ => {
                if !suit {
                    p.cy(&e, [0.0, -0.255, 0.0], [0.085, 0.04, 0.085], trim);
                }
                fist(p, skin);
            }
        }
    }
}

/// An AI or a bot: a modern humanoid robot. Shells in two paints over dark metal actuators,
/// pistons, cables, a battery on its back; one of four heads (a helmet with a glass visor and
/// an eye strip, one big eye, a box with two eyes and an aerial, a glass dome with a light inside).
fn draw_robot(p: &mut Pen, r: &Rig, o: &Opts, look: &Look) {
    let b = look.bulk;
    let shell = mat(look.gi, LIT, 1.1);
    let panel = mat(look.top, LIT, 1.0);
    let mech = mat([0.07, 0.07, 0.08], METAL, 0.8);
    let act = mat([0.16, 0.16, 0.17], METAL, 1.0);
    let chrome = mat([0.75, 0.75, 0.78], METAL, 1.2);
    let rubber = mat([0.02, 0.02, 0.02], LIT, 0.2);
    let pulse = 0.7 + 0.5 * (o.time * 3.0).sin().abs();
    let led = Mat { glow: 2.2 * pulse, ..mat(look.accent, LIT, 0.0) };
    // legs
    for (i, &(m, m2)) in r.legs.iter().enumerate() {
        let z = r.side[i];
        p.axle(&m, [0.0; 3], 0.16 * b, 0.2, act);
        p.cy(&m, [0.0, -0.22, 0.0], [0.07, 0.4, 0.07], mech);
        p.seg(&m, -0.06, -0.36, 0.19 * b, 0.15 * b, 0.95, shell);
        // the hydraulics: hip (pelvis to thigh), knee (behind the thigh to the calf), ankle (shin
        // to the foot), each extending and retracting with its joint
        let f = foot_of(r, &m2);
        p.piston(world(&r.hip, [0.085, 0.0, z * 0.12]), world(&m, [0.08 * b, -0.2, 0.0]), 0.14, 0.017, mech, chrome);
        p.piston(world(&m, [-0.085 * b, -0.05, 0.0]), world(&m2, [-0.07 * b, -0.17, 0.0]), 0.33, 0.022, mech, chrome);
        p.piston(world(&m2, [0.065 * b, -0.12, 0.0]), world(&f, [0.12, -0.012, 0.0]), 0.2, 0.014, mech, chrome);
        p.axle(&m2, [0.0; 3], 0.15 * b, 0.19, act);
        p.axle(&m2, [0.0; 3], 0.09, 0.2, Mat { glow: 1.2 * pulse, ..mat(look.accent, LIT, 0.0) });
        p.cy(&m2, [0.0, -0.22, 0.0], [0.06, 0.38, 0.06], mech);
        p.seg(&m2, -0.07, -0.34, 0.16 * b, 0.12 * b, 0.95, shell);
        p.bx(&m2, [0.075 * b, -0.2, 0.0], [0.03, 0.22, 0.08 * b], panel);
        p.bx(&m2, [0.092 * b, -0.19, 0.0], [0.01, 0.16, 0.02], led);
        p.axle(&m2, [0.0, -0.43, 0.0], 0.09, 0.14, act);
        p.bx(&f, [0.07, -0.035, 0.0], [0.28, 0.06, 0.14 * b], shell);
        p.bx(&f, [0.07, -0.06, 0.0], [0.29, 0.02, 0.15 * b], rubber);
    }
    // pelvis, spine and bellows, chest, battery
    let (h, t) = (&r.hip, &r.torso);
    p.bx(h, [0.0, 0.0, 0.0], [0.24, 0.15, 0.34 * b], mech);
    for z in [-0.12f32, 0.12] {
        p.el(h, [0.0, -0.01, z * b], [0.2, 0.18, 0.14], shell);
    }
    for i in 0..5 {
        p.cy(t, [-0.01, 0.07 + i as f32 * 0.05, 0.0], [(0.22 - (i % 2) as f32 * 0.03) * b, 0.03, 0.28 * b], if i % 2 == 0 { mech } else { act });
    }
    p.cy(t, [-0.07, 0.18, 0.0], [0.06, 0.3, 0.06], chrome);
    p.el(t, [0.0, 0.45, 0.0], [0.3 * b, 0.36, 0.46 * b], shell);
    p.bx(t, [0.11 * b, 0.48, 0.0], [0.08, 0.22, 0.28 * b], panel);
    p.bx(t, [0.152 * b, 0.5, 0.0], [0.005, 0.03, 0.16], led);
    p.bx(t, [-0.17 * b, 0.42, 0.0], [0.1, 0.3, 0.3], mech);
    p.bx(t, [-0.222 * b, 0.48, 0.0], [0.005, 0.12, 0.02], led);
    // neck and cables
    p.cy(t, [0.01, 0.7, 0.0], [0.08, 0.14, 0.08], mech);
    for z in [-0.04f32, 0.04] {
        p.bar(t, [-0.05, 0.6, z], [-0.02, 0.76, z * 1.2], 0.018, rubber);
    }
    // the head
    let hd = &r.head;
    let glass = mat([0.015, 0.015, 0.02], METAL, 1.5);
    match look.robot_head {
        1 => {
            // a round head, one big eye
            p.el(hd, [0.0, 0.02, 0.0], [0.23, 0.23, 0.22], shell);
            p.axle(&rz(hd, PI / 2.0), [0.02, -0.09, 0.0], 0.13, 0.04, mech);
            p.put(CYL, &rz(&tr(hd, 0.105, 0.02, 0.0), PI / 2.0), [0.0; 3], [0.11, 0.02, 0.11], glass);
            p.put(CYL, &rz(&tr(hd, 0.116, 0.02, 0.0), PI / 2.0), [0.0; 3], [0.05, 0.01, 0.05], led);
            p.bx(hd, [0.0, 0.13, 0.0], [0.12, 0.03, 0.04], panel);
        }
        2 => {
            // a box with two eyes, a mouth grille, an aerial
            p.bx(hd, [0.0, 0.02, 0.0], [0.22, 0.22, 0.22], shell);
            p.bx(hd, [0.112, 0.02, 0.0], [0.01, 0.2, 0.2], panel);
            for z in [-0.05f32, 0.05] {
                p.put(CYL, &rz(&tr(hd, 0.118, 0.04, z), PI / 2.0), [0.0; 3], [0.05, 0.015, 0.05], glass);
                p.put(CYL, &rz(&tr(hd, 0.124, 0.04, z), PI / 2.0), [0.0; 3], [0.025, 0.01, 0.025], led);
            }
            for i in 0..4 {
                p.bx(hd, [0.118, -0.05, (i as f32 - 1.5) * 0.025], [0.006, 0.03, 0.01], mech);
            }
            p.cy(hd, [-0.03, 0.2, 0.0], [0.012, 0.16, 0.012], mech);
            let blink = if (o.time * 2.0).fract() < 0.5 { 2.5 } else { 0.3 };
            p.el(hd, [-0.03, 0.28, 0.0], [0.04, 0.04, 0.04], Mat { glow: blink, ..mat(look.accent, LIT, 0.0) });
        }
        3 => {
            // a glass dome, a light glowing inside it, a collar
            p.cy(hd, [0.0, -0.08, 0.0], [0.2, 0.05, 0.2], panel);
            p.el(hd, [0.0, -0.02, 0.0], [0.08, 0.08, 0.08], Mat { glow: 2.5 * pulse, ..mat(look.accent, LIT, 0.0) });
            p.cy(hd, [0.0, -0.06, 0.0], [0.05, 0.04, 0.05], chrome);
            p.s.put(BLEND, SPHERE, sc(&tr(hd, 0.0, 0.02, 0.0), 0.23, 0.24, 0.23), [0.5, 0.6, 0.7, 0.18], [p.glow, LIT, 2.0, 0.0]);
        }
        _ => {
            // a helmet, a glass face, an LED eye strip, ear sensors
            p.el(hd, [-0.005, 0.02, 0.0], [0.22, 0.24, 0.2], shell);
            p.el(hd, [0.055, -0.005, 0.0], [0.15, 0.17, 0.175], glass);
            p.bx(hd, [0.128, 0.015, 0.0], [0.01, 0.022, 0.11], led);
            p.bx(hd, [0.06, -0.1, 0.0], [0.08, 0.04, 0.12], panel);
            for z in [-0.11f32, 0.11] {
                p.axle(hd, [0.0, 0.0, z], 0.09, 0.035, act);
                p.axle(hd, [0.0, 0.0, z * 1.12], 0.05, 0.01, Mat { glow: 1.5 * pulse, ..mat(look.accent, LIT, 0.0) });
            }
        }
    }
    // arms: shoulder actuators and caps, plated arms, pistons, hands with fingers
    for (i, &(a, e)) in r.arms.iter().enumerate() {
        let z = r.side[i];
        p.axle(t, [0.0, 0.58, z * SHOULDER], 0.17, 0.12, act);
        p.el(t, [0.0, 0.62, z * 0.31 * b], [0.21 * b, 0.14, 0.2 * b], panel);
        p.cy(&a, [0.0, -0.15, 0.0], [0.07, 0.27, 0.07], mech);
        p.seg(&a, -0.05, -0.23, 0.135 * b, 0.115 * b, 1.0, shell);
        // (the shoulder's and the elbow's pistons)
        p.piston(world(t, [0.1, 0.44, z * 0.2 * b]), world(&a, [0.045 * b, -0.1, 0.0]), 0.16, 0.013, mech, chrome);
        p.piston(world(&a, [0.05 * b, -0.05, 0.0]), world(&e, [0.05 * b, -0.11, 0.0]), 0.21, 0.015, mech, chrome);
        p.axle(&e, [0.0; 3], 0.11, 0.15, act);
        p.seg(&e, -0.05, -0.21, 0.13 * b, 0.1 * b, 1.0, shell);
        p.cy(&e, [0.0, -0.265, 0.0], [0.09, 0.03, 0.09], mech);
        hand(p, &e, z, mech, act);
    }
}

/// A metal hand in a fist: palm, four fingers of two joints, a thumb.
fn hand(p: &mut Pen, e: &M4, z: f32, palm: Mat, finger: Mat) {
    p.bx(e, [0.0, -0.31, 0.0], [0.08, 0.09, 0.085], palm);
    for f in 0..4 {
        let fz = (f as f32 - 1.5) * 0.022;
        p.bx(e, [0.05, -0.33, fz], [0.035, 0.03, 0.018], finger);
        p.bx(e, [0.055, -0.36, fz], [0.025, 0.035, 0.018], finger);
    }
    p.bx(e, [0.04, -0.3, -z * 0.045], [0.025, 0.06, 0.02], finger);
}

/// A top AI or bot: an elite battle endoskeleton. Chrome bones and hydraulics, an open ribcage
/// round a glowing core, a metal skull with red eyes and teeth.
fn draw_endo(p: &mut Pen, r: &Rig, o: &Opts, look: &Look) {
    // (a metal skeleton built like a person's: the bones' own shapes, in polished alloy; the
    // joints in dark steel; hydraulics and their lines doing the muscles' work)
    let chrome = mat([0.56, 0.57, 0.6], METAL, 1.4);
    let steel = mat([0.3, 0.3, 0.32], METAL, 1.0);
    let dark = mat([0.06, 0.06, 0.07], METAL, 0.9);
    let hose = mat([0.03, 0.03, 0.03], LIT, 0.4);
    let red = Mat { glow: 3.0, ..mat([1.0, 0.04, 0.02], LIT, 0.0) };
    let pulse = 0.7 + 0.5 * (o.time * 4.0).sin().abs();
    // the legs: a femur (its head in the hip's socket, the shaft), the knee's hinge, a tibia and a
    // thinner fibula, the ankle's joint, a foot of five rays
    for (i, &(m, m2)) in r.legs.iter().enumerate() {
        let out = if i == 0 { -1.0 } else { 1.0 };
        p.el(&m, [0.0; 3], [0.085, 0.085, 0.085], chrome); // (the femur's head)
        p.el(&m, [-0.01, -0.03, out * 0.05], [0.06, 0.07, 0.06], chrome); // (the trochanter)
        p.bar(&m, [0.0, -0.02, out * 0.03], [0.004, -0.36, 0.0], 0.055, chrome);
        // the knee: a hinge. The femur ends in a fork (its condyles, either side) round a lug on
        // the tibia's head, an axle through all three with its bolt heads showing; a kneecap in
        // front, riding on the joint
        p.bx(&m, [0.0, -0.37, 0.0], [0.07, 0.04, 0.12], chrome); // (the fork's bridge)
        for dz in [-0.045f32, 0.045] {
            p.bx(&m, [0.0, -0.405, dz], [0.07, 0.07, 0.022], chrome);
            p.put(CYL, &rx(&tr(&m2, 0.0, 0.0, dz), PI / 2.0), [0.0; 3], [0.075, 0.022, 0.075], chrome); // (a condyle)
        }
        p.axle(&m2, [0.0; 3], 0.032, 0.13, dark);
        for dz in [-0.068f32, 0.068] {
            p.put(CYL, &rx(&tr(&m2, 0.0, 0.0, dz), PI / 2.0), [0.0; 3], [0.045, 0.012, 0.045], steel); // (bolt heads)
        }
        p.put(CYL, &rx(&m2, PI / 2.0), [0.0; 3], [0.06, 0.066, 0.06], steel); // (the tibia's lug)
        p.bx(&m2, [0.0, -0.045, 0.0], [0.05, 0.06, 0.06], steel);
        p.el(&m2, [0.0, -0.075, 0.0], [0.085, 0.04, 0.1], chrome); // (the tibia's plateau)
        // (the kneecap: halfway between the femur's front and the tibia's, as it rides the bend)
        let (fa, fb) = (world(&m, [0.05, -0.44, 0.0]), world(&m2, [0.05, 0.0, 0.0]));
        p.el(&I4, [(fa[0] + fb[0]) / 2.0, (fa[1] + fb[1]) / 2.0, (fa[2] + fb[2]) / 2.0], [0.045, 0.055, 0.05], chrome);
        p.bar(&m2, [0.012, -0.09, 0.0], [0.004, -0.41, 0.0], 0.045, chrome); // (tibia)
        p.bar(&m2, [-0.025, -0.09, out * 0.035], [-0.02, -0.4, out * 0.03], 0.022, chrome); // (fibula)
        // (the knee's flexor behind the thigh to behind the tibia: it closes up as the knee bends;
        // the calf's from behind the knee to the heel; each pin on a bracket back to its bone)
        let (k0, k1) = ([-0.06, -0.14, 0.0], [-0.055, -0.13, 0.0]);
        p.piston(world(&m, k0), world(&m2, k1), 0.2, 0.022, dark, chrome);
        p.bar(&m, k0, [0.0, -0.14, 0.0], 0.03, steel);
        p.bar(&m2, k1, [0.0, -0.13, 0.0], 0.03, steel);
        let (c0, c1) = ([-0.06, -0.2, 0.0], [-0.06, -0.02, 0.0]);
        let f = foot_of(r, &m2);
        p.piston(world(&m2, c0), world(&f, c1), 0.14, 0.022, dark, chrome);
        p.bar(&m2, c0, [0.0, -0.2, 0.0], 0.028, steel);
        p.bar(&m, [-0.045, -0.06, 0.0], [-0.05, -0.38, out * 0.02], 0.016, hose);
        p.bar(&m2, [-0.03, -0.1, out * 0.05], [-0.04, -0.38, out * 0.03], 0.013, hose);
        let f = foot_of(r, &m2);
        p.el(&f, [0.0, 0.0, 0.0], [0.07, 0.07, 0.08], dark); // (the ankle)
        p.bx(&f, [-0.02, -0.035, 0.0], [0.1, 0.05, 0.08], chrome); // (the heel's bone)
        p.bx(&f, [0.03, -0.02, 0.0], [0.07, 0.04, 0.09], steel);
        for ray in 0..5 {
            let dz = (ray as f32 - 2.0) * 0.022;
            p.bar(&f, [0.05, -0.03, dz * 0.8], [0.15, -0.05, dz], 0.016, chrome);
            p.el(&f, [0.15, -0.05, dz], [0.022, 0.022, 0.022], dark);
            p.bar(&f, [0.15, -0.05, dz], [0.2, -0.06, dz], 0.013, chrome);
        }
    }
    // the pelvis: the iliac wings flaring up and out, the sacrum, the hips' sockets
    let (h, t) = (&r.hip, &r.torso);
    for z in [-1.0f32, 1.0] {
        let wing = rx(&tr(h, -0.01, 0.07, z * 0.11), -z * 0.45);
        p.el(&wing, [0.0; 3], [0.13, 0.15, 0.04], chrome);
        p.el(h, [0.0, 0.0, z * 0.12], [0.1, 0.1, 0.1], dark);
        p.bar(h, [0.06, -0.02, z * 0.1], [0.07, -0.04, z * 0.02], 0.03, chrome); // (the pubic arch)
    }
    p.bx(h, [-0.07, 0.02, 0.0], [0.06, 0.14, 0.09], chrome);
    // the spine: vertebrae, each with its spinous process; the abdominal hydraulics either side
    for i in 0..11 {
        let y = 0.02 + i as f32 * 0.055;
        p.cy(t, [-0.07, y, 0.0], [0.06, 0.03, 0.06], chrome);
        p.cy(t, [-0.07, y + 0.0275, 0.0], [0.05, 0.02, 0.05], dark);
        p.bx(t, [-0.11, y, 0.0], [0.04, 0.02, 0.014], chrome);
    }
    for z in [-0.075f32, 0.075] {
        p.piston(world(h, [0.03, 0.08, z]), world(t, [0.06, 0.34, z * 1.3]), 0.17, 0.02, dark, chrome);
    }
    // the ribcage: ribs arcing from the spine round to the sternum, sloping down to the front;
    // the clavicles, the shoulder blades; the power cell inside
    p.bx(t, [0.125, 0.48, 0.0], [0.025, 0.24, 0.05], chrome);
    for j in 0..6 {
        let y = 0.6 - j as f32 * 0.048;
        let wide = 0.13 + (j as f32 * 0.9).sin() * 0.035;
        for z in [-1.0f32, 1.0] {
            let mut prev = [-0.07, y, z * 0.03];
            for k in 1..=5 {
                // (round from the spine (th 0) to beside the sternum, dropping as it comes forward)
                let th = k as f32 / 5.0 * PI * 0.92;
                let q = [-0.07 + (0.2 - 0.005 * j as f32) * (1.0 - th.cos()) / 2.0 - 0.01, y - 0.06 * (1.0 - th.cos()) / 2.0, z * wide * th.sin()];
                p.bar(t, prev, q, 0.022, chrome);
                prev = q;
            }
            p.bar(t, prev, [0.12, prev[1] + 0.01, z * 0.02], 0.018, steel);
        }
    }
    let core = Mat { glow: 2.5 * pulse, ..mat(look.accent, LIT, 0.0) };
    p.el(t, [0.02, 0.47, 0.0], [0.09, 0.09, 0.09], core);
    if p.dim == 1.0 {
        let w = world(t, [0.06, 0.47, 0.0]);
        p.s.glow(w, 0.45, look.accent, 0.45 * pulse);
    }
    for z in [-1.0f32, 1.0] {
        p.bar(t, [0.12, 0.62, z * 0.02], [-0.01, 0.62, z * (SHOULDER - 0.03)], 0.026, chrome); // (clavicle)
        let blade = ry(&tr(t, -0.11, 0.5, z * 0.13), z * 0.35);
        p.bx(&blade, [0.0; 3], [0.02, 0.18, 0.12], chrome);
        p.bar(t, [-0.12, 0.6, z * 0.1], [-0.06, 0.62, z * (SHOULDER - 0.02)], 0.022, chrome); // (its spine to the shoulder)
    }
    // the neck: vertebrae, the head's lift pistons, hoses
    for i in 0..4 {
        p.cy(t, [-0.02, 0.66 + i as f32 * 0.04, 0.0], [0.055, 0.022, 0.055], if i % 2 == 0 { chrome } else { dark });
    }
    for z in [-0.045f32, 0.045] {
        p.piston(world(t, [0.03, 0.62, z]), world(&r.head, [0.01, -0.08, z * 0.9]), 0.1, 0.012, dark, chrome);
        p.bar(t, [-0.06, 0.6, z], [-0.03, 0.8, z * 1.3], 0.016, hose);
    }
    // the skull: the cranium, the brow's ridge over deep sockets with red eyes, the cheekbones'
    // arches back to the ears, the nasal cavity, the upper teeth; a jaw hinged below the ears
    let hd = &r.head;
    p.el(hd, [-0.02, 0.05, 0.0], [0.2, 0.19, 0.17], chrome);
    p.el(hd, [0.035, 0.0, 0.0], [0.13, 0.13, 0.14], chrome);
    p.bx(hd, [0.083, 0.035, 0.0], [0.03, 0.025, 0.15], chrome);
    for z in [-0.038f32, 0.038] {
        p.el(hd, [0.083, 0.008, z], [0.04, 0.036, 0.045], dark);
        p.el(hd, [0.095, 0.008, z], [0.017, 0.017, 0.017], red);
        if p.dim == 1.0 {
            let w = world(hd, [0.105, 0.008, z]);
            p.s.glow(w, 0.08, [1.0, 0.1, 0.05], 0.9);
        }
        p.bar(hd, [0.075, -0.02, z * 1.5], [0.0, -0.015, z * 2.3], 0.02, chrome); // (the cheekbone)
        p.axle(hd, [-0.005, -0.04, z * 2.3], 0.03, 0.02, dark); // (the jaw's hinge)
        p.bar(hd, [0.0, -0.02, z * 2.1], [0.045, -0.1, z * 1.8], 0.016, dark);
    }
    p.bx(hd, [0.1, -0.025, 0.0], [0.012, 0.03, 0.022], dark); // (the nasal cavity)
    p.bx(hd, [0.07, -0.05, 0.0], [0.05, 0.022, 0.1], chrome);
    let tooth = mat([0.85, 0.85, 0.82], METAL, 1.0);
    for i in 0..8 {
        let a = (i as f32 - 3.5) * 0.2;
        let (x, z) = (0.06 + 0.035 * a.cos(), 0.05 * a.sin());
        p.bx(hd, [x, -0.07, z], [0.012, 0.022, 0.012], tooth);
        p.bx(hd, [x - 0.004, -0.095, z * 0.95], [0.012, 0.02, 0.012], tooth);
    }
    p.bx(hd, [0.045, -0.115, 0.0], [0.08, 0.025, 0.11], chrome); // (the mandible)
    for z in [-1.0f32, 1.0] {
        p.bar(hd, [0.0, -0.04, z * 0.075], [0.03, -0.115, z * 0.05], 0.02, chrome);
    }
    // the arms: the humerus (its head in the shoulder, the shaft, the elbow's condyles), a
    // radius and an ulna, the wrist; the biceps' and triceps' hydraulics; a skeletal hand
    for (i, &(a, e)) in r.arms.iter().enumerate() {
        let z = r.side[i];
        p.el(t, [0.0, 0.58, z * SHOULDER], [0.1, 0.1, 0.1], dark);
        p.el(&a, [0.0; 3], [0.085, 0.085, 0.085], chrome);
        p.bar(&a, [0.0, -0.03, 0.0], [0.0, -0.26, 0.0], 0.042, chrome);
        p.el(&e, [0.0, 0.015, 0.0], [0.07, 0.06, 0.09], chrome);
        p.axle(&e, [0.0; 3], 0.04, 0.11, dark);
        p.piston(world(&a, [0.05, -0.04, 0.0]), world(&e, [0.045, -0.09, 0.0]), 0.19, 0.018, dark, chrome);
        p.piston(world(&a, [-0.05, -0.05, 0.0]), world(&e, [-0.045, 0.03, 0.0]), 0.15, 0.016, dark, chrome);
        p.bar(&e, [0.01, -0.02, 0.025], [0.01, -0.26, -0.015], 0.024, chrome); // (radius)
        p.bar(&e, [-0.02, -0.02, -0.02], [-0.005, -0.26, 0.015], 0.026, chrome); // (ulna)
        p.bar(&e, [-0.035, -0.04, 0.0], [-0.025, -0.24, 0.0], 0.013, hose);
        p.el(&e, [0.0, -0.275, 0.0], [0.05, 0.04, 0.06], dark);
        hand(p, &e, z, steel, chrome);
    }
}

// ------------------------------------------------------------ playing a fight

// (each fighter's distance from the centre at rest: close enough that a blow is a step in)
const GAP: f32 = 0.85;
/// a step's length: half a walk cycle covers it
const STRIDE: f32 = 0.42;
/// the leg's bones (the rig's): hip to knee, knee to ankle; the ankle's height above the sole
const THIGH: f32 = 0.44;
const SHIN: f32 = 0.44;
const ANKLE_UP: f32 = 0.07;
/// how much of the cycle a foot is planted (more than half: walking, both feet down at times)
const STANCE_SHARE: f32 = 0.6;

/// Where the ankle is (from the hip joint, x forward, y up) for a hip and a knee angle.
fn ankle_at(hip: f32, knee: f32) -> (f32, f32) {
    (THIGH * hip.sin() + SHIN * (hip + knee).sin(), -THIGH * hip.cos() - SHIN * (hip + knee).cos())
}

/// Two-bone inverse kinematics: the hip and knee angles that put the ankle at (x, y) from the hip
/// joint, the knee bending forward (out of reach: the leg straight, pointing at it).
fn leg_ik(x: f32, y: f32) -> (f32, f32) {
    let d = (x * x + y * y).sqrt().clamp(0.05, THIGH + SHIN - 1e-4);
    let toward = x.atan2(-y);
    let at_hip = ((THIGH * THIGH + d * d - SHIN * SHIN) / (2.0 * THIGH * d)).clamp(-1.0, 1.0).acos();
    let at_knee = ((THIGH * THIGH + SHIN * SHIN - d * d) / (2.0 * THIGH * SHIN)).clamp(-1.0, 1.0).acos();
    (toward + at_hip, -(PI - at_knee))
}

/// The hip joint's height above the floor, as the rig places it.
fn hip_height(p: &Pose, rig_time: f32) -> f32 {
    0.98 - p[CROUCH] * 0.5 + p[Y] + (rig_time * 4.0).sin() * 0.025 * (1.0 - p[FALL].abs().min(1.0))
}

/// Footwork over a pose: feet planted on the floor by inverse kinematics, and a walk where they
/// move. `phase` runs with the distance walked (forwards or back), `amount` is how much they're
/// walking (0 standing, 1 walking). Each foot is planted for 60% of the cycle, still on the floor
/// while the body passes over it, then swings forward with a small lift; the feet are half a
/// cycle apart. Hips drop where a planted foot couldn't reach. A leg raised on purpose (a kick, a
/// jump) is left as it is; so is a fall. `rig_time` is the time the rig bobs to.
fn footwork(p: &mut Pose, phase: f32, amount: f32, rig_time: f32) {
    let a = amount;
    let sn = phase.sin();
    // (the upper body: a calm swing against the legs)
    p[SHL] -= a * 0.12 * sn;
    p[SHR] += a * 0.12 * sn;
    p[TWIST] += a * 0.06 * sn;
    p[LEAN] += a * 0.03;
    // (the body rises over the planted foot and dips when both feet are down)
    p[CROUCH] += a * 0.16;
    p[Y] -= a * 0.055 * (2.0 * (phase - 0.31)).cos();
    if p[FALL] != 0.0 {
        return;
    }
    let legs = [(HIPL, KNL, 0.0f32, 0.1f32), (HIPR, KNR, 0.5, -0.1)];
    let mut feet = [(0.0f32, 0.0f32, false); 2];
    let hip = hip_height(p, rig_time);
    for (i, &(hi, ki, offset, base)) in legs.iter().enumerate() {
        let (fx, fy) = ankle_at(p[hi], p[ki]);
        // (a foot well off the floor in the pose is raised on purpose)
        if hip + fy - ANKLE_UP > 0.25 {
            continue;
        }
        let u = (phase / (2.0 * PI) + offset).rem_euclid(1.0);
        let reach = STANCE_SHARE * STRIDE;
        let (gx, lift) = if u < STANCE_SHARE {
            (reach - u / STANCE_SHARE * 2.0 * reach, 0.0)
        } else {
            let v = (u - STANCE_SHARE) / (1.0 - STANCE_SHARE);
            (-reach + ease(v) * 2.0 * reach, (v * PI).sin() * 0.08)
        };
        feet[i] = (fx + (base + gx - fx) * a, lift * a, true);
    }
    // (the hips come down so every planted foot reaches the floor)
    let mut hip = hip;
    for &(x, lift, planted) in &feet {
        if planted {
            let most = ((THIGH + SHIN - 0.005).powi(2) - x * x).max(0.0).sqrt() + ANKLE_UP + lift;
            if hip > most {
                p[Y] -= hip - most;
                hip = most;
            }
        }
    }
    for (i, &(hi, ki, _, _)) in legs.iter().enumerate() {
        let (x, lift, planted) = feet[i];
        if planted {
            let (h, k) = leg_ik(x, ANKLE_UP + lift - hip);
            p[hi] = h;
            p[ki] = k;
        }
    }
}

pub struct Game {
    pub hist: History,
    fight: Option<Fight>,
    done: bool,
    cur: usize,
    clock: f64,
    pub playing: bool,
    pub speed: f64,
    time: f64,
    yaw: f32,
    dist: f32,
    /// each fighter's walk: its phase, where they were last frame, how much they're walking
    walk: [(f32, f32, f32); MAX_FIGHTERS],
    /// (and where on the floor's depth they were last frame)
    last_z: [f32; MAX_FIGHTERS],
    /// the last frame's real seconds
    last_dt: f32,
    /// which room they fight in (see ROOMS)
    pub room: usize,
    /// the fights found in the history (see find_fights), as of `episodes_at` commits
    pub episodes: Vec<Episode>,
    episodes_at: usize,
    /// the fighters' looks: the fight's, or the players picked before it starts
    looks: [Look; MAX_FIGHTERS],
    /// bodies made lately, for the looks shown (pointing along the list of fights shows many)
    bodies: Vec<std::rc::Rc<SkinMesh>>,
    /// each fighter's simulated cloth and hair
    cloth: [Cloth; MAX_FIGHTERS],
    /// the arena's battles found in the history (see find_battles), as of `battles_at` commits
    pub battles: Vec<Battle>,
    battles_at: usize,
    /// the arena: who's in the left and right lanes (the two at it), each fighter's place on the
    /// ring's floor as they walk between the lanes and the ropes, and the move that was shown
    lanes: [usize; 2],
    anchor: [[f32; 2]; MAX_FIGHTERS],
    anchor_at: usize,
    pub scene: Scene,
}

/// Where the arena's fighters wait their turn: against the ropes at the back of the ring.
const ROPES: [[f32; 2]; 2] = [[-1.95, -1.55], [1.95, -1.55]];
/// Each fighter's place when a fight starts: the two lanes, then the ropes.
const START_ANCHORS: [[f32; 2]; MAX_FIGHTERS] = [[-GAP, 0.0], [GAP, 0.0], ROPES[0], ROPES[1]];

impl Default for Game {
    fn default() -> Self {
        Game::new()
    }
}

/// What the page shows over the picture, for the current moment.
pub struct Hud<'a> {
    pub mv: Option<&'a Move>,
    pub index: usize,
    pub count: usize,
    /// seconds into the move
    pub s: f64,
    /// the state as shown: before this move until it lands
    pub st: State,
    pub over: bool,
    /// the playhead is at the end of what has come in, and more is coming
    pub waiting: bool,
}

impl Game {
    pub fn new() -> Game {
        Game { hist: History::default(), fight: None, done: false, cur: 0, clock: 0.0, playing: false, speed: 1.0, time: 0.0, yaw: 0.0, dist: 7.0, walk: [(0.0, -GAP, 0.0), (0.0, GAP, 0.0), (0.0, ROPES[0][0], 0.0), (0.0, ROPES[1][0], 0.0)], last_z: [0.0, 0.0, ROPES[0][1], ROPES[1][1]], last_dt: 0.0, room: 0, episodes: Vec::new(), episodes_at: usize::MAX, looks: [LOOKS[0], LOOKS[1], LOOKS[0], LOOKS[1]], bodies: Vec::new(), cloth: Default::default(), battles: Vec::new(), battles_at: usize::MAX, lanes: [0, 1], anchor: START_ANCHORS, anchor_at: usize::MAX, scene: Scene::default() }
    }

    pub fn add_commit(&mut self, ts: f64, author: &str, changes: &[(&str, u8)]) {
        self.add_commit_full(ts, author, "", false, changes);
    }
    /// A commit with its subject and whether it was rebased (see History::add_full).
    pub fn add_commit_full(&mut self, ts: f64, author: &str, msg: &str, rebased: bool, changes: &[(&str, u8)]) {
        self.hist.add_full(ts, author, msg, rebased, changes);
        if let Some(f) = self.fight.as_mut() {
            f.catch_up(&self.hist);
        }
    }

    /// The whole history is in: the fight can end.
    pub fn set_done(&mut self, done: bool) {
        self.done = done;
        if let (true, Some(f)) = (done, self.fight.as_mut()) {
            f.catch_up(&self.hist);
            f.finish();
        }
    }

    /// A fight between two authors (by name); false if either isn't in the history.
    pub fn start(&mut self, a: &str, b: &str) -> bool {
        let (Some(a), Some(b)) = (self.hist.author_index(a), self.hist.author_index(b)) else { return false };
        if a == b {
            return false;
        }
        self.looks[0] = self.look_of(self.hist.author(a), 0);
        self.looks[1] = self.look_of(self.hist.author(b), 1);
        let mut f = Fight::new(a, b);
        f.catch_up(&self.hist);
        if self.done {
            f.finish();
        }
        self.fight = Some(f);
        self.cur = 0;
        self.clock = 0.0;
        self.playing = true;
        true
    }

    /// The fights found in the history so far (found again only when it has grown).
    pub fn fights(&mut self) -> &[Episode] {
        if self.episodes_at != self.hist.len() {
            self.episodes = find_fights(&self.hist);
            self.episodes_at = self.hist.len();
        }
        &self.episodes
    }

    /// Replays fight `i` (of `fights()`): its stretch of the history, its two authors.
    pub fn start_episode(&mut self, i: usize) -> bool {
        self.fights();
        let Some(e) = self.episodes.get(i).cloned() else { return false };
        self.looks[0] = self.look_of(self.hist.author(e.a), 0);
        self.looks[1] = self.look_of(self.hist.author(e.b), 1);
        let mut f = Fight::window(e.a, e.b, e.from, e.until);
        f.catch_up(&self.hist);
        self.fight = Some(f);
        self.cur = 0;
        self.clock = 0.0;
        self.playing = true;
        true
    }

    /// The arena's battles found in the history so far (found again only when it has grown).
    pub fn battles(&mut self) -> &[Battle] {
        if self.battles_at != self.hist.len() {
            self.battles = find_battles(&self.hist);
            self.battles_at = self.hist.len();
        }
        &self.battles
    }

    /// Replays battle `i` (of `battles()`) in the arena: its stretch of the history, its cast in
    /// the ring (the first two in the lanes, the rest at the ropes).
    pub fn start_battle(&mut self, i: usize) -> bool {
        self.battles();
        let Some(b) = self.battles.get(i).cloned() else { return false };
        for (k, &a) in b.cast.iter().enumerate() {
            self.looks[k] = self.look_of(self.hist.author(a), k);
        }
        let mut f = Fight::window_cast(b.cast.clone(), b.from, b.until);
        f.catch_up(&self.hist);
        self.fight = Some(f);
        self.cur = 0;
        self.clock = 0.0;
        self.playing = true;
        self.lanes = [0, 1];
        self.anchor = START_ANCHORS;
        self.anchor_at = usize::MAX;
        true
    }

    /// The arena: who takes the lanes for this move (the mover and whom it's aimed at; the final
    /// bell: the winner and the last one down), whoever stands further left on the left.
    fn arena_lanes(&mut self, mv: Option<&Move>) -> [usize; 2] {
        let n = self.fight.as_ref().map_or(2, |f| f.fighters.len());
        let (a, b) = match mv {
            Some(m) if m.commit != u32::MAX => (m.w, m.t),
            Some(m) if m.kind == Kind::Final => (if m.winner >= 0 { m.winner as usize } else { m.t }, m.t),
            _ => (self.lanes[0], self.lanes[1]),
        };
        let b = if a == b { (1..n).map(|d| (a + d) % n).find(|&k| self.lanes.contains(&k)).unwrap_or((a + 1) % n) } else { b };
        self.lanes = if self.anchor[a][0] <= self.anchor[b][0] { [a, b] } else { [b, a] };
        self.lanes
    }

    /// A contributor's fighter here: their own look, and for an AI or a bot near the top of this
    /// history's leaderboard (top 3, or a tenth of the commits), the elite endoskeleton.
    pub fn look_of(&self, name: &str, slot: usize) -> Look {
        let mut l = look_for(name, slot);
        if let (true, Some(i)) = (l.robot, self.hist.author_index(name)) {
            let mine = self.hist.counts[i as usize];
            let rank = 1 + self.hist.counts.iter().filter(|&&n| n > mine).count();
            l.elite = rank <= 3 || mine as f64 >= self.hist.len() as f64 * 0.1;
        }
        l
    }

    /// Shows two players (by name) in the arena before their fight starts.
    pub fn preview(&mut self, a: &str, b: &str) {
        if self.fight.is_none() {
            self.looks[0] = self.look_of(a, 0);
            self.looks[1] = self.look_of(b, 1);
        }
    }

    pub fn stop(&mut self) {
        self.fight = None;
        self.playing = false;
    }

    pub fn hist_path(&self, p: u32) -> &str {
        self.hist.path(p)
    }

    pub fn fight(&self) -> Option<&Fight> {
        self.fight.as_ref()
    }

    pub fn seek(&mut self, i: usize) {
        if let Some(f) = &self.fight {
            self.cur = i.min(f.moves.len().saturating_sub(1));
            self.clock = 0.0;
        }
    }

    /// Play again from the start when the fight is over and shown to its end.
    pub fn at_final_end(&self) -> bool {
        self.fight.as_ref().is_some_and(|f| f.over && self.cur + 1 == f.moves.len() && self.clock >= f.moves[self.cur].dur())
    }

    pub fn orbit(&mut self, dx: f32) {
        self.yaw = (self.yaw - dx * 0.006).clamp(-1.1, 1.1);
    }
    pub fn reset_view(&mut self) {
        self.yaw = 0.0;
    }

    pub fn advance(&mut self, dt: f64) {
        self.time += dt;
        self.last_dt = dt as f32;
        let Some(f) = &self.fight else { return };
        if !self.playing || f.moves.is_empty() {
            return;
        }
        self.clock += dt * self.speed;
        while self.cur < f.moves.len() && self.clock >= f.moves[self.cur].dur() {
            if self.cur == f.moves.len() - 1 {
                self.clock = f.moves[self.cur].dur();
                break;
            }
            self.clock -= f.moves[self.cur].dur();
            self.cur += 1;
        }
    }

    pub fn hud(&self) -> Hud<'_> {
        let Some(f) = &self.fight else {
            return Hud { mv: None, index: 0, count: 0, s: 0.0, st: State::default(), over: false, waiting: false };
        };
        let m = &f.moves[self.cur];
        let prev = if self.cur > 0 { f.moves[self.cur - 1].st } else { State::default() };
        let landed = match m.kind.impact() {
            Some(imp) => self.clock >= imp * m.kind.dur(),
            None => true,
        };
        let at_end = self.cur + 1 == f.moves.len() && self.clock >= m.dur();
        Hud { mv: Some(m), index: self.cur, count: f.moves.len(), s: self.clock, st: if landed { m.st } else { prev }, over: f.over, waiting: at_end && !f.over }
    }

    /// Builds this frame's scene for a view of aspect `asp` (width / height).
    pub fn build(&mut self, asp: f32) {
        let time = self.time as f32;
        let mv = self.fight.as_ref().map(|f| f.moves[self.cur].clone());
        let prev_mv = self.fight.as_ref().and_then(|f| self.cur.checked_sub(1).map(|i| f.moves[i].clone()));
        // (the arena: the two at it fight in the left and right lanes, as a pair fight's two do,
        // their move seen as if they were fighters 0 and 1; the rest wait at the ropes)
        let n = self.fight.as_ref().map_or(2, |f| f.fighters.len());
        let arena = n > 2;
        let lanes = if arena { self.arena_lanes(mv.as_ref()) } else { [0, 1] };
        let out_now = mv.as_ref().map_or([false; MAX_FIGHTERS], |m| m.st.out);
        let in_lanes = |m: Move| -> Move {
            if !arena {
                return m;
            }
            let slot = |k: usize| lanes.iter().position(|&l| l == k);
            let mut v = m.clone();
            v.w = slot(m.w).unwrap_or(0);
            v.t = 1 - v.w;
            v.winner = if m.winner >= 0 { slot(m.winner as usize).map_or(-1, |s| s as i32) } else { -1 };
            if slot(m.w).is_none() || slot(m.t).is_none() {
                v.ko = false;
            }
            v
        };
        let mv = mv.map(in_lanes);
        let prev_mv = prev_mv.map(in_lanes);
        // (the final scene's camera and light: the winner, and how far in it is)
        let mut focus: Option<(usize, f32)> = None;
        let s = self.clock as f32;
        let mut x = [-GAP, GAP];
        let mut pose = [STANCE, STANCE];
        let (mut glow, mut flash) = ([0f32; 2], [0f32; 2]);
        let (mut shake, mut light) = (0f32, 0f32);
        let mut proj: Option<(f32, f32, usize, f32)> = None;
        let mut sparks: Option<(f32, f32, f32, bool, f32)> = None;
        let mut dmg = [0.0, 0.0, 2.0, 0.0];
        let mut cheer = 0f32;
        let mut aura: Option<usize> = None;
        // (how free each fighter is to bob, weave and shuffle: not while attacking, hit or out)
        let mut free = [1f32; 2];
        // (a rebase's afterimages: who, from where to where, how far along; a heal; the projectile's
        // look: 0 energy, 1 a revert's rewind, 2 a force push's shockwave)
        let mut ghosts: Option<(usize, f32, f32, f32)> = None;
        let mut heal_fx: Option<(usize, f32)> = None;
        let mut proj_kind = 0;
        // (a force push: the orb (where, how big, whose, how formed), the blast (where, seconds since,
        // whose), and the camera's punch in)
        let mut orb: Option<(f32, f32, f32, usize, f32)> = None;
        let mut blast: Option<(f32, f32, usize)> = None;
        let mut punch = 0f32;
        if let Some(m) = &mv {
            if let Some(imp) = m.kind.impact() {
                let (w, o) = (m.w, 1 - m.w);
                let face = if w == 0 { 1.0 } else { -1.0 };
                let d = m.kind.dur() as f32;
                let imp = imp as f32;
                // (a hit stops time for a moment, as in the arcades)
                // (a force push holds the moment longer)
                let hold = if m.kind == Kind::ForcePush { 0.28 } else { 0.09 };
                let s = s - (s - imp * d).clamp(0.0, hold) * 0.8;
                let t = (s / d).min(1.0);
                let reach = match m.kind {
                    Kind::Kick => 1.35,
                    Kind::Sweep => 1.4,
                    _ => 1.05,
                };
                let ranged = matches!(m.kind, Kind::Special | Kind::Revert | Kind::ForcePush) || (m.kind == Kind::Super && m.n == 0);
                if !ranged {
                    // (stepping in to strike, then stepping back out)
                    x[w] = -face * GAP + face * (2.0 * GAP - reach).max(0.0) * bump(t, 0.0, imp * 0.8, 1.0);
                }
                let name = match m.kind {
                    Kind::Punch | Kind::Rebase => "punch",
                    Kind::Kick => "kick",
                    Kind::Sweep => "sweep",
                    Kind::Special | Kind::Revert | Kind::ForcePush => "special",
                    _ => "super",
                };
                let strike = pose_of(name);
                pose[w] = if m.kind == Kind::Super {
                    let wind = mix(&STANCE, &pose_of("windup"), bump(t, 0.0, 0.25, imp * 0.8));
                    mix(&wind, &strike, bump(t, imp * 0.6, imp, 0.95))
                } else if matches!(m.kind, Kind::Special | Kind::Revert | Kind::ForcePush) {
                    let wind = mix(&STANCE, &pose_of("windup"), bump(t, 0.0, imp * 0.35, imp * 0.6));
                    mix(&wind, &strike, bump(t, imp * 0.45, imp * 0.65, 1.0))
                } else {
                    mix(&STANCE, &strike, bump(t, imp * 0.55, imp, (imp + 0.35).min(1.0)))
                };
                if m.kind == Kind::Super {
                    glow[w] = 0.35 + 0.35 * (time * 30.0).sin().abs();
                    aura = Some(w);
                }
                if m.kind == Kind::ForcePush {
                    glow[w] = bump(t, 0.0, imp, 1.0) * 0.8;
                    aura = Some(w);
                }
                if m.kind == Kind::Rebase {
                    // (out of the past: afterimages trailing the dash)
                    let dash = bump(t, 0.0, imp * 0.7, 1.0);
                    if dash > 0.05 {
                        ghosts = Some((w, -face * GAP, x[w], dash));
                    }
                }
                if m.kind == Kind::ForcePush {
                    // the orb forms between the palms, then flies; it bursts on them
                    let hands = [x[w] + face * 0.62, 1.4 + pose[w][Y]];
                    let launch = imp * 0.5;
                    if t < launch {
                        let g = ease(t / launch);
                        orb = Some((hands[0], hands[1], 0.12 + 0.48 * g, w, g));
                    } else if t < imp {
                        let p = ease((t - launch) / (imp - launch));
                        let to = x[o] - face * 0.25;
                        orb = Some((hands[0] + (to - hands[0]) * p, hands[1] - 0.15 * p, 0.6, w, 1.0));
                    }
                    if t >= imp {
                        blast = Some((x[o] - face * 0.25, (t - imp) * d, w));
                    }
                }
                if ranged && m.kind != Kind::ForcePush {
                    let p = (t - imp * 0.4) / (imp * 0.6);
                    if p > 0.0 && p < 1.0 {
                        let k = match m.kind {
                            Kind::ForcePush => 2,
                            Kind::Revert => 1,
                            _ => 0,
                        };
                        proj = Some((x[w] + face * 0.75 + (x[o] - x[w] - face * 1.1) * p, 1.42 + pose[w][Y] * 0.5, w, p));
                        proj_kind = k;
                    }
                }
                if t >= imp {
                    let after = (t - imp) / (1.0 - imp);
                    let kb = if m.block { 0.25 } else { (0.5 + m.dmg as f32 / 30.0) * if m.kind == Kind::ForcePush { 2.2 } else { 1.0 } };
                    if !m.ko {
                        x[o] += face * kb * ease((after * 2.5).min(1.0)) * (1.0 - ease((after * 1.4 - 0.4).max(0.0)));
                    }
                    pose[o] = if m.block {
                        mix(&STANCE, &pose_of("block"), bump(t, imp - 0.1, imp + 0.05, 1.0))
                    } else if m.ko {
                        // (knocked out: the fall is physics from here, the clock unslowed)
                        let since = self.clock as f32 - imp * d;
                        let (p, slide) = knockdown(since, (m.dmg as f32 / 40.0).clamp(0.0, 1.0), &mix(&STANCE, &pose_of("hit"), 0.8));
                        x[o] += face * (0.25 + slide);
                        p
                    } else {
                        mix(&STANCE, &pose_of("hit"), bump(t, imp - 0.01, imp + 0.05, (imp + 0.4).min(1.0)))
                    };
                    flash[o] = if m.block { 0.0 } else { (1.0 - after * 5.0).max(0.0) * 1.5 };
                    shake = (1.0 - after * 4.0).max(0.0) * if m.block { 0.02 } else { 0.05 + m.dmg as f32 / 350.0 };
                    light = if m.block { 0.0 } else { (1.0 - after * 6.0).max(0.0) * (0.3 + m.dmg as f32 / 60.0) };
                    cheer = (1.0 - after).max(0.0) * if m.block { 0.3 } else { 1.0 };
                    if m.kind == Kind::ForcePush {
                        // (the screen shakes hard, the light whites out, the camera punches in)
                        let sa = after * d;
                        shake = (1.0 - sa / 0.9).max(0.0).powi(2) * 0.3;
                        light = (1.0 - sa / 0.5).max(0.0) * 1.6;
                        punch = (1.0 - sa / 0.6).max(0.0);
                    }
                    let sa = after * d;
                    if sa < 0.4 {
                        let y = match m.kind {
                            Kind::Sweep => 0.35,
                            Kind::Kick => 1.2,
                            _ => 1.45,
                        };
                        sparks = Some((x[o] - face * 0.2, y, sa / 0.4, m.block, m.dmg as f32 + (m.ts as f32 % 97.0)));
                    }
                    if sa < 0.9 && !m.block {
                        dmg = [x[o], 0.0, sa / 0.9, m.dmg as f32];
                    }
                } else if !ranged && t > imp * 0.5 {
                    // (the defender braces as the blow comes)
                    pose[o] = mix(&STANCE, &pose_of("block"), if m.block { bump(t, imp * 0.5, imp, 1.0) } else { 0.0 });
                }
                // (the attacker is busy until the move's end; the defender until it comes, and as they
                // recover)
                free[w] = ((t - 0.85) / 0.15).clamp(0.0, 1.0);
                free[o] = if t < imp { (1.0 - t / (imp * 0.6)).clamp(0.0, 1.0) } else { (((t - imp) / (1.0 - imp)) * 2.0 - 1.0).clamp(0.0, 1.0) };
                if m.evade > 0 {
                    // ducking under, or jumping over: the blow goes by, nothing is knocked back
                    let (name, from) = if m.evade == 1 { ("duck", imp - 0.22) } else { ("hop", imp - 0.18) };
                    let k = bump(t, from, imp - 0.02, (imp + 0.38).min(1.0));
                    pose[o] = mix(&STANCE, &pose_of(name), k);
                    x[o] = if w == 0 { GAP } else { -GAP };
                    sparks = None;
                    free[o] = 0.0;
                }
                if m.ko && t >= imp {
                    free[o] = 0.0;
                }
                if m.ko && s > d {
                    free = [0.0; 2];
                    let lk = &self.looks[w];
                    pose[w] = mix(&STANCE, &victory(lk.victory, 0.0, lk.tempo, lk.lefty, 0.0), ease(((s - d) / 0.6).min(1.0)));
                    cheer = 1.0;
                }
            } else if matches!(m.kind, Kind::Undo | Kind::Hotfix) {
                // healing: a green glow, sparkles rising, the number
                let t = s / m.kind.dur() as f32;
                free[m.w] = 0.0;
                pose[m.w] = mix(&STANCE, &pose_of("charge"), bump(t, 0.0, 0.3, 1.0));
                heal_fx = Some((m.w, t));
                if m.heal > 0 && t < 0.9 {
                    dmg = [x[m.w], 0.0, t / 0.9, -(m.heal as f32)];
                }
            } else if m.kind == Kind::Fumble {
                // a stumble: a slip backwards, arms out, and a little of their own health
                let t = s / m.kind.dur() as f32;
                let face = if m.w == 0 { 1.0 } else { -1.0 };
                let slip = bump(t, 0.1, 0.4, 1.0);
                free[m.w] = 0.0;
                pose[m.w] = mix(&STANCE, &pose_of("hit"), slip);
                pose[m.w][HIPL] += slip * 0.9;
                pose[m.w][KNL] -= slip * 0.2;
                x[m.w] -= face * 0.35 * slip;
                if t > 0.35 && t < 0.95 && m.heal < 0 {
                    dmg = [x[m.w], 0.0, (t - 0.35) / 0.6, -(m.heal as f32)];
                }
            } else if m.kind == Kind::Charge {
                let t = s / Kind::Charge.dur() as f32;
                free[m.w] = 1.0 - bump(t, 0.0, 0.3, 1.0);
                pose[m.w] = mix(&STANCE, &pose_of("charge"), bump(t, 0.0, 0.3, 1.0));
                glow[m.w] = bump(t, 0.0, 0.3, 1.0) * 0.5;
                aura = Some(m.w);
            } else if m.kind == Kind::Final && m.winner >= 0 {
                // the final scene: the loser goes down (or stays down, if the last blow put them
                // there); the winner gets up if they were down, raises a fist, then celebrates:
                // pumping it, hopping, turning to the crowd; the camera comes round to them
                let (wi, lo) = (m.winner as usize, 1 - m.winner as usize);
                free = [0.0; 2];
                let back = |k: usize| if k == 0 { -1.0 } else { 1.0 };
                let floored = |k: usize| prev_mv.as_ref().filter(|p| p.ko && 1 - p.w == k).map(|p| (p.dmg as f32 / 40.0).clamp(0.0, 1.0));
                let staggered = mix(&STANCE, &pose_of("hit"), 0.6);
                let (p, slide) = match floored(lo) {
                    Some(power) => knockdown(6.0 + s, power, &mix(&STANCE, &pose_of("hit"), 0.8)),
                    None => knockdown(s, 0.1, &staggered),
                };
                pose[lo] = p;
                x[lo] += back(lo) * (0.25 * floored(lo).map_or(0.0, |_| 1.0) + slide);
                let mut up_at = 0.0;
                if let Some(power) = floored(wi) {
                    let (lying, slide) = knockdown(6.0, power, &mix(&STANCE, &pose_of("hit"), 0.8));
                    let k = ease((s / 1.4).min(1.0));
                    pose[wi] = mix(&lying, &STANCE, k);
                    pose[wi][FALL] = lying[FALL] * (1.0 - k);
                    x[wi] += back(wi) * (0.25 + slide) * (1.0 - k);
                    up_at = 1.5;
                }
                let c = s - up_at;
                if c > 0.0 {
                    // (their own celebration: see `victory`)
                    let lk = &self.looks[wi];
                    let win = victory(lk.victory, c, lk.tempo, lk.lefty, back(wi));
                    pose[wi] = mix(&pose[wi], &win, ease((c / 0.6).min(1.0)));
                }
                if s > 1.4 {
                    focus = Some((wi, ease(((s - 1.4) / 2.4).min(1.0))));
                }
                cheer = 1.0;
            } else if m.kind == Kind::Round && s < 1.5 {
                // (walking in from the corners: the walk cycle strides them in)
                let k = ease(s / 1.5);
                x = [-2.6 + (2.6 - GAP) * k, 2.6 - (2.6 - GAP) * k];
                free = [ease((s - 1.0) * 2.0); 2];
            }
        }

        // combatants between blows: shuffling in and out, swaying, twisting, and every few
        // seconds a quick duck with the guard coming up (bob and weave); the walk cycle steps
        // their feet through it
        for k in 0..2 {
            let f = free[k];
            if f <= 0.0 {
                continue;
            }
            let ph = time + k as f32 * 2.3;
            let face = if k == 0 { 1.0 } else { -1.0 };
            x[k] += face * f * 0.14 * (ph * 0.9).sin();
            let dip = (ph * 1.6).sin().max(0.0).powi(4);
            pose[k][CROUCH] += f * 0.34 * dip;
            pose[k][LEAN] += f * (0.09 * (ph * 1.6).sin() + 0.2 * dip);
            pose[k][TWIST] += f * 0.16 * (ph * 1.1).sin();
            pose[k][SHL] += f * 0.18 * dip;
            pose[k][SHR] += f * 0.18 * dip;
        }

        // where each fighter is drawn, and how: a pair fight's two in their lanes; the arena's two at
        // it in the lanes (walking there from wherever they were), the rest against the ropes,
        // facing the action, bobbing on their toes; those eliminated, gone
        let dt = self.last_dt.max(0.0);
        let mut spots = [Spot::lane(0, -GAP); MAX_FIGHTERS];
        let mut rpose = [STANCE; MAX_FIGHTERS];
        let (mut rglow, mut rflash) = ([0f32; MAX_FIGHTERS], [0f32; MAX_FIGHTERS]);
        let mut shown = [false; MAX_FIGHTERS];
        if !arena {
            for k in 0..2 {
                spots[k] = Spot::lane(k, x[k]);
                rpose[k] = pose[k];
                rglow[k] = glow[k];
                rflash[k] = flash[k];
                shown[k] = true;
            }
        } else {
            // (a jump along the fight (the scrubber): everyone straight to their places)
            let jump = self.anchor_at == usize::MAX || (self.cur != self.anchor_at && self.cur != self.anchor_at + 1);
            self.anchor_at = self.cur;
            let lane_x = |s: usize| if s == 0 { -GAP } else { GAP };
            let mid = (x[0] + x[1]) / 2.0;
            let mut waiting = 0;
            for k in 0..n {
                let slot = lanes.iter().position(|&l| l == k);
                if slot.is_none() && out_now[k] {
                    continue;
                }
                let target = match slot {
                    Some(s) => [lane_x(s), 0.0],
                    None => {
                        waiting += 1;
                        ROPES[(waiting - 1).min(ROPES.len() - 1)]
                    }
                };
                let a = &mut self.anchor[k];
                if jump {
                    *a = target;
                } else {
                    let (dx, dz) = (target[0] - a[0], target[1] - a[1]);
                    let d = (dx * dx + dz * dz).sqrt();
                    let step = (2.6 * dt).min(d);
                    if d > 1e-4 {
                        a[0] += dx / d * step;
                        a[1] += dz / d * step;
                    }
                }
                shown[k] = true;
                match slot {
                    Some(s) => {
                        let sx = a[0] + (x[s] - lane_x(s));
                        spots[k] = Spot { x: sx, z: a[1], yaw: 0.0, flip: s == 1 };
                        rpose[k] = pose[s];
                        rglow[k] = glow[s];
                        rflash[k] = flash[s];
                    }
                    None => {
                        // (at the ropes: facing the two at it, bobbing, now and then a fist up)
                        spots[k] = Spot::facing(a[0], a[1], mid - a[0], -a[1]);
                        let ph = time * 1.3 + k as f32 * 1.9;
                        let mut p = STANCE;
                        p[CROUCH] += 0.06 + 0.05 * (ph * 2.0).sin();
                        p[TWIST] += 0.12 * (ph * 0.7).sin();
                        p[LEAN] += 0.05 * (ph * 1.1).sin();
                        if cheer > 0.4 && (ph * 0.5).sin() > 0.3 {
                            p[SHR] = 2.6;
                            p[ELR] = 0.3;
                        }
                        rpose[k] = p;
                    }
                }
            }
            // (the effects follow the two at it where they really are)
            for s in 0..2 {
                x[s] = spots[lanes[s]].x;
            }
        }

        // the footwork: wherever a fighter moves on their feet, they walk (forwards or back), the
        // cycle running with the distance covered so the feet don't skate; not while knocked
        // back, falling or in the air; a jump in place (the scrubber) resets it
        for k in (0..MAX_FIGHTERS).filter(|&k| shown[k]) {
            let sp = spots[k];
            let w = &mut self.walk[k];
            let (dx, dz) = (sp.x - w.1, sp.z - self.last_z[k]);
            w.1 = sp.x;
            self.last_z[k] = sp.z;
            let d = (dx * dx + dz * dz).sqrt();
            let teleport = d > 0.6;
            let p = &mut rpose[k];
            let on_feet = p[FALL] == 0.0 && p[Y] < 0.05 && p[LEAN] > -0.3 && rflash[k] < 0.05;
            let f = sp.forward();
            if !teleport && on_feet {
                w.0 += (dx * f[0] + dz * f[1]) / STRIDE * PI;
            }
            let speed = if dt > 0.0 && !teleport { d / dt } else { 0.0 };
            let target = if on_feet { (speed / 1.2).min(1.0) } else { 0.0 };
            // (it eases in and out over a few frames)
            w.2 += (target - w.2) * (1.0 - (-dt * 16.0).exp());
            if !on_feet {
                w.2 = w.2.min(0.2);
            }
            let (phase, amount) = (w.0, w.2);
            // (the rig bobs to the draw's time, `time + k × 1.7`: the feet must agree)
            footwork(p, phase, if on_feet { amount } else { 0.0 }, time + k as f32 * 1.7);
        }

        // the camera: low, following the fighters, shaking on hits
        let mid = (x[0] + x[1]) / 2.0;
        let span = (x[1] - x[0]).abs();
        let mut want = (4.6 + span * 1.05).max(if arena { 8.4 } else { 5.8 }) - punch * 1.6;
        if let Some((_, k)) = focus {
            // (in closer; in the ring, not so close the ropes cross the picture)
            want += (if arena { 5.6 } else { 4.4 } - want) * k;
        }
        self.dist += (want - self.dist) * if punch > 0.0 { 0.35 } else { 0.08 };
        let sway = (time * 0.23).sin() * 0.06;
        // (the arena: the whole ring in the picture, from a little above the ropes)
        let mut at_ = [mid * if arena { 0.45 } else { 0.8 } + (time * 90.0).sin() * shake, 1.12 + (time * 77.0).cos() * shake, if arena { -0.4 } else { 0.0 }];
        let mut yaw = self.yaw + sway;
        let mut lift = if arena { 1.25 } else { 0.42 };
        if let Some((wi, k)) = focus {
            // (the final scene: round to the winner's front, low, looking up at them, drifting)
            let front = if wi == 0 { 0.8 } else { -0.8 };
            let drift = (s - 3.8).max(0.0) * 0.035 * if wi == 0 { -1.0 } else { 1.0 };
            at_[0] += (x[wi] - at_[0]) * k;
            at_[1] += (1.2 - at_[1]) * k;
            yaw += (front + drift - yaw) * k;
            lift += (if arena { 0.55 } else { -0.12 } - lift) * k;
            // (the winner on the left third of a wide picture, the stats coming up on the right; on
            // a tall one (a phone held upright) in the middle, the stats below them)
            let side = if asp >= 1.0 { 0.95 } else { 0.0 };
            at_[0] += yaw.cos() * side * k;
            at_[2] -= yaw.sin() * side * k;
        }
        let eye = [at_[0] + yaw.sin() * self.dist, at_[1] + lift, at_[2] + yaw.cos() * self.dist];
        let (view, right, up) = look_at(eye, at_);
        let fov = if asp < 1.0 { 0.9 } else { 0.62 };
        let sc_ = &mut self.scene;
        sc_.vp = mul(&persp(fov, asp, 0.1, 200.0), &view);
        sc_.eye = eye;
        sc_.right = right;
        sc_.up = up;
        sc_.time = time;
        sc_.flash = light;

        // (each human fighter's body, made when their look changes)
        sc_.skins.clear();
        for k in 0..MAX_FIGHTERS {
            let look = &self.looks[k];
            if !shown[k] || look.robot || look.elite {
                sc_.skin_meshes[k] = None;
            } else if sc_.skin_meshes[k].as_ref().map(|m| m.key) != Some(look_key(look)) {
                // (from the cache of bodies made lately, else made now)
                let key = look_key(look);
                let mesh = match self.bodies.iter().find(|m| m.key == key) {
                    Some(m) => m.clone(),
                    None => {
                        let m = std::rc::Rc::new(human_mesh(look));
                        if self.bodies.len() >= 12 {
                            self.bodies.remove(0);
                        }
                        self.bodies.push(m.clone());
                        m
                    }
                };
                sc_.skin_meshes[k] = Some(mesh);
            }
        }
        room(sc_, self.room, time, cheer);
        sc_.env.key_dir[3] = light;
        if let Some((wi, k)) = focus {
            // the winner under a spotlight, the room dimmed round them, confetti coming down
            let dim = 1.0 - 0.5 * k;
            for c in [&mut sc_.env.key, &mut sc_.env.sky, &mut sc_.env.ground] {
                for v in c.iter_mut().take(3) {
                    *v *= dim;
                }
            }
            for l in sc_.env.light_cols.iter_mut() {
                l[3] *= 1.0 - 0.4 * k;
            }
            sc_.env.lights[7] = [x[wi], 3.6, 0.9, 7.0];
            sc_.env.light_cols[7] = [2.2 * k, 2.0 * k, 1.7 * k, 1.0];
            let pool = sc(&rx(&at(x[wi], 0.012, 0.0), -PI / 2.0), 2.4, 2.4, 1.0);
            sc_.put(ADD, QUAD, pool, [1.0, 0.92, 0.75, 0.35 * k], [0.0, DISC, 0.0, 0.0]);
            let fall_t = s - 1.4;
            for i in 0..140 {
                // (each piece's own random numbers: a well-mixed hash of the piece and the number)
                let h = |n: u32| {
                    let mut v = (i as u32).wrapping_mul(0x9E37_79B9) ^ n.wrapping_mul(0x85EB_CA6B);
                    v ^= v >> 16;
                    v = v.wrapping_mul(0x7FEB_352D);
                    v ^= v >> 15;
                    v = v.wrapping_mul(0x846C_A68B);
                    v ^= v >> 16;
                    (v % 10000) as f32 / 10000.0
                };
                let start = h(1) * 3.0;
                let tt = fall_t - start;
                if tt < 0.0 {
                    continue;
                }
                let y = 4.2 - tt * (0.55 + 0.3 * h(2));
                if y < 0.0 {
                    continue;
                }
                let px = x[wi] + (h(3) - 0.5) * 5.0 + (tt * (1.5 + h(4)) + h(5) * 6.0).sin() * 0.25;
                let pz = (h(6) - 0.5) * 3.0 + 0.3;
                let spin = tt * (3.0 + 4.0 * h(7));
                let m = sc(&rx(&ry(&at(px, y, pz), spin * 0.7), spin), 0.05, 0.004, 0.032);
                let col = hsv(h(8), 0.75, 1.0);
                sc_.lit(CUBE, m, col, 0.35, 0.6);
            }
        }
        sc_.env.ground[3] = time;
        for k in (0..MAX_FIGHTERS).filter(|&k| shown[k]) {
            let o = Opts { glow: rglow[k], flash: rflash[k], time: time + k as f32 * 1.7, mirror: false };
            draw_fighter(sc_, k, &spots[k], &rpose[k], &o, &self.looks[k]);
            draw_fighter(sc_, k, &spots[k], &rpose[k], &Opts { mirror: true, ..o }, &self.looks[k]);
        }
        // the cloth and the hair: simulated in the world from the bones as posed, then drawn
        if sc_.bones.len() < BONE_TOTAL {
            sc_.bones.resize(BONE_TOTAL, I4);
        }
        sc_.bones[IDENTITY_BONE] = I4; // (the cloth's vertices are placed already: an identity bone)
        // (the floor's occlusion: eight spheres a fighter for two, four (hips to head) for more)
        let per = if arena { 4 } else { 8 };
        for k in 0..MAX_FIGHTERS {
            if !shown[k] {
                sc_.cloth[k].1.clear();
                continue;
            }
            let look = &self.looks[k];
            if self.cloth[k].key != look_key(look) {
                self.cloth[k] = cloth_for(look);
            }
            let bones = world_bones(&spots[k], &rpose[k], time + k as f32 * 1.7, if look.elite { 1.05 } else { look.height });
            if self.last_dt > 0.0 || !self.cloth[k].fresh {
                self.cloth[k].step(&bones, look, self.last_dt);
            }
            draw_cloth(sc_, k, &self.cloth[k], &spots[k], rglow[k] + rflash[k]);
            let balls = occluders(&bones, if look.elite { 1.05 } else { look.height });
            if (k + 1) * per <= sc_.env.occ.len() {
                sc_.env.occ[k * per..(k + 1) * per].copy_from_slice(&balls[..per]);
            }
        }
        // soft shadows under the fighters
        for k in (0..MAX_FIGHTERS).filter(|&k| shown[k]) {
            let f = rpose[k][FALL].abs();
            let size = 1.0 + f * 0.9;
            // (a fall lies back from the feet: the shadow with it)
            let fw = spots[k].forward();
            let m = sc(&rx(&ry(&at(spots[k].x - fw[0] * f * 0.45, 0.006, spots[k].z - fw[1] * f * 0.45), -fw[1].atan2(fw[0])), -PI / 2.0), size, 0.75, 1.0);
            sc_.put(BLEND, QUAD, m, [0.0, 0.0, 0.0, 0.7 / (1.0 + rpose[k][Y] * 2.0)], [0.0, DISC, 0.0, 0.0]);
        }
        // a super's or a charge's aura: flames rising around the fighter
        if let Some(k) = aura {
            let c = LOOKS[k].accent;
            let strength = glow[k].max(0.15);
            for i in 0..14 {
                let ph = (time * 1.6 + i as f32 * 0.137).fract();
                let a = i as f32 * 2.4;
                let r = 0.35 + 0.1 * (i % 3) as f32;
                let p = [x[k] + a.cos() * r, 0.1 + ph * 2.0 + pose[k][Y], a.sin() * r * 0.6];
                sc_.glow(p, 0.5 * (1.0 - ph) + 0.1, c, 0.35 * strength * (1.0 - ph));
            }
            sc_.glow([x[k], 1.0 + pose[k][Y], 0.0], 2.4, c, 0.18 * strength);
        }
        if let Some((w, from, to, k)) = ghosts {
            // (translucent copies of the fighter along the dash, fading behind)
            for g in 1..5 {
                let f = g as f32 / 5.0;
                let gx = to + (from - to) * f * 0.6 * k;
                for (y, size) in [(1.35, 0.6), (0.9, 0.7), (0.45, 0.55)] {
                    sc_.glow([gx, y + pose[w][Y], 0.0], size, [0.4, 0.85, 1.0], 0.22 * (1.0 - f) * k);
                }
            }
        }
        if let Some((w, t)) = heal_fx {
            for i in 0..12 {
                let ph = (t * 1.4 + i as f32 * 0.083).fract();
                let a = i as f32 * 2.4;
                sc_.glow([x[w] + a.cos() * 0.35, 0.2 + ph * 2.0, a.sin() * 0.25], 0.12 * (1.0 - ph) + 0.04, [0.3, 1.0, 0.45], 0.8 * (1.0 - ph));
            }
            sc_.glow([x[w], 1.1, 0.0], 2.0, [0.3, 1.0, 0.45], 0.2 * bump(t, 0.0, 0.3, 1.0));
        }
        if let Some((ox, oy, size, w, formed)) = orb {
            // the force push's orb: a white-hot core in a shell of the player's colour, sparks
            // circling on two tilted rings, lightning crackling off it; while it forms, sparks
            // drawn in from around; in flight, a trail
            let c = LOOKS[w].accent;
            let core = [c[0] * 0.4 + 1.2, c[1] * 0.4 + 1.2, c[2] * 0.4 + 1.2];
            sc_.put(OPAQUE, SPHERE, sc(&at(ox, oy, 0.0), size * 0.5, size * 0.5, size * 0.5), [core[0], core[1], core[2], 1.0], [0.0, UNLIT, 0.0, 0.0]);
            sc_.put(BLEND, SPHERE, sc(&rx(&ry(&at(ox, oy, 0.0), time * 3.0), time * 2.0), size * 0.85, size * 0.85, size * 0.85), [c[0], c[1], c[2], 0.35], [1.5, LIT, 2.0, 0.0]);
            sc_.glow([ox, oy, 0.1], size * 2.4, c, 0.42);
            sc_.glow([ox, oy, 0.1], size * 4.5, c, 0.12);
            sc_.glow([ox, oy, 0.15], size * 1.1, [1.0, 1.0, 1.0], 0.45);
            for ring in 0..2 {
                let tilt = if ring == 0 { 0.5f32 } else { -0.7 };
                for i in 0..10 {
                    let a = i as f32 / 10.0 * PI * 2.0 + time * if ring == 0 { 9.0 } else { -11.0 };
                    let r = size * 0.8;
                    let (ca, sa) = (a.cos() * r, a.sin() * r);
                    sc_.glow([ox + ca, oy + sa * tilt.cos(), sa * tilt.sin()], 0.07 + size * 0.06, [1.0, 1.0, 1.0], 0.9);
                }
            }
            // (lightning: jagged chains out from the core, new every few frames)
            let flick = (time * 18.0) as u32;
            for arc in 0..4u32 {
                let a0 = hash(flick * 7 + arc) * PI * 2.0;
                let mut p = [ox, oy, 0.0];
                for seg in 1..6 {
                    let f = seg as f32 / 5.0;
                    let jitter = (hash(flick * 31 + arc * 7 + seg) - 0.5) * 0.5;
                    let a = a0 + jitter;
                    let r = size * (0.5 + f * 0.9);
                    let q = [ox + a.cos() * r, oy + a.sin() * r, (hash(flick + arc * 13 + seg) - 0.5) * 0.4];
                    for k in 0..3 {
                        let g = k as f32 / 3.0;
                        sc_.glow([p[0] + (q[0] - p[0]) * g, p[1] + (q[1] - p[1]) * g, p[2] + (q[2] - p[2]) * g], 0.05, [0.85, 0.9, 1.0], 0.9 * (1.0 - f * 0.6));
                    }
                    p = q;
                }
            }
            if formed < 1.0 {
                for i in 0..16 {
                    let ph = (time * 2.2 + i as f32 / 16.0).fract();
                    let a = i as f32 * 2.399;
                    let r = (1.0 - ph) * 1.6;
                    sc_.glow([ox + a.cos() * r, oy + a.sin() * r * 0.7, a.sin() * r * 0.4], 0.08, c, 0.8 * ph);
                }
            } else {
                let back = if w == 0 { -1.0 } else { 1.0 };
                for i in 1..8 {
                    sc_.glow([ox + back * i as f32 * 0.18, oy, 0.0], size * (1.0 - i as f32 * 0.11), c, 0.35 - i as f32 * 0.04);
                }
            }
        }
        if let Some((bx, a, w)) = blast {
            // the blast: a white flash, shockwave rings racing out over the floor, a pillar of
            // light, debris and sparks thrown out and falling
            let c = LOOKS[w].accent;
            let fade = (1.0 - a / 1.1).max(0.0);
            sc_.glow([bx, 1.3, 0.3], 1.5 + a * 9.0, [1.0, 1.0, 1.0], (1.0 - a / 0.22).max(0.0) * 0.75);
            sc_.glow([bx, 1.3, 0.3], 1.0 + a * 5.0, c, fade * 0.4);
            for (k, speed) in [(0, 7.0f32), (1, 4.5)] {
                let r = a * speed;
                let n = 44;
                for i in 0..n {
                    let t = i as f32 / n as f32 * PI * 2.0;
                    sc_.glow([bx + t.cos() * r, 0.08, t.sin() * r * 0.8], 0.2 + a * 0.18, if k == 0 { [1.0, 1.0, 1.0] } else { c }, fade * if k == 0 { 0.4 } else { 0.45 });
                }
            }
            let disc = sc(&rx(&at(bx, 0.03, 0.0), -PI / 2.0), 1.0 + a * 10.0, 0.8 + a * 8.0, 1.0);
            sc_.put(ADD, QUAD, disc, [c[0], c[1], c[2], fade * 0.2], [0.0, DISC, 0.0, 0.0]);
            for i in 0..12 {
                let y = i as f32 * 0.45;
                sc_.glow([bx, y, 0.0], 0.9 * fade + 0.2, c, fade * 0.25 * (1.0 - i as f32 / 12.0));
            }
            for i in 0..18u32 {
                let ang = hash(i + 500) * PI * 2.0;
                let v = 2.5 + hash(i + 501) * 4.0;
                let up = 2.0 + hash(i + 502) * 5.0;
                let px = bx + ang.cos() * v * a;
                let pz = ang.sin() * v * a * 0.7;
                let py = (0.4 + up * a - 4.9 * a * a).max(0.04);
                let m = rz(&rx(&at(px, py, pz), a * 9.0 * hash(i + 503)), a * 7.0);
                let size = 0.05 + hash(i + 504) * 0.09;
                sc_.lit(CUBE, sc(&m, size, size * 0.7, size), [0.3, 0.29, 0.3], 0.0, 0.4);
                if a < 0.5 {
                    sc_.glow([px, py, pz], 0.1, [1.0, 0.8, 0.4], (1.0 - a * 2.0) * 0.9);
                }
            }
        }
        if let (Some((px, py, _w, _p)), 1) = (proj, proj_kind) {
            // a revert: a rewinding ring
            for i in 0..12 {
                let a = i as f32 / 12.0 * PI * 2.0 - time * 14.0;
                sc_.glow([px + a.cos() * 0.0, py + a.sin() * 0.32, a.cos() * 0.32], 0.16, [0.75, 0.6, 1.0], 0.8);
            }
            sc_.glow([px, py, 0.0], 0.9, [0.75, 0.6, 1.0], 0.45);
            proj = None;
        }
        if let Some((px, py, w, p)) = proj {
            let c = LOOKS[w].accent;
            let face = if w == 0 { -1.0 } else { 1.0 };
            for i in 0..10 {
                let b = i as f32 * 0.11;
                sc_.glow([px + face * b, py + (time * 20.0 + i as f32).sin() * 0.03 * i as f32, 0.0], 0.5 - i as f32 * 0.035, c, 0.5 - i as f32 * 0.045);
            }
            sc_.glow([px, py, 0.0], 1.3, c, 0.55);
            sc_.glow([px, py, 0.0], 0.42, [1.0, 1.0, 1.0], 0.95);
            sc_.lit(SPHERE, rx(&ry(&sc(&at(px, py, 0.0), 0.22, 0.22, 0.22), time * 9.0), time * 7.0), [1.0, 1.0, 1.0], 2.5 + p, 0.0);
        }
        if let Some((sx, sy, a, block, seed)) = sparks {
            let c = if block { [0.5, 0.8, 1.0] } else { [1.0, 0.75, 0.3] };
            sc_.glow([sx, sy, 0.2], 0.6 + a * 1.8, c, (1.0 - a) * 0.9);
            sc_.glow([sx, sy, 0.2], 0.35 + a * 0.4, [1.0, 1.0, 1.0], (1.0 - a) * 0.9);
            let n = if block { 10 } else { 18 };
            for i in 0..n {
                let ang = i as f32 / n as f32 * PI * 2.0 + seed;
                let r = 0.1 + a * (0.6 + ((i * 37) % 7) as f32 / 10.0);
                let p = [sx + ang.cos() * r * 0.7, sy + ang.sin() * r - a * a * 0.4, (ang * 3.0).sin() * r * 0.5 + 0.2];
                sc_.glow(p, 0.13 * (1.0 - a) + 0.03, c, 1.0 - a);
            }
        }
        // the damage number: where it is on screen
        if dmg[2] <= 1.0 {
            let (wx, wy) = (dmg[0], 2.25 + dmg[2] * 0.5);
            let m = &sc_.vp;
            let cx = m[0] * wx + m[4] * wy + m[12];
            let cy = m[1] * wx + m[5] * wy + m[13];
            let cw = m[3] * wx + m[7] * wy + m[15];
            dmg[0] = cx / cw;
            dmg[1] = cy / cw;
        }
        sc_.dmg = dmg;
        sc_.finish();
    }
}

fn hash(i: u32) -> f32 {
    let mut h = i.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h % 10_000) as f32 / 10_000.0
}

// ------------------------------------------------------------ the rooms

/// The rooms to fight in, in the order the page lists them.
pub const ROOMS: [&str; 7] = ["Server room", "Basement", "Coffee shop", "Bedroom", "Gaming PC", "Rooftop", "Ring"];
/// The arena's room: a wrestling ring under the lights, a crowd all round.
pub const RING: usize = 6;

fn hsv(h: f32, s: f32, v: f32) -> V3 {
    let h = h.rem_euclid(1.0) * 6.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r + m, g + m, b + m]
}

fn bx(s: &mut Scene, p: V3, d: V3, c: V3, spec: f32) {
    s.lit(CUBE, sc(&at(p[0], p[1], p[2]), d[0], d[1], d[2]), c, 0.0, spec);
}
fn ell(s: &mut Scene, p: V3, d: V3, c: V3, spec: f32) {
    s.lit(SPHERE, sc(&at(p[0], p[1], p[2]), d[0], d[1], d[2]), c, 0.0, spec);
}
/// a cylinder standing up: diameter `w`, height `h`
fn cyl(s: &mut Scene, p: V3, w: f32, h: f32, c: V3, spec: f32) {
    s.lit(CYL, sc(&at(p[0], p[1], p[2]), w, h, w), c, 0.0, spec);
}
/// a cylinder lying along x
fn pipe(s: &mut Scene, p: V3, len: f32, w: f32, c: V3, spec: f32) {
    s.lit(CYL, sc(&rz(&at(p[0], p[1], p[2]), PI / 2.0), w, len, w), c, 0.0, spec);
}
/// something that gives light: unlit, its own colour
fn lamp(s: &mut Scene, mesh: usize, p: V3, d: V3, c: V3) {
    s.put(OPAQUE, mesh, sc(&at(p[0], p[1], p[2]), d[0], d[1], d[2]), [c[0], c[1], c[2], 1.0], [0.0, UNLIT, 0.0, 0.0]);
}
/// a flat panel facing the camera (+z): a screen, a sign, a window
fn panel(s: &mut Scene, p: V3, w: f32, h: f32, c: V3, mode: f32, variant: f32) {
    s.put(OPAQUE, QUAD, sc(&at(p[0], p[1], p[2]), w, h, 1.0), [c[0], c[1], c[2], 1.0], [0.0, mode, 0.0, variant]);
}
/// a patterned surface (mode 5): 0 town windows, 1 brick, 2 wood panelling, 3 plaster, 4 acoustic panels
fn wall(s: &mut Scene, p: V3, d: V3, c: V3, pattern: f32) {
    s.put(OPAQUE, CUBE, sc(&at(p[0], p[1], p[2]), d[0], d[1], d[2]), [c[0], c[1], c[2], 1.0], [0.0, BUILDING, 0.0, pattern]);
}
/// the floor the fighters stand on: 0 boards, 1 stone, 2 raised tiles, 3 concrete, 4 carpet, 5 RGB;
/// below 1 alpha, the fighters' reflections show through
fn floor(s: &mut Scene, variant: f32, c: V3, alpha: f32, spec: f32) {
    let pass = if alpha < 1.0 { BLEND } else { OPAQUE };
    s.put(pass, QUAD, sc(&rx(&at(0.0, 0.0, -1.0), -PI / 2.0), 30.0, 16.0, 1.0), [c[0], c[1], c[2], alpha], [0.0, FLOOR, spec, variant]);
}
/// back wall, side walls and ceiling
fn walls(s: &mut Scene, z: f32, c: V3, pattern: f32, ceiling: V3) {
    wall(s, [0.0, 3.0, z - 0.25], [30.0, 6.0, 0.5], c, pattern);
    for x in [-9.5f32, 9.5] {
        wall(s, [x, 3.0, z + 7.0], [0.5, 6.0, 15.0], c, pattern);
    }
    bx(s, [0.0, 5.8, z + 7.0], [30.0, 0.3, 15.0], ceiling, 0.0);
}
/// a string of little lights from a to b, sagging
fn string_lights(s: &mut Scene, a: V3, b: V3, n: usize, sag: f32, t: f32, colour: impl Fn(usize) -> V3) {
    for i in 0..n {
        let f = i as f32 / (n - 1) as f32;
        let p = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f - (f * PI).sin() * sag, a[2] + (b[2] - a[2]) * f];
        let tw = 0.7 + 0.3 * (t * 3.0 + i as f32 * 1.7).sin();
        s.glow(p, 0.2, colour(i), 0.75 * tw);
    }
}

fn room(s: &mut Scene, id: usize, t: f32, cheer: f32) {
    match id {
        0 => server_room(s, t, cheer),
        1 => basement(s, t, cheer),
        2 => coffee_shop(s, t, cheer),
        3 => bedroom(s, t, cheer),
        4 => gaming_pc(s, t, cheer),
        5 => rooftop(s, t, cheer),
        _ => ring(s, t, cheer),
    }
}

/// The ring: a raised square of canvas, the apron below it, a post at each corner with its
/// padded turnbuckles, three ropes a side (red, white, blue), steps up at a corner; round it the
/// barricade, the floor, the crowd in tiers on its feet when it's loud (camera flashes going off),
/// a lighting rig over the ring, the big screen at the back above the entrance.
fn ring(s: &mut Scene, t: f32, cheer: f32) {
    let mut env = Env::new([0.012, 0.012, 0.02], 34.0, [0.15, 1.0, 0.35], [0.95, 0.92, 0.88], [0.06, 0.06, 0.09], [0.02, 0.02, 0.025]);
    // (the rig's lamps over each corner, and the screen's glow)
    for (x, z) in [(-3.0f32, -3.0f32), (3.0, -3.0), (-3.0, 3.0), (3.0, 3.0)] {
        env.light([x, 5.2, z], 9.0, [1.1, 1.05, 0.95]);
    }
    env.light([0.0, 5.0, -12.0], 12.0, [0.4, 0.5, 1.2]);
    s.env = env;
    const H: f32 = 3.3; // (the posts' distance from the middle: a ring 6.6 across)
    const DROP: f32 = 1.2; // (how far the ring stands above the arena floor)
    // the canvas (its own pattern, the floor's variant 6), the apron down to the floor
    s.put(OPAQUE, QUAD, sc(&rx(&at(0.0, 0.003, 0.0), -PI / 2.0), 2.0 * H + 0.3, 2.0 * H + 0.3, 1.0), [0.82, 0.82, 0.8, 1.0], [0.0, FLOOR, 0.15, 6.0]);
    bx(s, [0.0, -DROP / 2.0, 0.0], [2.0 * H + 0.4, DROP, 2.0 * H + 0.4], [0.025, 0.025, 0.03], 0.3);
    for (sx, sz, w, d) in [(0.0f32, H + 0.2, 2.0 * H + 0.42, 0.02f32), (0.0, -H - 0.2, 2.0 * H + 0.42, 0.02), (H + 0.2, 0.0, 0.02, 2.0 * H + 0.42), (-H - 0.2, 0.0, 0.02, 2.0 * H + 0.42)] {
        bx(s, [sx, -0.12, sz], [w, 0.08, d], [0.1, 0.2, 0.75], 0.5); // (the apron's trim)
    }
    // the posts and their turnbuckles: a red corner, a blue one, two neutral
    let pads = [[0.8, 0.05, 0.04], [0.06, 0.15, 0.8], [0.85, 0.85, 0.85], [0.85, 0.85, 0.85]];
    for (i, (x, z)) in [(-H, H), (H, -H), (-H, -H), (H, H)].into_iter().enumerate() {
        cyl(s, [x, 0.45, z], 0.16, 1.9, [0.55, 0.56, 0.6], 1.3);
        for h in [0.5f32, 0.9, 1.3] {
            s.lit(SPHERE, sc(&at(x - x.signum() * 0.07, h, z - z.signum() * 0.07), 0.2, 0.26, 0.2), pads[i], 0.0, 0.25);
        }
    }
    // the ropes: red at the bottom, white, blue at the top
    let ropes = [(0.5f32, [0.75f32, 0.06, 0.05]), (0.9, [0.9, 0.9, 0.9]), (1.3, [0.08, 0.18, 0.8])];
    for (h, c) in ropes {
        let sag = 0.03 + 0.02 * cheer * (t * 9.0).sin();
        for z in [-H, H] {
            pipe(s, [0.0, h - sag, z], 2.0 * H, 0.045, c, 0.6);
        }
        for x in [-H, H] {
            s.lit(CYL, sc(&rx(&at(x, h - sag, 0.0), PI / 2.0), 0.045, 2.0 * H, 0.045), c, 0.0, 0.6);
        }
    }
    // the steps up, at the near right corner
    for i in 0..3 {
        let fi = i as f32;
        bx(s, [H + 0.75, -DROP + 0.2 + fi * 0.33, H - 0.2 - fi * 0.0], [0.8, 0.4 + fi * 0.0, 0.9 - fi * 0.25], [0.12, 0.12, 0.14], 0.4);
    }
    // the arena floor, the barricade round the ring
    s.put(OPAQUE, QUAD, sc(&rx(&at(0.0, -DROP, -4.0), -PI / 2.0), 60.0, 40.0, 1.0), [0.05, 0.05, 0.06, 1.0], [0.0, FLOOR, 0.3, 3.0]);
    for (sx, sz, w, d) in [(0.0f32, -7.0f32, 15.0, 0.15f32), (-7.5, 0.0, 0.15, 14.0), (7.5, 0.0, 0.15, 14.0)] {
        bx(s, [sx, -DROP + 0.55, sz], [w, 1.1, d], [0.08, 0.08, 0.1], 0.6);
    }
    // the crowd: rows rising away from the ring (behind and to the sides), on their feet when
    // it's loud, now and then a camera flash
    let mut i = 0u32;
    for row in 0..7 {
        let rf = row as f32;
        let (dist, y) = (8.4 + rf * 1.1, -DROP + 0.4 + rf * 0.7);
        bx(s, [0.0, y - 0.45, -dist], [2.0 * dist + 2.0, 0.9, 1.0], [0.04, 0.04, 0.05], 0.1); // (the tier)
        for side in 0..3 {
            let count = if side == 0 { 22 + row * 2 } else { 12 + row };
            for j in 0..count {
                i += 1;
                if hash(i * 7 + 3) < 0.12 {
                    continue; // (an empty seat)
                }
                let f = (j as f32 + 0.5 + (hash(i) - 0.5) * 0.4) / count as f32;
                let (px, pz) = match side {
                    0 => (-dist + f * 2.0 * dist, -dist),
                    1 => (-dist, -dist + f * dist * 1.6),
                    _ => (dist, -dist + f * dist * 1.6),
                };
                let up = cheer * (0.12 + 0.1 * ((t * 7.0 + hash(i + 5) * 20.0).sin().max(0.0)));
                let shirt = hsv(hash(i + 9), 0.35 + 0.4 * hash(i + 11), 0.18 + 0.35 * hash(i + 13));
                bx(s, [px, y + 0.25 + up, pz], [0.38, 0.55, 0.28], shirt, 0.05);
                ell(s, [px, y + 0.65 + up, pz], [0.2, 0.24, 0.2], shade([0.55, 0.4, 0.3], 0.4 + 0.8 * hash(i + 17)), 0.1);
                if hash(i + ((t * 5.0) as u32) * 131) > 0.9985 {
                    s.glow([px, y + 0.75 + up, pz + 0.2], 0.6, [1.0, 1.0, 1.0], 0.9);
                }
            }
        }
    }
    // the lighting rig over the ring: a square truss, its lamps over each corner
    for z in [-3.2f32, 3.2] {
        bx(s, [0.0, 5.6, z], [7.0, 0.25, 0.25], [0.18, 0.18, 0.2], 0.8);
    }
    for x in [-3.2f32, 3.2] {
        bx(s, [x, 5.6, 0.0], [0.25, 0.25, 7.0], [0.18, 0.18, 0.2], 0.8);
    }
    for (x, z) in [(-3.0f32, -3.0f32), (3.0, -3.0), (-3.0, 3.0), (3.0, 3.0)] {
        cyl(s, [x, 5.35, z], 0.32, 0.4, [0.1, 0.1, 0.12], 0.5);
        lamp(s, CYL, [x, 5.14, z], [0.26, 0.02, 0.26], [3.0, 2.9, 2.6]);
        s.glow([x, 5.1, z], 1.2, [1.0, 0.95, 0.85], 0.35);
    }
    // the big screen over the entrance at the back: a ring of branches merging, pulsing
    let screen = [0.0, 8.8, -17.0];
    bx(s, [screen[0], screen[1], screen[2] - 0.2], [9.4, 4.4, 0.3], [0.05, 0.05, 0.06], 0.4);
    panel(s, [screen[0], screen[1], screen[2] - 0.03], 9.0, 4.0, [0.04, 0.06, 0.16], UNLIT, 0.0);
    for b in 0..6 {
        let a = b as f32 / 6.0 * 2.0 * PI + t * 0.4;
        let p = [screen[0] + a.cos() * 1.3, screen[1] + a.sin() * 1.3, screen[2] + 0.05];
        s.glow(p, 0.7, hsv(b as f32 / 6.0, 0.7, 1.0), 0.6 + 0.3 * (t * 3.0 + b as f32).sin());
    }
    s.glow([screen[0], screen[1], screen[2] + 0.06], 1.4 + cheer * 0.6, [1.0, 0.85, 0.4], 0.8);
    // the entrance ramp, down to the ring
    bx(s, [0.0, -DROP + 0.25, -11.5], [2.4, 0.5, 6.0], [0.06, 0.06, 0.08], 0.5);
}

/// Server room: racks of blinking lights (they panic on the big hits), cold strip lights, a red
/// alarm beacon, cables everywhere, and a desk fan doing the cooling.
fn server_room(s: &mut Scene, t: f32, cheer: f32) {
    let mut env = Env::new([0.006, 0.016, 0.024], 26.0, [0.3, 1.0, 0.6], [0.22, 0.4, 0.62], [0.05, 0.085, 0.12], [0.012, 0.018, 0.025]);
    env.light([-3.0, 4.6, 0.5], 8.0, [0.45, 0.75, 1.0]);
    env.light([3.0, 4.6, 0.5], 8.0, [0.45, 0.75, 1.0]);
    let beacon = (t * 5.0).sin() * 0.5 + 0.5;
    env.light([7.2, 3.6, -3.0], 9.0, shade([1.0, 0.08, 0.05], 0.4 + 1.6 * beacon * (0.3 + cheer)));
    s.env = env;
    floor(s, 2.0, [0.1, 0.12, 0.14], 0.86, 0.9);
    walls(s, -6.5, [0.03, 0.04, 0.05], 4.0, [0.03, 0.035, 0.04]);
    for x in [-3.0f32, 3.0] {
        lamp(s, CUBE, [x, 5.62, 0.0], [0.25, 0.05, 9.0], [0.75, 0.9, 1.0]);
    }
    // the racks, each with its door and its lights
    for i in 0..16u32 {
        let x = -9.0 + i as f32 * 1.2;
        bx(s, [x, 1.3, -4.4], [1.05, 2.6, 1.1], [0.012, 0.014, 0.017], 0.7);
        bx(s, [x, 1.3, -3.84], [0.9, 2.4, 0.03], [0.035, 0.042, 0.05], 0.4);
        for r in 0..13u32 {
            // (a row of vents between the units)
            bx(s, [x, 0.25 + r as f32 * 0.18, -3.82], [0.8, 0.012, 0.01], [0.01, 0.01, 0.012], 0.0);
            for c in 0..3u32 {
                let k = i * 100 + r * 3 + c;
                let rate = 1.0 + hash(k) * 6.0;
                let on = hash(k + (t * rate) as u32 * 7919) > 0.35;
                if !on {
                    continue;
                }
                let panic = cheer > 0.3 && hash(k + 77) < cheer * 0.8;
                let col = if panic { [1.0, 0.1, 0.05] } else { [[0.2, 1.0, 0.35], [1.0, 0.65, 0.1], [0.25, 0.55, 1.0]][(hash(k + 5) * 3.0) as usize % 3] };
                s.glow([x - 0.3 + c as f32 * 0.09, 0.32 + r as f32 * 0.18, -3.78], 0.07, col, 0.95);
            }
        }
    }
    // a "do not unplug" sign on one rack
    panel(s, [-0.6, 1.9, -3.8], 0.5, 0.3, [0.9, 0.85, 0.2], UNLIT, 0.0);
    panel(s, [-0.6, 1.9, -3.79], 0.4, 0.06, [0.6, 0.05, 0.02], UNLIT, 0.0);
    // cable trays and cables, some hanging down into the racks
    bx(s, [0.0, 3.3, -3.6], [26.0, 0.05, 0.7], [0.14, 0.15, 0.17], 0.8);
    for (j, c) in [[0.9, 0.7, 0.05], [0.1, 0.3, 0.9], [0.8, 0.1, 0.1], [0.9, 0.9, 0.9]].iter().enumerate() {
        pipe(s, [0.0, 3.36, -3.85 + j as f32 * 0.15], 26.0, 0.06, *c, 0.4);
    }
    for i in 0..16u32 {
        if hash(i + 33) > 0.5 {
            let x = -9.0 + i as f32 * 1.2 + 0.3;
            cyl(s, [x, 2.95, -3.7], 0.05, 0.7, [[0.9, 0.7, 0.05], [0.1, 0.3, 0.9]][(i % 2) as usize], 0.4);
        }
    }
    // the alarm beacon
    cyl(s, [7.2, 3.6, -3.4], 0.25, 0.3, shade([1.0, 0.1, 0.05], 0.3 + beacon), 0.0);
    s.glow([7.2, 3.6, -3.2], 1.8, [1.0, 0.1, 0.05], 0.35 * beacon);
    // the cooling solution: a desk fan on the floor, pointed at the racks
    let fx = -6.2;
    cyl(s, [fx, 0.03, -2.2], 0.5, 0.06, [0.85, 0.85, 0.8], 0.6);
    cyl(s, [fx, 0.45, -2.2], 0.05, 0.8, [0.85, 0.85, 0.8], 0.6);
    let head = rx(&at(fx, 0.9, -2.25), PI / 2.0);
    s.lit(CYL, sc(&head, 0.62, 0.12, 0.62), [0.85, 0.85, 0.8], 0.0, 0.6);
    for b in 0..3 {
        let m = ry(&at(fx, 0.9, -2.32), 0.0);
        let m = rz(&m, t * 25.0 + b as f32 * 2.094);
        s.lit(CUBE, sc(&tr(&m, 0.0, 0.14, 0.0), 0.1, 0.26, 0.01), [0.6, 0.75, 0.9], 0.0, 0.5);
    }
}

/// Basement: concrete, brick, a bare bulb swinging on its cord, pipes, the boiler, boxes of old
/// backups, and the CRT that still runs production.
fn basement(s: &mut Scene, t: f32, cheer: f32) {
    let swing = (t * 0.9).sin() * (0.18 + cheer * 0.25);
    let bulb = [swing.sin() * 1.3, 4.6 - swing.cos() * 1.3, 0.3];
    let flick = if hash((t * 9.0) as u32) > 0.96 { 0.4 } else { 1.0 };
    let mut env = Env::new([0.016, 0.011, 0.007], 20.0, [-0.6, 0.8, 0.4], [0.1, 0.13, 0.2], [0.05, 0.04, 0.03], [0.02, 0.014, 0.01]);
    env.light(bulb, 10.0, shade([1.0, 0.6, 0.28], 1.9 * flick));
    env.light([3.2, 1.2, -3.6], 3.5, [0.15, 0.8, 0.25]);
    env.light([-6.0, 0.3, -3.5], 2.5, [0.2, 0.4, 1.0]);
    s.env = env;
    floor(s, 3.0, [0.13, 0.12, 0.11], 0.94, 0.35);
    walls(s, -5.0, [0.3, 0.12, 0.07], 1.0, [0.08, 0.06, 0.04]);
    // joists
    for i in 0..14 {
        bx(s, [-9.0 + i as f32 * 1.4, 5.5, 2.0], [0.18, 0.3, 15.0], [0.22, 0.14, 0.08], 0.1);
    }
    // the bulb on its cord
    let m = rz(&at(0.0, 4.6, 0.3), swing);
    s.lit(CYL, sc(&tr(&m, 0.0, -0.6, 0.0), 0.02, 1.2, 0.02), [0.02, 0.02, 0.02], 0.0, 0.0);
    lamp(s, SPHERE, bulb, [0.16, 0.2, 0.16], shade([1.0, 0.8, 0.5], 2.0 * flick));
    s.glow(bulb, 1.4, [1.0, 0.6, 0.3], 0.5 * flick);
    // pipes along the wall
    pipe(s, [0.0, 4.4, -4.55], 30.0, 0.16, [0.55, 0.28, 0.14], 1.2);
    pipe(s, [0.0, 4.1, -4.6], 30.0, 0.22, [0.3, 0.3, 0.32], 0.6);
    cyl(s, [-6.0, 2.9, -4.4], 0.16, 2.6, [0.55, 0.28, 0.14], 1.2);
    // the boiler, its pilot light
    cyl(s, [-6.0, 1.2, -3.9], 1.2, 2.4, [0.32, 0.3, 0.28], 0.8);
    cyl(s, [-6.0, 2.45, -3.9], 1.25, 0.1, [0.2, 0.2, 0.2], 0.6);
    s.glow([-6.0, 0.35, -3.25], 0.3 + (t * 13.0).sin().abs() * 0.08, [0.3, 0.5, 1.0], 0.9);
    // shelves of old backups
    for x in [-3.9f32, -2.1] {
        bx(s, [x, 1.4, -4.5], [0.06, 2.8, 0.5], [0.3, 0.3, 0.32], 0.5);
    }
    for (r, y) in [0.3f32, 1.1, 1.9, 2.7].into_iter().enumerate() {
        bx(s, [-3.0, y, -4.5], [1.9, 0.04, 0.55], [0.3, 0.3, 0.32], 0.5);
        for b in 0..3 {
            if hash((r * 3 + b) as u32 + 10) < 0.8 {
                let h = 0.4 + hash((r * 3 + b) as u32 + 20) * 0.25;
                let bxp = [-3.6 + b as f32 * 0.6, y + h / 2.0 + 0.02, -4.45];
                bx(s, bxp, [0.52, h, 0.45], [0.36, 0.22, 0.1], 0.0);
                panel(s, [bxp[0], bxp[1], -4.22], 0.3, 0.07, [0.7, 0.68, 0.6], LIT, 0.0);
            }
        }
    }
    // the washing machine, mid-spin
    bx(s, [6.2, 0.5, -4.3], [0.95, 1.0, 0.9], [0.55, 0.55, 0.52], 0.7);
    s.lit(SPHERE, sc(&rz(&at(6.2, 0.55, -3.85), t * 6.0), 0.55, 0.55, 0.08), [0.08, 0.1, 0.13], 0.0, 1.5);
    // the CRT on an old desk, still serving production
    bx(s, [3.2, 0.75, -4.2], [1.6, 0.08, 0.8], [0.25, 0.16, 0.09], 0.2);
    for x in [2.5f32, 3.9] {
        bx(s, [x, 0.36, -4.2], [0.08, 0.72, 0.7], [0.2, 0.13, 0.07], 0.1);
    }
    bx(s, [3.2, 1.12, -4.3], [0.62, 0.52, 0.6], [0.45, 0.4, 0.3], 0.3);
    let glow = 0.75 + 0.1 * (t * 50.0).sin();
    panel(s, [3.2, 1.14, -3.995], 0.46, 0.34, shade([0.05, 0.35, 0.1], glow), UNLIT, 0.0);
    for l in 0..6u32 {
        let w = 0.1 + hash(l + (t * 1.5) as u32 * 13) * 0.25;
        panel(s, [3.0 + w / 2.0, 1.25 - l as f32 * 0.045, -3.99], w, 0.02, [0.3, 1.0, 0.4], UNLIT, 0.0);
    }
    s.glow([3.2, 1.14, -3.9], 1.0, [0.2, 1.0, 0.3], 0.25);
    // a small window up high, moonlight through it
    panel(s, [-0.5, 3.6, -4.96], 1.6, 0.6, [1.0, 1.0, 1.0], SKY, 1.0);
    bx(s, [-0.5, 3.6, -4.97], [1.7, 0.05, 0.06], [0.2, 0.2, 0.2], 0.2);
}

/// Coffee shop: everyone on a laptop, pendant lamps, the espresso machine, the chalkboard menu
/// and the city at night through the windows.
fn coffee_shop(s: &mut Scene, t: f32, cheer: f32) {
    let mut env = Env::new([0.045, 0.03, 0.02], 30.0, [-0.5, 0.7, 0.6], [0.75, 0.58, 0.42], [0.2, 0.15, 0.1], [0.07, 0.045, 0.025]);
    for &(x, z) in &[(-5.0f32, -2.4f32), (-2.4, -3.6), (4.6, -3.0), (6.8, -3.0)] {
        env.light([x, 2.9, z + 0.3], 5.5, [1.2, 0.8, 0.45]);
    }
    s.env = env;
    floor(s, 0.0, [0.3, 0.18, 0.09], 0.88, 0.7);
    walls(s, -5.0, [0.5, 0.4, 0.3], 3.0, [0.2, 0.14, 0.09]);
    wall(s, [0.0, 0.6, -4.95], [30.0, 1.2, 0.12], [0.22, 0.11, 0.05], 2.0);
    // windows onto the city
    for wx in [-5.2f32, -1.2] {
        panel(s, [wx, 2.7, -4.97], 2.8, 2.2, [1.0, 1.0, 1.0], SKY, 1.0);
        for b in 0..6u32 {
            let bw = 0.3 + hash(b + wx as u32 * 7 + 40) * 0.3;
            let bh = 0.4 + hash(b + wx as u32 * 7) * 1.1;
            let bxx = wx - 1.2 + b as f32 * 0.47;
            panel(s, [bxx, 1.6 + bh / 2.0, -4.965], bw, bh, [0.015, 0.012, 0.03], UNLIT, 0.0);
            for wdot in 0..4u32 {
                if hash(b * 11 + wdot + wx as u32) > 0.45 {
                    panel(s, [bxx - 0.08 + (wdot % 2) as f32 * 0.16, 1.75 + (wdot / 2) as f32 * 0.3, -4.96], 0.06, 0.08, [1.0, 0.75, 0.35], UNLIT, 0.0);
                }
            }
        }
        bx(s, [wx, 3.82, -4.92], [2.95, 0.1, 0.1], [0.12, 0.06, 0.03], 0.3);
        bx(s, [wx, 1.58, -4.92], [2.95, 0.1, 0.16], [0.12, 0.06, 0.03], 0.3);
        bx(s, [wx, 2.7, -4.92], [0.08, 2.3, 0.1], [0.12, 0.06, 0.03], 0.3);
        bx(s, [wx - 1.45, 2.7, -4.92], [0.1, 2.3, 0.1], [0.12, 0.06, 0.03], 0.3);
        bx(s, [wx + 1.45, 2.7, -4.92], [0.1, 2.3, 0.1], [0.12, 0.06, 0.03], 0.3);
    }
    // the chalkboard menu
    bx(s, [2.6, 3.0, -4.95], [2.2, 1.4, 0.05], [0.12, 0.06, 0.03], 0.2);
    panel(s, [2.6, 3.0, -4.92], 2.0, 1.2, [0.025, 0.035, 0.03], LIT, 0.0);
    for l in 0..7u32 {
        let w = 0.5 + hash(l + 300) * 0.9;
        panel(s, [1.75 + w / 2.0, 3.45 - l as f32 * 0.14, -4.915], w, 0.03, [0.55, 0.55, 0.5], UNLIT, 0.0);
        panel(s, [3.4, 3.45 - l as f32 * 0.14, -4.915], 0.18, 0.03, [0.7, 0.6, 0.3], UNLIT, 0.0);
    }
    // the counter: wood, marble, the espresso machine steaming
    bx(s, [5.6, 0.55, -3.0], [5.0, 1.1, 0.8], [0.22, 0.1, 0.05], 0.3);
    bx(s, [5.6, 1.13, -3.0], [5.2, 0.06, 0.9], [0.7, 0.68, 0.65], 1.2);
    bx(s, [6.3, 1.48, -3.1], [0.8, 0.65, 0.5], [0.55, 0.55, 0.58], 1.6);
    bx(s, [6.3, 1.85, -3.1], [0.7, 0.08, 0.45], [0.15, 0.15, 0.16], 1.0);
    s.glow([6.05, 1.6, -2.84], 0.12, [1.0, 0.15, 0.05], 0.9);
    for i in 0..6 {
        let ph = (t * 0.4 + i as f32 / 6.0).fract();
        s.glow([6.35 + (ph * 9.0 + i as f32).sin() * 0.06, 1.3 + ph * 1.3, -2.75], 0.25 + ph * 0.4, [0.8, 0.8, 0.8], 0.12 * (1.0 - ph));
    }
    for i in 0..4 {
        cyl(s, [4.6, 1.22 + i as f32 * 0.09, -3.0], 0.16, 0.09, [0.85, 0.83, 0.8], 0.6);
    }
    // the pastry case
    s.put(BLEND, CUBE, sc(&at(4.0, 1.4, -3.0), 1.0, 0.5, 0.6), [0.6, 0.7, 0.75, 0.18], [0.0, LIT, 1.5, 0.0]);
    for i in 0..4 {
        ell(s, [3.7 + i as f32 * 0.2, 1.24, -3.0], [0.15, 0.08, 0.15], [0.7, 0.4, 0.15], 0.5);
    }
    // tables, laptops, people typing
    for (k, &(x, z)) in [(-5.0f32, -2.4f32), (-2.4, -3.6), (-7.2, -3.7)].iter().enumerate() {
        cyl(s, [x, 0.37, z], 0.08, 0.74, [0.1, 0.1, 0.1], 0.6);
        cyl(s, [x, 0.02, z], 0.5, 0.04, [0.1, 0.1, 0.1], 0.6);
        cyl(s, [x, 0.76, z], 0.95, 0.04, [0.3, 0.17, 0.08], 0.8);
        bx(s, [x, 0.795, z + 0.05], [0.36, 0.02, 0.25], [0.6, 0.6, 0.63], 1.2);
        let lid = rx(&at(x, 0.8, z + 0.18), 0.25);
        s.lit(CUBE, sc(&tr(&lid, 0.0, 0.12, 0.0), 0.36, 0.24, 0.015), [0.6, 0.6, 0.63], 0.0, 1.2);
        // (the glowing logo on the lid, facing us)
        s.glow([x, 0.95, z + 0.24], 0.12, [1.0, 1.0, 1.0], 0.8);
        // the customer behind it
        let pz = z - 0.55;
        let hop = cheer * 0.1 * ((t * 10.0 + k as f32).sin() * 0.5 + 0.5);
        bx(s, [x, 0.45, pz - 0.05], [0.45, 0.06, 0.45], [0.15, 0.08, 0.04], 0.2);
        let c = [[0.35, 0.1, 0.1], [0.1, 0.2, 0.3], [0.2, 0.25, 0.12]][k];
        ell(s, [x, 0.85 + hop, pz], [0.42, 0.62, 0.3], c, 0.1);
        ell(s, [x, 1.28 + hop, pz + 0.04], [0.2, 0.24, 0.2], [0.5, 0.33, 0.22], 0.2);
        let typing = (t * 18.0 + k as f32).sin() * 0.02;
        for side in [-0.14f32, 0.14] {
            ell(s, [x + side, 0.84 + typing * side.signum(), z - 0.2], [0.09, 0.09, 0.4], c, 0.1);
        }
    }
    // pendant lamps
    for &(x, z) in &[(-5.0f32, -2.4f32), (-2.4, -3.6), (4.6, -3.0), (6.8, -3.0)] {
        cyl(s, [x, 4.5, z], 0.02, 2.4, [0.02, 0.02, 0.02], 0.0);
        cyl(s, [x, 3.15, z], 0.5, 0.3, [0.05, 0.2, 0.12], 0.8);
        lamp(s, SPHERE, [x, 2.98, z], [0.16, 0.12, 0.16], [2.0, 1.5, 0.9]);
        s.glow([x, 2.9, z + 0.2], 1.6, [1.0, 0.65, 0.3], 0.25);
    }
    // a plant
    cyl(s, [8.2, 0.35, -4.2], 0.6, 0.7, [0.5, 0.25, 0.15], 0.3);
    for i in 0..9u32 {
        let a = i as f32 * 2.4;
        ell(s, [8.2 + a.cos() * 0.3, 1.0 + hash(i + 70) * 0.8, -4.2 + a.sin() * 0.25], [0.35, 0.5, 0.35], [0.05, 0.2, 0.06], 0.3);
    }
}

/// Bedroom, 3 a.m.: the bed, the desk with two monitors of code, energy drinks and a pizza box,
/// fairy lights, a lava lamp, and the moon through the window.
fn bedroom(s: &mut Scene, t: f32, cheer: f32) {
    let mut env = Env::new([0.012, 0.01, 0.022], 24.0, [0.4, 0.7, 0.6], [0.2, 0.24, 0.48], [0.08, 0.07, 0.14], [0.035, 0.022, 0.035]);
    env.light([5.6, 1.7, -3.5], 5.0, [1.6, 1.0, 0.5]);
    env.light([4.0, 1.4, -3.4], 4.5, shade([0.3, 0.5, 1.0], 1.0 + cheer));
    env.light([0.0, 3.8, -4.2], 7.0, [0.7, 0.45, 0.25]);
    env.light([-7.6, 1.1, -3.8], 3.5, [0.9, 0.2, 0.7]);
    s.env = env;
    floor(s, 4.0, [0.2, 0.085, 0.13], 1.0, 0.0);
    walls(s, -5.0, [0.17, 0.14, 0.23], 3.0, [0.1, 0.09, 0.14]);
    // the window, the moon, curtains
    panel(s, [-1.4, 2.8, -4.96], 2.2, 1.7, [1.0, 1.0, 1.0], SKY, 2.0);
    bx(s, [-1.4, 2.8, -4.95], [2.3, 0.06, 0.06], [0.8, 0.8, 0.85], 0.3);
    bx(s, [-1.4, 2.8, -4.95], [0.06, 1.8, 0.06], [0.8, 0.8, 0.85], 0.3);
    for x in [-2.8f32, 0.0] {
        ell(s, [x, 2.6, -4.8], [0.55, 3.2, 0.2], [0.25, 0.08, 0.3], 0.1);
    }
    // posters
    panel(s, [2.2, 3.1, -4.97], 1.0, 1.4, [0.9, 0.3, 0.15], LIT, 0.0);
    panel(s, [2.2, 3.25, -4.965], 0.6, 0.6, [0.95, 0.8, 0.2], LIT, 0.0);
    panel(s, [-6.6, 3.2, -4.97], 1.3, 0.9, [0.1, 0.5, 0.6], LIT, 0.0);
    panel(s, [-6.6, 3.2, -4.965], 0.9, 0.12, [0.95, 0.95, 0.95], UNLIT, 0.0);
    // the bed
    bx(s, [-5.2, 0.2, -3.5], [3.0, 0.4, 1.9], [0.18, 0.1, 0.06], 0.3);
    bx(s, [-6.75, 0.7, -3.5], [0.12, 1.2, 1.9], [0.18, 0.1, 0.06], 0.3);
    bx(s, [-5.2, 0.52, -3.5], [2.9, 0.25, 1.8], [0.75, 0.72, 0.7], 0.1);
    ell(s, [-4.7, 0.7, -3.45], [2.3, 0.4, 1.95], [0.08, 0.3, 0.35], 0.1);
    ell(s, [-6.25, 0.8, -3.5], [0.5, 0.25, 1.1], [0.8, 0.8, 0.82], 0.1);
    // (a laptop left open on the bed)
    bx(s, [-4.6, 0.92, -3.3], [0.36, 0.02, 0.25], [0.15, 0.15, 0.17], 0.8);
    panel(s, [-4.6, 1.05, -3.42], 0.34, 0.22, [0.2, 0.3, 0.6], UNLIT, 0.0);
    // clothes on the floor
    for i in 0..5u32 {
        ell(s, [-2.8 + hash(i) * 1.5, 0.06, -2.6 - hash(i + 9) * 1.2], [0.6, 0.12, 0.45], [[0.3, 0.05, 0.05], [0.1, 0.1, 0.12], [0.5, 0.5, 0.2]][(i % 3) as usize], 0.0);
    }
    // the desk, two monitors of code, keyboard, chair
    bx(s, [4.6, 0.75, -4.0], [2.8, 0.06, 0.9], [0.12, 0.12, 0.13], 0.6);
    for x in [3.3f32, 5.9] {
        bx(s, [x, 0.37, -4.0], [0.06, 0.74, 0.8], [0.12, 0.12, 0.13], 0.4);
    }
    for (mx, yaw) in [(4.0f32, 0.12f32), (5.25, -0.2)] {
        let m = ry(&at(mx, 1.38, -4.25), yaw);
        s.lit(CUBE, sc(&m, 1.1, 0.65, 0.05), [0.02, 0.02, 0.02], 0.0, 0.8);
        s.put(OPAQUE, QUAD, sc(&tr(&m, 0.0, 0.0, 0.03), 1.0, 0.56, 1.0), [0.03, 0.04, 0.1, 1.0], [0.0, UNLIT, 0.0, 0.0]);
        let scroll = (t * 2.0) as u32;
        for l in 0..10u32 {
            let k = l + scroll + (mx as u32) * 50;
            let indent = (hash(k + 1) * 3.0).floor() * 0.06;
            let w = 0.1 + hash(k) * 0.4;
            let c = [[0.8, 0.4, 0.9], [0.4, 0.8, 1.0], [0.9, 0.8, 0.4], [0.6, 0.9, 0.5]][(hash(k + 2) * 4.0) as usize % 4];
            s.put(OPAQUE, QUAD, sc(&tr(&m, -0.43 + indent + w / 2.0, 0.23 - l as f32 * 0.05, 0.035), w, 0.022, 1.0), [c[0], c[1], c[2], 1.0], [0.0, UNLIT, 0.0, 0.0]);
        }
        s.lit(CUBE, sc(&tr(&m, 0.0, -0.45, 0.0), 0.08, 0.3, 0.08), [0.02, 0.02, 0.02], 0.0, 0.5);
    }
    s.glow([4.6, 1.4, -3.9], 2.5, [0.3, 0.45, 1.0], 0.12 + cheer * 0.1);
    bx(s, [4.6, 0.8, -3.75], [0.9, 0.03, 0.28], [0.05, 0.05, 0.06], 0.4);
    bx(s, [4.6, 0.5, -2.9], [0.6, 0.08, 0.6], [0.1, 0.1, 0.12], 0.3);
    bx(s, [4.6, 0.95, -2.62], [0.6, 0.85, 0.08], [0.1, 0.1, 0.12], 0.3);
    // the desk lamp
    cyl(s, [5.7, 0.8, -4.2], 0.3, 0.04, [0.1, 0.1, 0.1], 0.6);
    let arm = rz(&at(5.7, 0.8, -4.2), 0.35);
    s.lit(CYL, sc(&tr(&arm, 0.0, 0.4, 0.0), 0.04, 0.8, 0.04), [0.1, 0.1, 0.1], 0.0, 0.6);
    lamp(s, SPHERE, [5.56, 1.55, -4.0], [0.22, 0.12, 0.22], [2.0, 1.3, 0.7]);
    s.glow([5.56, 1.5, -3.95], 1.6, [1.0, 0.6, 0.3], 0.3);
    // energy drinks, the pizza box
    for i in 0..5u32 {
        let (x, y, z) = if i < 3 { (3.5 + i as f32 * 0.18, 0.86, -3.7) } else { (2.6 + i as f32 * 0.3, 0.08, -3.3) };
        cyl(s, [x, y, z], 0.1, 0.17, [0.1, 0.6, 0.15], 1.0);
    }
    bx(s, [1.4, 0.04, -2.5], [0.7, 0.06, 0.7], [0.6, 0.45, 0.25], 0.0);
    // fairy lights along the wall
    string_lights(s, [-8.5, 4.6, -4.7], [8.5, 4.6, -4.7], 40, 0.5, t, |_| [1.0, 0.7, 0.35]);
    // the lava lamp
    cyl(s, [-7.6, 0.2, -4.2], 0.32, 0.4, [0.5, 0.5, 0.55], 1.2);
    s.put(BLEND, SPHERE, sc(&at(-7.6, 0.85, -4.2), 0.3, 0.9, 0.3), [0.9, 0.2, 0.6, 0.35], [0.4, LIT, 1.5, 0.0]);
    for i in 0..3 {
        let y = 0.6 + ((t * 0.3 + i as f32 * 0.33).fract() * 0.5);
        lamp(s, SPHERE, [-7.6, y, -4.2], [0.1, 0.13, 0.1], [1.4, 0.4, 0.3]);
    }
    s.glow([-7.6, 0.85, -4.0], 1.4, [0.9, 0.2, 0.7], 0.3);
}

/// Gaming PC: RGB on everything (more on the big hits), a tower with a glass side and spinning
/// fans, an ultrawide monitor, and a gaming chair.
fn gaming_pc(s: &mut Scene, t: f32, cheer: f32) {
    let boost = 1.0 + cheer * 1.5;
    let mut env = Env::new([0.008, 0.004, 0.016], 24.0, [0.3, 0.8, 0.6], [0.1, 0.08, 0.16], [0.04, 0.03, 0.07], [0.02, 0.01, 0.03]);
    for (i, p) in [[-6.5f32, 2.0, -3.0], [6.5, 2.0, -3.0], [-3.0, 4.2, 0.5], [3.0, 4.2, 0.5]].iter().enumerate() {
        env.light(*p, 7.5, shade(hsv(t * 0.12 + i as f32 * 0.25, 0.9, 1.0), 1.3 * boost));
    }
    env.light([-4.8, 1.4, -3.4], 3.0, shade(hsv(t * 0.2, 0.8, 1.0), 1.2 * boost));
    s.env = env;
    floor(s, 5.0, [0.015, 0.015, 0.02], 0.72, 1.4);
    walls(s, -5.0, [0.03, 0.025, 0.045], 4.0, [0.02, 0.02, 0.03]);
    // LED strips: along the floor and the ceiling, rainbow, running
    for (y, z) in [(0.05f32, -4.7f32), (5.55, -4.7)] {
        for i in 0..60 {
            let x = -15.0 + i as f32 * 0.5;
            s.glow([x, y, z], 0.45, hsv(i as f32 / 30.0 - t * 0.3 * boost, 0.9, 1.0), 0.45 * boost.min(1.6));
        }
    }
    // the tower: black case, glass side, fans, the GPU, RAM
    let (cx, cy, cz) = (-4.8f32, 1.45f32, -3.9f32);
    // (the case: back, top, bottom and ends; open at the front, where the glass is)
    let shell = [0.015, 0.015, 0.018];
    bx(s, [cx, cy, cz - 0.6], [2.6, 2.8, 0.1], [0.04, 0.04, 0.05], 0.3);
    bx(s, [cx, cy + 1.36, cz], [2.6, 0.08, 1.3], shell, 1.2);
    bx(s, [cx, cy - 1.36, cz], [2.6, 0.08, 1.3], shell, 1.2);
    bx(s, [cx - 1.26, cy, cz], [0.08, 2.8, 1.3], shell, 1.2);
    bx(s, [cx + 1.26, cy, cz], [0.08, 2.8, 1.3], shell, 1.2);
    bx(s, [cx - 0.2, cy - 0.95, cz - 0.1], [2.4, 0.7, 1.0], [0.03, 0.03, 0.035], 0.5); // (the PSU shroud)
    for (j, fy) in [0.55f32, 1.45, 2.35].into_iter().enumerate() {
        let fx = cx + 0.85;
        cyl(s, [fx, fy, cz + 0.62], 0.22, 0.04, [0.05, 0.05, 0.05], 0.5);
        for i in 0..14 {
            let a = i as f32 / 14.0 * PI * 2.0 + t * 3.0;
            s.glow([fx + a.cos() * 0.33, fy + a.sin() * 0.33, cz + 0.62], 0.16, hsv(i as f32 / 14.0 + t * 0.4 + j as f32 * 0.1, 0.9, 1.0), 0.8 * boost.min(1.6));
        }
        for b in 0..5 {
            let m = rz(&at(fx, fy, cz + 0.6), t * 20.0 + b as f32 * 1.2566);
            s.lit(CUBE, sc(&tr(&m, 0.0, 0.15, 0.0), 0.1, 0.25, 0.01), [0.08, 0.08, 0.1], 0.3, 0.4);
        }
    }
    bx(s, [cx - 0.35, 1.2, cz + 0.62], [1.4, 0.25, 0.12], [0.08, 0.08, 0.09], 1.0);
    lamp(s, CUBE, [cx - 0.35, 1.33, cz + 0.69], [1.3, 0.025, 0.02], hsv(t * 0.3, 0.9, 1.2));
    for i in 0..4 {
        lamp(s, CUBE, [cx - 0.2 + i as f32 * 0.08, 2.2, cz + 0.62], [0.035, 0.5, 0.04], hsv(t * 0.5 + i as f32 * 0.1, 0.9, 1.2));
    }
    cyl(s, [cx - 0.7, 2.2, cz + 0.65], 0.35, 0.06, [0.05, 0.05, 0.05], 1.0);
    s.glow([cx - 0.7, 2.2, cz + 0.7], 0.35, hsv(t * 0.25 + 0.5, 0.9, 1.0), 0.9);
    // (the glass)
    s.put(BLEND, QUAD, sc(&at(cx, cy, cz + 0.66), 2.5, 2.7, 1.0), [0.15, 0.15, 0.22, 0.22], [0.0, LIT, 2.0, 0.0]);
    // the desk, the ultrawide, the keyboard
    bx(s, [4.5, 0.75, -3.6], [3.4, 0.08, 1.0], [0.02, 0.02, 0.025], 1.0);
    for x in [3.0f32, 6.0] {
        bx(s, [x, 0.37, -3.6], [0.1, 0.74, 0.9], [0.02, 0.02, 0.025], 0.6);
    }
    for i in 0..14 {
        s.glow([3.0 + i as f32 * 0.23, 0.7, -3.08], 0.3, hsv(i as f32 / 14.0 - t * 0.4, 0.9, 1.0), 0.5);
    }
    bx(s, [4.5, 1.55, -3.95], [2.7, 0.85, 0.06], [0.01, 0.01, 0.012], 1.0);
    let scr = hsv(0.7 + (t * 0.05).sin() * 0.08, 0.7, 0.5);
    panel(s, [4.5, 1.55, -3.915], 2.55, 0.75, scr, UNLIT, 0.0);
    // (on the monitor: two little fighters, of course)
    for (k, fx) in [(0usize, 4.1f32), (1, 4.9)] {
        let hop = ((t * 6.0 + k as f32 * 3.0).sin() * 0.5 + 0.5) * 0.05;
        panel(s, [fx, 1.48 + hop, -3.91], 0.12, 0.3, COLORS[k], UNLIT, 0.0);
    }
    panel(s, [4.5, 1.32, -3.912], 2.4, 0.04, [0.2, 0.9, 0.4], UNLIT, 0.0);
    s.glow([4.5, 1.55, -3.8], 3.0, scr, 0.18);
    bx(s, [4.4, 0.8, -3.35], [1.1, 0.03, 0.32], [0.02, 0.02, 0.02], 0.8);
    for r in 0..3 {
        for c in 0..12 {
            s.glow([3.9 + c as f32 * 0.09, 0.82, -3.45 + r as f32 * 0.09], 0.06, hsv(c as f32 / 12.0 + t * 0.6, 0.9, 1.0), 0.9);
        }
    }
    // the gaming chair
    bx(s, [4.5, 0.5, -2.6], [0.65, 0.12, 0.65], [0.5, 0.03, 0.03], 0.6);
    bx(s, [4.5, 1.2, -2.3], [0.62, 1.3, 0.12], [0.03, 0.03, 0.03], 0.6);
    bx(s, [4.5, 1.2, -2.29], [0.2, 1.2, 0.12], [0.5, 0.03, 0.03], 0.6);
    cyl(s, [4.5, 0.25, -2.6], 0.08, 0.5, [0.1, 0.1, 0.1], 1.0);
}

/// a thin straight piece from a to b in the x-y plane (a bridge cable, a wire)
fn strut(s: &mut Scene, a: V3, b: V3, w: f32, c: V3) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let m = rz(&at((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0), dy.atan2(dx));
    s.lit(CUBE, sc(&m, (dx * dx + dy * dy).sqrt(), w, w), c, 0.0, 0.6);
}

/// Rooftop: a bright "San Francisco" behind a white parapet, the city a backdrop a little too flat
/// to be true (a green fringe here and there gives the composite away): office towers, a white
/// pyramid, a bridge over the bay, the hills. On the roof: tar and gravel, a stairwell hut, an
/// air-conditioning unit, a café table and chairs with a football on it, potted plants; gulls.
fn rooftop(s: &mut Scene, t: f32, _cheer: f32) {
    let mut env = Env::new([0.5, 0.58, 0.7], 260.0, [-0.5, 0.75, 0.6], [0.72, 0.66, 0.56], [0.16, 0.2, 0.28], [0.07, 0.065, 0.06]);
    env.light([-6.8, 2.6, -2.0], 2.5, [0.6, 0.55, 0.4]);
    s.env = env;
    // the sky; the bay; the hills across it
    s.put(OPAQUE, QUAD, sc(&at(0.0, 20.0, -130.0), 520.0, 220.0, 1.0), [1.0; 4], [0.0, SKY, 0.0, 3.0]);
    s.put(OPAQUE, QUAD, sc(&rx(&at(0.0, -6.0, -80.0), -PI / 2.0), 420.0, 120.0, 1.0), [0.1, 0.22, 0.34, 1.0], [0.0, LIT, 1.4, 0.0]);
    for i in 0..8u32 {
        ell(s, [-110.0 + i as f32 * 30.0 + hash(i + 10) * 12.0, -6.0, -100.0 - hash(i + 11) * 15.0], [40.0 + hash(i + 12) * 25.0, 12.0 + hash(i + 13) * 14.0, 24.0], [0.3, 0.32, 0.2], 0.0);
    }
    // the bridge: two towers, the deck, the cables sagging between
    let bz = -62.0;
    let towers = [24.0f32, 44.0];
    for &x in &towers {
        bx(s, [x, 7.0, bz], [0.9, 26.0, 0.9], [0.55, 0.57, 0.6], 0.6);
        for y in [11.0f32, 17.0] {
            bx(s, [x, y, bz], [0.5, 0.5, 2.6], [0.55, 0.57, 0.6], 0.6);
        }
    }
    bx(s, [34.0, 2.0, bz], [80.0, 0.7, 2.0], [0.5, 0.52, 0.55], 0.4);
    let top = 19.5;
    let cable = |x: f32| -> f32 {
        if x < towers[0] {
            2.4 + (top - 2.4) * ((x - (towers[0] - 20.0)) / 20.0).clamp(0.0, 1.0).powi(2)
        } else if x > towers[1] {
            2.4 + (top - 2.4) * (1.0 - (x - towers[1]) / 20.0).clamp(0.0, 1.0).powi(2)
        } else {
            let f = (x - towers[0]) / (towers[1] - towers[0]);
            top - (top - 3.0) * (1.0 - (2.0 * f - 1.0).powi(2))
        }
    };
    let mut x = towers[0] - 20.0;
    while x < towers[1] + 20.0 {
        let nx = x + 2.0;
        strut(s, [x, cable(x), bz + 0.6], [nx, cable(nx), bz + 0.6], 0.12, [0.6, 0.62, 0.65]);
        x = nx;
    }
    // the skyline: office towers, crisp and flat, a green fringe on a few
    for i in 0..44u32 {
        let x = -70.0 + i as f32 * 2.6 + hash(i + 40) * 2.0;
        if (x + 8.0).abs() < 4.0 || x > 16.0 {
            continue;
        }
        let z = -40.0 - hash(i + 41) * 16.0;
        let w = 2.6 + hash(i + 42) * 4.0;
        let h = 6.0 + hash(i + 43) * hash(i + 44) * 26.0;
        let c = [[0.78, 0.76, 0.7], [0.7, 0.68, 0.62], [0.55, 0.56, 0.58], [0.82, 0.8, 0.76], [0.6, 0.55, 0.48]][(i % 5) as usize];
        wall(s, [x, -6.0 + h / 2.0, z], [w, h, w * 0.8], c, 5.0);
        if hash(i + 45) > 0.72 {
            lamp(s, CUBE, [x + w / 2.0 + 0.08, -6.0 + h / 2.0, z + w * 0.4], [0.14, h, 0.06], [0.12, 0.6, 0.18]);
        }
    }
    // the white pyramid: four sides narrowing to a spire, its two wings
    let (px, pz, ph) = (-8.0f32, -46.0f32, 36.0f32);
    s.put(OPAQUE, CUBE, sc(&at(px, -6.0 + ph / 2.0, pz), 5.4, -ph, 5.4), [0.8, 0.79, 0.75, 1.0], [0.0, LIT, 0.5, 0.97]);
    for side in [-1.0f32, 1.0] {
        bx(s, [px + side * 2.0, 10.0, pz], [1.0, 11.0, 1.8], [0.8, 0.79, 0.75], 0.4);
    }
    cyl(s, [px, -6.0 + ph + 2.0, pz], 0.12, 4.0, [0.8, 0.79, 0.75], 0.4);
    lamp(s, CUBE, [px + 2.75, -6.0 + ph * 0.4, pz + 0.5], [0.12, ph * 0.7, 0.05], [0.12, 0.6, 0.18]); // (the fringe)

    // the roof: tar and gravel, a white parapet with a capping, low walls at the sides
    floor(s, 3.0, [0.2, 0.19, 0.18], 1.0, 0.1);
    wall(s, [0.0, 0.5, -4.6], [30.0, 1.0, 0.3], [0.6, 0.58, 0.55], 3.0);
    bx(s, [0.0, 1.03, -4.6], [30.2, 0.06, 0.42], [0.6, 0.6, 0.6], 0.4);
    for sx in [-1.0f32, 1.0] {
        wall(s, [sx * 9.5, 0.5, 2.0], [0.3, 1.0, 13.0], [0.6, 0.58, 0.55], 3.0);
    }
    // the stairwell hut: white walls, a brown door, a lamp over it
    wall(s, [-7.2, 1.4, -3.3], [2.8, 2.8, 2.0], [0.6, 0.58, 0.55], 3.0);
    bx(s, [-7.2, 2.84, -3.3], [3.0, 0.1, 2.2], [0.35, 0.33, 0.3], 0.2);
    bx(s, [-6.7, 1.02, -2.29], [1.0, 2.04, 0.04], [0.45, 0.45, 0.47], 0.4);
    bx(s, [-6.7, 1.0, -2.27], [0.86, 1.94, 0.04], [0.3, 0.16, 0.08], 0.3);
    ell(s, [-6.4, 1.0, -2.23], [0.06, 0.06, 0.04], [0.7, 0.6, 0.3], 1.5);
    lamp(s, SPHERE, [-6.7, 2.3, -2.2], [0.18, 0.14, 0.14], [1.3, 1.2, 0.9]);
    // the air conditioning unit, its fan turning; vent pipes
    bx(s, [6.6, 0.6, -3.6], [1.8, 1.2, 1.1], [0.62, 0.62, 0.6], 0.6);
    cyl(s, [6.6, 1.22, -3.6], 0.9, 0.04, [0.1, 0.1, 0.1], 0.4);
    for b in 0..4 {
        let m = ry(&at(6.6, 1.25, -3.6), t * 8.0 + b as f32 * PI / 2.0);
        s.lit(CUBE, sc(&tr(&m, 0.2, 0.0, 0.0), 0.36, 0.01, 0.1), [0.3, 0.3, 0.3], 0.0, 0.5);
    }
    for (x, h) in [(4.8f32, 1.2f32), (5.2, 0.8)] {
        cyl(s, [x, h / 2.0, -4.15], 0.22, h, [0.55, 0.55, 0.57], 1.2);
        cyl(s, [x, h + 0.04, -4.15], 0.3, 0.08, [0.5, 0.5, 0.52], 1.2);
    }
    // a café table and two chairs, a football on the table
    let (tx, tz) = (3.6f32, -3.0f32);
    cyl(s, [tx, 0.74, tz], 1.0, 0.04, [0.85, 0.85, 0.83], 0.8);
    cyl(s, [tx, 0.37, tz], 0.06, 0.74, [0.85, 0.85, 0.83], 0.8);
    cyl(s, [tx, 0.02, tz], 0.5, 0.04, [0.85, 0.85, 0.83], 0.8);
    for (dx, yaw) in [(-0.85f32, 0.3f32), (0.85, -0.3)] {
        let m = ry(&at(tx + dx, 0.0, tz - 0.2), yaw);
        s.lit(CUBE, sc(&tr(&m, 0.0, 0.46, 0.0), 0.45, 0.04, 0.45), [0.85, 0.85, 0.83], 0.0, 0.8);
        s.lit(CUBE, sc(&tr(&m, 0.0, 0.75, -0.21), 0.45, 0.55, 0.03), [0.85, 0.85, 0.83], 0.0, 0.8);
        for (lx, lz) in [(-0.19f32, -0.19f32), (0.19, -0.19), (-0.19, 0.19), (0.19, 0.19)] {
            s.lit(CYL, sc(&tr(&m, lx, 0.23, lz), 0.03, 0.46, 0.03), [0.85, 0.85, 0.83], 0.0, 0.8);
        }
    }
    s.lit(SPHERE, sc(&rz(&at(tx + 0.1, 0.85, tz + 0.1), 0.2), 0.3, 0.17, 0.17), [0.32, 0.14, 0.05], 0.0, 0.6);
    for i in 0..4 {
        bx(s, [tx + 0.03 + i as f32 * 0.035, 0.935, tz + 0.1], [0.012, 0.01, 0.05], [0.9, 0.9, 0.88], 0.2);
    }
    // potted plants along the parapet
    for (i, x) in [-3.4f32, -1.0, 1.4, 8.3].into_iter().enumerate() {
        cyl(s, [x, 0.3, -4.1], 0.6, 0.6, [0.55, 0.24, 0.11], 0.3);
        for k in 0..7u32 {
            let a = k as f32 * 2.4 + i as f32;
            ell(s, [x + a.cos() * 0.22, 0.75 + hash(k + i as u32 * 9) * 0.45, -4.1 + a.sin() * 0.18], [0.34, 0.42, 0.3], [0.08, 0.24, 0.07], 0.2);
        }
    }
    // gulls wheeling over the bay
    for i in 0..4u32 {
        let fi = i as f32;
        let x = ((t * (1.2 + fi * 0.3) + fi * 17.0) % 70.0) - 35.0;
        let y = 8.0 + fi * 1.4 + (t * 0.7 + fi).sin() * 0.6;
        let z = -22.0 - fi * 4.0;
        let flap = 0.35 + (t * 7.0 + fi).sin() * 0.35;
        for side in [-1.0f32, 1.0] {
            s.lit(CUBE, sc(&rz(&at(x + side * 0.22, y, z), side * flap), 0.45, 0.04, 0.12), [0.85, 0.85, 0.85], 0.0, 0.3);
        }
    }
}

include!("fighter_body.rs");
include!("fighter_cloth.rs");

// ------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    fn hist(commits: &[(f64, &str, &[(&str, u8)])]) -> History {
        let mut h = History::default();
        for &(ts, a, ch) in commits {
            h.add(ts, a, ch);
        }
        h
    }

    #[test]
    fn overwriting_is_an_attack() {
        let day = 86400.0;
        let h = hist(&[
            (0.0, "ann", &[("a.rs", 0), ("b.rs", 0)]),
            (10.0 * day, "bob", &[("a.rs", 1)]),
        ]);
        let mut f = Fight::new(h.author_index("ann").unwrap(), h.author_index("bob").unwrap());
        f.catch_up(&h);
        let m = &f.moves[2];
        assert_eq!(m.kind, Kind::Punch);
        assert_eq!(m.w, 1);
        assert_eq!(m.n, 1);
        // (ann's stake is her 2 files; bob now holds one of them: half her health)
        assert_eq!(m.dmg, 50);
        assert!(!m.block);
        assert_eq!(f.state().hp[..2], [50, HP]);
        assert_eq!(f.state().held[..2], [1, 1]);
    }

    #[test]
    fn recent_work_is_blocked() {
        let h = hist(&[(0.0, "ann", &[("a.rs", 0)]), (3600.0, "bob", &[("a.rs", 1)])]);
        let mut f = Fight::new(0, 1);
        f.catch_up(&h);
        // (an edit war: her work was an hour old; the file still changes hands)
        assert!(f.moves[2].block);
        assert_eq!(f.moves[2].reply, 3600.0);
        // (one file at stake: losing it leaves a sliver, not a wipe-out)
        assert!(!f.moves[2].ko);
        assert_eq!(f.state().hp[0], SLIVER);
    }

    #[test]
    fn deletions_sweep_and_a_full_meter_is_a_super() {
        let day = 86400.0;
        let mut c: Vec<(f64, &str, &[(&str, u8)])> = vec![(0.0, "ann", &[("a.rs", 0), ("b.rs", 0)])];
        c.push((10.0 * day, "bob", &[("a.rs", 2), ("b.rs", 2)]));
        for i in 0..10 {
            c.push((11.0 * day + i as f64, "ann", &[("c.rs", 1)]));
        }
        c.push((12.0 * day, "ann", &[("d.rs", 0)]));
        let h = hist(&c);
        let mut f = Fight::new(0, 1);
        f.catch_up(&h);
        assert_eq!(f.moves[2].kind, Kind::Sweep);
        // (10 from her first commit, 4 from the hit, then 10 a commit: full after the 9th)
        let sup = f.moves.iter().position(|m| m.kind == Kind::Super).unwrap();
        assert_eq!(sup, 2 + 10);
        assert_eq!(f.moves[sup].n, 0);
        assert_eq!(f.moves[sup].st.meter[0], 0);
        assert_eq!(f.moves.last().unwrap().kind, Kind::Charge);
    }

    #[test]
    fn a_knockout_starts_a_new_round_and_the_end_decides() {
        // (ann takes every one of bob's files: a wipe-out)
        let mut h = History::default();
        h.add(0.0, "bob", &[("x", 0), ("y", 0), ("z", 0)]);
        h.add(86400.0 * 10.0, "ann", &[("x", 1), ("y", 1)]);
        h.add(86400.0 * 20.0, "ann", &[("z", 2)]);
        let mut f = Fight::new(0, 1);
        f.catch_up(&h);
        f.finish();
        let kos = f.moves.iter().filter(|m| m.ko).count();
        assert!(kos >= 1);
        assert!(f.moves.iter().any(|m| m.kind == Kind::Round && m.round == 2));
        let end = f.moves.last().unwrap();
        assert_eq!(end.kind, Kind::Final);
        assert_eq!(end.winner, 1);
        assert!(end.by_rounds);
    }

    #[test]
    fn ais_and_bots_are_robots() {
        for n in [
            "Claude", "claude[bot]", "dependabot[bot]", "github-actions[bot]", "ChatGPT", "GitHub Copilot", "Codex", "renovate-bot", "mergebot", "OpenAI Agent", "My AI", "gpt4o", "CI",
            "Claude Code", "Devin AI", "Gemini Code Assist", "Admin", "admin", "root", "Your Name", "Local User", "unknown", "ubuntu", "Jenkins", "build-server", "Administrator", "deploy user", "user1",
        ] {
            assert!(is_bot(n), "{n}");
        }
        for n in ["sharkdp", "David Peter", "Abbott", "Claudia", "Daisy", "Robert", "Aidan", "bherbruck", "Brett Lawson", "Kai", "Adam", "Rooted Ted", "Admin Smith", "Test McTestface", "Mina", "Ted", "Devin Leamy", "DevinLeamy", "Claude Monet", "Gemini Ortiz"] {
            assert!(!is_bot(n), "{n}");
        }
        assert!(look_for("Claude", 0).robot);
        assert!(is_agent("Agent Smith") && look_for("agent-smith", 1).agent && !look_for("Agent Smith", 0).robot);
        assert!(!is_agent("Cursor Agent") && !is_agent("Reagent") && !look_for("Ann", 0).agent);
        assert!(!look_for("Ann", 1).robot);
    }

    /// A fight over `commits`: (author, subject, rebased, files changed (path, action)).
    fn fight_of(commits: &[(&str, &str, bool, &[(&str, u8)])]) -> Fight {
        let mut h = History::default();
        for (i, &(a, msg, rebased, ch)) in commits.iter().enumerate() {
            h.add_full(i as f64 * 86400.0 * 10.0, a, msg, rebased, ch);
        }
        let mut f = Fight::new(h.author_index("ann").unwrap(), h.author_index("bob").unwrap());
        f.catch_up(&h);
        f
    }

    #[test]
    fn fights_are_found_and_replayed() {
        let day = 86400.0;
        let mut h = History::default();
        h.add(0.0, "ann", &[("a.rs", 0), ("b.rs", 0)]);
        h.add(1.0 * day, "bob", &[("a.rs", 1)]); // bob hits ann
        h.add(2.0 * day, "ann", &[("a.rs", 1)]); // ann hits back
        h.add(3.0 * day, "bob", &[("b.rs", 2)]); // and bob again: a fight of 3
        h.add(4.0 * day, "cat", &[("c.rs", 0)]);
        // two months later, a lone exchange: no fight
        h.add(70.0 * day, "ann", &[("a.rs", 1)]);
        let f = find_fights(&h);
        assert_eq!(f.len(), 1);
        let e = &f[0];
        assert_eq!((h.author(e.a), h.author(e.b)), ("bob", "ann"));
        assert_eq!((e.from, e.until, e.exchanges, e.hits), (1, 4, 3, [2, 1]));
        assert_eq!(h.path(e.files[0].0), "a.rs");
        // replayed: the stretch's moves, ownership from before it, a winner at the end
        let mut g = Game::new();
        g.add_commit(0.0, "ann", &[("a.rs", 0), ("b.rs", 0)]);
        g.add_commit(1.0 * day, "bob", &[("a.rs", 1)]);
        g.add_commit(2.0 * day, "ann", &[("a.rs", 1)]);
        g.add_commit(3.0 * day, "bob", &[("b.rs", 2)]);
        assert_eq!(g.fights().len(), 1);
        assert!(g.start_episode(0));
        let fight = g.fight().unwrap();
        assert!(fight.over);
        let kinds: Vec<Kind> = fight.moves.iter().map(|m| m.kind).collect();
        assert_eq!(kinds, [Kind::Round, Kind::Punch, Kind::Punch, Kind::Sweep, Kind::Final]);
        // (lockfiles don't make a fight)
        let mut h = History::default();
        h.add(0.0, "ann", &[("Cargo.lock", 0)]);
        for i in 1..6 {
            h.add(i as f64 * 3600.0, if i % 2 == 1 { "bob" } else { "ann" }, &[("Cargo.lock", 1)]);
        }
        assert!(find_fights(&h).is_empty());
        // (bob holds none of the files he fought over: ann took a.rs back, he deleted b.rs)
        let end = fight.moves.last().unwrap();
        assert!(end.by_health && end.winner == 1);
        assert_eq!(end.st.held[..2], [0, 1]);
    }

    #[test]
    fn a_force_push_forms_an_orb_and_bursts() {
        let files: Vec<String> = (0..25).map(|i| format!("f{i}.rs")).collect();
        let adds: Vec<(&str, u8)> = files.iter().map(|p| (p.as_str(), 0)).collect();
        let edits: Vec<(&str, u8)> = files.iter().map(|p| (p.as_str(), 1)).collect();
        let mut g = Game::new();
        g.add_commit(0.0, "ann", &adds);
        g.add_commit(9e5, "bob", &edits);
        assert!(g.start("ann", "bob"));
        let i = g.fight().unwrap().moves.iter().position(|m| m.kind == Kind::ForcePush).unwrap();
        let glows = |g: &Game| g.scene.ranges[ADD][QUAD].1;
        let at = |g: &mut Game, sec: f64| {
            g.seek(i);
            g.playing = true;
            g.advance(sec / g.speed);
            g.playing = false;
            g.build(1.5);
        };
        // (the orb's white-hot core, while it forms and flies; gone when it bursts)
        let core = |g: &Game| g.scene.parts.iter().filter(|p| p.p[1] == UNLIT && p.color[0] > 1.0).count();
        g.seek(i - 1);
        g.build(1.5);
        let quiet = glows(&g);
        for sec in [0.1, 0.3, 0.6, 0.85] {
            at(&mut g, sec);
            assert_eq!(core(&g), 1, "at {sec}s");
        }
        at(&mut g, 0.95);
        assert_eq!(core(&g), 0);
        // (the blast: rings, a pillar, sparks: many more glows than before it)
        assert!(glows(&g) > quiet + 30);
    }

    #[test]
    fn blocked_blows_are_often_ducked_or_jumped() {
        let mut h = History::default();
        let files: Vec<String> = (0..40).map(|i| format!("f{i}.rs")).collect();
        for (i, f) in files.iter().enumerate() {
            h.add(i as f64, "ann", &[(f.as_str(), 0)]);
            // (bob answers within the hour: blocked)
            h.add(i as f64 + 60.0, "bob", &[(f.as_str(), if i % 3 == 0 { 2 } else { 1 })]);
        }
        let mut f = Fight::new(0, 1);
        f.catch_up(&h);
        let blocked: Vec<&Move> = f.moves.iter().filter(|m| m.block).collect();
        assert!(blocked.iter().any(|m| m.evade == 1) && blocked.iter().any(|m| m.evade == 0));
        assert!(blocked.iter().all(|m| m.evade != 2 || m.kind == Kind::Sweep));
        assert!(f.moves.iter().all(|m| m.evade == 0 || m.block));
    }

    #[test]
    fn bodies_are_sound_skinned_meshes() {
        for name in ["Mia Chen", "sharkdp", "Agent Smith", "Bob", "x"] {
            let look = look_for(name, 0);
            let m = human_mesh(&look);
            assert!(m.verts.len() > 3000, "{name}: {} verts", m.verts.len());
            assert!(m.indices.len() % 3 == 0 && m.indices.len() > m.verts.len() * 3);
            assert!(m.indices.iter().all(|&i| (i as usize) < m.verts.len()));
            for v in &m.verts {
                let w: f32 = v.weights.iter().sum();
                assert!((w - 1.0).abs() < 1e-3, "weights {:?}", v.weights);
                assert!(v.bones.iter().all(|&b| (b as usize) < BONES));
                assert!((len3(v.nor) - 1.0).abs() < 1e-3);
                // (in the bind pose, a person stands between the floor and two metres up)
                assert!(v.pos[1] > -0.05 && v.pos[1] < 2.0, "{:?}", v.pos);
            }
            // (the head is finer than the rest: plenty of its vertices)
            let head = m.verts.iter().filter(|v| v.bones[0] as usize == B_HEAD && v.weights[0] > 0.9).count();
            assert!(head > 1500, "{name}: head {head}");
        }
    }

    /// a look with long hair, a headband and a gi (the skirt), for the cloth tests
    fn cloth_look() -> Look {
        let mut l = look_for("Mia Chen", 0);
        l.hair_style = 6;
        l.headwear = 0;
        l.outfit = 0;
        l.robot = false;
        l.agent = false;
        l
    }

    #[test]
    fn hair_and_cloth_hang_swing_and_settle() {
        let look = cloth_look();
        let mut c = cloth_for(&look);
        assert!(c.strands.len() >= 13 + 2 + 2 && c.sheets.len() == 1);
        let bones = world_bones(&Spot::lane(0, 0.0), &STANCE, 0.0, 1.0);
        for _ in 0..240 {
            c.step(&bones, &look, 1.0 / 60.0);
        }
        let head = world(&bones[B_HEAD], [-0.01, 0.03, 0.0]);
        for s in &c.strands {
            for w in s.pts.windows(2) {
                assert!((len3(sub(w[1], w[0])) - s.seg).abs() < 0.01);
            }
        }
        // (long hair: its tips hang below its roots, and nothing is inside the head)
        let hair = &c.strands[0];
        assert!(hair.pts.last().unwrap()[1] < hair.pts[0][1] - 0.1);
        for s in &c.strands[..13] {
            for p in &s.pts[1..] {
                assert!(len3(sub(*p, head)) > 0.105, "{}", len3(sub(*p, head)));
            }
        }
        // (the skirt: its bottom row below its top, outside the thighs)
        let sh = &c.sheets[0];
        let top = sh.pts[0][1];
        let bottom = sh.pts[sh.w * (sh.h - 1)][1];
        assert!(bottom < top - 0.1);
        // moving the fighter swings it; standing still again, it settles
        let before = c.strands[0].pts.last().copied().unwrap();
        let moved = world_bones(&Spot::lane(0, 0.3), &STANCE, 0.0, 1.0);
        for _ in 0..6 {
            c.step(&moved, &look, 1.0 / 60.0);
        }
        let swung = c.strands[0].pts.last().copied().unwrap();
        // (the tip lags: it has moved less than the body's 0.3 so far)
        assert!(swung[0] - before[0] < 0.29);
        for _ in 0..400 {
            c.step(&moved, &look, 1.0 / 60.0);
        }
        let settled = c.strands[0].pts.last().copied().unwrap();
        assert!((settled[0] - before[0] - 0.3).abs() < 0.03, "{} {}", settled[0], before[0]);
        // a jump (the playhead) starts it afresh where they are
        let far = world_bones(&Spot::lane(0, 3.0), &STANCE, 0.0, 1.0);
        c.step(&far, &look, 1.0 / 60.0);
        assert!((c.strands[0].pts[0][0] - world(&far[B_HEAD], c.strands[0].rest[0])[0]).abs() < 1e-4);
    }

    #[test]
    fn garments_are_their_own_surfaces() {
        // a gi: the skin and the gi are separate surfaces, the gi over the skin at the chest's
        // sides and the skin showing in its V
        let look = cloth_look();
        let m = human_mesh(&look);
        let gi = m.verts.iter().filter(|v| v.col[3].floor() == M_CLOTH).count();
        let skin = m.verts.iter().filter(|v| v.col[3].floor() == M_SKIN).count();
        assert!(gi > 1500 && skin > 1500, "gi {gi} skin {skin}");
        // a front-centre chest point: the outermost surface there is skin (the V); at the back
        // it's the gi
        let bind = bind_pose();
        let chest = world(&bind[B_TORSO], [0.0, 0.45, 0.0]);
        let outer = |dir: V3| {
            m.verts
                .iter()
                .filter(|v| {
                    let d = sub(v.pos, chest);
                    let along = dot3(d, dir);
                    along > 0.0 && len3(sub(d, scale3(dir, along))) < 0.03
                })
                .max_by(|a, b| dot3(sub(a.pos, chest), dir).partial_cmp(&dot3(sub(b.pos, chest), dir)).unwrap())
                .map(|v| v.col[3].floor())
        };
        assert_eq!(outer([1.0, 0.0, 0.0]), Some(M_SKIN));
        assert_eq!(outer([-1.0, 0.0, 0.0]), Some(M_CLOTH));
    }

    #[test]
    fn nothing_of_the_body_is_left_under_its_clothes() {
        // a tracksuit covers the torso and the legs: those body triangles aren't drawn, so
        // nothing can cut through the clothes at a bend
        let mut look = look_for("Mia Chen", 0);
        look.outfit = 5;
        look.robot = false;
        look.agent = false;
        let m = human_mesh(&look);
        let drawn: std::collections::BTreeSet<u32> = m.indices.iter().copied().collect();
        let bind = bind_pose();
        // (a point inside the thigh, under the jeans: no drawn skin vertex near it)
        let thigh = world(&bind[B_THIGH[0]], [0.0, -0.2, 0.0]);
        let near_skin = drawn.iter().filter(|&&i| {
            let v = &m.verts[i as usize];
            v.col[3].floor() == M_SKIN && len3(sub(v.pos, thigh)) < 0.15
        }).count();
        assert_eq!(near_skin, 0);
        // (the hands and the face still are)
        assert!(drawn.iter().any(|&i| m.verts[i as usize].col[3].floor() == M_SKIN && m.verts[i as usize].bones[0] as usize == B_HEAD));
    }

    #[test]
    fn shorts_have_straight_hems_and_tight_clothes_are_painted() {
        let mut look = look_for("Mia Chen", 0);
        look.robot = false;
        look.agent = false;
        // trunks: the shorts' legs end flat (their lowest points all at the hem), not rounded
        look.outfit = 4;
        let m = human_mesh(&look);
        let bind = bind_pose();
        let inv = invert(&bind[B_THIGH[0]]);
        let ys: Vec<f32> = m.verts.iter().filter(|v| v.col[3].floor() == M_SHINY).map(|v| world(&inv, v.pos)).filter(|q| q[2].abs() < 0.2 && q[1] < -0.1).map(|q| q[1]).collect();
        let lowest = ys.iter().cloned().fold(1.0f32, f32::min);
        assert!((lowest + 0.23).abs() < 0.015, "lowest {lowest}");
        let at_hem = ys.iter().filter(|&&y| y < -0.215).count();
        assert!(at_hem > 30, "{at_hem} points at the hem");
        // jeans and a tank top: painted on the body (no separate surface over it)
        look.outfit = 3;
        let m = human_mesh(&look);
        let denim_on_body = m.verts.iter().filter(|v| v.col[3].floor() == M_DENIM).count();
        assert!(denim_on_body > 1000);
        look.outfit = 2;
        let m = human_mesh(&look);
        assert!(m.verts.iter().filter(|v| v.col[3].floor() == M_KNIT).count() > 500);
    }

    #[test]
    fn files_held_are_kept_as_a_recount_would_find_them() {
        // (a random history of four authors and a third party over a few files: the counts kept as
        // ownership changes must match counting afresh, commit after commit)
        let mut seed = 7u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut h = History::default();
        let who = ["ann", "bob", "cat", "dan", "eve"];
        let files: Vec<String> = (0..12).map(|i| format!("f{i}.rs")).collect();
        for i in 0..400 {
            let n = 1 + (rnd() % 3) as usize;
            let ch: Vec<(&str, u8)> = (0..n).map(|_| (files[(rnd() % 12) as usize].as_str(), (rnd() % 3) as u8)).collect();
            h.add(i as f64 * 3600.0, who[(rnd() % 5) as usize], &ch);
        }
        let cast: Vec<u32> = who[..4].iter().map(|w| h.author_index(w).unwrap()).collect();
        for fighters in [cast[..2].to_vec(), cast.clone()] {
            let mut f = Fight::cast(fighters.clone());
            for ci in 0..h.commits.len() {
                f.step(&h, ci);
                for k in 0..fighters.len() {
                    let recount = f.played[k].iter().filter(|&&p| f.owner[p as usize].is_some_and(|(o, _)| o == fighters[k])).count() as u32;
                    assert_eq!(f.held[k], recount, "fighter {k} after commit {ci}");
                }
                let all: std::collections::HashSet<u32> = f.played.iter().flat_map(|p| p.iter().copied()).collect();
                assert_eq!(f.ground, all.len() as u32);
            }
        }
    }

    #[test]
    fn battles_of_three_or_more_are_found() {
        // (ann, bob and cat each overwrite each other's work on the same files, a day apart)
        let day = 86400.0;
        let mut h = History::default();
        h.add(0.0, "ann", &[("a.rs", 0), ("b.rs", 0)]);
        let who = ["bob", "cat", "ann", "cat", "bob", "ann", "cat"];
        for (i, w) in who.iter().enumerate() {
            h.add((i + 1) as f64 * day, w, &[(if i % 2 == 0 { "a.rs" } else { "b.rs" }, 1)]);
        }
        let b = find_battles(&h);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].cast.len(), 3);
        assert_eq!(b[0].authors, 3);
        assert!(b[0].exchanges >= BATTLE_MIN);
        // (two authors alone: a pair fight, not a battle)
        let mut h2 = History::default();
        h2.add(0.0, "ann", &[("a.rs", 0)]);
        for i in 0..8 {
            h2.add((i + 1) as f64 * day, if i % 2 == 0 { "bob" } else { "ann" }, &[("a.rs", 1)]);
        }
        assert!(find_battles(&h2).is_empty());
    }

    #[test]
    fn the_arena_eliminates_until_one_is_left() {
        // (ann holds a, b, c; bob d, e, f; cat g, h, i. Cat takes all of ann's, then all of bob's)
        let day = 86400.0;
        let mut h = History::default();
        h.add(0.0, "ann", &[("a", 0), ("b", 0), ("c", 0)]);
        h.add(1.0, "bob", &[("d", 0), ("e", 0), ("f", 0)]);
        h.add(2.0, "cat", &[("g", 0), ("h", 0), ("i", 0)]);
        h.add(10.0 * day, "cat", &[("a", 1), ("b", 1), ("c", 1)]);
        h.add(11.0 * day, "bob", &[("g", 1)]);
        h.add(12.0 * day, "cat", &[("d", 1), ("e", 1), ("f", 1), ("g", 1)]);
        h.add(13.0 * day, "ann", &[("a", 1)]);
        let (ann, bob, cat) = (h.author_index("ann").unwrap(), h.author_index("bob").unwrap(), h.author_index("cat").unwrap());
        let mut f = Fight::cast(vec![ann, bob, cat]);
        f.catch_up(&h);
        assert!(f.arena());
        // (cat's first blow is aimed at ann and wipes her out: she's eliminated, no new round)
        let first = f.moves.iter().find(|m| m.w == 2 && m.n > 0).unwrap();
        assert_eq!(first.t, 0);
        assert!(first.ko && first.st.out[0]);
        assert!(!f.moves.iter().any(|m| m.kind == Kind::Round && m.round > 1));
        // (then bob: the last one standing has won, at once; ann's later commit plays no part)
        assert!(f.over);
        let end = f.moves.last().unwrap();
        assert_eq!(end.kind, Kind::Final);
        assert_eq!(end.winner, 2);
        assert!(end.by_rounds);
        assert_eq!(end.st.out[..3], [true, true, false]);
        assert_eq!(end.st.rounds[2], 2);
        let stats = f.stats();
        assert_eq!(stats.len(), 3);
        assert_eq!(stats[2].wipe_outs, 2);
    }

    #[test]
    fn the_arena_stages_its_cast_in_the_ring() {
        // (four authors fighting over the same files: drawn in the ring, two at it, two waiting)
        let day = 86400.0;
        let mut g = Game::new();
        g.add_commit(0.0, "ann", &[("a.rs", 0), ("b.rs", 0), ("c.rs", 0), ("d.rs", 0)]);
        let blows = [("bob", "a.rs"), ("cat", "b.rs"), ("dan", "c.rs"), ("ann", "a.rs"), ("cat", "a.rs"), ("dan", "b.rs"), ("bob", "c.rs"), ("ann", "b.rs"), ("cat", "c.rs"), ("dan", "a.rs")];
        for (i, (w, p)) in blows.iter().enumerate() {
            g.add_commit((i + 1) as f64 * day, w, &[(p, 1)]);
        }
        g.set_done(true);
        assert!(!g.battles().is_empty());
        assert_eq!(g.battles()[0].cast.len(), 4);
        assert!(g.start_battle(0));
        g.room = RING;
        for i in 0..240 {
            g.advance(1.0 / 30.0);
            g.build(16.0 / 9.0);
            assert!(g.scene.parts.iter().all(|p| p.m.iter().all(|v| v.is_finite())));
            if i == 120 {
                // (four drawn: humans as skinned bodies (each drawn and reflected), robots in parts)
                let shown = (0..4).filter(|&k| g.scene.skins.iter().any(|s| s.0 == k) || g.looks[k].robot || g.looks[k].elite).count();
                assert_eq!(shown, 4);
            }
        }
        // (the ones waiting stand at the ropes, facing in; the two at it in the lanes)
        let lanes = g.lanes;
        for k in (0..4).filter(|k| !lanes.contains(k)) {
            assert!(g.anchor[k][1] < -1.0, "{k} at {:?}", g.anchor[k]);
        }
        for k in lanes {
            assert!(g.anchor[k][1].abs() < 0.5);
        }
    }

    #[test]
    fn a_knockdown_falls_lands_and_settles() {
        let start = mix(&STANCE, &pose_of("hit"), 0.8);
        let at = |t: f32| knockdown(t, 0.6, &start);
        // (upright at the blow, tipping over, on the floor within a second and a half)
        assert!(at(0.0).0[FALL].abs() < 0.01);
        let falls: Vec<f32> = (0..20).map(|i| -at(i as f32 * 0.05).0[FALL]).collect();
        assert!(falls.windows(2).take(10).all(|w| w[1] >= w[0]), "{falls:?}");
        let down = (0..60).map(|i| i as f32 * 0.025).find(|&t| -at(t).0[FALL] >= 1.499).expect("lands");
        assert!(down > 0.4 && down < 1.5, "down at {down}");
        // (a bounce: it comes up off the floor a little after landing, then rests)
        let after: Vec<f32> = (1..30).map(|i| -at(down + i as f32 * 0.01).0[FALL]).collect();
        assert!(after.iter().any(|&f| f < 1.49));
        let (rest, slide) = at(4.0);
        assert!((rest[FALL] + 1.5).abs() < 1e-3);
        assert!((at(4.5).0[SHL] - rest[SHL]).abs() < 0.01, "the limbs settle");
        assert!(slide > 0.2 && slide < 1.0);
        // (the same moment always looks the same)
        assert_eq!(at(1.234).0, at(1.234).0);
        // (a rag doll: lying still, the arms have fallen to the floor, not held up; and from a
        // guard held high too, as in a hit)
        for start in [start, STANCE, pose_of("win")] {
            let (lying, _) = knockdown(4.0, 0.6, &start);
            let b = world_bones(&Spot::lane(0, 0.0), &lying, 0.0, 1.0);
            for i in 0..2 {
                let elbow = world(&b[B_FORE[i]], [0.0; 3]);
                let hand = world(&b[B_FORE[i]], [0.0, -0.27, 0.0]);
                assert!(elbow[1] < 0.4 && hand[1] < 0.4, "arm {i} up: elbow {elbow:?} hand {hand:?}");
            }
        }
    }

    #[test]
    fn each_character_celebrates_their_own_way() {
        // (every celebration, all through its loop, within what the joints do, standing)
        for style in 0..VICTORIES {
            for lefty in [false, true] {
                for i in 0..400 {
                    let p = victory(style, i as f32 * 0.02, 1.1, lefty, 1.0);
                    assert!(p.iter().all(|v| v.is_finite()));
                    assert_eq!(p[FALL], 0.0);
                    for (j, lo, hi) in [(SHL, -0.9, 3.3), (SHR, -0.9, 3.3), (ELL, -0.05, 2.95), (ELR, -0.05, 2.95), (KNL, -2.4, 0.1), (KNR, -2.4, 0.1), (LEAN, -0.6, 1.0)] {
                        assert!(p[j] >= lo && p[j] <= hi, "style {style} at {i}: joint {j} {}", p[j]);
                    }
                }
            }
        }
        // (each its own: no two the same, opening or moving)
        let at = |s: u8, t: f32| victory(s, t, 1.0, false, 0.0);
        for a in 0..VICTORIES {
            for b in 0..a {
                let d: f32 = [1.0f32, 2.3, 3.1].iter().map(|&t| at(a, t).iter().zip(at(b, t).iter()).map(|(x, y)| (x - y).abs()).sum::<f32>()).sum();
                assert!(d > 0.5, "styles {a} and {b} look alike");
            }
        }
        // (and a name keeps its own; names between them use all of them)
        assert_eq!(look_for("Ann", 0).victory, look_for("ann", 1).victory);
        let used: std::collections::HashSet<u8> = (0..60).map(|i| look_for(&format!("dev{i}"), 0).victory).collect();
        assert_eq!(used.len(), VICTORIES as usize);
    }

    #[test]
    fn the_end_card_counts_each_fighters_fight() {
        // (in git's terms: commits, overwrites, files, wipe-outs, what's held at the end)
        let day = 86400.0;
        let mut h = History::default();
        h.add(0.0, "ann", &[("a.rs", 0), ("b.rs", 0), ("c.rs", 0)]);
        h.add(1.0 * day, "bob", &[("a.rs", 1)]);
        h.add(5.0 * day, "ann", &[("a.rs", 1)]);
        h.add(6.0 * day, "bob", &[("a.rs", 1), ("b.rs", 2), ("c.rs", 1)]);
        let mut f = Fight::new(0, 1);
        f.catch_up(&h);
        f.finish();
        let [ann, bob] = f.stats()[..] else { panic!("two fighters") };
        assert_eq!((ann.commits, bob.commits), (2, 2));
        assert_eq!((ann.overwrites, bob.overwrites), (1, 2));
        assert_eq!((ann.files, bob.files), (1, 4));
        assert_eq!(bob.deleted, 1);
        // (bob's second commit takes the last of ann's three files: a wipe-out)
        assert_eq!((ann.wipe_outs, bob.wipe_outs), (0, 1));
        assert_eq!((ann.held, ann.stake), (0, 3));
        assert_eq!((bob.held, bob.stake), (2, 3));
        // (bob overwrote ann's day-old work, ann his four-day-old)
        assert_eq!(bob.fastest_reply, 1.0 * day);
        assert_eq!(ann.fastest_reply, 4.0 * day);
        assert_eq!((ann.edit_war, bob.edit_war), (0, 2));
    }

    #[test]
    fn the_body_is_shaded_darker_where_it_closes_in() {
        // (ambient occlusion baked per vertex: the crown open to the sky, the folds closed in)
        let mut look = look_for("Mia Chen", 0);
        look.robot = false;
        look.agent = false;
        look.outfit = 4;
        let m = human_mesh(&look);
        let occ = |v: &SkinVert| (v.col[3] - v.col[3].floor()) * 2.0;
        let top = m.verts.iter().map(|v| v.pos[1]).fold(-1e9f32, f32::max);
        let crown: Vec<f32> = m.verts.iter().filter(|v| v.pos[1] > top - 0.02).map(occ).collect();
        let crown = crown.iter().sum::<f32>() / crown.len() as f32;
        assert!(crown < 0.08, "crown {crown}");
        let closed = m.verts.iter().filter(|v| occ(v) > 0.3).count();
        assert!(closed * 40 > m.verts.len(), "{closed} of {} closed in", m.verts.len());
        assert!(m.verts.iter().all(|v| occ(v) <= 0.951));
    }

    #[test]
    fn a_robots_knee_piston_extends_and_retracts() {
        // (the pins as draw_robot places them: behind the thigh, on the calf)
        let span = |knee: f32| {
            let mut pose = [0.0; 13];
            pose[KNL] = knee;
            let b = rig_bones(&pose, 0.0, 1.0);
            len3(sub(world(&b[B_THIGH[0]], [-0.085, -0.05, 0.0]), world(&b[B_SHIN[0]], [-0.07, -0.17, 0.0])))
        };
        let straight = span(0.0);
        let bent = span(-1.3);
        assert!(straight - bent > 0.08, "straight {straight}, bent {bent}");
        // (and the rod never runs out of its barrel (0.33): its stroke is shorter than the barrel)
        assert!(straight < 2.0 * 0.33 && bent > 0.33);
    }

    #[test]
    fn feet_lie_flat_unless_raised() {
        let flat = |p: &Pose| {
            let b = rig_bones(p, 0.0, 1.0);
            // (the foot's forward axis, in the fighter's space: level means its y is 0)
            [b[B_FOOT[0]][1], b[B_FOOT[1]][1]]
        };
        let mut p = STANCE;
        footwork(&mut p, 0.0, 0.0, 0.0);
        assert!(flat(&p).iter().all(|y| y.abs() < 1e-3), "{:?}", flat(&p));
        let mut p = STANCE;
        footwork(&mut p, 1.3, 1.0, 0.0);
        let f = flat(&p);
        assert!(f.iter().any(|y| y.abs() < 1e-3));
        // (a kick: the kicking foot points along the leg)
        let mut p = pose_of("kick");
        footwork(&mut p, 0.0, 0.0, 0.0);
        assert!(flat(&p)[1].abs() > 0.5);
    }

    #[test]
    fn the_body_follows_its_bones() {
        // a vertex on the shin, skinned by a bent knee, moves with the shin
        let look = look_for("Mia Chen", 0);
        let m = human_mesh(&look);
        let shin = B_SHIN[0];
        let v = m.verts.iter().find(|v| v.bones[0] as usize == shin && v.weights[0] > 0.99).unwrap();
        let mut pose = [0.0; 13];
        pose[KNL] = -1.2;
        let posed = rig_bones(&pose, 0.0, 1.0);
        let skin = mul(&posed[shin], &m.bind_inv[shin]);
        let moved = world(&skin, v.pos);
        // (the same point of the shin, found through the bone's own frame)
        let local = world(&m.bind_inv[shin], v.pos);
        let expect = world(&posed[shin], local);
        assert!(len3(sub(moved, expect)) < 1e-4);
        assert!(len3(sub(moved, v.pos)) > 0.05);
    }

    #[test]
    fn feet_stay_on_the_floor() {
        // standing, hit, punching, ducking: both feet on the floor
        for name in ["", "hit", "punch", "block", "win", "charge", "duck"] {
            let mut p = pose_of(name);
            footwork(&mut p, 0.0, 0.0, 0.3);
            let hip = hip_height(&p, 0.3);
            for (h, k) in [(HIPL, KNL), (HIPR, KNR)] {
                let (_, y) = ankle_at(p[h], p[k]);
                assert!((hip + y - ANKLE_UP).abs() < 0.005, "{name}: {}", hip + y - ANKLE_UP);
            }
        }
        // a kick leaves the kicking leg up
        let mut p = pose_of("kick");
        footwork(&mut p, 0.0, 0.0, 0.3);
        let hip = hip_height(&p, 0.3);
        assert!(hip + ankle_at(p[HIPR], p[KNR]).1 > 0.3);
        // walking: while a foot is planted its place on the floor doesn't move as the body does
        let (mut body, mut phase) = (0.0f32, 0.0f32);
        let mut planted_at: Option<f32> = None;
        for _ in 0..40 {
            let dx = 0.01;
            body += dx;
            phase += dx / STRIDE * PI;
            let mut p = STANCE;
            footwork(&mut p, phase, 1.0, 0.0);
            let hip = hip_height(&p, 0.0);
            let (x, y) = ankle_at(p[HIPL], p[KNL]);
            let on_floor = (hip + y - ANKLE_UP).abs() < 0.005;
            let u = (phase / (2.0 * PI)).rem_euclid(1.0);
            if u < STANCE_SHARE - 0.02 && u > 0.02 {
                assert!(on_floor);
                let world = body + x;
                match planted_at {
                    Some(w) => assert!((world - w).abs() < 0.01, "slid {} → {world}", w),
                    None => planted_at = Some(world),
                }
            } else {
                planted_at = None;
            }
        }
    }

    #[test]
    fn fighters_stride_as_they_step_in() {
        let mut g = Game::new();
        g.add_commit(0.0, "ann", &[("a.rs", 0)]);
        g.add_commit(9e5, "bob", &[("a.rs", 1)]);
        assert!(g.start("ann", "bob"));
        let i = g.fight().unwrap().moves.iter().position(|m| m.kind == Kind::Punch).unwrap();
        g.seek(i);
        // (bob steps in: his hips swing back and forth through the move's first part)
        let mut hips = vec![];
        for _ in 0..12 {
            g.advance(0.02);
            g.build(1.5);
            let p = g.walk[1];
            hips.push(p.2);
        }
        assert!(hips.iter().any(|&a| a > 0.5), "{hips:?}");
        // (ann, standing her ground, barely walks)
        assert!(g.walk[0].2 < 0.2);
    }

    #[test]
    fn git_moves() {
        let files: Vec<String> = (0..25).map(|i| format!("f{i}.rs")).collect();
        let adds: Vec<(&str, u8)> = files.iter().map(|p| (p.as_str(), 0)).collect();
        let edits: Vec<(&str, u8)> = files.iter().map(|p| (p.as_str(), 1)).collect();
        // a force push: 25 of the other's files at once
        let f = fight_of(&[("ann", "start", false, &adds), ("bob", "rewrite everything", false, &edits)]);
        assert_eq!(f.moves[2].kind, Kind::ForcePush);
        assert!(f.moves[2].dmg == HP && f.moves[2].ko && !f.moves[2].block);
        // a revert of the other's commit hits; of your own, it heals
        let f = fight_of(&[
            ("ann", "add a", false, &[("a.rs", 0)]),
            ("bob", "edit a", false, &[("a.rs", 1)]),
            ("ann", "Revert \"edit a\"", false, &[("a.rs", 1)]),
            ("bob", "Revert \"Revert \"edit a\"\"", false, &[("b.rs", 0)]),
        ]);
        assert_eq!(f.moves[3].kind, Kind::Revert);
        assert!(f.moves[3].dmg > 0);
        // (bob's revert of ann's revert is an attack too)
        assert_eq!(f.moves[4].kind, Kind::Revert);
        let f = fight_of(&[
            ("bob", "x", false, &[("x.rs", 0)]),
            ("ann", "y", false, &[("x.rs", 1)]),
            ("bob", "oops", false, &[("z.rs", 0)]),
            ("bob", "add c", false, &[("c.rs", 0)]),
            ("bob", "Revert \"add c\"", false, &[("c.rs", 2)]),
        ]);
        // (a typo fix and an undo: their health moves only with the files they hold)
        assert_eq!(f.moves[3].kind, Kind::Fumble);
        assert_eq!(f.moves[5].kind, Kind::Undo);
        assert!(f.moves[5].heal <= 0 && f.moves[5].st.hp[1] <= HP);
        // a rebased commit dashes in out of the past; a hotfix heals
        let f = fight_of(&[
            ("ann", "a", false, &[("a.rs", 0), ("a2.rs", 0)]),
            ("bob", "b", true, &[("a.rs", 1), ("b.rs", 0)]),
            ("ann", "a2", false, &[("b.rs", 1)]),
            ("bob", "Hotfix: crash on start", false, &[("c.rs", 0)]),
        ]);
        assert_eq!(f.moves[2].kind, Kind::Rebase);
        assert!(f.moves[2].dmg > 0);
        // (ann took b.rs: bob held one of his two; the hotfix's new file makes it two of two)
        assert_eq!(f.moves[4].kind, Kind::Hotfix);
        assert!(f.moves[4].heal > 0);
    }

    #[test]
    fn combos_chain_until_a_reply() {
        let mut h = History::default();
        h.add(0.0, "bob", &[("a", 0), ("b", 0), ("c", 0)]);
        for (i, p) in ["a", "b", "c"].into_iter().enumerate() {
            h.add(10.0 * 86400.0 + i as f64 * 60.0, "ann", &[(p, 1)]);
        }
        h.add(20.0 * 86400.0, "bob", &[("z", 0)]);
        let mut f = Fight::new(0, 1);
        f.catch_up(&h);
        let combos: Vec<u32> = f.moves.iter().filter(|m| m.kind.attack()).map(|m| m.combo).collect();
        assert_eq!(combos, [1, 2, 3]);
        // (the third takes the last of bob's three files: a wipe-out)
        assert!(f.moves[4].ko && !f.moves[2].ko);
    }

    #[test]
    fn contributors_vary() {
        let looks: Vec<Look> = (0..200).map(|i| look_for(&format!("person {i}"), 0)).collect();
        for f in [|l: &Look| l.outfit as u32, |l: &Look| l.hands as u32, |l: &Look| l.headwear as u32, |l: &Look| l.hair_style as u32, |l: &Look| l.facial as u32] {
            let mut seen = std::collections::BTreeSet::new();
            for l in &looks {
                seen.insert(f(l));
            }
            assert!(seen.len() >= 4, "{seen:?}");
        }
        assert!(looks.iter().any(|l| l.glasses) && looks.iter().any(|l| !l.glasses));
        assert!(looks.iter().any(|l| l.bulk > 1.15) && looks.iter().any(|l| l.bulk < 0.95));
        // (the player's colour always shows: gloves, wraps, or headwear)
        assert!(looks.iter().all(|l| l.hands != 2 || l.headwear != 1));
        let bots: std::collections::BTreeSet<u8> = (0..60).map(|i| look_for(&format!("bot{i}[bot]"), 1).robot_head).collect();
        assert_eq!(bots.len(), 4);
    }

    #[test]
    fn top_ais_are_elite() {
        let mut g = Game::new();
        for i in 0..20 {
            g.add_commit(i as f64, "claude[bot]", &[("a", 1)]);
        }
        for i in 0..60 {
            g.add_commit(100.0 + i as f64, &format!("Person {}", i / 2), &[("b", 1)]);
        }
        g.add_commit(200.0, "dependabot[bot]", &[("c", 1)]);
        assert!(g.look_of("claude[bot]", 0).elite);
        assert!(!g.look_of("dependabot[bot]", 1).elite && g.look_of("dependabot[bot]", 1).robot);
        assert!(!g.look_of("Person 3", 1).elite);
        // every build draws, mirrored or not
        g.looks[0] = g.look_of("claude[bot]", 0); g.looks[1] = g.look_of("dependabot[bot]", 1);
        g.build(1.5);
        g.looks[0] = g.look_of("Person 3", 0); g.looks[1] = g.look_of("Agent Smith", 1);
        g.build(1.5);
        assert!(g.scene.parts.iter().all(|p| p.m.iter().all(|v| v.is_finite())));
    }

    #[test]
    fn a_contributor_always_looks_the_same() {
        assert_eq!(look_for("sharkdp", 0), look_for("sharkdp", 0));
        assert_eq!(look_for("sharkdp", 0).skin, look_for("sharkdp", 1).skin);
        let looks: Vec<Look> = ["a", "b", "c", "d", "e", "f"].iter().map(|n| look_for(n, 0)).collect();
        assert!(looks.windows(2).any(|w| w[0].gi != w[1].gi));
    }

    #[test]
    fn the_game_plays_and_builds_a_scene() {
        let mut g = Game::new();
        g.add_commit(0.0, "ann", &[("a.rs", 0)]);
        g.add_commit(9e5, "claude[bot]", &[("a.rs", 1)]);
        assert!(g.start("ann", "claude[bot]"));
        g.set_done(true);
        // (long enough for the whole fight and the final scene)
        for _ in 0..400 {
            g.advance(0.05);
            g.build(16.0 / 9.0);
            assert!(g.scene.parts.iter().all(|p| p.m.iter().all(|v| v.is_finite())));
        }
        assert!(g.at_final_end());
        assert!(g.scene.parts.len() > 200);
        for r in 0..ROOMS.len() {
            g.room = r;
            g.build(1.0);
            assert!(g.scene.parts.iter().all(|p| p.m.iter().chain(p.color.iter()).all(|v| v.is_finite())), "room {r}");
        }
    }
}
