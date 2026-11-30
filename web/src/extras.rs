//! The detail panels (the last year by day, weekday × hour, languages), fetched after the main
//! view, each showing its own state; and the line counts per commit (GitHub GraphQL).

use crate::api::{self, Opts};
use crate::app::{self, current, stats, DAY_S, WEEK_S};
use crate::dom::{self, compact, date, fmt, get, get_num, get_str, items, make, make_class, obj, on, on_sel, q, set_text};
use crate::idb;
use crate::js;
use crate::state::{peek, with, Counted, Daily, Extra, Lines, Mode, Model, Panel, Punch, State};
use crate::{board, chart};
use gitjourney_core::activity;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

/// The Sunday (00:00 UTC) a time falls in the week of, as GitHub's stats count weeks.
pub fn sunday_of(ts: f64) -> f64 {
    let d = (ts / DAY_S).floor();
    (d - (d + 4.0).rem_euclid(7.0)) * DAY_S
}

// ------------------------------------------------------------ the data

/// stats/commit_activity: 52 weeks × 7 days, (week, days).
pub fn parse_daily(v: &JsValue) -> Vec<(f64, [u32; 7])> {
    items(v)
        .iter()
        .filter_map(|w| {
            let days = items(&get(w, "days"));
            if days.is_empty() {
                return None;
            }
            let mut d = [0u32; 7];
            for (i, x) in days.iter().take(7).enumerate() {
                d[i] = x.as_f64().unwrap_or(0.0).max(0.0) as u32;
            }
            Some((get_num(w, "week").unwrap_or(0.0), d))
        })
        .collect()
}

/// The year by day, up to today, summarised (gitjourney-core's activity).
pub fn process_daily(weeks: &[(f64, [u32; 7])]) -> Option<Daily> {
    let start_ts = weeks.first()?.0;
    let all: Vec<u32> = weeks.iter().flat_map(|w| w.1).collect();
    let today = (js_sys::Date::now() / 86_400_000.0).floor() - (start_ts / DAY_S).floor();
    let n = (today + 1.0).clamp(0.0, all.len() as f64) as usize;
    let counts = all[..n].to_vec();
    let d = activity::days(&counts);
    // (the chart's 7-day average line, when it shows days)
    let smooth = activity::rolling_mean(&counts, 7);
    Some(Daily {
        start_ts,
        cells: all.len(),
        smooth,
        total: d.total as f64,
        active: d.active as f64,
        longest: d.longest_streak as f64,
        longest_end: d.longest_end,
        current: d.current_streak as f64,
        busiest: d.busiest,
        max: d.max as f64,
        counts,
    })
}

/// stats/punch_card: [day, hour, commits] × 168.
pub fn parse_punch(v: &JsValue) -> Option<[u32; 168]> {
    let rows = items(v);
    if rows.len() != 168 {
        return None;
    }
    let mut cells = [0u32; 168];
    for r in rows {
        let r = items(&r);
        let n = |i: usize| r.get(i).and_then(|x| x.as_f64()).unwrap_or(-1.0);
        let (d, h, c) = (n(0), n(1), n(2));
        if (0.0..7.0).contains(&d) && (0.0..24.0).contains(&h) {
            cells[d as usize * 24 + h as usize] = c.max(0.0) as u32;
        }
    }
    Some(cells)
}

pub fn process_punch(cells: [u32; 168]) -> Option<Punch> {
    let p = activity::punch(&cells)?;
    let mut by_hour = [0.0; 24];
    for (i, v) in p.by_hour.iter().enumerate() {
        by_hour[i] = *v as f64;
    }
    Some(Punch { cells, total: p.total as f64, peak_day: p.peak_day, peak_hour: p.peak_hour, max: p.max as f64, weekend: p.weekend as f64, by_hour })
}

/// Languages' bytes (GitHub's order), those with any.
fn parse_languages(v: &JsValue) -> Option<Vec<(String, f64)>> {
    if !v.is_object() {
        return None;
    }
    let out: Vec<(String, f64)> = js_sys::Object::entries(v.unchecked_ref())
        .iter()
        .filter_map(|e| {
            let e = js_sys::Array::from(&e);
            Some((e.get(0).as_string()?, e.get(1).as_f64().unwrap_or(0.0)))
        })
        .collect();
    (!out.is_empty()).then_some(out)
}

