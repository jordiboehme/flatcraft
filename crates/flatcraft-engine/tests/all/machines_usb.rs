//! A USB machine knows its plotter (by serial) and whether it needs a reset;
//! the device watch tracks which plotters are connected.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use flatcraft_device::link::{Finder, Found, Link, LinkError};
use flatcraft_device::{PlotterProfile, ProfileStore};
use flatcraft_engine::devices::{DeviceWatch, PlotterPick};
use flatcraft_engine::machines::{
    self, EjectReason, Machine, MachineId, Machines, MarkKind, Remembered,
};

/// A finder whose list the test changes between polls.
#[derive(Clone, Default)]
struct ListFinder(Arc<Mutex<Vec<Found>>>, Arc<AtomicBool>);

impl ListFinder {
    fn set(&self, list: Vec<Found>) {
        *self.0.lock().unwrap() = list;
    }
    /// While true, `try_find` fails (the system could not list devices).
    fn fail(&self, on: bool) {
        self.1.store(on, Ordering::SeqCst);
    }
}

impl Finder for ListFinder {
    fn find(&self) -> Vec<Found> {
        self.0.lock().unwrap().clone()
    }
    fn try_find(&self) -> Result<Vec<Found>, LinkError> {
        if self.1.load(Ordering::SeqCst) {
            Err(LinkError::NothingSent("cannot list".into()))
        } else {
            Ok(self.find())
        }
    }
    fn open(&self, _: &Found) -> Result<Box<dyn Link>, LinkError> {
        Err(LinkError::Gone)
    }
}

fn found(pid: u16, serial: Option<&str>, port: &str) -> Found {
    Found {
        strings: Default::default(),
        vid: 0x0b4d,
        pid,
        serial: serial.map(Into::into),
        port: port.into(),
    }
}

fn profile(id: &str) -> PlotterProfile {
    let dir = tempfile::tempdir().unwrap();
    ProfileStore::load(dir.path()).unwrap().plotter(id).unwrap()
}

fn machine(serial: Option<&str>) -> Machine {
    Machine {
        id: MachineId("m-0000000000000001".into()),
        name: "Cameo".into(),
        profile_id: "silhouette-cameo-2".into(),
        save_to: None,
        remembered: Remembered::default(),
        job_files: None,
        blade: None,
        new_blade_at: None,
        tools: Vec::new(),
        pen_in: None,
        serial: serial.map(Into::into),
        needs_reset: false,
        eject: None,
        zero: Default::default(),
    }
}

fn watch(list: &[Found]) -> (DeviceWatch, ListFinder) {
    let f = ListFinder::default();
    f.set(list.to_vec());
    let mut w = DeviceWatch::new(Box::new(f.clone()));
    w.poll();
    (w, f)
}

fn info(id: &str) -> flatcraft_device::PresetInfo {
    flatcraft_device::PresetInfo {
        id: id.into(),
        name: id.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    }
}

const CAMEO2: u16 = 0x112b;

/// A machines file as FlatCraft 0.1.0 wrote it: File Output only.
const MACHINES_0_1_0: &str = r#"[[machine]]
id = "m-0123456789abcdef"
name = "File Output"
profile_id = "file-output-gpgl-cameo2"

[machine.save_to]
mode = "remember"
folder = "/tmp/out"

[machine.remembered]
last_used = "2026-12-10T10:00:00Z"
"#;

#[test]
fn a_0_1_0_machines_file_loads() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("machines.toml"), MACHINES_0_1_0).unwrap();
    let m = Machines::read(dir.path()).unwrap();
    assert_eq!(m.list.len(), 1);
    assert_eq!(m.list[0].serial, None);
    assert!(!m.list[0].needs_reset);
}

#[test]
fn a_0_2_0_machines_file_loads() {
    // The 0.2.0 shape: File Output as in 0.1.0, plus a USB machine with
    // its blade, its new-blade mark, its serial and a reset mark.
    let dir = tempfile::tempdir().unwrap();
    let text = format!(
        r#"{MACHINES_0_1_0}
[[machine]]
id = "m-fedcba9876543210"
name = "Cameo"
profile_id = "silhouette-cameo-2"
blade = "autoblade"
new_blade_at = "2026-12-12T09:00:00Z"
serial = "805061H"
needs_reset = true

[machine.remembered]
"#
    );
    std::fs::write(dir.path().join("machines.toml"), text).unwrap();
    let m = Machines::read(dir.path()).unwrap();
    assert_eq!(m.list.len(), 2);
    let file = &m.list[0];
    assert_eq!(file.name, "File Output");
    assert_eq!(file.profile_id, "file-output-gpgl-cameo2");
    assert_eq!(
        file.save_to,
        Some(machines::SaveTo::Remember(Some("/tmp/out".into())))
    );
    let usb = &m.list[1];
    assert_eq!(usb.id.0, "m-fedcba9876543210");
    assert_eq!(usb.name, "Cameo");
    assert_eq!(usb.profile_id, "silhouette-cameo-2");
    assert_eq!(usb.blade.as_deref(), Some("autoblade"));
    assert_eq!(usb.new_blade_at.as_deref(), Some("2026-12-12T09:00:00Z"));
    assert_eq!(usb.serial.as_deref(), Some("805061H"));
    assert!(usb.needs_reset);
    assert_eq!(usb.save_to, None);
}

