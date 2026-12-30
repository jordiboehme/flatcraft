//! Every handwriting has a hand of its own: which one writes, what needs it
//! and what does not, and what happens when it is not there. The models are
//! made up: small files with a name in them, which a made-up reader turns
//! into pens.

use crate::common;
use crate::debug_report::all_texts;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Dirs, dirs, run, session};
use flatcraft_core::document::{Object, ObjectId, Source};
use flatcraft_core::handwriting::HandRef;
use flatcraft_core::project::{self, Archive};
use flatcraft_engine::debug_report::{ReportOptions, Snapshot};
use flatcraft_engine::handwriting::hands::{self, Hand, HandId, Whose};
use flatcraft_engine::handwriting::{
    self as hand, Ask, BUSY_WINDOW, HAND_GONE, Handwriter, LineWriter, NO_HAND, Strokes, Target,
    own, sample, strokes_of,
};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::unlocked;
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(60);
const MARTA: &str = "aaaaaaaaaaaa";
const JON: &str = "bbbbbbbbbbbb";
const BUILT_IN: &str = "pen";

/// What happened, in order: "load <model>" with how many models were in
/// memory then, and "<model>: <words>" for each line.
type Log = Arc<Mutex<Vec<String>>>;

/// A model in memory, while it lives.
struct Alive(Arc<AtomicUsize>);

impl Drop for Alive {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Holds up every line of the own models until the test lets it go on.
struct Gate {
    entered: Receiver<String>,
    go: Sender<()>,
}

struct Desk {
    s: Arc<Mutex<Session>>,
    log: Log,
    alive: Arc<AtomicUsize>,
    d: Arc<Dirs>,
}

/// The strokes of `words` by `model`: one for each letter, as wide as the
/// name is long.
fn scribble(model: &str, words: &str) -> Strokes {
    let wide = 0.1 + 0.05 * model.len() as f64;
    let letters = words.chars().enumerate().filter(|(_, c)| *c != ' ');
    let paths = letters.map(|(i, _)| {
        let x = i as f64;
        vec![[x, -1.0], [x + wide, 0.0]]
    });
    Strokes {
        paths: Arc::new(paths.collect()),
        hard_to_read: false,
    }
}

/// The built-in hand, Marta and Jon.
fn desk() -> Desk {
    desk_with(None).0
}

fn desk_with(gate: Option<()>) -> (Desk, Option<Gate>) {
    let (desk, gate) = program(Arc::new(dirs()), gate);
    desk.add(MARTA, "Marta", "marta-model");
    desk.add(JON, "Jon", "jon-model");
    (desk, gate)
}

/// A FlatCraft on the folders `d`.
fn program(d: Arc<Dirs>, gate: Option<()>) -> (Desk, Option<Gate>) {
    let (log, alive) = (Log::default(), Arc::<AtomicUsize>::default());
    let (entered_tx, entered) = mpsc::channel();
    let (go, go_rx) = mpsc::channel::<()>();
    let ends = Arc::new(Mutex::new((entered_tx, go_rx)));
    let built_in: LineWriter = {
        let log = Arc::clone(&log);
        Arc::new(move |words, _, _, _| {
            log.lock().unwrap().push(format!("{BUILT_IN}: {words}"));
            Ok(scribble(BUILT_IN, words))
        })
    };
    let reads = {
        let (log, alive) = (Arc::clone(&log), Arc::clone(&alive));
        move |file: &Path| {
            let model = std::fs::read_to_string(file).map_err(|_| None)?;
            let others = alive.fetch_add(1, Ordering::SeqCst);
            log.lock().unwrap().push(format!("load {model}, {others}"));
            let this = Alive(Arc::clone(&alive));
            let (log, ends) = (Arc::clone(&log), Arc::clone(&ends));
            let name = model.clone();
            let writer: LineWriter = Arc::new(move |words, _, _, _| {
                let _ = &this;
                log.lock().unwrap().push(format!("{model}: {words}"));
                if gate.is_some() {
                    let ends = ends.lock().unwrap();
                    ends.0.send(words.to_owned()).unwrap();
                    ends.1.recv_timeout(WAIT).expect("the test lets it go");
                }
                Ok(scribble(&model, words))
            });
            Ok((name, writer))
        }
    };
    let mut s = session(&d);
    let writer = Handwriter::made_up(BUILT_IN, built_in).reading_with(Box::new(reads));
    s.set_handwriter(writer);
    let desk = Desk {
        d,
        s: Arc::new(Mutex::new(s)),
        log,
        alive,
    };
    (desk, gate.map(|()| Gate { entered, go }))
}

impl Gate {
    fn wait(&self) -> String {
        self.entered.recv_timeout(WAIT).expect("a line is written")
    }

    fn go(&self) {
        self.go.send(()).unwrap();
    }
}

fn id_of(id: &str) -> HandId {
    HandId::parse(id).unwrap()
}

impl Desk {
    fn s(&self) -> std::sync::MutexGuard<'_, Session> {
        self.s.lock().unwrap()
    }

    /// A hand in the list, with its model file.
    fn add(&self, id: &str, name: &str, model: &str) {
        let file = own::path(self.d.config.path(), &id_of(id));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        // As an import does: a sweep that still runs must not take it.
        let _hold = own::hold(self.d.config.path(), &id_of(id)).unwrap();
        std::fs::write(file, model).unwrap();
        let hand = Hand {
            id: id_of(id),
            name: name.into(),
            passed: 1,
            tries: 2,
            sample: None,
            letters_from: model.into(),
            model: None,
        };
        self.s().update_prefs(|p| p.handwriting.add(hand)).unwrap();
    }

    /// Another FlatCraft with the same folders.
    fn another(&self, gate: Option<()>) -> (Self, Option<Gate>) {
        let (other, gate) = program(Arc::clone(&self.d), gate);
        {
            let mut s = other.s();
            s.prefs = Preferences::load(self.d.config.path());
            s.follow_hand();
            s.watch_prefs_file();
        }
        (other, gate)
    }

