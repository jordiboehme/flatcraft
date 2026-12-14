# Graphtec GP-GL: research notes for implementers

Date: 2026-12-14. Status: research. Nothing here was tested on hardware by FlatCraft. The tested
baseline is `docs/protocol/gpgl.md` (Silhouette Cameo 2, dialect Cameo12). Silhouette and small
Craft ROBO machines are in `silhouette-gpgl.md`. HP-GL in general is in the HP-GL research file;
this file only notes Graphtec's HP-GL emulation where it matters for a GP-GL driver.

Scope: the full GP-GL of Graphtec's professional cutters (CE, FC, CE LITE, Craft ROBO Pro) and
their pen plotter ancestors, and other brands that sell Graphtec-made machines.

Builds on `.superpowers/research/silhouette-graphtec-support.md` (2026-11-24, source key **SGS**).
Facts from that report are cited as SGS plus its original source and were not re-derived unless a
row says so.

## 0. Marks, sources and clean-room log

Confidence marks:

- `[M]` several independent sources agree. Copies of one document (for example two transcriptions
  of the same Graphtec SDK) count as one source. A real-device report is independent.
- `[1]` one source only.
- `[I]` inference by the author of this file.

Source kinds (section 9): **vendor** (Graphtec manual or reference), **vendor-copy** (a third
party's transcription of a Graphtec document), **device** (a person's report from a real machine:
capture, measurement, cut), **code** (source of another project, cited as file:line, facts only),
**doc** (Markdown docs of a project), **review** (forum, shop, blog).

Clean-room log:

