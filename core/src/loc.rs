//! Lines of code by language: which language a path is (by its extension or name), and the lines
//! and blank lines in a file's bytes. The history helper counts a repository's latest snapshot
//! with these; files of no language here (images, data, lock files) are left out.

/// A language by file name: (extensions, exact file names), checked case-insensitively.
const LANGUAGES: &[(&str, &[&str], &[&str])] = &[
    ("Rust", &["rs"], &[]),
    ("C", &["c"], &[]),
    ("C++", &["cc", "cpp", "cxx", "c++", "hpp", "hh", "hxx", "ipp", "inl"], &[]),
    ("C/C++ header", &["h"], &[]),
    ("Objective-C", &["m", "mm"], &[]),
    ("C#", &["cs"], &[]),
    ("Go", &["go"], &[]),
    ("Java", &["java"], &[]),
    ("Kotlin", &["kt", "kts"], &[]),
    ("Swift", &["swift"], &[]),
    ("Zig", &["zig"], &[]),
    ("JavaScript", &["js", "mjs", "cjs", "jsx"], &[]),
    ("TypeScript", &["ts", "tsx", "mts", "cts"], &[]),
    ("Python", &["py", "pyi"], &[]),
    ("Ruby", &["rb"], &["rakefile", "gemfile"]),
    ("PHP", &["php"], &[]),
    ("Lua", &["lua"], &[]),
    ("Dart", &["dart"], &[]),
    ("Scala", &["scala"], &[]),
    ("Haskell", &["hs"], &[]),
    ("OCaml", &["ml", "mli"], &[]),
    ("Elixir", &["ex", "exs"], &[]),
    ("Erlang", &["erl", "hrl"], &[]),
    ("Julia", &["jl"], &[]),
    ("R", &["r"], &[]),
    ("Shell", &["sh", "bash", "zsh", "fish"], &[]),
    ("PowerShell", &["ps1", "psm1"], &[]),
    ("Batch", &["bat", "cmd"], &[]),
    ("Assembly", &["s", "asm"], &[]),
    ("WGSL", &["wgsl"], &[]),
    ("GLSL", &["glsl", "vert", "frag", "comp"], &[]),
    ("HLSL", &["hlsl"], &[]),
    ("Metal", &["metal"], &[]),
    ("CUDA", &["cu", "cuh"], &[]),
    ("SQL", &["sql"], &[]),
    ("HTML", &["html", "htm"], &[]),
    ("CSS", &["css", "scss", "sass", "less"], &[]),
    ("Vue", &["vue"], &[]),
    ("Svelte", &["svelte"], &[]),
    ("Markdown", &["md", "markdown"], &[]),
    ("TOML", &["toml"], &[]),
    ("YAML", &["yml", "yaml"], &[]),
    ("CMake", &["cmake"], &["cmakelists.txt"]),
    ("Makefile", &["mk"], &["makefile", "gnumakefile"]),
    ("Dockerfile", &[], &["dockerfile"]),
    ("Nix", &["nix"], &[]),
];

/// The language of `path`, or None (not counted).
pub fn language_of(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let ext = match name.rfind('.') {
        Some(i) if i > 0 => &name[i + 1..],
        _ => "",
    };
    LANGUAGES.iter().find(|(_, exts, names)| names.contains(&name.as_str()) || (!ext.is_empty() && exts.contains(&ext))).map(|(l, _, _)| *l)
}

/// Lines in `bytes`, and how many of them are blank (whitespace only). A last line without a
/// newline counts. None for a binary file (a NUL byte in its first 8 KB).
pub fn count_lines(bytes: &[u8]) -> Option<(u64, u64)> {
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return None;
    }
    let (mut lines, mut blank) = (0u64, 0u64);
    for line in bytes.split(|&b| b == b'\n') {
        lines += 1;
        if line.iter().all(|b| b.is_ascii_whitespace()) {
            blank += 1;
        }
    }
    // (the split's empty piece after a final newline is not a line)
    if bytes.last() == Some(&b'\n') || bytes.is_empty() {
        lines -= 1;
        blank -= 1;
    }
    Some((lines, blank))
}

/// One language's totals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Count {
    pub language: &'static str,
    pub files: u64,
    pub lines: u64,
    pub blank: u64,
}

impl Count {
    /// lines that aren't blank: what "lines of code" means here
    pub fn code(&self) -> u64 {
        self.lines - self.blank
    }
}

/// Totals per language as files are added; `counts()` ranks them by lines of code.
#[derive(Default)]
pub struct Tally(Vec<Count>);

impl Tally {
    /// Counts `bytes` under `path`'s language; false when not counted (no language, or binary).
    pub fn add(&mut self, path: &str, bytes: &[u8]) -> bool {
        let Some(language) = language_of(path) else { return false };
        let Some((lines, blank)) = count_lines(bytes) else { return false };
        let i = match self.0.iter().position(|c| c.language == language) {
            Some(i) => i,
            None => {
                self.0.push(Count { language, ..Default::default() });
                self.0.len() - 1
            }
        };
        let c = &mut self.0[i];
        c.files += 1;
        c.lines += lines;
        c.blank += blank;
        true
    }

    pub fn counts(mut self) -> Vec<Count> {
        self.0.sort_by(|a, b| b.code().cmp(&a.code()).then(a.language.cmp(b.language)));
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_by_extension_and_name() {
        assert_eq!(language_of("src/main.rs"), Some("Rust"));
        assert_eq!(language_of("a/b.CPP"), Some("C++"));
        assert_eq!(language_of("x.c"), Some("C"));
        assert_eq!(language_of("x.h"), Some("C/C++ header"));
        assert_eq!(language_of("CMakeLists.txt"), Some("CMake"));
        assert_eq!(language_of("docker/Dockerfile"), Some("Dockerfile"));
        assert_eq!(language_of("logo.png"), None);
        assert_eq!(language_of("Cargo.lock"), None);
        // a dotfile's name is not an extension
        assert_eq!(language_of(".rs"), None);
    }

    #[test]
    fn lines_and_blanks() {
        assert_eq!(count_lines(b""), Some((0, 0)));
        assert_eq!(count_lines(b"a\n"), Some((1, 0)));
        assert_eq!(count_lines(b"a\n\n  \nb"), Some((4, 2)));
        assert_eq!(count_lines(b"a\r\n\r\nb\r\n"), Some((3, 1)));
        assert_eq!(count_lines(b"bin\0ary"), None);
    }

    #[test]
    fn tally_ranks_by_code_lines() {
        let mut t = Tally::default();
        assert!(t.add("a.rs", b"fn a() {}\n\nfn b() {}\n"));
        assert!(t.add("b.rs", b"x\n"));
        assert!(t.add("c.py", b"1\n2\n3\n4\n"));
        assert!(!t.add("d.png", b"\x89PNG"));
        assert!(!t.add("e.rs", b"\0"));
        let c = t.counts();
        assert_eq!(c[0], Count { language: "Python", files: 1, lines: 4, blank: 0 });
        assert_eq!((c[1].language, c[1].files, c[1].lines, c[1].code()), ("Rust", 2, 4, 3));
    }
}
