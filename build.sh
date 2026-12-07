#!/bin/sh
# Construit dist/Dièse.app ; `./build.sh install` la copie aussi dans /Applications.
set -eu
cd "$(dirname "$0")"
cargo build --release
# « è » en forme décomposée (e + accent) : avec la forme composée, l'extension
# Coup d'œil plante au lancement (ViewBridge ne retrouve pas son Info.plist).
APP="dist/$(printf 'Die\314\200se.app')"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp macos/Diese.icns "$APP/Contents/Resources/"
cp target/release/diese "$APP/Contents/MacOS/diese"
cp macos/Info.plist "$APP/Contents/Info.plist"
# Extension Coup d'œil : signée en premier, avec son bac à sable.
APPEX="$APP/Contents/PlugIns/DieseQuickLook.appex"
mkdir -p "$APPEX/Contents/MacOS"
cp target/release/quicklook "$APPEX/Contents/MacOS/quicklook"
cp macos/QuickLook.plist "$APPEX/Contents/Info.plist"
codesign --force --sign - --entitlements macos/QuickLook.entitlements "$APPEX"
codesign --force --sign - "$APP"
echo "OK : $APP"
# La copie se fait ici : zsh recompose le « è » des noms qu'il développe.
if [ "${1:-}" = install ]; then
    DEST="/Applications/${APP#dist/}"
    rm -rf "$DEST"
    cp -R "$APP" "$DEST"
    echo "Installée : $DEST"
fi
