# EpochBrawl sprite atlas builder. Assets: All rights reserved (see ASSETS-LICENSE.md).
# Run inside Blender: exec(compile(open(PATH).read(), PATH, "exec"), {"ROOT": <repo root>})
# Builds each frame out of boxes in its own scene, renders it with Workbench, and packs the atlas.
# Atlas: 32x32 cells, 8 columns x 10 rows. Magenta parts take the team colour in the game.
import math
import os
import random
import struct
import tempfile

import bpy
import numpy as np

CELL, COLS, ROWS = 32, 8, 10
SCENE = "EpochBrawlSprites"


def linear(c):
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def material(hex_rgb):
    name = "eb_" + hex_rgb
    mat = bpy.data.materials.get(name)
    if mat is None:
        mat = bpy.data.materials.new(name)
        rgb = [int(hex_rgb[i:i + 2], 16) / 255 for i in (0, 2, 4)]
        mat.diffuse_color = (*[linear(c) for c in rgb], 1.0)
    return mat


TEAM, TEAM_DARK = "ff00ff", "b300b3"
SKIN, SKIN_DARK, EYE = "f2c29b", "c9906b", "2b1d22"
STEEL, STEEL_DARK, GOLD = "cfd8e3", "8592a6", "e0b33c"
WOOD, WOOD_DARK, LEATHER = "9a6537", "6b4426", "7d5233"
BLACK, DARK, WHITE = "23212b", "3b3846", "f2f0e6"
GREEN, GREEN_DARK, GEM = "4f8a3c", "35632a", "6ff08a"
HORSE, HORSE_DARK, MANE = "8a5a34", "6a4226", "3d2a1c"

BOX = None


def scene():
    old = bpy.data.scenes.get(SCENE)
    if old:
        for obj in list(old.collection.objects):
            bpy.data.objects.remove(obj, do_unlink=True)
        bpy.data.scenes.remove(old)
    sc = bpy.data.scenes.new(SCENE)
    sc.render.engine = "BLENDER_WORKBENCH"
    sc.render.resolution_x = sc.render.resolution_y = CELL
    sc.render.resolution_percentage = 100
    sc.render.film_transparent = True
    sc.render.image_settings.file_format = "PNG"
    sc.render.image_settings.color_mode = "RGBA"
    sc.view_settings.view_transform = "Standard"
    sc.display.render_aa = "OFF"
    sc.display.shading.light = "FLAT"
    sc.display.shading.color_type = "MATERIAL"
    cam_data = bpy.data.cameras.new("eb_cam")
    cam_data.type = "ORTHO"
    cam_data.ortho_scale = CELL
    cam = bpy.data.objects.new("eb_cam", cam_data)
    cam.location = (0, -200, CELL / 2)
    cam.rotation_euler = (math.pi / 2, 0, 0)
    sc.collection.objects.link(cam)
    sc.camera = cam
    return sc


def box_mesh(hex_rgb):
    name = "eb_box_" + hex_rgb
    mesh = bpy.data.meshes.get(name)
    if mesh is None:
        mesh = bpy.data.meshes.new(name)
        v = [(x, y, z) for x in (0, 1) for y in (0, 1) for z in (0, 1)]
        f = [(0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)]
        mesh.from_pydata(v, [], f)
        mesh.materials.append(material(hex_rgb))
    return mesh


class Frame:
    def __init__(self, sc):
        self.sc = sc
        self.objects = []
        self.layer = 0

    def box(self, x, z, w, h, color, layer=None):
        """A box in pixel units: x from the centre line, z up from the feet. Later boxes are nearer."""
        if layer is None:
            self.layer += 1
            layer = self.layer
        obj = bpy.data.objects.new("eb_part", box_mesh(color))
        obj.location = (x, -layer * 0.1, z)
        obj.scale = (w, 0.05, h)
        self.sc.collection.objects.link(obj)
        self.objects.append(obj)

    def line(self, x0, z0, x1, z1, color, thick=1):
        steps = int(max(abs(x1 - x0), abs(z1 - z0))) + 1
        self.layer += 1
        for i in range(steps + 1):
            t = i / steps
            self.box(round(x0 + (x1 - x0) * t), round(z0 + (z1 - z0) * t), thick, thick, color, self.layer)

    def disc(self, cx, cz, r, color):
        self.layer += 1
        for dz in range(-int(r), int(r) + 1):
            half = int((r * r - dz * dz) ** 0.5 + 0.35)
            self.box(cx - half, cz + dz, half * 2 + 1, 1, color, self.layer)

    def clear(self):
        for obj in self.objects:
            bpy.data.objects.remove(obj, do_unlink=True)
        self.objects = []


