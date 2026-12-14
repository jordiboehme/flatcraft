//! The USB link on macOS and Linux, through `nusb` (no libusb).
//!
//! The link only moves the bytes it is asked to move. Opening a plotter
//! sends nothing to it, and the link never resets the device, never sets a
//! configuration and never clears a stalled endpoint (gpgl.md section 7,
//! "Never USB-reset").
//!
//! `Found.port` is the bus id and the port chain, for example `20-1.3` (the
//! hub ports from the root down). It names the physical USB port, so it stays
//! the same while the plotter stays in the same socket, also across a replug.
//! A device without a port chain gets its address instead (`20-addr5`).
//!
//! The pure parts (the vendor filter, the interface pick, the error mapping
//! and the texts) are plain functions with unit tests. The rest needs a
//! plotter: the ignored test `a_connected_cameo_answers_status` and the
//! example `usb_status`.

use std::collections::VecDeque;
use std::time::Duration;

use nusb::descriptors::TransferType;
use nusb::transfer::{Buffer, Bulk, In, Out, TransferError};
use nusb::{Endpoint, ErrorKind, MaybeFuture};

use super::{Finder, Found, Link, LinkError, LinkInfo, SILHOUETTE_VENDORS};

/// USB interface class 7: printer (gpgl.md section 1).
const PRINTER_CLASS: u8 = 7;
/// The endpoints a Silhouette printer interface has when the descriptor
/// cannot be read (gpgl.md section 1).
const DEFAULT_OUT: u8 = 0x01;
const DEFAULT_IN: u8 = 0x82;
/// What one write may carry on a computer (driving.md section 1).
const MAX_WRITE: usize = 4096;
/// The least a link must offer (driving.md section 5).
const MIN_WRITE: usize = 256;
/// The packet size assumed when a descriptor says 0.
const FALLBACK_PACKET: usize = 64;

/// What one endpoint descriptor says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndpointFacts {
    pub address: u8,
    pub bulk: bool,
    pub max_packet_size: usize,
}

/// What one interface descriptor (alternate setting 0) says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceFacts {
    pub number: u8,
    pub class: u8,
    pub endpoints: Vec<EndpointFacts>,
}

/// The interface and endpoints the link uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    pub interface: u8,
    pub out_address: u8,
    /// `None` when the interface has no bulk IN endpoint: send-only.
    pub in_address: Option<u8>,
}

/// The devices of a Silhouette vendor, every product id. Whether a product
/// id is a known model is decided later, from the presets.
pub fn silhouettes(devices: impl IntoIterator<Item = Found>) -> Vec<Found> {
    devices
        .into_iter()
        .filter(|f| SILHOUETTE_VENDORS.contains(&f.vid))
        .collect()
}

/// The port name of a device: `bus-1.2.3` from its port chain, or
/// `bus-addrN` when it has none.
pub fn port_name(bus_id: &str, port_chain: &[u8], address: u8) -> String {
    if port_chain.is_empty() {
        format!("{bus_id}-addr{address}")
    } else {
        let chain: Vec<String> = port_chain.iter().map(u8::to_string).collect();
        format!("{bus_id}-{}", chain.join("."))
    }
}

/// The printer interface (class 7), interface 0 first, and its first bulk
/// OUT and bulk IN endpoints. Without a printer interface, interface 0.
/// Without any descriptor, interface 0 with `0x01` and `0x82`. Without a
/// bulk IN endpoint the link is send-only.
pub fn pick_printer(interfaces: &[InterfaceFacts]) -> Pick {
    let printer = interfaces
        .iter()
        .filter(|i| i.class == PRINTER_CLASS)
        .min_by_key(|i| i.number)
        .or_else(|| interfaces.iter().find(|i| i.number == 0));
    let Some(iface) = printer else {
        return Pick {
            interface: 0,
            out_address: DEFAULT_OUT,
            in_address: Some(DEFAULT_IN),
        };
    };
    let bulk = |input: bool| {
        iface
            .endpoints
            .iter()
            .find(|e| e.bulk && (e.address & 0x80 != 0) == input)
            .map(|e| e.address)
    };
    Pick {
        interface: iface.number,
        out_address: bulk(false).unwrap_or(DEFAULT_OUT),
        in_address: bulk(true),
    }
}

