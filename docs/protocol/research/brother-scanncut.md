# Brother ScanNCut and CraftCut: protocol and file format research

Research note, 2026-12-14. Status: research only, nothing checked on our own hardware. This is
not a FlatCraft spec and not legal advice.

### Where the facts come from

From Brother support pages and manuals, retailer pages, and the source and docs of three open FCM
projects (fcmlib, vectorcraft-scanncut, open-fcm), plus our own reading of the sample FCM files in
fcmlib's test folder with a small throwaway script (not kept, no code copied). Source code was read
for facts only. The FCM tables below are written in our own words.

fcmlib is MPL-2.0 like FlatCraft. Whether FlatCraft depends on fcmlib as a crate or writes its
own FCM writer from this note is Jordi's decision (open question 1). The Silhouette clean-room
rule in `AGENTS.md` does not cover FCM, but the same habit applies: no code copied.

### Confidence marks

- `[M]`: several independent sources agree.
- `[1]`: one source only.
- `[I]`: our inference, not stated by a source.
- "snippet only": the page was not reachable (403), only a search summary.

### Source keys

| Key | Source | Licence |
|---|---|---|
| FCL | fcmlib, https://github.com/justjanne/fcmlib @c0f6e5e (2024-02-25), `src/*.rs`, `tests/samples/` (1,084 Brother files, scans, test files) | MPL-2.0 (samples: all rights reserved by their owners) |
| VC | vectorcraft-scanncut, https://github.com/plasticbugs/vectorcraft-scanncut @129ffa9, `FCM-FORMAT.md` | MIT. Own parser run over fcmlib's 1,127 samples; its writer's test sheet "cuts correctly on a ScanNCut" |
| OF | open-fcm, https://github.com/markuryy/open-fcm @e80a974, `docs/format.md` | MIT. TypeScript parser and writer |
| KBC | fcm_decoder, https://github.com/kak-bo-che/fcm_decoder @97645ab (2015, Ruby) | none stated. Only listed, not read in depth |
| OWN | Our reading of fcmlib's sample files, 2026-12-14 (header fields and point ranges of `tests/samples/test/square.fcm`, `rotated.fcm`, `scan/U0000*.fcm`) | - |
| CWC | Brother CanvasWorkspace "How to transfer the FCM file", https://support.canvasworkspace.brother.com/en/connection | - |
| CWN | Brother "Important Notice of CanvasWorkspace", https://support.canvasworkspace.brother.com/cwsinfo/top/en.html (fetched 2026-12-14) | - |
| CWA | Brother "About CanvasWorkspace and ScanNCut Link", https://support.canvasworkspace.brother.com/cwsinfo/topic1/en.html | - |
| CWD | CanvasWorkspace PC download, https://support.canvasworkspace.brother.com/cwsinfo/download_cws/en.html | - |
| DXM | ScanNCut DX manual pages on USB and internet transfer (manualslib SDX325 p. 95 and ScanNCut DX p. 9; 403 for us, snippet only), and Brother DX Print to Cut manual https://download.brother.com/welcome/doch101941/CADXPRNTCUT1_snc3om01en.pdf | - |
| BRO | Brother product pages and retailer listings: https://www.brother-usa.com/p/cutting-machines/CM650W , https://brother.ca/en/p/SDX125E , https://www.brother.ca/en/c/artspira-machines , https://www.brother-usa.com/p/SDX325 , Best Buy SDX85C listing | - |
| W11 | Brother Windows 11 compatibility page, https://support.brother.com/g/s/hf/os/windows11/windows_snc_en.html?app=0 | - |
| ART | Artspira FAQ, https://www.brother-usa.com/home/sewing-embroidery/artspira/artspira-faqs (via PREV) | - |
| SCAL | Sure Cuts A Lot pages (via PREV): https://surecutsalot.com/software/software_scal.php | - |
| USBIDS | linux-usb.org usb.ids (via PREV) | - |
| EXP | FlatCraft export research 2026-11-30, Crystalline `projects/flatcraft/flatcraft-research---export-formats-for-plotters-flatcraft-cannot-drive` | - |
| PREV | FlatCraft research note 2026-11-24, `.superpowers/research/cricut-and-other-cutters.md` | - |

## 1. Models

Status values (shared with the FlatCraft compatibility list):

- supported: FlatCraft handles it today. For ScanNCut: the "Brother ScanNCut" SVG File Output
  machine; the person opens the SVG in CanvasWorkspace (or, on models that read SVG, loads it from
  a USB stick).
