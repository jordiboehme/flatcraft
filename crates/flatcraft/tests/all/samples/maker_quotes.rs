//! Maker quotes.

use std::f64::consts::TAU;

use super::*;

// The dot of "HARD." and the upper hole of the "&", both a hair under 2 mm.
pub const DESIGNS: &[Design] =
    &[Design::new("maker-quotes", maker_quotes).with_small_letter_parts(2)];

/// The extra sticker of the maker quote sheet, a motto with no author.
const MOTTO: &str = "Eat. Sleep. Make. Repeat.";

/// A wavy oval seal centred on (cx, cy), moved `d` mm inwards.
fn seal(cx: f64, cy: f64, rx: f64, ry: f64, d: f64) -> Vec<(f64, f64)> {
    (0..720)
        .map(|i| {
            let a = TAU * i as f64 / 720.0;
            let wave = 1.2 * (20.0 * a).cos() - d;
            (cx + (rx + wave) * a.cos(), cy + (ry + wave) * a.sin())
        })
        .collect()
}

/// The two lines of a sticker frame: the outline (`shape(0)`) and a line
/// 3 mm inside it. The 3 mm band is kept, and the background inside it
/// weeds as one piece around the letters.
fn frame(shape: &dyn Fn(f64) -> Vec<(f64, f64)>) -> String {
    [poly(&shape(0.0)), poly(&shape(3.0))].concat()
}

