use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use regex::{Regex, RegexBuilder};

use crate::log_level::{log_level_field, split_level_prefix, LogLevel};
use crate::log_timestamp::{LogTimezone, TimestampTracker};

static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);
const MAX_REGEX_BYTES: usize = 4 * 1024;
const REGEX_COMPILED_LIMIT: usize = 1024 * 1024;
const FIND_COMPILED_LIMIT: usize = 512 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueryRebuildWork {
    pub raw_records_scanned: u64,
    pub visible_records_scanned: u64,
}

pub(crate) struct SessionDirectory(pub(crate) PathBuf);

pub(crate) struct RawIndexEntry {
    pub offset: u64,
    pub timestamp: Option<i64>,
    device_slot: u32,
}

impl RawIndexEntry {
    pub const SIZE: u64 = 21;

    fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        let mut entry = [0; Self::SIZE as usize];
        entry[..8].copy_from_slice(&self.offset.to_le_bytes());
        if let Some(timestamp) = self.timestamp {
            entry[8..16].copy_from_slice(&timestamp.to_le_bytes());
            entry[16] = 1;
        }
        entry[17..].copy_from_slice(&self.device_slot.to_le_bytes());
        writer.write_all(&entry)
    }

    pub fn read(reader: &mut impl Read) -> io::Result<Self> {
        let offset = read_next_u64(reader)?;
        let mut timestamp = [0; 8];
        reader.read_exact(&mut timestamp)?;
        let mut present = [0; 1];
        reader.read_exact(&mut present)?;
        let mut device_slot = [0; 4];
        reader.read_exact(&mut device_slot)?;
        Ok(Self {
            offset,
            timestamp: (present[0] == 1).then_some(i64::from_le_bytes(timestamp)),
            device_slot: u32::from_le_bytes(device_slot),
        })
    }
}

impl Drop for SessionDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct QueryRebuild {
    reader: BufReader<File>,
    raw_index: Option<BufReader<File>>,
    next_data_offset: u64,
    next_raw: u64,
}

struct DeviceLogIndex {
    id: String,
    writer: BufWriter<File>,
    count: u64,
}

pub struct SessionLogStore {
    directory: Arc<SessionDirectory>,
    data_writer: Option<BufWriter<File>>,
    data_reader: Option<File>,
    raw_index_writer: Option<BufWriter<File>>,
    raw_index_reader: Option<File>,
    visible_index_writer: Option<BufWriter<File>>,
    visible_index_reader: Option<File>,
    find_index_writer: Option<BufWriter<File>>,
    find_index_reader: Option<File>,
    data_bytes: u64,
    raw_count: u64,
    visible_count: u64,
    find_count: u64,
    filter: Option<Regex>,
    filter_query: String,
    minimum_level: Option<LogLevel>,
    filter_valid: bool,
    find_query: String,
    find: Option<Regex>,
    devices: Vec<DeviceLogIndex>,
    log_timezone: LogTimezone,
    unscoped_timestamps: TimestampTracker,
    device_timestamps: HashMap<String, TimestampTracker>,
    device_scope: Option<String>,
    last_rebuild_work: QueryRebuildWork,
    query_rebuild: Option<QueryRebuild>,
}

