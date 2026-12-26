# Samples

The sample projects on Home's Start page. They are original designs made for
FlatCraft: simple geometry, own drawings and lettering in IBM Plex (OFL-1.1,
shipped in `assets/fonts`). Names, dates and labels are text objects or
Handwriting objects, so people can change them; other lettering is outlines. A
Handwriting object keeps its finished strokes in the file, so a sample opens
without a handwriting model. No third-party art or logos. They are part of
FlatCraft and licensed under MPL-2.0, like the rest of the code.

The cards, their order and their texts are in `crates/flatcraft/src/ui/samples.rs`.
A card with a choice opens the first file named here with a click on its picture.

## To cut

| File | What it shows |
| --- | --- |
| make-something | The showcase of the README and website, in four steps on three sheets of card: ringed planets and a rocket in blue and orange with white backs, a stand with a fold line, sparkles with linked outlines (Offset), the headline "DOWNLOAD AND MAKE SOMETHING!" as a stencil held by Auto bridges, an Auto-copy group of stars, a line drawn as Centre line and one in Handwriting. |
| space-stickers | 24 stickers of one piece each in one colour of vinyl: pixel aliens, planets, rockets, a cat in space and more. |
| eat-sleep-make-repeat | Four lines of block letters on iron-on vinyl. The design is stored the right way round, and the job's mirror is Whole layout, so only the cut is flipped. |
| tape-labels-vinyl, tape-labels-paper | Labels for audio cassettes, their cases and VHS tapes: in one colour of vinyl, or drawn with two pens and cut, on two sheets. |
| disk-labels | Labels for 3.5 and 5 1/4 inch floppy disks and tabs for the notch, drawn with two pens and cut. |
| workshop-warning-signs | Nine signs in one colour of vinyl, for a home workshop. |
| kitchen-jar-labels | Nine labels, each with a picture and a name. |
| labels-for-parts-boxes | 24 labels with screws in true size; five have no name yet. |
| folded-paper-star | Nine linked leaves with fold lines cut as dashes. Sixteen leaves make a star. |
| maker-quotes | Seven vinyl stickers: the six short maker quotes of the About dialog and "Eat. Sleep. Make. Repeat.", in solid capitals inside a 3 mm frame band, each author's name a separate object. |

## To draw with a pen

Two pens, blue and red, each a step of its own; nothing is cut. Each drawing comes
in three files: `<name>-a4`, `<name>-a4-landscape` and `<name>` for 12 x 12 inch
paper. All three say the same.

| File | What it shows |
| --- | --- |
| isle-of-kerf | A map of an island made up for FlatCraft. |
| solar-system | The Sun, eight planets, the Moon and two eclipses. |
| screws-nuts-and-holes | Metric screws from M2 to M12 in true size, with holes, drills and keys. |
| wood-screws | Wood screws, pilot holes, bits and wall plugs. |
| 3d-printing | Threaded inserts, gaps, walls and temperatures. |
| cutting-plotter | How the knife works, the blades and a good test cut. |
| stitches-needles-and-thread | Eleven stitches in true size, needles and tension. |
| electronics-for-now-and-then | The LED and its resistor, the colour code, the breadboard and the meter. |

## The rules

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
and, when a card shows it, a `thumbnail.png` in the size of the card, with only the sheet on it. The files are written by the
test `regenerate_samples` in `crates/flatcraft/tests/all/samples/`, which holds the
designs, one file per example:

    cargo nextest run --workspace --locked -E 'test(/^samples::regenerate_samples$/)' --run-ignored only

With `FLATCRAFT_SAMPLES="make-something"` in front it writes only the files named
there. `cargo xtask sample-pictures make-something` renders the window with that file
open to `target/sample-pictures` (it needs a GPU).

The test `the_bundled_samples_are_the_designs_of_this_file` fails when the
`project.json` of a file and its design no longer agree. A sample always opens as a new untitled copy; the
bundled file is never written.
