//! Integration tests for `hid-device` (zero mocks): canonical USB HID 1.11 binary descriptors,
//! bit-exact report decode/encode round-trips, Push/Pop global stack, Gamepad deadzone
//! normalization, usage lookup, hotplug snapshot diffing, and live host probes.

use hid_device::{
    CollectionKind, DeadzoneConfig, DeadzoneMode, FieldValueInput, HatDirection, HidBusType, HidDeviceInfo,
    HidError, HidHotplugKind, HidWatcher, HidWatcherOptions, ReportKind, RumbleCommand, decode_gamepad_state,
    decode_report, diff_device_snapshots, encode_hex, encode_report, lookup_usage, parse_report_descriptor,
    parse_report_descriptor_hex, usage_name, usage_page_name,
};

/// Canonical USB HID 1.11 Boot Mouse + Wheel descriptor (52 bytes).
const BOOT_MOUSE_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, // Usage Page (Generic Desktop)
    0x09, 0x02, // Usage (Mouse)
    0xA1, 0x01, // Collection (Application)
    0x09, 0x01, //   Usage (Pointer)
    0xA1, 0x00, //   Collection (Physical)
    0x05, 0x09, //     Usage Page (Button)
    0x19, 0x01, //     Usage Minimum (Button 1)
    0x29, 0x03, //     Usage Maximum (Button 3)
    0x15, 0x00, //     Logical Minimum (0)
    0x25, 0x01, //     Logical Maximum (1)
    0x95, 0x03, //     Report Count (3)
    0x75, 0x01, //     Report Size (1)
    0x81, 0x02, //     Input (Data, Variable, Absolute)
    0x95, 0x01, //     Report Count (1)
    0x75, 0x05, //     Report Size (5)
    0x81, 0x03, //     Input (Constant, Variable, Absolute) - padding
    0x05, 0x01, //     Usage Page (Generic Desktop)
    0x09, 0x30, //     Usage (X)
    0x09, 0x31, //     Usage (Y)
    0x09, 0x38, //     Usage (Wheel)
    0x15, 0x81, //     Logical Minimum (-127)
    0x25, 0x7F, //     Logical Maximum (127)
    0x75, 0x08, //     Report Size (8)
    0x95, 0x03, //     Report Count (3)
    0x81, 0x06, //     Input (Data, Variable, Relative)
    0xC0, //   End Collection
    0xC0, // End Collection
];

/// Canonical USB HID 1.11 Boot Keyboard descriptor (63 bytes, Input + Output LEDs).
const BOOT_KEYBOARD_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, // Usage Page (Generic Desktop)
    0x09, 0x06, // Usage (Keyboard)
    0xA1, 0x01, // Collection (Application)
    0x05, 0x07, //   Usage Page (Keyboard/Keypad)
    0x19, 0xE0, //   Usage Minimum (LeftControl)
    0x29, 0xE7, //   Usage Maximum (Right GUI)
    0x15, 0x00, //   Logical Minimum (0)
    0x25, 0x01, //   Logical Maximum (1)
    0x75, 0x01, //   Report Size (1)
    0x95, 0x08, //   Report Count (8)
    0x81, 0x02, //   Input (Data, Variable, Absolute)
    0x95, 0x01, //   Report Count (1)
    0x75, 0x08, //   Report Size (8)
    0x81, 0x01, //   Input (Constant, Array, Absolute) - reserved byte
    0x95, 0x05, //   Report Count (5)
    0x75, 0x01, //   Report Size (1)
    0x05, 0x08, //   Usage Page (LED)
    0x19, 0x01, //   Usage Minimum (Num Lock)
    0x29, 0x05, //   Usage Maximum (Kana)
    0x91, 0x02, //   Output (Data, Variable, Absolute)
    0x95, 0x01, //   Report Count (1)
    0x75, 0x03, //   Report Size (3)
    0x91, 0x01, //   Output (Constant) - LED padding
    0x95, 0x06, //   Report Count (6)
    0x75, 0x08, //   Report Size (8)
    0x15, 0x00, //   Logical Minimum (0)
    0x25, 0x65, //   Logical Maximum (101)
    0x05, 0x07, //   Usage Page (Keyboard/Keypad)
    0x19, 0x00, //   Usage Minimum (0)
    0x29, 0x65, //   Usage Maximum (101)
    0x81, 0x00, //   Input (Data, Array, Absolute)
    0xC0, // End Collection
];

