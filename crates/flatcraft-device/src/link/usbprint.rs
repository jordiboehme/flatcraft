//! The USB link on Windows, through the usbprint printer driver.
//!
//! Windows binds a Silhouette plotter to `usbprint.sys`. FlatCraft lists the
//! device interfaces of the USBPRINT class with SetupDi and opens one with
//! `CreateFileW`: read and write, no sharing, overlapped I/O (gpgl.md
//! section 1, research/silhouette-gpgl.md section 2.1). No driver swap and no
//! libusb are needed.
//!
//! The link only moves the bytes it is asked to move, with one exception that
//! ruling R22 allows: opening a Silhouette sends exactly one status question
//! `ESC 0x05` and waits [`STATUS_ANSWER`] for any reply. Any reply means the
//! link can read; no reply means it is send-only (`can_read` false). Opening
//! a printer-class HPGL cutter sends nothing at all: it is send-only (hpgl.md
//! section 10). Nothing else is ever sent on open, and the link never resets
//! the device (gpgl.md section 7, "Never USB-reset").
//!
//! `Found.port` is the device interface path, for example
//! `\\?\usb#vid_0b4d&pid_112b#A1B2C3#{28d78fad-5a12-11d1-ae5b-0000f803a8c2}`.
//! Windows builds it from the device's instance id, which is the serial
//! number or, without one, an id tied to the USB socket. So it stays the same
//! while the plotter stays in the same socket.
//!
//! The pure parts (the path parsing, the timeout, the error mapping, the
//! probe decision and the texts) are plain functions outside any `cfg`, with
//! unit tests that run on every system. The Windows calls are in the inner
//! module `sys` and need a plotter to be tried.
//!
//! [`STATUS_ANSWER`]: crate::driver::STATUS_ANSWER

use std::time::Duration;

use super::{Found, HPGL_PRINTER_IDS, LinkError, SILHOUETTE_VENDORS, same_plotter_by};

/// The device interface class of usbprint, `GUID_DEVINTERFACE_USBPRINT`
/// `{28d78fad-5a12-11d1-ae5b-0000f803a8c2}` (research/silhouette-gpgl.md
/// section 2.1). Written here so the crate does not need the large
/// `Win32_Graphics_Printing` feature for one constant.
pub const USBPRINT_INTERFACE: u128 = 0x28d78fad_5a12_11d1_ae5b_0000f803a8c2;

/// What one write may carry (driving.md section 1; at least 256).
pub const MAX_WRITE: usize = 4096;

/// How many bytes one read asks the driver for. Replies are a few bytes; a
/// large buffer means a USB packet never has to be cut.
pub const READ_LEN: usize = 4096;

/// The status question, the only bytes the probe on open sends (R22).
pub const PROBE: &[u8] = b"\x1b\x05";

/// The Windows error codes the link tells apart. The values are those of
/// `windows_sys::Win32::Foundation`; on Windows the build checks that they
/// match.
pub mod code {
    pub const FILE_NOT_FOUND: u32 = 2;
    pub const PATH_NOT_FOUND: u32 = 3;
    pub const ACCESS_DENIED: u32 = 5;
    pub const SHARING_VIOLATION: u32 = 32;
    pub const DEV_NOT_EXIST: u32 = 55;
    pub const NO_SUCH_DEVICE: u32 = 433;
    pub const OPERATION_ABORTED: u32 = 995;
    pub const IO_PENDING: u32 = 997;
    pub const DEVICE_NOT_CONNECTED: u32 = 1167;
    pub const DEVICE_REMOVED: u32 = 1617;
    pub const SEM_TIMEOUT: u32 = 121;
    pub const WAIT_TIMEOUT: u32 = 258;
}

/// How long the link waits for a cancelled operation to end (R24).
pub const CANCEL_WAIT: Duration = Duration::from_secs(5);

/// What the wait for an overlapped operation found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settle {
    /// The operation ended this way; Windows no longer uses its buffer or
    /// its `OVERLAPPED`.
    Ended(Finish),
    /// It did not end within [`CANCEL_WAIT`] after the cancel. Windows may
    /// still use its buffer and its `OVERLAPPED`.
    Stuck,
}

/// Decides how an overlapped operation ended from the bounded wait for it
/// (GetOverlappedResultEx):
/// - `ok`: the wait returned TRUE;
/// - `error`: GetLastError when it returned FALSE;
/// - `cancelled`: FlatCraft cancelled it because its time ran out;
/// - `pending`: the `OVERLAPPED` still says STATUS_PENDING
///   (HasOverlappedIoCompleted false) after the wait.
///
/// An `OVERLAPPED` that is still pending is stuck whatever the wait said:
/// only an ended operation lets go of its memory.
pub fn settle(ok: bool, error: u32, cancelled: bool, pending: bool) -> Settle {
    if pending || (!ok && error == code::WAIT_TIMEOUT) {
        return Settle::Stuck;
    }
    Settle::Ended(match (ok, error) {
        (true, _) => Finish::Done,
        (false, code::OPERATION_ABORTED) if cancelled => Finish::TimedOut,
        (false, c) => Finish::Failed(c),
    })
}

/// The error for an operation that did not end after its cancel (R24). A
/// write may have sent part of its bytes; a read gives up on the plotter.
/// Either way the link is broken from then on and answers `Gone`.
pub fn stuck_error(write: bool, len: usize) -> LinkError {
    if write {
        LinkError::MaybePartial(format!(
            "the printer driver did not stop the write when asked, so Windows cannot tell how many of the {len} bytes left"
        ))
    } else {
        LinkError::Gone
    }
}

/// How an overlapped read or write ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    /// It completed without an error.
    Done,
    /// The time ran out, FlatCraft cancelled it and waited until Windows
    /// gave it back.
    TimedOut,
    /// Windows refused to start it (the call failed at once, not pending),
    /// with this error code.
    Refused(u32),
    /// It started and then failed with this error code.
    Failed(u32),
}

/// The vendor and product id in a device path, case ignored:
/// `\\?\usb#vid_0b4d&pid_112b#...` gives `(0x0b4d, 0x112b)`. A composite
/// device's interface (`...&pid_112b&mi_00#...`) gives its device's ids.
/// Only segment 1 of a path on the `usb` bus counts, as for the serial.
pub fn vid_pid_from_device_path(path: &str) -> Option<(u16, u16)> {
    let mut segments = path.split('#');
    let bus = segments.next()?;
    if !bus.to_ascii_lowercase().ends_with("usb") {
        return None;
    }
    ids_of_segment(segments.next()?)
}

/// `(vid, pid)` from a segment `vid_XXXX&pid_XXXX`, optionally followed by
/// `&...`, case ignored.
fn ids_of_segment(segment: &str) -> Option<(u16, u16)> {
    let lower = segment.to_ascii_lowercase();
    let rest = lower.strip_prefix("vid_")?;
    let (vid, rest) = hex4(rest)?;
    let rest = rest.strip_prefix("&pid_")?;
    let (pid, rest) = hex4(rest)?;
    (rest.is_empty() || rest.starts_with('&')).then_some((vid, pid))
}

/// Four hex digits at the start of `text`, and the rest.
fn hex4(text: &str) -> Option<(u16, &str)> {
    let digits = text.get(..4)?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((u16::from_str_radix(digits, 16).ok()?, &text[4..]))
}

