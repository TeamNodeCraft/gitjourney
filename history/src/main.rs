//! The playback's history helper.
//!
//! The browser can't clone from github.com (its git endpoint sends no CORS header), and the API
//! gives a commit's files one request per commit. This small server does the git part instead:
//!
//! - `GET /history?repo=owner/name`: makes (once) a history-only bare clone of
//!   `https://github.com/owner/name` (`--filter=blob:none`: commits and trees, no file contents),
//!   refreshes it at most once a minute, and answers with the whole default branch as
//!   `git log --reverse --no-renames --name-status`, one commit per block:
//!   `C<TAB>sha<TAB>unix-time<TAB>author<TAB>subject`, then `A|M|D|T<TAB>path` lines.
//!   (No rename detection: that would need file contents. A rename is a D and an A.)
//! - `GET /loc?repo=owner/name`: lines of code by language in the latest commit, as JSON
//!   (`{"commit":…,"languages":[{"language":"Rust","files":…,"lines":…,"blank":…}…]}`), counted
//!   from a depth-1 snapshot clone (this one with file contents), cached per commit.
//! - `GET /health`: `gitstory-history 1`, for the page to find the helper.
//!
//! It listens on 127.0.0.1 only (HISTORY_ADDR to change it) and keeps its clones in
//! HISTORY_CACHE (default: ~/.cache/gitstory-history). Public repositories only: git is run with
//! no credentials and no prompts.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// how long a clone is fresh before the next request fetches again
const REFRESH: Duration = Duration::from_secs(60);

fn cache_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("HISTORY_CACHE") {
        return PathBuf::from(d);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join(".cache").join("gitstory-history")
}

/// `owner/name` with GitHub's allowed characters only (it becomes a path and a URL).
pub fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |s: Option<&str>| {
        s.is_some_and(|s| !s.is_empty() && s.len() <= 100 && s != "." && s != ".." && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// one lock per repository: a clone or fetch at a time
fn repo_lock(repo: &str) -> Arc<Mutex<Option<Instant>>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<Option<Instant>>>>>> = OnceLock::new();
    let mut m = LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    m.entry(repo.to_ascii_lowercase()).or_default().clone()
}

fn git(dir: Option<&Path>) -> Command {
    let mut c = Command::new("git");
    if let Some(d) = dir {
        c.arg("-C").arg(d);
    }
    // (public repositories only: never ask for credentials)
    c.env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "never").args(["-c", "credential.helper=", "-c", "core.quotePath=false"]);
    c
}

