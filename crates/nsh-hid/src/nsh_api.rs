//! Native Shell (`nshm`) bindings exposing `Hid`, `HidDevice`, and `HidWatcher` to TSX.

#![forbid(unsafe_code)]

use hid_device::{
    DeadzoneConfig, DecodedReport, FieldValueInput, GamepadState, HidDeviceHandle, HidDeviceInfo, HidError,
    HidHotplugEvent, HidReportDescriptor, HidWatcher as CoreHidWatcher, HidWatcherOptions, ReportKind,
    RumbleCommand, UsageLookup,
};
use nsh_core::element::{JsError, System, class, module};

const DEFAULT_READ_MAX_LENGTH: usize = 64;

/// Authorizes host OS HID operations against NSH capabilities.
///
/// Permits unrestricted standalone sessions and apps declaring `"application": true`.
pub fn authorize_hid_access(sys: &System, operation: &str) -> Result<(), HidError> {
    if sys.access.is_unrestricted() || sys.access.allows_application() {
        return Ok(());
    }
    Err(HidError::AccessDenied {
        message: format!(
            "nsh-hid.{operation}() is not granted: add `\"application\": true` to capabilities in nsh.json"
        ),
        capability: "application".to_owned(),
        target: operation.to_owned(),
    })
}

/// USB HID Report Descriptor parser, report codec, usage table lookup, gamepad normalizer,
/// and host HID device discovery module exposed under `"nsh-hid"`.
#[module]
#[derive(Default)]
#[non_exhaustive]
pub struct Hid;

#[module]
impl Hid {
    /// Parses a raw binary USB HID 1.11 Report Descriptor (no OS capabilities required).
    pub fn parse_descriptor(bytes: Vec<u8>) -> Result<HidReportDescriptor, JsError> {
        hid_device::parse_report_descriptor(&bytes).map_err(Into::into)
    }

    /// Parses a hexadecimal-encoded USB HID 1.11 Report Descriptor (no OS capabilities required).
    pub fn parse_descriptor_hex(hex: String) -> Result<HidReportDescriptor, JsError> {
        hid_device::parse_report_descriptor_hex(&hex).map_err(Into::into)
    }

    /// Decodes raw HID report wire bytes according to a parsed descriptor (no OS capabilities required).
    pub fn decode_report(
        descriptor: HidReportDescriptor,
        report_kind: ReportKind,
        report_bytes: Vec<u8>,
    ) -> Result<DecodedReport, JsError> {
        hid_device::decode_report(&descriptor, report_kind, &report_bytes).map_err(Into::into)
    }

    /// Encodes field values into bit-exact HID report wire bytes (no OS capabilities required).
    pub fn encode_report(
        descriptor: HidReportDescriptor,
        report_kind: ReportKind,
        report_id: u16,
        field_values: Vec<FieldValueInput>,
    ) -> Result<Vec<u8>, JsError> {
        hid_device::encode_report(&descriptor, report_kind, report_id, &field_values).map_err(Into::into)
    }

    /// Resolves a 16-bit HID Usage Page ID to its standard display name (no OS capabilities required).
    pub fn usage_page_name(page: u16) -> String {
        hid_device::usage_page_name(page)
    }

    /// Resolves a `(usagePage, usage)` pair to its standard display name (no OS capabilities required).
    pub fn usage_name(page: u16, usage: u16) -> String {
        hid_device::usage_name(page, usage)
    }

    /// Resolves both usage page and usage names into a structured object (no OS capabilities required).
    pub fn lookup_usage(page: u16, usage: u16) -> UsageLookup {
        hid_device::lookup_usage(page, usage)
    }

    /// Decodes a Gamepad/Joystick Input report into normalized stick, trigger, hat, and button state
    /// with optional radial or axial deadzone filtering (no OS capabilities required).
    pub fn decode_gamepad(
        descriptor: HidReportDescriptor,
        report_bytes: Vec<u8>,
        deadzone: Option<DeadzoneConfig>,
    ) -> Result<GamepadState, JsError> {
        hid_device::decode_gamepad_state(&descriptor, &report_bytes, deadzone).map_err(Into::into)
    }

    /// Computes hotplug `attached` / `detached` transitions between two device snapshots
    /// (no OS capabilities required).
    pub fn diff_snapshots(previous: Vec<HidDeviceInfo>, current: Vec<HidDeviceInfo>) -> Vec<HidHotplugEvent> {
        hid_device::diff_device_snapshots(&previous, &current)
    }

    /// Enumerates all HID devices currently connected to the host (requires `capabilities.application`).
    pub fn list_devices(sys: System) -> Result<Vec<HidDeviceInfo>, JsError> {
        authorize_hid_access(&sys, "listDevices")?;
        hid_device::list_devices().map_err(Into::into)
    }

