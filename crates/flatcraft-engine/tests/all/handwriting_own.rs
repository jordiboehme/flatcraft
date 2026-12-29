//! A model of one's own: files from strangers become a model or are
//! refused, and nothing in use changes before the person says so. The
//! files are tiny networks of random numbers from Gargot's own tests
//! (MPL-2.0, like FlatCraft), and hold nothing of Ductus. Nobody could read
//! what they write, so the tests hand in the measuring.

use crate::common;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use common::{Dirs, dirs, run, session};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::handwriting::hands::{Hand, HandId};
use flatcraft_engine::handwriting::own::{
    self, Control, Imported, MeasureError, Model, NotImported, Pick, Readable, import,
    import_measured,
};
use flatcraft_engine::handwriting::{self as hand, Handwriter, OWN_BROKEN, Ready, sample};
use flatcraft_engine::prefs::{HandwritingPrefs, Preferences};
use flatcraft_engine::session::{CommandError, Origin, Session};
use serde_json::{Value, json};

const STAYS: &str = "The list stays as it is.";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Every word could be read, or nearly.
fn readable(model: Model, _: &Control) -> Result<(Model, Readable), MeasureError> {
    let readable = Readable {
        passed: 37,
        tries: 40,
    };
    Ok((model, readable))
}

/// The fixture as a file of its own for `name`: the same networks, with the
/// name as the comment at the end of the zip. Another file is another hand.
fn file_for(fixture_name: &str, name: &str) -> Vec<u8> {
    let mut bytes = fs::read(fixture(fixture_name)).unwrap();
    let end = bytes.len() - 2;
    assert_eq!(bytes[end..], [0, 0], "it has a comment already");
    bytes.truncate(end);
    bytes.extend((name.len() as u16).to_le_bytes());
    bytes.extend(name.as_bytes());
    bytes
}

fn copied(d: &Dirs, fixture_name: &str, name: &str) -> PathBuf {
    let to = d.out.path().join(name);
    fs::write(&to, file_for(fixture_name, name)).unwrap();
    to
}

fn take(config: &Path, pick: &Pick) -> Result<Imported, NotImported> {
    let tiny = fixture("tiny.fchw");
    import_measured(
        config,
        Some(&tiny),
        pick,
        &empty(),
        &Control::new(),
        &readable,
    )
}

/// The list of somebody who added nothing yet.
fn empty() -> HandwritingPrefs {
    HandwritingPrefs::default()
}

fn writer_as(d: &Dirs, name: &str) -> Imported {
    let file = copied(d, "writer.pth", name);
    take(d.config.path(), &Pick::Writer(file)).unwrap()
}

