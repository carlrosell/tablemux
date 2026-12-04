#!/bin/sh
# Builds TableMux for Linux and packs it for sharing.
# Usage: ./package-linux.sh        (run from this folder, on the Linux machine it targets)
# Output: dist/TableMux-<version>-linux-<arch>.tar.gz, holding the app, its icon, a
# desktop entry and install.sh (which installs for the current user, no sudo).
# Needs: a C compiler, pkg-config and the OpenSSL headers (libssl-dev / openssl-devel).
set -eu

cd "$(dirname "$0")"
NAME=TableMux
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
case "$(uname -m)" in
  x86_64) ARCH=x86_64 ;;
  aarch64 | arm64) ARCH=arm64 ;;
  *) echo "Unsupported architecture: $(uname -m)" >&2; exit 1 ;;
esac
DIST=dist
DIR="$NAME-$VERSION-linux-$ARCH"
TAR="$DIST/$DIR.tar.gz"

echo "Building ${NAME} ${VERSION} for Linux ${ARCH}..."
cargo build --release --locked
BIN="${CARGO_TARGET_DIR:-target}/release/tablemux"

rm -rf "$DIST/$DIR" "$TAR"
mkdir -p "$DIST/$DIR"
install -m 755 "$BIN" "$DIST/$DIR/tablemux"
strip "$DIST/$DIR/tablemux" 2>/dev/null || true
install -m 644 assets/icon-512.png "$DIST/$DIR/tablemux.png"

cat > "$DIST/$DIR/tablemux.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=$NAME
GenericName=PostgreSQL client
Comment=Browse and query PostgreSQL databases
Exec=tablemux
Icon=tablemux
Terminal=false
Categories=Development;Database;
Keywords=postgres;postgresql;sql;database;
StartupWMClass=tablemux
DESKTOP

cat > "$DIST/$DIR/install.sh" <<'INSTALL'
#!/bin/sh
# Installs TableMux for you: the app in ~/.local/bin, plus its icon and menu entry.
# Run it again to update. ./install.sh --remove takes it all out again (your saved
# connections in ~/.config/TableMux stay).
set -eu
cd "$(dirname "$0")"
BIN_DIR="$HOME/.local/bin"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
ICON="$DATA/icons/hicolor/512x512/apps/tablemux.png"
ENTRY="$DATA/applications/tablemux.desktop"

if [ "${1:-}" = "--remove" ]; then
  rm -f "$BIN_DIR/tablemux" "$ICON" "$ENTRY"
  echo "TableMux removed."
  exit 0
fi

mkdir -p "$BIN_DIR" "$(dirname "$ICON")" "$(dirname "$ENTRY")"
# copy, then rename: replaces a running copy safely
install -m 755 tablemux "$BIN_DIR/.tablemux.new" && mv -f "$BIN_DIR/.tablemux.new" "$BIN_DIR/tablemux"
install -m 644 tablemux.png "$ICON"
sed "s|^Exec=.*|Exec=$BIN_DIR/tablemux|" tablemux.desktop > "$ENTRY"
command -v update-desktop-database >/dev/null && update-desktop-database "$DATA/applications" 2>/dev/null || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$DATA/icons/hicolor" 2>/dev/null || true
echo "TableMux is installed. Open it from your app menu, or run: $BIN_DIR/tablemux"
INSTALL
chmod 755 "$DIST/$DIR/install.sh"

tar -C "$DIST" -czf "$TAR" "$DIR"
rm -rf "$DIST/$DIR"
echo "Done: $TAR"
