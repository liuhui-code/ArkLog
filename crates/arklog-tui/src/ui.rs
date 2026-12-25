use arklog_core::{DeviceFaultLogFetchResult, DeviceLogDevice};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Paragraph},
    Frame,
};
use regex::Regex;

use crate::{
    log_geometry::{display_width, horizontal_slice},
    theme, LogSelection, LogTab, StreamAction, StreamState, TextInputView,
};

mod header;
mod hilog_status;
mod log_lines;
use crate::{DecorationCache, DecorationViewport, WindowDecorations};
use header::render_header;
use hilog_status::render_hilog_status;
use log_lines::styled_decorated_lines;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputMode {
    Normal,
    Filter,
    Find,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayMode {
    None,
    Devices,
}

pub struct AppView<'a> {
    pub device_id: Option<&'a str>,
    pub device_status: &'a str,
    pub devices: &'a [DeviceLogDevice],
    pub selected_device: usize,
    pub tab: LogTab,
    pub stream_state: &'a StreamState,
    pub pending_stream_action: Option<StreamAction>,
    pub connection_status: &'a str,
    pub fault_status: &'a str,
    pub action_error: Option<&'a str>,
    pub raw_count: u64,
    pub visible_count: u64,
    pub following_latest: bool,
    pub filter_query: &'a str,
    pub active_filter: Option<&'a Regex>,
    pub filter_error: Option<&'a str>,
    pub find_query: &'a str,
    pub find_status: (u64, u64),
    pub current_find_visible_index: Option<u64>,
    pub window_start: u64,
    pub window_start_cell: u64,
    pub horizontal_offset: u64,
    pub soft_wrap: bool,
    pub lines: &'a [String],
    pub log_selection: Option<&'a LogSelection>,
    pub input_mode: InputMode,
    pub overlay: OverlayMode,
    pub input: TextInputView<'a>,
    pub fault_result: Option<&'a DeviceFaultLogFetchResult>,
    pub selected_fault: usize,
    pub fault_scroll: usize,
}

pub struct DevicePanelView<'a> {
    pub active_streams: usize,
    pub sources: Option<&'a [Option<String>]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppLayoutGeometry {
    pub controls: Rect,
    pub workspace: Rect,
    pub log_content: Rect,
    pub log_content_height: usize,
    pub log_content_width: usize,
}

pub fn app_layout(area: Rect) -> AppLayoutGeometry {
    let [controls, workspace] = Layout::vertical([
        Constraint::Length(theme::TOP_CONTROLS_HEIGHT),
        Constraint::Fill(1),
    ])
    .areas(area);
    AppLayoutGeometry {
        controls,
        workspace,
        log_content: if area.width < theme::MIN_TERMINAL_WIDTH
            || area.height < theme::MIN_TERMINAL_HEIGHT
        {
            Rect::default()
        } else {
            theme::panel_content_area(workspace)
        },
        log_content_height: theme::panel_content_height(workspace.height),
        log_content_width: theme::panel_content_width(workspace.width),
    }
}

pub fn app_layout_with_sources(area: Rect, show_sources: bool) -> AppLayoutGeometry {
    let mut layout = app_layout(area);
    if !layout.log_content.is_empty() {
        let width = if show_sources {
            theme::log_source_column_width(area.width)
        } else {
            theme::HILOG_BODY_LEFT_INSET
        };
        layout.log_content.x += width;
        layout.log_content.width -= width;
        layout.log_content_width = usize::from(layout.log_content.width);
    }
    layout
}

