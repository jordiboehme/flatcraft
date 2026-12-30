//! Every card and line text of Materials (spec Part 5 and
//! Part 9 copy, the rest in FlatCraft's voice). No em-dash anywhere.

use flatcraft_engine::test_project::TestRoom;

use crate::ui::Workspace;
use crate::ui::inspector::blocks::HintButton;

/// The title of its row in Settings, the Window menu item and the shortcut
/// row.
pub const TITLE: &str = "Materials";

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
pub const SEARCH_HINT: &str = "Finds a material by brand, product, type, other names, region or datasheet number.\nUpper and lower case and accents do not matter, so ORACAL, oracal and 651 all work.";
pub const TYPE: &str = "Type";
pub const ALL_TYPES: &str = "All types";
pub const TYPE_HINT: &str = "Shows one type of material and its products only.\nA type is a kind of material, like permanent adhesive vinyl; a product is one brand's roll or sheet of it.";
pub const BRAND: &str = "Brand";
pub const ALL_BRANDS: &str = "All brands";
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
pub const STARTING_ONLY_HINT: &str = "Shows the materials nobody has rated a cut of yet, so the numbers are FlatCraft's first guess.\nA test cut is the way to start there.";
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
pub const SUGGESTS_COL_HINT: &str = "Speed, force and passes FlatCraft suggests for this machine, learned from every rated cut.\nA warning mark means the machine cannot quite get there: hover it to see why.";
pub const BLADE_COL_HINT: &str = "The blade setting: how far the blade sticks out of its cap. Higher numbers are for thicker material. A dash when no number is named.";
pub const CONFIDENCE_COL_HINT: &str = "How sure FlatCraft is about its suggestion.\nStarting guess means no rated cuts yet; A few cuts, Well tested and Dialled in mean more and more cuts agree.";
pub const THICKNESS_COL_HINT: &str = "How thick the material is, in micrometres (µm, a thousandth of a millimetre). Everyday vinyl is about 70 µm.";
pub const BACKING_COL_HINT: &str =
    "Whether it sits on a backing sheet. With one, small loose parts stay put until you lift them.";
pub const MAT_TACK_COL_HINT: &str = "How sticky the cutting mat should be: light for thin paper, standard for most things, strong for stiff card.";
/// Added to every column card.
pub const SORT_HINT: &str = "A click sorts by this column, another one reverses it, and a third one goes back to the normal order.";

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
pub const ROW_HINT: &str = "A click shows its details on the right. A double-click or Enter puts it on the step named at the top.";
/// The card of a row while no design is open to put it on: the person came
/// from Home.
pub const ROW_HINT_HOME: &str = "A click shows its details on the right. Open a project first to use it in a job: then a double-click or Enter does it.";

/// The card of a row while the design has no machine that is there.
pub const ROW_HINT_NO_MACHINE: &str = "A click shows its details on the right.\nPick a machine first, in the Prepare bar: then a double-click or Enter puts it on the step named at the top.";

/// The list when nothing matches.
pub const NO_ROWS: &str = "Nothing matches. Try fewer letters, or pick Everything, All types and All brands to see the whole list.";
/// The title of the details panel.
pub const DETAILS_TITLE: &str = "Material details";
/// Its rail with nothing selected.
pub const NONE_PICKED_RAIL: &str = "No material picked";
/// The detail panel with nothing selected.
pub const PICK_ONE: &str = "Pick a material to see where it cuts best.";

/// The details of a picked material that is not there: of a design from
/// another computer, or deleted elsewhere.
pub const NOT_HERE: &str = "This material is not on this computer. Pick another one in the list.";
/// The details when the plotter preset of the design is gone and no machine
/// is picked in the bar.
pub const NO_NUMBERS: &str = "The plotter preset of this design is missing. Pick a machine in the toolbar to see the numbers.";
/// The same for the preset of the machine picked in the bar.
pub const NO_NUMBERS_MACHINE: &str = "The plotter preset of this machine is missing. Pick another machine in the toolbar to see the numbers.";

/// The notice of a click that does not count.
pub const MISSED: &str = "Something changed just now, so nothing was done. Look again, then click.";

/// The bar's button for a material of your own, and its card.
pub const NEW_MATERIAL: &str = "New material...";
pub const NEW_MATERIAL_HINT: &str = "Adds a material of your own, for a roll or sheet that is not in the list.\nPick the closest type, and it borrows its starting values from there.";
/// The card of the line at the foot.
pub const FOOTER_HINT: &str = "What FlatCraft knows: the kinds of material, the brand products, the cut reports that came with it, and the cuts you rated yourself.";

/// "14 types · 6 products · 0 reports · 0 of your cuts".
pub fn footer(types: usize, products: usize, reports: usize, own: usize) -> String {
    format!("{types} types · {products} products · {reports} reports · {own} of your cuts")
}

// ---------------------------------------------------------------- entry points