#[test]
fn a_file_output_machine_on_an_hpgl_preset_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(None);
    m.list[0].profile_id = "file-output-hpgl-lines".into();
    m.save(dir.path()).unwrap();
    let back = Machines::read(dir.path()).unwrap();
    assert_eq!(back.list[0].profile_id, "file-output-hpgl-lines");
    let store = ProfileStore::load(tempfile::tempdir().unwrap().path()).unwrap();
    let profile = store.plotter(&back.list[0].profile_id).unwrap();
    assert_eq!(machines::kind(&profile), machines::MachineKind::File);
}

#[test]
fn a_0_2_0_machines_file_loads_with_its_reset_mark() {
    // As 0.2.0 wrote it: a USB machine bound to its plotter and marked
    // for a power cycle, plus File Output.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("machines.toml"),
        r#"[[machine]]
id = "m-0123456789abcdef"
name = "File Output"
profile_id = "file-output-gpgl-cameo2"

[machine.save_to]
mode = "remember"
folder = "/tmp/out"

[machine.remembered]

[[machine]]
id = "m-fedcba9876543210"
name = "Cameo"
profile_id = "silhouette-cameo-2"
serial = "805061H"
needs_reset = true

[machine.remembered]
last_used = "2026-12-16T10:00:00Z"
"#,
    )
    .unwrap();
    let m = Machines::read(dir.path()).unwrap();
    assert_eq!(m.list.len(), 2);
    let usb = &m.list[1];
    assert_eq!(usb.serial.as_deref(), Some("805061H"));
    assert!(usb.needs_reset);
    assert_eq!(usb.eject, None);
    assert_eq!(usb.mark(), Some(MarkKind::PowerCycle));
    assert!(usb.has_mark());
    assert_eq!(m.list[0].mark(), None);
}

#[test]
fn a_0_1_0_machines_file_has_no_mark() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("machines.toml"), MACHINES_0_1_0).unwrap();
    let m = Machines::read(dir.path()).unwrap();
    assert_eq!(m.list[0].eject, None);
    assert_eq!(m.list[0].mark(), None);
    assert!(!m.list[0].has_mark());
}

