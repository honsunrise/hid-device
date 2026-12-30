//! Native Shell (`nshm`) USB HID Report Descriptor parser, device I/O, hotplug watcher, and
//! Gamepad module backed by [`hid_device`].
//!
//! Pure descriptor parsing, report decoding/encoding, usage lookup, and gamepad normalization
//! require no OS capabilities. Host device enumeration, device open/I/O, hotplug watching, and
//! rumble enforce `capabilities.application`.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

#[cfg(feature = "nsh")]
pub mod nsh_api;

pub use hid_device::{
    CollectionKind, DeadzoneConfig, DeadzoneMode, DecodedFieldValue, DecodedReport, FieldValueInput,
    GamepadState, HatDirection, HidBusType, HidCollection, HidDeviceHandle, HidDeviceInfo, HidError,
    HidField, HidHotplugEvent, HidHotplugKind, HidItemFlags, HidReportDescriptor, HidReportLayout,
    HidWatcher as CoreHidWatcher, HidWatcherOptions, ReportKind, Result, RumbleCommand, UsageLookup,
    apply_stick_deadzone, decode_gamepad_state, decode_hex, decode_report, diff_device_snapshots, encode_hex,
    encode_report, list_devices, lookup_usage, open_device, parse_report_descriptor,
    parse_report_descriptor_hex, send_rumble, usage_name, usage_page_name,
};
#[cfg(feature = "nsh")]
pub use nsh_api::{Hid, HidDevice, HidWatcher, authorize_hid_access};

/// Native Shell (`nshm`) entry point exporting `Hid`, `HidDevice`, and `HidWatcher` under `"nsh-hid"`.
#[cfg(feature = "nsh")]
#[nsh_core::element::native_module("nsh-hid")]
fn native(registry: &mut nsh_core::element::Registry) {
    registry
        .module::<nsh_api::Hid>()
        .class::<nsh_api::HidDevice>()
        .class::<nsh_api::HidWatcher>();
}
