// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Names as `cec-ctl` prints them, taken from `tests/data/corpus.jsonl`.
//! The corpus has no frame with RC profile 0x06 or 0x0e; those two names are
//! from `cec-ctl`'s output for invented frames.

/// A logical address. 15 is named by its role in the header.
pub(crate) fn address(value: u8) -> Option<&'static str> {
    Some(match value {
        0 => "TV",
        1 => "Recording Device 1",
        2 => "Recording Device 2",
        3 => "Tuner 1",
        4 => "Playback Device 1",
        5 => "Audio System",
        6 => "Tuner 2",
        7 => "Tuner 3",
        8 => "Playback Device 2",
        9 => "Recording Device 3",
        10 => "Tuner 4",
        11 => "Playback Device 3",
        12 => "Backup 1",
        13 => "Backup 2",
        14 => "Specific",
        _ => return None,
    })
}

/// An opcode.
pub(crate) fn opcode(value: u8) -> Option<&'static str> {
    Some(match value {
        0x00 => "FEATURE_ABORT",
        0x04 => "IMAGE_VIEW_ON",
        0x05 => "TUNER_STEP_INCREMENT",
        0x06 => "TUNER_STEP_DECREMENT",
        0x07 => "TUNER_DEVICE_STATUS",
        0x08 => "GIVE_TUNER_DEVICE_STATUS",
        0x09 => "RECORD_ON",
        0x0a => "RECORD_STATUS",
        0x0b => "RECORD_OFF",
        0x0d => "TEXT_VIEW_ON",
        0x0f => "RECORD_TV_SCREEN",
        0x1a => "GIVE_DECK_STATUS",
        0x1b => "DECK_STATUS",
        0x32 => "SET_MENU_LANGUAGE",
        0x33 => "CLEAR_ANALOGUE_TIMER",
        0x34 => "SET_ANALOGUE_TIMER",
        0x35 => "TIMER_STATUS",
        0x36 => "STANDBY",
        0x41 => "PLAY",
        0x42 => "DECK_CONTROL",
        0x43 => "TIMER_CLEARED_STATUS",
        0x44 => "USER_CONTROL_PRESSED",
        0x45 => "USER_CONTROL_RELEASED",
        0x46 => "GIVE_OSD_NAME",
        0x47 => "SET_OSD_NAME",
        0x64 => "SET_OSD_STRING",
        0x67 => "SET_TIMER_PROGRAM_TITLE",
        0x70 => "SYSTEM_AUDIO_MODE_REQUEST",
        0x71 => "GIVE_AUDIO_STATUS",
        0x72 => "SET_SYSTEM_AUDIO_MODE",
        0x73 => "SET_AUDIO_VOLUME_LEVEL",
        0x7a => "REPORT_AUDIO_STATUS",
        0x7d => "GIVE_SYSTEM_AUDIO_MODE_STATUS",
        0x7e => "SYSTEM_AUDIO_MODE_STATUS",
        0x80 => "ROUTING_CHANGE",
        0x81 => "ROUTING_INFORMATION",
        0x82 => "ACTIVE_SOURCE",
        0x83 => "GIVE_PHYSICAL_ADDR",
        0x84 => "REPORT_PHYSICAL_ADDR",
        0x85 => "REQUEST_ACTIVE_SOURCE",
        0x86 => "SET_STREAM_PATH",
        0x87 => "DEVICE_VENDOR_ID",
        0x89 => "VENDOR_COMMAND",
        0x8a => "VENDOR_REMOTE_BUTTON_DOWN",
        0x8b => "VENDOR_REMOTE_BUTTON_UP",
        0x8c => "GIVE_DEVICE_VENDOR_ID",
        0x8d => "MENU_REQUEST",
        0x8e => "MENU_STATUS",
        0x8f => "GIVE_DEVICE_POWER_STATUS",
        0x90 => "REPORT_POWER_STATUS",
        0x91 => "GET_MENU_LANGUAGE",
        0x92 => "SELECT_ANALOGUE_SERVICE",
        0x93 => "SELECT_DIGITAL_SERVICE",
        0x97 => "SET_DIGITAL_TIMER",
        0x99 => "CLEAR_DIGITAL_TIMER",
        0x9a => "SET_AUDIO_RATE",
        0x9d => "INACTIVE_SOURCE",
        0x9e => "CEC_VERSION",
        0x9f => "GET_CEC_VERSION",
        0xa0 => "VENDOR_COMMAND_WITH_ID",
        0xa1 => "CLEAR_EXT_TIMER",
        0xa2 => "SET_EXT_TIMER",
        0xa3 => "REPORT_SHORT_AUDIO_DESCRIPTOR",
        0xa4 => "REQUEST_SHORT_AUDIO_DESCRIPTOR",
        0xa5 => "GIVE_FEATURES",
        0xa6 => "REPORT_FEATURES",
        0xa7 => "REQUEST_CURRENT_LATENCY",
        0xa8 => "REPORT_CURRENT_LATENCY",
        0xc0 => "INITIATE_ARC",
        0xc1 => "REPORT_ARC_INITIATED",
        0xc2 => "REPORT_ARC_TERMINATED",
        0xc3 => "REQUEST_ARC_INITIATION",
        0xc4 => "REQUEST_ARC_TERMINATION",
        0xc5 => "TERMINATE_ARC",
        0xf8 => "CDC_MESSAGE",
        0xff => "ABORT",
        _ => return None,
    })
}

