// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! The tap board's firmware, for a Seeed XIAO ESP32-C6.
//!
//! Two programs share it. `cec-tap-board` is the tap. `cec-tap-check` needs no
//! TV: it plays a known signal on an unused pin and judges its own capture.

mod capture;
mod generator;
mod network;
mod settings;
mod usb;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use cec_decode::{Frame, PinEvent};
use cec_tap_core::command::{self, Command};
use cec_tap_core::selfcheck::{Judge, patterns};
use cec_tap_core::{History, Sampler, Tap};
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::reset;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::sys::*;

use capture::Capture;
use network::{Message, send};
use settings::Settings;

/// D2, from the buffer. Only ever an input.
const TAP_PIN: gpio_num_t = 2;
/// D10, which nothing is connected to. The self-check drives it.
const CHECK_PIN: gpio_num_t = 18;
/// Low turns on the switch between the two antennas.
const ANTENNA_POWER: gpio_num_t = 3;
/// Low picks the antenna on the module.
const ANTENNA_PICK: gpio_num_t = 14;

const HISTORY_EDGES: usize = 16_384;
const RECENT_LINES: usize = 40;
const REPORT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Tap,
    Check,
}

#[derive(Default)]
struct Stats {
    frames: AtomicU32,
    edges: AtomicU32,
    glitches: AtomicU32,
    gaps: AtomicU32,
    high: AtomicBool,
    pages: AtomicU32,
    wifi_up: AtomicBool,
    wifi_changes: AtomicU32,
    wifi_reason: AtomicU32, // why it last went down, until it is printed
    wifi_signal: AtomicI32, // at that time
    mqtt_up: AtomicBool,
    mqtt_greet: AtomicBool, // "online" is still to be sent
    mqtt_confirmed: AtomicU32,
    mqtt_dropped: AtomicU32,
}

struct Shared {
    mode: Mode,
    name: String,
    stats: Stats,
    now_ns: Mutex<u64>, // the end of the newest samples
    history: Mutex<History>,
    recent: Mutex<VecDeque<String>>,
    verdict: Mutex<String>,                // the self-check's
    outbox: OnceLock<SyncSender<Message>>, // to MQTT, once a broker is in use
}

impl Shared {
    /// Prints a status line.
    fn say(&self, text: &str) {
        usb::line(format!("# {text}"));
    }

    fn now_ns(&self) -> u64 {
        self.now_ns.lock().map_or(0, |now| *now)
    }

    fn recent(&self) -> Vec<String> {
        self.recent.lock().map_or_else(
            |_| Vec::new(),
            |lines| lines.iter().rev().cloned().collect(),
        )
    }

    fn summary(&self) -> String {
        let s = &self.stats;
        let count = |n: &AtomicU32| n.load(Ordering::Relaxed);
        let is = |b: &AtomicBool, yes, no| if b.load(Ordering::Relaxed) { yes } else { no };
        let mut text = format!(
            "{} | bus {} | {} frames, {} edges, {} glitches removed, {} gaps | \
             Wi-Fi {} ({} changes) | {} pages served | \
             MQTT {}, {} confirmed, {} dropped | {} USB lines dropped | {} bytes free, {} at worst",
            self.name,
            is(&s.high, "high", "LOW"),
            count(&s.frames),
            count(&s.edges),
            count(&s.glitches),
            count(&s.gaps),
            is(&s.wifi_up, "up", "down"),
            count(&s.wifi_changes),
            count(&s.pages),
            is(&s.mqtt_up, "up", "down"),
            count(&s.mqtt_confirmed),
            count(&s.mqtt_dropped),
            usb::dropped(),
            // SAFETY: always safe to call.
            unsafe { esp_get_free_heap_size() },
            // SAFETY: always safe to call.
            unsafe { esp_get_minimum_free_heap_size() },
        );
        if let Ok(verdict) = self.verdict.lock()
            && !verdict.is_empty()
        {
            text.push_str(" | ");
            text.push_str(&verdict);
        }
        text
    }
}