#[test]
fn eject_marks_roundtrip_and_are_not_written_while_unset() {
    let dir = tempfile::tempdir().unwrap();
    let mut ms = Machines::seeded(None);
    let id = ms.list[0].id.clone();
    ms.save(dir.path()).unwrap();
    let text = std::fs::read_to_string(dir.path().join("machines.toml")).unwrap();
    assert!(!text.contains("eject"), "{text}");

    ms.set_marks(
        dir.path(),
        &id,
        false,
        Some(EjectReason::CancelledAtPlotter),
    )
    .unwrap();
    let text = std::fs::read_to_string(dir.path().join("machines.toml")).unwrap();
    assert!(text.contains(r#"eject = "cancelled_at_plotter""#), "{text}");
    assert!(!text.contains("needs_reset"), "{text}");
    let back = Machines::read(dir.path()).unwrap();
    assert_eq!(back.list[0].eject, Some(EjectReason::CancelledAtPlotter));
    assert_eq!(
        back.list[0].mark(),
        Some(MarkKind::Eject(EjectReason::CancelledAtPlotter))
    );
    assert!(back.list[0].has_mark());
    assert_eq!(ms, back, "the copy in memory follows the file");

    ms.set_marks(dir.path(), &id, false, Some(EjectReason::StoppedBeforeHome))
        .unwrap();
    let back = Machines::read(dir.path()).unwrap();
    assert_eq!(
        back.list[0].mark(),
        Some(MarkKind::Eject(EjectReason::StoppedBeforeHome))
    );

    // A power cycle also homes the head: it wins over an eject.
    ms.set_marks(dir.path(), &id, true, Some(EjectReason::EndNotSeen))
        .unwrap();
    let back = Machines::read(dir.path()).unwrap();
    assert!(back.list[0].needs_reset);
    assert_eq!(back.list[0].eject, Some(EjectReason::EndNotSeen));
    assert_eq!(back.list[0].mark(), Some(MarkKind::PowerCycle));
    assert!(back.list[0].has_mark());

    ms.set_marks(dir.path(), &id, false, Some(EjectReason::EndNotSeen))
        .unwrap();
    let back = Machines::read(dir.path()).unwrap();
    assert_eq!(
        back.list[0].mark(),
        Some(MarkKind::Eject(EjectReason::EndNotSeen))
    );
    assert!(back.list[0].has_mark());

    ms.set_marks(dir.path(), &id, true, Some(EjectReason::EndNotSeen))
        .unwrap();
    ms.clear_reset(dir.path(), &id).unwrap();
    let back = Machines::read(dir.path()).unwrap();
    assert_eq!(back.list[0].mark(), None);
    assert!(!back.list[0].has_mark());
    let text = std::fs::read_to_string(dir.path().join("machines.toml")).unwrap();
    assert!(
        !text.contains("eject") && !text.contains("needs_reset"),
        "{text}"
    );
}

#[test]
fn serial_and_reset_roundtrip_and_are_not_written_while_unset() {
    let dir = tempfile::tempdir().unwrap();
    let mut ms = Machines::seeded(None);
    let id = ms.list[0].id.clone();
    ms.save(dir.path()).unwrap();
    let text = std::fs::read_to_string(dir.path().join("machines.toml")).unwrap();
    assert!(
        !text.contains("serial") && !text.contains("needs_reset"),
        "{text}"
    );

    ms.list[0].serial = Some("ABC123".into());
    ms.save(dir.path()).unwrap();
    ms.mark_needs_reset(dir.path(), &id).unwrap();
    let back = Machines::read(dir.path()).unwrap();
    assert_eq!(back.list[0].serial.as_deref(), Some("ABC123"));
    assert!(back.list[0].needs_reset);

    let mut back = back;
    back.clear_reset(dir.path(), &id).unwrap();
    let text = std::fs::read_to_string(dir.path().join("machines.toml")).unwrap();
    assert!(
        text.contains("ABC123") && !text.contains("needs_reset"),
        "{text}"
    );
}

#[test]
fn add_with_serial_stores_the_serial() {
    let mut ms = Machines::default();
    let info = info("silhouette-cameo-2");
    let id = ms.add_with_serial(&info, false, Some("S1".into()));
    assert_eq!(ms.get(&id).unwrap().serial.as_deref(), Some("S1"));
    let id2 = ms.add(&info, false);
    assert_eq!(ms.get(&id2).unwrap().serial, None);
}

#[test]
fn one_plotter_of_the_preset_is_picked() {
    let other = Found {
        strings: Default::default(),
        vid: 0x0b4d,
        pid: 0x1121,
        serial: Some("X".into()),
        port: "p0".into(),
    };
    let mine = found(CAMEO2, Some("S1"), "p1");
    let (w, _) = watch(&[other, mine.clone()]);
    assert_eq!(
        w.plotter_for(&machine(None), &profile("silhouette-cameo-2")),
        Ok(mine)
    );
    let (w, _) = watch(&[]);
    assert_eq!(
        w.plotter_for(&machine(None), &profile("silhouette-cameo-2")),
        Err(PlotterPick::NotConnected)
    );
}

#[test]
fn the_alias_product_id_belongs_to_the_same_preset() {
    // The Portrait 4 also shows as 0x113b.
    let p = profile("silhouette-portrait-4");
    let flatcraft_device::TransportSpec::Usb { pid, .. } = p.transport else {
        panic!("not USB")
    };
    let alias_pid = if pid == 0x113b { 0x113f } else { 0x113b };
    let alias = found(alias_pid, Some("P4"), "p1");
    let (w, _) = watch(std::slice::from_ref(&alias));
    let mut m = machine(None);
    m.profile_id = p.id.clone();
    assert_eq!(w.plotter_for(&m, &p), Ok(alias));
}

#[test]
fn two_plotters_without_a_saved_serial_ask() {
    let (w, _) = watch(&[
        found(CAMEO2, Some("A"), "p1"),
        found(CAMEO2, Some("B"), "p2"),
    ]);
    assert_eq!(
        w.plotter_for(&machine(None), &profile("silhouette-cameo-2")),
        Err(PlotterPick::SeveralConnected)
    );
}

#[test]
fn a_saved_serial_never_takes_another_plotter() {
    let p = profile("silhouette-cameo-2");
    let (w, _) = watch(&[found(CAMEO2, Some("B"), "p2")]);
    assert_eq!(
        w.plotter_for(&machine(Some("A")), &p),
        Err(PlotterPick::WrongSerial)
    );
    // A plotter that reports no serial is not taken either.
    let (w, _) = watch(&[found(CAMEO2, None, "p2")]);
    assert_eq!(
        w.plotter_for(&machine(Some("A")), &p),
        Err(PlotterPick::WrongSerial)
    );
    // Another model only: not connected.
    let (w, _) = watch(&[Found {
        pid: 0x1121,
        ..found(CAMEO2, Some("A"), "p3")
    }]);
    assert_eq!(
        w.plotter_for(&machine(Some("A")), &p),
        Err(PlotterPick::NotConnected)
    );
    let (w, _) = watch(&[]);
    assert_eq!(
        w.plotter_for(&machine(Some("A")), &p),
        Err(PlotterPick::NotConnected)
    );
    // The right one among several is taken.
    let right = found(CAMEO2, Some("A"), "p1");
    let (w, _) = watch(&[found(CAMEO2, Some("B"), "p2"), right.clone()]);
    assert_eq!(w.plotter_for(&machine(Some("A")), &p), Ok(right));
}

#[test]
fn serials_compare_ignoring_case() {
    let lower = found(CAMEO2, Some("abc123"), "p1");
    let (w, _) = watch(std::slice::from_ref(&lower));
    assert_eq!(
        w.plotter_for(&machine(Some("ABC123")), &profile("silhouette-cameo-2")),
        Ok(lower)
    );
}

#[test]
fn away_and_back_is_seen() {
    let p = profile("silhouette-cameo-2");
    let m = machine(Some("A"));
    let here = found(CAMEO2, Some("A"), "p1");
    let (mut w, f) = watch(std::slice::from_ref(&here));
    assert!(!w.seen_away_and_back(&m), "never watched");
    w.watch_for_reset(&m, &p);
    w.poll();
    assert!(!w.seen_away_and_back(&m), "present, then present");
    f.set(vec![]);
    w.poll();
    assert!(!w.seen_away_and_back(&m), "gone with no return");
    f.set(vec![found(CAMEO2, Some("B"), "p2")]);
    w.poll();
    assert!(!w.seen_away_and_back(&m), "a different plotter came back");
    f.set(vec![here.clone()]);
    w.poll();
    assert!(w.seen_away_and_back(&m), "present, gone, back");
    // Watching again starts over.
    w.watch_for_reset(&m, &p);
    assert!(!w.seen_away_and_back(&m));
    w.poll();
    assert!(!w.seen_away_and_back(&m));
}

#[test]
fn away_and_back_without_a_serial_follows_the_port() {
    let p = profile("silhouette-cameo-2");
    let m = machine(None);
    let here = found(CAMEO2, None, "usb-1");
    let (mut w, f) = watch(std::slice::from_ref(&here));
    w.watch_for_reset(&m, &p);
    f.set(vec![]);
    w.poll();
    f.set(vec![here]);
    w.poll();
    assert!(w.seen_away_and_back(&m));
    // Another machine is not the watched one.
    let mut other = machine(None);
    other.id = MachineId("m-2".into());
    assert!(!w.seen_away_and_back(&other));
}

#[test]
fn another_model_going_and_coming_is_not_the_plotter_of_the_machine() {
    let p = profile("silhouette-cameo-2");
    let m = machine(None);
    let other = Found {
        pid: 0x1121,
        ..found(CAMEO2, None, "usb-9")
    };
    let (mut w, f) = watch(std::slice::from_ref(&other));
    w.watch_for_reset(&m, &p);
    f.set(vec![]);
    w.poll();
    f.set(vec![other]);
    w.poll();
    assert!(!w.seen_away_and_back(&m));
}

#[test]
fn a_failed_listing_is_not_a_switch_off_and_on() {
    let p = profile("silhouette-cameo-2");
    let m = machine(Some("A"));
    let here = found(CAMEO2, Some("A"), "p1");
    let (mut w, f) = watch(std::slice::from_ref(&here));
    w.watch_for_reset(&m, &p);
    f.set(vec![]);
    f.fail(true);
    w.poll();
    assert_eq!(
        w.found(),
        std::slice::from_ref(&here),
        "a failed listing keeps the list"
    );
    f.set(vec![here]);
    f.fail(false);
    w.poll();
    assert!(!w.seen_away_and_back(&m));
}

#[test]
fn a_failed_listing_keeps_a_real_away_and_back() {
    let p = profile("silhouette-cameo-2");
    let m = machine(Some("A"));
    let here = found(CAMEO2, Some("A"), "p1");
    let (mut w, f) = watch(std::slice::from_ref(&here));
    w.watch_for_reset(&m, &p);
    f.set(vec![]);
    w.poll();
    f.fail(true);
    w.poll();
    f.fail(false);
    f.set(vec![here]);
    w.poll();
    assert!(w.seen_away_and_back(&m));
}

#[test]
fn a_port_watch_takes_only_a_serial_less_plotter_of_the_same_model() {
    let p = profile("silhouette-cameo-2");
    let m = machine(None);
    let here = found(CAMEO2, None, "usb-1");
    let (mut w, f) = watch(std::slice::from_ref(&here));
    w.watch_for_reset(&m, &p);
    f.set(vec![]);
    w.poll();
    // Another model on the same port is not it.
    f.set(vec![Found {
        pid: 0x1121,
        ..here.clone()
    }]);
    w.poll();
    assert!(!w.seen_away_and_back(&m));
    // A plotter with a serial on the same port is not it either.
    f.set(vec![found(CAMEO2, Some("Z"), "usb-1")]);
    w.poll();
    assert!(!w.seen_away_and_back(&m));
    // The same model without a serial is, and the port compares ignoring case.
    f.set(vec![found(CAMEO2, None, "USB-1")]);
    w.poll();
    assert!(w.seen_away_and_back(&m));
}

#[test]
fn a_serial_watch_takes_only_the_same_model() {
    let p = profile("silhouette-cameo-2");
    let m = machine(Some("A"));
    let here = found(CAMEO2, Some("A"), "p1");
    let (mut w, f) = watch(std::slice::from_ref(&here));
    w.watch_for_reset(&m, &p);
    f.set(vec![]);
    w.poll();
    f.set(vec![Found {
        pid: 0x1121,
        ..here
    }]);
    w.poll();
    assert!(!w.seen_away_and_back(&m));
}

#[test]
fn blank_serials_bind_nothing() {
    let p = profile("silhouette-cameo-2");
    let (w, _) = watch(&[
        found(CAMEO2, Some(""), "p1"),
        found(CAMEO2, Some("  "), "p2"),
    ]);
    assert_eq!(
        w.plotter_for(&machine(Some("")), &p),
        Err(PlotterPick::SeveralConnected)
    );
    assert_eq!(
        w.plotter_for(&machine(None), &p),
        Err(PlotterPick::SeveralConnected)
    );
    let mut ms = Machines::default();
    let id = ms.add_with_serial(&info("silhouette-cameo-2"), false, Some(" ".into()));
    assert_eq!(ms.get(&id).unwrap().serial, None);
    let id = ms.add_with_serial(&info("silhouette-cameo-2"), false, Some("S1".into()));
    assert_eq!(ms.get(&id).unwrap().serial.as_deref(), Some("S1"));
}

#[test]
fn a_plotter_that_is_off_can_be_watched_by_its_saved_serial() {
    let p = profile("silhouette-cameo-2");
    let m = machine(Some("A"));
    let (mut w, f) = watch(&[]);
    w.watch_for_reset(&m, &p);
    assert!(w.is_watched(&m.id));
    w.poll();
    assert!(!w.seen_away_and_back(&m), "still off");
    f.set(vec![found(CAMEO2, Some("A"), "p1")]);
    w.poll();
    assert!(
        !w.seen_away_and_back(&m),
        "only switched on: it was never seen away"
    );
    // Seen there, then away, then back: that counts.
    f.set(vec![]);
    w.poll();
    f.set(vec![found(CAMEO2, Some("A"), "p1")]);
    w.poll();
    assert!(w.seen_away_and_back(&m), "seen away and back");
}

#[test]
fn a_gone_plotter_without_a_saved_serial_is_not_watched() {
    let p = profile("silhouette-cameo-2");
    let m = machine(None);
    let (mut w, f) = watch(&[]);
    w.watch_for_reset(&m, &p);
    f.set(vec![found(CAMEO2, None, "p1")]);
    w.poll();
    assert!(!w.seen_away_and_back(&m));
}

#[test]
fn the_reset_mark_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let mut ms = Machines::seeded(None);
    ms.save(dir.path()).unwrap();
    let id = ms.list[0].id.clone();
    ms.mark_needs_reset(dir.path(), &id).unwrap();
    assert!(ms.get(&id).unwrap().needs_reset);
    assert!(
        Machines::read(dir.path())
            .unwrap()
            .get(&id)
            .unwrap()
            .needs_reset
    );
    ms.clear_reset(dir.path(), &id).unwrap();
    assert!(!ms.get(&id).unwrap().needs_reset);
    assert!(
        !Machines::read(dir.path())
            .unwrap()
            .get(&id)
            .unwrap()
            .needs_reset
    );
}

#[test]
fn set_serial_points_the_machine_at_another_plotter_and_keeps_its_mark() {
    let dir = tempfile::tempdir().unwrap();
    let mut ms = Machines::seeded(None);
    let id = ms.add_with_serial(&info("silhouette-cameo-2"), false, None);
    ms.save(dir.path()).unwrap();
    ms.mark_needs_reset(dir.path(), &id).unwrap();
    // Another FlatCraft stored a change meanwhile: it is kept.
    let mut other = Machines::read(dir.path()).unwrap();
    other.rename(&id, "Shop cutter").unwrap();
    other.save(dir.path()).unwrap();
    ms.set_serial(dir.path(), &id, Some("SER2".into())).unwrap();
    let stored = Machines::read(dir.path()).unwrap();
    let m = stored.get(&id).unwrap();
    assert_eq!(m.serial.as_deref(), Some("SER2"));
    assert!(m.needs_reset, "a new serial keeps the reset mark");
    assert_eq!(m.name, "Shop cutter");
    assert_eq!(ms.get(&id).unwrap().serial.as_deref(), Some("SER2"));
    // A blank serial is none.
    ms.set_serial(dir.path(), &id, Some("  ".into())).unwrap();
    assert_eq!(
        Machines::read(dir.path()).unwrap().get(&id).unwrap().serial,
        None
    );
}

#[test]
fn a_file_machine_gets_no_serial() {
    let mut ms = Machines::default();
    let id = ms.add_with_serial(&info("file-output-gpgl-cameo2"), true, Some("S1".into()));
    assert_eq!(ms.get(&id).unwrap().serial, None);
}

#[test]
fn two_machines_are_watched_at_once() {
    let p = profile("silhouette-cameo-2");
    let a = machine(Some("A"));
    let mut b = machine(Some("B"));
    b.id = MachineId("m-2".into());
    let (pa, pb) = (
        found(CAMEO2, Some("A"), "p1"),
        found(CAMEO2, Some("B"), "p2"),
    );
    let (mut w, f) = watch(&[pa.clone(), pb.clone()]);
    w.watch_for_reset(&a, &p);
    w.watch_for_reset(&b, &p);
    assert!(w.is_watched(&a.id) && w.is_watched(&b.id));
    f.set(vec![]);
    w.poll();
    f.set(vec![pa]);
    w.poll();
    assert!(w.seen_away_and_back(&a));
    assert!(!w.seen_away_and_back(&b), "B is still away");
    f.set(vec![found(CAMEO2, Some("A"), "p1"), pb]);
    w.poll();
    assert!(w.seen_away_and_back(&b));
    w.unwatch(&a.id);
    assert!(!w.is_watched(&a.id) && !w.seen_away_and_back(&a));
    assert!(w.is_watched(&b.id), "the other watch stays");
}

#[test]
fn the_plotter_a_send_went_to_is_watched_even_when_the_list_lost_it() {
    let p = profile("silhouette-cameo-2");
    let m = machine(None);
    let sent_to = found(CAMEO2, None, "usb-1");
    // The list was taken after the plotter went away: plotter_for finds
    // nothing, but the send knows its plotter.
    let (mut w, f) = watch(&[]);
    w.watch_for_reset(&m, &p);
    assert!(!w.is_watched(&m.id), "nothing to pick");
    w.watch_plotter(&m, &p, &sent_to);
    assert!(w.is_watched(&m.id));
    f.set(vec![sent_to]);
    w.poll();
    assert!(w.seen_away_and_back(&m), "it was away when the watch began");
    // Another model is never the plotter of the machine.
    let mut w2 = watch(&[]).0;
    w2.watch_plotter(&m, &p, &found(0x1121, None, "usb-1"));
    assert!(!w2.is_watched(&m.id));
}

#[test]
fn a_listing_taken_outside_the_watch_counts_like_a_poll() {
    let p = profile("silhouette-cameo-2");
    let m = machine(Some("A"));
    let here = found(CAMEO2, Some("A"), "p1");
    let (mut w, _f) = watch(std::slice::from_ref(&here));
    w.watch_for_reset(&m, &p);
    assert!(!w.take_listing(Err(LinkError::NothingSent("x".into()))));
    assert_eq!(
        w.found(),
        std::slice::from_ref(&here),
        "a failed listing changes nothing"
    );
    assert!(w.take_listing(Ok(vec![])));
    assert!(w.take_listing(Ok(vec![here])));
    assert!(w.seen_away_and_back(&m));
}

#[test]
fn update_waits_for_another_process_that_writes_the_machines() {
    // Another FlatCraft process holds the machines file lock (OS file locks
    // belong to the open handle, so a handle of the test is "another
    // process") while it reads, changes and writes the file. Our update
    // waits, then reads what it wrote: its change is kept.
    let dir = tempfile::tempdir().unwrap();
    let mut seeded = Machines::seeded(None);
    let id = seeded.list[0].id.clone();
    seeded.save(dir.path()).unwrap();
    let lock_path = dir.path().join(flatcraft_engine::locks::MACHINES_LOCK);
    let other = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .unwrap();
    other.lock().unwrap();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let (path, id) = (dir.path(), id.clone());
        let base = seeded.clone();
        scope.spawn(move || {
            let (_, written) = Machines::update(path, &base, |m| {
                m.rename(&id, "Ours").unwrap();
            });
            written.unwrap();
            done_tx.send(()).unwrap();
        });
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_millis(300))
                .is_err(),
            "the update waits for the lock"
        );
        // The other process writes its mark, then lets go.
        seeded.list[0].needs_reset = true;
        seeded.save(dir.path()).unwrap();
        drop(other);
        done_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the update goes on once the lock is free");
    });
    let now = Machines::read(dir.path()).unwrap();
    let m = now.get(&id).unwrap();
    assert_eq!(m.name, "Ours");
    assert!(m.needs_reset, "the other process's mark is kept");
}

