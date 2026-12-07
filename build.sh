#!/bin/sh
# Construit dist/Dièse.app
set -eu
cd "$(dirname "$0")"
cargo build --release
APP=dist/Dièse.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp macos/Diese.icns "$APP/Contents/Resources/"
cp target/release/diese "$APP/Contents/MacOS/diese"
cp macos/Info.plist "$APP/Contents/Info.plist"
codesign --force --sign - "$APP"
echo "OK : $APP"
