# Website screenshots

The website shows app screenshots in the visitor's theme. Every slot has a light and a dark file.
Each slot holds the screenshots in `site/assets/shots/`. This page lists every slot and what it
shows.

## How a slot works

Each slot is a `<picture>` in `site/index.html` (paths in it are relative to `site/`):

```html
<picture>
  <source data-theme-source media="(prefers-color-scheme: dark)" srcset="assets/shots/hero-dark.png">
  <img src="assets/shots/hero-light.png" width="1440" height="900" alt="...">
</picture>
```

- The light file is the `<img>`, the dark file is the `<source>`. Keep `data-theme-source` on the
  source: the theme toggle in `site/assets/js/site.js` finds the sources by it and switches them.
- `width` and `height` on the `<img>` are the slot's size in points (CSS pixels). They keep the
  layout from jumping while the image loads. Keep them when the file changes.
- Capture at 2x (the pixel size in the table), so the pictures are sharp on high density screens.

Every slot has its real screenshots. To refresh one, write new `<slot>-light.png` and
`<slot>-dark.png` (an animated slot also has a `.webp` film and a `-start.png` first frame per theme) into
`site/assets/shots/` under the same names, and update the alt text in `site/index.html` when the
picture shows something new. Keep each PNG under about 400 KB (`oxipng -o 4` or `pngquant` help
with the app's flat colours).

## The slots

The big slots show the whole window at 1440 x 900 points. The thumbnails are 800 x 500 points: a crop
of the window, or the window made that small. Light means the app's Light theme, dark its Dark theme
(the Theme section in Settings), not System.

| Slot | Files | Size (points / pixels at 2x) | Where on the page | App state to show |
|---|---|---|---|---|
| `hero` | `hero-light`, `hero-dark` | 1440 x 900 / 2880 x 1800 | Hero, under the buttons | Layout workspace. The bundled sample `make-something` on the 12 x 12 inch mat: the stencil headline "DOWNLOAD AND MAKE SOMETHING!" with Auto bridges, two ringed planets with linked outlines, a little rocket, "ONE SMALL CUT FOR A MAKER" drawn as Centre line and an Auto-copy row of stars. Nothing selected, both side panels open, the ribbon unfolded. |
| `knife-sim` | `knife-sim-light`, `knife-sim-dark` (`.webp`, `.png` still) | 960 x 600 | "See every move. Before the blade does." | Animated: the knife simulation in Prepare, zoomed in on an intricate medallion, the blade cutting dots and a star at 0.25x with the time counting. Made by `site_animations`, see `docs/images/README.md`. |
| `steps` | `steps-light`, `steps-dark` | 1440 x 900 / 2880 x 1800 | Steps, "Pen first. Blade second." | Layout with a two-step sticker sheet on vinyl: step 1 "Kiss cut" holds a planet and a rocket, step 2 "Cut through" their projections with 3 mm outlines around them. Step 2 is active, so its borders lie on top and step 1 is dimmed; nothing selected, so the right panel shows the step's settings and note. Made by `site_shots`, see `docs/images/README.md`. |
| `bridges` | `bridges-light`, `bridges-dark` (`.webp`, `.png` still) | 960 x 600 | Bridges, "Keep the hole in the doughnut." | Animated: a paper stencil of the word BOOK, the check's card saying 4 parts fall out, Auto bridges with its live preview of two bridges per middle, then one, then two again, OK, one bridge drawn by hand with Shift, and the kept view with every middle held. Made by `site_animations`, see `docs/images/README.md`. |
| `trace` | `trace-light`, `trace-dark` | 800 x 500 / 1600 x 1000 | Tools card 01 "Import and trace." | The Trace dialog with a scanned PNG, the live preview and the speck count. |
| `text` | `text-light`, `text-dark` | 800 x 500 / 1600 x 1000 | Tools card 02 "Text in your own fonts." | Two text objects in a system font: one as Outline, one as Centre line (or a single-line pen font), with the text editor open. |
| `offset` | `offset-light`, `offset-dark` | 800 x 500 / 1600 x 1000 | Tools card 03 "Offset that follows." | The traced rocket of the `gift-tags` project with a 3 mm outside outline, round corners, the outline selected: the rocket greyed out inside it, the Outline section in the inspector. |
| `mat` | `mat-light`, `mat-dark` | 800 x 500 / 1600 x 1000 | Tools card 04 "Snap to what matters." | A drag in progress snapping to an object edge or centre, with the guide lines showing, the mat grid behind. |
| `weeding` | `weeding-light`, `weeding-dark` | 800 x 500 / 1600 x 1000 | Tools card 05 "Weeding planned." | Canvas close-up with the weed box and weed lines on (the `window-star` or `pantry-labels` sample). |
| `materials` | `materials-light`, `materials-dark` | 800 x 500 / 1600 x 1000 | Tools card 06 "A material database." | The workspace Materials: an 800 x 500 point crop from the top left corner of its main view, rendered at 2x. The line that names the step on top, the list sorted by Your setting, so copy paper with its setting is the first row, picked, with Suggests, Blade and Confidence. The material data has three cut reports and a few own cuts (`tests/common/materials.rs`). Made by `site_shots`, see `docs/images/README.md`. |
| `line-styles` | `line-styles-light`, `line-styles-dark` | 800 x 500 / 1600 x 1000 | Tools card "Fold here, tear there." | A small gift box net (`docs/images/box-net.svg`) imported as one object: the outline Cut, the folds Fold, the two edges of a tear strip Tear-off and a glue guide None (dotted). Inside the object the fold lines of two top flaps are picked, and the inspector's Line style row says Fold. A crop of the right of the window. Made by `site_shots`, see `docs/images/README.md`. |
| `roll` | `roll-light`, `roll-dark` | 800 x 500 / 1600 x 1000 | Tools card "Rolls start at the origin." | Prepare with a roll on a Jinka XL Pro 721: the yellow band along the lower edge with "Start of the roll" and the gift tags right above it. A crop of the canvas. Made by `site_shots`, see `docs/images/README.md`. |
| `jobs` | `jobs-light`, `jobs-dark` | 1440 x 900 | Machines and jobs, upper picture | The Jobs workspace: a job waits at its start check on a Cameo 2, with the large preview, and two jobs under Recent. Made by `site_shots`. |
| `machines` | `machines-light`, `machines-dark` | 1440 x 900 | Machines and jobs, lower picture | The Machines workspace on its tab Machine: a Cameo 2 on USB, connected and picked, File Output and a Cricut export machine. Made by `site_shots`. |
| `journal` | `journal-light`, `journal-dark` | 1440 x 900 | "FlatCraft remembers, so you don't have to." | The Journal with seven jobs, the recipe "Felt coasters, the good ones" picked. Made by `site_shots`. |
| `test-toggle` | `test-toggle-light`, `test-toggle-dark` (`.webp`, `.png` still) | 960 x 600 | Test patterns, left picture | Animated: a Quick check selected in Layout, clicks on its switches and presets in the inspector, the tests re-packing on the mat after each click. Made by `site_animations`, see `docs/images/README.md`. |
| `test-resize` | `test-resize-light`, `test-resize-dark` (`.webp`, `.png` still) | 960 x 600 | Test patterns, right picture | Animated: a tall test pattern whose bottom handle is dragged up, the tests re-packing into a thin strip across the mat. Made by `site_animations`. |
| `sample-gift-tags` | `sample-gift-tags-light`, `-dark` | 800 x 500 / 1600 x 1000 | Samples, "Gift tags." | The `gift-tags` sample opened from Home, canvas only. |
| `sample-iron-on-shirt` | `sample-iron-on-shirt-light`, `-dark` | 800 x 500 / 1600 x 1000 | Samples, "Iron-on shirt." | The `iron-on-shirt` sample in Layout, the right way round on the canvas (only the cut is mirrored). |
| `sample-stencil` | `sample-stencil-light`, `-dark` | 800 x 500 / 1600 x 1000 | Samples, "Stencil." | The `stencil` sample with the sheet kept and its bridges. |

Every slot shows the same project and the same window size in both themes, so the toggle swaps
like for like. Use made-up file and folder names; no personal paths in the title bar or dialogs.

## A cheap way to capture: egui_kittest

The window tests in `crates/flatcraft/tests` already drive the whole app headless with
`egui_kittest` (see `tests/common/mod.rs`: `harness_sized` builds the full shell at any size, and
the helpers open documents, select objects and switch workspaces). The same harness can render a
frame to an image, without a real window and without building the app:

1. Turn on the `wgpu` feature of `egui_kittest` (it is pinned `=0.37.0` in the workspace
   `Cargo.toml`) for the dev-dependency of `flatcraft`. This pulls in `wgpu` and `egui-wgpu`, so the
   commit needs a line for the new dependencies in its body, and `cargo deny check` must pass
   (wgpu is MIT or Apache-2.0).
2. Add a small ignored test or an `xtask` (for example `cargo xtask capture-site`) that, for each
   slot and each theme:
   - builds the app with `harness_sized(dir, session, [1440.0, 900.0], steps, setup)`, with
     `HarnessBuilder::with_pixels_per_point(2.0)` for the 2x pixels;
   - sets `Preferences.theme` to `Theme::Light` or `Theme::Dark` in the temp config dir, so the
     app does not follow the system;
   - opens a bundled sample and brings the app into the slot's state with the same helpers the
     tests use;
   - waits for the workers (`common::settle`), then calls `Harness::render()` and saves the
     `RgbaImage` as `site/assets/shots/<slot>-<theme>.png`. Thumbnails are a crop of the big
     frame, or a harness of 800 x 500 points.
3. Run it on macOS, where `wgpu` finds a Metal adapter. On a Linux CI runner it needs a software
   adapter (lavapipe or llvmpipe).

The README screenshots already work this way: `cargo xtask readme-shots` (see `docs/images/README.md`). The site slots can reuse its harness and the xtask, with other states and both themes.

Two things to check when it runs the first time: the harness has no window decorations, so the
picture is the app's own content only (that is what the slots want), and fonts are installed by
`fonts::install`, so the text is IBM Plex like in the app.
