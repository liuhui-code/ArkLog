use arklog::{ArkLogState, DecorationCache, DecorationViewport, LiveSchedule};
use ratatui::{backend::TestBackend, Terminal};
use std::time::{Duration, Instant};

pub struct Host {
    decorations: DecorationCache,
    schedule: LiveSchedule,
}
impl Host {
    pub fn new() -> Self {
        Self {
            decorations: DecorationCache::new(),
            schedule: LiveSchedule::new(Instant::now()),
        }
    }
    pub fn apply(state: &mut ArkLogState, query: &str) {
        state.request_filter(query).unwrap();
    }
    pub fn work(&mut self, state: &mut ArkLogState) -> bool {
        let changed = state
            .pump_query_index(arklog::QUERY_SCAN_RECORDS, arklog::QUERY_SCAN_BUDGET)
            .unwrap();
        self.decorations
            .configure(state.active_filter(), state.active_find());
        self.decorations.pump(arklog::DECORATION_BUDGET) || changed
    }
    pub fn busy(&self, state: &ArkLogState) -> bool {
        state.is_indexing() || self.decorations.has_work()
    }
    pub fn indexing(state: &ArkLogState) -> bool {
        state.is_indexing()
    }
    pub fn budget_exhausted(started: Instant) -> bool {
        started.elapsed() >= arklog::LIVE_WORK_BUDGET
    }
    pub fn draw_due(&self) -> bool {
        self.schedule.draw_due(Instant::now())
    }
    pub fn wait(&self, busy: bool) -> Duration {
        self.schedule.capture_event_wait(busy, Instant::now())
    }
    pub fn draw(
        &mut self,
        state: &mut ArkLogState,
        terminal: &mut Terminal<TestBackend>,
    ) -> Vec<String> {
        let frame_started = Instant::now();
        let geometry = arklog::app_layout(terminal.size().unwrap().into());
        state.set_viewport_size(geometry.log_content_width, geometry.log_content_height);
        let window = state.display_window().unwrap();
        let mut decorations = self.decorations.prepare(
            &window.records,
            window.start_record,
            DecorationViewport {
                width: geometry.log_content_width,
                height: geometry.log_content_height,
                horizontal_offset: 0,
                soft_wrap: false,
                start_cell: window.start_cell,
            },
        );
        decorations.indexing = state.is_indexing();
        terminal
            .draw(|f| {
                arklog::render_app_with_decorations(f, super::view(state, &window), &decorations)
            })
            .unwrap();
        self.schedule.did_draw(frame_started);
        window.records
    }
}
