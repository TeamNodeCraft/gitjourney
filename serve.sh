#!/bin/sh
# Serves www/ on http://localhost:8020 (wasm needs http, not file://).
cd "$(dirname "$0")/www" && exec python3 -m http.server "${PORT:-8020}" --bind 127.0.0.1