/// `max_write` for an OUT endpoint: 4096 bytes, a whole number of packets,
/// never below 256.
pub fn max_write_for(packet: usize) -> usize {
    let packet = if packet == 0 { FALLBACK_PACKET } else { packet };
    (MAX_WRITE / packet * packet).max(MIN_WRITE)
}

/// How many bytes one IN transfer asks for: a whole number of packets, as
/// nusb requires, at least 4096. A reply ends early with a short packet.
pub fn read_len_for(packet: usize) -> usize {
    let packet = if packet == 0 { FALLBACK_PACKET } else { packet };
    MAX_WRITE.div_ceil(packet) * packet
}

/// Whether the count of bytes sent by a failed write can be trusted. On
/// Linux it is the URB's `actual_length` from the kernel. On macOS nusb
/// takes every OUT count from the IOKit completion callback, and FlatCraft
/// has no source that says it is exact for a failed transfer, so a 0 there
/// may hide bytes that left.
pub const COUNT_TRUSTED: bool = cfg!(target_os = "linux");

/// The link error for a finished OUT transfer of `len` bytes, of which
/// `actual` were counted as sent. A timeout ends as `Cancelled` with the
/// bytes sent so far (nusb `Endpoint::transfer_blocking`).
/// - `Disconnected` is `Gone`.
/// - Any other failure with bytes counted is `MaybePartial`.
/// - With 0 counted it is `NothingSent` when `count_trusted`, else
///   `MaybePartial`: an unknown count is the unsafe side.
///
/// The detail is a plain clause, without brackets, so it reads well inside
/// the transport's "(...)".
pub fn write_outcome(
    actual: usize,
    status: Result<(), TransferError>,
    len: usize,
    count_trusted: bool,
) -> Result<(), LinkError> {
    let why = match status {
        Ok(()) if actual >= len => return Ok(()),
        Err(TransferError::Disconnected) => return Err(LinkError::Gone),
        Ok(()) => "the plotter took only part of the data".to_string(),
        Err(TransferError::Cancelled) => "the plotter took no more data in time".to_string(),
        Err(e) => plain_detail(&e.to_string()),
    };
    if actual > 0 {
        Err(LinkError::MaybePartial(format!(
            "{why}, after {actual} of {len} bytes"
        )))
    } else if count_trusted {
        Err(LinkError::NothingSent(why))
    } else {
        Err(LinkError::MaybePartial(format!(
            "{why}, and this system cannot tell how many of the {len} bytes left"
        )))
    }
}

/// The result of a finished IN transfer that received `actual` bytes. A
/// timeout ends as `Cancelled`; the bytes that came before it are kept. The
/// detail of a failure is nusb's plain text.
pub fn read_outcome(actual: usize, status: Result<(), TransferError>) -> Result<usize, LinkError> {
    match status {
        Ok(()) => Ok(actual),
        Err(_) if actual > 0 => Ok(actual),
        Err(TransferError::Cancelled) => Err(LinkError::Timeout),
        Err(TransferError::Disconnected) => Err(LinkError::Gone),
        Err(e) => Err(LinkError::NothingSent(plain_detail(&e.to_string()))),
    }
}

