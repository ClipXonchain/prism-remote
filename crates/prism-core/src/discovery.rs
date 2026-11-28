//! Zero-configuration LAN discovery over mDNS/DNS-SD.
//!
//! Each host announces `_prism-rd._udp` with its device ID, name and OS, so a
//! viewer on the same network can connect by ID (or by clicking the device)
//! without knowing its IP address.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use anyhow::Result;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::broadcast;

use prism_proto::MDNS_SERVICE;

use crate::config::now_secs;
use crate::CoreEvent;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub os: String,
    pub addrs: Vec<String>,
    pub port: u16,
    pub last_seen: u64,
    pub mac: Option<String>,
}

pub struct Discovery {
    daemon: ServiceDaemon,
    peers: Arc<Mutex<HashMap<String, Peer>>>,
    registered: Mutex<Option<String>>,
    own_id: String,
}

impl Discovery {
    pub fn new(own_id: String, events: broadcast::Sender<CoreEvent>) -> Result<Arc<Self>> {
        let daemon = ServiceDaemon::new()?;
        let browse = daemon.browse(MDNS_SERVICE)?;
        let peers: Arc<Mutex<HashMap<String, Peer>>> = Arc::default();
        let map = peers.clone();
        let me = own_id.clone();
        std::thread::Builder::new().name("prism-mdns".into()).spawn(move || {
            while let Ok(event) = browse.recv() {
                let changed = match event {
                    ServiceEvent::ServiceResolved(info) => {
                        let id = info.get_property_val_str("id").unwrap_or_default().to_string();
                        if id.is_empty() || id == me {
                            false
                        } else {
                            let mut addrs: Vec<IpAddr> = info.get_addresses().iter().copied().collect();
                            // Prefer IPv4, then non-link-local IPv6.
                            addrs.sort_by_key(|a| match a {
                                IpAddr::V4(_) => 0,
                                IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80 => 2,
                                IpAddr::V6(_) => 1,
                            });
                            let peer = Peer {
                                id,
                                name: info.get_property_val_str("name").unwrap_or("Unknown").to_string(),
                                os: info.get_property_val_str("os").unwrap_or("other").to_string(),
                                addrs: addrs.iter().map(|a| a.to_string()).collect(),
                                port: info.get_port(),
                                last_seen: now_secs(),
                                mac: info.get_property_val_str("mac").filter(|m| !m.is_empty()).map(str::to_string),
                            };
                            map.lock().insert(info.get_fullname().to_string(), peer);
                            true
                        }
                    }
                    ServiceEvent::ServiceRemoved(_, fullname) => map.lock().remove(&fullname).is_some(),
                    _ => false,
                };
                if changed {
                    let list: Vec<Peer> = map.lock().values().cloned().collect();
                    let _ = events.send(CoreEvent::Peers { peers: list });
                }
            }
        })?;
        Ok(Arc::new(Self { daemon, peers, registered: Mutex::new(None), own_id }))
    }

    pub fn advertise(&self, name: &str, port: u16) -> Result<()> {
        self.unadvertise();
        let instance = format!("prism-{}", self.own_id);
        let host = format!("prism-{}.local.", self.own_id);
        let mac = crate::wol::local_mac().unwrap_or_default();
        let props = [("id", self.own_id.as_str()), ("name", name), ("os", prism_proto::Os::current().as_str()), ("v", "1"), ("mac", mac.as_str())];
        let info = ServiceInfo::new(MDNS_SERVICE, &instance, &host, "", port, &props[..])?.enable_addr_auto();
        let fullname = info.get_fullname().to_string();
        self.daemon.register(info)?;
        *self.registered.lock() = Some(fullname);
        Ok(())
    }

    pub fn unadvertise(&self) {
        if let Some(name) = self.registered.lock().take() {
            let _ = self.daemon.unregister(&name);
        }
    }

    pub fn peers(&self) -> Vec<Peer> {
        let mut list: Vec<Peer> = self.peers.lock().values().cloned().collect();
        list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        list
    }

    /// Finds a device on the LAN by its ID.
    pub fn resolve_id(&self, id: &str) -> Vec<SocketAddr> {
        self.peers
            .lock()
            .values()
            .filter(|p| p.id == id)
            .flat_map(|p| p.addrs.iter().filter_map(|a| a.parse::<IpAddr>().ok()).map(|ip| SocketAddr::new(ip, p.port)).collect::<Vec<_>>())
            .collect()
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.unadvertise();
        let _ = self.daemon.shutdown();
    }
}
