# FlatCraft branding

## The app icon

A close-up of a sheet of paper on the teal cutting mat, with a thin rim of the mat around it.
A disc has been cut out and lifts up from its round slot; the solid magenta ring is the cut the
blade made. The dashed magenta triangle is a cut that is planned but not made yet, drawn the way
the app draws a planned path. So the icon tells the job in one picture: plan, cut, lift.
No letter, no tool.

There is one app icon, used everywhere: dock, taskbar, the app's own bar, this README and the
website. The `.flatcraft` project files get a document icon from the same parts: a page with a
folded corner, the lifted disc over its slot with the magenta cut line, and the dashed triangle
at large sizes.

### Small sizes

Each small size is its own drawing on whole pixels, with a crisp one-pixel shadow under the disc
instead of a blur, and no mat grid.

| Size | What is left |
|---|---|
| 64 px and up | Everything: grid, soft shadows, cut ring, triangle with three dashes per side |
| 48 px | Cut ring 2 px, the triangle as six 2 px dots |
| 32 px | Cut ring 1.5 px, the triangle as three 2 px corner dots |
| 24 px | Cut ring 1 px, no triangle |
| 16 px | The two circles only |

The document icon drops the triangle below 64 px and the cut ring at 16 px.

The cut ring sits just inside the edge of its slot, so the slot keeps one clean outer edge.
Magenta on paper is 2.8:1, a little under 3:1, so at 32 and 48 px the ring is half a pixel
thicker instead of darker, and the triangle is drawn as solid square dots on whole pixels
instead of a dashed stroke, which would land on half pixels.

macOS (checked on macOS 27) shows a plain `.icns` at 16 and 32 px on a grey backing plate, with
the icon shrunk inside it, whatever the small drawings look like; at 64 px and up it shows the
icon as it is. Only an Icon Composer icon in an asset catalog avoids this, see the release notes
below.

## Sources

All sources are plain SVG files in [`icon/`](icon). Open them in a browser or in any SVG editor.

| File | What it is | Used for |
|---|---|---|
| `app-macos.svg` | macOS master: Apple's grid, an 824 px plate with a 100 px inset on 1024, and a soft plate shadow | `.icns` from 64 px up, the dock |
| `app.svg` | Windows and Linux master: edge to edge (plate about 94 %), no outer shadow | `.ico` and hicolor from 64 px up, the scalable SVG |
| `app-16.svg`, `app-24.svg`, `app-32.svg`, `app-48.svg` | Drawings for small sizes on the edge-to-edge plate: whole pixels, no grid, see the table above | `.ico` and hicolor at those sizes, the favicon (16) and the website mark (32) |
| `app-macos-16.svg`, `app-macos-32.svg` | The same small drawings on Apple's grid | `.icns` at 16 and 32 (32 also serves 16@2x) |
| `app-touch.svg` | Full-bleed square of mat, no rounded corners (iOS adds its own mask), with the sheet inside | the 180 px `apple-touch-icon.png` |
| `document.svg` | The `.flatcraft` document icon | `.icns`, `.ico` and hicolor from 64 px up |
| `document-16.svg` ... `document-48.svg` | Small drawings of the document icon | 16, 24, 32 and 48 px |
| `../og-image.html` | The website's social image (1200 x 630): the sheet with its slot, disc and triangle, straight on the mat | `site/assets/img/og-image.png` |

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
| `--mat` | `#0E3533` | the plate (mat teal) and the holes, top of the plate |
| `--mat-deep` | `#0A2120` | the plate bottom, shadows, the document's outline |
| `--mat-line` | `#7FE0D2` | the mat's printed grid, the social image's small text |
| `--teal` | `#2BB3A3` | second brand colour: the plate's thin rim light, "Craft" on the social image |
| `--cut` | `#FF3D8B` | neon magenta: the solid cut ring and the dashed planned cut, thin lines only, never an area |
| `--cut-ink` | `#B0145A` | magenta for thin lines on light grounds; defined for the shared scheme, not used by the icon yet |
| `--paper` | `#F3ECDD` | the sheet, the document page |
| `--paper-bright` | `#FBF8F1` | the lifted disc, the document's folded corner |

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
| `icon/export/io.github.jordiboehme.flatcraft.icns` | `app-macos-16`, `app-macos-32`, then `app-macos.svg` (16 to 512 at @1x and @2x) |
| `icon/export/io.github.jordiboehme.flatcraft.ico` | `app-16` ... `app-48`, then `app.svg` at 64 and 256 |
| `icon/export/hicolor/<N>x<N>/apps/io.github.jordiboehme.flatcraft.png` | N = 16, 24, 32, 48 (small drawings), 64, 128, 256, 512 (`app.svg`) |
| `icon/export/hicolor/scalable/apps/io.github.jordiboehme.flatcraft.svg` | `app.svg`, colours resolved |
| `icon/export/application-x-flatcraft.icns`, `.ico` | the document sources, same size rules |
| `icon/export/hicolor/<N>x<N>/mimetypes/application-x-flatcraft.png`, `scalable/mimetypes/application-x-flatcraft.svg` | the document sources |
| `icon/export/io.github.jordiboehme.flatcraft-1024.png`, `...-macos-1024.png` | the two masters at 1024 |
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
  small sizes, build an Icon Composer icon from the same layers (mat plate, sheet, slot with its
  cut ring, disc, planned triangle) into the app's asset catalog.
- Windows: embed the `.ico` as the exe's icon resource.
- Linux: install the hicolor folders, a `.desktop` file with `Icon=io.github.jordiboehme.flatcraft`,
  and a shared-mime-info file for `application/x-flatcraft` with the glob `*.flatcraft`.

## Old file names

`crates/flatcraft/src/main.rs` still loads `assets/branding/icon-dark.png` as the window icon.
Until the release work wires the files in `icon/export/` into the app bundle, the Windows
resource and the Linux package, the four old names hold the new icon (the macOS master), so the
app shows the new icon already. Remove them once nothing loads them.

## Banner

`banner.html` renders `banner.png`, the picture in the README.
