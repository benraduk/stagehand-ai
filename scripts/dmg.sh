#!/usr/bin/env bash
# Builds EditAI and packs it into dist/EditAI_<version>.dmg with a drag-to-
# Applications layout. Usage: ./scripts/dmg.sh
set -euo pipefail
cd "$(dirname "$0")/.."

./scripts/bundle.sh

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
VOL="EditAI"
OUT="dist/EditAI_${VERSION}.dmg"
RW="dist/.EditAI-rw.dmg"
STAGE="$(mktemp -d)/$VOL"
mkdir -p "$STAGE"
cp -R dist/EditAI.app "$STAGE/"
ln -s /Applications "$STAGE/Applications"

rm -f "$OUT" "$RW"
hdiutil create -quiet -volname "$VOL" -srcfolder "$STAGE" -fs HFS+ -format UDRW -ov "$RW"

# Best effort: icon view with the app on the left and Applications on the right.
MNT="/Volumes/$VOL"
hdiutil detach -quiet "$MNT" 2>/dev/null || true
hdiutil attach -quiet -readwrite -noverify -noautoopen "$RW" >/dev/null
osascript <<OSA >/dev/null 2>&1 || echo "note: could not style the disk image window (Finder automation unavailable); it still works"
tell application "Finder"
  tell disk "$VOL"
    open
    set current view of container window to icon view
    set toolbar visible of container window to false
    set statusbar visible of container window to false
    set the bounds of container window to {200, 140, 760, 460}
    set opts to the icon view options of container window
    set arrangement of opts to not arranged
    set icon size of opts to 112
    set position of item "EditAI.app" of container window to {150, 160}
    set position of item "Applications" of container window to {410, 160}
    close
    open
    update without registering applications
    delay 1
    close
  end tell
end tell
OSA
sync
hdiutil detach -quiet "$MNT" || hdiutil detach -force -quiet "$MNT"
hdiutil convert -quiet "$RW" -format UDZO -imagekey zlib-level=9 -o "$OUT"
rm -f "$RW"
# the repo keeps the current installer at its root, always named EditAI_<version>.dmg
rm -f EditAI_*.dmg ClipCraft.dmg EditAI.dmg
cp "$OUT" "EditAI_${VERSION}.dmg"
# keep the README's download link pointing at the current file
sed -i '' -E "s#raw/main/EditAI_[0-9.]+\.dmg#raw/main/EditAI_${VERSION}.dmg#g; s#EditAI_[0-9.]+\.dmg#EditAI_${VERSION}.dmg#g" README.md 2>/dev/null || true
echo "Built $OUT ($(du -h "$OUT" | cut -f1)) and copied it to ./EditAI_${VERSION}.dmg"
