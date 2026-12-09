//! Every card and line text of the Materials window (spec Part 5 and
//! Part 9 copy, the rest in FlatCraft's voice). No em-dash anywhere.

/// The window's title, the Window menu item and the shortcut row.
pub const TITLE: &str = "Materials";
/// The accessible name of the × at the top right.
pub const CLOSE_NAME: &str = "Close Materials";
pub const CLOSE_HINT: &str =
    "Closes the Materials window. Escape closes it too. Your job keeps what you picked.";

/// The List | Graph switch.
pub const LIST: &str = "List";
pub const GRAPH: &str = "Graph";
pub const VIEW_HINT: &str = "List shows every material with its best settings for your machine. Graph shows where they cut: speed across, force up, every dot a real cut.";

/// The filter bar.
pub const MACHINE: &str = "Machine";
pub const MACHINE_HINT: &str = "The machine the settings are for. Each machine counts its force in its own numbers; FlatCraft translates through grams.";
/// The search field's accessible name and the text it shows while empty.
pub const SEARCH: &str = "Search materials";
pub const SEARCH_PLACEHOLDER: &str = "Search brands, products, types...";
pub const SEARCH_HINT: &str = "Finds a material by brand, product, type, other names, region or datasheet number. Upper and lower case and accents do not matter, so ORACAL, oracal and 651 all work.";
pub const TYPE: &str = "Type";
pub const ALL_TYPES: &str = "All types";
pub const TYPE_HINT: &str = "Shows one type of material and its products only. A type is a kind of material, like permanent adhesive vinyl; a product is one brand's roll or sheet of it.";
pub const BRAND: &str = "Brand";
pub const ALL_BRANDS: &str = "All";
pub const BRAND_HINT: &str = "Shows the products of one brand only. Types belong to no brand, so they step aside while a brand is picked.";
pub const SHOWN: &str = "Shown";
pub const SHOWN_HINT: &str = "Narrows the list by what you know about a material. Pick Everything to see the whole list again.";
pub const EVERYTHING: &str = "Everything";
pub const EVERYTHING_HINT: &str = "Shows every material FlatCraft knows, built in and your own.";
pub const HAS_MY_SETTING: &str = "Has my setting";
pub const HAS_MY_SETTING_HINT: &str =
    "Shows the materials where you saved values that worked on this machine: your setting.";
pub const TRIED_HERE: &str = "Tried on this machine";
pub const TRIED_HERE_HINT: &str =
    "Shows the materials you cut on this machine at least once with a good result.";
pub const STARTING_ONLY: &str = "Starting guesses only";
pub const STARTING_ONLY_HINT: &str = "Shows the materials nobody has rated a cut of yet, so the numbers are FlatCraft's first guess. A test cut is the way to start there.";
pub const UNITS: &str = "Units";
pub const UNITS_HINT: &str =
    "Your machine's own numbers, or grams and mm/s to compare across machines.";
/// The card of an empty value cell on such a machine.
pub const EXPORT_NO_VALUES: &str = UNITS_EXPORT_WHY;
pub const UNITS_EXPORT_WHY: &str = "This machine cuts from its own app, so FlatCraft has no speed or force values for it. Pick a machine FlatCraft cuts with to see them.";
/// The Units choice in grams and mm/s.
pub const GRAMS: &str = "g and mm/s";
/// The Units choice in the machine's numbers when the machine has no
/// short name.
pub const MACHINE_UNITS: &str = "Machine numbers";

/// The column heads and their cards.
pub const COL_BRAND: &str = "Brand";
pub const COL_PRODUCT: &str = "Product";
pub const COL_TYPE: &str = "Type";
pub const COL_YOUR_SETTING: &str = "Your setting";
pub const COL_SUGGESTS: &str = "Suggests";
pub const COL_BLADE: &str = "Blade";
pub const COL_CONFIDENCE: &str = "Confidence";
pub const COL_THICKNESS: &str = "Thickness";
pub const COL_BACKING: &str = "Backing";
pub const COL_MAT_TACK: &str = "Mat tack";
pub const BRAND_COL_HINT: &str =
    "Who makes it. \"Any\" is the type itself, a good start for any brand of that kind.";
pub const PRODUCT_COL_HINT: &str =
    "The product's name, as it is printed on the roll or the pack. A dash for a type.";