/// The last entry of every material picker and its card.
pub const BROWSE: &str = "Browse materials...";
pub const BROWSE_HINT: &str = "Goes to Materials: every material with its best settings for your machine, to search, compare and put one on this step.";
/// The Layers button on the Job card's material row.
pub const OPEN_IN: &str = "Open in Materials";
pub const OPEN_IN_HINT: &str = "Goes to Materials with this one picked: your setting, what FlatCraft suggests, how sure it is, and the other materials next to it.";
/// The row in Settings and its button.
pub const SETTINGS_ROW_HINT: &str = "Goes to Materials: every material with your settings and FlatCraft's suggestions for your machine. Your own materials are made there too.";
pub const SETTINGS_OPEN: &str = "Go to Materials";
/// The button on the troubleshooter's force item.
pub const TROUBLESHOOT_OPEN: &str = "Open Materials";
pub const TROUBLESHOOT_OPEN_HINT: &str = "Closes this helper and goes to Materials with this one picked. Your job changes only when you pick something there.\nYou see the force FlatCraft suggests for your machine, how sure it is, and what worked for you before.";

// ---------------------------------------------------------------- what it works on

/// What Materials puts a material on: "Kiss cut of Felt coasters", or the
/// design's name when it has one step. `step` is the name of the step and,
/// when another step has the same name, its place in the job's order and how
/// many steps there are: "Kiss cut (2 of 3) of Felt coasters".
pub fn target(step: Option<(&str, Option<(usize, usize)>)>, design: &str) -> String {
    match step {
        None => design.to_string(),
        Some((name, None)) => format!("{name} of {design}"),
        Some((name, Some((at, of)))) => format!("{name} ({at} of {of}) of {design}"),
    }
}
/// The line at the top, and its card.
pub fn target_line(target: &str) -> String {
    format!("Puts materials on: {target}")
}
pub const TARGET_HINT: &str = "The step a material goes on when you press Use this material.\nTo pick another one, go to Prepare or Layout, or click the tab of another design.";
/// The same for a person who came from Home.
pub const LOOKING: &str = "Just looking around. Open a project to put a material on it.";
pub const LOOKING_HINT: &str = "You came from Home, so nothing here changes a design. If one is open already, click its tab and the buttons work on it.";
/// The button that leads back, and its card.
pub fn back(place: Workspace) -> String {
    format!("Back to {}", place.name())
}
pub fn back_hint(place: Workspace) -> &'static str {
    match place {
        Workspace::Home => "Goes back to Home. What you changed here stays.",
        _ => "Goes back to your design. What you changed here stays.",
    }
}

/// The notice after a material was put on `target`.
pub fn used(name: &str, target: &str) -> String {
    format!("{name} is on {target} now. Locked and loaded.")
}

/// Search words the search card names; each finds rows (tested).
pub const SEARCH_EXAMPLES: [&str; 3] = ["ORACAL", "oracal", "651"];

// ---------------------------------------------------------------- detail panel

/// The heading's card: what the panel shows and for which machine.
pub fn heading_hint(machine: &str) -> String {
    let machine = crate::ui::groups::kept(machine);
    format!(
        "The material you picked in the list. The numbers below are for {machine}, the machine picked in the toolbar."
    )
}
/// The second line of a type's heading.
pub const ANY_BRAND: &str = "Any brand";
/// The pin button: its names and cards.
pub const PIN: &str = "Pin";
pub const UNPIN: &str = "Unpin";
pub const PIN_HINT: &str =
    "Keeps this material shown in the graph while you search for others. Click again to let it go.";
pub const UNPIN_HINT: &str =
    "Lets this material go: the graph shows only what the search finds again.";

/// "Your setting": the section, its name (the column head has the title)
/// and its card (spec Part 9).
pub const SETTING_TITLE: &str = "Your setting";
pub const SETTING_NAME: &str = "Your setting on this machine";
pub const SETTING_HINT: &str = "The values that worked for you last time on this machine. FlatCraft keeps them until a cut with them goes wrong.";
/// The line under the values: the day of the cut it came from.
pub fn setting_from(day: &str) -> String {
    format!("From your cut of {day}.")
}

/// "FlatCraft suggests": the section and its card (spec Part 9).
pub const SUGGESTS_TITLE: &str = "FlatCraft suggests";
pub const SUGGESTION_HINT: &str = "What FlatCraft would pick from all it knows: your cuts, reports and the starting guess.\nA little on the gentle side, because a re-cut is cheaper than a sliced backing sheet.";
/// The range line and its card.
pub fn range(lo: &str, hi: &str) -> String {
    if lo == hi {
        return format!("Works at about {lo}.");
    }
    format!("Works from about {lo} to {hi}.")
}
pub const NO_RANGE: &str = "No working range yet: the cuts do not agree.";
pub const NO_RANGE_YET: &str = "No working range yet: too few cuts so far.";
pub const RANGE_HINT: &str = "The forces that should cut it cleanly, from what FlatCraft knows. Inside it, lower is gentler on the backing sheet and the blade.";
/// The confidence line: "Dialled in · 12 cuts, 5 yours".
pub fn confidence(word: &str, cuts: usize, yours: usize) -> String {
    let n = if cuts == 1 { "cut" } else { "cuts" };
    format!("{word} · {cuts} {n}, {yours} yours")
}
/// The cards of the confidence words (spec Part 9 and the writer's).
pub const STARTING_GUESS_HINT: &str =
    "Nobody has rated a cut of this yet. Measure twice, cut once: start with a force ladder.";
pub const A_FEW_CUTS_HINT: &str =
    "Some cuts are in, but the range that works is still wide. One more ladder narrows it.";
pub const WELL_TESTED_HINT: &str =
    "Plenty of cuts agree. Trust the number, keep an eye on the blade.";
