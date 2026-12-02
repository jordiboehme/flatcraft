# UI design rules

FlatCraft's screens follow one small set of rules. The values live in one
place, `crates/flatcraft/src/ui/metrics.rs`. Use its constants for layout;
do not type a new number. Drawing geometry (a hatch, a ring, a dash, the
shape of the lock or a caret) may keep a local constant next to its drawing.

## Scale

| Token (`metrics::`) | Value | Use |
|---|---|---|
| `GRID` | 4 pt | Panel sizes are multiples of it (exceptions below). |
| `SPACE_2` .. `SPACE_24` | 2, 4, 8, 12, 16, 24 pt | All layout spacing. |
| `ROW` | 28 pt | Pitch of a panel row (a control plus the gap to the next row). |
| `CONTROL` | 24 pt | A field, list or button in a panel row. |
| `ROW_GAP` | 4 pt | Room between the controls of two rows (`ROW - CONTROL`). |
| `ICON_BUTTON` | 22 pt | Compact icon button (panel actions, Objects toggles, collapse). |
| `SECTION_HEADER` / `SUB_HEADER` | 28 / 24 pt | Section header / its Advanced part. |
| `HEADING` | 28 pt | Inspector heading: one row, the title and a dimmed note. |
| `PANEL_PAD_X` | 12 pt | Panel padding left and right. |
| `PANEL_PAD_TOP` / `PANEL_PAD_BOTTOM` | 8 / 8 pt | Panel padding on top / at the bottom. |
| `CARET_SLOT` | 16 pt | Room for a section's caret before its title. |
| `LABEL_MIN` .. `LABEL_MAX` | 64 .. 112 pt | Label column of a panel section. |
| `DOT_SLOT` | 12 pt | Slot of the change dot. |
| `INDENT` | 16 pt | Indent per group level in Objects. |
| `RIGHT_PANEL_W` / `LEFT_PANEL_W` | 296 / 224 pt | Width a side panel opens with. |
| `ICON_COMPACT` / `ICON_BIG` / `ICON_SMALL` | 16 / 24 / 12 pt | Icons in compact places / big ribbon buttons and tiles / chevrons and a card's close X. |
| `TEXT_BODY` (`body()`) | 12.5 pt | Body text: labels, values, rows. |
| `TEXT_SECONDARY` (`secondary()`) | 12 pt | Summaries, notes, the heading's note; always `text_dim`. |
| `TEXT_SECONDARY` semibold (`subsection_title()`) | 12 pt | Titles of Advanced parts. |
| `TEXT_SECTION` (`section_title()`) | 13 pt semibold | Section titles, hint card titles. |
| `TEXT_HEADING` (`heading()`) | 14 pt semibold | Panel headings, the inspector title, the workspace tile, card and toast titles. |
| `TEXT_SMALL` (`small()`, `caption()`) | 11 pt, `caption()` semibold | Badges ("Current", "Open now"), eyebrow labels ("GENERAL", "NEW"), footnotes, and egui's Small style (`theme::install` sets it to `small()`): the ribbon's button labels, the group footers and the Cut bar's small texts. Nothing above the canvas is smaller (`tests/ribbon_groups.rs` `ribbon_labels_and_footers_are_at_least_text_small`). |
| `TEXT_TITLE` (`title()`) | 16 pt semibold | Titles of windows, dialogs and Settings pages. |
| `TEXT_DISPLAY` (`display()`) | 24 pt semibold | The one big line of a page: Home's "Start", the About name. |
| `ICON_BAR` (`ui::ICON_SIZE`) | 18 pt | Icons beside a text in the app bar, the ribbon's lists, the Send button and the timeline. |
| `WINDOW_PAD` / `CARD_PAD` | 16 / 8 pt | Room inside a window or dialog / inside a card, a toast, a bar over the canvas, a legend. |
| `WINDOW_BAR` | 48 pt | The header and the footer of the Settings window. |
| `BUTTON_MIN_W` / `CLOSE_BUTTON` / `CLOSE_INSET` / `SMALL_DIALOG_W` | 64 / 22 / 12 / 360 pt | A window's main button / a window's close x / its room to the window's edge / a one-field dialog. |
| `MARKER_W`, `line_height(ui, font)` | 8 pt, one text line | A marker dot's slot before a line of text, as tall as that line. |
| `LEGEND_SWATCH` / `HAIRLINE` | 44 x 14 / 1 pt | A legend row's line sample / a divider. |
| `TOOL_CARD_FIELDS_SHARE` / `TOOL_CARD_FOOT_ROWS` | 0.5 / 4 | A tool card's fields take at most half the window's height and leave 4 rows of the panel for the note and the buttons; more fields scroll inside the card. |
| `ITEM_SPACING`, `BUTTON_PADDING`, `WINDOW_MARGIN`, `TIGHT_BUTTON_PADDING` | (8, 6), (8, 4), 8, (4, 2) pt | egui's base style (`theme::apply`, `theme::tight`). |
| Ribbon (`TAB_ROW`, `RIBBON_PAD`, `BIG_HEIGHT`, `GROUP_FOOTER`, `CUT_ROW`, ...) | as tuned | The ribbon and the Cut bar; see below. |

