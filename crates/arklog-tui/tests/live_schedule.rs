use arklog::LiveSchedule;
use std::time::{Duration, Instant};

#[test]
fn busy_capture_never_sleeps_for_an_idle_poll_and_still_yields_frames() {
    let now = Instant::now();
    let mut schedule = LiveSchedule::new(now);
    assert!(schedule.draw_due(now));
    schedule.did_draw(now);
    assert_eq!(schedule.event_wait(true, now), Duration::ZERO);
    assert!(!schedule.draw_due(now + Duration::from_millis(1)));
    assert!(schedule.draw_due(now + Duration::from_millis(34)));
    assert!(schedule.event_wait(false, now) > Duration::ZERO);
    assert!(schedule.event_wait(false, now) <= Duration::from_millis(30));
}
