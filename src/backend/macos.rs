//! Isolated macOS IOKit HID backend (`IOKit.framework` + `CoreFoundation.framework`).

#![deny(unsafe_op_in_unsafe_fn)]

use std::ffi::c_void;
use std::ptr;
use std::sync::Mutex;

use crate::descriptor::parse_report_descriptor;
use crate::error::{HidError, Result};
use crate::gamepad::RumbleCommand;
use crate::types::{HidBusType, HidDeviceInfo, encode_hex};

type CFAllocatorRef = *const c_void;
type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFNumberRef = *const c_void;
type CFDataRef = *const c_void;
type CFSetRef = *const c_void;
type CFDictionaryRef = *const c_void;
type IOHIDManagerRef = *mut c_void;
type IOHIDDeviceRef = *mut c_void;
type CFIndex = isize;
type IOReturn = i32;
type IOHIDReportType = u32;
type IoServiceT = u32;

const K_CF_ALLOCATOR_DEFAULT: CFAllocatorRef = ptr::null();
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CF_NUMBER_SINT32_TYPE: CFIndex = 3;
const K_IO_RETURN_SUCCESS: IOReturn = 0;
const K_IOHID_OPTIONS_TYPE_NONE: u32 = 0;
const K_IOHID_REPORT_TYPE_OUTPUT: IOHIDReportType = 1;
const K_IOHID_REPORT_TYPE_FEATURE: IOHIDReportType = 2;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    fn CFRelease(cf: CFTypeRef);
    fn CFSetGetCount(the_set: CFSetRef) -> CFIndex;
    fn CFSetGetValues(the_set: CFSetRef, values: *mut *const c_void);
    fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: u32,
        is_external_representation: u8,
    ) -> CFStringRef;
    fn CFStringGetLength(the_string: CFStringRef) -> CFIndex;
    fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: u32) -> CFIndex;
    fn CFStringGetCString(
        the_string: CFStringRef,
        buffer: *mut u8,
        buffer_size: CFIndex,
        encoding: u32,
    ) -> u8;
    fn CFNumberGetValue(number: CFNumberRef, the_type: CFIndex, value_ptr: *mut c_void) -> u8;
    fn CFDataGetLength(the_data: CFDataRef) -> CFIndex;
    fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFDataGetTypeID() -> usize;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDManagerCreate(allocator: CFAllocatorRef, options: u32) -> IOHIDManagerRef;
    fn IOHIDManagerSetDeviceMatching(manager: IOHIDManagerRef, matching: CFDictionaryRef);
    fn IOHIDManagerOpen(manager: IOHIDManagerRef, options: u32) -> IOReturn;
    fn IOHIDManagerClose(manager: IOHIDManagerRef, options: u32) -> IOReturn;
    fn IOHIDManagerCopyDevices(manager: IOHIDManagerRef) -> CFSetRef;
    fn IOHIDDeviceOpen(device: IOHIDDeviceRef, options: u32) -> IOReturn;
    fn IOHIDDeviceClose(device: IOHIDDeviceRef, options: u32) -> IOReturn;
    fn IOHIDDeviceGetProperty(device: IOHIDDeviceRef, key: CFStringRef) -> CFTypeRef;
    fn IOHIDDeviceGetService(device: IOHIDDeviceRef) -> IoServiceT;
    fn IORegistryEntryGetRegistryEntryID(entry: IoServiceT, entry_id: *mut u64) -> IOReturn;
    fn IOHIDDeviceSetReport(
        device: IOHIDDeviceRef,
        report_type: IOHIDReportType,
        report_id: CFIndex,
        report: *const u8,
        report_length: CFIndex,
    ) -> IOReturn;
    fn IOHIDDeviceGetReport(
        device: IOHIDDeviceRef,
        report_type: IOHIDReportType,
        report_id: CFIndex,
        report: *mut u8,
        report_length: *mut CFIndex,
    ) -> IOReturn;
}

struct CfOwned(CFTypeRef);

impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is an owned CoreFoundation object created or retained by this module.
            unsafe { CFRelease(self.0) };
        }
    }
}

struct OpenedHidManager(IOHIDManagerRef);

impl Drop for OpenedHidManager {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was successfully opened with `IOHIDManagerOpen` and is still alive.
            unsafe { IOHIDManagerClose(self.0, K_IOHID_OPTIONS_TYPE_NONE) };
        }
    }
}

fn cf_string(s: &str) -> Option<CfOwned> {
    // SAFETY: `s.as_ptr()` is valid UTF-8 for `s.len()` bytes; `CFStringCreateWithBytes` copies it.
    let raw = unsafe {
        CFStringCreateWithBytes(
            K_CF_ALLOCATOR_DEFAULT,
            s.as_ptr(),
            s.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
            0,
        )
    };
    (!raw.is_null()).then_some(CfOwned(raw))
}

unsafe fn get_prop_i32(device: IOHIDDeviceRef, key: &str) -> Option<i32> {
    let cf_key = cf_string(key)?;
    // SAFETY: Caller guarantees `device` is a live `IOHIDDeviceRef`; `cf_key.0` is a valid `CFStringRef`.
    let val = unsafe { IOHIDDeviceGetProperty(device, cf_key.0) };
    if val.is_null() {
        return None;
    }
    // SAFETY: `val` is a non-null `CFTypeRef` owned by `device`.
    if unsafe { CFGetTypeID(val) != CFNumberGetTypeID() } {
        return None;
    }
    let mut out = 0i32;
    // SAFETY: `val` was verified to be a `CFNumberRef`; `&mut out` matches `kCFNumberSInt32Type`.
    let ok = unsafe { CFNumberGetValue(val, K_CF_NUMBER_SINT32_TYPE, (&raw mut out).cast::<c_void>()) };
    (ok != 0).then_some(out)
}

unsafe fn get_prop_string(device: IOHIDDeviceRef, key: &str) -> Option<String> {
    let cf_key = cf_string(key)?;
    // SAFETY: Caller guarantees `device` is a live `IOHIDDeviceRef`.
    let val = unsafe { IOHIDDeviceGetProperty(device, cf_key.0) };
    if val.is_null() {
        return None;
    }
    // SAFETY: `val` is a non-null `CFTypeRef` owned by `device`.
    if unsafe { CFGetTypeID(val) != CFStringGetTypeID() } {
        return None;
    }
    // SAFETY: `val` was verified to be a `CFStringRef`.
    let len = unsafe { CFStringGetLength(val) };
    // SAFETY: `len` is a valid UTF-16 length returned by `CFStringGetLength`.
    let max_size = unsafe { CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) };
    let buf_len = (max_size.max(0) as usize).saturating_add(1);
    let mut buf = vec![0u8; buf_len];
    // SAFETY: `buf` has `buf_len` writable bytes including NUL terminator space.
    let ok =
        unsafe { CFStringGetCString(val, buf.as_mut_ptr(), buf_len as CFIndex, K_CF_STRING_ENCODING_UTF8) };
    if ok == 0 {
        return None;
    }
    let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let text = String::from_utf8_lossy(&buf[..nul]).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

unsafe fn get_prop_bytes(device: IOHIDDeviceRef, key: &str) -> Option<Vec<u8>> {
    let cf_key = cf_string(key)?;
    // SAFETY: Caller guarantees `device` is a live `IOHIDDeviceRef`.
    let val = unsafe { IOHIDDeviceGetProperty(device, cf_key.0) };
    if val.is_null() {
        return None;
    }
    // SAFETY: `val` is a non-null `CFTypeRef` owned by `device`.
    if unsafe { CFGetTypeID(val) != CFDataGetTypeID() } {
        return None;
    }
    // SAFETY: `val` was verified to be a `CFDataRef`.
    let len = unsafe { CFDataGetLength(val) };
    if len <= 0 {
        return None;
    }
    // SAFETY: `val` is a valid `CFDataRef` with `len` bytes.
    let ptr = unsafe { CFDataGetBytePtr(val) };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: `ptr` points to `len` readable bytes owned by `val`.
    let slice = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
    Some(slice.to_vec())
}

