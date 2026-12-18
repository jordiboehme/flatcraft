//! The link layer and the scripted plotter.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use flatcraft_device::link::fake::{FakeEvent, FakeFinder, FakePlotter};
use flatcraft_device::link::{
    Finder, Found, Link, LinkError, UsbStrings, read_reply, same_plotter,
};

const T: Duration = Duration::from_millis(10);

/// A link that hands out its bytes in the given chunks.
struct Chunks {
    chunks: std::collections::VecDeque<Vec<u8>>,
    info: flatcraft_device::link::LinkInfo,
}

impl Chunks {
    fn new(chunks: &[&[u8]]) -> Self {
        Chunks {
            chunks: chunks.iter().map(|c| c.to_vec()).collect(),
            info: flatcraft_device::link::LinkInfo {
                vid: 1,
                pid: 2,
                serial: None,
                can_read: true,
                max_write: 64,
            },
        }
    }
}

impl Link for Chunks {
    fn write(&mut self, _: &[u8], _: Duration) -> Result<(), LinkError> {
        Ok(())
    }
    fn read(&mut self, buf: &mut [u8], _: Duration) -> Result<usize, LinkError> {
        let Some(c) = self.chunks.pop_front() else {
            return Err(LinkError::Timeout);
        };
        buf[..c.len()].copy_from_slice(&c);
        Ok(c.len())
    }
    fn info(&self) -> &flatcraft_device::link::LinkInfo {
        &self.info
    }
}

#[test]
fn read_reply_splits_at_etx_and_keeps_spaces() {
    let mut link = Chunks::new(&[b"    0\x030\x03"]);
    let mut pending = Vec::new();
    assert_eq!(read_reply(&mut link, &mut pending, T).unwrap(), "    0");
    assert_eq!(read_reply(&mut link, &mut pending, T).unwrap(), "0");
    assert!(pending.is_empty());
}

#[test]
fn a_reply_split_over_two_reads_is_joined() {
    let mut link = Chunks::new(&[b"  ", b" 1\x03"]);
    let mut pending = Vec::new();
    assert_eq!(read_reply(&mut link, &mut pending, T).unwrap(), "   1");
}

#[test]
fn read_reply_passes_a_timeout_through() {
    let mut link = Chunks::new(&[b"abc"]);
    let mut pending = Vec::new();
    assert_eq!(
        read_reply(&mut link, &mut pending, T),
        Err(LinkError::Timeout)
    );
    assert_eq!(pending, b"abc");
}

#[test]
fn fake_records_writes_and_answers_status() {
    let (mut fake, log) = FakePlotter::new(vec![FakeEvent::status("0"), FakeEvent::status("1")]);
    fake.write(b"FN0\x03", T).unwrap();
    fake.write(b"\x1b\x05", T).unwrap();
    let mut pending = Vec::new();
    assert_eq!(read_reply(&mut fake, &mut pending, T).unwrap(), "0");
    fake.write(b"\x1b\x05", T).unwrap();
    assert_eq!(read_reply(&mut fake, &mut pending, T).unwrap(), "1");
    assert_eq!(log.written(), b"FN0\x03\x1b\x05\x1b\x05");
    assert_eq!(log.writes().len(), 3);
}

#[test]
fn fake_fails_after_n_bytes_as_maybe_partial() {
    let kind = LinkError::MaybePartial("cable pulled".into());
    let (mut fake, log) = FakePlotter::new(vec![FakeEvent::FailWriteAfter {
        bytes: 5,
        kind: kind.clone(),
    }]);
    fake.write(b"abc", T).unwrap();
    assert_eq!(fake.write(b"defgh", T), Err(kind));
    assert_eq!(log.written(), b"abcde");
    assert_eq!(fake.write(b"x", T), Err(LinkError::Gone));
    assert_eq!(fake.read(&mut [0u8; 4], T), Err(LinkError::Gone));
    assert_eq!(log.written(), b"abcde");
}

