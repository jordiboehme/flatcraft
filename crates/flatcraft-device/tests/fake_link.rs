//! The link layer and the scripted plotter.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use flatcraft_device::link::fake::{FakeEvent, FakeFinder, FakePlotter};
use flatcraft_device::link::{Finder, Found, Link, LinkError, read_reply};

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