/// The models in the folder of `config`.
fn models(config: &Path) -> Vec<String> {
    let Ok(all) = fs::read_dir(config.join("handwriting")) else {
        return Vec::new();
    };
    let names = all.map(|e| e.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names.filter(|n| n.ends_with(".fchw")).collect();
    names.sort();
    names
}

/// Everything in the folder of `config`.
fn everything(config: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all = Vec::new();
    let mut folders = vec![config.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for e in fs::read_dir(folder).unwrap() {
            let path = e.unwrap().path();
            match path.is_dir() {
                true => folders.push(path),
                false => all.push((path.clone(), fs::read(&path).unwrap())),
            }
        }
    }
    all.sort();
    all
}

/// A list of only this one, which writes.
fn chosen(hand: &Hand) -> HandwritingPrefs {
    HandwritingPrefs {
        last: Some(hand.id.clone()),
        hands: vec![hand.clone()],
    }
}

fn choose(s: &mut Session, choice: HandwritingPrefs) {
    s.update_prefs(|p| p.handwriting = choice).unwrap();
}

/// A session that writes with the tiny model, unless the person chose
/// their own.
fn with_tiny(d: &Dirs) -> Session {
    let mut s = session(d);
    s.set_handwriter(Handwriter::from_file(fixture("tiny.fchw")));
    s
}

fn write(s: &mut Session, line: &str) -> Result<Value, CommandError> {
    let params = json!({ "lines": [line], "at": { "x": 40.0, "y": 60.0 } });
    s.execute("object.handwriting", params, Origin::User)
}

/// The name of the model that wrote the first line of the handwriting `r`
/// tells of. A line of an own hand has only its id.
fn hand_of(s: &Session, r: &Value) -> String {
    let o = s.doc().document.get(ObjectId(r["id"].as_u64().unwrap()));
    let model = &o.unwrap().handwriting.as_ref().unwrap().lines[0].model;
    let hand = HandId::parse(model).map(|id| s.prefs.handwriting.find(&id).unwrap());
    hand.map_or(model, |h| &h.letters_from).clone()
}

fn refused(why: &str) -> Option<NotImported> {
    Some(NotImported::Refused(format!("{why} {STAYS}")))
}

// ------------------------------------------------- import

#[test]
fn a_writer_file_becomes_a_model() {
    let d = dirs();
    let config = d.config.path();
    let picked = writer_as(&d, "My hand.pth");
    let m = &picked.hand;
    assert_eq!((&*m.name, m.passed, m.tries), ("My hand", 37, 40));
    assert_eq!(models(config), [m.id.file()]);
    let bytes = fs::read(own::path(config, &m.id)).unwrap();
    assert_eq!(Model::from_bytes(&bytes).unwrap().name(), "My hand");
    assert!(Preferences::load(config).handwriting == HandwritingPrefs::default());
}

#[test]
fn a_pair_works_without_the_built_in_one() {
    let d = dirs();
    let pair = |writer: &str, reader: &str| Pick::Pair {
        writer: fixture(writer),
        reader: fixture(reader),
    };
    let import = |pick: &Pick| {
        import_measured(
            d.config.path(),
            None,
            pick,
            &empty(),
            &Control::new(),
            &readable,
        )
        .map(|i| i.hand)
    };
    let m = import(&pair("writer.pth", "reader.pth")).unwrap();
    assert_eq!(m.name, "writer");
    assert_eq!(models(d.config.path()), [m.id.file()]);
    // The wrong way round, and the same one twice.
    assert_eq!(
        import(&pair("reader.pth", "writer.pth")).err(),
        refused("This file reads writing, it does not write. Pick the other one.")
    );
    assert_eq!(
        import(&pair("writer.pth", "writer.pth")).err(),
        refused(
            "This is the same file twice. Pick the one that writes first, then the one that reads."
        )
    );
    // Two that write, the second one where the one that reads belongs.
    let mut other = fs::read(fixture("writer.pth")).unwrap();
    let middle = other.len() / 2;
    other[middle] ^= 1;
    let second = d.out.path().join("second.pth");
    fs::write(&second, other).unwrap();
    let writers = Pick::Pair {
        writer: fixture("writer.pth"),
        reader: second,
    };
    assert_eq!(
        import(&writers).err(),
        refused(
            "The second file writes, it does not read writing. Pick both again, the one that reads (recognizer.pth) second."
        )
    );
    // One file alone needs the built-in one.
    let alone = Pick::Writer(fixture("writer.pth"));
    assert_eq!(import(&alone).err(), Some(NotImported::BuiltIn));
}

#[test]
fn a_damaged_built_in_model_asks_for_the_pair() {
    let d = dirs();
    let bad = d.out.path().join("bad.fchw");
    let bytes = fs::read(fixture("tiny.fchw")).unwrap();
    fs::write(&bad, &bytes[..bytes.len() / 2]).unwrap();
    let pick = Pick::Writer(fixture("writer.pth"));
    let r = import_measured(
        d.config.path(),
        Some(&bad),
        &pick,
        &empty(),
        &Control::new(),
        &readable,
    );
    assert_eq!(r.err(), Some(NotImported::BuiltIn));
    assert!(everything(d.config.path()).is_empty());
}

#[test]
fn refused_files_change_nothing() {
    let d = dirs();
    let config = d.config.path();
    let before = Preferences {
        developer: true,
        handwriting: chosen(&writer_as(&d, "old.pth").hand),
        ..Preferences::default()
    };
    before.save(config).unwrap();
    let folder = everything(config);
    let file = |name: &str, bytes: &[u8]| {
        let path = d.out.path().join(name);
        fs::write(&path, bytes).unwrap();
        path
    };
    let writer = fs::read(fixture("writer.pth")).unwrap();
    let not_ductus = "This is not a model file from Notedown, Gargot or Ductus.";
    let tiny = fs::read(fixture("tiny.fchw")).unwrap();
    let cases = [
        (file("text.pth", b"Dear Ductus"), not_ductus),
        (file("cut.pth", &writer[..writer.len() / 2]), not_ductus),
        (file("empty.pth", b""), not_ductus),
        (
            file("cut.fchw", &tiny[..tiny.len() / 2]),
            "This file is damaged or not complete.",
        ),
        (
            fixture("reader.pth"),
            "This file reads writing, it does not write. Pick the other one.",
        ),
        (
            d.out.path().join("gone.pth"),
            "The file cannot be read: it is not there any more.",
        ),
        (
            d.out.path().to_path_buf(),
            "The file cannot be read: it is not a file.",
        ),
    ];
    for (path, why) in cases {
        let r = take(config, &Pick::Writer(path.clone()));
        assert_eq!(r.err(), refused(why), "{}", path.display());
        assert_eq!(everything(config), folder, "{}", path.display());
    }
    // The real measuring: nobody can read what random numbers write.
    let tiny = fixture("tiny.fchw");
    let pick = Pick::Writer(fixture("writer.pth"));
    let r = import(config, Some(&tiny), &pick, &empty(), &Control::new());
    assert_eq!(
        r.err(),
        refused("What this model writes cannot be read, so it is not used.")
    );
    assert_eq!(everything(config), folder);
    assert_eq!(Preferences::load(config), before);
}

/// The file is only as large as it says: nothing of it is on the disk.
#[test]
fn a_huge_file_is_not_read() {
    let d = dirs();
    let path = d.out.path().join("huge.pth");
    File::create(&path)
        .unwrap()
        .set_len((512 << 20) + 1)
        .unwrap();
    assert_eq!(
        take(d.config.path(), &Pick::Writer(path)).err(),
        refused("The file cannot be read: it is larger than 512 MB.")
    );
}

#[test]
fn a_model_that_breaks_the_engine_is_refused() {
    let d = dirs();
    let pick = Pick::Writer(fixture("writer.pth"));
    let tiny = fixture("tiny.fchw");
    let breaks = |_: Model, _: &Control| panic!("a stranger's numbers");
    let r = import_measured(
        d.config.path(),
        Some(&tiny),
        &pick,
        &empty(),
        &Control::new(),
        &breaks,
    );
    assert_eq!(r.err(), refused("This file is damaged or not complete."));
    assert!(everything(d.config.path()).is_empty());
}

#[test]
fn a_copy_that_cannot_be_kept_is_told() {
    let d = dirs();
    // No folder can be made where a file is.
    fs::write(d.config.path().join("handwriting"), b"in the way").unwrap();
    let r = take(d.config.path(), &Pick::Writer(fixture("writer.pth")));
    let Some(NotImported::Refused(why)) = r.err() else {
        panic!("it was kept");
    };
    assert!(
        why.starts_with("FlatCraft cannot keep a copy of the file: "),
        "{why}"
    );
    assert!(why.ends_with(STAYS) && !why.contains("os error"), "{why}");
}

#[test]
fn stop_leaves_nothing() {
    let d = dirs();
    let config = d.config.path();
    let tiny = fixture("tiny.fchw");
    let pick = Pick::Writer(fixture("writer.pth"));
    // Before it starts, while it measures, and right at the end.
    let before = Control::new();
    before.cancel();
    let r = import(config, Some(&tiny), &pick, &empty(), &before);
    assert_eq!(r.err(), Some(NotImported::Stopped));
    let during = |m: Model, c: &Control| {
        c.cancel();
        m.measured(c)
    };
    let late = |m: Model, c: &Control| {
        c.cancel();
        readable(m, c)
    };
    for measure in [&during as &own::Measure, &late] {
        let r = import_measured(
            config,
            Some(&tiny),
            &pick,
            &empty(),
            &Control::new(),
            measure,
        );
        assert_eq!(r.err(), Some(NotImported::Stopped));
    }
    assert!(everything(config).is_empty());
}

#[test]
fn the_name_is_that_of_the_file() {
    let long = "x".repeat(120);
    for (file, name) in [
        ("Marta's Schrift ß 手.pth", "Marta's Schrift ß 手"),
        ("a.b.pth", "a.b"),
        ("\u{202e}evil\n\tname .pth", "evil name"),
        ("  .pth", "My own model"),
        ("\u{200b}.pth", "My own model"),
        (&format!("{long}.pth"), &long[..60]),
    ] {
        assert_eq!(own::name_of(Path::new(file)), name, "{file:?}");
    }
}

#[test]
fn the_same_file_twice_is_one_model() {
    let d = dirs();
    let (one, two) = (writer_as(&d, "hand.pth"), writer_as(&d, "hand.pth"));
    assert_eq!(one.hand, two.hand);
    assert_eq!(models(d.config.path()).len(), 1);
    // One of them is dropped, the other one still counts on it.
    drop(two);
    own::sweep(d.config.path());
    assert_eq!(models(d.config.path()).len(), 1);
    drop(one);
    own::sweep(d.config.path());
    assert!(models(d.config.path()).is_empty());
}

// ------------------------------------------------- sweep

#[test]
fn sweep_keeps_what_somebody_uses() {
    let d = dirs();
    let config = d.config.path();
    let named = writer_as(&d, "named.pth").hand;
    Preferences {
        // Also while Built-in is chosen: the person may switch back.
        handwriting: HandwritingPrefs {
            last: None,
            hands: vec![named.clone()],
        },
        ..Preferences::default()
    }
    .save(config)
    .unwrap();
    // Another window has just picked one, and one nobody wants.
    let picked = writer_as(&d, "picked.pth");
    let left = writer_as(&d, "left.pth").hand;
    let folder = config.join("handwriting");
    // What FlatCraft did not write stays.
    fs::write(folder.join("notes.txt"), b"mine").unwrap();
    fs::write(folder.join("ductus-base-1.fchw"), b"mine").unwrap();
    // A write that a crash cut off, and one that runs.
    let temp = |n: u32| folder.join(format!(".{}.4294967295.{n}.tmp", left.id.file()));
    fs::write(temp(1), b"half").unwrap();
    let old = SystemTime::now() - Duration::from_secs(2 * 3600);
    let f = File::options().write(true).open(temp(1)).unwrap();
    f.set_modified(old).unwrap();
    drop(f);
    fs::write(temp(2), b"half").unwrap();

    own::sweep(config);
    let mut kept = vec![
        named.id.file(),
        picked.hand.id.file(),
        "ductus-base-1.fchw".into(),
    ];
    kept.sort();
    assert_eq!(models(config), kept);
    assert!(folder.join("notes.txt").exists());
    assert!(!temp(1).exists() && temp(2).exists());
}

/// Broken preferences do not say which model they name.
#[test]
fn sweep_waits_while_the_preferences_cannot_be_read() {
    let d = dirs();
    let config = d.config.path();
    let file = writer_as(&d, "hand.pth").hand.id.file();
    fs::write(config.join("preferences.toml"), "theme = ").unwrap();
    own::sweep(config);
    assert_eq!(models(config), [file]);
}

/// The person's model, chosen and stored, as the only copy.
fn stored_choice(d: &Dirs) -> Hand {
    let model = writer_as(d, "mine.pth").hand;
    choose(&mut with_tiny(d), chosen(&model));
    model
}

/// What the preferences on disk say, changed by `change`.
fn rewrite_prefs(config: &Path, change: impl FnOnce(&str) -> String) {
    let path = config.join("preferences.toml");
    let text = fs::read_to_string(&path).unwrap();
    let new = change(&text);
    assert_ne!(new, text);
    fs::write(&path, new).unwrap();
}

/// A start of FlatCraft: it reads the preferences, sweeps, and stores
/// another preference.
fn start(d: &Dirs) -> Preferences {
    let config = d.config.path();
    let mut s = with_tiny(d);
    s.prefs = Preferences::load(config);
    own::sweep(config);
    s.update_prefs(|p| p.auto_reload = !p.auto_reload).unwrap();
    own::sweep(config);
    s.prefs.clone()
}

#[test]
fn a_broken_line_in_the_preferences_keeps_the_only_copy() {
    let d = dirs();
    let model = stored_choice(&d);
    rewrite_prefs(d.config.path(), |t| format!("theme = \n{t}"));
    assert_eq!(start(&d).handwriting, HandwritingPrefs::default());
    assert_eq!(models(d.config.path()), [model.id.file()]);
}

#[test]
fn a_missing_number_loses_only_the_number() {
    let d = dirs();
    let model = stored_choice(&d);
    let without = |t: &str, key: &str| -> String {
        let lines = t.lines().filter(|l| !l.starts_with(key));
        lines.map(|l| format!("{l}\n")).collect()
    };
    rewrite_prefs(d.config.path(), |t| without(t, "passed"));
    let left = Hand { passed: 0, ..model };
    assert_eq!(start(&d).handwriting, chosen(&left));
    assert_eq!(
        models(d.config.path()),
        std::slice::from_ref(&left.id.file())
    );
    // Without the id nobody knows which model it was.
    rewrite_prefs(d.config.path(), |t| without(t, "id"));
    assert_eq!(start(&d).handwriting, HandwritingPrefs::default());
    assert_eq!(models(d.config.path()), [left.id.file()]);
}

/// An older FlatCraft drops the table when it stores.
#[test]
fn a_table_that_is_gone_keeps_the_only_copy() {
    let d = dirs();
    let model = stored_choice(&d);
    rewrite_prefs(d.config.path(), |t| {
        t[..t.find("[handwriting]").or(t.find("[[handwriting")).unwrap()].to_owned()
    });
    start(&d);
    assert_eq!(models(d.config.path()), [model.id.file()]);
}

#[test]
fn missing_preferences_keep_the_only_copy() {
    let d = dirs();
    let model = stored_choice(&d);
    fs::remove_file(d.config.path().join("preferences.toml")).unwrap();
    start(&d);
    assert_eq!(models(d.config.path()), [model.id.file()]);
    // A pick that was given up goes, and only that.
    drop(writer_as(&d, "left.pth"));
    own::sweep(d.config.path());
    assert_eq!(models(d.config.path()), [model.id.file()]);
    // Also with another one in the list it stays: nobody gave it up.
    let new = writer_as(&d, "new.pth").hand;
    choose(&mut with_tiny(&d), chosen(&new));
    own::sweep(d.config.path());
    let mut both = [model.id.file(), new.id.file()];
    both.sort();
    assert_eq!(models(d.config.path()), both);
}

#[test]
fn sweep_makes_no_folder() {
    let d = dirs();
    own::sweep(d.config.path());
    assert!(everything(d.config.path()).is_empty());
    assert!(!d.config.path().join("handwriting").exists());
}

/// A window that did not read the new choice yet reads it before it writes,
/// and it keeps no model of a hand that was removed.
#[test]
fn another_window_writes_with_the_new_choice() {
    let d = dirs();
    let config = d.config.path();
    let old = writer_as(&d, "old.pth").hand;
    let mut mine = with_tiny(&d);
    choose(&mut mine, chosen(&old));
    let mut other = with_tiny(&d);
    other.watch_prefs_file();
    other.prefs = Preferences::load(config);
    choose(&mut other, chosen(&old));
    let r = write(&mut other, "abc").unwrap();
    assert_eq!(hand_of(&other, &r), "old");
    // It has looked at the file just now, so a frame does not.
    let hour = Duration::from_secs(3600);
    other.refresh_prefs(Instant::now() + hour);

    let new = writer_as(&d, "new.pth");
    choose(&mut mine, chosen(&new.hand));
    drop(new);
    own::sweep(config);
    let file = mine.prefs.handwriting.chosen().unwrap().id.file();
    assert_eq!(models(config), [file]);
    let r = write(&mut other, "abc").unwrap();
    assert_eq!(hand_of(&other, &r), "new");
}

// ------------------------------------------------- preferences

fn load(text: &str) -> Preferences {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("preferences.toml"), text).unwrap();
    Preferences::read(dir.path()).unwrap()
}

