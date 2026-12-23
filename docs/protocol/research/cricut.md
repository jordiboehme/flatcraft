# Cricut machines: support research

Research note, 2026-12-14. Status: research only, nothing checked on our own hardware. This is
not a FlatCraft spec and not legal advice. It lists every Cricut cutting machine, how it connects,
whether a third-party app can drive it, and what FlatCraft does for it.

### Scope of this note

FlatCraft has a standing decision (Crystalline
`projects/flatcraft/flatcraft-support-research---cricut-and-other-cutters`): FlatCraft does not
circumvent Cricut encryption and does not use keys taken from Cricut software. Every Cricut cutter
since the first one encrypts its motion commands, so FlatCraft supports Cricut machines through the
"Cricut Design Space" SVG File Output only.

Because of that decision this note does not document the encrypted command protocols, their
handshakes or their key handling. It records only what matters for the compatibility list: which
machines exist, how they connect, that their motion commands are encrypted, which open projects
exist, and the legal background. Several open projects ship Cricut key material; this note never
quotes it.

The Silhouette clean-room rule in `AGENTS.md` was kept. Inkcut issue #426 was read as an issue
page only.

### Confidence marks

- `[M]`: several independent sources agree.
- `[1]`: one source only.
- `[I]`: our inference, not stated by a source.
- "snippet only": the page was not reachable (403 or 404), only a search summary.

### Source keys

Code and doc citations are `repo@commit path`. Commits are the HEAD read on 2026-12-14.

| Key | Source | Licence |
|---|---|---|
| OC | OpenCutter, https://github.com/jpechart/opencutter @c82dc0a (`README.md`, `docs/PROTOCOL.md`, `NOTICE.md`) | MIT. Ships key material. |
| PSC | plotter-studio-cricut, https://github.com/plotter-dev/plotter-studio-cricut @d19b8ac (`README.md`, `NOTICE.md`, `library/profiles/cricut.explore-air-2.json`) | MIT. Ships key material. |
| FK | FreeKnife, https://github.com/OddPig/FreeKnife @3dd2bc6 (2021, `README.md`, `OPENLETTER.md`, `src/main/UnofficialCricutDevice/index.js`) | GPL per its open letter, no licence file |
| SB | slicebug, https://github.com/XtremeCoder007/slicebug @b9e1ad8 (2023, `README.md`) | none stated |
| DPK | cricut-maker-interoperability, https://github.com/Dpkssss/cricut-maker-interoperability @19f9a9e (`METHODOLOGY.md`) | CC BY 4.0, no keys |
| LBC | libcutter, https://github.com/vangdfang/libcutter @d7711ed (`README.md`, `include/device_c.hpp`, `lib/device_c.cpp`) | LGPL-2.1, keys not shipped |
| LIC | licut, https://github.com/Geremia/licut @a90f4d7 (`README`, `licut_probe.cpp`, `licut_io.cpp`) | not stated |
| PRY | prycut, https://github.com/andersekbom/prycut @f342c19 (`cdevice.py`) | none |
| CRT | cricut-re-toolkit, https://github.com/christianmeurer/cricut-re-toolkit @fa09550 (`README.md`, `cricut_re/protocol_docs.py`) | MIT. Most of its entries are marked speculative by the tool itself; weak source. |
| CCG | CutcutGo, https://github.com/virtualabs/cutcutgo @c4d2c5d (`README.md`, `docs/source/setup.rst`, `docs/source/teardown.rst`) | MIT |
| LEH | Damien Cauquil, "Cutting ties of a vinyl cutter", leHACK 2023, https://tagazok.virtualabs.fr/lehack23_Cutting_ties_of_a_vinyl_cutter.final.pdf | - |
| CRY | crycut, https://github.com/vavkamil/crycut @ce3e017 (`docs/PROTOCOL.md`, `docs/BLUETOOTH.md`) | Unlicense |
| FRC | Freecut, https://github.com/Arlet/Freecut @c636141 (2010, `README`) | custom |
| SIT | Stick-It-To-Cricut, https://github.com/EdaDyckATpmDOTme/Stick-It-To-Cricut @5ca5a7b | AGPL-3.0. README: the serial driver sends placeholder commands only. |
| LOC | Locust, https://github.com/hlord2000/Locust @c6009d8 | CERN-OHL-P. Replacement Joy control board. |
| I426 | Inkcut issue #426, https://github.com/inkcut/inkcut/issues/426 | - |
| HAD | Hackaday, 2026-08-21, https://hackaday.com/2026/08/21/spoofed-serial-number-unlocks-cricut-machine/ | - |
| HADP | Hackaday.io "Cricut Hacking", https://hackaday.io/project/187535-cricut-hacking (via PREV) | - |
| TRX | Driver Fusion database, Provo Craft pages "Cricut Explore", "Cricut Explore Air", "Cricut Explore One", "Cricut System", https://treexy.com/products/driver-fusion/database/ports-com-lpt-serial/provo-craft/ | - |
| DMX | drivermax listing "Cricut Explore One, USB VID 20D3 PID 0020", https://www.drivermax.com/Cricut-Explore-One-Provo-Craft-Novelty-Inc_USB-VID-20D3-PID-0020-1_3_0_0-2014-12-30-50618-driver.htm (search result only) | - |
| LHW | linux-hardware.org, https://linux-hardware.org/?view=search&vendorid=20d3, device pages `usb:20d3-0007`, `usb:20d3-0015` | - |
| WP | Wikipedia "Cricut", https://en.wikipedia.org/wiki/Cricut (its model table is flattened, some cells may be shifted) | - |
| TOU | Cricut Terms of Use v3.0.0, effective 2025-09-16, https://cricut.com/en-us/legal (fetched 2026-12-14) | - |
| IFX | iFixit News, 2021-03-18, https://www.ifixit.com/News/49494/cricut-messed-with-crafters-got-cut-but-the-fight-is-not-over | - |
| ARS | Ars Technica, 2021-03-16, https://arstechnica.com/tech-policy/2021/03/cricut-retroactively-adds-subscription-fee-to-millions-of-devices/ | - |
| CPL | Provo Craft v. Craft Edge complaint, N.D. Cal. 5:11-cv-00297, http://www.tabberone.com/Trademarks/HallOfShame/CraftSites/Cricut/lawsuits/11cv0297_20110124_Complaint.pdf (read via WP) | - |
| NAL | Nally Studios, https://nallystudios.com/blog/2011/03/11/make-the-cut-settles-cricut-software-lawsuit-with-provo-craft (snippet only) | - |
| USC | 17 U.S.C. 1201, https://www.law.cornell.edu/uscode/text/17/1201 | - |
| EXP | FlatCraft export research 2026-11-30, Crystalline `projects/flatcraft/flatcraft-research---export-formats-for-plotters-flatcraft-cannot-drive` | - |
| EU | FlatCraft EU and German law note, Crystalline `projects/flatcraft/flatcraft-legal-research---eu-and-german-reverse-engineering-law`, full text `.superpowers/research/eu-de-reverse-engineering-law.md` | - |
| PREV | FlatCraft research note 2026-11-24, `.superpowers/research/cricut-and-other-cutters.md` | - |