pub const DIALLED_IN_HINT: &str = "Your own cuts found both edges. This one is yours now.";
/// The machine has no numbers for this material.
pub const NO_SUGGESTION: &str =
    "FlatCraft has no numbers for this material on this machine yet. A force ladder finds them.";
/// The other pools: their lines and card.
pub const POOLS_HINT: &str = "Values for this material with another blade setting or another number of passes.\nThe job uses the values above unless its step sets the blade or the passes itself.";
/// "With blade 3: speed 5, force 6, A few cuts".
pub fn pool_line(what: &str, speed: &str, force: &str, word: &str) -> String {
    format!("{what}: speed {speed}, force {force}, {word}")
}
/// What sets a pool apart, for its line.
pub fn pool_what(depth: Option<u8>, passes: u32, depth_differs: bool) -> String {
    match (depth_differs, depth) {
        (true, Some(d)) => format!("With blade {d}"),
        (true, None) => "Without a blade setting".to_string(),
        (false, _) if passes == 1 => "With 1 pass".to_string(),
        (false, _) => format!("With {passes} passes"),
    }
}
/// The card of the line that says the person's cuts disagree.
pub const DISAGREE_HINT: &str = "Some of your cuts at the same force say different things. FlatCraft trusts each of them a little less.\nSomething changed between them: a blade, a roll, the mat.";

/// The buttons of the suggestion and their cards (spec Part 9).
pub const LOWER: &str = "Lower";
pub const STANDARD: &str = "Standard";
pub const HIGHER: &str = "Higher";
pub const LSH_HINT: &str = "Gentler, the suggestion, or firmer, all inside the range that works. Sets this step only.\nThey set your machine's own force numbers, even when Materials shows grams.";
pub const USE_THIS: &str = "Use this";
pub const USE_THIS_HINT: &str =
    "Try the suggestion for this step. If it works, it becomes your setting.";
/// What stands in Use this's place while the job cuts with the
/// suggestion (no setting of your own yet), and its card.
pub const IN_USE: &str = "In use";
pub const IN_USE_HINT: &str = "The step cuts with this suggestion now. Rate a cut that worked and it becomes your setting.\nYou have no setting of your own for this material on this machine yet.";

/// The actions and their cards.
pub const ACTIONS_TITLE: &str = "Actions";
pub const ACTIONS_HINT: &str = "What you can do with this material: put it into your job, save a setting, cut a test, or keep your own copy.";
pub const USE_IN_JOB: &str = "Use this material";
pub const USE_IN_JOB_HINT: &str = "Puts this material on the step named at the top. Its values follow: your setting, else the suggestion. One step to undo.";
pub const USE_IN_JOB_ALREADY: &str = "The step named at the top has this material already.";
pub const SAVE_SETTING: &str = "Save as my setting";
pub const SAVE_SETTING_HINT: &str = "Know a good setting already? Save it and FlatCraft uses it every time on this machine. No test cut needed.";
pub const LADDER: &str = "Cut a force ladder";
pub const LADDER_HINT: &str = "A row of small squares, each pressing a little harder. Rate them and FlatCraft learns which forces cut this material.\nTen minutes now saves a roll later.";
pub const NARROW: &str = "Narrow it down";
pub const NARROW_HINT: &str =
    "One more ladder with smaller steps around the edge that is still fuzzy.";
/// [`LADDER`] and [`NARROW`] while the mat has no room for the ladder.
pub const LADDER_NEW: &str = "Ladder in a new project";
pub const LADDER_NEW_HINT: &str = "Puts the force ladder into a new project, as this mat has no free spot. Nothing is cut before you press Send there.\nThe ladder is a row of small squares, each pressing a little harder. It has the same machine, mat and material. Load a spare piece there, then press Send. Your design stays open in its tab.";
pub const NARROW_NEW: &str = "Narrow it in a new project";
pub const NARROW_NEW_HINT: &str = "Puts one more ladder into a new project, as this mat has no free spot. Nothing is cut before you press Send there.\nIts steps are smaller, around the fuzzy edge. It has the same machine, mat and material. Load a spare piece there, then press Send. Your design stays open in its tab.";

/// At the end of a ladder's card, when it uses another blade than the numbers
/// beside it are for.
pub fn ladder_uses(card: &str, blade: &str) -> String {
    crate::ui::groups::with_note(
        card,
        &format!(" It uses the {blade}, the one picked for your step."),
    )
}

/// The force ladder's button for where it can go; `why` dims it.
pub fn ladder_button(room: TestRoom, why: Option<&str>) -> HintButton<'_> {
    either(
        room,
        why,
        (LADDER, LADDER_HINT),
        (LADDER_NEW, LADDER_NEW_HINT),
    )
}

/// "Narrow it down"'s button, the same way.
pub fn narrow_button(room: TestRoom, why: Option<&str>) -> HintButton<'_> {
    either(
        room,
        why,
        (NARROW, NARROW_HINT),
        (NARROW_NEW, NARROW_NEW_HINT),
    )
}

fn either<'a>(
    room: TestRoom,
    why: Option<&'a str>,
    here: (&'a str, &'a str),
    new: (&'a str, &'a str),
) -> HintButton<'a> {
    let button = |(label, card)| HintButton { label, card, why };
    super::super::materials::test_button(room, button(here), button(new))
}
pub const ADD_RESULT: &str = "Add a result...";
pub const ADD_RESULT_HINT: &str =
    "Write down a cut you made on your machine with another app. It counts as your own experience.";
