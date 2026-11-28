//! Input injection on the host.
//!
//! The [`Injector`] keeps track of every key and button it pressed, so a
//! dropped connection never leaves a stuck modifier behind ([`Injector::release_all`]).

use std::collections::HashSet;

use prism_proto::{InputEvent, MouseButton};

use crate::capture::DisplayRect;
use crate::keymap;

pub struct Injector {
    imp: imp::Backend,
    rect: DisplayRect,
    swap_ctrl_meta: bool,
    held_keys: HashSet<String>,
    held_buttons: HashSet<MouseButtonKey>,
    wheel_rem: (f32, f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct MouseButtonKey(u8);

fn button_key(b: MouseButton) -> MouseButtonKey {
    MouseButtonKey(match b {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
        MouseButton::Back => 3,
        MouseButton::Forward => 4,
    })
}

fn key_button(k: MouseButtonKey) -> MouseButton {
    match k.0 {
        0 => MouseButton::Left,
        1 => MouseButton::Right,
        2 => MouseButton::Middle,
        3 => MouseButton::Back,
        _ => MouseButton::Forward,
    }
}

impl Injector {
    pub fn new(rect: DisplayRect) -> anyhow::Result<Self> {
        Ok(Self {
            imp: imp::Backend::new()?,
            rect,
            swap_ctrl_meta: false,
            held_keys: HashSet::new(),
            held_buttons: HashSet::new(),
            wheel_rem: (0.0, 0.0),
        })
    }

    pub fn set_target(&mut self, rect: DisplayRect) {
        self.rect = rect;
    }

    pub fn set_swap_ctrl_meta(&mut self, swap: bool) {
        if swap != self.swap_ctrl_meta {
            // Never change the mapping while a modifier is down.
            self.release_all();
            self.swap_ctrl_meta = swap;
        }
    }

    /// Injects one event. Returns `false` if the OS refused it (on Windows:
    /// an elevated or anti-cheat-protected window, the lock screen or UAC).
    pub fn handle(&mut self, ev: &InputEvent) -> bool {
        self.dispatch(ev);
        !self.imp.take_blocked()
    }

    fn dispatch(&mut self, ev: &InputEvent) {
        match ev {
            InputEvent::MouseMove { x, y } => {
                let nx = x.clamp(0.0, 1.0) as f64;
                let ny = y.clamp(0.0, 1.0) as f64;
                let px = self.rect.x as f64 + nx * (self.rect.width.max(1) - 1) as f64;
                let py = self.rect.y as f64 + ny * (self.rect.height.max(1) - 1) as f64;
                self.imp.mouse_move(px, py);
            }
            InputEvent::MouseButton { button, down } => {
                let k = button_key(*button);
                if *down {
                    self.held_buttons.insert(k);
                } else if !self.held_buttons.remove(&k) {
                    return; // ignore stray releases
                }
                self.imp.mouse_button(*button, *down);
            }
            InputEvent::Wheel { dx, dy } => {
                // Accumulate sub-notch deltas so trackpad scrolling stays smooth.
                self.wheel_rem.0 += dx;
                self.wheel_rem.1 += dy;
                let (sx, sy) = self.imp.scroll(self.wheel_rem.0, self.wheel_rem.1);
                self.wheel_rem = (self.wheel_rem.0 - sx, self.wheel_rem.1 - sy);
            }
            InputEvent::Key { code, down } => {
                let code = if self.swap_ctrl_meta { keymap::swap_ctrl_meta(code) } else { code.as_str() };
                let Some(mapping) = keymap::lookup(code) else {
                    tracing::debug!("unmapped key {code}");
                    return;
                };
                if *down {
                    self.held_keys.insert(code.to_string());
                } else if !self.held_keys.remove(code) {
                    return;
                }
                self.imp.key(code, &mapping, *down);
            }
            InputEvent::ReleaseAll => self.release_all(),
            InputEvent::TaskManager => {
                self.release_all();
                let chord: &[&str] =
                    if cfg!(target_os = "macos") { &["MetaLeft", "AltLeft", "Escape"] } else { &["ControlLeft", "ShiftLeft", "Escape"] };
                for code in chord {
                    if let Some(m) = keymap::lookup(code) {
                        self.imp.key(code, &m, true);
                    }
                }
                for code in chord.iter().rev() {
                    if let Some(m) = keymap::lookup(code) {
                        self.imp.key(code, &m, false);
                    }
                }
            }
        }
    }

    pub fn release_all(&mut self) {
        for code in std::mem::take(&mut self.held_keys) {
            if let Some(m) = keymap::lookup(&code) {
                self.imp.key(&code, &m, false);
            }
        }
        for b in std::mem::take(&mut self.held_buttons) {
            self.imp.mouse_button(key_button(b), false);
        }
    }
}

impl Drop for Injector {
    fn drop(&mut self) {
        self.release_all();
    }
}

#[cfg(windows)]
mod imp {
    use std::mem::size_of;

    use prism_proto::MouseButton;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WHEEL_DELTA,
    };

    use crate::keymap::KeyMapping;

    /// Browsers report roughly 100 px per wheel notch.
    const PX_PER_NOTCH: f32 = 100.0;

    pub struct Backend {
        blocked: bool,
    }

    impl Backend {
        pub fn new() -> anyhow::Result<Self> {
            Ok(Self { blocked: false })
        }

        pub fn take_blocked(&mut self) -> bool {
            std::mem::take(&mut self.blocked)
        }

        fn send(&mut self, inputs: &[INPUT]) {
            let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
            if sent as usize != inputs.len() {
                self.blocked = true;
                tracing::trace!("SendInput blocked (elevated/protected window, lock screen or UAC)");
            }
        }

        fn mouse(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 },
                },
            }
        }

        pub fn mouse_move(&mut self, x: f64, y: f64) {
            let (vx, vy, vw, vh) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN) as f64,
                    GetSystemMetrics(SM_YVIRTUALSCREEN) as f64,
                    GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2) as f64,
                    GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2) as f64,
                )
            };
            let nx = (((x - vx) * 65535.0) / (vw - 1.0)).round() as i32;
            let ny = (((y - vy) * 65535.0) / (vh - 1.0)).round() as i32;
            self.send(&[Self::mouse(nx, ny, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)]);
        }

        pub fn mouse_button(&mut self, button: MouseButton, down: bool) {
            let (flags, data) = match (button, down) {
                (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
                (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
                (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
                (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
                (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
                (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
                (MouseButton::Back, true) => (MOUSEEVENTF_XDOWN, 1),
                (MouseButton::Back, false) => (MOUSEEVENTF_XUP, 1),
                (MouseButton::Forward, true) => (MOUSEEVENTF_XDOWN, 2),
                (MouseButton::Forward, false) => (MOUSEEVENTF_XUP, 2),
            };
            self.send(&[Self::mouse(0, 0, data, flags)]);
        }

        /// Returns the part of the delta (in px) that was consumed.
        pub fn scroll(&mut self, dx: f32, dy: f32) -> (f32, f32) {
            let units = |px: f32| (px / PX_PER_NOTCH * WHEEL_DELTA as f32) as i32;
            let (ux, uy) = (units(dx), units(dy));
            let mut inputs = Vec::with_capacity(2);
            if uy != 0 {
                // Positive DOM deltaY scrolls down; Windows wants negative for down.
                inputs.push(Self::mouse(0, 0, -uy, MOUSEEVENTF_WHEEL));
            }
            if ux != 0 {
                inputs.push(Self::mouse(0, 0, ux, MOUSEEVENTF_HWHEEL));
            }
            if !inputs.is_empty() {
                self.send(&inputs);
            }
            let back = |u: i32| u as f32 * PX_PER_NOTCH / WHEEL_DELTA as f32;
            (back(ux), back(uy))
        }

        pub fn key(&mut self, _code: &str, m: &KeyMapping, down: bool) {
            if m.win_scan == 0 {
                return;
            }
            let mut flags = KEYEVENTF_SCANCODE;
            if m.win_extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            if !down {
                flags |= KEYEVENTF_KEYUP;
            }
            let input = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: m.win_scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
                },
            };
            self.send(&[input]);
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::time::{Duration, Instant};

    use core_graphics::event::{
        CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, EventField, ScrollEventUnit,
    };
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use core_graphics::geometry::CGPoint;
    use prism_proto::MouseButton;

    use crate::keymap::{self, KeyMapping};

    const DOUBLE_CLICK: Duration = Duration::from_millis(450);

    pub struct Backend {
        pos: CGPoint,
        flags: CGEventFlags,
        buttons: [bool; 5],
        last_click: Option<(MouseButton, Instant, CGPoint)>,
        click_count: i64,
    }

    fn source() -> Option<CGEventSource> {
        CGEventSource::new(CGEventSourceStateID::HIDSystemState).ok()
    }

    fn idx(b: MouseButton) -> usize {
        match b {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
            MouseButton::Back => 3,
            MouseButton::Forward => 4,
        }
    }

    impl Backend {
        pub fn new() -> anyhow::Result<Self> {
            Ok(Self { pos: CGPoint::new(0.0, 0.0), flags: CGEventFlags::CGEventFlagNull, buttons: [false; 5], last_click: None, click_count: 1 })
        }

        /// macOS drops events silently without Accessibility access; the
        /// host checks that permission separately.
        pub fn take_blocked(&mut self) -> bool {
            false
        }

        fn post(&self, ev: CGEvent) {
            ev.set_flags(self.flags);
            ev.post(CGEventTapLocation::HID);
        }

        pub fn mouse_move(&mut self, x: f64, y: f64) {
            self.pos = CGPoint::new(x, y);
            let (ty, btn) = if self.buttons[0] {
                (CGEventType::LeftMouseDragged, CGMouseButton::Left)
            } else if self.buttons[1] {
                (CGEventType::RightMouseDragged, CGMouseButton::Right)
            } else if self.buttons[2..].iter().any(|b| *b) {
                (CGEventType::OtherMouseDragged, CGMouseButton::Center)
            } else {
                (CGEventType::MouseMoved, CGMouseButton::Left)
            };
            if let Some(src) = source() {
                if let Ok(ev) = CGEvent::new_mouse_event(src, ty, self.pos, btn) {
                    self.post(ev);
                }
            }
        }

        pub fn mouse_button(&mut self, button: MouseButton, down: bool) {
            self.buttons[idx(button)] = down;
            if down {
                let now = Instant::now();
                let near = |a: CGPoint, b: CGPoint| (a.x - b.x).abs() < 4.0 && (a.y - b.y).abs() < 4.0;
                self.click_count = match self.last_click {
                    Some((b, t, p)) if b == button && now.duration_since(t) < DOUBLE_CLICK && near(p, self.pos) => self.click_count + 1,
                    _ => 1,
                };
                self.last_click = Some((button, now, self.pos));
            }
            let (ty, btn, number) = match (button, down) {
                (MouseButton::Left, true) => (CGEventType::LeftMouseDown, CGMouseButton::Left, 0),
                (MouseButton::Left, false) => (CGEventType::LeftMouseUp, CGMouseButton::Left, 0),
                (MouseButton::Right, true) => (CGEventType::RightMouseDown, CGMouseButton::Right, 1),
                (MouseButton::Right, false) => (CGEventType::RightMouseUp, CGMouseButton::Right, 1),
                (b, true) => (CGEventType::OtherMouseDown, CGMouseButton::Center, idx(b) as i64),
                (b, false) => (CGEventType::OtherMouseUp, CGMouseButton::Center, idx(b) as i64),
            };
            if let Some(src) = source() {
                if let Ok(ev) = CGEvent::new_mouse_event(src, ty, self.pos, btn) {
                    ev.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, self.click_count);
                    ev.set_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER, number);
                    self.post(ev);
                }
            }
        }

        pub fn scroll(&mut self, dx: f32, dy: f32) -> (f32, f32) {
            let (px, py) = (dx.trunc() as i32, dy.trunc() as i32);
            if px == 0 && py == 0 {
                return (0.0, 0.0);
            }
            if let Some(src) = source() {
                // macOS: positive wheel1 scrolls content up, so invert DOM deltas.
                if let Ok(ev) = CGEvent::new_scroll_event(src, ScrollEventUnit::PIXEL, 2, -py, -px, 0) {
                    self.post(ev);
                }
            }
            (px as f32, py as f32)
        }

        pub fn key(&mut self, code: &str, m: &KeyMapping, down: bool) {
            if !keymap::has_mac(m) {
                return;
            }
            let flag = match code {
                "ShiftLeft" | "ShiftRight" => Some(CGEventFlags::CGEventFlagShift),
                "ControlLeft" | "ControlRight" => Some(CGEventFlags::CGEventFlagControl),
                "AltLeft" | "AltRight" => Some(CGEventFlags::CGEventFlagAlternate),
                "MetaLeft" | "MetaRight" => Some(CGEventFlags::CGEventFlagCommand),
                _ => None,
            };
            if let Some(f) = flag {
                if down {
                    self.flags.insert(f);
                } else {
                    self.flags.remove(f);
                }
            }
            if let Some(src) = source() {
                if let Ok(ev) = CGEvent::new_keyboard_event(src, m.mac, down) {
                    self.post(ev);
                }
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    use prism_proto::MouseButton;

    use crate::keymap::KeyMapping;

    pub struct Backend;

    impl Backend {
        pub fn new() -> anyhow::Result<Self> {
            anyhow::bail!("input injection is not supported on this platform yet")
        }
        pub fn take_blocked(&mut self) -> bool {
            false
        }
        pub fn mouse_move(&mut self, _x: f64, _y: f64) {}
        pub fn mouse_button(&mut self, _b: MouseButton, _down: bool) {}
        pub fn scroll(&mut self, _dx: f32, _dy: f32) -> (f32, f32) {
            (0.0, 0.0)
        }
        pub fn key(&mut self, _code: &str, _m: &KeyMapping, _down: bool) {}
    }
}
