# README screenshots

The pictures in this folder are the screenshots in the main README. They are rendered from the real
app, headless, so they can be made again whenever the UI changes:

```sh
cargo xtask readme-shots
```

This writes every PNG in this folder again. Then make them small (256 colours, no dithering; the
app's flat colours keep their look) and look at each one before you commit it:

```sh
python3 -c 'import sys; from PIL import Image
for f in sys.argv[1:]: Image.open(f).convert("RGB").quantize(256, dither=Image.Dither.NONE).save(f, optimize=True)' docs/images/*.png
```

## How it works

- `readme_shots.rs` is a window test like the ones in `crates/flatcraft/tests`. It builds the whole
  app with `egui_kittest` at 1440 x 900 points, brings it into each state and renders a frame.
- Rendering needs the `wgpu` feature of `egui_kittest`. The workspace does not switch it on, so the
  test is not built with the workspace. The xtask copies the file into `crates/flatcraft/tests/`,
  runs it with `--features egui_kittest/wgpu` and removes the copy again. No Cargo file changes.
- A run that is killed (Ctrl+C twice, a crash) can leave the copy
  `crates/flatcraft/tests/zz_readme_shots.rs` behind, and then `cargo test --workspace` does not
  build. The next `cargo xtask readme-shots` removes it first; or delete the file by hand.
- It runs on macOS, where `wgpu` finds a Metal adapter. On Linux it needs a GPU or a software adapter
  (lavapipe or llvmpipe).
- Each shot uses its own temp config dir: no recent files, no personal paths, the theme set in the
  preferences. The project is the bundled `gift-tags` sample with a traced rocket (a PNG drawn by
  the test, imported, then unlinked so no file path shows), saved as `Rocket tags` in the temp dir.
  The simulation shot uses a File Output preset with host knife compensation, "Host steering", so it has a grade.

## The shots

| File | What it shows |
|---|---|
| `prepare.png` | Prepare, Layout tab, nothing selected |
| `cut.png` | Cut, with the cut order, the start arrows and the travel |
| `simulation.png` | Cut with the simulation open: the grade, the numbers and the three cut orders |
| `home.png` | Home with the samples |
| `cut-dark.png` | Cut in the Dark theme |

To add a shot, add a function to `readme_shots.rs`, call it from `readme_shots()` and add it to the
README and to this table.