/// Consumer Control descriptor with Report ID 1.
const CONSUMER_CONTROL_DESCRIPTOR: &[u8] = &[
    0x05, 0x0C, // Usage Page (Consumer)
    0x09, 0x01, // Usage (Consumer Control)
    0xA1, 0x01, // Collection (Application)
    0x85, 0x01, //   Report ID (1)
    0x15, 0x00, //   Logical Minimum (0)
    0x25, 0x01, //   Logical Maximum (1)
    0x75, 0x01, //   Report Size (1)
    0x95, 0x06, //   Report Count (6)
    0x09, 0xE9, //   Usage (Volume Increment)
    0x09, 0xEA, //   Usage (Volume Decrement)
    0x09, 0xE2, //   Usage (Mute)
    0x09, 0xCD, //   Usage (Play/Pause)
    0x09, 0xB5, //   Usage (Scan Next Track)
    0x09, 0xB6, //   Usage (Scan Previous Track)
    0x81, 0x02, //   Input (Data, Variable, Absolute)
    0x75, 0x02, //   Report Size (2)
    0x95, 0x01, //   Report Count (1)
    0x81, 0x03, //   Input (Constant, Variable, Absolute) - padding
    0xC0, // End Collection
];

/// Multi-Report-ID Dual-Stick Gamepad descriptor exercising Push/Pop, signed 16-bit sticks,
/// unaligned 10-bit triggers, 4-bit Hat Switch with Null State, 12-bit buttons, and Report ID 2
/// Output rumble motor report.
const DUAL_STICK_GAMEPAD_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, // Usage Page (Generic Desktop)
    0x09, 0x05, // Usage (Gamepad)
    0xA1, 0x01, // Collection (Application)
    0x85, 0x01, //   Report ID (1)
    0xA1, 0x00, //   Collection (Physical)
    0x09, 0x30, //     Usage (X)
    0x09, 0x31, //     Usage (Y)
    0x09, 0x33, //     Usage (Rx)
    0x09, 0x34, //     Usage (Ry)
    0x16, 0x01, 0x80, // Logical Minimum (-32767)
    0x26, 0xFF, 0x7F, // Logical Maximum (32767)
    0x75, 0x10, //     Report Size (16)
    0x95, 0x04, //     Report Count (4)
    0x81, 0x02, //     Input (Data, Variable, Absolute) -> bits 0..64
    0xA4, //           Push global state
    0x05, 0x02, //     Usage Page (Simulation Controls)
    0x09, 0xC5, //     Usage (Brake - Left Trigger)
    0x09, 0xC4, //     Usage (Accelerator - Right Trigger)
    0x15, 0x00, //     Logical Minimum (0)
    0x26, 0xFF, 0x03, // Logical Maximum (1023)
    0x75, 0x0A, //     Report Size (10)
    0x95, 0x02, //     Report Count (2)
    0x81, 0x02, //     Input (Data, Variable, Absolute) -> bits 64..84 (unaligned!)
    0xB4, //           Pop global state (restores Usage Page 0x01, Report ID 1)
    0x09, 0x39, //     Usage (Hat Switch)
    0x15, 0x00, //     Logical Minimum (0)
    0x25, 0x07, //     Logical Maximum (7)
    0x35, 0x00, //     Physical Minimum (0)
    0x46, 0x3B, 0x01, // Physical Maximum (315)
    0x65, 0x14, //     Unit (Eng Rot: Angular Pos)
    0x55, 0x00, //     Unit Exponent (0)
    0x75, 0x04, //     Report Size (4)
    0x95, 0x01, //     Report Count (1)
    0x81, 0x42, //     Input (Data, Variable, Absolute, Null State) -> bits 84..88
    0x05, 0x09, //     Usage Page (Button)
    0x19, 0x01, //     Usage Minimum (Button 1)
    0x29, 0x0C, //     Usage Maximum (Button 12)
    0x15, 0x00, //     Logical Minimum (0)
    0x25, 0x01, //     Logical Maximum (1)
    0x75, 0x01, //     Report Size (1)
    0x95, 0x0C, //     Report Count (12)
    0x81, 0x02, //     Input (Data, Variable, Absolute) -> bits 88..100
    0x75, 0x04, //     Report Size (4)
    0x95, 0x01, //     Report Count (1)
    0x81, 0x03, //     Input (Constant, Variable, Absolute) -> bits 100..104
    0xC0, //   End Collection (Physical)
    0x85, 0x02, //   Report ID (2) - Output Rumble
    0x06, 0x00, 0xFF, // Usage Page (Vendor-Defined 0xFF00)
    0x09, 0x01, //   Usage (Vendor 0x01 - Strong Motor)
    0x09, 0x02, //   Usage (Vendor 0x02 - Weak Motor)
    0x15, 0x00, //   Logical Minimum (0)
    0x26, 0xFF, 0x00, // Logical Maximum (255)
    0x75, 0x08, //   Report Size (8)
    0x95, 0x02, //   Report Count (2)
    0x91, 0x02, //   Output (Data, Variable, Absolute) -> 2 bytes payload
    0xC0, // End Collection (Application)
];

