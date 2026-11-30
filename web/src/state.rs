//! The tracker's state: the repository shown (its model), the leaderboard's period, the commit
//! list, the chart's zoom and drag, and the jobs running.
//!
//! One rule: nothing calls the page's other JS modules while the state is borrowed. They call back
//! (the playback asks for the weekly counts as it resets), so those calls are deferred (`defer`)
//! until the borrow ends, and the callbacks read the state with `peek`, which never panics.

use gitjourney_core::timeline::Contributor;
use std::cell::RefCell;
use wasm_bindgen::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Week,
    Month,
    All,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Week => "week",
            Mode::Month => "month",
            Mode::All => "all",
        }
    }
    pub fn from_name(s: &str) -> Mode {
        match s {
            "month" => Mode::Month,
            "all" => Mode::All,
            _ => Mode::Week,
        }
    }
}

/// The leaderboard's period (by mode: the week or month index), whether it shows every author,
/// and whose detail row is open.
pub struct Board {
    pub mode: Mode,
    pub week: usize,
    pub month: usize,
    pub show_all: bool,
    pub open: Option<usize>,
}

/// A commit in the list under the leaderboard.
#[derive(Clone)]
pub struct CommitRow {
    pub sha: String,
    /// seconds (NaN: unknown)
    pub when: f64,
    pub avatar: Option<String>,
    pub login: String,
    pub message: String,
    pub url: Option<String>,
}

/// The commit list: which period (and author) it shows, its rows.
#[derive(Default)]
pub struct Commits {
    pub key: Option<String>,
    pub author: Option<String>,
    pub items: Option<Vec<CommitRow>>,
    pub capped: bool,
    pub loading: bool,
}

/// A repository's facts, as GitHub gives them (or made up for a local one).
#[derive(Default, Clone)]
pub struct Info {
    pub full_name: String,
    pub name: String,
    pub html_url: Option<String>,
    pub description: String,
    pub language: Option<String>,
    pub license: Option<String>,
    pub archived: bool,
    pub stars: f64,
    pub forks: f64,
    pub issues: f64,
    pub default_branch: String,
    pub pushed_at: f64,
}

/// A contributor, as GitHub's stats name them.
#[derive(Clone, Default)]
pub struct Author {
    pub login: Option<String>,
    pub avatar: Option<String>,
    pub url: Option<String>,
}
impl Author {
    pub fn login(&self) -> &str {
        self.login.as_deref().unwrap_or("unknown")
    }
}

#[derive(Clone)]
pub struct Release {
    pub name: String,
    pub ts: f64,
    pub pre: bool,
}

/// A week of the timeline (lines can be replaced by a count of every commit's).
#[derive(Clone, Copy, Default)]
pub struct Week {
    pub commits: f64,
    pub additions: f64,
    pub deletions: f64,
    pub active: f64,
    pub smooth: f64,
    pub cumulative: f64,
    pub net_lines: f64,
}

pub struct Timeline {
    pub weeks: Vec<Week>,
    /// most commits first
    pub contributors: Vec<Contributor>,
    pub busiest: Option<usize>,
    pub first_active: Option<usize>,
    pub last_active: Option<usize>,
    pub max_additions: f64,
    pub max_deletions: f64,
    pub total: f64,
}

pub struct Month {
    pub from: usize,
    pub to: usize,
    pub label: String,
}

#[derive(Default)]
pub struct Timing {
    pub fetch: f64,
    pub requests: u32,
    pub cached: bool,
    pub pack: f64,
    pub wasm: f64,
    pub render: f64,
    pub cells: usize,
    pub extra_requests: u32,
    pub detail: Option<f64>,
}

/// The last 52 weeks by day (up to today).
pub struct Daily {
    pub start_ts: f64,
    pub counts: Vec<u32>,
    pub cells: usize,
    /// the 7-day average
    pub smooth: Vec<f32>,
    pub total: f64,
    pub active: f64,
    pub longest: f64,
    pub longest_end: Option<usize>,
    pub current: f64,
    pub busiest: Option<usize>,
    pub max: f64,
}

