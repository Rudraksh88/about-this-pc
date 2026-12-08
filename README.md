# About This PC

macOS's "About This Mac" window, ported to Plasma on Wayland: a fixed-size
squircle of blurred glass with the device picture, its name, a spec table, a
"More Info…" button and a footer, laid out to the macOS 27 window's measured
geometry (280 × 504 pt), drawn at `window.zoom` 1.155 so it is the
324 × 580 px window of the reference screenshot.

<p align="center">
  <img src="docs/screenshots/dark.png" width="49%" alt="The window in dark glass over a purple light streak on black">
  <img src="docs/screenshots/light.png" width="49%" alt="The window in light glass over a white glass-cube render">
</p>

| Idle | Hover | Inactive | Inactive, hover |
| :-: | :-: | :-: | :-: |
| <img src="docs/screenshots/lights-idle.png" width="140" alt="Traffic lights at rest"> | <img src="docs/screenshots/lights-hover.png" width="140" alt="Traffic lights hovered, showing their glyphs"> | <img src="docs/screenshots/lights-inactive.png" width="140" alt="Traffic lights of an inactive window, muted"> | <img src="docs/screenshots/lights-inactive-hover.png" width="140" alt="Muted traffic lights hovered, showing white glyphs"> |

Taken in a nested KWin with Better Blur DX at 1.5×. With `appearance.mode =
"auto"` the glass follows the backdrop; the device's screen shows the
wallpaper. Photos from Unsplash: Marek Piwnicki (dark desktop), Veli
Batuhan Aytac (dark device screen), Dima Solomin (light).

It's one small Rust process with one thread. It draws on the CPU straight
into its shared-memory buffer, with no GPU context, no toolkit and no async
runtime. The release binary is 3 MB and links only libc. The first frame is
up about 40 ms after launch. At rest the window holds about 5.3 MiB PSS: the
binary's pages, one buffer (shared with KWin) and 1.3 MiB of heap.

```sh
./install.sh                 # capped release build, ~/.local/bin, menu entry
about-this-pc                # a second launch raises the open window
about-this-pc --info         # every value it found, by placeholder name
```

## What it does

- **Squircle glass with real blur.** The card has straight edges and one
  cubic corner each (handle 0.757, the cubic that matches Better Blur DX's
  SquircleExponent). The compositor blurs it through `ext_background_effect_v1`,
  or `org_kde_kwin_blur` on older KWin. The window publishes itself to Better
  Blur DX as `alpha-keyed`, so the blur follows the card's own antialiased
  alpha and leaves the pure black drop shadow sharp. Without that capability
  it publishes `alpha-threshold`. Without the effect, it falls back to a 1-bit
  region rounded inwards, so the staircase stays under the outline.
- **Glass traffic lights.** These are the Sierra Breeze Enhanced
  decoration's glass faces (`drawMacSierraButtonFace`, the source the
  Ghostty and Obsidian/Chromium buttons were generated from), computed per
  device pixel. They have the same hue shift, bloom, glow, plus-lighter
  rims, hover light, press shade, glyph pen and muted glass for disabled
  and inactive states. Close and minimise are live; zoom is disabled,
  since the card has one size. `[traffic_lights] order` sets their actions
  left to right (macOS's close, minimise, zoom by default, which keeps the
  two live lights together); the colours stay red, yellow, green. On light
  glass the lights are macOS 27's light-appearance ones, fitted per pixel
  to its 2x screenshots (within 3/255 rms): each hue's own gradient under
  a dark ring that is strongest at the sides, a soft glow of its colour
  spilling below, and a translucent grey disc when disabled. Lights and
  pill sit on whole device pixels.
- **Glass-light edge highlights.** This is the glass skill's
  `am_glassedge.frag`, ported to the CPU. It has a dark outline eased across
  the top and bottom, and a rim and exponential glow whose light swells to
  mid-edge in a cosine bell (0.45 → 1.15). A side rim fades out by
  mid-height. The contours are solved on the card's own cubic corner, lines
  stay 1 px even round the corners, and the light is dithered. It is added
  plus-lighter (alpha 0). "More Info…" wears the Grid header pill's glass.