/// The udev rule that lets a signed-in person use a Silhouette plotter on
/// Linux, one line per vendor.
pub fn udev_rule() -> String {
    SILHOUETTE_VENDORS
        .iter()
        .map(|vid| {
            format!(
                r#"SUBSYSTEM=="usb", ATTRS{{idVendor}}=="{vid:04x}", MODE="0660", TAG+="uaccess""#
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The text for a refused access. On Linux: the udev rule to add. On a Mac:
/// another driver holds the plotter.
pub fn denied_detail(linux: bool) -> String {
    if linux {
        format!(
            "Linux lets only some users use a USB plotter. Put these lines into /etc/udev/rules.d/70-silhouette.rules:\n{}\nThen run \"sudo udevadm control --reload-rules\", unplug the plotter and plug it in again.",
            udev_rule()
        )
    } else {
        "Another driver on this computer holds the plotter. Quit Silhouette Studio and any printer helper for the plotter, then try again.".into()
    }
}

/// The link error for a failed list, open or claim. `detail` is nusb's text.
pub fn open_error(kind: ErrorKind, detail: &str, linux: bool) -> LinkError {
    match kind {
        ErrorKind::Busy if linux => LinkError::Busy(detail.into()),
        ErrorKind::Busy => {
            LinkError::Busy(format!("another driver on this Mac may hold it: {detail}"))
        }
        ErrorKind::PermissionDenied => LinkError::Denied(denied_detail(linux)),
        ErrorKind::Disconnected => LinkError::Gone,
        ErrorKind::NotFound => LinkError::NothingSent(format!(
            "the plotter has no USB interface FlatCraft can use: {detail}"
        )),
        _ => LinkError::NothingSent(format!("opening the USB port failed: {detail}")),
    }
}

/// Whether `candidate`, found on the bus now, is the plotter `want` names:
/// the same vendor, product and port, and the same serial number when
/// `want` has one.
pub fn same_plotter(want: &Found, candidate: &Found) -> bool {
    candidate.vid == want.vid
        && candidate.pid == want.pid
        && candidate.port == want.port
        && (want.serial.is_none() || candidate.serial == want.serial)
}

/// Moves up to `buf.len()` bytes from `stash` into `buf`.
pub fn take_from(stash: &mut VecDeque<u8>, buf: &mut [u8]) -> usize {
    let n = buf.len().min(stash.len());
    for (slot, b) in buf.iter_mut().zip(stash.drain(..n)) {
        *slot = b;
    }
    n
}

/// nusb's error text without its brackets: "interface is busy (errno 16)"
/// becomes "interface is busy, errno 16", so it reads well inside the
/// brackets of `LinkError`'s own text.
pub fn plain_detail(text: &str) -> String {
    text.replace(" (", ", ").replace(['(', ')'], "")
}

fn nusb_error(e: &nusb::Error) -> LinkError {
    open_error(
        e.kind(),
        &plain_detail(&e.to_string()),
        cfg!(target_os = "linux"),
    )
}

/// Finds Silhouette plotters on USB and opens them, with `nusb`.
pub struct NusbFinder;

fn found_of(d: &nusb::DeviceInfo) -> Found {
    Found {
        vid: d.vendor_id(),
        pid: d.product_id(),
        serial: d.serial_number().map(str::to_string),
        port: port_name(d.bus_id(), d.port_chain(), d.device_address()),
    }
}

impl Finder for NusbFinder {
    /// The connected Silhouette plotters. A system that does not let
    /// FlatCraft list devices gives an empty list; the open says why.
    fn find(&self) -> Vec<Found> {
        match nusb::list_devices().wait() {
            Ok(devices) => silhouettes(devices.map(|d| found_of(&d))),
            Err(_) => Vec::new(),
        }
    }

    fn open(&self, found: &Found) -> Result<Box<dyn Link>, LinkError> {
        let info = nusb::list_devices()
            .wait()
            .map_err(|e| nusb_error(&e))?
            .find(|d| {
                let f = found_of(d);
                SILHOUETTE_VENDORS.contains(&f.vid) && same_plotter(found, &f)
            })
            .ok_or(LinkError::Gone)?;
        Ok(Box::new(NusbLink::open(&info)?))
    }
}

/// An open Silhouette plotter on USB.
pub struct NusbLink {
    out: Endpoint<Bulk, Out>,
    input: Option<Endpoint<Bulk, In>>,
    /// Bytes read from the plotter that the caller has not taken yet.
    stash: VecDeque<u8>,
    read_len: usize,
    info: LinkInfo,
    /// Held so the interface stays claimed while the link lives.
    _interface: nusb::Interface,
}

impl NusbLink {
    /// Opens the device and claims its printer interface. On Linux the
    /// `usblp` driver is detached first. Nothing is sent to the plotter.
    fn open(d: &nusb::DeviceInfo) -> Result<NusbLink, LinkError> {
        let device = d.open().wait().map_err(|e| nusb_error(&e))?;
        let facts: Vec<InterfaceFacts> = match device.active_configuration() {
            Ok(config) => config
                .interfaces()
                .map(|i| {
                    let alt = i.first_alt_setting();
                    InterfaceFacts {
                        number: i.interface_number(),
                        class: alt.class(),
                        endpoints: alt
                            .endpoints()
                            .map(|e| EndpointFacts {
                                address: e.address(),
                                bulk: e.transfer_type() == TransferType::Bulk,
                                max_packet_size: e.max_packet_size(),
                            })
                            .collect(),
                    }
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        let pick = pick_printer(&facts);
        let interface = device
            .detach_and_claim_interface(pick.interface)
            .wait()
            .map_err(|e| nusb_error(&e))?;
        let out = interface
            .endpoint::<Bulk, Out>(pick.out_address)
            .map_err(|e| nusb_error(&e))?;
        let input = match pick.in_address {
            Some(a) => Some(
                interface
                    .endpoint::<Bulk, In>(a)
                    .map_err(|e| nusb_error(&e))?,
            ),
            None => None,
        };
        let read_len = read_len_for(input.as_ref().map_or(0, |i| i.max_packet_size()));
        let info = LinkInfo {
            vid: d.vendor_id(),
            pid: d.product_id(),
            serial: d.serial_number().map(str::to_string),
            can_read: input.is_some(),
            max_write: max_write_for(out.max_packet_size()),
        };
        Ok(NusbLink {
            out,
            input,
            stash: VecDeque::new(),
            read_len,
            info,
            _interface: interface,
        })
    }
}

impl Link for NusbLink {
    fn write(&mut self, bytes: &[u8], timeout: Duration) -> Result<(), LinkError> {
        if bytes.len() > self.info.max_write {
            return Err(LinkError::NothingSent(format!(
                "A write of {} bytes is longer than the {} bytes this link takes.",
                bytes.len(),
                self.info.max_write
            )));
        }
        if bytes.is_empty() {
            return Ok(());
        }
        let done = self
            .out
            .transfer_blocking(Buffer::from(bytes.to_vec()), timeout);
        write_outcome(done.actual_len, done.status, bytes.len(), COUNT_TRUSTED)
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, LinkError> {
        let Some(input) = self.input.as_mut() else {
            return Err(LinkError::NothingSent(
                "This plotter cannot send replies over USB.".into(),
            ));
        };
        if self.stash.is_empty() {
            let done = input.transfer_blocking(Buffer::new(self.read_len), timeout);
            let n = read_outcome(done.actual_len, done.status)?;
            self.stash.extend(&done.buffer[..n]);
        }
        Ok(take_from(&mut self.stash, buf))
    }

    fn info(&self) -> &LinkInfo {
        &self.info
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(vid: u16, pid: u16) -> Found {
        Found {
            vid,
            pid,
            serial: None,
            port: format!("1-{vid:04x}{pid:04x}"),
        }
    }

    fn bulk(address: u8) -> EndpointFacts {
        EndpointFacts {
            address,
            bulk: true,
            max_packet_size: 64,
        }
    }

    #[test]
    fn finds_only_silhouette_vendors() {
        let all = vec![
            found(0x0b4d, 0x1121),
            found(0x05ac, 0x1121),
            found(0x3844, 0x0001),
            found(0x0b4d, 0x7777),
            found(0x1234, 0x5678),
        ];
        let kept = silhouettes(all);
        assert_eq!(
            kept,
            vec![
                found(0x0b4d, 0x1121),
                found(0x3844, 0x0001),
                found(0x0b4d, 0x7777),
            ],
            "every product id of a Silhouette vendor, nothing else"
        );
    }

    #[test]
    fn picks_the_printer_interface() {
        // Class 7 on interface 0, endpoints from the descriptor.
        let ifaces = vec![InterfaceFacts {
            number: 0,
            class: 7,
            endpoints: vec![bulk(0x82), bulk(0x01)],
        }];
        assert_eq!(
            pick_printer(&ifaces),
            Pick {
                interface: 0,
                out_address: 0x01,
                in_address: Some(0x82),
            }
        );
        // Other addresses come from the descriptor as they are.
        let ifaces = vec![
            InterfaceFacts {
                number: 0,
                class: 0xff,
                endpoints: vec![bulk(0x03), bulk(0x84)],
            },
            InterfaceFacts {
                number: 1,
                class: 7,
                endpoints: vec![bulk(0x02), bulk(0x81)],
            },
        ];
        assert_eq!(
            pick_printer(&ifaces),
            Pick {
                interface: 1,
                out_address: 0x02,
                in_address: Some(0x81),
            }
        );
        // An interrupt endpoint is not used.
        let ifaces = vec![InterfaceFacts {
            number: 0,
            class: 7,
            endpoints: vec![
                EndpointFacts {
                    address: 0x83,
                    bulk: false,
                    max_packet_size: 8,
                },
                bulk(0x01),
            ],
        }];
        assert_eq!(
            pick_printer(&ifaces),
            Pick {
                interface: 0,
                out_address: 0x01,
                in_address: None,
            },
            "no bulk IN: send-only"
        );
        // No descriptor: interface 0 with 0x01 and 0x82.
        assert_eq!(
            pick_printer(&[]),
            Pick {
                interface: 0,
                out_address: 0x01,
                in_address: Some(0x82),
            }
        );
    }

    #[test]
    fn a_timed_out_write_with_bytes_sent_is_maybe_partial() {
        let e = write_outcome(64, Err(TransferError::Cancelled), 4096, true).unwrap_err();
        assert!(matches!(e, LinkError::MaybePartial(_)), "{e:?}");
        assert!(e.detail().contains("64 of 4096"), "{e}");
        // Any other failure with bytes out is partial too.
        let e = write_outcome(1, Err(TransferError::Stall), 2, true).unwrap_err();
        assert!(matches!(e, LinkError::MaybePartial(_)), "{e:?}");
        // Success that is short is never taken as complete.
        let e = write_outcome(10, Ok(()), 20, true).unwrap_err();
        assert!(matches!(e, LinkError::MaybePartial(_)), "{e:?}");
        assert_eq!(write_outcome(20, Ok(()), 20, true), Ok(()));
    }

    #[test]
    fn a_timed_out_write_with_none_sent_is_nothing_sent() {
        let e = write_outcome(0, Err(TransferError::Cancelled), 4096, true).unwrap_err();
        assert!(matches!(e, LinkError::NothingSent(_)), "{e:?}");
        // Where the count after a cancel is not known to be exact (macOS),
        // 0 bytes counted may still hide bytes that left.
        let e = write_outcome(0, Err(TransferError::Cancelled), 4096, false).unwrap_err();
        assert!(matches!(e, LinkError::MaybePartial(_)), "{e:?}");
        // On macOS every OUT completion takes its count from the same IOKit
        // callback, so no failure with 0 counted is trusted there.
        for status in [
            Err(TransferError::Fault),
            Err(TransferError::Stall),
            Err(TransferError::Unknown(5)),
            Err(TransferError::InvalidArgument),
            Ok(()),
        ] {
            let e = write_outcome(0, status, 4096, false).unwrap_err();
            assert!(matches!(e, LinkError::MaybePartial(_)), "{status:?}: {e:?}");
            let e = write_outcome(0, status, 4096, true).unwrap_err();
            assert!(matches!(e, LinkError::NothingSent(_)), "{status:?}: {e:?}");
        }
        assert_eq!(
            write_outcome(0, Err(TransferError::Disconnected), 9, false),
            Err(LinkError::Gone)
        );
        // A plotter that went away is Gone, sent or not.
        assert_eq!(
            write_outcome(0, Err(TransferError::Disconnected), 9, true),
            Err(LinkError::Gone)
        );
        assert_eq!(
            write_outcome(5, Err(TransferError::Disconnected), 9, true),
            Err(LinkError::Gone)
        );
    }

    #[test]
    fn permission_denied_names_the_udev_rule() {
        let e = open_error(ErrorKind::PermissionDenied, "permission denied", true);
        let LinkError::Denied(text) = &e else {
            panic!("{e:?}");
        };
        for vid in ["0b4d", "3844"] {
            let line = format!(
                r#"SUBSYSTEM=="usb", ATTRS{{idVendor}}=="{vid}", MODE="0660", TAG+="uaccess""#
            );
            assert!(text.contains(&line), "{text}");
        }
        assert!(!e.to_string().contains('\u{2014}'), "no em-dash");
        // On a Mac there is no udev.
        let e = open_error(ErrorKind::PermissionDenied, "", false);
        let LinkError::Denied(text) = &e else {
            panic!("{e:?}");
        };
        assert!(!text.contains("udev"), "{text}");
    }

    #[test]
    fn a_failed_open_maps_to_the_link_error() {
        assert_eq!(
            open_error(ErrorKind::Busy, "interface is busy (errno 16)", true),
            LinkError::Busy("interface is busy (errno 16)".into())
        );
        assert_eq!(
            open_error(ErrorKind::Busy, "exclusive access", false).to_string(),
            "Another program is using the plotter. Close Silhouette Studio or the other FlatCraft window and try again. (another driver on this Mac may hold it: exclusive access)"
        );
        assert_eq!(
            open_error(ErrorKind::Disconnected, "gone", true),
            LinkError::Gone
        );
        for kind in [
            ErrorKind::NotFound,
            ErrorKind::Other,
            ErrorKind::Unsupported,
        ] {
            let e = open_error(kind, "why", true);
            assert!(matches!(e, LinkError::NothingSent(_)), "{kind:?}: {e:?}");
            assert!(e.detail().contains("why"), "{e:?}");
            assert!(!e.detail().contains('('), "no brackets: {e:?}");
        }
    }

    fn found_at(pid: u16, serial: Option<&str>, port: &str) -> Found {
        Found {
            vid: 0x0b4d,
            pid,
            serial: serial.map(str::to_string),
            port: port.into(),
        }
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
    fn the_transport_texts_read_as_one_sentence() {
        use crate::transport::machine::{read_failure, write_failure};
        let e = read_outcome(0, Err(TransferError::Stall)).unwrap_err();
        assert_eq!(
            read_failure(&e),
            "Reading the plotter's answer failed (endpoint stalled)."
        );
        let e = write_outcome(1, Err(TransferError::Stall), 2, true).unwrap_err();
        assert_eq!(
            write_failure(&e),
            "The connection to the plotter failed while sending (endpoint stalled, after 1 of 2 bytes)."
        );
        let e = write_outcome(0, Err(TransferError::Cancelled), 9, false).unwrap_err();
        assert_eq!(
            write_failure(&e),
            "The connection to the plotter failed while sending (the plotter took no more data in time, and this system cannot tell how many of the 9 bytes left)."
        );
        for e in [
            write_outcome(0, Err(TransferError::Fault), 9, true).unwrap_err(),
            read_outcome(0, Err(TransferError::Stall)).unwrap_err(),
            open_error(ErrorKind::Other, "failed to open device, errno 5", true),
        ] {
            assert!(!e.detail().contains('('), "{e:?}");
        }
    }

    #[test]
    fn a_busy_text_has_no_brackets_in_brackets() {
        let detail =
            plain_detail("could not open interface for exclusive access (error 0xe00002c5)");
        assert_eq!(
            detail,
            "could not open interface for exclusive access, error 0xe00002c5"
        );
        let text = open_error(ErrorKind::Busy, &detail, false).to_string();
        assert_eq!(text.matches('(').count(), 1, "{text}");
        assert!(
            text.ends_with("exclusive access, error 0xe00002c5)"),
            "{text}"
        );
    }

    #[test]
    fn a_read_maps_timeouts_and_keeps_early_bytes() {
        assert_eq!(read_outcome(2, Ok(())), Ok(2));
        assert_eq!(read_outcome(0, Ok(())), Ok(0));
        assert_eq!(
            read_outcome(0, Err(TransferError::Cancelled)),
            Err(LinkError::Timeout)
        );
        // Bytes that came before the time ran out are a reply, not a timeout.
        assert_eq!(read_outcome(3, Err(TransferError::Cancelled)), Ok(3));
        assert_eq!(
            read_outcome(0, Err(TransferError::Disconnected)),
            Err(LinkError::Gone)
        );
        let e = read_outcome(0, Err(TransferError::Stall)).unwrap_err();
        assert!(matches!(e, LinkError::NothingSent(_)), "{e:?}");
        let e = read_outcome(0, Err(TransferError::Unknown(5))).unwrap_err();
        assert!(!e.detail().contains('('), "{e:?}");
    }

    #[test]
    fn write_and_read_sizes_follow_the_packet_size() {
        assert_eq!(max_write_for(64), 4096);
        assert_eq!(max_write_for(512), 4096);
        assert_eq!(max_write_for(0), 4096);
        assert_eq!(max_write_for(1000), 4000);
        assert_eq!(max_write_for(8192), 256, "never below 256");
        for packet in [8, 64, 512, 1000] {
            assert!(max_write_for(packet) >= 256);
            let n = read_len_for(packet);
            assert_eq!(n % packet, 0, "{packet}");
            assert!(n >= 4096, "{packet}");
        }
        assert_eq!(read_len_for(0), 4096);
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

    #[test]
    fn the_port_names_the_physical_socket() {
        assert_eq!(port_name("20", &[1, 3], 7), "20-1.3");
        assert_eq!(port_name("001", &[], 5), "001-addr5");
    }

    /// Needs a Silhouette plotter on USB, switched on. Sends only the status
    /// question `ESC 0x05` and reads the reply; never a job.
    /// Run: `cargo test -p flatcraft-device --lib a_connected_cameo_answers_status -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a Silhouette plotter on USB"]
    fn a_connected_cameo_answers_status() {
        use crate::driver::{DRAIN, DRAIN_READS_MAX, STATUS_ANSWER, STILL_SENDING};
        use crate::link::{Drained, drain, read_reply};
        use crate::transport::machine::WRITE_TIMEOUT;

        let finder = NusbFinder;
        let found = finder.find();
        println!("found: {found:?}");
        let first = found.first().expect("a Silhouette plotter on USB");
        let mut link = finder.open(first).expect("the plotter opens");
        println!("info: {:?}", link.info());
        assert!(link.info().max_write >= 256);
        assert!(link.info().can_read, "a Cameo 2 can answer");
        // As in the transport (R19): a plotter that keeps sending is never
        // asked.
        match drain(link.as_mut(), DRAIN, DRAIN_READS_MAX).expect("the input drains") {
            Drained::Quiet(_) => {}
            Drained::StillSending(_) => panic!("{STILL_SENDING} Nothing was sent."),
        }
        link.write(b"\x1b\x05", WRITE_TIMEOUT)
            .expect("the status question goes out");
        let mut pending = Vec::new();
        let reply = read_reply(link.as_mut(), &mut pending, STATUS_ANSWER).expect("a reply");
        println!("status: {reply:?}");
        // gpgl.md section 4: 0 ready, 1 moving, 2 no media, 3 paused, 4 after
        // a cancel. Spaces count, so the text is not trimmed.
        assert!(
            ["0", "1", "2", "3", "4"].contains(&reply.as_str()),
            "a status reply, got {reply:?}"
        );
    }
}
