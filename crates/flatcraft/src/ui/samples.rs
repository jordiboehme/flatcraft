//! The samples on Home's Start page: what is bundled, and their cards in
//! two rows. The designs are original, made for FlatCraft, and lie under
//! MPL-2.0 in `assets/samples`.

use egui::accesskit::Role;
use egui::{Color32, Rect, Sense, Ui, Vec2, WidgetInfo};

use super::home::{self, Thumb};
use super::theme::Tokens;
use super::{Action, FlatCraftApp, card_row, groups, metrics};

/// One card: a design, in one file or in several to choose from.
pub struct Sample {
    /// The card title, also its accessible name.
    pub title: &'static str,
    /// The one sentence on the card.
    pub sentence: &'static str,
    /// What the hover card says about the design.
    pub about: &'static str,
    /// Its project files. The first is the one the card shows and opens;
    /// with more than one, the card has a button for each.
    pub files: &'static [File],
}

/// A project file built into the app.
pub struct File {
    /// The file name in `assets/samples`, without ".flatcraft".
    pub id: &'static str,
    /// Its button on a card with a choice; empty for an only file.
    pub choice: &'static str,
    /// What is only true for this one of the choice, for its hover card.
    pub extra: &'static str,
    /// How large the design is.
    pub size: &'static str,
    /// The sheet it is made for.
    pub sheet: &'static str,
    /// What else is needed.
    pub needs: &'static str,
    /// The project file.
    pub bytes: &'static [u8],
}

/// A row of cards.
pub struct Row {
    pub title: &'static str,
    /// The line beside the title: the title alone could mean projects that
    /// wait to be cut.
    pub note: &'static str,
    /// The hover card of the title.
    pub hint: &'static str,
    pub samples: &'static [Sample],
}

macro_rules! sample_bytes {
    ($id:literal) => {
        include_bytes!(concat!("../../../../assets/samples/", $id, ".flatcraft"))
    };
}

/// The rows, in order.
pub const ROWS: [Row; 2] = [
    Row {
        title: "To cut",
        note: "Samples for the blade. Each one opens as a copy.",
        hint: "Samples for the blade. Each one opens as a copy, so you can change all of it. The notes say what to do, step by step. They are under Notes, below the Objects list.",
        samples: TO_CUT,
    },
    Row {
        title: "To draw with a pen",
        note: "Samples for a pen in place of the blade. Each one opens as a copy.",
        hint: "Samples for a plotter with a pen in the holder in place of the blade. Nothing is cut. Each one opens as a copy, so you can change all of it. The notes say what to do, step by step. They are under Notes, below the Objects list.",
        samples: TO_DRAW,
    },
];

