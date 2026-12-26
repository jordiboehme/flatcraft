# Protocol vectors

Test vectors that pin a rule of the protocol layer to exact bytes. They are plain JSON, so any program can run them.

Both FlatCraft and the Maker Uplink box run the GPGL files (`safety/` and `driving/`) against their own code. The HPGL files (`hpgl/` and `driving-hpgl/`) are FlatCraft-only. A rule change is a vector change first: change or add the vector, see the runners fail, then change the code.

## Folders

- `safety/` - the structural safety check. One file per GPGL dialect (`cameo12.json`, `cameo3plus.json`, `cameo4plus.json`). The runner checks the exact number of cases in each file, so a case that goes missing is noticed: a new case also changes that number. The runner is `crates/flatcraft-device/tests/safety_vectors.rs`.
- `roll-end/` - the safety check of the feed block that can end a GPGL job on a roll (`../gpgl.md` section 9). The block is switched off, so these cases are FlatCraft-only for now and do not lie in `safety/`: a program that runs `safety/` does not need to know the block. Each case names its own `dialect`. The runner is `crates/flatcraft-device/tests/roll_end.rs`; 13 cases.
- `hpgl/` - the HPGL spec (`../hpgl.md`): its safety check and its exact job bytes, and one real job as a file. See "HPGL vectors" below.
- `driving-hpgl/` - the send-only HPGL driver contract (`../driving-hpgl.md`). See "HPGL driving vectors" below.

## File shape

```json
{
  "dialect": "Cameo12",
  "cases": [
    { "name": "what the case shows", "bytes": "\u001b\u0004H\u0003", "result": "ok" }
  ]
}
```

- `dialect` is the name of a `GpglDialect`: `Cameo12`, `Cameo3Plus` or `Cameo4Plus`.
- `bytes` is text. Each character is one byte, code 0 to 255. ESC (0x1b) is written `\u001b` and ETX (0x03) is written `\u0003`.
- `result` is one of `ok`, `forbidden`, `unrecognised` or `not_terminated`. These are the outcomes of the safety check for a complete job.

## Driving vectors

`driving/` holds one file per case for the driver contract (`../driving.md`). The file name is the name of the
case. The runner is `crates/flatcraft-device/tests/driving_vectors.rs`; it checks the exact number of files.

### Contract versions

The driver contract has versions (`driving.md` section 0, "Contract versions"). Version 1 is the rule set
of FlatCraft 0.2.0; version 2 adds the watch after `H` and the Eject mark on Cameo12. Each file names the
version it pins in `contract` (a missing field means 1). A file whose case version 2 decides differently
names `replaced_in: 2`, and a version 2 file pins the new outcome.

A runner of version N runs every file with `contract` <= N and no `replaced_in` <= N. It skips the rest.
The exact-count check counts all files, the skipped ones included. FlatCraft's runner is version 2; the
Maker Uplink box runs version 1 for now.

### File shape

```json
{
  "description": "what the case shows",
  "contract": 2,
  "dialect": "Cameo12",
  "can_read": true,
  "max_write": 4096,
  "job": "\u001b\u0004...H\u0003",
  "plotter": [ { "status": "0" }, { "stop_after_bytes": 1 } ],
  "writes": [ "\u001b\u0005", "\u001b\u0004...H\u0003", "\u001b\u0005" ],
  "waited_ms": 0,
  "result": "done",
  "bytes_out": 115,
  "needs_reset": false,
  "end_confirmed": true,
  "mark": "none"
}
```

