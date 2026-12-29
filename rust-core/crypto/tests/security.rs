use sb_crypto::*;
use std::time::Duration;

fn ids() -> (Identity, Identity) {
    (Identity::generate().unwrap(), Identity::generate().unwrap())
}

fn session(a: &Identity, b: &Identity, trusted: bool) -> Result<(Established, Established), CryptoError> {
    let mut i = Initiator::session(*b.public_key(), "phone");
    let (sh, r) = Responder::accept(b, &i.client_hello(), None, "pi")?;
    let m1 = i.on_server_hello(a, &sh)?;
    let (m2, next) = r.unwrap().on_message1(&m1, |k| trusted && k == a.public_key())?;
    let ResponderNext::Done(re) = next else { panic!("IK has two messages") };
    let (ie, m3) = i.on_message2(&m2)?;
    assert!(m3.is_none());
    Ok((ie, *re))
}

fn pair(a: &Identity, b: &Identity, ca: &PairingCode, cb: &PairingCode) -> Result<(Established, Established), CryptoError> {
    let mut i = Initiator::pair(ca.clone(), "phone");
    let (sh, r) = Responder::accept(b, &i.client_hello(), Some(cb), "pi")?;
    let m1 = i.on_server_hello(a, &sh)?;
    let (m2, next) = r.unwrap().on_message1(&m1, |_| false)?;
    let ResponderNext::AwaitMessage3(r) = next else { panic!("XX has three messages") };
    let (ie, m3) = i.on_message2(&m2)?;
    Ok((ie, r.on_message3(&m3.unwrap())?))
}

#[test]
fn pairing_authenticates_both_identities() {
    let (a, b) = ids();
    let code = PairingCode::generate().unwrap();
    let (mut ie, mut re) = pair(&a, &b, &code, &code).unwrap();
    assert_eq!((ie.peer_id, re.peer_id), (b.device_id(), a.device_id()));
    assert_eq!((ie.peer_name.as_str(), re.peer_name.as_str()), ("pi", "phone"));
    assert_eq!(ie.session_id, re.session_id);
    let rec = ie.crypto.reliable_tx.seal(b"hello").unwrap();
    assert_eq!(re.crypto.reliable_rx.open(&rec).unwrap(), b"hello");
}

#[test]
fn wrong_pairing_code_fails() {
    let (a, b) = ids();
    let r = pair(&a, &b, &PairingCode::generate().unwrap(), &PairingCode::generate().unwrap());
    assert!(matches!(r, Err(CryptoError::Handshake)));
}

/// A relay that knows neither static key nor the code cannot sit in between.
#[test]
fn mitm_during_pairing_is_detected() {
    let (a, b) = ids();
    let mallory = Identity::generate().unwrap();
    let code = PairingCode::generate().unwrap();
    let guess = PairingCode::generate().unwrap();
    // Phone talks to Mallory, who had to guess the code.
    assert!(pair(&a, &mallory, &code, &guess).is_err());
    // Mallory talks to the Pi with the same guess.
    assert!(pair(&mallory, &b, &guess, &code).is_err());
}

#[test]
fn pairing_is_refused_when_not_enabled() {
    let (a, b) = ids();
    let mut i = Initiator::pair(PairingCode::generate().unwrap(), "x");
    let (sh, r) = Responder::accept(&b, &i.client_hello(), None, "pi").unwrap();
    assert_eq!(r.err(), Some(RejectReason::PairingClosed));
    assert!(matches!(i.on_server_hello(&a, &sh), Err(CryptoError::Rejected(RejectReason::PairingClosed))));
}

#[test]
fn untrusted_or_impersonating_peers_cannot_open_sessions() {
    let (a, b) = ids();
    assert!(matches!(session(&a, &b, false), Err(CryptoError::UntrustedPeer)));
    // Initiator pinned b's key but reaches somebody else.
    let mallory = Identity::generate().unwrap();
    let mut i = Initiator::session(*b.public_key(), "phone");
    let (sh, r) = Responder::accept(&mallory, &i.client_hello(), None, "pi").unwrap();
    let m1 = i.on_server_hello(&a, &sh).unwrap();
    assert!(r.unwrap().on_message1(&m1, |_| true).is_err());
}

#[test]
fn hello_tampering_breaks_the_handshake() {
    let (a, b) = ids();
    let mut i = Initiator::session(*b.public_key(), "phone");
    let mut seen_by_server = i.client_hello();
    seen_by_server[6] = 9; // claim a higher max version; still negotiable
    let (sh, r) = Responder::accept(&b, &seen_by_server, None, "pi").unwrap();
    let m1 = i.on_server_hello(&a, &sh).unwrap();
    assert!(r.unwrap().on_message1(&m1, |_| true).is_err());

    let mut none = i.client_hello();
    (none[5], none[6]) = (200, 201);
    assert_eq!(Responder::accept(&b, &none, None, "pi").unwrap().1.err(), Some(RejectReason::Version));
}

