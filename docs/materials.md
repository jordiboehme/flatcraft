# Materials

"Measure twice, cut once." FlatCraft ships a material database, so a first cut does not begin with a blank form. It holds kinds of material (types, like permanent adhesive vinyl or light cardstock) and, for some, the products of one maker (like ORACAL 651). The files are plain TOML in the `materials/` folder of the repository; `materials/README.md` explains the layout and how to add a report.

Values are starting points, not promises: blades wear, batches differ, and a test cut is cheaper than a ruined sheet. FlatCraft says "Starting guess" for every material nobody has rated a cut of yet, and it gets better as cuts are rated.

The database ships inside the app and updates with new app versions. Nothing is downloaded, and nothing you cut leaves your computer. Sharing your own settings with other people may come later.

This page is the guide to the database: types and products, your setting and FlatCraft's suggestion, what the numbers mean, the force ladder, where the starting values of the 14 shipped types for each Silhouette plotter come from (the range the public sources gave, and why I picked what I picked), and the sources, listed by address only. The values are written in my own words, no table was copied.

## Types and products

A type is a kind of material: permanent adhesive vinyl, smooth iron-on, light cardstock. It holds the facts (thickness or weight, backing sheet, cut intent, overcut, corner mode, mat grip, tips) and the starting values for the plotters I found some for. FlatCraft ships 14 types in four groups: Vinyl, Iron-on, Paper and card, and Film and other.

A product is one maker's material, like ORACAL 651 (EU). It belongs to a type, borrows the type's starting values and adds its own facts (maker, region, thickness). Cuts rated on a product count for it first, and the type's cuts help while the product has only a few. The first products are the ORACAL vinyls 631, 641, 651 (EU and US), 751C and 951.

The material picker (the Material row of the Job panel in Layout, and the Material group of the Prepare bar) starts with a search field: type a few letters of a brand, a product or a type. Under it "Recent" (the last materials you cut) and "Tried on this machine" (materials that cut well here before), then the groups, each type by name with its products indented under it. Last comes "Browse materials...", which goes to Materials. Hover a material to read its card: the tips, the values it cuts with on the job's plotter, the mat grip, the backing sheet and a test cut hint when you never cut it.

Your own materials are copies of a type or product that you name yourself. They live in your FlatCraft settings folder and never go into the shipped data. Make them in Materials: "New material..." starts one from the closest type, and "Make my own copy" copies a built-in one so you can change its facts. When a product of yours turns up in the database later, Materials offers to link the two, so your cuts count for it.

## Your setting and FlatCraft's suggestion

For a step, FlatCraft looks for values in this order:

1. Your setting: the values of your newest cut that worked, for that material on that machine. A cut becomes your setting when you tap Worked on the note after the cut, or answer "How did it go?" with "Yes, all the way" and "No, or a faint line". Your setting always wins over the database. A new app version with new data never moves it. Only a newer cut of yours, of the same material on the same machine, ends it: one rated too shallow at the setting's force or above, or too deep at its force or below. "Something else went wrong" never ends your setting.
2. FlatCraft's suggestion: what all rated cuts say for that material (your own cuts, the reports shipped with the app, and the starting value of the type). With no cuts at all it is the starting value of the type. It never goes against your own cuts on the same model with the same blade, blade depth and passes: it stays below the force you rated too deep (except at force 1, there is nothing below it), above the one that did not cut through (except at the top force), and at what worked. Your cuts at the suggested speed count first. When you have none there that were too deep, those at your other speeds count, and the same goes for not through and for worked. When two of your cuts contradict each other, the one at the suggested speed counts, and at the same force the later one. Two at different forces that contradict each other set no limit, and all your other cuts still do. The suggestion stays visible next to your setting, so you can always see what FlatCraft would pick.
3. Nothing: a material of your own without any starting value and without rated cuts. FlatCraft does not invent a force. Cut a force ladder to find it, or type a force for the step.

Speed, force and passes set on the step itself win over all of them, for that step only. Values sent to a plotter are always kept inside the plotter's own ranges, and the card says so when it clipped one.

