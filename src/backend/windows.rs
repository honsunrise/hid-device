//! Isolated Windows Win32 HID backend (`hid.dll`, `setupapi.dll`, `kernel32.dll`).

#![deny(unsafe_op_in_unsafe_fn)]

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::{Arc, Mutex};

use crate::error::{HidError, Result};
use crate::gamepad::RumbleCommand;
use crate::types::{HidBusType, HidDeviceInfo};

type Handle = *mut c_void;
type Hdevinfo = *mut c_void;
type Bool = i32;

const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;
const DIGCF_PRESENT: u32 = 0x0000_0002;
const DIGCF_DEVICEINTERFACE: u32 = 0x0000_0010;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const OPEN_EXISTING: u32 = 3;
const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;
const ERROR_IO_PENDING: u32 = 997;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;
const INFINITE: u32 = 0xFFFF_FFFF;
const MAX_OUTPUT_REPORT_LEN: usize = 65_536;

#[repr(C)]
#[derive(Default)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct SpDeviceInterfaceData {
    cb_size: u32,
    interface_class_guid: Guid,
    flags: u32,
    reserved: usize,
}

#[repr(C)]
struct HiddAttributes {
    size: u32,
    vendor_id: u16,
    product_id: u16,
    version_number: u16,
}

#[repr(C)]
#[derive(Default)]
struct HidpCaps {
    usage: u16,
    usage_page: u16,
    input_report_byte_length: u16,
    output_report_byte_length: u16,
    feature_report_byte_length: u16,
    reserved: [u16; 17],
    number_link_collection_nodes: u16,
    number_input_button_caps: u16,
    number_input_value_caps: u16,
    number_input_data_indices: u16,
    number_output_button_caps: u16,
    number_output_value_caps: u16,
    number_output_data_indices: u16,
    number_feature_button_caps: u16,
    number_feature_value_caps: u16,
    number_feature_data_indices: u16,
}

#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    h_event: Handle,
}

#[link(name = "hid")]
unsafe extern "system" {
    fn HidD_GetHidGuid(hid_guid: *mut Guid);
    fn HidD_GetAttributes(hid_device_object: Handle, attributes: *mut HiddAttributes) -> u8;
    fn HidD_GetPreparsedData(hid_device_object: Handle, preparsed_data: *mut *mut c_void) -> u8;
    fn HidD_FreePreparsedData(preparsed_data: *mut c_void) -> u8;
    fn HidP_GetCaps(preparsed_data: *mut c_void, capabilities: *mut HidpCaps) -> i32;
    fn HidD_GetProductString(hid_device_object: Handle, buffer: *mut c_void, buffer_length: u32) -> u8;
    fn HidD_GetManufacturerString(hid_device_object: Handle, buffer: *mut c_void, buffer_length: u32) -> u8;
    fn HidD_GetSerialNumberString(hid_device_object: Handle, buffer: *mut c_void, buffer_length: u32) -> u8;
    fn HidD_SetFeature(
        hid_device_object: Handle,
        report_buffer: *const c_void,
        report_buffer_length: u32,
    ) -> u8;
    fn HidD_GetFeature(
        hid_device_object: Handle,
        report_buffer: *mut c_void,
        report_buffer_length: u32,
    ) -> u8;
}

