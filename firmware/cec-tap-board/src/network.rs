// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Wi-Fi, the time, the web page and MQTT.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::anyhow;
use cec_tap_core::web::is_own_host;
use cec_tap_core::write_pin;
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::modem::Modem;
use esp_idf_svc::http::Method;
use esp_idf_svc::http::server::{Configuration as HttpConfiguration, EspHttpServer};
use esp_idf_svc::io::Write as _;
use esp_idf_svc::mqtt::client::{
    EspMqttClient, EventPayload, LwtConfiguration, MqttClientConfiguration, QoS,
};
use esp_idf_svc::sntp::EspSntp;
use esp_idf_svc::sys::{esp_crt_bundle_attach, esp_timer_get_time};
use esp_idf_svc::wifi::{AuthMethod, ClientConfiguration, Configuration, EspWifi, WifiEvent};

use crate::Shared;
use crate::settings::Settings;

const WAITING_MESSAGES: usize = 64;
const EDGES_AT_ONCE: usize = 128;
const RETRY: Duration = Duration::from_secs(10);
/// An earlier clock has not been set yet: 2024-01-01.
const SET_AFTER_US: u64 = 1_704_067_200_000_000;

/// Microseconds since 1970 when the board's own clock was zero, or None before
/// the network has told the time.
pub fn boot_unix_us() -> Option<u64> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let now = u64::try_from(now.as_micros()).ok()?;
    // SAFETY: always safe to call.
    let up = unsafe { esp_timer_get_time() } as u64;
    (now >= SET_AFTER_US).then(|| now.saturating_sub(up))
}

/// Joins the network named in the settings and stays on it, for good. Returns
/// only when no network is named or something cannot start.
pub fn run(modem: Modem<'static>, settings: &Settings, shared: &Arc<Shared>) -> anyhow::Result<()> {
    let Some(name) = settings.get("wifi-name") else {
        shared.say("no Wi-Fi network set: set wifi-name and wifi-password, then restart");
        return Ok(());
    };
    let password = settings.get("wifi-password").unwrap_or_default();
    // Without flash of its own: the settings already keep the password, and
    // `clear` would miss a second copy.
    let events = EspSystemEventLoop::take()?;
    let mut wifi = EspWifi::new(modem, events.clone(), None)?;
    let state = shared.clone();
    // On the system's small stack, so it only stores what the loop below prints.
    let _disconnects = events.subscribe::<WifiEvent, _>(move |event| {
        if let WifiEvent::StaDisconnected(why) = event {
            let stats = &state.stats;
            stats
                .wifi_signal
                .store(why.rssi().into(), Ordering::Relaxed);
            stats
                .wifi_reason
                .store(why.reason().into(), Ordering::Relaxed);
        }
    })?;
    wifi.set_configuration(&Configuration::Client(ClientConfiguration {
        ssid: name
            .as_str()
            .try_into()
            .map_err(|_| anyhow!("the Wi-Fi name is too long"))?,
        auth_method: if password.is_empty() {
            AuthMethod::None
        } else {
            AuthMethod::WPA2Personal
        },
        password: password
            .as_str()
            .try_into()
            .map_err(|_| anyhow!("the Wi-Fi password is too long"))?,
        ..Default::default()
    }))?;
    wifi.start()?;

    let _time = EspSntp::new_default()?;
    let _server = serve(shared)?;
    let mut up = false;
    loop {
        if !wifi.is_connected()? {
            // An attempt still under way refuses another; the next turn retries.
            let _ = wifi.connect();
        }
        let now_up = wifi.is_up()?;
        if now_up != up {
            up = now_up;
            shared.stats.wifi_changes.fetch_add(1, Ordering::Relaxed);
            if up {
                let address = wifi.sta_netif().get_ip_info()?.ip;
                shared.say(&format!("Wi-Fi is up: http://{address}/"));
                // A bad broker setting must not take the web page down with it.
                if let Err(error) = start_mqtt(settings, shared) {
                    shared.say(&format!("MQTT cannot start; check mqtt-url: {error:#}"));
                }
            } else {
                shared.say("Wi-Fi is down");
            }
        }
        let reason = shared.stats.wifi_reason.swap(0, Ordering::Relaxed);
        if reason != 0 {
            let signal = shared.stats.wifi_signal.load(Ordering::Relaxed);
            shared.say(&format!(
                "Wi-Fi: no connection, reason {reason}, signal {signal} dBm"
            ));
        }
        shared.stats.wifi_up.store(up, Ordering::Relaxed);
        thread::sleep(if up { Duration::from_secs(1) } else { RETRY });
    }
}

