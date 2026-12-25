use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::Tabs,
    Frame,
};

use crate::{
    input_ui::render_text_input, log_geometry::display_width, theme, LogTab, StreamAction,
    StreamState,
};

use super::{
    cells::{line_width, render_panel},
    AppView, DevicePanelView, InputMode, OverlayMode,
};

pub(super) fn render_header(
    frame: &mut Frame,
    area: Rect,
    view: &AppView<'_>,
    panels: Option<&DevicePanelView<'_>>,
) {
    let narrow = area.width < theme::NARROW_CONTROLS_BREAKPOINT;
    let connection_failed = is_connection_error(view.connection_status);
    let stale_while_live = connection_failed && *view.stream_state == StreamState::Streaming;
    let query_shows_connection = view.overlay == OverlayMode::None
        && view.input_mode == InputMode::Normal
        && connection_failed
        && !stale_while_live;
    let has_panel = view.device_id.is_some() || panels.is_some();
    let (device_width, status_width) = if narrow {
        (
            theme::NARROW_DEVICE_WIDTH,
            theme::NARROW_RUNTIME_STATUS_WIDTH,
        )
    } else {
        (theme::DEVICE_WIDTH, theme::RUNTIME_STATUS_WIDTH)
    };
    let [device, tabs, query, stream] = Layout::horizontal([
        Constraint::Length(device_width),
        Constraint::Length(theme::LOG_TABS_WIDTH),
        Constraint::Fill(1),
        Constraint::Length(status_width),
    ])
    .areas(area);
    let pending_label = match (view.pending_stream_action, view.stream_state) {
        (Some(StreamAction::Start), StreamState::Stopping) => Some("RESTART QUEUED"),
        (Some(StreamAction::Start), _) => Some("START QUEUED"),
        (Some(StreamAction::Stop), _) => Some("STOP QUEUED"),
        (None, _) => None,
    };
    let device_label = view.device_id.map(|id| {
        view.devices
            .iter()
            .find(|device| device.id == id)
            .map_or(id, |device| device.label.as_str())
    });
    let device_content_width = theme::panel_content_width(device.width);
    let device_line = match device_label {
        Some(label) => {
            let marker = Span::styled(
                theme::DEVICE_STATUS_MARKER,
                theme::connection_status(view.device_status),
            );
            let status = view.device_status.to_ascii_uppercase();
            let mut line = Line::from(vec![marker, Span::styled(label, theme::emphasized_text())]);
            let remaining = device_content_width.saturating_sub(line_width(&line));
            let status_width = display_width(&status) as usize;
            if let Some(gap) = [theme::DEVICE_FIELD_GAP, theme::COMPACT_DEVICE_FIELD_GAP]
                .into_iter()
                .find(|gap| gap.len() + status_width <= remaining)
            {
                line.spans.push(Span::raw(format!("{gap}{status}")));
            }
            line
        }
        None if panels.is_some() && view.devices.is_empty() => Line::from(vec![
            Span::styled("All", theme::emphasized_text()),
            Span::styled(" | 0 online", theme::text(theme::Tone::Muted)),
        ]),
        None if panels.is_some() => Line::styled("All", theme::emphasized_text()),
        None => Line::styled(
            pending_label.unwrap_or(if view.connection_status == "Select an online device" {
                "Select device"
            } else {
                "No devices"
            }),
            theme::text(theme::Tone::Warning),
        ),
    };
    let device_line = if line_width(&device_line) <= device_content_width {
        device_line.centered()
    } else {
        device_line
    };
    render_panel(
        frame,
        device,
        if stale_while_live {
            " HDC STALE "
        } else if panels.is_some() {
            " Ctrl+D PANEL "
        } else {
            " DEVICE "
        },
        device_line,
    );
    render_panel(frame, tabs, " LOG VIEWS | F1/F2 ", "");
    frame.render_widget(
        Tabs::new([" HiLog ", " Fault Log "])
            .select(usize::from(view.tab == LogTab::FaultLog))
            .divider(theme::column_divider())
            .highlight_style(theme::selected_tab()),
        theme::panel_content_area(tabs),
    );
    render_query(frame, query, view, query_shows_connection);
    // Keep stream status cells fixed-width in terminals with different glyph-width settings.
    let (stream_label, tone) = match view.stream_state {
        StreamState::Starting => ("STARTING", theme::Tone::Info),
        StreamState::Streaming => ("LIVE", theme::Tone::Success),
        StreamState::Stopping => ("STOPPING", theme::Tone::Warning),
        StreamState::Stopped => ("STOPPED", theme::Tone::Warning),
        StreamState::Error { active: true, .. } => ("! ACTIVE", theme::Tone::Error),
        StreamState::Error { active: false, .. } => ("! STOPPED", theme::Tone::Error),
    };
    let stream_label = match panels {
        Some(panels)
            if panels.active_streams > 0 && *view.stream_state == StreamState::Streaming =>
        {
            format!(
                "LIVE {}/{}",
                panels.active_streams,
                view.devices.len().max(panels.active_streams)
            )
        }
        _ => stream_label.to_owned(),
    };
    let width = theme::panel_content_width(stream.width);
    let (title, line) = if !has_panel {
        let (label, tone) = match view.connection_status {
            "No devices" => ("NO DEVICES", theme::Tone::Warning),
            "Refreshing devices" => ("REFRESHING", theme::Tone::Info),
            "Select an online device" => ("SELECT DEVICE", theme::Tone::Warning),
            "Devices ready" => ("READY", theme::Tone::Info),
            _ => ("HDC ERROR", theme::Tone::Error),
        };
        let title = if query_shows_connection {
            " STATUS "
        } else {
            " CONNECTION "
        };
        (title, Line::styled(label, theme::strong_text(tone)))
    } else {
        let mut line = Line::styled(stream_label, theme::strong_text(tone));
        if let Some(queued) = pending_label {
            let suffix = format!("{}{queued}", theme::DEVICE_FIELD_GAP);
            if line_width(&line) + display_width(&suffix) as usize <= width {
                line.spans.push(Span::raw(suffix));
            } else if matches!(view.stream_state, StreamState::Error { .. }) {
                line = Line::styled(format!("! {queued}"), theme::strong_text(tone));
            } else {
                line = Line::styled(queued, theme::strong_text(theme::Tone::Warning));
            }
        } else if matches!(view.stream_state, StreamState::Error { .. }) {
            let error = format!("{}{}", theme::DEVICE_FIELD_GAP, view.stream_state.message());
            line.spans.push(Span::raw(error));
        }
        (" STREAM ", line)
    };
    let line = if line_width(&line) <= width {
        line.centered()
    } else {
        line
    };
    render_panel(frame, stream, title, line);
}