/// The samples for the blade, in order.
const TO_CUT: &[Sample] = &[
    Sample {
        title: "Make something",
        sentence: "Ringed planets, a rocket and a stencil headline - FlatCraft's best tricks on one mat. Ignition!",
        about: "Shows how things are done. The headline is a stencil: the letters fall out, and Auto bridges hold the middles of letters like O and A. The rocket gets a stand with a fold line, cut in short dashes so the card bends there. The frames of the sparkles are linked outlines (Offset). The stars are an Auto-copy group, which fills its frame with copies. The pen writes one line as Centre line, one stroke along the middle of each letter, and one in Handwriting.",
        files: &[File {
            id: "make-something",
            choice: "",
            extra: "",
            size: "269 x 272 mm, all parts together",
            sheet: "three of 12 x 12 inch",
            needs: "blue, orange and white card, a blade, a pen and glue",
            bytes: sample_bytes!("make-something"),
        }],
    },
    Sample {
        title: "Space stickers",
        sentence: "24 stickers from out there. One of the UFOs has your missing sock.",
        about: "Pixel aliens, planets, rockets and a cat in space. Each sticker is one piece with its details cut out, so you can peel it off with your fingers.",
        files: &[File {
            id: "space-stickers",
            choice: "",
            extra: "",
            size: "265 x 256 mm, all stickers together",
            sheet: "12 x 12 inch",
            needs: "one colour of vinyl",
            bytes: sample_bytes!("space-stickers"),
        }],
    },
    Sample {
        title: "Eat, sleep, make, repeat",
        sentence: "The maker's day for a tote bag or a T-shirt. FlatCraft mirrors the cut for you.",
        about: "Four lines of big letters for iron-on vinyl. This vinyl is cut from the back, so the cut has to be mirrored. On the mat you see the words the right way round, and FlatCraft flips only the cut.",
        files: &[File {
            id: "eat-sleep-make-repeat",
            choice: "",
            extra: "",
            size: "230 x 245 mm",
            sheet: "12 x 12 inch",
            needs: "one colour of iron-on vinyl, and an iron or a heat press",
            bytes: sample_bytes!("eat-sleep-make-repeat"),
        }],
    },
    Sample {
        title: "Tape labels",
        sentence: "Labels for tapes and cases. Rewinding with a pencil is still up to you.",
        about: "Labels for three audio cassettes, their cases and three VHS tapes. The titles are text, so you can type your own.",
        files: &[
            File {
                id: "tape-labels-vinyl",
                choice: "Vinyl",
                extra: "Stripes and words are cut out, so the tape shows through.",
                size: "284 x 290 mm, all labels together",
                sheet: "12 x 12 inch",
                needs: "one colour of vinyl, and transfer tape",
                bytes: sample_bytes!("tape-labels-vinyl"),
            },
            File {
                id: "tape-labels-paper",
                choice: "Paper and pen",
                extra: "Two pens draw the labels and the cards for the cases, then the blade cuts them.",
                size: "287 x 291 mm, all labels together",
                sheet: "two of A4 on their side, or of 12 x 12 inch",
                needs: "label paper, light card, a red and a blue pen, and a blade",
                bytes: sample_bytes!("tape-labels-paper"),
            },
        ],
    },
    Sample {
        title: "Disk labels",
        sentence: "Fresh labels for old floppy disks. I promise not to format anything.",
        about: "Nine labels for 3.5 inch disks, eight for 5 1/4 inch and eight tabs for the notch at the side. Two pens draw them, then the blade cuts them. The titles are text, so you can type your own.",
        files: &[File {
            id: "disk-labels",
            choice: "",
            extra: "",
            size: "291 x 291 mm, all labels together",
            sheet: "12 x 12 inch",
            needs: "label paper, a red and a blue pen, and a blade",
            bytes: sample_bytes!("disk-labels"),
        }],
    },
    Sample {
        title: "Workshop warning signs",
        sentence: "Hot, sharp, loud or still printing: tell people before they touch it. For a home workshop, not in place of certified signs.",
        about: "Nine signs, like hot surface, laser, ear protection and camera in use. The pictures are cut out, so they look best on a dark surface. You can type your name on the camera sign.",
        files: &[File {
            id: "workshop-warning-signs",
            choice: "",
            extra: "",
            size: "291 x 287 mm, all signs together",
            sheet: "12 x 12 inch",
            needs: "one colour of vinyl, and transfer tape, which keeps the parts together until they stick",
            bytes: sample_bytes!("workshop-warning-signs"),
        }],
    },
    Sample {
        title: "Kitchen jar labels",
        sentence: "Nine labels with pictures. Change the names to what is in your jars.",
        about: "Nine labels of 88 x 62 mm, each with a picture and a name. The names are text, so you can type your own.",
        files: &[File {
            id: "kitchen-jar-labels",
            choice: "",
            extra: "",
            size: "276 x 204 mm, all labels together",
            sheet: "12 x 12 inch",
            needs: "one colour of vinyl, and transfer tape, which keeps the parts together until they stick",
            bytes: sample_bytes!("kitchen-jar-labels"),
        }],
    },
    Sample {
        title: "Labels for parts boxes",
        sentence: "Every screw knows its place. Hold an M3 against the label to be sure.",
        about: "24 labels for drawers and boxes. The screws are drawn in their true size. The names are text, so you can type your own, and five labels have no name yet.",
        files: &[File {
            id: "labels-for-parts-boxes",
            choice: "",
            extra: "",
            size: "289 x 169 mm, all labels together",
            sheet: "12 x 12 inch",
            needs: "one colour of vinyl, and transfer tape, which keeps the parts together until they stick",
            bytes: sample_bytes!("labels-for-parts-boxes"),
        }],
    },
    Sample {
        title: "Folded paper star",
        sentence: "Sixteen leaves, some glue and a string. It looks like a lot more work than it is.",
        about: "Sixteen equal leaves make a star with 8 points, about 18 cm wide. The fold lines are cut as short dashes, so the paper folds there by itself. The notes say how to fold and glue it, step by step. They are under Notes, below the Objects list.",
        files: &[File {
            id: "folded-paper-star",
            choice: "",
            extra: "",
            size: "267 x 276 mm, nine leaves on a sheet",
            sheet: "two of 12 x 12 inch",
            needs: "paper of 100 to 120 g, a blade, a glue stick, thread and two paper clips",
            bytes: sample_bytes!("folded-paper-star"),
        }],
    },
    Sample {
        title: "Maker quotes",
        sentence: "Maker wisdom to stick on your toolbox, laptop or shirt. For iron-on, FlatCraft mirrors the cut for you.",
        about: "Seven stickers: solid letters inside a frame. Every line and gap is at least 1 mm wide, so they are easy to weed (to peel away the vinyl you don't want). Each name is its own object: use Skip on it to cut only the quote. For a shirt, pick heat transfer vinyl and choose Whole layout under Mirror in Prepare. Leave the design on the mat as it is: only the cut is flipped.",
        files: &[File {
            id: "maker-quotes",
            choice: "",
            extra: "",
            size: "277 x 273 mm, all stickers together",
            sheet: "12 x 12 inch",
            needs: "one colour of vinyl, and transfer tape",
            bytes: sample_bytes!("maker-quotes"),
        }],
    },
];

