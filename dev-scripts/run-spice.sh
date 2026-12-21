#!/bin/bash
# Run the game headlessly (Linux, Xvfb + Mesa) and print the interesting tail of the log.
# Usage: dev-scripts/run-spice.sh /path/to/spice.ipa [logfile]   (env: T=timeout secs, L=lines)
# The IPA is NOT in this repo (copyrighted). Get it from the project files.
IPA=${1:?path to IPA}; LOG=${2:-/tmp/spice-run.log}
cd "$(dirname "$0")/.."
SDL_AUDIODRIVER=dummy timeout ${T:-60} xvfb-run -a -s "-screen 0 1280x1024x24" ./target/release/touchHLE "$IPA" > "$LOG" 2>&1
echo "exit $? (124 = timed out, which is normal after a panic dialog)"
grep -v "unhandled \|substituting fake\|__cxa_atexit\|^$\|XIO\|after .* requests" "$LOG" | sed -n '/CPU emulation begins/,$p' | tail -${L:-30}