The material's card says where its values come from: "Your setting: speed 5, force 11, 1 pass, blade 1." or "FlatCraft suggests speed 5, force 10, 1 pass, blade 1." The start check names the same values and their source before the knife moves.

The suggestion comes with a word for how much it stands on:

- Starting guess: nobody has rated a cut of this yet. It is the starting value of the type. Measure twice, cut once: start with a test cut or a force ladder.
- A few cuts: some rated cuts, but they do not pin the force down yet.
- Well tested: enough rated cuts, and they agree on a narrow window.
- Dialled in: your own cuts found both edges of the window. This one is yours now.

How it works, in short: every rated cut says too shallow (it did not cut through), worked, or too deep (it went into the backing or the mat). From these FlatCraft finds the two edges of the window where a cut works, and picks a force a little on the gentle side, because a re-cut is cheaper than a sliced backing sheet. `materials/README.md` has the details.

Two more rules:

- A setting belongs to the blade it was made with. Add your blades with "Add tool..." in Machines. A blade step takes the blade you pick in Prepare, or on "Automatic" the one this material was last cut well with, else the one that was last in the machine. A setting made with another blade is not used as yours, and it comes back with its blade. A blade without cuts of its own starts from your cuts with another blade of the same angle, else from the values FlatCraft ships for the material, and the line under them says so. Where FlatCraft ships none for your plotter, set force and speed by hand.
- Only a job that ran to the end can be rated. For a job that stopped half way, send it again and rate that one.

## The Materials workspace

The materials have a workspace of their own. These ways lead there:

- Pick Materials in the workspace list, or press Cmd+6 (Ctrl+6 on Windows and Linux) or Cmd+Shift+M (Ctrl+Shift+M).
- "Browse materials..." at the end of the material picker, and the button next to the material on the Job card.
- "Open in Materials..." in the Material list of the Prepare bar.
- "Go to Materials" in Settings.

Materials works on the step you came from. The line at the top names it, like "Puts materials on: Felt coasters" or, in a design with more steps, "Puts materials on: Kiss cut of Felt coasters". The button beside it takes you back to where you were. When you come from Home you only look around: click the tab of an open design to work on it.

- The list: every type and product with your setting, FlatCraft's suggestion, the blade, how sure it is, the thickness, the backing and the mat tack, in your machine's numbers or in grams and mm/s. Search and filter by type, brand and what you know. Click a column to sort. Double-click a row or press Enter to put it on the step named at the top.
- The details: your setting, the suggestion with the range that cuts, "Use this" and Lower, Standard and Higher for this step. Then the actions: Use this material, Save as my setting (for a setting you already know), Cut a force ladder, Narrow it down, Add a result (for a cut you made with another app) and Make my own copy. Link to, Edit and Delete are always there. They work for your own materials. For a built-in one they are dimmed, and their card says why. Under them the facts, the tips, your notes and every rated cut. Leave a cut of yours out of the fit, or hide a report that does not match what you see.
- The graph: speed across, force up in grams. Each type is a shaded area where it and its products cut. The picked material shows its starting value, "Start here" and every rated cut as a mark: round for worked, a triangle up for too shallow and down for too deep, filled for your own cuts and outlined for reports. A fresh install shows every type with a value for this machine as a shaded area (all 14 on a Cameo 2) and no dots yet.
- Export machines (Cricut Design Space, Silhouette Studio and the others) show "-" for the values: they cut from their own app, so FlatCraft has no numbers for them.

## The scale

