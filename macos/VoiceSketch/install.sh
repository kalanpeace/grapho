#!/bin/sh
# The release archive and source build both install through this file.
set -eu
umask 077
cd "$(dirname "$0")"
apps="$HOME/Applications"
bin="$HOME/.local/bin"
dest="$apps/Grapho.app"
legacy="$apps/Voice Sketch.app"
helper=Contents/Resources/voice-sketch-mac
launcher="$dest/$helper"
die() { printf '%s\n' "$1" >&2; exit 1; }
present() { [ -e "$1" ] || [ -L "$1" ]; }
ours() {
    [ -d "$1" ] && [ ! -L "$1" ] &&
        [ "$(plutil -extract CFBundleIdentifier raw -o - "$1/Contents/Info.plist" 2>/dev/null)" = com.kalanpeace.VoiceSketch ] &&
        [ -x "$1/Contents/MacOS/VoiceSketch" ] && [ -x "$1/$helper" ] &&
        [ -x "$1/Contents/Resources/voice-sketch-worker" ] &&
        codesign --verify --deep --strict "$1"
}
preflight() {
    for app in "$dest" "$legacy"; do
        if present "$app"; then
            ours "$app" || die "Refusing to replace an unrelated or damaged app at $app"
        fi
    done
    for name in grapho voice-sketch; do
        path="$bin/$name"
        if present "$path"; then
            [ -L "$path" ] || die "Refusing to replace an unrelated command at $path"
            case $(readlink "$path") in
                "$launcher"|"$legacy/$helper") ;;
                *) die "Refusing to replace an unrelated command at $path" ;;
            esac
        fi
    done
    marker="${XDG_RUNTIME_DIR:-$HOME/Library/Caches}/local-voice/board.json"
    if [ -f "$marker" ]; then
        pid=$(plutil -extract pid raw -o - "$marker" 2>/dev/null || true)
        case "$pid" in
            ''|*[!0-9]*) ;;
            *) if kill -0 "$pid" 2>/dev/null; then die "Finish or close the open board, then retry."; fi ;;
        esac
    fi
}
preflight
package=false
case "$0" in
    *.command)
        package=true
        src="$PWD/Grapho.app"
        [ "$(uname -m)" = arm64 ] || die 'This download needs an Apple silicon Mac.'
        [ "$(sw_vers -productVersion | cut -d. -f1)" -ge 26 ] || die 'Grapho needs macOS 26 or later.'
        ;;
    *)
        case "${1:-}" in
            "") src= ;;
            --skip-build) src="$PWD/build/Grapho.app" ;;
            *) die 'Usage: install.sh [--skip-build]' ;;
        esac
        ;;
esac
if [ -n "$src" ]; then
    ours "$src" || die "Cannot verify Grapho. Rebuild or download the complete archive again."
fi
mkdir -p "$apps" "$bin"
stage=$(mktemp -d "$apps/.grapho.XXXXXXXX")
links=
done_install=false
cleanup() {
    if ! $done_install; then
        # Each rename stays on its original filesystem, including rollback.
        if [ -n "$links" ] && [ -e "$stage/moving" ]; then
            for name in grapho voice-sketch; do
                if [ ! -L "$links/$name" ] && [ -L "$bin/$name" ] && [ "$(readlink "$bin/$name")" = "$launcher" ]; then
                    mv "$bin/$name" "$links/$name" || return
                fi
                if [ -L "$links/old-$name" ]; then mv "$links/old-$name" "$bin/$name" || return; fi
            done
        fi
        if [ -e "$stage/moving" ] && [ ! -d "$stage/Grapho.app" ] && [ -d "$dest" ]; then
            mv "$dest" "$stage/Grapho.app" || return
        fi
        if [ -d "$stage/previous.app" ]; then mv "$stage/previous.app" "$dest" || return; fi
        if [ -d "$stage/legacy.app" ]; then mv "$stage/legacy.app" "$legacy" || return; fi
    fi
    if [ -n "$links" ]; then rm -rf "$links"; fi
    rm -rf "$stage"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
if [ -n "$src" ]; then
    ditto "$src" "$stage/Grapho.app"
else
    ./build-app.sh --install-stage "$stage"
fi
ours "$stage/Grapho.app" || die 'Staged copy failed verification.'
links=$(mktemp -d "$bin/.grapho.XXXXXXXX")
for name in grapho voice-sketch; do ln -s "$launcher" "$links/$name"; done
preflight
if [ -d "$dest" ]; then mv "$dest" "$stage/previous.app"; fi
if [ -d "$legacy" ]; then mv "$legacy" "$stage/legacy.app"; fi
touch "$stage/moving"
mv "$stage/Grapho.app" "$dest"
for name in grapho voice-sketch; do
    if [ -L "$bin/$name" ]; then mv "$bin/$name" "$links/old-$name"; fi
    mv "$links/$name" "$bin/$name"
done
# A downloaded app may need approval in Finder before any helper can
# launch. Verify the actual files and links without running them first.
ours "$dest" || die 'Install verification failed. Restoring the previous version.'
for name in grapho voice-sketch; do
    [ "$(readlink "$bin/$name")" = "$launcher" ] && [ -x "$bin/$name" ] || die 'Invalid command link. Restoring the previous version.'
done
version=$(plutil -extract CFBundleShortVersionString raw -o - "$dest/Contents/Info.plist")
done_install=true
printf 'Grapho %s for Mac\n' "$version"
printf 'Installed %s\nCommand %s\n' "$dest" "$bin/grapho"
if $package && [ "${1:-}" != --no-launch ]; then /usr/bin/open "$dest"; fi
