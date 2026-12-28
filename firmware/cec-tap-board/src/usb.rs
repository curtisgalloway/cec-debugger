// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! The USB serial port: JSON lines and `#` lines out, commands in.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread;

use esp_idf_svc::sys::*;

const WAITING_LINES: usize = 64;
const WRITE_MS: u32 = 100;
const LINE_MAX: usize = 256;

static LINES: OnceLock<SyncSender<String>> = OnceLock::new();
static DROPPED: AtomicU32 = AtomicU32::new(0);

/// Installs the port and starts the thread that writes to it.
pub fn start() -> anyhow::Result<()> {
    let mut config = usb_serial_jtag_driver_config_t {
        tx_buffer_size: 4096,
        rx_buffer_size: 512,
    };
    // SAFETY: the configuration is valid, and this runs once, before any other
    // use of the port.
    unsafe {
        esp!(usb_serial_jtag_driver_install(&mut config))?;
        esp_vfs_usb_serial_jtag_use_driver();
    }
    let (sender, receiver) = sync_channel(WAITING_LINES);
    thread::Builder::new()
        .name("usb-out".into())
        .stack_size(4096)
        .spawn(move || write_lines(&receiver))?;
    // Only a second call could find it set.
    let _ = LINES.set(sender);
    Ok(())
}

/// Queues a line. Never waits: a computer that does not read loses lines, not
/// the capture.
pub fn line(text: String) {
    let sent = LINES
        .get()
        .is_some_and(|lines| lines.try_send(text).is_ok());
    if !sent {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Lines lost while a computer was listening too slowly.
pub fn dropped() -> u32 {
    DROPPED.load(Ordering::Relaxed)
}

fn write_lines(lines: &Receiver<String>) {
    for mut text in lines {
        text.push('\n');
        let mut rest = text.as_bytes();
        // SAFETY: the driver is installed, and the pointer and length match.
        while !rest.is_empty() && unsafe { usb_serial_jtag_is_connected() } {
            let written =
                unsafe { usb_serial_jtag_write_bytes(rest.as_ptr().cast(), rest.len(), WRITE_MS) };
            match usize::try_from(written) {
                Ok(written) if written > 0 => rest = &rest[written.min(rest.len())..],
                _ => {
                    DROPPED.fetch_add(1, Ordering::Relaxed);
                    break;
                }
            }
        }
    }
}

/// Calls `run` with each line typed, for good.
pub fn read_lines(mut run: impl FnMut(&str)) -> ! {
    let mut line = Vec::new();
    let mut buffer = [0_u8; 64];
    loop {
        // SAFETY: the driver is installed, and the pointer and length match.
        let read = unsafe {
            usb_serial_jtag_read_bytes(
                buffer.as_mut_ptr().cast::<c_void>(),
                buffer.len() as u32,
                1000,
            )
        };
        for &byte in &buffer[..usize::try_from(read).unwrap_or(0)] {
            match byte {
                b'\r' | b'\n' => {
                    if !line.is_empty() {
                        run(&String::from_utf8_lossy(&line));
                    }
                    line.clear();
                }
                _ if line.len() < LINE_MAX => line.push(byte),
                _ => {}
            }
        }
    }
}
