use std::num::NonZeroU16;

use ratatui::{
    buffer::{CellDiffOption, CellWidth},
    layout::{Alignment, Rect},
    text::{Line, Text},
    Frame,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{display_columns::display_glyph, log_geometry::grapheme_width, theme};

pub(crate) fn render_panel<'a>(
    frame: &mut Frame,
    area: Rect,
    title: impl Into<Line<'a>>,
    text: impl Into<Text<'a>>,
) {
    if area.is_empty() {
        return;
    }
    frame.render_widget(theme::panel(), area);
    render_line(
        frame,
        theme::panel_top_border(area),
        &theme::panel_title(title),
    );
    render_text(frame, theme::panel_content_area(area), text);
}

pub(super) fn render_text<'a>(frame: &mut Frame, area: Rect, text: impl Into<Text<'a>>) {
    let text = text.into();
    for (row, mut line) in text
        .lines
        .into_iter()
        .take(usize::from(area.height))
        .enumerate()
    {
        line.style = text.style.patch(line.style);
        line.alignment = line.alignment.or(text.alignment);
        render_line(
            frame,
            Rect::new(area.x, area.y + row as u16, area.width, 1),
            &line,
        );
    }
}

pub(super) fn line_width(line: &Line<'_>) -> usize {
    let mut column = 0;
    for span in &line.spans {
        for grapheme in span.content.graphemes(true) {
            column += grapheme_width(grapheme, column);
        }
    }
    column as usize
}

pub(super) fn render_line(frame: &mut Frame, area: Rect, line: &Line<'_>) {
    if area.is_empty() {
        return;
    }
    let alignment = line.alignment.unwrap_or(Alignment::Left);
    let start = match alignment {
        Alignment::Left => 0,
        Alignment::Center => {
            (usize::from(area.width) / 2).saturating_sub(line_width(line) / 2) as u16
        }
        Alignment::Right => usize::from(area.width).saturating_sub(line_width(line)) as u16,
    };
    let mut x = area.x + start;
    let y = area.y;
    let buffer = frame.buffer_mut();
    for span in &line.spans {
        let style = line.style.patch(span.style);
        for grapheme in span.content.graphemes(true) {
            if grapheme == "\t" {
                let width = grapheme_width(grapheme, u64::from(x - area.x - start)) as u16;
                if width > area.right() - x {
                    return;
                }
                for column in x..x + width {
                    buffer[(column, y)].set_symbol(" ").set_style(style);
                }
                x += width;
                continue;
            }
            let glyph = display_glyph(grapheme);
            let Some(width) = NonZeroU16::new(glyph.width) else {
                continue;
            };
            if width.get() > area.right() - x {
                return;
            }
            let symbol = glyph.symbol();
            let cell = &mut buffer[(x, y)];
            cell.set_symbol(&symbol).set_style(style);
            if symbol.as_ref().cell_width() != width.get() {
                cell.set_diff_option(CellDiffOption::ForcedWidth(width));
            }
            // Remember occupied trailing columns. When a narrower glyph or the canvas
            // replaces this one, the newly exposed cells participate in the diff.
            for column in x + 1..x + width.get() {
                buffer[(column, y)].set_diff_option(CellDiffOption::Skip);
            }
            x += width.get();
        }
    }
}
