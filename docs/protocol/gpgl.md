# GPGL protocol spec (Silhouette Cameo 2)

This is FlatCraft's own description of the GPGL dialect spoken by the Silhouette Cameo 2 over USB.
It is the only source the GPGL emitter, the decoder and the USB transport may be written from
(clean-room rule). It is written in our own words from protocol facts. No code from other
projects was read or copied to write it.

Status: provisional. Nothing here has been checked against our own USB captures yet.

### Where the facts come from

This document was written from research notes, not from code. The research behind source key R
also looked at other open-source projects for the Silhouette plotters (inkscape-silhouette,
robocut and py_silhouette). Reading their source for facts is allowed for research (Jordi's ruling
of 2026-12-14, `AGENTS.md` line 17), so that is no reason to doubt a fact. Facts from R are still
provisional for another reason: none is confirmed by our own capture yet. A fact counts only after our
own USB capture of the vendor software confirms it. Before FlatCraft sends a job to a real plotter
(milestone M3), the emitter relies only on confirmed facts.

## 0. How to read this document

### Confidence marks

- `[M]`: several independent sources agree.
- `[1]`: one source only. Provisional until a capture confirms it.
- `[C]`: confirmed by our own USB capture, test cut or bench check on Jordi's Cameo 2.
- FlatCraft choice (provisional): not a device fact. FlatCraft decides this. It may change after
  captures.
- FlatCraft rule: not a device fact. A hard rule FlatCraft sets for itself; this document states
  each one where it applies. Captures do not change it.

Every fact below carries one of the marks above and a source key. A row with both a mark and
"FlatCraft choice (provisional)" means: the command itself is known (mark), the value or the
way FlatCraft uses it is our choice.

### Source keys

- R: FlatCraft protocol research note, 2026-11-24 (a private note in our knowledge base, Crystalline
  `projects/flatcraft/flatcraft-cameo-2-usb-protocol-research`). It collects facts from the
  inkscape-silhouette docs (Commands.md, device list) and issues, robocut, py_silhouette, Sillinux
  and the Graphtec GP-GL manual.
- K: FlatCraft drag knife research note, 2026-11-24 (Crystalline
  `projects/flatcraft/flatcraft-drag-knife-research-findings`). Used only for the FC facts.
- U: FlatCraft USB capture methods note, 2026-11-24 (Crystalline
  `projects/flatcraft/flatcraft-usb-capture-methods-for-the-cameo-2`).
- G: Graphtec GP-GL command reference (vendor manual), the base language GPGL is derived from.
  https://github.com/Snow4DV/graphtec-gp-gl-manual. Not read directly for this version and not cited
  in any row yet. Facts from it reach this document only through R.
- #n: issue n in https://github.com/fablabnbg/inkscape-silhouette/issues
- S: FlatCraft research notes `docs/protocol/research/silhouette-gpgl.md` (2026-12-14), sections 4, 6.7, 6.8
  and 9. Used only for section 10. S cites its own sources with file and line; the key IS-G there is
  inkscape-silhouette `silhouette/Graphtec.py`.
- B: bench check on Jordi's Cameo 2 (serial `805061H`), 2026-12-17, macOS 27.2.1, direct cable,
  `docs/capture.md` Part 10.1 items 1 and 2 (Crystalline
  `projects/flatcraft/flatcraft-cameo-2-usb-bench-check-2026-12`).
- B2: corner speed bench on the same Cameo 2, 2026-12-19, jobs `circle-passes`, `circle-quarters`, `t1`, `t3`, `t4`, `t5` and `t6` of
  `docs/protocol/bench/corner-speed-cameo2.md`, results in `docs/protocol/research/corner-speed-cutters.md` section 3.