- **Text vibrancy.** Each text role has an ink: light added to what is
  behind it, under a partial veil of alpha. This is the premultiplied pair
  that MacWhiteLabel's MultiEffect produces, so the glass shows through the
  text. With `appearance.mode = "auto"`, Better Blur DX's backdrop probe reads
  the blurred backdrop under the text. Over a light backdrop the window
  crossfades to light glass with plus-darker text, and back below a
  hysteresis gap (0.62 / 0.50). Until the first reading, it guesses from the
  wallpaper.
- **Fades.** Hover and press fade on the compositor's frame clock, each
  widget on its own (`[animation]`: in 120 ms, out 240 ms; press 50 / 200
  ms). The traffic lights brighten or dim as SBE's do, their glyphs fade
  in across the group, "More Info…" lights up and its rim brightens, and
  the link brightens. Gaining or losing focus crossfades the shadow and
  the traffic lights (`focus_ms`, 200 ms).
- **Native behaviour.** The window drags from anywhere on its background,
  and right-clicking the background opens KWin's window menu. It has a fixed
  size. The shadow sits outside the window geometry, so KWin places, snaps
  and tiles the card itself. Input is limited to the card. "More Info…" and
  the link start their commands with an xdg-activation token, so the new
  window gets focus. A second launch hands its token to the first and exits.
  Esc, Ctrl+W and Ctrl+Q close the window. It renders at the exact
  fractional scale (`wp_fractional_scale` + `wp_viewport`). The outline and
  rim are whole device pixels, so the edge is a crisp hairline at 1.5. When
  nothing moves, nothing runs.

## Customising

Copy `config.example.toml` to `~/.config/about-this-pc/config.toml`
(`install.sh` does this). It documents every key. The main ones:

- `[device]`: the title and subtitle templates. `image` takes your own PNG,
  JPEG or SVG; it is fitted into the 154 × 90 box. The built-in illustration
  is an original flat drawing of a laptop, or of a desktop display on a
  desktop chassis. Its screen shows your Plasma wallpaper, cached small in
  `~/.cache/about-this-pc`. Your own photo can show it too:
  `tools/device-cutout.py photo.png out.png --screen X,Y,W,H` makes a
  product shot's white background transparent (matted edges), cuts its
  display out, scales it down, and prints the `image`, `screen_rect` and
  `screen_radius` lines. The window paints the screen under the photo,
  bled under the bezel so no seam shows, and carries the reflection on the
  photo's bezel across it (`screen_reflection`).
- `[specs] show` sets the rows and their order. The built-in rows are
  `processor graphics memory startup_disk serial os`. The extras are
  `kernel desktop display hostname uptime storage battery cores model
  vendor`. `[specs.labels]` and `[specs.values]` override any row.
  `[specs.custom.<id>]` adds a row with a fixed value or a shell command (all
  commands run in parallel, with a 1 s limit). A row whose value is unknown is
  hidden; the serial number needs root, for example.
- `[button]` and `[footer]` set the labels and commands. Footer lines take
  placeholders. `[button.glass]` is the pill's own squircle and glass edge
  (corner handle, outline, rim, glow depth and fall-off, bell, hover
  boost), separate from the window's `[glass]`, since macOS shapes and
  lights each kind of control differently. Its per-appearance strengths
  are the `button_*` keys of each scheme.
- `[appearance]`: `auto`, `dark` or `light`, with each scheme's fill, outline,
  rim strength, every text ink and the button glass.
- `[typography]`: the font (SF Pro when installed, else the Plasma UI font),
  Apple's per-size tracking, OpenType features, and every size, weight and
  gap. Sizes and weights are calibrated against a macOS 27 screenshot at
  the same scale: title 22 pt at weight 780, subtitle 10 pt, specs and
  footer 11 pt, button 13 pt, the rest at 400. `smoothing` and
  `smoothing_faint` dilate stems the way macOS's font smoothing does
  (faint grey text more), which matches its ink to within a few percent
  without moving any advance.
- `[glass]`, `[shadow]` and `[traffic_lights]`: the edge light, the
  two-layer shadow, and the light style, order and geometry.
- `[window] zoom` scales the whole window. `[animation]` sets the fade
  times.

