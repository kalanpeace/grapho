#!/bin/sh
# File-only benchmark. No sound playback, microphone tap or screen access.
set -eu
cd "$(dirname "$0")"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/voice-sketch-timing.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
make_cue() {
    say -v Samantha -r 152 -o "$tmp/$1.aiff" "$2"
    ffmpeg -nostdin -v error -i "$tmp/$1.aiff" -af 'adelay=1000:all=1,apad=pad_dur=1.8' \
       -ar 16000 -ac 1 "$tmp/test-$1.wav"
}
make_cue 15 'Start on the left with a box called Search.'
make_cue 36 'On the right, put a second box for the results.'
make_cue 60 'Connect search to results with a blue arrow.'
make_cue 87 'This red box is the old location for the filter.'
make_cue 110 'Undo that red box. Move the filter to the bottom right instead.'
make_cue 139 'Keep this green filter box, below the results.'
make_cue 161 'The final layout has three boxes and one arrow. Do not add a fourth box.'
for mode in SPEECH DICTATION; do
    printf '%s\n' "$mode" >&2
    swiftc -O -D "$mode" -parse-as-library measure_speech.swift -o "$tmp/read"
    "$tmp/read" "$tmp"/test-*.wav
done
