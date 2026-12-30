//! `sb-phone-sim`: try a SensBridge device from a computer.
//!
//!   sb-phone-sim STATE_DIR find
//!   sb-phone-sim STATE_DIR pair ADDRESS CODE
//!   sb-phone-sim STATE_DIR watch ADDRESS SECONDS [RATE_HZ]
//!
//! `watch` subscribes to every sensor of the device, sends a SIMULATED
//! accelerometer and a SIMULATED microphone (440 Hz left, 880 Hz right) the
//! other way and prints what arrived.

use sb_core::now_ns;
use sb_phone_sim::Phone;
use sb_protocol::*;
use sb_transport::discovery;
use std::net::SocketAddr;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

type Res = Result<(), Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    let r = match a[..] {
        [_, "find"] => find(),
        [dir, "pair", at, code] => pair(dir, at, code),
        [dir, "watch", at, secs] => watch(dir, at, secs, "10"),
        [dir, "watch", at, secs, hz] => watch(dir, at, secs, hz),
        _ => Err("usage: sb-phone-sim STATE_DIR find | pair ADDRESS CODE | watch ADDRESS SECONDS [RATE_HZ]".into()),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn find() -> Res {
    for d in discovery::discover(&[discovery::broadcast_target()], Duration::from_secs(2))? {
        let a = &d.announcement;
        println!("{}  {}:{}  {:?}  {:?}{}", a.device_id, d.addr.ip(), a.tcp_port, a.kind, a.name, if a.pairing_open { "  pairing open" } else { "" });
    }
    Ok(())
}

fn pair(dir: &str, at: &str, code: &str) -> Res {
    let id = Phone::new(Path::new(dir))?.pair(at.parse()?, code)?;
    println!("paired with {id}");
    Ok(())
}

fn watch(dir: &str, at: &str, secs: &str, hz: &str) -> Res {
    let (at, secs, hz): (SocketAddr, u64, f64) = (at.parse()?, secs.parse()?, hz.parse()?);
    let p = Phone::new(Path::new(dir))?;
    // The address decides which paired device answers; try each.
    let trusted = p.node.trusted();
    let id = trusted
        .iter()
        .map(|t| t.device_id)
        .find(|id| {
            if p.connect(*id, at).is_err() {
                return false;
            }
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(5) {
                if p.connected(*id) && p.info(*id).is_some() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            p.node.disconnect(*id);
            false
        })
        .ok_or("no paired device answers there")?;
    let info = p.info(id).ok_or("the device sent no capabilities")?;
    println!("{} ({:?}, {}), {} sensors", info.name, info.kind, info.software_version, info.sensors.len());
    for s in &info.sensors {
        p.subscribe(id, s.sensor_id, hz)?;
    }
    p.node.push_stream(id, StreamId(1), Some(100.0), true)?;
    p.add_microphone()?;
    let hears = p.node.push_stream(id, StreamId(2), Some(48_000.0), true);
    match &hears {
        Ok(()) => println!("sending sound; its socket is sound-{}-2.sock", p.node.device_id().short()),
        Err(e) => println!("no sound is sent: {e}"),
    }
    let start = Instant::now();
    let mut frame = 0;
    while start.elapsed() < Duration::from_secs(secs) {
        let t = now_ns();
        while hears.is_ok() && frame < start.elapsed().as_millis() as u64 * 48 {
            let tone = |f: u64, hz: f64| ((f as f64 / 48_000.0 * hz * std::f64::consts::TAU).sin() * 8192.0) as i16;
            let pcm = (frame..frame + 960).flat_map(|f| [tone(f, 440.0), tone(f, 880.0)]).collect();
            p.node.publish_sound(SensorId(2), t, frame, 48_000, 2, pcm)?;
            frame += 960;
        }
        let x = (t as f64 * 1e-9).sin() as f32;
        p.node.publish(SensorId(1), t, 3, SampleValues::F32(vec![x, -x, 9.81]))?;
        std::thread::sleep(Duration::from_millis(10));
    }
    let info = p.info(id).unwrap_or(info);
    for s in &info.sensors {
        let v = p.samples(s.sensor_id);
        let last = v.last().map_or("-".into(), |l| format!("{:.4?}", l.values.to_f64()));
        let mark = if s.simulated { " SIMULATED" } else { "" };
        println!("{:>5}  {:<32} {:?}{mark}  {} samples, last {last} {}  {}", s.sensor_id, s.name, s.availability, v.len(), s.unit, s.error.as_deref().unwrap_or(""));
    }
    let peer = p.node.peers().into_iter().find(|x| x.device == id).ok_or("connection lost")?;
    let missing: u64 = peer.incoming.iter().map(|s| s.missing).sum();
    let ms = |n: u64| n as f64 / 1e6;
    println!("state {:?}, round trip {:?} ms, latency {:?} ms, missing {missing}, udp {}", peer.state, peer.rtt_ns.map(ms), peer.latency_ns.map(|l| (ms(l.0), ms(l.1))), peer.datagram_path);
    Ok(())
}
