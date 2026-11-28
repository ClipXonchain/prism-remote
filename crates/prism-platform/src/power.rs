//! Power management: keep the host reachable and its screen on.
//!
//! * [`set_awake`] stops idle sleep while Prism accepts connections, and also
//!   keeps the display on during a session (so capture never goes black).
//!   Windows: `SetThreadExecutionState` on a dedicated thread (the state is
//!   per-thread). macOS: a `caffeinate` child tied to our PID.
//! * [`wake_display`] turns a sleeping screen back on when a session starts.
//!
//! A machine that is already fully asleep has its network off; it can only be
//! woken from outside with Wake-on-LAN (see `prism-core`'s `wol` module).

use std::sync::mpsc;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwakeMode {
    /// Normal OS power behaviour.
    Off,
    /// Don't idle-sleep the system (the display may still turn off).
    System,
    /// Keep both the system and the display awake.
    SystemAndDisplay,
}

fn worker() -> &'static mpsc::Sender<AwakeMode> {
    static TX: OnceLock<mpsc::Sender<AwakeMode>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<AwakeMode>();
        std::thread::Builder::new()
            .name("prism-power".into())
            .spawn(move || imp::run(rx))
            .expect("spawn power thread");
        tx
    })
}

/// Sets the keep-awake mode for the whole process.
pub fn set_awake(mode: AwakeMode) {
    let _ = worker().send(mode);
}

/// Wakes the display if it's off (screen saver or display sleep).
pub fn wake_display() {
    imp::wake_display();
}

#[cfg(windows)]
mod imp {
    use super::AwakeMode;
    use std::sync::mpsc::Receiver;
    use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};
    use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT};

    pub fn run(rx: Receiver<AwakeMode>) {
        while let Ok(mode) = rx.recv() {
            let flags = match mode {
                AwakeMode::Off => ES_CONTINUOUS,
                AwakeMode::System => ES_CONTINUOUS | ES_SYSTEM_REQUIRED,
                AwakeMode::SystemAndDisplay => ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED,
            };
            unsafe {
                SetThreadExecutionState(flags);
            }
            tracing::debug!("power mode: {mode:?}");
        }
    }

    pub fn wake_display() {
        unsafe {
            // A zero-distance mouse move counts as user input and turns the display on.
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE, time: 0, dwExtraInfo: 0 } },
            };
            SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
            SetThreadExecutionState(ES_DISPLAY_REQUIRED);
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::AwakeMode;
    use std::process::{Child, Command};
    use std::sync::mpsc::Receiver;

    pub fn run(rx: Receiver<AwakeMode>) {
        let pid = std::process::id().to_string();
        let mut child: Option<Child> = None;
        while let Ok(mode) = rx.recv() {
            if let Some(mut c) = child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            // -w exits caffeinate automatically if Prism quits or crashes.
            let flags = match mode {
                AwakeMode::Off => None,
                AwakeMode::System => Some("-i"),
                AwakeMode::SystemAndDisplay => Some("-di"),
            };
            if let Some(f) = flags {
                child = Command::new("/usr/bin/caffeinate").args([f, "-w", &pid]).spawn().ok();
            }
        }
    }

    pub fn wake_display() {
        // Declare user activity: turns the display on for a few seconds,
        // after which the session's display assertion keeps it on.
        let _ = Command::new("/usr/bin/caffeinate").args(["-u", "-t", "5"]).spawn();
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    use super::AwakeMode;
    use std::sync::mpsc::Receiver;

    pub fn run(rx: Receiver<AwakeMode>) {
        while rx.recv().is_ok() {}
    }

    pub fn wake_display() {}
}
