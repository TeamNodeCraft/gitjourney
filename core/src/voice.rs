//! gitFighter's voices, made here rather than by the browser's speech (which sounds different
//! everywhere, or isn't there): the announcer, a formant synthesiser in the manner of Klatt's (a
//! glottal pulse and breath noise through a cascade of resonators for the vowel's formants;
//! frication and plosive bursts through their own band-pass filters), speaking English from a small
//! lexicon of its calls and, for the names it doesn't know, letter-to-sound rules; and the crowd, the
//! same voices many times over yelling, a few screaming, under applause and the roar of the room.
//! Everything comes out as mono samples at `RATE`, the same on every machine.

use std::f32::consts::PI;

/// samples a second
pub const RATE: f32 = 32000.0;

// ------------------------------------------------------------ the sounds of English

#[derive(Clone, Copy, PartialEq, Debug)]
enum K {
    Vowel,
    Glide,
    Nasal,
    Fric,
    Stop,
    Affric,
    Asp,
}

/// A phoneme: what kind, its formants (and where a diphthong goes), voiced or not, how long (s, a
/// stressed vowel's before stress). (Its frication's in `fric_of`.)
#[derive(Clone, Copy, Debug)]
struct Ph {
    k: K,
    f: [f32; 3],
    to: Option<[f32; 3]>,
    voiced: bool,
    dur: f32,
}

/// ARPAbet, for an adult man's voice (Peterson and Barney's vowels; the consonants' loci).
fn ph(code: &str) -> Option<Ph> {
    use K::*;
    let v = |f1: f32, f2: f32, f3: f32, dur: f32| Ph { k: Vowel, f: [f1, f2, f3], to: None, voiced: true, dur };
    let d = |a: [f32; 3], b: [f32; 3], dur: f32| Ph { k: Vowel, f: a, to: Some(b), voiced: true, dur };
    let c = |k: K, f1: f32, f2: f32, f3: f32, voiced: bool, dur: f32| Ph { k, f: [f1, f2, f3], to: None, voiced, dur };
    Some(match code {
        "IY" => v(270.0, 2290.0, 3010.0, 0.12),
        "IH" => v(390.0, 1990.0, 2550.0, 0.08),
        "EH" => v(530.0, 1840.0, 2480.0, 0.09),
        "AE" => v(660.0, 1720.0, 2410.0, 0.12),
        "AA" => v(730.0, 1090.0, 2440.0, 0.12),
        "AO" => v(570.0, 840.0, 2410.0, 0.12),
        "UH" => v(440.0, 1020.0, 2240.0, 0.08),
        "UW" => v(300.0, 870.0, 2240.0, 0.12),
        "AH" => v(640.0, 1190.0, 2390.0, 0.09),
        "ER" => v(490.0, 1350.0, 1690.0, 0.12),
        "AW" => d([730.0, 1090.0, 2440.0], [350.0, 900.0, 2300.0], 0.17),
        "AY" => d([730.0, 1090.0, 2440.0], [350.0, 2100.0, 2800.0], 0.17),
        "EY" => d([480.0, 1900.0, 2500.0], [300.0, 2200.0, 2900.0], 0.15),
        "OW" => d([550.0, 900.0, 2400.0], [350.0, 750.0, 2300.0], 0.15),
        "OY" => d([570.0, 840.0, 2410.0], [350.0, 2000.0, 2700.0], 0.18),
        "W" => c(Glide, 290.0, 610.0, 2150.0, true, 0.06),
        "Y" => c(Glide, 260.0, 2070.0, 3020.0, true, 0.06),
        "R" => c(Glide, 330.0, 1060.0, 1380.0, true, 0.07),
        "L" => c(Glide, 360.0, 1300.0, 2700.0, true, 0.07),
        "M" => c(Nasal, 280.0, 900.0, 2200.0, true, 0.07),
        "N" => c(Nasal, 280.0, 1700.0, 2600.0, true, 0.065),
        "NG" => c(Nasal, 280.0, 2300.0, 2750.0, true, 0.08),
        "F" => c(Fric, 340.0, 1100.0, 2080.0, false, 0.10),
        "V" => c(Fric, 340.0, 1100.0, 2080.0, true, 0.07),
        "TH" => c(Fric, 320.0, 1290.0, 2540.0, false, 0.09),
        "DH" => c(Fric, 320.0, 1290.0, 2540.0, true, 0.05),
        "S" => c(Fric, 320.0, 1390.0, 2530.0, false, 0.11),
        "Z" => c(Fric, 320.0, 1390.0, 2530.0, true, 0.08),
        "SH" => c(Fric, 300.0, 1840.0, 2750.0, false, 0.11),
        "ZH" => c(Fric, 300.0, 1840.0, 2750.0, true, 0.08),
        "HH" => c(Asp, 500.0, 1500.0, 2500.0, false, 0.06),
        "P" => c(Stop, 200.0, 900.0, 2100.0, false, 0.0),
        "B" => c(Stop, 200.0, 900.0, 2100.0, true, 0.0),
        "T" => c(Stop, 200.0, 1700.0, 2600.0, false, 0.0),
        "D" => c(Stop, 200.0, 1700.0, 2600.0, true, 0.0),
        "K" => c(Stop, 250.0, 1900.0, 2400.0, false, 0.0),
        "G" => c(Stop, 250.0, 1900.0, 2400.0, true, 0.0),
        "CH" => c(Affric, 300.0, 1840.0, 2750.0, false, 0.0),
        "JH" => c(Affric, 300.0, 1840.0, 2750.0, true, 0.0),
        _ => return None,
    })
}

/// The words the announcer says (its calls, numbers, a few names), in ARPAbet with stress.
fn lexicon(w: &str) -> Option<&'static str> {
    Some(match w {
        "a" => "AH0",
        "an" => "AE1 N",
        "and" => "AE1 N D",
        "the" => "DH AH0",
        "in" => "IH1 N",
        "into" => "IH1 N T UW0",
        "is" => "IH1 Z",
        "of" => "AH1 V",
        "to" => "T UW1",
        "round" => "R AW1 N D",
        "new" => "N UW1",
        "branch" => "B R AE1 N CH",
        "battle" => "B AE1 T AH0 L",
        "royal" => "R OY1 AH0 L",
        "octopus" => "AA1 K T AH0 P UH2 S",
        "merge" => "M ER1 JH",
        "merged" => "M ER1 JH D",
        "eliminated" => "IH0 L IH1 M AH0 N EY2 T IH0 D",
        "deleted" => "D IH0 L IY1 T IH0 D",
        "conflict" => "K AA1 N F L IH0 K T",
        "working" => "W ER1 K IH0 NG",
        "tree" => "T R IY1",
        "clean" => "K L IY1 N",
        "wiped" => "W AY1 P T",
        "out" => "AW1 T",
        "every" => "EH1 V R IY0",
        "file" => "F AY1 L",
        "overwritten" => "OW1 V ER0 R IH2 T AH0 N",
        "main" => "M EY1 N",
        "wins" => "W IH1 N Z",
        "win" => "W IH1 N",
        "nothing" => "N AH1 TH IH0 NG",
        "draw" => "D R AO1",
        "squash" => "S K W AA1 SH",
        "force" => "F AO1 R S",
        "push" => "P UH1 SH",
        "rebase" => "R IY0 B EY1 S",
        "revert" => "R IH0 V ER1 T",
        "head" => "HH EH1 D",
        "hotfix" => "HH AA1 T F IH2 K S",
        "fix" => "F IH1 K S",
        "up" => "AH1 P",
        "row" => "R OW1",
        "fight" => "F AY1 T",
        "git" => "G IH1 T",
        "bot" => "B AA1 T",
        "admin" => "AE1 D M IH0 N",
        "agent" => "EY1 JH AH0 N T",
        "claude" => "K L AO1 D",
        "copilot" => "K OW1 P AY2 L AH0 T",
        "dependabot" => "D IH0 P EH1 N D AH0 B AA2 T",
        "renovate" => "R EH1 N AH0 V EY2 T",
        "github" => "G IH1 T HH AH2 B",
        "actions" => "AE1 K SH AH0 N Z",
        "zero" => "Z IH1 R OW0",
        "one" => "W AH1 N",
        "two" => "T UW1",
        "three" => "TH R IY1",
        "four" => "F AO1 R",
        "five" => "F AY1 V",
        "six" => "S IH1 K S",
        "seven" => "S EH1 V AH0 N",
        "eight" => "EY1 T",
        "nine" => "N AY1 N",
        "ten" => "T EH1 N",
        "eleven" => "IH0 L EH1 V AH0 N",
        "twelve" => "T W EH1 L V",
        "thirteen" => "TH ER1 T IY1 N",
        "fourteen" => "F AO1 R T IY1 N",
        "fifteen" => "F IH1 F T IY1 N",
        "sixteen" => "S IH1 K S T IY1 N",
        "seventeen" => "S EH1 V AH0 N T IY1 N",
        "eighteen" => "EY1 T IY1 N",
        "nineteen" => "N AY1 N T IY1 N",
        "twenty" => "T W EH1 N T IY0",
        "thirty" => "TH ER1 T IY0",
        "forty" => "F AO1 R T IY0",
        "fifty" => "F IH1 F T IY0",
        "sixty" => "S IH1 K S T IY0",
        "seventy" => "S EH1 V AH0 N T IY0",
        "eighty" => "EY1 T IY0",
        "ninety" => "N AY1 N T IY0",
        "hundred" => "HH AH1 N D R AH0 D",
        "thousand" => "TH AW1 Z AH0 N D",
        "yeah" => "Y EH1 AE1",
        "woo" => "W UW1",
        "hey" => "HH EY1",
        "yes" => "Y EH1 S",
        _ => return MORE.iter().chain(TECH).find(|(k, _)| *k == w).map(|(_, p)| *p),
    })
}