/// The year by day and weekday × hour from commits' times (and their zones: a local history's
/// authors' own; GitHub's, in UTC).
pub fn days_and_hours(commits: impl Iterator<Item = (f64, f64)>) -> (Vec<(f64, [u32; 7])>, [u32; 168]) {
    let start = sunday_of(dom::epoch()) - 51.0 * WEEK_S;
    let mut daily: Vec<(f64, [u32; 7])> = (0..52).map(|i| (start + i as f64 * WEEK_S, [0u32; 7])).collect();
    let mut punch = [0u32; 168];
    for (ts, tz_min) in commits {
        if !ts.is_finite() {
            continue;
        }
        let i = ((ts - start) / WEEK_S).floor();
        if (0.0..52.0).contains(&i) {
            let w = &mut daily[i as usize];
            let d = ((ts - w.0) / DAY_S).floor();
            if (0.0..7.0).contains(&d) {
                w.1[d as usize] += 1;
            }
        }
        let t = ts + tz_min * 60.0;
        let day = ((t / DAY_S).floor() + 4.0).rem_euclid(7.0) as usize;
        let hour = (t.rem_euclid(DAY_S) / 3600.0).floor() as usize;
        punch[day * 24 + hour.min(23)] += 1;
    }
    (daily, punch)
}

// ------------------------------------------------------------ fetching

/// Asks for a panel's data (or takes it from the local history), then shows it.
pub fn fetch(id: u32, p: Panel) {
    let go = with(|s| {
        if !current(s, id) {
            return None;
        }
        let m = s.model.as_mut().expect("current");
        m.extras[p.index()] = Extra::Loading;
        match p {
            Panel::Daily => m.daily = None,
            Panel::Punch => m.punch = None,
            Panel::Languages => m.languages = None,
        }
        render(s, p);
        let m = s.model.as_ref().expect("current");
        Some((m.repo.clone(), m.local.as_ref().map(|l| (l.daily.clone(), l.punch))))
    });
    let Some((repo, local)) = go else { return };
    spawn_local(async move {
        // (from the local history: nothing asked)
        let got: Result<(JsValue, u32, Option<(Vec<(f64, [u32; 7])>, [u32; 168])>), JsValue> = match local {
            Some(l) => Ok((JsValue::NULL, 0, Some(l))),
            None => {
                let path = match p {
                    Panel::Daily => format!("/repos/{repo}/stats/commit_activity"),
                    Panel::Punch => format!("/repos/{repo}/stats/punch_card"),
                    Panel::Languages => format!("/repos/{repo}/languages"),
                };
                api::gh(&path, &Opts { stats: p != Panel::Languages, ..Opts::default() }).await.map(|a| (a.data, a.requests, None))
            }
        };
        with(|s| {
            if !current(s, id) {
                return;
            }
            let m = s.model.as_mut().expect("current");
            match got {
                Ok((data, requests, local)) => {
                    m.timing.extra_requests += requests;
                    let t = dom::now();
                    let ok = match p {
                        Panel::Daily => {
                            m.daily = match &local {
                                Some(l) => process_daily(&l.0),
                                None => process_daily(&parse_daily(&data)),
                            };
                            m.daily.is_some()
                        }
                        Panel::Punch => {
                            m.punch = match &local {
                                Some(l) => process_punch(l.1),
                                None => parse_punch(&data).and_then(process_punch),
                            };
                            m.punch.is_some()
                        }
                        Panel::Languages => {
                            // (a local repository: no languages, its files aren't read)
                            m.languages = if local.is_some() { None } else { parse_languages(&data) };
                            m.languages.is_some()
                        }
                    };
                    m.timing.detail = Some(m.timing.detail.unwrap_or(0.0) + dom::now() - t);
                    m.extras[p.index()] = if ok { Extra::Ok } else { Extra::Empty };
                }
                Err(e) => m.extras[p.index()] = Extra::Error(dom::message(&e)),
            }
            render(s, p);
            app::show_timing(s);
        });
    });
}

/// A panel drawn again (the calendar's data also feeds the chart's daily bars).
pub fn render(s: &mut State, p: Panel) {
    match p {
        Panel::Daily => {
            render_calendar(s);
            chart::draw(s);
        }
        Panel::Punch => render_punch(s),
        Panel::Languages => render_languages(s),
    }
}

