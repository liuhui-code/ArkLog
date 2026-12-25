use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt::Write as _;
use std::io::{self, BufReader, Seek, SeekFrom};

use serde::{Deserialize, Serialize};

use crate::session_store::{read_next_record, RawIndexEntry};
use crate::{LogQuery, LogRecord, LogSnapshot};

pub const DEFAULT_CLI_QUERY_PAGE_SIZE: usize = 100;
pub const MAX_CLI_QUERY_PAGE_SIZE: usize = 1000;
const CURSOR_VERSION: &str = "v1_";

pub(crate) struct CliPage<'a> {
    pub(crate) device_id: &'a str,
    pub(crate) collector_generation: u128,
    pub(crate) limit: usize,
    pub(crate) cursor: Option<&'a str>,
}

#[derive(Deserialize, PartialEq, Serialize)]
struct CursorScope {
    collector_generation: u128,
    session_id: String,
    device_id: String,
    start: i64,
    end: i64,
}

#[derive(Deserialize, Serialize)]
struct Cursor {
    scope: CursorScope,
    raw_count: u64,
    timestamp: i64,
    index: u64,
}

impl Cursor {
    fn decode(token: &str) -> io::Result<Self> {
        let bad_cursor = || invalid("invalid query cursor");
        let hex = token
            .strip_prefix(CURSOR_VERSION)
            .filter(|hex| hex.len() % 2 == 0)
            .ok_or_else(bad_cursor)?;
        let bytes = hex
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| {
                let high = char::from(pair[0]).to_digit(16)?;
                let low = char::from(pair[1]).to_digit(16)?;
                Some((high * 16 + low) as u8)
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(bad_cursor)?;
        serde_json::from_slice(&bytes).map_err(|_| bad_cursor())
    }

    fn encode(&self) -> io::Result<String> {
        let bytes = serde_json::to_vec(self)?;
        let mut token = String::with_capacity(CURSOR_VERSION.len() + bytes.len() * 2);
        token.push_str(CURSOR_VERSION);
        for byte in bytes {
            write!(token, "{byte:02x}").map_err(io::Error::other)?;
        }
        Ok(token)
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

impl LogSnapshot {
    pub(crate) fn query_cli_page(
        self,
        query: &LogQuery,
        page: CliPage<'_>,
        mut emit: impl FnMut(i64, LogRecord) -> io::Result<()>,
    ) -> io::Result<Option<String>> {
        if query.start > query.end {
            return Err(invalid("start must be <= end"));
        }
        if !(1..=MAX_CLI_QUERY_PAGE_SIZE).contains(&page.limit) {
            return Err(invalid(format!(
                "query limit must be between 1 and {MAX_CLI_QUERY_PAGE_SIZE}"
            )));
        }
        let scope = CursorScope {
            collector_generation: page.collector_generation,
            session_id: self.session_id(),
            device_id: page.device_id.to_owned(),
            start: query.start,
            end: query.end,
        };
        let range = query.start..=query.end;
        let (raw_count, after) = match page.cursor.map(Cursor::decode).transpose()? {
            None => (self.raw_count, None),
            Some(cursor) => {
                if cursor.scope.collector_generation != scope.collector_generation
                    || cursor.scope.session_id != scope.session_id
                {
                    return Err(invalid(
                        "expired query cursor; start again without --cursor",
                    ));
                }
                if cursor.scope != scope {
                    return Err(invalid(
                        "query cursor belongs to another device or time range",
                    ));
                }
                if cursor.raw_count > self.raw_count
                    || cursor.index >= cursor.raw_count
                    || !range.contains(&cursor.timestamp)
                {
                    return Err(invalid("invalid query cursor position"));
                }
                (
                    cursor.raw_count,
                    Some((Reverse(cursor.timestamp), cursor.index)),
                )
            }
        };

        // Capture timestamps can arrive out of order. Read the fixed horizon's index,
        // retaining only the best page and one lookahead entry in memory.
        let capacity = page.limit + 1;
        let mut candidates = BinaryHeap::with_capacity(capacity);
        let mut index = BufReader::new(&self.index);
        for ordinal in 0..raw_count {
            let entry = RawIndexEntry::read(&mut index)?;
            if after.is_some_and(|(Reverse(timestamp), last_index)| {
                ordinal == last_index && entry.timestamp != Some(timestamp)
            }) {
                return Err(invalid("invalid query cursor position"));
            }
            let Some(timestamp) = entry.timestamp.filter(|time| range.contains(time)) else {
                continue;
            };
            let key = (Reverse(timestamp), ordinal);
            if after.is_some_and(|after| key <= after) {
                continue;
            }
            let candidate = (key, entry.offset);
            if candidates.len() < capacity {
                candidates.push(candidate);
            } else if let Some(mut worst) = candidates.peek_mut() {
                if candidate < *worst {
                    *worst = candidate;
                }
            }
        }
        let mut rows = candidates.into_sorted_vec();
        let next_cursor = if rows.len() > page.limit {
            rows.truncate(page.limit);
            let ((Reverse(timestamp), index), _) = rows[page.limit - 1];
            Some(
                Cursor {
                    scope,
                    raw_count,
                    timestamp,
                    index,
                }
                .encode()?,
            )
        } else {
            None
        };
        let mut data = BufReader::new(&self.data);
        for ((Reverse(timestamp), index), offset) in rows {
            data.seek(SeekFrom::Start(offset))?;
            let text = read_next_record(&mut data)?;
            emit(timestamp, LogRecord { index, text })?;
        }
        Ok(next_cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SessionLogStore;

    #[test]
    fn continuation_requires_a_valid_anchor_in_the_same_workspace_and_collector() {
        let query = LogQuery {
            start: 1000,
            end: 2000,
        };
        let mut store = SessionLogStore::new().unwrap();
        let records = ["1.000 oldest", "2.000 newest"];
        store.append_device_lines("设备:A", records).unwrap();
        let page = |cursor, collector_generation| CliPage {
            device_id: "设备:A",
            collector_generation,
            limit: 1,
            cursor,
        };
        let generation = u128::MAX;
        let cursor = store
            .query_device_snapshot("设备:A")
            .unwrap()
            .query_cli_page(&query, page(None, generation), |_, _| Ok(()))
            .unwrap()
            .expect("non-final page cursor");
        let mut indices = Vec::new();
        let last = store
            .query_device_snapshot("设备:A")
            .unwrap()
            .query_cli_page(&query, page(Some(&cursor), generation), |_, record| {
                indices.push(record.index);
                Ok(())
            })
            .unwrap();
        assert_eq!(indices, [0]);
        assert!(last.is_none());

        let mut inconsistent = Cursor::decode(&cursor).unwrap();
        inconsistent.timestamp = 1000;
        let inconsistent = inconsistent.encode().unwrap();
        let error = store
            .query_device_snapshot("设备:A")
            .unwrap()
            .query_cli_page(&query, page(Some(&inconsistent), generation), |_, _| {
                panic!("invalid cursor emitted a record");
            })
            .unwrap_err();
        assert!(error.to_string().contains("invalid query cursor position"));

        let mut replacement = SessionLogStore::new().unwrap();
        replacement.append_device_lines("设备:A", records).unwrap();
        for (snapshot, generation) in [
            (
                store.query_device_snapshot("设备:A").unwrap(),
                generation - 1,
            ),
            (
                replacement.query_device_snapshot("设备:A").unwrap(),
                generation,
            ),
        ] {
            let error = snapshot
                .query_cli_page(&query, page(Some(&cursor), generation), |_, _| {
                    panic!("expired cursor emitted a record");
                })
                .unwrap_err();
            assert!(error.to_string().contains("expired query cursor"));
        }
    }
}
