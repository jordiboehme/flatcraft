# Corner speed on real cutters: speed changes in a job and short segments (research)

Research notes for issue #66 (corner speed planning), part B: what real cutters do with a speed
change in the middle of a job, and how their firmware handles many short segments. CNC and 3D
printer planner theory is in a separate note and is not repeated here. Written 2026-12-19.

This is a research input, not a clean-room spec. Nothing here was checked on a real machine by us.
Code of other projects was read for facts only. No code was copied or translated. Facts that
`docs/protocol/gpgl.md`, `research/silhouette-gpgl.md`, `research/graphtec-gpgl.md` and
`research/hpgl.md` already hold are referenced, not repeated.

## 0. How to read this document

### Confidence marks

- `[M]`: several independent sources agree.
- `[1]`: one source only.
- `[I]`: our inference from the sources. No source states it.
- `[C]`: confirmed on Jordi's Cameo 2, as `gpgl.md` marks it. Used only for facts taken from there.

### Source keys

| Key | Source |
|---|---|
| HP75 | HP 7475A Interfacing and Programming Manual (PDF, 270 pages), https://archive.org/details/HP7475AInterfacingandProgrammingManual . Chapter 1 "Instruction sets" (FIFO buffer), page 3-3 and 3-4 (VS). |
| HP2D | HP-GL/2 and HP RTL Reference Guide, draft 2 (PDF, 540 pages), https://people.wou.edu/~soukupm/HPGL2-RTL_ReferenceGuide.pdf , page 322-323 (VS), QL section. Same book as HP2 in `hpgl.md`, other copy. |
| GT-HPGL | Graphtec HP-GL command table for Craft ROBO Pro S, CE5000-60, CE5000-120 (key as in `hpgl.md`) |
| GT-GPGL | Graphtec GP-GL command table for the same three models, inkscape-silhouette `doc/GP-GL.pdf` (commit 308df83) |
| GT-CE6 | Graphtec CE6000 Plus user manual CE60AP-UM-153, https://mygraphtec.jp/site_download/manual/ce6000ap/CE60AP-UM-153.pdf (key as in `hpgl.md`) |
| CE7-UM | Graphtec CE7000 user manual CE7000-UM-152, https://mygraphtec.jp/site_download/manual/CE7000-UM-152-ENG.pdf |
| G-SDK | Graphtec GP-GL command reference transcription in go-wombat/python-graphtec (commit 46952c1), `docs/sdk/command_reference.md` (the G-FC2/SDK source of `graphtec-gpgl.md`) |
| ROL-GX640 | Roland GX-640/500/400/300 user manual `GX-640_USE_EN_R2.pdf`, Roland download center, page 89-90 (list of functions) |
| ROL-GS2 | Roland GS2-24 user manual `GS2-24_USE_EN_R1.pdf`, Roland download center, page 209-211, 289 |
| ROL-CM | Roland CM-500/400/300 user manual, https://signcutpro.com/files/man/roland/CM-500_400_300.pdf , list of functions |
| ROL-1850 | Roland PNC-1850/1200 user manual `PNC-1850+1200_USE_E.pdf`, Roland download center, page 24 and 30 |
| SUM-S1 | Summa S Class user manual, http://www.signcutpro.com/files/man/summa/scl_en.pdf , page 2-10 to 2-12, 4-3 to 4-5, 4-11 |
| SUM-S2 | Summa S Class 2 user manual, https://download.airmark.com/user-manuals/scl2_en.pdf , page 4-13 (tool command) |
| MIM-FX | Mimaki CG-FX operation manual, https://mimaki.com/archives/034/201301/CGFX_Operation_D200805_V2.0.pdf , page 3.45 (CUT MODE), 3.61 (PRIORITY) |
| MIM-AR | Mimaki CG-AR operation manual, https://mimaki.com/archives/034/202406/D203577-13_CG-AR_OperationManual_e.pdf , CUT MODE (page 135) and setup table (corner pressure) |
| GCC-RX | GCC RX II series user manual (2022-02), https://www.gccworld.com/data/file/upload/UserManual/Cutter/RX-II-Creasing_User-Manual_202202.pdf , page 3-8 and 3-9 |
| VEV-EH | Vevor EH-720TS notes from a real device, https://github.com/defynovo-jpg/vevor-eh720ts (commit ead9115), `README.md` lines 22-27, 77 |
| TD | TraceDraw, https://github.com/tracedraw/tracedraw (Apache-2.0, commit f286625), `crates/tracecut/src/cut/hpgl.rs` lines 21-27, 420-492, 590-623 |
| TD#5236 | TraceDraw issue 5236, "I hope TraceCut can adopt features from VinylMaster spooler", https://github.com/tracedraw/tracedraw/issues/5236 |
| IS-DOC | inkscape-silhouette (commit 308df83) `doc/commands.md` (copy of a Cameo 3 capture write-up from inkscape-silhouette issue 72), lines 505-650 |
| IS-BZ | inkscape-silhouette `doc/Graphtec_Bezier_Splines_and_Physical_Observations.md` |
| IS-MULTI | inkscape-silhouette `silhouette_multi.py` lines 202-247 |
| IS-LOGS | inkscape-silhouette `logs/*.pcapng.gz` (11 Cameo 3 captures of Silhouette Studio; we listed their `!`, `FX` and `J` commands) |
| IS#216 | inkscape-silhouette issue 216 "Buffering issue?", https://github.com/fablabnbg/inkscape-silhouette/issues/216 |
| PYS | py_silhouette, https://github.com/mossblaser/py_silhouette (commit d0f27fa), `test/test_sheet.py` lines 96-106, `py_silhouette/device.py` lines 590-606, `docs/source/index.rst` lines 270-276 |
| SS-LINE | Silhouette Secrets, "Let's Explore v4 - Send Tab - Line Option" (Studio 4.3.372), https://silhouette-secrets.com/2020/07/26/lets-explore-v4-send-tab-line-option/ |
| IC#289 | Inkcut issue 289, Redsail RS720C, https://github.com/inkcut/inkcut/issues/289 |
| IC#271 | Inkcut issue 271, KNK Zing, https://github.com/inkcut/inkcut/issues/271 |
| B | FlatCraft bench check on Jordi's Cameo 2 (key as in `gpgl.md`) |
| B2 | FlatCraft corner speed bench on the same Cameo 2, 2026-12-19, with the jobs and results of `docs/protocol/bench/corner-speed-cameo2.md` (key as in `gpgl.md`) |
| GPGL | `docs/protocol/gpgl.md` (FlatCraft's clean-room spec) |
| DRV | `docs/protocol/driving.md` |

## 1. Short answers

| Question | Answer | Conf. |
|---|---|---|
| Do HP-GL cutters take `VS` in the middle of a job? | The HP-GL model says yes: `VS` sits in the buffer like any drawing instruction and is used from that point of the stream on. But most cutters ignore a host `VS` unless a panel setting allows it (section 2.2). No source tells whether a `VS` between two `PD` runs makes the cutter stop. | model [M], per-brand gate [M], stop behaviour unknown |
| Does `FS` work in the middle of a job? | Same gate as `VS` on Roland, Summa and Mimaki. Graphtec takes `FS` even under MANUAL. One real-device source sends `VS` and `FS` twice in one job (Vevor, at a tool change). | [1] per brand |
| Can the Cameo take `!` in the middle of a job? | Yes on the Cameo 2 (firmware 1.60), tested 2026-12-19: a new `!` takes effect between paths and inside a pen-down `D` run, with no stop at the change. It does not come one command early. A Cameo 3 capture of Studio and py_silhouette also put `!` between moves. With `FC18` a `!` inside a run at a corner sent the head to the left edge of the mat and back after each edge; the corners still cut correctly (T5). Each `!` costs a short hesitation, also with no real change (T4). | [C] Cameo 2 (B2), [1] Cameo 3 |
| Does a cutter stop at every segment end? | No source says it in these words. But every large vendor sells a firmware setting that fixes rough cuts from "many short vectors" (Roland, Summa, Graphtec, Mimaki, GCC). That points to cutters that, with the setting off, slow down or stop at each vertex. | features [M], stop at each vertex [I] |
| Can Cameo 2 intake be the bottleneck? | Yes, by the numbers. At 640 bytes per second it gets about 64 `D` points per second. At speed 10 (100 mm/s) and 0.01 mm flatten tolerance every curve with a radius below about 30 mm needs more. | [I] from B |

## 2. HP-GL: `VS` and `FS` in the middle of a job

### 2.1 What the HP-GL references say

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Buffer order | On an RS-232 HP plotter all HP-GL instructions enter the input buffer and run first-in, first-out. Only device control (`ESC .`) runs at once. So a `VS` between two drawing instructions takes effect at that point of the stream, not when it arrives. | [1] | HP75 chapter 1 |
| `VS` lifetime | `VS` stays in effect until the next `VS`, `IN` or `DF`. It is a modal setting, not a per-job setting. | [M] | HP2D page 322, HP75 page 3-4 |
| `VS` applies to pen down only | The `VS` speed is the pen-down speed. Pen-up speed is device-dependent. | [M] | HP2D page 322, HP75 page 3-3, G-SDK (`!`, same rule in GP-GL) |
| `VS` also changes acceleration | On the 7475A a `VS` with a parameter also slows the acceleration from 2 g to 0.5 g. So on HP-style firmware a `VS` can change more than the top speed. | [1] | HP75 page 3-3 |
| Too-slow axis speeds | The 7475A avoids axis speeds between 0.38 and 3.8 cm/s and moves the speed out of that band, mainly on almost horizontal or vertical lines. | [1] | HP75 page 3-4 |
| `QL` | On HP-GL/2 pen plotters `QL` (quality level) lowers the speed below the `VS` maximum. No cutter source uses `QL`. | [1] | HP2D QL section |
| Stop at a `VS` | No HP or cutter reference says whether the head stops at a `VS` between two `PD` runs. | gap | - |
| `FS` | Not in HP-GL/2 for pen plotters, so its timing is brand-defined (see `hpgl.md` section 4). | [M] | `hpgl.md` section 4 |

### 2.2 Host speed gate per brand

A host `VS` only works when the panel lets it through. A sender that slows down at corners does
nothing on a machine with the default setting. This is the practical answer to "does `VS` work":

| Brand | Panel setting that must allow host `VS` / `FS` | Default | Extra limit | Conf. | Source |
|---|---|---|---|---|---|
| Roland GX-300/400/500/640 | `VS COMD` ENABLE; `!FS CMD` ENABLE | both DISABLE | - | [1] | ROL-GX640 page 89-90 |
| Roland CM-300/400/500, PNC-1850/1200 | `VS COMMAND` = EFFECT (CM: `VS-CMND`, `FS-CMND`) | not effect | - | [M] | ROL-CM, ROL-1850 page 30 |
| Summa S Class, S Class 2 | `Tool command` ACCEPT ("pen select, pressure and velocity") | not stated | - | [M] | SUM-S2 page 4-13, `hpgl.md` section 6 |
| Mimaki CG-FX (MGL-IIc) | `PRIORITY` = HOST, per command: `VS`, `ZA`, `AS`, `FS`/`ZF`, `ZO`, `SP` | not stated | - | [1] | MIM-FX page 3.61 |
| Graphtec CE in HP-GL mode | CONDITION PRIORITY = PROGRAM | per machine | `VS` never goes above the panel condition's speed. `FS` works even under MANUAL. | [1] | `graphtec-gpgl.md` section 4 (ADV device notes) |
| Graphtec HP-GL extension | `VSv[,n]` and `FSf[,n]` take a tool condition number `n` (1-8) | - | `VS` 1-40 (Craft ROBO Pro S) or 1-60 (CE5000) | [1] | GT-HPGL |
| Vevor EH-720TS | none known | - | `VS` in mm/s 20-400; `FS` only works when `VS` is in the same setup; "the sent values are written to the panel for that head" | [1] | VEV-EH lines 22-26 |

Notes:

- For corner slow-down the Graphtec limit is no problem: the corner speed is lower than the panel
  speed. [I]
- On the Vevor the host values are written to the panel. If that write goes to flash memory, a `VS`
  at every corner could wear it out. Nothing says it is flash. Testers should check whether the panel
  value changes during a job. [I]

### 2.3 Senders that change `VS` in a job

| Sender | What it sends | Where in the stream | Field result | Conf. | Source |
|---|---|---|---|---|---|
| TraceDraw TraceCut, "corner velocity" (0.59.0) | `VS<corner>` before the arc points of each compensated corner, `VS<full>` after them. The pen stays down: no `PU` between the two `VS`. Only when a speed is sent at all and the corner speed is lower. Up to 64 points per `PD`. | Inside a pen-down run, around each corner | None. Issue 5236 was closed as done with no tester report. The unit tests only count the `VS` strings. | [1] for the code, effect untested | TD lines 21-27, 426-427, 470-492, 590-623; TD#5236 |
| TraceDraw TraceCut, "smooth curves" | Flattens curves 4 times finer (0.005 mm instead of 0.02 mm) "so the motors run on smoothly instead of in short jerks" | - | None | [1] code comment only | TD lines 21-24, 35-36 |
| VinylMaster Vinyl Spooler | A user says it "automatically slows down the blade pull when turning at sharp corners" | unknown | user claim | [1] | TD#5236 |
| Vevor EH-720TS tool | `SP2;VS80;FS300;` crease paths, then `SP1;VS80;FS200;` cut paths, in one job | At a tool change, pen up | Works on the author's machine | [1] | VEV-EH lines 24-26, 77 |
| Inkcut | Uses the speed setting to pace the data it sends (sleeps between commands). A Redsail RS720C user saw buffer overflow and stuck moves at higher speed, and "wave" lines on arcs. | - | user report | [1] | IC#289, `hpgl.md` section 2.2 |

No sender we read tested whether a `VS` inside a `PD` run makes the knife stop. This needs testers
(section 6.2).

## 3. GPGL and the Silhouette: `!` and `FX` in the middle of a job

`gpgl.md` section 3 has `!` and `FX`, and open questions 18 and 22 already ask about force changes in
a job. This section adds what the sources say about speed.

| Fact | Value | Conf. | Source |
|---|---|---|---|
| `!` is buffered | In GP-GL only CLEAR (`:`), INTERFACE CLEAR (`;`) and READ STATUS WORD 1 and 3 are direct commands. All others, `!` included, go through the buffer and run in order. | [1] | G-SDK "Precautions on Programming", `!` entry |
| `!` scope | `!` sets the pen-down speed. Pen-up speed is a panel setting and is not changed by `!`. `!` is ignored when CONDITION PRIORITY = MANUAL (Graphtec CE). | [M] | G-SDK `!` entry, `graphtec-gpgl.md` section 4 |
| Cameo 3 capture, several setting blocks | A Studio capture write-up of a Cameo 3 lists a setting block (`J1`, `FX33,1`, `!5,1`, `FC...`, `FE0,1`, `FF...`, `TF1,1`) with an "Occurrence" column (First, Not First, All), and a tool 2 block (`J2`, `!4,2`, `FX20,2`, ...) "after 6 autoblade initialization sequences". Each block is followed by `M` and `BE` draw data. So Studio repeats `!` and `FX` between groups of paths in one session. The write-up does not say if this was one job. | [1] | IS-DOC lines 505-650 |
| Cameo 3 captures in the repo | All 11 Studio captures in inkscape-silhouette `logs/` hold exactly one `!` and one `FX` each (`J1 !5,1 FX10,1 J0` and similar). None shows a speed change in a job. | [1] | IS-LOGS |
| py_silhouette speed test | Its test sheet sends `!<n>,0` five times, each before a move to a new short line, and flushes the whole job once at the end. The expected result is "Lines should have been drawn at different speeds". The force test does the same with the force. The protocol was worked out on a Portrait. No result is published. | [1] that a sender relies on it | PYS |
| inkscape-silhouette per-colour jobs | "Silhouette Multi Action" starts a separate `sendto_silhouette` run per colour, so each colour is its own job. This is no evidence for a speed change in a job. | [1] | IS-MULTI |
| Silhouette Studio Line mode | Studio 4 lets each line colour have its own material, action, tool, speed and force, and runs the colours in list order. A pause between colours is optional. Whether Studio sends this as one job with a new `!` per colour, or as several jobs, is not documented. | [1] for the feature; stream shape unknown | SS-LINE |
| Cameo 2, `!` between paths | Tested 2026-12-19 on a Cameo 2 with firmware 1.60 (blade at depth 1, force 3, `FC0`, paper). `circle-passes`: one circle of r 60 mm, 8 passes with a `!` before each (1, 10, 3, 8, 5, 10, 1, 10), the passes joined with no lift. The speed changed audibly and visibly at every pass, with no stop. Total 121 s from the first write to the final `0` (model 111.5 s if every change works, 301.6 s if not; the tool asks every 2 s at the end). `t1`: a line at `!1`, then `!10` and a second line: about 20 s and about 2 s. | [C] | B2 |
| Cameo 2, `!` inside a `D` run | `circle-quarters`: the same circle, 2 passes, a `!` at each quarter point between two `D` commands of one pen-down run (10, 2, 10, 2). The speed changed at each quarter, with no stop and no lift. `t3` (`FC0`): a line split in two `D` with `!1` between them cut smoothly, with no stop heard at the change. | [C] | B2 |
| Cameo 2, when a new `!` takes effect | In `t1` line 1 kept speed 1 (about 20 s) although `!10` followed its `D`. So the one-command look-ahead does not apply a new speed early, at least between paths (T2 answered). At a corner with `FC18` see the row on `!` at a corner below. | [C] | B2 |
| Cameo 2, cost of a `!` | `t4`: a 200 mm line as 100 `D` of 2 mm with `!10` before every `D` (the speed never changes) stuttered audibly. The same 100 `D` without `!` (`t4-ctrl-a`), the line as one `D` (`t4-ctrl-b`) and the 100 points 16 per `D` (`t4-ctrl-c`) were smooth. Reading [I]: each `!` costs a short hesitation even when the speed stays the same, while `D` commands and collinear vertices do not stop the head. So a sender sends `!` only when the speed step changes and keeps speed zones few. | [C] for the sound, [I] for the reading | B2 |
| Cameo 2, `!` at a corner with `FC18` | `t5-c` (`FC18`, force 8, vinyl; 20 mm squares at `!10` with `!2` before the 1 mm `D` to each corner and `!10` after it): after each edge the head went to the left edge of the mat and came back to the same spot. The corners still cut correctly, so the trip costs time and wear but not accuracy. `t5-a` (no `!`) and `t5-ref` (plain `!2`) were fine. `t5-b` was not run. Reading [I], to be checked: with firmware compensation on, a `!` in the middle of a run makes the Cameo 2 leave the path and go to the left edge (maybe a new blade setup), while with `FC0` (`circle-quarters`, `t3`) it does not. Follow-up (new layout): `t5-c-fc0`, the same squares with `FC0`, made no trip; the head stayed on the squares (corners rounded, as expected with no compensation). `t5-c-one`, one square with `FC18` and a single `!2` / `!10` pair, sent the head to the left edge two or more times (from memory, not counted on video); the job has two `!`. `t5-a` (`FC18`, no `!`) made no trip. So the trips come from a `!` together with `FC18`; with `FC0` a `!` causes no trip. How many trips one `!` causes, and after which command, is open (`gpgl.md` question 23). | [C] for the trips, [I] for the cause | B2 |
| Cameo 2, short segments at speed 10 | `t6-r2-s10`, `t6-r5-s10` and `t6-r20-s10` (`FC0`, 0.01 mm, segments down to 0.4 mm) cut with no stutter. So the firmware cuts 0.4 mm segments at speed 10 smoothly from its buffer. These jobs are a few hundred bytes and are in the buffer before the cut starts, so they do not test intake starvation (section 5). The follow-up job `t6-dense` (about 16 KB) does. | [C] | B2 |
| Cameo 2, many tiny circles | `t6-dense`: 50 circles of r 2 mm at 0.01 mm, speed 10, 16056 bytes, blade at depth 1 on paper: smooth, no bursts or pauses, 46.9 s from the first write to the final `0`. `t6-dense-s3`, the same at speed 3 (16715 bytes): smooth, maybe a tiny bit smoother, 55.8 s. Model cut 6.3 s and 20.9 s; arrival at 640 bytes per second about 25 s and 26 s. Reading [I]: both took far longer than the arrival, so the knife was not starved. The Cameo 2 itself cut the tiny circles slowly: about 630 mm of cut plus 50 moves in about 45 s, so roughly 14 mm/s or less at speed 10, against about 100 mm/s on the straight lines of `t1`. The speed setting changed the total only a little. So the firmware slows down on tight curves by itself, and the provisional time model (10 mm/s per speed step) is far too fast for dense small curves. Intake starvation was not seen. | [C] for the times and the sound, [I] for the reading | B2 |
| Cameo 2, host compensation and corner speed (T9) | `t9-host-a` (all `!10`), `t9-host-b` (`!2` on the corner arcs only) and `t9-host-ref` (all `!2`): two 20 mm squares each from FlatCraft's own knife stage (host compensation, offset 0.25 mm, an arc at every corner, overcut 0.5 mm), `FC0`, force 8, vinyl. No trip to the left edge. The three rows look alike in the photos: most corners sharp or nearly sharp, some (often the lower right ones) slightly rounded, in every row. No visible gain from the slower arcs or the slower job. At the start corner (top left) of every square a small tail: the closing cut runs past the corner by about the overcut, and a short spur sticks out where the cut began. Reading [I]: with host compensation the corner speed is not what limits corner quality on the Cameo 2. More likely causes: the 0.25 mm offset may not match the blade (rounded corners at every speed), and the start and end of a closed path at a corner (the first heading and the overcut). See section 7, questions 8 and 9. | [C] for "no visible difference at this magnification" and the tail (photos, not committed), [I] for the reading | B2 |
| Cameo 2, `FX` in a job | Not tested yet (T8). | gap | - |
| Look-ahead risk | The Cameo holds back the last command until the next one arrives, because the blade offset needs the next direction (`gpgl.md` section 7). If FlatCraft puts `!` between two `D` commands at a corner, the held `D` sees `!` as the next command, not the next segment. Two things can follow: the FC corner swivel may be lost or wrong, and the new speed may already apply to the held `D`, one command early. Bench result: the new speed does not come early (`t1`), and the corners stay correct, but with `FC18` the head made a trip to the left edge of the mat and back after each edge (`t5-c`, see the row above). | [I] from GPGL section 7; result [C] | GPGL, B2 |
| Graphtec curve features | Graphtec GP-GL has `Y` (curve through points), `BZ` (Bezier) and `FD` (blade rotation control). `FD θ`: below an angle change of θ (0-60 deg) the blade is not turned at a vertex, "so a circle or curve can be cut as a smooth series of short vectors". There is no GP-GL "smoothing" command: `"` is ERROR MASK. | [M] | G-SDK `FD`, `Y`, `BZ`; GT-GPGL; `graphtec-gpgl.md` section 4 |
| `BZ1` on a Silhouette | A Bezier command `BZ1,...,0` cut smoothly on a Cameo Pro MK II (firmware 1.09). The author says drawing curves as many short `D` lines "can overwhelm the serial buffer, leading to stuttering". That stutter claim has no measurement. Cameo 2 support is open (`gpgl.md` question 8). | [1] | IS-BZ |
| FC and many vertices | With firmware compensation, "the rotation and rotational angle of the blade tip are automatically calculated within the ROM", at every vertex whose angle change is above the `FD` (or panel offset angle) limit. A larger reference angle saves time because fewer vertices get blade control. | [M] | G-SDK introduction, GT-CE6 page 6-8, CE7-UM 7.3 |

Note on the issue text: the task brief asked about a Graphtec `"` smoothing command. In GP-GL `"`
is ERROR MASK (`graphtec-gpgl.md` section 4). Graphtec's smoothing is a panel setting (STEP PASS,
offset angle), not a command.

