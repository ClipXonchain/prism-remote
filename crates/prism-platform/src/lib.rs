//! OS integration for Prism: screen capture, input injection, clipboard and
//! permission checks. Everything platform-specific lives in this crate.

pub mod capture;
pub mod input;
pub mod keymap;
pub mod power;

pub use capture::{displays, Capture, DisplayRect, Frame, NextFrame};
pub use input::Injector;

/// One-time process setup. Call before capturing or injecting input.
pub fn init() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        // Physical-pixel coordinates for capture and SendInput. Fails harmlessly
        // if the manifest (or the UI toolkit) already set it.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Human-friendly name of this computer.
pub fn device_name() -> String {
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("scutil").args(["--get", "ComputerName"]).output() {
            let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !name.is_empty() {
                return name;
            }
        }
    }
    for var in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(v) = std::env::var(var) {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
    }
    "This computer".to_string()
}

/// Text clipboard access.
///
/// Every operation goes through one process-wide lock: the OS clipboard is a
/// single shared resource, and two threads using it at once (e.g. hosting one
/// session while viewing another) corrupts memory inside the Windows APIs.
pub struct Clipboard(Option<arboard::Clipboard>);

fn clipboard_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

impl Clipboard {
    pub fn new() -> Self {
        let _guard = clipboard_lock();
        Self(arboard::Clipboard::new().ok())
    }

    pub fn get_text(&mut self) -> Option<String> {
        let _guard = clipboard_lock();
        self.0.as_mut()?.get_text().ok()
    }

    pub fn set_text(&mut self, text: &str) {
        let _guard = clipboard_lock();
        if let Some(cb) = self.0.as_mut() {
            let _ = cb.set_text(text.to_owned());
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _guard = clipboard_lock();
        self.0.take();
    }
}

impl Default for Clipboard {
    fn default() -> Self {
        Self::new()
    }
}

/// OS permissions needed to be controlled remotely.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Permissions {
    pub screen_recording: bool,
    pub accessibility: bool,
}

pub fn permissions() -> Permissions {
    #[cfg(target_os = "macos")]
    {
        Permissions { screen_recording: unsafe { mac::CGPreflightScreenCaptureAccess() }, accessibility: unsafe { mac::AXIsProcessTrusted() } }
    }
    #[cfg(not(target_os = "macos"))]
    {
        Permissions { screen_recording: true, accessibility: true }
    }
}

/// Asks macOS to show its "allow Prism to control this computer" prompt if
/// Accessibility access is missing. Without it macOS silently drops every
/// injected click and keystroke. Returns whether access is granted.
/// Always `true` on other platforms.
pub fn prompt_accessibility() -> bool {
    #[cfg(target_os = "macos")]
    {
        mac::ax_trusted_with_prompt()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// Shows the OS prompt / settings page for the missing permissions.
pub fn request_permissions() {
    #[cfg(target_os = "macos")]
    {
        let p = permissions();
        if !p.screen_recording {
            unsafe {
                mac::CGRequestScreenCaptureAccess();
            }
        }
        if !p.accessibility && !prompt_accessibility() {
            let _ = std::process::Command::new("open")
                .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
                .spawn();
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::string::{CFString, CFStringRef};

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        static kAXTrustedCheckOptionPrompt: CFStringRef;
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
    }

    pub fn ax_trusted_with_prompt() -> bool {
        unsafe {
            let key = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt);
            let options = CFDictionary::from_CFType_pairs(&[(key, CFBoolean::true_value())]);
            AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef())
        }
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        pub fn CGPreflightScreenCaptureAccess() -> bool;
        pub fn CGRequestScreenCaptureAccess() -> bool;
    }
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        pub fn AXIsProcessTrusted() -> bool;
    }
}
