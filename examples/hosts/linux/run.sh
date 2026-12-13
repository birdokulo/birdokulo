#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds the Linux host (host.c against the engine's shared library) and runs it once per surface: Xlib (kind 7) and
# XCB (kind 8) on X11, Wayland (kind 6). Without a display it starts its own: Xvfb, and weston with its headless
# backend. Drawing is done by whatever wgpu finds – on a machine without a GPU Mesa's lavapipe (Vulkan) or, with
# WGPU_BACKEND=gl, llvmpipe through EGL.
#   examples/hosts/linux/run.sh <archive.bmap> <out dir> [xlib] [xcb] [wayland]      (default: all three)
# Needs cc, pkg-config, wayland-scanner and the development files of libX11, libxcb and libwayland-client, the
# xdg-shell protocol (wayland-protocols), Xvfb and weston to start them, and cargo.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
archive="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
mkdir -p "$2"
out="$(cd "$2" && pwd)"
shift 2
kinds="${*:-xlib xcb wayland}"
cd "$root"

cargo build --release --locked -p birdokulo-map-ffi
protocols="$(pkg-config --variable=pkgdatadir wayland-protocols)"
wayland-scanner client-header "$protocols/stable/xdg-shell/xdg-shell.xml" "$out/xdg-shell-client-protocol.h"
wayland-scanner private-code "$protocols/stable/xdg-shell/xdg-shell.xml" "$out/xdg-shell-protocol.c"
# shellcheck disable=SC2046 # pkg-config prints several flags
cc -std=c99 -Wall -Wextra -Werror -O2 \
  -I crates/birdokulo-map-ffi/include -I examples/hosts/common -I "$out" \
  examples/hosts/linux/host.c examples/hosts/common/host.c "$out/xdg-shell-protocol.c" \
  $(pkg-config --cflags --libs x11 xcb wayland-client) \
  -L target/release -lbirdokulo_map_ffi -Wl,-rpath,"$root/target/release" \
  -o "$out/host"

pids=
cleanup() {
  for pid in $pids; do kill "$pid" 2>/dev/null || true; done
}
trap cleanup EXIT

case " $kinds " in *" xlib "* | *" xcb "*)
  if [ -z "${DISPLAY:-}" ]; then
    Xvfb :97 -screen 0 1024x768x24 -nolisten tcp >"$out/xvfb.log" 2>&1 &
    pids="$pids $!"
    export DISPLAY=:97
    i=0
    while [ $i -lt 50 ] && [ ! -e /tmp/.X11-unix/X97 ]; do sleep 0.1; i=$((i + 1)); done
  fi ;;
esac
case " $kinds " in *" wayland "*)
  if [ -z "${WAYLAND_DISPLAY:-}" ]; then
    if [ -z "${XDG_RUNTIME_DIR:-}" ]; then
      XDG_RUNTIME_DIR="$(mktemp -d)"
      export XDG_RUNTIME_DIR
    fi
    chmod 700 "$XDG_RUNTIME_DIR"
    # Option names differ between weston releases: the first that starts wins. The pixman renderer takes the
    # shared-memory buffers a software Vulkan or GL driver hands over.
    for options in "--backend=headless --renderer=pixman" "--backend=headless --use-pixman" \
      "--backend=headless-backend.so --use-pixman"; do
      rm -f "$XDG_RUNTIME_DIR/birdokulo-wl"
      # shellcheck disable=SC2086 # the options are words
      weston $options --socket=birdokulo-wl --idle-time=0 >"$out/weston.log" 2>&1 &
      pid=$!
      i=0
      while [ $i -lt 50 ] && [ ! -e "$XDG_RUNTIME_DIR/birdokulo-wl" ] && kill -0 "$pid" 2>/dev/null; do
        sleep 0.1
        i=$((i + 1))
      done
      if [ -e "$XDG_RUNTIME_DIR/birdokulo-wl" ]; then
        pids="$pids $pid"
        echo "weston $options"
        break
      fi
      kill "$pid" 2>/dev/null || true
    done
    export WAYLAND_DISPLAY=birdokulo-wl
  fi ;;
esac

status=0
for kind in $kinds; do
  echo "== Linux, $kind${WGPU_BACKEND:+ (WGPU_BACKEND=$WGPU_BACKEND)}"
  rc=0
  "$out/host" --kind "$kind" --out "$out/$kind.ppm" "$archive" || rc=$?
  # 77: presented, but nothing to read the frame back from (OpenGL on Wayland) – skipped, not failed.
  if [ "$rc" = 77 ]; then echo "::warning::$kind${WGPU_BACKEND:+ ($WGPU_BACKEND)}: frame not checked, skipped"
  elif [ "$rc" != 0 ]; then status=1; fi
done
exit $status