Text anywhere can use placeholders: `{model}`, `{cpu}`, `{gpu}`, `{memory}`,
`{os_name}`, `{kernel}`, `{plasma}` and the rest that `--info` lists.

## Memory

What keeps it small, measured with `rig/session-mem.sh`:

- **No pixel copy.** It paints into the wl_shm buffer itself. KWin holds
  the attached buffer until the next commit, so a change goes into a
  second buffer. That spare is destroyed 1.5 s after the last change, so at
  rest there is a single buffer.
- **The font is unmapped at rest.** Text is shaped once. The SF Pro map
  (23 MB file, 8 MB touched) is dropped after each full paint. The
  button's and link's glyphs are kept as small coverage masks, so hover
  frames never touch the font.
- **No zbus and no resvg.** `src/dbus.rs` is a 300-line D-Bus client on the
  main loop, replacing zbus's nine threads. The illustration is filled by a
  small shape rasteriser, and a user's SVG goes through `rsvg-convert` once
  and is cached. That took the binary from 5.5 MB to 3 MB.
- One malloc arena, `malloc_trim` after every paint, and the shadow kept as
  bytes.

## How the values are found

Every value comes from sysfs, procfs and os-release. Nothing is spawned and
nothing needs root.

- **Model:** DMI, with the marketing name taken from `product_version` on
  Lenovo, and a trailing model code split off ("Yoga Pro 7" + `14ASP9`).
- **CPU:** `/proc/cpuinfo` with the trademarks removed.
- **GPU:** `pci.ids`, with an APU's sibling list resolved from the CPU name
  ("AMD Radeon 880M").
- **Memory:** MemTotal rounded up to a size machines are sold with, since an
  APU's carve-out is missing from MemTotal.
- **Startup disk:** the root filesystem's label, else its partition name,
  else the OS name.
- **Panel size:** EDID's millimetre size, snapped to the nominal size.
- **Plasma version:** the `libkworkspace6.so.X.Y.Z` soname.

## Layout

| Path | What |
|---|---|
| `src/info.rs` | system values and `{placeholder}` expansion |
| `src/config.rs` | the config schema and its defaults |
| `src/text.rs` | fontconfig lookup (cached), swash shaping and raster, variable `wght`/`opsz` |
| `src/scene.rs` | layout, hit testing, the base frame and the widgets |
| `src/paint/glass.rs` | squircle depth (corner inverse in a lookup table), edge light, outline |
| `src/paint/lights.rs` | traffic lights |
| `src/paint/shadow.rs` | two-layer shadow (box blurs, the wide one at reduced resolution) |
| `src/paint/art.rs` | images, the illustration, the wallpaper thumbnail |
| `src/app.rs` | the Wayland window |
| `src/bbdx.rs` | Better Blur DX shape and probe |
| `src/dbus.rs` | the minimal D-Bus client they ride on |
| `rig/` | headless nested KWin sessions |

## Verifying

- `about-this-pc --render out.png [--scale 1.5] [--appearance light]
  [--backdrop IMG|#hex] [--hover close|button|link] [--inactive]` renders the
  window over a blurred backdrop, plus `out.surface.png`, the raw surface with
  its alpha. Set `ABOUT_THIS_PC_TRACE=1` for the phase timings.
- `rig/run.sh OUT [rig/session-click.sh]` starts a private `kwin_wayland
  --virtual` (2880 × 1800 at 1.5) with a copy of your kwinrc, so Better Blur DX
  is live there. It takes screenshots, hovers and clicks through
  `fakeinput`, checks that the button gets an activation token and the red
  light closes the window, and records memory. Your session is never
  touched.
- `cargo test` runs the placeholder, CPU-name, memory-rounding, squircle and
  example-config tests.

## Limits

- Light/dark `auto` needs Better Blur DX's `surface-probe`. Without it the
  window stays dark (or whatever `mode` pins).
- The device art never uses Apple's artwork. Point `device.image` at your
  machine's product picture for the photographic look.
- Keyboard navigation is limited to the close keys; there is no focus ring
  yet.
- Text has no font fallback: glyphs missing from the chosen font render as
  boxes.
