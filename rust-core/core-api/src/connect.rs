//! Handshakes, the listener and the per-peer connection supervisor.

use crate::node::Inner;
use crate::session::{self, Session, SessionIo};
use crate::{lock, ConnectionState, CoreError};
use sb_crypto::{CryptoError, Established, HandshakeMode, Initiator, PairingCode, Responder, ResponderNext, MAX_HANDSHAKE_MESSAGE};
use sb_protocol::DeviceId;
use sb_transport::{link_from_tcp, read_frame, with_deadline, write_frame, Backoff, Link, LinkProvider, RateLimiter};
use std::net::{IpAddr, TcpListener};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const CONFIRM: &[u8] = b"sensbridge key confirmation";
const MAX_HANDSHAKES: usize = 16;

pub(crate) struct PairingWindow {
    pub code: PairingCode,
    pub expires: Instant,
    pub attempts_left: u32,
}

type Ready = (Arc<Session>, SessionIo);

/// Exchange one record each way: proves the peer holds the session keys.
fn confirm(link: &mut Link, est: &mut Established) -> Result<(), CoreError> {
    write_frame(&mut link.writer, &est.crypto.reliable_tx.seal(CONFIRM)?)?;
    let got = est.crypto.reliable_rx.open(&read_frame(&mut link.reader, MAX_HANDSHAKE_MESSAGE)?)?;
    if got != CONFIRM {
        return Err(CryptoError::Handshake.into());
    }
    Ok(())
}

fn initiate(inner: &Inner, link: &mut Link, mut init: Initiator) -> Result<Established, CoreError> {
    let closer = link.closer.clone();
    let started = Instant::now();
    let mut accepted = false;
    let r = with_deadline(&closer, inner.tuning.handshake_timeout, || {
        write_frame(&mut link.writer, &init.client_hello())?;
        let sh = read_frame(&mut link.reader, MAX_HANDSHAKE_MESSAGE)?;
        let m1 = init.on_server_hello(&inner.identity, &sh)?;
        accepted = true;
        write_frame(&mut link.writer, &m1)?;
        let m2 = read_frame(&mut link.reader, MAX_HANDSHAKE_MESSAGE)?;
        let (mut est, m3) = init.on_message2(&m2)?;
        if let Some(m3) = m3 {
            write_frame(&mut link.writer, &m3)?;
        }
        confirm(link, &mut est)?;
        Ok(est)
    });
    use std::io::ErrorKind::*;
    let hung_up = |e: &std::io::Error| matches!(e.kind(), UnexpectedEof | ConnectionReset | ConnectionAborted | BrokenPipe);
    match r {
        Err(CoreError::Io(e)) if accepted && hung_up(&e) && started.elapsed() < inner.tuning.handshake_timeout => Err(CoreError::Refused),
        r => r,
    }
}

/// Pair with the device behind `link`. The link is closed afterwards; normal
/// sessions use a separate handshake with the now-pinned keys.
pub(crate) fn pair(inner: &Inner, mut link: Link, code: PairingCode) -> Result<DeviceId, CoreError> {
    let r = initiate(inner, &mut link, Initiator::pair(code, &inner.name()));
    link.closer.close();
    let est = r?;
    if est.peer_id == inner.device_id {
        return Err(CoreError::Invalid("cannot pair a device with itself"));
    }
    inner.add_trusted(&est.peer_public_key, &est.peer_name)?;
    Ok(est.peer_id)
}

/// Open an authenticated session to an already paired device.
pub(crate) fn open(inner: &Inner, mut link: Link, peer: DeviceId) -> Result<Ready, CoreError> {
    let key = lock(&inner.trust).get(&peer).map(|p| p.public_key).ok_or(CoreError::NotPaired(peer))?;
    let r = initiate(inner, &mut link, Initiator::session(key, &inner.name()).limit_version(inner.tuning.max_protocol));
    let est = r.inspect_err(|_| link.closer.close())?;
    Ok(Session::new(est, link, true))
}

/// Serve one incoming link: pairing, or a session that runs to completion on
/// the calling thread. `handshake_done` fires once unauthenticated work ends.
pub(crate) fn accept(inner: &Arc<Inner>, mut link: Link, handshake_done: impl FnOnce()) -> Result<(), CoreError> {
    let closer = link.closer.clone();
    let r = with_deadline(&closer, inner.tuning.handshake_timeout, || respond(inner, &mut link));
    handshake_done();
    let (est, mode) = r.inspect_err(|_| closer.close())?;
    if mode == HandshakeMode::Pair {
        closer.close();
        *lock(&inner.pairing) = None; // one-time code
        inner.add_trusted(&est.peer_public_key, &est.peer_name)?;
        return Ok(());
    }
    let (s, io) = Session::new(est, link, false);
    inner.install_session(&s);
    session::run(inner, &s, io);
    inner.session_ended(&s);
    Ok(())
}

fn respond(inner: &Inner, link: &mut Link) -> Result<(Established, HandshakeMode), CoreError> {
    let hello = read_frame(&mut link.reader, MAX_HANDSHAKE_MESSAGE)?;
    let code = inner.pairing_code();
    let (sh, r) = Responder::accept(&inner.identity, &hello, code.as_ref(), &inner.name())?;
    write_frame(&mut link.writer, &sh)?;
    let r = r.map_err(CryptoError::Rejected)?;
    let mode = r.mode();
    let m1 = read_frame(&mut link.reader, MAX_HANDSHAKE_MESSAGE)?;
    let (m2, next) = r.on_message1(&m1, |k| lock(&inner.trust).is_trusted(k))?;
    write_frame(&mut link.writer, &m2)?;
    let mut est = match next {
        ResponderNext::Done(e) => *e,
        ResponderNext::AwaitMessage3(r) => {
            let m3 = read_frame(&mut link.reader, MAX_HANDSHAKE_MESSAGE)?;
            // Only a wrong code gets here, so only this costs an attempt.
            r.on_message3(&m3).inspect_err(|_| inner.pairing_attempt_failed())?
        }
    };
    confirm(link, &mut est)?;
    Ok((est, mode))
}