## 1. Models

Status values (shared with the FlatCraft compatibility list):

- supported: FlatCraft handles it today. For Cricut: the "Cricut Design Space" SVG File Output
  machine. FlatCraft writes the SVG, the person uploads it to Design Space and cuts there.
- planned: direct drive documented well enough, only an implementation away.
- possible: protocol partly known, a capture or a tester is needed.
- file export: no direct drive, FlatCraft hands a file to the vendor's app.
- out: not doable, legally risky or not a cutter.

No Cricut cutter is "planned" or "possible" for direct drive: all of them need key material from
Cricut, which FlatCraft does not use (see Scope).

### 1.1 Legacy machines (cartridge era)

Their PC software was Cricut DesignStudio and Cricut Craft Room. Craft Room closed on 2018-07-15
[M] (WP, PREV). Design Space does not support these machines [M] (WP, PREV). So there is no
vendor app left to hand a file to.

| Manufacturer | Model (code) | Years | Transport | Protocol | Cutting area | Status | Reason |
|---|---|---|---|---|---|---|---|
| Provo Craft (Cricut) | Cricut Personal (CRV001) | 2005/2006 | FTDI USB-serial bridge [M] (PRY, LIC) | Encrypted motion commands, keys needed [M] (LBC, LIC, PRY) | 6 x 12 in [M] (LBC, WP) | out | Needs Cricut keys; no vendor software left to export to. |
| Provo Craft | Cricut Create | about 2008 | same | same [1] (LBC lists it) | 6 x 12 in [I] | out | Same. |
| Provo Craft | Cricut Expression (CREX001) | 2006 | same | same [M] (LBC, LIC) | 12 x 24 in mat [1] (WP) | out | Same. |
| Provo Craft | Cricut Expression 2 (CREX002), also "Anniversary Edition" | 2011, support dropped 2018 [1] (WP) | USB [I] | Unknown, no open driver | 12 x 24 in [I] | out | No open driver, no vendor software left. |
| Provo Craft | Cricut Cake, Cake Mini | about 2009 | same as Personal | same; LIC was tested on a Cake [1] (LIC README) | 6 x 12 in [I] | out | Same as Personal. |
| Provo Craft | Cricut Imagine (cutter with inkjet) | 2010 | USB | Unknown. A gadget-serial device under VID `0x20d3` PID `0x0007` exists [1] (LHW); that it is the Imagine is a guess [I]. | 12 x 12 in [I] | out | No open driver. |
| Provo Craft | Cricut Mini (CMNI001) | 2012 | USB only, no keypad | Encrypted, keys needed [1] (LBC knows its model id) | 8.5 x 12 in [M] (LBC, WP) | out | Only worked with Craft Room, which is gone [1] (WP). |
| Provo Craft | Cricut Gypsy | 2010 | USB | Handheld design device | - | out | Not a cutter. |
| Provo Craft | Cricut Cuttlebug | 2007 | none | Manual die cutter | - | out | Not a plotter. |

