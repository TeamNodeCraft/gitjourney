//! The loader against a fake GitHub: a commit graph answered the way GitHub answers (listings,
//! compares, format-patch text cut off past a size, refusals), with every request counted.

use super::*;
use std::collections::{BTreeSet, HashMap, HashSet};

struct Node {
    sha: String,
    parents: Vec<usize>,
    ts: f64,
    files: Vec<(String, u8)>,
}

#[derive(Default)]
struct Rules {
    /// a patch longer than this (bytes) is cut off there: 413
    patch_max: usize,
    /// a compare of more commits than this is refused as a patch: 422
    refuse_over: usize,
    /// every patch goes unanswered ("Failed to fetch")
    unanswered: bool,
    /// a commit's own answer fails (422)
    commit_fails: bool,
    /// a patch gives at most this many commits, then stops: 413
    patch_commits: usize,
    /// side branches in the patch in an order that depends on its base (as GitHub's, by date, can)
    any_order: bool,
    /// every answer takes this many polls to come (so loads overlap, as over the network)
    polls: u32,
}

/// `v`, after `n` polls
fn later<T: 'static>(n: u32, v: T) -> Fut<'static, T> {
    struct Later<T>(Option<T>, u32);
    impl<T> Future for Later<T> {
        type Output = T;
        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
            if self.1 == 0 {
                return Poll::Ready(self.0.take().unwrap());
            }
            self.1 -= 1;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
    impl<T> Unpin for Later<T> {}
    Box::pin(Later(Some(v), n))
}

#[derive(Default)]
struct Hub {
    nodes: Vec<Node>,
    rules: RefCell<Rules>,
    requests: Cell<u32>,
    patches: Cell<u32>,
    store: RefCell<HashMap<String, Saved>>,
    got: RefCell<Vec<Commit>>,
}

#[derive(Clone)]
struct Mock(Rc<Hub>);

fn sha(i: usize) -> String {
    format!("{:040x}", 0xabc000 + i)
}

fn rfc2822(ts: i64) -> String {
    let (days, secs) = (ts.div_euclid(86400), ts.rem_euclid(86400));
    // (civil from days: Howard Hinnant's algorithm)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][m as usize - 1];
    format!("Mon, {d} {mon} {y} {:02}:{:02}:{:02} +0000", secs / 3600, secs / 60 % 60, secs % 60)
}

impl Hub {
    fn index(&self, s: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.sha == s)
    }
    fn ancestors(&self, i: usize) -> BTreeSet<usize> {
        let mut seen = BTreeSet::new();
        let mut todo = vec![i];
        while let Some(k) = todo.pop() {
            if seen.insert(k) {
                todo.extend(&self.nodes[k].parents);
            }
        }
        seen
    }
    fn listed(&self, i: usize) -> Listed {
        let n = &self.nodes[i];
        Listed { sha: n.sha.clone(), ts: n.ts, author: format!("dev{}", i % 3), msg: format!("commit {i}"), parents: n.parents.iter().map(|&p| self.nodes[p].sha.clone()).collect() }
    }
    /// what `head` has and `base` hasn't, oldest first
    fn between(&self, base: usize, head: usize) -> Vec<usize> {
        let a = self.ancestors(base);
        self.ancestors(head).into_iter().filter(|k| !a.contains(k)).collect()
    }
    /// `items` parents first, the ready ones newest first or oldest first
    fn topo(&self, items: &[usize], newest: bool) -> Vec<usize> {
        let set: HashSet<usize> = items.iter().copied().collect();
        let mut done: HashSet<usize> = HashSet::new();
        let mut out = Vec::new();
        while out.len() < items.len() {
            let ready = items.iter().copied().filter(|k| !done.contains(k) && self.nodes[*k].parents.iter().all(|p| !set.contains(p) || done.contains(p)));
            let k = if newest { ready.max() } else { ready.min() }.unwrap();
            done.insert(k);
            out.push(k);
        }
        out
    }
    fn patch_text(&self, items: &[usize]) -> String {
        let mut t = String::new();
        let items: Vec<usize> = items.iter().copied().filter(|&k| self.nodes[k].parents.len() < 2).collect();
        for (j, &k) in items.iter().enumerate() {
            let n = &self.nodes[k];
            t += &format!("From {} Mon Sep 17 00:00:00 2001\nFrom: dev{} <d@x.org>\nDate: {}\nSubject: [PATCH {}/{}] commit {k}\n\n---\n", n.sha, k % 3, rfc2822(n.ts as i64), j + 1, items.len());
            for (p, a) in &n.files {
                t += &format!("diff --git a/{p} b/{p}\n");
                t += match a {
                    0 => "new file mode 100644\n",
                    2 => "deleted file mode 100644\n",
                    _ => "",
                };
                t += &format!("--- a/{p}\n+++ b/{p}\n@@ -1 +1 @@\n-old\n+new {}\n", "x".repeat(200));
            }
            t += "-- \n2.40.0\n\n";
        }
        t
    }
}

