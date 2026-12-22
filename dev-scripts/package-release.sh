#!/usr/bin/env bash
# Packs one release download.
#
#   dev-scripts/package-release.sh <Windows-x64|macOS-arm64|macOS-x64|Linux-x64> <vX.Y.Z> <folder with the exes> <output folder>
#
# Only the files named here go in. Never replace the lists with a wildcard over
# the repo or a play folder: those hold games, saves and settings.
#
# The updater in the launcher only accepts these files. Add a new one to `expected`
# in src/launcher/updater.rs one release before you ship it: launchers without it
# refuse the download, and their players have to update by hand.
set -euo pipefail

target=$1 version=$2 bins=$3 out=$4
cd "$(dirname "$0")/.."
mkdir -p "$out"
out=$(cd "$out" && pwd)
name="SpiceLauncher-$version-$target"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root="$work/$name"
mkdir -p "$root"

DYLIBS="libgcc_s.1.dylib libsqlite3.dylib libstdc++.6.0.9.dylib libxml2.2.dylib libz.1.2.3.dylib
  COPYING.libgcc COPYING.libsqlite3 COPYING.libstdcxx COPYING.libxml2 COPYING.libz README.md"
FONTS="Inter.ttf
  LiberationMono-Bold.ttf LiberationMono-BoldItalic.ttf LiberationMono-Italic.ttf LiberationMono-Regular.ttf
  LiberationSans-Bold.ttf LiberationSans-BoldItalic.ttf LiberationSans-Italic.ttf LiberationSans-Regular.ttf
  LiberationSerif-Bold.ttf LiberationSerif-BoldItalic.ttf LiberationSerif-Italic.ttf LiberationSerif-Regular.ttf
  NotoSansJP-Bold.otf NotoSansJP-Regular.otf
  LICENSE.inter LICENSE.liberation LICENSE.noto README.md"

# What the emulator needs to run.
runtime() {
  mkdir -p "$1/touchHLE_dylibs" "$1/touchHLE_fonts"
  for f in $DYLIBS; do cp "touchHLE_dylibs/$f" "$1/touchHLE_dylibs/"; done
  for f in $FONTS; do cp "touchHLE_fonts/$f" "$1/touchHLE_fonts/"; done
  cp touchHLE_default_options.txt "$1/"
}

# Instructions and licences.
papers() {
  # Each download carries only its own system's steps.
  case "$target" in
    Windows-*) cp docs/install/windows.txt "$1/INSTALL.txt" ;;
    macOS-*) cp docs/install/macos.txt "$1/INSTALL.txt" ;;
    *) cp docs/install/linux.txt "$1/INSTALL.txt" ;;
  esac
  mkdir -p "$1/licenses"
  cp LICENSE "$1/licenses/MPL-2.0.txt"
  cp dev-scripts/gpl-3.0.txt "$1/licenses/GPL-3.0.txt"
  # The emulator knows every library built into it.
  local exe="$bins/touchHLE"; [ -f "$exe.exe" ] && exe="$exe.exe"
  "$exe" --copyright > "$1/licenses/THIRD_PARTY.txt" 2>&1
  grep -q "sdl2" "$1/licenses/THIRD_PARTY.txt"
  "$(command -v python3 || command -v python)" dev-scripts/crate-licenses.py "$1/licenses/Rust-libraries.txt"
  cp vendor/dynarmic/LICENSE.txt "$1/licenses/dynarmic.txt"
  cp vendor/openal-soft/COPYING "$1/licenses/openal-soft-LGPL.txt"
  cp vendor/openal-soft/BSD-3Clause "$1/licenses/openal-soft-BSD.txt"
  cp vendor/SDL/LICENSE.txt "$1/licenses/SDL2.txt"
  cp vendor/boost/LICENSE_1_0.txt "$1/licenses/Boost.txt"
}

case "$target" in
  Windows-x64)
    cp "$bins/touchHLE-launcher.exe" "$bins/touchHLE.exe" "$root/"
    runtime "$root"
    papers "$root"
    # The C++ runtime must be built in (crt-static), so a fresh Windows
    # doesn't need Microsoft's installer.
    if grep -qaiE "(msvcp140|vcruntime140)[_0-9a-z]*\.dll" "$root/touchHLE.exe" "$root/touchHLE-launcher.exe"; then
      echo "The exes need the Visual C++ runtime DLLs" >&2
      exit 1
    fi
    (cd "$work" && 7z a -tzip -mx=9 -bso0 "$out/$name.zip" "$name")
    ;;
  macOS-*)
    app="$root/Spice Launcher.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    cp "$bins/touchHLE-launcher" "$bins/touchHLE" "$app/Contents/MacOS/"
    runtime "$app/Contents/Resources"
    cp res/icons/spice-launcher.icns "$app/Contents/Resources/"
    short=${version#v}
    plist="$app/Contents/Info.plist"
    plutil -create xml1 "$plist"
    set_key() { plutil -insert "$1" "$2" "$3" "$plist"; }
    set_key CFBundleName -string "Spice Launcher"
    set_key CFBundleDisplayName -string "Spice Launcher"
    set_key CFBundleIdentifier -string "io.github.mo0n2k.spicelauncher"
    set_key CFBundleExecutable -string touchHLE-launcher
    set_key CFBundleIconFile -string spice-launcher
    set_key CFBundlePackageType -string APPL
    set_key CFBundleShortVersionString -string "${short%%-*}"
    set_key CFBundleVersion -string "${short%%-*}"
    set_key LSMinimumSystemVersion -string "${MACOSX_DEPLOYMENT_TARGET:-11.0}"
    set_key NSHighResolutionCapable -bool true
    set_key LSApplicationCategoryType -string public.app-category.games
    set_key NSLocalNetworkUsageDescription -string "Used to find and join multiplayer games on your network."
    # Invite links (src/launcher/links.rs). The launcher ignores them until
    # the player turns them on.
    set_key CFBundleURLTypes -xml "<array><dict><key>CFBundleURLName</key><string>Rust iOS invite</string><key>CFBundleTypeRole</key><string>Viewer</string><key>CFBundleURLSchemes</key><array><string>rust-ios</string></array></dict></array>"
    # Ad-hoc signature: no certificate, but Apple Silicon needs one to run.
    codesign --force --sign - "$app/Contents/MacOS/touchHLE"
    codesign --force --sign - "$app"
    papers "$root"
    (cd "$work" && ditto -c -k --keepParent "$name" "$out/$name.zip")
    ;;
  Linux-x64)
    install -m755 "$bins/touchHLE-launcher" "$bins/touchHLE" "$root/"
    strip "$root/touchHLE-launcher" "$root/touchHLE"
    runtime "$root"
    papers "$root"
    cp res/linux/spice-launcher.desktop res/icons/spice-launcher.png "$root/"
    tar -C "$work" --owner=0 --group=0 -czf "$out/$name.tar.gz" "$name"
    ;;
  *) echo "Unknown target $target" >&2; exit 1 ;;
esac
ls -l "$out"
