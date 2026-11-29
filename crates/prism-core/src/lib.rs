//! Prism core: sessions, security, discovery and persistence.
//!
//! [`Core`] is the single entry point the desktop app talks to. It owns the
//! [`host::Host`] (incoming connections), [`viewer::Viewers`] (outgoing
//! sessions) and [`discovery::Discovery`] (LAN presence), and reports
//! everything that happens through a broadcast channel of [`CoreEvent`]s.

pub mod config;
pub mod discovery;
pub mod host;
pub mod security;
pub mod transfer;
pub mod tunnel;
pub mod viewer;
mod wire;
pub mod wol;

use std::sync::Arc;

use anyhow::Result;
use serde::Serialize;
use tokio::sync::broadcast;

pub use config::{HistoryEntry, Settings, Store};
pub use discovery::{Discovery, Peer};
pub use host::{Host, HostStatus};
pub use viewer::{SessionInfo, Viewers};

#[derive(Serialize, Debug, Clone)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum CoreEvent {
    HostStatus(HostStatus),
    PasswordChanged,
    IncomingStarted(host::ActiveInfo),
    IncomingEnded {
        session_id: u64,
        reason: String,
    },
    AuthFailed {
        addr: String,
        peer_name: String,
        attempts_left: u32,
    },
    /// Someone entered the right one-time password; the local user decides.
    IncomingRequest {
        request_id: u64,
        peer_name: String,
        peer_os: String,
        addr: String,
    },
    IncomingRequestClosed {
        request_id: u64,
    },
    /// The target didn't answer; a Wake-on-LAN packet was sent and Prism keeps retrying.
    Waking {
        target: String,
    },
    OutgoingStarted {
        session_id: u64,
        peer_name: String,
    },
    OutgoingEnded {
        session_id: u64,
        reason: String,
    },
    /// Progress of a file being sent or received (both directions, any session).
    Transfer(transfer::Transfer),
    Peers {
        peers: Vec<Peer>,
    },
}

/// One-time OS setup (DPI awareness on Windows). [`Core::new`] calls it.
pub fn platform_init() {
    prism_platform::init();
}

pub struct Core {
    pub store: Arc<Store>,
    pub host: Arc<Host>,
    pub viewers: Arc<Viewers>,
    pub discovery: Option<Arc<Discovery>>,
    pub events: broadcast::Sender<CoreEvent>,
}

impl Core {
    /// Loads (or creates) the identity and settings. Does not start listening.
    pub fn new(dir: Option<std::path::PathBuf>) -> Result<Self> {
        prism_platform::init();
        let dir = match dir {
            Some(d) => d,
            None => Store::default_dir()?,
        };
        let store = Arc::new(Store::open(dir)?);
        let (events, _) = broadcast::channel(256);
        let discovery = match Discovery::new(store.device_id(), events.clone()) {
            Ok(d) => Some(d),
            Err(e) => {
                tracing::warn!("LAN discovery unavailable: {e:#}");
                None
            }
        };
        let host = Host::new(store.clone(), events.clone());
        let viewers = Viewers::new(store.clone(), discovery.clone(), events.clone());
        Ok(Self { store, host, viewers, discovery, events })
    }

    /// Applies hosting/discovery settings. Call from inside a Tokio runtime,
    /// and again after settings change.
    pub fn apply_settings(&self) -> Result<()> {
        let s = self.store.settings();
        let result = self.host.start();
        self.host.refresh_power();
        if let Some(d) = &self.discovery {
            if s.hosting_enabled && s.discoverable && result.is_ok() {
                if let Err(e) = d.advertise(&self.store.device_name(), s.port) {
                    tracing::warn!("mDNS advertise failed: {e:#}");
                }
            } else {
                d.unadvertise();
            }
        }
        result
    }

    pub fn shutdown(&self) {
        self.viewers.disconnect_all();
        self.host.stop();
        prism_platform::power::set_awake(prism_platform::power::AwakeMode::Off);
        if let Some(d) = &self.discovery {
            d.unadvertise();
        }
    }
}