#[test]
fn the_window_polls_keep_what_the_watch_of_a_marked_machine_saw() {
    // A guard for #64 (its away-and-back cause was not reproduced): the
    // job's watch of the plotter (`watch_plotter`, as after a broken
    // write) and the window's listings (`Session::take_device_listing`,
    // which reads the marks from machines.toml) are one watch. The polls
    // never start it over, so the plotter going away and coming back is
    // seen, and the mark stays.
    let dir = tempfile::tempdir().unwrap();
    let mut all = Machines::seeded(None);
    let id = all.add_with_serial(&info("silhouette-cameo-2"), false, Some("SER1".into()));
    all.save(dir.path()).unwrap();
    all.mark_needs_reset(dir.path(), &id).unwrap();
    let here = found(CAMEO2, Some("SER1"), "usb-1");
    let f = ListFinder::default();
    f.set(vec![here.clone()]);
    let profiles = ProfileStore::load(&dir.path().join("profiles")).unwrap();
    let mut s = flatcraft_engine::session::Session::with_finder(
        profiles,
        flatcraft_engine::prefs::Preferences::default(),
        true,
        dir.path().to_path_buf(),
        Arc::new(f.clone()),
    );
    let m = Machines::read(dir.path())
        .unwrap()
        .get(&id)
        .unwrap()
        .clone();
    let p = profile("silhouette-cameo-2");
    let seen = |s: &flatcraft_engine::session::Session| {
        flatcraft_engine::devices::lock(&s.devices).seen_away_and_back(&m)
    };
    s.poll_devices();
    // The send's own watch, as the job leaves its mark.
    flatcraft_engine::devices::lock(&s.devices).watch_plotter(&m, &p, &here);
    s.poll_devices();
    s.poll_devices();
    assert!(!seen(&s), "still there");
    f.set(vec![]);
    s.poll_devices();
    s.poll_devices();
    assert!(!seen(&s), "away, not back yet");
    f.set(vec![here]);
    s.poll_devices();
    assert!(seen(&s), "away and back");
    s.poll_devices();
    assert!(seen(&s), "a later poll keeps it");
    assert!(
        Machines::read(dir.path())
            .unwrap()
            .get(&id)
            .unwrap()
            .needs_reset
    );
}

