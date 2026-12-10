# Light-appearance traffic lights

This is the spec and implementation of the traffic lights that About This
PC draws on light glass. They are macOS 27's light-appearance lights,
fitted pixel by pixel to its screenshots. The dark-appearance lights are a
different design: the Sierra Breeze Enhanced glass faces
(`drawMacSierraButtonFace` and `macGlass` in `breezebutton.cpp`). Kustom
Sierra Breeze Enhanced has no light-appearance version of those, so this
file is written to be ported there as well. The C++ below is
self-contained, and it has been checked against the same screenshots.

## Sources

The fit uses two 2x screenshots, each with a white title bar:

- `27-Golden-Gate-TextEdit.png`: all three lights live.
- `27-Golden-Gate-iPhone-Mirroring-Settings.png`: close live, minimise and
  zoom disabled.

Outside the window, both PNGs are transparent. Inside it, they are opaque.

Geometry measured off both shots (pt = 2 device px):

| | |
|---|---|
| Diameter | 14 pt (radius `r` = 7 pt) |
| Centres from the window's left edge | 16, 39, 62 pt (pitch 23 pt) |
| Centre from the window's top edge | 16 pt |
| Centre placement at 2x | on a pixel corner |

## Model

Every quantity below is per device pixel, evaluated at the pixel centre.
`x` and `y` are measured from the light's centre in logical units, with
`y` growing downward. `d = hypot(x, y)`, and `scale` is device px per
logical unit.

1. **Coverage.** `cov = clamp((r - d) * scale + 0.5, 0, 1)`.
2. **Gradient.** `t = clamp((y + r) / 2r, 0, 1)`, which is 0 at the top
   and 1 at the bottom. The colour is a piecewise-linear interpolation of
   seven stops at `t` = 0.08, 0.2, 0.35, 0.5, 0.65, 0.8 and 0.92. It is
   held flat beyond the first and last stop.
3. **Hover and press** (hues only). For `light` in -1..1 (1 hovered, -1
   pressed):
   - hovered: each channel gains `0.096 * light` (`HOVER_LIGHT` 0.16 x 0.6);
   - pressed: each channel is scaled by `1 + 0.08 * light`.

   This happens before the ring is applied.
4. **Ring.** A dark band just inside the edge, strongest at the sides.
   - `e = 1 - d / r` is the share of the radius in from the edge.
   - `band = clamp(1 - (e - full) / (none - full), 0, 1)`: 1 up to
     `full` in from the edge, 0 by `none`.
   - `angle` is the angle from the horizontal, 0..90 degrees.
   - `floor` is `floor_top` above the centre and `floor_bottom` below it.
   - `k = band * (floor + (1 - floor) * clamp(1 - angle / fade, 0, 1))`.
   - `colour += (ring - colour) * k`.
5. **Glow** (hues only). The light's colour spills softly onto the title
   bar, mostly below the light. It is the disc, `GLOW_RADIUS` radii wide
   and `GLOW_OFFSET` radii lower, blurred by a Gaussian of `GLOW_SIGMA`
   radii:
   - `dg = hypot(x, y - 0.0949 r)`
   - `a = 0.196 * 0.5 * erfc((dg - 1.0653 r) / (0.1054 r * sqrt 2))`
   - `glow = (glow_colour * a, a)`, premultiplied.

   Paint out to 1.5 `r` (`REACH`): by then the glow's alpha is below
   0.02%.
6. **Disabled** (and every light of an inactive window). The fitted
   colour is a grey over white, but the light itself is translucent:
   black, leaning slightly blue, at the alpha that darkens white to that
   grey.
   - `alpha = 1 - R`
   - premultiplied `(0, G - R, B - R, alpha)`
   - hover scales alpha and colour by `1 + 0.47 * light`, press by
     `1 + 0.25 * light`.

   Over glass, the backdrop then shows through, as it does on macOS.
7. **Compositing.** `out = face * cov + glow * (1 - face_alpha * cov)`.
   This puts the disc over its own glow; then draw `out` over the title
   bar.

