//! One authenticated session: a reader thread, a writer thread and the state
//! they share. Sessions know nothing about reconnecting; see `connect.rs`.

use crate::node::Inner;
use crate::{lock, now_ns, Event, TelemetryQos};
use sb_buffer::{ClassLimits, SendClass, SendQueue, SendQueueStats, VideoTag};
use sb_clock::ClockEstimator;
use sb_crypto::{Established, Opener, Sealer, RECORD_OVERHEAD};
use sb_protocol::*;
use sb_transport::{read_frame, write_frame, Closer, Link, Pacer, RateController, TransportKind, DATAGRAM_MTU, MAX_FRAME};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const REPORT_INTERVAL: Duration = Duration::from_secs(1);
const PROBE_INTERVAL: Duration = Duration::from_millis(200);
const MIN_VIDEO_BPS: u32 = 200_000;
/// Authenticated peers are still limited: control messages per second.
const CONTROL_PER_SECOND: f64 = 200.0;
const CONTROL_BURST: f64 = 2000.0;

pub(crate) enum Outgoing {
    Control(Box<Control>),
    Sensor { stream: StreamId, simulated: bool, batch: SampleBatch },
    Sound { stream: StreamId, simulated: bool, sequence: u64, timestamp_ns: u64, payload: Arc<Vec<u8>> },
    Video { header_flags: u16, stream: StreamId, sequence: u64, timestamp_ns: u64, payload: Arc<Vec<u8>> },
}

struct OutStream {
    batch: Option<SampleBatch>,
    since: Instant,
    simulated: bool,
}