/// A user preset file in `dir/plotters`.
fn user_preset(dir: &Path, id: &str, body: &str) {
    let plotters = dir.join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join(format!("{id}.toml")),
        format!("id = \"{id}\"\nname = \"{id}\"\n{body}"),
    )
    .unwrap();
}

#[test]
fn the_cameo_2_family_is_its_system_preset_and_the_copies_that_stay_a_cameo_2() {
    let dir = tempfile::tempdir().unwrap();
    user_preset(
        dir.path(),
        "fc20",
        "inherits = \"silhouette-cameo-2\"\nknife_compensation = { Firmware = { fc = 20 } }\n",
    );
    // A copy of a copy.
    user_preset(dir.path(), "fc20b", "inherits = \"fc20\"\n");
    user_preset(
        dir.path(),
        "other-pid",
        "inherits = \"silhouette-cameo-2\"\ntransport = { Usb = { vid = 0x0b4d, pid = 0x1137 } }\n",
    );
    user_preset(
        dir.path(),
        "other-dialect",
        "inherits = \"silhouette-cameo-2\"\nprotocol = { Gpgl = { dialect = \"Cameo4Plus\" } }\n",
    );
    user_preset(
        dir.path(),
        "to-file",
        "inherits = \"silhouette-cameo-2\"\ntransport = { File = { extension = \"gpgl\" } }\n",
    );
    let p = ProfileStore::load(dir.path()).unwrap();
    // The re-aimed copies resolve: they leave the family by what they
    // talk to, not by an error.
    for id in ["fc20", "fc20b", "other-pid", "other-dialect", "to-file"] {
        assert!(p.plotter(id).is_ok(), "{id}: {:?}", p.plotter(id));
    }
    let ids: Vec<String> = machines::usb_family(&p, "silhouette-cameo-2")
        .into_iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(ids, ["silhouette-cameo-2", "fc20", "fc20b"]);
    assert_eq!(
        machines::family_root(&p, "fc20b").as_deref(),
        Some("silhouette-cameo-2")
    );
    for id in [
        "other-pid",
        "other-dialect",
        "to-file",
        "simulator:silhouette-cameo-2",
        "nope",
    ] {
        assert_eq!(machines::family_root(&p, id), None, "{id}");
    }
}

