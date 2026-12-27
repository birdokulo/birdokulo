#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# No home directory in what a Mac builds for others. Compilers write the paths of source files into a program, linkers
# where a library was built, and the home directory of a Mac of our own names a person. For the jobs of binaries.yml and
# map-native.yml that run on macOS; the directory itself is never printed.
#   scripts/no-home-path.sh env              for the steps that follow (GITHUB_ENV): source paths get another name, the
#                                            build a folder outside the home directory; the log hides the directory
#   scripts/no-home-path.sh check <path>...  fails if a file still names it – before packing: compression hides it
#   scripts/no-home-path.sh clean            removes the build's folder: a Mac of our own keeps what a job leaves
set -eu
case "${1:-}" in
  env)
    echo "::add-mask::$HOME"
    {
      echo "RUSTFLAGS=${RUSTFLAGS:-} --remap-path-prefix=$HOME=/home"
      echo "CFLAGS=${CFLAGS:-} -ffile-prefix-map=$HOME=/home"
      echo "CXXFLAGS=${CXXFLAGS:-} -ffile-prefix-map=$HOME=/home"
      echo "CARGO_TARGET_DIR=$(mktemp -d /private/tmp/birdokulo-build.XXXXXX)"
    } >> "$GITHUB_ENV"
    ;;
  check)
    shift
    [ $# -gt 0 ] || { echo "nothing to check" >&2; exit 2; }
    for path in "$@"; do
      [ -e "$path" ] || { echo "::error::$path does not exist"; exit 1; }
    done
    # grep: 0 found, 1 not found, more is an error of its own.
    status=0
    left=$(LC_ALL=C grep -rlaF -e "$HOME/" "$@") || status=$?
    if [ "$status" = 0 ]; then
      echo "::error::these name the home directory: $(echo "$left" | tr '\n' ' ')"
      exit 1
    fi
    [ "$status" = 1 ] || { echo "::error::could not read all of them"; exit 1; }
    ;;
  clean)
    case "${CARGO_TARGET_DIR:-}" in
      /private/tmp/birdokulo-build.*) rm -rf "$CARGO_TARGET_DIR" ;;
    esac
    ;;
  *)
    echo "usage: $0 env | check <path>... | clean" >&2
    exit 2
    ;;
esac
