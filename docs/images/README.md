# README and website screenshots

The pictures in this folder are the screenshots in the main README, and the ones in
`site/assets/shots/` are the website's. They are rendered from the real app, headless, so they can
be made again whenever the UI changes:

```sh
cargo xtask readme-shots
```

This writes every PNG in this folder and in `site/assets/shots/` again, and the animated WebPs of
the website. It needs `ffmpeg` with `libwebp` for the animations (`brew install ffmpeg`); without it
the run stops before it starts with a message that says so. The `handwriting` film also needs the
handwriting model, which is not in the repository: get it with
`.github/scripts/handwriting-model.sh` and name the file in `FLATCRAFT_HANDWRITING_MODEL`. Without
the model that one film stays as it is, and the run says so. Then make the PNGs small (256 colours, no dithering;
maximum coverage keeps rare colours too, like an amber dot) and look at each one before you commit it:

```sh
python3 -c 'import sys; from PIL import Image
for f in sys.argv[1:]: Image.open(f).convert("RGB").quantize(256, method=Image.Quantize.MAXCOVERAGE, kmeans=8, dither=Image.Dither.NONE).save(f, optimize=True)' docs/images/*.png site/assets/shots/*.png
```

## How it works

- `readme_shots.rs` is a window test like the ones in `crates/flatcraft/tests`. It builds the whole
  app with `egui_kittest` at 1440 x 900 points, brings it into each state and renders a frame. Its
  test `readme_shots` writes this folder, `site_shots` the website's slots. They run one after the
  other (`--test-threads=1`).
- A frame is saved only when the window settled and a frame a few steps later looks the same, so a
  result that lands a frame late (the waste hatching in Prepare) is always in the picture. Two runs give
  the same pixels.
- Rendering needs the `wgpu` feature of `egui_kittest`. The workspace does not switch it on, so the
  test is not built with the workspace. The xtask copies the file into `crates/flatcraft/tests/`,
  runs it with `--features egui_kittest/wgpu` and removes the copy again. No Cargo file changes.
- A run that is killed (Ctrl+C twice, a crash) can leave the copy
  `crates/flatcraft/tests/zz_readme_shots.rs` behind, and then `cargo test --workspace` does not
  build. The next `cargo xtask readme-shots` removes it first; or delete the file by hand.
- It runs on macOS, where `wgpu` finds a Metal adapter. On Linux it needs a GPU or a software adapter
  (lavapipe or llvmpipe).
- Each shot uses its own temp config dir: no recent files, no personal paths, the theme set in the
  preferences. Most stills show one bench (`maker_session`): a maker with a Cameo 2 on USB and
  settings for six materials, so Prepare does not ask for a first test cut. The Layout shots
  (`layout.png`, `hero`) show the bundled `make-something` sample. `prepare` and `jobs` show "Moon
  shot", a design in three colours drawn by the test and split by colour. The others use the
  `gift-tags` sample of FlatCraft 0.4.0 (`crates/flatcraft/tests/fixtures/samples-0.4.0`; it is no
  longer on the Start page) with a traced rocket (a PNG drawn by the test, imported, then unlinked so no
  file path shows), saved as `Rocket tags` in the temp dir.
  The Materials shots and the `materials` slot load the shipped material data with three cut
  reports and add a few own cuts (`tests/all/common/materials.rs`), so the list has settings and the
  graph has marks. The graph leaves the other settings out: a type with one own cut has a narrow
  area. Every cut in the cut log of these shots is moved to 3 Dec 2026
  (`common::materials::pin_days`), so a run on another day gives the same pictures.
- The renderer of the shots has no mipmaps, and the app draws the sample pictures on Home with them.
  So `home` renders the window a second time at 4x and averages only those pictures down.
- The animated website shots are made in frames. The test `site_animations` brings the window
  into one state after the other (a distance step, a click, a pointer step of a drag) and takes one frame of
  each, once the window holds still, like a still shot. There are no timing tricks: the motion comes
  from the frame rate (except `knife-sim`, see below). Each frame is cropped to 960 x 600 points (the right part of a 1764 x 900
  window, from the Position and size group of the ribbon to the inspector; the `knife-sim` film is
  a whole window of 960 x 600 points instead) and written to
  `site/assets/shots/.frames/<slot>-<theme>/0000.png` and on (git-ignored). After the test the
  xtask turns each folder into `<slot>-<theme>.webp` with ffmpeg (`libwebp_anim`, 20 frames a
  second, looping, lossless: the flat colours pack smaller than lossy, and lossy leaves trails
  behind moving lines). The first frame is held 1 s and the last 1.5 s, so the loop reads. The last
  frame becomes the still `<slot>-<theme>.png` for reduced motion, the first frame becomes
  `<slot>-<theme>-start.png`, and the frames folder is removed. The page shows the first frame and
  starts the film from it once the whole picture is on screen (`site/assets/js/site.js`). Each WebP stays well under 1.5 MB. The WebPs are not quantized; the stills are, with the
  recipe above.
