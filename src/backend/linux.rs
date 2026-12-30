//! Pure-Rust Linux HID backend using `/sys/class/hidraw`, `/dev/hidraw*`, and `evdev` `FF_RUMBLE`.

#![deny(unsafe_op_in_unsafe_fn)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use crate::descriptor::{HidReportDescriptor, ReportKind, parse_report_descriptor};
use crate::error::{HidError, Result};
use crate::gamepad::RumbleCommand;
use crate::types::{HidBusType, HidDeviceInfo, encode_hex};

const SYS_HIDRAW_DIR: &str = "/sys/class/hidraw";
const HID_MAX_DESCRIPTOR_SIZE: usize = 4_096;
const MAX_FEATURE_REPORT_LEN: usize = 4_096;
const MAX_OUTPUT_REPORT_LEN: usize = 65_536;
const MAX_ACTIVE_RUMBLE_DEVICES: usize = 32;
const RUMBLE_GRACE_MS: u64 = 50;

#[cfg(any(
    target_arch = "mips",
    target_arch = "mips32r6",
    target_arch = "mips64",
    target_arch = "mips64r6",
    target_arch = "powerpc",
    target_arch = "powerpc64",
    target_arch = "sparc",
    target_arch = "sparc64"
))]
const IOC_SIZEBITS: u32 = 13;
#[cfg(not(any(
    target_arch = "mips",
    target_arch = "mips32r6",
    target_arch = "mips64",
    target_arch = "mips64r6",
    target_arch = "powerpc",
    target_arch = "powerpc64",
    target_arch = "sparc",
    target_arch = "sparc64"
)))]
const IOC_SIZEBITS: u32 = 14;

#[cfg(any(
    target_arch = "mips",
    target_arch = "mips32r6",
    target_arch = "mips64",
    target_arch = "mips64r6",
    target_arch = "powerpc",
    target_arch = "powerpc64",
    target_arch = "sparc",
    target_arch = "sparc64"
))]
const IOC_WRITE: u32 = 4;
#[cfg(not(any(
    target_arch = "mips",
    target_arch = "mips32r6",
    target_arch = "mips64",
    target_arch = "mips64r6",
    target_arch = "powerpc",
    target_arch = "powerpc64",
    target_arch = "sparc",
    target_arch = "sparc64"
)))]
const IOC_WRITE: u32 = 1;

const IOC_READ: u32 = 2;

const IOC_NRSHIFT: u32 = 0;
const IOC_TYPESHIFT: u32 = 8;
const IOC_SIZESHIFT: u32 = 16;
const IOC_DIRSHIFT: u32 = IOC_SIZESHIFT + IOC_SIZEBITS;

const fn linux_ioc(dir: u32, ty: u8, nr: u8, size: usize) -> libc::Ioctl {
    ((dir << IOC_DIRSHIFT)
        | ((ty as u32) << IOC_TYPESHIFT)
        | ((nr as u32) << IOC_NRSHIFT)
        | ((size as u32) << IOC_SIZESHIFT)) as libc::Ioctl
}

const fn hidiocgrdescsize() -> libc::Ioctl {
    linux_ioc(IOC_READ, b'H', 0x01, std::mem::size_of::<libc::c_int>())
}

const fn hidiocgrdesc() -> libc::Ioctl {
    linux_ioc(IOC_READ, b'H', 0x02, std::mem::size_of::<HidrawReportDescriptor>())
}

const fn hidiocsfeature(len: usize) -> libc::Ioctl {
    linux_ioc(IOC_WRITE | IOC_READ, b'H', 0x06, len)
}

const fn hidiocgfeature(len: usize) -> libc::Ioctl {
    linux_ioc(IOC_WRITE | IOC_READ, b'H', 0x07, len)
}

const EV_FF: u16 = 0x15;
const FF_RUMBLE: u16 = 0x50;

const fn eviocgbit(ev: u16, len: usize) -> libc::Ioctl {
    linux_ioc(IOC_READ, b'E', (0x20 + ev) as u8, len)
}

const fn eviocsff() -> libc::Ioctl {
    linux_ioc(IOC_WRITE, b'E', 0x80, std::mem::size_of::<libc::ff_effect>())
}

