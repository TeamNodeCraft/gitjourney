//! A Gource-style picture of a repository's history: directories as a radial tree, files as dots
//! around their directory, coloured by extension, and authors flying to the files they touch,
//! with a beam for each touch.
//!
//! Plain Rust with no GPU code: the renderer (the `viz` crate, wgpu) only draws the `Instance`s
//! that `Sim::draw` writes, so all of this runs and is tested natively (and under relax).
//!
//! Layout: every directory gets a target position from a radial tree layout (each child takes a
//! share of its parent's angular sector, by the square root of its subtree's live files, at a
//! distance that grows with its size); positions ease toward their targets, so the tree moves
//! smoothly as files arrive and leave. Files sit on a sunflower spiral around their directory.
//! This costs O(dirs + files) per frame, unlike a pairwise force simulation, which is what keeps
//! big trees cheap.

use std::collections::HashMap;

/// What a commit did to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Add,
    Modify,
    Delete,
}

impl Action {
    pub fn from_code(code: u8) -> Action {
        match code {
            0 => Action::Add,
            2 => Action::Delete,
            _ => Action::Modify,
        }
    }
}

/// One thing to draw: a disc (`shape` 0: centre `a`, diameter `width`) or a line (`shape` 1: from
/// `a` to `b`, `width` thick), in world units; the renderer keeps each at least a pixel wide.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Instance {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub width: f32,
    pub shape: f32,
    pub color: [f32; 4],
}

pub const DISC: f32 = 0.0;
pub const LINE: f32 = 1.0;

/// world units between neighbouring files on a directory's spiral
const FILE_SPACING: f32 = 4.8;
/// a folder's node: the dot at its centre where its branch lines meet
const NODE_SIZE: f32 = 2.8;
const FILE_SIZE: f32 = 4.6;
const AUTHOR_SIZE: f32 = 11.0;
/// real seconds an author stays after their last touch, then fades
const AUTHOR_IDLE: f32 = 4.0;
/// sim time never runs more than this many real seconds ahead of the next event: quiet stretches
/// are skipped
const MAX_GAP_REAL: f64 = 1.5;

#[derive(Clone, Copy, Debug)]
struct Event {
    ts: f64,
    author: u32,
    path: u32,
    action: Action,
}

#[derive(Clone, Debug)]
struct Dir {
    parent: u32,
    children: Vec<u32>,
    /// live files, in spiral order
    files: Vec<u32>,
    pos: [f32; 2],
    target: [f32; 2],
    /// live files in this directory's subtree
    weight: u32,
    radius: f32,
    /// angular sector (start, width) its children share
    sector: (f32, f32),
    /// depth (3D mode; 0 in 2D) and its target
    z: f32,
    tz: f32,
    /// 3D: the direction it grew in from its parent: its sub-folders spread on a cone around it
    axis: [f32; 3],
    /// 2D: how far it reaches with its band of sub-folders when crowded (else its radius): its
    /// parent spaces it by this, so neighbouring bands don't run into each other
    reach: f32,
}

#[derive(Clone, Debug)]
struct File {
    dir: u32,
    color: [f32; 3],
    alive: bool,
    /// 1 when touched, easing to 0 (real time)
    flash: f32,
    flash_kind: Action,
    /// 1 while alive; a deleted file fades to 0, then goes
    fade: f32,
    /// where it is: always its folder's place plus `off`, so it moves with its folder
    pos: [f32; 2],
    /// its place on the folder's spiral (eased when its slot changes)
    off: [f32; 2],
    /// depth, and its spot's depth (3D mode: the folder's cluster is a ball)
    z: f32,
    oz: f32,
    placed: bool,
}

#[derive(Clone, Debug)]
struct Actor {
    pos: [f32; 2],
    target: [f32; 2],
    z: f32,
    tz: f32,
    color: [f32; 3],
    /// real seconds since their last touch
    idle: f32,
    seen: bool,
}

#[derive(Clone, Copy, Debug)]
struct Beam {
    author: u32,
    file: u32,
    life: f32,
}

/// The whole history and the picture at the current time.
pub struct Sim {
    events: Vec<Event>,
    /// events applied so far (all with ts <= time)
    cursor: usize,
    /// the playhead (unix seconds)
    time: f64,
    commits: usize,

    paths: Vec<String>,
    path_ids: HashMap<String, u32>,
    author_names: Vec<String>,
    author_ids: HashMap<String, u32>,

    dirs: Vec<Dir>,
    dir_ids: HashMap<String, u32>,
    files: Vec<File>,
    /// path -> its live (or fading) file
    file_of: HashMap<u32, u32>,
    actors: Vec<Actor>,
    beams: Vec<Beam>,
    layout_dirty: bool,

    /// real seconds one day of history takes
    pub seconds_per_day: f64,
    pub playing: bool,
    cam: [f32; 4],
    /// the view's width / height: the layout stretches to fill it
    aspect: f32,
    /// 3D mode: the tree grows in depth, seen by an orbiting perspective camera
    mode3d: bool,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    /// real seconds since the user last turned the view (it turns by itself after a while)
    user_idle: f32,
    /// 3D: the centre and radius the camera keeps in view
    cam3: [f32; 4],
    heals: u32,
    /// 4D mode: the 2D tree in perspective, with its recent past trailing behind it into the
    /// distance (time is the depth)
    mode4d: bool,
    /// 4D: snapshots of the tree at fixed points in history, newest first
    trail: Vec<Snap>,
    /// 4D: real seconds the view has run (for its gentle sway)
    clock: f32,
}

/// 4D: the tree at one moment in history: its files (place and colour) and its branches.
struct Snap {
    at: f64,
    files: Vec<([f32; 2], [f32; 3])>,
    lines: Vec<([f32; 2], [f32; 2])>,
}

/// 4D: how many snapshots trail behind, how many make up the whole history (so each is 1/80th of
/// it apart, at least a day), and at most how many files one keeps (a big tree keeps a sample)
const TRAIL_N: usize = 10;
const TRAIL_PARTS: f64 = 80.0;
const TRAIL_FILES: usize = 6000;

impl Default for Sim {
    fn default() -> Self {
        Sim::new()
    }
}

/// How far a folder's file dots actually reach from its centre, from its (padded) layout radius,
/// `FILE_SPACING * sqrt(files + 0.5) + 3`: its outermost file sits at `FILE_SPACING * sqrt(files - 1)`.
fn dots_extent(radius: f32) -> f32 {
    let files = ((radius - 3.0) / FILE_SPACING).powi(2) - 0.5;
    FILE_SPACING * (files - 1.0).max(0.0).sqrt() + FILE_SIZE * 0.5 + 1.0
}

fn root_dir() -> Dir {
    Dir { parent: 0, children: Vec::new(), files: Vec::new(), pos: [0.0; 2], target: [0.0; 2], weight: 0, radius: 4.0, sector: (0.0, std::f32::consts::TAU), z: 0.0, tz: 0.0, axis: [0.0; 3], reach: 4.0 }
}