- planned: direct drive documented well enough, only an implementation away.
- possible: protocol partly known, a capture or a tester is needed.
- file export: no direct drive, FlatCraft hands a file to the vendor's app.
- out: not doable, legally risky or not a cutter.

No ScanNCut has a known live-control protocol [M] (CWC, DXM, PREV: every documented path moves a
whole FCM file). So "planned" is not possible for direct drive. What is realistic is a better file:
FlatCraft writing FCM itself (section 3), which the machine reads from a USB stick without any
Brother software. That is an improvement of the "supported" status, not a new status.

USB vendor ID of Brother: `0x04f9` [1] (USBIDS). No ScanNCut product ID was found in any source.

### 1.1 ScanNCut CM series (first generation, 2013 on)

Model numbers differ by region; the list below is what sources named. Cutting area for all
ScanNCut models on the 12 x 12 in mat is 296.67 x 298.80 mm, and 296.67 x 603.60 mm on the
12 x 24 in mat, as written by CanvasWorkspace into every FCM [M] (VC, OWN).

| Manufacturer | Model | Region | Years | Transport | Protocol / format | Status | Reason |
|---|---|---|---|---|---|---|---|
| Brother | ScanNCut CM350 | US | 2014 [I] | USB stick; USB cable [I] | FCM file | supported | SVG via CanvasWorkspace today; FCM on USB stick later. |
| Brother | ScanNCut CM550DX | US | 2014 [I] | USB stick | FCM file | supported | Same. |
| Brother | ScanNCut CM650W, CM650WX | US | 2015 [I], CM650WX discontinued [1] (BRO) | USB stick, wireless LAN [1] (BRO) | FCM file | supported | Same. |
| Brother | ScanNCut CM100DX, CM300, CM600, CM700, CM750, CM840, CM900, CM110 | EU, UK, AU, Asia [I] | 2013 to 2018 [I] | USB stick; wireless on some (CM700 has a Brother FAQ on wireless transfer [1], snippet only) | FCM file | supported | Same. Exact list per region unverified. |

### 1.2 ScanNCut DX / SDX series (second generation, 2019 on)

| Manufacturer | Model | Region | Years | Transport | Protocol / format | Status | Reason |
|---|---|---|---|---|---|---|---|
| Brother | ScanNCut SDX125, SDX125E, SDX125TPE | US, CA | 2019 on [I] | USB stick, wireless LAN [M] (BRO), USB cable to Windows PC [M] (DXM, CWC) | FCM; reads SVG directly from a USB stick on some models [1] (BRO) | supported | SVG export works; FCM on USB stick later. |
| Brother | ScanNCut SDX225, SDX325, SDX330D (Disney) | US | 2019 on [I] | same, wireless [M] (BRO) | FCM, SVG | supported | Same. |
| Brother | ScanNCut SDX85, SDX85C | US | 2021 [I] | USB stick, wireless (no activation card needed) [1] (BRO) | FCM, SVG [1] (BRO) | supported | Same. |
| Brother | ScanNCut SDX1000, SDX1200, SDX2200D, SDX2250D, SDX900 | EU, UK, AU, MENA [I] | 2019 on [I] | USB stick, wireless | FCM; SDX1200 and SDX2250D read SVG directly [1] (brochures, snippet only) | supported | Same. |
| Brother | "ScanNCut DX Innov-is Edition" | AU/NZ [I] | - | same | FCM, SVG, PES/PHX appliqué data [1] (retailer, snippet only) | supported | Same. |
| Brother | SDX, CM and "DC" series in the Windows 11 USB chart | all | - | USB cable | FCM | supported | W11 names an SDX, a CM and a DC series [1]; which models are "DC" is unknown. |

### 1.3 CraftCut and other Brother cutters

| Manufacturer | Model | Years | Transport | Protocol | Status | Reason |
|---|---|---|---|---|---|---|
| Brother | CraftCut CC1 (US name per PREV); "CT1" on brother.com.au, https://www.brother.com.au/en/scanncuts/all-scanncuts/ct1 | 2023 [I] | Bluetooth LE GATT, Artspira app only [M] (PREV: Brother spec page, ART) | Unknown, no open project found | out | No known protocol and no desktop app to hand a file to; whether Artspira imports SVG is unknown (open question 4). |

## 2. Transport, framing, authentication