#[test]
fn fake_goes_gone_after_n_bytes() {
    let (mut fake, log) = FakePlotter::new(vec![FakeEvent::GoneAfter { bytes: 2 }]);
    assert_eq!(fake.write(b"abcd", T), Err(LinkError::Gone));
    assert_eq!(log.written(), b"ab");
    assert_eq!(fake.write(b"e", T), Err(LinkError::Gone));
}

#[test]
fn no_reply_and_an_empty_script_time_out() {
    let (mut fake, _log) = FakePlotter::new(vec![FakeEvent::NoReply, FakeEvent::status("0")]);
    let mut pending = Vec::new();
    fake.write(b"\x1b\x05", T).unwrap();
    assert_eq!(
        read_reply(&mut fake, &mut pending, T),
        Err(LinkError::Timeout)
    );
    fake.write(b"\x1b\x05", T).unwrap();
    assert_eq!(read_reply(&mut fake, &mut pending, T).unwrap(), "0");
    fake.write(b"\x1b\x05", T).unwrap();
    assert_eq!(
        read_reply(&mut fake, &mut pending, T),
        Err(LinkError::Timeout)
    );
}

#[test]
fn the_write_hook_runs_before_the_write_is_recorded() {
    let seen: Arc<Mutex<Vec<usize>>> = Arc::default();
    let (fake, log) = FakePlotter::new(vec![]);
    let (seen2, log2) = (seen.clone(), log.clone());
    let mut fake = fake.with_write_hook(move |bytes| {
        seen2
            .lock()
            .unwrap()
            .push(log2.written().len() + bytes.len() * 100);
    });
    fake.write(b"ab", T).unwrap();
    fake.write(b"c", T).unwrap();
    // The hook saw 0 recorded bytes, then 2, each time with the new bytes in hand.
    assert_eq!(*seen.lock().unwrap(), vec![200, 102]);
    assert_eq!(log.written(), b"abc");
}

#[test]
fn the_finder_lists_and_opens_fakes() {
    let found = Found {
        strings: Default::default(),
        vid: 0x0b4d,
        pid: 0x1121,
        serial: Some("S1".into()),
        port: "usb:1".into(),
    };
    let finder = FakeFinder::new(vec![(found.clone(), vec![FakeEvent::status("0")])]);
    assert_eq!(finder.find(), vec![found.clone()]);
    let mut link = finder.open(&found).unwrap();
    assert_eq!(link.info().vid, 0x0b4d);
    link.write(b"hi", T).unwrap();
    assert_eq!(finder.log("usb:1").unwrap().written(), b"hi");
    let other = Found {
        port: "usb:9".into(),
        ..found
    };
    assert!(matches!(
        finder.open(&other),
        Err(LinkError::NothingSent(_))
    ));
}

#[test]
fn the_finder_can_unplug_refuse_the_open_be_send_only_limit_writes_and_hook_them() {
    let found = Found {
        strings: Default::default(),
        vid: 0x0b4d,
        pid: 0x1121,
        serial: None,
        port: "usb:2".into(),
    };
    let finder = FakeFinder::new(vec![(found.clone(), vec![FakeEvent::status("0")])]);
    finder.unplug("usb:2");
    assert!(finder.find().is_empty());
    assert!(matches!(
        finder.open(&found),
        Err(LinkError::NothingSent(_))
    ));
    finder.plug_in("usb:2");
    assert_eq!(finder.find(), vec![found.clone()]);

    finder.fail_open("usb:2", Some(LinkError::Busy("held".into())));
    assert!(matches!(finder.open(&found), Err(LinkError::Busy(_))));
    finder.fail_open("usb:2", None);

    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = Arc::clone(&seen);
    finder.on_write("usb:2", move |b| s.lock().unwrap().push(b.to_vec()));
    finder.send_only("usb:2");
    finder.max_write("usb:2", 64);
    let mut link = finder.open(&found).unwrap();
    assert!(!link.info().can_read);
    assert_eq!(link.info().max_write, 64);
    link.write(b"hi", T).unwrap();
    assert_eq!(*seen.lock().unwrap(), vec![b"hi".to_vec()]);
    assert_eq!(finder.opens(), ["usb:2", "usb:2", "usb:2"]);
}

