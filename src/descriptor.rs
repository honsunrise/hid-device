//! Pure-Rust USB HID 1.11 Report Descriptor parser and bit-exact report codec.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

#[cfg(feature = "nsh")]
use nsh_core::element::{JsObject, PropEnum};
use serde::{Deserialize, Serialize};

use crate::error::{HidError, Result};
use crate::types::decode_hex_bounded;
use crate::usage::{usage_name, usage_page_name};

const MAX_DESCRIPTOR_BYTES: usize = 65_536;
const MAX_COLLECTION_DEPTH: usize = 64;
const MAX_GLOBAL_STACK_DEPTH: usize = 64;
const MAX_REPORT_COUNT: u32 = 4_096;
const MAX_REPORT_BITS: u32 = 65_536 * 8;
const MAX_TOTAL_DESCRIPTOR_FIELDS: usize = 4_096;
const MAX_TOTAL_DESCRIPTOR_ELEMENTS: usize = 65_536;

/// Direction / class of a USB HID report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(PropEnum))]
pub enum ReportKind {
    /// Device-to-host Input report (`Main` item tag `0x8`).
    Input,
    /// Host-to-device Output report (`Main` item tag `0x9`).
    Output,
    /// Bidirectional Feature report (`Main` item tag `0xB`).
    Feature,
}

/// USB HID 1.11 Collection item kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(PropEnum))]
pub enum CollectionKind {
    /// Physical collection (`0x00`), grouping axes at a single geometric point.
    Physical,
    /// Application collection (`0x01`), e.g. Mouse, Keyboard, Gamepad.
    Application,
    /// Logical collection (`0x02`), forming a composite data structure.
    Logical,
    /// Report collection (`0x03`).
    Report,
    /// Named array collection (`0x04`).
    NamedArray,
    /// Usage switch collection (`0x05`).
    UsageSwitch,
    /// Usage modifier collection (`0x06`).
    UsageModifier,
    /// Vendor-defined collection (`0x80..=0xFF`).
    VendorDefined,
}

impl CollectionKind {
    fn from_raw(value: u32) -> Result<Self> {
        match value {
            0x00 => Ok(Self::Physical),
            0x01 => Ok(Self::Application),
            0x02 => Ok(Self::Logical),
            0x03 => Ok(Self::Report),
            0x04 => Ok(Self::NamedArray),
            0x05 => Ok(Self::UsageSwitch),
            0x06 => Ok(Self::UsageModifier),
            0x80..=0xFF => Ok(Self::VendorDefined),
            _ => Err(HidError::InvalidDescriptor(format!(
                "reserved HID Collection kind 0x{value:02X}"
            ))),
        }
    }
}

/// Decoded Main item flags (`Input`, `Output`, `Feature`) per USB HID 1.11 §6.2.2.5.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct HidItemFlags {
    /// Raw Main item bitmask.
    pub raw: u32,
    /// Bit 0: `Constant` (`true`) vs `Data` (`false`).
    pub is_constant: bool,
    /// Bit 1: `Variable` (`true`) vs `Array` (`false`).
    pub is_variable: bool,
    /// Bit 2: `Relative` (`true`) vs `Absolute` (`false`).
    pub is_relative: bool,
    /// Bit 3: `Wrap` (`true`) vs `No Wrap` (`false`).
    pub is_wrap: bool,
    /// Bit 4: `Non Linear` (`true`) vs `Linear` (`false`).
    pub is_non_linear: bool,
    /// Bit 5: `No Preferred` (`true`) vs `Preferred State` (`false`).
    pub has_no_preferred: bool,
    /// Bit 6: `Null State` (`true`) vs `No Null Position` (`false`).
    pub has_null_state: bool,
    /// Bit 7: `Volatile` (`true`) vs `Non Volatile` (`false`, Output/Feature only).
    pub is_volatile: bool,
    /// Bit 8: `Buffered Bytes` (`true`) vs `Bit Field` (`false`).
    pub is_buffered_bytes: bool,
}

impl HidItemFlags {
    /// Decodes a raw USB HID Main item flags integer.
    pub const fn from_raw(raw: u32) -> Self {
        Self {
            raw,
            is_constant: (raw & (1 << 0)) != 0,
            is_variable: (raw & (1 << 1)) != 0,
            is_relative: (raw & (1 << 2)) != 0,
            is_wrap: (raw & (1 << 3)) != 0,
            is_non_linear: (raw & (1 << 4)) != 0,
            has_no_preferred: (raw & (1 << 5)) != 0,
            has_null_state: (raw & (1 << 6)) != 0,
            is_volatile: (raw & (1 << 7)) != 0,
            is_buffered_bytes: (raw & (1 << 8)) != 0,
        }
    }
}

/// Node in the parsed HID Collection hierarchy (flat indexed tree for safe traversal & serialization).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct HidCollection {
    /// Zero-based collection identifier within [`HidReportDescriptor::collections`].
    pub id: u32,
    /// Parent collection identifier, or `None` for top-level collections.
    pub parent_id: Option<u32>,
    /// Nesting depth (`0` for top-level collections).
    pub depth: u32,
    /// Collection kind (`Application`, `Physical`, `Logical`, etc.).
    pub kind: CollectionKind,
    /// Resolved 16-bit Usage Page.
    pub usage_page: u16,
    /// Resolved 16-bit Usage ID.
    pub usage: u16,
    /// Display name of the Usage Page.
    pub usage_page_name: String,
    /// Display name of the Usage.
    pub usage_name: String,
    /// Direct child collection IDs.
    pub child_ids: Vec<u32>,
    /// Direct field indices belonging to this collection.
    pub field_indices: Vec<u32>,
}