#[test]
fn old_preferences_load() {
    let v010 =
        "theme = \"Dark\"\npanel_objects = \"open\"\nrecent_projects = [\"/tmp/a.flatcraft\"]\n";
    let v040 = "theme = \"Light\"\npanel_jobs = \"open\"\nroll_start_gap_mm = 7.0\noffer_save = false\n\n[snap]\non = false\ndistance_px = 9.0\n";
    for text in [v010, v040] {
        let p = load(text);
        assert_eq!(p.handwriting, HandwritingPrefs::default());
        assert!(p.handwriting.last.is_none() && p.handwriting.hands.is_empty());
        let dir = tempfile::tempdir().unwrap();
        p.save(dir.path()).unwrap();
        let saved = fs::read_to_string(dir.path().join("preferences.toml")).unwrap();
        assert!(!saved.contains("handwriting]") && !saved.contains("handwriting ="));
        assert_eq!(Preferences::load(dir.path()), p);
    }
    let p = Preferences {
        handwriting: chosen(&hand("0123456789ab", "Marta \"M\" ß")),
        ..Preferences::default()
    };
    let dir = tempfile::tempdir().unwrap();
    p.save(dir.path()).unwrap();
    assert_eq!(Preferences::load(dir.path()), p);
}

#[test]
fn a_broken_field_reads_as_built_in() {
    let model = |file: &str| {
        format!("own = true\nmodel = {{ file = '{file}', name = \"x\", passed = 1, tries = 2 }}")
    };
    for handwriting in [
        "handwriting = 7".to_string(),
        "handwriting = \"own\"".into(),
        "[handwriting]\nown = \"yes\"".into(),
        "[handwriting]\nown = true".into(),
        "[handwriting]\nown = true\nmodel = 3".into(),
        "[handwriting]\nown = true\nmodel = { file = 3 }".into(),
        // Only a name in the folder, never a way out of it.
        format!("[handwriting]\n{}", model("../../secret.fchw")),
        format!("[handwriting]\n{}", model("/etc/passwd")),
        format!("[handwriting]\n{}", model("..\\x.fchw")),
        format!("[handwriting]\n{}", model("")),
    ] {
        let p = load(&format!("theme = \"Light\"\n{handwriting}\n"));
        assert_eq!(p.handwriting, HandwritingPrefs::default(), "{handwriting}");
        assert_eq!(p.theme, flatcraft_engine::prefs::Theme::Light);
    }
    let good = load(&format!("[handwriting]\n{}\n", model("0123456789ab.fchw")));
    assert!(good.handwriting.chosen().is_some());
}

