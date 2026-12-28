"""Exercise saved Mac media with synthetic input only. Requires FFmpeg and ffprobe."""
import argparse
import json
import os
from pathlib import Path
import select
from statistics import median
import subprocess
import tempfile
from time import perf_counter

APP = Path(__file__).resolve().parents[2] / "macos/VoiceSketch" / "build/Grapho.app"
CLIP = "screen-01.mp4"
OFFSET = 7250  # Deliberately start recording after the board opens.


def make_video(path):
    # The two buttons travel upwards together during the scroll. The second
    # ends up exactly where the first was, with a different status badge.
    filters = [
        "drawbox=x=300:y=180:w=160:h=60:c=blue:t=fill",
        "drawbox=x=265:y=200:w=20:h=20:c=red:t=fill",
        "drawbox=x=300:y=360:w=160:h=60:c=blue:t=fill",
        "drawbox=x=265:y=380:w=20:h=20:c=lime:t=fill",
        "crop=768:432:0:'180*clip((t-90)/0.25,0,1)'",
        "drawbox=x=35:y=35:w=500:h=30:c=black:t=fill:enable='between(t,119.84,120.17)'",
        "drawbox=x=640:y=364:w=4:h=4:c=black:t=fill:enable='between(t,149.84,150.17)'",
    ]
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
                    "color=white:s=768x612:d=180:r=30", "-vf", ",".join(filters), "-an",
                    "-c:v", "libx264", "-threads", "3", "-preset", "ultrafast", path],
                   check=True, timeout=90)
    streams = json.loads(subprocess.check_output(
        ["ffprobe", "-v", "error", "-of", "json", "-show_entries",
         "stream=codec_name,nb_frames,duration", path], timeout=10))["streams"]
    assert len(streams) == 1 and streams[0]["codec_name"] == "h264", streams
    assert int(streams[0]["nb_frames"]) == 5400 and float(streams[0]["duration"]) == 180, streams


def publish(resources, env):
    command = [resources / "voice-sketch-mac", "--native"]
    root = Path(env["LOCAL_VOICE_DATA_DIR"]) / "sketches"
    with subprocess.Popen(command, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env) as child:
        def exchange(**message):
            if message:
                print(json.dumps(message), file=child.stdin, flush=True)
            if not select.select([child.stdout], [], [], 15)[0]:
                child.kill()
                raise TimeoutError("No reply from the packaged board service.")
            reply = json.loads(child.stdout.readline())
            assert "error" not in reply, reply
            return reply

        def event(action, ms, **fields):
            exchange(action=action, surface="screen", ms=OFFSET+ms, **fields)

        def mark(ms, x=150):
            # Screen coordinates are in logical points on a 2x display.
            event("draw", ms, tool="box", size=[384, 216], width=3, color="#20242A",
                  points=[[x, 90, OFFSET+ms-120], [x+80, 120, OFFSET+ms]])

        def speech(text, times):
            words = [dict(text=" "+word, from_ms=OFFSET+t, to_ms=OFFSET+t+120)
                     for word, t in zip(text.split(), times, strict=True)]
            exchange(action="caption", share=False, cue=dict(
                text=text, words=words, timing="source",
                from_ms=words[0]["from_ms"], to_ms=words[-1]["to_ms"]))

        draft = Path(exchange()["folder"]).resolve()
        assert draft.parent == root and draft.name.startswith(".draft-")
        make_video(draft / CLIP)
        event("record", 0, clip=CLIP, output="SYNTHETIC")
        for i in range(1, 75):
            mark(i * 1000)
        mark(89750)
        event("clear", 90000, reason="interact")
        mark(91120)
        event("undo", 92050)
        mark(92590, 265)
        speech("Move this", [89450, 89650])
        speech("here.", [91000])
        speech("Undo that keep this one", [91900, 92050, 92280, 92500, 92690])
        event("clear", 94500, reason="return")
        event("stop", 180000)
        saved = Path(exchange(action="finish")["folder"]).resolve()
        assert saved.parent == root and child.wait(timeout=10) == 0
        return saved