/// Watches the calendar and punch-card panels, so their GitHub /stats/* calls are made only when
/// they're scrolled to (and if the history finishes first, they fill for no requests).
pub fn schedule_lazy(id: u32) {
    let targets: Vec<(Panel, Option<web_sys::HtmlElement>)> = [(Panel::Daily, "#cal"), (Panel::Punch, "#punch")]
        .into_iter()
        .map(|(p, sel)| (p, dom::find(sel).map(|e| e.closest("section").ok().flatten().map(|s| s.unchecked_into()).unwrap_or(e))))
        .collect();
    with(|s| {
        if let Some(o) = s.extras_observer.take() {
            o.disconnect();
        }
        if !current(s, id) {
            return;
        }
        for (p, _) in &targets {
            s.model.as_mut().expect("current").extras[p.index()] = Extra::Idle;
            render(s, *p);
        }
    });
    let cb = Closure::<dyn FnMut(js_sys::Array, web_sys::IntersectionObserver)>::new(move |entries: js_sys::Array, obs: web_sys::IntersectionObserver| {
        let shown = peek(|s| current(s, id)).unwrap_or(false);
        if !shown {
            obs.disconnect();
            return;
        }
        for e in entries.iter() {
            let e: web_sys::IntersectionObserverEntry = e.unchecked_into();
            if !e.is_intersecting() {
                continue;
            }
            let target: web_sys::HtmlElement = e.target().unchecked_into();
            obs.unobserve(&target);
            let Some(p) = target.dataset().get("extraPanel").and_then(|n| Panel::from_name(&n)) else { continue };
            let idle = peek(|s| s.model.as_ref().is_some_and(|m| *m.extra(p) == Extra::Idle)).unwrap_or(false);
            if idle {
                fetch(id, p);
            }
        }
    });
    let opts = web_sys::IntersectionObserverInit::new();
    opts.set_root_margin("120px");
    let Ok(obs) = web_sys::IntersectionObserver::new_with_options(cb.as_ref().unchecked_ref(), &opts) else {
        for (p, _) in targets {
            fetch(id, p);
        }
        return;
    };
    cb.forget();
    for (p, node) in &targets {
        if let Some(node) = node {
            let _ = node.dataset().set("extraPanel", p.name());
            obs.observe(node);
        }
    }
    with(|s| s.extras_observer = Some(obs));
}

/// Fills the calendar and punch card from the downloaded history (no requests).
fn fill_from_history(commits: &[(f64, f64)]) {
    with(|s| {
        let Some(m) = s.model.as_mut() else { return };
        if m.local.is_some() || commits.is_empty() {
            return;
        }
        let need = |e: &Extra| matches!(e, Extra::Idle | Extra::Error(_));
        let (need_daily, need_punch) = (need(m.extra(Panel::Daily)), need(m.extra(Panel::Punch)));
        if !need_daily && !need_punch {
            return;
        }
        // (GitHub's times, in UTC)
        let (daily, punch) = days_and_hours(commits.iter().map(|&(ts, _)| (ts, 0.0)));
        if need_daily {
            m.daily = process_daily(&daily);
            m.extras[Panel::Daily.index()] = if m.daily.is_some() { Extra::Ok } else { Extra::Empty };
        }
        if need_punch {
            m.punch = process_punch(punch);
            m.extras[Panel::Punch.index()] = if m.punch.is_some() { Extra::Ok } else { Extra::Empty };
        }
        if need_daily {
            render(s, Panel::Daily);
        }
        if need_punch {
            render(s, Panel::Punch);
        }
    });
}

/// The history loader's commits as they come: once it's done, the panels from them.
pub fn listen_history() {
    let got: Rc<RefCell<Vec<(f64, f64)>>> = Rc::new(RefCell::new(Vec::new()));
    let f = Closure::<dyn FnMut(JsValue)>::new(move |e: JsValue| {
        let batch: Vec<(f64, f64)> = items(&get(&e, "commits")).iter().map(|c| (get_num(c, "ts").unwrap_or(f64::NAN), 0.0)).collect();
        {
            let mut g = got.borrow_mut();
            if get(&e, "reset").is_truthy() {
                *g = batch;
            } else {
                g.extend(batch);
            }
        }
        let done = get(&get(&e, "progress"), "done").is_truthy();
        if done && !got.borrow().is_empty() {
            let all = got.borrow().clone();
            fill_from_history(&all);
        }
    });
    js::on_history(f.as_ref().unchecked_ref());
    f.forget();
}

