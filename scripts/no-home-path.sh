#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# No home directory in what a Mac builds for others. Compilers write the paths of source files into a program, linkers
# where a library was built, and the home directory of a Mac of our own names a person. For the jobs of binaries.yml and
# map-native.yml that run on macOS; the directory itself is never printed.
#   scripts/no-home-path.sh env              for the steps that follow (GITHUB_ENV): the crates and the build lie outside
#                                            the home directory, the checkout gets another name – not with CFLAGS, which
#                                            some libraries write into the program; the log hides the directory
#   scripts/no-home-path.sh check <path>...  fails if a file still names it or the account – before packing: compression
#                                            hides them
#   scripts/no-home-path.sh clean            removes the build's folder: a Mac of our own keeps what a job leaves
set -eu
case "${1:-}" in
  env)
    echo "::add-mask::$HOME"
    outside=$(mktemp -d /private/tmp/birdokulo-build.XXXXXX)
    {
      echo "OUTSIDE=$outside"
      echo "CARGO_HOME=$outside/cargo"
      echo "CARGO_TARGET_DIR=$outside/target"
      echo "RUSTFLAGS=${RUSTFLAGS:-} --remap-path-prefix=$HOME=/home"
    } >> "$GITHUB_ENV"
    ;;
  check)
    shift
    [ $# -gt 0 ] || { echo "nothing to check" >&2; exit 2; }
    for path in "$@"; do
      [ -e "$path" ] || { echo "::error::$path does not exist"; exit 1; }
    done
    refuse() { # what is looked for, then grep's options and pattern, before the paths
      what=$1; shift
      # grep: 0 found, 1 not found, more is an error of its own.
      status=0
      left=$(LC_ALL=C grep -rla "$@") || status=$?
      if [ "$status" = 0 ]; then
        echo "::error::these name the $what: $(echo "$left" | tr '\n' ' ')"
        exit 1
      fi
      [ "$status" = 1 ] || { echo "::error::could not read all of them"; exit 1; }
    }
    refuse "home directory" -F -e "$HOME" "$@"
    # The account by itself, as a word; GitHub's is called `runner`, which says nothing and is in many programs.
    account=$(id -un)
    [ "$account" = runner ] || refuse account -wF -e "$account" "$@"
    ;;
  clean)
    case "${OUTSIDE:-}" in
      /private/tmp/birdokulo-build.*) rm -rf "$OUTSIDE" ;;
    esac
    ;;
  *)
    echo "usage: $0 env | check <path>... | clean" >&2
    exit 2
    ;;
esac