#[test]
fn a_read_of_zero_bytes_is_a_timeout() {
    let mut link = Chunks::new(&[b"", b"", b"0\x03"]);
    let mut pending = Vec::new();
    assert_eq!(
        read_reply(&mut link, &mut pending, T),
        Err(LinkError::Timeout)
    );
}

#[test]
fn a_write_longer_than_max_write_sends_nothing() {
    let (fake, log) = FakePlotter::new(vec![FakeEvent::status("0")]);
    let mut fake = fake.with_max_write(4);
    assert_eq!(fake.info().max_write, 4);
    assert!(matches!(
        fake.write(b"abcde", T),
        Err(LinkError::NothingSent(_))
    ));
    assert!(log.writes().is_empty());
    // The link stays usable: the refused write never reached the plotter.
    fake.write(b"abcd", T).unwrap();
    assert_eq!(log.written(), b"abcd");
}

#[test]
fn a_send_only_fake_cannot_read() {
    let (fake, _log) = FakePlotter::new(vec![FakeEvent::status("0")]);
    let mut fake = fake.with_can_read(false);
    assert!(!fake.info().can_read);
    fake.write(b"\x1b\x05", T).unwrap();
    assert!(matches!(
        fake.read(&mut [0u8; 4], T),
        Err(LinkError::NothingSent(_))
    ));
}

#[test]
fn link_error_texts_have_no_trailing_space_without_a_detail() {
    for e in [
        LinkError::NothingSent(String::new()),
        LinkError::MaybePartial(String::new()),
        LinkError::Denied(String::new()),
        LinkError::Busy(String::new()),
    ] {
        let text = e.to_string();
        assert!(!text.ends_with(' '), "{text:?}");
        assert!(text.ends_with('.'), "{text:?}");
    }
    assert_eq!(
        LinkError::NothingSent("No such device.".into()).to_string(),
        "The plotter could not be reached and nothing was sent. No such device."
    );
    assert_eq!(
        LinkError::Denied("Add the udev rule.".into()).to_string(),
        "The system does not allow access to the plotter. Add the udev rule."
    );
    assert_eq!(
        LinkError::MaybePartial("Cable pulled.".into()).to_string(),
        "The connection to the plotter failed while sending. Part of the data may have arrived. Cable pulled."
    );
}

#[test]
fn the_busy_text_names_the_other_program() {
    assert_eq!(
        LinkError::Busy(String::new()).to_string(),
        "Another program is using the plotter. Close the plotter's own app (like Silhouette Studio) or the other FlatCraft window and try again."
    );
    assert_eq!(
        LinkError::Busy("claimed by usblp".into()).to_string(),
        "Another program is using the plotter. Close the plotter's own app (like Silhouette Studio) or the other FlatCraft window and try again. (claimed by usblp)"
    );
}

#[test]
fn of_two_failure_events_the_first_wins() {
    let (mut fake, log) = FakePlotter::new(vec![
        FakeEvent::FailWriteAfter {
            bytes: 5,
            kind: LinkError::MaybePartial("first".into()),
        },
        FakeEvent::GoneAfter { bytes: 2 },
    ]);
    fake.write(b"abcd", T).unwrap();
    assert_eq!(
        fake.write(b"efg", T),
        Err(LinkError::MaybePartial("first".into()))
    );
    assert_eq!(log.written(), b"abcde");
    // The second failure never fires; it is reported as unused.
    assert_eq!(
        fake.unused_events(),
        vec![FakeEvent::GoneAfter { bytes: 2 }]
    );
}

