#!/bin/sh
# Builds TableMux.app for Apple Silicon Macs and zips it for sharing.
# Usage: ./package-macos.sh        (run from this folder)
# Output: dist/TableMux.app and dist/TableMux-<version>-macos-arm64.zip
#
# Signing: uses the first "Developer ID Application" certificate in your keychain
# (override with SIGN_IDENTITY), then notarizes with Apple and staples the ticket so
# other Macs open the app without warnings. Notarization needs a notarytool keychain
# profile, created once with:
#   xcrun notarytool store-credentials tablemux --apple-id <email> --team-id <TEAMID>
# Override the profile name with NOTARY_PROFILE, or skip notarizing with NOTARIZE=0.
# Without a Developer ID certificate the app is signed ad hoc and not notarized.
set -eu

cd "$(dirname "$0")"
NAME=TableMux
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
TARGET=aarch64-apple-darwin
DIST=dist
APP="$DIST/$NAME.app"
ZIP="$DIST/$NAME-$VERSION-macos-arm64.zip"

echo "Building ${NAME} ${VERSION} for ${TARGET}..."
cargo build --release --target "$TARGET"

rm -rf "$APP" "$ZIP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "target/$TARGET/release/tablemux" "$APP/Contents/MacOS/$NAME"

# Icon: build every size macOS expects from the 1024 px render (see src/icon.rs).
ICONSET="$DIST/$NAME.iconset"
rm -rf "$ICONSET"
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -z $s $s assets/icon-1024.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z $d $d assets/icon-1024.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/$NAME.icns"
rm -rf "$ICONSET"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>app.tablemux</string>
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

IDENTITY=${SIGN_IDENTITY:-$(security find-identity -v -p codesigning \
  | sed -n 's/.*"\(Developer ID Application: .*\)"/\1/p' | head -n 1)}
NOTARY_PROFILE=${NOTARY_PROFILE:-tablemux}

if [ -z "$IDENTITY" ]; then
  # Ad-hoc signature: enough for the app to run, but other Macs will ask the user
  # to allow it once in System Settings → Privacy & Security.
  echo "No Developer ID certificate found; signing ad hoc."
  codesign --force --sign - "$APP"
  ditto -c -k --keepParent "$APP" "$ZIP"
else
  echo "Signing with: $IDENTITY"
  # Hardened runtime and a secure timestamp are required for notarization.
  codesign --force --options runtime --timestamp --sign "$IDENTITY" "$APP"
  codesign --verify --strict --verbose=2 "$APP"
  ditto -c -k --keepParent "$APP" "$ZIP"

  if [ "${NOTARIZE:-1}" = "1" ]; then
    echo "Notarizing with profile '$NOTARY_PROFILE' (usually 1–5 minutes)..."
    xcrun notarytool submit "$ZIP" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$APP"
    # Re-zip so the download carries the stapled ticket and works offline.
    rm -f "$ZIP"
    ditto -c -k --keepParent "$APP" "$ZIP"
    spctl --assess --type execute --verbose=2 "$APP"
  else
    echo "NOTARIZE=0: signed but not notarized."
  fi
fi
echo "Done: $APP"
echo "      $ZIP"