There is no live control. Every documented path moves a complete FCM file that the person then
cuts from the machine's touch screen.

| Path | Facts | Conf. | Source |
|---|---|---|---|
| USB flash drive | CanvasWorkspace saves an FCM to a stick; the machine opens it. Scans made on the machine are saved as FCM too (`content_id` 1009xxxxx). | [M] | CWC, VC, OWN |
| Wireless LAN | The machine joins the home network and is registered to the person's account. CanvasWorkspace sends the FCM "over the internet"; the machine fetches it. One data item at a time; a new transfer replaces the old one. | [M] that it goes through the account; [1] details | CWC, DXM (snippet only) |
| USB cable | Windows only, DX models only, from CanvasWorkspace PC: "Transfer FCM File to ScanNCut DX via USB Cable". The machine must show its home screen. Cable not included. | [M] | DXM, CWC, brochures (snippet only) |
| What the PC sees on the cable | Unknown: mass storage, vendor class or printer class. | gap | - |
| Accounts | CanvasWorkspace PC needs an account; since the end of the web version it shares the Artspira account (Google or Apple sign-in for new users). | [M] | CWN, CWD |
| CanvasWorkspace Web | Discontinued. Only the PC app (Windows 11, macOS 15 and 26) remains. | [M] | CWN, CWA, CWD |
| Encryption | None in FCM files. Pieces carry a "licence design" flag and "prohibition of edit/tool" flags, but no encryption. | [M] | FCL `src/piece_restrictions.rs`, VC |

Consequence: FlatCraft's practical routes are (a) SVG for CanvasWorkspace (today) and (b) an FCM
file written straight to a USB stick (no account, no app). Wireless and cable transfer go through
Brother's software and are not reachable without reverse engineering a cloud service; not
recommended [I].

## 3. FCM file format

Written from FCL source, VC's notes and OF's docs; [M] where at least two agree. All integers are
little-endian. "u32" is a 4-byte unsigned integer, "i32" signed.

### 3.1 Units and axes

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Length unit | 0.01 mm (100 units per mm, 2540 per inch) | [M] | VC, OF `docs/format.md` "Units", OWN (a test square spans 10,000 units; mat width 29,667) |
| Axes | x to the right, y down, origin top-left of the cut area | [1] VC; consistent with OWN [I] | VC |
| Point | two i32: x then y (8 bytes) | [M] | FCL `src/point.rs`, VC, OF |
| Piece placement | Points inside a piece are relative to the piece's centre; a 6-float affine transform (a b c d e f, f32) places it on the mat: mat x = a x + c y + e, mat y = b x + d y + f | [M] | FCL `src/piece.rs`, VC, OF example |

FlatCraft mapping [I]: FCM unit = round(mm x 100), y down like FlatCraft mat coordinates, origin at
the cut area's top-left. Round absolute points, never sum rounded deltas (the same rule as GPGL).

### 3.2 File layout

A file is three blocks back to back: header, cut data, piece table [M] (FCL `src/fcm_file.rs`, VC).

Header:

| Field | Size | Meaning | Conf. | Source |
|---|---|---|---|---|
| variant | 4 ASCII | `#FCM` (one known sample is `#VCM`, same layout) | [M] | FCL `src/file_variant.rs`, VC, OWN |
| version | 4 ASCII | `0100` | [M] | VC, OWN |
| content id | u32 | 400000001 (web), 400000002 (desktop app), 1009xxxxx on files scanned on the machine | [M] | VC, OWN |
| header length | u32 | bytes of the variable part that follows | [M] | FCL `src/file_header.rs`, VC |
| short name | 8 bytes | ASCII, NUL padded | [M] | FCL, VC |
| long name, author, copyright | each: u8 count then UTF-16LE units | Brother's apps write a single space | [M] | FCL `src/util.rs`, VC |
| thumbnail block size | 2 x u8 | usually 3 and 3 | [1] | VC |
| thumbnail | u32 length then bytes | 1-bit Windows BMP of the whole mat, about 88 x 88 or 92 x 100 px | [1] | VC |
| generator | 4 ASCII tag + u32 version, or two u32 | `1WEB`, `1APP`, `1PLG` (Illustrator plug-in); scans use a device id and version | [M] | FCL `src/generator.rs`, VC |
| print-to-cut flag | optional u32 | present only in print-and-cut files | [M] | FCL, VC |

Cut data:

