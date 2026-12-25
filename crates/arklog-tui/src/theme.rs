use crate::{display_columns::display_glyph, log_geometry::display_width, log_level::LogLevel};

use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    symbols::border,
    text::Line,
    widgets::{Block, Padding},
};

const BASE: Color = Color::Rgb(30, 30, 46);
const TEXT: Color = Color::Rgb(205, 214, 244);
const SURFACE_0: Color = Color::Rgb(49, 50, 68);
const BORDER: Color = Color::Rgb(108, 112, 134);
const MUTED: Color = Color::Rgb(147, 153, 178);
const SUBTEXT: Color = Color::Rgb(166, 173, 200);
const MAUVE: Color = Color::Rgb(203, 166, 247);
const RED: Color = Color::Rgb(243, 139, 168);
const YELLOW: Color = Color::Rgb(249, 226, 175);
const GREEN: Color = Color::Rgb(166, 227, 161);
const BLUE: Color = Color::Rgb(137, 180, 250);

pub(crate) const MIN_TERMINAL_WIDTH: u16 = 72;
pub(crate) const MIN_TERMINAL_HEIGHT: u16 = 16;
pub(crate) const TOP_CONTROLS_HEIGHT: u16 = 3;
pub(crate) const NARROW_CONTROLS_BREAKPOINT: u16 = 96;
pub(crate) const NARROW_DEVICE_WIDTH: u16 = 16;
pub(crate) const NARROW_RUNTIME_STATUS_WIDTH: u16 = 16;
pub(crate) const DEVICE_WIDTH: u16 = 18;
pub(crate) const LOG_TABS_WIDTH: u16 = 24;
pub(crate) const RUNTIME_STATUS_WIDTH: u16 = 29;
pub(crate) const COMPACT_HILOG_SCROLL_STATUS_WIDTH: u16 = 18;
pub(crate) const HILOG_SCROLL_STATUS_WIDTH: u16 = 34;
pub(crate) const HILOG_WRAP_STATUS_WIDTH: u16 = 9;
pub(crate) const COMPACT_HILOG_COUNT_WIDTH: u16 = 19;
pub(crate) const HILOG_COUNT_WIDTH: u16 = 24;
pub(crate) const HILOG_FIND_STATUS_WIDTH: u16 = 16;
pub(crate) const HILOG_INDEXING_WIDTH: u16 = 10;
pub(crate) const HILOG_DECORATION_WIDTH: u16 = 12;
pub(crate) const FAULT_LIST_PERCENT: u16 = 32;
pub(crate) const DEVICE_LABEL_COLUMN_WIDTH: usize = 28;
pub(crate) const DEVICE_STATUS_COLUMN_WIDTH: usize = 13;
pub(crate) const DEVICE_LIST_COLUMN_GAP: usize = 2;
pub(crate) const DEVICE_FIELD_GAP: &str = "  ";
pub(crate) const COMPACT_DEVICE_FIELD_GAP: &str = " ";
pub(crate) const DEVICE_STATUS_MARKER: &str = "● ";
pub(crate) const LOG_SOURCE_SEPARATOR_WIDTH: u16 = 2;
pub(crate) const HILOG_BODY_LEFT_INSET: u16 = 2;
const NARROW_LOG_SOURCE_WIDTH: u16 = 12;
const WIDE_LOG_SOURCE_WIDTH: u16 = 24;
pub(crate) const MIN_TERMINAL_MESSAGE: &str = "ArkLog needs at least 72 x 16 terminal cells";
pub(crate) const FILTER_INPUT_HINT: &str = "Regex: level:WARN";
pub(crate) const HORIZONTAL_SCROLL_STEP_CELLS: u64 = 8;
pub(crate) const MOUSE_SCROLL_ROWS: u64 = 3;
pub(crate) const LOG_TAB_STOP_CELLS: u64 = 4;
pub(crate) const OVERFLOW_MARKER_WIDTH_CELLS: u64 = 1;
pub(crate) const WRAPPED_CONTINUATION_WIDTH_CELLS: u64 = 1;
pub(crate) const MIN_LOG_CONTENT_WIDTH_CELLS: u64 = 1;
pub(crate) const HORIZONTAL_MATCH_MARKER_RESERVE_CELLS: u64 = OVERFLOW_MARKER_WIDTH_CELLS * 2;

