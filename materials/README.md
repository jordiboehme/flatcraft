# FlatCraft materials

This folder is the material database of FlatCraft. It is plain TOML files, one file per thing, so you can read it, fix it and add to it with a text editor. The file name is the id. Comments in the files say where a number came from.

## What is in here

- Blades (`blades/`): a blade a machine can use, with the range of its depth numbers when you set the depth by hand. A blade can also have its angle (`angle_deg`) and its offsets (`[[offsets]]`): the plotter profiles and the offset in mm. Say in a comment where the offset is from. FlatCraft does not show that. A blade to pick by name has a `maker`, a `name` that starts with it, one `offset_mm` for every plotter and a few words what it is for (`suits`). It can have its angle, the thickness of its shank (`shank_mm`) and one more sentence (`note`). Leave the angle out when the maker prints none. A blade file with a `maker` needs FlatCraft 0.6.0 or newer.
- Machines (`machines/`): a plotter model. It lists its blades, its plotter profiles in FlatCraft, and two mappings that tell what its force and speed numbers mean in grams and mm/s. `starts_like` or `starts_from` names a machine whose starting values it takes (see below).
- Types (`types/`): a kind of material, like permanent adhesive vinyl or light cardstock. A type has the facts (thickness or weight, backing, cut intent, overcut, corner mode, mat grip, tips) and the starting values, one `[[start]]` per machine.
- Products (`products/<brand>/`): one maker's product, like ORACAL 651 for Europe. A product carries facts only: who makes it, the datasheet and what is known about it. It borrows its starting values from its type and learns from reports.
- Reports (`reports/`): cuts somebody rated on a machine. They are the only place where values are learned from. A report for a product lives in `reports/<product id>/`. A report where the product is not known lives in `reports/_type/<type id>/` and counts for the type only.

Nothing is guessed. A fact that is not known stays out of the file.

## Raw numbers and grams

FlatCraft stores what you set, and translates when it reads. A cut is saved with the force and speed numbers of the machine, plus the id of the mapping that was valid at that time. When FlatCraft reads it, the mapping turns the number into grams (force) or mm/s (speed). When a mapping is measured better, the numbers in the files stay as they are, and every cut is translated again with the new mapping on the next read.

## Starting values per machine

A `[[start]]` in a type or product is for one machine and in its own numbers. It always wins on that machine. A machine without one gets its value from the machine that its file names:

- `starts_like = "silhouette-cameo-2"`: the same numbers. For models that press alike.
- `starts_from = "silhouette-cameo-4"`: the numbers worked out. The force goes through the grams of both machines and the speed through mm/s. Both are rounded down to a whole step and stay inside the range of the machine, so the cut never presses harder than on the machine it comes from, except at force 1, the lowest there is. Blade depth and passes stay. The card in the app says "Worked out from the Cameo 4."

A machine file has one of the two, or none. The machine it names may take its values from another one itself: the Cameo 5 Alpha from the Cameo 5, that one from the Cameo 4, and that one like the Cameo 2. The data check refuses an unknown name and a circle.

A material you made yourself often has a starting value for one plotter only. When the row above finds nothing, that value is worked out for the others in the same way. When it has values for several plotters, the one that presses the least is taken.

Both machines need a `[force]` table. A cutter whose panel sets the force has none, so nothing is worked out for it.

Every plotter model has a file of its own, also when the numbers are the same, because its name is what people read, and cuts of two models are not cuts of one machine.

## What to set on a panel

Some cutters take their force from their own panel. A `[[panel]]` in a type says what to set there, as a reminder in the app. It is never sent and never worked out from anything else:

- `profiles`: the ids of the plotter profiles it is for. A preset of your own that comes from one of them has it too.
- `force_g`: the force in grams.
- `speed_mm_s`: the speed. The app leaves it out when the job sends one.
- `blade_out_mm`: how far the tip of the blade sticks out of its holder.

A type without one says "No value known yet. Start with the test cut."

## The two edges and the suggestion

Every rated cut says one of three things: too shallow (it did not cut through), worked, or too deep (it cut into the backing or the mat). From these cuts FlatCraft finds two edges on the force scale: the force where the cut starts to go through, and the force where it starts to go too deep. The suggestion is the force with the lowest expected cost. A cut that goes too deep counts twice as bad as one that is too shallow, because a shallow cut costs one more pass, while a deep cut scores the mat and dulls the blade. So with data the suggestion leans a little shallow. The working range is the stretch around it where a cut has a good chance to work.

The suggestion never goes against your own cuts on the same model with the same blade, blade depth and passes. It stays below the lowest force you rated too deep (except at force 1) and above the highest force that did not cut through (except at the top force). When a cut worked, it stays between the lowest and the highest force that worked. For each of the three results your cuts at the suggested speed decide, and those at other speeds only when there is none at that one. When two ratings contradict each other, the one at the suggested speed counts, and at the same force the later one. Two others that contradict each other set no limit: all cuts are weighed together there, and the ratings that contradict nothing still hold.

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