fn hash(s: &str) -> u32 {
    // FNV-1a
    let mut h = 0x811c_9dc5u32;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

fn hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = (h.fract() + 1.0).fract() * 6.0;
    let i = h.floor();
    let f = h - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as u32 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

/// A file's colour, by its extension (no extension: by its name).
pub fn file_color(path: &str) -> [f32; 3] {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = match name.rfind('.') {
        Some(i) if i > 0 => &name[i + 1..],
        _ => name,
    };
    let h = hash(&ext.to_ascii_lowercase());
    hsv((h % 360) as f32 / 360.0, 0.55 + (h >> 9 & 3) as f32 * 0.1, 0.95)
}

/// An author's colour in the picture (for anything shown beside it, such as a commit log).
pub fn author_colour(name: &str) -> [f32; 3] {
    author_color(name)
}

fn author_color(name: &str) -> [f32; 3] {
    let h = hash(name);
    hsv((h % 1000) as f32 / 1000.0, 0.45, 1.0)
}

/// the n-th position on a sunflower spiral around (0, 0)
/// (the first sits on the folder's centre, where its branch line ends)
fn spiral(n: usize) -> [f32; 2] {
    let r = FILE_SPACING * (n as f32).sqrt();
    let a = n as f32 * 2.399_963; // the golden angle
    [r * a.cos(), r * a.sin()]
}

fn ease(from: [f32; 2], to: [f32; 2], k: f32) -> [f32; 2] {
    [from[0] + (to[0] - from[0]) * k, from[1] + (to[1] - from[1]) * k]
}

impl Sim {
    pub fn new() -> Sim {
        let mut dir_ids = HashMap::new();
        dir_ids.insert(String::new(), 0);
        Sim {
            events: Vec::new(),
            cursor: 0,
            time: f64::NEG_INFINITY,
            commits: 0,
            paths: Vec::new(),
            path_ids: HashMap::new(),
            author_names: Vec::new(),
            author_ids: HashMap::new(),
            dirs: vec![root_dir()],
            dir_ids,
            files: Vec::new(),
            file_of: HashMap::new(),
            actors: Vec::new(),
            beams: Vec::new(),
            layout_dirty: false,
            seconds_per_day: 1.0,
            playing: true,
            cam: [0.0, 0.0, 60.0, 60.0],
            aspect: 1.6,
            mode3d: false,
            yaw: 0.0,
            pitch: 0.38,
            zoom: 1.0,
            user_idle: 10.0,
            cam3: [0.0, 0.0, 0.0, 60.0],
            mode4d: false,
            trail: Vec::new(),
            clock: 0.0,
            heals: 0,
        }
    }

    // ------------------------------------------------------------ history

    /// Adds a commit: at `ts` (unix seconds), by `author`, changing `changes` (path, action).
    /// Commits should arrive oldest first; an older one is still placed in order, but if the
    /// playhead has passed it, it only shows after a seek.
    pub fn add_commit(&mut self, ts: f64, author: &str, changes: &[(&str, Action)]) {
        let author = match self.author_ids.get(author) {
            Some(&a) => a,
            None => {
                let a = self.author_names.len() as u32;
                self.author_names.push(author.to_string());
                self.author_ids.insert(author.to_string(), a);
                self.actors.push(Actor { pos: [0.0; 2], target: [0.0; 2], z: 0.0, tz: 0.0, color: author_color(author), idle: AUTHOR_IDLE + 10.0, seen: false });
                a
            }
        };
        let ordered = self.events.last().map_or(true, |e| e.ts <= ts);
        for &(path, action) in changes {
            let path = path.trim_matches('/');
            if path.is_empty() {
                continue;
            }
            let p = match self.path_ids.get(path) {
                Some(&p) => p,
                None => {
                    let p = self.paths.len() as u32;
                    self.paths.push(path.to_string());
                    self.path_ids.insert(path.to_string(), p);
                    p
                }
            };
            self.events.push(Event { ts, author, path: p, action });
        }
        if !ordered {
            // (stable: a commit's own events keep their order)
            let applied = self.cursor;
            self.events.sort_by(|a, b| a.ts.total_cmp(&b.ts));
            self.cursor = applied.min(self.events.partition_point(|e| e.ts <= self.time));
        }
        self.commits += 1;
        if self.time == f64::NEG_INFINITY {
            self.time = self.events.first().map_or(ts, |e| e.ts) - 1.0;
        }
    }

    pub fn commit_count(&self) -> usize {
        self.commits
    }
    pub fn start(&self) -> f64 {
        self.events.first().map_or(0.0, |e| e.ts)
    }
    pub fn end(&self) -> f64 {
        self.events.last().map_or(0.0, |e| e.ts)
    }
    pub fn time(&self) -> f64 {
        self.time.max(self.start())
    }
    /// whether the playhead has passed every event added so far
    pub fn at_end(&self) -> bool {
        self.cursor >= self.events.len()
    }
    pub fn live_files(&self) -> usize {
        self.files.iter().filter(|f| f.alive).count()
    }
    pub fn author_name(&self, i: usize) -> &str {
        self.author_names.get(i).map_or("", |s| s.as_str())
    }
    pub fn author_count(&self) -> usize {
        self.author_names.len()
    }

    fn dir_of(&mut self, path: &str) -> u32 {
        if let Some(&d) = self.dir_ids.get(path) {
            return d;
        }
        let (parent_path, _) = path.rsplit_once('/').unwrap_or(("", path));
        let parent = self.dir_of(parent_path);
        let d = self.dirs.len() as u32;
        let (ppos, pz) = (self.dirs[parent as usize].pos, self.dirs[parent as usize].z);
        self.dirs.push(Dir { parent, pos: ppos, target: ppos, z: pz, tz: pz, ..root_dir() });
        self.dirs[parent as usize].children.push(d);
        self.dir_ids.insert(path.to_string(), d);
        d
    }

    fn apply(&mut self, e: Event, instant: bool) {
        let path = self.paths[e.path as usize].clone();
        let file = match e.action {
            Action::Delete => {
                let Some(f) = self.file_of.remove(&e.path) else { return };
                let file = &mut self.files[f as usize];
                file.alive = false;
                file.flash = 1.0;
                file.flash_kind = Action::Delete;
                if instant {
                    file.fade = 0.0;
                }
                let dir = &mut self.dirs[file.dir as usize];
                dir.files.retain(|&x| x != f);
                self.layout_dirty = true;
                f
            }
            Action::Add | Action::Modify => {
                let f = match self.file_of.get(&e.path) {
                    Some(&f) => f,
                    None => {
                        let (dir_path, _) = path.rsplit_once('/').unwrap_or(("", &path));
                        let dir = self.dir_of(dir_path);
                        let f = self.files.len() as u32;
                        let (pos, z) = (self.dirs[dir as usize].pos, self.dirs[dir as usize].z);
                        self.files.push(File { dir, color: file_color(&path), alive: true, flash: 0.0, flash_kind: Action::Add, fade: 1.0, pos, off: [0.0; 2], z, oz: 0.0, placed: false });
                        self.dirs[dir as usize].files.push(f);
                        self.file_of.insert(e.path, f);
                        self.layout_dirty = true;
                        f
                    }
                };
                let file = &mut self.files[f as usize];
                file.flash = 1.0;
                file.flash_kind = e.action;
                f
            }
        };
        let actor = &mut self.actors[e.author as usize];
        actor.idle = 0.0;
        if !actor.seen {
            actor.seen = true;
            actor.pos = self.files[file as usize].pos;
            actor.z = self.files[file as usize].z;
        }
        if !instant {
            self.beams.retain(|b| !(b.author == e.author && b.file == file));
            self.beams.push(Beam { author: e.author, file, life: 1.0 });
        }
    }

    /// Moves the clock forward to `ts`, applying the events on the way as playing would (beams and
    /// all), without rebuilding the picture as `seek` does. The clock may pass the last event
    /// added: it then waits there for the next ones. A `ts` behind the clock does nothing.
    pub fn advance_to(&mut self, ts: f64) {
        if ts <= self.time {
            return;
        }
        while self.cursor < self.events.len() && self.events[self.cursor].ts <= ts {
            let e = self.events[self.cursor];
            self.apply(e, false);
            self.cursor += 1;
        }
        self.time = ts;
    }

    /// Jumps to `ts`: replays the history up to it at once, with everything in place.
    pub fn seek(&mut self, ts: f64) {
        self.seek_now(ts);
        if self.mode4d {
            self.rebuild_trail();
        }
    }

    /// 4D: the trail at once, for the current time: the tree as it was at each of the last few
    /// trail points, replayed one by one, then back to now.
    fn rebuild_trail(&mut self) {
        self.trail.clear();
        if self.events.is_empty() {
            return;
        }
        let now = self.time;
        let step = self.trail_step();
        let newest = (now / step).floor() * step;
        let points: Vec<f64> = (0..TRAIL_N).map(|k| newest - k as f64 * step).filter(|&t| t >= self.start() - step).collect();
        for &t in points.iter().rev() {
            self.seek_now(t);
            let mut snap = self.snapshot();
            snap.at = t;
            self.trail.insert(0, snap);
        }
        self.seek_now(now);
    }

    /// 4D: the history time between snapshots
    fn trail_step(&self) -> f64 {
        ((self.end() - self.start()) / TRAIL_PARTS).max(86400.0)
    }

    fn seek_now(&mut self, ts: f64) {
        self.dirs.truncate(1);
        self.dirs[0] = root_dir();
        self.dir_ids.clear();
        self.dir_ids.insert(String::new(), 0);
        self.files.clear();
        self.file_of.clear();
        self.beams.clear();
        for a in &mut self.actors {
            a.seen = false;
            a.idle = AUTHOR_IDLE + 10.0;
        }
        self.cursor = 0;
        let ts = ts.clamp(self.start() - 1.0, self.end());
        while self.cursor < self.events.len() && self.events[self.cursor].ts <= ts {
            let e = self.events[self.cursor];
            self.apply(e, true);
            self.cursor += 1;
        }
        // the authors of the last day stay on screen
        if let Some(last) = self.events[..self.cursor].last().map(|e| e.ts) {
            for e in self.events[..self.cursor].iter().rev().take_while(|e| last - e.ts < 86400.0) {
                self.actors[e.author as usize].idle = 0.0;
            }
        }
        self.time = ts;
        self.layout();
        for d in &mut self.dirs {
            d.pos = d.target;
            d.z = d.tz;
        }
        self.place_files(1.0);
        for a in &mut self.actors {
            a.pos = a.target;
            a.z = a.tz;
        }
        self.fit_camera(1.0, 1.0);
    }

    // ------------------------------------------------------------ layout

    fn layout(&mut self) {
        let n = self.dirs.len();
        for d in &mut self.dirs {
            d.weight = d.files.len() as u32;
            d.radius = FILE_SPACING * (d.files.len() as f32 + 0.5).sqrt() + 3.0;
        }
        for d in (1..n).rev() {
            let (w, p) = (self.dirs[d].weight, self.dirs[d].parent as usize);
            self.dirs[p].weight += w;
        }
        if self.mode3d {
            self.layout3d();
            self.layout_dirty = false;
            return;
        }
        for d in &mut self.dirs {
            d.tz = 0.0;
        }
        // (a crowded folder's band, estimated for a full wide fan: see below)
        for d in 0..n {
            let mut radii: Vec<f32> = self.dirs[d]
                .children
                .iter()
                .map(|&c| &self.dirs[c as usize])
                .filter(|x| x.weight > 0 && !x.children.iter().any(|&g| self.dirs[g as usize].weight > 0))
                .map(|x| x.radius)
                .collect();
            let mut reach = self.dirs[d].radius;
            if radii.len() > 24 {
                radii.sort_by(f32::total_cmp);
                let r = radii[radii.len() / 2];
                let r = dots_extent(r);
                let spacing = 2.0 * r + 1.5;
                let inner = self.dirs[d].radius + r + 8.0;
                let wide = CROWD_FAN;
                let outer = (inner * inner + 2.0 * radii.len() as f32 * spacing * 0.85 * spacing / wide).sqrt();
                reach = reach.max(outer + r);
            }
            self.dirs[d].reach = reach;
        }
        self.dirs[0].target = [0.0, 0.0];
        self.dirs[0].sector = (0.0, std::f32::consts::TAU);
        for d in 0..n {
            let (start, width) = self.dirs[d].sector;
            let parent_target = self.dirs[d].target;
            let parent_radius = self.dirs[d].radius;
            let share = |w: u32| (w as f32).sqrt() + 0.5;
            let total: f32 = self.dirs[d].children.iter().map(|&c| self.dirs[c as usize].weight).filter(|&w| w > 0).map(share).sum();
            if total <= 0.0 {
                continue;
            }
            // (a folder with no files of its own and one sub-folder is just a step in a path, as in
            // libs/relax/compiler/src: a short link, or deep paths become long thin stalks)
            let live = self.dirs[d].children.iter().filter(|&&c| self.dirs[c as usize].weight > 0).count();
            let passthrough = d != 0 && self.dirs[d].files.is_empty() && live == 1;
            // A crowded fan (more sub-folders than fit side by side at the usual distance) is a
            // canopy of close concentric rows: its small end folders (no sub-folders of their own,
            // a usual number of files) fill rows from the inside out, each row as many as its arc
            // holds, spread evenly along it and offset from the row inside like a honeycomb. Spacing
            // comes from the usual sub-folder's size, so a few big ones don't blow it up; those,
            // and folders that branch on, sit just beyond the band, so their fans grow outward.
            fn has_kids(dirs: &[Dir], x: &Dir) -> bool {
                x.children.iter().any(|&g| dirs[g as usize].weight > 0)
            }
            let mut radii: Vec<f32> =
                self.dirs[d].children.iter().map(|&c| &self.dirs[c as usize]).filter(|x| x.weight > 0 && !has_kids(&self.dirs, x)).map(|x| x.radius).collect();
            radii.sort_by(f32::total_cmp);
            let cap = radii.get(radii.len() / 2).map_or(0.0, |m| m * 1.5 + 2.0);
            let small_r = radii.iter().copied().filter(|&r| r <= cap).fold(0.0f32, f32::max);
            let smalls = radii.iter().filter(|&&r| r <= cap).count();
            // (spaced by the dots they show, not their padded radius: a crowd packs close)
            let small_r = dots_extent(small_r);
            let spacing = 2.0 * small_r + 1.5;
            let row_gap = 0.85 * spacing;
            let inner = parent_radius + small_r + 8.0;
            let holds = |j: usize| ((width * (inner + j as f32 * row_gap) / spacing) as usize).max(1);
            let canopy = smalls > 1 && smalls > holds(0);
            let mut row_sizes: Vec<usize> = Vec::new();
            if canopy {
                let mut left = smalls;
                while left > 0 {
                    let k = holds(row_sizes.len()).min(left);
                    row_sizes.push(k);
                    left -= k;
                }
            }
            let band = inner + row_sizes.len() as f32 * row_gap;
            let is_small = |dirs: &[Dir], x: &Dir| canopy && x.radius <= cap && !has_kids(dirs, x);
            let others: f32 = self.dirs[d]
                .children
                .iter()
                .map(|&c| &self.dirs[c as usize])
                .filter(|x| x.weight > 0 && !is_small(&self.dirs, x))
                .map(|x| share(x.weight))
                .sum();
            let (mut row, mut in_row) = (0usize, 0usize);
            let mut cursor = start;
            for i in 0..self.dirs[d].children.len() {
                let c = self.dirs[d].children[i] as usize;
                let w = self.dirs[c].weight;
                if w == 0 {
                    continue;
                }
                if is_small(&self.dirs, &self.dirs[c]) {
                    let k = row_sizes[row] as f32;
                    let stagger = if row % 2 == 1 { 0.5 } else { 0.0 };
                    let angle = start + width * ((in_row as f32 + 0.5 + stagger) / (k + stagger)).min(1.0) * 0.98 + width * 0.01;
                    let dist = inner + row as f32 * row_gap;
                    in_row += 1;
                    if in_row == row_sizes[row] {
                        (row, in_row) = (row + 1, 0);
                    }
                    self.dirs[c].target = [parent_target[0] + dist * angle.cos(), parent_target[1] + dist * angle.sin()];
                    self.dirs[c].sector = (angle - std::f32::consts::FRAC_PI_4, std::f32::consts::FRAC_PI_2);
                    continue;
                }
                let sw = width * share(w) / others;
                let angle = cursor + sw / 2.0;
                cursor += sw;
                // (bigger subtrees sit a little further out, but capped: a huge folder far away
                // leaves the rest of the view empty)
                let gap = if passthrough { 6.0 } else { 18.0 + (3.0 * (w as f32).sqrt()).min(30.0) };
                let dist = if canopy { band + self.dirs[c].reach + 10.0 } else { parent_radius + self.dirs[c].reach + gap };
                self.dirs[c].target = [parent_target[0] + dist * angle.cos(), parent_target[1] + dist * angle.sin()];
                // (a narrow sector would stack a deep subtree on a line: widen it, up to a half turn)
                // (and a folder with a crowd of its own opens most of a turn: its band wraps round it)
                let crowd = self.dirs[c].children.iter().filter(|&&g| self.dirs[g as usize].weight > 0).count();
                let child_width = if crowd > 24 { CROWD_FAN } else { sw.max(std::f32::consts::PI / 2.0).min(std::f32::consts::PI) };
                self.dirs[c].sector = (angle - child_width / 2.0, child_width);
            }
        }
        self.fit_aspect();
        self.layout_dirty = false;
    }

    /// The 3D layout: the root's sub-folders spread over a whole sphere, every other folder's over a
    /// cone around the direction it grew in, so the tree branches outward in depth; a step in a
    /// path (no files, one sub-folder) carries straight on. Distances as in 2D, with each folder's
    /// files a ball around it.
    fn layout3d(&mut self) {
        let n = self.dirs.len();
        for d in &mut self.dirs {
            d.radius = SPACING3 * (d.files.len() as f32).cbrt() + 3.0;
        }
        self.dirs[0].target = [0.0, 0.0];
        self.dirs[0].tz = 0.0;
        self.dirs[0].axis = [0.0; 3];
        for d in 0..n {
            let live: Vec<usize> = self.dirs[d].children.iter().map(|&c| c as usize).filter(|&c| self.dirs[c].weight > 0).collect();
            if live.is_empty() {
                continue;
            }
            let passthrough = d != 0 && self.dirs[d].files.is_empty() && live.len() == 1;
            let p = [self.dirs[d].target[0], self.dirs[d].target[1], self.dirs[d].tz];
            let axis = self.dirs[d].axis;
            let root = axis == [0.0; 3];
            let u = if root { [0.0, 0.0, 1.0] } else { axis };
            let (v, w) = frame(u);
            let cap: f32 = if root { std::f32::consts::PI } else { 1.15 };
            let m = live.len() as f32;
            for (i, &c) in live.iter().enumerate() {
                let dirv = if passthrough {
                    u
                } else {
                    let t = (i as f32 + 0.5) / m;
                    let polar = (1.0 - (1.0 - cap.cos()) * t).clamp(-1.0, 1.0).acos();
                    let az = i as f32 * 2.399_963 + d as f32 * 0.7;
                    let (sp, cp) = polar.sin_cos();
                    [
                        u[0] * cp + (v[0] * az.cos() + w[0] * az.sin()) * sp,
                        u[1] * cp + (v[1] * az.cos() + w[1] * az.sin()) * sp,
                        u[2] * cp + (v[2] * az.cos() + w[2] * az.sin()) * sp,
                    ]
                };
                let wt = self.dirs[c].weight;
                let gap = if passthrough { 6.0 } else { 18.0 + (3.0 * (wt as f32).sqrt()).min(30.0) };
                let dist = self.dirs[d].radius + self.dirs[c].radius + gap;
                self.dirs[c].target = [p[0] + dirv[0] * dist, p[1] + dirv[1] * dist];
                self.dirs[c].tz = p[2] + dirv[2] * dist;
                self.dirs[c].axis = dirv;
            }
        }
    }

    /// Stretches the layout (the folders' places, not the files' spirals around them) so its
    /// shape matches the view's: wider on a wide view, taller on a tall one, up to 2x (more pulls fans out of shape).
    fn fit_aspect(&mut self) {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for d in &self.dirs {
            if d.weight > 0 {
                lo = [lo[0].min(d.target[0] - d.radius), lo[1].min(d.target[1] - d.radius)];
                hi = [hi[0].max(d.target[0] + d.radius), hi[1].max(d.target[1] + d.radius)];
            }
        }
        if lo[0] > hi[0] {
            return;
        }
        let (bw, bh) = ((hi[0] - lo[0]).max(1.0), (hi[1] - lo[1]).max(1.0));
        let shape = bw / bh;
        let (sx, sy) = if shape < self.aspect { ((self.aspect / shape).min(2.0), 1.0) } else { (1.0, (shape / self.aspect).min(2.0)) };
        for d in &mut self.dirs {
            d.target = [d.target[0] * sx, d.target[1] * sy];
        }
    }

    /// Files ride on their folder: each is the folder's place plus its spot on the folder's spiral,
    /// so a folder that moves takes its files (and the branch lines' ends) with it at once; only a
    /// file's spot eases (`k`), when its slot changes. A deleted file fades where it was.
    fn place_files(&mut self, k: f32) {
        for d in 0..self.dirs.len() {
            for (slot, &f) in self.dirs[d].files.iter().enumerate() {
                let (o, oz) = if self.mode3d {
                    let s = spiral3(slot);
                    ([s[0], s[1]], s[2])
                } else {
                    (spiral(slot), 0.0)
                };
                let file = &mut self.files[f as usize];
                if file.placed {
                    file.off = ease(file.off, o, k);
                    file.oz += (oz - file.oz) * k;
                } else {
                    (file.off, file.oz) = (o, oz);
                }
                file.placed = true;
            }
        }
        for file in &mut self.files {
            if file.fade > 0.0 {
                let d = &self.dirs[file.dir as usize];
                file.pos = [d.pos[0] + file.off[0], d.pos[1] + file.off[1]];
                file.z = d.z + file.oz;
            }
        }
        // authors go to the files they touched last, standing a little off
        for b in &self.beams {
            let f = &self.files[b.file as usize];
            let a = &mut self.actors[b.author as usize];
            a.target = [f.pos[0] + 14.0, f.pos[1] - 14.0];
            a.tz = f.z;
        }
    }

    /// Eases the camera toward the picture's bounds: `k` for moving and zooming in, `k_out` (faster)
    /// for zooming out, so a growing tree never runs off the view.
    fn fit_camera(&mut self, k: f32, k_out: f32) {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        let mut grow = |p: [f32; 2], r: f32| {
            lo = [lo[0].min(p[0] - r), lo[1].min(p[1] - r)];
            hi = [hi[0].max(p[0] + r), hi[1].max(p[1] + r)];
        };
        for d in &self.dirs {
            if d.weight > 0 {
                grow(d.pos, d.radius + 4.0);
            }
        }
        for a in &self.actors {
            if a.seen && a.idle < AUTHOR_IDLE + 2.0 {
                grow(a.pos, AUTHOR_SIZE + 18.0);
            }
        }
        if lo[0] > hi[0] {
            lo = [-60.0; 2];
            hi = [60.0; 2];
        }
        let target = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, ((hi[0] - lo[0]) / 2.0).max(40.0) * 1.03, ((hi[1] - lo[1]) / 2.0).max(40.0) * 1.03];
        for i in 0..4 {
            let k = if i >= 2 && target[i] > self.cam[i] { k_out } else { k };
            self.cam[i] += (target[i] - self.cam[i]) * k;
        }
        // 3D: the centre of the tree and the radius around it to keep in view
        let (mut lo3, mut hi3) = ([f32::MAX; 3], [f32::MIN; 3]);
        for d in self.dirs.iter().filter(|d| d.weight > 0) {
            let p = [d.pos[0], d.pos[1], d.z];
            for i in 0..3 {
                lo3[i] = lo3[i].min(p[i] - d.radius);
                hi3[i] = hi3[i].max(p[i] + d.radius);
            }
        }
        let (c, r) = if lo3[0] > hi3[0] {
            ([0.0; 3], 60.0)
        } else {
            let c = [(lo3[0] + hi3[0]) / 2.0, (lo3[1] + hi3[1]) / 2.0, (lo3[2] + hi3[2]) / 2.0];
            let mut r: f32 = 40.0;
            for d in self.dirs.iter().filter(|d| d.weight > 0) {
                r = r.max((d.pos[0] - c[0]).hypot(d.pos[1] - c[1]).hypot(d.z - c[2]) + d.radius);
            }
            (c, r)
        };
        let t3 = [c[0], c[1], c[2], r];
        for i in 0..4 {
            let k = if i == 3 && t3[3] > self.cam3[3] { k_out } else { k };
            self.cam3[i] += (t3[i] - self.cam3[i]) * k;
        }
    }

    /// 3D mode on or off; the tree eases into its new shape. (Turns 4D off.)
    pub fn set_mode3d(&mut self, on: bool) {
        if on {
            self.set_mode4d(false);
        }
        if on != self.mode3d {
            self.mode3d = on;
            self.layout_dirty = true;
        }
    }
    /// 4D mode on or off: the 2D tree seen in perspective, its recent past trailing behind it
    /// into the distance. (Turns 3D off.)
    pub fn set_mode4d(&mut self, on: bool) {
        if on {
            self.set_mode3d(false);
        }
        if on != self.mode4d {
            self.mode4d = on;
            self.trail.clear();
            if on {
                // (seen from a little above and to the side, so the trail shows)
                self.yaw = 0.5;
                self.pitch = 0.35;
                self.rebuild_trail();
            }
        }
    }
    pub fn mode4d(&self) -> bool {
        self.mode4d
    }
    /// Whether the picture comes projected (3D or 4D).
    fn perspective(&self) -> bool {
        self.mode3d || self.mode4d
    }
    /// 4D: the depth between snapshots, in proportion to the tree
    fn trail_gap(&self) -> f32 {
        self.cam3[3].max(40.0) * 0.065
    }
    fn snapshot(&self) -> Snap {
        let live: Vec<&File> = self.files.iter().filter(|f| f.alive).collect();
        let every = live.len().div_ceil(TRAIL_FILES).max(1);
        Snap {
            at: self.time,
            files: live.iter().step_by(every).map(|f| (f.pos, f.color)).collect(),
            lines: self.dirs.iter().skip(1).filter(|d| d.weight > 0).map(|d| (self.dirs[d.parent as usize].pos, d.pos)).collect(),
        }
    }
    pub fn mode3d(&self) -> bool {
        self.mode3d
    }
    /// Turns the 3D view by a drag of (dx, dy) pixels; it stops turning by itself for a while.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        // (dragging right turns the tree right, as if pushing it round)
        self.yaw += dx * 0.008;
        self.pitch = (self.pitch + dy * 0.006).clamp(-1.35, 1.35);
        self.user_idle = 0.0;
    }
    /// Zooms the 3D view in (f > 1) or out.
    pub fn zoom_by(&mut self, f: f32) {
        self.zoom = (self.zoom * f).clamp(0.4, 6.0);
        self.user_idle = 0.0;
    }

    /// The 3D view's projection, from the camera's state now.
    fn proj(&self) -> Proj {
        let mut c = [self.cam3[0], self.cam3[1], self.cam3[2]];
        let mut r = self.cam3[3].max(20.0);
        if self.mode4d {
            // (the trail runs back from the tree: keep both in view, the tree nearest)
            let half = self.trail_gap() * TRAIL_N as f32 / 2.0;
            c[2] += half * 0.6;
            r = r.hypot(half * 0.8);
        }
        let f = 1.0 / (FOV3 / 2.0).tan();
        // (far enough that the tree's sphere fits the view, both ways; then the zoom)
        let dist = r * f / self.aspect.min(1.0).max(0.3) * 0.82 / self.zoom + r * 0.1;
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        // (world up is -y: the 2D picture's y runs down the screen)
        let eye = [c[0] - dist * cp * sy, c[1] - dist * sp, c[2] - dist * cp * cy];
        let fwd = norm([c[0] - eye[0], c[1] - eye[1], c[2] - eye[2]]);
        let right = norm(cross(fwd, [0.0, -1.0, 0.0]));
        let up = cross(right, fwd);
        Proj { eye, fwd, right, up, f, near: dist - r, depth: 2.0 * r }
    }

    /// The view's shape (width / height): the layout stretches to fill it.
    pub fn set_aspect(&mut self, aspect: f32) {
        let a = aspect.clamp(0.3, 5.0);
        if (a - self.aspect).abs() > 0.01 {
            self.aspect = a;
            self.layout_dirty = true;
        }
    }

    /// The camera: centre and half extents (world units) that the view should show. (In 3D the
    /// picture comes already projected, in screen units: S tall, S * aspect wide.)
    pub fn camera(&self) -> [f32; 4] {
        if self.perspective() {
            [0.0, 0.0, SCREEN3 * self.aspect, SCREEN3]
        } else {
            self.cam
        }
    }

    // ------------------------------------------------------------ time

    /// Advances `dt` real seconds: the playhead (when playing), then the motion.
    pub fn step(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.25);
        if self.playing && !self.events.is_empty() {
            let rate = 86400.0 / self.seconds_per_day.max(1e-3);
            let mut next = self.time + dt as f64 * rate;
            // skip quiet stretches: the next event is never more than MAX_GAP_REAL away
            if let Some(e) = self.events.get(self.cursor) {
                if e.ts - next > MAX_GAP_REAL * rate {
                    next = e.ts - MAX_GAP_REAL * rate;
                }
            }
            // (waits at the last event added, but never runs backwards: advance_to may have set
            // the clock past it)
            self.time = next.min(self.end().max(self.time));
            while self.cursor < self.events.len() && self.events[self.cursor].ts <= self.time {
                let e = self.events[self.cursor];
                self.apply(e, false);
                self.cursor += 1;
            }
        }
        if self.layout_dirty {
            self.layout();
        }
        let k = 1.0 - (-dt * 3.0).exp();
        for d in &mut self.dirs {
            d.pos = ease(d.pos, d.target, k);
            d.z += (d.tz - d.z) * k;
        }
        self.place_files(1.0 - (-dt * 8.0).exp());
        let ka = 1.0 - (-dt * 2.5).exp();
        for a in &mut self.actors {
            a.pos = ease(a.pos, a.target, ka);
            a.z += (a.tz - a.z) * ka;
            a.idle += dt;
        }
        // 3D: the view turns slowly by itself, unless the user turned it a moment ago
        self.user_idle += dt;
        if self.mode3d && self.user_idle > 3.0 {
            self.yaw += dt * 0.12;
        }
        self.clock += dt;
        if self.mode4d {
            // (4D sways gently from side to side instead of turning round: the trail stays behind)
            if self.user_idle > 3.0 {
                let want = 0.5 * (self.clock * 0.12).sin();
                self.yaw += (want - self.yaw) * (1.0 - (-dt * 0.5).exp());
            }
            // (a snapshot each time the playhead passes the next trail point: the trail stays put
            // while paused and moves on in steps of history, not of real time)
            if !self.events.is_empty() {
                let step = self.trail_step();
                let point = (self.time / step).floor() * step;
                if self.trail.first().is_none_or(|s| s.at < point) {
                    let mut snap = self.snapshot();
                    snap.at = point;
                    self.trail.insert(0, snap);
                    self.trail.truncate(TRAIL_N);
                }
            }
        }
        for f in &mut self.files {
            f.flash = (f.flash - dt * 1.4).max(0.0);
            if !f.alive {
                f.fade = (f.fade - dt * 1.2).max(0.0);
            }
        }
        for b in &mut self.beams {
            b.life -= dt * 1.6;
        }
        self.beams.retain(|b| b.life > 0.0);
        self.fit_camera(1.0 - (-dt * 2.0).exp(), 1.0 - (-dt * 6.0).exp());
        self.heal();
    }

    /// If any place has gone invalid (NaN or infinite), the picture is rebuilt at the current
    /// time: one bad number would otherwise blank the whole tree while the camera keeps following
    /// whatever is still valid.
    fn heal(&mut self) {
        let bad = |p: [f32; 2], z: f32| !(p[0].is_finite() && p[1].is_finite() && z.is_finite());
        let broken = self.dirs.iter().any(|d| bad(d.pos, d.z) || bad(d.target, d.tz))
            || self.files.iter().any(|f| f.fade > 0.0 && bad(f.pos, f.z))
            || self.actors.iter().any(|a| a.seen && bad(a.pos, a.z))
            || !self.cam.iter().chain(self.cam3.iter()).all(|v| v.is_finite());
        if broken {
            self.heals += 1;
            let t = self.time();
            self.cam = [0.0, 0.0, 60.0, 60.0];
            self.cam3 = [0.0, 0.0, 0.0, 60.0];
            self.seek(t);
        }
    }

    /// How many times the picture had to be rebuilt (see `heal`): 0 unless something went wrong.
    pub fn heals(&self) -> u32 {
        self.heals
    }

    // ------------------------------------------------------------ drawing

    /// The picture as instances, back to front: branches, files, beams, authors.
    pub fn draw(&self, out: &mut Vec<Instance>) {
        if self.mode4d {
            return self.draw4d(out);
        }
        if self.mode3d {
            return self.draw3d(out);
        }
        out.clear();
        for (i, d) in self.dirs.iter().enumerate().skip(1) {
            if d.weight == 0 {
                continue;
            }
            let p = &self.dirs[d.parent as usize];
            out.push(Instance { a: p.pos, b: d.pos, width: 1.1, shape: LINE, color: [0.55, 0.62, 0.75, 0.35] });
            let _ = i;
        }
        // each folder's node, where its lines meet (under its files: a folder's first file covers it)
        for d in &self.dirs {
            if d.weight > 0 {
                out.push(Instance { a: d.pos, b: d.pos, width: NODE_SIZE, shape: DISC, color: [0.55, 0.62, 0.75, 0.8] });
            }
        }
        for f in &self.files {
            if f.fade <= 0.0 {
                continue;
            }
            let tint = match f.flash_kind {
                Action::Add => [0.6, 1.0, 0.6],
                Action::Modify => [1.0, 1.0, 1.0],
                Action::Delete => [1.0, 0.35, 0.3],
            };
            let t = f.flash;
            let c = [f.color[0] + (tint[0] - f.color[0]) * t, f.color[1] + (tint[1] - f.color[1]) * t, f.color[2] + (tint[2] - f.color[2]) * t];
            out.push(Instance { a: f.pos, b: f.pos, width: FILE_SIZE * (1.0 + 0.6 * t), shape: DISC, color: [c[0], c[1], c[2], 0.95 * f.fade] });
        }
        for b in &self.beams {
            let a = &self.actors[b.author as usize];
            let f = &self.files[b.file as usize];
            let c = a.color;
            out.push(Instance { a: a.pos, b: f.pos, width: 1.4, shape: LINE, color: [c[0], c[1], c[2], 0.65 * b.life] });
        }
        for a in &self.actors {
            let alpha = self.actor_alpha(a);
            if alpha <= 0.0 {
                continue;
            }
            out.push(Instance { a: a.pos, b: a.pos, width: AUTHOR_SIZE, shape: DISC, color: [a.color[0], a.color[1], a.color[2], alpha] });
        }
    }

    /// The picture in 3D: everything projected to the screen, sized by its distance, the far side
    /// fainter, drawn back to front.
    fn draw3d(&self, out: &mut Vec<Instance>) {
        let pr = self.proj();
        let mut items: Vec<(f32, Instance)> = Vec::new();
        let fog = |z: f32| 1.0 - 0.55 * ((z - pr.near) / pr.depth).clamp(0.0, 1.0);
        let mut line = |a: [f32; 3], b: [f32; 3], width: f32, color: [f32; 4]| {
            if let (Some((pa, za, sa)), Some((pb, zb, sb))) = (pr.project(a), pr.project(b)) {
                let z = (za + zb) / 2.0;
                let mut c = color;
                c[3] *= fog(z);
                items.push((z, Instance { a: pa, b: pb, width: width * (sa + sb) / 2.0, shape: LINE, color: c }));
            }
        };
        for d in self.dirs.iter().skip(1).filter(|d| d.weight > 0) {
            let p = &self.dirs[d.parent as usize];
            line([p.pos[0], p.pos[1], p.z], [d.pos[0], d.pos[1], d.z], 1.1, [0.55, 0.62, 0.75, 0.35]);
        }
        for b in &self.beams {
            let a = &self.actors[b.author as usize];
            let f = &self.files[b.file as usize];
            let c = a.color;
            line([a.pos[0], a.pos[1], a.z], [f.pos[0], f.pos[1], f.z], 1.4, [c[0], c[1], c[2], 0.65 * b.life]);
        }
        // (dots fade into the distance by darkening towards the background, not by turning
        // see-through: see-through dots let the ones behind show through, and a deep ball of
        // files blends into one colour)
        const BACK: [f32; 3] = [0.035, 0.04, 0.055];
        let mut disc = |p: [f32; 3], size: f32, color: [f32; 4]| {
            if let Some((sp, z, s)) = pr.project(p) {
                let k = fog(z);
                let mut c = color;
                for i in 0..3 {
                    c[i] = BACK[i] + (c[i] - BACK[i]) * k;
                }
                items.push((z, Instance { a: sp, b: sp, width: size * s, shape: DISC, color: c }));
            }
        };
        for d in self.dirs.iter().filter(|d| d.weight > 0) {
            disc([d.pos[0], d.pos[1], d.z], NODE_SIZE, [0.55, 0.62, 0.75, 0.8]);
        }
        for f in self.files.iter().filter(|f| f.fade > 0.0) {
            let tint = match f.flash_kind {
                Action::Add => [0.6, 1.0, 0.6],
                Action::Modify => [1.0, 1.0, 1.0],
                Action::Delete => [1.0, 0.35, 0.3],
            };
            let t = f.flash;
            let c = [f.color[0] + (tint[0] - f.color[0]) * t, f.color[1] + (tint[1] - f.color[1]) * t, f.color[2] + (tint[2] - f.color[2]) * t];
            // (a little smaller than in 2D: a ball of files seen through overlaps more than a disc)
            disc([f.pos[0], f.pos[1], f.z], 0.75 * FILE_SIZE * (1.0 + 0.6 * t), [c[0], c[1], c[2], f.fade]);
        }
        for a in &self.actors {
            let alpha = self.actor_alpha(a);
            if alpha > 0.0 {
                disc([a.pos[0], a.pos[1], a.z], AUTHOR_SIZE, [a.color[0], a.color[1], a.color[2], alpha]);
            }
        }
        // back to front (the far side first), nodes under files at the same depth
        items.sort_by(|a, b| b.0.total_cmp(&a.0));
        out.clear();
        out.extend(items.into_iter().map(|(_, i)| i));
    }

    /// The picture in 4D: the trail of snapshots from the oldest (furthest back, darkest) to the
    /// newest, then the tree now in front, all in perspective.
    fn draw4d(&self, out: &mut Vec<Instance>) {
        const BACK: [f32; 3] = [0.035, 0.04, 0.055];
        let pr = self.proj();
        let gap = self.trail_gap();
        let mut back: Vec<Instance> = Vec::new();
        for (k, snap) in self.trail.iter().enumerate().rev() {
            let z = (k + 1) as f32 * gap;
            // (newer is brighter; the oldest has almost faded into the background)
            let bright = 0.75 * (1.0 - (k + 1) as f32 / (TRAIL_N + 1) as f32).powf(1.3);
            for &(a, b) in &snap.lines {
                if let (Some((pa, _, sa)), Some((pb, _, sb))) = (pr.project([a[0], a[1], z]), pr.project([b[0], b[1], z])) {
                    back.push(Instance { a: pa, b: pb, width: 1.0 * (sa + sb) / 2.0, shape: LINE, color: [0.55, 0.62, 0.75, 0.22 * bright] });
                }
            }
            for &(p, c) in &snap.files {
                if let Some((sp, _, s)) = pr.project([p[0], p[1], z]) {
                    let c = [BACK[0] + (c[0] - BACK[0]) * bright, BACK[1] + (c[1] - BACK[1]) * bright, BACK[2] + (c[2] - BACK[2]) * bright];
                    back.push(Instance { a: sp, b: sp, width: 0.8 * FILE_SIZE * s, shape: DISC, color: [c[0], c[1], c[2], 1.0] });
                }
            }
        }
        self.draw3d(out);
        back.append(out);
        *out = back;
    }

    fn actor_alpha(&self, a: &Actor) -> f32 {
        if !a.seen {
            return 0.0;
        }
        (1.0 - (a.idle - AUTHOR_IDLE) / 1.5).clamp(0.0, 1.0)
    }

    /// The authors on screen: (index, world position, opacity), for their name labels.
    pub fn labels(&self) -> Vec<(u32, [f32; 2], f32)> {
        self.actors
            .iter()
            .enumerate()
            .filter_map(|(i, a)| {
                let alpha = self.actor_alpha(a);
                if alpha <= 0.0 {
                    return None;
                }
                if self.perspective() {
                    let (p, _, _) = self.proj().project([a.pos[0], a.pos[1], a.z])?;
                    return Some((i as u32, p, alpha));
                }
                Some((i as u32, a.pos, alpha))
            })
            .collect()
    }
}

