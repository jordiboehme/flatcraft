//! A scripted plotter for tests. It records every write and answers
//! status questions (`ESC 0x05`) from a script. It never sleeps.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Finder, Found, Link, LinkError, LinkInfo};

const ESC: u8 = 0x1b;
const ENQ: u8 = 0x05;
const ETX: u8 = 0x03;

/// One scripted event. Status answers, no-replies and late answers form one queue, used in
/// order. Of several failure events (`FailWriteAfter`, `GoneAfter`) only the
/// first in the script counts, and of several `FloodAfter` and several
/// `FailReadAfter` too; the others never fire and stay in
/// [`FakePlotter::unused_events`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeEvent {
    /// The answer to the next status question (the fake adds the ETX).
    Status(String),
    /// The write that crosses `bytes` total bytes fails with `kind`. The
    /// bytes up to the limit are recorded, none when `kind` is `NothingSent`,
    /// `Busy` or `Denied` (no byte left); every later call fails with `Gone`.
    FailWriteAfter { bytes: usize, kind: LinkError },
    /// Like `FailWriteAfter` with `Gone`.
    GoneAfter { bytes: usize },
    /// The next status question gets no answer (a `Timeout`).
    NoReply,
    /// The next status question gets its answer too late: the read for it
    /// ends with `Timeout`, and the text (with ETX) arrives right after, so
    /// the next read finds it.
    LateStatus(String),
    /// Once this many status questions were written, the plotter keeps
    /// sending: every read that finds no answer waiting returns `1` ETX,
    /// without end. `0` floods from the start.
    FloodAfter { questions: usize },
    /// Once this many status questions were written, the next read that
    /// finds no answer waiting fails with `kind`, once. Later reads work
    /// as before. `0` fails the first such read.
    FailReadAfter { questions: usize, kind: LinkError },
}

impl FakeEvent {
    pub fn status(text: &str) -> Self {
        FakeEvent::Status(text.to_string())
    }
}

#[derive(Default)]
struct State {
    writes: Vec<Vec<u8>>,
    total: usize,
    gone: bool,
    /// The last recorded byte, so an `ESC 0x05` split over two writes is seen.
    last: Option<u8>,
}

/// A shared view of what a fake recorded; it stays usable after the fake
/// is boxed and handed away.
#[derive(Clone, Default)]
pub struct FakeLog(Arc<Mutex<State>>);

impl FakeLog {
    /// Every recorded write, one entry per call.
    pub fn writes(&self) -> Vec<Vec<u8>> {
        self.0.lock().unwrap().writes.clone()
    }

    /// All recorded bytes joined.
    pub fn written(&self) -> Vec<u8> {
        self.0.lock().unwrap().writes.concat()
    }

    /// Pulls the cable: every later write and read fails with `Gone`.
    pub fn unplug(&self) {
        self.0.lock().unwrap().gone = true;
    }
}

type Hook = Box<dyn FnMut(&[u8]) + Send>;

pub struct FakePlotter {
    log: FakeLog,
    info: LinkInfo,
    /// Status answers, no-replies and late answers, in order.
    answers: VecDeque<FakeEvent>,
    /// A late answer that arrives after the next read that finds nothing.
    late: Option<String>,
    /// The `FloodAfter` count, while its flood has not started yet.
    flood_after: Option<usize>,
    /// Whether the flood has started.
    flooding: bool,
    /// The `FailReadAfter` count and error, until it fires.
    read_failure: Option<(usize, LinkError)>,
    /// Status questions seen so far.
    questions: usize,
    /// The failure that counts (the first in the script), until it fires,
    /// with the event as it was scripted.
    failure: Option<(usize, LinkError, FakeEvent)>,
    /// Later failure events: they never fire.
    ignored: Vec<FakeEvent>,
    out: VecDeque<u8>,
    hook: Option<Hook>,
}

