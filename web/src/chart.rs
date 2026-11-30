//! The timeline chart (a 2D canvas): commits by day or week with their average, releases, lines
//! added and removed, lines of code, the top authors' lanes, the time axis; hovering it, dragging
//! across it to zoom, clicking it to pick a week. And an author's spark in the leaderboard.

use crate::app::{DAY_S, WEEK_S};
use crate::board;
use crate::dom::{self, compact, date, fmt, on, on_sel, q, DAY_MONTH_YEAR};
use crate::state::{peek, with, Drag, Item, Layout, Mode, Period, Series, State};
use std::f64::consts::PI;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::CanvasRenderingContext2d as Ctx;

/// contributor rows drawn
const LANES: usize = 12;

pub struct Colors {
    pub fg: String,
    pub muted: String,
    pub line: String,
    pub grid: String,
    pub accent: String,
    pub add: String,
    pub del: String,
    pub release: String,
}
/// The page's colour tokens (light or dark, as it's showing).
pub fn colors() -> Colors {
    let cs = dom::window().get_computed_style(&dom::document().document_element().expect("html")).ok().flatten().expect("styles");
    let v = |n: &str| cs.get_property_value(n).unwrap_or_default().trim().to_string();
    Colors { fg: v("--fg"), muted: v("--muted"), line: v("--line"), grid: v("--grid"), accent: v("--accent"), add: v("--add"), del: v("--del"), release: v("--release") }
}

/// A #rgb / #rrggbb token at alpha `a`, as rgba() (canvas fill styles).
pub fn with_alpha(color: &str, a: f64) -> String {
    let h = color.trim_start_matches('#');
    let h: String = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect() } else { h.chars().take(6).collect() };
    match u32::from_str_radix(&h, 16) {
        Ok(n) if !h.is_empty() => format!("rgba({}, {}, {}, {a})", (n >> 16) & 255, (n >> 8) & 255, n & 255),
        _ => color.to_string(),
    }
}

fn nice_max(v: f64) -> f64 {
    if v <= 0.0 {
        return 1.0;
    }
    let p = 10f64.powf(v.log10().floor());
    for m in [1.0, 1.2, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0] {
        if m * p >= v {
            return m * p;
        }
    }
    10.0 * p
}

fn context(canvas: &web_sys::HtmlCanvasElement) -> Ctx {
    canvas.get_context("2d").ok().flatten().expect("a 2d canvas").unchecked_into()
}

/// An author's commits per week, all time, with the leaderboard's period shaded.
pub fn draw_spark(s: &State, canvas: &web_sys::HtmlCanvasElement, index: usize, p: &Period) {
    let Some(m) = s.model.as_ref() else { return };
    let c = colors();
    let dpr = dom::window().device_pixel_ratio().max(1.0);
    let (w, h) = (canvas.client_width() as f64, canvas.client_height() as f64);
    if w == 0.0 {
        return;
    }
    canvas.set_width((w * dpr).round() as u32);
    canvas.set_height((h * dpr).round() as u32);
    let ctx = context(canvas);
    let _ = ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
    let ww = m.w;
    let max = (0..ww).map(|i| m.commits_of(index, i) as f64).fold(1.0, f64::max);
    let step = w / ww.max(1) as f64;
    let bw = (if step > 3.0 { step - 1.0 } else { step }).max(1.0);
    if s.board.mode != Mode::All {
        ctx.set_fill_style_str(&with_alpha(&c.accent, 0.14));
        ctx.fill_rect(p.from as f64 * step, 0.0, ((p.to - p.from) as f64 * step).max(2.0), h);
    }
    ctx.set_fill_style_str(&with_alpha(&c.accent, 0.8));
    for i in 0..ww {
        let v = m.commits_of(index, i) as f64;
        if v == 0.0 {
            continue;
        }
        let bh = (v / max * (h - 4.0)).max(1.5);
        ctx.fill_rect(i as f64 * step, h - bh, bw, bh);
    }
    ctx.set_fill_style_str(&c.muted);
    ctx.set_font("10px system-ui, sans-serif");
    ctx.set_text_baseline("top");
    let _ = ctx.fill_text(&format!("{} / week", fmt(max)), 2.0, 1.0);
}

/// the whole history's range: the first week to the end of the last
fn full_range(s: &State) -> (f64, f64) {
    let ws = &s.model.as_ref().expect("a model").weeks_ts;
    let t1 = ws.last().map_or(dom::epoch(), |l| l + WEEK_S);
    (ws.first().copied().unwrap_or(t1 - WEEK_S), t1)
}