#[link(name = "setupapi")]
unsafe extern "system" {
    fn SetupDiGetClassDevsW(
        class_guid: *const Guid,
        enumerator: *const u16,
        hwnd_parent: Handle,
        flags: u32,
    ) -> Hdevinfo;
    fn SetupDiEnumDeviceInterfaces(
        device_info_set: Hdevinfo,
        device_info_data: *const c_void,
        interface_class_guid: *const Guid,
        member_index: u32,
        device_interface_data: *mut SpDeviceInterfaceData,
    ) -> Bool;
    fn SetupDiGetDeviceInterfaceDetailW(
        device_info_set: Hdevinfo,
        device_interface_data: *const SpDeviceInterfaceData,
        device_interface_detail_data: *mut c_void,
        device_interface_detail_data_size: u32,
        required_size: *mut u32,
        device_info_data: *mut c_void,
    ) -> Bool;
    fn SetupDiDestroyDeviceInfoList(device_info_set: Hdevinfo) -> Bool;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        file_name: *const u16,
        desired_access: u32,
        share_mode: u32,
        security_attributes: *const c_void,
        creation_disposition: u32,
        flags_and_attributes: u32,
        template_file: Handle,
    ) -> Handle;
    fn CreateEventW(
        event_attributes: *const c_void,
        manual_reset: Bool,
        initial_state: Bool,
        name: *const u16,
    ) -> Handle;
    fn ReadFile(
        file: Handle,
        buffer: *mut c_void,
        number_of_bytes_to_read: u32,
        number_of_bytes_read: *mut u32,
        overlapped: *mut Overlapped,
    ) -> Bool;
    fn WriteFile(
        file: Handle,
        buffer: *const c_void,
        number_of_bytes_to_write: u32,
        number_of_bytes_written: *mut u32,
        overlapped: *mut Overlapped,
    ) -> Bool;
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    fn GetOverlappedResult(
        file: Handle,
        overlapped: *mut Overlapped,
        number_of_bytes_transferred: *mut u32,
        wait: Bool,
    ) -> Bool;
    fn CancelIoEx(file: Handle, overlapped: *mut Overlapped) -> Bool;
    fn GetLastError() -> u32;
    fn CloseHandle(object: Handle) -> Bool;
}

struct OwnedHandle(Handle);

// SAFETY: Win32 file/event handles are safe to send and use concurrently for overlapped I/O across
// threads when lifetime is guarded by `Arc<OwnedHandle>`.
unsafe impl Send for OwnedHandle {}
// SAFETY: Overlapped Win32 I/O uses per-call `OVERLAPPED` and event handles on the shared file handle.
unsafe impl Sync for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: `self.0` is an owned Win32 handle obtained from `CreateFileW` or `CreateEventW`.
            unsafe { CloseHandle(self.0) };
        }
    }
}

struct OwnedDevInfo(Hdevinfo);

impl Drop for OwnedDevInfo {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: `self.0` is an owned `HDEVINFO` handle returned by `SetupDiGetClassDevsW`.
            unsafe { SetupDiDestroyDeviceInfoList(self.0) };
        }
    }
}

