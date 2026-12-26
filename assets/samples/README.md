# Samples

The sample projects on Home's Start page. They are original designs made for
FlatCraft from simple geometry (polygons, circles and waves). The lettering is
IBM Plex Sans SemiBold (OFL-1.1, shipped in `assets/fonts`), turned into outlines
when the samples are made, so a sample needs no font. No third-party art or
logos. They are part of FlatCraft and licensed under MPL-2.0, like the
rest of the code.

| File | What it shows |
| --- | --- |
| make-something.flatcraft | The showcase of the README and website: "DOWNLOAD AND MAKE SOMETHING!" as a stencil (keep mode Stencil) held by Auto bridges, two ringed planets with linked 3 mm outlines, a little rocket, an Auto-copy group of stars, the line "ONE SMALL CUT FOR A MAKER" drawn as Centre line, on cardstock. It holds a design only, no test pattern. The headline is outlined lettering; the Centre line text stays a text object, since a centre line is drawn from the letters. |
| pantry-labels.flatcraft | Linked copies in a rectangular pattern: 12 pantry labels with a rim, a groove and a blank panel, on vinyl, cut with the Outlines last strategy. |
| iron-on-shirt.flatcraft | A striped sunset over "BORN TO MAKE" on heat transfer vinyl. The design is stored the right way round, and the job's mirror is Whole layout, so the cut is flipped (iron-on is cut from the back) and Cut asks nothing. |
| stencil.flatcraft | The letters C, U and T cut out of the sheet on the mat, with keep mode Stencil: the sheet is kept and the letters fall out. The letters have no closed counters, so only the letters fall out. |
| gift-tags.flatcraft | A circular pattern of 6 linked tags, each with a hole. |
| window-star.flatcraft | Paper cut work: an eight-point star with 25 inner shapes, cut from the inside out. |
| maker-quotes.flatcraft | Seven vinyl stickers: the six short maker quotes of the About dialog and "Eat. Sleep. Make. Repeat.", in solid capitals inside a 3 mm frame band, each author's name a separate object. |

Every stroke and gap a blade cuts is wide enough for its material: 1 mm on vinyl
and iron-on, 0.8 mm on cardstock and 0.5 mm on paper. The test
`every_cut_stroke_and_gap_is_wide_enough_for_its_material` checks it. The test
`every_part_can_be_weeded` finds parts of vinyl and iron-on under 2 mm in both
directions, which nobody can hold; only dots of letters may be that small. Lines
drawn with a pen need neither. Text drawn as Centre line is one stroke with nothing to weed, so the
check leaves it out, and its small bends where strokes meet are the only tight
curves a sample may have. The small notches IBM Plex cuts into some joins for print (ink traps)
are closed when the lettering is outlined, since vinyl has no ink to trap.

Each file is a FlatCraft project: a zip archive with `project.json`, the sources
and a `thumbnail.png` that the Start page shows. The files are written by the
test `regenerate_samples` in `crates/flatcraft/tests/all/samples/`, which holds the
designs, one file per example:

    cargo nextest run --workspace --locked -E 'test(/^samples::regenerate_samples$/)' --run-ignored only

With `FLATCRAFT_SAMPLES="make-something"` in front it writes only the files named
there. `cargo xtask sample-pictures make-something` renders the window with that file
open to `target/sample-pictures` (it needs a GPU).

The test `the_bundled_samples_are_the_designs_of_this_file` fails when the
`project.json` of a file and its design no longer agree. A sample always opens as a new untitled copy; the
bundled file is never written.