// ------------------------------------------------- the choice counts

#[test]
fn the_next_line_has_the_new_hand() {
    let d = dirs();
    let mut s = with_tiny(&d);
    let first = write(&mut s, "abc").unwrap();
    assert_eq!(hand_of(&s, &first), "tiny");
    let was = s.doc().document.objects[0].clone();

    let picked = writer_as(&d, "mine.pth");
    choose(&mut s, chosen(&picked.hand));
    assert_eq!(s.handwriter.ready(), Ready::NotLoaded);
    let second = write(&mut s, "abc").unwrap();
    assert_eq!(hand_of(&s, &second), "mine");
    assert!(s.doc().document.objects[0].shares_with(&was));
    assert_eq!(hand_of(&s, &first), "tiny");

    // Another preference does not load it anew.
    let loaded = Ready::Yes {
        model: "mine".into(),
    };
    s.update_prefs(|p| p.auto_reload = true).unwrap();
    assert_eq!(s.handwriter.ready(), loaded);
    // Back to the built-in one, which keeps the own model for later.
    s.update_prefs(|p| p.handwriting.last = None).unwrap();
    let r = write(&mut s, "abc").unwrap();
    assert_eq!(hand_of(&s, &r), "tiny");
}

#[test]
fn a_new_session_starts_with_the_choice() {
    let d = dirs();
    let mut s = with_tiny(&d);
    let picked = writer_as(&d, "mine.pth");
    choose(&mut s, chosen(&picked.hand));
    let prefs = Preferences::load(d.config.path());
    let profiles = flatcraft_device::ProfileStore::load(d.config.path()).unwrap();
    let mut s = Session::new(profiles, prefs, false, d.config.path().to_path_buf());
    s.set_handwriter(Handwriter::from_file(fixture("tiny.fchw")));
    let r = write(&mut s, "abc").unwrap();
    assert_eq!(hand_of(&s, &r), "mine");
}

