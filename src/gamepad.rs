//! Gamepad & Joystick state normalization, deadzone filtering, and dual-motor rumble command types.

#![forbid(unsafe_code)]

#[cfg(feature = "nsh")]
use nsh_core::element::{JsObject, PropEnum};
use serde::{Deserialize, Serialize};

use crate::descriptor::{HidReportDescriptor, ReportKind, decode_report};
use crate::error::{HidError, Result};

const USAGE_PAGE_GENERIC_DESKTOP: u16 = 0x0001;
const USAGE_PAGE_SIMULATION: u16 = 0x0002;
const USAGE_PAGE_BUTTON: u16 = 0x0009;

const USAGE_GD_X: u16 = 0x0030;
const USAGE_GD_Y: u16 = 0x0031;
const USAGE_GD_Z: u16 = 0x0032;
const USAGE_GD_RX: u16 = 0x0033;
const USAGE_GD_RY: u16 = 0x0034;
const USAGE_GD_RZ: u16 = 0x0035;
const USAGE_GD_SLIDER: u16 = 0x0036;
const USAGE_GD_DIAL: u16 = 0x0037;
const USAGE_GD_HAT_SWITCH: u16 = 0x0039;

const USAGE_SIM_ACCELERATOR: u16 = 0x00C4;
const USAGE_SIM_BRAKE: u16 = 0x00C5;

/// Stick deadzone algorithm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(PropEnum))]
pub enum DeadzoneMode {
    /// Circular magnitude deadzone preserving stick direction.
    #[default]
    Radial,
    /// Independent per-axis deadzone for X and Y.
    Axial,
}

/// Configurable analog stick deadzone parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct DeadzoneConfig {
    /// Deadzone mode (`"radial"` or `"axial"`).
    pub mode: DeadzoneMode,
    /// Inner deadzone radius/threshold (`0.0..0.95`, default `0.10`).
    pub inner_deadzone: f64,
    /// Outer saturation margin (`0.0..0.50`, default `0.0`).
    pub outer_deadzone: f64,
}

impl Default for DeadzoneConfig {
    fn default() -> Self {
        Self {
            mode: DeadzoneMode::Radial,
            inner_deadzone: 0.10,
            outer_deadzone: 0.0,
        }
    }
}

/// Normalized 8-way D-pad / Hat Switch direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(PropEnum))]
pub enum HatDirection {
    /// Centered / released (null state).
    #[default]
    Center,
    /// Up (0°).
    North,
    /// Up-Right (45°).
    NorthEast,
    /// Right (90°).
    East,
    /// Down-Right (135°).
    SouthEast,
    /// Down (180°).
    South,
    /// Down-Left (225°).
    SouthWest,
    /// Left (270°).
    West,
    /// Up-Left (315°).
    NorthWest,
}

/// Normalized HID Gamepad / Joystick input state.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct GamepadState {
    /// Left analog stick X axis (`-1.0..=1.0`, left negative, right positive).
    pub left_x: f64,
    /// Left analog stick Y axis (`-1.0..=1.0`).
    pub left_y: f64,
    /// Right analog stick X axis (`-1.0..=1.0`).
    pub right_x: f64,
    /// Right analog stick Y axis (`-1.0..=1.0`).
    pub right_y: f64,
    /// Left analog trigger (`0.0..=1.0`).
    pub left_trigger: f64,
    /// Right analog trigger (`0.0..=1.0`).
    pub right_trigger: f64,
    /// Normalized 8-way Hat Switch direction.
    pub hat_direction: HatDirection,
    /// Low 32-bit bitmask of pressed buttons (bit `n` corresponds to HID `Button (n + 1)`, `1..=32`).
    pub buttons_mask_low: u32,
    /// High 32-bit bitmask of pressed buttons (bit `n` corresponds to HID `Button (n + 33)`, `33..=64`).
    pub buttons_mask_high: u32,
    /// Sorted list of 1-based pressed button numbers (`1..=65535`).
    pub pressed_buttons: Vec<u16>,
    /// Source HID Report ID (`0` if descriptor does not declare Report IDs).
    pub report_id: u16,
}

impl GamepadState {
    /// Returns the combined 64-bit pressed button bitmask (`Button 1..=64`).
    pub const fn buttons_mask(&self) -> u64 {
        ((self.buttons_mask_high as u64) << 32) | (self.buttons_mask_low as u64)
    }
}

/// Dual-motor force-feedback rumble command.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "nsh", derive(JsObject))]
pub struct RumbleCommand {
    /// Low-frequency strong motor magnitude (`0.0..=1.0`).
    pub strong_magnitude: f64,
    /// High-frequency weak motor magnitude (`0.0..=1.0`).
    pub weak_magnitude: f64,
    /// Effect duration in milliseconds (`0..=60000`).
    pub duration_ms: u32,
}

