#!/bin/sh
# Check one commit. Usage: tools/check.sh [BASE]   or   tools/check.sh status
# Tests a fresh private copy of HEAD, so only committed work counts.
# Needs Xcode 26 tools, Rust, jq, ffmpeg and Python 3. Contacts no agent provider.
set -eu
umask 077
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
sha=$(git rev-parse HEAD)
out="$root/outputs/checks/$sha"

status() {
    bad=0
    for part in "1 kept" "2 works" "3 review" "4 docs" "4 docs-review" "5 private" "5 private-review"; do
        file="$out/${part#* }.txt"
        if [ ! -f "$file" ]; then verdict='not run'; bad=1
        elif [ "$(tail -n 1 "$file")" = PASS ]; then verdict=PASS
        else verdict=BLOCK; bad=1; fi
        printf '%s  %s\n' "$part" "$verdict"
    done
    if [ -n "$(git status --porcelain)" ]; then echo 'Uncommitted changes are not covered.'; bad=1; fi
    printf 'Commit %s compared with %s\n' "$sha" "$(cat "$out/base.txt" 2>/dev/null || echo nothing)"
    return $bad
}
if [ "${1:-}" = status ]; then status; exit; fi

base=$(git rev-parse --verify "${1:-main}^{commit}")
[ "$base" != "$sha" ] || { echo 'Name an earlier commit to compare with.' >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo 'Commit first. Only committed work is checked.' >&2; exit 1; }
for tool in jq ffmpeg cargo swiftc python3; do command -v "$tool" >/dev/null || { echo "Install $tool first." >&2; exit 1; }; done
mkdir -p "$out"
# People use this Mac while a check runs. Work at low priority, one job at a
# time, and cap how many threads each compiler and test run may use.
renice 10 $$ >/dev/null 2>&1 || :
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"
# A short path. macOS limits the length of the board's socket path.
# The same path each time also lets Cargo reuse its work.
tmp=/tmp/grapho-gate-$(id -u)
mkdir "$tmp" 2>/dev/null || { echo "Another check is running. If not, remove $tmp." >&2; exit 1; }
pids=
cleanup() {
    # Let stopped work end before its folder goes away.
    for pid in $pids; do
        pkill -TERM -P "$pid" 2>/dev/null || :
        kill "$pid" 2>/dev/null || :
    done
    wait 2>/dev/null || :
    rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
git clone -q --no-checkout "$root" "$tmp/g"
git -C "$tmp/g" checkout -q --detach "$sha"
# Reuse compiled dependencies. Cargo rebuilds Grapho's own code for each copy.
mkdir -p "$root/outputs/cache/native" "$root/outputs/cache/tests" "$root/outputs/cache/core"
ln -s "$root/outputs/cache/native" "$tmp/g/macos/VoiceSketch/native/target"

# Keep the old result out of the way until the new one is complete.
finish() { # name, exit status, log
    if [ "$2" -eq 0 ]; then echo PASS >> "$3"; else echo BLOCK >> "$3"; fi
    mv "$3" "$out/$1.txt"
}
fast() {
    code=0
    python3 "$tmp/g/tools/check_repo.py" "$1" "$base" > "$tmp/$1.log" 2>&1 || code=1
    finish "$1" "$code" "$tmp/$1.log"
}
printf '%s\n' "$base" > "$out/base.txt"
rm -f "$out/kept.txt" "$out/works.txt" "$out/docs.txt" "$out/private.txt"
for part in kept docs private; do fast "$part"; done

log="$tmp/works.log"
code=0
jobs=
job() { # name, command... Runs it to the end. A failure doesn't stop the next one.
    name=$1; shift
    ( "$@" > "$tmp/$name.log" 2>&1 && echo ok > "$tmp/$name.ok" ) &
    # In the background only so that stopping the check can stop the job too.
    pids=$!
    wait "$pids" || :
    pids=
    jobs="$jobs $name"
}
job release python3 "$tmp/g/tests/check_release.py"
job core cargo test --release --locked --no-default-features --features portable \
    --manifest-path "$tmp/g/linux/sketch-core/Cargo.toml" --target-dir "$root/outputs/cache/core"
# The full suite finds these tests compiled in the same folder.
job compile cargo test --no-run --release --locked --manifest-path "$tmp/g/macos/VoiceSketch/native/Cargo.toml" \
    --target-dir "$root/outputs/cache/tests"
git -C "$tmp/g" diff --check "$base" HEAD > "$log" 2>&1 || code=1
"$tmp/g/macos/VoiceSketch/build-app.sh" >> "$log" 2>&1 || code=1
if [ "$code" -eq 0 ]; then
    mac="$tmp/g/macos/VoiceSketch"
    job suite env CARGO_TARGET_DIR="$root/outputs/cache/tests" "$mac/test.sh"
    job partner "$mac/test-partner.sh" --local
    job agent python3 "$tmp/g/tests/macos/check_agent.py" --iterations 50 --starts 10
    job media python3 "$tmp/g/tests/macos/check_media.py"
    job voice python3 "$tmp/g/tests/macos/check_voice.py"
fi
for name in $jobs; do
    printf '\n== %s\n' "$name" >> "$log"
    tail -n 25 "$tmp/$name.log" >> "$log"
    if [ ! -f "$tmp/$name.ok" ]; then echo "FAILED: $name" >> "$log"; code=1; fi
done
finish works "$code" "$log"
status || :
for part in kept works docs private; do
    [ "$(tail -n 1 "$out/$part.txt")" = PASS ] || { echo "Read $out/$part.txt" >&2; code=1; }
done
exit "$code"