/// 3D: the vertical field of view, and the screen units the projected picture is drawn in
const FOV3: f32 = 0.87; // ~50 degrees
const SCREEN3: f32 = 100.0;
/// 3D: the spacing of a folder's ball of files
/// How wide a crowded folder's fan opens (2D), most of a turn.
const CROWD_FAN: f32 = 1.6 * std::f32::consts::PI;
const SPACING3: f32 = 5.0;

/// The 3D view's camera, for projecting points to the screen.
struct Proj {
    eye: [f32; 3],
    fwd: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    /// 1 / tan(half the field of view)
    f: f32,
    /// the depths the tree spans (for the fog)
    near: f32,
    depth: f32,
}

impl Proj {
    /// A point on the screen (screen units, y down), its depth, and screen units per world unit
    /// there; None behind the camera.
    fn project(&self, p: [f32; 3]) -> Option<([f32; 2], f32, f32)> {
        let d = [p[0] - self.eye[0], p[1] - self.eye[1], p[2] - self.eye[2]];
        let z = dot(d, self.fwd);
        if z < 1.0 {
            return None;
        }
        let s = self.f * SCREEN3 / z;
        Some(([dot(d, self.right) * s, -dot(d, self.up) * s], z, s))
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt().max(1e-6);
    [a[0] / l, a[1] / l, a[2] / l]
}
/// two unit vectors perpendicular to `u` and to each other
fn frame(u: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let a = if u[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let v = norm(cross(u, a));
    (v, cross(u, v))
}

/// the n-th spot of a folder's ball of files (3D): the first on the folder's centre, then outward
/// (the radius grows as the cube root, so the ball fills evenly). The direction comes from the R2
/// low-discrepancy sequence, whose two coordinates are independent: driving height and angle
/// from one sequence (as a sunflower does in 2D) lines consecutive files up into twisted sheets.
fn spiral3(n: usize) -> [f32; 3] {
    if n == 0 {
        return [0.0; 3];
    }
    // (the plastic number's reciprocals)
    const A1: f64 = 0.754_877_666_246_692_8;
    const A2: f64 = 0.569_840_290_998_053_3;
    let u = (0.5 + n as f64 * A1).fract() as f32;
    let v = (0.5 + n as f64 * A2).fract() as f32;
    let z = 1.0 - 2.0 * u;
    let a = std::f32::consts::TAU * v;
    let s = (1.0 - z * z).max(0.0).sqrt();
    let r = SPACING3 * (n as f32).cbrt();
    [r * s * a.cos(), r * s * a.sin(), r * z]
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::*;

    fn sample() -> Sim {
        let mut s = Sim::new();
        s.add_commit(1000.0, "ann", &[("README.md", Add), ("src/main.rs", Add)]);
        s.add_commit(2000.0, "bob", &[("src/lib.rs", Add), ("src/util/io.rs", Add)]);
        s.add_commit(3000.0, "ann", &[("src/main.rs", Modify), ("README.md", Delete)]);
        s
    }

    #[test]
    fn seek_builds_the_tree_up_to_a_time() {
        let mut s = sample();
        s.seek(2500.0);
        assert_eq!(s.live_files(), 4);
        // root, src, src/util
        assert_eq!(s.dirs.len(), 3);
        assert_eq!(s.dirs[0].weight, 4);
        assert_eq!(s.dirs[s.dir_ids["src"] as usize].weight, 3);
        s.seek(3000.0);
        assert_eq!(s.live_files(), 3);
        assert!(s.at_end());
        s.seek(0.0);
        assert_eq!(s.live_files(), 0);
        assert_eq!((s.start(), s.end(), s.commit_count(), s.author_count()), (1000.0, 3000.0, 3, 2));
    }

    #[test]
    fn playing_reaches_the_same_state_as_seeking() {
        let mut played = sample();
        played.seconds_per_day = 0.001; // a day in a millisecond: the whole history in a few steps
        for _ in 0..100 {
            played.step(0.1);
        }
        assert!(played.at_end());
        let mut sought = sample();
        sought.seek(3000.0);
        assert_eq!(played.live_files(), sought.live_files());
        assert_eq!(played.dirs.len(), sought.dirs.len());
        // and the motion has settled on the layout
        for (a, b) in played.dirs.iter().zip(&sought.dirs) {
            assert!((a.pos[0] - b.pos[0]).abs() < 0.5 && (a.pos[1] - b.pos[1]).abs() < 0.5, "{:?} vs {:?}", a.pos, b.pos);
        }
    }

    #[test]
    fn advance_to_moves_the_clock_past_the_last_event_and_playing_keeps_it() {
        let mut s = sample();
        s.seek(1500.0);
        assert_eq!(s.live_files(), 2);
        s.advance_to(2500.0);
        assert_eq!((s.live_files(), s.time()), (4, 2500.0));
        // past the last event: the clock stays where it was put, also while playing
        s.advance_to(5000.0);
        s.seconds_per_day = 1.0;
        s.playing = true;
        s.step(0.1);
        assert!(s.time() >= 5000.0, "{}", s.time());
        // and backwards does nothing
        s.advance_to(100.0);
        assert!(s.time() >= 5000.0);
    }

    #[test]
    fn layout_fills_the_view_and_shortens_path_steps() {
        // a fan of eight folders: round by itself, stretched to a wide view
        let mut s = Sim::new();
        let paths: Vec<String> = (0..8).map(|i| format!("d{i}/f.rs")).collect();
        let changes: Vec<(&str, Action)> = paths.iter().map(|p| (p.as_str(), Add)).collect();
        s.add_commit(1.0, "ann", &changes);
        s.set_aspect(2.5);
        s.seek(1.0);
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for d in s.dirs.iter().skip(1) {
            lo = [lo[0].min(d.pos[0]), lo[1].min(d.pos[1])];
            hi = [hi[0].max(d.pos[0]), hi[1].max(d.pos[1])];
        }
        let shape = (hi[0] - lo[0]) / (hi[1] - lo[1]);
        assert!(shape > 1.6, "{shape}");
        // a path of folders with one sub-folder each: short steps
        let mut s = Sim::new();
        s.add_commit(1.0, "ann", &[("a/b/c/d/f.rs", Add), ("x.rs", Add)]);
        s.set_aspect(1.0);
        s.seek(1.0);
        let at = |k: &str| s.dirs[s.dir_ids[k] as usize].target;
        let step = |p: [f32; 2], q: [f32; 2]| (p[0] - q[0]).hypot(p[1] - q[1]);
        assert!(step(at("a/b"), at("a/b/c")) < 20.0, "{}", step(at("a/b"), at("a/b/c")));
    }

    #[test]
    fn files_stay_on_their_folder_while_it_moves() {
        let mut s = Sim::new();
        s.add_commit(1.0, "ann", &[("a/x.rs", Add), ("a/y.rs", Add), ("b/z.rs", Add)]);
        // a later commit adds folders that reshape the tree: a and b move
        let more: Vec<String> = (0..12).map(|i| format!("c{i}/f{i}.rs")).collect();
        let changes: Vec<(&str, Action)> = more.iter().map(|p| (p.as_str(), Add)).collect();
        s.add_commit(2.0, "bob", &changes);
        s.seek(1.0);
        s.seconds_per_day = 0.0001;
        let a = s.dir_ids["a"] as usize;
        let start = s.dirs[a].pos;
        let mut moved = 0.0f32;
        for _ in 0..30 {
            s.step(1.0 / 60.0);
            moved = moved.max((s.dirs[a].pos[0] - start[0]).hypot(s.dirs[a].pos[1] - start[1]));
            // every frame, each of a's files sits exactly at a's place plus its spiral spot
            for &f in &s.dirs[a].files {
                let file = &s.files[f as usize];
                let d = [file.pos[0] - s.dirs[a].pos[0] - file.off[0], file.pos[1] - s.dirs[a].pos[1] - file.off[1]];
                assert!(d[0].abs() < 1e-3 && d[1].abs() < 1e-3, "{d:?}");
            }
        }
        assert!(moved > 1.0, "the folder should have moved ({moved})");
    }

    fn fan(s: &mut Sim) {
        let paths: Vec<String> = (0..10).map(|i| format!("d{i}/e{}/f{i}.rs", i % 3)).collect();
        let changes: Vec<(&str, Action)> = paths.iter().map(|p| (p.as_str(), Add)).collect();
        s.add_commit(1.0, "ann", &changes);
        s.add_commit(2.0, "bob", &[("d0/x.rs", Add), ("d0/y.rs", Add), ("d0/z.rs", Add)]);
    }

    #[test]
    fn three_d_spreads_in_depth_and_files_ride_their_folder() {
        let mut s = Sim::new();
        fan(&mut s);
        s.set_mode3d(true);
        s.seek(2.0);
        let zs: Vec<f32> = s.dirs.iter().skip(1).filter(|d| d.weight > 0).map(|d| d.z).collect();
        let (lo, hi) = zs.iter().fold((f32::MAX, f32::MIN), |(l, h), &z| (l.min(z), h.max(z)));
        assert!(hi - lo > 20.0, "depths {zs:?}");
        // a folder's ball of files: off its centre in depth too, and every file on its folder
        let d0 = s.dir_ids["d0"] as usize;
        assert!(s.dirs[d0].files.iter().any(|&f| s.files[f as usize].oz.abs() > 1.0));
        // switching back to 2D eases everything flat, files still riding their folders
        s.set_mode3d(false);
        for _ in 0..240 {
            s.step(1.0 / 60.0);
            for f in s.files.iter().filter(|f| f.fade > 0.0) {
                let d = &s.dirs[f.dir as usize];
                assert!((f.z - d.z - f.oz).abs() < 1e-3 && (f.pos[0] - d.pos[0] - f.off[0]).abs() < 1e-3);
            }
        }
        assert!(s.dirs.iter().all(|d| d.z.abs() < 0.5), "flat again");
    }

    #[test]
    fn three_d_draws_in_perspective_back_to_front() {
        let mut s = Sim::new();
        fan(&mut s);
        s.set_mode3d(true);
        s.seek(2.0);
        let mut out = Vec::new();
        s.draw(&mut out);
        // the camera's frame: everything in screen units around the centre
        assert_eq!(s.camera()[3], SCREEN3);
        let files: Vec<&Instance> = out.iter().filter(|i| i.shape == DISC && i.color[0] > 0.0 && (i.width - NODE_SIZE).abs() > 0.5).collect();
        assert!(files.len() >= 13, "{}", files.len());
        // nearer is bigger: one file seen from two distances (zoomed in, the camera is closer)
        let pr = s.proj();
        let f = [s.files[0].pos[0], s.files[0].pos[1], s.files[0].z];
        let (_, _, far) = pr.project(f).unwrap();
        s.zoom_by(2.0);
        let (_, _, near) = s.proj().project(f).unwrap();
        assert!(near > far * 1.3, "{near} vs {far}");
        // labels come projected, and orbiting moves them
        let before = s.labels();
        s.orbit(200.0, 0.0);
        let after = s.labels();
        assert!(!before.is_empty() && before[0].1 != after[0].1);
    }

    #[test]
    fn an_invalid_place_is_healed_not_drawn_blank() {
        let mut s = sample();
        s.seek(2500.0);
        s.playing = false;
        let files = s.live_files();
        // a bad number in a folder's place (and the camera)
        s.dirs[1].pos = [f32::NAN, 0.0];
        s.cam[2] = f32::INFINITY;
        s.step(1.0 / 60.0);
        assert_eq!(s.heals(), 1);
        assert!(s.dirs.iter().all(|d| d.pos[0].is_finite() && d.pos[1].is_finite()));
        assert!(s.camera().iter().all(|v| v.is_finite()));
        assert_eq!(s.live_files(), files);
        let mut out = Vec::new();
        s.draw(&mut out);
        assert!(out.iter().all(|i| i.a.iter().chain(i.b.iter()).all(|v| v.is_finite())));
        // and nothing to heal on a healthy frame
        s.step(1.0 / 60.0);
        assert_eq!(s.heals(), 1);
    }

    #[test]
    fn a_crowded_fan_is_a_canopy_with_room_for_each() {
        // one folder with 200 sub-folders of one file each
        let mut s = Sim::new();
        // ... and one big one, which mustn't spread the small ones out
        let paths: Vec<String> = (0..200).map(|i| format!("lib/m{i}/f.rs")).chain((0..300).map(|j| format!("lib/big/{j}.rs"))).collect();
        let changes: Vec<(&str, Action)> = paths.iter().map(|p| (p.as_str(), Add)).collect();
        s.add_commit(1.0, "ann", &changes);
        s.set_aspect(1.0);
        s.seek(1.0);
        let lib = s.dir_ids["lib"] as usize;
        let at = s.dirs[lib].target;
        let kids: Vec<[f32; 2]> = s.dirs[lib].children.iter().map(|&c| s.dirs[c as usize].target).collect();
        // several distances from the parent, not one arc
        let mut dists: Vec<i32> = kids.iter().map(|p| (p[0] - at[0]).hypot(p[1] - at[1]).round() as i32).collect();
        dists.sort();
        dists.dedup();
        assert!(dists.len() >= 2, "{dists:?}");
        // and no two sub-folders on top of each other
        let mut closest = f32::MAX;
        for i in 0..kids.len() {
            for j in 0..i {
                closest = closest.min((kids[i][0] - kids[j][0]).hypot(kids[i][1] - kids[j][1]));
            }
        }
        assert!(closest > FILE_SIZE, "closest siblings {closest}");
        // packed close: no long spray of lines
        let small = s.dirs[s.dir_ids["lib/m0"] as usize].radius;
        let far = kids.iter().take(200).map(|p| (p[0] - at[0]).hypot(p[1] - at[1])).fold(0.0f32, f32::max);
        assert!(far < 50.0 * small, "farthest {far}, folder radius {small}");
    }

    #[test]
    fn a_thousand_sub_folders_make_a_compact_band() {
        let mut s = Sim::new();
        let paths: Vec<String> = (0..1000).map(|i| format!("pkg/m{i}/f.rs")).collect();
        let changes: Vec<(&str, Action)> = paths.iter().map(|p| (p.as_str(), Add)).collect();
        s.add_commit(1.0, "ann", &changes);
        s.set_aspect(1.0);
        s.seek(1.0);
        let pkg = s.dir_ids["pkg"] as usize;
        let at = s.dirs[pkg].target;
        let small = s.dirs[s.dir_ids["pkg/m0"] as usize].radius;
        let kids: Vec<[f32; 2]> = s.dirs[pkg].children.iter().map(|&c| s.dirs[c as usize].target).collect();
        let far = kids.iter().map(|p| (p[0] - at[0]).hypot(p[1] - at[1])).fold(0.0f32, f32::max);
        // (one arc would need about 300 radii)
        assert!(far < 60.0 * small, "farthest {far}, folder radius {small}");
        let mut closest = f32::MAX;
        for i in 0..kids.len() {
            for j in 0..i {
                closest = closest.min((kids[i][0] - kids[j][0]).hypot(kids[i][1] - kids[j][1]));
            }
        }
        assert!(closest > FILE_SIZE, "closest siblings {closest}");
    }

    #[test]
    fn four_d_trails_the_past_behind_the_tree() {
        let mut s = Sim::new();
        for i in 0..40 {
            let p = format!("src/m{}/f{i}.rs", i % 5);
            s.add_commit(i as f64 * 86400.0, "ann", &[(p.as_str(), Add)]);
        }
        s.set_aspect(1.6);
        s.set_mode4d(true);
        assert!(!s.mode3d());
        // a jump builds the whole trail at once, at whole trail points, without playing
        s.seek(30.0 * 86400.0);
        assert_eq!(s.trail.len(), TRAIL_N);
        assert!(s.trail.iter().all(|t| (t.at / 86400.0).fract() == 0.0 && t.at <= s.time()));
        assert_eq!(s.time(), 30.0 * 86400.0);
        // paused, it stays put
        s.playing = false;
        let ats: Vec<f64> = s.trail.iter().map(|t| t.at).collect();
        for _ in 0..60 {
            s.step(1.0 / 30.0);
        }
        assert_eq!(s.trail.iter().map(|t| t.at).collect::<Vec<_>>(), ats);
        // playing on adds snapshots as the playhead passes trail points
        s.seconds_per_day = 0.2;
        s.playing = true;
        for _ in 0..60 {
            s.step(1.0 / 30.0);
        }
        assert!(s.trail[0].at > ats[0]);
        assert_eq!(s.trail.len(), TRAIL_N);
        // the newest snapshot has more files than the oldest: it grew
        assert!(s.trail[0].files.len() > s.trail[TRAIL_N - 1].files.len());
        let mut out = Vec::new();
        s.draw(&mut out);
        let snap_items: usize = s.trail.iter().map(|t| t.files.len() + t.lines.len()).sum();
        assert!(out.len() > snap_items, "{} items", out.len());
        assert!(out.iter().all(|i| i.a.iter().chain(i.b.iter()).all(|v| v.is_finite())));
        // the oldest is drawn first and darkest; the tree now comes after the trail
        let first = out.iter().find(|i| i.shape == DISC).unwrap();
        assert!(first.color[0] + first.color[1] + first.color[2] < 0.9, "{:?}", first.color);
        // 3D turns 4D off (and drops the trail); back in 4D it's there at once
        s.set_mode3d(true);
        assert!(!s.mode4d());
        assert!(s.trail.is_empty());
        s.set_mode4d(true);
        assert!(!s.trail.is_empty());
    }

    #[test]
    fn dragging_right_turns_the_near_side_right() {
        let mut s = Sim::new();
        fan(&mut s);
        s.set_mode3d(true);
        s.seek(2.0);
        let pr = s.proj();
        // a point on the camera's side of the tree's centre
        let c = [s.cam3[0], s.cam3[1], s.cam3[2]];
        let near = [c[0] - pr.fwd[0] * 20.0, c[1] - pr.fwd[1] * 20.0, c[2] - pr.fwd[2] * 20.0];
        let (before, _, _) = pr.project(near).unwrap();
        s.orbit(40.0, 0.0);
        let (after, _, _) = s.proj().project(near).unwrap();
        assert!(after[0] > before[0], "{before:?} -> {after:?}");
    }

    #[test]
    fn three_d_file_balls_are_round_and_even() {
        let pts: Vec<[f32; 3]> = (0..400).map(spiral3).collect();
        // round: about the same spread along every axis, and no leaning between them
        let mean = |f: &dyn Fn(&[f32; 3]) -> f32| pts.iter().map(f).sum::<f32>() / pts.len() as f32;
        let var: Vec<f32> = (0..3).map(|i| mean(&|p| p[i] * p[i])).collect();
        let (lo, hi) = var.iter().fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
        assert!(hi / lo < 1.25, "axis spreads {var:?}");
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            let cov = mean(&|p| p[i] * p[j]) / (var[i] * var[j]).sqrt();
            assert!(cov.abs() < 0.1, "axes {i},{j} lean together ({cov})");
        }
        // even: consecutive files are not lined up (no sheets): neighbours in order sit apart
        let mut close = 0;
        for w in pts.windows(2).skip(8) {
            let d = (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1]).hypot(w[0][2] - w[1][2]);
            if d < SPACING3 {
                close += 1;
            }
        }
        assert!(close < pts.len() / 10, "{close} consecutive pairs bunched");
    }

