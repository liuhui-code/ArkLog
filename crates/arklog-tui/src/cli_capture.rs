use std::io::{self, BufWriter, Write};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use arklog::{ArkLogController, McpRuntime};
use arklog_core::{DeviceLogOutputBatch, HdcClient};
use serde::Serialize;

const OUTPUT_CAPACITY: usize = 8;
const PUMP_INTERVAL: Duration = Duration::from_millis(10);
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
static INTERRUPT: AtomicI32 = AtomicI32::new(0);
type OutputBatch = (DeviceLogOutputBatch, Vec<Option<i64>>);

pub(crate) fn run(executable: String, port: Option<u16>, jsonl: bool) -> io::Result<()> {
    install_interrupt_handler()?;
    let devices = HdcClient::new(&executable)
        .list_device_statuses()
        .map_err(io::Error::other)?;
    let mut collector = ArkLogController::new(executable, devices).map_err(io::Error::other)?;
    let runtime = port.map(McpRuntime::start).transpose()?;
    if let Err(error) = collector.start_stream() {
        eprintln!("{error}");
    }
    let mut output = Output::start(jsonl);
    let capture = capture_until_stopped(&mut collector, runtime.as_ref(), &mut output);
    let mut output_complete = true;
    let deadline = Instant::now() + OUTPUT_DRAIN_TIMEOUT;
    let cleanup = collector.stop_timestamped_output(|batch, timestamps| {
        output_complete &= output.offer_before((batch, timestamps), deadline);
    });
    let written = output.finish();
    drop(runtime);
    drop(collector);

    capture?;
    cleanup.map_err(io::Error::other)?;
    match written {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
        Err(error) => return Err(error),
        Ok(()) => {}
    }
    let interrupt = INTERRUPT.load(Ordering::Relaxed);
    if interrupt != 0 {
        if !output_complete {
            eprintln!("ArkLog stopped with pending output after the drain deadline");
        }
        std::process::exit(128 + interrupt);
    }
    Ok(())
}

fn capture_until_stopped(
    collector: &mut ArkLogController,
    runtime: Option<&McpRuntime>,
    output: &mut Output,
) -> io::Result<()> {
    while INTERRUPT.load(Ordering::Relaxed) == 0 && !output.finished() {
        if let Err(error) = collector.poll_capture() {
            eprintln!("{error}");
        }
        if let Some(runtime) = runtime {
            runtime.pump(collector);
        }
        for message in collector.take_capture_notices() {
            eprintln!("{message}");
        }
        for _ in 0..OUTPUT_CAPACITY {
            if !output.flush_pending() {
                break;
            }
            let count = collector
                .drain_timestamped_output(runtime.is_some(), |batch, timestamps| {
                    output.offer((batch, timestamps));
                })
                .map_err(io::Error::other)?;
            if count == 0 {
                break;
            }
        }
        thread::sleep(PUMP_INTERVAL);
    }
    Ok(())
}

struct Output {
    sender: SyncSender<OutputBatch>,
    pending: Option<OutputBatch>,
    writer: JoinHandle<io::Result<()>>,
}

impl Output {
    fn start(jsonl: bool) -> Self {
        let (sender, receiver) = mpsc::sync_channel(OUTPUT_CAPACITY);
        let writer = thread::spawn(move || write_output(receiver, jsonl));
        Self {
            sender,
            writer,
            pending: None,
        }
    }

    fn finished(&self) -> bool {
        self.writer.is_finished()
    }

    fn offer(&mut self, batch: OutputBatch) -> bool {
        if self.pending.is_some() && !self.flush_pending() {
            return false;
        }
        self.pending = Some(batch);
        self.flush_pending();
        true
    }

    fn offer_before(&mut self, batch: OutputBatch, deadline: Instant) -> bool {
        while self.pending.is_some() && !self.finished() && Instant::now() < deadline {
            if self.flush_pending() {
                break;
            }
            thread::sleep(PUMP_INTERVAL);
        }
        !self.finished() && self.offer(batch)
    }

    fn flush_pending(&mut self) -> bool {
        let Some(batch) = self.pending.take() else {
            return true;
        };
        match self.sender.try_send(batch) {
            Ok(()) => true,
            Err(TrySendError::Full(batch)) => {
                self.pending = Some(batch);
                false
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    fn finish(mut self) -> io::Result<()> {
        let deadline = Instant::now() + OUTPUT_DRAIN_TIMEOUT;
        while self.pending.is_some() && !self.writer.is_finished() && Instant::now() < deadline {
            self.flush_pending();
            thread::sleep(PUMP_INTERVAL);
        }
        drop(self.sender);
        while !self.writer.is_finished() && Instant::now() < deadline {
            thread::sleep(PUMP_INTERVAL);
        }
        if !self.writer.is_finished() {
            if INTERRUPT.load(Ordering::Relaxed) != 0 {
                eprintln!("ArkLog stdout did not drain before shutdown");
                return Ok(());
            }
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "ArkLog stdout failed to drain",
            ));
        }
        self.writer
            .join()
            .map_err(|_| io::Error::other("ArkLog output worker failed"))?
    }
}

#[derive(Serialize)]
struct OutputRecord<'a> {
    device_id: &'a str,
    seq: u64,
    timestamp_ms: Option<i64>,
    text: &'a str,
}

fn write_output(receiver: Receiver<OutputBatch>, jsonl: bool) -> io::Result<()> {
    let mut output = BufWriter::new(io::stdout().lock());
    let mut seq = 0;
    for (batch, timestamps) in receiver {
        for (text, timestamp_ms) in batch.lines.into_iter().zip(timestamps) {
            if jsonl {
                serde_json::to_writer(
                    &mut output,
                    &OutputRecord {
                        device_id: &batch.device_id,
                        seq,
                        timestamp_ms,
                        text: &text,
                    },
                )
                .map_err(|error| {
                    io::Error::new(error.io_error_kind().unwrap_or(io::ErrorKind::Other), error)
                })?;
                output.write_all(b"\n")?;
            } else {
                writeln!(output, "[{}] {text}", batch.device_id)?;
            }
            seq += 1;
        }
        output.flush()?;
    }
    Ok(())
}

#[cfg(unix)]
fn install_interrupt_handler() -> io::Result<()> {
    extern "C" fn interrupt(signal: libc::c_int) {
        INTERRUPT.store(signal, Ordering::Relaxed);
    }
    for signal in [libc::SIGINT, libc::SIGTERM] {
        // This handler only stores an integer and stays installed for the CLI process.
        if unsafe { libc::signal(signal, interrupt as *const () as libc::sighandler_t) }
            == libc::SIG_ERR
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(windows)]
fn install_interrupt_handler() -> io::Result<()> {
    type Handler = unsafe extern "system" fn(u32) -> i32;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<Handler>, add: i32) -> i32;
    }
    unsafe extern "system" fn interrupt(event: u32) -> i32 {
        if matches!(event, 0 | 1) {
            INTERRUPT.store(2, Ordering::Relaxed);
            1
        } else {
            0
        }
    }
    if unsafe { SetConsoleCtrlHandler(Some(interrupt), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