unsafe fn device_info_from_ref(device: IOHIDDeviceRef) -> HidDeviceInfo {
    // SAFETY: Caller guarantees `device` is a valid `IOHIDDeviceRef`.
    let vendor_id = unsafe { get_prop_i32(device, "VendorID") }.unwrap_or(0) as u16;
    // SAFETY: Same live `IOHIDDeviceRef`.
    let product_id = unsafe { get_prop_i32(device, "ProductID") }.unwrap_or(0) as u16;
    // SAFETY: Same live `IOHIDDeviceRef`.
    let location_id = unsafe { get_prop_i32(device, "LocationID") }.unwrap_or(0) as u32;
    // SAFETY: Same live `IOHIDDeviceRef`.
    let usage_page_prop = unsafe { get_prop_i32(device, "PrimaryUsagePage") }.unwrap_or(0) as u16;
    // SAFETY: Same live `IOHIDDeviceRef`.
    let usage_prop = unsafe { get_prop_i32(device, "PrimaryUsage") }.unwrap_or(0) as u16;
    // SAFETY: Same live `IOHIDDeviceRef`.
    let transport = unsafe { get_prop_string(device, "Transport") };
    // SAFETY: Same live `IOHIDDeviceRef`.
    let product = unsafe { get_prop_string(device, "Product") };
    // SAFETY: Same live `IOHIDDeviceRef`.
    let manufacturer = unsafe { get_prop_string(device, "Manufacturer") };
    // SAFETY: Same live `IOHIDDeviceRef`.
    let serial_number = unsafe { get_prop_string(device, "SerialNumber") };
    // SAFETY: Same live `IOHIDDeviceRef`.
    let desc_bytes = unsafe { get_prop_bytes(device, "ReportDescriptor") };

    let bus_type = match transport.as_deref() {
        Some("USB") => HidBusType::Usb,
        Some("Bluetooth") | Some("BluetoothLowEnergy") => HidBusType::Bluetooth,
        Some("I2C") => HidBusType::I2c,
        Some("SPI") => HidBusType::Spi,
        Some("Virtual") => HidBusType::Virtual,
        _ => HidBusType::Unknown,
    };

    let (usage_page, usage, report_descriptor_hex) = match desc_bytes {
        Some(ref bytes) if !bytes.is_empty() => {
            let hex = encode_hex(bytes);
            let parsed = parse_report_descriptor(bytes).ok();
            let up = if usage_page_prop != 0 {
                usage_page_prop
            } else {
                parsed.as_ref().map_or(0, |d| d.primary_usage_page)
            };
            let u = if usage_prop != 0 {
                usage_prop
            } else {
                parsed.as_ref().map_or(0, |d| d.primary_usage)
            };
            (up, u, Some(hex))
        },
        _ => (usage_page_prop, usage_prop, None),
    };

    let mut registry_id = 0u64;
    // SAFETY: Caller guarantees `device` is a valid `IOHIDDeviceRef`.
    let service = unsafe { IOHIDDeviceGetService(device) };
    let unique_id = if service != 0
        // SAFETY: `service` is a valid IOKit `io_service_t` owned by `device`.
        && unsafe { IORegistryEntryGetRegistryEntryID(service, &mut registry_id) } == K_IO_RETURN_SUCCESS
    {
        registry_id
    } else {
        u64::from(location_id)
    };

    let path =
        format!("iokit://{unique_id:016x}:{vendor_id:04x}:{product_id:04x}:{usage_page:04x}:{usage:04x}");

    HidDeviceInfo {
        path,
        vendor_id,
        product_id,
        bus_type,
        name: product.unwrap_or_else(|| format!("HID {vendor_id:04X}:{product_id:04X}")),
        manufacturer,
        serial_number,
        usage_page,
        usage,
        interface_number: -1,
        report_descriptor_hex,
    }
}