#[repr(C)]
struct HidrawReportDescriptor {
    size: u32,
    value: [u8; HID_MAX_DESCRIPTOR_SIZE],
}

/// Parsed fields from a Linux `/sys/class/hidraw/hidraw*/device/uevent` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinuxHidUevent {
    /// Transport bus type decoded from `HID_ID`.
    pub bus_type: Option<HidBusType>,
    /// 16-bit Vendor ID decoded from `HID_ID`.
    pub vendor_id: u16,
    /// 16-bit Product ID decoded from `HID_ID`.
    pub product_id: u16,
    /// Device display name from `HID_NAME`.
    pub name: String,
    /// Physical path string from `HID_PHYS`, if present.
    pub phys: Option<String>,
    /// Unique serial string from `HID_UNIQ`, if present.
    pub serial_number: Option<String>,
}

/// Parses Linux `hidraw` `device/uevent` key-value lines.
pub fn parse_linux_uevent(content: &str) -> LinuxHidUevent {
    let mut map: BTreeMap<&str, &str> = BTreeMap::new();
    for line in content.lines() {
        if let Some((key, val)) = line.split_once('=') {
            map.insert(key.trim(), val.trim());
        }
    }

    let mut out = LinuxHidUevent::default();
    if let Some(&hid_id) = map.get("HID_ID") {
        let mut parts = hid_id.split(':');
        if let (Some(bus_hex), Some(vid_hex), Some(pid_hex)) = (parts.next(), parts.next(), parts.next()) {
            if let Ok(bus) = u32::from_str_radix(bus_hex, 16) {
                out.bus_type = Some(match bus {
                    0x0003 => HidBusType::Usb,
                    0x0005 => HidBusType::Bluetooth,
                    0x0018 => HidBusType::I2c,
                    0x001C => HidBusType::Spi,
                    0x0006 => HidBusType::Virtual,
                    _ => HidBusType::Unknown,
                });
            }
            if let Ok(vid) = u32::from_str_radix(vid_hex, 16) {
                out.vendor_id = (vid & 0xFFFF) as u16;
            }
            if let Ok(pid) = u32::from_str_radix(pid_hex, 16) {
                out.product_id = (pid & 0xFFFF) as u16;
            }
        }
    }

    if let Some(&name) = map.get("HID_NAME") {
        out.name = name.to_owned();
    }
    if let Some(&phys) = map.get("HID_PHYS")
        && !phys.is_empty()
    {
        out.phys = Some(phys.to_owned());
    }
    if let Some(&uniq) = map.get("HID_UNIQ")
        && !uniq.is_empty()
    {
        out.serial_number = Some(uniq.to_owned());
    }
    out
}

fn validate_hidraw_path(path: &str) -> Result<&str> {
    if path.contains('\0') {
        return Err(HidError::InvalidArgument("HID device path cannot contain NUL bytes".to_owned()));
    }
    let Some(suffix) = path.strip_prefix("/dev/hidraw") else {
        return Err(HidError::InvalidArgument(format!(
            "Linux HID path must be a '/dev/hidraw<N>' device node (got '{path}')"
        )));
    };
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return Err(HidError::InvalidArgument(format!(
            "Linux HID path must be a '/dev/hidraw<N>' device node (got '{path}')"
        )));
    }
    Ok(&path["/dev/".len()..])
}

fn validate_evdev_path(path: &str) -> Option<&str> {
    if path.contains('\0') {
        return None;
    }
    let suffix = path.strip_prefix("/dev/input/event")?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(&path["/dev/input/".len()..])
}

fn read_sysfs_dev_numbers(path: &Path) -> Option<(u32, u32)> {
    let text = fs::read_to_string(path).ok()?;
    let (maj_s, min_s) = text.trim().split_once(':')?;
    let major = maj_s.parse::<u32>().ok()?;
    let minor = min_s.parse::<u32>().ok()?;
    Some((major, minor))
}