fn run(mut c: Command) -> Result<Vec<u8>, String> {
    let out = c.output().map_err(|e| format!("could not run git: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// The repository's history-only clone, made or refreshed as needed.
fn ensure_clone(repo: &str) -> Result<PathBuf, String> {
    let dir = cache_dir().join(repo.replace('/', "__").to_ascii_lowercase() + ".git");
    let lock = repo_lock(repo);
    let mut fetched = lock.lock().unwrap_or_else(|e| e.into_inner());
    if !dir.join("HEAD").exists() {
        std::fs::create_dir_all(cache_dir()).map_err(|e| e.to_string())?;
        let tmp = dir.with_extension("partial");
        let _ = std::fs::remove_dir_all(&tmp);
        let mut c = git(None);
        c.args(["clone", "--bare", "--quiet", "--filter=blob:none"]).arg(format!("https://github.com/{repo}.git")).arg(&tmp);
        run(c).map_err(|e| if e.contains("not found") || e.contains("could not read Username") { "not found (or private)".to_string() } else { e })?;
        std::fs::rename(&tmp, &dir).map_err(|e| e.to_string())?;
        *fetched = Some(Instant::now());
    } else if fetched.map_or(true, |t| t.elapsed() > REFRESH) {
        // the default branch, fetched onto itself (a bare clone has no remote-tracking refs)
        let head = String::from_utf8_lossy(&run({
            let mut c = git(Some(&dir));
            c.args(["symbolic-ref", "HEAD"]);
            c
        })?)
        .trim()
        .to_string();
        let mut c = git(Some(&dir));
        c.args(["fetch", "--quiet", "--filter=blob:none", "origin"]).arg(format!("+{head}:{head}"));
        if let Err(e) = run(c) {
            eprintln!("history: fetch {repo} failed, serving the clone as it is: {e}");
        }
        *fetched = Some(Instant::now());
    }
    Ok(dir)
}

/// A depth-1 clone of the default branch (with file contents), made or refreshed as needed; and
/// its head commit.
fn ensure_snapshot(repo: &str) -> Result<(PathBuf, String), String> {
    let dir = cache_dir().join(repo.replace('/', "__").to_ascii_lowercase() + ".head.git");
    let lock = repo_lock(&format!("{repo}#head"));
    let mut fetched = lock.lock().unwrap_or_else(|e| e.into_inner());
    if !dir.join("HEAD").exists() {
        std::fs::create_dir_all(cache_dir()).map_err(|e| e.to_string())?;
        let tmp = dir.with_extension("partial");
        let _ = std::fs::remove_dir_all(&tmp);
        let mut c = git(None);
        c.args(["clone", "--bare", "--quiet", "--depth", "1"]).arg(format!("https://github.com/{repo}.git")).arg(&tmp);
        run(c).map_err(|e| if e.contains("not found") || e.contains("could not read Username") { "not found (or private)".to_string() } else { e })?;
        std::fs::rename(&tmp, &dir).map_err(|e| e.to_string())?;
        *fetched = Some(Instant::now());
    } else if fetched.map_or(true, |t| t.elapsed() > REFRESH) {
        let head = String::from_utf8_lossy(&run({
            let mut c = git(Some(&dir));
            c.args(["symbolic-ref", "HEAD"]);
            c
        })?)
        .trim()
        .to_string();
        let mut c = git(Some(&dir));
        c.args(["fetch", "--quiet", "--depth", "1", "origin"]).arg(format!("+{head}:{head}"));
        if let Err(e) = run(c) {
            eprintln!("history: fetch {repo} (snapshot) failed, counting it as it is: {e}");
        }
        *fetched = Some(Instant::now());
    }
    let sha = String::from_utf8_lossy(&run({
        let mut c = git(Some(&dir));
        c.args(["rev-parse", "HEAD"]);
        c
    })?)
    .trim()
    .to_string();
    Ok((dir, sha))
}

/// Lines of code by language in the latest commit, as JSON (cached per commit).
fn loc(repo: &str) -> Result<String, String> {
    static DONE: OnceLock<Mutex<HashMap<String, (String, String)>>> = OnceLock::new();
    let (dir, sha) = ensure_snapshot(repo)?;
    let key = repo.to_ascii_lowercase();
    if let Some((s, json)) = DONE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        if *s == sha {
            return Ok(json.clone());
        }
    }
    // every counted file of the tree: (oid, path)
    let tree = run({
        let mut c = git(Some(&dir));
        c.args(["ls-tree", "-r", "-z", "HEAD"]);
        c
    })?;
    let mut files = Vec::new();
    for entry in tree.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        let entry = String::from_utf8_lossy(entry);
        let Some((meta, path)) = entry.split_once('\t') else { continue };
        let mut m = meta.split(' ');
        let (mode, kind, oid) = (m.next().unwrap_or(""), m.next().unwrap_or(""), m.next().unwrap_or(""));
        // (blobs only, no symlinks; and only the languages counted)
        if kind == "blob" && mode != "120000" && gitstory_core::loc::language_of(path).is_some() {
            files.push((oid.to_string(), path.to_string()));
        }
    }
    // their contents, streamed through one `git cat-file --batch`
    let mut c = git(Some(&dir));
    c.args(["cat-file", "--batch"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("could not run git: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let oids: Vec<String> = files.iter().map(|(o, _)| o.clone()).collect();
    let writer = std::thread::spawn(move || {
        for o in oids {
            if writeln!(stdin, "{o}").is_err() {
                break;
            }
        }
    });
    let mut out = BufReader::new(child.stdout.take().ok_or("no stdout")?);
    let mut tally = gitstory_core::loc::Tally::default();
    let mut header = String::new();
    let mut buf = Vec::new();
    for (_, path) in &files {
        header.clear();
        if out.read_line(&mut header).map_err(|e| e.to_string())? == 0 {
            break;
        }
        // "<oid> blob <size>", or "<oid> missing"
        let size: usize = match header.trim_end().rsplit(' ').next().and_then(|n| n.parse().ok()) {
            Some(n) if header.contains(" blob ") => n,
            _ => continue,
        };
        buf.resize(size + 1, 0);
        out.read_exact(&mut buf).map_err(|e| e.to_string())?;
        tally.add(path, &buf[..size]);
    }
    let _ = writer.join();
    let _ = child.wait();
    let langs: Vec<String> = tally
        .counts()
        .iter()
        .map(|c| format!(r#"{{"language":"{}","files":{},"lines":{},"blank":{}}}"#, c.language, c.files, c.lines, c.blank))
        .collect();
    let json = format!(r#"{{"commit":"{sha}","languages":[{}]}}"#, langs.join(","));
    DONE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).insert(key, (sha, json.clone()));
    Ok(json)
}

/// The whole default branch, oldest first, with each commit's files.
fn history(repo: &str) -> Result<Vec<u8>, String> {
    let dir = ensure_clone(repo)?;
    let mut c = git(Some(&dir));
    c.args(["log", "--reverse", "--no-renames", "--name-status", "--format=C%x09%H%x09%at%x09%an%x09%s", "HEAD"]);
    run(c)
}

fn respond(s: &mut TcpStream, status: &str, kind: &str, body: &[u8], extra: &[(&str, String)]) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Private-Network: true\r\nAccess-Control-Expose-Headers: X-Commits, X-Took-Ms\r\nCache-Control: no-store\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(body);
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| v.replace("%2F", "/").replace("%2f", "/"))
    })
}

fn handle(mut s: TcpStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(match s.try_clone() {
        Ok(c) => c,
        Err(_) => return,
    });
    let mut line = String::new();
    if reader.by_ref().take(8192).read_line(&mut line).is_err() {
        return;
    }
    // (the headers: read and ignored)
    let mut h = String::new();
    loop {
        h.clear();
        match reader.by_ref().take(8192).read_line(&mut h) {
            Ok(0) | Err(_) => break,
            Ok(_) if h == "\r\n" || h == "\n" => break,
            _ => {}
        }
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or("/"));
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    match (method, path) {
        ("OPTIONS", _) => respond(&mut s, "204 No Content", "text/plain", b"", &[("Access-Control-Allow-Methods", "GET".into()), ("Access-Control-Allow-Headers", "*".into())]),
        ("GET", "/health") => respond(&mut s, "200 OK", "text/plain", b"gitstory-history 1", &[]),
        ("GET", "/history") => {
            let Some(repo) = query_param(query, "repo").filter(|r| valid_repo(r)) else {
                return respond(&mut s, "400 Bad Request", "text/plain", b"repo=owner/name", &[]);
            };
            let t = Instant::now();
            match history(&repo) {
                Ok(body) => {
                    let commits = body.split(|&b| b == b'\n').filter(|l| l.starts_with(b"C\t")).count();
                    let ms = t.elapsed().as_millis();
                    eprintln!("history: {repo}: {commits} commits, {} KB, {ms} ms", body.len() / 1024);
                    respond(&mut s, "200 OK", "text/plain; charset=utf-8", &body, &[("X-Commits", commits.to_string()), ("X-Took-Ms", ms.to_string())]);
                }
                Err(e) => {
                    eprintln!("history: {repo}: {e}");
                    let status = if e.contains("not found") { "404 Not Found" } else { "502 Bad Gateway" };
                    respond(&mut s, status, "text/plain", e.as_bytes(), &[]);
                }
            }
        }
        ("GET", "/loc") => {
            let Some(repo) = query_param(query, "repo").filter(|r| valid_repo(r)) else {
                return respond(&mut s, "400 Bad Request", "text/plain", b"repo=owner/name", &[]);
            };
            let t = Instant::now();
            match loc(&repo) {
                Ok(json) => {
                    eprintln!("history: {repo}: lines of code counted in {} ms", t.elapsed().as_millis());
                    respond(&mut s, "200 OK", "application/json", json.as_bytes(), &[]);
                }
                Err(e) => {
                    eprintln!("history: {repo} (loc): {e}");
                    let status = if e.contains("not found") { "404 Not Found" } else { "502 Bad Gateway" };
                    respond(&mut s, status, "text/plain", e.as_bytes(), &[]);
                }
            }
        }
        _ => respond(&mut s, "404 Not Found", "text/plain", b"GET /history?repo=owner/name or /loc?repo=owner/name", &[]),
    }
}

fn main() {
    let addr = std::env::var("HISTORY_ADDR").unwrap_or_else(|_| "127.0.0.1:8787".to_string());
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("history: could not listen on {addr}: {e}");
            std::process::exit(1);
        }
    };
    eprintln!("history: listening on http://{addr} (clones in {})", cache_dir().display());
    for s in listener.incoming().flatten() {
        std::thread::spawn(move || handle(s));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_names() {
        assert!(valid_repo("makepad/relax"));
        assert!(valid_repo("a-b_c.d/E.9"));
        for bad in ["makepad", "a/b/c", "../x", "a/..", "a/b c", "a/b;rm", "/x", "a/", ""] {
            assert!(!valid_repo(bad), "{bad}");
        }
    }

    #[test]
    fn query() {
        assert_eq!(query_param("repo=makepad%2Frelax&x=1", "repo").as_deref(), Some("makepad/relax"));
        assert_eq!(query_param("x=1", "repo"), None);
    }
}