Some owners replace the controller or firmware of legacy machines (Freecut for the Personal
[1] FRC; TeensyCNC and miniGcodeSender for the Mini, seen in a GitHub search only). FlatCraft
does not promote that, and such machines are then G-code devices, not Cricut machines.

### 1.2 Explore and Maker families

USB vendor ID `0x20d3` (Provo Craft and Novelty) [M] (OC, PSC, FK, TRX, LHW). Over USB they show
up as CDC ACM serial ports [M] (OC, LHW class `02-02-01` for the Maker, DPK). Design Space supports
all of them.

| Manufacturer | Model (code) | Years | Transport | Protocol | Cutting area | Status | Reason |
|---|---|---|---|---|---|---|---|
| Cricut | Explore (CXPL001) | 2014 | USB, PID `0x0011` [1] (TRX), see sect. 6 row C4 | Encrypted [I] (same family as Explore Air 2) | 11.5 x 23.5 in [I] | supported | Design Space SVG. Direct drive needs Cricut keys. |
| Cricut | Explore One (CXPL101) | 2015 | USB, PID `0x0020` [M] (TRX, DMX) | Encrypted [I] | as Explore [I] | supported | Same. One tool holder. |
| Cricut | Explore Air (CXPL201) | 2014/2015 | USB PID `0x0013` [1] (TRX); classic Bluetooth bridge (RN42) [1] (HADP) | Encrypted [I] | as Explore [I] | supported | Same. |
| Cricut | Explore Air 2 (CXPL202), with colour editions | 2016 | USB PID `0x0022` [M] (FK, LHW); classic Bluetooth serial [1] (OC) | Encrypted, per-machine-type key from Cricut software [M] (OC, PSC, FK) | 11.5 x 23.5 in [M] (WP, PSC profile 292 x 597 mm) | supported | Same. Open drivers exist (OC, PSC, FK) but all depend on that key. |
| Cricut | Explore 3 (CXPL203) | 2021 | USB, Bluetooth | Unknown; OC says it would need its own key material [1] | 11.7 in x 12 ft with Smart Materials [1] (WP) | supported | Design Space SVG. No open driver. |
| Cricut | Explore 4 | 2025 | USB, Bluetooth [I] | Unknown | as Explore 3 [1] (WP) | supported | Same. |
| Cricut | Explore 5 | 2026 | USB, Bluetooth [I] | Unknown | - | supported | Same. |
| Cricut | Maker (CXPL301), "Champagne" and other colours | 2017 | USB PID `0x0015` [1] (LHW); Bluetooth through a Microchip RN4678 dual-mode module [M] (CCG, CRT) | Encrypted, bootstrap keys plus a session key [1] (DPK); "Maker uses a 2-byte length header" unlike the Explore [M] (OC, FK option) | 11.5 x 23.5 in [I] | supported | Design Space SVG. Driving one Maker v1 on stock firmware was shown (DPK) but needs Cricut keys. |
| Cricut | Maker 3 (CXPL303) | 2021 | USB, Bluetooth | Unknown. PCB SCM-84-100-X7 with a PIC32MK1024MCF100 [1] (CCG) | 11.7 in x 12 ft [I] | supported | Design Space SVG. No open driver. |
| Cricut | Maker 4 | 2025 | USB, Bluetooth [I] | Unknown | - | supported | Same. |
| Cricut | Maker 5 | 2026 | USB-C on desktop, Bluetooth LE [1], snippet only (PREV) | Unknown | 11.5 x 23.75 in on the 12 x 24 mat [1] (WP) | supported | Same. |

