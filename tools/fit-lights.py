#!/usr/bin/env python3
"""Fits the light-appearance traffic-light model to macOS screenshots.

Usage: fit-lights.py ACTIVE.png DISABLED.png [--cx 144,190,236] [--cy 108]

ACTIVE is a 2x screenshot of a window with all three lights live over a
white title bar (TextEdit), DISABLED one whose second light is disabled
(iPhone Mirroring Settings). --cx/--cy are the light centres in device
px; a centre sits on a pixel corner. Prints, per light, the gradient
stops, ring colour, glow colour and the shared ring and glow geometry
that src/paint/lights.rs and docs/light-traffic-lights.md use, with the
rms and max error of the fitted model against the screenshot.

Needs numpy and Pillow. The model here is the one face_on_light and
glow_on_light evaluate, pixel for pixel, at R = 14 device px (7 pt at 2x).
"""
import argparse
import math

import numpy as np
from PIL import Image

R = 14.0  # radius, device px at 2x
H = 24  # half the crop
KNOTS = np.array([0.08, 0.2, 0.35, 0.5, 0.65, 0.8, 0.92])
erfc = np.vectorize(math.erfc)


def load(path):
    """RGB and whether each pixel is opaque (outside the window the PNG is
    transparent: its shadow and rounded corners)."""
    rgba = np.asarray(Image.open(path).convert('RGBA')).astype(float) / 255.0
    return rgba[..., :3], rgba[..., 3] >= 1.0


def crop(img, cx, cy):
    sub = img[cy - H:cy + H, cx - H:cx + H]
    ys, xs = np.mgrid[cy - H:cy + H, cx - H:cx + H]
    return sub, xs + 0.5 - cx, ys + 0.5 - cy


def stops(sub, dx, dy):
    """The gradient: mean colour near the centre column at each knot."""
    d = np.hypot(dx, dy)
    t = (dy + R) / (2 * R)
    return np.array([sub[(np.abs(dx) <= 4) & (np.abs(t - k) < 0.04) & (d < R - 1.6)].mean(axis=0) for k in KNOTS])


def terms(p, st, dx, dy, glow):
    """The model, linear in the ring colour D and glow colour C:
    out = base + aD * D + aC * C over white."""
    e0, e1, fade, floor_top, floor_bottom, A, off, sigma, radius = p
    d = np.hypot(dx, dy)
    t = np.clip((dy + R) / (2 * R), 0, 1)
    inner = np.stack([np.interp(t, KNOTS, st[:, c]) for c in range(3)], axis=-1)
    band = np.clip(1 - (R - d - e0) / max(e1 - e0, 1e-3), 0, 1)
    angle = np.degrees(np.arctan2(np.abs(dy), np.abs(dx)))
    floor = np.where(dy < 0, floor_top, floor_bottom)
    k = (band * (floor + (1 - floor) * np.clip(1 - angle / max(fade, 1), 0, 1)))[..., None]
    cov = np.clip(R - d + 0.5, 0, 1)[..., None]
    if glow:
        dg = np.hypot(dx, dy - off)
        ag = (A * 0.5 * erfc((dg - radius) / (max(sigma, 0.05) * math.sqrt(2))))[..., None]
    else:
        ag = np.zeros_like(cov)
    base = cov * inner * (1 - k) + (1 - cov) * (1 - ag)
    return base, cov * k, (1 - cov) * ag


def solve(p, light):
    """Least-squares ring and glow colours for geometry p; the error."""
    sub, dx, dy, st, keep, glow = light
    base, aD, aC = terms(p, st, dx, dy, glow)
    D, C, err = np.zeros(3), np.zeros(3), 0.0
    for c in range(3):
        y = (sub[..., c] - base[..., c])[keep]
        X = np.stack([aD[..., 0][keep], aC[..., 0][keep]], axis=1)[:, :2 if glow else 1]
        sol = np.clip(np.linalg.lstsq(X, y, rcond=None)[0], 0, 1)
        D[c] = sol[0]
        C[c] = sol[1] if glow else 0
        err += ((X @ sol - y) ** 2).sum()
    return err, D, C