fn verify_char_device_fd(fd: libc::c_int, expected_dev: Option<(u32, u32)>) -> Result<()> {
    let mut stat: libc::stat =
        // SAFETY: `libc::stat` is a plain C POD struct valid for zero-initialization.
        unsafe { std::mem::zeroed() };
    // SAFETY: `fd` is a live open descriptor and `&mut stat` is a valid writable `libc::stat`.
    if unsafe { libc::fstat(fd, &mut stat) } != 0 {
        return Err(HidError::from(std::io::Error::last_os_error()));
    }
    if (stat.st_mode & libc::S_IFMT) != libc::S_IFCHR {
        return Err(HidError::InvalidArgument(
            "target path is not a Linux character device".to_owned(),
        ));
    }
    if let Some((exp_maj, exp_min)) = expected_dev {
        let actual_maj = libc::major(stat.st_rdev);
        let actual_min = libc::minor(stat.st_rdev);
        if actual_maj != exp_maj || actual_min != exp_min {
            return Err(HidError::InvalidArgument(format!(
                "device major:minor {actual_maj}:{actual_min} does not match sysfs HID node {exp_maj}:{exp_min}"
            )));
        }
    }
    Ok(())
}

/// Enumerates all HID devices visible under `/sys/class/hidraw`.
pub fn list_devices() -> Result<Vec<HidDeviceInfo>> {
    let dir = Path::new(SYS_HIDRAW_DIR);
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(Vec::new());
    };

    let mut names: Vec<String> = entries
        .filter_map(std::result::Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            name.strip_prefix("hidraw")
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    names.sort();

    let mut devices = Vec::with_capacity(names.len());
    for name in names {
        if let Some(info) = probe_hidraw_sysfs(&name) {
            devices.push(info);
        }
    }
    Ok(devices)
}

fn probe_hidraw_sysfs(hidraw_name: &str) -> Option<HidDeviceInfo> {
    let sys_dev = Path::new(SYS_HIDRAW_DIR).join(hidraw_name).join("device");
    let uevent_text = fs::read_to_string(sys_dev.join("uevent")).ok()?;
    let parsed = parse_linux_uevent(&uevent_text);

    let report_desc_bytes = fs::read(sys_dev.join("report_descriptor")).ok();
    let (usage_page, usage, report_descriptor_hex) = match report_desc_bytes {
        Some(ref bytes) if !bytes.is_empty() => {
            let hex = encode_hex(bytes);
            match parse_report_descriptor(bytes) {
                Ok(desc) => (desc.primary_usage_page, desc.primary_usage, Some(hex)),
                Err(_) => (0, 0, Some(hex)),
            }
        },
        _ => (0, 0, None),
    };

    let (manufacturer, interface_number) = probe_usb_ancestry(&sys_dev);
    let dev_path = format!("/dev/{hidraw_name}");
    let display_name = if parsed.name.is_empty() {
        hidraw_name.to_owned()
    } else {
        parsed.name
    };

    Some(HidDeviceInfo {
        path: dev_path,
        vendor_id: parsed.vendor_id,
        product_id: parsed.product_id,
        bus_type: parsed.bus_type.unwrap_or(HidBusType::Unknown),
        name: display_name,
        manufacturer,
        serial_number: parsed.serial_number,
        usage_page,
        usage,
        interface_number,
        report_descriptor_hex,
    })
}

fn probe_usb_ancestry(sys_dev: &Path) -> (Option<String>, i32) {
    let Ok(canonical) = fs::canonicalize(sys_dev) else {
        return (None, -1);
    };

    let mut manufacturer: Option<String> = None;
    let mut interface_number: i32 = -1;

    let mut cursor: Option<&Path> = Some(canonical.as_path());
    for _ in 0..5 {
        let Some(dir) = cursor else {
            break;
        };
        if interface_number < 0
            && let Ok(text) = fs::read_to_string(dir.join("bInterfaceNumber"))
            && let Ok(num) = i32::from_str_radix(text.trim(), 16)
        {
            interface_number = num;
        }
        if manufacturer.is_none()
            && let Ok(text) = fs::read_to_string(dir.join("manufacturer"))
        {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                manufacturer = Some(trimmed.to_owned());
            }
        }
        if manufacturer.is_some() && interface_number >= 0 {
            break;
        }
        cursor = dir.parent();
    }

    (manufacturer, interface_number)
}

