#!/usr/bin/env python3
"""Fetches some files out of a zip on a web server without downloading the whole of it: the zip's
index (its central directory, at its end) by an HTTP range request, then each wanted entry by its
own range, inflated here.

    python3 scripts/fetch_zip_entries.py URL OUT_DIR PREFIX [PREFIX ...]

Every entry whose path starts with a PREFIX is written under OUT_DIR at its path in the zip.
(scripts/fetch_makehuman.sh uses it for MakeHuman's teeth and tongue, a few hundred KB of its
281 MB system-assets pack.)
"""

import os
import struct
import sys
import urllib.request
import zlib

UA = {'User-Agent': 'gitjourney-build'}


def fetch(url, rng):
    """A range of the file (tried three times): its bytes, and the file's whole size."""
    for attempt in range(3):
        try:
            req = urllib.request.Request(url, headers={**UA, 'Range': f'bytes={rng}'})
            with urllib.request.urlopen(req, timeout=90) as r:
                if r.status != 206:
                    raise SystemExit(f'{url}: the server ignored the range ({r.status})')
                total = int(r.headers['Content-Range'].rsplit('/', 1)[1])
                return r.read(), total
        except (TimeoutError, OSError) as e:
            if attempt == 2:
                raise
            print(f'(retrying after {e})', file=sys.stderr)


def get(url, start, end):
    return fetch(url, f'{start}-{end}')[0]


def main():
    url, out, prefixes = sys.argv[1], sys.argv[2], sys.argv[3:]
    tail, n = fetch(url, '-65557')
    at = tail.rfind(b'PK\x05\x06')
    if at < 0:
        raise SystemExit('no end of central directory: not a zip?')
    cd_size, cd_off = struct.unpack('<II', tail[at + 12:at + 20])
    cd = get(url, cd_off, cd_off + cd_size - 1)
    entries, i = [], 0
    while i + 46 <= len(cd) and cd[i:i + 4] == b'PK\x01\x02':
        method, = struct.unpack('<H', cd[i + 10:i + 12])
        csize, usize = struct.unpack('<II', cd[i + 20:i + 28])
        nlen, xlen, clen = struct.unpack('<HHH', cd[i + 28:i + 34])
        off, = struct.unpack('<I', cd[i + 42:i + 46])
        name = cd[i + 46:i + 46 + nlen].decode('utf-8', 'replace')
        entries.append((name, method, csize, usize, off))
        i += 46 + nlen + xlen + clen
    want = [e for e in entries if any(e[0].startswith(p) for p in prefixes) and not e[0].endswith('/')]
    if not want:
        raise SystemExit('nothing matched; entries look like: ' + ', '.join(e[0] for e in entries[:8]))
    for name, method, csize, usize, off in want:
        head = get(url, off, off + 29)
        nlen, xlen = struct.unpack('<HH', head[26:30])
        start = off + 30 + nlen + xlen
        data = get(url, start, start + csize - 1) if csize else b''
        if method == 8:
            data = zlib.decompress(data, -15)
        elif method != 0:
            raise SystemExit(f'{name}: compression method {method} not handled')
        if len(data) != usize:
            raise SystemExit(f'{name}: {len(data)} bytes, expected {usize}')
        path = os.path.normpath(os.path.join(out, name))
        if not path.startswith(os.path.normpath(out) + os.sep):
            raise SystemExit(f'{name}: outside {out}')
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, 'wb') as f:
            f.write(data)
        print(f'{name}  {usize} bytes')


if __name__ == '__main__':
    main()
