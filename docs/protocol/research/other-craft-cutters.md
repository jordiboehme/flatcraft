# Other craft cutters: protocol research

Research note, 2026-12-14. Status: research only, nothing checked on our own hardware. Not a
FlatCraft spec and not legal advice.

Covers craft cutters that are not Cricut (`cricut.md`), not Brother (`brother-scanncut.md`) and not
plain Silhouette/Graphtec or HP-GL sign cutters (covered by the GPGL and HP-GL research notes).
Two of them have a real protocol of their own worth a section: LOKLiK (Grbl G-code) and KNK Force
(network job upload). The rest are rows in the models table.

### Where the facts come from

Vendor pages, manuals, retailer listings, Sure Cuts A Lot (SCAL) and Easy Cut Studio support
lists, Inkcut issue pages and forum threads, and one teardown blog. Most facts in this note were
collected by a research subagent on 2026-12-14 and were not all re-opened by the author of this
note; each keeps the source the subagent gave. No source code of inkscape-silhouette, Inkcut,
robocut, py_silhouette, bCNC or potrace was opened.

The KNK "ZG" facts below also come from Inkscape's own core extension `plotter.py` (GPL,
gitlab.com/inkscape/extensions, read for facts only). Jordi ruled on 2026-12-14 that research may
read other projects' source for facts, never code (`AGENTS.md` line 17), so this is a normal
source. The same facts also have two other sources (Inkcut issue #266 and an inkcut.org thread).

One home per model: KNK Zing family, Black Cat and BossKut are HP-GL machines and live in
`hpgl.md` section 1.9 / 1.8. Graphtec Craft ROBO and Xyron Wishblade live in `silhouette-gpgl.md`
section 1.1. This file keeps the machines whose protocol is not HP-GL or GP-GL, or is unknown.

### Confidence marks

- `[M]`: several independent sources agree.
- `[1]`: one source only.
- `[I]`: our inference, not stated by a source.

### Source keys

| Key | Source |
|---|---|
| SCAL | Sure Cuts A Lot cutter list, https://surecutsalot.com/software/software_scal.php ; SCAL Bridge FAQ, https://mail.surecutsalot.com/support/faq/faq_surecutsalotbridge.php |
| ECS | Easy Cut Studio supported cutters, https://www.easycutstudio.com/supported-vinyl-cutters.html ; FESPA news on Siser and LOKLiK support, https://europe.fespa.com/exhibitor-news/easy-cut-studio-now-works-siser-juliet-siser-romeo-loklik-vinyl-cutters ; Print21 EasyCut Pro update, https://www.print21.com.au/sign-and-display/major-compatibility-update-released-for-easycut-pro |
| SIS | Siser listings: https://www.brildor.com/en/siser-juliet-vinyl-cutter , https://www.jpplus.com/siser-romeo-24-vinyl-cutter |
| I415 | Inkcut issue #415 (Siser Romeo), https://github.com/inkcut/inkcut/issues/415 |
| RSJ | Reddit r/SiserJuliet, https://www.reddit.com/r/SiserJuliet/comments/1ld4nbg/ (search snippet only) |
| USBIDS | http://www.linux-usb.org/usb.ids (Graphtec `0b4d` block) |
| KZF | KNK Zing FAQ, https://iloveknk.com/knk-info/zing-faqs/ ; Zing settings PDF on iloveknk.com ; Zing Air manual on manualslib |
| I266 | Inkcut issue #266 (KNK Zing), https://github.com/inkcut/inkcut/issues/266 |
| IKT | inkcut.org forum "KNK Zing compatibility", https://inkcut.org/t/knk-zing-compatibility/40/ |
| DEM | DeeEmm blog, 2020-08-12, https://deeemm.com/general/2020/08/12/using-inkcut-to-control-a-klicknkut-zing-air-vinyl-cutter.html |
| IPL | Inkscape extensions `plotter.py` (master, lines 135-141) and older `plotter.inx`, https://gitlab.com/inkscape/extensions |
| KMX | KNK Maxx Air FAQ, https://iloveknk.com/knk-info/maxx-air-faqs/ |
| KFF | KNK Force FAQ, https://iloveknk.com/knk-info/force-faqs/ |
| JMK | jmuraca/knkforce README, https://github.com/jmuraca/knkforce |
| KF | knkforce code, commit `4440b63`, https://github.com/jmuraca/knkforce (`cutter.py`, `PLT.py`; facts only, moved here from `hpgl.md`) |
| PGK | Plottergeeks C3 installation guide, https://plottergeeks.com/pages/c3-installation-guide |
| KFS | KNK Force with SCAL5 manual, https://www.iloveknk.com/0um/Force-with-SCAL5/KNKForce-with-SCAL5-UM.pdf (search snippet only) |
| KOR | Original KNK with MTC manual on iloveknk.com, p. 221 (search snippet only) |
| JAN | Janome Artistic Edge, https://janome.com/artistic-edge-digital-cutter |
| ECF | Craftwell eCraft reviews and threads: favecrafts.com, joyslife.com, splitcoaststampers.com |
| SZX | Sizzix eclips: https://craftedge.com/support/faq/faq_ecal.php ; https://www.sewingpartsonline.com/eclips2-electronic-shape-cutting-machine-with-bluetooth-starter-kit.aspx ; manualslib Sizzix eclips2 |
| PZV | Pazzles Inspiration Vue review, https://cuttercrafter.com/pazzles-inspiration-vue-review/ (2018) |
| LKS | Craft Edge LOKLiK setup tutorial, https://www.craftedge.com/tutorials/cutter_setup/loklik/index.php |
| LKT | LOKLiK iCraft teardown blog, June 2026, https://jmscnc.com/uncategorized/1_loklik_source_request-zip/ |
| TEN | Teneth Mini140Plus page, https://www.teneth.com/products-detail-3569298 |
| VEV | Vevor SMART1 manual, https://www.manualslib.com/manual/3457850/Vevor-Smart1.html |
| XTL | xTool M1: https://forum.lightburnsoftware.com/t/support-for-xtool-m1/71053 , https://support.xtool.com/article/571 |
| MTC | Make The Cut cutter lists (cececreates.blogspot.com 2011, brothersoft MTC 4.2.0 listing) |
| GRBL | Grbl_ESP32, https://github.com/bdring/Grbl_Esp32 (README: "fully backward compatible with Grbl") |
| PREV | FlatCraft research note 2026-11-24, `.superpowers/research/cricut-and-other-cutters.md` |

## 1. Models

Status values (shared with the FlatCraft compatibility list): supported, planned, possible, file
export, out (definitions in `cricut.md` section 1). "file export" here means: FlatCraft's SVG goes
into the vendor's app or into SCAL, which drives the machine.

| Manufacturer | Model | Years | Transport | Protocol | Cutting area / force / speed | Status | Reason |
|---|---|---|---|---|---|---|---|
| Siser | Juliet (12 in) | about 2019 on, sold in 2026 [I] | USB, Wi-Fi, USB stick [M] (SIS, I415) | Unknown. SCAL 6 and Easy Cut Studio drive it directly [M] (SCAL, ECS) | 12 in; 800 gf, 600 mm/s [M] (SIS) | possible | Third-party software already drives it, so the protocol is not locked to Siser's app; a USB capture of SCAL is needed. |
| Siser | Romeo (24 in) | same | same | same | 24 in; 800 gf, 600 mm/s [M] (SIS), max speed 700 mm/s [1] (I415) | possible | Same. |
| Siser | Leonardo Design Studio (software) | - | - | Imports SVG, no DXF [1] (PREV) | - | file export | Fallback until the protocol is known. |
| AccuGraphic (KNK) | Force, Force Ultimate | about 2016 | Wi-Fi dongle or Ethernet only, no USB to a PC [M] (KFF, JMK, PGK) | Job upload to a web server on the built-in Raspberry Pi (section 3.2) | 15 to 16 in (24 in per KF), 1016 steps per inch, controlled Z [1] (KFF) | possible | Network upload partly known; SCAL drives it over TCP/IP [1] (KFS); needs a capture. |
| AccuGraphic (KNK) | Force 2, XL | - | - | Not found | - | file export | SCAL or Easy Cut Studio drive them [1] (ECS, SCAL); protocol unknown. |
| Janome | Artistic Edge 12, Artistic Edge 15 | about 2015 [I] | USB; Edge 15 wireless [1] | Not found | 12 or 15 in | file export | Artistic SimpleCut or SCAL import SVG [M] (JAN, SCAL, ECS). |
| Craftwell | eCraft | about 2012 [I] (2013-2015 per `hpgl.md`) | USB, SD card [M] (ECF); vendor-specific USB driver [1] (SCAL setup page, via `hpgl.md`) | Not found | no mat needed | file export | SCAL still lists it [M] (SCAL); protocol unknown; a USB capture of SCAL or eCraftshop is needed for direct drive. |
| Docrafts | xCut digital cutter, "xCut Xpress" | - | - | No source found; a rebrand of the eCraft is not confirmed | - | out | No information. |
| Sizzix (Ellison) | eclips (EC-C1200), eclips2 (EC-C1400) | about 2010 and 2014, discontinued [M] (SZX) | USB 2.0 ("Vendor-Specific Device"), eclips2 also Bluetooth [1] (SZX) | Proprietary, eCAL only; SCAL excludes it [M] (SZX) | 2 mm material [1] | file export | eCAL imports SVG [I]; no direct drive. |
| Sizzix | Big Shot, Make Street | - | - | Manual die cutter; Make Street: nothing found | - | out | Not a plotter or no information. |
| Pazzles | Inspiration, Inspiration Pro, Inspiration Vue | Vue 2016 [I]; line 2008-2015, discontinued (`hpgl.md`) | USB 2 only [1] (PZV); reported FTDI 0403:6001 used through D2XX, not a COM port [1] (snippet, via `hpgl.md`) | Not found; not likely HP-GL; Inkcut's table says "Works: No" | 12 in (24 in long mat), up to 1000 g on a 1 to 50 scale, 5 speeds [1] (PZV) | file export | InVue or SCAL [M] (PZV, SCAL). |
| LOKLiK | iCraft | about 2023 [I] | USB (CH340 serial), Bluetooth, Wi-Fi [1] (LKT, LKS) | Grbl_ESP32 G-code [1] (LKT), section 3.1 | - | possible | Open G-code dialect if the teardown holds; a tester must confirm on stock firmware. |
| LOKLiK | Crafter (CM1), Crafter 2 | about 2022 [I] | USB, Bluetooth [1] (LKS) | Unknown; LKT's firmware folder is named for the Crafter 2 [1] | - | possible | Same family as the iCraft [I]; SCAL drives it over USB [1] (LKS). |
| Teneth | Mini140Plus and film cutters | - | Bluetooth (phone app "PhoneCut"), Wi-Fi [1] (TEN) | "DM-PL/HP-GL" instruction set [1] (TEN) | - | possible | HP-GL family over Bluetooth serial [I]; needs a tester. |
| Vevor | SMART1, SMART3 (Inkcut has a "Smart 1" preset) | about 2024 [I] | U-disk, USB, BLE 4.2 [1] (VEV); Inkcut's preset says parallel port, which does not fit this hardware [I] | Unknown; desktop app from get.exact-cut.com [1]; Inkcut's preset says HP-GL, 30.48 cm [1] (IC manifest.enaml:270-277, via `hpgl.md`) | 305 mm, 10 to 500 gf, 10 to 300 mm/s [1] (VEV) | file export | Vendor app or Easy Cut Studio [M] (ECS, VEV); protocol unknown. |
| xTool | M1, M1 Ultra (laser plus blade) | 2022 on | USB, Wi-Fi | Closed protocol; machine does not report position [M] (XTL) | - | out | Blade only through xTool software. |
| Others | Sunmade, Hotpo, Ikonic | - | - | Nothing found | - | out | No information. |

Moved out of this table (one home per model):

- to `hpgl.md` 1.9: KNK Klic-N-Kut original, Zing, Zing Air, Zing Orbit, Maxx, Maxx Air, Groove,
  Groove-E, and BossKut Gazelle;
- to `hpgl.md` 1.8: Black Cat Cougar and Lynx, Teneth roll vinyl cutters (HP-GL, SignMaster [1]),
  Vevor roll vinyl cutters, Silver Bullet (HP-GL [I], listed by an HP-GL/DM-PL tool);
- to `silhouette-gpgl.md` 1.1: Graphtec Craft ROBO CC100, CC200, CC300, CC330 and Xyron Wishblade;
- to `graphtec-gpgl.md` 1: Craft ROBO Pro.

## 2. Transport, framing, authentication

| Machine | Facts | Conf. | Source |
|---|---|---|---|
| KNK Zing / Zing Air | FTDI USB-serial, 57600 baud; plain text, no authentication | [M] | I266, IKT, DEM |
| KNK Force | No PC USB link. A Raspberry Pi inside runs the stock "C3" (Cutter Command Center) program with a local web server; the motor board hangs on the Pi's serial port `/dev/ttyAMA0`. The stock program is described as "written in Ruby and encrypted". | [M] network and C3, [1] internals | KFF, JMK, PGK |
| LOKLiK iCraft | CH340 USB-serial; ESP32 running Grbl_ESP32 1.3a ("Using machine:LOKLiK_iCraft"); no flash encryption | [1] | LKT |
| Siser Juliet / Romeo | USB and Wi-Fi; no USB vendor ID found in usb.ids or linux-hardware.org | [1] each | USBIDS, subagent search |
| Teneth Mini140Plus | Bluetooth from a phone app | [1] | TEN |

## 3. Command sets

### 3.1 LOKLiK iCraft: Grbl G-code [1]

If the teardown (LKT) holds, the iCraft speaks standard Grbl over serial. Grbl_ESP32 is "fully
backward compatible with Grbl and can use all gcode senders" [1] (GRBL). What FlatCraft would need
[I]:

- Units: G21 (mm), absolute G90. Axes and origin unknown (open question 2).
- Tool down and up: unknown (a Z move, a servo `M3 S..`, or a custom M-code). Must come from a
  capture of LOKLiK's IdeaStudio or SCAL traffic.
- Force and speed: feed rate `F` for speed; force unknown.
- Flow control: Grbl's "ok" per line (character counting is also common).
- LKS says LOKLiK's IdeaStudio "may be blocking the connection", so it must be closed first [1].

### 3.2 KNK Force: network job upload [1]

- The PC sends a job to C3 on the machine over the network; C3 drives the motor board with a
  "custom PLT instruction format" [1] (JMK). SCAL does this over TCP/IP [1] (KFS).
- Resolution 1016 steps per inch (0.025 mm), which is the HP-GL plotter unit [1] (KFF); so the
  job may be HP-GL-like [I].
- Upload format, port and any login: unknown. A capture of SCAL sending to a Force settles it.
- knkforce (code, read for facts only) shows the motor board behind the Pi speaking a DM/PL-like
  set (`U`, `D`, `ST0`, `LED`), cut depth `dp` 1-670, two tools, about 1000 units per inch, 24 in
  [1] (KF `cutter.py:17,29-56`, `PLT.py:67-75`). It reaches the board only by replacing the Pi
  firmware, which FlatCraft would not do.

### 3.3 KNK Zing: HP-GL variant [M]

The Zing models table row is in `hpgl.md` 1.9. For the HP-GL note: init with `ZG;` instead of `IN;`, then standard HP-GL; end with
`;SP0;PU0,0;@` [M] (I266, IKT, IPL). Laser on and off `SLN;` and `SLF;` on laser-equipped units
[1] (DEM). Origin bottom right; x/y swap and mirror were needed [1] (IKT).

## 4. Typical job

- KNK Zing: open the FTDI port at 57600, send `ZG;`, HP-GL moves, the end sequence above.
- LOKLiK iCraft (to confirm): open the CH340 port at Grbl's usual 115200 [I], `G21 G90`, moves with
  the unknown tool up/down command, wait for `ok` per line.
- Everything with status "file export": FlatCraft writes SVG; the person opens it in the vendor's
  app or SCAL.

## 5. Quirks and legal notes

- KNK Force's stock software is encrypted [1] (JMK); FlatCraft would only speak to its network
  interface, never modify it [I].
- No lawsuits against third-party software for any of these brands were found. SCAL and Easy Cut
  Studio openly support Siser, KNK, LOKLiK, Pazzles and Vevor.
- LOKLiK firmware: the teardown blog title mentions a "source request", which suggests LOKLiK was
  asked for its GPL Grbl source [I]. Not checked.

## 6. Contradictions and gaps

| # | Fact | Source A | Source B | Resolution |
|---|---|---|---|---|
| C1 | Siser maker and protocol | Retailers file Juliet/Romeo under Graphtec | No source says Graphtec makes them or that they speak GP-GL; I415 reporter could not find the protocol | Unresolved. A `lsusb` line (is the VID `0x0b4d`?) and a capture of SCAL settle it. |
| C2 | Zing cutting width | KZF: 14 in (material up to 18 in) | I266/I415-type reports: 450 mm | Both fit: 14 in cut, wider media [I]. |
| C3 | KNK Force protocol | JMK: custom PLT format on the serial motor board; KF code: about 1000 per inch | KFF: 1016 steps per inch | Consistent with an HP-GL-like format [I]; unresolved. |
| C4 | xTool M1 and LightBurn | XTL forum: LightBurn cannot control it (no position report) | M1 Ultra FAQ: "LightBurn compatible" | Different models or laser only [I]; irrelevant (blade out). |
| C5 | LOKLiK iCraft firmware | LKT: Grbl_ESP32 | no second source found (one more search tried) | [1]; a tester sending `$I` on the serial port settles it. |
| C6 | Docrafts xCut | sometimes said to be an eCraft rebrand | no source found | Gap. |
| C7 | Brother CraftCut name | PREV: "CraftCut CC1" | brother.com.au: "CT1" | See `brother-scanncut.md`. |
| C8 | Wishblade origin | commonly said to be a Craft ROBO | Silhouette America lists the Wishblade with the older QuicKutz and Graphtec models (SA-OLD in `silhouette-gpgl.md`) | Likely Graphtec-made; the row now lives in `silhouette-gpgl.md` 1.1. A USB ID still settles the protocol. |

## 7. Open questions and what a tester needs

1. Siser Juliet or Romeo owner: `lsusb -v` (or macOS System Information) and a USB capture of SCAL
   or Leonardo sending a small square. Decides GPGL family vs own protocol.
2. LOKLiK iCraft owner: open the serial port, send `$I` and `$$` (Grbl info and settings, read-only),
   and capture IdeaStudio sending a square to learn tool up/down, axes and force.
3. KNK Force owner: a network capture (Wireshark) of SCAL or C3 sending a job.
4. KNK Zing owner: confirm the `ZG;` dialect with FlatCraft's HP-GL emitter and a pen.

## 8. Sources

See the source table at the top.
