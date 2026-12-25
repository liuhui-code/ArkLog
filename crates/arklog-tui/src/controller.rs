use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arklog_core::{
    DeviceFaultLogFetchResult, DeviceFaultLogRawEntry, DeviceFaultLogStatus, DeviceLogDevice,
    DeviceLogOutputBatch, DeviceLogRuntime, HdcClient,
};

use crate::background_job::BackgroundJob;
use crate::{
    ArkLogState, CaptureGroup, ConnectionState, DesiredStream, FaultLogState, LogSnapshot,
    StreamAction, StreamState,
};

pub struct ArkLogController {
    state: ArkLogState,
    capture: CaptureGroup,
    executable: String,
    panel_device: Option<String>,
    sessions: HashMap<String, QuerySession>,
    fault_result: Option<DeviceFaultLogFetchResult>,
    selected_fault: usize,
    fault_state: FaultLogState,
    fault_refresh: BackgroundJob<DeviceFaultLogFetchResult>,
    fault_request: Option<(String, u64)>,
    panel_revision: u64,
}

struct QuerySession {
    stream_id: String,
    first_record: u64,
}

impl ArkLogController {
    pub fn discover(executable: impl Into<String>) -> Result<Self, String> {
        let mut controller = Self::new(executable, Vec::new())?;
        let _ = controller.refresh_devices();
        Ok(controller)
    }

    pub fn new(
        executable: impl Into<String>,
        devices: Vec<DeviceLogDevice>,
    ) -> Result<Self, String> {
        let executable = executable.into();
        let runtime = Arc::new(DeviceLogRuntime::new(&executable));
        Self::with_runtime(executable, devices, runtime)
    }

    pub fn with_runtime(
        executable: impl Into<String>,
        devices: Vec<DeviceLogDevice>,
        runtime: Arc<DeviceLogRuntime>,
    ) -> Result<Self, String> {
        let executable = executable.into();
        Ok(Self {
            state: ArkLogState::new().map_err(|error| error.to_string())?,
            capture: CaptureGroup::with_runtime(executable.clone(), devices, runtime),
            executable,
            panel_device: None,
            sessions: HashMap::new(),
            fault_result: None,
            selected_fault: 0,
            fault_state: FaultLogState::Idle,
            fault_refresh: BackgroundJob::new(),
            fault_request: None,
            panel_revision: 0,
        })
    }

    pub fn state(&self) -> &ArkLogState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut ArkLogState {
        &mut self.state
    }

    pub fn devices(&self) -> &[DeviceLogDevice] {
        self.capture.devices()
    }

    pub fn panel_device_id(&self) -> Option<&str> {
        self.panel_device.as_deref()
    }

    pub fn selected_device(&self) -> Option<&DeviceLogDevice> {
        if let Some(id) = self.panel_device_id() {
            return self.devices().iter().find(|device| device.id == id);
        }
        let mut online = self
            .devices()
            .iter()
            .filter(|device| device.status == "online");
        match (online.next(), online.next()) {
            (Some(device), None) => Some(device),
            _ if self.devices().len() == 1 => self.devices().first(),
            _ => None,
        }
    }

    pub fn selected_device_index(&self) -> usize {
        self.selected_device()
            .and_then(|selected| {
                self.devices()
                    .iter()
                    .position(|device| device.id == selected.id)
            })
            .unwrap_or(self.devices().len())
    }

    pub fn connection_state(&self) -> &ConnectionState {
        self.capture.connection()
    }

    pub fn stream_state(&self) -> &StreamState {
        self.capture.state()
    }

    pub fn desired_stream(&self) -> DesiredStream {
        self.capture.desired()
    }

    pub fn request_stream_running(&mut self) {
        self.capture.request_running();
    }

    pub fn request_stream_stopped(&mut self) {
        self.capture.request_stopped();
    }

    pub fn toggle_stream(&mut self) -> Result<bool, String> {
        match self.desired_stream() {
            DesiredStream::Running => self.request_stream_stopped(),
            DesiredStream::Stopped => self.request_stream_running(),
        }
        self.reconcile_stream()
    }