/// The samples for a pen, in order.
const TO_DRAW: &[Sample] = &[
    Sample {
        title: "The Isle of Kerf",
        sentence: "A treasure map drawn with a pen and labelled by hand. Change the names and it is your island.",
        about: "A map of an island that does not exist, with hills, a ship and a red X. The names are Handwriting, so you can write your own.",
        files: &[
            File {
                id: "isle-of-kerf-a4",
                choice: "A4",
                extra: "",
                size: "195 x 260 mm",
                sheet: "A4 or US Letter paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("isle-of-kerf-a4"),
            },
            File {
                id: "isle-of-kerf-a4-landscape",
                choice: "A4 landscape",
                extra: "",
                size: "260 x 195 mm",
                sheet: "A4 or US Letter paper, on its side",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("isle-of-kerf-a4-landscape"),
            },
            File {
                id: "isle-of-kerf",
                choice: "Large",
                extra: "",
                size: "280 x 280 mm",
                sheet: "12 x 12 inch paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("isle-of-kerf"),
            },
        ],
    },
    Sample {
        title: "The Solar System",
        sentence: "Eight planets, one star and a lot of nothing in between, drawn like a plate from an old science book.",
        about: "The Sun, eight planets, the Moon and two eclipses on one sheet.",
        files: &[
            File {
                id: "solar-system-a4",
                choice: "A4",
                extra: "",
                size: "195 x 260 mm",
                sheet: "A4 or US Letter paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("solar-system-a4"),
            },
            File {
                id: "solar-system-a4-landscape",
                choice: "A4 landscape",
                extra: "",
                size: "260 x 195 mm",
                sheet: "A4 or US Letter paper, on its side",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("solar-system-a4-landscape"),
            },
            File {
                id: "solar-system",
                choice: "Large",
                extra: "",
                size: "280 x 280 mm",
                sheet: "12 x 12 inch paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("solar-system"),
            },
        ],
    },
    Sample {
        title: "Screws, Nuts and Holes",
        sentence: "Lay your screw on it and read which drill and key it needs.",
        about: "Metric screws from M2 to M12 in true size, with their nuts, holes, drills and keys.",
        files: &[
            File {
                id: "screws-nuts-and-holes-a4",
                choice: "A4",
                extra: "",
                size: "195 x 260 mm",
                sheet: "A4 or US Letter paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("screws-nuts-and-holes-a4"),
            },
            File {
                id: "screws-nuts-and-holes-a4-landscape",
                choice: "A4 landscape",
                extra: "",
                size: "260 x 195 mm",
                sheet: "A4 or US Letter paper, on its side",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("screws-nuts-and-holes-a4-landscape"),
            },
            File {
                id: "screws-nuts-and-holes",
                choice: "Large",
                extra: "",
                size: "280 x 280 mm",
                sheet: "12 x 12 inch paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("screws-nuts-and-holes"),
            },
        ],
    },
    Sample {
        title: "Wood Screws and Wall Plugs",
        sentence: "Which hole, which bit and which plug, before the wall finds out.",
        about: "Wood screws from 3 to 6 mm with their pilot holes and bits, and the right wall plug for them.",
        files: &[
            File {
                id: "wood-screws-a4",
                choice: "A4",
                extra: "",
                size: "195 x 260 mm",
                sheet: "A4 or US Letter paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("wood-screws-a4"),
            },
            File {
                id: "wood-screws-a4-landscape",
                choice: "A4 landscape",
                extra: "",
                size: "260 x 195 mm",
                sheet: "A4 or US Letter paper, on its side",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("wood-screws-a4-landscape"),
            },
            File {
                id: "wood-screws",
                choice: "Large",
                extra: "",
                size: "280 x 280 mm",
                sheet: "12 x 12 inch paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("wood-screws"),
            },
        ],
    },
    Sample {
        title: "3D Printing",
        sentence: "Holes, gaps, walls and temperatures, so the first print fits.",
        about: "Holes for threaded inserts, gaps, walls and temperatures for a 3D printer with a 0.4 mm nozzle.",
        files: &[
            File {
                id: "3d-printing-a4",
                choice: "A4",
                extra: "",
                size: "195 x 260 mm",
                sheet: "A4 or US Letter paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("3d-printing-a4"),
            },
            File {
                id: "3d-printing-a4-landscape",
                choice: "A4 landscape",
                extra: "",
                size: "260 x 195 mm",
                sheet: "A4 or US Letter paper, on its side",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("3d-printing-a4-landscape"),
            },
            File {
                id: "3d-printing",
                choice: "Large",
                extra: "",
                size: "280 x 280 mm",
                sheet: "12 x 12 inch paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("3d-printing"),
            },
        ],
    },
    Sample {
        title: "The Cutting Plotter",
        sentence: "How the knife works and what a good test cut looks like.",
        about: "How the knife of a cutting plotter works, which blade fits, what a good test cut looks like and how a job goes.",
        files: &[
            File {
                id: "cutting-plotter-a4",
                choice: "A4",
                extra: "",
                size: "195 x 260 mm",
                sheet: "A4 or US Letter paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("cutting-plotter-a4"),
            },
            File {
                id: "cutting-plotter-a4-landscape",
                choice: "A4 landscape",
                extra: "",
                size: "260 x 195 mm",
                sheet: "A4 or US Letter paper, on its side",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("cutting-plotter-a4-landscape"),
            },
            File {
                id: "cutting-plotter",
                choice: "Large",
                extra: "",
                size: "280 x 280 mm",
                sheet: "12 x 12 inch paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("cutting-plotter"),
            },
        ],
    },
    Sample {
        title: "Stitches, Needles and Thread",
        sentence: "Eleven stitches in true size, and the needle that fits your cloth.",
        about: "Eleven stitches of a sewing machine in true size, the right needle for the cloth and the tension of the thread.",
        files: &[
            File {
                id: "stitches-needles-and-thread-a4",
                choice: "A4",
                extra: "",
                size: "195 x 260 mm",
                sheet: "A4 or US Letter paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("stitches-needles-and-thread-a4"),
            },
            File {
                id: "stitches-needles-and-thread-a4-landscape",
                choice: "A4 landscape",
                extra: "",
                size: "260 x 195 mm",
                sheet: "A4 or US Letter paper, on its side",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("stitches-needles-and-thread-a4-landscape"),
            },
            File {
                id: "stitches-needles-and-thread",
                choice: "Large",
                extra: "",
                size: "280 x 280 mm",
                sheet: "12 x 12 inch paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("stitches-needles-and-thread"),
            },
        ],
    },
    Sample {
        title: "Electronics for Now and Then",
        sentence: "Light up an LED, not the workshop.",
        about: "The LED and its resistor, the colours on a resistor, the breadboard and the meter, for everybody who builds a small circuit now and then.",
        files: &[
            File {
                id: "electronics-for-now-and-then-a4",
                choice: "A4",
                extra: "",
                size: "195 x 260 mm",
                sheet: "A4 or US Letter paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("electronics-for-now-and-then-a4"),
            },
            File {
                id: "electronics-for-now-and-then-a4-landscape",
                choice: "A4 landscape",
                extra: "",
                size: "260 x 195 mm",
                sheet: "A4 or US Letter paper, on its side",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("electronics-for-now-and-then-a4-landscape"),
            },
            File {
                id: "electronics-for-now-and-then",
                choice: "Large",
                extra: "",
                size: "280 x 280 mm",
                sheet: "12 x 12 inch paper",
                needs: "a blue and a red pen with a thin tip, no blade",
                bytes: sample_bytes!("electronics-for-now-and-then"),
            },
        ],
    },
];