/// Open Linux `/dev/hidraw*` device handle.
pub struct HidDeviceHandle {
    path: String,
    info: HidDeviceInfo,
    parsed_descriptor: Option<HidReportDescriptor>,
    file: Mutex<Option<Arc<File>>>,
}

impl HidDeviceHandle {
    /// Opens an enumerated Linux `/dev/hidraw*` device node.
    pub fn open(path: &str) -> Result<Self> {
        let hidraw_name = validate_hidraw_path(path)?;

        let info = probe_hidraw_sysfs(hidraw_name).ok_or_else(|| {
            HidError::NotFound(format!("HID device '{path}' is not registered under {SYS_HIDRAW_DIR}"))
        })?;
        let expected_dev = read_sysfs_dev_numbers(&Path::new(SYS_HIDRAW_DIR).join(hidraw_name).join("dev"))
            .ok_or_else(|| {
            HidError::NotFound(format!("HID device '{path}' has no sysfs major:minor entry"))
        })?;

        let file = match OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        {
            Ok(f) => f,
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)?,
            Err(err) => return Err(HidError::from(err)),
        };

        verify_char_device_fd(file.as_raw_fd(), Some(expected_dev))?;

        let parsed_descriptor = info
            .report_descriptor_hex
            .as_deref()
            .and_then(|hex| crate::types::decode_hex(hex).ok())
            .and_then(|bytes| parse_report_descriptor(&bytes).ok());