#[test]
fn a_write_that_ends_exactly_on_the_limit_succeeds() {
    let kind = LinkError::Timeout;
    let (mut fake, log) = FakePlotter::new(vec![FakeEvent::FailWriteAfter {
        bytes: 4,
        kind: kind.clone(),
    }]);
    fake.write(b"abcd", T).unwrap();
    assert_eq!(fake.write(b"e", T), Err(kind));
    assert_eq!(log.written(), b"abcd");
    assert_eq!(log.writes().len(), 1);
    assert!(fake.unused_events().is_empty());
}

#[test]
fn a_status_question_split_over_two_writes_is_answered() {
    let (mut fake, log) = FakePlotter::new(vec![FakeEvent::status("0")]);
    fake.write(b"L0\x03\x1b", T).unwrap();
    fake.write(b"\x05", T).unwrap();
    let mut pending = Vec::new();
    assert_eq!(read_reply(&mut fake, &mut pending, T).unwrap(), "0");
    assert_eq!(log.written(), b"L0\x03\x1b\x05");
    assert!(fake.unused_events().is_empty());
}

#[test]
fn unused_events_lists_what_the_script_still_holds() {
    let (mut fake, _log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::NoReply,
        FakeEvent::GoneAfter { bytes: 100 },
    ]);
    fake.write(b"\x1b\x05", T).unwrap();
    assert_eq!(
        fake.unused_events(),
        vec![FakeEvent::NoReply, FakeEvent::GoneAfter { bytes: 100 }]
    );
}

#[test]
fn unplug_pulls_the_cable_between_jobs() {
    let (mut fake, log) = FakePlotter::new(vec![FakeEvent::status("0")]);
    fake.write(b"H\x03", T).unwrap();
    log.unplug();
    assert_eq!(fake.write(b"\x1b\x05", T), Err(LinkError::Gone));
    assert_eq!(fake.read(&mut [0u8; 4], T), Err(LinkError::Gone));
    assert_eq!(log.written(), b"H\x03");
}

#[test]
fn unused_events_reports_a_failure_as_it_was_configured() {
    let gone_as_fail = FakeEvent::FailWriteAfter {
        bytes: 9,
        kind: LinkError::Gone,
    };
    let (fake, _log) = FakePlotter::new(vec![gone_as_fail.clone()]);
    assert_eq!(fake.unused_events(), vec![gone_as_fail]);
    // A failure that fired is not listed.
    let (mut fake, _log) = FakePlotter::new(vec![FakeEvent::FailWriteAfter {
        bytes: 1,
        kind: LinkError::Gone,
    }]);
    assert_eq!(fake.write(b"ab", T), Err(LinkError::Gone));
    assert!(fake.unused_events().is_empty());
}

#[test]
fn a_late_answer_comes_after_the_read_that_timed_out() {
    let (mut fake, _log) = FakePlotter::new(vec![FakeEvent::LateStatus("0".into())]);
    let mut pending = Vec::new();
    fake.write(b"\x1b\x05", T).unwrap();
    assert_eq!(
        read_reply(&mut fake, &mut pending, T),
        Err(LinkError::Timeout)
    );
    assert_eq!(read_reply(&mut fake, &mut pending, T).unwrap(), "0");
    assert!(fake.unused_events().is_empty());
}

#[test]
fn a_flooding_fake_keeps_sending_after_n_questions() {
    let (mut fake, _log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::FloodAfter { questions: 1 },
    ]);
    let mut buf = [0u8; 8];
    assert_eq!(fake.read(&mut buf, T), Err(LinkError::Timeout));
    assert_eq!(
        fake.unused_events(),
        [
            FakeEvent::status("0"),
            FakeEvent::FloodAfter { questions: 1 }
        ],
        "the flood has not started"
    );
    fake.write(b"\x1b\x05", T).unwrap();
    let mut pending = Vec::new();
    assert_eq!(read_reply(&mut fake, &mut pending, T).unwrap(), "0");
    for _ in 0..100 {
        assert!(fake.read(&mut buf, T).unwrap() > 0);
    }
    assert!(fake.unused_events().is_empty());
}

