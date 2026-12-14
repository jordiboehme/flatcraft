//! A USB machine knows its plotter (by serial) and whether it needs a reset;
//! the device watch tracks which plotters are connected.

use std::sync::{Arc, Mutex};

use flatcraft_device::link::{Finder, Found, Link, LinkError};
use flatcraft_device::{PlotterProfile, ProfileStore};
use flatcraft_engine::devices::{DeviceWatch, PlotterPick};
use flatcraft_engine::machines::{Machine, MachineId, Machines, Remembered};

/// A finder whose list the test changes between polls.
#[derive(Clone, Default)]
struct ListFinder(Arc<Mutex<Vec<Found>>>);

impl ListFinder {
    fn set(&self, list: Vec<Found>) {
        *self.0.lock().unwrap() = list;
    }
}

impl Finder for ListFinder {
    fn find(&self) -> Vec<Found> {
        self.0.lock().unwrap().clone()
    }
    fn open(&self, _: &Found) -> Result<Box<dyn Link>, LinkError> {
        Err(LinkError::Gone)
    }
}

fn found(pid: u16, serial: Option<&str>, port: &str) -> Found {
    Found {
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
        blade: None,
        new_blade_at: None,
        serial: serial.map(Into::into),
        needs_reset: false,
    }
}

fn watch(list: &[Found]) -> (DeviceWatch, ListFinder) {
    let f = ListFinder::default();
    f.set(list.to_vec());
    let mut w = DeviceWatch::new(Box::new(f.clone()));
    w.poll();
    (w, f)
}

const CAMEO2: u16 = 0x112b;

#[test]
fn a_0_1_0_machines_file_loads() {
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
last_used = "2026-12-10T10:00:00Z"
"#,
    )
    .unwrap();
    let m = Machines::read(dir.path()).unwrap();
    assert_eq!(m.list.len(), 1);
    assert_eq!(m.list[0].serial, None);
    assert!(!m.list[0].needs_reset);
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
    ms.mark_needs_reset(&id);
    ms.save(dir.path()).unwrap();
    let back = Machines::read(dir.path()).unwrap();
    assert_eq!(back.list[0].serial.as_deref(), Some("ABC123"));
    assert!(back.list[0].needs_reset);

    let mut back = back;
    back.clear_reset(&id);
    back.save(dir.path()).unwrap();
    let text = std::fs::read_to_string(dir.path().join("machines.toml")).unwrap();
    assert!(
        text.contains("ABC123") && !text.contains("needs_reset"),
        "{text}"
    );
}

#[test]
fn add_with_serial_stores_the_serial() {
    let mut ms = Machines::default();
    let info = flatcraft_device::PresetInfo {
        id: "silhouette-cameo-2".into(),
        name: "Cameo 2".into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let id = ms.add_with_serial(&info, false, Some("S1".into()));
    assert_eq!(ms.get(&id).unwrap().serial.as_deref(), Some("S1"));
    let id2 = ms.add(&info, false);
    assert_eq!(ms.get(&id2).unwrap().serial, None);
}

#[test]
fn one_plotter_of_the_preset_is_picked() {
    let other = Found {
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
    assert_eq!(w.plotter_for(&machine(None), &p), Ok(alias));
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