/// Every sample, row by row.
pub fn all() -> impl Iterator<Item = &'static Sample> {
    ROWS.iter().flat_map(|row| row.samples)
}

/// The bundled file `id`, with its sample.
pub fn file(id: &str) -> Option<(&'static Sample, &'static File)> {
    all().find_map(|s| Some((s, s.files.iter().find(|f| f.id == id)?)))
}

impl File {
    /// The size, the sheet and what is needed, one line each.
    fn facts(&self) -> String {
        format!(
            "Size: {}\nSheet: {}\nYou need: {}",
            self.size, self.sheet, self.needs
        )
    }
}

impl Sample {
    /// The hover card of the whole card.
    pub fn hint(&self) -> String {
        let first = &self.files[0];
        let opens = match self.files {
            [_] => String::new(),
            _ => format!("\nA click on the picture opens {}.", first.choice),
        };
        format!("{}{opens}\n{}", self.about, first.facts())
    }

    /// The hover card of the button of `file`.
    pub fn choice_hint(&self, file: &File) -> String {
        let extra = match file.extra {
            "" => String::new(),
            text => format!("{text}\n"),
        };
        format!("{extra}{}", file.facts())
    }

    /// The title of `file` in this sample, "The Isle of Kerf, A4": the
    /// accessible name of its button.
    pub fn choice_title(&self, file: &File) -> String {
        match file.choice {
            "" => self.title.to_string(),
            choice => format!("{}, {choice}", self.title),
        }
    }
}