        Ok(Self {
            path: path.to_owned(),
            info,
            parsed_descriptor,
            file: Mutex::new(Some(Arc::new(file))),
        })
    }

    fn acquire_file(&self) -> Result<Arc<File>> {
        let guard = self
            .file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().map(Arc::clone).ok_or(HidError::Closed)
    }

    fn prepare_hidraw_buffer<'a>(&self, kind: ReportKind, data: &'a [u8]) -> (Cow<'a, [u8]>, bool) {
        if let Some(desc) = &self.parsed_descriptor
            && !desc.uses_report_ids
            && desc
                .layouts
                .iter()
                .any(|l| l.report_kind == kind && l.report_id == 0 && l.byte_length as usize == data.len())
        {
            let mut prefixed = Vec::with_capacity(data.len() + 1);
            prefixed.push(0u8);
            prefixed.extend_from_slice(data);
            return (Cow::Owned(prefixed), true);
        }
        (Cow::Borrowed(data), false)
    }

    /// Returns the opened device path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns whether the handle is still open.
    pub fn is_open(&self) -> bool {
        let guard = self
            .file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.is_some()
    }

    /// Returns the device metadata captured at open time.
    pub fn info(&self) -> Result<HidDeviceInfo> {
        if !self.is_open() {
            return Err(HidError::Closed);
        }
        Ok(self.info.clone())
    }

    /// Reads the raw binary HID Report Descriptor via `HIDIOCGRDESC` ioctl (falling back to sysfs).
    pub fn report_descriptor_bytes(&self) -> Result<Vec<u8>> {
        let file = self.acquire_file()?;
        let fd = file.as_raw_fd();

        let mut desc_size: libc::c_int = 0;
        // SAFETY: `fd` is a live open `/dev/hidraw*` file descriptor owned by `file`, and
        // `&mut desc_size` is a valid aligned `c_int` pointer matching `HIDIOCGRDESCSIZE`.
        let rc_size = unsafe { libc::ioctl(fd, hidiocgrdescsize(), &mut desc_size) };
        if rc_size == 0 && desc_size > 0 && (desc_size as usize) <= HID_MAX_DESCRIPTOR_SIZE {
            let mut desc = HidrawReportDescriptor {
                size: desc_size as u32,
                value: [0u8; HID_MAX_DESCRIPTOR_SIZE],
            };
            // SAFETY: `fd` is a live open `/dev/hidraw*` file descriptor, and `&mut desc` points
            // to a properly initialized `#[repr(C)] HidrawReportDescriptor` matching Linux's
            // `hidraw_report_descriptor` ABI for `HIDIOCGRDESC`.
            let rc_desc = unsafe { libc::ioctl(fd, hidiocgrdesc(), &mut desc) };
            if rc_desc == 0 {
                let len = (desc.size as usize).min(HID_MAX_DESCRIPTOR_SIZE);
                return Ok(desc.value[..len].to_vec());
            }
        }

        if let Some(hex) = &self.info.report_descriptor_hex {
            return crate::types::decode_hex(hex);
        }
        Err(HidError::Unavailable(format!(
            "unable to read HID report descriptor from '{}'",
            self.path
        )))
    }

    /// Reads an Input report from `/dev/hidraw*`, waiting up to `timeout_ms` milliseconds.
    pub fn read_report(&self, timeout_ms: Option<u32>, max_len: usize) -> Result<Vec<u8>> {
        if max_len == 0 || max_len > 65_536 {
            return Err(HidError::InvalidArgument(format!(
                "max_len must be in 1..=65536 (got {max_len})"
            )));
        }
        let file = self.acquire_file()?;
        let fd = file.as_raw_fd();
        let deadline = timeout_ms.map(|ms| Instant::now() + Duration::from_millis(u64::from(ms)));
        let mut buf = vec![0u8; max_len];

        loop {
            let poll_timeout = match deadline {
                Some(dl) => {
                    let now = Instant::now();
                    if now >= dl {
                        // One final non-blocking poll check when timeout_ms == 0 before timing out.
                        0
                    } else {
                        dl.saturating_duration_since(now)
                            .as_millis()
                            .min(i32::MAX as u128) as i32
                    }
                },
                None => -1,
            };

            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `pfd` points to a valid single `libc::pollfd` element for a live `fd`.
            let ready = unsafe { libc::poll(&mut pfd, 1, poll_timeout) };
            if ready < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    if let Some(dl) = deadline
                        && Instant::now() >= dl
                    {
                        return Err(HidError::Timeout(format!(
                            "timed out waiting {} ms for HID input report on '{}'",
                            timeout_ms.unwrap_or(0),
                            self.path
                        )));
                    }
                    continue;
                }
                return Err(HidError::from(err));
            }
            if ready == 0 {
                return Err(HidError::Timeout(format!(
                    "timed out waiting {} ms for HID input report on '{}'",
                    timeout_ms.unwrap_or(0),
                    self.path
                )));
            }
            if (pfd.revents & libc::POLLIN) == 0
                && (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0
            {
                return Err(HidError::Io(format!(
                    "HID device '{}' disconnected or errored during poll",
                    self.path
                )));
            }

            match (&*file).read(&mut buf) {
                Ok(n) => {
                    buf.truncate(n);
                    return Ok(buf);
                },
                Err(err)
                    if err.kind() == std::io::ErrorKind::WouldBlock
                        || err.kind() == std::io::ErrorKind::Interrupted =>
                {
                    if let Some(dl) = deadline
                        && Instant::now() >= dl
                    {
                        return Err(HidError::Timeout(format!(
                            "timed out waiting {} ms for HID input report on '{}'",
                            timeout_ms.unwrap_or(0),
                            self.path
                        )));
                    }
                },
                Err(err) => return Err(HidError::from(err)),
            }
        }
    }

    /// Writes an Output report to `/dev/hidraw*` and returns the number of bytes written.
    pub fn write_report(&self, data: &[u8]) -> Result<u32> {
        if data.is_empty() || data.len() > MAX_OUTPUT_REPORT_LEN {
            return Err(HidError::InvalidArgument(format!(
                "output report length must be in 1..={MAX_OUTPUT_REPORT_LEN} (got {})",
                data.len()
            )));
        }
        let file = self.acquire_file()?;
        let (wire, prepended_zero) = self.prepare_hidraw_buffer(ReportKind::Output, data);
        let written = (&*file).write(&wire)?;
        let reported = if prepended_zero {
            written.saturating_sub(1)
        } else {
            written
        };
        Ok(u32::try_from(reported).unwrap_or(u32::MAX))
    }

    /// Sends a Feature report via Linux `HIDIOCSFEATURE` ioctl.
    pub fn send_feature_report(&self, data: &[u8]) -> Result<u32> {
        if data.is_empty() || data.len() > MAX_FEATURE_REPORT_LEN {
            return Err(HidError::InvalidArgument(format!(
                "feature report length must be in 1..={MAX_FEATURE_REPORT_LEN} (got {})",
                data.len()
            )));
        }
        let file = self.acquire_file()?;
        let (wire, prepended_zero) = self.prepare_hidraw_buffer(ReportKind::Feature, data);
        if wire.len() > MAX_FEATURE_REPORT_LEN {
            return Err(HidError::InvalidArgument(format!(
                "feature report length {} exceeds maximum {MAX_FEATURE_REPORT_LEN}",
                wire.len()
            )));
        }
        let fd = file.as_raw_fd();
        let req = hidiocsfeature(wire.len());

        // SAFETY: `fd` is a valid open `/dev/hidraw*` descriptor, `wire.as_ptr()` is valid for
        // `wire.len()` readable bytes, and `req` encodes that exact length for `HIDIOCSFEATURE`.
        let rc = unsafe { libc::ioctl(fd, req, wire.as_ptr()) };
        if rc < 0 {
            return Err(HidError::from(std::io::Error::last_os_error()));
        }
        let reported = if prepended_zero {
            (rc as u32).saturating_sub(1)
        } else {
            rc as u32
        };
        Ok(reported)
    }

    /// Requests a Feature report via Linux `HIDIOCGFEATURE` ioctl.
    pub fn get_feature_report(&self, report_id: u8, length: usize) -> Result<Vec<u8>> {
        if length == 0 || length > MAX_FEATURE_REPORT_LEN {
            return Err(HidError::InvalidArgument(format!(
                "feature report length must be in 1..={MAX_FEATURE_REPORT_LEN} (got {length})"
            )));
        }
        let file = self.acquire_file()?;
        let fd = file.as_raw_fd();

        let mut buf = vec![0u8; length];
        buf[0] = report_id;
        let req = hidiocgfeature(buf.len());

        // SAFETY: `fd` is a valid open `/dev/hidraw*` descriptor, `buf.as_mut_ptr()` is valid for
        // `buf.len()` writable bytes with `buf[0]` initialized to `report_id`, matching Linux's
        // `HIDIOCGFEATURE` ioctl contract.
        let rc = unsafe { libc::ioctl(fd, req, buf.as_mut_ptr()) };
        if rc < 0 {
            return Err(HidError::from(std::io::Error::last_os_error()));
        }
        let actual = (rc as usize).min(buf.len());
        buf.truncate(actual);
        Ok(buf)
    }

    /// Triggers dual-motor `FF_RUMBLE` via the sibling Linux `evdev` node when accessible.
    pub fn rumble(&self, command: RumbleCommand) -> Result<()> {
        if !self.is_open() {
            return Err(HidError::Closed);
        }
        send_rumble(&self.path, command)
    }

    /// Closes the underlying `/dev/hidraw*` descriptor cleanly (idempotent).
    pub fn close(&mut self) -> Result<()> {
        let mut guard = self
            .file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = guard.take();
        Ok(())
    }
}

