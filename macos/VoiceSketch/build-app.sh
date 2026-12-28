#!/bin/sh
# Native Swift application and Rust helper. No interpreter is bundled or required.
set -eu
cd "$(dirname "$0")"
if [ "$#" -eq 0 ]; then
    build="$PWD/build"
    target="$PWD/native/target"
    mkdir -p "$build"
elif [ "$#" -eq 2 ] && [ "$1" = --install-stage ] && [ -d "$2" ] && [ ! -L "$2" ]; then
    # install.sh owns this private directory and removes it on exit. Keep
    # the compiler output here, separate from reusable developer builds.
    build=$2
    target="$build/target"
else
    echo 'Usage: build-app.sh [--install-stage directory]' >&2
    exit 1
fi
output="$build/Grapho.app"
stage=$(mktemp -d "$build/.build.XXXXXXXX")
app="$stage/Grapho.app"
res="$app/Contents/Resources"
cleanup() {
    if [ -d "$stage/previous.app" ] && [ ! -e "$output" ]; then
        mv "$stage/previous.app" "$output" || return
    fi
    rm -rf "$stage"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

if [ -e "$output" ] || [ -L "$output" ]; then
    [ ! -L "$output" ] && [ "$(plutil -extract CFBundleIdentifier raw -o - "$output/Contents/Info.plist")" = com.kalanpeace.VoiceSketch ] || {
        echo "Refusing to replace an unrelated bundle at $output" >&2
        exit 1
    }
fi

mkdir -p "$app/Contents/MacOS" "$res"
cp Info.plist "$app/Contents/"
# Name the commit, so that tools/release.py can refuse a ZIP of other code.
commit=$(git rev-parse HEAD 2>/dev/null) || commit=unknown
[ -z "$(git status --porcelain 2>/dev/null)" ] || commit="$commit-changed"
plutil -insert GraphoCommit -string "$commit" "$app/Contents/Info.plist"
# Keep private checkout and Cargo paths out of diagnostics in a release.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build$(printf '\037')--remap-path-prefix=$(cd ../.. && pwd)=/src/grapho"
cargo build --locked --release --manifest-path native/Cargo.toml --target-dir "$target"
for tool in voice-sketch-mac voice-sketch-worker; do
    cp "$target/release/$tool" "$res/$tool"
    codesign --force --sign - --timestamp=none "$res/$tool"
done
for exe in "$res/voice-sketch-mac" "$res/voice-sketch-worker"; do
    if otool -L "$exe" | grep -Eq '/opt/|/usr/local/'; then
        echo "Release helpers must use system frameworks only." >&2
        exit 1
    fi
done
swift tools/icon.swift "$build/Grapho.icns"
cp "$build/Grapho.icns" "$res/"
swiftc -O -whole-module-optimization -swift-version 5 -module-name VoiceSketch -target "$(uname -m)-apple-macosx26.0" \
    ./*.swift -o "$app/Contents/MacOS/VoiceSketch"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict "$app"
if [ -d "$output" ]; then mv "$output" "$stage/previous.app"; fi
mv "$app" "$output"
printf 'Built %s\n' "$output"
