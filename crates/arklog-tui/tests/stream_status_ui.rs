use arklog::{render_app, AppView, InputMode, LogTab, OverlayMode, StreamState, TextInput};
use ratatui::{backend::TestBackend, Terminal};

fn disconnected_view<'a>(input: &'a TextInput, stream: &'a StreamState) -> AppView<'a> {
    AppView {
        device_id: None,
        device_status: "No devices",
        devices: &[],
        selected_device: 0,
        tab: LogTab::HiLog,
        stream_state: stream,
        pending_stream_action: None,
        connection_status: "No devices",
        fault_status: "Not loaded",
        action_error: None,
        raw_count: 0,
        visible_count: 0,
        following_latest: true,
        filter_query: "level:WARN",
        active_filter: None,
        filter_error: None,
        find_query: "",
        find_status: (0, 0),
        current_find_visible_index: None,
        window_start: 0,
        window_start_cell: 0,
        horizontal_offset: 0,
        soft_wrap: false,
        log_selection: None,
        lines: &[],
        input_mode: InputMode::Normal,
        overlay: OverlayMode::None,
        input: input.view(),
        fault_result: None,
        selected_fault: 0,
        fault_scroll: 0,
    }
}

#[test]
fn no_devices_keeps_a_right_connection_indicator_and_readable_filter() {
    for width in [72, 80, 95, 96, 120] {
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        let input = TextInput::new("");
        let stream = StreamState::Stopped;
        terminal
            .draw(|frame| render_app(frame, disconnected_view(&input, &stream)))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let header = (0..3)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<String>();
        let right = (0..3)
            .map(|y| {
                (width / 2..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<String>();
        assert!(right.contains("CONNECTION"), "width={width}: {header}");
        assert!(right.contains("NO DEVICES"), "width={width}: {header}");
        assert!(header.contains("REGEX FILTER"), "width={width}: {header}");
        assert!(header.contains("level:WARN"), "width={width}: {header}");
        assert!(!header.contains("LIVE"), "width={width}: {header}");
    }
}

#[test]
fn unselected_connection_states_remain_visible_without_duplicate_error_panels() {
    for width in [72, 80, 95, 96, 120] {
        for (status, summary) in [
            ("No devices", "NO DEVICES"),
            ("Refreshing devices", "REFRESHING"),
            ("Select an online device", "SELECT DEVICE"),
            ("Devices ready", "READY"),
            ("SDK failed", "HDC ERROR"),
        ] {
            for (mode, overlay) in [
                (InputMode::Normal, OverlayMode::None),
                (InputMode::Filter, OverlayMode::None),
                (InputMode::Find, OverlayMode::None),
                (InputMode::Normal, OverlayMode::Devices),
            ] {
                let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
                let input = TextInput::new("needle");
                let stream = StreamState::Stopped;
                terminal
                    .draw(|frame| {
                        let mut view = disconnected_view(&input, &stream);
                        view.connection_status = status;
                        view.input_mode = mode;
                        view.overlay = overlay;
                        render_app(frame, view);
                    })
                    .unwrap();
                let b = terminal.backend().buffer();
                let header = (0..3)
                    .map(|y| (0..width).map(|x| b[(x, y)].symbol()).collect::<String>())
                    .collect::<String>();
                let right = (0..3)
                    .map(|y| {
                        (width / 2..width)
                            .map(|x| b[(x, y)].symbol())
                            .collect::<String>()
                    })
                    .collect::<String>();
                assert_eq!(
                    header.matches("CONNECTION").count(),
                    1,
                    "{width} {status}: {header}"
                );
                let expected = if status == "SDK failed"
                    && mode == InputMode::Normal
                    && overlay == OverlayMode::None
                {
                    "SDK failed"
                } else {
                    summary
                };
                assert!(right.contains(expected), "{width} {status}: {header}");
                if mode != InputMode::Normal {
                    assert!(header.contains("needle"), "{header}");
                }
                assert!(!right.contains("LIVE"), "{header}");
            }
        }
    }
}

#[test]
fn connected_stream_stays_live_with_a_readable_filter_at_layout_boundaries() {
    for width in [72, 80, 95, 96, 120] {
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        let input = TextInput::new("");
        let stream = StreamState::Streaming;
        terminal
            .draw(|frame| {
                let mut view = disconnected_view(&input, &stream);
                view.device_id = Some("USB-01");
                view.device_status = "online";
                view.connection_status = "Devices ready";
                render_app(frame, view);
            })
            .unwrap();
        let text = terminal.backend().to_string();
        assert!(text.contains("STREAM"), "{width}: {text}");
        assert!(text.contains("LIVE"), "{width}: {text}");
        assert!(text.contains("level:WARN"), "{width}: {text}");
        assert!(!text.contains("NO DEVICES"), "{width}: {text}");
    }
}

#[test]
fn connection_summary_does_not_leave_a_clipped_start_hint_in_the_device_label() {
    for width in [72, 80, 120] {
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        let input = TextInput::new("");
        let stream = StreamState::Stopped;
        terminal
            .draw(|frame| {
                let mut view = disconnected_view(&input, &stream);
                view.pending_stream_action = Some(arklog::StreamAction::Start);
                render_app(frame, view);
            })
            .unwrap();
        let content = terminal.backend().to_string();
        assert!(content.contains("NO DEVICES"), "{content}");
        assert!(content.contains("START QUEUED"), "{content}");
        assert!(!content.contains("No devices ·"), "{content}");
    }
}

#[test]
fn pending_stop_is_shown_as_stopping_instead_of_stopped() {
    let backend = TestBackend::new(100, 20);
    let mut terminal = Terminal::new(backend).expect("terminal");
    let input = TextInput::new("");

    terminal
        .draw(|frame| {
            render_app(
                frame,
                AppView {
                    device_id: Some("USB-01"),
                    device_status: "online",
                    devices: &[],
                    selected_device: 0,
                    tab: LogTab::HiLog,
                    stream_state: &StreamState::Stopping,
                    pending_stream_action: None,
                    connection_status: "Devices ready",
                    fault_status: "Not loaded",
                    action_error: None,
                    raw_count: 0,
                    visible_count: 0,
                    following_latest: true,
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
                    log_selection: None,
                    lines: &[],
                    input_mode: InputMode::Normal,
                    overlay: OverlayMode::None,
                    input: input.view(),
                    fault_result: None,
                    selected_fault: 0,
                    fault_scroll: 0,
                },
            );
        })
        .expect("draw");

    let content = terminal.backend().to_string();
    assert!(content.contains("STOPPING"), "{content}");
    assert!(!content.contains("■ STOPPED"), "{content}");
}

#[test]
fn action_errors_remain_visible_in_the_compact_top_controls() {
    let backend = TestBackend::new(100, 20);
    let mut terminal = Terminal::new(backend).expect("terminal");
    let input = TextInput::new("");

    terminal
        .draw(|frame| {
            render_app(
                frame,
                AppView {
                    device_id: Some("USB-01"),
                    device_status: "online",
                    devices: &[],
                    selected_device: 0,
                    tab: LogTab::HiLog,
                    stream_state: &StreamState::Stopped,
                    pending_stream_action: None,
                    connection_status: "Devices ready",
                    fault_status: "Not loaded",
                    action_error: Some("HDC stop failed"),
                    raw_count: 0,
                    visible_count: 0,
                    following_latest: true,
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
                    log_selection: None,
                    lines: &[],
                    input_mode: InputMode::Normal,
                    overlay: OverlayMode::None,
                    input: input.view(),
                    fault_result: None,
                    selected_fault: 0,
                    fault_scroll: 0,
                },
            );
        })
        .expect("draw");

    assert!(terminal.backend().to_string().contains("HDC stop failed"));
}
