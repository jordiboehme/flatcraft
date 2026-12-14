//! Lists the Silhouette plotters on USB, opens the first and asks it for its
//! status. It sends only the status question `ESC 0x05`, never a job.
//!
//! Run: `cargo run -p flatcraft-device --example usb_status`

use flatcraft_device::driver::{DRAIN, DRAIN_READS_MAX, STATUS_ANSWER};
use flatcraft_device::link::{drain, read_reply, system_finder};
use flatcraft_device::transport::machine::WRITE_TIMEOUT;

fn main() {
    let finder = system_finder();
    let found = finder.find();
    if found.is_empty() {
        println!("No Silhouette plotter found on USB.");
        return;
    }
    for f in &found {
        println!(
            "Found {:04x}:{:04x} at {} (serial {})",
            f.vid,
            f.pid,
            f.port,
            f.serial.as_deref().unwrap_or("none")
        );
    }
    let first = &found[0];
    let mut link = match finder.open(first) {
        Ok(link) => link,
        Err(e) => {
            println!("Could not open the plotter: {e}");
            return;
        }
    };
    println!("Opened: {:?}", link.info());
    if !link.info().can_read {
        println!("This plotter cannot answer over USB, so nothing was sent.");
        return;
    }
    if let Err(e) = drain(link.as_mut(), DRAIN, DRAIN_READS_MAX) {
        println!("Reading from the plotter failed, so nothing was sent: {e}");
        return;
    }
    if let Err(e) = link.write(b"\x1b\x05", WRITE_TIMEOUT) {
        println!("Sending the status question failed: {e}");
        return;
    }
    let mut pending = Vec::new();
    match read_reply(link.as_mut(), &mut pending, STATUS_ANSWER) {
        Ok(text) => println!("Status: {text:?} (0 ready, 1 moving, 2 no media loaded, 3 paused)"),
        Err(e) => println!("No status: {e}"),
    }
}