/// The serial number in a device path: the segment after the ids, when
/// Windows put the serial number there.
///
/// Windows puts the device's instance id there. For a USB device with a
/// serial number the instance id is that serial; without one, Windows makes
/// up an id from the bus and the socket, and such made-up ids contain `&`
/// (for example `5&2c3d4e5f&0&2`). The Microsoft page on instance ids
/// (<https://learn.microsoft.com/en-us/windows-hardware/drivers/install/instance-ids>)
/// says the plug and play manager changes the bus's id when it is not unique,
/// but not how. FlatCraft choice: a segment with `&` is never taken as a
/// serial, and neither is the segment of one interface of a composite device
/// (`&mi_`). A real serial with `&` is lost that way, which only means the
/// plotter is matched by vendor, product and path.
pub fn serial_from_device_path(path: &str) -> Option<String> {
    let segments: Vec<&str> = path.split('#').collect();
    let [bus, ids, instance, .., class] = segments.as_slice() else {
        return None;
    };
    let usb = bus.to_ascii_lowercase().ends_with("usb");
    let one_interface = ids.to_ascii_lowercase().contains("&mi_");
    let made_up = instance.trim().is_empty() || instance.contains('&');
    (usb && class.starts_with('{') && ids_of_segment(ids).is_some() && !one_interface && !made_up)
        .then(|| instance.to_string())
}

/// The plotter a usbprint device path names, when it is a Silhouette (any
/// product id) or one of the HPGL cutter ids exactly. usbprint lists only
/// printer-class interfaces, so no further check is needed here. The port
/// is the whole path, as Windows gave it.
pub fn found_from_device_path(path: &str) -> Option<Found> {
    let (vid, pid) = vid_pid_from_device_path(path)?;
    let wanted = SILHOUETTE_VENDORS.contains(&vid) || HPGL_PRINTER_IDS.contains(&(vid, pid));
    wanted.then(|| Found {
        strings: Default::default(),
        vid,
        pid,
        serial: serial_from_device_path(path),
        port: path.to_string(),
    })
}

/// Whether opening `found` sends the probe of R22: only for a Silhouette.
/// An HPGL cutter never gets a byte before its job (hpgl.md section 10).
pub fn probes(found: &Found) -> bool {
    SILHOUETTE_VENDORS.contains(&found.vid)
}

/// A timeout in whole milliseconds for a Windows wait: rounded up, so a
/// short wait is never 0 (which would not wait at all), and below
/// `INFINITE` (`u32::MAX`), so it always ends.
pub fn timeout_ms(timeout: Duration) -> u32 {
    let ms = timeout.as_nanos().div_ceil(1_000_000);
    u32::try_from(ms).unwrap_or(u32::MAX).min(u32::MAX - 1)
}

/// A Windows error text as a plain clause: "Access is denied. (os error 5)"
/// becomes "Access is denied, Windows error 5". No brackets, so it reads
/// well inside the brackets of the transport's texts.
pub fn windows_detail(code: u32, message: &str) -> String {
    let message = message.trim();
    let message = message
        .strip_suffix(&format!("(os error {code})"))
        .unwrap_or(message)
        .trim_end()
        .trim_end_matches('.');
    let message = message.replace(" (", " ").replace(['(', ')'], "");
    if message.is_empty() {
        format!("Windows error {code}")
    } else {
        format!("{message}, Windows error {code}")
    }
}

/// Whether a Windows error code means the plotter is no longer there.
fn is_gone(code: u32) -> bool {
    [
        code::FILE_NOT_FOUND,
        code::PATH_NOT_FOUND,
        code::DEV_NOT_EXIST,
        code::NO_SUCH_DEVICE,
        code::DEVICE_NOT_CONNECTED,
        code::DEVICE_REMOVED,
    ]
    .contains(&code)
}

/// The link error for a failed `CreateFileW` on the plotter's path.
pub fn open_error(code: u32, detail: &str) -> LinkError {
    match code {
        code::SHARING_VIOLATION => LinkError::Busy(
            "Windows says another program or a helper in the background has the plotter open"
                .into(),
        ),
        code::ACCESS_DENIED => LinkError::Denied(format!(
            "Windows refused to open the plotter's printer port: {detail}. Quit the plotter's own app, like Silhouette Studio, and any other program that may use the plotter, then try again."
        )),
        c if is_gone(c) => LinkError::Gone,
        _ => LinkError::NothingSent(format!(
            "opening the plotter's printer port failed: {detail}"
        )),
    }
}

/// The result of an overlapped write of `len` bytes that ended as `finish`
/// with `actual` bytes counted. `detail` is the Windows text of the error.
///
/// - A write that completed with every byte counted is `Ok`.
/// - A plotter that went away is `Gone`.
/// - Everything else is `MaybePartial`, also with 0 bytes counted and also
///   when `WriteFile` failed at once: no Microsoft source says the count of
///   a cancelled or failed USB write is exact, or that a write that failed
///   at once moved nothing, so an unknown count is taken as the unsafe
///   side, as on macOS.
pub fn write_outcome(
    actual: usize,
    finish: Finish,
    len: usize,
    detail: &str,
) -> Result<(), LinkError> {
    let why = match finish {
        Finish::Done if actual >= len => return Ok(()),
        Finish::Refused(c) | Finish::Failed(c) if is_gone(c) => return Err(LinkError::Gone),
        Finish::Done => "the plotter took only part of the data".to_string(),
        Finish::TimedOut => "the plotter took no more data in time".to_string(),
        Finish::Refused(_) | Finish::Failed(_) => detail.to_string(),
    };
    if actual > 0 {
        Err(LinkError::MaybePartial(format!(
            "{why}, after {actual} of {len} bytes"
        )))
    } else {
        Err(LinkError::MaybePartial(format!(
            "{why}, and Windows cannot tell how many of the {len} bytes left"
        )))
    }
}

/// The result of an overlapped read that ended as `finish` with `actual`
/// bytes received. `detail` is the Windows text of the error.
/// Bytes that came in are kept whatever happened after them.
pub fn read_outcome(actual: usize, finish: Finish, detail: &str) -> Result<usize, LinkError> {
    match finish {
        Finish::Done => Ok(actual),
        _ if actual > 0 => Ok(actual),
        Finish::TimedOut => Err(LinkError::Timeout),
        // R25: the driver's own "no data in time".
        Finish::Refused(code::SEM_TIMEOUT) | Finish::Failed(code::SEM_TIMEOUT) => {
            Err(LinkError::Timeout)
        }
        Finish::Refused(c) | Finish::Failed(c) if is_gone(c) => Err(LinkError::Gone),
        Finish::Refused(_) | Finish::Failed(_) => Err(LinkError::NothingSent(format!(
            "reading from the plotter failed: {detail}"
        ))),
    }
}

/// Whether `candidate`, listed now, is the plotter `want` names, with
/// Windows' rule that device paths ignore case.
pub fn same_usbprint_plotter(want: &Found, candidate: &Found) -> bool {
    same_plotter_by(want, candidate, |a, b| a.eq_ignore_ascii_case(b))
}

