# Cutter compatibility list

Research summary, 2026-12-14, updated 2026-12-18 for the printer-class HP-GL cutters (`jinka.md`). One
row per machine (or per series that shares one entry), taken from the research notes in this folder and FlatCraft's machine presets
(`crates/flatcraft-device/presets/*.toml`). Apart from the Cameo 2 and the Jinka XL Pro 721 and
1351, nothing here is confirmed on hardware by FlatCraft yet; `docs/protocol/gpgl.md` (Cameo 2) is the baseline FlatCraft emits today. Sources and confidence marks are in the linked notes; this list only
summarises them.

## What the columns mean

Two columns, decided by Jordi on 2026-12-14, so a machine that works today through its maker's app
is not counted as driven by FlatCraft.

**Today** - how the machine gets a FlatCraft design now:

- **direct (File Output)**: FlatCraft writes the plotter's own commands (Silhouette Cameo 2: a
  `.gpgl` file, and USB since 0.2.0).
- **direct (USB)**: FlatCraft has a USB preset for this machine and sends the job over the cable
  (Silhouette since 0.2.0, the printer-class HP-GL cutters since 0.3.0). The maker's app still works as well.
- **file export (Silhouette Studio, Design Space, CanvasWorkspace)**: FlatCraft has a built-in
  machine preset that writes a file the maker's app opens and cuts: "Silhouette Studio Basic
  (DXF)" and "Silhouette Studio Designer (SVG)" for Silhouette and Craft ROBO CC machines,
  "Cricut Design Space (SVG)" for Cricut, "Brother ScanNCut (SVG)" for CanvasWorkspace.
- **file export (other app)**: no preset for this machine, but an SVG from one of FlatCraft's SVG
  export machines can be imported into the maker's app or a third-party app (Sure Cuts A Lot, Easy
  Cut Studio) that drives it.
- **no**: not yet.

**Direct drive** - FlatCraft sending the job to the machine itself:

- **supported**: works today.
- **untested**: FlatCraft has a USB preset and drives the machine, but nobody has tested it on
  this machine yet. The machine list marks it "Untested" and asks for a test cut first and a
  report on GitHub.
- **planned**: documented well enough; only a profile or a small dialect step away (for HP-GL
  machines on a serial or CDC link: once that link exists, planned for 0.4.0).
- **possible**: the protocol is known or likely, but a capture, a USB ID or a tester is needed
  first.
- **out**: not doable (needs Cricut keys, no protocol), or not a cutter. "-" for software.

Rules used to merge the notes:

- A model listed in several notes appears once. The note of its native protocol decides:
  `graphtec-gpgl.md` for Graphtec CE/FC, `silhouette-gpgl.md` for Silhouette, QuicKutz, Xyron and
  Craft ROBO CC, `cricut.md` for Cricut, `brother-scanncut.md` for Brother, `hpgl.md` for HP-GL
  machines, `other-craft-cutters.md` for the rest.
- HP-GL mode of a Graphtec machine is a note in Connection or Reason, not a second row.
- Silhouette Studio drives all Silhouette machines, the QuicKutz Original and SD included, and the
  Graphtec Craft ROBO CC100 to CC300 series (SA-OLD: Silhouette America, "Older Machine Models",
  https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000206190-older-machine-models ,
  modified 2026-09-23).
- Names such as Cricut, ScanNCut or Silhouette Studio are plain factual labels for the file
  FlatCraft writes, never part of a product name.

## Counts

Per row of the table below (a row can cover several sizes or a series); 184 rows.

| Today | Rows |
|---|---|
| direct | 19 |
| file export | 43 |
| no | 122 |

| Direct drive | Rows |
|---|---|
| supported | 1 |
| untested | 18 |
| planned | 22 |
| possible | 91 |
| out | 51 |
| - | 1 |

## Families for the website

Ready to paste. Plain English, no em-dashes.

**FlatCraft drives it**

- Silhouette Cameo 2: FlatCraft writes the cut job itself and sends it over USB (since 0.2.0).
- Untested so far: Silhouette Cameo 1, 3, 4, 4 Plus and 4 Pro, Cameo 5, 5 Alpha and 5 Alpha
  Plus, Cameo Pro MK-II, Portrait 1, 3 and 4. Please make a test cut first and tell us how it
  went.
- Jinka XL Pro 721 and 1351: over USB since 0.3.0, confirmed by a test cut with 0.3.1. Speed and
  force stay on the cutter's panel.
- Untested so far, since 0.3.0: the vinyl cutters that take HP-GL over USB as a printer: Skycut C16, C24 and D24, Monoprice MakerCraft, Vevor EH-720TS and
  SK-720T, USCutter MH MK2. FlatCraft sends the job over USB. Speed and force stay on the cutter's
  panel. Please make a test cut first and tell us how it went.

**Works today through the maker's app**

- All Silhouette machines, through a file for Silhouette Studio: Cameo 1 to 5 (all sizes, the
  Alpha models too), Cameo Pro MK-II, Portrait 1 to 4, Curio 1 and 2, SD and SD 2, and the
  original QuicKutz Silhouette.
- Graphtec Craft ROBO CC100, CC200, CC300 and CC330, through a file for Silhouette Studio.
- Cricut Explore (all models up to Explore 5), Maker (all models up to Maker 5), Joy, Joy Xtra,
  Joy 2 and Venture, through an SVG for Cricut Design Space.
- Brother ScanNCut CM and SDX series, through an SVG for CanvasWorkspace.
- Janome Artistic Edge, Pazzles Inspiration, Craftwell eCraft, Sizzix eclips, KNK Force 2 and XL,
  Vevor SMART1 and SMART3: an SVG for their own app or for Sure Cuts A Lot.

**Direct drive planned**

- Silhouette Portrait 2.
- Roland CAMM-1 cutters: PNC-900, PNC-950, PNC-1200, PNC-1850, CM-300, CM-400, CM-500, CX-24 to
  CX-500, GX-24, GX-300 to GX-640 and GS-24.
- USCutter MH MK1 and LaserPoint, Refine MH and RH360, Redsail RS-C series, Creation PCut CT
  series.
- Jinka JK, XL, PE/XE/HE and NXL, PixMax 720, Vevor KH-870 and the other Vevor vinyl cutters
  (375 to 1350 mm).
- KNK Zing and Zing Air, Black Cat Cougar and Lynx, BossKut Gazelle.
- Any other cutter that speaks plain HP-GL, through a generic profile.

**Direct drive possible (we need a tester or a capture)**

- Silhouette Cameo 5 Plus, Curio 1 and 2, SD and SD 2; Graphtec Craft ROBO CC100 to CC330.
- Graphtec professional cutters: CE3000, CE5000, CE6000, CE6000 Plus, CE7000, CE8000, CE LITE-50,
  Craft ROBO Pro, FC2100 to FC9000, FCX4000; SignWarehouse Vinyl Express Q-series.
- Roland GS2-24, GR and GR2 series, STIKA SV and SX, PNC-1000 and PNC-1100.
- Summa SummaSign, SummaCut, S One, S Class 1, 2 and 3; Mimaki CG series; GCC Expert, Expert II,
  Bobcat, Jaguar, Puma, Sable and Bengal; Ioline SmarTrac, Studio 8 and Classic; Houston
  Instrument DMP; Gerber enVision.
- USCutter MH400, SC2 and Titan; Vevor KW-780A; Teneth; Secabo; Liyu; GoldCut, OmniSign,
  PremierSign, PixMax (other models), Robocutters, Silver Bullet, UK Cutter, Foison, SeikiTech, HELO, ANAgraph,
  Rheinstern and Sekonic.
