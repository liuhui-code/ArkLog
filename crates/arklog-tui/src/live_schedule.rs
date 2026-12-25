use std::time::{Duration, Instant};

pub const LIVE_BATCH_LIMIT: usize = 8;
pub const LIVE_WORK_BUDGET: Duration = Duration::from_millis(8);
pub const QUERY_SCAN_RECORDS: usize = 1024;
pub const QUERY_SCAN_BUDGET: Duration = Duration::from_millis(3);
pub const DECORATION_BUDGET: Duration = Duration::from_millis(2);
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const INPUT_FRAME_INTERVAL: Duration = Duration::from_millis(16);
const IDLE_POLL: Duration = Duration::from_millis(30);
const CAPTURE_POLL: Duration = Duration::from_millis(8);

/// Capture continues between frames; every bounded turn still polls input.
pub struct LiveSchedule {
    next_frame: Instant,
    next_input_frame: Instant,
}

impl LiveSchedule {
    pub fn new(now: Instant) -> Self {
        Self {
            next_frame: now,
            next_input_frame: now,
        }
    }

    pub fn draw_due(&self, now: Instant) -> bool {
        now >= self.next_frame
    }

    pub fn did_draw(&mut self, frame_started: Instant) {
        self.next_frame = frame_started + FRAME_INTERVAL;
        self.next_input_frame = frame_started + INPUT_FRAME_INTERVAL;
    }

    pub fn request_input_frame(&mut self) {
        self.next_frame = self.next_frame.min(self.next_input_frame);
    }

    /// Capture queues cannot wake the terminal event poll when a batch arrives.
    pub fn capture_event_wait(&self, busy: bool, now: Instant) -> Duration {
        self.event_wait(busy, now).min(CAPTURE_POLL)
    }

    pub fn event_wait(&self, busy: bool, now: Instant) -> Duration {
        if busy {
            Duration::ZERO
        } else {
            // A due frame must not turn an otherwise idle loop into a spin.
            let until_frame = self.next_frame.saturating_duration_since(now);
            if until_frame.is_zero() {
                IDLE_POLL
            } else {
                IDLE_POLL.min(until_frame)
            }
        }
    }
}