const PANEL_VERTICAL_BORDER_CELLS: u16 = 2;
const MIN_PANEL_CONTENT_ROWS: u16 = 1;
const PANEL_HORIZONTAL_BORDER_CELLS: u16 = 2;
const PANEL_CONTENT_OFFSET: u16 = 1;
const PANEL_LABEL_INSET: &str = " ";
const INPUT_CURSOR_RESERVE: usize = 1;

#[derive(Clone, Copy)]
pub(crate) enum Tone {
    Accent,
    Info,
    Success,
    Warning,
    Error,
    Muted,
}

fn tone_color(tone: Tone) -> Color {
    match tone {
        Tone::Accent => MAUVE,
        Tone::Info => BLUE,
        Tone::Success => GREEN,
        Tone::Warning => YELLOW,
        Tone::Error => RED,
        Tone::Muted => MUTED,
    }
}

pub(crate) fn canvas() -> Style {
    Style::new().fg(TEXT).bg(BASE)
}

const FIXED_COLUMN_BORDER: border::Set<'_> = border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    vertical_left: "|",
    vertical_right: "|",
    horizontal_top: "-",
    horizontal_bottom: "-",
};

pub(crate) fn panel() -> Block<'static> {
    let rounded = border::ROUNDED;
    let rounded_fits = [
        rounded.top_left,
        rounded.top_right,
        rounded.bottom_left,
        rounded.bottom_right,
        rounded.vertical_left,
        rounded.horizontal_top,
    ]
    .iter()
    .all(|glyph| display_glyph(glyph).width == 1);
    Block::bordered()
        .border_set(if rounded_fits {
            rounded
        } else {
            FIXED_COLUMN_BORDER
        })
        .border_style(Style::new().fg(BORDER))
}

pub(crate) fn column_divider() -> &'static str {
    single_column("│", "|")
}

pub(crate) fn log_source_separator() -> &'static str {
    if column_divider() == "│" {
        "│ "
    } else {
        "| "
    }
}

pub(crate) fn selected_device_marker(selected: bool) -> &'static str {
    if !selected {
        "  "
    } else if display_glyph("▶").width == 1 {
        "▶ "
    } else {
        "> "
    }
}

pub(crate) fn left_overflow_marker() -> &'static str {
    single_column("‹", "<")
}

pub(crate) fn right_overflow_marker() -> &'static str {
    single_column("›", ">")
}

pub(crate) fn wrapped_continuation_marker() -> &'static str {
    single_column("↪", "\\")
}

fn single_column(preferred: &'static str, fallback: &'static str) -> &'static str {
    if display_glyph(preferred).width == 1 {
        preferred
    } else {
        fallback
    }
}

pub(crate) fn panel_title<'a>(title: impl Into<Line<'a>>) -> Line<'a> {
    title
        .into()
        .style(Style::new().fg(SUBTEXT).add_modifier(Modifier::BOLD))
}

pub(crate) fn panel_top_border(area: Rect) -> Rect {
    Rect::new(
        area.x + PANEL_CONTENT_OFFSET,
        area.y,
        area.width.saturating_sub(PANEL_HORIZONTAL_BORDER_CELLS),
        1,
    )
}

pub(crate) fn panel_bottom_border(area: Rect) -> Rect {
    Rect {
        y: area.bottom().saturating_sub(1),
        ..panel_top_border(area)
    }
}

pub(crate) fn padded_panel_label(text: &str) -> String {
    format!("{PANEL_LABEL_INSET}{text}{PANEL_LABEL_INSET}")
}

pub(crate) fn padded_panel_label_width(text: &str) -> usize {
    display_width(text) as usize + 2 * PANEL_LABEL_INSET.len()
}

pub(crate) fn text(tone: Tone) -> Style {
    Style::new().fg(tone_color(tone))
}

pub(crate) fn emphasized_text() -> Style {
    Style::new().fg(TEXT).add_modifier(Modifier::BOLD)
}

