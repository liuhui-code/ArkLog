use arklog::{
    app_layout, app_layout_with_sources, render_app, render_app_with_device_panels, AppView,
    DecorationCache, DecorationViewport, DevicePanelView, InputMode, LogTab, OverlayMode,
    StreamState, TextInput, WindowDecorations,
};
use arklog_core::DeviceLogDevice;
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

fn three_devices() -> [DeviceLogDevice; 3] {
    [("A", "online"), ("B", "offline"), ("C", "offline")].map(|(id, status)| DeviceLogDevice {
        id: id.to_owned(),
        label: id.to_owned(),
        status: status.to_owned(),
        detail: String::new(),
    })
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
                if status == "SDK failed"
                    && mode == InputMode::Normal
                    && overlay == OverlayMode::None
                {
                    assert!(header.contains("SDK failed"), "{width} {status}: {header}");
                } else {
                    assert!(right.contains(summary), "{width} {status}: {header}");
                }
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
fn live_device_panels_keep_the_filter_visible_during_a_discovery_timeout() {
    let devices = three_devices();
    let input = TextInput::new("");
    let decorations = WindowDecorations::default();
    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();

    for (connection, stale) in [
        ("Devices ready", false),
        ("Command timed out after 3000 ms: hdc", true),
        ("Devices ready", false),
    ] {
        terminal
            .draw(|frame| {
                let mut view = disconnected_view(&input, &StreamState::Streaming);
                view.devices = &devices;
                view.connection_status = connection;
                render_app_with_device_panels(
                    frame,
                    view,
                    &decorations,
                    DevicePanelView {
                        active_streams: 1,
                        sources: None,
                    },
                );
            })
            .unwrap();

        let rendered = terminal.backend().to_string();
        assert!(rendered.contains("LIVE 1/3"), "{rendered}");
        assert!(rendered.contains("level:WARN"), "{rendered}");
        assert!(!rendered.contains("3000 ms"), "{rendered}");
        assert_eq!(rendered.contains("HDC STALE"), stale, "{rendered}");
    }
}

#[test]
fn device_panel_stream_status_uses_fixed_width_text_across_redraws() {
    let devices = three_devices();
    let input = TextInput::new("");
    let decorations = WindowDecorations::default();

    for width in [72, 96, 120] {
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        for (stream, active, connection, expected) in [
            (StreamState::Starting, 0, "Devices ready", "STARTING"),
            (StreamState::Streaming, 1, "Devices ready", "LIVE 1/3"),
            (StreamState::Streaming, 1, "Refreshing devices", "LIVE 1/3"),
            (StreamState::Stopping, 0, "Devices ready", "STOPPING"),
            (StreamState::Stopped, 0, "Devices ready", "STOPPED"),
            (StreamState::Streaming, 1, "Devices ready", "LIVE 1/3"),
        ] {
            terminal
                .draw(|frame| {
                    let mut view = disconnected_view(&input, &stream);
                    view.devices = &devices;
                    view.connection_status = connection;
                    render_app_with_device_panels(
                        frame,
                        view,
                        &decorations,
                        DevicePanelView {
                            active_streams: active,
                            sources: None,
                        },
                    );
                })
                .unwrap();

            let buffer = terminal.backend().buffer();
            let row = (0..width)
                .map(|x| buffer[(x, 1)].symbol())
                .collect::<String>();
            // The status must use the same display-cell widths in Western and CJK terminals.
            let status = row.rsplit('│').nth(1).unwrap();
            assert_eq!(status.trim(), expected, "{row}");
            let left_space = status.len() - status.trim_start().len();
            let right_space = status.len() - status.trim_end().len();
            assert!(
                left_space.abs_diff(right_space) <= 1,
                "width={width}: {row}"
            );
        }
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
fn all_devices_label_is_centered_in_wide_and_compact_headers() {
    let devices = three_devices();
    let input = TextInput::new("");
    for width in [72, 120] {
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        terminal
            .draw(|frame| {
                let mut view = disconnected_view(&input, &StreamState::Streaming);
                view.devices = &devices;
                render_app_with_device_panels(
                    frame,
                    view,
                    &WindowDecorations::default(),
                    DevicePanelView {
                        active_streams: 1,
                        sources: None,
                    },
                );
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let device = (1..width)
            .map(|x| buffer[(x, 1)].symbol())
            .take_while(|symbol| *symbol != "│")
            .collect::<String>();
        assert_eq!(device.trim(), "All");
        let left_space = device.len() - device.trim_start().len();
        let right_space = device.len() - device.trim_end().len();
        assert!(
            left_space.abs_diff(right_space) <= 1,
            "width={width}: |{device}|"
        );
    }
}

#[test]
fn single_device_logs_begin_after_two_cells_of_padding() {
    let devices = three_devices();
    let input = TextInput::new("");
    let mut terminal = Terminal::new(TestBackend::new(120, 20)).unwrap();
    terminal
        .draw(|frame| {
            let baseline = app_layout(frame.area());
            let geometry = app_layout_with_sources(frame.area(), false);
            let first_row = format!(
                "first{:fill$}last",
                "",
                fill = baseline.log_content_width - 2 - 9
            );
            let lines = [first_row, "second row".to_owned()];
            let decorations = DecorationCache::new().prepare(
                &lines,
                0,
                DecorationViewport {
                    width: geometry.log_content_width,
                    height: geometry.log_content_height,
                    horizontal_offset: 0,
                    soft_wrap: false,
                    start_cell: 0,
                },
            );
            let mut view = disconnected_view(&input, &StreamState::Streaming);
            view.device_id = Some("A");
            view.device_status = "online";
            view.devices = &devices;
            view.lines = &lines;
            render_app_with_device_panels(
                frame,
                view,
                &decorations,
                DevicePanelView {
                    active_streams: 1,
                    sources: None,
                },
            );
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let layout = app_layout_with_sources(buffer.area, false);
    let row = |y| {
        (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect::<String>()
    };
    assert!(row(layout.log_content.y).starts_with("│  first"));
    assert!(row(layout.log_content.y).ends_with("last│"));
    assert!(row(layout.log_content.y + 1).starts_with("│  second row"));
    assert_eq!(layout.log_content.x, 3);
    assert_eq!(layout.log_content_width, 116);
}

#[test]
fn header_columns_stay_put_through_query_editing_and_device_discovery() {
    let devices = three_devices();
    let input = TextInput::new("needle");
    let decorations = WindowDecorations::default();
    let stream = StreamState::Stopped;

    for width in [72, 95, 96, 120] {
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        let mut expected_borders = None;
        for (mode, connection, selected, panel_view) in [
            (InputMode::Normal, "Devices ready", true, true),
            (InputMode::Filter, "Devices ready", true, true),
            (InputMode::Find, "Refreshing devices", true, true),
            (InputMode::Normal, "SDK failed", false, false),
            (InputMode::Normal, "No devices", false, false),
            (InputMode::Normal, "Devices ready", true, true),
        ] {
            terminal
                .draw(|frame| {
                    let mut view = disconnected_view(&input, &stream);
                    view.devices = &devices;
                    view.device_id = selected.then_some("A");
                    view.device_status = "online";
                    view.input_mode = mode;
                    view.connection_status = connection;
                    if panel_view {
                        render_app_with_device_panels(
                            frame,
                            view,
                            &decorations,
                            DevicePanelView {
                                active_streams: 0,
                                sources: None,
                            },
                        );
                    } else {
                        render_app(frame, view);
                    }
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let borders = (0..width)
                .filter(|&x| buffer[(x, 0)].symbol() == "╭")
                .collect::<Vec<_>>();
            assert_eq!(borders.len(), 4, "width={width}, {mode:?}, {connection}");
            if panel_view {
                let device_title = (1..borders[1])
                    .map(|x| buffer[(x, 0)].symbol())
                    .collect::<String>();
                assert!(
                    device_title.contains("PANEL"),
                    "width={width}: {device_title}"
                );
            }
            assert_eq!(
                &borders,
                expected_borders.get_or_insert_with(|| borders.clone()),
                "width={width}, {mode:?}, {connection}"
            );
        }
    }
}

#[test]
fn query_titles_show_complete_labels_at_narrow_widths() {
    let input = TextInput::new("needle");
    for width in [72, 80, 95, 96, 120, 150] {
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        for (mode, allowed_titles) in [
            (
                InputMode::Filter,
                [
                    "REGEX FILTER",
                    "REGEX FILTER | TAB COMPLETE | ENTER APPLY",
                    "REGEX FILTER | TAB COMPLETE | ENTER APPLY | UP/DOWN HISTORY",
                ],
            ),
            (
                InputMode::Find,
                [
                    "FIND HILOG",
                    "FIND IN HILOG | ENTER NEXT",
                    "FIND IN HILOG | ENTER NEXT | Ctrl+A/C/X/V/Z",
                ],
            ),
        ] {
            terminal
                .draw(|frame| {
                    let mut view = disconnected_view(&input, &StreamState::Stopped);
                    view.input_mode = mode;
                    render_app(frame, view);
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let row = (0..width)
                .map(|x| buffer[(x, 0)].symbol())
                .collect::<String>();
            let title = row
                .split('╭')
                .nth(3)
                .unwrap()
                .trim_end_matches(['╮', '─', ' '])
                .trim();
            assert!(allowed_titles.contains(&title), "width={width}: {row}");
            if width == 120 && mode == InputMode::Filter {
                assert!(title.contains("ENTER APPLY"), "width={width}: {row}");
            }
            if width == 150 && mode == InputMode::Filter {
                assert!(title.contains("UP/DOWN HISTORY"), "width={width}: {row}");
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn query_mode_round_trip_leaves_no_residue_when_shortcut_glyphs_are_wide() {
    use ratatui::{backend::CrosstermBackend, layout::Rect, TerminalOptions, Viewport};
    use std::{cell::RefCell, io};

    struct Capture<'a>(&'a RefCell<Vec<u8>>);

    impl io::Write for Capture<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn recording_terminal(
        bytes: &RefCell<Vec<u8>>,
        width: u16,
    ) -> Terminal<CrosstermBackend<Capture<'_>>> {
        Terminal::with_options(
            CrosstermBackend::new(Capture(bytes)),
            TerminalOptions {
                viewport: Viewport::Fixed(Rect::new(0, 0, width, 20)),
            },
        )
        .unwrap()
    }

    let input = TextInput::new("");
    let stream = StreamState::Stopped;
    let draw = |frame: &mut ratatui::Frame, mode, overlay| {
        let mut view = disconnected_view(&input, &stream);
        view.input_mode = mode;
        view.overlay = overlay;
        view.filter_query = "";
        render_app(frame, view);
    };
    for width in [150, 120, 72] {
        let mut baseline = Terminal::new(TestBackend::new(width, 20)).unwrap();
        baseline
            .draw(|frame| draw(frame, InputMode::Normal, OverlayMode::None))
            .unwrap();
        let buf = baseline.backend().buffer();
        let borders = (0..width)
            .filter(|&x| buf[(x, 0)].symbol() == "╭")
            .collect::<Vec<_>>();
        let query = usize::from(borders[2] + 1)..usize::from(borders[3] - 1);
        let before = [0, 1].map(|y| {
            (0..width)
                .map(|x| buf[(x, y)].symbol().chars().next().unwrap())
                .collect::<Vec<_>>()
        });
        let query_rows = |rows: &[Vec<char>; 2]| {
            rows.each_ref()
                .map(|row| row[query.clone()].iter().collect::<String>())
        };

        for (mode, overlay) in [
            (InputMode::Filter, OverlayMode::None),
            (InputMode::Find, OverlayMode::None),
            (InputMode::Normal, OverlayMode::Devices),
        ] {
            let bytes = RefCell::new(Vec::new());
            let mut terminal = recording_terminal(&bytes, width);
            terminal
                .draw(|frame| draw(frame, InputMode::Normal, OverlayMode::None))
                .unwrap();
            bytes.borrow_mut().clear();
            terminal.draw(|frame| draw(frame, mode, overlay)).unwrap();
            terminal
                .draw(|frame| draw(frame, InputMode::Normal, OverlayMode::None))
                .unwrap();

            // Start with the normal layout in place to isolate the mode-change diffs.
            // The device discovery check below also replays the initial header.
            let mut after = before.clone();
            replay_header_writes(&bytes.borrow(), &mut after);
            assert_eq!(
                query_rows(&after),
                query_rows(&before),
                "width={width} {mode:?} {overlay:?}"
            );
        }

        let devices = three_devices();
        let draw_startup = |frame: &mut ratatui::Frame, devices: &[DeviceLogDevice]| {
            let mut view = disconnected_view(&input, &stream);
            view.devices = devices;
            render_app_with_device_panels(
                frame,
                view,
                &WindowDecorations::default(),
                DevicePanelView {
                    active_streams: 0,
                    sources: None,
                },
            );
        };
        let bytes = RefCell::new(Vec::new());
        let mut terminal = recording_terminal(&bytes, width);
        terminal.draw(|frame| draw_startup(frame, &[])).unwrap();
        terminal
            .draw(|frame| draw_startup(frame, &devices))
            .unwrap();
        baseline
            .draw(|frame| draw_startup(frame, &devices))
            .unwrap();
        let mut after = [0, 1].map(|_| vec![' '; usize::from(width)]);
        replay_header_writes(&bytes.borrow(), &mut after);
        let actual = after.map(|row| row.iter().collect::<String>());
        let expected = [0, 1].map(|y| {
            (0..width)
                .map(|x| baseline.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
        });
        assert_eq!(actual, expected, "width={width} device discovery");
    }
}

#[cfg(unix)]
fn replay_header_writes(bytes: &[u8], rows: &mut [Vec<char>; 2]) {
    let mut chars = std::str::from_utf8(bytes).unwrap().chars();
    let (mut x, mut y) = (0, 0);
    while let Some(symbol) = chars.next() {
        if symbol == '\x1b' {
            assert_eq!(chars.next(), Some('['));
            let mut parameters = String::new();
            let command = loop {
                let char = chars.next().expect("CSI command terminator");
                if ('@'..='~').contains(&char) {
                    break char;
                }
                parameters.push(char);
            };
            match command {
                'H' => {
                    let (row, column) = parameters.split_once(';').unwrap();
                    (x, y) = (
                        column.parse::<usize>().unwrap() - 1,
                        row.parse::<usize>().unwrap() - 1,
                    );
                }
                'm' | 'h' | 'l' => {}
                _ => panic!("unexpected Crossterm command: {parameters}{command}"),
            }
        } else {
            // Reproduce the tested width policy for these header glyphs.
            // The rest of this fixture advances one cell per character.
            let wide = matches!(symbol, '·' | '↑' | '↓');
            if let Some(row) = rows.get_mut(y) {
                if let Some(cell) = row.get_mut(x) {
                    *cell = symbol;
                }
                if wide {
                    if let Some(cell) = row.get_mut(x + 1) {
                        *cell = ' ';
                    }
                }
            }
            x += 1 + usize::from(wide);
        }
    }
}

#[test]
fn hilog_counts_remain_anchored_during_live_redraws() {
    let input = TextInput::new("");
    for width in [72, 95, 96, 120] {
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        let mut initial_columns = None;
        let mut initial_row = None;
        for (following, wrap, indexing, pending, deferred, count) in [
            (true, false, false, false, false, 9),
            (true, false, false, true, false, 10),
            (true, false, true, true, false, 10),
            (false, true, false, false, true, 111),
            (false, false, false, false, false, u64::MAX),
            (true, false, false, false, false, 9),
        ] {
            terminal
                .draw(|frame| {
                    let mut view = disconnected_view(&input, &StreamState::Streaming);
                    view.following_latest = following;
                    view.soft_wrap = wrap;
                    view.raw_count = count;
                    view.visible_count = count;
                    view.find_status = (count, count);
                    render_app_with_device_panels(
                        frame,
                        view,
                        &WindowDecorations {
                            indexing,
                            pending,
                            deferred,
                            ..Default::default()
                        },
                        DevicePanelView {
                            active_streams: 1,
                            sources: None,
                        },
                    );
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let y = app_layout(buffer.area).workspace.y;
            let row = (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>();
            let scroll = if following {
                "FOLLOWING LATEST"
            } else {
                "SCROLL PAUSED"
            };
            let columns = [scroll, "VISIBLE", "FIND"].map(|label| {
                let index = row
                    .find(label)
                    .unwrap_or_else(|| panic!("width={width}: {row}"));
                row[..index].chars().count()
            });
            assert_eq!(
                columns,
                *initial_columns.get_or_insert(columns),
                "width={width}: {row}"
            );
            if count == 9 {
                assert_eq!(
                    &row,
                    initial_row.get_or_insert_with(|| row.clone()),
                    "width={width}"
                );
            }
        }
    }
}

#[test]
fn device_list_aligns_status_and_detail_after_wide_or_long_labels() {
    let labels = [
        "phone",
        "中文设备e\u{301}",
        "这是一个很长的设备名称cannot-overflow",
    ];
    let devices = labels.map(|label| DeviceLogDevice {
        id: label.to_owned(),
        label: label.to_owned(),
        status: "online".to_owned(),
        detail: "DETAIL".to_owned(),
    });
    let input = TextInput::new("");
    for width in [72, 120] {
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        terminal
            .draw(|frame| {
                let mut view = disconnected_view(&input, &StreamState::Stopped);
                view.devices = &devices;
                view.overlay = OverlayMode::Devices;
                render_app(frame, view);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let start = app_layout(buffer.area).log_content.y;
        let column = |label: &str, y| {
            (0..=width - label.len() as u16)
                .find(|&x| {
                    label.bytes().enumerate().all(|(offset, byte)| {
                        buffer[(x + offset as u16, y)].symbol().as_bytes() == [byte]
                    })
                })
                .unwrap_or_else(|| panic!("width={width}, missing {label} in row {y}"))
        };
        for y in start + 1..start + devices.len() as u16 {
            assert_eq!(
                column("ONLINE", y),
                column("ONLINE", start),
                "width={width}, row={y}"
            );
            assert_eq!(
                column("DETAIL", y),
                column("DETAIL", start),
                "width={width}, row={y}"
            );
        }
        assert!((0..width).any(|x| buffer[(x, start + 1)].symbol() == "e\u{301}"));
        assert!(!terminal.backend().to_string().contains("cannot-overflow"));
    }
}

#[test]
fn compact_stream_status_keeps_the_error_visible_while_retry_is_queued() {
    let input = TextInput::new("");
    let stream = StreamState::Error {
        active: false,
        message: "Stream exited".to_owned(),
    };
    let mut terminal = Terminal::new(TestBackend::new(72, 20)).unwrap();
    terminal
        .draw(|frame| {
            let mut view = disconnected_view(&input, &stream);
            view.device_id = Some("USB-01");
            view.pending_stream_action = Some(arklog::StreamAction::Start);
            render_app_with_device_panels(
                frame,
                view,
                &WindowDecorations::default(),
                DevicePanelView {
                    active_streams: 0,
                    sources: None,
                },
            );
        })
        .unwrap();
    assert!(terminal.backend().to_string().contains("! START QUEUED"));
}

#[test]
fn live_label_stays_in_place_when_device_counts_gain_a_digit() {
    let input = TextInput::new("");
    let devices = vec![three_devices()[0].clone(); 10];
    let mut terminal = Terminal::new(TestBackend::new(72, 20)).unwrap();
    let mut live_column = None;
    for count in [9, 10, 9] {
        terminal
            .draw(|frame| {
                let mut view = disconnected_view(&input, &StreamState::Streaming);
                view.devices = &devices[..count];
                render_app_with_device_panels(
                    frame,
                    view,
                    &WindowDecorations::default(),
                    DevicePanelView {
                        active_streams: 1,
                        sources: None,
                    },
                );
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let x = (0..=72 - 4)
            .find(|&x| {
                (0..4)
                    .map(|offset| buffer[(x + offset, 1)].symbol())
                    .collect::<String>()
                    == "LIVE"
            })
            .unwrap();
        assert_eq!(x, *live_column.get_or_insert(x), "devices={count}");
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
    assert!(!content.contains("STOPPED"), "{content}");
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