#[test]
fn parses_and_roundtrips_boot_mouse() {
    let desc = parse_report_descriptor(BOOT_MOUSE_DESCRIPTOR).expect("parse boot mouse");
    assert!(!desc.uses_report_ids);
    assert_eq!(desc.primary_usage_page, 0x01);
    assert_eq!(desc.primary_usage, 0x02);
    assert_eq!(desc.collections.len(), 2);
    assert_eq!(desc.collections[0].kind, CollectionKind::Application);
    assert_eq!(desc.collections[1].kind, CollectionKind::Physical);
    assert_eq!(desc.collections[1].parent_id, Some(0));
    assert_eq!(desc.layouts.len(), 1);
    assert_eq!(desc.layouts[0].bit_length, 32);
    assert_eq!(desc.layouts[0].wire_byte_length, 4);

    // Check padding & relative flags
    assert!(desc.fields[1].flags.is_constant);
    assert!(desc.fields[2].flags.is_relative);
    assert!(desc.fields[2].flags.is_variable);
    assert!(desc.fields[2].is_signed);
    assert_eq!(desc.fields[2].logical_minimum, -127);
    assert_eq!(desc.fields[2].logical_maximum, 127);

    // Report: buttons 1 & 3 pressed (0b101 = 5), X = -12 (0xF4), Y = +25 (0x19), Wheel = -1 (0xFF)
    let raw = [0x05u8, (-12i8) as u8, 25u8, (-1i8) as u8];
    let decoded = decode_report(&desc, ReportKind::Input, &raw).expect("decode mouse");
    assert_eq!(decoded.report_id, 0);
    assert_eq!(decoded.fields.len(), 6);
    assert_eq!(decoded.fields[0].usage_name, "Button 1");
    assert_eq!(decoded.fields[0].signed_value, 1);
    assert_eq!(decoded.fields[1].signed_value, 0);
    assert_eq!(decoded.fields[2].usage_name, "Button 3");
    assert_eq!(decoded.fields[2].signed_value, 1);
    assert_eq!(decoded.fields[3].usage_name, "X");
    assert_eq!(decoded.fields[3].signed_value, -12);
    assert_eq!(decoded.fields[4].usage_name, "Y");
    assert_eq!(decoded.fields[4].signed_value, 25);
    assert_eq!(decoded.fields[5].usage_name, "Wheel");
    assert_eq!(decoded.fields[5].signed_value, -1);

    let reencoded_inputs: Vec<FieldValueInput> = decoded
        .fields
        .iter()
        .map(|f| FieldValueInput::by_index(f.field_index, f.element_index, f.signed_value))
        .collect();
    let wire = encode_report(&desc, ReportKind::Input, 0, &reencoded_inputs).expect("encode mouse");
    assert_eq!(wire, raw);
}

#[test]
fn parses_and_roundtrips_boot_keyboard_input_and_output() {
    let hex = encode_hex(BOOT_KEYBOARD_DESCRIPTOR);
    let desc = parse_report_descriptor_hex(&hex).expect("parse boot keyboard hex");
    assert!(!desc.uses_report_ids);
    assert_eq!(desc.primary_usage_page, 0x01);
    assert_eq!(desc.primary_usage, 0x06);
    assert_eq!(desc.layouts.len(), 2);

    // Input: LeftControl (bit 0) + LeftShift (bit 1) = 0x03, reserved = 0, keys = [A(0x04), Enter(0x28), 0, 0, 0, 0]
    let kbd_in = [0x03u8, 0x00, 0x04, 0x28, 0x00, 0x00, 0x00, 0x00];
    let decoded = decode_report(&desc, ReportKind::Input, &kbd_in).expect("decode keyboard input");
    assert_eq!(decoded.fields[0].usage_name, "Keyboard LeftControl");
    assert_eq!(decoded.fields[0].signed_value, 1);
    assert_eq!(decoded.fields[1].usage_name, "Keyboard LeftShift");
    assert_eq!(decoded.fields[1].signed_value, 1);
    assert!(decoded.fields[8].is_array);
    assert_eq!(decoded.fields[8].usage, 0x04);
    assert_eq!(decoded.fields[8].usage_name, "Keyboard A");
    assert_eq!(decoded.fields[9].usage, 0x28);
    assert_eq!(decoded.fields[9].usage_name, "Keyboard Return (ENTER)");

    // Output: Num Lock (LED 1) + Caps Lock (LED 2) = 0b0000_0011 = 0x03
    let led_wire = encode_report(
        &desc,
        ReportKind::Output,
        0,
        &[
            FieldValueInput::by_usage(0x08, 0x01, 1),
            FieldValueInput::by_usage(0x08, 0x02, 1),
        ],
    )
    .expect("encode keyboard LEDs");
    assert_eq!(led_wire, vec![0x03]);

    let decoded_leds = decode_report(&desc, ReportKind::Output, &led_wire).expect("decode LEDs");
    assert_eq!(decoded_leds.fields[0].usage_name, "Num Lock");
    assert_eq!(decoded_leds.fields[0].signed_value, 1);
    assert_eq!(decoded_leds.fields[1].usage_name, "Caps Lock");
    assert_eq!(decoded_leds.fields[1].signed_value, 1);
    assert_eq!(decoded_leds.fields[2].signed_value, 0);
}