# Frame index: 0 idle, 1 walk A, 2 walk B, 3 attack.
def legs(f, i, front, back):
    spread = {1: 2, 2: -2}.get(i, 0)
    if i == 3:
        spread = 2
    f.box(-4 - spread, 1, 3, 7, back)
    f.box(1 + spread, 1, 3, 7, front)
    f.box(-4 - spread, 1, 4, 2, DARK)
    f.box(1 + spread, 1, 4, 2, DARK)


def body(f, i, torso, trim, bob):
    f.box(-5, 8 + bob, 9, 9, torso)
    f.box(-5, 8 + bob, 9, 2, trim)


def head(f, bob, skin=SKIN):
    f.box(-4, 17 + bob, 8, 8, skin)
    f.box(2, 20 + bob, 1, 2, EYE)


def arm(f, i, bob, sleeve, hand=SKIN):
    """Returns the hand position."""
    if i == 3:
        f.box(0, 12 + bob, 7, 3, sleeve)
        f.box(7, 12 + bob, 2, 3, hand)
        return 8, 13 + bob
    f.box(-1, 9 + bob, 3, 7, sleeve)
    f.box(-1, 8 + bob, 3, 2, hand)
    return 1, 9 + bob


def bob_of(i):
    return 1 if i in (1, 2) else 0


def swordsman(f, i):
    b = bob_of(i)
    legs(f, i, STEEL_DARK, DARK)
    body(f, i, TEAM, TEAM_DARK, b)
    head(f, b)
    f.box(-5, 22 + b, 10, 4, STEEL)
    f.box(-5, 18 + b, 3, 5, STEEL)
    f.box(-1, 26 + b, 3, 2, TEAM)
    hx, hz = arm(f, i, b, STEEL_DARK)
    if i == 3:
        f.box(hx, hz - 2, 2, 5, GOLD)
        f.box(hx + 2, hz - 1, 6, 2, STEEL)
    else:
        f.box(hx - 1, hz, 5, 2, GOLD)
        f.line(hx + 2, hz + 2, hx + 6, hz + 12, STEEL, 2)


def spear(f, i):
    b = bob_of(i)
    legs(f, i, STEEL_DARK, DARK)
    body(f, i, TEAM, TEAM_DARK, b)
    head(f, b)
    f.box(-5, 22 + b, 10, 4, GOLD)
    f.box(-6, 26 + b, 9, 3, TEAM)
    if i == 3:
        f.line(-6, 13 + b, 15, 13 + b, WOOD)
        f.box(13, 12 + b, 3, 3, STEEL)
    else:
        f.line(-7, 2, -7, 28, WOOD)
        f.box(-8, 28, 3, 3, STEEL)
    x = 5 if i == 3 else 4
    f.disc(x, 12 + b, 6, STEEL_DARK)
    f.disc(x, 12 + b, 4.5, TEAM)
    f.disc(x, 12 + b, 1.5, GOLD)


