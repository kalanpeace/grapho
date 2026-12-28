#!/bin/zsh
# Quick, isolated checks. The full signed-package gate is still ./test.sh.
emulate -LR zsh
setopt NO_UNSET PIPE_FAIL
umask 077
cd "${0:A:h}" || exit 1
app=${GRAPHO_CHECK_APP:-"$PWD/build/Grapho.app"}
bin="$app/Contents/MacOS/VoiceSketch"
cli="$app/Contents/Resources/voice-sketch-mac"
[[ -x "$bin" && -x "$cli" ]] || { print -u2 'Build Grapho first.'; exit 1; }
export PATH="$HOME/.cargo/bin:$PATH"
parts=("$@")
(( $#parts )) || parts=(types rust ideas history render bench)
for p in "${parts[@]}"; do
    case "$p" in
        types|rust|ideas|history|render|bench) ;;
        *) print -u2 "Unknown check: $p"; exit 2 ;;
    esac
done
parts=("${(@u)parts}")
out=$(mktemp -d "${GRAPHO_CHECK_ROOT:-/tmp}/check.XXXXXX") || exit 1
print "Results: $out"
function run_grapho_check {
    local job=$1 dir="$out/$1" result count
    mkdir -m 700 "$dir" "$dir/data" "$dir/run" "$dir/render" || return 1
    export LOCAL_VOICE_DATA_DIR="$dir/data" XDG_RUNTIME_DIR="$dir/run"
    case "$job" in
        types) swiftc -swift-version 5 -module-name VoiceSketch -typecheck -warnings-as-errors ./*.swift ;;
        rust)
            cargo fmt --manifest-path native/Cargo.toml --check &&
            cargo clippy --manifest-path native/Cargo.toml --release --locked --all-targets -- -D warnings &&
            cargo test --manifest-path native/Cargo.toml --release --locked ;;
        ideas) PATH= "$bin" --render-test "$dir/render" --test-suggestions -ApplePersistenceIgnoreState YES ;;
        history)
            PATH= "$bin" --render-test "$dir/render" --test-history -ApplePersistenceIgnoreState YES
            result=$?
            (( result == 137 )) || return 1
            for i in {1..20}; do
                count=$(PATH= "$cli" sketches list --json | jq '[.. | objects | select(has("id"))] | length') || return 1
                [[ $count = 6 ]] && return 0
                sleep 0.25
            done
            return 1 ;;
        render) PATH= "$bin" --render-test "$dir/render" -ApplePersistenceIgnoreState YES ;;
        bench) PATH= "$bin" --bench "$dir/bench.json" --with-pan --memory -ApplePersistenceIgnoreState YES ;;
    esac
}
typeset -A jobs_by_name
failed=0
for p in "${parts[@]}"; do
    [[ $p == bench ]] && continue
    run_grapho_check "$p" >"$out/$p.log" 2>&1 &
    child_pid=$!
    jobs_by_name[$p]="$child_pid"
done
for p in "${(@k)jobs_by_name}"; do
    if wait "${jobs_by_name[$p]}"; then print "ok    $p"
    else print "FAIL  $p"; tail -8 "$out/$p.log"; failed=1; fi
done
# Run the timing profile only after compilation and the other jobs finish.
if (( ${parts[(I)bench]} )); then
    if run_grapho_check bench >"$out/bench.log" 2>&1; then print 'ok    bench'
    else print 'FAIL  bench'; tail -8 "$out/bench.log"; failed=1; fi
fi
exit $failed