fn to_wide_nul(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn validate_windows_hid_path(path: &str) -> Result<()> {
    if path.is_empty() || path.contains('\0') {
        return Err(HidError::InvalidArgument(
            "HID device path cannot be empty or contain NUL bytes".to_owned(),
        ));
    }
    let lower = path.to_ascii_lowercase();
    if !(lower.starts_with(r"\\?\hid#") || lower.starts_with(r"\\.\hid#")) || path.contains("..") {
        return Err(HidError::InvalidArgument(format!(
            "Windows HID path must be an enumerated HID device interface path (got '{path}')"
        )));
    }
    Ok(())
}

fn read_hid_utf16_string(
    handle: Handle,
    getter: unsafe extern "system" fn(Handle, *mut c_void, u32) -> u8,
) -> Option<String> {
    let mut wide = [0u16; 128];
    let byte_len = (wide.len() * 2) as u32;
    // SAFETY: `handle` is a live HID file handle and `wide` provides `byte_len` writable bytes.
    let ok = unsafe { getter(handle, wide.as_mut_ptr().cast::<c_void>(), byte_len) };
    if ok == 0 {
        return None;
    }
    let nul = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    let text = String::from_utf16_lossy(&wide[..nul]).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn infer_windows_bus_type(path: &str) -> HidBusType {
    let upper = path.to_ascii_uppercase();
    if upper.contains("BTHLE") || upper.contains("BTHENUM") || upper.contains("BLUETOOTH") {
        HidBusType::Bluetooth
    } else if upper.contains("USB") || upper.contains("VID_") {
        HidBusType::Usb
    } else if upper.contains("ACPI") || upper.contains("I2C") {
        HidBusType::I2c
    } else {
        HidBusType::Unknown
    }
}

fn probe_windows_handle(path: &str, handle: Handle) -> Option<HidDeviceInfo> {
    let mut attrs = HiddAttributes {
        size: std::mem::size_of::<HiddAttributes>() as u32,
        vendor_id: 0,
        product_id: 0,
        version_number: 0,
    };
    // SAFETY: `handle` is valid and `attrs.size` matches `sizeof(HIDD_ATTRIBUTES)`.
    if unsafe { HidD_GetAttributes(handle, &mut attrs) } == 0 {
        return None;
    }

    let mut usage_page = 0u16;
    let mut usage = 0u16;
    let mut preparsed: *mut c_void = ptr::null_mut();
    // SAFETY: `handle` is valid; `preparsed` receives an owned pointer on success.
    if unsafe { HidD_GetPreparsedData(handle, &mut preparsed) } != 0 && !preparsed.is_null() {
        let mut caps = HidpCaps::default();
        // SAFETY: `preparsed` was returned by `HidD_GetPreparsedData`.
        if unsafe { HidP_GetCaps(preparsed, &mut caps) } == HIDP_STATUS_SUCCESS {
            usage_page = caps.usage_page;
            usage = caps.usage;
        }
        // SAFETY: Free the `preparsed` allocation obtained above.
        unsafe { HidD_FreePreparsedData(preparsed) };
    }

    let name = read_hid_utf16_string(handle, HidD_GetProductString)
        .unwrap_or_else(|| format!("HID {:04X}:{:04X}", attrs.vendor_id, attrs.product_id));
    let manufacturer = read_hid_utf16_string(handle, HidD_GetManufacturerString);
    let serial_number = read_hid_utf16_string(handle, HidD_GetSerialNumberString);

    Some(HidDeviceInfo {
        path: path.to_owned(),
        vendor_id: attrs.vendor_id,
        product_id: attrs.product_id,
        bus_type: infer_windows_bus_type(path),
        name,
        manufacturer,
        serial_number,
        usage_page,
        usage,
        interface_number: -1,
        report_descriptor_hex: None,
    })
}

fn probe_windows_device_path(path: &str) -> Option<HidDeviceInfo> {
    let wide = to_wide_nul(path);
    // SAFETY: `wide` is NUL-terminated UTF-16; access `0` opens a metadata-only handle.
    let raw = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    };
    if raw == INVALID_HANDLE_VALUE || raw.is_null() {
        return None;
    }
    let handle = OwnedHandle(raw);
    probe_windows_handle(path, handle.0)
}

/// Enumerates all HID devices currently present on Windows via SetupAPI + `hid.dll`.
pub fn list_devices() -> Result<Vec<HidDeviceInfo>> {
    let mut hid_guid = Guid::default();
    // SAFETY: `&mut hid_guid` points to a valid `Guid`.
    unsafe { HidD_GetHidGuid(&mut hid_guid) };

    // SAFETY: `hid_guid` was populated by `HidD_GetHidGuid`.
    let dev_info_raw = unsafe {
        SetupDiGetClassDevsW(&hid_guid, ptr::null(), ptr::null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE)
    };
    if dev_info_raw == INVALID_HANDLE_VALUE || dev_info_raw.is_null() {
        return Ok(Vec::new());
    }
    let dev_info = OwnedDevInfo(dev_info_raw);

    let mut devices = Vec::new();
    let mut index = 0u32;
    loop {
        let mut iface_data = SpDeviceInterfaceData {
            cb_size: std::mem::size_of::<SpDeviceInterfaceData>() as u32,
            interface_class_guid: Guid::default(),
            flags: 0,
            reserved: 0,
        };
        // SAFETY: `dev_info.0` is valid and `iface_data.cb_size` is initialized.
        let ok = unsafe {
            SetupDiEnumDeviceInterfaces(dev_info.0, ptr::null(), &hid_guid, index, &mut iface_data)
        };
        if ok == 0 {
            break;
        }
        index = index.saturating_add(1);

        let mut required_size = 0u32;
        // SAFETY: Querying required byte size by passing null detail buffer is standard SetupAPI usage.
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                dev_info.0,
                &iface_data,
                ptr::null_mut(),
                0,
                &mut required_size,
                ptr::null_mut(),
            );
        }
        let cb_size: u32 = if cfg!(target_pointer_width = "64") { 8 } else { 6 };
        if required_size < cb_size {
            continue;
        }

        // Allocate aligned u32 buffer; cbSize is 8 on 64-bit Windows, 6 on 32-bit Windows.
        let words = (required_size as usize).div_ceil(4);
        let mut raw_buf = vec![0u32; words];
        raw_buf[0] = cb_size;

        // SAFETY: `raw_buf` holds at least `required_size` writable bytes with `cbSize` set.
        let detail_ok = unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                dev_info.0,
                &iface_data,
                raw_buf.as_mut_ptr().cast::<c_void>(),
                required_size,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if detail_ok == 0 {
            continue;
        }

        // DevicePath UTF-16 string starts at byte offset 4 (immediately after `u32 cbSize`).
        let byte_slice =
            // SAFETY: `raw_buf` is an initialized `Vec<u32>` of length `words`.
            unsafe { std::slice::from_raw_parts(raw_buf.as_ptr().cast::<u8>(), required_size as usize) };
        let path_bytes = &byte_slice[4..];
        let u16_units: Vec<u16> = path_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .take_while(|&u| u != 0)
            .collect();
        let dev_path = String::from_utf16_lossy(&u16_units);
        if let Some(info) = probe_windows_device_path(&dev_path) {
            devices.push(info);
        }
    }

    devices.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(devices)
}

