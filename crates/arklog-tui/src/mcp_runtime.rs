use std::io::{self, BufReader};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::cli_query_page::{CliPage, DEFAULT_CLI_QUERY_PAGE_SIZE};
use crate::mcp::{read_message, tool_result, write_message, MAX_REQUEST_BYTES};
use crate::{ArkLogController, LogExistsQuery, LogQuery, LogRecord, LogSnapshot};

type SnapshotReply = SyncSender<io::Result<(LogSnapshot, Option<String>)>>;

struct SnapshotRequest {
    device_id: Option<String>,
    current_stream_only: bool,
    reply: SnapshotReply,
}

/// Local IPC for the stdio MCP adapter, with one query at a time.
pub struct McpRuntime {
    address: SocketAddr,
    requests: Receiver<SnapshotRequest>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl McpRuntime {
    pub fn start(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let address = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let (sender, requests) = mpsc::sync_channel::<SnapshotRequest>(1);
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let collector_generation = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let worker = thread::spawn(move || {
            while !worker_stop.load(Ordering::Relaxed) {
                let (mut stream, _) = match listener.accept() {
                    Ok(connection) => connection,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    Err(_) => break,
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let _ = serve_query_connection(&mut stream, &sender, collector_generation);
            }
        });
        Ok(Self {
            address,
            requests,
            stop,
            worker: Some(worker),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }

    /// Called from the UI loop: only flush/open files here, never scan history.
    pub fn pump(&self, controller: &mut ArkLogController) {
        if let Ok(request) = self.requests.try_recv() {
            let snapshot = controller
                .query_snapshot(request.device_id.as_deref(), request.current_stream_only);
            let _ = request.reply.try_send(snapshot);
        }
    }
}

fn serve_query_connection(
    stream: &mut std::net::TcpStream,
    sender: &SyncSender<SnapshotRequest>,
    collector_generation: u128,
) -> io::Result<()> {
    // Accepted sockets can inherit the listener's nonblocking mode.
    stream.set_nonblocking(false)?;
    let request = read_message(&mut BufReader::new(&mut *stream), MAX_REQUEST_BYTES)?
        .ok_or_else(|| io::Error::other("empty request"))?;
    let name = request["name"].as_str().unwrap_or("");
    let cli = matches!(name, "cli_query" | "cli_query_page");
    let result = run_query(
        stream,
        sender,
        name,
        request.get("arguments").cloned(),
        collector_generation,
    );
    match result {
        Ok(value) => write_message(stream, &value),
        Err(error) if cli => write_message(stream, &json!({"error":error.to_string()})),
        Err(error) => write_message(
            stream,
            &tool_result(json!({"error":error.to_string()}), true),
        ),
    }
}

fn run_query(
    stream: &mut std::net::TcpStream,
    sender: &SyncSender<SnapshotRequest>,
    name: &str,
    arguments: Option<Value>,
    collector_generation: u128,
) -> io::Result<Value> {
    let arguments = arguments.unwrap_or_else(|| json!({}));
    let mut arguments = arguments
        .as_object()
        .cloned()
        .ok_or_else(|| io::Error::other("Expected an arguments object"))?;
    let device_id = arguments
        .remove("device_id")
        .map(serde_json::from_value::<String>)
        .transpose()?;
    if device_id.as_ref().is_some_and(|id| id.trim().is_empty()) {
        return Err(io::Error::other("device_id must be an HDC device ID"));
    }
    let cli = matches!(name, "cli_query" | "cli_query_page");
    if cli && device_id.is_none() {
        return Err(io::Error::other("device_id is required"));
    }
    let page = if name == "cli_query_page" {
        let limit = arguments
            .remove("limit")
            .map(serde_json::from_value::<usize>)
            .transpose()?
            .unwrap_or(DEFAULT_CLI_QUERY_PAGE_SIZE);
        let cursor = arguments
            .remove("cursor")
            .map(serde_json::from_value::<Option<String>>)
            .transpose()?
            .flatten();
        Some((limit, cursor))
    } else {
        None
    };
    let query = match name {
        "arklog_session" if arguments.is_empty() => None,
        "arklog_has_logs" => None,
        "arklog_query_logs" | "cli_query" | "cli_query_page" => {
            Some(serde_json::from_value::<LogQuery>(Value::Object(
                arguments.clone(),
            ))?)
        }
        _ => return Err(io::Error::other("unknown tool or invalid arguments")),
    };
    let exists_query = if name == "arklog_has_logs" {
        Some(serde_json::from_value::<LogExistsQuery>(Value::Object(
            arguments,
        ))?)
    } else {
        None
    };
    let (reply, receiver) = mpsc::sync_channel(1);
    sender
        .try_send(SnapshotRequest {
            device_id,
            current_stream_only: !cli,
            reply,
        })
        .map_err(io::Error::other)?;
    let (snapshot, device_id) = receiver
        .recv_timeout(Duration::from_secs(2))
        .map_err(io::Error::other)??;

    if let Some(query) = exists_query {
        return Ok(tool_result(
            json!({"exists":snapshot.has_logs(&query)?}),
            false,
        ));
    }
    let value = match query {
        Some(query) if cli => {
            let device_id = device_id
                .as_deref()
                .ok_or_else(|| io::Error::other("device_id is required"))?;
            let mut emit = |timestamp_ms: Option<i64>, record: LogRecord| {
                write_message(
                    stream,
                    &json!({"record":{
                        "device_id":device_id, "index":record.index,
                        "timestamp_ms":timestamp_ms, "text":record.text
                    }}),
                )
            };
            if let Some((limit, cursor)) = page {
                let options = CliPage {
                    device_id,
                    collector_generation,
                    limit,
                    cursor: cursor.as_deref(),
                };
                let next = snapshot.query_cli_page(&query, options, |timestamp, record| {
                    emit(Some(timestamp), record)
                })?;
                return Ok(json!({"done":true, "next_cursor":next}));
            }
            snapshot.query_in_capture_order(&query, |record| {
                emit(crate::agent_query::log_time(&record.text), record)
            })?;
            return Ok(json!({"done":true}));
        }
        Some(query) => {
            let mut value = serde_json::to_value(snapshot.query(&query)?)?;
            value["device_id"] = json!(device_id);
            value
        }
        None => json!({"session_id":snapshot.session_id(),
            "raw_count":snapshot.raw_count(),"device_id":device_id}),
    };
    Ok(tool_result(value, false))
}

impl Drop for McpRuntime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
