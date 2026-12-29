# Blade offsets

Research summary, 2026-12-29. How far the tip of a drag blade trails behind the middle of its holder,
in mm, and where FlatCraft's values come from (`materials/blades/`). The app shows no source. Nothing
here was cut on a machine for this note, apart from the Cameo 2.

Marks: [M] several sources agree, [1] one source, [I] inferred. "Snippet" means the value was seen in
a search result only.

## What FlatCraft uses

| Plotter preset | 45 degrees | 60 degrees | Where from |
|---|---|---|---|
| Jinka XL Pro 721, 1351 | 0.38 | 0.23 | Manuals of one distributor: 45 from the XL, 60 from the XL Pro line (`jinka.md`, "Vendor knife offset and overcut") [1]. No manual names 45 degrees for the XL Pro, so 0.38 is carried over there [I]. |
| Skycut, MakerCraft | 0.30 | 0.35 | Skycut manuals (SK1, SK2). 2020: about 0.3 for 45 and 0.4 for 60. 2021 and 2023: 0.25 to 0.35 for all blades. 0.35 is the upper end of the later range [I]. No value from Monoprice was found, the machine is the same [I]. |
| USCutter MH | 0.25 | 0.25 | USCutter's pages for the 45 and the 60 degree blades (US) [1]. |
| Vevor SK-720T, EH-720TS | 0.25 | 0.25 | Vevor's manual of the KW-720D says 0.25 for its 45 degree blade (VE, snippet) [1]. For these two models, and for 60 degrees, it is the usual value of a Roland type blade [I]. |
| HPGL File Output, all three | 0.25 | 0.25 | The usual value of a Roland type blade: 45 [M] (RO, GC, US, SI), 60 [1] each (US, SI, GC blue cap). |

The Skycut preset itself still has 0.25 mm. A machine whose blade nobody named cuts with the value of
the preset, so a new value there would change the cuts of machines that exist.

## What to know about offsets

- The angle does not give the offset. Roland sells 58 degree blades with 0.50, 0.75 and 1.00 (RO),
  GCC sells 60 degree blades with 0.25 and 0.50 (GC). Skycut writes that the grind on the back of the
  blade makes the offset smaller (SK1). So FlatCraft never calculates one.
- Blades for thick material (sandblast mask, flock, card) often have 0.50 [M] (RO, GC).
- The packet of the blade wins over every value here. Roland prints the offset on the box (RO).
- Cap colours differ between makers, so they answer nothing.
- Offset is not the size of the blade. For the 0.9 mm Graphtec CB09 it is half of it (0.45), for the
  2 mm Roland type it is not (0.25).

## Silhouette

- 0.45 mm and `FC18` belong together: one `FC` step is 0.025 mm, as on a Graphtec [I].
- A row of nine test squares on a Cameo 2 was best at 0.45 mm; 0.40 and 0.50 were worse. This is the
  only measurement found [1].
- Recorded jobs of Silhouette Studio carry `FC18` on a Portrait, a Cameo 3 (two different blades) and
  a Cameo 4 Pro [M] (IS).
- Silhouette Studio's own material tables (2014 to 2017) give offset 18 (0.45 mm) for nearly every
  blade entry on Cameo 1 to 3, Portrait and Curio. A few entries of 2014 (vellum, washi, corrugated
  card, stencil) say 0 [1].
- Kraft and rotary blades seem to need other values (`FC68`, `FC88`, `FC40`). Two projects list them,
  most likely from one root, and nobody has published a good cut with them [1].
- Range of `FC`: Graphtec says 0 to 45. One project reports that the Cameo 4 and 5 lines take 0 to 99
  and ignore 100 and more (OC) [1]. A plotter that ignores the value may keep its last one. So
  FlatCraft takes 0 to 99 for a new value. A stored 100 stays as it is.

## Sources

- RO: Roland DG, "Cutter Blade Reference Guide 2.0", February 2024,
  https://www.plotterinsel.de/media/pdf/b8/1a/1c/Cutter-Blade-Reference-Guide_2024_eng.pdf
- GC: GCC Puma IV manual p. 92, https://www.manualslib.com/manual/3540941/Gcc-Technologies-Puma-Iv-Series.html?page=92
- US: USCutter blade pages, https://uscutter.com/3-Pack-Of-Roland-Cemented-Carbide-Blades-45-Degrees/
  (the same address with 60)
- SI: Siser cutter settings, May 2023, https://cdn.shopify.com/s/files/1/0554/7920/5934/files/cutter-settings-psv.pdf
- SK1: Skycut C series manual, 2020-01-03, p. 54,
  https://signzworldsupport.zendesk.com/hc/en-us/article_attachments/4419126762385
- SK2: Skycut D and V series manual, 2021-09-03, p. 58,
  https://signzworldsupport.zendesk.com/hc/en-us/article_attachments/4419137310481 , and EV24 manual,
  2023-03-21, p. 47, https://signzworldsupport.zendesk.com/hc/en-us/article_attachments/14308589092625
- VE: Vevor KW-720D manual, https://manuals.plus/asin/B0D736981H (snippet)
- IS: https://github.com/fablabnbg/inkscape-silhouette/blob/main/Commands.md and issue 72
- OC: https://github.com/MortyNiners/opencutter/blob/main/docs/PROTOCOL.md
- Jinka manuals: see `jinka.md`
