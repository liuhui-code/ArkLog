use arklog::{LogExistsQuery, LogQuery, SessionLogStore};

#[test]
fn device_snapshots_isolate_records_and_capture_reconnect_boundaries() {
    let mut store = SessionLogStore::new().unwrap();
    store.append_device_lines("A", ["6.001 old A"]).unwrap();
    store.append_device_lines("B", ["4.000 only B"]).unwrap();
    store.append_device_lines("A", ["5.999 new A"]).unwrap();
    assert_eq!(store.device_ids(), ["A", "B"]);
    assert_eq!(store.device_raw_count("A"), 2);
    assert!(store.has_device("B"));

    let query = LogQuery {
        start: 0,
        end: 7_000,
    };
    let a = store.query_device_snapshot("A").unwrap();
    let b = store.query_device_snapshot("B").unwrap();
    let current = store
        .query_device_snapshot_from("A", 1, "reconnected".to_owned())
        .unwrap();
    assert_eq!(a.raw_count(), 2);
    assert_eq!(b.raw_count(), 1);
    assert_eq!(current.session_id(), "reconnected");
    assert_eq!(current.raw_count(), 1);

    store.clear().unwrap();
    assert_eq!(store.query_device_snapshot("A").unwrap().raw_count(), 0);
    assert!(!b
        .has_logs(&LogExistsQuery {
            regex: "old A".into(),
            after: None
        })
        .unwrap());
    let mut streamed = Vec::new();
    a.query_in_capture_order(&query, |record| {
        streamed.push(record.text);
        Ok(())
    })
    .unwrap();
    assert_eq!(streamed, ["6.001 old A", "5.999 new A"]);
    let scoped = current.query(&query).unwrap();
    assert_eq!(scoped.records[0].index, 0);
    assert_eq!(scoped.records[0].text, "5.999 new A");
}

#[test]
fn queries_inclusive_rfc3339_bounds_with_offsets_and_millisecond_precision() {
    let mut store = SessionLogStore::new().unwrap();
    store
        .append_lines([
            "1793527200.999 before",
            "1793527201.000 first",
            "1793527201.001 middle",
            "1793527201.002 last",
            "1793527201.003 after",
            "unparsed",
        ])
        .unwrap();
    let query: LogQuery = serde_json::from_value(serde_json::json!({
        "start": "2026-11-01T18:00:01+08:00",
        "end": "2026-11-01T10:00:01.002Z"
    }))
    .unwrap();
    let result = store.query_snapshot().unwrap().query(&query).unwrap();
    assert_eq!(
        result.records.iter().map(|r| r.index).collect::<Vec<_>>(),
        [3, 2, 1]
    );
}

#[test]
fn queries_local_calendar_formats_and_date_only_at_midnight() {
    use chrono::{Local, TimeZone};

    let time = Local
        .with_ymd_and_hms(2026, 11, 3, 10, 20, 30)
        .single()
        .unwrap();
    let millis = time.timestamp_millis();
    let midnight = Local
        .with_ymd_and_hms(2026, 11, 3, 0, 0, 0)
        .single()
        .unwrap()
        .timestamp_millis();
    let mut store = SessionLogStore::new().unwrap();
    store
        .append_lines([
            format!("{}.{:03} midnight", midnight / 1000, midnight % 1000),
            format!("{}.000 exact", millis / 1000),
            format!("{}.123 fractional", millis / 1000),
            format!("{}.124 after", millis / 1000),
            "unparsed".into(),
        ])
        .unwrap();
    for (start, end, expected) in [
        ("2026-11-03 10:20:30", "2026-11-03 10:20:30.123", vec![2, 1]),
        ("2026/11/03 10:20:30", "2026/11/03 10:20:30.123", vec![2, 1]),
        ("2026-11-03T10:20:30", "2026-11-03T10:20:30.123", vec![2, 1]),
        ("2026-11-03 10:20", "2026/11/03 10:21", vec![3, 2, 1]),
        ("2026-11-03", "2026/11/03", vec![0]),
    ] {
        let query: LogQuery = serde_json::from_value(serde_json::json!({
            "start": start, "end": end
        }))
        .unwrap();
        let result = store.query_snapshot().unwrap().query(&query).unwrap();
        assert_eq!(
            result.records.iter().map(|r| r.index).collect::<Vec<_>>(),
            expected,
            "{start} .. {end}"
        );
    }
}