/// An IEEE vendor ID.
pub(crate) fn vendor(value: u32) -> Option<&'static str> {
    Some(match value {
        0x000039 => "Toshiba",
        0x0000f0 => "Samsung",
        0x0005cd => "Denon",
        0x000678 => "Marantz",
        0x000982 => "Loewe",
        0x0009b0 => "Onkyo",
        0x000ce7 => "Toshiba",
        0x001582 => "Pulse-Eight",
        0x001950 => "Harman Kardon",
        0x001a11 => "Google",
        0x0020c7 => "Akai",
        0x002467 => "AOC",
        0x008045 => "Panasonic",
        0x00903e => "Philips",
        0x009053 => "Daewoo",
        0x00a0de => "Yamaha",
        0x00d0d5 => "Grundig",
        0x00e036 => "Pioneer",
        0x00e091 => "LG",
        0x08001f => "Sharp",
        0x080046 => "Sony",
        0x18c086 => "Broadcom",
        0x534850 => "Sharp",
        0x6b746d => "Vizio",
        0x8065e9 => "Benq",
        0x9c645e => "Harman Kardon",
        _ => return None,
    })
}

/// `ui-cmd`
pub(crate) fn ui_command(value: u8) -> Option<&'static str> {
    Some(match value {
        0x00 => "select",
        0x01 => "up",
        0x02 => "down",
        0x03 => "left",
        0x04 => "right",
        0x05 => "right-up",
        0x06 => "right-down",
        0x07 => "left-up",
        0x08 => "left-down",
        0x09 => "device-root-menu",
        0x0a => "device-setup-menu",
        0x0b => "contents-menu",
        0x0c => "favorite-menu",
        0x0d => "back",
        0x10 => "media-top-menu",
        0x11 => "media-context-sensitive-menu",
        0x1d => "number-entry-mode",
        0x1e => "number-11",
        0x1f => "number-12",
        0x20 => "number-0-or-number-10",
        0x21 => "number-1",
        0x22 => "number-2",
        0x23 => "number-3",
        0x24 => "number-4",
        0x25 => "number-5",
        0x26 => "number-6",
        0x27 => "number-7",
        0x28 => "number-8",
        0x29 => "number-9",
        0x2a => "dot",
        0x2b => "enter",
        0x2c => "clear",
        0x2f => "next-favorite",
        0x30 => "channel-up",
        0x31 => "channel-down",
        0x32 => "previous-channel",
        0x33 => "sound-select",
        0x34 => "input-select",
        0x35 => "display-information",
        0x36 => "help",
        0x37 => "page-up",
        0x38 => "page-down",
        0x40 => "power",
        0x41 => "volume-up",
        0x42 => "volume-down",
        0x43 => "mute",
        0x44 => "play",
        0x45 => "stop",
        0x46 => "pause",
        0x47 => "record",
        0x48 => "rewind",
        0x49 => "fast-forward",
        0x4a => "eject",
        0x4b => "skip-forward",
        0x4c => "skip-backward",
        0x4d => "stop-record",
        0x4e => "pause-record",
        0x50 => "angle",
        0x51 => "sub-picture",
        0x52 => "video-on-demand",
        0x53 => "electronic-program-guide",
        0x54 => "timer-programming",
        0x55 => "initial-configuration",
        0x56 => "select-broadcast-type",
        0x57 => "select-sound-presentation",
        0x58 => "audio-description",
        0x59 => "internet",
        0x5a => "3d-mode",
        0x60 => "play-function",
        0x61 => "pause-play-function",
        0x62 => "record-function",
        0x63 => "pause-record-function",
        0x64 => "stop-function",
        0x65 => "mute-function",
        0x66 => "restore-volume-function",
        0x67 => "tune-function",
        0x68 => "select-media-function",
        0x69 => "select-av-input-function",
        0x6a => "select-audio-input-function",
        0x6b => "power-toggle-function",
        0x6c => "power-off-function",
        0x6d => "power-on-function",
        0x71 => "f1-blue",
        0x72 => "f2-red",
        0x73 => "f3-green",
        0x74 => "f4-yellow",
        0x75 => "f5",
        0x76 => "data",
        _ => return None,
    })
}