impl FakePlotter {
    /// A fake with the script, and a handle to its log.
    pub fn new(script: Vec<FakeEvent>) -> (FakePlotter, FakeLog) {
        let mut answers = VecDeque::new();
        let mut failure = None;
        let mut ignored = Vec::new();
        let mut flood_after = None;
        let mut read_failure = None;
        for ev in script {
            match ev {
                FakeEvent::Status(_) | FakeEvent::NoReply | FakeEvent::LateStatus(_) => {
                    answers.push_back(ev);
                }
                FakeEvent::FloodAfter { .. } if flood_after.is_some() => ignored.push(ev),
                FakeEvent::FloodAfter { questions } => flood_after = Some(questions),
                FakeEvent::FailReadAfter { .. } if read_failure.is_some() => ignored.push(ev),
                FakeEvent::FailReadAfter { questions, kind } => {
                    read_failure = Some((questions, kind));
                }
                FakeEvent::FailWriteAfter { .. } | FakeEvent::GoneAfter { .. }
                    if failure.is_some() =>
                {
                    ignored.push(ev);
                }
                FakeEvent::FailWriteAfter { bytes, ref kind } => {
                    failure = Some((bytes, kind.clone(), ev.clone()));
                }
                FakeEvent::GoneAfter { bytes } => {
                    failure = Some((bytes, LinkError::Gone, ev.clone()));
                }
            }
        }
        let log = FakeLog::default();
        let fake = FakePlotter {
            log: log.clone(),
            info: LinkInfo {
                vid: 0x0b4d,
                pid: 0x1121,
                serial: None,
                can_read: true,
                max_write: 4096,
            },
            answers,
            late: None,
            flood_after,
            flooding: false,
            read_failure,
            questions: 0,
            failure,
            ignored,
            out: VecDeque::new(),
            hook: None,
        };
        (fake, log)
    }

    /// Calls `hook` with the bytes of each write, before the write is recorded.
    pub fn with_write_hook(mut self, hook: impl FnMut(&[u8]) + Send + 'static) -> Self {
        self.hook = Some(Box::new(hook));
        self
    }

    /// The script entries that were never used, as they were scripted: status
    /// answers, no-replies and late answers nobody asked for, a failure that
    /// never fired, a flood that never started, a read failure that never
    /// fired, and the failure, flood and read failure events after the
    /// first. A failure that fired is not listed.
    pub fn unused_events(&self) -> Vec<FakeEvent> {
        let mut left: Vec<FakeEvent> = self.answers.iter().cloned().collect();
        if let Some((_, _, event)) = &self.failure {
            left.push(event.clone());
        }
        if let (Some(questions), false) = (self.flood_after, self.flooding) {
            left.push(FakeEvent::FloodAfter { questions });
        }
        if let Some((questions, kind)) = &self.read_failure {
            left.push(FakeEvent::FailReadAfter {
                questions: *questions,
                kind: kind.clone(),
            });
        }
        left.extend(self.ignored.iter().cloned());
        left
    }

    pub fn with_info(mut self, info: LinkInfo) -> Self {
        self.info = info;
        self
    }

    /// The most bytes one write may carry; a longer write fails with
    /// `NothingSent` and is not recorded.
    pub fn with_max_write(mut self, max_write: usize) -> Self {
        self.info.max_write = max_write;
        self
    }

    /// Whether replies can be read; when not, every read fails with `NothingSent`.
    pub fn with_can_read(mut self, can_read: bool) -> Self {
        self.info.can_read = can_read;
        self
    }
}

impl Link for FakePlotter {
    fn write(&mut self, bytes: &[u8], _timeout: Duration) -> Result<(), LinkError> {
        if self.log.0.lock().unwrap().gone {
            return Err(LinkError::Gone);
        }
        if bytes.len() > self.info.max_write {
            return Err(LinkError::NothingSent(format!(
                "A write of {} bytes is longer than the {} bytes this link takes.",
                bytes.len(),
                self.info.max_write
            )));
        }
        if let Some(hook) = self.hook.as_mut() {
            hook(bytes);
        }
        let mut st = self.log.0.lock().unwrap();
        let mut take = bytes.len();
        let mut failed = None;
        if let Some((limit, kind, _)) = &self.failure
            && st.total + bytes.len() > *limit
        {
            // NothingSent, Busy and Denied say that no byte of the write left.
            take = match kind {
                LinkError::NothingSent(_) | LinkError::Busy(_) | LinkError::Denied(_) => 0,
                _ => limit.saturating_sub(st.total),
            };
            failed = Some(kind.clone());
        }
        let kept = &bytes[..take];
        // The previous write's last byte joins this one, so a status question
        // split over two writes is seen too.
        let seen: Vec<u8> = st
            .last
            .iter()
            .copied()
            .chain(kept.iter().copied())
            .collect();
        if !kept.is_empty() {
            st.writes.push(kept.to_vec());
            st.total += kept.len();
            st.last = kept.last().copied();
        }
        for pair in seen.windows(2) {
            if pair == [ESC, ENQ] {
                self.questions += 1;
            }
            if pair == [ESC, ENQ]
                && let Some(answer) = self.answers.pop_front()
            {
                match answer {
                    FakeEvent::Status(text) => {
                        self.out.extend(text.bytes());
                        self.out.push_back(ETX);
                    }
                    FakeEvent::LateStatus(text) => self.late = Some(text),
                    _ => {}
                }
            }
        }
        if let Some(kind) = failed {
            st.gone = true;
            self.failure = None;
            return Err(kind);
        }
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8], _timeout: Duration) -> Result<usize, LinkError> {
        if self.log.0.lock().unwrap().gone {
            return Err(LinkError::Gone);
        }
        if !self.info.can_read {
            return Err(LinkError::NothingSent(
                "This link cannot read replies.".into(),
            ));
        }
        if self.out.is_empty()
            && self.late.is_none()
            && self
                .read_failure
                .as_ref()
                .is_some_and(|(n, _)| self.questions >= *n)
        {
            let (_, kind) = self.read_failure.take().unwrap();
            return Err(kind);
        }
        if self.out.is_empty() {
            if let Some(text) = self.late.take() {
                self.out.extend(text.bytes());
                self.out.push_back(ETX);
            }
            if self.flood_after.is_some_and(|n| self.questions >= n) {
                self.flooding = true;
                self.out.extend([b'1', ETX]);
            } else {
                return Err(LinkError::Timeout);
            }
        }
        let n = buf.len().min(self.out.len());
        for slot in buf.iter_mut().take(n) {
            *slot = self.out.pop_front().unwrap();
        }
        Ok(n)
    }

    fn info(&self) -> &LinkInfo {
        &self.info
    }
}

