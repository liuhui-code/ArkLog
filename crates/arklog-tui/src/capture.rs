use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arklog_core::{
    DeviceLogDevice, DeviceLogOutputBatch, DeviceLogRuntime, HdcClient, LogBatchSink,
};

use crate::{background_job::BackgroundJob, ConnectionState, DesiredStream, StreamState};

const QUEUE_BATCHES: usize = 8;
const RETRY_DELAYS_MS: [u64; 5] = [500, 1000, 2000, 4000, 5000];

struct BatchSink(SyncSender<DeviceLogOutputBatch>);

impl LogBatchSink for BatchSink {
    fn deliver(&self, batch: DeviceLogOutputBatch) {
        let _ = self.0.send(batch);
    }
}

struct Lane {
    receiver: Receiver<DeviceLogOutputBatch>,
    id: String,
    cleanup: BackgroundJob<()>,
    reader_closed: bool,
    cleanup_complete: bool,
}

struct Target {
    device_id: String,
    online: bool,
    lane: Option<Lane>,
    retry_at: Option<Instant>,
    failures: usize,
    error: Option<String>,
}

impl Target {
    fn new(device_id: String) -> Self {
        Self {
            device_id,
            online: false,
            lane: None,
            retry_at: None,
            failures: 0,
            error: None,
        }
    }

    fn record_failure(&mut self, now: Instant, error: String) {
        self.error = Some(error);
        self.failures += 1;
        let index = (self.failures - 1).min(RETRY_DELAYS_MS.len() - 1);
        self.retry_at = Some(now + Duration::from_millis(RETRY_DELAYS_MS[index]));
    }

    fn clear_retry(&mut self) {
        self.error = None;
        self.failures = 0;
        self.retry_at = None;
    }
}

pub struct CaptureGroup {
    executable: String,
    runtime: Arc<DeviceLogRuntime>,
    devices: Vec<DeviceLogDevice>,
    targets: Vec<Target>,
    desired: DesiredStream,
    connection: ConnectionState,
    state: StreamState,
    refresh: BackgroundJob<Vec<DeviceLogDevice>>,
    refresh_at: Option<Instant>,
    labels: BackgroundJob<(String, Option<String>)>,
    label_attempts: HashSet<String>,
    notices: Vec<String>,
    next_target: usize,
}

impl CaptureGroup {
    pub fn new(executable: impl Into<String>, devices: Vec<DeviceLogDevice>) -> Self {
        let executable = executable.into();
        let runtime = Arc::new(DeviceLogRuntime::new(&executable));
        Self::with_runtime(executable, devices, runtime)
    }

    pub fn with_runtime(
        executable: String,
        devices: Vec<DeviceLogDevice>,
        runtime: Arc<DeviceLogRuntime>,
    ) -> Self {
        let mut group = Self {
            executable,
            runtime,
            devices: Vec::new(),
            targets: Vec::new(),
            desired: DesiredStream::Stopped,
            connection: ConnectionState::NoDevices,
            state: StreamState::Stopped,
            refresh: BackgroundJob::new(),
            refresh_at: None,
            labels: BackgroundJob::new(),
            label_attempts: HashSet::new(),
            notices: Vec::new(),
            next_target: 0,
        };
        group.apply_devices(devices);
        group
    }

    pub(crate) fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    pub fn devices(&self) -> &[DeviceLogDevice] {
        &self.devices
    }

    pub fn desired(&self) -> DesiredStream {
        self.desired
    }

    pub fn connection(&self) -> &ConnectionState {
        &self.connection
    }

    pub fn state(&self) -> &StreamState {
        &self.state
    }

    pub fn active_count(&self) -> usize {
        self.targets
            .iter()
            .filter(|target| {
                target
                    .lane
                    .as_ref()
                    .is_some_and(|lane| !lane.cleanup.is_running() && !lane.cleanup_complete)
            })
            .count()
    }

