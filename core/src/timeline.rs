//! A project's timeline from GitHub's per-contributor weekly stats
//! (`GET /repos/{owner}/{repo}/stats/contributors`), packed by the page as u32s:
//! for each contributor, for each week, `[commits, additions, deletions]`.
//!
//! Out: per-week totals (commits, churn, active contributors, a trailing 4-week mean, the running
//! total) and per-contributor totals ranked by commits, with the weeks they were first and last
//! active.

/// u32s per contributor-week in the packed input: commits, additions, deletions.
pub const FIELDS: usize = 3;
/// Weeks in the trailing mean (`Week::smooth`).
pub const SMOOTH_WEEKS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Week {
    pub commits: u32,
    pub additions: u64,
    pub deletions: u64,
    /// contributors with at least one commit that week
    pub active: u32,
    /// mean commits over this week and the SMOOTH_WEEKS - 1 before it
    pub smooth: f32,
    /// commits up to and including this week
    pub cumulative: u64,
    /// lines added minus lines removed up to and including this week: the size of the code
    /// (of the top authors GitHub's stats list) over time
    pub net_lines: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Contributor {
    /// position in the input
    pub index: u32,
    pub commits: u64,
    pub additions: u64,
    pub deletions: u64,
    /// first and last week with a commit (None: no commits)
    pub first: Option<u32>,
    pub last: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub weeks: Vec<Week>,
    /// ranked: most commits first, ties in input order
    pub contributors: Vec<Contributor>,
    /// the week with the most commits (the earliest of ties); None: no commits at all
    pub busiest: Option<usize>,
    pub first_active: Option<usize>,
    pub last_active: Option<usize>,
}

/// None when `data` is not `n_weeks * n_contrib * FIELDS` long.
pub fn build(n_weeks: usize, n_contrib: usize, data: &[u32]) -> Option<Timeline> {
    if Some(data.len()) != n_weeks.checked_mul(n_contrib).and_then(|n| n.checked_mul(FIELDS)) {
        return None;
    }
    let mut weeks = vec![Week::default(); n_weeks];
    let mut contributors = Vec::with_capacity(n_contrib);
    for c in 0..n_contrib {
        let row = &data[c * n_weeks * FIELDS..(c + 1) * n_weeks * FIELDS];
        let mut s = Contributor { index: c as u32, ..Default::default() };
        for (w, f) in row.chunks_exact(FIELDS).enumerate() {
            let (commits, additions, deletions) = (f[0], f[1] as u64, f[2] as u64);
            let week = &mut weeks[w];
            week.commits = week.commits.saturating_add(commits);
            week.additions += additions;
            week.deletions += deletions;
            if commits > 0 {
                week.active += 1;
                s.first.get_or_insert(w as u32);
                s.last = Some(w as u32);
            }
            s.commits += commits as u64;
            s.additions += additions;
            s.deletions += deletions;
        }
        contributors.push(s);
    }
    contributors.sort_by(|a, b| b.commits.cmp(&a.commits).then(a.index.cmp(&b.index)));

    let (mut running, mut window, mut net) = (0u64, 0u64, 0i64);
    for w in 0..n_weeks {
        let commits = weeks[w].commits as u64;
        running += commits;
        net += weeks[w].additions as i64 - weeks[w].deletions as i64;
        weeks[w].net_lines = net;
        window += commits;
        if w >= SMOOTH_WEEKS {
            window -= weeks[w - SMOOTH_WEEKS].commits as u64;
        }
        weeks[w].cumulative = running;
        weeks[w].smooth = window as f32 / (w + 1).min(SMOOTH_WEEKS) as f32;
    }
    let mut busiest = None;
    for (w, week) in weeks.iter().enumerate() {
        if week.commits > 0 && busiest.map_or(true, |b: usize| week.commits > weeks[b].commits) {
            busiest = Some(w);
        }
    }
    let first_active = weeks.iter().position(|w| w.commits > 0);
    let last_active = weeks.iter().rposition(|w| w.commits > 0);
    Some(Timeline { weeks, contributors, busiest, first_active, last_active })
}

/// f64s in the encoded header, then per week, then per contributor.
pub const HEADER: usize = 8;
pub const WEEK_FIELDS: usize = 7;
pub const CONTRIB_FIELDS: usize = 6;

impl Timeline {
    /// The flat form the page reads (all f64; -1 for None):
    /// header `[busiest, first_active, last_active, max_commits, max_additions, max_deletions,
    /// max_active, total_commits]`, then per week `[commits, additions, deletions, active, smooth,
    /// cumulative, net_lines]`, then per ranked contributor `[index, commits, additions, deletions, first, last]`.
    pub fn encode(&self, out: &mut Vec<f64>) {
        let opt = |o: Option<usize>| o.map_or(-1.0, |v| v as f64);
        let max = |f: fn(&Week) -> f64| self.weeks.iter().map(f).fold(0.0, f64::max);
        out.clear();
        out.reserve(HEADER + self.weeks.len() * WEEK_FIELDS + self.contributors.len() * CONTRIB_FIELDS);
        out.extend([
            opt(self.busiest),
            opt(self.first_active),
            opt(self.last_active),
            max(|w| w.commits as f64),
            max(|w| w.additions as f64),
            max(|w| w.deletions as f64),
            max(|w| w.active as f64),
            self.weeks.last().map_or(0.0, |w| w.cumulative as f64),
        ]);
        for w in &self.weeks {
            out.extend([w.commits as f64, w.additions as f64, w.deletions as f64, w.active as f64, w.smooth as f64, w.cumulative as f64, w.net_lines as f64]);
        }
        for c in &self.contributors {
            let o = |v: Option<u32>| v.map_or(-1.0, |v| v as f64);
            out.extend([c.index as f64, c.commits as f64, c.additions as f64, c.deletions as f64, o(c.first), o(c.last)]);
        }
    }
}

/// One contributor's row of a leaderboard: their totals over the period.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// position in the input
    pub index: u32,
    pub commits: u64,
    pub additions: u64,
    pub deletions: u64,
    /// weeks of the period with at least one commit
    pub weeks: u32,
}