The Windows driver package "Cricut System" lists PIDs `0x0011`, `0x0013`, `0x0015`, `0x0017`,
`0x0020`, `0x0022`, `0x0024`, `0x0026`, `0x0028` and `0x0030` [1] (TRX). Owners of `0x0017` and
`0x0024` to `0x0030` are unknown; likely Maker 3, Explore 3, Venture, Maker 4 and Explore 4 [I].
FlatCraft could use the PIDs only to recognise a plugged-in Cricut and point the person to the SVG
export. Machine names come from the Cricut setup flow; DPK reports internal device classes
("Athena" for the Maker, "Helium2" and "Zorro" for Explore models) [1].

Replacement firmware: CutcutGo turns a Maker v1 (PCB ATH-84-112-X3, PIC32MX470F512L) into a GRBL
G-code machine; other Maker PCBs and the Maker 3 are "not yet" [1] (CCG `setup.rst`). Flashing
erases the stock firmware and needs a PIC programmer. FlatCraft does not promote it. A flashed
Maker is a G-code device, not a Cricut machine.

### 1.3 Joy family and Venture

| Manufacturer | Model (code) | Years | Transport | Protocol | Cutting area | Status | Reason |
|---|---|---|---|---|---|---|---|
| Cricut | Joy (JCTR101) | 2020 | Bluetooth only [M] (PREV: help.cricut.com snippet plus retailers) | Unknown. No public GATT map found; CRT lists the Joy but documents nothing [1]. | 4.5 in x 4 ft [1] (WP) | supported | Design Space SVG. No open driver. LOC is a board replacement, not a protocol. |
| Cricut | Joy Xtra | 2023 | Bluetooth only; a USB cable is in the box, use unclear [1] (PREV) | Unknown | 8.5 in x 4 ft [1] (WP) | supported | Same. |
| Cricut | Joy 2 | 2026 | Bluetooth [I] | Unknown | 4.5 in x 4 ft [1] (WP) | supported | Same. |
| Cricut | Venture | 2023 | USB and Bluetooth [1], snippet only (PREV) | Unknown | 24 in x 75 ft [1] (WP) | supported | Same. |

### 1.4 Other Cricut products

| Manufacturer | Model | Years | Transport | Protocol | Status | Reason |
|---|---|---|---|---|---|---|
| Cricut | StickerPix (CSTP401), sticker printer with cutter | 2025/2026 [I] | Classic Bluetooth serial [1] (CRY) | Encrypted application layer; cut contours are sent as a "PLT" text file inside a print-and-cut job [1] (CRY) | out | It prints and cuts stickers on its own media; a job needs the printed image. Not a cutter FlatCraft can feed, and the encrypted layer falls under the same decision. |
| Cricut | Mug Press, EasyPress, Hat Press | 2021 on | USB HID `20d3:0202` for the Mug Press [1] (PREV) | - | out | Heat presses, not cutters. |

## 2. Transport, framing, authentication

Only what the compatibility list needs. The encrypted protocols are not documented here (see
Scope).

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Legacy USB | FTDI USB-serial bridge at a non-standard 200000 baud; LIC matches `20d3:0011` for its Cake | [M] baud and FTDI, [1] PID | LBC `include/device_c.hpp`, LIC `licut_probe.cpp`, PRY `cdevice.py` |
| Legacy encryption | Motion and cut commands are encrypted with per-operation keys; status and version queries are not | [M] | LBC, LIC, PRY |
| Explore and Maker USB | CDC ACM serial port, VID `0x20d3` | [M] | OC, PSC, FK, LHW, DPK |
| Explore and Maker Bluetooth | Serial over Bluetooth carrying the same byte stream as USB | [M] | OC (Explore Air 2), DPK (Maker), CCG and CRT (RN4678 module) |
| Explore and Maker encryption | Status, lights and buttons are plain; motion commands run in an encrypted session that needs a static key per machine type taken from Cricut's software | [M] | OC `NOTICE.md`, PSC `NOTICE.md`, FK `OPENLETTER.md`, DPK `METHODOLOGY.md` |
| Cloud | The encryption is local; no per-cut cloud token is in the command stream. Design Space checks an account entitlement before it cuts. | [1] | DPK |
| Locked machines | A machine Design Space shows as "locked" or "deactivated" still moves when driven directly | [M] | DPK, HAD (serial number substitution in a USB relay) |
| Joy | Bluetooth LE only, protocol unknown | [M] for BLE only | PREV, WP |
| Physical interlock | Motion needs a loaded mat and a press of the Go button on the machine | [M] | OC, PSC, DPK |