struct Tick {
    ts: f64,
    label: String,
    mid: Option<f64>,
}

/// Time ticks for [t0, t1] over `width` px: hours, days, weeks, months or years, labelled. `utc`:
/// days and hours by UTC (the daily bars are UTC days, as GitHub counts them); a day tick's label
/// then sits under the middle of its day (`mid`).
fn time_ticks(t0: f64, t1: f64, width: f64, utc: bool) -> Vec<Tick> {
    let (span, h, d) = (t1 - t0, 3600.0, DAY_S);
    let steps = [6.0 * h, 12.0 * h, d, 2.0 * d, 7.0 * d, 14.0 * d, 30.44 * d, 91.3 * d, 182.6 * d, 365.25 * d, 2.0 * 365.25 * d, 5.0 * 365.25 * d];
    let step = steps.iter().copied().find(|st| st / span * width >= 70.0).unwrap_or(steps[steps.len() - 1]);
    let mut out: Vec<Tick> = Vec::new();
    let month_day = |ts: f64, tz: bool| {
        if tz {
            date(ts, &[("month", "short"), ("day", "numeric"), ("timeZone", "UTC")])
        } else {
            date(ts, &[("month", "short"), ("day", "numeric")])
        }
    };
    if utc && step < 28.0 * d {
        // (whole UTC days or hours: plain arithmetic on the epoch; week steps start on Sundays,
        // as GitHub's weeks do: day 0 of the epoch was a Thursday)
        let off = if step % (7.0 * d) == 0.0 { 3.0 * d } else { 0.0 };
        let mut ts = ((t0 - off) / step).ceil() * step + off;
        while ts <= t1 && out.len() < 500 {
            let (_, _, day, hour) = dom::utc_fields(ts);
            let label = if step < d {
                if hour == 0 {
                    month_day(ts, true)
                } else {
                    format!("{hour:02}:00")
                }
            } else if day == 1 || out.is_empty() {
                month_day(ts, true)
            } else {
                day.to_string()
            };
            out.push(Tick { ts, label, mid: Some(if step == d { ts + d / 2.0 } else { ts }) });
            ts += step;
        }
        return out;
    }
    let (y, mo, da, hr) = dom::local_fields(t0);
    let mut t = if step < d {
        let n = (step / h) as i32;
        dom::local_time(y, mo, da, ((hr as f64 / n as f64).ceil() as i32) * n)
    } else if step < 28.0 * d {
        dom::local_time(y, mo, da + 1, 0)
    } else if step < 365.0 * d {
        // (every n months, on months that divide the year evenly: quarters on Jan/Apr/Jul/Oct)
        let n = (step / (30.44 * d)).round() as i32;
        dom::local_time(y, (((mo + 1) as f64 / n as f64).ceil() as i32) * n, 1, 0)
    } else {
        dom::local_time(y + 1, 0, 1, 0)
    };
    let mut guard = 0;
    while t <= t1 && guard < 500 {
        guard += 1;
        let (ty, tm, td, th) = dom::local_fields(t);
        let label = if step < d {
            if th == 0 {
                month_day(t, false)
            } else {
                format!("{th:02}:00")
            }
        } else if step < 28.0 * d {
            if td == 1 || out.is_empty() {
                month_day(t, false)
            } else {
                td.to_string()
            }
        } else if step < 365.0 * d {
            if tm == 0 {
                ty.to_string()
            } else if step > 60.0 * d {
                date(t, &[("month", "short"), ("year", "numeric")])
            } else {
                date(t, &[("month", "short")])
            }
        } else {
            ty.to_string()
        };
        out.push(Tick { ts: t, label, mid: None });
        t = if step < d {
            t + step
        } else if step < 28.0 * d {
            dom::local_time(ty, tm, td + (step / d).round() as i32, 0)
        } else if step < 365.0 * d {
            dom::local_time(ty, tm + (step / (30.44 * d)).round() as i32, 1, 0)
        } else {
            dom::local_time(ty + (step / (365.25 * d)).round() as i32, 0, 1, 0)
        };
    }
    out
}