/// The speed and the form an own preset sends are the person's choice for
/// the same cutter; its USB ids tell which one it is.
#[test]
fn an_hpgl_cutter_with_a_speed_of_its_own_stays_in_its_family() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = ProfileStore::load(dir.path()).unwrap();
    let mut p = store.plotter("vevor-eh-720ts").unwrap();
    p.id = "slow".into();
    p.name = "slow".into();
    let flatcraft_device::Protocol::Hpgl { speed, .. } = &mut p.protocol else {
        panic!("HPGL");
    };
    assert_eq!(*speed, None);
    *speed = Some(20);
    store.save_user_plotter(&p, "vevor-eh-720ts").unwrap();
    assert_eq!(
        machines::family_root(&store, "slow").as_deref(),
        Some("vevor-eh-720ts")
    );
}

#[test]
fn file_output_and_the_test_machine_are_not_in_the_cameo_2_family() {
    let p = ProfileStore::load(tempfile::tempdir().unwrap().path()).unwrap();
    assert_eq!(machines::family_root(&p, "file-output-gpgl-cameo2"), None);
    assert_eq!(machines::family_root(&p, "test-machine"), None);
    assert!(!machines::same_plotter(
        &p,
        "file-output-gpgl-cameo2",
        "silhouette-cameo-2"
    ));
    assert!(!machines::same_plotter(
        &p,
        "test-machine",
        "silhouette-cameo-2"
    ));
    assert!(machines::same_plotter(
        &p,
        "file-output-gpgl-cameo2",
        "file-output-gpgl-cameo2"
    ));
    assert!(machines::usb_family(&p, "file-output-gpgl-cameo2").is_empty());
    // Another model is another family.
    assert!(!machines::same_plotter(
        &p,
        "silhouette-cameo-1",
        "silhouette-cameo-2"
    ));
}