def rgb(item, x, y):
    return tuple(subprocess.check_output(
        ["ffmpeg", "-nostdin", "-v", "error", "-i", item["file"], "-vf",
         f"format=rgb24,crop=1:1:{x}:{y}", "-frames:v", "1", "-f", "rawvideo", "-"],
        timeout=10))


def check(read):
    brief = read("--brief")
    assert len(brief["events"]) <= 12 and brief["omitted"] > 0
    assert any(e.get("undo") == "b76" for e in brief["events"])
    found = read("--find", "keep this one")
    moment = read("--at", str(OFFSET/1000 + 91))
    refs = [ref["candidates"][0]["id"] for e in moment["events"] for ref in e.get("references", ())]
    assert refs == ["b75", "b76", "b76", "b77"], refs
    corrections = [r["candidates"][0] for e in found["events"] if e.get("id") in found["matches"]
                   for r in e.get("refs", ())]
    assert corrections == ["b76", "b77"], corrections
    assert any(e.get("undo") == "b76" for e in found["events"])
    assert any(e.get("reason") == "return" and "b77" in e["affected"] for e in found["events"])
    assert not any(e.get("undo") == "b77" for e in found["events"])

    before, after = (read("--crop", code) for code in ("b75", "b76"))
    assert before["source"] == after["source"] == CLIP
    red, green = rgb(before, 103, 158), rgb(after, 103, 158)
    assert red[0] > 200 and red[1] < 45 and green[1] > 200 and green[0] < 45, (red, green)

    scan = read("--changes")
    candidates = scan["changes"]
    assert scan["total"] == 3 and not scan["omitted"], scan
    assert all(c["clip"] == CLIP for c in candidates)
    assert abs(candidates[0]["ms"] - (OFFSET+90000)) <= scan["step_ms"]
    # Find the unmarked flash using the motion index alone, then locate it in the video.
    top = [c for c in candidates if c["box"][1] < 20 and c["box"][2] > 100]
    assert len(top) == 2, candidates
    flash = sum(c["ms"] for c in top) / 2000
    frames = read("--frames", str(flash))["frames"]
    samples = [rgb(frame, 75, 50)[0] < 50 for frame in frames]
    assert samples == [False, False, False, True, False, False, False], samples

    # Negative control. Time-based lookup can recover a 4x4 change the scan misses.
    tiny = read("--frames", str(OFFSET/1000 + 150))["frames"]
    assert rgb(tiny[3], 642, 366)[0] < 80 and rgb(tiny[0], 642, 366)[0] > 220
    assert not any(abs(c["ms"] - (OFFSET+150000)) < 1000 for c in candidates)
    return dict(references=refs, badges=["red", "green"], motion_samples=samples,
                change_times_ms=[c["ms"] for c in candidates], missed_4px_square=True)


def run(app, runs):
    resources = app.resolve() / "Contents/Resources"
    timings = {}
    with tempfile.TemporaryDirectory(prefix="voice-sketch-media-") as tmp:
        root = Path(tmp).resolve()
        env = dict(os.environ, HOME=str(root), XDG_RUNTIME_DIR=str(root/"run"),
                   LOCAL_VOICE_DATA_DIR=str(root/"data"), LOCAL_VOICE_CONFIG_DIR=str(root/"config"))
        saved = publish(resources, env)

        def read(*args):
            start = perf_counter()
            data = subprocess.check_output([resources/"voice-sketch-mac", "sketches", saved.name, *args],
                                           env=env, timeout=60)
            result = json.loads(data)
            timings.setdefault(" ".join(args), []).append(round((perf_counter()-start)*1000, 2))
            return result

        for _ in range(runs):
            result = check(read)
        result.update(seconds=180, frames=5400, clip_start_ms=OFFSET, runs=runs,
                      timing="Fresh CLI processes on one saved fixture. Excludes encoding and pixel checks.",
                      cli_ms={k: dict(samples=v, median=median(v)) for k, v in timings.items()})
        print(json.dumps(result))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=APP)
    parser.add_argument("--runs", type=int, default=3)
    args = parser.parse_args()
    if args.runs < 1 or not __debug__:
        parser.error("Use at least one run and leave assertions enabled.")
    run(args.app, args.runs)
