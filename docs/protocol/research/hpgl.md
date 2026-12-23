# HP-GL and its cutter dialects (research)

Research notes for implementers who add HP-GL family cutters to FlatCraft. This is a research
input, not a clean-room spec like `docs/protocol/gpgl.md`. Nothing here was checked on a real
machine by us. Written 2026-12-14.

Scope: plain HP-GL and the HP-GL/2 subset, Roland CAMM-GL, Summa DM/PL and HP-GL, Mimaki MGL-IIc,
Graphtec in HP-GL mode, GCC, Ioline, Houston Instrument DM/PL, the Chinese "MH" family and its
rebrands, and the craft cutters (KNK, Pazzles, Craftwell, Sizzix) as far as they touch HP-GL.

## 0. How to read this document

### Confidence marks

- `[M]`: several independent sources agree.
- `[1]`: one source only. We looked for a second one and found none.
- `[I]`: our inference from the sources. Not stated by any of them.
- `[C]`: confirmed by our own capture or test cut. No fact has this mark yet.

### Where the facts come from

- Vendor manuals (HP, Summa, Mimaki, Graphtec, GCC, Ioline, Houston Instrument, USCutter, Vevor,
  KNK) were read as PDFs. These are the strongest sources here.
- Code of other projects was read for facts only. No code was copied. These projects are:
  Inkscape extensions (`plotter.py`, `plotter.inx`, `hpgl_encoder.py`, GPL), Inkcut (GPL),
  knkforce, camm-gl3 and cammcut (AGPL-3.0, README and udev rule only). Facts that rest only on
  code carry the source key `INK`, `IC`, `KF`, `CAMM3` or `CAMMCUT`.