| Field | Size | Meaning | Conf. | Source |
|---|---|---|---|---|
| file type | u32 | `0x10` cut, `0x38` print and cut | [M] | FCL `src/file_type.rs`, VC, OWN |
| mat id | u32 | 0 = 12 x 12 in, 1 = 12 x 24 in | [1] | VC |
| cut width, cut height | 2 x u32 | CanvasWorkspace writes 29667 x 29880 (12 x 12) or 29667 x 60360 (12 x 24) | [M] | VC, OWN |
| seam allowance | u32 | 700 in older web files, 2000 in current ones | [M] | VC, OWN |
| alignment data | only for print and cut | u32 "needed", u32 count, then registration mark points | [M] | FCL `src/alignment_data.rs`, VC |

Piece table:

| Field | Meaning | Conf. | Source |
|---|---|---|---|
| u32 n, then n x u32 offsets | byte offset of each piece inside the piece data | [M] | FCL `src/piece_table.rs`, VC |
| u32 total | total length of the piece data | [M] | FCL, VC |
| u32 n again, then n x u16 ids | piece ids, always 0, 1, 2, ... | [M] | FCL, VC |
| piece data | the pieces back to back, no padding | [M] | FCL, VC |

A piece is one object the machine selects and moves as a unit (a letter, a compound path). Its
paths are the subpaths [1] (VC).

Piece:

| Field | Meaning | Conf. | Source |
|---|---|---|---|
| 8 reserved bytes | zero | [M] | FCL `src/piece.rs`, VC |
| width, height (u32) | bounding box of the true curve in units, rounded up | [M] field, [1] rounding | FCL, VC |
| has transform (u32) and 6 x f32 | see 3.1; Brother always writes a transform | [M] | FCL, VC |
| expansion and reduction limit (2 x u32) | 0 | [1] | VC |
| restriction flags (u32) | 0x4 (seam allowance setting prohibited) on normal pieces | [1] | VC; flag names FCL `src/piece_restrictions.rs` |
| label | u32 length 4, then 4 zero bytes, or `01` plus 3 ASCII characters in Brother pattern sets | [M] | FCL, VC |
| u32 path count, then each path as u32 length plus path | | [M] | FCL, VC |

Path:

| Field | Meaning | Conf. | Source |
|---|---|---|---|
| tool (u32 length 4, then u32 flags) | 0x1 open path, 0x2 cut, 0x4 draw, 0x8 seam allowance, 0x10 rhinestone, 0x20 fill, 0x40 auto align, 0x1000 draw only, 0x2000 emboss, 0x4000 foil, 0x8000 perforating | [M] | FCL `src/path_tool.rs`, VC, OF |
| u32 run count, u32 rhinestone count, u32 rhinestone diameter | see contradictions C3 for the diameter word | [M] | FCL `src/path.rs`, VC |
| start point | only when run count is above 0 | [M] | FCL `src/path_shape.rs`, VC |
| runs | each: u32 kind (0 lines, 1 cubic Beziers), u32 count, then end points (lines) or control 1, control 2, end (Beziers) | [M] | FCL `src/outline.rs`, `src/outline_tag.rs`, VC |
| rhinestone points | count x point | [M] | FCL, VC |

Closed paths end exactly on their start point; there is no close command [1] (VC). Adjacent runs
never share a kind in Brother's files [1] (VC, checked over 103,877 runs).

### 3.3 Writer rules FlatCraft would follow [I]

From VC's checklist, which its author tested on a machine:

1. Convert to 0.01 mm, y down, origin at the top-left of the cut area.
2. One piece per top-level shape, one path per subpath.
3. Cubic Beziers can be kept (FCM has them) or flattened to lines at the cut tolerance.
4. Points relative to the piece centre, transform `1 0 0 1 cx cy`.
5. Tool `0x2` (cut) or `0x4` (draw) as the person chose; open paths add `0x1`.
6. Mat id and cut size as CanvasWorkspace writes them for the chosen mat.
7. A thumbnail at mat scale (the machine shows it in its file list) [I].

## 4. Typical job

Today (SVG):

1. FlatCraft writes an SVG through the "Brother ScanNCut" File Output machine.
2. The person opens it in CanvasWorkspace PC (DXF import asks for units, SVG keeps mm [1] EXP),
   then sends it as FCM by stick, wireless or cable. SDX models that read SVG can open the SVG
   from a stick without CanvasWorkspace [1] (BRO).

