#!/bin/sh
# Only --codex contacts a provider, using a temporary synthetic Screen board.
set -eu
umask 077
cd "$(dirname "$0")"
mode=${1:---local}
case "$mode" in --codex|--local) ;; *) echo 'Use --local or --codex' >&2; exit 2 ;; esac
app=${GRAPHO_CHECK_APP:-"$PWD/build/Grapho.app"}
bin="$app/Contents/MacOS/VoiceSketch"
cli="$app/Contents/Resources/voice-sketch-mac"
tmp=$(mktemp -d "${GRAPHO_CHECK_ROOT:-/tmp}/circles.XXXXXX")
echo "Results: $tmp"
export LOCAL_VOICE_DATA_DIR="$tmp/data" XDG_RUNTIME_DIR="$tmp/run"
out="$tmp/frames"
mkdir "$LOCAL_VOICE_DATA_DIR" "$XDG_RUNTIME_DIR" "$out"
pid= watcher=
cleanup() {
    for child in "$pid" "$watcher"; do
        if [ -n "$child" ]; then
            kill "$child" 2>/dev/null || :
            wait "$child" 2>/dev/null || :
        fi
    done
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
wait_for() {
    n=0
    until grep -qs "$2" "$1"; do
        if [ "$n" -ge 900 ] || ! kill -0 "$pid" 2>/dev/null ||
            { [ -n "$watcher" ] && ! kill -0 "$watcher" 2>/dev/null; }; then
            echo "Failed while waiting for $(basename "$1")" >&2
            tail -4 "$tmp/watch.log" >&2 || :
            tail -3 "$tmp/app.log" >&2 || :
            exit 1
        fi
        n=$((n+1))
        sleep 0.1
    done
}
PATH= "$bin" --render-test "$out" --test-controls -ApplePersistenceIgnoreState YES >"$tmp/app.log" 2>&1 &
pid=$!
: > "$tmp/watch.log"
wait_for "$out/ready" .
if [ "$mode" = --codex ]; then
    token=$("$cli" canvas | jq -er 'select(.surface=="screen")|.board')
    GRAPHO_WATCH_TOKEN="$token" "$cli" pair codex --watch-ink \
        'For each new loop, use marks with exactly one label and one arrow. Label the button with the exact last_user_mark.control.label, or the single word Unknown when absent, never guess from history. Use center [cx,cy]. Put the label at cx+165,cy-65 and the arrow from cx+165,cy-35 to cx+92,cy. Use marks even for Unknown. No point shortcut.' >"$tmp/watch.log" 2>&1 &
    watcher=$!
    wait_for "$tmp/watch.log" '^watching$'
fi
touch "$out/start"
if [ "$mode" = --local ]; then
    for i in 0 1 2 3 4 5; do
        wait_for "$out/ink-$i" .
        "$cli" canvas | jq -ce --arg id "test-$i" '
            select(.surface=="screen" and .pending==false and .last_user_mark.loop) |
            .last_user_mark.center as [$x,$y] | {board,revision,request_id:$id,marks:[
            {kind:"label",x:($x+165),y:($y-65),text:(.last_user_mark.control.label // "Unknown")},
            {kind:"arrow",x:($x+165),y:($y-35),x2:($x+92),y2:$y}]}' |
            "$cli" canvas add | jq -e '.status=="pending_review"' >/dev/null
    done
fi
wait "$pid"
pid=
if [ -n "$watcher" ]; then
    wait "$watcher"
    watcher=
fi
if grep -REq --include='*.json*' 'Join waitlist|Add guest|Join review' "$tmp/data"; then
    echo "A dismissed label leaked into the saved board." >&2; exit 1
fi
jq -se 'map({sharing,answer,ok,reply_ms}), (length==6 and all(.ok))' "$out"/result-*.json