/// Synchronous snapshot convenience. The live terminal uses prepared decorations.
pub fn render_app(frame: &mut Frame, view: AppView<'_>) {
    let geometry = app_layout(frame.area());
    let mut cache = DecorationCache::new();
    let find = crate::log_geometry::literal_pattern(view.find_query);
    cache.configure(view.active_filter, find.as_ref());
    let viewport = DecorationViewport {
        width: geometry.log_content_width,
        height: geometry.log_content_height,
        horizontal_offset: view.horizontal_offset,
        soft_wrap: view.soft_wrap,
        start_cell: view.window_start_cell,
    };
    cache.prepare(view.lines, view.window_start, viewport);
    while cache.has_work() {
        cache.pump(std::time::Duration::from_millis(10));
    }
    let decorations = cache.prepare(view.lines, view.window_start, viewport);
    render_app_with_decorations(frame, view, &decorations);
}

pub fn render_app_with_decorations(
    frame: &mut Frame,
    view: AppView<'_>,
    decorations: &WindowDecorations,
) {
    render_app_inner(frame, view, decorations, None);
}

pub fn render_app_with_device_panels(
    frame: &mut Frame,
    view: AppView<'_>,
    decorations: &WindowDecorations,
    panels: DevicePanelView<'_>,
) {
    render_app_inner(frame, view, decorations, Some(panels));
}

fn render_app_inner(
    frame: &mut Frame,
    view: AppView<'_>,
    decorations: &WindowDecorations,
    panels: Option<DevicePanelView<'_>>,
) {
    frame.render_widget(Block::new().style(theme::canvas()), frame.area());
    if frame.area().width < theme::MIN_TERMINAL_WIDTH
        || frame.area().height < theme::MIN_TERMINAL_HEIGHT
    {
        frame.render_widget(
            Paragraph::new(theme::MIN_TERMINAL_MESSAGE).block(theme::panel(" TERMINAL TOO SMALL ")),
            frame.area(),
        );
        return;
    }
    let layout = app_layout(frame.area());
    render_header(frame, layout.controls, &view, panels.as_ref());
    if view.overlay == OverlayMode::Devices {
        render_devices(frame, layout.workspace, &view);
    } else {
        match view.tab {
            LogTab::HiLog => {
                render_hilog(frame, layout.workspace, &view, decorations, panels.as_ref())
            }
            LogTab::FaultLog => render_fault_log(frame, layout.workspace, &view),
        }
    }
}

fn render_devices(frame: &mut Frame, area: Rect, view: &AppView<'_>) {
    if view.devices.is_empty() {
        frame.render_widget(
            Paragraph::new(view.connection_status).block(theme::panel(" CONNECTED DEVICES · 0 ")),
            area,
        );
        return;
    }
    let height = theme::panel_content_height(area.height);
    let selected = view.selected_device.min(view.devices.len() - 1);
    let latest_start = view.devices.len().saturating_sub(height);
    let start = selected
        .saturating_add(1)
        .saturating_sub(height)
        .min(latest_start);
    let rows = view
        .devices
        .iter()
        .enumerate()
        .skip(start)
        .take(height)
        .map(|(index, device)| {
            let selected = index == view.selected_device;
            Line::from(vec![
                Span::styled(
                    if selected {
                        theme::SELECTED_ROW_MARKER
                    } else {
                        theme::UNSELECTED_ROW_MARKER
                    },
                    theme::text(theme::Tone::Info),
                ),
                Span::styled(
                    device_column(&device.label, theme::DEVICE_LABEL_COLUMN_WIDTH),
                    theme::emphasized_text(),
                ),
                Span::styled(
                    device_column(
                        &device.status.to_ascii_uppercase(),
                        theme::DEVICE_STATUS_COLUMN_WIDTH,
                    ),
                    theme::connection_status(&device.status),
                ),
                Span::raw(device.detail.clone()),
            ])
            .style(theme::selected_row(selected))
        })
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(rows).block(theme::panel(format!(
            " CONNECTED DEVICES · {} · Ctrl+R refresh ",
            view.devices.len()
        ))),
        area,
    );
}

