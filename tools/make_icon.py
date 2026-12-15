"""Make ``assets/rocky.ico`` and ``assets/rocky_icon.png`` from Rocky's idle sheet.

The icon is the first front-facing (SE) idle frame, ``row=1, col=0`` of
``assets/sprites/idle.png`` without its ground shadow, tight-cropped to its opaque
pixels and centred on a square transparent canvas with ~6 % padding on every side.

Each icon size is rendered separately so the pixel art stays crisp:

* sizes that fit the art at least 2x (256) are nearest-neighbour upscaled by
  the largest whole factor and centred: every source pixel is an exact block;
* sizes down to half the art (64, 128) are nearest-neighbour resized:
  hard pixel edges, and flat colours that compress to a few KB;
* tiny sizes (16, 24, 32, 48) are area-averaged (box filter, premultiplied alpha)
  from an 8x nearest-neighbour master, so the silhouette survives instead of
  whole rows and columns being dropped.

Every ICO entry is stored PNG-compressed (Vista+ format), ~11 KB in total;
the BMP entries that ImageMagick writes by default cost ~285 KB.

Needs Pillow. Run from the repo root:

    python3 tools/make_icon.py
"""

from __future__ import annotations

import argparse
import io
import struct
import sys
from pathlib import Path

from PIL import Image

REPO_ROOT = Path(__file__).resolve().parent.parent
ASSETS = REPO_ROOT / "assets"

TILE = 96                       # idle.png is 8 columns x 4 direction rows of 96 px tiles
ROW, COL = 1, 0                 # row 1 = Direction::SE (front-facing), first frame
PAD_FRACTION = 0.06             # transparent margin on each side of the art
ICO_SIZES = (16, 24, 32, 48, 64, 128, 256)
PNG_SIZE = 64
MASTER_SCALE = 8
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"


def source_art(sheet: Path) -> Image.Image:
    """The cropped icon art on a square transparent canvas (1x pixels)."""
    im = Image.open(sheet).convert("RGBA")
    if im.width < (COL + 1) * TILE or im.height < (ROW + 1) * TILE:
        raise SystemExit(f"{sheet} is {im.size}; expected at least {(COL + 1) * TILE}x{(ROW + 1) * TILE}")
    tile = im.crop((COL * TILE, ROW * TILE, (COL + 1) * TILE, (ROW + 1) * TILE))
    # the art is hard-edged: everything translucent is the contact shadow
    solid = tile.getchannel("A").point(lambda a: 255 if a == 255 else 0)
    tile = Image.composite(tile, Image.new("RGBA", tile.size), solid)
    bbox = solid.getbbox()
    if bbox is None:
        raise SystemExit(f"frame row={ROW} col={COL} of {sheet} is blank")
    art = tile.crop(bbox)
    side = round(max(art.size) / (1.0 - 2.0 * PAD_FRACTION))
    canvas = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    canvas.paste(art, ((side - art.width) // 2, (side - art.height) // 2))
    return canvas


def render(art: Image.Image, size: int) -> Image.Image:
    factor = size // art.width
    if factor >= 2:
        scaled = art.resize((art.width * factor, art.height * factor), Image.Resampling.NEAREST)
        out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
        out.paste(scaled, ((size - scaled.width) // 2, (size - scaled.height) // 2))
        return out
    if 2 * size >= art.width:
        return art.resize((size, size), Image.Resampling.NEAREST)
    master = art.resize((art.width * MASTER_SCALE, art.height * MASTER_SCALE), Image.Resampling.NEAREST)
    return master.convert("RGBa").resize((size, size), Image.Resampling.BOX).convert("RGBA")


def ico_entries(data: bytes) -> list[tuple[int, int, bytes]]:
    """``(width, height, payload)`` per ICONDIRENTRY (0 in the header means 256)."""
    reserved, kind, count = struct.unpack_from("<HHH", data, 0)
    if (reserved, kind) != (0, 1):
        raise SystemExit("not an ICO file")
    entries = []
    for i in range(count):
        w, h, _colors, _res, _planes, _bpp, size, offset = struct.unpack_from("<BBBBHHII", data, 6 + 16 * i)
        entries.append((w or 256, h or 256, data[offset:offset + size]))
    return entries


def make(sheet: Path, ico_path: Path, png_path: Path) -> None:
    art = source_art(sheet)
    frames = {size: render(art, size) for size in ICO_SIZES}
    biggest = frames[max(ICO_SIZES)]
    others = [frames[s] for s in ICO_SIZES if s != max(ICO_SIZES)]
    buf = io.BytesIO()
    biggest.save(buf, format="ICO", sizes=[(s, s) for s in ICO_SIZES],
                 append_images=others, bitmap_format="png")
    data = buf.getvalue()

    entries = ico_entries(data)
    got = sorted(w for w, _h, _p in entries)
    if got != sorted(ICO_SIZES):
        raise SystemExit(f"ICO holds sizes {got}, expected {sorted(ICO_SIZES)}")
    for w, _h, payload in entries:
        if not payload.startswith(PNG_SIGNATURE):
            raise SystemExit(f"{w}px ICO entry is not PNG-compressed")

    ico_path.parent.mkdir(parents=True, exist_ok=True)
    ico_path.write_bytes(data)
    frames_png = io.BytesIO()
    frames[PNG_SIZE].save(frames_png, format="PNG", optimize=True)
    png_path.write_bytes(frames_png.getvalue())

    print(f"art {art.width}x{art.height} (row={ROW} col={COL}, {PAD_FRACTION:.0%} pad)")
    for w, h, payload in sorted(entries):
        print(f"  {w:>3}x{h:<3} PNG {len(payload):>6} B")
    print(f"wrote {ico_path} ({len(data)} B) and {png_path} ({len(frames_png.getvalue())} B)")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sheet", type=Path, default=ASSETS / "sprites" / "idle.png")
    parser.add_argument("--ico", type=Path, default=ASSETS / "rocky.ico")
    parser.add_argument("--png", type=Path, default=ASSETS / "rocky_icon.png")
    args = parser.parse_args(argv)
    make(args.sheet, args.ico, args.png)
    return 0


if __name__ == "__main__":
    sys.exit(main())