/// More words, the commentator's (www/fighter-commentary.js): English spelling's no guide to them
/// ("throws" isn't "throw-es"), so each as it's said, in CMUdict's ARPAbet.
/// Technical words as developers say them (a file's name, a commit's subject): some a word ("spir-v",
/// "b-rep", "wasm" as "wazm", "nginx" as "engine x"), some letters ("wgsl", "glsl"), some neither a
/// dictionary's way nor the spelling's ("sudo", "enum", "tuple"). Hyphenated ones are split before
/// they're looked up ("SPIR-V": "spir", then "v"), so their parts are here too.
const TECH: &[(&str, &str)] = &[
    // graphics
    ("spirv", "S P IH1 R V IY1"),
    ("spir", "S P IH1 R"),
    ("wgsl", "D AH1 B AH0 L Y UW0 JH IY1 EH1 S EH1 L"),
    ("glsl", "JH IY1 EH1 L EH1 S EH1 L"),
    ("hlsl", "EY1 CH EH1 L EH1 S EH1 L"),
    ("msl", "EH1 M EH1 S EH1 L"),
    ("wgpu", "D AH1 B AH0 L Y UW0 JH IY1 P IY1 Y UW1"),
    ("webgpu", "W EH1 B JH IY1 P IY1 Y UW1"),
    ("webgl", "W EH1 B JH IY1 EH1 L"),
    ("opengl", "OW1 P AH0 N JH IY1 EH1 L"),
    ("vulkan", "V AH1 L K AH0 N"),
    ("directx", "D ER0 EH1 K T EH1 K S"),
    ("metal", "M EH1 T AH0 L"),
    ("gltf", "JH IY1 EH1 L T IY1 EH1 F"),
    ("glb", "JH IY1 EH1 L B IY1"),
    ("hdr", "EY1 CH D IY1 AA1 R"),
    ("ssao", "EH1 S EH1 S EY1 OW1"),
    ("msaa", "EH1 M EH1 S EY1 EY1"),
    ("pbr", "P IY1 B IY1 AA1 R"),
    ("sdf", "EH1 S D IY1 EH1 F"),
    ("vsync", "V IY1 S IH2 NG K"),
    ("texel", "T EH1 K S AH0 L"),
    ("voxel", "V AA1 K S AH0 L"),
    ("mipmap", "M IH1 P M AE2 P"),
    ("mipmaps", "M IH1 P M AE2 P S"),
    ("shader", "SH EY1 D ER0"),
    ("shaders", "SH EY1 D ER0 Z"),
    ("ast", "EY1 EH1 S T IY1"),
    ("vec", "V EH1 K"),
    ("mat", "M AE1 T"),
    ("quat", "K W AA1 T"),
    ("simd", "S IH1 M D IY0"),
    // CAD and geometry
    ("brep", "B IY1 R EH2 P"),
    ("nurbs", "N ER1 B Z"),
    ("csg", "S IY1 EH1 S JH IY1"),
    ("cad", "K AE1 D"),
    ("stl", "EH1 S T IY1 EH1 L"),
    ("obj", "AA1 B JH EH0 K T"),
    ("bezier", "B EH1 Z IY0 EY2"),
    ("occt", "OW1 S IY1 S IY1 T IY1"),
    // formats and the web
    ("wasm", "W AA1 Z AH0 M"),
    ("yaml", "Y AE1 M AH0 L"),
    ("toml", "T AA1 M AH0 L"),
    ("xml", "EH1 K S EH1 M EH1 L"),
    ("svg", "EH1 S V IY1 JH IY1"),
    ("png", "P IH1 NG"),
    ("jpeg", "JH EY1 P EH2 G"),
    ("jpg", "JH EY1 P EH2 G"),
    ("gif", "G IH1 F"),
    ("pdf", "P IY1 D IY1 EH1 F"),
    ("csv", "S IY1 EH1 S V IY1"),
    ("utf", "Y UW1 T IY1 EH1 F"),
    ("ascii", "AE1 S K IY0"),
    ("http", "EY1 CH T IY1 T IY1 P IY1"),
    ("https", "EY1 CH T IY1 T IY1 P IY1 EH1 S"),
    ("uri", "Y UW1 AA1 R AY1"),
    ("uuid", "Y UW1 Y UW1 AY1 D IY1"),
    ("oauth", "OW1 AO1 TH"),
    ("graphql", "G R AE1 F K Y UW1 EH1 L"),
    ("grpc", "JH IY1 AA1 R P IY1 S IY1"),
    ("jsx", "JH EY1 EH1 S EH1 K S"),
    ("tsx", "T IY1 EH1 S EH1 K S"),
    ("npm", "EH1 N P IY1 EH1 M"),
    ("pnpm", "P IY1 EH1 N P IY1 EH1 M"),
    ("vite", "V IY1 T"),
    ("vue", "V Y UW1"),
    ("deno", "D IY1 N OW0"),
    ("nginx", "EH1 N JH AH0 N EH2 K S"),
    // systems and tools
    ("linux", "L IH1 N AH0 K S"),
    ("macos", "M AE1 K OW1 EH1 S"),
    ("ios", "AY1 OW1 EH1 S"),
    ("xcode", "EH1 K S K OW2 D"),
    ("sudo", "S UW1 D UW0"),
    ("chmod", "CH M AA1 D"),
    ("stdin", "S T AE1 N D ER0 D IH1 N"),
    ("stdout", "S T AE1 N D ER0 D AW1 T"),
    ("stderr", "S T AE1 N D ER0 D EH1 R ER0"),
    ("stdlib", "S T AE1 N D ER0 D L IH1 B"),
    ("tty", "T IY1 T IY1 W AY1"),
    ("ssh", "EH1 S EH1 S EY1 CH"),
    ("tcp", "T IY1 S IY1 P IY1"),
    ("udp", "Y UW1 D IY1 P IY1"),
    ("dns", "D IY1 EH1 N EH1 S"),
    ("vim", "V IH1 M"),
    ("emacs", "IY1 M AE2 K S"),
    ("nix", "N IH1 K S"),
    ("kubernetes", "K UW2 B ER0 N EH1 T IY0 Z"),
    ("k8s", "K EY1 T S"),
    ("dylib", "D AY1 L IH2 B"),
    ("dll", "D IY1 EH1 L EH1 L"),
    ("exe", "EH1 K S IY0"),
    ("gui", "G UW1 IY0"),
    ("tui", "T UW1 IY0"),
    ("repo", "R IY1 P OW0"),
    ("repos", "R IY1 P OW0 Z"),
    ("config", "K AA1 N F IH0 G"),
    ("auth", "AO1 TH"),
    ("regex", "R EH1 JH EH2 K S"),
    ("mutex", "M Y UW1 T EH2 K S"),
    ("async", "EY1 S IH2 NG K"),
    ("enum", "IY1 N AH0 M"),
    ("enums", "IY1 N AH0 M Z"),
    ("tuple", "T UW1 P AH0 L"),
    ("char", "CH AA1 R"),
    ("impl", "IH1 M P L"),
    ("usize", "Y UW1 S AY2 Z"),
    ("isize", "AY1 S AY2 Z"),
    ("nan", "N AE1 N"),
    ("bool", "B UW1 L"),
    ("struct", "S T R AH1 K T"),
    ("init", "IH0 N IH1 T"),
    ("ffi", "EH1 F EH1 F AY1"),
    ("llvm", "EH1 L EH1 L V IY1 EH1 M"),
    ("rustc", "R AH1 S T S IY1"),
    ("serde", "S ER1 D IY0"),
    ("tokio", "T OW1 K IY0 OW0"),
    ("egui", "IY1 G UW0 IY0"),
    ("winit", "W IH1 N IH0 T"),
    ("clippy", "K L IH1 P IY0"),
    ("cuda", "K UW1 D AH0"),
    ("numpy", "N AH1 M P AY2"),
    ("scipy", "S AY1 P AY2"),
    ("pytorch", "P AY1 T AO2 R CH"),
    ("golang", "G OW1 L AE2 NG"),
    ("ocaml", "OW1 K AE2 M AH0 L"),
    ("latex", "L EY1 T EH2 K"),
    ("mysql", "M AY1 EH1 S K Y UW1 EH1 L"),
    ("postgres", "P OW1 S T G R EH2 S"),
    ("sqlite", "EH1 S K Y UW1 EH1 L AY2 T"),
    ("redis", "R EH1 D IH0 S"),
    ("github", "G IH1 T HH AH2 B"),
    ("gitlab", "G IH1 T L AE2 B"),
    ("gitignore", "G IH1 T IH0 G N AO2 R"),
    // audio
    ("midi", "M IH1 D IY0"),
    ("wav", "W EY1 V"),
    ("daw", "D AO1"),
    ("dsp", "D IY1 EH1 S P IY1"),
    ("fft", "EH1 F EH1 F T IY1"),
    ("vst", "V IY1 EH1 S T IY1"),
];