/// A single Input, Output, or Feature Main item field in a parsed HID Report Descriptor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct HidField {
    /// Zero-based field index within [`HidReportDescriptor::fields`].
    pub index: u32,
    /// Enclosing collection ID, if defined inside a collection.
    pub collection_id: Option<u32>,
    /// Report kind (`Input`, `Output`, or `Feature`).
    pub report_kind: ReportKind,
    /// Report ID (`0` when the descriptor does not declare Report IDs).
    pub report_id: u16,
    /// Starting bit offset within the report payload (excluding any leading Report ID byte).
    pub bit_offset: u32,
    /// Size of each element in bits (`Report Size`).
    pub bit_size: u32,
    /// Number of elements in this Main item (`Report Count`).
    pub report_count: u32,
    /// Effective 16-bit Usage Page for this field.
    pub usage_page: u16,
    /// Display name of the effective Usage Page.
    pub usage_page_name: String,
    /// Resolved per-element full 32-bit usages (`(usage_page << 16) | usage`) for variable items,
    /// or declared usage list for array items.
    pub usages: Vec<u32>,
    /// Resolved Usage Minimum (full 32-bit `(page << 16) | usage`), if specified via range.
    pub usage_minimum: Option<u32>,
    /// Resolved Usage Maximum (full 32-bit `(page << 16) | usage`), if specified via range.
    pub usage_maximum: Option<u32>,
    /// Logical Minimum (signed).
    pub logical_minimum: i64,
    /// Logical Maximum (signed if `logical_minimum < 0`, otherwise unsigned).
    pub logical_maximum: i64,
    /// Whether bit values are interpreted as signed two's complement (`logical_minimum < 0`).
    pub is_signed: bool,
    /// Physical Minimum (0 if unspecified).
    pub physical_minimum: i64,
    /// Physical Maximum (0 if unspecified).
    pub physical_maximum: i64,
    /// Raw HID Unit descriptor value (`0` if unspecified).
    pub unit: u32,
    /// Decoded signed 4-bit Unit Exponent (`-8..=7`).
    pub unit_exponent: i32,
    /// Decoded Main item flags.
    pub flags: HidItemFlags,
}

impl HidField {
    /// Resolves the `(usage_page, usage)` pair for element `element_index` (`0..report_count`).
    pub fn element_usage(&self, element_index: u32) -> (u16, u16) {
        if self.flags.is_constant {
            return (self.usage_page, 0);
        }
        if !self.usages.is_empty() {
            let idx = (element_index as usize).min(self.usages.len() - 1);
            let full = self.usages[idx];
            return (((full >> 16) & 0xFFFF) as u16, (full & 0xFFFF) as u16);
        }
        if let (Some(min_u), Some(max_u)) = (self.usage_minimum, self.usage_maximum) {
            let page = ((min_u >> 16) & 0xFFFF) as u16;
            let min_id = min_u & 0xFFFF;
            let max_id = max_u & 0xFFFF;
            let resolved = min_id.saturating_add(element_index).min(max_id) as u16;
            return (page, resolved);
        }
        (self.usage_page, 0)
    }
}

/// Summary layout for one `(report_kind, report_id)` payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct HidReportLayout {
    /// Report kind (`Input`, `Output`, or `Feature`).
    pub report_kind: ReportKind,
    /// Report ID (`0` when `uses_report_ids` is `false`).
    pub report_id: u16,
    /// Total payload size in bits (excluding any leading Report ID byte).
    pub bit_length: u32,
    /// Total payload size in bytes (`ceil(bit_length / 8)`, excluding any leading Report ID byte).
    pub byte_length: u32,
    /// Total wire size in bytes (including the leading Report ID byte when `uses_report_ids` is `true`).
    pub wire_byte_length: u32,
}

/// Fully parsed USB HID 1.11 Report Descriptor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct HidReportDescriptor {
    /// Length of the raw binary descriptor in bytes.
    pub raw_length: u32,
    /// Whether any Report ID item was declared in this descriptor.
    pub uses_report_ids: bool,
    /// Primary top-level Application collection Usage Page (`0` if none).
    pub primary_usage_page: u16,
    /// Primary top-level Application collection Usage (`0` if none).
    pub primary_usage: u16,
    /// Flattened collection hierarchy nodes.
    pub collections: Vec<HidCollection>,
    /// All parsed Input, Output, and Feature fields in descriptor order.
    pub fields: Vec<HidField>,
    /// Computed byte/bit layouts for each `(report_kind, report_id)`.
    pub layouts: Vec<HidReportLayout>,
}

/// Single decoded element extracted from a raw HID report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct DecodedFieldValue {
    /// Index into [`HidReportDescriptor::fields`].
    pub field_index: u32,
    /// Zero-based element index within the field (`0..report_count`).
    pub element_index: u32,
    /// Starting bit offset within the report payload (excluding leading Report ID byte).
    pub bit_offset: u32,
    /// Width of this element in bits.
    pub bit_size: u32,
    /// Resolved 16-bit Usage Page.
    pub usage_page: u16,
    /// Resolved 16-bit Usage ID (for Array items, equals the active usage value in the report).
    pub usage: u16,
    /// Display name of the Usage Page.
    pub usage_page_name: String,
    /// Display name of the Usage.
    pub usage_name: String,
    /// Whether this field is interpreted as signed two's complement.
    pub is_signed: bool,
    /// Whether this field represents relative deltas rather than absolute positions.
    pub is_relative: bool,
    /// Whether this field is an Array item (`!flags.is_variable`).
    pub is_array: bool,
    /// Raw unsigned bit value extracted LSB-first.
    pub raw_unsigned: u64,
    /// Sign-extended integer value (or zero-extended unsigned value if `!is_signed`).
    pub signed_value: i64,
    /// Normalized floating-point value (`-1.0..=1.0` when `is_signed`, `0.0..=1.0` when unsigned).
    pub normalized: f64,
}

/// Complete decoded representation of a raw HID report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct DecodedReport {
    /// Report kind (`Input`, `Output`, or `Feature`).
    pub report_kind: ReportKind,
    /// Report ID (`0` when `uses_report_ids` is `false`).
    pub report_id: u16,
    /// Number of bytes consumed from the input report buffer.
    pub byte_length: u32,
    /// Decoded non-constant field elements in bit order.
    pub fields: Vec<DecodedFieldValue>,
}

/// Input value specification for [`encode_report`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct FieldValueInput {
    /// Target field index within [`HidReportDescriptor::fields`], if addressing by index.
    pub field_index: Option<u32>,
    /// Target element index (`0..report_count`, defaults to `0` when `field_index` is set).
    pub element_index: Option<u32>,
    /// Target 16-bit Usage Page, if addressing by usage.
    pub usage_page: Option<u16>,
    /// Target 16-bit Usage ID, if addressing by usage.
    pub usage: Option<u16>,
    /// Signed or unsigned integer value to pack into the field bits.
    pub value: i64,
}

