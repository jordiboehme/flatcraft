# FlatCraft branding

## The app icon

The whole icon is one white card lying on the teal cutting mat. A big hexagon is cut through the
card; the magenta line is the cut the blade made. The hexagon is so big that its edges run off
the icon, so you see only one of its corners, low on the left. That corner peels up and to the
right, like a piece you weed off the backing: the flap shows the grey-teal back of the card, and
the hole under it shows the mat. No letter, no tool.

There is one app icon, used everywhere: dock, taskbar, the app's own bar, this README, the
banner and the website. The `.flatcraft` project files get a document icon with the same mark:
a white page with a folded corner, the cut running across it and the corner peeling up.

The dark appearance (`app-dark.svg`) is the same drawing in dark vinyl: the sheet is mat teal,
the hole shows the white backing, and the flap is a lighter teal. It is meant for the dark
variant of the Icon Composer icon (see the release work below).

### Small sizes

Each small size (16, 24, 32, 48 and 64 px) is its own flat drawing on whole pixels: no gradient, no
shadow, the flap in one solid colour (`--back-flat`) and with straight edges. The cut lines are
pixel stairs that follow the hexagon's 15 degree edges (one step every three or four pixels), so
they stay sharp and full magenta instead of a blurred pink. The fold is an exact 45 degree
diagonal and the flap is the hole mirrored over it, cell by cell.

| Size | Cut line | Card edge |
|---|---|---|
| 128 px and up | The full drawing: soft flap shadow, gradient, curled flap edges | 6 units on 1024 |
| 64 px, 48 px | 2 px stairs | 1 px |
| 32 px, 24 px, 16 px | 1 px stairs | 1 px |

The faint card edge (`--card-edge`) keeps the white card visible on a white dock or page. The
16 and 24 px document icons use the app's 16 and 24 px drawings, moved onto the page, so their
hole stays big enough to read.

macOS (checked on macOS 27) shows a plain `.icns` at 16 and 32 px on a grey backing plate, with
the icon shrunk inside it, whatever the small drawings look like; at 64 px and up it shows the
icon as it is. Only an Icon Composer icon in an asset catalog avoids this, see the release notes
below.

## Sources

All sources are plain SVG files in [`icon/`](icon). Open them in a browser or in any SVG editor.

| File | What it is | Used for |
|---|---|---|
| `app-macos.svg` | macOS master: Apple's grid, an 824 px plate with a 100 px inset on 1024, and a soft plate shadow | `.icns` from 128 px up, the dock |
| `app.svg` | Windows and Linux master: edge to edge (plate about 94 %), no outer shadow | `.ico` and hicolor from 128 px up, the scalable SVG |
| `app-dark.svg` | The dark appearance in dark vinyl, edge to edge like `app.svg` | `io.github.jordiboehme.flatcraft-dark-1024.png`, later the Icon Composer dark variant |
| `app-16.svg`, `app-24.svg`, `app-32.svg`, `app-48.svg`, `app-64.svg` | Flat drawings for small sizes on the edge-to-edge plate, see the table above | `.ico` and hicolor at those sizes, the favicon (16) and the website mark (32) |
| `app-macos-16.svg`, `app-macos-32.svg`, `app-macos-64.svg` | The same small drawings on Apple's grid | `.icns` at 16, 32 and 64 (32 also serves 16@2x, 64 serves 32@2x) |
| `app-touch.svg` | Full-bleed square card, no rounded corners (iOS adds its own mask) | the 180 px `apple-touch-icon.png` |
| `document.svg` | The `.flatcraft` document icon | `.icns`, `.ico` and hicolor from 64 px up |
| `document-16.svg` ... `document-48.svg` | Small flat drawings of the document icon | 16, 24, 32 and 48 px |
| `../og-image.html` | The website's social image (1200 x 630): the wordmark and the app icon on the mat | `site/assets/img/og-image.png` |

The geometry of the mark, on the 1024 grid with the plate at 30 to 994: a regular hexagon with a
radius of 760 whose corner sits at (330, 694) and points up and to the right at 45 degrees. The
corner folds back along a line 175 units from it, so the fold runs from (239.41, 355.93) to
(668.07, 784.59) and the tip of the flap lands at (577.49, 446.51). The cut line is 18 units wide.
The other masters use the same drawing, scaled onto their plate.

The plate is a superellipse (`|x|^5 + |y|^5 = 1`). It has continuous curvature like Apple's
icon shape, not circular corner arcs. `icon/squircle.py X Y SIZE [STEPS]` prints its path, for
example `python3 assets/branding/icon/squircle.py 100 100 824` for the macOS plate.

The macOS plate shadow is y 10 px, blur 10 px, black at 30 % (on 1024). This is an
approximation of Apple's template shadow, written from memory, not checked against Apple's
template file. It lives in one place, the `plate-shadow` filter in `app-macos.svg`. Swap in
the exact values when you have Apple's template at hand.

## Colours

Every source starts with the same `<style>` block of CSS custom properties. To change a colour,
change it in every source (a search and replace over `icon/*.svg` and `og-image.html`), then
export again. The export stops if the SVG sources do not agree.

| Variable | Value | Role |
|---|---|---|
| `--mat` | `#0E3533` | mat teal: the hole under the flap, the top of the dark vinyl sheet |
| `--mat-deep` | `#0A2120` | the bottom of the dark sheet, shadows, the document's outline |
| `--mat-line` | `#7FE0D2` | the mat's printed grid and small text on the social image |
| `--teal` | `#2BB3A3` | second brand colour: "Craft" on the social image |
| `--cut` | `#FF3D8B` | neon magenta: the cut line only, never an area |
| `--cut-ink` | `#B0145A` | magenta for thin lines on light grounds; defined for the shared scheme, not used by the icon yet |
| `--paper` | `#F3ECDD` | warm paper: the text on the social image |
| `--card` | `#FFFFFF` | the white card, the document page, the backing under dark vinyl |
| `--card-edge` | `#D9D4CA` | the faint edge of the card |
| `--back-fold`, `--back-mid`, `--back-tip` | `#A9B7B4`, `#D8E0DE`, `#F4F7F6` | the back of the card on the flap, from the fold to the tip; the tip colour also fills the page's folded corner |
| `--back-flat` | `#BFD3CF` | the flap in the flat small drawings |
| `--vinyl-fold`, `--vinyl-mid`, `--vinyl-tip` | `#5F8A84`, `#9FBDB8`, `#D3E2DF` | the back of the dark vinyl on the flap (dark appearance) |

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
  small sizes, build an Icon Composer icon from the same layers (white card, hexagon cut line,
  hole, flap) into the app's asset catalog, with `app-dark.svg` as its dark variant.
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
