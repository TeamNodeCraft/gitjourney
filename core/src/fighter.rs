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
use std::f32::consts::{FRAC_PI_2, PI};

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

/// A fighter's background as a fight begins (see History::background).
#[derive(Clone, Debug, Default)]
pub struct Background {
    /// commits before the fight, and of everyone's; on how many days
    pub commits: u32,
    pub total: u32,
    pub days: u32,
    /// their first and latest before it, and the fight's first commit's (seconds)
    pub first_ts: f64,
    pub last_ts: f64,
    pub at_ts: f64,
    /// their place by commits among everyone who'd committed (1 the most; 0 none yet), of how many
    pub rank: u32,
    pub authors: u32,
    /// files they'd added; the folder (two deep) and the file they'd touched most
    pub added: u32,
    pub area: String,
    pub file: String,
}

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
    /// Who `author` was on the project before commit `before` (a fight's first): how many commits,
    /// since when, their place among everyone who'd committed, where they mostly worked.
    pub fn background(&self, author: u32, before: usize) -> Background {
        let before = before.min(self.commits.len());
        let mut counts = vec![0u32; self.authors.len()];
        let mut b = Background { first_ts: f64::NAN, last_ts: f64::NAN, at_ts: self.commits.get(before).map_or(f64::NAN, |c| c.ts), ..Background::default() };
        let mut days = std::collections::HashSet::new();
        let mut dirs: HashMap<&str, u32> = HashMap::new();
        let mut files: HashMap<u32, u32> = HashMap::new();
        for c in &self.commits[..before] {
            counts[c.author as usize] += 1;
            if c.author != author {
                continue;
            }
            b.commits += 1;
            if b.first_ts.is_nan() {
                b.first_ts = c.ts;
            }
            b.last_ts = c.ts;
            days.insert((c.ts / 86400.0).floor() as i64);
            for &(p, act) in &c.changes {
                if act == 0 {
                    b.added += 1;
                }
                *files.entry(p).or_default() += 1;
                // (where: the first two folders of its path, or the one, or the top)
                let path = self.path(p);
                let parts: Vec<&str> = path.split('/').collect();
                let dir = match parts.len() {
                    0 | 1 => "",
                    2 => parts[0],
                    _ => &path[..parts[0].len() + 1 + parts[1].len()],
                };
                *dirs.entry(dir).or_default() += 1;
            }
        }
        b.days = days.len() as u32;
        b.authors = counts.iter().filter(|&&n| n > 0).count() as u32;
        b.total = before as u32;
        b.rank = if b.commits > 0 { 1 + counts.iter().filter(|&&n| n > b.commits).count() as u32 } else { 0 };
        b.area = dirs.into_iter().max_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(x.0))).map(|(d, _)| d.to_string()).unwrap_or_default();
        b.file = files.into_iter().max_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(&x.0))).map(|(p, _)| self.path(p).to_string()).unwrap_or_default();
        b
    }
    /// The all-time leaderboard so far: (name, commits), most first (ties in order of appearance).
    pub fn roster(&self, limit: usize) -> Vec<(&str, u32)> {
        let mut v: Vec<(&str, u32)> = self.authors.iter().map(String::as_str).zip(self.counts.iter().copied()).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.truncate(limit);
        v
    }
    /// Derives a contributor's martial-arts fighting style from their actual git history:
    /// commit size, additions vs deletions, rebases, rapid-fire bursts, and fix/hotfix messages.
    pub fn style_of(&self, author: u32) -> FightStyle {
        let mut commits = 0u32;
        let mut total_files = 0u32;
        let mut adds = 0u32;
        let mut dels = 0u32;
        let mut rebases = 0u32;
        let mut fixes = 0u32;
        let mut bursts = 0u32;
        let mut prev_ts = f64::NAN;
        for c in &self.commits {
            if c.author != author {
                continue;
            }
            commits += 1;
            total_files += c.changes.len() as u32;
            for &(_, act) in &c.changes {
                if act == 0 {
                    adds += 1;
                } else if act == 2 {
                    dels += 1;
                }
            }
            if c.rebased {
                rebases += 1;
            }
            let low = c.msg.to_lowercase();
            if low.contains("fix") || low.contains("bug") || low.contains("patch") || low.contains("hotfix") {
                fixes += 1;
            }
            if !prev_ts.is_nan() && c.ts > prev_ts && (c.ts - prev_ts) <= 900.0 {
                bursts += 1;
            }
            prev_ts = c.ts;
        }
        let h = name_hash(self.author(author));
        if commits < 2 {
            return FightStyle::from_u8((h % 6) as u8);
        }
        let avg_files = total_files as f32 / commits as f32;
        let del_ratio = dels as f32 / total_files.max(1) as f32;
        let add_ratio = adds as f32 / total_files.max(1) as f32;
        let rebase_ratio = rebases as f32 / commits as f32;
        let fix_ratio = fixes as f32 / commits as f32;
        let burst_ratio = bursts as f32 / (commits - 1).max(1) as f32;
        let jitter = |k: u32| hash(h ^ k.wrapping_mul(0x9E37_79B9)) * 0.04;
        let scores = [
            // Boxer: rapid-fire commit bursts, small surgical fixes
            burst_ratio * 1.45 + fix_ratio * 0.85 + (1.0 / (1.0 + avg_files * 0.35)) * 0.6 + jitter(0),
            // Taekwondo: branch rebasers & agile feature builders (high additions)
            rebase_ratio * 2.2 + add_ratio * 1.15 + (1.0 - del_ratio) * 0.25 + jitter(1),
            // Brawler: heavy multi-file refactorers & high-volume powerhouses
            ((avg_files - 2.0).max(0.0) / 8.0).min(1.5) * 1.35 + (commits as f32 / 80.0).min(0.6) + jitter(2),
            // Judo: code deleters & cleanup specialists who sweep bloat away
            del_ratio * 2.6 + if avg_files >= 3.0 { 0.35 } else { 0.0 } + jitter(3),
            // Capoeira: dynamic add+delete acrobats & rebasers
            add_ratio.min(del_ratio) * 3.2 + rebase_ratio * 1.1 + burst_ratio * 0.65 + jitter(4),
            // MuayThai: steady all-rounders & bug-squashing veterans
            fix_ratio * 1.1 + (1.0 - (avg_files - 3.5).abs() / 6.0).clamp(0.0, 1.0) * 0.85 + 0.32 + jitter(5),
        ];
        let mut best = 0usize;
        for i in 1..scores.len() {
            if scores[i] > scores[best] {
                best = i;
            }
        }
        FightStyle::from_u8(best as u8)
    }
}

/// Each contributor's martial-arts fighting style, derived from their git history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum FightStyle {
    /// Rapid-fire bursts & surgical fixes: tight peek-a-boo guard, 1-2-3 flurries, launching uppercuts.
    #[default]
    Boxer = 0,
    /// Agile feature builders & rebasers: bladed stance, jumping 360° air spin kicks & axe kicks.
    Taekwondo = 1,
    /// Heavy multi-file refactorers: wide rooted stance, shoulder grabs & wall throws, haymakers.
    Brawler = 2,
    /// Code deleters & clean-up specialists: upright clinch, leg trips & hip throws into walls.
    Judo = 3,
    /// Dynamic add+delete acrobats: flowing ginga, 360° helicopter air kicks & spinning low sweeps.
    Capoeira = 4,
    /// Steady all-rounders & bug-squashers: tall Thai guard, flying knees, spinning elbows & leg trips.
    MuayThai = 5,
}

impl FightStyle {
    pub fn from_u8(v: u8) -> Self {
        match v % 6 {
            0 => FightStyle::Boxer,
            1 => FightStyle::Taekwondo,
            2 => FightStyle::Brawler,
            3 => FightStyle::Judo,
            4 => FightStyle::Capoeira,
            _ => FightStyle::MuayThai,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            FightStyle::Boxer => "Boxer",
            FightStyle::Taekwondo => "Taekwondo",
            FightStyle::Brawler => "Brawler",
            FightStyle::Judo => "Judo",
            FightStyle::Capoeira => "Capoeira",
            FightStyle::MuayThai => "Muay Thai",
        }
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
const _: () = assert!(BONES <= CORR_SLOT && CORR_SLOT < BONE_SLOTS);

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
/// the fewest exchanges that make a fight
pub const EPISODE_MIN: u32 = 4;
/// the fewest blows each side must land: one reply and it's over (a 2–1, a 5–1) is a merge
/// conflict sorted out, not a fight
pub const EPISODE_MIN_HITS: u32 = 2;
/// A pair fight's most exchanges: a longer run carries on as their next fight (a busy repository
/// gives many fights a few minutes long, not one that lasts an hour).
pub const EPISODE_MAX: u32 = 60;

/// The fights in a history, oldest first: each run of exchanges between the same two authors
/// (one changing or deleting files the other touched last) with no pause over three weeks,
/// four exchanges at least and each side landing two. Lockfiles don't count.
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
        if e.exchanges >= EPISODE_MIN && e.hits.iter().all(|&h| h >= EPISODE_MIN_HITS) {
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
/// A turn of `a` about the unit `axis` (through the origin).
fn axis_turn(axis: V3, a: f32) -> M4 {
    let (s, c) = a.sin_cos();
    let t = 1.0 - c;
    let [x, y, z] = axis;
    [
        t * x * x + c, t * x * y + s * z, t * x * z - s * y, 0.0,
        t * x * y - s * z, t * y * y + c, t * y * z + s * x, 0.0,
        t * x * z + s * y, t * y * z - s * x, t * z * z + c, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]
}

/// The upper arm's turn from the torso: as a rig's shoulder is driven, a swing, the shortest turn
/// to the direction the pose points it, with no roll of its own about the arm, from the arm as
/// raised forward at the bind pose's hang out to the side (MakeHuman's A-pose, 0.69). Built straight from the two angles (out, then forward)
/// it rolled the arm about itself as it rose, by as much as 80° raised forward and out (and the
/// skin blended with the shoulder spun round it).
fn arm_swing(side: f32, flex: f32, abd: f32) -> M4 {
    // (up to the bind's 0.69 out, the two angles as they are: the arm swung forward in its own
    // plane, the elbow bending in it, as the blows' inverse kinematics solve it; beyond, swung on
    // from there)
    let rest = rz(&rx(&I4, -side * abd.min(0.69)), flex);
    let posed = rz(&rx(&I4, -side * abd), flex);
    let down = |m: &M4| [-m[4], -m[5], -m[6]];
    let (d0, d1) = (down(&rest), down(&posed));
    let axis = cross(d0, d1);
    let s = len3(axis);
    let c = dot3(d0, d1).clamp(-1.0, 1.0);
    if s < 1e-6 {
        // (straight on: the rest; straight back the other way: about the forward axis)
        return if c > 0.0 { rest } else { mul(&axis_turn([1.0, 0.0, 0.0], std::f32::consts::PI), &rest) };
    }
    mul(&axis_turn(mul3(axis, 1.0 / s), s.atan2(c)), &rest)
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
    /// the fighters' pool of light: its centre on the floor (x, z), its radius, and how much darker
    /// the room is beyond it (0 none: a dark room already)
    pub stage: [f32; 4],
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
    /// depth of field (the renderer blurs what's nearer or farther than this): how far away it's
    /// sharp (m), how blurred (pixels of blur, at 1080 high, for something at an infinite
    /// distance from it, as 1/distance goes), the most blur (pixels at 1080 high); 0: none
    pub dof: [f32; 4],
    /// the camera's lens, cracked by someone thrown into it (the renderer draws the picture through
    /// it): where it was hit (x from -aspect to aspect, y -1 at the bottom to 1 at the top), seconds
    /// since, and the crack's own pattern (0..1; 0: not cracked)
    pub lens: [f32; 4],
    /// a cross-fade: how much of the kept frame is drawn over this one (0..1), and whether to keep
    /// this frame (1) to fade from
    pub fade: [f32; 4],
    buckets: [[Vec<Part>; MESHES]; 3],
    /// the human fighters' skinned bodies (made for their looks), the bones that deform them
    /// (BONE_SLOTS a fighter), and their draws: (whose body, its placing, colour and glow; p.w is
    /// the first of its bones)
    pub skin_meshes: [Option<std::rc::Rc<SkinMesh>>; MAX_FIGHTERS],
    /// the skinned draws' bones, each as `dual_quat` packs it (and each fighter's corrective
    /// shapes' activations in its CORR_SLOT)
    pub bones: Vec<M4>,
    pub skins: Vec<(usize, Part)>,
    /// each fighter's simulated cloth sheets as a mesh this frame (in their own space), drawn as
    /// skins 2 and 3
    pub cloth: [(Vec<SkinVert>, Vec<u32>); MAX_FIGHTERS],
    /// whether the room's still, far scenery goes to `world` (to be baked into a skybox, as the
    /// renderer asks) instead of being drawn with the rest
    pub bake_world: bool,
    /// drawn for a phone or a slow GPU (the page decides, see www/fighter.js): no depth of field, the
    /// room's lamps two at most (each skin and surface pixel lit by each), no reflection of the
    /// fighters in the floor (each body drawn once, not twice)
    pub lite: bool,
    /// the room's still, far scenery (opaque, by mesh: `world_ranges`), the same every frame in a
    /// room: what the skybox is baked from, from WORLD_AT, in `world_env`'s light; `world_key`
    /// changes when it does (0: none); `world_gain` dims it as the room's light is dimmed
    pub world: Vec<Part>,
    pub world_ranges: [(u32, u32); MESHES],
    pub world_key: u32,
    pub world_env: Env,
    pub world_gain: f32,
    right: V3,
    up: V3,
}

/// Where the skybox is baked from: the middle of the stage, at about head height.
pub const WORLD_AT: V3 = [0.0, 1.5, 0.0];
/// How near the stage a still part is drawn as itself, not baked: near the fighters the camera's
/// moves would show the skybox's parallax.
const WORLD_NEAR: f32 = 8.0;

impl Scene {
    fn put(&mut self, pass: usize, mesh: usize, m: M4, color: [f32; 4], p: [f32; 4]) {
        self.buckets[pass][mesh].push(Part { m, color, p });
    }
    fn lit(&mut self, mesh: usize, m: M4, c: V3, glow: f32, spec: f32) {
        self.put(OPAQUE, mesh, m, [c[0], c[1], c[2], 1.0], [glow, LIT, spec, 0.0]);
    }
    /// a soft disc facing the camera, blended (dust, smoke)
    fn puff(&mut self, p: V3, size: f32, c: V3, alpha: f32) {
        let (r, u) = (self.right, self.up);
        let m = [r[0] * size, r[1] * size, r[2] * size, 0., u[0] * size, u[1] * size, u[2] * size, 0., 0., 0., size, 0., p[0], p[1], p[2], 1.];
        self.put(BLEND, QUAD, m, [c[0], c[1], c[2], alpha], [0., DISC, 0., 0.]);
    }
    /// a soft glowing disc facing the camera
    fn glow(&mut self, p: V3, size: f32, c: V3, alpha: f32) {
        let (r, u) = (self.right, self.up);
        let m = [r[0] * size, r[1] * size, r[2] * size, 0., u[0] * size, u[1] * size, u[2] * size, 0., 0., 0., size, 0., p[0], p[1], p[2], 1.];
        self.put(ADD, QUAD, m, [c[0], c[1], c[2], alpha], [0., DISC, 0., 0.]);
    }
    /// The room's parts after `mark` (each opaque mesh's count before the room was put in) that are
    /// still (the same in the room built again later, the crowd quieter or louder), far from the
    /// stage (or big: walls, ceilings) and not floors, moved from the frame to `world`.
    fn split_world(&mut self, mark: [usize; MESHES], id: usize, t: f32, cheer: f32) {
        let mut alt = Scene::default();
        room(&mut alt, id, t + 1.37, if cheer > 0.5 { 0.0 } else { 1.0 });
        self.world.clear();
        let same = |a: &Part, b: &Part| a.m.iter().zip(b.m.iter()).chain(a.color.iter().zip(b.color.iter())).chain(a.p.iter().zip(b.p.iter())).all(|(x, y)| (x - y).abs() < 1e-5);
        for m in 0..MESHES {
            let first = self.world.len() as u32;
            let cur = std::mem::take(&mut self.buckets[OPAQUE][m]);
            let theirs = &alt.buckets[OPAQUE][m];
            let still = cur.len() - mark[m] == theirs.len();
            let mut keep = Vec::with_capacity(cur.len());
            for (i, part) in cur.into_iter().enumerate() {
                let baked = i >= mark[m] && still && part.p[1] != FLOOR && same(&part, &theirs[i - mark[m]]) && {
                    let size = (0..3).map(|c| (part.m[c * 4].powi(2) + part.m[c * 4 + 1].powi(2) + part.m[c * 4 + 2].powi(2)).sqrt()).fold(0f32, f32::max);
                    part.m[12].hypot(part.m[14]) > WORLD_NEAR || size > WORLD_NEAR
                };
                if baked {
                    self.world.push(part);
                } else {
                    keep.push(part);
                }
            }
            self.buckets[OPAQUE][m] = keep;
            self.world_ranges[m] = (first, self.world.len() as u32 - first);
        }
        self.world_key = (id as u32 + 1).wrapping_mul(1_000_003) ^ self.world.len() as u32;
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
/// the head's turn (towards the rig's right, its -z) and nod (up), at the neck
const TURN: usize = 13;
const NOD: usize = 14;
/// each arm lifted out to its side (abduction: up and out, the armpit open), before its swing
/// forward or back (SHL, SHR)
const ABL: usize = 15;
const ABR: usize = 16;
/// how far out the shoulder joints are, each side (the person's own: MakeHuman's body's; 0 the
/// rig's usual SHOULDER): not a movement, but carried with the pose so everything that places the
/// bones (the skinning, the IK, the clothes, the rigid parts) places them for this body
const SHW: usize = 17;
/// the head's tilt (towards its right shoulder), and the face: the jaw open (0..1), the mouth's
/// corners up (a smile, to 1) or down (a grimace, to -1), the brows up (to 1) or down and knitted
/// (to -1)
const TILT: usize = 18;
const JAW: usize = 19;
const SMILE: usize = 20;
const BROW: usize = 21;
type Pose = [f32; 22];

const STANCE: Pose = [0.12, 0.0, 0.08, 0.0, 0.95, 1.75, 0.55, 2.1, 0.4, -0.45, -0.3, -0.3, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];

/// Each fighting style's distinct guard stance.
fn stance_of(style: FightStyle) -> Pose {
    let mut p = STANCE;
    let set: &[(usize, f32)] = match style {
        FightStyle::Boxer => &[(LEAN, 0.2), (CROUCH, 0.14), (SHL, 1.35), (ELL, 2.35), (SHR, 1.15), (ELR, 2.45), (TWIST, 0.12)],
        FightStyle::Taekwondo => &[(LEAN, 0.04), (CROUCH, 0.04), (TWIST, 0.42), (HIPL, 0.48), (KNL, -0.35), (HIPR, -0.42), (KNR, -0.25), (SHL, 0.85), (ELL, 1.5), (SHR, 0.45), (ELR, 1.7)],
        FightStyle::Brawler => &[(LEAN, 0.22), (CROUCH, 0.2), (HIPL, 0.55), (KNL, -0.65), (HIPR, -0.45), (KNR, -0.45), (SHL, 0.95), (ELL, 1.85), (SHR, 0.8), (ELR, 1.95), (ABL, 0.22), (ABR, 0.22)],
        FightStyle::Judo => &[(LEAN, 0.08), (CROUCH, 0.08), (SHL, 1.1), (ELL, 1.25), (SHR, 1.0), (ELR, 1.35), (ABL, 0.14), (ABR, 0.14), (HIPL, 0.35), (HIPR, -0.25)],
        FightStyle::Capoeira => &[(LEAN, 0.16), (CROUCH, 0.24), (TWIST, 0.28), (SHL, 0.75), (ELL, 1.65), (SHR, 0.35), (ELR, 1.45), (HIPL, 0.52), (KNL, -0.62), (HIPR, -0.48), (KNR, -0.42)],
        FightStyle::MuayThai => &[(LEAN, 0.06), (CROUCH, 0.05), (SHL, 1.25), (ELL, 2.05), (SHR, 1.05), (ELR, 2.15), (ABL, 0.22), (ABR, 0.18), (HIPL, 0.32), (KNL, -0.35)],
    };
    for &(i, v) in set {
        p[i] = v;
    }
    p
}

/// Advanced combat technique chosen from a fighter's git-history style and the commit move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Technique {
    Standard,
    AirSpinKick,
    HelicopterKick,
    Trip,
    WallThrow,
    FlyingKnee,
    SpinElbow,
    BoxerFlurry,
    UppercutLaunch,
    HaymakerSmash,
}

/// Picks a deterministic combat technique for `(style, mv)`.
fn pick_technique(style: FightStyle, m: &Move) -> Technique {
    let r = hash(m.commit.wrapping_mul(2654435761) ^ (m.n << 8) ^ m.combo);
    // Any sweep is a real leg trip (with style-specific flair)
    if m.kind == Kind::Sweep {
        return Technique::Trip;
    }
    // ForcePush and Revert keep their iconic energy-orb / rewind-ring animations
    if matches!(m.kind, Kind::ForcePush | Kind::Revert) {
        return Technique::Standard;
    }
    match style {
        FightStyle::Taekwondo => match m.kind {
            Kind::Kick => Technique::AirSpinKick,
            Kind::Special => if r < 0.65 { Technique::AirSpinKick } else { Technique::HelicopterKick },
            Kind::Super => Technique::HelicopterKick,
            Kind::Rebase => Technique::AirSpinKick,
            Kind::Punch => if m.combo >= 2 || r < 0.35 { Technique::FlyingKnee } else { Technique::Standard },
            _ => Technique::Standard,
        },
        FightStyle::Brawler => match m.kind {
            Kind::Punch => if m.combo >= 2 { Technique::UppercutLaunch } else { Technique::HaymakerSmash },
            Kind::Kick => if !m.block && r < 0.6 { Technique::WallThrow } else { Technique::HaymakerSmash },
            Kind::Special | Kind::Super => if !m.block { Technique::WallThrow } else { Technique::HaymakerSmash },
            Kind::Rebase => Technique::SpinElbow,
            _ => Technique::Standard,
        },
        FightStyle::Judo => match m.kind {
            Kind::Kick => Technique::Trip,
            Kind::Special | Kind::Super => if !m.block { Technique::WallThrow } else { Technique::Trip },
            Kind::Rebase => if !m.block { Technique::WallThrow } else { Technique::Trip },
            Kind::Punch => if r < 0.4 { Technique::Trip } else { Technique::Standard },
            _ => Technique::Standard,
        },
        FightStyle::Boxer => match m.kind {
            Kind::Punch => Technique::BoxerFlurry,
            Kind::Kick => Technique::UppercutLaunch,
            Kind::Special => if r < 0.55 { Technique::BoxerFlurry } else { Technique::UppercutLaunch },
            Kind::Super => Technique::UppercutLaunch,
            Kind::Rebase => Technique::SpinElbow,
            _ => Technique::Standard,
        },
        FightStyle::Capoeira => match m.kind {
            Kind::Kick => Technique::AirSpinKick,
            Kind::Special | Kind::Super | Kind::Rebase => Technique::HelicopterKick,
            Kind::Punch => if r < 0.45 { Technique::AirSpinKick } else { Technique::SpinElbow },
            _ => Technique::Standard,
        },
        FightStyle::MuayThai => match m.kind {
            Kind::Kick => Technique::FlyingKnee,
            Kind::Punch => if r < 0.55 { Technique::SpinElbow } else { Technique::Standard },
            Kind::Special => if r < 0.6 { Technique::FlyingKnee } else { Technique::WallThrow },
            Kind::Super => if !m.block { Technique::WallThrow } else { Technique::FlyingKnee },
            Kind::Rebase => Technique::SpinElbow,
            _ => Technique::Standard,
        },
    }
}

/// Where a pair fight's two stand as move `i` starts: the middle between them (along the line),
/// how far apart they are (each that far from it), and how far off the line they've circled
/// (fighter 0 that way, 1 the other). The fight moves about the room: a blow that lands drives the
/// one it's at back, the other following them in (one blocked, a little; one ducked, hardly), so a
/// run of blows pushes them across the floor until they're near the wall and circle off it; between
/// exchanges they close in or back off, and circle. Worked out from the moves so far, so it's the
/// same at any point the scrubber jumps to; a new round starts them from their marks again.
fn ground(moves: &[Move], i: usize) -> (f32, f32, f32) {
    const START: (f32, f32, f32) = (0.0, GAP, 0.0);
    const ROOM: f32 = 1.05;
    let i = i.min(moves.len());
    if moves.get(i).is_some_and(|m| m.kind == Kind::Round) {
        return START;
    }
    let (mut c, mut g, mut z) = START;
    for (j, m) in moves[..i].iter().enumerate() {
        if m.kind == Kind::Round {
            (c, g, z) = START;
            continue;
        }
        let r = |salt: u32| hash((j as u32).wrapping_mul(0x2F6B_1F31) ^ m.commit ^ salt) - 0.5;
        let face = if m.w == 0 { 1.0 } else { -1.0 };
        if m.kind.attack() {
            c += face * if m.evade > 0 {
                0.06
            } else if m.block {
                0.12
            } else {
                (0.2 + m.dmg as f32 / 90.0).min(0.5)
            };
        } else if m.kind == Kind::Fumble {
            c -= face * 0.2;
        } else {
            c += r(1) * 0.4;
        }
        // (against the wall: off it, circling round the one pressing them)
        if c.abs() > ROOM {
            c = c.signum() * ROOM;
            z += c.signum() * face * 0.18;
        }
        g = GAP * (0.88 + 0.34 * (r(2) + 0.5));
        z = (z + r(3) * 0.3).clamp(-0.32, 0.32);
    }
    (c, g, z)
}

/// A punch to the belly instead of the head: about two in five of the plain punches and haymakers,
/// the same ones each time the fight is played.
fn body_blow(m: &Move, tech: Technique) -> bool {
    let fist = match tech {
        Technique::Standard => matches!(m.kind, Kind::Punch | Kind::Rebase),
        Technique::HaymakerSmash => true,
        _ => false,
    };
    fist && hash(m.commit.wrapping_mul(0x9E37_79B9).wrapping_add(m.n) ^ 0xB0D1) < 0.4
}

/// Where a squash throw (a wall throw that lands) sends the one thrown: into the back wall, up
/// over the thrower's head and slammed into the floor, or at the camera, cracking its lens for the
/// rest of the round. The same each time the fight is played.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Toss {
    Wall,
    Ground,
    Camera,
}
fn toss_of(m: &Move) -> Toss {
    let r = hash(m.commit.wrapping_mul(0x85EB_CA6B) ^ m.n.wrapping_mul(0x27D4_EB2F) ^ 0x7055);
    if r < 0.4 {
        Toss::Wall
    } else if r < 0.72 {
        Toss::Ground
    } else {
        Toss::Camera
    }
}

/// The intro's shots: each fighter in turn, alone in the dark, staring straight down the lens,
/// breathing; a cross-fade to the two squared up nose to nose, the face-off; then the wide shot,
/// circling them as each warms up their own way (the page's tale of the tape over it, from
/// INTRO_WIDE). Each shot cross-fades into the next. Which shot at `t` (0 a stare, 1 the face-off,
/// 2 the wide shot), and whose.
pub const INTRO_WIDE: f32 = 7.8;
const INTRO_CUTS: [f32; 3] = [2.6, 5.2, INTRO_WIDE];
/// how long each cross-fade takes (s)
const INTRO_FADE: f32 = 0.7;
fn intro_shot(t: f32) -> (u32, usize) {
    match t {
        t if t < INTRO_CUTS[0] => (0, 0),
        t if t < INTRO_CUTS[1] => (0, 1),
        t if t < INTRO_WIDE => (1, 0),
        _ => (2, 0),
    }
}
/// How long the shot at `t` has been on (s).
fn intro_since(t: f32) -> f32 {
    let start = INTRO_CUTS.iter().rev().find(|&&c| t >= c).copied().unwrap_or(0.0);
    t - start
}
/// The cross-fade between shots, at `t` with `dt` the frame's step: how much of the last shot's
/// final frame is still over this one (0..1), and whether this frame is a shot's last (the
/// renderer keeps it to fade from).
fn intro_fade(t: f32, dt: f32) -> (f32, bool) {
    let held = INTRO_CUTS.iter().find_map(|&c| (t >= c && t < c + INTRO_FADE).then(|| 1.0 - ease((t - c) / INTRO_FADE))).unwrap_or(0.0);
    let last = INTRO_CUTS.iter().any(|&c| t < c && t + dt.max(1.0 / 60.0) >= c);
    (held, last)
}

/// Breathing, at `t`: `k` how hard (1 at rest, more after effort), the chest and shoulders rising
/// and falling, the head with them.
fn breathe(p: &mut Pose, t: f32, k: f32) {
    let b = (t * std::f32::consts::TAU / (3.4 / k.max(0.5))).sin();
    p[Y] += 0.008 * k * b;
    p[LEAN] -= 0.025 * k * b;
    p[SHL] += 0.04 * k * b;
    p[SHR] += 0.04 * k * b;
    p[ABL] += 0.05 * k * b;
    p[ABR] += 0.05 * k * b;
    p[NOD] += 0.03 * k * b;
    // (out through the mouth on the out-breath)
    p[JAW] += 0.06 * k * (-b).max(0.0);
}

/// A fighter alone in the intro's dark, `t` seconds into their shot: standing square to the lens,
/// hands low and loose, breathing slow, staring it down; the chin comes up a touch, then a slow nod
/// of the head as if to say they're ready.
fn intro_stare(stance: &Pose, t: f32) -> Pose {
    let mut p = *stance;
    p[LEAN] = 0.04;
    p[CROUCH] = 0.02;
    p[TWIST] = 0.03 * (t * 0.7).sin();
    for (sh, el, ab) in [(SHL, ELL, ABL), (SHR, ELR, ABR)] {
        p[sh] = 0.25;
        p[el] = 0.9;
        p[ab] = 0.12;
    }
    breathe(&mut p, t, 1.0);
    // (a slow sway of the weight, foot to foot)
    p[TILT] = 0.04 * (t * 0.9).sin();
    p[TURN] = 0.02 * (t * 0.6).sin();
    let chin = bump(t, 0.6, 1.1, 1.9);
    let nod = bump(t, 1.7, 1.95, 2.3);
    p[NOD] += 0.1 * chin - 0.16 * nod;
    p[BROW] = -0.55 - 0.35 * chin;
    p[SMILE] = -0.2 + 0.25 * bump(t, 1.9, 2.1, 2.6);
    p
}

/// The face-off, `t` seconds in: squared up nose to nose, guards up, chins down, staring through
/// their brows, breathing hard; each leaning in, once, to the other.
fn intro_face_off(stance: &Pose, t: f32, k: usize) -> Pose {
    let mut p = *stance;
    // (the guard down at the chest: the faces clear, staring each other out)
    for (sh, el, ab) in [(SHL, ELL, ABL), (SHR, ELR, ABR)] {
        p[sh] = 0.6;
        p[el] = 2.0;
        p[ab] = 0.15;
    }
    p[NOD] = -0.18;
    p[BROW] = -0.95;
    p[SMILE] = -0.45;
    p[TWIST] = 0.04 * (t * 1.3 + k as f32).sin();
    breathe(&mut p, t + k as f32 * 0.7, 1.7);
    let lean = bump(t, 0.5 + 0.3 * k as f32, 0.9 + 0.3 * k as f32, 1.8 + 0.2 * k as f32);
    p[LEAN] += 0.16 * lean;
    p[NOD] -= 0.06 * lean;
    p[JAW] += 0.25 * lean * if k == 0 { 1.0 } else { 0.4 };
    p
}

/// The left-handed copy of a pose (its arms and legs swapped over, its turns the other way).
fn mirrored(p: &Pose) -> Pose {
    let mut m = *p;
    for (a, b) in [(SHL, SHR), (ELL, ELR), (HIPL, HIPR), (KNL, KNR), (ABL, ABR)] {
        m[a] = p[b];
        m[b] = p[a];
    }
    m[TWIST] = -p[TWIST];
    m[TURN] = -p[TURN];
    m[TILT] = -p[TILT];
    m
}

/// A fighter warming up before the bell, `t` seconds in, their own way (`style`, 0..4): a routine
/// of a few exercises, one easing into the next, round again every eight seconds.
/// 0 the boxer: shoulder rolls, a combination shadow-boxed, the neck rolled round, on their toes all
/// the while. 1 the stretcher: reaching up high on their toes, folding down to their toes, a quad
/// stretch on each leg. 2 the hype: arm windmills, jumping, beating their chest and roaring, arms
/// out wide. 3 the martial artist: torso twists with arms out, a deep squat, leg swings high, an
/// arm stretched across the body.
fn warm_up(stance: &Pose, t: f32, style: usize) -> Pose {
    const PERIOD: f32 = 8.0;
    let cycle = (t / PERIOD).rem_euclid(1.0);
    let lt = t;
    let tau = std::f32::consts::TAU;
    let mut p = *stance;
    breathe(&mut p, t, 1.3);
    // (the exercises: each (from, to) of the cycle and the pose it moves through)
    let mut steps: Vec<(f32, f32, Pose)> = Vec::new();
    let base = p;
    let down = |q: &mut Pose| {
        for (sh, el, ab) in [(SHL, ELL, ABL), (SHR, ELR, ABR)] {
            q[sh] = 0.1;
            q[el] = 0.3;
            q[ab] = 0.15;
        }
    };
    match style % 4 {
        0 => {
            // (light on their toes throughout)
            let bounce = (t * 7.0).sin().abs();
            p[Y] += 0.035 * bounce;
            p[CROUCH] += 0.05 * bounce;
            // shoulder rolls: the arms hanging, the shoulders circling back
            let mut q = p;
            down(&mut q);
            let a = lt * tau * 0.9;
            q[SHL] += 0.25 * a.sin();
            q[SHR] += 0.25 * (a + 0.4).sin();
            q[ABL] += 0.2 + 0.2 * a.cos();
            q[ABR] += 0.2 + 0.2 * (a + 0.4).cos();
            q[NOD] -= 0.1;
            steps.push((0.0, 0.28, q));
            // a combination: jab, jab, cross, hook
            let beat = ((cycle - 0.3) / 0.38 * 4.0).clamp(0.0, 3.999);
            let ph = beat.rem_euclid(1.0);
            let punch = pose_of("punch");
            let jab = mirrored(&punch);
            let mut hook = punch;
            hook[SHR] = 1.4;
            hook[ABR] = 1.3;
            hook[ELR] = 1.4;
            hook[TWIST] = -0.6;
            let shot = match beat as i32 {
                0 | 1 => jab,
                2 => punch,
                _ => hook,
            };
            let mut q = mix(&p, &shot, bump(ph, 0.0, 0.3, 0.7) * 0.9);
            q[BROW] = -0.7;
            steps.push((0.3, 0.68, q));
            // the neck rolled right round, the hands on the hips
            let mut q = p;
            for (sh, el, ab) in [(SHL, ELL, ABL), (SHR, ELR, ABR)] {
                q[sh] = -0.3;
                q[el] = 1.9;
                q[ab] = 0.7;
            }
            let a = (cycle - 0.7) / 0.28 * tau * 1.5;
            q[NOD] += 0.4 * a.sin();
            q[TILT] += 0.5 * a.cos();
            q[TURN] += 0.15 * a.sin();
            steps.push((0.7, 0.98, q));
        }
        1 => {
            // reaching up high, up on their toes, fingers to the ceiling, side to side
            let mut q = base;
            for (sh, el, ab) in [(SHL, ELL, ABL), (SHR, ELR, ABR)] {
                q[sh] = 0.3;
                q[el] = 0.1;
                q[ab] = 2.8;
            }
            q[Y] += 0.05;
            q[NOD] = -0.4;
            let side = (lt * tau * 0.35).sin();
            q[ABL] += 0.25 * side;
            q[ABR] -= 0.25 * side;
            q[TWIST] += 0.15 * side;
            q[TILT] += 0.25 * side;
            steps.push((0.0, 0.24, q));
            // folding down to touch the toes, legs straight
            let mut q = base;
            q[LEAN] = 1.25 + 0.08 * (lt * tau * 0.8).sin();
            q[CROUCH] = 0.0;
            q[HIPL] = 0.15;
            q[HIPR] = 0.15;
            q[KNL] = -0.05;
            q[KNR] = -0.05;
            for (sh, el, ab) in [(SHL, ELL, ABL), (SHR, ELR, ABR)] {
                q[sh] = 0.55;
                q[el] = 0.1;
                q[ab] = 0.1;
            }
            q[NOD] = 0.3;
            steps.push((0.26, 0.5, q));
            // a quad stretch: one foot held up behind, the other arm out for balance; then the other
            for (from, to, left) in [(0.52, 0.74, true), (0.76, 0.98, false)] {
                let mut q = base;
                q[CROUCH] = 0.0;
                q[HIPL] = 0.05;
                q[KNL] = -0.1;
                q[HIPR] = -0.35;
                q[KNR] = -2.5;
                q[SHR] = -0.7;
                q[ELR] = 0.4;
                q[ABR] = 0.25;
                q[SHL] = 0.9;
                q[ELL] = 0.15;
                q[ABL] = 1.2;
                q[LEAN] = 0.05;
                q[TILT] += 0.06 * (lt * 2.0).sin();
                steps.push((from, to, if left { mirrored(&q) } else { q }));
            }
        }
        2 => {
            // windmills: both arms swinging right round, opposite ways
            let mut q = base;
            let a = lt * tau * 1.1;
            q[SHL] = 1.4 + 1.6 * a.sin();
            q[SHR] = 1.4 + 1.6 * (a + std::f32::consts::PI).sin();
            q[ELL] = 0.2;
            q[ELR] = 0.2;
            q[ABL] = 0.4;
            q[ABR] = 0.4;
            q[TWIST] = 0.15 * a.sin();
            steps.push((0.0, 0.3, q));
            // jumping on the spot, knees up
            let mut q = base;
            let j = (lt * tau * 1.6).sin();
            q[Y] += 0.1 * j.max(0.0);
            q[CROUCH] += 0.12 * (-j).max(0.0);
            q[HIPL] = 0.4 + 0.5 * j.max(0.0);
            q[HIPR] = 0.4 + 0.5 * j.max(0.0);
            q[KNL] = -0.45 - 0.7 * j.max(0.0);
            q[KNR] = -0.45 - 0.7 * j.max(0.0);
            q[SHL] = 0.4 + 0.4 * j;
            q[SHR] = 0.4 + 0.4 * j;
            q[ELL] = 1.6;
            q[ELR] = 1.6;
            steps.push((0.32, 0.56, q));
            // beating their chest, roaring
            let mut q = base;
            let beat = (lt * tau * 2.4).sin();
            for (sh, el, ab, ph) in [(SHL, ELL, ABL, 0.0), (SHR, ELR, ABR, 1.0)] {
                let b = if ph == 0.0 { beat } else { -beat };
                q[sh] = 0.55 + 0.25 * b.max(0.0);
                q[el] = 2.3;
                q[ab] = 0.35 + 0.3 * b.max(0.0);
            }
            q[LEAN] = -0.08;
            q[NOD] = -0.3;
            q[JAW] = 0.85;
            q[BROW] = -1.0;
            q[SMILE] = -0.5;
            steps.push((0.58, 0.8, q));
            // arms out wide, chest up, asking the crowd for more
            let mut q = base;
            let pump = (lt * tau * 1.2).sin().max(0.0);
            q[ABL] = 1.5 + 0.3 * pump;
            q[ABR] = 1.5 + 0.3 * pump;
            q[SHL] = 0.2;
            q[SHR] = 0.2;
            q[ELL] = 0.5 + 0.4 * pump;
            q[ELR] = 0.5 + 0.4 * pump;
            q[LEAN] = -0.12;
            q[NOD] = -0.2;
            q[SMILE] = 0.6;
            steps.push((0.82, 0.98, q));
        }
        _ => {
            // torso twists, arms out to the sides
            let mut q = base;
            let a = (lt * tau * 0.6).sin();
            q[ABL] = 1.5;
            q[ABR] = 1.5;
            q[SHL] = 0.1;
            q[SHR] = 0.1;
            q[ELL] = 0.15;
            q[ELR] = 0.15;
            q[TWIST] = 0.7 * a;
            q[TURN] = 0.25 * a;
            q[CROUCH] = 0.12;
            steps.push((0.0, 0.26, q));
            // a deep squat, hands together in front, down and up
            let mut q = base;
            let d = 0.5 - 0.5 * (lt * tau * 0.5).cos();
            q[CROUCH] = 0.15 + 0.5 * d;
            q[HIPL] = 0.5 + 1.0 * d;
            q[HIPR] = 0.5 + 1.0 * d;
            q[KNL] = -0.5 - 1.6 * d;
            q[KNR] = -0.5 - 1.6 * d;
            q[LEAN] = 0.15 + 0.35 * d;
            q[SHL] = 1.3;
            q[SHR] = 1.3;
            q[ELL] = 1.9;
            q[ELR] = 1.9;
            q[ABL] = 0.1;
            q[ABR] = 0.1;
            steps.push((0.28, 0.52, q));
            // leg swings: the leg straight up in front, one then the other
            let swing = ((cycle - 0.54) / 0.24 * 4.0).clamp(0.0, 3.999);
            let ph = swing.rem_euclid(1.0);
            let mut kick = pose_of("kick");
            kick[HIPR] = 1.9;
            kick[KNR] = -0.02;
            kick[SHL] = 0.9;
            kick[ELL] = 1.2;
            let leg = if (swing as i32) % 2 == 0 { kick } else { mirrored(&kick) };
            steps.push((0.54, 0.78, mix(&base, &leg, bump(ph, 0.0, 0.45, 1.0))));
            // an arm drawn across the body, held at the elbow by the other; then the other arm
            for (from, to, left) in [(0.8, 0.89, false), (0.89, 0.98, true)] {
                let mut q = base;
                q[SHR] = 1.5;
                q[ABR] = -0.2;
                q[ELR] = 0.1;
                q[SHL] = 1.2;
                q[ELL] = 2.4;
                q[ABL] = 0.2;
                q[TWIST] = -0.3;
                q[TURN] = 0.35;
                steps.push((from, to, if left { mirrored(&q) } else { q }));
            }
        }
    }
    for (from, to, q) in steps {
        let ramp = ((to - from) * 0.22).min(0.05);
        let k = bump(cycle, from, from + ramp, to);
        if k > 0.0 {
            p = mix(&p, &q, k);
        }
    }
    p
}

/// The back wall (or wrestling ring ropes) z-coordinate in each room for wall-slam throws.
fn room_wall_z(room: usize) -> f32 {
    match room {
        0 => -3.55, // Server room: front of the blinking server racks
        1 => -3.75, // Basement: brick wall / shelves
        2 => -3.35, // Coffee shop: counter / café wall
        3 => -3.45, // Bedroom: desk / back wall
        4 => -3.35, // Gaming PC: desk / tower wall
        5 => -4.15, // Rooftop: white parapet wall
        _ => -3.05, // Wrestling ring: back ropes
    }
}

fn pose_of(name: &str) -> Pose {
    let mut p = STANCE;
    let set: &[(usize, f32)] = match name {
        "punch" => &[(LEAN, 0.32), (SHR, 1.6), (ELR, 0.05), (SHL, 0.6), (ELL, 1.9), (TWIST, -0.35), (HIPL, 0.55), (KNL, -0.5)],
        "kick" => &[(LEAN, -0.3), (HIPR, 1.6), (KNR, -0.05), (HIPL, -0.1), (KNL, -0.1), (SHL, 0.4), (ELL, 1.4), (SHR, 0.2), (ELR, 1.2), (TWIST, 0.3)],
        "sweep" => &[(CROUCH, 0.55), (LEAN, 0.35), (HIPR, 1.45), (KNR, -0.05), (HIPL, 1.3), (KNL, -2.3), (SHL, 1.2), (ELL, 1.2), (SHR, 0.2), (ELR, 0.4)],
        "spin_kick" => &[(LEAN, -0.38), (HIPR, 1.82), (KNR, -0.04), (HIPL, 0.92), (KNL, -1.65), (SHL, 0.7), (ELL, 1.9), (SHR, 0.4), (ELR, 1.8), (ABL, 0.35), (ABR, 0.25), (TWIST, 0.45)],
        "heli_kick" => &[(LEAN, -0.56), (HIPR, 1.92), (KNR, -0.02), (HIPL, -0.75), (KNL, -0.25), (SHL, 0.25), (ELL, 0.9), (SHR, 0.25), (ELR, 0.9), (ABL, 1.35), (ABR, 1.35), (TWIST, 0.55)],
        "flying_knee" => &[(LEAN, 0.22), (HIPR, 1.92), (KNR, -2.1), (HIPL, -0.45), (KNL, -0.65), (SHL, 1.35), (ELL, 1.65), (SHR, 1.15), (ELR, 1.75), (TWIST, -0.25)],
        "spin_elbow" => &[(LEAN, 0.26), (SHR, 1.55), (ELR, 2.35), (ABR, 1.15), (SHL, 0.55), (ELL, 1.95), (TWIST, -0.7), (HIPL, 0.52), (KNL, -0.55)],
        "uppercut" => &[(LEAN, 0.08), (SHR, 1.32), (ELR, 1.52), (SHL, 0.55), (ELL, 2.0), (TWIST, -0.48), (HIPL, 0.45), (KNL, -0.22), (HIPR, -0.25), (KNR, -0.15)],
        "haymaker" => &[(LEAN, 0.36), (SHR, 1.48), (ELR, 0.55), (ABR, 0.72), (SHL, 0.35), (ELL, 1.95), (TWIST, -0.72), (HIPL, 0.65), (KNL, -0.68), (CROUCH, 0.16)],
        "grab" => &[(LEAN, 0.35), (CROUCH, 0.22), (SHL, 1.48), (ELL, 0.95), (SHR, 1.48), (ELR, 0.95), (ABL, 0.32), (ABR, 0.32), (HIPL, 0.55), (KNL, -0.65)],
        "throw" => &[(LEAN, -0.28), (CROUCH, 0.08), (SHL, 2.25), (ELL, 0.25), (SHR, 2.35), (ELR, 0.25), (ABL, 0.45), (ABR, 0.45), (TWIST, -0.65), (HIPL, 0.62), (KNL, -0.52)],
        "rasteira" => &[(CROUCH, 0.72), (LEAN, 0.65), (HIPR, 1.58), (KNR, -0.04), (HIPL, 1.4), (KNL, -2.35), (SHL, 1.45), (ELL, 0.18), (SHR, 0.4), (ELR, 0.8), (ABL, 0.35)],
        "wall_splat" => &[(LEAN, -0.22), (SHL, 0.9), (ELL, 0.45), (SHR, 0.9), (ELR, 0.45), (ABL, 1.55), (ABR, 1.55), (HIPL, 0.45), (KNL, -0.55), (HIPR, 0.35), (KNR, -0.45)],
        "juggled" => &[(LEAN, -0.68), (SHL, 1.85), (ELL, 0.45), (SHR, 1.75), (ELR, 0.55), (ABL, 0.85), (ABR, 0.85), (HIPL, 0.85), (KNL, -1.2), (HIPR, 0.55), (KNR, -0.9)],
        "special" => &[(LEAN, 0.28), (SHL, 1.55), (ELL, 0.1), (SHR, 1.55), (ELR, 0.1), (HIPL, 0.6), (KNL, -0.7), (HIPR, -0.5), (KNR, -0.1), (CROUCH, 0.2)],
        "windup" => &[(LEAN, -0.1), (SHL, -0.4), (ELL, 1.9), (SHR, -0.5), (ELR, 1.9), (CROUCH, 0.3), (TWIST, 0.5), (HIPL, 0.5), (KNL, -0.7)],
        "super" => &[(Y, 0.9), (LEAN, -0.15), (SHR, 2.95), (ELR, 0.15), (SHL, 0.6), (ELL, 1.6), (HIPL, 1.0), (KNL, -1.5), (HIPR, 0.2), (KNR, -0.6), (TWIST, -0.4)],
        // (winded: a blow to the belly folds them over it, arms in round it, head down)
        "gut" => &[(LEAN, 0.62), (CROUCH, 0.28), (SHL, 1.15), (ELL, 2.3), (SHR, 1.05), (ELR, 2.4), (NOD, -0.4), (HIPL, 0.35), (KNL, -0.35), (HIPR, -0.1), (KNR, -0.25)],
        "hit" => &[(LEAN, -0.55), (SHL, -0.3), (ELL, 0.6), (SHR, -0.2), (ELR, 0.5), (HIPL, 0.2), (KNL, -0.1), (CROUCH, 0.1)],
        "block" => &[(LEAN, 0.05), (CROUCH, 0.2), (SHL, 1.95), (ELL, 2.5), (SHR, 1.85), (ELR, 2.6)],
        "duck" => &[(CROUCH, 0.56), (LEAN, 0.58), (TWIST, 0.2), (SHL, 1.75), (ELL, 2.45), (SHR, 1.6), (ELR, 2.55)],
        "hop" => &[(Y, 0.42), (HIPL, 1.0), (KNL, -1.5), (HIPR, 0.7), (KNR, -1.6), (LEAN, 0.15), (SHL, 1.3), (ELL, 2.0), (SHR, 1.1), (ELR, 2.1)],
        "charge" => &[(CROUCH, 0.3), (LEAN, 0.05), (SHL, 0.3), (ELL, 1.3), (SHR, 0.3), (ELR, 1.3), (HIPL, 0.5), (HIPR, -0.5), (KNL, -0.5), (KNR, -0.5)],
        "ko" => &[(FALL, -1.5), (LEAN, -0.2), (SHL, 2.6), (ELL, 0.2), (SHR, 2.4), (ELR, 0.3), (HIPL, 0.3), (KNL, -0.2), (HIPR, 0.1)],
        "win" => &[(SHR, 0.45), (ABR, 2.65), (ELR, 0.35), (SHL, 0.4), (ELL, 1.7), (LEAN, -0.08), (CROUCH, 0.0), (HIPL, 0.15), (HIPR, -0.15), (KNL, 0.0), (KNR, 0.0)],
        _ => &[],
    };
    for &(i, v) in set {
        p[i] = v;
    }
    p
}

/// The shoulder as a body moves it with the arm (scapulohumeral rhythm), in the chest's frame: the
/// collarbone from the breastbone (a little forward of the arm's joint, near the middle) out to
/// the shoulder's tip (above the joint, a little in), and the shoulder blade from the tip to the
/// joint. Raised past about 30° (forward, out to the side, or both), the collarbone lifts (up to
/// about 35° at the top) and comes forward with a forward raise, and the shoulder blade turns up
/// a further third of the arm's rise, so the arm's joint rides up and in and the skin over them
/// (the trapezius, the top of the shoulder, the back of the armpit) goes with it, as a body's does,
/// instead of the arm swinging alone from a fixed point. `shw` is how far out the joint is, `side`
/// which side (−1 the left), `flex` and `abd` the arm's swing forward and lift out. Gives the
/// collarbone's and the shoulder blade's frames and where the arm's joint is.
fn shoulder_rhythm(shw: f32, side: f32, flex: f32, abd: f32) -> (M4, M4, V3) {
    // (where they are at rest, from the arm's joint (0, 0.58, side × shw))
    let gh = [0.0, 0.58, side * shw];
    let acromion = [0.043, 0.613, side * (shw - 0.06)];
    let sc = [0.065, 0.573, side * 0.03];
    // (the arm's rise from hanging, whichever way it's raised)
    let rise = (flex.cos() * abd.cos()).clamp(-1.0, 1.0).acos();
    // (the scapulohumeral rhythm: past the bind pose's hang (MakeHuman's A-pose, 0.69 rad out),
    // the blade turns upward by nearly half as much again as the arm rises, about 50° with the arm
    // overhead, and the collarbone lifts; the arm's own joint does the rest. As a rig shares a big
    // raise along its chain: no two bones the skin blends between end up far apart, which is what
    // ballooned the armpit and the lats into wings)
    let up = (rise - 0.69).max(0.0);
    let frontal = abd.abs() / (abd.abs() + flex.max(0.0) + 1e-3);
    let lift = (0.04 + 0.19 * up).min(0.48);
    let forward = (0.10 * flex.clamp(-0.4, 2.4)).clamp(-0.08, 0.24);
    let blade_abd = (0.12 + 0.50 * up * frontal).min(1.10);
    let blade_flex = ((0.16 * flex.clamp(-0.5, 2.85)).clamp(-0.08, 0.44) + 0.52 * up * (1.0 - frontal)).min(1.35);
    let clav = ry(&rx(&tr(&I4, sc[0], sc[1], sc[2]), -side * lift), side * forward);
    let tip = sub(acromion, sc);
    let scap = rz(&rx(&tr(&clav, tip[0], tip[1], tip[2]), -side * blade_abd), blade_flex);
    let to_joint = sub(gh, acromion);
    (clav, scap, world(&scap, to_joint))
}

/// How far out a pose's shoulder joints are, each side (see SHW).
fn shoulder_of(p: &Pose) -> f32 {
    if p[SHW] > 0.05 { p[SHW] } else { SHOULDER }
}

/// the neck's pivot, up the chest's bone
const NECK: f32 = 0.72;

/// A look, by inverse kinematics: the head turned and nodded so the eyes look at `target` (in
/// the world), within what a neck does (turned up to about 65° either way, nodded 30° down and
/// 35° up), as much as `k` (0..1) of the way from the pose's own. Not in a fall.
fn head_look(p: &mut Pose, spot: &Spot, rig_time: f32, height: f32, target: V3, k: f32) {
    if k <= 0.0 || p[FALL] != 0.0 {
        return;
    }
    let mut straight = *p;
    (straight[TURN], straight[NOD]) = (0.0, 0.0);
    let bones = world_bones(spot, &straight, rig_time, height);
    let neck = tr(&bones[B_TORSO], 0.0, NECK, 0.0);
    // (from the eyes: forward of the neck and up it)
    let d = sub(world(&invert(&neck), target), [0.11, 0.85 - NECK, 0.0]);
    let turn = (-d[2]).atan2(d[0]).clamp(-1.15, 1.15);
    let nod = d[1].atan2((d[0] * d[0] + d[2] * d[2]).sqrt()).clamp(-0.5, 0.6);
    p[TURN] += (turn - p[TURN]) * k;
    p[NOD] += (nod - p[NOD]) * k;
}

/// Arms going up for joy, as a person's do: `k` (0..1) of the way from `from` to `to`. The
/// shoulders lead, starting and stopping smoothly, going a touch past at the top and settling
/// back; the elbows lag, staying bent and opening on the way, so each arm rises in an arc, not a
/// swing on a straight stick. Everything else eases across.
fn arms_up(from: &Pose, to: &Pose, k: f32) -> Pose {
    let k = k.clamp(0.0, 1.0);
    let smoother = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let mut p = mix(from, to, ease(k));
    for (si, ei, ai) in [(SHL, ELL, ABL), (SHR, ELR, ABR)] {
        // (the arm comes up out to the side and forward together: both lead, both settle)
        let (rise, lift) = (to[si] - from[si], to[ai] - from[ai]);
        let up = (rise.max(lift) / 2.0).clamp(0.0, 1.0);
        let lead = smoother((k / 0.85).min(1.0));
        let over = 0.1 * up * bump(k, 0.62, 0.82, 1.0);
        p[si] = from[si] + rise * lead + if rise >= lift { over } else { 0.0 };
        p[ai] = from[ai] + lift * lead + if lift > rise { over } else { 0.0 };
        p[ei] = from[ei] + (to[ei] - from[ei]) * smoother(((k - 0.15) / 0.85).clamp(0.0, 1.0)) + 0.75 * up * (k * PI).sin();
    }
    p
}

/// how many ways of moving there are (see `between_blows`)
const MOVES: u8 = 8;

/// How a fighter moves between blows, sizing the other up and trying to confuse them: each
/// collaborator their own way (`moves`), as big as theirs (`sway`), at their own rhythm (`tempo`).
/// `t` is the time, `f` how free they are to (none while striking, hit or down), `face` which way
/// they face along x. Moves their place (x along the line between them, z across it) and their
/// pose. 0 the stalker, shuffling in and out with a dip now and then; 1 the bobber, bobbing up
/// and down; 2 the slider, stepping side to side across the line; 3 the bouncer, bouncing on the
/// toes with quick little shuffles; 4 the rocker, rocking in and out, leaning into it; 5 the
/// feinter, still, then a twitch of a jab and a dip; 6 the circler, circling them; 7 the weaver,
/// weaving low side to side.
fn between_blows(style: u8, sway: f32, tempo: f32, t: f32, f: f32, face: f32, x: &mut f32, z: &mut f32, p: &mut Pose) {
    if f <= 0.0 {
        return;
    }
    let a = f * sway;
    let t = t * tempo;
    match style % MOVES {
        1 => {
            let b = 0.5 + 0.5 * (t * 3.2).sin();
            p[CROUCH] += a * 0.2 * b;
            p[LEAN] += a * 0.08 * b;
            *x += face * a * 0.06 * (t * 0.8).sin();
            p[TWIST] += a * 0.08 * (t * 1.6).sin();
        }
        2 => {
            *z += a * 0.32 * (t * 0.75).sin();
            *x += face * a * 0.05 * (t * 1.5).sin();
            p[TWIST] += a * 0.12 * (t * 0.75).cos();
            p[CROUCH] += a * 0.05 * (t * 1.5).sin().abs();
        }
        3 => {
            p[Y] += a * 0.035 * (t * 4.6).sin().abs();
            *x += face * a * 0.1 * (t * 2.3).sin();
            p[TWIST] += a * 0.1 * (t * 2.3).cos();
        }
        4 => {
            let r = (t * 0.85).sin();
            *x += face * a * 0.24 * r;
            p[LEAN] += a * 0.16 * (t * 0.85 + 0.5).sin();
            p[CROUCH] += a * 0.06 * (0.5 - 0.5 * r);
        }
        5 => {
            // (every couple of seconds a feint: half a jab, a shoulder dip, a little step in)
            let u = (t / 2.4).fract();
            let feint = bump(u, 0.72, 0.8, 0.92);
            p[SHR] += a * 0.7 * feint;
            p[ELR] -= a * 0.9 * feint;
            p[LEAN] += a * 0.15 * feint;
            p[CROUCH] += a * 0.12 * bump(u, 0.3, 0.38, 0.5);
            *x += face * a * 0.08 * feint;
        }
        6 => {
            *x += face * a * 0.12 * (t * 0.6).cos();
            *z += a * 0.28 * (t * 0.6).sin();
            p[TWIST] += a * 0.06 * (t * 0.6).cos();
        }
        7 => {
            let w = (t * 1.3).sin();
            *z += a * 0.14 * w;
            p[TWIST] += a * 0.28 * w;
            p[LEAN] += a * 0.14 * w.abs();
            p[CROUCH] += a * (0.12 + 0.12 * w.abs());
        }
        _ => {
            let dip = (t * 1.6).sin().max(0.0).powi(4);
            *x += face * a * 0.14 * (t * 0.9).sin();
            p[CROUCH] += a * 0.34 * dip;
            p[LEAN] += a * (0.09 * (t * 1.6).sin() + 0.2 * dip);
            p[TWIST] += a * 0.16 * (t * 1.1).sin();
            p[SHL] += a * 0.18 * dip;
            p[SHR] += a * 0.18 * dip;
        }
    }
}

/// How a fighter comes in from their corner at a round's start, their own way (their `moves`):
/// `k` 0..1 of the way in, `side` which side of the line their curve swings to. Gives how far in
/// they are, how far off the line, and moves their pose.
fn walk_in(style: u8, k: f32, side: f32, p: &mut Pose) -> (f32, f32) {
    let k = k.clamp(0.0, 1.0);
    let arc = (k * PI).sin();
    // Keep a natural athletic knee bend during the walk-in (never straightening/locking the knees)
    let upright = arc * (1.0 - ease(((k - 0.72) / 0.28).clamp(0.0, 1.0)));
    match style % MOVES {
        // 0: composed stalk — steady, upright, hands rising into guard as they arrive
        0 => {
            p[LEAN] += 0.06 * arc;
            p[SHL] -= 0.25 * upright;
            p[SHR] -= 0.25 * upright;
            (ease(k), 0.0)
        }
        // 1: boxer's shoulder roll — smooth 2-beat torso sway & rhythm
        1 => {
            let sway = (k * 2.0 * PI).sin() * arc;
            p[TWIST] += 0.18 * sway;
            p[SHL] += 0.14 * sway;
            p[SHR] -= 0.14 * sway;
            (ease(k), 0.0)
        }
        // 2: curved ring-cut — clean arc with torso angled into the turn
        2 => {
            p[TWIST] -= side * 0.16 * arc;
            (ease(k), side * 0.45 * arc)
        }
        // 3: loose swagger — relaxed arms swinging lower, snapping up into guard at the mark
        3 => {
            p[SHL] -= 0.55 * upright;
            p[SHR] -= 0.55 * upright;
            p[ELL] -= 0.65 * upright;
            p[ELR] -= 0.65 * upright;
            p[TWIST] += 0.14 * (k * 2.0 * PI).sin() * upright;
            (ease(k), 0.0)
        }
        // 4: slow-then-surge swagger — unhurried stroll, brief pause leaning back, then closes in
        4 => {
            p[LEAN] -= 0.11 * arc;
            p[SHL] -= 0.35 * upright;
            p[SHR] -= 0.35 * upright;
            (0.6 * ease((k / 0.48).min(1.0)) + 0.4 * ease(((k - 0.64) / 0.36).max(0.0)), 0.0)
        }
        // 5: brisk entry + crisp jab feint on arrival
        5 => {
            let feint = bump(k, 0.7, 0.8, 0.95);
            p[SHR] += 0.7 * feint;
            p[ELR] -= 0.9 * feint;
            (ease((k / 0.7).min(1.0)), 0.0)
        }
        // 6: wide prowling arc — heavyweight circling to center
        6 => {
            p[LEAN] += 0.05 * arc;
            p[TWIST] -= side * 0.18 * arc;
            (ease(k), side * 0.72 * arc)
        }
        // 7: smooth boxing slip-and-weave approach
        7 => {
            let weave = (k * 2.0 * PI).sin() * arc;
            p[TWIST] += 0.22 * weave;
            p[LEAN] += 0.08 * arc;
            (ease(k), side * 0.18 * weave)
        }
        _ => (ease(k), 0.0),
    }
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
    // (unhurried: joy that lasts, not a twitch)
    let q = (c - 1.4).max(0.0) * tempo * 0.65;
    let on = ease(((c - 1.4) / 0.9).clamp(0.0, 1.0));
    let tau = std::f32::consts::TAU;
    match style % VICTORIES {
        1 => {
            set(&mut p, &[(SHL, 0.5), (ABL, 2.45), (ELL, 0.25), (SHR, 0.5), (ABR, 2.45), (ELR, 0.25), (LEAN, -0.12), (CROUCH, 0.0), (HIPL, 0.1), (HIPR, -0.1), (KNL, 0.0), (KNR, 0.0)]);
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
            p[ABL] += on * 0.2 * air;
            p[ABR] += on * 0.2 * air;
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
            set(&mut p, &[(SHR, 0.7), (ABR, 2.45), (ELR, 0.05), (SHL, 1.2), (ELL, 2.4), (LEAN, -0.22), (CROUCH, 0.02), (HIPL, 0.4), (KNL, -0.12), (HIPR, -0.2), (KNR, 0.0)]);
            // (held, swaying a little, the pointing arm stabbing upward now and then)
            p[TWIST] += on * 0.15 * (q * 1.4).sin();
            p[ABR] += on * 0.18 * bump((q / 1.6).fract(), 0.0, 0.1, 0.3);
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
            set(&mut p, &[(SHL, 0.75), (ABL, 2.2), (ELL, 1.3), (SHR, 0.75), (ABR, 2.2), (ELR, 1.3), (LEAN, -0.1), (CROUCH, 0.05), (HIPL, 0.2), (KNL, -0.2), (HIPR, -0.1), (KNR, -0.15)]);
            // (pushing up on the beat, the elbows out, the knees bouncing with it)
            let push = (q * 2.2 * PI).sin().abs();
            p[ELL] -= on * 1.1 * push;
            p[ELR] -= on * 1.1 * push;
            p[ABL] += on * 0.25 * push;
            p[ABR] += on * 0.25 * push;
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
            p[ABR] += on * 0.2 * pump;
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
        for (a, b) in [(SHL, SHR), (ELL, ELR), (ABL, ABR), (HIPL, HIPR), (KNL, KNR)] {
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
    // (the arms: [shoulder angle, its speed, elbow angle, its speed, slide], left and right)
    let mut arms = [[from[SHL], 0.0f32, from[ELL], 0.0f32, 0.0f32], [from[SHR], 0.0, from[ELR], 0.0, 0.0]];
    // (the legs: [hip angle, its speed, knee angle, its speed], left and right — ragdoll pendulums
    // under gravity so thighs, knees, and calves buckle during the fall and flop flat onto the floor)
    let mut legs = [[from[HIPL], 0.0f32, from[KNL], 0.0f32], [from[HIPR], 0.0, from[KNR], 0.0]];
    // (the head: [nod, v_nod], falling back onto the floor with a thud/bounce)
    let (mut head_nod, mut v_head) = (from[NOD], 0.0f32);
    const ARM_G: [f32; 2] = [30.0, 27.0]; // (g over the arm's length: a quick fall)
    const FORE_G: f32 = 44.0;
    const ARM_DAMP: f32 = 3.2;
    const LEG_G: [f32; 2] = [24.0, 22.0];
    const SHIN_G: f32 = 34.0;
    const LEG_DAMP: f32 = 3.6;
    // Cap integration at 2.6 s (settled by then) and early-exit once all springs & limbs are at rest
    for _ in 0..((t.clamp(0.0, 2.6) / DT) as usize) {
        if down
            && w == 0.0
            && springs.iter().all(|s| s.0.abs() < 1e-4 && s.1.abs() < 1e-3)
            && arms.iter().all(|a| a[1].abs() < 1e-3 && a[3].abs() < 1e-3 && a[4] == 0.0)
            && legs.iter().all(|l| l[1].abs() < 1e-3 && l[3].abs() < 1e-3)
            && v_head.abs() < 1e-3
        {
            break;
        }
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
            v_head -= hit * 1.4;
            for (side, leg) in legs.iter_mut().enumerate() {
                leg[1] += hit * if side == 0 { 0.9 } else { 0.65 };
                leg[3] -= hit * if side == 0 { 1.1 } else { 0.85 };
            }
            acc = -hit / DT * 0.02;
        }
        for sp in springs.iter_mut() {
            let a = -sp.2 * sp.0 - sp.3 * sp.1 - sp.4 * acc;
            sp.1 += a * DT;
            sp.0 += sp.1 * DT;
        }
        // Head ragdoll: drops back under gravity onto the floor and settles flush
        let a_head = -32.0 * (head_nod + th - PI * 0.5).sin() - 0.35 * acc - 4.8 * v_head;
        v_head += a_head * DT;
        head_nod += v_head * DT;
        let head_floor = -0.22f32;
        if head_nod < head_floor {
            head_nod = head_floor;
            v_head = -v_head * 0.22;
        } else if head_nod > 0.45 {
            head_nod = 0.45;
            v_head = -v_head * 0.2;
        }
        // Legs ragdoll: thighs and shins fall under gravity and settle flat onto the floor
        let lying = th > 0.6;
        let leg_floor = (PI * 0.5 - th).max(0.0);
        for (side, leg) in legs.iter_mut().enumerate() {
            let [mut h, mut vh, mut kn, mut vkn] = *leg;
            // Thigh pendulum: in hip frame, lying flat on the floor is h = leg_floor (~0.07 at LIE)
            let ah = -LEG_G[side] * (h - leg_floor).sin() - 0.45 * acc - LEG_DAMP * vh;
            vh += ah * DT;
            h += vh * DT;
            if lying && h < leg_floor - 0.04 {
                h = leg_floor - 0.04;
                vh = -vh * 0.20;
            }
            h = h.clamp(-0.35, 1.35);
            // Shin pendulum: knee bends backward (kn <= 0); gravity pulls calf & heel down onto floor
            let shin_err = h + kn - leg_floor;
            let akn = -SHIN_G * shin_err.sin() - 0.35 * acc - LEG_DAMP * 1.2 * vkn;
            vkn += akn * DT;
            kn += vkn * DT;
            // Knee joint cannot hyperextend past 0.0; floor stops shin from dipping below leg_floor
            let kn_min = (leg_floor - h - 0.05).max(-1.65);
            if kn > 0.0 {
                kn = 0.0;
                vkn = -vkn * 0.18;
            } else if lying && kn < kn_min {
                kn = kn_min;
                vkn = -vkn * 0.20;
            }
            *leg = [h, vh, kn, vkn];
        }
        // the arms. In the torso's frame an arm at shoulder angle a points (sin a, −cos a) (0 hangs
        // along the body, more raises it forward); with the body tipped back by θ, down is
        // (−sin θ, −cos θ) there, so gravity swings it towards a = −θ: a'' = −g/L·sin(a + θ), and
        // the forearm's weight pulls on it too (a double pendulum, roughly). The body's swing
        // throws them the other way (−θ''). Once it's lying the floor stops an arm on either side
        // of the shoulder: along the body (a + θ ≥ π/2) or above the head (a + θ ≤ 3π/2); the
        // forearm the same, about an elbow that bends 0.05 to 2.5.
        let (lo, hi) = (PI / 2.0 - th - 0.08, 1.5 * PI - th + 0.08);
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
    // Compensate for LIE = 1.5 vs pi/2 so the entire spine lies flat on the floor
    lying[LEAN] = -0.075;
    lying[HIPL] = 0.05;
    lying[KNL] = -0.04;
    lying[HIPR] = 0.03;
    lying[KNR] = -0.02;
    let mut p = mix(from, &lying, ease(u));
    p[FALL] = -th;
    // Ragdoll legs: buckle during the fall, then flop flat onto the floor
    let buckle = bump(u, 0.0, 0.35, 0.85);
    p[HIPL] = legs[0][0] + 0.25 * buckle;
    p[KNL] = (legs[0][2] - 0.55 * buckle).clamp(-1.65, 0.0);
    p[HIPR] = legs[1][0] + 0.18 * buckle;
    p[KNR] = (legs[1][2] - 0.42 * buckle).clamp(-1.65, 0.0);
    // Ragdoll arms: limp, splaying naturally outward as they hit the floor
    p[SHL] = arms[0][0];
    p[ELL] = arms[0][2];
    p[SHR] = arms[1][0];
    p[ELR] = arms[1][2];
    let sprawl = ease(((th - 0.5) / (LIE - 0.5)).clamp(0.0, 1.0));
    p[ABL] += 0.34 * sprawl;
    p[ABR] += 0.50 * sprawl;
    // Ragdoll head: drops back onto the floor and lolls slightly to one side
    p[NOD] = head_nod;
    p[TURN] = from[TURN] * (1.0 - sprawl) + 0.26 * sprawl;
    p[TILT] = from[TILT] * (1.0 - sprawl) + 0.14 * sprawl;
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
    /// 0 sleeveless gi, 1 full gi, 2 T-shirt and cargo trousers, 3 hoodie and jeans,
    /// 4 boxer's trunks, 5 tracksuit
    pub outfit: u8,
    /// 0 boxing gloves, 2 bare fists (bare knuckles)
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
    /// their body as MakeHuman's sliders make it (see fighter_mh.rs)
    pub body: BodyShape,
    /// how they move between blows and come in at a round's start (see `MOVES`), and how big
    pub moves: u8,
    pub sway: f32,
    /// how they celebrate a win (see [`victory`]), how fast, and with which arm leading
    pub victory: u8,
    pub tempo: f32,
    pub lefty: bool,
    /// their martial-arts fighting style (derived from their git history in `Game::look_of`)
    pub style: FightStyle,
}

/// A fighter's body on MakeHuman's sliders, before their own age, muscle, weight and height: the
/// gender slider at male for everyone (one build for all: no one's gender is guessed from their name),
/// muscle and weight above average, MakeHuman's own ethnic mix.
pub const FIGHTER_BODY: BodyShape = BodyShape { age: 25.0, gender: 1.0, muscle: 0.9, weight: 0.6, height: 0.5, african: 1.0 / 3.0, asian: 1.0 / 3.0, caucasian: 1.0 / 3.0, face: 0 };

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
        robot: false, agent: false, elite: false, body: FIGHTER_BODY, moves: 0, sway: 1.0, victory: 0, tempo: 1.0, lefty: false, style: FightStyle::Boxer,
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
    // (boxing gloves or bare knuckles, half and half)
    let mut hands = [0u8, 2][choose(11, 2)];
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
    let height = if robot { 0.95 + pick(19) * 0.17 } else { 0.91 + pick(19) * 0.17 };
    let bulk = 0.86 + pick(20) * pick(21).max(0.4) * 0.5;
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
        height,
        bulk,
        robot_head: choose(22, 4) as u8,
        robot,
        agent: is_agent(name),
        elite: false,
        // (MakeHuman's sliders: everyone's gender the same, male (no one's is guessed
        // from their name); their own age, 25 to 60; muscle well above average, as a fighter's;
        // weight from their bulk; height from theirs; the ethnic mix MakeHuman's default)
        body: BodyShape {
            age: 25.0 + pick(27) * 35.0,
            muscle: 0.88 + pick(26) * 0.12,
            weight: 0.36 + ((bulk - 0.86) / 0.3).clamp(0.0, 1.0) * 0.32,
            height: 0.3 + ((height - 0.91) / 0.17).clamp(0.0, 1.0) * 0.4,
            // (each face its own: MakeHuman's ethnic mix at random, not from the name's look or
            // the skin's colour, and a mix of its face modifiers, see `face_mix`)
            // (one of them usually leading: an even mix of the three is everyone's average face)
            african: 0.2 + pick(31).powf(1.5),
            asian: 0.2 + pick(32).powf(1.5),
            caucasian: 0.2 + pick(33).powf(1.5),
            face: 1 + (h ^ 0x5EED_FACE) % 0xFFFF_FFFE,
            ..FIGHTER_BODY
        },
        moves: choose(28, MOVES as usize) as u8,
        sway: 0.75 + pick(29) * 0.5,
        victory: choose(23, VICTORIES as usize) as u8,
        tempo: 0.85 + pick(24) * 0.35,
        lefty: pick(25) < 0.5,
        style: FightStyle::from_u8(choose(30, 6) as u8),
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
    /// 0 = closed fist, 1 = open splayed hands with palms facing forward (Force Push / energy blasts)
    palm: f32,
    /// the fat's jiggle, each region's offset in its bone's own frame (the belly's, then each
    /// thigh's; see `Jiggle`)
    jiggle: [V3; 3],
}

/// Fat jiggling: a region's flesh (the belly, a thigh) on a damped spring to the bone it rides on,
/// lagging as the body speeds up, stops and lands, swinging back and settling: how far it's off
/// now (in the world), how fast it's going, and where the bone's point was and how fast it went
/// last frame.
#[derive(Clone, Copy, Debug, Default)]
struct Jiggle {
    off: V3,
    vel: V3,
    last: Option<(V3, V3)>,
}

impl Jiggle {
    /// A frame of `dt` with the bone's point now at `at`: its spring (`hz`, `damp` of critical)
    /// pulled by how the point sped up. A jump (the scrubber, a cut) starts it still.
    fn step(&mut self, at: V3, dt: f32, hz: f32, damp: f32) -> V3 {
        if dt <= 0.0 {
            return self.off;
        }
        let Some((p0, v0)) = self.last else {
            self.last = Some((at, [0.0; 3]));
            return self.off;
        };
        let v = mul3(sub(at, p0), 1.0 / dt);
        if len3(v) > 12.0 {
            *self = Jiggle { last: Some((at, [0.0; 3])), ..Default::default() };
            return self.off;
        }
        let acc = mul3(sub(v, v0), 1.0 / dt);
        self.last = Some((at, v));
        let w = 2.0 * PI * hz;
        // (a few small steps: stiff springs and a long frame)
        let n = (dt / (1.0 / 240.0)).ceil().clamp(1.0, 8.0) as usize;
        let h = dt / n as f32;
        for _ in 0..n {
            let a = sub(sub(mul3(self.off, -w * w), mul3(self.vel, 2.0 * damp * w)), acc);
            self.vel = add3(self.vel, mul3(a, h));
            self.off = add3(self.off, mul3(self.vel, h));
        }
        // (flesh only goes so far)
        let l = len3(self.off);
        if l > 0.04 {
            self.off = mul3(self.off, 0.04 / l);
            self.vel = mul3(self.vel, 0.5);
        }
        self.off
    }
}

/// The flesh's activations, sent in the fighter's FLESH_SLOT: 0 the belly bent forward (leaning in,
/// crouching), 1 the back arched (leaning back), 2 the chin down, 3 the head back; then the fat's
/// jiggle, each region's offset in its bone's frame (4-6 the belly's, 8-10 the left thigh's, 12-14
/// the right's).
fn flesh(p: &Pose, jiggle: &[V3; 3]) -> M4 {
    let c = |v: f32| v.clamp(0.0, 1.0);
    let mut d = [0.0f32; 16];
    d[0] = c(p[LEAN] * 1.5 + p[CROUCH] * 0.9);
    d[1] = c(-p[LEAN] * 1.8);
    d[2] = c(-p[NOD] * 2.2);
    d[3] = c(p[NOD] * 2.2);
    for (k, j) in jiggle.iter().enumerate() {
        d[4 + 4 * k..7 + 4 * k].copy_from_slice(j);
    }
    d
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

/// Where the chest bends on the abdomen (above the hip, the bottom of the ribs), and how much of a
/// lean and of a twist the abdomen takes
const RIBS: f32 = 0.2;
const BELLY_SHARE: f32 = 0.45;
const BELLY_TWIST: f32 = 0.4;
/// Where the head nods on the neck (above the hip: the base of the skull), and how much of a nod,
/// turn or tilt the neck takes
const SKULL: f32 = NECK + 0.08;
const NECK_SHARE: f32 = 0.4;

fn rig_bones(pose: &Pose, rig_time: f32, height: f32) -> [M4; BONES] {
    let alive = 1.0 - pose[FALL].abs().min(1.0);
    let bob = ((rig_time * 2.1).sin() * 0.011 + (rig_time * 4.2 + 0.7).sin() * 0.005) * alive;
    let hip_y = 0.98 - pose[CROUCH] * 0.5 + pose[Y] + bob;
    let mut root = sc(&I4, height, height, height);
    if pose[FALL] != 0.0 {
        // (a fall pivots on the heels; lying, the body rests on its back, not through the floor)
        let f = (pose[FALL].abs() / 1.5).min(1.2);
        root = tr(&root, 0.0, 0.11 * f * f, 0.0);
        root = rz(&root, -pose[FALL]);
    }
    let hip = tr(&root, 0.0, hip_y, 0.0);
    // Subtle organic breathing lift + pelvic counter-tilt into torso
    let breath = (rig_time * 1.85).sin() * 0.012 * alive;
    // (the spine bends through the back: the abdomen, at the pelvis, takes part of the lean and the
    // twist; the chest, at the bottom of the ribs, the rest)
    let (lean, twist) = (-pose[LEAN] - breath, pose[TWIST]);
    let belly = ry(&rz(&hip, lean * BELLY_SHARE), twist * BELLY_TWIST);
    let torso = tr(&ry(&rz(&tr(&belly, 0.0, RIBS, 0.0), lean * (1.0 - BELLY_SHARE)), twist * (1.0 - BELLY_TWIST)), 0.0, -RIBS, 0.0);
    let mut b = [I4; BONES];
    b[B_HIP] = hip;
    b[B_BELLY] = belly;
    b[B_TORSO] = torso;
    // (the head turns, nods and tilts through the neck: the neck, at its base, takes part; the
    // head, at the top of it, the rest)
    let neck = tr(&rx(&rz(&ry(&tr(&torso, 0.0, NECK, 0.0), pose[TURN] * NECK_SHARE), pose[NOD] * NECK_SHARE), -pose[TILT] * NECK_SHARE), 0.0, -NECK, 0.0);
    b[B_NECK] = neck;
    let head = tr(&rx(&rz(&ry(&tr(&neck, 0.0, SKULL, 0.0), pose[TURN] * (1.0 - NECK_SHARE)), pose[NOD] * (1.0 - NECK_SHARE)), -pose[TILT] * (1.0 - NECK_SHARE)), 0.03, 0.84 - SKULL, 0.0);
    b[B_HEAD] = head;
    // (the face: the jaw dropping about its hinge, below the ears; the mouth's corners up and back
    // (a smile) or down and out (a grimace); the brows up, or down and in (knitted))
    let hinge = [0.01f32, -0.04, 0.0];
    b[B_JAW] = tr(&rz(&tr(&head, hinge[0], hinge[1], hinge[2]), -0.3 * pose[JAW].clamp(0.0, 1.0)), -hinge[0], -hinge[1], -hinge[2]);
    for (i, side) in [(0usize, -1.0f32), (1, 1.0)] {
        let s = pose[SMILE].clamp(-1.0, 1.0);
        // (a smile spreads the mouth more than it lifts it: lifted far, the corners rose past the
        // gums and the mouth's dark inside showed; the upper lip's own lift is a shape, driver 14)
        let corner = if s >= 0.0 { [-0.005 * s, 0.006 * s, side * 0.011 * s] } else { [0.0, 0.01 * s, -side * 0.007 * s] };
        b[B_MOUTH[i]] = tr(&head, corner[0], corner[1], corner[2]);
        let w = pose[BROW].clamp(-1.0, 1.0);
        b[B_BROW[i]] = tr(&head, 0.004 * w, 0.017 * w, side * 0.008 * w.min(0.0));
    }
    for (i, (z, hi, ki)) in [(-0.12f32, HIPL, KNL), (0.12, HIPR, KNR)].into_iter().enumerate() {
        let (h, kn) = (pose[hi], pose[ki]);
        let thigh = rz(&tr(&hip, 0.0, 0.0, z), h);
        let shin = rz(&tr(&thigh, 0.0, -THIGH, 0.0), kn);
        let (fx, fy) = ankle_at(h, kn);
        let above = hip_y + fy - ANKLE_UP;
        let flat = 1.0 - ((above - 0.08) / 0.2).clamp(0.0, 1.0);
        // Natural heel-strike / toe-off ankle roll when a foot is swinging just above the floor
        let swing = ((above - 0.012) / 0.07).clamp(0.0, 1.0) * flat;
        let roll = (fx * 0.9).clamp(-0.24, 0.22) * swing;
        // Enforce anatomical ankle ROM: if the shin tilts too far past flat (deep lunge/crouch),
        // clamp dorsiflexion so the foot rolls onto its toes instead of snapping past 25°!
        let ankle_rot = (-(h + kn) * flat + roll).clamp(-MAX_PLANTARFLEX, MAX_DORSIFLEX);
        b[B_THIGH[i]] = thigh;
        b[B_SHIN[i]] = shin;
        b[B_FOOT[i]] = rz(&tr(&shin, 0.0, -SHIN, 0.0), ankle_rot);
    }
    let shw = shoulder_of(pose);
    for (i, (z, si, ei, ai)) in [(-shw, SHL, ELL, ABL), (shw, SHR, ELR, ABR)].into_iter().enumerate() {
        let side = z.signum();
        // (out to its own side: the left arm towards -z)
        let out = -side * pose[ai];
        // the collarbone and the shoulder blade, turned with the arm; the arm's joint at their end
        let (clav, scap, joint) = shoulder_rhythm(shw, side, pose[si], pose[ai]);
        b[B_CLAV[i]] = mul(&torso, &clav);
        b[B_SCAP[i]] = mul(&torso, &scap);
        // (the arm's direction as posed, from the joint wherever the shoulder has carried it)
        let _ = out;
        let upper = mul(&tr(&torso, joint[0], joint[1], joint[2]), &arm_swing(side, pose[si], pose[ai]));
        b[B_UPPER[i]] = upper;
        b[B_FORE[i]] = rz(&tr(&upper, 0.0, -0.29, 0.0), pose[ei]);
    }
    if pose[FALL] != 0.0 {
        ground_resolve(&mut b, pose, height);
    }
    b
}

/// Rodrigues rotation matrix around an arbitrary unit world axis `u` passing through pivot `p`.
fn rot_axis_around(p: V3, u: V3, ang: f32) -> M4 {
    let (s, c) = ang.sin_cos();
    let t = 1.0 - c;
    let (x, y, z) = (u[0], u[1], u[2]);
    let r = [
        t * x * x + c,     t * x * y + s * z, t * x * z - s * y, 0.0,
        t * x * y - s * z, t * y * y + c,     t * y * z + s * x, 0.0,
        t * x * z + s * y, t * y * z - s * x, t * z * z + c,     0.0,
        0.0,               0.0,               0.0,               1.0,
    ];
    tr(&mul(&tr(&I4, p[0], p[1], p[2]), &r), -p[0], -p[1], -p[2])
}

/// Computes a 3D hinge rotation about `pivot` that raises or lowers `tip` to target height `target_y`.
fn limb_ground_rot(pivot: V3, tip: V3, target_y: f32) -> Option<M4> {
    let v = sub(tip, pivot);
    let len = len3(v);
    if len < 0.05 {
        return None;
    }
    let horiz = [v[0], 0.0, v[2]];
    let hlen = len3(horiz);
    if hlen < 0.02 {
        return None;
    }
    let axis = norm(cross(v, [0.0, 1.0, 0.0]));
    let cur_sin = (v[1] / len).clamp(-0.98, 0.98);
    let des_sin = ((target_y - pivot[1]) / len).clamp(-0.98, 0.98);
    let ang = des_sin.asin() - cur_sin.asin();
    if ang.abs() < 1e-4 {
        return None;
    }
    Some(rot_axis_around(pivot, axis, ang))
}

/// Real ground-plane (y = 0) collision & full-body ragdoll settlement for a falling or defeated body:
/// 1. Seats the core body (pelvis, upper back, skull, knees, heels/feet) flush onto y = 0.
/// 2. When lying on the floor, pitches the spine, head, arms (elbows & hands), and legs (knees &
///    heels) in 3D about their anatomical joints so EVERY part impacts and rests cleanly on y = 0
///    with zero floating limbs and zero floor penetration.
fn ground_resolve(b: &mut [M4; BONES], pose: &Pose, height: f32) {
    let core_contacts: [(usize, V3, f32); 10] = [
        (B_HIP, [-0.05, 0.0, 0.0], 0.11 * height),
        (B_TORSO, [-0.07, 0.48, -0.14], 0.095 * height),
        (B_TORSO, [-0.07, 0.48, 0.14], 0.095 * height),
        (B_HEAD, [-0.02, 0.04, 0.0], 0.105 * height),
        (B_SHIN[0], [0.0, 0.0, 0.0], 0.068 * height),
        (B_SHIN[1], [0.0, 0.0, 0.0], 0.068 * height),
        (B_FOOT[0], [-0.02, -0.04, 0.0], 0.055 * height),
        (B_FOOT[1], [-0.02, -0.04, 0.0], 0.055 * height),
        (B_FOOT[0], [0.12, -0.05, 0.0], 0.045 * height),
        (B_FOOT[1], [0.12, -0.05, 0.0], 0.045 * height),
    ];
    let mut min_y = f32::INFINITY;
    for &(bone, loc, rad) in &core_contacts {
        min_y = min_y.min(world(&b[bone], loc)[1] - rad);
    }
    let dy = if min_y < 0.0 || (pose[FALL].abs() > 0.45 && pose[Y] < 0.08) {
        -min_y
    } else {
        0.0
    };
    if dy.abs() > 1e-5 {
        for m in b.iter_mut() {
            m[13] += dy;
        }
    }

    // How settled the body is on the floor (0 while falling, 1 once lying flat)
    let settle = if pose[Y] < 0.08 {
        ((pose[FALL].abs() - 1.05) / 0.42).clamp(0.0, 1.0)
    } else {
        0.0
    };

    // 2. Settle upper torso / shoulders flat onto y = 0 when lying so the back never hovers
    if settle > 0.0 {
        let hip_p = world(&b[B_HIP], [0.0; 3]);
        let sh_l = world(&b[B_TORSO], [-0.07, 0.48, -0.14]);
        let sh_r = world(&b[B_TORSO], [-0.07, 0.48, 0.14]);
        let sh_mid = [(sh_l[0] + sh_r[0]) * 0.5, sh_l[1].min(sh_r[1]), (sh_l[2] + sh_r[2]) * 0.5];
        let sh_rad = 0.095 * height;
        let gap = sh_mid[1] - sh_rad;
        if gap > 0.004 {
            let target_y = sh_mid[1] - gap * settle;
            if let Some(rot) = limb_ground_rot(hip_p, sh_mid, target_y) {
                for &idx in &[
                    B_BELLY, B_TORSO, B_NECK, B_HEAD, B_JAW,
                    B_MOUTH[0], B_MOUTH[1], B_BROW[0], B_BROW[1],
                    B_CLAV[0], B_CLAV[1], B_SCAP[0], B_SCAP[1],
                    B_UPPER[0], B_UPPER[1], B_FORE[0], B_FORE[1],
                ] {
                    b[idx] = mul(&rot, &b[idx]);
                }
            }
        }
        // Settle the back of the head onto y = 0 so the skull rests directly on the floor
        let neck_p = world(&b[B_NECK], [0.0, NECK, 0.0]);
        let skull_p = world(&b[B_HEAD], [-0.02, 0.04, 0.0]);
        let skull_rad = 0.105 * height;
        let h_gap = skull_p[1] - skull_rad;
        if h_gap < 0.0 || h_gap > 0.004 {
            let target_y = if h_gap < 0.0 { skull_rad } else { skull_p[1] - h_gap * settle };
            if let Some(rot) = limb_ground_rot(neck_p, skull_p, target_y) {
                for &idx in &[B_NECK, B_HEAD, B_JAW, B_MOUTH[0], B_MOUTH[1], B_BROW[0], B_BROW[1]] {
                    b[idx] = mul(&rot, &b[idx]);
                }
            }
        }
    }

    // 3. Per-arm 3D ground collision & floor settlement (works for splayed & overhead arms alike!)
    for i in 0..2 {
        let sh_p = world(&b[B_UPPER[i]], [0.0; 3]);
        let el_p = world(&b[B_FORE[i]], [0.0; 3]);
        let el_rad = 0.055 * height;
        let el_gap = el_p[1] - el_rad;
        if el_gap < 0.0 || (settle > 0.0 && el_gap > 0.003) {
            let target_y = if el_gap < 0.0 { el_rad } else { el_p[1] - el_gap * settle };
            if let Some(rot) = limb_ground_rot(sh_p, el_p, target_y) {
                b[B_UPPER[i]] = mul(&rot, &b[B_UPPER[i]]);
                b[B_FORE[i]] = mul(&rot, &b[B_FORE[i]]);
            }
        }
        let el_p = world(&b[B_FORE[i]], [0.0; 3]);
        let hand_p = world(&b[B_FORE[i]], [0.0, -0.29, 0.0]);
        let hand_rad = 0.058 * height;
        let hand_gap = hand_p[1] - hand_rad;
        if hand_gap < 0.0 || (settle > 0.0 && hand_gap > 0.003) {
            let target_y = if hand_gap < 0.0 { hand_rad } else { hand_p[1] - hand_gap * settle };
            if let Some(rot) = limb_ground_rot(el_p, hand_p, target_y) {
                b[B_FORE[i]] = mul(&rot, &b[B_FORE[i]]);
            }
        }
    }

    // 4. Per-leg 3D ground collision & floor settlement (knees, calves, and heels rest flat on y = 0!)
    for i in 0..2 {
        let hip_p = world(&b[B_THIGH[i]], [0.0; 3]);
        let kn_p = world(&b[B_SHIN[i]], [0.0; 3]);
        let kn_rad = 0.070 * height;
        let kn_gap = kn_p[1] - kn_rad;
        if kn_gap < 0.0 || (settle > 0.0 && kn_gap > 0.003) {
            let target_y = if kn_gap < 0.0 { kn_rad } else { kn_p[1] - kn_gap * settle };
            if let Some(rot) = limb_ground_rot(hip_p, kn_p, target_y) {
                b[B_THIGH[i]] = mul(&rot, &b[B_THIGH[i]]);
                b[B_SHIN[i]] = mul(&rot, &b[B_SHIN[i]]);
                b[B_FOOT[i]] = mul(&rot, &b[B_FOOT[i]]);
            }
        }
        let kn_p = world(&b[B_SHIN[i]], [0.0; 3]);
        let heel_p = world(&b[B_FOOT[i]], [-0.02, -0.04, 0.0]);
        let heel_rad = 0.055 * height;
        let heel_gap = heel_p[1] - heel_rad;
        if heel_gap < 0.0 || (settle > 0.0 && heel_gap > 0.003) {
            let target_y = if heel_gap < 0.0 { heel_rad } else { heel_p[1] - heel_gap * settle };
            if let Some(rot) = limb_ground_rot(kn_p, heel_p, target_y) {
                b[B_SHIN[i]] = mul(&rot, &b[B_SHIN[i]]);
                b[B_FOOT[i]] = mul(&rot, &b[B_FOOT[i]]);
            }
        }
    }

    // 5. Final safety pass: ensure even after limb resolution no contact point dips below y = 0
    let mut final_min = 0.0f32;
    for &(bone, loc, rad) in &core_contacts {
        final_min = final_min.min(world(&b[bone], loc)[1] - rad);
    }
    for i in 0..2 {
        final_min = final_min.min(world(&b[B_FORE[i]], [0.0; 3])[1] - 0.055 * height);
        final_min = final_min.min(world(&b[B_FORE[i]], [0.0, -0.29, 0.0])[1] - 0.058 * height);
    }
    if final_min < 0.0 {
        for m in b.iter_mut() {
            m[13] -= final_min;
        }
    }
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
                s.bones[k * BONE_SLOTS + i] = dual_quat(&mul(&r.local[i], &mesh.bind_inv[i]));
            }
            // (and how far each joint/muscle group that drives a GPU blend shape is active)
            s.bones[k * BONE_SLOTS + CORR_SLOT] = drivers(pose, o.palm, o.time);
            // (and the flesh: the folds the correctives don't make, and the fat's jiggle)
            s.bones[k * BONE_SLOTS + FLESH_SLOT] = flesh(pose, &o.jiggle);
            s.skins.push((k, Part { m: r.place, color: [dim, dim, dim, 1.0], p: [o.glow + o.flash, 0.0, 0.0, (k * BONE_SLOTS) as f32] }));
        }
    }
    let mut pen = Pen { s, glow: o.glow + o.flash, dim };
    if look.elite {
        draw_endo(&mut pen, &r, o, look);
    } else if look.robot {
        draw_robot(&mut pen, &r, o, look);
    } else {
        let fit = pen.s.skin_meshes[k].as_ref().and_then(|m| m.fit);
        draw_human(&mut pen, &r, look, fit);
    }
}

/// A human fighter's hard parts, over their skinned body (see fighter_body.rs): shoes and boots on
/// the feet, gloves or wraps or fists, the belt and lapels and the other details of their outfit
/// (a suit's shirt and tie), eyes and brows, glasses or sunglasses, hair spikes, headwear.
fn draw_human(p: &mut Pen, r: &Rig, look: &Look, fit: Option<BodyFit>) {
    let suit = look.agent;
    let b = look.bulk;
    // (where the body is, for what goes on it: MakeHuman's measured (see BodyFit); else the
    // procedural body's, which these were made for: the waist's middle, depth and half-width, the
    // chest's front, the belly's front)
    let (wc, wr, wz) = fit.map_or((0.0, 0.1575 * b, 0.205 * b), |f| (f.waist[0], f.waist[1] + 0.01, f.waist[2] + 0.01));
    let chest = fit.map_or(0.142 * b, |f| f.chest);
    let belly = fit.map_or(0.14 * b, |f| f.belly);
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
    let accent = Mat { glow: 0.2, ..mat(look.accent, LIT, 0.6) };
    let white = mat([0.8, 0.8, 0.78], LIT, 0.3);
    let wf = match outfit {
        99 => 0.82,
        3 => 0.86,
        5 => 0.92,
        _ => 1.0,
    } * b;

    // the feet: on MakeHuman bodies, shoes/trainers/boots are seamlessly SDF-meshed into the skinned
    // body (fighter_mh.rs); these rigid shoes are only used for the procedural fallback body.
    for (i, &(m, m2)) in r.legs.iter().enumerate() {
        let z = r.side[i];
        let f = r.feet[i];
        if fit.is_none() {
            match outfit {
                99 => {
                    let leather = mat([0.012, 0.012, 0.015], LIT, 0.85);
                    let sole = mat([0.018, 0.013, 0.01], LIT, 0.25);
                    p.el(&f, [0.025, -0.024, 0.0], [0.16, 0.072, 0.092], leather);
                    p.el(&rz(&tr(&f, 0.115, -0.036, 0.0), -0.14), [0.0; 3], [0.145, 0.048, 0.088], leather);
                    p.bx(&f, [0.068, -0.062, 0.0], [0.24, 0.012, 0.086], sole);
                }
                0 | 1 => {}
                4 => {
                    let boot = mat([0.022, 0.022, 0.028], LIT, 0.45);
                    p.seg(&m2, -0.27, -0.44, 0.105, 0.095, 1.0, boot);
                    p.el(&f, [0.065, -0.028, 0.0], [0.25, 0.082, 0.098], boot);
                }
                _ => {
                    let upper = if outfit == 3 { white } else { mat(shade(look.top, 0.65), LIT, 0.25) };
                    p.el(&f, [0.065, -0.026, 0.0], [0.255, 0.085, 0.102], upper);
                    p.bx(&f, [0.062, -0.062, 0.0], [0.245, 0.016, 0.098], white);
                }
            }
        }
        // (On MakeHuman bodies, cargo pockets and tracksuit stripes are contoured directly on the skinned trousers)
        if outfit == 2 && fit.is_none() {
            p.bx(&m, [0.0, -0.24, z * 0.112 * wf], [0.11, 0.125, 0.022], mat(shade(look.bottom, 0.8), LIT, 0.05)); // (a cargo pocket)
        }
        if outfit == 5 && fit.is_none() {
            for mm in [&m, &m2] {
                p.bx(mm, [0.0, -0.2, z * 0.1 * wf], [0.03, 0.4, 0.012], trim); // (the stripes)
            }
        }
    }
    // the outfit's details (on MakeHuman bodies, lapels, zippers, and pockets are contoured
    // directly into the skinned garment mesh instead of floating straight rigid bars)
    let t = &r.torso;
    match outfit {
        99 => {
            // shirt, thin tie, pocket square, buckle (lapels are contoured on MakeHuman jackets)
            let f = chest - 0.188 + 0.006;
            p.el(t, [0.1 + f, 0.5, 0.0], [0.18, 0.26, 0.17], trim);
            let tie = mat([0.008, 0.008, 0.01], LIT, 0.8);
            p.bx(&rz(&tr(t, 0.188 + f, 0.46, 0.0), -0.12), [0.0; 3], [0.015, 0.28, 0.04], tie);
            p.el(t, [0.18 + f, 0.6, 0.0], [0.04, 0.04, 0.05], tie);
            if fit.is_none() {
                for z in [-0.1f32, 0.1] {
                    p.bx(&rx(&tr(t, 0.162 + f, 0.5, z), z.signum() * 0.25), [0.0; 3], [0.03, 0.3, 0.06], top);
                }
            }
            p.bx(t, [0.16 + f, 0.56, -0.18], [0.016, 0.035, 0.065], accent);
            p.el(t, [0.03, 0.66, 0.0], [0.17, 0.08, 0.17], trim);
            p.bx(t, [wc + wr, 0.08, 0.0], [0.02, 0.035, 0.05], mat([0.7, 0.7, 0.72], METAL, 1.0));
        }
        0 | 1 => {
            // the gi's lapels (contoured on MakeHuman bodies); belt and knot
            if fit.is_none() {
                let open = if outfit == 0 { 1.0 } else { 0.6 };
                for z in [-0.085f32, 0.085] {
                    p.bx(&rx(&tr(t, chest, 0.42, z * 0.9 * open), -z.signum() * 0.42), [0.0; 3], [0.03, 0.42, 0.05], trim);
                }
            }
            // (the belt round the gi's waist: skipped when CC0 MakeHuman gi proxy provides its own sculpted belt)
            if fit.is_none() || !has_cc0_gi() {
                p.el(t, [wc, 0.08, 0.0], [2.0 * wr, 0.08, 2.0 * wz], belt);
                p.el(t, [wc + wr, 0.08, 0.0], [0.05, 0.06, 0.07], belt); // (the knot; its tails are simulated)
            }
        }
        2 => p.el(t, [wc, 0.06, 0.0], [2.0 * wr - 0.004, 0.05, 2.0 * wz - 0.004], mat([0.05, 0.03, 0.02], LIT, 0.4)),
        3 => {
            // On MakeHuman bodies, the hoodie hood is a real Verlet cloth-physics sheet (`hood_sheet`
            // in fighter_cloth.rs) and the kangaroo pocket is contoured on the skinned hoodie.
            if fit.is_none() {
                p.el(&rz(&tr(t, -0.088, 0.60, 0.0), 0.28), [0.0; 3], [0.095, 0.145, 0.255], top);
                p.el(t, [-0.012, 0.672, 0.0], [0.165, 0.062, 0.185], mat(shade(look.top, 0.88), LIT, 0.05));
                p.bx(t, [belly, 0.22, 0.0], [0.03, 0.14, 0.26], mat(shade(look.top, 0.85), LIT, 0.05));
            }
        }
        4 => {}
        _ => {
            // (zipper is contoured directly on MakeHuman tracksuits)
            if fit.is_none() {
                p.bx(t, [(chest + belly) / 2.0 + 0.004, 0.36, 0.0], [0.02, 0.5, 0.025], trim);
            }
        }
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
        // Natural realistic eyes (off-white sclera, colored iris, crisp smaller pupil) and
        // thicker, lower masculine eyebrows driven by the face's B_BROW expression bones.
        let iris_col = [
            [0.09, 0.05, 0.02],   // dark brown
            [0.14, 0.08, 0.03],   // warm hazel
            [0.06, 0.11, 0.18],   // slate blue
            [0.07, 0.12, 0.08],   // dark green-grey
        ][((look.hair[0] * 100.0 + look.skin[0] * 37.0) as usize) % 4];
        for (bi, z) in [(0usize, -0.036f32), (1, 0.036)] {
            p.el(hd, [0.082, 0.009, z], [0.021, 0.0155, 0.024], mat([0.74, 0.72, 0.68], LIT, 0.8));
            p.el(hd, [0.0915, 0.009, z], [0.005, 0.0105, 0.0105], mat(iris_col, LIT, 1.1));
            p.el(hd, [0.0942, 0.009, z], [0.003, 0.0055, 0.0055], mat([0.012, 0.01, 0.01], LIT, 1.4));
            // (MakeHuman's faces have theirs painted on the skin, on their own brow ridge)
            if fit.is_none() {
                let brow_m = mul(&r.place, &r.local[B_BROW[bi]]);
                // Lower, fuller, straight-to-slightly-furrowed masculine brow sitting on the brow ridge
                p.bx(&rx(&tr(&brow_m, 0.096, 0.034, z), z.signum() * 0.06), [0.0; 3], [0.016, 0.0115, 0.048], hair);
            }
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
    // hair that sticks out: spikes, a mohawk's fin, a ponytail; and the headwear (on MakeHuman's
    // skull, scaled from the procedural head's middle to its size, as the hair over it is)
    let hw = match fit {
        Some(f) => {
            let c = [-0.01f32, 0.03, 0.0];
            tr(&sc(&tr(hd, c[0], c[1], c[2]), f.head[0], f.head[1], f.head[2]), -c[0], -c[1], -c[2])
        }
        None => *hd,
    };
    let hw = &hw;
    let style = if suit { 1 } else { look.hair_style };
    match style {
        // On MakeHuman bodies, spiky hair (0) and mohawks (4) are sculpted as real 3D hair locks
        // in `mh_generate_hair`, so we only draw rigid spikes for the procedural fallback body.
        0 if fit.is_none() => {
            for i in 0..6 {
                let f = i as f32;
                let m = rz(&tr(hw, 0.04 - f * 0.035, 0.13, (f - 2.5) * 0.03), 0.6 - f * 0.25);
                p.bx(&rx(&m, (f - 2.5) * 0.2), [0.0, 0.05, 0.0], [0.045, 0.12, 0.045], hair);
            }
        }
        2 => p.cy(&rz(&tr(hw, -0.105, 0.06, 0.0), 1.2), [0.0; 3], [0.05, 0.03, 0.05], accent), // (the ponytail's band; the tail is simulated)
        4 if fit.is_none() => {
            for i in 0..5 {
                let m = rz(&tr(hw, 0.06 - i as f32 * 0.05, 0.13, 0.0), 0.3 - i as f32 * 0.15);
                p.bx(&m, [0.0, 0.05, 0.0], [0.05, 0.13, 0.035], hair);
            }
        }
        _ => {}
    }
    // headwear: the headband and its tails, a bandana, a cap turned backwards
    match if suit { 1 } else { look.headwear } {
        0 => {
            let wide = if style == 5 { if fit.is_some() { 1.12 } else { 1.38 } } else { 1.0 };
            // On MakeHuman bodies, the headband strap and back knot are a skull-contoured 3D cloth
            // mesh in `mh_generate_hair` so they fit flush on every head; only draw rigid fallback when fit is None.
            if fit.is_none() {
                p.el(hw, [0.0, 0.062, 0.0], [0.236 * wide, 0.042, 0.214 * wide], accent);
                p.el(hw, [-0.122 * wide, 0.060, 0.0], [0.032, 0.042, 0.068], accent); // (the knot; the tails are simulated)
            }
        }
        2 => {
            p.el(hw, [-0.02, 0.085, 0.0], [0.23, 0.172, 0.214], accent);
            for z in [-0.02f32, 0.02] {
                p.bx(&rz(&tr(hw, -0.122, 0.06, z), -0.6), [0.0, -0.05, 0.0], [0.02, 0.1, 0.035], accent);
            }
        }
        3 => {
            // Fitted backwards baseball cap: deep matte fabric crown hugging the skull above the brow
            // and ears, sweatband rim, top button, snapback strap, and gently curved 3-panel visor
            let cap = mat(look.accent, LIT, 0.14);
            let cap_rim = mat(shade(look.accent, 0.72), LIT, 0.12);
            let under_brim = mat(shade(look.accent, 0.35), LIT, 0.1);
            // Deep 6-panel dome hugging the head
            p.el(hw, [-0.01, 0.072, 0.0], [0.236, 0.162, 0.22], cap);
            // Snug sweatband rim around the brow & sides
            p.cy(hw, [-0.01, 0.052, 0.0], [0.238, 0.022, 0.222], cap_rim);
            // Top squatchee button
            p.el(hw, [-0.01, 0.153, 0.0], [0.022, 0.012, 0.022], cap_rim);
            // Gently curved backwards visor (3 curved segments, dark underside)
            p.el(&rz(&tr(hw, -0.145, 0.054, 0.0), 0.08), [0.0; 3], [0.105, 0.011, 0.156], cap);
            p.el(&rz(&tr(hw, -0.165, 0.05, 0.0), 0.16), [0.0; 3], [0.075, 0.009, 0.142], cap);
            p.el(&rz(&tr(hw, -0.148, 0.051, 0.0), 0.09), [0.0; 3], [0.098, 0.006, 0.148], under_brim);
            // Snapback adjustment strap across the front cutout
            p.bx(hw, [0.104, 0.054, 0.0], [0.012, 0.016, 0.058], cap_rim);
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
                // a boxing glove: the padded mitt over the fist, longer than the fist and rounder
                // at the knuckles, where it's thickest; the thumb lying along its inner side,
                // joined to it; a cuff round the wrist, laced, in a darker shade
                let deep = mat(shade(look.accent, 0.4), LIT, 0.3);
                p.el(&e, [0.012, -0.345, 0.0], [0.125, 0.2, 0.112], accent);
                p.el(&e, [0.03, -0.395, 0.0], [0.115, 0.11, 0.118], accent);
                p.el(&rz(&tr(&e, 0.052, -0.335, -z * 0.04), 0.25), [0.0; 3], [0.042, 0.1, 0.045], accent);
                p.cy(&e, [0.0, -0.262, 0.0], [0.108, 0.07, 0.104], deep);
                p.bx(&e, [0.054, -0.262, 0.0], [0.006, 0.06, 0.02], white);
            }
            _ => {
                // (bare knuckles: the body's own fist (MakeHuman's hand, curled); a drawn one only
                // on the procedural body, which has no hands)
                if fit.is_none() {
                    if !suit {
                        p.cy(&e, [0.0, -0.255, 0.0], [0.085, 0.04, 0.085], trim);
                    }
                    fist(p, skin);
                }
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
    for (_i, &(m, m2)) in r.legs.iter().enumerate() {
        p.axle(&m, [0.0; 3], 0.16 * b, 0.2, act);
        p.cy(&m, [0.0, -0.22, 0.0], [0.07, 0.4, 0.07], mech);
        // Start thigh shell cleanly below the hip actuator disc so it never pokes through
        p.seg(&m, -0.095, -0.36, 0.175 * b, 0.145 * b, 0.95, shell);
        // the hydraulics: knee (behind the thigh to the calf) and ankle (front of shin to foot)
        let f = foot_of(r, &m2);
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
    p.bx(h, [0.0, 0.0, 0.0], [0.23, 0.15, 0.3 * b], mech);
    // Clean mechanical hip sockets recessed inside the side actuators (no shell poking through)
    for z in [-0.12f32, 0.12] {
        p.axle(h, [0.0, 0.0, z], 0.145 * b, 0.06, mech);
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
        robot_paddle_hand(p, &e, z, shell, panel, mech, act, o.palm);
    }
}

/// A larger sculpted paddle/armored-mitten hand for the painted shell robots, in their shell paint
/// with a dark mechanical wrist/palm and armored backplate. Opens and tilts palm-forward when `palm > 0`.
fn robot_paddle_hand(p: &mut Pen, e: &M4, z: f32, shell: Mat, panel: Mat, mech: Mat, act: Mat, palm: f32) {
    let op = palm.clamp(0.0, 1.0);
    // Wrist ball/collar joint
    p.el(e, [0.0, -0.28, 0.0], [0.072, 0.052, 0.08], act);
    // Tilt hand frame back at the wrist (+rz) so fingers point upward and open palms face forward!
    let w = tr(&rz(&tr(e, 0.0, -0.28, 0.0), op * 1.15), 0.0, 0.28, 0.0);
    // Chunky sculpted paddle palm & armored backplate
    p.el(&w, [0.004, -0.325, 0.0], [0.088 * (1.0 - 0.22 * op), 0.115, 0.112], shell);
    p.bx(&w, [-0.032 * (1.0 - 0.15 * op), -0.325, 0.0], [0.022, 0.092, 0.088], panel);
    // Dark inner grip pad (faces the orb when open!)
    p.el(&w, [0.034 * (1.0 - 0.15 * op), -0.328, 0.0], [0.042, 0.088, 0.086], mech);
    // Paddle-finger block: curled mitt at rest, unfolds straight & flat when pushing an orb
    let f_x = 0.036 * (1.0 - op) + 0.006 * op;
    let f_y = -0.372 * (1.0 - op) - 0.405 * op;
    p.el(&w, [f_x, f_y, 0.0], [0.068 * (1.0 - 0.45 * op), 0.062 * (1.0 + 0.45 * op), 0.106], shell);
    p.axle(&w, [0.012 * (1.0 - op), -0.365, 0.0], 0.024, 0.112, act);
    // Sculpted opposable thumb paddle: wrapped across fist at rest, splayed out when pushing
    let th_m = rz(&tr(&w, 0.048 * (1.0 - 0.65 * op), -0.326, -z * (0.046 + 0.028 * op)), 0.35 * (1.0 - op) - 0.45 * op);
    p.el(&th_m, [0.0; 3], [0.046, 0.082, 0.042], shell);
    p.el(&w, [0.022 * (1.0 - 0.5 * op), -0.298, -z * 0.052], [0.034, 0.034, 0.034], act);
}

/// An articulated mechanical/skeletal fist (for the Terminator endoskeleton), sized to match its
/// heavy frame: wrist cuff, contoured metacarpal palm plate, knuckle pin axle, 4 individual curled
/// phalanx fingers with dark joint pins, and an opposable thumb. Opens & splays palm-forward when `palm > 0`.
fn hand(p: &mut Pen, e: &M4, z: f32, palm_m: Mat, finger: Mat, palm: f32) {
    let op = palm.clamp(0.0, 1.0);
    let pin = mat([0.04, 0.04, 0.045], METAL, 0.9);
    // Tapered wrist collar
    p.cy(e, [0.0, -0.275, 0.0], [0.066, 0.028, 0.078], pin);
    // Cock wrist back (+rz) when open so fingers point upward and palms face forward toward opponent!
    let w = tr(&rz(&tr(e, 0.0, -0.275, 0.0), op * 1.15), 0.0, 0.275, 0.0);
    // Metacarpal palm housing
    p.el(&w, [0.002, -0.314, 0.0], [0.078 * (1.0 - 0.25 * op), 0.098, 0.106], palm_m);
    // Dorsal metacarpal tendon bars
    for f in 0..4 {
        let fz = (f as f32 - 1.5) * 0.024;
        p.bar(&w, [-0.022, -0.28, fz * 0.78], [-0.028, -0.356, fz], 0.014, finger);
    }
    // Knuckle pin axle across the four fingers
    p.axle(&w, [0.004, -0.362, 0.0], 0.018, 0.108, pin);
    // Four individual articulated fingers: curled into a fist when op=0, extended & splayed when op=1
    let lerp3 = |a: V3, b: V3, t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    for f in 0..4 {
        let fz = (f as f32 - 1.5) * 0.0265;
        let splay = (f as f32 - 1.5) * 0.008;
        let len_k = 1.0 - (f as f32 - 1.3).abs() * 0.08;
        let p0 = [0.006, -0.362, fz];
        let p1 = lerp3([0.048 * len_k, -0.386, fz], [0.008, -0.402 * len_k, fz + splay * 0.5], op);
        let p2 = lerp3([0.058 * len_k, -0.352, fz], [0.012, -0.438 * len_k, fz + splay], op);
        let p3 = lerp3([0.032 * len_k, -0.328, fz], [0.014, -0.464 * len_k, fz + splay * 1.4], op);
        p.bar(&w, p0, p1, 0.019, finger);
        p.el(&w, p1, [0.023, 0.023, 0.022], pin);
        p.bar(&w, p1, p2, 0.018, finger);
        p.el(&w, p2, [0.02, 0.02, 0.019], pin);
        p.bar(&w, p2, p3, 0.016, finger);
    }
    // Articulated opposable thumb: wrapped across fist when op=0, splayed outward when op=1
    let t0 = [0.018, -0.30, -z * 0.048];
    let t1 = lerp3([0.058, -0.338, -z * 0.045], [0.014, -0.344, -z * 0.084], op);
    let t2 = lerp3([0.062, -0.36, -z * 0.004], [0.016, -0.376, -z * 0.104], op);
    p.el(&w, t0, [0.028, 0.028, 0.028], pin);
    p.bar(&w, t0, t1, 0.021, finger);
    p.el(&w, t1, [0.024, 0.024, 0.024], pin);
    p.bar(&w, t1, t2, 0.018, finger);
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
    // Recessed dark oral cavity + sculpted T-800 chrome-titanium dental arch (upper & lower rows
    // with wider front incisors tapering to molars along a realistic curved bite line)
    p.bx(hd, [0.068, -0.052, 0.0], [0.052, 0.022, 0.104], chrome);
    p.el(hd, [0.052, -0.082, 0.0], [0.068, 0.044, 0.086], dark);
    let tooth = mat([0.84, 0.84, 0.82], METAL, 1.25);
    for i in 0..10 {
        let u = (i as f32 - 4.5) / 4.5; // -1..1 along the dental arch
        let a = u * 1.12;
        let x = 0.056 + 0.042 * a.cos();
        let z = 0.048 * a.sin();
        let m_tooth = ry(&tr(hd, x, 0.0, z), -a);
        let front = 1.0 - 0.35 * u.abs();
        let w = 0.0115 * (0.85 + 0.25 * front);
        // Upper tooth (angled slightly inward at the gum, crisp bite edge)
        p.bx(&tr(&m_tooth, 0.0, -0.071, 0.0), [0.0; 3], [0.0085, 0.019 * (0.85 + 0.2 * front), w], tooth);
        // Lower tooth (slightly recessed behind upper incisors for a realistic Terminator bite)
        p.bx(&tr(&m_tooth, -0.003, -0.094, 0.0), [0.0; 3], [0.008, 0.017 * (0.85 + 0.18 * front), w * 0.92], tooth);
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
        hand(p, &e, z, steel, chrome, o.palm);
    }
}

// ------------------------------------------------------------ playing a fight

// (each fighter's distance from the centre at rest: close enough that a blow is a step in)
const GAP: f32 = 0.85;
/// a step's length: half a walk cycle covers it
const STRIDE: f32 = 0.66;
/// the leg's bones (the rig's): hip to knee, knee to ankle; the ankle's height above the sole
const THIGH: f32 = 0.44;
const SHIN: f32 = 0.44;
const ANKLE_UP: f32 = 0.07;
/// how much of the cycle a foot is planted (more than half: walking, both feet down at times)
const STANCE_SHARE: f32 = 0.6;

/// Where the ankle is (from the hip joint, x forward, y up) for a hip and a knee angle.
/// Anatomical ankle limits (radians): an athlete's ankle dorsiflexes up to about 33° and
/// plantarflexes up to about 49°; past the first, a planted foot's heel lifts onto its toes.
const MAX_DORSIFLEX: f32 = 0.58;
const MAX_PLANTARFLEX: f32 = 0.85;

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

/// the arm's bones (the rig's): shoulder to elbow, elbow to the fist's middle
const UPPER_ARM: f32 = 0.29;
const FOREARM: f32 = 0.315;

/// Two-bone inverse kinematics for an arm: the shoulder and elbow angles that put the fist at
/// (x, y) from the shoulder joint, in the chest's frame, the elbow down and bending forward (out
/// of reach: the arm straight, pointing at it).
fn arm_ik(x: f32, y: f32) -> (f32, f32) {
    let d = (x * x + y * y).sqrt().clamp(0.05, UPPER_ARM + FOREARM - 1e-4);
    let toward = x.atan2(-y);
    let at_shoulder = ((UPPER_ARM * UPPER_ARM + d * d - FOREARM * FOREARM) / (2.0 * UPPER_ARM * d)).clamp(-1.0, 1.0).acos();
    let at_elbow = ((UPPER_ARM * UPPER_ARM + FOREARM * FOREARM - d * d) / (2.0 * UPPER_ARM * FOREARM)).clamp(-1.0, 1.0).acos();
    (toward - at_shoulder, PI - at_elbow)
}

/// What a blow aims at, and with what: a fist at the head (a punch), both hands at the chest (a
/// special), a foot at the body (a kick).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Aim {
    Punch,
    /// a punch to the belly
    Body,
    Both,
    Kick,
}

/// A blow aimed, by inverse kinematics: the striking limb's joints turned so its fist (or foot)
/// arrives at `target` (in the world), as much as `k` (0..1) of the way from the pose's own
/// angles. The rest of the body stays as posed: the chest's lean, the hips over planted feet.
fn aim_at(p: &mut Pose, spot: &Spot, rig_time: f32, height: f32, aim: Aim, target: V3, k: f32) {
    if k <= 0.0 || p[FALL] != 0.0 {
        return;
    }
    match aim {
        Aim::Punch | Aim::Body | Aim::Both => {
            // (the chest turned so the striking arm's shoulder is in line with the target (the arm
            // swings forward and back, not out): the twist that brings the target to the arm's
            // side of the chest, or for both arms to its middle, found by halving)
            let side = if aim != Aim::Both { shoulder_of(p) } else { 0.0 };
            let off = |t: f32| {
                let mut q = *p;
                q[TWIST] = t;
                world(&invert(&world_bones(spot, &q, rig_time, height)[B_TORSO]), target)[2] - side
            };
            let (mut lo, mut hi) = (-1.2f32, 1.2f32);
            if off(lo).signum() != off(hi).signum() {
                for _ in 0..24 {
                    let m = (lo + hi) / 2.0;
                    if off(m).signum() == off(lo).signum() { lo = m } else { hi = m }
                }
                let twist = (lo + hi) / 2.0;
                p[TWIST] += (twist - p[TWIST]) * k;
            }
            let bones = world_bones(spot, p, rig_time, height);
            let q = world(&invert(&bones[B_TORSO]), target);
            let arms: &[(usize, usize, usize, f32)] = if aim != Aim::Both { &[(SHR, ELR, ABR, 1.0)] } else { &[(SHL, ELL, ABL, -1.0), (SHR, ELR, ABR, 1.0)] };
            for &(si, ei, ai, side) in arms {
                // (from the arm's joint, which the shoulder carries as the arm rises: solved, the
                // joint found for that, solved again)
                let (mut sh, mut el) = (p[si], p[ei]);
                for _ in 0..3 {
                    let joint = shoulder_rhythm(shoulder_of(p), side, sh, p[ai]).2;
                    (sh, el) = arm_ik(q[0] - joint[0], q[1] - joint[1]);
                }
                p[si] += (sh - p[si]) * k;
                p[ei] += (el - p[ei]) * k;
            }
        }
        Aim::Kick => {
            // (the right leg; its ankle short of the target by the foot's length, which reaches on)
            let bones = world_bones(spot, p, rig_time, height);
            let q = world(&invert(&bones[B_HIP]), target);
            let (h, kn) = leg_ik(q[0] - 0.12, q[1]);
            p[HIPR] += (h - p[HIPR]) * k;
            p[KNR] += (kn - p[KNR]) * k;
        }
    }
}

/// A bone's skinning transform (a rotation and a translation, times one uniform scale: the
/// fighter's height) as the shader blends it: a unit dual quaternion and the scale, packed in a
/// matrix's floats: the rotation's quaternion (x, y, z, w), its dual part, then the scale.
/// Dual-quaternion skinning blends a vertex's bones' rotations as rotations, so a joint turned far
/// (an arm raised overhead) keeps its volume, where blending matrices collapses it.
pub fn dual_quat(m: &M4) -> M4 {
    let s = len3([m[0], m[1], m[2]]).max(1e-6);
    let r = |row: usize, col: usize| m[col * 4 + row] / s;
    let tr = r(0, 0) + r(1, 1) + r(2, 2);
    let q = if tr > 0.0 {
        let k = (tr + 1.0).sqrt() * 2.0;
        [(r(2, 1) - r(1, 2)) / k, (r(0, 2) - r(2, 0)) / k, (r(1, 0) - r(0, 1)) / k, 0.25 * k]
    } else if r(0, 0) > r(1, 1) && r(0, 0) > r(2, 2) {
        let k = (1.0 + r(0, 0) - r(1, 1) - r(2, 2)).max(1e-9).sqrt() * 2.0;
        [0.25 * k, (r(0, 1) + r(1, 0)) / k, (r(0, 2) + r(2, 0)) / k, (r(2, 1) - r(1, 2)) / k]
    } else if r(1, 1) > r(2, 2) {
        let k = (1.0 + r(1, 1) - r(0, 0) - r(2, 2)).max(1e-9).sqrt() * 2.0;
        [(r(0, 1) + r(1, 0)) / k, 0.25 * k, (r(1, 2) + r(2, 1)) / k, (r(0, 2) - r(2, 0)) / k]
    } else {
        let k = (1.0 + r(2, 2) - r(0, 0) - r(1, 1)).max(1e-9).sqrt() * 2.0;
        [(r(0, 2) + r(2, 0)) / k, (r(1, 2) + r(2, 1)) / k, 0.25 * k, (r(1, 0) - r(0, 1)) / k]
    };
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    let q = q.map(|x| x / n);
    // (the dual part: half the translation (unscaled) times the rotation)
    let t = [m[12] / s, m[13] / s, m[14] / s];
    let d = [
        0.5 * (t[0] * q[3] + t[1] * q[2] - t[2] * q[1]),
        0.5 * (-t[0] * q[2] + t[1] * q[3] + t[2] * q[0]),
        0.5 * (t[0] * q[1] - t[1] * q[0] + t[2] * q[3]),
        -0.5 * (t[0] * q[0] + t[1] * q[1] + t[2] * q[2]),
    ];
    let mut out = [0.0f32; 16];
    out[..4].copy_from_slice(&q);
    out[4..8].copy_from_slice(&d);
    out[8] = s;
    out
}

/// A point moved by a packed dual quaternion (`dual_quat`), as the shader moves a vertex by one.
#[cfg(test)]
fn dq_apply(b: &M4, p: V3) -> V3 {
    let (r, d) = ([b[0], b[1], b[2]], [b[4], b[5], b[6]]);
    let (w, dw) = (b[3], b[7]);
    let c1 = add3(cross(r, p), mul3(p, w));
    let rotated = add3(p, mul3(cross(r, c1), 2.0));
    let t = mul3(add3(sub(mul3(d, w), mul3(r, dw)), cross(r, d)), 2.0);
    mul3(add3(rotated, t), b[8])
}

/// How far each joint that drives a corrective blend shape is bent, 0..1 (see DRIVERS): the elbows
/// bent, the arms raised forward, the knees bent, the hips flexed (a fall's rag doll too).
fn drivers(p: &Pose, palm: f32, rig_time: f32) -> M4 {
    let mut d = [0.0f32; 16];
    let c = |v: f32| v.clamp(0.0, 1.0);
    // 0,1: Elbows (biceps brachii, brachioradialis, elbow crease)
    d[0] = c(p[ELL] / 2.3);
    d[1] = c(p[ELR] / 2.3);
    // 2,3: Shoulders (deltoids, pectoralis major lift, latissimus dorsi flare)
    d[2] = c(((p[SHL] - 0.4) / 2.4).max((p[ABL] - 0.3) / 2.4));
    d[3] = c(((p[SHR] - 0.4) / 2.4).max((p[ABR] - 0.3) / 2.4));
    // 4,5: Knees (calves, hamstrings, kneecap)
    d[4] = c(-p[KNL] / 2.0);
    d[5] = c(-p[KNR] / 2.0);
    // 6,7: Hips (quadriceps drive, groin crease)
    d[6] = c(p[HIPL] / 1.6);
    d[7] = c(p[HIPR] / 1.6);
    // 8: Open splayed palms (Force Push / energy blasts)
    d[8] = c(palm);
    // 9: Core / 6-pack abs & obliques bracing (leans, twists, crouches, strikes)
    d[9] = c(p[LEAN].abs() * 1.8 + p[TWIST].abs() * 1.4 + p[CROUCH] * 1.2 + palm * 0.6);
    // 10: Upper trapezius & neck tension (raised arms, guard, strikes)
    d[10] = c((d[2].max(d[3])) * 0.9 + p[LEAN].abs() * 0.8);
    // 11: Thoracic breathing expansion (organic respiratory cycle, 0..1)
    let alive = 1.0 - p[FALL].abs().min(1.0);
    d[11] = c(((rig_time * 1.85).sin() * 0.5 + 0.5) * alive);
    // 12,13: Triceps brachii extension (fires when arm extends straight out in a punch/push!)
    d[12] = c((1.0 - p[ELL] / 1.2) * (p[SHL] / 1.4));
    d[13] = c((1.0 - p[ELR] / 1.2) * (p[SHR] / 1.4));
    // 14: The upper lip raised in a smile (its middle lifted off the front teeth)
    d[14] = c(p[SMILE]);
    d
}

/// A smooth wander in -1..1, its own for each `seed`: three slow sines (a third of a cycle to a
/// cycle and a bit a second) at the seed's own rates and phases.
fn wobble(seed: u32, t: f32) -> f32 {
    let mut v = 0.0;
    for i in 0..3u32 {
        let f = 0.3 + hash(seed.wrapping_mul(3).wrapping_add(i)) * 0.9;
        let ph = hash(seed.wrapping_mul(3).wrapping_add(i + 101)) * 2.0 * PI;
        v += (t * f * 2.0 * PI + ph).sin();
    }
    v / 3.0
}

/// A person's own way of standing and the small movements no one holds still through: `seed` is
/// theirs (their name's). Their guard a little higher or lower, their elbows in or out, a little
/// more crouched or upright, leaning in or back (fixed); and a slow wander of the guard, the
/// elbows, the lean, the twist and the crouch, never quite repeating (the time's). Not in a fall.
fn humanize(p: &mut Pose, seed: u32, t: f32) {
    if p[FALL] != 0.0 {
        return;
    }
    let own = |i: u32| hash(seed ^ i.wrapping_mul(0x9E37_79B9)) * 2.0 - 1.0;
    let w = |i: u32| wobble(seed ^ i.wrapping_mul(0x85EB_CA6B), t);
    // Natural respiratory cycle + subtle athletic weight shift (organic, never mechanical)
    let breath = (t * (1.7 + 0.35 * hash(seed ^ 11)) + hash(seed ^ 13) * 6.28).sin();
    let shift = (t * 0.85 + hash(seed ^ 17) * 6.28).sin();
    p[SHL] += 0.09 * own(1) + 0.045 * w(1) + 0.025 * breath;
    p[SHR] += 0.09 * own(2) + 0.045 * w(2) + 0.025 * breath;
    p[ELL] += 0.11 * own(3) + 0.06 * w(3) - 0.02 * breath;
    p[ELR] += 0.11 * own(4) + 0.06 * w(4) - 0.02 * breath;
    p[LEAN] += 0.035 * own(5) + 0.022 * w(5) + 0.018 * shift;
    p[TWIST] += 0.05 * own(6) + 0.045 * w(6) + 0.028 * shift;
    p[CROUCH] += 0.028 * own(7) + 0.018 * w(7) - 0.012 * breath;
}

/// The hip joint's height above the floor, as the rig places it.
fn hip_height(p: &Pose, rig_time: f32) -> f32 {
    let alive = 1.0 - p[FALL].abs().min(1.0);
    0.98 - p[CROUCH] * 0.5 + p[Y] + ((rig_time * 2.1).sin() * 0.011 + (rig_time * 4.2 + 0.7).sin() * 0.005) * alive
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
    // (the upper body: a natural athletic counter-swing against the legs)
    p[SHL] -= a * 0.20 * sn;
    p[SHR] += a * 0.20 * sn;
    p[TWIST] += a * 0.10 * sn;
    p[LEAN] += a * 0.035;
    // (fight-ready athletic stride: steady low center of gravity that clears the full stride
    // without ever hitting the IK floor clamp, plus a smooth 2.8 cm sinusoidal stride rise)
    p[CROUCH] += a * 0.14;
    p[Y] -= a * 0.014 * (2.0 * (phase - 0.31)).cos();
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
            (-reach + ease(v) * 2.0 * reach, (v * PI).sin().powi(2) * 0.085)
        };
        let b = base * (1.0 - a * 0.75);
        feet[i] = (fx + (b + gx - fx) * a, lift * a, true);
    }
    // (safety floor only: normal walking stays smoothly below `most`, so there is never a clamp jiggle)
    let mut hip = hip;
    let slack = 0.005 + a * 0.020;
    for &(x, lift, planted) in &feet {
        if planted {
            let most = ((THIGH + SHIN - slack).powi(2) - x * x).max(0.0).sqrt() + ANKLE_UP + lift;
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
    human_kinetics(p, rig_time);
}

/// Human Kinetics / Biomechanical Constraint Solver:
/// Takes any requested fight pose and enforces real human joint limits and ground-contact physics:
/// - Anatomical ROM on elbows, knees, hips, spine, and neck.
/// - Grounded foot toe-roll: whenever a planted shin leans too far back/down (deep lunge, crouch,
///   or guard where keeping the foot flat would exceed human ankle dorsiflexion ~25°), the foot
///   pivots onto its ball/toes, lifting the ankle and lower leg up naturally via IK.
/// - Floor clearance: prevents knees from clipping through the floor while standing/crouching.
fn human_kinetics(p: &mut Pose, rig_time: f32) {
    if p[FALL] != 0.0 {
        return;
    }
    // 1. Anatomical upper-body & spine ROM
    p[ELL] = p[ELL].clamp(0.0, 2.45);
    p[ELR] = p[ELR].clamp(0.0, 2.45);
    p[LEAN] = p[LEAN].clamp(-0.55, 0.72);
    p[TWIST] = p[TWIST].clamp(-1.15, 1.15);
    p[NOD] = p[NOD].clamp(-0.65, 0.55);
    p[TURN] = p[TURN].clamp(-1.15, 1.15);
    p[TILT] = p[TILT].clamp(-0.45, 0.45);

    // 2. Anatomical lower-body ROM + toe-roll lift for grounded feet
    const BALL_LEN: f32 = 0.145; // ankle-to-ball-of-foot lever arm (m)
    // Prevent standing two-foot crouches from collapsing the hips so low that a shin lies flat on
    // the floor (sweeps/kicks with one raised leg are exempt).
    let both_down = [(HIPL, KNL), (HIPR, KNR)].iter().all(|&(hi, ki)| {
        let (_, fy) = ankle_at(p[hi], p[ki]);
        hip_height(p, rig_time) + fy - ANKLE_UP <= 0.18
    });
    if both_down {
        let h0 = hip_height(p, rig_time);
        if h0 < 0.66 {
            p[Y] += 0.66 - h0;
        }
    }
    let hip = hip_height(p, rig_time);
    for (hi, ki) in [(HIPL, KNL), (HIPR, KNR)] {
        p[hi] = p[hi].clamp(-0.85, 1.95);
        p[ki] = p[ki].clamp(-2.35, -0.02);
        let (fx, fy) = ankle_at(p[hi], p[ki]);
        let above = hip + fy - ANKLE_UP;
        // Only apply grounded toe-roll to feet on/near the floor (not raised kicks/jumps)
        if above > 0.18 {
            continue;
        }
        // Check whether keeping the foot flat would exceed anatomical ankle dorsiflexion
        let need_dorsi = -(p[hi] + p[ki]);
        if need_dorsi > MAX_DORSIFLEX {
            // Pivot onto the ball/toes: raising the heel lifts the ankle up and tucks the foot
            // slightly forward under the hip so the lower leg (shin) comes up cleanly off the floor!
            let excess = (need_dorsi - MAX_DORSIFLEX).min(0.95);
            let dy = BALL_LEN * excess.sin();
            let dx = BALL_LEN * (1.0 - excess.cos()) + 0.08 * excess;
            let (h, k) = leg_ik(fx + dx, (ANKLE_UP + dy - hip).min(-0.18));
            p[hi] = h.clamp(-0.85, 1.95);
            p[ki] = k.clamp(-2.35, -0.02);
        }
    }

    // 3. Floor clearance for knees while standing/crouching (never let a knee sink into the floor)
    let hip_now = hip_height(p, rig_time);
    let mut min_knee_y = f32::MAX;
    for hi in [HIPL, HIPR] {
        let ky = hip_now - THIGH * p[hi].cos();
        min_knee_y = min_knee_y.min(ky);
    }
    if min_knee_y < 0.08 {
        p[Y] += 0.08 - min_knee_y;
    }
}

pub struct Game {
    pub hist: History,
    /// bodies set by name (`set_body_shape`), and whose look each fighter has
    body_shapes: HashMap<String, BodyShape>,
    look_names: [String; MAX_FIGHTERS],
    fight: Option<Fight>,
    done: bool,
    cur: usize,
    clock: f64,
    pub playing: bool,
    /// a best moment replaying (its first and last moves): the camera's lens cracks only by a
    /// throw in it, and is whole again once it's over
    pub replay: Option<(usize, usize)>,
    /// an instant replay's camera: which shot (move and kind), where it is and looks
    rcam: Option<(u32, V3, V3)>,
    /// the pre-fight intro playing (the page's tale of the tape over it): the camera circling the
    /// two as they square up, the fight not yet begun
    pub intro: bool,
    /// how long the intro's been playing (its shots go by it)
    pub intro_t: f32,
    pub speed: f64,
    time: f64,
    yaw: f32,
    dist: f32,
    /// each fighter's walk: its phase, where they were last frame, how much they're walking
    walk: [(f32, f32, f32); MAX_FIGHTERS],
    /// (and where on the floor's depth they were last frame)
    last_z: [f32; MAX_FIGHTERS],
    /// each fighter's head: its turn and nod now, easing towards where they look
    head: [(f32, f32); MAX_FIGHTERS],
    /// each fighter's face now (the jaw, the smile, the brows), easing towards how they feel
    face: [[f32; 3]; MAX_FIGHTERS],
    /// each fighter's fat, jiggling: the belly and each thigh, a spring each (see `Jiggle`)
    jiggle: [[Jiggle; 3]; MAX_FIGHTERS],
    /// the cinematic camera now (its turn round, its height, how much nearer, where along the line
    /// it looks), easing from shot to shot; and when someone last turned the camera themselves
    cine: [f32; 4],
    user_at: f64,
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
    /// the move is a squash throw that lands, and where it sends them
    pub toss: Option<Toss>,
}

impl Game {
    pub fn new() -> Game {
        Game { hist: History::default(), body_shapes: HashMap::new(), look_names: Default::default(), fight: None, done: false, cur: 0, clock: 0.0, playing: false, replay: None, rcam: None, intro: false, intro_t: 0.0, speed: 1.0, time: 0.0, yaw: 0.0, dist: 7.0, walk: [(0.0, -GAP, 0.0), (0.0, GAP, 0.0), (0.0, ROPES[0][0], 0.0), (0.0, ROPES[1][0], 0.0)], last_z: [0.0, 0.0, ROPES[0][1], ROPES[1][1]], head: [(0.0, 0.0); MAX_FIGHTERS], face: [[0.0; 3]; MAX_FIGHTERS], jiggle: Default::default(), cine: [0.0; 4], user_at: f64::NEG_INFINITY, last_dt: 0.0, room: 0, episodes: Vec::new(), episodes_at: usize::MAX, looks: [LOOKS[0], LOOKS[1], LOOKS[0], LOOKS[1]], bodies: Vec::new(), cloth: Default::default(), battles: Vec::new(), battles_at: usize::MAX, lanes: [0, 1], anchor: START_ANCHORS, anchor_at: usize::MAX, scene: Scene::default() }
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
        self.set_look(0, &self.hist.author(a).to_string());
        self.set_look(1, &self.hist.author(b).to_string());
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

    /// Each fighter's background as the fight now showing began (see History::background).
    pub fn backgrounds(&self) -> Vec<Background> {
        let Some(f) = &self.fight else { return Vec::new() };
        f.fighters.iter().map(|&a| self.hist.background(a, f.from)).collect()
    }

    /// Replays fight `i` (of `fights()`): its stretch of the history, its two authors.
    pub fn start_episode(&mut self, i: usize) -> bool {
        self.fights();
        let Some(e) = self.episodes.get(i).cloned() else { return false };
        self.set_look(0, &self.hist.author(e.a).to_string());
        self.set_look(1, &self.hist.author(e.b).to_string());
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
            self.set_look(k, &self.hist.author(a).to_string());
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

    /// A contributor's fighter here: their own look, their git-history fighting style, and for an
    /// AI or a bot near the top of this history's leaderboard (top 3, or a tenth of the commits),
    /// the elite endoskeleton.
    pub fn look_of(&self, name: &str, slot: usize) -> Look {
        let mut l = look_for(name, slot);
        if let Some(b) = self.body_shapes.get(&name.trim().to_lowercase()) {
            // (the sliders set; the face still their own)
            l.body = BodyShape { face: l.body.face, ..*b };
        }
        if let Some(i) = self.hist.author_index(name) {
            l.style = self.hist.style_of(i);
            if l.robot {
                let mine = self.hist.counts[i as usize];
                let rank = 1 + self.hist.counts.iter().filter(|&&n| n > mine).count();
                l.elite = rank <= 3 || mine as f64 >= self.hist.len() as f64 * 0.1;
            }
        }
        l
    }

    /// Makes `name`'s body (in slot `k`'s colours) now, if it isn't made: done ahead (the next
    /// fight's two, while the last one's end card shows) so it isn't made as their fight begins,
    /// a frame held while it is.
    pub fn prepare_body(&mut self, name: &str, k: usize) {
        let look = self.look_of(name, k);
        if look.robot || look.elite {
            return;
        }
        let key = look_key(&look);
        if self.bodies.iter().any(|m| m.key == key) {
            return;
        }
        if self.bodies.len() >= 12 {
            self.bodies.remove(0);
        }
        self.bodies.push(std::rc::Rc::new(human_mesh(&look)));
    }

    /// Fighter `k`'s look: `name`'s (in their slot's colours).
    fn set_look(&mut self, k: usize, name: &str) {
        self.looks[k] = self.look_of(name, k);
        self.look_names[k] = name.to_string();
    }

    /// Sets `name`'s body on MakeHuman's sliders (see `BodyShape`), in place of their own: on show
    /// at once (their body made again), and whenever they're shown from now on. `None` gives them
    /// their own back.
    pub fn set_body_shape(&mut self, name: &str, shape: Option<BodyShape>) {
        let key = name.trim().to_lowercase();
        match shape {
            Some(b) => self.body_shapes.insert(key.clone(), b),
            None => self.body_shapes.remove(&key),
        };
        for k in 0..MAX_FIGHTERS {
            if self.look_names[k].trim().to_lowercase() == key {
                let name = self.look_names[k].clone();
                self.set_look(k, &name);
            }
        }
    }

    /// Shows two players (by name) in the arena before their fight starts.
    pub fn preview(&mut self, a: &str, b: &str) {
        if self.fight.is_none() {
            self.set_look(0, a);
            self.set_look(1, b);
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

    /// To `s` seconds into move `i`.
    pub fn seek_at(&mut self, i: usize, s: f64) {
        self.seek(i);
        if let Some(f) = &self.fight {
            self.clock = s.clamp(0.0, f.moves[self.cur].dur());
        }
    }

    /// To the end of the fight as it's come in: the last move, played out.
    pub fn seek_end(&mut self) {
        if let Some(f) = &self.fight {
            self.cur = f.moves.len().saturating_sub(1);
            self.clock = f.moves.get(self.cur).map_or(0.0, |m| m.dur());
        }
    }

    /// Play again from the start when the fight is over and shown to its end.
    pub fn at_final_end(&self) -> bool {
        self.fight.as_ref().is_some_and(|f| f.over && self.cur + 1 == f.moves.len() && self.clock >= f.moves[self.cur].dur())
    }

    /// Turns the camera (a drag): the cinematic camera steps aside while someone's turning it, and
    /// eases back in a few seconds after they stop.
    pub fn orbit(&mut self, dx: f32) {
        self.yaw = (self.yaw - dx * 0.006).clamp(-1.1, 1.1);
        self.user_at = self.time;
    }
    pub fn reset_view(&mut self) {
        self.yaw = 0.0;
        self.user_at = f64::NEG_INFINITY;
    }

    pub fn advance(&mut self, dt: f64) {
        self.time += dt;
        self.last_dt = dt as f32;
        if self.intro {
            self.intro_t += dt as f32;
        }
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
            return Hud { mv: None, index: 0, count: 0, s: 0.0, st: State::default(), over: false, waiting: false, toss: None };
        };
        let m = &f.moves[self.cur];
        let prev = if self.cur > 0 { f.moves[self.cur - 1].st } else { State::default() };
        let landed = match m.kind.impact() {
            Some(imp) => self.clock >= imp * m.kind.dur(),
            None => true,
        };
        let at_end = self.cur + 1 == f.moves.len() && self.clock >= m.dur();
        Hud { mv: Some(m), index: self.cur, count: f.moves.len(), s: self.clock, st: if landed { m.st } else { prev }, over: f.over, waiting: at_end && !f.over, toss: self.toss(m) }
    }

    /// Move `i` as it stands once it has landed (for seeing the whole fight ahead of time): its
    /// state after it, the move at its end. Nothing if there's no such move.
    pub fn hud_at(&self, i: usize) -> Hud<'_> {
        let Some(f) = &self.fight else {
            return Hud { mv: None, index: 0, count: 0, s: 0.0, st: State::default(), over: false, waiting: false, toss: None };
        };
        match f.moves.get(i) {
            Some(m) => Hud { mv: Some(m), index: i, count: f.moves.len(), s: m.dur(), st: m.st, over: f.over, waiting: false, toss: self.toss(m) },
            None => Hud { mv: None, index: i, count: f.moves.len(), s: 0.0, st: State::default(), over: f.over, waiting: false, toss: None },
        }
    }

    /// How fighter `k` warms up in the intro (see warm_up): the fight's own pick, never the same
    /// for the two.
    fn warm_style(&self, k: usize) -> usize {
        let seed = self.fight.as_ref().and_then(|f| f.moves.iter().find(|m| m.commit != 0)).map_or(0, |m| m.commit);
        let first = (hash(seed ^ 0xA11CE) * 4.0) as usize % 4;
        if k == 0 { first } else { (first + 1 + (hash(seed ^ 0xB0B) * 3.0) as usize % 3) % 4 }
    }

    /// Where move `m` throws the one it's at, if it's a squash throw that lands.
    fn toss(&self, m: &Move) -> Option<Toss> {
        let landed = m.kind.impact().is_some() && !m.block && m.evade == 0;
        (landed && pick_technique(self.looks[m.w.min(MAX_FIGHTERS - 1)].style, m) == Technique::WallThrow).then(|| toss_of(m))
    }

    /// How much there is to see in move `m` (blows landing, big techniques, throws, specials, a
    /// K.O.), and what to call the best of it.
    fn spectacle(&self, m: &Move) -> (f32, Option<(&'static str, f32)>) {
        let mut tag: Option<(&'static str, f32)> = None;
        let mut add = |w: f32, name: &'static str| {
            if tag.is_none_or(|(_, b)| w > b) {
                tag = Some((name, w));
            }
            w
        };
        let mut v = match m.kind {
            Kind::Round | Kind::Final => return (0.0, None),
            Kind::Charge => 0.2,
            Kind::Fumble => add(0.4, "a fumble"),
            Kind::Undo | Kind::Hotfix => add(0.5, "a heal"),
            _ => 0.0,
        };
        if m.kind.attack() {
            v += if m.block { 0.5 } else if m.evade > 0 { add(0.9, "a dodge") } else { 1.2 + m.dmg.max(0) as f32 / 12.0 };
            let k = if m.block { 0.5 } else { 1.0 };
            v += k * match m.kind {
                Kind::Special => add(1.0, "a special"),
                Kind::Super => add(2.0, "a super"),
                Kind::ForcePush => add(2.5, "a force push"),
                Kind::Revert => add(1.2, "a revert"),
                Kind::Rebase => add(1.0, "a rebase dash"),
                _ => 0.0,
            };
            v += k * match self.toss(m) {
                Some(Toss::Camera) => add(3.2, "thrown into the camera"),
                Some(Toss::Ground) => add(2.2, "a floor slam"),
                Some(Toss::Wall) => add(2.0, "a wall slam"),
                None => match pick_technique(self.looks[m.w.min(MAX_FIGHTERS - 1)].style, m) {
                    Technique::HelicopterKick => add(1.8, "a helicopter kick"),
                    Technique::AirSpinKick => add(1.5, "a spinning kick"),
                    Technique::FlyingKnee => add(1.4, "a flying knee"),
                    Technique::UppercutLaunch => add(1.4, "an uppercut"),
                    Technique::SpinElbow => add(1.2, "a spinning elbow"),
                    Technique::BoxerFlurry => add(1.2, "a flurry"),
                    Technique::Trip => add(1.0, "a leg trip"),
                    Technique::HaymakerSmash => add(0.9, "a haymaker"),
                    _ => 0.0,
                },
            };
            v += 0.4 * m.combo.saturating_sub(1) as f32;
        }
        if m.ko {
            v += add(4.0, "a K.O.");
        }
        (v, tag)
    }

    /// The fight's best moments, to see again in slow motion: up to `n` runs of moves in a round,
    /// 3 to 7 long, with the most in them (blows, big techniques, throws, specials, K.O.s), none
    /// overlapping, in the fight's order, as JSON: [{from, to, round, at (seconds into the fight),
    /// dur (seconds), moves, tags: what's in it, the biggest first}].
    pub fn highlights(&self, n: usize) -> String {
        let Some(f) = self.fight.as_ref() else { return "[]".into() };
        let moves = &f.moves;
        let scored: Vec<(f32, Option<(&'static str, f32)>)> = moves.iter().map(|m| self.spectacle(m)).collect();
        let mut windows: Vec<(f32, usize, usize)> = Vec::new();
        for i in 0..moves.len() {
            let mut sum = 0.0;
            for j in i..(i + 7).min(moves.len()) {
                if matches!(moves[j].kind, Kind::Round | Kind::Final) {
                    break;
                }
                sum += scored[j].0;
                let len = j - i + 1;
                // (a run's worth: what's in it, less a little for each move, so idle ones cost)
                if len >= 3 && scored[i].0 > 0.3 && scored[j].0 > 0.3 {
                    windows.push((sum - 0.6 * len as f32, i, j));
                }
            }
        }
        // (what a run is about: its tags, the biggest first)
        let tags_of = |i: usize, j: usize| -> Vec<&'static str> {
            let mut t: Vec<(&'static str, f32)> = scored[i..=j].iter().filter_map(|s| s.1).collect();
            t.sort_by(|a, b| b.1.total_cmp(&a.1));
            let mut names: Vec<&'static str> = Vec::new();
            for (x, _) in t {
                if !names.contains(&x) {
                    names.push(x);
                }
            }
            names
        };
        // (the best first, then each next the best of the rest that's not more of the same: not
        // overlapping or next to one picked, and marked down for the same biggest moment, for each
        // thing in it already shown, and for the same round)
        let mut picks: Vec<(usize, usize)> = Vec::new();
        let mut shown: Vec<Vec<&'static str>> = Vec::new();
        while picks.len() < n {
            let mut top: Option<(f32, usize, usize)> = None;
            for &(score, i, j) in &windows {
                if !picks.iter().all(|&(a, b)| j + 2 < a || i > b + 2) {
                    continue;
                }
                let tags = tags_of(i, j);
                let mut v = score;
                for (k, had) in shown.iter().enumerate() {
                    if tags.first().is_some() && tags.first() == had.first() {
                        v -= 3.0;
                    }
                    v -= 0.8 * tags.iter().skip(1).filter(|t| had.contains(t)).count() as f32;
                    if moves[i].round == moves[picks[k].0].round {
                        v -= 1.0;
                    }
                }
                if top.is_none_or(|t| v > t.0) {
                    top = Some((v, i, j));
                }
            }
            match top {
                Some((v, i, j)) if v > 0.5 || picks.is_empty() && v > 0.0 => {
                    picks.push((i, j));
                    shown.push(tags_of(i, j));
                }
                _ => break,
            }
        }
        picks.sort();
        let start_of = |i: usize| moves[..i].iter().map(|m| m.dur()).sum::<f64>();
        let rows: Vec<String> = picks
            .iter()
            .map(|&(i, j)| {
                let mut names = tags_of(i, j);
                names.truncate(3);
                let tags = names.iter().map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(",");
                let dur: f64 = moves[i..=j].iter().map(|m| m.dur()).sum();
                // (its best instant, for a picture of it: just after the biggest blow lands; one
                // into the camera a moment later, the lens cracked)
                let peak = (i..=j).max_by(|&a, &b| scored[a].0.total_cmp(&scored[b].0)).unwrap_or(i);
                let pm = &moves[peak];
                let late = if self.toss(pm) == Some(Toss::Camera) { 0.45 } else if self.toss(pm).is_some() { 0.25 } else { 0.12 };
                let peak_s = (pm.kind.impact().unwrap_or(0.5) * pm.kind.dur() + late).min(pm.dur());
                format!(r#"{{"from":{i},"to":{j},"round":{},"at":{:.2},"dur":{dur:.2},"moves":{},"peak":{peak},"peak_s":{peak_s:.2},"tags":[{tags}]}}"#, moves[i].round, start_of(i), j - i + 1)
            })
            .collect();
        format!("[{}]", rows.join(","))
    }

    /// The camera's lens, cracked by someone thrown into it this round: how long since (seconds;
    /// long ago if by an earlier move), and the crack's own seed. Gone when the next round starts.
    fn lens_crack(&self) -> Option<(f32, u32)> {
        let f = self.fight.as_ref()?;
        let first = match self.replay {
            Some((a, b)) if self.cur >= a && self.cur <= b => a,
            Some(_) => return None,
            None => 0,
        };
        for j in (first..=self.cur.min(f.moves.len().checked_sub(1)?)).rev() {
            let m = &f.moves[j];
            if matches!(m.kind, Kind::Round | Kind::Final) {
                return None;
            }
            if self.toss(m) != Some(Toss::Camera) {
                continue;
            }
            let imp = m.kind.impact().unwrap_or(0.5) * m.kind.dur();
            let since = if j == self.cur { (self.clock - imp) as f32 } else { 1.0e3 };
            if since >= 0.0 {
                return Some((since, m.commit.wrapping_mul(0x9E37_79B9) ^ m.n));
            }
        }
        None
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
        // (where they stand: the ground this move starts from, and as it ends, where it left them;
        // a knockout or the final bell leaves them where they are)
        let (x0, z0) = match (&self.fight, &mv) {
            (Some(f), Some(m)) if !arena => {
                let (c0, g0, w0) = ground(&f.moves, self.cur);
                let (c1, g1, w1) = if m.ko || m.kind == Kind::Final { (c0, g0, w0) } else { ground(&f.moves, self.cur + 1) };
                let k = ease(((s / m.dur() as f32 - 0.55) / 0.45).clamp(0.0, 1.0));
                let (c, g, w) = (c0 + (c1 - c0) * k, g0 + (g1 - g0) * k, w0 + (w1 - w0) * k);
                ([c - g, c + g], [w, -w])
            }
            _ => ([-GAP, GAP], [0.0; 2]),
        };
        let mut x = x0;
        // (and how far off the line between them, each: stepping across it or thrown into a wall)
        let mut z = z0;
        let mut spin_yaw = [0.0f32; 2];
        let base_stance = [stance_of(self.looks[lanes[0]].style), stance_of(self.looks[lanes[1]].style)];
        let mut pose = base_stance;
        let (mut glow, mut flash, mut palm) = ([0f32; 2], [0f32; 2], [0f32; 2]);
        let (mut shake, mut light) = (0f32, 0f32);
        let mut proj: Option<(f32, f32, usize, f32)> = None;
        let mut sparks: Option<(f32, f32, f32, bool, f32)> = None;
        // (wall-slam impact FX: x, y, z, age, attacker; and spinning aerial kick arc trail: x, y, z, progress, attacker)
        let mut wall_hit: Option<(f32, f32, f32, f32, usize)> = None;
        // (a squash throw slammed into the floor: x, z, age, attacker; one into the camera: how long
        // since; and, while someone flies at the camera, where the two stood, for it to follow
        // them, not the one coming at it)
        let mut floor_hit: Option<(f32, f32, f32, usize)> = None;
        let mut lens_hit: Option<f32> = None;
        let mut cam_x: Option<[f32; 2]> = None;
        let lens_crack = self.lens_crack();
        let mut spin_arc: Option<(f32, f32, f32, f32, usize)> = None;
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
        // (each blow aimed at the one it's at, by IK: what with, how far into the blow, and the
        // blow's own spot on them, a little off centre, the same each time it's played)
        let mut aims: [Option<(Aim, f32, u32)>; 2] = [None; 2];
        if let Some(m) = &mv {
            if let Some(imp) = m.kind.impact() {
                let (w, o) = (m.w, 1 - m.w);
                let face = if w == 0 { 1.0 } else { -1.0 };
                let d = m.kind.dur() as f32;
                let imp = imp as f32;
                let style_w = self.looks[lanes[w]].style;
                let tech = pick_technique(style_w, m);
                let body = body_blow(m, tech);
                // (a hit stops time for a moment, as in the arcades; wall slams & force pushes hold longer)
                let hold = if m.kind == Kind::ForcePush && tech == Technique::Standard {
                    0.28
                } else if tech == Technique::WallThrow {
                    0.16
                } else {
                    0.09
                };
                let s = s - (s - imp * d).clamp(0.0, hold) * 0.8;
                let t = (s / d).min(1.0);
                let ranged = tech == Technique::Standard
                    && (matches!(m.kind, Kind::Special | Kind::Revert | Kind::ForcePush) || (m.kind == Kind::Super && m.n == 0));
                let reach = match tech {
                    Technique::WallThrow => 0.62,
                    Technique::Trip => 1.25,
                    Technique::AirSpinKick | Technique::HelicopterKick => 1.32,
                    Technique::FlyingKnee => 0.92,
                    Technique::SpinElbow | Technique::BoxerFlurry | Technique::UppercutLaunch => 0.98,
                    Technique::HaymakerSmash => 1.02,
                    Technique::Standard => match m.kind {
                        Kind::Kick => 1.35,
                        Kind::Sweep => 1.4,
                        _ => 1.05,
                    },
                };
                if !ranged {
                    // (stepping/leaping in to strike, then stepping back out)
                    let in_k = if tech == Technique::WallThrow {
                        bump(t, 0.0, imp * 0.42, 0.96)
                    } else {
                        bump(t, 0.0, imp * 0.8, 1.0)
                    };
                    x[w] += face * ((x[o] - x[w]).abs() - reach).max(0.0) * in_k;
                }
                let sw = &base_stance[w];
                let so = &base_stance[o];
                // Attacker choreography by technique
                match tech {
                    Technique::AirSpinKick => {
                        let air = bump(t, 0.08, imp * 0.92, (imp + 0.36).min(0.98));
                        let kick_k = bump(t, imp * 0.55, imp, (imp + 0.3).min(0.98));
                        let spin_k = ease(((t - 0.1) / (imp + 0.22 - 0.1)).clamp(0.0, 1.0));
                        pose[w] = mix(sw, &pose_of("spin_kick"), kick_k);
                        pose[w][Y] += 0.78 * air;
                        spin_yaw[w] = -face * std::f32::consts::TAU * spin_k;
                        if air > 0.25 {
                            spin_arc = Some((x[w] + face * 0.35, 1.25 + pose[w][Y] * 0.85, z[w], spin_k, w));
                        }
                    }
                    Technique::HelicopterKick => {
                        let air = bump(t, 0.06, imp * 0.9, (imp + 0.38).min(0.98));
                        let kick_k = bump(t, imp * 0.45, imp, (imp + 0.34).min(0.98));
                        let spin_k = ease(((t - 0.08) / (imp + 0.28 - 0.08)).clamp(0.0, 1.0));
                        pose[w] = mix(sw, &pose_of("heli_kick"), kick_k);
                        pose[w][Y] += 0.95 * air;
                        spin_yaw[w] = -face * std::f32::consts::TAU * 1.5 * spin_k;
                        if air > 0.2 {
                            spin_arc = Some((x[w] + face * 0.3, 1.35 + pose[w][Y] * 0.8, z[w], spin_k, w));
                        }
                    }
                    Technique::Trip => {
                        let is_capo = style_w == FightStyle::Capoeira;
                        let strike = pose_of(if is_capo { "rasteira" } else { "sweep" });
                        let k = bump(t, imp * 0.45, imp, (imp + 0.34).min(1.0));
                        pose[w] = mix(sw, &strike, k);
                        if is_capo {
                            let spin_k = ease(((t - imp * 0.35) / 0.52).clamp(0.0, 1.0));
                            spin_yaw[w] = -face * std::f32::consts::TAU * spin_k;
                        }
                    }
                    Technique::WallThrow => {
                        // Phase 1: clinch & grab (0..imp*0.62); Phase 2: heave & hurl toward back wall!
                        let grab_k = bump(t, 0.14, imp * 0.48, imp * 0.72);
                        let heave_k = bump(t, imp * 0.56, imp * 0.82, 0.96);
                        let p = mix(sw, &pose_of("grab"), grab_k);
                        pose[w] = mix(&p, &pose_of("throw"), heave_k);
                        if !m.block && m.evade == 0 && toss_of(m) == Toss::Ground {
                            // (driving them down into the floor: bent over it, knees giving)
                            pose[w][LEAN] += 0.55 * heave_k;
                            pose[w][CROUCH] += 0.3 * heave_k;
                        }
                        palm[w] = (grab_k + heave_k).clamp(0.0, 1.0);
                        // Turn shoulders slightly toward the back wall as they hurl the opponent
                        spin_yaw[w] = face * 0.65 * heave_k;
                    }
                    Technique::FlyingKnee => {
                        let air = bump(t, 0.1, imp * 0.88, (imp + 0.34).min(0.98));
                        let knee_k = bump(t, imp * 0.5, imp, (imp + 0.32).min(0.98));
                        pose[w] = mix(sw, &pose_of("flying_knee"), knee_k);
                        pose[w][Y] += 0.64 * air;
                    }
                    Technique::SpinElbow => {
                        let k = bump(t, imp * 0.48, imp, (imp + 0.32).min(1.0));
                        let spin_k = ease(((t - imp * 0.32) / 0.48).clamp(0.0, 1.0));
                        pose[w] = mix(sw, &pose_of("spin_elbow"), k);
                        spin_yaw[w] = face * std::f32::consts::TAU * spin_k;
                    }
                    Technique::BoxerFlurry => {
                        // Rapid 1-2-3 jab-cross-hook flurry!
                        let b1 = bump(t, imp * 0.25, imp * 0.48, imp * 0.68);
                        let b2 = bump(t, imp * 0.52, imp * 0.76, imp * 0.95);
                        let b3 = bump(t, imp * 0.78, imp, (imp + 0.28).min(1.0));
                        let mut p = *sw;
                        let r_p = pose_of("punch");
                        let mut l_p = r_p;
                        l_p.swap(SHL, SHR);
                        l_p.swap(ELL, ELR);
                        l_p[TWIST] = -r_p[TWIST];
                        p = mix(&p, &l_p, b1);
                        p = mix(&p, &r_p, b2);
                        p = mix(&p, &l_p, b3);
                        pose[w] = p;
                    }
                    Technique::UppercutLaunch => {
                        let dip = bump(t, 0.08, imp * 0.52, imp * 0.78);
                        let up = bump(t, imp * 0.68, imp, (imp + 0.34).min(1.0));
                        let mut p = *sw;
                        p[CROUCH] += 0.38 * dip;
                        p[SHR] -= 0.75 * dip;
                        p[TWIST] += 0.45 * dip;
                        pose[w] = mix(&p, &pose_of("uppercut"), up);
                        pose[w][Y] += 0.24 * up;
                    }
                    Technique::HaymakerSmash => {
                        let wind = mix(sw, &pose_of("windup"), bump(t, 0.04, imp * 0.45, imp * 0.75));
                        pose[w] = mix(&wind, &pose_of("haymaker"), bump(t, imp * 0.62, imp, (imp + 0.34).min(1.0)));
                    }
                    Technique::Standard => {
                        let name = match m.kind {
                            Kind::Punch | Kind::Rebase => "punch",
                            Kind::Kick => "kick",
                            Kind::Sweep => "sweep",
                            Kind::Special | Kind::Revert | Kind::ForcePush => "special",
                            _ => "super",
                        };
                        let strike = pose_of(name);
                        pose[w] = if m.kind == Kind::Super {
                            let wind = mix(sw, &pose_of("windup"), bump(t, 0.0, 0.25, imp * 0.8));
                            mix(&wind, &strike, bump(t, imp * 0.6, imp, 0.95))
                        } else if matches!(m.kind, Kind::Special | Kind::Revert | Kind::ForcePush) {
                            let wind = mix(sw, &pose_of("windup"), bump(t, 0.0, imp * 0.35, imp * 0.6));
                            mix(&wind, &strike, bump(t, imp * 0.45, imp * 0.65, 1.0))
                        } else {
                            mix(sw, &strike, bump(t, imp * 0.55, imp, (imp + 0.35).min(1.0)))
                        };
                    }
                }
                let fist = if body { Aim::Body } else { Aim::Punch };
                let aim = match tech {
                    Technique::Standard => match m.kind {
                        Kind::Punch | Kind::Rebase => Some((fist, bump(t, imp * 0.55, imp, (imp + 0.35).min(1.0)))),
                        Kind::Kick => Some((Aim::Kick, bump(t, imp * 0.55, imp, (imp + 0.35).min(1.0)))),
                        Kind::Special | Kind::Revert | Kind::ForcePush => Some((Aim::Both, bump(t, imp * 0.45, imp * 0.65, 1.0))),
                        _ => None,
                    },
                    Technique::HaymakerSmash => Some((fist, bump(t, imp * 0.62, imp, (imp + 0.34).min(1.0)))),
                    // Spins, trips, wall throws, flying knees & uppercuts use their own full-body arcs
                    _ => None,
                };
                aims[w] = aim.map(|(a, k)| (a, k, m.commit.wrapping_mul(31).wrapping_add(m.n)));
                if let Some((Aim::Body, k)) = aim {
                    // (down to it: the knees bent and the chest over, the fist driven up and in)
                    pose[w][CROUCH] += 0.22 * k;
                    pose[w][LEAN] += 0.14 * k;
                }
                // Open hands & thrust palms forward toward the opponent for Force Push / energy blasts!
                if tech == Technique::Standard && matches!(m.kind, Kind::ForcePush | Kind::Special | Kind::Super | Kind::Revert) {
                    palm[w] = bump(t, 0.06, imp * 0.45, 0.96);
                }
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
                if m.kind == Kind::ForcePush && tech == Technique::Standard {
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
                let toss = (tech == Technique::WallThrow && !m.block && m.evade == 0).then(|| toss_of(m));
                // (thrown at the camera: to just in front of its lens, where it was last frame, a
                // little in from it toward the fight)
                let lens = {
                    let e = self.scene.eye;
                    let to = sub([x0[0] * 0.5 + x0[1] * 0.5, 1.15, 0.0], e);
                    let l = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt().max(1e-3);
                    let k = (1.35 / l).min(0.6);
                    [e[0] + to[0] * k, e[1] + to[1] * k, e[2] + to[2] * k]
                };
                if toss == Some(Toss::Camera) {
                    cam_x = Some(x);
                }
                // Wall Throw pre-impact flight: victim is grabbed, lifted, and hurled into the back
                // wall, slammed down into the floor, or thrown at the camera
                if let Some(toss) = toss {
                    let wall_z = room_wall_z(self.room);
                    let launch_at = imp * 0.58;
                    if t >= imp * 0.28 && t < launch_at {
                        let g = ease((t - imp * 0.28) / (launch_at - imp * 0.28));
                        pose[o] = mix(so, &pose_of("juggled"), g * 0.55);
                        if toss == Toss::Ground {
                            // (hoisted up over the thrower's head)
                            pose[o][Y] += 1.05 * g;
                            x[o] += -face * 0.5 * g;
                            pose[o][FALL] = -0.9 * g;
                        } else {
                            pose[o][Y] += 0.35 * g;
                            x[o] += -face * 0.22 * g;
                        }
                        free[o] = 0.0;
                    } else if t >= launch_at && t < imp {
                        let lin = (t - launch_at) / (imp - launch_at);
                        let fly = ease(lin);
                        match toss {
                            Toss::Wall => {
                                z[o] = wall_z * fly;
                                x[o] += face * 0.95 * fly;
                                pose[o] = mix(&pose_of("juggled"), &pose_of("wall_splat"), fly);
                                pose[o][Y] = 0.35 + (fly * PI).sin() * 0.72 + fly * 0.35;
                                pose[o][FALL] = -0.55 * fly;
                                spin_yaw[o] = -face * 0.45 * fly;
                            }
                            Toss::Ground => {
                                // (over the top and down, faster as it comes: flat on their back)
                                let down = lin * lin;
                                x[o] += face * (-0.5 + 1.35 * fly);
                                pose[o] = mix(&pose_of("juggled"), &pose_of("ko"), fly);
                                pose[o][Y] = 1.05 * (1.0 - down) + (lin * PI).sin() * 0.3;
                                pose[o][FALL] = -0.9 - 0.6 * fly;
                            }
                            Toss::Camera => {
                                // (hurled at us, turning to face us, arms flung wide)
                                let (sx, sz) = (x[o] - face * 0.22, z[o]);
                                x[o] = sx + (lens[0] - sx) * fly;
                                z[o] = sz + (lens[2] - sz) * fly;
                                pose[o] = mix(&pose_of("juggled"), &pose_of("wall_splat"), fly);
                                pose[o][Y] = 0.35 + (lens[1] - 1.25 - 0.35) * fly + (fly * PI).sin() * 0.5;
                                pose[o][FALL] = 0.15 * fly;
                                spin_yaw[o] = face * FRAC_PI_2 * fly;
                            }
                        }
                        free[o] = 0.0;
                    }
                }
                if t >= imp {
                    let after = (t - imp) / (1.0 - imp);
                    let sa = after * d;
                    if toss == Some(Toss::Ground) {
                        // Slammed flat into the floor: a bounce, a moment out on it, then up again
                        // (or not, a K.O.)
                        let lx = x[o] + face * 0.85;
                        x[o] = lx;
                        let bounce = (1.0 - sa / 0.35).max(0.0) * (sa / 0.35 * PI).sin().max(0.0) * 0.22;
                        if m.ko {
                            let since = self.clock as f32 - imp * d;
                            let (p, slide) = knockdown(since.max(0.0), (m.dmg as f32 / 35.0).clamp(0.3, 1.0), &pose_of("ko"));
                            pose[o] = p;
                            pose[o][Y] += bounce;
                            x[o] += face * slide * 0.3;
                        } else {
                            let up = ease(((after - 0.45) / 0.5).clamp(0.0, 1.0));
                            pose[o] = mix(&pose_of("ko"), so, up);
                            pose[o][FALL] = -1.5 * (1.0 - up);
                            pose[o][Y] = bounce * (1.0 - up);
                            x[o] = lx + (x0[o] - lx) * up * 0.6;
                        }
                        if sa < 0.7 {
                            floor_hit = Some((lx, z[o], sa / 0.7, w));
                        }
                        shake = (1.0 - after * 3.0).max(0.0) * 0.26;
                        light = (1.0 - after * 5.0).max(0.0) * 0.9;
                        punch = (1.0 - after * 2.5).max(0.0) * 0.35;
                        flash[o] = (1.0 - after * 4.0).max(0.0) * 1.5;
                        cheer = (1.0 - after).max(0.0);
                    } else if toss == Some(Toss::Camera) {
                        // Smack into the lens: splayed on it a moment, sliding down it to the floor,
                        // then back to the fight (or left lying there, a K.O.)
                        let since = (self.clock as f32 - imp * d).max(0.0);
                        let (lx, lz, ly) = (lens[0], lens[2], lens[1] - 1.25);
                        let stuck = 0.3;
                        let slide = ease(((since - stuck) / 0.45).clamp(0.0, 1.0));
                        x[o] = lx;
                        z[o] = lz;
                        pose[o] = mix(&pose_of("wall_splat"), &pose_of("ko"), slide);
                        pose[o][Y] = ly * (1.0 - slide) + (since * 40.0).sin() * 0.012 * (1.0 - since / stuck).max(0.0);
                        pose[o][FALL] = 0.15 * (1.0 - slide) - 1.3 * slide;
                        spin_yaw[o] = face * FRAC_PI_2 * (1.0 - slide * 0.6);
                        if !m.ko {
                            // (and back, as the move ends)
                            let back = ease(((after - 0.6) / 0.4).clamp(0.0, 1.0));
                            x[o] = lx + (x0[o] - lx) * back;
                            z[o] = lz + (z0[o] - lz) * back;
                            pose[o] = mix(&pose[o], so, back);
                            spin_yaw[o] *= 1.0 - back;
                            if let Some(c) = &mut cam_x {
                                c[o] += (x[o] - c[o]) * back;
                            }
                        }
                        lens_hit = Some(since);
                        shake = (1.0 - since * 2.2).max(0.0) * 0.35;
                        light = (1.0 - since * 6.0).max(0.0) * 1.4;
                        flash[o] = (1.0 - since * 4.0).max(0.0) * 1.2;
                        cheer = (1.0 - after).max(0.0);
                    } else if tech == Technique::WallThrow && !m.block && m.evade == 0 {
                        // Victim slams into the back wall, splats, peels down to the floor, and recovers (or KOs)!
                        let wall_z = room_wall_z(self.room);
                        let splat_end = 0.28;
                        if m.ko {
                            let since = self.clock as f32 - imp * d;
                            if since < 0.26 {
                                z[o] = wall_z;
                                x[o] += face * 0.95;
                                pose[o] = pose_of("wall_splat");
                                pose[o][Y] = 0.7 * (1.0 - since / 0.26 * 0.35);
                                pose[o][FALL] = -0.55;
                            } else {
                                let (p, slide) = knockdown(since - 0.26, (m.dmg as f32 / 35.0).clamp(0.3, 1.0), &pose_of("wall_splat"));
                                z[o] = (wall_z + (since - 0.26).min(0.6) * 1.1).min(wall_z + 0.75);
                                x[o] += face * (0.95 + slide * 0.4);
                                pose[o] = p;
                            }
                        } else if after < splat_end {
                            let k = after / splat_end;
                            z[o] = wall_z;
                            x[o] += face * 0.95;
                            pose[o] = pose_of("wall_splat");
                            pose[o][Y] = 0.7 * (1.0 - ease(k) * 0.85);
                            pose[o][FALL] = -0.55 - 0.55 * ease(k);
                        } else {
                            // Peel off wall onto floor, bounce, and scramble back into the lane
                            let rec = (after - splat_end) / (1.0 - splat_end);
                            let on_floor = bump(rec, 0.0, 0.28, 0.78);
                            let back = ease(((rec - 0.22) / 0.78).clamp(0.0, 1.0));
                            z[o] = wall_z * (1.0 - back);
                            x[o] += face * 0.95 * (1.0 - back);
                            pose[o] = mix(so, &pose_of("ko"), on_floor * 0.88);
                            pose[o][FALL] = -1.35 * on_floor;
                        }
                        if sa < 0.65 {
                            wall_hit = Some((x[o], 1.15, wall_z, sa / 0.65, w));
                        }
                        shake = (1.0 - after * 3.0).max(0.0) * 0.22;
                        light = (1.0 - after * 5.0).max(0.0) * 1.1;
                        punch = (1.0 - after * 2.5).max(0.0) * 0.45;
                        flash[o] = (1.0 - after * 4.0).max(0.0) * 1.5;
                        cheer = (1.0 - after).max(0.0);
                    } else {
                        let kb = if m.block {
                            0.25
                        } else {
                            let base_kb = 0.5 + m.dmg as f32 / 30.0;
                            base_kb * match tech {
                                Technique::HelicopterKick | Technique::HaymakerSmash => 1.55,
                                Technique::AirSpinKick | Technique::FlyingKnee => 1.3,
                                Technique::Standard if m.kind == Kind::ForcePush => 2.2,
                                _ => 1.0,
                            }
                        };
                        if !m.ko {
                            x[o] += face * kb * ease((after * 2.5).min(1.0)) * (1.0 - ease((after * 1.4 - 0.4).max(0.0)));
                        }
                        pose[o] = if m.block {
                            mix(so, &pose_of("block"), bump(t, imp - 0.1, imp + 0.05, 1.0))
                        } else if m.ko {
                            // (knocked out: the fall is physics from here, the clock unslowed)
                            let since = self.clock as f32 - imp * d;
                            let (p, slide) = knockdown(since, (m.dmg as f32 / 40.0).clamp(0.0, 1.0), &mix(so, &pose_of("hit"), 0.8));
                            x[o] += face * (0.25 + slide);
                            p
                        } else if tech == Technique::Trip {
                            // Tripped clean off their feet: legs fly up, body slaps the floor (ground_resolve), then kip-up!
                            let trip_k = bump(after, 0.0, 0.34, 0.95);
                            let pop = (after / 0.25 * PI).sin().max(0.0) * if after < 0.25 { 1.0 } else { 0.0 };
                            let mut p = mix(so, &pose_of("ko"), ease(trip_k));
                            p[FALL] = -1.46 * ease(trip_k);
                            p[Y] = 0.28 * pop;
                            p[HIPL] += 0.55 * pop;
                            p[HIPR] += 0.45 * pop;
                            p
                        } else if tech == Technique::UppercutLaunch {
                            // Launched upward into a high juggle arc before dropping back down!
                            let air = (after / 0.72 * PI).sin().max(0.0) * if after < 0.72 { 1.0 } else { 0.0 };
                            let mut p = mix(so, &pose_of("juggled"), air);
                            p[Y] = 0.88 * air;
                            p[FALL] = -0.52 * air;
                            p
                        } else if body {
                            // (winded: folding over it, slower to come back up than from a blow to the head)
                            mix(so, &pose_of("gut"), bump(t, imp - 0.01, imp + 0.07, (imp + 0.55).min(1.0)))
                        } else {
                            mix(so, &pose_of("hit"), bump(t, imp - 0.01, imp + 0.05, (imp + 0.4).min(1.0)))
                        };
                        flash[o] = if m.block { 0.0 } else { (1.0 - after * 5.0).max(0.0) * 1.5 };
                        shake = (1.0 - after * 4.0).max(0.0) * if m.block { 0.02 } else { 0.05 + m.dmg as f32 / 350.0 };
                        light = if m.block { 0.0 } else { (1.0 - after * 6.0).max(0.0) * (0.3 + m.dmg as f32 / 60.0) };
                        cheer = (1.0 - after).max(0.0) * if m.block { 0.3 } else { 1.0 };
                        if m.kind == Kind::ForcePush && tech == Technique::Standard {
                            // (the screen shakes hard, the light whites out, the camera punches in)
                            shake = (1.0 - sa / 0.9).max(0.0).powi(2) * 0.3;
                            light = (1.0 - sa / 0.5).max(0.0) * 1.6;
                            punch = (1.0 - sa / 0.6).max(0.0);
                        }
                        if sa < 0.4 {
                            let y = match tech {
                                Technique::Trip => 0.32,
                                Technique::AirSpinKick | Technique::HelicopterKick => 1.55,
                                Technique::FlyingKnee => 1.25,
                                Technique::UppercutLaunch => 1.65,
                                _ if body => 1.1,
                                _ => match m.kind {
                                    Kind::Sweep => 0.35,
                                    Kind::Kick => 1.2,
                                    _ => 1.45,
                                },
                            };
                            sparks = Some((x[o] - face * 0.2, y, sa / 0.4, m.block, m.dmg as f32 + (m.ts as f32 % 97.0)));
                        }
                    }
                    if sa < 0.9 && !m.block {
                        dmg = [x[o], o as f32, sa / 0.9, m.dmg as f32];
                    }
                } else if !ranged && t > imp * 0.5 && tech != Technique::WallThrow {
                    // (the defender braces as the blow comes)
                    pose[o] = mix(so, &pose_of("block"), if m.block { bump(t, imp * 0.5, imp, 1.0) } else { 0.0 });
                }
                // (the attacker is busy until the move's end; the defender until it comes, and as they
                // recover)
                free[w] = ((t - 0.85) / 0.15).clamp(0.0, 1.0);
                free[o] = if tech == Technique::WallThrow && !m.block && m.evade == 0 {
                    0.0
                } else if t < imp {
                    (1.0 - t / (imp * 0.6)).clamp(0.0, 1.0)
                } else {
                    (((t - imp) / (1.0 - imp)) * 2.0 - 1.0).clamp(0.0, 1.0)
                };
                if m.evade > 0 {
                    // ducking under, or jumping over: the blow goes by, nothing is knocked back
                    let (name, from) = if m.evade == 1 { ("duck", imp - 0.22) } else { ("hop", imp - 0.18) };
                    let k = bump(t, from, imp - 0.02, (imp + 0.38).min(1.0));
                    pose[o] = mix(so, &pose_of(name), k);
                    x[o] = x0[o];
                    z[o] = z0[o];
                    sparks = None;
                    wall_hit = None;
                    free[o] = 0.0;
                }
                if m.ko && t >= imp {
                    free[o] = 0.0;
                }
                if m.ko && s > d {
                    free = [0.0; 2];
                    let lk = &self.looks[lanes[w]];
                    pose[w] = arms_up(sw, &victory(lk.victory, 0.0, lk.tempo, lk.lefty, 0.0), (s - d) / 1.1);
                    cheer = 1.0;
                }
            } else if matches!(m.kind, Kind::Undo | Kind::Hotfix) {
                // healing: a green glow, sparkles rising, the number
                let t = s / m.kind.dur() as f32;
                free[m.w] = 0.0;
                pose[m.w] = mix(&STANCE, &pose_of("charge"), bump(t, 0.0, 0.3, 1.0));
                heal_fx = Some((m.w, t));
                if m.heal > 0 && t < 0.9 {
                    dmg = [x[m.w], m.w as f32, t / 0.9, -(m.heal as f32)];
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
                    dmg = [x[m.w], m.w as f32, (t - 0.35) / 0.6, -(m.heal as f32)];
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
                    pose[wi] = arms_up(&pose[wi], &win, c / 1.1);
                }
                if s > 1.4 {
                    focus = Some((wi, ease(((s - 1.4) / 2.4).min(1.0))));
                }
                cheer = 1.0;
            } else if m.kind == Kind::Round && s < 1.5 {
                // (walking in from the corners, varied per fight/round: the walk cycle strides them in)
                for w in 0..2 {
                    let l = &self.looks[lanes[w]];
                    let face = if w == 0 { 1.0 } else { -1.0 };
                    let fight_seed = self.fight.as_ref().map_or(0u8, |f| (f.moves.len() as u8).wrapping_mul(w as u8 + 1));
                    let walk_style = l.moves.wrapping_add((self.cur as u8).wrapping_mul(3)).wrapping_add(fight_seed);
                    let (k, off) = walk_in(walk_style, s / 1.5, face, &mut pose[w]);
                    x[w] = -face * 2.6 + face * (2.6 - GAP) * k;
                    z[w] = off;
                }
                free = [ease(((s - 1.32) / 0.18).clamp(0.0, 1.0)); 2];
            }
        }

        // combatants between blows: each their own way (see between_blows), to confuse the other;
        // the walk cycle steps their feet through it
        for k in 0..2 {
            let l = &self.looks[lanes[k]];
            let face = if k == 0 { 1.0 } else { -1.0 };
            between_blows(l.moves, l.sway, l.tempo, time + k as f32 * 2.3, free[k], face, &mut x[k], &mut z[k], &mut pose[k]);
        }

        // where each fighter is drawn, and how: a pair fight's two in their lanes; the arena's two at
        // it in the lanes (walking there from wherever they were), the rest against the ropes,
        // facing the action, bobbing on their toes; those eliminated, gone
        let dt = self.last_dt.max(0.0);
        let mut spots = [Spot::lane(0, -GAP); MAX_FIGHTERS];
        let mut rpose = [STANCE; MAX_FIGHTERS];
        let (mut rglow, mut rflash, mut rpalm) = ([0f32; MAX_FIGHTERS], [0f32; MAX_FIGHTERS], [0f32; MAX_FIGHTERS]);
        let mut shown = [false; MAX_FIGHTERS];
        if !arena {
            if self.intro && intro_shot(self.intro_t).0 == 1 {
                // (the face-off: the two stepped in, nose to nose)
                let (mx, mz) = ((x[0] + x[1]) / 2.0, (z[0] + z[1]) / 2.0);
                let (dx, dz) = (x[1] - x[0], z[1] - z[0]);
                let n = (dx * dx + dz * dz).sqrt().max(1e-3);
                for (k, side) in [(0, -1.0f32), (1, 1.0)] {
                    x[k] = mx + side * 0.58 * dx / n;
                    z[k] = mz + side * 0.58 * dz / n;
                }
            }
            for k in 0..2 {
                // (facing each other, wherever they've stepped, plus any full-body spin from spin kicks/elbows/throws)
                let o = 1 - k;
                spots[k] = Spot::facing(x[k], z[k], x[o] - x[k], z[o] - z[k]);
                spots[k].yaw += spin_yaw[k];
                rpose[k] = pose[k];
                if self.intro {
                    // the pre-fight intro: staring the camera down, alone; the face-off, turned to
                    // each other; each warming up their own way, turned to the camera as it circles
                    // them (each keeping their own side, so they don't flip as it goes round)
                    let (shot, who) = intro_shot(self.intro_t);
                    if shot != 1 {
                        let e = self.scene.eye;
                        let (dx, dz) = (e[0] - x[k], e[2] - z[k]);
                        spots[k].yaw = if spots[k].flip { dz.atan2(-dx) } else { (-dz).atan2(dx) };
                    }
                    let since = intro_since(self.intro_t);
                    rpose[k] = match shot {
                        0 if who == k => intro_stare(&base_stance[k], since),
                        1 => intro_face_off(&base_stance[k], since, k),
                        _ => warm_up(&base_stance[k], self.intro_t - INTRO_WIDE + k as f32 * 0.9, self.warm_style(k)),
                    };
                }
                rglow[k] = glow[k];
                rflash[k] = flash[k];
                rpalm[k] = palm[k];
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
                        // (off the line their own way, facing the other wherever they've stepped)
                        let o = 1 - s;
                        spots[k] = Spot::facing(sx, a[1] + z[s], x[o] - x[s], z[o] - z[s]);
                        spots[k].yaw += spin_yaw[s];
                        rpose[k] = pose[s];
                        rglow[k] = glow[s];
                        rflash[k] = flash[s];
                        rpalm[k] = palm[s];
                    }
                    None => {
                        // (at the ropes: facing the two at it, bobbing, now and then a fist up)
                        spots[k] = Spot::facing(a[0], a[1], mid - a[0], -a[1]);
                        let ph = time * 1.3 + k as f32 * 1.9;
                        let mut p = STANCE;
                        p[CROUCH] += 0.06 + 0.05 * (ph * 2.0).sin();
                        p[TWIST] += 0.12 * (ph * 0.7).sin();
                        p[LEAN] += 0.05 * (ph * 1.1).sin();
                        // (a fist up now and then while the crowd's roaring, raised and lowered as a
                        // person does, not flicked)
                        let lift = ((ph * 0.5).sin() - 0.1) / 0.5 * (cheer * 1.6).min(1.0);
                        if lift > 0.0 {
                            let mut up = p;
                            (up[SHR], up[ABR], up[ELR]) = (0.5, 2.5, 0.4);
                            p = arms_up(&p, &up, lift);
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

        // each their own: their shoulders' width (their body's), how they stand and the small
        // movements no one holds still through
        for k in (0..MAX_FIGHTERS).filter(|&k| shown[k]) {
            rpose[k][SHW] = body_shoulder(&self.looks[k]);
            humanize(&mut rpose[k], name_hash(&self.look_names[k]) ^ k as u32, time);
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
                // (stepping sideways steps too: the cycle runs with the sideways distance where
                // that's most of it)
                let (fwd, side) = (dx * f[0] + dz * f[1], -dx * f[1] + dz * f[0]);
                w.0 += if fwd.abs() >= side.abs() { fwd } else { side.abs() } / STRIDE * PI;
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

        // the blows, aimed: the fist at the head, the hands at the chest, the foot at the body of
        // the one it's at, where they really are (their height, their crouch, their lean), a little
        // off centre, as each blow is its own; just short of it (it lands on them, not in them)
        for s in 0..2 {
            let Some((aim, k, seed)) = aims[s] else { continue };
            let (a, b) = (lanes[s], lanes[1 - s]);
            if !shown[a] || !shown[b] {
                continue;
            }
            let height = |k: usize| if self.looks[k].elite { 1.05 } else { self.looks[k].height };
            let foe = world_bones(&spots[b], &rpose[b], time + b as f32 * 1.7, height(b));
            let off = |i: u32| hash(seed.wrapping_mul(5).wrapping_add(i)) - 0.5;
            let mut target = match aim {
                Aim::Punch => world(&foe[B_HEAD], [0.0, -0.095 + off(1) * 0.055, off(2) * 0.075]),
                Aim::Body => world(&foe[B_TORSO], [0.0, 0.17 + off(1) * 0.06, off(2) * 0.1]),
                Aim::Both => world(&foe[B_TORSO], [0.0, 0.42 + off(1) * 0.08, 0.0]),
                Aim::Kick => world(&foe[B_TORSO], [0.0, 0.22 + off(1) * 0.16, 0.0]),
            };
            // (to their front, not their middle: back towards the one striking)
            let me = world(&world_bones(&spots[a], &rpose[a], time + a as f32 * 1.7, height(a))[B_TORSO], [0.0, 0.58, 0.0]);
            let toward = norm(sub([me[0], target[1], me[2]], target));
            let depth = if aim == Aim::Kick { 0.13 } else if aim == Aim::Both { 0.13 } else { 0.11 };
            target = add3(target, [toward[0] * depth, 0.0, toward[2] * depth]);
            aim_at(&mut rpose[a], &spots[a], time + a as f32 * 1.7, height(a), aim, target, k);
        }

        // the heads: each looks at what they're watching, by IK (the two at it, each other's face;
        // at the ropes, the two at it; the winner, at the end, up to the crowd), turning to it as a
        // person does, over a moment, not at once; and a little wander of their own
        {
            let height = |k: usize| if self.looks[k].elite { 1.05 } else { self.looks[k].height };
            let head_of = |k: usize| world(&world_bones(&spots[k], &rpose[k], time + k as f32 * 1.7, height(k))[B_HEAD], [0.06, 0.01, 0.0]);
            let both = (shown[lanes[0]] && shown[lanes[1]]).then(|| (head_of(lanes[0]), head_of(lanes[1])));
            let ease_in = 1.0 - (-dt * 6.0).exp();
            for k in (0..MAX_FIGHTERS).filter(|&k| shown[k]) {
                let lane = lanes.iter().position(|&l| l == k);
                let mut target = match (lane, both) {
                    (Some(s), Some(h)) => Some(if s == 0 { h.1 } else { h.0 }),
                    (None, Some(h)) => Some(mid3(h.0, h.1)),
                    _ => None,
                };
                if let (Some((wi, kf)), Some(s)) = (focus, lane) {
                    if s == wi {
                        let crowd = world(&world_bones(&spots[k], &rpose[k], time + k as f32 * 1.7, height(k))[B_TORSO], [3.0, 2.4, 0.0]);
                        target = Some(match target {
                            Some(t) => add3(t, mul3(sub(crowd, t), kf)),
                            None => crowd,
                        });
                    }
                }
                let mut aimed = rpose[k];
                if let Some(t) = target {
                    head_look(&mut aimed, &spots[k], time + k as f32 * 1.7, height(k), t, 1.0);
                }
                let h = &mut self.head[k];
                h.0 += (aimed[TURN] - h.0) * ease_in;
                h.1 += (aimed[NOD] - h.1) * ease_in;
                let seed = name_hash(&self.look_names[k]) ^ k as u32;
                // (how it's going for them: striking, hit, down, winning, cheering)
                let strike = lane.and_then(|s| aims[s]).map_or(0.0, |a| a.1);
                let hit = (rflash[k] / 1.2).clamp(0.0, 1.0);
                let down = rpose[k][FALL] != 0.0;
                let won = match (focus, lane) {
                    (Some((wi, kf)), Some(s)) if s == wi => kf,
                    _ => 0.0,
                };
                let cheering = if lane.is_none() { cheer } else { 0.0 };
                // the head, alive: a glance away now and then, a little tilt; tucked into a blow,
                // snapped back by one, thrown back and shaking in joy
                let glance = bump((time * 0.19 + hash(seed) * 7.0).fract(), 0.0, 0.04, 0.22) * if hash(seed ^ 3) < 0.5 { -1.0 } else { 1.0 };
                let joy = (time * 2.6).sin() * if hash(seed ^ 9) < 0.5 { 1.0 } else { 0.0 };
                rpose[k][TURN] = h.0 + 0.05 * wobble(seed ^ 0x51ED, time * 0.7) + 0.35 * glance * (1.0 - won) + 0.14 * joy * won;
                rpose[k][NOD] = h.1 + 0.03 * wobble(seed ^ 0x2C1B, time * 0.6) - 0.14 * strike + 0.32 * hit + 0.28 * won;
                rpose[k][TILT] = 0.06 * wobble(seed ^ 0x7A3, time * 0.5) + 0.18 * hit * if hash(seed ^ 5) < 0.5 { -1.0 } else { 1.0 } + 0.1 * (time * 1.3).sin() * won;
                // the face: how they feel (concentrating while they size each other up; effort in a
                // blow; pain from one; slack, down; joy, winning or cheering), eased in and out
                let mut want = [0.0f32, 0.0, -0.35];
                let mix_in = |w: &mut [f32; 3], to: [f32; 3], k: f32| {
                    for i in 0..3 {
                        w[i] += (to[i] - w[i]) * k.clamp(0.0, 1.0);
                    }
                };
                mix_in(&mut want, [0.35, -0.45, -0.85], strike);
                mix_in(&mut want, [0.6, -0.7, 0.6], hit);
                if down {
                    want = [0.35, 0.0, 0.0];
                }
                mix_in(&mut want, [0.22 + 0.16 * (time * 3.1).sin().abs(), 1.0, 0.55], won);
                mix_in(&mut want, [0.18 + 0.12 * (time * 2.7 + k as f32).sin().abs(), 0.7, 0.4], cheering);
                let f = &mut self.face[k];
                let quick = 1.0 - (-dt * 9.0).exp();
                for i in 0..3 {
                    f[i] += (want[i] - f[i]) * quick;
                }
                (rpose[k][JAW], rpose[k][SMILE], rpose[k][BROW]) = (f[0], f[1], f[2]);
            }
        }

        // the camera: low, following the fighters, shaking on hits (not after one thrown at it)
        let xc = cam_x.unwrap_or(x);
        let mid = (xc[0] + xc[1]) / 2.0;
        let span = (xc[1] - xc[0]).abs();
        let mut want = (4.6 + span * 1.05).max(if arena { 8.4 } else { 5.8 }) - punch * 1.6;
        if let Some((_, k)) = focus {
            // (in closer; in the ring, not so close the ropes cross the picture)
            want += (if arena { 5.6 } else { 4.4 } - want) * k;
        }
        self.dist += (want - self.dist) * if punch > 0.0 { 0.35 } else { 0.08 };
        let sway = (time * 0.23).sin() * 0.06;
        // the cinematic camera: each exchange its own shot (the same each time it's played), eased
        // into from the last, drifting slowly round the action while it holds; a hit pushes it in
        // and down. A wide shot from the side; a closer one, a little round; over the shoulder of
        // the one moving, or of the one they're at; low, looking up. In the arena, the whole ring
        // stays in the picture: it only drifts round and up and down. It steps aside while someone
        // turns the camera, and eases back a few seconds after they stop.
        let mover = mv.as_ref().map_or(0, |m| m.w.min(1));
        let behind = if mover == 0 { -1.0 } else { 1.0 };
        let shot = (hash(self.cur as u32 ^ 0x5EED) * 5.0) as u32;
        let mut want_c: [f32; 4] = if arena {
            [0.25 * (hash(self.cur as u32 ^ 0xA11) - 0.5), 0.2 * (hash(self.cur as u32 ^ 0xB22) - 0.5), 0.0, 0.0]
        } else {
            match shot {
                // (a closer one, from a little round)
                1 => [0.28 * behind, 0.22, 0.9, 0.0],
                // (over the shoulder of the one moving: behind them, looking at the other)
                2 => [0.95 * behind, 0.3, 1.2, -behind * 0.35],
                // (over the other's shoulder: the one moving coming at us)
                3 => [-0.95 * behind, 0.3, 1.2, behind * 0.35],
                // (low, looking up at them)
                4 => [-0.35 * behind, -0.28, 0.6, 0.0],
                // (wide, from the side)
                _ => [0.0, 0.05, -0.6, 0.0],
            }
        };
        want_c[0] += 0.14 * (time * 0.09).sin();
        want_c[1] += 0.08 * (time * 0.13).sin();
        want_c[2] += 0.9 * light.min(1.0);
        want_c[1] -= 0.12 * light.min(1.0);
        let glide = 1.0 - (-dt * 1.1).exp();
        for i in 0..4 {
            self.cine[i] += (want_c[i] - self.cine[i]) * glide;
        }
        let own = ((self.time - self.user_at - 3.0) / 2.5).clamp(0.0, 1.0) as f32;
        let cin = ease(own) * focus.map_or(1.0, |(_, k)| 1.0 - k);
        // (back with the cinematic camera, the turn someone gave it goes back too, slowly)
        self.yaw *= 1.0 - (cin * dt * 0.6).min(1.0);
        // (nearer by the shot's measure)
        let near = self.cine[2] * cin;
        // (the arena: the whole ring in the picture, from a little above the ropes)
        let mut at_ = [mid * if arena { 0.45 } else { 0.95 } + (time * 90.0).sin() * shake + self.cine[3] * cin, 1.12 + (time * 77.0).cos() * shake, if arena { -0.4 } else { 0.0 }];
        let mut yaw = self.yaw + sway + self.cine[0] * cin;
        let mut lift = if arena { 1.25 } else { 0.42 } + self.cine[1] * cin;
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
        let d = (self.dist - near).max(2.6);
        let eye = [at_[0] + yaw.sin() * d, at_[1] + lift, at_[2] + yaw.cos() * d];
        let fov = if asp < 1.0 { 0.9 } else { 0.62 };
        // an instant replay, slowed: the camera cinematic, on the fighters' faces. Before a blow
        // lands, close on the face of the one throwing it as they let it go; as it lands, cut to the face taking it, pushing
        // in; a throw, following the face of the one thrown (thrown at the camera, the camera holds
        // still and they come at it); between blows, a slow low orbit at their faces' height.
        // Everything nearer or farther than the face it's on is blurred.
        let mut dof = [0.0f32; 4];
        // the pre-fight intro: low, slowly round the two as they square up, in close, the room soft
        // behind them
        let (eye, at_, fov) = if self.intro && !arena && intro_shot(self.intro_t).0 < 2 {
            // (a stare: square on to the face, head and shoulders, the camera easing in; the
            // face-off: side on, low, between the two, their profiles either side, drifting along)
            let (shot, who) = intro_shot(self.intro_t);
            let since = intro_since(self.intro_t);
            let head_of = |k: usize| {
                let kk = lanes[k];
                let h = if self.looks[kk].elite { 1.05 } else { self.looks[kk].height };
                world(&world_bones(&spots[kk], &rpose[kk], time + kk as f32 * 1.7, h)[B_HEAD], [0.0, 0.05, 0.0])
            };
            if shot == 0 {
                let head = head_of(who);
                let f = spots[lanes[who]].forward();
                let into = since * 0.09;
                let d = 1.45 - into;
                let at = [head[0], head[1] - 0.14, head[2]];
                dof = [d, 16.0, 14.0, 0.0];
                ([head[0] + f[0] * d, head[1] - 0.04, head[2] + f[1] * d], at, if asp < 1.0 { 0.75 } else { 0.5 })
            } else {
                let (a, b) = (head_of(0), head_of(1));
                let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0];
                let (ax, az) = (b[0] - a[0], b[2] - a[2]);
                let n = (ax * ax + az * az).sqrt().max(1e-3);
                let (ux, uz) = (ax / n, az / n);
                // (to the side the camera's usually on: +z)
                let (px, pz) = if ux >= 0.0 { (-uz, ux) } else { (uz, -ux) };
                let (px, pz) = if pz < 0.0 { (-px, -pz) } else { (px, pz) };
                let drift = (since - 1.2) * 0.12;
                let d = 2.5 - since * 0.1;
                dof = [d, 10.0, 10.0, 0.0];
                ([mid[0] + px * d + ux * drift, mid[1] - 0.22, mid[2] + pz * d + uz * drift], [mid[0], mid[1] - 0.08, mid[2]], if asp < 1.0 { 0.95 } else { 0.6 })
            }
        } else if self.intro && !arena {
            let c = [(x[0] + x[1]) / 2.0, 1.15, (z[0] + z[1]) / 2.0];
            let a = time * 0.28 + 0.6;
            dof = [5.0, 7.0, 10.0, 0.0];
            ([c[0] + a.sin() * 5.0, 0.85 + 0.15 * (time * 0.4).sin(), c[2] + a.cos() * 5.0], c, if asp < 1.0 { 0.9 } else { 0.6 })
        } else {
            match (&mv, self.replay) {
            (Some(m), Some(_)) if self.speed < 0.99 && !arena => {
                let (w, o) = (m.w.min(1), 1 - m.w.min(1));
                let face = if w == 0 { 1.0 } else { -1.0 };
                let head_of = |k: usize| {
                    let kk = lanes[k];
                    let h = if self.looks[kk].elite { 1.05 } else { self.looks[kk].height };
                    world(&world_bones(&spots[kk], &rpose[kk], time + kk as f32 * 1.7, h)[B_HEAD], [0.0, 0.07, 0.0])
                };
                let (hw, ho) = (head_of(w), head_of(o));
                let side = if hash(m.commit ^ 0x51DE) < 0.5 { 1.0 } else { -1.0 };
                let mix3 = |a: V3, b: V3, k: f32| -> V3 { [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k] };
                let toss = self.toss(m);
                let imp_s = m.kind.impact().map(|imp| (imp * m.kind.dur()) as f32);
                // (shots: 0 orbit, 2 the thrower's face, 3 the face hit, 4 following
                // the one thrown, 5 held, the one thrown coming at it)
                let (shot, e2, a2, f2) = match (imp_s, toss) {
                    (Some(_), Some(Toss::Camera)) => {
                        // (where it stands: in front of them, a little up, looking back at the face)
                        (5u32, [ho[0] - face * 0.8, ho[1] + 0.3, ho[2] + 3.6], ho, 0.6)
                    }
                    (Some(ti), Some(_)) if s > ti * 0.3 => {
                        // (beside them as they go, a little behind, on their face)
                        (4u32, [ho[0] - face * 0.7, ho[1] + 0.35, ho[2] + side * 2.8], ho, 0.55)
                    }
                    (Some(ti), _) if s < ti - 0.05 => (2u32, [hw[0] + face * 1.5, hw[1] + 0.08, hw[2] + side * 1.4], hw, 0.5),
                    (Some(ti), _) => {
                        let since = s - ti;
                        let back = 2.3 - (since * 0.5).min(0.35);
                        (3u32, [ho[0] - face * back * 0.75, ho[1] + 0.05, ho[2] + side * back * 0.66], ho, 0.5)
                    }
                    (None, _) => {
                        let c = mix3(hw, ho, 0.5);
                        let a = time * 0.35 + side;
                        (0u32, [c[0] + a.sin() * 3.4, c[1] - 0.25, c[2] + a.cos() * 3.4], c, 0.55)
                    }
                };
                // (each shot follows smoothly, a held one only turning; a new shot is a cut)
                let key = (self.cur as u32) * 8 + shot;
                let (e3, a3) = match self.rcam {
                    Some((k, pe, pa)) if k == key => {
                        let f = 1.0 - (-dt * 8.0).exp();
                        (if shot == 5 { pe } else { mix3(pe, e2, f) }, mix3(pa, a2, f))
                    }
                    _ => (e2, a2),
                };
                self.rcam = Some((key, e3, a3));
                let a4 = [a3[0] + (time * 90.0).sin() * shake * 0.5, a3[1] + (time * 77.0).cos() * shake * 0.5, a3[2]];
                let focus = ((a3[0] - e3[0]).powi(2) + (a3[1] - e3[1]).powi(2) + (a3[2] - e3[2]).powi(2)).sqrt();
                dof = [focus, if shot == 0 { 9.0 } else { 14.0 }, 14.0, 0.0];
                (e3, a4, if asp < 1.0 { f2 * 1.45 } else { f2 })
            }
            _ => {
                self.rcam = None;
                (eye, at_, fov)
            }
        }
        };
        let (view, right, up) = look_at(eye, at_);
        let sc_ = &mut self.scene;
        sc_.vp = mul(&persp(fov, asp, 0.1, 200.0), &view);
        sc_.eye = eye;
        sc_.dof = if sc_.lite { [0.0; 4] } else { dof };
        // (the intro's cross-fades: the last frame of a shot kept, faded out over the next)
        sc_.fade = if self.intro && !arena {
            let (held, last) = intro_fade(self.intro_t, self.last_dt);
            [held, if last { 1.0 } else { 0.0 }, 0.0, 0.0]
        } else {
            [0.0; 4]
        };
        // (the winner turns to the camera as it comes round to them: celebrating to us, the crowd,
        // not to the one they beat)
        if let Some((wi, k)) = focus {
            let w = lanes[wi];
            let sp = spots[w];
            let f = sp.forward();
            let (a0, a1) = (f[1].atan2(f[0]), (eye[2] - sp.z).atan2(eye[0] - sp.x));
            let turn = (a1 - a0 + PI).rem_euclid(2.0 * PI) - PI;
            let a = a0 + turn * ease(k);
            spots[w] = Spot::facing(sp.x, sp.z, a.cos(), a.sin());
        }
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
        let mark: [usize; MESHES] = std::array::from_fn(|m| sc_.buckets[OPAQUE][m].len());
        room(sc_, self.room, time, cheer);
        sc_.world_env = sc_.env;
        sc_.world_gain = 1.0;
        if sc_.bake_world {
            sc_.split_world(mark, self.room, time, cheer);
        } else {
            sc_.world.clear();
            sc_.world_key = 0;
        }
        // the stage: a wide pool of light round the fighters, the room darker beyond it (the more
        // so the brighter the room: one already dark, hardly)
        {
            let at: Vec<(f32, f32)> = (0..MAX_FIGHTERS).filter(|&k| shown[k] && (lanes.contains(&k) || !arena)).map(|k| (spots[k].x, spots[k].z)).collect();
            if !at.is_empty() {
                let n = at.len() as f32;
                let (cx, cz) = (at.iter().map(|a| a.0).sum::<f32>() / n, at.iter().map(|a| a.1).sum::<f32>() / n);
                let span = at.iter().map(|a| ((a.0 - cx).powi(2) + (a.1 - cz).powi(2)).sqrt()).fold(0f32, f32::max);
                let sky = sc_.env.sky;
                let bright = 0.2126 * sky[0] + 0.7152 * sky[1] + 0.0722 * sky[2];
                sc_.env.stage = [cx, cz, (span + 1.9).max(2.6), ((bright - 0.04) / 0.12).clamp(0.0, 1.0)];
            }
        }
        sc_.env.key_dir[3] = light;
        if self.intro && !arena {
            // the intro's close-ups in the dark, a spotlight on the one in them; the lights coming
            // back up for the wide shot
            let (shot, who) = intro_shot(self.intro_t);
            let k = if shot < 2 { 1.0 } else { (1.0 - (self.intro_t - INTRO_WIDE) / 0.8).clamp(0.0, 1.0) };
            // (the face-off: the spotlight between the two)
            let (wx, wz) = if shot == 1 { ((x[0] + x[1]) / 2.0, (z[0] + z[1]) / 2.0) } else { (x[who], z[who]) };
            let dim = 1.0 - 0.7 * k;
            sc_.world_gain = dim;
            for c in [&mut sc_.env.key, &mut sc_.env.sky, &mut sc_.env.ground] {
                for v in c.iter_mut().take(3) {
                    *v *= dim;
                }
            }
            for l in sc_.env.light_cols.iter_mut() {
                l[3] *= 1.0 - 0.6 * k;
            }
            sc_.env.lights[7] = [wx, 2.4, wz + 1.2, 4.5];
            sc_.env.light_cols[7] = [2.4 * k, 2.1 * k, 1.8 * k, 1.0];
        }
        if let Some((wi, k)) = focus {
            // the winner under a spotlight, the room dimmed round them, confetti coming down
            let dim = 1.0 - 0.5 * k;
            sc_.world_gain = dim;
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
            for i in 0..440 {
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
                let vy = 0.85 + 0.45 * h(2);
                let pz = (h(6) - 0.5) * 3.2 + 0.25;
                let base_y = 0.004 + 0.004 * h(9);
                let t_land = (4.2 - base_y) / vy;
                let t_eff = tt.min(t_land);
                let px = x[wi] + (h(3) - 0.5) * 5.2 + (t_eff * (1.5 + h(4)) + h(5) * 6.0).sin() * 0.25;
                // rest cleanly on top of the bedroom rug if a piece lands over it
                let floor_y = if self.room == 3 && (-6.2..-2.4).contains(&px) && (-3.7..-1.4).contains(&pz) {
                    0.022 + 0.004 * h(9)
                } else {
                    base_y
                };
                let y = (4.2 - tt * vy).max(floor_y);
                let spin = t_eff * (3.0 + 4.0 * h(7));
                // smoothly flatten pitch as the piece touches down so landed confetti rests flat on the floor
                let air = ((y - floor_y) / 0.16).clamp(0.0, 1.0);
                let tilt = spin * air;
                let yaw = spin * 0.7 + h(10) * PI * 2.0;
                let m = sc(&rx(&ry(&at(px, y, pz), yaw), tilt), 0.052, 0.004, 0.034);
                let col = hsv(h(8), 0.78, 1.0);
                sc_.lit(CUBE, m, col, 0.28 * (0.4 + 0.6 * air), 0.6);
            }
        }
        sc_.env.ground[3] = time;
        for k in (0..MAX_FIGHTERS).filter(|&k| shown[k]) {
            // (the fat's jiggle: each region's spring pulled by how its bone's point moves in the
            // world, then put in the bone's own frame for the GPU; slowed with the replay)
            let o = Opts { glow: rglow[k], flash: rflash[k], time: time + k as f32 * 1.7, mirror: false, palm: rpalm[k], jiggle: [[0.0; 3]; 3] };
            let look = &self.looks[k];
            let r = rig(&spots[k], &rpose[k], &o, if look.elite { 1.05 } else { look.height });
            let jdt = self.last_dt.max(0.0) * self.speed as f32;
            let regions = [(B_BELLY, [0.09, 0.1, 0.0], 3.2, 0.22), (B_THIGH[0], [0.02, -0.16, 0.0], 4.5, 0.3), (B_THIGH[1], [0.02, -0.16, 0.0], 4.5, 0.3)];
            let mut jiggle = [[0.0f32; 3]; 3];
            for (j, &(bone, pt, hz, damp)) in regions.iter().enumerate() {
                let m = mul(&r.place, &r.local[bone]);
                let at = world(&m, pt);
                let off = self.jiggle[k][j].step(at, jdt, hz, damp);
                let inv = invert(&m);
                jiggle[j] = sub(world(&inv, add3(at, off)), world(&inv, at));
            }
            let o = Opts { jiggle, ..o };
            draw_fighter(sc_, k, &spots[k], &rpose[k], &o, &self.looks[k]);
            if !sc_.lite {
                draw_fighter(sc_, k, &spots[k], &rpose[k], &Opts { mirror: true, ..o }, &self.looks[k]);
            }
        }
        // the cloth and the hair: simulated in the world from the bones as posed, then drawn
        if sc_.bones.len() < BONE_TOTAL {
            sc_.bones.resize(BONE_TOTAL, I4);
        }
        sc_.bones[IDENTITY_BONE] = dual_quat(&I4); // (the cloth's vertices are placed already: an identity bone)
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
            // (what hangs from the head and waist, fitted directly to the body's skull and belt)
            let fit = sc_.skin_meshes[k].as_ref().and_then(|m| m.fit);
            self.cloth[k].fit_head(fit.map_or([1.0; 3], |f| f.head));
            self.cloth[k].fit_waist(fit.map(|f| f.waist));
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
        if let Some((wx, wy, wz, a, w)) = wall_hit {
            // Wall-slam impact: bright shockwave ring flat on the wall, flash, and wall debris bursting outward!
            let c = LOOKS[w].accent;
            let fade = (1.0 - a).max(0.0);
            let r = 0.25 + a * 2.4;
            sc_.glow([wx, wy, wz + 0.12], 0.9 + a * 2.2, [1.0, 0.95, 0.85], fade * 0.85);
            sc_.glow([wx, wy, wz + 0.14], 0.6 + a * 3.0, c, fade * 0.45);
            for i in 0..16 {
                let ang = i as f32 / 16.0 * std::f32::consts::TAU;
                sc_.glow([wx + ang.cos() * r, wy + ang.sin() * r * 0.85, wz + 0.1], 0.16 * fade + 0.04, [1.0, 0.85, 0.55], fade * 0.85);
            }
            for i in 0..12u32 {
                let ang = hash(i + 700) * std::f32::consts::TAU;
                let spd = 1.6 + hash(i + 701) * 2.8;
                let px = wx + ang.cos() * spd * a;
                let py = (wy + ang.sin() * spd * 0.7 * a - 2.6 * a * a).max(0.05);
                let pz = wz + 0.15 + (0.9 + hash(i + 702) * 1.4) * a;
                let sz = 0.04 + hash(i + 703) * 0.06;
                let m = rz(&rx(&at(px, py, pz), a * 8.0), a * 6.0);
                sc_.lit(CUBE, sc(&m, sz, sz * 0.8, sz), [0.35, 0.34, 0.36], 0.0, 0.3);
            }
        }
        if let Some((fx, fz, a, w)) = floor_hit {
            // Slammed into the floor: a flash and a shockwave ring flat on it, dust and chips flying
            let c = LOOKS[w].accent;
            let fade = (1.0 - a).max(0.0);
            sc_.glow([fx, 0.25, fz], 0.8 + a * 2.0, [1.0, 0.95, 0.85], fade * 0.8);
            sc_.glow([fx, 0.2, fz], 0.5 + a * 2.6, c, fade * 0.4);
            let r = 0.3 + a * 2.2;
            for i in 0..20 {
                let ang = i as f32 / 20.0 * std::f32::consts::TAU;
                sc_.glow([fx + ang.cos() * r, 0.06, fz + ang.sin() * r * 0.8], 0.15 * fade + 0.04, [1.0, 0.85, 0.55], fade * 0.8);
            }
            for i in 0..10u32 {
                let ang = hash(i + 900) * std::f32::consts::TAU;
                let spd = 0.8 + hash(i + 901) * 1.8;
                let up = 2.0 + hash(i + 902) * 2.2;
                let py = (up * a - 4.9 * a * a).max(0.03);
                let m = rz(&rx(&at(fx + ang.cos() * spd * a, py, fz + ang.sin() * spd * a), a * 9.0), a * 5.0);
                let sz = 0.03 + hash(i + 903) * 0.05;
                sc_.lit(CUBE, sc(&m, sz, sz * 0.7, sz), [0.4, 0.37, 0.33], 0.0, 0.2);
            }
            for i in 0..6u32 {
                let ang = hash(i + 950) * std::f32::consts::TAU;
                let rr = 0.3 + a * (0.8 + hash(i + 951) * 0.8);
                sc_.puff([fx + ang.cos() * rr, 0.15 + a * 0.5, fz + ang.sin() * rr * 0.6], 0.5 + a, [0.55, 0.5, 0.45], fade * 0.35);
            }
        }
        if let Some((sx, sy, sz, p, w)) = spin_arc {
            // Aerial spin-kick / helicopter-kick motion ribbon arcing around the spinning foot!
            let c = LOOKS[w].accent;
            let base_a = p * std::f32::consts::TAU * 1.2;
            for i in 0..10 {
                let f = i as f32 / 10.0;
                let ang = base_a - f * 2.1;
                let r = 0.72 + 0.12 * (1.0 - f);
                let alpha = (1.0 - f) * 0.65;
                sc_.glow([sx + ang.cos() * r, sy + (ang * 2.0).sin() * 0.08, sz + ang.sin() * r * 0.75], 0.18 * (1.0 - f * 0.5), c, alpha);
                if i < 4 {
                    sc_.glow([sx + ang.cos() * r, sy, sz + ang.sin() * r * 0.75], 0.09, [1.0, 1.0, 1.0], alpha * 0.9);
                }
            }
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
        // the damage number: where it is on screen, coming off the one it's about, just above their
        // head (wherever they are, however they stand), floating up a little
        if dmg[2] <= 1.0 {
            let k = lanes[(dmg[1] as usize).min(1)];
            let height = if self.looks[k].elite { 1.05 } else { self.looks[k].height };
            let head = world(&world_bones(&spots[k], &rpose[k], time + k as f32 * 1.7, height)[B_HEAD], [0.0, 0.0, 0.0]);
            let (wx, wy, wz) = (head[0], head[1] + 0.2 + dmg[2] * 0.25, head[2]);
            let m = &sc_.vp;
            let cx = m[0] * wx + m[4] * wy + m[8] * wz + m[12];
            let cy = m[1] * wx + m[5] * wy + m[9] * wz + m[13];
            let cw = m[3] * wx + m[7] * wy + m[11] * wz + m[15];
            dmg[0] = cx / cw;
            dmg[1] = cy / cw;
        }
        sc_.dmg = dmg;
        // (someone thrown into the camera: its lens cracked till the round's over)
        sc_.lens = match lens_crack {
            Some((since, seed)) => {
                let r = |k: u32| hash(seed ^ k.wrapping_mul(0x632B_E5AB));
                [(r(1) - 0.5) * asp.min(2.0) * 0.8, (r(2) - 0.5) * 0.7, since.min(lens_hit.unwrap_or(since)), 0.05 + 0.95 * r(3)]
            }
            None => [0.0; 4],
        };
        if sc_.lite {
            // (two of the room's lamps, its brightest, and the spotlight (the last) if it's on; the
            // rest off: every lit pixel runs through each lamp)
            let mut order: Vec<usize> = (0..7).filter(|&i| sc_.env.light_cols[i][3] > 0.0001).collect();
            order.sort_by(|&a, &b| {
                let lum = |i: usize| { let c = sc_.env.light_cols[i]; (c[0] + c[1] + c[2]) * c[3] };
                lum(b).total_cmp(&lum(a))
            });
            for &i in order.iter().skip(2) {
                sc_.env.light_cols[i][3] = 0.0;
            }
        }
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
    env.light([-7.3, 1.5, -3.8], 3.8, [0.95, 0.25, 0.7]);
    s.env = env;
    floor(s, 4.0, [0.2, 0.085, 0.13], 1.0, 0.0);
    walls(s, -5.0, [0.17, 0.14, 0.23], 3.0, [0.1, 0.09, 0.14]);
    // baseboard trim along back wall and cozy floor rug beside the bed
    let trim = [0.76, 0.74, 0.72];
    bx(s, [0.0, 0.08, -4.96], [19.0, 0.16, 0.06], trim, 0.25);
    bx(s, [-4.3, 0.008, -2.55], [3.8, 0.016, 2.3], [0.26, 0.16, 0.28], 0.0);
    bx(s, [-4.3, 0.012, -2.55], [3.5, 0.012, 2.0], [0.34, 0.22, 0.36], 0.0);

    // the window: night sky, wooden casing, sill, mullions, curtain rod, rings & pleated curtains
    let (wx, wy, wz) = (-1.4f32, 2.75f32, -4.96f32);
    panel(s, [wx, wy, wz], 2.2, 1.75, [1.0, 1.0, 1.0], SKY, 2.0);
    // window frame casing (top, left, right) & deeper sill
    bx(s, [wx, wy + 0.92, -4.93], [2.46, 0.11, 0.10], trim, 0.25);
    bx(s, [wx - 1.16, wy, -4.93], [0.11, 1.82, 0.10], trim, 0.25);
    bx(s, [wx + 1.16, wy, -4.93], [0.11, 1.82, 0.10], trim, 0.25);
    bx(s, [wx, wy - 0.92, -4.87], [2.56, 0.09, 0.22], trim, 0.3);
    // inner mullions
    bx(s, [wx, wy, -4.94], [2.24, 0.055, 0.05], trim, 0.25);
    bx(s, [wx, wy, -4.94], [0.055, 1.78, 0.05], trim, 0.25);
    // curtain rod, brackets & finials
    let rod_col = [0.22, 0.18, 0.15];
    let brass = [0.68, 0.54, 0.24];
    pipe(s, [wx, 3.92, -4.76], 3.55, 0.042, rod_col, 0.8);
    for fx in [wx - 1.80, wx + 1.80] {
        ell(s, [fx, 3.92, -4.76], [0.10, 0.09, 0.09], brass, 1.0);
    }
    for bx_pos in [wx - 1.55, wx, wx + 1.55] {
        bx(s, [bx_pos, 3.92, -4.88], [0.05, 0.06, 0.22], rod_col, 0.7);
    }
    // multi-pleat fabric curtains (left & right panels), gathered gently at a tieback and swaying slightly
    let curt_a = [0.28, 0.09, 0.34];
    let curt_b = [0.20, 0.06, 0.25];
    for side in [-1.0f32, 1.0f32] {
        let base_x = wx + side * 1.32;
        let folds = 7usize;
        for f in 0..folds {
            let u = f as f32 / (folds - 1) as f32 - 0.5; // -0.5..0.5 across panel width
            let top_x = base_x + u * 0.68;
            let wave = if f % 2 == 0 { 0.045 } else { -0.025 };
            let col = if f % 2 == 0 { curt_a } else { curt_b };
            // curtain ring on the rod
            cyl(s, [top_x, 3.92, -4.76], 0.058, 0.022, brass, 0.9);
            // 3 vertical segments per pleat so the curtain gathers inward at the tieback (y ~ 2.05) and flares to the floor
            let segs: [(f32, f32, f32, f32); 3] = [
                (3.86, 2.80, 0.0, 0.10),
                (2.80, 1.90, 0.10, 0.22),
                (1.90, 0.14, 0.22, 0.06),
            ];
            for (si, &(y0, y1, g0, g1)) in segs.iter().enumerate() {
                let sway0 = if si == 2 { (t * 0.85 + f as f32 * 0.7 + side).sin() * 0.018 } else { 0.0 };
                let x0 = base_x + (u * (1.0 - g0 * 0.55) + side * g0 * 0.32) * 0.68;
                let x1 = base_x + (u * (1.0 - g1 * 0.55) + side * g1 * 0.32) * 0.68 + sway0;
                let z0 = -4.75 + wave + g0 * 0.05;
                let z1 = -4.75 + wave + g1 * 0.05 + sway0 * 0.5;
                let mid = [(x0 + x1) * 0.5, (y0 + y1) * 0.5, (z0 + z1) * 0.5];
                let dx = x1 - x0;
                let dy = y1 - y0;
                let dz = z1 - z0;
                let len = (dx * dx + dy * dy + dz * dz).sqrt();
                let tilt_z = (dx / (-dy).max(0.01)).atan();
                let tilt_x = (-dz / (-dy).max(0.01)).atan();
                let m = rx(&rz(&at(mid[0], mid[1], mid[2]), tilt_z), tilt_x);
                let w = if si == 1 { 0.115 } else { 0.13 };
                s.lit(CYL, sc(&m, w, len + 0.04, 0.09), col, 0.0, 0.05);
            }
        }
        // fabric tieback band cinching the curtain at y = 1.92
        let tie_x = base_x + side * 0.09;
        let m_tie = rz(&at(tie_x, 1.92, -4.70), -side * 0.12);
        s.lit(CUBE, sc(&m_tie, 0.56, 0.07, 0.18), [0.52, 0.38, 0.20], 0.0, 0.25);
    }

    // framed posters
    let frame = [0.06, 0.05, 0.07];
    bx(s, [2.2, 3.1, -4.985], [1.08, 1.48, 0.03], frame, 0.3);
    panel(s, [2.2, 3.1, -4.965], 1.0, 1.4, [0.9, 0.3, 0.15], LIT, 0.0);
    panel(s, [2.2, 3.25, -4.96], 0.6, 0.6, [0.95, 0.8, 0.2], LIT, 0.0);
    bx(s, [-6.6, 3.2, -4.985], [1.38, 0.98, 0.03], frame, 0.3);
    panel(s, [-6.6, 3.2, -4.965], 1.3, 0.9, [0.1, 0.5, 0.6], LIT, 0.0);
    panel(s, [-6.6, 3.2, -4.96], 0.9, 0.12, [0.95, 0.95, 0.95], UNLIT, 0.0);

    // the bed: walnut platform frame on 4 legs, slatted headboard & low footboard, plush mattress,
    // folded sheet cuff, quilted draped duvet, throw blanket, and two angled pillows
    let wood = [0.22, 0.12, 0.07];
    let wood_dark = [0.14, 0.075, 0.045];
    let sheet = [0.85, 0.84, 0.82];
    let duvet = [0.09, 0.32, 0.38];
    let duvet_shade = [0.07, 0.25, 0.31];
    let throw_col = [0.44, 0.13, 0.22];
    let (bx0, bz0) = (-5.2f32, -3.5f32);
    // 4 corner posts/legs lifting the frame off the floor
    for (px, h) in [(bx0 - 1.50, 1.36f32), (bx0 + 1.50, 0.68f32)] {
        for pz in [bz0 - 0.94, bz0 + 0.94] {
            bx(s, [px, h * 0.5, pz], [0.10, h, 0.10], wood_dark, 0.35);
            bx(s, [px, h + 0.02, pz], [0.12, 0.04, 0.12], wood, 0.4);
        }
    }
    // headboard rails & vertical wood slats
    bx(s, [bx0 - 1.50, 1.30, bz0], [0.09, 0.10, 1.94], wood, 0.35);
    bx(s, [bx0 - 1.50, 0.42, bz0], [0.09, 0.12, 1.94], wood, 0.35);
    for i in 0..7 {
        let sz = bz0 - 0.78 + i as f32 * 0.26;
        bx(s, [bx0 - 1.50, 0.86, sz], [0.05, 0.82, 0.16], wood_dark, 0.3);
    }
    // footboard rail & panel
    bx(s, [bx0 + 1.50, 0.62, bz0], [0.09, 0.08, 1.94], wood, 0.35);
    bx(s, [bx0 + 1.50, 0.40, bz0], [0.06, 0.36, 1.84], wood_dark, 0.3);
    // side rails & recessed under-bed base
    for pz in [bz0 - 0.94, bz0 + 0.94] {
        bx(s, [bx0, 0.32, pz], [2.98, 0.22, 0.07], wood, 0.35);
    }
    bx(s, [bx0, 0.28, bz0], [2.88, 0.12, 1.80], wood_dark, 0.2);
    // plush mattress with softly rounded perimeter bolsters
    bx(s, [bx0, 0.52, bz0], [2.84, 0.28, 1.74], sheet, 0.08);
    pipe(s, [bx0, 0.52, bz0 + 0.87], 2.84, 0.28, sheet, 0.08);
    pipe(s, [bx0, 0.52, bz0 - 0.87], 2.84, 0.28, sheet, 0.08);
    // quilted duvet covering lower 72% of the bed, with soft baffle channels & draped overhangs
    bx(s, [bx0 + 0.36, 0.65, bz0], [2.16, 0.14, 1.88], duvet, 0.06);
    for i in 0..5 {
        let qz = bz0 - 0.72 + i as f32 * 0.36;
        let qcol = if i % 2 == 0 { duvet } else { duvet_shade };
        s.lit(CYL, sc(&rz(&at(bx0 + 0.38, 0.71, qz), PI / 2.0), 0.12, 2.12, 0.34), qcol, 0.0, 0.05);
    }
    // front & foot draped duvet skirts hanging naturally over the mattress edge
    let m_skirt = rx(&at(bx0 + 0.36, 0.52, bz0 + 0.95), -0.08);
    s.lit(CUBE, sc(&m_skirt, 2.16, 0.36, 0.08), duvet_shade, 0.0, 0.05);
    bx(s, [bx0 + 1.44, 0.55, bz0], [0.08, 0.26, 1.88], duvet_shade, 0.05);
    // folded white top-sheet cuff across the upper edge of the duvet
    s.lit(CYL, sc(&rx(&at(bx0 - 0.72, 0.69, bz0), PI / 2.0), 0.22, 1.92, 0.13), [0.90, 0.89, 0.87], 0.0, 0.08);
    // folded accent throw blanket across the foot of the bed
    bx(s, [bx0 + 1.06, 0.74, bz0], [0.64, 0.07, 1.94], throw_col, 0.05);
    bx(s, [bx0 + 1.06, 0.56, bz0 + 0.98], [0.64, 0.34, 0.06], [0.36, 0.10, 0.18], 0.05);
    // two plump pillows angled against the headboard
    for pz in [bz0 - 0.44, bz0 + 0.44] {
        let pm = rz(&at(bx0 - 1.16, 0.80, pz), -0.34);
        s.lit(SPHERE, sc(&pm, 0.48, 0.24, 0.78), [0.88, 0.87, 0.90], 0.0, 0.08);
        let pm2 = rz(&at(bx0 - 1.02, 0.73, pz), -0.14);
        s.lit(SPHERE, sc(&pm2, 0.40, 0.18, 0.68), [0.78, 0.80, 0.85], 0.0, 0.06);
    }
    // laptop left open on the duvet
    let lap = ry(&at(-4.55, 0.76, -3.28), 0.28);
    s.lit(CUBE, sc(&lap, 0.36, 0.022, 0.25), [0.16, 0.16, 0.18], 0.0, 0.8);
    s.lit(CUBE, sc(&tr(&lap, 0.0, 0.013, 0.01), 0.30, 0.004, 0.16), [0.06, 0.06, 0.08], 0.0, 0.3);
    let lid = rx(&tr(&lap, 0.0, 0.11, -0.135), -0.22);
    s.lit(CUBE, sc(&lid, 0.36, 0.23, 0.014), [0.14, 0.14, 0.16], 0.0, 0.8);
    s.put(OPAQUE, QUAD, sc(&tr(&lid, 0.0, 0.0, 0.01), 0.33, 0.20, 1.0), [0.22, 0.35, 0.68, 1.0], [0.0, UNLIT, 0.0, 0.0]);

    // bedside nightstand with drawer, brass pull, glowing 03:14 alarm clock, and lava lamp on top
    let (nx, nz) = (-7.35f32, -4.25f32);
    bx(s, [nx, 0.34, nz], [0.76, 0.56, 0.66], wood, 0.3);
    bx(s, [nx, 0.64, nz], [0.82, 0.05, 0.72], wood_dark, 0.35);
    for (lx, lz) in [(nx - 0.33, nz - 0.28), (nx + 0.33, nz - 0.28), (nx - 0.33, nz + 0.28), (nx + 0.33, nz + 0.28)] {
        bx(s, [lx, 0.04, lz], [0.06, 0.08, 0.06], wood_dark, 0.3);
    }
    bx(s, [nx, 0.44, nz + 0.335], [0.64, 0.20, 0.03], wood_dark, 0.25);
    bx(s, [nx, 0.20, nz + 0.335], [0.64, 0.20, 0.03], wood_dark, 0.25);
    ell(s, [nx, 0.44, nz + 0.365], [0.04, 0.04, 0.04], brass, 1.0);
    ell(s, [nx, 0.20, nz + 0.365], [0.04, 0.04, 0.04], brass, 1.0);
    // digital alarm clock
    bx(s, [nx + 0.20, 0.71, nz + 0.12], [0.18, 0.09, 0.10], [0.06, 0.06, 0.07], 0.5);
    panel(s, [nx + 0.20, 0.71, nz + 0.175], 0.13, 0.05, [0.95, 0.18, 0.12], UNLIT, 0.0);

    // clothes on the floor
    for i in 0..5u32 {
        ell(s, [-2.8 + hash(i) * 1.5, 0.05, -2.6 - hash(i + 9) * 1.2], [0.55, 0.10, 0.42], [[0.3, 0.05, 0.05], [0.1, 0.1, 0.12], [0.5, 0.5, 0.2]][(i % 3) as usize], 0.0);
    }
    // the desk, two monitors of code, keyboard, swivel chair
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
    // swivel office chair: 5-star caster base, gas cylinder, seat cushion, backrest & armrests
    let (chx, chz) = (4.6f32, -2.92f32);
    let chair_c = [0.10, 0.10, 0.12];
    let chair_m = [0.05, 0.05, 0.06];
    cyl(s, [chx, 0.27, chz], 0.07, 0.38, chair_m, 0.8);
    for i in 0..5 {
        let ang = i as f32 * PI * 2.0 / 5.0 + 0.3;
        let lx = chx + ang.cos() * 0.16;
        let lz = chz + ang.sin() * 0.16;
        let m_leg = ry(&at(lx, 0.09, lz), -ang);
        s.lit(CUBE, sc(&m_leg, 0.32, 0.035, 0.04), chair_m, 0.0, 0.7);
        cyl(s, [chx + ang.cos() * 0.30, 0.035, chz + ang.sin() * 0.30], 0.055, 0.055, [0.03, 0.03, 0.035], 0.4);
    }
    bx(s, [chx, 0.48, chz], [0.58, 0.09, 0.56], chair_c, 0.25);
    bx(s, [chx, 0.94, chz + 0.25], [0.54, 0.82, 0.08], chair_c, 0.25);
    bx(s, [chx, 0.72, chz + 0.21], [0.46, 0.16, 0.06], [0.14, 0.14, 0.18], 0.15);
    for sx in [-0.30f32, 0.30f32] {
        bx(s, [chx + sx, 0.59, chz + 0.02], [0.04, 0.20, 0.04], chair_m, 0.6);
        bx(s, [chx + sx, 0.69, chz - 0.02], [0.06, 0.035, 0.30], chair_c, 0.3);
    }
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
    // the lava lamp sitting on the nightstand
    let (lx, ly, lz) = (nx - 0.14, 0.665f32, nz - 0.06);
    cyl(s, [lx, ly + 0.11, lz], 0.22, 0.22, [0.5, 0.5, 0.55], 1.2);
    s.put(BLEND, SPHERE, sc(&at(lx, ly + 0.50, lz), 0.22, 0.64, 0.22), [0.9, 0.2, 0.6, 0.35], [0.4, LIT, 1.5, 0.0]);
    cyl(s, [lx, ly + 0.82, lz], 0.11, 0.08, [0.5, 0.5, 0.55], 1.2);
    for i in 0..3 {
        let y = ly + 0.30 + ((t * 0.3 + i as f32 * 0.33).fract() * 0.36);
        lamp(s, SPHERE, [lx, y, lz], [0.08, 0.10, 0.08], [1.4, 0.4, 0.3]);
    }
    s.glow([lx, ly + 0.52, lz + 0.18], 1.4, [0.9, 0.2, 0.7], 0.3);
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
include!("fighter_mh.rs");

/// Native-only character rigging & anatomy inspection helpers (excluded from Wasm builds).
#[cfg(not(target_arch = "wasm32"))]
pub mod inspect {
    use super::*;

    /// Builds a MakeHuman (or fallback) skinned mesh for `look`.
    pub fn build_mesh(look: &Look) -> SkinMesh {
        human_mesh(look)
    }

    /// Applies inspector color & outfit overrides to `look`.
    pub fn apply_style(look: &mut Look, skin: V3, hair: V3, accent: V3, outfit: u8) {
        look.skin = skin;
        look.hair = hair;
        look.accent = accent;
        look.outfit = outfit;
        if outfit == 99 {
            look.agent = true;
        } else if outfit == 0 {
            look.gi = [0.76, 0.75, 0.72];
            look.top = look.gi;
            look.bottom = look.gi;
        } else if outfit == 1 {
            look.gi = [0.05, 0.06, 0.08];
            look.top = look.gi;
            look.bottom = look.gi;
        } else if outfit == 4 {
            look.bottom = [0.10, 0.14, 0.24];
            look.trim = [0.85, 0.65, 0.20];
        }
    }

    /// Evaluates a named inspection pose + facial expression `[jaw, smile, brow, turn, nod, tilt]`
    /// and returns `(pose, bone_matrices, skeleton_segments)` where each segment is `(from, to, bone_id)`.
    pub fn pose_bones(pose_name: &str, expr: [f32; 6], height: f32) -> (Pose, [M4; BONES], Vec<(V3, V3, u8)>) {
        let mut p = match pose_name {
            "tpose" => {
                let mut q = Pose::default();
                q[ABL] = PI * 0.5;
                q[ABR] = PI * 0.5;
                q
            }
            "apose" => {
                let mut q = Pose::default();
                q[ABL] = 0.55;
                q[ABR] = 0.55;
                q
            }
            "stance" => STANCE,
            "block" => pose_of("block"),
            "punch" => pose_of("punch"),
            "uppercut" => pose_of("uppercut"),
            "kick" => pose_of("kick"),
            "sweep" => pose_of("sweep"),
            "duck" => pose_of("duck"),
            "ko" => knockdown(4.0, 0.8, &STANCE).0,
            "win" => pose_of("win"),
            "overhead" => {
                // Anatomical overhead raise (abduction + slight natural elbow curve, matching real
                // scapulohumeral elevation rather than hyper-flexing forward through the shoulder)
                let mut q = Pose::default();
                q[ABL] = 2.82;
                q[ABR] = 2.82;
                q[SHL] = 0.14;
                q[SHR] = 0.14;
                q[ELL] = 0.18;
                q[ELR] = 0.18;
                q
            }
            _ => STANCE,
        };
        p[JAW] = expr[0];
        p[SMILE] = expr[1];
        p[BROW] = expr[2];
        p[TURN] = expr[3];
        p[NOD] = expr[4];
        p[TILT] = expr[5];

        let b = rig_bones(&p, 0.0, height);
        let wp = |bone: usize, pt: V3| world(&b[bone], pt);

        // Full 24-bone anatomical skeleton segments for visual rig inspection
        let hip = wp(B_HIP, [0.0, 0.0, 0.0]);
        let belly = wp(B_BELLY, [0.0, RIBS, 0.0]);
        let chest = wp(B_TORSO, [0.0, NECK, 0.0]);
        let neck = wp(B_NECK, [0.0, SKULL, 0.0]);
        let head = wp(B_HEAD, [0.0, 0.04, 0.0]);
        let crown = wp(B_HEAD, [-0.01, 0.14, 0.0]);
        let jaw = wp(B_JAW, [0.06, -0.07, 0.0]);

        let mut segs: Vec<(V3, V3, u8)> = vec![
            (hip, belly, B_BELLY as u8),
            (belly, chest, B_TORSO as u8),
            (chest, neck, B_NECK as u8),
            (neck, head, B_HEAD as u8),
            (head, crown, B_HEAD as u8),
            (head, jaw, B_JAW as u8),
        ];
        for i in 0..2 {
            let side = if i == 0 { -1.0f32 } else { 1.0 };
            let clav_p = wp(B_CLAV[i], [0.0, 0.0, side * 0.08]);
            let sh = wp(B_UPPER[i], [0.0, 0.0, 0.0]);
            let el = wp(B_FORE[i], [0.0, 0.0, 0.0]);
            let hand = wp(B_FORE[i], [0.0, -0.29, 0.0]);
            let hip_j = wp(B_THIGH[i], [0.0, 0.0, 0.0]);
            let kn = wp(B_SHIN[i], [0.0, 0.0, 0.0]);
            let ank = wp(B_FOOT[i], [0.0, 0.0, 0.0]);
            let toe = wp(B_FOOT[i], [0.16, -0.05, 0.0]);
            segs.extend([
                (chest, clav_p, B_CLAV[i] as u8),
                (clav_p, sh, B_SCAP[i] as u8),
                (sh, el, B_UPPER[i] as u8),
                (el, hand, B_FORE[i] as u8),
                (hip, hip_j, B_HIP as u8),
                (hip_j, kn, B_THIGH[i] as u8),
                (kn, ank, B_SHIN[i] as u8),
                (ank, toe, B_FOOT[i] as u8),
            ]);
        }
        (p, b, segs)
    }

    /// Skins `mesh` on the CPU with the EXACT same Dual-Quaternion Skinning (DQS) + Corrective
    /// Blend Shapes that `viz/src/arena.rs` runs on the GPU (preserving full volume at extreme
    /// overhead shoulder raises with zero LBS candy-wrapper collapse).
    pub fn skin_eval(mesh: &SkinMesh, pose: &Pose, bones: &[M4; BONES]) -> Vec<SkinVert> {
        let mut dqs = [[0.0f32; 16]; BONES];
        for i in 0..BONES {
            dqs[i] = dual_quat(&mul(&bones[i], &mesh.bind_inv[i]));
        }
        let act = drivers(pose, 0.0, 0.0);
        let dot4 = |a: [f32; 4], b: [f32; 4]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
        let mut out = Vec::with_capacity(mesh.verts.len());
        for v in &mesh.verts {
            // Apply corrective blend shape in bind pose
            let dr = (v.corr[3] + 0.5).floor() as i32;
            let a = if (0..16).contains(&dr) { act[dr as usize] } else { 0.0 };
            let p0 = [
                v.pos[0] + v.corr[0] * a,
                v.pos[1] + v.corr[1] * a,
                v.pos[2] + v.corr[2] * a,
            ];
            let b0 = &dqs[(v.bones[0] as usize).min(BONES - 1)];
            let r0 = [b0[0], b0[1], b0[2], b0[3]];
            let mut qr = [0.0f32; 4];
            let mut qd = [0.0f32; 4];
            for k in 0..4 {
                let w = v.weights[k];
                if w <= 0.0 {
                    continue;
                }
                let bk = &dqs[(v.bones[k] as usize).min(BONES - 1)];
                let rk = [bk[0], bk[1], bk[2], bk[3]];
                let s = if k == 0 || dot4(r0, rk) >= 0.0 { w } else { -w };
                for c in 0..4 {
                    qr[c] += bk[c] * s;
                    qd[c] += bk[4 + c] * s;
                }
            }
            let ql = dot4(qr, qr).sqrt().max(1e-6);
            for c in 0..4 {
                qr[c] /= ql;
                qd[c] /= ql;
            }
            let qv = [qr[0], qr[1], qr[2]];
            let dv = [qd[0], qd[1], qd[2]];
            let rotated = add3(p0, mul3(cross(qv, add3(cross(qv, p0), mul3(p0, qr[3]))), 2.0));
            let moved = mul3(
                add3(sub(mul3(dv, qr[3]), mul3(qv, qd[3])), cross(qv, dv)),
                2.0,
            );
            let scale = b0[8];
            let lp = mul3(add3(rotated, moved), scale);
            let ln = norm(add3(v.nor, mul3(cross(qv, add3(cross(qv, v.nor), mul3(v.nor, qr[3]))), 2.0)));
            out.push(SkinVert { pos: lp, nor: ln, ..*v });
        }
        out
    }
}

// ------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    #[test]
    fn the_spine_bends_through_the_back_and_the_neck() {
        with_makehuman();
        let mut look = look_for("Ann Lee", 0);
        look.robot = false;
        look.elite = false;
        let m = human_mesh(&look);
        let on = |bone: usize| m.verts.iter().filter(|v| (0..4).any(|k| v.bones[k] as usize == bone && v.weights[k] > 0.3)).count();
        assert!(on(B_BELLY) > 300, "the abdomen carries its skin: {}", on(B_BELLY));
        assert!(on(B_NECK) > 100, "the neck carries its skin: {}", on(B_NECK));
        // (a lean forward: the abdomen turns part way, the chest the rest; the head's top the same
        // place as one hinge would put it, near enough)
        let mut p = STANCE;
        p[LEAN] = 0.6;
        let b = rig_bones(&p, 0.0, 1.0);
        let ang = |m: &M4| m[1].atan2(m[0]);
        let (belly, chest) = (ang(&b[B_BELLY]), ang(&b[B_TORSO]));
        assert!(belly.abs() > 0.1 && chest.abs() > belly.abs(), "the bend shared: abdomen {belly}, chest {chest}");
        // (a nod: the neck takes part, the head more)
        let mut p = STANCE;
        p[NOD] = 0.5;
        let b = rig_bones(&p, 0.0, 1.0);
        let r = rig_bones(&STANCE, 0.0, 1.0);
        let turned = |a: &M4, z: &M4| (ang(a) - ang(z)).abs();
        assert!(turned(&b[B_NECK], &r[B_NECK]) > 0.05 && turned(&b[B_HEAD], &r[B_HEAD]) > turned(&b[B_NECK], &r[B_NECK]));
    }

    #[test]
    fn flesh_folds_carries_fat_and_jiggles() {
        with_makehuman();
        let mut look = look_for("Ann Lee", 0);
        look.robot = false;
        look.elite = false;
        let lean = human_mesh(&Look { body: BodyShape { weight: 0.36, ..look.body }, ..look });
        let heavy = human_mesh(&Look { body: BodyShape { weight: 0.95, ..look.body }, ..look });
        let fat = |m: &SkinMesh| m.verts.iter().map(|v| v.fold[0]).sum::<f32>() / m.verts.len() as f32;
        assert!(fat(&heavy) > 2.0 * fat(&lean), "a heavy body carries more fat: {} vs {}", fat(&heavy), fat(&lean));
        assert!(heavy.verts.iter().all(|v| (0.0..=1.0).contains(&v.fold[0])));
        // (every crease has skin on it: the belly, the neck, each elbow, knee and groin)
        for code in 1..=8 {
            let n = heavy.verts.iter().filter(|v| v.fold[1] as i32 == code).count();
            assert!(n > 20, "crease {code} has {n} vertices");
        }
        // (the inside of a bend: the elbow's at the front, the knee's at the back)
        let inside = |code: i32| {
            let vs: Vec<_> = heavy.verts.iter().filter(|v| v.fold[1] as i32 == code && v.fold[2].abs() < 0.03).collect();
            vs.iter().map(|v| v.fold[3]).sum::<f32>() / vs.len().max(1) as f32
        };
        assert!(inside(3).abs() < 0.6, "elbow creases both sides about evenly {}", inside(3));
        // (a jiggle: a sudden stop throws the belly on, it swings back and settles)
        let mut j = Jiggle::default();
        let dt = 1.0 / 60.0;
        let mut x = 0.0f32;
        let mut most = 0.0f32;
        for f in 0..240 {
            if f < 30 {
                x += 2.0 * dt;
            }
            let o = j.step([x, 1.0, 0.0], dt, 3.2, 0.22);
            most = most.max(o[0].abs());
        }
        assert!(most > 0.003 && most <= 0.04, "the belly swung {most}");
        assert!(len3(j.off) < 0.002, "and settled: {:?}", j.off);
        // (the flesh slot: the belly bent forward leaning in, the chin down nodding)
        let mut p = STANCE;
        p[LEAN] = 0.5;
        p[NOD] = -0.3;
        let f = flesh(&p, &[[0.0; 3]; 3]);
        assert!(f[0] > 0.5 && f[1] == 0.0 && f[2] > 0.5 && f[3] == 0.0, "{f:?}");
    }

    #[test]
    fn every_face_is_its_own() {
        with_makehuman();
        let mh = MH_BODY.with(|b| b.borrow().clone()).unwrap();
        let faces = mh.targets.iter().filter(|t| t.name.starts_with("face/")).count();
        assert!(faces > 200, "the face's targets baked: {faces}");
        let (a, b) = (face_mix(&mh, 7), face_mix(&mh, 8));
        assert!(a.len() > 30 && b.len() > 30, "most modifiers used: {} {}", a.len(), b.len());
        assert_ne!(a, b, "two faces differ");
        assert!(a.iter().all(|(_, w)| *w > 0.0 && *w <= 1.0), "none past MakeHuman's own range");
        // (a left eye's modifier picks the same option as the right's)
        let name = |k: usize| mh.targets[k].name.clone();
        for (k, _) in &a {
            let n = name(*k);
            if n.contains("/r-") {
                let other = n.replace("/r-", "/l-");
                assert!(a.iter().any(|(j, _)| name(*j) == other), "{n} has its other side");
            }
        }
        assert!(face_mix(&mh, 0).is_empty(), "no seed, MakeHuman's own face");
        // (two people's heads are visibly apart: their faces' vertices a few millimetres on average)
        if std::env::var("FACE_PROBE").is_ok() {
            let mut look = look_for("Ann Lee", 0);
            look.robot = false;
            look.elite = false;
            let head = |seed: u32, masc: bool| {
                let mut l = look;
                l.body.face = seed;
                if !masc {
                    l.body.gender = 0.35;
                }
                let m = human_mesh(&l);
                m.verts.iter().filter(|v| v.bones[0] as usize == B_HEAD && v.weights[0] > 0.9 && v.col[3].floor() as i32 == 1).map(|v| v.pos).collect::<Vec<_>>()
            };
            for masc in [true, false] {
                let (a, b, z) = (head(7, masc), head(8, masc), head(0, masc));
                let d = |x: &Vec<V3>, y: &Vec<V3>| x.iter().zip(y).map(|(p, q)| len3(sub(*p, *q))).sum::<f32>() / x.len().max(1) as f32 * 1000.0;
                eprintln!("masc {masc}: {} head verts; face 7 vs 8: {:.2} mm, 7 vs none: {:.2} mm", a.len(), d(&a, &b), d(&a, &z));
            }
        }
        // (a face never changes the head's size: its crown as high above the eyes, near enough,
        // whoever's face it is; the chin is the face's own)
        let mut look = look_for("Ann Lee", 0);
        (look.robot, look.elite, look.agent) = (false, false, false);
        let tall = |seed: u32| {
            let mut l = look;
            l.body.face = seed;
            let m = human_mesh(&l);
            let inv = invert(&bind_pose_of(&l)[B_HEAD]);
            let ys: Vec<f32> = m.verts.iter().filter(|v| v.bones[0] as usize == B_HEAD && v.weights[0] > 0.9 && v.col[3].floor() as i32 == 1).map(|v| world(&inv, v.pos)[1]).collect();
            ys.iter().cloned().fold(f32::MIN, f32::max)
        };
        let sizes: Vec<f32> = (1..9u32).map(|k| tall(k * 7919)).collect();
        let (lo, hi) = (sizes.iter().cloned().fold(f32::MAX, f32::min), sizes.iter().cloned().fold(f32::MIN, f32::max));
        assert!(hi / lo < 1.04, "crowns within 4% of each other's height: {sizes:?}");
        // (everyone gets one)
        assert!(look_for("Ann Lee", 0).body.face != 0 && look_for("Ann Lee", 0).body.face != look_for("Bob Stone", 1).body.face);
    }

    #[test]
    fn a_fighters_background_is_what_came_before() {
        let mut h = History::default();
        let day = 86400.0;
        h.add(0.0, "Ann", &[("src/core/a.rs", 0)]);
        h.add(day, "Bob", &[("docs/readme.md", 1)]);
        h.add(2.0 * day, "Ann", &[("src/core/a.rs", 1), ("src/core/b.rs", 0)]);
        h.add(30.0 * day, "Ann", &[("src/ui/c.rs", 1)]);
        h.add(40.0 * day, "Bob", &[("src/core/a.rs", 1)]);
        let ann = h.author_index("Ann").unwrap();
        let b = h.background(ann, 4);
        assert_eq!((b.commits, b.total, b.days, b.rank, b.authors, b.added), (3, 4, 3, 1, 2, 2));
        assert_eq!((b.first_ts, b.last_ts, b.at_ts), (0.0, 30.0 * day, 40.0 * day));
        assert_eq!((b.area.as_str(), b.file.as_str()), ("src/core", "src/core/a.rs"));
        // (nothing yet: no rank, no area)
        let bob = h.author_index("Bob").unwrap();
        let b = h.background(bob, 1);
        assert_eq!((b.commits, b.rank, b.area.as_str()), (0, 0, ""));
    }

    use super::*;

    fn hist(commits: &[(f64, &str, &[(&str, u8)])]) -> History {
        let mut h = History::default();
        for &(ts, a, ch) in commits {
            h.add(ts, a, ch);
        }
        h
    }

    #[test]
    fn hud_at_reads_a_move_ahead() {
        let day = 86400.0;
        let mut g = Game::new();
        g.add_commit(0.0, "ann", &[("a.rs", 0), ("b.rs", 0)]);
        g.add_commit(10.0 * day, "bob", &[("a.rs", 1)]);
        g.set_done(true);
        assert!(g.start("ann", "bob"));
        let h = g.hud_at(2);
        assert_eq!(h.index, 2);
        assert_eq!(h.mv.map(|m| m.kind), Some(Kind::Punch));
        assert!(h.mv.is_some_and(|m| m.st == h.st));
        assert!(g.hud_at(99).mv.is_none());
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
    fn the_fight_moves_about_the_room() {
        // (bob keeps landing blows on ann's files, ann now and then answering)
        let mut c: Vec<(&str, &str, bool, &[(&str, u8)])> = vec![("ann", "start", false, &[("a.rs", 0), ("b.rs", 0), ("c.rs", 0), ("d.rs", 0)])];
        for k in 0..12 {
            let f: &[(&str, u8)] = [&[("a.rs", 1)][..], &[("b.rs", 1)], &[("c.rs", 1)], &[("d.rs", 1)]][k % 4];
            c.push((if k % 3 == 2 { "ann" } else { "bob" }, "edit", false, f));
        }
        let f = fight_of(&c);
        let n = f.moves.len();
        assert_eq!(ground(&f.moves, 0), (0.0, GAP, 0.0));
        let mut moved = 0.0f32;
        for i in 0..=n {
            let (c, g, z) = ground(&f.moves, i);
            // (in the room, never on top of each other, never far off the line)
            assert!(c.abs() <= 1.05 && g > 0.7 && g < 1.2 && z.abs() <= 0.32, "{i}: {c} {g} {z}");
            moved = moved.max(c.abs());
            if f.moves.get(i).is_some_and(|m| m.kind == Kind::Round) {
                assert_eq!((c, g, z), (0.0, GAP, 0.0));
            }
        }
        assert!(moved > 0.3, "{moved}");
        // (a blow that lands drives the one it's at back: the middle moves their way)
        let i = (1..n).find(|&i| f.moves[i].kind.attack() && !f.moves[i].block && f.moves[i].evade == 0 && !f.moves[i].ko && f.moves.get(i + 1).is_some_and(|m| m.kind != Kind::Round)).unwrap();
        let face = if f.moves[i].w == 0 { 1.0 } else { -1.0 };
        let shift = ground(&f.moves, i + 1).0 - ground(&f.moves, i).0;
        assert!(shift * face > 0.0 || ground(&f.moves, i).0.abs() >= 1.05, "{shift}");
        // (and some punches go to the belly)
        let body = (0..400u32).filter(|&k| { let mut m = Move::marker(Kind::Punch, 0.0, State::default()); m.commit = k; body_blow(&m, Technique::Standard) }).count();
        assert!((100..220).contains(&body), "{body}");
    }

    #[test]
    fn fights_are_found_and_replayed() {
        let day = 86400.0;
        let mut h = History::default();
        h.add(0.0, "ann", &[("a.rs", 0), ("b.rs", 0)]);
        h.add(1.0 * day, "bob", &[("a.rs", 1)]); // bob hits ann
        h.add(2.0 * day, "ann", &[("a.rs", 1)]); // ann hits back
        h.add(3.0 * day, "bob", &[("a.rs", 1)]);
        h.add(4.0 * day, "ann", &[("a.rs", 1)]); // each has landed two now
        h.add(5.0 * day, "bob", &[("b.rs", 2)]); // and bob again: a fight of 5
        h.add(6.0 * day, "cat", &[("c.rs", 0)]);
        // two months later, a lone exchange: no fight
        h.add(70.0 * day, "ann", &[("a.rs", 1)]);
        let f = find_fights(&h);
        assert_eq!(f.len(), 1);
        let e = &f[0];
        assert_eq!((h.author(e.a), h.author(e.b)), ("bob", "ann"));
        assert_eq!((e.from, e.until, e.exchanges, e.hits), (1, 6, 5, [3, 2]));
        assert_eq!(h.path(e.files[0].0), "a.rs");
        // replayed: the stretch's moves, ownership from before it, a winner at the end
        let mut g = Game::new();
        g.add_commit(0.0, "ann", &[("a.rs", 0), ("b.rs", 0)]);
        g.add_commit(1.0 * day, "bob", &[("a.rs", 1)]);
        g.add_commit(2.0 * day, "ann", &[("a.rs", 1)]);
        g.add_commit(3.0 * day, "bob", &[("a.rs", 1)]);
        g.add_commit(4.0 * day, "ann", &[("a.rs", 1)]);
        g.add_commit(5.0 * day, "bob", &[("b.rs", 2)]);
        assert_eq!(g.fights().len(), 1);
        assert!(g.start_episode(0));
        let fight = g.fight().unwrap();
        assert!(fight.over);
        let kinds: Vec<Kind> = fight.moves.iter().map(|m| m.kind).collect();
        assert_eq!(kinds, [Kind::Round, Kind::Punch, Kind::Punch, Kind::Punch, Kind::Punch, Kind::Sweep, Kind::Final]);
        // (one reply and over (bob, ann, bob, bob: 3–1) is no fight)
        let mut one = History::default();
        one.add(0.0, "ann", &[("a.rs", 0), ("b.rs", 0), ("c.rs", 0)]);
        one.add(1.0 * day, "bob", &[("a.rs", 1)]);
        one.add(2.0 * day, "ann", &[("a.rs", 1)]);
        one.add(3.0 * day, "bob", &[("b.rs", 1)]);
        one.add(4.0 * day, "bob", &[("c.rs", 1)]);
        assert!(find_fights(&one).is_empty());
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
        // jeans and a T-shirt: painted on the body (no separate surface over it)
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
    fn defeated_body_rests_on_ground_without_clipping() {
        for height in [0.92f32, 1.0, 1.08] {
            for t in [0.25f32, 0.6, 1.2, 2.5, 4.0] {
                let (p, _) = knockdown(t, 0.8, &STANCE);
                let b = world_bones(&Spot::lane(0, 0.0), &p, 0.0, height);
                let contacts = [
                    (B_HIP, [-0.05, 0.0, 0.0], 0.11 * height),
                    (B_TORSO, [-0.07, 0.48, -0.14], 0.095 * height),
                    (B_TORSO, [-0.07, 0.48, 0.14], 0.095 * height),
                    (B_HEAD, [-0.02, 0.04, 0.0], 0.105 * height),
                    (B_FORE[0], [0.0; 3], 0.055 * height),
                    (B_FORE[1], [0.0; 3], 0.055 * height),
                    (B_FORE[0], [0.0, -0.29, 0.0], 0.058 * height),
                    (B_FORE[1], [0.0, -0.29, 0.0], 0.058 * height),
                    (B_SHIN[0], [0.0; 3], 0.070 * height),
                    (B_SHIN[1], [0.0; 3], 0.070 * height),
                    (B_FOOT[0], [-0.02, -0.04, 0.0], 0.055 * height),
                    (B_FOOT[1], [-0.02, -0.04, 0.0], 0.055 * height),
                ];
                let mut lo = f32::INFINITY;
                for (bone, loc, rad) in contacts {
                    let y = world(&b[bone], loc)[1] - rad;
                    assert!(y >= -0.005, "height {height} t={t}: bone {bone} clipped floor at y={y}");
                    if t >= 3.5 {
                        assert!(y <= 0.035, "height {height} t={t}: settled bone {bone} floating at y={y}");
                    }
                    lo = lo.min(y);
                }
                if t >= 1.2 {
                    assert!(lo <= 0.015, "height {height} t={t}: defeated body hovering at y={lo}");
                }
            }
        }
    }

    /// MakeHuman's body, baked (www/fighter-body.bin), handed over on this thread
    fn with_makehuman() {
        let path = std::env::var("MH_BIN").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../www/fighter-body.bin").to_string());
        set_human_base(&std::fs::read(path).expect("bake it: python3 scripts/bake_makehuman.py")).unwrap();
    }

    #[test]
    fn makehuman_bodies_stand_where_the_rig_is() {
        assert!(set_human_base(b"nope").is_err());
        with_makehuman();
        if let Ok(dir) = std::env::var("MH_OBJ") {
            for (k, name) in ["Mia Chen", "sharkdp", "David Peter", "Ann", "Ola Nordmann", "Rick van Hattem"].iter().enumerate() {
                let mut look = look_for(name, k % 2);
                look.robot = false;
                look.agent = false;
                if std::env::var("MH_BARE").is_ok() {
                    look.outfit = 4;
                }
                if let Some(o) = std::env::var("MH_OUTFIT").ok().and_then(|o| o.parse().ok()) {
                    look.outfit = o;
                }
                if std::env::var("MH_OUTFITS").is_ok() {
                    look.outfit = k as u8;
                }
                if std::env::var("MH_SWEEP").is_ok() {
                    look = look_for("Ann", 0);
                    (look.robot, look.agent, look.outfit, look.hair_style, look.facial) = (false, false, 4, 7, 0);
                    look.body = [
                        BodyShape { age: 25.0, ..FIGHTER_BODY },
                        BodyShape { age: 55.0, ..FIGHTER_BODY },
                        BodyShape { age: 90.0, ..FIGHTER_BODY },
                        BodyShape { muscle: 0.2, weight: 0.3, ..FIGHTER_BODY },
                        BodyShape { muscle: 1.0, weight: 0.9, ..FIGHTER_BODY },
                        BodyShape { gender: 0.2, ..FIGHTER_BODY },
                    ][k];
                }
                let m = human_mesh(&look);
                let mut obj = String::new();
                for v in &m.verts {
                    obj += &format!("v {} {} {} {} {} {}\nvn {} {} {}\n", v.pos[0], v.pos[1], v.pos[2], v.col[0].sqrt(), v.col[1].sqrt(), v.col[2].sqrt(), v.nor[0], v.nor[1], v.nor[2]);
                }
                for t in m.indices.chunks(3) {
                    obj += &format!("f {0}//{0} {1}//{1} {2}//{2}\n", t[0] + 1, t[1] + 1, t[2] + 1);
                }
                std::fs::write(format!("{dir}/fighter{k}.obj"), obj).unwrap();
            }
        }
        let bind = bind_pose();
        for name in ["Mia Chen", "sharkdp", "David Peter", "Ann"] {
            let mut look = look_for(name, 0);
            look.robot = false;
            look.agent = false;
            let m = human_mesh(&look);
            assert!(m.verts.iter().all(|v| v.pos.iter().chain(&v.nor).all(|x| x.is_finite())));
            let skin: Vec<&SkinVert> = m.verts.iter().filter(|v| v.col[3].floor() == M_SKIN).collect();
            let (lo, hi) = skin.iter().fold(([9f32; 3], [-9f32; 3]), |(lo, hi), v| ([0, 1, 2].map(|k| lo[k].min(v.pos[k])), [0, 1, 2].map(|k| hi[k].max(v.pos[k]))));
            // (standing on the floor, as tall as the rig, the arms down by the sides)
            assert!(lo[1] > -0.02 && lo[1] < 0.06, "{name}: the soles at {}", lo[1]);
            assert!(hi[1] > 1.9 && hi[1] < 2.02, "{name}: the crown at {}", hi[1]);
            assert!(hi[2] < 0.75 && lo[2] > -0.75, "{name}: {lo:?} {hi:?}");
            // (the first leg on the rig's first side, the face forward)
            let thigh = skin.iter().filter(|v| v.bones[0] as usize == B_THIGH[0] && v.weights[0] > 0.9);
            let worst = thigh.clone().map(|v| v.pos[2]).fold(-9f32, f32::max);
            // (the inner thigh meets the other at the crotch, on the middle)
            assert!(worst < 0.01, "{name}: a thigh vertex at z {worst} ({:?})", look.body);
            let face = world(&bind[B_HEAD], [0.11, -0.02, 0.0]);
            assert!(skin.iter().any(|v| len3(sub(v.pos, face)) < 0.04), "{name}: no nose at the rig's");
            // (the skin's normals point out of it: at the chest, forward; bare-chested, in trunks)
            look.outfit = 4;
            let m = human_mesh(&look);
            let skin: Vec<&SkinVert> = m.verts.iter().filter(|v| v.col[3].floor() == M_SKIN).collect();
            let chest = world(&bind[B_TORSO], [0.11, 0.42, 0.0]);
            let near = skin.iter().filter(|v| len3(sub(v.pos, chest)) < 0.08 && v.pos[0] > 0.05);
            assert!(near.clone().count() > 0 && near.clone().all(|v| v.nor[0] > 0.0), "{name}: the chest");
        }
    }

    #[test]
    fn makehuman_sliders_make_the_body() {
        with_makehuman();
        let mh = MH_BODY.with(|b| b.borrow().clone()).unwrap();
        // (every target the mixing asks for is in the file: all but young, average, average,
        // which is the base itself)
        let all = BodyShape { age: 57.0, gender: 0.5, muscle: 0.3, weight: 0.7, height: 0.2, african: 1.0, asian: 1.0, caucasian: 1.0, face: 0 };
        let mix = mh_mix(&mh, &all);
        // (muscle and weight between two levels each: four of the nine, but the base; three ethnic
        // targets, one height; for each gender and age)
        let young_old = (3 + 3 + 1) + (4 + 3 + 1);
        assert_eq!(mix.len(), 2 * young_old, "{:?}", mix.iter().map(|m| &mh.targets[m.0].name).collect::<Vec<_>>());
        // (each gender and age's muscle and weight shares add up to it, as MakeHuman's do)
        let uni: f32 = mix.iter().filter(|(k, _)| mh.targets[*k].name.starts_with("universal")).map(|m| m.1).sum();
        assert!((uni - (1.0 - 0.5 * 0.5 * 0.6 * 0.6 * 4.0 * 0.5)).abs() < 0.2, "{uni}");
        // (the defaults: no targets but the ethnic mix, as MakeHuman's own default body)
        let base = mh_mix(&mh, &BodyShape::default());
        assert!(base.iter().all(|(k, _)| !mh.targets[*k].name.starts_with("universal") && !mh.targets[*k].name.contains("height")));
        // each slider changes the body where it should
        let bind = bind_pose();
        let mut look = look_for("Ann", 0);
        look.robot = false;
        look.agent = false;
        look.outfit = 4;
        let body = |b: BodyShape| {
            let mut l = look;
            l.body = b;
            mh_skin(&mh, &l, &bind).0
        };
        let moved = |a: &[SkinVert], b: &[SkinVert], near: V3, r: f32| a.iter().zip(b).filter(|(v, _)| len3(sub(v.pos, near)) < r).map(|(v, w)| len3(sub(v.pos, w.pos))).fold(0f32, f32::max);
        let chest = world(&bind[B_TORSO], [0.12, 0.42, 0.08]);
        let (f, m) = (body(BodyShape { gender: 0.0, ..FIGHTER_BODY }), body(BodyShape { gender: 1.0, ..FIGHTER_BODY }));
        assert!(moved(&f, &m, chest, 0.08) > 0.01, "gender: the chest");
        let (young, old) = (body(BodyShape { age: 25.0, ..FIGHTER_BODY }), body(BodyShape { age: 90.0, ..FIGHTER_BODY }));
        assert!(moved(&young, &old, chest, 0.2) > 0.005, "age");
        let arm = world(&bind[B_UPPER[0]], [0.0, -0.15, 0.0]);
        let (thin, strong) = (body(BodyShape { muscle: 0.0, ..FIGHTER_BODY }), body(BodyShape { muscle: 1.0, ..FIGHTER_BODY }));
        assert!(moved(&thin, &strong, arm, 0.08) > 0.005, "muscle: the arm");
        // (whatever the sliders, the body stands where the rig is)
        for v in [&f, &m, &young, &old, &thin, &strong] {
            let lo = v.iter().map(|x| x.pos[1]).fold(9f32, f32::min);
            assert!(lo > -0.03 && lo < 0.07, "the soles at {lo}");
        }
        // and the page can set anyone's
        let mut g = Game::new();
        g.preview("Ann", "Bo");
        let own = g.looks[0].body;
        let shape = BodyShape { age: 70.0, ..FIGHTER_BODY };
        g.set_body_shape("ann", Some(shape));
        // (the sliders the page's; the face still their own)
        let set = BodyShape { face: own.face, ..shape };
        assert_eq!(g.looks[0].body, set);
        assert_eq!(g.look_of("Ann", 1).body, set);
        g.set_body_shape("Ann", None);
        assert_eq!(g.looks[0].body, own);
    }

    /// A vertex skinned as the shader skins it: its bones' dual quaternions blended (each the same
    /// way round as the first), then the scale.
    fn dq_skin(bones: &[M4], v: &SkinVert, p: V3) -> V3 {
        let b0 = &bones[v.bones[0] as usize];
        let (mut r, mut d) = ([0.0f32; 4], [0.0f32; 4]);
        for j in 0..4 {
            let b = &bones[v.bones[j] as usize];
            let dot: f32 = (0..4).map(|k| b[k] * b0[k]).sum();
            let w = v.weights[j] * if dot >= 0.0 { 1.0 } else { -1.0 };
            for k in 0..4 {
                r[k] += b[k] * w;
                d[k] += b[4 + k] * w;
            }
        }
        let l = (r.iter().map(|x| x * x).sum::<f32>()).sqrt().max(1e-6);
        let mut q = [0.0f32; 16];
        for k in 0..4 {
            q[k] = r[k] / l;
            q[4 + k] = d[k] / l;
        }
        q[8] = b0[8];
        dq_apply(&q, p)
    }

    #[test]
    fn dual_quaternions_move_points_as_their_matrices_do() {
        let mut p = STANCE;
        (p[SHR], p[ELL], p[KNL], p[TWIST], p[LEAN], p[FALL]) = (3.0, 2.2, -1.8, 0.4, 0.3, -0.7);
        for height in [1.0f32, 1.07] {
            for m in rig_bones(&p, 0.3, height) {
                let q = dual_quat(&m);
                for pt in [[0.1f32, -0.2, 0.05], [0.0, 0.0, 0.0], [-0.3, 0.7, 0.2]] {
                    let (a, b) = (world(&m, pt), dq_apply(&q, pt));
                    assert!(len3(sub(a, b)) < 1e-4, "{a:?} vs {b:?}");
                }
            }
        }
    }

    /// The upper arm's twist about its own length, against the shortest swing from the bind pose
    /// to where it points (radians): what a raised arm shouldn't do on its own.
    fn arm_twist(p: &Pose, side: usize) -> f32 {
        // (against the arm raised as far forward, out only as far as the bind pose's hang)
        let mut bindp = *p;
        (bindp[ABL], bindp[ABR]) = (p[ABL].min(0.69), p[ABR].min(0.69));
        let rest = rig_bones(&bindp, 0.0, 1.0);
        let now = rig_bones(p, 0.0, 1.0);
        let local = |m: &M4, t: &M4| mul(&invert(t), m);
        let (r, n) = (local(&rest[B_UPPER[side]], &rest[B_TORSO]), local(&now[B_UPPER[side]], &now[B_TORSO]));
        let col = |m: &M4, c: usize| norm([m[c * 4], m[c * 4 + 1], m[c * 4 + 2]]);
        let (d0, d1) = (mul3(col(&r, 1), -1.0), mul3(col(&n, 1), -1.0));
        // (the rest frame's z carried by the shortest turn from d0 to d1)
        let axis = cross(d0, d1);
        let s = len3(axis);
        let c = dot3(d0, d1).clamp(-1.0, 1.0);
        let z0 = col(&r, 2);
        let z_swing = if s < 1e-5 {
            z0
        } else {
            let k = mul3(axis, 1.0 / s);
            let ang = s.atan2(c);
            add3(add3(mul3(z0, ang.cos()), mul3(cross(k, z0), ang.sin())), mul3(k, dot3(k, z0) * (1.0 - ang.cos())))
        };
        let z1 = col(&n, 2);
        dot3(cross(z_swing, z1), d1).atan2(dot3(z_swing, z1))
    }

    #[test]
    fn raised_arms_do_not_twist_on_their_own() {
        let mut out = String::new();
        for &(flex, abd) in &[(0.0f32, 0.69f32), (0.0, 1.5), (0.0, 2.45), (0.5, 2.45), (1.2, 0.69), (1.2, 2.45), (2.6, 0.69), (0.7, 2.45)] {
            let mut p = STANCE;
            (p[SHL], p[ABL], p[SHR], p[ABR], p[SHW]) = (flex, abd, flex, abd, 0.2);
            out += &format!("flex {flex:.2} abd {abd:.2}: twist L {:+.0}° R {:+.0}°\n", arm_twist(&p, 0).to_degrees(), arm_twist(&p, 1).to_degrees());
            for side in 0..2 {
                assert!(arm_twist(&p, side).abs() < 2f32.to_radians(), "flex {flex} abd {abd}: the arm rolled {:.0}°", arm_twist(&p, side).to_degrees());
                // (pointing where the two angles say: out, then forward)
                let sd = if side == 0 { -1.0 } else { 1.0 };
                let e = rz(&rx(&I4, -sd * abd), flex);
                let want = norm([-e[4], -e[5], -e[6]]);
                let b = rig_bones(&p, 0.0, 1.0);
                let m = mul(&invert(&b[B_TORSO]), &b[B_UPPER[side]]);
                let got = norm([-m[4], -m[5], -m[6]]);
                assert!(dot3(want, got) > 0.9999, "flex {flex} abd {abd}: pointing {got:?}, not {want:?}");
            }
        }
        if std::env::var("MH_TWIST").is_ok() {
            eprint!("{out}");
        }
    }

    #[test]
    fn shirts_hang_off_the_body() {
        // (MH_DRAPE=1: rows across a T-shirt's front: the skin's depth, and the shirt's over it)
        if std::env::var("MH_DRAPE").is_err() {
            return;
        }
        with_makehuman();
        let mut look = look_for("Ann", 0);
        (look.robot, look.agent, look.outfit) = (false, false, std::env::var("MH_DRAPE").ok().and_then(|v| v.parse().ok()).unwrap_or(2));
        let m = human_mesh(&look);
        let inv = invert(&bind_pose_of(&look)[B_TORSO]);
        let qs: Vec<(V3, bool)> = m.verts.iter().enumerate().map(|(i, v)| (world(&inv, v.pos), i < 13380)).collect();
        // (straight down the middle of the front: the skin's depth and the shirt's, by height)
        let mut mid: Vec<(f32, f32, bool)> = m.verts.iter().enumerate().filter(|(_, v)| v.pos[2].abs() < 0.006 && v.pos[0] > 0.0 && v.pos[1] > 0.95 && v.pos[1] < 1.3).map(|(i, v)| (v.pos[1], v.pos[0], i < 13380)).collect();
        mid.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (y, x, skin) in &mid {
            eprintln!("  mid y {y:.3} {} x {x:.3}", if *skin { "skin " } else { "cloth" });
        }
        for y in [0.15f32, 0.25, 0.33, 0.42] {
            let mut cells = String::new();
            for az in [0.0f32, 0.02, 0.04, 0.06, 0.08, 0.1, 0.12, 0.14] {
                let pick = |skin: bool| qs.iter().filter(|(q, s)| *s == skin && (q[1] - y).abs() < 0.006 && (q[2] - az).abs() < 0.006 && q[0] > 0.0).map(|(q, _)| q[0]).fold(f32::MIN, f32::max);
                let (sk, cl) = (pick(true), pick(false));
                cells += &format!(" {:.0}:{:.1}/{:.1}", az * 100.0, sk * 100.0, (cl - sk) * 100.0);
            }
            eprintln!("y {y:.2} (cm: skin depth / shirt off it):{cells}");
        }
    }

    #[test]
    fn mouth_fits_each_body() {
        // (MH_MOUTH=1 prints where each body's mouth parts sit against its lips)
        with_makehuman();
        for (k, name) in ["Mia Chen", "sharkdp", "David Peter", "Ann", "Ola Nordmann", "Rick van Hattem"].iter().enumerate() {
            let mut look = look_for(name, k % 2);
            (look.robot, look.agent) = (false, false);
            if std::env::var("MH_MOUTH").is_ok() {
                eprintln!("{name}: {:?}", look.body);
            }
            let m = human_mesh(&look);
            if std::env::var("MH_CHEST").is_ok() {
                // (how far the chest stands out at the nipple, past the sternum between them)
                let inv = invert(&bind_pose_of(&look)[B_TORSO]);
                let qs: Vec<V3> = m.verts.iter().take(13380).map(|v| world(&inv, v.pos)).collect();
                let tip = qs.iter().filter(|q| q[2].abs() > 0.05 && q[2].abs() < 0.16 && q[1] > 0.3 && q[1] < 0.5).fold([f32::MIN; 3], |a, q| if q[0] > a[0] { *q } else { a });
                let sternum = qs.iter().filter(|q| q[2].abs() < 0.012 && (q[1] - tip[1]).abs() < 0.02).map(|q| q[0]).fold(f32::MIN, f32::max);
                let under = qs.iter().filter(|q| (q[2].abs() - tip[2].abs()).abs() < 0.015 && (q[1] - (tip[1] - 0.06)).abs() < 0.012).map(|q| q[0]).fold(f32::MIN, f32::max);
                eprintln!("{name}: chest tip {:.3} m out at height {:.3}, {:.1} cm past the sternum, {:.1} cm past the chest 6 cm below it", tip[0], tip[1], (tip[0] - sternum) * 100.0, (tip[0] - under) * 100.0);
                if name == &"Ann" {
                    // (a row straight across the chest at each height: depth by distance from the middle)
                    for y in [0.40f32, 0.42, 0.44, 0.46] {
                        let mut row: Vec<(f32, f32)> = qs.iter().filter(|q| (q[1] - y).abs() < 0.005 && q[2] > 0.0 && q[2] < 0.17 && q[0] > 0.05).map(|q| (q[2], q[0])).collect();
                        row.sort_by(|a, b| a.0.total_cmp(&b.0));
                        let cells: Vec<String> = row.iter().map(|(z, x)| format!("{:.0}:{:.1}", z * 100.0, x * 100.0)).collect();
                        eprintln!("  y {y:.2}: {}", cells.join(" "));
                    }
                }
            }
        }
    }

    #[test]
    fn joints_bend_with_corrective_shapes() {
        with_makehuman();
        let mut look = look_for("Ann", 0);
        (look.robot, look.agent, look.outfit) = (false, false, 4);
        if let Some(o) = std::env::var("MH_DRESS").ok().and_then(|o| o.parse().ok()) {
            // (MH_DRESS=n: in outfit n instead)
            look.outfit = o;
        }
        if std::env::var("MH_GUARD").is_ok() {
            look.hands = 2;
        }
        let m = human_mesh(&look);
        let bind = bind_pose();
        if let Ok(dir) = std::env::var("MH_FACES") {
            // (one face four ways: neutral, joy, effort, pain)
            for (k, (jaw, smile, brow)) in [(0.0f32, 0.0f32, 0.0f32), (0.38, 1.0, 0.55), (0.35, -0.45, -0.9), (0.6, -0.7, 0.6)].iter().enumerate() {
                let mut p = STANCE;
                (p[JAW], p[SMILE], p[BROW], p[SHW]) = (*jaw, *smile, *brow, body_shoulder(&look));
                if std::env::var("MH_FACES_TURN").is_ok() {
                    // (the head turned and tipped back: the mouth's parts must go with it)
                    (p[TURN], p[NOD], p[TILT]) = (0.55, 0.4, 0.15);
                }
                let pose = rig_bones(&p, 0.0, 1.0);
                let dq: Vec<M4> = (0..BONES).map(|b| dual_quat(&mul(&pose[b], &m.bind_inv[b]))).collect();
                // (with the corrective shapes, as the shader adds them)
                let act = drivers(&p, 0.0, 0.0);
                let mut obj = String::new();
                for v in &m.verts {
                    let dd = v.corr[3].round() as i32;
                    let q = if dd >= 0 { add3(v.pos, mul3([v.corr[0], v.corr[1], v.corr[2]], act[dd as usize])) } else { v.pos };
                    let w = dq_skin(&dq, v, q);
                    let n = sub(dq_skin(&dq, v, add3(q, mul3(v.nor, 0.01))), w);
                    obj += &format!("v {} {} {} {} {} {}\nvn {} {} {}\n", w[0], w[1], w[2], v.col[0].sqrt(), v.col[1].sqrt(), v.col[2].sqrt(), n[0], n[1], n[2]);
                }
                for t in m.indices.chunks(3) {
                    obj += &format!("f {0}//{0} {1}//{1} {2}//{2}\n", t[0] + 1, t[1] + 1, t[2] + 1);
                }
                std::fs::write(format!("{dir}/face{k}.obj"), obj).unwrap();
            }
        }
        if std::env::var("MH_BAG").is_ok() {
            let mut p = victory(1, 1.0, 1.0, false, 0.0);
            p[SHW] = body_shoulder(&look);
            let pose = rig_bones(&p, 0.0, 1.0);
            let dq: Vec<M4> = (0..BONES).map(|b| dual_quat(&mul(&pose[b], &m.bind_inv[b]))).collect();
            let mut by: std::collections::BTreeMap<usize, (u32, f32)> = Default::default();
            let mut shown = 0;
            for v in m.verts.iter().take(10188) {
                let w = dq_skin(&dq, v, v.pos);
                if w[2].abs() > 0.22 && w[1] > 1.15 && w[1] < 1.5 {
                    let e = by.entry(v.bones[0] as usize).or_default();
                    e.0 += 1;
                    e.1 = e.1.max(len3(sub(w, v.pos)));
                    if shown < 6 && v.bones[0] as usize == B_TORSO {
                        shown += 1;
                        eprintln!("bind {:?} -> {:?} bones {:?} w {:?}", v.pos.map(|x| (x * 100.0).round() / 100.0), w.map(|x| (x * 100.0).round() / 100.0), v.bones, v.weights.map(|x| (x * 100.0).round() / 100.0));
                    }
                }
            }
            eprintln!("in the bag, by main bone: {by:?}");
        }
        // (every joint drives its shapes, each small: a centimetre or so)
        for d in 0..DRIVERS {
            let n = m.verts.iter().filter(|v| v.corr[3] as i32 == d as i32).count();
            assert!(n > 20, "driver {d}: {n} vertices");
        }
        // Joint muscle corrective shapes stay under 2.5 cm; driver 8 (open-palm hand uncurl) moves up to ~25 cm
        assert!(m.verts.iter().all(|v| len3([v.corr[0], v.corr[1], v.corr[2]]) < if v.corr[3] >= 7.5 { 0.25 } else { 0.025 }));
        // (the biceps bulges out, on the arm's front; the inner elbow creases in)
        let inv = invert(&bind[B_UPPER[0]]);
        let out_front = m.verts.iter().filter(|v| v.corr[3] as i32 == 0 && dot3([v.corr[0], v.corr[1], v.corr[2]], v.nor) > 0.012).all(|v| world(&inv, v.pos)[0] > 0.0);
        assert!(out_front);
        assert!(m.verts.iter().any(|v| v.corr[3] as i32 == 0 && dot3([v.corr[0], v.corr[1], v.corr[2]], v.nor) < -0.005));
        // (driven by the joints: straight, none; bent, theirs)
        assert_eq!(drivers(&STANCE.map(|_| 0.0), 0.0, 0.0)[..8], [0.0; 8]);
        let mut bent = STANCE;
        (bent[ELL], bent[KNR], bent[SHR]) = (2.3, -2.0, 2.8);
        let d = drivers(&bent, 1.0, 0.8);
        assert!(d[0] > 0.99 && d[5] > 0.99 && d[3] > 0.99 && d[8] > 0.99, "{d:?}");
        if std::env::var("MH_WING").is_ok() {
            // (which skin swings furthest with the arms overhead: the torso's side, by its weights)
            let mut p = victory(1, 1.0, 1.0, false, 0.0);
            p[SHW] = body_shoulder(&look);
            let pose = rig_bones(&p, 0.0, 1.0);
            let dq: Vec<M4> = (0..BONES).map(|b| dual_quat(&mul(&pose[b], &m.bind_inv[b]))).collect();
            let gh_y = world(&bind[B_UPPER[1]], [0.0; 3])[1];
            let mut moved: Vec<(f32, usize)> = Vec::new();
            for (i, v) in m.verts.iter().enumerate().take(13380) {
                if v.pos[1] > gh_y - 0.03 || v.pos[1] < gh_y - 0.35 || v.pos[2].abs() > 0.2 {
                    continue;
                }
                let w = dq_skin(&dq, v, v.pos);
                // (the torso's own move, to compare)
                let t = world(&mul(&pose[B_TORSO], &m.bind_inv[B_TORSO]), v.pos);
                moved.push((len3(sub(w, t)), i));
            }
            moved.sort_by(|a, b| b.0.total_cmp(&a.0));
            for &(d, i) in moved.iter().take(25) {
                let v = &m.verts[i];
                eprintln!("off torso {d:.3} at {:?} bones {:?} weights {:?}", v.pos.map(|x| (x * 100.0).round() / 100.0), v.bones, v.weights.map(|x| (x * 100.0).round() / 100.0));
            }
            let n = moved.iter().filter(|m| m.0 > 0.05).count();
            eprintln!("{n} of {} side-of-chest vertices more than 5 cm off the torso", moved.len());
        }
        if let Ok(dir) = std::env::var("MH_POSED") {
            // (the same body bent, without and with its shapes, skinned as the shader does)
            let mut p = STANCE;
            (p[ELL], p[ELR], p[SHL], p[SHR], p[KNL], p[KNR], p[HIPL], p[HIPR]) = (2.3, 2.2, 1.4, 2.6, -1.9, -1.2, 1.4, 0.9);
            if let Ok(style) = std::env::var("MH_ARMSUP") {
                // (MH_ARMSUP=n: victory style n, at its height)
                p = victory(style.parse().unwrap_or(1), 1.0, 1.0, false, 0.0);
            }
            if std::env::var("MH_GUARD").is_ok() {
                p = STANCE;
            }
            p[SHW] = body_shoulder(&look);
            let pose = rig_bones(&p, 0.0, 1.0);
            let act = drivers(&p, 0.0, 0.0);
            for (k, with) in [false, true].iter().enumerate() {
                let mut obj = String::new();
                for v in &m.verts {
                    let mut q = v.pos;
                    let dd = v.corr[3].round() as i32;
                    if *with && dd >= 0 {
                        q = add3(q, mul3([v.corr[0], v.corr[1], v.corr[2]], act[dd as usize]));
                    }
                    let dq: Vec<M4> = (0..BONES).map(|b| dual_quat(&mul(&pose[b], &m.bind_inv[b]))).collect();
                    let w = dq_skin(&dq, v, q);
                    let n = sub(dq_skin(&dq, v, add3(q, mul3(v.nor, 0.01))), w);
                    obj += &format!("v {} {} {} {} {} {}\nvn {} {} {}\n", w[0], w[1], w[2], v.col[0].sqrt(), v.col[1].sqrt(), v.col[2].sqrt(), n[0], n[1], n[2]);
                }
                for t in m.indices.chunks(3) {
                    obj += &format!("f {0}//{0} {1}//{1} {2}//{2}\n", t[0] + 1, t[1] + 1, t[2] + 1);
                }
                std::fs::write(format!("{dir}/posed{k}.obj"), obj).unwrap();
            }
        }
    }

    #[test]
    fn blows_are_aimed_by_inverse_kinematics() {
        // (the arm's IK puts the fist where it's asked, the elbow bending the right way)
        for &(x, y) in &[(0.5f32, 0.0f32), (0.35, 0.2), (0.4, -0.3), (0.2, 0.1)] {
            let (sh, el) = arm_ik(x, y);
            assert!(el >= 0.0 && el < PI);
            let fx = UPPER_ARM * sh.sin() + FOREARM * (sh + el).sin();
            let fy = -UPPER_ARM * sh.cos() - FOREARM * (sh + el).cos();
            assert!((fx - x).abs() < 1e-3 && (fy - y).abs() < 1e-3, "({x}, {y}) → ({fx}, {fy})");
        }
        // a punch at full stretch reaches the head of the one it's at, standing or crouched; a
        // kick their body
        let fist = |p: &Pose, spot: &Spot| world(&world_bones(spot, p, 0.0, 1.0)[B_FORE[1]], [0.0, -FOREARM, 0.0]);
        let me = Spot::lane(0, -0.45);
        let them = Spot::lane(1, 0.45);
        for crouch in [0.0f32, 0.35] {
            let mut foe = STANCE;
            foe[CROUCH] = crouch;
            let head = world(&world_bones(&them, &foe, 0.0, 1.0)[B_HEAD], [0.0, 0.0, 0.0]);
            let target = [head[0] - 0.11, head[1], head[2]];
            let mut p = pose_of("punch");
            aim_at(&mut p, &me, 0.0, 1.0, Aim::Punch, target, 1.0);
            let f = fist(&p, &me);
            assert!(len3(sub(f, [target[0], target[1], f[2]])) < 0.03, "crouched {crouch}: the fist at {f:?}, the target {target:?}");
        }
        let foe_body = world(&world_bones(&them, &STANCE, 0.0, 1.0)[B_TORSO], [0.0, 0.22, 0.0]);
        let mut p = pose_of("kick");
        aim_at(&mut p, &me, 0.0, 1.0, Aim::Kick, [foe_body[0] - 0.13, foe_body[1], foe_body[2]], 1.0);
        let b = world_bones(&me, &p, 0.0, 1.0);
        // (the ankle, a foot's length short of the target)
        let ankle = world(&b[B_FOOT[1]], [0.0; 3]);
        let want = [foe_body[0] - 0.13 - 0.12, foe_body[1]];
        assert!((ankle[0] - want[0]).abs() < 0.03 && (ankle[1] - want[1]).abs() < 0.03, "the ankle at {ankle:?}, wanted {want:?}");
        // (halfway into the blow, halfway there)
        let mut half = pose_of("punch");
        let before = half[SHR];
        aim_at(&mut half, &me, 0.0, 1.0, Aim::Punch, [0.3, 1.9, 0.0], 0.5);
        let mut full = pose_of("punch");
        aim_at(&mut full, &me, 0.0, 1.0, Aim::Punch, [0.3, 1.9, 0.0], 1.0);
        let (lo, hi) = (before.min(full[SHR]), before.max(full[SHR]));
        assert!(half[SHR] > lo && half[SHR] < hi, "{} between {before} and {}", half[SHR], full[SHR]);
    }

    #[test]
    fn people_move_a_little_their_own_way() {
        let (a, b) = (name_hash("Ann"), name_hash("Bo"));
        let at = |seed: u32, t: f32| {
            let mut p = STANCE;
            humanize(&mut p, seed, t);
            p
        };
        // (small: a few degrees; never the same twice, smoothly; each person their own)
        for i in 0..200 {
            let t = i as f32 * 0.05;
            let p = at(a, t);
            for j in [SHL, SHR, ELL, ELR, LEAN, TWIST, CROUCH] {
                assert!((p[j] - STANCE[j]).abs() < 0.25, "joint {j}: {}", p[j] - STANCE[j]);
            }
            let next = at(a, t + 1.0 / 60.0);
            assert!((next[SHL] - p[SHL]).abs() < 0.02, "smooth");
        }
        assert_ne!(at(a, 1.0), at(a, 2.0));
        assert_ne!(at(a, 1.0), at(b, 1.0));
        assert_eq!(at(a, 1.5), at(a, 1.5));
        // (a fall is left alone: the rag doll's)
        let mut f = STANCE;
        f[FALL] = -1.0;
        let fallen = f;
        humanize(&mut f, a, 1.0);
        assert_eq!(f, fallen);
        // (and the feet stay planted: the footwork's IK comes after)
        for i in 0..20 {
            let mut p = at(a, i as f32 * 0.37);
            footwork(&mut p, 0.0, 0.0, 0.0);
            let bones = rig_bones(&p, 0.0, 1.0);
            for k in 0..2 {
                let ankle = world(&bones[B_FOOT[k]], [0.0; 3]);
                assert!((ankle[1] - ANKLE_UP).abs() < 0.01, "ankle {k} at {}", ankle[1]);
            }
        }
    }

    #[test]
    fn a_ponytail_hangs_from_the_back_of_the_skull() {
        with_makehuman();
        let mut look = look_for("Ann", 0);
        (look.robot, look.agent, look.hair_style) = (false, false, 2);
        let m = human_mesh(&look);
        let bind = bind_pose_of(&look);
        let fit = m.fit.unwrap();
        let mut c = cloth_for(&look);
        c.fit_head(fit.head);
        let tail = c.strands.iter().find(|s| s.bone == B_HEAD).unwrap();
        let root = world(&bind[B_HEAD], tail.rest[0]);
        // (the skull's back, where it's widest: the root is at it or just behind it, not inside
        // the head, nowhere near the face)
        let inv = invert(&bind[B_HEAD]);
        let back = m.verts.iter().filter(|v| v.bones[0] as usize == B_HEAD && v.col[3].floor() == M_SKIN).map(|v| world(&inv, v.pos)).filter(|q| q[1] > 0.0 && q[2].abs() < 0.03).map(|q| q[0]).fold(9f32, f32::min);
        let r = world(&inv, root);
        assert!(r[0] < back + 0.02 && r[0] > back - 0.06, "the root at {r:?}, the skull's back at {back}");
    }

    #[test]
    fn long_hair_hangs_behind_the_face() {
        let mut look = look_for("Ann", 0);
        (look.robot, look.agent) = (false, false);
        for style in [2u8, 6] {
            look.hair_style = style;
            let c = cloth_for(&look);
            for s in c.strands.iter().filter(|s| s.bone == B_HEAD) {
                // (each strand's root behind the eyes' plane, each falling back or down, not forward)
                assert!(s.rest[0][0] < 0.05, "style {style}: a root at {:?}", s.rest[0]);
                let fall = sub(*s.rest.last().unwrap(), s.rest[0]);
                assert!(fall[0] < 0.02, "style {style}: falling forward {fall:?}");
            }
        }
    }

    #[test]
    fn facial_hair_leaves_the_mouth_clear() {
        with_makehuman();
        let mh = MH_BODY.with(|b| b.borrow().clone()).unwrap();
        for name in ["Ann Lee", "Mia Chen", "Priya Nair", "Omar Haddad", "Ken Ito"] {
            for facial in 1..=4u8 {
                let mut look = look_for(name, 0);
                (look.robot, look.agent, look.elite, look.facial) = (false, false, false, facial);
                let m = human_mesh(&look);
                let inv = invert(&bind_pose_of(&look)[B_HEAD]);
                let lips: Vec<V3> = (0..mh.n_body.min(m.verts.len())).filter(|&i| mh.marks[i] & 1 != 0).map(|i| world(&inv, m.verts[i].pos)).collect();
                let (top, bot) = (lips.iter().map(|q| q[1]).fold(f32::MIN, f32::max), lips.iter().map(|q| q[1]).fold(f32::MAX, f32::min));
                let front = lips.iter().map(|q| q[0]).fold(f32::MIN, f32::max);
                let corner = mh_skin(&mh, &look, &bind_pose_of(&look)).5.expect("the mouth's corners baked");
                assert!(corner > 0.016 && corner < 0.035, "{name}: the mouth's corners found ({corner})");
                // (where each hair grows from: the shells' layer at the skin; the layers out from it
                // may overhang the lips, as a moustache does)
                let shells: Vec<V3> = m.verts.iter().filter(|v| v.hair[3] < -0.5 && v.hair[1] == 0.0).map(|v| world(&inv, v.pos)).collect();
                if facial == 1 {
                    assert!(shells.is_empty(), "{name}: stubble is a texture, no geometry");
                    assert!(m.verts.iter().any(|v| v.hair[0] > 0.3), "{name}: stubble on the skin");
                    continue;
                }
                assert!(shells.len() > 50, "{name} style {facial}: a beard to speak of ({})", shells.len());
                // (nothing over the lips: inside their outline, an oval from corner to corner and
                // from the top lip to the bottom, in front of the mouth)
                let mid = (top + bot) * 0.5;
                let over = shells
                    .iter()
                    .filter(|q| {
                        let e = [(q[1] - mid) / ((top - bot) * 0.5), q[2] / corner];
                        e[0] * e[0] + e[1] * e[1] < 0.95 && q[0] > front - 0.02
                    })
                    .count();
                assert_eq!(over, 0, "{name} style {facial}: {over} hairs over the mouth");
            }
        }
    }

    #[test]
    fn long_hair_never_hangs_over_the_eyes() {
        with_makehuman();
        for name in ["Ann", "Mia Chen", "Priya Nair", "Omar Haddad", "Ken Ito", "Lena Fischer"] {
            let mut look = look_for(name, 0);
            (look.robot, look.agent, look.elite, look.hair_style, look.headwear, look.facial) = (false, false, false, 6, 0, 0);
            let m = human_mesh(&look);
            let inv = invert(&bind_pose_of(&look)[B_HEAD]);
            // (in the head's frame: in front of the face, from the chin up to the tops of the eyes,
            // between their outer corners; a fringe down to the brows is hair, not in the eyes)
            let over: Vec<V3> = m
                .verts
                .iter()
                .filter(|v| v.col[3].floor() as i32 == M_HAIR as i32)
                .map(|v| world(&inv, v.pos))
                .filter(|q| q[0] > 0.055 && q[1] > -0.07 && q[1] < 0.035 && q[2].abs() < 0.055)
                .collect();
            assert!(over.is_empty(), "{name}: {} hair vertices over the face, e.g. {:?}", over.len(), over.first());
        }
    }

    #[test]
    fn long_hair_falls_off_the_face_with_the_head_thrown_back() {
        // (the head thrown back, face up: no lock of long hair lies over the face)
        let mut look = look_for("Ann", 0);
        (look.robot, look.agent, look.elite, look.hair_style) = (false, false, false, 6);
        let mut c = cloth_for(&look);
        let mut p = STANCE;
        p[NOD] = 1.0;
        p[LEAN] = -0.6;
        let spot = Spot::lane(0, 0.0);
        let bones = world_bones(&spot, &p, 0.0, look.height);
        for _ in 0..240 {
            c.step(&bones, &look, 1.0 / 60.0);
        }
        let inv = invert(&bones[B_HEAD]);
        for s in c.strands.iter().filter(|s| s.bone == B_HEAD) {
            for (i, q) in s.pts.iter().map(|w| world(&inv, *w)).enumerate() {
                // (in front of the face, across it: in the head's frame forward of the eyes, between
                // the chin and the brow, between the cheeks)
                let over = q[0] > 0.06 && q[1] > -0.09 && q[1] < 0.06 && q[2].abs() < 0.06;
                assert!(!over, "a lock's point {i} over the face at {q:?}");
            }
        }
    }

    #[test]
    fn each_collaborator_moves_their_own_way() {
        // (every style moves them, each its own way, small enough to stay in the fight)
        let mut seen: Vec<Vec<f32>> = Vec::new();
        for style in 0..MOVES {
            let mut track = Vec::new();
            for i in 0..120 {
                let (mut x, mut z, mut p) = (0.0f32, 0.0f32, STANCE);
                between_blows(style, 1.0, 1.0, i as f32 * 0.05, 1.0, 1.0, &mut x, &mut z, &mut p);
                assert!(x.abs() < 0.4 && z.abs() < 0.45, "style {style}: off by {x}, {z}");
                assert!(p.iter().zip(&STANCE).all(|(a, b)| (a - b).abs() < 1.0), "style {style}");
                track.extend([x, z, p[CROUCH], p[Y], p[LEAN], p[TWIST], p[SHR]]);
            }
            for other in &seen {
                let d: f32 = other.iter().zip(&track).map(|(a, b)| (a - b).abs()).sum();
                assert!(d > 1.0, "style {style} moves like another");
            }
            seen.push(track);
            // (not free (striking, hit): not moved)
            let (mut x, mut z, mut p) = (0.0f32, 0.0f32, STANCE);
            between_blows(style, 1.0, 1.0, 1.3, 0.0, 1.0, &mut x, &mut z, &mut p);
            assert!((x, z, p) == (0.0, 0.0, STANCE));
            // (the walk in: from the corner to the mark, on the line at both ends)
            let mut p = STANCE;
            let (k0, z0) = walk_in(style, 0.0, 1.0, &mut p);
            let mut p = STANCE;
            let (k1, z1) = walk_in(style, 1.0, 1.0, &mut p);
            assert!(k0.abs() < 1e-4 && (k1 - 1.0).abs() < 1e-4 && z0.abs() < 1e-4 && z1.abs() < 1e-4, "style {style}");
        }
        let used: std::collections::HashSet<u8> = (0..60).map(|i| look_for(&format!("dev{i}"), 0).moves).collect();
        assert_eq!(used.len(), MOVES as usize);
    }

    #[test]
    fn heads_look_where_they_watch() {
        let me = Spot::lane(0, -0.5);
        let eyes_dir = |p: &Pose| {
            let b = world_bones(&me, p, 0.0, 1.0);
            let e = world(&b[B_HEAD], [0.083, 0.01, 0.0]);
            (e, norm(sub(world(&b[B_HEAD], [1.083, 0.01, 0.0]), e)))
        };
        // (ahead, to each side, up and down: the face turns to it)
        for target in [[1.5f32, 1.85, 0.0], [0.5, 1.8, 0.6], [0.4, 1.9, -0.7], [1.2, 2.6, 0.1], [1.0, 1.2, 0.0]] {
            let mut p = STANCE;
            head_look(&mut p, &me, 0.0, 1.0, target, 1.0);
            let (e, d) = eyes_dir(&p);
            let want = norm(sub(target, e));
            assert!(dot3(d, want) > 0.97, "{target:?}: looking {d:?}, wanted {want:?}");
        }
        // (behind them: as far as a neck turns, no further)
        let mut p = STANCE;
        head_look(&mut p, &me, 0.0, 1.0, [-2.0, 1.8, 0.3], 1.0);
        assert!(p[TURN].abs() <= 1.15 + 1e-4);
        // (a fall: left alone)
        let mut f = STANCE;
        f[FALL] = -1.0;
        head_look(&mut f, &me, 0.0, 1.0, [0.5, 1.8, 0.6], 1.0);
        assert_eq!((f[TURN], f[NOD]), (0.0, 0.0));
        // (straight, the head's where it always was)
        let (a, b) = (rig_bones(&STANCE, 0.0, 1.0)[B_HEAD], tr(&rig_bones(&STANCE, 0.0, 1.0)[B_TORSO], 0.03, 0.84, 0.0));
        assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-5));
    }

    #[test]
    fn world_is_still_far_and_the_same_each_frame() {
        // each room's world: there is one, it's the same at another time and crowd, nothing in it
        // is a floor or small and near the stage, and the frame keeps the rest
        for r in 0..ROOMS.len() {
            let world = |t: f32, cheer: f32| {
                let mut s = Scene { bake_world: true, ..Default::default() };
                let mark: [usize; MESHES] = std::array::from_fn(|m| s.buckets[OPAQUE][m].len());
                room(&mut s, r, t, cheer);
                let all: usize = s.buckets[OPAQUE].iter().map(|b| b.len()).sum();
                s.split_world(mark, r, t, cheer);
                let kept: usize = s.buckets[OPAQUE].iter().map(|b| b.len()).sum();
                assert_eq!(kept + s.world.len(), all, "{}", ROOMS[r]);
                (s.world.iter().map(|p| p.m).collect::<Vec<_>>(), s.world_key, s.world)
            };
            let (a, ka, parts) = world(3.0, 0.0);
            let (b, kb, _) = world(11.5, 0.8);
            assert!(!a.is_empty(), "{}: nothing baked", ROOMS[r]);
            assert_eq!(a, b, "{}: the world moved", ROOMS[r]);
            assert_eq!(ka, kb);
            for p in &parts {
                assert!(p.p[1] != FLOOR, "{}: a floor baked", ROOMS[r]);
                let size = (0..3).map(|c| (p.m[c * 4].powi(2) + p.m[c * 4 + 1].powi(2) + p.m[c * 4 + 2].powi(2)).sqrt()).fold(0f32, f32::max);
                assert!(p.m[12].hypot(p.m[14]) > WORLD_NEAR || size > WORLD_NEAR, "{}: a near part baked", ROOMS[r]);
            }
            eprintln!("{}: {} parts baked", ROOMS[r], parts.len());
        }
    }

    #[test]
    fn room_brightness_probe() {
        if std::env::var("ROOMS_PROBE").is_err() { return; }
        for r in 0..ROOMS.len() {
            let mut sc_ = Scene::default();
            room(&mut sc_, r, 1.0, 0.0);
            let e = sc_.env;
            let lum = |c: [f32; 4]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            let lights: f32 = e.light_cols.iter().map(|c| lum(*c) * c[3]).sum();
            eprintln!("{} sky {:.3} ground {:.3} key {:.3} lights {:.3}", ROOMS[r], lum(e.sky), lum(e.ground), lum(e.key), lights);
        }
    }

    #[test]
    fn arms_go_up_in_an_arc() {
        let to = victory(1, 0.0, 1.0, false, 0.0);
        let (a, b) = (arms_up(&STANCE, &to, 0.0), arms_up(&STANCE, &to, 1.0));
        for j in 0..STANCE.len() {
            assert!((a[j] - STANCE[j]).abs() < 1e-5 && (b[j] - to[j]).abs() < 1e-5, "joint {j}");
        }
        // (the shoulder leads; the elbow bends on the way, more than at either end; a touch past
        // at the top; no jumps)
        let mid = arms_up(&STANCE, &to, 0.5);
        assert!(mid[ELR] > STANCE[ELR].max(to[ELR]) - 0.3 && mid[ELR] > to[ELR] + 0.4, "{} {}", mid[ELR], to[ELR]);
        let top = (0..=100).map(|i| arms_up(&STANCE, &to, i as f32 / 100.0)[SHR]).fold(0f32, f32::max);
        assert!(top > to[SHR] + 0.03 && top < to[SHR] + 0.15);
        for i in 0..100 {
            let (p, q) = (arms_up(&STANCE, &to, i as f32 / 100.0), arms_up(&STANCE, &to, (i + 1) as f32 / 100.0));
            assert!((p[SHR] - q[SHR]).abs() < 0.08 && (p[ELR] - q[ELR]).abs() < 0.08, "step {i}");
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
            let mut pose = [0.0; 22];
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
        // (human kinetics: a deep crouch/lunge rolls the back foot onto its toes and lifts the
        // ankle/shin up instead of bending the ankle past human anatomical limits)
        let mut lunge = STANCE;
        lunge[CROUCH] = 0.65;
        lunge[HIPL] = -0.35;
        lunge[KNL] = -1.15;
        human_kinetics(&mut lunge, 0.0);
        let (_, fy) = ankle_at(lunge[HIPL], lunge[KNL]);
        let hip = hip_height(&lunge, 0.0);
        assert!(hip + fy > ANKLE_UP + 0.03, "expected back ankle to lift onto toes, got {:.3}", hip + fy);
        let b = rig_bones(&lunge, 0.0, 1.0);
        // Foot forward axis tilts downward (standing on toes, y < -0.1) rather than flat with broken ankle
        assert!(b[B_FOOT[0]][1] < -0.1, "expected foot on toes (y < -0.1), got {:.3}", b[B_FOOT[0]][1]);
    }

    #[test]
    fn the_body_follows_its_bones() {
        // a vertex on the shin, skinned by a bent knee, moves with the shin
        let look = look_for("Mia Chen", 0);
        let m = human_mesh(&look);
        let shin = B_SHIN[0];
        let v = m.verts.iter().find(|v| v.bones[0] as usize == shin && v.weights[0] > 0.99).unwrap();
        let mut pose = [0.0; 22];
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
        // standing, hit, punching, ducking: both feet stay grounded (flat, or rolled onto the toes
        // when human_kinetics lifts the heel to respect anatomical ankle dorsiflexion limits)
        for name in ["", "hit", "punch", "block", "win", "charge", "duck"] {
            let mut p = pose_of(name);
            footwork(&mut p, 0.0, 0.0, 0.3);
            let hip = hip_height(&p, 0.3);
            let b = rig_bones(&p, 0.3, 1.0);
            for (i, (h, k)) in [(HIPL, KNL), (HIPR, KNR)].into_iter().enumerate() {
                let (_, y) = ankle_at(p[h], p[k]);
                let sole_heel = world(&b[B_FOOT[i]], [0.0, -ANKLE_UP, 0.0])[1];
                let sole_ball = world(&b[B_FOOT[i]], [0.135, -ANKLE_UP, 0.0])[1];
                let contact = sole_heel.min(sole_ball);
                assert!(contact.abs() < 0.025, "{name} foot {i}: contact {contact:.3} (heel {sole_heel:.3}, ball {sole_ball:.3})");
                assert!(hip + y >= ANKLE_UP - 0.006, "{name} foot {i}: ankle sank {:.3}", hip + y - ANKLE_UP);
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
    fn the_camera_is_cinematic_but_yours_to_turn() {
        let mut g = Game::new();
        g.add_commit(0.0, "ann", &[("a.rs", 0)]);
        g.add_commit(9e5, "bob", &[("a.rs", 1)]);
        g.add_commit(9e5 + 10.0, "ann", &[("a.rs", 1)]);
        assert!(g.start("ann", "bob"));
        let eye = |g: &mut Game| {
            g.advance(1.0 / 30.0);
            g.build(1.5);
            g.scene.eye
        };
        // (the shots move it about on their own)
        let mut eyes = Vec::new();
        for i in 0..240 {
            let e = eye(&mut g);
            if i % 30 == 0 {
                eyes.push(e);
            }
        }
        assert!(eyes.windows(2).any(|w| len3(sub(w[0], w[1])) > 0.05), "the camera never moved: {eyes:?}");
        // (a drag turns it at once, and while it's being turned the shots stay out of it)
        let before = g.yaw;
        g.orbit(-120.0);
        assert!((g.yaw - before).abs() > 0.5);
        let held = g.yaw;
        for _ in 0..30 {
            eye(&mut g);
        }
        assert!((g.yaw - held).abs() < 1e-4, "it was turned back while being held");
        // (a few seconds after, it eases back to its shots)
        for _ in 0..300 {
            eye(&mut g);
        }
        assert!(g.yaw.abs() < held.abs() * 0.5, "{} of {held}", g.yaw);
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
        // (ann, standing her ground, walks less: only her own moving about, between blows)
        let most = hips.iter().cloned().fold(0f32, f32::max);
        assert!(g.walk[0].2 < most, "{} vs {most}", g.walk[0].2);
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
        for f in [|l: &Look| l.outfit as u32, |l: &Look| l.headwear as u32, |l: &Look| l.hair_style as u32, |l: &Look| l.facial as u32] {
            let mut seen = std::collections::BTreeSet::new();
            for l in &looks {
                seen.insert(f(l));
            }
            assert!(seen.len() >= 4, "{seen:?}");
        }
        assert!(looks.iter().any(|l| l.glasses) && looks.iter().any(|l| !l.glasses));
        assert!(looks.iter().any(|l| l.bulk > 1.15) && looks.iter().any(|l| l.bulk < 0.95));
        // (the player's colour always shows: gloves or headwear; and the hands are gloves or bare)
        assert!(looks.iter().all(|l| matches!(l.hands, 0 | 2)));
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

    #[test]
    fn git_history_assigns_distinct_fighting_styles() {
        let mut h = History::default();
        // Rapid-fire surgical fix bursts -> Boxer
        for i in 0..8 {
            h.add_full(1000.0 + i as f64 * 120.0, "boxer_dev", "fix typo in parser", false, &[("a.rs", 1)]);
        }
        // Rebased feature additions -> Taekwondo
        for i in 0..8 {
            h.add_full(10_000.0 + i as f64 * 5000.0, "tkd_dev", "add new module", true, &[("n1.rs", 0), ("n2.rs", 0)]);
        }
        // Massive multi-file refactors -> Brawler
        let big: Vec<(&str, u8)> = vec![("f1", 1), ("f2", 1), ("f3", 1), ("f4", 1), ("f5", 1), ("f6", 1), ("f7", 1), ("f8", 1), ("f9", 1), ("f10", 1), ("f11", 1), ("f12", 1)];
        for i in 0..8 {
            h.add_full(20_000.0 + i as f64 * 8000.0, "brawler_dev", "refactor core engine", false, &big);
        }
        // Heavy code deletions -> Judo
        for i in 0..8 {
            h.add_full(30_000.0 + i as f64 * 8000.0, "judo_dev", "remove deprecated code", false, &[("d1", 2), ("d2", 2), ("d3", 2)]);
        }
        assert_eq!(h.style_of(h.author_index("boxer_dev").unwrap()), FightStyle::Boxer);
        assert_eq!(h.style_of(h.author_index("tkd_dev").unwrap()), FightStyle::Taekwondo);
        assert_eq!(h.style_of(h.author_index("brawler_dev").unwrap()), FightStyle::Brawler);
        assert_eq!(h.style_of(h.author_index("judo_dev").unwrap()), FightStyle::Judo);
    }

    #[test]
    fn advanced_techniques_spin_trip_and_wall_throw_build_cleanly() {
        let mut g = Game::new();
        g.add_commit_full(0.0, "alice", "init", false, &[("a.rs", 0), ("b.rs", 0), ("c.rs", 0), ("d.rs", 0), ("e.rs", 0), ("f.rs", 0), ("g.rs", 0), ("h.rs", 0)]);
        g.add_commit_full(5e5, "bob", "kick", false, &[("a.rs", 1), ("b.rs", 1), ("c.rs", 1)]);
        g.add_commit_full(10e5, "alice", "sweep", false, &[("a.rs", 2), ("b.rs", 2)]);
        g.add_commit_full(15e5, "bob", "big special", false, &[("c.rs", 1), ("d.rs", 1), ("e.rs", 1), ("f.rs", 1), ("g.rs", 1), ("h.rs", 1), ("a.rs", 1), ("b.rs", 1)]);
        assert!(g.start("alice", "bob"));
        g.set_done(true);
        for s in 0..6u8 {
            g.looks[0].style = FightStyle::from_u8(s);
            g.looks[1].style = FightStyle::from_u8((s + 1) % 6);
            g.room = (s as usize) % ROOMS.len();
            g.seek(0);
            for _ in 0..120 {
                g.advance(0.05);
                g.build(16.0 / 9.0);
                assert!(g.scene.parts.iter().all(|p| p.m.iter().all(|v| v.is_finite())));
            }
        }
    }

    #[test]
    fn squash_throws_hit_the_wall_the_floor_or_the_camera() {
        let mut g = Game::new();
        let files: Vec<String> = (0..40).map(|i| format!("f{i}.rs")).collect();
        let all: Vec<(&str, u8)> = files.iter().map(|f| (f.as_str(), 0)).collect();
        g.add_commit_full(0.0, "alice", "init", false, &all);
        g.add_commit_full(1e5, "bob", "init", false, &files.iter().skip(20).map(|f| (f.as_str(), 0)).collect::<Vec<_>>());
        for k in 0..160 {
            let who = if k % 2 == 0 { "bob" } else { "alice" };
            let n = 2 + (k * 7) % 5;
            let touched: Vec<(&str, u8)> = (0..n).map(|j| (files[(k * 3 + j) % 40].as_str(), 1)).collect();
            g.add_commit_full(2e5 + k as f64 * 3e4, who, "change", false, &touched);
        }
        assert!(g.start("alice", "bob"));
        g.set_done(true);
        g.looks[0].style = FightStyle::Brawler;
        g.looks[1].style = FightStyle::Brawler;
        let moves = g.fight.as_ref().unwrap().moves.clone();
        let tosses: Vec<(usize, Toss)> = moves.iter().enumerate().filter_map(|(i, m)| g.toss(m).map(|t| (i, t))).collect();
        for want in [Toss::Wall, Toss::Ground, Toss::Camera] {
            assert!(tosses.iter().any(|&(_, t)| t == want), "no {want:?} throw in {} throws", tosses.len());
        }
        // (each builds cleanly, all the way through)
        for &(i, _) in &tosses {
            g.seek(i);
            for _ in 0..50 {
                g.advance(0.05);
                g.build(16.0 / 9.0);
                assert!(g.scene.parts.iter().all(|p| p.m.iter().all(|v| v.is_finite())));
            }
        }
        // (into the camera: the lens cracks as it lands, and stays cracked till the next round)
        let (ci, _) = *tosses.iter().find(|&&(_, t)| t == Toss::Camera).unwrap();
        g.seek(ci);
        assert!(g.lens_crack().is_none(), "cracked before the throw lands");
        g.playing = true;
        for _ in 0..30 {
            g.advance(0.05);
        }
        let cracked = |g: &mut Game| {
            g.build(16.0 / 9.0);
            g.scene.lens[3] > 0.0
        };
        assert!(g.lens_crack().is_some());
        assert!(cracked(&mut g), "no cracks on the lens");
        // (as it lands, the one thrown is right in front of the lens, in the picture)
        g.seek(ci);
        let m = &moves[ci];
        let hit = m.kind.impact().unwrap() * m.kind.dur();
        for _ in 0..4 {
            g.build(16.0 / 9.0);
        }
        g.clock = hit + 0.05;
        for _ in 0..3 {
            g.build(16.0 / 9.0);
        }
        let e = g.scene.eye;
        let near = g.scene.skins.iter().map(|(_, p)| ((p.m[12] - e[0]).powi(2) + (p.m[14] - e[2]).powi(2)).sqrt()).fold(f32::MAX, f32::min);
        eprintln!("thrown one, as they hit the lens: {near:.2} m from it (along the floor)");
        assert!(near < 1.6, "the one thrown is {near} m from the camera");
        if let Some(next) = (ci + 1..moves.len()).find(|&j| moves[j].kind != Kind::Round) {
            if moves[ci + 1..=next].iter().all(|m| m.kind != Kind::Round) {
                g.seek(next);
                assert!(g.lens_crack().is_some(), "the crack went before the round's over");
            }
        }
        // (replaying a best moment: cracked by a throw in it, whole again after it, and not by one
        // before it)
        g.replay = Some((ci.saturating_sub(1), ci));
        g.seek_at(ci, 10.0);
        assert!(g.lens_crack().is_some());
        if ci + 1 < moves.len() {
            g.seek(ci + 1);
            assert!(g.lens_crack().is_none(), "the crack outlasted the replay");
            g.replay = Some((ci + 1, ci + 1));
            assert!(g.lens_crack().is_none(), "cracked by a throw before the replay");
        }
        g.replay = None;
        if let Some(r) = (ci + 1..moves.len()).find(|&j| moves[j].kind == Kind::Round) {
            g.seek(r);
            assert!(g.lens_crack().is_none());
            assert!(!cracked(&mut g), "the lens is still cracked in the next round");
        }
    }

    #[test]
    fn best_moments_are_busy_runs_in_one_round() {
        let mut g = Game::new();
        let files: Vec<String> = (0..40).map(|i| format!("f{i}.rs")).collect();
        let all: Vec<(&str, u8)> = files.iter().map(|f| (f.as_str(), 0)).collect();
        g.add_commit_full(0.0, "alice", "init", false, &all);
        g.add_commit_full(1e5, "bob", "init", false, &files.iter().skip(20).map(|f| (f.as_str(), 0)).collect::<Vec<_>>());
        for k in 0..120 {
            let who = if k % 3 == 0 { "alice" } else { "bob" };
            let touched: Vec<(&str, u8)> = (0..2 + (k * 5) % 6).map(|j| (files[(k * 3 + j) % 40].as_str(), 1)).collect();
            g.add_commit_full(2e5 + k as f64 * 3e4, who, "change", false, &touched);
        }
        assert!(g.start("alice", "bob"));
        g.set_done(true);
        let json = g.highlights(3);
        let moves = &g.fight.as_ref().unwrap().moves;
        let num = |s: &str, k: &str| -> Vec<usize> { s.match_indices(&format!("\"{k}\":")).map(|(p, _)| s[p + k.len() + 3..].split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()).collect() };
        let (from, to) = (num(&json, "from"), num(&json, "to"));
        eprintln!("{json}");
        assert!(!from.is_empty() && from.len() <= 3);
        for (k, (&a, &b)) in from.iter().zip(&to).enumerate() {
            assert!(b >= a + 2 && b - a < 7, "{a}..{b}");
            assert!(moves[a..=b].iter().all(|m| !matches!(m.kind, Kind::Round | Kind::Final)), "a highlight crosses a round");
            if k > 0 {
                assert!(a > to[k - 1] + 2, "highlights overlap, touch or are out of order");
            }
        }
        // (not all the same: each leads with something different, as far as the fight allows)
        let leads: Vec<&str> = json.split("\"tags\":[").skip(1).map(|t| t.split(['"', ']']).nth(1).unwrap_or("")).collect();
        if leads.len() == 3 {
            assert!(leads[0] != leads[1] || leads[1] != leads[2], "every highlight is {:?}", leads[0]);
        }
    }

    #[test]
    fn no_outfit_is_missing_back_of_head_or_neck() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../www/fighter-body.bin");
        let bytes = std::fs::read(path).expect("fighter-body.bin");
        set_human_base(&bytes).expect("load mh");
        for outfit in [0u8, 1, 2, 3, 4, 5] {
            let mut l = look_for("hoodie_probe", 0);
            l.outfit = outfit;
            l.headwear = 3;
            l.facial = 2;
            l.hair_style = 1;
            let m = human_mesh(&l);
            // Count skin triangles (M_SKIN == 1.0) in the back-of-head & neck region
            let head_y = world(&bind_pose()[B_HEAD], [0.0; 3])[1];
            let mut slices = [0usize; 6];
            let mut min_x = [9.0f32; 6];
            for t in m.indices.chunks(3) {
                let v0 = &m.verts[t[0] as usize];
                if (v0.col[3].round() - M_SKIN).abs() > 0.1 {
                    continue;
                }
                let cy = (v0.pos[1] + m.verts[t[1] as usize].pos[1] + m.verts[t[2] as usize].pos[1]) / 3.0;
                let cx = (v0.pos[0] + m.verts[t[1] as usize].pos[0] + m.verts[t[2] as usize].pos[0]) / 3.0;
                // 6 horizontal bands from neck base (head_y - 0.20) to crown (head_y + 0.10)
                let idx = ((cy - (head_y - 0.20)) / 0.05).floor() as isize;
                if (0..6).contains(&idx) && cx < 0.02 {
                    slices[idx as usize] += 1;
                    min_x[idx as usize] = min_x[idx as usize].min(cx);
                }
            }
            eprintln!("outfit {outfit}: head_y={head_y:.3} back_tris={slices:?} min_x={min_x:?}");
            // Every band from neck up to crown must have back-facing skin geometry (no missing head/neck!)
            for b in 1..6 {
                assert!(slices[b] >= 10, "outfit {outfit} missing back of head/neck in band {b}: {slices:?}");
            }
        }
    }
}