### Off-grid values, on purpose

- `ICON_BUTTON` 22 pt: the ribbon's compact height, so a compact button looks the same everywhere; it sits centred in a 28 pt row.
- `TEXT_BODY` 12.5 pt: egui's Body size, which every widget uses.
- The ribbon and the Cut bar: `TAB_ROW` 22, `RIBBON_PAD` (4, 3), `BIG_HEIGHT` 46, `BIG_PAD_Y` 3, `GROUP_FOOTER` 14, `COMPACT_HEIGHT` 22, `TILE_PAD` 14, `SPLIT_CHEVRON` 14 (the chevron part of the Auto arrange split button), `LOCK_COLUMN` 14, and egui's Small style (`TEXT_SMALL`, 11 pt) in the footers. The Cut bar has no tab row, so its groups are `CUT_ROW` (`TAB_ROW` + `BIG_HEIGHT`, 68) tall above their footer and fill the workspace tile's height (`CUT_TOOLS_ROW` plus the padding). They were tuned by eye and still come only from `metrics`.
- The inspector's scroll bar: 6 pt wide, 2 pt from the content, 4 pt from the panel's edge, so it fits the 12 pt padding.
- `ITEM_SPACING` 6 pt rows: egui's base style for popups, menus and windows. Every list outside the panels inherits it; panels and windows set their own spacing.
- `ICON_BAR` 18 pt: the app bar's icons, tuned by eye with the app bar.
- The guard's allow-list (`crates/flatcraft/tests/design_rules_allow.txt`), each with its reason there:
  - `switcher.rs` `FontId::proportional(10.5)`: the workspace tile's width is still measured with its old 10.5 pt foot, so the ribbon does not move.
  - `fonts.rs` `FontId::proportional(14.0)`: only a glyph probe, nothing is laid out.
  - `canvas.rs` `medium(9.0)`: the ruler's numbers, drawing that fits the 18 pt ruler (`canvas::RULER`).
  - `cut.rs` `medium(10.0)`: the cut order numbers on the mat, drawing next to a start dot.
  - `inspector/blocks.rs` `2.0 * pad`: a second line of wrapped action buttons keeps the row's padding, so two lines sit a row apart.

### Fixed sizes

These widths and heights stay where they are used, on purpose. Each sizes one surface or one field and is not spacing. This is the whole list; a new one is added here.