#[test]
fn parses_and_roundtrips_consumer_control_with_report_id() {
    let desc = parse_report_descriptor(CONSUMER_CONTROL_DESCRIPTOR).expect("parse consumer");
    assert!(desc.uses_report_ids);
    assert_eq!(desc.primary_usage_page, 0x0C);
    assert_eq!(desc.primary_usage, 0x01);
    assert_eq!(desc.layouts[0].wire_byte_length, 2);

    // Volume Increment (bit 0) + Play/Pause (bit 3) => payload 0b0000_1001 = 0x09
    let wire = encode_report(
        &desc,
        ReportKind::Input,
        1,
        &[
            FieldValueInput::by_usage(0x0C, 0xE9, 1),
            FieldValueInput::by_usage(0x0C, 0xCD, 1),
        ],
    )
    .expect("encode consumer");
    assert_eq!(wire, vec![0x01, 0x09]);

    let decoded = decode_report(&desc, ReportKind::Input, &wire).expect("decode consumer");
    assert_eq!(decoded.report_id, 1);
    assert_eq!(decoded.fields[0].usage_name, "Volume Increment");
    assert_eq!(decoded.fields[0].signed_value, 1);
    assert_eq!(decoded.fields[3].usage_name, "Play/Pause");
    assert_eq!(decoded.fields[3].signed_value, 1);
}

#[test]
fn parses_dual_stick_gamepad_push_pop_unaligned_bits_and_deadzone() {
    let desc = parse_report_descriptor(DUAL_STICK_GAMEPAD_DESCRIPTOR).expect("parse dual-stick gamepad");
    assert!(desc.uses_report_ids);
    assert_eq!(desc.primary_usage_page, 0x01);
    assert_eq!(desc.primary_usage, 0x05);
    assert_eq!(desc.layouts.len(), 2);

    let input_layout = desc
        .layouts
        .iter()
        .find(|l| l.report_kind == ReportKind::Input && l.report_id == 1)
        .expect("input layout");
    assert_eq!(input_layout.bit_length, 104);
    assert_eq!(input_layout.byte_length, 13);
    assert_eq!(input_layout.wire_byte_length, 14);

    let output_layout = desc
        .layouts
        .iter()
        .find(|l| l.report_kind == ReportKind::Output && l.report_id == 2)
        .expect("output layout");
    assert_eq!(output_layout.wire_byte_length, 3);

    // Verify Push/Pop restored Generic Desktop page for Hat Switch after Simulation triggers
    let hat_field = desc
        .fields
        .iter()
        .find(|f| f.usages.contains(&0x0001_0039))
        .expect("hat switch field");
    assert_eq!(hat_field.usage_page, 0x01);
    assert_eq!(hat_field.bit_offset, 84);
    assert_eq!(hat_field.bit_size, 4);
    assert!(hat_field.flags.has_null_state);
    assert_eq!(hat_field.physical_maximum, 315);

    // Encode complex unaligned gamepad report:
    // Left stick: X = -16384 (~ -0.5), Y = 32767 (1.0)
    // Right stick: Rx = 1500 (~ 0.045, inside 0.10 deadzone), Ry = -1000 (~ -0.03)
    // Triggers (10-bit unaligned): Brake = 512 (~ 0.5), Accelerator = 1023 (1.0)
    // Hat Switch (4-bit): 1 = NorthEast
    // Buttons: Button 1, Button 4, Button 12 pressed
    let encoded = encode_report(
        &desc,
        ReportKind::Input,
        1,
        &[
            FieldValueInput::by_usage(0x01, 0x30, -16_384),
            FieldValueInput::by_usage(0x01, 0x31, 32_767),
            FieldValueInput::by_usage(0x01, 0x33, 1_500),
            FieldValueInput::by_usage(0x01, 0x34, -1_000),
            FieldValueInput::by_usage(0x02, 0xC5, 512),
            FieldValueInput::by_usage(0x02, 0xC4, 1_023),
            FieldValueInput::by_usage(0x01, 0x39, 1),
            FieldValueInput::by_usage(0x09, 1, 1),
            FieldValueInput::by_usage(0x09, 4, 1),
            FieldValueInput::by_usage(0x09, 12, 1),
        ],
    )
    .expect("encode gamepad input");
    assert_eq!(encoded.len(), 14);
    assert_eq!(encoded[0], 1);

    // Bit-exact decode -> re-encode round-trip check!
    let decoded = decode_report(&desc, ReportKind::Input, &encoded).expect("decode gamepad");
    let roundtrip_inputs: Vec<FieldValueInput> = decoded
        .fields
        .iter()
        .map(|f| FieldValueInput::by_index(f.field_index, f.element_index, f.signed_value))
        .collect();
    let reencoded = encode_report(&desc, ReportKind::Input, 1, &roundtrip_inputs).expect("reencode gamepad");
    assert_eq!(reencoded, encoded);

    // Radial deadzone check: Right stick (1500, -1000) is inside 0.10 radius => zeroed to (0.0, 0.0)
    let radial = decode_gamepad_state(
        &desc,
        &encoded,
        Some(DeadzoneConfig {
            mode: DeadzoneMode::Radial,
            inner_deadzone: 0.10,
            outer_deadzone: 0.0,
        }),
    )
    .expect("decode gamepad radial");
    assert_eq!(radial.report_id, 1);
    assert!(radial.left_x < -0.4 && radial.left_x > -0.6);
    assert!(radial.left_y > 0.85 && radial.left_y <= 1.0);
    assert_eq!(radial.right_x, 0.0);
    assert_eq!(radial.right_y, 0.0);
    assert!((radial.left_trigger - (512.0 / 1023.0)).abs() < 1e-4);
    assert!((radial.right_trigger - 1.0).abs() < 1e-6);
    assert_eq!(radial.hat_direction, HatDirection::NorthEast);
    assert_eq!(radial.pressed_buttons, vec![1, 4, 12]);
    assert_eq!(radial.buttons_mask(), (1 << 0) | (1 << 3) | (1 << 11));
    assert_eq!(radial.buttons_mask_low, (1 << 0) | (1 << 3) | (1 << 11));
    assert_eq!(radial.buttons_mask_high, 0);

    // Axial deadzone check with tiny inner deadzone (0.01): Right stick is non-zero
    let axial = decode_gamepad_state(
        &desc,
        &encoded,
        Some(DeadzoneConfig {
            mode: DeadzoneMode::Axial,
            inner_deadzone: 0.01,
            outer_deadzone: 0.0,
        }),
    )
    .expect("decode gamepad axial");
    assert!(axial.right_x > 0.0);
    assert!(axial.right_y < 0.0);

    // Hat null state (value 8 outside 0..=7) => Center
    let centered_hat_wire =
        encode_report(&desc, ReportKind::Input, 1, &[FieldValueInput::by_usage(0x01, 0x39, 8)])
            .expect("encode hat null");
    let centered = decode_gamepad_state(&desc, &centered_hat_wire, None).expect("decode hat null");
    assert_eq!(centered.hat_direction, HatDirection::Center);

    // Report ID 2 Output rumble motor report
    let rumble_wire = encode_report(
        &desc,
        ReportKind::Output,
        2,
        &[
            FieldValueInput::by_usage(0xFF00, 0x01, 200),
            FieldValueInput::by_usage(0xFF00, 0x02, 128),
        ],
    )
    .expect("encode output rumble");
    assert_eq!(rumble_wire, vec![0x02, 200, 128]);
}

