use std::process::{Command, Stdio};

use arklog::updater::replace_current_executable;
use arklog::updater::replace_with_backup;
use arklog::updater::GithubBackend;
use arklog::updater::{update, Platform, Release, ReleaseAsset, UpdateBackend, UpdateOutcome};
use std::{
    io,
    path::{Path, PathBuf},
};

struct Backend {
    release: Release,
    downloaded: Vec<String>,
    replaced: bool,
    fail_download: bool,
    fail_replace: bool,
}

impl UpdateBackend for Backend {
    fn latest(&mut self) -> io::Result<Release> {
        Ok(self.release.clone())
    }

    fn download(&mut self, asset: &ReleaseAsset) -> io::Result<PathBuf> {
        self.downloaded.push(asset.name.clone());
        if self.fail_download {
            return Err(io::Error::other("download failed"));
        }
        Ok(PathBuf::from("staged-update"))
    }

    fn replace(&mut self, _: &Path) -> io::Result<()> {
        self.replaced = true;
        if self.fail_replace {
            return Err(io::Error::other("replace failed"));
        }
        Ok(())
    }
}

fn backend(version: &str) -> Backend {
    Backend {
        release: Release {
            version: version.into(),
            assets: vec![],
        },
        downloaded: vec![],
        replaced: false,
        fail_download: false,
        fail_replace: false,
    }
}

#[test]
fn latest_or_newer_installations_never_download_or_replace() {
    for current in ["0.2.15", "0.2.16", "0.2.15+local"] {
        let mut backend = backend("v0.2.15");
        let outcome = update(current, Platform::MacArm64, &mut backend).unwrap();
        assert!(matches!(outcome, UpdateOutcome::AlreadyLatest { .. }));
        assert!(backend.downloaded.is_empty());
        assert!(!backend.replaced);
    }
}

#[test]
fn newer_release_downloads_and_replaces_only_the_exact_platform_asset() {
    for (platform, expected) in [
        (Platform::WindowsX64, "ArkLog-windows-x86_64.exe"),
        (Platform::MacX64, "ArkLog-macos-x86_64"),
        (Platform::MacArm64, "ArkLog-macos-aarch64"),
    ] {
        let mut backend = backend("v0.2.16");
        backend.release.assets = [
            "ArkLog-macos-aarch64.zip",
            "ArkLog-windows-x86_64.exe",
            "ArkLog-macos-x86_64",
            "ArkLog-macos-aarch64",
        ]
        .into_iter()
        .map(|name| ReleaseAsset {
            name: name.into(),
            url: "https://example.invalid/asset".into(),
            size: 7,
        })
        .collect();
        assert_eq!(
            update("0.2.15", platform, &mut backend).unwrap(),
            UpdateOutcome::Updated {
                previous: "0.2.15".into(),
                version: "0.2.16".into()
            }
        );
        assert_eq!(backend.downloaded, [expected]);
        assert!(backend.replaced);
    }
}

#[test]
fn prereleases_are_rejected_before_downloading() {
    let mut backend = backend("v0.3.0-beta.1");
    backend.release.assets.push(ReleaseAsset {
        name: "ArkLog-macos-aarch64".into(),
        url: "https://example.invalid/asset".into(),
        size: 7,
    });
    assert!(update("0.2.15", Platform::MacArm64, &mut backend).is_err());
    assert!(backend.downloaded.is_empty());
    assert!(!backend.replaced);
}

#[test]
fn github_download_rejects_truncated_assets() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/asset", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        stream.read(&mut request).unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nnew")
            .unwrap();
    });
    let mut backend = GithubBackend::new().unwrap();
    let result = backend.download(&ReleaseAsset {
        name: "ArkLog-macos-aarch64".into(),
        url,
        size: 50,
    });
    assert!(result.is_err());
    server.join().unwrap();
}