pub const TYPE_COL_HINT: &str = "The kind of material. A product borrows its starting values from its type until cuts of its own say more.";
pub const YOUR_SETTING_COL_HINT: &str = "Speed, force and passes you saved after a cut that worked on this machine. FlatCraft uses them before its own suggestion.";
pub const SUGGESTS_COL_HINT: &str = "Speed, force and passes FlatCraft suggests for this machine, learned from every rated cut. A warning mark means the machine cannot quite get there: hover it to see why.";
pub const BLADE_COL_HINT: &str = "The blade setting: how far the blade sticks out of its cap. Higher numbers are for thicker material. A dash when no number is named.";
pub const CONFIDENCE_COL_HINT: &str = "How sure FlatCraft is about its suggestion. Starting guess means no rated cuts yet; A few cuts, Well tested and Dialled in mean more and more cuts agree.";
pub const THICKNESS_COL_HINT: &str = "How thick the material is, in micrometres (µm, a thousandth of a millimetre). Everyday vinyl is about 70 µm.";
pub const BACKING_COL_HINT: &str =
    "Whether it sits on a backing sheet. With one, small loose parts stay put until you lift them.";
pub const MAT_TACK_COL_HINT: &str = "How sticky the cutting mat should be: light for thin paper, standard for most things, strong for stiff card.";
/// Added to every column card.
pub const SORT_HINT: &str = "Click to sort by this column, click again to reverse, and a third time to go back to the normal order.";

/// A cell with nothing to show.
pub const NONE: &str = "-";
/// The Brand cell of a type.
pub const ANY: &str = "Any";
/// The Backing cell.
pub const YES: &str = "Yes";
pub const NO: &str = "No";
/// The badge of an own material and its card.
pub const YOURS: &str = "yours";
pub const YOURS_HINT: &str =
    "You made this material. Only you have it, and you can change or delete it.";
/// The card title of the warning mark of a clipped suggestion.
pub const CLIP_TITLE: &str = "Out of reach";

/// The card of a row.
pub const ROW_HINT: &str =
    "Click to see its details on the right. Double-click or press Enter to use it in this job.";
pub const ROW_HINT_HOME: &str = "Click to see its details on the right. Open a project first to use it in a job: then a double-click or Enter does it.";

/// The list when nothing matches.
pub const NO_ROWS: &str = "Nothing matches. Try fewer letters, or pick Everything, All types and All to see the whole list.";
/// The detail panel with nothing selected.
pub const PICK_ONE: &str = "Pick a material to see where it cuts best.";

/// The footer's button and its card.
pub const NEW_MATERIAL: &str = "New material...";
pub const NEW_MATERIAL_HINT: &str = "Adds a material of your own, for a roll or sheet that is not in the list. Pick the closest type, and it borrows its starting values from there.";
pub const FOOTER_HINT: &str = "What FlatCraft knows: the kinds of material, the brand products, the cut reports that came with it, and the cuts you rated yourself.";

/// "14 types · 6 products · 0 reports · 0 of your cuts".
pub fn footer(types: usize, products: usize, reports: usize, own: usize) -> String {
    format!("{types} types · {products} products · {reports} reports · {own} of your cuts")
}

// ---------------------------------------------------------------- entry points

/// The last entry of every material picker and its card.
pub const BROWSE: &str = "Browse materials...";
pub const BROWSE_HINT: &str = "Opens the Materials window: every material with its best settings for your machine, to search, compare and pick one for this job.";
/// The Layers button on the Job card's material row.
pub const OPEN_IN: &str = "Open in Materials";
pub const OPEN_IN_HINT: &str = "Opens this material in the Materials window: your setting, what FlatCraft suggests, how sure it is, and the other materials next to it.";
/// The row in Settings and its button.
pub const SETTINGS_ROW_HINT: &str = "Opens the Materials window: every material with your settings and FlatCraft's suggestions for your machine. Your own materials are made there too.";
pub const SETTINGS_OPEN: &str = "Open Materials...";
/// The button on the troubleshooter's force item.
pub const TROUBLESHOOT_OPEN: &str = "Open Materials";
pub const TROUBLESHOOT_OPEN_HINT: &str = "Opens this material in the Materials window: the force FlatCraft suggests for your machine, how sure it is, and what worked for you before. Your job changes only when you pick something there.";

/// The notice after a row was put into the job.
pub fn used(name: &str) -> String {
    format!("{name} is in the job now. Locked and loaded.")
}

/// Search words the search card names; each finds rows (tested).
pub const SEARCH_EXAMPLES: [&str; 3] = ["ORACAL", "oracal", "651"];
