#!/usr/bin/env bash
# Builds talkdude for Microsoft Edge: the Rust screen and the Rust app backend
# (a worker) as an Edge extension, plus the start page the shortcut opens.
# Usage: scripts/build-edge.sh [output folder]   (default: windows-edge/build)
set -euo pipefail
cd "$(dirname "$0")/.."
OUT="$(realpath -m "${1:-windows-edge/build}")"
rm -rf "$OUT"
mkdir -p "$OUT/app"

# SIMD makes the on-device AI and Whisper several times faster; a bigger stack
# lets the JavaScript sandbox (Run) go deep without crashing.
(cd ui && RUSTFLAGS="-C target-feature=+simd128 -C link-arg=-zstack-size=16777216" \
  trunk build web.html --release --dist "$OUT/app")

# Extension pages may not run inline scripts: move Trunk's start-up script to a file.
python3 - "$OUT/app/index.html" <<'PY'
import re, sys
p = sys.argv[1]
html = open(p, encoding="utf-8").read()
m = re.search(r'<script type="module">(.*?)</script>', html, re.S)
assert m, "no start-up script found"
open(p.replace("index.html", "boot.js"), "w", encoding="utf-8").write(m.group(1).strip() + "\n")
html = html[:m.start()] + '<script type="module" src="./boot.js"></script>' + html[m.end():]
open(p, "w", encoding="utf-8").write(html)
PY

cp windows-edge/extension/* "$OUT/app/"
# The extension's version follows the app's.
python3 - "$OUT/app/manifest.json" <<'PY'
import json, sys
p = sys.argv[1]
version = json.load(open("src-tauri/tauri.conf.json", encoding="utf-8"))["version"]
m = json.load(open(p, encoding="utf-8"))
m["version"] = version
json.dump(m, open(p, "w", encoding="utf-8"), indent=2)
PY
cp windows-edge/launcher.html "$OUT/index.html"
ls -la "$OUT" "$OUT/app"