8. **Glyph.** The screenshots show no glyphs, so their colour is chosen,
   not fitted. The shapes are SBE's (`glyph()` in `src/paint/lights.rs`),
   stroked with round caps.
   On light glass, a glyph is its light's ring colour made 5% darker
   (`ring * 0.95`), so it keeps the ring's tint: deep red, brown, green,
   or the disabled grey.
   - `colour += (ring * 0.95 - colour) * glyph`, where `glyph` is the
     glyph's coverage times its fade.
   - This happens after step 4 and before step 6. So a disabled light's
     glyph is the same see-through grey as its face, and it darkens with
     the ring when that light is hovered.

   On a dark title bar, a live light's glyph uses the same colours,
   replacing SBE's black at 0.5. The red face there is close to its
   glyph's tint, so the red glyph is darker still: x 0.85 while only the
   group is hovered, rising to x 0.95 as its own light lights up on
   hover. A muted light's glyph there stays white at 0.7, in keeping with
   its white glass.

## Glyph geometry

The glyphs share SBE's 18-unit button box, scaled by 7/9 about its
centre (9, 9). With the light's radius `r`, one unit is
`r / 7 * 7 / 9` logical px. The pen is `9 / 7 * 1.7` units wide, and
every stroke has round caps.

- **Close:** two strokes, (6, 6) to (12, 12) and (12, 6) to (6, 12). With
  the caps, they reach `3 sqrt 2 + pen / 2` units from the centre along
  each diagonal.
- **Minimise:** one horizontal stroke through the centre, measured end to
  end with the caps included:
  - 8.82 units on light glass;
  - 9.26 units on dark glass, which has no dark ring at the sides.

  Both are wider than SBE's 8, because the round caps make it read
  shorter.
- **Zoom:** two filled right triangles pointing apart, to the top left
  and the bottom right. This is SBE's unchecked maximise, mirrored.
  - Each has 6-unit legs.
  - The tips (right angles) sit at (5.3, 5.3) and (12.7, 12.7), on the
    diagonal through the centre. That is 0.3 units closer than SBE's
    (5, 5) and (13, 13).
  - Only the tips are rounded, by 0.8 units (`sd_tip_triangle`). The
    corners at each end of the long side stay sharp.

  About This PC never shows this glyph, because zoom is disabled.

`about-this-pc --render-lights OUT.png [--scale S]` draws every light in
every state:

- **Columns:** dark glass on the left, light glass on the right, each with
  close, minimise and zoom.
- **Rows, top to bottom:** at rest, group hovered (glyphs shown), hovered,
  pressed, inactive, inactive and hovered.

![Every light in every state](traffic-lights.png)

## Constants

Colours are sRGB 0-255, over white.

| | Red | Yellow | Green | Disabled |
|---|---|---|---|---|
| stop 0.08 | 254 111 101 | 252 186 42 | 96 207 41 | 245 246 248 |
| stop 0.2 | 253 111 101 | 252 188 42 | 102 208 51 | 242 242 246 |
| stop 0.35 | 251 113 104 | 253 192 42 | 112 210 66 | 239 240 241 |
| stop 0.5 | 250 125 116 | 254 200 52 | 129 214 89 | 241 242 245 |
| stop 0.65 | 248 135 128 | 254 207 63 | 146 219 111 | 244 245 247 |
| stop 0.8 | 247 142 135 | 255 212 68 | 156 222 124 | 245 246 248 |
| stop 0.92 | 247 140 132 | 255 211 66 | 154 221 121 | 244 245 247 |
| ring | 188 0 0 | 146 34 0 | 1 78 0 | 165 165 170 |
| glow | 249 119 111 | 247 182 104 | 133 197 106 | none |
| glyph (ring x 0.95) | 179 0 0 | 139 32 0 | 1 74 0 | 157 157 162 |

| Ring geometry | Hues | Disabled |
|---|---|---|
| full (share of r) | 0.063 | 0.0651 |
| none (share of r) | 0.1266 | 0.1303 |
| fade (degrees) | 51.2 | 63.4 |
| floor_top | 0.085 | 0.151 |
| floor_bottom | 0.157 | 0.225 |

Glow: alpha 0.196, offset 0.0949 r, sigma 0.1054 r, radius 1.0653 r.

The ring and glow geometry is shared by the three hues. Fitting it to
each hue separately barely helps: yellow's rms goes from 2.96 to
2.91/255, and green's from 2.70 to 2.67/255.

## Accuracy

The model was rendered at 2x (`r` = 7, `scale` = 2, centre on a pixel
corner) over white and compared with the screenshots over a 48 x 48 px
crop of each light:

| | rms /255 | max /255 |
|---|---|---|
| Red | 2.6 | 44 |
| Yellow | 2.9 | 43 |
| Green | 2.7 | 36 |
| Disabled | 1.3 | 8 |

