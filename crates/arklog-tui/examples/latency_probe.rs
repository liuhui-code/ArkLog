//! Isolated heartbeat A/B. No HDC, terminal takeover or user process is used.
//! See docs/specs/live-filter-latency.md for provenance and limitations.
#[cfg(unix)]
#[path = "latency/probe.rs"]
mod probe;
#[cfg(unix)]
fn main() {
    probe::run();
}
#[cfg(not(unix))]
fn main() {
    eprintln!("The isolated UnixStream probe currently requires Unix.");
}