/// A panel's placeholder for a state other than ok: true (false when its data is there).
fn placeholder(el: &web_sys::HtmlElement, m: &Model, p: Panel, empty: &str) -> bool {
    let st = m.extra(p).clone();
    if st == Extra::Ok {
        return false;
    }
    dom::clear(el);
    let msg = make_class("div", "muted small");
    dom::style(&msg, "padding", "8px 0");
    msg.set_text_content(Some(match &st {
        Extra::Loading => "Loading…",
        Extra::Idle => "Scroll here (or load history) to display.",
        Extra::Error(e) => e,
        _ => empty,
    }));
    let _ = el.append_child(&msg);
    if matches!(st, Extra::Error(_)) {
        let b = make_class("button", "retry");
        dom::set_attr(&b, "type", "button");
        b.set_text_content(Some("Try again"));
        let id = m.id;
        on(&b, "click", move |_| fetch(id, p));
        let _ = el.append_child(&b);
    }
    true
}

// ------------------------------------------------------------ the calendar and the punch card

fn day_ts(d: &Daily, i: usize) -> f64 {
    d.start_ts + i as f64 * DAY_S
}

fn render_calendar(s: &mut State) {
    let el = q("#cal");
    dom::clear(&el);
    let m = s.model.as_ref().expect("a model");
    if placeholder(&el, m, Panel::Daily, "GitHub gave no daily activity for this repo.") || m.daily.is_none() {
        stats("#cal-stats", &[]);
        return;
    }
    let d = m.daily.as_ref().expect("checked");
    let cols = d.cells.div_ceil(7);
    let months = make_class("div", "months");
    dom::style(&months, "--cols", &cols.to_string());
    let mut last = -1;
    for wk in 0..cols {
        let ts = day_ts(d, wk * 7);
        let (_, mo, _, _) = dom::utc_fields(ts);
        if mo != last && wk + 2 < cols {
            let sp = make("span");
            dom::style(&sp, "grid-column", &format!("{} / span 3", wk + 1));
            sp.set_text_content(Some(&date(ts, &[("month", "short"), ("timeZone", "UTC")])));
            if wk > 0 || dom::utc_fields(day_ts(d, 0)).2 <= 7 {
                let _ = months.append_child(&sp);
            }
            last = mo;
        }
    }
    let wd = make_class("div", "wd");
    for t in ["", "Mon", "", "Wed", "", "Fri", ""] {
        let sp = make("span");
        sp.set_text_content(Some(t));
        let _ = wd.append_child(&sp);
    }
    let days = make_class("div", "days");
    let day_str = |i: usize| date(day_ts(d, i), &[("weekday", "short"), ("year", "numeric"), ("month", "short"), ("day", "numeric"), ("timeZone", "UTC")]);
    for i in 0..d.cells {
        let cell = make("i");
        if i >= d.counts.len() {
            cell.set_class_name("future");
        } else {
            let c = d.counts[i];
            let lv = if c > 0 { (4.0 * (c as f64 / d.max).sqrt()).ceil().clamp(1.0, 4.0) as u32 } else { 0 };
            cell.set_class_name(&format!("lv{lv}"));
            cell.set_title(&format!("{}: {} commit{}", day_str(i), fmt(c as f64), if c == 1 { "" } else { "s" }));
            let _ = cell.dataset().set("i", &i.to_string());
        }
        let _ = days.append_child(&cell);
    }
    on(&days, "click", |e| {
        let Some(i) = e.target().and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok()).and_then(|t| t.dataset().get("i")).and_then(|i| i.parse::<usize>().ok()) else { return };
        with(|s| {
            let Some(m) = s.model.as_ref() else { return };
            let Some(d) = m.daily.as_ref() else { return };
            let Some(w) = m.week_at(day_ts(d, i)) else { return };
            let month = m.month_of(w);
            board::set_board(s, |s| {
                s.board.mode = Mode::Week;
                s.board.week = w;
                s.board.month = month;
                s.board.show_all = false;
            });
        });
        dom::scroll_into(&q("#board-panel"), web_sys::ScrollLogicalPosition::Start);
    });
    let _ = el.append_child(&make("span"));
    let _ = el.append_child(&months);
    let _ = el.append_child(&wd);
    let _ = el.append_child(&days);
    let short = |i: usize| date(day_ts(d, i), &[("month", "short"), ("day", "numeric"), ("timeZone", "UTC")]);
    let plural = |n: f64| if n == 1.0 { "" } else { "s" };
    stats("#cal-stats", &[
        (fmt(d.total), "commits in 12 months".into()),
        (format!("{} / {}", fmt(d.active), fmt(d.counts.len() as f64)), "active days".into()),
        (format!("{} day{}", fmt(d.longest), plural(d.longest)), d.longest_end.map_or("longest streak".into(), |e| format!("longest streak (to {})", short(e)))),
        (format!("{} day{}", fmt(d.current), plural(d.current)), "current streak".into()),
        match d.busiest {
            Some(b) => (fmt(d.max), format!("busiest day ({})", date(day_ts(d, b), &[("year", "numeric"), ("month", "short"), ("day", "numeric"), ("timeZone", "UTC")]))),
            None => ("–".into(), "busiest day".into()),
        },
    ]);
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
fn hour_str(h: usize) -> String {
    format!("{h:02}:00")
}