    pub fn stream_id(&self, device_id: &str) -> Option<&str> {
        self.targets
            .iter()
            .find(|target| target.device_id == device_id)?
            .lane
            .as_ref()
            .map(|lane| lane.id.as_str())
    }

    pub(crate) fn is_cleaning_up(&self) -> bool {
        self.targets.iter().any(|target| {
            target
                .lane
                .as_ref()
                .is_some_and(|lane| lane.cleanup.is_running() || lane.cleanup_complete)
        })
    }

    pub(crate) fn has_offline_streams(&self) -> bool {
        self.targets
            .iter()
            .any(|target| !target.online && target.lane.is_some())
    }

    pub fn first_stream_id(&self) -> Option<&str> {
        self.targets
            .iter()
            .find_map(|target| target.lane.as_ref().map(|lane| lane.id.as_str()))
    }

    pub fn request_running(&mut self) {
        self.desired = DesiredStream::Running;
        if self.refresh_at.is_none() {
            self.refresh_at = Some(Instant::now() + self.refresh_interval());
        }
    }

    pub fn start(&mut self) -> Result<(), String> {
        self.request_running();
        self.reconcile().map(|_| ())
    }

    pub fn request_stopped(&mut self) {
        self.desired = DesiredStream::Stopped;
        self.refresh_at = None;
        for target in &mut self.targets {
            target.clear_retry();
        }
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.request_stopped();
        self.reconcile().map(|_| ())
    }

    pub fn refresh_now(&mut self) -> Result<(), String> {
        if self.refresh.is_running() {
            return Ok(());
        }
        let result = HdcClient::new(&self.executable).list_device_statuses();
        self.apply_refresh(result)?;
        self.reconcile().map(|_| ())
    }

    pub fn request_refresh(&mut self) -> Result<(), String> {
        if self.refresh.is_running() {
            return Ok(());
        }
        let executable = self.executable.clone();
        self.refresh
            .start(move || HdcClient::new(executable).list_device_statuses())?;
        self.connection = ConnectionState::Refreshing;
        Ok(())
    }

    pub fn tick(&mut self) -> Result<bool, String> {
        let mut changed = false;
        let mut failure = None;
        self.notices.clear();
        if let Some(result) = self.refresh.poll() {
            changed = true;
            if let Err(error) = self.apply_refresh(result) {
                self.notices.push(error);
            }
        }
        match self.reconcile() {
            Ok(updated) => changed |= updated,
            Err(error) => {
                failure.get_or_insert(error);
            }
        }
        if self.refresh_at.is_some_and(|at| Instant::now() >= at) && !self.refresh.is_running() {
            self.request_refresh()?;
            changed = true;
        }
        changed |= self.resolve_labels()?;
        failure.map_or(Ok(changed), Err)
    }

