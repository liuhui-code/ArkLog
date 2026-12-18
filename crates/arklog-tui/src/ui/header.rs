use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Paragraph, Tabs},
    Frame,
};

use crate::{input_ui::render_text_input, theme, LogTab, StreamAction, StreamState};

use super::{AppView, DevicePanelView, InputMode, OverlayMode};

pub(super) fn render_header(
    frame: &mut Frame,
    area: Rect,
    view: &AppView<'_>,
    panels: Option<&DevicePanelView<'_>>,
) {
    let editing_query = matches!(view.input_mode, InputMode::Filter | InputMode::Find);
    let narrow = area.width < theme::NARROW_CONTROLS_BREAKPOINT;
    let query_shows_connection = view.overlay == OverlayMode::None
        && view.input_mode == InputMode::Normal
        && is_connection_error(view.connection_status);
    let has_panel = view.device_id.is_some() || panels.is_some();
    let show_connection_summary = !has_panel && !query_shows_connection;
    let show_connection_details = !has_panel && query_shows_connection;
    let device_width = match (editing_query, show_connection_details, narrow) {
        (true, _, _) => theme::EDITING_DEVICE_WIDTH,
        (false, true, true) => theme::NARROW_EMPTY_DEVICE_WIDTH,
        (false, true, false) => theme::EMPTY_DEVICE_WIDTH,
        (false, false, true) => theme::NARROW_DEVICE_WIDTH,
        (false, false, false) => theme::CONNECTED_DEVICE_WIDTH,
    };
    let status_width = if show_connection_summary {
        theme::CONNECTION_STATUS_WIDTH
    } else if !has_panel {
        theme::HIDDEN_STREAM_WIDTH
    } else if editing_query || narrow {
        theme::NARROW_STREAM_STATUS_WIDTH
    } else {
        theme::CONNECTED_STREAM_STATUS_WIDTH
    };
    let [device, tabs, query, stream] = Layout::horizontal([
        Constraint::Length(device_width),
        Constraint::Length(theme::LOG_TABS_WIDTH),
        Constraint::Fill(1),
        Constraint::Length(status_width),
    ])
    .areas(area);
    let pending_hint = match view.pending_stream_action {
        Some(StreamAction::Start) => " · START QUEUED",
        Some(StreamAction::Stop) => " · STOP QUEUED",
        None => "",
    };
    let device_label = view.device_id.map(|id| {
        view.devices
            .iter()
            .find(|device| device.id == id)
            .map_or(id, |device| device.label.as_str())
    });
    let device_line = match device_label {
        Some(label) => Line::from(vec![
            Span::styled("● ", theme::connection_status(view.device_status)),
            Span::styled(label, theme::emphasized_text()),
            Span::raw(format!(
                "{}{}",
                theme::DEVICE_FIELD_GAP,
                view.device_status.to_ascii_uppercase()
            )),
        ]),
        None if panels.is_some() && view.devices.is_empty() => Line::from(vec![
            Span::styled("All", theme::emphasized_text()),
            Span::styled(" · 0 online", theme::text(theme::Tone::Muted)),
        ]),
        None if panels.is_some() => Line::styled("All", theme::emphasized_text()),
        None if show_connection_summary => Line::styled(
            match view.pending_stream_action {
                Some(StreamAction::Start) => "START QUEUED",
                Some(StreamAction::Stop) => "STOP QUEUED",
                None if view.connection_status == "Select an online device" => "Select device",
                None => "No devices",
            },
            theme::text(theme::Tone::Warning),
        ),
        None => Line::styled(
            format!("No devices · {}{pending_hint}", view.connection_status),
            theme::text(theme::Tone::Warning),
        ),
    };
    frame.render_widget(
        Paragraph::new(device_line).block(theme::panel(if panels.is_some() {
            " Ctrl+D · PANEL "
        } else {
            " DEVICE "
        })),
        device,
    );
    frame.render_widget(
        Tabs::new([" HiLog ", " Fault Log "])
            .select(usize::from(view.tab == LogTab::FaultLog))
            .divider("│")
            .highlight_style(theme::selected_tab())
            .block(theme::panel(" LOG VIEWS · F1/F2 ")),
        tabs,
    );
    render_query(frame, query, view);
    let (stream_label, tone) = match view.stream_state {
        StreamState::Starting => ("◌ STARTING", theme::Tone::Info),
        StreamState::Streaming => ("● LIVE", theme::Tone::Success),
        StreamState::Stopping => ("◌ STOPPING", theme::Tone::Warning),
        StreamState::Stopped => ("■ STOPPED", theme::Tone::Warning),
        StreamState::Error { active: true, .. } => ("! ACTIVE", theme::Tone::Error),
        StreamState::Error { active: false, .. } => ("! STOPPED", theme::Tone::Error),
    };
    let stream_detail = match (view.stream_state, view.pending_stream_action) {
        (StreamState::Stopping, Some(StreamAction::Start)) => "RESTART QUEUED",
        (StreamState::Starting, Some(StreamAction::Stop)) => "STOP QUEUED",
        _ => view.stream_state.message(),
    };
    let stream_line = if let Some(panels) = panels {
        let label = if panels.active_streams > 0 && *view.stream_state == StreamState::Streaming {
            format!(
                "● {}/{} LIVE",
                panels.active_streams,
                view.devices.len().max(panels.active_streams)
            )
        } else {
            stream_label.to_owned()
        };
        Line::from(vec![
            Span::styled(label, theme::strong_text(tone)),
            Span::raw(pending_hint),
        ])
    } else if !has_panel {
        Line::from("")
    } else {
        Line::from(vec![
            Span::styled(stream_label, theme::strong_text(tone)),
            Span::raw(format!("{}{stream_detail}", theme::DEVICE_FIELD_GAP)),
        ])
    };
    if show_connection_summary {
        let (label, tone) = match view.connection_status {
            "No devices" => ("NO DEVICES", theme::Tone::Warning),
            "Refreshing devices" => ("REFRESHING", theme::Tone::Info),
            "Select an online device" => ("SELECT DEVICE", theme::Tone::Warning),
            "Devices ready" => ("READY", theme::Tone::Info),
            _ => ("HDC ERROR", theme::Tone::Error),
        };
        frame.render_widget(
            Paragraph::new(Span::styled(label, theme::strong_text(tone)))
                .block(theme::panel(" CONNECTION ")),
            stream,
        );
    } else if has_panel {
        frame.render_widget(
            Paragraph::new(stream_line).block(theme::panel(" STREAM ")),
            stream,
        );
    }
}