- J: Jordi's statement about his Cameo 2 (2026-12-18). Not seen in a capture or a bench check.
- RE: FlatCraft research of 2026-12-25 on the end of a job on a roll (other projects' notes and source, read
  for facts only; nothing was sent to a plotter). Its own sources: captures of Silhouette Studio 3.3 in
  `Commands.md` of inkscape-silhouette (from line 275,
  https://github.com/fablabnbg/inkscape-silhouette/blob/aa6ce7cd990c1f2f277d26808f67b5a958ccc1dd/Commands.md#L275),
  a report on a Portrait 2
  (https://github.com/fablabnbg/inkscape-silhouette/issues/128#issuecomment-6790684385) and notes on the
  CC100 (https://dim13.org/GP-GL-on-the-Graphtec-CC100).

### Notation

- Bytes are written as hex-escaped ASCII: printable characters as is, other bytes as `\xNN`.
- `ETX` is the byte `0x03`. `ESC` is the byte `0x1b`.
- A backslash that is part of a command is written `\\` inside byte strings and `\` in prose.

## 1. Transport facts

| Fact | Value | Conf. | Source |
|---|---|---|---|
| USB vendor ID | `0x0b4d` (Graphtec America) | [M] | R |
| Cameo 2 product ID | `0x112b` | [C] | R, U, B |
| Related product IDs | Cameo `0x1121`, Cameo 3 `0x112f`, Portrait `0x1123`, Portrait 2 `0x1132` | [1] (some IDs have several sources, but not each one) | R |
| USB interface class | 7 (Printer) | [M] | R |
| Interface number | 0 | [M] | R |
| Bulk OUT endpoint | `0x01` | [M] (no Cameo 2 descriptor dump seen) | R, U |
| Bulk IN endpoint | `0x82` | [M] (no Cameo 2 descriptor dump seen) | R, U |
| wMaxPacketSize | Value unknown. FlatCraft reads it from the descriptors at runtime. | FlatCraft choice (provisional) | R |
| Command framing | Every text command ends with `ETX` (`0x03`). | [M] | R, U |
| ESC commands | `ESC 0x04` and `ESC 0x05` are two bytes. They have no `ETX`. | [M] | R, U |
| Reply framing | Replies are ASCII text ended by `ETX`. Buffer the input and split at `ETX`. | [M] | R, U |
| Flow control | The device NAKs bulk OUT while its buffer is full. A bulk write then blocks. Use long timeouts (about 30 s). | [M] | R |
| Cameo 2 intake | The Cameo 2 takes USB data at its own steady pace of about 640 bytes per second (one 256-byte write about every 250 ms), whatever it cuts and at speed 1 and 10 alike. It took in a whole job of 63 KB within about 100 s while it still cut the first shape, so its buffer holds at least 63 KB. No write came near the 30 s timeout. | [C] | B |
| Write size | Plain blocking bulk writes are enough. Writing 1 KB and then polling for ready caused stalls (#216). 4096-byte chunks are used by one project, not proven needed. | [1] | R, U, #216 |
| Linux | `usblp` binds the device. Detach it, claim interface 0. A udev rule for VID `0b4d` gives access. | [M] | R |
| macOS | Interface 0 could be claimed without a detach in one report, so likely no kernel driver holds it. | [1] (inference, untested) | R |
| Windows | The device binds to `usbprint.sys`. A native USBPRINT path worked on a Cameo 4 without driver swaps. Untested on a Cameo 2. | [1] | R |

## 2. Units and axes

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Unit size | 1 device unit = 0.05 mm, so 20 units per mm | [M] | R, K |
| Coordinate order | Every coordinate pair is sent as `y,x` | [M] | R |
| y axis | y is the media feed direction (down the mat) | [M] | R |
| x axis | x runs across the carriage | [M] | R |
| Coordinates | `M` and `D` take absolute coordinates | [M] | R |
| Decimals | Decimal coordinates have been seen in other senders | [1] | R |
| FlatCraft number format | Integers only, no sign for zero, no leading zeros, no spaces | FlatCraft choice (provisional) | - |
| FlatCraft rounding | Convert every absolute point from mm with `round(mm * 20.0)`. Never add up rounded deltas, so errors do not build up. | FlatCraft choice (provisional) | - |
| FlatCraft rounding ties | A tie (`.5`) rounds half away from zero, as Rust `f64::round` does. Example: 10.025 mm * 20.0 = 200.5, sent as `201`. | FlatCraft choice (provisional) | - |
| FlatCraft grid origin | Device coordinates = app coordinates + the grid origin of the mat (x and y in mm, measured from the mat's top-left corner in the unmirrored physical frame, before any mirror). This is the first step, before mirror, scale, units and rounding. App 0,0 is the 0,0 of the grid printed on the mat. With Start at the origin the app points are moved by one offset for the whole job before this step. The length then counts from the moved job, and the chosen distance replaces inset and feed out at the start edge. With distance 0 the machine's path starts at 0. No number goes below 0. The offset changes no other rule. | FlatCraft rule | - |
| FlatCraft coordinate range | After grid origin, mirror, scale and rounding, every coordinate must lie in 0..media height (y) and 0..media width (x) of the physical mat, in units, both ends included. A point outside is an error before anything is emitted, like an out-of-range speed, force or FC. Negative numbers are never emitted. | FlatCraft rule | - |
| FlatCraft origin | Physical media top-left = device `0,0`, because the job sets `\0,0` as the work area upper-left. The grid origin of the mat shifts app coordinates inside it (see above). | FlatCraft choice (provisional) | - |

Example: the mat point x = 10.5 mm, y = 10 mm is sent as `200,210`.

## 3. Command table

Dialects: **Cameo12** is the form for the Cameo 1 and Cameo 2. **Cameo3+** is the form for the
Cameo 3 and later. FlatCraft M1 emits Cameo12 only. Since 0.2.0 FlatCraft splits the later machines in two
dialects, **Cameo3+** (the Cameo 3) and **Cameo4+** (the Cameo 4 line); section 10 has their exact job bytes,
values and allowlist, and wins over the Cameo3+ column below where they differ.

| Command | Cameo12 syntax | Cameo3+ syntax | Meaning | Valid range (Cameo 2) | Conf. | Source |
|---|---|---|---|---|---|---|
| Init | `ESC 0x04` | same | Initialize the device | - | [M] | R |
| Status query | `ESC 0x05` | same | Ask for the status. Reply see section 4. | - | [M] | R, U |
| Tool setup | not on Cameo 2 | `ESC 0x15` | Tool types | - | [1] | R |
| Firmware version | `FG` | same | Reply is a version string. Jordi's Cameo 2 answers `CAMEO 2 V1.60    ` (four trailing spaces). The first Cameo answers `CAMEO V1.10`. | - | [C] | B, R |
| Query upper-left limit | `[` | same | Reply is the upper-left limit | - | [M] | R |
| Query lower-right limit | `U` | same | Reply is the lower-right limit | - | [M] | R |
| Media preset | `FW<n>` | not used | Selects a media preset | 100-300 | [1] | R |
| Speed | `!<s>` | `!<s>,<tool>` | Cutting speed | 1-10 | [M] | R |
| Force | `FX<f>` | `FX<f>,<tool>` | Blade force | 1-33 | [M] | R |
| Blade offset | `FC<p>` | `FC<p>,<q>,<tool>` | Firmware blade offset compensation. `FC0` = no compensation (pen, or host does it). `FC18` is the common knife value. | unknown. FlatCraft limits FC to 0-100 until captures say more. | [M] | R, K |
| Lift | `FE0,0` | `FE<l>,<tool>`; FlatCraft sends `FE0,1` (section 10) | Lift setting between paths and at corners | FlatCraft sends `FE0,0` only | [M] | R, K |
| Corner sharpening | `FF<s>,<e>,<tool>` | same | Sharpen corners, start and end values | FlatCraft sends `FF0,0,0` only | [M] | R, K |
| Track enhancing | `FY0` = on, `FY1` = off | `FY0` = on only; `FY1` is never sent there (section 10; FlatCraft asks for it only on Cameo12) | Feed roller track enhancing. Said to need force 19 or more. Meaning disputed. | 0 or 1 | [1] | R |
| Orientation | `FN0` | same | Portrait orientation | FlatCraft sends `FN0` only | [M] | R |
| Orientation (TB50) | `TB50,0` / `TB50,1` | same | Portrait / landscape | 0 or 1 | [M] | R |
| Work area upper-left | `\<y>,<x>` | same | Sets the upper-left corner of the work area | units | [M] | R |
| Work area lower-right | `Z<y>,<x>` | same | Sets the lower-right corner of the work area | units | [M] | R |
| Line type | `L0` | same | Solid line | FlatCraft sends `L0` only | [M] | R |
| Tool select | not on Cameo 2 | `J<n>` | Selects tool holder | - | [M] | R |
| Auto blade depth | not on Cameo 2 (manual ratchet blade) | `TF<d>,1` | Sets blade depth | - | [M] | R |
| Mat type | not on Cameo 2 | `TG<n>` | 0 none, 1 12x12, 2 12x24, 8 15x15, 9 24x24 | - | [M] | R |
| Move | `M<y>,<x>` | same | Blade up, move to the absolute point | units | [M] | R |
| Draw | `D<y>,<x>[,<y>,<x>...]` | same | Blade down, cut through the absolute points in order | units | [M] | R |
| Binary draw | not on Cameo 2 | `BE1` / `BE2` / `BE3` | Binary encoded draw (Cameo 4, Portrait 3) | - | [M] | R |
| Curves | `BZ`, `Y`, `W`, `)` | same | GP-GL curve commands. Not known to work on Silhouette devices. FlatCraft flattens curves to `D` and never sends these. | - | [1] (inference, untested), FlatCraft choice (provisional) | R |
| Home | `H` | same | Move the head to the home position | - | [M] | R |
| Set origin after feed | `M<y>,0` then `SO0` | same | Feed past the cut and make that the new origin | - | [M] | R |
| Calibration read | `TB71`, `FA` | same | Read calibration values | - | [M] | R |
| Calibration write | `FB...`, `TB72...` | same | Writes calibration permanently. **Forbidden**, see section 6. | never send | [M] | R |
| Regmark setup | `TB99`, `TB52,2`, `TB51,<n>`, `TB53,<n>`, `TB55,1` | same | Registration mark type and geometry. TB51/TB53 meaning disputed. Not used in M1. | - | [M] | R, K |
| Regmark search | `TB123,<h>,<w>,<top>,<left>` (auto) or `TB23,<h>,<w>` (manual) | same | Device searches the marks. Reply see section 4. Not used in M1. | - | [M] | R, K |

Notes on FC:

- The firmware does the blade offset compensation when FC is non-zero. The host must then not
  also correct the geometry. When the host corrects, it sends `FC0`. [M] R, K
- One source calls the FC value a "blade diameter": 18 units = 0.9 mm. How this relates to the
  physical blade offset of about 0.3 mm is not settled. [1] K
- FlatCraft default is `FC18`. FlatCraft refuses FC values outside 0-100 (FlatCraft choice
  (provisional)). A new value in a preset goes up to 99, because newer models are reported to
  ignore 100 (`research/blade-offsets.md`). A stored 100 is still sent. [1]

## 4. Status replies

All replies end with `ETX`. Read until `ETX`, then strip it.

| Reply (before ETX) | Meaning | Ready? | Conf. | Source |
|---|---|---|---|---|
| `0` | Ready | yes | [M] [C] | R, U, B |
| `1` | Moving (busy). The Cameo 2 answers it while it cuts, about 85 ms after each question. | no | [M] [C] | R, U, B |
| `2` | No media loaded. Never on the Cameo 2: it has no sensor for loaded media (with the mat unloaded it answered `0`, see below). | no | [M]; Cameo 2: [C] | R, U, B |
| `3` | Paused. On the Cameo 2 a cancel on the touchscreen answers `3` for a while first. | no | [M] [C] | R, B |
| `4` | State after a cancel. On the Cameo 2 it comes once after a cancel on the touchscreen, between the `3` answers and `0`. | no | [C] | R, B |
| `    0` (four spaces, then `0`) | Reply to a registration mark search: marks found. This is NOT the ready reply. Compare the exact string, do not trim spaces. | not a status | [M] | R |
| any other text | Unknown. Treat as not ready. | no | FlatCraft choice (provisional) | - |

- Only `0` (one character, no spaces) means ready. [M] R
- The Cameo 2 has no sensor for loaded media. It (firmware 1.60) answered `0` with no mat loaded, and
  then started to cut. So on the Cameo 2 a ready status never proves that media is loaded. [C] B
- A registration mark search takes 20 to 40 s before the reply comes. [M] R

### Pre-send check (FlatCraft rule)

Used by the USB transport (M3). File Output has no device and does no check.

| Step / reply | Action | Conf. | Source |
|---|---|---|---|
| 1 | Send `ESC 0x05` (`\x1b\x05`). Read until `ETX`. | FlatCraft rule; command [M] | R, U |
| `0` exactly | Ready. Start the job. | FlatCraft rule; meaning [M] | R, U |
| `2` | No media. Send nothing. Tell the user to load media. | FlatCraft rule; meaning [M] | R, U |
| `1` | Not ready. Send nothing. Tell the user "The plotter is still busy with a job." This text holds for Cameo12 in driving contract version 2 (`driving.md` section 4). Version 1, and Cameo3+ and Cameo4+, keep the head-parked-left text of the last row. | FlatCraft rule; meaning [M] | R, B |
| `3` | Not ready. Send nothing. Tell the user "The plotter is paused. Go on or cancel on its touchscreen first." This text holds for Cameo12 in driving contract version 2 (`driving.md` section 4). Version 1, and Cameo3+ and Cameo4+, keep the head-parked-left text of the last row. | FlatCraft rule; meaning [M] | R, B |
| `4` or anything else | Not ready. Send nothing. Tell the user the device is not ready and to check that the head is parked on the left. | FlatCraft rule; meanings [M] / [1] | R |

There is no command to check the head position. The not-ready message covers it (section 7). [1] R

## 5. Typical job sequence

The job shape other senders use for a Cameo 2, in order: [M] R

| Step | Command | Purpose | Conf. | Source |
|---|---|---|---|---|
| 1 | `ESC 0x04` | Init | [M] | R |
| 2 | `FG` | Firmware query (reads a reply) | [M] | R |
| 3 | `FW<n>` | Media preset, optional | [1] | R |
| 4 | `!<s>` | Speed | [M] | R |
| 5 | `FX<f>` | Force | [M] | R |
| 6 | `FC18` | Blade offset | [M] | R |
| 7 | `FY1` | Track enhancing off | [M] as a step, [1] for the on/off meaning | R |
| 8 | `FN0` | Portrait | [M] | R |
| 9 | `TB50,0` | Portrait | [M] | R |
| 10 | `\0,0` | Work area upper-left | [M] | R |
| 11 | `Z<h>,<w>` | Work area lower-right | [M] | R |
| 12 | `L0` | Solid line | [M] | R |
| 13 | `FE0,0` | Lift setting | [M] | R |
| 14 | `FF0,0,0` | Corner setting | [M] | R |
| 15 | `M` / `D` lines | The cut | [M] | R |
| 16 | `H`, or `M<end>,0` then `SO0` | End the job | [M] | R |

The typical Cameo 2 job in the research includes both `FN0` and `TB50,0`. [M] R
Whether Silhouette Studio itself sends them is open question 5.

FlatCraft M1 uses this shape with three differences, all FlatCraft choice (provisional):
no `FG` inside the job bytes (a firmware query belongs to the connection, not to the job file),
no `FW`, and `H` at the end of every completely sent job (FlatCraft rule; the one exception is the feed
block on a roll in section 9, which is switched off). Section 9 has the exact bytes.

## 6. Forbidden commands

| Command | Why | Conf. | Source |
|---|---|---|---|
| `FB...` | Changes the device calibration permanently. | [M] | R |
| `TB72...` | Writes calibration permanently, like `FB`. | [M] | R |
| `FB...` and `TB72...` in FlatCraft | Never built, never sent. The rules below say how. | FlatCraft rule | - |

Rules for FlatCraft (FlatCraft rule, not provisional):

- The emitter has no way to build `FB` or `TB72`.
- The safety check rejects any job that contains a command starting with `FB` or `TB72`.
- Scale errors are corrected in software (a scale factor in the plotter preset), never with `FB`.
  Scale errors of about 0.5 mm were reported on a Cameo 1 (#388). [1] R, #388

## 7. Quirks

| Quirk | What to do | Conf. | Source |
|---|---|---|---|
| One command of look-ahead | The device holds back the last command until the next one arrives (it needs it for the blade offset). The last `D` of a job is not cut until another command follows. Every job that was sent completely ends with `H`, or on a roll with the feed block of section 9 (FlatCraft rule). Both send at least one command after the last `D`. | [M] | R |
| Speed change in a job | On the Cameo 2 (firmware 1.60) a new `!` takes effect at its place in the stream: between paths and between two `D` commands of one pen-down run. The head does not stop or lift at the change, and the new speed does not come one command early. Each `!` costs a short hesitation, also when the speed stays the same (100 `!10` in one line stuttered, the same line without them was smooth). So send `!` only when the speed changes. Not yet known for `FX`. | [C] | B2 |
| `!` inside a run with `FC18` | With firmware compensation on (`FC18`), a `!2` before the 1 mm `D` to a corner and `!10` after it sent the head to the left edge of the mat after each edge. It came back to the same spot and the corners still cut correctly, so the trip costs time and wear but not accuracy. With `FC0` a `!` inside a run caused no trip: the same squares with `FC0` (`t5-c-fc0`) kept the head on the squares. One square with `FC18` and a single `!2` / `!10` pair (`t5-c-one`) still sent the head to the left edge two or more times (from memory, not counted on video); the job has two `!`. `t5-a` with `FC18` and no `!` made no trip. So the trips come from `!` together with `FC18`. Why, and why several trips for one pair, is open question 23. | [C] | B2 |
| Never resend | After a timeout or a partial write, part of the data may already be in the device. Sending it again cuts twice. | [M] | R |
| Failure stop | After a write timeout, a partial write or a user cancel, FlatCraft sends nothing more on that connection: no `H`, no retry, no status poll (`ESC 0x05`). This lasts until the user has reset the machine with its own button and reconnects (a new transport session). Reason: a half-sent command plus any new bytes can merge into a different command. | FlatCraft rule, based on "Never resend" above [M] | R |
| Head parked left | A Cameo 2 does not start a job unless the head is parked on the left. There is no command to check it. When the pre-send check (section 4) says not ready, the message tells the user to check that the head is parked left. | [1] | R |
| Head not at home | Not true on the Cameo 2 (firmware 1.60): after a cancel in the middle of a cut, or after a job that ended without `H`, it answers `0` and starts the next job from wherever the head stands, as if that were its origin. Once that cut the job off-place, once it did not cut and moved fully right before it homed. Eject on the plotter brings the head home. | [C] | B |
| Cancel on the touchscreen | The Cameo 2 answers `3` for a few seconds, then `0`. Cancelled while the head travels: no `4`, and the plotter homes by itself. Cancelled while the knife cuts: a single `4` between the `3` answers and `0`, and the head stays where it stopped. The `4` answers one status question only; the next one gets `0`. The touchscreen then says the job is done and offers Eject. Seen in three runs. | [C] | B |
| Pause on the touchscreen | The Cameo 2 has pause and resume on its touchscreen. While paused it answers `3`; after resume it answers `1` again. So a `1` after a `3` means the job goes on, and the plotter is not cancelled. That reading of "`1` after `3` means resumed" is FlatCraft's (FlatCraft choice (provisional)), not seen on the bench. The watch after `H` in `driving.md` section 7 uses it. | [1] | J |
| Job without `H` | When the host stops sending in the middle of a job (no `H`), the Cameo 2 cuts all it has in its buffer, then stops where the data ends. The head stays there, and the touchscreen says the job is done and offers Eject. | [C] | B |
| What a host stop reaches | Since the Cameo 2 takes in up to 63 KB or more quickly (see section 1), a host that stops sending stops only the sending. The knife goes on until the buffer is empty: about 15 s at speed 10 and more than 10 s at speed 1 in our tests, and the whole job when it fit. Only the touchscreen cancel or power off stops the knife. | [C] | B |
| Never USB-reset | Do not reset the USB device by default. It broke usbip setups (#10). | [M] | R, #10 |
| Status 3 and 4 | Paused and after-cancel are not ready. Do not send a job then. | [M] | R |
| Regmark area offset | The regmark area is about 10 mm off to the left on a Cameo 2 (#205). Not used in M1. | [1] | R, #205 |
| No official docs | Silhouette America declined to publish an SDK (#72). | [M] | R, #72 |

## 8. Open questions for the capture campaign

Captures: Silhouette Studio talking to Jordi's Cameo 2, recorded on the Mac (Wireshark on an XHC
interface with SIP off for a short time) or with a USB analyzer such as Cynthion. Every capture is
normalized to (direction, endpoint, hex) lines for replay tests. [1] U

| # | Question | Why it matters | Conf. | Source |
|---|---|---|---|---|
| 1 | Is the PID `0x112b`? What are the descriptors, endpoints, wMaxPacketSize and the `FG` string? Answered in part: yes, `0b4d:112b`; full speed, one configuration, one printer class interface (7/1/2) with 2 endpoints; `FG` answers `CAMEO 2 V1.60    `. Still open: the wMaxPacketSize of each endpoint (macOS does not show it). | Transport setup | [C] | B |
| 2 | Does CUPS or a Silhouette helper hold interface 0 on macOS? | Claiming the device | [1] | R |
| 3 | Does Studio send `FC18`, or `FC0` with its own geometry correction? | Knife compensation mode | [M] (FC18 seen in other senders) | R, K |
| 4 | What does FC18 mean physically? One hint: 18 units are 0.9 mm, twice the best host offset we found (question 19) [I]. What range does the Cameo 2 accept? | FC limit (now 0-100) | [1] | R, K |
| 5 | Does Studio send `TB50,0` on a Cameo 2, and is it needed? | Section 9 keeps it | [M] | R |
| 6 | How does Studio start and end a job? Answered for the end, from captures of Studio 3.3 (one on a Portrait): no `H`, but one of the two blocks in section 9, "The end of a job on a roll". Still open: does it send `FG` or `FW`? | Job start and end bytes | [M] | R, RE |
| 7 | How many points does Studio put in one `D`? Does it use decimals? | Draw chunking (FlatCraft uses 16) | [1] | R |
| 8 | Do `BZ`, `Y` or other curve commands work on a Cameo 2? | Curves are flattened today | [1] | R |
| 9 | What do `FY`, `FM`, `TB55`, `TB51` and `TB53` mean exactly? | Decoder text, regmarks | [1] | R, K |
| 10 | Which byte sequence does a track enhancing on / off change in Studio? | Confirms `FY0` / `FY1` | [1] | R |
| 11 | Do bidirectional reads work through `usbprint.sys` on a Cameo 2? | Windows transport | [1] | R |
| 12 | Is the status `4` real on a Cameo 2? Answered: yes. It comes once after a cancel on the touchscreen (`3`, `3`, ..., `4`, `0`). | Status decoding | [C] | B |
| 13 | What does `FE` mean exactly? The research says lift between paths, the knife note says lift at sharp corners. | Decoder text, cut quality | [1] | R, K |
| 14 | Does `D` accept decimals or half units on the Cameo 2 (capture question for M3)? | Whole 0.05 mm units alone put a point up to 0.035 mm off a line; the simulator measured 0.042 mm at 20 units per mm and 0.020 mm at 40 (FlatCraft measurement, Task 10) | FlatCraft measurement | - |

### Knife questions for the M3 test cuts and captures

The M2 knife model (host compensation, the simulator, the time estimate) rests on a few assumptions
that only a real machine can confirm. They are answered in M3 with test cuts on the Cameo 2 (the
test patterns, `tools.offset_series`) and with captures (`docs/capture.md`, run list 6.4). Until
then the values below are assumptions, not facts. The numbers go on from the list above, and its
question 14 (decimals or half units in `D`; M2 assumes whole units, 20 per mm) belongs here too: a capture of Studio's `D` lines, then a
test cut with half units. [1] U

| # | Question | What M2 assumes | How M3 finds out |
|---|---|---|---|
| 15 | Does the blade keep its heading while lifted? | Yes: the tracked heading carries over every lift | Test cut: lines that start at a known heading after a lift, compared with and without a swivel in place |
| 16 | What is the swivel cut-off angle per material? | 90 deg for every material (`SWIVEL_MAX_DEG`, provisional) | Test cuts with swivels of 45, 60, 90 and 120 deg on paper, cardstock and vinyl |
| 17 | What does `FC` do with many short segments? | Nothing special: firmware compensation treats each vertex alike | A capture and a test cut of a finely flattened circle with `FC18`, compared with host mode (`FC0`) |
| 18 | Can force change inside a job? | One force per job | A capture of a Studio job with two materials or two force settings |
| 19 | What is the real blade offset? Partly answered (B2, `t10-offsets`, 2026-12-21): 0.45 mm gave the best corners of 0.15 to 0.55 mm on one Cameo 2 with one blade, judged by eye. That is half of the 0.9 mm "blade diameter" of `FC18`, so `FC` may be twice the offset [I]. | `blade_offset_mm = 0.45` in the Silhouette USB presets (0.25 mm up to FlatCraft 0.3), measured on one Cameo 2 only | `tools.offset_series` on the target material: the tile with the cleanest corners and circles names the offset |
| 20 | Does the time model hold? Partly answered (B2): straight lines fit it (`t1`: 200 mm at speed 1 in about 20 s, at speed 10 in about 2 s). Dense small curves do not: 50 circles of r 2 mm at 0.01 mm took 46.9 s at speed 10 and 55.8 s at speed 3, against a model cut of 6.3 s and 20.9 s. So the Cameo 2 slows down on tight curves by itself, to roughly 14 mm/s or less [I]. | `TimeModel::PROVISIONAL`: 10 mm/s per speed step on the longer axis, 0.15 s per lift | Time real jobs on the test sheet at speed 1, 5 and 10 and compare with `estimate_s`. The model needs a curve term (a slower feed on short segments or tight turns). |
| 21 | Where does the alignment stroke go, and how long is it? | An arc of 3/8 circle with a radius of 2.8 blade offsets, then a straight line of 6.7 offsets, in free waste, ending at most 20 mm from the first path [A]; where the arc has no room a straight cut of 4 mm; without a free spot no stroke, and the first heading is assumed to be +x | Bench job `t12-align`: strokes of 2, 3, 4, 5 mm and none, with the blade 170 and 90 deg off before them, then the start corner of a square under a loupe. `t17-lead-in`: the same with an L and two arcs, and the blade exactly backwards |
| 22 | Does the Cameo 2 apply a new `FX` in the middle of a job? | Unknown. If yes, a force ladder is one job with an `FX` before each force group; if no, one job per step | A capture of a Studio job with two shapes on two forces, then a FlatCraft test cut of one job with an `FX` before each group, compared with two separate jobs |
| 23 | Why does the Cameo 2 go to the left edge of the mat after a `!` inside a run with `FC18`? Partly answered (B2): it needs `FC18`, with `FC0` there is no trip, and one `!2` / `!10` pair gave two or more trips (from memory, not counted). Still open: the cause (maybe a new blade setup), how many trips one `!` causes and after which command. | FlatCraft never puts a `!` inside a run with `FC18` (section 9) | Count the trips of `t5-c-one` on a phone video and note after which command each one comes. A FlatCraft speed plan with `FC18` must not put `!` inside a run until this is known; with host compensation (`FC0`) it may. |
| 24 | Does `!` also set the speed of the travel with the knife up? Graphtec's reference says it does not for GP-GL (it sets the pen-down speed, and the pen-up speed is a panel setting, `docs/protocol/research/corner-speed-cutters.md` section 3). Nobody measured it on a Cameo. | A path that ends slow leaves the slow speed active for the next `M` and for `H`. The cut stays right; if the answer is yes, those moves take longer. | Bench job `t16-travel`: the same 180 mm travels between short cuts after a `!1` and after a `!10`. Compare their times. |
| 25 | What does one `!` cost in time? B2 heard the hesitation (section 7), nobody timed it. | 0.1 s for each change [A], in the choice of the speeds and in the time estimate. Never a `!` that changes nothing. | Bench job `t13-change`: a 200 mm line in 51 pieces without a `!` between them, with 50 times `!10`, and with 50 changes between `!9` and `!10` |
| 26 | Does slowing down at corners give better corners at the right blade offset? T9 saw no gain, but it ran with 0.25 mm, and T10 found 0.45 mm for that blade (B2). | Yes [A]: 20 mm/s at a corner of 90 deg, from 1 mm before it to 1 mm after it | Bench job `t14-corners`: the same shapes at speed 10, slower at the corners and at speed 2, compared without knowing which is which. `t14-small` times small text at the same three speeds, see question 20. |
| 27 | Does slowing down at corners help a pen, or do the speed changes leave ink dots? | A pen draws at one speed | Bench job `t15-pen`: the same lines at speed 10, slower at the corners and at speed 2 |

## 9. M1 job sequence, exact bytes

This section is the reference for the emitter's golden test (`square_job_golden`). If code and this section
disagree, this section wins: the implementer stops and reports.

### The job

Test input (FlatCraft choice (provisional), chosen for the golden test):

- Device: Cameo 2, dialect Cameo12
- Media: 304.8 x 304.8 mm (12 x 12 inch mat) = 6096 x 6096 units
- Speed 5, force 10
- Blade offset: firmware, `FC18`
- Track enhancing: off
- Path (x, y in mm): (10,10), (20,10), (20,20), (10,20), (10,10), then the overcut point (10.5,10)

The path is a 10 mm square with its upper-left corner at mat position x = 10 mm, y = 10 mm, with
0.5 mm overcut along the first edge.

Points in device units (`y,x`, `round(mm * 20)`):

| Point (x, y mm) | Device `y,x` | Conf. |
|---|---|---|
| (10, 10) | `200,200` | [M] (unit and order rules, section 2) |
| (20, 10) | `200,400` | [M] |
| (20, 20) | `400,400` | [M] |
| (10, 20) | `400,200` | [M] |
| (10, 10) | `200,200` | [M] |
| (10.5, 10) | `200,210` | [M] |

### Exact bytes, one command per row

| # | Bytes (hex-escaped ASCII) | Meaning | Conf. | Source |
|---|---|---|---|---|
| 1 | `\x1b\x04` | Init (ESC 0x04, no ETX) | [M] | R |
| 2 | `!5\x03` | Speed 5 | [M] | R |
| 3 | `FX10\x03` | Force 10 | [M] | R |
| 4 | `FC18\x03` | Firmware blade offset 18 | [M] | R, K |
| 5 | `FY1\x03` | Track enhancing off | [1] | R |
| 6 | `FN0\x03` | Portrait | [M] | R |
| 7 | `TB50,0\x03` | Portrait (TB50 form) | [M] | R |
| 8 | `\\0,0\x03` | Work area upper-left = `0,0`. FlatCraft choice (provisional). | [M] | R |
| 9 | `Z6096,6096\x03` | Work area lower-right = media height, width. FlatCraft choice (provisional). | [M] | R |
| 10 | `L0\x03` | Solid line. FlatCraft choice (provisional). | [M] | R |
| 11 | `FE0,0\x03` | Lift setting 0. FlatCraft choice (provisional). | [M] | R |
| 12 | `FF0,0,0\x03` | Corner setting 0. FlatCraft choice (provisional). | [M] | R |
| 13 | `M200,200\x03` | Move to the first point | [M] | R |
| 14 | `D200,400,400,400,400,200,200,200,200,210\x03` | Cut the other 5 points. At most 16 points per `D`: FlatCraft choice (provisional). | [M] | R |
| 15 | `H\x03` | Home. Also flushes the look-ahead (section 7). Trailing `H` on a completely sent job: FlatCraft rule. | [M] | R |

The complete job as one byte string:

```text
\x1b\x04!5\x03FX10\x03FC18\x03FY1\x03FN0\x03TB50,0\x03\\0,0\x03Z6096,6096\x03L0\x03FE0,0\x03FF0,0,0\x03M200,200\x03D200,400,400,400,400,200,200,200,200,210\x03H\x03
```

Command 8 (`\\0,0`) is a single backslash `0x5c` followed by `0,0`. The job has no `FG`, no `FW` and no
`ESC 0x05`.

### Rules behind these bytes

| Rule | Conf. | Source |
|---|---|---|
| `TB50,0` is included. Rule from the brief: include it only if the sources support it as [M]. The research lists both `FN0` and `TB50,0` in the typical Cameo 2 job, marked [M]. So it stays. Whether Studio sends it is open question 5. | [M] | R |
| No `FG` inside the job bytes, and the safety check refuses it there. The plotter answers `FG`, and nobody reads that answer inside a job: a job file has no reply channel, and over USB the answer would wait in the plotter's reply buffer until the driver's next status question (`driving.md` section 6) reads it as the status. The Cameo3+ and Cameo4+ lists never had `FG`; only the Cameo12 list changed, where `FG` is now allowed in a fragment only (a single query of the connection whose answer is read). | FlatCraft rule | - |
| No `FW` media preset. FlatCraft sets the work area with `\` and `Z` instead. | FlatCraft choice (provisional) | - |
| Work area is `\0,0` and `Z<media height units>,<media width units>`, so media coordinates go to the device without an offset. | FlatCraft choice (provisional) | - |
| `L0`, `FE0,0`, `FF0,0,0` are sent with these fixed values. | FlatCraft choice (provisional) | - |
| `FY1` is sent when track enhancing is off, `FY0` when it is on. It is always sent. `FN0` and `TB50,0` are always sent. The FY on/off meaning is from one source. | FlatCraft choice (provisional); FY meaning [1] | R |
| A path with fewer than 2 points is skipped: nothing is emitted for it, and FlatCraft reports it as left out, never silently. A job with no paths left is an error, never an empty job. | FlatCraft rule | - |
| Each path is one `M` to its first point, then `D` commands with the remaining points, at most 16 points per `D`. A 40-point path gives `M` plus `D` commands with 16, 16 and 7 points. | FlatCraft choice (provisional) | - |
| Every job that is sent completely ends with `H`. The one exception is the feed block on a roll ("The end of a job on a roll" below), switched off until the bench test passed. After a failed or partial write or a cancel, nothing more is sent, not even `H` (section 7, failure stop). | FlatCraft rule, based on the look-ahead quirk [M] | R |
| Valid ranges checked before emitting: speed 1-10, force 1-33, FC 0-100, coordinates 0..media (section 2). Out of range is an error, not a clamp. | speed, force [M]; FC: FlatCraft choice (provisional) | R |
| A `!` may stand between two `D` commands of one path, and before the `M` of a path. Only a job with host compensation (`FC0`) has one after the setup: with `FC18` a `!` inside a run sends the head to the left edge of the mat in the middle of the cut (section 7). Speeds for the points of a path with a firmware or "none" profile are an error before anything is emitted. The bytes are below. | `FC0` and `FC18`: [C]; the refusal: FlatCraft rule | B2 |
| A `!` is sent only where the speed changes, compared with the `!` sent last, also across a lift: each one costs a short hesitation, also when the speed stays the same (section 7). The setup always has the job's speed. So a path that ends slow leaves that speed active for the next `M` and for `H`; whether they then take longer is open question 24. | the hesitation: [C]; the rest: FlatCraft rule | B2 |
| A path has one speed per point, or none (then all of it runs at the job's speed). No speed is above the job's or below the slowest one allowed. Anything else is an error before anything is emitted, not a clamp. | FlatCraft rule | - |
| A `D` holds points of one speed only. The draws are cut at the speed changes first and then into at most 16 points. A point that is left out because it rounds to the point before it takes its speed with it. | FlatCraft rule | - |
| Firmware compensation sends `FC<fc>`. Host compensation and "none" send `FC0`. | [M] | R, K |
| The emitter knows what the points are: tip paths (the blade tip's own path), host-compensated axis paths with an offset, or a host calibration pattern. Tip paths need a firmware or "none" profile. Axis paths and calibration patterns need a host profile, and axis paths must use the profile's own offset (within 1e-9 mm). Any other pair is an error before anything is emitted, so the offset is never compensated twice. | FlatCraft rule | - |
| A host profile needs an offset above 0 and at most 2 mm (a finite number) and a pivot threshold of 0 to 90 degrees. Otherwise the profile is invalid and nothing is emitted. | FlatCraft rule | - |
| Within one path, a point that rounds to the same device `y,x` as the point before it (the `M` point included) is left out: it would only send a zero-length move. A path that has fewer than 2 points left after this is skipped and reported like any short path. Points that already lie on device units are sent unchanged. | FlatCraft rule | - |

### Speeds inside a path, exact bytes

The reference for the test `a_speed_change_splits_the_draw`. The commands are those of the job above; that a `!`
works at these places is from B2 (section 7). Test input: the same device and media, speed 10, force 10, host
compensation (`FC0`), and two paths:

| Path | Points (x, y in mm) | Speed of the move to each point |
|---|---|---|
| 1 | (10,10), (20,10), (29,10), (30,10), (30,20) | 10, 10, 2, 2, 10 |
| 2 | (40,40), (50,40) | 2, 2 |

No cut leads to the first point of a path, so its speed is that of the move after it. The setup is as above with
`!10` and `FC0`. Then:

| Bytes (hex-escaped ASCII) | Meaning |
|---|---|
| `M200,200\x03` | Move to the first point of path 1. The speed is still the `!10` of the setup. |
| `D200,400\x03` | Cut at speed 10 |
| `!2\x03` | Speed 2 from here on |
| `D200,580,200,600\x03` | Cut at speed 2 |
| `!10\x03` | Speed 10 from here on |
| `D400,600\x03` | Cut at speed 10 |
| `!2\x03` | Path 2 begins at speed 2, so the `!` comes before its move |
| `M800,800\x03` | Move to the first point of path 2 |
| `D800,1000\x03` | Cut at speed 2 |
| `H\x03` | Home |

The Cameo3+ and Cameo4+ dialects send their own form of `!` at the same places (section 10).

### The end of a job on a roll

Status: **switched off.** FlatCraft sends `H` on a roll too, until the bench test on the Cameo 2 passed. One
constant in the code (`gpgl::FEED_BLOCK_ON_A_ROLL`) turns the block on.

| Fact | Conf. | Source |
|---|---|---|
| Silhouette Studio has two ends for a job. "Return to Origin": `L0`, `\0,0`, `M0,0`, `FN0`, `TB50,0`. "Feed": `L0`, `\0,0`, `M<end>,<x>`, `SO0`, `FN0`, `TB50,0`. Neither has an `H`. In one capture `<x>` is 0, in another 30, the left edge used there. | [M] | RE |
| `SO` is "set origin": the place of the carriage becomes the new origin. `H` goes home; on the CC100 it also undoes the feed. What `H` does after `SO0` on a Cameo is not known. | [1] | RE |
| On a Portrait 2 (firmware 1.20) the next job started at the end of the last one. | [1] | RE |
| On a Cameo 2 nobody has reported it. The Cameo 2 starts a job where the head stands (section 7, "Head not at home"), and one sender notes that it does not start a job when the head is not parked on the left. | [C] and [1] | B, RE |
| On a Cameo 3 and later: only the code of one sender. It also sends `J0` in the block, Studio's capture has none. | [1] | RE, S 6.7 |

The feed block, in this order, in place of `H`:

| Bytes (hex-escaped ASCII) | Meaning |
|---|---|
| `L0\x03` | Solid line |
| `\\0,0\x03` | Work area upper-left = `0,0` |
| `M<end>,0\x03` | Move to the carriage 0 at the feed `<end>` |
| `SO0\x03` | Set the origin here |
| `FN0\x03` | Portrait |
| `TB50,0\x03` | Portrait (TB50 form) |

| Rule | Conf. |
|---|---|
| `<end>` is the largest feed number of all points of the job, after the mirrors, the scale and the rounding (section 2). So it is never further than the job already was. The carriage is 0. | FlatCraft rule |
| The commands after `SO0` stay: the plotter holds back the last command until the next one comes (section 7), so `SO0` alone at the end could wait there. What waits now is a `TB50,0`, and it moves nothing. | FlatCraft rule, based on the look-ahead [M] |
| A job on a roll still ends with `H` when the next cut has to fit this one: another step of the same job follows and its sheet stays in, or only a part of a job is cut. The caller of the emitter decides that. | FlatCraft rule |
| It also ends with `H` when the person placed the job on the roll by hand ("Start at the origin" off) and the feed is not mirrored. | FlatCraft rule |
| On a mat every job ends with `H`, whatever the caller asks for. | FlatCraft rule |
| A job has exactly one of the two ends: never both, never none. | FlatCraft rule |

The safety check takes the block in every dialect, also while it is switched off, because the jobs of the
bench test go through it. It takes it only as the last six commands of the job, whole and in this order,
only when the rest of the job has no `H`, and only when `<end>` is not below the smallest and not above the
largest feed number of the `M` and `D` before it. On Cameo3+ and Cameo4+ the job must also have `TG0`, the
code of a roll. `SO0` anywhere else is `unrecognised`. The vectors are
`docs/protocol/vectors/roll-end/gpgl-safety.json`.

Example: the job of this section on a roll. The largest feed number is 400, so in place of `H\x03` it ends

```text
L0\x03\\0,0\x03M400,0\x03SO0\x03FN0\x03TB50,0\x03
```

## 10. Cameo3+ and Cameo4+ job sequences, exact bytes

Status: provisional. Nothing in this section was sent to a Cameo 3 or later by FlatCraft yet. Every fact
comes from S sections 6.7 and 6.8, which rest on one sender (inkscape-silhouette, IS-G) and, for the
Cameo4+ order, one Studio capture (S section 6.4). So every row is `[1]` at best.

This section is the reference for the golden tests `cameo3plus_job_bytes_match_section_10` and
`cameo4plus_job_bytes_match_section_10` (`crates/flatcraft-device/tests/emit_dialects.rs`). If code and this
section disagree, this section wins: the implementer stops and reports.

### Dialects

- **Cameo3+** (`GpglDialect::Cameo3Plus`): the Cameo 3. S section 6.7.
- **Cameo4+** (`GpglDialect::Cameo4Plus`): the Cameo 4 line (Cameo 4, 4 Plus, 4 Pro, 5, 5 Plus, Alpha,
  Alpha Plus, Pro MK-II, Portrait 3, 4). S section 6.8.

Both send speed, force and blade offset in the tool argument form (`!<s>,1`, `FX<f>,1`, `FC<p>,1,1`),
always for tool 1. The Cameo12 forms (`!<s>`, `FX<f>`, `FC<p>`) are not part of these dialects.

### Values

| Value | Cameo3+ | Cameo4+ | Conf. | Source |
|---|---|---|---|---|
| Speed `!<s>,1` | 1-10 | 1-30 | Cameo3+ 1-10: [M] (S: two code sources). Cameo4+ 1-30: [1] (one source, IS-G:1178-1181) | S section 4, 9 |
| Force `FX<f>,1` | 1-33 | 1-33, up to 40 when the plotter preset allows it (Alpha models only) | [1] | S section 4, 6.8 (IS-G:1166-1171) |
| Blade offset `FC<p>,1,1` | 0-100 | 0-100 | FlatCraft choice (provisional), as section 3 | S section 4, 9 |
| Mat code `TG<n>` | 0 roll, 1 mat 12x12, 2 mat 12x24, 8 mat 15x15, 9 mat 24x24 (inches) | same | [M] | S section 4 |

The protocol range is the outer limit. The plotter preset's `speed_range` and `force_range` can only narrow
it, never widen it. A force above 33 is allowed only by a preset whose `force_range` goes above 33, and
only Alpha presets do that (FlatCraft rule).

How FlatCraft picks the mat code (FlatCraft rule): a roll sends `TG0`. A mat sends the code of its grid
size in whole inches, width (across the carriage) x height (feed direction), each within 0.1 mm of a whole
inch: 12x12 gives `TG1`, 12x24 `TG2`, 15x15 `TG8`, 24x24 `TG9`. Any other mat is an error before anything
is emitted, so a job never cuts with a wrong mat code. Cameo12 sends no `TG`.

A mat may carry its own `mat_code` (FlatCraft rule, optional, saved with the mat): one of 0, 1, 2, 8, 9.
When it is set, it is the `TG` code and the grid size is not looked at; any other value is an error. A
15 in or 24 in mat uses it, because its grid is only as wide as the machine cuts (for example 372 mm on
a Cameo 4 Plus), which is not the whole 15 in of the mat. Without `mat_code` the grid size gives the code
as above.

### The order

S lists the setup in this order. FlatCraft sends the rows marked "sent"; the others are left out, with the
reason.

| # | Cameo3+ (S 6.7) | Cameo4+ (S 6.8) | FlatCraft | Conf. | Source |
|---|---|---|---|---|---|
| 1 | `ESC 0x04` | same | sent | [M] | S 2.5, 6.7 |
| 2 | `FG`, `TB71`, `FA`, `TC` (queries with replies) | `FG`, `TB71`, `FA` | not sent: a query needs a reply and belongs to the connection, not to the job bytes (as section 9 for `FG`) | [1] | S 6.7 |
| 3 | `TG<mat>` | same | sent | [1] | S 6.7 (IS-G:1036-1069) |
| 4 | `FN0` | same | sent | [1] | S 6.7 |
| 5 | `TB50,0` | same | sent | [1] | S 6.7 |
| 6 | `\0,0` | same | sent | [1] | S 6.7 |
| 7 | `Z<h>,<w>` | same | sent, media height and width in units as section 9 | [1] | S 6.7 |
| 8 | - | `ESC 0x15` tool query | not sent: it needs a reply. The driver may ask it before the job. | [1] | S 6.8 (IS-G:927-941) |
| 9 | `J1` | `J1` on two-holder models only | sent only when the plotter preset has `holders = 2`, on both dialects (FlatCraft choice (provisional)) | [1] | S 6.7, 6.8 (IS-G:1159-1160) |
| 10 | `!<s>,1` | `FX<f>,1` | sent | [1] | S 6.7 (IS-G:1211-1226), 6.8 (IS-G:1165-1181) |
| 11 | `FX<f>,1` | `TJ0` | sent | [1] | same |
| 12 | `FE0,1` | `!<s>,1` | sent | [1] | same; S 6.8 |
| 13 | `FF0,0,1` | `FC0,1,1` | sent | [1] | S 6.7 (IS-G:1240-1250); S 6.8 (IS-G:1185) |
| 14 | `FF0,0,1` | `FE0,1` | sent | [1] | S 6.7; S 6.8 (IS-G:1188-1197) |
| 15 | `FC0,1,1` | `FF0,0,1` | sent | [1] | S 6.7 (IS-G:1258-1264); S 6.8 |
| 16 | `FC<p>,1,1` | `FF0,0,1` | sent | [1] | same |
| 17 | - | `FX<f>,1` again | sent | [1] | S 6.8 (IS-G:1199-1205) |
| 18 | - | `TJ3` | sent | [1] | S 6.8 (IS-G:1199-1205) |
| 19 | - | `FC<p>,1,1` | sent | [1] | S 6.8 (IS-G:1206-1210) |
| 20 | `TF<d>,1` with an AutoBlade | same | not sent: FlatCraft sets no AutoBlade depth yet | [1] | S 6.7, 6.8 (IS-G:1270-1284) |
| 21 | `FY0` only when track enhancing is on, else no `FY` | same | sent as S says; but FlatCraft does not ask for it on Cameo3+ or Cameo4+ (0.3.0, see the section 10 note) | [M] that `FY1` is never sent there | S 4, 6.7, 9 |
| 22 | - | - | `L0`, sent (FlatCraft choice (provisional), as in section 9; S shows `L0` only in the end block) | [M] for the command | S 4 |
| 23 | `M` / `D` | same, plain `D` (no `BE`) | sent, exactly as section 9 | [1] | S 6.5, 6.8 |
| 24 | end `L0`, `\0,0`, `M0,0`, `J0`, `FN0`, `TB50,0` | same | not sent: FlatCraft ends every completely sent job with `H` (FlatCraft rule, section 7), on a roll with the feed block of section 9 once that is switched on. S section 9 keeps `H` too. | [1] | S 6.7, 9 |

Notes:

- `FE0,1`: lift off, tool 1. `FF0,0,1` twice: corner sharpening off (start 0, end 0), tool 1. S gives the
  forms `FE<l>,1`, `FF<s>,0,1`, `FF<s>,<e>,1`; FlatCraft sends 0 for every value, as `FE0,0` and `FF0,0,0`
  on Cameo12. [1] S 4, 6.7
- `FC0,1,1` then `FC<p>,1,1`: the second value `q` is 1 as in Studio and IS-G (S section 9 leaves it open).
  `p` is the firmware blade offset (`FC18` by default), or 0 for host compensation, "none" and a pen, as in
  section 9. With `p` = 0 the job sends `FC0,1,1` twice. [1] S 4, 9
- A speed change inside a path follows the rules of section 9 and is sent as `!<s>,1`. The bench check of these
  rules (B2) was on a Cameo 2, not on these machines. Source: -
- `FY1` is never sent on Cameo3+ or Cameo4+: one sender uses it as an AutoBlade reset there. [1] S 4, 9
- FlatCraft choice (0.3.0): a job asks for track enhancing (`FY0`) only on a Cameo12 plotter. On Cameo3+ and
  Cameo4+ nothing turns it off again (`FY1` is never sent there), so FlatCraft leaves it off there, whatever
  the material says. Source: -
- `TJ0` and `TJ3` are on Cameo4+ only. Their meaning is acceleration (S section 4, [1]). FlatCraft sends
  them with these fixed values.
- Mid-job `TF`, `TC`, `ESC 0x15` and `BE` are never sent. `ESC 0x05` is never part of a job (section 4).
- `FB` and `TB72` are forbidden on every dialect (section 6).

### Test input

FlatCraft choice (provisional), chosen for the golden tests:

- Profile: the built-in File Output (GPGL Cameo 2) preset with its dialect set to Cameo3+ or Cameo4+ and
  `holders = 2`
- Media: its Mat 12x12: physical 304.8 x 330.2 mm (width x height) = `Z6604,6096`, grid 304.8 x 304.8 mm at
  0,0, so `TG1`
- Speed 5, force 10
- Blade offset: firmware, `FC18`
- Track enhancing: off, so no `FY`
- Path (x, y in mm): (10,10), (30,10), (30,30), (10,30), (10,10): a 20 mm square

Points in device units (`y,x`): `200,200`, `200,600`, `600,600`, `600,200`, `200,200`.

### Exact bytes, Cameo3+

| # | Bytes (hex-escaped ASCII) | Meaning | Conf. | Source |
|---|---|---|---|---|
| 1 | `\x1b\x04` | Init | [M] | S |
| 2 | `TG1\x03` | Mat 12x12 | [1] | S |
| 3 | `FN0\x03` | Portrait | [1] | S |
| 4 | `TB50,0\x03` | Portrait (TB50 form) | [1] | S |
| 5 | `\\0,0\x03` | Work area upper-left | [1] | S |
| 6 | `Z6604,6096\x03` | Work area lower-right = media height, width | [1] | S |
| 7 | `J1\x03` | Tool holder 1 (two holders) | [1] | S |
| 8 | `!5,1\x03` | Speed 5, tool 1 | [1] | S |
| 9 | `FX10,1\x03` | Force 10, tool 1 | [1] | S |
| 10 | `FE0,1\x03` | Lift off, tool 1 | [1] | S |
| 11 | `FF0,0,1\x03` | Corner sharpening off, tool 1 | [1] | S |
| 12 | `FF0,0,1\x03` | Corner sharpening off, tool 1 | [1] | S |
| 13 | `FC0,1,1\x03` | Blade offset 0, tool 1 | [1] | S |
| 14 | `FC18,1,1\x03` | Firmware blade offset 18, tool 1 | [1] | S |
| 15 | `L0\x03` | Solid line. FlatCraft choice (provisional). | [M] | S |
| 16 | `M200,200\x03` | Move to the first point | [1] | S, section 9 |
| 17 | `D200,600,600,600,600,200,200,200\x03` | Cut the other 4 points | [1] | S, section 9 |
| 18 | `H\x03` | Home. FlatCraft rule. | [M] | section 7 |

```text
\x1b\x04TG1\x03FN0\x03TB50,0\x03\\0,0\x03Z6604,6096\x03J1\x03!5,1\x03FX10,1\x03FE0,1\x03FF0,0,1\x03FF0,0,1\x03FC0,1,1\x03FC18,1,1\x03L0\x03M200,200\x03D200,600,600,600,600,200,200,200\x03H\x03
```

### Exact bytes, Cameo4+

| # | Bytes (hex-escaped ASCII) | Meaning | Conf. | Source |
|---|---|---|---|---|
| 1 | `\x1b\x04` | Init | [M] | S |
| 2 | `TG1\x03` | Mat 12x12 | [1] | S |
| 3 | `FN0\x03` | Portrait | [1] | S |
| 4 | `TB50,0\x03` | Portrait (TB50 form) | [1] | S |
| 5 | `\\0,0\x03` | Work area upper-left | [1] | S |
| 6 | `Z6604,6096\x03` | Work area lower-right = media height, width | [1] | S |
| 7 | `J1\x03` | Tool holder 1 (two holders) | [1] | S |
| 8 | `FX10,1\x03` | Force 10, tool 1 | [1] | S |
| 9 | `TJ0\x03` | Acceleration 0 | [1] | S |
| 10 | `!5,1\x03` | Speed 5, tool 1 | [1] | S |
| 11 | `FC0,1,1\x03` | Blade offset 0, tool 1 | [1] | S |
| 12 | `FE0,1\x03` | Lift off, tool 1 | [1] | S |
| 13 | `FF0,0,1\x03` | Corner sharpening off, tool 1 | [1] | S |
| 14 | `FF0,0,1\x03` | Corner sharpening off, tool 1 | [1] | S |
| 15 | `FX10,1\x03` | Force 10, tool 1, again | [1] | S |
| 16 | `TJ3\x03` | Acceleration 3 | [1] | S |
| 17 | `FC18,1,1\x03` | Firmware blade offset 18, tool 1 | [1] | S |
| 18 | `L0\x03` | Solid line. FlatCraft choice (provisional). | [M] | S |
| 19 | `M200,200\x03` | Move to the first point | [1] | S, section 9 |
| 20 | `D200,600,600,600,600,200,200,200\x03` | Cut the other 4 points | [1] | S, section 9 |
| 21 | `H\x03` | Home. FlatCraft rule. | [M] | section 7 |

```text
\x1b\x04TG1\x03FN0\x03TB50,0\x03\\0,0\x03Z6604,6096\x03J1\x03FX10,1\x03TJ0\x03!5,1\x03FC0,1,1\x03FE0,1\x03FF0,0,1\x03FF0,0,1\x03FX10,1\x03TJ3\x03FC18,1,1\x03L0\x03M200,200\x03D200,600,600,600,600,200,200,200\x03H\x03
```

### Variants

| Change to the test input | Change to the bytes | Conf. | Source |
|---|---|---|---|
| `holders = 1` | no `J1` row | [1] | S 6.8 |
| `holders` other than 1 or 2 | error, nothing is emitted (FlatCraft rule) | FlatCraft rule | - |
| Track enhancing on | `FY0\x03` right before `L0`. FlatCraft asks for it only on Cameo12 (0.3.0, see the section 10 note), so a Cameo3+ or Cameo4+ job from FlatCraft never has it. | [M] | S 4, 6.7 |
| Host compensation, none or a pen | `FC0,1,1` in place of `FC18,1,1` | [1] | S 4 |
| Roll | `TG0` | [M] | S 4 |
| A mat that is not 12x12, 12x24, 15x15 or 24x24 inches | error, nothing is emitted (FlatCraft rule) | FlatCraft rule | - |

### Safety allowlist (Cameo3+ and Cameo4+)

The safety check (`check_safe_for`) accepts a job of these dialects only when it parses completely as these
tokens, and ends with `H` or, with `TG0`, the feed block of section 9. `<n>` is as in section 9's rules.

- `ESC 0x04` as the very first token only. `ESC 0x05`, `ESC 0x15` and any other ESC byte never.
- `TG0`, `TG1`, `TG2`, `TG8`, `TG9`, `FN0`, `TB50,0`, `\<n>,<n>`, `Z<n>,<n>`, `J1`, `FE0,1`, `FF0,0,1`,
  `FY0`, `L0`, `M<n>,<n>`, `D<n>,<n>[,<n>,<n>...]`, `H`.
- `!<n>,1` with `<n>` in the dialect's speed range, `FX<n>,1` with `<n>` in its force range (1-33, 1-40 on
  Cameo4+), `FC<n>,1,1` with `<n>` 0-100.
- `TJ0` and `TJ3` on Cameo4+ only.

Everything else is refused: the Cameo12 forms (`!5`, `FX10`, `FC18`, `FE0,0`, `FF0,0,0`), `FY1`, any other
`TG`, `J` or `TJ` value, `FG` (a query, never inside a job, section 9) and `FB` and `TB72` (forbidden).
The shared vectors are `docs/protocol/vectors/safety/cameo3plus.json` and `cameo4plus.json`.
