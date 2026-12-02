//! Text to Kokoro's phonemes (misaki's American set, as its vocabulary has them): gitjourney-core's
//! lexicon and letter-to-sound rules give ARPAbet with stress; each phoneme mapped, a stress mark
//! before its vowel, words spaced, the punctuation kept (Kokoro reads its excitement from it).

use gitjourney_core::voice::{units, Unit};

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

/// `text` as Kokoro's phonemes: "Merged into main." -> "mˈɜɹʤd ˈɪntu mˈAn.".
pub fn phonemes(text: &str) -> String {
    let mut out = String::new();
    for u in units(text) {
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
    out.trim().to_string()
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