    pub fn pending_stream_action(&self) -> Option<StreamAction> {
        match (self.desired_stream(), self.stream_state()) {
            (
                DesiredStream::Running,
                StreamState::Stopped
                | StreamState::Stopping
                | StreamState::Error { active: false, .. },
            ) => Some(StreamAction::Start),
            (
                DesiredStream::Stopped,
                StreamState::Starting
                | StreamState::Streaming
                | StreamState::Error { active: true, .. },
            ) => Some(StreamAction::Stop),
            _ => None,
        }
    }

    pub fn reconcile_stream(&mut self) -> Result<bool, String> {
        let result = self.capture.reconcile();
        self.update_query_sessions();
        result
    }

    pub fn active_stream_id(&self) -> Option<&str> {
        self.capture.first_stream_id()
    }

    pub fn device_stream_id(&self, device_id: &str) -> Option<&str> {
        self.capture.stream_id(device_id)
    }

    pub fn active_device_count(&self) -> usize {
        self.capture.active_count()
    }

    pub fn is_streaming(&self) -> bool {
        self.active_stream_id().is_some()
            && !(self.stream_state() == &StreamState::Stopping
                && self.desired_stream() == DesiredStream::Running
                && self.capture.has_offline_streams())
    }

    pub fn stream_is_live(&self) -> bool {
        self.stream_state() == &StreamState::Streaming
    }

    pub fn start_stream(&mut self) -> Result<(), String> {
        let result = self.capture.start();
        self.update_query_sessions();
        result?;
        if !self.is_streaming() {
            if let ConnectionState::Error(error) = self.connection_state() {
                return Err(error.clone());
            }
        }
        Ok(())
    }

    pub fn stop_stream(&mut self) -> Result<(), String> {
        let state = &mut self.state;
        self.capture.shutdown(|batch| append_batch(state, batch))
    }

    pub fn request_stop_stream(&mut self) -> Result<(), String> {
        self.capture.stop()
    }

    pub fn pump_log_batches(&mut self) -> Result<(), String> {
        self.pump_log_batches_limited(usize::MAX).map(|_| ())
    }

    pub fn pump_live_log_batches(&mut self) -> Result<usize, String> {
        let started = Instant::now();
        let mut processed = 0;
        while processed < crate::LIVE_BATCH_LIMIT {
            let count = self.pump_log_batches_limited(1)?;
            processed += count;
            if count == 0 || started.elapsed() >= crate::LIVE_WORK_BUDGET {
                break;
            }
        }
        Ok(processed)
    }

    pub fn pump_log_batches_limited(&mut self, max_batches: usize) -> Result<usize, String> {
        let state = &mut self.state;
        self.capture
            .drain(max_batches, |batch| append_batch(state, batch))
    }

    pub fn take_capture_notices(&mut self) -> Vec<String> {
        self.capture.take_notices()
    }

    pub fn poll_capture(&mut self) -> Result<bool, String> {
        let capture = self.capture.tick();
        self.update_query_sessions();
        capture
    }

    pub fn drain_output(
        &mut self,
        retain: bool,
        mut emit: impl FnMut(DeviceLogOutputBatch),
    ) -> Result<usize, String> {
        self.drain_timestamped_output(retain, |batch, _| emit(batch))
    }

    pub fn drain_timestamped_output(
        &mut self,
        retain: bool,
        mut emit: impl FnMut(DeviceLogOutputBatch, Vec<Option<i64>>),
    ) -> Result<usize, String> {
        let state = &mut self.state;
        self.capture
            .drain(1, |batch| emit_batch(state, batch, retain, &mut emit))
    }

    pub fn stop_output(
        &mut self,
        mut emit: impl FnMut(DeviceLogOutputBatch),
    ) -> Result<(), String> {
        self.stop_timestamped_output(|batch, _| emit(batch))
    }

    pub fn stop_timestamped_output(
        &mut self,
        mut emit: impl FnMut(DeviceLogOutputBatch, Vec<Option<i64>>),
    ) -> Result<(), String> {
        let state = &mut self.state;
        self.capture
            .shutdown(|batch| emit_batch(state, batch, false, &mut emit))
    }

    pub fn refresh_devices(&mut self) -> Result<(), String> {
        let previous = self.selected_device().map(|device| device.id.clone());
        self.capture.refresh_now()?;
        self.reset_stale_fault(previous.as_deref());
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.capture.has_offline_streams() && Instant::now() < deadline {
            self.pump_log_batches_limited(crate::LIVE_BATCH_LIMIT)?;
            self.reconcile_stream()?;
            std::thread::sleep(Duration::from_millis(2));
        }
        self.update_query_sessions();
        Ok(())
    }