- Speed: 1 (slowest) to 10 on a Cameo 1, 2 and 3 and a Portrait 1, and to 30 on the newer ones. The database stores the number you set on the machine and translates it to mm/s when it reads it.
- Force: 1 to 33, on the Cameo 5 Alpha models 1 to 40. It is a scale from the plotter's lightest to its strongest blade pressure, not a unit. On a Cameo 2 it is about 7 grams per unit, about 231 grams at 33 (the mapping in `materials/machines/silhouette-cameo-2.toml`, from public sources until it is measured with a kitchen scale; see `materials/README.md`). Every machine counts force in its own numbers, and FlatCraft translates them through grams, so cuts from one machine can help on another.
- Blade: the number on the manual ratchet blade, 1 to 10. Each step shows about 0.1 mm more blade. FlatCraft never sends it: you turn the blade by hand, and the job shows the number as a reminder. A blade without a numbered cap gets no number. These numbers are only on Silhouette blades. On every HPGL cutter FlatCraft names none, until you turn on Has a numbered cap for a blade in Machines.
- Passes: how often the blade runs over each line.
- Mat tack: how sticky the cutting mat should be (light, standard or strong). A recommendation only.
- Corner mode: what the blade does at a sharp corner when FlatCraft steers it (host knife compensation): swivel on the spot (the arc), or lift and overshoot. See "Corner mode" below.
- Backing sheet: the material sits on a liner, like vinyl. Small loose parts stay on it until transfer tape lifts them. Paper and card have none, so the middle of an O falls out.

Many sources are written for newer machines with an automatic blade. Their force and blade numbers use the same scale, and I use them as a second opinion next to the sources written for manual blades.

## The force ladder

"Ten minutes now saves a roll later." A force ladder is a row of small squares, each cut at its own force, from gentle to firm. Peel them, find the first square that comes out clean without scoring the backing, and you know the force for that material.

- In the app: add a test pattern (Test pattern in the Create group of the ribbon, or Test patterns on Home) and pick "Force only", or switch on the force ladder in any test pattern. Its inspector sets the first force, the step between squares and how many squares (2 to 7); the hardest one must stay inside the plotter's force range.
- For agents: `materials.force_ladder` adds a ladder for one material as a new step of the job: 7 squares around FlatCraft's suggestion, from about 70 to 140 percent of the suggested force in grams, kept inside the plotter's force range. With no suggestion yet it starts around the middle of the range.

After the cut, "How did it go?" shows the ladder as a grid: one row per square, with "Not through", "Through, backing fine", "Backing cut" and "Skip". Rate the squares you peeled and skip the rest. FlatCraft learns from every rated square, and a worked square can become your setting with "Save as my setting" in Materials.

## How I pick a value

1. Collect the values for the material from several public sources (below).
2. Where the sources agree, take that value. Where the plotter's maker names a value of its own and the others do not speak against it, take that one.
3. Where they disagree, take the gentler end of the range most sources share: less blade and less force. A cut that does not go through costs one more pass; a cut that goes too deep scores the mat and dulls the blade. A single value far below or above all the others does not set the start.
4. For speed, take the speed the plotter's maker suggests. When corners or small details tear, go slower.
5. Every plotter model gets its own value. Where no list names a model it gets a careful guess, and the table marks it.
6. Overcut stays at FlatCraft's default of 0.5 mm, and track enhancing stays off (it is for long material fed without a mat).

## The types

None of these values was checked on a real cut yet. Glitter and flock iron-on are the least certain: their sources disagree the most.

| Id | Name | Group | Mat tack | Backing |
|---|---|---|---|---|
| `adhesive-vinyl-permanent` | Adhesive vinyl (permanent) | Vinyl | standard | yes |
| `adhesive-vinyl-removable` | Adhesive vinyl (removable) | Vinyl | standard | yes |
| `heat-transfer-vinyl` | Heat transfer vinyl (smooth) | Iron-on | standard | yes |
| `heat-transfer-vinyl-glitter` | Heat transfer vinyl (glitter) | Iron-on | standard | yes |
| `heat-transfer-vinyl-flock` | Heat transfer vinyl (flock) | Iron-on | standard | yes |
| `sticker-paper` | Sticker paper | Paper and card | light | yes |
| `copy-paper` | Copy paper | Paper and card | light | no |
| `cardstock-light` | Cardstock (light, about 160-200 g/m2) | Paper and card | light | no |
| `cardstock-heavy` | Cardstock (heavy, about 250-300 g/m2) | Paper and card | strong | no |
| `kraft-paper` | Kraft paper | Paper and card | light | no |
| `vellum` | Vellum | Paper and card | light | no |
| `stencil-film` | Stencil and masking film | Film and other | standard | yes |
| `window-cling` | Window cling | Film and other | light | yes |
| `magnet-sheet-thin` | Printable magnet sheet (thin) | Film and other | strong | no |