/// Runs the firmware. Returns only if something cannot start.
pub fn run(mode: Mode) -> anyhow::Result<()> {
    link_patches();
    usb::start()?;
    let peripherals = Peripherals::take()?;
    let partition = EspDefaultNvsPartition::take()?;
    let settings = Settings::open(partition)?;
    let shared = Arc::new(Shared {
        mode,
        name: name(mode)?,
        stats: Stats::default(),
        now_ns: Mutex::new(0),
        history: Mutex::new(History::new(HISTORY_EDGES)),
        recent: Mutex::new(VecDeque::new()),
        verdict: Mutex::new(String::new()),
        outbox: OnceLock::new(),
    });

    let pin = match mode {
        Mode::Tap => {
            input(TAP_PIN)?;
            TAP_PIN
        }
        Mode::Check => {
            spawn("generator", 4096, 5, || {
                if let Err(error) = generator::play(CHECK_PIN, &patterns()) {
                    usb::line(format!("# the test signal stopped: {error:#}"));
                }
            })?;
            // The generator sets the pin up first.
            thread::sleep(Duration::from_millis(100));
            CHECK_PIN
        }
    };
    let capture = Capture::start(pin)?;
    let state = shared.clone();
    // Above the network's own work, so a busy network cannot starve it.
    spawn("capture", 8192, 20, move || listen(capture, &state))?;

    low(ANTENNA_POWER)?;
    low(ANTENNA_PICK)?;
    let (state, saved) = (shared.clone(), settings.clone());
    spawn("network", 8192, 5, move || {
        if let Err(error) = network::run(peripherals.modem, &saved, &state) {
            state.say(&format!("the network stopped: {error:#}"));
        }
    })?;
    let state = shared.clone();
    spawn("commands", 6144, 5, move || {
        usb::read_lines(|line| obey(line, &settings, &state))
    })?;

    loop {
        thread::sleep(REPORT);
        let summary = shared.summary();
        shared.say(&summary);
        if mode == Mode::Check {
            send(&shared, "check", summary, true);
        }
    }
}

/// The capture thread: samples to edges to frames to everyone.
fn listen(mut capture: Capture, shared: &Shared) {
    let (mut sampler, mut tap) = (Sampler::new(), Tap::new());
    let mut judge = (shared.mode == Mode::Check).then(|| Judge::new(patterns()));
    let mut edges = 0_u64;
    let started = Instant::now();
    let mut judged = Instant::now();
    let mut events: Vec<PinEvent> = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    loop {
        let read = capture.next(|chunk, end_us| {
            sampler.feed(chunk, end_us, &mut |event| events.push(event));
        });
        if !read {
            thread::sleep(Duration::from_millis(2));
            continue;
        }
        if let Ok(mut history) = shared.history.lock() {
            events.iter().for_each(|event| history.push(*event));
        }
        if let Ok(mut now) = shared.now_ns.lock() {
            *now = sampler.now_ns();
        }
        edges += events.len() as u64;
        for event in events.drain(..) {
            if let Some(judge) = &mut judge {
                judge.event(event);
            }
            tap.feed(event, &mut |frame| frames.push(frame));
        }
        tap.poll(sampler.now_ns(), &mut |frame| frames.push(frame));
        for frame in frames.drain(..) {
            if let Some(judge) = &mut judge {
                judge.frame(&frame);
            }
            share(&frame, shared);
        }
        let stats = &shared.stats;
        stats.edges.store(edges as u32, Ordering::Relaxed);
        stats
            .glitches
            .store(tap.removed() as u32, Ordering::Relaxed);
        stats.gaps.store(sampler.gaps() as u32, Ordering::Relaxed);
        stats
            .high
            .store(sampler.level() == Some(true), Ordering::Relaxed);
        if let Some(judge) = &judge
            && judged.elapsed() >= Duration::from_secs(1)
        {
            judged = Instant::now();
            let score = judge.score();
            let passed = score.passed() && sampler.gaps() == 0;
            if let Ok(mut verdict) = shared.verdict.lock() {
                *verdict = format!(
                    "capture {} after {} s: patterns {} good, {} bad, {} missed; \
                     frames {} good, {} bad",
                    if passed { "PASS" } else { "FAIL" },
                    started.elapsed().as_secs(),
                    score.good,
                    score.bad,
                    score.missed,
                    score.frames_good,
                    score.frames_bad,
                );
            }
        }
    }
}