    #[test]
    fn quiet_stretches_are_skipped() {
        let mut s = Sim::new();
        s.add_commit(0.0, "ann", &[("a", Add)]);
        s.add_commit(365.0 * 86400.0, "ann", &[("b", Add)]);
        s.seconds_per_day = 1.0;
        // a year apart at a day a second, yet both land within a few real seconds
        for _ in 0..40 {
            s.step(0.1);
        }
        assert!(s.at_end());
        assert_eq!(s.live_files(), 2);
    }

    #[test]
    fn layout_spreads_siblings_and_places_files_on_a_spiral() {
        let mut s = Sim::new();
        s.add_commit(1.0, "ann", &[("a/x", Add), ("b/y", Add)]);
        s.seek(1.0);
        let (a, b) = (&s.dirs[s.dir_ids["a"] as usize], &s.dirs[s.dir_ids["b"] as usize]);
        // two equal children sit on opposite sides of the root
        let d = ((a.pos[0] + b.pos[0]).powi(2) + (a.pos[1] + b.pos[1]).powi(2)).sqrt();
        assert!(d < 1e-3, "{:?} {:?}", a.pos, b.pos);
        assert!(a.pos[0].hypot(a.pos[1]) > 15.0);
        // the first file sits on the folder's centre (its line's end); the slots never overlap
        assert_eq!(spiral(0), [0.0, 0.0]);
        let pts: Vec<[f32; 2]> = (0..50).map(spiral).collect();
        for i in 0..pts.len() {
            for j in 0..i {
                let d = (pts[i][0] - pts[j][0]).hypot(pts[i][1] - pts[j][1]);
                assert!(d >= FILE_SIZE * 0.9, "slots {i} and {j} are {d} apart");
            }
        }
    }