#[test]
fn accepts_mixed_bounds_with_exact_epoch_comparisons() {
    use serde_json::json;
    let mut store = SessionLogStore::new().unwrap();
    store
        .append_lines(["-0.001 before", "0.000 epoch", "0.001 after", "unparsed"])
        .unwrap();
    for (arguments, expected) in [
        (
            json!({"start":"-1", "end":"1970-01-01T00:00:00Z"}),
            vec![1, 0],
        ),
        (
            json!({"start":-1, "end":"1970-01-01T00:00:00Z"}),
            vec![1, 0],
        ),
        (
            json!({"start":"1970-01-01T00:00:00.001Z", "end":1}),
            vec![2],
        ),
        (json!({"start":-1, "end":" 1 "}), vec![2, 1, 0]),
    ] {
        let query: LogQuery = serde_json::from_value(arguments.clone()).unwrap();
        let result = store.query_snapshot().unwrap().query(&query).unwrap();
        assert_eq!(
            result.records.iter().map(|r| r.index).collect::<Vec<_>>(),
            expected,
            "{arguments}"
        );
    }
}

#[test]
fn rejects_invalid_time_values_and_inverted_mixed_format_ranges() {
    use serde_json::json;
    for value in [
        json!(null),
        json!(1.5),
        json!(true),
        json!([]),
        json!({}),
        json!(""),
        json!("11-01 10:00:00.000"),
        json!("2026-02-30 10:00:00"),
        json!("2026-11-03 25:00:00"),
        json!("2026-11-03T10:00:00+25:00"),
        json!("9223372036854775808"),
        json!("2026-11-03 10:00:00 garbage"),
    ] {
        for bound in ["start", "end"] {
            let mut arguments = json!({"start":0,"end":0});
            arguments[bound] = value.clone();
            assert!(
                serde_json::from_value::<LogQuery>(arguments.clone()).is_err(),
                "{arguments}"
            );
        }
    }
    let mut store = SessionLogStore::new().unwrap();
    let query: LogQuery = serde_json::from_value(json!({
        "start":"1970-01-01T00:00:00.001Z", "end":0
    }))
    .unwrap();
    let error = store.query_snapshot().unwrap().query(&query).unwrap_err();
    assert!(error.to_string().contains("start must be <= end"));
}

#[test]
#[cfg(unix)]
fn local_dst_gaps_and_overlaps_require_an_explicit_offset() {
    // Isolate TZ so other tests and Chrono's local timezone cache are unaffected.
    const CHILD: &str = "ARKLOG_TEST_DST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "local_dst_gaps_and_overlaps_require_an_explicit_offset",
            ])
            .env(CHILD, "1")
            .env("TZ", "America/New_York")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    for time in ["2026-03-08 02:30:00", "2026-11-01 01:30:00"] {
        let error =
            serde_json::from_value::<LogQuery>(serde_json::json!({"start":time,"end":i64::MAX}))
                .unwrap_err();
        assert!(error.to_string().contains("explicit UTC offset"), "{error}");
    }
    for time in ["2026-03-08T02:30:00-05:00", "2026-11-01T01:30:00-04:00"] {
        assert!(serde_json::from_value::<LogQuery>(
            serde_json::json!({"start":time,"end":i64::MAX})
        )
        .is_ok());
    }
}

#[test]
fn queries_all_raw_logs_in_range_without_changing_ui_filter() {
    let mut store = SessionLogStore::new().unwrap();
    store
        .append_lines([
            "1793527200.000 1 2 I App before",
            "1793527201.000 1 2 E App ERROR first",
            "1793527201.500 1 2 I App unrelated",
            "1793527202.000 1 2 E App error last",
            "1793527202.001 1 2 E App error after",
            "unparsed error",
        ])
        .unwrap();
    store.set_filter("unrelated").unwrap();
    let snapshot = store.query_snapshot().unwrap();
    let query = LogQuery {
        start: 1_793_527_201_000,
        end: 1_793_527_202_000,
    };
    let result = snapshot.query(&query).unwrap();
    assert_eq!(
        result.records.iter().map(|r| r.index).collect::<Vec<_>>(),
        [3, 2, 1]
    );
    assert_eq!(
        result.records[0].text,
        "1793527202.000 1 2 E App error last"
    );
    assert_eq!(result.raw_count, 6);
    assert_eq!(store.visible_count(), 1);
}

