//! The leaderboard: the period's authors ranked by commits (gitjourney-core's leaderboard), an
//! author's detail row, the period's commits, and the export menu.

use crate::api::{self, Opts};
use crate::app::{self, WEEK_S};
use crate::dom::{self, all, child, compact, date, date_time, fmt, get, get_str, input, items, make, make_class, obj, on, on_sel, q, set_text, DAY_MONTH_YEAR, MONTH_YEAR};
use crate::js;
use crate::state::{with, CommitRow, Mode, Period, State};
use crate::chart;
use gitjourney_core::timeline;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

/// rows shown before "Show all"
const BOARD_TOP: usize = 25;

fn ms_text(ms: f64) -> String {
    if ms < 0.1 {
        "under 0.1".into()
    } else if ms < 10.0 {
        format!("{ms:.1}")
    } else {
        format!("{ms:.0}")
    }
}

/// A change to the period (or how it's shown), then the board and chart again.
pub fn set_board(s: &mut State, f: impl FnOnce(&mut State)) {
    f(s);
    render(s);
    chart::draw(s);
}

pub fn render(s: &mut State) {
    if s.model.is_none() {
        return;
    }
    let p = s.period();
    for b in all("#board-period button") {
        dom::set_attr(&b, "aria-selected", if app::mode_of(&b) == s.board.mode { "true" } else { "false" });
    }
    set_text("#period-label", &p.label);
    dom::set_disabled("#prev", p.at == 0);
    dom::set_disabled("#next", p.at + 1 >= p.count);

    let m = s.model.as_ref().expect("checked");
    let t = dom::now();
    let rows = timeline::leaderboard(m.w, m.c, &m.data, p.from, p.to).unwrap_or_default();
    let ms = dom::now() - t;
    let total: f64 = rows.iter().map(|r| r.commits as f64).sum();
    let top = rows.first().map_or(1.0, |r| (r.commits as f64).max(1.0));
    let period_weeks = p.to - p.from;
    // (equal commits share a rank: 1, 2, 2, 4)
    let mut ranks = Vec::with_capacity(rows.len());
    let (mut rank, mut prev) = (0, u64::MAX);
    for (i, r) in rows.iter().enumerate() {
        if r.commits != prev {
            rank = i + 1;
            prev = r.commits;
        }
        ranks.push(rank);
    }
    let body = q("#board-body");
    dom::clear(&body);
    dom::toggle_class(&q("table.board"), "no-churn", !m.author_churn);
    if rows.is_empty() {
        let tr = make_class("tr", "board-empty");
        let td: web_sys::HtmlTableCellElement = make("td").unchecked_into();
        td.set_col_span(6);
        td.set_text_content(Some(if s.board.mode == Mode::Week { "No commits this week." } else { "No commits in this period." }));
        let _ = tr.append_child(&td);
        let _ = body.append_child(&tr);
    }
    // (what the export menu exports: this period, every author)
    let w = m.weeks_ts.len();
    let to_ts = if p.to < w { m.weeks_ts[p.to] } else { m.weeks_ts.last().copied().unwrap_or(0.0) + WEEK_S };
    let export_rows: js_sys::Array = rows
        .iter()
        .zip(&ranks)
        .map(|(r, &rank)| {
            let a = &m.contribs[r.index as usize];
            obj(&[
                ("rank", (rank as f64).into()),
                ("login", a.login().into()),
                ("avatar", a.avatar.clone().map_or(JsValue::NULL, JsValue::from)),
                ("commits", (r.commits as f64).into()),
                ("share", (if total > 0.0 { r.commits as f64 / total * 100.0 } else { 0.0 }).into()),
                ("additions", (r.additions as f64).into()),
                ("deletions", (r.deletions as f64).into()),
                ("weeks", r.weeks.into()),
            ])
        })
        .collect();
    let last_board = obj(&[
        ("repo", m.repo.as_str().into()),
        ("name", (if m.info.name.is_empty() { m.repo.as_str() } else { m.info.name.as_str() }).into()),
        ("local", m.local.is_some().into()),
        ("mode", s.board.mode.name().into()),
        ("period", p.label.as_str().into()),
        ("churn", m.author_churn.into()),
        ("periodWeeks", (period_weeks as f64).into()),
        ("fromTs", m.weeks_ts.get(p.from).copied().unwrap_or(0.0).into()),
        ("toTs", to_ts.into()),
        ("rows", export_rows.into()),
    ]);
    let shown = if s.board.show_all { rows.len() } else { rows.len().min(BOARD_TOP) };
    let mut spark: Option<(web_sys::HtmlCanvasElement, usize)> = None;
    for (r, &rank) in rows.iter().zip(&ranks).take(shown) {
        let index = r.index as usize;
        let author = &m.contribs[index];
        let tr = make("tr");
        if rank <= 3 {
            dom::add_class(&tr, "top");
        }
        if s.board.open == Some(index) {
            dom::add_class(&tr, "open");
        }
        tr.set_title("Show this author’s detail");
        on(&tr, "click", move |e| {
            let in_link = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).and_then(|t| t.closest("a").ok().flatten()).is_some();
            if in_link {
                return;
            }
            with(|s| {
                s.board.open = if s.board.open == Some(index) { None } else { Some(index) };
                render(s);
            });
        });
        tr.set_inner_html(
            r#"<td class="rank"></td><td><div class="who"><img alt="" loading="lazy"><a target="_blank" rel="noopener"></a></div></td>
      <td class="num"></td><td class="share"><div class="bar"><span></span><em></em></div></td>
      <td class="num churn"><span class="add"></span> <span class="del"></span></td><td class="num weeks"></td>"#,
        );
        let td = tr.children();
        let cell = |i: u32| -> web_sys::HtmlElement { td.item(i).expect("a cell").unchecked_into() };
        cell(0).set_text_content(Some(&rank.to_string()));
        let img: web_sys::HtmlImageElement = child(&cell(1), "img").unchecked_into();
        let a = child(&cell(1), "a");
        match &author.avatar {
            Some(av) => img.set_src(&format!("{av}{}s=48", if av.contains('?') { "&" } else { "?" })),
            None => img.remove(),
        }
        a.set_text_content(Some(author.login()));
        match &author.url {
            Some(u) => dom::set_attr(&a, "href", u),
            None => {
                let _ = a.remove_attribute("href");
            }
        }
        cell(2).set_text_content(Some(&fmt(r.commits as f64)));
        dom::style(&child(&cell(3), "span"), "width", &format!("{}%", (r.commits as f64 / top * 70.0).max(2.0)));
        let share = r.commits as f64 / total * 100.0;
        let em = child(&cell(3), "em");
        em.set_text_content(Some(&if share < 0.1 { "<0.1%".into() } else if share < 10.0 { format!("{share:.1}%") } else { format!("{share:.0}%") }));
        dom::style(&em, "font-style", "normal");
        if m.author_churn {
            child(&cell(4), ".add").set_text_content(Some(&format!("+{}", compact(r.additions as f64))));
            child(&cell(4), ".del").set_text_content(Some(&format!("−{}", compact(r.deletions as f64))));
        }
        cell(5).set_text_content(Some(&if period_weeks > 1 {
            format!("{} / {}", fmt(r.weeks as f64), fmt(period_weeks as f64))
        } else if r.weeks > 0 {
            "✓".into()
        } else {
            String::new()
        }));
        let _ = body.append_child(&tr);
        if s.board.open == Some(index) {
            let (row, canvas) = detail_row(s, index);
            let _ = body.append_child(&row);
            spark = canvas.map(|c| (c, index));
        }
    }
    let more = q("#board-more");
    more.set_hidden(rows.len() <= BOARD_TOP);
    more.set_text_content(Some(&if s.board.show_all { format!("Show top {BOARD_TOP}") } else { format!("Show all {}", fmt(rows.len() as f64)) }));
    let n = rows.len();
    s.last_board = last_board;
    // (the spark drawn once its row is in the page and has a width)
    if let Some((canvas, index)) = spark {
        chart::draw_spark(s, &canvas, index, &p);
    }
    render_commits(s);
    set_text("#board-timing", &format!("{} author{}, {} commits · ranked in {} ms (wasm)", fmt(n as f64), if n == 1 { "" } else { "s" }, fmt(total), ms_text(ms)));
}

