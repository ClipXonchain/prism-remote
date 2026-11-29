//! Persistent identity, settings and connection history.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use parking_lot::Mutex;
use rand::Rng;
use serde::{Deserialize, Serialize};

use prism_proto::{Quality, DEFAULT_PORT};

/// Alphabet for generated passwords: no look-alike characters (0/O, 1/l/I).
const PW_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
const HISTORY_LIMIT: usize = 50;

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default)]
pub struct Settings {
    pub port: u16,
    /// Accept incoming connections.
    pub hosting_enabled: bool,
    /// Generate a new one-time password after every session.
    pub rotate_password: bool,
    /// Optional password for unattended access. Never leaves this machine:
    /// SPAKE2 proves knowledge of it without sending it.
    pub permanent_password: Option<String>,
    /// Announce this device on the local network.
    pub discoverable: bool,
    pub default_quality: Quality,
    pub default_fps: u8,
    /// Swap Ctrl and Cmd automatically when connecting Windows ⇄ macOS.
    pub auto_swap_ctrl_cmd: bool,
    pub sync_clipboard: bool,
    /// Override for the advertised device name.
    pub device_name: Option<String>,
    /// Ask the person at this computer before a one-time-password session
    /// starts. Sessions using the permanent password never ask (unattended).
    pub ask_before_accept: bool,
    /// Closing the window keeps Prism running in the tray so the device stays reachable.
    pub keep_in_tray: bool,
    /// Stop the computer from going to sleep while it accepts connections.
    pub keep_awake: bool,
    /// Connection server (`host` or `host:port`) for connecting by ID over the internet.
    pub relay_server: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            hosting_enabled: true,
            rotate_password: true,
            permanent_password: None,
            discoverable: true,
            default_quality: Quality::Balanced,
            default_fps: 60,
            auto_swap_ctrl_cmd: true,
            sync_clipboard: true,
            device_name: None,
            ask_before_accept: true,
            keep_in_tray: true,
            keep_awake: true,
            relay_server: None,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Incoming,
    Outgoing,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct HistoryEntry {
    pub direction: Direction,
    pub peer_name: String,
    pub peer_os: String,
    /// What was typed to reach the peer (ID or address), or the peer's IP.
    pub target: String,
    pub peer_id: Option<String>,
    pub started_at: u64,
    pub duration_s: u64,
    pub ok: bool,
    pub note: Option<String>,
    /// Host's MAC address, remembered for Wake-on-LAN.
    #[serde(default)]
    pub peer_mac: Option<String>,
    /// Last IP address the peer was reached at.
    #[serde(default)]
    pub peer_addr: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Stored {
    device_id: String,
    #[serde(default)]
    settings: Settings,
    #[serde(default)]
    history: Vec<HistoryEntry>,
    /// Device ID → certificate fingerprint (hex) of hosts we've connected to.
    #[serde(default)]
    known_hosts: std::collections::HashMap<String, String>,
}

/// Disk-backed store. Cheap to share behind an `Arc`.
pub struct Store {
    dir: PathBuf,
    data: Mutex<Stored>,
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn generate_password() -> String {
    let mut rng = rand::thread_rng();
    (0..8).map(|_| PW_ALPHABET[rng.gen_range(0..PW_ALPHABET.len())] as char).collect()
}

fn generate_device_id() -> String {
    // 9 digits, first one non-zero so it never looks truncated.
    let mut rng = rand::thread_rng();
    format!("{}{:08}", rng.gen_range(1..10), rng.gen_range(0..100_000_000u32))
}

/// Formats `123456789` as `123 456 789`.
pub fn pretty_id(id: &str) -> String {
    id.as_bytes().chunks(3).map(|c| std::str::from_utf8(c).unwrap_or("")).collect::<Vec<_>>().join(" ")
}

impl Store {
    pub fn default_dir() -> Result<PathBuf> {
        let dirs = directories::ProjectDirs::from("dev", "Prism", "Prism").context("no home directory")?;
        Ok(dirs.config_dir().to_path_buf())
    }

    pub fn open(dir: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let cfg_path = dir.join("config.json");
        let data = match std::fs::read(&cfg_path) {
            Ok(bytes) => serde_json::from_slice::<Stored>(&bytes).unwrap_or_else(|e| {
                tracing::warn!("config unreadable ({e}), starting fresh");
                Stored { device_id: generate_device_id(), settings: Settings::default(), history: vec![], known_hosts: Default::default() }
            }),
            Err(_) => Stored { device_id: generate_device_id(), settings: Settings::default(), history: vec![], known_hosts: Default::default() },
        };

        let cert_path = dir.join("identity.cert.der");
        let key_path = dir.join("identity.key.der");
        let (cert_der, key_der) = match (std::fs::read(&cert_path), std::fs::read(&key_path)) {
            (Ok(c), Ok(k)) if !c.is_empty() && !k.is_empty() => (c, k),
            _ => {
                let cert = rcgen::generate_simple_self_signed(vec!["prism.local".to_string()]).context("generating certificate")?;
                let c = cert.cert.der().to_vec();
                let k = cert.key_pair.serialize_der();
                std::fs::write(&cert_path, &c)?;
                std::fs::write(&key_path, &k)?;
                restrict_permissions(&key_path);
                (c, k)
            }
        };

        let store = Self { dir, data: Mutex::new(data), cert_der, key_der };
        store.save()?;
        Ok(store)
    }

    fn save(&self) -> Result<()> {
        let path = self.dir.join("config.json");
        let tmp = self.dir.join("config.json.tmp");
        let bytes = serde_json::to_vec_pretty(&*self.data.lock())?;
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &path)?;
        restrict_permissions(&path);
        Ok(())
    }

    pub fn device_id(&self) -> String {
        self.data.lock().device_id.clone()
    }

    pub fn settings(&self) -> Settings {
        self.data.lock().settings.clone()
    }

    pub fn update_settings(&self, f: impl FnOnce(&mut Settings)) -> Result<Settings> {
        let s = {
            let mut d = self.data.lock();
            f(&mut d.settings);
            d.settings.clone()
        };
        self.save()?;
        Ok(s)
    }

    pub fn device_name(&self) -> String {
        self.settings().device_name.filter(|n| !n.trim().is_empty()).unwrap_or_else(prism_platform::device_name)
    }

    pub fn history(&self) -> Vec<HistoryEntry> {
        self.data.lock().history.clone()
    }

    pub fn push_history(&self, entry: HistoryEntry) {
        {
            let mut d = self.data.lock();
            d.history.insert(0, entry);
            d.history.truncate(HISTORY_LIMIT);
        }
        if let Err(e) = self.save() {
            tracing::warn!("saving history: {e}");
        }
    }

    /// Fingerprint remembered for a host ID, if we've connected to it before.
    pub fn known_host(&self, id: &str) -> Option<String> {
        self.data.lock().known_hosts.get(id).cloned()
    }

    /// Trusts `fingerprint` as the identity of host `id` from now on.
    pub fn remember_host(&self, id: &str, fingerprint: &str) {
        let changed = self.data.lock().known_hosts.insert(id.to_string(), fingerprint.to_string()).as_deref() != Some(fingerprint);
        if changed {
            if let Err(e) = self.save() {
                tracing::warn!("saving trusted devices: {e}");
            }
        }
    }

    pub fn clear_history(&self) {
        self.data.lock().history.clear();
        let _ = self.save();
    }
}

fn restrict_permissions(_path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(_path, std::fs::Permissions::from_mode(0o600));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_passwords() {
        let id = generate_device_id();
        assert_eq!(id.len(), 9);
        assert_eq!(pretty_id("123456789"), "123 456 789");
        let pw = generate_password();
        assert_eq!(pw.len(), 8);
        assert!(pw.bytes().all(|b| PW_ALPHABET.contains(&b)));
    }
}
