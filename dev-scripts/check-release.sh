#!/usr/bin/env bash
# Unpacks a finished download into an empty folder and checks it: the files it
# must have, none it must not have, and that both programs start.
#
#   dev-scripts/check-release.sh <target> <vX.Y.Z> <folder with the download>
set -euo pipefail
target=$1 version=$2 dist=$3
name="SpiceLauncher-$version-$target"
dir=$(mktemp -d)
case "$target" in
  Linux-x64) tar xzf "$dist/$name.tar.gz" -C "$dir" ;;
  macOS-*) ditto -x -k "$dist/$name.zip" "$dir" ;;
  *) 7z x -bso0 -o"$dir" "$dist/$name.zip" ;;
esac
root="$dir/$name" bin="$dir/$name" res="$dir/$name" ext=""
case "$target" in
  macOS-*) bin="$root/Spice Launcher.app/Contents/MacOS"; res="$root/Spice Launcher.app/Contents/Resources" ;;
  Windows-*) ext=.exe ;;
esac

for f in "$bin/touchHLE-launcher$ext" "$bin/touchHLE$ext" "$res/touchHLE_dylibs/libstdc++.6.0.9.dylib" \
  "$res/touchHLE_fonts/LiberationSans-Regular.ttf" "$res/touchHLE_default_options.txt" \
  "$root/INSTALL.txt" "$root/licenses/MPL-2.0.txt" "$root/licenses/THIRD_PARTY.txt"; do
  test -s "$f" || { echo "Missing: $f"; exit 1; }
done

bad=$(cd "$dir" && find . \( -iname '*.ipa' -o -iname '*.plist' ! -name Info.plist -o -iname '*sandbox*' \
  -o -iname '*server_assets*' -o -iname '*backup*' -o -iname '*settings*' -o -iname '*profile*' \
  -o -iname '*token*' -o -iname '*.log' -o -iname 'touchHLE_apps' -o -iname 'levels.json' \) -print)
if [ -n "$bad" ]; then echo "Must not ship: $bad"; exit 1; fi
(cd "$dir" && find . -type f | sort)

# The emulator starts and prints its help and version.
cd "$dir"
"$bin/touchHLE$ext" --help > help.txt 2>&1 || true
grep -qi "touchHLE" help.txt || { cat help.txt; exit 1; }
head -5 help.txt

# The game uses the folder the launcher gives it: when the Mac app used its own,
# progress was lost.
mkdir "$dir/data"
data="$dir/data"; [ "$ext" = .exe ] && data=$(cygpath -m "$data")
TOUCHHLE_DATA_DIR="$data" "$bin/touchHLE$ext" --help > data.txt 2>&1 || true
grep -q "Base path for touchHLE files: .*data" data.txt || { cat data.txt; exit 1; }
test -s "$dir/data/touchHLE_log.txt" || { echo "The game ignored its data folder"; exit 1; }

# The updater asks a new launcher for its version before installing it.
test "v$("$bin/touchHLE-launcher$ext" --version | tr -d '\r')" = "$version"
# And a release must not listen to the updater's test address.
if grep -qa TOUCHHLE_UPDATE_BASE "$bin/touchHLE-launcher$ext"; then echo "Built with updater-test"; exit 1; fi

# The launcher opens and draws its first frame.
export TOUCHHLE_LAUNCHER_DUMP="$dir/first.bmp"
[ "$ext" = .exe ] && TOUCHHLE_LAUNCHER_DUMP=$(cygpath -w "$dir/first.bmp")
run=("$bin/touchHLE-launcher$ext")
[ "$target" = Linux-x64 ] && run=(xvfb-run -a "$bin/touchHLE-launcher")
"${run[@]}" > launcher.txt 2>&1 & pid=$!
for _ in $(seq 30); do [ -s first.bmp ] && break; sleep 1; done
alive=0; kill -0 $pid 2>/dev/null && alive=1
kill $pid 2>/dev/null || true
if [ ! -s first.bmp ] || [ $alive = 0 ]; then echo "The launcher did not start:"; cat launcher.txt; exit 1; fi
echo "OK: $name"

if [ "$target" = Linux-x64 ]; then
  echo "Needs from the system:"; objdump -p "$bin/touchHLE" | grep NEEDED
fi