    /// Waits until nothing is left of the hand `id`.
    fn until_gone(&self, id: &str) {
        let start = Instant::now();
        let mark = own::path(self.d.config.path(), &id_of(id)).with_extension("gone");
        while self.file(id) || mark.exists() {
            assert!(start.elapsed() < WAIT, "the model goes with the job");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn remove(&self, id: &str) {
        self.s()
            .update_prefs(|p| p.handwriting.remove(&id_of(id)))
            .unwrap();
        own::sweep(self.d.config.path());
    }

    fn file(&self, id: &str) -> bool {
        own::path(self.d.config.path(), &id_of(id)).exists()
    }

    fn taken(&self) -> Vec<String> {
        std::mem::take(&mut self.log.lock().unwrap())
    }

    fn call(&self, id: &str, params: Value) -> Result<Value, CommandError> {
        unlocked::execute(&self.s, id, params, Origin::Agent)
    }

    fn make(&self, lines: &[&str], hand: &str) -> u64 {
        let params = json!({ "lines": lines, "at": { "x": 50.0, "y": 60.0 }, "hand": hand });
        let r = self.call("object.handwriting", params).unwrap();
        self.taken();
        r["id"].as_u64().unwrap()
    }

    /// `object.set_handwriting` of `id` with these changes.
    fn change(&self, id: u64, mut params: Value) -> Result<Value, CommandError> {
        params["id"] = id.into();
        self.call("object.set_handwriting", params)
    }

    fn obj(&self, id: u64) -> Object {
        let s = self.s();
        s.doc().document.get(ObjectId(id)).unwrap().clone()
    }

    fn hand(&self, id: u64) -> Option<HandRef> {
        self.obj(id).handwriting.unwrap().hand
    }

    fn strokes(&self, id: u64) -> Vec<Vec<Vec<[f64; 2]>>> {
        let round = |v: f64| (v * 1e4).round() / 1e4 + 0.0;
        let lines = strokes_of(&self.obj(id)).unwrap();
        let paths = |l: &Strokes| {
            let stroke = |p: &Vec<[f64; 2]>| p.iter().map(|p| p.map(round)).collect();
            l.paths.iter().map(stroke).collect()
        };
        lines.iter().map(paths).collect()
    }

    fn models(&self, id: u64) -> Vec<String> {
        let h = self.obj(id).handwriting.unwrap();
        h.lines.into_iter().map(|l| l.model).collect()
    }

    /// Makes `id` one from before a handwriting kept its hand.
    fn old(&self, id: u64, models: &[&str]) {
        let mut s = self.s();
        let o = s.doc_mut().document.get_mut(ObjectId(id)).unwrap();
        let h = o.handwriting.as_mut().unwrap();
        h.hand = None;
        for (line, model) in h.lines.iter_mut().zip(models) {
            line.model = (*model).into();
        }
    }

    fn undo_len(&self) -> usize {
        self.s().doc().undo.undo_len()
    }

    fn whose(&self, id: u64) -> Whose {
        let h = self.obj(id).handwriting.unwrap();
        hands::of(&h, &self.s().hands())
    }
}

fn called(id: &str, name: &str) -> HandRef {
    HandRef {
        id: id.into(),
        name: name.into(),
    }
}

fn no_hand<T>() -> Result<T, CommandError> {
    Err(CommandError::Refused(NO_HAND.into()))
}

// ------------------------------------------------- which one writes

#[test]
fn another_hand_writes_all_lines_again() {
    let k = desk();
    let id = k.make(&["one", "", "two"], "Built-in");
    assert_eq!(k.hand(id), Some(called("built-in", "Built-in")));
    let (was, steps) = (k.strokes(id), k.undo_len());
    let r = k.change(id, json!({ "hand": "Marta" })).unwrap();
    assert_eq!(r["written"], json!([1, 3]));
    assert_eq!(
        k.taken(),
        [
            "load marta-model, 0",
            "marta-model: one",
            "marta-model: two"
        ]
    );
    assert_eq!(k.hand(id), Some(called(MARTA, "Marta")));
    assert_eq!(k.models(id), [MARTA, "", MARTA]);
    assert_ne!(k.strokes(id), was);
    assert_eq!(k.undo_len(), steps + 1);
    run(&mut k.s(), "edit.undo", json!({}));
    assert_eq!(k.strokes(id), was);
    assert_eq!(k.hand(id), Some(called("built-in", "Built-in")));
}

#[test]
fn the_same_hand_keeps_unchanged_lines() {
    let k = desk();
    let id = k.make(&["one", "two"], "Marta");
    let was = k.strokes(id);
    let steps = k.undo_len();
    // With another one used last: this one has its own.
    k.s()
        .update_prefs(|p| p.handwriting.last = Some(id_of(JON)))
        .unwrap();
    for hand in [json!("Marta"), json!(MARTA), Value::Null] {
        k.change(id, json!({ "hand": hand })).unwrap();
        assert!(k.taken().is_empty());
        assert_eq!(k.undo_len(), steps);
    }
    k.change(id, json!({ "hand": "Marta", "lines": ["one", "three"] }))
        .unwrap();
    assert_eq!(k.taken(), ["marta-model: three"]);
    assert_eq!(k.strokes(id)[0], was[0]);
    k.change(id, json!({ "lines": ["one", "four"] })).unwrap();
    assert_eq!(k.taken(), ["marta-model: four"]);
    assert_eq!(k.hand(id), Some(called(MARTA, "Marta")));
}

/// The person at the window writes with Marta's hand when an agent comes with
/// Jon's: the agent is told to wait, tries again, and both have their own.
#[test]
fn person_and_agent_get_their_own_hand() {
    let (k, gate) = desk_with(Some(()));
    let gate = gate.unwrap();
    // Written with the built-in hand, which needs no gate.
    let (a, b) = (k.make(&["a"], "Built-in"), k.make(&["b"], "Built-in"));
    let change = |id: u64, words: &str, hand: &str, who: Origin| {
        let params = json!({ "id": id, "lines": [words], "hand": hand });
        unlocked::execute(&k.s, "object.set_handwriting", params, who)
    };
    let (refused, told) = mpsc::channel();
    std::thread::scope(|t| {
        let person = t.spawn(|| change(a, "mine", "Marta", Origin::User));
        assert_eq!(gate.wait(), "mine");
        let agent = t.spawn(|| {
            loop {
                match change(b, "its", "Jon", Origin::Agent) {
                    Err(e) => {
                        let _ = refused.send(e);
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(r) => return r,
                }
            }
        });
        let why = told.recv_timeout(WAIT).unwrap();
        assert_eq!(why, CommandError::Refused(BUSY_WINDOW.into()));
        // What was used last changes nothing for either.
        k.s()
            .update_prefs(|p| p.handwriting.last = Some(id_of(JON)))
            .unwrap();
        gate.go();
        person.join().unwrap().unwrap();
        assert_eq!(gate.wait(), "its");
        gate.go();
        agent.join().unwrap();
    });
    assert_eq!(k.hand(a), Some(called(MARTA, "Marta")));
    assert_eq!(k.models(a), [MARTA]);
    assert_eq!(k.hand(b), Some(called(JON, "Jon")));
    assert_eq!(k.models(b), [JON]);
}

/// A new one starts with the hand the person used last. What an agent picks
/// changes nothing there.
#[test]
fn a_new_one_has_the_hand_used_last() {
    let k = desk();
    k.s()
        .update_prefs(|p| p.handwriting.last = Some(id_of(MARTA)))
        .unwrap();
    let file = k.d.config.path().join("preferences.toml");
    let was = std::fs::read(&file).unwrap();
    let new = |params: Value| {
        let mut all = json!({ "lines": ["a"], "at": { "x": 50.0, "y": 60.0 } });
        all.as_object_mut()
            .unwrap()
            .extend(params.as_object().unwrap().clone());
        let r = k.call("object.handwriting", all).unwrap();
        k.hand(r["id"].as_u64().unwrap()).unwrap().name
    };
    assert_eq!(new(json!({})), "Marta");
    assert_eq!(new(json!({ "hand": "Jon" })), "Jon");
    assert_eq!(new(json!({ "hand": "built-in" })), "Built-in");
    assert_eq!(new(json!({})), "Marta");
    assert_eq!(std::fs::read(&file).unwrap(), was);
}

// ------------------------------------------------- without the hand

#[test]
fn size_and_spacing_need_no_hand() {
    let k = desk();
    let id = k.make(&["one", "two"], "Marta");
    k.remove(MARTA);
    assert!(!k.file(MARTA));
    let was = k.strokes(id);
    for params in [
        json!({ "size_mm": 20.0 }),
        json!({ "line_spacing": 1.5 }),
        json!({ "align": "right" }),
        // Fewer lines, and those there are.
        json!({ "lines": ["one", "two", ""] }),
    ] {
        k.change(id, params).unwrap();
        assert_eq!(k.strokes(id)[..2], was);
    }
    let mut s = k.s();
    run(&mut s, "object.move", json!({ "ids": [id], "dx_mm": 5.0 }));
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 1.0 }),
    );
    drop(s);
    assert_eq!(k.strokes(id)[..2], was);
    assert_eq!(k.hand(id), Some(called(MARTA, "Marta")));
    assert!(k.taken().is_empty());
}

