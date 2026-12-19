# Bench checklist: corner speed on the Cameo 2

This is the checklist for the bench tests of `docs/protocol/research/corner-speed-cutters.md`
section 6.1 (issue #66), plus two large circle jobs that Jordi added. The jobs come from the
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

All jobs use the 12 x 12 inch mat. All positions are mm from the physical top-left corner of the
mat (device `0,0`), not from the printed grid. x runs across the carriage, y down the mat. Every
point lies between 10 and 290 mm.

- Sheet 1 holds T1 to T8. No two jobs of sheet 1 share any area, so you can run them all on one
  sheet of paper. T5 needs vinyl or cardstock: run it on its own sheet in the same place.
- Sheet 2 holds the two large circles.
- Sheet 3 holds the follow-up jobs of 2026-12-19: `t5-c-fc0` and `t5-c-one` on vinyl, `t6-dense`
  and `t6-dense-s3` on paper.
- `tests/bench_jobs.rs` checks that no two jobs of one sheet overlap.

| Job | Sheet | Area (y, x in mm) |
|---|---|---|
| `circle-passes` | 2 | y 89 to 211, x 19 to 141 |
| `circle-quarters` | 2 | y 89 to 211, x 159 to 281 |
| `t1` | 1 | y 18 to 32, x 18 to 222 (lines at y 20 and 30) |
| `t3` | 1 | y 38 to 42, x 18 to 222 (line at y 40) |
| `t4` | 1 | y 48 to 52, x 18 to 222 (line at y 50) |
| `t4-ctrl-a` | 1 | y 58 to 62, x 18 to 222 |
| `t4-ctrl-b` | 1 | y 68 to 72, x 18 to 222 |
| `t4-ctrl-c` | 1 | y 78 to 82, x 18 to 222 |
| `t1-ctrl-a-slow` | 1 | y 88 to 92, x 18 to 222 |
| `t1-ctrl-a-fast` | 1 | y 98 to 102, x 18 to 222 |
| `t1-ctrl-b` | 1 | y 108 to 122, x 18 to 222 (lines at y 110 and 120) |
| `t3-ctrl` | 1 | y 128 to 132, x 18 to 222 |
| `t6-prefill` | 1 | y 137 to 143, x 18 to 283 |
| `t8` | 1 | y 148 to 162, x 18 to 122 |
| `t8-ctrl` | 1 | y 168 to 182, x 18 to 122 |
| `t6-r2-s10` | 1 | y 157 to 163, x 147 to 153 |
| `t6-r2-s3` | 1 | y 157 to 163, x 167 to 173 |
| `t6-r2-s10-tol05` | 1 | y 157 to 163, x 187 to 193 |
| `t6-r2-s3-tol05` | 1 | y 157 to 163, x 207 to 213 |
| `t6-r5-s10` | 1 | y 114 to 126, x 234 to 246 |
| `t6-r5-s3` | 1 | y 114 to 126, x 264 to 276 |
| `t6-r20-s10` | 1 | y 14 to 56, x 239 to 281 |
| `t6-r20-s3` | 1 | y 64 to 106, x 239 to 281 |
| `t5-a` | 1 (vinyl) | y 188 to 212, x 18 to 102 |
| `t5-b` | 1 (vinyl) | y 213 to 237, x 18 to 102 |
| `t5-c` | 1 (vinyl) | y 238 to 262, x 18 to 102 |
| `t5-ref` | 1 (vinyl) | y 263 to 287, x 18 to 102 |
| `t5-c-fc0` | 3 (vinyl) | y 18 to 42, x 18 to 102 |
| `t5-c-one` | 3 (vinyl) | y 58 to 82, x 18 to 42 |
| `t6-dense` | 3 (paper) | y 99 to 137, x 19 to 97 |
| `t6-dense-s3` | 3 (paper) | y 149 to 187, x 19 to 97 |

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
5. Sheet 3 (follow-up after the run of 2026-12-19): `t5-c-one` and `t5-c-fc0`, then `t6-dense`
   and `t6-dense-s3`.

## Circle passes and circle quarters (sheet 2, pen on paper)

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

## T1 and T2: speed between paths (sheet 1, pen on paper)

- `t1`: `!1` line from (20, 20) to (220, 20), then `!10` line from (20, 30) to (220, 30).
  Expected with a speed change: line 1 about 20 s, line 2 about 2 s. Without it: both lines at
  speed 1 (about 40 s).
- T2 is the same job. Watch line 1 only: if it takes about 2 s, the `!10` came one command early
  (the look-ahead of `gpgl.md` section 7).
- `t1-ctrl-a-slow`: one line at `!1`. Expected about 20 s.
- `t1-ctrl-a-fast`: one line at `!10`. Expected about 2 s.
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

## T3: `!` inside a D run (sheet 1, pen on paper)

- `t3`: `!10`, `M` (20, 40), `D` (120, 40), `!1`, `D` (220, 40). Expected: first half about 1 s,
  second half about 10 s.
- `t3-ctrl`: the same split line at y 130, all at `!10`.
- Watch: time of each half. A stop, dot or lift click at x = 120.

Commands, one run each:

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t3
cargo run -p flatcraft-device --example cameo_bench -- send t3-ctrl
```

Repeat with the blade on vinyl or cardstock (section 6.1), for example:
`cargo run -p flatcraft-device --example cameo_bench -- send t3 --tool blade --force 12`. The same works for T1, T4 and T6.

| Job | Total time (tool) | Half 1 (video) | Half 2 (video) | Stop, dot or click at x 120 | Notes |
|---|---|---|---|---|---|
| `t3` | - | - | - | no stop heard at the `!1` | 2026-12-19, blade at depth 1, force 3, paper, FC0. Smooth. |
| `t3-ctrl` | | | | | |

## T4: cost of a speed command (sheet 1, pen on paper)

- `t4`: a 200 mm line at y 50 as 100 `D` of 2 mm, with `!10` before every `D`.
- `t4-ctrl-a`: the same 100 `D` without any `!` (y 60).
- `t4-ctrl-b`: the line as one `M` and one `D` (y 70). Section 6.1 says "one D with 2 points".
  The tool reads that as the line's 2 points: the start in `M`, the end in `D`.
- `t4-ctrl-c`: the same 100 collinear points, 16 per `D` (y 80).
- Watch: total time of each, dots every 2 mm. All four are about 2 s if nothing costs time. The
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

## T5: corner with FC (vinyl or cardstock, blade)

Blade, `FC18`. Three 20 mm squares per job, cut clockwise from the middle of the top edge, so all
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
| `t5-c` | - | correct | - | 2026-12-19, FC18, force 8, vinyl. After each edge the head went to the left edge of the mat and came back to the same spot. The corners still cut correctly. So the trip costs time and wear, not accuracy. Check with `t5-c-fc0` and `t5-c-one` (sheet 3). |
| `t5-ref` | - | fine | - | 2026-12-19, FC18, force 8, vinyl. |

## T6: intake and curves (sheet 1, pen on paper)

Each circle is its own job. Speed 10 and speed 3 for r 2, 5 and 20 mm at 0.01 mm. Also r 2 mm at
0.05 mm. The single circles work without T1.

- Watch: time per circle and stutter (sound, video). Compare with the table in section 5.2: at
  0.01 mm the intake keeps up only to about speed 2 for r 2 mm, speed 4 for r 5 mm and speed 8 for
  r 20 mm.
- `t6-prefill` needs T1: a 250 mm line at `!1` from (20, 140) to (270, 140) (about 25 s, so about
  16 KB arrive), then `!10` and the r 2 mm circle at 0.01 mm. Compare its circle with `t6-r2-s10`.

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

## Sheet 3: follow-up of 2026-12-19

### Trips to the left edge (vinyl, blade)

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
| `t5-c-one` | | | | |
| `t5-c-fc0` | | | | |

### Intake starvation (paper, blade)

The single T6 circles are a few hundred bytes. They are in the buffer before the cut starts, so
they cannot show intake starvation. These jobs are about 16 KB: 50 circles of r 2 mm at 0.01 mm in
a grid of 10 x 5, 8 mm apart.

- `t6-dense`: speed 10. The intake takes about 25 s (16056 bytes at 640 bytes per second), the
  model cut about 6.3 s. If the intake starves the knife, you hear stutter or pauses between
  circles, most of all late in the job.
- `t6-dense-s3`: the same at speed 3. The model cut takes about 21 s, close to the intake time, so
  less or no stutter.
- `print` shows the byte count, the intake time and the model cut time of each job. The model does
  not count the moves between circles.

```sh
cargo run -p flatcraft-device --example cameo_bench -- send t6-dense
cargo run -p flatcraft-device --example cameo_bench -- send t6-dense-s3
```

| Job | Total time (tool) | Stutter or pauses | When in the job | Notes |
|---|---|---|---|---|
| `t6-dense` | | | | |
| `t6-dense-s3` | | | | |

## T7: intake per write (left out)

T7 would send a 63 KB job once with 256-byte writes and once with 4096-byte writes. The tool
cannot do it without a change to the library. The Cameo12 driver always cuts the job into writes
of at most `CAMEO12_MAX` = 256 bytes (`GpglDriver::new` in
`crates/flatcraft-device/src/driver/gpgl.rs` takes `CAMEO12_MAX.min(cfg.max_write)`), whatever
the link allows. The brief says not to change the library's pacing, so T7 has no job.
`--write-size` is refused with this reason.

## T8: force between paths (sheet 1, blade on paper)

Blade, `FC18`, paper, speed 5.

- `t8`: `FX5` line from (20, 150) to (120, 150), then `FX20` line at y 160.
- `t8-ctrl`: the order turned round, `FX20` line at y 170, then `FX5` line at y 180.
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