- Jordi's ruling: research may read other projects' source (robocut, Inkcut, inkscape-silhouette,
  Inkscape's `plotter.py` and others) to write facts into `docs/protocol/` with their source, never
  code (`AGENTS.md` line 17, 2026-12-14; first recorded in the Crystalline engram
  `projects/flatcraft/flatcraft-clean-room---research-may-read-other-projects-code` on 2026-11-24).
  The emitter writers still work only from our own docs. No code was copied into this file. The
  files read are listed below with their source keys.
- **Read as code (facts only):**
  - robocut `src/Plotter.cpp` lines 300-380 (GPL-3.0) on GitHub `Timmmm/robocut`: only for the
    status reply comment at :341-343 and the `TT` send at :377.
  - python-graphtec `graphtec/constants.py`, `graphtec/protocol.py` (MIT, commit 46952c1).
  - atelierduverdier/graphtec-ce6000 `arms.py`, `conditions.py`, `etat_machine.py` (GPL-3.0, commit
    511deaf): only command strings in lines listed in the rows.
  - Fieldkit open-graphtec-server `server/app/converters/pdf_to_gpgl.py` (MIT), graphtec-sender
    `gtsend.py` (no licence file): port and unit constants only.
- **Not opened in this pass:** inkscape-silhouette, Inkcut, py_silhouette, bCNC, potrace source. Graphtec
  firmware binaries (the atelierduverdier notes describe one; we only read their notes).
- The Graphtec SDK documents (marked "Graphtec Confidential" in their header) were not obtained from
  Graphtec. We only read a public third-party transcription (python-graphtec `docs/sdk`). Facts from
  it are cited as **SDK** and treated as vendor-copy: one source, provisional.

### Source keys (full URLs in section 9)

| Key | What | Kind |
|---|---|---|
| G-MP | Graphtec MP4000 series Command Set Reference Manual, 8th ed., 1990-08-01 (scan, OCR by us; page = PDF page) | vendor |
| G-T08 | Graphtec "The GP-GL command list" support table for Craft ROBO Pro S, CE5000-60, CE5000-120 (PDF made 2008-05-26, sent by Graphtec support in 2011) | vendor |
| G-FC2 | Graphtec GP-GL Command Set Reference Manual FC2169-UM-353 (FC2100/FC3100), transcription | vendor-copy |
| SDK | Graphtec CE/FC SDK: "CE8000 Command Specification 2nd" part 2 and "FAQs about SDK" rev 1.02 (2024-10-28), transcription | vendor-copy |
| CE6-UM | CE6000 series user manual CE6000-UM-251 | vendor |
| CE7-UM | CE7000 series user manual | vendor |
| CEL-UM | CE LITE-50 user manual CELITE-50-UM-151 rev 2 | vendor |
| FC86-UM | FC8600 user manual FC8600-UM-151 | vendor |
| CE6AP-UM | CE6000-120AP user manual CE60AP-UM-153 | vendor |
| DIM | dim13, "GP-GL on the Graphtec CC100" (firmware 2.30, reverse engineered) | device |
| ADV | atelierduverdier/graphtec-ce6000 README and notes (CE6000-60, firmware V2.70, Linux) | device |
| PYG | go-wombat/python-graphtec (TCP driver for CE6000/7000/8000, FC9000) | code |
| FKS | Fieldkit-Print/open-graphtec-server (Data Link server, tested against a fake cutter) | code/doc |
| GTS | andyy1706/graphtec-sender (HP-GL over TCP to CE8000/CE8600) | code/doc |
| VCUT | dev-eber/vectorcut `docs/plugin-api.md` and issue #1 (CE6000-60, Windows) | doc |
| RC | Timmmm/robocut `src/Plotter.cpp` | code |
| DC | DriversCloud list of Graphtec America printer hardware IDs | review |
| UIDS | linux-usb.org `usb.ids` | review |
| FCG | FlatCraft `docs/protocol/gpgl.md` (Silhouette Cameo 2 dialect) | doc |
| SGS | FlatCraft earlier support research (CE7-UM, CE6-UM, CEL-UM, REV = revspace.nl wiki) | doc |
| S101 | Signs101 thread on VinylMaster with Vinyl Express Q160, only as quoted in ADV `notes/protocole_arms.md`:666-668 | review |

## 1. Models table

Status values (shared list for all manufacturers):

- **supported**: FlatCraft drives it today. None in this file.
- **planned**: protocol documented well enough, only a profile or a dialect step away. None in this
  file: for every CE/FC machine the force command, the status query and unit discovery are still
  open (section 7).
- **possible**: protocol known, but a capture or a tester is needed.
- **file export**: no direct drive; FlatCraft hands a file to the vendor's app or to the machine's
  USB stick port.
- **out**: not doable or not a cutter.

Column notes:

- Step: GP-GL step size set on the panel. "0.1/0.05/0.025/0.01" means all four exist.
- Speed: cm/s as the vendor lists it, then the `!` command values where a source gives them.
  `!l` with l = 1-10 is a fraction of the maximum; l = 101-1xx is (l - 100) cm/s [M] G-T08, G-MP p061-062.
- Force: gf, then step count. On classic GP-GL the force command is `*a,f` (see section 4).
- ARMS: Graphtec's registration mark sensor (Advanced Registration Mark Sensing System).
- Years are approximate unless a source is given; they are [I] from manual editions and shop listings.

| Make | Model (region / other names) | Width variants | Years | VID:PID | Transports | Command set | Step (mm) | Cut width | Speed | Force | Tools | ARMS | Status | Reason |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Graphtec | MP4100, MP4200, MP4300, MP4400 pen plotters | A3 to A1 [I] | ~1988-1990 [1] G-MP p199 (8th ed. 1990) | none (no USB) | RS-232C, GP-IB, Centronics [1] G-MP p094, p106-118 | GP-GL; HP-GL emulation by DIP switch [1] G-MP p107 | GDU 0.1 or 0.025 by DIP switch [1] G-MP p004 | - | 50-500 mm/s (MP4100/4200), up to 640 mm/s (MP4300/4400); `!1-10`, `!100-150` / `!100-164` [1] G-MP p061-062 | pen pressure only | 8 pens | no | out | pen plotter, not a cutter |
| Graphtec | FC2100-50/-60A/-90A/-120, FC3100-120 (Cutting Pro) | 50 to 120 cm class | 1990s [I] | none known | RS-232C [I], Centronics [I] | GP-GL, HP-GL emulation [1] G-FC2 | UU 0.1/0.05/0.025/0.01; PU 0.1 or 0.025 [1] G-FC2 | unknown | `!0-10` only [1] G-FC2 | `*a,f`: a 1-6, f 1-31 [1] G-FC2 | cutter, pen, 4 conditions | no [I] | possible | protocol documented (G-FC2) but serial only and no tester |
| Graphtec | FC2200, FC2250 series | -60, -120 [I] | 1990s [I]; FC2250 user manual exists [1] review (manualzz) | none known | RS-232C, Centronics [I] | GP-GL, HP-GL [I] | unknown | unknown | unknown | unknown | cutter, pen | no [I] | possible | likely same GP-GL as FC2100 [I]; nobody to test |
| Graphtec | FC4100, FC4200, FC4210 series | -50 to -130 [I] | late 1990s-2000s [I]; FC4100 user manual exists [1] review (scribd) | none known | RS-232C, parallel, USB on later ones [I] | GP-GL, HP-GL [I] | 0.1/0.05/0.025/0.01 [I] | unknown | unknown | unknown | cutter, pen | some [I] | possible | serial/parallel transport needed, no manual read |
| Graphtec | FC5100, FC7000 series | -75, -100, -130 [I] | 2000s [I]; both in SignWarehouse end-of-life bulletin [1] review | unknown | RS-232C, USB [I] | GP-GL, HP-GL [I] | 0.1/0.05/0.025/0.01 [I] | unknown | unknown | up to 600 gf for FC7000 [1] review (Signs101) | cutter, pen | yes [I] | possible | no manual read, no tester |
| Graphtec | FC8000 series | -60, -75, -100, -130, -160 [I] | ~2009-2014 [I]; user manual exists [1] review (squarespace copy) | unknown | USB, LAN, RS-232C [I] | GP-GL, HP-GL, auto switching [1] Graphtec support mail in G-T08 post | 0.1/0.05/0.025/0.01 [I] | unknown | unknown | unknown | cutter, pen, pouncing [I] | yes | possible | same family as FC8600 [I]; no tester |
| Graphtec | FC8600 series | -60, -75, -100, -130, -160 | ~2014-2019 [I] | unknown | USB 2.0 FS, Ethernet 10/100, RS-232C, auto switching [1] FC86-UM 15-2 | GP-GL, HP-GL [1] FC86-UM | 0.1/0.05/0.025/0.01 [1] FC86-UM | max 610 to 1626 mm (expanded) [1] FC86-UM | 1-10, 15-60 step 5, 70, 80, 90, 100, 105 cm/s; max 148.5 cm/s at 45 deg [1] FC86-UM | 20-600 gf, 48 steps [1] FC86-UM | 1 tool, 2-pen option, pouncing tool [1] FC86-UM | yes [I] | possible | LAN on port 9100 likely (SDK covers FC) [I]; force over 38 needs the right command |
| Graphtec | FC9000 series | -75, -100, -140, -160 [I] | 2019- [I] | unknown | USB, LAN (port 9100) [1] PYG `_configs/models.json` | GP-GL, HP-GL [I] | 0.1/0.05/0.025/0.01 [I] | 720 mm (-75), 1370 mm (-140) [1] PYG | 10-1000 mm/s [1] PYG | unknown | tangential emulation, pouncing [I] | yes | possible | SDK-era machine, TCP driver exists (PYG) but untested by us |
| Graphtec | CE3000 series, CE3000Mk2 | -40, -60, -120, -120AP; Mk2 -60, -120 | ~2002-2007 [I] | unknown; Windows ID `USBPRINT\GRAPHTECCE30004A31`, `...CE3000MK25D58` [1] DC | USB printer class [1] DC, RS-232C [I] | GP-GL, HP-GL [I] | 0.1/0.05/0.025/0.01 [I] | unknown | unknown | unknown | 1 tool | no [I] | possible | USB printer class like the CE6000 [I]; no manual read |
| Graphtec | Craft ROBO Pro (CE3000-40-CRP per DC; others say CE5000-40-CRP, see 7.9) | 15 inch | ~2006-2008 [I] | unknown; `USBPRINT\GRAPHTECCE3000-40-CRFED3` [1] DC | USB printer class [1] DC | GP-GL, HP-GL; language set on the panel [1] Graphtec support mail in G-T08 post | unknown | ~375 mm [I] | max 40 cm/s [I] | max 300 gf [1] review (screenprintingmag) | 1 tool | yes [I] | possible | close to CE5000-40-CRP [I] |
| Graphtec | Craft ROBO Pro S / Craft ROBO Pro (CE5000-40-CRP) | 15 inch | ~2008-2011 [I] | unknown; `USBPRINT\GRAPHTECCE5000-40-CRCECC` [1] DC | USB printer class [1] DC, RS-232C [I] | GP-GL, HP-GL, panel selected [1] G-T08 post | unknown | ~375 mm [I] | max 40 cm/s; `!1-10`, `!101-140` [1] G-T08 | `*a,f`: a 1-3, f 1-31 [1] G-T08 | 1 tool | yes [I] | possible | official command table exists (G-T08); no tester, units unknown |
| Graphtec | CE5000 series | -40, -60, -120, -120AP | ~2007-2011 [I] | unknown; `USBPRINT\GRAPHTECCE5000C231`, `...CE5000-120AP5299` [1] DC | USB printer class [1] DC, RS-232C [I] | GP-GL, HP-GL, panel selected [1] G-T08 post | 0.1/0.05/0.025/0.01 [I] | unknown | `!1-10`, `!101-160` [1] G-T08 | `*a,f`: -60 a 1-3, f 1-31; -120 a 1-2, f 1-38 [1] G-T08 | 1 tool | yes [I] | possible | official command table exists (G-T08); no tester |
| Graphtec | CE6000 series ("E-Class" in US shops [1] review (Adorama)) | -40, -60, -120, -120AMO, -120AP | ~2011-2016 [I] | CE6000-60: `0b4d:1122` [M] ADV `graphtec-usb.xml`:3-4 + ADV README:422, VCUT issue #1 (`agent/src/main.rs`:28-29). Others unknown. | USB 2.0 FS printer class, RS-232C [M] CE6-UM 1-2, ADV | GP-GL, HP-GL, AUTO [M] CE6-UM, ADV | 0.1/0.05/0.025/0.01, default 0.100 [M] CE6-UM 1-2, ADV dump | 375 / 603 / 1213 mm x 50 m [1] CE6-UM | 1-10, 15-60 step 5 (+64 on -60, +71 on -120) cm/s [1] CE6-UM | -40: 20-300 gf, 31 steps; -60/-120: 20-450 gf, 38 steps [1] CE6-UM | 1 pen/cutter (AP: 2) [1] CE6-UM | yes [M] ADV, SGS | possible | best documented CE (real-device reports); GP-GL force/speed path still unproven |
| Graphtec | CE6000 Plus series | -40 Plus, -60 Plus, -120 Plus | ~2016-2019 [I] | unknown (maybe `0b4d:1122` too [I]) | USB, RS-232C [I] | GP-GL, HP-GL [I] | 0.1/0.05/0.025/0.01 [I] | as CE6000 [I] | as CE6000 [I] | as CE6000 [I] | 1 tool | yes | possible | manual CE6000-UM-154 not downloadable (got HTML); assumed same as CE6000 [I] |
| Graphtec | CE7000 series (also sold as "Plus" bundles) | -40, -60, -130, -160 | ~2018-2023 [I]; replaced the CE6000 and was replaced by the CE8000 [1] review (Swing Design) | unknown | USB 2.0 FS, Ethernet 10BASE-T/100BASE-TX, RS-232C (optional by region) [1] CE7-UM A-3 | GP-GL, HP-GL; panel or auto switching [1] CE7-UM A-3 | 0.1/0.05/0.025/0.01, default 0.100 [M] CE7-UM, SGS | 375 / 603 / 1270 / 1524 mm x 50 m [1] CE7-UM | 1-10, 15-60 step 5 (+64 on -60; 65, 70, 71 on -130/-160) cm/s [1] CE7-UM | max 450 gf [1] CE7-UM | 1 tool | yes [1] CE7-UM ch. 5 | possible | LAN and USB both; Simple mode disables LAN, RS-232C and ARMS [1] CE7-UM 2-63 |
| Graphtec | CE8000 series (also "Plus" bundles) | -40, -60, -130 | ~2022- [I] | unknown | USB, LAN TCP 9100 [M] SDK FAQ Q2-1, GTS, PYG | GP-GL, HP-GL, AUTO; settable by `TC1007,1` [1] SDK 6.6.1 | 0.1/0.05/0.025/0.01, default 0.100 [1] SDK 6.6.4 | 395 / 595 / 1300 mm [1] PYG | 10-600 / 640 / 710 mm/s by `TC1002,3` [1] SDK 6.2.3 | force 1-38 by `TC1002,4` [1] SDK 6.2.4 | CB09U, CB15U, CB09U-K60, pen, other [1] SDK 6.2.2 | yes | possible | most open documentation (SDK, TCP drivers); no tester |
| Graphtec | CE LITE-50 | 50 cm (20 inch) | ~2014-2020, discontinued [1] SGS | unknown | USB 2.0 FS only, plus USB stick port [1] CEL-UM | GP-GL, HP-GL, AUTO (default AUTO) [1] CEL-UM 5-25 | 0.1/0.05/0.025/0.01, default 0.100 [1] CEL-UM, SGS | 498 mm x 3 m [1] SGS (CEL-UM) | up to 50 cm/s, 18 levels [1] SGS (CEL-UM) | max 210 gf, 26 levels [1] SGS (CEL-UM) | 1 tool | yes (ARMS 7.0, 4 point) [1] SGS | possible | USB only, no tester; it also reads GP-GL `.plt` files from a USB stick [1] CEL-UM 4-4, a later file path |
| Graphtec | FCX4000 flatbed (an FCX2000 is said to exist [I]) | several bed sizes | 2010s- [I]; FCX4000-UM-156 [1] vendor | unknown | USB, LAN [I] | GP-GL [I] | unknown | flatbed | unknown | unknown | tangential knife, crease, pen [I] | yes [I] | possible | tool commands unknown; flatbed media handling differs [I] |
| SignWarehouse | Vinyl Express Q-series (Q60, Q75, Q100, Q130, Q160), Qe60 | 60 to 160 cm | 2000s-2010s [I] | unknown | USB, RS-232C [I] | GP-GL [1] S101 (VinylMaster sends `TC1007,4,20` and `TB` strings to a Q160) | 0.1 when set by `TC1007,4,20` [1] S101 | unknown | unknown | ~300 gf [1] review (Signs101: "scaled-down FC7000") | 1 tool | yes [1] S101 | possible | Graphtec-made per forum posts only |

Notes:

- Not in this table on purpose: Craft ROBO CC100/CC200/CC300/CC330, Silhouette SD/SD 2 and the Xyron
  Wishblade are in `silhouette-gpgl.md` (Silhouette-style GPGL). Siser Juliet and Romeo are often
  filed under Graphtec by retailers, but no source shows a Graphtec origin or GP-GL; they are in
  `other-craft-cutters.md`. Canon-branded "24 inch Graphtec cutter" bundles are CE
  machines; use the CE row. Ioline, Mutoh and Vinyl Express R-series are unclassified: no source shows
  GP-GL or a Graphtec origin (likely the HP-GL file; see 8.12). A CE2000 series is believed to exist [I]
  but no source was found.
- Only one Graphtec professional cutter has a known USB ID: CE6000-60 = `0b4d:1122`. It sits between
  Cameo 1 (`0x1121`) and Portrait 1 (`0x1123`). A driver that routes by VID `0x0b4d` alone would treat a
  CE6000 as a Silhouette and cut at the wrong size (Silhouette unit 0.05 mm, CE default 0.1 mm: twice the
  size) [I]. FlatCraft must route by (VID, PID) and treat unknown `0b4d` PIDs as unknown.
- The Windows hardware IDs in DC (`USBPRINT\GRAPHTEC<model><hash>`) mean these machines report an IEEE 1284
  device ID with manufacturer "Graphtec" and the model name, and bind to Windows' "USB printing support"
  [I], which matches the SDK FAQ (Q1-3) and the CC100 device ID string `MANUFACTURER:Graphtec;MODEL:CC100-20;CLASS:PRINTER;` [1] DIM.

## 2. Transport

### 2.1 USB

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Class | USB printer class, bidirectional | [M] | ADV README:422 (CE6000-60), DIM (CC100), DC (Windows IDs) |
| Speed | USB 2.0 full speed | [M] | CE6-UM 1-2, CE7-UM A-3, CEL-UM, FC86-UM |
| Endpoints (CE6000-60) | OUT EP1 with wMaxPacketSize 8, IN EP2 with 64 | [1] | ADV README:424 |
| Endpoints (CC100) | bulk OUT 0x01, bulk IN 0x82, 64 bytes | [1] | DIM |
| Throughput (CE6000-60) | about 4 KB/s, limited by the 8-byte OUT packets; the device buffer swallowed at least 15 KB at once | [1] | ADV README:690-692 |
| Flow control | the device refuses OUT data while busy (`EAGAIN` on a non-blocking write on Linux). Writes must block or retry; a non-blocking writer silently truncates big jobs. | [M] | ADV README:380-383; DIM (CC100 NAKs below 100 bytes free) |
| Linux | `usblp` binds it: `/dev/usb/lp0`, group `lp`. A raw CUPS queue also works. | [M] | ADV README:423, SGS (REV) |
| Linux quirk | closing and reopening `/dev/usb/lp0` between steps made the CE6000 mute for tens of seconds (44 s seen). Open once per session and keep the handle. | [1] | ADV README:406-411 |
| Job start | "Graphtec executes the block only after the port is closed" (Windows, CE6000-60) | [1] | VCUT `docs/plugin-api.md` (section "Связь с плоттером") |
| Windows | Graphtec's driver (CE6000: OPS662 "USB Driver software for CE6000") installs a USB printing support device. Graphtec's SDK "USB Toolkit" only opens that device with SetupDi calls and uses ReadFile/WriteFile. | [M] | CE6-UM (line "OPS662"), SDK FAQ Q1-2, Q1-3 |
| Windows, several cutters | Graphtec says: do not connect several plotters to one computer over USB; its toolkit only handles one | [M] | CE7-UM 9-3, SDK FAQ Q1-2 |
| macOS | no report found. Printer class without a vendor kernel driver, so libusb claim is likely to work [I] | [I] | - |
| USB 3 hosts | some USB 3.0 host ports are "not compatible"; check before use | [1] | CE7-UM 9-3 |

### 2.2 LAN

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Protocol | raw TCP socket, the same byte stream as USB | [M] | SDK FAQ Q2-1, GTS `gtsend.py`:27, PYG `transport.py`:9 |
| Port | 9100 | [M] | SDK FAQ Q2-1 (line 82), GTS (CE8000/CE8600), PYG `constants.py`:53, FKS README:124 |
| Connections | only one at a time. Others are refused while one client stays connected. Connect, send, disconnect. | [M] | SDK FAQ Q2-1, Q2-2; FKS docs |
| Lock | `ESC.C2;1:` occupies the cutter, `ESC.C2;0:` releases it. `ESC.C1:` bit 6 = occupied by another computer. Recommended order: `ESC.C1:` (expect 0), `ESC.C2;1:`, `ESC.C1:` again, then the job. | [1] | SDK FAQ Q2-3 (lines 106-112), PYG `constants.py` |
| Models with LAN | CE7000, CE8000, FC8600, FC9000. Not CE6000, not CE LITE-50. | [M] | CE7-UM A-3, FC86-UM 15-2, CE6-UM 1-2, CEL-UM |
| CE7000 Simple mode | LAN and RS-232C are off in Simple mode; use Normal mode | [1] | CE7-UM 2-63 |
| Discovery | no Graphtec discovery protocol found; PYG scans the subnet for an open port 9100 | [1] | PYG `scanner.py` |

### 2.3 RS-232C

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Baud rates (CE7000) | 19200, 9600, 4800, 2400, 1200, 600, 300; four stored setting sets | [1] | CE7-UM 9-11 to 9-12 |
| CC100 | 9600 baud, 8 data bits, no parity, 2 stop bits, no flow control | [1] | DIM |
| Handshake (MP4000, HP-GL device control) | hardwire (ER/DTR), X-on/X-off, ENQ/ACK, set with `ESC.@`, `ESC.H`, `ESC.I` | [1] | G-MP p107-118 |
| USB-serial adapters | "may not function properly"; use a real serial port | [1] | CE7-UM 9-4 |
| Availability | RS-232C is optional by region on the CE7000 | [1] | CE7-UM A-3 |

### 2.4 Framing

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Commands | ASCII; one or two letters, then numeric parameters | [M] | G-MP p004, G-FC2 1-1, DIM |
| Delimiters | space, CR, LF, comma, `+`, `-` | [M] | G-MP p006, G-FC2 1-1 |
| Terminator | ETX (`0x03`) by default. Needed after commands with a variable number of parameters (`D`, `E`, `Y`, `!`, `*`, `FC`, `P` ...). A spare terminator after a finished command has no effect. | [M] | G-MP p006, G-FC2 1-1, DIM |
| `=` TERM | changes the terminator for input and output (codes 0x00-0x1F only) | [M] | G-MP p065, G-FC2 |
| Fixed-format commands | `Mx,y,` and `\x,y,` end with a delimiter, not a terminator. Sending ETX after them is harmless. | [M] | G-MP p009, G-FC2, G-T08 (format column) |
| Numbers | optional sign. MP4000: decimals ignored. FC2100 and later: decimals honoured to 0.05-0.5 UU depending on step size. No `.123`, no exponent. | [M] | G-MP p005, G-FC2 1-1 |
| `ESC.` commands | SDK-era control commands: `ESC . <letter><args> :`, for example `\x1b.C1:`. They end with `:`, not ETX. | [M] | SDK FAQ, ADV `arms.py`:495-497, PYG `constants.py`:13-19 |
| `ESC.v:` prefix | Graphtec Studio puts `\x1b.v:` before every GP-GL-family command and query it sends (also before `TC`, `OZ`). PYG calls it "GP-GL mode initialization (SDK 5.2)". On a CE6000 set to COMMAND = HP-GL, `TC` commands worked after this prefix [I: so it probably switches the parser to GP-GL for what follows]. | [M] for the usage, [I] for the meaning | ADV `conditions.py`:118, :171, `notes/protocole_arms.md`:9, :71; PYG `constants.py`:13 |
| Replies, GP-GL and `ESC.` queries | decimal text ended by ETX | [M] | ADV `notes/protocole_arms.md`:207-208 (CE6000), DIM (CC100), FCG |
| Replies, HP-GL mode | ended by CR | [M] | ADV README:392, `notes/protocole_arms.md`:202-207; G-MP p108 (`ESC.B` default CR) |
| Reply number format | right aligned, 5-6 characters, a space in place of the `+` sign, leading zeros as spaces | [M] | G-MP p066-071, DIM |
| Stale replies | replies pile up. Empty the input before each query. The first query after opening came back shifted on a CE6000. | [1] | ADV README:392-397 |
| Spontaneous data | a CE6000 pushed `1,254` + CR during an ARMS scan without being asked; later found to be the HP-GL `OT;` answer. Reader must tolerate unrequested lines. | [1] | ADV `notes/protocole_arms.md`:186-208 |

### 2.5 Status queries

| Query | Reply | Machines | Conf. | Source |
|---|---|---|---|---|
| `\x1b.v:\x1b.C1:` (or `\x1b.C1:`) | `0` ready; `8` busy (seen on CE6000 while it processes); bit 6 set = occupied by another LAN client | CE6000 (device), CE8000 (SDK) | [M] for 0 = ready, [1] for 8 = busy | ADV README:548, SDK FAQ Q2-3 |
| `\x1b.v:\x1b.C11:` | ARMS scan state: 0 idle, 1 scanning, 2 done (found), 6 failed / retry, 10 ended with error | CE6000, CE8000 | [M] | ADV `notes/protocole_arms.md`:35-36, :149-152; PYG `protocol.py`:28 |
| `\x1b.v:\x1b.C10:` | clears the ARMS reading state (sent twice by Studio before a scan) | CE6000 | [M] | ADV `notes/protocole_arms.md`:9, PYG `constants.py` |
| `\x1b.v:\x1b.C31;9:` | model and firmware, for example `CE6000-60, V2.70`; `\x1b.C31;9;5:` gives the variant (`STD`). Graphtec recommends this to identify a cutter. | CE6000, CE/FC SDK models | [M] | ADV `notes/protocole_arms.md`:71-72, SDK FAQ Q3-1 |
| `\x1b.v:TC2009,5\x03` | about 4 KB plain text dump of all settings (conditions, tools, ARMS, area, interface, step size, condition priority) | CE6000 | [1] | ADV README:485-525 |
| `\x1b.v:TC2010,9\x03` | timestamped error log | CE6000 | [1] | ADV README:514 |
| `V` READ STATUS WORD 1 | 5-digit number: bits for pause, chart hold, error, free buffer space | MP4000, FC2100, CE5000 (G-T08 lists it) | [M] in references; CC100 does not implement it [1] DIM | G-MP p070-071, G-FC2, G-T08 |
| `@` READ STATUS WORD 2 | off-scale bits: 1 = +X, 2 = -X, 4 = +Y, 8 = -Y | MP4000, FC2100, CE5000, CC100 | [M] | G-MP p072-073, DIM |
| `#` READ STATUS WORD 3 | error code 0, 1 command, 4 parameter overflow, 5 I/O, 6 off-scale; waits until 256 bytes are free | MP4000, FC2100, CE5000 | [M] in references; CC100 does not implement it [1] DIM | G-MP p074, G-FC2 |
| `ESC 0x05` (Silhouette status) | `0`/`1` (+ETX) on the CC100; unknown on any CE/FC | CC100 yes; CE unknown | [1] | DIM; FCG |
| `ESC 0x04` (Silhouette init) | ignored on the CC100; unknown on any CE/FC | CC100 | [1] | DIM |

FlatCraft rule proposal for CE/FC machines: do not send `ESC 0x04` or `ESC 0x05` until a capture shows
what a CE does with them. Use `\x1b.v:\x1b.C1:` as the pre-send check on SDK-era machines (CE6000 and
later) [I].

### 2.6 Buffer

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Size | 2 MB on CE6000, CE7000, FC8600 | [M] | CE6-UM 1-2, CE7-UM A-3, FC86-UM 15-2 |
| Copy limit | the copy function keeps at most about 1.6 MB of data | [M] | CEL-UM 4-4, FC86-UM, CE6AP-UM |
| `BS` | resizes interface, polygon, character and sort buffers; clears all buffers; 5 s pause | [1] | G-FC2 (BS); NOP on CE5000 [1] G-T08 |
| `V` free space | MP4000 reports up to 1664 bytes free; use it for software flow control on serial | [1] | G-MP p070 |
| Data sort | when the cutter's data sort is on, it collects the job first; less buffer for copy | [1] | FC86-UM |

## 3. Units, axes, origin

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Step size | GP-GL coordinates are integer multiples of the step (user unit). Panel setting 0.100, 0.050, 0.025 or 0.010 mm on CE6000, CE7000, CE8000, CE LITE-50, FC8600 | [M] | CE6-UM 1-2, CE7-UM 2-68, CEL-UM 5-26, FC86-UM 15-2, SDK 6.6.4 |
| Default step | 0.100 mm (10 units per mm) | [M] | CE7-UM, CEL-UM (initial value tables, via SGS), SDK 6.6.4, ADV `TC2009,5` dump (`GP-GL STEP SIZE=0.100 mm`) |
| Silhouette difference | Silhouette and Craft ROBO CC100 use 0.05 mm (20 per mm) as standard. A Silhouette job sent to a default CE cuts at twice the size. | [M] | FCG, DIM; arithmetic [I] |
| MP4000 | GDU 0.1 mm or 0.025 mm by DIP switch | [1] | G-MP p004 |
| FC2100 | UU 0.1/0.05/0.025/0.01 mm; PU (used by `^`, `\`, `Z`) 0.1 or 0.025 mm | [1] | G-FC2 1-1 |
| Mechanical resolution | 0.005 mm (CE6000, CE7000, FC8600) | [M] | CE6-UM, CE7-UM, FC86-UM |
| HP-GL unit | 0.025 mm (40 per mm), fixed | [M] | CE6-UM 1-2, CE7-UM A-3, ADV README:426 (`OF;` replies `40,40`) |
| How a host learns the step | SDK-era: query `TC2007,4` (replies 2, 5, 10 or 20 = 0.010, 0.025, 0.050, 0.100 mm) [1] SDK 6.6.4, FKS `pdf_to_gpgl.py`:14; or read the `TC2009,5` dump [1] ADV; or `TC16` (1-4) [1] PYG `constants.py`:23. Older machines: no known query; the user must enter it. | see row | see row |
| How a host sets the step | `TC1007,4,p` (p = 2, 5, 10, 20). Persistent and clears the buffer; wait 3 s. | [M] | SDK 6.6.4, S101 (VinylMaster sends `TC1007,4,20`) |
| Axes | GP-GL X = media feed direction (length), Y = across the carriage. In FlatCraft terms the first number is FlatCraft y, the second FlatCraft x, the same `y,x` order FlatCraft already sends. | [1] for GP-GL | PYG `protocol.py`:13-14; the same axes were measured in HP-GL mode on a CE6000 [1] ADV README:428; Silhouette uses the same order [M] FCG |
| Origin | machine origin is at the start of the cutting area ("bottom of the cutting area" for roll media); the ORIGIN key moves it; HP-GL origin can be lower left or centre | [M] | CE7-UM 3-5 to 3-9, CEL-UM 5-25, SDK 6.6.2 |
| Which physical corner is 0,0 | not stated in what we read. PYG maps X = media_height - svg_y, which places 0,0 at the edge nearest the front with Y = 0 at the home side [1]. Needs a test cut (section 8). | [1] | PYG `protocol.py`:280-281 |
| Rotation | panel ROTATE turns the axes 90 deg; set rotation before moving the origin | [1] | CE7-UM 3-8 |
| Mirror, scale | panel MIRROR and ENLARGE/REDUCE exist and act on all incoming data | [1] | SDK 6.7.4, 6.7.5 |
| Commands that move the frame | `^x,y` OFFSET moves the origin (relative to home); `\x,y` / `Zx,y` set the window; `&p,q,r` scales; `/x,y,a` rotates. `^`, `\`, `Z` are not scaled by `&`. | [M] | G-MP p050-054, G-FC2, DIM |
| `^` character | the reference prints an up-arrow or dagger; it is ASCII `^` (0x5E) | [1] | SDK FAQ Q1-6 |

## 4. Command table

Columns: "Ref" = official references (G-MP 1990, G-FC2, G-T08 2008, SDK). "CE seen" = seen working on a
real CE machine. "Silhouette" = how FlatCraft's Silhouette dialect (FCG) differs.

| Command | Syntax | Meaning and range | Ref | CE seen | Silhouette dialect difference | Conf. |
|---|---|---|---|---|---|---|
| `D` DRAW | `Dx1,y1,...,xn,yn` + ETX | tool down, absolute points | G-MP p007, G-FC2, G-T08 | yes, 60 x 30 mm rectangle exact at 0.1 mm step on CE6000 [1] ADV README:619-620 | same letter; Silhouette numbers are 0.05 mm | [M] |
| `M` MOVE | `Mx,y,` | tool up, absolute. Several `M` in a row: only the last point is visited. | G-MP p009, G-FC2, G-T08 | yes [1] ADV | same | [M] |
| `E` / `O` | `Edx,dy,...` + ETX / `Odx,dy,` | relative draw / move. Graphtec advises absolute commands for cutting so start and end meet. | G-FC2 intro 2-1 | - | not used by FlatCraft | [M] |
| `H` HOME | `H` | tool up, go to the mechanical origin | G-MP p059, G-FC2, G-T08 | - | same | [M] |
| `^` OFFSET | `^x,y,` | move the coordinate origin, in PU from home | G-MP p053, G-FC2, G-T08 | - | not used by FlatCraft | [M] |
| `\` / `Z` | `\x,y,` / `Zx,y,` | write lower-left / upper-right of the plotting window | G-MP p054, G-T08 | - | Silhouette uses the same pair (`\0,0`, `Z<h>,<w>`) | [M] |
| `[` / `U` | `[` / `U` | read lower-left / upper-right; reply `x,y` + terminator | G-MP p069, G-T08 | - | same | [M] |
| `?` | `?` | read the offset point | G-MP p068 | - | - | [M] |
| `&` FACTOR | `&p,q,r,` | scale x by p/r, y by q/r | G-MP p050, G-T08 | - | - | [M] |
| `/` ROTATE | `/x,y,a,` | rotate the frame by a (0.1 deg) around x,y | G-MP p051, G-T08 | - | - | [M] |
| `>` CLIPPING | `>x1,y1,...` + ETX | blank out a polygon area | G-FC2, G-T08 | - | - | [M] |
| `SO` SET ORIGIN | `SOn` | set origin on the current X (feed) position; parameter ignored | G-FC2 | in CE6000 firmware command list [1] ADV fw note:153 | Silhouette uses `SO0` after a feed | [M]; NOP on CE5000 [1] G-T08 |
| `F` CHART FEED | `Fl` + ETX | feed the media by l; `F0` about one page | G-FC2, G-T08 | - | CC100 stores but does not move [1] DIM | [M] |
| `FS` | unknown parameters | a feed-related command | CE6AP-UM (error list: "GP-GL: F, FS commands") | in CE6000 firmware list [1] ADV | - | [1] |
| `L` LINE TYPE | `Lp,` | 0 = solid; 1-8 dashed patterns. Useful for perforation cuts. | G-MP p028, G-T08 | - | FlatCraft sends `L0` | [M] |
| `J` NEW PEN / CONDITION | `Jn,` | on cutters: select stored condition number (FC2100: 0-4; CE5000: 1-8). Ignored when CONDITION PRIORITY = MANUAL. | G-FC2, G-T08 | - | on Cameo 3+ `J` selects a tool holder; different meaning | [M] |
| `!` SPEED | `!l[,n]` + ETX | l 1-10 = l x (max / 10); l 101-1xx = (l - 100) cm/s; n = condition. Out of range: ignored. Ignored when CONDITION PRIORITY = MANUAL. Pen-up speed is a panel setting. | G-MP p061-062, G-FC2, G-T08 | not proven: `!20` (out of range) had no effect [1] ADV README:639 | Silhouette 1-10 (Cameo 4+ 1-30); no 101+ form seen | [M] for the syntax |
| `*` ACCELERATION and FORCE | `*a,f[,n]` + ETX | a = acceleration (CE5000-60: 1-3, CE5000-120: 1-2, FC2100: 1-6; A = a x 0.5 G); f = force (1-31 or 1-38); n = condition | G-FC2, G-T08 | not proven: `*15,20` had no effect, but a = 15 is out of range [1] ADV README:636 | Silhouette uses `FX` instead | [M] for the syntax |
| `FX` | `FXn[,m]` | force 1-30 on CC100 | not in G-T08, not in G-FC2 | not in CE6000 firmware command list [1] ADV fw note:153-154 | the Silhouette force command | [M] that CE uses something else |
| `FC` CUTTER OFFSET | `FCp,q[,n]` + ETX | p = offset 0-45 (CC100: units of 0.025 mm), q = offset force 1-31, n = condition. CB09 blades: 18 +/- 2; CB15: 30 +/- 2. | G-FC2, G-T08, DIM | on CE6000 the second number changed OFFSET FORCE; changing the first changed nothing visible [1] ADV README:637-647 | Silhouette `FC<p>` with one number (FCG: `FC18`) | [M] syntax, [1] effect |
| `FD` BLADE ROTATION | `FDa` + ETX | do not swivel the blade for angle changes below a (0-60 deg) | G-FC2, G-T08, DIM | `FD30` no visible effect [1] ADV README:638 | - | [M] |
| `FO` | `FO[len]` | page length on the CC100 (0 = 1000 mm); not overcut | - | - | - | [1] DIM |
| overcut | `TC1002,9,<cond>,<on>,<start>,<end>` | overcut on/off and lengths in 0.005 mm; persistent | SDK (via PYG) | `TC1002,9` read and changed on a CE6000 [1] ADV README:330 | Silhouette has no overcut command (FlatCraft overcuts in geometry) | [M] PYG `protocol.py`:265, ADV |
| `FG` | `FG` | firmware version (CC100 replies `V2.30`) | not in G-T08 | in CE6000 firmware list [1] ADV fw note:153 | Silhouette `FG` replies a model and version | [1] |
| `TT` | `TT` | soft reset and home (CC100) | - | in CE6000 firmware list [1] ADV | robocut sends `TT` to Silhouettes [1] RC:377 | [1] |
| `T` | `Tn,` | buzzer on/off (cutters); prompt lamp (MP4000) | G-MP p063, G-FC2 | - | - | [M] |
| `"` ERROR MASK | `"m,` | which errors are reported (bits: 1 command, 4 parameter, 5 I/O, 6 off-scale) | G-MP p064, G-FC2 | - | - | [M] |
| `=` TERM | `=t1,t2` | change terminators | G-MP p065, G-FC2 | - | - | [M] |
| `:` CLEAR | `:` | direct command: reset everything except speed, acceleration and force; clears the buffer; wait 2 s | G-MP p057, G-FC2 | panel option can disable `:` and `;` [M] CE7-UM, SDK 6.6.5 | not used | [M] |
| `;` INTERFACE CLEAR | `;` | direct command: clear I/O errors and the buffer, reset terminator to ETX; wait 2 s | G-MP p058, G-FC2 | see above | not used | [M] |
| `V`, `@`, `#` | see 2.5 | status words | G-MP, G-FC2, G-T08 | - | Silhouette uses `ESC 0x05` | [M] |
| `G` / `C` | `G` / `C` | report pen position and state | G-MP p066, G-T08 | - | - | [M] |
| `BS` | `BSs1,s2,s3,s4` | buffer sizes; clears buffers | G-FC2 | - | - | [1] |
| `W`, `WP`, `]`, `Y`, `_`, `)`, `BZ` | see G-FC2 | arcs, circles, curves, ellipses, Bezier | G-FC2, G-T08 | PYG sends `BZ`, `W`, `)` to CE machines [1] PYG `protocol.py`:406-440 | FlatCraft flattens to `D` | [M] syntax |
| `TB` family (ARMS) | `TB99`, `TB57,a,b`, `TB59,x,y`, `TB50,o`, `TB51,len`, `TB52,type`, `TB53,width`, `TB54,x,y`, `TB55,1`, `TB123,dx,dy` / `TB124,dx,dy`, `TB99`; `TB0` clears | registration mark setup and search; result read with `OZ` (4 coordinate pairs) and state with `ESC.C11:` | SDK (via PYG `protocol.py`:101-107) | Graphtec Studio capture on CE6000 [1] ADV `notes/protocole_arms.md`:9-19 | Silhouette uses an overlapping `TB` set (FCG section 3) with different mark types | [M] for the order, [1] for meanings of `TB54/57/59` |
| `OZ` | `OZ` + ETX | read the found mark positions (4 pairs) | - | in CE6000 firmware [1] ADV fw note | - | [1] |
| `TC` family (SDK) | `TC1xxx,...` set, `TC2xxx,...` read, `TC3xxx,...` set with confirmation reply | panel settings: condition, tool, speed, force, acceleration, overcut, interface, area. Persistent. | SDK 6 | yes: `TC1002,3,<cond>,<mm/s>` sets speed, `TC1002,4,<cond>,<1-38>` force, `TC1002,5` acceleration (3 steps), `TC1002,2` tool and offset, read back with `TC2002` [1] ADV README:545, :965-968 | Silhouette has no `TC` | [M] for `TC1002,3/4` (SDK + device) |
| `TC3,f` | `TC3,f` + ETX | force 1-38 (CE8000, "SDK 3.1.3") | SDK as cited by PYG `protocol.py`:246 | - | - | [1] |
| `ESC.d1` to `ESC.d6` | Data Link (barcode jobs) | server side protocol for barcode cutting | SDK data link guideline (PYG docs, FKS) | - | - | [1] |

Graphtec HP-GL emulation (detail in the HP-GL file): unit 0.025 mm; origin lower-left or centre; model
ID 7550 or 7586 (`OI;`); `VS` speed works only when CONDITION PRIORITY = PROGRAM and never goes above
the condition's speed; `FS` force works even under MANUAL; `OH;`/`OW;` report the usable area
[1] ADV README:422-430, :565-581; CE7-UM; CEL-UM 5-25. HP-GL device control on serial uses `ESC.` commands
(`ESC.B` free buffer, `ESC.E` error, `ESC.O` status, `ESC.K` buffer clear) [M] G-MP p107-111, G-FC2 part 3.

## 5. Typical job as bytes

Both variants are proposals built from the references, not captures of a full job. Every line is
provisional. Notation as in FCG: `\x03` = ETX, `\x1b` = ESC. Example: a 50 x 50 mm square, FlatCraft
x 50..100 mm across, y 100..150 mm along the feed, step size 0.100 mm (10 units per mm), so GP-GL X
(feed) 1000..1500, Y (across) 500..1000.

### 5.1 Classic GP-GL (CE5000, Craft ROBO Pro, FC series)

| Step | Bytes | Purpose | Conf. | Source |
|---|---|---|---|---|
| 1 | `!110\x03` | speed 10 cm/s (absolute form) | [M] syntax | G-T08, G-MP |
| 2 | `*1,10\x03` | acceleration 1, force step 10 | [M] syntax, effect untested | G-T08, G-FC2 |
| 3 | `FC18,1\x03` | cutter offset 18 for a CB09 blade, offset force 1 | [M] syntax, effect unclear (7.2) | G-FC2, DIM |
| 4 | `L0,` | solid line | [M] | G-MP, G-T08 |
| 5 | `M1000,500,` | move to the first corner | [M] | G-MP, G-FC2 |
| 6 | `D1000,1000,1500,1000,1500,500,1000,500\x03` | cut the square | [M] | G-MP, G-FC2 |
| 7 | `H` | home | [M] | G-MP, G-FC2 |

### 5.2 SDK style (CE6000 and later)

| Step | Bytes | Purpose | Conf. | Source |
|---|---|---|---|---|
| 1 | `\x1b.v:\x1b.C1:` -> expect `0\x03` | ready check | [M] | ADV, SDK |
| 2 | `\x1b.v:\x1b.C31;9:` -> `CE6000-60, V2.70\x03` | model and firmware | [M] | ADV, SDK |
| 3 | `\x1b.v:TC2007,4\x03` -> `20\x03` | read step size (CE8000 spec; on CE6000 read the `TC2009,5` dump) | [1] | SDK, FKS |
| 4 | `\x1b.v:` | GP-GL prefix before the cut data | [1] | PYG `protocol.py`:312 |
| 5 | `J1,` | select stored condition 1 (does not change saved values) | [I] | G-T08 |
| 6 | `M1000,500\x03` | move | [M] | PYG, ADV |
| 7 | `D1000,1000,1500,1000,1500,500,1000,500\x03` | cut | [M] | PYG, ADV |
| 8 | `H` | home | [M] | G-T08 |
| 9 | poll `\x1b.v:\x1b.C1:` until `0` | wait until done | [1] | ADV README:548 |

FlatCraft choice (proposal): for SDK-era machines, select a condition the user stored on the cutter
(`J`) instead of writing speed and force with `TC1002`, because `TC1xxx` writes are persistent (section 6).

## 6. Quirks per model, and what never to send

Quirks:

| Model | Quirk | Conf. | Source |
|---|---|---|---|
| All CE (panel COMMAND = AUTO) | auto-detection can guess wrong. A CE6000 in AUTO plotted the received bytes as text with the tool (`U572,2620;` written on the media), then reported off-scale. Its log warns `W06001 DANGER COMMAND = AUTO`. Graphtec's own manuals say AUTO "may not operate properly" / "may make mistakes". Tell the user to set COMMAND = GP-GL. | [M] | ADV README:399-405, :432-460; CEL-UM 5-25; CE7-UM (via SGS) |
| All CE/FC | CONDITION PRIORITY = MANUAL makes the cutter ignore `!`, `*`, `FD`, `J` from the host without any error | [M] | G-FC2 (`!`, `*`, `J`, `FD` notes), CE7-UM 11-3, ADV README:565-570 |
| All CE/FC | CONDITION PRIORITY = PROGRAM: host values last until power off; panel values are kept | [1] | CE7-UM 11-3 |
| All CE/FC | step size mismatch between host and panel changes the cut size silently; the manuals name it as a cause of E02006 off-scale | [M] | CE7-UM 15-7, CEL-UM 5-26 |
| CE6000 (Linux) | reopening `/dev/usb/lp0` makes it mute for tens of seconds | [1] | ADV README:406 |
| CE6000 | one panel tool type (CB09U, CB15U) takes only a -5..+5 offset trim; an absolute offset 1-45 only for tool type OTHER (CE8000 spec) | [1] | SDK 6.2.2, ADV README:968 |
| CE6000 | after a power cycle it asks for the media type and accepts no data until answered | [1] | ADV README:375-378 |
| CE6000 | `ESC.C11` ARMS state codes and a pushed CR-terminated line during scans | [1] | ADV `notes/protocole_arms.md` |
| CE6000 | PC-started ARMS scans failed where panel scans succeeded on the same sheet; unresolved | [1] | ADV `notes/firmware_ce6000.md` |
| CE7000 | Simple mode disables LAN, RS-232C and ARMS | [1] | CE7-UM 2-63 |
| CE7000 / CE8000 (LAN) | one client at a time; a client that stays connected blocks the others | [M] | SDK FAQ, FKS |
| CE5000 | `SO`, `BS`, `(` are no-ops | [1] | G-T08 |
| CC100 | `-0.x` numbers lose their sign; send integers | [1] | DIM |

Never send (FlatCraft rule proposal for Graphtec CE/FC):

| Bytes | Why | Conf. | Source |
|---|---|---|---|
| `:` and `;` as commands | direct commands that clear the buffer (and `:` resets settings); 2 s dead time. Also never let a bare `:` or `;` slip into GP-GL data. | [M] | G-MP p057-058, G-FC2 |
| `TC1xxx`, `TC3xxx` writes | persistent: they overwrite the user's stored conditions and panel settings in flash. Only with an explicit user action, like `FB`/`TB72` on a Silhouette. | [M] | SDK 6 intro, ADV README:676-681 |
| `TC1007,1,p` (command mode), `TC1007,4,p` (step size) | persistent, clear the buffer, 3 s wait; change how every later job is read | [1] | SDK 6.6.1, 6.6.4 |
| `BS...` | clears all buffers, 5 s | [1] | G-FC2 |
| `=t1,t2` | changes terminators; the reader would break | [M] | G-MP p065, G-FC2 |
| `FB`, `TB72` | Silhouette/CC100 calibration writes (distance correction, sensor offset), saved permanently. Meaning on CE unknown. | [M] | FCG, DIM |
| `FP`, `FI` | CC100: `FPGRFCC1` unlocks service mode; `FI` is an endless test plot stopped only by a power cycle | [1] | DIM |
| service mode, firmware files | CE firmware has a maintenance mode and a `gsd>` debugger; firmware is a `.x` record file | [1] | ADV `notes/firmware_ce6000.md` |
| `ESC.C2;1:` without `ESC.C2;0:` | leaves the cutter locked for other LAN clients | [I] | SDK FAQ Q2-3 |
| `ESC 0x04`, `ESC 0x05` to a CE | Silhouette commands; CE behaviour unknown | [I] | - |

## 7. Contradictions and gaps

One row per fact where sources disagree or are silent. "Wins" says which source we follow and why.

| # | Fact | Source A says | Source B says | Resolution |
|---|---|---|---|---|
| 7.1 | Do `!` and `*` work on a CE? | G-T08 (2008 Graphtec table): `!` 1-10 and 101-160, `*a,f` supported on CE5000. G-FC2 same. | ADV (real CE6000): `!20` and `*15,20` "no effect". VCUT: "GP-GL over USB does not work, no reply, no execution". | Unresolved. ADV's values were out of range (`!20` is neither 1-10 nor 101+; `*15,...` has a = 15, range 1-3) and the panel was COMMAND = HP-GL. VCUT ran in HP-GL mode too. To settle: COMMAND = GP-GL, CONDITION PRIORITY = PROGRAM, send `!5` then `!105` and `*1,10` then `*1,30`, time the cut and check depth. |
| 7.2 | `FC` parameters | G-FC2, G-T08: p = offset 0-45, q = offset force 1-31. DIM: p in 0.025 mm. | ADV: on a CE6000 q changed OFFSET FORCE, p changed nothing visible. PYG sends `FC<-5..5>,1`. | Partly resolved [I]: on SDK-era machines the panel tool type CB09U/CB15U only takes a -5..+5 trim, so an absolute p is probably ignored unless the tool type is OTHER (SDK 6.2.2). PYG mixes the two meanings. To settle: set tool type OTHER, send `FC18,1` and `FC30,1`, read back with `TC2002,2`. |
| 7.3 | Force command per family | Silhouette and CC100: `FX`. | G-T08 (CE5000): `*` and no `FX`. CE6000 firmware command list has no `FX`. CE6000 device and SDK: `TC1002,4`. PYG: `TC3,f`. | Resolved for the emitter design: a Graphtec CE/FC variant must not use `FX` [M]. Which of `*` / `TC1002,4` / `TC3` works per model is open (7.1). |
| 7.4 | Step size query | SDK 6.6.4 and FKS: `TC2007,4` returns 2/5/10/20. | PYG constants: `TC16` returns 1/2/3/4. ADV: the `TC2009,5` dump says `GP-GL STEP SIZE=0.100 mm`. | Unresolved which query each model answers. SDK spec wins over PYG's comment because it is the vendor text. Older machines (CE5000 and before): no query known; user must enter the step. |
| 7.5 | Default unit | Silhouette, CC100: 0.05 mm. | CE6000 (dump), CE7000, CE LITE-50, CE8000: 0.100 mm. MP4000: 0.1 or 0.025 mm. | Not a contradiction but a family difference [M]. FlatCraft must make units per machine. |
| 7.6 | Status query | Silhouette, CC100: `ESC 0x05`. | CE6000 device and SDK: `ESC.v:ESC.C1:` (0 ready, 8 busy). References: `V`/`@`/`#`; CC100 lacks `V` and `#`. | Use `ESC.C1:` on SDK-era machines [M]. For CE5000 and older, unresolved; try `V` with a capture. |
| 7.7 | Reply terminator | GP-GL replies end with ETX (CE6000 ESC queries, CC100). | HP-GL replies end with CR (CE6000), MP4000 `ESC.B` default CR. | Both true, per mode [M]. Reader must accept ETX and CR. |
| 7.8 | Does GP-GL work over USB on a CE6000? | ADV: yes, an exact 60 x 30 mm rectangle with `M`/`D`. | VCUT: no, the plotter neither answers nor executes. | ADV wins (a measured cut beats a summary note); VCUT likely ran with COMMAND = HP-GL [I]. VCUT also says a job only runs after the port closes; ADV did not report that. Unresolved for Windows. |
| 7.9 | Craft ROBO Pro model number | DC: "Craft ROBO Pro" = CE3000-40-CRP, "Craft ROBO Pro S" = CE5000-40-CRP. | EPFL page, user manual title, Graphtec support mail: Craft ROBO Pro = CE5000-40-CRP. | Probably region names: CE3000-40-CRP first, CE5000-40-CRP later sold as "Pro" outside Japan and "Pro S" in Japan [I]. Settle with the CE5000-40-CRP manual (CE50CRP-UM-152). No source names a CE6000-40-CRP. "CE50" only turned up as the code of that manual (CE50CRP-UM-152), not as a model. |
| 7.10 | PID `0x110a` | DIM: the CC100 has `0b4d:110a`. | usb.ids, inkscape-silhouette udev rules: `110a` = CC200-20. | Unresolved. Both may be true (same PID for CC100 and CC200) [I]. Belongs to `silhouette-gpgl.md`. |
| 7.11 | PID `0x1122` | ADV: real CE6000-60, libvirt pass-through file and measurement table. | VCUT: `0B4D:1122` in code for a CE6000-60. | Two projects, both CE6000-60; VCUT's author was reading code, ADV measured. Accept [M] for the CE6000-60 only. Other CE PIDs: gap (8.1). |
| 7.12 | Unit of `TB` lengths | PYG: same unit as `M`/`D` (the step size). | ADV capture: Studio sent `TB51,800` for a 20 mm mark (40 per mm) while the panel step was 0.100 mm. | Unresolved. Studio may set its own mode via `ESC.v:` or work in HP-GL units [I]. Capture a Studio job in GP-GL mode. |
| 7.13 | `J` meaning | G-FC2: condition number 0-4. G-T08: 1-8. | Silhouette Cameo 3+: tool holder. | Family difference [M]. On CE/FC `J` is a condition number. |
| 7.14 | Max condition count | G-FC2: 4 conditions. | SDK, ADV: 8 conditions. | Model difference [M]. |
| 7.15 | Speed command values | G-T08: `!101-140` on Craft ROBO Pro S, `!101-160` on CE5000. | CE6000/7000 manuals list up to 64 or 71 cm/s; SDK `TC1002,3` takes mm/s (10 to 600-710). | No conflict; ranges differ per model. Whether `!164`/`!171` are accepted is a gap. |
| 7.16 | Is Vinyl Express Q-series Graphtec-made? | Signs101 forum post: scaled FC7000. | No vendor statement found. VinylMaster sends Graphtec `TC`/`TB` strings to a Q160 (S101 via ADV). | [1]+[1] forum level; treat as likely but unconfirmed. |
| 7.17 | Older rebadges ("Silhouette Pro" 24 inch said to be a CE5000-60; Xyron Wishblade said to be a Craft ROBO) | author memory only [I] | two searches found no source; later Silhouette America's "Older Machine Models" page lists the Wishblade with the QuicKutz and Graphtec models (SA-OLD in `silhouette-gpgl.md`) | Wishblade: listed in `silhouette-gpgl.md` 1.1 (Craft ROBO family, possible). "Silhouette Pro": still a gap, left out of every models table. |
| 7.18 | FX/FG/TB on CE5000 | G-T08 table does not list `FG`, `TB`, `FX`. | G-T08 is a list of classic GP-GL; ARMS machines need `TB`. | Gap: G-T08 is not a complete list of machine commands, only of classic GP-GL [I]. |
| 7.19 | CE6000 firmware command list | ADV firmware note lists 25 two-letter commands. | It does not list `BZ`, `WP`, `TB`'s neighbours like `FX`; PYG sends `BZ` to CE machines. | The list came from one comparison chain; others may be parsed elsewhere [I]. Use it only as weak evidence of absence. |

## 8. Open questions and what a tester needs to confirm

A tester needs: a Graphtec CE/FC cutter, the panel set to COMMAND = GP-GL, CONDITION PRIORITY = PROGRAM,
and a USB capture (Linux `usbmon` with Wireshark, or Windows USBPcap) of Graphtec Studio or Cutting
Master doing a simple cut.

1. USB IDs of every model except the CE6000-60 (`lsusb -v -d 0b4d:` on each). Is the CE6000 Plus also
   `0x1122`?
2. Do `!l` and `*a,f` change speed and force in GP-GL mode (test in 7.1)? Which of `*`, `TC3,f`,
   `TC1002,4` works on CE7000 and CE8000?
3. Which step-size query each model answers: `TC2007,4`, `TC16`, or only the `TC2009,5` dump.
4. Does a CE answer Silhouette `ESC 0x05`? Does `ESC 0x04` do anything? (Send only with the tester's
   consent, on an idle cutter.)
5. Which physical corner is GP-GL 0,0 on roll media and on a carrier sheet? Cut `M0,0` `D100,0` (a
   1 cm line along X at step 0.1 mm) and an `L` shape, then photograph.
6. Does `ESC.v:` change the parser state for the rest of the stream, or only for the next command?
7. Does `J<n>` switch the condition without saving anything?
8. `FC` on tool type OTHER vs CB09U (7.2).
9. Unit of `TB51`/`TB124` in GP-GL mode (7.12), and the reply format of `OZ`.
10. Windows: does a CE bind `usbprint.sys` without the Graphtec driver, and does a job run before the
    handle is closed (7.8)?
11. macOS: can libusb claim the printer interface?
12. Ioline and Mutoh: no source ties them to Graphtec or GP-GL. They are thought to use HP-GL or their
    own languages [I]; leave them to the HP-GL file unless a source shows GP-GL.
13. CE2000, FC2200/2250, FC4000, FC5100, FC7000, FC8000 manuals: units, speed and force ranges.
14. Can FlatCraft write a `.plt` GP-GL file that the CE LITE-50 / CE7000 USB stick port accepts (the
   "file export" path)? Which step size does the cutter assume for such a file?

## 9. Sources

Vendor:

- G-MP: https://github.com/Snow4DV/graphtec-gp-gl-manual (Manual.pdf, MP4000 series Command Set Reference
  Manual, 8th ed. 1990-08-01; OCR by us; page = PDF page)
- G-T08: https://www.ohthehugemanatee.net/uploads/2011/07/GP-GL.pdf, post
  https://www.ohthehugemanatee.net/2011/07/gpgl-reference-courtesy-of-graphtec/ (also has the support mail
  about auto switching on the FC8000 and panel switching on the CE5000-40)
- CE6-UM: https://www.arkiplot.com/archivos/_docs/CE6000UM25104.pdf (CE6000-UM-251)
- CE7-UM: https://www.graphtecamerica.com/wp-content/uploads/2026/03/CE7000SeriesUsersManual-1.pdf
- CEL-UM: https://mygraphtec.jp/site_download/02_manual/data/CELITE-50-UM151_ENG_Rev.2.pdf
- FC86-UM: https://mygraphtec.jp/site_download/manual/fc8600/FC8600-UM-151.pdf
- CE6AP-UM: https://mygraphtec.jp/site_download/manual/ce6000ap/CE60AP-UM-153.pdf
- Not readable: CE6000 Plus manual
  https://salii.muhlenberg.edu/media/contentassets/images/academics/ie/Copy%20of%20CE6000%20Plus%20series%20-%20UserManual%20(CE6000-UM-154).pdf
  (returned an HTML page)

Vendor-copy:

- G-FC2 and SDK: https://github.com/go-wombat/python-graphtec (commit 46952c1), `docs/sdk/command_reference.md`,
  `docs/sdk/ce8000_spec_part2.md`, `docs/sdk/faq.md`, `docs/sdk/data_link_server.md`

Device reports:

- DIM: https://dim13.org/GP-GL-on-the-Graphtec-CC100
- ADV: https://github.com/atelierduverdier/graphtec-ce6000 (commit 511deaf): `README.md`, `graphtec-usb.xml`,
  `notes/protocole_arms.md`, `notes/firmware_ce6000.md`, `arms.py`, `conditions.py`, `etat_machine.py`
- VCUT: https://github.com/dev-eber/vectorcut `docs/plugin-api.md`; https://github.com/dev-eber/vectorcut/issues/1

Code and docs:

- PYG: https://github.com/go-wombat/python-graphtec `graphtec/constants.py`, `graphtec/protocol.py`,
  `graphtec/transport.py`, `graphtec/_configs/models.json`
- FKS: https://github.com/Fieldkit-Print/open-graphtec-server (README, `docs/data-link-protocol.md`,
  `server/app/converters/pdf_to_gpgl.py`)
- GTS: https://github.com/andyy1706/graphtec-sender (README, `gtsend.py`)
- RC: https://github.com/Timmmm/robocut `src/Plotter.cpp`
- inkscape-silhouette udev rules: https://github.com/fablabnbg/inkscape-silhouette/blob/main/silhouette-udev.rules
- FCG: `docs/protocol/gpgl.md`
- SGS: `.superpowers/research/silhouette-graphtec-support.md`

Review and lists:

- DC: https://www.driverscloud.com/en/drivers/manufacturercat/1031-13-1/graphtec-america-printers
- UIDS: http://www.linux-usb.org/usb.ids
- EPFL: https://www.epfl.ch/research/facilities/cmi/equipment/packaging-miscellaneous/graphtec-robopro-ce5000-40-crp/
- Signs101 (Vinyl Express Q-series and FC7000): https://www.signs101.com/threads/vinyl-express-q60-graphtec-what.24069
- S101 (VinylMaster Q160 string, read only as quoted in ADV): https://www.signs101.com/threads/graphtec-vinyl-express-plotters-on-vinylmaster.157353/
- Craft ROBO Pro force and speed: https://screenprintingmag.com/cutting-plotter-3/amp/
- FC2250 manual: https://manualzz.com/doc/58520055/graphtec-cutting-pro-fc2250-60vc-user-manual
- FC4100 manual: https://www.scribd.com/document/472623905/GRAPHTEC-Manual-Usuario-fc4100-series
- FC8000 manual copy: https://static1.squarespace.com/static/5900b1a3c534a5aa8149a65c/t/593178d915cf7d251c05e625/1496414444973/FC8000+User+Manual.pdf
- FCX4000 manual: https://mygraphtec.jp/site_download/manual/fcx4000/FCX4000-UM-156-01-01-ENG_Protect.pdf
- SignWarehouse end-of-life bulletin (FC5100, FC7000, Vinyl Express): https://signwarehouse.com/blogs/support/vinyl-cutters-end-of-life-bulletin
- Adorama CE6000-60 "E-Class" listing: https://www.adorama.com/grce600060.html
- Swing Design, CE7000 replaces CE6000: https://www.swingdesign.com/blogs/news/graphtec-launched-the-ce7000-series-replacing-the-ce6000-line
- Canon Graphtec bundle listing: https://www.connection.com/product/canon-24-graphtec-cutter-colorbyte-software-bundle/4511c001/37745954
