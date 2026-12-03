//! Text to Kokoro's phonemes (misaki's American set, as its vocabulary has them): gitjourney-core's
//! lexicon and letter-to-sound rules give ARPAbet with stress; each phoneme mapped, a stress mark
//! before its vowel, words spaced, the punctuation kept (Kokoro reads its excitement from it).

use gitjourney_core::voice::{units_with, Unit};
use std::sync::OnceLock;

/// The CMU Pronouncing Dictionary (BSD-licensed: data/CMUDICT-LICENSE), packed by
/// scripts/pack_cmudict.py: 126,000 words' ARPAbet, for the words the game's own list doesn't have.
static CMUDICT: &[u8] = include_bytes!("../data/cmudict.bin");
const CODES: [&str; 39] = ["IY", "IH", "EH", "AE", "AA", "AO", "UH", "UW", "AH", "ER", "AW", "AY", "EY", "OW", "OY", "W", "Y", "R", "L", "M", "N", "NG", "F", "V", "TH", "DH", "S", "Z", "SH", "ZH", "HH", "P", "B", "T", "D", "K", "G", "CH", "JH"];

/// Where each entry starts in the packed dictionary (made the first time it's asked).
fn index() -> &'static [u32] {
    static INDEX: OnceLock<Vec<u32>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let d = CMUDICT;
        let n = u32::from_le_bytes([d[4], d[5], d[6], d[7]]) as usize;
        let mut v = Vec::with_capacity(n);
        let mut p = 8;
        while p < d.len() {
            v.push(p as u32);
            while p < d.len() && d[p] != 0xff {
                p += 1;
            }
            p += 1;
        }
        v
    })
}

/// A word's pronunciation in the dictionary, as ARPAbet with stress ("TH R UW1").
pub fn cmudict(word: &str) -> Option<String> {
    let d = CMUDICT;
    let key = word.as_bytes();
    let idx = index();
    let entry_word = |p: usize| -> &[u8] {
        let end = d[p..].iter().position(|&b| b == 0).map_or(d.len(), |e| p + e);
        &d[p..end]
    };
    let i = idx.binary_search_by(|&p| entry_word(p as usize).cmp(key)).ok()?;
    let p = idx[i] as usize + key.len() + 1;
    let mut out = Vec::new();
    for &b in d[p..].iter().take_while(|&&b| b != 0xff) {
        let (code, stress) = (CODES.get((b & 63) as usize)?, b >> 6);
        out.push(if matches!(*code, "IY" | "IH" | "EH" | "AE" | "AA" | "AO" | "UH" | "UW" | "AH" | "ER" | "AW" | "AY" | "EY" | "OW" | "OY") { format!("{code}{stress}") } else { code.to_string() });
    }
    Some(out.join(" "))
}

/// Kokoro's vocabulary: each symbol's id (from the model's tokenizer.json).
const VOCAB: &[(char, i64)] = &[('$', 0), (';', 1), (':', 2), (',', 3), ('.', 4), ('!', 5), ('?', 6), ('—', 9), ('…', 10), ('"', 11), ('(', 12), (')', 13), ('“', 14), ('”', 15), (' ', 16), ('̃', 17), ('ʣ', 18), ('ʥ', 19), ('ʦ', 20), ('ʨ', 21), ('ᵝ', 22), ('ꭧ', 23), ('A', 24), ('I', 25), ('O', 31), ('Q', 33), ('S', 35), ('T', 36), ('W', 39), ('Y', 41), ('ᵊ', 42), ('a', 43), ('b', 44), ('c', 45), ('d', 46), ('e', 47), ('f', 48), ('h', 50), ('i', 51), ('j', 52), ('k', 53), ('l', 54), ('m', 55), ('n', 56), ('o', 57), ('p', 58), ('q', 59), ('r', 60), ('s', 61), ('t', 62), ('u', 63), ('v', 64), ('w', 65), ('x', 66), ('y', 67), ('z', 68), ('ɑ', 69), ('ɐ', 70), ('ɒ', 71), ('æ', 72), ('β', 75), ('ɔ', 76), ('ɕ', 77), ('ç', 78), ('ɖ', 80), ('ð', 81), ('ʤ', 82), ('ə', 83), ('ɚ', 85), ('ɛ', 86), ('ɜ', 87), ('ɟ', 90), ('ɡ', 92), ('ɥ', 99), ('ɨ', 101), ('ɪ', 102), ('ʝ', 103), ('ɯ', 110), ('ɰ', 111), ('ŋ', 112), ('ɳ', 113), ('ɲ', 114), ('ɴ', 115), ('ø', 116), ('ɸ', 118), ('θ', 119), ('œ', 120), ('ɹ', 123), ('ɾ', 125), ('ɻ', 126), ('ʁ', 128), ('ɽ', 129), ('ʂ', 130), ('ʃ', 131), ('ʈ', 132), ('ʧ', 133), ('ʊ', 135), ('ʋ', 136), ('ʌ', 138), ('ɣ', 139), ('ɤ', 140), ('χ', 142), ('ʎ', 143), ('ʒ', 147), ('ʔ', 148), ('ˈ', 156), ('ˌ', 157), ('ː', 158), ('ʰ', 162), ('ʲ', 164), ('↓', 169), ('→', 171), ('↗', 172), ('↘', 173), ('ᵻ', 177)];

