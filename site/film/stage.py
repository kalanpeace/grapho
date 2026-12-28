"""Shared pieces for the landing page films. Everything runs on an isolated board."""
import json, math, os, random, subprocess, tempfile, time
from pathlib import Path

WORK = Path(os.environ["FILM_WORK"])
APP = WORK / "Film.app/Contents"
CLI = str(APP / "Resources/voice-sketch-mac")


class Stage:
    def __init__(self, name, data=None):
        self.home = Path(tempfile.mkdtemp(prefix=name + ".", dir=WORK))
        for part in ("data", "run", "frames"):
            (self.home / part).mkdir(mode=0o700)
        self.env = dict(os.environ, LOCAL_VOICE_DATA_DIR=str(self.home / "data"), XDG_RUNTIME_DIR=str(self.home / "run"),
                        FILM_FFMPEG=subprocess.check_output(["which", "ffmpeg"], text=True).strip())
        if data:
            data.mkdir(mode=0o700, exist_ok=True)
            self.env["LOCAL_VOICE_DATA_DIR"] = str(data)
        self.video = WORK / f"{name}.mp4"
        self.app = subprocess.Popen(
            [str(APP / "MacOS/VoiceSketch"), "--render-test", str(self.home / "frames"), "--film", str(self.video),
             "-ApplePersistenceIgnoreState", "YES"],
            env=self.env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.t0 = time.time()
        self.notes = []

    def do(self, what, **rest):
        self.app.stdin.write(json.dumps({"do": what, **rest}) + "\n")
        self.app.stdin.flush()
        line = self.app.stdout.readline()
        while line.startswith("log"):
            print(line.strip())
            line = self.app.stdout.readline()
        if not line:
            raise SystemExit("The film app stopped")

    def note(self, text):
        self.notes.append((round(time.time() - self.t0, 2), text))

    def cli(self, *args, **kw):
        return subprocess.run([CLI, *args], env=self.env, capture_output=True, text=True, timeout=60, **kw)

    def end(self):
        self.app.stdin.close()
        self.app.wait(30)
        return Path(self.env["LOCAL_VOICE_DATA_DIR"]) / "sketches/latest"


def hear(text, rate=170):
    """Speak a line to a file and let Grapho's own recognizer write it down."""
    sound = WORK / ("say-" + "".join(c for c in text.lower() if c.isalnum())[:40] + ".aiff")
    if not sound.exists():
        subprocess.run(["say", "-v", "Samantha", "-r", str(rate), "-o", str(sound), text], check=True)
    out = subprocess.run([str(APP / "MacOS/VoiceSketch"), "--transcribe", str(sound)], capture_output=True, text=True, check=True)
    return json.loads(out.stdout)


def wobble(points, size=1.6, seed=1):
    """A hand is never quite straight. Slow drift, no jitter."""
    r = random.Random(seed)
    a, b, c, d = (r.uniform(0, 6.28) for _ in range(4))
    out, run = [], 0
    for i, (x, y) in enumerate(points):
        if i:
            run += math.dist(points[i - 1], (x, y))
        out.append([round(x + size * (math.sin(run / 47 + a) + 0.5 * math.sin(run / 19 + b)), 2),
                    round(y + size * (math.sin(run / 53 + c) + 0.5 * math.sin(run / 23 + d)), 2)])
    return out


def path(*corners, step=5):
    out = [corners[0]]
    for a, b in zip(corners, corners[1:]):
        n = max(1, round(math.dist(a, b) / step))
        out += [(a[0] + (b[0] - a[0]) * i / n, a[1] + (b[1] - a[1]) * i / n) for i in range(1, n + 1)]
    return out


def rect(x, y, w, h, r=12, over=14):
    pts = []
    for cx, cy, start in ((x + w - r, y + r, -90), (x + w - r, y + h - r, 0), (x + r, y + h - r, 90), (x + r, y + r, 180)):
        pts += [(cx + r * math.cos(math.radians(start + k)), cy + r * math.sin(math.radians(start + k))) for k in range(0, 91, 15)]
    return path((x + r, y), *pts, (x + r + over, y - 2))


def ring(x, y, rx, ry, start=-115, sweep=385):
    n = 90
    return [(x + rx * (1 + 0.03 * i / n) * math.cos(math.radians(start + sweep * i / n)),
             y + ry * (1 + 0.05 * i / n) * math.sin(math.radians(start + sweep * i / n))) for i in range(n + 1)]


def squiggle(x, y, w, h, waves):
    n = waves * 14
    return [(x + w * i / n + h * 0.25 * math.sin(6.28 * waves * i / n * 1.0), y - h / 2 * math.sin(6.28 * waves * i / n)) for i in range(n + 1)]
