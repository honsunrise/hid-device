//! USB HID Usage Tables (HUT 1.5) lookup utilities.

#![forbid(unsafe_code)]

#[cfg(feature = "nsh")]
use nsh_core::element::JsObject;
use serde::{Deserialize, Serialize};

/// Resolved USB HID Usage Page and Usage display names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct UsageLookup {
    /// 16-bit HID Usage Page identifier.
    pub usage_page: u16,
    /// Human-readable HID Usage Page name.
    pub usage_page_name: String,
    /// 16-bit HID Usage identifier within the page.
    pub usage: u16,
    /// Human-readable HID Usage name.
    pub usage_name: String,
}

/// Resolves a USB HID Usage Page identifier (`0x0000..=0xFFFF`) to its standard name.
pub fn usage_page_name(page: u16) -> String {
    match page {
        0x0000 => "Undefined".to_owned(),
        0x0001 => "Generic Desktop".to_owned(),
        0x0002 => "Simulation Controls".to_owned(),
        0x0003 => "VR Controls".to_owned(),
        0x0004 => "Sport Controls".to_owned(),
        0x0005 => "Game Controls".to_owned(),
        0x0006 => "Generic Device Controls".to_owned(),
        0x0007 => "Keyboard/Keypad".to_owned(),
        0x0008 => "LED".to_owned(),
        0x0009 => "Button".to_owned(),
        0x000A => "Ordinal".to_owned(),
        0x000B => "Telephony".to_owned(),
        0x000C => "Consumer".to_owned(),
        0x000D => "Digitizer".to_owned(),
        0x000E => "Haptics".to_owned(),
        0x000F => "Physical Input Device".to_owned(),
        0x0010 => "Unicode".to_owned(),
        0x0014 => "Alphanumeric Display".to_owned(),
        0x0020 => "Sensors".to_owned(),
        0x0040 => "Medical Instruments".to_owned(),
        0x0084 => "Power Device".to_owned(),
        0x0085 => "Battery System".to_owned(),
        0x008C => "Barcode Scanner".to_owned(),
        0x0090 => "Camera Control".to_owned(),
        0xF1D0 => "FIDO Alliance".to_owned(),
        0xFF00..=0xFFFF => format!("Vendor-Defined (0x{page:04X})"),
        _ => format!("Usage Page 0x{page:04X}"),
    }
}

/// Resolves a `(usage_page, usage)` pair to its standard USB HID Usage name.
pub fn usage_name(page: u16, usage: u16) -> String {
    match page {
        0x0001 => generic_desktop_usage_name(usage),
        0x0002 => simulation_usage_name(usage),
        0x0007 => keyboard_usage_name(usage),
        0x0008 => led_usage_name(usage),
        0x0009 => button_usage_name(usage),
        0x000C => consumer_usage_name(usage),
        0x000D => digitizer_usage_name(usage),
        0xFF00..=0xFFFF => format!("Vendor Usage 0x{usage:04X}"),
        _ => format!("Usage 0x{usage:04X}"),
    }
}

/// Resolves both usage page and usage names into a structured [`UsageLookup`].
pub fn lookup_usage(page: u16, usage: u16) -> UsageLookup {
    UsageLookup {
        usage_page: page,
        usage_page_name: usage_page_name(page),
        usage,
        usage_name: usage_name(page, usage),
    }
}

fn generic_desktop_usage_name(usage: u16) -> String {
    match usage {
        0x0001 => "Pointer".to_owned(),
        0x0002 => "Mouse".to_owned(),
        0x0004 => "Joystick".to_owned(),
        0x0005 => "Gamepad".to_owned(),
        0x0006 => "Keyboard".to_owned(),
        0x0007 => "Keypad".to_owned(),
        0x0008 => "Multi-axis Controller".to_owned(),
        0x0030 => "X".to_owned(),
        0x0031 => "Y".to_owned(),
        0x0032 => "Z".to_owned(),
        0x0033 => "Rx".to_owned(),
        0x0034 => "Ry".to_owned(),
        0x0035 => "Rz".to_owned(),
        0x0036 => "Slider".to_owned(),
        0x0037 => "Dial".to_owned(),
        0x0038 => "Wheel".to_owned(),
        0x0039 => "Hat Switch".to_owned(),
        0x003A => "Counted Buffer".to_owned(),
        0x003B => "Byte Count".to_owned(),
        0x003C => "Motion Wakeup".to_owned(),
        0x003D => "Start".to_owned(),
        0x003E => "Select".to_owned(),
        0x0040 => "Vx".to_owned(),
        0x0041 => "Vy".to_owned(),
        0x0042 => "Vz".to_owned(),
        0x0043 => "Vbrx".to_owned(),
        0x0044 => "Vbry".to_owned(),
        0x0045 => "Vbrz".to_owned(),
        0x0046 => "Vno".to_owned(),
        0x0080 => "System Control".to_owned(),
        0x0081 => "System Power Down".to_owned(),
        0x0082 => "System Sleep".to_owned(),
        0x0083 => "System Wake Up".to_owned(),
        0x0090 => "D-pad Up".to_owned(),
        0x0091 => "D-pad Down".to_owned(),
        0x0092 => "D-pad Right".to_owned(),
        0x0093 => "D-pad Left".to_owned(),
        _ => format!("Usage 0x{usage:04X}"),
    }
}

