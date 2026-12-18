use std::process::Command;

#[test]
fn cli_help_is_available_without_hdc_or_a_terminal() {
    for (args, expected) in [
        (vec!["--help"], "query"),
        (vec!["devices", "--help"], "--json"),
        (vec!["logs", "-h"], "--format"),
        (vec!["query", "--help"], "--device"),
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
}

#[cfg(unix)]
#[test]
fn cli_logs_collects_all_devices_and_queries_each_device() {
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Child, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    struct Collector(Child);
    impl Drop for Collector {
        fn drop(&mut self) {
            // Close gracefully even if an assertion fails.
            if matches!(self.0.try_wait(), Ok(None)) {
                unsafe { libc::kill(self.0.id() as libc::pid_t, libc::SIGINT) };
                let _ = self.0.wait();
            }
        }
    }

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