pub const COPY: &str = "Make my own copy";
pub const COPY_HINT: &str = "Makes a material of your own from this one, to change its facts.\nIt borrows FlatCraft's numbers from the original until your own cuts say more.";
pub const EDIT: &str = "Edit...";
pub const EDIT_HINT: &str = "Changes the name, brand, type or facts of your material.";
pub const DELETE: &str = "Delete...";
pub const DELETE_HINT: &str = "Removes your material. FlatCraft asks first and names what projects that use it switch to. Your cuts stay in your log.";
pub const LINK: &str = "Link to...";
pub const LINK_HINT: &str = "Ties your material to the built-in one that is the same roll. Your cuts then count for it, and your notes stay.";
/// Why Link to... is dimmed: no built-in product of its type.
pub const LINK_NO_MATCH: &str =
    "No built-in product of this type yet, so there is nothing to link to.";
pub const LINK_BUILT_IN: &str =
    "Only your own products link to a built-in one, and this one is built in already.";
pub const LINK_NEW_KIND: &str = "A new kind of material has no built-in product to link to.";
pub const UNLINK: &str = "Unlink";
pub const UNLINK_HINT: &str = "Ends the link: your material and its cuts stand on their own again, and this built-in one forgets them.";
/// The line of an own product linked to the shipped one shown.
pub fn linked(name: &str) -> String {
    format!("Your copy {name} is linked to this one.")
}
/// The accessible name of the Unlink button of one linked copy.
pub fn unlink_name(name: &str) -> String {
    format!("Unlink {name}")
}

/// Why the job's actions are dimmed: the person came from Home, or the
/// step or the machine is another one (F11).
pub const NO_DOCUMENT: &str =
    "Open a project first: these set the values of the job you are working on.";
pub fn other_material(name: &str) -> String {
    format!("The step named at the top cuts {name}. Press Use this material first.")
}
/// Which blade the numbers are for, on a machine with several.
pub fn for_blade(name: &str) -> String {
    format!("Numbers for the {name}")
}
pub const FOR_BLADE_TITLE: &str = "Which blade";
pub const FOR_BLADE_HINT: &str = "Every blade needs its own force, so these numbers are for one blade.\nIt is the one this material was last cut well with, else the one that was last in the machine. A step with Automatic as its blade cuts with it. Pick another blade for a step in Prepare.";
pub fn other_blade(shown: &str, step: &str) -> String {
    format!(
        "These numbers are for the {shown}, and this step cuts with the {step}. The force of one blade does not fit another. The Job card in Prepare shows the numbers of the {step}."
    )
}
pub fn other_machine(machine: &str, job_machine: &str) -> String {
    format!(
        "These numbers are for {machine}, but your job cuts on {job_machine}. Pick {machine} under Machine in Prepare first, or pick {job_machine} in the toolbar."
    )
}
/// Why "Narrow it down" is dimmed, for each reason of the engine.
pub const NARROW_NO_MACHINE: &str = "FlatCraft has no force numbers for this machine, so there is no edge to narrow. Pick a machine FlatCraft cuts with.";
pub const NARROW_NO_DATA: &str = "FlatCraft has no values for this material yet, so there is no edge to narrow. Cut and rate a force ladder first.";
pub const NARROW_NO_LADDER: &str =
    "Cut and rate a force ladder first. Then FlatCraft knows which edge is still fuzzy.";
pub const NARROW_RANGE_NARROW: &str =
    "The range is already narrow: FlatCraft knows where this material cuts.";
pub const NARROW_EDGE_DONE: &str = "You already narrowed this edge with a ladder of the smallest steps. Rated cuts sharpen it from here.";

/// The facts and their cards.
pub const FACTS_TITLE: &str = "Facts";
pub const FACTS_HINT: &str = "What the material is: how thick, whether it sits on a backing sheet, how sticky the mat should be.\nFlatCraft uses these for the cut and its hints.";
pub const FACT_CUT: &str = "Cut";
pub const FACT_CUT_HINT: &str =
    "How deep a cut goes: a kiss cut stops at the backing sheet, a through cut goes all the way.";
pub const KISS: &str = "Kiss cut";
pub const THROUGH: &str = "Through cut";
pub const FACT_GRAMMAGE: &str = "Grammage";
pub const FACT_GRAMMAGE_HINT: &str = "How heavy the paper or card is, in grams per square metre (gsm). Heavier card is stiffer and wants more force.";
pub const FACT_OVERCUT: &str = "Overcut";
pub const FACT_OVERCUT_HINT: &str = "How far the blade runs past the start of a closed shape, so the first corner comes free. In millimetres.";
pub const FACT_FROM_BACK: &str = "Cut from the back";
pub const FACT_FROM_BACK_HINT: &str = "Iron-on is cut from the back, shiny side down, so FlatCraft asks how to mirror the design before it cuts.";

/// The tips.
pub const TIPS_TITLE: &str = "Tips";
pub const TIPS_NAME: &str = "Tips for this material";
pub const TIPS_HINT: &str = "What makers learned about this material, in a few words.";
pub const NO_TIPS: &str = "No tips for this one yet. Your notes below are the place for your own.";

