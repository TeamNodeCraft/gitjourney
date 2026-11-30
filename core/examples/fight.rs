//! Replays a history through gitFighter's rules and prints each fight's outcome:
//! `git log --reverse --topo-order --no-merges --no-renames --name-status --format='@@%H%x09%at%x09%an%x09%s'`
//! piped into `cargo run --example fight -- [p1 p2]` (by default #1 vs #2, then #2 vs #3), or
//! `-- --fights` to list the fights found in it, `-- --robots` for who fights as a robot.

use gitjourney_core::fighter::{find_fights, is_agent, is_bot, Fight, History, Kind};
use std::io::Read;

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let mut h = History::default();
    let mut cur: Option<(f64, String, String, Vec<(String, u8)>)> = None;
    let mut last = f64::NEG_INFINITY;
    let mut flush = |c: Option<(f64, String, String, Vec<(String, u8)>)>, h: &mut History| {
        if let Some((ts, a, msg, ch)) = c {
            let ch: Vec<(&str, u8)> = ch.iter().map(|(p, x)| (p.as_str(), *x)).collect();
            // (as the page decides it from a patch: a day older than the commit before it)
            h.add_full(ts, &a, &msg, last - ts > 86400.0, &ch);
            last = ts;
        }
    };
    for l in text.lines() {
        if let Some(r) = l.strip_prefix("@@") {
            flush(cur.take(), &mut h);
            let f: Vec<&str> = r.split('\t').collect();
            cur = Some((f[1].parse().unwrap(), f[2].to_string(), f.get(3).unwrap_or(&"").to_string(), Vec::new()));
        } else if let (Some(c), Some((st, p))) = (cur.as_mut(), l.split_once('\t')) {
            c.3.push((p.to_string(), match st.as_bytes()[0] { b'A' => 0, b'D' => 2, _ => 1 }));
        }
    }
    flush(cur.take(), &mut h);
    if std::env::args().nth(1).as_deref() == Some("--robots") {
        // who fights as a robot (an AI, a bot, a generic account) or an agent
        for (name, n) in h.roster(100_000) {
            if is_bot(name) || is_agent(name) {
                println!("  {} {name} ({n} commits)", if is_bot(name) { "robot" } else { "agent" });
            }
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--fights") {
        // the fights found in the history: how many, the biggest
        let mut f = find_fights(&h);
        println!("{} fights in {} commits", f.len(), h.len());
        f.sort_by(|a, b| b.exchanges.cmp(&a.exchanges));
        for e in f.iter().take(6) {
            let files: Vec<&str> = e.files.iter().take(2).map(|&(p, _)| h.path(p)).collect();
            println!("  {} vs {}: {} exchanges ({}–{}), commits {}..{}, {:?}", h.author(e.a), h.author(e.b), e.exchanges, e.hits[0], e.hits[1], e.from, e.until, files);
        }
        return;
    }
    let top: Vec<String> = h.roster(5).iter().map(|(n, _)| n.to_string()).collect();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let pairs = if args.len() == 2 { vec![(args[0].clone(), args[1].clone())] } else { vec![(top[0].clone(), top[1].clone()), (top[1].clone(), top[2].clone())] };
    for (a, b) in pairs {
        let mut f = Fight::new(h.author_index(&a).unwrap(), h.author_index(&b).unwrap());
        f.catch_up(&h);
        f.finish();
        let mut kinds = std::collections::BTreeMap::new();
        for m in &f.moves {
            *kinds.entry(format!("{:?}", m.kind).to_lowercase()).or_insert(0) += 1;
        }
        let e = f.moves.last().unwrap();
        assert_eq!(e.kind, Kind::Final);
        println!("{a} vs {b} {kinds:?} winner {} {} {:?} {:?}", e.winner, if e.by_rounds { "rounds" } else { "points" }, e.st.rounds, e.st.score);
    }
}
