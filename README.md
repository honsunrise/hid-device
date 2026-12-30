# hid-device

Pure-Rust USB HID 1.11 Report Descriptor parser, bit-exact report codec, cross-platform HID device I/O and hotplug engine, and Gamepad abstraction (`hid-device`), with an optional Native Shell (`nshm`) module wrapper (`nsh-hid`).

## Workspace Layout

| Crate | Path | Description |
| --- | --- | --- |
| `hid-device` | [`.`](.) | Standalone pure-Rust HID descriptor parser, bit-exact report codec, Usage Tables lookup, cross-platform HID backend (Linux `hidraw`/sysfs/`evdev`, macOS IOKit, Windows `hid.dll`/`setupapi.dll`), hotplug watcher, and Gamepad abstraction. Zero `nsh-core` dependency by default; zero compile-time `libudev` / `libhidapi` C library dependencies. |
| `nsh-hid` | [`crates/nsh-hid`](crates/nsh-hid) | Native Shell (`nshm`) module exporting `Hid`, `HidDevice`, and `HidWatcher` under `"nsh-hid"` with `#![forbid(unsafe_code)]` and NSH capability enforcement. |

## Capabilities

- **USB HID 1.11 Report Descriptor Parser**: Parses short and long items, Global/Local/Main state tables, `Push`/`Pop` global stack, Usage Page and Usage/Usage Min-Max resolution, nested Collections (`Physical`, `Application`, `Logical`, `Report`, `NamedArray`, `UsageSwitch`, `UsageModifier`, `VendorDefined`), signed/unsigned Logical & Physical bounds, Unit/UnitExponent, and Main item flags.
- **Bit-Exact Report Codec**: `decode_report` extracts every field's bit offset, bit size, unsigned/signed integer value, normalized float (`-1.0..=1.0` or `0.0..=1.0`), and resolved usage names. `encode_report` packs arbitrary unaligned bit fields and two's complement signed integers back into wire bytes.
- **HID Usage Tables Lookup**: Built-in lookup for Generic Desktop (`0x01`), Simulation Controls (`0x02`), Keyboard/Keypad (`0x07`), LED (`0x08`), Button (`0x09`), Consumer (`0x0C`), Digitizer (`0x0D`), and Vendor-Defined (`0xFF00..=0xFFFF`) pages.
- **Cross-Platform Device I/O & Hotplug**:
  - **Linux**: Pure-Rust `/sys/class/hidraw/hidraw*` discovery (`device/uevent` + `device/report_descriptor`), validated `/dev/hidraw*` read/write and `HIDIOCSFEATURE`/`HIDIOCGFEATURE` ioctl, plus `evdev` `FF_RUMBLE` support.
  - **macOS**: Isolated `IOKit` / `CoreFoundation` backend.
  - **Windows**: Isolated Win32 `hid.dll` / `setupapi.dll` / `kernel32.dll` backend.
  - **Hotplug Watcher**: Background snapshot-diff watcher (`HidWatcher`) emitting `attached` / `detached` events with deterministic cleanup on `stop()` and `Drop`.
- **Gamepad Abstraction**: Decodes HID Gamepad/Joystick input reports into normalized dual-stick axes, triggers, 8-way Hat Switch, button bitmasks, and configurable radial/axial deadzones, plus a `RumbleCommand` helper.

## Security Model (`nsh-hid`)

Pure descriptor parsing, report encoding/decoding, usage table lookup, snapshot diffing, and gamepad normalization require no OS capabilities.

Host OS operations (`Hid.listDevices`, `Hid.rumble`, `HidDevice.open`, `HidWatcher.start`) enforce `capabilities.application: true` in `nsh.json` (or unrestricted standalone sessions).

## Usage

### Standalone Rust (`hid-device`)

```rust
use hid_device::{FieldValueInput, ReportKind, decode_report, encode_report, parse_report_descriptor};

let descriptor_bytes = [
    0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00,
    0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01,
    0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05,
    0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x81,
    0x25, 0x7F, 0x75, 0x08, 0x95, 0x02, 0x81, 0x06, 0xC0, 0xC0,
];

let desc = parse_report_descriptor(&descriptor_bytes)?;
let report = encode_report(
    &desc,
    ReportKind::Input,
    0,
    &[
        FieldValueInput::by_usage(0x09, 1, 1),
        FieldValueInput::by_usage(0x01, 0x30, -10),
        FieldValueInput::by_usage(0x01, 0x31, 15),
    ],
)?;
let decoded = decode_report(&desc, ReportKind::Input, &report)?;
assert_eq!(decoded.fields[3].signed_value, -10);
```

### Native Shell TSX (`nsh-hid`)

```tsx
import { Hid, HidWatcher } from "nsh-hid";

const desc = Hid.parseDescriptorHex("05010905a101...");
const wire = Hid.encodeReport(desc, "input", 1, [
  { usagePage: 0x01, usage: 0x30, value: -16384 },
]);
const state = Hid.decodeGamepad(desc, wire, {
  mode: "radial",
  innerDeadzone: 0.1,
  outerDeadzone: 0.0,
});

const devices = Hid.listDevices();
const watcher = HidWatcher.start({ pollIntervalMs: 500 });
const events = watcher.pollEvents();
watcher.stop();
```

See [`crates/nsh-hid/examples/hid-inspector`](crates/nsh-hid/examples/hid-inspector) for a complete interactive HID & Gamepad Studio verified end-to-end with `nsh-testing`.

## Verification

```bash
devenv shell -- bash -c '
  set -euo pipefail
  export CARGO_BUILD_JOBS=3
  taplo format --check
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo clippy -p hid-device --no-default-features --all-targets -- -D warnings
  cargo clippy -p nsh-hid --no-default-features --all-targets -- -D warnings
  cargo test --workspace
  cargo test -p hid-device --no-default-features
  cargo test -p nsh-hid --no-default-features
  RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
  cargo publish --workspace --dry-run --allow-dirty
'
```

## License

Licensed under the [Apache License, Version 2.0](LICENSE-APACHE).
