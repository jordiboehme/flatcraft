# Silhouette GPGL: research notes for implementers

Date: 2026-12-14. Status: research, nothing here was tested on hardware by FlatCraft. The tested
baseline is `docs/protocol/gpgl.md` (Cameo 2, dialect Cameo12). This file covers all Silhouette
(and Graphtec Craft ROBO) machines that speak Silhouette-style GPGL. Graphtec CE/FC cutters with
panel-set GP-GL are in `graphtec-gpgl.md`, not here.

Builds on `.superpowers/research/silhouette-graphtec-support.md` (2026-11-24, source key **SGS**).
Facts from that report are not re-derived; they are cited as SGS plus its original source.

## 0. Marks, source types and clean-room note

Confidence marks:

- `[M]` several independent sources agree. A device table copied between projects counts as one
  source. Only a real device report (`lsusb`, `dmesg`, a capture, a cut) is independent.
- `[1]` one source only.
- `[I]` inference by the author of this file.

Source types in section 9: **vendor** (manual, product page), **doc** (Markdown docs of a project),
**issue** (issue or PR text, including user logs), **code** (source of a permissive project, cited as
file:line), **capture** (USB trace written up in a doc or issue), **review** (third-party site).

Clean-room note. `AGENTS.md` line 17 (changed on 2026-12-14, "allowed by Jordi") lets research read
other projects' source to write facts into `docs/protocol/`, never code. This file follows that: it
states facts (IDs, ranges, byte forms, sizes, order of commands) with file:line, and copies or
translates no code. The emitter itself is still written only from `docs/protocol/gpgl.md`.

Code read, with the commit used for line numbers:

| Key | Project, licence | Files | Commit |
|---|---|---|---|
| IS-G, IS-BLE, IS-T, IS-BE | inkscape-silhouette (GPL-2.0) | `silhouette/Graphtec.py`, `silhouette/BLETransport.py`, `silhouette/Transport.py`, `silhouette/beutil.py`, `sendto_silhouette.py` | `bd63aa85` |
| RC-P, RC-H | robocut (GPL-3.0) | `src/Plotter.cpp`, `src/Plotter.h` | master, 2026-12-14 |
| PS | py_silhouette (licence not checked) | `py_silhouette/device.py` | `d0f27fa6` |
| LC | LaserCut (MIT) | `src/Silhouette.java` | master, 2026-12-14 |
| SL | Sillinux (Apache-2.0 / MIT) | `crates/silhouette-driver/src/*.rs`, `docs/ROADMAP.md` | HEAD, 2026-12-14 |
| CC | bob-takuya/cameo-cut (MIT) | `src/gpgl/protocol.py`, `src/device/*.py` | HEAD, 2026-12-14 |

Docs and data read: inkscape-silhouette `Commands.md`, `USERGUIDE.md`, `README.md`,
`docs/cameo4-usbprint-observations.md`, `silhouette-udev.rules`; robocut `README.md`; issue and PR text.

## 1. Models table

Dialects (FlatCraft names): **Cameo12** (no tool argument, no `J`/`TF`/`TG`, speed 1-10),
**Cameo3+** (tool argument on `!`/`FX`/`FC`, `J`, `TF`, `TG`, speed 1-10), **Cameo4+** (Cameo3+ plus speed
1-30, tool query, `TJ`, `BE` used by Studio), **CraftROBO** (Graphtec-made, Cameo12-like, see 1.2).

Status values (one list for all manufacturers):

- **supported**: FlatCraft drives it today. Only the Cameo 2, and only through File Output (USB is M3).
- **planned**: same protocol and known IDs, only a profile or a small dialect step away.
- **possible**: protocol known or very likely, but a capture or a tester is needed first.
- **file export**: no direct drive; FlatCraft hands a file to the vendor's app. (No Silhouette model
  needs this: Silhouette Studio's own file format is closed and every model speaks GPGL.)

The Status column below is the direct-drive status. In the merged list (`compatibility.md`), a
machine that Silhouette Studio drives counts as "supported" today through FlatCraft's Silhouette
Studio export presets (Studio Basic DXF, Studio Designer Edition SVG). Silhouette says Studio
works with all Silhouette machines, the QuicKutz Original and SD included, and with the Graphtec
Craft ROBO CC100 to CC300 series [1] SA-OLD.
- **out**: not doable or not a cutter.

Still-sold column: "yes" means listed on the Silhouette America machine menu or comparison page in
2026 [1] SGS (SA site menu), SA-CMP. "no" means not listed there, so discontinued [I].

### 1.1 Table

