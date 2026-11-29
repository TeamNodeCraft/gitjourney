#!/bin/sh
# Serves www/ on http://localhost:8020 (wasm needs http, not file://). Nothing is cached: after a
# rebuild or an edit, a reload always gets the new files (a browser otherwise keeps its own guess
# of how long a file without cache headers stays fresh, and runs old scripts).
cd "$(dirname "$0")/www" && exec python3 -c '
import http.server, sys
class NoCache(http.server.SimpleHTTPRequestHandler):
    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        super().end_headers()
http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), NoCache).serve_forever()
' "${PORT:-8020}"
