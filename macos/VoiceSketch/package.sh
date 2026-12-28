#!/bin/sh
# Build a user-level release from an already tested app. No deployment credentials.
set -eu
cd "$(dirname "$0")"
app="$PWD/build/Grapho.app"
# If a later step fails, an old ZIP must not pass for the new one.
rm -f build/Grapho-macOS-arm64.zip
[ "$(uname -m)" = arm64 ] || { echo 'Package on Apple silicon.' >&2; exit 1; }
codesign --verify --deep --strict "$app"
version=$(plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist")
[ "$("$app/Contents/Resources/voice-sketch-mac" --version)" = "Grapho $version (Mac Swift + Rust)" ] || { echo "Bundle and CLI versions disagree." >&2; exit 1; }
for exe in "$app/Contents/MacOS/VoiceSketch" "$app/Contents/Resources/voice-sketch-mac" "$app/Contents/Resources/voice-sketch-worker"; do
    [ "$(lipo -archs "$exe")" = arm64 ]
    codesign --verify --strict "$exe"
    if otool -L "$exe" | tail -n +2 | grep -Ev '^[[:space:]]+/(System/Library/|usr/lib/)'; then
        echo "Non-system library in $exe" >&2; exit 1
    fi
    # Follow.swift searches this one standard executable directory at runtime.
    # Continue checking other strings, including all linked paths and build roots.
    if strings "$exe" | LC_ALL=C awk -v tool="$(basename "$exe")" '
        tool == "VoiceSketch" && $0 == "/opt/homebrew/bin" { next }
        /\/Users\/|\/private\/var\/folders\/|\/opt\/homebrew\// { found=1 }
        END { exit !found }'; then
        echo "Local build path in $exe" >&2; exit 1
    fi
done
if find "$app" \( -name '*.py*' -o -name '*.so' -o -name '*.dylib' \) -print | grep -q .; then
    echo 'Unexpected runtime payload.' >&2; exit 1
fi
tmp=$(mktemp -d "$PWD/build/.package.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
name=Grapho-macOS-arm64
dir="$tmp/$name"
mkdir "$dir"
# Gather notices from Cargo's locked dependencies for the actual target.
# This step is for the release builder. Installation has no build tools.
cp ../../LICENSE "$dir/LICENSE"
cargo metadata --locked --offline --format-version 1 --filter-platform aarch64-apple-darwin \
    --manifest-path native/Cargo.toml > "$tmp/meta.json"
jq -r '.packages | sort_by(.name,.version)[] | select(.source != null) |
    [.name,.version,.license,.manifest_path] | @tsv' "$tmp/meta.json" > "$tmp/licenses.tsv"
test -s "$tmp/licenses.tsv"
(
    printf 'Grapho for macOS\n\nThird-party Rust components\n'
    while IFS="$(printf '\t')" read -r name version license manifest; do
        printf '\n%s %s (%s)  https://crates.io/crates/%s/%s\n' "$name" "$version" "$license" "$name" "$version"
        crate=$(dirname "$manifest")
        found=0
        for file in "$crate"/LICENSE* "$crate"/COPYING* "$crate"/COPYRIGHT* "$crate"/NOTICE*; do
            if [ -f "$file" ]; then
                printf '\n%s\n' "$(basename "$file")"
                cat "$file"
                found=1
            fi
        done
        if [ "$found" != 1 ]; then echo "Missing license for $name." >&2; exit 1; fi
    done < "$tmp/licenses.tsv"
) > "$dir/THIRD-PARTY.txt"
ditto "$app" "$dir/Grapho.app"
cp install.sh "$dir/Install Grapho.command"
chmod 755 "$dir/Install Grapho.command"
ditto -c -k --norsrc --keepParent "$dir" "$tmp/$name.zip"
mkdir "$tmp/extracted"
ditto -xk "$tmp/$name.zip" "$tmp/extracted"
# Exercise the exact unzipped installer, including spaces, twice.
export HOME="$tmp/clean profile" XDG_RUNTIME_DIR="$tmp/run"
mkdir "$HOME" "$XDG_RUNTIME_DIR"
for attempt in 1 2; do "$tmp/extracted/$name/Install Grapho.command" --no-launch; done
diff -qr "$app" "$HOME/Applications/Grapho.app"
# Exercise the installed symlinks as a real agent would, outside the app bundle.
for alias in grapho voice-sketch; do
    printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' |
        "$HOME/.local/bin/$alias" mcp > "$tmp/tools.json"
    jq -e '([.result.tools[].name] | sort) == ["add_sketch","check_sketch","draw_ink","open_sketch","point_sketch"]' "$tmp/tools.json" > /dev/null
done
"$HOME/.local/bin/voice-sketch" --version
mv "$tmp/$name.zip" "build/$name.zip"
shasum -a 256 "build/$name.zip"