/// f64s per encoded Entry: `[index, commits, additions, deletions, weeks]`.
pub const ENTRY_FIELDS: usize = 5;

/// The contributors with commits in weeks `from..to` (clamped to the data), most commits first;
/// ties go to more lines changed, then input order. None when `data` is not
/// `n_weeks * n_contrib * FIELDS` long.
pub fn leaderboard(n_weeks: usize, n_contrib: usize, data: &[u32], from: usize, to: usize) -> Option<Vec<Entry>> {
    if Some(data.len()) != n_weeks.checked_mul(n_contrib).and_then(|n| n.checked_mul(FIELDS)) {
        return None;
    }
    let to = to.min(n_weeks);
    let mut board = Vec::new();
    if from >= to {
        return Some(board);
    }
    for c in 0..n_contrib {
        let row = &data[(c * n_weeks + from) * FIELDS..(c * n_weeks + to) * FIELDS];
        let mut e = Entry { index: c as u32, ..Default::default() };
        for f in row.chunks_exact(FIELDS) {
            if f[0] > 0 {
                e.weeks += 1;
            }
            e.commits += f[0] as u64;
            e.additions += f[1] as u64;
            e.deletions += f[2] as u64;
        }
        if e.commits > 0 {
            board.push(e);
        }
    }
    board.sort_by(|a, b| {
        b.commits.cmp(&a.commits).then((b.additions + b.deletions).cmp(&(a.additions + a.deletions))).then(a.index.cmp(&b.index))
    });
    Some(board)
}

/// Appends the entries as f64s, ENTRY_FIELDS each.
pub fn encode_board(board: &[Entry], out: &mut Vec<f64>) {
    out.clear();
    out.reserve(board.len() * ENTRY_FIELDS);
    for e in board {
        out.extend([e.index as f64, e.commits as f64, e.additions as f64, e.deletions as f64, e.weeks as f64]);
    }
}

/// One author's whole history, for the leaderboard's detail row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AuthorDetail {
    pub commits: u64,
    pub additions: u64,
    pub deletions: u64,
    pub active_weeks: u32,
    /// the most consecutive weeks with commits
    pub longest_streak: u32,
    pub first: Option<u32>,
    pub last: Option<u32>,
    /// their week with the most commits (the earliest of ties), and its commits
    pub best_week: Option<u32>,
    pub best: u32,
}

/// f64s per encoded AuthorDetail (`encode_author`).
pub const AUTHOR_FIELDS: usize = 9;