    pub fn request_device_refresh(&mut self) -> Result<(), String> {
        self.capture.request_refresh()
    }

    pub fn pump_background_tasks(&mut self) -> Result<(), String> {
        self.pump_background_tasks_with_activity().map(|_| ())
    }

    pub fn pump_background_tasks_with_activity(&mut self) -> Result<bool, String> {
        let previous = self.selected_device().map(|device| device.id.clone());
        let drained = if self.capture.is_cleaning_up() {
            self.pump_log_batches_limited(crate::LIVE_BATCH_LIMIT)? > 0
        } else {
            false
        };
        let capture = self.poll_capture();
        self.capture.take_notices();
        self.reset_stale_fault(previous.as_deref());
        let mut changed = drained;
        if let Some(result) = self.fault_refresh.poll() {
            let requested = self.fault_request.take();
            let selected = self.selected_device().map(|device| device.id.as_str());
            if requested.as_ref().is_some_and(|(id, revision)| {
                selected == Some(id.as_str()) && *revision == self.panel_revision
            }) {
                changed = true;
                match result {
                    Ok(result) => self.apply_fault_result(result),
                    Err(error) => {
                        self.fault_state = FaultLogState::Error(error.clone());
                        return Err(error);
                    }
                }
            }
        }
        capture.map(|updated| updated || changed)
    }

    pub fn cycle_panel(&mut self) -> Result<(), String> {
        let next = match self.panel_device_id() {
            Some(current) => self
                .devices()
                .iter()
                .position(|device| device.id == current)
                .and_then(|index| self.devices().get(index + 1)),
            None => self.devices().first(),
        };
        self.set_panel(next.map(|device| device.id.clone()))
    }

    pub fn next_device(&mut self) -> Result<(), String> {
        self.cycle_panel()
    }

    pub fn previous_device(&mut self) -> Result<(), String> {
        let previous = match self.panel_device_id() {
            Some(current) => self
                .devices()
                .iter()
                .position(|device| device.id == current)
                .and_then(|index| index.checked_sub(1))
                .and_then(|index| self.devices().get(index)),
            None => self.devices().last(),
        };
        self.set_panel(previous.map(|device| device.id.clone()))
    }

    fn set_panel(&mut self, panel: Option<String>) -> Result<(), String> {
        if panel != self.panel_device {
            self.state
                .set_device_scope(panel.as_deref())
                .map_err(|error| error.to_string())?;
            self.panel_device = panel;
            self.reset_fault();
        }
        Ok(())
    }

    fn reset_stale_fault(&mut self, previous: Option<&str>) {
        if previous != self.selected_device().map(|device| device.id.as_str()) {
            self.reset_fault();
        }
    }

    fn reset_fault(&mut self) {
        self.panel_revision = self.panel_revision.wrapping_add(1);
        self.fault_result = None;
        self.selected_fault = 0;
        self.fault_state = FaultLogState::Idle;
    }

    pub fn clear(&mut self) -> Result<(), String> {
        self.state.clear().map_err(|error| error.to_string())?;
        self.sessions.clear();
        self.update_query_sessions();
        Ok(())
    }

    fn update_query_sessions(&mut self) {
        for device in self.capture.devices() {
            let Some(stream_id) = self.capture.stream_id(&device.id) else {
                continue;
            };
            let needs_session = self
                .sessions
                .get(&device.id)
                .is_none_or(|session| session.stream_id != stream_id);
            if needs_session {
                self.sessions.insert(
                    device.id.clone(),
                    QuerySession {
                        stream_id: stream_id.to_owned(),
                        first_record: self.state.store.device_raw_count(&device.id),
                    },
                );
            }
        }
    }