#[test]
fn new_words_without_the_hand_are_refused() {
    let k = desk();
    let id = k.make(&["one", "two"], "Marta");
    k.remove(MARTA);
    // Another one with the same name does not take its place.
    k.add("cccccccccccc", "Marta", "other-model");
    assert_eq!(k.whose(id), Whose::NotHere("Marta".into()));
    let was = k.obj(id);
    for params in [
        json!({ "lines": ["one", "three"] }),
        json!({ "neatness": 0.9 }),
        json!({ "again": true }),
        json!({ "size_mm": 20.0, "lines": ["one", "three"] }),
    ] {
        assert_eq!(k.change(id, params), no_hand());
        assert!(k.obj(id).shares_with(&was));
    }
    // A draft may still have the hand that was removed.
    let ask = Ask {
        hand: Some(called(MARTA, "Marta")),
        ..Ask::new(Target::New { at: [50.0, 60.0] })
    };
    let s = k.s();
    let ask = Ask {
        lines: Some(vec!["one".into()]),
        ..ask
    };
    assert_eq!(
        hand::begin(&s, s.doc().id(), ask).err(),
        no_hand::<()>().err()
    );
    drop(s);
    assert!(k.taken().is_empty());
    let r = k.change(id, json!({ "lines": ["one", "three"], "hand": "Jon" }));
    assert_eq!(r.unwrap()["written"], json!([1, 2]));
    assert_eq!(k.hand(id), Some(called(JON, "Jon")));
    // The same file added again is the same hand.
    let id = k.make(&["one"], "cccccccccccc");
    k.remove("cccccccccccc");
    assert_eq!(k.change(id, json!({ "again": true })), no_hand());
    k.add("cccccccccccc", "Sunday", "other-model");
    assert_eq!(k.whose(id), Whose::Here(called("cccccccccccc", "Sunday")));
    k.change(id, json!({ "again": true })).unwrap();
    assert_eq!(k.hand(id).unwrap().name, "Sunday");
}

#[test]
fn a_removed_hand_ends_the_writing() {
    let (k, gate) = desk_with(Some(()));
    let gate = gate.unwrap();
    let id = k.make(&["one", "two"], "Built-in");
    let was = k.obj(id);
    // While the first of two lines is written, and while the only one is.
    for lines in [json!(["three", "four"]), json!(["one", "", "five"])] {
        let steps = k.undo_len();
        let params = json!({ "id": id, "lines": lines, "hand": "Marta" });
        let s = Arc::clone(&k.s);
        let job = std::thread::spawn(move || {
            unlocked::execute(&s, "object.set_handwriting", params, Origin::Agent)
        });
        let mut words = gate.wait();
        while words != "five" && words != "three" {
            gate.go();
            words = gate.wait();
        }
        k.remove(MARTA);
        assert!(k.file(MARTA), "the job still has it");
        gate.go();
        let r = job.join().unwrap();
        assert_eq!(r, Err(CommandError::Refused(HAND_GONE.into())));
        assert!(k.obj(id).shares_with(&was));
        assert_eq!(k.undo_len(), steps);
        assert!(k.s().handwriter.busy().is_none());
        // Nobody needs the file now, and nobody else sweeps.
        k.until_gone(MARTA);
        k.add(MARTA, "Marta", "marta-model");
    }
}

