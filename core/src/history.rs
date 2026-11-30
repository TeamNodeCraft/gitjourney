//! A repository's history from GitHub: every commit on its default branch with the files it touched,
//! oldest first, downloaded once and kept on the device. The Gource view (the history playback) and
//! gitFighter both take their commits from here.
//!
//! This is the loader's logic only: it does no I/O itself. Everything it needs from outside (GitHub's
//! answers, the device's saved copy, the time) comes through [`Io`], which the page implements
//! (viz/src/history.rs over www/history.js) and the tests fake. So the whole loader, its splits and
//! its brakes, runs natively under test, without a request.
//!
//! How it works:
//! - The history is mapped from the newest commit back: each boundary is the commit 300 down the
//!   previous boundary's own listing, so it's that boundary's ancestor, and the oldest is the last
//!   commit of the last listing. Consecutive boundaries cut the history into chunks, nothing missed
//!   and nothing twice: a chunk is everything the newer boundary has that the older one hasn't (a
//!   compare of an ancestor gives exactly that). The map is saved; a later load extends it by what's
//!   new.
//! - Each chunk's files come from one compare in `format-patch` form (each commit with its file
//!   headers; the code is skipped as it streams). A chunk downloads as soon as the map finds it,
//!   [`CONCURRENT`] at a time, the oldest first once the map is whole.
//! - What GitHub won't give in one answer: past [`PATCH_MAX`] the commits that came are kept and the
//!   rest asked for from the last whole one (a commit too big by itself comes by its own answer); a
//!   refusal (422, a 5xx, a timeout) splits the stretch into exact parts along its main line
//!   ([`Loader::split_parts`]); a stretch of at most [`PER_COMMIT_MAX`] commits comes commit by
//!   commit. Each stretch is saved as it ended up: its commits, its parts, or a list.
//! - Brakes: a budget of requests (more than the history should need), a limit on splits and depth,
//!   a part GitHub can't give skipped (not asked for again), a few unanswered requests at most before
//!   the load stops, and a saved stretch that leads back into itself passed over, not followed.
//! - The commits are handed on strictly oldest first ([`Io::commits`]), as the chunks come in.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

/// A boxed future, not `Send` (the page is single-threaded).
pub type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

// ------------------------------------------------------------ what's loaded

/// A commit with the files it touched (actions: 0 added, 1 changed, 2 removed; a rename is a removal
/// and an addition).
#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub sha: String,
    /// unix seconds (NaN: undated)
    pub ts: f64,
    pub author: String,
    /// the subject line
    pub msg: String,
    pub paths: Vec<String>,
    pub actions: Vec<u8>,
    /// placed there later (rebased or cherry-picked): a day older than the commit before it
    pub rebased: bool,
}

/// A commit as GitHub lists it (no files): its parents too.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Listed {
    pub sha: String,
    pub ts: f64,
    pub author: String,
    pub msg: String,
    pub parents: Vec<String>,
}

/// A commit's own answer from GitHub (its files), and whether the device had it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Files {
    pub ts: f64,
    pub author: String,
    pub paths: Vec<String>,
    pub actions: Vec<u8>,
    pub cached: bool,
}

/// What the device keeps for a stretch, or the map.
#[derive(Clone, Debug, PartialEq)]
pub enum Saved {
    /// the stretch's commits
    Commits(Vec<Commit>),
    /// the stretch in parts (each a stretch of its own), after any commits of its own (an extra root)
    Parts { adds: Vec<Listed>, parts: Vec<(String, String)> },
    /// the stretch comes commit by commit
    List,
    /// the map: boundaries from the head down, and the oldest commit
    Map { chain: Vec<String>, tail: Listed },
}

/// A compare between two commits, as the loader needs it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Compare {
    /// "ahead", "identical", "behind" or "diverged"
    pub status: String,
    pub total: Option<u32>,
    pub merge_base: Option<String>,
}

/// A request that failed: GitHub's status, if there was an answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Fail {
    pub status: Option<u16>,
    pub message: String,
}

impl Fail {
    pub fn new(status: Option<u16>, message: &str) -> Fail {
        Fail { status, message: message.to_string() }
    }
    /// no answer at all (the network, or a gateway timeout the browser can't show)
    fn unanswered(&self) -> bool {
        let m = self.message.to_lowercase();
        self.status.is_none() && (m.contains("fetch") || m.contains("network") || m.contains("load failed"))
    }
    /// the hour's requests (or the token) ran out: the load stops, to go on later (the page says
    /// so without a status: an answer with one is about the request itself)
    fn stops(&self) -> bool {
        let m = self.message.to_lowercase();
        matches!(self.status, None | Some(401) | Some(403) | Some(429)) && (m.contains("limit") || m.contains("token") || m.contains("refused"))
    }
}

/// The world outside the loader: GitHub, the device's saved copy, the clock, and whoever takes the
/// commits.
pub trait Io: 'static {
    /// A page (from 1) of the listing down from `sha` (the head when None), 100 a page, newest first;
    /// and the last page's number (from the listing's links).
    fn list(&self, sha: Option<&str>, page: u32) -> Fut<'_, Result<(Vec<Listed>, u32), Fail>>;
    /// A compare's summary (one commit listed).
    fn compare(&self, base: &str, head: &str) -> Fut<'_, Result<Compare, Fail>>;
    /// A page (from 1) of a compare's commits, 100 a page, oldest first.
    fn compare_list(&self, base: &str, head: &str, page: u32) -> Fut<'_, Result<Vec<Listed>, Fail>>;
    /// A compare as a patch, its text handed to `text` piece by piece as it arrives; given up past
    /// PATCH_MAX bytes (status 413).
    fn patch(&self, base: &str, head: &str, text: Box<dyn FnMut(&str)>) -> Fut<'_, Result<(), Fail>>;
    /// A commit's files (the device's copy if it has one).
    fn commit(&self, sha: &str) -> Fut<'_, Result<Files, Fail>>;
    fn get(&self, key: &str) -> Fut<'_, Option<Saved>>;
    fn put(&self, key: &str, value: Saved);
    fn sleep(&self, ms: u32) -> Fut<'_, ()>;
    /// The next commits, in order (oldest first).
    fn commits(&self, batch: &[Commit]);
    /// Something about the load changed (see [`Loader::progress`]).
    fn progress(&self) {}
}

// ------------------------------------------------------------ the brakes

/// default listing pages (100 commits) between boundaries for small/medium repos
pub const STEP: u32 = 3;
/// Adaptive listing pages per chunk: larger repos use bigger chunks (600–800 commits per patch
/// request, staying below GitHub's 422 "taking too long to generate" threshold on heavy repos like
/// tangency-labs/solidcore while cutting requests 2–3x).
pub fn step_for(commits: u32) -> u32 {
    if commits > 9000 {
        8
    } else if commits > 5500 {
        6
    } else {
        STEP
    }
}
pub const MAX_DEPTH: u32 = 16;
/// splits a chunk may make
pub const MAX_SPLITS: u32 = 40;
/// a refused stretch splits into about this many along its main line (ternary bisection uses half
/// the requests of 6-way splits when isolating a single giant/refused commit)
pub const PIECES: usize = 3;
/// a patch carries the code, and binary files in full: streamed with O(1) memory, so 32 MB lets
/// 600–1,000 commit chunks complete in one request without false 413 aborts
pub const PATCH_MAX: u32 = 32_000_000;
/// patches one past the size may go on from its last whole commit, before the stretch is split
pub const GOES_ON_MAX: u32 = 24;
/// a refused stretch of at most this many commits comes commit by commit (half of the old 30,
/// avoiding huge /commits/{sha} bursts while not wasting extra split layers on tiny stretches)
pub const PER_COMMIT_MAX: u32 = 15;
pub const PARTS_AT_ONCE: usize = 3;
pub const CONCURRENT: usize = 4;
/// requests that fail outright in one load before it's taken to be the network and stops
pub const UNANSWERED_MAX: u32 = 4;

