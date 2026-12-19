//! Lists the Silhouette plotters and the printer-class HPGL cutters on USB
//! with their USB strings, opens the first Silhouette and asks it for its
//! status. It sends only the status question `ESC 0x05`, never a job. On
//! Windows, opening the plotter also sends that question once, as a probe.
//! An HPGL cutter is only listed: it never gets a byte outside a job.
//!
//! Run: `cargo run -p flatcraft-device --example usb_status`

use flatcraft_device::driver::{DRAIN, DRAIN_READS_MAX, STATUS_ANSWER, STILL_SENDING};
use flatcraft_device::link::{
    Drained, SILHOUETTE_VENDORS, WRITE_TIMEOUT, drain, read_reply, system_finder,
};

fn main() {
    let finder = system_finder();
    let found = finder.find();
    if found.is_empty() {
        println!("No plotter found on USB.");
        return;
    }
    for f in &found {
        println!(
            "Found {:04x}:{:04x} at {} (serial {}, manufacturer {}, product {})",
            f.vid,
            f.pid,
            f.port,
            f.serial.as_deref().unwrap_or("none"),
            f.strings.manufacturer.as_deref().unwrap_or("none"),
            f.strings.product.as_deref().unwrap_or("none"),
        );
    }
    let Some(first) = found.iter().find(|f| SILHOUETTE_VENDORS.contains(&f.vid)) else {
        println!("No Silhouette found, so nothing was asked. An HPGL cutter gets no byte here.");
        return;
    };
    let mut link = match finder.open(first) {
        Ok(link) => link,
        Err(e) => {
            println!("Could not open the plotter: {e}");
            return;
        }
    };
    println!("Opened: {:?}", link.info());
    if !link.info().can_read {
        // On Windows the open already sent one status question as a probe
        // (R22) and got no answer, so "nothing was sent" would not be true.
        println!(
            "This connection cannot read the plotter's answers, so FlatCraft does not ask for the status."
        );
        return;
    }
    // As in the transport (R19): a plotter that keeps sending is never asked.
    match drain(link.as_mut(), DRAIN, DRAIN_READS_MAX) {
        Ok(Drained::Quiet(_)) => {}
        Ok(Drained::StillSending(_)) => {
            println!("{STILL_SENDING} Nothing was sent.");
            return;
        }
        Err(e) => {
            println!("Reading from the plotter failed, so nothing was sent: {e}");
            return;
        }
    }
    if let Err(e) = link.write(b"\x1b\x05", WRITE_TIMEOUT) {
        println!("Sending the status question failed: {e}");
        return;
    }
    let mut pending = Vec::new();
    match read_reply(link.as_mut(), &mut pending, STATUS_ANSWER) {
        Ok(text) => println!(
            "Status: {text:?} (0 ready, 1 moving, 2 no media loaded, 3 paused, 4 after a cancel)"
        ),
        Err(e) => println!("No status: {e}"),
    }
}