fn simulation_usage_name(usage: u16) -> String {
    match usage {
        0x0001 => "Flight Simulation Device".to_owned(),
        0x0002 => "Automobile Simulation Device".to_owned(),
        0x0004 => "Spaceship Simulation Device".to_owned(),
        0x00B0 => "Aileron".to_owned(),
        0x00B8 => "Elevator".to_owned(),
        0x00BA => "Rudder".to_owned(),
        0x00BB => "Throttle".to_owned(),
        0x00C4 => "Accelerator".to_owned(),
        0x00C5 => "Brake".to_owned(),
        0x00C6 => "Clutch".to_owned(),
        0x00C7 => "Shifter".to_owned(),
        0x00C8 => "Steering".to_owned(),
        _ => format!("Simulation Usage 0x{usage:04X}"),
    }
}

fn keyboard_usage_name(usage: u16) -> String {
    match usage {
        0x0000 => "No Event".to_owned(),
        0x0001 => "ErrorRollOver".to_owned(),
        0x0002 => "POSTFail".to_owned(),
        0x0003 => "ErrorUndefined".to_owned(),
        0x0004..=0x001D => {
            let letter = (b'A' + (usage as u8 - 0x04)) as char;
            format!("Keyboard {letter}")
        },
        0x001E..=0x0026 => {
            let digit = (b'1' + (usage as u8 - 0x1E)) as char;
            format!("Keyboard {digit}")
        },
        0x0027 => "Keyboard 0".to_owned(),
        0x0028 => "Keyboard Return (ENTER)".to_owned(),
        0x0029 => "Keyboard ESCAPE".to_owned(),
        0x002A => "Keyboard DELETE (Backspace)".to_owned(),
        0x002B => "Keyboard Tab".to_owned(),
        0x002C => "Keyboard Spacebar".to_owned(),
        0x002D => "Keyboard - and _".to_owned(),
        0x002E => "Keyboard = and +".to_owned(),
        0x002F => "Keyboard [ and {".to_owned(),
        0x0030 => "Keyboard ] and }".to_owned(),
        0x0031 => "Keyboard \\ and |".to_owned(),
        0x0033 => "Keyboard ; and :".to_owned(),
        0x0034 => "Keyboard ' and \"".to_owned(),
        0x0035 => "Keyboard Grave Accent and Tilde".to_owned(),
        0x0036 => "Keyboard , and <".to_owned(),
        0x0037 => "Keyboard . and >".to_owned(),
        0x0038 => "Keyboard / and ?".to_owned(),
        0x0039 => "Keyboard Caps Lock".to_owned(),
        0x003A..=0x0045 => format!("Keyboard F{}", usage - 0x0039),
        0x0046 => "Keyboard PrintScreen".to_owned(),
        0x0047 => "Keyboard Scroll Lock".to_owned(),
        0x0048 => "Keyboard Pause".to_owned(),
        0x0049 => "Keyboard Insert".to_owned(),
        0x004A => "Keyboard Home".to_owned(),
        0x004B => "Keyboard PageUp".to_owned(),
        0x004C => "Keyboard Delete Forward".to_owned(),
        0x004D => "Keyboard End".to_owned(),
        0x004E => "Keyboard PageDown".to_owned(),
        0x004F => "Keyboard RightArrow".to_owned(),
        0x0050 => "Keyboard LeftArrow".to_owned(),
        0x0051 => "Keyboard DownArrow".to_owned(),
        0x0052 => "Keyboard UpArrow".to_owned(),
        0x0053 => "Keypad Num Lock".to_owned(),
        0x00E0 => "Keyboard LeftControl".to_owned(),
        0x00E1 => "Keyboard LeftShift".to_owned(),
        0x00E2 => "Keyboard LeftAlt".to_owned(),
        0x00E3 => "Keyboard Left GUI".to_owned(),
        0x00E4 => "Keyboard RightControl".to_owned(),
        0x00E5 => "Keyboard RightShift".to_owned(),
        0x00E6 => "Keyboard RightAlt".to_owned(),
        0x00E7 => "Keyboard Right GUI".to_owned(),
        _ => format!("Key 0x{usage:02X}"),
    }
}