    #[test]
    fn draw_lists_branches_files_beams_and_authors() {
        let mut s = sample();
        s.seconds_per_day = 0.001;
        s.step(0.05);
        let mut out = Vec::new();
        s.draw(&mut out);
        let lines = out.iter().filter(|i| i.shape == LINE).count();
        let discs = out.iter().filter(|i| i.shape == DISC).count();
        assert!(lines >= 1 && discs >= 3, "{lines} lines, {discs} discs");
        assert!(!s.labels().is_empty());
        // a deleted file fades out
        s.seek(3000.0);
        s.draw(&mut out);
        let files = out.iter().filter(|i| i.shape == DISC && i.width >= FILE_SIZE && i.width < AUTHOR_SIZE).count();
        assert_eq!(files, 3);
    }

    #[test]
    fn out_of_order_commits_are_sorted_and_colours_follow_extensions() {
        let mut s = Sim::new();
        s.add_commit(50.0, "ann", &[("b.rs", Add)]);
        s.add_commit(10.0, "bob", &[("a.rs", Add)]);
        assert_eq!((s.start(), s.end()), (10.0, 50.0));
        assert_eq!(file_color("x/y.rs"), file_color("z.RS"));
        assert_ne!(file_color("a.rs"), file_color("a.md"));
        assert_eq!(Action::from_code(2), Delete);
    }
}
