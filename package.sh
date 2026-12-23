#!/bin/bash
# Wrap a built binary as an app bundle:  package.sh <maistat.app> <binary>
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
APP="$1"; BIN="$2"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/maistat"
cp "$ROOT/assets/maistat.icns" "$APP/Contents/Resources/maistat.icns"
cat > "$APP/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>com.maistat.app</string>
  <key>CFBundleName</key><string>maistat</string>
  <key>CFBundleExecutable</key><string>maistat</string>
  <key>CFBundleIconFile</key><string>maistat</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PL
codesign --force --sign - "$APP" 2>/dev/null