/// The notes.
pub const NOTES_TITLE: &str = "Your notes";
/// The field's accessible name.
pub const NOTES_FIELD: &str = "Your notes on this material";
pub const NOTES_HINT: &str = "Your own notes on this material: where you bought it, what worked. Only you see them. They are saved when you leave the field.";

/// The cuts.
pub fn cuts_title(n: usize) -> String {
    format!("Cuts ({n})")
}
pub const CUTS_HINT: &str = "Every rated cut FlatCraft uses for this material on the machine picked in the toolbar.\nYours come first, then the reports that came with FlatCraft. Cuts from other machines are here too. The hidden ones wait folded at the end.";
pub const NO_CUTS: &str = "No cuts here yet. Every legend starts with a test cut.";
/// The fold of the hidden cuts: "3 hidden".
pub fn hidden(n: usize) -> String {
    format!("{n} hidden")
}
pub const HIDDEN_HINT: &str = "Cuts you left out of the suggestion. They still show in the number above. Put one back to let it shape the suggestion again.";
/// The card of one cut's line.
/// The card title of a cut's line.
pub const CUT_TITLE: &str = "Rated cut";
pub const CUT_HINT: &str =
    "One rated cut: who cut it, when, how it went and its values in that machine's numbers.";
/// The buttons of a cut and their cards.
pub const LEAVE_OUT: &str = "Do not count this cut";
pub const LEAVE_OUT_HINT: &str = "Leaves this cut of yours out of FlatCraft's suggestion, for a cut that went wrong for another reason.\nIt stays in your log and in the number above.";
pub const PUT_BACK: &str = "Count this cut again";
pub const PUT_BACK_HINT: &str = "Lets this cut of yours shape the suggestion again.";
pub const HIDE_POINT: &str = "Hide this point";
pub const HIDE_POINT_HINT: &str = "Leaves this report's cut out of the suggestion, when it does not match what you see. It still shows in the number above.";
pub const SHOW_POINT: &str = "Show this point";
pub const SHOW_POINT_HINT: &str = "Lets this report's cut shape the suggestion again.";
pub const DELETE_RESULT: &str = "Delete this result";
pub const DELETE_RESULT_HINT: &str = "Deletes this result you added or saved, for a typo or a wrong roll. Deleting the one your setting came from ends the setting.";
/// Why a worked ladder square cannot become the setting.
pub fn cut_elsewhere(machine: &str) -> String {
    format!(
        "This square was cut on {machine}. Pick {machine} in the toolbar to save it as your setting there."
    )
}
pub const CUT_OTHER_BLADE: &str = "This square was cut with another blade than the one in the machine now. Your setting is for the blade in the machine: cut a new ladder with it.";
/// [`CUT_OTHER_BLADE`] on a machine with several blades.
pub fn cut_other_blade(name: &str) -> String {
    format!(
        "This square was cut with another blade than the {name}. Your setting here is for the {name}: cut a new ladder with it."
    )
}
pub const CUT_OLD_BLADE: &str = "This square was cut before you put in a new blade. A new blade cuts deeper: cut a new ladder to find its setting.";
pub const SAVE_CUT_HINT: &str =
    "This square worked: make its values your setting on this machine. No other test cut needed.";

/// The notices after an action.
pub fn saved_setting(name: &str) -> String {
    format!("Saved as your setting for {name}. FlatCraft uses it every time on this machine.")
}
pub fn ladder_project(name: &str) -> String {
    format!("This project is a force ladder for {name}. Cut it, then rate the squares.")
}
pub fn ladder_added(name: &str) -> String {
    format!(
        "A force ladder for {name} is the last step of the job now. Cut it, then rate the squares."
    )
}

/// The card of the dimmed "Narrow it down" for each reason of the engine.
pub fn narrow_why(why: flatcraft_engine::materials::NarrowWhy) -> &'static str {
    use flatcraft_engine::materials::NarrowWhy;
    match why {
        NarrowWhy::NoMachine => NARROW_NO_MACHINE,
        NarrowWhy::NoData => NARROW_NO_DATA,
        NarrowWhy::NoRatedLadder => NARROW_NO_LADDER,
        NarrowWhy::RangeNarrow => NARROW_RANGE_NARROW,
        NarrowWhy::EdgeNarrowed => NARROW_EDGE_DONE,
    }
}

/// A month of the cut log ("2026-12") for people: "Dec 2026". Anything
/// else shows as it is.
pub fn month(ym: &str) -> String {
    const NAMES: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = ym.splitn(2, '-');
    let year = parts
        .next()
        .filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()));
    let m = parts.next().and_then(|m| m.parse::<usize>().ok());
    match (year, m) {
        (Some(y), Some(m)) if (1..=12).contains(&m) => format!("{} {y}", NAMES[m - 1]),
        _ => ym.to_string(),
    }
}

/// How a rated cut went, in words: "worked", "too shallow".
pub fn result_word(r: flatcraft_materials::record::CutResult) -> &'static str {
    use flatcraft_materials::record::CutResult;
    match r {
        CutResult::Worked => "worked",
        CutResult::TooShallow => "too shallow",
        CutResult::TooDeep => "too deep",
        CutResult::Other => "something else",
    }
}