#[test]
fn queries_a_fixed_snapshot_even_after_append_and_clear() {
    let mut store = SessionLogStore::new().unwrap();
    store.append_lines(["0.001 first", "0.002 second"]).unwrap();
    let frozen = store.query_snapshot().unwrap();
    let session_id = frozen.session_id();
    let query = LogQuery { start: 1, end: 3 };

    store.append_lines(["0.003 appended"]).unwrap();
    let current = store.query_snapshot().unwrap().query(&query).unwrap();
    assert_eq!(current.records.len(), 3);
    assert_eq!(current.session_id, session_id);

    store.clear().unwrap();
    let cleared = store.query_snapshot().unwrap().query(&query).unwrap();
    assert_ne!(cleared.session_id, session_id);
    assert!(cleared.records.is_empty());

    let original = frozen.query(&query).unwrap();
    assert_eq!(original.session_id, session_id);
    assert_eq!(original.raw_count, 2);
    assert_eq!(
        original.records.iter().map(|r| r.index).collect::<Vec<_>>(),
        [1, 0]
    );
}

#[test]
fn range_queries_require_both_bounds_and_reject_extra_parameters() {
    use serde_json::json;

    for arguments in [
        json!({}),
        json!({"start":0}),
        json!({"end":0}),
        json!({"start":0,"end":0,"regex":"error"}),
        json!({"start":0,"end":0,"limit":10}),
    ] {
        assert!(
            serde_json::from_value::<LogQuery>(arguments.clone()).is_err(),
            "{arguments}"
        );
    }
}

#[test]
fn boolean_query_needs_no_time_and_checks_the_entire_snapshot() {
    use arklog::LogExistsQuery;
    let mut store = SessionLogStore::new().unwrap();
    store
        .append_lines((0..100_001).map(|_| "ordinary log"))
        .unwrap();
    store.append_lines(["ERROR needle"]).unwrap();
    store.set_filter("hide-all").unwrap();
    assert!(store
        .query_snapshot()
        .unwrap()
        .has_logs(&LogExistsQuery {
            after: None,
            regex: "error needle$".into(),
        })
        .unwrap());
    assert!(!store
        .query_snapshot()
        .unwrap()
        .has_logs(&LogExistsQuery {
            after: None,
            regex: "absent".into(),
        })
        .unwrap());
    assert_eq!(store.visible_count(), 0);
}

#[test]
fn boolean_query_is_strictly_after_unix_milliseconds_and_does_not_return_log_text() {
    use arklog::LogExistsQuery;
    let mut store = SessionLogStore::new().unwrap();
    store
        .append_lines([
            "1793527200.999 1 2 E App target before",
            "1793527201.000 1 2 E App target at boundary",
            "1793527201.001 1 2 E App unrelated",
            "1793527201.002 1 2 E App TARGET after",
            "unparsed target",
        ])
        .unwrap();
    assert!(store
        .query_snapshot()
        .unwrap()
        .has_logs(&LogExistsQuery {
            after: Some(1_793_527_201_000),
            regex: "target".into(),
        })
        .unwrap());
    assert!(!store
        .query_snapshot()
        .unwrap()
        .has_logs(&LogExistsQuery {
            after: Some(1_793_527_201_002),
            regex: "target".into(),
        })
        .unwrap());
    assert!(store
        .query_snapshot()
        .unwrap()
        .has_logs(&LogExistsQuery {
            after: None,
            regex: "unparsed target".into(),
        })
        .unwrap());
    assert!(store
        .query_snapshot()
        .unwrap()
        .has_logs(&LogExistsQuery {
            after: None,
            regex: "(".into(),
        })
        .is_err());
}

#[test]
fn unix_millisecond_comparisons_include_both_range_boundaries() {
    let mut store = SessionLogStore::new().unwrap();
    store
        .append_lines([
            "-0.001 1 2 I App before epoch",
            "0.000 1 2 I App epoch",
            "0.001 1 2 I App after",
            "unparsed",
        ])
        .unwrap();
    let result = store
        .query_snapshot()
        .unwrap()
        .query(&LogQuery { start: -1, end: 0 })
        .unwrap();
    assert_eq!(
        result.records.iter().map(|r| r.index).collect::<Vec<_>>(),
        [1, 0]
    );
    let result = store
        .query_snapshot()
        .unwrap()
        .query(&LogQuery { start: 1, end: 1 })
        .unwrap();
    assert_eq!(
        result.records.iter().map(|r| r.index).collect::<Vec<_>>(),
        [2]
    );
}

#[test]
fn boolean_query_can_match_a_large_record() {
    use arklog::LogExistsQuery;
    let mut store = SessionLogStore::new().unwrap();
    store
        .append_lines([format!(
            "1793527201.001 1 2 E App {} needle",
            "x".repeat(300_000)
        )])
        .unwrap();
    assert!(store
        .query_snapshot()
        .unwrap()
        .has_logs(&LogExistsQuery {
            after: Some(1_793_527_201_000),
            regex: "needle$".into(),
        })
        .unwrap());
}
