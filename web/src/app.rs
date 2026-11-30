//! The tracker: a public GitHub repository's stats (or a local repository's history), its timeline
//! built by gitjourney-core, shown as a summary, a chart, a leaderboard and detail panels.

use crate::api::{self, Opts};
use crate::dom::{self, all, compact, date, fmt, get, get_bool, get_num, get_str, input, items, obj, on, on_sel, q, set_text, DAY_MONTH_YEAR, MONTH_YEAR};
use crate::js;
use crate::state::{self, defer, peek, with, Author, Extra, Info, Local, Mode, Model, Month, Release, State, Timeline, Timing, Week};
use crate::{board, chart, extras, local};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

pub const WEEK_S: f64 = 7.0 * 86400.0;
pub const DAY_S: f64 = 86400.0;

pub fn set_status(text: &str, error: bool) {
    let s = q("#status");
    s.set_text_content(Some(text));
    dom::toggle_class(&s, "error", error);
}
pub fn status_text() -> String {
    q("#status").text_content().unwrap_or_default()
}

/// While loading: just the git-pipes throbber (the playback loader's), its words for screen readers only.
const THROBBER: &str = r#"<svg class="pl-graph" viewBox="0 0 160 34" role="img">
  <path class="pl-line" d="M8 24 H152" /><path class="pl-branch" d="M44 24 C56 24 56 8 68 8 H104 C116 8 116 24 128 24" />
  <circle class="pl-dot main" style="--i:0" cx="8" cy="24" r="4" /><circle class="pl-dot main" style="--i:1" cx="26" cy="24" r="4" />
  <circle class="pl-dot main" style="--i:2" cx="44" cy="24" r="4" /><circle class="pl-dot side" style="--i:3" cx="68" cy="8" r="4" />
  <circle class="pl-dot main" style="--i:3.5" cx="86" cy="24" r="4" /><circle class="pl-dot side" style="--i:4.5" cx="104" cy="8" r="4" />
  <circle class="pl-dot main" style="--i:5.5" cx="128" cy="24" r="4" /><circle class="pl-dot main" style="--i:6.5" cx="152" cy="24" r="4" />
</svg>"#;
fn set_busy(label: &str) {
    let s = q("#status");
    dom::remove_class(&s, "error");
    s.set_inner_html(THROBBER);
    if let Some(svg) = s.first_element_child() {
        dom::set_attr(&svg, "aria-label", label);
    }
}

/// "owner/repo" from an address: owner/repo, github.com/owner/repo/..., https://…, git@github.com:owner/repo.git
pub fn parse_repo(input: &str) -> Option<String> {
    let mut s = input.trim().trim_end_matches('/');
    if s.len() >= 4 && s[s.len() - 4..].eq_ignore_ascii_case(".git") {
        s = &s[..s.len() - 4];
    }
    let name_ok = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-');
    let lower = s.to_ascii_lowercase();
    let strip = |prefixes: &[&str]| -> Option<usize> {
        prefixes.iter().find(|p| lower.starts_with(*p)).map(|p| p.len())
    };
    // (an address on github.com: its first two parts, whatever follows)
    let rest = strip(&["https://www.github.com/", "http://www.github.com/", "https://github.com/", "http://github.com/", "www.github.com/", "github.com/"])
        .or_else(|| strip(&["ssh://git@github.com/", "ssh://git@github.com:", "git@github.com:", "git@github.com/"]));
    let (owner, repo) = match rest {
        Some(n) => {
            let mut parts = s[n..].split('/');
            let owner = parts.next().unwrap_or("");
            // (the repo's name runs up to anything not allowed in one)
            let repo: String = parts.next().unwrap_or("").chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')).collect();
            (owner.to_string(), repo)
        }
        None => {
            let mut parts = s.splitn(2, '/');
            let (o, r) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            if r.contains('/') {
                return None;
            }
            (o.to_string(), r.to_string())
        }
    };
    (name_ok(&owner) && name_ok(&repo)).then(|| format!("{owner}/{repo}"))
}