def archer(f, i):
    b = bob_of(i)
    f.box(-8, 10 + b, 3, 9, LEATHER)
    f.box(-8, 19 + b, 3, 3, WHITE)
    legs(f, i, LEATHER, WOOD_DARK)
    body(f, i, TEAM, GREEN_DARK, b)
    head(f, b)
    f.box(-5, 22 + b, 10, 4, GREEN)
    f.box(-5, 17 + b, 3, 6, GREEN)
    f.box(-3, 26 + b, 5, 1, GREEN_DARK)
    hx, hz = arm(f, i, b, GREEN)
    x = hx + 2 if i == 3 else hx + 4
    z = hz if i == 3 else hz + 4
    f.line(x - 3, z + 8, x, z + 4, WOOD, 2)
    f.line(x, z + 4, x, z - 4, WOOD, 2)
    f.line(x, z - 4, x - 3, z - 8, WOOD, 2)
    if i == 3:
        f.line(x - 3, z + 8, x - 8, z, WHITE)
        f.line(x - 8, z, x - 3, z - 7, WHITE)
        f.line(x - 8, z, x + 4, z, WOOD_DARK)
    else:
        f.line(x - 3, z + 8, x - 3, z - 7, WHITE)


def musketeer(f, i):
    b = bob_of(i)
    legs(f, i, WHITE, DARK)
    body(f, i, TEAM, GOLD, b)
    head(f, b)
    f.box(-4, 16 + b, 3, 4, MANE)
    f.box(-7, 23 + b, 14, 2, BLACK)
    f.box(-4, 25 + b, 8, 3, BLACK)
    f.line(-4, 27 + b, -9, 30 + b, WHITE, 2)
    hx, hz = arm(f, i, b, TEAM_DARK)
    if i == 3:
        f.box(-3, hz - 1, 8, 3, WOOD)
        f.box(5, hz, 11, 2, STEEL_DARK)
        f.box(-5, hz - 3, 4, 3, WOOD_DARK)
    else:
        f.line(hx - 4, hz - 4, hx + 1, hz + 3, WOOD, 2)
        f.line(hx + 1, hz + 3, hx + 6, hz + 12, STEEL_DARK, 2)


def cavalry(f, i):
    gallop = {1: 2, 2: -2, 3: 3}.get(i, 0)
    b = bob_of(i)
    f.box(-10 - gallop, 1, 2, 6, HORSE_DARK)
    f.box(5 + gallop, 1, 2, 6, HORSE_DARK)
    f.line(-11, 11 + b, -15, 6 + b, MANE, 2)
    f.box(-11, 6 + b, 19, 7, HORSE)
    f.box(-7 + gallop, 1, 2, 6, HORSE)
    f.box(8 - gallop, 1, 2, 6, HORSE)
    f.box(5, 10 + b, 5, 8, HORSE)
    f.box(7, 15 + b, 8, 5, HORSE)
    f.box(11, 17 + b, 1, 1, EYE)
    f.box(6, 20 + b, 2, 3, HORSE_DARK)
    f.box(4, 12 + b, 2, 8, MANE)
    f.box(-6, 11 + b, 8, 3, TEAM_DARK)
    f.box(-6, 14 + b, 7, 7, TEAM)
    f.box(-3, 8 + b, 3, 7, STEEL_DARK)
    f.box(-6, 21 + b, 6, 5, SKIN)
    f.box(-2, 23 + b, 1, 2, EYE)
    f.box(-7, 25 + b, 8, 3, STEEL)
    f.box(-4, 28 + b, 3, 2, TEAM)
    if i == 3:
        f.box(-3, 17 + b, 6, 2, TEAM_DARK)
        f.box(3, 17 + b, 12, 2, STEEL)
    else:
        f.box(-3, 16 + b, 4, 2, TEAM_DARK)
        f.line(1, 18 + b, 5, 28 + b, STEEL, 2)


def ninja(f, i):
    b = bob_of(i) - (1 if i == 3 else 0)
    legs(f, i, DARK, BLACK)
    body(f, i, BLACK, TEAM, b)
    f.box(-4, 17 + b, 8, 8, BLACK)
    f.box(-2, 20 + b, 6, 2, SKIN)
    f.box(2, 20 + b, 1, 2, EYE)
    f.box(-5, 22 + b, 10, 2, TEAM)
    f.line(-5, 23 + b, -11, 20 + b - bob_of(i) * 3, TEAM, 2)
    f.line(-8, 8 + b, -2, 20 + b, STEEL_DARK)
    hx, hz = arm(f, i, b, DARK)
    f.box(hx, hz - 1, 5, 1, STEEL)
    f.box(hx + 2, hz - 3, 1, 5, STEEL)