- The clock stands still (`with_clock`), so the time left and every "ago" stay the same.
- The `knife-sim` film plays the simulation with the app's own playback. Its frames are no settled
  states: each one sets the window's input time to the next twentieth of a second and takes the
  frame once two renders at that time match, so the head stands where the playback puts it then
  and two runs give the same frames.
- Every shot's session lists plotters through an empty fake USB bus (`common::session`), never the
  real ports. `usb_session` puts fake plotters on the bus (a Cameo 2, a Jinka XL Pro 721 or both),
  which say they are ready to every question, and the window polls the bus on the frame thread, so
  the machines show as connected. Every shot sets the Machines panel to folded (a slim rail), so the
  crops keep their framing.
- Every shot has a hand that is ready but writes nothing (`idle_hand`), so Handwriting in the ribbon
  is not dimmed, as in a release. It has the name of the shipped model, so the row Hand says
  Built-in.
- `handwriting.png` opens `handwriting-card.flatcraft`, whose strokes were written once with the real
  model: they differ a little from computer to computer. To write the card again, for other words
  or another take (`CARD_WORDS`, `CARD_TAKES`), run
  `FLATCRAFT_HANDWRITING_MODEL=<file> cargo xtask handwriting-card`.
- The `handwriting` film writes with the real model while it is made. The app takes new random
  numbers for every line; the film gives it fixed ones (`FILM_TAKES`), picked by eye, so two runs on one
  computer write the same. The hand waits before each line until the frames of that moment are
  taken, so the film shows each line for 2 s (`LINE_FRAMES`), about what a short line takes. The film
  leaves out the second or so in which the app loads the model before the first line of a session.
- The Machines shot also adds a Cricut export machine (`tests/all/common/held.rs`); File Output asks
  where to save, so no temp folder shows.
- The Jobs shot sends "Moon shot" to the fake Cameo 2 and starts the first step. The job waits at the
  start check of the second step, nobody starts it, and it is cancelled after the shot. The rating
  shot cuts its job on the fake Cameo 2 to the end.

## Looking at one sample

`cargo xtask sample-pictures <name>` renders the window (light, Layout) with
`assets/samples/<name>.flatcraft` open to `target/sample-pictures/<name>.png`, whether the sample
has a card on the Start page or not. Without a name it renders all samples. It needs no ffmpeg and
changes nothing in the repository.

## The shots

| File | What it shows |
|---|---|
| `layout.png` | Layout, nothing selected, on a Cameo 2; the `make-something` sample: a stencil headline with Auto bridges, two ringed planets and a rocket in blue and orange card with their white backs, the stand of the rocket, sparkles with linked outlines, Auto-copy stars, a Centre line text and a line in Handwriting; the Job card shows "Place next to earlier cuts", switched off, and your setting for light cardstock and FlatCraft's suggestion |
| `handwriting.png` | Layout with a birthday card (`handwriting-card.flatcraft`): two lines in Handwriting for a pen, selected, so the Handwriting section is open, and the card's outline in a second step for the blade |
| `prepare.png` | Prepare with a mat on a Cameo 2: "Moon shot", a design in three colours (drawn by the test), split into the steps Yellow, Red and Turquoise and shown in its vinyl; the cut order, the start arrows and the travel of the yellow step, the Plan panel on the right |
| `prepare-dark.png` | The same in the Dark theme |
| `prepare-roll.png` | Prepare with a roll 300 mm wide on a Jinka XL Pro 721: the yellow band "Start of the roll" at the lower edge, and a shop sign in light turquoise vinyl (a cup drawn by the test and the words GOOD COFFEE) right at it |
| `simulation.png` | Prepare with the simulation of the rocket tags open on a Cameo 2: "Your plotter: Not graded", the grade with FlatCraft's correction, the numbers and the three cut orders. Hints is folded, so all three show whole |
| `home.png` | Home with its two rows of samples: "To cut" whole and the top of "To draw with a pen" |
| `jobs.png` | Jobs: "Moon shot" on a Cameo 2, its yellow step is done and its red step waits at the start check: the large preview of the red step, what to do by hand, the sheet's colour and the buttons at the foot |
| `cut-list.png` | Jobs with a cut list for a roll 300 mm wide on a Jinka XL Pro 721: a rocket, a coffee cup and a star (drawn by the test) are ticked, and the preview shows their ten pieces packed. A name tag of cardstock is dimmed and says that its material is another one. At the foot "Place next to earlier cuts", dimmed on a roll, the sum, the gap, "May turn the pieces", "Edit in Layout" and "Cut together". Nothing is sent |
| `machines.png` | The workspace Machines: a Cameo 2 and a Jinka XL Pro 721 on USB, connected, File Output and a Cricut export machine. The tab Presets shows the Cameo 2's plotter preset with the blade offset changed to 0.5 mm, so "Save for Cameo 2" and Revert are there |
| `materials-list.png` | Materials, its list on copy paper: your settings of six materials and the suggestions in the list, the details on the right |
| `materials-graph.png` | The graph in Materials on ORACAL 651 (EU): the shaded areas of the types and the product's rated cuts as marks |
| `rating.png` | "How did it go?" over Prepare after a job of permanent vinyl and a force ladder of copy paper on a Cameo 2: both questions answered, four squares rated |
| `journal.png` | The Journal with eleven jobs over several months (Cameo 2 and File Output; felt, iron-on, vinyl, card and more; ratings), each with the picture FlatCraft took of it, the recipe "Felt coasters, the good ones" at the top and picked, so the detail area shows its file, its settings per step, its rating, its note and "Make it again". The jobs come through the journal's reader, their pictures from real sends to File Output (`journal_pictures`). The recipe points at a made-up path under Projects and the Journal's file check says it is there, so its buttons are live and no temp path shows, and the wall clock stands on 18 Dec 2026, so the dates read the same on every run (the Journal shows times in the local time zone) |

