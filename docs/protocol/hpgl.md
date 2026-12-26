# HPGL spec (files and USB printer class, generic HPGL cutters)

This is FlatCraft's own description of the HPGL that FlatCraft writes to a file for other cutting
plotters, and since 0.3.0 also sends over USB printer class. It is the only source the HPGL emitter and
the HPGL safety check may be written from
(clean-room rule). It is written in our own words from protocol facts. No code from other projects was
read or copied to write it.

Status: provisional, except for the Jinka form. FlatCraft 0.3.1 cut on a Jinka XL Pro 1351 and 721 as on
the canvas (`I53-T4`). No other HPGL cutter was tried. The Jinka form follows a job of another sender that
cut on a real Jinka (`I53-SM`, section 5).

### Where the facts come from

This document was written only from the research notes `docs/protocol/research/hpgl.md` (source key
H). H collects facts from vendor manuals, issue threads and other projects' source (Inkscape's
`plotter.py`, Inkcut and others). Reading other projects' source for facts is allowed for research
(Jordi's ruling of 2026-12-14, `AGENTS.md`), so that is no reason to doubt a fact. H gives each fact its
own sources; this document cites H with its section and, where it helps, H's own source key, for
example `H 2.1 (IC#425)`. Since 0.3.0 it also uses the Jinka notes `docs/protocol/research/jinka.md`
(merged into H on 2026-12-18) and the tester's answer in issue #53, both through H's key table. The
facts on a speed change inside a job come from `docs/protocol/research/corner-speed-cutters.md` (key H
corner), section 2, which took them from vendor manuals.

## 0. How to read this document

### Confidence marks

The device marks are the ones H uses:

- `[M]`: several independent sources agree.
- `[1]`: one source only. Provisional until a test cut or a capture confirms it.
- `[I]`: an inference from the sources. Not stated by any of them.
- FlatCraft choice (provisional): not a device fact. FlatCraft decides this. It may change after test
  cuts.
- FlatCraft rule: not a device fact. A hard rule FlatCraft sets for itself. Test cuts do not change it.

As in `gpgl.md` section 0, a row with both a mark and "FlatCraft choice (provisional)" means: the
command itself is known (mark), the value or the way FlatCraft uses it is our choice.

### Source keys

- H: FlatCraft research notes `docs/protocol/research/hpgl.md` (2026-12-14). Cited as `H <section>`,
  with H's own key in brackets where one source carries the fact (for example `H 3 (IC#448)`). H's key
  table lists every source with its URL.
- H jinka: FlatCraft research notes `docs/protocol/research/jinka.md` (2026-12-18). Cited as
  `H jinka <section>`, with its key in brackets (for example `H jinka 3 (JI-T2)`).
- H corner: FlatCraft research notes `docs/protocol/research/corner-speed-cutters.md` (2026-12-19). Cited as
  `H corner <section>`, with its key in brackets (for example `H corner 2.1 (HP75)`).
- H's keys cited alone (for example `[1] I53-SM`, `[1] TRF`, `[1] MCM`): the key of that name in H's key
  table, which gives the URL. `I53-SM` is the tester's answer in issue #53 (2026-12-18), a SignMaster
  Cut job that cut a 250 mm line on a Jinka. `I53-T2` is the tester's second answer in issue #53
  (2026-12-19): a FlatCraft 0.3.0 job on a Jinka XL Pro 1351 with a 200 mm roll that came out turned 180
  degrees. `I53-T3` is a design the tester exported from SignMaster and attached to issue #53
  (2026-12-22) as an example of smooth motion. It is that person's design, so only facts are noted here.
  `I53-T4` is the tester's answer on FlatCraft 0.3.1 in issue #53: on a Jinka 1351 and 721 the cut is "no
  longer rotated or flipped".
- I76: the tester's second SignMaster job for a Jinka and the answer on the origin, issue #76 (2026-12-25).
- RE: FlatCraft research of 2026-12-25 on the end of a job on a roll (web pages, manuals and other
  projects' source, read for facts only; nothing was sent to a cutter). Its own sources: Roland GR,
  https://www.rolanddga.com/support/products/software/roland-cutstudio-software/article?pm=CutStudio&articleId=gr-tool-carriage-enduser ;
  Skycut, https://signzworldsupport.zendesk.com/hc/en-us/article_attachments/4419137310481 ; USCutter MH,
  https://www.pueblolibrary.org/sites/default/files/pdf/mh_manual.pdf ; USCutter SC,
  https://wiki.chattlab.org/24_inch_vinyl_cutter ; SK-720T, https://github.com/tibordp/kurvengefahr/pull/4
- spec: the FlatCraft 0.3.0 design, Parts 5 and 6 (`docs/superpowers/specs/2026-12-18-flatcraft-0-3-0-design.md`).

### Notation

- Bytes are written as ASCII. `LF` is the byte `0x0a`, `CR` is `0x0d`, `ESC` is `0x1b`, the space is
  `0x20`.
- `\n` in a byte string is one LF byte, `\r` one CR byte. `<x>` and `<y>` are unsigned decimal integers.
- "Unit" means the HPGL plotter unit.

## 1. Scope

| Fact | Conf. | Source |
|---|---|---|
| FlatCraft writes HPGL to a file, with the extension `.plt`. | FlatCraft rule | spec |
| Since 0.3.0 FlatCraft also sends HPGL over USB printer class to the ids `0483:5750` and `7447:5419` (section 10). | FlatCraft rule | spec |
| FlatCraft reads nothing back from an HPGL cutter: no status, no replies. It sends nothing over serial or CDC in 0.3.0. | FlatCraft rule | spec |
| FlatCraft writes no DM/PL, no Roland `IW` or `!FS`, and no KNK `ZG;` / `@` wrapper. Each of these belongs to one brand (H 2.1, H 4); the job is plain HPGL. The one `@` FlatCraft writes is the Vevor padding of the padded form (section 5). | FlatCraft rule | H 2.1, H 4 |

## 2. Units and axes

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Unit size | 40 units per mm (0.025 mm, 1016 per inch). | [M] | H 3 (HP2, SUM-SS, MIM-FX, IC#448, VEV-EH) |
| Odd plotters | Some plotters measure about 1021 or 1000 units per inch. FlatCraft calibrates them with the preset's `scale_x` and `scale_y`, never with another unit. | [M] | H 8, row "Units per inch" |
| Transform | For every point: add the grid origin (x and y in mm); mirror inside the media rect when the preset says so (`mirror_x`: x becomes media width minus x; `mirror_y`: y becomes media height minus y); multiply by the preset scale (`scale_x`, `scale_y`) and by 40; round half away from zero (Rust `f64::round`). | FlatCraft rule | - |
| Mirror rect on a roll | On a roll the media rect of the mirror is the job's own roll, not the preset's medium: as wide as the roll width of the job (the Job card) and as long as the part of the roll the design uses (its lowest point, the weed box reach included, plus the feed out, at least the shortest roll length), each with the roll's inset added back on the far side. The same rect sets the coordinate limits and the device home (device 0,0, where travel starts). A mat keeps its own rect. Only a mirrored axis changes anything: without a mirror the rect is not used, and the job keeps the preset's medium. With Start at the origin the app points are moved by one offset for the whole job before this step. The length then counts from the moved job, and the chosen distance replaces inset and feed out at the start edge. With distance 0 the machine's path starts at 0. No number goes below 0. The offset changes no other rule. | FlatCraft rule | I53-T2 |
| Cut order on a mirrored feed | On a roll whose feed axis is mirrored (`mirror_y`), FlatCraft cuts from the origin outward: the feed bands are counted from the origin's end of the roll, so the part of the design nearest the origin (its bottom) is cut first and the vinyl only moves one way, out to the front. On a mat, and on a roll without `mirror_y`, the order stays as it was (bands from the top of the design). | FlatCraft rule | I53-T2 |
| Absolute rounding | Each absolute point is rounded on its own. Rounded deltas are never added up, so errors do not build up. | FlatCraft rule | - |
| Axes | HPGL X = app x (across the carriage). HPGL Y = app y (the feed direction). H leaves the axis and its sign open per brand (GCC and Vevor name X the feed axis; Roland +Y points away from the operator), so this is our pick until test cuts say more (section 9). | FlatCraft choice (provisional) | H 3, H 8 rows "Axis direction" and "Roland +Y vs FlatCraft y" |
| Point order | A point is written `X,Y`, x first. Note: GPGL writes `y,x` (`gpgl.md` section 2). HPGL does not. This stays the default (`swap_xy` off). | [M]; the default is a FlatCraft choice (provisional) | H 2.1, H 4 |
| Axis swap | With `swap_xy` a point is written `Y,X` (app y first), for cutters whose X axis is the media feed. The swap is the last step: each app axis is transformed, rounded and checked against its own limit first, then the two numbers change places. Vevor: X is the feed. Jinka: the vendor's contour job puts the page's long side (the feed) first. | Vevor [1]; Jinka [I]; where the swap happens: FlatCraft rule | Vevor H 3 (VEV-EH); Jinka H jinka 3 (JI-T2) |
| Direction and origin corner | Unknown per brand (a tester question, section 9), except on Jinka. The head moves left from the origin, and the origin is at the front right (I53-SM). The vinyl feeds from the back to the front: the first cut is at the origin at the front, later cuts come after the vinyl moved forward (I53-T2). A job written with `swap_xy` and no mirror (app y first as the feed, app x second across the carriage) came out turned 180 degrees on a 200 mm roll: every shape landed at (W - x, H - y), the knife went to the far left edge of the roll first, and the sizes were exact (I53-T2). So on the Jinka both axes are mirrored: the feed number (written first) is the roll length minus app y, the carriage number (written second) the roll width minus app x. The design's bottom edge is nearest the origin and its right edge nearest the origin's side. A double flip keeps the winding of every path, so the cut direction of closed shapes stays as it was. | Jinka XL Pro 1351 [1], 721 [1] | I53-SM, I53-T2, I53-T4 |
| Number form | Unsigned decimal integers: digits only, no sign, no decimal point, no leading zeros (zero is `0`). | FlatCraft choice (provisional) | - |
| Never negative | A coordinate is never negative and never past the media size in units (`0..=round(width_mm * 40)` for X, `0..=round(height_mm * 40)` for Y, both ends included). With `swap_xy` the limit of the first number is the media height in units, and that of the second the media width. Chinese boards must never get negative numbers. | [M] | H 3 row "Negative coordinates" (IC `hpgl.py:36-38`, VEV-EH) |
| Out of range | FlatCraft refuses a job with a point outside that range before any byte is built. It never clamps. The range is checked on the written X and Y, after the transform (scale included). | FlatCraft rule | - |

Example: with the grid origin at x = 7.5 mm, y = 12.5 mm, the app point x = 10 mm, y = 20 mm is
`(10 + 7.5) * 40 = 700`, `(20 + 12.5) * 40 = 1300`, written `700,1300`.

## 3. Command table

FlatCraft writes only these commands. Every command ends with `;`.

| Command | Meaning | Conf. | Source |
|---|---|---|---|
| `IN;` | Initialize. | [M] | H 4 |
| `SP1;` | Select tool 1 (the knife). | [M] | H 4 (SUM-SS, MIM-FX) |
| `SP0;` | Put the tool away. | [1] | H 4 (INK `plotter.py:110,142`) |
| `VS<v>;` | Speed, a whole number in the cutter's own unit (cm/s or mm/s, by brand). | [1] for each brand | H 4 |
| `PU;` | Tool up, no move. | [M] | H 4 |
| `PD;` | Tool down, no move. | [M] | H 4 |
| `PA<x>,<y>[,<x>,<y>...];` | Move to the absolute points in order. With the tool down this cuts. | [M] | H 4 |
| `PU0,0;` | Lift and go back to 0,0. This is the job end, except on a roll (next row). | [1] | H 6 (LaserPoint quirk; H says its source could not be found again), spec |
| `PU0,<end>;`, with `swap_xy` `PU<end>,0;` | Lift and go to the carriage 0 at the feed `<end>`. This is the job end on a roll (section 5, "The end of a job on a roll"). | [1] | I53-SM, I76 |
| `PU<x>,<y>;` | Lift and move to the point. Jinka page form only. | [M] for the command; [1] on Jinka | H 4; I53-SM, H jinka 3 (JI-T3) |
| `PD<x>,<y>;` | Lower the tool and cut to the point. Jinka page form only. | [M] for the command; [1] on Jinka | H 4; I53-SM, H jinka 3 (JI-T3) |
| `PG;` | End the page: the Jinka runs the job. Jinka page form only, always followed by one CR LF. | [1] | I53-SM |

How FlatCraft uses them:

- The move to the first point of a path is two commands: `PU;` then `PA<x>,<y>;`. FlatCraft never writes
  the combined form `PU<x>,<y>;` outside the Jinka page form. Reason: a Creation PCut CT630 lifted on
  `PU x,y` but did not move. [1] H 2.1, H 6 (IC#425). FlatCraft choice (provisional).
- The Jinka page form uses the combined forms `PU<x>,<y>;` and `PD<x>,<y>;` with one point each,
  because the vendor's own job and the job that cut on a real Jinka use them. [1] I53-SM, H jinka 3
  (JI-T3). The CT630 quirk is another board. FlatCraft choice (provisional).
- In the five PA forms, the job end (`PU0,0;`, or the end on a roll) is the one place where the combined form is used. The tool is already up there, so
  a cutter that does not move on it still ends safely, with the knife up. FlatCraft choice (provisional).
  Other senders end with `PU0,0;` too: the Inkscape plain and KNK forms and a captured Roland job. H 5.

## 4. Never written

The emitter has no way to build these. The safety check (section 8) refuses each one as `forbidden`.

| Token | Why | Conf. | Source |
|---|---|---|---|
| `FS` (force) | Its unit differs per brand: Graphtec levels, GCC and Vevor grams, Roland `!FS`, HP none. | [M] | H 6, H 8 row "`FS` unit" |
| `FC`, `ZO`, `TO` (blade offset commands of Graphtec, Mimaki and GCC) | FlatCraft compensates the blade offset on the host. Never both. | [M] | H 8 row "Knife offset command" |
| `PR` (relative moves) | Accepted but ignored by some boards. FlatCraft uses absolute moves only. | [1] | H 3 (IC#448) |
| Any `ESC` byte (`0x1b`, device control `ESC.`) | `ESC.` commands mean different things per brand (`ESC.R` resets the handshake on HP and reads a register on GCC). | [1] for each meaning | H 8 row "`ESC.R`" |
| `@` | DM/PL deselect and the KNK job end. Not HPGL. The one exception is the padding of the padded form (section 5), `@ @` and 101 spaces, at the very end of the job. | [M] | H 4; the padding: H 2.1 (VEV-EH) |

FlatCraft rule: none of these is ever written, in any form, except `@` as the padding of the padded form.

Two more tokens are never written outside their place. The safety check refuses them as `unrecognised`
(section 8), not as `forbidden`, because they are not dangerous, only out of place:

| Token | Rule | Conf. | Source |
|---|---|---|---|
| `PG;` | Only in the Jinka page form, as its last command. Anywhere else `unrecognised`. | FlatCraft rule | I53-SM |
| `!PG;` | Never written. `unrecognised` in every form, the Jinka page form included (the vendor tool's job end, a tester question, section 9). | FlatCraft rule | H jinka 3 (JI-T3), H 8 |

## 5. Job sequence and the six forms

### Grammar of the PA forms

Five forms share one grammar (Plain, PenSelect and the three one command per line forms). A job is, in
this order:

```text
job      = "IN;" [ "SP1;" ] [ "VS" v ";" ] { path } [ "VS" v ";" ] end [ "SP0;" ] padding
end      = "PU" point ";"
path     = [ "VS" v ";" ] "PU;" "PA" point ";" "PD;" draw { [ "VS" v ";" ] draw }
draw     = "PA" point { "," point } ";"
point    = x "," y
```

- `SP1;` and `SP0;` are written in the pen select form only, and there both are always written.
- The first `VS<v>;` comes right after `IN;` (after `SP1;` in the pen select form), only when the preset
  sets a speed.
- A `VS<v>;` of a path stands before its `PU;` or between two of its draws. It is allowed only when the
  job has the first one, and never with a higher speed than that ("Speed inside a job" below).
- The `VS<v>;` before `PU0,0;` has the value of the first one. It is written only when the last path ended
  at a slower speed.
- The `PA` right after a path's `PU;` holds exactly one point: the path's first point.
- After `PD;` come one or more `PA` commands with the rest of the path's points, in order.
- In the one command per line forms, every `;` is followed by the form's line end: one LF
  (`LinePerCommand`, `LinePerCommandPadded`) or CR LF (`LinePerCommandCrLf`).
- The point of `end` is `0,0` or the end behind the last cut ("The end of a job on a roll" below). Where
  this document says `PU0,0;` for the job end, the end behind the last cut stands in the same place.
- `padding` is the last thing in the job: one space, or in the padded form `@ @` followed by 101 spaces.
  Nothing comes after it.

### Grammar of the Jinka page form

```text
job      = "IN;" { path } "PU" point ";" "PG;" CR LF
path     = "PU" point ";" "PD" point ";" { "PD" point ";" }
point    = x "," y
```

- Each path is `PU<x>,<y>;` with its first point, then one `PD<x>,<y>;` for each further point, one
  point per command.
- The last `PU` is the end: `PU0,0;`, or on a roll the end behind the last cut, like in the job that cut on
  a real Jinka (`PU94,0;PG;`, [1] I53-SM). Then `PG;` and one CR LF.
- No `PA;`, no `SP`, no `VS`, no line breaks between commands, no padding. The CR LF after `PG;` is the
  last two bytes.

### The end of a job on a roll

On a mat every job goes back to 0,0. On a roll that pulls the vinyl back in, and the next job can cut into
the last one. So a job on a roll ends behind its last cut.

| Fact | Conf. | Source |
|---|---|---|
| Two jobs of SignMaster for a Jinka end `PU94,0;PG;` and `PU880,0;PG;`: the feed at the end of the job, the carriage at 0. | [M] | I53-SM, I76 |
| "Stop behind the last cut" and "the next job starts there" are two things. A Roland GR and a Skycut ("to end") take the place where they stopped as the new start. | [1] each | RE (Roland support article, dealer's Skycut manual) |
| A USCutter MH and SC keep the old origin until somebody presses Origin. The next job goes back to it, also after a job that ended behind its last cut. | [1] each | RE (MH manual p. 36; wiki of a maker space for the SC) |
| An SK-720T drives back to its origin by itself when no data comes for a moment. | [1] | RE (kurvengefahr, pull request 4) |
| On a Jinka each file on the stick is picked on the panel, and the origin is set there each time. Nothing is taken over by itself. Whether that is the same over the cable is not known. | [1] | I76 |
| Vevor, Saga and Teneth: not known. | gap | RE |

What FlatCraft makes of it:

| Rule | Conf. |
|---|---|
| On a roll the end is the carriage number 0 and the largest feed number of all points of the job. The feed number is the one that is written, after the mirrors, the scale and the rounding (section 2). Without `swap_xy` that is `PU0,<end>;`, with it `PU<end>,0;`. A path that is left out (`collapsed`) does not count. | FlatCraft rule |
| So the end is never further than the job already was, and always inside the limits of section 2. | FlatCraft rule |
| A job on a roll still ends `PU0,0;` when the next cut has to fit this one: another step of the same job follows and its sheet stays in, or only a part of a job is cut. The caller of the emitter decides that. | FlatCraft rule |
| It also ends `PU0,0;` when the person placed the job on the roll by hand ("Start at the origin" off) and the feed is not mirrored. The next job lies where Layout has it, seen from the same origin. With a mirrored feed it ends behind the cut. | FlatCraft rule |
| On a mat the end is always `PU0,0;`, whatever the caller asks for. | FlatCraft rule |
| Everything around the end stays the same: the last `VS` before it, `SP0;` and the padding or `PG;` after it. | FlatCraft rule |
| FlatCraft does not remember the end and never moves the next job by it. On a cutter that takes the end as its new start the move would come twice. It never promises that the next job starts on fresh vinyl. | FlatCraft rule |

### The six forms

| Form | Variant | What differs | Conf. | Source |
|---|---|---|---|---|
| Plain | `HpglVariant::Plain` | No `SP`. At most 16 points per `PA`. No line ends. Padding one space. | 16 points: FlatCraft choice (provisional), the same chunk size as GPGL `D` (`gpgl.md` section 9) | - |
| With pen select | `HpglVariant::PenSelect` | `SP1;` right after `IN;`, and `SP0;` right after `PU0,0;`. At most 16 points per `PA`. No line ends. Padding one space. | [M] for `SP1`, [1] for `SP0` | H 4, H 5 (Inkscape and KNK forms) |
| One command per line | `HpglVariant::LinePerCommand` | An LF (`0x0a`, not CR LF) after every `;`, and exactly one point per `PA`. No `SP`. Padding one space. | LF: [1]; one point per `PA`: FlatCraft choice (provisional) | H 2.1, H 6 (IC#367) |
| One command per line, CR LF | `HpglVariant::LinePerCommandCrLf` | As `LinePerCommand`, with CR LF (`\r\n`) after every `;`. Padding one space. | [1] | H 1.8 (TRF) |
| One command per line, padded | `HpglVariant::LinePerCommandPadded` | As `LinePerCommand` (LF), but the padding is `@ @` followed by 101 spaces instead of one space. | [1]; the LF form is H 5, "Chinese MH class, safe form" | H 2.1 (VEV-EH), H 5 |
| Jinka page | `HpglVariant::JinkaPage` | Its own grammar (above): `IN;`, then `PU`/`PD` with one point each, the end `PU` with `PG;` and one CR LF. | [1] | I53-SM; H jinka 3 (JI-T2); controller ruling 2026-12-18 |

Why the line form: a USCutter MH MK2 over usblp corrupted commands about every 68 to 72 bytes unless
each command ended with an LF. [1] H 2.1, H 6 (IC#367). One point per `PA` keeps each line short.
FlatCraft choice (provisional).

Why the CR LF form: one open-source tool that cuts on a Vevor SK-720T ends every command with CR LF.
[1] H 1.8, H 5 (TRF). FlatCraft does not copy that tool's prelude and trailer (H 5): the form is
FlatCraft's line form with CR LF.

Why the padded form: the Vevor EH-720TS notes end a job with `@ @` and 101 spaces, to flush the input
buffer [I]. [1] H 2.1 (VEV-EH).

Why the Jinka page form follows the tester's job: a job that cut on a real Jinka (`I53-SM`, SignMaster
Cut, #53) beats the vendor tool's sample job, which ends `PU0,0;!PG;` after `IN;PA;` (H jinka 3,
JI-T3). Controller ruling, 2026-12-18. The `!PG;` form stays a contradiction (H 8) and a tester question
(section 9). `PG;` runs the job on the 1351 and the 721 (I53-T4).

How SignMaster steers the knife, read from the tester's file (`I53-T3`; one job, so the numbers are
settings of that person, not limits of the cutter):

| Fact | Conf. | Source |
|---|---|---|
| The job holds the way of the knife holder: SignMaster compensates on the host. The path runs past a corner by the blade offset and goes on round it on an arc of that radius. The arcs of the corners between long lines give 0.40 to 0.42 mm. | [M] | I53-T3 |
| An arc has few points: one chord for a turn of about 35 to 45 degrees, two up to about 80, three for 90 to 120. Its chords are about 0.2 mm (8 units) long. | [M] | I53-T3 |
| Turns below about 30 degrees get no arc. A curve has one point per vertex, about 0.013 mm off the curve in the middle of a chord, and the turn keeps its sense. | [M] | I53-T3 |
| One `PD` with one point per command, no point twice. | [M] | I53-T3 |
| The first line is 2 mm long and alone, near the origin. It looks like a cut that turns the blade. | [I] | I53-T3 |
| 37 of 40 closed shapes end about 0.1 mm past their start. About half of them start 0.5 mm after a corner. | [M] | I53-T3 |

### Speed

| Fact | Conf. | Source |
|---|---|---|
| `VS<v>;` is written only when the preset sets `speed`. It is off by default. | FlatCraft rule | spec |
| `VS` is allowed in every form except the Jinka page form. There it is `unrecognised` (section 8), and a preset of that form with a speed is an error: the vendor files carry no speed, and the Jinka 1351 takes speed only from its panel. | FlatCraft rule | H jinka 3 (JI-T2, JI-T3), I53-SM |
| `1 <= v <= 1000`. A value outside that range is an error and nothing is written. | FlatCraft rule | - |
| The value is written as is, in the cutter's own unit. FlatCraft does not convert it. | FlatCraft rule | - |
| The range covers every brand in H 4: Roland 1-85 cm/s, Vevor EH-720TS 20-400 mm/s. Summa gives 50-1000 mm/s on the panel, but the unit of its `VS` argument is only inferred (cm/s), so the upper bound 1000 is a FlatCraft bound, not a Summa fact. | [1] for Roland and Vevor; [I] for the Summa `VS` unit | H 4 (ROL-1850, VEV-EH, SUM-SS) |

### Speed inside a job

What the manuals say. No cutter has confirmed a changed `VS` inside a job, or one between two draws (section 9,
question 12).

| Fact | Conf. | Source |
|---|---|---|
| On an HP plotter on a serial line `VS` goes through the buffer and runs in order like every other HPGL instruction. So it takes effect at its place in the job, not when it arrives. | [1] | H corner 2.1 (HP75) |
| A `VS` stays in effect until the next `VS`, `IN` or `DF`. | [M] | H corner 2.1 (HP2D, HP75) |
| `VS` sets the speed with the pen down. The speed with the pen up depends on the device. | [M] | H corner 2.1 (HP2D, HP75) |
| On the HP 7475A a `VS` with a value also lowers the acceleration. | [1] | H corner 2.1 (HP75) |
| Many cutters use a `VS` from the computer only when their panel is set to allow it. | [M]; [1] for most single brands | H corner 2.2 |
| No manual says whether the head stops at a `VS` between two draws. | gap | H corner 2.1 |

What FlatCraft makes of it:

| Rule | Conf. | Source |
|---|---|---|
| A `VS` may stand before the `PU;` of a path, between two draws, and once before the job end (next row), nowhere else after the setup. | FlatCraft rule, based on the buffer order | H corner 2.1 |
| A job that slowed down ends at the speed it began with: when the `VS` sent last is a slower one, the first one is sent again right before `PU0,0;`. A `VS` stays in effect until the next one (above), so a slow one would last beyond the job. | FlatCraft rule, based on how long a `VS` lasts | H corner 2.1 (HP2D, HP75) |
| Only a job that began with a `VS` has a later one. Without the first one the cutter runs at the speed of its panel, which FlatCraft does not know and could not go back to. | FlatCraft rule | - |
| No later `VS` is above the first one, the speed the preset sets. | FlatCraft rule | - |
| A `VS` always has a value. The bare `VS;` is never written: on the HP 7475A it goes back to the default speed and acceleration of the plotter, and not to the speed of the job. | the 7475A: [1]; never written: FlatCraft rule | `docs/protocol/research/corner-speed-planners.md` section 11 (HP75 p. 3-3) |
| The value is in the cutter's own unit, like the first one. FlatCraft only compares it with the first one and never converts it. | FlatCraft rule | - |
| Not in the Jinka page form, which has no `VS` at all. | FlatCraft rule | "Speed" above |

### Padding

In the five PA forms, exactly one space (`0x20`) is the last byte of the job, after the last command (after
its line end in the line forms). The padded form ends with `@ @` and 101 spaces instead (104 bytes). The
Jinka page form has no padding: it ends with `PG;` and one CR LF. Padding at the end is used by several
senders, to flush the cutter's input buffer: [M] for the padding, [I] for the reason, H 2.1 (VEV-EH, INK,
IC#118). One space as Inkscape writes it: [1] H 2.1 (INK `plotter.py:110`). FlatCraft choice
(provisional). The Vevor padding: [1] H 2.1 (VEV-EH). No padding on Jinka: [1] I53-SM.

## 6. FlatCraft rules for the emitter

These are written here in full, adapted from `gpgl.md` section 9, because the HPGL emitter is written only
from this document. All are FlatCraft rules.

- A path with fewer than 2 points is skipped and reported as left out (`collapsed`), never silently.
- Within a path, a point that rounds to the same `X,Y` as the point before it (the first point included)
  is left out: it would only write a zero-length move. A path with fewer than 2 points left after this is
  skipped and reported the same way.
- A job with no path left is an error, never an empty file.
- The emitter knows what the points are:
  - Tip paths (the blade tip's own path) need a profile with compensation "none".
  - Host-compensated axis paths need a host profile with the same offset (within 1e-9 mm).
  - A host calibration pattern needs a host profile.
  - Firmware compensation is an error, because HPGL has no blade offset command (section 4).
  - Any other pair is an error, so the offset is never compensated twice.
- The preset's `units_per_mm` must be 40, and its `scale_x` and `scale_y` must be within the profile
  scale range (`SCALE_RANGE`).
- The speed rule of section 5 and the coordinate range of section 2 hold.
- A path has one speed per point, or none (then all of it runs at the speed of the preset). A point's
  speed is that of the move to it. No cut leads to the first point, so its speed is that of the move after
  it.
- Speeds of a path need a preset with a speed and with host compensation. Without one of them, and in
  the Jinka page form, they are an error, never left out in silence, also when they would change nothing.
- No speed of a path is above the speed of the preset, or below the slowest one of the cutter (its
  `vs_range`, else the range of section 5). Anything else is an error, not a clamp.
- A `VS` is written only where the speed changes, compared with the one written last, also across a lift.
  When a path begins at another speed, the `VS` comes before its `PU;`.
- When the `VS` written last is not the speed of the preset, that speed is written once more, right before
  `PU0,0;`. This one is an end line of the listing.
- A job that is stopped, or whose sending failed, does not get that last `VS`: after a part of a job
  nothing more is sent. So the cutter can stay at the speed of a corner, until the next `VS`, `IN` or `DF`
  (section 5). Every job of FlatCraft begins with `IN;`. On a cutter that writes the speed to its panel
  (question 14) the panel can show the slow one.
- A `PA` holds points of one speed only: the draws are cut at the speed changes first, and then into the
  `PA` of the form. A point that is left out takes its speed with it.
- Every check runs before the first byte is built. A failed check writes nothing.
- The listing (the human-readable view of the job) has one line per command, without its `;` and line
  end. Setup lines (`IN`, `SP1`, `VS`) and end lines (the last `VS`, `PU0,0`, `SP0`, `PG`) carry a description. Path
  lines carry the path's note, a `VS` of the path too. The padding (one space, or the Vevor
  padding) and the CR LF after `PG;` have no line.
- The Jinka page form refuses a speed (section 5) before any byte is built.
- With `swap_xy` the emitter swaps each point after it was rounded and checked against the media
  limit of its own app axis (section 2).

## 7. Exact bytes

This section is the reference for the golden test `hpgl_jobs_match_the_vectors` (Task 5) and for
`docs/protocol/vectors/hpgl/jobs.json`. If code and this section disagree, this section wins: the
implementer stops and reports.

### Test input

FlatCraft choice (provisional), chosen for the golden test:

- Medium: 400 x 600 mm (width x height). Grid origin x = 7.5 mm, y = 12.5 mm. Grid 392.5 x 587.5 mm (to
  the far edges). No mirror, scale 1, 40 units per mm.
- Coordinate limits: the medium size, X `0..=16000`, Y `0..=24000`. With `swap_xy` the first written
  number is checked against `0..=24000` (height) and the second against `0..=16000` (width).
- Paths in app mm (x, y):
  - A (index 0): (10,20), (40,20), (40,35.01), (10.02,35), (10,20)
  - B (index 1): (50,5), (80,5)
  - C (index 2): (60,30), (60.004,30)

### Points in units

`X = round((x + 7.5) * 40)`, `Y = round((y + 12.5) * 40)`:

| Path | Point (x, y mm) | Exact | Written `X,Y` |
|---|---|---|---|
| A | (10, 20) | 700, 1300 | `700,1300` |
| A | (40, 20) | 1900, 1300 | `1900,1300` |
| A | (40, 35.01) | 1900, 1900.4 | `1900,1900` (1900.4 rounds down) |
| A | (10.02, 35) | 700.8, 1900 | `701,1900` (700.8 rounds up) |
| A | (10, 20) | 700, 1300 | `700,1300` |
| B | (50, 5) | 2300, 700 | `2300,700` |
| B | (80, 5) | 3500, 700 | `3500,700` |
| C | (60, 30) | 2700, 1700 | `2700,1700` |
| C | (60.004, 30) | 2700.16, 1700 | `2700,1700`: the same as the point before, left out |

Path C has one point left, so it is skipped and reported: `collapsed = [2]` (zero-based path index).

### Plain, one command per row

| # | Bytes | Meaning | Conf. | Source |
|---|---|---|---|---|
| 1 | `IN;` | Initialize | [M] | H 4 |
| 2 | `PU;` | Tool up (path A) | [M] | H 4 |
| 3 | `PA700,1300;` | Move to the first point of A | [M] | H 4 |
| 4 | `PD;` | Tool down | [M] | H 4 |
| 5 | `PA1900,1300,1900,1900,701,1900,700,1300;` | Cut the other 4 points of A | [M]; 16 points per `PA` at most: FlatCraft choice (provisional) | H 4 |
| 6 | `PU;` | Tool up (path B) | [M] | H 4 |
| 7 | `PA2300,700;` | Move to the first point of B | [M] | H 4 |
| 8 | `PD;` | Tool down | [M] | H 4 |
| 9 | `PA3500,700;` | Cut the other point of B | [M] | H 4 |
| 10 | `PU0,0;` | Job end: lift and go to 0,0 | [1] | H 6 |
| 11 | ` ` (one space) | Padding | [1] | H 2.1 (INK) |

The complete Plain job:

```text
IN;PU;PA700,1300;PD;PA1900,1300,1900,1900,701,1900,700,1300;PU;PA2300,700;PD;PA3500,700;PU0,0; 
```

### With pen select

```text
IN;SP1;PU;PA700,1300;PD;PA1900,1300,1900,1900,701,1900,700,1300;PU;PA2300,700;PD;PA3500,700;PU0,0;SP0; 
```

### One command per line

`\n` is one LF byte. The last byte is the space after the last LF.

```text
IN;\nPU;\nPA700,1300;\nPD;\nPA1900,1300;\nPA1900,1900;\nPA701,1900;\nPA700,1300;\nPU;\nPA2300,700;\nPD;\nPA3500,700;\nPU0,0;\n 
```

### Plain with speed 20

As Plain, with `VS20;` right after `IN;`:

```text
IN;VS20;PU;PA700,1300;PD;PA1900,1300,1900,1900,701,1900,700,1300;PU;PA2300,700;PD;PA3500,700;PU0,0; 
```

Each byte string above ends with one space (the padding).

### One command per line, CR LF

The line golden with `\r\n` in place of every `\n`, then the single space:

```text
IN;\r\nPU;\r\nPA700,1300;\r\nPD;\r\nPA1900,1300;\r\nPA1900,1900;\r\nPA701,1900;\r\nPA700,1300;\r\nPU;\r\nPA2300,700;\r\nPD;\r\nPA3500,700;\r\nPU0,0;\r\n 
```

127 bytes.

### One command per line, padded

The line golden with its last space replaced by `@ @` and 101 spaces (`<101 spaces>` stands for 101
bytes `0x20`):

```text
IN;\nPU;\nPA700,1300;\nPD;\nPA1900,1300;\nPA1900,1900;\nPA701,1900;\nPA700,1300;\nPU;\nPA2300,700;\nPD;\nPA3500,700;\nPU0,0;\n@ @<101 spaces>
```

217 bytes.

### Speeds inside a path

The reference for the test `a_speed_change_sits_between_two_draws`. It is not in `jobs.json`. The same
medium as above, host compensation, speed 20, and two paths:

| Path | Points (x, y in mm) | Speed of the move to each point |
|---|---|---|
| 1, a square | (10,20), (39,20), (40,20), (40,21), (40,50), (10,50), (10,20) | 20, 20, 5, 5, 20, 20, 20 |
| 2 | (50,5), (80,5) | 5, 5 |

Plain:

```text
IN;VS20;PU;PA700,1300;PD;PA1860,1300;VS5;PA1900,1300,1900,1340;VS20;PA1900,2500,700,2500,700,1300;VS5;PU;PA2300,700;PD;PA3500,700;VS20;PU0,0; 
```

With pen select, as Plain with `SP1;` after `IN;` and `SP0;` after `PU0,0;`:

```text
IN;SP1;VS20;PU;PA700,1300;PD;PA1860,1300;VS5;PA1900,1300,1900,1340;VS20;PA1900,2500,700,2500,700,1300;VS5;PU;PA2300,700;PD;PA3500,700;VS20;PU0,0;SP0; 
```

One command per line. The line end comes after a `VS` like after every command:

```text
IN;\nVS20;\nPU;\nPA700,1300;\nPD;\nPA1860,1300;\nVS5;\nPA1900,1300;\nPA1900,1340;\nVS20;\nPA1900,2500;\nPA700,2500;\nPA700,1300;\nVS5;\nPU;\nPA2300,700;\nPD;\nPA3500,700;\nVS20;\nPU0,0;\n 
```

The CR LF form has `\r\n` in place of every `\n`, and the padded form `@ @` and 101 spaces in place of the
last space.

### Jinka page

One command per row:

| # | Bytes | Meaning | Conf. | Source |
|---|---|---|---|---|
| 1 | `IN;` | Initialize | [M] | H 4 |
| 2 | `PU700,1300;` | Lift and move to the first point of A | [1] | I53-SM |
| 3 | `PD1900,1300;` | Cut to the second point of A | [1] | I53-SM |
| 4 | `PD1900,1900;` | Cut to the third point | [1] | I53-SM |
| 5 | `PD701,1900;` | Cut to the fourth point | [1] | I53-SM |
| 6 | `PD700,1300;` | Cut back to the start | [1] | I53-SM |
| 7 | `PU2300,700;` | Lift and move to the first point of B | [1] | I53-SM |
| 8 | `PD3500,700;` | Cut the other point of B | [1] | I53-SM |
| 9 | `PU0,0;` | Lift and go to 0,0 (this medium is a mat) | [1] | H 6, I53-SM (`PU94,0;` there) |
| 10 | `PG;` then CR LF | End the page | [1] | I53-SM |

The complete job, 93 bytes:

```text
IN;PU700,1300;PD1900,1300;PD1900,1900;PD701,1900;PD700,1300;PU2300,700;PD3500,700;PU0,0;PG;\r\n
```

### Jinka page with `swap_xy`

The same, with every pair swapped (app y first), 93 bytes:

```text
IN;PU1300,700;PD1300,1900;PD1900,1900;PD1900,701;PD1300,700;PU700,2300;PD700,3500;PU0,0;PG;\r\n
```

Each first number is a y in units (at most 24000, the height), each second number an x (at most 16000,
the width). `PU0,0;` is the same either way.

### Jinka roll, mirrored

FlatCraft choice (provisional), chosen for the golden test `jinka_roll_job_matches_the_vector` and for
`docs/protocol/vectors/hpgl/jinka-roll.json`. It is a Jinka roll job as the Jinka presets write it:
`swap_xy` and both mirrors on, on the job's roll (section 2, "Mirror rect on a roll").

- The preset roll is 1210 mm wide, uncalibrated (a 5 mm inset on every side), grid origin 0,0. The job's
  roll width is 200 mm. The design's lowest point is y = 80 mm, so the used length is 80 + 10 (feed
  out) = 90 mm. The mirror rect is the job's roll with the inset added back: 200 x 95 mm. Limits: the
  first written number (feed) `0..=3800`, the second (carriage) `0..=8000`.
- Paths in app mm (x, y), in the order a Jinka roll job cuts them: nearest the origin first (section
  2, "Cut order on a mirrored feed"), each line from its end nearest the head:
  - B (index 0), a line near the bottom of the design: (20,80), (20,70)
  - A (index 1), a triangle that points right, at the top: (170,20), (189.99,30), (170,40), (170,20)

`feed = round((95 - y) * 40)`, `carriage = round((200 - x) * 40)`, written `feed,carriage`:

| Path | Point (x, y mm) | Exact feed, carriage | Written |
|---|---|---|---|
| B | (20, 80) | 600, 7200 | `600,7200` |
| B | (20, 70) | 1000, 7200 | `1000,7200` |
| A | (170, 20) | 3000, 1200 | `3000,1200` |
| A | (189.99, 30) | 2600, 400.4 | `2600,400` (400.4 rounds down) |
| A | (170, 40) | 2200, 1200 | `2200,1200` |
| A | (170, 20) | 3000, 1200 | `3000,1200` |

Nothing collapses. The tip of the triangle has the smallest carriage number (nearest the origin at the
right), and the lowest point of the design the smallest feed number (nearest the origin at the front).
The largest feed number is 3000, so the job ends `PU3000,0;`. The complete job, 87 bytes:

```text
IN;PU600,7200;PD1000,7200;PU3000,1200;PD2600,400;PD2200,1200;PD3000,1200;PU3000,0;PG;\r\n
```

The same job when the next cut has to fit it (section 5, "The end of a job on a roll"), 84 bytes:

```text
IN;PU600,7200;PD1000,7200;PU3000,1200;PD2600,400;PD2200,1200;PD3000,1200;PU0,0;PG;\r\n
```

`PU0,0;` goes back to the origin at the front right: in app mm that is (200, 95), the far corner of the
job's roll, where the travel of the plan starts too.

## 8. Allowlist (the safety check)

The safety check takes the job bytes and the form (`HpglVariant`). It gives one of four results: `ok`,
`forbidden`, `unrecognised` or `not_terminated`. FlatCraft rule. The vectors are
`docs/protocol/vectors/hpgl/safety.json`.

Words used below:

- The **line end** of a form: one LF in `LinePerCommand` and `LinePerCommandPadded`, CR LF in
  `LinePerCommandCrLf`, nothing in `Plain`, `PenSelect` and `JinkaPage`.
- The **trailer** of a form: what comes after the last command. One space in `Plain`, `PenSelect`,
  `LinePerCommand` and `LinePerCommandCrLf`; `@ @` and 101 spaces in `LinePerCommandPadded`; CR LF
  (after `PG;`) in `JinkaPage`.
- The **padding place** of the padded form: right after the line end of its last command (the end
  command `PU<x>,<y>;` and its LF).

The check decides in this order. The first step that applies gives the result.

1. **`forbidden`** when the job holds a token of section 4 anywhere, whatever else is wrong with it:
   - any `ESC` byte (`0x1b`), anywhere;
   - any `@` byte, anywhere, with one exception: in `LinePerCommandPadded`, the two `@` of `@ @` at the
     padding place are not counted here (step 2 or 3 judges them). In every other form, and anywhere
     else in the padded form, `@` is `forbidden`. So the padded golden checked as `LinePerCommand` is
     `forbidden`.
   - the letters `FS`, `FC`, `ZO`, `TO` or `PR` at the start of the job, or right after a `;` or an LF.
     The check looks for them only there: such a token right after a CR or a space comes out as
     `unrecognised` instead (still refused).
2. **`ok`** when the whole job parses as the grammar of section 5 for its form, with the limits below.
3. **`not_terminated`** when the job is a clean prefix of a valid job of its form, and nothing more:
   every byte so far fits the grammar and the limits, and the job ends either right after a complete
   command (its `;`, and its line end in the line forms), or inside the trailer after the last command
   (any part of the trailer, the empty part included), or is empty. This covers:
   - an empty job (no byte at all), in every form;
   - a job whose commands stop before the end (`PU<x>,<y>;`, in the pen select form `SP0;`, in the Jinka
     page form `PG;`);
   - a job with all end commands but without its trailer, or with only a part of it: no padding space;
     the padded form with `@ @` and fewer than 101 spaces; the Jinka page form without its CR LF, or
     with the CR alone.
4. **`unrecognised`**: everything else. For example a lowercase command, a second `IN;`, `IN;` not
   first, `SP` in a form that has none, a missing `SP` in the pen select form, a line end where none
   belongs or missing where one belongs, a lone LF or a lone CR in the CR LF form, a second padding
   space, more than 101 spaces after `@ @`, bytes after the trailer, `PG;` outside the Jinka page form,
   `!PG;` in any form, `PA` or `VS` in the Jinka page form, or `PU;` and `PD;` without a point there. A
   job that ends in the middle of a command, or between a `;` and its line end, is `unrecognised` too.

Limits that a valid job (and a clean prefix) must keep:

- Numbers are unsigned decimal integers: 1 to 7 digits (`0`-`9`) only, no sign, no point, no space. The
  check does not refuse leading zeros; the emitter never writes them.
- The check knows no medium and no `swap_xy`, so it does not check the coordinate range of section 2.
  The emitter does.
- The PA forms: the `PA` after a path's `PU;` holds exactly 1 point. Every other `PA` holds 1 to 16
  points (exactly 1 in the three line forms). A `PA` with an odd count of numbers is `unrecognised`.
- The Jinka page form: every `PU` and `PD` holds exactly one point. A path is one `PU<x>,<y>;` and one
  or more `PD<x>,<y>;`. The last command before `PG;` is a `PU<x>,<y>;` with the end, and `PG;` is followed by
  CR LF and nothing else.
- The end, in every form: `0,0`, or a point with one number 0 and the other one inside the job. Inside the
  job means: not below the smallest and not above the largest number that stands at the same place (first
  or second) in the points of the paths. Any other end is `unrecognised`, and so is any end but `0,0` in a
  job without a path. The check does not know `swap_xy`, so it takes a 0 at either place. Reading the
  facts of a job (extent, speed, force) does know it, and gives no facts for an end that is not at the
  carriage 0. A stored job without facts is never sent.
- `VS` is 1 to 1000, always with a value. Never in the Jinka page form.
- The first `VS` stands only right after `IN;` (after `SP1;` in the pen select form; after `IN;` and its
  line end in the line forms).
- A later `VS` needs that first one, and its value is not above the first one's. It stands only before the
  `PU;` of a path (the first path included) or between two draws of one path. So it never follows another
  later `VS`, a `PU;`, the move after it or a `PD;`.
- One more place for a later `VS`: after the last draw, before `PU0,0;`. Only the value of the first `VS`
  may stand there, and only after a slower one. The check does not ask for it: a job that
  ends slow is `ok` too.
- The check does not know the preset, so it does not check a `VS` against the cutter's `vs_range`. The
  emitter does (section 6).
- `SP1;` and `SP0;` appear in the pen select form only, and there both must appear, each at its one
  place.
- The line end follows every `;` in the line forms and appears nowhere else. No LF and no CR appear in
  `Plain` and `PenSelect`. In `JinkaPage` the only CR LF is the trailer.
- The trailer is the last thing in the job.
- Zero paths are allowed by the check: `IN;PU0,0; ` is `ok` in the plain form, and `IN;PU0,0;PG;` with
  CR LF is `ok` in the Jinka page form. The emitter never writes such a job (section 6).

Grammar of each new form for the check, in short (the full grammar is section 5):

| Form | Grammar |
|---|---|
| `LinePerCommandCrLf` | `LinePerCommand` with CR LF as the line end; trailer one space. |
| `LinePerCommandPadded` | `LinePerCommand` (LF); trailer `@ @` and 101 spaces at the padding place. |
| `JinkaPage` | `"IN;" { "PU" p ";" "PD" p ";" { "PD" p ";" } } end "PG;" CR LF`, no line ends, no `SP`, no `VS`, no `PA`. |

## 9. Quirks and open questions

| # | Quirk or question | What FlatCraft does now | What a tester does | Conf. | Source |
|---|---|---|---|---|---|
| 1 | Scale: 1016 per inch (40 per mm) against about 1021 (HP 7475A, Inkcut) or 1000 (HP 7470A, HELO). | 40 per mm; the preset's scale calibrates odd plotters. | Cut a 250 mm line at 40 per mm on each brand and measure it. | [M] for 40 per mm, [1] each for the others | H 3, H 8 row "Units per inch", H 9 question 1 |
| 2 | Axis direction and sign per brand. GCC and Vevor: X is the feed. Roland: +Y points away from the operator. Others: not stated. | HPGL X = app x, HPGL Y = app y (section 2). FlatCraft choice (provisional). | Send `IN;PU0,0;PD400,0;PU;` and note which axis moved and where 0,0 is. | [1] / unresolved | H 3, H 8 rows "Axis direction" and "Roland +Y vs FlatCraft y", H 9 question 2 |
| 3 | Creation PCut CT630: `PU x,y` lifts but does not move. | The first move of a path is `PU;` then `PA<x>,<y>;` (section 3). | H 9 has no question for it. FlatCraft's own: on a CT630, send `PU;PA800,0;` and `PU800,800;` and see which one moves. | [1] | H 2.1, H 6 (IC#425) |
| 4 | USCutter LaserPoint: a bare `PU;` at the end left the display at "Waiting" until a power cycle; end with `PU0,0;`. H says the source of this report could not be found again, so treat it as unconfirmed. | Every job ends with a `PU` and a point: `PU0,0;`, on a roll the end behind the last cut (section 5). Nobody knows whether the display takes that one too. | H 9 has no question for it. FlatCraft's own: on a LaserPoint, end one job with `PU0,0;` and one with `PU;`, and watch the display. | [1], source unlocated | H 6 |
| 5 | USCutter MH MK2 over usblp: commands corrupted every 68 to 72 bytes unless each command ends with LF. | The one command per line form (section 5). | Send a long job with and without LF after each command over the printer-class port. | [1] | H 2.1, H 6 (IC#367), H 9 question 4 |
| 6 | `VS` unit and range per brand (cm/s or mm/s). | `VS` off by default; when on, written as is, 1 to 1000. | Send `VS100;` and other values and watch the panel and the cut. | [1] each | H 4, H 9 question 5 |
| 7 | Jinka job end: the tester's job ends `PG;` and cut; the vendor tool's jobs end `!PG;`. Answered for `PG;`: it runs the job on the 1351 and the 721. | The Jinka page form ends with the end `PU`, `PG;` and one CR LF (section 5). `!PG;` is `unrecognised`. | Only if a Jinka ever ignores a job: send the golden with `!PG;` and with no page end, and see which ones run. | [1] each | I53-SM, I53-T4, H jinka 3 (JI-T3), H 8, H 9 question 18 |
| 8 | Jinka axes: the head moves left from the origin, the origin is at the front right, the vinyl feeds from the back to the front. Without a mirror the 1351 cut the design turned 180 degrees. Answered: with the mirrors both models cut as on the canvas. | The Jinka presets write with `swap_xy` and mirror both axes across the job's roll (section 2). | Nothing, it is confirmed with 0.3.1. | 1351 [1], 721 [1] | I53-SM, I53-T2, I53-T4, H 9 question 16 |
| 9 | Jinka speed and force: the 1351 (2019) takes them only from its panel, the 720 (2025) from the software. | No `VS` in the Jinka page form; panel values rule. | Find out which commands SignMaster sends for speed on the 720 (print to file). | [1] | I53-SM, H 9 questions 17 and 21 |
| 10 | Vevor SK-720T: one tool sends a prelude `PU;PU0,0;PU;IN;PA;PU;` and a trailer. | FlatCraft sends neither: the CR LF form starts with `IN;` (section 5). | Send the CR LF golden without the prelude and see whether it cuts. | [1] | H 5 (TRF), H 9 question 22 |
| 11 | Write size and pauses on `0483:5750` boards. | 64 bytes with no pause by default, 16 bytes with 10 ms on the SK-720T (section 10). | Send a long job and watch for lost data or stalls. | [1] each | H 8 row "Write size on 0483:5750 boards", H 9 question 19 |
| 12 | Does a cutter take a `VS` inside a job, and does the head stop at one between two draws? HP's manual says that a `VS` works at its place in the job, and no manual says anything about a stop (section 5, "Speed inside a job"). One tool for the Vevor EH-720TS sends `SP2;VS80;` and later `SP1;VS80;` in one job, and that works on its author's machine: the same value, at a tool change with the pen up. No cutter has confirmed a changed `VS`, or one between two draws. | A later `VS` is written only when the preset sets a speed, and only where the speed changes. | Set the panel so that the cutter takes the speed from the computer. Then run the jobs H1 to H4 of the research note: time the lines, and look and listen for a stop at each `VS`. | [1] for the order and for the Vevor job, [M] for lasting; a changed `VS` is unknown on a cutter | H corner 2.1, 2.3 (VEV-EH), 6.2 |
| 13 | Does `VS` also change the speed with the knife up? The HP manuals say that `VS` is the speed with the pen down and that the speed with the pen up depends on the device. Mimaki cutters have an own command for that speed (`ZA`). For the other cutters our notes say nothing. | A path that ends slow leaves its speed active for the next `PU;` and `PA`. Before `PU0,0;` the set speed is sent again. The cut stays right; if the answer is yes, those moves take longer. | One job with a low and one with a high `VS`, each with short cuts far apart. Compare the time of the moves between the cuts. | [M] for HP and Mimaki, unknown for the others | H corner 2.1 (HP2D, HP75), H 4 (MIM-FX) |
| 14 | Vevor EH-720TS: the speed that is sent is written to the panel. Nothing says whether that wears out a memory when a job has many `VS`. | Nothing special: a `VS` only where the speed changes. | Watch whether the speed on the panel changes during a job, and whether it stays there after the job. | [1]; the wear: [I] | H corner 2.2 (VEV-EH) |
| 15 | Where does the next job start after a job that ended behind its last cut? On a Jinka the person sets the origin for each file on the stick (I76); over the cable it is not known. Vevor, Saga and Teneth: not known. | FlatCraft asks about the origin before every HPGL job and promises nothing. | Send two small jobs over the cable without touching the panel. Does the second one lie behind the first or on it? | gap | I76, RE |

## 10. Sending over USB (printer class)

Since 0.3.0 FlatCraft sends the checked HPGL job to a cutter over USB printer class. The driver contract
(how the job is cut into writes, stop and failure) is `driving-hpgl.md`. This section holds the device
facts and rules it rests on.

| Rule | Conf. | Source |
|---|---|---|
| The ids: `0483:5750` (Jinka XL Pro, Skycut/MakerCraft, Vevor EH-720TS and SK-720T) and `7447:5419` (USCutter MH MK2). `0483:5750` is a stock ST PID (usb.ids calls it "LED badge"), so FlatCraft takes it only with a printer-class interface (class 07). | [M] | H 2.4 (USBIDS) for `0483:5750`; H 2.4 for `7447:5419` |
| Several presets share `0483:5750`. A found device offers every preset of its id, and the person picks. FlatCraft never picks a model on its own. | FlatCraft rule | spec |
| Raw bulk OUT on the printer interface, with no class requests, no CDC requests and no reads. A board that needs CDC requests (Vevor KH-870, "CH554_CDC") is not driven in 0.3.0. | [1] for raw writes; send-only: FlatCraft rule | H 1.8 (TRF, I53), H 6 (MCM) |
| Never a byte before the job starts: no probe, no status question. | FlatCraft rule | spec |
| Write size and pause per preset (`pacing { max_write, pause_ms }`): SK-720T 16 bytes and 10 ms. | [1] | H 1.8, H 5 (TRF) |
| Every other preset: 64 bytes and 0 ms. One full-speed USB packet, the size MCM found safe on a Vevor board; USB NAKs give back pressure. | FlatCraft choice (provisional); 64 bytes [1] | H 6, H 8 (MCM) |
| Speed (`VS`): sent only when the preset gives a `vs_range` from the research (EH-720TS: 20 to 400 mm/s), and off by default. A speed outside the preset's `vs_range` is refused when the preset is checked (`validate_values`), and the emitter refuses it as an error before any byte is built. FlatCraft never clamps it silently. | [1] for the range; the rest FlatCraft rule | H 4, H 1.8 (VEV-EH) |
| Never `FS`. | FlatCraft rule | section 4 |
| The axis swap per preset (`swap_xy`, section 2). | FlatCraft choice (provisional) | section 2 |
| Speed and force come from the cutter's panel, unless the preset sends a speed (`VS`); force always comes from the panel. | FlatCraft rule | H 1.8 (column "Panel"), I53-SM |
| FlatCraft never knows when the cut ends: the job is done when its last byte went out (`driving-hpgl.md` section 4). | FlatCraft rule | spec |