/// Enumerates all HID devices currently visible to macOS IOKit.
pub fn list_devices() -> Result<Vec<HidDeviceInfo>> {
    // SAFETY: `IOHIDManagerCreate` returns a newly owned `IOHIDManagerRef` or null.
    let manager = unsafe { IOHIDManagerCreate(K_CF_ALLOCATOR_DEFAULT, K_IOHID_OPTIONS_TYPE_NONE) };
    if manager.is_null() {
        return Err(HidError::Unavailable("IOHIDManagerCreate returned null".to_owned()));
    }
    let _mgr_guard = CfOwned(manager);

    // SAFETY: `manager` is a valid non-null `IOHIDManagerRef`; null matching matches all HID devices.
    unsafe { IOHIDManagerSetDeviceMatching(manager, ptr::null()) };
    // SAFETY: `manager` is valid; opening with `kIOHIDOptionsTypeNone` allows read-only inspection.
    let rc = unsafe { IOHIDManagerOpen(manager, K_IOHID_OPTIONS_TYPE_NONE) };
    if rc != K_IO_RETURN_SUCCESS {
        return Ok(Vec::new());
    }
    let _open_guard = OpenedHidManager(manager);

    // SAFETY: `manager` is open; `IOHIDManagerCopyDevices` returns an owned `CFSetRef` or null.
    let set = unsafe { IOHIDManagerCopyDevices(manager) };
    let mut devices = Vec::new();
    if !set.is_null() {
        let _set_guard = CfOwned(set);
        // SAFETY: `set` is a valid `CFSetRef`.
        let count = unsafe { CFSetGetCount(set) }.max(0) as usize;
        let mut raw_ptrs = vec![ptr::null::<c_void>(); count];
        if count > 0 {
            // SAFETY: `raw_ptrs` has space for `count` pointers matching `CFSetGetCount(set)`.
            unsafe { CFSetGetValues(set, raw_ptrs.as_mut_ptr()) };
        }
        for ptr in raw_ptrs {
            if !ptr.is_null() {
                // SAFETY: Each element of `IOHIDManagerCopyDevices` is a valid `IOHIDDeviceRef`.
                devices.push(unsafe { device_info_from_ref(ptr as IOHIDDeviceRef) });
            }
        }
    }

    devices.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(devices)
}

struct OpenMacDevice {
    device: IOHIDDeviceRef,
}

// SAFETY: Access to `OpenMacDevice` is strictly serialized through a `Mutex` inside `HidDeviceHandle`.
unsafe impl Send for OpenMacDevice {}

impl Drop for OpenMacDevice {
    fn drop(&mut self) {
        if !self.device.is_null() {
            // SAFETY: `self.device` was opened and retained in `HidDeviceHandle::open`.
            unsafe {
                IOHIDDeviceClose(self.device, K_IOHID_OPTIONS_TYPE_NONE);
                CFRelease(self.device);
            }
        }
    }
}

/// Open macOS IOKit `IOHIDDeviceRef` handle.
pub struct HidDeviceHandle {
    path: String,
    info: HidDeviceInfo,
    inner: Mutex<Option<OpenMacDevice>>,
}