/// Weekday × hour (Sunday first, day * 24 + hour).
pub struct Punch {
    pub cells: [u32; 168],
    pub total: f64,
    pub peak_day: Option<usize>,
    pub peak_hour: Option<usize>,
    pub max: f64,
    pub weekend: f64,
    pub by_hour: [f64; 24],
}

/// A detail panel's data: not asked yet (until it's scrolled to), coming, there, none, failed.
#[derive(Clone, PartialEq, Debug)]
pub enum Extra {
    Idle,
    Loading,
    Ok,
    Empty,
    Error(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    Daily,
    Punch,
    Languages,
}
impl Panel {
    pub const ALL: [Panel; 3] = [Panel::Daily, Panel::Punch, Panel::Languages];
    pub fn index(self) -> usize {
        self as usize
    }
    pub fn name(self) -> &'static str {
        match self {
            Panel::Daily => "daily",
            Panel::Punch => "punch",
            Panel::Languages => "languages",
        }
    }
    pub fn from_name(s: &str) -> Option<Panel> {
        Panel::ALL.into_iter().find(|p| p.name() == s)
    }
}

/// A commit's lines added and removed, as counted.
#[derive(Clone)]
pub struct Counted {
    pub sha: String,
    pub ts: f64,
    pub a: f64,
    pub d: f64,
}
pub struct Lines {
    /// when it was counted (seconds)
    pub at: Option<f64>,
    pub commits: Vec<Counted>,
    pub map: std::collections::HashMap<String, (f64, f64)>,
}

/// A local repository's history (localgit.js's), and its panels' data made from it.
pub struct Local {
    pub name: String,
    /// its commits as localgit.js gave them (for the playback)
    pub commits_js: JsValue,
    pub commits: Vec<LocalCommit>,
    pub daily: Vec<(f64, [u32; 7])>,
    pub punch: [u32; 168],
}
#[derive(Clone)]
pub struct LocalCommit {
    pub sha: String,
    pub ts: f64,
    pub author: String,
    pub msg: String,
}

/// The repository shown.
pub struct Model {
    /// its own number: what a job that outlives it checks
    pub id: u32,
    pub repo: String,
    pub info: Info,
    pub local: Option<Local>,
    pub weeks_ts: Vec<f64>,
    pub tl: Timeline,
    /// contributors × weeks × [commits, additions, deletions]
    pub data: Vec<u32>,
    pub w: usize,
    pub c: usize,
    pub contribs: Vec<Author>,
    pub releases: Vec<Release>,
    pub releases_capped: bool,
    pub has_churn: bool,
    /// per-author lines come only from GitHub's stats (counted lines are per commit)
    pub author_churn: bool,
    pub timing: Timing,
    pub months: Vec<Month>,
    pub extras: [Extra; 3],
    pub daily: Option<Daily>,
    pub punch: Option<Punch>,
    pub languages: Option<Vec<(String, f64)>>,
    pub lines: Option<Lines>,
}

/// The last drawing's geometry, for hover and drag.
#[derive(Clone)]
pub struct Layout {
    pub l: f64,
    pub plot_w: f64,
    pub v0: f64,
    pub v1: f64,
    pub series: Series,
    pub y_lanes: f64,
    /// the lanes' contributors (indexes into contribs) and their commits in all
    pub lanes: Vec<(usize, f64)>,
    pub lane: f64,
    pub css_w: f64,
    pub css_h: f64,
    pub y_ax: f64,
}

#[derive(Clone)]
pub struct Item {
    pub ts: f64,
    pub span: f64,
    pub commits: f64,
    pub smooth: f64,
    /// a week's per-day average, before the daily data
    pub avg: bool,
}
#[derive(Clone)]
pub struct Series {
    pub daily: bool,
    pub items: Vec<Item>,
}

pub struct Drag {
    pub x: f64,
    pub moved: bool,
}

