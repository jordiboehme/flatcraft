//! The bottom layer of USB cutting: a `Link` moves bytes and nothing else,
//! a `Finder` lists the plotters that are connected.

use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

pub mod fake;
#[cfg(not(windows))]
pub mod nusb_link;
pub mod usbprint;

/// The USB vendor ids of Silhouette plotters: Graphtec America (older
/// models) and Silhouette America (newer models).
pub const SILHOUETTE_VENDORS: [u16; 2] = [0x0b4d, 0x3844];

/// The `(vid, pid)` of the printer-class HPGL cutters FlatCraft sends to
/// (hpgl.md section 10): `0483:5750` (Jinka XL Pro, Skycut/MakerCraft,
/// Vevor EH-720TS and SK-720T) and `7447:5419` (USCutter MH MK2).
pub const HPGL_PRINTER_IDS: [(u16, u16); 2] = [(0x0483, 0x5750), (0x7447, 0x5419)];

/// The udev rule that lets a signed-in person use a plotter on Linux: one
/// line per Silhouette vendor, and one line per HPGL cutter id with its
/// product id. `0483` is ST's vendor id, used by many other devices, so it
/// is never allowed vendor-wide. Here and not in the Linux link, so the
/// window can show it on every system it is built for.
pub fn udev_rule() -> String {
    let vendors = SILHOUETTE_VENDORS.iter().map(|vid| {
        format!(r#"SUBSYSTEM=="usb", ATTRS{{idVendor}}=="{vid:04x}", MODE="0660", TAG+="uaccess""#)
    });
    let cutters = HPGL_PRINTER_IDS.iter().map(|(vid, pid)| {
        format!(
            r#"SUBSYSTEM=="usb", ATTRS{{idVendor}}=="{vid:04x}", ATTRS{{idProduct}}=="{pid:04x}", MODE="0660", TAG+="uaccess""#
        )
    });
    vendors.chain(cutters).collect::<Vec<_>>().join("\n")
}

/// Where the udev rule goes. An older `70-silhouette.rules` keeps working
/// next to it: the same lines twice do no harm.
pub const UDEV_RULES_FILE: &str = "/etc/udev/rules.d/70-flatcraft.rules";

/// How long one write may take (driving.md section 11, gpgl.md section 1).
/// The status question gets the same time: while the plotter's buffer is
/// full it holds back every write, and a question cut off by a timeout
/// would end the job with a reset.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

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
                    "Another program is using the plotter. Close the plotter's own app (like Silhouette Studio) or the other FlatCraft window and try again."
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

/// A serial number as FlatCraft keeps it: a blank one (empty or only
/// whitespace) is no serial at all, so two plotters that report nothing are
/// never taken for the same one.
pub fn clean_serial(serial: Option<&str>) -> Option<String> {
    serial.filter(|s| !s.trim().is_empty()).map(str::to_string)
}

/// The USB manufacturer and product strings of a plotter, as the system
/// lists them. Either is `None` when the system gives none (Windows never
/// lists the manufacturer). They name the model for a person and are never
/// used to tell two plotters apart.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct UsbStrings {
    pub manufacturer: Option<String>,
    pub product: Option<String>,
}

/// A string as FlatCraft keeps it: each control character becomes a space
/// (the strings go into a menu label), then it is trimmed, and a blank one
/// is no string.
pub fn clean_string(s: Option<&str>) -> Option<String> {
    let s: String = s?
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// A plotter found on the bus, not yet opened.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub vid: u16,
    pub pid: u16,
    pub serial: Option<String>,
    /// A system-specific name that identifies the port.
    pub port: String,
    /// The USB strings; never part of the identity (see [`same_plotter`]).
    pub strings: UsbStrings,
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
    /// Like [`Finder::find`], but a listing that failed is an error and not
    /// an empty list. A caller that tracks plotters over time (the device
    /// watch) uses it, so a failed listing is never taken for "unplugged".
    fn try_find(&self) -> Result<Vec<Found>, LinkError> {
        Ok(self.find())
    }
    fn open(&self, found: &Found) -> Result<Box<dyn Link>, LinkError>;

    /// Whether `open` of `found` may write bytes to the plotter before it
    /// hands the link over (the Windows probe of R22, for a Silhouette
    /// only). A failed open of such a plotter may have left part of a
    /// status question in it; an open that writes nothing sent nothing.
    fn open_writes(&self, found: &Found) -> bool {
        let _ = found;
        false
    }

    /// Whether a link of this finder may turn out to be send-only (it is
    /// known only once it is open): the start check then asks the person
    /// whether the plotter is ready (spec answer 2).
    fn may_be_send_only(&self) -> bool {
        false
    }
}

/// The finder for the real USB ports of this computer: `nusb` on macOS and
/// Linux, the usbprint printer driver on Windows.
pub fn system_finder() -> Box<dyn Finder> {
    #[cfg(not(windows))]
    {
        Box::new(nusb_link::NusbFinder)
    }
    #[cfg(windows)]
    {
        Box::new(usbprint::UsbPrintFinder)
    }
}

/// Whether `candidate`, found on the bus now, is the plotter `want` names:
/// the same vendor, product and port, and the same serial number when
/// `want` has one.
pub fn same_plotter(want: &Found, candidate: &Found) -> bool {
    same_plotter_by(want, candidate, |a, b| a == b)
}

