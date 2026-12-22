#!/usr/bin/env bash
# Build the shareable zip next to this folder: fast-ios-device-test-<version>.zip,
# without git history, caches, build output or Finder metadata. It ships the prebuilt program
# bin/fast-ios-device-test (build it first: ./install.sh --link; release.sh builds the universal one).
# -y keeps bin/'s launcher links as links instead of nine copies of the program.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NAME="$(basename "$HERE")"
VERSION="$(sed -n 's/^  "version": "\([^"]*\)",*$/\1/p' "$HERE/.claude-plugin/plugin.json" | head -1)"
OUT="$(dirname "$HERE")/$NAME-$VERSION.zip"

[[ -x "$HERE/bin/fast-ios-device-test" ]] || { echo "error: bin/fast-ios-device-test is missing; build it first"; exit 1; }
rm -f "$OUT"
(cd "$(dirname "$HERE")" && zip -rqy "$OUT" "$NAME" \
    -x '*.DS_Store' -x '*__pycache__*' -x "$NAME/.git/*" -x "$NAME/.superpowers/*" -x "$NAME/build/*" -x "$NAME/native/target/*")
echo "$OUT ($(du -h "$OUT" | cut -f1))"
