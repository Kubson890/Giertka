#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

VERSION="$(awk -F '"' '/^version = / { print $2; exit }' Cargo.toml)"
ARCH="x86_64"
APPDIR="$ROOT_DIR/AppDir"
OUT_APPIMAGE="$ROOT_DIR/giertka-${VERSION}-${ARCH}.AppImage"

CARGO_FLAGS=(--release)
if [ "${OFFLINE:-1}" = "1" ]; then
    CARGO_FLAGS+=(--offline)
fi

echo "==> Budowanie giertka v${VERSION} (${ARCH}, release)..."
cargo build "${CARGO_FLAGS[@]}" --bin giertka
cargo build "${CARGO_FLAGS[@]}" --no-default-features --bin giertka-server

echo "==> Przygotowanie struktury AppDir..."
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" \
         "$APPDIR/usr/share/giertka/assets" \
         "$APPDIR/usr/share/applications" \
         "$APPDIR/usr/share/icons/hicolor/256x256/apps" \
         "$APPDIR/usr/share/icons/hicolor/scalable/apps"

cp "$ROOT_DIR/target/release/giertka" "$APPDIR/usr/bin/giertka"
cp "$ROOT_DIR/target/release/giertka-server" "$APPDIR/usr/bin/giertka-server"
chmod +x "$APPDIR/usr/bin/giertka" "$APPDIR/usr/bin/giertka-server"

# Kopiowanie domyślnych zasobów (bez prywatnego assets/settings.json twórcy)
cp -r "$ROOT_DIR/assets/." "$APPDIR/usr/share/giertka/assets/"
rm -f "$APPDIR/usr/share/giertka/assets/settings.json" \
      "$APPDIR/usr/share/giertka/assets/levels/Test.json"

cp "$ROOT_DIR/packaging/giertka.desktop" "$APPDIR/giertka.desktop"
cp "$ROOT_DIR/packaging/giertka.desktop" "$APPDIR/usr/share/applications/giertka.desktop"
cp "$ROOT_DIR/packaging/giertka.png" "$APPDIR/giertka.png"
cp "$ROOT_DIR/packaging/giertka.png" "$APPDIR/.DirIcon"
cp "$ROOT_DIR/packaging/giertka.png" "$APPDIR/usr/share/icons/hicolor/256x256/apps/giertka.png"
cp "$ROOT_DIR/packaging/giertka.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/giertka.svg"

cat > "$APPDIR/AppRun" << 'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
export APPDIR="$HERE"
exec "$HERE/usr/bin/giertka" "$@"
EOF
chmod +x "$APPDIR/AppRun"

TOOL=""
if command -v appimagetool >/dev/null 2>&1; then
    TOOL="appimagetool"
elif [ -x "$ROOT_DIR/tools/appimagetool-x86_64.AppImage" ]; then
    TOOL="$ROOT_DIR/tools/appimagetool-x86_64.AppImage"
fi

if [ -n "$TOOL" ]; then
    echo "==> Pakowanie ${OUT_APPIMAGE}..."
    ARCH="$ARCH" "$TOOL" "$APPDIR" "$OUT_APPIMAGE"
    chmod +x "$OUT_APPIMAGE"
    echo "==> Gotowe: $OUT_APPIMAGE ($(du -h "$OUT_APPIMAGE" | awk '{print $1}'))"
else
    echo ""
    echo "AppDir zostal przygotowany w: $APPDIR"
    echo "Nie znaleziono appimagetool w PATH ani w ./tools/appimagetool-x86_64.AppImage."
    echo "Aby dokończyć pakowanie do jednego pliku .AppImage, pobierz appimagetool i uruchom:"
    echo "  mkdir -p tools && curl -sSL -o tools/appimagetool-x86_64.AppImage https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage && chmod +x tools/appimagetool-x86_64.AppImage"
    echo "  ./build_appimage.sh"
fi