/// Before the choice on a card, and the button of a card without one.
pub const OPEN: &str = "Open";

/// The accessible name of the button "Open" on the card of a sample in one
/// file: the card itself has the title alone.
pub fn open_name(sample: &Sample) -> String {
    format!("{OPEN} the sample {}", sample.title)
}

/// The larger side of the picture in a sample's file, in pixels: its room
/// on the card, on a screen with two pixels a point.
pub const PICTURE_PX: usize = 320;

/// The picture id of a sample.
pub fn picture_id(sample: &Sample) -> String {
    format!("sample:{}", sample.files[0].id)
}

/// The height of the picture on a card.
const PICTURE: f32 = 170.0;
/// The height of a card.
pub const CARD_HEIGHT: f32 = PICTURE + 124.0;

/// The rows of sample cards.
pub(super) fn show(
    ui: &mut Ui,
    app: &mut FlatCraftApp,
    t: &Tokens,
    missing: &mut Vec<home::Wanted>,
    actions: &mut Vec<Action>,
) {
    for (i, row) in ROWS.iter().enumerate() {
        if i > 0 {
            ui.add_space(metrics::SPACE_24);
        }
        heading(ui, t, row);
        let n = row.samples.len();
        card_row::show(ui, t, row.title, n, CARD_HEIGHT, PICTURE, |ui, i, size| {
            let sample = &row.samples[i];
            let source = home::Source::Sample(sample.files[0].bytes);
            let thumb = home::thumb_for(app, picture_id(sample), home::BUNDLED, source, missing);
            card(ui, t, sample, &thumb, size, actions)
        });
    }
}

