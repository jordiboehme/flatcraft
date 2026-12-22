# Bench checklist: corner speed on the Cameo 2

This is the checklist for the bench tests of `docs/protocol/research/corner-speed-cutters.md`
section 6.1 (issue #66), plus two large circle jobs that Jordi added and T9 to T16, which followed from
the results. The jobs come from the
developer tool `crates/flatcraft-device/examples/cameo_bench.rs`. FlatCraft itself cannot send
them, because they change the speed in the middle of a job.

## How to use the tool

```sh
cargo run -p flatcraft-device --example cameo_bench -- list
cargo run -p flatcraft-device --example cameo_bench -- print t1
cargo run -p flatcraft-device --example cameo_bench -- send t1
```

- `list` shows every job in one line each.
- `print <job>` shows the job bytes, one command per line, the byte count and the expected time.
  It needs no plotter.
- `send <job>` sends one job to the Cameo 2 (`0b4d:112b`). It shows the job, what to load and the
  area on the mat. Then it waits for Enter. Ctrl-C before Enter sends nothing.
- After Enter, stop a job only on the touchscreen (pause or cancel). Ctrl-C during a write can
  leave part of a command in the plotter. If that happens, switch the plotter off and on.
- Close FlatCraft and Silhouette Studio first. The tool holds the USB connection for one job only.
  If it cannot open the plotter, it says why and sends nothing.
- Options: `--tool pen|blade` (pen sends `FC0`, blade sends `FC18`) and `--force <n>` (1 to 33).
  T5 fixes the tool (blade). T8 fixes the tool and the forces. The tool refuses these options there.
- Default forces: pen 10, blade 10 (good for vinyl, raise it for cardstock). T8 runs at speed 5.
- T12 to T16 fix the tool and send `FC0`. The blade jobs of them send force 8 when you give none.

The tool sends through the library's own path: the safety check (`check_safe`, Cameo12 allowlist),
a `CheckedJob` and `MachineTransport`, which runs `gpgl_driver` for Cameo12. So the pre-send status
check runs (only `0` starts the job), and the watch after `H` runs until the plotter says `0`.
After a failed or partial write nothing more is sent.

### The timeline

The tool prints the time in ms from the first job write: each write with its bytes, each change of
the status answer (`1` moving, `3` paused, `4` cancelled, `0` ready) and the end. At the end it
prints the total time from the first write to the final `0`. Write that number in the results.

- After the last write the plotter is asked every 2 s. So the total can be up to 2 s longer than
  the cut. Take the time of single lines from the video.
- `3` means paused on the touchscreen, or the first answers of a cancel. Resume goes on.
- `4` means cancelled on the touchscreen while the knife cut. After a cancel, press Eject before
  the next job. The tool says so.

### Measuring

- Phone video at 60 fps next to the mat, or a stopwatch for lines over 5 s.
- Note the time of each line, any stop or hesitation (sound, video, ink dot), the solenoid click
  of a lift and the look of each joint and corner.

## Layout on the mat

All positions are mm from the physical top-left corner of the 12 x 12 inch mat (device `0,0`), not
from the printed grid. x runs across the carriage, y down the mat. Paper and vinyl both go at the
top left of the mat, at 0,0.

- **A4 paper sheet 1** (portrait, 210 x 297 mm): T1, T3, T4, T6 and `t6-dense`. All its jobs lie
  inside x 10 to 200 and y 10 to 287 mm, and no two of them overlap. So one A4 sheet holds them all.
- **A4 paper sheet 2**: the two large circles, `circle-passes` at the top and `circle-quarters`
  below it.
- **Vinyl piece 1** (about 12 x 16 cm): T5, `t5-c-fc0`, `t5-c-one` and T8. All its jobs lie inside
  x 10 to 110 and y 10 to 150 mm, and no two of them overlap.
- **Vinyl piece 2** (a fresh piece, same place and size): the T9 host compensation jobs.
- **Vinyl piece 3** (a fresh piece at the top left): `t10-offsets`, the blade offset calibration.
- **Vinyl piece 4** (a fresh piece of A4 size, 21 x 29.7 cm, portrait, at the top left): `t12-align`,
  `t13-change`, `t14-corners`, `t14-small` and `t16-travel`. All lie inside x 10 to 200 and y 10 to
  287 mm, and no two of them overlap.
- **A4 paper sheet 3**: `t15-pen`.
- `tests/bench_jobs.rs` checks both: every job lies on its paper or vinyl, and no two jobs of one
  sheet overlap.
- The results of 2026-12-19 were cut with the first layout (200 mm lines, T5 low on the mat). The
  jobs now have the layout below.

| Job | Load | Area on it (y, x in mm) |
|---|---|---|
| `circle-passes` | A4 paper 2 | y 19 to 141, x 44 to 166 (centre 105, 80) |
| `circle-quarters` | A4 paper 2 | y 149 to 271, x 44 to 166 (centre 105, 210) |
| `t1` | A4 paper 1 | y 18 to 32, x 13 to 197 (lines at y 20 and 30) |
| `t3` | A4 paper 1 | y 38 to 42, x 13 to 197 (line at y 40) |
| `t4` | A4 paper 1 | y 48 to 52, x 13 to 197 (line at y 50) |
| `t4-ctrl-a` | A4 paper 1 | y 58 to 62, x 13 to 197 |
| `t4-ctrl-b` | A4 paper 1 | y 68 to 72, x 13 to 197 |
| `t4-ctrl-c` | A4 paper 1 | y 78 to 82, x 13 to 197 |
| `t1-ctrl-a-slow` | A4 paper 1 | y 88 to 92, x 13 to 197 |
| `t1-ctrl-a-fast` | A4 paper 1 | y 98 to 102, x 13 to 197 |
| `t1-ctrl-b` | A4 paper 1 | y 108 to 122, x 13 to 197 (lines at y 110 and 120) |
| `t3-ctrl` | A4 paper 1 | y 128 to 132, x 13 to 197 |
| `t6-prefill` | A4 paper 1 | y 137 to 143, x 13 to 197 |
| `t6-r20-s10` | A4 paper 1 | y 154 to 196, x 19 to 61 |
| `t6-r20-s3` | A4 paper 1 | y 154 to 196, x 79 to 121 |
| `t6-r5-s10` | A4 paper 1 | y 169 to 181, x 139 to 151 |
| `t6-r5-s3` | A4 paper 1 | y 169 to 181, x 169 to 181 |
| `t6-r2-s10` | A4 paper 1 | y 207 to 213, x 27 to 33 |
| `t6-r2-s3` | A4 paper 1 | y 207 to 213, x 47 to 53 |
| `t6-r2-s10-tol05` | A4 paper 1 | y 207 to 213, x 67 to 73 |
| `t6-r2-s3-tol05` | A4 paper 1 | y 207 to 213, x 87 to 93 |
| `t6-dense` | A4 paper 1 | y 225 to 263, x 19 to 97 |
| `t6-dense-s3` | A4 paper 1 | y 225 to 263, x 109 to 187 |
| `t5-a` | vinyl 1 | y 11 to 33, x 11 to 83 |
| `t5-b` | vinyl 1 | y 34 to 56, x 11 to 83 |
| `t5-c` | vinyl 1 | y 57 to 79, x 11 to 83 |
| `t5-ref` | vinyl 1 | y 80 to 102, x 11 to 83 |
| `t5-c-fc0` | vinyl 1 | y 103 to 125, x 11 to 83 |
| `t5-c-one` | vinyl 1 | y 11 to 33, x 87 to 109 |
| `t8` | vinyl 1 | y 129 to 137, x 14 to 76 (lines at y 130 and 136) |
| `t8-ctrl` | vinyl 1 | y 141 to 149, x 14 to 76 (lines at y 142 and 148) |
| `t9-host-a` | vinyl 2 | y 13 to 37, x 13 to 67 (squares at x 15 and 45, top at y 15) |
| `t9-host-b` | vinyl 2 | y 43 to 67, x 13 to 67 (top at y 45) |
| `t9-host-ref` | vinyl 2 | y 73 to 97, x 13 to 67 (top at y 75) |
| `t10-offsets` | vinyl 3 | y 13 to 54, x 13 to 76 (six 15 mm tiles, map below) |
| `t12-align` | vinyl 4 | y 10 to 106, x 13 to 64 (ten 10 mm squares) |
| `t13-change` | vinyl 4 | y 13 to 217, x 178 to 196 (lines at x 180, 187 and 194) |
| `t14-corners` | vinyl 4 | y 14 to 105, x 72 to 153 (three rows, 28 mm apart) |
| `t14-small` | vinyl 4 | y 108 to 148, x 72 to 172 (two rows, 13 mm apart) |
| `t16-travel` | vinyl 4 | y 222 to 268, x 13 to 197 (cuts at x 15 and 195) |
| `t15-pen` | A4 paper 3 | y 17 to 109, x 16 to 96 (three rows, 30 mm apart) |

## How the jobs are built

- Every job starts with the header of `gpgl.md` section 9 (rows 1 to 12): `ESC 0x04`, `!s`,
  `FXf`, `FCn`, `FY1`, `FN0`, `TB50,0`, `\0,0`, `Z6096,6096`, `L0`, `FE0,0`, `FF0,0,0`. It ends
  with `H`.
- The first speed of a test is the header speed. The tool does not send a second `!` for it. For
  T1 the header has `!1`, and the `!10` comes between the two lines. T8 works the same way with
  `FX`.
- Coordinates are `round(mm * 20)`, sent `y,x`, absolute and rounded once.
- A `D` holds at most 16 points. T4 and T4 control A use one point per `D` on purpose.
- Never `FB`, `TB72` or any command that writes settings. Speed 1 to 10, force 1 to 33 and FC 0 to
  100: a value out of range is an error, never a clamp.
- Circles are flattened by the chord rule: the segment angle comes from the sagitta (0.01 or 0.05
  mm). They start at the rightmost point and end there again.

## Order

1. `circle-passes` and `circle-quarters` first (Jordi's addition): you can hear and see each speed
   change.
2. T1 and its controls.
3. T3, T4, T5, T6 pre-fill and T8 only when T1 shows that `!` works in a job.
4. The single T6 circles work without T1. T7 is left out (see below).
5. Follow-up after the run of 2026-12-19: `t5-c-one` and `t5-c-fc0` on vinyl 1, then `t6-dense`
   and `t6-dense-s3` on A4 paper 1.
6. Then T9 on vinyl 2: `t9-host-a`, `t9-host-b` and `t9-host-ref`.
7. Then T10 on vinyl 3: `t10-offsets`, to find the blade offset.
8. Then vinyl 4 with the blade: `t12-align`, `t13-change`, `t14-corners`, `t14-small`, `t16-travel`.
9. Then paper 3 with the pen: `t15-pen`.

## Circle passes and circle quarters (A4 paper 2, pen)

Pen, `FC0`, paper. The circle has a radius of 60 mm and is flattened at 0.01 mm. Its point count
is rounded up to a multiple of 4, so each quarter point is a vertex (176 points).

The passes join without a lift: one `M` to the start, then `D` runs. A pass ends on the start point
and the next `D` goes on from there. `gpgl.md` section 3 says that `D` cuts through absolute points
with the tool down, and section 6.1 T3 sends `D`, `!`, `D` in the same way. Whether the Cameo 2
lifts or stops between two `D` commands is part of what these jobs show.

### `circle-passes`

- Command: `cargo run -p flatcraft-device --example cameo_bench -- send circle-passes`
- What: 8 passes over the same circle at speeds 1, 10, 3, 8, 5, 10, 1, 10. A `!` before each pass
  (the first one is the header's).
- Expected: about 112 s tool down if every `!` works, about 302 s if only the first speed counts
  (provisional time model, 10 mm/s per speed step). The job is 13.8 KB.
- Listen: the motor pitch follows the speed. Each change should be easy to hear at the start
  point.
- Look: the head speed of each pass, any stop or ink dot at the start point, a thicker mark there.

### `circle-quarters`

- Command: `cargo run -p flatcraft-device --example cameo_bench -- send circle-quarters`
- What: 2 passes over the same circle. A `!` at each quarter point inside the pen-down run:
  10, 2, 10, 2 per pass. This is the in-run version of T3.
- Expected: about 23 s tool down if every `!` works, about 7.5 s if only the first speed counts.
- Listen: the pitch changes at each quarter point.
- Look: the head speed per quarter, any stop or ink dot at the quarter points (right, bottom, left,
  top of the circle).

`circle-passes` is the first real test of `!` in a job. If the head stays at speed 1 all the way
round (about 5 minutes), `!` does not work in a job. Then T3, T4, T5, T6 pre-fill and T8 can be
skipped.

| Job | Total time (tool) | Pass or quarter times (video) | Stop or dot at a change | Pitch change heard | Notes |
|---|---|---|---|---|---|
| `circle-passes` | 121 s | - | none | yes, at every pass | 2026-12-19, blade at depth 1, force 3, plain paper. Model: 111.5 s if every change works, 301.6 s if not. |
| `circle-quarters` | - | - | none | yes, at every quarter | 2026-12-19, blade at depth 1, force 3. The speed changed inside the pen-down run. |

## T1 and T2: speed between paths (A4 paper 1, pen)

Section 6.1 uses 200 mm lines from x 20. They do not fit on A4, so all lines here are 180 mm,
from x 15 to x 195.

- `t1`: `!1` line from (15, 20) to (195, 20), then `!10` line from (15, 30) to (195, 30).
  Expected with a speed change: line 1 about 18 s, line 2 about 1.8 s. Without it: both lines at
  speed 1 (about 36 s).
- T2 is the same job. Watch line 1 only: if it takes about 1.8 s, the `!10` came one command early
  (the look-ahead of `gpgl.md` section 7).
- `t1-ctrl-a-slow`: one line at `!1`. Expected about 18 s.
- `t1-ctrl-a-fast`: one line at `!10`. Expected about 1.8 s.
- `t1-ctrl-b`: T1 turned round, `!10` line first, then `!1` line. It rules out "first `!` wins"
  and "last `!` wins".

Commands, one run each:

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t1
cargo run -p flatcraft-device --example cameo_bench -- send t1-ctrl-a-slow
cargo run -p flatcraft-device --example cameo_bench -- send t1-ctrl-a-fast
cargo run -p flatcraft-device --example cameo_bench -- send t1-ctrl-b
```

| Job | Total time (tool) | Line 1 time (video) | Line 2 time (video) | Stop or dot | Notes |
|---|---|---|---|---|---|
| `t1` | - | about 20 s | about 2 s | none | 2026-12-19, blade at depth 1, force 3. Line 1 kept speed 1, so the `!10` did not come one command early (T2). |
| `t1-ctrl-a-slow` | | | - | | |
| `t1-ctrl-a-fast` | | | - | | |
| `t1-ctrl-b` | | | | | |

## T3: `!` inside a D run (A4 paper 1, pen)

- `t3`: `!10`, `M` (15, 40), `D` (105, 40), `!1`, `D` (195, 40). Expected: first half about 0.9 s,
  second half about 9 s.
- `t3-ctrl`: the same split line at y 130, all at `!10`.
- Watch: time of each half. A stop, dot or lift click at x = 105.

Commands, one run each:

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t3
cargo run -p flatcraft-device --example cameo_bench -- send t3-ctrl
```

Repeat with the blade on vinyl or cardstock (section 6.1), for example:
`cargo run -p flatcraft-device --example cameo_bench -- send t3 --tool blade --force 12`. The same works for T1, T4 and T6.

| Job | Total time (tool) | Half 1 (video) | Half 2 (video) | Stop, dot or click at x 105 | Notes |
|---|---|---|---|---|---|
| `t3` | - | - | - | no stop heard at the `!1` | 2026-12-19, blade at depth 1, force 3, paper, FC0. Smooth. |
| `t3-ctrl` | | | | | |

## T4: cost of a speed command (A4 paper 1, pen)

- `t4`: a 180 mm line at y 50 as 90 `D` of 2 mm, with `!10` before every `D`.
- `t4-ctrl-a`: the same 90 `D` without any `!` (y 60).
- `t4-ctrl-b`: the line as one `M` and one `D` (y 70). Section 6.1 says "one D with 2 points".
  The tool reads that as the line's 2 points: the start in `M`, the end in `D`.
- `t4-ctrl-c`: the same 90 collinear points, 16 per `D` (y 80).
- Watch: total time of each, dots every 2 mm. All four are about 1.8 s if nothing costs time. The
  tool's total has 2 s steps, so take the times from the video.

Commands, one run each:

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t4
cargo run -p flatcraft-device --example cameo_bench -- send t4-ctrl-a
cargo run -p flatcraft-device --example cameo_bench -- send t4-ctrl-b
cargo run -p flatcraft-device --example cameo_bench -- send t4-ctrl-c
```

| Job | Total time (tool) | Line time (video) | Dots every 2 mm | Notes |
|---|---|---|---|---|
| `t4` | - | - | - | 2026-12-19, blade at depth 1, force 3, paper, FC0. Stuttered audibly: each `!` costs a short hesitation, also when the speed does not change. |
| `t4-ctrl-a` | - | - | - | 2026-12-19, blade at depth 1, force 3, paper, FC0. Smooth. |
| `t4-ctrl-b` | - | - | - | 2026-12-19, blade at depth 1, force 3, paper, FC0. Smooth. |
| `t4-ctrl-c` | - | - | - | 2026-12-19, blade at depth 1, force 3, paper, FC0. Smooth: collinear vertices do not stop the head. |

## T5: corner with FC (vinyl 1, blade)

Blade, `FC18`. Three 20 mm squares per job, side by side from x 12, cut clockwise from the middle of the top edge, so all
four corners of each square are real corners.

- `t5-a`: speed 10, no `!` inside.
- `t5-b`: speed 10, `!2` right before each `D` that ends at a corner and `!10` right after it.
  Each edge is one `D` that ends at a corner, so most of each square runs at `!2` if `!` works.
- `t5-c`: speed 10, an extra point 1 mm before each corner. `!2` before the 1 mm `D` and `!10`
  after it.
- `t5-ref`: the same squares at plain `!2`.
- Watch: the corner shape with a loupe. Sharp, rounded, torn, a swivel mark in the wrong place.

Commands, one run each:

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t5-a
cargo run -p flatcraft-device --example cameo_bench -- send t5-b
cargo run -p flatcraft-device --example cameo_bench -- send t5-c
cargo run -p flatcraft-device --example cameo_bench -- send t5-ref
```

Add `--force <n>` for the material. `--tool` is fixed to the blade.

| Job | Total time (tool) | Corner look | Swivel marks | Notes |
|---|---|---|---|---|
| `t5-a` | - | fine | - | 2026-12-19, FC18, force 8, vinyl. |
| `t5-b` | | | | Not run. |
| `t5-c` | - | correct | - | 2026-12-19, FC18, force 8, vinyl. After each edge the head went to the left edge of the mat and came back to the same spot. The corners still cut correctly. So the trip costs time and wear, not accuracy. Check with `t5-c-fc0` and `t5-c-one`. |
| `t5-ref` | - | fine | - | 2026-12-19, FC18, force 8, vinyl. |

## T6: intake and curves (A4 paper 1, pen)

Each circle is its own job. Speed 10 and speed 3 for r 2, 5 and 20 mm at 0.01 mm. Also r 2 mm at
0.05 mm. The single circles work without T1.

- Watch: time per circle and stutter (sound, video). Compare with the table in section 5.2: at
  0.01 mm the intake keeps up only to about speed 2 for r 2 mm, speed 4 for r 5 mm and speed 8 for
  r 20 mm.
- `t6-prefill` needs T1: a 170 mm line at `!1` from (15, 140) to (185, 140) (about 17 s, so about
  11 KB arrive; section 6.1 has 250 mm, which does not fit on A4), then `!10` and the r 2 mm circle
  at 0.01 mm, centre (191, 140). Compare its circle with `t6-r2-s10`.

Commands, one run each:

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t6-r2-s10
cargo run -p flatcraft-device --example cameo_bench -- send t6-r2-s3
cargo run -p flatcraft-device --example cameo_bench -- send t6-r5-s10
cargo run -p flatcraft-device --example cameo_bench -- send t6-r5-s3
cargo run -p flatcraft-device --example cameo_bench -- send t6-r20-s10
cargo run -p flatcraft-device --example cameo_bench -- send t6-r20-s3
cargo run -p flatcraft-device --example cameo_bench -- send t6-r2-s10-tol05
cargo run -p flatcraft-device --example cameo_bench -- send t6-r2-s3-tol05
cargo run -p flatcraft-device --example cameo_bench -- send t6-prefill
```

| Job | Total time (tool) | Circle time (video) | Stutter | Notes |
|---|---|---|---|---|
| `t6-r2-s10` | - | - | none | 2026-12-19, blade at depth 1, force 3, paper, FC0. These jobs are a few hundred bytes and are in the buffer before the cut starts. So they do not test intake starvation: see `t6-dense`. |
| `t6-r2-s3` | | | | |
| `t6-r5-s10` | - | - | none | 2026-12-19, blade at depth 1, force 3, paper, FC0. |
| `t6-r5-s3` | | | | |
| `t6-r20-s10` | - | - | none | 2026-12-19, blade at depth 1, force 3, paper, FC0. |
| `t6-r20-s3` | | | | |
| `t6-r2-s10-tol05` | | | | |
| `t6-r2-s3-tol05` | | | | |
| `t6-prefill` | | | | |

## Follow-up of 2026-12-19

### Trips to the left edge (vinyl 1, blade)

In `t5-c` the head went to the left edge of the mat after each edge and came back to the same spot.
The corners still cut correctly. These two jobs find the cause.

- `t5-c-fc0`: `t5-c` exactly, but with `FC0`. The tool sends `FC0` whatever `--tool` says. If the
  trips stop, they come from `FC18`. The corners are rounder, because there is no firmware offset.
- `t5-c-one`: one 20 mm square at `!10` and `FC18`, with a single `!2` / `!10` pair around the 1 mm
  `D` to its first corner. The rest of the square is one `D`. Count the trips: one trip means the
  `!` causes it.
- Use the same force as `t5-c` (Jordi used 8 on vinyl): add `--force 8`.

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t5-c-one --force 8
cargo run -p flatcraft-device --example cameo_bench -- send t5-c-fc0 --force 8
```

| Job | Total time (tool) | Trips to the left edge | Corner look | Notes |
|---|---|---|---|---|
| `t5-c-one` | - | two or more (from memory, not counted on video) | - | 2026-12-19, new layout. FC18, force 8, vinyl. One `!2` / `!10` pair, yet the head went to the left edge, two or more times. `t5-a` (FC18, no `!`) made no trip. Next time: count the trips on a phone video and note after which command each one comes. |
| `t5-c-fc0` | - | none | rounded, not quite straight | 2026-12-19, new layout. FC0, force 8, vinyl. The head stayed on the squares. Rounded corners are expected with no blade compensation at all. A small mark at the start and end point in the middle of the top edge (these jobs have no overcut). |

### Intake starvation (A4 paper 1, blade at depth 1)

The single T6 circles are a few hundred bytes. They are in the buffer before the cut starts, so
they cannot show intake starvation. These jobs are about 16 KB: 50 circles of r 2 mm at 0.01 mm in
a grid of 10 x 5, 8 mm apart.

- `t6-dense`: speed 10. The intake takes about 25 s (16056 bytes at 640 bytes per second), the
  model cut about 6.3 s. If the intake starves the knife, you hear stutter or pauses between
  circles, most of all late in the job.
- `t6-dense-s3`: the same at speed 3, next to it. It has 16715 bytes (x needs 4 digits there), so
  the intake takes about 26 s. The model cut takes about 21 s, close to the intake time, so less or
  no stutter.
- `print` shows the byte count, the intake time and the model cut time of each job. The model does
  not count the moves between circles.

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t6-dense
cargo run -p flatcraft-device --example cameo_bench -- send t6-dense-s3
```

| Job | Total time (tool) | Stutter or pauses | When in the job | Notes |
|---|---|---|---|---|
| `t6-dense` | 46.9 s | none: smooth, no bursts or pauses | - | 2026-12-19, new layout. Blade at depth 1, force 3, paper. Far longer than the arrival time (about 25 s) and the model cut (6.3 s). |
| `t6-dense-s3` | 55.8 s | none, maybe a tiny bit smoother | - | 2026-12-19, new layout. Model cut 20.9 s, arrival about 26 s. |

## T9: host compensation and speed at the arcs (vinyl 2, blade)

The trips to the left edge need `!` together with `FC18`. With FlatCraft's own host compensation
the job sends `FC0` and FlatCraft cuts the corners itself, so a `!` there should cause no trip.

- The squares come from FlatCraft's own knife stage (`flatcraft_path::plan`, the code the app
  uses): blade offset 0.25 mm, pivot threshold 0 (an arc of radius 0.25 mm round every corner),
  overcut 0.5 mm, rounded to the Cameo 2 units by the knife stage. The tool sends `FC0` whatever
  `--tool` says.
- Two 20 mm squares per job, at x 15 and x 45. The pair is planned once and moved down by whole mm
  to each row, so all three jobs cut the same path in the same order.
- `t9-host-a`: all at `!10`.
- `t9-host-b`: `!2` right before each corner arc and `!10` right after it. Each square has 4 arcs
  (3 corners and the start corner before the overcut), so 8 `!` per square.
- `t9-host-ref`: the same squares at plain `!2`.
- Watch: compare the corners of b with a and ref under a loupe. Note any trip to the left edge.
- Use the force of your vinyl, for example `--force 8`.

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t9-host-a --force 8
cargo run -p flatcraft-device --example cameo_bench -- send t9-host-b --force 8
cargo run -p flatcraft-device --example cameo_bench -- send t9-host-ref --force 8
```

Result of 2026-12-19: Jordi says "They all don't look perfect". In the photos the three rows look
alike, so the slower arcs and the slower job made no visible difference. Next steps: calibrate the
host offset with FlatCraft's calibration pattern and repeat `t9-host-a`, and try a closed path that
starts and ends in the middle of an edge (research file section 7, questions 8 and 9).

| Job | Total time (tool) | Corner look | Trips to the left edge | Notes |
|---|---|---|---|---|
| `t9-host-a` | - | most sharp or nearly sharp, some (often lower right) slightly rounded | none | 2026-12-19, FC0, force 8, vinyl. No trip to the left edge. Small tail at the top-left (start) corner: the closing cut runs past the corner by about the overcut, and a short spur sticks out where the cut began. |
| `t9-host-b` | - | like `t9-host-a`, no visible gain | none | 2026-12-19, FC0, force 8, vinyl. No trip to the left edge. Small tail at the top-left (start) corner: the closing cut runs past the corner by about the overcut, and a short spur sticks out where the cut began. |
| `t9-host-ref` | - | like `t9-host-a`, no visible gain | none | 2026-12-19, FC0, force 8, vinyl. No trip to the left edge. Small tail at the top-left (start) corner: the closing cut runs past the corner by about the overcut, and a short spur sticks out where the cut began. |

## T10: blade offset calibration (vinyl 3, blade)

FlatCraft has the offset test pattern only as an agent tool (`tools.offset_series`), with no button
yet. This job does the same on the bench.

- Six tiles, each a 15 mm square planned with FlatCraft's own knife stage exactly like
  `t9-host-a`: host compensation, `FC0`, pivot threshold 0 (an arc at every corner), overcut
  0.5 mm, all at `!10`. Each tile has its own blade offset.
- Each tile is planned in the place of the first one and moved to its own place, so all six start
  at their top-left corner and run the same way.
- No numbers are cut. This map tells the tiles apart (`print t10-offsets` shows it too):

| | Column 1 (x 15) | Column 2 (x 37) | Column 3 (x 59) |
|---|---|---|---|
| Row 1 (y 15) | 0.15 mm | 0.20 mm | 0.25 mm |
| Row 2 (y 37) | 0.30 mm | 0.35 mm | 0.40 mm |

- Tiles are 15 mm, 7 mm apart. All lie inside x 13 to 76 and y 13 to 54 mm.
- Look at the corners with a loupe. Too small an offset rounds the corners. Too large an offset
  makes small loops or hooks at the corners. Pick the tile whose corners are the sharpest without a
  hook or overshoot. Leave out the top-left corner of each tile, where the cut starts and ends
  (T9 showed a tail and a spur there).
- Look at the tiles, pick the one that came out best and put its offset into the plotter preset in
  the Profiles window. Use Host knife compensation there.
- Default force 10. Use the force of your vinyl:

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t10-offsets --force 8
```

| Job | Total time (tool) | Best tile (row, column, offset) | Corners of the other tiles | Notes |
|---|---|---|---|---|
| `t10-offsets` | | row 2, column 3: 0.40 mm | | 2026-12-21, the largest of the six, so a third row follows. |
| `t10-offsets-row3` | | row 3, column 1: 0.45 mm, the best of all nine | | 2026-12-21, same vinyl, row 3 (y 59): 0.45, 0.50 and 0.55 mm. The neighbours 0.40 and 0.50 look worse, so the best is bracketed to about 0.05 mm. Judged by eye by Jordi, original Silhouette blade. A photo shows a sharp top-right corner at 0.45 mm. |

### The tail at the start corner

A photo of the 0.45 mm tile shows the tail: a spur about one offset above and to the right of the
start corner, from where the cut curves into the left edge. That is what the bytes give when the
blade points down (+y) at the start instead of to the right (+x). The knife stage assumes +x for the
first path of a job, and the bench plans every tile as a first path. But every tile, and every job
before it, ends with its overcut downwards, so the blade really points to +y [I]. In a FlatCraft job
only the first path has this problem, the later ones know the direction of the one before.

## T11: where the cut starts (vinyl 3, blade)

`t11-start` cuts a fourth row (y 81) with the best offset of T10, 0.45 mm. Column 1 starts at the
top-left corner as FlatCraft does today. Columns 2 and 3 start in the middle of the top edge and
run 0.5 and 1.0 mm past their start. Each tile is planned with the blade pointing to +x: true
only for column 3, since column 2 ends to the right. If the reading above is right, columns 1 and 2
have a spur at their start and column 3 has none. T9 and T10 left a small tail at the start corner; this shows
whether a start on a straight edge avoids it.

| Job | Column 1: corner start | Column 2: mid-edge, 0.5 mm | Column 3: mid-edge, 1.0 mm | Notes |
|---|---|---|---|---|
| `t11-start` | spur at the corner, as in T10 | spur above the start, curves into the edge; the outline does not close there | no spur, four sharp corners | 2026-12-21, original Silhouette blade, 0.45 mm, judged from photos and by Jordi |

The result is what the blade direction predicts: only column 3, where the blade really pointed to +x
at the start, is clean. So the tail comes from a wrong assumed direction at the first cut, not from
the offset and not from starting at a corner. It is more than a blemish: in column 2 the start of
the cut misses the line, so the shape stays open at its seam. The lap of columns 2 and 3 differs
too (0.5 and 1.0 mm), but the lap comes at the end of the cut and cannot make the spur at its start.

## T12 to T16: the next session (vinyl 4 with the blade, then paper 3 with the pen)

Nothing here is cut yet, so all results are empty. Six jobs answer these questions:

| Job | Question |
|---|---|
| `t12-align` | How long must the warm-up cut be, so that the first corner is clean? |
| `t13-change` | What does one speed change cost? |
| `t14-corners` | Does slowing down at corners give better corners? |
| `t14-small` | Does the Cameo 2 brake by itself in small text? |
| `t16-travel` | Does `!` also set the speed with the knife up? |
| `t15-pen` | Would slowing down at corners help a pen? |

### Before you start

- Blade: the original Silhouette blade of T10. The jobs use its offset, 0.45 mm. Another blade needs
  T10 first.
- Vinyl: one fresh piece of A4 size (21 x 29.7 cm, portrait), at the top left of the mat (0,0). It is larger
  than the pieces before, because T13 has 200 mm lines. It must stick well.
- Force 8. The jobs send it also without `--force 8`.
- Blade depth: the one that cuts this vinyl and not its backing at force 8. The notes of T5, T9 and T10
  do not say which depth that was. Write yours down.
- Paper: one A4 sheet for the pen job. A fine pen shows more than a thick one.
- A phone on a stand that films the whole sheet at 60 fps, and a loupe.
- Close FlatCraft and Silhouette Studio.
- Leave the vinyl on the mat for all five blade jobs and do not move it on the mat. Each job has its own
  place, so the order can change.

### When to stop

Pause on the touchscreen, then cancel, when the knife cuts into the mat, when the vinyl comes loose
or bunches up, when the head runs against a side, or when something sounds wrong. After a cancel press
Eject before the next job. Do not press Ctrl-C while a job is sent. Do not run the next job until you know what
happened.

### The straight lines at speed 1

T12, T14 and T15 begin with one to three straight lines at speed 1. They are not part of the test. The
Cameo 2 takes in about 640 bytes per second, and curves at speed 10 need more. While it cuts these lines the rest of
the job arrives. Without them the knife could wait in the middle of a letter, and the time of a row would be the time of
the USB cable. `tests/bench_jobs.rs` checks with the time model that every command is there in time.

### `t12-align`: how long must the warm-up cut be

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t12-align --tool blade --force 8
```

- Ten 10 mm squares, all at speed 10, five rows and two columns. Before each square a 5 mm line turns the
  blade the wrong way: 170 degrees off in the left column, 90 degrees off in the right one. Then comes the warm-up
  cut, then the square. It starts at its top-left corner and goes down.
- Only the length of the warm-up cut differs, from top to bottom: 2, 3, 4, 5 mm, and none in the last row.
- Look with a loupe at the top-left corner of each square: a tail beside the corner, or a seam that stays
  open. Then weed one square after the other: does it come out cleanly at that corner?
- Row 5 should show the tail. If it is clean too, the test says nothing about the length. Write that
  down: then the blade does not keep its direction while it is up (`gpgl.md` question 15), or the
  tail has another cause.
- Write down for each square: clean, tail or open.
- Result: the shortest length that is clean in both columns, plus 1 mm. If 5 mm is not clean, do not pick a
  number: then our model of the blade is wrong.

| Warm-up cut | Left column (170 degrees) | Right column (90 degrees) | Notes |
|---|---|---|---|
| 2 mm (row 1) | | | |
| 3 mm (row 2) | | | |
| 4 mm (row 3) | | | |
| 5 mm (row 4) | | | |
| none (row 5) | | | |

### `t13-change`: what a speed change costs

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t13-change --tool blade --force 8
```

- Three 200 mm lines down the mat, from left to right. Each is made of the same 51 pieces. Line 1 has no `!`
  between them, line 2 has 50 times `!10`, line 3 has 50 changes between `!9` and `!10`. After each line the
  mat goes all the way back, so you can tell them apart.
- Film it. Take the time of each line from the video, from the moment the mat starts to the moment it stops.
- Listen: does it stutter in line 2, in line 3, in both?
- One needless `!`: (line 2 - line 1) / 50. One real change: (line 3 - line 1 - 0.1 s) / 50. The 0.1 s is there because
  half of line 3 runs at speed 9.
- By the time model line 1 takes about 2 s. FlatCraft plans with 0.1 s per change [A], then line 3 takes about 7 s.

| Line | Time (video) | Stutter | Marks every 4 mm (loupe) | Notes |
|---|---|---|---|---|
| 1: no `!` | | | | |
| 2: 50 times `!10` | | | | |
| 3: 50 changes | | | | |

### `t14-corners`: are slower corners better corners

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t14-corners --tool blade --force 8
```

- Three rows with the same path: a 10 mm square, a star and "Fox" 10 mm high. Only the speed differs. Row
  1: speed 10. Row 2: slower at the corners, planned by FlatCraft as in a real job. Row 3: speed 2. Each row has its own
  4 mm warm-up cut, so none starts better than another.
- Film it and take the time of each row from the video, from its warm-up cut to the end of the "x".
- Weed all three rows. Then cut the rows apart, write the row number on the back, and shuffle them. Pick the best and the worst
  with the loupe before you turn them over. Look at the four corners of the square, the tips and the
  inner corners of the star, and the ends of the "F" and the "x": sharp, rounded, torn or lifted.
- Look at the left tip of the star too. The cut starts there, and in row 2 the short arc at the
  start still runs at full speed. Is that tip worse than the other tips of row 2, and worse than in row 3?
- If T12 says that 4 mm is too short, leave out the lower left corner of the square. It is the first one after the warm-up cut.
- By the time model, with the knife down: row 1 2.7 s, row 2 10.5 s and 38 speed changes, row 3 13.7 s.

| Row | Time (video) | Place without looking (1 = best) | Square | Star | "Fox" | Left tip of the star |
|---|---|---|---|---|---|---|
| 1 | | | | | | |
| 2 | | | | | | |
| 3 | | | | | | |

### `t14-small`: does the Cameo 2 brake by itself

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t14-small --tool blade --force 8
```

- "Fox" 5 mm high, three times in a row. Row 1 at speed 10, row 2 slower at the corners. The path is the same.
- Film it and take the time of each row from the video, from its warm-up cut to the end of the last "x".
- By the time model, with the knife down: row 1 2.6 s, row 2 16.9 s and 22 speed changes. Each row lifts the knife 13 times, which
  is not in these numbers.
- If row 1 takes much longer than about 5 s, the Cameo 2 brakes by itself in small text. T6 with its small circles
  points that way. Then the estimate is wrong for small text, and slowing down there may cost less than FlatCraft
  thinks.
- Weed it: which row has the better letters, and does a letter lift?

| Row | Time (video) | Letters | Notes |
|---|---|---|---|
| 1 | | | |
| 2 | | | |

### `t16-travel`: the speed with the knife up

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t16-travel --tool blade --force 8
```

- Ten cuts of 2 mm, left and right in turn, so the head travels 180 mm with the knife up between them. The
  first five cuts are after a `!1`, the other five after a `!10`. The way is the same.
- Watch the head on its way and time it: the first four long travels together, then the last four together.
- If `!` sets this speed too, each of the first four takes about 18 s, more than a minute together. If not,
  all eight look alike. You can see that without a clock.

| Travels | Time of four (video) | Notes |
|---|---|---|
| after `!1` | | |
| after `!10` | | |

### `t15-pen`: slower corners with a pen

Take the vinyl out. Load an A4 sheet of paper at the top left of the mat and put the pen in instead of the blade.
Set it so that it only touches the paper when it is down.

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t15-pen --tool pen
```

- FlatCraft draws with a pen at one speed. This job shows whether that should change. Force 10, `FC0`, no blade
  offset, no warm-up cut.
- Three rows with the same path: "Fox" 5 mm high, "Fox" 10 mm high and a star. Row 1: speed 10. Row 2: slower at the
  corners, planned on the path of the pen. Row 3: speed 2.
- Film it and take the time of each row from the video.
- Look with the loupe: ink dots in the middle of a line of row 2, where the speed changes. Corners that are darker than the
  lines. Lines that run past a corner or wobble after it.
- Leave out the place where each line starts and ends: the pen goes down and up there in all three rows.
- By the time model, with the pen down: row 1 2.5 s, row 2 10.8 s and 36 speed changes, row 3 12.4 s.

| Row | Time (video) | Ink dots at speed changes | Dark corners | Past the corner or wobble | Notes |
|---|---|---|---|---|---|
| 1 | | | | | |
| 2 | | | | | |
| 3 | | | | | |

### Write down once

| | Value |
|---|---|
| Date | |
| Vinyl (name, colour) | |
| Blade depth | |
| Pen and paper | |

### Not on the Cameo 2

On an HPGL cutter that takes its speed from the computer: write down the speed on its panel, send a job with another
speed, and look at the panel after the job. Does the new speed stay there? This is part of question 14 of
`docs/protocol/hpgl.md`.

## T7: intake per write (left out)

T7 would send a 63 KB job once with 256-byte writes and once with 4096-byte writes. The tool
cannot do it without a change to the library. The Cameo12 driver always cuts the job into writes
of at most `CAMEO12_MAX` = 256 bytes (`GpglDriver::new` in
`crates/flatcraft-device/src/driver/gpgl.rs` takes `CAMEO12_MAX.min(cfg.max_write)`), whatever
the link allows. The brief says not to change the library's pacing, so T7 has no job.
`--write-size` is refused with this reason.

## T8: force between paths (vinyl 1, blade)

Blade, `FC18`, vinyl, speed 5. The lines are 60 mm long (section 6.1 has 100 mm) so they fit on the vinyl piece.

- `t8`: `FX5` line from (15, 130) to (75, 130), then `FX20` line at y 136.
- `t8-ctrl`: the order turned round, `FX20` line at y 142, then `FX5` line at y 148.
- Watch: the cut depth of each line, scored or cut through. This extends `gpgl.md` open question 22.

Commands, one run each:

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t8
cargo run -p flatcraft-device --example cameo_bench -- send t8-ctrl
```

| Job | Total time (tool) | Line 1 depth | Line 2 depth | Notes |
|---|---|---|---|---|
| `t8` | | | | |
| `t8-ctrl` | | | | |