    pub fn reconcile(&mut self) -> Result<bool, String> {
        let now = Instant::now();
        let mut changed = false;
        let mut diagnostic = None;
        let mut process_exited = false;
        let mut process_started = false;

        for target in &mut self.targets {
            let should_run = self.desired == DesiredStream::Running && target.online;
            if let Some(lane) = target.lane.as_mut() {
                if let Some(result) = lane.cleanup.poll() {
                    changed = true;
                    lane.cleanup_complete = !self.runtime.has_stream(&lane.id);
                    if let Err(error) = result {
                        lane.cleanup_complete |= lane.reader_closed;
                        diagnostic.get_or_insert_with(|| format!("{}: {error}", target.device_id));
                        target.error = Some(error);
                    }
                }
                if lane.cleanup_complete {
                    if lane.reader_closed {
                        target.lane = None;
                        changed = true;
                    }
                    continue;
                }
                if lane.cleanup.is_running() {
                    continue;
                }
                let exit = match self.runtime.finished_stream_status(&lane.id) {
                    Ok(exit) => exit,
                    Err(error) => {
                        if !self.runtime.has_stream(&lane.id) {
                            lane.cleanup_complete = true;
                        }
                        diagnostic.get_or_insert_with(|| format!("{}: {error}", target.device_id));
                        target.record_failure(now, error);
                        changed = true;
                        continue;
                    }
                };
                if !should_run || exit.is_some() {
                    let stream_id = lane.id.clone();
                    let runtime = Arc::clone(&self.runtime);
                    lane.cleanup
                        .start(move || runtime.stop_stream(&stream_id))?;
                    changed = true;
                    if let Some(exit) = exit.filter(|_| should_run) {
                        let reason = exit.code.map_or_else(
                            || "HDC HiLog exited unexpectedly without an exit code".into(),
                            |code| format!("HDC HiLog exited unexpectedly with code {code}"),
                        );
                        self.notices.push(format!("{}: {reason}", target.device_id));
                        target.record_failure(now, reason);
                        process_exited = true;
                    }
                }
                continue;
            }
            if !should_run
                || self.refresh.is_running()
                || target.retry_at.is_some_and(|at| at > now)
            {
                continue;
            }
            let (sender, receiver) = mpsc::sync_channel(QUEUE_BATCHES);
            match self
                .runtime
                .start_stream(&target.device_id, Arc::new(BatchSink(sender)))
            {
                Ok(stream) => {
                    target.lane = Some(Lane {
                        receiver,
                        id: stream.stream_id,
                        cleanup: BackgroundJob::new(),
                        reader_closed: false,
                        cleanup_complete: false,
                    });
                    target.clear_retry();
                    process_started = true;
                    if matches!(self.connection, ConnectionState::Error(_)) {
                        self.connection = ConnectionState::Ready;
                    }
                    changed = true;
                }
                Err(error) => {
                    diagnostic.get_or_insert_with(|| format!("{}: {error}", target.device_id));
                    target.record_failure(now, error);
                }
            }
        }

        if process_exited && self.desired == DesiredStream::Running {
            self.refresh_at = Some(now);
        } else if process_started && !self.refresh.is_running() {
            self.refresh_at = Some(now + self.refresh_interval());
        }
        let old_state = self.state.clone();
        self.update_state();
        diagnostic.map_or(Ok(changed || self.state != old_state), Err)
    }

    pub fn drain(
        &mut self,
        max_batches: usize,
        mut consume: impl FnMut(DeviceLogOutputBatch) -> Result<(), String>,
    ) -> Result<usize, String> {
        if self.targets.is_empty() {
            return Ok(0);
        }
        let mut delivered = 0;
        let mut empty = 0;
        while delivered < max_batches && empty < self.targets.len() {
            let index = self.next_target;
            self.next_target = (index + 1) % self.targets.len();
            let target = &mut self.targets[index];
            let Some(lane) = target.lane.as_mut() else {
                empty += 1;
                continue;
            };
            match lane.receiver.try_recv() {
                Ok(batch) if batch.stream_id == lane.id && batch.device_id == target.device_id => {
                    consume(batch)?;
                    delivered += 1;
                    empty = 0;
                }
                Ok(_) | Err(TryRecvError::Empty) => empty += 1,
                Err(TryRecvError::Disconnected) => {
                    lane.reader_closed = true;
                    empty += 1;
                }
            }
        }
        Ok(delivered)
    }

