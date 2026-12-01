# Website screenshots

The website shows app screenshots in the visitor's theme. Every slot has a light and a dark file.
Until the real screenshots exist, each slot holds a labelled SVG placeholder in `site/assets/shots/`.
This page lists every slot, so a capture recipe only has to fill them.

## How a slot works

Each slot is a `<picture>` in `site/index.html` (paths in it are relative to `site/`):

```html
<picture>
  <source data-theme-source media="(prefers-color-scheme: dark)" srcset="assets/shots/hero-dark.svg">
  <img src="assets/shots/hero-light.svg" width="1440" height="900" alt="...">
</picture>
```

- The light file is the `<img>`, the dark file is the `<source>`. Keep `data-theme-source` on the
  source: the theme toggle in `site/assets/js/site.js` finds the sources by it and switches them.
- `width` and `height` on the `<img>` are the slot's size in points (CSS pixels). They keep the
  layout from jumping while the image loads. Keep them when the file changes.
- Capture at 2x (the pixel size in the table), so the pictures are sharp on high density screens.

To fill a slot, write `<slot>-light.png` and `<slot>-dark.png` into `site/assets/shots/`, change the two
file names in `site/index.html` from `.svg` to `.png`, delete the two placeholders and drop
"(placeholder ...)" from the alt text. PNG is fine; keep each file under about 400 KB
(`oxipng -o 4` or `pngquant` help with the app's flat colours).

## The slots

The big slots show the whole window at 1440 x 900 points. The thumbnails are 800 x 500 points: a crop
of the window, or the window made that small. Light means the app's Light theme, dark its Dark theme
(the Theme section in Settings), not System.

| Slot | Files | Size (points / pixels at 2x) | Where on the page | App state to show |
|---|---|---|---|---|
| `hero` | `hero-light`, `hero-dark` | 1440 x 900 / 2880 x 1800 | Hero, under the buttons | Prepare workspace. The bundled sample `gift-tags` (or `pantry-labels`) on the 12 x 12 inch mat. Nothing selected, both side panels open, the ribbon unfolded. |
| `prepare` | `prepare-light`, `prepare-dark` | 1440 x 900 / 2880 x 1800 | Features, "Place it, size it, done." | Prepare workspace with one object selected: handles on the canvas, the inspector shows its size, cut mode and stroke settings. Optional: the Copies tool card open. |
| `cut` | `cut-light`, `cut-dark` | 1440 x 900 / 2880 x 1800 | Features, "See every move before the blade does." | Cut screen with the Cut bar. The cut order numbers and the travel path on the mat, weeding on (weed box and lines), the Cut panel with Details open and the Send button ("Send to File Output"). Playback bar about halfway. |
| `simulate` | `simulate-light`, `simulate-dark` | 1440 x 900 / 2880 x 1800 | Features, "Measured, not guessed." | The Cut screen in its simulation view (Send to Simulator, or "Show in Simulator" from the quality hint). A graded job with the grade and the worst spots marked, "Back to the job" at the top of the panel. |
| `trace` | `trace-light`, `trace-dark` | 800 x 500 / 1600 x 1000 | Card "Trace pictures" | The Trace dialog with a scanned PNG, the live preview and the speck count. |
| `weeding` | `weeding-light`, `weeding-dark` | 800 x 500 / 1600 x 1000 | Card "Weeding planned" | Canvas close-up of the `window-star` or `pantry-labels` sample with the weed box and weed lines on. |
| `mat` | `mat-light`, `mat-dark` | 800 x 500 / 1600 x 1000 | Card "Mats that know their grid" | Canvas close-up of the mat's printed grid around 0,0, with the origin and the rulers. A mat with its own colour looks good here. |
| `materials` | `materials-light`, `materials-dark` | 800 x 500 / 1600 x 1000 | Card "Profiles, slicer style" | The Profiles window on the material presets, grouped (Vinyl, Iron-on, Paper and card, Film and other), one preset selected. |
| `hints` | `hints-light`, `hints-dark` | 800 x 500 / 1600 x 1000 | Card "Hints for beginners" | The Cut panel with hint cards (the `iron-on-shirt` sample shows the iron-on mirror reminder), or a hover card on a dimmed row that says why. |
| `test-patterns` | `test-patterns-light`, `test-patterns-dark` | 800 x 500 / 1600 x 1000 | Card "Test patterns" | The test strip on the mat with its numbers, and the reading guide in the Cut panel. |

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

The README screenshot recipe for `docs/images/` can share this code: same harness, other slots.

Two things to check when it runs the first time: the harness has no window decorations, so the
picture is the app's own content only (that is what the slots want), and fonts are installed by
`fonts::install`, so the text is IBM Plex like in the app.