/// Read-only and without a login, as designed: bus traffic, never a setting.
fn serve(shared: &Arc<Shared>) -> anyhow::Result<EspHttpServer<'static>> {
    let mut server = EspHttpServer::new(&HttpConfiguration {
        stack_size: 8192,
        lru_purge_enable: true,
        ..Default::default()
    })?;
    let state = shared.clone();
    server.fn_handler::<anyhow::Error, _>("/", Method::Get, move |request| {
        if !is_own_host(request.header("Host").unwrap_or_default(), &state.name) {
            request.into_status_response(421)?;
            return Ok(());
        }
        state.stats.pages.fetch_add(1, Ordering::Relaxed);
        let mut page = String::from(
            "<!doctype html><meta charset=utf-8><meta http-equiv=refresh content=2>\
             <meta name=viewport content='width=device-width'><title>CEC Tap</title>\
             <h1>CEC Tap</h1><p>",
        );
        escape(&state.summary(), &mut page);
        page.push_str("<p><a href=/trace.pin>Save last capture</a><pre>");
        for line in state.recent() {
            escape(&line, &mut page);
            page.push('\n');
        }
        let mut response = request.into_response(
            200,
            None,
            &[
                ("Content-Type", "text/html"),
                ("Content-Security-Policy", "default-src 'none'"),
            ],
        )?;
        response.write_all(page.as_bytes())?;
        Ok(())
    })?;
    let state = shared.clone();
    server.fn_handler::<anyhow::Error, _>("/trace.pin", Method::Get, move |request| {
        if !is_own_host(request.header("Host").unwrap_or_default(), &state.name) {
            request.into_status_response(421)?;
            return Ok(());
        }
        state.stats.pages.fetch_add(1, Ordering::Relaxed);
        let Ok(mut reader) = state.history.lock().map(|h| h.reader()) else {
            request.into_status_response(503)?;
            return Ok(());
        };
        let now_ns = state.now_ns();
        let mut response = request.into_response(
            200,
            None,
            &[
                ("Content-Type", "text/plain"),
                ("Content-Disposition", "attachment; filename=cec-tap.pin"),
            ],
        )?;
        // A few edges at a time: a copy of them all would take most of the free
        // memory, and the capture waits while the history is locked.
        write_pin(
            || {
                let history = state.history.lock();
                history.map_or_else(|_| Vec::new(), |h| h.read(&mut reader, EDGES_AT_ONCE))
            },
            now_ns,
            boot_unix_us().unwrap_or(0),
            |piece| response.write_all(piece.as_bytes()),
        )?;
        Ok(())
    })?;
    Ok(server)
}

/// Adds text to a page. A device chooses its own name, so it may hold markup.
fn escape(text: &str, page: &mut String) {
    for c in text.chars() {
        match c {
            '<' => page.push_str("&lt;"),
            '>' => page.push_str("&gt;"),
            '&' => page.push_str("&amp;"),
            _ => page.push(c),
        }
    }
}

/// Something to publish to `NAME/topic`.
pub struct Message {
    topic: &'static str,
    text: String,
    confirm: bool,
}

/// Queues a message, if a broker is set. Never waits, so a stalled network
/// costs messages, which are counted, and not the capture.
pub fn send(shared: &Shared, topic: &'static str, text: String, confirm: bool) {
    let Some(outbox) = shared.outbox.get() else {
        return;
    };
    let message = Message {
        topic,
        text,
        confirm,
    };
    let stats = &shared.stats;
    if !stats.mqtt_up.load(Ordering::Relaxed) || outbox.try_send(message).is_err() {
        stats.mqtt_dropped.fetch_add(1, Ordering::Relaxed);
    }
}

/// Starts MQTT, once, if a broker is set.
fn start_mqtt(settings: &Settings, shared: &Arc<Shared>) -> anyhow::Result<()> {
    let (None, Some(url)) = (shared.outbox.get(), settings.get("mqtt-url")) else {
        return Ok(());
    };
    let (user, password) = (settings.get("mqtt-user"), settings.get("mqtt-password"));
    let status = format!("{}/status", shared.name);
    let config = MqttClientConfiguration {
        client_id: Some(&shared.name),
        username: user.as_deref(),
        password: password.as_deref(),
        keep_alive_interval: Some(Duration::from_secs(30)),
        lwt: Some(LwtConfiguration {
            topic: &status,
            payload: b"offline",
            qos: QoS::AtLeastOnce,
            retain: true,
        }),
        crt_bundle_attach: Some(esp_crt_bundle_attach),
        ..Default::default()
    };
    let state = shared.clone();
    let client = EspMqttClient::new_cb(&url, &config, move |event| {
        let stats = &state.stats;
        match event.payload() {
            EventPayload::Connected(_) => {
                stats.mqtt_greet.store(true, Ordering::Relaxed);
                stats.mqtt_up.store(true, Ordering::Relaxed);
                state.say("MQTT is connected");
            }
            EventPayload::Disconnected if stats.mqtt_up.swap(false, Ordering::Relaxed) => {
                state.say("MQTT is disconnected");
            }
            EventPayload::Published(_) => {
                stats.mqtt_confirmed.fetch_add(1, Ordering::Relaxed);
            }
            _ => {}
        }
    })?;
    let (outbox, messages) = sync_channel(WAITING_MESSAGES);
    let state = shared.clone();
    crate::spawn("mqtt-out", 8192, 5, move || {
        publish(client, &messages, &state);
    })?;
    // Only this thread sets it.
    let _ = shared.outbox.set(outbox);
    Ok(())
}

/// The publishing thread. Only it waits for the network. Frames go out once and
/// unconfirmed, as the Pi tap sends them.
fn publish(mut client: EspMqttClient<'static>, messages: &Receiver<Message>, shared: &Shared) {
    let stats = &shared.stats;
    loop {
        // Wakes without a message too, to say "online" on a quiet bus.
        let message = messages.recv_timeout(Duration::from_secs(1));
        if stats.mqtt_greet.swap(false, Ordering::Relaxed) {
            let status = format!("{}/status", shared.name);
            if client
                .publish(&status, QoS::AtLeastOnce, true, b"online")
                .is_err()
            {
                stats.mqtt_greet.store(true, Ordering::Relaxed);
            }
        }
        let message = match message {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let topic = format!("{}/{}", shared.name, message.topic);
        let qos = if message.confirm {
            QoS::AtLeastOnce
        } else {
            QoS::AtMostOnce
        };
        if client
            .publish(&topic, qos, false, message.text.as_bytes())
            .is_err()
        {
            stats.mqtt_dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}
