use crate::{
    log_geometry::{display_width, grapheme_width},
    theme,
    ui::cells::render_panel,
    TextInputView,
};
use ratatui::{
    layout::Rect,
    text::{Line, Span},
    Frame,
};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn render_text_input(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    input: TextInputView<'_>,
    tone: theme::Tone,
) {
    let width = theme::input_content_width(area);
    let (visible, cursor_column) = visible_window(input, width);
    let mut line = styled_input(visible, tone);
    if input.cursor == input.text.len() && input.selection.is_none() {
        let available = width.saturating_sub(display_width(visible.text) as usize);
        let mut used = 0;
        let hint = input
            .suggestion
            .unwrap_or("")
            .graphemes(true)
            .take_while(|grapheme| {
                used += grapheme_width(grapheme, used as u64) as usize;
                used <= available
            })
            .collect::<String>();
        line.spans
            .push(Span::styled(hint, theme::input_suggestion()));
    }
    render_panel(frame, area, title, line);
    frame.set_cursor_position(theme::input_cursor_position(area, cursor_column, width));
}

fn visible_window(input: TextInputView<'_>, width: usize) -> (TextInputView<'_>, usize) {
    let cursor_limit = theme::input_cursor_limit(width);
    let boundary_at_or_before = |byte| {
        input
            .text
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .chain(std::iter::once(input.text.len()))
            .take_while(|&index| index <= byte)
            .last()
            .unwrap_or(0)
    };
    let cursor = boundary_at_or_before(input.cursor);
    let mut start = cursor;
    let mut cursor_column = 0;
    for (index, grapheme) in input.text[..cursor].grapheme_indices(true).rev() {
        let width = grapheme_width(grapheme, 0) as usize;
        if cursor_column + width > cursor_limit {
            break;
        }
        cursor_column += width;
        start = index;
    }

    let mut end = start;
    let mut used = 0;
    for (offset, grapheme) in input.text[start..].grapheme_indices(true) {
        let grapheme_width = grapheme_width(grapheme, used as u64) as usize;
        if used + grapheme_width > width {
            break;
        }
        used += grapheme_width;
        end = start + offset + grapheme.len();
    }
    let selection = input
        .selection
        .and_then(|(selection_start, selection_end)| {
            let selection_start = boundary_at_or_before(selection_start).max(start);
            let selection_end = input
                .text
                .grapheme_indices(true)
                .map(|(index, _)| index)
                .find(|&index| index >= selection_end)
                .unwrap_or(input.text.len())
                .min(end);
            (selection_start < selection_end)
                .then_some((selection_start - start, selection_end - start))
        });
    (
        TextInputView {
            text: &input.text[start..end],
            cursor: cursor - start,
            selection,
            suggestion: input.suggestion,
        },
        cursor_column,
    )
}

fn styled_input(input: TextInputView<'_>, tone: theme::Tone) -> Line<'_> {
    let Some((start, end)) = input.selection else {
        return Line::from(Span::styled(input.text, theme::text(tone)));
    };
    Line::from(vec![
        Span::styled(&input.text[..start], theme::text(tone)),
        Span::styled(&input.text[start..end], theme::input_selection(tone)),
        Span::styled(&input.text[end..], theme::text(tone)),
    ])
}