- KNK Klic-N-Kut original, Zing Orbit, Maxx, Maxx Air, Groove and Force; Siser Juliet and Romeo;
  LOKLiK iCraft and Crafter; Xyron Wishblade.

**Out**

- Cricut: direct drive needs Cricut's keys. The cartridge-era machines (Personal, Create,
  Expression 1 and 2, Cake, Imagine, Mini) have no vendor app left either.
- Brother ScanNCut has no live-control protocol (a file on a USB stick is the planned route);
  Brother CraftCut (Bluetooth and Artspira only), xTool M1 blade, Docrafts xCut.
- Pen plotters and engravers (HP 7470A to DraftMaster, Graphtec MP4000, Vision VE-810), Mimaki CF2
  flatbed, older Gerber sign makers.

## Table

Sorted by manufacturer, then model. "[I]" marks an inference copied from the notes. USB IDs are
`VID:PID`. "printer class" is USB class 07.

| Manufacturer | Model | Years | Protocol | Connection | Today | Direct drive | Reason |
|---|---|---|---|---|---|---|---|
| ANAgraph | AE-70e | - | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | RS-232, USB printer class | no | possible | Only Inkcut names it. |
| Black Cat | Cougar, Lynx (and older Black Cat cutters) | about 2009 | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 [I] | no | planned | HP-GL named by two cutter lists. |
| BossKut | Gazelle | about 2010 | HP-GL, [hpgl.md 1.9](hpgl.md#19-craft-cutters) | USB serial | no | planned | HP-GL named by Make The Cut. |
| Brother | CraftCut CC1 (US) / CT1 (AU) | 2023 | unknown (BLE), [brother-scanncut.md 1.3](brother-scanncut.md#13-craftcut-and-other-brother-cutters) | Bluetooth LE (Artspira app only) | no | out | No known protocol and no desktop app to hand a file to. |
| Brother | ScanNCut "DC" series (Windows 11 USB chart) | - | FCM file, SVG, [brother-scanncut.md 1.2](brother-scanncut.md#12-scanncut-dx--sdx-series-second-generation-2019-on) | USB cable; file (SVG for CanvasWorkspace) | file export (CanvasWorkspace) | out | SVG for CanvasWorkspace; which models are "DC" is unknown. |
| Brother | ScanNCut CM100DX, CM110, CM300, CM600, CM700, CM750, CM840, CM900 (EU, UK, AU, Asia) | 2013-2018 | FCM file, [brother-scanncut.md 1.1](brother-scanncut.md#11-scanncut-cm-series-first-generation-2013-on) | USB stick; wireless on some; file (SVG for CanvasWorkspace) | file export (CanvasWorkspace) | out | SVG for CanvasWorkspace; region list unverified. |
| Brother | ScanNCut CM350 (US) | 2014 | FCM file, [brother-scanncut.md 1.1](brother-scanncut.md#11-scanncut-cm-series-first-generation-2013-on) | USB stick; USB cable [I]; file (SVG for CanvasWorkspace) | file export (CanvasWorkspace) | out | SVG for CanvasWorkspace; FCM on a USB stick later. |
| Brother | ScanNCut CM550DX (US) | 2014 | FCM file, [brother-scanncut.md 1.1](brother-scanncut.md#11-scanncut-cm-series-first-generation-2013-on) | USB stick; file (SVG for CanvasWorkspace) | file export (CanvasWorkspace) | out | SVG for CanvasWorkspace. |
| Brother | ScanNCut CM650W, CM650WX (US) | 2015 | FCM file, [brother-scanncut.md 1.1](brother-scanncut.md#11-scanncut-cm-series-first-generation-2013-on) | USB stick, wireless LAN (account); file (SVG for CanvasWorkspace) | file export (CanvasWorkspace) | out | SVG for CanvasWorkspace. |
| Brother | ScanNCut DX Innov-is Edition (AU/NZ) | - | FCM file, SVG, [brother-scanncut.md 1.2](brother-scanncut.md#12-scanncut-dx--sdx-series-second-generation-2019-on) | USB stick, wireless LAN; file (SVG for CanvasWorkspace) | file export (CanvasWorkspace) | out | SVG for CanvasWorkspace. |
| Brother | ScanNCut SDX125, SDX125E, SDX125TPE (US, CA) | 2019 on | FCM file, SVG, [brother-scanncut.md 1.2](brother-scanncut.md#12-scanncut-dx--sdx-series-second-generation-2019-on) | USB stick, wireless LAN, USB cable (Windows); file (SVG for CanvasWorkspace) | file export (CanvasWorkspace) | out | SVG for CanvasWorkspace. |
| Brother | ScanNCut SDX225, SDX325, SDX330D Disney (US) | 2019 on | FCM file, SVG, [brother-scanncut.md 1.2](brother-scanncut.md#12-scanncut-dx--sdx-series-second-generation-2019-on) | USB stick, wireless LAN, USB cable (Windows); file (SVG for CanvasWorkspace) | file export (CanvasWorkspace) | out | SVG for CanvasWorkspace. |
| Brother | ScanNCut SDX85, SDX85C (US) | 2021 | FCM file, SVG, [brother-scanncut.md 1.2](brother-scanncut.md#12-scanncut-dx--sdx-series-second-generation-2019-on) | USB stick, wireless LAN; file (SVG for CanvasWorkspace) | file export (CanvasWorkspace) | out | SVG for CanvasWorkspace, or SVG straight from a stick. |
| Brother | ScanNCut SDX900, SDX1000, SDX1200, SDX2200D, SDX2250D (EU, UK, AU, MENA) | 2019 on | FCM file, SVG, [brother-scanncut.md 1.2](brother-scanncut.md#12-scanncut-dx--sdx-series-second-generation-2019-on) | USB stick, wireless LAN; file (SVG for CanvasWorkspace) | file export (CanvasWorkspace) | out | SVG for CanvasWorkspace; SDX1200 and SDX2250D read SVG from a stick. |
| Craftwell | eCraft | about 2012-2015 | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | USB (vendor-specific), SD card; file (SVG) | file export (other app) | possible | SCAL still lists it; protocol unknown. |
| Creation (PCut) | CT-630, CT-900, CT-1200 (CT, CB, CS, CTO lines) | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial FTDI, RS-232 9600 RTS/CTS | no | planned | Two real-device sources; quirks known. |
| Cricut (Provo Craft) | Cake, Cake Mini | about 2009 | encrypted, not used, [cricut.md 1.1](cricut.md#11-legacy-machines-cartridge-era) | USB serial FTDI | no | out | Same as Personal. |
| Cricut (Provo Craft) | Create | about 2008 | encrypted, not used, [cricut.md 1.1](cricut.md#11-legacy-machines-cartridge-era) | USB serial FTDI | no | out | Same. |
| Cricut (Provo Craft) | Cuttlebug | 2007 | none (manual), [cricut.md 1.1](cricut.md#11-legacy-machines-cartridge-era) | none | no | out | Manual die cutter. |
| Cricut (Provo Craft) | Explore (CXPL001) | 2014 | encrypted, not used, [cricut.md 1.2](cricut.md#12-explore-and-maker-families) | USB CDC serial `20d3:0011`; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space; direct drive needs Cricut keys. |
| Cricut (Provo Craft) | Explore 3 (CXPL203) | 2021 | encrypted, not used, [cricut.md 1.2](cricut.md#12-explore-and-maker-families) | USB, Bluetooth; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Explore 4 | 2025 | encrypted, not used, [cricut.md 1.2](cricut.md#12-explore-and-maker-families) | USB, Bluetooth [I]; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Explore 5 | 2026 | encrypted, not used, [cricut.md 1.2](cricut.md#12-explore-and-maker-families) | USB, Bluetooth [I]; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Explore Air (CXPL201) | 2014/2015 | encrypted, not used, [cricut.md 1.2](cricut.md#12-explore-and-maker-families) | USB `20d3:0013`; Bluetooth (classic); file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Explore Air 2 (CXPL202) | 2016 | encrypted, not used, [cricut.md 1.2](cricut.md#12-explore-and-maker-families) | USB `20d3:0022`; Bluetooth serial; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space; open drivers need Cricut keys. |
| Cricut (Provo Craft) | Explore One (CXPL101) | 2015 | encrypted, not used, [cricut.md 1.2](cricut.md#12-explore-and-maker-families) | USB CDC serial `20d3:0020`; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Expression (CREX001) | 2006 | encrypted, not used, [cricut.md 1.1](cricut.md#11-legacy-machines-cartridge-era) | USB serial FTDI | no | out | Same. |
| Cricut (Provo Craft) | Expression 2 (CREX002, Anniversary Edition) | 2011 | encrypted, not used, [cricut.md 1.1](cricut.md#11-legacy-machines-cartridge-era) | USB [I] | no | out | No open driver, no vendor app left. |
| Cricut (Provo Craft) | Gypsy | 2010 | none, [cricut.md 1.1](cricut.md#11-legacy-machines-cartridge-era) | USB | no | out | Handheld design device, not a cutter. |
| Cricut (Provo Craft) | Imagine (cutter with inkjet) | 2010 | encrypted, not used, [cricut.md 1.1](cricut.md#11-legacy-machines-cartridge-era) | USB (maybe `20d3:0007`) | no | out | No open driver. |
| Cricut (Provo Craft) | Joy (JCTR101) | 2020 | unknown, not used, [cricut.md 1.3](cricut.md#13-joy-family-and-venture) | Bluetooth LE only; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Joy 2 | 2026 | unknown, not used, [cricut.md 1.3](cricut.md#13-joy-family-and-venture) | Bluetooth [I]; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Joy Xtra | 2023 | unknown, not used, [cricut.md 1.3](cricut.md#13-joy-family-and-venture) | Bluetooth (USB cable in the box, use unclear); file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Maker (CXPL301) | 2017 | encrypted, not used, [cricut.md 1.2](cricut.md#12-explore-and-maker-families) | USB `20d3:0015`; Bluetooth (RN4678); file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Maker 3 (CXPL303) | 2021 | encrypted, not used, [cricut.md 1.2](cricut.md#12-explore-and-maker-families) | USB, Bluetooth; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Maker 4 | 2025 | encrypted, not used, [cricut.md 1.2](cricut.md#12-explore-and-maker-families) | USB, Bluetooth [I]; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Maker 5 | 2026 | encrypted, not used, [cricut.md 1.2](cricut.md#12-explore-and-maker-families) | USB-C, Bluetooth LE; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Cricut (Provo Craft) | Mini (CMNI001) | 2012 | encrypted, not used, [cricut.md 1.1](cricut.md#11-legacy-machines-cartridge-era) | USB | no | out | Only worked with Craft Room, which is gone. |
| Cricut (Provo Craft) | Mug Press, EasyPress, Hat Press | 2021 on | none, [cricut.md 1.4](cricut.md#14-other-cricut-products) | USB HID `20d3:0202` (Mug Press) | no | out | Heat presses, not cutters. |
| Cricut (Provo Craft) | Personal (CRV001) | 2005/2006 | encrypted, not used, [cricut.md 1.1](cricut.md#11-legacy-machines-cartridge-era) | USB serial FTDI (200000 baud) | no | out | Encrypted, needs Cricut keys; no vendor app left. |
| Cricut (Provo Craft) | StickerPix (CSTP401) | 2025/2026 | encrypted or none, [cricut.md 1.4](cricut.md#14-other-cricut-products) | Bluetooth serial | no | out | Sticker printer on its own media; encrypted layer. |
| Cricut (Provo Craft) | Venture | 2023 | unknown, not used, [cricut.md 1.3](cricut.md#13-joy-family-and-venture) | USB, Bluetooth; file (SVG for Design Space) | file export (Design Space) | out | SVG for Design Space. |
| Docrafts | xCut digital cutter, xCut Xpress | - | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | - | no | out | No information. |
| Foison | C48 | - | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | RS-232 19200 | no | possible | Snippet only. |
| GCC | Bobcat (Bob cat 60) | 2000s | HP-GL, [hpgl.md 1.6](hpgl.md#16-gcc-great-computer-corp-taiwan) | RS-232 | no | possible | Only Inkcut names the language. |
| GCC | Expert 24 (Expert, Expert LX) | 2000s | HP-GL, [hpgl.md 1.6](hpgl.md#16-gcc-great-computer-corp-taiwan) | RS-232 9600 8N1 (RTS asserted), USB (class unknown) | no | possible | One reverse-engineering source. |
| GCC | Expert II 24, Expert II 52 (LX) | 2010s on | HP-GL, [hpgl.md 1.6](hpgl.md#16-gcc-great-computer-corp-taiwan) | USB, RS-232 (USB on turns serial off) | no | possible | Manual names the languages, not the commands. |
| GCC | Jaguar (J2, IV, V), Puma (II, III, IV), Sable, Bengal | 2000s on | HP-GL, [hpgl.md 1.6](hpgl.md#16-gcc-great-computer-corp-taiwan) | USB, RS-232, Ethernet (Jaguar V) [I] | no | possible | No manual or report found. |
| Generic | Any HP-GL cutter (`IN SP PU PD PA` core) | - | HP-GL, [hpgl.md 1.1](hpgl.md#11-generic-and-hp) | USB printer class, USB serial, RS-232, parallel | no | planned | The common core works on every source; the generic profile is the fallback. |
| Gerber | enVision 375 (and GS/GSP sign makers) | 1990s-2000s | HP-GL, DM/PL, [hpgl.md 1.7](hpgl.md#17-ioline-houston-instrument-gerber) | RS-232 9600 8N1 | no | possible | One report: HP-GL worked; native language unknown. |
| Gerber | Other GSP sign makers (Sprint, 4B, Signmaker IV) | 1980s-2000s | Gerber proprietary, [hpgl.md 1.7](hpgl.md#17-ioline-houston-instrument-gerber) | RS-232 | no | out | Native language undocumented. |
| GoldCut | GoldCut cutters | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 | no | possible | Rebrand of the OEM class; one source. |
| Graphtec | CE LITE-50, 20 in | about 2014-2020 | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB 2.0 only; USB stick port (GP-GL `.plt` files) | no | possible | USB only, no tester; a `.plt` file on a stick is a later file path. |
| Graphtec | CE3000 -40/-60/-120/-120AP, CE3000Mk2 -60/-120 | about 2002-2007 | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB printer class (`USBPRINT\GRAPHTECCE3000...`), RS-232 | no | possible | Printer class like the CE6000; no manual read. |
| Graphtec | CE5000 -40/-60/-120/-120AP | about 2007-2011 | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB printer class, RS-232 | no | possible | Official GP-GL command table; no tester. HP-GL mode (`VS`, `FS` levels) as fallback. |
| Graphtec | CE6000 -40/-60/-120/-120AMO/-120AP ("E-Class") | about 2011-2016 | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB printer class, CE6000-60 `0b4d:1122`; RS-232 | no | possible | Best documented CE (real-device reports); GP-GL force and speed path unproven. HP-GL is the factory default mode. |
| Graphtec | CE6000 Plus -40/-60/-120 | about 2016-2019 | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB (maybe `0b4d:1122`), RS-232 | no | possible | Assumed same as CE6000; manual not readable. HP-GL mode too. |
| Graphtec | CE7000 -40/-60/-130/-160 (also "Plus" bundles) | about 2018-2023 | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB 2.0, Ethernet TCP 9100, RS-232 optional | no | possible | LAN and USB; Simple mode turns off LAN; no tester. HP-GL mode too. |
| Graphtec | CE8000 -40/-60/-130 (also "Plus" bundles) | about 2022 on | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB, LAN TCP 9100 | no | possible | Most open documentation (SDK, TCP drivers); no tester. |
| Graphtec | Craft ROBO CC100-20, A4 | 2004 | Silhouette GPGL, Craft ROBO class, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB 1.1 (PID unknown; `0b4d:110a` per one device report); RS-232 9600 8N2; file (DXF or SVG for Silhouette Studio) | file export (Silhouette Studio) | possible | Needs a tester. |
| Graphtec | Craft ROBO CC200-20, A4 | 2007 | Silhouette GPGL, Craft ROBO class, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB 2.0 full speed `0b4d:110a`; file (DXF or SVG for Silhouette Studio) | file export (Silhouette Studio) | possible | Robocut bytes differ, axis order unclear. |
| Graphtec | Craft ROBO CC300-20 ("Craft Robo Lite"), A4 | 2009 | Silhouette GPGL, Craft ROBO class, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB 2.0 full speed `0b4d:111a`; file (DXF or SVG for Silhouette Studio) | file export (Silhouette Studio) | possible | Speed has only 7 levels. |
| Graphtec | Craft ROBO CC330-20 / CC330L-20, A4 | 2009 | Silhouette GPGL, Craft ROBO class, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB 2.0 full speed (PID unknown, maybe `111c`), SD card; HP-GL mode reported over CH340 USB serial at 38400; file (DXF or SVG for Silhouette Studio) | file export (Silhouette Studio) | possible | HP-GL mode is a fallback. |
| Graphtec | Craft ROBO Pro (CE3000-40-CRP), 15 in | about 2006-2008 | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB printer class (`USBPRINT\GRAPHTECCE3000-40-CR...`) | no | possible | Close to the CE5000-40-CRP; GP-GL or HP-GL set on the panel. |
| Graphtec | Craft ROBO Pro S / Craft ROBO Pro (CE5000-40-CRP), 15 in | about 2008-2011 | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB printer class (`USBPRINT\GRAPHTECCE5000-40-CR...`), RS-232; HP-GL mode over USB | no | possible | Official GP-GL command table exists; no tester, step size unknown. |
| Graphtec | FC2100-50/-60A/-90A/-120, FC3100-120 (Cutting Pro) | 1990s | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | RS-232, parallel | no | possible | GP-GL documented (FC2100 manual); serial only, no tester. HP-GL mode too. |
| Graphtec | FC2200, FC2250 | 1990s | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | RS-232, parallel | no | possible | Likely the FC2100 GP-GL; nobody to test. |
| Graphtec | FC4100, FC4200, FC4210 | late 1990s-2000s | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | RS-232, parallel, USB on later units | no | possible | Serial or parallel transport needed; no manual read. |
| Graphtec | FC5100, FC7000 | 2000s | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | RS-232, USB | no | possible | No manual read, no tester. |
| Graphtec | FC8000 -60/-75/-100/-130/-160 | about 2009-2014 | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB, LAN, RS-232; parallel on some (HP-GL doc) | no | possible | Same family as FC8600; no tester. HP-GL mode (auto switch) also possible. |
| Graphtec | FC8600 -60/-75/-100/-130/-160 | about 2014-2019 | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB 2.0, Ethernet (TCP 9100 likely), RS-232 | no | possible | Manual read; force over 38 steps needs the right command; no tester. |
| Graphtec | FC9000 -75/-100/-140/-160 | 2019 on | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB, LAN TCP 9100 | no | possible | SDK-era machine; an open TCP driver exists; no tester. |
| Graphtec | FCX4000 flatbed (an FCX2000 is said to exist) | 2010s on | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB, LAN [I] | no | possible | Tool commands unknown; flatbed media handling differs. |
| Graphtec | MP4100, MP4200, MP4300, MP4400 pen plotters | about 1988-1990 | GP-GL (pen plotter), [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | RS-232, GP-IB, parallel | no | out | Pen plotter, not a cutter. |
| HELO | HSP-720 "Rabbit" | - | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 | no | possible | 1000 per inch reported; one source. |
| Hotpo | cutters | - | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | - | no | out | No information. |
| Houston Instrument | DMP-40V and DMP series | 1980s-1990s | HP-GL, DM/PL, [hpgl.md 1.7](hpgl.md#17-ioline-houston-instrument-gerber) | RS-232 | no | possible | DM/PL documented; old hardware. |
| HP | 7470A, 7475A pen plotters | 1982-1990s | HP-GL, [hpgl.md 1.1](hpgl.md#11-generic-and-hp) | RS-232, HP-IB | no | out | Pen plotter, not a cutter. |
| HP | 7585B, 7586B, DraftMaster pen plotters | 1980s-1990s | HP-GL, [hpgl.md 1.1](hpgl.md#11-generic-and-hp) | RS-232, HP-IB | no | out | Pen plotters; listed because Summa and Ioline emulate them. |
| Ikonic | cutters | - | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | - | no | out | No information. |
| Ioline | Classic (Inkcut name), FlexJet | - | HP-GL, DM/PL, [hpgl.md 1.7](hpgl.md#17-ioline-houston-instrument-gerber) | RS-232 | no | possible | Only Inkcut names them. |
| Ioline | SmarTrac I, SmarTrac S | 1990s | HP-GL, DM/PL, [hpgl.md 1.7](hpgl.md#17-ioline-houston-instrument-gerber) | RS-232 9600 8N1 CTS, parallel | no | possible | Serial and language documented; no host force or offset. |
| Ioline | Studio 8 | 2000s | HP-GL, DM/PL, [hpgl.md 1.7](hpgl.md#17-ioline-houston-instrument-gerber) | RS-232, parallel | no | possible | As SmarTrac. |
| Janome | Artistic Edge 12, Artistic Edge 15 | about 2015 | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | USB; Edge 15 also wireless; file (SVG) | file export (other app) | possible | Artistic SimpleCut or SCAL import SVG. |
| Jinka | JK, XL, PE/XE/HE, NXL; PixMax 720 (a rebadged JK721) | 2000s-2022 | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial CH340/CH341 `1a86:7523` (9600 8N1, RTS/CTS), RS-232 | no | planned | Serial link, so 0.4.0. A CR after each command stops crashes on long jobs. |
| Jinka | XL Pro / PRO 721, 1351 | about 2023 on | HP-GL, [hpgl.md 1.10](hpgl.md#110-readiness-for-an-untested-preset-2026-12-18) | USB printer class `0483:5750` in the panel's "Printer" USB mode | direct (USB) | supported | USB preset in 0.3.0, confirmed by a test cut with 0.3.1 on both models (#53). Speed and force stay on the panel. |
| KNK (Klic-N-Kut) | Force 2, XL | - | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | file (SVG) | file export (other app) | possible | SCAL or Easy Cut Studio drive them; protocol unknown. |
| KNK (Klic-N-Kut) | Force, Force Ultimate | about 2016 | network job upload, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | Wi-Fi or Ethernet only (built-in Raspberry Pi) | no | possible | Network job upload partly known; SCAL does it; needs a capture. |
| KNK (Klic-N-Kut) | Klic-N-Kut original | about 2006 | KNK HP-GL variant [I], [hpgl.md 1.9](hpgl.md#19-craft-cutters) | RS-232 (USB-serial adapter) | no | possible | Probably the Zing dialect; a tester with a serial cable settles it. |
| KNK (Klic-N-Kut) | Maxx, Maxx Air 15 / 24, ACS Eagle, Groove, Groove-E | 2000s, discontinued | KNK HP-GL variant [I], [hpgl.md 1.9](hpgl.md#19-craft-cutters) | RS-232 (adapter); Maxx Air also USB, Bluetooth | no | possible | Likely the KNK HP-GL variant; no protocol stated. |
| KNK (Klic-N-Kut) | Zing Orbit | 2010s | HP-GL with the KNK `ZG;` wrapper [I], [hpgl.md 1.9](hpgl.md#19-craft-cutters) | USB serial FTDI (D2XX); Wi-Fi serial bridge | no | possible | Same family; Wi-Fi bridge port unknown. |
| KNK (Klic-N-Kut) | Zing, Zing Air (Z1450; also Janome KNK ZingAir) | about 2011, discontinued | HP-GL with the KNK `ZG;` wrapper, [hpgl.md 1.9](hpgl.md#19-craft-cutters) | USB serial FTDI 57600; Wi-Fi (Air); Bluetooth adapter | no | planned | HP-GL after `ZG;`, job ends `@`; works in real-device reports. |
| Liyu | SC-631E, SC-631 (SC series) | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial (CH341 or FTDI), RS-232 | no | possible | Only SignCut and an Inkcut table name it. |
| LOKLiK | Crafter (CM1), Crafter 2 | about 2022 | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | USB, Bluetooth | no | possible | Same family as the iCraft [I]. |
| LOKLiK | iCraft | about 2023 | Grbl G-code, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | USB serial CH340, Bluetooth, Wi-Fi | no | possible | Grbl G-code if the teardown holds; tester needed. |
| Mimaki | CF2 flatbed | - | MGL-IIc3, [hpgl.md 1.4](hpgl.md#14-mimaki) | - | no | out | Flatbed table, not a roll or craft cutter. |
| Mimaki | CG-45ST, CG-60ST, CG-100ST, CG-130ST | 1990s-2000s | MGL-IIc (HP-GL), [hpgl.md 1.4](hpgl.md#14-mimaki) | RS-232 | no | possible | MGL-IIc commands known by name, argument units not. |
| Mimaki | CG-60SR, CG-60SRII, CG-60SRIII, CG-75SRIII, CG-130SRIII | 2000s on | MGL-IIc (HP-GL), [hpgl.md 1.4](hpgl.md#14-mimaki) | RS-232, USB (VID `0a50`, driver on Windows) | no | possible | Host override exists; argument units need a FineCut capture. |
| Mimaki | CG-75ML | 2010s | MGL-IIc (HP-GL), [hpgl.md 1.4](hpgl.md#14-mimaki) | RS-232, USB | no | possible | Not read; same family [I]. |
| Mimaki | CG-AR (CG-60AR, CG-130AR) | 2020s | MGL-IIc (HP-GL), [hpgl.md 1.4](hpgl.md#14-mimaki) | RS-232, USB, Ethernet | no | possible | Same; LAN details unknown. |
| Mimaki | CG-FX, CG-FXII (CG-75FX, CG-130FX, CG-160FX) | 2000s | MGL-IIc (HP-GL), [hpgl.md 1.4](hpgl.md#14-mimaki) | RS-232, USB (VID `0a50`) | no | possible | Same as SR. |
| Monoprice | MakerCraft (a rebadged Skycut) | 2010s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB printer class `0483:5750` | direct (USB) | untested | USB preset in 0.3.0 (shared with Skycut), not tested on this machine yet. |
| OmniSign | OmniSign cutters | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 | no | possible | Rebrand of the OEM class; one source. |
| Pazzles | Inspiration, Inspiration Pro, Inspiration Vue | 2008-2016 | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | USB 2 (FTDI `0403:6001` through D2XX, reported); file (SVG) | file export (other app) | possible | InVue or SCAL take the SVG; protocol unknown. |
| PixMax | PixMax cutters (the 720: see Jinka JK) | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 | no | possible | Rebrand of the OEM class; one source. |
| PremierSign | PremierSign cutters | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 | no | possible | Rebrand of the OEM class; one source. |
| QuicKutz | Silhouette ("Original Silhouette"), about 8 in | 2009 | Silhouette GPGL, Craft ROBO class [I], [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB (PID unknown); file (DXF or SVG for Silhouette Studio) | file export (Silhouette Studio) | possible | Probably a rebadged Craft ROBO. |
| Redsail | RS360C, RS450C, RS500C, RS720C, RS800C, RS1120C, RS1360C, RS1600C, RS2000C (and RS-C Plus) | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial CH340 `1a86:7523`, RS-232 | no | planned | CH340 confirmed by two sources. |
| Refine | MH-365, MH-721, MH-871, MH-1351 (also EH and CTO lines) | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial CH341, RS-232 | no | planned | OEM of the USCutter MH. |
| Refine | RH360 | - | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 | no | planned | DM/PL only; one report with a capture. |
| Rheinstern | LB-720A | - | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | RS-232, USB printer class | no | possible | Only Inkcut names it. |
| Robocutters | Robocutters cutters | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 | no | possible | Rebrand of the OEM class; one source. |
| Roland DG | CM-500, CM-400, CM-300 (CM-24 by Inkcut name) | 1998 | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | Parallel, RS-232 | no | planned | Vendor command list. |
| Roland DG | CX-24, CX-300, CX-400, CX-500 (CAMM-1 Pro) | 2000s | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | Parallel, RS-232; USB `0b75:0302` on CX-300/400/500 (one listing) | no | planned | cammcut drives a CX-24 through a USB-parallel adapter. |
| Roland DG | GR-420, GR-540, GR-640 | 2000s-2010s | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | Parallel, RS-232, USB [I] | no | possible | One user report; no manual read. |
| Roland DG | GR2-540, GR2-640 | 2021-2022 | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | USB, RS-232, Ethernet | no | possible | Language not confirmed. |
| Roland DG | GS-24 (CAMM-1 Servo) | about 2014 | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | USB 2.0 full speed (printer class [I], `/dev/usb/lp0`) | no | planned | Vendor specs plus Linux reports. |
| Roland DG | GS2-24 | 2022 | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | USB 2.0, Ethernet | no | possible | Ethernet protocol and port unknown. |
| Roland DG | GX-24 (CAMM-1 Servo) | 2005 | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | USB 1.1, RS-232 | no | planned | Vendor guide; host force behaviour needs a test. |
| Roland DG | GX-300, GX-400, GX-500, GX-640 (CAMM-1 Servo) | 2010 | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | USB printer class, RS-232 | no | planned | Vendor manual names USB printer class. |
| Roland DG | PNC-1000, PNC-1100 | 1990s | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | RS-232, parallel | no | possible | No Roland manual found; one user report. |
| Roland DG | PNC-1850, PNC-1200 | 1990s | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | Parallel, RS-232 | no | planned | Vendor command list. |
| Roland DG | PNC-900 (CAMM-1) | 1993 | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | Parallel, RS-232 (DB-25) | no | planned | CAMM-GL III, full vendor command list. |
| Roland DG | PNC-950 (CAMM-1) | 1994 | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | Parallel, RS-232 | no | planned | Vendor list plus a real-device capture. |
| Roland DG | STIKA SV-8, SV-12, SV-15 | 2005 | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | USB 1.1 (printer class [I]) | no | possible | Command set and X/Y swap need a capture. |
| Roland DG | STIKA SX-8, SX-12, SX-15 | 2010s | CAMM-GL III (HP-GL), [hpgl.md 1.2](hpgl.md#12-roland-dg) | USB | no | possible | No source found. |
| Secabo | C30, C60, C60 V, C120, CIII, S60, S120, T60, T120 | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial (internal), RS-232 (C60 V up to 115200) | no | possible | Snippets only. |
| SeikiTech | SK-870T | - | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 | no | possible | Rebrand of the OEM class; one source. |
| Sekonic | SPL-450 | - | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | RS-232, USB printer class | no | possible | Only Inkcut names it. |
| SignWarehouse | Vinyl Express Q60, Q75, Q100, Q130, Q160, Qe60 | 2000s-2010s | Graphtec GP-GL, [graphtec-gpgl.md 1](graphtec-gpgl.md#1-models-table) | USB, RS-232 [I] | no | possible | GP-GL strings work on a Q160 (forum); Graphtec origin forum-level only. |
| Silhouette | "Joy" (no such product) | - | none, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | n/a | no | out | No such Silhouette product; Joy is a Cricut line. |
| Silhouette | Alta (3D printer) | - | none, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | n/a | no | out | FDM 3D printer, not a cutter. |
| Silhouette | Cameo 1 (original Cameo), 12 in | 2011 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:1121`, printer class; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. Cameo 2 bytes, new PID, 9 mm left margin. |
| Silhouette | Cameo 2 ("the new Silhouette CAMEO", CAMEO-2), 12 in | 2014 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:112b`, printer class; file (`.gpgl`); file (DXF or SVG for Silhouette Studio) | direct (File Output) | supported | FlatCraft drives it: File Output GPGL, and direct USB since 0.2.0. |
| Silhouette | Cameo 3, 12 in | 2015 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:112f`, printer class; Bluetooth SPP; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. Cameo3+ dialect: tool argument, `J`, `TF`. |
| Silhouette | Cameo 4 Plus, 15 in | 2020 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:1138` (tables only); Bluetooth; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. Cameo4+, 15 in profile. |
| Silhouette | Cameo 4 Pro, 24 in | 2020 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:1139` (tables only); Bluetooth; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. Cameo4+, 600 mm cuttable. |
| Silhouette | Cameo 4, 12 in | 2019 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:1137`, printer class; Bluetooth; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. Cameo4+ dialect. |
| Silhouette | Cameo 5 Alpha Plus, 15 in | 2025 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `3844:0002`; Bluetooth; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. As Alpha. |
| Silhouette | Cameo 5 Alpha, 12 in | 2025 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `3844:0001`; Bluetooth SPP, BLE; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. Cameo4+, new VID, force 1-40. |
| Silhouette | Cameo 5 Plus, 15 in | 2023 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:1141` (tables only); Bluetooth; file (DXF or SVG for Silhouette Studio) | file export (Silhouette Studio) | possible | PID needs an `lsusb`. |
| Silhouette | Cameo 5, 12 in | 2023 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:1140`; Bluetooth SPP, BLE; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. Plain `M`/`D` cut proven by Sillinux. |
| Silhouette | Cameo Pro MK-II, 24 in | 2025 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:1146`; Bluetooth; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. Cameo4+; heat pen and power tools out of scope. |
| Silhouette | Curio 2, 12x12 in flatbed | 2023 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB (PID unknown); Bluetooth; file (DXF or SVG for Silhouette Studio) | file export (Silhouette Studio) | possible | No PID, no protocol report. |
| Silhouette | Curio, 8.5 in flatbed | 2015 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:112c`; file (DXF or SVG for Silhouette Studio) | file export (Silhouette Studio) | possible | Platform height and tools need a capture. |
| Silhouette | Portrait 1, 8 in | 2012 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:1123`, printer class; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. Cameo 2 bytes, 206 mm width. |
| Silhouette | Portrait 2, 8 in | 2017 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:1132`; BLE on some units; file (DXF or SVG for Silhouette Studio) | file export (Silhouette Studio) | planned | Manual blade first, AutoBlade `J1`+`TF` later. |
| Silhouette | Portrait 3, 8 in | 2019 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:113a`; Bluetooth; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. Cameo4+, one holder. |
| Silhouette | Portrait 4, 8.5 in | 2023 | Silhouette GPGL, [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:113f` (or `0b4d:113b`, one owner); Bluetooth; file (DXF or SVG for Silhouette Studio) | direct (USB); file export (Silhouette Studio) | untested | USB preset in 0.2.0, not tested on this machine yet. Cameo4+, one holder. |
| Silhouette | SD (SD 1; a rebadged Graphtec CC330), about 8 in | 2008-2010 | Silhouette GPGL, Craft ROBO class [I], [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:111c`; file (DXF or SVG for Silhouette Studio) | file export (Silhouette Studio) | possible | Craft ROBO class, needs a tester. |
| Silhouette | SD 2, about 8 in | unknown | Silhouette GPGL, Craft ROBO class [I], [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB `0b4d:111d`; file (DXF or SVG for Silhouette Studio) | file export (Silhouette Studio) | possible | Only a PID known. |
| Silver Bullet | Silver Bullet cutters | - | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 | no | possible | Likely HP-GL; needs one confirmation. |
| Siser | Juliet, 12 in | about 2019 on | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | USB, Wi-Fi, USB stick (no VID found) | no | possible | SCAL and Easy Cut Studio drive it; a USB capture is needed. |
| Siser | Leonardo Design Studio (software) | - | SVG import, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | file (SVG) | file export (other app) | - | Imports SVG; the route for Juliet and Romeo until the protocol is known. |
| Siser | Romeo, 24 in | about 2019 on | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | USB, Wi-Fi, USB stick (no VID found) | no | possible | As Juliet. |
| Sizzix | Big Shot, Make Street | - | none (manual), [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | - | no | out | Manual die cutter, or no information. |
| Sizzix | eclips (EC-C1200), eclips2 (EC-C1400) | about 2010 and 2014 | proprietary, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | USB 2.0 (vendor-specific); eclips2 also Bluetooth; file (SVG) | file export (other app) | possible | eCAL imports SVG [I]; no direct drive. |
| Skycut | C16, C24, D24 (controller SKY32 Vi) | 2010s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB printer class `0483:5750` | direct (USB) | untested | USB preset in 0.3.0, not tested on this machine yet. Two real-device reports; no homing switches. |
| Summa | S Class 2 D and T series | 2010s | HP-GL, DM/PL, [hpgl.md 1.3](hpgl.md#13-summa) | RS-232, USB, Ethernet | no | possible | TCP port unknown. |
| Summa | S Class 3 D and T series | 2020s | HP-GL, DM/PL, [hpgl.md 1.3](hpgl.md#13-summa) | USB, Ethernet | no | possible | TCP port unknown. |
| Summa | S Class D60-D160, T75-T160 | 2000s | HP-GL, DM/PL, [hpgl.md 1.3](hpgl.md#13-summa) | RS-232, USB | no | possible | Same family; T models need no offset. |
| Summa | S One D60, D120, D140, D160 | 2010s on | HP-GL, DM/PL, [hpgl.md 1.3](hpgl.md#13-summa) | USB, RS-232 | no | possible | Same family; no S One manual read. |
| Summa | SummaCut D60, D120, D140 (and D60R, D120R, D140R) | 2000s-2010s | HP-GL, DM/PL, [hpgl.md 1.3](hpgl.md#13-summa) | RS-232 (8N2); USB `099f:0100`-`0104`, vendor or printer class (menu) | no | possible | Same as SummaSign; serial stop bits need a check. |
| Summa | SummaSign D610 and siblings (D750, D1010, D1300 class) | 1990s-2000s | HP-GL, DM/PL, [hpgl.md 1.3](hpgl.md#13-summa) | RS-232 | no | possible | HP-GL documented; host force and offset unknown. |
| Summa | T600 (Inkcut name) | - | HP-GL, DM/PL, [hpgl.md 1.3](hpgl.md#13-summa) | RS-232 | no | possible | Only Inkcut names it. |
| Sunmade | cutters | - | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | - | no | out | No information. |
| Teneth | Mini140Plus and film cutters | - | HP-GL, DM/PL, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | Bluetooth (phone app), Wi-Fi | no | possible | "DM-PL/HP-GL" over Bluetooth; needs a tester. |
| Teneth | TH740, TH1350 and similar roll cutters | 2010s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial [I], RS-232 | no | possible | HP-GL from one SignMaster mention and shop listings. |
| UK Cutter | MH, EH, SC, CTO lines | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 | no | possible | Rebrand of the OEM class; one source. |
| USCutter | LaserPoint, LaserPoint II (24, 34, 53 in) | 2000s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial, RS-232 | no | planned | Real-device report: end with an absolute `PU`. |
| USCutter | MH-365, MH-721, MH-871 MK2 | 2015 on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB printer class `7447:5419`, RS-232 | direct (USB) | untested | USB preset in 0.3.0, not tested on this machine yet. Printer class seen by several users; LF after each command. |
| USCutter | MH-365, MH-721, MH-871, MH-1351 (MK1) | 2000s-2015 | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial (vendor driver; FTDI or PL2303 `067b:2303`), RS-232 | no | planned | HP-GL core known from several sources. |
| USCutter | MH400 | 2010s | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB, RS-232 | no | possible | Dialect and units not stated in its manual. |
| USCutter | SC, SC2 (SC2-24, SC2-34, SC2-53) | 2010s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB serial or printer class [I], RS-232 | no | possible | Board not identified. |
| USCutter | Titan 1, 2, 3 | 2010s on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB, RS-232, Ethernet (Titan 3) [I] | no | possible | No manual or report found. |
| Vevor | EH-720TS | 2020s | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB printer class `0483:5750` (never replies), RS-232 | direct (USB) | untested | USB preset in 0.3.0, not tested on this machine yet. Detailed real-device notes. |
| Vevor | KH-870 (D-type board, USB product "CH554_CDC") | 2020s | DM/PL native, HP-GL, [hpgl.md 1.10](hpgl.md#110-readiness-for-an-untested-preset-2026-12-18) | USB `0483:5750` with a printer-class interface that needs CDC requests first | no | planned | CDC set-up and DM/PL, so 0.4.0. |
| Vevor | KW-780A | 2020s | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB (macOS shows "CH554_CDC"), RS-232 38400 | no | possible | One report, USB side unclear. |
| Vevor | SK-720T | 2020s | HP-GL, [hpgl.md 1.10](hpgl.md#110-readiness-for-an-untested-preset-2026-12-18) | USB printer class `0483:5750`, no CDC set-up | direct (USB) | untested | USB preset in 0.3.0, not tested on this machine yet. One open-source tool cuts with it: 16 byte writes with 10 ms pauses, CR LF after each command. |
| Vevor | SMART1, SMART3 (Inkcut "Smart 1" preset) | about 2024 | unknown, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | U-disk, USB, BLE 4.2; Inkcut preset says parallel; file (SVG) | file export (other app) | possible | Vendor app or Easy Cut Studio import the SVG; protocol unknown. |
| Vevor | Vinyl cutters 375, 720, 870, 1350 mm (KH/EH style, 14/28/34/53 in) | 2016 on | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | USB printer class `0483:5750` (reported), some FTDI; RS-232 | no | planned | Several real-device reports. |
| Vision | VE-810 (XD) engraver | - | HP-GL, DM/PL, [hpgl.md 1.8](hpgl.md#18-chinese-mh-family-and-rebrands) | RS-232 | no | out | Engraver, not a cutter. |
| xTool | M1, M1 Ultra (laser plus blade) | 2022 on | closed, [other-craft-cutters.md 1](other-craft-cutters.md#1-models) | USB, Wi-Fi | no | out | Closed protocol; blade only through xTool software. |
| Xyron | Wishblade | unknown, discontinued | Silhouette GPGL, Craft ROBO class [I], [silhouette-gpgl.md 1.1](silhouette-gpgl.md#11-table) | USB (PID unknown) | no | possible | Listed by Silhouette with the older QuicKutz and Graphtec models; probably a Craft ROBO; needs an `lsusb`. |

## Conflicts between the docs

Every place where two notes (or a note and the presets or the brief) disagreed, and what this list
and the notes now say. Conflicts inside one note stay in that note's own contradictions section.

### Status and ownership

| # | Topic | One side | Other side | Resolution |
|---|---|---|---|---|
| 1 | What "supported" means for Silhouette | `silhouette-gpgl.md`: only the Cameo 2; "no Silhouette model needs" file export | Presets: Silhouette Studio Basic (DXF) and Designer (SVG) exist; SA-OLD: Studio drives every Silhouette and Craft ROBO CC100-CC300 | Same rule as Cricut: supported through the Studio presets, direct status in Reason. `silhouette-gpgl.md` now says its Status column is the direct-drive status. |
| 2 | Craft ROBO CC100/200/300/330 | `other-craft-cutters.md`: planned, one row with the Craft ROBO Pro | `silhouette-gpgl.md`: possible, CC rows; Pro is CE class | Silhouette note owns them: supported via Studio, direct possible. The Craft ROBO Pro goes to `graphtec-gpgl.md` (possible). Row removed from `other-craft-cutters.md`. |
| 3 | Silhouette SD | `hpgl.md`: 12 in, out (HP-GL view only) | `silhouette-gpgl.md`: about 8 in, possible | Silhouette note wins (vinyl 206 mm, 7.4 x 10 in mat). Now supported via Studio. `hpgl.md` row replaced by a pointer. |
| 4 | Xyron Wishblade | `other-craft-cutters.md`: possible, "said to be a Craft ROBO" | `graphtec-gpgl.md` 7.17: no source, left out | SA-OLD lists it with the older QuicKutz and Graphtec models. Row moved to `silhouette-gpgl.md` 1.1, possible; both other notes point there. |
| 5 | Siser Juliet / Romeo | Retailers file them under Graphtec | `other-craft-cutters.md`: protocol unknown, possible | Stays only in `other-craft-cutters.md`, possible; `graphtec-gpgl.md` notes now point there. |
| 6 | KNK Zing, Zing Air, Zing Orbit, Maxx, Groove, original | `other-craft-cutters.md`: own rows; Zing Orbit, Groove-E, Maxx "file export" | `hpgl.md` 1.9: Zing planned, Orbit and Maxx possible | HP-GL family, so `hpgl.md` 1.9 owns them (Zing planned, the rest possible). Facts merged there (Z1450, Janome name, Bluetooth adapter, 38 speeds, Maxx Air). Manufacturer written "KNK (Klic-N-Kut)"; the notes use both "AccuGraphic (KNK)" and "Klic-N-Kut (KNK)". |
| 7 | KNK Force | `hpgl.md`: out, "only by replacing the Pi firmware" | `other-craft-cutters.md`: possible, network upload, SCAL does it | Not HP-GL, so `other-craft-cutters.md` owns it: possible. knkforce facts moved there. |
| 8 | KNK Force units | `hpgl.md` (KF code): about 1000 per inch | `other-craft-cutters.md` (KFF): 1016 per inch | Unresolved; both kept with their source (other-craft C3). |
| 8a | KNK Force width | `hpgl.md` (KF code): 24 in | `other-craft-cutters.md` (KFF): 15 to 16 in | Unresolved; both kept in the `other-craft-cutters.md` row. |
| 9 | Black Cat | `hpgl.md`: "Black Cat (old)" in a rebrand row, possible | `other-craft-cutters.md`: Cougar, Lynx, planned, two lists | One `hpgl.md` row, planned (two sources name HP-GL). |
| 10 | BossKut Gazelle | only `other-craft-cutters.md`, planned, "HP-GL note" | not in `hpgl.md` | Moved to `hpgl.md` 1.9, planned. |
| 11 | Teneth roll cutters | `other-craft-cutters.md`: planned | `hpgl.md`: TH740/TH1350 possible | `hpgl.md` owns: possible. The SignMaster fact moved with it. |
| 12 | Vevor roll cutters | `other-craft-cutters.md`: planned | `hpgl.md`: planned | Agree; one `hpgl.md` row. |
| 13 | Vevor Smart 1 | `hpgl.md`: Inkcut preset, parallel port, HP-GL, possible | `other-craft-cutters.md`: SMART1/3 with U-disk, USB, BLE, own app, file export | One row in `other-craft-cutters.md`, file export. The Inkcut preset does not fit this hardware [I]; kept as a fact. |
| 14 | Pazzles, Craftwell eCraft, Sizzix eclips | `hpgl.md`: possible (need a capture) | `other-craft-cutters.md`: file export | Not HP-GL, so `other-craft-cutters.md` owns them: file export. Facts merged (FTDI D2XX, vendor-specific USB). Years: eCraft "about 2012" vs "2013-2015", Pazzles "2008-2015" vs Vue "2016"; both kept. |
| 15 | Silver Bullet | `hpgl.md` rebrand row | `other-craft-cutters.md` own row | Agree (possible); one `hpgl.md` row. |
| 16 | Graphtec CE/FC in HP-GL mode | `hpgl.md` 1.5 rows (possible) | `graphtec-gpgl.md` rows (possible) | Graphtec note owns the rows; HP-GL mode is a note in Connection or Reason, as `hpgl.md` 1.5 already says. |
| 17 | Cameo 2 USB timing | `silhouette-gpgl.md`: "USB is M3" | Brief: USB comes in 0.2.0 | Uses 0.2.0. The note was not changed. |
| 17a | Jinka | This list and `hpgl.md` before the Jinka pass: one "Jinka cutters" rebrand row, USB serial, possible | `hpgl.md` 1.8 and 1.10 after the Jinka pass (`jinka.md`, 2026-12-18): JK, XL, PE/XE/HE and NXL on USB serial (planned, 0.4.0); XL Pro / PRO 721 and 1351 on USB printer class `0483:5750` (untested then, confirmed with 0.3.1) | `hpgl.md` wins: two rows here as there. The PixMax 720 (a rebadged JK721) joins the JK row; the PixMax row keeps the other models. |

### IDs, dialect and units

| # | Topic | One side | Other side | Resolution |
|---|---|---|---|---|
| 18 | PID `0b4d:110a` | `graphtec-gpgl.md` (DIM device report): CC100 | `silhouette-gpgl.md`, usb.ids, udev: CC200 | CC200 row shows `110a`; CC100 row says "per one device report". Unresolved (graphtec 7.10). |
| 19 | CC330 connection | `silhouette-gpgl.md`: USB 2.0 full speed (vendor manual) | `hpgl.md` (RLAB): CH340 USB serial at 38400, HP-GL | Both kept in the row; a `lsusb` settles it. |
| 20 | Craft ROBO Pro model number | `silhouette-gpgl.md`: one row CE5000-40-CRP | `graphtec-gpgl.md`: CE3000-40-CRP and CE5000-40-CRP (Pro S) | Graphtec note owns: two rows (graphtec 7.9). |
| 21 | CE6000 Ethernet | `hpgl.md`: "ETH on some" | `graphtec-gpgl.md`: no LAN on CE6000 (vendor manual) | Graphtec note wins: USB and RS-232 only. |
| 22 | CE5000 / CE6000 years | `hpgl.md`: 2006-2013 / 2013 on | `graphtec-gpgl.md`: about 2007-2011 / 2011-2016 | Both are inferences; the owner's years are used. |
| 23 | FC8000 ranges | `hpgl.md`: speed 1-105 cm/s, force 1-48 (snippet) | `graphtec-gpgl.md`: FC8000 unknown; the same values are the FC8600 manual's | Probably FC8600 values [I]; FC8000 left unknown. |
| 24 | Source key GT-CE6 | `hpgl.md` labels it the CE6000 Plus manual | Its URL is CE60AP-UM-153 (CE6000-120AP), which `graphtec-gpgl.md` cites as CE6AP-UM | Noted only; the facts cited match the AP manual. |
| 25 | KNK Zing job form | `hpgl.md`: `ZG;IN;SP1;...;@` (Inkscape) | `other-craft-cutters.md`: `ZG;` instead of `IN;`, end `;SP0;PU0,0;@` | Same sources, read differently; both forms are in the notes. A pen test on a Zing settles it (other-craft question 4). |
| 26 | Silhouette vs Graphtec unit on `0b4d` | Silhouette and Craft ROBO CC: 0.05 mm | Graphtec CE default: 0.1 mm; CE6000-60 is `0b4d:1122`, between Silhouette PIDs | Not a conflict but a trap: route by VID and PID, never by VID alone (graphtec 7.5). |
| 27 | "Silhouette Pro" 24 in | `graphtec-gpgl.md` 7.17: said to be a CE5000-60, no source | no other note | Left out of the list until a source names it. |

### Clean-room wording

| # | Topic | One side | Other side | Resolution |
|---|---|---|---|---|
| 28 | May research read other projects' code? | `hpgl.md`: `IC` facts "provisional", "Jordi decides"; `other-craft-cutters.md`: `plotter.py` "open point for Jordi"; `graphtec-gpgl.md`: AGENTS.md "still says never to open" | `silhouette-gpgl.md` and `AGENTS.md` line 17: allowed by Jordi on 2026-12-14 (first recorded 2026-11-24) | Jordi's ruling of 2026-12-14 applies. The clean-room "provisional" wording and the "Jordi decides" notes now point to it; source keys and confidence marks stay. `gpgl.md` keeps its capture-based "provisional" and drops only the code-reading reason. |