impl RumbleCommand {
    /// Validates rumble command ranges.
    pub fn validate(&self) -> Result<()> {
        if !self.strong_magnitude.is_finite() || !(0.0..=1.0).contains(&self.strong_magnitude) {
            return Err(HidError::InvalidArgument(format!(
                "strong_magnitude must be within 0.0..=1.0 (got {})",
                self.strong_magnitude
            )));
        }
        if !self.weak_magnitude.is_finite() || !(0.0..=1.0).contains(&self.weak_magnitude) {
            return Err(HidError::InvalidArgument(format!(
                "weak_magnitude must be within 0.0..=1.0 (got {})",
                self.weak_magnitude
            )));
        }
        if self.duration_ms > 60_000 {
            return Err(HidError::InvalidArgument(format!(
                "duration_ms {} exceeds maximum 60000 ms",
                self.duration_ms
            )));
        }
        Ok(())
    }
}

/// Applies radial or axial deadzone rescaling to a 2D analog stick vector `(x, y)` in `-1.0..=1.0`.
pub fn apply_stick_deadzone(x: f64, y: f64, config: DeadzoneConfig) -> Result<(f64, f64)> {
    validate_deadzone(&config)?;
    if !x.is_finite() || !y.is_finite() {
        return Err(HidError::InvalidArgument(format!(
            "stick coordinates must be finite numbers (got x={x}, y={y})"
        )));
    }
    let x = x.clamp(-1.0, 1.0);
    let y = y.clamp(-1.0, 1.0);
    let inner = config.inner_deadzone;
    let max_active = 1.0 - config.outer_deadzone;

    match config.mode {
        DeadzoneMode::Radial => {
            let mag = x.hypot(y);
            if mag <= inner || mag == 0.0 {
                return Ok((0.0, 0.0));
            }
            let scaled = ((mag - inner) / (max_active - inner)).clamp(0.0, 1.0);
            let factor = scaled / mag;
            Ok(((x * factor).clamp(-1.0, 1.0), (y * factor).clamp(-1.0, 1.0)))
        },
        DeadzoneMode::Axial => Ok((rescale_axis(x, inner, max_active), rescale_axis(y, inner, max_active))),
    }
}

/// Decodes a standard HID Gamepad/Joystick Input report into a normalized [`GamepadState`].
pub fn decode_gamepad_state(
    descriptor: &HidReportDescriptor,
    report_bytes: &[u8],
    deadzone: Option<DeadzoneConfig>,
) -> Result<GamepadState> {
    let dz = deadzone.unwrap_or_default();
    validate_deadzone(&dz)?;

    let decoded = decode_report(descriptor, ReportKind::Input, report_bytes)?;

    let mut raw_x = 0.0f64;
    let mut raw_y = 0.0f64;
    let mut raw_rx: Option<f64> = None;
    let mut raw_ry: Option<f64> = None;
    let mut raw_z: Option<(f64, f64)> = None; // (bipolar, unipolar)
    let mut raw_rz: Option<(f64, f64)> = None;
    let mut raw_brake: Option<f64> = None;
    let mut raw_accel: Option<f64> = None;
    let mut raw_slider: Option<f64> = None;
    let mut raw_dial: Option<f64> = None;
    let mut hat_direction = HatDirection::Center;
    let mut buttons_mask = 0u64;
    let mut pressed_buttons = Vec::new();

    for item in &decoded.fields {
        let bipolar = if item.is_signed {
            item.normalized.clamp(-1.0, 1.0)
        } else {
            (item.normalized * 2.0 - 1.0).clamp(-1.0, 1.0)
        };
        let unipolar = if item.is_signed {
            ((item.normalized + 1.0) * 0.5).clamp(0.0, 1.0)
        } else {
            item.normalized.clamp(0.0, 1.0)
        };

        match (item.usage_page, item.usage) {
            (USAGE_PAGE_GENERIC_DESKTOP, USAGE_GD_X) => raw_x = bipolar,
            (USAGE_PAGE_GENERIC_DESKTOP, USAGE_GD_Y) => raw_y = bipolar,
            (USAGE_PAGE_GENERIC_DESKTOP, USAGE_GD_RX) => raw_rx = Some(bipolar),
            (USAGE_PAGE_GENERIC_DESKTOP, USAGE_GD_RY) => raw_ry = Some(bipolar),
            (USAGE_PAGE_GENERIC_DESKTOP, USAGE_GD_Z) => raw_z = Some((bipolar, unipolar)),
            (USAGE_PAGE_GENERIC_DESKTOP, USAGE_GD_RZ) => raw_rz = Some((bipolar, unipolar)),
            (USAGE_PAGE_GENERIC_DESKTOP, USAGE_GD_SLIDER) => raw_slider = Some(unipolar),
            (USAGE_PAGE_GENERIC_DESKTOP, USAGE_GD_DIAL) => raw_dial = Some(unipolar),
            (USAGE_PAGE_SIMULATION, USAGE_SIM_BRAKE) => raw_brake = Some(unipolar),
            (USAGE_PAGE_SIMULATION, USAGE_SIM_ACCELERATOR) => raw_accel = Some(unipolar),
            (USAGE_PAGE_GENERIC_DESKTOP, USAGE_GD_HAT_SWITCH) => {
                if let Some(field_def) = descriptor.fields.get(item.field_index as usize) {
                    hat_direction = decode_hat_switch(
                        item.signed_value,
                        field_def.logical_minimum,
                        field_def.logical_maximum,
                    );
                }
            },
            (USAGE_PAGE_BUTTON, btn) if btn >= 1 && (item.is_array || item.raw_unsigned != 0) => {
                if btn <= 64 {
                    buttons_mask |= 1u64 << (btn - 1);
                }
                pressed_buttons.push(btn);
            },
            _ => {},
        }
    }

    // Standard HID dual-stick & trigger mapping:
    // - If Rx/Ry exist, they form the right stick and Z/Rz (or Brake/Accelerator) form triggers.
    // - Otherwise, Z/Rz serve as the right stick (DirectInput/DualShock convention) and
    //   Brake/Accelerator or Slider/Dial serve as triggers.
    let (raw_right_x, raw_right_y, raw_lt, raw_rt) = if raw_rx.is_some() || raw_ry.is_some() {
        let lt = raw_brake
            .or_else(|| raw_z.map(|(_, uni)| uni))
            .or(raw_slider)
            .unwrap_or(0.0);
        let rt = raw_accel
            .or_else(|| raw_rz.map(|(_, uni)| uni))
            .or(raw_dial)
            .unwrap_or(0.0);
        (raw_rx.unwrap_or(0.0), raw_ry.unwrap_or(0.0), lt, rt)
    } else {
        let lt = raw_brake.or(raw_slider).unwrap_or(0.0);
        let rt = raw_accel.or(raw_dial).unwrap_or(0.0);
        (raw_z.map_or(0.0, |(bi, _)| bi), raw_rz.map_or(0.0, |(bi, _)| bi), lt, rt)
    };

    let (left_x, left_y) = apply_stick_deadzone(raw_x, raw_y, dz)?;
    let (right_x, right_y) = apply_stick_deadzone(raw_right_x, raw_right_y, dz)?;

    pressed_buttons.sort_unstable();
    pressed_buttons.dedup();

    Ok(GamepadState {
        left_x,
        left_y,
        right_x,
        right_y,
        left_trigger: raw_lt.clamp(0.0, 1.0),
        right_trigger: raw_rt.clamp(0.0, 1.0),
        hat_direction,
        buttons_mask_low: buttons_mask as u32,
        buttons_mask_high: (buttons_mask >> 32) as u32,
        pressed_buttons,
        report_id: decoded.report_id,
    })
}

