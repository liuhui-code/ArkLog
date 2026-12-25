#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use arklog::{CaptureGroup, ConnectionState};
use arklog_core::DeviceLogDevice;

fn online(id: &str) -> DeviceLogDevice {
    DeviceLogDevice {
        id: id.into(),
        label: id.into(),
        status: "online".into(),
        detail: String::new(),
    }
}

#[test]
fn one_start_captures_both_devices_and_stop_reaps_both() {
    let directory = tempfile::tempdir().unwrap();
    let hdc = directory.path().join("hdc");
    fs::write(
        &hdc,
        "#!/bin/sh\nif [ \"$1\" = list ]; then printf 'A USB Connected\\nB USB Connected\\n'; elif [ \"$3\" = hilog ]; then printf 'device-%s\\n' \"$2\"; exec sleep 30; fi\n",
    )
    .unwrap();
    fs::set_permissions(&hdc, fs::Permissions::from_mode(0o755)).unwrap();

    let mut group = CaptureGroup::new(hdc.to_str().unwrap(), vec![online("A"), online("B")]);
    group.start().unwrap();
    let mut received = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    while received.len() < 2 {
        group.tick().unwrap();
        group
            .drain(8, |batch| {
                received.push((batch.device_id, batch.lines));
                Ok(())
            })
            .unwrap();
        assert!(Instant::now() < deadline, "{received:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    received.sort();
    assert_eq!(
        received,
        [
            ("A".to_owned(), vec!["device-A".to_owned()]),
            ("B".to_owned(), vec!["device-B".to_owned()]),
        ]
    );
    group.shutdown(|_| Ok(())).unwrap();
    assert_eq!(group.active_count(), 0);
}

#[test]
fn changing_panel_and_clearing_do_not_restart_either_stream() {
    let directory = tempfile::tempdir().unwrap();
    let hdc = directory.path().join("hdc");
    fs::write(
        &hdc,
        "#!/bin/sh\nif [ \"$1\" = list ]; then printf 'A USB Connected\\nB USB Connected\\n'; elif [ \"$3\" = hilog ]; then printf 'device-%s\\n' \"$2\"; exec sleep 30; fi\n",
    )
    .unwrap();
    fs::set_permissions(&hdc, fs::Permissions::from_mode(0o755)).unwrap();
    let mut controller =
        arklog::ArkLogController::new(hdc.to_str().unwrap(), vec![online("A"), online("B")])
            .unwrap();
    controller.start_stream().unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while controller.state().raw_count() < 2 {
        controller.pump_log_batches().unwrap();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let first = controller.device_stream_id("A").unwrap().to_owned();
    let second = controller.device_stream_id("B").unwrap().to_owned();
    controller.cycle_panel().unwrap();
    assert_eq!(controller.panel_device_id(), Some("A"));
    controller
        .state_mut()
        .pump_query_index(100, Duration::from_secs(1))
        .unwrap();
    assert_eq!(
        controller.state_mut().visible_window(10).unwrap(),
        ["device-A"]
    );
    controller.clear().unwrap();
    controller.cycle_panel().unwrap();
    assert_eq!(controller.panel_device_id(), Some("B"));
    assert_eq!(controller.state().raw_count(), 0);
    assert_eq!(controller.state().visible_count(), 0);
    assert_eq!(controller.device_stream_id("A"), Some(first.as_str()));
    assert_eq!(controller.device_stream_id("B"), Some(second.as_str()));
}

#[test]
fn capture_keeps_healthy_devices_through_failed_discovery_and_hotplug() {
    let directory = tempfile::tempdir().unwrap();
    let hdc = directory.path().join("hdc");
    let devices = directory.path().join("devices");
    let fail = directory.path().join("discovery-fails");
    fs::write(
        &hdc,
        "#!/bin/sh\nif [ \"$1\" = list ]; then cat \"$(dirname \"$0\")/devices\"; if [ -e \"$(dirname \"$0\")/discovery-fails\" ]; then exit 1; fi; elif [ \"$3\" = hilog ]; then printf 'device-%s\\n' \"$2\"; exec sleep 30; fi\n",
    )
    .unwrap();
    fs::set_permissions(&hdc, fs::Permissions::from_mode(0o755)).unwrap();
    let mut group = CaptureGroup::new(hdc.to_str().unwrap(), vec![online("A"), online("B")]);
    group.start().unwrap();
    let a = group.stream_id("A").unwrap().to_owned();
    let b = group.stream_id("B").unwrap().to_owned();

    fs::write(&devices, "A USB Connected\n").unwrap();
    fs::write(&fail, "").unwrap();
    assert!(group.refresh_now().is_err());
    group.request_refresh().unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while group.connection() == &ConnectionState::Refreshing {
        group
            .tick()
            .expect("keep discovery failure in connection state");
        assert!(Instant::now() < deadline, "discovery did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(matches!(group.connection(), ConnectionState::Error(_)));
    assert_eq!(group.stream_id("B"), Some(b.as_str()));
    assert_eq!(group.active_count(), 2);

    fs::remove_file(&fail).unwrap();
    fs::write(&devices, "B USB Connected\nC USB Connected\n").unwrap();
    group.refresh_now().unwrap();
    assert_eq!(group.connection(), &ConnectionState::Ready);
    let deadline = Instant::now() + Duration::from_secs(3);
    while group.stream_id("A").is_some() || group.stream_id("C").is_none() {
        group.drain(8, |_| Ok(())).unwrap();
        group.tick().unwrap();
        assert!(
            Instant::now() < deadline,
            "A should stop and new device C should start"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    fs::write(
        &devices,
        "A USB Connected\nB USB Connected\nC USB Connected\n",
    )
    .unwrap();
    group.refresh_now().unwrap();
    assert_ne!(group.stream_id("A").unwrap(), a);
    assert_eq!(group.stream_id("B"), Some(b.as_str()));
    assert_eq!(group.active_count(), 3);
    group.shutdown(|_| Ok(())).unwrap();
}