The maximum errors come from one or two pixels at the far left and right
of the ring. There, macOS's ring is a darker, redder hairline (yellow's
outermost side pixel is `9e0a0a`) than a single blended colour can give.

## Implementations

- **Rust:** `src/paint/lights.rs`. The pieces are `face_on_light` (steps
  2-4, 6 and 8), `glow_on_light` (step 5), `paint` (steps 1 and 7) and the `ON_LIGHT_*` constants. In `src/scene.rs`,
  `widget_rects` widens the lights' repaint patch to `REACH` radii, so the
  base under the glow is restored before each hover frame.
- **Refit:** `tools/fit-lights.py ACTIVE.png DISABLED.png`. It re-derives
  every constant above from the screenshots, and needs numpy and Pillow.
  Run it on hover or pressed shots to fit those states, with `--cx` and
  `--cy` set to the light centres.

### C++ (for Kustom Sierra Breeze Enhanced)

`maclight.h` has plain float maths, with no Qt and nothing allocated per
pixel:

```cpp
// macOS 27 light-appearance traffic lights, fitted per pixel to 2x
// screenshots (see docs/light-traffic-lights.md in about-this-pc).
// Pure float maths, no Qt: call macLightPixel() per device pixel and
// composite the result (premultiplied RGBA, 0..1) over the title bar.
#pragma once
#include <algorithm>
#include <cmath>

namespace MacLight {

enum class Kind { Red, Yellow, Green, Disabled };

struct Ring { float full, none, fadeDeg, floorTop, floorBottom; };
struct Spec {
    unsigned char stops[7][3]; // sRGB over white, top to bottom
    unsigned char ring[3];
    bool glows;
    unsigned char glow[3];
    Ring geometry;
};

constexpr float Stops[7] = {0.08f, 0.2f, 0.35f, 0.5f, 0.65f, 0.8f, 0.92f};
constexpr Ring HueRing{0.063f, 0.1266f, 51.2f, 0.085f, 0.157f};
constexpr Spec Red{{{254, 111, 101}, {253, 111, 101}, {251, 113, 104}, {250, 125, 116}, {248, 135, 128}, {247, 142, 135}, {247, 140, 132}},
                   {188, 0, 0}, true, {249, 119, 111}, HueRing};
constexpr Spec Yellow{{{252, 186, 42}, {252, 188, 42}, {253, 192, 42}, {254, 200, 52}, {254, 207, 63}, {255, 212, 68}, {255, 211, 66}},
                      {146, 34, 0}, true, {247, 182, 104}, HueRing};
constexpr Spec Green{{{96, 207, 41}, {102, 208, 51}, {112, 210, 66}, {129, 214, 89}, {146, 219, 111}, {156, 222, 124}, {154, 221, 121}},
                     {1, 78, 0}, true, {133, 197, 106}, HueRing};
constexpr Spec Disabled{{{245, 246, 248}, {242, 242, 246}, {239, 240, 241}, {241, 242, 245}, {244, 245, 247}, {245, 246, 248}, {244, 245, 247}},
                        {165, 165, 170}, false, {0, 0, 0}, {0.0651f, 0.1303f, 63.4f, 0.151f, 0.225f}};

constexpr float GlowAlpha = 0.196f, GlowOffset = 0.0949f, GlowSigma = 0.1054f, GlowRadius = 1.0653f;
constexpr float Reach = 1.5f;      // paint out to this many radii (the glow)
constexpr float HoverLight = 0.16f * 0.6f, PressShade = 0.08f;
constexpr float DisabledHoverGain = 0.47f, DisabledPressGain = 0.25f;
constexpr float GlyphShade = 0.95f; // a glyph is its ring colour, 5% darker

inline const Spec &spec(Kind k)
{
    switch (k) {
    case Kind::Red: return Red;
    case Kind::Yellow: return Yellow;
    case Kind::Green: return Green;
    default: return Disabled;
    }
}

// Premultiplied RGBA of the light at a device pixel centre.
// x, y: from the light's centre, logical px (device px / dpr).
// r: radius, logical px.  dpr: device pixels per logical px.
// light: 0 at rest, 1 hovered, -1 pressed (animate between).
// glyph: the glyph's coverage of this pixel times its fade, 0..1.
inline void macLightPixel(Kind kind, float x, float y, float r, float dpr, float light, float glyph, float out[4])
{
    const Spec &s = spec(kind);
    const bool disabled = kind == Kind::Disabled;
    const float d = std::sqrt(x * x + y * y);
    const float cov = std::clamp((r - d) * dpr + 0.5f, 0.0f, 1.0f);

    // Glow: the disc GlowRadius radii wide, GlowOffset radii lower, blurred.
    float glow[4] = {0, 0, 0, 0};
    if (s.glows) {
        const float dy = y - GlowOffset * r;
        const float dg = std::sqrt(x * x + dy * dy);
        const float a = GlowAlpha * 0.5f * std::erfc((dg - GlowRadius * r) / (GlowSigma * r * float(M_SQRT2)));
        for (int c = 0; c < 3; ++c) glow[c] = s.glow[c] / 255.0f * a;
        glow[3] = a;
    }
    if (cov <= 0.0f) {
        std::copy(glow, glow + 4, out);
        return;
    }

    // Gradient down the disc.
    const float t = std::clamp((y + r) / (2 * r), 0.0f, 1.0f);
    int i = 0;
    while (i < 7 && Stops[i] < t) ++i;
    int a = i == 0 ? 0 : (i == 7 ? 6 : i - 1), b = i == 7 ? 6 : i;
    const float u = (a == b) ? 0.0f : (t - Stops[a]) / (Stops[b] - Stops[a]);
    float col[3];
    for (int c = 0; c < 3; ++c) col[c] = (s.stops[a][c] + (s.stops[b][c] - s.stops[a][c]) * u) / 255.0f;
    if (!disabled) {
        for (float &v : col) v = light < 0 ? v * (1 + PressShade * light) : std::min(1.0f, v + HoverLight * light);
    }

    // Ring: full near the edge, strongest at the sides.
    const Ring &g = s.geometry;
    const float e = 1.0f - d / r;
    const float band = std::clamp(1.0f - (e - g.full) / (g.none - g.full), 0.0f, 1.0f);
    const float angle = std::atan2(std::fabs(y), std::fabs(x)) * 180.0f / float(M_PI);
    const float floor = y < 0 ? g.floorTop : g.floorBottom;
    const float k = band * (floor + (1 - floor) * std::clamp(1.0f - angle / g.fadeDeg, 0.0f, 1.0f));
    for (int c = 0; c < 3; ++c) col[c] += (s.ring[c] / 255.0f - col[c]) * k;
    // The glyph, in the ring's colour: before the disabled grey turns
    // translucent, so the glyph is see-through grey too and darkens with it.
    for (int c = 0; c < 3; ++c) col[c] += (s.ring[c] / 255.0f * GlyphShade - col[c]) * glyph;

    float face[4];
    if (disabled) {
        // Grey over white, made translucent: black (leaning blue) at the
        // alpha that darkens white to it, so the title bar shows through.
        const float gain = light >= 0 ? 1 + DisabledHoverGain * light : 1 + DisabledPressGain * light;
        const float al = std::min(1.0f, (1 - col[0]) * gain);
        const float sc = al / std::max(1e-4f, 1 - col[0]);
        face[0] = 0;
        face[1] = std::max(0.0f, col[1] - col[0]) * sc;
        face[2] = std::max(0.0f, col[2] - col[0]) * sc;
        face[3] = al;
    } else {
        face[0] = col[0]; face[1] = col[1]; face[2] = col[2]; face[3] = 1;
    }
    // Disc (coverage-weighted) over its glow.
    const float rest = 1 - face[3] * cov;
    for (int c = 0; c < 4; ++c) out[c] = face[c] * cov + glow[c] * rest;
}

} // namespace MacLight
```