| Make | Model (region / other names) | Size variant | Years | Still sold | VID:PID | FG reply | Transport | Dialect | Cut width / length | Speed | Force | Holders, blade | Status | Reason |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Silhouette | Cameo 2 ("the new Silhouette CAMEO", SKU CAMEO-2) | 12 in | 2014 [M] SA-2014, TRY | no | `0b4d:112b` [1] three tables (IS-udev, LC:85, CC:58), no device dump; confirmed on Jordi's unit, gpgl.md source B | `CAMEO 2 V1.60` on Jordi's unit (bench check 2026-12-17, gpgl.md source B). The older tables gave `CAMEO V1.10`, the first Cameo's reply. | USB | Cameo12 | 304 mm wide, 3000 mm long, margins 0 [1] IS-G:223-226; 12 in media, mats 12x12 and 12x24 in, roll 10 ft [M] SA-2014, LC:85, PS:249-252 | 1-10 [M] | 1-33 [M] | 1 holder, ratchet blade [I] CEC | supported | FlatCraft baseline; File Output today, USB in M3. |
| Silhouette | Cameo (1st gen, "original Cameo") | 12 in | 2011 [1] TRY | no | `0b4d:1121` [M] SGS (IS#53 dmesg) | `CAMEO V1.10` [M]; firmware "v1.00" seen [1] IS#388 | USB | Cameo12 | 304 mm wide, 3000 mm long, **left margin 9 mm** (physical), top 1 mm [1] IS-G:219-222; 12 in [M] LC:84, PS:237 | 1-10 [M] IS-G:1212-1215, RC-P:305-308 | 1-33 [M] IS-G:1220-1223, RC-P:309-312 | 1 holder, ratchet blade [I] CEC | planned | Same Cameo12 bytes; new PID and a profile (9 mm left margin, scale error, section 7). |
| Silhouette | Portrait (1st gen) | 8 in | 2012 [1] TRY; sold 2013-2014 [1] SA-2013 | no | `0b4d:1123` [M] usb.ids, IS-udev, LC:87 | `Silhouette V1.10` [1] IS-CMD:334; `Portrait V1.10` [1] IS#32 | USB | Cameo12 | **206 mm** wide, 3000 mm long [M] IS-G:209-210, Studio `Z5910,4120` IS-CMD:433; 8.5 in max [1] PS:175; media 8 in x 10 ft [1] SA-2013 | 1-10 [M] IS-G:1212-1215 | 1-33 [M] IS-G:1220-1223; 30 used [1] IS#32 | 1 holder, ratchet blade [I] CEC | planned | Same Cameo12 bytes (Studio captures in IS-CMD); PID and profile. |
| Silhouette | Portrait 2 | 8 in | 2017 [1] TRY | no | `0b4d:1132` [M] SGS | `Portrait 2 V1.20` [1] SGS (IS-PR#404) | USB; BLE on some units | Cameo12 + `J1`/`TF` for AutoBlade | 203 mm wide, 3000 mm long [1] IS-G:211-212; 8 in [1] PS:188; mat 8x12 in [1] SCRIBD | 1-10 [M] IS-G:1212-1215 | 1-33 [M] IS-G:1220-1223; depth 0-10 [M] IS-G:1276-1277, PS:191-192 | 1 holder; AutoBlade or manual blade [M] | planned | Cameo12 bytes work [M] IS#59, IS#63; AutoBlade depth needs a small `J1`+`TF` step and the `FY1` risk check (1.3). |
| Silhouette | Cameo 3 | 12 in | 2015 [1] TRY | no | `0b4d:112f` [M] SGS (descriptor dump) | `CAMEO 3 V1.50` / `V1.60` [M] SGS | USB, BT | Cameo3+ | 304.8 mm x 3000 mm [1] IS-G:227-230 | 1-10 [M] CC:113, IS-G:1212-1215 | 1-33 [M] CC:113, IS-G:1220-1223 | 2 carriages, AutoBlade Type A | planned | Cameo3+ step: tool argument, `J`, `TF`, `TG`; public captures exist (SGS). |
| Silhouette | Cameo 4 | 12 in | 2019 [I] | no [I] | `0b4d:1137` [M] SGS (SL#1, IS-USBPRINT) | not published | USB, BT | Cameo4+ | 304.8 mm x 3000 mm [1] IS-G:231-234; roll feeder [1] SA | 1-30 [M] IS-G:1178-1181, CC:114 | 1-33 [M] IS-G:1166-1171, CC:114 | 2 carriages, carriage 2 up to 5 kgf | planned | Cameo4+ step; Windows USBPRINT proven on this model. |
| Silhouette | Cameo 4 Plus | 15 in | 2020 [I] | yes | `0b4d:1138` [1] IS-udev, CC:61 (tables) | not published | USB, BT | Cameo4+ | 372 mm ("a bit of a guess") [1] IS-G:235-240; 15 in [1] PS:290; mat `TG8` [M] | 1-30 [M] IS-G:1178-1181 | 1-33 [1] IS-G:1171 | 2 carriages | planned | As Cameo 4 plus a 15 in profile. |
| Silhouette | Cameo 4 Pro | 24 in | 2020 [I] | yes | `0b4d:1139` [1] IS-udev, CC:62 (tables) | not published | USB, BT | Cameo4+ | 600 mm cuttable (Studio margin) [1] IS-G:241-250; 24 in [1] PS:304; mat `TG9` [M] | 1-30 [M] IS-G:1178-1181 | 1-33 [1] IS-G:1171 | 2 carriages | planned | As Cameo 4; inkscape-silhouette "working confirmed". |
| Silhouette | Cameo 5 | 12 in | 2023 [I] | not on the 2026 menu [1] | `0b4d:1140` [M] SGS (lsusb) | firmware `V1.07` [1] SL | USB, BT SPP, BLE | Cameo4+ | 330.2 mm x 3000 mm [1] IS-G:251-253; electrostatic mat [1] SGS | 1-30 [M] CC:115, IS-G:1178-1181 | 1-33 [M] CC:115, IS-G:1171 | 2 carriages | planned | Plain `M`/`D` cut proven by Sillinux (6.5). |
| Silhouette | Cameo 5 Plus | 15 in | 2023 [I] | not on the 2026 menu [1] | `0b4d:1141` [1] three tables (R, CC:64, IS-G:145), no device dump | unknown; BT name `CAMEO 5 PLUS` [1] IS-G:283 | USB, BT | Cameo4+ | 372 mm x 3000 mm [1] IS-G:254-256 | 1-30 [1] IS-G:1178-1181 | 1-33 [1] IS-G:1171 | 2 carriages | possible | PID needs an `lsusb` from a real unit. |
| Silhouette | Cameo 5 Alpha | 12 in | 2025 [I] | yes | `3844:0001` [M] SGS | unknown | USB, BT SPP, BLE | Cameo4+ | 330.2 mm x 3000 mm [1] IS-G:257-259 | 1-30 [1] IS-G:1178-1181 | 1-40 [M] SGS, IS-G:259 | power tools, 4-corner marks | planned | Cameo4+ with VID `0x3844` and force 40; BLE flow verified by IS. |
| Silhouette | Cameo 5 Alpha Plus | 15 in | 2025 [I] | yes | `3844:0002` [1] SGS (live enumeration) | `CAMEO 5 ALPHA PLUS V1.03` [1] SGS | USB, BT | Cameo4+ | 372 mm x 3000 mm [1] IS-G:260-262; powered lid [1] | 1-30 [1] IS-G:1178-1181 | 1-40 [M] IS-G:262 | power tools | planned | As Alpha; "working confirmed" in IS-README. |
| Silhouette | Cameo Pro MK-II | 24 in | 2025 [I] | yes | `0b4d:1146` [M] SGS, IS#362 | firmware V1.09 [1] IS#362 | USB, BT | Cameo4+ | 609 mm x 18290 mm [1] IS-G:217-218 | 1-30 [1] IS-G:1178-1181 | 1-33 [1] IS-G:1171 | 2 carriages, powered carriage 2, heat pen | planned | Cameo4+; heat pen and power tools stay out of scope. |
| Silhouette | Portrait 3 | 8 in | 2019 [I] | no [I] | `0b4d:113a` [M] SGS (lsusb), CC:65 | not observed | USB, BT | Cameo4+, one holder | 203 mm x 18290 mm [1] IS-G:213-214; 8 in [1] PS:200 | 1-30 [1] IS-G:1178-1181 | 1-33 [1] IS-G:1171 | 1 holder, AutoBlade Type B; depth 0-10 [1] PS:203-204 | planned | Cameo4+ without holder choice (SGS). |
| Silhouette | Portrait 4 | 8.5 in | 2023 [I] | yes | `0b4d:113f` [1] IS-udev, CC:66, PS:222 and **`0b4d:113b`** [1] PS:210 (one owner, PS#9) | `Portrait 4 V1.05` [1] IS-G:290; BLE name `Portrait4` | USB, BT | Cameo4+, one holder | 216 mm x 18290 mm [1] IS-G:215-216; 8.5 in, roll feeder [1] SA; mat `TG11` 8.5x12 [M] IS-G:127, SGS | 1-30 [1] IS-G:1178-1181 | 1-33 [1] IS-G:1171 | AutoBlade 2, heat pen | planned | "Portrait 3 with a wider area" (SGS, IS-PR#335); "working confirmed". |
| Silhouette | Curio | 8.5 in flatbed | 2015 [1] TRY | no | `0b4d:112c` [1] LC:83 (tested on a Curio) | `CURIO V1.20` [1] LC:462 | USB | Cameo3+-like [I] | bases 8.5x6 and 8.5x12 in [1] LC:83 | 1-10 [1] LC:167 | 1-33 [1] LC:166 | 2 tools, `J1` left, `J2` right [1] LC:168 | possible | Platform height and emboss tools unknown; needs a capture. |
| Silhouette | Curio 2 | 12x12 in flatbed | 2023 [I] | yes | unknown | unknown | USB, BT [1] SA | unknown | 12x12 in, 20 mm clearance [1] SA, SA-CMP | unknown | unknown | heat pen, emboss, engrave | possible | No PID and no public protocol report. |
| Silhouette | SD (SD 1; Graphtec CC330 rebadged, HP) | about 8 in | 2008-2010 [1] TRY | no | `0b4d:111c` [1] RC changelog 1.0.7, IS-udev, LC:89; robocut names it "Silhouette SD / CC220-30" RC-H:30 | unknown | USB | CraftROBO [I] | no size in IS-G:266; mat 7.4 x 10 in [1] LC:89; vinyl 206 mm [1] HSBNE | 1-10 [1] RC-P:305-308 | 1-33 [1] RC-P:309-312 | 1 holder, ratchet blade [I] CEC | possible | Likely Cameo12 bytes (1.2); needs a tester. |
| Silhouette | SD 2 | about 8 in | unknown | no | `0b4d:111d` [1] IS-udev, LC:90 | unknown | USB | CraftROBO [I] | as SD [1] LC:90 | 1-10 [I] | 1-33 [I] | 1 holder | possible | PID only; nothing else is known about this model. |
| QuicKutz / Silhouette | "Silhouette" original (QuicKutz Silhouette) | about 8 in | 2009 [1] TRY | no | unknown; owner believes it is a CC200 [1] IS#276 | unknown | USB | CraftROBO [I] | unknown | unknown | unknown | 1 holder | possible | Probably a rebadged Craft ROBO; needs an `lsusb`. |
| Xyron | Wishblade | about 8 in [I] | discontinued | no | unknown | unknown | USB | CraftROBO [I] | unknown | unknown | unknown | ratchet blade, Portrait mat [1] SA-OLD | possible | Silhouette lists it with the older QuicKutz and Graphtec models [1] SA-OLD, so probably a rebadged Craft ROBO [I]; Studio support for it is not stated; needs an `lsusb`. Moved here from `other-craft-cutters.md`. |
| Graphtec | Craft ROBO CC100-20 | A4 | 2004 [1] HP | no | unknown | unknown | USB 1.1 [1] CC100-UM | CraftROBO [I] | 200 x 1000 mm max, sheet 210-260 mm [1] CC100-UM | 10-100 mm/s, 10 steps [1] CC100-UM | 150 gf max [1] CC200-PI | 1, blade plunger with colour caps [1] CC100-UM | possible | No PID known; needs a tester. |
| Graphtec | Craft ROBO CC200-20 | A4 | 2007 (manual 1st ed.) [1] CC200-UM | no | `0b4d:110a` [M] usb.ids, IS-udev, LC:91 | unknown | USB 2.0 FS [1] CC200-PI | CraftROBO | 200 x 1000 mm [M] CC200-PI, IS-G:263-264; sheet 210-260 mm [1] CC200-PI | 10-100 mm/s, 10 steps [1] CC200-PI; `!1`-`!10` [1] RC-P:305-308 | 230 gf max [1] CC200-PI | 1, plunger with caps | possible | robocut's author cuts with it daily (RC-README); robocut bytes differ from FlatCraft's (6.3); needs a tester. |
| Graphtec | Craft ROBO CC300-20 ("Craft Robo Lite") | A4 | 2009 (manual 2nd ed.) [1] CC300-UM | no | `0b4d:111a` [1] RC changelog 1.0.9, IS-udev, LC:92 | unknown | USB 2.0 FS [1] CC300-UM | CraftROBO | 200 x 305 mm; carrier sheet always; sheet max 270 mm [1] CC300-UM | 10-70 mm/s, 7 levels [1] CC300-UM | "Thickness" 33 levels [1] CC300-UM | 1, plunger with caps; no mark sensor | possible | Unit size 0.05 mm matches [1]; speed cap 7; needs a tester. |
| Graphtec | Craft ROBO CC330-20 / CC330L-20 | A4 | 2009 [1] CC300-UM | no | unknown; maybe = SD `111c` [I] | unknown | USB 2.0 FS, SD card slot [1] CC300-UM | CraftROBO | 200 x 1000 mm (film only for long), sheet 210-270 mm [1] CC300-UM | 10 levels [1] CC300-UM | 33 levels [1] CC300-UM | 1, plunger with caps; mark sensor | possible | Needs a PID and a tester. |
| Graphtec | Craft ROBO Pro (CE5000-40-CRP) | 15 in roll | 2000s | no | unknown | unknown | USB, RS-232C | GP-GL (CE), panel step size, default 0.1 mm [I] | 375 mm [I] | cm/s | gf | 1, roll cutter | possible | Not Silhouette GPGL; tracked in `graphtec-gpgl.md`. |
| Silhouette | Alta | 3D printer | - | no | n/a | n/a | n/a | not a cutter | n/a | n/a | n/a | n/a | out | FDM 3D printer, not a cutter (SGS). |
| (none) | "Silhouette Joy" | - | - | - | n/a | n/a | n/a | n/a | n/a | n/a | n/a | n/a | out | No such Silhouette product; Joy is a Cricut line (see `cricut.md`). |

Region names: Graphtec sold the desktop cutters as "Craft ROBO" (a German reseller bought them under
that name from 2004 [1] HP; other regions [I]), and the CC330 went to Silhouette America as the
Silhouette SD [1] HP; robocut calls the CC300-20 "Craft
Robo Lite" [1] RC-README. Japanese or European names for the Cameo and Portrait models were not found;
they appear to be sold under the same names [I].

Graphtec's own Craft ROBO download page groups CC100-20, CC200-20, CC300-20 / CC330-20 and the
CE5000-40-CRP under "CraftROBO" [1] GT-CR. The CRP is a CE5000 roll cutter, not a Craft ROBO desktop
cutter in protocol terms [I].

### 1.2 Why the Craft ROBO and SD machines are "possible", not "planned"

For them:

- **Unit size matches:** the CC300-20 / CC330-20 manual gives "Mechanical step size 0.05 mm, Program step
  size 0.05 mm" [1] CC300-UM appendix A. LaserCut uses 508 units per inch for all ten models in its table
  [1] LC:24 (code, but only Curio and Cameo 3 were tested, LC:83, LC:86).
- **Force scale matches:** "Thickness ... 33 levels can be specified" [1] CC300-UM; 33 x 7 gf = 231 gf
  matches the CC200's 230 gf [1] CC200-PI and LaserCut's "value times 7 is grams of force" comment [1]
  LC:122.
- **One driver drives all:** robocut drives CC200, CC300, SD, SD 2, Cameo, Cameo 3 and Portrait with one
  code base, but its author owns only a CC200 [1] RC-README:3-11. inkscape-silhouette lists CC200, CC300,
  SD 1 and SD 2 with no "working confirmed" note [1] IS-README.

Against:

- A CC200-20 failed until the sender stopped sending `FE0` and `TB71` and waiting for the `TB71` reply
  [1] RC#11. In robocut these are RC-P:422 (`FE0`) and RC-P:426-441 (`TB71` with a reply wait, then
  `FA`). The released robocut sends them and its author cuts on a CC200 [1] RC-README, so the failure
  is likely the reply wait on the `develop` branch, not the commands [I]. FlatCraft sends `FE0,0`, never
  `TB71`.
- robocut's CC200 job (the only Craft ROBO job used in practice) differs from FlatCraft's in form: it
  sends `TT`, `FG`, `FW`, `FU`, `FM1`, `TB50,1`, `FO`, then all motion in one command separated by commas
  (`&100,100,100,\0,0,Z<w>,<h>,L0,M..,D..,&1,1,1,TB50,0` ETX), then `FO0` and `H,` [1] RC-P:377-585.
  Its pairs are written as (mirrored across-width value, feed value), the reverse of the Cameo `y,x`
  order unless robocut's frame is rotated (it sends `FN0` and rotates the image, RC-P:417) [1]. So the
  axis order on a Craft ROBO needs a test cut (6.3).
- robocut 1.0.6 switched to integer coordinates because decimals crashed "2nd gen plotter model" [1]
  RC-README changelog. FlatCraft sends integers only, so this is fine [I].
- robocut 1.0.11 added a Cameo transform because "Cameo has high x-coordinates to the left, although the
  head homes at the left side" [1] RC-README. So the axis direction may differ between a CC200 and a
  Cameo. That is a profile item (mirror), not a byte-format change [I].
- Speed on the CC300-20 has only 7 levels. What `!8`-`!10` does there is unknown [1] CC300-UM.
- Nobody has sent the exact FlatCraft job line (`FC18 FY1 FN0 TB50,0 \0,0 Z L0 FE0,0 FF0,0,0`) to any of
  them. `TB50`, `FC`, `FY` and `FF` are not confirmed on Craft ROBO firmware [I].

### 1.3 Portrait 2 blade caveat

- The Portrait 2 accepts Cameo12 setup bytes: inkscape-silhouette keeps it on the non-Cameo3 path and
  users report it "works fine" [M] IS#59, IS#63 (maintainer owns one).
- Without `TF`, the AutoBlade stays at the last depth it was set to. A kiss cut "with depth 1" went
  through the liner because no `TF` was sent [1] IS#403.
- `TF<d>,1` alone moved the blade for about 10 s but landed on the wrong depth (indicator 9, then 6).
  `J1` right before `TF<d>,1` landed on the asked depth on firmware V1.20 [1] IS#403, IS-PR#405.
- `FY1` on the Portrait 2, probably harmless. Sillinux sends `FY1` on a Cameo 5 as "reset the AutoBlade
  (10 clicks)" [1] SL command.rs:105-108. inkscape-silhouette sends `FY1` (track enhancing off) to every
  machine outside the Cameo 3+ line, the Portrait 2 included, and deliberately sends nothing to Cameo 3+
  machines when track enhancing is off [1] IS-G:1290-1297; its default is off [1] IS-G:1071. The IS#403
  reporter ran jobs that each carried `FY1` and found the blade "stays at the depth it was last set to"
  (indicator 9 and 6, not 10) [1] IS#403. So on the Portrait 2 `FY1` most likely means track enhancing,
  as on the Cameo 2 [I]. A one-job check is still in section 8.
- Recommendation: list the Portrait 2 as "planned, use a manual blade or an AutoBlade set by hand", and
  treat `J1`+`TF` as a later Portrait 2 option. Mixing `J1`/`TF<d>,1` with tool-less `!`/`FX` was the
  tested combination in IS#403 (the driver's own setup was Cameo12 style) [1].

### 1.4 Not in the Cameo 2 family (one line each)

- **Cameo 3:** needs the tool argument on `!`/`FX`/`FC`, `J` and `TF` (dual carriage, AutoBlade) [M] SGS.
- **Cameo 4, 4 Plus, 4 Pro, 5, 5 Plus, Pro MK-II:** Cameo4+ (tool argument, speed 1-30, tool query, `TG`
  mat, Studio uses `BE`), dual carriage [M].
- **Cameo 5 Alpha, Alpha Plus:** Cameo4+ plus a new vendor ID `0x3844`, force up to 40 and 4-corner marks
  [M] SGS.
- **Portrait 3, Portrait 4:** Cameo4+ with one holder, AutoBlade Type B, `BE` in Studio [M] SGS.
- **Curio 1 and 2:** flatbed with platform height and two tools; dialect details unknown [1] LC, IS#36.
- **Craft ROBO Pro CE5000-40-CRP:** CE-class GP-GL with panel step size (default 0.1 mm) [1].

## 2. Transport

### 2.1 USB

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Vendor IDs | `0x0b4d` (Graphtec America) for all except Cameo 5 Alpha family `0x3844` | [M] | SGS, IS-udev:1-18, SL udev rule |
| Interface | 0, printer class 7, protocol 2 (bidirectional) | [M] | SGS (Cameo 3 dump, IS#53), SL usb.rs:3-4, CC usb.py:136-139 |
| Endpoints | bulk OUT `0x01`, bulk IN `0x82` | [M] | SGS, LC:41-42, CC protocol.py:70-71, SL transport.rs |
| Packet size | 64 bytes on Cameo 3 (full speed) | [1] | SGS (IS-C3DESC) |
| Linux | `usblp` binds interface 0; detach, claim, reattach on close | [M] | SL usb.rs:3-4, 61-69; CC usb.py:136-139 |
| Write timeout | Long writes block while the device buffer is full; Sillinux uses 30 s | [M] | gpgl.md section 1, SL usb.rs:75 |
| Windows | Device binds `usbprint`. Native access via the USBPRINT interface GUID `{28d78fad-5a12-11d1-ae5b-0000f803a8c2}`, `CreateFileW`, exclusive share mode, overlapped I/O; keep a read pending; Studio must release the device | [1] (Cameo 4) | IS-USBPRINT:14-34 |
| Windows alt. | Replace `usbprint` with WinUSB via Zadig | [M] | RC-README:29, IS-README |
| Reply framing | USB transfer boundaries are not reply boundaries. Buffer, split at `ETX`, keep spaces | [M] | IS-USBPRINT:36-39, gpgl.md |
| Never retransmit | After a partial write or an uncertain timeout, never resend | [M] | IS-USBPRINT:41-44, gpgl.md section 7 |

### 2.2 Chunking and commands per write

| Source | Practice | Model |
|---|---|---|
| Silhouette Studio capture | several commands in one USB packet | Cameo 4 Pro [1] IS-CMD:473-474 |
| LaserCut | batches commands up to 100 bytes per write | all [1] LC:398-402 |
| cameo-cut | 4096-byte chunks | Cameo 5 [1] CC protocol.py:72, usb.py:198-201 |
| Sillinux | one command per USB write; a multi-command transfer "executed only the first move" | Cameo 5 V1.07 [1] SL job.rs:1-8, 47-48; ROADMAP:127 |
| Sillinux | long jobs truncated; one job per element, paced writes | Cameo 5 [1] SL ROADMAP:128 |
| gpgl.md | plain blocking bulk writes, whole job | Cameo 2 [1] |
| inkscape-silhouette | motion split into chunks of at most 1024 bytes, each cut back to end at an ETX, with a wait for status ready (poll every 50 ms, up to 120 s) after each chunk; other writes in 4096-byte pieces | all models it lists, Cameo 5 Alpha "cutting works" [1] IS-G:731-732, 835-855; IS-PR#375 |
| robocut | setup commands one per write; all motion as one comma-separated command | CC200 [1] RC-P:337-585 |

Resolution: multi-command writes work on every model when the sender does not run far ahead of the
device: inkscape-silhouette packs up to 1 KB per write and waits for ready between chunks on all models,
the Cameo 5 Alpha included [1]. Sillinux's "first move only" on a Cameo 5 came without such a wait [I].
For Cameo12 FlatCraft's whole-job write stays (no failure reported). For Cameo4+ use the
inkscape-silhouette pattern (chunks of at most 1 KB ending at ETX, wait for status `0` between them) [I].

### 2.3 Bluetooth Classic (SPP)

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Models | Cameo 3 and newer, Portrait 2 and newer (some units), Curio 2 | [1] | IS-GUIDE:90 |
| Profile | Serial Port Profile over RFCOMM after OS pairing; same GPGL bytes as USB | [M] | IS-GUIDE:92-109, SL bt.rs:1-10 |
| Channel | RFCOMM channel 1 ("works for all known models") | [M] | SL bt.rs:8-19, IS-T:123-124 |
| Names | e.g. `CAMEO 5 ALPHA-000000`; model is told by name, as Studio does | [M] | IS-GUIDE:102, IS-PR#375 |
| macOS | no `AF_BLUETOOTH` RFCOMM socket; use BLE there | [1] | IS-PR#375 |

### 2.4 Bluetooth Low Energy

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Status / control characteristic (indicate) | `61490654-b5b4-458c-a867-9e15bc1471e0` | [M] | CC bluetooth.py:36-37, IS-BLE:42 |
| Read characteristic (indicate, replies) | `8dcf199a-30e7-4bd4-beb6-beb57dca866c` | [M] | CC bluetooth.py:38-39, IS-BLE:41 |
| Write characteristic (GPGL data) | `6d92661d-f429-4d67-929b-28e7a9780912` | [M] | CC bluetooth.py:40-41, IS-BLE:40 |
| Service UUID | `e2088282-4fde-42f9-bb22-6ec3c7ed8f91`; used to pick the device in scan results when advertised, and to check the connected GATT table; the connection is refused if the service is missing | [1] (code; the PR describes live tests on a Cameo 5 Alpha) | IS-BLE:39, 119-143, 368; IS-PR#382 |
| Init | subscribe to indications on control and read characteristics, write `ESC 0x04` to all three characteristics with response, then wait (0.5 s in CC, 1.0 s in IS) | [M] | CC bluetooth.py:188-227, IS-BLE:44-46, 376-383 |
| Writes | 20-byte write-with-response chunks; cameo-cut adds 20 ms between chunks | [M] | CC bluetooth.py:340-373, IS-BLE:45, 431 |
| Back-pressure | the cutter answers ATT error `0x0e` ("Unlikely Error") under load; IS retries the chunk up to 3 times, starting at 0.1 s and growing | [1] | IS-BLE:47-48, 439-448; IS-PR#382 |
| Event routing | movement events (`1`ETX, `0`ETX) come on the status/control characteristic, query and regmark replies on the read characteristic; do not merge the two streams | [1] (live trace, Cameo 5 Alpha) | IS-PR#382 |
| Names | advertised `CAMEO...`, `Portrait2-XXXXXX`; differs from FG | [M] | SGS, IS-GUIDE:124 |
| macOS identity | CoreBluetooth gives a computer-local UUID, not a MAC | [1] | IS-GUIDE:125 |

IS-PR#382 says its roles were cross-checked against cameo-cut, so the two are not fully independent; the
live trace in IS-PR#382 is the independent part.

### 2.5 Framing and control bytes

| Bytes | Meaning | Conf. | Source |
|---|---|---|---|
| `0x03` (ETX) | ends every text command and every reply | [M] | gpgl.md, LC:236, SL command.rs:6, CC protocol.py:17 |
| `ESC 0x04` | init, no ETX, no reply | [M] | IS-CMD:52, LC:431, SL command.rs:28-31 |
| `ESC 0x05` | status query, no ETX; works before init | [M] | IS-CMD:53, 232, LC:482, SL command.rs:33-36 |
| `ESC 0x0b` | firmware query (Cameo 4 Pro, Studio sends it besides `FG`) | [1] | IS-CMD:54-55 |
| `ESC 0x15` (NAK) | tool setup query, Cameo 4 line only (Cameo 4, 4 Plus, 4 Pro, 5, 5 Plus, Alpha, Alpha Plus, Pro MK-II, Portrait 3, 4). Reply: one tool code per holder, comma separated, e.g. `" 2, 5"` (codes in section 5) | [M] | IS-G:183, 927-941; SL command.rs:38-41; gpgl.md |
| `ESC 0x0f` | listed as "Query Tool Setup" in Commands.md; no sender uses it | resolved: a doc slip for `ESC 0x15` [I] | IS-CMD:56 |
| `ESC 0x00 n` | panel key press emulation (1 down, 2 up, 4 right, 8 left, 0 none) | [1] | IS-CMD:347-351 |
| `ESC` alone | cameo-cut sends a lone `ESC` as a stop | [1] | CC cameo.py:286 |

## 3. Units and axes

| Fact | Cameo12 | CraftROBO | Cameo3+/4+ | Conf. | Source |
|---|---|---|---|---|---|
| Unit | 0.05 mm (20/mm, 508/in) | 0.05 mm (CC300/CC330) | 0.05 mm | [M] | gpgl.md, CC300-UM, CC protocol.py:76-81, SL job.rs:130, IS-USBPRINT:57 |
| Pair order | `y,x` | unclear: robocut writes (mirrored across-width, feed) after `FN0` and its own rotation | `y,x` | [M] Cameo; [1] CR | gpgl.md, IS-G:1351-1365, SL command.rs:127-148, IS-USBPRINT:61-62; RC-P:417, 543-557 |
| Origin | media top-left, y down the feed | unknown, maybe mirrored x (1.2) | same; Sillinux calls this "secondary source" | [1] | SL job.rs:132-135, RC-README |
| Decimals | Studio sends two decimals (`M382.10,1256.62`) to a Portrait; every open sender except LaserCut sends integers | crashed a "2nd gen" model; robocut prints integers | Studio sends integers on Cameo 4 Pro | [1] each | IS-CMD:289, 413-443, 492; IS-G:335-348; RC-README 1.0.6, RC-P:532-533 |
| Work area | `\y,x` upper-left, `Zy,x` lower-right | as Cameo12 [I] | same, e.g. `Z12162,12162` for 24x24 | [M] | IS-CMD:283, 433, 488 |

FlatCraft keeps integers on all models: safe everywhere, and robocut's crash report says decimals are
not safe on some Craft ROBO firmware [I].

## 4. Command table

"12" = Cameo12, "CR" = CraftROBO, "3+" = Cameo3+, "4+" = Cameo4+. "?" = not confirmed.

| Command | Syntax | Meaning | Range / values | 12 | CR | 3+ | 4+ | Conf. | Source |
|---|---|---|---|---|---|---|---|---|---|
| Speed | `!s` / `!s,t` | speed, about s cm/s (vendor; see section 9) | 12, 3+, CR: 1-10; 4+: 1-30; CC300: 7 levels | `!s` (also `!s,0` accepted on a Portrait [1] PS:600) | `!s` [1] RC-P:398 | `!s,t` | `!s,t` | [M] | gpgl.md, IS-G:1178-1181, 1212-1218, IS-CMD:57-60, SA-SPEED, CC300-UM, CC:113-115 |
| Force | `FXf` / `FXf,t` | blade force, about 7 gf per step | 1-33; Alpha 1-40 | `FXf` (also `FXf,0` on a Portrait [1] PS:584) | `FXf` [1] RC-P:402 | tool arg | tool arg | [M] | IS-G:1166-1171, 1220-1226; IS-CMD:138; LC:166; PS:47-48 |
| Blade offset | `FCp` / `FCp,q,t` | p = blade offset in units (0.9 mm "blade diameter" gives 18; 0 for a pen); q = 1 unit (0.05 mm) in every open sender except Sillinux | p reported limited to 46 or 47; above that the device keeps its last value | `FCp` | `FC18` / `FC0` [1] RC-P:408 | `FC0,1,1` then `FC18,1,1` | same | [M] form; [1] limit | IS-G:403-405, 1255-1267; IS-CMD:286, 489-491; SL command.rs:112-113 |
| Lift | `FEl` / `FEl,t` | 1 lift at sharp corners, 0 cut paths in one go | 12: `FE0,0`; 4+: `FE0,t` | yes | `FE0` [1] RC-P:422 | yes | yes | [M] | IS-G:407-412, 1313, 1621; IS-CMD:125, 490; SL job.rs:225-227 |
| Corners | `FFs,0,t` then `FFs,e,t` | corner sharpening; s and e in tenths of a millimetre (not units); 0,0 = off | 12: `FF0,0,0`; 3+/4+: `FF1,0,1 FF1,1,1` for 0.1 mm | yes | ? | yes | yes | [M] | IS-G:414-417, 1190-1197; IS-CMD:126, 288, 490 |
| Track enhancing | `FYn` | 12 and CR: `FY0` on, `FY1` off (a Cameo also runs it by itself at force 19 or more, IS-G:1082). 3+/4+: `FY0` on; never send `FY1` (Sillinux uses it there as AutoBlade reset) | 0, 1 | both | both [1] RC-P:413 | `FY0` only | `FY0` only; `FY1` = blade reset [1] | [M] | IS-G:1288-1297; IS-CMD:139, 460-466; SL command.rs:105-108 |
| Page length | `FUh[,w]` | usable length for track enhancing | units | yes | ? | ? | ? | [1] | IS-CMD:135, 460-467 |
| Media | `FWn` | media preset | 100-138, 300 | yes | yes [1] RC-P:394 | not sent | not sent | [M] | IS-G:1129-1133, IS-CMD:137, LC:165 |
| Orientation | `FNn` | 0 portrait, 1 landscape; Sillinux also uses `FN0` as reset | 0, 1 | yes | ? | yes | yes | [M] | IS-CMD:130, SL command.rs:61-64 |
| Orientation 2 | `TB50,n` | 0 portrait, 1 landscape (Studio always sends `TB50,0`) | 0, 1 | yes | `TB50,1` before motion, `TB50,0` after [1] RC-P:524, 571 | yes | yes | [M] | IS-G:1302-1310, IS-CMD:179, 282; SL command.rs:174 |
| Line type | `L0` | solid | 0 | yes | ? | yes | yes | [M] | IS-CMD:152, 307 |
| Move / draw | `My,x`, `Dy,x[,y,x...]` | absolute move / cut | units | yes | yes | yes | yes | [M] | IS-CMD:107, 159; LC:261-271; SL command.rs:142-148 |
| Home | `H` | home the carriage | - | yes | yes | yes | yes (`H` and `OH` on MK-II) | [M] | IS-CMD:143, LC:439, IS#362 |
| Set origin | `SO0` | current point becomes origin | 0 | yes | ? | yes | yes | [M] | IS-CMD:275, 310; SL command.rs:66-69 |
| Feed | `FOn` | feed media | units | yes | ? | ? | ? | [1] | IS-CMD:131, 262 |
| Tool select | `Jn` | 1 left / carriage 1, 2 right; `J0` at job end | 0-2 | no | no | yes | yes | [M] | IS-CMD:147, 489, 493; LC:168; SL job.rs:102 |
| AutoBlade depth | `TFd,1` | blade depth | 1-10 [1] CC:113 | Portrait 2 only, after `J1` | no | yes | yes | [M] | IS-CMD:193, SL command.rs:102-103, IS#403 |
| Mat | `TGn` | 0 none, 1 12x12, 2 12x24, 8 15x15, 9 24x24, 11 8.5x12 (Portrait 4) | - | no | no | yes | yes | [M] | IS-CMD:194-195, CC protocol.py:32-38, SGS (IS-PR#335) |
| Acceleration | `TJa` | replaces old `*` | 0-3 seen | no | no | ? | yes | [1] | IS-CMD:197, 489-490 |
| Mode | `FM1` | unknown, Studio sends it | 0, 1 | ? | ? | ? | yes | [1] | IS-CMD:128-129, 488 |
| Binary draw | `BEn` + bytes | binary-encoded relative draw (blade down), see 4.1 | n = 1, 2, 3 | no | no | no | Studio only; no open sender uses it | [1] | IS-BE:9-43, IS-CMD:99-101, 492 |
| Curves | `BZ`, `Y`, `W`, `)` | GP-GL curves; `BZ1` seen on Pro MK-II | - | ? | ? | ? | `BZ1` | [1] | IS-CMD:103, IS#362 |
| Regmark type | `TB52,n` | 0 "Original, SD" marks, 2 Cameo/Portrait marks | 0, 2 | yes | 0 | 2 | 2 | [1] | IS-CMD:184, IS-USBPRINT:54 |
| Regmark geometry | `TB51,l`, `TB53,w`, `TB55,1`, `TB99` | arm length, stroke width (units), enable | units | yes | ? | yes | yes | [M] | IS-CMD:183-187, IS-USBPRINT:53-57, SL command.rs:179-200 |
| Regmark search | `TB123,h,w,top,left` auto, `TB23,h,w` manual | search, reply after 20-40 s | units | yes | ? | yes | yes | [M] | IS-CMD:191, 253; SL command.rs:208 |
| 4-corner search | `TB124,...` | as TB123, four marks | - | no | no | no | Alpha | [M] | SGS, SL command.rs:216 |
| Optical sensor | `!O1` | sensor on before scan (Pro MK-II, Studio 4) | - | ? | ? | ? | MK-II | [1] weak | IS#362 |
| Calibration read | `TB71`, `FA` | regmark sensor offset (y,x units), carriage/roller factors (0.01 %) | - | yes | `TB71` broke a CC200? | yes | yes | [1] | IS-CMD:340-341, RC#11 |
| Calibration write | `FB...`, `TB72...`, `TB70` | permanent calibration, test cross | **never send** | - | - | - | - | [M] | IS-CMD:116, 190, 391-407; gpgl.md section 6 |
| Home cutter | `TT` | earlier models / Studio versions | - | yes | yes [1] RC-P:377 | ? | ? | [1] | IS-CMD:199, 234 |
| Factor | `&p,q,r` | scale p/r, q/r; robocut wraps motion in `&100,100,100,` ... `&1,1,1,` | - | ? | yes [1] RC-P:536, 571 | ? | ? | [1] | IS-CMD:68-71 |

### 4.1 BE binary relative draw (facts from IS-BE, Studio captures)

Use: Silhouette Studio 4.4 sends `M<y>,<x>` to the start point, then `BE2` and binary data instead of
`D` commands on a Cameo 4 Pro and a Portrait 3 [1] IS-CMD:99-100, 492. No open-source sender emits it,
and plain `M`/`D` cuts on a Cameo 5 (6.5), so FlatCraft does not need it.

Each step is one relative displacement (a, b) in device units, from the current point. The encoder
picks the smallest form that fits both values [1] IS-BE:9-43:

| Form | Value range (each of a, b) | Bytes per step | Packing |
|---|---|---|---|
| `BE1` | -111 to 111 | 2 | N = (a + 112) * 224 + (b + 112) |
| `BE2` | -1675 to 1675 | 3 | N = (a + 1676) * 3352 + (b + 1676) |
| `BE3` | -375481 to 375481 | 5 | N = (a + 375482) * 750964 + (b + 375482) |

N is written in base 224, least significant digit first, using exactly the number of digits in the
table; each digit is sent as the byte (digit + 0x20). So every data byte lies in 0x20..0xFF and can never
be ETX (0x03) or ESC (0x1b) [1] IS-BE:9-43, 48-86 [I for the reason].

Check values from IS-BE:117-158 (written there as hex text of the bytes): (a, b) = (0, 0) gives bytes
`90 90`; (0, 1) gives `91 90`; (1, 0) gives `90 91`; (111, 111) gives `FF FF`; (0, 112) with `BE2` gives
`3C 20 90`; (1675, 1675) gives `5F F0 FF`.

Open: which device axis a and b are (IS-BE names them x, y; the device order elsewhere is y, x), whether
one `BEn` is followed by many steps up to the ETX, and whether the data is raw bytes or the hex text.
IS#362 shows `BE1` followed by raw bytes 0xA3 0x9B ... and then ETX on a Pro MK-II, which points to raw
bytes until ETX [1]. Those 11 bytes decode as BE1 steps of a few units each, which fits draw data
better than a handshake, but 11 is not a whole number of 2-byte steps, so the quote may be cut [I]. A
Cameo 4 capture would settle the framing.

## 5. Status and query replies

All replies are ASCII and end with ETX. Never trim before comparing.

| Query | Reply | Meaning | Models | Conf. | Source |
|---|---|---|---|---|---|
| `ESC 0x05` | `0` | ready | all, CC200 included (robocut checks it) | [M] | IS-CMD:233, IS-G:189-195, RC-P:355-372, CC protocol.py:27, SL command.rs:33 |
| | `1` | moving | all | [M] | same |
| | `2` | no media | all | [M] | same |
| | `3` | paused | Cameo 3, 4 | [M] | IS-USBPRINT:72-74, PS:70, SGS (IS#72) |
| | `4` | after cancel | Cameo 4 | [1] | IS-USBPRINT:72-74 |
| | media sensor instead of motion | some Cameo 5 firmware | [1] | SL ROADMAP:130 |
| `FG` | 17 characters, space padded, e.g. `CAMEO V1.10    `; seen: `CAMEO V1.10`, `Silhouette V1.10`, `Portrait V1.10`, `Portrait 2 V1.20`, `CAMEO 2 V1.60` (Jordi's unit, gpgl.md source B), `CAMEO 3 V1.60`, `Portrait 4 V1.05`, `CAMEO 5 ALPHA PLUS V1.03`, `CURIO V1.20` | firmware | all Silhouette; robocut also queries it on a CC200 (reply not recorded) | [M] | IS-CMD:236, IS-G:289-292, SL command.rs:43, LC:462, RC-P:382, SGS |
| `[` | `    0,    0` | lower-left limit; always 0,0, not a position | Portrait 1, Cameo 5 | [M] | IS-CMD:336, SL command.rs:56-59 |
| `U` | `20320,   3840` (Portrait 1) | upper-right limit; value depends on media, sometimes implausible | Portrait 1, Cameo 5 | [M] that it is unreliable | IS-CMD:337, SL command.rs:48-53 |
| `FQ0` | `    5` (Portrait 1) | maybe speed; LaserCut treats an empty reply as "empty tray" | Portrait 1, Curio | [1] | IS-CMD:338, LC:382-385 |
| `FQ2` | `   17` (Portrait 1) | maybe blade offset | Portrait 1 | [1] | IS-CMD:339 |
| `FQ5` | `    0,    0` then `    0` / `    1` | regmark search result | Cameo | [1] | IS-CMD:255-258 |
| `TB71` | `    0,    4` | regmark sensor offset y,x | Portrait 1 | [1] | IS-CMD:340 |
| `FA` | `    0,    0` | carriage, roller scale | Portrait 1 | [1] | IS-CMD:341 |
| `ESC 0x15` | one code per holder, comma separated, e.g. `" 2, 5"` | 0 empty, 1 ratchet blade, 2 AutoBlade, 3 deep-cut blade, 4 Kraft blade, 5 rotary blade, 7 pen, 255 error | Cameo 4 line | [M] | IS-G:198-205, 927-941; SL command.rs:38 |
| Regmark search | `    0` = found (with spaces); `1` or `-1` = not found | Cameo, Portrait 2 | [M] | gpgl.md, IS#128 |

## 6. Typical job sequences

Shown as commands; each text command is followed by `0x03`. `ESC` lines are raw bytes.

### 6.1 Cameo12 (Cameo 1, 2, Portrait 1; FlatCraft today)

FlatCraft bytes, from gpgl.md section 9:

`1b 04`, `!5`, `FX10`, `FC18`, `FY1`, `FN0`, `TB50,0`, `\0,0`, `Z6096,6096`, `L0`, `FE0,0`, `FF0,0,0`,
`M200,200`, `D200,400,400,400,400,200,200,200,200,210`, `H`.

Silhouette Studio 3.3 on a Portrait, with mat [1] IS-CMD:426-429:

`FN0`, `TB50,0`, `\30,0`, `Z5910,4070`, `FX33`, `!5`, `FC18`, `FE0,0`, `FF0,0,0`, `FY1`, cut
`M.../D...` (two decimals), then end `FX5`, `!10`, `FC18`, `FE0,0`, `FF0,0,0`, `L0`, `\0,0`, `M0,0`,
`FN0`, `TB50,0`.

Differences: Studio sets the upper-left to `\30,0` (1.5 mm) during the cut, ends with `M0,0` (or
`M<end>,0 SO0` for "feed") instead of `H`, and resets force and speed at the end. FlatCraft's `H` end
stays a FlatCraft rule (gpgl.md section 7, one-command look-ahead).

### 6.2 Portrait 2 with AutoBlade (later option)

Cameo12 setup as in 6.1, then `J1`, `TF<d>,1` before the first `M` [1] IS#403. Wait for status `0`
after `TF` (about 10 s of moving) [1] IS#403.

### 6.3 CraftROBO

robocut on a CC200-20 (the job its author uses) [1] RC-P:337-585: `1b 04`, `1b 05` (reply `0` needed),
`TT`, `FG` (reply), `FW<media>`, `!<s>`, `FX<f>`, `FC18` (`FC0` for the pen media 113), `FY1` (or `FY0`
for track enhancing), `FN0`, `FE0`, `TB71` (reply), `FA` (reply), `FU<h>,<w>`, `FM1`, `TB50,1`, `FO<h>`,
then one command `&100,100,100,\0,0,Z<a>,<b>,L0,M<a>,<b>,D<a>,<b>,...,&1,1,1,TB50,0` ETX, then `FO0`,
then `H,` (no ETX). Integers only. See 1.2 for the axis question.

For FlatCraft: use 6.1 unchanged, cap speed at 7 on the CC300-20, and let the first tester confirm the
axis order with an L-shaped test cut [I].

### 6.4 Cameo4+ (Studio 4.4 on a Cameo 4 Pro) [1] IS-CMD:482-493

Queries `FG`, `TI`, `TO`, `TB71`, `FA`, `ESC 0x0b`; then `TG9`, `FN0`, `TB50,0`, `FM1`, `\30,30`,
`Z12162,12162`, `J1`, `FX15,1`, `TJ0`, `!10,1`, `FC0,1,1`, `FE0,1`, `FF1,0,1`, `FF1,1,1`, `FX15,1`,
`TJ3`, `FC18,1,1`, `M301,356`, `BE2` + binary, end `L0`, `\0,0`, `M0,0`, `J0`, `FN0`, `TB50,0`.

### 6.5 Cameo4+ with plain M/D (Sillinux, cut a 20 mm square on a Cameo 5 V1.07) [1] SL job.rs:76-104

`1b 04`, `FN0`, `SO0`, `TG1`, `J1`, `!3,1`, `FX1,1`, `FY1` (blade reset at low force), `TF1,1`, `FX4,1`,
`FC18,18,1`, `FE1,1`, `M200,200`, `D200,600`, `D600,600`, `D600,200`, `D200,200`, `J0`, `FN0`. Each
command in its own USB write. This proves plain `M`/`D` without `BE` on a Cameo 5 [1].

### 6.6 inkscape-silhouette, Cameo12 machines (Cameo 1, 2, Portrait 1, 2, SD, Craft ROBO) [1] IS-G

`1b 04` (IS-G:971), `FG` (reply, IS-G:976), `FW<media>` (IS-G:1133), `!<s>` (1218), `FX<f>` (1226), `FC18`
or `FC0` for a pen (1265-1267), on a Portrait 2 with AutoBlade `J1`, `TF<d>,1` (1279-1282), `FY1` (1297),
`FN0`, `TB50,0` (1310), `FE0,0` (1313), then `\0,0`, `Z<h>,<w>`, `L0`, `FE0,0`, `FF0,0,0` (1617-1623),
`M`/`D` integers in chunks of at most 1 KB (835-855), end `M<bottom>,0`, `SO0` by default or `H` for
"return to start" (1650-1668). No `TB71`, `FA` or `TG` for these machines (1009, 1047-1048).

### 6.7 inkscape-silhouette, Cameo 3 [1] IS-G

`1b 04`, `FG`, `TB71` (reply), `FA` (reply), `TC` (reply, Cameo 3 only) (1009-1026), `TG<mat>`, `FN0`,
`TB50,0`, `\0,0`, `Z<h>,<w>` (1036-1069), `J1` (1159-1160), `!<s>,1`, `FX<f>,1` (1211-1226), `FE<l>,1`,
`FF<s>,0,1`, `FF<s>,<e>,1` (1240-1250), `FC0,1,1`, `FC18,1,1` (1258-1264), `TF<d>,1` if an AutoBlade
(1270-1284), no `FY` unless track enhancing is on, then `M`/`D`, end `L0`, `\0,0`, `M0,0`, `J0`, `FN0`,
`TB50,0` or `M<bottom>,0`, `SO0` (1650-1668).

### 6.8 inkscape-silhouette, Cameo 4 line (Cameo 4, 4 Plus, 4 Pro, 5, 5 Plus, Alpha, Alpha Plus, Pro MK-II, Portrait 3, 4) [1] IS-G

As 6.7 up to `Z` (no `TC`), then `ESC 0x15` tool query (927-941), `J1` only on two-holder models
(1159-1160; not Portrait 3/4, 169), `FX<f>,1`, `TJ0`, `!<s>,1` (1165-1181), `FC0,1,1` (1185), `FE<l>,1`,
`FF<s>,0,1`, `FF<s>,<e>,1` (1188-1197), `FX<f>,1` again, `TJ3` (1199-1205), `FC18,1,1` (1206-1210),
`TF<d>,1` if the tool query reports an AutoBlade or empty holder (1270-1284), then `M`/`D` (no `BE`), end
as 6.7. Force capped at 33, or 40 on the Alpha models (1166-1171); speed 1-30 (1178-1181). This matches
the Studio capture in 6.4 except that `BE` is replaced by `D`.

## 7. Quirks per model

| Model | Quirk | Conf. | Source |
|---|---|---|---|
| Cameo 1 | squares off by about 0.5 mm per axis (scale, not offset), firmware v1.00 | [1] | IS#388 |
| Cameo (robocut) | 24 mm blocked area at the bottom of the paper | [1] | RC-README TODO |
| Cameo 2 | regmark area about 10 mm off to the left | [1] | gpgl.md (#205) |
| Portrait 1 | without a mat, the initial back-and-forth feed pushes an A4 sheet out of the rollers; a 277 mm page length kept it in | [1] | IS#31 |
| Portrait 1 | regmarks: constant offset of about 0.5-1 mm; search offset at least 10 mm | [M] | IS#63, IS#32 |
| Portrait 1 | firmware `U` says 192 mm width, Studio uses up to about 206 mm | [1] | IS-CMD:337, 433 |
| Portrait 2 | regmarks only found with the media loaded further in ("double load"), or the search started 20 mm in; ending a job "below" breaks the next search on the same sheet | [M] | IS#128 (three users) |
| Portrait 2 | AutoBlade depth needs `J1` before `TF`; `TF` alone lands wrong | [1] | IS#403 |
| CC100/CC200 | "Original" regmark type (L marks, no filled square); any dark-on-light mark works | [1] | IS#52, IS#276 |
| CC200 | `FE0` + `TB71` sequence caused an error until removed | [1] | RC#11 |
| CC300-20 | carrier sheet always, no regmark sensor, 7 speed levels | [1] | CC300-UM |
| CC300/CC330 | "Thickness" 31 or more lowers the speed automatically | [1] | CC300-UM 3-10 |
| QuicKutz SD | scale "hugely off" with VinylMaster; cause unknown (owner later replaced the board) | [1] weak | IS#273 |
| Cameo 4 | firmware 1.20 enforces mat width limits | [1] | SGS (IS-PR#408) |
| Cameo 5 | multi-command transfers half executed; long jobs truncated; status reports media sensor | [1] | SL ROADMAP:127-130 |
| Cameo 5 Alpha | experimental -6 mm left margin shifted cuts; removed | [1] | IS-PR#382 |
| Pro MK-II | claimed "handshake" after `BE1` to unlock the sensor; text written with an AI helper, unconfirmed | [1] weak | IS#362 |

## 8. Open questions and what would settle them

1. `FY1` on a Portrait 2: inkscape-silhouette sends it there in every job and no report says the blade
   moved (1.3), so probably harmless. Confirm: a Portrait 2 owner sends the FlatCraft job with the
   AutoBlade at depth 3 and reads the indicator after.
2. Does a Craft ROBO CC200 / CC300 / SD accept the FlatCraft job line? A tester sends 6.1 and reports
   `FG`, `ESC 0x05` replies and the cut. (robocut's CC200 job, 6.3, works with `FE0` and `TB71`, so RC#11
   was most likely the reply wait.)
3. Axis order and direction on the Craft ROBO and SD versus the Cameo: robocut writes (mirrored width,
   feed) pairs on a CC200 (6.3). An L-shaped test cut settles it.
4. What does `!8`-`!10` do on a CC300-20 (7 speed levels)?
5. How is the Craft ROBO "expanded mode" (190 to 200 mm width) switched on?
6. FG replies of SD, SD 2, CC200, CC300, Portrait 3/4, Curio 2.
7. Curio 2 PID, and the Portrait 4 PID (`0x113f` in three tables, `0x113b` from one owner, PS#9;
   maybe two hardware revisions): an `lsusb` from real units. Cameo 5 Plus `0x1141` is now in three
   tables.
8. Closed: tool query is `ESC 0x15` (section 2.5, 5).
9. `FC p,q,t`: what q means (Studio and inkscape-silhouette send 1, Sillinux 18). And the `FC` upper
   limit: inkscape-silhouette says 46-47 (IS-G:1257), gpgl.md allows 0-100. A Cameo 2 test with `FC60`
   followed by `FC18` and a corner cut settles it; FlatCraft's default 18 is far below both.
10. BE: the encoding is now known (4.1). Open only: axis mapping and framing (one `BEn` then many
    steps?). Optional for FlatCraft.
11. BLE: service UUID known (2.4). Open: MTU above 23 bytes (all senders use 20-byte chunks).
12. Does Cameo12 accept decimals (gpgl.md question 14)? Studio captures say yes on a Portrait (IS-CMD);
    confirm on the Cameo 2 capture campaign.
13. What is an "SD 2"? No description found beyond the PID in tables.
14. Closed (device tables read, section 1.1). Still unknown from any table: cutting width of SD, SD 2
    and CC300 (IS-G:265-267 give none), force in gf for the Cameo line.

## 9. Contradictions and gaps

| Fact | Source A says | Source B says | Resolution |
|---|---|---|---|
| Speed unit | LaserCut: speed x 10 = cm/s (LC:121) | CC200/CC100 vendor: 10 mm/s per step (CC100-UM, CC200-PI); Silhouette help: each number = cm/s (SA-SPEED) | Vendor wins: about 1 cm/s per step. LaserCut comment is wrong. |
| Force unit | LaserCut: about 7 gf per step, max about 230 gf (LC:122) | CC200 vendor: 230 gf max (CC200-PI); CC300: 33 levels (CC300-UM) | Agree. Keep "about 7 gf per step" as [M]. |
| `TB50,n` meaning | LaserCut labels `FN0 TB50,0` "Landscape" and `TB50,1` "Portrait" (LC:158-162) | Commands.md: 0 portrait (IS-CMD:179); Studio always sends `TB50,0`; Sillinux same | Studio captures and Sillinux win; LaserCut labels are swapped. gpgl.md agrees. |
| `FY` meaning | Cameo12: `FY0` on, `FY1` off, track enhancing (IS-CMD:139, Studio capture 460-466; gpgl.md; RC-P:413) | Sillinux: `FY1` resets the AutoBlade on a Cameo 5 (SL command.rs:105-108) | Resolved by model: track enhancing on Cameo12/CR/Portrait 2 (IS-G:1290-1297 sends `FY1` there and never to Cameo 3+); on Cameo 3+ never send `FY1`. Code used in practice. |
| Tool query | `ESC 0x0f` (IS-CMD:56, doc) | `ESC 0x15` (IS-G:183, 927-941; SL command.rs:38-41; gpgl.md) | Resolved: `ESC 0x15`, Cameo 4 line only. Code in two senders beats one doc line. |
| Commands per USB write | Studio packs several (IS-CMD:473); LaserCut 100 bytes; IS 1 KB chunks ending at ETX with a wait for ready (IS-G:835-855); gpgl.md whole job | Sillinux: one per write, multi-command half executed on Cameo 5 | Mostly resolved: packing works when paced (IS, used on all models). Cameo12: whole job stays. Cameo4+: IS pattern. Sillinux's failure likely came from no pacing [I]. |
| Job end | gpgl.md: `H` | Studio Cameo12: `... L0 \0,0 M0,0 FN0 TB50,0`, no `H` (IS-CMD:416); Studio Cameo4+: adds `J0` | Keep `H` (FlatCraft rule, look-ahead quirk). Studio's end block is an alternative if `H` misbehaves. |
| Decimals | gpgl.md: decimals seen in other senders [1] | Studio sends two decimals to a Portrait (IS-CMD); LaserCut one decimal; robocut: decimals crashed a 2nd gen model | Decimals work on Portrait/Cameo [1]; not on some Craft ROBO [1]. Integers stay. |
| Portrait 1 FG | `Silhouette V1.10` (IS-CMD:334) | `Portrait V1.10` (IS#32 log) | Both real (different units or firmware) [I]. Match both. |
| Portrait 1 width | `U` = 3840 units = 192 mm (IS-CMD:337) | Studio `Z5910,4120` = 206 mm (IS-CMD:433); IS device table 206 mm (IS-G:209-210); PS 8.5 in max (PS:175); vendor 8 in media | Resolved: 206 mm usable width ([M], capture plus code). `U` is unreliable (SL). |
| Cameo 2 PID `112b` | IS-udev, LaserCut, cameo-cut tables | no device dump anywhere | Still [1] by the table rule. Settled by Jordi's unit (gpgl.md question 1). |
| Cameo 5 Plus PID | R, cameo-cut (CC:64) and IS code (IS-G:145): `0x1141` | IS-udev: no entry | Three tables agree, but no device dump; stays [1]. An `lsusb` settles it. |
| Portrait 4 PID | `0x113f` (IS-udev, CC:66, PS:222) | `0x113b` (PS:210, from one owner, PS#9) | Unresolved; maybe two revisions. Match both. An `lsusb` from a second unit settles it. |
| `FC` range | gpgl.md: 0-100 [1] | IS-G:1257 comment: limited to 46-47, higher values keep the last setting | Unresolved (comment vs FlatCraft limit). Harmless at the default 18. A Cameo 2 test settles it (question 9). |
| Cameo 1 margins | other tables: as Cameo 2 | IS-G:219-222: left 9 mm, top 1 mm on the Cameo 1, 0 on the Cameo 2 | IS code wins (only source with a value) [1]. Profile item. |
| Cameo 4 Pro width | 24 in = 609.6 mm (PS:304, vendor) | 600 mm "as Studio shows" (IS-G:241-250) | Both true: 24 in media, 600 mm cuttable [1]. |
| Craft ROBO axis order | Cameo: `y,x` (gpgl.md, IS, SL) | robocut CC200: (mirrored width, feed) after its own rotation (RC-P:417, 543-557) | Unresolved; a test cut on a Craft ROBO settles it. |
| CC330 speed | CC300-UM table: "10-80 mm/s, 10 levels" | CC300-UM controller text: 10 steps for CC330 | Use 10 levels (two statements agree on the count); the mm/s range is unresolved. |
| CC330L-20 = SD | HP: CC330 became the first SD | no ID or manual link | [I]. A label photo or `lsusb` of a CC330L-20 settles it. |
| Release years | TRY blog: SD 2008-2010, Cameo 2011, Portrait 2012, Cameo 2 2014, Cameo 3 2015, Portrait 2 2017 | Vendor 2014 page confirms the Cameo 2 era only | Only Cameo 2 is [M]; other years [1]. |
| Max cutting force Cameo/Portrait | 210 gf in search summaries of a Cameo manual and a Portrait 2 sheet | the Scribd Portrait 2 page itself did not state force | Not verified; do not publish a gf figure. |
| Cameo 3 speed | cameo-cut: max 10 (CC:113) | IS-G:1212-1215: 1-10 for everything outside the Cameo 4 line | Resolved, [M] (two code sources). |
| FC q value | Studio 4+ and IS: `FC0,1,1`, `FC18,1,1` (IS-CMD:489-491, IS-G:403-405, 1185, 1208) | Sillinux: `FC18,18,1` | Unresolved, both cut. Follow Studio and IS. |
| Pro MK-II "password" | IS#362 (AI-assisted reverse engineering) | IS-PR#363 merged regmarks without it (SGS); the bytes look like BE1 draw data (4.1) | Treat as unconfirmed; probably not a handshake [I]. |
| BE framing | IS-BE test vectors as hex text (IS-BE:113-158) | IS#362 raw bytes after `BE1` until ETX | Unresolved; a Cameo 4 capture settles it. Not needed for FlatCraft. |

## 10. Sources

Fetched or opened in this session (2026-12-14), plus SGS keys reused.

| Key | Type | URL / file |
|---|---|---|
| SGS | doc | `.superpowers/research/silhouette-graphtec-support.md` (its own source list) |
| gpgl.md | doc | `docs/protocol/gpgl.md` |
| LC | code (MIT) | https://raw.githubusercontent.com/wholder/LaserCut/master/src/Silhouette.java (lines cited) |
| SL | code (Apache-2.0/MIT) | https://github.com/racxusdev/Sillinux: `crates/silhouette-driver/src/{command,job,usb,bt,transport}.rs`, `docs/ROADMAP.md`, `packaging/udev/99-silhouette.rules` |
| CC | code (MIT) | https://github.com/bob-takuya/cameo-cut: `src/gpgl/protocol.py`, `src/device/bluetooth.py`, `src/device/usb.py`, `src/device/cameo.py`, `examples/test_square_cutter.gpgl` |
| IS-CMD | doc | https://github.com/fablabnbg/inkscape-silhouette/blob/main/Commands.md |
| IS-G | code (GPL-2.0), facts only | https://github.com/fablabnbg/inkscape-silhouette/blob/bd63aa85efcfdb37e4a62aeb8c2a3b007bcd3025/silhouette/Graphtec.py |
| IS-BE | code (GPL-2.0), facts only | same commit, `silhouette/beutil.py` |
| IS-BLE | code (GPL-2.0), facts only | same commit, `silhouette/BLETransport.py` |
| IS-T | code (GPL-2.0), facts only | same commit, `silhouette/Transport.py` |
| RC-P, RC-H | code (GPL-3.0), facts only | https://github.com/Timmmm/robocut/blob/master/src/Plotter.cpp, `src/Plotter.h` (fetched 2026-12-14) |
| PS | code, facts only | https://github.com/mossblaser/py_silhouette/blob/d0f27fa6a72b93a4665449a212c4085c71d9a97a/py_silhouette/device.py |
| PS#9 | issue | https://github.com/mossblaser/py_silhouette/issues/9 |
| IS-GUIDE | doc | https://github.com/fablabnbg/inkscape-silhouette/blob/main/USERGUIDE.md |
| IS-README | doc | https://github.com/fablabnbg/inkscape-silhouette/blob/main/README.md |
| IS-USBPRINT | doc | https://github.com/fablabnbg/inkscape-silhouette/blob/main/docs/cameo4-usbprint-observations.md |
| IS-udev | data | https://github.com/fablabnbg/inkscape-silhouette/blob/main/silhouette-udev.rules |
| IS#n | issue | https://github.com/fablabnbg/inkscape-silhouette/issues/n for n = 31, 32, 50, 52, 59, 63, 128, 273, 276, 327, 362, 388, 403 |
| IS-PR#n | issue | https://github.com/fablabnbg/inkscape-silhouette/pull/n for n = 375, 382, 404, 405 |
| RC-README | doc | https://github.com/Timmmm/robocut/blob/master/README.md |
| RC#n | issue | https://github.com/Timmmm/robocut/issues/11, /18 |
| usb.ids | data | http://www.linux-usb.org/usb.ids |
| CC100-UM | vendor | http://www.graphteccorp.com/support/manuals/craftrobo/CC100m-UM-152.pdf (via web.archive.org, 2012) |
| CC200-UM | vendor | http://www.graphteccorp.com/support/manuals/craftrobo/CC200m-UM-152.pdf (via web.archive.org, 2013; spec appendix did not extract) |
| CC300-UM | vendor | http://www.graphteccorp.com/support/manuals/craftrobo/CC300m-UM-151.pdf (via web.archive.org, 2011) |
| CC300-QAG | vendor | https://manualzilla.com/doc/5844287/cutting-. (CC300/CC330 Quick Application Guide) |
| CC200-PI | vendor | https://www.slideshare.net/slideshow/cc20020productintroductioneu/2620336 |
| GT-CR | vendor | http://www.graphteccorp.com/support/software/craftrobo.html (via web.archive.org, 2012) |
| SA-2014 | vendor | http://www.silhouetteamerica.com/shop/machines/cameo (via web.archive.org, 2014) |
| SA-2013 | vendor | http://www.silhouetteamerica.com/shop/machines/portrait (via web.archive.org, 2013) |
| SA-SPEED | vendor | https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000206256 |
| SA-CMP | vendor | https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000208578-cutting-machine-comparison |
| SA-OLD | vendor | https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000206190-older-machine-models ("Older Machine Models", modified 2026-09-23, read 2026-12-14) |
| SCRIBD | vendor copy | https://www.scribd.com/document/737436464/Portrait-Specifications |
| HP | review | https://www.hobbyplotter.de/allgemein/wir-sagen-danke-denn-durch-eure-hilfe-wurden-wir-von-silhouette-america-ausgezeichnet/ |
| TRY | review | https://tryit-likeit.com/history-of-silhouette/ |
| HSBNE | wiki | https://wiki.hsbne.org/tools/craftpunk/silhouette_sd |
| MIT | wiki | https://fab.cba.mit.edu/classes/863.09/people/hannah/craftrobo.html |
| S101 | forum | https://signs101.com/threads/slow-down-cutter-craft-robo-200cc.59326/ |
| MAKE | review | https://makezine.com/article/digital-fabrication/machining/review-small-and-affordable-silhouette-portrait-vinyl-cutter/, https://makezine.com/2011/06/21/tool-review-silhouette-electronic-cutter/ |
| INK-WIKI | wiki | https://wiki.inkscape.org/wiki/CraftROBO |

Seen only as search summaries, not read (not used for [1] marks): CEC (craft-e-corner blades blog,
ratchet blade stock on SD/Cameo 1-2/Portrait), SSB-2017 (silhouetteschoolblog Portrait 2), P3-SPEC
(Portrait 3 spec PDF), CE5000-UM, manuals.online Cameo manual (210 gf). Marks that cite CEC are
therefore weak and should read [I] until a page is opened.

Tried and failed: manualmachine.com, manuals.online (403), several freshdesk articles (404), scribd
Craft ROBO brochure (410), elmhurstpubliclibrary.org Cameo manual (blocked).