/// GitHub requests a whole history should take: a map step and a patch per adaptive chunk, and a few.
pub fn estimate(commits: u32) -> u32 {
    let per = step_for(commits) * 100;
    commits.div_ceil(per).max(1) * 2 + 2
}

/// A load's budget of requests: a map step and a patch per chunk, with room for splits, and a quarter
/// commit by commit for pathological histories.
pub fn budget(commits: u32) -> u32 {
    let per = step_for(commits) * 100;
    commits.div_ceil(per).max(1) * 5 + 60 + commits.div_ceil(4)
}

// ------------------------------------------------------------ the loader

#[derive(Clone, Debug, PartialEq)]
enum ChunkState {
    Queued,
    Loading,
    Done,
}

struct Chunk {
    /// a stretch (older, newer), or the oldest commit itself
    older: String,
    newer: String,
    root: Option<Listed>,
    state: ChunkState,
    out: Rc<RefCell<Vec<Commit>>>,
    taken: usize,
    splits: Rc<Cell<u32>>,
}

/// Where a load stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    /// the map reached the oldest commit
    pub mapped: bool,
    /// all of it is in (or skipped)
    pub done: bool,
    /// about how many commits (the listing's count), and how many are in
    pub total: u32,
    pub loaded: u32,
    /// the oldest and newest commit times (0 before they're known)
    pub t0: f64,
    pub t1: f64,
    /// chunks still to come in
    pub chunks_left: u32,
    pub requests: u32,
    /// commits taken from the device (each once)
    pub from_device: u32,
    /// parts GitHub couldn't give (left out), and parts being split now
    pub skipped: u32,
    pub slow: u32,
    /// the boundaries found so far while the map is walked (its progress)
    pub mapping: u32,
    /// why the load stopped (the hour's requests, the budget, the network), if it did
    pub failed: Option<String>,
}

struct State {
    chunks: Vec<Chunk>,
    mapped: bool,
    /// the next chunk to hand on, counting down to the newest (0)
    feed_at: isize,
    loading: usize,
    budget: u32,
    spent: u32,
    over_budget: bool,
    unanswered: u32,
    skipped: u32,
    slow: u32,
    from_device: u32,
    cached_seen: HashSet<String>,
    seen: HashSet<String>,
    /// the commits handed on, in order
    order: Vec<Commit>,
    last_ts: f64,
    total: u32,
    t0: f64,
    t1: f64,
    mapping: u32,
    failed: Option<String>,
    cancelled: bool,
    /// a run (or a resume) is going
    running: bool,
    /// stretches being asked for now (another way to the same one waits, then takes what's saved)
    held: HashSet<String>,
    /// live mapping step (pages per chunk): shrinks automatically if GitHub returns 422 on a chunk
    live_step: u32,
    /// set once a top-level chunk gets HTTP 422 ("patch taking too long"): remaining top-level chunks
    /// skip the doomed full-chunk patch request and split straight into smaller parts
    heavy_diffs: bool,
}

/// A stretch held while it's asked for and its answer saved (not while its parts load: a hold never
/// waits on another, so two can't wait on each other).
struct Hold<'a, I: Io> {
    l: &'a Loader<I>,
    key: String,
}
impl<I: Io> Drop for Hold<'_, I> {
    fn drop(&mut self) {
        self.l.st.borrow_mut().held.remove(&self.key);
    }
}

/// One load of one repository's history.
pub struct Loader<I: Io> {
    pub io: I,
    /// "owner/name", lower case (the saved copy's keys)
    repo: String,
    st: RefCell<State>,
}

/// why a stretch wasn't loaded
#[derive(Debug)]
enum Stop {
    /// GitHub can't give it: left out
    Skip(String),
    /// the load stops (the hour's requests, the budget, the network)
    Halt(String),
    /// this load was dropped
    Cancelled,
}

impl Stop {
    fn from(f: Fail) -> Stop {
        if f.stops() {
            Stop::Halt(f.message)
        } else {
            Stop::Skip(f.message)
        }
    }
}

type Res<T> = Result<T, Stop>;

impl<I: Io> Loader<I> {
    pub fn new(repo: &str, io: I) -> Rc<Loader<I>> {
        Rc::new(Loader {
            io,
            repo: repo.to_lowercase(),
            st: RefCell::new(State {
                chunks: Vec::new(),
                mapped: false,
                feed_at: -1,
                loading: 0,
                budget: u32::MAX,
                spent: 0,
                over_budget: false,
                unanswered: 0,
                skipped: 0,
                slow: 0,
                from_device: 0,
                cached_seen: HashSet::new(),
                seen: HashSet::new(),
                order: Vec::new(),
                last_ts: f64::NEG_INFINITY,
                total: 0,
                t0: 0.0,
                t1: 0.0,
                mapping: 0,
                failed: None,
                cancelled: false,
                running: false,
                held: HashSet::new(),
                live_step: STEP,
                heavy_diffs: false,
            }),
        })
    }

    pub fn key(&self, older: &str, newer: &str) -> String {
        format!("range2:{}:{older}...{newer}", self.repo)
    }
    pub fn map_key(&self) -> String {
        format!("map:{}", self.repo)
    }

    /// Drops this load: whatever is on its way is ignored.
    pub fn cancel(&self) {
        self.st.borrow_mut().cancelled = true;
    }
    fn cancelled(&self) -> bool {
        self.st.borrow().cancelled
    }

    pub fn progress(&self) -> Progress {
        let s = self.st.borrow();
        let left = s.chunks.iter().filter(|c| c.state != ChunkState::Done).count() as u32;
        Progress {
            mapped: s.mapped,
            done: s.mapped && s.feed_at < 0,
            total: s.total.max(s.order.len() as u32),
            loaded: s.order.len() as u32,
            t0: s.t0,
            t1: s.t1,
            chunks_left: left,
            requests: s.spent,
            from_device: s.from_device,
            skipped: s.skipped,
            slow: s.slow,
            mapping: s.mapping,
            failed: s.failed.clone(),
        }
    }

    /// The commits handed on so far (oldest first).
    pub fn order_len(&self) -> usize {
        self.st.borrow().order.len()
    }

    // -------------------------------------------------------- requests, counted

    fn charge(&self) -> Res<()> {
        let mut s = self.st.borrow_mut();
        if s.cancelled {
            return Err(Stop::Cancelled);
        }
        if s.over_budget || s.spent >= s.budget {
            s.over_budget = true;
            return Err(Stop::Halt(format!("Stopped after {} requests: more than this history should need, so something is wrong. Nothing more will be asked for this load.", s.spent)));
        }
        s.spent += 1;
        Ok(())
    }

