#!/bin/sh
# Test the signed app and both helpers. No microphone, system clipboard or screen capture.
set -eu
umask 077
cd "$(dirname "$0")"
app="$PWD/build/Grapho.app"
if [ "$#" -gt 0 ]; then app=$(cd "$1" && pwd); fi
bin="$app/Contents/MacOS/VoiceSketch"
res="$app/Contents/Resources"
cli="$res/voice-sketch-mac"
codesign --verify --deep --strict "$app"
for script in build-app.sh install.sh package.sh test.sh test-partner.sh test-circles.sh; do sh -n "$script"; done
zsh -n ./checks.sh
for tool in "$bin" "$cli" "$res/voice-sketch-worker"; do
    file "$tool" | grep -q 'Mach-O'
    if otool -L "$tool" | grep -qi python; then exit 1; fi
done
test -z "$(find "$app" \( -name '*.py*' -o -name 'python*' -o -name '*.so' \) -print)"
swiftc -swift-version 5 -module-name VoiceSketch -typecheck -warnings-as-errors ./*.swift
manifest=$PWD/native/Cargo.toml
cargo fmt --manifest-path "$manifest" --check
cargo clippy --manifest-path "$manifest" --release --locked --all-targets -- -D warnings
cargo test --manifest-path "$manifest" --release --locked
cd ../..
mkdir -p work
tmp=$(mktemp -d "$PWD/work/native-qa.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
export LOCAL_VOICE_DATA_DIR="$tmp/data" XDG_RUNTIME_DIR="$tmp/run"
mkdir -m 700 "$tmp/run" "$tmp/data" "$tmp/render"
mkdir -m 700 "$tmp/ideas" "$tmp/history"
# Keep the nested canvas.sock below the macOS Unix domain path limit.
circles=$(mktemp -d /tmp/grapho-check.XXXXXXXX)
trap 'rm -rf "$tmp" "$circles"' EXIT
GRAPHO_CHECK_APP="$app" GRAPHO_CHECK_ROOT="$circles" ./macos/VoiceSketch/test-circles.sh --local >/dev/null

# Finder uses Library/Caches. Homebrew forwards a custom XDG runtime
# under HOMEBREW_XDG_RUNTIME_DIR. Both checks must run before networking.
sh -n cmd/brew-grapho-install
if [ "$(uname -m)" = arm64 ]; then
    for runtime in "$tmp/brew-run" "$tmp/brew-home/Library/Caches"; do
        mkdir -p "$runtime/local-voice"
        printf '{"pid":%d}\n' "$$" > "$runtime/local-voice/board.json"
        if HOME="$tmp/brew-home" XDG_RUNTIME_DIR= HOMEBREW_XDG_RUNTIME_DIR="$tmp/brew-run" \
            PATH=/usr/bin:/bin ./cmd/brew-grapho-install >"$tmp/guard.log" 2>&1; then
            echo 'The private installer ignored a running board.' >&2
            exit 1
        fi
        grep -q 'Finish or close your board' "$tmp/guard.log"
        mv "$runtime/local-voice/board.json" "$runtime/closed.json"
    done
    echo 'Verified the private tap stops for both open-board locations.'
fi

# A prior debug crash must not open the window-restore prompt in a headless run.
LOCAL_VOICE_DATA_DIR="$tmp/ideas" PATH= "$bin" --render-test "$tmp/render" --test-suggestions -ApplePersistenceIgnoreState YES
test ! -e "$tmp/run/local-voice/canvas.sock"
# History checks end by killing their own app. The open board must still be saved.
status=0
LOCAL_VOICE_DATA_DIR="$tmp/history" PATH= "$bin" --render-test "$tmp/render" --test-history -ApplePersistenceIgnoreState YES || status=$?
test "$status" -eq 137
saved=0
for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
    saved=$(LOCAL_VOICE_DATA_DIR="$tmp/history" PATH= "$cli" sketches list --json | jq '[.. | objects | select(has("id"))] | length')
    if [ "$saved" -eq 6 ]; then break; fi
    sleep 0.25
done
test "$saved" -eq 6
LOCAL_VOICE_DATA_DIR="$tmp/history" PATH= "$cli" sketches latest --notation | grep -q ' P move '
test -z "$(find "$tmp/history/sketches" -maxdepth 1 \( -name '.draft-*' -o -name '.recovery-*' \) -print)"
PATH= "$bin" --render-test "$tmp/render" -ApplePersistenceIgnoreState YES
PATH= "$bin" --bench "$tmp/bench.json" --with-pan -ApplePersistenceIgnoreState YES
PATH= "$cli" sketches list --json > "$tmp/list.json"
PATH= "$cli" sketches latest --at 0 > "$tmp/at.json"
PATH= "$cli" sketches latest --notation > "$tmp/notation"
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | PATH= "$cli" mcp > "$tmp/mcp.json"
/usr/bin/say -v Samantha -o "$tmp/test.aiff" 'Draw a blue arrow to the box on the right.'
PATH= "$bin" --transcribe "$tmp/test.aiff" > "$tmp/spoken.json"
VOICE_SKETCH_TEST_ROOT="$tmp" cargo test --manifest-path "$manifest" --release --locked --test installed -- --ignored
printf 'Verified the Mac app, native tools, synthetic speech and 19,597 drawing samples.\n'