/// Bars for the view: by day where the daily data (the last 52 weeks) covers most of it and there
/// is room, else by week. Weeks before the daily data, in a daily view, are per-day averages
/// (`avg`), drawn lighter.
fn series_for(s: &State, v0: f64, v1: f64, plot_w: f64) -> Series {
    let m = s.model.as_ref().expect("a model");
    let days = (v1 - v0) / DAY_S;
    if let Some(d) = &m.daily {
        let covered = (v1 - v0.max(d.start_ts)) / (v1 - v0);
        if !d.smooth.is_empty() && covered >= 0.5 && plot_w / days >= 2.0 {
            let mut items = Vec::new();
            for (i, w) in m.tl.weeks.iter().enumerate() {
                let ts = m.weeks_ts[i];
                if ts >= d.start_ts || ts + WEEK_S <= v0 || ts >= v1 {
                    continue;
                }
                items.push(Item { ts, span: WEEK_S.min(d.start_ts - ts), commits: w.commits / 7.0, smooth: w.smooth / 7.0, avg: true });
            }
            for (i, &c) in d.counts.iter().enumerate() {
                let ts = d.start_ts + i as f64 * DAY_S;
                if ts + DAY_S <= v0 || ts >= v1 {
                    continue;
                }
                items.push(Item { ts, span: DAY_S, commits: c as f64, smooth: d.smooth.get(i).copied().unwrap_or(0.0) as f64, avg: false });
            }
            return Series { daily: true, items };
        }
    }
    let items = m
        .tl
        .weeks
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            let ts = m.weeks_ts[*i];
            ts + WEEK_S > v0 && ts < v1
        })
        .map(|(i, w)| Item { ts: m.weeks_ts[i], span: WEEK_S, commits: w.commits, smooth: w.smooth, avg: false })
        .collect();
    Series { daily: false, items }
}