impl Io for Mock {
    fn list(&self, from: Option<&str>, page: u32) -> Fut<'_, Result<(Vec<Listed>, u32), Fail>> {
        let h = &self.0;
        h.requests.set(h.requests.get() + 1);
        let head = match from {
            None => h.nodes.len() - 1,
            Some(s) => match h.index(s) {
                Some(i) => i,
                None => return later(self.0.rules.borrow().polls, Err(Fail::new(Some(404), "No commit"))),
            },
        };
        let mut all: Vec<usize> = h.ancestors(head).into_iter().collect();
        all.sort_by(|a, b| b.cmp(a));
        let last = all.len().div_ceil(100).max(1) as u32;
        let items = all.iter().skip((page as usize - 1) * 100).take(100).map(|&k| h.listed(k)).collect();
        later(self.0.rules.borrow().polls, Ok((items, last)))
    }
    fn compare(&self, base: &str, head: &str) -> Fut<'_, Result<Compare, Fail>> {
        let h = &self.0;
        h.requests.set(h.requests.get() + 1);
        let (Some(b), Some(n)) = (h.index(base), h.index(head)) else { return later(self.0.rules.borrow().polls, Err(Fail::new(Some(404), "Not Found"))) };
        let (ab, an) = (h.ancestors(b), h.ancestors(n));
        let status = if b == n {
            "identical"
        } else if an.contains(&b) {
            "ahead"
        } else if ab.contains(&n) {
            "behind"
        } else {
            "diverged"
        };
        let merge_base = ab.intersection(&an).max().map(|&k| h.nodes[k].sha.clone());
        let total = an.difference(&ab).count() as u32;
        later(self.0.rules.borrow().polls, Ok(Compare { status: status.into(), total: Some(total), merge_base }))
    }
    fn compare_list(&self, base: &str, head: &str, page: u32) -> Fut<'_, Result<Vec<Listed>, Fail>> {
        let h = &self.0;
        h.requests.set(h.requests.get() + 1);
        let (Some(b), Some(n)) = (h.index(base), h.index(head)) else { return later(self.0.rules.borrow().polls, Err(Fail::new(Some(404), "Not Found"))) };
        let items = h.between(b, n).into_iter().skip((page as usize - 1) * 100).take(100).map(|k| h.listed(k)).collect();
        later(self.0.rules.borrow().polls, Ok(items))
    }
    fn patch(&self, base: &str, head: &str, mut text: Box<dyn FnMut(&str)>) -> Fut<'_, Result<(), Fail>> {
        let h = &self.0;
        h.requests.set(h.requests.get() + 1);
        h.patches.set(h.patches.get() + 1);
        let r = h.rules.borrow();
        let res = (|| {
            if r.unanswered {
                return Err(Fail::new(None, "Failed to fetch"));
            }
            let (Some(b), Some(n)) = (h.index(base), h.index(head)) else { return Err(Fail::new(Some(404), "Not Found")) };
            let mut items = h.between(b, n);
            if r.any_order {
                items = h.topo(&items, b % 2 == 0);
            }
            if r.patch_commits > 0 && items.iter().filter(|&&k| h.nodes[k].parents.len() < 2).count() > r.patch_commits {
                let whole: Vec<usize> = items.iter().copied().filter(|&k| h.nodes[k].parents.len() < 2).take(r.patch_commits + 1).collect();
                let t = h.patch_text(&whole);
                // (the last one cut off partway)
                text(&t[..t.len() - 40]);
                return Err(Fail::new(Some(413), "Too big"));
            }
            if r.refuse_over > 0 && items.len() > r.refuse_over {
                return Err(Fail::new(Some(422), "Server Error: too big"));
            }
            let t = h.patch_text(&items);
            // (in pieces, as a stream comes, cut at the size)
            let max = if r.patch_max > 0 { r.patch_max } else { usize::MAX };
            let mut at = 0;
            while at < t.len() {
                let end = (at + 997).min(t.len());
                if end > max {
                    return Err(Fail::new(Some(413), "Too big"));
                }
                text(&t[at..end]);
                at = end;
            }
            Ok(())
        })();
        later(self.0.rules.borrow().polls, res)
    }
    fn commit(&self, s: &str) -> Fut<'_, Result<Files, Fail>> {
        let h = &self.0;
        h.requests.set(h.requests.get() + 1);
        if h.rules.borrow().commit_fails {
            return later(self.0.rules.borrow().polls, Err(Fail::new(Some(422), "Unprocessable")));
        }
        let Some(i) = h.index(s) else { return later(self.0.rules.borrow().polls, Err(Fail::new(Some(404), "No commit"))) };
        let n = &h.nodes[i];
        later(self.0.rules.borrow().polls, Ok(Files { ts: n.ts, author: format!("dev{}", i % 3), paths: n.files.iter().map(|f| f.0.clone()).collect(), actions: n.files.iter().map(|f| f.1).collect(), cached: false }))
    }
    fn get(&self, key: &str) -> Fut<'_, Option<Saved>> {
        later(self.0.rules.borrow().polls, self.0.store.borrow().get(key).cloned())
    }
    fn put(&self, key: &str, value: Saved) {
        self.0.store.borrow_mut().insert(key.to_string(), value);
    }
    fn sleep(&self, _: u32) -> Fut<'_, ()> {
        later(self.0.rules.borrow().polls, ())
    }
    fn commits(&self, batch: &[Commit]) {
        self.0.got.borrow_mut().extend(batch.iter().cloned());
    }
}

