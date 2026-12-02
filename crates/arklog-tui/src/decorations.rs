//! Cooperative decoration of recent visible records. Filtering remains in the store.
use crate::log_geometry::{horizontal_slice, wrapped_slices, VisibleGrapheme};
use regex::Regex;
use std::{
    collections::VecDeque,
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

const CACHE_RECORDS: usize = 128;
const CACHE_TEXT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecorationViewport {
    pub width: usize,
    pub height: usize,
    pub horizontal_offset: u64,
    pub soft_wrap: bool,
    pub start_cell: u64,
}

#[derive(Clone, Debug, Default)]
pub struct LogDecorations {
    pub filter_ranges: Vec<Range<usize>>,
    pub find_ranges: Vec<Range<usize>>,
    pub(crate) rows: Vec<DecorationRow>,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct DecorationRow {
    pub graphemes: Vec<VisibleGrapheme>,
    pub hidden_left: bool,
    pub hidden_right: bool,
    pub continuation: bool,
}
impl LogDecorations {
    pub fn visible_bytes(&self) -> Option<Range<usize>> {
        let mut graphemes = self.rows.iter().flat_map(|r| r.graphemes.iter());
        let first = graphemes.next()?;
        let mut end = first.source.end;
        for g in graphemes {
            end = end.max(g.source.end);
        }
        Some(first.source.start..end)
    }
}
#[derive(Default)]
pub struct WindowDecorations {
    pub lines: Vec<LogDecorations>,
    pub pending: bool,
    pub deferred: bool,
    pub indexing: bool,
}

#[derive(Default)]
struct MatchCursor {
    start: usize,
    last_end: Option<usize>,
    done: bool,
}
impl MatchCursor {
    // Same non-overlapping UTF-8 / adjacent-empty semantics as Regex::find_iter.
    fn next(&mut self, regex: &Regex, text: &str) -> Option<Range<usize>> {
        while !self.done {
            let Some(found) = regex.find_at(text, self.start) else {
                self.done = true;
                return None;
            };
            let range = found.range();
            if range.is_empty() && self.last_end == Some(range.end) {
                if range.end == text.len() {
                    self.done = true;
                    return None;
                }
                self.start = next_boundary(text, range.end);
                continue;
            }
            self.last_end = Some(range.end);
            if range.is_empty() {
                if range.end == text.len() {
                    self.done = true;
                } else {
                    self.start = next_boundary(text, range.end);
                }
            } else {
                self.start = range.end;
            }
            return Some(range);
        }
        None
    }
}
fn next_boundary(text: &str, offset: usize) -> usize {
    offset
        + text[offset..]
            .chars()
            .next()
            .expect("nonterminal offset")
            .len_utf8()
}
struct Entry {
    record: u64,
    raw: Arc<str>,
    viewport: DecorationViewport,
    decoration: LogDecorations,
    visible: Option<Range<usize>>,
    stage: usize,
    cursor: MatchCursor,
}

#[derive(Default)]
pub struct DecorationCache {
    filter: Option<Regex>,
    find: Option<Regex>,
    entries: VecDeque<Entry>,
    active: Vec<u64>,
    text_bytes: usize,
}
impl DecorationCache {
    pub fn new() -> Self {
        Self::default()
    }
    /// SessionLogStore owns compilation and stable flags; only cloned handles live here.
    pub fn configure(&mut self, filter: Option<&Regex>, find: Option<&Regex>) {
        if self.filter.as_ref().map(Regex::as_str) == filter.map(Regex::as_str)
            && self.find.as_ref().map(Regex::as_str) == find.map(Regex::as_str)
        {
            return;
        }
        self.filter = filter.cloned();
        self.find = find.cloned();
        self.entries.clear();
        self.active.clear();
        self.text_bytes = 0;
    }
    pub fn retained_text_bytes(&self) -> usize {
        self.text_bytes
    }
    pub fn cached_records(&self) -> usize {
        self.entries.len()
    }

    pub fn prepare(
        &mut self,
        lines: &[String],
        start: u64,
        viewport: DecorationViewport,
    ) -> WindowDecorations {
        let mut result = WindowDecorations::default();
        self.active.clear();
        let mut active_bytes = 0;
        let mut remaining = viewport.height;
        for (offset, raw) in lines.iter().take(viewport.height).enumerate() {
            if remaining == 0 {
                break;
            }
            let record = start + offset as u64;
            let vp = DecorationViewport {
                // Unwrapped rows keep the same geometry when follow-latest
                // moves them to a different screen row.
                height: if viewport.soft_wrap { remaining } else { 1 },
                start_cell: if offset == 0 { viewport.start_cell } else { 0 },
                ..viewport
            };
            self.entries.retain(|e| {
                let keep = e.record != record || (e.raw.as_ref() == raw && e.viewport == vp);
                if !keep {
                    self.text_bytes -= e.raw.len();
                }
                keep
            });
            if active_bytes + raw.len() > CACHE_TEXT_BYTES || self.active.len() >= CACHE_RECORDS {
                result.deferred = true;
                let decoration = layout(raw, vp);
                remaining = remaining.saturating_sub(decoration.rows.len());
                result.lines.push(decoration);
                continue;
            }
            active_bytes += raw.len();
            let existing = self
                .entries
                .iter()
                .position(|e| e.record == record && e.raw.as_ref() == raw && e.viewport == vp);
            let mut entry = if let Some(index) = existing {
                self.entries.remove(index).unwrap()
            } else {
                let decoration = layout(raw, vp);
                Entry {
                    record,
                    raw: Arc::from(raw.as_str()),
                    viewport: vp,
                    visible: decoration.visible_bytes(),
                    decoration,
                    stage: 0,
                    cursor: MatchCursor::default(),
                }
            };
            if existing.is_none() {
                self.text_bytes += entry.raw.len();
            }
            if self.filter.is_none() && self.find.is_none() || entry.visible.is_none() {
                entry.stage = 2;
            }
            result.pending |= entry.stage < 2;
            let mut decoration = entry.decoration.clone();
            // A partial search is never advertised as complete decoration.
            if entry.stage < 2 {
                decoration.filter_ranges.clear();
                decoration.find_ranges.clear();
            }
            result.lines.push(decoration);
            remaining = remaining.saturating_sub(entry.decoration.rows.len());
            self.active.push(record);
            self.entries.push_back(entry);
            while self.entries.len() > CACHE_RECORDS || self.text_bytes > CACHE_TEXT_BYTES {
                if let Some(old) = self.entries.pop_front() {
                    self.text_bytes -= old.raw.len();
                }
            }
        }
        result
    }

    /// Budget is checked between complete searches. One regex search cannot be preempted.
    pub fn pump(&mut self, budget: Duration) -> bool {
        let started = Instant::now();
        let mut completed = false;
        for entry in &mut self.entries {
            if !self.active.contains(&entry.record) || entry.stage >= 2 {
                continue;
            }
            while entry.stage < 2 && started.elapsed() < budget {
                let pattern = if entry.stage == 0 {
                    self.filter.as_ref()
                } else {
                    self.find.as_ref()
                };
                let found = pattern.and_then(|re| entry.cursor.next(re, &entry.raw));
                match found {
                    Some(range) if range.start < entry.visible.as_ref().unwrap().end => {
                        if !range.is_empty() && range.end > entry.visible.as_ref().unwrap().start {
                            if entry.stage == 0 {
                                entry.decoration.filter_ranges.push(range);
                            } else {
                                entry.decoration.find_ranges.push(range);
                            }
                        }
                    }
                    _ => {
                        entry.stage += 1;
                        entry.cursor = MatchCursor::default();
                    }
                }
            }
            completed |= entry.stage == 2;
            if started.elapsed() >= budget {
                break;
            }
        }
        completed
    }
    pub fn has_work(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.stage < 2 && self.active.contains(&e.record))
    }
}

fn layout(raw: &str, vp: DecorationViewport) -> LogDecorations {
    let rows = if vp.soft_wrap {
        wrapped_slices(raw, vp.start_cell, vp.width, vp.height)
            .into_iter()
            .map(|r| DecorationRow {
                graphemes: r.graphemes,
                continuation: r.continuation,
                ..DecorationRow::default()
            })
            .collect()
    } else {
        let r = horizontal_slice(raw, vp.horizontal_offset, vp.width);
        vec![DecorationRow {
            graphemes: r.graphemes,
            hidden_left: r.hidden_left,
            hidden_right: r.hidden_right,
            continuation: false,
        }]
    };
    LogDecorations {
        rows,
        ..LogDecorations::default()
    }
}