#[derive(Default)]
pub(crate) struct RxStream {
    pub clock: Option<ClockDomain>,
    /// Set for microphones: how many channels their blocks must have.
    pub sound_channels: Option<usize>,
    pub received: u64,
    pub missing: u64,
    pub bytes: u64,
    pub last_keyframe_request: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Counters {
    pub tx_bytes: AtomicU64,
    pub rx_bytes: AtomicU64,
    pub tx_datagrams: AtomicU64,
    pub rx_datagrams: AtomicU64,
    pub rx_rejected: AtomicU64,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Rates {
    pub tx_bps: u64,
    pub rx_bps: u64,
    pub loss_permille: u32,
    /// Smoothed acquisition-to-arrival latency and its error bound.
    pub latency_ns: Option<(u64, u64)>,
}

struct DatagramState {
    peer: Option<SocketAddr>,
    /// Peer confirmed that our datagrams arrive.
    confirmed: bool,
    probes_left: u32,
    next_probe: Instant,
    silent_intervals: u32,
}

pub(crate) struct Session {
    pub peer: DeviceId,
    pub id: SessionId,
    pub kind: TransportKind,
    pub link_peer: String,
    pub started: Instant,
    initiator: bool,
    pub version: u8,
    peer_ip: Option<std::net::IpAddr>,
    pub queue: SendQueue<Outgoing>,
    closer: Arc<dyn Closer>,
    alive: AtomicBool,
    ended: Mutex<Option<String>>,
    ended_cv: Condvar,
    pub dgram_rx: Mutex<Opener>,
    dgram_tx: Mutex<Sealer>,
    pub reassembler: Mutex<Reassembler>,
    datagram: Mutex<DatagramState>,
    out: Mutex<HashMap<StreamId, OutStream>>,
    pub rx: Mutex<HashMap<StreamId, RxStream>>,
    pub clock: Mutex<Option<ClockEstimator>>,
    last_rx_ns: AtomicU64,
    pub counters: Counters,
    pub rates: Mutex<Rates>,
    rate_control: Mutex<RateController>,
    /// Streams sent by datagram since the last peer report.
    sent_by_datagram: Mutex<HashSet<StreamId>>,
}

pub(crate) struct SessionIo {
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    rx: Opener,
    tx: Sealer,
}

impl Session {
    pub fn new(est: Established, link: Link, initiator: bool) -> (Arc<Self>, SessionIo) {
        let s = Arc::new(Self {
            peer: est.peer_id,
            id: est.session_id,
            kind: link.kind,
            link_peer: link.peer,
            started: Instant::now(),
            initiator,
            version: est.version,
            peer_ip: link.peer_addr.map(|a| a.ip()),
            queue: SendQueue::new(ClassLimits::default()),
            closer: link.closer,
            alive: AtomicBool::new(true),
            ended: Mutex::new(None),
            ended_cv: Condvar::new(),
            dgram_rx: Mutex::new(est.crypto.datagram_rx),
            dgram_tx: Mutex::new(est.crypto.datagram_tx),
            reassembler: Mutex::new(Reassembler::new(300_000_000, 32, 16 << 20)),
            datagram: Mutex::new(DatagramState {
                peer: None,
                confirmed: false,
                probes_left: 0,
                next_probe: Instant::now(),
                silent_intervals: 0,
            }),
            out: Mutex::default(),
            rx: Mutex::default(),
            clock: Mutex::new(None),
            last_rx_ns: AtomicU64::new(now_ns()),
            counters: Counters::default(),
            rates: Mutex::default(),
            rate_control: Mutex::new(RateController::new(MIN_VIDEO_BPS, u32::MAX)),
            sent_by_datagram: Mutex::default(),
        });
        (s, SessionIo { reader: link.reader, writer: link.writer, rx: est.crypto.reliable_rx, tx: est.crypto.reliable_tx })
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Relaxed)
    }

    /// Idempotent. The first reason wins.
    pub fn close(&self, reason: &str) {
        if self.alive.swap(false, Relaxed) {
            *lock(&self.ended) = Some(reason.to_owned());
            self.queue.close();
            self.closer.close();
        }
        self.ended_cv.notify_all();
    }

    /// Say goodbye, give the writer a moment to send it, then close.
    pub fn close_gracefully(&self, reason: ByeReason) {
        let _ = self.queue.push_control(Outgoing::Control(Box::new(Control::Bye { reason })));
        self.queue.close();
        self.wait_ended(Duration::from_millis(500));
        self.close(&format!("{reason:?}"));
    }

    pub fn end_reason(&self) -> Option<String> {
        lock(&self.ended).clone()
    }

    pub fn wait_ended(&self, timeout: Duration) -> bool {
        let g = lock(&self.ended);
        let r = self.ended_cv.wait_timeout_while(g, timeout, |e| e.is_none()).unwrap_or_else(|e| e.into_inner());
        r.0.is_some()
    }

    pub fn send_control(&self, c: Control) {
        if !self.queue.push_control(Outgoing::Control(Box::new(c))) && self.is_alive() {
            self.close("peer does not drain control messages");
        }
    }

    pub fn open_stream(&self, id: StreamId, simulated: bool) {
        lock(&self.out).insert(id, OutStream { batch: None, since: Instant::now(), simulated });
    }
    pub fn close_stream(&self, id: StreamId) {
        if let Some(OutStream { batch: Some(b), simulated, .. }) = lock(&self.out).remove(&id) {
            self.enqueue_batch(id, simulated, b);
        }
        self.queue.purge_video(id.0);
    }
    pub fn sends(&self, id: StreamId) -> bool {
        lock(&self.out).contains_key(&id)
    }
    pub fn queue_stats(&self) -> SendQueueStats {
        self.queue.stats()
    }
    pub fn datagram_up(&self) -> bool {
        lock(&self.datagram).confirmed
    }

    pub fn push_sample(&self, id: StreamId, s: &Sample) {
        const BUDGET: usize = DATAGRAM_MTU - RECORD_OVERHEAD - HEADER_LEN;
        let mut out = lock(&self.out);
        let Some(o) = out.get_mut(&id) else { return };
        let rejected = match &mut o.batch {
            Some(b) if b.encoded_len_with_one_more() <= BUDGET => b.try_push(s.clone()).err(),
            _ => Some(s.clone()),
        };
        if let Some(s) = rejected {
            if let Some(b) = o.batch.take() {
                self.enqueue_batch(id, o.simulated, b);
            }
            o.batch = SampleBatch::new(s).ok();
            o.since = Instant::now();
        }
    }

    pub fn push_sound(&self, stream: StreamId, sequence: u64, timestamp_ns: u64, payload: &Arc<Vec<u8>>) {
        let Some(simulated) = lock(&self.out).get(&stream).map(|o| o.simulated) else { return };
        self.queue.push_sound(Outgoing::Sound { stream, simulated, sequence, timestamp_ns, payload: payload.clone() }, 64 + payload.len());
    }

    fn enqueue_batch(&self, stream: StreamId, simulated: bool, batch: SampleBatch) {
        let bytes = 64 + batch.len() * (40 + 8 * batch.first().values.len());
        self.queue.push_sensor(Outgoing::Sensor { stream, simulated, batch }, bytes);
    }

    fn flush_batches(&self, window: Duration) {
        for (id, o) in lock(&self.out).iter_mut() {
            if o.batch.is_some() && o.since.elapsed() >= window {
                let b = o.batch.take().expect("checked");
                self.enqueue_batch(*id, o.simulated, b);
            }
        }
    }

    /// Returns true if the encoder should produce a keyframe.
    pub fn push_video(&self, stream: StreamId, sequence: u64, timestamp_ns: u64, header_flags: u16, payload: &Arc<Vec<u8>>) -> bool {
        if !self.sends(stream) {
            return false;
        }
        let sync = header_flags & (flags::KEYFRAME | flags::CODEC_CONFIG) != 0;
        let item = Outgoing::Video { header_flags, stream, sequence, timestamp_ns, payload: payload.clone() };
        self.queue.push_video(item, payload.len(), VideoTag { stream: stream.0, sync })
    }

    pub fn set_video_ceiling(&self, bps: u32) {
        *lock(&self.rate_control) = RateController::new(MIN_VIDEO_BPS, bps);
    }
    pub fn video_target_bps(&self) -> u32 {
        lock(&self.rate_control).target_bps()
    }

    // ---- datagram path -------------------------------------------------------

    pub fn on_datagram_offer(&self, port: u16) {
        if let (true, Some(ip), true) = (self.initiator, self.peer_ip, port != 0) {
            let mut d = lock(&self.datagram);
            d.peer = Some(SocketAddr::new(ip, port));
            d.probes_left = 25;
            d.next_probe = Instant::now();
        }
    }

    /// Called for every authenticated datagram; follows address changes.
    pub fn on_datagram_from(&self, from: SocketAddr) {
        self.last_rx_ns.store(now_ns(), Relaxed);
        let mut d = lock(&self.datagram);
        if d.peer != Some(from) {
            d.peer = Some(from);
            if !d.confirmed {
                d.probes_left = 25;
                d.next_probe = Instant::now();
            }
        }
    }

    pub fn on_datagram_confirmed(&self) -> bool {
        let mut d = lock(&self.datagram);
        d.silent_intervals = 0;
        d.probes_left = 0;
        !std::mem::replace(&mut d.confirmed, true)
    }

    fn send_datagram(&self, inner: &Inner, to: SocketAddr, msg: &Message) {
        let (Ok(plain), Some(sock)) = (msg.encode(), inner.udp_socket()) else { return };
        // Seal and send under one lock so counters leave in order.
        let mut tx = lock(&self.dgram_tx);
        match tx.seal(&plain) {
            Ok(rec) => {
                // Local buffer exhaustion is equivalent to loss on the wire.
                if sock.send_to(&rec, to).is_ok() {
                    self.counters.tx_bytes.fetch_add(rec.len() as u64, Relaxed);
                    self.counters.tx_datagrams.fetch_add(1, Relaxed);
                }
            }
            Err(_) => {
                drop(tx);
                self.close("datagram keys exhausted");
            }
        }
    }

    fn header(&self, inner: &Inner, msg_type: MsgType, flags: u16, stream: StreamId, sequence: u64, timestamp_ns: u64) -> Header {
        Header {
            version: self.version,
            msg_type,
            flags,
            device_id: inner.device_id,
            session_id: self.id,
            stream_id: stream,
            sensor_id: stream.sensor().unwrap_or_default(),
            sequence,
            timestamp_ns,
        }
    }

    // ---- writer --------------------------------------------------------------

    pub fn run_writer(self: &Arc<Self>, inner: &Inner, w: &mut dyn Write, tx: &mut Sealer) {
        let mut st = WriterState {
            control_seq: 0,
            message_id: 0,
            fragments: VecDeque::new(),
            pacer: Pacer::new(1e6, 32 * 1024),
            next_report: Instant::now() + REPORT_INTERVAL,
            next_time: Instant::now(),
            time_sent: 0,
            last_bytes: (0, 0),
        };
        while self.is_alive() {
            self.flush_batches(inner.tuning.batch_window);
            self.housekeep(inner, &mut st);
            // Pace video fragments, but keep serving urgent traffic meanwhile.
            let item = if let Some((to, m)) = st.fragments.front() {
                let wait = st.pacer.reserve(0, Instant::now());
                if wait.is_zero() {
                    st.pacer.reserve(m.payload.len() + HEADER_LEN + RECORD_OVERHEAD, Instant::now());
                    self.send_datagram(inner, *to, m);
                    st.fragments.pop_front();
                    self.queue.pop_urgent(Duration::ZERO)
                } else {
                    self.queue.pop_urgent(wait.min(Duration::from_millis(5)))
                }
            } else {
                self.queue.pop(self.idle_wait(inner))
            };
            let Some(item) = item else {
                if self.queue.is_closed() && st.fragments.is_empty() {
                    break;
                }
                continue;
            };
            let r = self.transmit(inner, w, tx, &mut st, item.class, item.item);
            if let Err(e) = r {
                self.close(&format!("send failed: {e}"));
            }
        }
        self.close("closed");
    }

    fn idle_wait(&self, inner: &Inner) -> Duration {
        let batching = lock(&self.out).values().any(|o| o.batch.is_some());
        if batching {
            inner.tuning.batch_window / 2
        } else {
            // Bounds how late a first sample of a new batch can be noticed.
            inner.tuning.batch_window
        }
    }

    fn transmit(&self, inner: &Inner, w: &mut dyn Write, tx: &mut Sealer, st: &mut WriterState, class: SendClass, item: Outgoing) -> Result<(), String> {
        let udp = {
            let d = lock(&self.datagram);
            d.peer.filter(|_| d.confirmed)
        };
        let (msg, datagram) = match item {
            Outgoing::Control(c) => {
                st.control_seq += 1;
                let c = match *c {
                    // Stamp as late as possible for accurate offsets.
                    Control::TimeResponse { t1, t2, .. } => Control::TimeResponse { t1, t2, t3: now_ns() },
                    Control::TimeRequest { .. } => Control::TimeRequest { t1: now_ns() },
                    c => c,
                };
                let payload = c.encode().map_err(|e| e.to_string())?;
                (Message { header: self.header(inner, MsgType::Control, 0, StreamId(0), st.control_seq, now_ns()), payload }, None)
            }
            Outgoing::Sensor { stream, simulated, batch } => {
                let f = if simulated { flags::SIMULATED } else { 0 };
                let h = self.header(inner, MsgType::SensorBatch, f, stream, batch.first().sequence, batch.first().timestamp_ns);
                let low = inner.telemetry_qos() == TelemetryQos::LowLatency;
                (Message { header: h, payload: batch.encode() }, udp.filter(|_| low))
            }
            Outgoing::Sound { stream, simulated, sequence, timestamp_ns, payload } => {
                let f = if simulated { flags::SIMULATED } else { 0 };
                let h = self.header(inner, MsgType::Sound, f, stream, sequence, timestamp_ns);
                let low = inner.telemetry_qos() == TelemetryQos::LowLatency;
                (Message { header: h, payload: payload.to_vec() }, udp.filter(|_| low))
            }
            Outgoing::Video { header_flags, stream, sequence, timestamp_ns, payload } => {
                let h = self.header(inner, MsgType::Video, header_flags, stream, sequence, timestamp_ns);
                (Message { header: h, payload: payload.to_vec() }, udp)
            }
        };
        let Some(to) = datagram else {
            let rec = tx.seal(&msg.encode().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            write_frame(w, &rec).map_err(|e| e.to_string())?;
            self.counters.tx_bytes.fetch_add(rec.len() as u64 + 4, Relaxed);
            return Ok(());
        };
        lock(&self.sent_by_datagram).insert(msg.header.stream_id);
        st.message_id = st.message_id.wrapping_add(1);
        let parts = fragment_message(msg, st.message_id, DATAGRAM_MTU - RECORD_OVERHEAD).map_err(|e| e.to_string())?;
        if class == SendClass::Video {
            // Leave headroom above the encoder rate so frames do not queue up.
            st.pacer.set_rate(self.video_target_bps().min(200_000_000) as f64 / 8.0 * 2.5);
            st.fragments.extend(parts.into_iter().map(|p| (to, p)));
        } else {
            parts.iter().for_each(|p| self.send_datagram(inner, to, p));
        }
        Ok(())
    }

    /// Periodic work, run between messages by the writer thread.
    fn housekeep(&self, inner: &Inner, st: &mut WriterState) {
        let now = Instant::now();
        if now >= st.next_time {
            // Quick burst first, so a usable clock estimate exists early.
            st.time_sent += 1;
            st.next_time = now + if st.time_sent < 8 { Duration::from_millis(50) } else { Duration::from_secs(1) };
            self.send_control(Control::TimeRequest { t1: 0 });
        }
        {
            let mut d = lock(&self.datagram);
            if let (Some(to), true) = (d.peer, d.probes_left > 0 && now >= d.next_probe) {
                d.probes_left -= 1;
                d.next_probe = now + PROBE_INTERVAL;
                drop(d);
                if let Ok(payload) = Control::DatagramProbe.encode() {
                    let h = self.header(inner, MsgType::Control, 0, StreamId(0), 0, now_ns());
                    self.send_datagram(inner, to, &Message { header: h, payload });
                }
            }
        }
        if now < st.next_report {
            return;
        }
        let secs = (REPORT_INTERVAL + (now - st.next_report)).as_secs_f64();
        st.next_report = now + REPORT_INTERVAL;
        let silent = Duration::from_nanos(now_ns().saturating_sub(self.last_rx_ns.load(Relaxed)));
        if silent > inner.tuning.link_timeout {
            self.close("no data from peer");
            return;
        }
        if self.initiator && self.started.elapsed() > inner.tuning.session_lifetime {
            self.send_control(Control::Bye { reason: ByeReason::SessionExpired });
            self.queue.close();
            return;
        }
        let expired = lock(&self.reassembler).expire(now_ns());
        for h in expired.iter().filter(|h| h.msg_type == MsgType::Video) {
            self.request_keyframe(h.stream_id);
        }
        let mut reports = Vec::new();
        let (mut got, mut lost) = (0, 0);
        for (id, r) in lock(&self.rx).iter_mut() {
            if r.received + r.missing > 0 {
                reports.push(StreamReport { stream_id: *id, received: r.received, missing: r.missing, bytes: r.bytes });
                got += r.received;
                lost += r.missing;
                (r.received, r.missing, r.bytes) = (0, 0, 0);
            }
        }
        if !reports.is_empty() {
            self.send_control(Control::StreamReports(reports));
        }
        let (t, r) = (self.counters.tx_bytes.load(Relaxed), self.counters.rx_bytes.load(Relaxed));
        let mut rates = lock(&self.rates);
        rates.tx_bps = ((t - st.last_bytes.0) as f64 * 8.0 / secs) as u64;
        rates.rx_bps = ((r - st.last_bytes.1) as f64 * 8.0 / secs) as u64;
        rates.loss_permille = (lost * 1000 / (got + lost).max(1)) as u32;
        st.last_bytes = (t, r);
        drop(rates);
        self.check_datagram_health(inner);
    }

    /// UDP can stop working mid-session (firewall, roaming). If the peer has
    /// not reported any stream we send by datagram, fall back to the link.
    fn check_datagram_health(&self, inner: &Inner) {
        let outstanding = !lock(&self.sent_by_datagram).is_empty();
        let mut d = lock(&self.datagram);
        if !d.confirmed || !outstanding {
            d.silent_intervals = 0;
            return;
        }
        d.silent_intervals += 1;
        if d.silent_intervals >= 4 {
            d.confirmed = false;
            d.silent_intervals = 0;
            d.probes_left = 150;
            d.next_probe = Instant::now() + Duration::from_secs(2);
            drop(d);
            lock(&self.sent_by_datagram).clear();
            inner.emit(Event::DatagramPath { device: self.peer, up: false });
        }
    }

    /// Peer feedback on what we send; drives congestion control.
    pub fn on_reports(&self, reports: &[StreamReport]) -> Option<u32> {
        lock(&self.datagram).silent_intervals = 0;
        let mut sent = lock(&self.sent_by_datagram);
        for r in reports {
            sent.remove(&r.stream_id);
        }
        drop(sent);
        let video: Vec<_> = reports.iter().filter(|r| r.stream_id.is_camera()).collect();
        if video.is_empty() {
            return None;
        }
        let (got, lost) = video.iter().fold((0, 0), |a, r| (a.0 + r.received, a.1 + r.missing));
        let q = self.queue.stats().fill_permille;
        lock(&self.rate_control).on_report(got, lost, q)
    }

    pub fn request_keyframe(&self, stream: StreamId) {
        let mut rx = lock(&self.rx);
        let Some(s) = rx.get_mut(&stream) else { return };
        if s.last_keyframe_request.is_none_or(|t| t.elapsed() > Duration::from_millis(500)) {
            s.last_keyframe_request = Some(Instant::now());
            drop(rx);
            self.send_control(Control::KeyframeRequest { stream_id: stream });
        }
    }

    // ---- reader --------------------------------------------------------------

    pub fn run_reader(self: &Arc<Self>, inner: &Arc<Inner>, r: &mut dyn Read, rx: &mut Opener) {
        let (mut tokens, mut at) = (CONTROL_BURST, Instant::now());
        let reason = loop {
            let rec = match read_frame(r, MAX_FRAME) {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break "connection closed by peer".to_owned(),
                Err(e) => break format!("receive failed: {e}"),
            };
            let msg = match rx.open(&rec).map_err(|e| e.to_string()).and_then(|p| Message::decode(&p).map_err(|e| e.to_string())) {
                Ok(m) => m,
                // An ordered link never corrupts records by accident.
                Err(e) => break e,
            };
            self.last_rx_ns.store(now_ns(), Relaxed);
            self.counters.rx_bytes.fetch_add(rec.len() as u64 + 4, Relaxed);
            if msg.header.msg_type == MsgType::Control {
                let now = Instant::now();
                tokens = (tokens + (now - at).as_secs_f64() * CONTROL_PER_SECOND).min(CONTROL_BURST) - 1.0;
                at = now;
                if tokens < 0.0 {
                    break "peer floods control messages".to_owned();
                }
            }
            if let Err(e) = inner.on_message(self, msg, false) {
                break e;
            }
            if !self.is_alive() {
                break "closed".to_owned();
            }
        };
        self.close(&reason);
    }
}

struct WriterState {
    control_seq: u64,
    message_id: u32,
    fragments: VecDeque<(SocketAddr, Message)>,
    pacer: Pacer,
    next_report: Instant,
    next_time: Instant,
    time_sent: u32,
    last_bytes: (u64, u64),
}

/// Run both directions until the session ends. Blocks the calling thread.
pub(crate) fn run(inner: &Arc<Inner>, s: &Arc<Session>, io: SessionIo) {
    let SessionIo { mut reader, mut writer, mut rx, mut tx } = io;
    let (i2, s2) = (inner.clone(), s.clone());
    let spawned = std::thread::Builder::new().name("sb-writer".into()).spawn(move || {
        s2.run_writer(&i2, &mut writer, &mut tx);
    });
    match spawned {
        Ok(h) => {
            s.run_reader(inner, &mut reader, &mut rx);
            let _ = h.join();
        }
        Err(e) => s.close(&format!("cannot start writer: {e}")),
    }
}