/// A history of `n` commits on one line, a minute apart, each touching a file or two; every
/// `branch_every`, a side branch of three commits merged back.
fn graph(n: usize, branch_every: usize) -> Hub {
    let mut nodes: Vec<Node> = Vec::new();
    let mut main = 0usize;
    for i in 0..n {
        let ts = 1_600_000_000.0 + (nodes.len() * 60) as f64;
        let files = vec![(format!("src/f{}.rs", i % 37), if i < 37 { 0 } else { 1 }), (format!("docs/d{}.md", i % 5), 1)];
        let parents = if nodes.is_empty() { vec![] } else { vec![main] };
        nodes.push(Node { sha: sha(nodes.len()), parents, ts, files });
        main = nodes.len() - 1;
        if branch_every > 0 && i > 0 && i % branch_every == 0 {
            let fork = main;
            let mut tip = fork;
            for b in 0..3 {
                let ts = 1_600_000_000.0 + (nodes.len() * 60) as f64;
                nodes.push(Node { sha: sha(nodes.len()), parents: vec![tip], ts, files: vec![(format!("branch/{i}-{b}.txt"), 0)] });
                tip = nodes.len() - 1;
            }
            // (a commit on main meanwhile, then the merge)
            let ts = 1_600_000_000.0 + (nodes.len() * 60) as f64;
            nodes.push(Node { sha: sha(nodes.len()), parents: vec![fork], ts, files: vec![(format!("main/{i}.txt"), 0)] });
            let m = nodes.len() - 1;
            let ts = 1_600_000_000.0 + (nodes.len() * 60) as f64;
            nodes.push(Node { sha: sha(nodes.len()), parents: vec![m, tip], ts, files: vec![] });
            main = nodes.len() - 1;
        }
    }
    Hub { nodes, ..Hub::default() }
}

fn load(hub: &Rc<Hub>) -> Progress {
    hub.got.borrow_mut().clear();
    hub.requests.set(0);
    let l = Loader::new("Owner/Repo", Mock(hub.clone()));
    block_on(l.clone().run());
    l.progress()
}