def healer(f, i):
    b = bob_of(i)
    spread = {1: 1, 2: -1}.get(i, 0)
    f.box(-4 - spread, 1, 3, 3, LEATHER)
    f.box(1 + spread, 1, 3, 3, LEATHER)
    f.box(-6, 3 + b, 11, 7, WHITE)
    f.box(-5, 10 + b, 9, 7, WHITE)
    f.box(-1, 3 + b, 3, 14, TEAM)
    head(f, b)
    f.box(-5, 22 + b, 10, 4, WHITE)
    f.box(-5, 15 + b, 3, 8, WHITE)
    f.box(-5, 22 + b, 10, 1, TEAM)
    hx, hz = arm(f, i, b, WHITE)
    top = (hx + 5, hz + 14) if i == 3 else (hx + 3, hz + 13)
    f.line(hx + 1, hz - 8, top[0], top[1], WOOD, 2)
    f.disc(top[0] + 1, top[1] + 2, 2.5 if i == 3 else 2, GEM)


def bomber(f, i):
    b = bob_of(i)
    legs(f, i, LEATHER, WOOD_DARK)
    f.box(-6, 8 + b, 11, 9, TEAM)
    f.box(-3, 8 + b, 7, 7, LEATHER)
    f.box(-4, 17 + b, 8, 7, SKIN)
    f.box(-5, 17 + b, 9, 3, MANE)
    f.box(-5, 23 + b, 10, 3, LEATHER)
    f.box(0, 21 + b, 4, 2, STEEL_DARK)
    f.box(2, 21 + b, 1, 2, GEM)
    if i == 3:
        f.box(-2, 15 + b, 3, 7, TEAM_DARK)
        f.box(-1, 21 + b, 4, 3, SKIN)
        bx, bz = 4, 27 + b
    else:
        hx, hz = arm(f, i, b, TEAM_DARK)
        bx, bz = hx + 5, hz + 1
    f.disc(bx, bz, 3.5, BLACK)
    f.box(bx - 2, bz + 1, 2, 2, DARK)
    f.line(bx + 1, bz + 4, bx + 3, bz + 5, WOOD)
    f.box(bx + 3, bz + 5, 2, 2, "ffd23f")


def slash(f, i):
    start, end = [(80, 20), (50, -30), (10, -70)][i]
    for step in range(18):
        a = math.radians(start + (end - start) * step / 17)
        for r, color in ((12, "ffffff"), (11, "ffffff" if step > 6 else "a9e4ff"), (9, "a9e4ff")):
            if r == 9 and step < 8:
                continue
            f.box(round(-4 + r * math.cos(a)), round(16 + r * math.sin(a)), 2, 2, color, 1)


def muzzle(f, i):
    size = (9, 6)[i]
    for k in range(8):
        a = k * math.pi / 4
        length = size if k % 2 == 0 else size * 0.55
        f.line(0, 16, round(length * math.cos(a)), round(16 + length * math.sin(a)), "ff8a1f", 2)
    f.disc(0, 16, size * 0.45, "ffd23f")
    f.disc(0, 16, size * 0.2, "fff7d6")


def arrow(f, _):
    f.box(-9, 15, 16, 2, WOOD)
    f.box(7, 14, 3, 4, STEEL)
    f.box(10, 15, 2, 2, STEEL)
    f.box(-11, 17, 5, 2, WHITE)
    f.box(-11, 13, 5, 2, WHITE)


def shuriken(f, _):
    f.box(-7, 15, 14, 2, STEEL)
    f.box(-1, 9, 2, 14, STEEL)
    f.box(-3, 13, 6, 6, STEEL_DARK)
    f.box(-1, 15, 2, 2, EYE)


def bomb(f, _):
    f.disc(0, 14, 6, BLACK)
    f.box(-3, 16, 3, 3, DARK)
    f.line(2, 20, 5, 23, WOOD)
    f.box(5, 23, 3, 3, "ffd23f")