struct ActiveRumbleEntry {
    _file: File,
    expires_at: Instant,
}

struct ActiveRumbleRegistry {
    entries: Mutex<BTreeMap<PathBuf, ActiveRumbleEntry>>,
    cvar: Condvar,
}

impl ActiveRumbleRegistry {
    fn global() -> &'static Arc<Self> {
        static INSTANCE: OnceLock<Arc<ActiveRumbleRegistry>> = OnceLock::new();
        INSTANCE.get_or_init(|| {
            let reg = Arc::new(Self {
                entries: Mutex::new(BTreeMap::new()),
                cvar: Condvar::new(),
            });
            let bg = Arc::clone(&reg);
            let _ = thread::Builder::new()
                .name("hid-device-rumble-reaper".to_owned())
                .spawn(move || rumble_reaper_loop(bg));
            reg
        })
    }

    fn clear_path(&self, path: &Path) {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = guard.remove(path);
    }

    fn hold(&self, path: PathBuf, file: File, duration_ms: u64) {
        let expires_at = Instant::now() + Duration::from_millis(duration_ms.saturating_add(RUMBLE_GRACE_MS));
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() >= MAX_ACTIVE_RUMBLE_DEVICES
            && !guard.contains_key(&path)
            && let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, entry)| entry.expires_at)
                .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        }
        guard.insert(
            path,
            ActiveRumbleEntry {
                _file: file,
                expires_at,
            },
        );
        self.cvar.notify_all();
    }
}