impl SessionLogStore {
    pub fn new() -> io::Result<Self> {
        let log_timezone = LogTimezone::configured()
            .map_err(|message| io::Error::new(io::ErrorKind::InvalidInput, message))?;
        let directory = create_session_directory()?;
        let (data_writer, data_reader) = create_file_pair(directory.join("raw.log"))?;
        let (raw_index_writer, raw_index_reader) = create_file_pair(directory.join("raw.idx"))?;
        let (visible_index_writer, visible_index_reader) =
            create_file_pair(directory.join("visible.idx"))?;
        let (find_index_writer, find_index_reader) = create_file_pair(directory.join("find.idx"))?;
        Ok(Self {
            directory: Arc::new(SessionDirectory(directory)),
            data_writer: Some(data_writer),
            data_reader: Some(data_reader),
            raw_index_writer: Some(raw_index_writer),
            raw_index_reader: Some(raw_index_reader),
            visible_index_writer: Some(visible_index_writer),
            visible_index_reader: Some(visible_index_reader),
            find_index_writer: Some(find_index_writer),
            find_index_reader: Some(find_index_reader),
            data_bytes: 0,
            raw_count: 0,
            visible_count: 0,
            find_count: 0,
            filter: None,
            filter_query: String::new(),
            minimum_level: None,
            filter_valid: true,
            find_query: String::new(),
            find: None,
            devices: Vec::new(),
            log_timezone,
            unscoped_timestamps: TimestampTracker::default(),
            device_timestamps: HashMap::new(),
            device_scope: None,
            last_rebuild_work: QueryRebuildWork::default(),
            query_rebuild: None,
        })
    }