fn render_punch(s: &mut State) {
    let el = q("#punch");
    dom::clear(&el);
    let m = s.model.as_ref().expect("a model");
    if placeholder(&el, m, Panel::Punch, "GitHub gave no hourly activity for this repo.") || m.punch.is_none() {
        stats("#punch-stats", &[]);
        return;
    }
    let p = m.punch.as_ref().expect("checked");
    let _ = el.append_child(&make("span"));
    for h in 0..24 {
        let sp = make_class("span", "h");
        sp.set_text_content(Some(&if h % 3 == 0 { format!("{h:02}") } else { String::new() }));
        let _ = el.append_child(&sp);
    }
    // Monday first, Sunday last
    for d in [1, 2, 3, 4, 5, 6, 0] {
        let lab = make("span");
        lab.set_text_content(Some(WEEKDAYS[d]));
        let _ = el.append_child(&lab);
        for h in 0..24 {
            let c = p.cells[d * 24 + h];
            let cell = make_class("div", "cell");
            cell.set_title(&format!("{} {}–{}: {} commit{}", WEEKDAYS[d], hour_str(h), hour_str((h + 1) % 24), fmt(c as f64), if c == 1 { "" } else { "s" }));
            if c > 0 {
                let dot = make("span");
                let k = (c as f64 / p.max).sqrt();
                let size = format!("{}px", (16.0 * k).round().max(3.0));
                dom::style(&dot, "width", &size);
                dom::style(&dot, "height", &size);
                dom::style(&dot, "opacity", &(0.35 + 0.65 * k).to_string());
                let _ = cell.append_child(&dot);
            }
            let _ = el.append_child(&cell);
        }
    }
    let weekday_share = if p.total > 0.0 { ((p.total - p.weekend) / p.total * 100.0).round() } else { 0.0 };
    // the busiest 8-hour window, wrapping midnight
    let (mut best_start, mut best) = (0, -1.0);
    for h in 0..24 {
        let sum: f64 = (0..8).map(|k| p.by_hour[(h + k) % 24]).sum();
        if sum > best {
            best = sum;
            best_start = h;
        }
    }
    stats("#punch-stats", &[
        (p.peak_day.map_or("–".into(), |d| WEEKDAYS[d].to_string()), "busiest weekday".into()),
        (p.peak_hour.map_or("–".into(), hour_str), "busiest hour".into()),
        (if p.total > 0.0 { format!("{}–{}", hour_str(best_start), hour_str((best_start + 8) % 24)) } else { "–".into() }, format!("busiest 8 hours ({}%)", if p.total > 0.0 { (best / p.total * 100.0).round() } else { 0.0 })),
        (format!("{weekday_share}%"), "on weekdays".into()),
    ]);
}

// ------------------------------------------------------------ languages

const LANG_COLORS: [&str; 9] = ["#2f6fde", "#2e9e5b", "#c98a12", "#d0483f", "#8a5cd6", "#1b9aaa", "#d96aa6", "#7a8a3a", "#9a9a93"];
/// average bytes per line, for estimating lines from GitHub's byte counts (rough, by language)
fn bytes_per_line(name: &str) -> f64 {
    match name {
        "Rust" => 40.0,
        "C" => 28.0,
        "C++" => 31.0,
        "Objective-C" | "Objective-C++" => 35.0,
        "C#" => 33.0,
        "Go" => 26.0,
        "Java" => 34.0,
        "Kotlin" => 33.0,
        "Swift" => 33.0,
        "JavaScript" => 31.0,
        "TypeScript" => 32.0,
        "Python" => 33.0,
        "Ruby" => 28.0,
        "PHP" => 33.0,
        "Lua" => 30.0,
        "Shell" => 30.0,
        "HTML" => 45.0,
        "CSS" | "SCSS" => 25.0,
        "Vue" | "Svelte" => 35.0,
        "Makefile" => 30.0,
        "CMake" => 33.0,
        "Dockerfile" => 35.0,
        "WGSL" | "GLSL" | "HLSL" | "Metal" => 30.0,
        "Assembly" => 22.0,
        "Zig" => 30.0,
        "Haskell" => 30.0,
        "Scala" => 32.0,
        "Dart" => 32.0,
        _ => 32.0,
    }
}