// ------------------------------------------------- two FlatCrafts

/// Another FlatCraft that only runs keeps no model on the disk, also when it
/// wrote with it before.
#[test]
fn a_removed_model_goes_while_another_program_is_idle() {
    let a = desk();
    let (b, _) = a.another(None);
    let id = b.make(&["one"], "Marta");
    a.remove(MARTA);
    a.until_gone(MARTA);
    // It looks at the list before it writes.
    assert_eq!(b.change(id, json!({ "again": true })), no_hand());
    assert_eq!(b.alive.load(Ordering::SeqCst), 0);
    assert!(a.file(JON));
}

/// It looks at its hands again, still with the list from before: only a
/// store of its own that failed makes it keep a model.
#[test]
fn an_old_list_holds_no_removed_model() {
    let a = desk();
    let (b, _) = a.another(None);
    a.s()
        .update_prefs(|p| p.handwriting.remove(&id_of(MARTA)))
        .unwrap();
    b.s().follow_hand();
    own::sweep(a.d.config.path());
    assert!(!a.file(MARTA));
    assert!(a.file(JON));
}

#[test]
fn a_model_removed_while_another_program_writes_goes_after_that() {
    let a = desk();
    let (b, gate) = a.another(Some(()));
    let gate = gate.unwrap();
    std::thread::scope(|t| {
        let new = json!({ "lines": ["x"], "at": { "x": 50.0, "y": 60.0 }, "hand": "Marta" });
        let job = t.spawn(|| b.call("object.handwriting", new));
        gate.wait();
        a.remove(MARTA);
        assert!(a.file(MARTA), "the other one writes with it");
        gate.go();
        let r = job.join().unwrap();
        assert_eq!(r, Err(CommandError::Refused(HAND_GONE.into())));
    });
    assert!(b.s().doc().document.objects.is_empty());
    a.until_gone(MARTA);
}

/// Two jobs let go at the same moment: each one could think the other one
/// is left.
#[test]
fn a_removed_model_goes_whoever_lets_go_last() {
    let k = desk();
    let id = k.make(&["one"], "Marta");
    let begin = || {
        let ask = Ask {
            again: true,
            ..Ask::new(Target::Change(ObjectId(id)))
        };
        let s = k.s();
        hand::begin(&s, s.doc().id(), ask).unwrap()
    };
    for _ in 0..20 {
        let jobs = [begin(), begin()];
        k.remove(MARTA);
        assert!(k.file(MARTA));
        let both = std::sync::Barrier::new(2);
        std::thread::scope(|t| {
            for job in jobs {
                t.spawn(|| {
                    both.wait();
                    drop(job);
                });
            }
        });
        k.until_gone(MARTA);
        k.add(MARTA, "Marta", "marta-model");
    }
}

/// Nobody holds a listed model, and a lost list still costs none.
#[test]
fn lost_preferences_keep_the_models_with_another_program() {
    let a = desk();
    let (b, _) = a.another(None);
    std::fs::remove_file(a.d.config.path().join("preferences.toml")).unwrap();
    own::sweep(a.d.config.path());
    b.s().refresh_prefs(Instant::now() + WAIT);
    own::sweep(a.d.config.path());
    assert!(a.file(MARTA) && a.file(JON));
}

/// The preferences could not be stored: the session has the new hand, and
/// nobody else knows that it is wanted.
#[cfg(unix)]
#[test]
fn a_hand_that_is_not_stored_yet_stays() {
    use std::os::unix::fs::PermissionsExt as _;
    let k = desk();
    let config = k.d.config.path();
    let allow = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(config, mode).unwrap();
    };
    let new = "cccccccccccc";
    let file = own::path(config, &id_of(new));
    std::fs::write(&file, "ann-model").unwrap();
    // As a pick leaves it.
    std::fs::write(file.with_extension("gone"), "").unwrap();
    let hand = Hand {
        id: id_of(new),
        name: "Ann".into(),
        passed: 1,
        tries: 2,
        sample: None,
        letters_from: "ann-model".into(),
        model: None,
    };
    allow(0o555);
    let stored = k.s().update_prefs(|p| p.handwriting.add(hand));
    allow(0o755);
    if stored.is_ok() {
        return; // The administrator may write everywhere.
    }
    own::sweep(config);
    assert!(k.file(new));
    k.make(&["one"], "Ann");
    own::sweep(config);
    assert!(k.file(new));
    // The next store that works starts from the file, which does not have
    // this hand: it is dropped, and its copy goes.
    k.s().update_prefs(|_| ()).unwrap();
    k.until_gone(new);
}

// ------------------------------------------------- old projects

#[test]
fn an_old_project_finds_its_hand_by_the_lines() {
    let k = desk();
    let id = k.make(&["one", "", "two"], "Marta");
    k.old(id, &["marta-model", "", "marta-model"]);
    assert_eq!(k.whose(id), Whose::Here(called(MARTA, "Marta")));
    // Nobody picked it, so nothing is noted before lines are written.
    k.change(id, json!({ "size_mm": 20.0 })).unwrap();
    k.change(id, json!({ "hand": "Marta" })).unwrap();
    assert_eq!(k.hand(id), None);
    k.change(id, json!({ "lines": ["one", "", "three"] }))
        .unwrap();
    assert_eq!(k.taken(), ["marta-model: three"]);
    assert_eq!(k.hand(id), Some(called(MARTA, "Marta")));
    // The built-in one has a name too.
    let id = k.make(&["one"], "Built-in");
    k.old(id, &[BUILT_IN]);
    assert_eq!(k.whose(id), Whose::Here(called("built-in", "Built-in")));
}