def explosion(f, i):
    rng = random.Random(7)
    spread = [4, 7, 10, 12, 13][i]
    palettes = [["fff7d6", "ffd23f"], ["ffd23f", "ff8a1f", "fff7d6"], ["ff8a1f", "d9461f", "ffd23f"],
                ["d9461f", "6b5a5a", "ff8a1f"], ["6b5a5a", "8d8189"]]
    count = [5, 12, 18, 16, 9][i]
    for _ in range(count):
        a = rng.random() * math.tau
        d = rng.random() ** 0.5 * spread
        r = rng.uniform(1.5, [4.5, 5, 4.5, 3.5, 2.5][i])
        f.disc(round(d * math.cos(a)), round(15 + d * math.sin(a)), r, rng.choice(palettes[i]))
    if i < 2:
        f.disc(0, 15, 3 + i, "fff7d6")


def heal(f, i):
    for x, z, s in [(-7, 8, 2), (5, 12, 3), (-1, 18, 2)]:
        z += i * 4
        f.box(x - s, z, s * 2 + 2, 2, GEM)
        f.box(x, z - s, 2, s * 2 + 2, GEM)
        f.box(x, z, 2, 2, "e9ffe9")


def read_pixels(path):
    img = bpy.data.images.load(path)
    px = np.empty(CELL * CELL * 4, dtype=np.float32)
    img.pixels.foreach_get(px)
    bpy.data.images.remove(img)
    return px.reshape(CELL, CELL, 4)[::-1].copy()  # top row first


def outline(cell):
    solid = cell[:, :, 3] > 0.5
    near = np.zeros_like(solid)
    near[1:, :] |= solid[:-1, :]
    near[:-1, :] |= solid[1:, :]
    near[:, 1:] |= solid[:, :-1]
    near[:, :-1] |= solid[:, 1:]
    cell[near & ~solid] = (0.09, 0.06, 0.11, 1.0)
    return cell


def strip_metadata(path):
    """Keep only the chunks needed to decode, so nothing about this machine ships."""
    with open(path, "rb") as file:
        data = file.read()
    kept, at = data[:8], 8
    while at < len(data):
        size = struct.unpack(">I", data[at:at + 4])[0] + 12
        if data[at + 4:at + 8] in (b"IHDR", b"IDAT", b"IEND"):
            kept += data[at:at + size]
        at += size
    with open(path, "wb") as file:
        file.write(kept)


def build(root):
    sc = scene()
    frame = Frame(sc)
    tmp = tempfile.mkdtemp(prefix="eb_sprites_")
    atlas = np.zeros((CELL * ROWS, CELL * COLS, 4), dtype=np.float32)

    cells = []
    for row, draw in enumerate([swordsman, spear, archer, musketeer, cavalry, ninja, healer, bomber]):
        cells += [(row, col, draw, col, True) for col in range(4)]
    cells += [(8, i, slash, i, False) for i in range(3)]
    cells += [(8, 3 + i, muzzle, i, False) for i in range(2)]
    cells += [(8, 5, arrow, 0, True), (8, 6, shuriken, 0, True), (8, 7, bomb, 0, True)]
    cells += [(9, i, explosion, i, False) for i in range(5)]
    cells += [(9, 5 + i, heal, i, False) for i in range(3)]

    for row, col, draw, index, lined in cells:
        draw(frame, index)
        sc.render.filepath = os.path.join(tmp, f"{row}_{col}.png")
        bpy.ops.render.render(write_still=True, scene=sc.name)
        cell = read_pixels(sc.render.filepath)
        os.remove(sc.render.filepath)
        if lined:
            cell = outline(cell)
        atlas[row * CELL:(row + 1) * CELL, col * CELL:(col + 1) * CELL] = cell
        frame.clear()
    os.rmdir(tmp)

    out = bpy.data.images.new("eb_atlas", CELL * COLS, CELL * ROWS, alpha=True)
    out.pixels.foreach_set(atlas[::-1].astype(np.float32).ravel())
    out.filepath_raw = os.path.join(root, "assets", "graphics", "atlas.png")
    out.file_format = "PNG"
    out.save()
    path = out.filepath_raw
    bpy.data.images.remove(out)
    strip_metadata(path)
    return len(cells)


result = {"cells": build(ROOT)}
