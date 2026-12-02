#!/bin/sh
# Builds Tablecraft.app for Apple Silicon Macs and zips it for sharing.
# Usage: ./package-macos.sh        (run from this folder)
# Output: dist/Tablecraft.app and dist/Tablecraft-<version>-macos-arm64.zip
set -eu

cd "$(dirname "$0")"
NAME=Tablecraft
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
TARGET=aarch64-apple-darwin
DIST=dist
APP="$DIST/$NAME.app"
ZIP="$DIST/$NAME-$VERSION-macos-arm64.zip"

echo "Building ${NAME} ${VERSION} for ${TARGET}..."
cargo build --release --target "$TARGET"

rm -rf "$APP" "$ZIP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "target/$TARGET/release/tablecraft" "$APP/Contents/MacOS/$NAME"

# Icon: render it, then build every size macOS expects.
ICONSET="$DIST/$NAME.iconset"
rm -rf "$ICONSET"
mkdir -p "$ICONSET"
"$APP/Contents/MacOS/$NAME" --export-icon "$DIST/icon-1024.png"
for s in 16 32 128 256 512; do
  sips -z $s $s "$DIST/icon-1024.png" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z $d $d "$DIST/icon-1024.png" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/$NAME.icns"
rm -rf "$ICONSET" "$DIST/icon-1024.png"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>app.tablecraft</string>
  <key>CFBundleExecutable</key><string>$NAME</string>
  <key>CFBundleIconFile</key><string>$NAME</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# Ad-hoc signature (no Apple developer account): enough for the app to run, but a
# friend's Mac will still ask them to allow it once (see the release notes).
codesign --force --deep --sign - "$APP"

ditto -c -k --keepParent "$APP" "$ZIP"
echo "Done: $APP"
echo "      $ZIP"