/// The name of the built-in model comes from its file, without loading it.
#[test]
fn the_built_in_model_tells_its_name() {
    let tiny = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tiny.fchw");
    assert_eq!(Handwriter::from_file(tiny).built_in_name(), "tiny");
    assert_eq!(Handwriter::none().built_in_name(), "ductus-base");
    let d = dirs();
    let file = d.out.path().join("x.fchw");
    for broken in [
        &b""[..],
        b"FCHW",
        b"FCHW\x01\0\0\0\xff\xff\xff\xff{\"name\"",
    ] {
        std::fs::write(&file, broken).unwrap();
        let writer = Handwriter::from_file(file.clone());
        assert_eq!(writer.built_in_name(), "ductus-base");
    }
}

#[test]
fn an_unknown_old_hand_is_not_known() {
    let k = desk();
    let id = k.make(&["one", "two"], "Marta");
    let unknown = |models: &[&str]| {
        k.old(id, models);
        assert_eq!(k.whose(id), Whose::NotKnown, "{models:?}");
        let r = k.change(id, json!({ "lines": ["one", "new"] }));
        assert_eq!(r, no_hand(), "{models:?}");
        k.change(id, json!({ "lines": ["one", "two"], "line_spacing": 1.2 }))
            .unwrap();
        assert_eq!(k.hand(id), None);
    };
    unknown(&["nobody", "nobody"]);
    // Changed after another hand was chosen.
    unknown(&["marta-model", "jon-model"]);
    unknown(&["", ""]);
    // Models of Notedown are all called the same.
    k.add("cccccccccccc", "Ann", "my hand");
    k.old(id, &["my hand", "my hand"]);
    assert_eq!(k.whose(id), Whose::Here(called("cccccccccccc", "Ann")));
    k.add("dddddddddddd", "Bob", "my hand");
    unknown(&["my hand", "my hand"]);
    k.add("eeeeeeeeeeee", "Eve", BUILT_IN);
    unknown(&[BUILT_IN, BUILT_IN]);
    assert!(k.taken().is_empty());
}

/// As 0.5.0 wrote it.
const PROJECT_0_5_0: &str = r#"{"format_version":1,"objects":[{"id":1,"name":"Hi","source":{"Svg":{"name":"handwriting.svg","file":"FILE"}},"transform":{"center_mm":{"x":50.0,"y":60.0},"scale_x":1.0,"scale_y":1.0,"rotation_deg":0.0,"mirror":false},"visible":true,"handwriting":{"lines":[{"words":"Hi","strokes":2,"model":"marta-model"},{"words":"","strokes":0,"model":""}],"size_mm":8.0,"line_spacing":1.0,"align":"left","neatness":0.5,"baseline":[0.0,8.0]}}],"job":{"plotter_id":"cameo2","media_id":"a4","steps":[{"id":1,"name":"Step 1","material_id":"cardstock-light","speed":null,"force":null,"passes":null,"strategy":"quality"}]},"next_id":2}"#;

#[test]
fn a_project_of_0_5_0_loads() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10" fill="none" stroke="black"><path d="M0 0L4 8"/><path d="M5 0L9 8"/></svg>"#;
    let bytes: Arc<[u8]> = Arc::from(&svg[..]);
    let file = project::source_file(&Source::Svg {
        name: "handwriting.svg".into(),
        bytes: bytes.clone(),
    });
    let text: Value = serde_json::from_str(&PROJECT_0_5_0.replace("FILE", &file)).unwrap();
    let archive = Archive {
        project: text.clone(),
        sources: [(file, bytes)].into(),
        thumbnail: None,
    };
    let k = desk();
    let path = k.d.out.path().join("old.flatcraft");
    std::fs::write(&path, archive.to_bytes().unwrap()).unwrap();
    run(&mut k.s(), "project.open", json!({ "path": path }));
    assert_eq!(k.hand(1), None);
    assert_eq!(k.whose(1), Whose::Here(called(MARTA, "Marta")));
    // Saved again, it says the same, but for who wrote it: the name and the
    // id of the hand, not the name of its model.
    let again = k.d.out.path().join("again.flatcraft");
    run(&mut k.s(), "project.save", json!({ "path": again }));
    let saved = Archive::from_bytes(&std::fs::read(again).unwrap()).unwrap();
    assert_eq!(saved.project["format_version"], 1);
    let mut h = text["objects"][0]["handwriting"].clone();
    h["hand"] = json!({ "id": MARTA, "name": "Marta" });
    h["lines"][0]["model"] = MARTA.into();
    assert_eq!(saved.project["objects"][0]["handwriting"], h);
    // Its lines are kept when others are written.
    let was = k.strokes(1);
    k.change(1, json!({ "lines": ["Hi", "you"] })).unwrap();
    assert_eq!(k.taken(), ["load marta-model, 0", "marta-model: you"]);
    assert_eq!(k.strokes(1)[0], was[0]);
}

// ------------------------------------------------- the models

#[test]
fn one_model_in_memory() {
    let k = desk();
    for hand in ["Marta", "Jon", "Marta"] {
        let params = json!({ "lines": ["a"], "at": { "x": 50.0, "y": 60.0 }, "hand": hand });
        k.call("object.handwriting", params).unwrap();
        assert_eq!(k.alive.load(Ordering::SeqCst), 1);
    }
    let loads: Vec<String> = k
        .taken()
        .into_iter()
        .filter(|l| l.contains("load"))
        .collect();
    assert_eq!(
        loads,
        [
            "load marta-model, 0",
            "load jon-model, 0",
            "load marta-model, 0"
        ]
    );
    // The hand in use is not loaded twice, and a removed one goes at once.
    k.make(&["b"], "Marta");
    assert_eq!(k.alive.load(Ordering::SeqCst), 1);
    k.remove(MARTA);
    assert_eq!(k.alive.load(Ordering::SeqCst), 0);
}

