#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Runs the example (an x86_64 debug APK built with BIRDOKULO_DEMO_CHECK, see map-hosts.yml) on an Android emulator
# without a window, as examples/hosts/android/run-emulator.sh does for the host program: boots an AVD with SwiftShader,
# installs the APK, copies the tile archive into the app's files (run-as: the APK is debuggable), starts the app and
# waits for its check in the log ("birdokulo-demo: drawn PASS" – tiles drawn into the SurfaceProducer's surface, no
# copy), takes a screenshot and checks the middle of the screen (check-image.py). Then it sends the app to the
# background, asks it to trim its memory (the producer lets its surface go), brings it back and waits for
# "resumed PASS" – the map drawn again into a new surface – and a second screenshot.
#   packages/flutter/example/scripts/run-android-emulator.sh <app.apk> <archive.bmap> <out dir>
# The APK must name the archive as files/<its file name> (--dart-define=BIRDOKULO_ARCHIVE=/data/user/0/<app>/files/…).
# BIRDOKULO_ANDROID_IMAGE: the system image (default system-images;android-34;google_apis;x86_64).
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
check="$here/../../../../examples/hosts/check-image.py"
apk="$1"
archive="$2"
mkdir -p "$3"
out="$(cd "$3" && pwd)"
app=org.birdokulo.birdokulo_map_demo
image="${BIRDOKULO_ANDROID_IMAGE:-system-images;android-34;google_apis;x86_64}"
sdk="$ANDROID_HOME"
sdkmanager="$sdk/cmdline-tools/latest/bin/sdkmanager"
avdmanager="$sdk/cmdline-tools/latest/bin/avdmanager"
adb="$sdk/platform-tools/adb"
export ANDROID_AVD_HOME="${ANDROID_AVD_HOME:-$HOME/.android/avd}"
mkdir -p "$ANDROID_AVD_HOME"

yes | "$sdkmanager" --licenses >/dev/null 2>&1 || true
"$sdkmanager" --install emulator platform-tools "$image" >/dev/null
echo no | "$avdmanager" create avd --force -n birdokulo-flutter -k "$image"
"$sdk/emulator/emulator" -avd birdokulo-flutter -no-window -no-audio -no-boot-anim -no-snapshot \
  -gpu swiftshader_indirect >"$out/emulator.log" 2>&1 &
emulator=$!
cleanup() {
  "$adb" emu kill >/dev/null 2>&1 || true
  sleep 2
  kill "$emulator" 2>/dev/null || true
}
trap cleanup EXIT
i=0
until "$adb" get-state >/dev/null 2>&1; do
  kill -0 "$emulator" 2>/dev/null || { echo "the emulator exited:"; cat "$out/emulator.log"; exit 1; }
  i=$((i + 1))
  [ $i -lt 150 ] || { echo "no device after 300 s:"; tail -40 "$out/emulator.log"; exit 1; }
  sleep 2
done
i=0
until [ "$("$adb" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ]; do
  i=$((i + 1))
  [ $i -lt 300 ] || { echo "the emulator did not boot"; exit 1; }
  sleep 2
done
"$adb" shell input keyevent 82 >/dev/null 2>&1 || true # unlock the screen
"$adb" shell getprop ro.build.version.release
"$adb" install -r "$apk"
name="$(basename "$archive")"
"$adb" push "$archive" "/data/local/tmp/$name" >/dev/null
"$adb" shell run-as "$app" mkdir -p files
"$adb" shell run-as "$app" cp "/data/local/tmp/$name" "files/$name"
"$adb" logcat -c

# Waits up to $2 seconds for "birdokulo-demo: $1 PASS|FAIL" in the log; fails unless PASS.
wait_check() {
  i=0
  while [ $i -lt "$2" ] && ! "$adb" logcat -d -s flutter:I | grep -qE "birdokulo-demo: $1 (PASS|FAIL)"; do
    sleep 1
    i=$((i + 1))
  done
  "$adb" logcat -d -s flutter:I >"$out/flutter.log"
  grep -E "birdokulo-demo|stats:" "$out/flutter.log" || true
  if ! grep -qE "birdokulo-demo: $1 PASS" "$out/flutter.log"; then
    "$adb" logcat -d '*:E' >"$out/errors.log" || true
    echo "FAIL: the app did not report '$1 PASS'"
    exit 1
  fi
}

# The middle of the screen: the map only (the search field is at the top, the stats line at the bottom).
screen_check() {
  sleep 1
  "$adb" exec-out screencap -p >"$out/$1.png"
  size="$("$adb" shell wm size | tr -d '\r' | sed -n 's/.*: \([0-9]*\)x\([0-9]*\).*/\1 \2/p' | tail -1)"
  w="${size% *}"
  h="${size#* }"
  python3 "$check" "$out/$1.png" --region $((w / 4)) $((h / 4)) $((w / 2)) $((h / 2))
}

"$adb" shell am start -W -n "$app/.MainActivity"
wait_check drawn 240
screen_check screen

# Background, memory trimmed, foreground again: the producer's surface goes and comes.
"$adb" shell input keyevent KEYCODE_HOME
sleep 3
"$adb" shell am send-trim-memory "$app" COMPLETE 2>/dev/null \
  || "$adb" shell am send-trim-memory "$app" RUNNING_CRITICAL || true
sleep 2
"$adb" shell am start -W -n "$app/.MainActivity"
wait_check resumed 120
screen_check resumed
if ! grep -q "birdokulo-demo: resumed PASS.*surfaces given again: [1-9]" "$out/flutter.log"; then
  echo "note: the producer kept its surface in the background (no new one was given)"
fi
