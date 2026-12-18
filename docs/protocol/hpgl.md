# HPGL file spec (generic HPGL cutters)

This is FlatCraft's own description of the HPGL that FlatCraft writes to a file for other cutting
plotters. It is the only source the HPGL emitter and the HPGL safety check may be written from
(clean-room rule). It is written in our own words from protocol facts. No code from other projects was
read or copied to write it.

Status: provisional. Nothing here was cut on a real HPGL plotter by FlatCraft yet.

### Where the facts come from

This document was written only from the research notes `docs/protocol/research/hpgl.md` (source key
H). H collects facts from vendor manuals, issue threads and other projects' source (Inkscape's
`plotter.py`, Inkcut and others). Reading other projects' source for facts is allowed for research
(Jordi's ruling of 2026-12-14, `AGENTS.md`), so that is no reason to doubt a fact. H gives each fact its
own sources; this document cites H with its section and, where it helps, H's own source key, for
example `H 2.1 (IC#425)`.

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
- spec: the FlatCraft 0.3.0 design, Part 5 (`docs/superpowers/specs/2026-12-18-flatcraft-0-3-0-design.md`).

### Notation

- Bytes are written as ASCII. `LF` is the byte `0x0a`, `ESC` is `0x1b`, the space is `0x20`.
- `\n` in a byte string is one LF byte. `<x>` and `<y>` are unsigned decimal integers.
- "Unit" means the HPGL plotter unit.

## 1. Scope

| Fact | Conf. | Source |
|---|---|---|
| FlatCraft writes HPGL only to a file, with the extension `.plt`. | FlatCraft rule | spec |
| In 0.3.0 FlatCraft sends no HPGL over USB or serial, and it reads no replies. | FlatCraft rule | spec |
| FlatCraft writes no DM/PL, no Roland `IW` or `!FS`, and no KNK `ZG;` / `@` wrapper. Each of these belongs to one brand (H 2.1, H 4); the file is plain HPGL. | FlatCraft rule | H 2.1, H 4 |

## 2. Units and axes

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Unit size | 40 units per mm (0.025 mm, 1016 per inch). | [M] | H 3 (HP2, SUM-SS, MIM-FX, IC#448, VEV-EH) |
| Odd plotters | Some plotters measure about 1021 or 1000 units per inch. FlatCraft calibrates them with the preset's `scale_x` and `scale_y`, never with another unit. | [M] | H 8, row "Units per inch" |
| Transform | For every point: add the grid origin (x and y in mm); mirror inside the media rect when the preset says so (`mirror_x`: x becomes media width minus x; `mirror_y`: y becomes media height minus y); multiply by the preset scale (`scale_x`, `scale_y`) and by 40; round half away from zero (Rust `f64::round`). | FlatCraft rule | - |
| Absolute rounding | Each absolute point is rounded on its own. Rounded deltas are never added up, so errors do not build up. | FlatCraft rule | - |
| Axes | HPGL X = app x (across the carriage). HPGL Y = app y (the feed direction). H leaves the axis and its sign open per brand (GCC and Vevor name X the feed axis; Roland +Y points away from the operator), so this is our pick until test cuts say more (section 9). | FlatCraft choice (provisional) | H 3, H 8 rows "Axis direction" and "Roland +Y vs FlatCraft y" |
| Point order | A point is written `X,Y`, x first. Note: GPGL writes `y,x` (`gpgl.md` section 2). HPGL does not. | [M] | H 2.1, H 4 |
| Number form | Unsigned decimal integers: digits only, no sign, no decimal point, no leading zeros (zero is `0`). | FlatCraft choice (provisional) | - |
| Never negative | A coordinate is never negative and never past the media size in units (`0..=round(width_mm * 40)` for X, `0..=round(height_mm * 40)` for Y, both ends included). Chinese boards must never get negative numbers. | [M] | H 3 row "Negative coordinates" (IC `hpgl.py:36-38`, VEV-EH) |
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
| `PU0,0;` | Lift and go back to 0,0. This is the job end. | [1] | H 6 (LaserPoint quirk; H says its source could not be found again), spec |

How FlatCraft uses them:

- The move to the first point of a path is two commands: `PU;` then `PA<x>,<y>;`. FlatCraft never writes
  the combined form `PU<x>,<y>;`. Reason: a Creation PCut CT630 lifted on `PU x,y` but did not move.
  [1] H 2.1, H 6 (IC#425). FlatCraft choice (provisional).
- The job end `PU0,0;` is the one place where the combined form is used. The tool is already up there, so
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
| `@` | DM/PL deselect and the KNK job end. Not HPGL. | [M] | H 4 |

FlatCraft rule: none of these is ever written, in any form.

## 5. Job sequence and the three forms

### Grammar

A job is, in this order:

```text
job      = "IN;" [ "SP1;" ] [ "VS" v ";" ] { path } "PU0,0;" [ "SP0;" ] " "
path     = "PU;" "PA" point ";" "PD;" draw { draw }
draw     = "PA" point { "," point } ";"
point    = x "," y
```

- `SP1;` and `SP0;` are written in the pen select form only, and there both are always written.
- `VS<v>;` comes right after `IN;` (after `SP1;` in the pen select form), only when the preset sets a
  speed.
- The `PA` right after a path's `PU;` holds exactly one point: the path's first point.
- After `PD;` come one or more `PA` commands with the rest of the path's points, in order.
- In the one command per line form, every `;` is followed by one LF.
- The last byte is one space (the padding).

### The three forms

| Form | Variant | What differs | Conf. | Source |
|---|---|---|---|---|
| Plain | `HpglVariant::Plain` | No `SP`. At most 16 points per `PA`. No LF. | 16 points: FlatCraft choice (provisional), the same chunk size as GPGL `D` (`gpgl.md` section 9) | - |
| With pen select | `HpglVariant::PenSelect` | `SP1;` right after `IN;`, and `SP0;` right after `PU0,0;`. At most 16 points per `PA`. No LF. | [M] for `SP1`, [1] for `SP0` | H 4, H 5 (Inkscape and KNK forms) |
| One command per line | `HpglVariant::LinePerCommand` | An LF (`0x0a`, not CR LF) after every `;`, and exactly one point per `PA`. No `SP`. | LF: [1]; one point per `PA`: FlatCraft choice (provisional) | H 2.1, H 6 (IC#367) |

Why the line form: a USCutter MH MK2 over usblp corrupted commands about every 68 to 72 bytes unless
each command ended with an LF. [1] H 2.1, H 6 (IC#367). One point per `PA` keeps each line short.
FlatCraft choice (provisional).

### Speed

| Fact | Conf. | Source |
|---|---|---|
| `VS<v>;` is written only when the preset sets `speed`. It is off by default. | FlatCraft rule | spec |
| `1 <= v <= 1000`. A value outside that range is an error and nothing is written. | FlatCraft rule | - |
| The value is written as is, in the cutter's own unit. FlatCraft does not convert it. | FlatCraft rule | - |
| The range covers every brand in H 4: Roland 1-85 cm/s, Vevor EH-720TS 20-400 mm/s. Summa gives 50-1000 mm/s on the panel, but the unit of its `VS` argument is only inferred (cm/s), so the upper bound 1000 is a FlatCraft bound, not a Summa fact. | [1] for Roland and Vevor; [I] for the Summa `VS` unit | H 4 (ROL-1850, VEV-EH, SUM-SS) |

### Padding

Exactly one space (`0x20`) is the last byte of the file, after the last command (after its LF in the
line form). Padding at the end is used by several senders, to flush the cutter's input buffer: [M] for
the padding, [I] for the reason, H 2.1 (VEV-EH, INK, IC#118). One space as Inkscape writes it: [1] H 2.1
(INK `plotter.py:110`). FlatCraft choice (provisional).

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
- Every check runs before the first byte is built. A failed check writes nothing.
- The listing (the human-readable view of the job) has one line per command, without its `;` and LF.
  Setup lines (`IN`, `SP1`, `VS`) and end lines (`PU0,0`, `SP0`) carry a description. Path lines carry
  the path's note. The padding has no line.

## 7. Exact bytes

This section is the reference for the golden test `hpgl_jobs_match_the_vectors` (Task 5) and for
`docs/protocol/vectors/hpgl/jobs.json`. If code and this section disagree, this section wins: the
implementer stops and reports.

### Test input

FlatCraft choice (provisional), chosen for the golden test:

- Medium: 400 x 600 mm (width x height). Grid origin x = 7.5 mm, y = 12.5 mm. Grid 392.5 x 587.5 mm (to
  the far edges). No mirror, scale 1, 40 units per mm.
- Coordinate limits: the medium size, X `0..=16000`, Y `0..=24000`.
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

## 8. Allowlist (the safety check)

The safety check takes the file bytes and the form (`HpglVariant`). It gives one of four results: `ok`,
`forbidden`, `unrecognised` or `not_terminated`. FlatCraft rule. The vectors are
`docs/protocol/vectors/hpgl/safety.json`.

The check decides in this order. The first step that applies gives the result.

1. **`forbidden`** when the file holds a token of section 4 anywhere, whatever else is wrong with it:
   - any `ESC` byte (`0x1b`) or `@` byte, anywhere in the file;
   - the letters `FS`, `FC`, `ZO`, `TO` or `PR` at the start of the file, or right after a `;` or an LF.
     The check looks for them only there: such a token right after a CR or a space comes out as
     `unrecognised` instead (still refused).
2. **`ok`** when the whole file parses as the grammar of section 5 for its form, with the limits below.
3. **`not_terminated`** when the file is a clean prefix of a valid job of its form, and nothing more:
   every byte so far fits the grammar and the limits, and the file ends right after a complete command
   (its `;`, and its LF in the line form) or is empty. This covers:
   - a file whose commands stop before `PU0,0;` (or, in the pen select form, before `SP0;`);
   - a file with all end commands but without the padding space.
4. **`unrecognised`**: everything else. For example a lowercase command, a second `IN;`, `IN;` not
   first, `SP` in a form that has none, a missing `SP` in the pen select form, an LF where none belongs or
   missing where one belongs, a second padding space, or bytes after the padding. A file that ends in the
   middle of a command is `unrecognised` too.

Limits that a valid job (and a clean prefix) must keep:

- Numbers are unsigned decimal integers: 1 to 7 digits (`0`-`9`) only, no sign, no point, no space. The
  check does not refuse leading zeros; the emitter never writes them.
- The check knows no medium, so it does not check the coordinate range of section 2. The emitter does.
- The `PA` after a path's `PU;` holds exactly 1 point. Every other `PA` holds 1 to 16 points (exactly 1 in
  the line form). A `PA` with an odd count of numbers is `unrecognised`.
- `VS` is 1 to 1000, only right after `IN;` (after `SP1;` in the pen select form), at most once.
- `SP1;` and `SP0;` appear in the pen select form only, and there both must appear, each at its one place.
- LF appears after every `;` in the line form and nowhere else. It appears nowhere in the other forms.
- The last byte is the single padding space.
- Zero paths are allowed by the check: `IN;PU0,0; ` is `ok` in the plain form. The emitter never writes
  such a job (section 6).

## 9. Quirks and open questions

| # | Quirk or question | What FlatCraft does now | What a tester does | Conf. | Source |
|---|---|---|---|---|---|
| 1 | Scale: 1016 per inch (40 per mm) against about 1021 (HP 7475A, Inkcut) or 1000 (HP 7470A, HELO). | 40 per mm; the preset's scale calibrates odd plotters. | Cut a 250 mm line at 40 per mm on each brand and measure it. | [M] for 40 per mm, [1] each for the others | H 3, H 8 row "Units per inch", H 9 question 1 |
| 2 | Axis direction and sign per brand. GCC and Vevor: X is the feed. Roland: +Y points away from the operator. Others: not stated. | HPGL X = app x, HPGL Y = app y (section 2). FlatCraft choice (provisional). | Send `IN;PU0,0;PD400,0;PU;` and note which axis moved and where 0,0 is. | [1] / unresolved | H 3, H 8 rows "Axis direction" and "Roland +Y vs FlatCraft y", H 9 question 2 |
| 3 | Creation PCut CT630: `PU x,y` lifts but does not move. | The first move of a path is `PU;` then `PA<x>,<y>;` (section 3). | H 9 has no question for it. FlatCraft's own: on a CT630, send `PU;PA800,0;` and `PU800,800;` and see which one moves. | [1] | H 2.1, H 6 (IC#425) |
| 4 | USCutter LaserPoint: a bare `PU;` at the end left the display at "Waiting" until a power cycle; end with `PU0,0;`. H says the source of this report could not be found again, so treat it as unconfirmed. | Every job ends with `PU0,0;`. | H 9 has no question for it. FlatCraft's own: on a LaserPoint, end one job with `PU0,0;` and one with `PU;`, and watch the display. | [1], source unlocated | H 6 |
| 5 | USCutter MH MK2 over usblp: commands corrupted every 68 to 72 bytes unless each command ends with LF. | The one command per line form (section 5). | Send a long job with and without LF after each command over the printer-class port. | [1] | H 2.1, H 6 (IC#367), H 9 question 4 |
| 6 | `VS` unit and range per brand (cm/s or mm/s). | `VS` off by default; when on, written as is, 1 to 1000. | Send `VS100;` and other values and watch the panel and the cut. | [1] each | H 4, H 9 question 5 |
