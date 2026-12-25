use std::env::{self, VarError};

use chrono::{
    DateTime, Datelike, FixedOffset, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta,
    TimeZone, Utc,
};

#[derive(Clone, Copy)]
pub(crate) enum LogTimezone {
    Local,
    Fixed(FixedOffset),
}

impl LogTimezone {
    pub(crate) fn configured() -> Result<Self, &'static str> {
        const INVALID: &str =
            "ARKLOG_LOG_UTC_OFFSET must be Z or an offset from -23:59 to +23:59 in ±HH:MM format";
        match env::var("ARKLOG_LOG_UTC_OFFSET") {
            Ok(value) => parse_offset(&value).map(Self::Fixed).ok_or(INVALID),
            Err(VarError::NotPresent) => Ok(Self::Local),
            Err(VarError::NotUnicode(_)) => Err(INVALID),
        }
    }

    pub(crate) fn resolve_local(self, local: NaiveDateTime) -> Option<i64> {
        match self {
            Self::Local => Local
                .from_local_datetime(&local)
                .single()
                .map(|time| time.timestamp_millis()),
            Self::Fixed(zone) => zone
                .from_local_datetime(&local)
                .single()
                .map(|time| time.timestamp_millis()),
        }
    }

    fn local_calendar(self, utc: DateTime<Utc>) -> Option<NaiveDateTime> {
        let utc = utc.naive_utc();
        let offset = match self {
            Self::Local => Local.offset_from_utc_datetime(&utc),
            Self::Fixed(offset) => offset,
        };
        utc.checked_add_offset(offset)
    }
}

fn parse_offset(value: &str) -> Option<FixedOffset> {
    if value == "Z" {
        return FixedOffset::east_opt(0);
    }
    let bytes = value.as_bytes();
    let [sign @ (b'+' | b'-'), _, _, b':', _, _] = bytes else {
        return None;
    };
    let hours = decimal(&bytes[1..3])?;
    let minutes = decimal(&bytes[4..6])?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    let seconds = (hours * 3600 + minutes * 60) as i32;
    match sign {
        b'+' => FixedOffset::east_opt(seconds),
        _ => FixedOffset::west_opt(seconds),
    }
}

/// One source's most recent usable time, kept across delayed or out-of-order records.
#[derive(Default)]
pub(crate) struct TimestampTracker {
    latest: Option<TimestampAnchor>,
}

struct TimestampAnchor {
    event: DateTime<Utc>,
    observed: DateTime<Utc>,
}

impl TimestampAnchor {
    fn reference(&self, observed: DateTime<Utc>) -> DateTime<Utc> {
        // Project the last known device time across periods without capture data.
        // Keep the device-to-host offset even when replaying a historical buffer.
        let elapsed = observed
            .signed_duration_since(self.observed)
            .max(TimeDelta::zero());
        self.event.checked_add_signed(elapsed).unwrap_or(self.event)
    }
}

impl TimestampTracker {
    pub(crate) fn resolve(
        &mut self,
        text: &str,
        zone: LogTimezone,
        observed: DateTime<Utc>,
    ) -> Option<i64> {
        let timestamp = log_timestamp_ms(text).or_else(|| {
            let (month, day, time) = native_prefix(text)?;
            let reference = self
                .latest
                .as_ref()
                .and_then(|anchor| zone.local_calendar(anchor.reference(observed)))
                .or_else(|| zone.local_calendar(observed))?;
            let year = reference.year();
            let nearest = [year - 1, year, year + 1]
                .into_iter()
                .filter_map(|year| NaiveDate::from_ymd_opt(year, month, day))
                .map(|date| date.and_time(time))
                .min_by_key(|candidate| {
                    (candidate.signed_duration_since(reference).abs(), *candidate)
                })?;
            // Resolve the closest calendar first. A DST gap or overlap in that year
            // must not silently become a valid timestamp in a more distant year.
            zone.resolve_local(nearest)
        })?;
        if let Some(event) = DateTime::from_timestamp_millis(timestamp) {
            if self
                .latest
                .as_ref()
                .is_none_or(|anchor| event > anchor.event)
            {
                self.latest = Some(TimestampAnchor { event, observed });
            }
        }
        Some(timestamp)
    }
}

fn native_prefix(text: &str) -> Option<(u32, u32, NaiveTime)> {
    let bytes = text.as_bytes();
    let prefix = bytes.get(..18)?;
    if !matches!(
        (prefix[2], prefix[5], prefix[8], prefix[11], prefix[14]),
        (b'-', b' ', b':', b':', b'.')
    ) || bytes
        .get(18)
        .is_some_and(|byte| !matches!(byte, b' ' | b'\t'))
    {
        return None;
    }
    let month = decimal(&prefix[..2])?;
    let day = decimal(&prefix[3..5])?;
    let hour = decimal(&prefix[6..8])?;
    let minute = decimal(&prefix[9..11])?;
    let second = decimal(&prefix[12..14])?;
    let millis = decimal(&prefix[15..18])?;
    let time = NaiveTime::from_hms_milli_opt(hour, minute, second, millis)?;
    Some((month, day, time))
}

fn decimal(bytes: &[u8]) -> Option<u32> {
    bytes.iter().try_fold(0, |value, &byte| {
        byte.is_ascii_digit()
            .then(|| value * 10 + u32::from(byte - b'0'))
    })
}

/// Read a HiLog epoch prefix. Yearless prefixes require a per-device capture reference.
pub fn log_timestamp_ms(text: &str) -> Option<i64> {
    parse_epoch_millis(text.split_whitespace().next()?)
}