/// The heading of a row: its title and the dimmed line beside it.
fn heading(ui: &mut Ui, t: &Tokens, row: &Row) {
    ui.scope(|ui| {
        // As low as a heading without a line beside it.
        ui.spacing_mut().interact_size.y = 0.0;
        ui.spacing_mut().item_spacing.x = metrics::SPACE_8;
        ui.horizontal(|ui| {
            let title = home::title(ui, t, row.title);
            let note = egui::RichText::new(row.note).font(metrics::secondary());
            let note = ui.label(note.color(t.text_dim));
            for part in [title, note] {
                groups::card(&part, row.title, row.hint, None, false);
            }
        });
    });
    ui.add_space(metrics::SPACE_8);
}

/// One card: the picture of the sheet, the title, the sentence and the
/// choice. Gives back its place when it, or a button on it, just got the
/// keyboard focus.
fn card(
    ui: &mut Ui,
    t: &Tokens,
    sample: &'static Sample,
    thumb: &Thumb,
    size: Vec2,
    actions: &mut Vec<Action>,
) -> Option<Rect> {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, sample.title));
    let mut focused = resp.gained_focus();
    if ui.is_rect_visible(rect) {
        paint(ui, t, sample, thumb, rect, &resp);
    }
    groups::card_inside(&resp, sample.title, &groups::kept(&sample.hint()));
    if resp.clicked() {
        actions.push(Action::OpenSample(sample.files[0].id));
    }
    let row = Rect::from_min_max(
        egui::pos2(
            rect.left() + metrics::SPACE_12,
            rect.bottom() - metrics::SPACE_12 - metrics::CONTROL,
        ),
        rect.right_bottom() - Vec2::splat(metrics::SPACE_12),
    );
    // A child of its own: the row goes on after the card, not after it.
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    ui.spacing_mut().item_spacing.x = metrics::SPACE_4;
    let button = |text| {
        let text = egui::RichText::new(text).font(metrics::secondary());
        egui::Button::new(text).min_size(Vec2::new(0.0, metrics::CONTROL))
    };
    if let [file] = sample.files {
        // Without a stop of the Tab key: the card is one and does the same.
        let b = ui.add(button(OPEN).sense(Sense::CLICK));
        let name = open_name(sample);
        super::settings::set_name(&ui, &b, &name);
        groups::card(
            &b,
            &name,
            &groups::kept(&sample.choice_hint(file)),
            None,
            false,
        );
        if b.clicked() {
            actions.push(Action::OpenSample(file.id));
        }
    } else {
        // Only painted: the names of the buttons say the sample.
        let word = ui
            .painter()
            .layout_no_wrap(OPEN.into(), metrics::secondary(), t.text_dim);
        let (at, _) = ui.allocate_exact_size(word.size(), Sense::hover());
        ui.painter().galley(at.min, word, t.text_dim);
        for file in sample.files {
            let b = ui.add(button(file.choice));
            let title = sample.choice_title(file);
            super::settings::set_name(&ui, &b, &title);
            groups::card(
                &b,
                &title,
                &groups::kept(&sample.choice_hint(file)),
                None,
                false,
            );
            focused |= b.gained_focus();
            if b.clicked() {
                actions.push(Action::OpenSample(file.id));
            }
        }
    }
    focused.then_some(rect)
}