fn led_usage_name(usage: u16) -> String {
    match usage {
        0x0001 => "Num Lock".to_owned(),
        0x0002 => "Caps Lock".to_owned(),
        0x0003 => "Scroll Lock".to_owned(),
        0x0004 => "Compose".to_owned(),
        0x0005 => "Kana".to_owned(),
        0x0006 => "Power".to_owned(),
        0x0007 => "Shift".to_owned(),
        0x0008 => "Do Not Disturb".to_owned(),
        0x0009 => "Mute".to_owned(),
        0x0018 => "Battery Operation".to_owned(),
        0x004B => "Generic Indicator".to_owned(),
        _ => format!("LED 0x{usage:04X}"),
    }
}

fn button_usage_name(usage: u16) -> String {
    if usage == 0 {
        "No Button Pressed".to_owned()
    } else {
        format!("Button {usage}")
    }
}

fn consumer_usage_name(usage: u16) -> String {
    match usage {
        0x0001 => "Consumer Control".to_owned(),
        0x0030 => "Power".to_owned(),
        0x0031 => "Reset".to_owned(),
        0x0032 => "Sleep".to_owned(),
        0x0040 => "Menu".to_owned(),
        0x006F => "Display Brightness Increment".to_owned(),
        0x0070 => "Display Brightness Decrement".to_owned(),
        0x00B0 => "Play".to_owned(),
        0x00B1 => "Pause".to_owned(),
        0x00B2 => "Record".to_owned(),
        0x00B3 => "Fast Forward".to_owned(),
        0x00B4 => "Rewind".to_owned(),
        0x00B5 => "Scan Next Track".to_owned(),
        0x00B6 => "Scan Previous Track".to_owned(),
        0x00B7 => "Stop".to_owned(),
        0x00B8 => "Eject".to_owned(),
        0x00CD => "Play/Pause".to_owned(),
        0x00E2 => "Mute".to_owned(),
        0x00E9 => "Volume Increment".to_owned(),
        0x00EA => "Volume Decrement".to_owned(),
        0x0183 => "AL Consumer Control Configuration".to_owned(),
        0x018A => "AL Email Reader".to_owned(),
        0x0192 => "AL Calculator".to_owned(),
        0x0194 => "AL Local Machine Browser".to_owned(),
        0x0221 => "AC Search".to_owned(),
        0x0223 => "AC Home".to_owned(),
        0x0224 => "AC Back".to_owned(),
        0x0225 => "AC Forward".to_owned(),
        0x0226 => "AC Stop".to_owned(),
        0x0227 => "AC Refresh".to_owned(),
        _ => format!("Consumer Usage 0x{usage:04X}"),
    }
}

fn digitizer_usage_name(usage: u16) -> String {
    match usage {
        0x0001 => "Digitizer".to_owned(),
        0x0002 => "Pen".to_owned(),
        0x0003 => "Light Pen".to_owned(),
        0x0004 => "Touch Screen".to_owned(),
        0x0005 => "Touch Pad".to_owned(),
        0x0020 => "Stylus".to_owned(),
        0x0022 => "Finger".to_owned(),
        0x0030 => "Tip Pressure".to_owned(),
        0x0031 => "Barrel Pressure".to_owned(),
        0x0032 => "In Range".to_owned(),
        0x0033 => "Touch".to_owned(),
        0x0042 => "Tip Switch".to_owned(),
        0x0043 => "Secondary Tip Switch".to_owned(),
        0x0044 => "Barrel Switch".to_owned(),
        0x0045 => "Eraser".to_owned(),
        0x0051 => "Contact Identifier".to_owned(),
        0x0054 => "Contact Count".to_owned(),
        0x0056 => "Scan Time".to_owned(),
        _ => format!("Digitizer Usage 0x{usage:04X}"),
    }
}
