# SPDX-License-Identifier: AGPL-3.0-or-later
# Sourced by the example's build scripts (needs $root, the repository): sets flutter_bin – and FLUTTER_ROOT, when it
# makes a shadow.
#
# A Flutter from the Nix store is read-only, and with macOS 27 as the deployment target Xcode builds for arm64 only,
# so Flutter thins its framework in place – which fails on a read-only file. Then build with a shadow SDK: links to
# the original, with a writable copy of the macOS engine artifacts (made once, under .local/tools/ beside the repo).
flutter_root="${FLUTTER_ROOT:-$(flutter --version --machine 2>/dev/null |
  python3 -I -c 'import json, sys; print(json.load(sys.stdin)["flutterRoot"])')}"
flutter_bin="$flutter_root/bin/flutter"
[ -x "$flutter_bin" ] || flutter_bin=flutter
if [ ! -w "$flutter_root/bin/cache/artifacts/engine" ]; then
  shadow="$root/../.local/tools/flutter-sdk-$(basename "$flutter_root")"
  shadow_dir() { # source, target, then the path to descend into; links everything else
    local src="$1" dst="$2" e n
    shift 2
    mkdir -p "$dst"
    for e in "$src"/* "$src"/.[!.]*; do
      [ -e "$e" ] || [ -L "$e" ] || continue
      n="$(basename "$e")"
      if [ $# -gt 0 ] && [ "$n" = "$1" ]; then
        shadow_dir "$e" "$dst/$n" "${@:2}"
      elif [ $# -eq 0 ] && [[ "$n" == darwin-x64* || "$n" == ios* ]]; then
        # A real copy: links into the store become files and folders, a framework's own (relative) links stay.
        cp -R "$e/" "$dst/$n"
        chmod -R u+w "$dst/$n"
        local more=1 l t
        while [ "$more" = 1 ]; do
          more=0
          while IFS= read -r -d '' l; do
            t="$(readlink "$l")"
            [[ "$t" == /* ]] || continue
            rm "$l"
            if [ -d "$t" ]; then cp -R "$t/" "$l"; else cp "$t" "$l"; fi
            chmod -R u+w "$l"
            more=1
          done < <(find "$dst/$n" -type l -print0)
        done
        chmod -R u+w "$dst/$n"
      else
        ln -s "$e" "$dst/$n"
      fi
    done
  }
  [ -d "$shadow" ] || shadow_dir "$flutter_root" "$shadow" bin cache artifacts engine
  # A shadow made before iOS was built here links the iOS artifacts: make them writable copies as well.
  engine="$shadow/bin/cache/artifacts/engine"
  for e in "$engine"/ios*; do
    [ -L "$e" ] || continue
    t="$(readlink "$e")"
    rm "$e"
    cp -RL "$t/" "$e"
    chmod -R u+w "$e"
  done
  export FLUTTER_ROOT="$shadow"
  flutter_bin="$shadow/bin/flutter"
fi

# Apple Silicon only: the iOS simulator's Flutter framework as arm64 alone (no x86_64). Flutter then leaves it as it is
# – its own thinning, in place, fails with Xcode 27's lipo – and the project excludes x86_64 for the simulator.
for f in "${FLUTTER_ROOT:-$flutter_root}"/bin/cache/artifacts/engine/ios*/Flutter.xcframework/ios-*simulator/Flutter.framework/Flutter; do
  [ -w "$f" ] || continue
  if lipo -info "$f" 2>/dev/null | grep -q "^Architectures in the fat file"; then
    lipo -thin arm64 "$f" -output "$f.arm64" && mv "$f.arm64" "$f"
  fi
done