/// A write hook a [`FakeFinder`] hands to every fake it opens for a port.
pub type SharedHook = Arc<dyn Fn(&[u8]) + Send + Sync>;

/// How a [`FakeFinder`] treats one port, besides its script.
#[derive(Default)]
struct PortSetup {
    /// `open` fails with this error.
    open_error: Option<LinkError>,
    /// The fakes opened cannot read replies (a send-only link).
    send_only: bool,
    /// Handed to every fake opened for the port.
    hook: Option<SharedHook>,
    /// The most bytes one write may carry, else 4096.
    max_write: Option<usize>,
}

/// Lists given plotters and opens a scripted fake for each. A plotter can be
/// unplugged and plugged in again ([`FakeFinder::unplug`]), and a port can
/// be set to refuse the open, to be send-only or to call a hook on each
/// write.
pub struct FakeFinder {
    plotters: Vec<(Found, Vec<FakeEvent>)>,
    opened: Mutex<Vec<(String, FakeLog)>>,
    /// Ports that are not listed now (unplugged or switched off).
    away: Mutex<std::collections::HashSet<String>>,
    setup: Mutex<std::collections::HashMap<String, PortSetup>>,
    /// Every `open` call, by port, in order, also the ones that failed.
    opens: Mutex<Vec<String>>,
    /// How many times the plotters were listed.
    listings: std::sync::atomic::AtomicUsize,
    /// What [`Finder::open_writes`] says.
    open_writes: std::sync::atomic::AtomicBool,
    /// What [`Finder::may_be_send_only`] says.
    may_be_send_only: std::sync::atomic::AtomicBool,
    /// Called at the start of every `open`, with the port.
    open_hook: Mutex<Option<OpenHook>>,
    /// While set, `try_find` fails with it and `find` lists nothing.
    listing_error: Mutex<Option<LinkError>>,
}

/// A hook a [`FakeFinder`] calls at the start of every `open`.
pub type OpenHook = Arc<dyn Fn(&str) + Send + Sync>;

impl FakeFinder {
    pub fn new(plotters: Vec<(Found, Vec<FakeEvent>)>) -> Self {
        FakeFinder {
            plotters,
            opened: Mutex::new(Vec::new()),
            away: Mutex::default(),
            setup: Mutex::default(),
            opens: Mutex::default(),
            listings: std::sync::atomic::AtomicUsize::new(0),
            open_writes: std::sync::atomic::AtomicBool::new(false),
            may_be_send_only: std::sync::atomic::AtomicBool::new(false),
            open_hook: Mutex::default(),
            listing_error: Mutex::default(),
        }
    }

    /// While `error` is set, `try_find` returns it and `find` returns an
    /// empty list. `None` makes the listing work again.
    pub fn fail_listing(&self, error: Option<LinkError>) {
        *self.listing_error.lock().unwrap() = error;
    }

    /// From now on [`Finder::open_writes`] says `on`: the finder acts like
    /// one whose open sends a probe (Windows).
    pub fn set_open_writes(&self, on: bool) {
        self.open_writes
            .store(on, std::sync::atomic::Ordering::SeqCst);
    }

    /// From now on [`Finder::may_be_send_only`] says `on`.
    pub fn set_may_be_send_only(&self, on: bool) {
        self.may_be_send_only
            .store(on, std::sync::atomic::Ordering::SeqCst);
    }