    pub fn append_lines<I, S>(&mut self, lines: I) -> io::Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let observed = Utc::now();
        for line in lines {
            let line = line.as_ref();
            let timestamp = self
                .unscoped_timestamps
                .resolve(line, self.log_timezone, observed);
            self.append_line(0, line, timestamp)?;
        }
        Ok(())
    }

    pub fn append_device_lines<I, S>(&mut self, device_id: &str, lines: I) -> io::Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.ingest_device_lines(device_id, lines, true, |_| {})
    }

    /// Resolve once for the capture stream and, when enabled, both on-disk indexes.
    pub(crate) fn ingest_device_lines<I, S>(
        &mut self,
        device_id: &str,
        lines: I,
        retain: bool,
        mut emit_time: impl FnMut(Option<i64>),
    ) -> io::Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut lines = lines.into_iter().peekable();
        if lines.peek().is_none() {
            return Ok(());
        }
        let slot = retain
            .then(|| self.ensure_device_index(device_id))
            .transpose()?;
        self.device_timestamps
            .entry(device_id.to_owned())
            .or_default();
        let observed = Utc::now();
        for line in lines {
            let line = line.as_ref();
            let tracker = self
                .device_timestamps
                .get_mut(device_id)
                .expect("device timestamp tracker");
            let timestamp = tracker.resolve(line, self.log_timezone, observed);
            if let Some(slot) = slot {
                self.append_line(slot, line, timestamp)?;
            }
            emit_time(timestamp);
        }
        Ok(())
    }

    fn ensure_device_index(&mut self, device_id: &str) -> io::Result<u32> {
        if let Some(index) = self.device_index(device_id) {
            return u32::try_from(index + 1).map_err(io::Error::other);
        }
        let slot = u32::try_from(self.devices.len() + 1).map_err(io::Error::other)?;
        let writer = BufWriter::new(File::create_new(self.device_index_path(slot))?);
        self.devices.push(DeviceLogIndex {
            id: device_id.to_owned(),
            writer,
            count: 0,
        });
        Ok(slot)
    }

    pub fn set_device_scope(&mut self, device_id: Option<&str>) -> io::Result<()> {
        if self.device_scope.as_deref() != device_id {
            self.device_scope = device_id.map(str::to_owned);
            self.last_rebuild_work = QueryRebuildWork::default();
            self.begin_query_index()?;
        }
        Ok(())
    }

    fn device_at_slot(&self, slot: u32) -> Option<&str> {
        let index = slot.checked_sub(1)? as usize;
        self.devices.get(index).map(|device| device.id.as_str())
    }

    fn device_matches_scope(&self, slot: u32) -> bool {
        self.device_scope
            .as_deref()
            .is_none_or(|scope| self.device_at_slot(slot) == Some(scope))
    }

    pub fn query_snapshot(&mut self) -> io::Result<crate::LogSnapshot> {
        self.flush()?;
        Ok(crate::LogSnapshot {
            data: File::open(self.directory.0.join("raw.log"))?,
            index: File::open(self.directory.0.join("raw.idx"))?,
            raw_count: self.raw_count,
            directory: Arc::clone(&self.directory),
            session_id_override: None,
        })
    }

    pub fn query_device_snapshot(&mut self, device_id: &str) -> io::Result<crate::LogSnapshot> {
        self.open_device_snapshot(device_id, 0, None)
    }

    pub fn query_device_snapshot_from(
        &mut self,
        device_id: &str,
        start: u64,
        session_id: String,
    ) -> io::Result<crate::LogSnapshot> {
        self.open_device_snapshot(device_id, start, Some(session_id))
    }

    fn open_device_snapshot(
        &mut self,
        device_id: &str,
        start: u64,
        session_id_override: Option<String>,
    ) -> io::Result<crate::LogSnapshot> {
        self.data_writer
            .as_mut()
            .expect("raw data writer")
            .flush()?;
        let (mut index, count) = if let Some(index) = self.device_index(device_id) {
            let path = self.device_index_path((index + 1) as u32);
            let device = &mut self.devices[index];
            device.writer.flush()?;
            (File::open(path)?, device.count)
        } else {
            (File::open(self.directory.0.join("raw.idx"))?, 0)
        };
        let start = start.min(count);
        index.seek(SeekFrom::Start(start * RawIndexEntry::SIZE))?;
        Ok(crate::LogSnapshot {
            data: File::open(self.directory.0.join("raw.log"))?,
            index,
            raw_count: count - start,
            directory: Arc::clone(&self.directory),
            session_id_override,
        })
    }

    pub fn has_device(&self, device_id: &str) -> bool {
        self.device_index(device_id).is_some()
    }

    pub fn device_ids(&self) -> Vec<String> {
        self.devices
            .iter()
            .map(|device| device.id.clone())
            .collect()
    }

    pub fn device_raw_count(&self, device_id: &str) -> u64 {
        self.device_index(device_id)
            .map_or(0, |index| self.devices[index].count)
    }

    fn device_index(&self, device_id: &str) -> Option<usize> {
        self.devices
            .iter()
            .position(|device| device.id == device_id)
    }

    fn device_index_path(&self, slot: u32) -> PathBuf {
        self.directory.0.join(format!("device-{slot}.idx"))
    }

    pub fn raw_count(&self) -> u64 {
        self.raw_count
    }

    pub fn visible_count(&self) -> u64 {
        self.visible_count
    }

    /// Synchronous convenience for non-interactive callers.
    pub fn set_filter(&mut self, query: &str) -> Result<(), String> {
        self.request_filter(query)?;
        while self.is_indexing() {
            self.pump_query_index(usize::MAX, Duration::MAX)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Replace the current scan; no superseded task can publish afterwards.
    pub fn request_filter(&mut self, query: &str) -> Result<(), String> {
        self.last_rebuild_work = QueryRebuildWork::default();
        let unchanged = self.filter_valid && self.filter_query == query;
        if unchanged {
            return Ok(());
        }
        if query.len() > MAX_REGEX_BYTES {
            self.invalidate_filter()?;
            return Err(format!(
                "Regular expression exceeds {MAX_REGEX_BYTES} bytes"
            ));
        }
        let (minimum_level, pattern) = match split_level_prefix(query) {
            Ok(parts) => parts,
            Err(error) => {
                self.invalidate_filter()?;
                return Err(error);
            }
        };
        let filter = if pattern.is_empty() {
            None
        } else {
            match RegexBuilder::new(pattern)
                .case_insensitive(true)
                .size_limit(REGEX_COMPILED_LIMIT)
                .dfa_size_limit(REGEX_COMPILED_LIMIT)
                .build()
            {
                Ok(filter) => Some(filter),
                Err(error) => {
                    self.invalidate_filter()?;
                    return Err(error.to_string());
                }
            }
        };
        self.filter = filter;
        self.filter_query = query.to_string();
        self.minimum_level = minimum_level;
        self.filter_valid = true;
        self.begin_query_index().map_err(|error| error.to_string())
    }

    pub fn set_find(&mut self, query: &str) -> io::Result<()> {
        self.last_rebuild_work = QueryRebuildWork::default();
        if self.find_query == query {
            return Ok(());
        }
        if query.len() > MAX_REGEX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Find query exceeds {MAX_REGEX_BYTES} bytes"),
            ));
        }
        self.find = if query.is_empty() {
            None
        } else {
            Some(
                RegexBuilder::new(&regex::escape(query))
                    .case_insensitive(true)
                    .size_limit(FIND_COMPILED_LIMIT)
                    .dfa_size_limit(FIND_COMPILED_LIMIT)
                    .build()
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?,
            )
        };
        self.find_query = query.to_string();
        self.rebuild_find_index()
    }

    pub fn last_rebuild_work(&self) -> QueryRebuildWork {
        self.last_rebuild_work
    }

    pub fn find_count(&self) -> u64 {
        self.find_count
    }

    pub(crate) fn active_find(&self) -> Option<&Regex> {
        self.find.as_ref()
    }

    pub(crate) fn active_filter(&self) -> Option<&Regex> {
        self.filter_valid.then_some(self.filter.as_ref()).flatten()
    }

    pub fn find_visible_index(&mut self, ordinal: u64) -> io::Result<Option<u64>> {
        if ordinal >= self.find_count {
            return Ok(None);
        }
        self.find_index_writer
            .as_mut()
            .expect("find index writer")
            .flush()?;
        read_u64(
            self.find_index_reader.as_mut().expect("find index reader"),
            ordinal * 8,
        )
        .map(Some)
    }

    pub fn visible_window(&mut self, start: u64, limit: usize) -> io::Result<Vec<String>> {
        self.flush()?;
        let available = self.visible_count.saturating_sub(start).min(limit as u64) as usize;
        let mut lines = Vec::with_capacity(available);
        for visible_index in start..start + available as u64 {
            let raw_index = read_u64(
                self.visible_index_reader
                    .as_mut()
                    .expect("visible index reader"),
                visible_index * 8,
            )?;
            let data_offset = read_u64(
                self.raw_index_reader.as_mut().expect("raw index reader"),
                raw_index * RawIndexEntry::SIZE,
            )?;
            lines.push(read_record(
                self.data_reader.as_mut().expect("raw data reader"),
                data_offset,
            )?);
        }
        Ok(lines)
    }

    pub fn visible_device_at(&mut self, index: u64) -> io::Result<Option<String>> {
        Ok(self.visible_sources(index, 1)?.pop().flatten())
    }

    pub fn visible_sources(&mut self, start: u64, limit: usize) -> io::Result<Vec<Option<String>>> {
        self.flush()?;
        let available = self.visible_count.saturating_sub(start).min(limit as u64) as usize;
        let mut sources = Vec::with_capacity(available);
        for visible_index in start..start + available as u64 {
            let raw_index = read_u64(
                self.visible_index_reader
                    .as_mut()
                    .expect("visible index reader"),
                visible_index * 8,
            )?;
            let reader = self.raw_index_reader.as_mut().expect("raw index reader");
            reader.seek(SeekFrom::Start(raw_index * RawIndexEntry::SIZE))?;
            let entry = RawIndexEntry::read(reader)?;
            sources.push(self.device_at_slot(entry.device_slot).map(str::to_owned));
        }
        Ok(sources)
    }

    pub fn clear(&mut self) -> io::Result<()> {
        let mut replacement = Self::new()?;
        replacement.filter = self.filter.clone();
        replacement.filter_query.clone_from(&self.filter_query);
        replacement.minimum_level = self.minimum_level;
        replacement.filter_valid = self.filter_valid;
        replacement.find_query.clone_from(&self.find_query);
        replacement.find.clone_from(&self.find);
        replacement.device_scope.clone_from(&self.device_scope);
        replacement.unscoped_timestamps = std::mem::take(&mut self.unscoped_timestamps);
        replacement.device_timestamps = std::mem::take(&mut self.device_timestamps);
        let old_session = std::mem::replace(self, replacement);
        drop(old_session);
        Ok(())
    }

    pub fn retained_heap_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.directory.0.to_string_lossy().len()
            + self.find_query.capacity()
            + self.filter_query.capacity()
            + self.device_scope.as_ref().map_or(0, String::capacity)
            + self.devices.capacity() * std::mem::size_of::<DeviceLogIndex>()
            + self.device_timestamps.capacity() * std::mem::size_of::<(String, TimestampTracker)>()
            + self
                .device_timestamps
                .keys()
                .map(String::capacity)
                .sum::<usize>()
            + self
                .devices
                .iter()
                .map(|device| device.id.capacity() + device.writer.capacity())
                .sum::<usize>()
            + self.filter.as_ref().map_or(0, |_| REGEX_COMPILED_LIMIT)
            + self.find.as_ref().map_or(0, |_| FIND_COMPILED_LIMIT)
            + self.query_rebuild.as_ref().map_or(0, |scan| {
                scan.reader.capacity() + scan.raw_index.as_ref().map_or(0, BufReader::capacity)
            })
            + self.data_writer.as_ref().map_or(0, BufWriter::capacity)
            + self
                .raw_index_writer
                .as_ref()
                .map_or(0, BufWriter::capacity)
            + self
                .visible_index_writer
                .as_ref()
                .map_or(0, BufWriter::capacity)
            + self
                .find_index_writer
                .as_ref()
                .map_or(0, BufWriter::capacity)
    }

    fn append_line(
        &mut self,
        device_slot: u32,
        line: &str,
        timestamp: Option<i64>,
    ) -> io::Result<()> {
        let data_offset = self.data_bytes;
        let data = self.data_writer.as_mut().expect("raw data writer");
        data.write_all(&(line.len() as u64).to_le_bytes())?;
        data.write_all(line.as_bytes())?;
        let entry = RawIndexEntry {
            offset: data_offset,
            timestamp,
            device_slot,
        };
        entry.write(self.raw_index_writer.as_mut().expect("raw index writer"))?;
        if let Some(device) = device_slot
            .checked_sub(1)
            .map(|index| &mut self.devices[index as usize])
        {
            entry.write(&mut device.writer)?;
            device.count += 1;
        }
        if self.query_rebuild.is_none() && self.device_matches_scope(device_slot) {
            self.index_line(self.raw_count, line)?;
        }
        self.data_bytes += 8 + line.len() as u64;
        self.raw_count += 1;
        Ok(())
    }

    fn index_line(&mut self, raw_index: u64, line: &str) -> io::Result<()> {
        if self.filter_matches(line) {
            let visible_index = self.visible_count;
            append_u64(
                self.visible_index_writer
                    .as_mut()
                    .expect("visible index writer"),
                raw_index,
            )?;
            self.visible_count += 1;
            if self.find_matches(line) {
                append_u64(
                    self.find_index_writer.as_mut().expect("find index writer"),
                    visible_index,
                )?;
                self.find_count += 1;
            }
        }
        Ok(())
    }

    fn begin_query_index(&mut self) -> io::Result<()> {
        self.query_rebuild = None;
        self.clear_visible_index()?;
        if self.raw_count > 0 && self.filter_valid {
            self.query_rebuild = Some(QueryRebuild {
                reader: BufReader::with_capacity(
                    64 * 1024,
                    File::open(self.directory.0.join("raw.log"))?,
                ),
                raw_index: if self.device_scope.is_some() {
                    Some(BufReader::with_capacity(
                        64 * 1024,
                        File::open(self.directory.0.join("raw.idx"))?,
                    ))
                } else {
                    None
                },
                next_data_offset: 0,
                next_raw: 0,
            });
        }
        Ok(())
    }

    pub fn is_indexing(&self) -> bool {
        self.query_rebuild.is_some()
    }

    /// Current-query prefixes are published in capture order. New appends are
    /// written once and scanned by this same cursor, never indexed twice.
    pub fn pump_query_index(&mut self, max_records: usize, budget: Duration) -> io::Result<bool> {
        let Some(mut scan) = self.query_rebuild.take() else {
            return Ok(false);
        };
        let started = Instant::now();
        let mut processed = 0;
        let result: io::Result<()> = (|| {
            self.data_writer.as_mut().expect("raw writer").flush()?;
            if scan.raw_index.is_some() {
                self.raw_index_writer
                    .as_mut()
                    .expect("raw index writer")
                    .flush()?;
            }
            while scan.next_raw < self.raw_count
                && processed < max_records
                && started.elapsed() < budget
            {
                if let Some(index) = &mut scan.raw_index {
                    let entry = RawIndexEntry::read(index)?;
                    if self.device_matches_scope(entry.device_slot) {
                        if entry.offset != scan.next_data_offset {
                            scan.reader.seek(SeekFrom::Start(entry.offset))?;
                        }
                        let line = read_next_record(&mut scan.reader)?;
                        scan.next_data_offset = entry.offset + 8 + line.len() as u64;
                        self.index_line(scan.next_raw, &line)?;
                    }
                } else {
                    let line = read_next_record(&mut scan.reader)?;
                    self.index_line(scan.next_raw, &line)?;
                }
                scan.next_raw += 1;
                processed += 1;
            }
            Ok(())
        })();
        self.last_rebuild_work.raw_records_scanned = scan.next_raw;
        if scan.next_raw < self.raw_count {
            self.query_rebuild = Some(scan);
        }
        result?;
        Ok(processed > 0)
    }

    fn invalidate_filter(&mut self) -> Result<(), String> {
        self.query_rebuild = None;
        self.filter = None;
        self.filter_valid = false;
        self.clear_visible_index()
            .map_err(|error| error.to_string())
    }

    fn clear_visible_index(&mut self) -> io::Result<()> {
        self.flush()?;
        let writer = self
            .visible_index_writer
            .as_mut()
            .expect("visible index writer");
        writer.get_ref().set_len(0)?;
        writer.seek(SeekFrom::Start(0))?;
        self.visible_count = 0;
        self.clear_find_index()
    }

    fn filter_matches(&self, line: &str) -> bool {
        line_matches_filter(
            line,
            self.filter_valid,
            self.minimum_level,
            self.filter.as_ref(),
        )
    }

    fn find_matches(&self, line: &str) -> bool {
        self.find.as_ref().is_some_and(|find| find.is_match(line))
    }

    fn rebuild_find_index(&mut self) -> io::Result<()> {
        self.flush()?;
        self.clear_find_index()?;
        if self.find_query.is_empty() {
            return Ok(());
        }
        let find = self.find.clone();
        let visible_reader = self
            .visible_index_reader
            .as_mut()
            .expect("visible index reader");
        visible_reader.seek(SeekFrom::Start(0))?;
        let mut visible_reader = BufReader::with_capacity(64 * 1024, visible_reader);
        let raw_index_reader = self.raw_index_reader.as_mut().expect("raw index reader");
        raw_index_reader.seek(SeekFrom::Start(0))?;
        let mut raw_index_reader = BufReader::with_capacity(64 * 1024, raw_index_reader);
        let data_reader = self.data_reader.as_mut().expect("raw data reader");
        data_reader.seek(SeekFrom::Start(0))?;
        let mut data_reader = BufReader::with_capacity(64 * 1024, data_reader);
        let mut next_raw_index = 0;
        let mut next_data_offset = 0;
        for visible_index in 0..self.visible_count {
            let raw_index = read_next_u64(&mut visible_reader)?;
            raw_index_reader
                .seek_relative(((raw_index - next_raw_index) * RawIndexEntry::SIZE) as i64)?;
            let data_offset = RawIndexEntry::read(&mut raw_index_reader)?.offset;
            next_raw_index = raw_index + 1;
            data_reader.seek_relative((data_offset - next_data_offset) as i64)?;
            let line = read_next_record(&mut data_reader)?;
            next_data_offset = data_offset + 8 + line.len() as u64;
            if find.as_ref().is_some_and(|find| find.is_match(&line)) {
                append_u64(
                    self.find_index_writer.as_mut().expect("find index writer"),
                    visible_index,
                )?;
                self.find_count += 1;
            }
        }
        self.last_rebuild_work.visible_records_scanned = self.visible_count;
        self.find_index_writer
            .as_mut()
            .expect("find index writer")
            .flush()
    }

    fn clear_find_index(&mut self) -> io::Result<()> {
        let writer = self.find_index_writer.as_mut().expect("find index writer");
        writer.flush()?;
        writer.get_ref().set_len(0)?;
        writer.seek(SeekFrom::Start(0))?;
        self.find_count = 0;
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.data_writer
            .as_mut()
            .expect("raw data writer")
            .flush()?;
        self.raw_index_writer
            .as_mut()
            .expect("raw index writer")
            .flush()?;
        self.visible_index_writer
            .as_mut()
            .expect("visible index writer")
            .flush()?;
        self.find_index_writer
            .as_mut()
            .expect("find index writer")
            .flush()
    }
}