    pub fn shutdown(
        &mut self,
        mut consume: impl FnMut(DeviceLogOutputBatch) -> Result<(), String>,
    ) -> Result<(), String> {
        self.request_stopped();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut failure = None;
        while self.first_stream_id().is_some() {
            if let Err(error) = self.reconcile() {
                failure.get_or_insert(error);
            }
            if let Err(error) = self.drain(QUEUE_BATCHES, &mut consume) {
                failure.get_or_insert(error);
            }
            if Instant::now() >= deadline {
                self.close_receivers();
                return Err(failure.unwrap_or_else(|| "Timed out stopping HDC streams".into()));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        failure.map_or(Ok(()), Err)
    }

    fn apply_refresh(
        &mut self,
        result: Result<Vec<DeviceLogDevice>, String>,
    ) -> Result<(), String> {
        let result = match result {
            Ok(devices) => {
                self.apply_devices(devices);
                Ok(())
            }
            Err(error) => {
                self.connection = ConnectionState::Error(error.clone());
                Err(error)
            }
        };
        self.refresh_at = (self.desired == DesiredStream::Running)
            .then(|| Instant::now() + self.refresh_interval());
        result
    }

    fn apply_devices(&mut self, devices: Vec<DeviceLogDevice>) {
        let mut index = HashMap::with_capacity(devices.len());
        for (position, device) in devices.iter().enumerate() {
            index.entry(device.id.clone()).or_insert(position);
        }
        let mut ordered = std::mem::take(&mut self.devices);
        for old in &mut ordered {
            if let Some(position) = index.remove(&old.id) {
                let mut device = devices[position].clone();
                if device.label == device.id {
                    device.label.clone_from(&old.label);
                }
                *old = device;
            } else {
                old.status = "offline".into();
            }
        }
        for (position, device) in devices.into_iter().enumerate() {
            if index.get(&device.id) == Some(&position) {
                ordered.push(device);
            }
        }
        let devices = ordered;
        for device in &devices {
            let index = self
                .targets
                .iter()
                .position(|target| target.device_id == device.id);
            let target = match index {
                Some(index) => &mut self.targets[index],
                None => {
                    self.targets.push(Target::new(device.id.clone()));
                    self.targets.last_mut().expect("target was just inserted")
                }
            };
            let online = device.status == "online";
            if target.online != online {
                if online {
                    target.clear_retry();
                } else {
                    self.label_attempts.remove(&device.id);
                }
            }
            target.online = online;
        }
        self.connection = if self.targets.iter().any(|target| target.online) {
            ConnectionState::Ready
        } else {
            ConnectionState::NoDevices
        };
        self.devices = devices;
    }

    fn refresh_interval(&self) -> Duration {
        Duration::from_secs(if self.active_count() > 0 { 5 } else { 1 })
    }

    fn resolve_labels(&mut self) -> Result<bool, String> {
        let mut changed = false;
        if let Some(Ok((id, Some(label)))) = self.labels.poll() {
            if let Some(device) = self.devices.iter_mut().find(|device| device.id == id) {
                changed = device.label != label;
                device.label = label;
            }
        }
        if !self.labels.is_running() {
            let next = self.devices.iter().find(|device| {
                device.status == "online"
                    && device.label == device.id
                    && !self.label_attempts.contains(&device.id)
            });
            if let Some(device) = next {
                let id = device.id.clone();
                self.label_attempts.insert(id.clone());
                let executable = self.executable.clone();
                self.labels.start(move || {
                    let label = HdcClient::new(executable).device_display_label(&id);
                    Ok((id, label))
                })?;
            }
        }
        Ok(changed)
    }

    fn update_state(&mut self) {
        let has_stream = self.first_stream_id().is_some();
        let error = self.targets.iter().find_map(|target| target.error.as_ref());
        self.state = match (self.desired, self.active_count(), has_stream, error) {
            (DesiredStream::Stopped, _, true, _) => StreamState::Stopping,
            (DesiredStream::Running, active, _, _) if active > 0 => StreamState::Streaming,
            (_, _, active, Some(message)) => StreamState::Error {
                message: message.clone(),
                active,
            },
            (_, _, true, None) => StreamState::Stopping,
            (DesiredStream::Running, _, false, None)
                if self.targets.iter().any(|target| target.online) =>
            {
                StreamState::Starting
            }
            _ => StreamState::Stopped,
        };
    }

    fn close_receivers(&mut self) {
        for target in &mut self.targets {
            target.lane = None;
        }
    }
}

impl Drop for CaptureGroup {
    fn drop(&mut self) {
        // Readers can be blocked publishing their final batch. Release their queues
        // before DeviceLogRuntime (or a cleanup job) joins the readers.
        self.close_receivers();
    }
}