/// every commit with files (merges have none), each exactly once, oldest first
fn check_all(hub: &Hub) {
    let got = hub.got.borrow();
    let shas: Vec<&str> = got.iter().map(|c| c.sha.as_str()).collect();
    let unique: HashSet<&str> = shas.iter().copied().collect();
    assert_eq!(unique.len(), shas.len(), "a commit came twice");
    let want: HashSet<&str> = hub.nodes.iter().filter(|n| n.parents.len() < 2).map(|n| n.sha.as_str()).collect();
    let missing: Vec<&&str> = want.iter().filter(|s| !unique.contains(**s)).collect();
    assert!(missing.is_empty(), "{} commits missing, e.g. {:?}", missing.len(), missing.first());
    assert_eq!(unique.len(), want.len());
    for w in got.windows(2) {
        // (a branch merged across a chunk's boundary comes after it: minutes out, not a day)
        assert!(w[0].ts - w[1].ts < 86400.0 || w[1].rebased, "out of order: {} then {}", w[0].sha, w[1].sha);
    }
    for c in got.iter() {
        let n = &hub.nodes[hub.index(&c.sha).unwrap()];
        let paths: Vec<String> = n.files.iter().map(|f| f.0.clone()).collect();
        assert_eq!(c.paths, paths, "{}'s files", c.sha);
        assert_eq!(c.ts, n.ts);
    }
}

#[test]
fn a_line_loads_whole_in_few_requests_then_from_the_device() {
    let hub = Rc::new(graph(1000, 0));
    let p = load(&hub);
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
    // (a head listing, a map step and a patch per 300, the oldest commit's own answer)
    assert!(hub.requests.get() <= estimate(1000) + 4, "{} requests", hub.requests.get());
    let p = load(&hub);
    assert!(p.done);
    check_all(&hub);
    assert!(hub.requests.get() <= 2, "again: {} requests", hub.requests.get());
    assert_eq!(p.from_device as usize, hub.got.borrow().len() - 1);
}

#[test]
fn merges_and_branches_come_once_each() {
    let hub = Rc::new(graph(700, 9));
    let p = load(&hub);
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
}

#[test]
fn new_commits_extend_the_saved_map() {
    let mut g = graph(800, 0);
    let all: Vec<Node> = g.nodes.drain(650..).collect();
    let hub = Rc::new(g);
    load(&hub);
    check_all(&hub);
    let mut g = Rc::try_unwrap(hub).ok().unwrap();
    g.nodes.extend(all);
    let hub = Rc::new(g);
    let p = load(&hub);
    assert!(p.done, "{p:?}");
    check_all(&hub);
    assert!(hub.requests.get() <= 4, "the new 150: {} requests", hub.requests.get());
}

#[test]
fn a_patch_past_the_size_goes_on_from_its_last_whole_commit() {
    let hub = Rc::new(graph(600, 11));
    hub.rules.borrow_mut().patch_max = 40_000;
    let p = load(&hub);
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
    let first = hub.requests.get();
    // (all of it saved: again, without a patch)
    hub.patches.set(0);
    load(&hub);
    check_all(&hub);
    assert_eq!(hub.patches.get(), 0, "asked again after {first}");
}

#[test]
fn a_commit_too_big_alone_comes_by_its_own_answer() {
    let hub = Rc::new(graph(40, 0));
    // (smaller than one commit's text)
    hub.rules.borrow_mut().patch_max = 500;
    let p = load(&hub);
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
    assert!(hub.requests.get() < 200, "{} requests", hub.requests.get());
}

#[test]
fn a_refused_stretch_splits_into_exact_parts() {
    let hub = Rc::new(graph(900, 13));
    hub.rules.borrow_mut().refuse_over = 70;
    let p = load(&hub);
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
    let n = hub.requests.get();
    assert!(n <= budget(hub.nodes.len() as u32), "{n} requests");
    hub.patches.set(0);
    load(&hub);
    check_all(&hub);
    assert_eq!(hub.patches.get(), 0);
}

#[test]
fn a_saved_stretch_leading_back_into_itself_is_not_followed() {
    let hub = Rc::new(graph(500, 0));
    load(&hub);
    // (as an older version could save: a stretch whose part is itself)
    let keys: Vec<String> = hub.store.borrow().keys().filter(|k| k.starts_with("range2:")).cloned().collect();
    for k in &keys {
        let (a, b) = k.rsplit(':').next().unwrap().split_once("...").unwrap();
        hub.store.borrow_mut().insert(k.clone(), Saved::Parts { adds: vec![], parts: vec![(a.into(), b.into())] });
    }
    let p = load(&hub);
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
    assert!(hub.requests.get() <= estimate(500) + 4, "{} requests", hub.requests.get());
}