impl Drop for SessionLogStore {
    fn drop(&mut self) {
        drop(self.query_rebuild.take());
        self.devices.clear();
        drop(self.data_writer.take());
        drop(self.data_reader.take());
        drop(self.raw_index_writer.take());
        drop(self.raw_index_reader.take());
        drop(self.visible_index_writer.take());
        drop(self.visible_index_reader.take());
        drop(self.find_index_writer.take());
        drop(self.find_index_reader.take());
    }
}

fn line_matches_filter(
    line: &str,
    valid: bool,
    minimum_level: Option<LogLevel>,
    regex: Option<&Regex>,
) -> bool {
    valid
        && minimum_level
            .is_none_or(|minimum| log_level_field(line).is_some_and(|(_, level)| level >= minimum))
        && regex.is_none_or(|regex| regex.is_match(line))
}

fn create_session_directory() -> io::Result<PathBuf> {
    for _ in 0..100 {
        let id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!("arklog-{}-{id}", std::process::id()));
        match fs::create_dir(&directory) {
            Ok(()) => return Ok(directory),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique ArkLog session directory",
    ))
}

fn create_file_pair(path: PathBuf) -> io::Result<(BufWriter<File>, File)> {
    let writer = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&path)?;
    let reader = OpenOptions::new().read(true).open(path)?;
    Ok((BufWriter::new(writer), reader))
}

fn append_u64(file: &mut BufWriter<File>, value: u64) -> io::Result<()> {
    file.write_all(&value.to_le_bytes())
}

pub(crate) fn read_next_u64(reader: &mut impl Read) -> io::Result<u64> {
    let mut bytes = [0; 8];
    reader.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

fn read_u64(file: &mut File, offset: u64) -> io::Result<u64> {
    let mut bytes = [0; 8];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

fn read_record(file: &mut File, offset: u64) -> io::Result<String> {
    file.seek(SeekFrom::Start(offset))?;
    read_next_record(file)
}

pub(crate) fn read_next_record(file: &mut impl Read) -> io::Result<String> {
    let length = read_next_u64(file)?;
    read_record_body(file, length)
}

pub(crate) fn read_record_body(file: &mut impl Read, length: u64) -> io::Result<String> {
    let length = usize::try_from(length).map_err(io::Error::other)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length).map_err(io::Error::other)?;
    bytes.resize(length, 0);
    file.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}