// HiLog `-v epoch` prints Unix seconds with three decimal places. Use integer
// arithmetic so boundary comparisons never lose a millisecond to float rounding.
pub(crate) fn parse_epoch_millis(token: &str) -> Option<i64> {
    let (seconds, fraction) = token.split_once('.')?;
    let digits = seconds.strip_prefix('-').unwrap_or(seconds);
    if digits.is_empty()
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
        || fraction.len() != 3
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let seconds = seconds.parse::<i128>().ok()?;
    let fraction = fraction.parse::<i128>().ok()?;
    let base = seconds.checked_mul(1000)?;
    let millis = if token.starts_with('-') {
        base.checked_sub(fraction)?
    } else {
        base.checked_add(fraction)?
    };
    i64::try_from(millis).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instant(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn timezone(value: &str) -> LogTimezone {
        LogTimezone::Fixed(parse_offset(value).unwrap())
    }

    #[test]
    fn resolves_year_from_the_device_calendar_at_utc_new_year() {
        for (prefix, offset, observed, expected) in [
            (
                "12-31 19:00:00.123",
                "-05:00",
                "2025-01-01T00:01:00Z",
                "2025-01-01T00:00:00.123Z",
            ),
            (
                "01-01 07:59:59.123",
                "+08:00",
                "2024-12-31T23:59:59Z",
                "2024-12-31T23:59:59.123Z",
            ),
        ] {
            let text = format!("{prefix} 123 456 I tag: message");
            let result =
                TimestampTracker::default().resolve(&text, timezone(offset), instant(observed));
            assert_eq!(result, Some(instant(expected).timestamp_millis()));
        }
    }

    #[test]
    fn spans_new_year_without_moving_the_anchor_back_on_delayed_records() {
        let observed = instant("2024-12-31T10:00:00Z");
        let zone = timezone("Z");
        let mut tracker = TimestampTracker::default();
        for (text, expected) in [
            (
                "12-31 23:59:59.900 123 456 I tag: last",
                "2024-12-31T23:59:59.900Z",
            ),
            (
                "01-01 00:00:00.100 123 456 I tag: first",
                "2025-01-01T00:00:00.100Z",
            ),
            (
                "12-31 23:59:59.990 123 456 I tag: delayed",
                "2024-12-31T23:59:59.990Z",
            ),
        ] {
            assert_eq!(
                tracker.resolve(text, zone, observed),
                Some(instant(expected).timestamp_millis())
            );
        }
        assert_eq!(
            tracker.latest.unwrap().event,
            instant("2025-01-01T00:00:00.100Z")
        );
    }

    #[test]
    fn a_quiet_device_keeps_its_year_across_a_long_capture_gap() {
        let zone = timezone("Z");
        let mut tracker = TimestampTracker::default();
        for (text, now, expected) in [
            (
                "01-01 00:00:00.000 early",
                "2026-01-01T00:00:00Z",
                "2026-01-01T00:00:00Z",
            ),
            (
                "12-31 23:59:59.999 after gap",
                "2026-12-31T23:59:59Z",
                "2026-12-31T23:59:59.999Z",
            ),
            (
                "01-01 00:00:00.001 next year",
                "2027-01-01T00:00:00Z",
                "2027-01-01T00:00:00.001Z",
            ),
        ] {
            assert_eq!(
                tracker.resolve(text, zone, instant(now)),
                Some(instant(expected).timestamp_millis())
            );
        }
    }

    #[test]
    fn exact_epoch_wins_and_an_unrepresentable_epoch_does_not_seed_the_year() {
        let observed = instant("2025-08-01T00:00:00Z");
        let zone = timezone("Z");
        let mut tracker = TimestampTracker::default();
        for (text, timestamp) in [
            ("-0.001 epoch", -1),
            ("9223372036854775.807 epoch", i64::MAX),
        ] {
            assert_eq!(tracker.resolve(text, zone, observed), Some(timestamp));
        }
        assert_eq!(
            tracker.resolve("01-01 00:00:15.000 native", zone, observed),
            Some(15_000)
        );
    }

    #[test]
    fn ties_choose_the_earlier_calendar_date() {
        let result = TimestampTracker::default().resolve(
            "01-01 00:00:00.000",
            timezone("Z"),
            instant("2023-07-02T12:00:00Z"),
        );
        assert_eq!(
            result,
            Some(instant("2023-01-01T00:00:00Z").timestamp_millis())
        );
    }

    #[test]
    fn checks_exact_native_prefix_and_calendar_components() {
        let observed = instant("2025-02-01T00:00:00Z");
        let zone = timezone("Z");
        let mut tracker = TimestampTracker::default();
        for text in [
            "message 02-04 09:10:11.123",
            "2-04 09:10:11.123",
            "02-31 09:10:11.123",
            "02-04 24:10:11.123",
            "02-04 09:10:60.123",
            "02-04 09:10:11.12 message",
            "02-04 09:10:11.1234 message",
            "02-04 09:10:11.123Z",
        ] {
            assert!(tracker.resolve(text, zone, observed).is_none(), "{text}");
        }
        assert!(tracker.latest.is_none());
        assert_eq!(
            tracker.resolve("02-29 09:10:11.123\tmessage", zone, observed),
            Some(instant("2024-02-29T09:10:11.123Z").timestamp_millis())
        );
    }

    #[test]
    fn validates_the_exact_offset_syntax() {
        for (input, seconds) in [
            ("Z", 0),
            ("+08:00", 28_800),
            ("-05:30", -19_800),
            ("+23:59", 86_340),
        ] {
            assert_eq!(parse_offset(input).unwrap().local_minus_utc(), seconds);
        }
        for input in [
            "",
            "z",
            " +08:00",
            "+8:00",
            "+0800",
            "08:00",
            "+24:00",
            "-00:60",
            "+〇八:00",
        ] {
            assert!(parse_offset(input).is_none(), "{input}");
        }
    }
}