/// A machines file as FlatCraft 0.1.0 wrote it, with a machine on the user
/// preset "fc20" (0.1.0 had no serial and no reset mark).
const V010_ON_USER_PRESET: &str = r#"[[machine]]
id = "m-0123456789abcdef"
name = "Cameo"
profile_id = "fc20"
blade = "AutoBlade"
new_blade_at = "2026-12-01T09:00:00Z"

[machine.remembered]
last_used = "2026-12-10T10:00:00Z"
"#;

/// The same as 0.2.0 wrote it: a serial and a reset mark, beside the blade.
const V020_ON_USER_PRESET: &str = r#"[[machine]]
id = "m-0123456789abcdef"
name = "Cameo"
profile_id = "fc20"
blade = "AutoBlade"
new_blade_at = "2026-12-01T09:00:00Z"
serial = "805061H"
needs_reset = true

[machine.remembered]
last_used = "2026-12-16T10:00:00Z"
"#;

#[test]
fn machines_files_of_0_1_0_and_0_2_0_on_a_user_preset_load() {
    for text in [V010_ON_USER_PRESET, V020_ON_USER_PRESET] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("machines.toml"), text).unwrap();
        let m = Machines::read(dir.path()).unwrap();
        assert_eq!(m.list[0].profile_id, "fc20");
        m.save(dir.path()).unwrap();
        let again = Machines::read(dir.path()).unwrap();
        assert_eq!(again, m);
        assert_eq!(again.list[0].profile_id, "fc20");
    }
}

#[test]
fn a_usb_machine_is_offered_its_family_only() {
    let dir = tempfile::tempdir().unwrap();
    user_preset(
        dir.path(),
        "fc20",
        "inherits = \"silhouette-cameo-2\"\nknife_compensation = { Firmware = { fc = 20 } }\n",
    );
    // Not a Cameo 2 any more: never offered.
    user_preset(
        dir.path(),
        "to-file",
        "inherits = \"silhouette-cameo-2\"\ntransport = { File = { extension = \"gpgl\" } }\n",
    );
    let p = ProfileStore::load(dir.path()).unwrap();
    let mut m = Machines::seeded(Some(dir.path().to_path_buf()));
    let file_output = m.list[0].id.clone();
    let cameo = m.add_with_serial(&info("silhouette-cameo-2"), false, Some("SER1".into()));
    let ids = |m: &Machines, id: &MachineId| -> Vec<String> {
        m.presets_for(&p, id).into_iter().map(|i| i.id).collect()
    };
    assert_eq!(ids(&m, &cameo), ["silhouette-cameo-2", "fc20"]);
    assert!(ids(&m, &file_output).is_empty());
    assert!(ids(&m, &MachineId("m-ffffffffffffffff".into())).is_empty());
    m.put_profile(&cameo, "fc20");
    assert_eq!(m.get(&cameo).unwrap().profile_id, "fc20");
    assert_eq!(ids(&m, &cameo), ["silhouette-cameo-2", "fc20"]);
    // A preset that is gone or left the family offers nothing.
    m.put_profile(&cameo, "to-file");
    assert!(ids(&m, &cameo).is_empty());
    m.put_profile(&cameo, "gone");
    assert!(ids(&m, &cameo).is_empty());
}