## 4. How cutter firmware handles many short segments

### 4.1 Firmware settings for short vectors

| Brand | Setting | What the manual says | Default | Conf. | Source |
|---|---|---|---|---|---|
| Roland (GX, CM, PNC-1850, GS2-24) | SMOOTHING | "If you want the curves of circles and arcs to be cut smoothly, set this to ON. When on, however, small text or intricate designs may also be cut with rounded corners." | ON | [M] | ROL-GX640 page 90, ROL-CM, ROL-1850 page 24, ROL-GS2 page 211 |
| Roland GS2-24 troubleshooting | "Is SMOOTHING set to OFF? To cut curves cleanly, set SMOOTHING to ON." | - | - | [1] | ROL-GS2 page 289 |
| Roland CM | CUT QUALITY: NORMAL, HI-SPEED, HEAVY ("when small text is to be cut attractively, set this to HEAVY") | NORMAL | - | [1] | ROL-CM |
| Summa S Class | Smoothing: "helps to cut smoother curves when curve data with many short vectors is received" | OFF | - | [1] | SUM-S1 page 4-5 |
| Summa S Class | Concatenation: "increases the speed and quality with which very high-resolution cut data is cut"; set it back to 0 for normal characters | 0 | - | [1] | SUM-S1 page 4-5 |
| Summa S Class | Velocity long vectors: the cutter lowers speed and acceleration on long vectors by itself "so that the speed and accelerations of small vectors are not affected" | automatic | - | [1] | SUM-S1 page 2-12, 4-11 |
| Summa S Class | TurboCut: speeds up the drag (pen up) moves; "significant, especially when cutting small, detailed designs" | ON | - | [1] | SUM-S1 page 4-11 |
| Summa S Class | Velocity is one value that sets four: speed and acceleration with the tool down and up | - | - | [1] | SUM-S1 page 2-10 |
| Graphtec CE6000, CE7000 | STEP PASS 0-20 (times the step size): "It may not cut the curved line smoothly if there are very short lines in the curve." Step pass cuts in units of the set length "for stable rotation of the blade". | per condition | - | [M] | GT-CE6 page 6-7, CE7-UM 7.2 |
| Graphtec CE6000-120AP, CE7000 | OFFSET ANGLE: blade control only above a reference angle change; a larger angle cuts faster | - | - | [M] | GT-CE6 page 6-8, CE7-UM 7.3 |
| Graphtec CE7000 | "Finish will become coarser, but the cut time is decreased when speed and acceleration are set higher" | - | - | [1] | CE7-UM chapter 2 (speed and acceleration) |
| Mimaki CG-FX, CG-AR | CUT MODE: QUALITY for text under 10 mm and many sharp curves; but "a pattern with rugged edges may be finished when the data from the host is excessively minute. Select HIGHspd for a smoother finish." CG-AR: QUALITY limits speed to 20 cm/s. | NORMAL | - | [M] | MIM-FX page 3.45, MIM-AR page 135 |
| Mimaki CG-AR | At corners the firmware lowers the pressure by about 5 g on its own; ADJ-PRS OFS sets this from about -30 g to +30 g | 0 | - | [1] | MIM-AR setup table |
| GCC RX II | C Quality is the acceleration: Draft 4.2 G, Fair 2.8 G, Normal 1.4 G, Fine 0.7 G, Small Letter 0.2 G ("while cutting small letter, set as Small letter") | Normal | Force over 450 g caps speed at 15 cm/s and sets Small Letter | [1] | GCC-RX page 3-8 |
| GCC RX II | Set Smoothing Cut: "To enable smooth-cutting function" | Enable | - | [1] | GCC-RX page 3-9 |
| Graphtec CE6000, CE7000 | TANGENTIAL MODE: for thick media. The blade overcuts at the start, the end and acute corners, then lifts and turns before it goes on (mode 1 and 2, overcut lengths per condition). Initial down-force and OFFSET FORCE belong to it. | OFF | - | [M] | GT-CE6 page 6-2 to 6-6, 6-14; CE7-UM 7.1, 7.7 |
| GCC RX II | Set Tangential Mode: "for thicker media types and small letter cuts"; off by itself when the offset is 0.000 mm | - | - | [1] | GCC-RX page 3-9 |