/// The plotter the open goes on with: `want` as listed now. The open
/// lists again before it writes the probe, so a plotter missing from that
/// listing, or a listing that failed, sent nothing (`NothingSent`, not
/// `Gone`, which would keep a reset mark). A refused access stays as it is.
pub fn plotter_to_open(
    want: &Found,
    listing: Result<Vec<Found>, LinkError>,
) -> Result<Found, LinkError> {
    let gone = || {
        LinkError::NothingSent(
            "The plotter was not there any more when FlatCraft opened it.".into(),
        )
    };
    match listing {
        Ok(now) => now
            .into_iter()
            .find(|f| same_usbprint_plotter(want, f))
            .ok_or_else(gone),
        Err(e @ (LinkError::Denied(_) | LinkError::Busy(_))) => Err(e),
        Err(_) => Err(gone()),
    }
}

/// What the read loop does after one read: `Ok(Some(n))` got bytes,
/// `Ok(None)` read again, `Err` stops. `expired`: the read's deadline has
/// passed.
///
/// A read that brought nothing (an empty read, or the driver's own
/// timeout, error 121, R25) is tried again until the deadline; then it is
/// `Timeout`. Any other failure stops at once.
pub fn read_step(
    count: usize,
    finish: Finish,
    detail: &str,
    expired: bool,
) -> Result<Option<usize>, LinkError> {
    match read_outcome(count, finish, detail) {
        Ok(n) if n > 0 => Ok(Some(n)),
        Ok(_) | Err(LinkError::Timeout) if expired => Err(LinkError::Timeout),
        Ok(_) | Err(LinkError::Timeout) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The probe on open (R22): `write` is the result of writing [`PROBE`];
/// `read` reads once with `STATUS_ANSWER` and is called only when the write
/// went out. `Ok(true)`: the plotter answered, the link can read.
/// `Ok(false)`: send-only.
///
/// - A failed probe write is returned as it is (R22).
/// - Any bytes read are a reply. Only "something came" counts, not what.
/// - No bytes in time, or a read the driver fails, mean send-only: a printer
///   driver that cannot read may fail a read instead of waiting
///   (FlatCraft choice).
/// - A plotter that went away is `Gone`, not send-only.
pub fn probe(
    write: Result<(), LinkError>,
    read: impl FnOnce() -> Result<usize, LinkError>,
) -> Result<bool, LinkError> {
    write?;
    match read() {
        Ok(n) => Ok(n > 0),
        Err(LinkError::Gone) => Err(LinkError::Gone),
        Err(_) => Ok(false),
    }
}

#[cfg(windows)]
pub use sys::{UsbPrintFinder, UsbPrintLink};

/// The Windows calls. Every handle is owned by a guard that closes it, and
/// every overlapped read or write is finished (completed, or cancelled and
/// waited for) before the call that started it returns, so Windows never
/// writes into a buffer or an `OVERLAPPED` that is gone.
#[cfg(windows)]
mod sys {
    use std::collections::VecDeque;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::time::{Duration, Instant};
    use std::{io, iter, mem, ptr, slice, thread};

    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO, SP_DEVICE_INTERFACE_DATA,
        SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList,
        SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    };
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_DEV_NOT_EXIST, ERROR_DEVICE_NOT_CONNECTED, ERROR_DEVICE_REMOVED,
        ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_NO_MORE_ITEMS, ERROR_NO_SUCH_DEVICE,
        ERROR_OPERATION_ABORTED, ERROR_PATH_NOT_FOUND, ERROR_SEM_TIMEOUT, ERROR_SHARING_VIOLATION,
        GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, STATUS_PENDING,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, ReadFile, WriteFile,
    };
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResultEx, OVERLAPPED};
    use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows_sys::core::{BOOL, GUID};

    use super::super::WRITE_TIMEOUT;
    use super::super::{Finder, Found, Link, LinkError, LinkInfo, take_from};
    use super::{
        CANCEL_WAIT, Finish, MAX_WRITE, PROBE, READ_LEN, Settle, USBPRINT_INTERFACE, code,
        found_from_device_path, open_error, plotter_to_open, probe, probes, read_step, settle,
        stuck_error, timeout_ms, windows_detail, write_outcome,
    };
    use crate::driver::STATUS_ANSWER;

    // The pure mapping uses its own copies of the codes; they must match.
    const _: () = {
        assert!(code::FILE_NOT_FOUND == ERROR_FILE_NOT_FOUND);
        assert!(code::PATH_NOT_FOUND == ERROR_PATH_NOT_FOUND);
        assert!(code::ACCESS_DENIED == ERROR_ACCESS_DENIED);
        assert!(code::SHARING_VIOLATION == ERROR_SHARING_VIOLATION);
        assert!(code::DEV_NOT_EXIST == ERROR_DEV_NOT_EXIST);
        assert!(code::NO_SUCH_DEVICE == ERROR_NO_SUCH_DEVICE);
        assert!(code::OPERATION_ABORTED == ERROR_OPERATION_ABORTED);
        assert!(code::IO_PENDING == ERROR_IO_PENDING);
        assert!(code::DEVICE_NOT_CONNECTED == ERROR_DEVICE_NOT_CONNECTED);
        assert!(code::DEVICE_REMOVED == ERROR_DEVICE_REMOVED);
        assert!(code::SEM_TIMEOUT == ERROR_SEM_TIMEOUT);
        assert!(code::WAIT_TIMEOUT == WAIT_TIMEOUT);
    };

    const USBPRINT: GUID = GUID::from_u128(USBPRINT_INTERFACE);

    /// How long to wait before reading again after a read that completed
    /// with nothing, so a driver that does not wait for data is not asked
    /// in a tight loop.
    const EMPTY_READ_PAUSE: Duration = Duration::from_millis(10);

    fn last_error() -> u32 {
        // SAFETY: GetLastError only reads the calling thread's last error.
        unsafe { GetLastError() }
    }

    /// The Windows text for an error code, as a plain clause.
    fn detail_of(code: u32) -> String {
        windows_detail(code, &io::Error::from_raw_os_error(code as i32).to_string())
    }

    fn detail_for(finish: Finish) -> String {
        match finish {
            Finish::Refused(c) | Finish::Failed(c) => detail_of(c),
            Finish::Done | Finish::TimedOut => String::new(),
        }
    }

    /// A SetupDi device information set, destroyed on drop.
    struct DevInfo(HDEVINFO);

    impl Drop for DevInfo {
        fn drop(&mut self) {
            // SAFETY: self.0 is a set SetupDiGetClassDevsW returned and that
            // is destroyed only here, once.
            unsafe { SetupDiDestroyDeviceInfoList(self.0) };
        }
    }

    /// The device paths of every usbprint interface that is present. A
    /// listing that fails is an error, not an empty list.
    fn interface_paths() -> Result<Vec<String>, LinkError> {
        // SAFETY: the GUID lives in a constant; a null enumerator and a null
        // window are allowed.
        let set = unsafe {
            SetupDiGetClassDevsW(
                &USBPRINT,
                ptr::null(),
                ptr::null_mut(),
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
        };
        if set == INVALID_HANDLE_VALUE as HDEVINFO {
            return Err(LinkError::NothingSent(detail_of(last_error())));
        }
        let set = DevInfo(set);
        let mut paths = Vec::new();
        for index in 0u32.. {
            let mut data = SP_DEVICE_INTERFACE_DATA {
                cbSize: mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            // SAFETY: the set is open, `data` is a local with its cbSize set,
            // and a null device info data means "every device of the set".
            let ok = unsafe {
                SetupDiEnumDeviceInterfaces(set.0, ptr::null(), &USBPRINT, index, &mut data)
            };
            if ok == 0 {
                // ERROR_NO_MORE_ITEMS ends the list; any other error is a
                // failed listing.
                let e = last_error();
                if e == ERROR_NO_MORE_ITEMS {
                    break;
                }
                return Err(LinkError::NothingSent(detail_of(e)));
            }
            if let Some(path) = interface_path(&set, &data) {
                paths.push(path);
            }
        }
        Ok(paths)
    }

    /// The device path of one interface: ask for the size, then for the
    /// detail into a buffer of that size.
    fn interface_path(set: &DevInfo, data: &SP_DEVICE_INTERFACE_DATA) -> Option<String> {
        let mut size = 0u32;
        // SAFETY: a null detail with size 0 only asks for the size; the call
        // fails with ERROR_INSUFFICIENT_BUFFER and fills `size`.
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set.0,
                data,
                ptr::null_mut(),
                0,
                &mut size,
                ptr::null_mut(),
            )
        };
        let header = mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        let bytes = size as usize;
        if bytes < header {
            return None;
        }
        // u64 so the buffer is aligned for the detail struct (align 4 or 1).
        let mut buf = vec![0u64; bytes.div_ceil(8)];
        let detail = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        // SAFETY: the buffer holds at least `header` bytes and is aligned for
        // the struct. cbSize is the size of the fixed part, not of the
        // buffer, as SetupDi requires. write_unaligned because the struct is
        // packed on 32-bit x86.
        unsafe {
            ptr::addr_of_mut!((*detail).cbSize).write_unaligned(header as u32);
        }
        // SAFETY: `detail` points to `size` writable bytes (the buffer is at
        // least that long).
        let ok = unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set.0,
                data,
                detail,
                size,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        let offset = mem::offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath);
        let units = (buf.len() * 8 - offset) / 2;
        // SAFETY: the u16s from `offset` to the end of the buffer lie inside
        // it, are initialized (zeroed, then written by SetupDi) and are
        // 2-aligned (the buffer is 8-aligned, the offset is 4).
        let wide = unsafe {
            slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(offset).cast::<u16>(), units)
        };
        let end = wide.iter().position(|&c| c == 0)?;
        Some(String::from_utf16_lossy(&wide[..end]))
    }

    /// Runs one overlapped read or write that `start` begins with the
    /// `OVERLAPPED` it is given, and returns the bytes counted and how it
    /// settled.
    ///
    /// Every wait is bounded. When the time is up, the operation is
    /// cancelled with CancelIoEx and waited for once more, at most
    /// [`CANCEL_WAIT`] (R24):
    /// - `Settle::Ended`: Windows is done with the operation, so it no
    ///   longer uses the `OVERLAPPED` or the buffer `start` passed.
    /// - `Settle::Stuck`: Windows may still write into both. `run` leaks the
    ///   `OVERLAPPED` on purpose, and the caller must leak the buffer and
    ///   never use the link again.
    ///
    /// One manual-reset event serves every operation of the link and is
    /// never reset here: ReadFile and WriteFile set the `OVERLAPPED`'s
    /// hEvent to nonsignaled when they start an operation (Microsoft's
    /// WriteFile page, "Synchronization and File Position"), so a signal
    /// left from the operation before cannot end this wait early.
    fn run(
        file: HANDLE,
        event: HANDLE,
        timeout: Duration,
        start: impl FnOnce(*mut OVERLAPPED) -> BOOL,
    ) -> (usize, Settle) {
        // On the heap, so it can outlive this call if the driver never lets
        // go of it. One raw pointer is used for every call, so no Rust
        // reference to it exists while Windows may write into it.
        let ov = Box::into_raw(Box::new(OVERLAPPED {
            hEvent: event,
            ..Default::default()
        }));
        if start(ov) == 0 {
            let code = last_error();
            if code != ERROR_IO_PENDING {
                // Not started, so nothing is pending.
                // SAFETY: `ov` came from Box::into_raw above and Windows does
                // not hold it: the operation never started.
                drop(unsafe { Box::from_raw(ov) });
                return (0, Settle::Ended(Finish::Refused(code)));
            }
        }
        // SAFETY: the event handle is open for the life of the link. The
        // start call above reset it, so only this operation can signal it.
        let waited = unsafe { WaitForSingleObject(event, timeout_ms(timeout)) };
        let cancelled = waited != WAIT_OBJECT_0;
        if cancelled {
            // SAFETY: the file is open and `ov` names the operation started
            // above. If it finished meanwhile, this fails with ERROR_NOT_FOUND
            // and the wait below returns at once.
            unsafe { CancelIoEx(file, ov) };
        }
        let mut count = 0u32;
        // SAFETY: `ov` is the live OVERLAPPED of this operation; the wait
        // is bounded and not alertable.
        let ok = unsafe { GetOverlappedResultEx(file, ov, &mut count, timeout_ms(CANCEL_WAIT), 0) };
        let error = if ok == 0 { last_error() } else { 0 };
        // HasOverlappedIoCompleted: the operation is done once Internal is
        // no longer STATUS_PENDING. Read volatile, as Windows writes it.
        // SAFETY: `ov` points to the live, aligned OVERLAPPED from above.
        let internal = unsafe { ptr::read_volatile(ptr::addr_of!((*ov).Internal)) };
        let pending = internal == STATUS_PENDING as usize;
        let settled = settle(ok != 0, error, cancelled, pending);
        if settled == Settle::Stuck {
            // Leaked on purpose (R24): the driver did not end the operation,
            // so Windows may still write into this OVERLAPPED. Freeing it
            // would let that write land in memory Rust has given away.
            return (0, Settle::Stuck);
        }
        // SAFETY: the operation has ended (Internal is no longer pending),
        // so Windows no longer uses `ov`, which came from Box::into_raw.
        drop(unsafe { Box::from_raw(ov) });
        (count as usize, settled)
    }

    /// Finds Silhouette plotters and the printer-class HPGL cutters behind
    /// the usbprint driver and opens them.
    pub struct UsbPrintFinder;

    impl Finder for UsbPrintFinder {
        /// Every usbprint device of a Silhouette vendor, every product id,
        /// and the HPGL cutter ids.
        fn find(&self) -> Vec<Found> {
            self.try_find().unwrap_or_default()
        }

        fn try_find(&self) -> Result<Vec<Found>, LinkError> {
            Ok(interface_paths()?
                .iter()
                .filter_map(|p| found_from_device_path(p))
                .collect())
        }

        /// Opens the plotter only when it is still the same one on the same
        /// path, case ignored as Windows does. Opening a Silhouette sends the
        /// probe of R22, nothing else; an HPGL cutter gets nothing.
        fn open(&self, found: &Found) -> Result<Box<dyn Link>, LinkError> {
            // Nothing is written yet: a missing plotter sent nothing.
            let now = plotter_to_open(found, self.try_find())?;
            Ok(Box::new(UsbPrintLink::open(&now)?))
        }

        /// The open of a Silhouette sends the probe of R22.
        fn open_writes(&self, found: &Found) -> bool {
            probes(found)
        }

        /// The probe decides at the open whether a Silhouette's replies can
        /// be read; an HPGL cutter is always send-only.
        fn may_be_send_only(&self) -> bool {
            true
        }
    }

    /// An open plotter behind the usbprint driver.
    pub struct UsbPrintLink {
        file: OwnedHandle,
        /// The manual-reset event every overlapped operation signals.
        /// `None` once an operation got stuck (R24): the link is broken and
        /// every call answers `Gone`. The event is then leaked with the
        /// operation, as Windows may still signal it.
        event: Option<OwnedHandle>,
        /// Where the driver puts what it reads; heap memory, so it does not
        /// move while a read is pending.
        read_buf: Vec<u8>,
        /// Bytes read from the plotter that the caller has not taken yet.
        stash: VecDeque<u8>,
        info: LinkInfo,
    }

    impl UsbPrintLink {
        /// Opens the path for reading and writing, not shared, overlapped,
        /// then, for a Silhouette only, probes whether the plotter's replies
        /// can be read (R22). An HPGL cutter gets no byte: it is send-only.
        fn open(found: &Found) -> Result<UsbPrintLink, LinkError> {
            let path: Vec<u16> = found.port.encode_utf16().chain(iter::once(0)).collect();
            // SAFETY: `path` is NUL-terminated and lives across the call;
            // null security attributes and a null template are allowed.
            let raw = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_NONE,
                    ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    ptr::null_mut(),
                )
            };
            if raw == INVALID_HANDLE_VALUE {
                let code = last_error();
                return Err(open_error(code, &detail_of(code)));
            }
            // SAFETY: `raw` is a valid handle that nothing else owns.
            let file = unsafe { OwnedHandle::from_raw_handle(raw) };
            // SAFETY: default security, manual reset, not signalled, no name.
            let raw = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
            if raw.is_null() {
                return Err(LinkError::NothingSent(format!(
                    "Windows could not prepare the plotter's port: {}",
                    detail_of(last_error())
                )));
            }
            // SAFETY: `raw` is a valid event handle that nothing else owns.
            let event = unsafe { OwnedHandle::from_raw_handle(raw) };
            let mut link = UsbPrintLink {
                file,
                event: Some(event),
                read_buf: vec![0; READ_LEN],
                stash: VecDeque::new(),
                info: LinkInfo {
                    vid: found.vid,
                    pid: found.pid,
                    serial: found.serial.clone(),
                    can_read: false,
                    max_write: MAX_WRITE,
                },
            };
            if !probes(found) {
                return Ok(link);
            }
            let sent = link.write(PROBE, WRITE_TIMEOUT);
            let mut scratch = [0u8; 64];
            link.info.can_read = probe(sent, || link.read(&mut scratch, STATUS_ANSWER))?;
            // The reply is not needed: the transport drains before it asks.
            link.stash.clear();
            Ok(link)
        }
    }

    impl UsbPrintLink {
        /// The event, or `Gone` when an earlier operation got stuck.
        fn event(&self) -> Result<HANDLE, LinkError> {
            self.event
                .as_ref()
                .map(|e| e.as_raw_handle())
                .ok_or(LinkError::Gone)
        }

        /// Marks the link broken after a stuck operation (R24).
        fn break_link(&mut self) {
            mem::forget(self.event.take());
        }
    }

    impl Link for UsbPrintLink {
        fn write(&mut self, bytes: &[u8], timeout: Duration) -> Result<(), LinkError> {
            // A broken link answers Gone to everything, first (R24).
            let event = self.event()?;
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
            let file = self.file.as_raw_handle();
            // A copy the link owns, so it can be leaked if the write gets
            // stuck; the caller's slice cannot be.
            let data: Box<[u8]> = bytes.into();
            let source = data.as_ptr();
            let len = data.len() as u32;
            let (count, settled) = run(file, event, timeout, |overlapped| {
                // SAFETY: `data` lives until `run` returned Ended, or is
                // leaked when it returns Stuck, so Windows never reads freed
                // memory. The count comes from GetOverlappedResultEx, so
                // lpNumberOfBytesWritten is null as overlapped I/O requires.
                unsafe { WriteFile(file, source, len, ptr::null_mut(), overlapped) }
            });
            match settled {
                Settle::Ended(finish) => {
                    write_outcome(count, finish, data.len(), &detail_for(finish))
                }
                Settle::Stuck => {
                    // Leaked on purpose (R24): Windows may still read it.
                    Box::leak(data);
                    self.break_link();
                    Err(stuck_error(true, bytes.len()))
                }
            }
        }

        /// Reads what the plotter sent, waiting up to `timeout`. A read the
        /// driver completes with nothing, or ends with its own timeout
        /// (error 121), is tried again until the time is up; then it is a
        /// `Timeout` (`read_step`).
        fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, LinkError> {
            let event = self.event()?;
            if self.stash.is_empty() {
                // A timeout too long for a clock reading has no deadline.
                let deadline = Instant::now().checked_add(timeout);
                let file = self.file.as_raw_handle();
                loop {
                    let left =
                        deadline.map_or(timeout, |d| d.saturating_duration_since(Instant::now()));
                    let target = self.read_buf.as_mut_ptr();
                    let len = self.read_buf.len() as u32;
                    let (count, settled) = run(file, event, left, |overlapped| {
                        // SAFETY: `read_buf` is owned by the link and not
                        // touched until `run` returns; it stays alive after
                        // Ended, and is leaked after Stuck, so Windows never
                        // writes into freed memory. The count comes from
                        // GetOverlappedResultEx, so lpNumberOfBytesRead is null.
                        unsafe { ReadFile(file, target, len, ptr::null_mut(), overlapped) }
                    });
                    let finish = match settled {
                        Settle::Ended(finish) => finish,
                        Settle::Stuck => {
                            // Leaked on purpose (R24): Windows may still
                            // write into it.
                            mem::forget(mem::take(&mut self.read_buf));
                            self.break_link();
                            return Err(stuck_error(false, 0));
                        }
                    };
                    let expired = deadline.is_some_and(|d| Instant::now() >= d);
                    if let Some(n) = read_step(count, finish, &detail_for(finish), expired)? {
                        self.stash.extend(&self.read_buf[..n]);
                        break;
                    }
                    thread::sleep(EMPTY_READ_PAUSE.min(left));
                }
            }
            Ok(take_from(&mut self.stash, buf))
        }

        fn info(&self) -> &LinkInfo {
            &self.info
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAMEO2: &str = r"\\?\usb#vid_0b4d&pid_112b#A1B2C3#{28d78fad-5a12-11d1-ae5b-0000f803a8c2}";

    #[test]
    fn a_non_usb_path_with_ids_is_no_silhouette() {
        assert_eq!(
            found_from_device_path(r"\\?\hid#vid_0b4d&pid_112b#x#{guid}"),
            None
        );
        assert_eq!(
            found_from_device_path(r"\\?\usb#x#vid_0b4d&pid_112b#{guid}"),
            None
        );
    }

    #[test]
    fn a_plotter_missing_before_the_probe_is_nothing_sent() {
        // The open lists again before it writes the probe: a plotter that is
        // not there, or a listing that failed, sent nothing.
        let want = found_from_device_path(CAMEO2).unwrap();
        let upper = found_from_device_path(&CAMEO2.to_ascii_uppercase()).unwrap();
        assert_eq!(plotter_to_open(&want, Ok(vec![upper.clone()])), Ok(upper));
        assert!(matches!(
            plotter_to_open(&want, Ok(Vec::new())),
            Err(LinkError::NothingSent(_))
        ));
        assert!(matches!(
            plotter_to_open(&want, Err(LinkError::Gone)),
            Err(LinkError::NothingSent(_))
        ));
        assert!(matches!(
            plotter_to_open(&want, Err(LinkError::Denied("no".into()))),
            Err(LinkError::Denied(_))
        ));
    }

    #[test]
    fn usbprint_paths_and_serials_ignore_case() {
        let want = found_from_device_path(CAMEO2).unwrap();
        let upper = found_from_device_path(&CAMEO2.to_ascii_uppercase()).unwrap();
        assert!(same_usbprint_plotter(&want, &upper));
        let lower = found_from_device_path(&CAMEO2.to_ascii_lowercase()).unwrap();
        assert!(same_usbprint_plotter(&want, &lower));
        // Still a different plotter when the path or serial really differs.
        let other = found_from_device_path(
            r"\\?\usb#vid_0b4d&pid_112b#ZZ9#{28d78fad-5a12-11d1-ae5b-0000f803a8c2}",
        )
        .unwrap();
        assert!(!same_usbprint_plotter(&want, &other));
        let mut other_pid = want.clone();
        other_pid.pid = 0x1121;
        assert!(!same_usbprint_plotter(&want, &other_pid));
        let mut no_serial = want.clone();
        no_serial.serial = None;
        assert!(!same_usbprint_plotter(&want, &no_serial));
        assert!(same_usbprint_plotter(&no_serial, &want));
        // The macOS and Linux rule keeps its case.
        assert!(!super::super::same_plotter(&want, &upper));
    }

    #[test]
    fn the_read_loop_goes_round_until_its_deadline() {
        // Bytes end the loop.
        assert_eq!(read_step(3, Finish::Done, "", false), Ok(Some(3)));
        assert_eq!(read_step(3, Finish::TimedOut, "", true), Ok(Some(3)));
        // Nothing yet, time left: read again. Error 121 is "nothing" (R25).
        assert_eq!(read_step(0, Finish::Done, "", false), Ok(None));
        assert_eq!(
            read_step(0, Finish::Failed(code::SEM_TIMEOUT), "x", false),
            Ok(None)
        );
        assert_eq!(
            read_step(0, Finish::Refused(code::SEM_TIMEOUT), "x", false),
            Ok(None)
        );
        // Nothing and the time is up: Timeout.
        assert_eq!(
            read_step(0, Finish::Done, "", true),
            Err(LinkError::Timeout)
        );
        assert_eq!(
            read_step(0, Finish::Failed(code::SEM_TIMEOUT), "x", true),
            Err(LinkError::Timeout)
        );
        assert_eq!(
            read_step(0, Finish::TimedOut, "", true),
            Err(LinkError::Timeout)
        );
        // Real failures stop at once.
        assert_eq!(
            read_step(0, Finish::Failed(code::DEVICE_REMOVED), "", false),
            Err(LinkError::Gone)
        );
        let e = read_step(0, Finish::Failed(31), "x", false).unwrap_err();
        assert!(matches!(e, LinkError::NothingSent(_)), "{e:?}");
    }

    #[test]
    fn the_ids_come_from_the_device_path() {
        assert_eq!(vid_pid_from_device_path(CAMEO2), Some((0x0b4d, 0x112b)));
        // Case is ignored.
        assert_eq!(
            vid_pid_from_device_path(
                r"\\?\USB#VID_0B4D&PID_112B#A1B2C3#{28D78FAD-5A12-11D1-AE5B-0000F803A8C2}"
            ),
            Some((0x0b4d, 0x112b))
        );
        assert_eq!(
            vid_pid_from_device_path(r"\\?\usb#vid_3844&pid_0001#7&1a2b3c&0&1#{guid}"),
            Some((0x3844, 0x0001))
        );
        // One interface of a composite device.
        assert_eq!(
            vid_pid_from_device_path(r"\\?\usb#vid_0b4d&pid_1137&mi_00#7&1a2b&0&0000#{guid}"),
            Some((0x0b4d, 0x1137))
        );
        for bad in [
            "",
            r"\\?\usb#vid_0b4d#x#{guid}",
            r"\\?\usb#vid_0b4&pid_112b#x#{guid}",
            r"\\?\usb#vid_0b4dd&pid_112b#x#{guid}",
            r"\\?\usb#vid_0b4d&pid_112g#x#{guid}",
            r"\\?\usb#vid_0b4d&pid_112b5#x#{guid}",
            r"\\?\usb#pid_112b&vid_0b4d#x#{guid}",
            r"\\?\hid#something#x#{guid}",
            // Ids only count in segment 1 of a usb path.
            r"\\?\hid#vid_0b4d&pid_112b#x#{guid}",
            r"\\?\usb#junk#vid_0b4d&pid_112b#{guid}",
        ] {
            assert_eq!(vid_pid_from_device_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_serial_comes_from_the_device_path() {
        assert_eq!(serial_from_device_path(CAMEO2), Some("A1B2C3".into()));
        assert_eq!(
            serial_from_device_path(r"\\?\USB#VID_0B4D&PID_112B#xy12#{guid}"),
            Some("xy12".into()),
            "the serial keeps its case"
        );
        // An id Windows made up is not a serial.
        assert_eq!(
            serial_from_device_path(r"\\?\usb#vid_0b4d&pid_112b#5&2c3d4e5f&0&2#{guid}"),
            None
        );
        // One interface of a composite device carries no serial.
        assert_eq!(
            serial_from_device_path(r"\\?\usb#vid_0b4d&pid_1137&mi_00#ABC#{guid}"),
            None
        );
        for bad in [
            "",
            r"\\?\usb#vid_0b4d&pid_112b##{guid}",
            r"\\?\usb#vid_0b4d&pid_112b# #{guid}",
            r"\\?\usb#vid_0b4d&pid_112b#A1",
            r"\\?\hid#vid_0b4d&pid_112b#A1#{guid}",
            r"\\?\usb#vid_0b4d#A1#{guid}",
        ] {
            assert_eq!(serial_from_device_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_silhouette_path_becomes_a_found_plotter() {
        assert_eq!(
            found_from_device_path(CAMEO2),
            Some(Found {
                strings: Default::default(),
                vid: 0x0b4d,
                pid: 0x112b,
                serial: Some("A1B2C3".into()),
                port: CAMEO2.into(),
            })
        );
        // Every product id of a Silhouette vendor.
        let alpha = r"\\?\usb#vid_3844&pid_7777#6&1&0&3#{guid}";
        assert_eq!(
            found_from_device_path(alpha),
            Some(Found {
                strings: Default::default(),
                vid: 0x3844,
                pid: 0x7777,
                serial: None,
                port: alpha.into(),
            })
        );
        // Another vendor's printer is left out, and so is a path without ids.
        assert_eq!(
            found_from_device_path(r"\\?\usb#vid_04b8&pid_0005#X#{guid}"),
            None
        );
        assert_eq!(found_from_device_path(r"\\?\usb#junk#X#{guid}"), None);
    }

    #[test]
    fn an_hpgl_cutter_path_becomes_a_found_plotter() {
        let path = r"\\?\usb#vid_0483&pid_5750#STM3210#{28d78fad-5a12-11d1-ae5b-0000f803a8c2}";
        assert_eq!(
            found_from_device_path(path),
            Some(Found {
                strings: Default::default(),
                vid: 0x0483,
                pid: 0x5750,
                serial: Some("STM3210".into()),
                port: path.into(),
            })
        );
        let mk2 = r"\\?\usb#vid_7447&pid_5419#X1#{28d78fad-5a12-11d1-ae5b-0000f803a8c2}";
        let f = found_from_device_path(mk2).expect("7447:5419 is found");
        assert_eq!((f.vid, f.pid), (0x7447, 0x5419));
        // Only the exact ids, never the whole vendor.
        for other in [
            r"\\?\usb#vid_0483&pid_5740#X#{guid}",
            r"\\?\usb#vid_0483&pid_1234#X#{guid}",
            r"\\?\usb#vid_7447&pid_0001#X#{guid}",
        ] {
            assert_eq!(found_from_device_path(other), None, "{other}");
        }
    }

    #[test]
    fn the_open_probe_runs_for_silhouettes_only() {
        let at = |vid, pid| Found {
            vid,
            pid,
            ..Found::default()
        };
        assert!(probes(&at(0x0b4d, 0x112b)));
        assert!(probes(&at(0x3844, 0x0001)));
        assert!(!probes(&at(0x0483, 0x5750)));
        assert!(!probes(&at(0x7447, 0x5419)));
    }

    #[test]
    fn a_timeout_becomes_whole_milliseconds() {
        assert_eq!(timeout_ms(Duration::from_secs(30)), 30_000);
        assert_eq!(timeout_ms(Duration::from_millis(20)), 20);
        assert_eq!(timeout_ms(Duration::from_micros(1)), 1, "rounded up");
        assert_eq!(timeout_ms(Duration::from_micros(20_001)), 21);
        assert_eq!(timeout_ms(Duration::ZERO), 0);
        assert_eq!(
            timeout_ms(Duration::from_secs(u64::MAX)),
            u32::MAX - 1,
            "never INFINITE"
        );
    }

    #[test]
    fn a_windows_text_becomes_a_plain_clause() {
        assert_eq!(
            windows_detail(5, "Access is denied. (os error 5)"),
            "Access is denied, Windows error 5"
        );
        assert_eq!(
            windows_detail(
                31,
                "A device attached to the system is not functioning.\r\n"
            ),
            "A device attached to the system is not functioning, Windows error 31"
        );
        assert_eq!(windows_detail(1234, ""), "Windows error 1234");
        assert_eq!(windows_detail(7, "odd (text)"), "odd text, Windows error 7");
    }

    #[test]
    fn a_failed_open_maps_to_the_link_error() {
        let e = open_error(
            code::SHARING_VIOLATION,
            "sharing violation, Windows error 32",
        );
        let LinkError::Busy(d) = &e else {
            panic!("{e:?}");
        };
        assert!(!d.contains('('), "no brackets in brackets: {e}");
        let own = LinkError::Busy(String::new()).to_string();
        assert_eq!(
            e.to_string().matches('(').count(),
            own.matches('(').count() + 1,
            "one pair for the detail: {e}"
        );
        // Not only Silhouette plotters come here: the full text names "the
        // plotter's own app (like Silhouette Studio)" once, from the Busy
        // text itself, and the Windows detail names no vendor's app.
        assert!(!d.contains("Silhouette"), "{d}");
        // The detail makes sense on its own, and the full text names the
        // plotter's own app once: the Busy text does.
        assert!(d.contains("another program or a helper"), "{d}");
        assert!(!d.contains("own app"), "{d}");
        assert_eq!(e.to_string().matches("own app").count(), 1, "{e}");
        assert_eq!(e.to_string().matches("Silhouette Studio").count(), 1, "{e}");
        assert!(
            e.to_string()
                .contains("the plotter's own app (like Silhouette Studio)")
        );
        let e = open_error(code::ACCESS_DENIED, "Access is denied, Windows error 5");
        assert!(matches!(e, LinkError::Denied(_)), "{e:?}");
        let text = e.to_string();
        assert!(
            text.contains("Quit the plotter's own app, like Silhouette Studio, and"),
            "{text}"
        );
        assert_eq!(text.matches("Silhouette Studio").count(), 1, "{text}");
        assert!(!text.contains('('), "no brackets: {text}");
        // The Windows detail is a sentence of its own.
        assert!(
            text.contains(
                "Windows refused to open the plotter's printer port: Access is denied, Windows error 5. "
            ),
            "{text}"
        );
        assert!(!text.contains('\u{2014}'), "{text}");
        for c in [
            code::FILE_NOT_FOUND,
            code::PATH_NOT_FOUND,
            code::DEV_NOT_EXIST,
            code::NO_SUCH_DEVICE,
            code::DEVICE_NOT_CONNECTED,
            code::DEVICE_REMOVED,
        ] {
            assert_eq!(open_error(c, "x"), LinkError::Gone, "{c}");
        }
        let e = open_error(31, "A device is not functioning, Windows error 31");
        assert!(matches!(e, LinkError::NothingSent(_)), "{e:?}");
        assert!(e.detail().contains("Windows error 31"), "{e:?}");
        for e in [
            open_error(code::SHARING_VIOLATION, "d"),
            open_error(code::ACCESS_DENIED, "d"),
            open_error(31, "d"),
        ] {
            let text = e.to_string();
            assert!(!text.contains('\u{2014}'), "no em-dash: {text}");
            assert!(!e.detail().contains('('), "plain clause: {e:?}");
        }
    }

    #[test]
    fn a_write_that_went_out_whole_is_ok() {
        assert_eq!(write_outcome(9, Finish::Done, 9, ""), Ok(()));
        // A write that completed while it was being cancelled still counts.
        assert_eq!(write_outcome(2, Finish::Done, 2, ""), Ok(()));
    }

    #[test]
    fn a_timed_out_write_is_maybe_partial() {
        let e = write_outcome(64, Finish::TimedOut, 4096, "").unwrap_err();
        assert!(matches!(e, LinkError::MaybePartial(_)), "{e:?}");
        assert!(e.detail().contains("64 of 4096"), "{e}");
        // No Microsoft source says the count of a cancelled write is exact,
        // so 0 counted may still hide bytes that left.
        let e = write_outcome(0, Finish::TimedOut, 4096, "").unwrap_err();
        assert!(matches!(e, LinkError::MaybePartial(_)), "{e:?}");
        assert!(e.detail().contains("cannot tell"), "{e}");
        // A write that started and failed is never taken as nothing sent.
        let e = write_outcome(0, Finish::Failed(31), 9, "it broke, Windows error 31").unwrap_err();
        assert!(matches!(e, LinkError::MaybePartial(_)), "{e:?}");
        assert!(e.detail().contains("Windows error 31"), "{e}");
        let e = write_outcome(3, Finish::Failed(31), 9, "it broke").unwrap_err();
        assert!(e.detail().contains("3 of 9"), "{e}");
        // A short success is never complete.
        let e = write_outcome(5, Finish::Done, 9, "").unwrap_err();
        assert!(matches!(e, LinkError::MaybePartial(_)), "{e:?}");
        let e = write_outcome(0, Finish::Done, 9, "").unwrap_err();
        assert!(matches!(e, LinkError::MaybePartial(_)), "{e:?}");
    }

    #[test]
    fn a_write_windows_refused_at_once_may_still_be_partial() {
        // A write that failed at once says nothing sure about the bytes, so
        // it is never taken as nothing sent.
        let e = write_outcome(
            0,
            Finish::Refused(87),
            9,
            "The parameter is incorrect, Windows error 87",
        )
        .unwrap_err();
        assert!(matches!(e, LinkError::MaybePartial(_)), "{e:?}");
        assert!(e.detail().contains("Windows error 87"), "{e}");
        assert!(e.detail().contains("cannot tell"), "{e}");
    }

    #[test]
    fn a_write_to_a_plotter_that_went_away_is_gone() {
        for c in [
            code::DEVICE_NOT_CONNECTED,
            code::DEV_NOT_EXIST,
            code::NO_SUCH_DEVICE,
            code::DEVICE_REMOVED,
            code::FILE_NOT_FOUND,
        ] {
            assert_eq!(
                write_outcome(0, Finish::Failed(c), 9, ""),
                Err(LinkError::Gone)
            );
            assert_eq!(
                write_outcome(4, Finish::Failed(c), 9, ""),
                Err(LinkError::Gone)
            );
            assert_eq!(
                write_outcome(0, Finish::Refused(c), 9, ""),
                Err(LinkError::Gone)
            );
        }
    }

    #[test]
    fn a_read_maps_timeouts_and_keeps_early_bytes() {
        assert_eq!(read_outcome(2, Finish::Done, ""), Ok(2));
        assert_eq!(read_outcome(0, Finish::Done, ""), Ok(0));
        assert_eq!(
            read_outcome(0, Finish::TimedOut, ""),
            Err(LinkError::Timeout)
        );
        // Bytes that came before the time ran out are a reply.
        assert_eq!(read_outcome(3, Finish::TimedOut, ""), Ok(3));
        assert_eq!(read_outcome(3, Finish::Failed(31), "x"), Ok(3));
        for c in [code::DEVICE_NOT_CONNECTED, code::DEVICE_REMOVED] {
            assert_eq!(read_outcome(0, Finish::Failed(c), ""), Err(LinkError::Gone));
            assert_eq!(
                read_outcome(0, Finish::Refused(c), ""),
                Err(LinkError::Gone)
            );
        }
        let e = read_outcome(0, Finish::Failed(31), "it broke, Windows error 31").unwrap_err();
        assert!(matches!(e, LinkError::NothingSent(_)), "{e:?}");
        assert!(e.detail().contains("Windows error 31"), "{e:?}");
        let e =
            read_outcome(0, Finish::Refused(1), "Incorrect function, Windows error 1").unwrap_err();
        assert!(matches!(e, LinkError::NothingSent(_)), "{e:?}");
    }

    #[test]
    fn a_read_the_driver_ended_with_a_semaphore_timeout_is_a_timeout() {
        // R25: ERROR_SEM_TIMEOUT (121) on a read is "no answer in time".
        assert_eq!(
            read_outcome(0, Finish::Failed(code::SEM_TIMEOUT), "x"),
            Err(LinkError::Timeout)
        );
        assert_eq!(
            read_outcome(0, Finish::Refused(code::SEM_TIMEOUT), "x"),
            Err(LinkError::Timeout)
        );
        // Bytes that came before it are still a reply.
        assert_eq!(
            read_outcome(2, Finish::Failed(code::SEM_TIMEOUT), "x"),
            Ok(2)
        );
    }

    #[test]
    fn an_operation_that_ended_is_settled() {
        assert_eq!(settle(true, 0, false, false), Settle::Ended(Finish::Done));
        // The cancel came too late: it completed normally.
        assert_eq!(settle(true, 0, true, false), Settle::Ended(Finish::Done));
        assert_eq!(
            settle(false, code::OPERATION_ABORTED, true, false),
            Settle::Ended(Finish::TimedOut)
        );
        // Aborted without a cancel of ours is a failure.
        assert_eq!(
            settle(false, code::OPERATION_ABORTED, false, false),
            Settle::Ended(Finish::Failed(code::OPERATION_ABORTED))
        );
        assert_eq!(
            settle(false, 31, true, false),
            Settle::Ended(Finish::Failed(31))
        );
    }

    #[test]
    fn an_operation_that_did_not_end_after_its_cancel_is_stuck() {
        // R24: the bounded wait ran out.
        assert_eq!(settle(false, code::WAIT_TIMEOUT, true, true), Settle::Stuck);
        assert_eq!(
            settle(false, code::WAIT_TIMEOUT, true, false),
            Settle::Stuck
        );
        assert_eq!(
            settle(false, code::WAIT_TIMEOUT, false, true),
            Settle::Stuck
        );
        // Whatever the wait said, an OVERLAPPED still pending is in use.
        assert_eq!(settle(false, 31, true, true), Settle::Stuck);
        assert_eq!(settle(true, 0, true, true), Settle::Stuck);
    }

    #[test]
    fn a_stuck_write_may_be_partial_and_a_stuck_read_is_gone() {
        let e = stuck_error(true, 4096);
        assert!(matches!(e, LinkError::MaybePartial(_)), "{e:?}");
        assert!(e.detail().contains("4096"), "{e}");
        assert!(!e.detail().contains('('), "plain clause: {e}");
        assert!(!e.to_string().contains('\u{2014}'), "no em-dash: {e}");
        assert_eq!(stuck_error(false, 4096), LinkError::Gone);
    }

    #[test]
    fn the_probe_reads_only_after_its_write_went_out() {
        for e in [
            LinkError::NothingSent("n".into()),
            LinkError::MaybePartial("m".into()),
            LinkError::Gone,
            LinkError::Busy("b".into()),
            LinkError::Denied("d".into()),
        ] {
            let mut read = false;
            assert_eq!(
                probe(Err(e.clone()), || {
                    read = true;
                    Ok(1)
                }),
                Err(e)
            );
            assert!(!read, "no read after a failed probe write");
        }
    }

    #[test]
    fn any_reply_to_the_probe_means_the_link_can_read() {
        assert_eq!(probe(Ok(()), || Ok(1)), Ok(true));
        assert_eq!(probe(Ok(()), || Ok(2)), Ok(true));
    }

    #[test]
    fn no_reply_to_the_probe_means_send_only() {
        assert_eq!(probe(Ok(()), || Err(LinkError::Timeout)), Ok(false));
        assert_eq!(probe(Ok(()), || Ok(0)), Ok(false));
        // A driver that cannot read fails the read instead of waiting.
        assert_eq!(
            probe(Ok(()), || Err(LinkError::NothingSent(
                "Incorrect function".into()
            ))),
            Ok(false)
        );
        // A plotter that went away is gone, not send-only.
        assert_eq!(probe(Ok(()), || Err(LinkError::Gone)), Err(LinkError::Gone));
    }

    #[test]
    fn the_link_takes_writes_of_at_least_256_bytes() {
        const { assert!(MAX_WRITE >= 256) };
        assert_eq!(PROBE, b"\x1b\x05");
    }

    #[test]
    fn the_interface_class_is_usbprint() {
        assert_eq!(
            format!("{USBPRINT_INTERFACE:032x}"),
            "28d78fad5a1211d1ae5b0000f803a8c2"
        );
    }
}
