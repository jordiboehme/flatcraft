# Bench checklist: corner speed on the Cameo 2

This is the checklist for the bench tests of `docs/protocol/research/corner-speed-cutters.md`
section 6.1 (issue #66), plus two large circle jobs that Jordi added and T9 to T17, which followed from
the results. The jobs come from the
developer tool `crates/flatcraft-device/examples/cameo_bench.rs`. The app has no button for these
test jobs.

**Next session:** go to [T12 to T17](#t12-to-t17-the-next-session-vinyl-4-with-the-blade-then-paper-3-with-the-pen). It
is written so that you need nothing else on this page.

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
- T12 to T17 fix the tool and send `FC0`. The blade jobs of them send force 8 when you give none.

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
  `t13-change`, `t14-corners`, `t14-small`, `t16-travel` and `t17-lead-in`. All lie inside x 10 to 200 and y 10 to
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
| `t14-small` | vinyl 4 | y 108 to 164, x 72 to 172 (three rows, 13 mm apart) |
| `t16-travel` | vinyl 4 | y 222 to 268, x 13 to 197 (cuts at x 15 and 195) |
| `t17-lead-in` | vinyl 4 | y 112 to 208, x 12 to 64 (ten 10 mm squares) |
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
8. Then vinyl 4 with the blade: `t16-travel`, `t12-align`, `t17-lead-in`, `t13-change`, `t14-corners`,
   `t14-small`.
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

## T12 to T17: the next session (vinyl 4 with the blade, then paper 3 with the pen)

Not cut yet, so all results are empty.

> **In short**
>
> - **Have ready:** one fresh A4 size piece of vinyl (21 x 29.7 cm), a small leftover of the same vinyl, the mat,
>   the original Silhouette blade, one A4 sheet of paper, a fine pen, a loupe, tweezers, scissors, a phone on a
>   stand.
> - **Order:** find the blade depth on the leftover. Then `t16-travel`, `t12-align`, `t17-lead-in`, `t13-change`,
>   `t14-corners`, `t14-small` on the vinyl. Then look at the vinyl. Then `t15-pen` on the paper.
> - **Time:** the plotter moves for about 5 minutes in all, by our time model. With loading and looking plan
>   about an hour (a guess).
> - **Stop:** press pause on the plotter's touchscreen, then cancel. Then press Eject.
> - You have one piece of vinyl, and each job has its own place on it. So send each job only once.

Words used here:

- **Speed 1 to 10:** the plotter's own steps. 10 is the fastest.
- **Warm-up cut:** a short straight cut beside a shape, right before it. It turns the tip of the blade into the right
  direction.
- **Weeding:** peeling off the vinyl you do not keep.

### Step 1: get ready

1. Put in the original Silhouette blade, the one T10 was cut with. The jobs are made for it.
2. Put the leftover on the mat and open FlatCraft.
3. Cut the Peel test or the Quick check from Test patterns on it, at force 8.
4. Change the blade depth until the shapes peel off cleanly and the backing is not cut through. Our older notes give force
   8 for vinyl, but no depth.
5. Write the depth down in the table at the end of this step.
6. Close FlatCraft, and Silhouette Studio too. Only one program can talk to the plotter.
7. Press Eject and take the leftover off. Put the fresh vinyl on the mat, portrait, its top left corner in the top left corner of the mat.
   Press it down well everywhere.
8. Load the mat. Keep it loaded until step 7. Do not press Eject between the jobs.
9. Put the phone where it sees the whole vinyl and the head. Set it to 60 pictures per second.
10. Open a terminal in the FlatCraft folder with these jobs.

| | Value |
|---|---|
| Date | |
| Vinyl (name, colour) | |
| Blade depth | |
| Pen and paper (step 8) | |

### How each job goes

1. Start the video.
2. Type the command. The tool shows the job and waits. Nothing is sent yet. It also prints what we expect. You do not
   need to read that.
3. Press Enter. The job starts.
4. Wait until the tool says "Done" and shows the total time.
5. Stop the video.

**Stop the job** when the knife cuts into the mat, when the vinyl comes loose, when the head runs against a side,
or when something sounds wrong:

1. Press pause on the touchscreen, then cancel. Do not press Ctrl-C.
2. Press Eject.
3. Find out what went wrong before you go on.
4. Load the mat again at the same place.
5. Go on with the next job. Do not send the cancelled job again on this vinyl: it would cut into its own cuts. It needs
   a fresh piece.

`t12-align`, `t17-lead-in`, `t14-corners`, `t14-small` and `t15-pen` begin with one to four slow straight lines. They are not part of the
test. While the plotter cuts them it takes in the rest of the job, so that it never has to wait for data later.

### Step 2: `t16-travel`

Question: does the speed of the cuts also change how fast the head moves with the knife up?

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t16-travel --tool blade --force 8
```

- It cuts ten marks of 2 mm, left and right in turn. The first five are cut at speed 1, the other five at speed 10.
- Between the marks the head travels across the sheet with the knife up: four times, then a short step down, then
  four times again.
- Watch: are the first four travels slower than the last four?
- From the video: the time from the end of mark 1 to the start of mark 5, and from the end of mark 6 to the start of mark 10.
- Look at the marks: is the vinyl cut through and the backing not? If yes, go on with step 3.
- If not: press Eject, find a better blade depth on the leftover, and load the vinyl again at the same place. Do
  not send `t16-travel` again, its times are good.

| | Time (video) | Notes |
|---|---|---|
| Marks 1 to 5 | | |
| Marks 6 to 10 | | |

### Step 3: `t12-align`

Question: how long must the warm-up cut be, so that a shape begins cleanly?

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t12-align --tool blade --force 8
```

- It cuts ten 10 mm squares in five rows and two columns, with some short lines beside them.
- There is nothing to time. You look at the squares in step 7.

Then the second one, below the first:

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t17-lead-in --tool blade --force 8
```

Question: which shape of the warm-up cut turns the blade best?

- It cuts ten 10 mm squares again. The cuts beside them have different shapes.
- There is nothing to time here either.

### Step 4: `t13-change`

Question: how much time does one change of speed cost?

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t13-change --tool blade --force 8
```

- It cuts three 200 mm lines down the sheet, from left to right. After each line the mat goes all the way back.
- Listen: does a line stutter?
- From the video: the time of each line, from the moment the mat starts to move to the moment it stops.

| Line | Time (video) | Stutter | Notes |
|---|---|---|---|
| 1 (left) | | | |
| 2 (middle) | | | |
| 3 (right) | | | |

### Step 5: `t14-corners`

Question: are corners better when the plotter slows down for them?

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t14-corners --tool blade --force 8
```

- It cuts three rows. Each has a 10 mm square, a star and the word "Fox", 10 mm high. The rows differ only in
  speed.
- From the video: the time of each row, from the short cut under its square to the end of the "x".

| Row | Time (video) | Notes |
|---|---|---|
| 1 (top) | | |
| 2 | | |
| 3 (bottom) | | |

### Step 6: `t14-small`

Question: does the plotter slow down by itself in small text?

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t14-small --tool blade --force 8
```

- It cuts three rows. Each has the word "Fox" three times, 5 mm high. The rows differ only in speed.
- From the video: the time of each row, from the short cut under its first "F" to the end of the last "x".

| Row | Time (video) | Notes |
|---|---|---|
| 1 (top) | | |
| 2 | | |
| 3 (bottom) | | |

### Step 7: look at the vinyl

All blade jobs are done now. Press Eject and take the vinyl off the mat. Do not weed yet.

**The ten squares of `t12-align`**

1. Take the loupe. For each square look at the top left corner and at the first 3 mm of the left edge below it.
2. Look for a bulge to the left, a tail, or a piece of edge that is not cut.
3. Write down for each square: clean, bulge, tail or not cut.
4. Now weed the squares, one after the other. Does one hang on at that place? Write it down too.

| Row | Left square | Right square | Notes |
|---|---|---|---|
| 1 (top) | | | |
| 2 | | | |
| 3 | | | |
| 4 | | | |
| 5 (bottom) | | | |

**The ten squares of `t17-lead-in`**

Look at them in the same way.

| Row | Left square | Right square | Notes |
|---|---|---|---|
| 1 (top) | | | |
| 2 | | | |
| 3 | | | |
| 4 | | | |
| 5 (bottom) | | | |

**The three rows of `t14-corners`**

1. Weed all three rows.
2. Cut the rows apart with the scissors.
3. Write the row number on the back of each one.
4. Shuffle them, numbers down.
5. Compare them with the loupe: the corners of the square, the tips and the inner corners of the star, the ends of the
   "F" and the "x". Are they sharp, rounded, torn or lifted?
6. Do not count the left tip of the star. The cut starts there.
7. Put them in order, the best one first. Two can be equal.
8. Turn them over and write down the order.

| Row | Place (1 = best) | Square | Star | "Fox" |
|---|---|---|---|---|
| 1 | | | | |
| 2 | | | | |
| 3 | | | | |

**The three rows of `t14-small`**

1. Do the same with these rows.
2. Compare the letters. Did one lift or tear while you weeded?

| Row | Place (1 = best) | Letters |
|---|---|---|
| 1 | | |
| 2 | | |
| 3 | | |

**The three lines of `t13-change`**

1. Look along the lines with the loupe. Is there a mark every 4 mm?

| Line | Marks | Notes |
|---|---|---|
| 1 (left) | | |
| 2 (middle) | | |
| 3 (right) | | |

### Step 8: `t15-pen`

Question: would slower corners help a pen?

1. Take the blade out and put the pen in.
2. Set the pen so that it touches the paper only when it is down.
3. Put the A4 sheet of paper on the mat, portrait, at the top left. Load the mat.
4. Start the video and send the job:

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t15-pen --tool pen
```

- It draws three rows. Each has the word "Fox" 5 mm high, "Fox" 10 mm high and a star. The rows differ only in speed.
- From the video: the time of each row, from the first "F" to the end of the star.
- With the loupe: are there ink dots in the middle of a line? Are corners darker than the lines? Does a line run past its corner
  or wobble after it?
- Do not count the top left corner of the "F", the top of the "o", the top left corner of the "x" and the left tip of the star.
  The pen goes down and up there.

| Row | Time (video) | Ink dots in a line | Dark corners | Past the corner or wobble | Place (1 = best) |
|---|---|---|---|---|---|
| 1 (top) | | | | | |
| 2 | | | | | |
| 3 (bottom) | | | | | |

### Read this only when all tables are filled in

It says what each row was and what our model expects. If you read it first, you will see what you expect to see. The times come from the
time model (10 mm/s for each step of speed, 0.1 s for each change of speed [A]). They count only the time with the tool
down.

**`t16-travel`.** If `!` sets the travel speed too, the first four travels take about 18 s each, more than a minute together. If not,
all eight take the same time. This answers question 24 of `gpgl.md`.

**`t12-align`.** Before each square a 5 mm line turned the blade the wrong way, 170 degrees off on the left and 90 degrees on the
right. Then came the warm-up cut.

| Row | Warm-up cut | What the blade model expects |
|---|---|---|
| 1 | 2 mm | left: about 0.1 mm too far left at the corner. Right: clean |
| 2 | 3 mm | clean |
| 3 | 4 mm (FlatCraft did this up to 0.4.0) | clean |
| 4 | 5 mm | clean |
| 5 | none | the cut begins 0.45 mm left of the edge and comes back to it. On the left square it is farthest out about 1.5 mm below the corner, on the right one about 0.5 mm below it. A piece of the edge there is not cut |

- The length to use is the shortest one that is clean in both columns, plus 1 mm.
- If row 4 is not clean, pick no length: then our model of the blade is wrong.
- If row 5 is clean too, the test says nothing about the length. Then the blade does not keep its direction while it
  is up (question 15 of `gpgl.md`), or the tail of T10 has another cause.

**`t17-lead-in`.** Before each square a 5 mm line turned the blade the wrong way: exactly backwards on the left, 170 degrees off on
the right. Then came one of four shapes. All of them end straight down at the same place. An ideal blade that points exactly
backwards stays like that on a straight cut. A real one has friction, and then it can stay backwards from some more
directions. How much friction there is we do not know, so the last column has two guesses.

| Row | Shape | Length | Directions from which the blade ends more than 2 degrees off, with 5 and 15 degrees of friction |
|---|---|---|---|
| 1 | 4 mm straight (FlatCraft did this up to 0.4.0) | 4 mm | 3.3 %, 8.9 % |
| 2 | L: 1 mm, corner, 5 mm | 6 mm | 0.7 %, 2.4 % |
| 3 | quarter arc with a radius of 1.5 mm, then 4 mm | 6.4 mm | 0.0 %, 0.1 % |
| 4 | C: 3/8 of a circle with a radius of 1.25 mm, then 3 mm (FlatCraft does this today) | 5.9 mm | 0.0 %, 0.1 % |
| 5 | none | | |

- Row 1 bad on the left and rows 3 and 4 clean: the arc is worth it. Take the one that is cleaner. If they are equal, take
  row 3, it is the simpler shape.
- Row 1 as clean as the others in both columns: the straight cut stays.
- Row 5 clean too: the test says nothing, as with `t12-align`.

**`t13-change`.** All three lines are made of the same 51 pieces at speed 10. Line 1 has no speed command between them. Line 2
has 50 times `!10`, which changes nothing. Line 3 has 50 real changes between `!9` and `!10`.

- One needless `!` costs (line 2 - line 1) / 50.
- One real change costs (line 3 - line 1 - 0.1 s) / 50. The 0.1 s is there because half of line 3 runs at speed 9.
- The model says 2 s for line 1 and about 7 s for line 3. The result replaces the 0.1 s for a change (`CHANGE_S`).

**`t14-corners`.** The path is the same in all three rows.

| Row | Speed | Model time |
|---|---|---|
| 1 | 10 throughout | 2.7 s |
| 2 | slower at the corners, as FlatCraft plans it | 14.2 s, of that 3.8 s for 38 changes |
| 3 | 2 throughout | 13.5 s |

- Row 2 no better than row 1: then it is in question whether "Slow down at corners" should be on by default.
- Row 3 better than row 2: slow down more, or for longer. Lower `V90_MM_S` or raise `EASE_MM`.
- Row 3 as good as row 2: the lowest speed at a corner may be 2 instead of 1.
- Rows 2 and 3 take about the same time here, because the shapes are small. On larger shapes row 2 would be faster.
- The first 6 mm of the star in row 2 ran at speed 10. That is why its left tip does not count.

**`t14-small`.** The same three speeds.

| Row | Speed | Model time |
|---|---|---|
| 1 | 10 throughout | 2.5 s |
| 2 | slower at the corners | 18.5 s, of that 2.2 s for 22 changes |
| 3 | 2 throughout | 12.4 s |

- Each row lifts the knife 13 times, and that is not in the model times. So compare the difference between two rows, where the lifts cancel
  out.
- Row 3 minus row 1 is 9.9 s in the model. Much less means that the plotter brakes by itself in small text at speed 10.
  T6 with its small circles points that way.
- Then the times FlatCraft shows for small text are wrong, and slower corners cost less there than it thinks.

**`t15-pen`.** The same three speeds.

| Row | Speed | Model time |
|---|---|---|
| 1 | 10 throughout | 2.5 s |
| 2 | slower at the corners | 14.4 s, of that 3.6 s for 36 changes |
| 3 | 2 throughout | 12.4 s |

- Row 2 has better corners than row 1 and no ink dots: slower corners for pens are a candidate for 0.5.0.
- Else a pen stays at one speed, as today.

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