pub(crate) fn strong_text(tone: Tone) -> Style {
    text(tone).add_modifier(Modifier::BOLD)
}

pub(crate) fn selected_tab() -> Style {
    text(Tone::Accent).add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
}

pub(crate) fn connection_status(status: &str) -> Style {
    match status {
        "online" => text(Tone::Success),
        "offline" => text(Tone::Warning),
        _ => text(Tone::Error),
    }
}

pub(crate) fn selected_row(selected: bool) -> Style {
    if selected {
        Style::new().bg(SURFACE_0)
    } else {
        Style::new()
    }
}

pub(crate) fn overflow_marker(current_match_line: bool) -> Style {
    let mut style = text(Tone::Muted);
    if current_match_line {
        style = style.bg(SURFACE_0);
    }
    style
}

pub(crate) fn wrapped_continuation(current_match_line: bool) -> Style {
    overflow_marker(current_match_line)
}

pub(crate) fn panel_content_height(height: u16) -> usize {
    height
        .saturating_sub(PANEL_VERTICAL_BORDER_CELLS)
        .max(MIN_PANEL_CONTENT_ROWS) as usize
}

pub(crate) fn input_content_width(area: Rect) -> usize {
    area.width.saturating_sub(PANEL_HORIZONTAL_BORDER_CELLS) as usize
}

pub(crate) fn panel_content_width(width: u16) -> usize {
    width.saturating_sub(PANEL_HORIZONTAL_BORDER_CELLS) as usize
}

pub(crate) fn panel_content_area(area: Rect) -> Rect {
    Block::bordered().inner(area)
}

pub(crate) fn hilog_body_padding() -> Padding {
    Padding::left(HILOG_BODY_LEFT_INSET)
}

pub(crate) fn log_source_column_width(terminal_width: u16) -> u16 {
    if terminal_width < NARROW_CONTROLS_BREAKPOINT {
        NARROW_LOG_SOURCE_WIDTH
    } else {
        WIDE_LOG_SOURCE_WIDTH
    }
}

pub(crate) fn log_source(current_match_line: bool) -> Style {
    text(Tone::Muted).patch(selected_row(current_match_line))
}

pub(crate) fn input_cursor_limit(width: usize) -> usize {
    width.saturating_sub(INPUT_CURSOR_RESERVE)
}

pub(crate) fn input_cursor_position(area: Rect, cursor_column: usize, width: usize) -> (u16, u16) {
    (
        area.x.saturating_add(
            PANEL_CONTENT_OFFSET + cursor_column.min(input_cursor_limit(width)) as u16,
        ),
        area.y + PANEL_CONTENT_OFFSET,
    )
}

pub(crate) fn log_span(
    level: Option<LogLevel>,
    current_match_line: bool,
    find_match: bool,
    filter_match: bool,
    selected: bool,
) -> Style {
    let mut style = Style::new().fg(TEXT);
    if current_match_line {
        style = style.bg(SURFACE_0);
    }
    if let Some(level) = level {
        style = match level {
            LogLevel::Fatal => style.fg(RED).add_modifier(Modifier::BOLD),
            LogLevel::Error => style.fg(RED),
            LogLevel::Warning => style.fg(YELLOW),
            LogLevel::Info => style.fg(GREEN),
            LogLevel::Debug => style.fg(BLUE),
            LogLevel::Verbose => style.fg(MUTED),
        };
    }
    if find_match {
        style = style.fg(MAUVE).add_modifier(Modifier::UNDERLINED);
    }
    if filter_match {
        style = if selected {
            style.fg(YELLOW)
        } else {
            style.fg(BASE).bg(YELLOW)
        }
        .add_modifier(Modifier::BOLD);
    }
    if selected {
        style = style.bg(SURFACE_0);
    }
    style
}

pub(crate) fn input_selection(tone: Tone) -> Style {
    Style::new()
        .fg(BASE)
        .bg(tone_color(tone))
        .add_modifier(Modifier::BOLD)
}

pub(crate) fn input_suggestion() -> Style {
    text(Tone::Muted)
}