fn misaki(p: &str, stress: u8) -> &'static str {
    match p {
        "AA" => "ɑ",
        "AE" => "æ",
        "AH" => {
            if stress == 0 {
                "ə"
            } else {
                "ʌ"
            }
        }
        "AO" => "ɔ",
        "AW" => "W",
        "AY" => "I",
        "EH" => "ɛ",
        "ER" => {
            if stress == 0 {
                "əɹ"
            } else {
                "ɜɹ"
            }
        }
        "EY" => "A",
        "IH" => "ɪ",
        "IY" => "i",
        "OW" => "O",
        "OY" => "Y",
        "UH" => "ʊ",
        "UW" => "u",
        "B" => "b",
        "CH" => "ʧ",
        "D" => "d",
        "DH" => "ð",
        "F" => "f",
        "G" => "ɡ",
        "HH" => "h",
        "JH" => "ʤ",
        "K" => "k",
        "L" => "l",
        "M" => "m",
        "N" => "n",
        "NG" => "ŋ",
        "P" => "p",
        "R" => "ɹ",
        "S" => "s",
        "SH" => "ʃ",
        "T" => "t",
        "TH" => "θ",
        "V" => "v",
        "W" => "w",
        "Y" => "j",
        "Z" => "z",
        "ZH" => "ʒ",
        _ => "",
    }
}

fn is_vowel(p: &str) -> bool {
    matches!(p, "AA" | "AE" | "AH" | "AO" | "AW" | "AY" | "EH" | "ER" | "EY" | "IH" | "IY" | "OW" | "OY" | "UH" | "UW")
}

/// A word the dictionary doesn't have, as two or three it does, run together ("gitcache": "git"
/// "cache"), the longest first part tried first; else None (the spelling rules have it).
fn compound(w: &str, depth: u32) -> Option<String> {
    if !w.is_ascii() || w.len() < 5 {
        return None;
    }
    for i in (2..=w.len() - 2).rev() {
        let (a, b) = (&w[..i], &w[i..]);
        if b.len() < 2 {
            continue;
        }
        if let Some(pa) = cmudict(a) {
            let pb = cmudict(b).or_else(|| if depth < 1 { compound(b, depth + 1) } else { None });
            if let Some(pb) = pb {
                return Some(format!("{pa} {pb}"));
            }
        }
    }
    None
}

/// A word's pronunciation: the dictionary's, or its parts' if it's words run together.
fn lookup(w: &str) -> Option<String> {
    cmudict(w).or_else(|| compound(w, 0))
}

/// `text` as Kokoro's phonemes: "Merged into main." -> "mˈɜɹʤd ˈɪntu mˈAn.".
pub fn phonemes(text: &str) -> String {
    let mut out = String::new();
    for u in units_with(text, &lookup) {
        match u {
            Unit::Word => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            Unit::Punct(c) => {
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push(c);
                out.push(' ');
            }
            Unit::Phone(p, s) => {
                if is_vowel(p) {
                    match s {
                        1 => out.push('ˈ'),
                        2 => out.push('ˌ'),
                        _ => {}
                    }
                }
                out.push_str(misaki(p, s));
            }
        }
    }
    // Connected-speech elision: link unstressed object pronoun "it" (" ˈɪt") directly onto a
    // preceding word so Kokoro says "believe-it", "blocks-it", "takes-it" smoothly without a pause.
    let mut s = out.trim().to_string();
    for suffix in [" ˈɪt?", " ˈɪt!", " ˈɪt.", " ˈɪt,", " ˈɪt "] {
        let linked = format!("ɪt{}", &suffix[suffix.len() - 1..]);
        s = s.replace(suffix, &linked);
    }
    if s.ends_with(" ˈɪt") {
        let n = s.len() - " ˈɪt".len();
        s.truncate(n);
        s.push_str("ɪt");
    }
    s
}