/// The maker quotes of the About dialog as vinyl stickers: each quote in
/// solid capital letters inside a framed shape, its author's name a
/// separate object below it, and the motto in a pill at the bottom.
/// Capitals, because the joins of Plex lower case letters stay under 1 mm
/// at any size that fits a sticker.
fn maker_quotes(s: &Session) {
    use flatcraft::ui::about::QUOTES;
    let quote = |author: &str| {
        QUOTES
            .iter()
            .find(|(_, a)| *a == author)
            .unwrap_or_else(|| panic!("no quote by {author}"))
            .0
    };
    let (left, right) = (78.0, 222.0);
    let w = 132.0;
    // Row centres: a banner and a circle, a hex badge and a seal, two
    // rectangles, then the motto alone.
    let rows = [48.6, 130.85, 200.1, 264.35];
    // The author lines sit this far under their row centre.
    let names = [48.6 + 43.9, 130.85 + 35.9, 200.1 + 30.9];
    let hex = |cx: f64, cy: f64, h: f64, d: f64| {
        let (x0, x1, y0, y1) = (cx - w / 2.0, cx + w / 2.0, cy - h / 2.0, cy + h / 2.0);
        let corners = [
            (x0, cy),
            (x0 + 12.0, y0),
            (x1 - 12.0, y0),
            (x1, cy),
            (x1 - 12.0, y1),
            (x0 + 12.0, y1),
        ];
        round_corners(&inset(&corners, d), 7.0 - d)
    };
    let banner = |cx: f64, cy: f64, d: f64| {
        let (x0, x1, y0, y1) = (cx - w / 2.0, cx + w / 2.0, cy - 28.0, cy + 28.0);
        inset(
            &[
                (x0, y0),
                (x1, y0),
                (x1 - 12.0, cy),
                (x1, y1),
                (x0, y1),
                (x0 + 12.0, cy),
            ],
            d,
        )
    };
    let rect = |cx: f64, cy: f64, h: f64, r: f64, d: f64| {
        rounded_rect(
            cx - w / 2.0 + d,
            cy - h / 2.0 + d,
            w - 2.0 * d,
            h - 2.0 * d,
            r - d,
        )
    };
    // (centre, shape, quote lines, letter size, author line y, author),
    // in the order of QUOTES.
    type Sticker<'a> = ((f64, f64), String, &'a [&'a str], f64, f64, &'a str);
    let stickers: [Sticker; 6] = [
        (
            (right, rows[1]),
            frame(&|d| seal(right, rows[1], w / 2.0, 27.0, d)),
            &["Every defect", "gets respect."],
            12.5,
            names[1],
            "Laura Kampf",
        ),
        (
            (left, rows[0]),
            frame(&|d| banner(left, rows[0], d)),
            &["Failure is", "always an", "option."],
            12.5,
            names[0],
            "Adam Savage",
        ),
        (
            (left, rows[2]),
            frame(&|d| rect(left, rows[2], 44.0, 10.0, d)),
            &["Super massive", "stability stuff."],
            12.5,
            names[2],
            "Felix Schelhasse",
        ),
        (
            (right, rows[0]),
            frame(&|d| arc(right, rows[0], 35.0 - d, 0.0, TAU)[1..].to_vec()),
            &["Words", "are", "hard."],
            12.0,
            names[0],
            "Evan & Katelyn",
        ),
        (
            (left, rows[1]),
            frame(&|d| hex(left, rows[1], 56.0, d)),
            &["Don't glue", "yourself to", "the table."],
            12.5,
            names[1],
            "Joel Telling",
        ),
        (
            (right, rows[2]),
            frame(&|d| rect(right, rows[2], 44.0, 4.0, d)),
            &["Always Be", "Knolling."],
            12.5,
            names[2],
            "Tom Sachs",
        ),
    ];
    let caps = |lines: &[&str]| lines.iter().map(|l| l.to_uppercase()).collect::<Vec<_>>();
    for ((cx, cy), shape, lines, size, name_y, author) in stickers {
        let full = lines.join(" ");
        assert_eq!(full, quote(author), "word for word");
        let upper = caps(lines);
        let upper: Vec<&str> = upper.iter().map(String::as_str).collect();
        let body = format!("{shape}{}", words(cx, cy, size, 14.0, 0.6, &upper));
        import(s, &full, &outlined(&body));
        let name = author.to_uppercase();
        import(
            s,
            author,
            &outlined(&words(cx, name_y, 12.5, 0.0, 0.6, &[&name])),
        );
    }
    let pill = |d: f64| rect(150.0, rows[3], 44.0, 22.0, d);
    let motto: Vec<&str> = vec!["Eat. Sleep.", "Make. Repeat."];
    assert_eq!(motto.join(" "), MOTTO);
    let upper = caps(&motto);
    let upper: Vec<&str> = upper.iter().map(String::as_str).collect();
    let body = format!(
        "{}{}",
        frame(&pill),
        words(150.0, rows[3], 12.5, 14.0, 0.6, &upper)
    );
    import(s, MOTTO, &outlined(&body));
    run(
        s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    run(
        s,
        "document.set_notes",
        json!({ "description": DESCRIPTION, "notes": NOTES }),
    );
}

const DESCRIPTION: &str = "Six quotes by makers and one motto, cut from one colour of vinyl";

const NOTES: &str = "Seven stickers in one colour of vinyl: six quotes by makers and one motto.
Each one has solid letters inside a frame. The name below a quote is an object of its own.
The words are drawn shapes, not text, so you can't retype them.
It needs a 12 x 12 inch mat.

Cut and weed
1. Cut vinyl with the shiny side up.
2. Peel off the vinyl around the frames and the names.
3. Weed the vinyl inside the frames, around the letters. The frames and the letters stay.
4. Weed the insides of letters like A, O and R.
5. Wipe the surface with alcohol and let it dry.
6. Put transfer tape on a sticker and rub it down. It keeps the letters in their places.
7. Stick the sticker on the surface and rub it down.
8. Peel the tape off slowly.

Cut only some of the stickers
1. In the Objects list, point at a quote or a name you do not need.
2. Click its eye. What is hidden is not cut.
Do not make a sticker smaller. Its finest lines and gaps are only about 1 mm wide.

Iron them on a shirt or a bag
1. In Prepare, under Material, pick Heat transfer vinyl (smooth), or the kind you have.
2. Under Mirror, click Whole layout. FlatCraft flips the cut for you.
3. Put the vinyl on the mat with the shiny side down and cut it.
4. Weed it in the same way. Leave the shiny carrier film in place. It holds the letters, so you need no transfer tape.
5. Iron it on with the carrier film up, as the maker of your vinyl says.";

#[test]
fn the_maker_quotes_are_word_for_word_with_their_authors_apart() {
    use flatcraft::ui::about::QUOTES;
    let (_dir, s) = open("maker-quotes");
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    assert_eq!(doc.job.primary().material_id, "adhesive-vinyl-permanent");
    let names: Vec<&str> = doc.objects.iter().map(|o| o.name.as_str()).collect();
    // The six quotes of the sheet, by their authors; the sheet is a fixed
    // design, so later quotes do not join it and the long ones would not
    // weed as vinyl.
    let short: Vec<(&str, &str)> = [
        "Laura Kampf",
        "Adam Savage",
        "Felix Schelhasse",
        "Evan & Katelyn",
        "Joel Telling",
        "Tom Sachs",
    ]
    .iter()
    .map(|a| *QUOTES.iter().find(|(_, qa)| qa == a).unwrap())
    .collect();
    assert_eq!(short.len(), 6);
    let mut want = Vec::new();
    for (quote, author) in short {
        want.extend([quote, author]);
    }
    want.push(MOTTO);
    assert_eq!(names, want);
    // Every letter is its own cut line: none is merged into its shape.
    let contours: usize = doc
        .objects
        .iter()
        .flat_map(|o| o.geometry.iter())
        .map(|c| {
            c.path
                .elements()
                .iter()
                .filter(|e| matches!(e, kurbo::PathEl::MoveTo(_)))
                .count()
        })
        .sum();
    let plan = flatcraft_engine::job::build(&st).unwrap().plan;
    assert_eq!(plan.toolpaths.len(), contours);
    // Each sticker has a frame band (two lines) and its quote's letters.
    for o in doc.objects.iter().filter(|o| o.name.ends_with('.')) {
        let lines = o.geometry.iter().map(|c| {
            c.path
                .elements()
                .iter()
                .filter(|e| matches!(e, kurbo::PathEl::MoveTo(_)))
                .count()
        });
        let letters = o.name.chars().filter(|c| c.is_alphanumeric()).count();
        assert!(lines.sum::<usize>() > 2 + letters, "{}", o.name);
    }
}