/// Loading takes a moment. A hand removed meanwhile leaves no model in
/// memory, but a sample may show one that is in no list yet.
#[test]
fn a_model_removed_while_it_loads_does_not_stay() {
    let alive = Arc::<AtomicUsize>::default();
    let (entered, loads) = mpsc::channel();
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let reads = {
        let alive = Arc::clone(&alive);
        move |_: &Path| {
            entered.send(()).unwrap();
            wait.lock().unwrap().recv_timeout(WAIT).unwrap();
            alive.fetch_add(1, Ordering::SeqCst);
            let this = Alive(Arc::clone(&alive));
            let writer: LineWriter = Arc::new(move |words, _, _, _| {
                let _ = &this;
                Ok(scribble("m", words))
            });
            Ok(("m".to_owned(), writer))
        }
    };
    let k = desk();
    let config = k.d.config.path();
    let list = k.s().prefs.handwriting.clone();
    let handwriter = Arc::new(Handwriter::none().reading_with(Box::new(reads)));
    handwriter.follow(config, &list);
    let file = own::path(config, &id_of(MARTA));
    for (sample, removed, left) in [(false, true, 0), (false, false, 1), (true, false, 1)] {
        let turn = match sample {
            true => handwriter.take_for_sample().unwrap(),
            false => handwriter.take(Origin::User).unwrap(),
        };
        std::thread::scope(|t| {
            let job = t.spawn(|| turn.load(Some(&file)).map(drop));
            loads.recv_timeout(WAIT).unwrap();
            if removed || sample {
                handwriter.follow(config, &Default::default());
            }
            go.send(()).unwrap();
            assert_eq!(job.join().unwrap(), Ok(()));
        });
        assert_eq!(alive.load(Ordering::SeqCst), left, "{sample} {removed}");
        handwriter.follow(config, &Default::default());
        assert_eq!(alive.load(Ordering::SeqCst), 0);
        handwriter.follow(config, &list);
    }
}

/// A sample of the Settings page still writes its line when the person
/// writes with another hand.
#[test]
fn a_model_waits_until_the_sample_gave_up_its_own() {
    let (k, gate) = desk_with(Some(()));
    let gate = gate.unwrap();
    let handwriter = Arc::clone(&k.s().handwriter);
    let file = |id| own::path(k.d.config.path(), &id_of(id));
    let looks = handwriter.take_for_sample().unwrap();
    std::thread::scope(|t| {
        let marta = file(MARTA);
        let shown = t.spawn(move || sample(&looks, Some(&marta), "x"));
        gate.wait();
        let turn = handwriter.take(Origin::User).unwrap();
        let jon = file(JON);
        let loads = t.spawn(move || turn.load(Some(&jon)).map(|(model, _)| model));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!loads.is_finished());
        gate.go();
        // This writer does not look at the stop in the middle of a line.
        shown.join().unwrap().unwrap();
        assert_eq!(loads.join().unwrap(), Ok("jon-model".into()));
    });
    assert!(k.taken().contains(&"load jon-model, 0".into()));
}

// ------------------------------------------------- agents

#[test]
fn an_agent_names_a_hand_that_is_not_there() {
    let k = desk();
    let id = k.make(&["one"], "Built-in");
    let new = json!({ "lines": ["a"], "at": { "x": 50.0, "y": 60.0 }, "hand": "Jhon" });
    let why = "There is no hand called \"Jhon\". These are here: Built-in, Marta, Jon.";
    let refused = |why: &str| Err(CommandError::InvalidParams(why.into()));
    assert_eq!(k.call("object.handwriting", new), refused(why));
    assert_eq!(k.change(id, json!({ "hand": "Jhon" })), refused(why));
    // An id counts, and so does a name in other letters.
    for hand in [JON, " jon "] {
        k.change(id, json!({ "hand": hand })).unwrap();
        assert_eq!(k.hand(id), Some(called(JON, "Jon")));
    }
    // A list that was changed by hand may have a name twice.
    k.add("cccccccccccc", "Jon", "other-model");
    let why = format!(
        "Several hands are called \"Jon\". Take the id of the one you mean: {JON}, cccccccccccc."
    );
    assert_eq!(k.change(id, json!({ "hand": "Jon" })), refused(&why));
    k.change(id, json!({ "hand": "cccccccccccc" })).unwrap();
    assert_eq!(k.hand(id).unwrap().id, "cccccccccccc");
}

#[test]
fn the_state_names_the_hands() {
    let k = desk();
    k.s()
        .update_prefs(|p| p.handwriting.last = Some(id_of(JON)))
        .unwrap();
    let (a, b) = (k.make(&["a"], "Marta"), k.make(&["b"], "Jon"));
    k.old(b, &["nobody"]);
    let state = || run(&mut k.s(), "document.state", json!({}));
    assert_eq!(
        state()["hands"],
        json!([
            { "id": "built-in", "name": "Built-in", "last": false },
            { "id": MARTA, "name": "Marta", "last": false },
            { "id": JON, "name": "Jon", "last": true },
        ])
    );
    let hand = |state: &Value, n: usize| state["objects"][n]["handwriting"]["hand"].clone();
    assert_eq!(
        hand(&state(), 0),
        json!({ "id": MARTA, "name": "Marta", "here": true })
    );
    assert_eq!(hand(&state(), 1), Value::Null);
    k.remove(MARTA);
    assert_eq!(
        hand(&state(), 0),
        json!({ "id": MARTA, "name": "Marta", "here": false })
    );
    assert_eq!(k.obj(a).name, "a");
}

// ------------------------------------------------- private things

#[test]
fn no_model_in_project_or_report() {
    let k = desk();
    k.add("cccccccccccc", "Zenobia", "zenobia-file");
    let id = k.make(&["one", "two"], "Zenobia");
    let old = k.make(&["three"], "Zenobia");
    k.old(old, &["zenobia-file"]);
    let copies = json!({ "id": id, "count": 1, "linked": true });
    run(&mut k.s(), "object.copies", copies);
    k.make(&["four"], "Built-in");

    let path = k.d.out.path().join("card.flatcraft");
    run(&mut k.s(), "project.save", json!({ "path": path }));
    let saved = Archive::from_bytes(&std::fs::read(&path).unwrap()).unwrap();
    // The name on purpose, and no file but the strokes.
    let h = &saved.project["link_groups"][0]["handwriting"];
    assert_eq!(
        h["hand"],
        json!({ "id": "cccccccccccc", "name": "Zenobia" })
    );
    for (name, bytes) in &saved.sources {
        assert!(name.ends_with(".svg"), "{name}");
        assert!(!String::from_utf8_lossy(bytes).contains("enobia"));
    }

    let s = k.s();
    for include_design in [false, true] {
        let opts = ReportOptions {
            include_design,
            ..ReportOptions::default()
        };
        let zip = Snapshot::take(&s, None, opts).unwrap().build().to_zip();
        let all = all_texts(&zip.unwrap());
        assert_eq!(
            all.iter().any(|(_, t)| t.contains("own hand 1")),
            include_design
        );
        for (name, text) in all {
            assert!(!text.to_lowercase().contains("zenobia"), "{name}: {text}");
        }
    }
    let shown = format!("{:?} {:?} {:?}", s.hands(), s.handwriter, s.doc().document);
    assert!(!shown.contains("Zenobia"), "{shown}");
}