To add a shot, add a function to `readme_shots.rs`, call it from `readme_shots()` and add it to the
README and to this table.

## The website's shots

`site_shots` writes `site/assets/shots/<slot>-light.png` and `<slot>-dark.png` (1440 x 900) for
`site/index.html`:

| Slot | What it shows |
|---|---|
| `hero` | Layout, as `layout.png` |
| `jobs` | Jobs with a start check, as `jobs.png` |
| `cut-list` | Jobs with a cut list, as `cut-list.png` |
| `machines` | The workspace Machines, as `machines.png` |
| `roll` | An 800 x 500 point crop of the canvas with the design of `prepare-roll.png`, zoomed out so the roll shows from side to side, rendered at 2x (1600 x 1000 pixels), with the yellow band in it |
| `journal` | The Journal, as `journal.png` |
| `trace` | The Trace dialog on the rocket with its preview |
| `drawing-size` | An 800 x 500 point crop from the middle of the window, rendered at 2x (1600 x 1000 pixels): "How big is this drawing?" over Layout, for a DXF without a unit. The drawing is a rocket of 120 x 180 made by the test. Millimetres is picked, inches would be larger than the mat |
| `weeding` | The iron-on shirt sample in Prepare with a weed box and weed lines, zoomed in on them. The order numbers and the travel are switched off in Show |
| `materials` | An 800 x 500 point crop of Materials from the top left corner of its main view, rendered at 2x (1600 x 1000 pixels): the line that names the step and the list sorted by Your setting, so the materials with a setting come first, copy paper picked |
| `sample-space-stickers`, `sample-folded-paper-star`, `sample-isle-of-kerf`, `sample-screws-nuts-and-holes` | Samples of the Start page in Layout, on their own material: 800 x 500 points of the canvas, zoomed to the design with a small edge, rendered at 2x (1600 x 1000 pixels). The two drawings are the A4 landscape files, which fill the card |
| `text` | "Hello" in IBM Plex Sans SemiBold at 30 mm, cut as an Outline, and below it the same word drawn as a Centre line, selected, so its letters show faint and the Text section is open. The shots use the shipped fonts and one test font only, never this computer's |
| `steps` | A sticker sheet in two steps on permanent adhesive vinyl: step 1 "Kiss cut" (blade setting 3) holds the planet (drawn by the test) and the traced rocket, step 2 "Cut through" (blade setting 6, with a note) holds their projections with a 3 mm outline around them. Step 2 is active, so its borders lie on top and step 1 is dimmed. Nothing is selected, so the right panel shows the step's settings |
| `line-styles` | A crop of 800 x 500 of the right of the window. A small gift box net, read from `box-net.svg` in this folder, as one object: the outline Cut, the folds between the sides and of the flaps Fold, the two edges of a tear strip Tear-off and a glue guide None, drawn dotted. Inside the object the fold lines of two top flaps are picked, so the inspector's Line style row says Fold |

`site_animations` writes the animated slots: `site/assets/shots/<slot>-light.webp` and
`<slot>-dark.webp`, each with its still `<slot>-light.png` and `<slot>-dark.png` (the last frame),
all 960 x 600:

| Slot | What it shows |
|---|---|
| `live-offset` | A planet sticker (drawn by the test) with a linked outline; the distance goes 0.5 mm -> 5 mm -> 2 mm in quarter millimetres through `object.set_offset`, the command of the Outline section. The outline takes the two sparkles in and lets them go again, and the Distance field counts along |
| `shape-edit` | Jordi's donkey drawing (`assets/esel.png`), traced at 80 dpi (about 134 mm wide). The view zooms in on its belly, a double-click goes inside the object, a click picks the belly hole, and a drag moves the hole alone 3 mm up, so the thin strip under it gets thicker. The cut lines follow. The film zooms back out and ends on the whole donkey |
| `snap` | Three gift tags: two in a row, the third dragged in from below. Near the row it clicks into place, with the guide lines and the equal gap markers. The film ends with the tag still held there |
| `test-toggle` | A new Quick check, as wide as the cutting area, selected. Real clicks in its inspector section turn 8 Circles and 7 Overcut pair on and 2 Offset and closure off, then pick the Peel test and Quick check presets. The pattern re-packs after each click, and the film ends where it began |
| `test-resize` | A pattern of the peel test, small details, the mirror check and sharp tips at its narrowest, a tall block. A real drag pulls its bottom handle up, and the tests re-pack wider and wider into the thinnest strip that still fits across the cutting area (the least height of this set is wider than the mat). Snapping is off for this film, so every step of the drag shows |
| `knife-sim` | The knife simulation in Prepare, in a window of 960 x 600 points: a lacy medallion (drawn by the test, 42 mm across, with 49 holes) on a Cameo 2 whose blade FlatCraft steers, at speed 3, zoomed in on its middle. The app's playback runs at 0.25x: the blade cuts the last dots of a ring, then the six-point star, and the holder swings round every point. The film ends when the star is done |
| `auto-groups` | Five gift tags (two of the sample's tag and three at 62 %, so three small ones make a row as wide as two big ones) about the mat, selected, with the Objects panel folded to its rail (so the frame tool's prompt at the canvas's top left is not cut in half). Real clicks on the Arrange group's list and its Auto-arrange group row start the frame tool, a real drag draws a 95 x 135 mm frame, and the tags pack inside it in two rows. A real drag of the frame's right handle pulls it to 70 mm, and the small tags flow into a column of three beside the big ones while it moves (the live preview), then back to 95 mm, and they flow back. Real picks in the Auto-arrange section switch Layout to Grid and Across to Spread, and both rows line up from edge to edge. Snapping is off for this film, so every step of the drags shows |
| `auto-copy` | One gift tag at 62 %, selected. A real drag of the Objects panel's edge makes the panel as wide as the part of the window left of the crop, so the canvas starts at the crop's left edge and the frame tool's prompt shows whole. Real clicks on the Arrange group's list and its Auto-copy group row start the frame tool, and a real drag draws a frame of five columns and three rows of tags from the tag's corner while the count badge next to the pointer counts along; the 15 copies fill it when the drag lets go. A real drag of the frame's right handle pulls it to two columns, and the copies that go show faint while it moves, then back to five, and they come again. A real click turns As many as fit off, 9 is typed into Copies, and six copies go. A last drag pulls the frame to three columns, and the 9 flow into three rows of three. Snapping is off for this film, so every step of the drags shows |
| `bridges` | A paper stencil of the word BOOK (paths drawn by the test, the engine tests' `book.svg`), 45 mm tall, in the middle of the cutting area on copy paper, with the Objects panel as wide as the part of the window left of the crop. Keep is set to Stencil before the film starts, so the check's card "Parts that fall out" says "'BOOK': 4 parts fall out when you cut it.". A real click on its Auto bridges... opens the Auto bridges card: the preview puts two bridges on each of the 4 middles; 1 typed into Bridges per island makes it 4, 2 again makes it 8, and OK adds them. B starts the Bridge tool, and a real drag with Shift across the K's upper arm, aimed at 33 degrees, draws one more bridge at 30 (snapping stays on). Esc twice leaves the tool and the selection, and real clicks on the View tab and its Kept & waste show every middle held. Each step waits for the bridge worker |
| `handwriting` | A blank birthday card on the mat, in a window of 1180 x 900 points, so the crop starts in front of the ribbon's Create group. A real click on Handwriting starts the tool, a click on the card sets where the first line starts, and "Happy birthday, Anna!" and "Live long and prosper." are typed letter by letter. Apply writes them, and each line shows when it is finished. Then 90 is typed into Neatness and Apply writes both lines again, and Write it again gives one more take. |