/// [`same_plotter`] with the link's own rule for comparing the port and
/// the serial (Windows ignores case in device paths).
pub fn same_plotter_by(want: &Found, candidate: &Found, eq: impl Fn(&str, &str) -> bool) -> bool {
    candidate.vid == want.vid
        && candidate.pid == want.pid
        && eq(&candidate.port, &want.port)
        && match (&want.serial, &candidate.serial) {
            (None, _) => true,
            (Some(w), Some(c)) => eq(w, c),
            (Some(_), None) => false,
        }
}

/// Moves up to `buf.len()` bytes from `stash` into `buf`.
pub fn take_from(stash: &mut VecDeque<u8>, buf: &mut [u8]) -> usize {
    let n = buf.len().min(stash.len());
    for (slot, b) in buf.iter_mut().zip(stash.drain(..n)) {
        *slot = b;
    }
    n
}

/// A system error text without its brackets: "interface is busy (errno 16)"
/// becomes "interface is busy, errno 16", so it reads well inside the
/// brackets of `LinkError`'s own text.
pub fn plain_detail(text: &str) -> String {
    text.replace(" (", ", ").replace(['(', ')'], "")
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

#[cfg(test)]
mod tests {
    use super::*;

    fn found_at(pid: u16, serial: Option<&str>, port: &str) -> Found {
        Found {
            strings: Default::default(),
            vid: 0x0b4d,
            pid,
            serial: serial.map(str::to_string),
            port: port.into(),
        }
    }

    #[test]
    fn udev_rule_covers_the_hpgl_cutters_by_product() {
        let rule = udev_rule();
        let lines: Vec<&str> = rule.lines().collect();
        assert_eq!(lines.len(), 4, "{rule}");
        for vid in ["0b4d", "3844"] {
            let line = format!(
                r#"SUBSYSTEM=="usb", ATTRS{{idVendor}}=="{vid}", MODE="0660", TAG+="uaccess""#
            );
            assert!(lines.contains(&line.as_str()), "{rule}");
        }
        assert!(lines.contains(
            &r#"SUBSYSTEM=="usb", ATTRS{idVendor}=="0483", ATTRS{idProduct}=="5750", MODE="0660", TAG+="uaccess""#
        ), "{rule}");
        assert!(lines.contains(
            &r#"SUBSYSTEM=="usb", ATTRS{idVendor}=="7447", ATTRS{idProduct}=="5419", MODE="0660", TAG+="uaccess""#
        ), "{rule}");
        let st: Vec<&&str> = lines.iter().filter(|l| l.contains("\"0483\"")).collect();
        assert_eq!(st.len(), 1, "{rule}");
        assert!(st[0].contains(r#"idProduct}=="5750""#), "{rule}");
        for line in &lines {
            if line.contains("0483") || line.contains("7447") {
                assert!(line.contains("idProduct"), "never vendor-wide: {line}");
            }
        }
    }

    #[test]
    fn a_blank_serial_is_no_serial() {
        assert_eq!(clean_serial(None), None);
        assert_eq!(clean_serial(Some("")), None);
        assert_eq!(clean_serial(Some("  \t")), None);
        assert_eq!(clean_serial(Some("A1 ")), Some("A1 ".into()));
    }

    #[test]
    fn try_find_defaults_to_find() {
        struct One;
        impl Finder for One {
            fn find(&self) -> Vec<Found> {
                vec![found_at(0x112b, None, "p")]
            }
            fn open(&self, _: &Found) -> Result<Box<dyn Link>, LinkError> {
                Err(LinkError::Gone)
            }
        }
        assert_eq!(One.try_find().unwrap().len(), 1);
    }

    #[test]
    fn open_takes_only_the_same_plotter() {
        let want = found_at(0x1121, Some("A1"), "20-1.3");
        assert!(same_plotter(&want, &found_at(0x1121, Some("A1"), "20-1.3")));
        assert!(!same_plotter(
            &want,
            &found_at(0x1121, Some("B2"), "20-1.3")
        ));
        assert!(!same_plotter(&want, &found_at(0x1121, None, "20-1.3")));
        assert!(!same_plotter(
            &want,
            &found_at(0x1122, Some("A1"), "20-1.3")
        ));
        assert!(!same_plotter(
            &want,
            &found_at(0x1121, Some("A1"), "20-1.4")
        ));
        let mut other_vid = found_at(0x1121, Some("A1"), "20-1.3");
        other_vid.vid = 0x3844;
        assert!(!same_plotter(&want, &other_vid));
        // Without a serial, vid, pid and port decide.
        let want = found_at(0x1121, None, "20-1.3");
        assert!(same_plotter(&want, &found_at(0x1121, Some("A1"), "20-1.3")));
        assert!(same_plotter(&want, &found_at(0x1121, None, "20-1.3")));
    }

    #[test]
    fn a_reply_longer_than_the_buffer_is_kept_for_the_next_read() {
        let mut stash: VecDeque<u8> = b"0\x031\x03".iter().copied().collect();
        let mut buf = [0u8; 3];
        assert_eq!(take_from(&mut stash, &mut buf), 3);
        assert_eq!(&buf, b"0\x031");
        assert_eq!(take_from(&mut stash, &mut buf), 1);
        assert_eq!(buf[0], 0x03);
        assert_eq!(take_from(&mut stash, &mut buf), 0);
    }
}
