#!/usr/bin/env python3
"""Turn a product photo on a white background into a device image for
About This PC: the white made transparent (edges matted, not just keyed),
the display cut out so the window can show the wallpaper through it, and
the result cropped and scaled down. Prints the [device] config lines,
with the screen's rectangle in the output image's pixels.

    tools/device-cutout.py PHOTO OUT.png --screen X,Y,W,H [--radius R]
                           [--width 800] [--white 248] [--crop X0,Y0,X1,Y1]
                           [--floor Y [--floor-light 140]]

--screen is the display's rectangle in the photo's pixels (fractions
allowed), --radius its corner radius. Anything outside --crop (default:
the photo) is dropped first, e.g. a logo in a corner. --floor drops the
light pixels from row Y down: the grey strip a studio floor leaves under a
device, which would show as a pale line on dark glass. Needs numpy and
Pillow (python-pillow); AVIF input needs Pillow's AVIF plugin, or convert
it first: magick photo.avif photo.png.
"""

import argparse
import sys

import numpy as np
from PIL import Image


def shift(a, dy, dx, fill):
    out = np.full_like(a, fill)
    h, w = a.shape[:2]
    ys, yd = (slice(dy, h), slice(0, h - dy)) if dy >= 0 else (slice(0, h + dy), slice(-dy, h))
    xs, xd = (slice(dx, w), slice(0, w - dx)) if dx >= 0 else (slice(0, w + dx), slice(-dx, w))
    out[ys, xs] = a[yd, xd]
    return out


def erode(mask, n):
    for _ in range(n):
        m = mask.copy()
        for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            m &= shift(mask, dy, dx, False)
        mask = m
    return mask


def dilate(mask, n):
    for _ in range(n):
        m = mask.copy()
        for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            m |= shift(mask, dy, dx, False)
        mask = m
    return mask