#[test]
fn failed_replacement_restores_the_original_file_at_a_path_with_spaces() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("ArkLog installed");
    let staged = dir.path().join("new version");
    std::fs::write(&target, b"old executable").unwrap();
    std::fs::write(&staged, b"new executable").unwrap();
    let result = replace_with_backup(&target, &staged, |_| {
        std::fs::write(&target, b"partial replacement")?;
        Err(io::Error::other("simulated install failure"))
    });
    assert!(result.is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"old executable");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn unsupported_platform_is_rejected_even_when_already_latest() {
    let mut backend = backend("v0.2.15");
    assert!(update("0.2.15", Platform::Unsupported, &mut backend).is_err());
    assert!(backend.downloaded.is_empty());
    assert!(!backend.replaced);
}

#[test]
#[ignore = "isolated executable replacement subprocess fixture"]
fn replacement_fixture() {
    let staged = std::env::var_os("ARKLOG_UPDATE_TEST_STAGE").unwrap();
    let result = replace_current_executable(Path::new(&staged));
    if std::env::var_os("ARKLOG_UPDATE_TEST_FAILURE").is_some() {
        assert!(result.is_err());
    } else {
        result.unwrap();
    }
}

#[cfg(unix)]
#[test]
fn running_executable_can_be_replaced_and_keeps_execute_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let installed = dir.path().join("ArkLog installed");
    let staged = dir.path().join("new version");
    std::fs::copy(std::env::current_exe().unwrap(), &installed).unwrap();
    let mode = std::fs::metadata(&installed).unwrap().permissions().mode();
    std::fs::write(&staged, b"#!/bin/sh\nprintf updated").unwrap();
    let output = Command::new(&installed)
        .args(["--ignored", "--exact", "replacement_fixture"])
        .env("ARKLOG_UPDATE_TEST_STAGE", &staged)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    assert_eq!(
        std::fs::metadata(&installed).unwrap().permissions().mode(),
        mode
    );
    assert_eq!(
        Command::new(&installed).output().unwrap().stdout,
        b"updated"
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn invalid_tags_and_missing_assets_do_not_change_the_installation() {
    for version in ["not-a-version", "vv0.3.0", "v0.3.0"] {
        let mut backend = backend(version);
        assert!(update("0.2.15", Platform::MacArm64, &mut backend).is_err());
        assert!(backend.downloaded.is_empty());
        assert!(!backend.replaced);
    }
}

#[test]
fn download_and_replacement_errors_are_reported_without_false_success() {
    for fail_download in [true, false] {
        let mut backend = backend("v0.3.0");
        backend.release.assets.push(ReleaseAsset {
            name: "ArkLog-macos-aarch64".into(),
            url: "https://example.invalid/asset".into(),
            size: 7,
        });
        backend.fail_download = fail_download;
        backend.fail_replace = !fail_download;
        assert!(update("0.2.15", Platform::MacArm64, &mut backend).is_err());
        assert_eq!(backend.replaced, !fail_download);
    }
}

#[test]
fn failed_recovery_retains_and_reports_the_original_backup() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("ArkLog installed");
    std::fs::write(&target, b"original executable").unwrap();
    let error = replace_with_backup(&target, Path::new("unused"), |_| {
        std::fs::remove_file(&target)?;
        std::fs::create_dir(&target)?;
        Err(io::Error::other("simulated install failure"))
    })
    .unwrap_err();
    let backup = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".arklog-backup-")
        })
        .unwrap();
    assert_eq!(std::fs::read(&backup).unwrap(), b"original executable");
    assert!(error.to_string().contains(backup.to_str().unwrap()));
}

