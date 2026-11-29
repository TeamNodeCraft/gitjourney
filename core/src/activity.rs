//! Day-level detail: commits per day (`stats/commit_activity`: the last 52 weeks, 7 days each,
//! flattened oldest first) and the punch card (`stats/punch_card`: commits by weekday and hour,
//! `day * 24 + hour`, day 0 = Sunday, hours in each commit's own time zone).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Days {
    pub total: u64,
    /// days with at least one commit
    pub active: u32,
    /// the most consecutive active days, and the day that run ended
    pub longest_streak: u32,
    pub longest_end: Option<usize>,
    /// active days in a row up to the last day (or the day before it: the last day is today,
    /// which may not have had its commits yet)
    pub current_streak: u32,
    /// the day with the most commits (the earliest of ties)
    pub busiest: Option<usize>,
    pub max: u32,
}

pub fn days(counts: &[u32]) -> Days {
    let mut d = Days::default();
    let mut run = 0u32;
    for (i, &c) in counts.iter().enumerate() {
        d.total += c as u64;
        if c > 0 {
            d.active += 1;
            run += 1;
            if run > d.longest_streak {
                d.longest_streak = run;
                d.longest_end = Some(i);
            }
            if c > d.max {
                d.max = c;
                d.busiest = Some(i);
            }
        } else {
            run = 0;
        }
    }
    let end = match counts.last() {
        Some(0) => counts.len().saturating_sub(1),
        _ => counts.len(),
    };
    d.current_streak = counts[..end].iter().rev().take_while(|&&c| c > 0).count() as u32;
    d
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Punch {
    pub total: u64,
    pub by_day: [u64; 7],
    pub by_hour: [u64; 24],
    /// the weekday and the hour with the most commits (None: no commits)
    pub peak_day: Option<usize>,
    pub peak_hour: Option<usize>,
    /// the largest single cell
    pub max: u32,
    /// commits on Saturday and Sunday
    pub weekend: u64,
}

/// None unless `cells` has 7 * 24 entries.
pub fn punch(cells: &[u32]) -> Option<Punch> {
    if cells.len() != 7 * 24 {
        return None;
    }
    let mut p = Punch::default();
    for (i, &c) in cells.iter().enumerate() {
        let (day, hour) = (i / 24, i % 24);
        p.by_day[day] += c as u64;
        p.by_hour[hour] += c as u64;
        p.total += c as u64;
        p.max = p.max.max(c);
    }
    p.weekend = p.by_day[0] + p.by_day[6];
    let argmax = |v: &[u64]| {
        let mut best: Option<usize> = None;
        for (i, &x) in v.iter().enumerate() {
            if x > 0 && best.map_or(true, |b| x > v[b]) {
                best = Some(i);
            }
        }
        best
    };
    p.peak_day = argmax(&p.by_day);
    p.peak_hour = argmax(&p.by_hour);
    Some(p)
}

/// The trailing mean of `counts` over `window` entries (fewer at the start): the project
/// timeline's average line, e.g. 7 days over daily counts.
pub fn rolling_mean(counts: &[u32], window: usize) -> Vec<f32> {
    let window = window.max(1);
    let mut out = Vec::with_capacity(counts.len());
    let mut sum = 0u64;
    for (i, &c) in counts.iter().enumerate() {
        sum += c as u64;
        if i >= window {
            sum -= counts[i - window] as u64;
        }
        out.push(sum as f32 / (i + 1).min(window) as f32);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_mean_is_trailing() {
        assert_eq!(rolling_mean(&[7, 0, 0, 0, 0, 0, 0, 7], 7), [7.0, 3.5, 7.0 / 3.0, 1.75, 1.4, 7.0 / 6.0, 1.0, 1.0]);
        assert_eq!(rolling_mean(&[2, 4], 0), [2.0, 4.0]);
        assert!(rolling_mean(&[], 7).is_empty());
    }

    #[test]
    fn days_streaks_and_busiest() {
        //        0  1  2  3  4  5  6  7  8
        let c = [0, 3, 1, 0, 2, 5, 1, 1, 0];
        let d = days(&c);
        assert_eq!((d.total, d.active, d.max, d.busiest), (13, 6, 5, Some(5)));
        assert_eq!((d.longest_streak, d.longest_end), (4, Some(7)));
        // the last day (today) has none yet: the streak up to yesterday counts
        assert_eq!(d.current_streak, 4);
        // a gap two days back ends it
        assert_eq!(days(&[1, 1, 0, 0]).current_streak, 0);
        assert_eq!(days(&[1, 0, 1, 1]).current_streak, 2);
    }

    #[test]
    fn days_empty_and_quiet() {
        assert_eq!(days(&[]), Days::default());
        let d = days(&[0, 0, 0]);
        assert_eq!((d.active, d.busiest, d.longest_end, d.current_streak), (0, None, None, 0));
        // ties: the earliest busiest day
        assert_eq!(days(&[2, 2]).busiest, Some(0));
    }

    #[test]
    fn punch_totals_and_peaks() {
        let mut cells = [0u32; 168];
        cells[1 * 24 + 10] = 5; // Monday 10:00
        cells[1 * 24 + 14] = 2; // Monday 14:00
        cells[3 * 24 + 14] = 4; // Wednesday 14:00
        cells[6 * 24 + 22] = 1; // Saturday 22:00
        let p = punch(&cells).unwrap();
        assert_eq!((p.total, p.max, p.weekend), (12, 5, 1));
        assert_eq!((p.peak_day, p.peak_hour), (Some(1), Some(14)));
        assert_eq!(p.by_day, [0, 7, 0, 4, 0, 0, 1]);
        assert!(punch(&cells[..100]).is_none());
        assert_eq!(punch(&[0; 168]).unwrap().peak_day, None);
    }
}
