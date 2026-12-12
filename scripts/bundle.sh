#!/usr/bin/env bash
# Builds EditAI in release mode and assembles a double-clickable EditAI.app
# (the app plus the editai-mcp helper Claude launches). Usage: ./scripts/bundle.sh [--install]
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release -p editai -p editai-core

APP="dist/EditAI.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/editai "$APP/Contents/MacOS/EditAI"
cp target/release/editai-mcp "$APP/Contents/MacOS/editai-mcp"

# icon.icns from the 1024px master (see scripts/make-icon.swift)
ICONSET="$(mktemp -d)/EditAI.iconset"
mkdir -p "$ICONSET"
MASTER=app/icons/icon-1024.png
for s in 16 32 128 256 512; do
  sips -z $s $s "$MASTER" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) "$MASTER" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/EditAI.icns"

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"

cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>EditAI</string>
  <key>CFBundleDisplayName</key><string>EditAI</string>
  <key>CFBundleIdentifier</key><string>dev.mdnlabs.editai</string>
  <key>CFBundleExecutable</key><string>EditAI</string>
  <key>CFBundleIconFile</key><string>EditAI</string>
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
  <key>NSDesktopFolderUsageDescription</key><string>EditAI reads the camera files you choose.</string>
  <key>NSDocumentsFolderUsageDescription</key><string>EditAI reads the videos you choose and saves your exports.</string>
  <key>NSDownloadsFolderUsageDescription</key><string>EditAI reads the videos you choose.</string>
  <key>NSMoviesFolderUsageDescription</key><string>EditAI saves your exported videos to Movies.</string>
</dict>
</plist>
PLIST
sed -i '' "s/__VERSION__/$VERSION/" "$APP/Contents/Info.plist"

# Stable designated requirement (bundle identifier only) so macOS keeps folder-access grants across rebuilds.
codesign --force --sign - --identifier dev.mdnlabs.editai.mcp "$APP/Contents/MacOS/editai-mcp"
codesign --force --sign - --identifier dev.mdnlabs.editai \
  --requirements '=designated => identifier "dev.mdnlabs.editai"' "$APP"
codesign -d -r- "$APP" 2>&1 | grep designated || true

if [ "${1:-}" = "--install" ]; then
  mkdir -p "$HOME/Applications"
  rm -rf "$HOME/Applications/EditAI.app"
  cp -R "$APP" "$HOME/Applications/EditAI.app"
  echo "Installed ~/Applications/EditAI.app"
fi
echo "Built $APP"