#[test]
fn usage_table_lookup_covers_standard_and_vendor_pages() {
    assert_eq!(usage_page_name(0x01), "Generic Desktop");
    assert_eq!(usage_page_name(0x02), "Simulation Controls");
    assert_eq!(usage_page_name(0x07), "Keyboard/Keypad");
    assert_eq!(usage_page_name(0x08), "LED");
    assert_eq!(usage_page_name(0x09), "Button");
    assert_eq!(usage_page_name(0x0C), "Consumer");
    assert_eq!(usage_page_name(0x0D), "Digitizer");
    assert_eq!(usage_page_name(0xFF42), "Vendor-Defined (0xFF42)");

    assert_eq!(usage_name(0x01, 0x05), "Gamepad");
    assert_eq!(usage_name(0x01, 0x39), "Hat Switch");
    assert_eq!(usage_name(0x02, 0xC4), "Accelerator");
    assert_eq!(usage_name(0x07, 0x04), "Keyboard A");
    assert_eq!(usage_name(0x08, 0x02), "Caps Lock");
    assert_eq!(usage_name(0x09, 7), "Button 7");
    assert_eq!(usage_name(0x0C, 0xE9), "Volume Increment");
    assert_eq!(usage_name(0x0D, 0x42), "Tip Switch");
    assert_eq!(usage_name(0xFF00, 0x0010), "Vendor Usage 0x0010");

    let resolved = lookup_usage(0x01, 0x30);
    assert_eq!(resolved.usage_page_name, "Generic Desktop");
    assert_eq!(resolved.usage_name, "X");
}