| Field | Meaning |
|---|---|
| `description` | Plain words, for people. |
| `contract` | The contract version the case pins. A missing field means 1. |
| `replaced_in` | The contract version that decides this case differently. A runner of that version or later skips the file. Missing means the case holds in every version from `contract` on. |
| `dialect` | `Cameo12`, `Cameo3Plus` or `Cameo4Plus`. |
| `can_read` | Whether the link can read replies. `false` is a send-only link (`driving.md` section 10). |
| `max_write` | The most bytes one write may carry on the link (`driving.md` sections 1 and 5; the limit is inclusive). Required, there is no default. Some vectors use small values below the 256 bytes a real link must offer, to show the grouping. The scripted plotter fails a longer write with `NothingSent`, so a driver that ignores it cannot pass. |
| `job` | The job bytes, written as in the safety vectors (one character per byte, code 0 to 255). Every job passes the safety check of its dialect. |
| `plotter` | The script of the plotter, see below. |
| `writes` | Every write the plotter received, in order, one string per write. A status question is its own write `"\u001b\u0005"`. When a write fails part way, the part that arrived is the last entry. |
| `waited_ms` | The sum of all `Wait` steps, in milliseconds. |
| `result` | How the run ends: `done`, `cancelled_at_plotter`, `no_media`, `not_ready`, `no_answer`, `stopped` or `failed` (the step `Done`, the step `CancelledAtPlotter`, or the kind of `Refused`). |
| `bytes_out` | What `bytes_out()` returns at the end: the job bytes handed out in `Write` steps, status questions not counted, and a job write that failed with `nothing_sent`, `busy` or `denied` taken back. |
| `needs_reset` | What `needs_reset()` returns at the end (`driving.md` section 8). Every vector states it. |
| `end_confirmed` | Only when `result` is `done`: what `end_confirmed()` returns at the end. |
| `mark` | The mark the machine gets at the end: `none`, `power_cycle` when `needs_reset()` is true, `eject` when `needs_eject()` is true (`driving.md` section 8). Required on every file a version 2 runner runs. A version 1 runner ignores it. |

### The plotter script

The entries are read in order. Status answers, no-answers and late answers form one queue.

| Entry | Meaning |
|---|---|
| `{"status": "0"}` | The answer to the next status question. The plotter adds the ETX. Spaces in the text are kept. |
| `{"no_reply": true}` | The next status question gets no answer: the read ends with `Timeout`. |
| `{"late_status": "0"}` | The next status question gets this answer too late: its read ends with `Timeout`, and the answer arrives right after, so the next read finds it. The reference loop drains it before the next question (`driving.md` section 3). |
| `{"flood_after_questions": n}` | Once `n` status questions were written, the plotter keeps sending: every read that finds no answer waiting brings `1` ETX, without end. `0` floods from the start. The reference loop's drain gives up after 64 reads and the question is not written (`driving.md` section 3). Only the first such entry counts. |
| `{"fail_read_after_questions": n, "kind": k}` | Once `n` status questions were written, the next read that finds no answer waiting fails with `k` (the kinds of `fail_write_after` below), once; later reads work as before. `0` fails the first such read. The answer to a question already sent is read first. When this read is the drain before a status question, the reference loop does not write the question and reports the error as `nothing_sent` (`driving.md` sections 3 and 8). Only the first such entry counts. |
| `{"fail_write_after": n, "kind": k}` | The write that would take the total of received bytes above `n` keeps only the bytes up to `n` and fails with `k`: `maybe_partial`, `gone`, `timeout`, `nothing_sent`, `busy` or `denied`. With `nothing_sent`, `busy` and `denied` no byte of that write arrives: the plotter keeps none of it, whatever `n` is. A write of the status question that fails with `timeout` reaches the driver as `maybe_partial` (`driving.md` section 3). From then on every write and read fails with `gone`. |
| `{"gone_after": n}` | The same as `fail_write_after` with the kind `gone`. |
| `{"unplugged": true}` | The plotter is gone from the start: every write and read fails with `gone`. The drain before the first status question fails, and the reference loop reports it as `nothing_sent` (`driving.md` sections 3 and 8). |
| `{"stop_after_bytes": n}` | Not a plotter event: the runner calls `stop()` once, before the first `next()` at which `bytes_out()` is `n` or more. `stop_after_bytes: 0` stops before the first step. |
| `{"stop_after_questions": n}` | Not a plotter event: the runner calls `stop()` once, before the first `next()` at which `n` status questions were written. The pre-send question counts. |

- A status question is a write that is exactly `ESC 0x05`. It takes the next entry of the answer queue. When
  the queue is empty, the question gets no answer.
- The two counters differ: `fail_write_after` and `gone_after` count every byte the plotter received, the
  2-byte status questions included. `stop_after_bytes` counts `bytes_out()`, the job bytes handed out in
  `Write` steps only. `stop_after_questions` counts the status questions written, the pre-send one included.
- Only the first `fail_write_after` or `gone_after` entry counts.
- Every entry of the script is used by the run: each answer and no-answer is taken by a status question,
  the failure fires and the stop (`stop_after_bytes` or `stop_after_questions`) is called. The runner
  checks this, so a vector never scripts something that does not happen.

### The runner