/// A day of the cut log ("2026-12-03") for people: "3 Dec 2026".
/// Anything else shows as it is.
pub fn day_words(ymd: &str) -> String {
    let (Some(ym), Some(d)) = (ymd.get(..7), ymd.get(8..10)) else {
        return ymd.to_string();
    };
    let month = month(ym);
    match d.parse::<u8>() {
        Ok(d) if month != ym && ymd.len() == 10 && (1..=31).contains(&d) => format!("{d} {month}"),
        _ => ymd.to_string(),
    }
}

// ---------------------------------------------------------------- graph

/// The graph's button that shows everything again.
pub const FIT_ALL: &str = "Fit all";
pub const FIT_ALL_HINT: &str = "Zooms and moves the graph so every area and every dot fits in again. Lost in space? This is the way home.";
/// The graph itself: its accessible name, its card title and card.
pub const PLOT_NAME: &str = "Materials graph";
pub const PLOT_TITLE: &str = "Graph";
pub const PLOT_HINT: &str = "Speed runs across, force goes up in grams. Each shaded area is where one type of material cuts on this machine.\nScroll or pinch to zoom, drag empty space to move around. Click an area or a mark to see its material on the right; right-click the mark of a cut for what you can do with it.";
/// The card of a type's area.
pub fn envelope_hint(machine: &str) -> String {
    let machine = crate::ui::groups::kept(machine);
    format!(
        "Where this type and its products cut on {machine}.\nIt comes from the forces that work and the speeds of the cuts. A click shows the type on the right."
    )
}
/// The axes: titles and cards.
pub const AXIS_SPEED: &str = "Speed (mm/s)";
pub const AXIS_SPEED_HINT: &str = "How fast the blade moves, in millimetres per second (mm/s). Slower cuts cleaner in thick or soft material.";
pub const AXIS_FORCE: &str = "Force (g)";
pub const AXIS_FORCE_HINT: &str = "How hard the blade presses, in grams (g).\nThe steps up multiply instead of add, so thin paper and thick card both fit on one graph.";
/// "Cameo 2 force": the machine's own numbers on the right.
pub fn axis_machine_force(short: &str, word: &str) -> String {
    format!("{short} {word}")
}
pub fn axis_machine_force_hint(short: &str, word: &str) -> String {
    format!(
        "The same {word} in the {short}'s own numbers, the ones the job sets. Switch Units to g and mm/s to hide them and compare machines."
    )
}
/// "Cameo 2 speed": the machine's own numbers on the top.
pub fn axis_machine_speed(short: &str) -> String {
    format!("{short} speed")
}
pub fn axis_machine_speed_hint(short: &str) -> String {
    format!("The same speed in the {short}'s own numbers, the ones the job sets.")
}
/// The values in a mark's label: the machine's numbers with its word for
/// force ("speed 5, force 10"), or grams and mm/s ("about 50 mm/s, 70 g").
pub fn machine_values(speed: u8, word: &str, force: u8) -> String {
    format!("speed {speed}, {word} {force}")
}
pub fn physical_values(mm_s: f64, grams: f64) -> String {
    format!("about {mm_s:.0} mm/s, {grams:.0} g")
}
/// The labels of the marks.
pub fn start_here(values: &str, confidence: &str) -> String {
    format!("Start here: {values} · {confidence}")
}
pub fn your_setting_mark(values: &str) -> String {
    format!("Your setting: {values}")
}
pub fn start_value(values: &str) -> String {
    format!("Start value: {values}")
}
/// The line under an empty graph's corner: cuts that have no place on it.
pub fn unplaced(n: usize) -> String {
    let (cuts, are) = if n == 1 {
        ("cut is", "It is")
    } else {
        ("cuts are", "They are")
    };
    format!("{n} {cuts} not on the graph. {are} in Cuts on the right.")
}
pub const UNPLACED_HINT: &str = "Some cuts have no spot on the graph. The Cuts list on the right has them all.\nA cut rated something else is not about force, and a cut from another machine without its speed in mm/s has no place across.";
/// The cards of the marks that are not cuts.
pub const START_HERE_TITLE: &str = "Start here";
pub const START_HERE_HINT: &str = "FlatCraft's suggestion for your next cut, from every rated cut it knows. The ring with a dot is the bullseye.";
pub const START_VALUE_TITLE: &str = "Start value";
pub const START_VALUE_HINT: &str = "The value that came with this material for this machine: where FlatCraft starts before any cut is rated.";
/// More words on a dimmed cut's card.
pub const POINT_OTHER_POOL: &str =
    "Dimmed: cut with another blade setting or another number of passes than the suggestion.";
pub const POINT_HIDDEN: &str =
    "Dimmed: left out of the suggestion. Right-click to let it count again.";
/// The legend: what each mark means.
pub const LEGEND_WORKED: &str = "Worked";
pub const LEGEND_WORKED_HINT: &str =
    "A round mark is a cut that went right: through the material, not into the backing.";
pub const LEGEND_SHALLOW: &str = "Too shallow";
pub const LEGEND_SHALLOW_HINT: &str =
    "A cut that did not go through. The triangle points up: this one wanted more force.";
