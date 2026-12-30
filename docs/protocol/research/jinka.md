# Jinka cutters (JK, XL, XL Pro / PRO) and other 0483:5750 cutters (research)

Merged into `hpgl.md` sections 1.8, 2.4, 5 and 6 on 2026-12-18; this file keeps the full notes and the tester questions.

Note added at the merge: the tester's answer in #53 (key `I53-SM` in `hpgl.md`) came after these notes. A job with `PG;` (not `!PG;`) cut on a real Jinka, so FlatCraft follows that job (ruling of 2026-12-18). The `!PG;` advice in sections 5 and 6 below is older; `hpgl.md` sections 8 and 9 keep it as a contradiction and a tester question.

Research notes for a later clean-room spec of the Jinka PRO 721 / PRO 1351 (GitHub issue
jordiboehme/flatcraft#53). This adds to `docs/protocol/research/hpgl.md` (sections 1.8, 2, 3, 5, 6,
8, 9) and does not repeat it. Nothing here was checked on a real machine by us. Written 2026-12-18.

## 0. How to read this document

Confidence marks as in `hpgl.md`: `[M]` several independent sources agree, `[1]` one source,
`[I]` our inference, `[C]` our own capture (none yet).

Clean-room note: code of other projects was read for facts only, never copied. Licences of the code
read: AsepKurniawanKoto/Arduino-HPGL-plotter (no licence stated, all rights reserved; read for
facts only), tambaxoso/hpgl_plotter (no licence, only README and a pin header read),
trifactoria/vevor-cutter-linux (AGPL-3.0), mcmartnor/vevor-cutter-macos (GPL-3.0; mostly its
prose `docs/PROTOCOL.md`), tracedraw/tracedraw (Apache-2.0; only an issue thread read).

### Source keys

| Key | Source |
|---|---|
| I53 | FlatCraft issue #53, USBTreeView screenshots of a PRO 1351 and a PRO 721, https://github.com/jordiboehme/flatcraft/issues/53 |
| JKAE | Older Jinka JK manual (AliExpress PDF), as summarised in the brief (not re-read) |
| LHS | London Hackspace wiki, "Equipment/OldVinylCutter" (Jinka JK721, 72 cm), https://wiki.london.hackspace.org.uk/view/Equipment/OldVinylCutter |
| LHS-M | "VinylCutter User Manual - Jinka 721" (scanned English operation manual, 24 pages, OCR by us), https://wiki.london.hackspace.org.uk/w/images/4/42/VinylCutter_User_Manual_-_Jinka_721.pdf (same document on Scribd 421717157 and ManualsLib "Jinka 721") |
| JI-DL | Jinka Indonesia (official distributor) download page, https://www.jinka-indonesia.com/content/link-download , with public Google Drive folders per model line |
| JI-XLP | "buku manual Jinka XL Pro ver.A230909.pdf" (Indonesian), folder "XL PRO 721 / 1351 (Only Cut)" of JI-DL, Drive file 1M1CqjB7MTwjfllN4Nc9kPHN5hpw2nGqL |
| JI-T3 | `test3.plt`, vendor sample job in the same "XL PRO 721 / 1351" folder, Drive file 1nlzZUEHWkrvsg1xdinRq9pu_CyDeuTqP |
| JI-T2 | `test2.plt` + `test2.pdf`, vendor sample job with registration marks in the "XL Pro V 453/493/723/1353" and "PE PRO" folders (identical bytes), Drive files 1ly-iuyBhktqQqmi21zeiNUtZYRbmRGmr and 1ti2Fz9QKhG0hdaFE9HRMPw59oClOyw71 |
| JI-XLP2 | "buku manual Jinka XL Pro 2 ver.A220328.pdf", Drive file 1BdAkxmgw4Mh9k_P-2u-O1AbUnyE1tmNG |
| JI-XLPV | "buku manual Jinka XL Pro V ver F230714.pdf", Drive file 18POtAUdXBcK0GzomjRZHdyb8kqSiua7s |
| JI-PEP | "buku manual Jinka PE Pro ver.A230119.pdf", Drive file 1GVEvSNv4LqpKZTBwjbUkf_3onsfSKOGt |
| JI-XL | "buku manual Jinka XL ver.C220325.pdf" (XL 2022 contour), Drive file 16bZr0N0WbUKaz2j-SIvKqJPEss4DwFXY |
| JI-JK | "buku manual Jinka JK (Indonesia) 201225.pdf", Drive file 1Bps_IetUJgBJRT1klkqcDSkEZPmRarqB |
| JI-VCP | "USB Driver" folder of the XL Pro V line: STMicroelectronics Virtual COM Port driver V1.3.1 (`VCP_V1.3.1_Setup.exe`, `stmcdc.inf`, readme dated 2010-07-23), Drive folder 13EmfiVgPHaSqwcH7YVJyv31GQoa0OhMS |
| PC | PlotCalc device profiles (Corel plug-in), https://plotcalc.com/en/cutters_list.php?vendor=JinKa ; profile XMLs `https://plotcalc.com/files/Devices/id<N>.xml` for JK-721 (1355815295), JK-721XE (1363872511), JK-1351HE (1521634175), JK-721PE (1938531710), JK-1351PE (983434240), GC-1351 CAM (1966713086), PE-1661PRO (286479617) |
| OBI | Monster PixMax PME720 vinyl cutter instructions (OBI), https://bilder.obi.de/7d7abc58-2169-48a7-8cdf-45d7ce4122bb/10324%20-%20Vinyl%20Cutter%20Instructions%20-%20ALL%20LANGUAGES.pdf |
| KX | Hefei Kaxing (Jinka maker) listings on Alibaba / made-in-china: "Plotting instruction: DMPL / HPGL automatic identification", e.g. https://www.alibaba.com/product-detail/Factory-Hot-Sale-vinyl-sticker-card_60637844150.html (search snippets) |
| AKK | AsepKurniawanKoto/Arduino-HPGL-plotter, folder `Jinka/` (replacement firmware for a Jinka-class cutter fed by ArtCut / Corel GoldCut driver), https://github.com/AsepKurniawanKoto/Arduino-HPGL-plotter |
| ABY | Kuan-Yi Li, "割字機驅動筆記" (2021-03-27), a Jinan Kexing 800-PRO cutter, https://blog.abysm.org/2021/03/vinyl-cutter-driver/ |
| MCM | mcmartnor/vevor-cutter-macos, `docs/PROTOCOL.md`, `README.md`, `docs/TROUBLESHOOTING.md`, `plotter_usb_bridge.py` (GPL-3.0), https://github.com/mcmartnor/vevor-cutter-macos ; also Inkcut PR #427/#428 |
| TRF | trifactoria/vevor-cutter-linux, `README.md`, `vevor-cut/src/vevor-cut.c` (AGPL-3.0), https://github.com/trifactoria/vevor-cutter-linux |
| PYU | pyusb issue 547 (Vevor "vevor53" on a Raspberry Pi), https://github.com/pyusb/pyusb/issues/547 |
| IC#409 | Inkcut issue 409 "Connecting inkcut to vevor 720", https://github.com/inkcut/inkcut/issues/409 |
| TDW | TraceDraw issue 4626 (a "Jinka Pro" with "Cut Tool" software does not answer), https://github.com/tracedraw/tracedraw/issues/4626 |

