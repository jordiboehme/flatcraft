//! The list of handwriting models: files become entries of the list, and
//! no model file is lost, whatever happens to the list. The models are tiny
//! networks of made-up numbers, nobody's writing, so the tests hand in the
//! measuring.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{Dirs, dirs};
use flatcraft_engine::handwriting::Strokes;
use flatcraft_engine::handwriting::hands::{self, Hand, HandId, MAX_HANDS};
use flatcraft_engine::handwriting::own::{
    self, Control, Imported, MeasureError, Model, NotImported, Pick, Readable, import_measured,
};
use flatcraft_engine::prefs::{HandwritingPrefs, Preferences};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn tiny() -> Vec<u8> {
    fs::read(fixture("tiny.fchw")).unwrap()
}

/// The tiny model with another header and other numbers, whole again.
fn changed(header: impl Fn(&mut Value), numbers: impl Fn(&mut [u8])) -> Vec<u8> {
    let tiny = tiny();
    let end = 12 + u32::from_le_bytes(tiny[8..12].try_into().unwrap()) as usize;
    let mut h: Value = serde_json::from_slice(&tiny[12..end]).unwrap();
    header(&mut h);
    let mut body = tiny[end..tiny.len() - 32].to_vec();
    numbers(&mut body);
    file_of(&h, &body)
}

fn file_of(header: &Value, body: &[u8]) -> Vec<u8> {
    let text = serde_json::to_vec(header).unwrap();
    let mut out = b"FCHW\x01\0\0\0".to_vec();
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(text);
    out.extend(body);
    let sum = Sha256::digest(&out);
    out.extend(sum);
    out
}

/// The `n`th hand of the tests: the same letters, other strokes.
fn other(n: u8) -> Vec<u8> {
    changed(
        |h| h["name"] = "my hand".into(),
        |body| {
            for number in body.chunks_mut(4).skip(usize::from(n)).step_by(7) {
                let v = f32::from_le_bytes(number.try_into().unwrap());
                number.copy_from_slice(&(v * 0.5 + 0.01).to_le_bytes());
            }
        },
    )
}

/// A model that knows every letter of the sample, of made-up numbers.
fn all_letters() -> Vec<u8> {
    let letters = "Made by hnsortf,.";
    let n = letters.chars().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(n.len(), letters.chars().count() - 1, "one blank twice");
    let letters: String = n.into_iter().collect();
    let n = letters.len();
    let (hidden, reader) = (8, 6);
    let mut tensors = Vec::new();
    let mut cell = |name: &str, end: &str, input: usize, hidden: usize| {
        for (part, cols) in [
            ("weight_ih", input),
            ("weight_hh", hidden),
            ("bias_ih", 1),
            ("bias_hh", 1),
        ] {
            tensors.push((format!("{name}.{part}{end}"), 4 * hidden, cols));
        }
    };
    cell("writer.lstm1", "", 3 + n, hidden);
    cell("writer.lstm2", "", 3 + n + hidden, hidden);
    cell("reader.lstm", "_l0", 3, reader);
    cell("reader.lstm", "_l0_reverse", 3, reader);
    for (name, rows, cols) in [
        ("writer.window_layer", 6, hidden),
        ("writer.output_layer", 13, 2 * hidden),
        ("reader.fc", n + 1, 2 * reader),
    ] {
        tensors.push((format!("{name}.weight"), rows, cols));
        tensors.push((format!("{name}.bias"), rows, 1));
    }
    let (mut body, mut list) = (Vec::new(), Vec::new());
    let mut seed = 1_u32;
    for (name, rows, cols) in tensors {
        list.push(json!({ "name": name, "shape": [rows, cols], "offset": body.len() }));
        for _ in 0..rows * cols {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = (seed >> 16) as f32 / 65536.0 - 0.5;
            body.extend(v.to_le_bytes());
        }
    }
    let header = json!({
        "name": "my hand", "dtype": "f32", "alphabet": letters,
        "mean": [0.5, 0.1], "std": [2.0, 3.0], "cap_height": 6.0, "x_height": 4.0,
        "hidden": hidden, "mixtures": 2, "attention": 2,
        "reader_hidden": reader, "reader_layers": 1, "tensors": list,
    });
    file_of(&header, &body)
}

const READABLE: Readable = Readable {
    passed: 37,
    tries: 40,
};

fn readable(model: Model, _: &Control) -> Result<(Model, Readable), MeasureError> {
    Ok((model, READABLE))
}

