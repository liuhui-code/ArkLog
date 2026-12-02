use crate::{
    decorations::LogDecorations,
    log_geometry::VisibleGrapheme,
    log_level::{log_level_field, LogLevel},
    theme,
};
use ratatui::text::{Line, Span};

// Pure rendering: layout and regex searches were prepared outside terminal.draw.
pub(super) fn styled_decorated_lines(
    raw: &str,
    decorations: &LogDecorations,
    current_find: bool,
    selected: &std::ops::Range<usize>,
) -> Vec<Line<'static>> {
    let level = log_level_field(raw);
    decorations
        .rows
        .iter()
        .map(|row| {
            let mut spans = Vec::new();
            if row.hidden_left {
                spans.push(Span::styled(
                    theme::LEFT_OVERFLOW_MARKER,
                    theme::overflow_marker(current_find),
                ));
            }
            if row.continuation {
                spans.push(Span::styled(
                    theme::WRAPPED_CONTINUATION_MARKER,
                    theme::wrapped_continuation(current_find),
                ));
            }
            spans.extend(styled_graphemes(
                row.graphemes.clone(),
                level.as_ref(),
                &decorations.filter_ranges,
                &decorations.find_ranges,
                current_find,
                selected,
            ));
            if row.hidden_right {
                spans.push(Span::styled(
                    theme::RIGHT_OVERFLOW_MARKER,
                    theme::overflow_marker(current_find),
                ));
            }
            Line::from(spans)
        })
        .collect()
}

fn styled_graphemes(
    graphemes: Vec<VisibleGrapheme>,
    level: Option<&(std::ops::Range<usize>, LogLevel)>,
    filter_ranges: &[std::ops::Range<usize>],
    find_ranges: &[std::ops::Range<usize>],
    current_find: bool,
    selected: &std::ops::Range<usize>,
) -> Vec<Span<'static>> {
    graphemes
        .into_iter()
        .map(|grapheme| {
            let span_level = level
                .filter(|(range, _)| ranges_overlap(range, &grapheme.source))
                .map(|(_, level)| *level);
            let style = theme::log_span(
                span_level,
                current_find,
                find_ranges
                    .iter()
                    .any(|range| ranges_overlap(range, &grapheme.source)),
                filter_ranges
                    .iter()
                    .any(|range| ranges_overlap(range, &grapheme.source)),
                ranges_overlap(selected, &grapheme.source),
            );
            Span::styled(grapheme.text, style)
        })
        .collect()
}

fn ranges_overlap(left: &std::ops::Range<usize>, right: &std::ops::Range<usize>) -> bool {
    left.start < right.end && right.start < left.end
}
