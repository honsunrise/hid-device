//! Integration tests for the `nsh-hid` Native Shell module wrapper (zero mocks):
//! re-exports, capability sandbox enforcement, pure descriptor/codec/gamepad calls without OS
//! capabilities, and generated TypeScript declarations.

use nsh_hid::{
    DeadzoneConfig, DeadzoneMode, FieldValueInput, ReportKind, decode_gamepad_state, decode_report,
    encode_report, parse_report_descriptor, usage_name, usage_page_name,
};

const SIMPLE_GAMEPAD_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, // Generic Desktop, Gamepad, Application
    0x09, 0x30, 0x09, 0x31, // X, Y
    0x15, 0x81, 0x25, 0x7F, // Logical -127..=127
    0x75, 0x08, 0x95, 0x02, 0x81, 0x02, // 2 x 8-bit signed
    0x05, 0x09, 0x19, 0x01, 0x29, 0x08, // Buttons 1..=8
    0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, // 8 x 1-bit buttons
    0xC0,
];

#[test]
fn reexported_hid_device_api_roundtrips_without_nsh_runtime() {
    let desc = parse_report_descriptor(SIMPLE_GAMEPAD_DESC).expect("parse descriptor");
    let wire = encode_report(
        &desc,
        ReportKind::Input,
        0,
        &[
            FieldValueInput::by_usage(0x01, 0x30, 127),
            FieldValueInput::by_usage(0x01, 0x31, -64),
            FieldValueInput::by_usage(0x09, 1, 1),
            FieldValueInput::by_usage(0x09, 5, 1),
        ],
    )
    .expect("encode report");
    assert_eq!(wire, vec![127u8, (-64i8) as u8, 0b0001_0001]);

    let decoded = decode_report(&desc, ReportKind::Input, &wire).expect("decode report");
    assert_eq!(decoded.fields[0].signed_value, 127);
    assert_eq!(decoded.fields[1].signed_value, -64);

    let pad = decode_gamepad_state(
        &desc,
        &wire,
        Some(DeadzoneConfig {
            mode: DeadzoneMode::Radial,
            inner_deadzone: 0.05,
            outer_deadzone: 0.0,
        }),
    )
    .expect("decode gamepad");
    assert!(pad.left_x > 0.85);
    assert!(pad.left_y < -0.4);
    assert_eq!(pad.pressed_buttons, vec![1, 5]);
    assert_eq!(usage_page_name(0x01), "Generic Desktop");
    assert_eq!(usage_name(0x01, 0x05), "Gamepad");
}

#[cfg(feature = "nsh")]
mod nsh_capability_tests {
    use std::sync::Arc;

    use nsh_core::access::{Access, Capabilities, TrustedPaths};
    use nsh_core::element::{Quotas, System, codes, declarations};
    use nsh_hid::{
        FieldValueInput, Hid, HidDevice, HidWatcher, HidWatcherOptions, ReportKind, RumbleCommand,
        authorize_hid_access,
    };

    use super::SIMPLE_GAMEPAD_DESC;

    fn make_system(application: bool) -> System {
        let mut declared = Capabilities::default();
        declared.application = application;
        System::new(
            Arc::new(Access {
                declared,
                granted: None,
            }),
            None,
            TrustedPaths::default(),
            Quotas::default(),
        )
    }

    fn make_unrestricted_system() -> System {
        System::new(Arc::new(Access::all()), None, TrustedPaths::default(), Quotas::default())
    }

    #[test]
    fn pure_hid_operations_require_no_os_capabilities() {
        let desc = Hid::parse_descriptor(SIMPLE_GAMEPAD_DESC.to_vec()).expect("parse");
        let wire = Hid::encode_report(
            desc.clone(),
            ReportKind::Input,
            0,
            vec![
                FieldValueInput::by_usage(0x01, 0x30, 100),
                FieldValueInput::by_usage(0x09, 2, 1),
            ],
        )
        .expect("encode");
        let decoded = Hid::decode_report(desc.clone(), ReportKind::Input, wire.clone()).expect("decode");
        assert_eq!(decoded.fields[0].signed_value, 100);
        let pad = Hid::decode_gamepad(desc, wire, None).expect("gamepad");
        assert_eq!(pad.pressed_buttons, vec![2]);
        assert_eq!(Hid::usage_page_name(0x0C), "Consumer");
        assert_eq!(Hid::usage_name(0x0C, 0xE2), "Mute");
    }