The starting values of the Silhouette plotters, as blade / speed / force / passes. The blade is the manual ratchet blade.

| Id | Cameo 1, 2, 3, Portrait 1 | Cameo 4, 4 Plus, 4 Pro | Portrait 3, 4 | Cameo 5, Pro MK-II | 5 Alpha, 5 Alpha Plus |
|---|---|---|---|---|---|
| `adhesive-vinyl-permanent` | 1/5/10/1 | 1/5/10/1 | 1/5/10/1 | 1/5/8/1 | 1/5/9/1 (g) |
| `adhesive-vinyl-removable` | 1/5/10/1 | 1/5/10/1 | 1/5/10/1 | 1/5/8/1 | 1/5/9/1 (g) |
| `heat-transfer-vinyl` | 2/8/4/1 | 2/8/4/1 | 2/8/4/1 | 2/8/4/1 | 2/8/4/1 (g) |
| `heat-transfer-vinyl-glitter` | 3/4/18/1 | 3/4/18/1 | 3/4/18/1 (g) | 3/4/11/1 | 3/4/13/1 (g) |
| `heat-transfer-vinyl-flock` | 2/4/14/1 | 2/4/14/1 | 2/4/14/1 (g) | 2/4/9/1 (g) | 2/4/10/1 (g) |
| `sticker-paper` | 2/8/14/1 | 2/8/14/1 | 2/8/14/1 | 2/8/9/1 (g) | 2/8/10/1 (g) |
| `copy-paper` | 2/10/15/1 | 2/10/15/1 | 2/10/15/1 | 2/10/10/1 (g) | 2/10/12/1 (g) |
| `cardstock-light` | 3/4/20/1 | 3/4/20/1 | 3/4/20/1 | 3/4/14/1 (g) | 3/4/16/1 (g) |
| `cardstock-heavy` | 7/2/33/1 | 7/2/33/1 | 7/2/33/1 (g) | 7/2/23/1 (g) | 7/2/27/1 (g) |
| `kraft-paper` | 3/3/20/1 | 3/3/20/1 | 3/3/20/1 (g) | 3/3/14/1 (g) | 3/3/16/1 (g) |
| `vellum` | 1/6/19/1 | 1/6/19/1 | 1/6/19/1 (g) | 1/6/13/1 (g) | 1/6/15/1 (g) |
| `stencil-film` | 1/5/4/1 | 1/5/4/1 | 1/5/4/1 (g) | 1/5/4/1 (g) | 1/5/4/1 (g) |
| `window-cling` | 2/8/14/1 | 2/8/14/1 | 2/8/14/1 (g) | 2/8/9/1 (g) | 2/8/10/1 (g) |
| `magnet-sheet-thin` | 4/1/30/1 | 4/1/15/1 | 4/1/25/1 | 4/1/15/1 (g) | 4/1/18/1 (g) |

"(g)" is a careful guess: no list names that model. On the Portrait 3 and 4 it is the number of the Cameo 4, which presses the same. On the newer Cameos FlatCraft works it out, so that the blade presses about as hard as on the model before, never harder except at force 1, the lowest there is: the Cameo 5 and the Pro MK-II from the Cameo 4, and the Alpha models from the Cameo 5. Force and speed are rounded down to a whole step. The card in the app says "Worked out from the Cameo 4." The guesses for stencil film and magnet sheets on the Cameo 5 are picked by hand.

A material of your own often has a starting value for one plotter only. FlatCraft works it out for the other Silhouettes in the same way. It never does that for a cutter whose panel sets the force.

### Cutters with a panel

The Jinka XL Pro 721 and 1351, the Vevor SK-720T and EH-720TS and the USCutter MH MK2 take their force from their own panel. FlatCraft cannot send it, so for these it only reminds you what to set, in one quiet line on the Job card and in the start check: "Set on the panel: about 70 g and 200 mm/s. Let the blade stick out 0.15 mm." When your preset sends a speed, the line leaves the speed out.