fn device_column(value: &str, width: usize) -> String {
    let visible = horizontal_slice(value, 0, width - theme::DEVICE_LIST_COLUMN_GAP);
    let mut column: String = visible
        .graphemes
        .into_iter()
        .map(|grapheme| grapheme.text)
        .collect();
    if visible.hidden_right {
        column.push_str(theme::RIGHT_OVERFLOW_MARKER);
    }
    let padding = width.saturating_sub(display_width(&column) as usize);
    column.push_str(&" ".repeat(padding));
    column
}

fn render_hilog(
    frame: &mut Frame,
    area: Rect,
    view: &AppView<'_>,
    decorations: &WindowDecorations,
    panels: Option<&DevicePanelView<'_>>,
) {
    let content_height = theme::panel_content_height(area.height);
    let mut lines = Vec::with_capacity(content_height);
    for (offset, raw) in view.lines.iter().enumerate() {
        let visible_index = view.window_start + offset as u64;
        let current = view.current_find_visible_index == Some(visible_index);
        let selected = view.log_selection.map_or(0..0, |selection| {
            selection.range_for_record(visible_index, raw.len())
        });
        if let Some(decoration) = decorations.lines.get(offset) {
            let mut rows = styled_decorated_lines(raw, decoration, current, &selected);
            if let Some(sources) = panels.and_then(|panels| panels.sources) {
                let width = theme::log_source_column_width(frame.area().width);
                let source = sources.get(offset).and_then(Option::as_deref);
                for (row_index, row) in rows.iter_mut().enumerate() {
                    let prefix = source_column(
                        if row_index == 0 { source } else { None },
                        view.devices,
                        width,
                    );
                    row.spans
                        .insert(0, Span::styled(prefix, theme::log_source(current)));
                }
            }
            lines.extend(rows);
        }
        if lines.len() == content_height {
            break;
        }
    }
    let mut panel = theme::panel("");
    if let Some(panels) = panels {
        if panels.sources.is_none() {
            panel = panel.padding(theme::hilog_body_padding());
        }
        let device = view.device_id.unwrap_or("All");
        let width = theme::log_source_column_width(frame.area().width);
        let title = if let Some(alias) = source_alias(device, view.devices, width) {
            theme::padded_panel_label(&format!("{alias} · {device}"))
        } else {
            theme::padded_panel_label(device)
        };
        panel = panel.title_bottom(theme::panel_title(title));
    }
    frame.render_widget(Paragraph::new(lines).block(panel), area);
    render_hilog_status(frame, area, view, decorations);
}

fn source_alias(id: &str, devices: &[DeviceLogDevice], width: u16) -> Option<String> {
    let label_width = width - theme::LOG_SOURCE_SEPARATOR_WIDTH;
    let reserved_alias = id.strip_prefix('D').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    });
    if display_width(id) <= u64::from(label_width) && !reserved_alias {
        return None;
    }
    Some(
        devices
            .iter()
            .position(|device| device.id == id)
            .map_or_else(|| "?".to_owned(), |index| format!("D{}", index + 1)),
    )
}

fn source_column(source: Option<&str>, devices: &[DeviceLogDevice], width: u16) -> String {
    let source = source.unwrap_or("");
    let alias = source_alias(source, devices, width);
    let label = alias.as_deref().unwrap_or(source);
    let padding =
        u64::from(width - theme::LOG_SOURCE_SEPARATOR_WIDTH).saturating_sub(display_width(label));
    format!(
        "{label}{:padding$}{}",
        "",
        theme::LOG_SOURCE_SEPARATOR,
        padding = padding as usize
    )
}

