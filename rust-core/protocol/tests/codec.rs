use proptest::prelude::*;
use sb_protocol::*;

fn header(t: MsgType) -> Header {
    Header {
        version: 1,
        msg_type: t,
        flags: 0,
        device_id: DeviceId([7; 16]),
        session_id: SessionId(0x1122334455667788),
        stream_id: StreamId(3),
        sensor_id: SensorId(3),
        sequence: 42,
        timestamp_ns: 1_000_000_007,
    }
}

fn sensor() -> SensorDescriptor {
    SensorDescriptor {
        sensor_id: SensorId(3),
        kind: SensorKind::Accelerometer,
        name: "accel".into(),
        vendor: None,
        version: Some(1),
        unit: "m/s^2".into(),
        data_type: DataType::F32,
        channels: vec!["x".into(), "y".into(), "z".into()],
        range_min: Some(-78.4),
        range_max: Some(78.4),
        resolution: None,
        power_ma: None,
        rates: RateSupport::range(1.0, 200.0),
        current_rate_hz: None,
        method: AcquisitionMethod::Simulated,
        clock: ClockDomain::LinuxBoottime,
        availability: Availability::Available,
        error: None,
        simulated: true,
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The checked-in vectors freeze the byte layout. Regenerate deliberately with
/// `SB_WRITE_VECTORS=1 cargo test -p sb-protocol` and review the diff.
#[test]
fn golden_vectors() {
    let batch = {
        let mut b = SampleBatch::new(Sample { sequence: 42, timestamp_ns: 1_000_000_007, accuracy: 3, values: SampleValues::F32(vec![1.0, -2.5, 9.81]) }).unwrap();
        b.try_push(Sample { sequence: 43, timestamp_ns: 1_005_000_007, accuracy: 3, values: SampleValues::F32(vec![1.5, -2.0, 9.80]) }).unwrap();
        b
    };
    let video = VideoFrame { codec: VideoCodec::H264, rotation_deg: 90, frame_index: 5, data: vec![0, 0, 0, 1, 0x65, 0xaa] };
    let mut vh = header(MsgType::Video);
    vh.flags = flags::KEYFRAME;
    vh.stream_id = StreamId::for_camera(0);
    vh.sensor_id = SensorId(0);
    let sub = Control::Subscribe { request_id: 9, spec: StreamSpec::Sensor { sensor_id: SensorId(3), rate_hz: 50.0 } };
    let got = serde_json::json!({
        "sensor_batch_message": hex(&Message { header: header(MsgType::SensorBatch), payload: batch.encode() }.encode().unwrap()),
        "video_message": hex(&Message { header: vh, payload: video.encode() }.encode().unwrap()),
        "control_subscribe_payload": hex(&sub.encode().unwrap()),
        "control_sensor_upsert_payload": hex(&Control::SensorUpsert { capability_version: 2, sensor: sensor() }.encode().unwrap()),
        "control_time_response_payload": hex(&Control::TimeResponse { t1: 1, t2: 300, t3: 70000 }.encode().unwrap()),
    });
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/protocol/vectors.json");
    if std::env::var_os("SB_WRITE_VECTORS").is_some() {
        std::fs::write(path, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
    }
    let want: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(got, want);
}

#[test]
fn rejects_malformed_headers() {
    let good = Message { header: header(MsgType::Control), payload: vec![1, 2, 3] }.encode().unwrap();
    assert!(Message::decode(&good).is_ok());
    for (offset, value) in [(0, 9u8), (1, 77), (3, 0x80), (7, 0xff)] {
        let mut bad = good.clone();
        bad[offset] = value;
        assert!(Message::decode(&bad).is_err(), "offset {offset}");
    }
    let mut long = good.clone();
    long.push(0);
    assert_eq!(Message::decode(&long), Err(ProtocolError::TrailingBytes { extra: 1 }));
    for n in 0..good.len() {
        assert!(Message::decode(&good[..n]).is_err());
    }
}

#[test]
fn rejects_invalid_descriptors() {
    let enc = |s: SensorDescriptor| Control::decode(&Control::SensorUpsert { capability_version: 1, sensor: s }.encode().unwrap());
    assert!(enc(sensor()).is_ok());
    assert!(enc(SensorDescriptor { simulated: false, ..sensor() }).is_err(), "simulated data must be labelled");
    assert!(enc(SensorDescriptor { sensor_id: SensorId(0), ..sensor() }).is_err());
    assert!(enc(SensorDescriptor { range_min: Some(f64::NAN), ..sensor() }).is_err());
    assert!(enc(SensorDescriptor { channels: vec![], ..sensor() }).is_err());
    assert!(enc(SensorDescriptor { name: "n".repeat(500), ..sensor() }).is_err());
}

#[test]
fn batch_refuses_gaps_and_shape_changes_without_losing_the_sample() {
    let s = |seq, ts, n: usize| Sample { sequence: seq, timestamp_ns: ts, accuracy: 0, values: SampleValues::F32(vec![0.0; n]) };
    let mut b = SampleBatch::new(s(1, 100, 3)).unwrap();
    assert_eq!(b.try_push(s(3, 200, 3)), Err(s(3, 200, 3)));
    assert_eq!(b.try_push(s(2, 99, 3)), Err(s(2, 99, 3)));
    assert_eq!(b.try_push(s(2, 200, 2)), Err(s(2, 200, 2)));
    assert_eq!(b.try_push(s(2, 100 + (1 << 32), 3)), Err(s(2, 100 + (1 << 32), 3)));
    assert!(b.try_push(s(2, 200, 3)).is_ok());
}

fn frame(len: usize) -> Message {
    Message { header: header(MsgType::Video), payload: (0..len).map(|i| i as u8).collect() }
}

#[test]
fn fragments_reassemble_out_of_order_with_duplicates() {
    let msg = frame(100_000);
    let mut parts = fragment_message(msg.clone(), 1, 1200).unwrap();
    assert!(parts.iter().all(|p| p.encode().unwrap().len() <= 1200));
    parts.reverse();
    let mut r = Reassembler::new(1_000, 8, 1 << 20);
    let mut out = None;
    for p in parts {
        for copy in [p.clone(), p] {
            if let Some(m) = r.push(copy, 0).unwrap() {
                assert!(out.replace(m).is_none(), "delivered twice");
            }
        }
    }
    assert_eq!(out.unwrap(), msg);
    assert_eq!(r.buffered_bytes(), 0);
    assert_eq!(r.stats().completed, 1);
}

#[test]
fn incomplete_messages_time_out_and_memory_is_bounded() {
    let mut r = Reassembler::new(1_000, 4, 50_000);
    for id in 0..100 {
        let mut p = fragment_message(frame(20_000), id, 1200).unwrap();
        p.pop();
        for f in p {
            r.push(f, id as u64).unwrap();
            assert!(r.buffered_bytes() <= 50_000);
        }
    }
    assert!(r.stats().evicted > 0);
    assert!(!r.expire(10_000).is_empty());
    assert_eq!(r.buffered_bytes(), 0);
}

#[test]
fn hostile_fragment_headers_are_rejected() {
    let good = fragment_message(frame(5000), 1, 1200).unwrap();
    let mut r = Reassembler::new(1_000, 4, 1 << 20);
    for (range, val) in [(6..8, vec![0u8, 0]), (8..12, vec![0xff; 4]), (4..6, vec![0xff, 0xff])] {
        let mut m = good[0].clone();
        m.payload[range].copy_from_slice(&val);
        assert!(r.push(m, 0).is_err());
    }
    r.push(good[0].clone(), 0).unwrap();
    let mut liar = good[1].clone();
    liar.payload[8..12].copy_from_slice(&4000u32.to_le_bytes());
    assert!(r.push(liar, 0).is_err());
    assert_eq!(r.stats().invalid, 4);
}

proptest! {
    #[test]
    fn decoders_never_panic(b in proptest::collection::vec(any::<u8>(), 0..400)) {
        let _ = Message::decode(&b);
        let _ = Control::decode(&b);
        let _ = SampleBatch::decode(&b);
        let _ = VideoFrame::decode(&b);
        let mut r = Reassembler::new(1, 2, 1000);
        let mut h = header(MsgType::Video);
        h.flags = flags::FRAGMENT;
        let _ = r.push(Message { header: h, payload: b }, 0);
    }

    #[test]
    fn fragmentation_round_trips(len in 0usize..20_000, mtu in 80usize..1500, id: u32) {
        let msg = frame(len);
        let mut r = Reassembler::new(1, 2, 1 << 20);
        let mut got = None;
        for f in fragment_message(msg.clone(), id, mtu).unwrap() {
            prop_assert!(f.encode().unwrap().len() <= mtu.max(HEADER_LEN + len.min(1)));
            got = r.push(f, 0).unwrap().or(got);
        }
        prop_assert_eq!(got, Some(msg));
    }

    #[test]
    fn batches_round_trip(seq in 0u64..u64::MAX / 2, ts in 0u64..u64::MAX / 2, rows in proptest::collection::vec((0u32..1_000_000, any::<i8>(), any::<[i64; 2]>()), 1..100)) {
        let mut b: Option<SampleBatch> = None;
        for (i, (d, acc, v)) in rows.iter().enumerate() {
            let s = Sample { sequence: seq + i as u64, timestamp_ns: ts + if i == 0 { 0 } else { *d as u64 }, accuracy: *acc, values: SampleValues::I64(v.to_vec()) };
            match &mut b { None => b = Some(SampleBatch::new(s).unwrap()), Some(b) => b.try_push(s).unwrap() }
        }
        let b = b.unwrap();
        prop_assert_eq!(SampleBatch::decode(&b.encode()).unwrap(), b);
    }
}