    /// Triggers dual-motor rumble on a host HID/evdev device path (requires `capabilities.application`).
    pub fn rumble(path: String, command: RumbleCommand, sys: System) -> Result<(), JsError> {
        authorize_hid_access(&sys, "rumble")?;
        hid_device::send_rumble(&path, command).map_err(Into::into)
    }
}

/// Open host HID device handle supporting descriptor reads, Input/Output/Feature report I/O, and rumble.
#[class]
pub struct HidDevice {
    inner: HidDeviceHandle,
}

#[class]
impl HidDevice {
    /// Opens a host HID device by its enumerated platform path (requires `capabilities.application`).
    pub fn open(path: String, sys: System) -> Result<Self, JsError> {
        authorize_hid_access(&sys, "HidDevice.open")?;
        let inner = hid_device::open_device(&path)?;
        Ok(Self { inner })
    }

    /// Platform path of this HID device.
    #[getter]
    pub fn path(&self) -> String {
        self.inner.path().to_owned()
    }

    /// Whether this HID device handle is currently open.
    #[getter]
    pub fn is_open(&self) -> bool {
        self.inner.is_open()
    }

    /// Returns normalized metadata for this open HID device.
    pub fn info(&self) -> Result<HidDeviceInfo, JsError> {
        self.inner.info().map_err(Into::into)
    }

    /// Reads the raw binary HID Report Descriptor bytes from this device.
    pub fn report_descriptor_bytes(&self) -> Result<Vec<u8>, JsError> {
        self.inner.report_descriptor_bytes().map_err(Into::into)
    }

    /// Reads and parses the HID Report Descriptor of this device.
    pub fn report_descriptor(&self) -> Result<HidReportDescriptor, JsError> {
        let bytes = self.inner.report_descriptor_bytes()?;
        hid_device::parse_report_descriptor(&bytes).map_err(Into::into)
    }

    /// Reads an Input report from the device with optional timeout (ms) and max byte length.
    pub fn read_report(&self, timeout_ms: Option<u32>, max_length: Option<u32>) -> Result<Vec<u8>, JsError> {
        let max_len = max_length.map_or(DEFAULT_READ_MAX_LENGTH, |n| n as usize);
        self.inner.read_report(timeout_ms, max_len).map_err(Into::into)
    }

    /// Writes an Output report to the device and returns the number of bytes written.
    pub fn write_report(&self, data: Vec<u8>) -> Result<u32, JsError> {
        self.inner.write_report(&data).map_err(Into::into)
    }

    /// Sends a Feature report to the device and returns the number of bytes written.
    pub fn send_feature_report(&self, data: Vec<u8>) -> Result<u32, JsError> {
        self.inner.send_feature_report(&data).map_err(Into::into)
    }

    /// Requests a Feature report with the given `reportId` (`0..=255`) and `length`.
    pub fn get_feature_report(&self, report_id: u16, length: u32) -> Result<Vec<u8>, JsError> {
        let id = u8::try_from(report_id).map_err(|_| {
            HidError::InvalidArgument(format!("reportId {report_id} is out of valid HID byte range 0..=255"))
        })?;
        self.inner
            .get_feature_report(id, length as usize)
            .map_err(Into::into)
    }

    /// Sends a dual-motor force-feedback rumble command to this device when supported.
    pub fn rumble(&self, command: RumbleCommand) -> Result<(), JsError> {
        self.inner.rumble(command).map_err(Into::into)
    }

    /// Closes this HID device handle cleanly (idempotent).
    pub fn close(&mut self) -> Result<(), JsError> {
        self.inner.close().map_err(Into::into)
    }
}

/// Background HID hotplug watcher emitting `attached` and `detached` events via snapshot diffing.
#[class]
pub struct HidWatcher {
    inner: CoreHidWatcher,
}

#[class]
impl HidWatcher {
    /// Starts a background HID hotplug watcher (requires `capabilities.application`).
    pub fn start(options: Option<HidWatcherOptions>, sys: System) -> Result<Self, JsError> {
        authorize_hid_access(&sys, "HidWatcher.start")?;
        let inner = CoreHidWatcher::start(options.unwrap_or_default())?;
        Ok(Self { inner })
    }

    /// Whether the background watcher thread is currently active.
    #[getter]
    pub fn is_running(&self) -> bool {
        self.inner.is_running()
    }

    /// Drains and returns all queued hotplug events since the previous poll.
    pub fn poll_events(&self) -> Vec<HidHotplugEvent> {
        self.inner.poll_events()
    }

    /// Returns the count of queue-overflow deferred hotplug transitions since the previous check.
    pub fn take_dropped_events(&self) -> u32 {
        u32::try_from(self.inner.take_dropped_events()).unwrap_or(u32::MAX)
    }

    /// Returns the most recent HID device snapshot observed by the watcher.
    pub fn snapshot(&self) -> Vec<HidDeviceInfo> {
        self.inner.latest_snapshot()
    }

    /// Stops the background watcher thread cleanly (idempotent).
    pub fn stop(&mut self) {
        self.inner.stop();
    }
}