#[test]
fn sessions_use_fresh_directional_keys() {
    let (a, b) = ids();
    let (mut i1, mut r1) = session(&a, &b, true).unwrap();
    let (mut i2, mut r2) = session(&a, &b, true).unwrap();
    assert_ne!(i1.session_id, i2.session_id);
    let rec = i1.crypto.reliable_tx.seal(b"secret").unwrap();
    assert!(!rec.windows(6).any(|w| w == b"secret"));
    assert!(r2.crypto.reliable_rx.open(&rec).is_err(), "other session");
    assert!(i1.crypto.reliable_rx.open(&rec).is_err(), "reflected");
    assert!(r1.crypto.datagram_rx.open(&rec).is_err(), "other channel");
    assert!(r1.crypto.reliable_rx.open(&rec).is_ok());
    let _ = (i2.crypto.reliable_tx.seal(b"").unwrap(), r1.crypto.reliable_tx.seal(b"").unwrap());
}

#[test]
fn every_modified_bit_is_rejected() {
    let (a, b) = ids();
    let (mut i, mut r) = session(&a, &b, true).unwrap();
    let rec = i.crypto.datagram_tx.seal(b"payload").unwrap();
    for bit in 0..rec.len() * 8 {
        let mut bad = rec.clone();
        bad[bit / 8] ^= 1 << (bit % 8);
        assert!(r.crypto.datagram_rx.open(&bad).is_err(), "bit {bit}");
    }
    for n in 0..rec.len() {
        assert!(r.crypto.datagram_rx.open(&rec[..n]).is_err());
    }
    assert_eq!(r.crypto.datagram_rx.open(&rec).unwrap(), b"payload", "forgeries must not consume the counter");
}

#[test]
fn replays_are_rejected_on_both_channels() {
    let (a, b) = ids();
    let (mut i, mut r) = session(&a, &b, true).unwrap();
    let d: Vec<_> = (0..5u8).map(|n| i.crypto.datagram_tx.seal(&[n]).unwrap()).collect();
    for n in [4usize, 0, 2, 1, 3] {
        assert_eq!(r.crypto.datagram_rx.open(&d[n]).unwrap(), [n as u8]);
        assert!(matches!(r.crypto.datagram_rx.open(&d[n]), Err(CryptoError::Replay)));
    }
    let c: Vec<_> = (0..3u8).map(|n| i.crypto.reliable_tx.seal(&[n]).unwrap()).collect();
    r.crypto.reliable_rx.open(&c[0]).unwrap();
    assert!(matches!(r.crypto.reliable_rx.open(&c[2]), Err(CryptoError::Replay)), "skipped record");
    assert!(matches!(r.crypto.reliable_rx.open(&c[0]), Err(CryptoError::Replay)));
    r.crypto.reliable_rx.open(&c[1]).unwrap();
}

#[test]
fn keys_rotate_and_survive_loss_across_epochs() {
    let (a, b) = ids();
    let (mut i, mut r) = session(&a, &b, true).unwrap();
    let p = RotationPolicy { max_records: 10, max_age: Duration::from_secs(3600) };
    i.crypto.datagram_tx.set_policy(p);
    i.crypto.reliable_tx.set_policy(p);
    let recs: Vec<_> = (0..60u8).map(|n| i.crypto.datagram_tx.seal(&[n]).unwrap()).collect();
    assert_eq!(i.crypto.datagram_tx.epoch(), 5);
    let mut open = |n: usize| r.crypto.datagram_rx.open(&recs[n]);
    open(0).unwrap();
    open(12).unwrap(); // epoch 1
    open(9).unwrap(); // epoch 0 straggler
    assert!(matches!(open(9), Err(CryptoError::Replay)));
    open(45).unwrap(); // epochs 2 and 3 lost entirely
    open(15).unwrap(); // the last epoch actually used is still accepted
    assert!(open(5).is_err(), "epoch 0 key is gone");
    for n in 0..35u8 {
        let rec = i.crypto.reliable_tx.seal(&[n]).unwrap();
        assert_eq!(r.crypto.reliable_rx.open(&rec).unwrap(), [n]);
    }
}

#[test]
fn identity_and_trust_files_round_trip_privately() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (kp, tp) = (dir.path().join("a/identity.key"), dir.path().join("trust.json"));
    let id = Identity::load_or_create(&kp).unwrap();
    assert_eq!(Identity::load_or_create(&kp).unwrap().device_id(), id.device_id());
    assert_eq!(std::fs::metadata(&kp).unwrap().permissions().mode() & 0o777, 0o600);
    std::fs::write(&kp, b"short").unwrap();
    assert!(Identity::load_or_create(&kp).is_err(), "a corrupt identity must not be silently replaced");

    let mut t = TrustStore::open(&tp).unwrap();
    let peer = t.add(*id.public_key(), "Pi", 1).unwrap();
    t.rename(&peer, "Lab Pi").unwrap();
    let t2 = TrustStore::open(&tp).unwrap();
    assert_eq!(t2.get(&peer).unwrap().name, "Lab Pi");
    assert!(t2.is_trusted(id.public_key()));
    t.remove(&peer).unwrap();
    assert!(!TrustStore::open(&tp).unwrap().is_trusted(id.public_key()));
    let forged = std::fs::read_to_string(&tp).unwrap();
    assert_eq!(forged.trim(), "[]");
}
