//! Error types and stable error codes for `hid-device`.

#![forbid(unsafe_code)]

use std::fmt;

#[cfg(feature = "nsh")]
use nsh_core::element::{JsError, codes};

/// Convenient result alias for `hid-device` operations.
pub type Result<T> = std::result::Result<T, HidError>;

/// Error returned by `hid-device` and `nsh-hid` operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HidError {
    /// USB HID Report Descriptor bytes are malformed, truncated, or violate HID 1.11 rules.
    InvalidDescriptor(String),
    /// HID report payload or field value does not match the parsed descriptor layout.
    InvalidReport(String),
    /// Caller passed an invalid argument or out-of-range parameter.
    InvalidArgument(String),
    /// Requested HID device path or report ID was not found.
    NotFound(String),
    /// OS rejected device access due to insufficient permissions.
    PermissionDenied(String),
    /// Host or NSH capability sandbox refused access.
    AccessDenied {
        /// Human-readable refusal reason.
        message: String,
        /// Capability category (`"application"`).
        capability: String,
        /// Denied operation or target path.
        target: String,
    },
    /// HID subsystem, device capability, or rumble actuator is unavailable on this host.
    Unavailable(String),
    /// Report I/O operation timed out.
    Timeout(String),
    /// Operation was attempted after the device handle was closed.
    Closed,
    /// Underlying OS or device I/O failure.
    Io(String),
}

impl HidError {
    /// Returns a stable, machine-readable error code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidDescriptor(_) => "ERR_HID_DESCRIPTOR",
            Self::InvalidReport(_) => "ERR_HID_REPORT",
            Self::InvalidArgument(_) => "EINVAL",
            Self::NotFound(_) => "ENOENT",
            Self::PermissionDenied(_) => "EACCES",
            Self::AccessDenied { .. } => "ERR_ACCESS_DENIED",
            Self::Unavailable(_) => "ERR_HID_UNAVAILABLE",
            Self::Timeout(_) => "ETIMEDOUT",
            Self::Closed => "ERR_HID_CLOSED",
            Self::Io(_) => "EIO",
        }
    }
}

impl fmt::Display for HidError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDescriptor(msg)
            | Self::InvalidReport(msg)
            | Self::InvalidArgument(msg)
            | Self::NotFound(msg)
            | Self::PermissionDenied(msg)
            | Self::Unavailable(msg)
            | Self::Timeout(msg)
            | Self::Io(msg) => f.write_str(msg),
            Self::AccessDenied { message, .. } => f.write_str(message),
            Self::Closed => f.write_str("HID device handle is closed"),
        }
    }
}

impl std::error::Error for HidError {}

impl From<std::io::Error> for HidError {
    fn from(err: std::io::Error) -> Self {
        match err.kind() {
            std::io::ErrorKind::NotFound => Self::NotFound(err.to_string()),
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied(err.to_string()),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => Self::Timeout(err.to_string()),
            _ => Self::Io(err.to_string()),
        }
    }
}

#[cfg(feature = "nsh")]
impl From<HidError> for JsError {
    fn from(error: HidError) -> Self {
        let code = error.code();
        match error {
            HidError::AccessDenied {
                message,
                capability,
                target,
            } => JsError::access_denied(message, &capability, target),
            HidError::InvalidArgument(msg)
            | HidError::InvalidDescriptor(msg)
            | HidError::InvalidReport(msg) => JsError::Type(msg).with_code(code),
            HidError::Timeout(msg) => JsError::Error(msg).with_code(codes::TIMED_OUT),
            HidError::Unavailable(msg) => JsError::Error(msg).with_code(code),
            other => JsError::Error(other.to_string()).with_code(code),
        }
    }
}