/// Accept loop. Unauthenticated work is bounded by a per-address rate limit
/// and a global cap on concurrent handshakes.
pub(crate) fn listen(inner: Arc<Inner>, l: TcpListener) {
    let t = &inner.tuning;
    let mut limiter: RateLimiter<IpAddr> = RateLimiter::new(t.handshake_burst, t.handshake_per_second, 1024);
    let busy = Arc::new(AtomicUsize::new(0));
    for s in l.incoming() {
        if inner.stopping() {
            return;
        }
        let Ok(s) = s else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let Ok(addr) = s.peer_addr() else { continue };
        if !limiter.allow(&addr.ip(), Instant::now()) || busy.load(Ordering::Relaxed) >= MAX_HANDSHAKES {
            log::warn!("refusing connection from {}: too many attempts", addr.ip());
            continue;
        }
        let Ok(link) = link_from_tcp(s) else { continue };
        busy.fetch_add(1, Ordering::Relaxed);
        let (inner, busy2) = (inner.clone(), busy.clone());
        let r = std::thread::Builder::new().name("sb-accept".into()).spawn(move || {
            let slot = Slot(busy2);
            let peer = link.peer.clone();
            if let Err(e) = accept(&inner, link, move || drop(slot)) {
                log::info!("handshake with {peer} failed: {e}");
            }
        });
        if r.is_err() {
            busy.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// Handshake slot, released when the handshake (not the session) is over.
struct Slot(Arc<AtomicUsize>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) struct Supervisor {
    stop: AtomicBool,
    replaced: AtomicBool,
    lock: Mutex<()>,
    wake: Condvar,
}

impl Supervisor {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.wake.notify_all();
    }
    /// Stop because another supervisor takes over and now reports the state.
    pub fn replace(&self) {
        self.replaced.store(true, Ordering::Relaxed);
        self.stop();
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    fn sleep(&self, d: Duration) {
        let g = lock(&self.lock);
        let _ = self.wake.wait_timeout_while(g, d, |_| !self.stopped());
    }
}

/// Keep `peer` connected until told otherwise, preferring earlier providers.
pub(crate) fn supervise(inner: Arc<Inner>, peer: DeviceId, providers: Vec<Arc<dyn LinkProvider>>) -> std::io::Result<Arc<Supervisor>> {
    let sup = Arc::new(Supervisor { stop: AtomicBool::new(false), replaced: AtomicBool::new(false), lock: Mutex::new(()), wake: Condvar::new() });
    let s = sup.clone();
    std::thread::Builder::new().name("sb-connect".into()).spawn(move || supervisor_loop(&inner, peer, &providers, &s))?;
    Ok(sup)
}

fn supervisor_loop(inner: &Arc<Inner>, peer: DeviceId, providers: &[Arc<dyn LinkProvider>], sup: &Supervisor) {
    let mut backoff = Backoff::new(inner.tuning.reconnect_min, inner.tuning.reconnect_max);
    let done = || sup.stopped() || inner.stopping();
    let mut first = true;
    while !done() {
        inner.set_state(peer, if first { ConnectionState::Connecting } else { ConnectionState::Reconnecting }, None);
        first = false;
        match try_connect(inner, peer, providers) {
            Err(e) => {
                inner.set_state(peer, ConnectionState::Reconnecting, Some(e.to_string()));
                if matches!(e, CoreError::NotPaired(_)) {
                    break;
                }
            }
            Ok((mut session, mut rank)) => {
                let mut next_upgrade = Instant::now() + inner.tuning.upgrade_interval;
                while !session.wait_ended(Duration::from_millis(200)) {
                    if done() {
                        break;
                    }
                    // Make before break: the better link is authenticated and
                    // installed first, then the old session is closed.
                    if rank > 0 && Instant::now() >= next_upgrade {
                        next_upgrade = Instant::now() + inner.tuning.upgrade_interval;
                        if let Ok((better, r)) = try_connect(inner, peer, &providers[..rank]) {
                            (session, rank) = (better, r);
                        }
                    }
                }
                if session.started.elapsed() > Duration::from_secs(5) {
                    backoff.reset();
                }
            }
        }
        if !done() {
            sup.sleep(backoff.next_delay());
        }
    }
    if sup.stopped() && !sup.replaced.load(Ordering::Relaxed) {
        inner.set_state(peer, ConnectionState::Disconnected, None);
    }
}

fn try_connect(inner: &Arc<Inner>, peer: DeviceId, providers: &[Arc<dyn LinkProvider>]) -> Result<(Arc<Session>, usize), CoreError> {
    let mut last = CoreError::Invalid("no address or transport known for this device");
    for (rank, p) in providers.iter().enumerate() {
        match p.connect().map_err(CoreError::from).and_then(|l| open(inner, l, peer)) {
            Ok((s, io)) => {
                let (i2, s2) = (inner.clone(), s.clone());
                // Install before returning so callers see a live session.
                inner.install_session(&s);
                std::thread::Builder::new().name("sb-reader".into()).spawn(move || {
                    session::run(&i2, &s2, io);
                    i2.session_ended(&s2);
                })?;
                return Ok((s, rank));
            }
            Err(e) => {
                log::debug!("{:?} connection to {} failed: {e}", p.kind(), peer.short());
                last = e;
            }
        }
    }
    Err(last)
}