fn put(d: &Dirs, name: &str, bytes: &[u8]) -> PathBuf {
    let path = d.out.path().join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn take(d: &Dirs, list: &HandwritingPrefs, file: &Path) -> Result<Imported, NotImported> {
    let tiny = fixture("tiny.fchw");
    let pick = Pick::Writer(file.into());
    let config = d.config.path();
    import_measured(config, Some(&tiny), &pick, list, &Control::new(), &readable)
}

/// Adds the file `name` with these bytes to the stored list, as a window
/// does it.
fn add(d: &Dirs, name: &str, bytes: &[u8]) -> Hand {
    let config = d.config.path();
    let list = Preferences::load(config).handwriting;
    let new = take(d, &list, &put(d, name, bytes)).unwrap();
    let hand = new.hand.clone();
    store(d, |l| l.add(hand));
    new.hand
}

fn store(d: &Dirs, change: impl FnOnce(&mut HandwritingPrefs)) {
    let now = Preferences::load(d.config.path());
    let (_, r) = Preferences::update(d.config.path(), &now, |p| change(&mut p.handwriting));
    r.unwrap();
}

fn list(d: &Dirs) -> HandwritingPrefs {
    Preferences::read(d.config.path()).unwrap().handwriting
}

fn folder(d: &Dirs) -> PathBuf {
    d.config.path().join("handwriting")
}

/// The files with this ending in the folder of the models.
fn files(d: &Dirs, ending: &str) -> Vec<String> {
    let Ok(all) = fs::read_dir(folder(d)) else {
        return Vec::new();
    };
    let names = all.map(|e| e.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names.filter(|n| n.ends_with(ending)).collect();
    names.sort();
    names
}

fn models(d: &Dirs) -> Vec<String> {
    files(d, ".fchw")
}

fn sorted(hands: &[&Hand]) -> Vec<String> {
    let mut names: Vec<String> = hands.iter().map(|h| h.id.file()).collect();
    names.sort();
    names
}

fn why(r: Result<Imported, NotImported>) -> String {
    match r.err() {
        Some(NotImported::Refused(why)) => why,
        other => panic!("{other:?}"),
    }
}

// ------------------------------------------------- a file becomes a hand

#[test]
fn a_fchw_becomes_a_hand() {
    let d = dirs();
    let bytes = other(1);
    // It holds both networks, so the built-in one is not needed.
    let pick = Pick::Writer(put(&d, "Marta.fchw", &bytes));
    let none = HandwritingPrefs::default();
    let control = Control::new();
    let new = import_measured(d.config.path(), None, &pick, &none, &control, &readable).unwrap();
    let hand = &new.hand;
    assert_eq!((&*hand.name, hand.passed, hand.tries), ("Marta", 37, 40));
    assert_eq!(hand.letters_from, "my hand");
    let sum: String = (Sha256::digest(&bytes).iter())
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(hand.id.as_str(), &sum[..12]);
    // As they are, so nothing FlatCraft does not know is lost.
    let path = own::path(d.config.path(), &hand.id);
    assert_eq!(fs::read(path).unwrap(), bytes);
    assert_eq!(models(&d), [format!("{}.fchw", &sum[..12])]);
}

#[test]
fn an_unmeasured_fchw_is_measured() {
    for heights in [(0.0, 0.0), (6.0, 0.0), (0.0, 4.0)] {
        let d = dirs();
        let bytes = changed(
            |h| {
                h["cap_height"] = heights.0.into();
                h["x_height"] = heights.1.into();
            },
            |_| (),
        );
        let pick = Pick::Writer(put(&d, "mine.fchw", &bytes));
        // The real one cannot read what random numbers write.
        let measure = move |model: Model, _: &Control| {
            assert_eq!(model.heights(), heights);
            Ok((Model::from_bytes(&tiny()).unwrap(), READABLE))
        };
        let none = HandwritingPrefs::default();
        let new = import_measured(
            d.config.path(),
            None,
            &pick,
            &none,
            &Control::new(),
            &measure,
        )
        .unwrap();
        let kept = fs::read(own::path(d.config.path(), &new.hand.id)).unwrap();
        assert_eq!(Model::from_bytes(&kept).unwrap().heights(), (6.0, 4.0));
        // The id is that of the file they picked.
        assert_eq!(new.hand.id, HandId::of(&[&bytes]));
    }
}

#[test]
fn a_pth_becomes_a_hand() {
    let d = dirs();
    let writer = fs::read(fixture("writer.pth")).unwrap();
    let hand = add(&d, "My hand.pth", &writer);
    assert_eq!((&*hand.name, &*hand.letters_from), ("My hand", "My hand"));
    assert_eq!(hand.id, HandId::of(&[&writer]));
    let kept = fs::read(own::path(d.config.path(), &hand.id)).unwrap();
    assert_eq!(Model::from_bytes(&kept).unwrap().name(), "My hand");
    // A pair has the id of both files.
    let pick = Pick::Pair {
        writer: fixture("writer.pth"),
        reader: fixture("reader.pth"),
    };
    let control = Control::new();
    let pair =
        import_measured(d.config.path(), None, &pick, &list(&d), &control, &readable).unwrap();
    let reader = fs::read(fixture("reader.pth")).unwrap();
    assert_eq!(pair.hand.id, HandId::of(&[&writer, &reader]));
    assert_ne!(pair.hand.id, hand.id);
}

#[test]
fn the_name_is_the_file_name() {
    let d = dirs();
    assert_eq!(add(&d, "Jordi's ß 手.fchw", &other(1)).name, "Jordi's ß 手");
    assert_eq!(add(&d, "  .fchw", &other(2)).name, "My own model");
}

#[test]
fn the_same_name_gets_a_number() {
    let d = dirs();
    let names: Vec<String> = (1..4)
        .map(|n| add(&d, "mine.fchw", &other(n)).name)
        .collect();
    assert_eq!(names, ["mine", "mine 2", "mine 3"]);
    let l = list(&d);
    // Nobody sees the difference of these, and Built-in is taken.
    assert_eq!(l.unique_name(" MINE "), "MINE 4");
    assert_eq!(l.unique_name("built-in"), "built-in 2");
    assert_eq!(l.unique_name("yours"), "yours");
    // The number has room.
    let long = "x".repeat(80);
    let mut l = HandwritingPrefs::default();
    for n in 1..4 {
        let name = l.unique_name(&long);
        assert_eq!(name.chars().count(), 60);
        let mut hand = made_up(n);
        hand.name = name;
        l.add(hand);
    }
    assert!(l.hands[2].name.ends_with("x 3"));
}

#[test]
fn the_same_file_is_one_hand() {
    let d = dirs();
    let hand = add(&d, "mine.fchw", &other(1));
    store(&d, |l| l.hands[0].name = "Sunday".into());
    // Nothing is measured again, and the name they gave it stays.
    let file = put(&d, "copy.fchw", &other(1));
    let measured = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&measured);
    let measure = move |m, c: &Control| {
        counted.fetch_add(1, Ordering::SeqCst);
        readable(m, c)
    };
    let pick = Pick::Writer(file.clone());
    let again = || {
        let control = Control::new();
        import_measured(d.config.path(), None, &pick, &list(&d), &control, &measure).unwrap()
    };
    let new = again();
    assert_eq!((&new.hand.id, &*new.hand.name), (&hand.id, "Sunday"));
    assert!(new.hold.is_some());
    assert_eq!(measured.load(Ordering::SeqCst), 0);
    drop(new.hold);
    store(&d, |l| l.add(new.hand));
    assert_eq!(list(&d).hands.len(), 1);
    // A copy that is damaged is made good.
    let path = own::path(d.config.path(), &hand.id);
    fs::write(&path, b"FCHW").unwrap();
    assert_eq!(again().hand.name, "Sunday");
    assert_eq!(fs::read(&path).unwrap(), other(1));
    // Removed and added once more, it is the same hand.
    store(&d, |l| l.remove(&hand.id));
    own::sweep(d.config.path());
    assert!(models(&d).is_empty());
    assert_eq!(add(&d, "mine.fchw", &other(1)).id, hand.id);
}

/// Taken out of the list in a window that is not applied yet, or the list
/// was lost: old lines are found by the name in the model, so it stays.
#[test]
fn a_stored_model_is_never_written_again() {
    let d = dirs();
    let hand = {
        let new = with_built_in(&d, &HandwritingPrefs::default(), "mine.pth").unwrap();
        store(&d, |l| l.add(new.hand.clone()));
        new.hand
    };
    let file = own::path(d.config.path(), &hand.id);
    let bytes = fs::read(&file).unwrap();
    let again = || {
        let new = with_built_in(&d, &HandwritingPrefs::default(), "other.pth").unwrap();
        assert_eq!((&new.hand.id, &*new.hand.name), (&hand.id, "other"));
        assert_eq!(new.hand.letters_from, "mine");
        drop(new.hold);
        own::sweep(d.config.path());
        assert_eq!(fs::read(&file).unwrap(), bytes);
    };
    again();
    assert_eq!(list(&d).hands[0].name, "mine");
    fs::remove_file(d.config.path().join("preferences.toml")).unwrap();
    again();
}

/// The network of the fixture as the file `name`, for the list `known`.
fn with_built_in(d: &Dirs, known: &HandwritingPrefs, name: &str) -> Result<Imported, NotImported> {
    let file = put(d, name, &fs::read(fixture("writer.pth")).unwrap());
    let built_in = fixture("tiny.fchw");
    let control = Control::new();
    let pick = Pick::Writer(file);
    let config = d.config.path();
    import_measured(config, Some(&built_in), &pick, known, &control, &readable)
}

/// Without a built-in model FlatCraft may ask for two files.
#[test]
fn a_fchw_where_two_files_are_possible_is_whole() {
    let d = dirs();
    let (mine, pth) = (put(&d, "Sunday.fchw", &other(1)), fixture("writer.pth"));
    for (writer, reader) in [(&mine, &pth), (&pth, &mine), (&mine, &mine)] {
        let pick = Pick::Pair {
            writer: writer.clone(),
            reader: reader.clone(),
        };
        let control = Control::new();
        let new = import_measured(d.config.path(), None, &pick, &list(&d), &control, &readable);
        let new = new.unwrap();
        assert_eq!(new.hand.id, HandId::of(&[&other(1)]));
        assert_eq!((&*new.name, &*new.hand.name), ("Sunday", "Sunday"));
    }
}

#[test]
fn a_new_name_is_clean_and_free() {
    let mut l = HandwritingPrefs::default();
    (1..4).for_each(|n| l.add(made_up(n)));
    let id = l.hands[0].id.clone();
    for (typed, name) in [
        ("Sunday", "Sunday"),
        // Its own name is no other's.
        ("sunday ", "sunday"),
        ("Hand 2", "Hand 2 2"),
        ("Built-in", "Built-in 2"),
    ] {
        assert!(l.rename(&id, typed));
        assert_eq!(l.hands[0].name, name);
    }
    for nothing in ["", "  ", "\u{200b}\n"] {
        assert!(!l.rename(&id, nothing));
    }
    assert!(!l.rename(&HandId::parse(OLD).unwrap(), "x"));
    assert_eq!(l.hands[0].name, "Built-in 2");
    assert!(l.rename(&id, &"x".repeat(80)));
    assert_eq!(l.hands[0].name.chars().count(), hands::MAX_NAME_CHARS);
    assert_eq!((l.hands.len(), &l.hands[0].id), (3, &id));
}

fn made_up(n: usize) -> Hand {
    Hand {
        id: HandId::parse(&format!("{n:012x}")).unwrap(),
        name: format!("hand {n}"),
        passed: 1,
        tries: 2,
        sample: None,
        letters_from: "x".into(),
        model: None,
    }
}

#[test]
fn twenty_hands_are_the_limit() {
    let d = dirs();
    let mine = add(&d, "mine.fchw", &other(1));
    store(&d, |l| (1..MAX_HANDS).for_each(|n| l.add(made_up(n))));
    assert_eq!((MAX_HANDS, list(&d).hands.len()), (20, 20));
    let before = models(&d);
    let more = take(&d, &list(&d), &put(&d, "more.fchw", &other(2)));
    assert!(why(more).starts_with("The list is full: FlatCraft keeps at most 20 handwritings."));
    assert_eq!(models(&d), before);
    // The same with a file of Ductus.
    let more = take(&d, &list(&d), &fixture("writer.pth"));
    assert!(why(more).starts_with("The list is full: "));
    assert_eq!(models(&d), before);
    // One of the list can be added again.
    let again = take(&d, &list(&d), &put(&d, "mine.fchw", &other(1)));
    assert_eq!(again.unwrap().hand.id, mine.id);
}

#[test]
fn a_damaged_file_changes_nothing() {
    let d = dirs();
    add(&d, "mine.fchw", &other(1));
    let look = || {
        let all = fs::read_dir(folder(&d)).unwrap();
        let mut all: Vec<_> = all
            .map(|e| e.unwrap().path())
            .map(|p| (fs::read(&p).unwrap(), p))
            .collect();
        all.sort();
        (all, list(&d))
    };
    let before = look();
    let whole = other(2);
    let mut flipped = whole.clone();
    flipped[whole.len() / 2] ^= 1;
    let newer = {
        let mut b = whole[..whole.len() - 32].to_vec();
        b[4] = 2;
        let sum = Sha256::digest(&b);
        b.extend(sum);
        b
    };
    let with = |key: &str, v: Value| changed(|h| h[key] = v.clone(), |_| ());
    let damaged = "This file is damaged or not complete.";
    for (what, bytes, says) in [
        ("cut", whole[..whole.len() / 2].to_vec(), damaged),
        ("only the start", whole[..9].to_vec(), damaged),
        ("flipped", flipped, damaged),
        ("newer", newer, "This model needs a newer FlatCraft."),
        ("no limit", with("pass", 0.0.into()), damaged),
        ("huge", with("hidden", 4_000_000_000_u32.into()), damaged),
        (
            "a long name",
            with("name", "x".repeat(5000).into()),
            damaged,
        ),
        (
            "no letters",
            with("alphabet", " 123.".into()),
            "This model knows no letters, so FlatCraft cannot write with it.",
        ),
        (
            "something else",
            b"Dear diary".to_vec(),
            "This is not a model file from Notedown, Gargot or Ductus.",
        ),
    ] {
        let r = take(&d, &list(&d), &put(&d, "bad.fchw", &bytes));
        assert_eq!(why(r), format!("{says} The list stays as it is."), "{what}");
        assert_eq!(look(), before, "{what}");
    }
}

/// What a learned model says about itself beside the usual is no reason to
/// refuse it, and stays in the file.
#[test]
fn a_limit_of_its_own_is_kept() {
    let d = dirs();
    let bytes = changed(|h| h["pass"] = 0.59.into(), |_| ());
    let hand = add(&d, "mine.fchw", &bytes);
    let kept = fs::read(own::path(d.config.path(), &hand.id)).unwrap();
    assert_eq!(kept, bytes);
    // Also when the letters have to be measured.
    let heights = |cap: f64, x: f64| {
        let change = |h: &mut Value| {
            h["pass"] = 0.59.into();
            h["cap_height"] = cap.into();
            h["x_height"] = x.into();
        };
        changed(change, |_| ())
    };
    let hand = import_as(&d, &heights(0.0, 0.0), heights(6.0, 4.0));
    let kept = fs::read(own::path(d.config.path(), &hand.id)).unwrap();
    assert!(String::from_utf8_lossy(&kept).contains("\"pass\":0.59"));
    assert_eq!(Model::from_bytes(&kept).unwrap().heights(), (6.0, 4.0));
}

/// Adds the model `bytes`, whose measuring finds what `measured` says.
fn import_as(d: &Dirs, bytes: &[u8], measured: Vec<u8>) -> Hand {
    let pick = Pick::Writer(put(d, "mine.fchw", bytes));
    let measure = move |_, _: &Control| Ok((Model::from_bytes(&measured).unwrap(), READABLE));
    let none = HandwritingPrefs::default();
    import_measured(
        d.config.path(),
        None,
        &pick,
        &none,
        &Control::new(),
        &measure,
    )
    .unwrap()
    .hand
}

/// Wrong heights would make every letter far too large or too small.
#[test]
fn heights_that_are_far_off_are_written_anew() {
    let heights = |cap: f64, x: f64| {
        let change = |h: &mut Value| {
            h["cap_height"] = cap.into();
            h["x_height"] = x.into();
        };
        changed(change, |_| ())
    };
    for (cap, x, stays) in [
        (6.0, 4.0, true),
        (7.0, 3.2, true),
        (600.0, 400.0, false),
        (6.0, 0.4, false),
        (2.0, 4.0, false),
    ] {
        let d = dirs();
        let bytes = heights(cap, x);
        let hand = import_as(&d, &bytes, heights(6.0, 4.0));
        let kept = fs::read(own::path(d.config.path(), &hand.id)).unwrap();
        assert_eq!(kept == bytes, stays, "{cap} {x}");
        let now = if stays { (cap, x) } else { (6.0, 4.0) };
        assert_eq!(Model::from_bytes(&kept).unwrap().heights(), now);
        assert_eq!(hand.id, HandId::of(&[&bytes]));
    }
}

/// The model is written, and then its sample cannot be.
#[test]
fn a_hand_that_is_half_there_goes() {
    let d = dirs();
    add(&d, "mine.fchw", &other(1));
    let before = models(&d);
    let bytes = all_letters();
    let id = HandId::of(&[&bytes]);
    fs::create_dir(folder(&d).join(format!("{}.sample", id.as_str()))).unwrap();
    let r = take(&d, &list(&d), &put(&d, "new.fchw", &bytes));
    assert!(why(r).starts_with("FlatCraft cannot keep a copy of the file: "));
    assert_eq!(models(&d), before);
}

#[test]
fn the_sample_lies_beside_its_model() {
    let d = dirs();
    let hand = add(&d, "mine.fchw", &all_letters());
    let sample = hand.sample.clone().expect("it knows all letters");
    assert!(!sample.paths.is_empty());
    let config = d.config.path();
    assert_eq!(hands::load_sample(config, &hand.id), Some(sample));
    let text = fs::read_to_string(config.join("preferences.toml")).unwrap();
    assert!(!text.contains("sample") && !text.contains("paths"));
    // The list does not wait for the pictures.
    assert_eq!(list(&d).hands[0].sample, None);
    assert_eq!(
        list(&d).hands,
        std::slice::from_ref(&hand),
        "a picture is no difference"
    );
    // A damaged one is none.
    let path = folder(&d).join(format!("{}.sample", hand.id.as_str()));
    for bad in [
        &b"{"[..],
        b"",
        b"{\"paths\":7}",
        b"{\"paths\":[[[1e999,0]]]}",
    ] {
        fs::write(&path, bad).unwrap();
        assert_eq!(hands::load_sample(config, &hand.id), None);
    }
    store(&d, |l| l.remove(&hand.id));
    own::sweep(config);
    assert!(files(&d, "").iter().all(|n| n == "folder.lock"));
    // The tiny one cannot write those words. It is a hand all the same.
    assert_eq!(add(&d, "tiny.fchw", &tiny()).sample, None);
}

// ------------------------------------------------- the list in the preferences

const OLD: &str = "0123456789ab";

/// The preferences of 0.5.0 with a model of one's own.
fn of_0_5_0(d: &Dirs, own: bool) {
    let text = format!(
        "theme = \"Light\"\n\n[handwriting]\nown = {own}\n\n[handwriting.model]\nfile = \"{OLD}.fchw\"\nname = \"Marta\"\npassed = 37\ntries = 40\n"
    );
    fs::write(d.config.path().join("preferences.toml"), text).unwrap();
    fs::create_dir_all(folder(d)).unwrap();
    fs::write(folder(d).join(format!("{OLD}.fchw")), tiny()).unwrap();
}

#[test]
fn the_own_model_of_0_5_0_is_in_the_list() {
    for own in [true, false] {
        let d = dirs();
        of_0_5_0(&d, own);
        let id = HandId::parse(OLD).unwrap();
        let l = list(&d);
        let hand = Hand {
            id: id.clone(),
            name: "Marta".into(),
            passed: 37,
            tries: 40,
            sample: None,
            letters_from: "Marta".into(),
            model: None,
        };
        assert_eq!(l.hands, [hand]);
        assert_eq!(l.last, own.then_some(id.clone()));
        assert_eq!(l.chosen().is_some(), own);
        // Stored in the new shape, it is the same, and the file stays.
        own::sweep(d.config.path());
        store(&d, |_| ());
        own::sweep(d.config.path());
        assert_eq!(list(&d), l);
        let stored = fs::read_to_string(d.config.path().join("preferences.toml")).unwrap();
        let stored: toml::Table = toml::from_str(&stored).unwrap();
        assert!(stored["handwriting"].get("hands").is_some());
        for key in ["own", "model"] {
            assert!(stored["handwriting"].get(key).is_none(), "{key}");
        }
        assert_eq!(
            own::path(d.config.path(), &id),
            folder(&d).join(format!("{OLD}.fchw"))
        );
        assert_eq!(fs::read(own::path(d.config.path(), &id)).unwrap(), tiny());
    }
}

/// 0.5.0 named its copy after the finished model, not after the picked file.
#[test]
fn the_file_of_the_0_5_0_model_is_the_same_hand() {
    let d = dirs();
    let file = put(&d, "Marta.pth", &fs::read(fixture("writer.pth")).unwrap());
    let made = take(&d, &HandwritingPrefs::default(), &file).unwrap();
    let bytes = fs::read(own::path(d.config.path(), &made.hand.id)).unwrap();
    let old = Hand {
        id: HandId::of(&[&bytes]),
        ..made.hand.clone()
    };
    drop(made);
    fs::write(own::path(d.config.path(), &old.id), &bytes).unwrap();
    store(&d, |l| l.add(old.clone()));
    let again = take(&d, &list(&d), &file).unwrap();
    assert_eq!(again.hand, old);
    drop(again);
    own::sweep(d.config.path());
    assert_eq!(models(&d), [old.id.file()]);
}

/// The same, removed and added again: its id is that of the picked file now,
/// and the handwriting from before finds it.
#[test]
fn a_hand_of_0_5_0_that_was_removed_comes_back() {
    let d = dirs();
    let file = put(&d, "Marta.pth", &fs::read(fixture("writer.pth")).unwrap());
    let made = take(&d, &HandwritingPrefs::default(), &file).unwrap();
    let bytes = fs::read(own::path(d.config.path(), &made.hand.id)).unwrap();
    let old = HandId::of(&[&bytes]);
    drop(made);
    own::sweep(d.config.path());
    assert!(models(&d).is_empty());
    let text = format!(
        "[handwriting]\nown = true\n\n[handwriting.model]\nfile = \"{old}.fchw\"\nname = \"Marta\"\npassed = 37\ntries = 40\n"
    );
    fs::write(d.config.path().join("preferences.toml"), text).unwrap();
    fs::write(own::path(d.config.path(), &old), &bytes).unwrap();
    store(&d, |l| l.remove(&old));
    own::sweep(d.config.path());
    assert!(models(&d).is_empty());

    let again = add(&d, "Marta.pth", &fs::read(&file).unwrap());
    assert_ne!(again.id, old);
    let mut s = common::session(&d);
    s.prefs = Preferences::load(d.config.path());
    let hands = s.hands();
    let found = hands.find(old.as_str()).expect("found by its model");
    assert_eq!(found.hand, again.to_ref());
    // A list from before says nothing about the model.
    let path = d.config.path().join("preferences.toml");
    let mut table: toml::Table = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let entry = table["handwriting"]["hands"][0].as_table_mut().unwrap();
    assert!(entry.remove("model").is_some());
    fs::write(&path, toml::to_string(&table).unwrap()).unwrap();
    assert_eq!(list(&d).hands[0].name, "Marta");
}

#[test]
fn a_broken_entry_loses_only_itself() {
    let d = dirs();
    let text = format!(
        "theme = \"Light\"\n[handwriting]\nlast = \"{OLD}\"\nhands = [3, {{ id = \"../../x\" }}, {{ name = \"no id\" }}, {{ id = \"{OLD}\", passed = -1 }}, {{ id = \"{OLD}\", name = \"twice\" }}, {{ id = \"aaaaaaaaaaaa\", name = \"b\", letters_from = \"c\", passed = 1, tries = 2 }}]\n"
    );
    fs::write(d.config.path().join("preferences.toml"), text).unwrap();
    let l = list(&d);
    let seen: Vec<_> = (l.hands.iter())
        .map(|h| (h.id.as_str(), &*h.name, &*h.letters_from, h.passed))
        .collect();
    assert_eq!(
        seen,
        [
            (OLD, "My own model", "My own model", 0),
            ("aaaaaaaaaaaa", "b", "c", 1)
        ]
    );
    assert_eq!(l.last, HandId::parse(OLD));
    // A hand that is not in the list is none.
    let text = "[handwriting]\nlast = \"bbbbbbbbbbbb\"\nhands = 7\n";
    fs::write(d.config.path().join("preferences.toml"), text).unwrap();
    assert_eq!(list(&d), HandwritingPrefs::default());
}

#[test]
fn a_name_is_in_no_debug_text() {
    let hand = Hand {
        name: "Secret".into(),
        letters_from: "Secret".into(),
        ..made_up(1)
    };
    let mut p = Preferences::default();
    p.handwriting.add(hand);
    assert!(!format!("{p:?}").contains("Secret"));
}

// ------------------------------------------------- no model is lost

#[test]
fn the_sweep_keeps_every_hand_of_the_list() {
    let d = dirs();
    let all: Vec<Hand> = (1..5)
        .map(|n| add(&d, &format!("{n}.fchw"), &other(n)))
        .collect();
    // One was picked and never stored.
    drop(take(&d, &list(&d), &put(&d, "left.fchw", &other(9))).unwrap());
    assert_eq!(models(&d).len(), 5);
    own::sweep(d.config.path());
    assert_eq!(models(&d), sorted(&all.iter().collect::<Vec<_>>()));
}

#[test]
fn a_list_that_cannot_be_read_deletes_no_model() {
    let prefs = |d: &Dirs| d.config.path().join("preferences.toml");
    type Break = fn(&Path);
    let breaks: [(&str, Break); 6] = [
        ("gone", |p| fs::remove_file(p).unwrap()),
        ("empty", |p| fs::write(p, "").unwrap()),
        ("no toml", |p| fs::write(p, "theme = ").unwrap()),
        ("no text", |p| fs::write(p, [0xff, 0xfe, 0]).unwrap()),
        ("no list", |p| {
            fs::write(p, "[handwriting]\nhands = 7\n").unwrap();
        }),
        ("broken ids", |p| {
            let text = fs::read_to_string(p).unwrap();
            let first = text.find("id = \"").unwrap() + 6;
            fs::write(p, format!("{}X{}", &text[..first], &text[first + 1..])).unwrap();
        }),
    ];
    for (what, broken) in breaks {
        let d = dirs();
        for n in 1..4 {
            add(&d, &format!("{n}.fchw"), &other(n));
        }
        own::sweep(d.config.path());
        let before = models(&d);
        broken(&prefs(&d));
        own::sweep(d.config.path());
        assert_eq!(models(&d), before, "{what}");
        // FlatCraft writes what it could read, and the person adds another.
        let now = Preferences::load(d.config.path());
        let (_, r) = Preferences::update(d.config.path(), &now, |p| p.auto_reload = true);
        r.unwrap();
        own::sweep(d.config.path());
        let new = add(&d, "new.fchw", &other(8));
        own::sweep(d.config.path());
        let mut after = before.clone();
        after.push(new.id.file());
        after.sort();
        assert_eq!(models(&d), after, "{what}");
    }
}

/// FlatCraft holds the hand it writes with as long as it runs, and the
/// preferences are lost at the end of it.
fn is_safe(d: &Dirs, hand: &Hand, hold: Option<own::Hold>) {
    let config = d.config.path();
    own::sweep(config);
    fs::remove_file(config.join("preferences.toml")).unwrap();
    drop(hold);
    own::sweep(config);
    assert_eq!(models(d), [hand.id.file()]);
}

/// A crash came between the mark and the list without the hand.
#[test]
fn the_sweep_clears_the_mark_of_a_hand_in_use() {
    let d = dirs();
    let hand = add(&d, "mine.fchw", &other(1));
    let hold = own::hold(d.config.path(), &hand.id);
    assert!(hold.is_some());
    fs::write(folder(&d).join(format!("{}.gone", hand.id)), b"").unwrap();
    own::sweep(d.config.path());
    assert!(files(&d, ".gone").is_empty());
    is_safe(&d, &hand, hold);
}

/// Its file is lost and the person picks it again: the list stays the same,
/// so nothing is stored.
#[test]
fn a_lost_model_picked_again_is_wanted() {
    let d = dirs();
    let hand = add(&d, "mine.fchw", &other(1));
    let hold = own::hold(d.config.path(), &hand.id);
    assert!(hold.is_some());
    fs::remove_file(own::path(d.config.path(), &hand.id)).unwrap();
    let again = take(&d, &list(&d), &put(&d, "mine.fchw", &other(1))).unwrap();
    assert_eq!(again.hand, hand);
    assert!(files(&d, ".gone").is_empty());
    drop(again);
    is_safe(&d, &hand, hold);
}

/// It is only in the list of a window that never stored it.
#[test]
fn a_draft_does_not_keep_a_model() {
    let d = dirs();
    let file = put(&d, "mine.fchw", &other(1));
    let new = take(&d, &list(&d), &file).unwrap();
    let mut draft = list(&d);
    draft.add(new.hand.clone());
    fs::remove_file(own::path(d.config.path(), &new.hand.id)).unwrap();
    drop(new);
    drop(take(&d, &draft, &file).unwrap());
    own::sweep(d.config.path());
    assert!(models(&d).is_empty());
}

/// Two Settings windows with the same list open, each with a new hand.
#[test]
fn two_windows_add_at_once() {
    let d = dirs();
    let first = add(&d, "first.fchw", &other(1));
    let base = list(&d);
    let window = |name: &str, n: u8| {
        let new = take(&d, &base, &put(&d, name, &other(n))).unwrap();
        let mut draft = base.clone();
        draft.last = Some(new.hand.id.clone());
        draft.add(new.hand.clone());
        (draft, new)
    };
    let (one, a) = window("mine.fchw", 2);
    let (mut two, b) = window("mine.fchw", 3);
    two.remove(&first.id);
    store(&d, |l| l.merge(&one, &base));
    own::sweep(d.config.path());
    store(&d, |l| l.merge(&two, &base));
    let l = list(&d);
    let names: Vec<&str> = l.hands.iter().map(|h| &*h.name).collect();
    assert_eq!(names, ["mine", "mine 2"]);
    assert_eq!(l.last, Some(b.hand.id.clone()));
    let both = sorted(&[&a.hand, &b.hand]);
    drop((a, b));
    own::sweep(d.config.path());
    assert_eq!(models(&d), both);
}

/// The very same moment: nobody writes over what the other one stored.
#[test]
fn two_windows_store_at_the_same_moment() {
    let d = dirs();
    add(&d, "first.fchw", &other(1));
    let config = d.config.path();
    std::thread::scope(|s| {
        for window in 0..2 {
            s.spawn(move || {
                for n in 0..6 {
                    let now = Preferences::load(config);
                    let hand = made_up(100 * window + n + 1);
                    let (_, r) =
                        Preferences::update(config, &now, |p| p.handwriting.add(hand.clone()));
                    r.unwrap();
                }
            });
        }
    });
    assert_eq!(list(&d).hands.len(), 13);
}

#[test]
fn a_rename_meets_a_change_of_another_window() {
    let mut base = HandwritingPrefs::default();
    (1..4).for_each(|n| base.add(made_up(n)));
    let mut draft = base.clone();
    draft.hands[0].name = "new".into();
    draft.hands[1].name = "gone".into();
    // Meanwhile the second one was removed, and the third has the new name.
    let mut stored = base.clone();
    stored.remove(&base.hands[1].id);
    stored.hands[1].name = "new".into();
    stored.merge(&draft, &base);
    let names: Vec<&str> = stored.hands.iter().map(|h| &*h.name).collect();
    assert_eq!(names, ["new 2", "new"]);
}

#[test]
fn remove_deletes_the_copy_only() {
    let d = dirs();
    let (one, two) = (
        add(&d, "one.fchw", &other(1)),
        add(&d, "two.fchw", &other(2)),
    );
    store(&d, |l| l.last = Some(one.id.clone()));
    // Another window still writes with it.
    let hold = own::hold(d.config.path(), &one.id);
    assert!(hold.is_some());
    store(&d, |l| l.remove(&one.id));
    assert_eq!(list(&d).last, None);
    own::sweep(d.config.path());
    assert_eq!(models(&d), sorted(&[&one, &two]));
    // It goes with the next look, also after a new start.
    drop(hold);
    own::sweep(d.config.path());
    assert_eq!(models(&d), [two.id.file()]);
    assert_eq!(fs::read(d.out.path().join("one.fchw")).unwrap(), other(1));
    // What FlatCraft did not write stays.
    fs::write(folder(&d).join("notes.txt"), b"mine").unwrap();
    own::sweep(d.config.path());
    assert!(folder(&d).join("notes.txt").exists());
}

#[test]
fn a_sample_is_strokes_of_the_hand() {
    let d = dirs();
    let id = HandId::parse(OLD).unwrap();
    fs::create_dir_all(folder(&d)).unwrap();
    let line = Strokes {
        paths: Arc::new(vec![vec![[0.1, -1.0], [1.0 / 3.0, 0.0]], vec![[2.5, 0.0]]]),
        hard_to_read: true,
    };
    // A later look writes the one of a model from 0.5.0.
    hands::keep_sample(d.config.path(), &id, &line).unwrap();
    assert_eq!(hands::load_sample(d.config.path(), &id), Some(line));
}