fn rumble_reaper_loop(registry: Arc<ActiveRumbleRegistry>) {
    let mut guard = registry
        .entries
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    loop {
        let now = Instant::now();
        guard.retain(|_, entry| entry.expires_at > now);

        let next_deadline = guard.values().map(|e| e.expires_at).min();
        guard = match next_deadline {
            None => registry
                .cvar
                .wait(guard)
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            Some(deadline) => {
                let wait_dur = deadline.saturating_duration_since(Instant::now());
                let (next_guard, _) = registry
                    .cvar
                    .wait_timeout(guard, wait_dur)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                next_guard
            },
        };
    }
}

fn evdev_supports_ff_rumble(fd: libc::c_int) -> bool {
    let mut ff_bits = [0 as libc::c_ulong; 4];
    let byte_len = std::mem::size_of_val(&ff_bits);
    // SAFETY: `fd` is a valid open `/dev/input/event*` character device descriptor and `ff_bits`
    // provides `byte_len` writable bytes matching `EVIOCGBIT(EV_FF, byte_len)` in native word order.
    let rc_bits = unsafe { libc::ioctl(fd, eviocgbit(EV_FF, byte_len), ff_bits.as_mut_ptr()) };
    if rc_bits < 0 {
        return false;
    }

    let bits_per_word = libc::c_ulong::BITS as usize;
    let bit_idx = usize::from(FF_RUMBLE);
    let word_idx = bit_idx / bits_per_word;
    let bit_mask = (1 as libc::c_ulong) << (bit_idx % bits_per_word);
    ff_bits.get(word_idx).is_some_and(|word| (*word & bit_mask) != 0)
}