| Id | Force | Speed | Blade out |
|---|---|---|---|
| `adhesive-vinyl-permanent` | 70 g | 200 mm/s | 0.15 mm |
| `adhesive-vinyl-removable` | 70 g | 200 mm/s | 0.15 mm |
| `heat-transfer-vinyl` | 70 g | 200 mm/s | 0.15 mm |
| `heat-transfer-vinyl-flock` | 100 g | 200 mm/s | 0.3 mm |
| `sticker-paper` | 80 g | 200 mm/s | 0.15 mm |

Grams differ from plotter to plotter, so start with a test cut. For every other type the line says "No value known yet. Start with the test cut.": I found nothing solid, so there is no number. The test cut works without one, because the force comes from the panel. A preset of your own has the line of the cutter it comes from. A product of your own has the line of its type. A kind of material of your own has no number, because its file does not say what you made it from. The Skycut has no line, because its force is not in grams, and File Output has none, because nobody knows which cutter reads the file.

The plotters press differently. Force 33 is about 210 g on the Cameo 4 models and the Portrait 3 and 4 and about 300 g on the Cameo 5 and the Pro MK-II, and on the Alpha models the scale goes to 40 for the same 300 g. So a number of one group is not simply right on another one. Speed is the same on all of them: the number is centimetres per second.

These values are new in 0.6.0. Up to 0.5.0 only the Cameo 2 had any, and some of them were too weak or slower than they had to be. What you know does not move: "Your setting", your rated cuts, values you typed on a step and your own kinds of material keep their numbers. FlatCraft's suggestion stands on the rated cuts and the starting value together, so for a material you rated without a setting it may move a little with the better start. It still keeps to what you rated, also when the new start has another speed.

The "Start with a test cut" hint shows for every material that has no cut in the cut log on this computer. Any send counts, a file export too.

Its buttons put the peel test or a force ladder on a free spot of the mat. When the mat has no room for one, its button says "Test in a new project" or "Ladder in a new project". The new project has the same machine, mat and material, and the peel test also takes the step's own speed, force, passes and blade setting. A ladder project holds the ladder alone, as its only step. Nothing is cut by itself there: load a spare piece, then press Send. The design stays open in its tab. Once you rate the ladder, FlatCraft's suggestion follows, and a step of the design that cuts with the suggestion uses the new values. Your setting, or values you set by hand, stay as they are.

Each type also carries one or two tips (which side goes up, how to weed). The picker shows them when you hover a material, and the Job card shows them under "Material tips". Your own notes on a material stay separate and are never overwritten.

## Per material

The source numbers (S1 and so on) point to the list at the end.

### `adhesive-vinyl-permanent` - Adhesive vinyl (permanent)

- Found: blade 1 to 2, force 8 to 15, speed 5 (S1, S4, S5, S9, S10). Most sources give blade 1 and force 8 to 11.
- Picked: blade 1, force 10, speed 5, the plotter maker's own value. It was force 8 up to 0.5.0, the gentle end.
- Cameo 5 models: force 8, because they press up to 300 g instead of 210 g.
- Mat: sources split between light and standard (S16); standard keeps a slippery liner from shifting.

### `adhesive-vinyl-removable` - Adhesive vinyl (removable)

- Found: blade 1, force 8 to 10, speed 5 (S1, S4, S5); one source says it wants a little less pressure than permanent vinyl (S10).
- Picked: blade 1, force 10, speed 5, the plotter maker's own value (force 8 up to 0.5.0). On the Cameo 5 models force 8, as for permanent vinyl. The tip says to go one or two lower if the backing shows deep lines.

### `heat-transfer-vinyl` - Heat transfer vinyl (smooth)