/// Contributor `index`'s detail; None for a bad length or index.
pub fn author(n_weeks: usize, n_contrib: usize, data: &[u32], index: usize) -> Option<AuthorDetail> {
    if Some(data.len()) != n_weeks.checked_mul(n_contrib).and_then(|n| n.checked_mul(FIELDS)) || index >= n_contrib {
        return None;
    }
    let row = &data[index * n_weeks * FIELDS..(index + 1) * n_weeks * FIELDS];
    let mut a = AuthorDetail::default();
    let mut run = 0;
    for (w, f) in row.chunks_exact(FIELDS).enumerate() {
        a.commits += f[0] as u64;
        a.additions += f[1] as u64;
        a.deletions += f[2] as u64;
        if f[0] > 0 {
            a.active_weeks += 1;
            a.first.get_or_insert(w as u32);
            a.last = Some(w as u32);
            run += 1;
            a.longest_streak = a.longest_streak.max(run);
            if f[0] > a.best {
                a.best = f[0];
                a.best_week = Some(w as u32);
            }
        } else {
            run = 0;
        }
    }
    Some(a)
}

/// `[commits, additions, deletions, active_weeks, longest_streak, first, last, best_week, best]`,
/// -1 for None.
pub fn encode_author(a: &AuthorDetail, out: &mut Vec<f64>) {
    let o = |v: Option<u32>| v.map_or(-1.0, |v| v as f64);
    out.clear();
    out.extend([
        a.commits as f64,
        a.additions as f64,
        a.deletions as f64,
        a.active_weeks as f64,
        a.longest_streak as f64,
        o(a.first),
        o(a.last),
        o(a.best_week),
        a.best as f64,
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn author_detail() {
        // contributor 1: weeks 2 (4 commits) and 3 (3)
        let a = author(4, 2, &sample(), 1).unwrap();
        assert_eq!((a.commits, a.additions, a.deletions), (7, 41, 11));
        assert_eq!((a.active_weeks, a.longest_streak, a.first, a.last), (2, 2, Some(2), Some(3)));
        assert_eq!((a.best_week, a.best), (Some(2), 4));
        // a gap breaks the streak
        let data = [1, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0];
        let a = author(5, 1, &data, 0).unwrap();
        assert_eq!((a.active_weeks, a.longest_streak), (4, 3));
        assert!(author(4, 2, &sample(), 2).is_none());
        let mut out = Vec::new();
        encode_author(&author(4, 2, &sample(), 0).unwrap(), &mut out);
        assert_eq!(out, [3.0, 15.0, 6.0, 2.0, 2.0, 1.0, 2.0, 1.0, 2.0]);
    }

    #[test]
    fn leaderboard_ranks_a_period() {
        // week 2 only: contributor 1 (4 commits) above contributor 0 (1)
        let b = leaderboard(4, 2, &sample(), 2, 3).unwrap();
        let rows: Vec<(u32, u64, u32)> = b.iter().map(|e| (e.index, e.commits, e.weeks)).collect();
        assert_eq!(rows, [(1, 4, 1), (0, 1, 1)]);
        // weeks 0..2: contributor 1 has no commits there and is left out
        let b = leaderboard(4, 2, &sample(), 0, 2).unwrap();
        assert_eq!(b, [Entry { index: 0, commits: 2, additions: 10, deletions: 1, weeks: 1 }]);
        // all time, `to` past the end clamped
        let b = leaderboard(4, 2, &sample(), 0, 99).unwrap();
        let rows: Vec<(u32, u64, u32)> = b.iter().map(|e| (e.index, e.commits, e.weeks)).collect();
        assert_eq!(rows, [(1, 7, 2), (0, 3, 2)]);
        // empty and bad periods
        assert!(leaderboard(4, 2, &sample(), 3, 3).unwrap().is_empty());
        assert!(leaderboard(4, 2, &sample(), 9, 12).unwrap().is_empty());
        assert!(leaderboard(4, 2, &sample()[1..], 0, 4).is_none());
    }

    #[test]
    fn leaderboard_ties_go_to_more_lines_then_input_order() {
        // three contributors, one week, 2 commits each: lines 5, 50, 5
        let data = [2, 5, 0, 2, 40, 10, 2, 0, 5];
        let b = leaderboard(1, 3, &data, 0, 1).unwrap();
        let order: Vec<u32> = b.iter().map(|e| e.index).collect();
        assert_eq!(order, [1, 0, 2]);
        let mut out = Vec::new();
        encode_board(&b, &mut out);
        assert_eq!(out.len(), 3 * ENTRY_FIELDS);
        assert_eq!(&out[..ENTRY_FIELDS], &[1.0, 2.0, 40.0, 10.0, 1.0]);
    }

    // two contributors over four weeks
    fn sample() -> Vec<u32> {
        vec![
            // contributor 0: weeks 1 and 2
            0, 0, 0, 2, 10, 1, 1, 5, 5, 0, 0, 0, //
            // contributor 1: weeks 2 and 3, more commits
            0, 0, 0, 0, 0, 0, 4, 40, 2, 3, 1, 9,
        ]
    }

    #[test]
    fn weeks_sum_contributors() {
        let t = build(4, 2, &sample()).unwrap();
        let c: Vec<u32> = t.weeks.iter().map(|w| w.commits).collect();
        assert_eq!(c, [0, 2, 5, 3]);
        let active: Vec<u32> = t.weeks.iter().map(|w| w.active).collect();
        assert_eq!(active, [0, 1, 2, 1]);
        assert_eq!((t.weeks[2].additions, t.weeks[2].deletions), (45, 7));
        let cum: Vec<u64> = t.weeks.iter().map(|w| w.cumulative).collect();
        assert_eq!(cum, [0, 2, 7, 10]);
        // lines: +10 -1, then +45 -7, then +1 -9
        let net: Vec<i64> = t.weeks.iter().map(|w| w.net_lines).collect();
        assert_eq!(net, [0, 9, 47, 39]);
    }

    #[test]
    fn smooth_is_a_trailing_mean() {
        let t = build(4, 2, &sample()).unwrap();
        let s: Vec<f32> = t.weeks.iter().map(|w| w.smooth).collect();
        assert_eq!(s, [0.0, 1.0, 7.0 / 3.0, 2.5]);
        // past the window, the oldest week drops out
        let mut data = vec![0u32; 6 * FIELDS];
        for (w, c) in [8, 0, 0, 0, 4, 0].into_iter().enumerate() {
            data[w * FIELDS] = c;
        }
        let t = build(6, 1, &data).unwrap();
        assert_eq!(t.weeks[3].smooth, 2.0);
        assert_eq!(t.weeks[4].smooth, 1.0);
    }

    #[test]
    fn contributors_ranked_with_their_span() {
        let t = build(4, 2, &sample()).unwrap();
        let c1 = t.contributors[0];
        assert_eq!((c1.index, c1.commits, c1.first, c1.last), (1, 7, Some(2), Some(3)));
        let c0 = t.contributors[1];
        assert_eq!((c0.index, c0.commits, c0.additions, c0.first, c0.last), (0, 3, 15, Some(1), Some(2)));
        assert_eq!((t.busiest, t.first_active, t.last_active), (Some(2), Some(1), Some(3)));
    }

    #[test]
    fn busiest_takes_the_earliest_tie() {
        let mut data = vec![0u32; 3 * FIELDS];
        data[0] = 5;
        data[2 * FIELDS] = 5;
        assert_eq!(build(3, 1, &data).unwrap().busiest, Some(0));
    }

    #[test]
    fn no_commits_and_bad_lengths() {
        let t = build(3, 1, &[0; 9]).unwrap();
        assert_eq!((t.busiest, t.first_active, t.last_active), (None, None, None));
        assert_eq!(t.contributors[0].first, None);
        assert!(build(3, 1, &[0; 8]).is_none());
        assert!(build(usize::MAX, 2, &[]).is_none());
        assert_eq!(build(0, 0, &[]).unwrap().weeks.len(), 0);
    }

    #[test]
    fn encode_layout() {
        let t = build(4, 2, &sample()).unwrap();
        let mut out = Vec::new();
        t.encode(&mut out);
        assert_eq!(out.len(), HEADER + 4 * WEEK_FIELDS + 2 * CONTRIB_FIELDS);
        assert_eq!(&out[..HEADER], &[2.0, 1.0, 3.0, 5.0, 45.0, 9.0, 2.0, 10.0]);
        let w2 = &out[HEADER + 2 * WEEK_FIELDS..HEADER + 3 * WEEK_FIELDS];
        assert_eq!(w2, &[5.0, 45.0, 7.0, 2.0, (7.0f32 / 3.0) as f64, 7.0, 47.0]);
        let c = &out[HEADER + 4 * WEEK_FIELDS..];
        assert_eq!(&c[..CONTRIB_FIELDS], &[1.0, 7.0, 41.0, 11.0, 2.0, 3.0]);
    }
}
