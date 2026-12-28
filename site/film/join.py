"""Join the simulated scenes into the README film, cut the website's films, and write the page's data.

Usage: join.py PICTURES_FOLDER, after desk.mjs has filmed every scene there.
"""
import json, subprocess, sys
from pathlib import Path

WORK, SITE = Path(sys.argv[1]).resolve(), Path(__file__).resolve().parent.parent
STRIP = 110  # The README's strip of names. The website has its own headings.
CODE = "-c:v libx264 -preset slow -crf 21 -pix_fmt yuv420p -movflags +faststart -an".split()


def start(*args):
    return subprocess.Popen(["ffmpeg", "-y", "-loglevel", "error", *map(str, args)])


def wait(*jobs):
    if any([job.wait() for job in jobs]):
        raise SystemExit("ffmpeg failed")


(WORK / "list.txt").write_text("".join(f"file '{WORK / name}.mp4'\n" for name in ("alone", "together", "live", "end")))
at = json.loads((WORK / "times.json").read_text())
alone, together, live = at["alone"], at["together"], at["live"]
films = {"alone": ("alone", alone["still"]), "watch": ("together", together["still"]), "talk": ("live", live["still"])}
wait(*[start("-i", WORK / f"{scene}.mp4", "-vf", f"crop=1600:1040:0:{STRIP}", *CODE, SITE / f"media/{name}.mp4") for name, (scene, _) in films.items()],
     *[start("-ss", at, "-i", WORK / f"{scene}.mp4", "-frames:v", 1, "-vf", f"crop=1600:1040:0:{STRIP}", "-q:v", 3, SITE / f"media/{name}.jpg") for name, (scene, at) in films.items()],
     start("-f", "concat", "-safe", 0, "-i", WORK / "list.txt", *CODE, WORK / "readme.mp4"))
wait(start("-i", WORK / "readme.mp4", "-filter_complex", "fps=10,scale=1000:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=128:stats_mode=diff[p];"
           "[b][p]paletteuse=dither=none:diff_mode=rectangle", SITE.parent / "docs/images/demo.gif"))

steps = {
    "alone": [("Open Grapho", 0, "From the Dock"), ("You draw", alone["draw"], "And circle what goes wrong"), ("Give it to your agent", alone["copy"], "Copy, paste, ask"), ("It draws back", alone["ink"], "The fix, in blue")],
    "watch": [("You draw", 0, "A few boxes"), ("Your agent follows", together["follow"], "Claude or Codex"), ("You type", together["typing"], "Right on the board"), ("It draws back", together["ink"], "You keep it or dismiss it")],
    "talk": [("You talk and draw", 0, "On the paper, and it draws back"), ("Go full screen", live["full"], "Draw on screen, or press S"), ("Talk over any app", live["over"], "Circle it and say it"), ("It draws back", live["ink"], "Press Space to click through")]}
lines = {
    "alone": [("Read my Grapho sketch on this Mac.\n~/.local/share/local-voice/sketches/checkout/brief.json\nSee paper-001.png for the drawing.\nUse drawing.json for corrections. Ask if my intent is unclear.", alone["paste"], 0),
              ("Why are customers charged twice? Draw the fix.", alone["typing"], alone["typed"] - alone["typing"]), ("The worker retries after 5 s while Stripe takes 8, so send an idempotency key.", alone["said"], 0)],
    "talk": [("Nobody finds this one. Make it bigger.", live["asked"], live["askedFor"]), ("Changed: button text 13 → 22 px, more padding. Reload to see.", live["said"], 0)]}
truth = ("No, they’re simulations. The desktop, the apps in it and the agent’s replies are staged. They play at normal speed. Claude takes as long to answer as it did in timed runs on a Mac, with Sonnet 5.6 at low effort in an open chat. Follow picks its own settings. The third film follows one of those runs, with Claude’s own notes. In that run, the spoken words were sent as text. "
         "The exact marks are staged in the first two films, and their places in all three. The Grapho window and toolbars are mostly pictures of the real app, "
         "with some buttons and menus redrawn and the trash can left out, and each film shows something Grapho can do. In the first and third films, Grapho is connected to Claude Code. In the third, turning on caption sharing and the names of circled controls happens off camera. In the app, circled names can only be turned on once the full screen is open, and macOS asks for permission.")
out = {
    "DEMOS": {k: {"steps": [{"name": a, "at": round(b, 2), "note": c} for a, b, c in v]} for k, v in steps.items()},
    "FACTS": json.loads((SITE / "film/facts.json").read_text()),
    "LINES": {k: [{"text": a, "at": round(b, 2), "for": round(c, 2)} for a, b, c in v] for k, v in lines.items()}}
(SITE / "demos.js").write_text("// Written by film/join.py.\n" + "\n".join(f"const {k} = {json.dumps(v, ensure_ascii=False, indent=2)}" for k, v in out.items())
                               + f"\nconst TRUTH = {json.dumps(truth, ensure_ascii=False)}\n")