- Settings: `settings_window::SIZE` 1040 x 760, `SIDEBAR` 196, `LABEL_W` 200, a control column at most 520, the search field 220.
- Preset pages: `profiles_window::LIST_WIDTH` 176 (on the 8 grid; "Heat transfer vinyl (glitter)" fits on one line), the mat name field 160, the colour hex field 90, the override number field 96.
- Dialogs and windows: `dialog::WIDTH` 440 and `BADGE` 36 (its icon 20); `about::WIDTH` 560, `BADGE_RADIUS` 12, `TEXT_LEFT` 72 and `TEXT_AT` (banner drawing); `import_dialog::PREVIEW_SIZE` 280 and its options column 260; `start_check::DRAWING` 160 (the mat drawing of the start check, its tick boxes in a `LABEL_MAX` column).
- Toasts and bars: `toasts::WIDTH` 340, `MIN_WIDTH` 160, `MIN_STACK_HEIGHT` 48, the close ring `X` 20; `keep_pick::BAR_WIDTH` 420; `report::CARD_WIDTH` 360.
- Cut bar: `cut_bar::COMBO_W` 168 (a combo box: machine, mat, material, cut order), `COMBO_NARROW` 112 (the same while its group is icon-only, and always for Weed lines), `LIST_W` 296 (a footer's list, as wide as a right panel).
- Menus and cards: hover cards at most 280 (`groups::card_ui`); the context menu at least 190, a tab's menu 180, the ribbon's fold menu 220; the calculator hint at most 320.
- Home: `home::MAX_WIDTH` 1080, `NEW_CARD_HEIGHT` 76, `NEW_CARD_MIN` 230, `ROW_HEIGHT` 60, `THUMB_BOX` 44, `SAMPLE_PICTURE` 170, `SAMPLE_CARD_MIN` 260.
- Switcher list: `switcher::LIST_WIDTH` 380, `ROW_HEIGHT` 76.
- Shell: `rails::RAIL_W` 28; `app_bar::BAR_HEIGHT` 32 and its tab sizes; `canvas::RULER` 18.
- Debug panel: `debug::TIME_W` 70, `DIR_W` 30, `HEX_W` 330.

Drawing inside a hand-painted row or card (an icon's offset, a badge's padding, a dot's radius) stays next to its drawing.

## Rules

Each rule names where it is enforced.

- **Grid and spacing.** Panel sizes are multiples of 4 pt and spacing comes from the scale. Enforced by `metrics::tests::panel_values_sit_on_the_grid`.
- **Row height.** A panel row is 28 pt: a 24 pt control with 2 pt above and below, so two controls are 4 pt apart and nothing else is added between rows. Enforced by `blocks::row`, `blocks::panel_spacing` and `tests/design_rules.rs` `inspector_rows_share_one_height`.
- **Both panels alike.** Objects rows and inspector rows share the row height and the 12 pt padding. Enforced by `panels_share_row_height_and_padding`.
- **Sections.** A 28 pt header with a 1 pt `border` line on top; no extra gap before or after the body. Enforced by `blocks::section` and `inspector_rows_share_one_height`.
- **Columns.** The label column fits the section's longest label (64 to 112 pt, `blocks::labels`); the value widget fills the rest up to the reset slot. Enforced by `value_widgets_fill_the_value_column`.
- **Layout numbers come from metrics.** Spacing, margins, grid gaps, button sizes and text sizes in `ui/` are `metrics` constants. The guard fails on a number typed into:
  - `add_space`, `inner_margin`, `outer_margin`, `Margin::same/symmetric`, a `Margin { .. }` literal;
  - `item_spacing`, `button_padding`, `interact_size` (`=`, `+=`, `-=`), a grid's or a layout's `.spacing(..)`, `min_row_height`;
  - `min_size`, `set_height`, `set_min_height`, the `vec2`/array size of `allocate_exact_size` and `add_sized`;
  - `FontId::proportional/monospace/new`, `fonts::semibold/medium`, `RichText::size`.

  A number is fine when it is 0, the `/ 2.0` of centring, or an allow-list entry with its reason. Block and line comments are skipped. Enforced by `tests/design_rules.rs` `ui_layout_numbers_come_from_metrics`; `the_guard_finds_layout_literals` checks every pattern.
- **No layout number in a `let`.** `let gap = 6.0; ui.add_space(gap);` slips past the guard. Name the value in `metrics` instead. Checked in review only.
- **Type.** The whole UI uses only the sizes of the scale, through `metrics::body`, `secondary`, `small`, `caption`, `subsection_title`, `section_title`, `heading`, `title` and `display`; secondary text is `text_dim`. The sizes are enforced by the guard above; their use is checked in review.
- **Windows and dialogs.** Content sits `WINDOW_PAD` from the edge; a title is `title()`; the close x is `CLOSE_BUTTON` with a 16 pt icon at the top right. Settings rows follow the panel row: a 24 pt control, 28 pt apart, and the lines inside one control (a choice and its explanation) 2 pt apart. Preset forms use the same 28 pt row. Checked in review and by `settings_window` tests.
- **Data lines.** A label and a value without a control (Cut stats, simulation metrics, legend rows) stay one text line high, `ROW_GAP` apart; the label sits in the section's label column, dimmed, the value in normal ink. Built with `blocks::data_row`. Checked in review.
- **Layout tab.** Its groups, left to right: Files (Import, Trace, Reload and Export; the first three are pinned on a new install, Export waits in the group's list; the test patterns start from Home only), Edit, Position and size, Transform and Arrange. There is no group with a single button. It folds Arrange first (icons, then its tile), then Transform, Position and size, Edit and Files go icon-only, then Edit, Transform and Files become tiles; Position and size never does. Checked by `tests/layout_tab.rs` (`the_groups_of_layout_run_files_edit_size_transform_arrange`, `the_layout_fold_order_is_the_table`, `reload_is_in_the_files_group`, `there_is_no_linked_files_group`, `reload_is_reachable_at_every_fold_level`).
- **Cut bar.** Cut has one screen and no steps. The Cut bar takes the ribbon's place and looks like it: groups (Machine, Material, Cut order, Weeding, Show) with footers on the line of the ribbon's footers, folding Full -> Icons -> Tile (Show first, then Weeding, then Cut order, then Material; Machine is the last to go icon-only and never becomes a tile). It shows the values used most (Weeding: the Weed box switch and the Weed lines combo); each footer opens a list with the rest (where the job goes; the material's other values and "Edit material..."; the strategy comparison; the box margin, one box per object and the line spacing, dimmed with the reason while the box or the lines are off; the Show switches by name). Every value writes through the same command as the Job panel, one undo step each, with the change dot against the material (the cut values) or FlatCraft's defaults (weeding, here and in the Job panel's Weeding rows), and a way back in the value's card or the row's reset arrow. The Weed lines combo is as wide as its longest text ("Lines: Horizontal"), so the picked direction is always whole and nothing moves when it changes. The Weed box switch and the Weeding group have their own icon, never the "Weed paths" switch's: one changes the cut, the other only the view. The Show group's "Weed paths" only shows or hides the weed cuts on the canvas; weeding is set in the Weeding group. The Show group is lighter than the decisions beside it: icon toggles, their names in their cards and in the footer's list (`the_show_group_is_icon_toggles`). Material leads its group with a heading-size label (`material_leads_its_group_with_the_larger_label`). Active states inside Cut (an on toggle, a picked entry, a focused field, the playback speed) use the cut magenta, never the Prepare teal (`theme::cut_selection`, `active_states_in_cut_use_the_cut_accent`). Checked by `tests/cut_bar.rs` (`cut_bar_has_machine_material_cut_order_weeding_show`, `the_order_group_is_called_cut_order`, `weeding_sits_in_its_own_group`, `weeding_values_are_dimmed_when_off`, `the_weeding_group_folds_like_the_others`, `cut_bar_folds_like_the_ribbon`, `every_cut_setting_is_reachable`).
- **Cut panel.** The right panel of Cut: its heading with the collapse button, hint cards only when there is something to say (what stops the cut, the plan's hints, the iron-on reminder, the test cut), Details, open by default and foldable, its fold remembered like every section's (the plan's numbers, the legend, the notes, the troubleshooter; the panel's body scrolls above the Send button), and the Send button at the bottom, named after the device, with its reason or what happens on the line under it. Send is the workspace's one filled button: the cut magenta with `on_cut` text while it can be pressed, a plain dimmed button while it cannot (`tests/cut.rs` `send_is_the_one_filled_button_in_cut`). An empty document is a neutral card, not an alarm, and Details then says what will show instead of rows of dots (`an_empty_document_is_a_quiet_card_and_send_stays_dimmed`). The test cut card waits for something on the mat, shows once per material and folds to one line after its X or the first Send (`the_test_cut_card_folds_after_the_first_send`). An uncalibrated mat is no pill: its note is in the Mat card, and it warns only while an object reaches into the 5 mm band (`tests/prepare.rs` `uncalibrated_mat_warns_only_in_the_band`). The Send block is laid out from the bottom, so nothing above it moves it. The job's values are not repeated there. Checked by `tests/cut_bar.rs` (`send_reason_shows_under_the_button`, `no_hint_cards_when_nothing_to_say`, `details_is_open_by_default`) and `tests/cut.rs` `cut_panels_use_sections_with_summaries`. The quiet quality check of a host job adds one hint card ("The simulation found <n> spots worth a look" with "Show in Simulator") only for a Fair or Poor grade; its text keeps the height of its longest text (`blocks::hint_card_slot`), so nothing moves while the check runs again, and it never dims Send. Like the plan's hint cards, it comes and goes only when its finding changes; the Iron-on and test cut cards and the Details header below it move then, but the Send button and the canvas never move. Checked by `tests/simulate.rs` (`background_check_warns_for_host_jobs`, `no_layout_jump_when_the_check_lands`).
- **Start check.** Before a knife or pen moves, the shared dialog asks: the title names the job and the machine (or the step), the lead says what to check, then what changes in one amber card, the step's note, and four lines (Machine, Mat with the mat drawing, Material, Blade or Pen), each with an optional tick box in one column at the top of its line, its value and a dimmed line under it. Footer: "Not now" (the job keeps waiting, a message opens the check again), "Stop the job" on the left once the job ran or the job before it failed, and the one filled start button. One check at a time, never for a folder wait; while another dialog is open the check steps aside (the job keeps waiting) and comes back after it. Enter and Escape are "Not now"; the start button cannot take the keyboard focus and needs a click (`Dialog::safe_default`), and a check that opens by itself ignores clicks and keys for half a second (`Dialog::quiet`). Checked by `tests/start_check.rs` (`the_check_lists_machine_mat_material_and_blade`, `between_steps_the_check_leads_with_the_changes_and_the_note`, `the_dialog_owns_the_keys`, `enter_does_not_start_the_knife`, `a_check_that_opens_by_itself_ignores_a_click_in_the_first_moment`).
- **The workspace's main action is visible at every window size.** Narrow windows fold the side panels to rails in a fixed order: Objects first (below `rails::LEFT_BELOW`, 1240 pt), then the right panel (below `rails::RIGHT_BELOW`, 1100 pt), which holds the job and Send. While the Cut panel is a rail, a compact Send block (the same Send button and its line, and "Back to the job" in the simulation view) sits in the canvas's bottom-right corner, as wide as the panel's Send. Prepare's Import stays in the ribbon. Checked at `MIN_WINDOW` by `tests/rails.rs` `the_main_action_is_visible_at_the_smallest_window` and the order by `small_windows_collapse_the_panels_on_their_own`.
- **Simulation view.** The same Cut screen in a simulation mode: the canvas, the playback bar and the panel show the simulation, the Cut bar stays and its changes simulate again. "Back to the job" at the top of the panel and Esc leave it; Esc first closes a text field, a combo box, a menu, a footer list or a dialog. The Shortcuts page of Settings lists Esc for it (`help::CutKey::BackToJob`). Checked by `tests/simulate.rs` `escape_returns_to_the_job`. When the plotter corrects the knife itself (firmware compensation), the grade's place holds a teaching card: why there is nothing to grade, two rows (the plotter's grade, none, and FlatCraft's) and "Compare with FlatCraft's correction", which simulates the job with host compensation for this view only and never changes the job, the plotter or the stored simulation. While the compare shows, the canvas draws FlatCraft's corrected knife path and its note says so; "Show my plotter's path" or a change of the job switches back to the sent path. The canvas says what is drawn, the card why: no sentence shows twice. Checked by `the_firmware_card_compares_with_flatcrafts_correction` and `firmware_mode_shows_commanded_path_note`.
- **Colour.** Theme tokens only (`theme::Tokens`); their values come from `DESIGN.md` at the repository root, the one source for the app, the icon and the website (`theme::tests::theme_matches_design_md`, `site_css_uses_the_brand`). Colour means state (selection, change dot, warning, grade), never decoration. Teal is Prepare, neon magenta is the cut and the main button, and neither is ever a status colour (`cut_accent_is_no_status_colour`). The bright accents fill, accent text uses its ink (`prepare_ink`, `cut_ink`, 4.5:1, `accent_text_reaches_four_and_a_half_on_light`), text on a magenta fill is `on_cut`. Controls have a `field_border` edge at 3:1 against the panel (`control_boundaries_reach_three_to_one`, and in the window `tests/design_rules.rs` `fields_show_their_three_to_one_edge`); `border` is for decorative lines. No accent fill is passed as a text colour (`accent_fills_are_never_text`), and every rule here that names a test names one that exists (`the_rules_name_tests_that_exist`). The other contrasts are enforced by `theme::tests` (`the_change_dot_reads_on_the_panel`, `warning_text_reads_on_every_surface`, `quality_colours_read_on_the_panel`); their use is checked in review.
- **Icons.** Lucide; 16 pt in compact places, 24 pt in big ribbon buttons (`metrics::ICON_COMPACT`, `ICON_BIG`). Checked in review.
- **Icon buttons.** An icon-only button with an 18 pt bar icon comes from one helper, `ui::icon_button`, in one of two looks: `IconLook::Flat` (no frame until the pointer is on it) in the app bar, in the style of a title bar, and `IconLook::Boxed` (framed) everywhere else: panels, cards, the timeline, the ribbon's pins. The helper also gives the button its hover card and its dimmed reason. Other image buttons are their own widgets with their own size: the ribbon's tool buttons, a window's close x, a row's reset arrow, the object inspector's compact actions. Enforced by `tests/design_rules.rs` `icon_buttons_come_from_one_helper`.
- **Corners.** Fields and cards 6 pt (`Tokens::radius`), the ribbon 2 pt (`Tokens::ribbon_radius`). Enforced by `theme::tests::corner_radii`.
- **States.** Hover is a light fill. Something that does not apply stays visible, dimmed, and its hover card says why and what to do. Enforced by `blocks::row_dimmed` and the reachability tests in `tests/inspector.rs`.
- **Hover cards.** Every row, section, action and card has one, in plain words, without an em-dash. Enforced by the card tests in `tests/inspector.rs`.
- **No reserved slots, no jumps.** A note that is usually absent goes into a header line or the hover card, never into an empty line kept free for it; a state that comes and goes ("checking...") sits in its section's header line; a section's header never moves with the selection. Enforced by `no_reserved_empty_slot_in_cut`, `sections_keep_their_place_whatever_is_selected` and `hints_are_checked_off_the_ui_thread_and_the_last_check_shows_faded`.
- **Tool cards.** A tool card is built from its command's parameter list (`commands::meta` in the engine, the schema, and the card table `tools::FIELD_CARDS`); only a special widget registers by name. A card is the only place its values are edited, with one allowed second editor: the ribbon's Each object switch edits `rotate_each`, the same value as the Rotate card's "Turn about", because the quick rotate and mirror buttons need it. Enforced by `tests/tool_cards.rs`.
- **One line, one baseline.** The workspace tile's foot sits on the line of the group footers, of the ribbon (Prepare) and of the Cut bar (Cut), in the footers' size and colour. Enforced by `workspace_tile_aligns_with_group_footers`.

## Why some values are what they are

- The inspector keeps the panel's right padding inside its scroll area: the panel frame has no right margin and the scroll bar sits in the 12 pt padding. A bar beside the padding would have cost about 10 pt of every row.
- `HEADING` is one row. The note after the title holds only the group and the linked copies, so it is often empty; one line that is always there cannot jump.
- The panel heading size is 14 pt (the most used semibold size), so the inspector title went from 16 to 14 pt.
