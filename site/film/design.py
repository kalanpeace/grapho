"""Mode 1. Draw a checkout system with a hard bug in it, mark what goes wrong, and press Copy.

The cause is never written down. It takes two notes on different arrows: the
worker retries after 5 s, and Stripe can need 8 s.

With --guide it draws the same system on a throwaway board and saves pictures of
the window and its panels for the UI guide. The film is left alone.
"""
import sys
from stage import *

GUIDE = "--guide" in sys.argv
s = Stage("guide") if GUIDE else Stage("design", WORK / "boards")
INK, BLUE, RED, GREEN = range(4)
W, H = 140, 56
COLUMN, ROW = [30, 225, 420, 615, 810], [70, 215, 360]
DROP = 22 if GUIDE else 0  # Room for the numbers under the top bar.
ROW = [y + DROP for y in ROW]
seeds = iter(range(2, 200))


def box(col, row, name, width):
    x, y = COLUMN[col], ROW[row]
    s.do("stroke", points=wobble(rect(x, y, W, H, 7, 3), 0.7, next(seeds)), s=0.3, reach=0.1)
    write((x + (W - width) / 2, y + 14), name)


def write(at, text):
    s.do("type", at=[at], text=text, reach=0.12, each=0.022)


def line(*points):
    s.do("stroke", points=wobble(points, 0.9, next(seeds)), s=0.13, reach=0.08)
    (ax, ay), (bx, by) = points[-min(len(points), 9)], points[-1]
    t = math.atan2(by - ay, bx - ax)
    head = [(bx - 13 * math.cos(t + k), by - 13 * math.sin(t + k)) for k in (0.6, -0.6)]
    s.do("stroke", points=path(head[0], (bx, by), head[1]), s=0.09, reach=0.04)


def right(col, row):
    line(*path((COLUMN[col] + W + 9, ROW[row] + 28), (COLUMN[col + 1] - 9, ROW[row] + 28)))


def left(col, row):
    line(*path((COLUMN[col] - 9, ROW[row] + 28), (COLUMN[col - 1] + W + 9, ROW[row] + 28)))


def down(col, row):
    line(*path((COLUMN[col] + 70, ROW[row] + H + 10), (COLUMN[col] + 70, ROW[row + 1] - 10)))


s.do("tool", tool="pen")
s.do("point", at=[[60, 260]], s=0.1)
s.do("wait", s=0.5)
s.note("start")
box(0, 0, "Web app", 85)
box(0, 1, "Phone app", 107)
right(0, 0)
line(*path((150, 206 + DROP), (228, 137 + DROP)))
box(1, 0, "API gateway", 123)
down(1, 0)
box(1, 1, "Sessions", 90)
right(1, 0)
box(2, 0, "Checkout", 94)
right(2, 0)
box(3, 0, "Pay queue", 103)
right(3, 0)
box(4, 0, "Pay worker", 109)
down(4, 0)
box(4, 1, "Stripe", 62)
left(4, 1)
box(3, 1, "Webhooks", 104)
left(3, 1)
box(2, 1, "Orders DB", 99)
down(2, 0)
down(2, 1)
box(2, 2, "Event bus", 97)
left(2, 2)
box(1, 2, "Email", 56)
right(2, 2)
box(3, 2, "Stock", 57)
right(3, 2)
box(4, 2, "Warehouse", 111)
s.do("color", index=BLUE)
line(*[(880 - 195 * i / 40, 61 + DROP - 27 * math.sin(math.pi * i / 40)) for i in range(41)])
write((708, 1 + DROP), "retry after 5 s")
write((694, 157 + DROP), "up to 8 s at peak")
s.do("color", index=RED)
s.do("stroke", points=wobble(ring(880, 243 + DROP, 93, 47), 2, 11), s=0.7, reach=0.3)
write((814, 303 + DROP), "charged twice")
s.do("point", at=[[905, 440]], s=0.2)
s.note("drawn")
if GUIDE:
    out = WORK / "panels"
    out.mkdir(exist_ok=True)
    s.do("hide")
    for name in ("window", "ink", "shortcuts", "dock"):
        s.do("panel", name=name, file=str(out / f"{name}.png"))
    s.do("tool", tool="eraser")
    s.do("panel", name="ink", file=str(out / "eraser.png"))
    s.end()
    sys.exit()
s.do("wait", s=0.9)
s.do("point", at=[[952, -30]], s=0.6)
s.note("press")
s.do("copy", file=str(WORK / "copied.txt"))
s.note("copied")
s.do("wait", s=1.4)
s.note("end")
folder = s.end().resolve()
json.dump(s.notes, open(WORK / "design.json", "w"))
print(s.notes)
print((WORK / "copied.txt").read_text())
