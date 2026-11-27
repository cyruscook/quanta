"""Rasterize the hand-traced face and neck of the NASA S99-00858 reference."""

from pathlib import Path

from PIL import Image, ImageDraw


# The outline was traced on the 256 × 320 source image used to generate the
# Bayer fixture. Coordinates are pixel indices in that unoriented active area.
outline = [
    (90, 61), (94, 58), (109, 60), (124, 63), (129, 67), (131, 78),
    (134, 83), (132, 88), (130, 94), (126, 99), (126, 112), (117, 114),
    (98, 112), (92, 109), (90, 96), (89, 84), (84, 81), (89, 75),
]
mask = Image.new("L", (256, 320))
ImageDraw.Draw(mask).polygon(outline, fill=255)
mask.save(Path(__file__).with_name("portrait-face-reference.png"))
