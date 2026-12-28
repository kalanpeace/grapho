#!/bin/sh
# Offscreen Mac test. Only --codex / --claude send the synthetic fixture to a provider.
set -eu
umask 077
cd "$(dirname "$0")"
case "${1:---local}" in
    --local) agent= ;;
    --codex) agent=codex ;;
    --claude) agent=claude ;;
    *) echo 'Usage: ./test-partner.sh [--local|--codex|--claude]' >&2; exit 2 ;;
esac
app=${GRAPHO_CHECK_APP:-"$PWD/build/Grapho.app"}
bin="$app/Contents/MacOS/VoiceSketch"
cli="$app/Contents/Resources/voice-sketch-mac"
test -x "$bin" && test -x "$cli" || { echo 'Run ./build-app.sh first.' >&2; exit 1; }
command -v jq >/dev/null
if [ -n "$agent" ]; then command -v "$agent" >/dev/null; fi
tmp=$(mktemp -d /tmp/grapho-pair.XXXXXXXX)
app_pid= watcher_pid=
cleanup() {
    for child in "$app_pid" "$watcher_pid"; do
        if [ -n "$child" ]; then
            kill "$child" 2>/dev/null || :
            wait "$child" 2>/dev/null || :
        fi
    done
    rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
export LOCAL_VOICE_DATA_DIR="$tmp/data" XDG_RUNTIME_DIR="$tmp/run"
out="$tmp/frames"
mkdir "$LOCAL_VOICE_DATA_DIR" "$XDG_RUNTIME_DIR" "$out"
wait_for() {
    count=0
    while [ ! -e "$1" ] || { [ -n "$2" ] && ! grep -qs "$2" "$1"; }; do
        if [ "$count" -gt 1200 ] || ! kill -0 "$app_pid" 2>/dev/null; then
            echo "Timed out or failed while waiting for $(basename "$1")." >&2
            tail -4 "$tmp/watch.log" >&2 || :
            exit 1
        fi
        count=$((count+1))
        sleep 0.1
    done
}
PATH= "$bin" --render-test "$out" --test-partner -ApplePersistenceIgnoreState YES &
app_pid=$!
: > "$tmp/watch.log"
wait_for "$out/watch" ''
if [ -n "$agent" ]; then
    echo "Using $agent for the sample board only. This may use your plan."
    token=$("$cli" canvas | jq -er 'select(.surface=="sketch")|.board')
    GRAPHO_WATCH_TOKEN="$token" "$cli" pair "$agent" --watch-ink \
        'Watch Grapho. We’re designing a listening room booking page. When I circle Full?, sketch a branch down to a Waitlist label in the empty space below. Draw a loose curved arrow with the pen, add the label and underline it in pen. No boxes.' > "$tmp/watch.log" &
    watcher_pid=$!
    wait_for "$tmp/watch.log" '^watching$'
fi
touch "$out/start"
wait_for "$out/drawn" ''
if [ -z "$agent" ]; then
    echo "Replaying the sample pen reply locally. Timing excludes an agent."
    "$cli" canvas | jq -ce 'select(.surface=="sketch" and .pending==false) |
        {board,revision,request_id:"fixture-pen",marks:[{"points":[[620,305],[621,317],[624,330],[629,342],[636,353],[645,364],[656,373],[668,381],[681,387],[694,391],[708,393],[720,394]],"kind":"pen"},{"kind":"pen","points":[[705,383],[713,389],[721,394],[712,399],[703,404]]},{"text":"Waitlist","kind":"label","y":380,"x":735},{"kind":"pen","points":[[732,413],[747,415],[763,414],[779,413],[795,414],[811,412],[822,411]]}]}' |
        "$cli" canvas add | jq -e '.status=="pending_review"' >/dev/null
fi
wait_for "$out/circle" ''
if [ -n "$watcher_pid" ]; then
    wait "$watcher_pid"
    watcher_pid=
    grep -q '"pending_review"' "$tmp/watch.log"
    tail -1 "$tmp/watch.log"
fi
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"point_sketch","arguments":{"surface":"screen","request_id":"fixture-circle"}}}' |
    "$cli" mcp | jq -e '.result.content[0].text | fromjson |
        .status=="pending_review" and .surface=="screen" and .suggested==1' >/dev/null
wait "$app_pid"
app_pid=
jq -e 'any(.marks[]; .kind=="pen" and (.points | length) >= 2)' "$out/paper-reply.json" >/dev/null
jq -e '.marks[0].kind=="arrow" and (.ink | length)==1' "$out/screen-reply.json" >/dev/null