#[test]
fn hotplug_snapshot_diff_detects_attach_detach_and_replacement() {
    let dev_a = HidDeviceInfo {
        path: "/dev/hidraw0".to_owned(),
        vendor_id: 0x046D,
        product_id: 0xC52B,
        bus_type: HidBusType::Usb,
        name: "Receiver".to_owned(),
        manufacturer: Some("Logitech".to_owned()),
        serial_number: Some("SN-1".to_owned()),
        usage_page: 0x01,
        usage: 0x02,
        interface_number: 0,
        report_descriptor_hex: None,
    };
    let dev_b = HidDeviceInfo {
        path: "/dev/hidraw1".to_owned(),
        vendor_id: 0x054C,
        product_id: 0x0CE6,
        bus_type: HidBusType::Bluetooth,
        name: "DualSense".to_owned(),
        manufacturer: Some("Sony".to_owned()),
        serial_number: Some("SN-2".to_owned()),
        usage_page: 0x01,
        usage: 0x05,
        interface_number: -1,
        report_descriptor_hex: None,
    };

    let attached = diff_device_snapshots(std::slice::from_ref(&dev_a), &[dev_a.clone(), dev_b.clone()]);
    assert_eq!(attached.len(), 1);
    assert_eq!(attached[0].kind, HidHotplugKind::Attached);
    assert_eq!(attached[0].device.path, "/dev/hidraw1");

    let detached = diff_device_snapshots(&[dev_a.clone(), dev_b.clone()], std::slice::from_ref(&dev_a));
    assert_eq!(detached.len(), 1);
    assert_eq!(detached[0].kind, HidHotplugKind::Detached);
    assert_eq!(detached[0].device.path, "/dev/hidraw1");

    let mut replaced_a = dev_a.clone();
    replaced_a.product_id = 0xC534;
    let replaced = diff_device_snapshots(&[dev_a], &[replaced_a]);
    assert_eq!(replaced.len(), 2);
    assert_eq!(replaced[0].kind, HidHotplugKind::Detached);
    assert_eq!(replaced[1].kind, HidHotplugKind::Attached);
}

#[test]
fn live_host_probe_lists_devices_watches_hotplug_and_handles_missing_rumble() {
    let devices = hid_device::list_devices().expect("list_devices must not fail");
    for dev in &devices {
        assert!(!dev.path.is_empty());
    }

    let mut watcher = HidWatcher::start(HidWatcherOptions {
        poll_interval_ms: Some(100),
    })
    .expect("start HidWatcher");
    assert!(watcher.is_running());
    let _ = watcher.latest_snapshot();
    let _ = watcher.poll_events();
    watcher.stop();
    assert!(!watcher.is_running());

    // Non-existent path must return clean structured ERR_HID_UNAVAILABLE on rumble
    let rumble_err = hid_device::send_rumble(
        "/dev/hidraw_nonexistent_test_9999",
        RumbleCommand {
            strong_magnitude: 0.5,
            weak_magnitude: 0.25,
            duration_ms: 250,
        },
    )
    .expect_err("non-existent device rumble should fail cleanly");
    assert_eq!(rumble_err.code(), "ERR_HID_UNAVAILABLE");
    assert!(matches!(rumble_err, HidError::Unavailable(_)));
}

#[cfg(target_os = "linux")]
#[test]
fn parses_linux_hidraw_uevent_lines() {
    let uevent = "\
DRIVER=hid-generic
HID_ID=0003:0000054C:00000CE6
HID_NAME=Sony Interactive Entertainment Wireless Controller
HID_PHYS=usb-0000:00:14.0-1/input3
HID_UNIQ=AA:BB:CC:DD:EE:FF
MODALIAS=hid:b0003g0001v0000054Cp00000CE6
";
    let parsed = hid_device::backend::linux::parse_linux_uevent(uevent);
    assert_eq!(parsed.bus_type, Some(HidBusType::Usb));
    assert_eq!(parsed.vendor_id, 0x054C);
    assert_eq!(parsed.product_id, 0x0CE6);
    assert_eq!(parsed.name, "Sony Interactive Entertainment Wireless Controller");
    assert_eq!(parsed.serial_number.as_deref(), Some("AA:BB:CC:DD:EE:FF"));
}

#[test]
fn rejects_untrusted_crafted_descriptor_layouts_and_bit_overflows() {
    let valid = parse_report_descriptor(BOOT_MOUSE_DESCRIPTOR).expect("parse valid");

    // 1) Numbered descriptor with wire_byte_length == 0 must not panic on wire[0]
    let mut zero_wire = valid.clone();
    zero_wire.uses_report_ids = true;
    zero_wire.layouts[0].report_id = 1;
    zero_wire.layouts[0].wire_byte_length = 0;
    zero_wire.fields.iter_mut().for_each(|f| f.report_id = 1);
    let err = encode_report(&zero_wire, ReportKind::Input, 1, &[]).expect_err("must reject zero wire len");
    assert!(matches!(err, HidError::InvalidReport(_)));

    // 2) Huge wire_byte_length must be rejected before allocating
    let mut huge_wire = valid.clone();
    huge_wire.layouts[0].byte_length = u32::MAX / 2;
    huge_wire.layouts[0].wire_byte_length = u32::MAX / 2;
    let err = encode_report(&huge_wire, ReportKind::Input, 0, &[]).expect_err("must reject huge wire len");
    assert!(matches!(err, HidError::InvalidReport(_)));

    // 3) Field bit_offset overflow must be rejected cleanly
    let mut overflow_field = valid.clone();
    overflow_field.fields[0].bit_offset = u32::MAX - 2;
    let err = decode_report(&overflow_field, ReportKind::Input, &[0, 0, 0, 0])
        .expect_err("must reject bit offset overflow");
    assert!(matches!(err, HidError::InvalidReport(_)));

    // 4) Huge report_count must be rejected cleanly
    let mut huge_count = valid;
    huge_count.fields[0].report_count = u32::MAX;
    let err = decode_report(&huge_count, ReportKind::Input, &[0, 0, 0, 0])
        .expect_err("must reject huge report_count");
    assert!(matches!(err, HidError::InvalidReport(_)));
}

