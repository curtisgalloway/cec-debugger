// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Plays the self-check patterns. Only the self-check firmware uses this: the tap
//! never drives a pin that could reach the bus.

use std::ptr;

use cec_tap_core::SAMPLE_NS;
use cec_tap_core::selfcheck::Pattern;
use esp_idf_svc::sys::*;

/// Both of a channel's memory blocks and its neighbor's. A pattern fits, so it
/// plays without help from the processor.
const MEMORY: usize = 96;

/// Plays the patterns on `pin` in a loop, for good.
pub fn play(pin: gpio_num_t, patterns: &[Pattern]) -> anyhow::Result<()> {
    let config = rmt_tx_channel_config_t {
        gpio_num: pin,
        clk_src: soc_periph_rmt_clk_src_t_RMT_CLK_SRC_XTAL,
        resolution_hz: (1_000_000_000 / SAMPLE_NS) as u32,
        mem_block_symbols: MEMORY,
        trans_queue_depth: 2,
        ..Default::default()
    };
    let mut channel = ptr::null_mut();
    let mut encoder = ptr::null_mut();
    // SAFETY: every pointer is valid for its call.
    unsafe {
        esp!(rmt_new_tx_channel(&config, &mut channel))?;
        esp!(rmt_new_copy_encoder(
            &rmt_copy_encoder_config_t::default(),
            &mut encoder
        ))?;
        // Lets the capture hear the pin that this drives.
        esp!(gpio_input_enable(pin))?;
        esp!(rmt_enable(channel))?;
    }
    let mut transmit = rmt_transmit_config_t::default();
    transmit.flags.set_eot_level(1);
    // Low for the first half of a symbol, high for the second.
    let symbols: Vec<Vec<u32>> = patterns
        .iter()
        .map(|pattern| {
            let symbol =
                |&(low, high): &(u16, u16)| u32::from(low) | u32::from(high) << 16 | 1 << 31;
            pattern.pulses.iter().map(symbol).collect()
        })
        .collect();
    loop {
        for pattern in &symbols {
            // SAFETY: the symbols outlive the wait below.
            unsafe {
                esp!(rmt_transmit(
                    channel,
                    encoder,
                    pattern.as_ptr().cast(),
                    size_of_val(pattern.as_slice()),
                    &transmit,
                ))?;
                esp!(rmt_tx_wait_all_done(channel, -1))?;
            }
        }
    }
}