#[test]
fn no_answers_stop_the_load_after_a_few() {
    let hub = Rc::new(graph(3000, 0));
    hub.rules.borrow_mut().unanswered = true;
    let p = load(&hub);
    assert!(p.failed.is_some(), "{p:?}");
    assert!(!p.done);
    assert!(hub.patches.get() <= 3 * (UNANSWERED_MAX + 2) + 3 * CONCURRENT as u32, "{} patches", hub.patches.get());
    assert!(hub.requests.get() < 200, "{} requests", hub.requests.get());
}

#[test]
fn nothing_given_still_ends_within_the_budget() {
    let hub = Rc::new(graph(2000, 7));
    {
        let mut r = hub.rules.borrow_mut();
        r.refuse_over = 1;
        r.commit_fails = true;
    }
    let p = load(&hub);
    assert!(hub.requests.get() <= budget(2000) + 2, "{} requests", hub.requests.get());
    assert!(p.failed.is_some() || p.skipped > 0, "{p:?}");
}

#[test]
fn live_commits_append_in_order() {
    let hub = Rc::new(graph(120, 0));
    let l = Loader::new("o/r", Mock(hub.clone()));
    block_on(l.clone().run());
    let n = hub.got.borrow().len();
    let last = hub.got.borrow().last().unwrap().clone();
    let mut new = last.clone();
    new.sha = "f".repeat(40);
    new.ts += 30.0;
    l.append(vec![new.clone(), last]);
    assert_eq!(hub.got.borrow().len(), n + 1);
    assert_eq!(l.progress().loaded as usize, n + 1);
}

#[test]
fn patch_text_reads_renames_quotes_and_encoded_words() {
    let t = "From 0123456789abcdef0123456789abcdef01234567 Mon Sep 17 00:00:00 2001\n\
From: =?UTF-8?q?J=C3=B6rg=20M?= <j@x.de>\n\
Date: Tue, 3 Sep 2019 10:12:00 +0200\n\
Subject: [PATCH 1/2] =?UTF-8?q?Fix=20na=C3=AFve?=\n\x20wrapped subject\n\
\n\
---\n\
diff --git a/old name.txt b/new name.txt\n\
similarity index 90%\n\
rename from old name.txt\n\
rename to new name.txt\n\
diff --git \"a/caf\\303\\251.md\" \"b/caf\\303\\251.md\"\n\
new file mode 100644\n\
--- /dev/null\n\
+++ \"b/caf\\303\\251.md\"\n\
@@ -0,0 +1 @@\n\
+diff --git a/not b/a-file\n\
diff --git a/a b/c.txt b/a b/c.txt\n\
deleted file mode 100644\n\
From fedcba9876543210fedcba9876543210fedcba98 Mon Sep 17 00:00:00 2001\n\
From: \"Plain, Name\" <p@x>\n\
Date: Thu, 1 Jan 1970 00:01:00 +0000\n\
Subject: [PATCH 2/2] second\n\
\n\
diff --git a/x b/x\n";
    // (in awkward pieces)
    let mut p = PatchStream::new();
    let mut out = Vec::new();
    let chars: Vec<char> = t.chars().collect();
    for piece in chars.chunks(7) {
        out.extend(p.push(&piece.iter().collect::<String>()));
    }
    out.extend(p.end());
    let all = parse_patch(t);
    assert_eq!(out, all);
    assert_eq!(all.len(), 2);
    let a = &all[0];
    assert_eq!(a.author, "Jörg M");
    assert_eq!(a.msg, "Fix naïve wrapped subject");
    assert_eq!(a.ts, 1567498320.0);
    assert_eq!(a.paths, vec!["old name.txt", "new name.txt", "café.md", "a b/c.txt"]);
    assert_eq!(a.actions, vec![2, 0, 0, 2]);
    let b = &all[1];
    assert_eq!((b.author.as_str(), b.ts, b.msg.as_str()), ("Plain, Name", 60.0, "second"));
    assert_eq!(b.paths, vec!["x"]);
    assert_eq!(parse_rfc2822("3 Sep 2019 10:12:00 +0200"), Some(1567498320.0));
}