/// Phonemes as the model's ids, with its start and end (0) around them.
pub fn ids(phonemes: &str) -> Vec<i64> {
    let mut v = vec![0];
    v.extend(phonemes.chars().filter_map(|c| VOCAB.iter().find(|(k, _)| *k == c).map(|(_, i)| *i)));
    v.push(0);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_as_phonemes() {
        for (t, want) in [("Merged into main.", "mˈɜɹʤd ˈɪntu mˈAn."), ("Force push!", "fˈɔɹs pˈʊʃ!")] {
            let p = phonemes(t);
            eprintln!("{t:?} -> {p:?}");
            assert_eq!(p, want);
        }
        let i = ids("ˈæ!");
        assert_eq!(i, vec![0, 156, 72, 5, 0]);
    }
}

#[cfg(test)]
mod more {
    #[test]
    fn throws_is_throws() {
        assert_eq!(super::phonemes("Admin throws moorbrook!"), "ˈædmɪn θɹˈOz mˈʊɹbɹˈʊk!");
    }
}

#[cfg(test)]
mod dictionary {
    #[test]
    fn looks_words_up() {
        assert_eq!(super::cmudict("through").as_deref(), Some("TH R UW1"));
        assert_eq!(super::cmudict("can't").as_deref(), Some("K AE1 N T"));
        assert_eq!(super::cmudict("notaword"), None);
        for t in ["Unbelievable! What a tremendous comeback!", "The crowd goes absolutely wild!", "Can't stop it! That's devastating!"] {
            eprintln!("{t:?} -> {}", super::phonemes(t));
        }
        assert_eq!(super::phonemes("unbelievable"), "ˌʌnbəlˈivəbəl");
    }
}

#[cfg(test)]
mod through {
    #[test]
    fn through_is_through() {
        assert_eq!(super::phonemes("Nothing gets through!"), "nˈʌθɪŋ ɡˈɛts θɹˈu!");
    }
}

#[cfg(test)]
mod cache_probe {
    #[test]
    fn cache_words() {
        for t in ["cache", "historyCache", "gitcache", "moorbrook"] {
            eprintln!("{t:?} -> {}", super::phonemes(t));
        }
        assert_eq!(super::phonemes("gitcache"), "ɡˈɪt kˈæʃ".replace(' ', ""));
    }
}

#[cfg(test)]
mod laughs {
    #[test]
    fn laughs_say_well() {
        for t in ["Ha ha!", "Ha ha ha!", "Oh ho ho!", "Heh heh!", "Ha, oh dear!"] {
            eprintln!("{t:?} -> {}", super::phonemes(t));
        }
    }
}

#[cfg(test)]
mod tech {
    /// Technical words as developers say them: SPIR-V "spir-v", B-rep "b-rep", WASM "wazm".
    #[test]
    fn said_as_developers_say_them() {
        let p = super::phonemes;
        for t in ["SPIR-V", "spirv", "B-rep", "brep", "WGSL", "wasm", "nginx", "sudo", "enum", "gif", "kubernetes", "the vec3 shader"] {
            eprintln!("{t:?} -> {}", p(t));
        }
        assert_eq!(p("SPIR-V"), p("spirv").replace("ˈɪɹvˈi", "ˈɪɹ vˈi"));
        assert_eq!(p("B-rep").replace(' ', ""), p("brep").replace(' ', "").replace("ˌ", "ˈ"));
        assert!(p("wasm").contains('z'), "wasm is wazm: {}", p("wasm"));
        assert_eq!(p("ast"), "ˈAˈɛstˈi", "ast is A-S-T");
    }
}

#[cfg(test)]
mod lol {
    #[test]
    fn lol_and_wip() {
        for t in ["L O L!", "lol", "wip", "lgtm, the CI is green", "Here we git!"] {
            eprintln!("{t:?} -> {}", super::phonemes(t));
        }
        // (said as a word, "loll", not its letters)
        assert_eq!(super::phonemes("lol"), "lˈɑl");
    }
}