    /// A request that may fail for a moment (a 5xx, the network): asked again twice, after 1 s and
    /// 3 s. `f` makes the request.
    async fn retrying<'s, T, F>(&'s self, f: F) -> Result<T, Stop>
    where
        F: Fn() -> Fut<'s, Result<T, Fail>>,
    {
        let mut attempt = 0;
        loop {
            self.charge()?;
            match f().await {
                Ok(v) => return Ok(v),
                Err(e) => {
                    if self.cancelled() {
                        return Err(Stop::Cancelled);
                    }
                    let passing = e.status.is_some_and(|s| s >= 500) || e.unanswered();
                    if !passing || attempt >= 2 {
                        return Err(Stop::from(e));
                    }
                    self.io.sleep(if attempt == 0 { 1000 } else { 3000 }).await;
                    attempt += 1;
                }
            }
        }
    }

    async fn contains(&self, base: &str, head: &str) -> Res<bool> {
        if base == head {
            return Ok(true);
        }
        self.charge()?;
        match self.io.compare(base, head).await {
            Ok(c) => Ok(c.status == "ahead" || c.status == "identical"),
            Err(e) if e.status == Some(404) => Ok(false),
            Err(e) => Err(Stop::from(e)),
        }
    }

    /// A commit's files (from the device if it has them: counted), as a whole commit.
    async fn whole(&self, item: &Listed) -> Res<Commit> {
        let sha = item.sha.clone();
        let f = self.retrying(|| self.io.commit(&sha)).await;
        // (a commit from the device costs no request: the charge is given back)
        let f = f?;
        if f.cached {
            let mut s = self.st.borrow_mut();
            s.spent = s.spent.saturating_sub(1);
            if s.cached_seen.insert(sha.clone()) {
                s.from_device += 1;
            }
        }
        Ok(Commit { sha, ts: if item.ts.is_nan() { f.ts } else { item.ts }, author: if item.author.is_empty() { f.author } else { item.author.clone() }, msg: item.msg.clone(), paths: f.paths, actions: f.actions, rebased: false })
    }

    // -------------------------------------------------------- the map

    /// Walks back from `head`, a boundary every `step` pages: (the boundaries from `head` down, the
    /// oldest commit). Each boundary found is a chunk: `found(older, newer)`.
    /// Uses `first_page` (already fetched by `start()`) and GitHub's `last_page` count to avoid
    /// wasted empty-page probes on small repos and at the tail of large repos.
    async fn map_history(
        &self,
        head: &str,
        first_page: Option<(&[Listed], u32)>,
        found: &dyn Fn(&str, &str),
    ) -> Res<Option<(Vec<String>, Listed)>> {
        let mut chain = vec![head.to_string()];
        // Fast path: the whole history fit on page 1 (<= 100 commits) — zero extra map requests!
        if let Some((items, last)) = first_page {
            if last <= 1 || items.len() < 100 {
                return Ok(items.last().map(|t| (chain, t.clone())));
            }
        }
        let mut rem_pages: Option<u32> = first_page.map(|(_, last)| last);
        loop {
            let b = chain.last().unwrap().clone();
            let step = self.st.borrow().live_step.max(STEP);
            // Aim directly at the estimated last page when fewer than `step` pages remain,
            // instead of blindly requesting empty pages and scanning backwards one by one.
            let target = match rem_pages {
                Some(r) if r <= step => r.max(1),
                _ => step,
            };
            let (items, last) = self.retrying(|| self.io.list(Some(&b), target)).await?;
            if target == step && items.len() == 100 {
                let next = items[99].sha.clone();
                found(&next, &b);
                chain.push(next);
                self.st.borrow_mut().mapping = chain.len() as u32;
                self.io.progress();
                rem_pages = if last > step {
                    Some(last - step)
                } else {
                    rem_pages.and_then(|r| r.checked_sub(step)).filter(|&r| r > 0)
                };
                continue;
            }
            if let Some(t) = items.last() {
                // If we jumped directly to `target < step` and it happened to be full (100 items)
                // with more pages still behind it, keep stepping from `t`!
                if items.len() == 100 && last > target {
                    let next = t.sha.clone();
                    found(&next, &b);
                    chain.push(next);
                    self.st.borrow_mut().mapping = chain.len() as u32;
                    self.io.progress();
                    rem_pages = Some(last - target);
                    continue;
                }
                return Ok(Some((chain, t.clone())));
            }
            // Empty page (overshot the tail due to merge topology): binary search 1..target for
            // the last non-empty page instead of linear reverse scan!
            let (mut lo, mut hi) = (1u32, target);
            let mut best: Option<Listed> = None;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let (it, _) = self.retrying(|| self.io.list(Some(&b), mid)).await?;
                if let Some(t) = it.last() {
                    best = Some(t.clone());
                    if it.len() < 100 {
                        return Ok(Some((chain, t.clone())));
                    }
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            return Ok(best.map(|t| (chain, t)));
        }
    }

    // -------------------------------------------------------- a stretch

    /// Everything `newer` has that `older` hasn't, into `out` (in the patch's order, parents first):
    /// from the device, one patch, or in parts. `path`: the stretches this one is a part of (a saved
    /// part leading back to one of them is a loop, not followed).
    fn range<'a>(&'a self, older: String, newer: String, depth: u32, out: Rc<RefCell<Vec<Commit>>>, splits: Rc<Cell<u32>>, path: Rc<Vec<String>>) -> Fut<'a, Res<()>> {
        self.range_on(older, newer, depth, 0, out, splits, path)
    }

    /// [`Self::range`], `goes_on` patches after one past the size.
    #[allow(clippy::too_many_arguments)]
    fn range_on<'a>(&'a self, older: String, newer: String, depth: u32, goes_on: u32, out: Rc<RefCell<Vec<Commit>>>, splits: Rc<Cell<u32>>, path: Rc<Vec<String>>) -> Fut<'a, Res<()>> {
        Box::pin(async move {
            if older == newer {
                return Ok(());
            }
            if depth > MAX_DEPTH {
                return Err(Stop::Skip("GitHub could not make a patch for part of this history.".into()));
            }
            let key = self.key(&older, &newer);
            // (reached another way too, a merge's, and being asked for there: that answer, once it's saved)
            let saved = loop {
                while self.st.borrow().held.contains(&key) {
                    if self.cancelled() {
                        return Err(Stop::Cancelled);
                    }
                    self.io.sleep(200).await;
                }
                let saved = self.io.get(&key).await;
                if self.cancelled() {
                    return Err(Stop::Cancelled);
                }
                if !self.st.borrow().held.contains(&key) {
                    break saved;
                }
            };
            let within: Rc<Vec<String>> = Rc::new(path.iter().cloned().chain(std::iter::once(key.clone())).collect());
            match saved {
                Some(Saved::Commits(cs)) => {
                    {
                        let mut s = self.st.borrow_mut();
                        for c in &cs {
                            if s.cached_seen.insert(c.sha.clone()) {
                                s.from_device += 1;
                            }
                        }
                    }
                    out.borrow_mut().extend(cs);
                    self.io.progress();
                    return Ok(());
                }
                // (a part leading back to this stretch or one it's a part of: saved by a version that
                // could write one; passed over, and this stretch asked for again)
                Some(Saved::Parts { adds, parts }) if !parts.iter().any(|(a, b)| within.contains(&self.key(a, b))) => {
                    return self.parts(adds, parts, depth, out, splits, within).await;
                }
                Some(Saved::List) => return self.list(&older, &newer, out, Some(key)).await,
                _ => {}
            }
            self.st.borrow_mut().held.insert(key.clone());
            let hold = Hold { l: self, key: key.clone() };
            // If an earlier top-level chunk already hit GitHub 422 ("taking too long to generate"),
            // skip the doomed full-chunk patch on remaining top-level chunks and split straight away.
            if depth == 0 && goes_on == 0 && self.st.borrow().heavy_diffs {
                splits.set(splits.get() + 1);
                if splits.get() <= MAX_SPLITS {
                    self.st.borrow_mut().slow += 1;
                    self.io.progress();
                    let how = self.split_parts(&older, &newer).await;
                    self.st.borrow_mut().slow -= 1;
                    if let Some(how) = how? {
                        self.io.put(&key, how.clone());
                        return match how {
                            Saved::List => self.list(&older, &newer, out, Some(key)).await,
                            Saved::Parts { adds, parts } => {
                                drop(hold);
                                self.parts(adds, parts, depth + 1, out, splits, within).await
                            }
                            _ => Ok(()),
                        };
                    }
                }
            }
            // the patch, read as it streams in: each commit on as soon as it's whole
            let had: HashSet<String> = if goes_on > 0 { out.borrow().iter().map(|c| c.sha.clone()).collect() } else { HashSet::new() };
            let got: Rc<RefCell<Vec<Commit>>> = Rc::new(RefCell::new(Vec::new()));
            let stream = Rc::new(RefCell::new(PatchStream::new()));
            self.charge()?;
            let answer = {
                let (got, out, stream) = (got.clone(), out.clone(), stream.clone());
                self.io
                    .patch(
                        &older,
                        &newer,
                        Box::new(move |t: &str| {
                            let done = stream.borrow_mut().push(t);
                            if !done.is_empty() {
                                got.borrow_mut().extend(done.iter().cloned());
                                out.borrow_mut().extend(done);
                            }
                        }),
                    )
                    .await
            };
            if self.cancelled() {
                return Err(Stop::Cancelled);
            }
            let err = match answer {
                Ok(()) => {
                    let done = stream.borrow_mut().end();
                    got.borrow_mut().extend(done.iter().cloned());
                    out.borrow_mut().extend(done);
                    self.io.progress();
                    self.io.put(&key, Saved::Commits(got.borrow().clone()));
                    return Ok(());
                }
                Err(e) => e,
            };
            self.io.progress();
            if err.status == Some(413) {
                // Past the size: what came is kept, and the rest asked for from the last whole commit
                // on (exact: a patch gives parents before children). A commit too big by itself comes
                // by its own answer instead.
                let mut from = got.borrow().last().map(|c| c.sha.clone());
                if from.is_none() {
                    let (current, cur) = {
                        let s = stream.borrow();
                        (s.current.clone(), s.cur.clone())
                    };
                    if let Some(sha) = current {
                        let item = cur.map(|c| Listed { sha: c.sha, ts: c.ts, author: c.author, msg: clean_subject(&c.msg), parents: vec![] }).unwrap_or(Listed { sha: sha.clone(), ts: f64::NAN, ..Listed::default() });
                        let one = self.whole(&item).await?;
                        got.borrow_mut().push(one.clone());
                        out.borrow_mut().push(one);
                        from = Some(sha);
                    }
                }
                if let Some(from) = from {
                    // (everything up to `newer` came: that's the whole stretch, kept as it is; as parts
                    // the second would be empty and the first this very stretch: a loop)
                    if from == newer {
                        self.io.put(&key, Saved::Commits(got.borrow().clone()));
                        return Ok(());
                    }
                    // Going on from there is only sure to get smaller when `from` is on the way to
                    // `newer`: from a commit on a side branch, all the other branches come again,
                    // and GitHub can put two side branches each before the other (by date), so two
                    // stretches could go on from each other for ever. So it goes on only while each
                    // patch brings commits this stretch hasn't had, a few times at most, and never
                    // back into this path; else the stretch is split exactly instead (below).
                    let next = self.key(&from, &newer);
                    let new = goes_on == 0 || got.borrow().iter().any(|c| !had.contains(&c.sha));
                    if new && goes_on < GOES_ON_MAX && !within.contains(&next) {
                        self.io.put(&self.key(&older, &from), Saved::Commits(got.borrow().clone()));
                        self.io.put(&key, Saved::Parts { adds: vec![], parts: vec![(older.clone(), from.clone()), (from.clone(), newer.clone())] });
                        drop(hold);
                        return self.range_on(from, newer, depth, goes_on + 1, out, splits, within).await;
                    }
                }
            }
            // refused, or GitHub failing on it, or no answer at all (a gateway timeout, most often):
            // in smaller parts. More than a few unanswered in one load is the network: the load stops
            let unanswered = err.unanswered();
            if unanswered {
                let mut s = self.st.borrow_mut();
                s.unanswered += 1;
                if s.unanswered > UNANSWERED_MAX {
                    return Err(Stop::Halt("The network failed: GitHub could not be reached.".into()));
                }
            }
            let refused = matches!(err.status, Some(422) | Some(406) | Some(413)) || err.status.is_some_and(|s| s >= 500) || unanswered;
            // If GitHub refused a top-level chunk (e.g. 422 "taking too long to generate"), mark
            // this repo as heavy-diff so remaining top-level chunks skip doomed full-chunk patches.
            if depth == 0 && err.status == Some(422) {
                let mut s = self.st.borrow_mut();
                s.live_step = (s.live_step / 2).max(STEP);
                s.heavy_diffs = true;
            }
            let how = if err.status == Some(404) {
                // (no common ancestor: a history of its own)
                self.history_parts(&newer).await?
            } else if refused {
                splits.set(splits.get() + 1);
                if splits.get() > MAX_SPLITS {
                    return Err(Stop::Skip("GitHub could not make a patch for part of this history.".into()));
                }
                self.st.borrow_mut().slow += 1;
                self.io.progress();
                let how = self.split_parts(&older, &newer).await;
                self.st.borrow_mut().slow -= 1;
                how?
            } else {
                return Err(Stop::from(err));
            };
            let Some(how) = how else { return Err(Stop::Skip(err.message)) };
            self.io.put(&key, how.clone());
            match how {
                // (held through it: it's this stretch's own requests)
                Saved::List => self.list(&older, &newer, out, Some(key)).await,
                Saved::Parts { adds, parts } => {
                    drop(hold);
                    self.parts(adds, parts, depth + 1, out, splits, within).await
                }
                _ => Ok(()),
            }
        })
    }

    /// A stretch commit by commit: its commits (the compare's own list), each by its own request
    /// (kept on the device), and then kept as the stretch's commits.
    async fn list(&self, older: &str, newer: &str, out: Rc<RefCell<Vec<Commit>>>, key: Option<String>) -> Res<()> {
        let mut items = Vec::new();
        for page in 1..=10 {
            let cs = self.retrying(|| self.io.compare_list(older, newer, page)).await?;
            let n = cs.len();
            items.extend(cs);
            if n < 100 {
                break;
            }
        }
        // (merges have no files of their own, as in git log)
        let keep: Vec<Listed> = items.into_iter().filter(|c| c.parents.len() < 2).collect();
        let slots: RefCell<Vec<Option<Commit>>> = RefCell::new(vec![None; keep.len()]);
        let next = Cell::new(0usize);
        let first_stop: RefCell<Option<Stop>> = RefCell::new(None);
        let worker = || async {
            while next.get() < keep.len() && !self.cancelled() && first_stop.borrow().is_none() {
                let i = next.get();
                next.set(i + 1);
                match self.whole(&keep[i]).await {
                    Ok(c) => slots.borrow_mut()[i] = Some(c),
                    Err(e) => *first_stop.borrow_mut() = Some(e),
                }
            }
        };
        let n = (PARTS_AT_ONCE * 2).min(keep.len());
        join_all((0..n).map(|_| Box::pin(worker()) as Fut<'_, ()>).collect()).await;
        if let Some(e) = first_stop.into_inner() {
            return Err(e);
        }
        let got: Vec<Commit> = slots.into_inner().into_iter().flatten().collect();
        out.borrow_mut().extend(got.iter().cloned());
        self.io.progress();
        if let (Some(key), false) = (key, self.cancelled()) {
            self.io.put(&key, Saved::Commits(got));
        }
        Ok(())
    }

    /// A stretch in parts: any commits of its own first (an extra root), then each part in order
    /// (PARTS_AT_ONCE at a time: a refused part costs GitHub seconds, and those waits overlap).
    fn parts<'a>(&'a self, adds: Vec<Listed>, parts: Vec<(String, String)>, depth: u32, out: Rc<RefCell<Vec<Commit>>>, splits: Rc<Cell<u32>>, path: Rc<Vec<String>>) -> Fut<'a, Res<()>> {
        Box::pin(async move {
            for item in &adds {
                let c = self.whole(item).await?;
                out.borrow_mut().push(c);
            }
            // (the first part straight into `out`, so it streams on; the others wait their turn)
            let lists: Vec<Rc<RefCell<Vec<Commit>>>> = (0..parts.len()).map(|i| if i == 0 { out.clone() } else { Rc::new(RefCell::new(Vec::new())) }).collect();
            let next = Cell::new(0usize);
            let first_stop: RefCell<Option<Stop>> = RefCell::new(None);
            let worker = || async {
                while next.get() < parts.len() && !self.cancelled() && first_stop.borrow().is_none() {
                    let i = next.get();
                    next.set(i + 1);
                    let (a, b) = parts[i].clone();
                    if let Err(e) = self.range(a, b, depth, lists[i].clone(), splits.clone(), path.clone()).await {
                        *first_stop.borrow_mut() = Some(e);
                    }
                }
            };
            let n = PARTS_AT_ONCE.min(parts.len());
            join_all((0..n).map(|_| Box::pin(worker()) as Fut<'_, ()>).collect()).await;
            if let Some(e) = first_stop.into_inner() {
                return Err(e);
            }
            for l in lists.iter().skip(1) {
                let cs = std::mem::take(&mut *l.borrow_mut());
                out.borrow_mut().extend(cs);
            }
            Ok(())
        })
    }

    /// A whole history of its own (a branch from another root, merged in): mapped like the main one.
    async fn history_parts(&self, head: &str) -> Res<Option<Saved>> {
        let Some((chain, tail)) = self.map_history(head, None, &|_, _| {}).await? else { return Ok(None) };
        let mut bounds = vec![tail.sha.clone()];
        bounds.extend(chain.iter().rev().cloned());
        let parts = bounds.windows(2).map(|w| (w[0].clone(), w[1].clone())).collect();
        Ok(Some(Saved::Parts { adds: vec![tail], parts }))
    }

    /// A stretch too big for one patch, in exact parts: every part a range from a commit to one with
    /// it in its history, so no part takes in what came before its start.
    /// - A branch (older not in newer's history): the same commits from where it forked.
    /// - Along newer's first-parent line, which has `older` in its history for a stretch and then
    ///   doesn't: a few probes find how far, and the parts end at points on that stretch.
    /// - Newer a merge whose first parent lacks `older`: older up to the parent that has it, and the
    ///   other parents' branches against that one.
    async fn split_parts(&self, older: &str, newer: &str) -> Res<Option<Saved>> {
        self.charge()?;
        let r = match self.io.compare(older, newer).await {
            Ok(r) => r,
            Err(e) if e.status == Some(404) => return Ok(None),
            Err(e) => return Err(Stop::from(e)),
        };
        if r.status != "ahead" && r.status != "identical" {
            return Ok(r.merge_base.filter(|mb| mb != older).map(|mb| Saved::Parts { adds: vec![], parts: vec![(mb, newer.to_string())] }));
        }
        let total = r.total.unwrap_or(u32::MAX);
        if total <= PER_COMMIT_MAX {
            return Ok(Some(Saved::List));
        }
        // Fast split for large refused stretches (> 200 commits): pick up to 4 evenly-spaced
        // checkpoints (~150 commits apart) along `newer`'s history so heavy-diff stretches like
        // solidcore's 600-commit chunks (~19 MB per 100 commits) split straight to ~150-commit
        // parts in ONE step instead of cascading through multiple 10-second GitHub 422 timeouts!
        if total > 200 && total < u32::MAX {
            let want_parts = (total.div_ceil(150)).clamp(2, 4);
            let mut mids: Vec<String> = Vec::new();
            for k in 1..want_parts {
                let target_idx = (total * k) / want_parts;
                let page = target_idx / 100 + 1;
                let offset = (target_idx % 100) as usize;
                if let Ok((it, _)) = self.retrying(|| self.io.list(Some(newer), page)).await {
                    if let Some(m) = it.get(offset).or_else(|| it.last()) {
                        if m.sha != older && m.sha != newer && !mids.contains(&m.sha) {
                            mids.push(m.sha.clone());
                        }
                    }
                }
            }
            // Keep only checkpoints that strictly descend from `older` (and each other, oldest first)
            let mut chain = vec![older.to_string()];
            for m in mids.into_iter().rev() {
                if self.contains(chain.last().unwrap(), &m).await? {
                    chain.push(m);
                }
            }
            chain.push(newer.to_string());
            if chain.len() >= 3 {
                let parts: Vec<(String, String)> = chain.windows(2).map(|w| (w[0].clone(), w[1].clone())).collect();
                return Ok(Some(Saved::Parts { adds: vec![], parts }));
            }
        }
        // Fetch just enough pages along `newer`'s line to pick split points cleanly (at most 4
        // pages even on 1,000-commit chunks: splitting into 3 parts only needs the first few pages
        // or jumps directly if huge, saving 6+ listing requests per split!)
        let max_pages = (total.div_ceil(100)).clamp(1, 4);
        let mut items: Vec<Listed> = Vec::new();
        for page in 1..=max_pages {
            let (it, _) = self.retrying(|| self.io.list(Some(newer), page)).await?;
            let (n, found) = (it.len(), it.iter().any(|c| c.sha == older));
            items.extend(it);
            if n < 100 || found || items.len() as u64 > total as u64 + 1 {
                break;
            }
        }
        let by_id: HashMap<&str, &Listed> = items.iter().map(|c| (c.sha.as_str(), c)).collect();
        let mut line: Vec<String> = Vec::new();
        let mut c = by_id.get(newer).copied();
        while let Some(x) = c {
            line.push(x.sha.clone());
            c = x.parents.first().and_then(|p| by_id.get(p.as_str()).copied());
        }
        let parents_of = |sha: &str| by_id.get(sha).map(|c| c.parents.clone()).unwrap_or_default();
        // (about PIECES parts, ending at points down the line from `from` to newer)
        let along = |start: &str, from: usize| {
            let mut at: Vec<usize> = vec![from, 0];
            for i in 1..PIECES - 1 {
                at.push(from - ((i * from) as f64 / (PIECES - 1) as f64).round() as usize);
            }
            at.sort_unstable_by(|a, b| b.cmp(a));
            at.dedup();
            let mut seq = vec![start.to_string()];
            seq.extend(at.iter().map(|&i| line[i].clone()));
            let parts: Vec<(String, String)> = seq.windows(2).filter(|w| w[0] != w[1]).map(|w| (w[0].clone(), w[1].clone())).collect();
            Saved::Parts { adds: vec![], parts }
        };
        if line.is_empty() {
            return Ok(None);
        }
        if let Some(on) = line.iter().position(|s| s == older) {
            if on >= 2 {
                return Ok(Some(along(older, on)));
            }
            if on == 1 {
                let ps: Vec<(String, String)> = parents_of(newer).into_iter().skip(1).map(|q| (line[1].clone(), q)).collect();
                return Ok(if ps.is_empty() { None } else { Some(Saved::Parts { adds: vec![], parts: ps }) });
            }
        }
        // how far down the line still has `older` in its history
        let last = line.len() - 1;
        let k = if self.contains(older, &line[last]).await? {
            last
        } else {
            let (mut lo, mut hi) = (0, last);
            while hi - lo > 1 {
                let m = (lo + hi) / 2;
                if self.contains(older, &line[m]).await? {
                    lo = m;
                } else {
                    hi = m;
                }
            }
            lo
        };
        if k >= 2 {
            return Ok(Some(along(older, k)));
        }
        if k == 1 {
            return Ok(Some(Saved::Parts { adds: vec![], parts: vec![(older.to_string(), line[1].clone()), (line[1].clone(), newer.to_string())] }));
        }
        let ps = parents_of(newer);
        for p in &ps {
            if self.contains(older, p).await? {
                let mut parts = vec![(older.to_string(), p.clone())];
                parts.extend(ps.iter().filter(|q| *q != p).map(|q| (p.clone(), q.clone())));
                return Ok(Some(Saved::Parts { adds: vec![], parts }));
            }
        }
        Ok(None)
    }

    // -------------------------------------------------------- the chunks, in order

    /// Hands on what has come in, strictly oldest chunk first: each commit once, in the order its
    /// patch gave (parents first); a commit a day older than the one before it is marked rebased.
    pub fn feed(&self) {
        let mut batch: Vec<Commit> = Vec::new();
        {
            let mut s = self.st.borrow_mut();
            if !s.mapped {
                return;
            }
            while s.feed_at >= 0 {
                let i = s.feed_at as usize;
                let (new, done) = {
                    let c = &s.chunks[i];
                    let out = c.out.borrow();
                    (out[c.taken.min(out.len())..].to_vec(), c.state == ChunkState::Done)
                };
                s.chunks[i].taken += new.len();
                let mut fresh: Vec<Commit> = Vec::new();
                for mut c in new {
                    if c.ts.is_nan() || s.seen.contains(&c.sha) {
                        continue;
                    }
                    c.rebased = c.rebased || s.last_ts - c.ts > 86400.0;
                    s.last_ts = c.ts;
                    s.seen.insert(c.sha.clone());
                    fresh.push(c);
                }
                // (within what came at once, by time: a patch gives parents first, and a stable sort
                // keeps that among equal times)
                fresh.sort_by(|a, b| a.ts.partial_cmp(&b.ts).unwrap_or(std::cmp::Ordering::Equal));
                s.order.extend(fresh.iter().cloned());
                batch.extend(fresh);
                if !done {
                    break;
                }
                s.chunks[i].out = Rc::new(RefCell::new(Vec::new()));
                s.feed_at -= 1;
            }
            if s.feed_at < 0 {
                // (all in: what comes after is live, a few requests as it happens)
                s.budget = u32::MAX;
            }
        }
        if !batch.is_empty() {
            self.io.commits(&batch);
        }
        self.io.progress();
    }

    /// One chunk, whole: its commits into its `out` as they come.
    fn chunk_task(self: &Rc<Self>, i: usize) -> Fut<'static, ()> {
        let me = self.clone();
        Box::pin(async move {
            let (older, newer, root, out, splits) = {
                let mut s = me.st.borrow_mut();
                let c = &mut s.chunks[i];
                c.state = ChunkState::Loading;
                (c.older.clone(), c.newer.clone(), c.root.clone(), c.out.clone(), c.splits.clone())
            };
            let r = match root {
                Some(item) => me.whole(&item).await.map(|c| out.borrow_mut().push(c)),
                None => me.range(older.clone(), newer.clone(), 0, out.clone(), splits, Rc::new(Vec::new())).await,
            };
            let mut s = me.st.borrow_mut();
            if s.cancelled {
                return;
            }
            match r {
                Ok(()) => s.chunks[i].state = ChunkState::Done,
                Err(Stop::Cancelled) => {}
                Err(Stop::Halt(m)) => {
                    // (asked again on the next go)
                    s.chunks[i].state = ChunkState::Queued;
                    s.failed.get_or_insert(m);
                }
                Err(Stop::Skip(_)) => {
                    // (a part GitHub can't give: left out, not asked for again)
                    s.skipped += 1;
                    s.chunks[i].out = Rc::new(RefCell::new(Vec::new()));
                    s.chunks[i].taken = 0;
                    s.chunks[i].state = ChunkState::Done;
                }
            }
            s.loading -= 1;
        })
    }

    /// The next chunk to start: while the map is walked, the one it found first; once it's whole,
    /// the oldest still waiting.
    fn next_chunk(&self) -> Option<usize> {
        let mut s = self.st.borrow_mut();
        if s.failed.is_some() || s.cancelled {
            return None;
        }
        let i = if s.mapped { s.chunks.iter().rposition(|c| c.state == ChunkState::Queued) } else { s.chunks.iter().position(|c| c.state == ChunkState::Queued) }?;
        // (the chunk the order waits on, or the next, starts whatever else is downloading;
        // allow full concurrency while mapping too so large repos stream patches at max speed!)
        let urgent = s.mapped && i as isize >= s.feed_at - 1;
        if s.loading >= CONCURRENT && !urgent {
            return None;
        }
        s.chunks[i].state = ChunkState::Loading;
        s.loading += 1;
        Some(i)
    }

    fn push_chunk(&self, older: &str, newer: &str, root: Option<Listed>) {
        if root.is_none() && older == newer {
            return;
        }
        self.st.borrow_mut().chunks.push(Chunk { older: older.into(), newer: newer.into(), root, state: ChunkState::Queued, out: Rc::new(RefCell::new(Vec::new())), taken: 0, splits: Rc::new(Cell::new(0)) });
    }

    /// The whole load: the head, the map (saved, extended, or walked), then every chunk, handing the
    /// commits on in order as they come. Ends when all is in, or the load stops.
    pub async fn run(self: Rc<Self>) {
        {
            let mut s = self.st.borrow_mut();
            if s.running || s.cancelled {
                return;
            }
            s.running = true;
        }
        let r = self.clone().start().await;
        let mut s = self.st.borrow_mut();
        s.running = false;
        if let Err(Stop::Halt(m) | Stop::Skip(m)) = r {
            s.failed.get_or_insert(m);
        }
        drop(s);
        self.io.progress();
    }

    /// Carries on after a stop (the hour's requests ran out, the network): what wasn't in yet is
    /// asked for again. Not after the budget ran out (something is wrong), nor while a run goes on.
    pub async fn resume(self: Rc<Self>) {
        let mapped = {
            let mut s = self.st.borrow_mut();
            if s.running || s.cancelled || s.over_budget || s.failed.is_none() {
                return;
            }
            s.failed = None;
            s.unanswered = 0;
            if !s.mapped {
                s.chunks.clear();
                s.mapping = 0;
            }
            s.mapped
        };
        if !mapped {
            return self.run().await;
        }
        self.st.borrow_mut().running = true;
        self.io.progress();
        let mut running: Vec<Fut<'static, ()>> = Vec::new();
        Drive { loader: self.clone(), running: &mut running, walk: None }.await;
        self.st.borrow_mut().running = false;
        self.feed();
    }

    async fn start(self: Rc<Self>) -> Res<()> {
        let (items, last_page) = self.retrying(|| self.io.list(None, 1)).await?;
        let Some(head) = items.first().map(|c| c.sha.clone()) else { return Err(Stop::Halt("This repository has no commits.".into())) };
        let about = if last_page > 1 { (last_page - 1) * 100 + 50 } else { items.len() as u32 };
        let newest = items.iter().map(|c| c.ts).filter(|t| !t.is_nan()).fold(f64::NEG_INFINITY, f64::max);
        {
            let mut s = self.st.borrow_mut();
            s.budget = budget(about);
            s.total = about;
        }
        // the map: saved (extended by what's new when the old head is behind the new one), or walked
        // afresh, each chunk downloading as soon as it's found
        let saved = self.io.get(&self.map_key()).await;
        let mut map: Option<(Vec<String>, Listed)> = None;
        if let Some(Saved::Map { chain, tail }) = saved {
            if !chain.is_empty() {
                if chain[0] == head {
                    map = Some((chain, tail));
                } else if items.iter().any(|c| c.sha == chain[0]) || self.contains(&chain[0], &head).await.unwrap_or(false) {
                    let mut c = vec![head.clone()];
                    c.extend(chain);
                    map = Some((c, tail));
                }
            }
        }
        let found = {
            let me = self.clone();
            move |older: &str, newer: &str| me.push_chunk(older, newer, None)
        };
        let found_ref: &dyn Fn(&str, &str) = &found;
        let mut walk: Option<Fut<'_, Res<Option<(Vec<String>, Listed)>>>> = None;
        if let Some((chain, _)) = &map {
            for w in chain.windows(2) {
                self.push_chunk(&w[1], &w[0], None);
            }
        } else {
            let head = head.clone();
            let first = items.clone();
            self.st.borrow_mut().live_step = step_for(about);
            let me = self.clone();
            walk = Some(Box::pin(async move { me.map_history(&head, Some((&first, last_page)), found_ref).await }));
        }
        // the chunks and the walk, side by side
        // (a saved map: the chunks wait until it's known whole, so they start oldest first)
        let mut running: Vec<Fut<'static, ()>> = Vec::new();
        if walk.is_some() {
            let walked = Drive { loader: self.clone(), running: &mut running, walk: walk.as_mut() }.await;
            drop(walk);
            if let Some(r) = walked {
                map = r?;
            }
        }
        let Some((chain, tail)) = map else { return Err(Stop::Halt("This repository has no commits.".into())) };
        self.io.put(&self.map_key(), Saved::Map { chain: chain.clone(), tail: tail.clone() });
        // (the last stretch, from the oldest commit to the oldest boundary, then that commit itself)
        self.push_chunk(&tail.sha, chain.last().unwrap(), None);
        self.push_chunk(&tail.sha, &tail.sha, Some(tail.clone()));
        {
            let mut s = self.st.borrow_mut();
            if tail.ts.is_nan() {
                return Err(Stop::Halt("This repository has no dated commits.".into()));
            }
            s.mapped = true;
            s.feed_at = s.chunks.len() as isize - 1;
            s.t0 = tail.ts;
            s.t1 = newest.max(tail.ts + 60.0);
        }
        self.feed();
        Drive { loader: self.clone(), running: &mut running, walk: None }.await;
        self.feed();
        Ok(())
    }
}