#[test]
fn a_write_that_sends_nothing_keeps_no_byte() {
    // NothingSent, Busy and Denied say that no byte left: the fake keeps
    // none of that write, whatever the limit.
    for kind in [
        LinkError::NothingSent(String::new()),
        LinkError::Busy(String::new()),
        LinkError::Denied(String::new()),
    ] {
        let (mut fake, log) = FakePlotter::new(vec![FakeEvent::FailWriteAfter {
            bytes: 5,
            kind: kind.clone(),
        }]);
        fake.write(b"abc", T).unwrap();
        assert_eq!(fake.write(b"defgh", T), Err(kind.clone()));
        assert_eq!(log.writes(), vec![b"abc".to_vec()], "{kind:?}");
    }
}

#[test]
fn a_link_error_gives_its_detail() {
    assert_eq!(LinkError::MaybePartial("pipe".into()).detail(), "pipe");
    assert_eq!(LinkError::Busy("pid 7".into()).detail(), "pid 7");
    assert_eq!(LinkError::Gone.detail(), "");
    assert_eq!(LinkError::Timeout.detail(), "");
}

#[test]
fn a_read_failure_fires_once_after_n_questions() {
    let kind = LinkError::NothingSent("pipe error".into());
    let (mut fake, _log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::FailReadAfter {
            questions: 1,
            kind: kind.clone(),
        },
        FakeEvent::FailReadAfter {
            questions: 0,
            kind: LinkError::Gone,
        },
    ]);
    let mut buf = [0u8; 8];
    // Before the first question a read finds nothing, as usual.
    assert_eq!(fake.read(&mut buf, T), Err(LinkError::Timeout));
    fake.write(b"\x1b\x05", T).unwrap();
    // The answer waiting is read first.
    let mut pending = Vec::new();
    assert_eq!(read_reply(&mut fake, &mut pending, T).unwrap(), "0");
    // The next read that finds nothing fails, once.
    assert_eq!(fake.read(&mut buf, T), Err(kind));
    assert_eq!(fake.read(&mut buf, T), Err(LinkError::Timeout));
    // Only the first read failure counts.
    assert_eq!(
        fake.unused_events(),
        [FakeEvent::FailReadAfter {
            questions: 0,
            kind: LinkError::Gone,
        }]
    );
}

fn with_strings() -> Found {
    Found {
        vid: 0x0b4d,
        pid: 0x112b,
        serial: Some("S1".into()),
        port: "p1".into(),
        strings: UsbStrings {
            manufacturer: Some("Graphtec".into()),
            product: Some("CAMEO".into()),
        },
    }
}

#[test]
fn same_plotter_ignores_the_usb_strings() {
    let a = with_strings();
    let b = Found {
        strings: UsbStrings {
            manufacturer: None,
            product: Some("other".into()),
        },
        ..a.clone()
    };
    assert!(same_plotter(&a, &b) && same_plotter(&b, &a));
}

#[test]
fn the_fake_finder_lists_the_strings_and_can_fail_a_listing() {
    let found = with_strings();
    let finder = FakeFinder::new(vec![(found.clone(), vec![])]);
    assert_eq!(finder.find()[0].strings, found.strings);
    finder.fail_listing(Some(LinkError::Denied("no".into())));
    assert!(matches!(finder.try_find(), Err(LinkError::Denied(_))));
    assert!(finder.find().is_empty());
    finder.fail_listing(None);
    assert_eq!(finder.try_find().unwrap(), vec![found]);
}

#[test]
fn clean_string_trims_and_drops_blanks() {
    use flatcraft_device::link::clean_string;
    assert_eq!(clean_string(Some("  CAMEO ")), Some("CAMEO".to_string()));
    assert_eq!(clean_string(Some("   ")), None);
    assert_eq!(clean_string(None), None);
    // The strings go into a menu label: a control character becomes a
    // space.
    assert_eq!(
        clean_string(Some("STM32\nUSB\u{0}DEVICE\t")),
        Some("STM32 USB DEVICE".to_string())
    );
    assert_eq!(clean_string(Some("\u{1b}\u{7}\n")), None);
}
