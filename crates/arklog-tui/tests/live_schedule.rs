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

#[test]
fn live_poll_rechecks_capture_without_moving_the_frame_deadline() {
    let start = Instant::now();
    let mut schedule = LiveSchedule::new(start);
    schedule.did_draw(start);

    let draw_completed = start + Duration::from_millis(12);
    assert_eq!(
        schedule.capture_event_wait(false, draw_completed),
        Duration::from_millis(8)
    );
    assert!(!schedule.draw_due(start + Duration::from_millis(32)));
    assert!(schedule.draw_due(start + Duration::from_millis(33)));

    let after_deadline = start + Duration::from_millis(40);
    assert_eq!(
        schedule.capture_event_wait(false, after_deadline),
        Duration::from_millis(8)
    );
    assert_eq!(
        schedule.event_wait(false, after_deadline),
        Duration::from_millis(30)
    );
    assert_eq!(
        schedule.capture_event_wait(true, after_deadline),
        Duration::ZERO
    );
}

#[test]
fn input_can_advance_the_next_frame_without_drawing_for_every_queued_event() {
    let start = Instant::now();
    let mut schedule = LiveSchedule::new(start);
    schedule.did_draw(start);
    let input_frame = start + Duration::from_millis(16);
    assert!(!schedule.draw_due(input_frame));

    schedule.request_input_frame();
    schedule.request_input_frame();
    assert!(!schedule.draw_due(start + Duration::from_millis(15)));
    assert!(schedule.draw_due(input_frame));

    schedule.did_draw(input_frame);
    assert!(!schedule.draw_due(start + Duration::from_millis(48)));
    assert!(schedule.draw_due(start + Duration::from_millis(49)));
}
