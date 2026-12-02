# FlatCraft branding

## The app icon

The material is a floor that runs back to the horizon. It is cool slate, the app's neutrals (OKLCH
hue 255), with no green. It gets dark fast towards the horizon, so the white F stands out, and a
grid like the one on a cutting mat lies on it. A big block letter F was cut out of it and now
stands up almost straight. Its foot still lies on the floor and curls up into the letter. The hole
it left is drawn like a slanted drop shadow: it leans back and to the right from the foot and shows
the deep slate ink of the app's dark background. The magenta line around it is the cut the blade
made, and it runs off the right edge. The grid is lined up with the hole, so the F looks cut along
the grid lines. The F fills most of the plate. No tool, no other shape.

There is one app icon, used everywhere: dock, taskbar, the app's own bar, this README and the
website. The `.flatcraft` project files get a document icon with the same mark: a white page with
a folded corner and the F standing up from it. On the white page the F takes a light slate grey,
so it does not get lost.

The dark appearance (`app-dark.svg`) is the same drawing in the dark: the floor is a deep slate,
the F is a light slate and the hole shows the white backing. It is meant for the dark variant of the
Icon Composer icon (see the release work below).

### Small sizes

Each small size (16, 24, 32, 48 and 64 px) is its own flat drawing on whole pixels: no gradient, no
shadow, no curl. The F stands upright with every edge on a whole pixel, white on the flat floor
(`--floor-dusk`), the dark middle tone of the big floor, so the F has strong contrast (4.9:1).
There is no grid at these sizes: lined up with the hole it would be lines about 3 px apart at 64
px, which is noise, not a mat. The hole is the F squashed to 0.6 of its height and leaned back at
exactly 45 degrees, so its edges are clean pixel stairs. The cut line is the ring of pixels around
the hole, one pixel wide at every size, so it stays sharp and full magenta instead of a blurred
pink. From 24 px up one pixel of magenta also shows right of the stem, the cut edge of the F.

| Size | Cut line | Plate edge |
|---|---|---|
| 128 px and up | The full drawing: perspective, curl, gradients | 6 units on 1024 |
| 16 to 64 px | 1 px stairs at 45 degrees | 1 px |

The plate edge (`--back-fold`) keeps the plate visible on a white dock or page. The small
document icons use the same pixel drawing, moved onto the page, with the F in `--floor-flat`.

macOS (checked on macOS 27) shows a plain `.icns` at 16 and 32 px on a grey backing plate, with
the icon shrunk inside it, whatever the small drawings look like; at 64 px and up it shows the
icon as it is. Only an Icon Composer icon in an asset catalog avoids this, see the release notes
below.

## Sources

All sources are plain SVG files in [`icon/`](icon). Open them in a browser or in any SVG editor.
They are made by `icon/draw.py`, so do not edit them by hand: change the script, run it, then
export (see below).

```sh
python3 assets/branding/icon/draw.py
```

| File | What it is | Used for |
|---|---|---|
| `app-macos.svg` | macOS master: Apple's grid, an 824 px plate with a 100 px inset on 1024, and a soft plate shadow | `.icns` from 128 px up, the dock |
| `app.svg` | Windows and Linux master: edge to edge (plate about 94 %), no outer shadow | `.ico` and hicolor from 128 px up, the scalable SVG |
| `app-dark.svg` | The dark appearance, edge to edge like `app.svg` | `io.github.jordiboehme.flatcraft-dark-1024.png`, later the Icon Composer dark variant |
| `app-16.svg`, `app-24.svg`, `app-32.svg`, `app-48.svg`, `app-64.svg` | Flat drawings for small sizes on the edge-to-edge plate, see the table above | `.ico` and hicolor at those sizes, the favicon (16) and the website mark (32) |
| `app-macos-16.svg`, `app-macos-32.svg`, `app-macos-64.svg` | The same small drawings on Apple's grid | `.icns` at 16, 32 and 64 (32 also serves 16@2x, 64 serves 32@2x) |
| `app-touch.svg` | Full-bleed square plate, no rounded corners (iOS adds its own mask) | the 180 px `apple-touch-icon.png` |
| `document.svg` | The `.flatcraft` document icon | `.icns`, `.ico` and hicolor from 64 px up |
| `document-16.svg` ... `document-48.svg` | Small flat drawings of the document icon | 16, 24, 32 and 48 px |
| `../og-image.html` | The website's social image (1200 x 630): the wordmark and the app icon (`app.svg` itself) on the mat | `site/assets/img/og-image.png` |

