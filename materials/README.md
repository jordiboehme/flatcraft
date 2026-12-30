# FlatCraft materials

This folder is the material database of FlatCraft. It is plain TOML files, one file per thing, so you can read it, fix it and add to it with a text editor. The file name is the id. Comments in the files say where a number came from.

## What is in here

- Blades (`blades/`): a blade a machine can use, with the range of its depth numbers when you set the depth by hand. A blade can also have its angle (`angle_deg`) and its offsets (`[[offsets]]`): the plotter profiles and the offset in mm. Say in a comment where the offset is from. FlatCraft does not show that. A blade to pick by name has a `maker`, a `name` that starts with it, one `offset_mm` for every plotter and a few words what it is for (`suits`). It can have its angle, the thickness of its shank (`shank_mm`) and one more sentence (`note`). Leave the angle out when the maker prints none. A blade file with a `maker` needs FlatCraft 0.6.0 or newer.
- Machines (`machines/`): a plotter model. It lists its blades, its plotter profiles in FlatCraft, and two mappings that tell what its force and speed numbers mean in grams and mm/s.
- Types (`types/`): a kind of material, like permanent adhesive vinyl or light cardstock. A type has the facts (thickness or weight, backing, cut intent, overcut, corner mode, mat grip, tips) and a starting value for each machine.
- Products (`products/<brand>/`): one maker's product, like ORACAL 651 for Europe. A product carries facts only: who makes it, the datasheet and what is known about it. It borrows its starting values from its type and learns from reports.
- Reports (`reports/`): cuts somebody rated on a machine. They are the only place where values are learned from. A report for a product lives in `reports/<product id>/`. A report where the product is not known lives in `reports/_type/<type id>/` and counts for the type only.

Nothing is guessed. A fact that is not known stays out of the file.

## Raw numbers and grams

FlatCraft stores what you set, and translates when it reads. A cut is saved with the force and speed numbers of the machine, plus the id of the mapping that was valid at that time. When FlatCraft reads it, the mapping turns the number into grams (force) or mm/s (speed). When a mapping is measured better, the numbers in the files stay as they are, and every cut is translated again with the new mapping on the next read.

## The two edges and the suggestion

Every rated cut says one of three things: too shallow (it did not cut through), worked, or too deep (it cut into the backing or the mat). From these cuts FlatCraft finds two edges on the force scale: the force where the cut starts to go through, and the force where it starts to go too deep. The suggestion is the force with the lowest expected cost. A cut that goes too deep counts twice as bad as one that is too shallow, because a shallow cut costs one more pass, while a deep cut scores the mat and dulls the blade. So with data the suggestion leans a little shallow. The working range is the stretch around it where a cut has a good chance to work.

With no cuts at all, the suggestion is the starting value of the type, and FlatCraft calls it a "Starting guess". More rated cuts move it, and the confidence word grows with them.

## Your setting

When you cut a material and it worked, you can save those values as your setting. Your setting is shown first for that material on that machine, before the suggestion. It stays until a newer cut of yours with the same values fails. Your setting never goes into this folder: your cuts stay on your computer.

## How to measure the anchors of a machine

The mappings of a machine are a few anchors each: a number of the machine and what it is physically. Three or more anchors per axis, rising in both columns.

Force: put a kitchen scale under the blade holder, and read the grams the blade presses with at force 5, 10, 20 and 33. The result replaces the anchors in the `[force]` table of the machine file, and the `mapping` id of the machine changes with it (change it by hand, a date works well).

Speed: draw one straight 200 mm line, cut it with the pen with 5 passes and reverse alternate passes on, at speed 1, 5 and 10. Time each run with a phone, and divide 1000 mm by the seconds. Long lines keep the share of acceleration small. The numbers go into both places:

- the `mm_s` anchors in the `[speed]` table of the machine file, and
- `TimeModel::PROVISIONAL` in the code (`mm_per_s_per_speed`).

A test keeps the two together: the speed mapping of the Cameo 2 at 1, 5 and 10 must equal `PROVISIONAL.mm_per_s_per_speed` times the speed. Timing real jobs on the test sheet (open question 20 of `docs/protocol/gpgl.md`) stays the later cross-check.

## How to add a report

Cut a force ladder (or a few cuts) on the machine, and rate each cut: with Rate this cut in Prepare or Rate... in Jobs. Then write the result as one TOML file:

1. Pick the folder: `reports/<product id>/` when you know the product, else `reports/_type/<type id>/`.
2. Name the file freely, for example `2026-12-jordi-1.toml`. The folder must match the product or type inside the file.
3. Copy the layout of an existing report: `schema`, `app`, `product` and `type`, `reported_as` (what the roll says), `machine`, `mapping` (the mapping id of the machine at the time), `blade`, `blade_depth`, `blade_age`, `cut_intent`, `date` as `YYYY-MM`, `origin`, and one `[[cut]]` per cut with `speed`, `force`, `passes` and `result`.
4. Keep every number inside the range of the machine. The data check refuses a report outside it.
5. Run `cargo test -p flatcraft-materials` before you commit. It checks every file.

The text in the files never uses the long dash. Use a normal hyphen.