/// `sys-aud-status`
pub(crate) fn system_audio_status(value: u8) -> Option<&'static str> {
    Some(match value {
        0x00 => "off",
        0x01 => "on",
        _ => return None,
    })
}

/// `menu-state`
pub(crate) fn menu_state(value: u8) -> Option<&'static str> {
    Some(match value {
        0x00 => "activated",
        0x01 => "deactivated",
        _ => return None,
    })
}

/// `pwr-state`
pub(crate) fn power_state(value: u8) -> Option<&'static str> {
    Some(match value {
        0x00 => "on",
        0x01 => "standby",
        0x02 => "to-on",
        0x03 => "to-standby",
        _ => return None,
    })
}

/// `cec-version`
pub(crate) fn cec_version(value: u8) -> Option<&'static str> {
    Some(match value {
        0x04 => "version-1-3a",
        0x05 => "version-1-4",
        0x06 => "version-2-0",
        _ => return None,
    })
}

/// `prim-devtype`
pub(crate) fn primary_device_type(value: u8) -> Option<&'static str> {
    Some(match value {
        0x00 => "tv",
        0x01 => "record",
        0x03 => "tuner",
        0x04 => "playback",
        0x05 => "audiosystem",
        0x06 => "switch",
        0x07 => "processor",
        _ => return None,
    })
}

/// `all-device-types`
pub(crate) fn all_device_types(value: u8) -> Option<&'static str> {
    Some(match value {
        0x04 => "switch",
        0x08 => "audiosystem",
        0x10 => "playback",
        0x20 => "tuner",
        0x40 => "record",
        0x80 => "tv",
        _ => return None,
    })
}

/// `rc-profile`
pub(crate) fn rc_profile(value: u8) -> Option<&'static str> {
    Some(match value {
        0x00 => "tv-profile-none",
        0x02 => "tv-profile-1",
        0x06 => "tv-profile-2",
        0x0a => "tv-profile-3",
        0x0e => "tv-profile-4",
        0x41 => "src-has-media-context-menu",
        0x42 => "src-has-media-top-menu",
        0x44 => "src-has-contents-menu",
        0x48 => "src-has-dev-setup-menu",
        0x50 => "src-has-dev-root-menu",
        _ => return None,
    })
}

/// `dev-features`
pub(crate) fn device_features(value: u8) -> Option<&'static str> {
    Some(match value {
        0x01 => "has-set-audio-volume-level",
        0x02 => "source-has-arc-rx",
        0x04 => "sink-has-arc-tx",
        0x08 => "has-set-audio-rate",
        0x10 => "has-deck-control",
        0x20 => "has-set-osd-string",
        0x40 => "has-record-tv-screen",
        _ => return None,
    })
}