    #[test]
    fn host_hid_operations_enforce_application_capability() {
        let denied = make_system(false);
        let err = authorize_hid_access(&denied, "listDevices").expect_err("must deny");
        assert_eq!(err.code(), codes::ACCESS_DENIED);

        let list_err = Hid::list_devices(make_system(false)).expect_err("list_devices denied");
        assert_eq!(list_err.code(), Some(codes::ACCESS_DENIED));

        let open_err = match HidDevice::open("/dev/hidraw0".to_owned(), make_system(false)) {
            Ok(_) => panic!("HidDevice.open must deny without capability"),
            Err(err) => err,
        };
        assert_eq!(open_err.code(), Some(codes::ACCESS_DENIED));

        let watch_err = match HidWatcher::start(None, make_system(false)) {
            Ok(_) => panic!("HidWatcher.start must deny without capability"),
            Err(err) => err,
        };
        assert_eq!(watch_err.code(), Some(codes::ACCESS_DENIED));

        let rumble_err = Hid::rumble(
            "/dev/hidraw0".to_owned(),
            RumbleCommand {
                strong_magnitude: 0.5,
                weak_magnitude: 0.5,
                duration_ms: 100,
            },
            make_system(false),
        )
        .expect_err("rumble denied");
        assert_eq!(rumble_err.code(), Some(codes::ACCESS_DENIED));

        // Granted via `capabilities.application: true`
        let devices = Hid::list_devices(make_system(true)).expect("list_devices permitted");
        let _ = devices.len();

        let mut watcher = HidWatcher::start(
            Some(HidWatcherOptions {
                poll_interval_ms: Some(150),
            }),
            make_system(true),
        )
        .expect("HidWatcher permitted");
        assert!(watcher.is_running());
        watcher.stop();
        assert!(!watcher.is_running());

        // Unrestricted standalone mode
        let _ = Hid::list_devices(make_unrestricted_system()).expect("unrestricted permitted");
        let missing_rumble = Hid::rumble(
            "/dev/hidraw_does_not_exist_9999".to_owned(),
            RumbleCommand {
                strong_magnitude: 0.5,
                weak_magnitude: 0.25,
                duration_ms: 100,
            },
            make_unrestricted_system(),
        )
        .expect_err("non-existent device rumble should return ERR_HID_UNAVAILABLE");
        assert_eq!(missing_rumble.code(), Some("ERR_HID_UNAVAILABLE"));

        // Even with capabilities.application=true, HidDevice.open must reject regular filesystem paths
        let fs_bypass_err = match HidDevice::open("/etc/passwd".to_owned(), make_system(true)) {
            Ok(_) => panic!("HidDevice.open must refuse arbitrary filesystem paths"),
            Err(err) => err,
        };
        assert_ne!(fs_bypass_err.code(), Some(codes::ACCESS_DENIED));
    }

    #[test]
    fn typescript_declarations_export_hid_module_classes_and_types() {
        let ui_set = nsh_hid::registry();
        let dts = declarations(&ui_set, &[]);
        for symbol in [
            "Hid",
            "HidDevice",
            "HidWatcher",
            "parseDescriptor",
            "parseDescriptorHex",
            "decodeReport",
            "encodeReport",
            "decodeGamepad",
            "usagePageName",
            "usageName",
            "lookupUsage",
            "listDevices",
            "rumble",
            "HidReportDescriptor",
            "DecodedReport",
            "GamepadState",
            "DeadzoneConfig",
            "HidDeviceInfo",
            "HidHotplugEvent",
            "RumbleCommand",
        ] {
            assert!(dts.contains(symbol), "TypeScript declarations must export {symbol}:\n{dts}");
        }
    }
}