/// Runs the chunks (starting them as there's room) and, while it's walked, the map, until both are
/// done: the map's result, if there was a walk.
struct Drive<'a, 'w, I: Io + 'static> {
    loader: Rc<Loader<I>>,
    running: &'a mut Vec<Fut<'static, ()>>,
    walk: Option<&'a mut Fut<'w, Res<Option<(Vec<String>, Listed)>>>>,
}

impl<I: Io + 'static> Future for Drive<'_, '_, I> {
    type Output = Option<Res<Option<(Vec<String>, Listed)>>>;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let me = &mut *self;
        loop {
            let mut progressed = false;
            if let Some(w) = me.walk.as_mut() {
                if let Poll::Ready(r) = w.as_mut().poll(cx) {
                    return Poll::Ready(Some(r));
                }
            }
            while let Some(i) = me.loader.next_chunk() {
                me.running.push(me.loader.chunk_task(i));
                progressed = true;
            }
            let mut k = 0;
            while k < me.running.len() {
                if me.running[k].as_mut().poll(cx).is_ready() {
                    drop(me.running.swap_remove(k));
                    me.loader.feed();
                    progressed = true;
                } else {
                    k += 1;
                }
            }
            if me.running.is_empty() && me.walk.is_none() && me.loader.next_chunk_peek().is_none() {
                return Poll::Ready(None);
            }
            if !progressed {
                return Poll::Pending;
            }
        }
    }
}

