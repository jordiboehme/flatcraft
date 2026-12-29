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

## Blades to pick by name

The files are in `materials/blades/`, one per blade, and `the_blades_to_pick_by_name_are_those_of_the_report`
holds every value against this table. Only values that several sources agree on [M], and the two of Siser.

| Blade | Angle | Offset mm | Shank mm | Where from |
|---|---|---|---|---|
| GCC black cap | 50 | 0.175 | 2 | GC, GJ |
| GCC green cap | 60 | 0.5 | 2 | GC, GJ |
| Graphtec CB09 | - | 0.45 | 0.9 | GT |
| Graphtec CB15U | - | 0.75 | 1.5 | GT |
| Mimaki SPB-0001 | - | 0.3 | 1.5 | MI |
| Mimaki SPB-0003 | - | 0.15 | 1.5 | MI |
| Mimaki SPB-0005 | - | 0.75 | 1.5 | MI |
| Mimaki SPB-0006 | - | 0.75 | 1.5 | MI |
| Mimaki SPB-0030 | - | 0.3 | 1.5 | MI |
| Roland 30° replacement blade | 30 | 0.25 | 2 | shops, for example Secabo |
| Roland 35° blade | 35 | 0.25 | 2 | RO |
| Roland 45° blade | 45 | 0.25 | 2 | RO |
| Roland 60° replacement blade | 60 | 0.25 | 2 | shops, for example Secabo |
| Roland ZEC-U3017 | 45 | 0.175 | 2 | RO |
| Roland ZEC-U3050 | 60 | 0.5 | 2 | RO |
| Roland ZEC-U3075 | 60 | 0.75 | 2 | RO |
| Roland ZEC-U3100 | 60 | 1.0 | 2 | RO |
| Siser 45° blade | 45 | 0.25 | - | SI |
| Siser 60° blade | 60 | 0.25 | - | SI |
| Summa 391-231 | 60 | 0.5 | 1.5 | AI, SO |
| Summa 391-358 | 55 | 0.9 | 2 | AI, SO |
| Summa red cap | 36 | 0.43 | 1.5 | AI, SO |

- Roland's drawings show 58 degrees for the three thick ones and 40 for the ZEC-U5025 and ZEC-U1005.
  FlatCraft has the angle they are sold under. FlatCraft gives an angle no meaning for the offset here.
- Graphtec counts its angles in two ways and Mimaki prints none, so these blades have no angle.
- The 0.45 and 0.75 of Graphtec are 18 and 30 steps of 0.025 mm. Other models have 17 to 19 and 28 to 31.
- Left out: Mutoh, Ioline, KNK, Secabo's own names, sets called "Sandblast", and all that is inferred.
- On a Silhouette that FlatCraft steers, a typed 0.9 or 1.5 is most likely the size of the blade. Then
  FlatCraft offers half of it. Nowhere else: the Summa 391-358 really has 0.90.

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
- GJ: GCC Jaguar II manual p. 7, https://www.manualslib.com/manual/782625/Great-Computer-Jii-61.html?page=7
- GT: Graphtec CE8000 Cutter Blade Manual, E-1 and E-2,
  https://mygraphtec.jp/site_download/manual/ce8000/CE8000_Cutter%20Blade%20Manual-ENG.pdf
- MI: Mimaki, "Features of cutter blade", https://mimaki.com/topics/supply/cutter/features-blade.html
- AI: Airmark, https://download.airmark.com/installation-guides/summa-blade-specifications.pdf
- SO: Sollex, https://www.sollex.com/blog/post/drag-knife-for-cnc-digital-cutters-and-plotters-guide .
  No sheet of Summa itself was found.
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
