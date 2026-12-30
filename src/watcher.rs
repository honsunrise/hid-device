//! Cross-platform snapshot-diff HID hotplug watcher.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::backend;
use crate::error::Result;
use crate::types::{HidDeviceInfo, HidHotplugEvent, HidHotplugKind, HidWatcherOptions};

const DEFAULT_POLL_INTERVAL_MS: u32 = 500;
const MIN_POLL_INTERVAL_MS: u32 = 50;
const MAX_POLL_INTERVAL_MS: u32 = 60_000;
const MAX_QUEUED_EVENTS: usize = 1_024;

/// Computes deterministic [`HidHotplugEvent`] transitions between two HID device snapshots.
///
/// Devices are keyed by `path`. If a path disappears, a [`HidHotplugKind::Detached`] event is
/// emitted. If a new path appears, a [`HidHotplugKind::Attached`] event is emitted. If the same
/// path changes identity (`vendor_id`, `product_id`, or `serial_number`), both a `Detached`
/// event for the old device and an `Attached` event for the new device are emitted.
pub fn diff_device_snapshots(previous: &[HidDeviceInfo], current: &[HidDeviceInfo]) -> Vec<HidHotplugEvent> {
    let prev_map: BTreeMap<&str, &HidDeviceInfo> = previous.iter().map(|d| (d.path.as_str(), d)).collect();
    let curr_map: BTreeMap<&str, &HidDeviceInfo> = current.iter().map(|d| (d.path.as_str(), d)).collect();

    let mut events = Vec::new();

    for (&path, &old_dev) in &prev_map {
        match curr_map.get(path) {
            None => events.push(HidHotplugEvent {
                kind: HidHotplugKind::Detached,
                device: old_dev.clone(),
            }),
            Some(&new_dev) if device_identity_changed(old_dev, new_dev) => {
                events.push(HidHotplugEvent {
                    kind: HidHotplugKind::Detached,
                    device: old_dev.clone(),
                });
                events.push(HidHotplugEvent {
                    kind: HidHotplugKind::Attached,
                    device: new_dev.clone(),
                });
            },
            Some(_) => {},
        }
    }

    for (&path, &new_dev) in &curr_map {
        if !prev_map.contains_key(path) {
            events.push(HidHotplugEvent {
                kind: HidHotplugKind::Attached,
                device: new_dev.clone(),
            });
        }
    }

    events
}

fn device_identity_changed(old_dev: &HidDeviceInfo, new_dev: &HidDeviceInfo) -> bool {
    old_dev.vendor_id != new_dev.vendor_id
        || old_dev.product_id != new_dev.product_id
        || old_dev.serial_number != new_dev.serial_number
}

struct WatcherShared {
    running: bool,
    emitted_snapshot: Vec<HidDeviceInfo>,
    snapshot: Vec<HidDeviceInfo>,
    events: Vec<HidHotplugEvent>,
    dropped_events: u64,
}

/// Background HID hotplug watcher emitting `Attached` / `Detached` events via snapshot diffing.
pub struct HidWatcher {
    state: Arc<(Mutex<WatcherShared>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl HidWatcher {
    /// Starts a background HID hotplug watcher with an initial device snapshot.
    pub fn start(options: HidWatcherOptions) -> Result<Self> {
        let interval_ms = options
            .poll_interval_ms
            .unwrap_or(DEFAULT_POLL_INTERVAL_MS)
            .clamp(MIN_POLL_INTERVAL_MS, MAX_POLL_INTERVAL_MS);
        let interval = Duration::from_millis(u64::from(interval_ms));
        let initial = backend::list_devices().unwrap_or_default();

        let state = Arc::new((
            Mutex::new(WatcherShared {
                running: true,
                emitted_snapshot: initial.clone(),
                snapshot: initial,
                events: Vec::new(),
                dropped_events: 0,
            }),
            Condvar::new(),
        ));

        let thread_state = Arc::clone(&state);
        let handle = thread::Builder::new()
            .name("hid-device-watcher".to_owned())
            .spawn(move || watcher_loop(thread_state, interval))?;

        Ok(Self {
            state,
            handle: Some(handle),
        })
    }

    /// Returns whether the background watcher thread is currently running.
    pub fn is_running(&self) -> bool {
        let (lock, _) = &*self.state;
        let guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.running
    }

    /// Drains and returns all queued hotplug events since the previous call.
    pub fn poll_events(&self) -> Vec<HidHotplugEvent> {
        let (lock, _) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut guard.events)
    }

    /// Returns the number of queued-overflow events deferred since the previous check and resets it.
    ///
    /// When non-zero, callers maintaining incremental state from [`Self::poll_events`] should
    /// resynchronize using [`Self::latest_snapshot`].
    pub fn take_dropped_events(&self) -> u64 {
        let (lock, _) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut guard.dropped_events)
    }

    /// Returns the most recent enumerated HID device snapshot observed by the watcher.
    pub fn latest_snapshot(&self) -> Vec<HidDeviceInfo> {
        let (lock, _) = &*self.state;
        let guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.snapshot.clone()
    }

    /// Stops the background watcher thread cleanly (idempotent).
    pub fn stop(&mut self) {
        {
            let (lock, cvar) = &*self.state;
            let mut guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.running = false;
            cvar.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for HidWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn watcher_loop(state: Arc<(Mutex<WatcherShared>, Condvar)>, interval: Duration) {
    let (lock, cvar) = &*state;
    loop {
        let mut guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.running {
            return;
        }
        let (next_guard, _) = cvar
            .wait_timeout_while(guard, interval, |s| s.running)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard = next_guard;
        if !guard.running {
            return;
        }
        let prev = guard.emitted_snapshot.clone();
        drop(guard);

        let Ok(current) = backend::list_devices() else {
            continue;
        };
        let diff = diff_device_snapshots(&prev, &current);

        let mut guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.running {
            return;
        }
        guard.snapshot = current.clone();
        if !diff.is_empty() {
            let remaining = MAX_QUEUED_EVENTS.saturating_sub(guard.events.len());
            if diff.len() <= remaining {
                guard.events.extend(diff);
                guard.emitted_snapshot = current;
            } else {
                // Keep `emitted_snapshot` at the last fully delivered state so the next poll
                // after draining automatically reconciles the net transitions, and record overflow.
                guard.dropped_events = guard.dropped_events.saturating_add(diff.len() as u64);
            }
        }
    }
}
