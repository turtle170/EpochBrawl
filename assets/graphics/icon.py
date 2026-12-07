# Builds the app icon (icon.png and icon.ico) from the fighter atlas. Run inside Blender:
#   exec(compile(open(path).read(), "icon.py", "exec"), {"ROOT": repo})
import struct
import zlib

import bpy
import numpy as np

OUT = ROOT + "/assets/graphics/"
SIZE, MARGIN, RADIUS = 1024, 100, 185

source = bpy.data.images.load(OUT + "atlas.png", check_existing=False)
w, h = source.size
atlas = np.array(source.pixels[:], dtype=np.float32).reshape(h, w, 4)[::-1]  # top row first
bpy.data.images.remove(source)


def sprite(row, column, team, mirror):
    cell = atlas[row * 32:(row + 1) * 32, column * 32:(column + 1) * 32].copy()
    r, g, b = cell[..., 0], cell[..., 1], cell[..., 2]
    magenta = (g < 0.2) & (r > 0.2) & (np.abs(r - b) < 0.12)
    shade = np.clip(r * 1.15, 0, 1)
    for i in range(3):
        cell[..., i] = np.where(magenta, team[i] * shade, cell[..., i])
    return cell[:, ::-1] if mirror else cell


def paste(canvas, image, left, top, scale):
    big = np.repeat(np.repeat(image, scale, 0), scale, 1)
    region = canvas[top:top + big.shape[0], left:left + big.shape[1]]
    region[big[..., 3] > 0.5] = big[big[..., 3] > 0.5]


canvas = np.zeros((SIZE, SIZE, 4), dtype=np.float32)
canvas[:] = (0.11, 0.115, 0.165, 1)
# A tiled field across the lower part.
tile = 64
for ty in range(640, SIZE, tile):
    for tx in range(0, SIZE, tile):
        shade = 1.0 + 0.08 * (((tx * 7 + ty * 13) // tile) % 3 - 1)
        canvas[ty:ty + tile, tx:tx + tile, :3] = np.clip(np.array((0.34, 0.55, 0.27)) * shade, 0, 1)

paste(canvas, sprite(0, 3, (0.92, 0.25, 0.22), False), 92, 250, 17)
paste(canvas, sprite(1, 0, (0.25, 0.50, 0.95), True), 388, 250, 17)

# Rounded square, as macOS and Windows both show well.
yy, xx = np.mgrid[0:SIZE, 0:SIZE] + 0.5
inner = MARGIN + RADIUS
dx = np.maximum(np.maximum(inner - xx, xx - (SIZE - inner)), 0)
dy = np.maximum(np.maximum(inner - yy, yy - (SIZE - inner)), 0)
outside = np.hypot(dx, dy) - RADIUS
canvas[..., 3] = np.clip(0.5 - outside, 0, 1)


def png(pixels):
    data = (np.clip(pixels, 0, 1) * 255 + 0.5).astype(np.uint8)
    height, width = data.shape[:2]
    raw = b"".join(b"\0" + data[y].tobytes() for y in range(height))

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


open(OUT + "icon.png", "wb").write(png(canvas))
small = png(canvas.reshape(256, 4, 256, 4, 4).mean((1, 3)))
# An .ico holding one 256x256 PNG.
entry = struct.pack("<BBBBHHII", 0, 0, 0, 0, 1, 32, len(small), 22)
open(OUT + "icon.ico", "wb").write(struct.pack("<HHH", 0, 1, 1) + entry + small)
