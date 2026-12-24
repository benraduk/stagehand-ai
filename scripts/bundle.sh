#!/usr/bin/env bash
# Builds Stagehand in release mode and assembles a double-clickable Stagehand.app
# (the app plus the stagehand-mcp helper Claude launches). Usage: ./scripts/bundle.sh [--install]
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release -p stagehand -p stagehand-core

APP="dist/Stagehand.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/stagehand "$APP/Contents/MacOS/Stagehand"
cp target/release/stagehand-mcp "$APP/Contents/MacOS/stagehand-mcp"

# Licences and notices travel with every copy of the app
mkdir -p "$APP/Contents/Resources/licenses/third_party"
cp LICENSE NOTICE THIRD-PARTY-NOTICES.md "$APP/Contents/Resources/licenses/"
cp -R third_party/. "$APP/Contents/Resources/licenses/third_party/"

# icon.icns from the 1024px master (see scripts/make-icon.swift)
ICONSET="$(mktemp -d)/Stagehand.iconset"
mkdir -p "$ICONSET"
MASTER=app/icons/icon-1024.png
for s in 16 32 128 256 512; do
  sips -z $s $s "$MASTER" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) "$MASTER" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Stagehand.icns"

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"

cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Stagehand</string>
  <key>CFBundleDisplayName</key><string>Stagehand</string>
  <key>CFBundleIdentifier</key><string>app.stagehand.mac</string>
  <key>CFBundleExecutable</key><string>Stagehand</string>
  <key>CFBundleIconFile</key><string>Stagehand</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>__VERSION__</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleDocumentTypes</key>
  <array><dict>
    <key>CFBundleTypeName</key><string>Video</string>
    <key>CFBundleTypeRole</key><string>Viewer</string>
    <key>LSItemContentTypes</key><array><string>public.mpeg-4</string><string>com.apple.quicktime-movie</string></array>
  </dict></array>
  <key>NSDesktopFolderUsageDescription</key><string>Stagehand reads the camera files you choose.</string>
  <key>NSDocumentsFolderUsageDescription</key><string>Stagehand reads the videos you choose and saves your exports.</string>
  <key>NSDownloadsFolderUsageDescription</key><string>Stagehand reads the videos you choose.</string>
  <key>NSMoviesFolderUsageDescription</key><string>Stagehand saves your exported videos to Movies.</string>
</dict>
</plist>
PLIST
sed -i '' "s/__VERSION__/$VERSION/" "$APP/Contents/Info.plist"

# Stable designated requirement (bundle identifier only) so macOS keeps folder-access grants across rebuilds.
codesign --force --sign - --identifier app.stagehand.mac.mcp "$APP/Contents/MacOS/stagehand-mcp"
codesign --force --sign - --identifier app.stagehand.mac \
  --requirements '=designated => identifier "app.stagehand.mac"' "$APP"
codesign -d -r- "$APP" 2>&1 | grep designated || true

if [ "${1:-}" = "--install" ]; then
  mkdir -p "$HOME/Applications"
  rm -rf "$HOME/Applications/Stagehand.app"
  cp -R "$APP" "$HOME/Applications/Stagehand.app"
  echo "Installed ~/Applications/Stagehand.app"
fi
echo "Built $APP"