impl<I: Io> Loader<I> {
    /// whether a chunk is waiting to start (without starting it)
    fn next_chunk_peek(&self) -> Option<usize> {
        let s = self.st.borrow();
        if s.failed.is_some() || s.cancelled {
            return None;
        }
        s.chunks.iter().position(|c| c.state == ChunkState::Queued)
    }

    /// Commits that arrive after the load (live: new pushes), handed on in order like the rest.
    pub fn append(&self, commits: Vec<Commit>) {
        let mut batch = Vec::new();
        {
            let mut s = self.st.borrow_mut();
            for mut c in commits {
                if c.ts.is_nan() || s.seen.contains(&c.sha) {
                    continue;
                }
                c.rebased = c.rebased || s.last_ts - c.ts > 86400.0;
                s.last_ts = s.last_ts.max(c.ts);
                s.seen.insert(c.sha.clone());
                s.t1 = s.t1.max(c.ts);
                batch.push(c);
            }
            s.order.extend(batch.iter().cloned());
        }
        if !batch.is_empty() {
            self.io.commits(&batch);
        }
        self.io.progress();
    }

    /// A local repository's whole history (read on this computer): handed on at once, in time order.
    pub fn local(&self, mut commits: Vec<Commit>) {
        commits.sort_by(|a, b| a.ts.partial_cmp(&b.ts).unwrap_or(std::cmp::Ordering::Equal));
        {
            let mut s = self.st.borrow_mut();
            s.mapped = true;
            s.total = commits.len() as u32;
            s.t0 = commits.first().map_or(0.0, |c| c.ts);
            s.t1 = commits.last().map_or(0.0, |c| c.ts).max(s.t0 + 60.0);
        }
        self.append(commits);
    }
}