/// Preferences that lost the list keep the words, and say what is missing.
#[test]
fn a_lost_list_changes_no_handwriting() {
    let k = desk();
    let id = k.make(&["one"], "Marta");
    let was = k.strokes(id);
    k.s().prefs = Preferences::default();
    k.s().follow_hand();
    assert_eq!(k.whose(id), Whose::NotHere("Marta".into()));
    assert_eq!(k.change(id, json!({ "again": true })), no_hand());
    assert_eq!(k.strokes(id), was);
}

/// What the file, the first name and the lines of 0.5.0 say.
const ERIKA: &str = "Erika Mustermann";
const FRIEND: &str = "cccccccccccc";

/// No file name and no old name, however it is written.
fn is_clean(text: &str) {
    for word in ["erika", "mustermann"] {
        assert!(!text.to_lowercase().contains(word), "{text}");
    }
}

impl Desk {
    /// A hand from the file `Erika Mustermann.pth`.
    fn erika(&self) {
        self.add(FRIEND, ERIKA, ERIKA);
    }

    fn rename(&self, id: &str, name: &str) {
        let id = id_of(id);
        self.s()
            .update_prefs(|p| assert!(p.handwriting.rename(&id, name)))
            .unwrap();
    }

    /// `project.json` of the active document, saved now.
    fn saved(&self) -> Value {
        let path = self.d.out.path().join("saved.flatcraft");
        run(&mut self.s(), "project.save", json!({ "path": path }));
        project_in(&path)
    }

    fn open(&self, name: &str) {
        let path = self.d.out.path().join(name);
        run(&mut self.s(), "project.open", json!({ "path": path }));
    }

    /// Whether it is changed, how many steps back there are, and which
    /// state it is.
    fn state(&self) -> (bool, usize, u64) {
        let s = self.s();
        let st = s.doc();
        (st.dirty, st.undo.undo_len(), st.revision())
    }

    /// A project of 0.5.0 on the disk, written by the model `model`.
    fn of_0_5_0(&self, model: &str) {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10" fill="none" stroke="black"><path d="M0 0L4 8"/><path d="M5 0L9 8"/></svg>"#;
        let bytes: Arc<[u8]> = Arc::from(&svg[..]);
        let file = project::source_file(&Source::Svg {
            name: "handwriting.svg".into(),
            bytes: bytes.clone(),
        });
        let text = PROJECT_0_5_0
            .replace("FILE", &file)
            .replace("marta-model", model);
        let archive = Archive {
            project: serde_json::from_str(&text).unwrap(),
            sources: [(file, bytes)].into(),
            thumbnail: None,
        };
        let path = self.d.out.path().join("old.flatcraft");
        std::fs::write(path, archive.to_bytes().unwrap()).unwrap();
    }
}

fn project_in(path: &Path) -> Value {
    let saved = Archive::from_bytes(&std::fs::read(path).unwrap()).unwrap();
    saved.project
}

/// The hand and the models of the first object of a saved project.
fn kept(project: &Value) -> (Value, Vec<String>) {
    let h = &project["objects"][0]["handwriting"];
    let models = h["lines"].as_array().unwrap().iter();
    let models = models.map(|l| l["model"].as_str().unwrap().to_owned());
    (h["hand"].clone(), models.collect())
}

#[test]
fn a_new_line_holds_no_file_name() {
    let k = desk();
    k.erika();
    let id = k.make(&["one", "", "two"], ERIKA);
    assert_eq!(k.models(id), [FRIEND, "", FRIEND]);
    // The built-in one is nobody's.
    let id = k.make(&["one"], "Built-in");
    assert_eq!(k.models(id), [BUILT_IN]);
}

#[test]
fn a_saved_project_holds_only_the_name_of_now() {
    let k = desk();
    k.erika();
    let id = k.make(&["one", "two"], ERIKA);
    let was = k.strokes(id);
    k.saved();
    let state = k.state();
    k.rename(FRIEND, "Friend");
    assert_eq!(k.state(), state, "a new name changes no document");
    let friend = json!({ "id": FRIEND, "name": "Friend" });
    let clean = |models: &[&str]| {
        let project = k.saved();
        is_clean(&project.to_string());
        let (hand, lines) = kept(&project);
        assert_eq!(hand, friend);
        assert_eq!(lines, models);
    };
    clean(&[FRIEND, FRIEND]);
    assert_eq!(k.state(), state, "nor does saving it");
    k.change(id, json!({ "lines": ["one", "two", "three"] }))
        .unwrap();
    assert_eq!(
        k.taken(),
        [format!("{ERIKA}: three")],
        "only the new line is written"
    );
    clean(&[FRIEND; 3]);
    // Undo brings back a state from before the new name.
    run(&mut k.s(), "edit.undo", json!({}));
    clean(&[FRIEND, FRIEND]);
    assert_eq!(k.strokes(id), was);
    k.open("saved.flatcraft");
    assert_eq!(k.strokes(id), was);
    assert_eq!(k.whose(id), Whose::Here(called(FRIEND, "Friend")));
    k.change(id, json!({ "hand": "Friend" })).unwrap();
    assert!(k.taken().is_empty(), "nothing is written again");
}

