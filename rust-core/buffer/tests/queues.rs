use sb_buffer::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

const NOW: Duration = Duration::ZERO;

#[test]
fn drop_oldest_keeps_newest_and_counts() {
    let q = BoundedQueue::new(3, 100, Overflow::DropOldest);
    for i in 0..5 {
        q.push(i, 10);
    }
    assert_eq!((q.try_pop(), q.try_pop(), q.try_pop(), q.try_pop()), (Some(2), Some(3), Some(4), None));
    let s = q.stats();
    assert_eq!((s.dropped, s.pushed, s.bytes, s.high_water_bytes), (2, 5, 0, 30));
}

#[test]
fn byte_limit_applies_and_oversize_is_rejected() {
    let q = BoundedQueue::new(100, 100, Overflow::DropOldest);
    q.push(1, 60);
    assert_eq!(q.push(2, 60), PushOutcome::Displaced(1));
    assert_eq!(q.push(3, 101), PushOutcome::Rejected);
    assert_eq!(q.try_pop(), Some(2), "an oversize item must not flush the queue");
    let r = BoundedQueue::new(1, 100, Overflow::RejectNew);
    r.push(1, 1);
    assert_eq!(r.push(2, 1), PushOutcome::Rejected);
}

#[test]
fn close_drains_then_ends_and_wakes_waiters() {
    let q = Arc::new(BoundedQueue::new(8, 100, Overflow::RejectNew));
    q.push(1, 1);
    let q2 = q.clone();
    let t = std::thread::spawn(move || {
        let start = Instant::now();
        let got = (q2.pop(Duration::from_secs(20)), q2.pop(Duration::from_secs(20)));
        (got, start.elapsed())
    });
    std::thread::sleep(Duration::from_millis(50));
    q.close();
    let (got, took) = t.join().unwrap();
    assert_eq!(got, (Some(1), None));
    assert!(took < Duration::from_secs(5));
    assert_eq!(q.push(2, 1), PushOutcome::Closed);
    assert!(q.is_drained());
}

fn q(video: usize) -> SendQueue<&'static str> {
    SendQueue::new(ClassLimits { control_items: 2, sensor_bytes: 100, sound_bytes: 100, video_bytes: video })
}
const KEY: VideoTag = VideoTag { stream: 1, sync: true };
const DELTA: VideoTag = VideoTag { stream: 1, sync: false };

#[test]
fn control_preempts_sensor_preempts_sound_preempts_video() {
    let q = q(100);
    assert!(!q.push_video("v", 1, KEY));
    q.push_sound("m", 1);
    q.push_sensor("s", 1);
    assert!(q.push_control("c"));
    let order: Vec<_> = std::iter::from_fn(|| q.pop(NOW)).map(|i| i.item).collect();
    assert_eq!(order, ["c", "s", "m", "v"]);
}

#[test]
fn sound_never_displaces_other_readings() {
    let q = q(100);
    q.push_sensor("s", 90);
    assert_eq!(q.push_sound("m1", 60), 0);
    assert_eq!(q.push_sound("m2", 60), 1, "the oldest sound goes");
    assert_eq!(q.push_sound("huge", 101), 1);
    let s = q.stats();
    assert_eq!((s.sensor_dropped, s.sound_dropped, s.sensor_bytes, s.sound_bytes), (0, 2, 90, 60));
    let order: Vec<_> = std::iter::from_fn(|| q.pop_urgent(NOW)).map(|i| i.item).collect();
    assert_eq!(order, ["s", "m2"]);
}

#[test]
fn control_overflow_is_reported_not_dropped_silently() {
    let q = q(100);
    assert!(q.push_control("1") && q.push_control("2"));
    assert!(!q.push_control("3"));
}

#[test]
fn video_overflow_discards_the_gop_until_a_keyframe() {
    let q = q(100);
    assert!(!q.push_video("k1", 60, KEY));
    assert!(!q.push_video("d1", 30, DELTA));
    assert!(q.push_video("d2", 30, DELTA), "overflow asks for a keyframe once");
    assert!(!q.push_video("d3", 1, DELTA));
    assert!(q.pop(NOW).is_none(), "undecodable leftovers are not sent");
    assert!(!q.push_video("k2", 60, KEY));
    assert!(!q.push_video("d4", 30, DELTA));
    assert_eq!(q.pop(NOW).unwrap().item, "k2");
    assert_eq!(q.pop(NOW).unwrap().item, "d4");
    assert_eq!(q.stats().video_dropped, 4);
}

#[test]
fn keyframe_replaces_backlog_and_streams_are_isolated() {
    let q = q(100);
    let other = VideoTag { stream: 2, sync: true };
    let _ = q.push_video("other", 20, other);
    let _ = q.push_video("k1", 60, KEY);
    assert!(!q.push_video("k2", 60, KEY));
    let order: Vec<_> = std::iter::from_fn(|| q.pop(NOW)).map(|i| i.item).collect();
    assert_eq!(order, ["other", "k2"]);
}

#[test]
fn video_is_not_starved_by_sensors() {
    let q = SendQueue::new(ClassLimits { control_items: 1, sensor_bytes: 1000, sound_bytes: 1000, video_bytes: 100 });
    let _ = q.push_video("v", 1, KEY);
    (0..200).for_each(|_| {
        q.push_sensor("s", 1);
    });
    let pos = std::iter::from_fn(|| q.pop(NOW)).position(|i| i.item == "v").unwrap();
    assert_eq!(pos, 32);
}
