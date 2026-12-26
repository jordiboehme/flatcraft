//! What the notes of the examples and their cards say about each other, the
//! drawing and the app.

use flatcraft::ui::cut_bar;
use flatcraft_core::document::Mirror;

use super::*;

fn notes_of(id: &str) -> String {
    let (_dir, s) = open(id);
    s.lock().unwrap().doc().document.notes.clone()
}

/// The files of the cards in the row with the pens.
fn pen_files() -> impl Iterator<Item = &'static cards::File> {
    cards::ROWS[1].samples.iter().flat_map(|x| x.files)
}

/// Select all takes only the active step, and Angle turns each group about
/// its own middle: both together take a drawing with two pens to pieces. So
/// no notes tell people to turn a whole drawing.
#[test]
fn no_notes_turn_a_whole_drawing() {
    for design in designs() {
        let notes = notes_of(design.id);
        for line in notes.to_lowercase().lines() {
            let turns = ["turned", "rotate", "angle to"];
            let whole = ["select all", "drawing", "lies turned"];
            let bad =
                turns.iter().any(|w| line.contains(w)) && whole.iter().any(|w| line.contains(w));
            assert!(!bad, "{}: {line}", design.id);
        }
    }
    for file in pen_files() {
        let (narrow, notes) = (file.id.ends_with("-a4"), notes_of(file.id));
        let other = "Is your plotter 8 inches wide? Use the A4 version of this example.";
        assert_eq!(notes.lines().any(|l| l == other), !narrow, "{}", file.id);
    }
}

/// Nobody has timed a drawing, so the notes give no time of their own, and
/// all say the same about the one FlatCraft shows.
#[test]
fn the_notes_of_the_drawings_say_the_same_about_the_time() {
    for file in pen_files() {
        let notes = notes_of(file.id);
        assert!(
            notes.contains("It can take longer than FlatCraft shows: that time is an estimate, without the change of the pens."),
            "{}",
            file.id
        );
        assert!(
            !notes.contains("hour") && !notes.contains("minute"),
            "{}",
            file.id
        );
    }
}

/// Every sample has notes, and a text that points to them says where they
/// are.
#[test]
fn the_cards_say_where_the_notes_are() {
    const PLACE: &str = "They are under Notes, below the Objects list.";
    for design in designs() {
        assert!(notes_of(design.id).len() > 200, "{} has notes", design.id);
    }
    let rows = cards::ROWS.iter().map(|r| (r.title, r.hint));
    let about = cards::all().map(|x| (x.title, x.about));
    let mut pointing = 0;
    for (title, text) in rows.chain(about) {
        if text.contains("notes") {
            pointing += 1;
            assert!(text.contains(PLACE), "{title}: {text}");
        }
    }
    assert_eq!(pointing, 3);

    // The place in the window: under the rows of the Objects panel.
    let (dir, s) = open("maker-quotes");
    let mut h = harness_sized(&dir, s, [1400.0, 1000.0], 4, |a| a);
    common::to_layout(&mut h);
    h.run_plan();
    let list = h.get_by_role_and_label(Role::Button, "Laura Kampf").rect();
    let notes = h.get_by_role_and_label(Role::Button, "Notes").rect();
    assert!(notes.top() > list.bottom() && notes.left() < list.right());
}

/// The rows of a figure in the Objects list, each with an eye of its own:
/// the figure, its red part and, for some, the heading.
#[test]
fn a_figure_of_the_solar_system_has_more_than_one_eye() {
    for sheet in Sheet::ALL {
        let id = sheet.file("solar-system");
        let (_dir, s) = open(&id);
        let st = s.lock().unwrap();
        let doc = &st.doc().document;
        let mut rows: Vec<&str> = doc.groups.iter().map(|g| g.name.as_str()).collect();
        let alone = doc.objects.iter().filter(|o| o.parent.is_none());
        rows.extend(alone.map(|o| o.name.as_str()));
        rows.retain(|name| name.starts_with("Fig. "));
        let red = rows.iter().filter(|n| n.ends_with(", red")).count();
        let headings = rows.iter().filter(|n| n.len() == "Fig. 2.".len()).count();
        assert_eq!((rows.len(), red, headings), (16, 5, 3), "{id}: {rows:?}");
        assert!(
            doc.notes.contains("The red part of a figure and some headings, like Fig. 2., have an eye of their own."),
            "{id}"
        );
    }
}