The geometry of the mark lives in `draw.py`. The big drawing comes from a small perspective
camera: height 1.2, distance 3.6, pitch 10 degrees, yaw -5 degrees, focal length 3000, centred at
(516, 395) on the 1024 grid. The F is a block letter one unit high (stem 0.30, top bar 0.70 wide
and 0.22 high, middle arm 0.60 wide from 0.50 to 0.70), centred across. It stands at 82 degrees;
its first 0.05 lie flat on the floor, then it bends up around a radius of 0.16. Its back is 0.04
behind the face and shows as the magenta cut edge. The hole is the outline of the F, moved back
to the right by 0.55 and squashed to 0.6 for every unit of height above the foot. The cut line is
14 units wide, the edge of the F 3 units.

The floor grid is drawn the way the hole is: lines 0.1 apart in the plane of the F (across from
its left side, up from its foot, far past both), sent through the same bend, camera and shadow
shear. So the hole's level edges run along one set of lines and its slanted edges along the other.
Every edge of the F falls on a line except the bottom of the top bar (0.78, 0.02 off). The lines
are 3 units wide in `--floor-grid`, drawn under the hole and the F, and fade out towards the
horizon (opacity 0 at the top, 0.35 at 30 %, 0.9 at the bottom). `app.svg` has the plate at 30 to 994; the other masters
use the same drawing, scaled onto their plate (824/964 for macOS, 1024/964 for the touch icon,
0.6 on the page of the document icon).

The plate is a superellipse (`|x|^5 + |y|^5 = 1`). It has continuous curvature like Apple's
icon shape, not circular corner arcs. `icon/squircle.py X Y SIZE [STEPS]` prints its path, for
example `python3 assets/branding/icon/squircle.py 100 100 824` for the macOS plate.

The macOS plate shadow is y 10 px, blur 10 px, black at 30 % (on 1024). This is an
approximation of Apple's template shadow, written from memory, not checked against Apple's
template file. It lives in one place, the `plate-shadow` filter in `app-macos.svg`. Swap in
the exact values when you have Apple's template at hand.

## Colours

Every source starts with the same `<style>` block of CSS custom properties. It comes from
`PALETTE` in `icon/draw.py`. To change a colour, change it there and in the `:root` block of
`og-image.html`, run `draw.py`, then export again. The export stops if the sources do not agree.

| Variable | Value | Role |
|---|---|---|
| `--mat` | `#0E3533` | mat teal: the social image only |
| `--mat-deep` | `#0A2120` | the background of the social image |
| `--mat-line` | `#7FE0D2` | the mat's printed grid and small text on the social image |
| `--teal` | `#2BB3A3` | second brand colour: "Craft" on the social image |
| `--cut` | `#FF3D8B` | neon magenta: the cut line and the thin cut edge of the F, never a big area |
| `--cut-ink` | `#B0145A` | magenta for thin lines on light grounds; defined for the shared scheme, not used by the icon yet |
| `--paper` | `#F3ECDD` | warm paper: the text on the social image |
| `--card` | `#FFFFFF` | the F at its foot, the small F, the document page, the hole of the dark icon |
| `--ink` | `#0A0F14` | deep slate ink, the app's dark `bg`: the hole, the document's outline |
| `--floor-far`, `--floor-dusk`, `--floor-haze`, `--floor-near` | `#3A414A`, `#6A727C`, `#9BA1AA`, `#BEC3CA` | the floor, from far (top, stops at 0, 0.25, 0.5 and 1) to near (bottom); `--floor-dusk` is also the flat floor of the small drawings, `--floor-near` the background of the touch icon |
| `--floor-grid` | `#5A616B` | the grid on the floor |
| `--back-fold` | `#AEB4BC` | the plate edge and the edge of the F, the bend of the F on the page |
| `--floor-mid`, `--back-mid`, `--floor-flat` | `#CBD0D6`, `#DADEE4`, `#B9BFC6` | the F on the page of the document icon; `--floor-flat` also the F of the small document icons |
| `--face-dip`, `--face-low`, `--back-tip` | `#C7CCD3`, `#E9EDF2`, `#F3F7FB` | the face of the F: the dip where it bends up, just above the bend, the top; the tip colour also fills the page's folded corner |
| `--dark-far`, `--dark-mid`, `--dark-near` | `#171D25`, `#20262E`, `#282F37` | the floor of the dark appearance, from far to near; `--dark-far` also its plate edge |
| `--dark-f-fold`, `--dark-f-mid`, `--dark-f-tip` | `#79818B`, `#B0B6BE`, `#DADFE4` | the F of the dark appearance: the bend and its edge, foot and lower part, the top |