pub struct State {
    pub model: Option<Model>,
    pub next_id: u32,
    pub board: Board,
    pub commits: Commits,
    pub zoom: Option<(f64, f64)>,
    pub drag: Option<Drag>,
    pub layout: Option<Layout>,
    pub loading: bool,
    /// the line count running (cancelled through it)
    pub lines_job: Option<web_sys::AbortController>,
    /// what the export menu exports: the leaderboard as last shown
    pub last_board: JsValue,
    pub extras_observer: Option<web_sys::IntersectionObserver>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        model: None,
        next_id: 1,
        board: Board { mode: Mode::Week, week: 0, month: 0, show_all: false, open: None },
        commits: Commits::default(),
        zoom: None,
        drag: None,
        layout: None,
        loading: false,
        lines_job: None,
        last_board: JsValue::NULL,
        extras_observer: None,
    });
    static DEFERRED: RefCell<Vec<Box<dyn FnOnce()>>> = RefCell::new(Vec::new());
}

/// `f` with the state; then whatever was deferred meanwhile.
pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let r = STATE.with(|s| f(&mut s.borrow_mut()));
    flush();
    r
}

/// `f` with the state, unless it's borrowed (a callback from JS while Rust is in it): None.
pub fn peek<R>(f: impl FnOnce(&State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow().ok().map(|s| f(&s)))
}

/// `f` now if the state is free, else once it is (calls into the page's other modules).
pub fn defer(f: impl FnOnce() + 'static) {
    let busy = STATE.with(|s| s.try_borrow_mut().is_err());
    if busy {
        DEFERRED.with(|d| d.borrow_mut().push(Box::new(f)));
    } else {
        f();
    }
}

fn flush() {
    loop {
        let next = DEFERRED.with(|d| {
            let mut d = d.borrow_mut();
            if d.is_empty() {
                None
            } else {
                Some(d.remove(0))
            }
        });
        match next {
            Some(f) => f(),
            None => break,
        }
    }
}

impl State {
    /// The period shown: weeks from..to, its label, where it is among its kind and how many.
    pub fn period(&self) -> Period {
        let m = self.model.as_ref().expect("a model");
        let w = m.weeks_ts.len();
        if self.board.mode == Mode::Week && w > 0 {
            let i = self.board.week.min(w - 1);
            return Period { from: i, to: i + 1, label: format!("Week of {}", crate::dom::date(m.weeks_ts[i], crate::dom::DAY_MONTH_YEAR)), at: i, count: w };
        }
        if self.board.mode == Mode::Month && !m.months.is_empty() {
            let i = self.board.month.min(m.months.len() - 1);
            let mo = &m.months[i];
            return Period { from: mo.from, to: mo.to, label: mo.label.clone(), at: i, count: m.months.len() };
        }
        let label = match (m.tl.first_active, m.tl.last_active) {
            (Some(a), Some(b)) => format!("All time · {} – {}", crate::dom::date(m.weeks_ts[a], crate::dom::MONTH_YEAR), crate::dom::date(m.weeks_ts[b], crate::dom::MONTH_YEAR)),
            _ => "All time".into(),
        };
        Period { from: 0, to: w, label, at: 0, count: 1 }
    }
}

pub struct Period {
    pub from: usize,
    pub to: usize,
    pub label: String,
    pub at: usize,
    pub count: usize,
}

impl Model {
    /// the week starting at or before `ts` (None: before the first)
    pub fn week_at(&self, ts: f64) -> Option<usize> {
        let n = self.weeks_ts.partition_point(|&w| w <= ts);
        n.checked_sub(1)
    }
    /// the month (index) a week is in (0 when none is)
    pub fn month_of(&self, week: usize) -> usize {
        self.months.iter().position(|m| week >= m.from && week < m.to).unwrap_or(0)
    }
    /// contributor `index`'s weekly commits
    pub fn commits_of(&self, index: usize, week: usize) -> u32 {
        self.data[(index * self.w + week) * 3]
    }
    pub fn extra(&self, p: Panel) -> &Extra {
        &self.extras[p.index()]
    }
}