fn validate_deadzone(config: &DeadzoneConfig) -> Result<()> {
    if !config.inner_deadzone.is_finite() || config.inner_deadzone < 0.0 || config.inner_deadzone >= 0.95 {
        return Err(HidError::InvalidArgument(format!(
            "inner_deadzone must be in [0.0, 0.95) (got {})",
            config.inner_deadzone
        )));
    }
    if !config.outer_deadzone.is_finite() || config.outer_deadzone < 0.0 || config.outer_deadzone > 0.50 {
        return Err(HidError::InvalidArgument(format!(
            "outer_deadzone must be in [0.0, 0.50] (got {})",
            config.outer_deadzone
        )));
    }
    if config.inner_deadzone + config.outer_deadzone >= 1.0 {
        return Err(HidError::InvalidArgument(
            "inner_deadzone + outer_deadzone must be strictly less than 1.0".to_owned(),
        ));
    }
    Ok(())
}

fn rescale_axis(value: f64, inner: f64, max_active: f64) -> f64 {
    let mag = value.abs();
    if mag <= inner {
        return 0.0;
    }
    let scaled = ((mag - inner) / (max_active - inner)).clamp(0.0, 1.0);
    scaled.copysign(value)
}

fn decode_hat_switch(value: i64, logical_min: i64, logical_max: i64) -> HatDirection {
    if value < logical_min || value > logical_max {
        return HatDirection::Center;
    }
    let span = i128::from(logical_max) - i128::from(logical_min);
    let offset = i128::from(value) - i128::from(logical_min);
    if span == 7 {
        match offset {
            0 => HatDirection::North,
            1 => HatDirection::NorthEast,
            2 => HatDirection::East,
            3 => HatDirection::SouthEast,
            4 => HatDirection::South,
            5 => HatDirection::SouthWest,
            6 => HatDirection::West,
            7 => HatDirection::NorthWest,
            _ => HatDirection::Center,
        }
    } else if span == 3 {
        match offset {
            0 => HatDirection::North,
            1 => HatDirection::East,
            2 => HatDirection::South,
            3 => HatDirection::West,
            _ => HatDirection::Center,
        }
    } else {
        HatDirection::Center
    }
}
