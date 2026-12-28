// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Which web requests to answer.

use std::net::Ipv4Addr;

/// Whether a request's Host header names this board: an address, or the board's
/// own `.local` name. Any other name could be a web site that has pointed its
/// name at the board to read it through a visitor's browser (DNS rebinding).
pub fn is_own_host(host: &str, name: &str) -> bool {
    let host = match host.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => host,
        Some(_) => return false,
        None => host,
    };
    host.parse::<Ipv4Addr>().is_ok()
        || host
            .to_ascii_lowercase()
            .strip_suffix(".local")
            .is_some_and(|own| own == name)
}