    /// Every later `open` calls `hook` with the port first, also an open
    /// that fails.
    pub fn on_open(&self, hook: impl Fn(&str) + Send + Sync + 'static) {
        *self.open_hook.lock().unwrap() = Some(Arc::new(hook));
    }

    /// How many times the plotters were listed (`find`, so also `try_find`).
    pub fn listings(&self) -> usize {
        self.listings.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The log of the most recent fake opened for `port`.
    pub fn log(&self, port: &str) -> Option<FakeLog> {
        let opened = self.opened.lock().unwrap();
        opened
            .iter()
            .rev()
            .find(|(p, _)| p == port)
            .map(|(_, l)| l.clone())
    }

    /// The ports `open` was called for, in order, also the opens that failed.
    pub fn opens(&self) -> Vec<String> {
        self.opens.lock().unwrap().clone()
    }

    /// The plotter on `port` is not listed from now on, and cannot be opened.
    pub fn unplug(&self, port: &str) {
        self.away.lock().unwrap().insert(port.to_string());
    }

    /// The plotter on `port` is listed again.
    pub fn plug_in(&self, port: &str) {
        self.away.lock().unwrap().remove(port);
    }

    /// Every later `open` of `port` fails with `error`; `None` lets it open again.
    pub fn fail_open(&self, port: &str, error: Option<LinkError>) {
        self.port(port, |p| p.open_error = error);
    }

    /// The fakes opened for `port` from now on cannot read replies.
    pub fn send_only(&self, port: &str) {
        self.port(port, |p| p.send_only = true);
    }

    /// Every fake opened for `port` from now on calls `hook` with the bytes
    /// of each write, before the write is recorded.
    pub fn on_write(&self, port: &str, hook: impl Fn(&[u8]) + Send + Sync + 'static) {
        let hook: SharedHook = Arc::new(hook);
        self.port(port, |p| p.hook = Some(hook));
    }

    /// The fakes opened for `port` from now on take at most `max_write`
    /// bytes in one write.
    pub fn max_write(&self, port: &str, max_write: usize) {
        self.port(port, |p| p.max_write = Some(max_write));
    }

    fn port(&self, port: &str, change: impl FnOnce(&mut PortSetup)) {
        change(
            self.setup
                .lock()
                .unwrap()
                .entry(port.to_string())
                .or_default(),
        );
    }
}

impl Finder for FakeFinder {
    fn find(&self) -> Vec<Found> {
        self.listings
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.listing_error.lock().unwrap().is_some() {
            return Vec::new();
        }
        let away = self.away.lock().unwrap();
        self.plotters
            .iter()
            .filter(|(f, _)| !away.contains(&f.port))
            .map(|(f, _)| f.clone())
            .collect()
    }

    fn try_find(&self) -> Result<Vec<Found>, LinkError> {
        let error = self.listing_error.lock().unwrap().clone();
        match error {
            Some(e) => {
                self.listings
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Err(e)
            }
            None => Ok(self.find()),
        }
    }

    fn open_writes(&self, _: &Found) -> bool {
        self.open_writes.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn may_be_send_only(&self) -> bool {
        self.may_be_send_only
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    fn open(&self, found: &Found) -> Result<Box<dyn Link>, LinkError> {
        let hook = self.open_hook.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook(&found.port);
        }
        self.opens.lock().unwrap().push(found.port.clone());
        let not_connected = || LinkError::NothingSent("That plotter is not connected.".into());
        if self.away.lock().unwrap().contains(&found.port) {
            return Err(not_connected());
        }
        let Some((_, script)) = self.plotters.iter().find(|(f, _)| f.port == found.port) else {
            return Err(not_connected());
        };
        let (open_error, send_only, hook, max_write) = {
            let setup = self.setup.lock().unwrap();
            let p = setup.get(&found.port);
            (
                p.and_then(|p| p.open_error.clone()),
                p.is_some_and(|p| p.send_only),
                p.and_then(|p| p.hook.clone()),
                p.and_then(|p| p.max_write).unwrap_or(4096),
            )
        };
        if let Some(e) = open_error {
            return Err(e);
        }
        let (fake, log) = FakePlotter::new(script.clone());
        let mut fake = fake.with_info(LinkInfo {
            vid: found.vid,
            pid: found.pid,
            serial: found.serial.clone(),
            can_read: !send_only,
            max_write,
        });
        if let Some(hook) = hook {
            fake = fake.with_write_hook(move |bytes| hook(bytes));
        }
        self.opened.lock().unwrap().push((found.port.clone(), log));
        Ok(Box::new(fake))
    }
}
