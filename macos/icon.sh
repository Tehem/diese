#!/bin/sh
# Régénère macos/Diese.icns à partir de icon.swift.
set -eu
cd "$(dirname "$0")"
TMP=$(mktemp -d)
SET="$TMP/Diese.iconset"
mkdir "$SET"
swift icon.swift "$TMP/icon.png"
for s in 16 32 128 256 512; do
    sips -z $s $s "$TMP/icon.png" --out "$SET/icon_${s}x${s}.png" >/dev/null
    sips -z $((s * 2)) $((s * 2)) "$TMP/icon.png" --out "$SET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$SET" -o Diese.icns
cp "$TMP/icon.png" icon.png
rm -rf "$TMP"
