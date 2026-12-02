use arklog::{
    AppView, ArkLogState, DisplayWindow, InputMode, LogQuery, OverlayMode, StreamState,
    TextInputView,
};
use arklog_core::{spawn_log_reader, DeviceLogOutputBatch, LogBatchSink};
use ratatui::{backend::TestBackend, Terminal};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
#[path = "current.rs"]
mod host;
use host::Host;

#[derive(Clone, Default)]
struct Times {
    generated: f64,
    captured: f64,
    batched: f64,
    consumed: f64,
    displayed: f64,
}
type Trace = Arc<Mutex<Vec<Times>>>;
fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}
fn seq(s: &str) -> usize {
    s.split("seq=")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}
struct Capture {
    stream: UnixStream,
    pending: Vec<u8>,
    trace: Trace,
    start: Instant,
}
impl Read for Capture {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.stream.read(b)?;
        self.pending.extend_from_slice(&b[..n]);
        while let Some(p) = self.pending.iter().position(|&x| x == b'\n') {
            let line = String::from_utf8(self.pending.drain(..=p).collect()).unwrap();
            self.trace.lock().unwrap()[seq(&line)].captured = ms(self.start);
        }
        Ok(n)
    }
}
struct Sink {
    sender: mpsc::SyncSender<DeviceLogOutputBatch>,
    trace: Trace,
    start: Instant,
    max_wait: Mutex<f64>,
}
impl LogBatchSink for Sink {
    fn deliver(&self, b: DeviceLogOutputBatch) {
        let at = ms(self.start);
        {
            let mut tr = self.trace.lock().unwrap();
            for l in &b.lines {
                tr[seq(l)].batched = at;
            }
        }
        let wait = Instant::now();
        self.sender.send(b).unwrap();
        let mut max = self.max_wait.lock().unwrap();
        *max = max.max(ms(wait));
    }
}
fn pct(mut v: Vec<f64>, p: usize) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    v[(v.len() - 1) * p / 100]
}
fn maximum(v: impl Iterator<Item = f64>) -> f64 {
    v.fold(0.0, f64::max)
}

pub fn view<'a>(state: &'a ArkLogState, w: &'a DisplayWindow) -> AppView<'a> {
    AppView {
        device_id: Some("SYNTHETIC"),
        device_status: "online",
        devices: &[],
        selected_device: 0,
        tab: state.tab(),
        stream_state: &StreamState::Streaming,
        pending_stream_action: None,
        connection_status: "Ready",
        fault_status: "",
        action_error: None,
        raw_count: state.raw_count(),
        visible_count: state.visible_count(),
        following_latest: state.is_following_latest(),
        filter_query: state.filter_query(),
        active_filter: state.active_filter(),
        filter_error: state.filter_error(),
        find_query: state.find_query(),
        find_status: state.find_status(),
        current_find_visible_index: None,
        window_start: w.start_record,
        window_start_cell: w.start_cell,
        horizontal_offset: 0,
        soft_wrap: false,
        lines: &w.records,
        log_selection: None,
        input_mode: InputMode::Normal,
        overlay: OverlayMode::None,
        input: TextInputView::at_end(""),
        fault_result: None,
        selected_fault: 0,
        fault_scroll: 0,
    }
}