What this means for FlatCraft:

- No Cricut cutter can be driven without Cricut key material [M]. FlatCraft does not use it, so
  direct drive is out for every model.
- The legal-safe route is the existing Design Space SVG File Output (status "supported").
- A generic G-code profile, if FlatCraft ever adds one for other machines, would also reach
  owners who flashed CutcutGo. FlatCraft should not advertise that [I].

## 3. File format FlatCraft uses: SVG for Design Space

FlatCraft does not speak a Cricut wire protocol. The hand-off is an SVG that Design Space uploads.
Facts from EXP (2026-11-30):

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Upload formats | SVG accepted; DXF listed by Cricut but disputed | [1] each | EXP (help.cricut.com snippet, vectosolve) |
| Units | Give `width` and `height` in mm with a matching `viewBox` (1 unit = 1 mm) so the size survives upload | [I] | EXP |
| Stroke-only paths | May be dropped or treated oddly; FlatCraft's Cricut flavour fills closed shapes | [1] | EXP; FlatCraft test `crates/flatcraft-engine/tests/all/export.rs` `cricut_flavour_fills_closed_shapes_only` |
| Placement | Design Space repositions and re-crops designs on the mat; exact placement is lost | [M] | OC README "Why", PREV |
| Axes | SVG y down, origin top-left, same as FlatCraft mat coordinates | [M] | SVG spec, FlatCraft |

## 4. Typical job

With FlatCraft today:

1. The person prepares the design in FlatCraft and sends it to the "Cricut Design Space" File
   Output machine, which writes an SVG.
2. In Design Space they upload the SVG, place it on the mat, pick the material, and press Go on
   the machine.

Direct drive by open projects (for context only): the projects open the serial port, read status
in plain text, then need the vendor key to start an encrypted session before any motion; the
person loads the mat and presses Go on the machine [M] (OC, PSC, FK, DPK).

## 5. Quirks and legal notes

### 5.1 Quirks

- Design Space needs a Cricut account; setup needs the internet; an offline mode exists on
  desktop and iOS for saved projects [1], snippet only (PREV).
- A machine is bound to the account that set it up; a second-hand owner sets it up again [1] (ARS).
- In March 2021 Cricut announced a limit of 20 uploads a month without a subscription and dropped
  it after protests [M] (WP, ARS, IFX). The SVG route depends on uploads staying free.
- Design Space has no Linux version [M] (PREV, I426).

### 5.2 Legal notes (facts, not advice)

| Fact | Conf. | Source |
|---|---|---|
| April 2010: Provo Craft sued the publisher of Make The Cut. March 2011 settlement: no Cricut-compatible software, Cricut-related code destroyed. Court: E.D. Wisconsin. | [M] for suit and settlement (WP, IFX), [1] snippet only for terms and court (NAL) | WP, IFX, NAL |
| January 2011: Provo Craft sued Craft Edge (Sure Cuts A Lot), N.D. Cal. 5:11-cv-00297, filed 2011-01-20. The complaint says Provo Craft "uses various techniques to encrypt and obscure the USB communications", that Craft Edge disassembled DesignStudio against its EULA, and that "works with Cricut" claims infringe its trademark. Settled; SCAL dropped Cricut support. | [M] | WP, CPL |
| No court ruled on whether this reverse engineering was lawful; both cases settled. | [M] | WP, IFX |
| iFixit reports the suits relied on DMCA 1201 (anti-circumvention). | [1] | IFX |
| 17 U.S.C. 1201(f) allows circumvention for interoperability of an independently created program under narrow conditions; 1201(a)(2) and (b) ban trafficking in circumvention tools, which is the risk of shipping keys. | [1] | USC |
| Cricut Terms of Use v3.0.0 (2025-09-16): users may not "reverse engineer, decompile, disassemble, or attempt to extract the source code of any portion of the Platform" and may not "attempt to disable, bypass, modify, defeat, or otherwise circumvent any digital rights management system embedded in or used by the Platform". | [1] | TOU |
| Open projects split on keys: OC and PSC ship key material and say in their NOTICE that this "carries legal exposure"; DPK and LBC publish no keys; the 2026 Maker unlock author withholds code over legal concerns (reader comments, unverified). | [M] | OC, PSC, DPK, LBC, HAD |
| The leHACK 2023 talk lists "DMCA strike" and "Cricut can update the protocol at any time" as reasons to replace the firmware instead. | [1] | LEH |
| EU and German law: see EU. Not repeated here. | - | EU |
| Trademark: name Cricut only as a plain, factual export label ("for Cricut Design Space"), never in product names. | [I] from the CPL trademark claims | CPL |

