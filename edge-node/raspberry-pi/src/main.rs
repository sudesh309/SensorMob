//! SensBridge daemon for Raspberry Pi and generic Linux boards.

use sb_edge_common::daemon::{main as run, Profile};
use std::process::ExitCode;

/// The board identifies itself in the device tree.
fn kind() -> sb_protocol::DeviceKind {
    let model = std::fs::read_to_string("/proc/device-tree/model").unwrap_or_default();
    if model.starts_with("Raspberry Pi") {
        sb_protocol::DeviceKind::RaspberryPi
    } else {
        sb_protocol::DeviceKind::GenericLinux
    }
}

fn main() -> ExitCode {
    run(Profile {
        binary: "sensbridge-pi",
        kind: kind(),
        default_config: "/etc/sensbridge/sensbridge.toml",
        extra: |c, _, _, _| match c.mcu {
            Some(_) => Err("the [mcu] section is only supported by sensbridge-unoq".into()),
            None => Ok(None),
        },
    })
}