/// Lines of code by language, estimated from GitHub's byte counts.
fn render_languages(s: &mut State) {
    let m = s.model.as_ref().expect("a model");
    let bx = q("#r-langs");
    let mut rows: Vec<(String, f64)> = m.languages.as_ref().map_or(vec![], |l| l.iter().filter(|(_, b)| *b > 0.0).map(|(n, b)| (n.clone(), (b / bytes_per_line(n)).round())).collect());
    rows.retain(|r| r.1 > 0.0);
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    bx.set_hidden(rows.is_empty());
    if rows.is_empty() {
        return;
    }
    let total: f64 = rows.iter().map(|r| r.1).sum();
    let rest: f64 = rows.iter().skip(8).map(|r| r.1).sum();
    let mut shown: Vec<(String, f64)> = rows.into_iter().take(8).collect();
    if rest > 0.0 {
        shown.push(("Other".into(), rest));
    }
    set_text("#code-total", &format!("≈ {}", fmt(total)));
    set_text("#code-note", "lines of code, estimated from GitHub’s byte counts.");
    let (bar, legend) = (q("#lang-bar"), q("#lang-legend"));
    dom::clear(&bar);
    dom::clear(&legend);
    for (i, (name, lines)) in shown.iter().enumerate() {
        let pct = lines / total * 100.0;
        let color = LANG_COLORS[i.min(LANG_COLORS.len() - 1)];
        let seg = make("span");
        dom::style(&seg, "width", &format!("{pct}%"));
        dom::style(&seg, "background", color);
        let title = format!("{name}: ≈ {} lines ({pct:.1}%)", fmt(*lines));
        seg.set_title(&title);
        let _ = bar.append_child(&seg);
        let l = make("span");
        l.set_inner_html("<i></i><b></b> <span></span>");
        dom::style(&dom::child(&l, "i"), "background", color);
        let b = dom::child(&l, "b");
        b.set_text_content(Some(name));
        dom::style(&b, "font-weight", "500");
        dom::child(&l, "span").set_text_content(Some(&format!("≈ {} · {}%", compact(*lines), if pct < 0.1 { "<0.1".into() } else { format!("{pct:.1}") })));
        l.set_title(&title);
        let _ = legend.append_child(&l);
    }
}

// ------------------------------------------------------------ line counts per commit

// Lines added and removed per commit, by GitHub GraphQL: each commit's additions/deletions, 100
// commits a request, several date ranges at once; it needs the visitor's token. The counts fill
// the churn bars and the lines-of-code band (all authors, any repository size: GitHub's own stats
// stop at 10,000 commits) and the playback strip's tooltips.

fn lines_value(at: f64, commits: &[Counted]) -> JsValue {
    let list: js_sys::Array = commits.iter().map(|c| obj(&[("sha", c.sha.as_str().into()), ("ts", c.ts.into()), ("a", c.a.into()), ("d", c.d.into())])).collect();
    obj(&[("head", "".into()), ("at", at.into()), ("commits", list.into())])
}

/// Puts counts into the chart: weekly added and removed, and the running lines of code.
fn apply_lines(s: &mut State, id: u32, at: Option<f64>, commits: Vec<Counted>) {
    if !current(s, id) || commits.is_empty() {
        return;
    }
    let m = s.model.as_mut().expect("current");
    let w = m.weeks_ts.len();
    let (mut adds, mut dels) = (vec![0.0; w], vec![0.0; w]);
    for c in &commits {
        let i = m.week_at(c.ts).unwrap_or(0).min(w.saturating_sub(1));
        if w > 0 {
            adds[i] += c.a;
            dels[i] += c.d;
        }
    }
    let mut net = 0.0;
    for (i, wk) in m.tl.weeks.iter_mut().enumerate() {
        wk.additions = adds[i];
        wk.deletions = dels[i];
        net += adds[i] - dels[i];
        wk.net_lines = net;
    }
    m.tl.max_additions = adds.iter().copied().fold(0.0, f64::max);
    m.tl.max_deletions = dels.iter().copied().fold(0.0, f64::max);
    m.has_churn = true;
    let map: HashMap<String, (f64, f64)> = commits.iter().map(|c| (c.sha.clone(), (c.a, c.d))).collect();
    m.lines = Some(Lines { at, commits, map });
    q("#lg-churn").set_hidden(false);
    render_lines_box(s);
    chart::draw(s);
}

