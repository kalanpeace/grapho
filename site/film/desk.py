"""Cut the pictures the simulated desktop needs out of the site's real panels.

Usage: desk.py OUT_FOLDER. Needs Pillow. Run it before desk.mjs.
"""
import shutil, sys
from pathlib import Path
from PIL import Image, ImageChops, ImageDraw, ImageFont

SITE = Path(__file__).resolve().parent.parent
OUT = Path(sys.argv[1])
OUT.mkdir(parents=True, exist_ok=True)
FONT = "/usr/share/fonts/opentype/inter/Inter-Medium.otf"


# The empty board with the current toolbar: the finished drawing covered with clean paper.
app = Image.open(SITE / "media/app.jpg").convert("RGB")
board = app.copy()
clean = app.crop((60, 740, 428, 1108))  # Eight by eight dots, 46 pixels apart.
for x in range(60 - 368, 2000, 368):
    for y in range(740 - 368 * 2, 1300, 368):
        board.paste(clean, (x, y))
board.paste(app.crop((0, 0, 2000, 126)), (0, 0))
board.paste(app.crop((525, 1125, 1475, 1300)), (525, 1125))
board.paste(app.crop((1870, 1025, 2000, 1270)), (1870, 1025))

# The made-up coffee page's headline and picture.
for name in ("headline.png", "cup.png"):
    shutil.copy(SITE / "film" / name, OUT / name)
(OUT / "paper.txt").write_text("#f3ede6")


def sharing(picture, left, top):
    """Light the Share captions button, as the app does while captions are shared."""
    box = (left, top, left + 76, top + 76)
    icon = picture.crop(box).convert("L")
    lit = Image.new("RGB", (76, 76), (32, 36, 45))
    ImageDraw.Draw(lit).rounded_rectangle((0, 0, 75, 75), 22, fill=(255, 254, 252))
    glyph = Image.new("L", (76, 76), 0)
    glyph.paste(icon.crop((14, 14, 62, 62)).point(lambda v: max(0, min(255, (v - 50) * 255 // 190))), (14, 14))
    lit.paste((32, 36, 45), (0, 0), glyph)
    picture.paste(lit, (left, top))


clean.save(OUT / "dots.png")
bar = Image.open(SITE / "media/screen.png").convert("RGBA")
board.crop((170, 0, 760, 122)).save(OUT / "head-left.png")
board.crop((1400, 0, 2000, 122)).save(OUT / "head-right.png")
board.crop((1870, 1025, 2000, 1270)).save(OUT / "zoom.png")
dock = board.crop((565, 1146, 1435, 1254)).convert("RGBA")
shape = Image.new("L", dock.size, 0)  # The app rounds the dock by 21 points.
ImageDraw.Draw(shape).rounded_rectangle((0, 0, dock.width - 1, dock.height - 1), 42, fill=255)
dock.putalpha(shape)
dock.save(OUT / "dock-red.png")
black = dock.copy()
black.paste(bar.crop((842, 16, 921, 92)), (842 - 483, 16))
black.save(OUT / "dock-black.png")
sharing(black, 1121 - 565, 16)
black.save(OUT / "dock-live.png")

# The Screen toolbar in its three states, from the app's own pictures.
app = app.convert("RGBA")
dark, light = bar.getpixel((490, 20)), (255, 254, 252, 255)
pencil = bar.crop((512, 28, 564, 80))
sharing(bar, 1040, 16)
bar.save(OUT / "bar-black.png")
red = bar.copy()
for a, b in ((924, 1003), (1036, 1088)):  # The red swatch, then the lit Undo.
    red.paste(app.crop((a, 1162, b, 1238)), (a - 82, 16))
red.save(OUT / "bar-red.png")

use = red.copy()
draw = ImageDraw.Draw(use)
draw.rectangle((500, 14, 577, 93), fill=dark)
mask = ImageChops.invert(pencil.convert("L"))
use.paste(Image.new("RGBA", pencil.size, light), (512, 28), mask)
draw.rounded_rectangle((194, 16, 391, 91), 22, fill=light)
use.paste(pencil, (227, 28))
draw.text((283, 54), "Draw", font=ImageFont.truetype(FONT, 28), fill=(32, 36, 45, 255), anchor="lm")
record = use.crop((1390, 16, 1570, 92))  # Record waits while the app underneath is in use.
use.paste(Image.blend(Image.new("RGBA", record.size, dark), record, .38), (1390, 16))
use.save(OUT / "bar-use.png")