const MORE: &[(&str, &str)] = &[
    // (what developers say as letters, or in full)
    ("lol", "L AA1 L"),
    ("wip", "W ER1 K IH1 N P R AA1 G R EH2 S"),
    ("lgtm", "EH1 L JH IY1 T IY1 EH1 M"),
    ("pr", "P IY1 AA1 R"),
    ("prs", "P IY1 AA1 R Z"),
    ("ci", "S IY1 AY1"),
    ("ui", "Y UW1 AY1"),
    ("api", "EY1 P IY1 AY1"),
    ("css", "S IY1 EH1 S EH1 S"),
    ("html", "EY1 CH T IY1 EH1 M EH1 L"),
    ("json", "JH EY1 S AH0 N"),
    ("sql", "S IY1 K W AH0 L"),
    ("url", "Y UW1 AA1 R EH1 L"),
    ("cli", "S IY1 EH1 L AY1"),
    ("sdk", "EH1 S D IY1 K EY1"),
    ("gpu", "JH IY1 P IY1 Y UW1"),
    ("cpu", "S IY1 P IY1 Y UW1"),
    ("db", "D IY1 B IY1"),
    ("todo", "T UW1 D UW1"),
    ("ok", "OW1 K EY1"),
    ("readme", "R IY1 D M IY1"),
    ("fixme", "F IH1 K S M IY1"),
    ("advantage", "AH0 D V AE1 N T IH0 JH"),
    ("after", "AE1 F T ER0"),
    ("again", "AH0 G EH1 N"),
    ("against", "AH0 G EH1 N S T"),
    ("ahead", "AH0 HH EH1 D"),
    ("all", "AO1 L"),
    ("already", "AO0 L R EH1 D IY0"),
    ("always", "AO1 L W EY2 Z"),
    ("another", "AH0 N AH1 DH ER0"),
    ("answer", "AE1 N S ER0"),
    ("anything", "EH1 N IY0 TH IH2 NG"),
    ("arena", "ER0 IY1 N AH0"),
    ("as", "AE1 Z"),
    ("at", "AE1 T"),
    ("back", "B AE1 K"),
    ("barely", "B EH1 R L IY0"),
    ("before", "B IH0 F AO1 R"),
    ("being", "B IY1 IH0 NG"),
    ("bell", "B EH1 L"),
    ("better", "B EH1 T ER0"),
    ("between", "B IH0 T W IY1 N"),
    ("big", "B IH1 G"),
    ("block", "B L AA1 K"),
    ("blocked", "B L AA1 K T"),
    ("blocking", "B L AA1 K IH0 NG"),
    ("blocks", "B L AA1 K S"),
    ("body", "B AA1 D IY0"),
    ("branches", "B R AE1 N CH AH0 Z"),
    ("builds", "B IH1 L D Z"),
    ("but", "B AH1 T"),
    ("by", "B AY1"),
    ("camera", "K AE1 M ER0 AH0"),
    ("can", "K AE1 N"),
    ("can't", "K AE1 N T"),
    ("charge", "CH AA1 R JH"),
    ("charging", "CH AA1 R JH IH0 NG"),
    ("claw", "K L AO1"),
    ("clear", "K L IH1 R"),
    ("close", "K L OW1 S"),
    ("code", "K OW1 D"),
    ("combo", "K AA1 M B OW0"),
    ("comeback", "K AH1 M B AE2 K"),
    ("coming", "K AH1 M IH0 NG"),
    ("commit", "K AH0 M IH1 T"),
    ("commits", "K AH0 M IH1 T S"),
    ("complete", "K AH0 M P L IY1 T"),
    ("cost", "K AA1 S T"),
    ("could", "K UH1 D"),
    ("cracks", "K R AE1 K S"),
    ("crash", "K R AE1 SH"),
    ("crew", "K R UW1"),
    ("damage", "D AE1 M AH0 JH"),
    ("dash", "D AE1 SH"),
    ("day", "D EY1"),
    ("days", "D EY1 Z"),
    ("decide", "D IH0 S AY1 D"),
    ("delete", "D IH0 L IY1 T"),
    ("didn't", "D IH1 D AH0 N T"),
    ("diff", "D IH1 F"),
    ("do", "D UW1"),
    ("dodge", "D AA1 JH"),
    ("dodged", "D AA1 JH D"),
    ("down", "D AW1 N"),
    ("ducks", "D AH1 K S"),
    ("edges", "EH1 JH AH0 Z"),
    ("edit", "EH1 D IH0 T"),
    ("edits", "EH1 D IH0 T S"),
    ("either", "IY1 DH ER0"),
    ("emergency", "IH0 M ER1 JH AH0 N S IY0"),
    ("enough", "IH0 N AH1 F"),
    ("everyone's", "EH1 V R IY0 W AH2 N Z"),
    ("everything", "EH1 V R IY0 TH IH2 NG"),
    ("exchanges", "IH0 K S CH EY1 N JH AH0 Z"),
    ("fair", "F EH1 R"),
    ("fast", "F AE1 S T"),
    ("feels", "F IY1 L Z"),
    ("fighter", "F AY1 T ER0"),
    ("fighting", "F AY1 T IH0 NG"),
    ("files", "F AY1 L Z"),
    ("filling", "F IH1 L IH0 NG"),
    ("final", "F AY1 N AH0 L"),
    ("fire", "F AY1 ER0"),
    ("first", "F ER1 S T"),
    ("fixup", "F IH1 K S AH2 P"),
    ("floor", "F L AO1 R"),
    ("floored", "F L AO1 R D"),
    ("follow", "F AA1 L OW0"),
    ("for", "F AO1 R"),
    ("from", "F R AH1 M"),
    ("front", "F R AH1 N T"),
    ("full", "F UH1 L"),
    ("fumble", "F AH1 M B AH0 L"),
    ("get", "G EH1 T"),
    ("gets", "G EH1 T S"),
    ("gitfighter", "G IH1 T F AY2 T ER0"),
    ("go", "G OW1"),
    ("goal", "G OW1 L"),
    ("goes", "G OW1 Z"),
    ("going", "G OW1 IH0 NG"),
    ("gone", "G AO1 N"),
    ("good", "G UH1 D"),
    ("had", "HH AE1 D"),
    ("hard", "HH AA1 R D"),
    ("has", "HH AE1 Z"),
    ("have", "HH AE1 V"),
    ("health", "HH EH1 L TH"),
    ("health's", "HH EH1 L TH S"),
    ("heavy", "HH EH1 V IY0"),
    ("here", "HH IY1 R"),
    ("history", "HH IH1 S T ER0 IY0"),
    ("hit", "HH IH1 T"),
    ("hits", "HH IH1 T S"),
    ("holding", "HH OW1 L D IH0 NG"),
    ("holds", "HH OW1 L D Z"),
    ("home", "HH OW1 M"),
    ("hotfixes", "HH AA1 T F IH2 K S AH0 Z"),
    ("huge", "HH Y UW1 JH"),
    ("it", "IH1 T"),
    ("it's", "IH1 T S"),
    ("its", "IH1 T S"),
    ("just", "JH AH1 S T"),
    ("keep", "K IY1 P"),
    ("keeps", "K IY1 P S"),
    ("ladies", "L EY1 D IY0 Z"),
    ("gentlemen", "JH EH1 N T AH0 L M AH0 N"),
    ("lands", "L AE1 N D Z"),
    ("last", "L AE1 S T"),
    ("lead", "L IY1 D"),
    ("leads", "L IY1 D Z"),
    ("leaves", "L IY1 V Z"),
    ("left", "L EH1 F T"),
    ("lens", "L EH1 N Z"),
    ("level", "L EH1 V AH0 L"),
    ("like", "L AY1 K"),
    ("live", "L AY1 V"),
    ("lose", "L UW1 Z"),
    ("loses", "L UW1 Z AH0 Z"),
    ("lost", "L AO1 S T"),
    ("makes", "M EY1 K S"),
    ("merges", "M ER1 JH AH0 Z"),
    ("message", "M EH1 S AH0 JH"),
    ("meter", "M IY1 T ER0"),
    ("meter's", "M IY1 T ER0 Z"),
    ("mind", "M AY1 N D"),
    ("missed", "M IH1 S T"),
    ("mistake", "M IH0 S T EY1 K"),
    ("moment", "M OW1 M AH0 N T"),
    ("monster", "M AA1 N S T ER0"),
    ("more", "M AO1 R"),
    ("move", "M UW1 V"),
    ("much", "M AH1 CH"),
    ("neck", "N EH1 K"),
    ("needs", "N IY1 D Z"),
    ("neither", "N IY1 DH ER0"),
    ("no", "N OW1"),
    ("nobody", "N OW1 B AA2 D IY0"),
    ("not", "N AA1 T"),
    ("now", "N AW1"),
    ("nowhere", "N OW1 W EH2 R"),
    ("off", "AO1 F"),
    ("on", "AA1 N"),
    ("once", "W AH1 N S"),
    ("onto", "AA1 N T UW0"),
    ("oops", "UW1 P S"),
    ("or", "AO1 R"),
    ("ouch", "AW1 CH"),
    ("our", "AW1 ER0"),
    ("over", "OW1 V ER0"),
    ("overwrite", "OW1 V ER0 R AY2 T"),
    ("overwrites", "OW1 V ER0 R AY2 T S"),
    ("own", "OW1 N"),
    ("parser", "P AA1 R S ER0"),
    ("past", "P AE1 S T"),
    ("patches", "P AE1 CH AH0 Z"),
    ("pays", "P EY1 Z"),
    ("perfect", "P ER1 F IH0 K T"),
    ("plants", "P L AE1 N T S"),
    ("play", "P L EY1"),
    ("points", "P OY1 N T S"),
    ("production's", "P R AH0 D AH1 K SH AH0 N Z"),
    ("protected", "P R AH0 T EH1 K T IH0 D"),
    ("protection", "P R AH0 T EH1 K SH AH0 N"),
    ("punch", "P AH1 N CH"),
    ("pushes", "P UH1 SH AH0 Z"),
    ("quick", "K W IH1 K"),
    ("quiet", "K W AY1 AH0 T"),
    ("rebases", "R IY0 B EY1 S AH0 Z"),
    ("rejects", "R IH0 JH EH1 K T S"),
    ("replays", "R IY0 P L EY1 Z"),
    ("reset", "R IY0 S EH1 T"),
    ("respect", "R IH0 S P EH1 K T"),
    ("review", "R IY0 V Y UW1"),
    ("rewrites", "R IY0 R AY1 T S"),
    ("rewritten", "R IY0 R IH1 T AH0 N"),
    ("reverts", "R IH0 V ER1 T S"),
    ("right", "R AY1 T"),
    ("ring", "R IH1 NG"),
    ("rolls", "R OW1 L Z"),
    ("rounds", "R AW1 N D Z"),
    ("said", "S EH1 D"),
    ("saw", "S AO1"),
    ("says", "S EH1 Z"),
    ("sends", "S EH1 N D Z"),
    ("ships", "SH IH1 P S"),
    ("single", "S IH1 NG G AH0 L"),
    ("slam", "S L AE1 M"),
    ("slammed", "S L AE1 M D"),
    ("slams", "S L AE1 M Z"),
    ("so", "S OW1"),
    ("some", "S AH1 M"),
    ("somebody", "S AH1 M B AA2 D IY0"),
    ("something", "S AH1 M TH IH0 NG"),
    ("special", "S P EH1 SH AH0 L"),
    ("splat", "S P L AE1 T"),
    ("square", "S K W EH1 R"),
    ("squashed", "S K W AA1 SH T"),
    ("squashes", "S K W AA1 SH AH0 Z"),
    ("starting", "S T AA1 R T IH0 NG"),
    ("still", "S T IH1 L"),
    ("stop", "S T AA1 P"),
    ("stops", "S T AA1 P S"),
    ("story", "S T AO1 R IY0"),
    ("straight", "S T R EY1 T"),
    ("streak", "S T R IY1 K"),
    ("strong", "S T R AO1 NG"),
    ("super", "S UW1 P ER0"),
    ("sweep", "S W IY1 P"),
    ("tables", "T EY1 B AH0 L Z"),
    ("takes", "T EY1 K S"),
    ("tell", "T EH1 L"),
    ("that", "DH AE1 T"),
    ("that's", "DH AE1 T S"),
    ("their", "DH EH1 R"),
    ("theirs", "DH EH1 R Z"),
    ("them", "DH EH1 M"),
    ("then", "DH EH1 N"),
    ("they", "DH EY1"),
    ("thinks", "TH IH1 NG K S"),
    ("this", "DH IH1 S"),
    ("threw", "TH R UW1"),
    ("through", "TH R UW1"),
    ("throw", "TH R OW1"),
    ("throws", "TH R OW1 Z"),
    ("thrown", "TH R OW1 N"),
    ("time", "T AY1 M"),
    ("today", "T AH0 D EY1"),
    ("tonight's", "T AH0 N AY1 T S"),
    ("too", "T UW1"),
    ("took", "T UH1 K"),
    ("top", "T AA1 P"),
    ("trips", "T R IH1 P S"),
    ("turn", "T ER1 N"),
    ("turned", "T ER1 N D"),
    ("turns", "T ER1 N Z"),
    ("typo", "T AY1 P OW0"),
    ("under", "AH1 N D ER0"),
    ("undo", "AH0 N D UW1"),
    ("undoes", "AH0 N D AH1 Z"),
    ("up", "AH1 P"),
    ("versus", "V ER1 S AH0 S"),
    ("wall", "W AO1 L"),
    ("was", "W AA1 Z"),
    ("way", "W EY1"),
    ("we", "W IY1"),
    ("we're", "W IH1 R"),
    ("welcome", "W EH1 L K AH0 M"),
    ("what", "W AH1 T"),
    ("who's", "HH UW1 Z"),
    ("whole", "HH OW1 L"),
    ("winner", "W IH1 N ER0"),
    ("wipe", "W AY1 P"),
    ("wipes", "W AY1 P S"),
    ("with", "W IH1 DH"),
    ("won", "W AH1 N"),
    ("won't", "W OW1 N T"),
    ("work", "W ER1 K"),
    ("wow", "W AW1"),
    ("wrecked", "R EH1 K T"),
    ("your", "Y AO1 R"),
    ("fight", "F AY1 T"),
    ("fights", "F AY1 T S"),
    ("ten", "T EH1 N"),
    ("alone", "AH0 L OW1 N"),
];