#[test]
fn a_project_of_0_5_0_is_saved_without_the_file_name() {
    let k = desk();
    k.erika();
    k.rename(FRIEND, "Friend");
    k.of_0_5_0(ERIKA);
    k.open("old.flatcraft");
    let (was, state) = (k.strokes(1), k.state());
    assert!(!state.0, "opening it changes nothing");
    let project = k.saved();
    is_clean(&project.to_string());
    let friend = json!({ "id": FRIEND, "name": "Friend" });
    assert_eq!(
        kept(&project),
        (friend.clone(), vec![FRIEND.into(), String::new()])
    );
    assert_eq!(k.state(), state);
    // A line of 0.5.0 and a new one are of the same hand.
    k.change(1, json!({ "lines": ["Hi", "you"] })).unwrap();
    assert_eq!(
        k.taken(),
        [format!("load {ERIKA}, 0"), format!("{ERIKA}: you")]
    );
    assert_eq!(k.strokes(1)[0], was[0]);
    let project = k.saved();
    is_clean(&project.to_string());
    assert_eq!(kept(&project), (friend, vec![FRIEND.into(); 2]));
    k.open("saved.flatcraft");
    assert_eq!(k.strokes(1)[0], was[0]);
    assert_eq!(k.whose(1), Whose::Here(called(FRIEND, "Friend")));
    k.change(1, json!({ "lines": ["Hi", "we"] })).unwrap();
    assert_eq!(k.taken(), [format!("{ERIKA}: we")]);
}

/// Another computer changes nothing about a hand it does not know.
#[test]
fn a_hand_that_is_not_here_stays_as_it_is_in_the_file() {
    let k = desk();
    k.of_0_5_0(ERIKA);
    let old = k.d.out.path().join("old.flatcraft");
    k.open("old.flatcraft");
    let handwriting = |p: &Value| p["objects"][0]["handwriting"].clone();
    assert_eq!(handwriting(&k.saved()), handwriting(&project_in(&old)));
    // The same for one that has a hand.
    k.erika();
    k.make(&["one"], ERIKA);
    let there = k.saved();
    let other = program(Arc::new(dirs()), None).0;
    let file = other.d.out.path().join("there.flatcraft");
    std::fs::copy(k.d.out.path().join("saved.flatcraft"), &file).unwrap();
    other.open("there.flatcraft");
    assert_eq!(other.saved(), there);
}

/// Two hands were made of files with the same name: nobody knows which one
/// wrote the lines, and the name of the file goes all the same.
#[test]
fn two_hands_of_one_file_name_stay_not_known() {
    let k = desk();
    k.erika();
    k.add("dddddddddddd", "Another", ERIKA);
    k.rename(FRIEND, "Friend");
    k.of_0_5_0(ERIKA);
    k.open("old.flatcraft");
    let project = k.saved();
    is_clean(&project.to_string());
    k.open("saved.flatcraft");
    assert_eq!(k.whose(1), Whose::NotKnown);
}

/// The hand goes while the project is open: the file gets the name the hand
/// had last.
#[test]
fn a_removed_hand_leaves_no_old_name_in_an_open_project() {
    let k = desk();
    k.erika();
    k.of_0_5_0(ERIKA);
    k.open("old.flatcraft");
    run(&mut k.s(), "object.copy", json!({ "ids": [1] }));
    k.make(&["one"], ERIKA);
    k.rename(FRIEND, "Friend");
    k.remove(FRIEND);
    let state = run(&mut k.s(), "document.state", json!({}));
    is_clean(&state.to_string());
    let project = k.saved();
    is_clean(&project.to_string());
    let friend = json!({ "id": FRIEND, "name": "Friend" });
    assert_eq!(kept(&project).0, friend);
    // Also what was copied before.
    run(&mut k.s(), "document.new", json!({}));
    run(&mut k.s(), "object.paste", json!({}));
    let project = k.saved();
    is_clean(&project.to_string());
    assert_eq!(kept(&project).0, friend);
}

#[test]
fn an_agent_and_the_clipboard_hear_only_the_name_of_now() {
    let k = desk();
    k.erika();
    let old = k.make(&["old"], ERIKA);
    k.old(old, &[ERIKA]);
    let new = k.make(&["one"], ERIKA);
    k.rename(FRIEND, "Friend");
    let state = run(&mut k.s(), "document.state", json!({}));
    is_clean(&state.to_string());
    for n in 0..2 {
        let h = &state["objects"][n]["handwriting"];
        assert_eq!(h["models"], json!([FRIEND]));
        assert_eq!(h["hand"]["name"], "Friend");
    }
    let copied = run(&mut k.s(), "object.copy", json!({ "ids": [old, new] }));
    is_clean(&copied.to_string());
    let out = {
        let s = k.s();
        flatcraft_engine::paste::out::snapshot(&s, &[old, new])
            .unwrap()
            .outgoing()
    };
    is_clean(&out.svg.unwrap());
    is_clean(&String::from_utf8_lossy(&out.pdf.unwrap()));
    is_clean(&out.text.unwrap());
    run(&mut k.s(), "document.new", json!({}));
    let pasted = run(&mut k.s(), "object.paste", json!({}));
    is_clean(&pasted.to_string());
    is_clean(&k.saved().to_string());
}

/// The copies FlatCraft keeps for itself: recovery, the cut list and Recent.
#[test]
fn the_copies_flatcraft_keeps_hold_no_file_name() {
    let k = desk();
    k.erika();
    k.of_0_5_0(ERIKA);
    k.open("old.flatcraft");
    k.make(&["one"], ERIKA);
    k.rename(FRIEND, "Friend");
    let s = k.s();
    let copies = flatcraft_engine::recovery::copies(&s, &Default::default(), 1);
    let [copy] = &copies[..] else {
        panic!("one changed document")
    };
    copy.write(k.d.out.path()).unwrap();
    let file = format!("{}.flatcraft", copy.doc_id);
    is_clean(&project_in(&k.d.out.path().join(file)).to_string());
    let id = s.doc().id();
    let taken = flatcraft_engine::cut_list::take::snapshot(&s, id, None, None).unwrap();
    drop(s);
    let (_, design, _) = taken.finish().unwrap();
    is_clean(&project::to_value(&design).unwrap().to_string());
}