The slate colours are made in OKLCH at hue 255 with a low chroma like the app (0.018 up to
L 0.6, then less, down to 0.006 for the lightest). Each one keeps the lightness of the grey-teal
it replaced, so the contrast stays the same.

## Export

Needs Python 3 with Pillow, `rsvg-convert` (librsvg, `brew install librsvg`), `iconutil`
(part of macOS) and Google Chrome for the social image (`CHROME=/path/to/chrome` if it is not
in `/Applications`).

```sh
python3 assets/branding/icon/export.py            # everything
python3 assets/branding/icon/export.py --no-og    # everything but the social image
```

`rsvg-convert` does not read CSS variables, so the script first replaces every `var(--x)` with
its colour. It then writes, from the sources only:

| Output | Made from |
|---|---|
| `icon/export/io.github.jordiboehme.flatcraft.icns` | `app-macos-16`, `app-macos-32`, `app-macos-64`, then `app-macos.svg` (16 to 512 at @1x and @2x) |
| `icon/export/io.github.jordiboehme.flatcraft.ico` | `app-16` ... `app-64`, then `app.svg` at 256 |
| `icon/export/hicolor/<N>x<N>/apps/io.github.jordiboehme.flatcraft.png` | N = 16, 24, 32, 48, 64 (small drawings), 128, 256, 512 (`app.svg`) |
| `icon/export/hicolor/scalable/apps/io.github.jordiboehme.flatcraft.svg` | `app.svg`, colours resolved |
| `icon/export/application-x-flatcraft.icns`, `.ico` | the document sources, same size rules |
| `icon/export/hicolor/<N>x<N>/mimetypes/application-x-flatcraft.png`, `scalable/mimetypes/application-x-flatcraft.svg` | the document sources |
| `icon/export/io.github.jordiboehme.flatcraft-1024.png`, `...-macos-1024.png` | the two masters at 1024 |
| `icon/export/io.github.jordiboehme.flatcraft-dark-1024.png` | `app-dark.svg` at 1024 |
| `site/favicon.svg`, `site/assets/img/mark.svg` | `app-16.svg` and `app-32.svg`, colours resolved |
| `site/assets/img/apple-touch-icon.png` | `app-touch.svg` at 180, opaque |
| `site/assets/img/og-image.png` | `og-image.html`, screenshot by headless Chrome |
| `icon-dark.png`, `icon-light.png` (1024), `icon-dark-256.png`, `icon-light-256.png` | `app-macos.svg`. Old names the app still loads, see below |

Check a container after an export:

```sh
iconutil -c iconset assets/branding/icon/export/io.github.jordiboehme.flatcraft.icns -o /tmp/check.iconset
python3 -c "from PIL import Image; im = Image.open('assets/branding/icon/export/io.github.jordiboehme.flatcraft.ico'); print(im.info['sizes'])"
```

## Release work

- macOS: put `io.github.jordiboehme.flatcraft.icns` in the bundle (`CFBundleIconFile`) and
  declare the `.flatcraft` type with `application-x-flatcraft.icns`. To avoid the grey plate at
  small sizes, build an Icon Composer icon from the same layers (floor, hole with its cut line,
  the F) into the app's asset catalog, with `app-dark.svg` as its dark variant.
- Windows: embed the `.ico` as the exe's icon resource.
- Linux: install the hicolor folders, a `.desktop` file with `Icon=io.github.jordiboehme.flatcraft`,
  and a shared-mime-info file for `application/x-flatcraft` with the glob `*.flatcraft`.

## Old file names

`crates/flatcraft/src/main.rs` still loads `assets/branding/icon-dark.png` as the window icon.
Until the release work wires the files in `icon/export/` into the app bundle, the Windows
resource and the Linux package, the four old names hold the app icon (the light macOS master,
also in `icon-dark.png`, because that is the icon the window shows), so the app shows the new
icon already. Remove them once nothing loads them.

## Banner

`banner.html` renders `banner.png`, the picture in the README. The banner carries no app icon;
the wordmark is its mark.