A Qt wrapper renders one light at the painter's device scale and draws it.
It stays crisp under `setupMacButtonPainter`'s scaling of the 18-unit box,
where the radius is 7. The glyph is stroked into an 8-bit mask in the
painter's own coordinates, and the mask feeds `macLightPixel`. This keeps
the disabled glyph translucent without any composition-mode tricks:

```cpp
#pragma once
#include "maclight.h"
#include <QImage>
#include <QPainter>
#include <QtMath>
#include <functional>

// Paints one light centred at `center` (painter units), radius `radius`
// (painter units: 7 in SBE's 18-unit button box). Renders at the painter's
// device scale, so it stays crisp under setupMacButtonPainter's transform.
// `drawGlyph`, if set, strokes the glyph in the painter's own coordinates
// (pen colour and composition are set up for it; set only the width); its
// coverage, times `glyphOpacity`, takes the ring's colour.
inline void paintMacLight(QPainter *painter, const QPointF &center, qreal radius, MacLight::Kind kind, qreal light,
                          const std::function<void(QPainter *)> &drawGlyph = {}, qreal glyphOpacity = 1.0)
{
    const qreal scale = qMax<qreal>(1.0, painter->deviceTransform().m11());
    const qreal reach = radius * (kind == MacLight::Kind::Disabled ? 1.0 : MacLight::Reach) + 1.0 / scale;
    const int size = qCeil(2 * reach * scale);
    const QPointF origin = center - QPointF(reach, reach);

    QImage mask;
    if (drawGlyph && glyphOpacity > 0) {
        mask = QImage(size, size, QImage::Format_Alpha8);
        mask.fill(0);
        QPainter m(&mask);
        m.setRenderHint(QPainter::Antialiasing);
        m.scale(scale, scale);
        m.translate(-origin);
        m.setPen(QPen(Qt::white, 1.0, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
        m.setBrush(Qt::white);
        drawGlyph(&m);
    }

    QImage image(size, size, QImage::Format_RGBA8888_Premultiplied);
    for (int y = 0; y < size; ++y) {
        auto *row = image.scanLine(y);
        const uchar *glyphRow = mask.isNull() ? nullptr : mask.constScanLine(y);
        for (int x = 0; x < size; ++x) {
            float o[4];
            const float glyph = glyphRow ? float(glyphRow[x] / 255.0 * glyphOpacity) : 0.0f;
            MacLight::macLightPixel(kind, float((x + 0.5) / scale - reach), float((y + 0.5) / scale - reach),
                                    float(radius), float(scale), float(light), glyph, o);
            for (int c = 0; c < 4; ++c)
                row[x * 4 + c] = uchar(qBound(0.0f, o[c], 1.0f) * 255.0f + 0.5f);
        }
    }
    image.setDevicePixelRatio(scale);
    painter->drawImage(origin, image);
}
```