The runner builds the driver from `dialect`, `can_read` and `max_write`, runs the reference loop of
`driving.md` section 3 over the scripted plotter (a `Wait` does not sleep, it is only added to `waited_ms`)
and compares `writes`, `waited_ms`, `result`, `bytes_out`, `needs_reset` and `end_confirmed`, and in
version 2 also `mark`. It also checks:

- After `stop()` and after a failed write of a status question, the next step is `Done` or `Refused`
  (`Done` once the write with `H` went out, `driving.md` section 7), or `CancelledAtPlotter` once the
  watch after `H` saw the cancel (version 2). After a failed `Write` and after a
  `Refused` step, every later step is `Refused`, many
  times over, never `Write` and never `AskStatus`. The scripted plotter drops writes after a failure, so
  this check is made on the steps, not on the recorded writes.
- When `result` is `done` or `cancelled_at_plotter`, the job writes joined (all writes but the status
  questions) are the job, exactly, and `progress()` is 1.0.
- After `CancelledAtPlotter`, every later `next()` returns `CancelledAtPlotter` again, many times over.

The vector format cannot express a loop error (a `next()` while a status question is still open), because
the reference loop never makes one. So no vector pins the loop-error rules of `driving.md` section 8: a
loop error is `Refused(Failed)`, `Done` in the wait after `H` (in the watch of version 2
`CancelledAtPlotter` once a cancel was seen), and a stop held during that question wins over it. A
driver must keep these rules all the same. FlatCraft pins them with the unit tests
`a_step_asked_while_a_question_is_open_is_a_loop_error`, `a_held_stop_wins_over_a_loop_error` and
`a_loop_error_in_the_wait_after_home_is_done` in `crates/flatcraft-device/src/driver/gpgl.rs`.

## HPGL vectors

`hpgl/` pins the HPGL spec (`../hpgl.md`, sections 7 and 8). The vectors are FlatCraft-only: the Maker
Uplink box does not run HPGL. The runner is `crates/flatcraft-device/tests/hpgl_vectors.rs`. It checks the
exact number of cases: 50 in `safety.json`, 8 in `jobs.json` and 2 in `jinka-roll.json`.

The text encoding is the same as in the safety vectors: each character is one byte, LF (0x0a) is written
`\n` and CR (0x0d) is written `\r`. Every `ok` job ends with its form's trailer (`hpgl.md` section 8): one space,
the Vevor padding `@ @` and 101 spaces in the padded form, or CR LF after `PG;` in the Jinka page form.

`jinka-signmaster-250mm.plt` is a real job, kept byte for byte (51 bytes): the SignMaster Cut job that cut
a 250 mm line on a Jinka for the tester in issue #53 (source `I53-SM` in `../research/hpgl.md`). The case
"tester's job" of `safety.json` holds the same bytes and must be `ok` as `JinkaPage`. The runner may also
read the file and compare it with that case.

### `safety.json`

```json
{
  "cases": [
    { "name": "what the case shows", "variant": "Plain", "bytes": "IN;PU0,0; ", "result": "ok" }
  ]
}
```

- `variant` is the name of an `HpglVariant`: `Plain`, `PenSelect`, `LinePerCommand`, `LinePerCommandCrLf`,
  `LinePerCommandPadded` or `JinkaPage`. The check reads the bytes as that form.
- `result` is one of `ok`, `forbidden`, `unrecognised` or `not_terminated` (`hpgl.md` section 8 says
  which one wins when several apply).

### `jobs.json`

```json
{
  "media": { "width_mm": 400.0, "height_mm": 600.0, "origin_x_mm": 7.5, "origin_y_mm": 12.5, "grid_width_mm": 392.5, "grid_height_mm": 587.5 },
  "paths": [ [[10.0, 20.0], [40.0, 20.0]] ],
  "collapsed": [],
  "cases": [
    { "name": "plain", "variant": "Plain", "speed": null, "swap_xy": false, "bytes": "IN;PU;PA700,1300;PD;PA1900,1300;PU0,0; " }
  ]
}
```

| Field | Meaning |
|---|---|
| `media` | The medium in mm: its size, the grid origin and the grid size. No mirror, scale 1, 40 units per mm. |
| `paths` | The paths in app mm, each a list of `[x, y]` points. |
| `collapsed` | The zero-based indices of the paths the emitter skips and reports (fewer than 2 points left after rounding). The same for every case. |
| `variant` | The `HpglVariant` the emitter writes. |
| `speed` | The preset speed. `null` means no speed, so no `VS`. |
| `swap_xy` | Whether the preset swaps the axes (`hpgl.md` section 2): `true` writes every point `Y,X`. A missing field means `false`; the four cases of Part 5 leave it out. |
| `bytes` | The exact file the emitter writes for these paths. Every one passes the safety check of its form. |

