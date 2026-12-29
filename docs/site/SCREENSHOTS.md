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
| `hero` | `hero-light`, `hero-dark` | 1440 x 900 / 2880 x 1800 | Hero, under the buttons | Layout workspace. The bundled sample `make-something` on the 12 x 12 inch mat: the stencil headline "DOWNLOAD AND MAKE SOMETHING!" with Auto bridges, two ringed planets and a rocket in blue and orange card, the stand of the rocket, sparkles with linked outlines, "ONE SMALL CUT FOR A MAKER" drawn as Centre line, a line in Handwriting and an Auto-copy row of stars. Nothing selected, both side panels open, the ribbon unfolded. |
| `knife-sim` | `knife-sim-light`, `knife-sim-dark` (`.webp`, `.png` still) | 960 x 600 | "See every move. Before the blade does." | Animated: the knife simulation in Prepare, zoomed in on an intricate medallion, the blade cutting dots and a star at 0.25x with the time counting. Made by `site_animations`, see `docs/images/README.md`. |
| `steps` | `steps-light`, `steps-dark` | 1440 x 900 / 2880 x 1800 | Steps, "Pen first. Blade second." | Layout with a two-step sticker sheet on vinyl: step 1 "Kiss cut" holds a planet and a rocket, step 2 "Cut through" their projections with 3 mm outlines around them. Step 2 is active, so its borders lie on top and step 1 is dimmed; nothing selected, so the right panel shows the step's settings and note. Made by `site_shots`, see `docs/images/README.md`. |
| `bridges` | `bridges-light`, `bridges-dark` (`.webp`, `.png` still) | 960 x 600 | Bridges, "Keep the hole in the doughnut." | Animated: a paper stencil of the word BOOK, the check's card saying 4 parts fall out, Auto bridges with its live preview of two bridges per middle, then one, then two again, OK, one bridge drawn by hand with Shift, and the kept view with every middle held. Made by `site_animations`, see `docs/images/README.md`. |
| `trace` | `trace-light`, `trace-dark` | 800 x 500 / 1600 x 1000 | Tools card 01 "Import and trace." | The Trace dialog with a scanned PNG, the live preview and the speck count. |
| `drawing-size` | `drawing-size-light`, `drawing-size-dark` | 800 x 500 / 1600 x 1000 | Tools card "How big is this drawing?", over the whole row | The window that asks for the size of a DXF without a unit, over Layout: a rocket of 120 x 180 as a small picture, Millimetres picked, Inches with "Larger than your mat". Made-up file. Made by `site_shots`, see `docs/images/README.md`. |
| `text` | `text-light`, `text-dark` | 800 x 500 / 1600 x 1000 | Tools card 02 "Text in your own fonts." | Two text objects in a system font: one as Outline, one as Centre line (or a single-line pen font), with the text editor open. |
| `live-offset` | `live-offset-light`, `live-offset-dark` (`.webp`, `.png` still) | 960 x 600 | Live outlines, "Turn the number." | Animated: a planet sticker with a linked outline, whose distance goes from 0.5 mm to 5 mm and back to 2 mm. Made by `site_animations`, see `docs/images/README.md`. |
| `shape-edit` | `shape-edit-light`, `shape-edit-dark` (`.webp`, `.png` still) | 960 x 600 | Shape editing, "Step inside a design." | Animated: a traced donkey, a double-click inside it and a drag that moves its belly hole alone. Made by `site_animations`, see `docs/images/README.md`. |
| `snap` | `snap-light`, `snap-dark` (`.webp`, `.png` still) | 960 x 600 | Snapping, "Drag it close." | Animated: a third gift tag dragged into a row, with the guide lines and the equal gap markers. Made by `site_animations`, see `docs/images/README.md`. |
| `auto-groups` | `auto-groups-light`, `auto-groups-dark` (`.webp`, `.png` still) | 960 x 600 | Auto-arrange and Auto-copy, left picture | Animated: five gift tags in an Auto-arrange group that packs them again while its frame is resized. Made by `site_animations`, see `docs/images/README.md`. |
| `auto-copy` | `auto-copy-light`, `auto-copy-dark` (`.webp`, `.png` still) | 960 x 600 | Auto-arrange and Auto-copy, right picture | Animated: one gift tag that fills the frame of an Auto-copy group with linked copies. Made by `site_animations`, see `docs/images/README.md`. |
| `weeding` | `weeding-light`, `weeding-dark` | 800 x 500 / 1440 x 900 | Tools card 05 "Weeding planned." | Prepare, zoomed in on the `iron-on-shirt` sample of FlatCraft 0.4.0 with the weed box and weed lines on, the order numbers and the travel off. |
| `materials` | `materials-light`, `materials-dark` | 800 x 500 / 1600 x 1000 | Tools card 06 "A material database." | The workspace Materials: an 800 x 500 point crop from the top left corner of its main view, rendered at 2x. The line that names the step on top, the list sorted by Your setting, so the materials with a setting come first, copy paper picked, with Suggests, Blade and Confidence. The material data has three cut reports and a few own cuts (`tests/common/materials.rs`). Made by `site_shots`, see `docs/images/README.md`. |
| `line-styles` | `line-styles-light`, `line-styles-dark` | 800 x 500 / 1600 x 1000 | Tools card "Fold here, tear there." | A small gift box net (`docs/images/box-net.svg`) imported as one object: the outline Cut, the folds Fold, the two edges of a tear strip Tear-off and a glue guide None (dotted). Inside the object the fold lines of two top flaps are picked, and the inspector's Line style row says Fold. A crop of the right of the window. Made by `site_shots`, see `docs/images/README.md`. |
| `roll` | `roll-light`, `roll-dark` | 800 x 500 / 1600 x 1000 | Tools card "Rolls start at the origin." | Prepare with a roll on a Jinka XL Pro 721: the yellow band along the lower edge with "Start of the roll" and a shop sign in light turquoise vinyl, a cup over GOOD COFFEE, right above it. A crop of the canvas. Made by `site_shots`, see `docs/images/README.md`. |
| `jobs` | `jobs-light`, `jobs-dark` | 1440 x 900 | Machines and jobs, upper picture | The Jobs workspace: a design in three colours on a Cameo 2, step 1 Yellow is done and step 2 Red waits at its start check, with the large preview of that step. Made by `site_shots`. |
| `cut-list` | `cut-list-light`, `cut-list-dark` | 1440 x 900 | Machines and jobs, middle picture | The Jobs workspace with a cut list for a roll on a Jinka XL Pro 721: three designs are ticked and their ten pieces lie packed in the preview, a name tag of another material is dimmed. "Place next to earlier cuts" (dimmed on a roll), gap, "May turn the pieces", "Edit in Layout" and "Cut together" at the foot. Made by `site_shots`. |
| `machines` | `machines-light`, `machines-dark` | 1440 x 900 | Machines and jobs, lower picture | The Machines workspace on its tab Presets: the plotter preset of a Cameo 2 with a changed blade offset and "Save for Cameo 2". A Jinka XL Pro 721, File Output and a Cricut export machine are in the list too. Made by `site_shots`. |
| `journal` | `journal-light`, `journal-dark` | 1440 x 900 | "FlatCraft remembers, so you don't have to." | The Journal with eleven jobs and their pictures, the recipe "Felt coasters, the good ones" picked. Made by `site_shots`. |
| `test-toggle` | `test-toggle-light`, `test-toggle-dark` (`.webp`, `.png` still) | 960 x 600 | Test patterns, left picture | Animated: a Quick check selected in Layout, clicks on its switches and presets in the inspector, the tests re-packing on the mat after each click. Made by `site_animations`, see `docs/images/README.md`. |
| `test-resize` | `test-resize-light`, `test-resize-dark` (`.webp`, `.png` still) | 960 x 600 | Test patterns, right picture | Animated: a tall test pattern whose bottom handle is dragged up, the tests re-packing into a thin strip across the mat. Made by `site_animations`. |
| `sample-space-stickers` | `sample-space-stickers-light`, `-dark` | 800 x 500 / 1600 x 1000 | Samples, "Space stickers." | The `space-stickers` sample, canvas only: all 24 stickers. |
| `sample-folded-paper-star` | `sample-folded-paper-star-light`, `-dark` | 800 x 500 / 1600 x 1000 | Samples, "Folded paper star." | The `folded-paper-star` sample, canvas only: the first sheet, nine leaves in three rows. |
| `sample-isle-of-kerf` | `sample-isle-of-kerf-light`, `-dark` | 800 x 500 / 1600 x 1000 | Samples, "The Isle of Kerf." | The `isle-of-kerf-a4-landscape` sample, canvas only. The lines have the colours of the steps, not of the pens: the blue pen shows magenta, the red pen blue. |
| `sample-screws-nuts-and-holes` | `sample-screws-nuts-and-holes-light`, `-dark` | 800 x 500 / 1600 x 1000 | Samples, "Screws, Nuts and Holes." | The `screws-nuts-and-holes-a4-landscape` sample, canvas only, in the colours of the steps too. |
| `handwriting` | `handwriting-light`, `handwriting-dark` (`.webp`, `.png` still) | 960 x 600 | Section "It holds a pen.", below the written lines | Animated: a click on a blank card, two lines typed, Apply, the writing appears line by line, another Neatness, Write it again. Real writing of the model. Each line shows for 2 s, about what a short line takes; only the loading of the model before the first line is left out. Made by `site_animations`, see `docs/images/README.md`. |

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