pub fn draw(s: &mut State) {
    if s.model.is_none() {
        return;
    }
    let t0 = dom::now();
    let c = colors();
    let canvas: web_sys::HtmlCanvasElement = q("#canvas").unchecked_into();
    let ctx = context(&canvas);
    let css_w = q("#chart").client_width() as f64;
    let dpr = dom::window().device_pixel_ratio().max(1.0);
    let narrow = css_w < 600.0;
    let (l, r) = (if narrow { 86.0 } else { 132.0 }, 10.0);
    let period = (s.board.mode != Mode::All).then(|| s.period());
    let (f0, f1) = full_range(s);
    let (v0, v1) = s.zoom.unwrap_or((f0, f1));
    let plot_w = css_w - l - r;
    let series = series_for(s, v0, v1, plot_w);
    let m = s.model.as_ref().expect("checked");
    let (tl, weeks_ts) = (&m.tl, &m.weeks_ts);
    let has_churn = m.has_churn;
    let lanes: Vec<(usize, f64)> = tl.contributors.iter().filter(|x| x.commits > 0).take(LANES).map(|x| (x.index as usize, x.commits as f64)).collect();
    let (h_com, h_ch, lane, ax, gap) = (if narrow { 170.0 } else { 220.0 }, if has_churn { if narrow { 70.0 } else { 90.0 } } else { 0.0 }, 16.0, 24.0, 16.0);
    // (lines of code over time: from the weekly churn, so only where GitHub gives it)
    let h_loc = if has_churn { if narrow { 48.0 } else { 60.0 } } else { 0.0 };
    // (releases get a thin strip of dots above the bars)
    let y_rel = 8.0;
    let y_com = if m.releases.is_empty() { 8.0 } else { 22.0 };
    let y_ch = y_com + h_com + gap;
    let y_loc = y_ch + h_ch + if has_churn { gap } else { 0.0 };
    let y_lanes = y_loc + h_loc + if h_loc > 0.0 { gap } else { 0.0 } + 6.0;
    let y_ax = y_lanes + lanes.len() as f64 * lane + 4.0;
    let css_h = y_ax + ax;
    canvas.set_width((css_w * dpr).round() as u32);
    canvas.set_height((css_h * dpr).round() as u32);
    dom::style(&canvas, "height", &format!("{css_h}px"));
    let _ = ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
    ctx.clear_rect(0.0, 0.0, css_w, css_h);
    let x_t = |ts: f64| l + (ts - v0) / (v1 - v0) * plot_w;
    // (a span's bar: x and width, a pixel apart when there is room)
    let bar = |ts: f64, span: f64| {
        let (a, b) = (x_t(ts), x_t(ts + span));
        let w = b - a;
        (a, (if w > 3.0 { w - 1.0 } else { w }).max(1.0))
    };
    let unit = if series.daily { "day" } else { "week" };
    ctx.set_font("11px system-ui, sans-serif");
    ctx.set_text_baseline("middle");
    // (the data is clipped to the plot; labels sit outside it)
    let clip = || {
        ctx.save();
        ctx.begin_path();
        ctx.rect(l, 0.0, plot_w, css_h);
        ctx.clip();
    };

    // the leaderboard's period, shaded behind everything
    clip();
    if let Some(p) = &period {
        if !m.months.is_empty() && p.to > p.from {
            let (a, b) = (x_t(weeks_ts[p.from]), x_t(weeks_ts[p.to - 1] + WEEK_S));
            ctx.set_fill_style_str(&with_alpha(&c.accent, 0.12));
            ctx.fill_rect(a, y_com, (b - a).max(2.0), y_ax - y_com);
        }
    }
    ctx.restore();

    // commits per day or week: grid, bars, average
    let top = nice_max(series.items.iter().map(|it| it.commits).fold(0.0, f64::max));
    let y_c = |v: f64| y_com + h_com - v / top * h_com;
    ctx.set_stroke_style_str(&c.grid);
    ctx.set_fill_style_str(&c.muted);
    ctx.set_text_align("right");
    ctx.set_line_width(1.0);
    for k in 0..=4 {
        let v = top * k as f64 / 4.0;
        let y = y_c(v).round() + 0.5;
        ctx.begin_path();
        ctx.move_to(l, y);
        ctx.line_to(css_w - r, y);
        ctx.stroke();
        let _ = ctx.fill_text(&compact(v), l - 6.0, y);
    }
    ctx.save();
    let _ = ctx.translate(12.0, y_com + h_com / 2.0);
    let _ = ctx.rotate(-PI / 2.0);
    ctx.set_text_align("center");
    let _ = ctx.fill_text(&format!("commits / {unit}"), 0.0, 0.0);
    ctx.restore();

    clip();
    for it in &series.items {
        if it.commits == 0.0 {
            continue;
        }
        ctx.set_fill_style_str(&with_alpha(&c.accent, if it.avg { 0.2 } else { 0.45 }));
        let (x, w) = bar(it.ts, it.span);
        let y = y_c(it.commits);
        ctx.fill_rect(x, y, w, y_com + h_com - y);
    }
    ctx.set_stroke_style_str(&c.accent);
    ctx.set_line_width(1.5);
    ctx.set_line_join("round");
    ctx.begin_path();
    for (i, it) in series.items.iter().enumerate() {
        let (px, py) = (x_t(it.ts + it.span / 2.0), y_c(it.smooth));
        if i == 0 {
            ctx.move_to(px, py);
        } else {
            ctx.line_to(px, py);
        }
    }
    ctx.stroke();
    ctx.restore();

    // releases: dots in a strip above the bars, merged where they crowd (a bigger dot for more);
    // stable releases solid, pre-releases faint
    clip();
    let mut rel: Vec<&crate::state::Release> = m.releases.iter().collect();
    rel.sort_by(|a, b| a.ts.total_cmp(&b.ts));
    let mut groups: Vec<(f64, f64, u32, bool)> = Vec::new();
    for rr in rel {
        if rr.ts < v0 || rr.ts > v1 {
            continue;
        }
        let px = x_t(rr.ts);
        match groups.last_mut() {
            Some(g) if px - g.0 < 7.0 => {
                g.2 += 1;
                g.1 = px;
                g.3 |= !rr.pre;
            }
            _ => groups.push((px, px, 1, !rr.pre)),
        }
    }
    for (x0, x1, n, stable) in groups {
        ctx.set_fill_style_str(&with_alpha(&c.release, if stable { 0.95 } else { 0.45 }));
        ctx.begin_path();
        let _ = ctx.arc((x0 + x1) / 2.0, y_rel + 2.0, (2.5 + (n as f64).log2()).min(5.0), 0.0, PI * 2.0);
        ctx.fill();
    }
    ctx.restore();

    // churn (weekly: GitHub gives lines by week only): added up, removed down, square-root scale
    if has_churn {
        let mid = y_ch + h_ch / 2.0;
        let sc = tl.max_additions.max(tl.max_deletions).max(1.0).sqrt();
        let hh = |v: f64| v.sqrt() / sc * (h_ch / 2.0);
        ctx.set_stroke_style_str(&c.grid);
        ctx.begin_path();
        ctx.move_to(l, mid.round() + 0.5);
        ctx.line_to(css_w - r, mid.round() + 0.5);
        ctx.stroke();
        clip();
        for (i, w) in tl.weeks.iter().enumerate() {
            let ts = weeks_ts[i];
            if ts + WEEK_S <= v0 || ts >= v1 {
                continue;
            }
            let (x, bw) = bar(ts, WEEK_S);
            if w.additions > 0.0 {
                ctx.set_fill_style_str(&with_alpha(&c.add, 0.75));
                let h = hh(w.additions);
                ctx.fill_rect(x, mid - h, bw, h);
            }
            if w.deletions > 0.0 {
                ctx.set_fill_style_str(&with_alpha(&c.del, 0.75));
                ctx.fill_rect(x, mid, bw, hh(w.deletions));
            }
        }
        ctx.restore();
        ctx.set_fill_style_str(&c.muted);
        ctx.set_text_align("right");
        let most = compact(tl.max_additions.max(tl.max_deletions));
        let _ = ctx.fill_text(&format!("+{most}"), l - 6.0, y_ch + 6.0);
        let _ = ctx.fill_text(&format!("−{most}"), l - 6.0, y_ch + h_ch - 6.0);
        let _ = ctx.fill_text(if series.daily { "lines/wk √" } else { "lines √" }, l - 6.0, mid);
    }

    // lines of code over time: the running total of lines added minus removed, week by week
    if h_loc > 0.0 {
        let vals: Vec<f64> = tl.weeks.iter().map(|w| w.net_lines).collect();
        let lo = vals.iter().copied().fold(0.0, f64::min);
        let hi = vals.iter().copied().fold(1.0, f64::max);
        let y_l = |v: f64| y_loc + h_loc - (v - lo) / (hi - lo) * h_loc;
        const LOC: &str = "#8a5cd6";
        ctx.set_stroke_style_str(&c.grid);
        ctx.set_line_width(1.0);
        ctx.begin_path();
        ctx.move_to(l, y_l(0.0).round() + 0.5);
        ctx.line_to(css_w - r, y_l(0.0).round() + 0.5);
        ctx.stroke();
        clip();
        ctx.begin_path();
        for (i, w) in tl.weeks.iter().enumerate() {
            let (a, b, y) = (x_t(weeks_ts[i]), x_t(weeks_ts[i] + WEEK_S), y_l(w.net_lines));
            if i == 0 {
                ctx.move_to(a, y_l(0.0));
            }
            ctx.line_to(a, y);
            ctx.line_to(b, y);
        }
        if let Some(last) = weeks_ts.last() {
            ctx.line_to(x_t(last + WEEK_S), y_l(0.0));
            ctx.close_path();
            ctx.set_fill_style_str(&with_alpha(LOC, 0.35));
            ctx.fill();
        }
        ctx.set_stroke_style_str(&with_alpha(LOC, 0.9));
        ctx.set_line_width(1.25);
        ctx.begin_path();
        for (i, w) in tl.weeks.iter().enumerate() {
            let (a, b, y) = (x_t(weeks_ts[i]), x_t(weeks_ts[i] + WEEK_S), y_l(w.net_lines));
            if i == 0 {
                ctx.move_to(a, y);
            } else {
                ctx.line_to(a, y);
            }
            ctx.line_to(b, y);
        }
        ctx.stroke();
        ctx.restore();
        ctx.set_fill_style_str(&c.muted);
        ctx.set_text_align("right");
        let _ = ctx.fill_text(&compact(hi), l - 6.0, y_loc + 6.0);
        let _ = ctx.fill_text("lines of code", l - 6.0, y_loc + h_loc - 6.0);
    }

    // contributor lanes (weekly): one row per top author, each week shaded by their commits
    for (li, &(index, _)) in lanes.iter().enumerate() {
        let y = y_lanes + li as f64 * lane;
        let login = m.contribs[index].login();
        ctx.set_fill_style_str(&c.fg);
        ctx.set_text_align("right");
        let max_len = if narrow { 11 } else { 18 };
        let label = if login.chars().count() > max_len { login.chars().take(max_len - 1).collect::<String>() + "…" } else { login.to_string() };
        let _ = ctx.fill_text(&label, l - 6.0, y + lane / 2.0);
        if li % 2 == 0 {
            ctx.set_fill_style_str(&with_alpha(&c.grid, 0.6));
            ctx.fill_rect(l, y, plot_w, lane);
        }
        let max_c = (0..m.w).map(|i| m.commits_of(index, i) as f64).fold(1.0, f64::max);
        clip();
        for i in 0..m.w {
            let v = m.commits_of(index, i) as f64;
            let ts = weeks_ts[i];
            if v == 0.0 || ts + WEEK_S <= v0 || ts >= v1 {
                continue;
            }
            let (x, bw) = bar(ts, WEEK_S);
            ctx.set_fill_style_str(&with_alpha(&c.accent, 0.2 + 0.8 * (v / max_c).sqrt()));
            ctx.fill_rect(x, y + 2.0, bw, lane - 4.0);
        }
        ctx.restore();
    }

    // the time axis
    ctx.set_fill_style_str(&c.muted);
    ctx.set_stroke_style_str(&c.line);
    ctx.set_text_align("center");
    ctx.begin_path();
    ctx.move_to(l, y_ax + 0.5);
    ctx.line_to(css_w - r, y_ax + 0.5);
    ctx.stroke();
    let mut last_x = -1e9;
    for tk in time_ticks(v0, v1, plot_w, series.daily) {
        let (px, lx) = (x_t(tk.ts), x_t(tk.mid.unwrap_or(tk.ts)));
        if lx < l + 4.0 || lx > css_w - r - 8.0 || lx - last_x < 30.0 {
            continue;
        }
        if px >= l {
            ctx.begin_path();
            ctx.move_to(px.round() + 0.5, y_ax);
            ctx.line_to(px.round() + 0.5, y_ax + 4.0);
            ctx.stroke();
        }
        let _ = ctx.fill_text(&tk.label, lx, y_ax + 14.0);
        last_x = lx;
    }

    let zoomed = s.zoom.is_some();
    dom::style(&q("#cursor"), "height", &format!("{y_ax}px"));
    q("#zoom-reset").set_hidden(!zoomed);
    dom::set_text("#lg-bars", &format!("commits / {unit}"));
    q("#lg-loc").set_hidden(!has_churn);
    dom::set_text("#lg-avg", if series.daily { "7-day average" } else { "4-week average" });
    dom::set_text("#chart-res", &format!("{} · {}", if series.daily { "Daily" } else { "Weekly" }, if zoomed { "double-click or Reset to zoom out" } else { "drag across to zoom in" }));
    s.layout = Some(Layout { l, plot_w, v0, v1, series, y_lanes, lanes, lane, css_w, css_h, y_ax });
    s.model.as_mut().expect("checked").timing.render = dom::now() - t0;
    crate::app::show_timing(s);
}