## 1. Model families (Jinka / Hefei Kaxing, "JINKA, GOLDCUT" trademark)

| Line | Years | Host interfaces | USB side | Command set | Memory / CPU | Cut width (721 / 1351) | Speed / force (panel) | Conf. / Source |
|---|---|---|---|---|---|---|---|---|
| JK "_0 type" (JK720, 360-1350) | 2000s-2010s | Parallel + serial | none | DMPL / HPGL | 1 MB, 8-bit CPU | 630 / 1260 mm | 50-800 mm/s, 50-500 g | [1] LHS-M p.13 |
| JK "_1 type" (JK721, 361-1351) | 2010s | Parallel + serial + USB | CH340/CH341 serial bridge 1a86:7523 | DMPL / HPGL | 1-4 MB, 8-bit CPU | 630 / 1260 mm | 50-800 mm/s, 50-500 g | [M] LHS-M p.14,17-20, LHS ("FTDI USB Details" lists 1a86:7523), OBI (CH341SER, "USB-SERIAL CH232") |
| JK-721PE / XE / HE, NXL 721 PRO | 2010s-2021 | Serial + USB (CH341), "U disk" on some | CH341 serial | "DMPL / HPGL automatic identification" | 4 MB | 610-630 mm | 10/50-800 mm/s, 10-500 g | [1] KX, PC, JI-DL (CH341SER driver) |
| XL 2022 (451/721/1351, semi auto contour) | 2022 | USB | virtual COM (CH341 driver supplied); vendor tells: 9600, RTS/CTS | - | 8 MB, "OLD MB" | 600 / 1230 mm | 10-800 mm/s, 10-500 g | [1] JI-XL |
| **XL Pro / PRO 721, 1351 (cut only)** | about 2023- | USB only, USB stick (PLT files) | **0483:5750 printer class** (issue #53); panel switch "Virtual COM / Printer" | HPGL (vendor sample job) | 16 MB, "32-bit ARM5 CPU" | **580 / 1210 mm** (media 720 / 1350) | 10-800 mm/s, 10-500 g | [1] JI-XLP p.15-16, I53, JI-T3 |
| XL Pro 2 (451/721/1351, contour sensor) | 2022- | USB, USB stick | as XL Pro; "Virtual COM (N) ; Printer (Y)" | - | 16 MB, ARM5 | 310 / 580 / 1210 mm | 10-800 mm/s, 10-500 g | [1] JI-XLP2 p.14-16 |
| XL Pro V (453/493/723/1353, auto contour), PE PRO | 2023- | USB, USB stick | as XL Pro; Anycut lists "Jinka USB Print" | HPGL + `TB`/`CT` contour extensions | 32 MB, "32-bit ARM7 CPU" (PE PRO: "Auto Contour Mainboard") | 580 / 1210 mm | 10-800 mm/s, 10-500 g | [1] JI-XLPV, JI-PEP, JI-T2 |

Notes:

- The two machines in #53 are most likely the "XL Pro 721 / 1351" line [I]: they enumerate as USB
  printers, which the old JK/XL lines with CH340 do not, and the distributor names that line "XL PRO
  721 / 1351". Their MCUs differ: the 1351 is an STM32 board (manufacturer "XILI", product "STM32
  USB DEVICE", serial "STM3210", self powered, 4 endpoints incl. EP0 [I], bcdDevice 0x0200); the
  721 is a GigaDevice GD32 board ("GigaDevice", "GD32-USB_Printer", bus powered, 3 endpoints,
  bcdDevice 0x0100). Both bind `usbprint.sys` on Windows. [1] I53
- The PixMax 720 (Monster, sold by OBI) is a Jinka JK721: SignCut setup says manufacturer "JINKA,
  GOLDCUT", model "JINKA JK721" or "JK720". [1] OBI

## 2. Transport

### 2.1 Old JK / XL (serial bridge)

| Fact | Value | Conf. | Source |
|---|---|---|---|
| USB chip | WCH CH340/CH341, 1a86:7523, driver `CH341SER.INF` ("CUTTING PLOTTER", 2007-09-24 2.8.2007.09) shows as "Cutting Plotter (COM3)" | [M] | LHS-M p.17-18, LHS, OBI, JI-JK, JI-XL |
| Serial settings | 9600 baud, 8 data bits, 1 stop bit, no parity check, flow control RTS/CTS only ("In Sequential Control please choose RTS/CTS only") | [M] | LHS-M p.20 (ArtCut dialog), LHS (Inkscape plot settings), JI-XL p.10 and JI-JK (KX-Cut: "Baud rate 9600 untuk JINKA", "Flow control: RTS/CTS"), JKAE |
| Panel default after reset | Baud 9600, speed 350 mm/s, force 100 g, origin at machine default, buffer cleared. "Unless professional technicians, you're not suggested to change the baud setting." | [1] | LHS-M p.12-13 |
| COM number | Vendor asks for COM3 to COM7 (KX-Cut and ArtCut only list those). | [1] | JI-XL p.8, JI-JK |
| Raw write works | `cat file.hpgl > /dev/ttyUSB0` cuts. | [1] | LHS |
| Crash on long lines | HPGL from Inkscape 0.49+ on one line "overflows the buffer ... causing it to crash"; adding a carriage return after each `;` fixes it. | [1] | LHS |
| Parallel port | JK has a Centronics port; old ArtCut output via LPT1 (PlotCalc JK-721XE and GC-1351 CAM default to `LPT1:`). | [M] | LHS-M p.7-8, PC |
| Recut | OFFLINE + SETUP + ORIGIN re-cuts the last job from memory unless the job was bigger than the buffer (RESET LED flashes). | [1] | LHS-M p.13 |

### 2.2 XL Pro / PRO (USB printer class or virtual COM)

| Fact | Value | Conf. | Source |
|---|---|---|---|
| USB identity (printer mode) | 0483:5750, interface class 07 (Windows "USB Printing Support", `GUID_DEVINTERFACE_USBPRINT`), full speed | [1] | I53 |
| Panel switch | SETUP menu entry "Virtual COM (-) ; Printer (*)" (XL Pro, XL Pro V, PE PRO) or "Virtual COM (N) ; Printer (Y)" (XL Pro 2). Change with the up/down (V+/V-) keys. The vendor wants **Printer** for its Corel plug-ins and Anycut. | [1] (four manuals, one distributor) | JI-XLP p.16, JI-XLP2 p.14, JI-XLPV, JI-PEP |
| Driver in printer mode | "No need to install a machine driver" in printer mode (Windows class driver). | [1] | JI-XLP p.16 ("TIDAK PERLU INSTALL DRIVER MESIN") |
| Virtual COM mode | The XL Pro V "USB Driver" folder holds ST's Virtual COM Port driver V1.3.1, whose INF matches `USB\VID_0483&PID_5740` ("STM32 Virtual COM Port"). | [1] | JI-VCP |
| Same pattern on another brand | A Jinan Kexing 800-PRO cutter: USB mode "Virtual COM Port" = 0483:5740, Linux `/dev/ttyACM*`; mode "Printer" = 0483:5750, Linux `/dev/usb/lp*`. Its Windows driver (by Hefei Runjie / SAGA) is built on the Microsoft Plotter Driver (HPGL). | [1] | ABY |
| So: PRO in Virtual COM mode | Probably enumerates as CDC ACM 0483:5740, a normal serial port on all three OSes. | [I] from JI-VCP + ABY | - |
| Vendor host software, printer mode | KX-Cut (Corel plug-in, versions 1.4.1-1.6.2): "Port type: USB", "Port: the connected plotter". CutToolCDR-CUT 9.5 and Starcut 9.7.2 (XL Pro V). Anycut: "Current Cutter: Jinka-ARMS V3", "Port Type: Direct USB Port", "USB Port: Jinka USB Print". | [1] (one distributor) | JI-XLP p.16-22, JI-XLP2 p.16, JI-XLPV, JI-PEP |
| Old XL in Anycut | "Port Type: Direct COM Port", baud 9600. | [1] | JI-XL p.22 |
| Status replies | No source shows a PRO answering anything. | gap | - |
| A third-party tool that failed | TraceDraw user: "I use a Jinka Pro machine with 'Cut Tool' software; when I try to connect via TraceDraw, the machine doesn't respond." TraceDraw's answer assumes a COM port. | [1] | TDW |

## 3. Command set, units, axes

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Vendor sample job, XL PRO 721/1351 | `test3.plt`, 2828 bytes, one line, no CR/LF: `IN;PA;PU0,0;PU129,1913;PD129,1913;PD18,1895;...PD129,18;PU0,0;!PG;`. Commands used: `IN`, `PA`, `PU x,y`, `PD x,y` (one point per `PD`), `!PG`. No `SP`, no `VS`, no `FS`. Coordinates 0..1011 by 0..2254. | [1] | JI-T3 |
| Vendor sample job, contour lines | `test2.plt`, 3509 bytes, one line: `TB25,2887,4310;CT1;IN;PA;PU0,0;PU1564,3403;PD...;PU0,0;!PG;` | [1] | JI-T2 |
| Job end | `PU0,0;` then `!PG;` (with `!`). The `!` prefix is unusual; `PG` alone is HP-GL "page". | [1] (two files from one vendor folder) | JI-T2, JI-T3 |
| Units | 40 per mm. Check: the four corner marks in `test2.pdf` span 107.76 x 72.18 mm (x 145.13-450.60 pt, y 540.81-745.42 pt); `TB25,2887,4310` gives 2887/40 = 72.18 mm and 4310/40 = 107.75 mm. At 1000 per inch it would be 73.3 mm (1.6 % off). The text "test" sits about 20 mm inside the marks and its first `PD` points are at 800,800 (= 20 mm). | [1] (vendor file, our arithmetic) | JI-T2 |
| `TB25,a,b` | Registration-mark job header: a = mark-rectangle size along the page's long side (PDF y, 72.18 mm), b = along the short side (PDF x, 107.76 mm), as placed on the A4 portrait `test2.pdf`, in 40-per-mm units. Only on contour models. | [1] meaning [I] | JI-T2 |
| `CT1` | Sent before `IN` on contour jobs; meaning unknown (HP-GL `CT` is chord tolerance mode; here probably contour on) [I]. | [1] | JI-T2 |
| Axis order | In `test2` the text "test" is horizontal (identity matrix): its 68 mm width runs along the page's short side and is the second coordinate (PD y range 67.75 mm); its 32 mm height runs along the long side and is the first coordinate. So device X follows the page's long side and Y the short side. With an A4 page fed portrait, X is the feed and Y the carriage, like Vevor and GCC. Direction and origin corner stay unknown (the marks are symmetric). | [I] | JI-T2 |
| Speed and force from the host | Not in any vendor file. The panel sets them (V+/V-, F+/F-). Whether the PRO obeys `VS`/`FS` is unknown. | gap | JI-XLP p.12 |
| Panel X/Y scale | SETUP has "X, Y scale" ("you are not advised to change this setting"). So the firmware can scale; a wrong scale on a used machine changes every cut. | [1] | JI-XLP2 p.14 |
| Command set detection | Old JK: choose DMPL or HPGL in the software ("select correct command set in plotter type"). Later boards: "DMPL / HPGL automatic identification". | [1] each | JK Scribd snippet (es.scribd.com/document/425398692), KX |
| ArtCut / GoldCut job shape (old JK) | A replacement firmware built to accept ArtCut and the CorelDRAW "GoldCut" driver starts a job on byte 0x03 and runs it on `PG;`; its sample comment shows `IN;LT;SP1;PU523,923;PD523,5004;...PU0,0;PG;` with line breaks between commands. Weak evidence of what the vendor software sends. | [1] | AKK `Jinka/Jinka.ino` (loop), `Jinka/HPGL.cpp` line 1 |
| Mechanical step | "0.0254 mm/step" (JK spec table; JKAE says "0.0245"). Mechanical, not the command unit (see `hpgl.md` section 3). | [M] | LHS-M p.13-14, JKAE |
| Inkscape settings that worked on a JK721 | HPGL, resolution X and Y 1002 dpi, pen 1, force 0, speed 0, overcut 1.00 mm, tool offset 0.25 mm, precut on, flatness 1.2. | [1] | LHS |
| Vendor knife offset and overcut | 45 degree blade: offset 0.38 mm, overcut 0.5 mm (XL). The JK manual shows 0.38 mm and 0.5 mm too, but only in a screenshot and without an angle. 60 degree blade: offset 0.23 mm, overcut 0.5 mm (XL Pro, XL Pro 2, XL Pro V, PE Pro). No manual names a 45 degree value for the XL Pro line. Set in the host software, so the compensation is host-side. | [1] (one distributor) | JI-XL p.10, JI-JK p.11, JI-XLP p.17, JI-XLP2 p.17, JI-XLPV p.20, JI-PEP p.15 |
| PlotCalc profiles | All Jinka models: HPGL, `IN;` init, "RELATIVE" coordinate setting, memory 4000000, speed list 10 or 50 to 800, force list 10 to 500 (PE-1661PRO 800); knife offset 0, 225 or 250 (micrometres [I]); scale 1 except JK-721PE and JK-1351PE: 0.9843 (= 1000/1016). | [1] | PC |
| Origin | Set on the panel: OFFLINE, move with arrows/F+-/V+-, then ORIGIN. RESET cancels the job and restores defaults. Power-on: carriage goes right, roller turns (auto reset). | [M] (Kaxing English manual + Indonesian distributor manual + London Hackspace) | LHS-M p.9-12, LHS, JI-XLP p.12-14 |

Typical PRO job built from the vendor file [I] (20 mm square at the origin):

```
IN;PA;PU0,0;PU0,0;PD0,0;PD800,0;PD800,800;PD0,800;PD0,0;PU0,0;!PG;
```

## 4. Other cutters on 0483:5750 (not Jinka-specific)

| Fact | Value | Conf. | Source |
|---|---|---|---|
| Shared VID:PID | SignCut's `usb-devices.xml` lists 0483:5750 for ANHUIANYU, Arthur, Art Creation, Cutter Pros, GoldCut, HELITIN, **JinKa**, SAGA, Secabo, Seron, US Cutter, VEVOR. | [1] (MCM quoting SignCut data) | MCM `docs/PROTOCOL.md`, `README.md` |
| Vevor KH-870 (D-type board) descriptors | Product "CH554_CDC" (WCH CH554 MCU with ST's VID); one interface class 07/01/02; EP 0x81 interrupt IN 8 B, 0x02 bulk OUT 64 B, 0x82 bulk IN 64 B. | [1] | MCM |
| "vevor53" descriptors | Manufacturer "vevor", product "vevor53", serial "2017225", bcdDevice 0x0200, EP0 8 B, same three endpoints, self powered. | [1] | PYU |
| KH-870: printer class is a costume | Printer `GET_PORT_STATUS` and `SOFT_RESET` stall, `GET_DEVICE_ID` returns 1 junk byte. CDC `SET_LINE_CODING` (0x21/0x20, 9600 8N1) and `SET_CONTROL_LINE_STATE` (0x21/0x22, DTR+RTS) are accepted; without them the data is ACKed but not executed. SignCut's spooler config: 9600 8N1, DTR=1, RTS=1, CTS=1 over raw libusb. | [1] | MCM |
| KH-870 idle crash | Device drops off or stops taking writes after idle (suspend); re-assert DTR/RTS every 15 s; recover with a USB port reset and a 2 s wait. | [1] | MCM |
| KH-870 flow control | Full buffer NAKs bulk OUT; host sees a timeout. Never blindly resend a partly accepted write (shapes get cut twice). Writes of at most 64 bytes; abort only after 90 s with no progress. | [1] | MCM |
| KH-870 language | DMPL, 0.025 mm/step (vendor data; `anhuianyu.xml` variant says 0.0254), init `;:H A L0 ECN U`, `U x,y ` / `D x,y `, end `@`, first coordinate = media feed, `V` speed ignored, `;:H` makes the current head position the origin. HPGL mode at 40/mm cuts but wedged mid-job. A-type boards (KH-870A, KI-...A) are plain HPGL at 38400. | [1] | MCM |
| Vevor SK-720T | Works with plain HPGL over raw bulk OUT 0x02 with **no** CDC init: detach kernel driver, claim interface 0, clear halt, 16-byte writes with 10 ms pauses, clear halt at the end. Prelude `PU;PU0,0;PU;IN;PA;PU;` and trailer `PU;PA;PU0,0;PU;PU0,0;PU;`, each command ended by CR LF. | [1] | TRF `vevor-cut.c` lines 11-34, 530-586, README |
| Raspberry Pi repeat-send bug | "vevor53": second job sometimes runs wrong when sent from a Raspberry Pi (not from a Mac). Workarounds the reporter found: read on the OUT endpoint, `reset()`, or `clear_halt` after the write. Maintainer suspects a firmware toggle-bit or ZLP bug. | [1] | PYU |
| Vevor on macOS | No serial port appears for 0483:5750; Inkcut needs a libusb transport (PR #428). | [M] | IC#409, MCM |
| Jinan Kexing 800-PRO | Two USB modes, 5740 CDC and 5750 printer (see 2.2). HPGL and DMPL, RS-232, SD card with PLT files. | [1] | ABY |

What this means for the Jinka PRO [I]: the Jinka units in #53 are not CH554 boards ("XILI STM32
USB DEVICE", "GD32-USB_Printer"), and Windows drives them with plain `usbprint.sys`, which never
sends CDC requests. So the Vevor CH554 quirks (CDC init, keep-alive, idle crash) should not be
assumed for the PRO. They are a fallback to try if raw printer writes are ACKed but nothing moves.

## 5. Other brands, readiness

Only what is new against `hpgl.md` 1.8. "Enough" means enough for an untested preset (transport,
framing, units, a job end and a safe default for speed/force); it still needs a tester.

| Brand / model | Known (new here in bold) | Missing | Verdict |
|---|---|---|---|
| **Jinka XL Pro / PRO 721, 1351** | **0483:5750 printer class (and 0483:5740 CDC in Virtual COM mode [I]); HPGL; 40/mm; vendor job `IN;PA;PU0,0;...PU0,0;!PG;` one line; 580 / 1210 mm cut width; host-side offset (0.23 mm for 60 deg blade); panel origin** | Axis direction and origin corner on the real machine; whether `VS`/`FS` work; whether long one-line writes are safe; whether raw writes need any CDC init; max write size | Enough for an untested preset (printer-class raw, HPGL, 40/mm, panel speed/force, end `PU0,0;!PG;`) |
| Jinka XL Pro 2 / XL Pro V / PE PRO (contour) | **Same USB switch; HPGL plus `TB25,h,w;CT1;` for registration marks; 40/mm** | Same as PRO; contour (`TB`/`CT`) semantics | Enough for plain cutting (same preset as PRO); contour out of scope |
| Jinka JK, XL (2022), JK-721PE/XE/HE, NXL | **CH340/CH341 1a86:7523; 9600 8N1 RTS/CTS; HPGL or DMPL (auto on later boards); CR after each command against crashes; host-side offset 0.38 mm (45 deg); JK cut widths 275/630/780/1010/1260 mm** | Whether PE boards are 1000/in (PlotCalc 0.9843) or 40/mm; axis direction; `VS`/`FS` | Enough for an untested serial preset (HPGL, 40/mm, LF/CR after each command) |
| PixMax 720 (Monster, OBI) | **Rebadged Jinka JK721: CH341, SignCut "JINKA, GOLDCUT / JK721"** | As Jinka JK | Enough (alias of Jinka JK721 preset) |
| Vevor KH-870 (D-type, "CH554_CDC") | **0483:5750 with CDC init 9600 8N1 + DTR/RTS; DMPL 0.025 mm, `;:H A L0 ECN U`, `U`/`D`, end `@`; first coordinate = feed; `V` ignored; 64 B writes, NAK back-pressure, keep-alive; cut width 78 cm (KH-720: 63 cm)** | Force command | Enough for an untested preset (USB raw with CDC init, DMPL) |
| Vevor KH-870A / KI-...A (A-type) | **Plain HPGL at 38400 (serial)** | USB identity, everything else | Not enough |
| Vevor SK-720T | **0483:5750 HPGL without CDC init; 16 B writes + 10 ms pauses; CRLF after each command; prelude and trailer above** | Units confirmed (calibration wizard exists, no result published), axis direction, `VS`/`FS` | Enough for an untested preset (printer-class raw, HPGL 40/mm, small paced writes) |
| Vevor "vevor53" (unknown model) | **Descriptors; repeat-send issue on Raspberry Pi** | Model, language | Not enough |
| Skycut C16/C24/D24, Monoprice MakerCraft | `hpgl.md` 1.8, 3, 6 (IC#448): 0483:5750 printer class, HPGL 40/mm, absolute moves only, no homing | Speed/force commands; whether CDC init is needed (not reported) | Enough |
| Vevor EH-720TS | `hpgl.md` 1.8, 5, 6 (VEV-EH): 0483:5750, HPGL 40/mm, `VS` mm/s 20-400 + `FS` g up to 500, `@ @` + 101 spaces padding, never replies | Axis direction confirmed only as "X is feed" | Enough |
| Vevor KW-780A | `hpgl.md` 1.8 (VEV-KW): USB shows "CH554_CDC", DB9 at 38400 null modem | Language and units only inferred; USB behaviour unclear | Not enough |
| USCutter MH MK1 (USB serial) | `hpgl.md` 1.8, 2.3, 6 (MH, ML256): HPGL/DMPL 40/mm, 9600 hardware flow, small paced chunks | `VS`/`FS` units [I] only | Enough |
| USCutter MH MK2 (printer class) | `hpgl.md` 1.8, 2.4, 6 (IC#367, IC#168): 7447:5419 class 07, HPGL 40/mm, LF after each command | `VS`/`FS` units | Enough |
| USCutter LaserPoint / LaserPoint II | `hpgl.md` 1.8, 6: USB serial, HPGL; end with `PU0,0;` (quirk source unlocated) | Baud and flow, USB chip, a located quirk source | Not enough (only an Inkcut table row and an unconfirmed quirk) |
| Refine MH-365/721/871/1351 | `hpgl.md` 1.8 (SCUT, IC manifest): CH341 serial, HPGL/DMPL 40/mm, OEM of USCutter MH | Baud (assume MH 9600 [I]), real-device report | Enough (as an MH-class alias) |
| Refine RH360 | `hpgl.md` 1.8, 5, 6 (IC#118): DM/PL only, `ECN` 0.025 mm, ArtCut capture | Baud, flow | Enough (DM/PL preset) |
| Redsail RS360C-RS2000C | `hpgl.md` 1.8, 2.3, 2.4 (IFT, CPM, SCUT): CH340 1a86:7523, 9600 8N1 RTS/CTS or XON/XOFF, HPGL 40/mm | Real cut report with scale; `VS`/`FS` | Enough |
| Creation PCut CT-630/900/1200 | `hpgl.md` 1.8, 2.2, 2.3, 6 (CP, IC#425): FTDI serial 9600 8N1 RTS/CTS, DTR+RTS on open, split `PU;` + `PA x,y;`, sends under 4000 B, DM/PL more reliable | FTDI PID [I] | Enough |
| Jinan Kexing 800-PRO | **5740 CDC / 5750 printer modes; HPGL + DMPL; RS-232; SD card** | Units, framing, job end, quirks | Not enough |
| GoldCut, SAGA, Seron, HELITIN, Arthur, Art Creation, Cutter Pros, Secabo, US Cutter on 0483:5750 | **Listed by SignCut with that USB id** | Everything per model; firmware may be CH554 (CDC init) or a true printer | Not enough (a generic "0483:5750 HPGL" preset could cover them) |

Count: 14 of the 20 rows are "Enough" for an untested preset (Jinka PRO, Jinka contour lines for plain cuts, Jinka JK/XL, PixMax 720 as an alias, Vevor KH-870, Vevor SK-720T, Skycut/MakerCraft, Vevor EH-720TS, USCutter MH MK1, MH MK2, Refine MH as an alias, Refine RH360, Redsail, Creation PCut). 6 are "Not enough". Nothing new was found for USCutter MH, Redsail, LaserPoint, Refine or Creation PCut in this pass; their rows only rate the facts already in `hpgl.md`.

## 6. Contradictions and gaps

| Fact | Source A says | Source B says | Resolution |
|---|---|---|---|
| Jinka USB in `hpgl.md` 1.8 | `hpgl.md`: "Jinka ... USB-S (CH340/CH341, newer FTDI), RS". | XL Pro / PRO: 0483:5750 printer class, USB only (I53, JI-XLP). | Both true for different generations. `hpgl.md` should split Jinka into JK/XL (CH340) and XL Pro / PRO (printer class). We did not edit the repo. |
| Units on Jinka | Vendor contour job: 40 per mm (JI-T2). LHS: Inkscape at 1002 dpi worked on a JK721. | PlotCalc scales JK-721PE and JK-1351PE by 0.9843 (= 1000 per inch); spec tables say 0.0254 mm/step. | 40/mm for XL Pro V / PE PRO [1]. Older PE boards may be 1000/in, or PlotCalc corrects a mechanical error. The panel "X, Y scale" setting may explain both. A 250 mm test line settles it per machine. |
| Mechanical step | LHS-M: 0.0254 mm/step. | JKAE: 0.0245 mm/step. | Probably a typo in JKAE [I]. Does not matter for the command unit. |
| Vevor CDC init | MCM: KH-870 does not execute without `SET_LINE_CODING` + DTR/RTS. | TRF: SK-720T cuts with raw bulk writes, no CDC requests. | Different boards. Treat CDC init as per-model. |
| Vevor language | MCM: DMPL native, HPGL wedges (D-type). | TRF and `hpgl.md` VEV-EH: HPGL works (SK-720T, EH-720TS). | Per board. |
| Write size | MCM: up to 64 B per bulk write. TRF: 16 B + 10 ms. | LHS: one long line crashes a CH340 JK721; CR after each command fixes it. | Pace and cut writes small; end each command with a line break unless a vendor file shows otherwise. The Jinka vendor PLTs have no line breaks, but they are meant for the USB stick and the vendor driver. |
| `PG` | Vendor PLTs end `!PG;`. | AKK firmware and HP-GL use `PG;`. | Unknown whether the PRO needs the `!`. Send exactly `!PG;` like the vendor file [I]. |
| Pages that refused to load | manuals.plus (Jinka mainboard manual "Pro 453, XL Pro 721, NXL / XE ... 32-bit ARM7", XL-721, XE-721 manuals): 403 / bot check. jinkapro.com driver page: 403. Reddit r/PlotterArt "Jinka 870 drivers?": empty. semesin.com Arduino page: empty. | - | Gaps. The manuals.plus mainboard manual may name the command set and USB modes. |
| Vendor software lists | SignCut: "JINKA, GOLDCUT" (OBI). | SignMaster, VinylMaster, Flexi, SCAL, Easy Cut Studio, CutStudio lists: not checked (Easy Cut Studio list returned only a stub page). | Gap. |
| Open-source host driver for Jinka | None found on GitHub (repo and code search for "jinka", "goldcut", "GD32-USB_Printer", "XILI", 0483:5750). | Only firmware replacements (AKK, tambaxoso) and Vevor tools (MCM, TRF). | No open-source Jinka driver exists that we could find. |

## 7. Open questions for a tester with a Jinka PRO

1. **USB mode.** In SETUP, which mode is set (Virtual COM or Printer)? Switch to Virtual COM and run
   `lsusb` / System Information: is it 0483:5740 and does a serial port appear?
2. **Raw printer write.** In Printer mode, send the vendor-style job
   `IN;PA;PU0,0;PD0,0;PD800,0;PD800,800;PD0,800;PD0,0;PU0,0;!PG;` raw (Linux
   `cat job.plt > /dev/usb/lp0`, macOS libusb bulk OUT, Windows copy to the printer port). Does it
   cut without any CDC request? Does the panel show anything?
3. **Scale.** Cut a 250 mm line along each axis. Is it 250 mm at 40 per mm? What does the panel's
   "X, Y scale" show?
4. **Axes and origin.** `IN;PA;PU0,0;PD400,0;PU0,0;!PG;`: does the head move across (carriage) or
   the vinyl move (feed), and in which direction? Where is the origin corner?
5. **Speed and force.** Send `VS100;FS80;` before the cut. Does the panel or the cut change, or are
   panel values always used? Are `VS` units mm/s or cm/s?
6. **Job end.** Does the job run with `PG;` instead of `!PG;`, and with no `PG` at all?
7. **Size and line breaks.** Send a large one-line job (100 KB) and the same with LF after each
   command. Any crash, lost data or stall? Is there a maximum write size?
8. **Replies.** Does a bulk IN read or `OI;` / `OS;` give anything back?
9. **Capture.** Print to file (or capture with USBPcap) from KX-Cut / CutTool / Anycut: the real
   init, speed/force commands and end bytes.