def nelder_mead(f, x0, step, iters):
    pts = [np.array(x0, float)] + [np.array(x0, float) + np.eye(len(x0))[i] * step[i] for i in range(len(x0))]
    vals = [f(x) for x in pts]
    for _ in range(iters):
        order = np.argsort(vals)
        pts, vals = [pts[i] for i in order], [vals[i] for i in order]
        c = np.mean(pts[:-1], axis=0)
        xr = c + (c - pts[-1])
        fr = f(xr)
        if fr < vals[0]:
            xe = c + 2 * (c - pts[-1])
            fe = f(xe)
            pts[-1], vals[-1] = (xe, fe) if fe < fr else (xr, fr)
        elif fr < vals[-2]:
            pts[-1], vals[-1] = xr, fr
        else:
            xc = c + 0.5 * (pts[-1] - c)
            fc = f(xc)
            if fc < vals[-1]:
                pts[-1], vals[-1] = xc, fc
            else:
                pts = [pts[0] + 0.5 * (q - pts[0]) for q in pts]
                vals = [f(q) for q in pts]
    i = int(np.argmin(vals))
    return pts[i]


def fit(lights, x0):
    f = lambda p: sum(solve(p, l)[0] for l in lights)
    p = nelder_mead(f, x0, [0.1, 0.2, 5, 0.04, 0.04, 0.02, 0.2, 0.2, 0.2], 1200)
    return nelder_mead(f, p, [0.05, 0.1, 2, 0.02, 0.02, 0.01, 0.1, 0.1, 0.1], 600)


def report(name, p, light):
    sub, dx, dy, st, keep, glow = light
    _, D, C = solve(p, light)
    base, aD, aC = terms(p, st, dx, dy, glow)
    err = (base + aD * D + aC * C - sub)[keep]
    rgb = lambda v: [round(float(x) * 255) for x in v]
    print(f'{name}: rms {np.sqrt((err ** 2).mean()) * 255:.2f}/255, max {np.abs(err).max() * 255:.0f}')
    print(f'  stops {[rgb(s) for s in st]}')
    print(f'  ring {rgb(D)}' + (f', glow {rgb(C)}' if glow else ''))


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('active')
    ap.add_argument('disabled')
    ap.add_argument('--cx', default='144,190,236')
    ap.add_argument('--cy', type=int, default=108)
    a = ap.parse_args()
    cxs = [int(v) for v in a.cx.split(',')]
    active, disabled = load(a.active), load(a.disabled)

    def light(img, cx, glow):
        rgb, opaque = img
        sub, dx, dy = crop(rgb, cx, a.cy)
        keep = opaque[a.cy - H:a.cy + H, cx - H:cx + H]
        return sub, dx, dy, stops(sub, dx, dy), keep, glow

    hues = [light(active, cx, True) for cx in cxs]
    p = fit(hues, [0.88, 1.77, 51, 0.08, 0.16, 0.19, 1.3, 1.45, 14.9])
    e0, e1, fade, ft, fb, A, off, sigma, radius = p
    print(f'hue ring: full {e0 / R:.4f} r, none {e1 / R:.4f} r, fade {fade:.1f} deg, floor top {ft:.3f}, bottom {fb:.3f}')
    print(f'glow: alpha {A:.3f}, offset {off / R:.4f} r, sigma {sigma / R:.4f} r, radius {radius / R:.4f} r')
    for name, l in zip(['red', 'yellow', 'green'], hues):
        report(name, p, l)
    muted = light(disabled, cxs[1], False)
    q = fit([muted], [0.91, 1.82, 63, 0.15, 0.22, 0.0, 0.0, 1.0, 14.0])
    print(f'disabled ring: full {q[0] / R:.4f} r, none {q[1] / R:.4f} r, fade {q[2]:.1f} deg, floor top {q[3]:.3f}, bottom {q[4]:.3f}')
    report('disabled', q, muted)


if __name__ == '__main__':
    main()
