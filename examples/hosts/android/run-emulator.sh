#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Runs the Android host (build-apk.sh) on an emulator without a window: installs the system image and the emulator
# with sdkmanager if they are missing, creates and boots an AVD, installs and starts the APK, waits for PASS or FAIL
# in the log (tag birdokulo-host), takes a screenshot with screencap and checks it (check-image.py), fetches the frame
# the app read back, and stops the emulator. On a Linux CI runner the emulator needs KVM (map.yml enables it).
#   examples/hosts/android/run-emulator.sh <host.apk> <out dir>
# BIRDOKULO_ANDROID_IMAGE: the system image (default system-images;android-34;google_apis;x86_64).
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
apk="$1"
mkdir -p "$2"
out="$(cd "$2" && pwd)"
image="${BIRDOKULO_ANDROID_IMAGE:-system-images;android-34;google_apis;x86_64}"
sdk="$ANDROID_HOME"
sdkmanager="$sdk/cmdline-tools/latest/bin/sdkmanager"
avdmanager="$sdk/cmdline-tools/latest/bin/avdmanager"
adb="$sdk/platform-tools/adb"
# One place for the AVD: newer command line tools may write it where the emulator does not look.
export ANDROID_AVD_HOME="${ANDROID_AVD_HOME:-$HOME/.android/avd}"
mkdir -p "$ANDROID_AVD_HOME"

yes | "$sdkmanager" --licenses >/dev/null 2>&1 || true
"$sdkmanager" --install emulator platform-tools "$image" >/dev/null
echo no | "$avdmanager" create avd --force -n birdokulo-host -k "$image"
"$sdk/emulator/emulator" -list-avds | grep -qx birdokulo-host || { echo "the AVD is missing in $ANDROID_AVD_HOME"; exit 1; }
# swiftshader: the GPU on the CPU, in the host's emulator process.
"$sdk/emulator/emulator" -avd birdokulo-host -no-window -no-audio -no-boot-anim -no-snapshot \
  -gpu swiftshader_indirect >"$out/emulator.log" 2>&1 &
emulator=$!
cleanup() {
  "$adb" emu kill >/dev/null 2>&1 || true
  sleep 2
  kill "$emulator" 2>/dev/null || true
}
trap cleanup EXIT
# Wait for the device, but not past the emulator's end – it may exit at once (its log says why).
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
"$adb" logcat -c
"$adb" shell am start -W -n org.birdokulo.host/android.app.NativeActivity
i=0
while [ $i -lt 120 ] && ! "$adb" logcat -d -s birdokulo-host:I | grep -qE ' (PASS|FAIL)'; do
  sleep 1
  i=$((i + 1))
done
"$adb" logcat -d -s birdokulo-host:I | tee "$out/host.log"
"$adb" logcat -d '*:E' >"$out/errors.log" || true
if ! grep -q ' PASS' "$out/host.log"; then
  echo "FAIL: the app did not report PASS"
  exit 1
fi
sleep 1
"$adb" exec-out screencap -p >"$out/screen.png"
"$adb" exec-out run-as org.birdokulo.host cat files/frame.ppm >"$out/frame.ppm" || true
python3 "$here/../check-image.py" "$out/screen.png"
