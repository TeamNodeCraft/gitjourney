//! gitJourney's page, in Rust: the GitHub tracker (www/tracker.js only loads this and calls
//! `start`). It fetches a public repository's stats from GitHub's API (or reads a local
//! repository's history, through www/localgit.js), builds its timeline with gitjourney-core, and
//! shows it: the summary, the chart, the leaderboard, the detail panels. The playback, the fight
//! and the exports stay in their own modules; they ask GitHub through this one's `gh`.

mod api;
mod app;
mod board;
mod chart;
mod dom;
mod extras;
mod idb;
mod js;
mod local;
mod state;

use wasm_bindgen::prelude::*;

/// Wires the page and loads the repository in its address, if any.
#[wasm_bindgen]
pub fn start() {
    app::start();
}

#[cfg(test)]
mod tests {
    use super::app::{local_name, parse_repo};

    #[test]
    fn repo_addresses() {
        for (s, want) in [
            ("owner/repo", Some("owner/repo")),
            ("  tangency-labs/solidcore/ ", Some("tangency-labs/solidcore")),
            ("https://github.com/makepad/relax", Some("makepad/relax")),
            ("github.com/a.b/c-d/tree/main/src", Some("a.b/c-d")),
            ("https://www.github.com/x/y.git", Some("x/y")),
            ("git@github.com:x/y.git", Some("x/y")),
            ("ssh://git@github.com/x/y", Some("x/y")),
            ("https://github.com/x/y?tab=readme", Some("x/y")),
            ("x/y/z", None),
            ("just-a-name", None),
            ("https://gitlab.com/x/y", None),
            ("", None),
        ] {
            assert_eq!(parse_repo(s).as_deref(), want, "{s}");
        }
        assert_eq!(local_name("file://relax").as_deref(), Some("relax"));
        assert_eq!(local_name("FILE:///relax/").as_deref(), Some("relax"));
        assert_eq!(local_name("file:////x"), None);
        assert_eq!(local_name("owner/repo"), None);
    }
}