#[test]
fn backup_failure_never_calls_the_installer() {
    let dir = tempfile::tempdir().unwrap();
    let mut called = false;
    assert!(
        replace_with_backup(&dir.path().join("missing"), Path::new("unused"), |_| {
            called = true;
            Ok(())
        })
        .is_err()
    );
    assert!(!called);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn real_failed_self_replacement_preserves_the_running_program() {
    let dir = tempfile::tempdir().unwrap();
    let installed = dir.path().join("ArkLog installed.exe");
    let original = std::env::current_exe().unwrap();
    std::fs::copy(&original, &installed).unwrap();
    let output = Command::new(&installed)
        .args(["--ignored", "--exact", "replacement_fixture"])
        .env(
            "ARKLOG_UPDATE_TEST_STAGE",
            dir.path().join("missing replacement"),
        )
        .env("ARKLOG_UPDATE_TEST_FAILURE", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    assert_eq!(
        std::fs::read(&installed).unwrap(),
        std::fs::read(original).unwrap()
    );
}

fn http_response(status: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/latest", listener.local_addr().unwrap());
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let server = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "no HTTP request arrived"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(e) => panic!("{e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&stream);
        let mut request = String::new();
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            request.push_str(&line);
            if line == "\r\n" {
                break;
            }
        }
        stream.write_all(response.as_bytes()).unwrap();
        request
    });
    (endpoint, server)
}

#[test]
fn github_latest_version_only_requests_metadata() {
    let body = serde_json::json!({"tag_name":"v0.2.15","assets":[{
        "name":"ArkLog-macos-aarch64", "browser_download_url":"http://127.0.0.1:9/never-download", "size":7
    }]}).to_string();
    let (endpoint, server) = http_response("200 OK", &body);
    let mut backend = GithubBackend::with_endpoint(&endpoint).unwrap();
    assert!(matches!(
        update("0.2.15", Platform::MacArm64, &mut backend).unwrap(),
        UpdateOutcome::AlreadyLatest { .. }
    ));
    let request = server.join().unwrap();
    assert!(request.starts_with("GET /latest HTTP/1.1"));
    assert!(request.to_ascii_lowercase().contains("user-agent: arklog/"));
}

#[test]
fn github_http_and_draft_errors_do_not_produce_a_release() {
    for (status, body) in [
        ("403 Forbidden", "rate limited"),
        (
            "200 OK",
            r#"{"tag_name":"v0.3.0","assets":[],"draft":true}"#,
        ),
        (
            "200 OK",
            r#"{"tag_name":"v0.3.0","assets":[],"prerelease":true}"#,
        ),
    ] {
        let (endpoint, server) = http_response(status, body);
        assert!(GithubBackend::with_endpoint(&endpoint)
            .unwrap()
            .latest()
            .is_err());
        server.join().unwrap();
    }
}

#[test]
fn complete_download_is_staged_and_removed_when_backend_is_dropped() {
    let (url, server) = http_response("200 OK", "new executable");
    let mut backend = GithubBackend::new().unwrap();
    let path = backend
        .download(&ReleaseAsset {
            name: "asset".into(),
            url,
            size: 14,
        })
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"new executable");
    drop(backend);
    assert!(!path.exists());
    server.join().unwrap();
}

#[test]
fn update_help_needs_no_terminal_hdc_or_network() {
    let output = Command::new(env!("CARGO_BIN_EXE_arklog"))
        .args(["update", "--help"])
        .env("ARKLOG_MCP_PORT", "invalid")
        .env("ARKLOG_HDC_PATH", "does-not-exist")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    assert!(String::from_utf8_lossy(&output.stdout).contains("Usage: arklog update"));
}

#[test]
fn update_rejects_unknown_arguments_before_starting_the_tui() {
    let output = Command::new(env!("CARGO_BIN_EXE_arklog"))
        .args(["update", "unexpected"])
        .env("ARKLOG_MCP_PORT", "invalid")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Usage: arklog update"));
}

#[test]
fn bare_update_checks_for_updates_without_initializing_the_tui() {
    let mut command = Command::new(env!("CARGO_BIN_EXE_arklog"));
    command
        .arg("update")
        .env("ARKLOG_MCP_PORT", "invalid")
        .stdin(Stdio::null());
    // An unreachable proxy makes the production HTTP request fail without contacting GitHub.
    for key in [
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ] {
        command.env(key, "http://127.0.0.1:9");
    }
    command.env_remove("NO_PROXY").env_remove("no_proxy");
    let output = command.output().unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("checking for updates"),
        "{:?}",
        output
    );
    assert!(!String::from_utf8_lossy(&output.stderr).contains("InvalidDigit"));
}