/// A number, in words.
fn number(n: u64) -> Vec<&'static str> {
    const ONES: [&str; 20] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"];
    const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    if n < 20 {
        return vec![ONES[n as usize]];
    }
    if n < 100 {
        let mut v = vec![TENS[(n / 10) as usize]];
        if n % 10 != 0 {
            v.push(ONES[(n % 10) as usize]);
        }
        return v;
    }
    if n < 1000 {
        let mut v = vec![ONES[(n / 100) as usize], "hundred"];
        if n % 100 != 0 {
            v.push("and");
            v.extend(number(n % 100));
        }
        return v;
    }
    if n < 1_000_000 {
        let mut v = number(n / 1000);
        v.push("thousand");
        if n % 1000 != 0 {
            v.extend(number(n % 1000));
        }
        return v;
    }
    // (a long run of digits: one at a time)
    n.to_string().chars().map(|c| ONES[c.to_digit(10).unwrap_or(0) as usize]).collect()
}

/// A word it doesn't know (a name, mostly), sounded out by rules: letters together first (ch, sh,
/// th, ee, oo, ai, ou, er, …), then each alone (a vowel long before a consonant and a final silent
/// e, otherwise short); the first vowel stressed.
fn sound_out(w: &str) -> Vec<(&'static str, u8)> {
    let c: Vec<char> = w.chars().filter(|c| c.is_ascii_alphabetic()).map(|c| c.to_ascii_lowercase()).collect();
    let n = c.len();
    let at = |i: usize| -> char { if i < n { c[i] } else { '\0' } };
    let vowel = |ch: char| matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u' | 'y');
    let from = |i: usize, s: &str| -> bool { s.chars().enumerate().all(|(k, ch)| at(i + k) == ch) };
    let mut out: Vec<&'static str> = Vec::new();
    let mut i = 0;
    while i < n {
        let ch = c[i];
        // (several letters, one sound)
        let multi: &[(&str, &[&'static str])] = &[
            ("tch", &["CH"]),
            ("sch", &["S", "K"]),
            ("igh", &["AY"]),
            ("ch", &["CH"]),
            ("sh", &["SH"]),
            ("th", &["TH"]),
            ("ph", &["F"]),
            ("ng", &["NG"]),
            ("ck", &["K"]),
            ("qu", &["K", "W"]),
            ("wh", &["W"]),
            ("ee", &["IY"]),
            ("ea", &["IY"]),
            ("oo", &["UW"]),
            ("ai", &["EY"]),
            ("ay", &["EY"]),
            ("oa", &["OW"]),
            ("ou", &["AW"]),
            ("oi", &["OY"]),
            ("oy", &["OY"]),
            ("au", &["AO"]),
            ("aw", &["AO"]),
            ("ew", &["UW"]),
            ("ie", &["IY"]),
            ("ar", &["AA", "R"]),
            ("or", &["AO", "R"]),
            ("er", &["ER"]),
            ("ir", &["ER"]),
            ("ur", &["ER"]),
        ];
        if i == 0 && from(0, "kn") {
            out.push("N");
            i += 2;
            continue;
        }
        if from(i, "ey") && i + 2 == n {
            out.push("IY");
            i += 2;
            continue;
        }
        if from(i, "ow") {
            out.push(if i + 2 == n { "OW" } else { "AW" });
            i += 2;
            continue;
        }
        if let Some((s, p)) = multi.iter().find(|(s, _)| from(i, s)) {
            // ("er", "ar", "or" before a vowel: the vowel short, the r starting the next syllable)
            if s.ends_with('r') && s.len() == 2 && vowel(at(i + 2)) && at(i + 2) != 'y' {
                out.push(match ch {
                    'a' => "AE",
                    'e' => "EH",
                    'o' => "AA",
                    'i' => "IH",
                    _ => "AH",
                });
                i += 1;
                continue;
            }
            out.extend_from_slice(p);
            i += s.len();
            continue;
        }
        // (a doubled consonant: one)
        if i > 0 && ch == c[i - 1] && !vowel(ch) {
            i += 1;
            continue;
        }
        let magic = i + 2 < n + 1 && !vowel(at(i + 1)) && at(i + 1) != '\0' && at(i + 2) == 'e' && i + 3 == n;
        // (an open syllable: a vowel, one consonant, a vowel; long, as in "Lugo", "Ivan")
        let open = !vowel(at(i + 1)) && !matches!(at(i + 1), '\0' | 'r' | 'x' | 'w') && vowel(at(i + 2)) && at(i + 2) != 'y' && !(at(i + 2) == 'e' && i + 3 == n);
        let p: &[&'static str] = match ch {
            'a' => if magic { &["EY"] } else if i + 1 == n { &["AH"] } else { &["AE"] },
            'e' => {
                if i + 1 == n && n > 2 && c[..i].iter().any(|&x| vowel(x)) {
                    &[]
                } else if magic || i + 1 == n {
                    &["IY"]
                } else {
                    &["EH"]
                }
            }
            'i' => if magic || open { &["AY"] } else { &["IH"] },
            'o' => if magic || open || i + 1 == n { &["OW"] } else { &["AA"] },
            'u' => if magic || open { &["UW"] } else { &["AH"] },
            'y' => {
                if i == 0 && vowel(at(1)) {
                    &["Y"]
                } else if i + 1 == n {
                    &["IY"]
                } else {
                    &["IH"]
                }
            }
            'b' => &["B"],
            'c' => if matches!(at(i + 1), 'e' | 'i' | 'y') { &["S"] } else { &["K"] },
            'd' => &["D"],
            'f' => &["F"],
            'g' => if at(i + 1) == 'e' && i + 2 == n { &["JH"] } else if at(i + 1) == 'h' { &[] } else { &["G"] },
            'h' => if vowel(at(i + 1)) { &["HH"] } else { &[] },
            'j' => &["JH"],
            'k' => &["K"],
            'l' => &["L"],
            'm' => &["M"],
            'n' => &["N"],
            'p' => &["P"],
            'q' => &["K"],
            'r' => &["R"],
            's' => if i + 1 == n && i > 0 && !matches!(c[i - 1], 'p' | 't' | 'k' | 'f') { &["Z"] } else { &["S"] },
            't' => &["T"],
            'v' => &["V"],
            'w' => &["W"],
            'x' => &["K", "S"],
            'z' => &["Z"],
            _ => &[],
        };
        out.extend_from_slice(p);
        i += 1;
    }
    let mut stressed = false;
    out.into_iter()
        .map(|p| {
            let v = ph(p).is_some_and(|x| x.k == K::Vowel);
            let s = if v && !stressed {
                stressed = true;
                1
            } else {
                0
            };
            (p, s)
        })
        .collect()
}

/// What's said, as sounds: each word's phonemes (stress 0, 1 primary, 2 secondary), and the
/// punctuation that ends a phrase (its pause).
#[derive(Clone, Debug)]
enum Tok {
    P(&'static str, u8),
    Pause(char),
    /// a word starts
    Word,
}

fn tokens(text: &str) -> Vec<Tok> {
    tokens_with(text, &|_| None)
}

/// The same, with a dictionary (a word to its ARPAbet) asked after the game's own words and before
/// the spelling rules.
fn tokens_with(text: &str, dict: &dyn Fn(&str) -> Option<String>) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut Vec<Tok>| {
        if word.is_empty() {
            return;
        }
        let w = word.to_lowercase();
        let words: Vec<String> = if w.chars().all(|c| c.is_ascii_digit()) { number(w.parse().unwrap_or(0)).into_iter().map(String::from).collect() } else { vec![w] };
        for w in words {
            out.push(Tok::Word);
            match lexicon(&w).map(String::from).or_else(|| dict(&w)) {
                Some(p) => {
                    for t in p.split_whitespace() {
                        let (code, st) = match t.chars().last() {
                            Some(d) if d.is_ascii_digit() => (&t[..t.len() - 1], d.to_digit(10).unwrap_or(0) as u8),
                            _ => (t, 0),
                        };
                        if let Some(code) = CODES.iter().find(|c| **c == code) {
                            out.push(Tok::P(code, st));
                        }
                    }
                }
                None => out.extend(sound_out(&w.replace('\'', "")).into_iter().map(|(p, s)| Tok::P(p, s))),
            }
        }
        word.clear();
    };
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '\'' {
            // (letters then digits, or digits then letters: two words)
            if let Some(last) = word.chars().last() {
                if last.is_ascii_digit() != ch.is_ascii_digit() {
                    flush(&mut word, &mut out);
                }
            }
            // (an apostrophe kept inside a word: can't, it's, moorbrook's)
            if ch != '\'' || !word.is_empty() {
                word.push(ch);
            }
        } else {
            flush(&mut word, &mut out);
            if matches!(ch, '.' | '!' | '?' | ',' | ';' | ':') {
                out.push(Tok::Pause(ch));
            }
        }
    }
    flush(&mut word, &mut out);
    out
}

/// What's said, as sounds, for another voice to speak (gitjourney-voice's Kokoro): each word's
/// phonemes in ARPAbet (with their stress: 0, 1 primary, 2 secondary), where words start, and the
/// punctuation between phrases.
#[derive(Clone, Debug, PartialEq)]
pub enum Unit {
    Phone(&'static str, u8),
    Word,
    Punct(char),
}

pub fn units(text: &str) -> Vec<Unit> {
    units_with(text, &|_| None)
}

/// The same, with a dictionary (a word, lower-case, to its ARPAbet with stress) asked after the
/// game's own words and before the spelling rules.
pub fn units_with(text: &str, dict: &dyn Fn(&str) -> Option<String>) -> Vec<Unit> {
    tokens_with(text, dict)
        .into_iter()
        .map(|t| match t {
            Tok::P(p, s) => Unit::Phone(p, s),
            Tok::Pause(c) => Unit::Punct(c),
            Tok::Word => Unit::Word,
        })
        .collect()
}

const CODES: [&str; 39] = [
    "IY", "IH", "EH", "AE", "AA", "AO", "UH", "UW", "AH", "ER", "AW", "AY", "EY", "OW", "OY", "W", "Y", "R", "L", "M", "N", "NG", "F", "V", "TH", "DH", "S", "Z", "SH", "ZH", "HH", "P", "B", "T", "D", "K", "G", "CH", "JH",
];

// ------------------------------------------------------------ the synthesiser

/// A stretch of sound with steady targets: how long (s), its formants (and, a diphthong, where they
/// go), their bandwidths, the voicing, frication and breath (aspiration) amplitudes, the frication's
/// band, whether it's a vowel and its stress, or a pause (and its punctuation), and whether its
/// formants are the next voiced sound's (an h, a stop's aspiration).
#[derive(Clone, Copy, Debug)]
struct Seg {
    dur: f32,
    f: [f32; 3],
    fe: [f32; 3],
    bw: [f32; 3],
    av: f32,
    /// the frication, by band (see `FRIC_BANDS`; the last, flat): how loud in each
    fr: [f32; 5],
    ah: f32,
    /// a nasal's anti-resonance (Hz; 0 none): what makes m, n and ng sound through the nose
    nz: f32,
    vowel: bool,
    stress: u8,
    pause: Option<char>,
    next_f: bool,
    /// a consonant, and a voiceless one (for the durations' rules)
    cons: bool,
    voiceless: bool,
}

impl Seg {
    fn new(dur: f32, f: [f32; 3]) -> Seg {
        Seg { dur, f, fe: f, bw: [70.0, 100.0, 150.0], av: 0.0, fr: [0.0; 5], ah: 0.0, nz: 0.0, vowel: false, stress: 0, pause: None, next_f: false, cons: false, voiceless: false }
    }
}

/// The frication's bands (centre, width): low (the lips', the back of the tongue's), the palate's
/// (sh), higher, the teeth's (s); then a flat one (f, th) above 1 kHz.
const FRIC_BANDS: [(f32, f32); 4] = [(1300.0, 1100.0), (2600.0, 900.0), (3900.0, 1300.0), (6000.0, 2200.0)];

/// Each fricative's noise across the bands (s high, sh at the palate, f and th thin and broad), and
/// each stop's burst (the lips' low, the teeth's high, the back of the tongue's in the middle).
fn fric_of(code: &str) -> [f32; 5] {
    match code {
        "S" | "Z" => [0.0, 0.0, 0.25, 1.0, 0.04],
        "SH" | "ZH" | "CH" | "JH" => [0.0, 1.0, 0.45, 0.18, 0.0],
        "F" | "V" => [0.08, 0.1, 0.12, 0.18, 0.4],
        "TH" | "DH" => [0.0, 0.08, 0.18, 0.25, 0.33],
        "P" | "B" => [0.7, 0.2, 0.1, 0.05, 0.35],
        "T" | "D" => [0.0, 0.1, 0.45, 0.9, 0.2],
        "K" | "G" => [0.55, 0.85, 0.2, 0.0, 0.05],
        _ => [0.0; 5],
    }
}

/// The sounds as stretches, `slow` times as long as the plain durations.
fn segments(toks: &[Tok], slow: f32) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    let last_f = |out: &Vec<Seg>| out.last().map_or([500.0, 1500.0, 2500.0], |s: &Seg| s.fe);
    let mut word_start = false;
    for t in toks {
        if let Tok::Word = t {
            word_start = true;
            continue;
        }
        // (a word starting with a vowel, after another word: a slight catch in the throat first)
        if let (true, Tok::P(code, _)) = (word_start, t) {
            if ph(code).is_some_and(|p| p.k == K::Vowel) && out.last().is_some_and(|s: &Seg| s.pause.is_none()) {
                let mut g = Seg::new(0.03 * slow, last_f(&out));
                g.cons = true;
                out.push(g);
            }
        }
        word_start = false;
        match *t {
            Tok::Word => {}
            Tok::Pause(ch) => {
                let dur = match ch {
                    ',' | ';' | ':' => 0.14,
                    _ => 0.26,
                };
                let mut s = Seg::new(dur, last_f(&out));
                s.pause = Some(ch);
                out.push(s);
            }
            Tok::P(code, stress) => {
                let Some(p) = ph(code) else { continue };
                match p.k {
                    K::Vowel => {
                        let k = match stress {
                            1 => 1.35,
                            2 => 1.0,
                            _ => 0.6,
                        };
                        // (an unstressed "uh": the schwa)
                        let f = if code == "AH" && stress == 0 { [500.0, 1400.0, 2400.0] } else { p.f };
                        let mut s = Seg::new(p.dur * k * slow, f);
                        s.fe = p.to.unwrap_or(f);
                        s.av = if stress == 0 { 0.75 } else { 1.0 };
                        s.vowel = true;
                        s.stress = stress;
                        out.push(s);
                    }
                    K::Glide | K::Nasal => {
                        let mut s = Seg::new(p.dur * slow, p.f);
                        s.cons = true;
                        s.av = if p.k == K::Nasal { 0.55 } else { 0.62 };
                        if p.k == K::Nasal {
                            s.bw = [100.0, 150.0, 200.0];
                            s.nz = match code {
                                "M" => 1000.0,
                                "N" => 1500.0,
                                _ => 2400.0,
                            };
                        }
                        out.push(s);
                    }
                    K::Fric => {
                        let mut s = Seg::new(p.dur * slow, p.f);
                        s.cons = true;
                        s.voiceless = !p.voiced;
                        s.av = if p.voiced { 0.3 } else { 0.0 };
                        s.fr = fric_of(code).map(|x| x * if p.voiced { 0.55 } else { 1.0 });
                        out.push(s);
                    }
                    K::Asp => {
                        let mut s = Seg::new(p.dur * slow, p.f);
                        s.cons = true;
                        s.voiceless = true;
                        s.ah = 0.55;
                        s.next_f = true;
                        out.push(s);
                    }
                    K::Stop | K::Affric => {
                        // (the closure: silent, or a voice bar; then the burst; then, voiceless, the
                        // breath of its release; an affricate's friction after its burst)
                        let mut cl = Seg::new((if p.voiced { 0.045 } else { 0.055 }) * slow, p.f);
                        cl.cons = true;
                        cl.voiceless = !p.voiced;
                        cl.av = if p.voiced { 0.1 } else { 0.0 };
                        cl.bw = [120.0, 150.0, 200.0];
                        out.push(cl);
                        let mut b = Seg::new(0.014, p.f);
                        b.cons = true;
                        b.voiceless = !p.voiced;
                        b.fr = fric_of(if p.k == K::Affric { "T" } else { code }).map(|x| x * 1.6 * if p.voiced { 0.7 } else { 1.0 });
                        b.av = if p.voiced { 0.15 } else { 0.0 };
                        out.push(b);
                        if p.k == K::Affric {
                            let mut f = Seg::new((if p.voiced { 0.06 } else { 0.08 }) * slow, p.f);
                            f.cons = true;
                            f.voiceless = !p.voiced;
                            f.fr = fric_of(code).map(|x| x * if p.voiced { 0.55 } else { 1.0 });
                            f.av = if p.voiced { 0.3 } else { 0.0 };
                            out.push(f);
                        } else if !p.voiced {
                            let mut a = Seg::new(0.04 * slow, p.f);
                            a.cons = true;
                            a.voiceless = true;
                            a.ah = 0.45;
                            a.next_f = true;
                            out.push(a);
                        }
                    }
                }
            }
        }
    }
    // the durations' rules: a vowel longer before a voiced consonant, shorter before a voiceless
    // one; the last syllable before a pause drawn out; consonants together, quicker
    let n = out.len();
    for i in 0..n {
        let next = out.get(i + 1).copied();
        let prev = if i > 0 { Some(out[i - 1]) } else { None };
        if out[i].vowel {
            if let Some(nx) = next {
                if nx.cons {
                    out[i].dur *= if nx.voiceless { 0.85 } else { 1.15 };
                }
            }
            // (before a pause, its consonants between)
            if out[i + 1..].iter().take_while(|s| s.cons).count() + i + 1 < n && out[i + 1..].iter().find(|s| !s.cons).is_some_and(|s| s.pause.is_some()) {
                out[i].dur *= 1.35;
            }
        } else if out[i].cons && out[i].pause.is_none() && (prev.is_some_and(|p| p.cons && p.dur > 0.02) || next.is_some_and(|p| p.cons && p.dur > 0.02)) && out[i].dur > 0.03 {
            out[i].dur *= 0.8;
        }
    }
    // (an h and a stop's breath take the shape of the voiced sound after them)
    for i in 0..out.len() {
        if out[i].next_f {
            if let Some(f) = out[i + 1..].iter().find(|s| s.av > 0.5).map(|n| n.f) {
                out[i].f = f;
                out[i].fe = f;
            }
        }
    }
    out
}

/// A two-pole resonator (Klatt's: unity gain at DC).
#[derive(Clone, Copy, Default)]
struct Res {
    a: f32,
    b: f32,
    c: f32,
    y1: f32,
    y2: f32,
}
impl Res {
    fn set(&mut self, f: f32, bw: f32) {
        let t = 1.0 / RATE;
        let f = f.min(RATE * 0.45);
        self.c = -(-2.0 * PI * bw * t).exp();
        self.b = 2.0 * (-PI * bw * t).exp() * (2.0 * PI * f * t).cos();
        self.a = 1.0 - self.b - self.c;
    }
    fn tick(&mut self, x: f32) -> f32 {
        let y = self.a * x + self.b * self.y1 + self.c * self.y2;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// A band-pass filter of unity gain at its centre (for frication and bursts).
#[derive(Clone, Copy, Default)]
struct Band {
    b0: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}
impl Band {
    fn set(&mut self, f: f32, bw: f32) {
        let w = 2.0 * PI * f.min(RATE * 0.45) / RATE;
        let q = (f / bw.max(1.0)).max(0.3);
        let alpha = w.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        self.b0 = alpha / a0;
        self.a1 = -2.0 * w.cos() / a0;
        self.a2 = (1.0 - alpha) / a0;
    }
    fn tick(&mut self, x: f32) -> f32 {
        let y = self.b0 * x - self.b0 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
    fn unit(&mut self) -> f32 {
        self.next() * 0.5 + 0.5
    }
}

/// How a voice sounds: its vibrato (depth as a share of the pitch, and how fast), its jitter, how
/// breathy, its formants scaled (a woman's, a child's: higher), its glottal pulse's open share.
#[derive(Clone, Copy)]
struct Voice {
    vib: f32,
    vib_hz: f32,
    jitter: f32,
    breath: f32,
    formants: f32,
    open: f32,
}

const ANNOUNCER: Voice = Voice { vib: 0.0, vib_hz: 5.0, jitter: 0.01, breath: 0.04, formants: 1.0, open: 0.55 };
/// (how loud the frication and bursts are against the voiced sound out of the cascade)
const FRIC: f32 = 0.27;
const BREATH: f32 = 0.6;

/// The stretches as sound, adding into `out` from sample `at` (`gain` times), pitched by `f0` (Hz,
/// of the time into it).
fn render(segs: &[Seg], f0: &dyn Fn(f32) -> f32, v: Voice, gain: f32, rng: &mut Rng, out: &mut Vec<f32>, at: usize) {
    let total: f32 = segs.iter().map(|s| s.dur).sum();
    let n = (total * RATE) as usize + (0.05 * RATE) as usize;
    if out.len() < at + n {
        out.resize(at + n, 0.0);
    }
    let mut cas = [Res::default(); 5];
    cas[3].set(3300.0 * v.formants, 250.0);
    cas[4].set(3850.0 * v.formants, 300.0);
    // (the frication's bands, fixed; and a high-pass for the flat one)
    let mut bands = [Band::default(); 4];
    for (b, (f, w)) in bands.iter_mut().zip(FRIC_BANDS) {
        b.set(f * v.formants, w);
    }
    let mut hp_prev = (0.0f32, 0.0f32);
    // (a nasal's anti-resonance, and how far it's in)
    let mut anti = Anti::default();
    let mut nasal = 0.0f32;
    let mut phase = 0.0f32;
    let mut period_f0 = 100.0f32;
    let mut shimmer = 1.0f32;
    let mut g_prev = 0.0f32;
    let mut tilt = 0.0f32;
    let lerp = |a: f32, b: f32, k: f32| a + (b - a) * k;
    let lerp3 = |a: [f32; 3], b: [f32; 3], k: f32| [lerp(a[0], b[0], k), lerp(a[1], b[1], k), lerp(a[2], b[2], k)];
    let mid = |a: [f32; 3], b: [f32; 3]| lerp3(a, b, 0.5);
    let mut t0 = 0.0f32;
    let mut i0 = 0usize;
    let mut amps = [0.0f32; 2];
    let mut fr = [0.0f32; 5];
    for k in 0..n {
        let t = k as f32 / RATE;
        while i0 + 1 < segs.len() && t >= t0 + segs[i0].dur {
            t0 += segs[i0].dur;
            i0 += 1;
        }
        // (the targets, every 32 samples: formants gliding between stretches, the sources switching
        // over a few milliseconds)
        if k % 32 == 0 {
            let Some(s) = segs.get(i0) else { break };
            let lt = (t - t0).max(0.0);
            let tr = (s.dur * 0.4).min(0.045);
            let prev = if i0 > 0 { Some(&segs[i0 - 1]) } else { None };
            let next = segs.get(i0 + 1);
            let start = prev.map_or(s.f, |p| mid(p.fe, s.f));
            let end = next.map_or(s.fe, |nx| mid(s.fe, nx.f));
            let fq = if lt < tr {
                lerp3(start, s.f, lt / tr)
            } else if lt > s.dur - tr {
                lerp3(s.fe, end, ((lt - (s.dur - tr)) / tr).min(1.0))
            } else {
                lerp3(s.f, s.fe, ((lt - tr) / (s.dur - 2.0 * tr).max(1e-3)).min(1.0))
            };
            let fq = fq.map(|x| x * v.formants);
            let ramp = (lt / 0.008).min(1.0);
            let (pav, pah, pfr) = prev.map_or((0.0, 0.0, [0.0; 5]), |p| (p.av, p.ah, p.fr));
            amps = [lerp(pav, s.av, ramp), lerp(pah, s.ah, ramp)];
            for j in 0..5 {
                fr[j] = lerp(pfr[j], s.fr[j], ramp);
            }
            for j in 0..3 {
                cas[j].set(fq[j], s.bw[j]);
            }
            // (nasality comes in and goes with the nasal, a little ahead and behind)
            let want = if s.nz > 0.0 { 1.0 } else { 0.0 };
            nasal += (want - nasal) * 0.35;
            if s.nz > 0.0 {
                anti.set(s.nz * v.formants, 180.0);
            }
        }
        // the voice: a glottal pulse (Rosenberg's: opening smoothly, closing sharply, each period
        // its own, a little jittered and its loudness shimmering), as its rate of change (as the
        // lips radiate it), its top a little rolled off; breath in it while the folds are open
        phase += period_f0 / RATE;
        if phase >= 1.0 {
            phase -= 1.0;
            let vib = 1.0 + v.vib * (2.0 * PI * v.vib_hz * t).sin();
            period_f0 = f0(t) * vib * (1.0 + v.jitter * rng.next());
            shimmer = 1.0 + 0.035 * rng.next();
        }
        let (tp, tn) = (v.open * 0.72, v.open * 0.28);
        let g = if phase < tp {
            0.5 * (1.0 - (PI * phase / tp).cos())
        } else if phase < tp + tn {
            (PI * (phase - tp) / (2.0 * tn)).cos()
        } else {
            0.0
        };
        let dg = (g - g_prev) * (RATE / period_f0.max(40.0)) * 0.22 * shimmer;
        g_prev = g;
        tilt = tilt * 0.25 + dg * 0.75;
        let noise = rng.next();
        let open = if phase < v.open { 1.0 } else { 0.25 };
        let src = tilt * amps[0] + noise * (amps[1] * BREATH + v.breath * amps[0] * open);
        let mut y = src;
        for r in cas.iter_mut() {
            y = r.tick(y);
        }
        if nasal > 0.01 {
            let z = anti.tick(y);
            y += (z - y) * nasal;
        } else {
            anti.tick(y);
        }
        // the frication: noise shaped into its bands, and the flat part above 1 kHz
        let nz = rng.next();
        let mut f = 0.0;
        for j in 0..4 {
            let b = bands[j].tick(nz);
            f += b * fr[j];
        }
        let hp = 0.82 * (hp_prev.1 + nz - hp_prev.0);
        hp_prev = (nz, hp);
        f += hp * fr[4] * 0.6;
        out[at + k] += (y + f * FRIC * 8.0) * gain;
    }
}

/// An anti-resonator (Klatt's): a notch where a nasal's side branch swallows the sound.
#[derive(Clone, Copy, Default)]
struct Anti {
    a: f32,
    b: f32,
    c: f32,
    x1: f32,
    x2: f32,
}
impl Anti {
    fn set(&mut self, f: f32, bw: f32) {
        let mut r = Res::default();
        r.set(f, bw);
        self.a = 1.0 / r.a;
        self.b = -r.b / r.a;
        self.c = -r.c / r.a;
    }
    fn tick(&mut self, x: f32) -> f32 {
        if self.a == 0.0 {
            return x;
        }
        let y = self.a * x + self.b * self.x1 + self.c * self.x2;
        self.x2 = self.x1;
        self.x1 = x;
        y
    }
}

/// The pitch through a phrase: falling from its start (declination), up on its stressed vowels, an
/// exclamation's last stressed one higher, falling after; the end of a statement falling low; a
/// question rising. As (time, Hz) points, for `f0` to join up.
fn intonation(segs: &[Seg], base: f32, range: f32) -> Vec<(f32, f32)> {
    let mut pts = Vec::new();
    let mut t = 0.0;
    let mut phrase: Vec<(f32, &Seg)> = Vec::new();
    let close = |phrase: &mut Vec<(f32, &Seg)>, end: Option<char>, pts: &mut Vec<(f32, f32)>| {
        let vowels: Vec<&(f32, &Seg)> = phrase.iter().filter(|(_, s)| s.vowel).collect();
        let n = vowels.len().max(1) as f32;
        let last_stressed = vowels.iter().rposition(|(_, s)| s.stress == 1);
        for (k, (at, s)) in vowels.iter().enumerate() {
            let decl = base + range * 0.35 * (1.0 - k as f32 / n);
            let accent = match s.stress {
                1 => range * 0.5,
                2 => range * 0.2,
                _ => 0.0,
            };
            let mid = at + s.dur * 0.5;
            if Some(k) == last_stressed && end == Some('!') {
                pts.push((*at, decl + range * 0.9));
                pts.push((at + s.dur, decl - range * 0.15));
            } else if k + 1 == vowels.len() && matches!(end, Some('.') | None) {
                pts.push((*at, decl + accent));
                pts.push((at + s.dur, base - range * 0.25));
            } else if k + 1 == vowels.len() && end == Some('?') {
                pts.push((*at, decl));
                pts.push((at + s.dur, decl + range));
            } else {
                pts.push((mid, decl + accent));
            }
        }
        phrase.clear();
    };
    for s in segs {
        if let Some(p) = s.pause {
            close(&mut phrase, Some(p), &mut pts);
        } else {
            phrase.push((t, s));
        }
        t += s.dur;
    }
    close(&mut phrase, None, &mut pts);
    pts
}

fn f0_of(pts: &[(f32, f32)], t: f32, fallback: f32) -> f32 {
    match pts.iter().position(|p| p.0 > t) {
        None => pts.last().map_or(fallback, |p| p.1),
        Some(0) => pts[0].1,
        Some(i) => {
            let (a, b) = (pts[i - 1], pts[i]);
            a.1 + (b.1 - a.1) * ((t - a.0) / (b.0 - a.0).max(1e-4))
        }
    }
}

/// Finishes a sound: no DC, its peak at `peak`, softly limited.
fn finish(out: &mut [f32], peak: f32) {
    let mut prev_x = 0.0;
    let mut prev_y = 0.0;
    for v in out.iter_mut() {
        let y = *v - prev_x + 0.995 * prev_y;
        prev_x = *v;
        prev_y = y;
        *v = y;
    }
    let m = out.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    let k = 1.6;
    for v in out.iter_mut() {
        *v = (*v / m * k).tanh() / k.tanh() * peak;
    }
}

/// A filter's shape: a peak (centre, Q, dB), or a low shelf (corner, dB).
enum Shape {
    Peak(f32, f32, f32),
    LowShelf(f32, f32),
}

/// Equalises `out` in place (RBJ's biquads).
fn eq(out: &mut [f32], shape: Shape) {
    let (b0, b1, b2, a0, a1, a2) = match shape {
        Shape::Peak(f, q, db) => {
            let a = 10f32.powf(db / 40.0);
            let w = 2.0 * PI * f / RATE;
            let al = w.sin() / (2.0 * q);
            (1.0 + al * a, -2.0 * w.cos(), 1.0 - al * a, 1.0 + al / a, -2.0 * w.cos(), 1.0 - al / a)
        }
        Shape::LowShelf(f, db) => {
            let a = 10f32.powf(db / 40.0);
            let w = 2.0 * PI * f / RATE;
            let al = w.sin() / 2.0 * 2f32.sqrt();
            let c = w.cos();
            let sa = 2.0 * a.sqrt() * al;
            (a * ((a + 1.0) - (a - 1.0) * c + sa), 2.0 * a * ((a - 1.0) - (a + 1.0) * c), a * ((a + 1.0) - (a - 1.0) * c - sa), (a + 1.0) + (a - 1.0) * c + sa, -2.0 * ((a - 1.0) + (a + 1.0) * c), (a + 1.0) + (a - 1.0) * c - sa)
        }
    };
    let (b0, b1, b2, a1, a2) = (b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0);
    let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
    for v in out.iter_mut() {
        let x = *v;
        let y = b0 * x + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
        x2 = x1;
        x1 = x;
        y2 = y1;
        y1 = y;
        *v = y;
    }
}

/// The announcer saying `text`: a deep man's voice, slow and emphatic, as samples at `RATE`.
pub fn speak(text: &str) -> Vec<f32> {
    let segs = segments(&tokens(text), 1.15);
    if segs.is_empty() {
        return Vec::new();
    }
    let pts = intonation(&segs, 92.0, 70.0);
    let mut out = Vec::new();
    let mut rng = Rng(0x5EED_1234);
    render(&segs, &|t| f0_of(&pts, t, 95.0), ANNOUNCER, 1.0, &mut rng, &mut out, 0);
    // (a broadcast voice: its presence lifted, a little warmth under it)
    eq(&mut out, Shape::Peak(2800.0, 1.0, 4.5));
    eq(&mut out, Shape::LowShelf(160.0, 3.0));
    eq(&mut out, Shape::Peak(450.0, 1.2, -2.0));
    finish(&mut out, 0.9);
    out
}

/// A man's laugh, as the announcer laughs at something funny: a run of breathy "ha"s (four to seven),
/// each a quick breath then the vowel, higher at first and falling, quicker and quieter as it goes,
/// the timing a little uneven; then a sharp breath in. Different for each `seed`, the same for the
/// same one. Mono at `RATE`.
pub fn laugh(seed: u32) -> Vec<f32> {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9) | 1);
    let n = 4 + (rng.unit() * 4.0) as usize;
    let mut segs: Vec<Seg> = Vec::new();
    // (each burst: its start, and its pitch)
    let mut bursts: Vec<(f32, f32)> = Vec::new();
    let mut t = 0.0;
    let vowel = if rng.unit() < 0.5 { "AA" } else { "AH" };
    let toks = [Tok::P("HH", 0), Tok::P(vowel, 1)];
    for b in 0..n {
        let k = b as f32 / n as f32;
        let mut ss = segments(&toks, 1.0);
        // (the breath quick, the vowel short, each a little shorter and quieter than the one before)
        let quick = 1.0 - 0.3 * k;
        ss[0].dur = (0.035 + 0.02 * rng.unit()) * quick;
        ss[0].ah = 0.9;
        if let Some(v) = ss.get_mut(1) {
            v.dur = (0.085 + 0.04 * rng.unit()) * quick;
            v.av = 1.0 - 0.45 * k;
            v.ah = 0.35;
        }
        let pitch = (205.0 - 70.0 * k) * (1.0 + 0.08 * rng.next());
        bursts.push((t, pitch));
        t += ss.iter().map(|x| x.dur).sum::<f32>();
        segs.extend(ss);
        // (a catch of breath between: silent, uneven)
        let mut gap = Seg::new(0.03 + 0.05 * rng.unit() + 0.02 * k, [500.0, 1500.0, 2500.0]);
        gap.ah = 0.08;
        t += gap.dur;
        segs.push(gap);
    }
    // the breath in: noise, rising, short
    let mut inhale = Seg::new(0.22, [600.0, 1300.0, 2500.0]);
    inhale.ah = 0.5;
    segs.push(inhale);
    let pitch_at = move |x: f32| -> f32 {
        let i = bursts.iter().rposition(|b| b.0 <= x).unwrap_or(0);
        let (start, p) = bursts[i];
        // (each "ha" falls a little as it's said)
        p * (1.0 - 0.15 * ((x - start) / 0.14).clamp(0.0, 1.0))
    };
    let mut out = Vec::new();
    let v = Voice { vib: 0.0, vib_hz: 5.0, jitter: 0.05, breath: 0.32, formants: 1.0, open: 0.62 };
    render(&segs, &pitch_at, v, 1.0, &mut rng, &mut out, 0);
    finish(&mut out, 0.85);
    out
}

/// A crowd going up, `secs` long: dozens of voices yelling (yeah, woo, hey), men's and women's,
/// near and far, a few screaming high; applause, thick then thinning; under it the room's roar.
/// The same for the same `seed`.
pub fn crowd(secs: f32, seed: u32) -> Vec<f32> {
    let n = (secs * RATE) as usize;
    let mut out = vec![0.0f32; n];
    let mut rng = Rng(seed | 1);
    // (how it goes: up fast, held, dying away)
    let env = |t: f32| ((t / 0.35).min(1.0)) * (1.0 - ((t - secs * 0.45) / (secs * 0.55)).clamp(0.0, 1.0)).powf(1.5);
    // the yells
    let words = ["Y EH1 AE1", "W UW1", "AA1", "HH EY1", "Y EH1 S", "W UW1 HH UW1", "Y EH1 AE1 HH", "AA1 AA1"];
    let voices = 42;
    for k in 0..voices {
        let woman = rng.unit() < 0.45;
        let scream = rng.unit() < 0.14;
        let far = rng.unit() < 0.5;
        let word = words[(rng.unit() * words.len() as f32) as usize % words.len()];
        let toks: Vec<Tok> = word
            .split_whitespace()
            .filter_map(|t| {
                let (code, st) = (&t[..t.len() - t.ends_with(|c: char| c.is_ascii_digit()) as usize], t.chars().last().and_then(|c| c.to_digit(10)).unwrap_or(0) as u8);
                CODES.iter().find(|c| **c == code).map(|c| Tok::P(c, st))
            })
            .collect();
        let stretch = 1.6 + rng.unit() * 2.4;
        let segs = segments(&toks, stretch);
        // (pitch: a man's, a woman's, a scream's; up, then down at the end)
        let base = if scream { 520.0 + rng.unit() * 380.0 } else if woman { 230.0 + rng.unit() * 130.0 } else { 125.0 + rng.unit() * 90.0 };
        let total: f32 = segs.iter().map(|s| s.dur).sum();
        let rise = 1.25 + rng.unit() * 0.35;
        let f0 = move |t: f32| {
            let x = (t / total.max(0.1)).clamp(0.0, 1.0);
            base * (1.0 + (rise - 1.0) * (x * PI).sin().powf(0.7) - 0.15 * x * x)
        };
        let v = Voice { vib: if scream { 0.03 } else { 0.012 }, vib_hz: 5.0 + rng.unit() * 2.0, jitter: 0.03, breath: if scream { 0.25 } else { 0.15 }, formants: if woman || scream { 1.17 } else { 1.0 }, open: if scream { 0.45 } else { 0.6 } };
        // (when: most at once at the start, more coming in after)
        let start = if k < voices * 2 / 3 { rng.unit() * 0.5 } else { 0.4 + rng.unit() * secs * 0.45 };
        let at = (start * RATE) as usize;
        let gain = (if far { 0.35 } else { 0.8 }) * (if scream { 0.5 } else { 1.0 }) * (0.6 + rng.unit() * 0.4);
        let mut one = Vec::new();
        render(&segs, &f0, v, 1.0, &mut rng, &mut one, 0);
        // (each one's level, and far ones duller)
        let m = one.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
        let mut lp = 0.0f32;
        for (j, s) in one.iter().enumerate() {
            if at + j >= n {
                break;
            }
            let mut x = s / m;
            if far {
                lp += (x - lp) * 0.25;
                x = lp;
            }
            out[at + j] += x * gain * 0.22 * env((at + j) as f32 / RATE);
        }
    }
    // the applause: claps, each a few milliseconds of noise in its own band
    let mut t = 0.12;
    while t < secs {
        let dens = 25.0 + 110.0 * env(t);
        t += -(rng.unit().max(1e-4)).ln() / dens;
        let at = (t * RATE) as usize;
        let mut b = Band::default();
        b.set(900.0 + rng.unit() * 1500.0, 900.0 + rng.unit() * 800.0);
        let amp = 0.2 + rng.unit() * 0.5;
        let len = (0.012 * RATE) as usize;
        let decay = 0.002 + rng.unit() * 0.004;
        for j in 0..len {
            if at + j >= n {
                break;
            }
            let e = (-(j as f32 / RATE) / decay).exp();
            out[at + j] += b.tick(rng.next()) * amp * e * 1.6 * env(t).max(0.25);
        }
    }
    // the roar: the room full of voices too many to tell apart (noise in a voice's bands, swelling)
    let mut bands = [Band::default(); 3];
    bands[0].set(450.0, 400.0);
    bands[1].set(1100.0, 700.0);
    bands[2].set(2500.0, 1400.0);
    for (j, v) in out.iter_mut().enumerate() {
        let t = j as f32 / RATE;
        let wob = 0.8 + 0.2 * (t * 1.3).sin() * (t * 0.7 + 1.0).sin();
        let x = rng.next();
        let r = bands[0].tick(x) * 0.5 + bands[1].tick(x) * 0.35 + bands[2].tick(x) * 0.12;
        *v += r * 0.6 * env(t) * wob;
    }
    finish(&mut out, 0.85);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn the_announcer_says_its_calls() {
        for text in ["Round 2. New branch.", "Merge conflict!", "Merged into main. Ivan Lugo wins!", "Force push!", "17 in a row!", "moorbrook is eliminated! Branch deleted!"] {
            let s = speak(text);
            let secs = s.len() as f32 / RATE;
            eprintln!("{text:?}: {secs:.2} s, rms {:.3}", rms(&s));
            assert!(secs > 0.3 && secs < 6.0, "{text}: {secs} s");
            assert!(s.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
            assert!(rms(&s) > 0.05, "{text}: silent");
        }
    }

    #[test]
    fn names_are_sounded_out() {
        let p = |w: &str| sound_out(w).iter().map(|(p, s)| format!("{p}{s}")).collect::<Vec<_>>().join(" ");
        for w in ["moorbrook", "ivan", "lugo", "alexander", "mitchell", "sharkdp", "bevy", "makepad"] {
            eprintln!("{w}: {}", p(w));
            assert!(!sound_out(w).is_empty());
        }
        assert_eq!(p("moorbrook"), "M0 UW1 R0 B0 R0 UW0 K0");
    }

    #[test]
    fn frication_and_vowels_are_balanced() {
        // (an s against the vowel beside it: quieter, but there)
        let segs = segments(&tokens("ah sss ah"), 1.0);
        let mut out = Vec::new();
        render(&segs, &|_| 100.0, ANNOUNCER, 1.0, &mut Rng(7), &mut out, 0);
        let at = |a: f32, b: f32| rms(&out[(a * RATE) as usize..(b * RATE) as usize]);
        let t: Vec<f32> = segs.iter().scan(0.0, |acc, s| { *acc += s.dur; Some(*acc) }).collect();
        let vowel = at(0.02, t[0] - 0.02);
        let s_ = at(t[0] + 0.02, t[1] - 0.02);
        eprintln!("vowel {vowel:.3}, s {s_:.3}, ratio {:.2}", s_ / vowel);
        assert!(s_ / vowel > 0.12 && s_ / vowel < 0.9, "s against a vowel: {}", s_ / vowel);
    }

    #[test]
    fn the_crowd_cheers() {
        let c = crowd(5.0, 42);
        assert_eq!(c.len(), (5.0 * RATE) as usize);
        assert!(c.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        let sec = |a: f32| rms(&c[(a * RATE) as usize..((a + 0.5) * RATE) as usize]);
        eprintln!("crowd: {:.3} {:.3} {:.3} {:.3}", sec(0.0), sec(1.0), sec(3.0), sec(4.4));
        assert!(sec(1.0) > sec(4.4) * 1.5, "it should die away");
    }
}