/// The preferences as 0.5.0 wrote them, and its copy of the model.
#[test]
fn the_own_model_of_0_5_0_goes_on_writing() {
    let d = dirs();
    let config = d.config.path();
    let file = copied(&d, "writer.pth", "Marta.pth");
    let made = take(config, &Pick::Writer(file)).unwrap();
    let old = config.join("handwriting/0123456789ab.fchw");
    fs::rename(own::path(config, &made.hand.id), &old).unwrap();
    drop(made);
    for (own, writes) in [(true, "Marta"), (false, "tiny")] {
        let text = format!(
            "[handwriting]\nown = {own}\n\n[handwriting.model]\nfile = \"0123456789ab.fchw\"\nname = \"Marta\"\npassed = 37\ntries = 40\n"
        );
        fs::write(config.join("preferences.toml"), text).unwrap();
        let prefs = Preferences::load(config);
        let profiles = flatcraft_device::ProfileStore::load(config).unwrap();
        let mut s = Session::new(profiles, prefs, false, config.to_path_buf());
        s.set_handwriter(Handwriter::from_file(fixture("tiny.fchw")));
        let r = write(&mut s, "abc").unwrap();
        assert_eq!(hand_of(&s, &r), writes);
    }
    assert!(old.exists());
}

#[test]
fn a_lost_own_model_is_never_replaced_silently() {
    let d = dirs();
    let picked = writer_as(&d, "mine.pth");
    let path = d
        .config
        .path()
        .join("handwriting")
        .join(picked.hand.id.file());
    let bytes = fs::read(&path).unwrap();
    let mut s = with_tiny(&d);
    fs::remove_file(&path).unwrap();
    choose(&mut s, chosen(&picked.hand));
    assert!(matches!(s.handwriter.ready(), Ready::OwnBroken(_)));
    let why = CommandError::Refused(OWN_BROKEN.into());
    assert_eq!(write(&mut s, "abc"), Err(why.clone()));
    // Damaged.
    fs::write(&path, &bytes[..99]).unwrap();
    assert_eq!(write(&mut s, "abc"), Err(why));
    assert!(matches!(s.handwriter.ready(), Ready::OwnBroken(_)));
    assert!(s.doc().document.objects.is_empty());
    // Picked again, it is the same file: it counts at once.
    writer_as(&d, "mine.pth");
    s.update_prefs(|_| ()).unwrap();
    assert_eq!(s.handwriter.ready(), Ready::NotLoaded);
    run(
        &mut s,
        "object.handwriting",
        json!({ "lines": ["abc"], "at": { "x": 40.0, "y": 60.0 } }),
    );
}

