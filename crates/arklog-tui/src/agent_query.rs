use std::cmp::Reverse;
use std::fs::File;
use std::io::{self, BufReader, Seek, SeekFrom};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
use regex::RegexBuilder;
use serde::{Deserialize, Deserializer, Serialize};

use crate::session_store::{
    read_next_record, read_next_u64, read_record_body, RawIndexEntry, SessionDirectory,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogQuery {
    #[serde(deserialize_with = "deserialize_time_bound")]
    pub start: i64,
    #[serde(deserialize_with = "deserialize_time_bound")]
    pub end: i64,
}

fn deserialize_time_bound<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum TimeBound {
        Millis(i64),
        Text(String),
    }

    match TimeBound::deserialize(deserializer)? {
        TimeBound::Millis(millis) => Ok(millis),
        TimeBound::Text(text) => parse_time_bound(text.trim()).map_err(serde::de::Error::custom),
    }
}

fn parse_time_bound(text: &str) -> Result<i64, &'static str> {
    if let Ok(millis) = text.parse::<i64>() {
        return Ok(millis);
    }
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Ok(time.timestamp_millis());
    }
    let local = [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y/%m/%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M",
        "%Y/%m/%d %H:%M",
        "%Y-%m-%dT%H:%M",
    ]
    .iter()
    .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())
    .or_else(|| {
        ["%Y-%m-%d", "%Y/%m/%d"].iter().find_map(|format| {
            NaiveDate::parse_from_str(text, format)
                .ok()?
                .and_hms_opt(0, 0, 0)
        })
    })
    .ok_or("invalid time: expected Unix millisecond integer, RFC3339, YYYY-MM-DD[ HH:mm[:ss[.fraction]]] or YYYY/MM/DD[ HH:mm[:ss[.fraction]]]")?;
    Local
        .from_local_datetime(&local)
        .single()
        .map(|time| time.timestamp_millis())
        .ok_or("ambiguous or nonexistent local time; supply RFC3339 with an explicit UTC offset")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogExistsQuery {
    #[serde(default)]
    pub after: Option<i64>,
    pub regex: String,
}

#[derive(Debug, Serialize)]
pub struct LogRecord {
    pub index: u64,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct LogQueryResult {
    pub session_id: String,
    pub raw_count: u64,
    pub records: Vec<LogRecord>,
}

// Files close before the directory guard, including on Windows after Clear.
pub struct LogSnapshot {
    pub(crate) data: File,
    pub(crate) index: File,
    pub(crate) raw_count: u64,
    pub(crate) directory: Arc<SessionDirectory>,
    pub(crate) session_id_override: Option<String>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

impl LogSnapshot {
    pub fn session_id(&self) -> String {
        if let Some(id) = &self.session_id_override {
            return id.clone();
        }
        self.directory
            .0
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    pub fn raw_count(&self) -> u64 {
        self.raw_count
    }

    pub fn query(self, query: &LogQuery) -> io::Result<LogQueryResult> {
        let mut matches = Vec::new();
        self.visit_range(query, |timestamp, record| {
            matches.push((timestamp, record));
            Ok(())
        })?;
        matches.sort_unstable_by_key(|(time, record)| (Reverse(*time), record.index));
        Ok(LogQueryResult {
            session_id: self.session_id(),
            raw_count: self.raw_count,
            records: matches.into_iter().map(|(_, record)| record).collect(),
        })
    }

    pub fn query_in_capture_order(
        self,
        query: &LogQuery,
        mut emit: impl FnMut(LogRecord) -> io::Result<()>,
    ) -> io::Result<()> {
        self.visit_range(query, |_, record| emit(record))
    }

    fn visit_range(
        &self,
        query: &LogQuery,
        mut emit: impl FnMut(i64, LogRecord) -> io::Result<()>,
    ) -> io::Result<()> {
        if query.start > query.end {
            return Err(invalid("start must be <= end"));
        }
        let range = query.start..=query.end;
        let mut index = BufReader::new(&self.index);
        let mut data = BufReader::new(&self.data);
        let mut next_offset = 0;
        for ordinal in 0..self.raw_count {
            let entry = RawIndexEntry::read(&mut index)?;
            let Some(timestamp) = entry.timestamp.filter(|time| range.contains(time)) else {
                continue;
            };
            if entry.offset != next_offset {
                data.seek(SeekFrom::Start(entry.offset))?;
            }
            let text = read_next_record(&mut data)?;
            next_offset = entry.offset + 8 + text.len() as u64;
            emit(
                timestamp,
                LogRecord {
                    index: ordinal,
                    text,
                },
            )?;
        }
        Ok(())
    }

    pub fn has_logs(self, query: &LogExistsQuery) -> io::Result<bool> {
        if query.regex.len() > 4096 {
            return Err(invalid("regex exceeds 4096 bytes"));
        }
        let regex = RegexBuilder::new(&query.regex)
            .case_insensitive(true)
            .size_limit(1024 * 1024)
            .dfa_size_limit(1024 * 1024)
            .build()
            .map_err(|error| invalid(error.to_string()))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut raw_index = BufReader::new(&self.index);
        let mut data = BufReader::new(&self.data);
        let mut next_offset = 0;
        for index in 0..self.raw_count {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "existence scan timed out; result is unknown",
                ));
            }
            let entry = RawIndexEntry::read(&mut raw_index)?;
            if entry.offset != next_offset {
                data.seek(SeekFrom::Start(entry.offset))?;
            }
            let length = read_next_u64(&mut data)?;
            if length > 1024 * 1024 {
                return Err(invalid(format!(
                    "record {index} exceeds 1 MiB query record budget"
                )));
            }
            let text = read_record_body(&mut data, length)?;
            next_offset = entry.offset + 8 + length;
            let after_bound = query
                .after
                .is_none_or(|after| entry.timestamp.is_some_and(|time| time > after));
            if after_bound && regex.is_match(&text) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

pub fn log_time(text: &str) -> Option<i64> {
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
