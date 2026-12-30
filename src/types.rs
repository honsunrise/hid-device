//! Normalized HID device metadata and hotplug event types.

#![forbid(unsafe_code)]

#[cfg(feature = "nsh")]
use nsh_core::element::{JsObject, PropEnum};
use serde::{Deserialize, Serialize};

/// Physical or logical transport bus for an HID device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(PropEnum))]
pub enum HidBusType {
    /// Universal Serial Bus (`USB`).
    Usb,
    /// Bluetooth Classic or Bluetooth Low Energy (`HOGP`).
    Bluetooth,
    /// Inter-Integrated Circuit (`I2C-HID`).
    I2c,
    /// Serial Peripheral Interface (`SPI-HID`).
    Spi,
    /// Virtual or kernel-emulated HID device (`uhid`).
    Virtual,
    /// Unrecognized or platform-opaque bus type.
    Unknown,
}

/// Normalized metadata describing an enumerated HID device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct HidDeviceInfo {
    /// Platform-specific device path or handle identifier (e.g. `/dev/hidraw0`).
    pub path: String,
    /// 16-bit USB/HID Vendor ID (`VID`).
    pub vendor_id: u16,
    /// 16-bit USB/HID Product ID (`PID`).
    pub product_id: u16,
    /// Transport bus type.
    pub bus_type: HidBusType,
    /// Product or device display name.
    pub name: String,
    /// Manufacturer string, if reported by the OS.
    pub manufacturer: Option<String>,
    /// Device serial number / unique ID, if reported by the OS.
    pub serial_number: Option<String>,
    /// Primary top-level Application Collection Usage Page (`0` if unavailable).
    pub usage_page: u16,
    /// Primary top-level Application Collection Usage (`0` if unavailable).
    pub usage: u16,
    /// USB interface number, or `-1` if not applicable or unavailable.
    pub interface_number: i32,
    /// Lowercase hexadecimal encoding of the raw HID Report Descriptor bytes, if readable.
    pub report_descriptor_hex: Option<String>,
}

/// Hotplug transition event kind emitted by [`crate::HidWatcher`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(PropEnum))]
pub enum HidHotplugKind {
    /// A new HID device appeared on the host.
    Attached,
    /// A previously enumerated HID device disappeared from the host.
    Detached,
}

/// Hotplug notification emitted when an HID device is attached or detached.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct HidHotplugEvent {
    /// Event kind (`"attached"` or `"detached"`).
    pub kind: HidHotplugKind,
    /// Snapshot metadata of the affected HID device.
    pub device: HidDeviceInfo,
}

/// Configuration options for [`crate::HidWatcher`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct HidWatcherOptions {
    /// Snapshot polling interval in milliseconds (default `500`, clamped to `50..=60000`).
    pub poll_interval_ms: Option<u32>,
}

/// Encodes raw bytes as a lowercase hexadecimal string.
pub fn encode_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Decodes a hexadecimal string into raw bytes, ignoring ASCII whitespace, commas, colons,
/// and optional `0x`/`0X` prefixes.
pub fn decode_hex(input: &str) -> crate::Result<Vec<u8>> {
    decode_hex_bounded(input, None)
}

/// Streaming hexadecimal decoder that enforces an optional decoded byte upper bound without
/// pre-allocating a character buffer proportional to `input.len()`.
pub(crate) fn decode_hex_bounded(input: &str, max_bytes: Option<usize>) -> crate::Result<Vec<u8>> {
    let initial_cap = match max_bytes {
        Some(limit) => (input.len() / 2).min(limit),
        None => input.len() / 2,
    };
    let mut out = Vec::with_capacity(initial_cap);
    let mut pending_hi: Option<u8> = None;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch.is_ascii_whitespace() || ch == ',' || ch == ':' || ch == '-' || ch == '_' {
            continue;
        }
        if ch == '0' && pending_hi.is_none() && matches!(chars.peek(), Some('x' | 'X')) {
            let _ = chars.next();
            continue;
        }
        let nibble = hex_nibble(ch)?;
        match pending_hi {
            None => {
                if let Some(limit) = max_bytes
                    && out.len() >= limit
                {
                    return Err(crate::HidError::InvalidDescriptor(format!(
                        "hexadecimal payload exceeds maximum {limit} decoded bytes"
                    )));
                }
                pending_hi = Some(nibble);
            },
            Some(hi) => {
                out.push((hi << 4) | nibble);
                pending_hi = None;
            },
        }
    }

    if pending_hi.is_some() {
        return Err(crate::HidError::InvalidArgument(
            "hexadecimal input must contain an even number of hex digits".to_owned(),
        ));
    }
    Ok(out)
}

fn hex_nibble(ch: char) -> crate::Result<u8> {
    match ch {
        '0'..='9' => Ok((ch as u8) - b'0'),
        'a'..='f' => Ok((ch as u8) - b'a' + 10),
        'A'..='F' => Ok((ch as u8) - b'A' + 10),
        _ => Err(crate::HidError::InvalidArgument(format!("invalid hexadecimal digit '{ch}'"))),
    }
}
