# Icons

Lucide icons (https://github.com/lucide-icons/lucide), tag 1.96.0.
Licensed under the ISC License, see LICENSE (copied from the same tag).

Each file is icons/<name>.svg from
https://raw.githubusercontent.com/lucide-icons/lucide/1.96.0/icons/<name>.svg, unchanged,
except the files below.

- `plotter.svg` is FlatCraft's own icon, not a Lucide icon: a cutting plotter (a carriage
  on a rail over a sheet, with a small blade tip), drawn in the Lucide style (24 grid,
  2 px round strokes). Lucide has no plotter. It is under the project licence (MPL-2.0).
- `route-travel.svg` is derived from Lucide "route" (ISC, lucide-static v1.81.0). Its
  middle segment is dotted (cut, travel, cut, like the Cut canvas): three round dots
  in place of the solid line. The dots are drawn as round-capped zero-length segments,
  because the renderer leaves out the last dot of a `stroke-dasharray` and the app's
  crisp style would turn round dash caps square.
- `copy-glyph.ttf` is a font with one glyph, the Lucide icon "copy" (ISC) at the clipboard
  sign U+1F4CB: egui's colour picker writes that sign on its copy button, and IBM Plex has
  no picture for it.

| App icon | Lucide name |
| --- | --- |
| Import | import |
| Trace | spline |
| Duplicate | copy |
| Delete | trash |
| Scale | scaling |
| Rotate | rotate-cw |
| Mirror, Mirror (Prepare bar group) | square-axis-dashed-vertical (formerly flip-horizontal) |
| Align, Align middle | align-center-horizontal |
| Arrange | layout-grid |
| Undo | undo-2 |
| Redo | redo-2 |
| Save | save |
| Home | house |
| Settings | settings |
| Help | circle-question-mark |
| Plug | plug |
| Play | play |
| Send | send |
| Cut | scissors |
| Prepare | pencil-ruler |
| Search | search |
| Eye | eye |
| EyeOff | eye-off |
| Plus | plus |
| Close | x |
| Broken link | link-horizontal-off (formerly link-2-off) |
| Reload | refresh-cw |
| SVG file | file |
| Image file | image |
| Grid | grid-3x3 |
| Rulers | ruler |
| Debug | bug |
| Zoom to fit | maximize |
| Mirror vertical | square-axis-dashed-horizontal |
| Test patterns | flask-conical |
| Objects panel | panel-left |
| Settings panel | panel-right |
| Collapse the right panel | panel-right-close |
| Collapse the left panel | panel-left-close |
| Unlink file | file-x |
| Rotate left | rotate-ccw |
| Zoom 100% | percent |
| Copies | copy-plus |
| Distribute horizontally | align-horizontal-distribute-center |
| Distribute vertically | align-vertical-distribute-center |
| Linked copy | link |
| Heart (About dialog), Heart shape | heart |
| Move / Copy | move |
| Rectangular pattern | grid-2x2-plus |
| Circular pattern | circle-dot |
| Pin to the ribbon | pin |
| Unpin from the ribbon | pin-off |
| Drop-down | chevron-down |
| Chevron left (collapse or open a side panel) | chevron-left |
| Chevron right (collapse or open a side panel) | chevron-right |
| Align left | align-start-vertical |
| Align centre | align-center-vertical |
| Align right | align-end-vertical |
| Align top | align-start-horizontal |
| Align bottom | align-end-horizontal |
| Edit group | pencil |
| Zoom group | zoom-in |
| Panels group | panels-top-left |
| Each object on (each on its own) | shapes |
| Each object off (the selection as one piece) | square-dashed |
| Group | group |
| Ungroup | ungroup |
| Arrange once... (panel) | layout-dashboard |
| Transform (group) | vector-square |
| Warning (dialog badge) | triangle-exclamation-point |
| Info (dialog badge) | info |
| Error (dialog badge) | circle-x |
| Appearance (Settings) | palette |
| Agents (Settings) | bot |
| Shortcuts (Settings) | keyboard |
| Materials (Settings) | layers |
| New project (Home) | file-plus |
| Open (Home) | folder-open |
| Device & Material (Cut stage), Plotters (Settings) | plotter (FlatCraft's own, MPL-2.0) |
| Path (Cut stage) | route-travel (derived from route) |
| Pick on the mat (Keep) | pipette |
| Select tool | mouse-pointer-2 |
| Lasso tool | lasso |
| Export | share |
| Weed box, Weeding (Prepare bar) | square-bottom-dashed-scissors |
| Simulate (Cut stage) | play |
| Send (Cut stage) | send |
| Bring to front | bring-to-front |
| Bring forward | move-up |
| Send backward | move-down |
| Send to back | send-to-back |
| Machines (app bar) | printer |
| Magnet | magnet |
| Offset | squircle-dashed |
| Edit shapes | square-dashed-mouse-pointer |
| Break apart | split |
| Split by colour | swatch-book |
| Auto-arrange group | square-dashed-kanban |
| Auto-copy group | square-stack |
| Turn into a normal group | boxes |
| Cut to clipboard | scissors-line-dashed |
| Copy to the clipboard | clipboard-copy |
| Paste, Paste in place, Paste here | clipboard-paste |
| Text | type |
| Handwriting | signature |
| Create group | square-plus |
| Convert to paths | type-outline |
| Bridge, Bridge layers row | bridge |
| Auto bridges... | waypoints |
| Mirror Off (Prepare bar) | ban |
| Mirror the whole layout (Prepare bar) | arrows-from-axis-dashed-vertical |
| Mirror each group in place (Prepare bar) | carets-from-axis-dashed-vertical |
| Start at the origin (Prepare bar) | locate-fixed |
| Shapes (its row in the Create list) | shapes |
| Line | slash |
| Rectangle | square |
| Ellipse | circle |
| Polygon | hexagon |
| Star | star |
| Jobs (workspace) | list-checks |
| Journal (workspace) | notebook-text |
| Filter (Journal bar group) | funnel |
| Clear filters | funnel-x |
| Pause (Jobs) | pause |
| Stop (Jobs) | circle-stop |

The Align directions "to the cutting area" use the Align icons above. The app draws
them smaller inside a dashed frame at render time; the files are not changed.

The SVGs draw with currentColor. The files stay unchanged; the app colours them at render
time in the "Paper (crisp)" style (`crates/flatcraft/src/ui/icons.rs`, `styled_svg`):

- Line caps are square and joins are miter, so the icons look crisp.
- Each icon has a colour role entry (`ICON_ROLES` in `crates/flatcraft/src/ui/tools.rs`):
  the paper children (the things that get cut) are filled with the theme's paper colour
  and outlined in the cut colour, one accent part (what happens) uses the accent colour,
  and the rest uses the ink colour. Paper children are drawn first, so no fill covers a line.
- The colours are theme tokens (`icon_paper`, `icon_cut`, `icon_accent`, `icon_ink`) for
  light and dark.
- At 20 px and less the 2-unit stroke is snapped to a whole number of pixels.
- Icons without a role entry (app bar, pin, chevron) are drawn in the ink colour, and a
  tinted icon uses one colour.