/// A `file://name` address: the name (a local repository this browser opened, by its folder's name).
pub fn local_name(input: &str) -> Option<String> {
    let s = input.trim();
    let rest = if s.len() >= 7 && s[..7].eq_ignore_ascii_case("file://") { &s[7..] } else { return None };
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let name = rest.trim_end_matches('/');
    (!name.is_empty() && !name.starts_with('/')).then(|| name.to_string())
}

// ------------------------------------------------------------ the token

pub fn show_token_state() {
    let state = q("#token-state");
    dom::clear(&state);
    let s = dom::make("span");
    let rate = api::rate();
    if api::has_token() {
        s.set_class_name("on");
        s.set_text_content(Some(&match rate {
            Some(r) if r.limit > 60.0 => format!("Using your GitHub token · {}/{} requests left this hour.", fmt(r.rem), fmt(r.limit)),
            _ => "Using your GitHub token.".into(),
        }));
    } else {
        s.set_text_content(Some(&match rate {
            Some(r) => format!("No token: {}/{} requests left this hour.", r.rem, r.limit),
            None => "No token: 60 requests an hour.".into(),
        }));
    }
    let _ = state.append_child(&s);
    set_text("#token-toggle", if api::has_token() { "Change" } else { "Add a token" });
    dom::set_disabled("#token-clear", !api::has_token());
    defer(js::playback_token_changed);
}

async fn save_token_from_form() {
    let value = input("#token-input").value().trim().to_string();
    let msg = q("#token-msg");
    msg.set_class_name("small");
    let fail = |text: &str| {
        msg.set_text_content(Some(text));
        dom::add_class(&msg, "err");
    };
    if value.is_empty() {
        return fail("Paste a token first.");
    }
    if !(20..=255).contains(&value.len()) || !value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return fail("That doesn’t look like a GitHub token.");
    }
    dom::set_disabled("#token-save", true);
    msg.set_text_content(Some("Checking with GitHub…"));
    match api::check_token(&value).await {
        Ok(rate) => {
            api::store_token(&value, input("#token-remember").checked());
            if rate.is_some() {
                api::set_rate(rate);
            }
            input("#token-input").set_value("");
            msg.set_text_content(Some(&match rate {
                Some(r) => format!("Saved. {} of {} requests left this hour.", fmt(r.rem), fmt(r.limit)),
                None => "Saved.".into(),
            }));
            dom::add_class(&msg, "ok");
            show_token_state();
            with(|s| {
                if s.model.is_some() {
                    show_timing(s);
                }
            });
        }
        Err(e) => fail(&e),
    }
    dom::set_disabled("#token-save", false);
}

// ------------------------------------------------------------ load a repository

pub fn go_enabled(s: &State) {
    let empty = input("#repo").value().trim().is_empty();
    dom::set_disabled("#go", s.loading || empty);
}

/// A contributor's stats, as GitHub gives them: who, and per week [ts, additions, deletions, commits].
pub struct Contrib {
    pub author: Author,
    pub weeks: Vec<(f64, u32, u32, u32)>,
}
fn parse_contribs(v: &JsValue) -> Vec<Contrib> {
    items(v)
        .into_iter()
        .filter(|c| !c.is_null() && !c.is_undefined() && js_sys::Array::is_array(&get(c, "weeks")))
        .map(|c| {
            let a = get(&c, "author");
            let n = |w: &JsValue, k: &str| get_num(w, k).unwrap_or(0.0).max(0.0) as u32;
            Contrib {
                author: Author { login: get_str(&a, "login"), avatar: get_str(&a, "avatar_url"), url: get_str(&a, "html_url") },
                weeks: items(&get(&c, "weeks")).iter().map(|w| (get_num(w, "w").unwrap_or(0.0), n(w, "a"), n(w, "d"), n(w, "c"))).collect(),
            }
        })
        .collect()
}
fn parse_info(v: &JsValue) -> Info {
    let n = |k: &str| get_num(v, k).unwrap_or(0.0);
    Info {
        full_name: get_str(v, "full_name").unwrap_or_default(),
        name: get_str(v, "name").unwrap_or_default(),
        html_url: get_str(v, "html_url"),
        description: get_str(v, "description").unwrap_or_default(),
        language: get_str(v, "language"),
        license: get_str(&get(v, "license"), "spdx_id").filter(|s| s != "NOASSERTION"),
        archived: get_bool(v, "archived"),
        stars: n("stargazers_count"),
        forks: n("forks_count"),
        issues: n("open_issues_count"),
        default_branch: get_str(v, "default_branch").unwrap_or_default(),
        pushed_at: dom::parse_time(get_str(v, "pushed_at")),
    }
}
/// GitHub's releases: (name, when, a pre-release), drafts and the unpublished left out.
fn parse_releases(v: &JsValue) -> Vec<(String, f64, bool)> {
    items(v)
        .iter()
        .filter(|r| !get_bool(r, "draft"))
        .filter_map(|r| {
            let ts = dom::parse_time(get_str(r, "published_at"));
            if ts.is_nan() {
                return None;
            }
            let name = get_str(r, "name").filter(|n| !n.is_empty()).or_else(|| get_str(r, "tag_name")).unwrap_or_default();
            Some((name, ts, get_bool(r, "prerelease")))
        })
        .collect()
}