/// A saved count, from this browser.
pub fn restore_lines(id: u32) {
    let Some(Some(repo)) = peek(|s| s.model.as_ref().filter(|m| m.id == id && m.local.is_none()).map(|m| m.repo.to_lowercase())) else { return };
    spawn_local(async move {
        let Some(db) = idb::open("gitjourney-lines", "counts").await else { return };
        let v = idb::get(&db, "counts", &repo).await;
        if v.is_undefined() || v.is_null() {
            return;
        }
        let commits: Vec<Counted> = items(&get(&v, "commits"))
            .iter()
            .map(|c| Counted { sha: get_str(c, "sha").unwrap_or_default(), ts: get_num(c, "ts").unwrap_or(0.0), a: get_num(c, "a").unwrap_or(0.0), d: get_num(c, "d").unwrap_or(0.0) })
            .collect();
        with(|s| {
            if s.model.as_ref().is_some_and(|m| m.lines.is_some()) {
                return;
            }
            apply_lines(s, id, get_num(&v, "at"), commits);
        });
    });
}

pub fn render_lines_box(s: &mut State) {
    let bx = q("#lines-box");
    let Some(m) = s.model.as_ref().filter(|m| m.local.is_none()) else {
        bx.set_hidden(true);
        return;
    };
    bx.set_hidden(false);
    let running = s.lines_job.is_some();
    let est = (m.tl.total / 100.0).ceil().max(1.0);
    set_text("#lines-state", &match &m.lines {
        Some(l) => format!(
            "· counted with GitHub GraphQL{}, {} commits",
            l.at.map_or(String::new(), |at| format!(" on {}", date(at, &[("day", "numeric"), ("month", "short")]))),
            fmt(l.commits.len() as f64)
        ),
        None if m.author_churn => "· GitHub’s stats give these by week for its top authors; count every commit for all of them".into(),
        None => "· GitHub gives none for this repository (10,000+ commits)".into(),
    });
    set_text("#lines-gql", &format!("{} with GitHub (GraphQL)", if m.lines.is_some() { "Recount" } else { "Count" }));
    dom::set_disabled("#lines-gql", running || !api::has_token());
    set_text("#lines-gql-note", &if api::has_token() {
        format!("Fast: GitHub sends only the numbers, 100 commits a request (about {} requests of your token’s 5,000 an hour).", fmt(est))
    } else {
        "Needs your GitHub token (add one above). About 1 request per 100 commits.".into()
    });
}

/// The progress bar, under the count's button (None: hidden).
fn lines_progress(frac: Option<f64>, text: &str) {
    let p = q("#lines-progress");
    let opt = q("#lines-gql").parent_element();
    if let Some(opt) = opt {
        if p.parent_element().as_ref() != Some(&opt) {
            let before = opt.query_selector(".muted").ok().flatten();
            let _ = opt.insert_before(&p, before.as_ref().map(|b| b.unchecked_ref::<web_sys::Node>()));
        }
    }
    p.set_hidden(frac.is_none());
    let Some(f) = frac else { return };
    dom::style(&q("#lines-bar"), "width", &format!("{}%", (f.clamp(0.0, 1.0) * 100.0).round()));
    set_text("#lines-status", text);
}

/// Date ranges of about `per` commits each, from the weekly counts (so they can load at once).
fn windows_of(m: &Model, per: f64) -> Vec<(Option<String>, Option<String>)> {
    let mut cuts = Vec::new();
    let mut acc = 0.0;
    for (i, w) in m.tl.weeks.iter().enumerate() {
        acc += w.commits;
        if acc >= per && i + 1 < m.weeks_ts.len() {
            cuts.push(m.weeks_ts[i + 1]);
            acc = 0.0;
        }
    }
    let mut out = Vec::new();
    let mut since = None;
    for c in cuts {
        out.push((since, Some(dom::iso(c - 1.0))));
        since = Some(dom::iso(c));
    }
    out.push((since, None));
    out
}