/// The expanded row under an author: their weekly commits over all time and their numbers.
fn detail_row(s: &State, index: usize) -> (web_sys::HtmlElement, Option<web_sys::HtmlCanvasElement>) {
    let m = s.model.as_ref().expect("a model");
    let t = dom::now();
    let a = timeline::author(m.w, m.c, &m.data, index);
    let ms = dom::now() - t;
    let tr = make_class("tr", "detail");
    let td: web_sys::HtmlTableCellElement = make("td").unchecked_into();
    td.set_col_span(6);
    let _ = tr.append_child(&td);
    let Some(a) = a else { return (tr, None) };
    let login = m.contribs[index].login().to_string();
    let ws = &m.weeks_ts;
    let commits = a.commits as f64;
    let (adds, dels) = (a.additions as f64, a.deletions as f64);
    let span = match (a.first, a.last) {
        (Some(f), Some(l)) => (l - f + 1) as f64,
        _ => 0.0,
    };
    let mut facts: Vec<(String, String)> = vec![("Commits".into(), fmt(commits))];
    if m.author_churn {
        facts.push(("Lines".into(), format!("+{} / −{}", compact(adds), compact(dels))));
        if commits > 0.0 {
            facts.push(("Lines per commit".into(), fmt(((adds + dels) / commits).round())));
        }
    }
    facts.push(("Active weeks".into(), format!("{} of {}", fmt(a.active_weeks as f64), fmt(span))));
    facts.push(("Per active week".into(), format!("{:.1}", commits / (a.active_weeks.max(1)) as f64)));
    facts.push(("Longest streak".into(), format!("{} week{}", fmt(a.longest_streak as f64), if a.longest_streak == 1 { "" } else { "s" })));
    if let Some(b) = a.best_week {
        facts.push(("Best week".into(), format!("{} ({})", fmt(a.best as f64), date(ws[b as usize], DAY_MONTH_YEAR))));
    }
    if let (Some(f), Some(l)) = (a.first, a.last) {
        facts.push(("First / last".into(), format!("{} – {}", date(ws[f as usize], MONTH_YEAR), date(ws[l as usize], MONTH_YEAR))));
    }
    td.set_inner_html(r#"<canvas></canvas><div class="facts"></div><button type="button"></button> <span class="muted small"></span>"#);
    let f = child(&td, ".facts");
    for (k, v) in facts {
        let sp = make("span");
        sp.set_inner_html(r#"<span class="muted"></span> <b></b>"#);
        child(&sp, ".muted").set_text_content(Some(&k));
        child(&sp, "b").set_text_content(Some(&v));
        let _ = f.append_child(&sp);
    }
    let btn = child(&td, "button");
    btn.set_text_content(Some(&if s.board.mode == Mode::All { format!("Show {login}’s latest commits") } else { format!("Show {login}’s commits in this {}", s.board.mode.name()) }));
    on(&btn, "click", move |e| {
        e.stop_propagation();
        load_commits(Some(login.clone()));
    });
    child(&td, ".small").set_text_content(Some(&format!("summarised in {} ms (wasm)", if ms < 0.1 { "under 0.1".into() } else { format!("{ms:.1}") })));
    let canvas = td.query_selector("canvas").ok().flatten().map(|c| c.unchecked_into());
    (tr, canvas)
}

fn commits_key(s: &State, p: &Period, author: Option<&str>) -> String {
    format!("{}:{}:{}:{}", s.board.mode.name(), p.from, p.to, author.unwrap_or(""))
}

/// The commit list's heading and button for the current period; a list for another period goes.
pub fn render_commits(s: &mut State) {
    let p = s.period();
    if s.commits.items.is_some() && s.commits.key.as_deref() != Some(&commits_key(s, &p, s.commits.author.as_deref())) {
        s.commits = Default::default();
    }
    let what = if s.board.mode == Mode::All { "Latest commits".to_string() } else { format!("Commits · {}", p.label) };
    set_text("#commits-title", &match &s.commits.author {
        Some(a) => format!("{what} · by {a}"),
        None => what,
    });
    let btn = q("#load-commits");
    btn.set_hidden(s.commits.items.is_some());
    dom::set_disabled("#load-commits", s.commits.loading);
    btn.set_text_content(Some(if s.commits.loading {
        "Loading…"
    } else if s.board.mode == Mode::All {
        "Show the latest 100 (1 API request)"
    } else {
        "Show them (1 API request)"
    }));
    let list = q("#commit-list");
    dom::clear(&list);
    set_text("#commits-note", "");
    let Some(rows) = &s.commits.items else { return };
    for cm in rows {
        let li = make("li");
        li.set_inner_html(r#"<time></time><img alt="" loading="lazy"><span class="login"></span><a class="msg" target="_blank" rel="noopener"></a><code></code>"#);
        child(&li, "time").set_text_content(Some(&if cm.when.is_nan() {
            String::new()
        } else {
            date_time(cm.when, &[("month", "short"), ("day", "numeric"), ("hour", "2-digit"), ("minute", "2-digit")])
        }));
        let img: web_sys::HtmlImageElement = child(&li, "img").unchecked_into();
        match &cm.avatar {
            Some(av) => img.set_src(&format!("{av}{}s=40", if av.contains('?') { "&" } else { "?" })),
            None => dom::style(&img, "visibility", "hidden"),
        }
        child(&li, ".login").set_text_content(Some(&cm.login));
        let msg = child(&li, ".msg");
        msg.set_text_content(Some(cm.message.split('\n').next().unwrap_or("")));
        msg.set_title(&cm.message);
        if let Some(u) = &cm.url {
            dom::set_attr(&msg, "href", u);
        }
        child(&li, "code").set_text_content(Some(&cm.sha.chars().take(7).collect::<String>()));
        let _ = list.append_child(&li);
    }
    let n = rows.len();
    let branch = s.model.as_ref().map(|m| m.info.default_branch.clone()).unwrap_or_default();
    set_text("#commits-note", &if n == 0 {
        "No commits on the default branch in this period.".into()
    } else if s.commits.capped {
        format!("Showing the newest {n} (the API's page size).")
    } else {
        format!("{} commit{} on {branch}.", fmt(n as f64), if n == 1 { "" } else { "s" })
    });
}

fn commit_row(v: &JsValue) -> CommitRow {
    let c = get(v, "commit");
    let when = get_str(&get(&c, "author"), "date").or_else(|| get_str(&get(&c, "committer"), "date"));
    let a = get(v, "author");
    CommitRow {
        sha: get_str(v, "sha").unwrap_or_default(),
        when: dom::parse_time(when),
        avatar: get_str(&a, "avatar_url"),
        login: get_str(&a, "login").or_else(|| get_str(&get(&c, "author"), "name")).unwrap_or_else(|| "unknown".into()),
        message: get_str(&c, "message").unwrap_or_default(),
        url: get_str(v, "html_url"),
    }
}

/// The period's commits (by `author`): one request to GitHub, or from a local history.
pub fn load_commits(author: Option<String>) {
    let ask = with(|s| {
        if s.model.is_none() || s.commits.loading {
            return None;
        }
        let p = s.period();
        let key = commits_key(s, &p, author.as_deref());
        let m = s.model.as_ref().expect("checked");
        let mode = s.board.mode;
        let mut query = vec![("per_page".to_string(), "100".to_string())];
        if mode != Mode::All {
            query.push(("since".into(), dom::iso(m.weeks_ts[p.from])));
            query.push(("until".into(), dom::iso(m.weeks_ts[p.to - 1] + WEEK_S)));
        }
        if let Some(a) = &author {
            query.push(("author".into(), a.clone()));
        }
        // (a local repository: the period's commits from its history, newest first, all of them)
        let local_rows = m.local.as_ref().map(|l| {
            let (from, to) = if mode == Mode::All { (f64::NEG_INFINITY, f64::INFINITY) } else { (m.weeks_ts[p.from], m.weeks_ts[p.to - 1] + WEEK_S) };
            l.commits
                .iter()
                .rev()
                .filter(|c| c.ts >= from && c.ts < to && author.as_ref().is_none_or(|a| &c.author == a))
                .map(|c| CommitRow { sha: c.sha.clone(), when: c.ts, avatar: None, login: c.author.clone(), message: c.msg.clone(), url: None })
                .collect::<Vec<_>>()
        });
        let repo = m.repo.clone();
        s.commits = crate::state::Commits { key: Some(key.clone()), author: author.clone(), items: None, capped: false, loading: true };
        render_commits(s);
        if let Some(rows) = local_rows {
            s.commits.items = Some(rows);
            s.commits.loading = false;
            render_commits(s);
            dom::scroll_into(&q("#commit-list"), web_sys::ScrollLogicalPosition::Nearest);
            return None;
        }
        let qs = web_sys::UrlSearchParams::new().expect("params");
        for (k, v) in &query {
            qs.set(k, v);
        }
        Some((repo, String::from(qs.to_string()), key))
    });
    let Some((repo, qs, key)) = ask else { return };
    spawn_local(async move {
        let r = api::gh(&format!("/repos/{repo}/commits?{qs}"), &Opts::default()).await;
        with(|s| {
            s.commits.loading = false;
            let still = s.model.is_some() && s.commits.key.as_deref() == Some(key.as_str()) && commits_key(s, &s.period(), s.commits.author.as_deref()) == key;
            if !still {
                return; // (the period changed meanwhile)
            }
            match r {
                Ok(a) => {
                    let rows: Vec<CommitRow> = items(&a.data).iter().map(commit_row).collect();
                    s.commits.capped = rows.len() == 100;
                    s.commits.items = Some(rows);
                    render_commits(s);
                    app::show_timing(s);
                    dom::scroll_into(&q("#commit-list"), web_sys::ScrollLogicalPosition::Nearest);
                }
                Err(e) => {
                    s.commits.key = None;
                    set_text("#commits-note", &dom::message(&e));
                    dom::set_disabled("#load-commits", false);
                    set_text("#load-commits", "Try again");
                }
            }
        });
    });
}

fn step_period(d: i64) {
    with(|s| {
        let Some(m) = s.model.as_ref() else { return };
        let clamp = |v: usize, n: usize| (v as i64 + d).clamp(0, n.saturating_sub(1) as i64) as usize;
        match s.board.mode {
            Mode::Week => {
                let w = clamp(s.board.week, m.weeks_ts.len());
                set_board(s, |s| {
                    s.board.week = w;
                    s.board.show_all = false;
                });
            }
            Mode::Month => {
                let mo = clamp(s.board.month, m.months.len());
                set_board(s, |s| {
                    s.board.month = mo;
                    s.board.show_all = false;
                });
            }
            Mode::All => {}
        }
    });
}

pub fn wire() {
    for b in all("#board-period button") {
        let mode = app::mode_of(&b);
        on(&b, "click", move |_| {
            with(|s| {
                if s.model.is_some() {
                    set_board(s, |s| {
                        s.board.mode = mode;
                        s.board.show_all = false;
                    });
                }
            })
        });
    }
    on_sel("#prev", "click", |_| step_period(-1));
    on_sel("#next", "click", |_| step_period(1));
    on_sel("#load-commits", "click", |_| load_commits(None));
    on_sel("#board-more", "click", |_| {
        with(|s| {
            s.board.show_all = !s.board.show_all;
            render(s);
        })
    });
    wire_export();
}

// ------------------------------------------------------------ the export menu

fn export_menu() -> web_sys::HtmlDetailsElement {
    q("#board-export").unchecked_into()
}

fn wire_export() {
    for b in all("#board-export button") {
        let kind = b.dataset().get("kind").unwrap_or_default();
        on(&b, "click", move |_| {
            export_menu().set_open(false);
            let data = crate::state::peek(|s| s.last_board.clone()).unwrap_or(JsValue::NULL);
            if items(&get(&data, "rows")).is_empty() {
                return;
            }
            let kind = kind.clone();
            spawn_local(async move {
                let status = |t: &str| set_text("#board-export-status", t);
                let result: Result<(), JsValue> = async {
                    if kind == "text" {
                        let skip: js_sys::Array = input("#export-skip").value().split(',').map(str::trim).filter(|l| !l.is_empty()).map(JsValue::from_str).collect();
                        let api = obj(&[
                            ("gh", api::gh_function().into()),
                            ("hasToken", Closure::<dyn Fn() -> bool>::new(api::has_token).into_js_value()),
                            ("getRate", Closure::<dyn Fn() -> JsValue>::new(api::rate_js).into_js_value()),
                        ]);
                        let say = Closure::<dyn Fn(String)>::new(|t: String| set_text("#board-export-status", &t)).into_js_value();
                        js::settle(js::export_report(&data, &api, &skip, say.unchecked_ref()).into()).await?;
                        status("Report copied and saved.");
                        dom::after(4000, || set_text("#board-export-status", ""));
                    } else if kind == "csv" {
                        js::settle(js::export_csv(&data)).await?;
                    } else {
                        let sel: web_sys::HtmlSelectElement = q("#export-aspect").unchecked_into();
                        let shape = js::shape_of(&sel.value(), &input("#export-w").value(), &input("#export-h").value());
                        let opts = obj(&[("shape", shape)]);
                        let r = if kind == "image" { js::export_image(&data, &opts) } else { js::export_arcade(&data, &opts) };
                        js::settle(r).await?;
                    }
                    Ok(())
                }
                .await;
                if let Err(e) = result {
                    status(&format!("Export failed: {}", dom::message(&e)));
                    web_sys::console::warn_2(&"gitJourney: export failed:".into(), &e);
                }
            });
        });
    }
    // (the image size: a shape, or custom pixels; remembered on this device)
    let sel: web_sys::HtmlSelectElement = q("#export-aspect").unchecked_into();
    if let Some(saved) = dom::stored("gitjourney-export-size").and_then(|t| js_sys::JSON::parse(&t).ok()).filter(|v| v.is_object()) {
        sel.set_value(&get_str(&saved, "choice").unwrap_or_default());
        let v = |k: &str| {
            let x = get(&saved, k);
            x.as_string().or_else(|| x.as_f64().map(|n| n.to_string())).unwrap_or_default()
        };
        input("#export-w").set_value(&v("w"));
        input("#export-h").set_value(&v("h"));
    }
    let sync = || {
        let sel: web_sys::HtmlSelectElement = q("#export-aspect").unchecked_into();
        q("#export-custom").set_hidden(sel.value() != "custom");
        let saved = obj(&[("choice", sel.value().into()), ("w", input("#export-w").value().into()), ("h", input("#export-h").value().into())]);
        if let Ok(t) = js_sys::JSON::stringify(&saved) {
            dom::store("gitjourney-export-size", &String::from(t));
        }
    };
    for s in ["#export-aspect", "#export-w", "#export-h"] {
        on_sel(s, "change", move |_| sync());
    }
    sync();
    // (the labels to leave out of the open-bug count, remembered per repository)
    let repo = || crate::state::peek(|s| s.model.as_ref().map(|m| m.repo.clone())).flatten().unwrap_or_else(|| "undefined".into());
    if dom::find("#board-export").is_some() {
        on_sel("#board-export", "toggle", move |_| {
            if !export_menu().open() {
                return;
            }
            input("#export-skip").set_value(&dom::stored(&format!("gitjourney-skip:{}", repo())).unwrap_or_default());
        });
    }
    if dom::find("#export-skip").is_some() {
        on_sel("#export-skip", "change", move |_| dom::store(&format!("gitjourney-skip:{}", repo()), &input("#export-skip").value()));
    }
    on(&dom::document(), "click", |e| {
        let Some(d) = dom::find("#board-export") else { return };
        let d: web_sys::HtmlDetailsElement = d.unchecked_into();
        let inside = e.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok()).is_some_and(|t| d.contains(Some(&t)));
        if d.open() && !inside {
            d.set_open(false);
        }
    });
}
