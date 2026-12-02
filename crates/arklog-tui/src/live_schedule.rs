use std::time::{Duration, Instant};

pub const LIVE_BATCH_LIMIT: usize = 8;
pub const LIVE_WORK_BUDGET: Duration = Duration::from_millis(8);
pub const QUERY_SCAN_RECORDS: usize = 1024;
pub const QUERY_SCAN_BUDGET: Duration = Duration::from_millis(3);
pub const DECORATION_BUDGET: Duration = Duration::from_millis(2);
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const IDLE_POLL: Duration = Duration::from_millis(30);

/// Capture continues between frames; every bounded turn still polls input.
pub struct LiveSchedule {
    next_frame: Instant,
}

impl LiveSchedule {
    pub fn new(now: Instant) -> Self {
        Self { next_frame: now }
    }

    pub fn draw_due(&self, now: Instant) -> bool {
        now >= self.next_frame
    }

    pub fn did_draw(&mut self, now: Instant) {
        self.next_frame = now + FRAME_INTERVAL;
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