struct Case {
    name: &'static str,
    query: &'static str,
    rate: usize,
    seconds: usize,
    history: usize,
    switch: bool,
    width: usize,
    slow: bool,
}
fn live(case: Case) {
    let Case {
        name,
        query,
        rate,
        seconds,
        history,
        switch,
        width,
        slow,
    } = case;
    let mut state = ArkLogState::new().unwrap();
    if history > 0 {
        let line = format!(
            "01-01 00:00:00.000 1 1 I App/Tag HEARTBEAT historical {}",
            "a".repeat(220)
        );
        state.append_lines((0..history).map(|_| &line)).unwrap();
    }
    Host::apply(&mut state, query);
    while Host::indexing(&state) {
        let mut h = Host::new();
        h.work(&mut state);
    }
    let count = rate * seconds + if slow { 600 } else { 0 };
    let start = Instant::now();
    let trace: Trace = Arc::new(Mutex::new(vec![Times::default(); count]));
    let produced = Arc::new(AtomicUsize::new(0));
    let (source_tx, source_rx) = mpsc::channel::<String>(); // TEST ONLY: retained upstream, not an ArkLog queue.
    let tr = trace.clone();
    let pr = produced.clone();
    let generator = thread::spawn(move || {
        for i in 0..count {
            let due = if i < rate * seconds {
                Duration::from_secs_f64(i as f64 / rate as f64)
            } else {
                Duration::from_secs(seconds as u64)
                    + Duration::from_secs_f64((i - rate * seconds) as f64 / 600.0)
            };
            thread::sleep(due.saturating_sub(start.elapsed()));
            let at = ms(start);
            tr.lock().unwrap()[i].generated = at;
            source_tx
                .send(format!(
                    "01-01 00:00:00.000 1 1 I App/Tag HEARTBEAT seq={i:08} gen_ms={at:.3} {}\n",
                    "a".repeat(width)
                ))
                .unwrap();
            pr.store(i + 1, Ordering::Release);
        }
    });
    let (mut output, input) = UnixStream::pair().unwrap();
    let writer = thread::spawn(move || {
        for line in source_rx {
            output.write_all(line.as_bytes()).unwrap();
        }
    });
    let (tx, rx) = mpsc::sync_channel(8);
    let sink = Arc::new(Sink {
        sender: tx,
        trace: trace.clone(),
        start,
        max_wait: Mutex::new(0.0),
    });
    let worker = spawn_log_reader(
        "synthetic".into(),
        "synthetic".into(),
        Capture {
            stream: input,
            pending: Vec::new(),
            trace: trace.clone(),
            start,
        },
        sink.clone(),
    );
    let stop = Arc::new(AtomicBool::new(false));
    let input_stop = stop.clone();
    let (key_tx, key_rx) = mpsc::channel();
    let keys = thread::spawn(move || {
        while !input_stop.load(Ordering::Acquire) {
            key_tx.send(Instant::now()).unwrap();
            thread::sleep(Duration::from_millis(100));
        }
    });
    let mut input = arklog::TextInput::new("");
    let mut key_lags = Vec::new();
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    let mut host = Host::new();
    let mut consumed = 0;
    let mut changed = false;
    let mut request_ms = 0.0;
    let mut index_done_ms = 0.0;
    let mut max_backlog = 0;
    let mut frames = 0;
    let mut dirty = true;
    let mut final_drawn = false;
    let mut draw_ms = Vec::new();
    let mut consume_done_ms = 0.0;
    let mut recovery_ms = 0.0;
    while !final_drawn || Host::indexing(&state) {
        if switch && !changed && start.elapsed() >= Duration::from_millis(400) {
            let t = Instant::now();
            Host::apply(&mut state, r"HEARTBEAT.*");
            request_ms = ms(t);
            changed = true;
            dirty = true;
        }
        max_backlog = max_backlog.max(produced.load(Ordering::Acquire).saturating_sub(consumed));
        let before = consumed;
        let turn = Instant::now();
        for _ in 0..8 {
            let Ok(b) = rx.try_recv() else { break };
            let ids: Vec<_> = b.lines.iter().map(|l| seq(l)).collect();
            if slow {
                thread::sleep(Duration::from_millis(5));
            }
            state.append_lines(b.lines).unwrap();
            let at = ms(start);
            let mut tr = trace.lock().unwrap();
            for id in ids {
                assert_eq!(tr[id].consumed, 0.0, "duplicate consumption");
                tr[id].consumed = at;
                consumed += 1;
            }
            if Host::budget_exhausted(turn) {
                break;
            }
        }
        if consumed == count && consume_done_ms == 0.0 {
            consume_done_ms = ms(start);
        }
        let progress = host.work(&mut state);
        dirty |= consumed > before || progress;
        if changed && !Host::indexing(&state) && index_done_ms == 0.0 {
            index_done_ms = ms(start);
        }
        max_backlog = max_backlog.max(produced.load(Ordering::Acquire).saturating_sub(consumed));
        if dirty && host.draw_due() {
            let t = Instant::now();
            let lines = host.draw(&mut state, &mut terminal);
            draw_ms.push(ms(t));
            dirty = false;
            let at = ms(start);
            let mut tr = trace.lock().unwrap();
            for line in lines {
                if !line.contains("seq=") {
                    continue;
                }
                let id = seq(&line);
                if tr[id].displayed == 0.0 {
                    tr[id].displayed = at;
                }
                if id == count - 1 {
                    final_drawn = true;
                }
            }
            frames += 1;
        }
        // Measures dispatch of a scheduled editor event, not OS/physical-key latency.
        let backlog = produced.load(Ordering::Acquire).saturating_sub(consumed);
        if slow
            && start.elapsed() >= Duration::from_secs(seconds as u64)
            && backlog <= 50
            && recovery_ms == 0.0
        {
            recovery_ms = ms(start);
        }
        // Like crossterm::event::poll, an arriving input interrupts the idle wait.
        let wait = host.wait(consumed > before || host.busy(&state));
        if let Ok(generated) = key_rx.recv_timeout(wait) {
            input.insert_text("x");
            key_lags.push(ms(generated));
        }
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "probe timed out: {name}"
        );
    }
    stop.store(true, Ordering::Release);
    keys.join().unwrap();
    generator.join().unwrap();
    writer.join().unwrap();
    worker.join().unwrap();
    assert_eq!(state.raw_count(), (count + history) as u64);
    assert_eq!(state.visible_count(), state.raw_count());
    // Re-read the stored source stream: validates order, loss and duplication independently of trace counters.
    let session_id = state.query_snapshot().unwrap().session_id();
    let mut cursor = 0;
    let mut expected = 0;
    loop {
        let page = state
            .query_snapshot()
            .unwrap()
            .query(&LogQuery {
                regex: Some("seq=".into()),
                cursor,
                limit: 1000,
                session_id: Some(session_id.clone()),
                ..LogQuery::default()
            })
            .unwrap();
        for record in page.records {
            assert_eq!(seq(&record.text), expected, "stored order/loss/duplicate");
            expected += 1;
        }
        if let Some(next) = page.next_cursor {
            cursor = next;
        } else {
            break;
        }
    }
    assert_eq!(expected, count);
    let tr = trace.lock().unwrap();
    let ds: Vec<_> = tr.iter().filter(|x| x.displayed > 0.0).collect();
    let capture95 = pct(tr.iter().map(|x| x.captured - x.generated).collect(), 95);
    let consume95 = pct(tr.iter().map(|x| x.consumed - x.generated).collect(), 95);
    let display95 = pct(ds.iter().map(|x| x.displayed - x.generated).collect(), 95);
    let last = &tr[count - 1];
    println!("case={name} lines={count} rate={rate} width={width} consume_ms={consume_done_ms:.2} throughput_lps={:.1} capture_p95_ms={capture95:.2} consume_p95_ms={consume95:.2} display_p95_ms={display95:.2} final_consume_ms={:.2} final_display_ms={:.2} backlog_max={max_backlog} input_p95_ms={:.2} input_max_ms={:.2} frame_p95_ms={:.2} sink_block_max_ms={:.2} filter_request_ms={request_ms:.2} index_complete_at_ms={index_done_ms:.2} recovery_at_ms={recovery_ms:.2} frames={frames} painted_records={} lost=0 duplicate=0",count as f64/(consume_done_ms/1000.0),last.consumed-last.generated,last.displayed-last.generated,pct(key_lags.clone(),95),maximum(key_lags.into_iter()),pct(draw_ms,95),*sink.max_wait.lock().unwrap(),ds.len());
    if let Ok(directory) = std::env::var("ARKLOG_PROBE_TRACE_DIR") {
        std::fs::create_dir_all(&directory).unwrap();
        let mut csv =
            std::fs::File::create(std::path::Path::new(&directory).join(format!("{name}.csv")))
                .unwrap();
        writeln!(
            csv,
            "seq,generated_ms,captured_ms,batched_ms,consumed_ms,displayed_ms"
        )
        .unwrap();
        for (i, t) in tr.iter().enumerate() {
            writeln!(
                csv,
                "{i},{:.3},{:.3},{:.3},{:.3},{:.3}",
                t.generated, t.captured, t.batched, t.consumed, t.displayed
            )
            .unwrap();
        }
    }
}
pub fn run() {
    let selected = std::env::args().nth(1);
    for case in [
        Case {
            name: "off",
            query: "",
            rate: 600,
            seconds: 1,
            history: 0,
            switch: false,
            width: 100,
            slow: false,
        },
        Case {
            name: "text",
            query: "HEARTBEAT",
            rate: 600,
            seconds: 1,
            history: 0,
            switch: false,
            width: 100,
            slow: false,
        },
        Case {
            name: "regex",
            query: r"HEARTBEAT seq=\d+",
            rate: 600,
            seconds: 1,
            history: 0,
            switch: false,
            width: 100,
            slow: false,
        },
        Case {
            name: "switch",
            query: "HEARTBEAT",
            rate: 600,
            seconds: 2,
            history: 1_000_000,
            switch: true,
            width: 100,
            slow: false,
        },
        Case {
            name: "high-off",
            query: "",
            rate: 20_000,
            seconds: 2,
            history: 0,
            switch: false,
            width: 100,
            slow: false,
        },
        Case {
            name: "high-regex",
            query: r"HEARTBEAT seq=\d+",
            rate: 20_000,
            seconds: 2,
            history: 0,
            switch: false,
            width: 100,
            slow: false,
        },
        Case {
            name: "high-switch",
            query: "HEARTBEAT",
            rate: 20_000,
            seconds: 2,
            history: 1_000_000,
            switch: true,
            width: 100,
            slow: false,
        },
        Case {
            name: "long-off",
            query: "",
            rate: 2000,
            seconds: 2,
            history: 0,
            switch: false,
            width: 65536,
            slow: false,
        },
        Case {
            name: "long-regex",
            query: ".*Z|a",
            rate: 2000,
            seconds: 2,
            history: 0,
            switch: false,
            width: 65536,
            slow: false,
        },
        Case {
            name: "overload-recovery",
            query: r"HEARTBEAT seq=\d+",
            rate: 40_000,
            seconds: 1,
            history: 0,
            switch: false,
            width: 100,
            slow: true,
        },
    ] {
        if selected.as_deref().is_none_or(|s| s == case.name) {
            live(case);
        }
    }
}