fn share(frame: &Frame, shared: &Shared) {
    shared.stats.frames.fetch_add(1, Ordering::Relaxed);
    let unix_ms = network::boot_unix_us().map(|boot| (boot + frame.at_ns / 1000) / 1000);
    let json = frame.to_json(unix_ms);
    if let Ok(mut recent) = shared.recent.lock() {
        if recent.len() >= RECENT_LINES {
            recent.pop_front();
        }
        recent.push_back(json.clone());
    }
    // The self-check's frames would bury its report on USB. They do go to MQTT,
    // so that it tests the path the tap's take.
    if shared.mode == Mode::Tap {
        usb::line(json.clone());
    }
    send(shared, "frames", json, false);
}

fn obey(line: &str, settings: &Settings, shared: &Shared) {
    let done = match command::parse(line) {
        Ok(Command::Status) => Ok(shared.summary()),
        Ok(Command::Set { name, value }) => settings
            .set(name, &value)
            .map(|()| format!("{name} saved; restart to use it")),
        Ok(Command::Clear) => settings
            .clear()
            .map(|()| "settings forgotten; restart to finish".to_owned()),
        Ok(Command::Restart) => reset::restart(),
        Ok(Command::Help) => Ok(command::HELP.replace('\n', "\n# ")),
        Err(problem) => Ok(problem.to_owned()),
    };
    shared.say(&done.unwrap_or_else(|error| format!("that failed: {error:#}")));
}

/// `cec-tap-` and the end of the board's own Wi-Fi address, which no other
/// board has.
fn name(mode: Mode) -> anyhow::Result<String> {
    let mut mac = [0_u8; 8];
    // SAFETY: the buffer is as long as any address.
    esp!(unsafe { esp_read_mac(mac.as_mut_ptr(), esp_mac_type_t_ESP_MAC_WIFI_STA) })?;
    let check = if mode == Mode::Check { "check-" } else { "" };
    Ok(format!("cec-tap-{check}{:02x}{:02x}", mac[4], mac[5]))
}

fn spawn(
    name: &'static str,
    stack: usize,
    priority: u8,
    body: impl FnOnce() + Send + 'static,
) -> anyhow::Result<()> {
    thread::Builder::new()
        .name(name.into())
        .stack_size(stack)
        .spawn(move || {
            // SAFETY: null means the calling task.
            unsafe { vTaskPrioritySet(std::ptr::null_mut(), priority.into()) };
            body();
        })?;
    Ok(())
}

fn input(pin: gpio_num_t) -> Result<(), EspError> {
    configure(pin, gpio_mode_t_GPIO_MODE_INPUT)
}

fn low(pin: gpio_num_t) -> Result<(), EspError> {
    // SAFETY: always safe to call; it reports a bad pin.
    esp!(unsafe { gpio_set_level(pin, 0) })?;
    configure(pin, gpio_mode_t_GPIO_MODE_OUTPUT)
}

/// Sets a pin's direction, with no pull-up or pull-down.
fn configure(pin: gpio_num_t, mode: gpio_mode_t) -> Result<(), EspError> {
    let config = gpio_config_t {
        pin_bit_mask: 1 << pin,
        mode,
        ..Default::default()
    };
    // SAFETY: the configuration is valid for the call.
    esp!(unsafe { gpio_config(&config) })
}