With an FCM writer:

1. FlatCraft writes `name.fcm` (one mat per file) to a USB stick.
2. On the machine: open the file, place it on the scanned mat if needed, set blade depth and
   pressure on the touch screen, cut. Force and speed are set on the machine, not in the file
   [I] (no such field in FCL or VC).

## 5. Quirks and legal notes

- One file is one mat. Several mats mean several files (CanvasWorkspace exports "partN" files)
  [1] (sample names in FCL).
- Complex SVGs can fail to import in CanvasWorkspace [1] (EXP).
- The wireless route needs a Brother or Artspira account and an internet connection [M] (CWN,
  CWD, DXM).
- Legal: FCM has no encryption or access control; writing it is file-format interoperability.
  Brother publishes no FCM spec and gives no licence for it. Third-party tools already write FCM
  (SCAL exports FCM [1] SCAL; VC, OF, svg2fcm and others on GitHub). No legal action against FCM
  writers was found. Use "ScanNCut" only as a plain factual label [I].

## 6. Contradictions and gaps

| # | Fact | Source A | Source B | Resolution |
|---|---|---|---|---|
| C1 | Cut width written to FCM | VC, OWN: CanvasWorkspace writes 29667 (296.67 mm) | OF example: 30480 (12 in) | VC and OWN win: they read real Brother files; OF's value is an illustration. |
| C2 | Seam allowance value | VC, OWN: 700 in older files | VC: 2000 in current files | Both true, it changed between software versions [M]. Write 2000. |
| C3 | Rhinestone diameter word on non-rhinestone paths | FCL: `0x3F000000` means "none" | VC: `0x3F000000` (f32 0.5) on closed paths, 0 on open paths | VC's rule is more specific and was checked over all samples; follow it. |
| C4 | Restriction flag bit values | FCL defines two names on the same bit 0x20 | VC names only 0x4 in practice | Not a real conflict; only 0x4 and 0x0 occur in Brother files [1] (VC). |
| C5 | Axes and origin | VC: y down, origin top-left | FCL and OF are silent | [1]; consistent with all sample art sitting inside 0..cut width and 0..cut height (VC). A test cut of an asymmetric shape settles it. |
| C6 | Does the machine check `generator` or `content_id`? | VC: unknown, scans use other values so maybe not | - | Unresolved. Test: an FCM with generator `1APP` and a FlatCraft-made body. |
| C7 | Does the machine use `cut_width`/`cut_height`? | VC: unknown; the plug-in writes the artboard size | - | Unresolved; write CanvasWorkspace's values to be safe. |
| C8 | SVG read directly by the machine | brochures: SDX1200, SDX2250D, SDX85 read SVG | Brother FAQ: convert SVG to FCM in CanvasWorkspace | Model-dependent [I]; CM models need FCM. |
| C9 | What the DX shows on its USB cable | no source | - | Gap. A Windows owner with a USB analyser, or `lsusb -v` on Linux with the cable in, settles it. |
| C10 | ScanNCut USB product IDs | no source | - | Gap; same test as C9. |
| C11 | CraftCut protocol | Brother: BLE GATT with Artspira | no open project | Gap. |
| C12 | CraftCut model name | PREV: CraftCut CC1 | brother.com.au: CT1, BLE plus Artspira only, no PC | Likely regional names of one machine [I]; a Brother spec page per region settles it. |

## 7. Open questions and what a tester needs

1. Decision for Jordi: depend on fcmlib (MPL-2.0, `cargo deny` should pass) or write our own FCM
   writer from section 3. fcmlib also reads FCM, which would let FlatCraft import Brother pattern
   files.
2. Tester with any ScanNCut (CM or SDX) and a USB stick: does a FlatCraft FCM open, show the right
   size and orientation (C5), cut a 100 mm square at 100 mm, and does the machine accept
   generator `1APP` (C6)?
3. Tester with a DX on Windows: what the cable enumerates as (C9, C10). Only of interest if
   FlatCraft ever wants to send without a stick.
4. Does the Artspira app import SVG for CraftCut? If yes, CraftCut becomes "file export".

## 8. Sources

See the source table at the top. Additional pages:

- fcmlib README: https://github.com/justjanne/fcmlib
- svg2fcm (MPL-2.0): https://github.com/Guernik/svg2fcm (listed, not read)
- Brother Canada Artspira machine list: https://www.brother.ca/en/c/artspira-machines
