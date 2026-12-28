"""Compare two Mac capture budgets on one generated scene, without device access.

This controls the encoder across cases, not ScreenCaptureKit's bitrate. The
moving grid and test patterns are intentionally synthetic. The paired flashes
on adjacent input frames test whether the slower cadence can lose a detail.
"""
import json
from pathlib import Path
import subprocess
import tempfile


def ffmpeg(*args, timeout=180):
    return subprocess.check_output(
        ["ffmpeg", "-nostdin", "-v", "error", *map(str, args)], timeout=timeout)


def compare(directory):
    # A panning page with grid lines, a changing inset, and two independent
    # indicators flashed for one 30 Hz frame each. No personal screen content.
    scene = ("color=0xf8f8f5:s=2560x2160:d=180:r=30,"
             "drawgrid=width=640:height=144:thickness=3:color=0x90908a,"
             "drawbox=x=192:y=360:w=500:h=110:c=0xffc645:t=fill,"
             "drawbox=x=192:y=1080:w=500:h=110:c=0x3279ba:t=fill,"
             "crop=2560:1440:0:'720*clip((t-89)/2,0,1)',"
             "drawbox=x=132:y=52:w=188:h=80:c=black:t=fill:enable='eq(n,3600)',"
             "drawbox=x=420:y=52:w=188:h=80:c=black:t=fill:enable='eq(n,3601)',"
             "drawbox=x=880:y=52:w=280:h=80:c=black:t=fill:enable='between(t,119.84,120.17)'")
    base, small = directory / "detail.mp4", directory / "compact.mp4"
    encode = ["-an", "-c:v", "libx264", "-threads", "3", "-preset", "veryfast", "-crf", "23"]
    ffmpeg("-f", "lavfi", "-i", scene, "-f", "lavfi", "-i", "testsrc2=s=320x180:d=180:r=30",
           "-filter_complex", "[0][1]overlay=1950:980:shortest=1,split=2[main][other];"
           "[other]fps=15,scale=1600:900[small]",
           "-map", "[main]", *encode, base, "-map", "[small]", *encode, small, timeout=360)
    results = {}
    for path, fps in [(base, 30), (small, 15)]:
        s, = json.loads(subprocess.check_output(
            ["ffprobe", "-v", "error", "-of", "json", "-show_entries",
             "stream=codec_name,width,height,nb_frames,duration", path], timeout=15))["streams"]
        assert int(s["nb_frames"]) == fps*180 and float(s["duration"]) == 180
        assert s["width"] == (2560 if fps == 30 else 1600)
        flashes = []
        for x in (204, 490, 992):
            tests = ffmpeg("-ss", "119.6", "-i", path, "-frames:v", fps, "-vf",
                           f"scale=1280:720,crop=2:2:{x//2}:44,format=gray", "-f", "rawvideo", "-")
            assert len(tests) == fps*4, (fps, len(tests))
            flashes.append(sum(c < 40 for c in tests[::4]))
        assert flashes[2] > 0
        assert sum(flashes[:2]) == (2 if fps == 30 else 1), flashes
        results[path.stem] = dict(bytes=path.stat().st_size, fps=fps, stream=s, flash_samples=flashes)
    results["reduction_percent"] = round(100*(1-results["compact"]["bytes"]/results["detail"]["bytes"]), 2)
    results["scope"] = "Generated grid, scroll and moving inset. Fixed x264 CRF 23, not a ScreenCaptureKit bitrate estimate."
    return results


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="voice-sketch-rate-") as root:
        print(json.dumps(compare(Path(root)), indent=2))