fn is_connection_error(status: &str) -> bool {
    !matches!(
        status,
        "Devices ready" | "No devices" | "Refreshing devices" | "Select an online device"
    )
}

fn render_query(frame: &mut Frame, area: Rect, view: &AppView<'_>, show_connection_error: bool) {
    let (titles, value, tone): (&[&str], _, _) = if view.overlay == OverlayMode::Devices {
        (
            &[
                " CONNECTED DEVICES | Ctrl+R refresh | ESC CLOSE ",
                " DEVICES | ESC CLOSE ",
                " DEVICES ",
            ],
            view.connection_status,
            theme::Tone::Info,
        )
    } else {
        match view.input_mode {
            InputMode::Filter => (
                &[
                    " REGEX FILTER | TAB COMPLETE | ENTER APPLY | UP/DOWN HISTORY ",
                    " REGEX FILTER | TAB COMPLETE | ENTER APPLY ",
                    " REGEX FILTER ",
                ],
                view.input.text,
                theme::Tone::Warning,
            ),
            InputMode::Find => (
                &[
                    " FIND IN HILOG | ENTER NEXT | Ctrl+A/C/X/V/Z ",
                    " FIND IN HILOG | ENTER NEXT ",
                    " FIND HILOG ",
                ],
                view.input.text,
                theme::Tone::Accent,
            ),
            InputMode::Normal if show_connection_error => (
                &[" CONNECTION "],
                view.connection_status,
                theme::Tone::Error,
            ),
            InputMode::Normal if view.tab == LogTab::FaultLog => (
                &[" FAULT LOG | Ctrl+R REFRESH ", " FAULT LOG "],
                "Inspect raw device diagnostics",
                theme::Tone::Muted,
            ),
            InputMode::Normal => (
                &[" REGEX FILTER | Ctrl+E TO EDIT ", " REGEX FILTER "],
                if view.filter_query.is_empty() {
                    "<all raw logs>"
                } else {
                    view.filter_query
                },
                theme::Tone::Muted,
            ),
        }
    };
    let title = titles
        .iter()
        .copied()
        .find(|title| display_width(title) <= theme::panel_content_width(area.width) as u64)
        .unwrap_or_default();
    if matches!(view.input_mode, InputMode::Filter | InputMode::Find) {
        let mut input = view.input;
        if view.input_mode == InputMode::Filter
            && view.overlay == OverlayMode::None
            && view.tab == LogTab::HiLog
            && input.text.is_empty()
        {
            input.suggestion = Some(theme::FILTER_INPUT_HINT);
        }
        render_text_input(frame, area, title, input, tone);
        return;
    }
    let error = view.action_error.or(view.filter_error);
    let value = error.unwrap_or(value);
    let tone = if error.is_some() {
        theme::Tone::Error
    } else {
        tone
    };
    render_panel(
        frame,
        area,
        title,
        Line::from(Span::styled(value, theme::text(tone))),
    );
}
