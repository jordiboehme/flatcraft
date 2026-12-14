//! A scripted plotter for tests. It records every write and answers
//! status questions (`ESC 0x05`) from a script. It never sleeps.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Finder, Found, Link, LinkError, LinkInfo};

const ESC: u8 = 0x1b;
const ENQ: u8 = 0x05;
const ETX: u8 = 0x03;

/// One scripted event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeEvent {
    /// The answer to the next status question (the fake adds the ETX).
    Status(String),
    /// The write that crosses `bytes` total bytes fails with `kind`. The
    /// bytes up to the limit are recorded; every later call fails with `Gone`.
    FailWriteAfter { bytes: usize, kind: LinkError },
    /// Like `FailWriteAfter` with `Gone`.
    GoneAfter { bytes: usize },
    /// The next status question gets no answer (a `Timeout`).
    NoReply,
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
}

type Hook = Box<dyn FnMut(&[u8]) + Send>;

pub struct FakePlotter {
    log: FakeLog,
    info: LinkInfo,
    /// Status answers and no-replies, in order.
    answers: VecDeque<Option<String>>,
    failure: Option<(usize, LinkError)>,
    out: VecDeque<u8>,
    hook: Option<Hook>,
}

impl FakePlotter {
    /// A fake with the script, and a handle to its log.
    pub fn new(script: Vec<FakeEvent>) -> (FakePlotter, FakeLog) {
        let mut answers = VecDeque::new();
        let mut failure = None;
        for ev in script {
            match ev {
                FakeEvent::Status(s) => answers.push_back(Some(s)),
                FakeEvent::NoReply => answers.push_back(None),
                FakeEvent::FailWriteAfter { bytes, kind } => {
                    failure.get_or_insert((bytes, kind));
                }
                FakeEvent::GoneAfter { bytes } => {
                    failure.get_or_insert((bytes, LinkError::Gone));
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
            failure,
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
        if let Some((limit, kind)) = &self.failure
            && st.total + bytes.len() > *limit
        {
            take = limit.saturating_sub(st.total);
            failed = Some(kind.clone());
        }
        let kept = &bytes[..take];
        if !kept.is_empty() {
            st.writes.push(kept.to_vec());
            st.total += kept.len();
        }
        for pair in kept.windows(2) {
            if pair == [ESC, ENQ]
                && let Some(Some(text)) = self.answers.pop_front()
            {
                self.out.extend(text.bytes());
                self.out.push_back(ETX);
            }
        }
        if let Some(kind) = failed {
            st.gone = true;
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
        if self.out.is_empty() {
            return Err(LinkError::Timeout);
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

/// Lists given plotters and opens a scripted fake for each.
pub struct FakeFinder {
    plotters: Vec<(Found, Vec<FakeEvent>)>,
    opened: Mutex<Vec<(String, FakeLog)>>,
}

impl FakeFinder {
    pub fn new(plotters: Vec<(Found, Vec<FakeEvent>)>) -> Self {
        FakeFinder {
            plotters,
            opened: Mutex::new(Vec::new()),
        }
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
}

impl Finder for FakeFinder {
    fn find(&self) -> Vec<Found> {
        self.plotters.iter().map(|(f, _)| f.clone()).collect()
    }

    fn open(&self, found: &Found) -> Result<Box<dyn Link>, LinkError> {
        let Some((_, script)) = self.plotters.iter().find(|(f, _)| f.port == found.port) else {
            return Err(LinkError::NothingSent(
                "That plotter is not connected.".into(),
            ));
        };
        let (fake, log) = FakePlotter::new(script.clone());
        let fake = fake.with_info(LinkInfo {
            vid: found.vid,
            pid: found.pid,
            serial: found.serial.clone(),
            can_read: true,
            max_write: 4096,
        });
        self.opened.lock().unwrap().push((found.port.clone(), log));
        Ok(Box::new(fake))
    }
}
