"""Run two optimized Mac builds on identical input, alternating their order."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time


def run(bundle, pan):
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        stats = home / "stats.json"
        env = dict(os.environ, LOCAL_VOICE_DATA_DIR=str(home/"data"), XDG_RUNTIME_DIR=str(home/"run"))
        start = time.perf_counter()
        subprocess.run([bundle/"Contents/MacOS/VoiceSketch", "--bench", stats, *(["--with-pan"] if pan else [])], timeout=60,
                       check=True, env=env, capture_output=True)
        wall = (time.perf_counter()-start)*1000
        folder = (home/"data/sketches/latest").resolve(strict=True)
        m = json.loads(stats.read_text())
        rows = [json.loads(s) for s in (folder/"timeline.jsonl").read_text().splitlines()]
        assert len(rows) == m["totalMarks"] == 501
        assert sum(len(r["points"]) for r in rows) == 19597
        assert [r["ms"] for r in rows] == sorted(r["ms"] for r in rows)
        for r in rows:
            clocks = [p[2] for p in r["points"]]
            assert clocks == sorted(clocks) and r["ms"] >= clocks[-1] >= 0
        canonical = [[r["tool"], r["color"], r["width"], [p[:2] for p in r["points"]]] for r in rows]
        digest = sha256(json.dumps(canonical, sort_keys=True).encode()).hexdigest()
        # Different encoders can use different compression for identical paper.
        rgb = subprocess.check_output(["ffmpeg", "-nostdin", "-v", "error", "-i", folder/"paper-001.png",
                                       "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], timeout=15)
        assert len(rgb) == 1600 * 1000 * 3
        png = sha256(rgb).hexdigest()
        return {**m, "process_ms":wall}, digest, png, rgb


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True, type=Path)
    parser.add_argument("--app", type=Path, default=Path(__file__).resolve().parents[2] / "macos/VoiceSketch"/"build/Grapho.app")
    parser.add_argument("--pairs", type=int, default=12)
    parser.add_argument("--pan", action="store_true")
    parser.add_argument("--renderer-change", action="store_true",
                        help="Require identical geometry, repeatable pixels per renderer and at least 95%% dark ink overlap")
    args = parser.parse_args()
    assert args.pairs > 0
    bundles = [args.baseline, args.app]
    assert bundles[0].resolve() != bundles[1].resolve()
    runs = [[], []]
    signatures = [set(), set()]
    masks = []
    for n in range(-1, args.pairs):
        for i in ([0,1] if n%2 == 0 else [1,0]):
            m, digest, png, rgb = run(bundles[i], args.pan)
            signatures[i].add((digest, png))
            if n < 0 and args.renderer_change:
                # Neither paper dots nor the background count as ink.
                masks.append({j for j, green in enumerate(rgb[1::3]) if green < 144})
            if n >= 0:
                runs[i].append(m)
    assert all(len(group) == 1 for group in signatures), "Non-deterministic geometry or pixels"
    (old_digest, old_png), (digest, png) = [group.pop() for group in signatures]
    assert old_digest == digest, "Input geometry changed"
    overlap = None
    if args.renderer_change:
        a, b = masks
        overlap = len(a & b) / len(a | b)
        assert overlap >= 0.95, f"Dark ink overlap {overlap} too low"
    else:
        assert old_png == png, "Final drawing changed"
    summary = {}
    for key in (["viewTransform"] if args.pan else ["moves","longStroke","releases","backlog_ms","finish_ms","process_ms"]):
        rows = {}
        for measure in (["p50_ms","p95_ms","p99_ms","max_ms"] if key in ("moves","longStroke","releases","viewTransform") else ["run"]):
            def value(r):
                return r[key] if measure == "run" else r[key][measure]
            values = [[value(r) for r in group] for group in runs]
            a,b = [median(group) for group in values]
            rows[measure] = {"before":a, "after":b, "speedup": round(a/b,3) if b else None,
                             "worst_after":max(values[1]), "faster_pairs":sum(x>y for x,y in zip(*values))}
        summary[key] = rows
    print(json.dumps(dict(pairs=args.pairs, warmup_pairs=1, signature=digest, rgb_sha256=png,
                          before_rgb_sha256=old_png, ink_iou=overlap, samples_per_run=19597, summary=summary, before=runs[0], after=runs[1])))


if __name__ == "__main__":
    main()
