#!/usr/bin/env python3
"""Packs the CMU Pronouncing Dictionary (cmusphinx/cmudict's cmudict.dict, BSD-licensed) for
gitFighter's announcer (voice/src/g2p.rs): each word's first pronunciation, sorted, one byte a
phoneme (ARPAbet's 39, in core/src/voice.rs's CODES order, the stress in the top bits).

    scripts/pack_cmudict.py cmudict.dict voice/data/cmudict.bin

Format: b"CMU1", the entries' count (u32, little-endian), then each entry: the word (ASCII), 0, its
phonemes (code | stress << 6), 255."""
import re
import struct
import sys

CODES = ["IY", "IH", "EH", "AE", "AA", "AO", "UH", "UW", "AH", "ER", "AW", "AY", "EY", "OW", "OY", "W", "Y", "R", "L", "M", "N", "NG", "F", "V", "TH", "DH", "S", "Z", "SH", "ZH", "HH", "P", "B", "T", "D", "K", "G", "CH", "JH"]


def main(src, dst):
    words = {}
    for line in open(src, encoding="utf-8"):
        line = line.split("#")[0].strip()
        if not line:
            continue
        word, *phones = line.split()
        if "(" in word or not re.fullmatch(r"[a-z'][a-z'.\-]*", word) or word in words:
            continue
        out = []
        for p in phones:
            m = re.fullmatch(r"([A-Z]+)([012]?)", p)
            if not m or m.group(1) not in CODES:
                out = None
                break
            out.append(CODES.index(m.group(1)) | (int(m.group(2) or 0) << 6))
        if out:
            words[word] = bytes(out)
    body = bytearray()
    for w in sorted(words, key=lambda x: x.encode()):
        body += w.encode() + b"\x00" + words[w] + b"\xff"
    with open(dst, "wb") as f:
        f.write(b"CMU1" + struct.pack("<I", len(words)) + body)
    print(f"{len(words)} words, {len(body) + 8} bytes")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
