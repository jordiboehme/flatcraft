#!/bin/bash
# Builds FlatCraft.app and its disk image (DMG) on a Mac.
#
# usage:
#   macos-app.sh all [out dir]           fetch the handwriting model, build
#                                        both architectures, merge them,
#                                        then make the app and the DMG
#                                        (default out dir: target/macos)
#   macos-app.sh universal <arm> <x86> <out>
#                                        merge two built binaries with lipo
#   macos-app.sh app <binary> <out dir>  make <out dir>/FlatCraft.app around a
#                                        built binary and sign it; the
#                                        handwriting model goes in, so
#                                        handwriting-model.sh must have run
#                                        (app only checks the file)
#   macos-app.sh dmg <app> <dmg file>    make the disk image (the app and a
#                                        link to Applications) and sign it
#   macos-app.sh sign <path>...          codesign with retries
#   macos-app.sh version                 print the workspace version
#
# The release workflow (.github/workflows/release.yml) calls the steps one by
# one, because it signs and notarizes the binaries in between. `all` is the
# same chain for a local build.
#
# Environment:
#   CODESIGN_IDENTITY  the signing identity; "-" (the default) signs ad hoc,
#                      which needs no certificate and no network
#   CODESIGN_KEYCHAIN  optional keychain that holds the identity
#   THIRD_PARTY_LICENSES
#                      THIRD-PARTY-LICENSES.txt, the full licence texts of
#                      the crates (cargo-about, see assets/licenses/about.toml).
#                      The release sets it; without it a local app has only
#                      the short list THIRD-PARTY.txt
#
# It works in the repository root, so relative paths are taken from there.
set -euo pipefail

cd "$(dirname "$0")/../.."

APP_NAME=FlatCraft
APP_ID=io.github.jordiboehme.flatcraft
BIN_NAME=flatcraft
# The oldest macOS FlatCraft runs on. The same value goes into the build
# (MACOSX_DEPLOYMENT_TARGET), Info.plist (LSMinimumSystemVersion) and the
# Homebrew cask (11.0 is Homebrew's own floor, so the cask needs no minimum).
MIN_MACOS=11.0
ICONS=assets/branding/icon/export
# Fetched by handwriting-model.sh.
MODEL=target/handwriting/ductus-base-1.fchw

identity=${CODESIGN_IDENTITY:--}

die() {
  echo "macos-app: $*" >&2
  exit 1
}

version() {
  local v
  v=$(sed -n '/^\[workspace\.package\]/,/^\[/ s/^version *= *"\(.*\)"/\1/p' Cargo.toml)
  [ -n "$v" ] || die "no version in the [workspace.package] table of Cargo.toml"
  echo "$v"
}

# Apple's timestamp service sometimes fails ("A timestamp was expected but
# was not found"), so every codesign call gets a few tries.
sign() {
  local args=(--force --options runtime --sign "$identity")
  if [ "$identity" = "-" ]; then
    # An ad-hoc signature cannot carry a secure timestamp.
    args+=(--timestamp=none)
  else
    args+=(--timestamp)
  fi
  if [ -n "${CODESIGN_KEYCHAIN:-}" ]; then
    args+=(--keychain "$CODESIGN_KEYCHAIN")
  fi
  local path try
  for path in "$@"; do
    for try in 1 2 3 4 5; do
      if codesign "${args[@]}" "$path"; then
        break
      fi
      [ "$try" -lt 5 ] || die "codesign failed 5 times for $path"
      echo "macos-app: codesign failed (try $try), trying again in $((try * 10)) s" >&2
      sleep $((try * 10))
    done
    codesign --verify --strict --verbose=2 "$path"
  done
}

universal() {
  local arm=$1 x86=$2 out=$3
  mkdir -p "$(dirname "$out")"
  lipo -create "$arm" "$x86" -output "$out"
  # One architecture per call: newer lipo takes no list here.
  lipo "$out" -verify_arch arm64
  lipo "$out" -verify_arch x86_64
  lipo -info "$out"
}