fn render_fault_log(frame: &mut Frame, area: Rect, view: &AppView<'_>) {
    let Some(result) = view.fault_result else {
        frame.render_widget(
            Paragraph::new(view.fault_status).block(theme::panel(" FAULT LOG ")),
            area,
        );
        return;
    };
    if result.entries.is_empty() {
        frame.render_widget(
            Paragraph::new(result.message.as_str()).block(theme::panel(" FAULT LOG ")),
            area,
        );
        return;
    }
    let [list, inspector] = Layout::horizontal([
        Constraint::Percentage(theme::FAULT_LIST_PERCENT),
        Constraint::Fill(1),
    ])
    .areas(area);
    let list_height = theme::panel_content_height(list.height);
    let selected = view.selected_fault.min(result.entries.len() - 1);
    let list_start = selected
        .saturating_add(1)
        .saturating_sub(list_height)
        .min(result.entries.len().saturating_sub(list_height));
    let rows = result
        .entries
        .iter()
        .enumerate()
        .skip(list_start)
        .take(list_height)
        .map(|(index, entry)| {
            Line::styled(
                format!("{}{}{}", index + 1, theme::DEVICE_FIELD_GAP, entry.id),
                theme::selected_row(index == view.selected_fault),
            )
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(rows).block(theme::panel(" ENTRIES ")), list);
    let raw = &result.entries[selected].raw;
    let inspector_height = theme::panel_content_height(inspector.height);
    let visible_raw = raw
        .lines()
        .skip(view.fault_scroll)
        .take(inspector_height)
        .map(|line| Line::raw(line.to_string()))
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(visible_raw).block(theme::panel(" RAW DIAGNOSTIC · PgUp/PgDn inspect ")),
        inspector,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};

    #[test]
    fn mixed_view_places_source_and_text_in_distinct_columns() {
        let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
        let lines = vec!["1 W first".to_owned(), "2 E second".to_owned()];
        let devices = ["phone-a", "device-id-that-needs-a-short-alias"].map(|id| DeviceLogDevice {
            id: id.into(),
            label: id.into(),
            status: "online".into(),
            detail: String::new(),
        });
        let sources = devices.each_ref().map(|device| Some(device.id.clone()));
        let layout = app_layout_with_sources(Rect::new(0, 0, 80, 20), true);
        let decorations = DecorationCache::new().prepare(
            &lines,
            0,
            DecorationViewport {
                width: layout.log_content_width,
                height: layout.log_content_height,
                horizontal_offset: 0,
                soft_wrap: false,
                start_cell: 0,
            },
        );
        terminal
            .draw(|frame| {
                render_app_with_device_panels(
                    frame,
                    AppView {
                        device_id: None,
                        device_status: "",
                        devices: &devices,
                        selected_device: 0,
                        tab: LogTab::HiLog,
                        stream_state: &StreamState::Streaming,
                        pending_stream_action: None,
                        connection_status: "Devices ready",
                        fault_status: "",
                        action_error: None,
                        raw_count: 2,
                        visible_count: 2,
                        following_latest: false,
                        filter_query: "",
                        active_filter: None,
                        filter_error: None,
                        find_query: "",
                        find_status: (0, 0),
                        current_find_visible_index: None,
                        window_start: 0,
                        window_start_cell: 0,
                        horizontal_offset: 0,
                        soft_wrap: false,
                        lines: &lines,
                        log_selection: None,
                        input_mode: InputMode::Normal,
                        overlay: OverlayMode::None,
                        input: TextInputView::at_end(""),
                        fault_result: None,
                        selected_fault: 0,
                        fault_scroll: 0,
                    },
                    &decorations,
                    DevicePanelView {
                        active_streams: 2,
                        sources: Some(&sources),
                    },
                );
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let original = app_layout(buffer.area).log_content;
        let read = |x: u16, y: u16, width: u16| -> String {
            (x..x + width)
                .map(|column| buffer[(column, y)].symbol())
                .collect()
        };
        assert_eq!(read(original.x, original.y, 7), "phone-a");
        assert_eq!(read(original.x, original.y + 1, 2), "D2");
        assert_eq!(read(layout.log_content.x, original.y, 9), "1 W first");
        assert_eq!(
            buffer[(original.x, original.y)].fg,
            buffer[(original.x, original.y + 1)].fg
        );
    }
}
