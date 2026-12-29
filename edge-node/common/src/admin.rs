//! Local administration over a Unix socket: one JSON request line, one JSON
//! reply line. Access is controlled by file permissions (mode 0600).

use crate::{guard, Stop};
use sb_core::{Node, PairingCode};
use sb_protocol::{DeviceId, SensorId, StreamId};
use sb_recorder::{Mode, Selection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Request {
    Status,
    Sensors,
    /// Open pairing for one device; the reply contains the one-time code.
    Pair { seconds: u64 },
    ClosePairing,
    Unpair { device: DeviceId },
    /// Send a local sensor to a paired device, or stop doing so.
    Push { device: DeviceId, sensor: u32, rate_hz: Option<f64> },
    /// Run a sensor for local use; no rate = stop.
    Enable { sensor: u32, rate_hz: Option<f64> },
    RecordStart { mode: Mode },
    RecordStop,
    Sessions,
    Verify { session: String },
}

/// Send one request to a running daemon.
pub fn call(path: &Path, r: &Request) -> Result<Value, String> {
    let e = |e: io::Error| match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => "the daemon is not running".to_owned(),
        io::ErrorKind::PermissionDenied => "permission denied; run this command as root (sudo)".to_owned(),
        _ => e.to_string(),
    };
    let mut s = UnixStream::connect(path).map_err(e)?;
    s.set_read_timeout(Some(Duration::from_secs(120))).map_err(e)?;
    s.write_all((serde_json::to_string(r).expect("plain data") + "\n").as_bytes()).map_err(e)?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).map_err(e)?;
    let v: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    match v.get("error") {
        Some(e) => Err(e.as_str().unwrap_or("unknown error").to_owned()),
        None => Ok(v),
    }
}

pub fn serve(path: &Path, node: Arc<Node>, stop: Stop) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let l = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    std::thread::Builder::new().name("admin".into()).spawn(move || {
        let busy = Arc::new(std::sync::Mutex::new(0u32));
        for c in l.incoming().flatten() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if *guard(&busy) >= 8 {
                continue;
            }
            *guard(&busy) += 1;
            let (node, done) = (node.clone(), busy.clone());
            let _ = std::thread::Builder::new().name("admin-call".into()).spawn(move || {
                let _ = answer(c, &node);
                *guard(&done) -= 1;
            });
        }
    })?;
    Ok(())
}

fn answer(c: UnixStream, node: &Node) -> io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut line = String::new();
    BufReader::new(c.try_clone()?).take(16 * 1024).read_line(&mut line)?;
    let reply = serde_json::from_str::<Request>(&line)
        .map_err(|e| e.to_string())
        .and_then(|r| handle(r, node))
        .unwrap_or_else(|e| json!({ "error": e }));
    (&c).write_all((reply.to_string() + "\n").as_bytes())
}

fn show_code(c: &PairingCode) -> String {
    c.display().to_string()
}

fn handle(r: Request, node: &Node) -> Result<Value, String> {
    let text = |e: sb_core::CoreError| e.to_string();
    let rec = |e: sb_recorder::RecorderError| e.to_string();
    let root = node.recorder().root();
    Ok(match r {
        Request::Status => status(node),
        Request::Sensors => json!({ "sensors": node.device_info().sensors }),
        Request::Pair { seconds } => {
            let ttl = seconds.clamp(10, 3600);
            json!({ "code": show_code(&node.open_pairing(Duration::from_secs(ttl)).map_err(text)?), "seconds": ttl })
        }
        Request::ClosePairing => {
            node.close_pairing();
            json!({})
        }
        Request::Unpair { device } => {
            node.unpair(device).map_err(text)?;
            json!({})
        }
        Request::Push { device, sensor, rate_hz } => {
            node.push_stream(device, StreamId::for_sensor(SensorId(sensor)), rate_hz, rate_hz.is_some()).map_err(text)?;
            json!({})
        }
        Request::Enable { sensor, rate_hz } => json!({ "rate_hz": node.enable_sensor(SensorId(sensor), rate_hz).map_err(text)? }),
        Request::RecordStart { mode } => json!({ "session": node.start_recording(Selection::mode(mode)).map_err(text)? }),
        Request::RecordStop => {
            let session = node.stop_recording().map_err(text)?;
            let finished = node.recorder().wait_finalized(Duration::from_secs(60));
            json!({ "session": session, "finalized": finished })
        }
        Request::Sessions => {
            let all = sb_recorder::list_sessions(root).map_err(rec)?;
            let one = |s: sb_recorder::SessionSummary| match s.manifest {
                Ok(m) => json!({ "session": s.name, "bytes": s.bytes, "status": m.status, "streams": m.streams.len() }),
                Err(e) => json!({ "session": s.name, "bytes": s.bytes, "status": format!("unreadable: {e}") }),
            };
            json!({ "sessions": all.into_iter().map(one).collect::<Vec<_>>() })
        }
        Request::Verify { session } => {
            let v = sb_recorder::verify_session(root, &session).map_err(rec)?;
            json!({ "intact": v.is_intact(), "report": v })
        }
    })
}

fn status(node: &Node) -> Value {
    let i = node.device_info();
    let r = node.recorder().status();
    let peers = node.peers();
    let devices: Vec<_> = node
        .trusted()
        .iter()
        .map(|t| {
            let p = peers.iter().find(|p| p.device == t.device_id);
            json!({
                "id": t.device_id,
                "name": t.name,
                "state": p.map(|p| format!("{:?}", p.state)),
                "transport": p.and_then(|p| p.transport),
                "rtt_ms": p.and_then(|p| p.rtt_ns).map(|n| n as f64 / 1e6),
                "sending": p.map(|p| p.outgoing.len()),
                "receiving": p.map(|p| p.incoming.len()),
            })
        })
        .collect();
    json!({
        "id": i.device_id,
        "name": i.name,
        "version": i.software_version,
        "sensors": i.sensors.len(),
        "devices": devices,
        "recording": {
            "state": format!("{:?}", r.state), "session": r.session, "bytes": r.bytes,
            "dropped": r.dropped, "free_bytes": r.free_bytes, "error": r.error,
        },
    })
}