/// Sends a Linux `evdev` `FF_RUMBLE` effect to the sibling input event node for a `/dev/hidraw*`
/// or `/dev/input/event*` path. Returns [`HidError::Unavailable`] when no force-feedback device
/// is accessible or `FF_RUMBLE` is unsupported.
pub fn send_rumble(device_path: &str, command: RumbleCommand) -> Result<()> {
    command.validate()?;

    let candidates = resolve_evdev_candidates(device_path);
    if candidates.is_empty() {
        return Err(HidError::Unavailable(format!(
            "no Linux evdev force-feedback node found for '{device_path}'"
        )));
    }

    let mut chosen: Option<(PathBuf, File)> = None;
    let mut last_open_error: Option<String> = None;

    for candidate in candidates {
        let file = match OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&candidate)
        {
            Ok(f) => f,
            Err(err) => {
                last_open_error = Some(format!("cannot open '{}': {err}", candidate.display()));
                continue;
            },
        };
        if verify_char_device_fd(file.as_raw_fd(), None).is_err() {
            continue;
        }
        if evdev_supports_ff_rumble(file.as_raw_fd()) {
            chosen = Some((candidate, file));
            break;
        }
    }

    let Some((event_path, mut file)) = chosen else {
        let detail = last_open_error.unwrap_or_else(|| {
            format!("no sibling evdev node for '{device_path}' supports FF_RUMBLE force feedback")
        });
        return Err(HidError::Unavailable(detail));
    };

    // Release any previously held rumble fd for this device so the old effect stops cleanly.
    ActiveRumbleRegistry::global().clear_path(&event_path);

    let strong = (command.strong_magnitude * f64::from(u16::MAX)).round() as u16;
    let weak = (command.weak_magnitude * f64::from(u16::MAX)).round() as u16;
    let duration = u16::try_from(command.duration_ms).unwrap_or(u16::MAX);
    let should_play = duration > 0 && (strong > 0 || weak > 0);

    // SAFETY: `libc::ff_effect` is a C POD struct whose zero-initialized bit pattern is valid;
    // zeroing guarantees no uninitialized padding bytes are passed to the kernel.
    let mut effect: libc::ff_effect = unsafe { std::mem::zeroed() };
    effect.type_ = FF_RUMBLE;
    effect.id = -1;
    effect.direction = 0;
    effect.trigger = libc::ff_trigger {
        button: 0,
        interval: 0,
    };
    effect.replay = libc::ff_replay {
        length: duration,
        delay: 0,
    };

    const {
        assert!(std::mem::size_of::<libc::ff_rumble_effect>() <= std::mem::size_of_val(&[0u32; 7]));
    }
    let rumble_payload = libc::ff_rumble_effect {
        strong_magnitude: strong,
        weak_magnitude: weak,
    };
    // SAFETY: `effect.u` is at least 28 bytes (32-bit) / 32 bytes (64-bit) with alignment >= 4,
    // which fits `libc::ff_rumble_effect` (4 bytes, align 2) at offset 0 of the kernel union.
    unsafe {
        std::ptr::write((&raw mut effect.u).cast::<libc::ff_rumble_effect>(), rumble_payload);
    }

    let fd = file.as_raw_fd();
    // SAFETY: `fd` is a valid open `/dev/input/event*` character device descriptor and `&mut effect`
    // points to a fully initialized `libc::ff_effect` matching `<linux/input.h>` `struct ff_effect`.
    let rc_upload = unsafe { libc::ioctl(fd, eviocsff(), &mut effect) };
    if rc_upload < 0 {
        return Err(HidError::Unavailable(format!(
            "failed to upload FF_RUMBLE effect to '{}': {}",
            event_path.display(),
            std::io::Error::last_os_error()
        )));
    }

    // Build the exact `libc::input_event` byte representation in a zeroed byte array so any
    // ABI padding bytes (e.g. inside `timeval` on sparc64) are guaranteed initialized.
    let mut raw_bytes = [0u8; std::mem::size_of::<libc::input_event>()];
    let type_off = std::mem::offset_of!(libc::input_event, type_);
    let code_off = std::mem::offset_of!(libc::input_event, code);
    let value_off = std::mem::offset_of!(libc::input_event, value);
    raw_bytes[type_off..type_off + 2].copy_from_slice(&EV_FF.to_ne_bytes());
    raw_bytes[code_off..code_off + 2].copy_from_slice(&(effect.id as u16).to_ne_bytes());
    raw_bytes[value_off..value_off + 4].copy_from_slice(&i32::from(should_play).to_ne_bytes());
    file.write_all(&raw_bytes)?;

    if should_play {
        // Retain the evdev fd for the effect duration so Linux `input_ff_flush` does not cancel
        // playback immediately upon closing the descriptor.
        ActiveRumbleRegistry::global().hold(event_path, file, u64::from(duration));
    }

    Ok(())
}

fn resolve_evdev_candidates(device_path: &str) -> Vec<PathBuf> {
    if validate_evdev_path(device_path).is_some() {
        let path = PathBuf::from(device_path);
        return if path.exists() { vec![path] } else { Vec::new() };
    }

    let Ok(hidraw_name) = validate_hidraw_path(device_path) else {
        return Vec::new();
    };
    let input_root = Path::new(SYS_HIDRAW_DIR)
        .join(hidraw_name)
        .join("device")
        .join("input");
    let Ok(entries) = fs::read_dir(input_root) else {
        return Vec::new();
    };

    let mut nodes = Vec::new();
    for entry in entries.flatten() {
        let Ok(sub_entries) = fs::read_dir(entry.path()) else {
            continue;
        };
        for sub in sub_entries.flatten() {
            if let Ok(name) = sub.file_name().into_string()
                && let Some(suffix) = name.strip_prefix("event")
                && !suffix.is_empty()
                && suffix.bytes().all(|b| b.is_ascii_digit())
            {
                let dev_node = PathBuf::from("/dev/input").join(name);
                if dev_node.exists() {
                    nodes.push(dev_node);
                }
            }
        }
    }
    nodes.sort();
    nodes.dedup();
    nodes
}
