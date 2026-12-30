//! Cross-platform HID device enumeration, report I/O, and force-feedback rumble backends.

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
use windows as platform;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    use crate::error::{HidError, Result};
    use crate::gamepad::RumbleCommand;
    use crate::types::HidDeviceInfo;

    pub fn list_devices() -> Result<Vec<HidDeviceInfo>> {
        Ok(Vec::new())
    }

    pub fn send_rumble(device_path: &str, command: RumbleCommand) -> Result<()> {
        command.validate()?;
        Err(HidError::Unavailable(format!(
            "HID rumble is unavailable on this platform for '{device_path}'"
        )))
    }

    pub struct HidDeviceHandle;

    impl HidDeviceHandle {
        pub fn open(path: &str) -> Result<Self> {
            Err(HidError::Unavailable(format!(
                "direct HID device I/O is unavailable on this platform for '{path}'"
            )))
        }

        pub fn path(&self) -> &str {
            ""
        }

        pub fn is_open(&self) -> bool {
            false
        }

        pub fn info(&self) -> Result<HidDeviceInfo> {
            Err(HidError::Closed)
        }

        pub fn report_descriptor_bytes(&self) -> Result<Vec<u8>> {
            Err(HidError::Closed)
        }

        pub fn read_report(&self, _timeout_ms: Option<u32>, _max_len: usize) -> Result<Vec<u8>> {
            Err(HidError::Closed)
        }

        pub fn write_report(&self, _data: &[u8]) -> Result<u32> {
            Err(HidError::Closed)
        }

        pub fn send_feature_report(&self, _data: &[u8]) -> Result<u32> {
            Err(HidError::Closed)
        }

        pub fn get_feature_report(&self, _report_id: u8, _length: usize) -> Result<Vec<u8>> {
            Err(HidError::Closed)
        }

        pub fn rumble(&self, _command: RumbleCommand) -> Result<()> {
            Err(HidError::Closed)
        }

        pub fn close(&mut self) -> Result<()> {
            Ok(())
        }
    }
}

/// Cross-platform open HID device handle.
pub use platform::HidDeviceHandle;

use crate::error::Result;
use crate::gamepad::RumbleCommand;
use crate::types::HidDeviceInfo;

/// Enumerates all HID devices currently visible to the host operating system.
pub fn list_devices() -> Result<Vec<HidDeviceInfo>> {
    platform::list_devices()
}

/// Opens a host HID device by its enumerated platform path.
pub fn open_device(path: &str) -> Result<HidDeviceHandle> {
    HidDeviceHandle::open(path)
}

/// Triggers dual-motor force-feedback rumble for `device_path` when supported by the OS and hardware.
pub fn send_rumble(device_path: &str, command: RumbleCommand) -> Result<()> {
    platform::send_rumble(device_path, command)
}