- Found: blade 2 (all sources), force 2 to 6, speed 4 to 8 (S1, S2, S4). One maker's chart gives force 2 for its thinnest film; most give 4 to 6.
- Picked: blade 2, force 4, speed 8, the plotter maker's own value (speed 5 up to 0.5.0). The one list that names the Cameo 5 has speed 8, too (S17).
- Mirror: iron-on is cut from the back with the clear, shiny carrier down, so the design is cut mirrored (S3, S11). The iron-on types have "Cut from the back" on. FlatCraft mirrors the cut itself: Prepare asks once per job how to mirror it (Whole layout, Each group in place or Off), and Send waits for the answer. When a job gets its first iron-on step, or loses its last one, the answer is cleared: a job with no iron-on left is cut the right way round, and one with iron-on asks again. A second iron-on layer keeps the answer. The design stays the right way round in Layout, so the tip says "Cut with the shiny carrier side down" and never asks you to mirror the design by hand.

### `heat-transfer-vinyl-glitter` - Heat transfer vinyl (glitter)

- Found: blade 3 to 5, force 11 to 33, speed 4 to 5 (S1, S2, S4, S10). The manufacturer's guide says force 33 at blade 3; two shop charts say 18 to 21 at blade 4; one automatic-blade row says 11.
- Picked: blade 3, force 18, speed 4. The gentle end of the middle group. Glitter is the toughest iron-on: expect to raise the force after the test cut.
- Cameo 5 models: force 11, what a dealer prints for the Cameo 4 and 5 together (S17).
- Portrait 3 and 4: the one list I found is at the top of the scale (S5), far from all the others, so I start with the value of the Cameo 4.
- Least certain: the sources are far apart (force 11 to 33), so this is one of the two least certain types. Do the test cut.

### `heat-transfer-vinyl-flock` - Heat transfer vinyl (flock)

- Found: blade 2 to 4, force 14 to 33, speed 4 to 5, one or two passes (S1, S2, S4, S10, S11).
- Picked: blade 2, force 14, speed 4, one pass. Blade 2 is the gentle end of the blade range; if the flock does not come free, turn the blade to 3 before you raise the force much.
- Portrait 3 and 4, Cameo 5 models: no list names them. On the Portrait 3 and 4 the same values, on the Cameo 5 models FlatCraft works out a careful guess.
- Least certain: the sources are far apart (force 14 to 33, one or two passes), so this is one of the two least certain types. Do the test cut.

### `sticker-paper` - Sticker paper

- Found for a cut through the sticker layer only (a kiss cut): blade 2 to 3, force 14 to 20, speed 4 to 8 (S7, S8, S15). The manufacturer's value (blade 3, force 33, two passes) is for cutting through the whole sheet, so it does not count here.
- Picked: blade 2, force 14, speed 8, the plotter maker's own value for a kiss cut (speed 4 up to 0.5.0).
- Cameo 5 models: no list names them, FlatCraft works out a careful guess.

### `copy-paper` - Copy paper

- Found: blade 2 to 3, force 15 for slightly heavier office paper, speed 5 to 10 (S6, S11); the plotter's maker says thin paper needs a low force (S12).
- Picked: blade 2, force 15, speed 10, the plotter maker's own value. It was force 10 and speed 5 up to 0.5.0, which was too weak.
- Cameo 5 models: no list names them, FlatCraft works out a careful guess.

### `cardstock-light` - Cardstock (light, about 160-200 g/m2)

- Found: blade 3 to 6, force 10 to 29, speed 3 to 10 (S1, S4, S6, S7, S9, S11). A reader with this plotter model says its software suggests blade 3 for card (S7).
- Picked: blade 3, force 20, speed 4, the plotter maker's own value, in the middle of what readers use (force 14 to 24). It was force 10 and speed 3 up to 0.5.0, which was too weak.
- Cameo 5 models: no list names them, FlatCraft works out a careful guess.

### `cardstock-heavy` - Cardstock (heavy, about 250-300 g/m2)

- Found: blade 7, force 33, speed 1 to 3, one or two passes (S6, S13, S14).
- Picked: blade 7, force 33, speed 2, one pass. Every source is at the top of the force scale and blade 7. Two of three sources add a second pass; I start with one, as rule 3 says, and the tip says to send the cut again without moving the mat when a corner still hangs on.
- Portrait 3 and 4, Cameo 5 models: no list names them. On the Portrait 3 and 4 the same values, on the Cameo 5 models FlatCraft works out a careful guess.
- Mat: strong, so the stiff sheet does not shift (S16).