#[test]
fn rejects_descriptor_memory_amplification_and_mixed_report_id_zero() {
    // Memory amplification: 20 Report IDs x 4096 elements > 65,536 element budget
    let mut amp = Vec::new();
    amp.extend_from_slice(&[0x05, 0x09, 0x09, 0x01, 0xA1, 0x01]);
    for id in 1u8..=20 {
        amp.extend_from_slice(&[
            0x85, id, // Report ID
            0x19, 0x01, // Usage Min (1)
            0x2A, 0x00, 0x10, // Usage Max (4096)
            0x75, 0x01, // Report Size (1)
            0x96, 0x00, 0x10, // Report Count (4096)
            0x81, 0x02, // Input (Data, Var)
        ]);
    }
    amp.push(0xC0);
    let err = parse_report_descriptor(&amp).expect_err("must reject descriptor element amplification");
    assert!(matches!(err, HidError::InvalidDescriptor(_)));

    // Mixed Report ID 0 (field before first Report ID) + Report ID 1
    let mixed: &[u8] = &[
        0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, // Collection
        0x09, 0x30, 0x15, 0x00, 0x25, 0xFF, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02, // ID 0 field!
        0x85, 0x01, // Report ID (1)
        0x09, 0x31, 0x81, 0x02, // ID 1 field
        0xC0,
    ];
    let err = parse_report_descriptor(mixed).expect_err("must reject mixed report ID 0 and numbered IDs");
    assert!(matches!(err, HidError::InvalidDescriptor(_)));

    // Oversized hex descriptor (> 65,536 decoded bytes) must fail fast during streaming decode
    let oversized_hex = "00".repeat(65_537);
    let err = parse_report_descriptor_hex(&oversized_hex)
        .expect_err("must reject oversized hex descriptor without unbounded allocation");
    assert!(matches!(err, HidError::InvalidDescriptor(_)));
}

#[test]
fn handles_array_usage_offset_and_mixed_explicit_range_usages() {
    // Array item with Logical Min 0..=1 selecting explicit usages [Button 4, Button 7]
    let array_desc_bytes: &[u8] = &[
        0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, // Gamepad Application
        0x05, 0x09, // Usage Page (Button)
        0x09, 0x04, // Usage (Button 4)
        0x09, 0x07, // Usage (Button 7)
        0x15, 0x00, // Logical Min (0)
        0x25, 0x01, // Logical Max (1)
        0x75, 0x08, // Report Size (8)
        0x95, 0x01, // Report Count (1)
        0x81, 0x00, // Input (Data, Array, Abs)
        0xC0,
    ];
    let array_desc = parse_report_descriptor(array_desc_bytes).expect("parse array desc");

    let dec0 = decode_report(&array_desc, ReportKind::Input, &[0]).expect("decode 0");
    assert_eq!(dec0.fields[0].usage_page, 0x09);
    assert_eq!(dec0.fields[0].usage, 4);
    let pad0 = decode_gamepad_state(&array_desc, &[0], None).expect("gamepad 0");
    assert_eq!(pad0.pressed_buttons, vec![4]);

    let dec1 = decode_report(&array_desc, ReportKind::Input, &[1]).expect("decode 1");
    assert_eq!(dec1.fields[0].usage, 7);
    let pad1 = decode_gamepad_state(&array_desc, &[1], None).expect("gamepad 1");
    assert_eq!(pad1.pressed_buttons, vec![7]);

    let dec_oob = decode_report(&array_desc, ReportKind::Input, &[2]).expect("decode out of range");
    assert_eq!(dec_oob.fields[0].usage, 0);
    let pad_oob = decode_gamepad_state(&array_desc, &[2], None).expect("gamepad out of range");
    assert!(pad_oob.pressed_buttons.is_empty());

    // Mixed explicit Usage(Button 1) + Usage Min(Button 4)..Usage Max(Button 5) in one Main item
    let mixed_usage_bytes: &[u8] = &[
        0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, // Gamepad Application
        0x05, 0x09, // Usage Page (Button)
        0x09, 0x01, // Usage (Button 1)
        0x19, 0x04, // Usage Min (Button 4)
        0x29, 0x05, // Usage Max (Button 5)
        0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x03, 0x81, 0x02, // 3 x 1-bit Var
        0x75, 0x05, 0x95, 0x01, 0x81, 0x03, // 5-bit padding
        0xC0,
    ];
    let mixed_desc = parse_report_descriptor(mixed_usage_bytes).expect("parse mixed usages");
    let wire = encode_report(
        &mixed_desc,
        ReportKind::Input,
        0,
        &[
            FieldValueInput::by_usage(0x09, 1, 1),
            FieldValueInput::by_usage(0x09, 5, 1),
        ],
    )
    .expect("encode mixed usages");
    assert_eq!(wire, vec![0b0000_0101]);
    let decoded = decode_report(&mixed_desc, ReportKind::Input, &wire).expect("decode mixed usages");
    assert_eq!(decoded.fields[0].usage, 1);
    assert_eq!(decoded.fields[1].usage, 4);
    assert_eq!(decoded.fields[2].usage, 5);
}

