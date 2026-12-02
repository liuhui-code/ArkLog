use arklog::{DecorationCache, DecorationViewport};
use regex::Regex;
use std::time::Duration;

#[test]
fn deferred_decoration_preserves_full_line_matching_and_reuses_completed_work() {
    let raw = format!("{} tail", "a".repeat(400));
    let lines = vec![raw.clone()];
    let pattern = Regex::new("a+$|a").unwrap();
    let mut cache = DecorationCache::new();
    cache.configure(Some(&pattern), Some(&Regex::new("(?i)TAIL").unwrap()));
    let viewport = DecorationViewport {
        width: 20,
        height: 1,
        horizontal_offset: 390,
        soft_wrap: false,
        start_cell: 0,
    };
    assert!(cache.prepare(&lines, 0, viewport).pending);
    for _ in 0..1000 {
        cache.pump(Duration::from_millis(1));
        if !cache.prepare(&lines, 0, viewport).pending {
            break;
        }
    }
    let result = cache.prepare(&lines, 0, viewport);
    assert!(!result.pending);
    let visible = result.lines[0].visible_bytes().unwrap();
    let expected: Vec<_> = pattern
        .find_iter(&raw)
        .filter(|m| !m.is_empty() && m.end() > visible.start && m.start() < visible.end)
        .map(|m| m.range())
        .collect();
    assert_eq!(result.lines[0].filter_ranges, expected);
    assert_eq!(result.lines[0].find_ranges, vec![401..405]);
    assert!(
        !cache.pump(Duration::from_millis(1)),
        "completed work is reused on redraw"
    );
}

#[test]
fn cooperative_search_has_the_same_unicode_empty_and_anchor_semantics_as_find_iter() {
    for raw in ["aéa\t尾", "aaa", "", "ab\ncd"] {
        for source in ["", "a*", "a|$", "^|a|$", "\\b|é", "(?m)^|$", ".*尾|."] {
            let re = Regex::new(source).unwrap();
            let lines = vec![raw.to_owned()];
            let mut cache = DecorationCache::new();
            cache.configure(Some(&re), None);
            let vp = DecorationViewport {
                width: 80,
                height: 1,
                horizontal_offset: 0,
                soft_wrap: false,
                start_cell: 0,
            };
            cache.prepare(&lines, 0, vp);
            while cache.has_work() {
                cache.pump(Duration::from_millis(1));
            }
            let result = cache.prepare(&lines, 0, vp);
            let visible = result.lines[0].visible_bytes().unwrap_or(0..0);
            let expected: Vec<_> = re
                .find_iter(raw)
                .filter(|m| !m.is_empty() && m.end() > visible.start && m.start() < visible.end)
                .map(|m| m.range())
                .collect();
            assert_eq!(
                result.lines[0].filter_ranges, expected,
                "raw={raw:?}, regex={source:?}"
            );
        }
    }
}

#[test]
fn switching_queries_cancels_partial_ranges_and_cache_retention_is_bounded() {
    let mut cache = DecorationCache::new();
    let old = Regex::new("old").unwrap();
    cache.configure(Some(&old), None);
    let vp = DecorationViewport {
        width: 40,
        height: 1,
        horizontal_offset: 0,
        soft_wrap: false,
        start_cell: 0,
    };
    let lines = vec!["old new".to_owned()];
    cache.prepare(&lines, 0, vp);
    cache.pump(Duration::ZERO);
    cache.configure(Some(&Regex::new("new$").unwrap()), None);
    cache.prepare(&lines, 0, vp);
    while cache.has_work() {
        cache.pump(Duration::from_millis(1));
    }
    assert_eq!(
        cache.prepare(&lines, 0, vp).lines[0].filter_ranges,
        vec![4..7]
    );
    for record in 0..200 {
        cache.prepare(&["x".repeat(100_000)], record, vp);
    }
    assert!(cache.cached_records() <= 128);
    assert!(cache.retained_text_bytes() <= 8 * 1024 * 1024);
    let huge = vec!["x".repeat(8 * 1024 * 1024 + 1)];
    assert!(cache.prepare(&huge, 0, vp).deferred);
}

#[test]
fn following_one_new_record_reuses_decoration_when_existing_rows_move_up() {
    let mut cache = DecorationCache::new();
    cache.configure(Some(&Regex::new("a|b").unwrap()), None);
    let vp = DecorationViewport {
        width: 40,
        height: 2,
        horizontal_offset: 0,
        soft_wrap: false,
        start_cell: 0,
    };
    cache.prepare(&["row a".into(), "row b".into()], 0, vp);
    while cache.has_work() {
        cache.pump(Duration::from_millis(1));
    }
    let shifted = cache.prepare(&["row b".into(), "row c".into()], 1, vp);
    assert_eq!(
        shifted.lines[0].filter_ranges,
        vec![4..5],
        "moving a row does not restart its regex search"
    );
}