/// Who uses a preset, and who could: the same rule as `presets_for`.
#[test]
fn users_of_and_could_use_follow_presets_for() {
    let dir = tempfile::tempdir().unwrap();
    user_preset(dir.path(), "fc20", "inherits = \"silhouette-cameo-2\"\n");
    user_preset(dir.path(), "fc21", "inherits = \"fc20\"\n");
    // Aimed at another USB id: no Cameo 2 any more.
    user_preset(
        dir.path(),
        "aimed",
        "inherits = \"silhouette-cameo-2\"\ntransport = { Usb = { vid = 0x0b4d, pid = 0x1137 } }\n",
    );
    user_preset(dir.path(), "mine", "inherits = \"file-output-hpgl\"\n");
    let p = ProfileStore::load(dir.path()).unwrap();
    let mut m = Machines::seeded(None);
    let mut add = |preset: &str, name: &str| {
        let mut i = info(preset);
        i.name = name.into();
        m.add_with_serial(&i, false, Some(name.into()));
    };
    add("silhouette-cameo-2", "A");
    add("fc20", "B");
    add("aimed", "C");
    add("silhouette-cameo-4", "D");
    add("gone", "E");
    let names =
        |list: Vec<&Machine>| -> Vec<String> { list.into_iter().map(|x| x.name.clone()).collect() };
    assert_eq!(names(m.users_of("fc20")), ["B"]);
    assert!(m.users_of("fc21").is_empty());
    assert_eq!(names(m.could_use(&p, "fc20")), ["A"]);
    assert_eq!(names(m.could_use(&p, "fc21")), ["A", "B"]);
    assert_eq!(names(m.could_use(&p, "silhouette-cameo-2")), ["B"]);
    for none in ["aimed", "mine", "gone", "simulator-silhouette-cameo-2"] {
        assert!(m.could_use(&p, none).is_empty(), "{none}");
    }
    // One rule: what could use a preset is offered it.
    for preset in p.plotters() {
        for x in &m.list {
            let offered = m.presets_for(&p, &x.id).iter().any(|i| i.id == preset.id);
            let could = m.could_use(&p, &preset.id).iter().any(|y| y.id == x.id);
            let uses = x.profile_id == preset.id;
            assert_eq!(offered && !uses, could, "{} on {}", preset.id, x.name);
        }
    }
}

/// A profile store with the user preset "fc20", a copy of the Cameo 2.
fn with_fc20(dir: &Path) -> ProfileStore {
    user_preset(
        dir,
        "fc20",
        "inherits = \"silhouette-cameo-2\"\nknife_compensation = { Firmware = { fc = 20 } }\n",
    );
    ProfileStore::load(dir).unwrap()
}

/// Sets when the machine `id` was used last.
fn used_at(m: &mut Machines, id: &MachineId, at: &str) {
    m.list
        .iter_mut()
        .find(|x| &x.id == id)
        .unwrap()
        .remembered
        .last_used = Some(at.into());
}

#[test]
fn an_exact_preset_match_wins_over_the_family() {
    let dir = tempfile::tempdir().unwrap();
    let p = with_fc20(dir.path());
    let mut m = Machines::seeded(Some(dir.path().to_path_buf()));
    let mut a = info("silhouette-cameo-2");
    a.name = "A".into();
    let a = m.add_with_serial(&a, false, Some("SER1".into()));
    let mut b = info("fc20");
    b.name = "B".into();
    let b = m.add_with_serial(&b, false, Some("SER2".into()));
    used_at(&mut m, &a, "2026-12-10T10:00:00Z");
    used_at(&mut m, &b, "2026-12-11T10:00:00Z");
    let of = |m: &Machines, plotter: &str| m.for_plotter(&p, plotter).map(|x| x.id.clone());
    assert_eq!(of(&m, "silhouette-cameo-2"), Some(a.clone()));
    assert_eq!(of(&m, "fc20"), Some(b.clone()));
    // With only B, the Cameo 2 document finds B through the family.
    m.remove(&a);
    assert_eq!(of(&m, "silhouette-cameo-2"), Some(b.clone()));
    // Among several of the family, the one used last.
    let mut c = info("fc20");
    c.name = "C".into();
    let c = m.add_with_serial(&c, false, Some("SER3".into()));
    used_at(&mut m, &c, "2026-12-12T10:00:00Z");
    assert_eq!(of(&m, "silhouette-cameo-2"), Some(c));
    // The exact preset still wins over a family member used later.
    m.put_profile(&b, "silhouette-cameo-2");
    assert_eq!(of(&m, "silhouette-cameo-2"), Some(b));
}

#[test]
fn a_file_output_document_never_finds_the_usb_machine() {
    let dir = tempfile::tempdir().unwrap();
    let p = with_fc20(dir.path());
    let mut m = Machines::seeded(Some(dir.path().to_path_buf()));
    let file_output = m.list[0].id.clone();
    m.add_with_serial(&info("fc20"), false, Some("SER1".into()));
    let of = |m: &Machines, plotter: &str| m.for_plotter(&p, plotter).map(|x| x.id.clone());
    assert_eq!(of(&m, "file-output-gpgl-cameo2"), Some(file_output.clone()));
    m.remove(&file_output);
    assert_eq!(of(&m, "file-output-gpgl-cameo2"), None);
    assert_eq!(of(&m, "test-machine"), None);
    assert_eq!(of(&m, "simulator:silhouette-cameo-2"), None);
    assert_eq!(of(&m, "nope"), None);
}