    pub(crate) fn query_snapshot(
        &mut self,
        requested: Option<&str>,
        current_stream_only: bool,
    ) -> io::Result<(LogSnapshot, Option<String>)> {
        let devices = self.capture.devices();
        let selected = match (requested, devices) {
            (Some(id), devices) if devices.iter().any(|device| device.id == id) => {
                Some(id.to_owned())
            }
            (Some(id), _) => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Unknown device: {id}"),
                ))
            }
            (None, [device]) => Some(device.id.clone()),
            (None, []) => None,
            (None, devices) => {
                let known = devices
                    .iter()
                    .map(|device| device.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Specify device_id. Available devices: {known}"),
                ));
            }
        };
        let snapshot = match selected.as_deref() {
            Some(id) if current_stream_only => {
                let base = self.state.query_snapshot()?;
                if let Some(session) = self.sessions.get(id) {
                    self.state.store.query_device_snapshot_from(
                        id,
                        session.first_record,
                        format!("{}:{}", base.session_id(), session.stream_id),
                    )?
                } else if devices.len() == 1 && !self.state.store.has_device(id) {
                    base
                } else {
                    self.state.store.query_device_snapshot(id)?
                }
            }
            Some(id) => self.state.store.query_device_snapshot(id)?,
            None => self.state.query_snapshot()?,
        };
        Ok((snapshot, selected))
    }

    pub fn fault_state(&self) -> &FaultLogState {
        &self.fault_state
    }

    pub fn refresh_fault_logs(&mut self) -> Result<(), String> {
        let device_id = self
            .selected_device()
            .ok_or_else(|| "No devices".to_string())?
            .id
            .clone();
        let result = match HdcClient::new(&self.executable).list_fault_logs(&device_id) {
            Ok(result) => result,
            Err(error) => {
                self.fault_state = FaultLogState::Error(error.clone());
                return Err(error);
            }
        };
        self.apply_fault_result(result);
        Ok(())
    }

    pub fn request_fault_log_refresh(&mut self) -> Result<(), String> {
        if self.fault_refresh.is_running() {
            return Ok(());
        }
        let device_id = self
            .selected_device()
            .ok_or_else(|| "Switch to a device with Ctrl+D for Fault Log".to_string())?
            .id
            .clone();
        let executable = self.executable.clone();
        self.fault_refresh
            .start(move || HdcClient::new(executable).list_fault_logs(&device_id))?;
        self.fault_request = Some((
            self.selected_device()
                .expect("device existed when refresh started")
                .id
                .clone(),
            self.panel_revision,
        ));
        self.fault_state = FaultLogState::Refreshing;
        Ok(())
    }

    pub fn fault_result(&self) -> Option<&DeviceFaultLogFetchResult> {
        self.fault_result.as_ref()
    }

    pub fn selected_fault(&self) -> usize {
        self.selected_fault
    }

    pub fn selected_fault_entry(&self) -> Option<&DeviceFaultLogRawEntry> {
        self.fault_result.as_ref()?.entries.get(self.selected_fault)
    }

    fn apply_fault_result(&mut self, result: DeviceFaultLogFetchResult) {
        self.selected_fault = 0;
        self.fault_state = match result.status {
            DeviceFaultLogStatus::Ready | DeviceFaultLogStatus::Empty => FaultLogState::Ready,
            DeviceFaultLogStatus::Unavailable
            | DeviceFaultLogStatus::Unauthorized
            | DeviceFaultLogStatus::Error => FaultLogState::Error(result.message.clone()),
        };
        self.fault_result = Some(result);
    }

    pub fn next_fault(&mut self) {
        let count = self
            .fault_result
            .as_ref()
            .map_or(0, |result| result.entries.len());
        if count > 0 {
            self.selected_fault = (self.selected_fault + 1) % count;
        }
    }

    pub fn previous_fault(&mut self) {
        let count = self
            .fault_result
            .as_ref()
            .map_or(0, |result| result.entries.len());
        if count > 0 {
            self.selected_fault = if self.selected_fault == 0 {
                count - 1
            } else {
                self.selected_fault - 1
            };
        }
    }
}

fn append_batch(state: &mut ArkLogState, batch: DeviceLogOutputBatch) -> Result<(), String> {
    state
        .store
        .append_device_lines(&batch.device_id, batch.lines)
        .map_err(|error| error.to_string())
}

fn emit_batch(
    state: &mut ArkLogState,
    batch: DeviceLogOutputBatch,
    retain: bool,
    emit: &mut impl FnMut(DeviceLogOutputBatch, Vec<Option<i64>>),
) -> Result<(), String> {
    let mut timestamps = Vec::with_capacity(batch.lines.len());
    state
        .store
        .ingest_device_lines(&batch.device_id, &batch.lines, retain, |timestamp| {
            timestamps.push(timestamp);
        })
        .map_err(|error| error.to_string())?;
    emit(batch, timestamps);
    Ok(())
}