### `kraft-paper` - Kraft paper

- Found: blade 3, force 20 to 30, speed 3 (S1, S8).
- Picked: blade 3, force 20, speed 3.
- Portrait 3 and 4, Cameo 5 models: no list names them. On the Portrait 3 and 4 the same values, on the Cameo 5 models FlatCraft works out a careful guess.

### `vellum` - Vellum

- Found: blade 1, force 19, speed 6 (S1); paper cutters slow down for vellum (S7); paper wants blade 2 to 3 (S11).
- Picked: blade 1, force 19, speed 6, the plotter maker's own value (speed 3 up to 0.5.0). When vellum cracks along curves, lower the speed.
- Portrait 3 and 4, Cameo 5 models: no list names them. On the Portrait 3 and 4 the same values, on the Cameo 5 models FlatCraft works out a careful guess.

### `stencil-film` - Stencil and masking film

- Found for adhesive stencil film on a liner: blade 1 to 2, force 4 to 10, speed 5 to 8 (S1, S4, S5, S9).
- Picked: blade 1, force 4, speed 5. The gentle end: thin masking film is the softest film here.
- Portrait 3 and 4, Cameo 5 models: no list names them. The same values are a careful guess: the force is low already.
- Thick reusable stencil sheets without a liner are a different material: sources give blade 3 to 6, force 10 to 33, slow (S1, S9). Make your own material from this one for those.

### `window-cling` - Window cling

- Found: blade 1 to 2, force 8 to 14, speed 5 to 8, low pressure because it stretches (S1, S10).
- Picked: blade 2, force 14, speed 8, the plotter maker's own value (blade 1, force 8 and speed 5 up to 0.5.0).
- Portrait 3 and 4, Cameo 5 models: no list names them. On the Portrait 3 and 4 the same values, on the Cameo 5 models FlatCraft works out a careful guess.

### `magnet-sheet-thin` - Printable magnet sheet (thin)

- Can this plotter cut it? Yes, for thin printable sheets of about 0.3 mm: the sources give blade 4 to 6 and force 15 to 33 (S1, S4), inside the blade's 10 steps and the force scale. Thicker sheets (0.5 mm and more) need more than the manual blade and the top force give, so they are left out.
- Found: blade 4, force 15 to 30, speed 1 to 5 (S1, S4); an adhesive-backed magnet sheet needs blade 6, force 33 and two passes (S1).
- Picked: blade 4, force 30, speed 1, one pass, the plotter maker's own value (force 24 up to 0.5.0). The tip says to add a pass instead of more force.
- Cameo 4 models: force 15 (S4). Portrait 3 and 4: force 25 (S5). One shop prints both. Cameo 5 models: no list names them, force 15 is a careful guess.
- Backing: none. A printable magnet sheet is one layer, so a loose middle falls out like with card.

## Mat tack

- Light: copy paper, vellum, light card, sticker paper, kraft paper, window cling. Thin paper tears when a strong mat holds it (S16).
- Standard: vinyl, iron-on and stencil film. One source puts vinyl on a light mat, another on a standard one (S16); standard holds a slippery liner better.
- Strong: heavy card and magnet sheets, which would shift on a weaker mat (S16).

## Corner mode

A drag blade turns by being dragged: its tip trails behind the holder, so at a corner it has to swivel. In thin material that works fine with the blade down (the arc). In thick or dense material the buried blade is held so tight that it turns badly, and the corner gets a twist mark. Plotter makers know this too: their software offers a mode that cuts a little past the corner, lifts, and starts the next line fresh ("line segment overcut", 0.10 mm by default), and cutters for thick sheets do the same in their firmware.

FlatCraft's `LiftOvershoot` corner mode does this. It only overshoots where the extra cut lands in the waste, so a kept piece never gets a notch, and curves are never lifted. The corner mode is used with host knife compensation only (FlatCraft steers the blade); with firmware compensation the plotter handles corners itself.