impl HidDeviceHandle {
    /// Opens a macOS IOKit HID device matching `path` returned by [`list_devices`].
    pub fn open(path: &str) -> Result<Self> {
        // SAFETY: `IOHIDManagerCreate` returns an owned `IOHIDManagerRef` or null.
        let manager = unsafe { IOHIDManagerCreate(K_CF_ALLOCATOR_DEFAULT, K_IOHID_OPTIONS_TYPE_NONE) };
        if manager.is_null() {
            return Err(HidError::Unavailable("IOHIDManagerCreate returned null".to_owned()));
        }
        let _mgr_guard = CfOwned(manager);

        // SAFETY: `manager` is non-null.
        unsafe { IOHIDManagerSetDeviceMatching(manager, ptr::null()) };
        // SAFETY: `manager` is non-null.
        let open_rc = unsafe { IOHIDManagerOpen(manager, K_IOHID_OPTIONS_TYPE_NONE) };
        if open_rc != K_IO_RETURN_SUCCESS {
            return Err(HidError::PermissionDenied(format!(
                "IOHIDManagerOpen failed with IOReturn 0x{open_rc:08x}"
            )));
        }
        let open_guard = OpenedHidManager(manager);

        // SAFETY: `manager` is open.
        let set = unsafe { IOHIDManagerCopyDevices(manager) };
        let mut matched: Option<(IOHIDDeviceRef, HidDeviceInfo)> = None;
        if !set.is_null() {
            let _set_guard = CfOwned(set);
            // SAFETY: `set` is a valid `CFSetRef`.
            let count = unsafe { CFSetGetCount(set) }.max(0) as usize;
            let mut raw_ptrs = vec![ptr::null::<c_void>(); count];
            if count > 0 {
                // SAFETY: `raw_ptrs` holds `count` elements.
                unsafe { CFSetGetValues(set, raw_ptrs.as_mut_ptr()) };
            }
            for raw in raw_ptrs {
                if raw.is_null() {
                    continue;
                }
                let dev_ref = raw as IOHIDDeviceRef;
                // SAFETY: `dev_ref` is a valid `IOHIDDeviceRef` from `set`.
                let info = unsafe { device_info_from_ref(dev_ref) };
                if info.path == path {
                    // SAFETY: Retaining `dev_ref` transfers an independent ownership count out of `set`.
                    unsafe { CFRetain(dev_ref) };
                    matched = Some((dev_ref, info));
                    break;
                }
            }
        }
        drop(open_guard);

        let Some((dev_ref, info)) = matched else {
            return Err(HidError::NotFound(format!("HID device '{path}' not found")));
        };

        // SAFETY: `dev_ref` is retained and valid.
        let rc = unsafe { IOHIDDeviceOpen(dev_ref, K_IOHID_OPTIONS_TYPE_NONE) };
        if rc != K_IO_RETURN_SUCCESS {
            // SAFETY: Release retained reference on open failure.
            unsafe { CFRelease(dev_ref) };
            return Err(HidError::PermissionDenied(format!(
                "IOHIDDeviceOpen failed with IOReturn 0x{rc:08x}"
            )));
        }

        Ok(Self {
            path: path.to_owned(),
            info,
            inner: Mutex::new(Some(OpenMacDevice { device: dev_ref })),
        })
    }

    /// Returns the opened device path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns whether the handle is still open.
    pub fn is_open(&self) -> bool {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.is_some()
    }

    /// Returns device metadata captured when opened.
    pub fn info(&self) -> Result<HidDeviceInfo> {
        if !self.is_open() {
            return Err(HidError::Closed);
        }
        Ok(self.info.clone())
    }

    /// Returns raw report descriptor bytes cached by IOKit.
    pub fn report_descriptor_bytes(&self) -> Result<Vec<u8>> {
        if !self.is_open() {
            return Err(HidError::Closed);
        }
        if let Some(hex) = &self.info.report_descriptor_hex {
            return crate::types::decode_hex(hex);
        }
        Err(HidError::Unavailable(format!(
            "IOKit did not expose ReportDescriptor for '{}'",
            self.path
        )))
    }

    /// Synchronous IOKit input report reads require run-loop scheduling; returns `Unavailable`.
    pub fn read_report(&self, _timeout_ms: Option<u32>, _max_len: usize) -> Result<Vec<u8>> {
        if !self.is_open() {
            return Err(HidError::Closed);
        }
        Err(HidError::Unavailable(
            "synchronous input report reads require an active CFRunLoop on macOS".to_owned(),
        ))
    }