#[test]
fn a_load_stopped_by_the_hour_carries_on_where_it_was() {
    let hub = Rc::new(graph(1500, 0));
    // (the hour runs out: every patch refused as a rate limit)
    hub.rules.borrow_mut().refuse_over = 0;
    struct Limit(Mock, Cell<u32>);
    impl Io for Limit {
        fn list(&self, s: Option<&str>, p: u32) -> Fut<'_, Result<(Vec<Listed>, u32), Fail>> { self.0.list(s, p) }
        fn compare(&self, b: &str, h: &str) -> Fut<'_, Result<Compare, Fail>> { self.0.compare(b, h) }
        fn compare_list(&self, b: &str, h: &str, p: u32) -> Fut<'_, Result<Vec<Listed>, Fail>> { self.0.compare_list(b, h, p) }
        fn patch(&self, b: &str, h: &str, t: Box<dyn FnMut(&str)>) -> Fut<'_, Result<(), Fail>> {
            if self.1.get() == 0 {
                return Box::pin(std::future::ready(Err(Fail::new(None, "GitHub API rate limit reached (5,000/hour)."))));
            }
            self.1.set(self.1.get() - 1);
            self.0.patch(b, h, t)
        }
        fn commit(&self, s: &str) -> Fut<'_, Result<Files, Fail>> { self.0.commit(s) }
        fn get(&self, k: &str) -> Fut<'_, Option<Saved>> { self.0.get(k) }
        fn put(&self, k: &str, v: Saved) { self.0.put(k, v) }
        fn sleep(&self, ms: u32) -> Fut<'_, ()> { self.0.sleep(ms) }
        fn commits(&self, b: &[Commit]) { self.0.commits(b) }
    }
    let l = Loader::new("o/r", Limit(Mock(hub.clone()), Cell::new(2)));
    block_on(l.clone().run());
    let p = l.progress();
    assert!(p.failed.as_deref().is_some_and(|m| m.contains("rate limit")), "{p:?}");
    assert!(!p.done);
    let before = hub.patches.get();
    l.io.1.set(100);
    block_on(l.clone().resume());
    let p = l.progress();
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
    // (only what hadn't come: 6 chunks in all, 2 in before)
    assert_eq!(hub.patches.get() - before, 4);
}

/// Two side branches, merged: a patch from one's commit has the other's, and the other way round.
fn two_branches(n: usize) -> Hub {
    let mut nodes = vec![Node { sha: sha(0), parents: vec![], ts: 1_600_000_000.0, files: vec![("a".into(), 0)] }];
    let mut tips = [0usize, 0usize];
    for i in 0..n {
        for (b, tip) in tips.iter_mut().enumerate() {
            let k = nodes.len();
            nodes.push(Node { sha: sha(k), parents: vec![*tip], ts: 1_600_000_000.0 + (k * 60) as f64, files: vec![(format!("b{b}/f{i}"), 0)] });
            *tip = k;
        }
    }
    let k = nodes.len();
    nodes.push(Node { sha: sha(k), parents: vec![tips[0], tips[1]], ts: 1_600_000_000.0 + (k * 60) as f64, files: vec![] });
    Hub { nodes, ..Hub::default() }
}

#[test]
fn going_on_past_the_size_never_bounces_between_side_branches() {
    let hub = Rc::new(two_branches(60));
    {
        let mut r = hub.rules.borrow_mut();
        r.patch_commits = 7;
        r.any_order = true;
    }
    // (and what an older version saved: two stretches each going on from the other)
    let (x, c, top) = (sha(21), sha(22), sha(hub.nodes.len() - 1));
    let key = |a: &str, b: &str| format!("range2:o/r:{a}...{b}");
    hub.store.borrow_mut().insert(key(&x, &top), Saved::Parts { adds: vec![], parts: vec![(x.clone(), c.clone()), (c.clone(), top.clone())] });
    hub.store.borrow_mut().insert(key(&c, &top), Saved::Parts { adds: vec![], parts: vec![(c.clone(), x.clone()), (x.clone(), top.clone())] });
    let p = load(&hub);
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
    assert!(hub.requests.get() < 80, "{} requests", hub.requests.get());
}