pub const LEGEND_DEEP: &str = "Too deep";
pub const LEGEND_DEEP_HINT: &str = "A cut that went into the backing or the mat. The triangle points down: this one wanted less force.";
pub const LEGEND_OWN: &str = "Yours";
pub const LEGEND_OWN_HINT: &str = "Filled marks are your own cuts.";
pub const LEGEND_REPORT: &str = "Report";
pub const LEGEND_REPORT_HINT: &str = "Outlined marks are cut reports that came with FlatCraft, from the same machine model as yours.";
pub const LEGEND_TRANSLATED: &str = "Other machine";
pub const LEGEND_TRANSLATED_HINT: &str = "Small dashed marks were cut on another machine model. Their force came over through grams, so they count a little less.";
pub const LEGEND_DIM: &str = "Dimmed";
pub const LEGEND_DIM_HINT: &str = "Grey marks do not shape the suggestion: cut with another blade setting or number of passes, or left out by you.";

// ------------------------------------------------- forms (own materials)

/// The titles of the New material and Edit forms.
pub const NEW_TITLE: &str = "New material";
pub const EDIT_TITLE: &str = "Edit material";
pub const FORM_NAME: &str = "Name";
pub const FORM_NAME_HINT: &str = "What you call this material, like the name on the roll or the box. It shows in every material list.";
pub const FORM_BRAND: &str = "Brand (optional)";
pub const FORM_BRAND_HINT: &str =
    "Who makes it, like ORAFOL or Siser. Leave it empty for a material without a brand.";
/// Why the brand is dimmed for a new kind.
pub const FORM_BRAND_NEW_KIND: &str =
    "A new kind of material has no brand. Untick the new kind to give it one.";
/// The type combo (its card is the engine's `PICK_A_TYPE`).
pub const FORM_TYPE: &str = "Closest type";
pub const FORM_TYPE_PICK: &str = "Pick a type";
/// Added to the type's card when a product is edited.
pub const FORM_TYPE_EDIT_HINT: &str = "Another type ends its tie to the material it was copied from, and any link to a built-in product.";
/// Why the type is dimmed when a new kind is edited.
pub const FORM_TYPE_OWN_WHY: &str =
    "A new kind is a type of its own. Change its facts below instead.";
pub const FORM_THICKNESS: &str = "Thickness (\u{b5}m)";
pub const FORM_GRAMMAGE: &str = "Grammage (gsm)";
/// Added to the thickness or grammage card.
pub const FORM_MEASURE_HINT: &str =
    "Write one number, or a range like 70-90. Leave it as it is to keep it.";
pub const FORM_CUT: &str = "Cut";
pub const FORM_BACKING: &str = "On a backing sheet";
pub const FORM_BACKING_HINT: &str = "Tick it when the material sits on a backing sheet, like adhesive vinyl.\nWithout one, FlatCraft warns about small pieces that would fall out, and its help for a bad cut takes it into account. How deep it cuts is the Cut field above.";
pub const FORM_MAT_TACK: &str = "Mat tack";
pub const FORM_MAT_TACK_HINT: &str = "How sticky the cutting mat should be: light for thin paper, standard for most things, strong for stiff card that would shift.";
pub const FORM_OVERCUT: &str = "Overcut (mm)";
pub const FORM_FROM_BACK: &str = "Cut from the back";
/// The same word as the plotter preset's box (Machines, Presets).
pub const FORM_STEADY: &str = "Steady feed";
/// Added to the Steady feed card.
pub const FORM_STEADY_HINT: &str = "FlatCraft sends it on the Cameo 1, Cameo 2 and Portrait 1. Like a good bassline, you notice it most on the long runs.";
pub const FORM_NEW_KIND: &str = "This is a new kind of material, not a brand product";
pub const FORM_NEW_KIND_HINT: &str = "Tick it for a material that is no brand product, like a paper you make yourself.\nIt becomes a type of its own and starts from the closest type's values.";
pub const FORM_SAVE: &str = "Save material";
pub const FORM_SAVE_HINT: &str = "Saves your material. It shows in the list with the yours badge, and FlatCraft keeps it in your own folder.";
pub const FORM_CANCEL: &str = "Cancel";
pub const FORM_CANCEL_HINT: &str = "Closes this form and changes nothing.";

/// A number field that holds no whole number.
pub fn whole_number(what: &str, example: &str) -> String {
    format!("Write the {what} as a whole number, like {example}.")
}
/// A number field that holds no number.
pub fn decimal(what: &str, example: &str) -> String {
    format!("Write the {what} as a number, like {example}.")
}
/// A thickness or grammage that is no number and no range.
pub fn band_format(what: &str) -> String {
    format!("Write the {what} as one number, like 80, or as a range, like 70-90.")
}

/// The delete question.
pub fn delete_title(name: &str) -> String {
    format!("Delete {name}?")
}
pub fn delete_body(fallback: &str) -> String {
    format!("Projects that use it switch to {fallback}. Your cuts stay in your log.")
}
/// Who uses it now; `None` when nothing does.
pub fn delete_users(projects: usize, cuts: usize) -> Option<String> {
    let p = match projects {
        0 => None,
        1 => Some("1 open project".to_string()),
        n => Some(format!("{n} open projects")),
    };
    let c = match cuts {
        0 => None,
        1 => Some("1 of your cuts".to_string()),
        n => Some(format!("{n} of your cuts")),
    };
    let both = match (p, c) {
        (None, None) => return None,
        (Some(p), None) => p,
        (None, Some(c)) => c,
        (Some(p), Some(c)) => format!("{p} and {c}"),
    };
    Some(format!("Used by {both} now."))
}
pub const DELETE_CONFIRM: &str = "Delete";
pub const DELETE_CONFIRM_HINT: &str = "Deletes your material for good. Projects that use it switch as the question says, and your cuts stay in your log.";
pub const KEEP: &str = "Keep it";
pub const KEEP_HINT: &str = "Keeps your material as it is.";