def rounded_rect_coverage(h, w, x, y, rw, rh, r, ss=4):
    """Coverage (0..1) of a rounded rectangle, supersampled ss x ss."""
    cov = np.zeros((h, w), np.float32)
    x0, y0 = int(np.floor(x)) - 1, int(np.floor(y)) - 1
    x1, y1 = int(np.ceil(x + rw)) + 1, int(np.ceil(y + rh)) + 1
    yy, xx = np.mgrid[y0:y1, x0:x1].astype(np.float32)
    acc = np.zeros_like(xx)
    for sy in range(ss):
        for sx in range(ss):
            px = xx + (sx + 0.5) / ss
            py = yy + (sy + 0.5) / ss
            qx = np.maximum(np.maximum(x + r - px, px - (x + rw - r)), 0)
            qy = np.maximum(np.maximum(y + r - py, py - (y + rh - r)), 0)
            inside = (px >= x) & (px <= x + rw) & (py >= y) & (py <= y + rh) & (qx * qx + qy * qy <= r * r)
            acc += inside
    cov[max(y0, 0):y1, max(x0, 0):x1] = (acc / (ss * ss))[max(-y0, 0):, max(-x0, 0):][: h - max(y0, 0), : w - max(x0, 0)]
    return cov


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("photo")
    ap.add_argument("out")
    ap.add_argument("--screen", required=True)
    ap.add_argument("--radius", type=float, default=0.0)
    ap.add_argument("--width", type=int, default=800)
    ap.add_argument("--white", type=int, default=248, help="min channel counted as background")
    ap.add_argument("--crop", default="")
    ap.add_argument("--floor", type=int, default=-1, help="first row of the floor strip under the device")
    ap.add_argument("--floor-light", type=int, default=140, help="min channel at or above which a floor pixel goes")
    a = ap.parse_args()
    sx, sy, sw, sh = (float(v) for v in a.screen.split(","))

    img = np.asarray(Image.open(a.photo).convert("RGB")).astype(np.float32)
    h, w, _ = img.shape
    keep = np.ones((h, w), bool)
    if a.crop:
        cx0, cy0, cx1, cy1 = (int(v) for v in a.crop.split(","))
        keep[:] = False
        keep[cy0:cy1, cx0:cx1] = True

    # Background: near-white outside the screen (white inside the screen
    # is the screen's own content, and goes with the hole anyway).
    screen = rounded_rect_coverage(h, w, sx, sy, sw, sh, a.radius)
    white = img.min(axis=2) >= a.white
    floor = np.zeros((h, w), bool)
    if a.floor >= 0:
        floor[a.floor:, :] = img[a.floor:, :].min(axis=2) >= a.floor_light
    bg = (white & (screen < 1)) | ~keep | floor
    obj = ~bg

    # Matting in a band round the silhouette: alpha from how far a pixel
    # is from white towards the nearby solid colour, C = a F + (1 - a) W.
    core = erode(obj, 3)
    band = dilate(obj, 2) & ~core & keep
    fg = np.where(core[..., None], img, 0.0)
    known = core.copy()
    for _ in range(6):  # carry the solid colours outwards into the band
        acc = np.zeros_like(fg)
        n = np.zeros((h, w), np.float32)
        for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)):
            k = shift(known, dy, dx, False)
            acc += np.where(k[..., None], shift(fg, dy, dx, 0.0), 0.0)
            n += k
        new = ~known & (n > 0)
        fg[new] = acc[new] / n[new][:, None]
        known |= new
    W = 255.0
    d_c = W - img
    d_f = W - fg
    denom = (d_f * d_f).sum(axis=2)
    alpha = np.where(denom > 300.0, (d_c * d_f).sum(axis=2) / np.maximum(denom, 1e-6), (img.min(axis=2) < a.white).astype(np.float32))
    alpha = np.clip(alpha, 0.0, 1.0)
    alpha = np.where(core, 1.0, np.where(band, alpha, 0.0)).astype(np.float32)
    alpha[floor] = 0.0
    colour = np.where(band[..., None], fg, img)

    # The display: cut out. Pixels the hole only partly covers keep the
    # bezel's colour from just outside it, not the old screen's (which
    # would leave a light hairline round the hole).
    edge = (screen > 0) & (screen < 1)
    known = screen <= 0
    near = np.where(known[..., None], colour, 0.0)
    for _ in range(3):
        acc = np.zeros_like(near)
        n = np.zeros((h, w), np.float32)
        for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            k = shift(known, dy, dx, False)
            acc += np.where(k[..., None], shift(near, dy, dx, 0.0), 0.0)
            n += k
        new = ~known & (n > 0)
        near[new] = acc[new] / n[new][:, None]
        known |= new
    colour = np.where(edge[..., None], near, colour)
    alpha *= 1.0 - screen

    # Crop to what is left, a couple of pixels of margin.
    ys, xs = np.where(alpha > 0.002)
    x0, y0 = max(xs.min() - 2, 0), max(ys.min() - 2, 0)
    x1, y1 = min(xs.max() + 3, w), min(ys.max() + 3, h)
    alpha = alpha[y0:y1, x0:x1]
    colour = colour[y0:y1, x0:x1]
    premul = np.concatenate([colour * alpha[..., None], alpha[..., None] * 255.0], axis=2)

    # Scale down, premultiplied, by area (Pillow's box filter).
    ow = min(a.width, x1 - x0)
    k = ow / (x1 - x0)
    oh = round((y1 - y0) * k)
    chans = [Image.fromarray(premul[..., c].astype(np.float32), "F").resize((ow, oh), Image.BOX) for c in range(4)]
    p = np.stack([np.asarray(c) for c in chans], axis=2)
    al = p[..., 3:4] / 255.0
    rgb = np.where(al > 0, p[..., :3] / np.maximum(al, 1e-6), 0.0)
    out = np.concatenate([np.clip(rgb, 0, 255), np.clip(p[..., 3:4], 0, 255)], axis=2).round().astype(np.uint8)
    Image.fromarray(out, "RGBA").save(a.out, optimize=True)

    r = lambda v: f"{v:.2f}".rstrip("0").rstrip(".")
    print(f"# {a.out}: {ow} x {oh}", file=sys.stderr)
    print("[device]")
    print(f'image = "{a.out}"')
    print(f"screen_rect = [{r((sx - x0) * k)}, {r((sy - y0) * k)}, {r(sw * k)}, {r(sh * k)}]")
    print(f"screen_radius = {r(a.radius * k)}")


if __name__ == "__main__":
    main()
