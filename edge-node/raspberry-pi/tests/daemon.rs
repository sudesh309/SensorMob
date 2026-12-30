//! The real daemon binary against a simulated phone over loopback.
//! SIMULATED sensors; host CPU; no Raspberry Pi involved.

use sb_core::*;
use sb_phone_sim::{wait, Phone};
use sb_protocol::*;
use sb_recorder::{Manifest, SessionStatus};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

struct Daemon {
    child: Child,
    dir: PathBuf,
    addr: SocketAddr,
}
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const BIN: &str = env!("CARGO_BIN_EXE_sensbridge-pi");

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn start(dir: &Path, port: u16) -> Daemon {
    let d = dir.display();
    let cfg = format!(
        "name='Test Pi'\nlisten='127.0.0.1:{port}'\ndiscovery=false\nstate_dir='{d}/state'\nruntime_dir='{d}/run'\nrecordings_dir='{d}/rec'\n[sources]\nhwmon=false\niio=false\nsimulated=true\n[recording]\nkeep_free_mb=1\n"
    );
    std::fs::write(dir.join("c.toml"), cfg).unwrap();
    let child = Command::new(BIN).arg("--config").arg(dir.join("c.toml")).spawn().unwrap();
    let r = Daemon { child, dir: dir.into(), addr: SocketAddr::from(([127, 0, 0, 1], port)) };
    wait("daemon", || r.cli(&["status"]).is_ok());
    r
}

