// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

fn main() -> anyhow::Result<()> {
    cec_tap_board::run(cec_tap_board::Mode::Check)
}