/// The choice in the preferences stays the same, so nothing there tells.
#[test]
fn a_lost_model_picked_again_counts_in_every_window() {
    let d = dirs();
    let config = d.config.path();
    let picked = writer_as(&d, "mine.pth");
    let path = own::path(config, &picked.hand.id);
    let mut other = with_tiny(&d);
    other.watch_prefs_file();
    choose(&mut other, chosen(&picked.hand));
    drop(picked);
    let hour = Duration::from_secs(3600);
    // Lost, and then damaged.
    for (n, left) in [None, Some(&b"FCHW"[..])].into_iter().enumerate() {
        let now = Instant::now() + hour * (3 * n as u32);
        match left {
            None => fs::remove_file(&path).unwrap(),
            Some(bytes) => fs::write(&path, bytes).unwrap(),
        }
        choose(&mut other, HandwritingPrefs::default());
        choose(&mut other, other_choice(&path));
        let turn = other.handwriter.take(Origin::User).unwrap();
        assert!(turn.load(Some(&path)).is_err());
        drop(turn);
        // As long as nothing happens to the file, nothing is tried.
        other.refresh_prefs(now + hour);
        assert!(matches!(other.handwriter.ready(), Ready::OwnBroken(_)));
        writer_as(&d, "mine.pth");
        other.refresh_prefs(now + 2 * hour);
        assert_eq!(other.handwriter.ready(), Ready::NotLoaded);
        let turn = other.handwriter.take(Origin::User).unwrap();
        assert_eq!(turn.load(Some(&path)).unwrap().0, "mine");
    }
}