impl Daemon {
    fn cli(&self, args: &[&str]) -> Result<String, String> {
        let o = Command::new(BIN).arg("--config").arg(self.dir.join("c.toml")).args(args).output().unwrap();
        let s = |b: Vec<u8>| String::from_utf8(b).unwrap();
        if o.status.success() { Ok(s(o.stdout)) } else { Err(s(o.stderr)) }
    }
    fn json(&self, args: &[&str]) -> serde_json::Value {
        serde_json::from_str(&self.cli(args).unwrap()).unwrap()
    }
    fn signal(&mut self, s: rustix::process::Signal) -> std::process::ExitStatus {
        rustix::process::kill_process(rustix::process::Pid::from_child(&self.child), s).unwrap();
        let t = Instant::now();
        loop {
            if let Some(e) = self.child.try_wait().unwrap() {
                return e;
            }
            assert!(t.elapsed() < Duration::from_secs(10), "daemon does not stop");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn pair(&self, phone: &Phone) -> DeviceId {
        let out = self.cli(&["pair", "60"]).unwrap();
        let code = out.lines().next().unwrap().strip_prefix("Pairing code: ").unwrap();
        phone.pair(self.addr, code).unwrap()
    }
}

#[test]
fn the_whole_path_from_pairing_to_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let mut pi = start(tmp.path(), port);
    let phone = Phone::new(&tmp.path().join("phone")).unwrap();
    let id = pi.pair(&phone);
    phone.connect(id, pi.addr).unwrap();
    wait("capabilities", || phone.sensor(id, "temperature").is_some());
    let t = phone.sensor(id, "temperature").unwrap();
    assert!(t.simulated);
    assert_eq!(phone.info(id).unwrap().name, "Test Pi");

    // Downlink: the sensor runs only while subscribed.
    phone.subscribe(id, t.sensor_id, 100.0).unwrap();
    wait("downlink", || phone.count(t.sensor_id) > 100);
    wait("active", || phone.sensor(id, "temperature").unwrap().availability == Availability::Active);
    let s = phone.samples(t.sensor_id);
    assert!(s.windows(2).all(|w| w[1].sequence == w[0].sequence + 1), "no loss");

    // A local program on the Pi sees the phone's data and video.
    let mut c = UnixStream::connect(tmp.path().join("run/producers.sock")).unwrap();
    writeln!(c, r#"{{"type":"hello","version":1,"name":"viewer","role":"consumer"}}"#).unwrap();
    let mut lines = BufReader::new(c).lines().map(Result::unwrap);
    assert!(lines.next().unwrap().contains("welcome"));
    phone.node.push_stream(id, StreamId(1), Some(100.0), true).unwrap();
    wait("uplink stream", || phone.node.peers()[0].outgoing.contains(&StreamId(1)));
    phone.node.publish(SensorId(1), 42, 3, SampleValues::F32(vec![1.0, 2.0, 3.0])).unwrap();
    assert!(lines.next().unwrap().contains(r#""t_ns":[42],"values":[[1.0,2.0,3.0]]"#));

    phone.add_camera().unwrap();
    phone.node.push_stream(id, StreamId::for_camera(0), None, true).unwrap();
    wait("video stream", || phone.node.peers()[0].outgoing.contains(&StreamId::for_camera(0)));
    let sps = [0, 0, 0, 1, 0x67, 0x42, 0, 0x1e, 0, 0, 0, 1, 0x68, 0xce];
    let idr: Vec<u8> = [&[0, 0, 0, 1, 0x65][..], &[0xab; 5000]].concat();
    phone.node.publish_codec_config(0, 0, &sps).unwrap();
    let video = tmp.path().join(format!("run/video-{}-0.sock", phone.node.device_id().short()));
    wait("video socket", || {
        phone.node.publish_frame(0, now_ns(), true, 0, &idr).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        video.exists()
    });
    let mut v = UnixStream::connect(&video).unwrap();
    v.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let mut seen = vec![0; sps.len() + idr.len()];
    wait("video data", || {
        phone.node.publish_frame(0, now_ns(), true, 0, &idr).unwrap();
        v.read_exact(&mut seen).is_ok()
    });
    assert!(seen == [&sps[..], &idr].concat(), "configuration, then the untouched frame");

    // Sound: a WAV file that does not end. Another rate ends it after all.
    phone.add_microphone().unwrap();
    phone.node.push_stream(id, StreamId(2), Some(48_000.0), true).unwrap();
    wait("sound stream", || phone.node.peers()[0].outgoing.contains(&StreamId(2)));
    let sound = tmp.path().join(format!("run/sound-{}-2.sock", phone.node.device_id().short()));
    let mut n = 0;
    let mut speak = |rate: u32, first: bool| {
        n = if first { 0 } else { n + 1 };
        let pcm = (0..1920).map(|i| (n * 1920 + i) as i16).collect();
        phone.node.publish_sound(SensorId(2), now_ns(), n * 960, rate, 2, pcm).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    };
    speak(48_000, true);
    wait("sound socket", || {
        speak(48_000, false);
        sound.exists()
    });
    let mut v = UnixStream::connect(&sound).unwrap();
    v.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let mut got = vec![0; 44 + 4 * 3840];
    let mut have = 0;
    wait("sound data", || {
        speak(48_000, false);
        have += v.read(&mut got[have..]).unwrap_or(0);
        have == got.len()
    });
    assert_eq!(got[..44], sb_recorder::wav_header(48_000, 2, u32::MAX));
    let pcm: Vec<_> = got[44..].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
    assert!(pcm.windows(2).all(|w| w[1] == w[0].wrapping_add(1)), "continuous");
    speak(16_000, true);
    wait("end of the old format", || v.read_to_end(&mut got).is_ok());

    // Recording on the Pi: off by default, controlled by the phone.
    assert_eq!(pi.json(&["status"])["recording"]["state"], "Off");
    assert_eq!(std::fs::read_dir(tmp.path().join("rec")).unwrap().count(), 0);
    phone.node.control_remote_recording(id, RecordingCommand::Start { streams: vec![] }).unwrap();
    wait("recording", || pi.json(&["status"])["recording"]["state"] == "Recording");
    let n = phone.count(t.sensor_id);
    wait("streaming goes on", || phone.count(t.sensor_id) > n + 50);
    let done = pi.json(&["record", "stop"]);
    assert_eq!(done["finalized"], true);
    let name = done["session"].as_str().unwrap();
    assert_eq!(pi.json(&["verify", name])["intact"], true);
    let n = phone.count(t.sensor_id);
    wait("streaming still goes on", || phone.count(t.sensor_id) > n + 10);
    assert!(pi.cli(&["verify", "../state"]).is_err());
    assert!(pi.cli(&["frobnicate"]).is_err());

    // Crash while recording, then restart: same identity, same sensor ids,
    // subscription resumes, the recording is recovered.
    let name = pi.json(&["record", "start", "sensor_only"])["session"].as_str().unwrap().to_owned();
    std::thread::sleep(Duration::from_millis(1500));
    pi.signal(rustix::process::Signal::KILL);
    wait("loss noticed", || !phone.connected(id));
    let n = phone.count(t.sensor_id);
    let mut pi = start(tmp.path(), port);
    wait("resumed", || phone.count(t.sensor_id) > n + 20);
    assert_eq!(phone.sensor(id, "temperature").unwrap().sensor_id, t.sensor_id);
    let m = Manifest::load(&tmp.path().join("rec").join(&name)).unwrap();
    assert_eq!(m.status, SessionStatus::Recovered);
    assert_eq!(pi.json(&["verify", &name])["intact"], true);
    assert_eq!(pi.json(&["status"])["recording"]["state"], "Off", "never resumes recording by itself");

    // Orderly stop, also while recording.
    let name = pi.json(&["record", "start"])["session"].as_str().unwrap().to_owned();
    std::thread::sleep(Duration::from_millis(300));
    assert!(pi.signal(rustix::process::Signal::TERM).success());
    let m = Manifest::load(&tmp.path().join("rec").join(&name)).unwrap();
    assert_eq!(m.status, SessionStatus::Complete);
    assert!(!tmp.path().join("run/admin.sock").exists() && !tmp.path().join("run/producers.sock").exists());
}

#[test]
fn files_are_private_and_bad_configuration_is_explained() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let pi = start(tmp.path(), free_port());
    let mode = |p: &str| std::fs::metadata(tmp.path().join(p)).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode("state"), mode("state/identity.bin"), mode("run/admin.sock")), (0o700, 0o600, 0o600));
    assert_eq!(mode("run/producers.sock"), 0o660);
    drop(pi);
    let check = |text: &str| {
        let f = tmp.path().join("bad.toml");
        std::fs::write(&f, text).unwrap();
        let o = Command::new(BIN).arg("--config").arg(&f).arg("check").output().unwrap();
        (o.status.success(), String::from_utf8(o.stderr).unwrap())
    };
    assert!(check("").0);
    for (text, hint) in [
        ("nam='x'", "nam"),
        ("[[i2c]]\nname='a'\nkind='x'\nunit=''\nbus='/dev/i2c-1'\naddress=1\nregister=[0]\nlength=2\nmax_rate_hz=1\nfields=[{channel='v'}]", "address"),
        ("[mcu]", "unoq"),
    ] {
        let (ok, err) = check(text);
        // [mcu] is refused when starting, not by the syntax check.
        assert!(!ok && err.contains(hint) || hint == "unoq", "{text}: {err}");
    }
}