pub fn track(text: String) {
    if peek(|s| s.loading) != Some(false) {
        return;
    }
    if let Some(name) = local_name(&text) {
        local::open_named(name, false);
        return;
    }
    let Some(repo) = parse_repo(&text) else {
        set_status("Enter a GitHub project: owner/repo or a github.com address.", true);
        return;
    };
    with(|s| s.loading = true);
    dom::remove_class(&dom::document().body().expect("a body"), "local");
    dom::set_disabled("#go", true);
    input("#repo").set_value(&repo);
    input("#repo2").set_value(&repo);
    // (the address: this repo, keeping the fight's place if it's the same repo)
    let loc = dom::window().location();
    let cur = web_sys::UrlSearchParams::new_with_str(&loc.search().unwrap_or_default()).expect("params");
    let next = web_sys::UrlSearchParams::new().expect("params");
    next.set("repo", &repo);
    if cur.get("repo").is_some_and(|r| r.eq_ignore_ascii_case(&repo)) {
        for k in ["fight", "battle", "room"] {
            if let Some(v) = cur.get(k) {
                next.set(k, &v);
            }
        }
    }
    let _ = dom::window().history().map(|h| h.replace_state_with_url(&JsValue::NULL, "", Some(&format!("?{}", String::from(next.to_string())))));
    set_busy(&format!("Fetching {repo}"));
    spawn_local(async move {
        let t0 = dom::now();
        let r2 = repo.clone();
        let stats_opts = Opts { stats: true, on_wait: Some(Rc::new(move |n| set_status(&format!("GitHub is computing {r2}’s stats… ({})", n + 1), false))), ..Opts::default() };
        let ask = |path: String, o: Opts| async move { api::gh(&path, &o).await };
        let (info, stats, releases) = (
            ask(format!("/repos/{repo}"), Opts::default()),
            ask(format!("/repos/{repo}/stats/contributors"), stats_opts),
            ask(format!("/repos/{repo}/releases?per_page=100"), Opts::default()),
        );
        let (info, stats, releases) = join3(info, stats, releases).await;
        let result = (|| -> Result<(), JsValue> {
            let (info, stats, releases) = (info?, stats?, releases?);
            let fetch = dom::now() - t0;
            let contribs = parse_contribs(&stats.data);
            let n = contribs.len();
            let capped = items(&releases.data).len() == 100;
            let timing = Timing { fetch, requests: info.requests + stats.requests + releases.requests, cached: info.cached && stats.cached && releases.cached, ..Timing::default() };
            present(&repo, parse_info(&info.data), contribs, parse_releases(&releases.data), capped, timing, None);
            set_status(if n > 0 { "" } else { "No commit stats for this repo yet (empty, or GitHub has not computed them)." }, false);
            Ok(())
        })();
        if let Err(e) = result {
            set_status(&dom::message(&e), true);
        }
        with(|s| {
            s.loading = false;
            go_enabled(s);
        });
    });
}

