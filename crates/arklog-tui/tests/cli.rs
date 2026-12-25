use std::process::Command;

#[cfg(unix)]
struct Collector(std::process::Child);

#[cfg(unix)]
impl Drop for Collector {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            unsafe { libc::kill(self.0.id() as libc::pid_t, libc::SIGINT) };
            let _ = self.0.wait();
        }
    }
}

#[cfg(unix)]
#[test]
fn cli_keeps_native_hilog_times_in_the_query_index_across_new_year() {
    use serde_json::Value;
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::Duration;

    let directory = tempfile::tempdir().unwrap();
    let hdc = directory.path().join("hdc");
    fs::write(
        &hdc,
        r#"#!/bin/sh
if [ "$*" = 'list targets -v' ]; then
    printf 'A USB Connected\n'
elif [ "$*" = '-t A hilog -v epoch' ]; then
    printf '%s\n' \
        '1798732799.998 2058 2231 I ArkProbe/Clock epoch' \
        '12-31 23:59:59.999 2058 2231 I ArkProbe/Clock start' \
        '01-01 00:00:00.000 2058 2231 I ArkProbe/Clock end' \
        '12-31 23:59:59.999 2058 2231 I ArkProbe/Clock delayed tie' \
        '01-01 00:00:00.001 2058 2231 I ArkProbe/Clock after' \
        '13-01 00:00:00.001 2058 2231 I ArkProbe/Clock invalid'
    exec sleep 30
fi
"#,
    )
    .unwrap();
    fs::set_permissions(&hdc, fs::Permissions::from_mode(0o755)).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    drop(listener);

    let binary = env!("CARGO_BIN_EXE_arklog");
    let mut collector = Collector(
        Command::new(binary)
            .args(["logs", "--format", "jsonl"])
            .env("ARKLOG_HDC_PATH", &hdc)
            .env("ARKLOG_MCP_PORT", &port)
            .env("ARKLOG_LOG_UTC_OFFSET", "+08:00")
            .env("TZ", "UTC")
            .env("TMPDIR", directory.path())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = collector.0.stdout.take().unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let emitted: Vec<Value> = (0..6)
        .map(|_| {
            serde_json::from_str(
                &receive
                    .recv_timeout(Duration::from_secs(8))
                    .unwrap()
                    .unwrap(),
            )
            .unwrap()
        })
        .collect();

    let query = |start: &str, end: &str, options: &[&str]| {
        let result = Command::new(binary)
            .args(["query", "--device", "A", "--start", start, "--end", end])
            .args(options)
            .env("ARKLOG_MCP_PORT", &port)
            .env("ARKLOG_LOG_UTC_OFFSET", "-07:00")
            .env("TZ", "America/Los_Angeles")
            .output()
            .unwrap();
        let metadata = String::from_utf8(result.stderr).unwrap();
        assert!(result.status.success(), "{metadata}");
        let rows: Vec<Value> = std::str::from_utf8(&result.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        (rows, metadata)
    };
    let start = "2026-12-31T23:59:59.999+08:00";
    let end = "2027-01-01T00:00:00.000+08:00";
    let (matched, _) = query(start, end, &[]);
    let indices = |rows: &[Value]| {
        rows.iter()
            .map(|row| row["index"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        indices(&matched),
        [2, 1, 3],
        "native HiLog rows must be indexed"
    );
    for row in &matched {
        let live = &emitted[row["index"].as_u64().unwrap() as usize];
        assert_eq!(live["timestamp_ms"], row["timestamp_ms"]);
        assert_eq!(live["text"], row["text"]);
    }
    assert!(emitted[5]["timestamp_ms"].is_null());
    assert_eq!(
        query("2026-12-31 23:59:59.999", "2027-01-01 00:00:00.000", &[]).0,
        matched
    );
    assert!(query("1798732800002", "1798732800003", &[]).0.is_empty());
    assert_eq!(
        indices(&query("1798732799998", "1798732799998", &[]).0),
        [0]
    );
    assert_eq!(indices(&query(end, end, &[]).0), [2]);

    let (first, cursor) = query(start, end, &["--limit", "1"]);
    assert_eq!(indices(&first), [2]);
    let cursor = cursor.trim().strip_prefix("next_cursor=").unwrap();
    let (remaining, metadata) = query(
        "1798732799999",
        "1798732800000",
        &["--limit", "2", "--cursor", cursor],
    );
    assert_eq!(indices(&remaining), [1, 3]);
    assert!(metadata.is_empty());
    drop(collector);
    reader.join().unwrap();
}

#[test]
fn cli_help_is_available_without_hdc_or_a_terminal() {
    for (args, expected) in [
        (vec!["--help"], "query"),
        (vec!["devices", "--help"], "--json"),
        (vec!["logs", "-h"], "--format"),
        (vec!["query", "--help"], "--cursor"),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_arklog"))
            .args(args)
            .env("ARKLOG_HDC_PATH", "arklog-test-missing-hdc")
            .env("ARKLOG_MCP_PORT", "not-a-port")
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        assert!(String::from_utf8_lossy(&result.stdout).contains(expected));
    }
    let result = Command::new(env!("CARGO_BIN_EXE_arklog"))
        .args(["query", "--device", "A"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("query --help"));
    let invalid_limit = Command::new(env!("CARGO_BIN_EXE_arklog"))
        .args([
            "query", "--device", "A", "--start", "1", "--end", "2", "--limit", "0",
        ])
        .output()
        .unwrap();
    assert_eq!(invalid_limit.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&invalid_limit.stderr).contains("--limit"));
}

#[cfg(unix)]
#[test]
fn cli_logs_collects_all_devices_and_queries_each_device() {
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::Duration;

    let directory = tempfile::tempdir().unwrap();
    let hdc = directory.path().join("hdc");
    fs::write(
        &hdc,
        "#!/bin/sh\nif [ \"$1\" = list ]; then printf 'A USB Connected\\nB USB Connected\\n'; elif [ \"$3\" = hilog ]; then printf '1.000 from-%s\\n' \"$2\"; exec sleep 30; fi\n",
    )
    .unwrap();
    fs::set_permissions(&hdc, fs::Permissions::from_mode(0o755)).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    drop(listener);

    let mut collector = Collector(
        Command::new(env!("CARGO_BIN_EXE_arklog"))
            .args(["logs", "--format", "jsonl"])
            .env("ARKLOG_HDC_PATH", &hdc)
            .env("ARKLOG_MCP_PORT", &port)
            .env("TMPDIR", directory.path())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = collector.0.stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let mut ids = Vec::new();
    for _ in 0..2 {
        let line = receive
            .recv_timeout(Duration::from_secs(8))
            .unwrap()
            .unwrap();
        let record: serde_json::Value = serde_json::from_str(&line).unwrap();
        ids.push(record["device_id"].as_str().unwrap().to_owned());
    }
    ids.sort();
    assert_eq!(ids, ["A", "B"]);
    for id in ids {
        let result = Command::new(env!("CARGO_BIN_EXE_arklog"))
            .args(["query", "--device", &id, "--start", "1000", "--end", "1000"])
            .env("ARKLOG_MCP_PORT", &port)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let record: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(record["device_id"], id);
        assert_eq!(record["text"], format!("1.000 from-{id}"));
    }
    let mcp_port = port.parse().unwrap();
    for (id, other) in [("A", "B"), ("B", "A")] {
        let session = call_mcp(
            mcp_port,
            "arklog_session",
            serde_json::json!({"device_id":id}),
        );
        assert_eq!(session["structuredContent"]["device_id"], id);
        assert_eq!(session["structuredContent"]["raw_count"], 1);
        let query = call_mcp(
            mcp_port,
            "arklog_query_logs",
            serde_json::json!({
                "device_id":id,"start":1000,"end":1000
            }),
        );
        assert_eq!(
            query["structuredContent"]["records"],
            serde_json::json!([
                {"index":0,"text":format!("1.000 from-{id}")}
            ])
        );
        let exists = call_mcp(
            mcp_port,
            "arklog_has_logs",
            serde_json::json!({
                "device_id":id,"regex":format!("from-{other}")
            }),
        );
        assert_eq!(
            exists["structuredContent"],
            serde_json::json!({"exists":false})
        );
    }
    let ambiguous = call_mcp(mcp_port, "arklog_session", serde_json::json!({}));
    assert_eq!(ambiguous["isError"], true);
    assert!(ambiguous.to_string().contains("Specify device_id"));

    unsafe { libc::kill(collector.0.id() as libc::pid_t, libc::SIGINT) };
    assert_eq!(collector.0.wait().unwrap().code(), Some(130));
    reader.join().unwrap();
    assert!(
        !fs::read_dir(directory.path()).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("arklog-")
        }),
        "collector leaked a query session on interrupt"
    );
}

#[cfg(unix)]
#[test]
fn cli_query_pages_by_timestamp_across_ties_and_live_appends() {
    use serde_json::{json, Value};
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::Duration;

    let directory = tempfile::tempdir().unwrap();
    let hdc = directory.path().join("hdc");
    fs::write(&hdc, r#"#!/bin/sh
if [ "$1" = list ]; then
    printf 'A USB Connected\nB USB Connected\n'
elif [ "$3" = hilog ] && [ "$2" = A ]; then
    printf '%s\n' '1.000 oldest' '4.000 first tie' '3.000 middle' '4.000 second tie' 'undated' '5.000 outside'
    while [ ! -e "${0%/*}/continue" ]; do sleep 0.05; done
    printf '%s\n' '4.000 late tie' '2.000 late older'
    i=0
    while [ "$i" -lt 104 ]; do
        printf '6.000 recent-%s\n' "$i"
        i=$((i + 1))
    done
    exec sleep 30
elif [ "$3" = hilog ]; then
    printf '4.000 other device\n'
    exec sleep 30
fi
"#).unwrap();
    fs::set_permissions(&hdc, fs::Permissions::from_mode(0o755)).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    drop(listener);

    let mut collector = Collector(
        Command::new(env!("CARGO_BIN_EXE_arklog"))
            .args(["logs", "--format", "jsonl"])
            .env("ARKLOG_HDC_PATH", &hdc)
            .env("ARKLOG_MCP_PORT", &port)
            .env("TMPDIR", directory.path())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = collector.0.stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    for _ in 0..7 {
        receive
            .recv_timeout(Duration::from_secs(8))
            .unwrap()
            .unwrap();
    }

    let query = |device: &str, end: &str, options: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_arklog"))
            .args(["query", "--device", device, "--start", "1000", "--end", end])
            .args(options)
            .env("ARKLOG_MCP_PORT", &port)
            .output()
            .unwrap()
    };
    let records = |output: &std::process::Output| {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::str::from_utf8(&output.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>()
    };
    let indices = |rows: Vec<Value>| {
        rows.into_iter()
            .map(|row| row["index"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };

    assert_eq!(indices(records(&query("A", "4000", &[]))), [1, 3, 2, 0]);
    let first = query("A", "4000", &["--limit", "2"]);
    assert_eq!(
        records(&first),
        [
            json!({"device_id":"A","index":1,"timestamp_ms":4000,"text":"4.000 first tie"}),
            json!({"device_id":"A","index":3,"timestamp_ms":4000,"text":"4.000 second tie"}),
        ]
    );
    let metadata = std::str::from_utf8(&first.stderr).unwrap();
    let cursor = metadata
        .trim()
        .strip_prefix("next_cursor=")
        .expect("page cursor");
    let tied = query("A", "4000", &["--limit", "1"]);
    let tied_metadata = std::str::from_utf8(&tied.stderr).unwrap();
    let tie_cursor = tied_metadata
        .trim()
        .strip_prefix("next_cursor=")
        .expect("tie cursor");
    assert_eq!(
        indices(records(&query(
            "A",
            "4000",
            &["--limit", "2", "--cursor", tie_cursor]
        ))),
        [3, 2]
    );

    fs::write(directory.path().join("continue"), "").unwrap();
    for _ in 0..106 {
        receive
            .recv_timeout(Duration::from_secs(8))
            .unwrap()
            .unwrap();
    }
    let second = query("A", "4000", &["--limit", "2", "--cursor", cursor]);
    assert_eq!(indices(records(&second)), [2, 0]);
    assert!(
        second.stderr.is_empty(),
        "an exact final page has no cursor"
    );
    assert_eq!(
        indices(records(&query("A", "4000", &[]))),
        [1, 3, 6, 2, 7, 0]
    );
    let default = query("A", "6000", &[]);
    assert_eq!(indices(records(&default)), (8..108).collect::<Vec<_>>());
    let default_metadata = std::str::from_utf8(&default.stderr).unwrap();
    let default_cursor = default_metadata
        .trim()
        .strip_prefix("next_cursor=")
        .expect("default page cursor");
    assert_eq!(
        indices(records(&query("A", "6000", &["--cursor", default_cursor]))),
        [108, 109, 110, 111, 5, 1, 3, 6, 2, 7, 0]
    );

    for bad in [
        query("B", "4000", &["--cursor", cursor]),
        query("A", "5000", &["--cursor", cursor]),
        query("A", "4000", &["--cursor", "not-a-cursor"]),
    ] {
        assert!(!bad.status.success());
        assert!(bad.stdout.is_empty());
        assert!(String::from_utf8_lossy(&bad.stderr).contains("cursor"));
    }

    drop(collector);
    reader.join().unwrap();
}

#[cfg(unix)]
fn call_mcp(port: u16, name: &str, arguments: serde_json::Value) -> serde_json::Value {
    use serde_json::{json, Value};
    let initialize = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}
    }});
    let query = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":name,"arguments":arguments}});
    let mut response = Vec::new();
    arklog::serve_mcp(
        std::io::Cursor::new(format!("{initialize}\n{query}\n")),
        &mut response,
        port,
    )
    .unwrap();
    let response: Value =
        serde_json::from_slice(response.split(|byte| *byte == b'\n').nth(1).unwrap()).unwrap();
    response["result"].clone()
}

#[cfg(unix)]
#[test]
fn logs_outputs_device_rows_and_cleans_up_when_stdout_is_closed() {
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let directory = tempfile::tempdir().unwrap();
    let hdc = directory.path().join("hdc");
    fs::write(&hdc, "#!/bin/sh\nif [ \"$1\" = list ]; then printf 'A USB Connected\\nB USB Connected\\n'; elif [ \"$3\" = hilog ]; then while :; do printf '1.000 from-%s\\n' \"$2\"; sleep 0.06; done; fi\n").unwrap();
    fs::set_permissions(&hdc, fs::Permissions::from_mode(0o755)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_arklog"))
        .args(["logs", "--format", "jsonl"])
        .env("ARKLOG_HDC_PATH", &hdc)
        .env_remove("ARKLOG_MCP_PORT")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    drop(reader);
    let deadline = Instant::now() + Duration::from_secs(5);
    let exit = loop {
        if let Some(exit) = child.try_wait().unwrap() {
            break exit;
        }
        if Instant::now() > deadline {
            unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGINT) };
            let _ = child.wait();
            panic!("collector failed to stop after pipe close");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(exit.success());
    let record: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert!(matches!(record["device_id"].as_str(), Some("A" | "B")));
}
