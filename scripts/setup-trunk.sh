#!/usr/bin/env bash
# Installs Trunk (builds the Rust UI to WebAssembly) on Linux, macOS or Windows (Git Bash).
set -euo pipefail
VERSION="${TRUNK_VERSION:-v0.21.14}"
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) ASSET="trunk-x86_64-unknown-linux-gnu.tar.gz" ;;
  Darwin-arm64) ASSET="trunk-aarch64-apple-darwin.tar.gz" ;;
  Darwin-x86_64) ASSET="trunk-x86_64-apple-darwin.tar.gz" ;;
  MINGW*|MSYS*|CYGWIN*) ASSET="trunk-x86_64-pc-windows-msvc.zip" ;;
  *) echo "No Trunk build for $(uname -s) $(uname -m)"; exit 1 ;;
esac
DEST="${CARGO_HOME:-$HOME/.cargo}/bin"
mkdir -p "$DEST"
TMP="$(mktemp -d)"
curl -sSfL "https://github.com/trunk-rs/trunk/releases/download/${VERSION}/${ASSET}" -o "$TMP/$ASSET"
case "$ASSET" in
  *.zip)
    # Newer Windows runners have no unzip in Git Bash: fall back to Windows' own tar, then PowerShell.
    if command -v unzip >/dev/null 2>&1; then
      unzip -o -q "$TMP/$ASSET" -d "$DEST"
    elif [ -x /c/Windows/System32/tar.exe ]; then
      /c/Windows/System32/tar.exe -xf "$(cygpath -w "$TMP/$ASSET")" -C "$(cygpath -w "$DEST")"
    else
      powershell -NoProfile -Command "Expand-Archive -Force -LiteralPath '$(cygpath -w "$TMP/$ASSET")' -DestinationPath '$(cygpath -w "$DEST")'"
    fi ;;
  *) tar xzf "$TMP/$ASSET" -C "$DEST" ;;
esac
rm -rf "$TMP"
trunk --version