The rule I follow is the one from my research: thick or dense material, about 0.3 mm or more, with no backing sheet, gets lift and overshoot with 0.1 mm; everything else swivels.

| Corner mode | Types | Why |
|---|---|---|
| Lift and overshoot, 0.1 mm | `cardstock-light`, `cardstock-heavy`, `magnet-sheet-thin` | Card is the material the vendor mode is made for, and users report cleaner corners on it. Heavy card (about 0.3-0.4 mm) is squarely in the thick class. Light card (about 0.2-0.25 mm) is a little under the line, but it is dense, and the reports of cleaner corners are about card in general. The thin magnet sheet is about 0.3 mm of dense rubber. None of them has a backing sheet, so a lift cannot pull a loose piece up. |
| Turn in place (an arc, also called swivel) | all others | Vinyl, iron-on, sticker paper, stencil film and window cling sit on a backing sheet: users report that their corners can lift and stick to the blade with this mode. Copy paper, vellum and kraft paper are thin, and the arc is fine there. Kraft paper's long fibres also fray at an extra lift and restart. |

Every type sets its corner mode in its file, so you can see it. None of this was checked on a real cut yet; the first test cuts on a real plotter decide.

## Sources

- S1: the plotter maker's materials guide, with suggested blade, speed, force and passes per material. https://www.silhouette101.com/archives/materials-guide
- S2: an iron-on maker's cutter chart for several craft cutters. https://assets.stahls.com/stahls/content/pdf/education/craft-cutter-settings-stahls-htv.pdf
- S3: an iron-on maker's test cut guide: carrier side down, always mirror. https://siserstore.com/pages/how-to-test-cut-siser-htv-silhouette-cameo
- S4: a vinyl shop's settings for a newer machine with an automatic blade. https://www.gmcrafts.co.uk/silhouette-cameo-4-cut-settings/
- S5: the same shop's settings for a smaller machine. https://www.gmcrafts.co.uk/silhouette-portrait-3-cut-settings-2/
- S6: a maker blog on paper and card weights. https://www.silhouetteschoolblog.com/2018/08/best-silhouette-cut-settings-for-paper.html
- S7: a maker blog on cutting card, with readers' settings. https://www.silhouetteschoolblog.com/2016/09/cutting-cardstock-with-silhouette-cameo.html
- S8: a maker blog on kiss cutting sticker sheets. https://www.silhouetteschoolblog.com/2020/06/kiss-cut-stickers-on-silhouette-cameo-3.html
- S9: a stencil guide with settings for vinyl, stencil film and card. https://www.stenciliq.app/guides/cricut-silhouette-stencil-guide
- S10: a blade settings guide (pressure in grams; I use only its blade depths and its comparisons). https://www.printablepress.com/vinyl-cutting-blade-settings-guide/
- S11: a public library's guide: blade depth bands, carrier side down, mirror for iron-on. https://www.sandiego.gov/sites/default/files/silhouette_guide.pdf
- S12: the plotter maker's help on blade, force and speed: find the lowest blade and force that cut. https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000206256
- S13: a forum thread on very thick card. https://www.reddit.com/r/silhouettecutters/comments/pzikx9/blade_and_cut_settings_for_very_thick_cardstock/
- S14: a forum thread on 300 g/m2 paper. https://www.reddit.com/r/silhouettecutters/comments/1jd6s3c/tips_for_cutting_large_500x700mm_300g_paper/
- S15: a forum thread on kiss cutting sticker sheets. https://www.reddit.com/r/stickers/comments/1o16kds/what_are_the_correct_silhouette_settings_for_kiss/
- S16: two mat guides from cutter makers (which grip for which material). https://help.singer.com/en-US/which-cutting-mat-should-i-use-405990 and https://help.cricut.com/hc/en-us/articles/360009554153
- S17: a dealer's iron-on settings, with one row for the Cameo 4 and 5. https://atlantavinylstore.com/pages/siser-cut-settings-application-instructions
- The plotter maker's own values: single numbers for the materials FlatCraft has, no table copied.