// ------------------------------------------------------------ the patch text

/// format-patch text, read as it streams in: `push` pieces in, and each commit comes back once it's
/// whole (the next one's header has begun, or the text has ended: `end`). `current` is the sha of
/// the commit being read (whole or not), `cur` what's read of it so far.
pub struct PatchStream {
    rest: String,
    pub cur: Option<Commit>,
    head: bool,
    field: u8,
    file: Option<PatchFile>,
    pub current: Option<String>,
    done: Vec<Commit>,
}

struct PatchFile {
    path: String,
    act: u8,
    from: Option<String>,
    to: Option<String>,
    copy: bool,
}

impl Default for PatchStream {
    fn default() -> Self {
        PatchStream::new()
    }
}

impl PatchStream {
    pub fn new() -> PatchStream {
        PatchStream { rest: String::new(), cur: None, head: false, field: 0, file: None, current: None, done: Vec::new() }
    }

    fn end_file(&mut self) {
        let (Some(f), Some(c)) = (self.file.take(), self.cur.as_mut()) else { return };
        match (f.from, f.to) {
            (Some(from), Some(to)) => {
                if f.copy {
                    c.paths.push(to);
                    c.actions.push(0);
                } else {
                    c.paths.push(from);
                    c.paths.push(to);
                    c.actions.extend([2, 0]);
                }
            }
            _ => {
                c.paths.push(f.path);
                c.actions.push(f.act);
            }
        }
    }