/// The sheet says that only Fig. 7 has true sizes, and so do the notes.
#[test]
fn the_solar_system_and_its_notes_agree_on_the_sizes() {
    for sheet in Sheet::ALL {
        let (_dir, s) = open(&sheet.file("solar-system"));
        assert!(
            Drawn::of(&s)
                .words()
                .iter()
                .any(|w| w.contains("Only Fig. 7 shows true sizes."))
        );
        let notes = s.lock().unwrap().doc().document.notes.clone();
        for line in notes.lines().filter(|l| l.contains("Fig. ")) {
            let sizes = line.contains("size") && !line.contains("Fig. 7");
            assert!(!sizes, "{sheet:?}: {line}");
        }
    }
}

/// The notes call a part of the sheet by the name it has there.
#[test]
fn the_electronics_notes_use_the_name_on_the_sheet() {
    for sheet in Sheet::ALL {
        let (_dir, s) = open(&sheet.file("electronics-for-now-and-then"));
        let words = Drawn::of(&s).words();
        assert!(words.iter().any(|w| w.starts_with("Good to have")));
        let notes = s.lock().unwrap().doc().document.notes.clone();
        assert!(
            notes.contains("The colours under Good to have are"),
            "{sheet:?}"
        );
    }
}

/// Maker quotes: what the notes say under "Cut only some" and "Iron-on",
/// done in the window.
#[test]
fn the_steps_in_the_notes_of_the_maker_quotes_work() {
    const SMOOTH: &str = "Heat transfer vinyl (smooth)";
    let notes = notes_of("maker-quotes");
    for name in [
        "Objects list",
        "Prepare",
        "Material",
        SMOOTH,
        "Mirror",
        cut_bar::MIRROR_LAYOUT,
    ] {
        assert!(notes.contains(name), "no {name}");
    }
    let (dir, s) = open("maker-quotes");
    {
        let st = s.lock().unwrap();
        let objects = &st.doc().document.objects;
        assert_eq!(objects.len(), 13);
        assert!(
            objects
                .iter()
                .all(|o| o.text.is_none() && o.parent.is_none())
        );
    }
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1000.0], 4, |a| a);
    common::to_layout(&mut h);
    h.run_plan();
    let at = h
        .get_by_role_and_label(Role::Button, "Laura Kampf")
        .rect()
        .center();
    h.hover_at(at);
    h.run_plan();
    let eye = h.get_by_label("Hide Laura Kampf").rect().center();
    common::click_at(&mut h, eye);
    let cut = |s: &Session| {
        let st = s.lock().unwrap();
        let plan = flatcraft_engine::job::build(&st).unwrap().plan;
        let cut: std::collections::BTreeSet<u64> =
            plan.toolpaths.iter().map(|t| t.source.object.0).collect();
        cut.len()
    };
    assert_eq!(cut(&s), 12, "one name is left out");

    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_label("Material").click();
    h.run_plan();
    // It lies below the fold of the list.
    h.get_by_label(SMOOTH).scroll_to_me();
    h.run_plan();
    h.get_by_label(SMOOTH).click();
    h.run_plan();
    h.get_by_label(&cut_bar::mirror_name(cut_bar::MIRROR_LAYOUT))
        .click();
    h.run_plan();
    let st = s.lock().unwrap();
    let job = &st.doc().document.job;
    assert_eq!(job.primary().material_id, "heat-transfer-vinyl");
    assert_eq!(job.mirror, Some(Mirror::Layout));
}
