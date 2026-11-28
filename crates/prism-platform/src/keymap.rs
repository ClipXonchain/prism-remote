//! Physical key translation.
//!
//! The viewer sends W3C `KeyboardEvent.code` values, which name the physical
//! key regardless of layout. The host turns them into a Windows scan code or a
//! macOS virtual key code, so the host's own keyboard layout decides which
//! character is produced — exactly like a locally attached keyboard.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyMapping {
    /// Windows set-1 scan code (0 = no equivalent).
    pub win_scan: u16,
    /// Windows "extended key" flag (E0 prefix).
    pub win_extended: bool,
    /// macOS `kVK_*` virtual key code (`u16::MAX` = no equivalent).
    pub mac: u16,
}

const NO_MAC: u16 = u16::MAX;

macro_rules! keys {
    ($( $code:literal => ($scan:expr, $ext:expr, $mac:expr) ),* $(,)?) => {
        pub fn lookup(code: &str) -> Option<KeyMapping> {
            match code {
                $( $code => Some(KeyMapping { win_scan: $scan, win_extended: $ext, mac: $mac }), )*
                _ => None,
            }
        }
    };
}

keys! {
    "Escape" => (0x01, false, 0x35),
    "Digit1" => (0x02, false, 0x12), "Digit2" => (0x03, false, 0x13), "Digit3" => (0x04, false, 0x14),
    "Digit4" => (0x05, false, 0x15), "Digit5" => (0x06, false, 0x17), "Digit6" => (0x07, false, 0x16),
    "Digit7" => (0x08, false, 0x1A), "Digit8" => (0x09, false, 0x1C), "Digit9" => (0x0A, false, 0x19),
    "Digit0" => (0x0B, false, 0x1D),
    "Minus" => (0x0C, false, 0x1B), "Equal" => (0x0D, false, 0x18), "Backspace" => (0x0E, false, 0x33),
    "Tab" => (0x0F, false, 0x30),
    "KeyQ" => (0x10, false, 0x0C), "KeyW" => (0x11, false, 0x0D), "KeyE" => (0x12, false, 0x0E),
    "KeyR" => (0x13, false, 0x0F), "KeyT" => (0x14, false, 0x11), "KeyY" => (0x15, false, 0x10),
    "KeyU" => (0x16, false, 0x20), "KeyI" => (0x17, false, 0x22), "KeyO" => (0x18, false, 0x1F),
    "KeyP" => (0x19, false, 0x23),
    "BracketLeft" => (0x1A, false, 0x21), "BracketRight" => (0x1B, false, 0x1E), "Enter" => (0x1C, false, 0x24),
    "ControlLeft" => (0x1D, false, 0x3B),
    "KeyA" => (0x1E, false, 0x00), "KeyS" => (0x1F, false, 0x01), "KeyD" => (0x20, false, 0x02),
    "KeyF" => (0x21, false, 0x03), "KeyG" => (0x22, false, 0x05), "KeyH" => (0x23, false, 0x04),
    "KeyJ" => (0x24, false, 0x26), "KeyK" => (0x25, false, 0x28), "KeyL" => (0x26, false, 0x25),
    "Semicolon" => (0x27, false, 0x29), "Quote" => (0x28, false, 0x27), "Backquote" => (0x29, false, 0x32),
    "ShiftLeft" => (0x2A, false, 0x38), "Backslash" => (0x2B, false, 0x2A),
    "KeyZ" => (0x2C, false, 0x06), "KeyX" => (0x2D, false, 0x07), "KeyC" => (0x2E, false, 0x08),
    "KeyV" => (0x2F, false, 0x09), "KeyB" => (0x30, false, 0x0B), "KeyN" => (0x31, false, 0x2D),
    "KeyM" => (0x32, false, 0x2E),
    "Comma" => (0x33, false, 0x2B), "Period" => (0x34, false, 0x2F), "Slash" => (0x35, false, 0x2C),
    "ShiftRight" => (0x36, false, 0x3C), "NumpadMultiply" => (0x37, false, 0x43),
    "AltLeft" => (0x38, false, 0x3A), "Space" => (0x39, false, 0x31), "CapsLock" => (0x3A, false, 0x39),
    "F1" => (0x3B, false, 0x7A), "F2" => (0x3C, false, 0x78), "F3" => (0x3D, false, 0x63),
    "F4" => (0x3E, false, 0x76), "F5" => (0x3F, false, 0x60), "F6" => (0x40, false, 0x61),
    "F7" => (0x41, false, 0x62), "F8" => (0x42, false, 0x64), "F9" => (0x43, false, 0x65),
    "F10" => (0x44, false, 0x6D), "F11" => (0x57, false, 0x67), "F12" => (0x58, false, 0x6F),
    "F13" => (0x64, false, 0x69), "F14" => (0x65, false, 0x6B), "F15" => (0x66, false, 0x71),
    "F16" => (0x67, false, 0x6A), "F17" => (0x68, false, 0x40), "F18" => (0x69, false, 0x4F),
    "F19" => (0x6A, false, 0x50), "F20" => (0x6B, false, 0x5A),
    "NumLock" => (0x45, true, 0x47), "ScrollLock" => (0x46, false, NO_MAC),
    "Numpad7" => (0x47, false, 0x59), "Numpad8" => (0x48, false, 0x5B), "Numpad9" => (0x49, false, 0x5C),
    "NumpadSubtract" => (0x4A, false, 0x4E),
    "Numpad4" => (0x4B, false, 0x56), "Numpad5" => (0x4C, false, 0x57), "Numpad6" => (0x4D, false, 0x58),
    "NumpadAdd" => (0x4E, false, 0x45),
    "Numpad1" => (0x4F, false, 0x53), "Numpad2" => (0x50, false, 0x54), "Numpad3" => (0x51, false, 0x55),
    "Numpad0" => (0x52, false, 0x52), "NumpadDecimal" => (0x53, false, 0x41),
    "NumpadEqual" => (0x59, false, 0x51), "NumpadComma" => (0x7E, false, 0x5F),
    "IntlBackslash" => (0x56, false, 0x0A), "IntlRo" => (0x73, false, 0x5E), "IntlYen" => (0x7D, false, 0x5D),
    "KanaMode" => (0x70, false, 0x68), "Lang1" => (0x72, false, 0x68), "Lang2" => (0x71, false, 0x66),
    "Convert" => (0x79, false, NO_MAC), "NonConvert" => (0x7B, false, NO_MAC),
    // Extended (E0-prefixed) keys.
    "NumpadEnter" => (0x1C, true, 0x4C), "ControlRight" => (0x1D, true, 0x3E),
    "NumpadDivide" => (0x35, true, 0x4B), "PrintScreen" => (0x37, true, NO_MAC),
    "AltRight" => (0x38, true, 0x3D), "Home" => (0x47, true, 0x73), "ArrowUp" => (0x48, true, 0x7E),
    "PageUp" => (0x49, true, 0x74), "ArrowLeft" => (0x4B, true, 0x7B), "ArrowRight" => (0x4D, true, 0x7C),
    "End" => (0x4F, true, 0x77), "ArrowDown" => (0x50, true, 0x7D), "PageDown" => (0x51, true, 0x79),
    "Insert" => (0x52, true, 0x72), "Delete" => (0x53, true, 0x75),
    "MetaLeft" => (0x5B, true, 0x37), "MetaRight" => (0x5C, true, 0x36), "ContextMenu" => (0x5D, true, 0x6E),
    "AudioVolumeMute" => (0x20, true, 0x4A), "AudioVolumeDown" => (0x2E, true, 0x49),
    "AudioVolumeUp" => (0x30, true, 0x48),
    "MediaPlayPause" => (0x22, true, NO_MAC), "MediaStop" => (0x24, true, NO_MAC),
    "MediaTrackNext" => (0x19, true, NO_MAC), "MediaTrackPrevious" => (0x10, true, NO_MAC),
}

/// Applies the cross-platform Ctrl ⇄ Cmd/Win swap to a key code.
pub fn swap_ctrl_meta(code: &str) -> &str {
    match code {
        "ControlLeft" => "MetaLeft",
        "MetaLeft" => "ControlLeft",
        "ControlRight" => "MetaRight",
        "MetaRight" => "ControlRight",
        other => other,
    }
}

pub fn has_mac(m: &KeyMapping) -> bool {
    m.mac != NO_MAC
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_extended() {
        assert_eq!(lookup("KeyA").unwrap().win_scan, 0x1E);
        assert_eq!(lookup("KeyA").unwrap().mac, 0x00);
        assert!(lookup("ArrowUp").unwrap().win_extended);
        assert!(lookup("Bogus").is_none());
        assert_eq!(swap_ctrl_meta("ControlLeft"), "MetaLeft");
    }
}