impl FieldValueInput {
    /// Creates an input value targeting a specific `(field_index, element_index)` slot.
    pub const fn by_index(field_index: u32, element_index: u32, value: i64) -> Self {
        Self {
            field_index: Some(field_index),
            element_index: Some(element_index),
            usage_page: None,
            usage: None,
            value,
        }
    }

    /// Creates an input value targeting a field slot by `(usage_page, usage)`.
    pub const fn by_usage(usage_page: u16, usage: u16, value: i64) -> Self {
        Self {
            field_index: None,
            element_index: None,
            usage_page: Some(usage_page),
            usage: Some(usage),
            value,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct RawGlobalBound {
    raw: u32,
    byte_len: u8,
    is_set: bool,
}

impl RawGlobalBound {
    fn as_signed(self) -> i64 {
        if !self.is_set {
            return 0;
        }
        sign_extend_bytes(self.raw, self.byte_len)
    }

    fn as_unsigned(self) -> i64 {
        if !self.is_set {
            return 0;
        }
        i64::from(self.raw)
    }
}

#[derive(Clone, Debug, Default)]
struct GlobalState {
    usage_page: u16,
    logical_min: RawGlobalBound,
    logical_max: RawGlobalBound,
    physical_min: RawGlobalBound,
    physical_max: RawGlobalBound,
    unit_exponent: i32,
    unit: u32,
    report_size: u32,
    report_id: u16,
    report_count: u32,
}

#[derive(Clone, Copy, Debug)]
enum LocalUsageEntry {
    Single(u32),
    Range { min: u32, max: u32 },
}

#[derive(Clone, Debug, Default)]
struct LocalState {
    entries: Vec<LocalUsageEntry>,
    pending_min: Option<u32>,
    pending_max: Option<u32>,
    delimiter_depth: u32,
    delimiter_seen_first: bool,
}

impl LocalState {
    fn clear(&mut self) {
        self.entries.clear();
        self.pending_min = None;
        self.pending_max = None;
        self.delimiter_depth = 0;
        self.delimiter_seen_first = false;
    }

    fn flush_pending_range(&mut self) -> Result<()> {
        match (self.pending_min.take(), self.pending_max.take()) {
            (Some(min_u), Some(max_u)) => {
                let min_page = min_u & 0xFFFF_0000;
                let max_page = max_u & 0xFFFF_0000;
                if min_page != max_page {
                    return Err(HidError::InvalidDescriptor(format!(
                        "HID Usage Minimum page (0x{:04X}) does not match Usage Maximum page (0x{:04X})",
                        min_page >> 16,
                        max_page >> 16
                    )));
                }
                let start = min_u & 0xFFFF;
                let end = max_u & 0xFFFF;
                if end < start {
                    return Err(HidError::InvalidDescriptor(format!(
                        "HID Usage Minimum (0x{start:04X}) exceeds Usage Maximum (0x{end:04X})"
                    )));
                }
                self.entries.push(LocalUsageEntry::Range {
                    min: min_u,
                    max: max_u,
                });
                Ok(())
            },
            (Some(min_u), None) => {
                self.pending_min = Some(min_u);
                Ok(())
            },
            (None, Some(max_u)) => {
                self.pending_max = Some(max_u);
                Ok(())
            },
            (None, None) => Ok(()),
        }
    }

    fn push_usage(&mut self, full_usage: u32) -> Result<()> {
        if self.delimiter_depth > 0 {
            if self.delimiter_seen_first {
                return Ok(());
            }
            self.delimiter_seen_first = true;
        }
        self.flush_pending_range()?;
        self.entries.push(LocalUsageEntry::Single(full_usage));
        Ok(())
    }

    fn set_usage_min(&mut self, full_usage: u32) -> Result<()> {
        if self.pending_min.is_some() {
            self.flush_pending_range()?;
        }
        self.pending_min = Some(full_usage);
        if self.pending_max.is_some() {
            self.flush_pending_range()?;
        }
        Ok(())
    }

    fn set_usage_max(&mut self, full_usage: u32) -> Result<()> {
        if self.pending_max.is_some() {
            self.flush_pending_range()?;
        }
        self.pending_max = Some(full_usage);
        if self.pending_min.is_some() {
            self.flush_pending_range()?;
        }
        Ok(())
    }

    fn first_usage(&self) -> Option<u32> {
        self.entries
            .first()
            .map(|e| match *e {
                LocalUsageEntry::Single(u) => u,
                LocalUsageEntry::Range { min, .. } => min,
            })
            .or(self.pending_min)
    }
}

/// Parses a hexadecimal string representing a raw USB HID 1.11 Report Descriptor.
pub fn parse_report_descriptor_hex(hex: &str) -> Result<HidReportDescriptor> {
    let bytes = decode_hex_bounded(hex, Some(MAX_DESCRIPTOR_BYTES))?;
    parse_report_descriptor(&bytes)
}

/// Parses raw binary bytes of a USB HID 1.11 Report Descriptor.
pub fn parse_report_descriptor(bytes: &[u8]) -> Result<HidReportDescriptor> {
    if bytes.is_empty() {
        return Err(HidError::InvalidDescriptor("HID report descriptor cannot be empty".to_owned()));
    }
    if bytes.len() > MAX_DESCRIPTOR_BYTES {
        return Err(HidError::InvalidDescriptor(format!(
            "HID report descriptor length {} exceeds maximum {} bytes",
            bytes.len(),
            MAX_DESCRIPTOR_BYTES
        )));
    }

    let mut global = GlobalState::default();
    let mut global_stack: Vec<GlobalState> = Vec::new();
    let mut local = LocalState::default();

    let mut collections: Vec<HidCollection> = Vec::new();
    let mut collection_stack: Vec<u32> = Vec::new();
    let mut fields: Vec<HidField> = Vec::new();
    let mut bit_offsets: BTreeMap<(ReportKind, u16), u32> = BTreeMap::new();
    let mut uses_report_ids = false;
    let mut total_descriptor_elements = 0usize;

    let mut pos = 0usize;
    while pos < bytes.len() {
        let prefix = bytes[pos];
        pos += 1;

        // Long item (USB HID 1.11 §6.2.2.3): prefix == 0xFE
        if prefix == 0xFE {
            if pos + 2 > bytes.len() {
                return Err(HidError::InvalidDescriptor(format!(
                    "truncated long item header at byte offset {}",
                    pos - 1
                )));
            }
            let data_size = usize::from(bytes[pos]);
            pos += 2; // bDataSize + bLongItemTag
            if pos + data_size > bytes.len() {
                return Err(HidError::InvalidDescriptor(format!(
                    "truncated long item payload of {data_size} bytes at offset {pos}"
                )));
            }
            pos += data_size;
            continue;
        }

        let size_code = prefix & 0x03;
        let item_type = (prefix >> 2) & 0x03;
        let tag = (prefix >> 4) & 0x0F;
        let data_len: usize = match size_code {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 4,
            _ => unreachable!(),
        };

        if pos + data_len > bytes.len() {
            return Err(HidError::InvalidDescriptor(format!(
                "truncated short item (tag=0x{tag:X}, type={item_type}, need {data_len} bytes) at offset {}",
                pos - 1
            )));
        }

        let raw_data = read_le_u32(&bytes[pos..pos + data_len]);
        pos += data_len;

        match item_type {
            // Main items
            0 => {
                match tag {
                    0x8 | 0x9 | 0xB => {
                        let report_kind = match tag {
                            0x8 => ReportKind::Input,
                            0x9 => ReportKind::Output,
                            0xB => ReportKind::Feature,
                            _ => unreachable!(),
                        };
                        local.flush_pending_range()?;
                        emit_main_field(
                            report_kind,
                            raw_data,
                            &global,
                            &local,
                            &collection_stack,
                            &mut collections,
                            &mut fields,
                            &mut bit_offsets,
                            &mut total_descriptor_elements,
                        )?;
                    },
                    0xA => {
                        if collection_stack.len() >= MAX_COLLECTION_DEPTH {
                            return Err(HidError::InvalidDescriptor(format!(
                                "collection nesting exceeds maximum depth {MAX_COLLECTION_DEPTH}"
                            )));
                        }
                        local.flush_pending_range()?;
                        let kind = CollectionKind::from_raw(raw_data)?;
                        let (c_page, c_usage) = if let Some(first) = local.first_usage() {
                            (((first >> 16) & 0xFFFF) as u16, (first & 0xFFFF) as u16)
                        } else {
                            (global.usage_page, 0)
                        };
                        let id = collections.len() as u32;
                        let parent_id = collection_stack.last().copied();
                        let depth = collection_stack.len() as u32;
                        collections.push(HidCollection {
                            id,
                            parent_id,
                            depth,
                            kind,
                            usage_page: c_page,
                            usage: c_usage,
                            usage_page_name: usage_page_name(c_page),
                            usage_name: usage_name(c_page, c_usage),
                            child_ids: Vec::new(),
                            field_indices: Vec::new(),
                        });
                        if let Some(pid) = parent_id {
                            collections[pid as usize].child_ids.push(id);
                        }
                        collection_stack.push(id);
                    },
                    0xC => {
                        if collection_stack.pop().is_none() {
                            return Err(HidError::InvalidDescriptor(
                                "unmatched End Collection item".to_owned(),
                            ));
                        }
                    },
                    _ => {
                        return Err(HidError::InvalidDescriptor(format!(
                            "unknown HID Main item tag 0x{tag:X}"
                        )));
                    },
                }
                // USB HID 1.11 §6.2.2.8: Local items do not carry over to the next Main item.
                local.clear();
            },
            // Global items
            1 => match tag {
                0x0 => global.usage_page = (raw_data & 0xFFFF) as u16,
                0x1 => {
                    global.logical_min = RawGlobalBound {
                        raw: raw_data,
                        byte_len: data_len as u8,
                        is_set: true,
                    };
                },
                0x2 => {
                    global.logical_max = RawGlobalBound {
                        raw: raw_data,
                        byte_len: data_len as u8,
                        is_set: true,
                    };
                },
                0x3 => {
                    global.physical_min = RawGlobalBound {
                        raw: raw_data,
                        byte_len: data_len as u8,
                        is_set: true,
                    };
                },
                0x4 => {
                    global.physical_max = RawGlobalBound {
                        raw: raw_data,
                        byte_len: data_len as u8,
                        is_set: true,
                    };
                },
                0x5 => global.unit_exponent = decode_unit_exponent(raw_data),
                0x6 => global.unit = raw_data,
                0x7 => global.report_size = raw_data,
                0x8 => {
                    if raw_data == 0 || raw_data > 255 {
                        return Err(HidError::InvalidDescriptor(format!(
                            "invalid HID Report ID {raw_data} (must be 1..=255)"
                        )));
                    }
                    uses_report_ids = true;
                    global.report_id = raw_data as u16;
                },
                0x9 => {
                    if raw_data > MAX_REPORT_COUNT {
                        return Err(HidError::InvalidDescriptor(format!(
                            "HID Report Count {raw_data} exceeds safety limit {MAX_REPORT_COUNT}"
                        )));
                    }
                    global.report_count = raw_data;
                },
                0xA => {
                    if global_stack.len() >= MAX_GLOBAL_STACK_DEPTH {
                        return Err(HidError::InvalidDescriptor(format!(
                            "HID Push stack depth exceeds maximum {MAX_GLOBAL_STACK_DEPTH}"
                        )));
                    }
                    global_stack.push(global.clone());
                },
                0xB => {
                    global = global_stack.pop().ok_or_else(|| {
                        HidError::InvalidDescriptor("HID Pop item with empty global stack".to_owned())
                    })?;
                },
                _ => {
                    return Err(HidError::InvalidDescriptor(format!(
                        "unknown HID Global item tag 0x{tag:X}"
                    )));
                },
            },
            // Local items
            2 => match tag {
                0x0 => {
                    let full = resolve_local_usage(raw_data, data_len, global.usage_page);
                    local.push_usage(full)?;
                },
                0x1 => {
                    local.set_usage_min(resolve_local_usage(raw_data, data_len, global.usage_page))?;
                },
                0x2 => {
                    local.set_usage_max(resolve_local_usage(raw_data, data_len, global.usage_page))?;
                },
                // Designator / String index / min / max are valid metadata items; ignore safely.
                0x3..=0x9 => {},
                0xA => {
                    if raw_data == 1 {
                        local.delimiter_depth = local.delimiter_depth.saturating_add(1);
                        local.delimiter_seen_first = false;
                    } else if raw_data == 0 {
                        local.delimiter_depth = local.delimiter_depth.saturating_sub(1);
                    }
                },
                _ => {
                    return Err(HidError::InvalidDescriptor(format!("unknown HID Local item tag 0x{tag:X}")));
                },
            },
            _ => {
                return Err(HidError::InvalidDescriptor(format!("reserved HID item type {item_type}")));
            },
        }
    }

    if !collection_stack.is_empty() {
        return Err(HidError::InvalidDescriptor(format!(
            "unclosed HID Collection(s): {} still open at end of descriptor",
            collection_stack.len()
        )));
    }
    if !global_stack.is_empty() {
        return Err(HidError::InvalidDescriptor(format!(
            "unmatched HID Push item(s): {} remaining on global stack",
            global_stack.len()
        )));
    }
    if uses_report_ids && bit_offsets.keys().any(|&(_, report_id)| report_id == 0) {
        return Err(HidError::InvalidDescriptor(
            "HID descriptor declares Report IDs but also defines report items without a Report ID".to_owned(),
        ));
    }

    let (primary_usage_page, primary_usage) = collections
        .iter()
        .find(|c| c.depth == 0 && c.kind == CollectionKind::Application)
        .or_else(|| collections.first())
        .map_or((0, 0), |c| (c.usage_page, c.usage));

    let layouts = bit_offsets
        .into_iter()
        .map(|((report_kind, report_id), bit_length)| {
            let byte_length = bit_length.div_ceil(8);
            let wire_byte_length = byte_length + u32::from(uses_report_ids);
            HidReportLayout {
                report_kind,
                report_id,
                bit_length,
                byte_length,
                wire_byte_length,
            }
        })
        .collect();

    Ok(HidReportDescriptor {
        raw_length: bytes.len() as u32,
        uses_report_ids,
        primary_usage_page,
        primary_usage,
        collections,
        fields,
        layouts,
    })
}

#[allow(clippy::too_many_arguments)]
fn emit_main_field(
    report_kind: ReportKind,
    raw_flags: u32,
    global: &GlobalState,
    local: &LocalState,
    collection_stack: &[u32],
    collections: &mut [HidCollection],
    fields: &mut Vec<HidField>,
    bit_offsets: &mut BTreeMap<(ReportKind, u16), u32>,
    total_descriptor_elements: &mut usize,
) -> Result<()> {
    if fields.len() >= MAX_TOTAL_DESCRIPTOR_FIELDS {
        return Err(HidError::InvalidDescriptor(format!(
            "HID descriptor field count exceeds maximum {MAX_TOTAL_DESCRIPTOR_FIELDS}"
        )));
    }
    let flags = HidItemFlags::from_raw(raw_flags);
    let total_bits = global
        .report_size
        .checked_mul(global.report_count)
        .ok_or_else(|| HidError::InvalidDescriptor("overflow computing field bit width".to_owned()))?;

    let key = (report_kind, global.report_id);
    let current_offset = *bit_offsets.get(&key).unwrap_or(&0);
    let next_offset = current_offset
        .checked_add(total_bits)
        .ok_or_else(|| HidError::InvalidDescriptor("overflow computing report bit offset".to_owned()))?;
    if next_offset > MAX_REPORT_BITS {
        return Err(HidError::InvalidDescriptor(format!(
            "HID report bit length {next_offset} exceeds maximum {MAX_REPORT_BITS}"
        )));
    }
    bit_offsets.insert(key, next_offset);

    let logical_minimum = global.logical_min.as_signed();
    let is_signed = logical_minimum < 0;
    let logical_maximum = if is_signed {
        global.logical_max.as_signed()
    } else {
        global.logical_max.as_unsigned()
    };

    let (physical_minimum, physical_maximum) = if global.physical_min.is_set || global.physical_max.is_set {
        let pmin = global.physical_min.as_signed();
        let pmax = if pmin < 0 {
            global.physical_max.as_signed()
        } else {
            global.physical_max.as_unsigned()
        };
        (pmin, pmax)
    } else {
        (0, 0)
    };

    let (usage_minimum, usage_maximum) = match local.entries.as_slice() {
        [LocalUsageEntry::Range { min, max }] => (Some(*min), Some(*max)),
        _ => (local.pending_min, local.pending_max),
    };

    let mut resolved_usages = Vec::new();
    if !flags.is_constant {
        let single_pure_range = matches!(local.entries.as_slice(), [LocalUsageEntry::Range { .. }]);
        let target_count = global.report_count as usize;

        if flags.is_variable {
            if !single_pure_range && !local.entries.is_empty() {
                for entry in &local.entries {
                    match *entry {
                        LocalUsageEntry::Single(u) => {
                            push_budgeted_usage(&mut resolved_usages, u, total_descriptor_elements)?;
                        },
                        LocalUsageEntry::Range { min, max } => {
                            let page_bits = min & 0xFFFF_0000;
                            let start = min & 0xFFFF;
                            let end = max & 0xFFFF;
                            for uid in start..=end {
                                if target_count > 0 && resolved_usages.len() >= target_count {
                                    break;
                                }
                                push_budgeted_usage(
                                    &mut resolved_usages,
                                    page_bits | uid,
                                    total_descriptor_elements,
                                )?;
                            }
                        },
                    }
                    if target_count > 0 && resolved_usages.len() >= target_count {
                        break;
                    }
                }
            } else if single_pure_range {
                // Keep Variable single-range fields compact via `(usage_minimum, usage_maximum)` while
                // still accounting for element budget to prevent downstream decode OOM.
                *total_descriptor_elements = total_descriptor_elements
                    .checked_add(target_count)
                    .filter(|&n| n <= MAX_TOTAL_DESCRIPTOR_ELEMENTS)
                    .ok_or_else(|| {
                        HidError::InvalidDescriptor(format!(
                            "HID descriptor total elements exceed maximum {MAX_TOTAL_DESCRIPTOR_ELEMENTS}"
                        ))
                    })?;
            }
        } else if !single_pure_range && !local.entries.is_empty() {
            // Array item with explicit usages or mixed explicit usages + ranges.
            for entry in &local.entries {
                match *entry {
                    LocalUsageEntry::Single(u) => {
                        push_budgeted_usage(&mut resolved_usages, u, total_descriptor_elements)?;
                    },
                    LocalUsageEntry::Range { min, max } => {
                        let page_bits = min & 0xFFFF_0000;
                        let start = min & 0xFFFF;
                        let end = max & 0xFFFF;
                        for uid in start..=end {
                            push_budgeted_usage(
                                &mut resolved_usages,
                                page_bits | uid,
                                total_descriptor_elements,
                            )?;
                        }
                    },
                }
            }
        } else {
            *total_descriptor_elements = total_descriptor_elements
                .checked_add(target_count)
                .filter(|&n| n <= MAX_TOTAL_DESCRIPTOR_ELEMENTS)
                .ok_or_else(|| {
                    HidError::InvalidDescriptor(format!(
                        "HID descriptor total elements exceed maximum {MAX_TOTAL_DESCRIPTOR_ELEMENTS}"
                    ))
                })?;
        }
    }

    let effective_usage_page = resolved_usages
        .first()
        .copied()
        .or(usage_minimum)
        .or_else(|| local.first_usage())
        .map_or(global.usage_page, |u| ((u >> 16) & 0xFFFF) as u16);

    let field_index = fields.len() as u32;
    let collection_id = collection_stack.last().copied();
    if let Some(cid) = collection_id {
        collections[cid as usize].field_indices.push(field_index);
    }

    fields.push(HidField {
        index: field_index,
        collection_id,
        report_kind,
        report_id: global.report_id,
        bit_offset: current_offset,
        bit_size: global.report_size,
        report_count: global.report_count,
        usage_page: effective_usage_page,
        usage_page_name: usage_page_name(effective_usage_page),
        usages: resolved_usages,
        usage_minimum,
        usage_maximum,
        logical_minimum,
        logical_maximum,
        is_signed,
        physical_minimum,
        physical_maximum,
        unit: global.unit,
        unit_exponent: global.unit_exponent,
        flags,
    });

    Ok(())
}

fn push_budgeted_usage(out: &mut Vec<u32>, usage: u32, total_elements: &mut usize) -> Result<()> {
    *total_elements = total_elements
        .checked_add(1)
        .filter(|&n| n <= MAX_TOTAL_DESCRIPTOR_ELEMENTS)
        .ok_or_else(|| {
            HidError::InvalidDescriptor(format!(
                "HID descriptor total elements exceed maximum {MAX_TOTAL_DESCRIPTOR_ELEMENTS}"
            ))
        })?;
    out.push(usage);
    Ok(())
}

fn validate_report_layout(
    descriptor: &HidReportDescriptor,
    report_kind: ReportKind,
    report_id: u16,
) -> Result<&HidReportLayout> {
    let layout = descriptor
        .layouts
        .iter()
        .find(|l| l.report_kind == report_kind && l.report_id == report_id)
        .ok_or_else(|| {
            HidError::NotFound(format!("no {report_kind:?} report layout found for report ID {report_id}"))
        })?;

    if layout.bit_length > MAX_REPORT_BITS {
        return Err(HidError::InvalidReport(format!(
            "report layout bit_length {} exceeds maximum {MAX_REPORT_BITS}",
            layout.bit_length
        )));
    }
    let expected_byte_len = layout.bit_length.div_ceil(8);
    if layout.byte_length > MAX_REPORT_BITS / 8 || layout.byte_length < expected_byte_len {
        return Err(HidError::InvalidReport(format!(
            "report layout byte_length {} is inconsistent with bit_length {}",
            layout.byte_length, layout.bit_length
        )));
    }
    let expected_wire_len = layout
        .byte_length
        .checked_add(u32::from(descriptor.uses_report_ids))
        .ok_or_else(|| HidError::InvalidReport("report layout wire_byte_length overflow".to_owned()))?;
    if layout.wire_byte_length != expected_wire_len {
        return Err(HidError::InvalidReport(format!(
            "report layout wire_byte_length {} does not match expected {expected_wire_len}",
            layout.wire_byte_length
        )));
    }
    if descriptor.uses_report_ids && layout.wire_byte_length == 0 {
        return Err(HidError::InvalidReport(
            "numbered report layout must have wire_byte_length >= 1".to_owned(),
        ));
    }

    let payload_bits = layout
        .byte_length
        .checked_mul(8)
        .ok_or_else(|| HidError::InvalidReport("report layout payload bit size overflow".to_owned()))?;
    let mut total_elements = 0usize;
    for field in &descriptor.fields {
        if field.report_kind != report_kind || field.report_id != report_id {
            continue;
        }
        if field.report_count > MAX_REPORT_COUNT {
            return Err(HidError::InvalidReport(format!(
                "field {} report_count {} exceeds maximum {MAX_REPORT_COUNT}",
                field.index, field.report_count
            )));
        }
        total_elements = total_elements
            .checked_add(field.report_count as usize)
            .filter(|&n| n <= MAX_TOTAL_DESCRIPTOR_ELEMENTS)
            .ok_or_else(|| {
                HidError::InvalidReport(format!(
                    "report total element count exceeds maximum {MAX_TOTAL_DESCRIPTOR_ELEMENTS}"
                ))
            })?;
        let span = field
            .bit_size
            .checked_mul(field.report_count)
            .ok_or_else(|| HidError::InvalidReport("field bit width overflow".to_owned()))?;
        let end_bit = field
            .bit_offset
            .checked_add(span)
            .ok_or_else(|| HidError::InvalidReport("field bit offset overflow".to_owned()))?;
        if end_bit > payload_bits {
            return Err(HidError::InvalidReport(format!(
                "field {} bit range {}..{end_bit} exceeds report payload length {payload_bits} bits",
                field.index, field.bit_offset
            )));
        }
    }

    Ok(layout)
}

fn resolve_array_usage(field: &HidField, signed_value: i64, raw_unsigned: u64) -> (u16, u16) {
    let default_page = field
        .usage_minimum
        .map_or(field.usage_page, |u| ((u >> 16) & 0xFFFF) as u16);

    if field.logical_maximum >= field.logical_minimum
        && (signed_value < field.logical_minimum || signed_value > field.logical_maximum)
    {
        return (default_page, 0);
    }

    let offset_i128 = i128::from(signed_value) - i128::from(field.logical_minimum);
    let Ok(offset) = usize::try_from(offset_i128) else {
        return (default_page, 0);
    };

    if !field.usages.is_empty() {
        return match field.usages.get(offset) {
            Some(&full) => (((full >> 16) & 0xFFFF) as u16, (full & 0xFFFF) as u16),
            None => (default_page, 0),
        };
    }

    if let (Some(min_u), Some(max_u)) = (field.usage_minimum, field.usage_maximum) {
        let page = ((min_u >> 16) & 0xFFFF) as u16;
        let min_id = u64::from(min_u & 0xFFFF);
        let max_id = u64::from(max_u & 0xFFFF);
        if max_id < min_id {
            return (page, 0);
        }
        let Some(resolved) = min_id.checked_add(offset as u64) else {
            return (page, 0);
        };
        if resolved <= max_id && resolved <= u64::from(u16::MAX) {
            return (page, resolved as u16);
        }
        return (page, 0);
    }

    (default_page, u16::try_from(raw_unsigned).unwrap_or(0))
}

/// Decodes raw HID report wire bytes using a parsed [`HidReportDescriptor`].
pub fn decode_report(
    descriptor: &HidReportDescriptor,
    report_kind: ReportKind,
    report_bytes: &[u8],
) -> Result<DecodedReport> {
    let (report_id, payload) = if descriptor.uses_report_ids {
        let Some((&first, rest)) = report_bytes.split_first() else {
            return Err(HidError::InvalidReport(
                "report buffer is empty; expected leading Report ID byte".to_owned(),
            ));
        };
        if first == 0 {
            return Err(HidError::InvalidReport(
                "Report ID 0 is invalid for a descriptor declaring Report IDs".to_owned(),
            ));
        }
        (u16::from(first), rest)
    } else {
        (0u16, report_bytes)
    };

    let layout = validate_report_layout(descriptor, report_kind, report_id)?;

    if payload.len() < layout.byte_length as usize {
        return Err(HidError::InvalidReport(format!(
            "{report_kind:?} report ID {report_id} requires at least {} payload bytes ({} wire bytes), got {} bytes",
            layout.byte_length,
            layout.wire_byte_length,
            report_bytes.len()
        )));
    }

    let mut decoded_fields = Vec::new();
    for field in &descriptor.fields {
        if field.report_kind != report_kind
            || field.report_id != report_id
            || field.flags.is_constant
            || field.bit_size == 0
            || field.report_count == 0
        {
            continue;
        }
        if field.bit_size > 64 {
            return Err(HidError::InvalidReport(format!(
                "field {} bit size {} exceeds 64-bit integer codec limit",
                field.index, field.bit_size
            )));
        }

        let is_array = !field.flags.is_variable;
        for elem in 0..field.report_count {
            let elem_bit_offset = elem
                .checked_mul(field.bit_size)
                .and_then(|off| field.bit_offset.checked_add(off))
                .ok_or_else(|| HidError::InvalidReport("bit offset overflow decoding field".to_owned()))?;
            let raw_unsigned = extract_bits_le(payload, elem_bit_offset, field.bit_size)?;
            let signed_value = if field.is_signed {
                sign_extend_bits(raw_unsigned, field.bit_size)
            } else {
                i64::try_from(raw_unsigned).unwrap_or(i64::MAX)
            };

            let (usage_page, usage) = if is_array {
                resolve_array_usage(field, signed_value, raw_unsigned)
            } else {
                field.element_usage(elem)
            };

            let normalized = normalize_field_value(
                signed_value,
                field.logical_minimum,
                field.logical_maximum,
                field.is_signed,
            );

            decoded_fields.push(DecodedFieldValue {
                field_index: field.index,
                element_index: elem,
                bit_offset: elem_bit_offset,
                bit_size: field.bit_size,
                usage_page,
                usage,
                usage_page_name: usage_page_name(usage_page),
                usage_name: usage_name(usage_page, usage),
                is_signed: field.is_signed,
                is_relative: field.flags.is_relative,
                is_array,
                raw_unsigned,
                signed_value,
                normalized,
            });
        }
    }

    Ok(DecodedReport {
        report_kind,
        report_id,
        byte_length: layout.wire_byte_length,
        fields: decoded_fields,
    })
}

/// Encodes field values into bit-exact USB HID report wire bytes matching `descriptor`.
pub fn encode_report(
    descriptor: &HidReportDescriptor,
    report_kind: ReportKind,
    report_id: u16,
    field_values: &[FieldValueInput],
) -> Result<Vec<u8>> {
    if descriptor.uses_report_ids {
        if report_id == 0 || report_id > 255 {
            return Err(HidError::InvalidReport(format!(
                "Report ID must be 1..=255 for a descriptor declaring Report IDs (got {report_id})"
            )));
        }
    } else if report_id != 0 {
        return Err(HidError::InvalidReport(format!(
            "descriptor does not use Report IDs; expected report_id 0, got {report_id}"
        )));
    }

    let layout = validate_report_layout(descriptor, report_kind, report_id)?;

    let mut wire = vec![0u8; layout.wire_byte_length as usize];
    let payload: &mut [u8] = if descriptor.uses_report_ids {
        wire[0] = report_id as u8;
        &mut wire[1..]
    } else {
        &mut wire[..]
    };

    for input in field_values {
        let (field, elem_idx) = resolve_encode_target(descriptor, report_kind, report_id, input)?;
        if field.bit_size == 0 || field.bit_size > 64 {
            return Err(HidError::InvalidReport(format!(
                "field {} bit size {} is unsupported for bit encoding",
                field.index, field.bit_size
            )));
        }

        let raw_bits = encode_value_bits(input.value, field.bit_size, field.is_signed)?;
        let elem_bit_offset = elem_idx
            .checked_mul(field.bit_size)
            .and_then(|off| field.bit_offset.checked_add(off))
            .ok_or_else(|| HidError::InvalidReport("bit offset overflow encoding field".to_owned()))?;
        insert_bits_le(payload, elem_bit_offset, field.bit_size, raw_bits)?;
    }

    Ok(wire)
}

fn resolve_encode_target<'a>(
    descriptor: &'a HidReportDescriptor,
    report_kind: ReportKind,
    report_id: u16,
    input: &FieldValueInput,
) -> Result<(&'a HidField, u32)> {
    if let Some(field_index) = input.field_index {
        let field = descriptor
            .fields
            .get(field_index as usize)
            .ok_or_else(|| HidError::InvalidReport(format!("field_index {field_index} out of range")))?;
        if field.report_kind != report_kind || field.report_id != report_id {
            return Err(HidError::InvalidReport(format!(
                "field {field_index} belongs to {:?} report ID {}, not {report_kind:?} report ID {report_id}",
                field.report_kind, field.report_id
            )));
        }
        if field.flags.is_constant {
            return Err(HidError::InvalidReport(format!(
                "field {field_index} is a Constant padding field and cannot be encoded"
            )));
        }
        let elem_idx = input.element_index.unwrap_or(0);
        if elem_idx >= field.report_count {
            return Err(HidError::InvalidReport(format!(
                "element_index {elem_idx} out of range for field {field_index} (count {})",
                field.report_count
            )));
        }
        return Ok((field, elem_idx));
    }

    if let (Some(target_page), Some(target_usage)) = (input.usage_page, input.usage) {
        for field in &descriptor.fields {
            if field.report_kind != report_kind || field.report_id != report_id || field.flags.is_constant {
                continue;
            }
            for elem in 0..field.report_count {
                let (p, u) = field.element_usage(elem);
                if p == target_page && u == target_usage {
                    return Ok((field, elem));
                }
            }
        }
        return Err(HidError::NotFound(format!(
            "no {report_kind:?} field in report ID {report_id} matches usage 0x{target_page:04X}:0x{target_usage:04X}"
        )));
    }

    Err(HidError::InvalidArgument(
        "FieldValueInput must specify either field_index or (usage_page, usage)".to_owned(),
    ))
}

fn encode_value_bits(value: i64, bit_size: u32, is_signed: bool) -> Result<u64> {
    if is_signed {
        let min_val = if bit_size == 64 {
            i64::MIN
        } else {
            -(1i64 << (bit_size - 1))
        };
        let max_val = if bit_size == 64 {
            i64::MAX
        } else {
            (1i64 << (bit_size - 1)) - 1
        };
        if value < min_val || value > max_val {
            return Err(HidError::InvalidReport(format!(
                "signed value {value} does not fit in {bit_size}-bit field ({min_val}..={max_val})"
            )));
        }
        let mask = bit_mask(bit_size);
        Ok((value as u64) & mask)
    } else {
        if value < 0 {
            return Err(HidError::InvalidReport(format!(
                "negative value {value} is invalid for unsigned {bit_size}-bit field"
            )));
        }
        let uval = value as u64;
        let max_uval = bit_mask(bit_size);
        if uval > max_uval {
            return Err(HidError::InvalidReport(format!(
                "unsigned value {uval} does not fit in {bit_size}-bit field (0..={max_uval})"
            )));
        }
        Ok(uval)
    }
}

fn bit_mask(bit_size: u32) -> u64 {
    if bit_size >= 64 {
        u64::MAX
    } else {
        (1u64 << bit_size) - 1
    }
}

fn extract_bits_le(payload: &[u8], bit_offset: u32, bit_size: u32) -> Result<u64> {
    let mut acc = 0u64;
    for bit_idx in 0..bit_size {
        let abs_bit = bit_offset
            .checked_add(bit_idx)
            .ok_or_else(|| HidError::InvalidReport("bit offset overflow".to_owned()))?
            as usize;
        let byte_idx = abs_bit / 8;
        let bit_in_byte = abs_bit % 8;
        let byte = *payload.get(byte_idx).ok_or_else(|| {
            HidError::InvalidReport(format!(
                "bit offset {abs_bit} exceeds report payload length {} bytes",
                payload.len()
            ))
        })?;
        if ((byte >> bit_in_byte) & 1) != 0 {
            acc |= 1u64 << bit_idx;
        }
    }
    Ok(acc)
}

fn insert_bits_le(payload: &mut [u8], bit_offset: u32, bit_size: u32, raw_bits: u64) -> Result<()> {
    let payload_len = payload.len();
    for bit_idx in 0..bit_size {
        let abs_bit = bit_offset
            .checked_add(bit_idx)
            .ok_or_else(|| HidError::InvalidReport("bit offset overflow".to_owned()))?
            as usize;
        let byte_idx = abs_bit / 8;
        let bit_in_byte = abs_bit % 8;
        let byte = payload.get_mut(byte_idx).ok_or_else(|| {
            HidError::InvalidReport(format!(
                "bit offset {abs_bit} exceeds report payload length {payload_len} bytes",
            ))
        })?;
        if ((raw_bits >> bit_idx) & 1) != 0 {
            *byte |= 1u8 << bit_in_byte;
        } else {
            *byte &= !(1u8 << bit_in_byte);
        }
    }
    Ok(())
}

fn sign_extend_bits(raw: u64, bit_size: u32) -> i64 {
    if bit_size == 0 || bit_size >= 64 {
        return raw as i64;
    }
    let sign_bit = 1u64 << (bit_size - 1);
    if (raw & sign_bit) != 0 {
        let high_mask = !((1u64 << bit_size) - 1);
        (raw | high_mask) as i64
    } else {
        raw as i64
    }
}

fn sign_extend_bytes(raw: u32, byte_len: u8) -> i64 {
    match byte_len {
        0 => 0,
        1 => i64::from(raw as u8 as i8),
        2 => i64::from(raw as u16 as i16),
        _ => i64::from(raw as i32),
    }
}

fn read_le_u32(slice: &[u8]) -> u32 {
    let mut val = 0u32;
    for (idx, &byte) in slice.iter().enumerate() {
        val |= u32::from(byte) << (idx * 8);
    }
    val
}

fn decode_unit_exponent(raw: u32) -> i32 {
    let nibble = (raw & 0x0F) as i32;
    if nibble >= 8 { nibble - 16 } else { nibble }
}

fn resolve_local_usage(raw_data: u32, data_len: usize, global_usage_page: u16) -> u32 {
    if data_len == 4 {
        raw_data
    } else {
        (u32::from(global_usage_page) << 16) | (raw_data & 0xFFFF)
    }
}

fn normalize_field_value(value: i64, logical_min: i64, logical_max: i64, is_signed: bool) -> f64 {
    if logical_max <= logical_min {
        return 0.0;
    }

    if is_signed {
        let v = value as f64;
        if value >= 0 {
            if logical_max > 0 {
                (v / (logical_max as f64)).clamp(0.0, 1.0)
            } else {
                0.0
            }
        } else if logical_min < 0 {
            (-(v / (logical_min as f64))).clamp(-1.0, 0.0)
        } else {
            0.0
        }
    } else {
        let span = i128::from(logical_max) - i128::from(logical_min);
        let delta = i128::from(value) - i128::from(logical_min);
        ((delta as f64) / (span as f64)).clamp(0.0, 1.0)
    }
}