fn count_with_graphql() {
    let Some((id, repo, windows, total)) = with(|s| {
        if s.lines_job.is_some() {
            return None;
        }
        let m = s.model.as_ref()?;
        let ctl = web_sys::AbortController::new().ok()?;
        let job = (m.id, m.repo.clone(), windows_of(m, 700.0), m.tl.total);
        s.lines_job = Some(ctl);
        render_lines_box(s);
        Some(job)
    }) else {
        return;
    };
    let signal = with(|s| s.lines_job.as_ref().map(|c| c.signal())).expect("just made");
    let (owner, name) = repo.split_once('/').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_default();
    struct Job {
        next: usize,
        totals: Vec<Option<f64>>,
        commits: HashMap<String, Counted>,
        requests: u32,
    }
    let job = Rc::new(RefCell::new(Job { next: 0, totals: vec![None; windows.len()], commits: HashMap::new(), requests: 0 }));
    let windows = Rc::new(windows);
    let show = {
        let job = job.clone();
        move || {
            let j = job.borrow();
            let known = if j.totals.iter().all(|t| t.is_some()) { j.totals.iter().map(|t| t.unwrap_or(0.0)).sum() } else { total.max(j.commits.len() as f64) };
            lines_progress(Some(j.commits.len() as f64 / known.max(1.0)), &format!("{} of {} commits · {} requests", fmt(j.commits.len() as f64), fmt(known), fmt(j.requests as f64)));
        }
    };
    show();
    spawn_local(async move {
        let workers: js_sys::Array = (0..windows.len().min(6))
            .map(|_| {
                let (job, windows, signal, owner, name, show) = (job.clone(), windows.clone(), signal.clone(), owner.clone(), name.clone(), show.clone());
                wasm_bindgen_futures::future_to_promise(async move {
                    loop {
                        let wi = {
                            let mut j = job.borrow_mut();
                            if j.next >= windows.len() {
                                break;
                            }
                            j.next += 1;
                            j.next - 1
                        };
                        let mut cursor: Option<String> = None;
                        loop {
                            let (since, until) = &windows[wi];
                            let opt = |v: &Option<String>| v.clone().map_or(JsValue::NULL, JsValue::from);
                            let vars = obj(&[("owner", owner.as_str().into()), ("name", name.as_str().into()), ("cursor", opt(&cursor)), ("since", opt(since)), ("until", opt(until))]);
                            let h = api::history_page(&vars, &signal).await?;
                            if h.is_undefined() || h.is_null() {
                                return Err(dom::error("No history: the repository or its default branch was not found.", None));
                            }
                            {
                                let mut j = job.borrow_mut();
                                j.requests += 1;
                                j.totals[wi] = get_num(&h, "totalCount");
                                for n in items(&get(&h, "nodes")) {
                                    let sha = get_str(&n, "oid").unwrap_or_default();
                                    let c = Counted { sha: sha.clone(), ts: dom::parse_time(get_str(&n, "authoredDate")), a: get_num(&n, "additions").unwrap_or(0.0), d: get_num(&n, "deletions").unwrap_or(0.0) };
                                    j.commits.insert(sha, c);
                                }
                            }
                            let page = get(&h, "pageInfo");
                            cursor = if dom::get_bool(&page, "hasNextPage") { get_str(&page, "endCursor") } else { None };
                            if !peek(|s| current(s, id)).unwrap_or(false) {
                                return Ok(JsValue::NULL);
                            }
                            show();
                            if cursor.is_none() {
                                break;
                            }
                        }
                    }
                    Ok(JsValue::NULL)
                })
            })
            .map(JsValue::from)
            .collect();
        let r = wasm_bindgen_futures::JsFuture::from(js_sys::Promise::all(&workers)).await;
        let aborted = signal.aborted();
        with(|s| {
            s.lines_job = None;
            if !current(s, id) {
                return;
            }
            match r {
                Ok(_) => {
                    let mut commits: Vec<Counted> = job.borrow().commits.values().cloned().collect();
                    commits.sort_by(|a, b| a.ts.total_cmp(&b.ts));
                    let at = dom::epoch().floor();
                    let value = lines_value(at, &commits);
                    let key = repo.to_lowercase();
                    spawn_local(async move {
                        if let Some(db) = idb::open("gitjourney-lines", "counts").await {
                            idb::put(&db, "counts", &key, &value);
                        }
                    });
                    lines_progress(None, "");
                    apply_lines(s, id, Some(at), commits);
                    app::show_timing(s);
                }
                Err(e) => {
                    lines_progress(Some(1.0), &if aborted { "Cancelled.".into() } else { format!("Stopped: {}", dom::message(&e)) });
                    render_lines_box(s);
                }
            }
        });
    });
}

pub fn wire() {
    on_sel("#lines-gql", "click", |_| count_with_graphql());
    on_sel("#lines-cancel", "click", |_| {
        if let Some(Some(c)) = peek(|s| s.lines_job.clone()) {
            c.abort();
        }
    });
}