fn create_overlapped_event() -> Result<OwnedHandle> {
    // SAFETY: Creating an unnamed manual-reset Win32 event requires no external preconditions.
    let ev = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if ev.is_null() || ev == INVALID_HANDLE_VALUE {
        return Err(HidError::from(std::io::Error::last_os_error()));
    }
    Ok(OwnedHandle(ev))
}

/// Open Windows HID device handle backed by Win32 `HANDLE`.
pub struct HidDeviceHandle {
    path: String,
    info: HidDeviceInfo,
    handle: Mutex<Option<Arc<OwnedHandle>>>,
}

impl HidDeviceHandle {
    /// Opens a Windows HID device path returned by [`list_devices`].
    pub fn open(path: &str) -> Result<Self> {
        validate_windows_hid_path(path)?;

        let wide = to_wide_nul(path);
        // SAFETY: `wide` is NUL-terminated UTF-16 passed to `CreateFileW`.
        let raw = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                ptr::null_mut(),
            )
        };
        if raw == INVALID_HANDLE_VALUE || raw.is_null() {
            return Err(HidError::from(std::io::Error::last_os_error()));
        }
        let handle = OwnedHandle(raw);

        let info = probe_windows_handle(path, handle.0).ok_or_else(|| {
            HidError::InvalidArgument(format!("path '{path}' is not an accessible Windows HID device"))
        })?;

        Ok(Self {
            path: path.to_owned(),
            info,
            handle: Mutex::new(Some(Arc::new(handle))),
        })
    }

    fn acquire_handle(&self) -> Result<Arc<OwnedHandle>> {
        let guard = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().map(Arc::clone).ok_or(HidError::Closed)
    }

    /// Returns the opened device path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns whether the handle is still open.
    pub fn is_open(&self) -> bool {
        let guard = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.is_some()
    }

    /// Returns device metadata captured at open time.
    pub fn info(&self) -> Result<HidDeviceInfo> {
        if !self.is_open() {
            return Err(HidError::Closed);
        }
        Ok(self.info.clone())
    }

    /// Raw Report Descriptor bytes are not directly exposed by Windows `hid.dll`.
    pub fn report_descriptor_bytes(&self) -> Result<Vec<u8>> {
        if !self.is_open() {
            return Err(HidError::Closed);
        }
        Err(HidError::Unavailable(
            "Windows hid.dll does not expose raw HID report descriptor bytes".to_owned(),
        ))
    }

    /// Reads an Input report from the Win32 HID handle via overlapped `ReadFile` with timeout support.
    pub fn read_report(&self, timeout_ms: Option<u32>, max_len: usize) -> Result<Vec<u8>> {
        if max_len == 0 || max_len > 65_536 {
            return Err(HidError::InvalidArgument(format!(
                "max_len must be in 1..=65536 (got {max_len})"
            )));
        }
        let h = self.acquire_handle()?;
        let event = create_overlapped_event()?;
        let mut overlapped = Overlapped {
            internal: 0,
            internal_high: 0,
            offset: 0,
            offset_high: 0,
            h_event: event.0,
        };

        let mut buf = vec![0u8; max_len];
        let mut read = 0u32;
        let overlapped_ptr = &raw mut overlapped;
        // SAFETY: `h.0` is a live overlapped Win32 handle; `buf` and `overlapped` are accessed
        // exclusively through `overlapped_ptr` until `GetOverlappedResult(..., 1)` completes.
        let ok = unsafe {
            ReadFile(
                h.0,
                buf.as_mut_ptr().cast::<c_void>(),
                max_len as u32,
                ptr::null_mut(),
                overlapped_ptr,
            )
        };
        if ok != 0 {
            // SAFETY: `overlapped_ptr` was submitted above and I/O completed synchronously.
            if unsafe { GetOverlappedResult(h.0, overlapped_ptr, &mut read, 1) } == 0 {
                return Err(HidError::from(std::io::Error::last_os_error()));
            }
            buf.truncate(read as usize);
            return Ok(buf);
        }

        // SAFETY: `GetLastError` reads the calling thread's Win32 error code.
        let err_code = unsafe { GetLastError() };
        if err_code != ERROR_IO_PENDING {
            return Err(HidError::from(std::io::Error::from_raw_os_error(err_code as i32)));
        }

        let wait_ms = timeout_ms.map_or(INFINITE, |ms| ms.min(INFINITE - 1));
        // SAFETY: `event.0` is a valid manual-reset Win32 event handle.
        let wait_rc = unsafe { WaitForSingleObject(event.0, wait_ms) };
        if wait_rc == WAIT_OBJECT_0 {
            // SAFETY: `overlapped_ptr` and `buf` are still live; `wait = 1` ensures I/O completion.
            if unsafe { GetOverlappedResult(h.0, overlapped_ptr, &mut read, 1) } == 0 {
                return Err(HidError::from(std::io::Error::last_os_error()));
            }
            buf.truncate(read as usize);
            return Ok(buf);
        }

        let wait_err = if wait_rc != WAIT_TIMEOUT {
            Some(std::io::Error::last_os_error())
        } else {
            None
        };

        // Cancel pending I/O and ALWAYS wait for completion through `overlapped_ptr` (never a
        // shared `&overlapped`) before dropping `buf` and `overlapped`.
        // SAFETY: `h.0` and `overlapped_ptr` are valid; `GetOverlappedResult(..., 1)` guarantees
        // the kernel will not write to `buf` or `overlapped` after this function returns.
        unsafe {
            let _ = CancelIoEx(h.0, overlapped_ptr);
            let completed = GetOverlappedResult(h.0, overlapped_ptr, &mut read, 1);
            if completed != 0 && wait_rc == WAIT_TIMEOUT && read > 0 {
                buf.truncate(read as usize);
                return Ok(buf);
            }
        }

        if wait_rc == WAIT_TIMEOUT {
            return Err(HidError::Timeout(format!(
                "timed out waiting {} ms for HID input report on '{}'",
                timeout_ms.unwrap_or(0),
                self.path
            )));
        }
        Err(HidError::from(wait_err.unwrap_or_else(std::io::Error::last_os_error)))
    }

    /// Writes an Output report via overlapped `WriteFile`.
    pub fn write_report(&self, data: &[u8]) -> Result<u32> {
        if data.is_empty() || data.len() > MAX_OUTPUT_REPORT_LEN {
            return Err(HidError::InvalidArgument(format!(
                "output report length must be in 1..={MAX_OUTPUT_REPORT_LEN} (got {})",
                data.len()
            )));
        }
        let h = self.acquire_handle()?;
        let event = create_overlapped_event()?;
        let mut overlapped = Overlapped {
            internal: 0,
            internal_high: 0,
            offset: 0,
            offset_high: 0,
            h_event: event.0,
        };
        let mut written = 0u32;
        let overlapped_ptr = &raw mut overlapped;
        // SAFETY: `h.0` is a valid open Win32 handle; `data` and `overlapped` remain alive and
        // accessed only through `overlapped_ptr` until `GetOverlappedResult(..., 1)` returns.
        let ok = unsafe {
            WriteFile(
                h.0,
                data.as_ptr().cast::<c_void>(),
                data.len() as u32,
                ptr::null_mut(),
                overlapped_ptr,
            )
        };
        if ok != 0 {
            // SAFETY: `overlapped_ptr` completed synchronously.
            if unsafe { GetOverlappedResult(h.0, overlapped_ptr, &mut written, 1) } == 0 {
                return Err(HidError::from(std::io::Error::last_os_error()));
            }
            return Ok(written);
        }
        // SAFETY: `GetLastError` reads the calling thread's Win32 error code.
        let err_code = unsafe { GetLastError() };
        if err_code != ERROR_IO_PENDING {
            return Err(HidError::from(std::io::Error::from_raw_os_error(err_code as i32)));
        }
        // SAFETY: Wait for overlapped write completion before returning and releasing `data`/`overlapped`.
        if unsafe { GetOverlappedResult(h.0, overlapped_ptr, &mut written, 1) } == 0 {
            return Err(HidError::from(std::io::Error::last_os_error()));
        }
        Ok(written)
    }

    /// Sends a Feature report via `HidD_SetFeature`.
    pub fn send_feature_report(&self, data: &[u8]) -> Result<u32> {
        if data.is_empty() || data.len() > 4_096 {
            return Err(HidError::InvalidArgument(format!(
                "feature report length must be in 1..=4096 (got {})",
                data.len()
            )));
        }
        let h = self.acquire_handle()?;
        // SAFETY: `h.0` is valid; `data` is readable for `data.len()` bytes.
        let ok = unsafe { HidD_SetFeature(h.0, data.as_ptr().cast::<c_void>(), data.len() as u32) };
        if ok == 0 {
            return Err(HidError::from(std::io::Error::last_os_error()));
        }
        Ok(data.len() as u32)
    }

    /// Reads a Feature report via `HidD_GetFeature`.
    pub fn get_feature_report(&self, report_id: u8, length: usize) -> Result<Vec<u8>> {
        if length == 0 || length > 4_096 {
            return Err(HidError::InvalidArgument(format!(
                "feature report length must be in 1..=4096 (got {length})"
            )));
        }
        let h = self.acquire_handle()?;
        let mut buf = vec![0u8; length];
        buf[0] = report_id;
        // SAFETY: `h.0` is valid; `buf` has `length` writable bytes with `buf[0] = report_id`.
        let ok = unsafe { HidD_GetFeature(h.0, buf.as_mut_ptr().cast::<c_void>(), buf.len() as u32) };
        if ok == 0 {
            return Err(HidError::from(std::io::Error::last_os_error()));
        }
        Ok(buf)
    }

    /// Triggers force-feedback rumble (returns `ERR_HID_UNAVAILABLE` on generic Win32 HID).
    pub fn rumble(&self, command: RumbleCommand) -> Result<()> {
        if !self.is_open() {
            return Err(HidError::Closed);
        }
        send_rumble(&self.path, command)
    }

    /// Closes the underlying Win32 `HANDLE` cleanly (idempotent).
    pub fn close(&mut self) -> Result<()> {
        let mut guard = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = guard.take();
        Ok(())
    }
}

/// Force-feedback rumble helper on Windows (returns `ERR_HID_UNAVAILABLE`).
pub fn send_rumble(device_path: &str, command: RumbleCommand) -> Result<()> {
    command.validate()?;
    Err(HidError::Unavailable(format!(
        "generic HID rumble is unavailable on Windows for '{device_path}'"
    )))
}