#[test]
fn prevents_nan_normalization_deadzone_nan_and_high_button_mask_truncation() {
    // Deadzone rejects NaN / Inf stick coordinates
    let err = hid_device::apply_stick_deadzone(f64::NAN, 0.0, DeadzoneConfig::default())
        .expect_err("NaN stick coordinate must be rejected");
    assert!(matches!(err, HidError::InvalidArgument(_)));

    // High-magnitude logical bounds (2^54 .. 2^54 + 1) must not produce 0/0 = NaN
    let mut desc = parse_report_descriptor(BOOT_MOUSE_DESCRIPTOR).expect("parse");
    desc.fields.clear();
    desc.layouts[0].bit_length = 64;
    desc.layouts[0].byte_length = 8;
    desc.layouts[0].wire_byte_length = 8;
    desc.fields.push(hid_device::HidField {
        index: 0,
        collection_id: Some(0),
        report_kind: ReportKind::Input,
        report_id: 0,
        bit_offset: 0,
        bit_size: 64,
        report_count: 1,
        usage_page: 0x01,
        usage_page_name: "Generic Desktop".to_owned(),
        usages: vec![0x0001_0030],
        usage_minimum: None,
        usage_maximum: None,
        logical_minimum: 1i64 << 54,
        logical_maximum: (1i64 << 54) + 1,
        is_signed: false,
        physical_minimum: 0,
        physical_maximum: 0,
        unit: 0,
        unit_exponent: 0,
        flags: hid_device::HidItemFlags::from_raw(0x02),
    });
    let low_bytes = (1u64 << 54).to_le_bytes();
    let dec = decode_report(&desc, ReportKind::Input, &low_bytes).expect("decode 2^54");
    assert!(dec.fields[0].normalized.is_finite());
    assert_eq!(dec.fields[0].normalized, 0.0);
    let pad = decode_gamepad_state(&desc, &low_bytes, None).expect("gamepad decode finite");
    assert!(pad.left_x.is_finite() && pad.left_y.is_finite());

    // Buttons 1 and 54 pressed simultaneously preserve exact 64-bit mask via low/high u32
    let btn54_desc_bytes: &[u8] = &[
        0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, // Gamepad
        0x05, 0x09, 0x19, 0x01, 0x29, 0x38, // Buttons 1..=56
        0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x38, 0x81, 0x02, // 56 bits (7 bytes)
        0xC0,
    ];
    let btn54_desc = parse_report_descriptor(btn54_desc_bytes).expect("parse 56-button gamepad");
    let wire = encode_report(
        &btn54_desc,
        ReportKind::Input,
        0,
        &[
            FieldValueInput::by_usage(0x09, 1, 1),
            FieldValueInput::by_usage(0x09, 54, 1),
        ],
    )
    .expect("encode buttons 1 & 54");
    let pad = decode_gamepad_state(&btn54_desc, &wire, None).expect("decode buttons 1 & 54");
    assert_eq!(pad.pressed_buttons, vec![1, 54]);
    assert_eq!(pad.buttons_mask_low, 1);
    assert_eq!(pad.buttons_mask_high, 1 << (54 - 33));
    assert_eq!(pad.buttons_mask(), (1u64 << 53) | 1);
}

#[cfg(target_os = "linux")]
#[test]
fn rejects_opening_non_hidraw_or_traversal_paths_on_linux() {
    let err_etc = match hid_device::open_device("/etc/passwd") {
        Ok(_) => panic!("must refuse opening /etc/passwd"),
        Err(err) => err,
    };
    assert!(matches!(err_etc, HidError::InvalidArgument(_)));

    let err_trav = match hid_device::open_device("/dev/hidraw0/../../etc/passwd") {
        Ok(_) => panic!("must refuse path traversal"),
        Err(err) => err,
    };
    assert!(matches!(err_trav, HidError::InvalidArgument(_)));

    let err_missing = match hid_device::open_device("/dev/hidraw999999") {
        Ok(_) => panic!("must refuse unregistered hidraw node"),
        Err(err) => err,
    };
    assert!(matches!(err_missing, HidError::NotFound(_)));
}