### `jinka-roll.json`

The same shape as `jobs.json`, for a Jinka roll job (`hpgl.md` section 7, "Jinka roll, mirrored"): the
medium is the job's roll (200 x 95 mm), and the cases mirror both axes. More fields:

| Field | Meaning |
|---|---|
| `media.kind` | `Roll` or `Mat`. A missing field means `Mat`. |
| `mirror_x`, `mirror_y` | The preset's mirror (`hpgl.md` section 2). A missing field means `false`. |
| `end` | The end the caller asks for (`hpgl.md` section 5, "The end of a job on a roll"): `behind_last_cut` or `origin`. Without it the medium must be a mat, where both give `PU0,0;`. |

## HPGL driving vectors

`driving-hpgl/` holds one file per case for the send-only HPGL driver (`../driving-hpgl.md`). The file name
is the name of the case. The vectors are FlatCraft-only. The runner is
`crates/flatcraft-device/tests/hpgl_driving_vectors.rs`; it checks the exact number of files: 16.

### File shape

The shape of `driving/`, without `dialect`, `can_read`, `contract` and `replaced_in`, plus `pacing`:

```json
{
  "description": "what the case shows",
  "max_write": 4096,
  "pacing": { "max_write": 64, "pause_ms": 0 },
  "job": "IN;PU700,1300;...;PU0,0;PG;\r\n",
  "plotter": [ { "stop_after_bytes": 0 } ],
  "writes": [],
  "waited_ms": 0,
  "result": "stopped",
  "bytes_out": 0,
  "needs_reset": false,
  "mark": "none"
}
```

| Field | Meaning |
|---|---|
| `description` | Plain words, for people. |
| `max_write` | The most bytes one write may carry on the link. |
| `pacing` | The preset's pacing: `max_write` (bytes per write) and `pause_ms` (the wait after every write but the last). The driver writes at most `min(pacing.max_write, max_write)` bytes per write (`driving-hpgl.md` section 3). |
| `job` | The job bytes, written as in the HPGL vectors. Every job is a golden of `hpgl/jobs.json` and passes the safety check of its form. |
| `plotter` | The script of the cutter, see below. |
| `writes` | Every write the cutter received, in order, one string per write. When a write fails part way, the part that arrived is the last entry. A failed write of which no byte arrived has no entry. |
| `waited_ms` | The sum of all `Wait` steps, in milliseconds. |
| `result` | How the run ends: `done`, `stopped` or `failed`. |
| `bytes_out` | What `bytes_out()` returns at the end: the job bytes handed out in `Write` steps, with a write that failed with `nothing_sent`, `busy` or `denied` taken back. A write that failed with `maybe_partial`, `timeout` or `gone` counts whole. |
| `needs_reset` | What `needs_reset()` returns at the end (`driving-hpgl.md` section 5). |
| `end_confirmed` | Only when `result` is `done`: always `false`. |
| `mark` | The mark the machine gets at the end: `power_cycle` when `needs_reset` is true, else `none`. Never `eject`. |

### The plotter script

Only these entries of the `driving/` script (see "The plotter script" above) are used, with the same
meaning: `{"fail_write_after": n, "kind": k}`, `{"gone_after": n}`, `{"unplugged": true}` and
`{"stop_after_bytes": n}`. There are no status questions, so `fail_write_after` and `gone_after` count
job bytes only. Every entry of the script is used by the run.

### The runner

The runner builds the driver from `job`, `pacing` and a link with `max_write` (and `can_read` true, which
the driver must ignore), runs the reference loop of `driving.md` section 3 over the scripted cutter (a
`Wait` does not sleep, it is only added to `waited_ms`) and compares `writes`, `waited_ms`, `result`,
`bytes_out`, `needs_reset`, `end_confirmed` and `mark`. It also checks:

- The cutter saw no read and no status question.
- After a `Refused` step every later step is `Refused`, many times over.
- When `result` is `done`, the writes joined are the job, exactly, and `progress()` is 1.0.
- `needs_eject()` is false and `end_watch()` is `None` at the end of every case.