The header and the wrapper were checked with Qt 6, by painting all four
lights through a `QPainter` scaled 2x onto a white `QImage`:

- **Faces:** they match the screenshots exactly as well as the Rust code
  does (the rms values above).
- **Glyphs:** with SBE's close cross drawn through `drawGlyph`, every
  light is within 0.8/255 rms of the Rust renderer.

Calling it with a glyph, in the button box's coordinates (unit
`u = 7/9`):

```cpp
const qreal u = 7.0 / 9.0;
paintMacLight(painter, c, 7, MacLight::Kind::Red, glassLight(), [c, u](QPainter *m) {
    QPen pen = m->pen();
    pen.setWidthF(9.0 / 7.0 * 1.7 * u);
    m->setPen(pen);
    m->drawLine(c + QPointF(-3, -3) * u, c + QPointF(3, 3) * u);
    m->drawLine(c + QPointF(3, -3) * u, c + QPointF(-3, 3) * u);
}, hoverProgress);
```

Notes for SBE:

- **Which title bars.** In `Button::paint()`, take this path for a light
  title bar (`qGray(titleBarColor.rgb()) > 128`) in the macSierra style
  with glass highlights on. Call `paintMacLight` in place of
  `drawMacSierraButtonFace`.
- **Disabled lights.** For a muted button (inactive window or disabled),
  pass `Kind::Disabled` and skip `whiteTint()`. The light is already the
  translucent grey, and `whiteTint()`'s white glass is the dark title
  bar's look.
- **`light`.** Pass `glassLight()`: 1 hovered, -1 pressed, animated in
  between.
- **Glow clipping.** The glow reaches 1.5 r (10.5 units) below the
  centre, but the button box ends at 9 units. Below 9 units the glow's
  alpha is under 2.5%, so clipping it at the box edge is barely visible.
  Turn off clipping for the face if the decoration's paint rect allows.
- **Glyphs.** On light title bars, draw them through `drawGlyph`, not
  with `trafficLightGlyphPen`. On light glass, `whiteTint`'s white glyph
  is close to illegible on the pale grey. On dark title bars,
  `trafficLightGlyphPen` can take the same tint: the glyph row of the
  constants table, opaque, in place of black at 0.5. The muted white
  glyph stays as it is there.
