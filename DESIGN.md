# FlatCraft design tokens

One colour scheme for the app, the app icon, the About banner and the website. This file is the
single source of the colour values. `crates/flatcraft/src/ui/theme.rs` takes them (its test
`theme_matches_design_md` reads the tables below and fails when the two differ), and
`site/assets/css/site.css` takes the brand values (`site_css_uses_the_brand`). The layout scale
(spacing, sizes, type) lives in `crates/flatcraft/src/ui/metrics.rs` and `docs/design/ui-rules.md`.

## Rules

- **Magenta is the cut.** Neon magenta marks the Prepare workspace, the one main button (Send), the
  cut lines on the mat and "Craft" in the wordmark. Use it with restraint, never as a large
  background.
- **Teal is Layout.** Teal marks the Layout workspace, selection and links.
- **Violet is Jobs, copper the Journal, lime Materials, sky blue Machines.** Each marks its own
  workspace and nothing else. Every accent stands apart from the others and from `ok`, `warn`,
  `changed`, `danger` and `start_band` (`the_workspace_colours_read_and_stand_apart`).
- **Fills are not text.** The bright accents are for fills, bars, icons and lines. Text and thin
  lines in an accent use its ink shade: `layout_ink`, `cut_ink`, `jobs_ink`, `journal_ink`,
  `materials_ink` and `machines_ink`, 4.5:1 on the panels. Text on a magenta fill is `on_cut`, a deep magenta, never white.
- **Status colours stay their own.** Green (ok, good), amber (warning), red (danger, bad) and the
  orange change dot never reuse the colour of a workspace.
- **Control edges reach 3:1.** A field, a button or a combo box has a `field_border` edge at 3:1
  against the panel, so it shows where it starts. `border` is for decorative lines only.

## Brand

The same in both themes and everywhere (`theme::brand`).

| Brand token | Value | Use |
|---|---|---|
| `mat` | #0E3533 | The cutting mat. |
| `mat-deep` | #0A2120 | The mat in its shadow. |
| `mat-line` | #7FE0D2 | The mat's printed grid. |
| `paper` | #F3ECDD | Paper on the mat. |
| `paper-bright` | #FBF8F1 | Bright paper. |
| `cut` | #FF3D8B | Neon magenta: the cut, the main button, "Craft". |
| `prepare` | #2BB3A3 | Teal: Layout. |
| `cut-on-mat` | #FF7AB0 | Magenta text and lines on a dark mat (`colour::CUT_BRIGHT`). |
| `cut-on-paper` | #B0145A | Magenta lines on a light mat (`colour::CUT_DEEP`). |

## App

The app's two themes (`theme::Tokens::dark()` and `light()`). Both are built on cool slate neutrals
(OKLCH hue 255): the dark theme is a deep ink blue, the light one a cool white. The neutrals
carry no green and no cream, so the teal and the magenta stand out. A value with eight digits carries its alpha.

