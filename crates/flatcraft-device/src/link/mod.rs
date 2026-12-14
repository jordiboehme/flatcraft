//! The bottom layer of USB cutting: a `Link` moves bytes and nothing else,
//! a `Finder` lists the plotters that are connected.

use std::fmt;
use std::time::Duration;

pub mod fake;
#[cfg(not(windows))]
pub mod nusb_link;

/// The USB vendor ids of Silhouette plotters: Graphtec America (older
/// models) and Silhouette America (newer models).
pub const SILHOUETTE_VENDORS: [u16; 2] = [0x0b4d, 0x3844];

/// The end-of-text byte that closes every reply.
const ETX: u8 = 0x03;

/// Why a link call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// The call failed and no byte of it reached the plotter.
    NothingSent(String),
    /// The call failed and some of its bytes may have reached the plotter.
    MaybePartial(String),
    /// The plotter is gone (unplugged or switched off).
    Gone,
    /// Nothing happened within the time given.
    Timeout,
    /// Another program holds the plotter.
    Busy(String),
    /// The system refused access to the plotter.
    Denied(String),
}

/// Writes `text`, then ` detail` when there is a detail, so an empty detail
/// leaves no trailing space.
fn with_detail(f: &mut fmt::Formatter<'_>, text: &str, detail: &str) -> fmt::Result {
    if detail.is_empty() {
        f.write_str(text)
    } else {
        write!(f, "{text} {detail}")
    }
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinkError::NothingSent(d) => with_detail(
                f,
                "The plotter could not be reached and nothing was sent.",
                d,
            ),
            LinkError::MaybePartial(d) => with_detail(
                f,
                "The connection to the plotter failed while sending. Part of the data may have arrived.",
                d,
            ),
            LinkError::Gone => write!(
                f,
                "The plotter is gone. Check the USB cable and the power switch, then connect again."
            ),
            LinkError::Timeout => write!(f, "The plotter did not answer in time."),
            LinkError::Busy(d) => {
                write!(
                    f,
                    "Another program is using the plotter. Close Silhouette Studio or the other FlatCraft window and try again."
                )?;
                if d.is_empty() {
                    Ok(())
                } else {
                    write!(f, " ({d})")
                }
            }
            LinkError::Denied(d) => {
                with_detail(f, "The system does not allow access to the plotter.", d)
            }
        }
    }
}

impl LinkError {
    /// The system's detail text, empty for `Gone` and `Timeout`, which carry none.
    pub fn detail(&self) -> &str {
        match self {
            LinkError::NothingSent(d)
            | LinkError::MaybePartial(d)
            | LinkError::Busy(d)
            | LinkError::Denied(d) => d,
            LinkError::Gone | LinkError::Timeout => "",
        }
    }
}

impl std::error::Error for LinkError {}

/// What an open link knows about its plotter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkInfo {
    pub vid: u16,
    pub pid: u16,
    pub serial: Option<String>,
    /// Whether the plotter can answer (some cannot be read from).
    pub can_read: bool,
    /// The most bytes one write may carry.
    pub max_write: usize,
}

/// A plotter found on the bus, not yet opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub vid: u16,
    pub pid: u16,
    pub serial: Option<String>,
    /// A system-specific name that identifies the port.
    pub port: String,
}

/// Moves bytes to and from one plotter.
pub trait Link: Send {
    fn write(&mut self, bytes: &[u8], timeout: Duration) -> Result<(), LinkError>;
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, LinkError>;
    fn info(&self) -> &LinkInfo;
}

/// Lists connected plotters and opens them.
pub trait Finder: Send + Sync {
    fn find(&self) -> Vec<Found>;
    fn open(&self, found: &Found) -> Result<Box<dyn Link>, LinkError>;
}

/// The finder for the real USB ports of this computer: `nusb` on macOS and
/// Linux. On Windows it finds nothing until the usbprint link is there.
pub fn system_finder() -> Box<dyn Finder> {
    #[cfg(not(windows))]
    {
        Box::new(nusb_link::NusbFinder)
    }
    #[cfg(windows)]
    {
        Box::new(NoFinder)
    }
}

/// A finder that finds nothing.
#[cfg(windows)]
struct NoFinder;

#[cfg(windows)]
impl Finder for NoFinder {
    fn find(&self) -> Vec<Found> {
        Vec::new()
    }

    fn open(&self, _found: &Found) -> Result<Box<dyn Link>, LinkError> {
        Err(LinkError::NothingSent(
            "FlatCraft cannot talk to USB plotters on Windows yet.".into(),
        ))
    }
}

/// Reads one reply: the text before the first ETX, spaces kept.
/// Bytes after that ETX stay in `pending` for the next call.
/// A read of 0 bytes counts as `Timeout`, so a link that keeps returning
/// nothing cannot hold the caller forever.
pub fn read_reply(
    link: &mut dyn Link,
    pending: &mut Vec<u8>,
    timeout: Duration,
) -> Result<String, LinkError> {
    let mut scratch = [0u8; 256];
    loop {
        if let Some(i) = pending.iter().position(|&b| b == ETX) {
            let text = String::from_utf8_lossy(&pending[..i]).into_owned();
            pending.drain(..=i);
            return Ok(text);
        }
        let n = link.read(&mut scratch, timeout)?;
        if n == 0 {
            return Err(LinkError::Timeout);
        }
        pending.extend_from_slice(&scratch[..n]);
    }
}

/// What a drain found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drained {
    /// A read found nothing: the input is quiet. The bytes read before.
    Quiet(Vec<u8>),
    /// Every one of the reads allowed returned data: the plotter keeps
    /// sending. The bytes read.
    StillSending(Vec<u8>),
}

/// Reads and drops whatever is waiting, until a read finds nothing within
/// `timeout` (a `Timeout`, or a read of 0 bytes), at most `max_reads` times.
/// The loop calls it before each status question, so a late answer to an
/// earlier question is never taken as the answer to this one (driving.md
/// section 3). Any other error is passed on.
pub fn drain(
    link: &mut dyn Link,
    timeout: Duration,
    max_reads: usize,
) -> Result<Drained, LinkError> {
    let mut scratch = [0u8; 256];
    let mut got = Vec::new();
    for _ in 0..max_reads {
        match link.read(&mut scratch, timeout) {
            Ok(0) | Err(LinkError::Timeout) => return Ok(Drained::Quiet(got)),
            Ok(n) => got.extend_from_slice(&scratch[..n]),
            Err(e) => return Err(e),
        }
    }
    Ok(Drained::StillSending(got))
}