/// Three futures at once (as Promise.all, failing as each would).
async fn join3<A, B, C>(a: impl std::future::Future<Output = A> + 'static, b: impl std::future::Future<Output = B> + 'static, c: impl std::future::Future<Output = C> + 'static) -> (A, B, C)
where
    A: 'static,
    B: 'static,
    C: 'static,
{
    use std::cell::RefCell;
    let (ra, rb, rc) = (Rc::new(RefCell::new(None)), Rc::new(RefCell::new(None)), Rc::new(RefCell::new(None)));
    let (wa, wb, wc) = (ra.clone(), rb.clone(), rc.clone());
    let pa = wasm_bindgen_futures::future_to_promise(async move {
        *wa.borrow_mut() = Some(a.await);
        Ok(JsValue::NULL)
    });
    let pb = wasm_bindgen_futures::future_to_promise(async move {
        *wb.borrow_mut() = Some(b.await);
        Ok(JsValue::NULL)
    });
    let pc = wasm_bindgen_futures::future_to_promise(async move {
        *wc.borrow_mut() = Some(c.await);
        Ok(JsValue::NULL)
    });
    let all = js_sys::Promise::all(&js_sys::Array::of3(&pa, &pb, &pc));
    let _ = wasm_bindgen_futures::JsFuture::from(all).await;
    fn take<T>(r: Rc<RefCell<Option<T>>>) -> T {
        r.borrow_mut().take().expect("done")
    }
    (take(ra), take(rb), take(rc))
}

// ------------------------------------------------------------ show a repository

/// Calendar months (UTC) as week ranges: a week belongs to the month it starts in.
fn months_of(weeks_ts: &[f64]) -> Vec<Month> {
    let mut months: Vec<(i32, Month)> = Vec::new();
    for (i, &ts) in weeks_ts.iter().enumerate() {
        let (y, m, _, _) = dom::utc_fields(ts);
        let key = y * 12 + m;
        match months.last_mut() {
            Some((k, last)) if *k == key => last.to = i + 1,
            _ => months.push((key, Month { from: i, to: i + 1, label: date(ts, &[("year", "numeric"), ("month", "long"), ("timeZone", "UTC")]) })),
        }
    }
    months.into_iter().map(|(_, m)| m).collect()
}

/// Shows a repository: the timeline from its contributors' weeks (GitHub's stats, or counted from
/// a local history), its releases, and the panels.
pub fn present(repo: &str, info: Info, contribs: Vec<Contrib>, releases: Vec<(String, f64, bool)>, releases_capped: bool, mut timing: Timing, local: Option<Local>) {
    // per-contributor weeks → one week axis, packed
    let tp = dom::now();
    let mut weeks_ts: Vec<f64> = contribs.iter().flat_map(|c| c.weeks.iter().map(|w| w.0)).collect();
    weeks_ts.sort_by(|a, b| a.total_cmp(b));
    weeks_ts.dedup();
    let (w, c) = (weeks_ts.len(), contribs.len());
    let mut data = vec![0u32; w * c * 3];
    for (ci, ct) in contribs.iter().enumerate() {
        for &(ts, a, d, n) in &ct.weeks {
            let wi = weeks_ts.partition_point(|&x| x < ts);
            let o = (ci * w + wi) * 3;
            data[o] = n;
            data[o + 1] = a;
            data[o + 2] = d;
        }
    }
    timing.pack = dom::now() - tp;
    let tw = dom::now();
    let t = gitjourney_core::timeline::build(w, c, &data).expect("packed to fit");
    timing.wasm = dom::now() - tw;
    timing.cells = w * c;
    let weeks: Vec<Week> = t
        .weeks
        .iter()
        .map(|x| Week { commits: x.commits as f64, additions: x.additions as f64, deletions: x.deletions as f64, active: x.active as f64, smooth: x.smooth as f64, cumulative: x.cumulative as f64, net_lines: x.net_lines as f64 })
        .collect();
    let max = |f: fn(&Week) -> f64| weeks.iter().map(f).fold(0.0, f64::max);
    let tl = Timeline {
        max_additions: max(|w| w.additions),
        max_deletions: max(|w| w.deletions),
        total: weeks.last().map_or(0.0, |w| w.cumulative),
        weeks,
        contributors: t.contributors,
        busiest: t.busiest,
        first_active: t.first_active,
        last_active: t.last_active,
    };
    let week_at = |ts: f64| weeks_ts.partition_point(|&x| x <= ts).checked_sub(1);
    let releases: Vec<Release> = releases.into_iter().filter(|r| week_at(r.1).is_some()).map(|(name, ts, pre)| Release { name, ts, pre }).collect();
    let churn = tl.max_additions + tl.max_deletions > 0.0;
    let months = months_of(&weeks_ts);
    let is_local = local.is_some();
    let latest = tl.last_active.unwrap_or(w.saturating_sub(1));
    let local_play = local.as_ref().map(|l| (l.name.clone(), l.commits_js.clone()));
    let model_id = with(|s| {
        let id = s.next_id;
        s.next_id += 1;
        let model = Model {
            id,
            repo: repo.to_string(),
            info,
            local,
            weeks_ts,
            tl,
            data,
            w,
            c,
            contribs: contribs.into_iter().map(|c| c.author).collect(),
            releases,
            releases_capped,
            has_churn: churn,
            author_churn: churn,
            timing,
            months,
            extras: [Extra::Idle, Extra::Idle, Extra::Idle],
            daily: None,
            punch: None,
            languages: None,
            lines: None,
        };
        s.board.month = model.month_of(latest);
        s.board.week = latest;
        s.board.open = None;
        s.board.show_all = false;
        s.commits = Default::default();
        s.model = Some(model);
        chart::leave();
        s.zoom = None;
        id
    });
    // (the playback and the fight start over: not while the state's borrowed, they ask it things)
    match local_play {
        Some((name, commits)) => js::play_local(&name, &commits),
        None => js::reset_playback(repo),
    }
    js::reset_fighter();
    with(|s| {
        show_summary(s);
        q("#result").set_hidden(false);
        dom::add_class(&dom::document().body().expect("a body"), "loaded");
        board::render(s);
        chart::draw(s);
    });
    // the detail panels load lazily: languages at once; the heavy stats panels only when scrolled
    // into view, or filled for free from the downloaded history
    if is_local {
        for p in state::Panel::ALL {
            extras::fetch(model_id, p);
        }
    } else {
        if api::rate().is_none_or(|r| r.rem >= 15.0) || api::has_token() {
            extras::fetch(model_id, state::Panel::Languages);
        }
        extras::schedule_lazy(model_id);
    }
    // line counts per commit: a saved count shows at once
    extras::restore_lines(model_id);
    with(extras::render_lines_box);
}

fn stats_into(el: &web_sys::HtmlElement, rows: &[(String, String)]) {
    dom::clear(el);
    for (v, k) in rows {
        let d = dom::make_class("div", "stat");
        let (vv, kk) = (dom::make_class("div", "v"), dom::make_class("div", "k"));
        vv.set_text_content(Some(v));
        kk.set_text_content(Some(k));
        let _ = d.append_child(&vv);
        let _ = d.append_child(&kk);
        let _ = el.append_child(&d);
    }
}
pub fn stats(sel: &str, rows: &[(String, String)]) {
    stats_into(&q(sel), rows);
}

fn show_summary(s: &State) {
    let m = s.model.as_ref().expect("a model");
    let (info, tl) = (&m.info, &m.tl);
    let a = q("#r-name");
    a.set_text_content(Some(&info.full_name));
    match &info.html_url {
        Some(u) => dom::set_attr(&a, "href", u),
        None => {
            let _ = a.remove_attribute("href");
        }
    }
    set_text("#r-desc", &info.description);
    let meta: Vec<String> = [info.language.clone(), info.license.clone(), info.archived.then(|| "archived".to_string())].into_iter().flatten().collect();
    set_text("#r-meta", &meta.join(" · "));
    let span = match (tl.first_active, tl.last_active) {
        (Some(a), Some(b)) => format!("{} – {}", date(m.weeks_ts[a], MONTH_YEAR), date(m.weeks_ts[b], MONTH_YEAR)),
        _ => "–".into(),
    };
    let (busiest, when) = match tl.busiest {
        Some(b) => (fmt(tl.weeks[b].commits), format!("busiest week ({})", date(m.weeks_ts[b], DAY_MONTH_YEAR))),
        None => ("–".into(), "busiest week".into()),
    };
    // (the stats endpoint lists the top authors only: 100 or 500 depending on GitHub's limit)
    let n = m.contribs.len();
    let capped = n >= 100;
    let local = m.local.is_some();
    let mut rows: Vec<(String, String)> = Vec::new();
    // (stars, forks and issues are GitHub's: not for a local repository)
    if !local {
        rows.push((compact(info.stars), "stars".into()));
        rows.push((compact(info.forks), "forks".into()));
        rows.push((compact(info.issues), "open issues + PRs".into()));
    }
    rows.push((fmt(tl.total), if capped { format!("commits (top {n} authors)") } else { format!("commits on {}", info.default_branch) }));
    rows.push((fmt(n as f64) + if capped { "+" } else { "" }, "contributors".into()));
    rows.push((busiest, when));
    rows.push((fmt(m.releases.len() as f64) + if m.releases_capped { "+" } else { "" }, if local { "tags" } else { "releases" }.into()));
    rows.push((span, "active".into()));
    rows.push((date(info.pushed_at, DAY_MONTH_YEAR), if local { "last commit" } else { "last push" }.into()));
    stats("#r-stats", &rows);
    q("#lg-churn").set_hidden(!m.has_churn);
}

/// The timing line under the chart: where the time went, and what's left of the hour's requests.
pub fn show_timing(s: &State) {
    let Some(m) = s.model.as_ref() else { return };
    let t = &m.timing;
    let f = |ms: f64| {
        (if ms < 0.1 {
            "under 0.1".to_string()
        } else if ms < 10.0 {
            format!("{ms:.1}")
        } else {
            format!("{ms:.0}")
        }) + " ms"
    };
    let fetch_part = (if t.cached { "from this tab’s cache".to_string() } else { format!("{} request{}", t.requests, if t.requests == 1 { "" } else { "s" }) })
        + &(if t.extra_requests > 0 { format!(", then {} for the detail panels", t.extra_requests) } else { String::new() });
    let mut parts = vec![
        if m.local.is_some() { format!("Read <b>{}</b> (from this computer, no requests)", f(t.fetch)) } else { format!("Fetch <b>{}</b> ({fetch_part})", f(t.fetch)) },
        format!("pack <b>{}</b>", f(t.pack)),
        format!("wasm <b>{}</b> ({} contributor-weeks)", f(t.wasm), fmt(t.cells as f64)),
        format!("draw <b>{}</b>", f(t.render)),
    ];
    if let Some(d) = t.detail {
        parts.insert(3, format!("days + hours <b>{}</b>", f(d)));
    }
    if let Some(r) = api::rate() {
        parts.push(format!("API {}/{} left this hour", r.rem, r.limit));
    }
    let note = if let Some(l) = &m.lines {
        format!("<br>Lines added and removed: counted with GitHub GraphQL, {} commits (all authors).", fmt(l.commits.len() as f64))
    } else if !m.has_churn && m.tl.total > 0.0 {
        "<br>No line counts: GitHub omits them for repositories with 10,000 or more commits. Count them below.".into()
    } else {
        String::new()
    };
    q("#timing").set_inner_html(&(parts.join(" · ") + &note));
}

// ------------------------------------------------------------ the page's wiring

pub fn start() {
    // the repository boxes (the hero's and the top bar's, kept in step) and the examples
    on_sel("#form", "submit", |e| {
        e.prevent_default();
        track(input("#repo").value());
    });
    on_sel("#form2", "submit", |e| {
        e.prevent_default();
        track(input("#repo2").value());
    });
    on_sel("#repo2", "input", |_| {
        input("#repo").set_value(&input("#repo2").value());
        with(|s| go_enabled(s));
    });
    on_sel("#repo", "input", |_| {
        input("#repo2").set_value(&input("#repo").value());
        with(|s| go_enabled(s));
    });
    on_sel("#topbar-logo", "click", |e| {
        e.prevent_default();
        let o = web_sys::ScrollToOptions::new();
        o.set_top(0.0);
        o.set_behavior(web_sys::ScrollBehavior::Smooth);
        dom::window().scroll_to_with_scroll_to_options(&o);
    });
    for b in all(".examples button") {
        let repo = b.dataset().get("repo").unwrap_or_default();
        on(&b, "click", move |_| track(repo.clone()));
    }
    local::wire();
    chart::wire();
    board::wire();
    extras::wire();
    // the token panel
    on_sel("#token-toggle", "click", |_| {
        let panel = q("#token-panel");
        panel.set_hidden(!panel.hidden());
        dom::set_attr(&q("#token-toggle"), "aria-expanded", if panel.hidden() { "false" } else { "true" });
        input("#token-remember").set_checked(api::token_remembered());
        set_text("#token-msg", "");
        if !panel.hidden() {
            let _ = input("#token-input").focus();
        }
    });
    on_sel("#token-panel", "submit", |e| {
        e.prevent_default();
        spawn_local(save_token_from_form());
    });
    on_sel("#token-clear", "click", |_| {
        api::store_token("", false);
        api::set_rate(None);
        input("#token-input").set_value("");
        let msg = q("#token-msg");
        msg.set_class_name("small");
        msg.set_text_content(Some("Removed from this browser."));
        show_token_state();
        with(|s| show_timing(s));
    });
    on_sel("#token-remember", "change", |e| {
        let on = e.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()).is_some_and(|i| i.checked());
        let t = api::token();
        if !t.is_empty() {
            api::store_token(&t, on);
        }
    });
    // the playback and the fight: they ask through the same gh, see the same token and counts
    let deps = obj(&[
        ("gh", api::gh_function().into()),
        ("fmt", dom::number_formatter()),
        ("hasToken", Closure::<dyn Fn() -> bool>::new(api::has_token).into_js_value()),
        ("getRate", Closure::<dyn Fn() -> JsValue>::new(api::rate_js).into_js_value()),
        // (the tracker's weekly commit counts: the playback's density bars over all time, free)
        ("weekly", Closure::<dyn Fn() -> JsValue>::new(|| {
            peek(|s| {
                s.model.as_ref().map_or(JsValue::NULL, |m| {
                    let ts: js_sys::Array = m.weeks_ts.iter().map(|&t| JsValue::from_f64(t)).collect();
                    let commits: js_sys::Array = m.tl.weeks.iter().map(|w| JsValue::from_f64(w.commits)).collect();
                    obj(&[("weeksTs", ts.into()), ("commits", commits.into())])
                })
            })
            .unwrap_or(JsValue::NULL)
        })
        .into_js_value()),
        ("daily", Closure::<dyn Fn() -> JsValue>::new(|| {
            peek(|s| {
                s.model.as_ref().and_then(|m| m.daily.as_ref()).map_or(JsValue::NULL, |d| {
                    let counts: js_sys::Array = d.counts.iter().map(|&c| JsValue::from(c)).collect();
                    obj(&[("startTs", d.start_ts.into()), ("counts", counts.into())])
                })
            })
            .unwrap_or(JsValue::NULL)
        })
        .into_js_value()),
        // (a commit's counted lines, for the strip's tooltip)
        ("lineCounts", Closure::<dyn Fn(String) -> JsValue>::new(|sha: String| {
            peek(|s| {
                s.model.as_ref().and_then(|m| m.lines.as_ref()).and_then(|l| l.map.get(&sha)).map_or(JsValue::NULL, |&(a, d)| js_sys::Array::of2(&a.into(), &d.into()).into())
            })
            .unwrap_or(JsValue::NULL)
        })
        .into_js_value()),
    ]);
    js::init_playback(&deps);
    js::init_fighter();
    extras::listen_history();
    show_token_state();
    // ready: the repository in the address, if any
    set_status("", false);
    with(|s| go_enabled(s));
    let search = dom::window().location().search().unwrap_or_default();
    let repo = web_sys::UrlSearchParams::new_with_str(&search).ok().and_then(|p| p.get("repo"));
    if let Some(r) = repo {
        match local_name(&r) {
            Some(name) => local::open_named(name, true),
            None => track(r),
        }
    }
}

/// A Model's lifetime check, for jobs that outlive it: still the one shown?
pub fn current(s: &State, id: u32) -> bool {
    s.model.as_ref().is_some_and(|m| m.id == id)
}

/// The mode a board button names.
pub fn mode_of(b: &web_sys::HtmlElement) -> Mode {
    Mode::from_name(&b.dataset().get("mode").unwrap_or_default())
}