/// The choice of the model in the file `path`.
fn other_choice(path: &Path) -> HandwritingPrefs {
    chosen(&hand(path.file_stem().unwrap().to_str().unwrap(), "mine"))
}

fn hand(id: &str, name: &str) -> Hand {
    Hand {
        id: HandId::parse(id).unwrap(),
        name: name.into(),
        passed: 37,
        tries: 40,
        sample: None,
        letters_from: name.into(),
        model: None,
    }
}

/// The one who writes goes on with the hand it began with, and the next
/// one gets the new hand.
#[test]
fn a_switch_while_it_writes_counts_for_the_next_one() {
    let d = dirs();
    let mut s = with_tiny(&d);
    let picked = writer_as(&d, "mine.pth");
    let ask = hand::Ask {
        lines: Some(vec!["abc".into()]),
        ..hand::Ask::new(hand::Target::New { at: [40.0, 60.0] })
    };
    let job = hand::begin(&s, s.doc().id(), ask).unwrap();
    choose(&mut s, chosen(&picked.hand));
    let turn = s.handwriter.take(Origin::User).unwrap();
    let written = hand::write(&job, Some(&turn), &|_, _| (), &|| Ok(())).unwrap();
    drop(turn);
    let r = hand::store(&mut s, job, written, Origin::User).unwrap();
    assert_eq!(hand_of(&s, &r), "tiny");
    let r = write(&mut s, "abc").unwrap();
    assert_eq!(hand_of(&s, &r), "mine");
}

