// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! What can be typed at the board over USB.

/// The settings, as they are named in commands and in storage.
pub const SETTINGS: &[&str] = &[
    "wifi-name",
    "wifi-password",
    "mqtt-url",
    "mqtt-user",
    "mqtt-password",
];

pub const HELP: &str = "\
commands: status | set NAME VALUE | clear | restart
settings: wifi-name, wifi-password, mqtt-url, mqtt-user, mqtt-password
settings take effect after restart; clear forgets all of them";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Status,
    Set { name: &'static str, value: String },
    Clear,
    Restart,
    Help,
}

/// Reads one line. An error never repeats a value, which may be a password.
pub fn parse(line: &str) -> Result<Command, &'static str> {
    let line = line.trim_end_matches(['\r', '\n']);
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    match word {
        "status" => Ok(Command::Status),
        "clear" => Ok(Command::Clear),
        "restart" => Ok(Command::Restart),
        "help" | "?" => Ok(Command::Help),
        "set" => {
            // The value is the rest of the line: names and passwords may hold
            // spaces.
            let (name, value) = rest.split_once(' ').ok_or("use: set NAME VALUE")?;
            let name = SETTINGS
                .iter()
                .find(|known| **known == name)
                .ok_or("no such setting; type help")?;
            check(name, value)?;
            Ok(Command::Set {
                name,
                value: value.to_owned(),
            })
        }
        _ => Err("no such command; type help"),
    }
}

fn check(name: &str, value: &str) -> Result<(), &'static str> {
    if value.chars().any(char::is_control) {
        return Err("the value holds a control character");
    }
    match name {
        "wifi-name" if value.is_empty() || value.len() > 32 => Err("a Wi-Fi name is 1 to 32 bytes"),
        "wifi-password" if !value.is_empty() && !(8..=63).contains(&value.len()) => {
            Err("a Wi-Fi password is 8 to 63 characters, or empty for an open network")
        }
        "mqtt-url" if !value.starts_with("mqtts://") && !value.starts_with("mqtt://") => {
            Err("an MQTT URL starts with mqtts:// or mqtt://")
        }
        // The MQTT library prints a URL it cannot read.
        "mqtt-url" if value.contains('@') => {
            Err("leave the user and password out of the URL; use mqtt-user and mqtt-password")
        }
        _ if value.len() > 128 => Err("the value is longer than 128 bytes"),
        _ => Ok(()),
    }
}
