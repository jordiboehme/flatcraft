# Corner speed: what CNC and 3D printer planners do, and what a cutter host can do (research)

Research notes for issue #66 "Corner speed planning: slow the knife down at sharp corners". This is a
research input, not a clean-room spec. Nothing here was checked on a real cutter by us. Written
2026-12-19.

Scope: how motion planners in Grbl, Marlin, Klipper and LinuxCNC set the speed at corners and on
curves; why many short segments make planners slow down or stutter; what drag knife and tangential
knife cutters do at corners; host-side prior art (TraceDraw's TraceCut, Inkcut); and a proposal for
FlatCraft. FlatCraft cannot shape acceleration on a cutter. It can only send a new cutting speed
between path commands (HPGL `VS`, maybe GPGL `!`). So the question is which part of a planner a host
can do as speed zones.

Out of scope here: whether a given cutter obeys a speed command in the middle of a job. That needs a
test on a real machine (section 12).

## 0. How to read this document

### Confidence marks

- `[M]`: several independent sources agree.
- `[1]`: one source only.
- `[I]`: our inference from the sources, or our own arithmetic. Not stated by any of them.
- `[C]`: confirmed by our own capture or test cut. Only facts copied from `docs/protocol/gpgl.md`
  carry it here.

### Clean-room note

Jordi ruled on 2026-12-14 that research may read other projects' source code to write facts into
`docs/protocol/` with their source, never code (`AGENTS.md`). This pass read Grbl, Marlin, Klipper,
LinuxCNC, TraceDraw and Inkcut for facts and formulas only. Formulas below are written in our own
notation. No code was copied or translated.

### Source keys

| Key | Source |
|---|---|
| GR | Grbl, gnea/grbl commit `bfb67f0c` (2021-01-23): `grbl/planner.c`, `grbl/planner.h`, `grbl/config.h`, `grbl/defaults.h`, `doc/markdown/settings.md`, `doc/markdown/interface.md`. https://github.com/gnea/grbl |
| SJ | Sonny Jeon, "Improving Grbl: Cornering Algorithm", 2011-09-24. https://onehossshay.wordpress.com/2011/09/24/improving_grbl_cornering_algorithm/ |
| MA | Marlin, MarlinFirmware/Marlin branch `bugfix-2.1.x` commit `c34c97f6` (2026-12-19): `Marlin/src/module/planner.cpp`, `Marlin/Configuration.h`, `Marlin/Configuration_adv.h`. https://github.com/MarlinFirmware/Marlin |
| MA-JD | Marlin docs, "Junction Deviation". https://marlinfw.org/docs/features/junction_deviation.html |
| KY | Kynetic CNC, "Computing Junction Deviation for Marlin Firmware", 2018-10-11. https://blog.kyneticcnc.com/2018/10/computing-junction-deviation-for-marlin.html |
| KL | Klipper, Klipper3d/klipper commit `9ef7a5b0` (2026-12-11): `docs/Kinematics.md`, `docs/Config_Reference.md`, `klippy/toolhead.py`. https://github.com/Klipper3d/klipper |
| LC-G | LinuxCNC G-code reference, section "G64 Path Blending". https://linuxcnc.org/docs/html/gcode/g-code.html |
| LC-U | LinuxCNC user concepts, section 1 "Trajectory Control". https://linuxcnc.org/docs/html/user/user-concepts.html |
| LC-I | LinuxCNC INI configuration, `[TRAJ]` section (`ARC_BLEND_*`). https://linuxcnc.org/docs/html/config/ini-config.html |
| LC-S | LinuxCNC source, LinuxCNC/linuxcnc commit `19dafec5` (2026-12-14): `src/emc/tp/blendmath.c`, `blendmath.h`, `tp_types.h`, `tc.c`. https://github.com/LinuxCNC/linuxcnc |
| TD | TraceDraw, tracedraw/tracedraw commit `f286625` (2026-12-19), Apache-2.0: `crates/tracecut/src/cut/hpgl.rs`, `crates/tracecut/src/cut/mod.rs`, `docs/behavior/tracecut.md`, `apps/tracedraw/lang/en.toml`. https://github.com/tracedraw/tracedraw |
| TD#5236 | TraceDraw issue 5236 "I hope TraceCut can adopt features from VinylMaster spooler" (a user's feature request). https://github.com/tracedraw/tracedraw/issues/5236 |
| IC | Inkcut, inkcut/inkcut commit `f61c948` (2026-12-09): `inkcut/device/plugin.py`. https://github.com/inkcut/inkcut |
| HP75 | HP 7475A Interfacing and Programming Manual, "The Velocity Select Instruction, VS", p. 3-3. https://archive.org/stream/HP7475AInterfacingandProgrammingManual/HP7475AInterfacingandProgrammingManual_djvu.txt |
| HP2 | HP-GL/2 and HP RTL Reference Guide: "VS, Velocity Select" (PDF pages 632-633), "The Picture Header State" (PDF page 172), "QL, Quality Level". https://ftp.icm.edu.pl/packages/lprng/RESOURCES/HP/HPLanguages.pdf |
| GT-CE7 | Graphtec CE7000 User's Manual CE7000-UM-152: p. 2-43 (weedability, speed and acceleration), p. 2-51 "Setting the acceleration", section 7.1 (tangential mode), 7.2 (STEP PASS), 7.3 (offset angle). https://mygraphtec.jp/site_download/manual/CE7000-UM-152-ENG.pdf |
| SUM-S2 | Summa S Class 2 User's Manual: p. 2-13 "How to set the cutting speed", section 4.3.1.8 "Advanced cutting" (p. 4-8, 4-9). https://download.airmark.com/user-manuals/scl2_en.pdf |
| ROL-GS2 | Roland GS2-24 User's Manual: p. 19 menu list ("QUALITY"), p. 43 test-cut check table, p. 85 "Smoothly Cutting Arcs and Other Curves (Smoothing)", troubleshooting p. 123-125. https://downloadcenter.rolanddg.com/contents/manuals/GS2-24_USE_EN.pdf |
| MIM-FX | Mimaki CG-FX series Operation Manual D200805: p. 3.45 "CUT MODE", p. 3.46 "SHEET SET", p. 3.61 "PRIORITY", p. 3.64 "ADJ-PRS OFS". https://mimaki.com/archives/034/201301/CGFX_Operation_D200805_V2.0.pdf |
| FC-GPGL | FlatCraft `docs/protocol/gpgl.md` (Cameo 2 bench facts, marked `[C]` there) |
| FC-GT | FlatCraft `docs/protocol/research/graphtec-gpgl.md` |
| FC-HPGL | FlatCraft `docs/protocol/research/hpgl.md` |
| FC-SRC | FlatCraft source in this branch: `crates/flatcraft-path/src/knife.rs` (`ARC_STEP_DEG`), `crates/flatcraft-path/src/strategy.rs` (pivot threshold) |

## 1. Summary

1. Grbl, Marlin and Klipper all use the same corner rule, "junction deviation". It puts a virtual
   circle into the corner that touches both segments and allows the speed `v = sqrt(a * R)` of that
   circle. The planner still drives the sharp corner. The arc only sets the speed. [M] SJ, GR, MA,
   KL.
2. Klipper's `square_corner_velocity` is the same rule with one input changed: the user gives the
   speed of a 90 degree corner and Klipper derives the deviation from it. With that input the
   acceleration drops out of the corner formula. Only the 90 degree speed and the angle remain.
   [M] KL; the cancellation is our algebra [I].
3. An angle-only rule fails on curves made of many short segments. Marlin (`JD_HANDLE_SMALL_SEGMENTS`),
   Klipper (the virtual circle may reach only to the middle of a move) and LinuxCNC (blend arcs, the
   naive CAM detector) all fall back to the real curvature of the chain. [M] MA, KL, LC-G, LC-S.
4. Short segments slow planners down for four different reasons: link or parse rate (segments per
   second), look-ahead depth, a minimum time per block and exact stops. A lower set speed helps
   against the first three. It does not help against exact stops. [M] GR, MA, LC-I; the split is
   ours [I].
5. For the Cameo 2 our own bench fact (intake about 640 bytes per second) predicts that dense curves
   starve the cutter above about `63 * L` mm/s, where `L` is the segment length in mm. That is about
   18 mm/s on a 1 mm radius curve at 0.01 mm tolerance. Here Jordi's hypothesis holds: slowing down
   keeps the data coming in time. [I] from FC-GPGL.
6. Commercial cutters handle corners and short segments in firmware with fixed panel modes (Graphtec
   tangential mode, STEP PASS, offset angle; Mimaki CUT MODE; Roland SMOOTHING and QUALITY; Summa
   TurboCut). None of the manuals we read has a panel setting named "corner speed". [M] GT-CE7,
   MIM-FX, ROL-GS2, SUM-S2.
7. TraceCut already does host-side speed zones with HPGL: a lower `VS` before each compensated corner
   arc and the normal `VS` after it. The corner speed is one fixed number, it does not depend on the
   angle. [1] TD.

## 2. Notation and the angle convention

Two angle conventions are in use. Mixing them makes every formula wrong, so this document fixes them
here.

| Symbol | Meaning | Straight line | 90 degree corner | Full reversal |
|---|---|---|---|---|
| `theta` | Inner angle between the two segments at the junction. Grbl, Marlin, Klipper and the Marlin docs use this. | 180 deg | 90 deg | 0 deg |
| `phi` | Turn angle (how far the direction changes). FlatCraft's pivot threshold and this proposal use this. | 0 deg | 90 deg | 180 deg |

`theta = 180 deg - phi`, so `sin(theta/2) = cos(phi/2)`.

Other symbols: `a` acceleration (mm/s²), `delta` junction deviation (mm), `R` radius (mm), `v` speed
(mm/s), `L` segment length (mm), `tol` flatten tolerance (mm), `d` blade offset (mm), `1 G =
9806.65 mm/s²`.

## 3. Junction deviation (Grbl and Marlin)

### 3.1 The formula and its derivation

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Idea | At a junction, place a circle of radius `R` that is tangent to both segments. Moving on that circle at constant speed needs only centripetal acceleration, so the largest junction speed is `v_j = sqrt(a * R)`. | [M] | SJ; GR `planner.c`:407-415; MA-JD "How it works" |
| Deviation | `delta` is the distance from the sharp corner to the nearest point of that circle. The user sets `delta`, which sets `R` indirectly. | [M] | SJ; GR `planner.c`:407-415; MA `Configuration.h`:1480 |
| Geometry | `sin(theta/2) = R / (R + delta)`, so `R = delta * sin(theta/2) / (1 - sin(theta/2))`. | [M] | SJ; same expression in GR `planner.c`:440-447, MA `planner.cpp`:2566-2568, KL `toolhead.py`:82-87 |
| Junction speed | `v_j² = a * delta * sin(theta/2) / (1 - sin(theta/2))`. In turn angle form: `v_j² = a * delta * cos(phi/2) / (1 - cos(phi/2))`. | [M] | GR `planner.c`:444-447; MA `planner.cpp`:2568; MA-JD |
| No trig | `sin(theta/2)` comes from the dot product of the two unit vectors by the half angle identity `sin(theta/2) = sqrt((1 - cos(theta)) / 2)`, with no `acos` or `sin` call. | [M] | SJ; GR `planner.c`:432-446; MA `planner.cpp`:2541-2566 |
| Caps | The junction speed is also capped by the nominal speed of both neighbouring blocks: `v_j <= min(v_prev, v_next)`. | [M] | SJ; GR `planner.c`:272-280; MA `planner.cpp`:2666 |
| Ends | Straight on (`theta` = 180 deg): no limit. Full reversal (`theta` = 0 deg): the minimum junction speed. | [M] | GR `planner.c`:436-443; MA `planner.cpp`:2547-2549, MA-JD |
| The path is not rounded | The machine still drives through the sharp corner. The arc is virtual and only sets the speed. "The nozzle doesn't actually follow the arc." | [M] | SJ; GR `planner.c`:420-424; MA-JD |
| Acceleration used | Grbl: the axis acceleration limit in the direction of the junction vector (the difference of the two unit vectors). Marlin: the acceleration of the move (print or travel), capped by the per-axis limits in the corner direction. | [M] | GR `planner.c`:445; MA `planner.cpp`:2552-2557, MA-JD "Which acceleration is used?" |

### 3.2 Defaults and units

| Item | Grbl | Marlin | Conf. | Source |
|---|---|---|---|---|
| Setting | `$11`, mm | `M205 J`, mm (0.01 to 0.3 by G-code) | [M] | GR `settings.md`:153-157; MA-JD "Related settings" |
| Default deviation | 0.01 mm | 0.013 mm | [1] each | GR `defaults.h`:51; MA `Configuration.h`:1480 |
| Default acceleration | 10 mm/s² (generic defaults, set as mm/min²) | 3000 mm/s² | [1] each | GR `defaults.h`:38-40; MA `Configuration.h`:1439 |
| 90 degree speed at defaults | `sqrt(10 * 0.01 / 0.414)` = 0.49 mm/s [I] | about 10 mm/s ("matches the old default jerk of 10 mm/s") | Grbl [I]; Marlin [1] | MA-JD "Default" |
| Minimum junction speed | 0 mm/min | `minimum_planner_speed` | [1] | GR `config.h`:385; MA `planner.cpp`:2549 |
| Default method | always | JD since 2.0, unless `CLASSIC_JERK` is on | [1] | MA-JD |

### 3.3 Marlin's small segment rule

| Fact | Value | Conf. | Source |
|---|---|---|---|
| When | A move shorter than 1 mm with an inner angle above 135 deg (turn below 45 deg). | [M] | MA `Configuration.h`:1481-1482; MA `planner.cpp`:2573; MA-JD |
| Rule | The planner treats the chain as an arc. It estimates the turn angle `phi` and caps `v² <= a * L / phi`. Since an arc of length `L` that turns by `phi` has radius `L / phi`, this is `v² <= a * R` with the real curvature. | [1] for the code, [I] for the reading as `a * R` | MA `planner.cpp`:2570-2658 |
| Why | "estimates the real curvature of arcs made of short segments ... This keeps speed up on curves without loosening sharp corners." | [1] | MA-JD |
| Symptom without it | "Stuttering or slow motion on curves, circles, or detailed models: JD too low for many short segments." | [1] | MA-JD troubleshooting table |

## 4. Classic jerk and why junction deviation replaced it

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Definition | "Jerk" in Marlin and old Grbl is not the derivative of acceleration. It is the largest speed change per axis that may happen at once at a junction, without a ramp. | [M] | MA `Configuration.h`:1443-1450; KY |
| Rule | Per axis: the speed difference between the end of one move and the start of the next must stay below the jerk limit of that axis. If not, the junction speed is scaled down until every axis fits. | [1] | MA `planner.cpp`:2709-2739 |
| Defaults | X and Y 10 mm/s, Z 0.3 mm/s, E 5 mm/s. | [1] | MA `Configuration.h`:1452-1456 |
| Old Grbl | Simen's method limited the norm of the velocity change at the junction to a fixed `v_limit`. Sonny Jeon calls it "a linear fit to a nonlinear acceleration problem" that led to "choppy and slow movements through tight curves". | [1] | SJ |
| Weakness | Classic jerk "applied the same fixed speed change to every corner, regardless of angle". JD scales the slowdown with the angle and with the acceleration. | [M] | MA-JD; SJ |
| Conversion | For a 90 degree corner the junction speed equals the jerk value. With `delta = (sqrt(2) - 1) * R` and `R = v² / a`: `delta = 0.414 * jerk² / a`. | [M] | KY; MA-JD "Converting from Classic Jerk" |
| Machines that still use jerk | Delta, SCARA, polar and similar kinematics must use `CLASSIC_JERK`. | [1] | MA-JD |

## 5. Klipper: square corner velocity

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Setting | `square_corner_velocity`: "The maximum velocity (in mm/s) that the toolhead may travel a 90 degree corner at." Larger angles go faster, smaller ones slower. 0 means a full stop at every corner. Default 5 mm/s. | [1] | KL `Config_Reference.md`:117-128 |
| Same algorithm | Junction speeds use "approximated centripetal acceleration", the Grbl method, but configured by the speed of a 90 degree corner. | [1] | KL `Kinematics.md`:86-92 |
| Derived deviation | `delta = scv² * (sqrt(2) - 1) / a_max`. | [1] | KL `toolhead.py`:534-537 |
| Junction speed | `v² = a * delta * sin(theta/2) / (1 - sin(theta/2))`, as in Grbl, for both the previous and the next move. | [1] | KL `toolhead.py`:82-95 |
| Mid-move rule | "Approximated circle must contact moves no further than mid-move": `v² <= 0.5 * L * a * tan(theta/2)` for both moves. This limits the virtual circle on short moves, so a chain of short moves is planned close to its real curvature. | [1] for the rule, [I] for the reading | KL `toolhead.py`:89-95 |
| Acceleration cancels | Put the derived `delta` into the junction formula: `v² = scv² * (sqrt(2) - 1) * cos(phi/2) / (1 - cos(phi/2))`. The acceleration is gone. Only the 90 degree speed and the angle remain. | [I] | our algebra from KL `toolhead.py`:86-87, 534-536 |
| Minimum cruise ratio | For short zigzag moves Klipper lowers the top speed so that a part of every move runs at cruise speed. It uses a virtual "acceleration to deceleration" rate `a * (1 - minimum_cruise_ratio)`. Default ratio 0.5: a lone 1.5 mm move cruises at least 0.75 mm. It does not change the acceleration inside the move. | [1] | KL `Kinematics.md`:99-134; KL `Config_Reference.md`:101-116; KL `toolhead.py`:537 |

## 6. Look-ahead planners and what short segments do to them

### 6.1 Backward and forward pass

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Profile per block | Each block has an entry speed, a nominal (cruise) speed and an exit speed that is the next block's entry speed. With constant acceleration this is a trapezoid (or a triangle if the block is too short to reach cruise). | [M] | GR `planner.c`:60-66; KL `Kinematics.md`:94-97 |
| Key formula | `v_end² = v_start² + 2 * a * s` over a distance `s`. | [M] | KL `Kinematics.md`:94-97; GR `planner.c`:70-80 |
| Backward pass | From the newest block back: no junction speed above its maximum (the JD value and the nominal speeds); no entry speed above what the block can brake from to its exit speed over its length. | [1] | GR `planner.c`:70-77 |
| Newest block | "The last (or newest appended) block is planned from a complete stop (an exit speed of zero)." The machine must always be able to stop at the end of what it knows. | [M] | GR `planner.c`:76-77; LC-U 1.3 ("The machine will never move at such a speed that it cannot come to an exact stop at the end of the current movement") |
| Forward pass | From the oldest block forward: lower each exit speed that the block cannot reach by accelerating from its entry speed. | [1] | GR `planner.c`:78-80 |
| S-curve | Marlin's optional `S_CURVE_ACCELERATION` fits a Bezier curve to the speed change of each move. "It works together with JD and doesn't change the JD value you need." LinuxCNC's S-curve planner (planner type 1) limits jerk; for circular motion it uses `j = v³ / R²`, so `R_min = v^(3/2) / sqrt(j_max)`. | [1] each | MA `Configuration.h`:1484-1497, MA-JD; LC-S `blendmath.c`:1107-1145 |

### 6.2 Why many tiny segments slow a planner down

There are four separate limits. They have different fixes.

| Limit | What happens | Formula | Does a lower set speed help? | Conf. | Source |
|---|---|---|---|---|---|
| A. Link and parse rate | The controller can take in or parse only `P` segments per second. If the path needs more, the buffer runs empty and the machine stops and waits ("start-stop motion"). | needs `v <= P * L` | Yes. Time per segment grows as `L / v`. | [M] | GR `interface.md`:31-33; LC-I (`min_length ~= v_req * t_c`) |
| B. Look-ahead depth | The planner must be able to stop within the segments it holds. With `N` blocks of length `L` in the buffer. | `v <= sqrt(2 * a * N * L)` | Yes. The stopping distance falls with `v²`. | [M] for the rule, [I] for the formula | GR `planner.c`:76-77, `interface.md`:33 ("performance through these types of motions will never be full-speed"); LC-I `ARC_BLEND_OPTIMIZATION_DEPTH` |
| C. Minimum time per block | Each block must last at least one servo cycle or a minimum segment time. | `v <= L / t_min` | Yes. | [M] | LC-S `tp_types.h`:24-26 (`TP_MIN_SEGMENT_CYCLES` 1.02); LC-I; MA `Configuration_adv.h`:1399 (20 ms) |
| D. Exact stop at every vertex | Firmware without look-ahead (or in exact stop mode) brakes to zero at every segment end. Each short segment becomes a triangle profile. | peak `min(v, sqrt(a * L))` | No. The stops stay. They only get gentler. Joining segments is the only fix. | [M] for exact stop, [I] for cutters | LC-U 1.3 (G61.1); LC-U 1.4 ("critical distance d = F² / A") |

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Buffer sizes | Grbl: 16 blocks (15 with line numbers), serial receive buffer 128 bytes. Marlin: 16 blocks (8 with SD direct stepping), command buffer 4 lines. LinuxCNC: queue 32, look-ahead depth 50 by default. | [M] | GR `planner.h`:25-32, `interface.md`:31; MA `Configuration_adv.h`:2846-2858; LC-S `tp_types.h`:23; LC-I |
| Marlin SLOWDOWN | When the buffer holds between 2 and half its size, and a block would take less than the minimum segment time (20 ms), Marlin stretches that block's time by `2 * (t_min - t) / queued`. "Slow down when the buffer starts to empty, rather than wait at the corner for a buffer refill." | [1] | MA `planner.cpp`:2205-2228; MA `Configuration_adv.h`:1398-1406 |
| Grbl streaming | With send-and-wait streaming, "a g-code program containing lots of sequential, very short, line segments with high feed rates" can "empty and starve the look-ahead planner buffer", which "could lead to start-stop motion". | [1] | GR `interface.md`:33 |
| LinuxCNC rule of thumb | `min_length ~= v_req * t_c`: segments shorter than this slow the path down. Fix: a naive CAM tolerance of about half that length, which merges them. | [1] | LC-I `ARC_BLEND_OPTIMIZATION_DEPTH` |
| LinuxCNC depth | `n = v_max / (2 * a_max * t_c)` blocks are needed to reach full speed on the fastest axis. | [1] | LC-I |
| Short blocks and jerk | A short segment that has to accelerate and brake at once gives "a spike of acceleration, then a spike of deceleration ... for very little performance gain". LinuxCNC uses constant acceleration on segments shorter than `1 / ARC_BLEND_RAMP_FREQ`. | [1] | LC-I `ARC_BLEND_RAMP_FREQ` |
| Hard limit | "No amount of tweaking will speed up a tool path with lots of small, tight corners, since you're limited by cornering acceleration." | [1] | LC-I |

## 7. LinuxCNC: blending with a tolerance

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Modes | `G61` exact path, `G61.1` exact stop at every segment end, `G64` blend without tolerance (keep the best speed), `G64 P- Q-` blend with tolerance. | [M] | LC-G; LC-U 1.3 |
| `G64 P` | The real path stays within `P` of the programmed path. "The velocity will be reduced if needed to maintain the path." The tolerance can change in the middle of a program. | [M] | LC-G; LC-U 1.3 |
| Naive CAM detector (`Q`) | Successive `G1` XYZ moves at the same feed that are less than `Q` from collinear are merged into one line for blending. Arcs in the XY plane whose deviation from a line is below the tolerance are split into two lines and merged the same way. Without `Q` it uses `P`; `Q0` turns it off. | [M] | LC-G; LC-U 1.3 |
| Blend arc radius | From a tolerance `T` and half the inner angle `theta_h = theta / 2`: `h = T / (1 - sin(theta_h))`, `d_tol = cos(theta_h) * h`, `R = tan(theta_h) * min(d_tol, L1, L2)`. Without the length cap this is `R = T * sin(theta/2) / (1 - sin(theta/2))`, the same circle as Grbl's junction deviation. | [1] for the code, [I] for the match | LC-S `blendmath.c`:1088-1102 |
| Blend speed | `v = sqrt(a_n * R)`, where `a_n` is the normal part of the acceleration budget: `a_n = a_max * sqrt(1 - 0.5²) = 0.866 * a_max` (tangential share 0.5). | [1] | LC-S `blendmath.c`:612, 1104-1113; `blendmath.h`:21-22 |
| Length cap | A blend may consume at most half of each segment. With no tolerance set, LinuxCNC uses `T = 0.25 * L` of the shorter segment. | [1] | LC-S `tc.c`:703-724; `blendmath.c`:751, 839 |
| Tangent check | Two segments count as tangent (no blend needed) if the direction change within one servo cycle `t_c` stays below an acceleration margin: the "kink" acceleration is `v * phi / t_c`, and the allowed angle is `phi_max = 0.25 * a_n * t_c / v`. | [1] | LC-S `blendmath.c`:28-70; `blendmath.h`:23 |
| Short segments in blends | "Since the trajectory planner has to touch each segment at least once ... very tiny segments will slow things down significantly." The planner consumes very short segments into the blend arc (`ARC_BLEND_GAP_CYCLES`). | [1] | LC-I |

## 8. Curves

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Centripetal limit | On an arc of radius `R` at constant speed, the lateral acceleration is `v² / R`, so `v <= sqrt(a_n * R)`. | [M] | SJ; LC-S `blendmath.c`:1110; KY |
| Arcs in Grbl | `G2`/`G3` are split into short lines whose chord error stays below `$12` arc tolerance (default 0.002 mm). "Lower values give higher precision but may lead to performance issues by overloading Grbl with too many tiny lines." | [M] | GR `settings.md`:159-163; GR `defaults.h`:52 |
| Arcs in Marlin | Arcs are split into segments of 0.1 to 1 mm (`MIN_ARC_SEGMENT_MM`, `MAX_ARC_SEGMENT_MM`), or by an optional `ARC_SEGMENTS_PER_SEC`. | [1] | MA `Configuration_adv.h`:2743-2748 |
| Chord length | A chord whose sagitta is `tol` on a circle of radius `r`: `L = 2 * sqrt(2 * r * tol - tol²)`. | [M] | GR `settings.md`:163 (definition); geometry |
| Turn per vertex | A polyline of such chords turns by about `phi = L / r ≈ 2 * sqrt(2 * tol / r)` at each vertex: 16 deg at r = 1 mm, 23 deg at r = 0.5 mm (tol 0.01 mm). | [I] | geometry |
| JD on a polyline | For small `phi`, `cos(phi/2) ≈ 1 - phi²/8`, so `v_j² ≈ 8 * a * delta / phi²`. With `phi ≈ sqrt(8 * tol / r)`: `v_j ≈ sqrt(a * r) * sqrt(delta / tol)`. A flatten tolerance larger than the junction deviation makes the polyline slower than the true arc. A finer tolerance makes it faster, but with more segments per second. | [I] | our algebra from SJ and the chord formula |

Numbers for FlatCraft's default flatten tolerance of 0.01 mm [I]:

| Radius r (mm) | Chord L (mm) | Turn per vertex | Segments/s at 10 mm/s | at 50 mm/s | at 100 mm/s |
|---|---|---|---|---|---|
| 0.25 | 0.140 | 32 deg | 71 | 357 | 714 |
| 0.5 | 0.199 | 23 deg | 50 | 251 | 503 |
| 1 | 0.282 | 16 deg | 35 | 177 | 354 |
| 2 | 0.399 | 11 deg | 25 | 125 | 250 |
| 5 | 0.632 | 7 deg | 16 | 79 | 158 |
| 10 | 0.894 | 5 deg | 11 | 56 | 112 |
| 50 | 2.000 | 2 deg | 5 | 25 | 50 |

## 9. Drag knife and tangential knife

### 9.1 What happens at a corner

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Swivel | The blade tip trails the rotation axis by the cutter offset. "The blade will automatically turn and face the cutting direction when the tool carriage moves, because the blade is forced to move from the rotation center, and the blade tip gets resistance by the media." | [1] | GT-CE7 7.1 |
| Thick media | In media of 0.3 mm or more the blade is hard to rotate. "Especially for the corners where two straight lines meet, cutting becomes very hard because it cannot rotate smoothly." Graphtec's tangential mode lifts the blade at the corner, turns it and lowers it again, with overcut. | [1] | GT-CE7 7.1 |
| Offset angle | The CE7000 "controls the angle of the cutter blade tip if the change in the angles of the corner is large", above a reference angle. A larger reference angle is faster but gives less control. | [1] | GT-CE7 7.3 |
| Short lines | "It may not cut the curved line smoothly if there is very short lines in the curve." STEP PASS (0 to 20, times the step size) groups short lines "resulting to stable rotation of the blade". Recommended value 1. | [1] | GT-CE7 7.2 |
| Mimaki corners | With a slant blade "some corner parts under 120-degree angle may remain uncut" because the cutter cuts corners "automatically with lower pressure (approx. 5 g)" so the blade can turn. A panel value raises that pressure (about 4 to 28 g). | [1] | MIM-FX 3.64 |
| FlatCraft corner arc | FlatCraft cuts an arc of radius `d` (default 0.25 mm) around every corner (pivot threshold 0 deg), in steps of at most 10 deg. A 10 deg step is a chord of 0.044 mm, less than one Cameo unit (0.05 mm), so after rounding a 90 deg arc is only a few units long. | [1] code; [I] for the rounding | FC-SRC `knife.rs`:30-34, `strategy.rs`:37-76 |
| Speed on the corner arc | The holder axis moves on a real arc of radius `d`. The centripetal limit is `v = sqrt(a * d)`: 25 mm/s at 0.25 G, 35 mm/s at 0.5 G, 50 mm/s at 1 G (d = 0.25 mm). The blade turns at `omega = v / d`: at 100 mm/s that is 400 rad/s (about 23000 deg/s). | [I] | geometry; G levels from FC-GT (`*` command: `A = a * 0.5 G`) and HP75 (2 g, 0.5 g) |
| Why corners tear | The blade is turned only by the resistance of the material. If the holder turns faster than the material can turn the blade, the blade edge stands sideways to the cut for a moment and pulls the film instead of cutting it. Thin film then lifts or tears, and small shapes get dragged. A lower speed gives the blade more time per degree. | [I] | from GT-CE7 7.1 and the vendor advice in 9.2 |

### 9.2 Vendor advice on speed

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Graphtec | "Set the SPEED and ACCELERATION values as low as possible" to improve weeding. "Finish will become good, but the cut time will increase when the settings for the speed and acceleration is set smaller." | [1] | GT-CE7 p. 2-43 |
| Graphtec acceleration | Panel acceleration 1 to 3 (CE7000-40/60) or 1 to 2 (CE7000-130/160), per tool condition. Speed and acceleration limit each other on some models. | [1] | GT-CE7 p. 2-51, 2-44 |
| Roland | Cut shape distorted, or uncut areas remain: reduce the cutting speed. | [1] | ROL-GS2 p. 43 (test-cut check table) |
| Mimaki | CUT MODE QUALITY "for characters of 10 mm or less", patterns "that have many sharp curves" and "minute cutting". But if the host data "is excessively minute", QUALITY can give rugged edges, and HIGHspd gives a smoother finish. | [1] | MIM-FX 3.45 |
| Mimaki heavy sheets | SHEET SET HEAVY caps the speed at 20 cm/s and halves the acceleration. | [1] | MIM-FX 3.46 |
| Summa | "Velocity" bundles four parameters: speed and acceleration with the tool down and up. "Long vectors" lowers speed and acceleration only on long vectors so small vectors are not affected. TurboCut speeds up the "drag movement". G-Performance "High quality" or "High speed". | [1] | SUM-S2 p. 2-13, 4-8, 4-9 |
| Roland SMOOTHING | Firmware smooths curves in the cut data. Default ON. "If corner cuts are too round when cutting small text or intricate shapes, set this to OFF." | [1] | ROL-GS2 p. 85 |
| Roland QUALITY | NORMAL by default; HEAVY for thick material. | [1] | ROL-GS2 p. 19, 123 |
| No "corner speed" | None of the manuals read here (Graphtec CE7000, Summa S Class 2, Roland GS2-24, Mimaki CG-FX) has a panel setting named "corner speed". Corner and short-segment behaviour is a fixed firmware mode (tangential mode, offset angle, STEP PASS, CUT MODE, SMOOTHING, QUALITY). | [M] | GT-CE7, SUM-S2, ROL-GS2, MIM-FX |

### 9.3 What the firmware modes tell us

- Several vendors treat short segments specially in firmware, whatever the speed (Graphtec STEP
  PASS, Roland SMOOTHING, Mimaki CUT MODE). Mimaki even says that too fine host data gives rugged
  edges in its slowest quality mode. This supports joining segments on the host, independent of
  speed. [I] from GT-CE7, ROL-GS2, MIM-FX.
- Roland SMOOTHING rounds small corners. So at least one firmware blends corners like `G64` without
  a tolerance. A host speed zone cannot stop that. It can only make the rounding smaller if the
  firmware blends by speed. [I] from ROL-GS2.

## 10. Host-side prior art

| Fact | Value | Conf. | Source |
|---|---|---|---|
| TraceCut corner speed | `corner_velocity`: "the arcs round sharp corners are cut at this speed (`VS`) and the speed goes back up after each of them, so corners stay clean at full speed on the straight runs." Only when a normal speed is set and the corner speed is lower. Unit: the unit of the plotter's speed (cm/s in the docs). Default 0 (off). | [1] | TD `hpgl.rs`:21-27, 93-96, 124, 424-428; `tracecut.md`:180-183 |
| TraceCut zones | The points of each outline are split into runs: corner arc points and the rest. A slow run is wrapped as `VS<corner>;` + `PD...;` + `VS<normal>;`. Only the compensated arc is slow; the straight before the corner is not. | [1] | TD `hpgl.rs`:464-489 |
| TraceCut corner limit | Turns sharper than `corner_limit` (default 15 deg) get the compensation arc (steps of at most 10 deg, offset 0.25 mm). Only these arcs get the corner speed. | [1] | TD `hpgl.rs`:12-15, 33, 115-116 |
| TraceCut smooth curves | `smooth_curves` flattens at 0.02 / 4 = 0.005 mm "so each step turns the knife by a sliver and the motors run on smoothly instead of in short jerks, and only real corners get compensation arcs". Default flatten tolerance 0.02 mm. | [1] | TD `hpgl.rs`:21-24, 35-36, 325-329; `mod.rs`:22 |
| TraceCut chunking | At most 64 points per `PD` command. | [1] | TD `hpgl.rs`:38-39 |
| Origin of the idea | A user's request (TD#5236) says VinylMaster's spooler "automatically slows down the blade pull when turning at sharp corners" and "translates curves into smooth motor movements without breaking them down into jagged segments that cause vibration". This is one user's claim, not a vendor document. | [1] | TD#5236 |
| Inkcut | Sends one `VS` at the start of the job when speed is enabled. No corner speed. It can split paths into steps of `step_size` (default 1 mm) and pace the sending by `step_time = step_size / speed`. | [1] | IC `plugin.py`:290-364, 740-815 |
| SignMaster, FlexiSIGN, VinylMaster | Not researched. Web search gave no usable source in this pass. | - | - |

## 11. Speed commands as a carrier for speed zones

| Fact | Value | Conf. | Source |
|---|---|---|---|
| HP-GL/2 `VS` | "remains in effect until another VS instruction is received or the plotter is initialized". Not in the list of picture-header-only instructions, so it may come in the middle of a picture. Parameter: clamped integer, device-dependent range. | [1] | HP2 p. 632-633, p. 172 |
| HP-GL/2 `QL` | Quality level, "primarily a speed control" on pen plotters. Must be in the picture header, so it cannot change in the middle of a job. | [1] | HP2 p. 172 and QL entry |
| HP 7475A `VS` | `VS` with a parameter sets the speed "for horizontal or vertical pen-down moves" and drops the acceleration from 2 g to 0.5 g. `VS` without a parameter resets to 38.1 cm/s and 2 g. Speed steps of 0.38 cm/s. | [1] | HP75 p. 3-3 |
| GPGL `!` | `!<s>` speed 1-10 on the Cameo 2. Graphtec GP-GL also has `!101`-`!1xx` in cm/s, ignored when CONDITION PRIORITY = MANUAL. | [M] | FC-GPGL section 3; FC-GT `!` row |
| Host speed ignored by default | Roland GX-640 menu "VS COMD" default DISABLE; Mimaki obeys host `VS`, `AS` (acceleration) and `FS` only with PRIORITY = HOST; Graphtec HP-GL `VS` works only with CONDITION PRIORITY = PROGRAM and never above the condition's speed. | [M] | FC-HPGL `VS` rows; MIM-FX 3.61; FC-GT |
| Mimaki `AS` | MGL-IIc has a host acceleration command `AS`. It is the only host-side acceleration control found in this pass. | [1] | MIM-FX 3.61 |
| Speed units | `VS` is cm/s on HP, Roland, Graphtec and Mimaki; mm/s on the Vevor EH-720TS. The Cameo speed step is about 1 cm/s per step by the vendor (FlatCraft's time model uses 10 mm/s per step, provisional). | [M] | FC-HPGL `VS` row; FC-GPGL open question 20 |
| Cameo 2 intake | About 640 bytes per second, at speed 1 and 10 alike. Buffer at least 63 KB. | [C] | FC-GPGL section 1 |

## 12. Jordi's hypothesis: does slowing down fix the stutter?

The hypothesis: at a lower speed each short segment takes longer, so a controller with a small
buffer keeps up with many tiny segments. Slowing down then works against stutter on its own and makes
joining segments less important.

Planner theory (section 6.2) says it depends on why the cutter stutters.

| Regime | Slowing down helps? | Joining segments helps? | Numbers |
|---|---|---|---|
| A. Link or parse rate | Yes, in direct proportion. | Yes, in direct proportion to `L`. | Cameo 2, see below. Serial HPGL at 9600 baud (960 B/s, about 12 bytes per point): about 80 points/s, so `v <= 80 * L`, about 23 mm/s at r = 1 mm. [I] |
| B. Look-ahead depth | Yes, with `v²`. | Yes, with `sqrt(L)`. | With 16 blocks, 0.5 G and r = 1 mm chords: `v <= sqrt(2 * 4903 * 16 * 0.282)` = 210 mm/s. It does not bind at Cameo speeds. With only 4 blocks and 0.25 G: 74 mm/s. [I] |
| C. Minimum time per block | Yes, in direct proportion. | Yes. | Marlin's 20 ms gives `v <= 50 * L`: 14 mm/s at r = 1 mm. Marlin's SLOWDOWN already does this slowdown inside the firmware. [I] from MA |
| D. Exact stop at every vertex | No. The stops stay, only softer. | Yes. The only fix. | At 0.5 G a 0.28 mm segment peaks at `sqrt(a * L)` = 37 mm/s; any set speed above that gives the same stop-and-go at about 18 mm/s average. [I] |

### 12.1 The Cameo 2 in numbers

From our bench fact (intake about 640 B/s, FC-GPGL) and the `D` format (`y,x` pairs of up to four
digits, 16 points per `D`, so about 10 bytes per point) [I]:

- The Cameo 2 takes in about 63 points per second.
- A dense curve needs `v / L` points per second. The cutter can keep up only while `v <= 63 * L`.

| Radius r (mm), tol 0.01 | Chord L (mm) | Highest speed without starving | Cameo step (10 mm/s per step, provisional) |
|---|---|---|---|
| 0.5 | 0.199 | 13 mm/s | 1 |
| 1 | 0.282 | 18 mm/s | 1 |
| 2 | 0.399 | 25 mm/s | 2 |
| 5 | 0.632 | 40 mm/s | 4 |
| 10 | 0.894 | 57 mm/s | 5 |
| 50 | 2.000 | 127 mm/s | none |

Caveats [I]:

- The buffer starts empty and the intake rate is steady from the start (FC-GPGL), so a curve at the
  start of a job has no head start. Long straights before a curve let the buffer build a lead: each
  straight is one point but takes long to cut.
- We do not know whether the 640 B/s is a USB pacing or the parse rate. We do not know either
  whether the Cameo stops at every vertex (regime D). Both need the test cuts in section 14.

### 12.2 Answer

- If the cutter stutters because of regime A, B or C, slowing down helps, and Jordi's hypothesis
  holds. For the Cameo 2, regime A is likely to bind on dense curves above speed 1 to 4 (table
  above). [I]
- If the cutter stops at every vertex (regime D), slowing down does not remove the stutter. Joining
  segments still matters. [I]
- Corner-only speed zones do not slow down dense curves. The hypothesis pays off only if the speed
  rule also covers curvature, or the segment rate (`v <= P * L`). The proposal in section 13 does
  both. [I]
- Joining segments and a coarser tolerance stay useful even when speed solves the stutter: three
  vendors handle short segments in firmware whatever the speed (section 9.3), and fewer points
  shorten the data. [I]

## 13. Proposal for FlatCraft

All of this section is our inference [I]. Every default needs a test cut (section 14).

### 13.1 What a host can do

A firmware planner has three parts: the junction limit, the curve limit and the backward and forward
pass with acceleration. A host that can only send a cutting speed between path commands can do:

1. **The junction and curve limit**: compute a target speed for every point of the path.
2. **A coarse backward and forward pass**: start the slow speed a braking distance before the corner
   and return to full speed after an acceleration distance. This is needed if the cutter has no
   look-ahead across a speed command. If it has look-ahead, the zones cost little extra time.
3. **The segment rate limit**: cap the speed so that the cutter gets its points in time.

It cannot do: acceleration ramps, S-curves, or blending (the cutter drives the exact path we send).

FlatCraft has one advantage over firmware: it flattens the source curves itself. So it knows where the
real corners are (tangent breaks in the source path) and the real radius of every curve, before
flattening. It does not have to guess them from a polyline, as Marlin and Klipper do. For traced
bitmaps (already polylines) it can use Marlin's estimate `R ≈ L / phi` over a few vertices.

### 13.2 Candidate formulas for the target speed

Let `v_set` be the job speed in mm/s. Each formula gives a limit. The target is the minimum of the
limits that apply, never above `v_set` and never below the machine's lowest step.

**F1. Fixed corner speed (TraceCut).** At every corner with turn `phi >= phi_c`:
`v = v_corner`. One parameter. Easy to explain. Treats a 30 deg and a 150 deg corner the same.

**F2. Square corner speed (Klipper form, acceleration cancels).** At every corner with
`phi >= phi_c`:

`v(phi) = v_90 * sqrt((sqrt(2) - 1) * cos(phi/2) / (1 - cos(phi/2)))`

Factor `v / v_90` by turn angle:

| Turn phi | 15 | 30 | 45 | 60 | 90 | 120 | 135 | 150 | 170 | 180 |
|---|---|---|---|---|---|---|---|---|---|---|
| `v / v_90` | 6.93 | 3.43 | 2.24 | 1.64 | 1.00 | 0.64 | 0.51 | 0.38 | 0.20 | 0 |

One parameter, `v_90`, in mm/s. A reversal goes to the floor speed.

**F3. Curve limit.** On a curve of radius `R` (from the source geometry):
`v(R) = sqrt(a_n * R)`. One parameter, the lateral acceleration budget `a_n`. It can be shown to
the person as "the radius that runs at full speed": `R_full = v_set² / a_n`.

**F4. Segment rate limit.** On a run of short segments: `v <= P * L_avg`, where `P` is the cutter's
points per second (63 for the Cameo 2 from the intake fact, a preset value for each cutter).

**F5. Corner arc limit.** FlatCraft's corner arc has the real radius `d`. F3 applied to it gives
`v = sqrt(a_n * d)`. This is angle independent, so it should only be used together with F2's threshold
`phi_c`. For a smooth curve vertex the arc is shorter than one device unit and has no physical
meaning.

Recommended combination: F2 at corners, F3 on curves, F4 everywhere, with F2 and F3 sharing one
budget: `delta = v_90² * (sqrt(2) - 1) / a_n` makes F2 the junction deviation rule for that `a_n`.

### 13.3 Parameters and starting defaults

| Parameter | Start value | Reason | Conf. |
|---|---|---|---|
| `phi_c`, corner threshold | 30 deg | Keep it separate from the pivot threshold (0 deg). At 0.01 mm tolerance a curve vertex turns 16 deg at r = 1 mm and 23 deg at 0.5 mm (section 8). 30 deg stays above flattened curves down to about r = 0.3 mm. Curves are handled by F3. | [I] |
| `v_90`, 90 deg corner speed | 20 mm/s (Cameo step 2) | Below `sqrt(a * d)` for 0.25 G and up (25 mm/s), so the corner arc is not over its centripetal limit. Vendors say slower is cleaner (section 9.2). Quality first. | [I] |
| `a_n`, lateral budget | 0.5 G (4900 mm/s²) | Graphtec's lowest acceleration step is 0.5 G (FC-GT), HP's slow `VS` acceleration is 0.5 g (HP75). With it, `R_full` at 100 mm/s is 2 mm; r = 1 mm runs at 70 mm/s, r = 0.5 mm at 49 mm/s. | [I] |
| `a_t`, braking budget for zones | 0.5 G | Same source. Braking zone `s_b = (v_set² - v_c²) / (2 * a_t)`: from 100 to 20 mm/s, 0.98 mm. Acceleration zone after the corner: the same formula. | [I] |
| `P`, points per second | Cameo 2: 63; HPGL: from the link speed | From FC-GPGL for the Cameo. For serial HPGL: baud / 10 / bytes per point. | [I] |
| Floor | the lowest step of the preset | Never send 0. Klipper's 0 means a full stop; a cutter's lowest step is enough. | [I] |
| Minimum zone gap | `s_b + s_a` | If two zones are closer than that, keep the slow speed between them. Small text is then cut at corner speed all the way, which is what quality needs. | [I] |
| Minimum zone length | 1 mm or one corner arc | Avoid a speed change for a single tiny segment. | [I] |

### 13.4 Mapping to the cutter's speed scale

- Compute everything in mm/s. Map to the preset's unit at the end: Cameo step `floor(v / 10)`
  (provisional 10 mm/s per step), clamped to 1-10; HPGL `VS` in cm/s `floor(v / 10)` or in mm/s
  `floor(v)` by preset. Round down, never up, so a zone is never faster than its target. [I]
- Send a speed command only where the step changes. A smooth curve that maps to one step gets one
  command, not one per vertex. [I]
- Always restore with an explicit `VS<n>` (or `!<n>`), never a bare `VS;`: on the HP 7475A a bare
  `VS;` resets to the default speed and acceleration (HP75). [I] from HP75
- Expect that on HP-type firmware a `VS` with a value can also lower the acceleration (0.5 g on the
  HP 7475A) and leave it there. That makes the rest of the job gentler, not worse. [I] from HP75
- Do no harm if the cutter ignores host speed (Roland VS COMD, Mimaki PRIORITY, Graphtec CONDITION
  PRIORITY, Jinka 1351): the job must stay correct, only without zones. Say this in the setting's
  hover card. [I] from section 11

### 13.5 How many speed changes a job can carry

- Bytes: a speed command is 3 to 6 bytes (`!3` + ETX, `VS20;`), less than one point (about 10
  bytes). Two per zone. A job with 500 corners adds about 5 KB, which at the Cameo's 640 B/s is about
  8 s of intake. If the Cameo is in regime A on that job, this slows it down. Merging close zones
  (13.3) keeps it small. [I]
- Stops: if a cutter stops or flushes its planner at every speed command, every zone edge is a stop.
  A stop at a sharp corner does little harm to quality; a stop on a curve leaves a mark. That is why
  curve zones only change at step boundaries and have a minimum length. Whether the Cameo or a given
  HPGL cutter stops at a speed command is a test question. [I]

### 13.6 Order of work

1. Join nearly collinear segments and keep the flatten tolerance per preset (cheap, helps in every
   regime). [I]
2. F4 segment rate cap (no geometry needed, directly tests Jordi's hypothesis). [I]
3. F2 corners plus braking zones. [I]
4. F3 curves from the source geometry. [I]

## 14. Open questions for test cuts

| # | Question | Test | Settles |
|---|---|---|---|
| 1 | Does the Cameo 2 take `!n` between `D` commands? Does the new speed apply at the next `D`? Does it pause? | A long straight cut as `D` runs with `!10`, `!2`, `!10` between them; time each part and listen. | Whether GPGL zones are possible |
| 2 | The same for `VS` on the Jinka 720 (and other HPGL testers). | Same test with `VS`. | Whether HPGL zones are possible |
| 3 | Does the cutter stop at every vertex? | A 100 mm straight as one segment and as 100 pieces of 1 mm; compare time and sound. | Regime D (section 12) |
| 4 | Does a Cameo speed step also change the acceleration? | Time short moves of 2, 5 and 20 mm at speed 2 and 10. | Braking zone length, `a_t` |
| 5 | Which corner speed cuts clean? | Corner grid of 30, 60, 90, 120 and 150 deg at speeds 1 to 10 on thin vinyl and on cardstock. | `v_90`, `phi_c`, F1 vs F2 |
| 6 | Where does stutter start on curves? | Circles with r = 0.5, 1, 2, 5 and 10 mm at tolerance 0.01 and 0.05 mm, joined and not joined, speeds 1 to 10. Compare with `v = 63 * L`. | `P`, regime A vs D, Jordi's hypothesis |
| 7 | Does a long dense job start to stutter later? | One job with long straights first and dense text after; and the same text alone. | Buffer head start |
| 8 | Does the braking zone make a visible difference? | Corner grid with zones on the arc only (TraceCut style) and with braking zones of 1 and 3 mm. | Need for the host backward pass |
| 9 | What is the smallest radius that cuts clean at full speed? | Spiral or circles at speed 10 on vinyl. | `a_n` |
| 10 | How does FlatCraft's corner arc look after rounding to 0.05 mm units? | Count the points the emitter sends for a 90 deg corner and a 2 mm circle. | Whether F5 matters on the Cameo |

## 15. Gaps

- SignMaster, FlexiSIGN and VinylMaster were not researched. The only statement about VinylMaster is
  one user's claim (TD#5236).
- No published firmware for a Cameo, Jinka or Vevor cutter was found. Whether any of them has
  look-ahead, junction speeds or exact stops is unknown.
- No paper on drag knife swivel lag was read in this pass. The tear mechanism in 9.1 is an inference
  from the Graphtec manual.
- Cutter accelerations are known only for Graphtec (0.5 G steps) and the HP 7475A (2 g, 0.5 g).