| App token | Dark | Light | Use |
|---|---|---|---|
| `bg` | #0A0F14 | #F0F4F8 | Window background, the canvas. |
| `panel` | #13181E | #FFFFFF | App bar, ribbon, side panels, dialogs. |
| `surface` | #1E232A | #E9EDF2 | Cards, buttons and fields on a panel. |
| `rail` | #0F1319 | #ECF0F6 | Collapsed panels' rails, the title bar, the tab bar. |
| `border` | #272C32 | #D8DDE3 | Decorative lines: separators, the ribbon's frame. |
| `field_border` | #6B7581 | #79808A | Control edges, 3:1 on the panel. |
| `text` | #E5E8EC | #171B20 | Body text. |
| `text_dim` | #A0A5AC | #565B63 | Secondary text, 4.5:1 on the panels. |
| `accent_layout` | #2BB3A3 | #2BB3A3 | Layout teal: fills, bars, icons. |
| `accent_cut` | #FF3D8B | #FF3D8B | Cut magenta: fills, bars, icons, the Send button. |
| `layout_ink` | #2BB3A3 | #0A7468 | Teal text and thin lines: links, badges. |
| `cut_ink` | #FF8DBB | #B0145A | Magenta text and thin lines. |
| `accent_jobs` | #8B7CF6 | #8B7CF6 | Jobs violet: fills, bars, icons. |
| `jobs_ink` | #B4A8FF | #5B47D6 | Violet text and thin lines, 4.5:1 on the panels. |
| `accent_journal` | #CB825C | #CB825C | Journal copper: fills, bars, icons. |
| `journal_ink` | #E0A07F | #985734 | Copper text and thin lines, 4.5:1 on the panels. |
| `accent_machines` | #36A5E9 | #36A5E9 | Machines sky blue: fills, bars, icons. |
| `machines_ink` | #60B6F0 | #006CA8 | Sky blue text and thin lines, 4.5:1 on the panels. |
| `accent_materials` | #A5CA38 | #7B9F00 | Materials lime: fills, bars, icons. |
| `materials_ink` | #B9D66A | #537000 | Lime text and thin lines, 4.5:1 on the panels. |
| `on_cut` | #2B0616 | #2B0616 | Text on a magenta fill. |
| `danger` | #E5484D | #C82E34 | Errors. |
| `weed_path` | #4A86E8 | #2563EB | Weed paths: a blue, apart from teal and magenta. |
| `kept_paper` | #F6F7F9 | #EEF0F3 | Kept material on the canvas. |
| `waste_hatch` | #252B3366 | #4A525C80 | The hatch over waste. |
| `ok` | #46C27A | #2F9E5B | A job that is ready. |
| `warn` | #E8B23A | #D99A1E | Warning dots, icons and lines. |
| `warn_text` | #F2B45A | #945200 | Warning text, 4.5:1. |
| `changed` | #F08A3C | #C85A0A | The dot beside a changed value or an unsaved document. |
| `quality_good` | #3FB950 | #1A7F45 | Simulation grade: within the limit. |
| `quality_warn` | #E8B23A | #A86A00 | Simulation grade: within twice the limit. |
| `quality_bad` | #E5484D | #C82E34 | Simulation grade: beyond. |
| `start_band` | #FFDA1F | #FFDA1F | The band at the start of a roll in Prepare. No warning. |
| `start_band_ink` | #14161A | #14161A | Its arrows, its edge and the ring of the origin dot. |
| `icon_paper` | #EDF0F4 | #F4F7FB | Icons: the paper shapes. |
| `icon_cut` | #FF3D8B | #B0145A | Icons: the cut line around the paper. |
| `icon_accent` | #35C9B9 | #0F8A7E | Icons: the part that tells what happens. |
| `icon_ink` | #D2D8DF | #353E49 | Icons: the rest. |

Steps are drawn in their own colours (`Tokens::step_colours`, the same in both themes, since both
draw on light default mats). Colour 0 is the cut magenta: on the canvas it is `cut-on-paper` or
`cut-on-mat`, whichever reads on the mat in use, so a project of one step looks as before. Each
colour reads at 3:1 on both default mats and on paper, and no two are alike
(`step_colours_read_on_mat_and_paper`). The lines of the steps other than the active one are drawn
at `other_step_alpha` (0.45) unless "All steps" is on.

| Step colour | Value | Name |
|---|---|---|
| `0` | #B0145A | Magenta, the cut |
| `1` | #1E40AF | Blue |
| `2` | #2E7D32 | Green |
| `3` | #B45309 | Orange |
| `4` | #7C3AED | Violet |
| `5` | #6B6B00 | Olive |
| `6` | #0369A1 | Sky blue |
| `7` | #A21CAF | Plum |
| `8` | #6B3A12 | Brown |

Each step can name the colour of the sheet it is cut from (`Tokens::material_colours`, the same in
both themes). It only helps the person tell sheets apart and is no step colour. The set is
provisional and may change once people use it; the names are `MATERIAL_COLOUR_NAMES` in
`ui/theme.rs`.

| Material colour | Value | Name |
|---|---|---|
| `White` | #F5F5F2 | White |
| `Black` | #1C1C1C | Black |
| `Red` | #D62828 | Red |
| `Yellow` | #F4C430 | Yellow |
| `Green` | #2A9D4B | Green |
| `Blue` | #2563C9 | Blue |
| `Gold` | #C9A43A | Gold |
| `Silver` | #A8ADB4 | Silver |

## Website

The website (`site/assets/css/site.css`) uses the app's slate neutrals for its pages: in light the
page is `bg` (#F0F4F8) with `surface` (#E9EDF2) for the alternate sections, in dark the page is
`bg` (#0A0F14) and the cards are `panel` (#13181E). Text, secondary text and hairlines are the
app's `text`, `text_dim` and `border`. Its links are `layout_ink` in light (#0A7468) and `mat-line`
in dark, its magenta text is `cut_ink` (#B0145A light, #FF8DBB dark), text on a magenta fill is
`on_cut` (#2B0616), and its control border is the app's `field_border` (#79808A light, #6B7581
dark). The dark panels for code, the terminal and the quote are a deeper slate (#13181E in light,
#06090D in dark). The green mat stays in the About banner and the social image. The app icon and the favicon use the
slate neutrals too: a slate floor, a white F and a deep slate ink hole (see `assets/branding/README.md`).