/// The link form.
pub const LINK_TITLE: &str = "Link to a built-in product";
pub const LINK_BODY: &str = "Pick the built-in product that is the same roll as yours. Your cuts then count for it, and your notes stay.";
pub const LINK_FIELD: &str = "Built-in product";
pub const LINK_FIELD_HINT: &str = "The built-in products of your material's type. The one that matches its brand and name comes first.";
pub const LINK_CONFIRM: &str = "Link";
pub const LINK_CONFIRM_HINT: &str = "Links your material to the product picked. It leaves the list and shows on that product, where Unlink ends the link again.";
pub const LINK_PICK: &str = "Pick a product";
pub const LINK_PICK_FIRST: &str = "Pick the built-in product first.";
/// The offer on an own product that a built-in one matches (spec Part 9).
pub fn link_offer(name: &str) -> String {
    format!(
        "Good news: {name} is now in the database. Link yours to it? Your cuts then count for it, and your notes stay."
    )
}
pub const LINK_YOURS: &str = "Link yours";
pub const LINK_YOURS_HINT: &str = "Links your material to the built-in product named above, in one click. Unlink on that product ends it again.";

/// The Add a result form.
pub const ADD_TITLE: &str = "Add a result";
/// Why Add a result... is dimmed.
pub const ADD_NO_MACHINE: &str =
    "Add a result needs one of your machines that FlatCraft drives. Add one in Machines.";
pub const ADD_MATERIAL: &str = "Material";
pub const ADD_MATERIAL_HINT: &str =
    "The material you cut: the one picked in the list. Pick another one there first.";
pub const ADD_MACHINE: &str = "Cut on";
pub const ADD_MACHINE_HINT: &str = "The machine you cut it on. Only your machines that FlatCraft drives are here: it knows what their numbers mean.";
pub const ADD_BLADE: &str = "Blade";
pub const ADD_BLADE_HINT: &str = "The blade you cut with. Every blade needs its own force, so the result counts for this one only.";
pub const ADD_DEPTH: &str = "Blade depth";
pub const ADD_DEPTH_HINT: &str = "The number on the blade's cap that you set for this cut: how far the blade sticks out.\nLeave it empty if you did not set one.";
/// Why the blade depth is dimmed: the machine's blade sets it itself.
pub fn depth_auto(blade: &str) -> String {
    format!("The {blade} has no numbered cap, so there is nothing to write here.")
}
pub const ADD_SPEED: &str = "Speed";
pub const ADD_SPEED_HINT: &str =
    "The speed you set for the cut, in the machine's own numbers, as the other app shows them.";
pub const ADD_FORCE: &str = "Force";
pub const ADD_FORCE_HINT: &str =
    "The force you set for the cut, in the machine's own numbers, as the other app shows them.";
pub const ADD_PASSES: &str = "Passes";
pub const ADD_PASSES_HINT: &str = "How many times the blade went over each line.";
/// The two questions (spec Part 5b).
pub const THROUGH_Q: &str = "Did it cut through the material?";
pub const THROUGH_Q_HINT: &str = "Look at the cut lines: pick whether the blade went all the way through the material, only in places, or not at all.";
pub const THROUGH_YES: &str = "Yes, all the way";
pub const THROUGH_PLACES: &str = "Only in places";
pub const THROUGH_NO: &str = "No";
pub const BACKING_Q: &str = "Is the backing sheet cut or marked?";
/// The second question for a through cut, which has no backing.
pub const MAT_Q: &str = "Is the mat cut or marked?";
pub const BACKING_Q_HINT: &str =
    "Turn it over: a faint line is fine, a cut or a deep score means the blade pressed too hard.";
pub const MAT_Q_HINT: &str = "Look at the mat under the cut lines: a faint line is fine, a cut or a deep score means the blade pressed too hard.";
pub const BACKING_NO: &str = "No, or a faint line";
pub const BACKING_YES: &str = "Yes, cut or deeply scored";
/// Why the second question is dimmed.
pub const BACKING_NOT_ASKED: &str =
    "The cut did not go through, so it could not reach what is under it.";
pub const ADD_MONTH: &str = "Month";
pub const ADD_MONTH_HINT: &str =
    "When you cut it, as year and month, like 2026-12. The month is all FlatCraft keeps.";
pub const ALSO_SETTING: &str = "Also save as my setting";
pub const ALSO_SETTING_HINT: &str = "Makes these values your setting on this machine as well, so jobs use them. Only for a cut that worked.";
pub const ADD_CONFIRM: &str = "Add";
pub const ADD_CONFIRM_HINT: &str =
    "Writes the result into your cut log. FlatCraft counts it as one of your own cuts.";
/// Why Add is dimmed.
pub const ANSWER_FIRST: &str =
    "Answer how the cut went first: whether it went through, and whether what is under it is cut.";
/// The notice after Add.
pub const ADDED: &str = "Saved. FlatCraft will remember.";
