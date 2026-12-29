// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Samples one pin, all the time, into memory.
//!
//! The parallel input peripheral reads the pin every half microsecond and DMA
//! writes the samples to a small ring, so no edge depends on the processor. An
//! interrupt every 8 ms copies the finished half to a queue that holds 130 ms.

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::ensure;
use cec_tap_core::SAMPLE_NS;
use esp_idf_svc::sys::parlio::*;
use esp_idf_svc::sys::{EspError, esp, esp_timer_get_time, gpio_num_t};

pub const CHUNK: usize = 2048;
/// The hardware ring: two chunks.
const RING: usize = 2 * CHUNK;
/// Chunks waiting to be read. One place always stays empty.
const QUEUE: usize = 17;

#[repr(C, align(64))]
struct Aligned<const N: usize>([u8; N]);

struct Slot {
    end_us: u64,
    data: Aligned<CHUNK>,
}

/// A queue with one writer, the interrupt, and one reader, [`Capture::next`].
struct Queue {
    slots: [UnsafeCell<Slot>; QUEUE],
    write: AtomicUsize,
    read: AtomicUsize,
}

// SAFETY: a slot belongs to the writer until `write` moves past it, and to the
// reader until `read` does.
unsafe impl Sync for Queue {}

struct Dma(UnsafeCell<Aligned<RING>>);

// SAFETY: only the DMA hardware writes it, and only the interrupt reads it, half
// a ring behind.
unsafe impl Sync for Dma {}

static QUEUED: Queue = Queue {
    slots: [const {
        UnsafeCell::new(Slot {
            end_us: 0,
            data: Aligned([0; CHUNK]),
        })
    }; QUEUE],
    write: AtomicUsize::new(0),
    read: AtomicUsize::new(0),
};
static DMA: Dma = Dma(UnsafeCell::new(Aligned([0; RING])));
static STARTED: AtomicBool = AtomicBool::new(false);

/// Queues a finished chunk. In internal memory, and calling only what is there
/// too, so it runs while flash is being written. A full queue drops the chunk;
/// the sampler finds the hole by the clock.
#[unsafe(link_section = ".iram1.cec_capture")]
unsafe extern "C" fn on_chunk(
    _unit: parlio_rx_unit_handle_t,
    event: *const parlio_rx_event_data_t,
    _user: *mut c_void,
) -> bool {
    let write = QUEUED.write.load(Ordering::Relaxed);
    let mut next = write + 1;
    if next == QUEUE {
        next = 0;
    }
    // SAFETY: the driver passes a valid event.
    let event = unsafe { &*event };
    if next == QUEUED.read.load(Ordering::Acquire) || event.recv_bytes != CHUNK {
        return false;
    }
    // SAFETY: `write` is always below QUEUE, the slot is the writer's until the
    // store below, and the driver's buffer holds `recv_bytes` bytes.
    unsafe {
        let slot = UnsafeCell::raw_get(QUEUED.slots.as_ptr().add(write));
        (*slot).end_us = esp_timer_get_time() as u64;
        ptr::copy_nonoverlapping(
            event.data.cast::<u8>(),
            ptr::addr_of_mut!((*slot).data).cast::<u8>(),
            CHUNK,
        );
    }
    QUEUED.write.store(next, Ordering::Release);
    false
}

/// The running capture. There can be only one, and it never stops.
pub struct Capture(());

impl Capture {
    /// Starts sampling `pin`, which must already be an input.
    pub fn start(pin: gpio_num_t) -> anyhow::Result<Self> {
        ensure!(
            !STARTED.swap(true, Ordering::Relaxed),
            "capture is already running"
        );
        let mut config = parlio_rx_unit_config_t {
            trans_queue_depth: 1,
            max_recv_size: RING,
            data_width: 1,
            clk_src: soc_periph_parlio_clk_src_t_PARLIO_CLK_SRC_XTAL,
            exp_clk_freq_hz: (1_000_000_000 / SAMPLE_NS) as u32,
            clk_in_gpio_num: -1,
            clk_out_gpio_num: -1,
            valid_gpio_num: -1,
            data_gpio_nums: [-1; 16],
            ..Default::default()
        };
        config.flags.set_free_clk(1);
        config.data_gpio_nums[0] = pin;
        let delimiter_config = parlio_rx_soft_delimiter_config_t {
            sample_edge: parlio_sample_edge_t_PARLIO_SAMPLE_EDGE_POS,
            bit_pack_order: parlio_bit_pack_order_t_PARLIO_BIT_PACK_ORDER_LSB,
            // One turn of the ring, so the end of a frame is the end of a chunk.
            eof_data_len: RING as u32,
            timeout_ticks: 0,
        };
        let callbacks = parlio_rx_event_callbacks_t {
            on_partial_receive: Some(on_chunk),
            ..Default::default()
        };
        let mut unit = ptr::null_mut();
        let mut delimiter = ptr::null_mut();
        // SAFETY: every pointer is valid for its call, and the buffer is static.
        unsafe {
            check(parlio_new_rx_unit(&config, &mut unit))?;
            check(parlio_new_rx_soft_delimiter(
                &delimiter_config,
                &mut delimiter,
            ))?;
            check(parlio_rx_unit_register_event_callbacks(
                unit,
                &callbacks,
                ptr::null_mut(),
            ))?;
            check(parlio_rx_unit_enable(unit, true))?;
            check(parlio_rx_soft_delimiter_start_stop(unit, delimiter, true))?;
            let mut receive = parlio_receive_config_t {
                delimiter,
                ..Default::default()
            };
            receive.flags.set_partial_rx_en(1);
            check(parlio_rx_unit_receive(
                unit,
                DMA.0.get().cast(),
                RING,
                &receive,
            ))?;
        }
        Ok(Self(()))
    }

    /// Passes the oldest waiting chunk to `read`, with the clock when it was
    /// complete. False if none is waiting.
    pub fn next(&mut self, read: impl FnOnce(&[u8], u64)) -> bool {
        let at = QUEUED.read.load(Ordering::Relaxed);
        if at == QUEUED.write.load(Ordering::Acquire) {
            return false;
        }
        // SAFETY: the slot is the reader's until the store below, and there is
        // one reader: this has &mut self and only one Capture exists.
        let slot = unsafe { &*QUEUED.slots[at].get() };
        read(&slot.data.0, slot.end_us);
        QUEUED.read.store((at + 1) % QUEUE, Ordering::Release);
        true
    }
}

/// `esp!` for this module's bindings, which have a type of their own.
fn check(code: esp_err_t) -> Result<(), EspError> {
    esp!(code)
}
