//! Pure-Rust USB HID 1.11 Report Descriptor parser, bit-exact report codec, cross-platform HID
//! device enumeration & I/O, hotplug watcher, and Gamepad abstraction.
//!
//! `hid-device` has zero `nsh-core` dependency by default and zero compile-time C library
//! dependencies (`libudev` / `libhidapi`). Enable the optional `nsh` feature to derive Native
//! Shell `JsObject` / `PropEnum` bindings on data types.

#![deny(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod backend;
pub mod descriptor;
pub mod error;
pub mod gamepad;
pub mod types;
pub mod usage;
pub mod watcher;

pub use backend::{HidDeviceHandle, list_devices, open_device, send_rumble};
pub use descriptor::{
    CollectionKind, DecodedFieldValue, DecodedReport, FieldValueInput, HidCollection, HidField, HidItemFlags,
    HidReportDescriptor, HidReportLayout, ReportKind, decode_report, encode_report, parse_report_descriptor,
    parse_report_descriptor_hex,
};
pub use error::{HidError, Result};
pub use gamepad::{
    DeadzoneConfig, DeadzoneMode, GamepadState, HatDirection, RumbleCommand, apply_stick_deadzone,
    decode_gamepad_state,
};
pub use types::{
    HidBusType, HidDeviceInfo, HidHotplugEvent, HidHotplugKind, HidWatcherOptions, decode_hex, encode_hex,
};
pub use usage::{UsageLookup, lookup_usage, usage_name, usage_page_name};
pub use watcher::{HidWatcher, diff_device_snapshots};
