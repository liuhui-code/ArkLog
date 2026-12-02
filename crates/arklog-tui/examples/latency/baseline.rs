// Adapter for the fixed baseline 1b18ba3. Copy beside the same probe in a git archive.
use std::time::{Duration, Instant};
use arklog::ArkLogState;
use ratatui::{backend::TestBackend, Terminal};
pub struct Host;
impl Host {
    pub fn new() -> Self { Self }
    pub fn apply(state: &mut ArkLogState, query: &str) { state.apply_filter(query).unwrap(); }
    pub fn work(&mut self, _: &mut ArkLogState) -> bool { false }
    pub fn busy(&self, _: &ArkLogState) -> bool { false }
    pub fn indexing(_: &ArkLogState) -> bool { false }
    pub fn budget_exhausted(_: Instant) -> bool { false }
    pub fn draw_due(&self) -> bool { true }
    pub fn wait(&self, _: bool) -> Duration { Duration::from_millis(30) }
    pub fn draw(&mut self, state: &mut ArkLogState, terminal: &mut Terminal<TestBackend>) -> Vec<String> {
        let geometry = arklog::app_layout(terminal.size().unwrap().into());
        state.set_viewport_size(geometry.log_content_width, geometry.log_content_height);
        let window = state.display_window().unwrap();
        terminal.draw(|f| arklog::render_app(f, super::view(state, &window))).unwrap();
        window.records
    }
}