    fn end_commit(&mut self) {
        self.end_file();
        if let Some(mut c) = self.cur.take() {
            c.msg = clean_subject(&c.msg);
            if c.author.is_empty() {
                c.author = "unknown".into();
            }
            self.done.push(c);
        }
    }

    fn line(&mut self, l: &str) {
        if l.len() >= 46 && l.starts_with("From ") && l.as_bytes()[45] == b' ' && l[5..45].bytes().all(|b| b.is_ascii_hexdigit()) {
            self.end_commit();
            let sha = l[5..45].to_string();
            self.cur = Some(Commit { sha: sha.clone(), ts: f64::NAN, author: String::new(), msg: String::new(), paths: vec![], actions: vec![], rebased: false });
            self.current = Some(sha);
            self.head = true;
            self.field = 0;
            return;
        }
        let Some(cur) = self.cur.as_mut() else { return };
        if self.head {
            if l.is_empty() {
                self.head = false;
                return;
            }
            if l.starts_with(' ') || l.starts_with('\t') {
                if self.field == 3 {
                    cur.msg.push(' ');
                    cur.msg.push_str(l.trim_start());
                }
                return;
            }
            if let Some(v) = l.strip_prefix("From: ") {
                self.field = 1;
                let name = mime_words(v);
                let name = match name.rfind('<') {
                    Some(i) if name.trim_end().ends_with('>') => name[..i].trim_end().to_string(),
                    _ => name,
                };
                cur.author = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')).map(str::to_string).unwrap_or(name);
            } else if let Some(v) = l.strip_prefix("Date: ") {
                self.field = 2;
                cur.ts = parse_rfc2822(v).unwrap_or(f64::NAN);
            } else if let Some(v) = l.strip_prefix("Subject: ") {
                self.field = 3;
                cur.msg = v.to_string();
            } else {
                self.field = 0;
            }
            return;
        }
        if let Some(rest) = l.strip_prefix("diff --git ") {
            self.end_file();
            self.file = Some(PatchFile { path: diff_path(rest), act: 1, from: None, to: None, copy: false });
            return;
        }
        let Some(f) = self.file.as_mut() else { return };
        // (the header lines before the hunks; hunk lines all start with ' ', '+', '-', '@' or '\')
        if l.starts_with("new file mode") {
            f.act = 0;
        } else if l.starts_with("deleted file mode") {
            f.act = 2;
        } else if let Some(v) = l.strip_prefix("rename from ") {
            f.from = Some(unquote(v));
        } else if let Some(v) = l.strip_prefix("rename to ") {
            f.to = Some(unquote(v));
        } else if let Some(v) = l.strip_prefix("copy from ") {
            f.from = Some(unquote(v));
            f.copy = true;
        } else if let Some(v) = l.strip_prefix("copy to ") {
            f.to = Some(unquote(v));
            f.copy = true;
        }
    }