app() {
  local bin=$1 out=$2
  [ -x "$bin" ] || die "$bin is not an executable"
  # --check: the release signs here, so nothing is downloaded any more.
  bash .github/scripts/handwriting-model.sh --check
  local v app contents
  # A bundle version is numbers and dots only, so a pre-release such as
  # 0.2.0-rc.1 goes in as 0.2.0.
  v=$(version)
  v=${v%%-*}
  app="$out/$APP_NAME.app"
  contents="$app/Contents"
  rm -rf "$app"
  mkdir -p "$contents/MacOS" "$contents/Resources/licenses" "$contents/Resources/handwriting"
  cp "$bin" "$contents/MacOS/$BIN_NAME"
  # Before signing: the signature seals it with the rest of the app.
  cp "$MODEL" "$contents/Resources/handwriting/"
  cp "$ICONS/$APP_ID.icns" "$contents/Resources/$APP_ID.icns"
  # The same licence files as the Windows and Linux archives.
  cp LICENSE "$contents/Resources/licenses/LICENSE"
  cp assets/licenses/THIRD-PARTY.txt "$contents/Resources/licenses/THIRD-PARTY.txt"
  if [ -n "${THIRD_PARTY_LICENSES:-}" ]; then
    cp "$THIRD_PARTY_LICENSES" "$contents/Resources/licenses/THIRD-PARTY-LICENSES.txt"
  else
    echo "macos-app: THIRD_PARTY_LICENSES is not set, so the app has no full licence texts (fine for a local build)" >&2
  fi
  cp assets/fonts/OFL.txt "$contents/Resources/licenses/OFL.txt"
  cp assets/icons/LICENSE "$contents/Resources/licenses/LUCIDE-LICENSE"

  # No CFBundleDocumentTypes: FlatCraft does not open a file it is handed
  # (no path argument, no open-file event), so a double-clicked .flatcraft
  # file would start the app and then be dropped.
  # CFBundleIconFile names the file with its .icns: the app id has dots, so
  # without it Finder reads ".flatcraft" as the extension, finds no icon and
  # shows the blank one (the Dock still shows the icon the app sets itself).
  cat >"$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>$APP_NAME</string>
  <key>CFBundleExecutable</key>
  <string>$BIN_NAME</string>
  <key>CFBundleIconFile</key>
  <string>$APP_ID.icns</string>
  <key>CFBundleIdentifier</key>
  <string>$APP_ID</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>$APP_NAME</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$v</string>
  <key>CFBundleVersion</key>
  <string>$v</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.graphics-design</string>
  <key>LSMinimumSystemVersion</key>
  <string>$MIN_MACOS</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSHumanReadableCopyright</key>
  <string>FlatCraft is free software under the MPL-2.0.</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
PLIST
  plutil -lint "$contents/Info.plist"
  printf 'APPL????' >"$contents/PkgInfo"

  sign "$app"
  echo "macos-app: made $app ($v, signed with ${identity})"
}

dmg() {
  local app=$1 out=$2
  [ -d "$app" ] || die "$app is not a folder"
  local stage
  stage=$(mktemp -d)
  cp -R "$app" "$stage/"
  ln -s /Applications "$stage/Applications"
  mkdir -p "$(dirname "$out")"
  rm -f "$out"
  # hdiutil guesses the volume size from -srcfolder and can guess too small
  # ("No space left on device"), so give it the size: the app plus a quarter
  # plus 16 MB for the file system.
  local size_mb
  size_mb=$(du -sm "$stage" | cut -f1)
  size_mb=$((size_mb + size_mb / 4 + 16))
  # hdiutil sometimes fails with "Resource busy" on a busy machine.
  local try
  for try in 1 2 3 4 5; do
    if hdiutil create -volname "$APP_NAME" -srcfolder "$stage" -size "${size_mb}m" -fs HFS+ -ov -format UDZO "$out"; then
      break
    fi
    [ "$try" -lt 5 ] || die "hdiutil failed 5 times"
    echo "macos-app: hdiutil failed (try $try), trying again in $((try * 5)) s" >&2
    sleep $((try * 5))
  done
  rm -rf "$stage"
  # A disk image takes a Developer ID signature, not an ad-hoc one.
  if [ "$identity" != "-" ]; then
    sign "$out"
  fi
  echo "macos-app: made $out"
}

all() {
  local out=${1:-target/macos} arch
  # First, so a wrong or missing model stops before the long build.
  bash .github/scripts/handwriting-model.sh
  for arch in aarch64 x86_64; do
    MACOSX_DEPLOYMENT_TARGET=$MIN_MACOS \
      cargo build --release --locked -p flatcraft --target "$arch-apple-darwin"
  done
  universal "target/aarch64-apple-darwin/release/$BIN_NAME" \
    "target/x86_64-apple-darwin/release/$BIN_NAME" "$out/universal/$BIN_NAME"
  app "$out/universal/$BIN_NAME" "$out"
  dmg "$out/$APP_NAME.app" "$out/$APP_NAME-macos-universal.dmg"
}

cmd=${1:-}
[ -n "$cmd" ] || die "usage: macos-app.sh all|universal|app|dmg|sign|version (see the top of the file)"
shift
case "$cmd" in
  all) all "$@" ;;
  universal) [ $# -eq 3 ] || die "usage: universal <arm> <x86> <out>"; universal "$@" ;;
  app) [ $# -eq 2 ] || die "usage: app <binary> <out dir>"; app "$@" ;;
  dmg) [ $# -eq 2 ] || die "usage: dmg <app> <dmg file>"; dmg "$@" ;;
  sign) [ $# -ge 1 ] || die "usage: sign <path>..."; sign "$@" ;;
  version) version ;;
  *) die "unknown command $cmd" ;;
esac
