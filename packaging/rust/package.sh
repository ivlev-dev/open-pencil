#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

APP_VERSION="${APP_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' crates/open-pencil-app/Cargo.toml | head -n 1)}"
OUT_DIR="${OUT_DIR:-$ROOT/target/package}"
BIN_DIR="${BIN_DIR:-$ROOT/target/release}"
DESKTOP_BIN="$BIN_DIR/open-pencil-desktop"
CLI_BIN="$BIN_DIR/open-pencil"
ICON_DIR="${ICON_DIR:-$ROOT/desktop/icons}"
TEMPLATES="$ROOT/packaging/rust"

fail() {
  printf '%s\n' "$*" >&2
  exit 1
}

require_file() {
  [ -e "$1" ] || fail "missing $1; build the release binaries and run bun run generate:icons --target desktop first"
}

stage_licenses() {
  mkdir -p "$1"
  cp "$ROOT/LICENSE" "$1/LICENSE"
  cp -R "$ROOT/LICENSES" "$1/LICENSES"
}

package_linux() {
  require_file "$ICON_DIR/128x128.png"
  require_file "$ICON_DIR/128x128@2x.png"
  local arch
  arch="$(dpkg --print-architecture 2>/dev/null || uname -m)"
  case "$arch" in
    x86_64) arch=amd64 ;;
    aarch64) arch=arm64 ;;
  esac
  local name="open-pencil-${APP_VERSION}-linux-${arch}"
  local stage="$OUT_DIR/linux/$name"
  rm -rf "$stage"
  mkdir -p "$stage/bin" "$stage/share/applications" "$stage/share/metainfo" \
    "$stage/share/icons/hicolor/128x128/apps" "$stage/share/icons/hicolor/256x256/apps"
  install -m 0755 "$DESKTOP_BIN" "$stage/bin/open-pencil-desktop"
  install -m 0755 "$CLI_BIN" "$stage/bin/open-pencil"
  install -m 0644 "$TEMPLATES/linux/open-pencil.desktop" "$stage/share/applications/open-pencil.desktop"
  sed -e "s/__VERSION__/${APP_VERSION}/g" -e "s/__DATE__/$(date -u +%F)/g" \
    "$TEMPLATES/linux/net.dannote.open-pencil.metainfo.xml" \
    > "$stage/share/metainfo/net.dannote.open-pencil.metainfo.xml"
  install -m 0644 "$ICON_DIR/128x128.png" "$stage/share/icons/hicolor/128x128/apps/open-pencil.png"
  install -m 0644 "$ICON_DIR/128x128@2x.png" "$stage/share/icons/hicolor/256x256/apps/open-pencil.png"
  stage_licenses "$stage/share/doc/open-pencil"
  mkdir -p "$OUT_DIR/linux"
  tar -C "$OUT_DIR/linux" -czf "$OUT_DIR/$name.tar.gz" "$name"
  if command -v dpkg-deb >/dev/null 2>&1; then
    local deb="$OUT_DIR/deb/open-pencil_${APP_VERSION}_${arch}"
    rm -rf "$deb"
    mkdir -p "$deb/DEBIAN" "$deb/usr/bin" "$deb/usr/share/applications" "$deb/usr/share/metainfo" \
      "$deb/usr/share/icons/hicolor/128x128/apps" "$deb/usr/share/icons/hicolor/256x256/apps" \
      "$deb/usr/share/doc/open-pencil"
    install -m 0755 "$DESKTOP_BIN" "$deb/usr/bin/open-pencil-desktop"
    install -m 0755 "$CLI_BIN" "$deb/usr/bin/open-pencil"
    install -m 0644 "$TEMPLATES/linux/open-pencil.desktop" "$deb/usr/share/applications/open-pencil.desktop"
    cp "$stage/share/metainfo/net.dannote.open-pencil.metainfo.xml" "$deb/usr/share/metainfo/"
    install -m 0644 "$ICON_DIR/128x128.png" "$deb/usr/share/icons/hicolor/128x128/apps/open-pencil.png"
    install -m 0644 "$ICON_DIR/128x128@2x.png" "$deb/usr/share/icons/hicolor/256x256/apps/open-pencil.png"
    stage_licenses "$deb/usr/share/doc/open-pencil"
    sed -e "s/__VERSION__/${APP_VERSION}/g" -e "s/__ARCH__/${arch}/g" \
      "$TEMPLATES/linux/control.in" > "$deb/DEBIAN/control"
    chmod 0644 "$deb/DEBIAN/control"
    dpkg-deb --build --root-owner-group "$deb" "$OUT_DIR/open-pencil_${APP_VERSION}_${arch}.deb"
  else
    printf '%s\n' "dpkg-deb not found; skipped .deb" >&2
  fi
}

package_macos() {
  require_file "$ICON_DIR/icon.icns"
  local app="$OUT_DIR/macos/OpenPencil.app"
  rm -rf "$OUT_DIR/macos"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  install -m 0755 "$DESKTOP_BIN" "$app/Contents/MacOS/open-pencil-desktop"
  install -m 0755 "$CLI_BIN" "$app/Contents/MacOS/open-pencil"
  install -m 0644 "$ICON_DIR/icon.icns" "$app/Contents/Resources/icon.icns"
  sed "s/__VERSION__/${APP_VERSION}/g" "$TEMPLATES/macos/Info.plist" > "$app/Contents/Info.plist"
  stage_licenses "$app/Contents/Resources"
  local arch
  arch="$(uname -m)"
  local archive="$OUT_DIR/open-pencil-${APP_VERSION}-macos-${arch}"
  if command -v ditto >/dev/null 2>&1; then
    ditto -c -k --keepParent "$app" "$archive.zip"
  elif command -v zip >/dev/null 2>&1; then
    (cd "$OUT_DIR/macos" && zip -qry "$archive.zip" OpenPencil.app)
  else
    fail "ditto or zip is required to archive OpenPencil.app"
  fi
  if command -v hdiutil >/dev/null 2>&1; then
    hdiutil create -volname "OpenPencil" -srcfolder "$app" -ov -format UDZO \
      "$OUT_DIR/open-pencil-${APP_VERSION}-macos-${arch}.dmg" >/dev/null
  fi
}

case "${1:-$(uname -s | tr '[:upper:]' '[:lower:]')}" in
  linux|linux*) package_linux ;;
  macos|darwin*) package_macos ;;
  windows|mingw*|msys*|cygwin*)
    fail "use packaging/rust/windows/package.ps1 and open-pencil.nsi for Windows"
    ;;
  *)
    printf '%s\n' "usage: packaging/rust/package.sh [linux|macos]" >&2
    exit 2
    ;;
esac