- **Clean-room note.** Jordi ruled on 2026-12-14 that research may read other projects' source
  (Inkcut, robocut, inkscape-silhouette, Inkscape's `plotter.py` and others) to write facts into
  `docs/protocol/` with their source, never code (`AGENTS.md` line 17). The main pass, the
  craft-cutter pass and the Roland pass read Inkcut (`protocols/*.py`, `drivers/manifest.enaml`,
  transports). The Summa/Mimaki/Graphtec pass did not read it. Facts with source key `IC` are
  ordinary facts under that ruling: their confidence mark says how sure they are, like any other
  source.
- The Jinka pass (2026-12-18, `jinka.md`) read two Vevor tools (TRF, AGPL-3.0; MCM, GPL-3.0, mostly
  its prose) and one replacement firmware (AKK, no licence) for facts only, under the same ruling. No
  code was copied or translated. The SK-720T prelude of TRF is a fact about one tool, not a form for
  FlatCraft (section 5).
- Issue threads and forum posts are real-device reports. They beat a copied table, but they are
  one person and one machine.
- Search-engine snippets of pages that refused to load are marked "(snippet)" and are never more
  than `[1]`.

### Source keys

| Key | Source |
|---|---|
| HP75 | HP 7475A Interfacing and Programming Manual, https://archive.org/stream/HP7475AInterfacingandProgrammingManual/HP7475AInterfacingandProgrammingManual_djvu.txt |
| HP2 | HP-GL/2 and HP RTL Reference Guide, https://ftp.icm.edu.pl/packages/lprng/RESOURCES/HP/HPLanguages.pdf |
| LP548 | Inkscape bug 548918 "HPGL output scaling incorrect" with comments 9 to 11 (quotes the 7470A, 7475A, HP-GL and HP-GL/2 manuals), https://bugs.launchpad.net/inkscape/+bug/548918 |
| INK | Inkscape extensions, commit `dde5d327` (2026-12-09), https://gitlab.com/inkscape/extensions: `plotter.py`, `plotter.inx`, `hpgl_encoder.py`, `hpgl_output.inx` |
| IC | Inkcut, commit `f61c948` (2026-12-09), https://github.com/inkcut/inkcut (see the clean-room note) |
| KZF | KNK Zing FAQ, https://iloveknk.com/knk-info/zing-faqs/ ; Zing settings PDF on iloveknk.com ; Zing Air manual on manualslib (moved here with the KNK rows from `other-craft-cutters.md`) |
| KMX | KNK Maxx Air FAQ, https://iloveknk.com/knk-info/maxx-air-faqs/ |
| KOR | Original KNK with MTC manual on iloveknk.com, p. 221 (search snippet only) |
| IKT | inkcut.org forum "KNK Zing compatibility", https://inkcut.org/t/knk-zing-compatibility/40/ |
| MTC | Make The Cut cutter lists (cececreates.blogspot.com 2011, brothersoft MTC 4.2.0 listing); Ideas R Us Cutter Controller list for Black Cat |
| IC#n | Inkcut issue n, https://github.com/inkcut/inkcut/issues/n (real-device reports) |
| ICD | Inkcut device setup docs, https://www.codelv.com/projects/inkcut/docs/device-setup/ |
| KF | knkforce, commit `4440b63`, https://github.com/jmuraca/knkforce |
| HI | Houston Instrument "DM/PL Command Language" (1984), https://archive.org/details/hi-dmpl-command-language ; DMP-160 manual https://archive.org/details/houston-instrument-dmp-160-series-plotters-operation-manual ; DMP-40V manual https://archive.org/details/dmp-40v |
| SUM-SS | SummaSign D610 service manual, https://plotcalc.com/files/Devices/manuals/1222690943/Summasign_d610.pdf |
| SUM-D | SummaCut D series user manual, https://cdn1.npcdn.net/userfiles/18822/attachment/639798/20170512_d3254783100cccd3379bd1d682fc3321/SummaCut_D-series_User_Manual.pdf |
| SUM-S1 | Summa S Class user manual, http://www.signcutpro.com/files/man/summa/scl_en.pdf |
| SUM-S2 | Summa S Class 2 user manual, https://download.airmark.com/user-manuals/scl2_en.pdf |
| SUM-S3 | Summa S Class 3 user guide, https://connect.grimco.com/hubfs/Knowledge%20Base/sclass3_user%20guide.pdf |
| SUM-VID | DriverMax listing of the Summa USB driver, https://www.drivermax.com/Summa-Cutter-USB-port-1-v10_0-Summa-USB-VID-099F-PID-0100-10_0-2016-05-03-4000031-driver.htm |
| MIM-FX | Mimaki CG-FX operation manual, https://mimaki.com/archives/034/201301/CGFX_Operation_D200805_V2.0.pdf |
| MIM-AR | Mimaki CG-AR operation manual, https://mimaki.com/archives/034/202406/D203577-13_CG-AR_OperationManual_e.pdf |
| MIM-SR | Mimaki CG-SRIII specification page, https://mimaki.com/product/cutting/c-roll/cg-srIII-series/specification.html |
| GT-CE6 | Graphtec CE6000 Plus user manual, https://mygraphtec.jp/site_download/manual/ce6000ap/CE60AP-UM-153.pdf |
| GT-HPGL | Graphtec HP-GL command table (Graphtec PDF), http://web.archive.org/web/20260510170059/https://www.ohthehugemanatee.net/uploads/2011/07/HP-GL.pdf ; context https://www.ohthehugemanatee.net/2011/07/gpgl-reference-courtesy-of-graphtec/ |
| GCC-E2 | GCC Expert II user manual, https://digilab.uma.es/pdf/cutting-plotter-exII-24LX/Expert-II_User-Manual_202202.pdf |
| GCC-RE | GCC Expert 24 reverse-engineering notes, https://beefchicken.com/re/gccexpert24 |
| IOL-ST | Ioline SmarTrac manual, https://pdfcoffee.com/ioline-pdf-free.html |
| IOL-S8 | Ioline Studio 8 bulletin, https://manualzz.com/doc/25890906/see-the-studio-8-service-manual |
| VEV | Vevor vinyl cutter manual, https://cdn.shopify.com/s/files/1/1163/1976/files/Vevor-KZJHRJBJSDDZJWUESV1-VinylCutter34.pdf |
| VEV-EH | Vevor EH-720TS notes from a real device, https://github.com/defynovo-jpg/vevor-eh720ts |
| VEV-KW | Vevor KW-780A notes, https://zi3.dev/vevor-kw-780a/ |
| CPM | Generic "Cutting Plotter Manual V4.0" (RS360C to RS2000C, Redsail type), https://www.sign-in-global.com/data/uppath/12-11/1353554743_8f53739c.pdf |
| MH | USCutter MH manual, https://www.pueblolibrary.org/sites/default/files/pdf/mh_manual.pdf |
| MH400 | USCutter MH400 manual, https://uscutter.com/content/PDFs/MH400_Manual.pdf |
| SC2 | USCutter SC2 manual, https://uscutter.com/content/PDFs/SC2user_manual_FINAL_07_09_2019.pdf |
| USC-LX | US Cutter and VinylMaster on Linux, https://github.com/MrExplodingGravy/US-Cutter-and-Vinyl-Master-On-Linux |
| ML256 | Makers Local 256, "Our vinyl cutter lies to us", https://256.makerslocal.org/2016/08/01/our-vinyl-cutter-lies-to-us/ and https://256.makerslocal.org/wiki/Vinyl_Cutter |
| CP | CutterPros Creation PCut setup, https://blog.cutterpros.com/?p=273 |
| SCUT | SignCut USB driver list, https://signcut.freshdesk.com/support/solutions/articles/19000127311-usb-driver-list |
| IFT | Inkscape forum threads: t=15399 (MH-721 with PL2303), t=5203 (Redsail CH340), https://alpha.inkscape.org/vectors/www.inkscapeforum.com/viewtopic6c3f.html?t=15399 , https://alpha.inkscape.org/vectors/www.inkscapeforum.com/viewtopic5303.html?t=5203 |
| KNK-ORB | KNK Zing Orbit with SCAL5 user manual, https://www.iloveknk.com/0um/ZingOrbit-with-SCAL5/ZingOrbit-with-SCAL5-UM.pdf |
| DEE | DeeEmm, Inkcut with a Klic-N-Kut Zing Air, https://deeemm.com/general/2020/08/12/using-inkcut-to-control-a-klicknkut-zing-air-vinyl-cutter.html |
| RLAB | rLab wiki vinyl cutter page, https://wiki.rlab.org.uk/wiki/Tools/vinylcut |
| GERB | Linux vinyl plotting with a Gerber enVision, https://binaryimpulse.com/2013/01/linux-vinyl-plotting-with-a-gerber-envision-plotter/ |
| USBIDS | linux-usb.org usb.ids, http://www.linux-usb.org/usb.ids |
| LKU | Linux kernel `drivers/usb/class/usblp.c` (master, read 2026-12-14), https://github.com/torvalds/linux/blob/master/drivers/usb/class/usblp.c |
| HAD | Hackaday log on USB-parallel adapters and usblp, https://hackaday.io/project/10512-potentially-usefulobscure-linux-stuff/log/43345-usb-parallel-port-adapter-low-level-coding-usblpc |
| PL2305 | Launchpad reports on USB-parallel adapters (PL2305 unidir quirk, CH340S status failure), https://archive.lists.launchpad.net/kernel-packages/msg33292.html , https://answers.launchpad.net/bugs/1156210 , https://bugs.launchpad.net/bugs/878794 |
| ROL-C2 | Roland CAMM-GL II Programmer's Manual, `CAMM-GL2_PRO_EN_R1.pdf`, downloadcenter.rolanddg.com/contents/manuals/ (pages 1-2 to 1-5, 1-18, 2-2, 2-3) |
| ROL-900 | Roland PNC-900 user manual, http://www.signcutpro.com/files/man/roland/pnc900.pdf (pages 5, 10, 18-21, 24) |
| ROL-950 | Roland PNC-950 user manual, `PNC-950_USE_E_V5.pdf`, Roland download center (DIP table, origin, instruction list p.22-25) |
| ROL-1850 | Roland PNC-1850/1200 user manual, `PNC-1850+1200_USE_E.pdf`, Roland download center (p.38-42) |
| ROL-CM | Roland CM-500/400/300 user manual, https://signcutpro.com/files/man/roland/CM-500_400_300.pdf (p.33-35, 43, 45) |
| ROL-GX24 | Roland GX-24 user manual `GX-24_USE_EN_R5.pdf` (p.66) and GX-24 Reference Guide https://files.rolanddga.com/Files/GX-24_Guides/Reference_Guide/ (menu pages, `rotate-0.gif`, `rotate-90.gif`) |
| ROL-GX640 | Roland GX-640/500/400/300 user manual `GX-640_USE_EN_R2.pdf` (p.51, 89-95) |
| ROL-GS | Roland GS-24 specifications https://downloadcenter.rolanddg.com/contents/manuals/GS-24_Win_Manual_EN/GS-24_USE_EN_13.html ; GS2-24 user manual `GS2-24_USE_EN_R1.pdf` (p.206, 341) |
| ROL-GR2 | Roland GR2-640 user manual `GR2-640_USE_EN_R2.pdf` (p.9, 99) |
| ROL-SV | Roland STIKA SV-15/12/8 user manual `SV-15_12_8_USE_EN_R7.pdf` (p.65) |
| CAMM3 | camm-gl3 (fablab-neckar-alb), commit `9ea12e3`, `src/main/java/svg/SVG.java:73-90` (captured Roland output) |
| CAMMCUT | cammcut (GlassOnTin, AGPL-3.0), commit `d606d92`, README "Device setup", "Cutting", "Protocol notes"; `setup/99-roland-cutter.rules` |
| LHS | London Hackspace PNC-950 page, https://wiki.london.hackspace.org.uk/view/Equipment/VinylCutterOld |
| HAD-SV | Hackaday comment on the STIKA SV-8, 2017-08-01, https://hackaday.com/2017/08/01/a-case-for-the-desktop-vinyl-cutter/ |
| OEMD | oemdrivers listing `usb-vid_0b75-pid_0302`, https://oemdrivers.com/devid/usb-vid_0b75-pid_0302 |
| JINKA | FlatCraft research notes on Jinka and other `0483:5750` cutters, `jinka.md` (2026-12-18). The keys below up to `AKK` come from there, with the same URLs, except `I53-SM` (the tester's answer, added at the merge) and `LHS-JK` (renamed, see its row). `jinka.md` keeps the full notes and the tester questions. |
| I53 | FlatCraft issue #53, USBTreeView screenshots of a Jinka PRO 1351 and a PRO 721, https://github.com/jordiboehme/flatcraft/issues/53 |
| I53-SM | The tester's answer in #53 (2026-12-18): a SignMaster Cut job that cut a 250 mm line on a Jinka, the panel values and the head direction, with the job as a file (`250mm.zip`), https://github.com/jordiboehme/flatcraft/issues/53#issuecomment-7838308912 . The file is kept byte for byte as `vectors/hpgl/jinka-signmaster-250mm.plt`. |
| I53-T2 | The tester's second answer in #53 (2026-12-19): FlatCraft 0.3.0 on a Jinka XL Pro 1351, a roll 200 mm wide on the Job card, the objects on the right of the canvas. The blade went to the far left edge of the roll first, and the cut came out turned 180 degrees against the canvas (every shape at W - x, H - y, sizes exact). With a drawing: the origin at the front right, the head moves left, the vinyl feeds from the back to the front, the first cut at the origin at the front. https://github.com/jordiboehme/flatcraft/issues/53#issuecomment-7870638441 |
| I53-T4 | The tester's answer on FlatCraft 0.3.1 in #53: on a Jinka 1351 and 721 the cut is "no longer rotated or flipped". https://github.com/jordiboehme/flatcraft/issues/53 |
| JI-XLP | "buku manual Jinka XL Pro ver.A230909.pdf" (Indonesian), folder "XL PRO 721 / 1351 (Only Cut)" of the Jinka Indonesia download page https://www.jinka-indonesia.com/content/link-download , Drive file 1M1CqjB7MTwjfllN4Nc9kPHN5hpw2nGqL |
| JI-XL | "buku manual Jinka XL ver.C220325.pdf" (XL 2022 contour), same download page, Drive file 16bZr0N0WbUKaz2j-SIvKqJPEss4DwFXY |
| JI-XLP2 | "buku manual Jinka XL Pro 2 ver.A220328.pdf", same download page, Drive file 1BdAkxmgw4Mh9k_P-2u-O1AbUnyE1tmNG |
| JI-T2 | `test2.plt` + `test2.pdf`, vendor sample job with registration marks in the "XL Pro V 453/493/723/1353" and "PE PRO" folders (identical bytes), Drive files 1ly-iuyBhktqQqmi21zeiNUtZYRbmRGmr and 1ti2Fz9QKhG0hdaFE9HRMPw59oClOyw71 |
| JI-T3 | `test3.plt`, vendor sample job in the "XL PRO 721 / 1351" folder, Drive file 1nlzZUEHWkrvsg1xdinRq9pu_CyDeuTqP |
| JI-VCP | "USB Driver" folder of the XL Pro V line: STMicroelectronics Virtual COM Port driver V1.3.1 (`VCP_V1.3.1_Setup.exe`, `stmcdc.inf`, readme dated 2010-07-23), Drive folder 13EmfiVgPHaSqwcH7YVJyv31GQoa0OhMS |
| ABY | Kuan-Yi Li, "割字機驅動筆記" (2021-03-27), a Jinan Kexing 800-PRO cutter, https://blog.abysm.org/2021/03/vinyl-cutter-driver/ |
| MCM | mcmartnor/vevor-cutter-macos, `docs/PROTOCOL.md`, `README.md`, `docs/TROUBLESHOOTING.md`, `plotter_usb_bridge.py` (GPL-3.0, read for facts only), https://github.com/mcmartnor/vevor-cutter-macos ; also Inkcut PR #427/#428 |
| TRF | trifactoria/vevor-cutter-linux, `README.md`, `vevor-cut/src/vevor-cut.c` (AGPL-3.0, read for facts only), https://github.com/trifactoria/vevor-cutter-linux |
| PYU | pyusb issue 547 (Vevor "vevor53" on a Raspberry Pi), https://github.com/pyusb/pyusb/issues/547 |
| TDW | TraceDraw issue 4626 (a "Jinka Pro" with "Cut Tool" software does not answer), https://github.com/tracedraw/tracedraw/issues/4626 |
| PC | PlotCalc device profiles (Corel plug-in), https://plotcalc.com/en/cutters_list.php?vendor=JinKa ; profile XMLs `https://plotcalc.com/files/Devices/id<N>.xml` for JK-721 (1355815295), JK-721XE (1363872511), JK-1351HE (1521634175), JK-721PE (1938531710), JK-1351PE (983434240), GC-1351 CAM (1966713086), PE-1661PRO (286479617) |
| OBI | Monster PixMax PME720 vinyl cutter instructions (OBI), https://bilder.obi.de/7d7abc58-2169-48a7-8cdf-45d7ce4122bb/10324%20-%20Vinyl%20Cutter%20Instructions%20-%20ALL%20LANGUAGES.pdf |
| LHS-M | "VinylCutter User Manual - Jinka 721" (scanned English operation manual, 24 pages, OCR by us), https://wiki.london.hackspace.org.uk/w/images/4/42/VinylCutter_User_Manual_-_Jinka_721.pdf (same document on Scribd 421717157 and ManualsLib "Jinka 721") |
| LHS-JK | London Hackspace wiki, "Equipment/OldVinylCutter" (Jinka JK721, 72 cm), https://wiki.london.hackspace.org.uk/view/Equipment/OldVinylCutter . `jinka.md` calls it `LHS`; here `LHS` is the PNC-950 page above. |
| KX | Hefei Kaxing (Jinka maker) listings on Alibaba / made-in-china: "Plotting instruction: DMPL / HPGL automatic identification", e.g. https://www.alibaba.com/product-detail/Factory-Hot-Sale-vinyl-sticker-card_60637844150.html (search snippets) |
| AKK | AsepKurniawanKoto/Arduino-HPGL-plotter (no licence stated, read for facts only), folder `Jinka/` (replacement firmware for a Jinka-class cutter fed by ArtCut / Corel GoldCut driver), https://github.com/AsepKurniawanKoto/Arduino-HPGL-plotter |

### Notation

- Bytes are written as ASCII. Other bytes as `\xNN`. `ESC` is `0x1b`, `ETX` is `0x03`, `LF` is
  `0x0a`, `CR` is `0x0d`, `ENQ` is `0x05`, `ACK` is `0x06`.
- "Unit" means the HP-GL plotter unit unless a row says otherwise.

## 1. Models table (compatibility list)

Status values, exactly as in the merged FlatCraft list:

- `untested`: FlatCraft drives it since 0.3.0 over USB printer class (see the presets), nobody has
  cut with it yet.
- `tested`: someone cut with it in FlatCraft and confirmed it.
- `planned`: protocol known and documented well enough, only a profile away once an HP-GL emitter
  exists.
- `possible`: protocol likely, but a capture or a tester is needed.
- `file export`: no direct drive; FlatCraft hands a file to the vendor's app.
- `out`: not doable or not a cutter.

Since 0.3.0 FlatCraft also writes HPGL files (`.plt`) for any cutter, in the forms of `../hpgl.md`
section 5.

Interfaces: USB-P = USB printer class (07), USB-S = USB serial bridge (chip and VID:PID where
known), USB-V = vendor-specific USB (needs a vendor driver), RS = RS-232 DB9/DB25, PAR =
Centronics/IEEE 1284 parallel, ETH = Ethernet, WIFI = Wi-Fi.

"Units" is units per mm of the coordinate argument. "Panel" means the value is set on the cutter
and we found no host command.

### 1.1 Generic and HP

| Manufacturer | Model | Years | Interfaces | Dialect | Units | Width | Speed cmd | Force cmd | Offset cmd | Tools | Status | Reason | Conf. / Source |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| HP | 7470A, 7475A (pen plotters) | 1982-1990s | RS, HP-IB | HP-GL | 40 (7475A manual says about 40.2) | A4/A3 | `VS` cm/s | none (no FS on 7475A) | none | 2 / 6 pens | out | Pen plotter, not a cutter (same reason as the 7585B row); scale question open (section 8) | [1] HP75, LP548 |
| HP | 7585B, 7586B, DraftMaster | 1980s-1990s | RS, HP-IB | HP-GL, HP-GL/2 | 40 | A0 | `VS` | `FS` (pen force) | none | 8 pens | out | Pen plotters; listed only because Summa and Ioline emulate them | [M] SUM-D, IOL-ST |
| Generic | "Any HP-GL cutter" | - | any | HP-GL subset `IN SP PU PD PA` | 40 | - | `VS` (meaning varies) | `FS` (meaning varies) | none | 1 | planned | The common core works on every source we read; the generic profile is the fallback | [M] INK, IC, VEV-EH, GCC-RE |

### 1.2 Roland DG

Roland DG USB vendor ID is `0x0B75` [M] (USBIDS, OEMD). `0x0B49` is ASCII Corp, not Roland.
Years are from manual copyright dates [I]. All Roland cutters in this table speak CAMM-GL III
(mode 2 is HP-GL-like) unless the row says otherwise. Units are 40 per mm (0.025 mm) on every
model with a manual [M] (ROL-GX24, ROL-GS, ROL-GX640, ROL-CM, ROL-950; `OF` returns `40,40`).

| Manufacturer | Model | Years | Interfaces | Dialect | Units | Width | Speed cmd | Force cmd | Offset cmd | Tools | Status | Reason | Conf. / Source |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Roland DG | PNC-900 (CAMM-1) | 1993 | PAR, RS (DB-25), DIP switch select | CAMM-GL III mode 1 + 2 | 40 | sheet 50-305 mm | `VS` 1-20 cm/s | Slider 30-200 g, no `!FS` | DIP SW-7: 0.25 or 0.5 mm | 1 | planned | Full vendor command list | [1] ROL-900 |
| Roland DG | PNC-950 (CAMM-1) | 1994 | PAR, RS | CAMM-GL III mode 1 + 2 | 40 | 584 mm | `VS` 1-40 cm/s (10-400 mm/s) | Slider 30-200 gf, no `!FS` | DIP SW-7 | 1 | planned | Vendor list plus a real-device capture (IC#405) | [M] ROL-950, IC#405, LHS |
| Roland DG | PNC-1850, PNC-1200 | 1990s | PAR, RS | CAMM-GL III, COMMAND MODE 1/2/AUTO | 40 | large format | `VS` 1-85 cm/s | `!FS` 30-500 g in 10 g steps (ignored unless the menu allows) | Panel | up to 9 (`SP0`-`SP8`) | planned | Vendor list | [1] ROL-1850 |
| Roland DG | PNC-1000, PNC-1100 | 1990s | RS, PAR | CAMM-GL III mode 2 [I]; plain HP-GL works (PNC-1100 report) | 40 | 46.8 cm (Inkcut value for PNC-1000) | `VS` [I] | - | - | 1 | possible | No Roland manual found; one user report | [1] IC#431, IC manifest.enaml:58-62 |
| Roland DG | CM-500, CM-400, CM-300 (and CM-24 by Inkcut name) | 1998 | PAR, RS | CAMM-GL III mode 1 + 2, COMMAND MODE 1/2/AUTO | 40 | 1195 / 1000 / 737 mm | `VS` (10-850 mm/s) | `!FS` (20-350 gf), host value ignored by default | Panel | 1 | planned | Vendor list | [1] ROL-CM; CM-24 [1] IC manifest.enaml:213-218 |
| Roland DG | CX-24, CX-300, CX-400, CX-500 (CAMM-1 Pro) | 2000s | PAR, RS; CX-300/400/500 USB (PID 0x0302 per one listing) | CAMM-GL III mode 2 | 40 | 584 mm (CX-24) | `VS` | Slider (CX-24) | Panel | 1 | planned | cammcut drives a CX-24 through a PL2305 USB-parallel adapter | [1] CAMMCUT, OEMD |
| Roland DG | GX-24 (CAMM-1 Servo) | 2005 | USB 1.1, RS (DB-25); I/O menu AUTO/USB/SERIAL | CAMM-GL III | 40 | 584 mm, length up to 24998 mm | `VS` (panel 1-50 cm/s, 10-500 mm/s) | `!FS` [I] (30-250 gf plus slider ±30 gf); host override not in the menu | Panel OFFSET 0-1.000 mm, 0.025 steps, default 0.250 | 1 | planned | Vendor guide; host force behaviour needs a test | [M] ROL-GX24 |
| Roland DG | GX-300, GX-400, GX-500, GX-640 (CAMM-1 Servo) | 2010 | USB 1.1 (printer class), RS | "Dedicated system (CAMM-GL III compatible)" | 40 | GX-400 1000 mm, GX-500 1195 mm, GX-640 1575 mm | `VS` (10-850 mm/s); menu "VS COMD" default DISABLE | `!FS` (20-350 gf); menu "!FS CMD" default DISABLE | Panel | 1 | planned | Vendor manual names USB printer class | [1] ROL-GX640 |
| Roland DG | GS-24 (CAMM-1 Servo) | about 2014 | USB 2.0 full speed only (printer class [I]: Linux users write to `/dev/usb/lp0`) | CAMM-GL III | 40 | 584 mm | `VS` (10-500 mm/s) | `!FS` [I] (30-350 gf) | Panel | 1 | planned | Vendor specs plus Linux reports | [1] ROL-GS; [M] IC#334, IC#193 for lp0 |
| Roland DG | GS2-24 | 2022 | USB 2.0 FS, ETH 10/100 | CAMM-GL III | 40 | 584 mm | `VS` (10-850 mm/s) | `!FS` [I] (30-500 gf) | Panel | 1 | possible | Ethernet protocol and port unknown | [1] ROL-GS |
| Roland DG | GR-420, GR-540, GR-640 (first gen); CAMM-1 GR-640 | 2000s-2010s | PAR (Inkcut preset), RS, USB [I] | CAMM-GL III [I]; plain HP-GL works over parallel (GR-640 report) | 40 | up to 1625 mm class | `VS` | `!FS` [I] | Panel | 1 | possible | One user report; no manual read | [1] IC#456, IC manifest.enaml:64-69 |
| Roland DG | GR2-540, GR2-640 (GR2 series) | 2021-2022 | USB, RS (off while USB is connected), ETH | CAMM-GL III [I] (language not stated in the manual read) | 40 [I] | up to 1600 mm class | `VS` [I] | `!FS` [I] (perforation mode 5-600 gf) | Panel | 1 | possible | Language not confirmed | [1] ROL-GR2 |
| Roland DG | STIKA SV-8, SV-12, SV-15 | 2005 | USB 1.1 only (printer class [I]) | HP-GL accepted on `/dev/lp0` (SV-8 report); X and Y swapped per Inkcut | 40 [I] | 160 / 250 / 340 mm, length up to 1000 mm | SV-15 12-100 mm/s, SV-8/12 12-40 mm/s; no panel | Host or driver only [I] (no panel) | - | 1 | possible | Command set and swap need a capture | [1] ROL-SV, HAD-SV; swap [1] IC manifest.enaml:70-97 |
| Roland DG | STIKA SX-15, SX-12, SX-8 | 2010s | USB | unknown | - | about 340 / 250 / 160 mm | - | - | - | 1 | possible | No source found | [I] |

### 1.3 Summa

| Manufacturer | Model | Years | Interfaces | Dialect | Units | Width | Speed cmd | Force cmd | Offset cmd | Tools | Status | Reason | Conf. / Source |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Summa | SummaSign D610 and siblings (D750, D1010, D1300 class) | 1990s-2000s | RS | DM/PL, HP-GL (7585B/7580B emulation) | HP-GL 40 fixed; DM/PL set by menu (0.025 mm, 0.001 in, 0.1 mm, 0.005 in) | about 61-130 cm | `VS` in HP-GL; DM/PL `V`; range 50-1000 mm/s | Panel (0-600 g) | Panel (default 0.45 mm) | knife + pen (`SP2`/`P2`, extra `SP4`) | possible | HP-GL documented; host force and offset unknown | [M] SUM-SS, SUM-S1 |
| Summa | SummaCut D60, D120, D140 (also D60R, D120R, D140R roll versions) | 2000s-2010s | RS, USB-V or USB-P (menu) | DM/PL, HP-GL, HP-GL/2 (Auto default) | as above | 60 / 120 / 140 cm class | `VS` | Panel (0-400 g on some) | Panel | knife + pen | possible | Same as SummaSign; serial 2 stop bits needs a check | [M] SUM-D; D120R also in IC manifest.enaml:199-204 |
| Summa | S One D60, D120, D140, D160 | 2010s- | USB, RS | DM/PL, HP-GL, HP-GL/2 | as above | 60-160 cm | `VS` | Panel | Panel | knife + pen | possible | Same family; no S One manual read [I] | [I] |
| Summa | S Class D60, D75, D120, D140, D160 and T75, T120, T140, T160 (tangential) | 2000s | RS, USB | DM/PL, HP-GL, HP-GL/2 | as above | 60-160 cm | `VS` | Panel (T: tangential head, higher force) | Panel (D models) | knife + pen | possible | Same family; T models need no offset | [M] SUM-S1 |
| Summa | S Class 2 D and T series | 2010s | RS, USB, ETH | DM/PL, HP-GL, HP-GL/2 | as above | 75-160 cm | `VS` | Panel | Panel | knife + pen (+ extra tool P4/SP4) | possible | TCP port unknown | [M] SUM-S2 |
| Summa | S Class 3 D and T series | 2020s | USB, ETH | DM/PL, HP-GL, HP-GL/2 | as above | 75-160 cm | `VS` | Panel (T head up to 1000 g) | Panel | knife + pen | possible | TCP port unknown | [M] SUM-S3 (snippet for 1000 g) |
| Summa | T600 (Inkcut name) | - | RS | HP-GL, DM/PL | as above | 575 cm (Inkcut value, likely a typo) | - | - | - | - | possible | Only Inkcut names it | [1] IC manifest.enaml:205-211 |

### 1.4 Mimaki

| Manufacturer | Model | Years | Interfaces | Dialect | Units | Width | Speed cmd | Force cmd | Offset cmd | Tools | Status | Reason | Conf. / Source |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Mimaki | CG-60ST (and CG-45ST, CG-100ST, CG-130ST) | 1990s-2000s | RS | MGL-IIc / MGL-Ic1 (Inkcut says HP-GL, DM/PL) | 40 (0.025 mm default) | 60 cm class | `VS` | `FS` (argument unit unknown) | `ZO` (unit unknown) | 1 + pen | possible | Commands known by name, argument units not | [1] IC manifest.enaml:185-190; [I] |
| Mimaki | CG-60SR, CG-60SRII, CG-60SRIII; CG-75SRIII, CG-130SRIII | 2000s- | RS, USB-V | MGL-IIc (default), MGL-Ic1 | 40 or 100 (0.025 or 0.01 mm, menu) | 60-130 cm | `VS` (panel 1-70 cm/s), `ZA` pen-up speed, `AS` accel | `FS`, `ZF` (panel 10-500 g) | `ZO` | 1 + pen | possible | Host override exists (PRIORITY = HOST); argument units need the MGL-IIc reference or a FineCut capture | [M] MIM-FX, MIM-AR (same family); [1] MIM-SR ranges |
| Mimaki | CG-FX, CG-FXII (CG-75FX, CG-130FX, CG-160FX) | 2000s | RS, USB-V | MGL-IIc, MGL-Ic1 | 40 or 100 | 75-160 cm | as above | as above | `ZO` (panel 0.00-2.50 mm, 0.05 steps) | 1 + pen | possible | Same as SR | [M] MIM-FX |
| Mimaki | CG-AR (CG-60AR, CG-130AR) | 2020s | RS, USB-V, ETH | MGL-IIc, MGL-Ic1 | 40 or 100 | 60-130 cm | as above | as above | `ZO` | 1 + pen | possible | Same; LAN details unknown | [M] MIM-AR |
| Mimaki | CG-75ML | 2010s | RS, USB-V | MGL-IIc | 40 | 75 cm | as above | as above | `ZO` | 1 | possible | Not read; same family [I] | [I] |
| Mimaki | CF2 flatbed | - | - | MGL-IIc3 only | - | flatbed | - | - | - | - | out | Flatbed table, not a roll or craft cutter; dialect variant unknown | [1] (snippet) |

### 1.5 Graphtec in HP-GL mode

The GP-GL side of Graphtec is in `graphtec-gpgl.md`. Rows here are only about HP-GL mode. In the
merged list, the status from `graphtec-gpgl.md` wins for these models; the status here says only
how well HP-GL mode is known.

| Manufacturer | Model | Years | Interfaces | Dialect | Units | Width | Speed cmd | Force cmd | Offset cmd | Tools | Status | Reason | Conf. / Source |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Graphtec | CE5000-40, CE5000-60, CE5000-120 | 2006-2013 | USB, RS | HP-GL or GP-GL (menu; the -40 does not auto-switch) | 40 | 38 / 60 / 120 cm class | `VS` 1-60 | `FS` levels 1-31 (-60) or 1-38 (-120), not grams | `FC p,q` (unit unknown) | 1 + pen | possible | Prefer GP-GL for Graphtec (see graphtec-gpgl.md); HP-GL mode is a fallback | [1] GT-HPGL, GT-CE6; Inkcut lists CE5000-60 IC manifest.enaml:131-136 |
| Graphtec | CE6000-40, CE6000-60, CE6000-120 (and Plus) | 2013- | USB, RS (and ETH on some) | HP-GL (factory default) or GP-GL | 40 | 40-120 cm class | `VS` | `FS` levels | `FC` | 1 + pen | possible | Same as CE5000 | [1] GT-CE6 |
| Graphtec | CE7000 series | 2018- | USB, ETH, RS | HP-GL or GP-GL | 40 [I] | 40-160 cm | `VS` | `FS` levels | `FC` | 1 + pen | possible | Same family [I] | [I] |
| Graphtec | FC8000 series (FC8000-60/75/100/130/160) | 2000s | USB, RS, PAR (some) | HP-GL or GP-GL (auto switch) | 40 | 60-160 cm | `VS` (panel 1-105 cm/s) | `FS` (panel 1-48) | `FC` | 2 [I] | possible | Same family | [1] GT-HPGL, (snippet) for ranges; Inkcut lists "8000-130" IC manifest.enaml:137-144 |
| Graphtec | Craft ROBO Pro (CE5000-40-CRP), CC330 (Craft ROBO) | 2000s | USB-S (CH340/CH341, 38400 default for CC330) | HP-GL (CC330 report) | 40 | 30-40 cm | `VS` 1-40 | `FS` 1-31 | `FC` | 1 | possible | Covered first by graphtec-gpgl.md | [1] RLAB, GT-HPGL |

### 1.6 GCC (Great Computer Corp, Taiwan)

| Manufacturer | Model | Years | Interfaces | Dialect | Units | Width | Speed cmd | Force cmd | Offset cmd | Tools | Status | Reason | Conf. / Source |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| GCC | Expert 24 (Expert, Expert LX) | 2000s | RS (fixed 9600 8N1, RTS asserted), USB (not USB serial) | HP-GL, HP-GL/2 | 40 [I] | 24 in | `VS` (`VS15` seen) | `FS` grams (`FS70` seen) | `TO` mm (`TO0.500`, undocumented) | 1 | possible | One reverse-engineering source; USB class unknown | [1] GCC-RE |
| GCC | Expert II 24, Expert II 52 (LX) | 2010s- | USB, RS (USB on disables serial) | HP-GL, HP-GL/2 | 40 [I] | 24 / 52 in | `VS` | `FS` (panel 0-350 g) | Panel presets 0 / 0.175 / 0.25 / 0.275 / 0.3 / 0.5 / 0.75 / 1.0 mm; `TO` [I] | 1 | possible | Manual names the languages, not the commands | [1] GCC-E2 |
| GCC | Bobcat (Bob cat 60) | 2000s | RS | HP-GL, DM/PL (per Inkcut) | 40 [I] | 60 cm | `VS` [I] | `FS` [I] | - | 1 | possible | Only Inkcut names the language | [1] IC manifest.enaml:191-197 |
| GCC | Jaguar (J2, IV, V: 61/101/132/160/183 cm), Puma (II, III, IV), Sable, Bengal | 2000s- | USB, RS, ETH (Jaguar V) [I] | HP-GL [I] | 40 [I] | 61-183 cm | `VS` [I] | `FS` [I] | `TO` [I] | 1 | possible | No manual or report found; same vendor | [I] |

### 1.7 Ioline, Houston Instrument, Gerber

| Manufacturer | Model | Years | Interfaces | Dialect | Units | Width | Speed cmd | Force cmd | Offset cmd | Tools | Status | Reason | Conf. / Source |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Ioline | SmarTrac I, SmarTrac S | 1990s | RS, PAR (no USB) | HP-GL 7475, HP-GL 7596, DM/PL (auto detect HP-GL vs DM/PL) | 40 | 24 in class | Panel knob 1-30 in/s | Panel 1-400 g | Control Center app | 1 | possible | Serial and language documented; no host force/offset | [M] IOL-ST, IOL-S8 |
| Ioline | Studio 8 | 2000s | RS, PAR | as SmarTrac | 40 | - | Panel | Panel | Control Center | 1 | possible | Same | [1] IOL-S8 |
| Ioline | Classic (Inkcut name), FlexJet | - | RS | HP-GL, DM/PL (per Inkcut) | 40 [I] | 60 cm | - | - | - | - | possible | Only Inkcut names it; FlexJet is a printer-cutter, not found | [1] IC manifest.enaml:173-178 |
| Houston Instrument | DMP-40V and DMP series cutters | 1980s-1990s | RS | DM/PL (`;:` ... `@`) | per `EC` mode | - | `V` | none | knife commands `N`, `B`, `K` | pens / knife | possible | DM/PL base language documented; old hardware | [1] HI |
| Gerber | enVision 375 (and GS/GSP sign makers) | 1990s-2000s | RS | Gerber's own (OMEGA/GSP); HP-GL accepted on the enVision | 40 [I] | 375 mm class | - | - | - | 1 | possible | One real-device report: Inkcut HP-GL at 9600 8N1 worked; native Gerber language unknown | [1] GERB |
| Gerber | other GSP sign makers (Sprint, 4B, Signmaker IV) | 1980s-2000s | RS | Gerber proprietary | - | - | - | - | - | - | out | Native language undocumented; note only | [I] |

### 1.8 Chinese "MH" family and rebrands

These are a few OEM boards sold under many names. Width variants share a board. "MK2" changed the
USB side from a serial bridge to USB printer class on USCutter MH.

| Manufacturer | Model | Years | Interfaces | Dialect | Units | Width | Speed cmd | Force cmd | Offset cmd | Tools | Status | Reason | Conf. / Source |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| USCutter | MH-365, MH-721, MH-871, MH-1351 (MK1) | 2000s-2015 | USB-S (vendor two-stage driver; FTDI in the cable on one MH-721 [I]), RS (DB9; PL2303 067b:2303 adapter reported) | HP-GL, DM/PL | 40 | 36 / 72 / 87 / 135 cm class (14 / 28 / 34 / 53 in) | `VS` [I]; panel "16 in/s" | `FS` [I]; panel "100 g" | Host-side only | 1 | planned | HP-GL core known from several sources | [M] MH, ML256, IFT, IC manifest.enaml:110-122 |
| USCutter | MH-365, MH-721, MH-871 MK2 | 2015- | USB-P 7447:5419 ("USCutter Series"), RS | HP-GL, DM/PL | 40 | as above | as above | as above | Host-side | 1 | untested (0.3.0) | Printer-class device seen by several users; needs a newline after each command over usblp | [M] IC#168, IC#367, USC-LX |
| USCutter | MH400 (MH 400) | 2010s | USB, RS | HP-GL [I] | 40 [I] | about 40 cm | - | - | Host-side ("set in software") | 1 | possible | Same family [I], but dialect and units not stated in its manual | [1] MH400 |
| USCutter | SC, SC2 (SC2-24, SC2-34, SC2-53) | 2010s- | USB-S or USB-P [I], RS | HP-GL | 40 [I] | 24 / 34 / 53 in | panel "speed 300" (mm/s [I]) | panel "force 90" (g [I]) | unclear: manual says "change the offset setting" | 1 | possible | Board not identified | [1] SC2 |
| USCutter | Titan (Titan 1/2/3: 28 / 53 / 68 in) | 2010s- | USB, RS, ETH (Titan 3 [I]) | HP-GL [I] | 40 [I] | 28-68 in | `VS` [I] | `FS` [I] | - | 1 | possible | No manual or report found | [I] |
| USCutter | LaserPoint, LaserPoint II (24, 34, 53 in) | 2000s- | USB-S, RS | HP-GL, DM/PL | 40 [I] | 61 cm (24 in) and others | `VS` [I] | `FS` [I] | Host-side | 1 | planned | Real-device report: last `PU` must be absolute | [1] IC manifest.enaml:124-129; quirk source unlocated (section 6) |
| Refine | MH-365, MH-721, MH-871, MH-1351 (also EH and CTO lines) | 2000s- | USB-S (CH341), RS | HP-GL, DM/PL | 40 | as USCutter MH | `VS` | `FS` | Host-side | 1 | planned | OEM of the USCutter MH | [1] SCUT; IC manifest.enaml:110-122 |
| Refine | RH360 | - | USB-S, RS | DM/PL only (HP-GL did not move it) | 40 (`ECN`) | 36 cm | `V` | - | Host-side | 1 | planned | DM/PL profile; one real-device report with an ArtCut capture | [1] IC#118 |
| Vevor | 375 mm, 720 mm, 870 mm, 1350 mm (KH/EH style "Vinyl Cutter 14/28/34/53 in") | 2016- | USB-P 0483:5750 (reported), RS; some boards FTDI | HP-GL, DM/PL ("DMPL/HPGL") | 40 (manual "0.0245 mm/step" is the mechanical step) | 375 / 720 / 870 / 1350 mm | `VS` mm/s | `FS` g | Host-side | 1 (+ crease head on some) | planned | Several real-device reports | [M] VEV, VEV-EH |
| Vevor | EH-720TS | 2020s | USB-P 0483:5750 (never replies), RS | HP-GL | 40 | 720 mm | `VS` mm/s 20-400 | `FS` g up to 500, only if `VS` also sent | Host-side | 2 (`SP1` blade, `SP2` crease head with X/Y offset) | untested (0.3.0) | Detailed real-device notes | [1] VEV-EH |
| Vevor | SK-720T | 2020s | USB-P 0483:5750, raw bulk OUT with no CDC init | HP-GL | 40 [I] (a calibration wizard exists, no result published) | 720 mm class | - | - | Host-side | 1 | untested (0.3.0) | One open-source tool cuts with it: 16 B writes with 10 ms pauses, CR LF after each command | [1] TRF |
| Vevor | KH-870 (D-type board, product "CH554_CDC") | 2020s | USB 0483:5750 with a printer-class interface (07/01/02) that needs CDC requests (9600 8N1, DTR and RTS) before it runs a job | DM/PL native (`;:H A L0 ECN U`, `U`/`D`, end `@`); HP-GL at 40/mm cut but wedged mid-job | 40 (DM/PL `ECN`, 0.025 mm) | 78 cm (KH-720: 63 cm) | `V` ignored | - | Host-side | 1 | planned | CDC init and DM/PL, so not in 0.3.0; 0.4.0 | [1] MCM |
| Vevor | KW-780A | 2020s | USB-P (macOS shows "CH554_CDC"), RS (38400 with null modem) | HP-GL [I] | 40 [I] | 780 mm | - | - | Host-side | 1 | possible | One report, USB side unclear | [1] VEV-KW |
| Redsail | RS360C, RS450C, RS500C, RS720C, RS800C, RS1120C, RS1360C, RS1600C, RS2000C (and RS-C "Plus" contour) | 2000s- | USB-S CH340 1a86:7523, RS | HP-GL, DM/PL | 40 (vendor "1000 DPI" is mechanical) | 36-200 cm | `VS` [I] | `FS` [I] | Host-side | 1 | planned | Same OEM class; CH340 confirmed by two sources | [M] IFT, SCUT, CPM; RS1360C in IC manifest.enaml:241-246 |
| Liyu | SC-631E, SC-631 (SC series), TC/PCut style | 2000s- | USB-S (CH341 or FTDI), RS | HP-GL [I] | 40 [I] | 63 cm class | - | - | Host-side | 1 | possible | Only SignCut and an Inkcut table name it | [1] SCUT |
| Creation (PCut) | CT-630, CT-900, CT-1200 (CT, CB, CS, CTO lines) | 2000s- | USB-S FTDI (0403:6001 [I]), RS | HP-GL and DM/PL (DM/PL more reliable on one CT630) | 40 | 63 / 90 / 120 cm class | `VS` / DM/PL `V` | - | Host-side (0.010-0.013 in typical) | 1 | planned | Two real-device sources; quirks known | [M] CP, IC#425, SCUT; IC manifest.enaml:179-184 |
| Teneth | TH740, TH1350 and similar roll vinyl cutters | 2010s- | USB-S [I], RS | HP-GL [1] (SignMaster, via `other-craft-cutters.md`) | 40 [I] | 74-135 cm | - | - | Host-side | 1 | possible | Only shop listings and one SignMaster mention | [I]; [1] SignMaster |
| Skycut / Monoprice | Skycut C16, C24, D24 (controller "SKY32 Vi"); Monoprice MakerCraft (rebadged Skycut) | 2010s- | USB-P 0483:5750 (07/01/02) | HP-GL, absolute moves only; `PR` accepted but ignored | 40 | 30 cm class (about 20 cm usable) | - | - | Host-side | 1 | untested (0.3.0) | Two real-device reports; no homing switches | [M] IC#448, VEV-EH (same PID) |
| Secabo | C30, C60, C60 V, C120, CIII series, S60, S120, T60, T120 (S/T/C lines) | 2000s- | USB-S (internal USB-to-RS232), RS (C60 V: 38400/57600/115200) | HP-GL | 40 [I] | 30-120 cm class | - | - | Host-side | 1 | possible | Snippets only; Inkcut names C60ii | [1] (snippet); IC manifest.enaml:227-232 |
| Black Cat | Cougar, Lynx (and older Black Cat cutters) | about 2009 [I] | USB-S, RS [I] | HP-GL | 40 [I] | - | `VS` [I] | `FS` [I] | Host-side | 1 | planned | HP-GL named by two cutter lists; moved here from `other-craft-cutters.md` | [M] MTC, Ideas R Us Cutter Controller; SCUT |
| Jinka (also PixMax 720, a rebadged JK721) | JK, XL (2022), JK-721PE/XE/HE, NXL; PixMax 720 | 2000s-2022 | USB-S CH340/CH341 1a86:7523 (9600 8N1, RTS/CTS), RS, PAR on old JK | HP-GL or DM/PL ("automatic identification" on later boards) | 40 (old PE boards maybe 1000 per inch, section 8) | 610-630 / 1230-1260 mm | Panel | Panel | Host-side (0.38 mm for a 45 degree blade) | 1 | planned | Serial, so 0.4.0. A CR after each command stops the crashes on long one-line jobs | [M] LHS-M, LHS-JK, OBI, JI-XL |
| Jinka | XL Pro / PRO 721, 1351 | about 2023- | USB-P 0483:5750 in the panel's "Printer" USB mode (0483:5740 CDC in "Virtual COM" mode [I]), USB stick | HP-GL. A tester's working job from SignMaster Cut (#53, 2026-12-18): `IN;PU81,97;PD81,177;PU81,97;PD95,10097;PU94,0;PG;` then one CR LF, 51 bytes, a 250 mm line that cut 250 mm ([1] I53-SM). The vendor tool's job `IN;PA;PU0,0;...PU0,0;!PG;` (JI-T3) is the other known form | 40 | cut width 580 / 1210 mm (media 720 / 1350) | Panel | Panel | Host-side (0.23 mm for a 60 degree blade) | 1 | tested (0.3.1) | Printer class with a known job form | [1] JI-XLP, I53, JI-T3, JI-T2 |
| GoldCut, OmniSign, PremierSign, PixMax (other than the 720), Robocutters, Silver Bullet, UK Cutter (MH/EH/SC/CTO), Foison (C48, 19200 baud), SeikiTech (SK-870T), HELO (HSP-720 "Rabbit", 1000 dpi) | various widths | 2000s- | USB-S (CH340/CH341, newer FTDI), RS | HP-GL, many also DM/PL | 40 (HELO: 1000 per inch reported) | 36-135 cm class | `VS` [I] | `FS` [I] | Host-side | 1 | possible | Rebrands of the same OEM class; one source each | [1] SCUT, IC#449, LP548 (HELO), (snippet) Foison |
| ANAgraph, Rheinstern, Sekonic | AE-70e; LB-720A; SPL-450 | - | RS, USB-P | HP-GL, DM/PL | 40 [I] | various | - | - | - | - | possible | Only Inkcut names them | [1] IC manifest.enaml:98-104, 247-269 |
| Vision | VE-810 (XD) engraver | - | RS | HP-GL | 40 [I] | 10 x 8 in | - | - | - | - | out | Engraver, not a cutter | [1] IC manifest.enaml:255-261 |

### 1.9 Craft cutters

| Manufacturer | Model | Years | Interfaces | Dialect | Units | Width | Speed cmd | Force cmd | Offset cmd | Tools | Status | Reason | Conf. / Source |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Klic-N-Kut (KNK) | Klic-N-Kut original | about 2006 [I] | RS (USB-serial adapter) [1] KOR | likely the KNK HP-GL variant [I] | 40 [I] | - | - | - | Host-side | 1 | possible | Probably the Zing dialect; a tester with a serial cable settles it | [1] KOR |
| Klic-N-Kut (KNK) | Zing, Zing Air (Z1450; also sold as Janome KNK ZingAir) | about 2011, discontinued, replaced by the Zing Orbit [1] KZF | USB-S FTDI (57600), WIFI (Air), Bluetooth adapter [1] KZF | HP-GL after `ZG;` at connect, job ends `@` | 40 [I] | 14 in cut, material up to 18 in [1] KZF | `VS` [I]; 38 speeds [1] KZF | `FS` [I]; a unitless number up to about 140 [1] KZF | Host-side | 1 (+ laser pointer `SLN;`/`SLF;`) | planned | Real-device report works with `ZG;` + HP-GL; Inkscape has the mode | [M] DEE, IC#266, IKT, INK `plotter.py:135-142` |
| Klic-N-Kut (KNK) | Zing Orbit | 2010s | USB-S FTDI (D2XX), WIFI (TCP serial bridge, ad hoc 192.168.16.254) | as Zing [I] | 40 [I] | 14 in | 1-20 (SCAL) | 1-160 (160 is about 1000 g) | Host-side | 1 | possible | Same family; Wi-Fi bridge port unknown; SCAL and Easy Cut Studio drive it meanwhile | [1] KNK-ORB |
| Klic-N-Kut (KNK) | Maxx, Maxx Air 15 / 24, ACS Eagle (and older Groove, Groove-E) | 2000s, discontinued [1] KMX | RS (serial cord + adapter); Maxx Air also USB and Bluetooth [1] KMX | HP-GL variant [I] | 40 [I] | 15 / 24-28 in | - | - | Host-side | 1 | possible | Inkcut lists it with no protocol | [1] IC manifest.enaml:105-108, KMX |
| BossKut | Gazelle | about 2010 [I] | USB-S | HP-GL [1] MTC | 40 [I] | - | `VS` [I] | `FS` [I] | Host-side | 1 | planned | HP-GL family; moved here from `other-craft-cutters.md` | [1] MTC |

Not in this table on purpose (one home per model):

- KNK Force, Force Ultimate, Force 2: not HP-GL; network job upload. See `other-craft-cutters.md`
  (models table and 3.2). The knkforce facts (DM/PL-like motor board set, depth `dp` 1-670) moved
  there too.
- Pazzles Inspiration, Craftwell eCraft, Sizzix eclips: protocol unknown and not likely HP-GL. See
  `other-craft-cutters.md`. The facts this file had (Pazzles: reported FTDI 0403:6001 used through
  D2XX, not a COM port, Inkcut table "Works: No"; eCraft and eclips: vendor-specific USB, eCAL is a
  SCAL OEM build) are listed there.
- Silhouette SD: GP-GL family, see `silhouette-gpgl.md`.
- Vevor SMART1 / SMART3 (Inkcut's "Smart 1" preset: parallel, HP-GL, 30.48 cm, [1] IC
  manifest.enaml:270-277): the current SMART1 has U-disk, USB and BLE and its own app, so it lives
  in `other-craft-cutters.md` as file export.
- Cricut: proprietary and encrypted, not HP-GL, see `cricut.md`.

### 1.10 Readiness for an untested preset (2026-12-18)

From `jinka.md` section 5 (JINKA). "Enough" means enough for an untested preset: transport, framing,
units, a job end and a safe default for speed and force. It still needs a tester. "Release" says
where FlatCraft takes it: 0.3.0 drives USB printer class only (`../hpgl.md` section 10); serial and
CDC boards wait for 0.4.0. Bold in "Known" is what the Jinka pass added.

| Brand / model | Known | Missing | Verdict | Release |
|---|---|---|---|---|
| Jinka XL Pro / PRO 721, 1351 | **0483:5750 printer class (0483:5740 CDC in Virtual COM mode [I]); HPGL; 40/mm; a tester's SignMaster job that cut (it ends `PU94,0;PG;` plus CR LF, I53-SM); vendor job `IN;PA;PU0,0;...PU0,0;!PG;`; 580 / 1210 mm cut width; host-side offset (0.23 mm for a 60 degree blade); panel origin at the front right** | Mapping of X and Y to the machine axes; whether `VS` works (the 720 takes speed from software, the 1351 does not); whether long one-line writes are safe; max write size | Enough (printer class raw, HPGL, 40/mm, panel speed and force, end `PU0,0;PG;` plus CR LF) | 0.3.0 |
| Jinka XL Pro 2 / XL Pro V / PE PRO (contour) | **Same USB switch; HPGL plus `TB25,h,w;CT1;` for registration marks; 40/mm** | Same as PRO; contour (`TB`/`CT`) semantics | Enough for plain cuts (same preset as PRO [I]); contour out of scope | 0.3.0, through the XL Pro preset [I] |
| Jinka JK, XL (2022), JK-721PE/XE/HE, NXL | **CH340/CH341 1a86:7523; 9600 8N1 RTS/CTS; HPGL or DMPL (auto on later boards); CR after each command against crashes; host-side offset 0.38 mm (45 degree blade); JK cut widths 275/630/780/1010/1260 mm** | Whether PE boards are 1000/in (PlotCalc 0.9843) or 40/mm; axis direction; `VS`/`FS` | Enough for an untested serial preset (HPGL, 40/mm, a line break after each command) | 0.4.0 (serial) |
| PixMax 720 (Monster, OBI) | **Rebadged Jinka JK721: CH341, SignCut "JINKA, GOLDCUT / JK721"** | As Jinka JK | Enough (alias of the Jinka JK721 preset) | 0.4.0 (serial) |
| Vevor KH-870 (D-type, "CH554_CDC") | **0483:5750 with CDC init 9600 8N1 + DTR/RTS; DMPL 0.025 mm, `;:H A L0 ECN U`, `U`/`D`, end `@`; first coordinate = feed; `V` ignored; 64 B writes, NAK back pressure, keep-alive; cut width 78 cm (KH-720: 63 cm)** | Force command | Enough (USB raw with CDC init, DMPL) | 0.4.0 (CDC) |
| Vevor KH-870A / KI-...A (A-type) | **Plain HPGL at 38400 (serial)** | USB identity, everything else | Not enough | - |
| Vevor SK-720T | **0483:5750 HPGL without CDC init; 16 B writes + 10 ms pauses; CR LF after each command; a prelude and trailer in one tool (section 5)** | Units confirmed (calibration wizard exists, no result published), axis direction, `VS`/`FS`, whether the prelude is needed | Enough (printer class raw, HPGL 40/mm, small paced writes) | 0.3.0 |
| Vevor "vevor53" (unknown model) | **Descriptors; repeat-send issue on Raspberry Pi** | Model, language | Not enough | - |
| Skycut C16/C24/D24, Monoprice MakerCraft | Sections 1.8, 3, 6 (IC#448): 0483:5750 printer class, HPGL 40/mm, absolute moves only, no homing | Speed/force commands; whether CDC init is needed (not reported) | Enough | 0.3.0 |
| Vevor EH-720TS | Sections 1.8, 5, 6 (VEV-EH): 0483:5750, HPGL 40/mm, `VS` mm/s 20-400 + `FS` g up to 500, `@ @` + 101 spaces padding, never replies | Axis direction confirmed only as "X is feed" | Enough | 0.3.0 |
| Vevor KW-780A | Section 1.8 (VEV-KW): USB shows "CH554_CDC", DB9 at 38400 null modem | Language and units only inferred; USB behaviour unclear | Not enough | - |
| USCutter MH MK1 (USB serial) | Sections 1.8, 2.3, 6 (MH, ML256): HPGL/DMPL 40/mm, 9600 hardware flow, small paced chunks | `VS`/`FS` units [I] only | Enough | 0.4.0 (serial) |
| USCutter MH MK2 (printer class) | Sections 1.8, 2.4, 6 (IC#367, IC#168): 7447:5419 class 07, HPGL 40/mm, LF after each command | `VS`/`FS` units | Enough | 0.3.0 |
| USCutter LaserPoint / LaserPoint II | Sections 1.8, 6: USB serial, HPGL; end with `PU0,0;` (quirk source unlocated) | Baud and flow, USB chip, a located quirk source | Not enough (only an Inkcut table row and an unconfirmed quirk) | - |
| Refine MH-365/721/871/1351 | Section 1.8 (SCUT, IC manifest): CH341 serial, HPGL/DMPL 40/mm, OEM of USCutter MH | Baud (assume MH 9600 [I]), real-device report | Enough (as an MH-class alias) | 0.4.0 (serial) |
| Refine RH360 | Sections 1.8, 5, 6 (IC#118): DM/PL only, `ECN` 0.025 mm, ArtCut capture | Baud, flow | Enough (DM/PL preset) | 0.4.0 (serial) |
| Redsail RS360C-RS2000C | Sections 1.8, 2.3, 2.4 (IFT, CPM, SCUT): CH340 1a86:7523, 9600 8N1 RTS/CTS or XON/XOFF, HPGL 40/mm | Real cut report with scale; `VS`/`FS` | Enough | 0.4.0 (serial) |
| Creation PCut CT-630/900/1200 | Sections 1.8, 2.2, 2.3, 6 (CP, IC#425): FTDI serial 9600 8N1 RTS/CTS, DTR+RTS on open, split `PU;` + `PA x,y;`, sends under 4000 B, DM/PL more reliable | FTDI PID [I] | Enough | 0.4.0 (serial) |
| Jinan Kexing 800-PRO | **5740 CDC / 5750 printer modes; HPGL + DMPL; RS-232; SD card** | Units, framing, job end, quirks | Not enough | - |
| GoldCut, SAGA, Seron, HELITIN, Arthur, Art Creation, Cutter Pros, Secabo, US Cutter on 0483:5750 | **Listed by SignCut with that USB id** | Everything per model; firmware may be CH554 (CDC init) or a true printer | Not enough (a generic "0483:5750 HPGL" preset could cover them) | - |

Count: 14 of the 20 rows are "Enough" for an untested preset. 6 of them are in 0.3.0 (printer class:
Jinka PRO, the Jinka contour lines for plain cuts through the same preset, Vevor SK-720T,
Skycut/MakerCraft, Vevor EH-720TS, USCutter MH MK2). 8 wait for 0.4.0 (serial or CDC: Jinka JK/XL,
PixMax 720, Vevor KH-870, USCutter MH MK1, Refine MH, Refine RH360, Redsail, Creation PCut). 6 rows
are "Not enough".

## 2. Transport per family

### 2.1 Framing and terminators

| Fact | Value | Conf. | Source |
|---|---|---|---|
| HP-GL command form | Two-letter mnemonic, comma separated integer arguments, `;` terminator. Most cutters also accept the next mnemonic as the end. | [M] | HP2, HP75, INK `hpgl_encoder.py:517-528`, IC `hpgl.py:33-62` |
| Line breaks | Not needed by HP-GL. But a USCutter MH-365 MK2 over usblp corrupted commands about every 68-72 bytes unless each command ended with `LF`. Inkcut added a "pad" option for this. | [1] | IC#367, IC `hpgl.py:13-14,26-29` |
| `PU x,y` combined form | Lifts and moves on most cutters. A Creation PCut CT630 lifted but did not move; split it into `PU;` then `PA x,y;`. | [1] | IC#425, IC `hpgl.py:15-16,40-47` |
| DM/PL framing | Starts with `;:` (mode one select), commands are single letters, coordinates `x,y` with `,` or space separators, ends with `@` (deselect). `Z` is reset; HI prefers `@`. | [M] | HI, INK `plotter.py:112-133`, IC#118 |
| KNK framing | `ZG;` (or `ZG` then `;`) before HP-GL, `@` and a space at the end. | [M] | INK `plotter.py:135-142`, DEE, IC#266 |
| Device control (HP) | `ESC .` letter, parameters split by `;`, ended by `:`. Run at once, outside the graphics buffer. | [1] | HP75 ch. 10 |
| Trailing padding | Vevor sends `@ @` plus 101 spaces at the end; Inkscape ends with one space; ArtCut DM/PL ends `@ `. Purpose: flush the input buffer [I]. | [M] that padding is used, [I] why | VEV-EH, INK `plotter.py:110`, IC#118 |
| Output terminator | Replies end with `CR` on the 7475A RS-232 unless `ESC.M` changes it. | [1] | HP75 |

### 2.2 Handshake, flow control and chunking

| Fact | Value | Conf. | Source |
|---|---|---|---|
| HP handshake modes | Software check (poll `ESC.B`, send when free space is at least one block), Xon-Xoff, ENQ/ACK (host sends `ENQ`, plotter answers `ACK` when a block fits), hardwire (CTS/DTR). | [1] | HP75 10-18 to 10-23 |
| 7475A buffer | 1024 bytes default; `ESC.@` sets size and mode; Xon threshold 512 bytes. | [1] | HP75 |
| Inkscape serial default | 9600 baud, 8N1, XON/XOFF; reads 2 bytes after writing. | [1] | INK `plotter.py:37-42,150-162`, `plotter.inx:14-54` |
| Inkcut serial default | 9600 baud, no flow control flags set by default. | [1] | IC `transports/serialport/plugin.py:29-37` |
| Inkcut pacing | Inkcut sleeps between path commands, at a rate from the configured device speed, so it does not overrun the cutter's buffer. Spooled (printer) connections send at once. | [1] | IC `plugin.py:287-300,737-752`, ICD |
| MH over USB serial | Large sends made the knife crash; hardware flow did not help; small chunks with pauses did. | [1] | ML256 |
| Creation CT630 | Keep each send under 4000 bytes and never split a command between sends. | [1] | IC#425 |
| CH340 boards on Windows | Need DTR and RTS held high on open (without RTS/CTS flow). Linux does this by default. | [1] | IC#449 |
| Creation PCut serial | 9600 8N1, RTS/CTS on, DTR/DSR off; FTDI latency 1 ms, 64-byte buffers. CT630: assert DTR and RTS on open, keep RTS high before close. | [M] | CP, IC#425 |
| Mimaki handshake | MGL-IIc: HARD, ENQACK, X-PRM, SOFT. MGL-Ic1: HARD, XONOFF. "Close time" 3-60 s of idle ends a job. | [M] | MIM-FX, MIM-AR |
| Graphtec handshake (HP-GL mode) | HARDWIRE, Xon/Xoff, Enq/Ack (Enq/Ack only in HP-GL mode); 300-19200 baud. | [1] | GT-CE6 |
| Summa serial | 9600 baud, 8 bits, no parity, 2 stop bits, hardware or XON/XOFF. Options 2400-57600. Older SummaSign: RTS/DTR "TOGGLE" (hardware, default) or "HIGH" (software). | [1] | SUM-D table 1-1, SUM-SS |
| GCC Expert 24 serial | Fixed 9600 8N1, RTS must be asserted. | [1] | GCC-RE |
| Ioline serial | 9600 8N1, CTS handshake (Studio 8 also Xon/Xoff). | [M] | IOL-ST, IOL-S8 |
| Vevor buffer | 1-4 MB (manual), 16 MB (EH-720TS notes). | [1] each | VEV, VEV-EH |
| Roland handshake | Serial hardware handshake on DTR (pin 20, DB-25); `ESC.@;n:` odd = hardware, even = DTR always high (default 1). ENQ/ACK via `ESC.H` (block 0-15358, default 80) and Xon/Xoff via `ESC.I`. | [M] | ROL-900, ROL-1850, ROL-CM |
| Roland buffer | I/O buffer 1024 bytes (PNC-900/950/1850; `ESC.L` "usually 1024"). Replot memory: GX-24 800 KB, GS-24 2 MB, GX-640 2 MB with an 8 MB buffer, GS2-24 2 MB with 8 MB. | [M] | ROL-900, ROL-1850, ROL-GX24, ROL-GS, ROL-GX640 |
| Roland overrun | PNC-950 "flies off" on buffer overrun; host RTS/CTS needed. | [1] | LHS |
| Roland mode 1 framing | One letter, parameters split by `,` or space, ended by `CR LF`. Mode 2: two letters, ended by `;`. `!xx` commands work in both (ended by `CR LF` in mode 1, `;` in mode 2). Without a terminator the parser may wait for more digits. | [M] | ROL-C2 p.1-3 to 1-5, 1-18 |
| Roland mode select | COMMAND MODE 1 / 2 / AUTO (CM, PNC-1850), default AUTO: the first instructions after power-on fix the mode until a power cycle. A wrong-mode instruction gives "Er1". The GX-24 guide has no such menu. | [M] | ROL-CM p.33-35, ROL-1850 |
| Roland I/O select | GX-24 and GX-640 menu AUTO/USB/SERIAL, default AUTO: the first port that gets data after power-on stays in use until a power cycle. GR2: serial off while USB is connected. | [M] | ROL-GX24, ROL-GX640, ROL-GR2 |

### 2.3 Serial settings table

| Family | Baud | Data/parity/stop | Flow | Conf. | Source |
|---|---|---|---|---|---|
| USCutter MH (vendor manual) | 9600 (Reset button restores 9600) | 8N1 [I] | Hardware | [1] | MH |
| USCutter MH (makerspace wiki) | 9600, back to 9600 after power cycle | 8N1 | XON/XOFF | [1] (snippet) | Kwartzlab wiki |
| MH-721 users | 9600 or 19200 (panel) | - | - | [1] | IFT |
| Generic RS360C-RS2000C (Redsail type) | 9600 | 8N1 | RTS/CTS or XON/XOFF | [1] | CPM |
| Creation PCut | 9600 (not 19200) | 8N1 | RTS/CTS | [M] | CP, IC#425 |
| Secabo | 38400 recommended; C60 V 38400/57600/115200 | - | - | [1] (snippet) | manuals.online |
| Foison C48 | 19200 | - | - | [1] (snippet) | Teesside Hackspace wiki |
| KNK Zing | 57600 | 8N1 [I] | - | [M] | DEE, KNK-ORB |
| Graphtec CC330 | 38400 | - | - | [1] | RLAB |
| Vevor KW-780A DB9 | 38400 with a null modem | - | - | [1] | VEV-KW |
| Summa | 9600 | 8N2 | HW or XON/XOFF | [1] | SUM-D |
| Mimaki | 9600 default, 1200-38400 | 7 or 8 bits, N/E/O, 1 or 2 stop | see 2.2 | [M] | MIM-FX, MIM-AR |
| GCC Expert 24 / II | 9600 | 8N1 | RTS asserted | [M] | GCC-RE, GCC-E2 |
| Ioline | 9600 | 8N1 | CTS | [M] | IOL-ST, IOL-S8 |
| Gerber enVision | 9600 | 8N1 | - | [1] | GERB |
| Roland (PNC, CM, GX-24, GX-640) | 9600 default; 4800/9600 (CM also 19200) | 8N1 default; 7/8 bits, 1/2 stop, N/O/E | Hardware (DTR) default, or XON/XOFF | [M] | ROL-900 p.5, ROL-GX24, ROL-GX640 p.89-94, ROL-CM p.33 |

Rule for a driver [I]: the baud on the panel must match the host. Offer 9600 first, then 19200,
38400, 57600. SignCut gives the same advice (snippet).

### 2.4 USB identification

| Device | Class | VID:PID | Conf. | Source |
|---|---|---|---|---|
| USCutter MH MK2 | 07 printer, CUPS URI `usb://USCutter/Series` | 7447:5419 (7447 not in usb.ids) | [M] | IC#168, IC#367, USC-LX |
| Vevor EH-720TS and others; Skycut / Monoprice MakerCraft | 07/01/02 printer | 0483:5750 | [M] | VEV-EH, IC#448 |
| Jinka XL Pro (printer mode) | 07 printer | 0483:5750, STM32 "XILI / STM32 USB DEVICE" or GD32 "GigaDevice / GD32-USB_Printer" | [1] | I53 |
| Vevor KH-870 | product "CH554_CDC", interface 07/01/02, needs CDC requests | 0483:5750 | [1] | MCM |
| Note on 0483:5750 | This is a stock STMicroelectronics PID that usb.ids lists as "LED badge -- mini LED display". It does not by itself identify a cutter. Also check class 07 and the product string. | [M] | USBIDS |
| Redsail RS500C and CH340 boards | vendor serial | 1a86:7523 (CH340), 1a86:5523 (CH341 serial mode) | [M] | IFT, SCUT, USBIDS |
| WinChipHead "PL2303" labelled adapter | vendor serial | 4348:5523 | [1] | USBIDS |
| Prolific PL2303 adapter (MH-721 DB9) | vendor serial | 067b:2303 | [1] | IFT |
| FTDI FT232 (Creation, KNK Zing, newer rebrands) | vendor serial | 0403:6001 [I] for the PID | [M] that FTDI is used | CP, SCUT, DEE |
| CP210x | vendor serial | 10c4:ea60 | [1] | USBIDS; no cutter found that uses it |
| Summa USB | menu "USB class": Summa port 1-4 (vendor), Printer Uni, Printer Bidi | 099F:0100, 0102, 0103, 0104 (099F not in usb.ids) | [1] | SUM-D, SUM-S2, SUM-VID |
| Mimaki | driver required on Windows; a CG-60SR bound the Linux USB printer class driver (kernel log) | VID 0x0A50, PIDs unknown | [1] | USBIDS, MIM-FX, IC#401 |
| Graphtec | see graphtec-gpgl.md | VID 0x0B4D | [M] | USBIDS |
| GCC | not USB serial | usb.ids has 0x07D7 "GCC Technologies, Inc." (maybe another company) | unresolved | USBIDS, GCC-RE |
| Roland DG | GX-640 series: USB printer class ("Device Class Definition for Printing Device 1.1"); GS-24 written via `/dev/usb/lp0` [I printer class] | VID 0x0B75; PID 0x0302 for CX-500/400/300 (one listing); GX-24, GS-24, GS2-24, STIKA PIDs unknown | [M] VID, [1] PID | USBIDS, OEMD, ROL-GX640 p.94, IC#334, IC#193 |

How to detect the model [I]:

1. USB printer class (07): read the IEEE 1284 device ID string (usblp `LPIOC_GET_DEVICE_ID` on
   Linux, the same from libusb with a class request). It names manufacturer and model on most
   devices. Combine with VID:PID.
2. USB serial bridge: VID:PID names only the chip. Ask the cutter: `OI;` returns the model
   number on HP-style devices (Graphtec returns "7550" or "7586" by menu). Most Chinese boards
   never reply (Vevor EH-720TS "never replies"). So the person picks the model.
3. Never send a query that the device might take as a motion command. `OI`, `OS`, `OE`, `OH`
   are safe on HP-GL devices. `ESC.` sequences are not portable (see `ESC.R` in section 4).

### 2.5 Status queries

| Query | Reply | Who | Conf. | Source |
|---|---|---|---|---|
| `OI;` | identification string, up to 30 chars + terminator | HP, Graphtec ("7550"/"7586") | [M] | HP2, GT-CE6 |
| `OS;` | status byte, up to 3 digits | HP, Graphtec | [M] | HP2, GT-HPGL |
| `OE;` | error number, 1 digit | HP, Graphtec | [M] | HP2, GT-HPGL |
| `OH;` | hard clip limits, 4 integers | HP, Graphtec; GCC Expert 24 returns `0,0,1000000,7454` | [M] | HP2, GCC-RE |
| `OF;` | output factor: units per mm, `40,40` | HP 7475A, Graphtec | [M] | HP75, GT-HPGL |
| `OW;` | window | HP, Graphtec | [M] | HP75, GT-HPGL |
| `ESC.B` | free buffer bytes (0-1024) + CR | HP 7475A | [1] | HP75 |
| `ESC.O` | extended status, 6 bits (8 = buffer empty, 16 = VIEW pressed, 32 = paper lever up) | HP 7475A | [1] | HP75 |
| `ESC.E` | RS-232 error code, clears it | HP 7475A | [1] | HP75 |
| `ESC.R1:`, `ESC.R3:`, `ESC.R4:` | read settings registers (`ESC.C1;reg;val:` writes) | GCC Expert 24 | [1] | GCC-RE |
| any | no reply at all | Vevor EH-720TS, most printer-class Chinese boards | [1] | VEV-EH |
| Roland `OI;` | model number: "900", "950", "1850", "1200" | PNC, CM | [M] | ROL-900, ROL-950, ROL-1850 |
| Roland `OF;` / `OO;` | `40,40` / `0,0,0,0,1,0,0,0` | PNC | [M] | ROL-900, ROL-1850 |
| Roland `ESC.O` | 0 data in buffer, 8 empty, 16 data + paused, 24 empty + paused | PNC, CM | [M] | ROL-900, ROL-1850, ROL-CM |
| Roland over a USB-parallel adapter | nothing comes back; a read stalls the bulk endpoint and later writes are dropped silently | CX-24 + PL2305 | [1] | CAMMCUT |

### 2.6 Network

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Summa S Class 2 / 3 | Ethernet, DHCP or static, IP shown in the Communication > LAN menu. The first port that gets data (USB or LAN) stays active. | [M] | SUM-S2, SUM-S3 |
| Summa TCP port | Not stated anywhere. 9100 (raw print) is a guess. | unresolved | - |
| Mimaki CG-AR | Has a LAN port; protocol not read. | [1] | MIM-AR |
| KNK Zing Orbit | Wi-Fi through a "WIFI(CLIENT)-SERIAL" bridge, ad hoc address 192.168.16.254. A TCP to serial bridge [I]; port unknown. | [1] | KNK-ORB |

## 3. Units, axes, origin and rotation

| Fact | Value | Conf. | Source |
|---|---|---|---|
| HP-GL plotter unit | 0.025 mm, 40 per mm, 1016 per inch. | [M] | HP2 p.12, SUM-SS ("HP-GL addressing fixed 0.025 mm"), MIM-FX, INK `plotter.inx:66` |
| 7475A and 7470A exceptions | 7475A manual: "approximately 40.2 per mm, about 1021 per inch". 7470A manual: "approximately 1000 per inch". One user measured 1021 as correct on his plotter. | [1] each | LP548 |
| Inkcut scale | 1021 per inch for HP-GL and DM/PL (`scale = 1021/90` with 90 px per inch), no stated reason. | [1] | IC `protocols/hpgl.py:21`, `protocols/dmpl.py:25`, `core/svg.py:31` |
| Chinese boards | 40 per mm by four independent reports (Skycut, Vevor, MH, ArtCut capture: a 20 mm square is 800 units). Vendor "0.0245 mm/step" or "1000 DPI" are mechanical steps, not the command unit. | [M] | IC#448, VEV-EH, ML256, IC#118 |
| HELO cutter | 1000 per inch reported. | [1] | LP548 comment 11 |
| Mimaki step | MGL-IIc 0.025 mm (default) or 0.01 mm; MGL-Ic1 0.05 (default), 0.025 (CG-AR only), 0.1 mm. | [M] | MIM-FX p.3.60, MIM-AR p.35 |
| Graphtec | Menu step size (0.1/0.05/0.025/0.01 mm) is for GP-GL; HP-GL is 0.025 mm. | [I] | GT-CE6 |
| DM/PL `EC` | `EC1` 0.001 in, `EC5` 0.005 in [M]; `ECM` 0.1 mm [1]; `ECN` 0.025 mm [I by elimination]. `EC` also homes and resets the window. | see cell | HI, INK `plotter.py:120-121`, IC#118 |
| Summa DM/PL addressing | Menu: 0.025 mm, 0.001 in, 0.1 mm, 0.005 in; default 0.025 mm (Europe), 0.001 in (US). | [M] | SUM-SS, SUM-S1 |
| Roland unit | 0.025 mm, 40 per mm, in mode 1 and mode 2. `OF` returns `40,40`. A CutStudio window `IW0,0,23360,64000` is 584 mm x 1600 mm. Mechanical steps (0.0125, 0.0035, 0.05 mm) are not the command unit. | [M] | ROL-CM p.34, ROL-900 p.19, ROL-1850 p.39, ROL-GX24, CAMMCUT, IC#405 |
| Roland axes (ROTATE 0, default) | Origin front left of the material, +X to the right across the carriage, +Y away from the operator along the feed. ROTATE 90: origin front right, +X away from the operator, +Y to the left; the driver's own rotate must then be off. | [M] for 0 deg (GX-24 image + GS2-24 p.206), [1] for 90 deg | ROL-GX24, ROL-GS, ROL-GX640 p.51 |
| Roland origin | Set near the left pinch roller after media setup; ORIGIN key moves it. "Cutting cannot be performed on areas ... with negative coordinates." | [1] | ROL-900 p.10 |
| Roland coordinate range | ±(2^26 - 1); the cut is clipped at the physical area (the tool stops at the boundary and lifts). Decimals are rounded. | [M] | ROL-C2 p.2-3 |
| Roland STIKA swap | X and Y swapped versus other Rolands (only Inkcut says so). | [1] | IC manifest.enaml:70-97 |
| Origin, HP 7475 style | Summa "RIGHT FRONT" (7475 style) or "CENTRE" (758x style); Mimaki "LOWER RIGHT" or "CENTER" (CENTER limits length to 3 m); Graphtec "LOWER LEFT" or "CENTER"; Ioline 7475 and DM/PL lower left, 7596 centre. These likely name the same corner seen from different sides. | [M] for the menus, [I] for "same corner" | SUM-SS, MIM-FX, GT-CE6, IOL-ST |
| Origin, Chinese boards | Set on the panel; Vevor: front right, X is the media feed, Y the carriage. Reset forgets the origin. Skycut: no homing or limit switches. | [1] | VEV-EH, IC#448 |
| Axis directions | GCC Expert 24: X is the feed axis, Y the carriage. Not stated by Summa, Mimaki, Graphtec or Ioline. | [1] / unresolved | GCC-RE |
| Negative coordinates | Never send them to Chinese boards. | [M] | IC `hpgl.py:36-38` comment, VEV-EH |
| `PR` relative moves | Accepted but ignored on Skycut/MakerCraft. Use absolute only. | [1] | IC#448 |
| Rotation and mirror | Not a device command in any source; done on the host (Inkscape rotates 0/90/180/270 and mirrors in its transform). Roland STIKA needs X and Y swapped (Inkcut preset). | [M] host-side | INK `hpgl_encoder.py:103-192`, IC manifest.enaml:70-97 |

Mapping to FlatCraft [I]: FlatCraft x is across the carriage, y is the feed. For a device with
X = feed and Y = carriage (GCC, Vevor), device X = app y and device Y = app x, then mirror as the
profile says, then multiply by 40 (times a calibration factor), then round the absolute value.

## 4. Command table

Columns give what each dialect does with the command. "-" means not found in our sources.
"Panel" means the setting is on the cutter and no host command was found.

| Command | Meaning | Plain HP-GL / HP-GL/2 | Roland CAMM-GL | Summa HP-GL | Mimaki MGL-IIc | Graphtec HP-GL mode | GCC | Chinese MH class | KNK Zing | Conf. / Source |
|---|---|---|---|---|---|---|---|---|---|---|
| `IN` | initialize | yes | `IN;` (mode 2) [M] | yes | yes | yes | yes (`IN;PA;...`) | yes | yes after `ZG;` | [M] HP2, GT-HPGL, GCC-RE, VEV-EH, INK, IC |
| `DF` | default settings | yes | yes [M] | - | - | yes | - | - | - | [1] HP2, GT-HPGL |
| `PA` | plot absolute | yes | yes; mode 1 `D`/`M` absolute | yes | yes | yes | yes | yes | yes | [M] |
| `PR` | plot relative | yes | yes; mode 1 `I`/`R` relative | yes [I] | yes [I] | yes [I] | - | accepted but ignored (Skycut); avoid | - | [1] IC#448 |
| `PU` / `PD` | tool up / down, with optional `x,y` | yes | yes; mode 1 `M` (up) / `D` (down) | yes | yes | yes | yes | yes; on CT630 `PU x,y` does not move | yes | [M]; [1] IC#425 |
| `SP n` | select tool | yes (pen) | 0-8 (PNC-1850); ignored unless the TOOL-CHG / SP CMD menu allows (default ignore); also `!ST 0/1` | `SP1` knife, `SP2` pen ("INSERT PEN" prompt), `SP4` extra tool; only if Tool command = ACCEPT | yes if PRIORITY = HOST | yes | `SP0` seen | `SP1` blade, `SP2` crease head (EH-720TS) | yes | [M] SUM-SS, MIM-FX; [1] VEV-EH, GCC-RE |
| `SP0` | put tool away | yes | ignored by default [I] | - | - | - | yes | harmless (Inkscape ends with it) | yes (Inkscape KNK end) | [1] INK `plotter.py:110,142` |
| `VS v` | speed | cm/s (pen) | cm/s: 1-20 (PNC-900), 1-40 (PNC-950), 1-85 (PNC-1850); host value ignored by default on GX-640, CM, PNC-1850 | yes; range 50-1000 mm/s on panel (arg unit [I] cm/s) | yes, panel 1-70 cm/s; `ZA` pen-up speed | 1-40 (Craft ROBO) or 1-60 (CE5000) | `VS15` seen | mm/s 20-400 (EH-720TS) | - | [1] each: GT-HPGL, MIM-FX, VEV-EH, GCC-RE |
| `FS f` | force | not in HP-GL/2 reference; 7475A has none | `!FS` (with `!`), 30-500 g in 10 g steps (PNC-1850); none on PNC-900/950; ignored by default | not documented (panel 0-600 g) | yes, unit unknown; `ZF` also pressure | levels 1-31 or 1-38, not grams | grams (`FS70`) | grams up to 500, only with `VS` (EH-720TS) | - | [1] each; [M] that it is not portable |
| `AS a` | acceleration | 7475A has no AS [I] | - | - | yes | 1-3 (a x 0.5 G) | `AS0.7` seen | - | - | [1] GT-HPGL, MIM-FX, GCC-RE |
| Knife offset | blade offset | none | none (DIP SW-7 on PNC-900/950, panel on later models) | none found (panel, default 0.45 mm) | `ZO` (panel 0.00-2.50 mm) | `FC p,q` (unit not stated) | `TO` mm (`TO0.500`) | none; do it on the host | none; host | [1] each |
| `OF` | output factor (returns `40,40`). Not a knife offset. | yes | returns `40,40` | - | - | yes | - | - | - | [M] HP75, GT-HPGL |
| `FD θ` | blade rotation control | - | - | - | - | yes | - | - | - | [1] GT-HPGL |
| Overcut | extra cut past the start of a closed path | none | panel (CM, GX) | panel 0-10 units (about 0.1 mm each, default 1) | - | - | - | none; host | none; host | [1] SUM-D; host-side in INK `hpgl_encoder.py:323-345` |
| Tangential emulation | lift and turn the knife at sharp corners | none | - | not a command (Summa uses the term for competitors' drag knife features) | - | - | - | none | none | [1] SUM-S1 |
| `ZO` | Mimaki: blade offset. Not an HP command. | - | - (not in any Roland list) | - | yes | - | - | - | - | [1] MIM-FX |
| Roll vs sheet | media type | none | panel / sensors | panel / sensors | panel | panel | panel | panel | panel | [I] |
| `ZG` | KNK: enter HP-GL mode | - | - | - | - | - | - | - | yes | [M] INK, DEE, IC#266 |
| `@` | DM/PL deselect; KNK end of job; Vevor end padding | - | - | DM/PL | - | - | - | yes (`@ @` + spaces on Vevor) | yes | [M] HI, INK, VEV-EH |
| `OI`, `OS`, `OE`, `OH`, `OW` | output queries | yes | yes; `OI` returns the model ("900", "950", "1850", "1200"); also `OA OC OO OP` | - | - | yes | `OH` yes | no reply | - | [M] HP2, GT-HPGL, GCC-RE |
| `ESC.B`, `ESC.O`, `ESC.E` | buffer, status, error | yes (7475A) | yes; `ESC.O` 0 data, 8 empty, 16 data + paused, 24 empty + paused | - | - | - | `ESC.R` means something else | - | - | [1] HP75, GCC-RE |
| `ESC.@`, `ESC.H`, `ESC.I`, `ESC.M`, `ESC.N` | handshake setup | yes (7475A) | yes; `ESC.@;n:` odd = hardware DTR handshake (default 1) | - | - | - | - | - | - | [1] HP75 |
| `ESC.R` | HP: reset handshake. GCC: read settings register. | conflict | reset device control (HP meaning) | - | - | - | conflict | - | - | [1] each |
| `SLN;` / `SLF;` | KNK laser pointer on / off | - | - | - | - | - | - | - | yes | [1] DEE |

DM/PL commands (Houston Instrument, Summa, Ioline, Chinese boards):

| Command | Meaning | Conf. | Source |
|---|---|---|---|
| `;:` | select (start), mode one, XON/XOFF | [1] | HI 1.2.1 |
| `@` | deselect (end) | [M] | HI, IC#118, INK |
| `Z` | reset | [1] | HI |
| `H` | home | [M] | HI, INK |
| `A` / `R` | absolute / relative | [M] | HI, INK |
| `U` / `D` | tool up / down, followed by `x,y` | [M] | HI, INK, IC#118 |
| `Pn` | tool select | [M] | HI, INK |
| `Ln` | line type (`L0` solid) | [M] | INK, IC#118 |
| `Vn` | speed (in/s in inch modes, cm/s in mm modes) | [1] | HI |
| `ECn` | unit: `1` 0.001 in, `5` 0.005 in, `M` 0.1 mm, `N` 0.025 mm [I] | see section 3 | HI, INK |
| `Nnnn`, `Bnnn`, `K` | DMP-40V knife: rotate to angle, lift threshold, knife home | [1] | HI (DMP-40V) |
| `F n` | seen in ArtCut output before `@` (`F800`); meaning unknown | [1] | IC#118 |

## 5. Typical jobs as byte strings

All examples cut a 20 mm square at the origin (800 units at 40 per mm). They are built from the
sources named and are not captured from a device by us.

Plain HP-GL (Inkscape style) [1] INK `plotter.py:103-110`, `hpgl_encoder.py:517-528`:

```
IN;PU;SP1;PU0,0;PD800,0,800,800,0,800,0,0;PU0,0;SP0;IN;\x20
```

Chinese MH class, safe form [M] from VEV-EH, IC#425, IC#367 and the LaserPoint report [I] for the
combination:

```
IN;\n
SP1;\n
VS100;\n
FS80;\n
PU;\n
PA0,0;\n
PD;\n
PA800,0;\n
PA800,800;\n
PA0,800;\n
PA0,0;\n
PU;\n
PA0,0;\n
@ @<101 x \x20>
```

Notes: `FS` only after `VS` (EH-720TS); the last pen-up position is absolute (LaserPoint); `LF`
after each command for the MK2 printer-class boards; no negative coordinates.

KNK Zing [M] INK `plotter.py:135-142`, DEE:

```
ZG;IN;SP1;PU0,0;PD800,0,800,800,0,800,0,0;SP0;PU0,0;@\x20
```

DM/PL, 0.025 mm mode (ArtCut output for a Refine RH360, square of 800 units) [1] IC#118:

```
;:H A L0 ECN U V10 U0,0 D0,0 D0,800,800,800,800,0,0,0 U0,0 U800,0 U F800 @\x20
```

DM/PL, Inkscape style (0.001 in units) [1] INK `plotter.py:129-133`:

```
;:HAL0V10EC1U0,0,D787,0,787,787,0,787,0,0,P0,U0,0,Z\x20
```

(20 mm is 787 units of 0.001 in.)

GCC Expert 24 header, observed from the vendor software [1] GCC-RE:

```
IN;PA;AS0.7;TO0.500;AB;SP0;TO0.500;VS15;FS70;
```

Roland CAMM-GL III mode 2, as captured from Roland software on a PNC-950 [1] IC#405 (with a 50 mm
square, units 0.025 mm):

```
;IN;PA0,0;IW0,0,23360,64000;VS40;PU0,2000;PD2000,2000;PD2000,0;PD0,0;PD0,2000;PU;PU;
```

A second capture of Roland output (camm-gl3) starts with `\x03` and five `\r\n`, then
`;IN;PA0,0;IW0,0,47000,64000;VS30;`, the cut, and ends with `PU0,0;` [1] CAMM3 `SVG.java:78-82`.
Neither capture sends `!FS`. Our 20 mm square in the same style [I]:

```
;IN;PA0,0;VS20;PU0,0;PD800,0;PD800,800;PD0,800;PD0,0;PU0,0;
```

Roland mode 1 (PNC-900 class) [1] ROL-900 p.18, ROL-C2 [I] for the exact string:

```
H\r\nM0,0\r\nD800,0,800,800,0,800,0,0\r\nM0,0\r\n
```

Jinka XL PRO 721 / 1351, the vendor's sample job `test3.plt` [1] JI-T3: 2828 bytes on one line, no
CR or LF. It starts `IN;PA;PU0,0;PU129,1913;PD129,1913;PD18,1895;` and ends `PD129,18;PU0,0;!PG;`.
Commands used: `IN`, `PA`, `PU x,y` and `PD x,y` with one point each, and `!PG`. No `SP`, `VS` or
`FS`. The contour job `test2.plt` [1] JI-T2 starts `TB25,2887,4310;CT1;IN;PA;PU0,0;` and ends the
same way. Our 20 mm square in this style [I] (JINKA section 3):

```
IN;PA;PU0,0;PU0,0;PD0,0;PD800,0;PD800,800;PD0,800;PD0,0;PU0,0;!PG;
```

Jinka, a tester's job from SignMaster Cut that cut a 250 mm line on a real Jinka [1] I53-SM. 51 bytes,
kept byte for byte as `vectors/hpgl/jinka-signmaster-250mm.plt`. One CR LF at the end only:

```
IN;PU81,97;PD81,177;PU81,97;PD95,10097;PU94,0;PG;\r\n
```

It uses `PU x,y` and `PD x,y` with one point each, no `PA`, no `SP`, no `VS`, and ends `PG;` without
`!`. The first stroke is 80 units (2 mm), then the head goes back up and cuts the line: 97 to 10097
is 10000 units, 250 mm at 40 per mm. The x drift (81 to 95) is likely SignMaster's blade offset
handling [I].

Vevor SK-720T framing as one open-source tool sends it [1] TRF (`vevor-cut.c`, README): raw bulk OUT
to endpoint 0x02 with no CDC requests (detach the kernel driver, claim interface 0, clear halt),
writes of 16 bytes with a 10 ms pause after each, clear halt at the end. Every command ends with
CR LF. The tool sends a prelude `PU;PU0,0;PU;IN;PA;PU;` and a trailer `PU;PA;PU0,0;PU;PU0,0;PU;`.
FlatCraft does not copy that prelude into any of its forms: it comes from one AGPL tool and puts
`PU;` before `IN;`. Whether a job without it cuts is a tester question (section 9).

## 6. Quirks per brand

- **HP-GL in general:** `FS` and the knife offset are not portable. Send them only from a brand
  profile that knows the unit. [M]
- **USCutter MH MK2 (printer class):** `LF` after each command over usblp, or commands get
  corrupted every 68-72 bytes. [1] IC#367
- **USCutter MH (USB serial):** big writes crash the knife; send small chunks with pauses. Panel
  speed is not the real speed: about 0.52 x setting + 24.8 mm/s for settings 10-300, saturating
  near 190-250 mm/s; per axis, so diagonals are faster. [1] ML256
- **USCutter LaserPoint:** a final bare `PU;` left the LCD at "Waiting" and needed a power cycle;
  end with `PU0,0;`. [1] source unlocated (reported by the craft research pass; the Inkcut issue
  could not be found again, so treat as unconfirmed)
- **Creation PCut CT630:** `PU x,y` lifts without moving; split into `PU;` + `PA x,y;`. Sends
  under 4000 bytes; DM/PL was more reliable than HP-GL. [1] IC#425
- **Refine RH360:** DM/PL only. [1] IC#118
- **Vevor EH-720TS:** `FS` works only with `VS` in the same setup; `SP2` is a second head with a
  physical offset; never replies; init seen as `IN;PU0,0;PD1,1;PU0,0;`. [1] VEV-EH
- **Jinka XL Pro / PRO (printer class):**
  - Job end: the tester's working job ends `PU94,0;PG;` and one CR LF [1] I53-SM; the vendor tool's
    sample jobs end `PU0,0;!PG;` [1] JI-T3, JI-T2. Which ones the firmware takes is open (section 8).
  - The panel's SETUP has an "X, Y scale" setting ("you are not advised to change this setting"): a
    changed scale on a used machine changes every cut. [1] JI-XLP2
  - The panel switches the USB mode between "Virtual COM" and "Printer". FlatCraft 0.3.0 needs
    "Printer" (`0483:5750`). [1] JI-XLP
  - Speed, force and pen position: the 1351 (2019) takes them only from its panel; the 720 (2025)
    takes them from the software. [1] I53-SM
  - The tester's answer in #53 [1] I53-SM: the scale is right (a 250 mm line cuts 250 mm at 40 per
    mm); the head moves left from the origin; the origin is at the front right; panel values Jinka
    720 speed 128 mm/s force 47, Jinka 1351 speed 97 mm/s force 105; no HPGL/DMPL switch on the
    panel. The 720 also does semi-automatic contour cutting.
  - A FlatCraft 0.3.0 job on the 1351 with a 200 mm roll, written feed first (`swap_xy`) with no
    mirror, came out turned 180 degrees: every shape at (W - x, H - y), sizes exact, and the knife went
    to the far left edge of the roll first. The vinyl feeds from the back to the front; the first cut
    is at the origin at the front. [1] I53-T2
- **Vevor KH-870 (CH554_CDC board):** its printer-class interface is a costume. Printer class
  requests stall or return junk; the board runs a job only after the CDC requests `SET_LINE_CODING`
  (9600 8N1) and `SET_CONTROL_LINE_STATE` (DTR and RTS). Without them the data is ACKed and not run.
  It drops off after idle unless DTR/RTS is set again every 15 s. Writes of at most 64 bytes; a full
  buffer NAKs and never resend a partly accepted write. [1] MCM
- **Skycut / MakerCraft:** `PR` ignored; no homing switches, keep about 100 mm free at the right.
  [1] IC#448
- **CH340 boards on Windows:** assert DTR and RTS. [1] IC#449
- **KNK Zing:** `ZG;` first, `@` last, 57600 baud. [M] DEE, INK
- **KNK Force:** not a host-drivable HP-GL device. [1] KF
- **Summa:** host `SP` (and pen pressure and velocity) only obeyed if "Tool command" is ACCEPT
  (default). Force, offset and overcut are panel settings or set by the Summa Cutter Control app.
  [M] SUM-SS, SUM-S2
- **Mimaki:** host `VS`/`FS`/`ZO` only obeyed if PRIORITY = HOST; changing the command language
  clears the receive buffer; a job ends after the "close time" of idle. [M] MIM-FX, MIM-AR
- **Graphtec:** factory default is HP-GL with origin lower left; `FS` is a level, not grams; the
  CE5000-40 does not auto-switch languages. [1] GT-CE6, GT-HPGL
- **GCC Expert 24:** USB on the Expert II disables serial; `ESC.R` reads settings. [1] GCC-E2,
  GCC-RE
- **Inkscape DM/PL output:** uses `EC1` (1000 per inch) but its default resolution is 1016 dpi,
  so output is 1.6 % too big unless the user changes it. [I] from INK `plotter.py:132`,
  `plotter.inx:66`
- **Roland, host settings ignored by default:** "VS COMD" and "!FS CMD" (GX-640) and "VS/FS
  COMMAND" (CM, PNC-1850) default to DISABLE / IGNORE, so panel values win; `SP` is ignored unless
  the tool-change menu allows it. The GX-24 guide has no such menu, so whether it obeys host `VS`
  and `!FS` is unknown. [M] ROL-GX640 p.90, ROL-CM, ROL-1850
- **Roland force is `!FS`, not `FS`.** The PNC-900 and PNC-950 have no force command at all. [M]
  ROL-900, ROL-950, ROL-1850
- **Roland offset:** no host command; DIP switch SW-7 (0.25 or 0.5 mm) on PNC-900/950, panel
  OFFSET on later models (GX-24: 0-1.000 mm, default 0.250). FlatCraft must either keep the panel
  offset and not compensate, or ask the person to set it to 0 and compensate on the host. Never
  both. [M] ROL-900, ROL-GX24
- **Roland errors:** Er1 wrong command (also a wrong-mode command), Er2 wrong parameter count, Er3
  out of range (GX-24: clear by power cycle; CM: `IN` or `OE`), Er15 framing/parity, Er16 buffer
  overflow. [M] ROL-CM, ROL-GX24
- **Roland PNC-950 heavy mode:** with DIP SW-8 "heavy" the speed is capped at 10-100 cm/s. [1]
  ROL-950
- **Roland GS-24 on Linux:** works through `/dev/usb/lp0` directly, not through CUPS. Random hops
  to the origin were reported on one GS-24 (suspected flow control). [1] IC#334, IC#193, IC#197
- **Roland CX-24 over PL2305:** never read from the device (stalls, later writes dropped);
  `SP` ignored. [1] CAMMCUT
- **Inkcut "camm-gl1" output** mixes mode 1 letters with `;` and plain `FS`; a PNC-950 owner
  reported the cutter "does not understand this", while plain mode 2 HP-GL worked. Do not copy
  that mix. [1] IC#405, IC `protocols/camm.py:10-24`
- **Roland PNC-1100:** a user needed a scale of about 11.1 px per unit in Inkcut, close to the
  11.29 that 0.025 mm and 90 px per inch give. [I] from IC#431

## 7. Parallel port (Centronics / IEEE 1284)

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Cutters with a parallel port | Roland PNC-900, PNC-950, PNC-1850/1200, CM-500/400/300, CX-24 (vendor manuals and cammcut); Roland GR-640 (Inkcut preset and a user report); Vevor Smart 1 (Inkcut preset); Ioline SmarTrac and Studio; Graphtec FC8000 (some). | [M] for Roland, [1] for the rest | ROL-900, ROL-950, ROL-1850, ROL-CM, CAMMCUT, IC#456, IC manifest.enaml:64-69,270-277, IOL-ST |
| Real cutter on a USB-parallel adapter | cammcut drives a Roland CX-24 through a Prolific PL2305 adapter on Linux. It never reads: a read stalls the bulk endpoint and later writes are silently dropped. A Roland GR-640 cuts plain HP-GL over parallel (adapter or native port not stated). | [1] each | CAMMCUT, IC#456 |
| Roland parallel replies | Roland HP-style replies (`OI`, `ESC.B`, `ESC.O`) are documented for the serial port. Over parallel the machine sends nothing back (cammcut). | [1] | ROL-900, CAMMCUT |
| Direction | Treat parallel as write-only. HP-GL replies (`OI`, `ESC.B`) go over RS-232 on the HP and Graphtec devices we read about. No source shows a cutter answering over parallel. | [I] | HP75, GT-CE6 |
| Handshake | Plain Centronics compatibility mode (strobe, busy, ack) is enough to send data; the cutter throttles with BUSY. No source asks for ECP or EPP. | [I] | - |
| Linux path | A native port is `/dev/lp*` or `/dev/parport*`; a USB adapter is `/dev/usb/lp*` (usblp). Inkcut lists all three and writes raw bytes to the file. | [1] | IC `transports/parallelport/plugin.py:74-103` |
| macOS and Linux via CUPS | Inkcut docs: add the cutter as a "Raw Queue" printer (Linux: system-config-printer, Generic driver; macOS: CUPS web admin, make "Raw", model "Raw Queue"), then print to it. | [1] | ICD |
| USB-to-parallel adapters | They are USB printer class (07) devices. They speak only the printer protocol; they cannot bit-bang or read lines freely. Modes: unidirectional, bidirectional, IEEE 1284.4. | [1] | HAD, LKU |
| Prolific PL2305 (067b:2305) | Reported to need a usblp "unidirectional" quirk on some Linux setups. That quirk is not in the mainline usblp quirk table (which has only HP, NEC, Kyocera, Brother and Epson entries). | [1] | PL2305, LKU lines 202-230 |
| WCH CH340S / CH341 printer mode (1a86:7584) | One report of a printer status failure ("offline") with a LogiLink CH340S adapter. | [1] | PL2305 (answers.launchpad.net 1156210), USBIDS |
| Status lines | usblp does not expose BUSY, PAPER OUT or SELECT directly; it reads a status byte through a class request. Linux may think the device is offline if the cutter does not drive SELECT and PAPER OUT the printer way. | [1] | HAD, LKU |
| Other cutter + adapter reports | Apart from cammcut (CX-24 + PL2305), we found no report of a cutter working or failing through a USB-to-parallel adapter. No report at all for a CH341 printer-mode adapter with a cutter. A Vevor makerspace guide described the parallel route with `/dev/usb/lp0` but used serial itself (the page is now gone). | gap | search 2026-12-14 |

What FlatCraft can do [I]: offer "USB printer / parallel adapter" as a write-only transport.
Write in small blocks and let usblp block while the device is busy. Do not wait for replies.
Pace by the estimated cut time (as Inkcut does) because there is no buffer query.

## 8. Contradictions and gaps

| Fact | Source A says | Source B says | Resolution |
|---|---|---|---|
| Units per inch | HP-GL/2 reference: 1016 per inch (0.025 mm). Summa, Mimaki, four Chinese-board reports agree. | HP 7475A manual: about 1021; HP 7470A: about 1000; HELO cutter: 1000; Inkcut code: 1021 with no reason. | 40 per mm wins (vendor references and several real devices). Keep a per-machine calibration factor (measure a 250 mm line) for the odd ones. |
| Inkcut DM/PL scale | Inkcut applies 1021/90 whatever `EC` mode its init sends (`dmpl.py:25,29-36`). | `EC1` is 0.001 in, `ECN` 0.025 mm. | Probable Inkcut bug [I]. FlatCraft derives the scale from the `EC` it sends. |
| `ECM` / `ECN` meaning | Inkscape comment: `ECM` = 0.1 mm. ArtCut output with `ECN` gives 800 for 20 mm (0.025 mm). | HI table OCR lost the pairing. | `ECN` = 0.025 mm is backed by a real-device capture [1]. `ECM` = 0.1 mm unresolved; read HI table 2-1 in the page viewer. A wrong pick scales the job by 4. |
| Inkscape DM/PL scale | Inkscape sends `EC1` (1000 per inch). | Its default resolution is 1016 dpi. | 1.6 % too big by default [I]. Not our problem, but do not copy the pairing. |
| USCutter MH flow control | Vendor manual: hardware. | Makerspace wiki (snippet): XON/XOFF. | Vendor manual wins. The generic manual (CPM) lists both, so the boards may accept both [I]. |
| Summa stop bits | SummaCut D manual: 2 stop bits. | Every other vendor: 1. | Unresolved. Try 8N1 and 8N2 on a real Summa, or read the S Class 2 serial table. |
| `0483:5750` | Two Vevor and Skycut owners: their cutter. | usb.ids: "LED badge -- mini LED display". | Both true: it is a stock ST PID. Detect by VID:PID plus class 07 plus the 1284 ID string. |
| Vevor USB | Several owners: USB printer class. | SignCut: FTDI driver for Vevor. KW-780A: shows "CH554_CDC". | Vevor sells several boards. Treat as separate profiles by VID:PID. |
| KNK Zing | Inkcut supported-devices table: "Works: No". | Real-device report (IC#266) and DeeEmm: works with `ZG;` + HP-GL. | Real-device reports win. |
| `OF` | The brief guessed "Roland's OF" as blade offset. | HP 7475A and Graphtec: `OF` is Output Factor, returns `40,40`. | Vendor references win, Roland included (`OF` returns `40,40` on PNC-900/950/1850). Roland has no offset command at all. Do not send `OF` as an offset. |
| `FS` unit | Graphtec: level 1-31/38. GCC and Vevor: grams. | HP 7475A: no FS; HP-GL/2 reference: not listed. | All true per brand. `FS` lives in the brand profile only. |
| Knife offset command | Graphtec `FC`, Mimaki `ZO`, GCC `TO`. | Summa: none found; Chinese: none. | Per brand. Default is host-side offset (as FlatCraft already does for the Cameo). |
| `ESC.R` | HP 7475A: reset handshake. | GCC Expert 24: read settings register. | Both true. No `ESC.` command in the generic profile. |
| GCC USB VID | usb.ids: 0x07D7 "GCC Technologies, Inc." | GCC (Great Computer Corp, Taiwan) is a different company [I]. | Unresolved. Needs `lsusb` of an Expert II. |
| Summa USB VID | DriverMax: 099F:0100-0104. | Not in usb.ids. | [1], needs `lsusb`. |
| Summa host force/offset | No `FP`, `FX`, `OF`, `BP` or `ZO` in six Summa manuals. | Summa says these settings are changed with "Summa Cutter Control". | Unresolved. Needs a DM/PL programmer's reference or a capture of GoSign / WinPlot / Cutter Control. |
| Summa TCP port | not stated | - | Unresolved. Needs a capture or `nmap` of an S Class 2. |
| Mimaki `FS`/`ZO`/`ZF` units | Commands named in the manual. | Units not stated. | Unresolved. Needs the MGL-IIc command reference (Mimaki SDK) or a FineCut capture. |
| Axis direction | GCC: X is feed. Vevor: X is feed. | Summa, Mimaki, Graphtec, Ioline: not stated. | Unresolved per brand. A test job `PU0,0;PD400,0;` settles it. |
| Summa "tangential emulation" | Brief listed it as a command. | Summa uses the term only in marketing. | No command exists in our sources. |
| Summa T600 width | Inkcut: 575 cm. | - | Probably a typo in Inkcut; unresolved. |
| Vevor speed range | Manual: 20-1200 mm/s, force 20-1000 g. | EH-720TS notes: `VS` 20-400, `FS` up to 500. | Different models; EH-720TS notes are a real device and win for that model. |
| Vevor buffer | Manual: 1-4 MB. | EH-720TS: 16 MB. | Different models; unresolved for each. |
| USB-parallel with cutters | Inkcut and a makerspace guide describe the route. cammcut drives a Roland CX-24 through a PL2305 (write only). | No other success or failure report found; nothing for CH341 printer mode. | [1] works for PL2305 + Roland. Gap for other adapters and brands; needs a tester. |
| Roland force command | The brief guessed `FS` or `!FS`. Inkcut's camm-gl1 sends plain `FS`. | Roland manuals: `!FS` (PNC-1850, CM, GX-640), none on PNC-900/950; host value ignored by default. Two Roland captures send no force at all. | Vendor manuals win: `!FS`, and only when the menu allows it. |
| Roland vendor ID | The brief suggested 0x0B49. | usb.ids: 0x0B49 is ASCII Corp; Roland DG is 0x0B75 (also oemdrivers). | 0x0B75. |
| Roland PNC-950 origin | London Hackspace: origin at the lower right of the drawing. | PNC-950 manual and Roland figures: front left of the sheet. | Roland wins; the wiki likely used rotated software [I]. |
| Roland mode 1 on GX-24 and later | CM and PNC-1850 have a COMMAND MODE menu. | GX-24 guide has none; every capture uses mode 2. | Use mode 2 only. Whether mode 1 still works is unresolved and does not matter. |
| Roland +Y vs FlatCraft y | Roland +Y points away from the operator (feed direction, ROTATE 0). | FlatCraft y points "down" in the feed direction. | Unresolved sign. A pen test (`PU0,0;PD0,400;`) settles it. |
| STIKA language and swap | Inkcut: HP-GL with `swap_xy`. Hackaday comment: SV-8 takes HP-GL on `/dev/lp0`. | STIKA manual: language not stated. | Unresolved. A capture of the STIKA driver output settles it. |
| GX-24 host `VS`/`!FS` | GX-640, CM, PNC-1850 have a menu (default ignore). | GX-24 guide has no such menu. | Unresolved. A test on a GX-24 settles it. |
| Units on Jinka | Vendor contour job: 40 per mm (JI-T2). LHS-JK: Inkscape at 1002 dpi worked on a JK721. The tester's 250 mm line cut 250 mm at 40 per mm (I53-SM). | PlotCalc scales JK-721PE and JK-1351PE by 0.9843 (= 1000 per inch) (PC); spec tables say 0.0254 mm/step (LHS-M). | 40 per mm for the XL Pro line, now backed by a real cut [1] I53-SM. Older PE boards may be 1000 per inch, or PlotCalc corrects a mechanical error; the panel "X, Y scale" may explain both. A 250 mm test line settles it per machine. |
| Jinka job end `PG` | The tester's SignMaster job ends `PG;` and cut (I53-SM). AKK firmware and HP-GL use `PG;`. | The vendor's sample jobs end `!PG;` (JI-T3, JI-T2). | FlatCraft follows the job that cut on a real Jinka: `PU0,0;PG;` plus one CR LF (controller ruling 2026-12-18). Whether the firmware also takes `!PG;`, and whether it needs a page end at all, stays a tester question (section 9). The older advice in `jinka.md` ("send exactly `!PG;`") is replaced by this ruling. |
| Write size on 0483:5750 boards | MCM: up to 64 B per bulk write (KH-870). TRF: 16 B with 10 ms pauses (SK-720T). | LHS-JK: one long line crashes a CH340 JK721; a CR after each command fixes it. The Jinka vendor PLTs and the tester's job have no line breaks between commands. | Per preset. FlatCraft 0.3.0 writes 64 B with no pause by default and 16 B with 10 ms for the SK-720T (`../driving-hpgl.md`). The Jinka form has no line breaks, as in the job that cut. A tester settles the rest (section 9). |
| CDC init per board | MCM: a KH-870 (CH554_CDC) does not run a job without `SET_LINE_CODING` and DTR/RTS. | TRF: an SK-720T cuts with raw bulk writes and no CDC requests. Windows drives the Jinka PRO with plain `usbprint.sys` (I53), which sends no CDC requests. | Different boards. CDC init is per model. FlatCraft 0.3.0 sends none; CDC boards wait for 0.4.0. |
| Clean-room status of Inkcut facts | The research brief allowed reading Inkcut source for facts. | The old `AGENTS.md` said "Never open ... Inkcut ... source". | Resolved: Jordi ruled on 2026-12-14 that research may read other projects' source for facts (`AGENTS.md` line 17). `IC` facts keep their source key and confidence mark. |

## 9. Open questions for testers

For each, what a tester needs to do:

1. **Scale.** Cut a 250 mm line at 40 per mm on each brand and measure it. Settles 1016 vs 1021
   vs 1000.
2. **Axis direction and origin.** Send `IN;PU0,0;PD400,0;PU;` and note which axis moved and where
   0,0 is.
3. **USB identification.** `lsusb -v` (or System Information on macOS) for every cutter, plus the
   1284 device ID string for printer-class ones.
4. **USCutter MK2 newline.** Send a long job with and without `LF` after each command over the
   printer-class port.
5. **Chinese `VS`/`FS`.** Send `VS100;FS80;` and other values, and watch the panel and the cut.
   Settles units and whether `FS` needs `VS`.
6. **Summa.** Capture a GoSign or WinPlot job (USB or serial). Settles force and offset commands
   and the TCP port.
7. **Mimaki.** Capture a FineCut job with PRIORITY = HOST. Settles `FS`/`ZO`/`ZF` units.
8. **GCC.** `lsusb` of an Expert II; capture GreatCut output. Settles VID and `TO`/`AB`.
9. **Parallel.** One cutter with a PL2305 or CH341 USB-parallel adapter on Linux and macOS.
10. **KNK Zing Orbit Wi-Fi.** Find the TCP port of the serial bridge.
11. **Pazzles, eCraft, eclips.** Capture the vendor app's USB traffic. Settles whether any of them
    is HP-GL.
12. **Roland.** `lsusb -v` of a GX-24, GS-24, GS2-24 and STIKA (PIDs, class). Send `VS10;!FS80;`
    to a GX-24 and GS-24 and watch whether speed and force change. Capture the STIKA driver's
    output (print to file) for its command set and axis swap. Find the GS2-24 Ethernet port.
13. **Jinka PRO, USB mode.** In SETUP, which mode is set (Virtual COM or Printer)? Switch to Virtual
    COM and run `lsusb` / System Information: is it 0483:5740 and does a serial port appear?
14. **Jinka PRO, raw printer write.** In Printer mode, send a FlatCraft Jinka page job and the
    vendor-style job `IN;PA;PU0,0;PD0,0;PD800,0;PD800,800;PD0,800;PD0,0;PU0,0;!PG;` raw (Linux
    `cat job.plt > /dev/usb/lp0`, macOS libusb bulk OUT, Windows copy to the printer port). Does it cut without any
    CDC request? Does the panel show anything?
15. **Jinka PRO, scale.** Cut a 250 mm line along each axis and read the panel's "X, Y scale".
    Partly answered: one line cut 250 mm at 40 per mm (I53-SM); which axis it ran on is not known.
16. **Jinka PRO, axes and origin.** `IN;PU0,0;PD400,0;PU0,0;PG;` plus CR LF: does the head move
    across (carriage) or the vinyl move (feed)? Partly answered: the head moves left from the
    origin, the origin is at the front right (I53-SM). Which FlatCraft axis maps to X and Y is open.
17. **Jinka PRO, speed and force.** Send `VS100;` (and, only in a test, `FS80;`) before the cut.
    Does the panel or the cut change, or are panel values always used? Are `VS` units mm/s or cm/s?
    Partly answered: the 1351 (2019) takes them only from its panel, the 720 (2025) from the
    software (I53-SM); the commands SignMaster sends for that are not known.
18. **Jinka PRO, job end.** Does a job run with `!PG;` instead of `PG;`, and with no `PG` at all?
19. **Jinka PRO, size and line breaks.** Send a large one-line job (100 KB) and the same with LF
    after each command. Any crash, lost data or stall? Is there a maximum write size?
20. **Jinka PRO, replies.** Does a bulk IN read or `OI;` / `OS;` give anything back?
21. **Jinka PRO, capture.** Print to file (or capture with USBPcap) from KX-Cut / CutTool / Anycut:
    the real init, speed and force commands and end bytes.
22. **SK-720T.** Does a job without the `PU;PU0,0;PU;` prelude cut?

## 10. Recommended implementation order [I]

One HP-GL emitter with a small core and per-brand profiles covers almost every row above.

1. **Core emitter.** `IN;`, `SP1;`, `PU;`/`PD;`, `PA x,y;` with absolute integer coordinates only,
   never negative, 40 units per mm times a per-machine calibration factor, rounded from absolute
   values. Optional `VS`. Host-side blade offset and overcut (as for the Cameo). Job end
   `PU0,0;` plus padding. No `FS`, no offset command, no `ESC.` and no `PR` in the core.
2. **Transports.** Write-only USB printer class (usblp, IOKit or libusb on class 07; covers
   USCutter MK2, Vevor, Skycut, Roland GX-640/GS-24, USB-parallel adapters) and USB serial
   (CH340/CH341, PL2303, FTDI) with baud choice, XON/XOFF or RTS/CTS, DTR and RTS asserted on open,
   chunked writes with pacing by estimated cut time.
3. **Chinese MH class profiles** (USCutter MH, Refine, Vevor, Redsail, Skycut, Creation, LaserPoint):
   options for `LF` after each command, split `PU;` + `PA`, `FS` in grams after `VS` in mm/s,
   `SP2` second head, end padding.
4. **Roland CAMM-GL III mode 2 profile:** `IW` window, `VS` in cm/s, `!FS` in grams behind an
   option (most machines ignore it by default), no offset command, `OI` for detection on serial.
5. **DM/PL mode** (Refine RH360, Creation, Ioline, Summa, Houston): `;:` ... `@`, `ECN`
   (0.025 mm) so the core scale stays 40 per mm.
6. **KNK Zing wrapper:** `ZG;` before and `@` after, 57600 baud.
7. **Professional profiles once a tester exists:** Graphtec HP-GL mode (`FS` levels, `FC`),
   Mimaki MGL-IIc (`ZO`, `FS` units unknown), GCC (`TO`, `FS` grams), Summa (no host force),
   Ioline.
8. **Not planned here:** KNK Force (network upload, see other-craft-cutters.md), Cricut (out, see
   cricut.md), Pazzles, eCraft, eclips (file export, see other-craft-cutters.md; a capture first).

## 11. Sources

All sources are listed in the source key table in section 0, with URLs. Code references give
file:line at the commits named there. Inkcut issues used: #118, #161, #168, #193, #197, #266, #334, #367, #405, #425, #431, #456,
#448, #449, at https://github.com/inkcut/inkcut/issues/NNN. Pages that refused to load and gave
only search snippets: Kwartzlab wiki (MH flow), CodeWeavers forum (Pazzles FTDI), Teesside
Hackspace wiki (Foison C48), manuals.online (Secabo C60 V and CIII), Craft Edge eclips2 setup page,
SignCut baud rate article.