#[test]
fn a_stretch_reached_two_ways_at_once_is_asked_for_once() {
    let hub = Rc::new(graph(900, 0));
    load(&hub);
    hub.rules.borrow_mut().polls = 3;
    let chunks: Vec<(String, String)> = hub.store.borrow().keys().filter(|k| k.starts_with("range2:")).map(|k| {
        let (a, b) = k.rsplit(':').next().unwrap().split_once("...").unwrap();
        (a.to_string(), b.to_string())
    }).collect();
    assert!(chunks.len() >= 3, "{chunks:?}");
    // (two that download side by side: the oldest go first)
    let mut chunks = chunks;
    chunks.sort_by_key(|(a, _)| hub.index(a).unwrap());
    // (two chunks saved as parts, each with the same part as well: as an older version could save)
    let at = |s: &str| hub.index(s).unwrap();
    let (a, b) = chunks[1].clone();
    let (c, d) = chunks[2].clone();
    let (m, n) = (sha((at(&a) + at(&b)) / 2), sha((at(&c) + at(&d)) / 2));
    let shared = (m.clone(), b.clone());
    let mut st = hub.store.borrow_mut();
    st.retain(|k, _| !k.starts_with("range2:"));
    st.insert(format!("range2:owner/repo:{a}...{b}"), Saved::Parts { adds: vec![], parts: vec![(a.clone(), m.clone()), shared.clone()] });
    st.insert(format!("range2:owner/repo:{c}...{d}"), Saved::Parts { adds: vec![], parts: vec![(c.clone(), n.clone()), (n.clone(), d.clone()), shared.clone()] });
    drop(st);
    let asked = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
    struct Count(Mock, Rc<RefCell<Vec<(String, String)>>>);
    impl Io for Count {
        fn list(&self, s: Option<&str>, p: u32) -> Fut<'_, Result<(Vec<Listed>, u32), Fail>> { self.0.list(s, p) }
        fn compare(&self, b: &str, h: &str) -> Fut<'_, Result<Compare, Fail>> { self.0.compare(b, h) }
        fn compare_list(&self, b: &str, h: &str, p: u32) -> Fut<'_, Result<Vec<Listed>, Fail>> { self.0.compare_list(b, h, p) }
        fn patch(&self, b: &str, h: &str, t: Box<dyn FnMut(&str)>) -> Fut<'_, Result<(), Fail>> {
            self.1.borrow_mut().push((b.to_string(), h.to_string()));
            self.0.patch(b, h, t)
        }
        fn commit(&self, s: &str) -> Fut<'_, Result<Files, Fail>> { self.0.commit(s) }
        fn get(&self, k: &str) -> Fut<'_, Option<Saved>> { self.0.get(k) }
        fn put(&self, k: &str, v: Saved) { self.0.put(k, v) }
        fn sleep(&self, ms: u32) -> Fut<'_, ()> { self.0.sleep(ms) }
        fn commits(&self, b: &[Commit]) { self.0.commits(b) }
    }
    hub.got.borrow_mut().clear();
    let l = Loader::new("Owner/Repo", Count(Mock(hub.clone()), asked.clone()));
    block_on(l.clone().run());
    let p = l.progress();
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
    let times = asked.borrow().iter().filter(|x| **x == shared).count();
    assert_eq!(times, 1, "asked {times} times: {:?}", asked.borrow());
}

#[test]
fn large_repo_loads_under_unauthenticated_limit() {
    // Simulates a ~6,650-commit repo (like makepad/relax): adaptive step_for(6650) = 6
    // should map & load the entire history in ~26 requests (well under GitHub's 60/hr limit!).
    let hub = Rc::new(graph(6650, 0));
    let p = load(&hub);
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
    let reqs = hub.requests.get();
    assert!(reqs <= 30, "large repo took {reqs} requests (expected <= 30)");
}

#[test]
fn small_repo_has_zero_wasted_map_requests() {
    let hub = Rc::new(graph(60, 0));
    let p = load(&hub);
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
    // 1 head list + 1 patch + 1 root commit = 3 requests total!
    let reqs = hub.requests.get();
    assert!(reqs <= 3, "60-commit repo took {reqs} requests (expected <= 3)");
}

#[test]
fn a_heavy_diff_repo_splits_its_chunks_up_front() {
    // (as tangency-labs/solidcore: big diffs, so GitHub refuses (422) any patch of more than a
    // couple of hundred commits; once one chunk is refused, the rest split before asking)
    let hub = Rc::new(graph(3000, 17));
    {
        let mut r = hub.rules.borrow_mut();
        r.refuse_over = 180;
        r.polls = 2;
    }
    let p = load(&hub);
    assert!(p.done && p.failed.is_none(), "{p:?}");
    check_all(&hub);
    let (reqs, patches) = (hub.requests.get(), hub.patches.get());
    eprintln!("heavy-diff repo: {reqs} requests, {patches} patches");
    assert!(reqs <= budget(hub.nodes.len() as u32), "{reqs} requests");
    // (again: all from the device, no patch)
    hub.patches.set(0);
    load(&hub);
    check_all(&hub);
    assert_eq!(hub.patches.get(), 0);
}