    /// A piece of the text in: the commits now whole.
    pub fn push(&mut self, text: &str) -> Vec<Commit> {
        self.rest.push_str(text);
        // (a line not yet whole waits for the next piece)
        if let Some(cut) = self.rest.rfind('\n') {
            let whole: String = self.rest.drain(..=cut).collect();
            for l in whole[..whole.len() - 1].split('\n') {
                self.line(l.strip_suffix('\r').unwrap_or(l));
            }
        }
        std::mem::take(&mut self.done)
    }

    /// The text has ended: the last commits.
    pub fn end(&mut self) -> Vec<Commit> {
        if !self.rest.is_empty() {
            let l = std::mem::take(&mut self.rest);
            self.line(&l);
        }
        self.end_commit();
        std::mem::take(&mut self.done)
    }
}

/// All of a format-patch text's commits, in its order.
pub fn parse_patch(text: &str) -> Vec<Commit> {
    let mut p = PatchStream::new();
    let mut out = p.push(text);
    out.extend(p.end());
    out
}

/// A subject as format-patch writes it, plain: its encoded words decoded, "[PATCH n/m] " dropped.
fn clean_subject(s: &str) -> String {
    let s = mime_words(s);
    let s = s.trim();
    let s = if s.starts_with("[PATCH") { s.find(']').map_or(s, |i| &s[i + 1..]) } else { s };
    s.trim().to_string()
}

/// A git path as a diff header writes it: bare, or "quoted" with C escapes (octal bytes).
fn unquote(s: &str) -> String {
    let Some(inner) = s.strip_prefix('"').and_then(|t| t.strip_suffix('"')) else { return s.to_string() };
    let b = inner.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' || i + 1 >= b.len() {
            out.push(b[i]);
            i += 1;
            continue;
        }
        let n = b[i + 1];
        if (b'0'..=b'7').contains(&n) {
            let oct = std::str::from_utf8(&b[i + 1..(i + 4).min(b.len())]).unwrap_or("0");
            out.push(u8::from_str_radix(oct, 8).unwrap_or(b'?'));
            i += 4;
        } else {
            out.push(match n {
                b'n' => 10,
                b't' => 9,
                b'r' => 13,
                b'a' => 7,
                b'b' => 8,
                b'f' => 12,
                b'v' => 11,
                other => other,
            });
            i += 2;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The path in `diff --git a/P b/P` (renames and copies name theirs on their own lines).
fn diff_path(rest: &str) -> String {
    if rest.ends_with('"') {
        if let Some(q) = rest.rfind(" \"") {
            let p = unquote(&rest[q + 1..]);
            return p.strip_prefix("b/").map(str::to_string).unwrap_or(p);
        }
    }
    // (a/P b/P with the same P: the space in the middle splits them, even if P has spaces)
    let n = rest.len();
    if n % 2 == 1 {
        let mid = (n - 1) / 2;
        if rest.as_bytes().get(mid) == Some(&b' ') && rest.len() > mid + 3 && rest.get(2..mid) == rest.get(mid + 3..) {
            return rest[mid + 3..].to_string();
        }
    }
    match rest.rfind(" b/") {
        Some(b) => rest[b + 3..].to_string(),
        None => rest.to_string(),
    }
}

/// RFC 2047 words (=?UTF-8?q?…?= or ?b?), as format-patch writes non-ASCII names and subjects.
fn mime_words(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("=?") {
        let after = &rest[start + 2..];
        let parts: Vec<&str> = after.splitn(4, '?').collect();
        if parts.len() < 4 || !parts[3].starts_with('=') {
            out.push_str(&rest[..start + 2]);
            rest = after;
            continue;
        }
        let (cs, enc, txt) = (parts[0], parts[1], parts[2]);
        out.push_str(&rest[..start]);
        let bytes = if enc.eq_ignore_ascii_case("b") { base64(txt) } else { q_decode(txt) };
        out.push_str(&if cs.to_ascii_lowercase().contains("8859") || cs.eq_ignore_ascii_case("latin1") { bytes.iter().map(|&b| b as char).collect() } else { String::from_utf8_lossy(&bytes).into_owned() });
        rest = &parts[3][1..];
        // (whitespace between two encoded words isn't part of the text)
        let trimmed = rest.trim_start();
        if trimmed.starts_with("=?") {
            rest = trimmed;
        }
    }
    out.push_str(rest);
    out
}

fn q_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'_' => out.push(b' '),
            b'=' => {
                if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'=');
            }
            c => out.push(c),
        }
        i += 1;
    }
    out
}

fn base64(s: &str) -> Vec<u8> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let Some(v) = val(c) else { continue };
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// An RFC 2822 date ("Tue, 3 Sep 2019 10:12:00 +0200", the day's name optional) as unix seconds.
pub fn parse_rfc2822(s: &str) -> Option<f64> {
    let s = s.trim();
    let s = s.split_once(", ").map_or(s, |(_, r)| r);
    let mut it = s.split_whitespace();
    let day: i64 = it.next()?.parse().ok()?;
    let mon = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| it.clone().next().is_some_and(|x| x.to_ascii_lowercase().starts_with(m)))? as i64 + 1;
    it.next();
    let mut year: i64 = it.next()?.parse().ok()?;
    if year < 100 {
        year += if year < 50 { 2000 } else { 1900 };
    }
    let mut hms = it.next()?.split(':').map(|x| x.parse::<i64>());
    let (h, m) = (hms.next()?.ok()?, hms.next()?.ok()?);
    let sec = hms.next().and_then(|x| x.ok()).unwrap_or(0);
    let tz = it.next().unwrap_or("+0000");
    let off = if let Some(d) = tz.strip_prefix('+').or_else(|| tz.strip_prefix('-')) {
        let v: i64 = d.parse().ok()?;
        let mins = (v / 100) * 60 + v % 100;
        if tz.starts_with('-') { -mins } else { mins }
    } else {
        0
    };
    // (days from the civil date: Howard Hinnant's algorithm)
    let (y, mm) = if mon <= 2 { (year - 1, mon + 9) } else { (year, mon - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * mm + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some((days * 86400 + h * 3600 + m * 60 + sec - off * 60) as f64)
}

// ------------------------------------------------------------ small async tools

/// All of `futs`, polled side by side, until every one is done.
pub fn join_all<'a>(futs: Vec<Fut<'a, ()>>) -> Fut<'a, ()> {
    struct JoinAll<'a>(Vec<Fut<'a, ()>>);
    impl Future for JoinAll<'_> {
        type Output = ();
        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            self.0.retain_mut(|f| f.as_mut().poll(cx).is_pending());
            if self.0.is_empty() {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        }
    }
    Box::pin(JoinAll(futs))
}

/// Runs a future to its end on this thread (natively: the tests, whose answers are all ready at once).
pub fn block_on<T>(f: impl Future<Output = T>) -> T {
    use std::task::{RawWaker, RawWakerVTable, Waker};
    fn noop(_: *const ()) {}
    fn clone(p: *const ()) -> RawWaker {
        RawWaker::new(p, &VTABLE)
    }
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
    let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
    let mut cx = Context::from_waker(&waker);
    let mut f = Box::pin(f);
    for _ in 0..10_000_000 {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
    panic!("block_on: the future never finished");
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