The vendors' own fix for a hard corner is lift and turn or an overcut, not a slow-down. FlatCraft
already has both kinds of tool: host pivot arcs at corners and the `FE` lift setting. [I] from the
rows above

### 4.2 What this tells us

- Every big vendor ships a setting for "many short vectors". So a cutter without such a setting, or
  with it off, very likely treats each vector on its own: it slows down, and maybe stops, at each
  vertex. No source says this in plain words. [I] from 4.1 ([M] that the settings exist)
- The firmware fix has a cost: Roland says smoothing rounds the corners of small text. Mimaki says
  QUALITY mode gives rough edges on very fine data and HIGHspd gives smoother ones. So a cutter that
  blends short segments also blends real corners. That is the opposite of what corner speed planning
  wants. [M] (Roland, Mimaki)
- Pro cutters already shape speed inside the firmware: Summa lowers speed on long vectors on its
  own, GCC and Graphtec let the user lower the acceleration for small letters, Mimaki lowers the
  pressure at corners. Host corner slow-down copies this for machines that do not do it. [M]
- Two sources tie stutter to data, not mechanics: the inkscape-silhouette Bezier note (stutter from
  many tiny `D` lines, no measurement) and TraceCut (finer flattening "so the motors run on smoothly
  instead of in short jerks", no measurement). They disagree: one says fewer points, the other
  says more points. Neither is tested. [1] each

### 4.3 Stutter reports

| Report | Machine | Cause found | Conf. | Source |
|---|---|---|---|---|
| Long pauses at the same points of a circle job | Cameo 4 Pro | Host-made: inkscape-silhouette sends 1 KB, then waits for status ready. The plotter answers busy while it cuts, so no data goes until the buffer runs empty. The knife stops at the end of each 1 KB. | [1] | IS#216 (already in `gpgl.md` section 1 as write size) |
| Machine stuck and "wave" arcs at higher speed | Redsail RS720C with Inkcut | Buffer overflow according to the user; slower speed worked | [1] | IC#289 |
| Jerky moves near the end of large jobs | KNK Zing with Inkcut | Unclear; the user suspected buffer handling (the Zing has no RTS/CTS, the later Zing Orbit has) | [1] | IC#271 |
| Forum reports (Silhouette "jerky curves", Signs101 "slow curves, too many nodes") | various | We could not read them: the search engines returned no usable pages. | gap | - |

Cross-check for FlatCraft [I]: `driving.md` section 5 has FlatCraft wait for ready after every
1024-byte chunk on Cameo3+ and Cameo4+. If ready only comes when the plotter is idle, as in IS#216,
this makes the same stop at every chunk on those models. Cameo12 is not affected: it uses plain
256-byte writes with no ready wait. This is a note for the driving work, not part of issue #66.

## 5. Cameo 2 intake: can it starve the knife?

### 5.1 Inputs

| Input | Value | Conf. | Source |
|---|---|---|---|
| Intake | about 640 bytes per second: one 256-byte write about every 250 ms, at speed 1 and 10 alike | [C] in GPGL | B, GPGL section 1 |
| Buffer | at least 63 KB | [C] in GPGL | B |
| Bytes per point | A `D` pair like `3797,4181,` is 10 bytes. On a 12 x 24 inch mat y can have 5 digits (11 bytes). FlatCraft puts 16 points in one `D`, so `D` and `ETX` add about 2 bytes per 16 points. About 10 bytes per point. | [I] | GPGL sections 2 and 9 |
| Points per second | 640 / 10 = about 64 points per second | [I] | - |
| Speed | 10 mm/s per speed step, so 100 mm/s at speed 10 (provisional `TimeModel`) | provisional | GPGL question 20 |
| Flatten tolerance | 0.01 mm (FlatCraft default) | FlatCraft default | `AGENTS.md` |

### 5.2 Arithmetic

A circle of radius r flattened with a chord error (sagitta) h has chords of length
L = 2 * sqrt(2 * r * h), about. With h = 0.01 mm:

| Radius r | Chord L | Points per second at 100 mm/s | Bytes per second | Fastest speed the intake keeps up with (64 * L mm/s) |
|---|---|---|---|---|
| 0.5 mm | 0.20 mm | about 500 | about 5000 | 13 mm/s (speed 1) |
| 1 mm | 0.28 mm | about 350 | about 3500 | 18 mm/s (speed 1 to 2) |
| 2 mm | 0.40 mm | about 250 | about 2500 | 25 mm/s (speed 2) |
| 5 mm | 0.63 mm | about 160 | about 1600 | 40 mm/s (speed 4) |
| 10 mm | 0.89 mm | about 110 | about 1100 | 57 mm/s (speed 5) |
| 20 mm | 1.26 mm | about 80 | about 800 | 81 mm/s (speed 8) |
| 50 mm | 2.0 mm | about 50 | about 500 | 128 mm/s (above speed 10) |

- Break-even: 64 points per second at 100 mm/s means one point per 1.56 mm, which is a radius of
  about 30 mm (r = L * L / (8 * h)). At speed 10 every curve tighter than that needs more data than
  the Cameo 2 takes in. At speed 1 (10 mm/s) the break-even radius is about 0.3 mm, so nearly every
  curve is fine. [I]
- The buffer helps only with what has already arrived. The intake runs from the start of the job,
  and the knife starts at once. So the knife waits as soon as the bytes cut so far are more than
  640 bytes per second times the time since the start. A job that starts with small text at speed
  10 catches up with the intake almost at once. Long straight lines need few bytes and let the
  buffer fill up again. [I]
- Slowing down lowers the byte demand in proportion to the speed. A coarser tolerance lowers it
  only by the square root: 4 times the tolerance gives 2 times fewer points. At h = 0.05 mm (one
  device unit) the break-even radius at speed 10 is about 6 mm instead of 30 mm. [I]
- So slowing down at tight curves (issue #66) also keeps the intake ahead. On the Cameo 2 a corner
  and curve speed plan helps against stutter even before joining segments. [I]
- Upper bound only. The real feed on 0.3 mm segments is likely far below 100 mm/s if the Cameo
  slows down at each vertex (section 4.2), and then the intake matters less. The 10 mm/s per step
  is not measured yet. [I]
- Bench result (B2, section 3): `t6-dense`, 50 circles of r 2 mm at 0.01 mm and speed 10
  (16056 bytes), cut smoothly in 46.9 s, and at speed 3 in 55.8 s. The arrival takes about 25 s,
  the model cut 6.3 s. [C] So the Cameo 2 cut these tiny circles at roughly 14 mm/s or less even at
  speed 10, and the knife was not starved. On the Cameo 2 the firmware's own slow-down on tight
  curves keeps the byte demand below the intake, at least for r 2 mm at 0.01 mm. The table above
  is an upper bound that the real machine does not reach. [I]
- The 640 bytes per second may not be a device limit. It is one 256-byte write every 250 ms, and
  256 bytes is FlatCraft's own write size for Cameo12 (`driving.md` section 5). If the limit is per
  write and not per byte, bigger writes would raise it. Test T7 checks this. [I]
- For scale: a Graphtec CE6000-60 took about 4 KB/s and buffered at least 15 KB at once
  (`graphtec-gpgl.md` section 2.1), about 6 times the Cameo 2 intake. The GCC Expert II has a 1 MB
  memory buffer (500 KB with AAS) (GCC-E2 specifications, key as in `hpgl.md`). [1] each

## 6. Bench tests

### 6.1 Cameo 2 (Jordi's desk)

Rules for all tests:

- Use only commands from `gpgl.md` section 3 and 9: `ESC 0x04`, `!`, `FX`, `FC`, `FY1`, `FN0`,
  `TB50,0`, `\`, `Z`, `L0`, `FE0,0`, `FF0,0,0`, `M`, `D`, `H` and the status question `ESC 0x05`.
  Never `FB`, `TB72` or any command that writes calibration or firmware settings.
- Every job starts with the header of `gpgl.md` section 9 (rows 1 to 12) and ends with `H`.
- Do the timing tests with a pen on paper and `FC0` first: a pen leaves a dot where the head stops,
  and `FC0` keeps the firmware from adding blade swivels. Repeat the corner tests with the blade,
  `FC18` and vinyl or cardstock.
- Measure with a phone video (60 fps) next to the mat, or a stopwatch for lines that take more than
  5 s. Note: time per line, any stop or hesitation (sound, video, ink dot), the blade solenoid click
  (a lift) and the look of each joint and corner.
- Lengths below are in mm on the mat; FlatCraft converts to units (20 per mm, `y,x`).

| Test | Job (pen paths in mat mm) | What to measure | New fact it confirms |
|---|---|---|---|
| T1 Speed between paths | `!1`, `M` to (20,20), `D` to (220,20); `!10`, `M` to (20,30), `D` to (220,30); `H`. Control A: the same two lines as two jobs, one at `!1` and one at `!10`. Control B: the order turned round (`!10` first, `!1` second). | Time of each 200 mm line. Expected without mid-job change: both lines at the first speed. With it: about 20 s and about 2 s. | `!` between paths in one job takes effect on the Cameo 2. Control B rules out "first `!` wins" and "last `!` wins". |
| T2 When `!` takes effect | Same job as T1. Watch line 1 only. | If line 1 takes about 2 s instead of 20 s, the `!10` was applied while line 1's `D` was still held back. | Whether the one-command look-ahead (GPGL section 7) applies a new speed one command early. |
| T3 `!` inside a D run | `!10`, `M` (20,40), `D` (120,40); `!1`; `D` (220,40); `H`. Control: same with no `!` (all at `!10`, the line still split in two `D`). | Time of each half. Stop, dot or lift click at x = 120. | `!` works in the middle of a pen-down run, and whether it stops or lifts the knife. |
| T4 Cost of a speed command | A 200 mm line at y = 50 as 100 `D` commands of 2 mm each, with `!10` before every `D` (no real change). Control A: the same 100 `D` without any `!`. Control B: the line as one `D` with 2 points. Control C: the same 100 collinear points packed 16 per `D` (FlatCraft's own chunking). | Total time of each. Dots every 2 mm. | A against the `!` job: cost of one `!` (a stop or not). A against C: cost of one command. C against B: cost of one collinear vertex, so whether the Cameo stops at every vertex. |
| T5 Corner with FC | Blade, `FC18`, vinyl. 20 mm squares at speed 10: (a) no `!`; (b) `!2` sent right before the `D` that ends at each corner, `!10` right after; (c) `!2` one segment earlier (add a point 1 mm before each corner and send `!2` before it). Same squares at plain `!2` as reference. | Corner shape with a loupe: sharp, rounded, torn, swivel mark in the wrong place. | Whether FC corner compensation survives a `!` between the `D` commands at a corner, and where `!` must go. |
| T6 Intake and curves | Pen. Circles of r = 2, 5 and 20 mm flattened at 0.01 mm, each at speed 10 and speed 3, each as its own job. Repeat r = 2 mm at 0.05 mm tolerance. Then one job: a slow 250 mm line at `!1` first (x 20 to 270 mm, about 25 s, so about 16 KB arrive), then `!10` and the r = 2 mm circle at 0.01 mm. | Time per circle, stutter (sound, video). Compare with the table in section 5.2. | Whether intake starves the knife on tight curves, and whether a pre-filled buffer removes the stutter (needs T1 to pass). |
| T7 Intake per write (research build only) | The 63 KB job of the bench check `B`, sent once with 256-byte writes and once with 4096-byte writes. | Time until the last write returns. | Whether 640 bytes per second is a per-write limit or the Cameo 2's own rate. FlatCraft keeps 256-byte writes for stop response (`driving.md` section 5); this only measures. |
| T8 Force between paths | Blade on paper. `FX5`, `M`, `D` 100 mm; `FX20`, `M`, `D` 100 mm; `H`. Control: the order turned round. | Cut depth of each line (scored or cut through). | Extends `gpgl.md` open question 22 (`FX` in a job). |

Order: T1 first. T2 to T6 and T8 only make sense when T1 shows that `!` (or `FX`) works in a job.
T6 single circles and T7 work without T1.

### 6.2 Request for HPGL testers

Text for issue #66. Plain words, for people with an HPGL cutter.

Before you start:

- Set the panel so the cutter takes speed and force from the computer: Roland `VS COMD` / `VS COMMAND`
  ENABLE or EFFECT, Summa `Tool command` ACCEPT, Mimaki `PRIORITY` HOST for `VS`, Graphtec
  CONDITION PRIORITY PROGRAM. Without this the cutter ignores `VS` and the test shows nothing.
- `VS` is in cm/s on most cutters (Roland, Graphtec, Summa, HP). On Vevor and similar Chinese boards
  it is mm/s with a minimum of 20. Use the two speeds given for your machine.
- Use a pen, or the blade at low force on paper. One unit is 0.025 mm (40 per mm).

| Test | Job (cm/s machines; Vevor values in brackets) | Measure | Confirms |
|---|---|---|---|
| H1 `VS` between paths | `IN;PA;VS5;PU0,0;PD12000,0;PU0,400;VS20;PD12000,400;PU0,0;` (`VS50` and `VS200`) | Time of each 300 mm line: about 6 s and 1.5 s if `VS` works in a job. | `VS` in the middle of a job works. |
| H2 Order turned round | H1 with `VS20` first and `VS5` second | Times | Rules out "first `VS` wins". |
| H3 `VS` inside a pen-down run | `IN;PA;VS20;PU0,800;PD4000,800;VS5;PD8000,800;VS20;PD12000,800;PU0,0;` | Time of each 100 mm third. Any stop, pen lift or mark at 100 mm and 200 mm. | `VS` works between `PD` commands without `PU`, and whether it stops the head. |
| H4 Cost of many `VS` | A 300 mm line at y = 1200 as 150 `PD` commands of 2 mm (80 units), each after `VS20;`. Control A: the same 150 `PD` with no `VS`. Control B: one `PD` to the end. Control C: the same 150 points in `PD` commands of 16 points each. Skip H4 if the panel speed value changed during H1 (the cutter may store each `VS`). | Total times | Cost of a `VS` (job against A), of a command (A against C) and of a collinear vertex (C against B). |
| H5 Corner | Blade on vinyl. A 20 mm square at full speed; the same with `VS5;` before the `PD` to each corner and `VS20;` after it; the same at `VS5` only. | Corners with a loupe | Whether a corner slow-down gives a cleaner corner on your cutter. |
| H6 `FS` in a job (optional) | Like H1 with `FS` low then high on scrap material | Depth of each line | `FS` in the middle of a job works. |

Please report: brand, model, firmware, cutter language mode (HP-GL, HP-GL/2, CAMM-GL), the panel
setting you changed, the times, photos of joints and corners and whether you heard a stop. Also say
whether the panel speed value changed during the job.

## 7. Open questions

1. Does the Cameo 2 take `!` in the middle of a job, and does it apply at the right command (T1, T2)?
2. Does a `!` between two `D` commands stop the knife or break FC corner compensation (T3, T5)?
3. Does the Cameo 2 slow down or stop at every vertex, collinear ones included (T4)?
4. Is the 640 bytes per second intake a per-write or a per-byte limit (T7)?
5. Does a host `VS` inside a `PD` run make HPGL cutters stop? Which cutters blend segments by default
   (H3, H4)?
6. Does Silhouette Studio send per-colour speeds of Line mode as one job? A capture of Studio with two
   line colours at two speeds on the Cameo 2 answers it, and also `gpgl.md` question 22.
7. Does `BZ` work on a Cameo 2 (`gpgl.md` question 8)? If yes, curves could go out as few bytes and
   the intake limit of section 5 goes away for curves.
8. Does the host offset match Jordi's blade? Calibrate it with FlatCraft's calibration pattern
   (`tools.offset_series`), then repeat `t9-host-a` with the offset found. Rounded corners at every
   speed in T9 point to an offset that does not fit.
9. Does the start corner improve when a closed path starts and ends in the middle of an edge
   instead of at a corner (FlatCraft's start point choice)? Compare such a square with
   `t9-host-a`, where the start corner shows a tail and a spur.

## 8. Gaps in this research

- Forum reports on Silhouette "jerky curves" and Signs101 "slow curves" were not read: the search
  engines gave no usable result pages.
- No Ioline, Skycut or Jinka manual says anything about `VS` timing or short segments.
- No Summa or Roland manual says how Smoothing works inside, or how many vectors per second the
  cutter can handle.
- No source gives a vector rate (vectors per second) for any cutter, and no buffer size for small
  craft cutters other than the Cameo 2 bench numbers.
- No Graphtec `FJ`, "auto speed" or "corner speed" setting or command was found in the manuals we
  read.
- SignMaster and Cricut were not checked for corner slow-down or mid-job speed changes.
