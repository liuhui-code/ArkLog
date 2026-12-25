use arklog::{
    render_app, AppView, DisplayColumns, InputMode, LogTab, OverlayMode, StreamState, TextInputView,
};
use ratatui::{backend::TestBackend, Terminal};
use regex::Regex;

#[test]
fn minimum_width_hilog_view_maximizes_log_workspace_without_a_footer() {
    let lines = vec!["0 I live log".to_string()];
    let backend = TestBackend::new(72, 16);
    let mut terminal = Terminal::new(backend).expect("terminal");
    draw_hilog(&mut terminal, &lines, None);

    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(rendered.contains("live log"));
    assert!(rendered.contains("HiLog"));
    assert!(rendered.contains("Fault Log"));
    assert!(
        rendered.contains("F1/F2"),
        "view shortcuts must remain visible at 72 columns"
    );
    assert!(rendered.contains("REGEX FILTER"));
    assert!(rendered.contains("LIVE"));
    assert!(!rendered.contains("VISIBLE  │  FIND"));
    assert_eq!(terminal.backend().buffer()[(0, 15)].symbol(), "╰");
    assert_eq!(terminal.backend().buffer()[(71, 15)].symbol(), "╯");
}

#[test]
fn measured_wide_log_glyphs_release_their_cells_and_styles_when_cleared() {
    DisplayColumns::for_terminal(vec![("·", 2), ("Ω", 2)]).run(|| {
        let mut terminal = Terminal::new(TestBackend::new(72, 16)).unwrap();
        let mut fresh = Terminal::new(TestBackend::new(72, 16)).unwrap();
        let filter = Regex::new("Ω").unwrap();
        draw_hilog(
            &mut terminal,
            &["AΩB中e\u{301}👩‍💻TAIL".into()],
            Some(&filter),
        );
        let frame = terminal.backend().buffer();
        assert_eq!(frame[(2, 4)].symbol(), "Ω");
        assert_eq!(frame[(4, 4)].symbol(), "B");
        assert_ne!(frame[(2, 4)].fg, frame[(4, 4)].fg);
        assert_eq!(frame[(10, 4)].symbol(), "T");

        draw_hilog(&mut terminal, &[], None);
        draw_hilog(&mut fresh, &[], None);
        assert_eq!(terminal.backend().buffer(), fresh.backend().buffer());
    });
}

#[test]
fn overflow_indicator_preserves_its_reserved_column_when_the_terminal_widens_it() {
    DisplayColumns::for_terminal(vec![("·", 1), ("›", 2)]).run(|| {
        let mut terminal = Terminal::new(TestBackend::new(72, 16)).unwrap();
        draw_hilog(&mut terminal, &["a".repeat(100)], None);
        let frame = terminal.backend().buffer();
        assert_eq!(frame[(69, 4)].symbol(), "a");
        assert_eq!(frame[(70, 4)].symbol(), ">");
        assert_eq!(frame[(71, 4)].symbol(), "│");
    });
}

#[test]
fn resizing_to_a_viewport_without_rows_does_not_draw_a_title_outside_it() {
    let mut terminal = Terminal::new(TestBackend::new(80, 0)).unwrap();
    draw_hilog(&mut terminal, &[], None);
    assert!(terminal.backend().buffer().content().is_empty());
}

fn draw_hilog(terminal: &mut Terminal<TestBackend>, lines: &[String], filter: Option<&Regex>) {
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
                    stream_state: &StreamState::Streaming,
                    pending_stream_action: None,
                    connection_status: "Devices ready",
                    fault_status: "Not loaded",
                    action_error: None,
                    raw_count: lines.len() as u64,
                    visible_count: lines.len() as u64,
                    following_latest: true,
                    filter_query: "",
                    active_filter: filter,
                    filter_error: None,
                    find_query: "",
                    find_status: (0, 0),
                    current_find_visible_index: None,
                    window_start: 0,
                    window_start_cell: 0,
                    horizontal_offset: 0,
                    soft_wrap: false,
                    log_selection: None,
                    lines,
                    input_mode: InputMode::Normal,
                    overlay: OverlayMode::None,
                    input: TextInputView::at_end(""),
                    fault_result: None,
                    selected_fault: 0,
                    fault_scroll: 0,
                },
            );
        })
        .expect("draw");
}