    /// Sends an Output report via `IOHIDDeviceSetReport`.
    pub fn write_report(&self, data: &[u8]) -> Result<u32> {
        if data.is_empty() || data.len() > 65_536 {
            return Err(HidError::InvalidArgument(format!(
                "output report length must be in 1..=65536 (got {})",
                data.len()
            )));
        }
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let open = guard.as_ref().ok_or(HidError::Closed)?;
        let report_id = CFIndex::from(data[0]);
        let payload = if data[0] == 0 && data.len() > 1 {
            &data[1..]
        } else {
            data
        };
        // SAFETY: `open.device` is open and retained; `payload` is valid for `payload.len()` bytes.
        let rc = unsafe {
            IOHIDDeviceSetReport(
                open.device,
                K_IOHID_REPORT_TYPE_OUTPUT,
                report_id,
                payload.as_ptr(),
                payload.len() as CFIndex,
            )
        };
        if rc != K_IO_RETURN_SUCCESS {
            return Err(HidError::Io(format!(
                "IOHIDDeviceSetReport(Output) failed with IOReturn 0x{rc:08x}"
            )));
        }
        Ok(u32::try_from(data.len()).unwrap_or(u32::MAX))
    }

    /// Sends a Feature report via `IOHIDDeviceSetReport`.
    pub fn send_feature_report(&self, data: &[u8]) -> Result<u32> {
        if data.is_empty() || data.len() > 4_096 {
            return Err(HidError::InvalidArgument(format!(
                "feature report length must be in 1..=4096 (got {})",
                data.len()
            )));
        }
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let open = guard.as_ref().ok_or(HidError::Closed)?;
        let report_id = CFIndex::from(data[0]);
        let payload = if data[0] == 0 && data.len() > 1 {
            &data[1..]
        } else {
            data
        };
        // SAFETY: `open.device` is open and retained; `payload` is valid for `payload.len()` bytes.
        let rc = unsafe {
            IOHIDDeviceSetReport(
                open.device,
                K_IOHID_REPORT_TYPE_FEATURE,
                report_id,
                payload.as_ptr(),
                payload.len() as CFIndex,
            )
        };
        if rc != K_IO_RETURN_SUCCESS {
            return Err(HidError::Io(format!(
                "IOHIDDeviceSetReport(Feature) failed with IOReturn 0x{rc:08x}"
            )));
        }
        Ok(u32::try_from(data.len()).unwrap_or(u32::MAX))
    }

    /// Reads a Feature report via `IOHIDDeviceGetReport`.
    pub fn get_feature_report(&self, report_id: u8, length: usize) -> Result<Vec<u8>> {
        if length == 0 || length > 4_096 {
            return Err(HidError::InvalidArgument(format!(
                "feature report length must be in 1..=4096 (got {length})"
            )));
        }
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let open = guard.as_ref().ok_or(HidError::Closed)?;
        let mut buf = vec![0u8; length];
        buf[0] = report_id;
        let mut out_len = length as CFIndex;
        // SAFETY: `open.device` is open and retained; `buf` has `length` writable bytes.
        let rc = unsafe {
            IOHIDDeviceGetReport(
                open.device,
                K_IOHID_REPORT_TYPE_FEATURE,
                CFIndex::from(report_id),
                buf.as_mut_ptr(),
                &mut out_len,
            )
        };
        if rc != K_IO_RETURN_SUCCESS {
            return Err(HidError::Io(format!(
                "IOHIDDeviceGetReport(Feature) failed with IOReturn 0x{rc:08x}"
            )));
        }
        buf.truncate(out_len.max(0) as usize);
        Ok(buf)
    }

    /// Triggers force-feedback rumble (unavailable via generic IOKit HID).
    pub fn rumble(&self, command: RumbleCommand) -> Result<()> {
        if !self.is_open() {
            return Err(HidError::Closed);
        }
        send_rumble(&self.path, command)
    }

    /// Closes the underlying `IOHIDDeviceRef` cleanly (idempotent).
    pub fn close(&mut self) -> Result<()> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = guard.take();
        Ok(())
    }
}

/// Force-feedback rumble helper on macOS (returns `ERR_HID_UNAVAILABLE`).
pub fn send_rumble(device_path: &str, command: RumbleCommand) -> Result<()> {
    command.validate()?;
    Err(HidError::Unavailable(format!(
        "generic HID rumble is unavailable on macOS for '{device_path}'"
    )))
}