/// Draws a card without its choice.
fn paint(ui: &Ui, t: &Tokens, sample: &Sample, thumb: &Thumb, rect: Rect, resp: &egui::Response) {
    home::card_frame(ui, t, rect, resp);
    let painter = ui.painter();
    let pic = Rect::from_min_size(
        rect.min + Vec2::splat(1.0),
        Vec2::new(rect.width() - 2.0, PICTURE),
    );
    painter.rect_filled(
        pic,
        egui::CornerRadius {
            nw: t.ribbon_radius,
            ne: t.ribbon_radius,
            sw: 0,
            se: 0,
        },
        t.rail,
    );
    if let Thumb::Ready(tex) = thumb {
        let [w, h] = tex.resolution();
        let room = pic.shrink(10.0);
        let s = (room.width() / w as f32).min(room.height() / h as f32);
        let img = Rect::from_center_size(room.center(), Vec2::new(w as f32 * s, h as f32 * s));
        painter.image(
            tex.id(),
            img,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        painter.rect_stroke(
            img,
            0,
            egui::Stroke::new(1.0, t.border),
            egui::StrokeKind::Outside,
        );
    }
    painter.hline(
        pic.x_range(),
        pic.bottom(),
        egui::Stroke::new(1.0, t.border),
    );
    let x = rect.left() + metrics::SPACE_12;
    let text_w = rect.width() - 2.0 * metrics::SPACE_12;
    let title = painter.layout(sample.title.into(), metrics::heading(), t.text, text_w);
    let line = painter.layout(
        sample.sentence.into(),
        metrics::secondary(),
        t.text_dim,
        text_w,
    );
    let top = pic.bottom() + metrics::SPACE_12;
    let below = top + title.size().y + metrics::SPACE_2;
    painter.galley(egui::pos2(x, top), title, t.text);
    painter.galley(egui::pos2(x, below), line, t.text_dim);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The title takes one line, and the sentence and the choice fit
    /// under it, on the narrowest card.
    #[test]
    fn the_texts_fit_their_cards() {
        let ctx = egui::Context::default();
        crate::ui::fonts::install(&ctx);
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear();
        let width = card_row::CARD_MIN - 2.0 * metrics::SPACE_12;
        // What a button adds to its text, with the gap before it.
        let room = 2.0 * ctx.global_style().spacing.button_padding.x + metrics::SPACE_4;
        for x in all() {
            let size = |text: &str, font, width| {
                ctx.fonts_mut(|f| f.layout(text.into(), font, Color32::WHITE, width).size())
            };
            let title = size(x.title, metrics::heading(), width);
            assert_eq!(
                title.y,
                size("A", metrics::heading(), width).y,
                "{}",
                x.title
            );
            let line = size(x.sentence, metrics::secondary(), width);
            let wide = |text| size(text, metrics::secondary(), f32::INFINITY).x;
            let foot: f32 = match x.files {
                [_] => 0.0,
                files => files.iter().map(|f| wide(f.choice) + room).sum(),
            };
            let foot = wide(OPEN) + foot;
            assert!(foot <= width, "{}: {foot}", x.title);
            let mut used = metrics::SPACE_12 + title.y + metrics::SPACE_2 + line.y;
            used += metrics::SPACE_4 + metrics::CONTROL + metrics::SPACE_12;
            assert!(used <= CARD_HEIGHT - PICTURE - 1.0, "{}: {used}", x.title);
        }
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear();
    }

    #[test]
    fn the_texts_are_plain() {
        let rows = ROWS.iter().flat_map(|r| [r.note, r.hint]);
        let mut texts: Vec<String> = rows.map(String::from).collect();
        for x in all() {
            texts.extend([x.title.into(), x.sentence.into(), x.hint(), open_name(x)]);
            texts.extend(x.files.iter().map(|f| x.choice_hint(f)));
        }
        for text in texts {
            assert!(!text.contains('\u{2014}'), "{text}");
            let words = text.replace("US Letter", "Letter").to_lowercase();
            let words: Vec<&str> = words.split(|c: char| !c.is_alphabetic()).collect();
            for word in ["we", "us", "our", "tried", "tested"] {
                assert!(!words.contains(&word), "{word}: {text}");
            }
        }
    }
}