// ------------------------------------------------- the sample

#[test]
fn a_sample_shows_a_hand_nobody_chose_yet() {
    let d = dirs();
    let s = with_tiny(&d);
    let picked = writer_as(&d, "mine.pth");
    let path = own::path(d.config.path(), &picked.hand.id);
    let turn = s.handwriter.take(Origin::User).unwrap();
    let built_in = sample(&turn, None, "abc").unwrap();
    let mine = sample(&turn, Some(&path), "abc").unwrap();
    assert!(!built_in.paths.is_empty() && !mine.paths.is_empty());
    assert_ne!(built_in.paths, mine.paths);
    // One model is in memory at a time. The hand used last stays the same.
    assert_eq!(s.handwriter.ready(), Ready::NotLoaded);
    sample(&turn, None, "abc").unwrap();
    let tiny = Ready::Yes {
        model: "tiny".into(),
    };
    assert_eq!(s.handwriter.ready(), tiny);
    fs::remove_file(&path).unwrap();
    let r = sample(&turn, Some(&path), "abc");
    assert_eq!(r.err(), Some(CommandError::Refused(OWN_BROKEN.into())));
    turn.pace().stop();
    assert!(sample(&turn, None, "abc").is_err());
}

/// The default neatness, and the seed that was picked by eye for the line of
/// the Settings page. Another one may leave out the bar of a t.
#[test]
fn a_sample_always_has_the_same_seed() {
    let d = dirs();
    let mut s = session(&d);
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    s.set_handwriter(Handwriter::made_up(
        "pen",
        Arc::new(move |_, neatness, seed, _| {
            tx.lock().unwrap().send((neatness, seed)).unwrap();
            Ok(hand::Strokes::default())
        }),
    ));
    let turn = s.handwriter.take_for_sample().unwrap();
    sample(&turn, None, "abc").unwrap();
    assert_eq!(rx.try_recv(), Ok((0.5, 31)));
}

/// Nobody waits for a picture.
#[test]
fn a_sample_gives_way_to_everybody() {
    let d = dirs();
    let s = with_tiny(&d);
    for who in [Origin::User, Origin::Agent] {
        let looks = s.handwriter.take_for_sample().unwrap();
        assert_eq!(s.handwriter.busy(), None, "it is in nobody's way");
        let turn = s.handwriter.take(who).unwrap();
        assert!(looks.pace().is_stopped() && !turn.pace().is_stopped());
        assert!(sample(&looks, None, "abc").is_err());
        // Its end does not end the turn of the other one.
        drop(looks);
        assert_eq!(s.handwriter.busy(), Some(who));
        assert!(s.handwriter.take_for_sample().is_err());
        drop(turn);
        assert_eq!(s.handwriter.busy(), None);
    }
}

#[test]
fn a_made_up_hand_comes_back_too() {
    let d = dirs();
    let used = Arc::new(AtomicBool::new(false));
    let noted = used.clone();
    let mut s = session(&d);
    s.set_handwriter(Handwriter::made_up(
        "pen",
        Arc::new(move |_, _, _, _| {
            noted.store(true, Ordering::SeqCst);
            Ok(hand::Strokes {
                paths: Arc::new(vec![vec![[0.0, -1.0], [0.5, 0.0]]]),
                hard_to_read: false,
            })
        }),
    ));
    let picked = writer_as(&d, "mine.pth");
    choose(&mut s, chosen(&picked.hand));
    let r = write(&mut s, "abc").unwrap();
    assert_eq!(hand_of(&s, &r), "mine");
    assert!(!used.load(Ordering::SeqCst));
    s.update_prefs(|p| p.handwriting = HandwritingPrefs::default())
        .unwrap();
    let r = write(&mut s, "abc").unwrap();
    assert_eq!(hand_of(&s, &r), "pen");
}