## 6. Contradictions and gaps

| # | Fact | Source A says | Source B says | Resolution |
|---|---|---|---|---|
| C1 | Legacy baud rate | LBC, LIC, PRY: 200000, set in code that drove real machines | CRT: 198347 | 200000 wins: three working drivers against one speculative table. |
| C2 | Legacy stop bits | PRY: 1 stop bit | LBC: 2 stop bits | Unresolved. Both report working machines. Irrelevant for FlatCraft (legacy is out). |
| C3 | Legacy key layout | LBC: 3 keys (move, line, curve) | LIC: 8 keys by sub-command | Unresolved; likely the same keys seen through different command sets [I]. Not needed. |
| C4 | PID `0x0011` | LIC: a Cricut Cake on an FTDI bridge | TRX: Cricut Explore | Unresolved. Both may be true if Provo Craft reused the PID across generations [I]. A descriptor dump of an Explore (2014) would settle it. |
| C5 | Explore Air 2 Bluetooth type | OC: classic Bluetooth serial | CRT: lists modern models as "BLE" | OC wins for the Explore Air 2: working driver plus an RN42 classic module in the teardown (HADP). CRT is speculative. |
| C6 | Maker Bluetooth type | CCG: RN4678 dual-mode (classic and LE) | DPK: a "Bluetooth serial bridge" | Not a real conflict: the RN4678 offers both. Which mode Design Space uses is unknown. |
| C7 | Lock location | Design Space shows locked machines as unusable | DPK, HAD: the lock is account-side, the machine still runs | DPK and HAD win: two independent real-device reports. |
| C8 | Explore 3, Maker 3 and later protocols | OC: likely same framing, other keys | CCG: Maker 3 hardware is different | Unresolved. No source looked at the wire of these models. Irrelevant for FlatCraft (direct drive out). |
| C9 | Joy GATT services | CRT: "to be discovered" placeholders | no other source | Gap. No public data. |
| C10 | Joy Xtra USB cable | box contents list a cable | Cricut help: Bluetooth only | Unresolved; a tester could check whether the port enumerates. |
| C11 | Design Space DXF upload | Cricut help snippet: supported | vectosolve: not reliable | Unresolved; FlatCraft exports SVG only (EXP). |
| C12 | PIDs `0x0017`, `0x0024` to `0x0030` | TRX lists them | no model mapping anywhere | Gap. A `lsusb` from owners of Maker 3, Explore 3, Venture would settle it. |

## 7. Open questions and what a tester needs

1. Design Space upload of FlatCraft's SVG: does it keep the size in mm, does it drop stroke-only
   paths, how are holes handled? Tester: any Cricut plus Design Space, one test file with a 100 mm
   square, a ring and an open line.
2. USB PIDs of Maker 3, Explore 3, Venture, Maker 4, Explore 4, Maker 5 and whether the Joy Xtra
   USB port enumerates. Tester: `lsusb -v` or System Information (macOS) with the machine on USB.
   Only for a friendly "use the Design Space export" hint.
3. Is the free upload in Design Space still unlimited? Re-check the help pages in a browser before
   each release that talks about Cricut.

## 8. Sources

See the source table at the top. Additional pages read:

- Cricut legal page (TOU): https://cricut.com/en-us/legal
- CutcutGo docs: https://virtualabs.github.io/cutcutgo/
- linux-hardware.org device pages: https://linux-hardware.org/?id=usb:20d3-0007 , https://linux-hardware.org/?id=usb:20d3-0015
- Driver Fusion: https://treexy.com/products/driver-fusion/database/ports-com-lpt-serial/provo-craft/cricut-system/