// ------------------------------------------------------------ hover

pub fn leave() {
    dom::style(&q("#cursor"), "display", "none");
    dom::style(&q("#tip"), "display", "none");
}

fn pointer(e: &web_sys::MouseEvent) -> (f64, f64) {
    let rect = q("#canvas").get_bounding_client_rect();
    (e.client_x() as f64 - rect.left(), e.client_y() as f64 - rect.top())
}

fn hover(s: &mut State, mx: f64, my: f64) {
    if s.drag.is_some() {
        return show_drag(s, mx);
    }
    let (Some(m), Some(lay)) = (s.model.as_ref(), s.layout.as_ref()) else { return };
    if mx < lay.l || mx > lay.l + lay.plot_w || my > lay.y_ax {
        return leave();
    }
    let ts = lay.v0 + (mx - lay.l) / lay.plot_w * (lay.v1 - lay.v0);
    let Some(wi) = m.week_at(ts) else { return leave() };
    let w = m.tl.weeks[wi];
    // the bar under the pointer: a day or a week
    let item = lay.series.items.iter().find(|it| ts >= it.ts && ts < it.ts + it.span);
    let cur = q("#cursor");
    dom::style(&cur, "display", "block");
    let centre = item.map_or(m.weeks_ts[wi] + WEEK_S / 2.0, |it| it.ts + it.span / 2.0);
    dom::style(&cur, "left", &format!("{}px", (lay.l + (centre - lay.v0) / (lay.v1 - lay.v0) * lay.plot_w).round()));
    let week_of = format!("Week of {}", date(m.weeks_ts[wi], DAY_MONTH_YEAR));
    let mut rows: Vec<(String, String)> = Vec::new();
    let title = match item {
        Some(it) if lay.series.daily && it.avg => {
            rows.push(("Commits / day (week’s average)".into(), format!("{:.1}", it.commits)));
            rows.push(("Commits (week)".into(), fmt(w.commits)));
            rows.push(("Day by day".into(), "only for the last 12 months".into()));
            week_of.clone()
        }
        Some(it) if lay.series.daily => {
            rows.push(("Commits".into(), fmt(it.commits)));
            rows.push(("7-day average".into(), format!("{:.1}", it.smooth)));
            rows.push((week_of.clone(), format!("{} commits", fmt(w.commits))));
            date(it.ts, &[("weekday", "short"), ("year", "numeric"), ("month", "short"), ("day", "numeric"), ("timeZone", "UTC")])
        }
        _ => {
            rows.push(("Commits".into(), fmt(w.commits)));
            rows.push(("4-week average".into(), format!("{:.1}", w.smooth)));
            week_of.clone()
        }
    };
    rows.push(("Active authors (week)".into(), fmt(w.active)));
    if m.has_churn {
        rows.push(("Lines (week)".into(), format!("+{} / −{}", fmt(w.additions), fmt(w.deletions))));
        rows.push(("Lines of code (net)".into(), fmt(w.net_lines)));
    }
    rows.push(("Total so far".into(), fmt(w.cumulative)));
    let li = ((my - lay.y_lanes) / lay.lane).floor();
    let who = (my >= lay.y_lanes && li >= 0.0 && (li as usize) < lay.lanes.len()).then(|| {
        let (index, all) = lay.lanes[li as usize];
        let v = m.commits_of(index, wi) as f64;
        format!("{}: {} commit{} that week, {} in all", m.contribs[index].login(), fmt(v), if v == 1.0 { "" } else { "s" }, fmt(all))
    });
    let (lo, hi) = item.map_or((m.weeks_ts[wi], m.weeks_ts[wi] + WEEK_S), |it| (it.ts, it.ts + it.span));
    let rel: Vec<&str> = m.releases.iter().filter(|r| r.ts >= lo && r.ts < hi).map(|r| r.name.as_str()).collect();
    // (the cursor turns release-coloured where there are releases)
    dom::toggle_class(&cur, "rel", !rel.is_empty());
    let tip = q("#tip");
    dom::clear(&tip);
    let b = dom::make("b");
    b.set_text_content(Some(&title));
    let _ = tip.append_child(&b);
    for (k, v) in rows {
        let d = dom::make_class("div", "row");
        d.set_inner_html(r#"<span class="muted"></span><span></span>"#);
        if let Some(a) = d.first_element_child() {
            a.set_text_content(Some(&k));
        }
        if let Some(z) = d.last_element_child() {
            z.set_text_content(Some(&v));
        }
        let _ = tip.append_child(&d);
    }
    if let Some(who) = who {
        let d = dom::make("div");
        dom::style(&d, "margin-top", "4px");
        d.set_text_content(Some(&who));
        let _ = tip.append_child(&d);
    }
    if !rel.is_empty() {
        let d = dom::make("div");
        dom::style(&d, "margin-top", "4px");
        dom::style(&d, "color", "var(--release)");
        let more = if rel.len() > 4 { format!(" +{}", rel.len() - 4) } else { String::new() };
        d.set_text_content(Some(&format!("Released: {}{more}", rel.iter().take(4).copied().collect::<Vec<_>>().join(", "))));
        let _ = tip.append_child(&d);
    }
    dom::style(&tip, "display", "block");
    let tw = tip.offset_width() as f64;
    let left = if mx + 14.0 + tw > lay.css_w { mx - 14.0 - tw } else { mx + 14.0 };
    dom::style(&tip, "left", &format!("{}px", left.max(0.0)));
    dom::style(&tip, "top", &format!("{}px", (my - 20.0).min(lay.css_h - tip.offset_height() as f64).max(0.0)));
}

// ------------------------------------------------------------ zoom: drag across the chart

fn ts_at_x(lay: &Layout, x: f64) -> f64 {
    lay.v0 + (x - lay.l).clamp(0.0, lay.plot_w) / lay.plot_w * (lay.v1 - lay.v0)
}

fn show_drag(s: &mut State, mx: f64) {
    let (Some(d), Some(lay)) = (s.drag.as_mut(), s.layout.as_ref()) else { return };
    let sel = q("#zoom-sel");
    let a = d.x.min(mx).clamp(lay.l, lay.l + lay.plot_w);
    let b = d.x.max(mx).clamp(lay.l, lay.l + lay.plot_w);
    d.moved = d.moved || (mx - d.x).abs() > 6.0;
    sel.set_hidden(!d.moved);
    dom::style(&sel, "left", &format!("{a}px"));
    dom::style(&sel, "width", &format!("{}px", b - a));
    dom::style(&sel, "height", &format!("{}px", lay.y_ax));
    dom::style(&q("#tip"), "display", "none");
}

fn set_zoom(s: &mut State, mut t0: f64, mut t1: f64) {
    let (f0, f1) = full_range(s);
    t0 = t0.max(f0);
    t1 = t1.min(f1);
    // (at least two days on screen)
    if t1 - t0 < 2.0 * DAY_S {
        let mid = (t0 + t1) / 2.0;
        t0 = mid - DAY_S;
        t1 = mid + DAY_S;
    }
    s.zoom = if t0 <= f0 && t1 >= f1 { None } else { Some((t0, t1)) };
    leave();
    draw(s);
}

fn pick_week_at(s: &mut State, x: f64) {
    let (Some(m), Some(lay)) = (s.model.as_ref(), s.layout.as_ref()) else { return };
    let Some(wi) = m.week_at(ts_at_x(lay, x)) else { return };
    let month = m.month_of(wi);
    board::set_board(s, |s| {
        if s.board.mode == Mode::All {
            s.board.mode = Mode::Week;
        }
        s.board.week = wi;
        s.board.month = month;
        s.board.show_all = false;
    });
}

fn unzoom() {
    with(|s| {
        if s.zoom.take().is_some() || s.model.is_some() {
            leave();
            draw(s);
        }
    });
}

pub fn wire() {
    let canvas = q("#canvas");
    let mouse = |e: &web_sys::Event| e.clone().dyn_into::<web_sys::MouseEvent>().ok();
    on(&canvas, "mousemove", move |e| {
        if let Some(e) = mouse(&e) {
            let (x, y) = pointer(&e);
            with(|s| hover(s, x, y));
        }
    });
    on(&canvas, "mouseleave", |_| leave());
    // on the timeline: a drag zooms into that range; a click picks the week (or its month) for
    // the leaderboard; a double-click zooms out
    on(&canvas, "pointerdown", move |e| {
        let Ok(e) = e.dyn_into::<web_sys::PointerEvent>() else { return };
        if e.button() != 0 {
            return;
        }
        let (x, _) = pointer(&e);
        with(|s| {
            let Some(lay) = s.layout.as_ref().filter(|_| s.model.is_some()) else { return };
            if x < lay.l || x > lay.l + lay.plot_w {
                return;
            }
            let _ = q("#canvas").set_pointer_capture(e.pointer_id());
            s.drag = Some(Drag { x, moved: false });
        });
    });
    on(&canvas, "pointermove", move |e| {
        let Some(e) = mouse(&e) else { return };
        let (x, y) = pointer(&e);
        with(|s| {
            if s.drag.is_some() {
                hover(s, x, y);
            }
        });
    });
    on(&canvas, "pointerup", move |e| {
        let Some(e) = mouse(&e) else { return };
        let (x, _) = pointer(&e);
        with(|s| {
            let Some(d) = s.drag.take() else { return };
            q("#zoom-sel").set_hidden(true);
            let Some(lay) = s.layout.clone() else { return };
            if d.moved {
                set_zoom(s, ts_at_x(&lay, d.x.min(x)), ts_at_x(&lay, d.x.max(x)));
            } else {
                pick_week_at(s, x);
            }
        });
    });
    on(&canvas, "pointercancel", |_| {
        with(|s| s.drag = None);
        q("#zoom-sel").set_hidden(true);
    });
    on(&canvas, "dblclick", |_| {
        if peek(|s| s.zoom.is_some()).unwrap_or(false) {
            unzoom();
        }
    });
    on_sel("#zoom-reset", "click", |_| unzoom());
    // drawn again for the chart's width, and the theme
    let frame = std::rc::Rc::new(std::cell::Cell::new(0));
    let redraw = Closure::<dyn FnMut()>::new(move || {
        let w = dom::window();
        w.cancel_animation_frame(frame.get()).ok();
        let f = Closure::once_into_js(|| {
            with(|s| {
                draw(s);
                if let (Some(open), Some(spark)) = (s.board.open, dom::find("tr.detail canvas")) {
                    let p = s.period();
                    draw_spark(s, spark.unchecked_ref(), open, &p);
                }
            });
        });
        frame.set(w.request_animation_frame(f.unchecked_ref()).unwrap_or(0));
    });
    if let Ok(ro) = web_sys::ResizeObserver::new(redraw.as_ref().unchecked_ref()) {
        ro.observe(&q("#chart"));
    }
    redraw.forget();
    if let Ok(Some(mq)) = dom::window().match_media("(prefers-color-scheme: dark)") {
        on(&mq, "change", |_| with(draw));
    }
}