fn is_connection_error(status: &str) -> bool {
    !matches!(
        status,
        "Devices ready" | "No devices" | "Refreshing devices" | "Select an online device"
    )
}

fn render_query(frame: &mut Frame, area: Rect, view: &AppView<'_>) {
    let (title, value, tone) = if view.overlay == OverlayMode::Devices {
        (
            " CONNECTED DEVICES · Ctrl+R refresh · ESC CLOSE ",
            view.connection_status,
            theme::Tone::Info,
        )
    } else {
        match view.input_mode {
            InputMode::Filter => (
                " REGEX FILTER · TAB COMPLETE · ENTER APPLY · ↑/↓ HISTORY ",
                view.input.text,
                theme::Tone::Warning,
            ),
            InputMode::Find => (
                " FIND IN HILOG · ENTER NEXT · Ctrl+A/C/X/V/Z ",
                view.input.text,
                theme::Tone::Accent,
            ),
            InputMode::Normal if is_connection_error(view.connection_status) => {
                (" CONNECTION ", view.connection_status, theme::Tone::Error)
            }
            InputMode::Normal if view.tab == LogTab::FaultLog => (
                " FAULT LOG · Ctrl+R REFRESH ",
                "Inspect raw device diagnostics",
                theme::Tone::Muted,
            ),
            InputMode::Normal => (
                " REGEX FILTER · Ctrl+E TO EDIT ",
                if view.filter_query.is_empty() {
                    "<all raw logs>"
                } else {
                    view.filter_query
                },
                theme::Tone::Muted,
            ),
        }
    };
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
    frame.render_widget(
        Paragraph::new(Span::styled(value, theme::text(tone))).block(theme::panel(title)),
        area,
    );
}
