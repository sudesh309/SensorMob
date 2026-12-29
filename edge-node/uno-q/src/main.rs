//! SensBridge daemon for the Linux side of the Arduino UNO Q.

use sb_edge_common::daemon::{main as run, Profile};
use std::process::ExitCode;

fn main() -> ExitCode {
    run(Profile {
        binary: "sensbridge-unoq",
        kind: sb_protocol::DeviceKind::ArduinoUnoQ,
        default_config: "/etc/sensbridge/sensbridge.toml",
        extra: |c, node, hub, stop| {
            let socket = c.mcu.clone().unwrap_or_default().router_socket;
            sensbridge_unoq::mcu::start(socket, node, hub, stop).map(Some)
        },
    })
}
