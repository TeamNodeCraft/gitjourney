//! gitJourney's processing: the project timeline and leaderboard (`timeline`), day-level detail
//! (`activity`) and the history playback's simulation (`journeyview`). Nothing here knows about the
//! web: the same code runs natively (and under relax) and, compiled to wasm, in the browser.

pub mod activity;
pub mod fighter;
pub mod history;
pub mod journeyview;
pub mod timeline;
pub mod voice;
