//! The viewer side: connects to a host and bridges the session to the UI.
//!
//! Video is decoded by the UI with WebCodecs, which uses the GPU's hardware
//! H.264 decoder on both Windows (WebView2) and macOS (WKWebView). Rust stays
//! on the network path only: compressed frames go straight from the QUIC
//! stream to a loopback WebSocket with no copies through the IPC layer.
//!
//! Loopback bridge protocol:
//! * binary (host → UI): `[1][flags][w:u16][h:u16][capture_us:u64][annex-b…]`
//! * text JSON both ways: see [`UiIn`] and the `t` field of outgoing objects.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::Message;

use prism_proto::{ClientMsg, DisplayInfo, HostMsg, InputEvent, Os, StreamSettings, VideoHeader, AUTH_SLOTS, DEFAULT_PORT, PROTOCOL_VERSION};

use crate::config::{now_secs, Direction, HistoryEntry, Store};
use crate::discovery::Discovery;
use crate::security::{client_config, confirm, peer_fingerprint, spake_finish, spake_start_slot, verify_confirm, ROLE_HOST, ROLE_VIEWER};
use crate::wire::{read_msg, write_msg};
use crate::CoreEvent;

#[derive(Serialize, Debug, Clone)]
pub struct SessionInfo {
    pub session_id: u64,
    pub ws_url: String,
    pub peer_name: String,
    pub peer_os: String,
    pub peer_id: String,
    pub host_fingerprint: String,
    pub displays: Vec<DisplayInfo>,
    pub settings: StreamSettings,
    pub address: String,
    /// "direct" (LAN or hole-punched) or "relay" (through the connection server).
    pub route: String,
}

/// Messages from the session window.
#[derive(Deserialize, Debug)]
#[serde(tag = "t", content = "d", rename_all = "snake_case")]
enum UiIn {
    Input(InputEvent),
    Settings(StreamSettings),
    Keyframe,
    Bye,
}

struct Live {
    conn: quinn::Connection,
}

/// Tracks outgoing sessions so the UI can close them.
pub struct Viewers {
    store: Arc<Store>,
    discovery: Option<Arc<Discovery>>,
    events: broadcast::Sender<CoreEvent>,
    sessions: Mutex<HashMap<u64, Live>>,
    next_id: AtomicU64,
}

/// The target didn't answer at all (offline, asleep, or unreachable), as
/// opposed to answering with an error. Only these are worth a Wake-on-LAN retry.
#[derive(Debug)]
pub struct Unreachable(pub String);

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Unreachable {}

/// Things a session must keep alive until it ends.
enum Keep {
    Endpoint(quinn::Endpoint),
    Conn(quinn::Connection),
}

/// Resolves a connection-server address ("host", "host:port" or "ip").
pub async fn resolve_server(server: &str) -> Result<SocketAddr> {
    let server = server.trim();
    let with_port = if server.parse::<SocketAddr>().is_ok() || server.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) {
        server.to_string()
    } else {
        format!("{server}:{}", prism_proto::rdv::DEFAULT_PORT)
    };
    let found =
        tokio::net::lookup_host(with_port.as_str()).await.with_context(|| format!("Couldn't find the connection server “{server}”"))?.find(|a| a.is_ipv4());
    found.ok_or_else(|| anyhow!("The connection server “{server}” has no IPv4 address"))
}

/// This machine's LAN IPv4 address (the one used for outbound traffic). A UDP
/// "connect" sends nothing; it only asks the OS which interface it would use.
pub fn local_ipv4() -> Option<std::net::IpAddr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:9").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// How long to keep retrying after sending a wake-up packet.
const WAKE_WINDOW: Duration = Duration::from_secs(45);

/// Parses "1.2.3.4", "1.2.3.4:5000", "host.local", "[::1]:5000" or a 9-digit ID.
pub enum Target {
    Id(String),
    Address(String),
}

pub fn parse_target(input: &str) -> Target {
    let compact: String = input.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    if compact.len() == 9 && compact.chars().all(|c| c.is_ascii_digit()) {
        Target::Id(compact)
    } else {
        Target::Address(input.trim().to_string())
    }
}

impl Viewers {
    pub fn new(store: Arc<Store>, discovery: Option<Arc<Discovery>>, events: broadcast::Sender<CoreEvent>) -> Arc<Self> {
        Arc::new(Self { store, discovery, events, sessions: Mutex::new(HashMap::new()), next_id: AtomicU64::new(1) })
    }

    pub fn disconnect(&self, session_id: u64) {
        if let Some(s) = self.sessions.lock().get(&session_id) {
            s.conn.close(0u32.into(), b"viewer closed");
        }
    }

    /// Sends files to the host of `session_id`, one after another; progress arrives as events.
    pub fn send_files(&self, session_id: u64, paths: Vec<std::path::PathBuf>) -> Result<()> {
        let conn = self.sessions.lock().get(&session_id).map(|s| s.conn.clone()).context("That session has ended.")?;
        let events = self.events.clone();
        tokio::spawn(async move {
            for path in paths {
                crate::transfer::send_file(&conn, &path, session_id, true, &events).await;
            }
        });
        Ok(())
    }

    pub fn disconnect_all(&self) {
        for s in self.sessions.lock().values() {
            s.conn.close(0u32.into(), b"viewer closed");
        }
    }

    async fn resolve(&self, target: &str) -> Result<Vec<SocketAddr>> {
        match parse_target(target) {
            Target::Id(id) => {
                let mut found = self.discovery.as_ref().map(|d| d.resolve_id(&id)).unwrap_or_default();
                // Fall back to where we last reached this ID (mDNS goes quiet when a device sleeps).
                if found.is_empty() {
                    found = self
                        .store
                        .history()
                        .iter()
                        .filter(|h| h.peer_id.as_deref() == Some(id.as_str()))
                        .filter_map(|h| h.peer_addr.as_deref()?.parse::<SocketAddr>().ok())
                        .take(1)
                        .collect();
                }
                if found.is_empty() {
                    return Err(anyhow::Error::new(Unreachable(format!(
                        "Device {} wasn't found on this network. Make sure it's online with Prism open, or connect with its IP address.",
                        crate::config::pretty_id(&id)
                    ))));
                }
                Ok(found)
            }
            Target::Address(addr) => {
                let with_port = if addr.parse::<SocketAddr>().is_ok() {
                    addr.clone()
                } else if addr.parse::<std::net::IpAddr>().is_ok() {
                    // Bare IP (v4 or v6).
                    SocketAddr::new(addr.parse().unwrap(), DEFAULT_PORT).to_string()
                } else if addr.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) {
                    addr.clone()
                } else {
                    format!("{addr}:{DEFAULT_PORT}")
                };
                let list: Vec<SocketAddr> = tokio::net::lookup_host(&with_port).await.with_context(|| format!("Couldn't resolve “{addr}”"))?.collect();
                if list.is_empty() {
                    bail!("Couldn't resolve “{addr}”");
                }
                Ok(list)
            }
        }
    }

    /// MAC and last address we know for a target, from earlier sessions or LAN discovery.
    pub fn wake_info(&self, target: &str) -> Option<(String, Option<std::net::IpAddr>)> {
        let id = match parse_target(target) {
            Target::Id(id) => Some(id),
            Target::Address(_) => None,
        };
        let hist = self.store.history();
        let from_history = hist.iter().find(|h| h.peer_mac.is_some() && (h.target == target || (id.is_some() && h.peer_id.as_deref() == id.as_deref())));
        if let Some(h) = from_history {
            let ip = h.peer_addr.as_deref().and_then(|a| a.parse::<SocketAddr>().ok()).map(|a| a.ip());
            return Some((h.peer_mac.clone()?, ip));
        }
        let peers = self.discovery.as_ref().map(|d| d.peers()).unwrap_or_default();
        let p = peers.iter().find(|p| p.mac.is_some() && (Some(&p.id) == id.as_ref() || p.addrs.iter().any(|a| target.starts_with(a.as_str()))))?;
        Some((p.mac.clone()?, p.addrs.first().and_then(|a| a.parse().ok())))
    }

    /// Sends a Wake-on-LAN packet to a device we've connected to before.
    pub fn wake(&self, target: &str) -> Result<()> {
        let Some((mac, ip)) = self.wake_info(target) else {
            bail!("Prism doesn't know this device's network card yet. Connect to it once while it's awake.");
        };
        crate::wol::wake(&mac, ip)
    }

    /// Connects and authenticates. If the device doesn't answer and we know
    /// its MAC address, wakes it with Wake-on-LAN and keeps retrying.
    /// On success a loopback WebSocket is ready at `SessionInfo::ws_url`.
    pub async fn connect(self: &Arc<Self>, target: &str, password: &str, settings: StreamSettings) -> Result<SessionInfo> {
        let server = self.store.settings().relay_server.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let lan_timeout = if server.is_some() { Duration::from_secs(3) } else { Duration::from_secs(6) };
        let force_relay = std::env::var_os("PRISM_FORCE_RELAY").is_some() && server.is_some();
        let first = if force_relay {
            Err(anyhow::Error::new(Unreachable("skipping the local network (PRISM_FORCE_RELAY)".into())))
        } else {
            self.connect_once(target, password, settings, lan_timeout).await
        };
        let mut err = match first {
            Ok(info) => return Ok(info),
            Err(e) if e.downcast_ref::<Unreachable>().is_some() => e,
            Err(e) => return Err(e),
        };
        // Not on this network: try the connection server (internet) for IDs.
        if let (Target::Id(id), Some(server)) = (parse_target(target), server.as_deref()) {
            match self.connect_via_server(&id, server, target, password, settings).await {
                Ok(info) => return Ok(info),
                Err(e) if e.downcast_ref::<Unreachable>().is_some() => err = e,
                Err(e) => return Err(e),
            }
        }
        let Some((mac, ip)) = self.wake_info(target) else { return Err(err) };
        tracing::info!("{target} unreachable; sending Wake-on-LAN to {mac}");
        let _ = self.events.send(CoreEvent::Waking { target: target.to_string() });
        let deadline = tokio::time::Instant::now() + WAKE_WINDOW;
        let mut last_packet = tokio::time::Instant::now() - Duration::from_secs(60);
        let mut last_err = err;
        while tokio::time::Instant::now() < deadline {
            if last_packet.elapsed() >= Duration::from_secs(8) {
                if let Err(e) = crate::wol::wake(&mac, ip) {
                    tracing::warn!("wake-on-lan: {e:#}");
                }
                last_packet = tokio::time::Instant::now();
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
            match self.connect_once(target, password, settings, Duration::from_secs(3)).await {
                Ok(info) => return Ok(info),
                Err(e) if e.downcast_ref::<Unreachable>().is_some() => last_err = e,
                Err(e) => return Err(e),
            }
        }
        Err(anyhow!(
            "{last_err:#}\n\nA wake-up signal was sent but the device didn't come online. Check that Wake-on-LAN is enabled on it (see Settings › Connections)."
        ))
    }

    async fn connect_once(self: &Arc<Self>, target: &str, password: &str, settings: StreamSettings, timeout: Duration) -> Result<SessionInfo> {
        let addrs = self.resolve(target).await?;
        let mut endpoint = quinn::Endpoint::client(SocketAddr::from(([0, 0, 0, 0], 0)))?;
        endpoint.set_default_client_config(client_config()?);

        let mut last_err = anyhow!("Only IPv6 addresses were found; IPv6 isn't supported yet. Use the device's IPv4 address.");
        let mut conn = None;
        for addr in addrs.iter().filter(|a| a.is_ipv4()) {
            match tokio::time::timeout(timeout, endpoint.connect(*addr, "prism.local")?).await {
                Ok(Ok(c)) => {
                    conn = Some(c);
                    break;
                }
                Ok(Err(e)) => last_err = anyhow::Error::new(Unreachable(format!("{addr}: {e}"))),
                Err(_) => {
                    last_err = anyhow::Error::new(Unreachable(format!(
                        "{addr} didn't answer. Is the device on, with Prism open, and UDP port {} reachable?",
                        addr.port()
                    )))
                }
            }
        }
        let conn = conn.ok_or(last_err)?;
        let address = conn.remote_address().to_string();
        self.establish(conn, vec![Keep::Endpoint(endpoint)], target, password, settings, "direct", address).await
    }

    /// Reaches a device by ID through the connection server: tries a direct
    /// (hole-punched) path first, then falls back to the encrypted relay.
    async fn connect_via_server(self: &Arc<Self>, id: &str, server: &str, target: &str, password: &str, settings: StreamSettings) -> Result<SessionInfo> {
        use prism_proto::rdv::{ClientMsg as RdvClient, ServerMsg as RdvServer, VERSION};
        let unreachable = |m: String| anyhow::Error::new(Unreachable(m));
        let server_addr = resolve_server(server).await.map_err(|e| unreachable(format!("{e:#}")))?;
        let mut endpoint = quinn::Endpoint::client(SocketAddr::from(([0, 0, 0, 0], 0)))?;
        endpoint.set_default_client_config(client_config()?);
        let rdv =
            match tokio::time::timeout(Duration::from_secs(8), endpoint.connect_with(crate::security::rdv_client_config(None)?, server_addr, "prism-server")?)
                .await
            {
                Ok(Ok(c)) => c,
                Ok(Err(e)) => return Err(unreachable(format!("Couldn't reach the connection server {server}: {e}"))),
                Err(_) => return Err(unreachable(format!("The connection server {server} didn't answer. Check the address in Settings › Connections."))),
            };
        let (mut send, mut recv) = rdv.open_bi().await?;
        write_msg(&mut send, &RdvClient::Lookup { version: VERSION, id: id.to_string() }).await?;
        let (session, host_public, host_lan, viewer_public) = match read_msg::<RdvServer>(&mut recv).await? {
            RdvServer::Peer { session, host_public, host_lan, viewer_public } => (session, host_public, host_lan, viewer_public),
            RdvServer::NotFound { reason } | RdvServer::Rejected { reason } => return Err(unreachable(reason)),
            other => bail!("unexpected reply from the connection server: {other:?}"),
        };
        tracing::info!("{id}: host at {host_public}, we are {viewer_public}; trying direct");

        // 1) Direct. Same public IP means same network: try the LAN address first.
        let mut candidates: Vec<SocketAddr> = Vec::new();
        if host_public.ip() == viewer_public.ip() {
            candidates.extend(host_lan.iter().copied());
        }
        candidates.push(host_public);
        // PRISM_FORCE_RELAY=1 skips the direct attempt (diagnostics and tests).
        if std::env::var_os("PRISM_FORCE_RELAY").is_some() {
            candidates.clear();
        }
        let mut attempts = tokio::task::JoinSet::new();
        for addr in candidates.into_iter().filter(|a| a.is_ipv4()) {
            let connecting = endpoint.connect(addr, "prism.local")?;
            attempts.spawn(async move { tokio::time::timeout(Duration::from_secs(4), connecting).await });
        }
        let mut direct = None;
        while let Some(r) = attempts.join_next().await {
            if let Ok(Ok(Ok(conn))) = r {
                direct = Some(conn);
                break;
            }
        }
        attempts.abort_all();
        if let Some(conn) = direct {
            rdv.close(0u32.into(), b"direct");
            let address = conn.remote_address().to_string();
            return self.establish(conn, vec![Keep::Endpoint(endpoint)], target, password, settings, "direct", address).await;
        }

        // 2) Relay through the server, inside a tunnel (still end-to-end encrypted).
        tracing::info!("{id}: no direct path; using the relay");
        let (mut rsend, rrecv) = rdv.open_bi().await?;
        write_msg(&mut rsend, &RdvClient::RelayOpen { session }).await?;
        let tunnel = crate::tunnel::TunnelSocket::new(SocketAddr::from(([10, 77, 0, 2], 1)));
        let fake_host = SocketAddr::from(([10, 77, 0, 1], 47_800));
        tunnel.add_route(fake_host, rsend, rrecv);
        let mut tendpoint = crate::tunnel::endpoint(tunnel, None)?;
        tendpoint.set_default_client_config(client_config()?);
        let conn = match tokio::time::timeout(Duration::from_secs(12), tendpoint.connect(fake_host, "prism.local")?).await {
            Ok(Ok(c)) => c,
            Ok(Err(e)) => return Err(unreachable(format!("Relay connection failed: {e}"))),
            Err(_) => return Err(unreachable("The device didn't answer through the relay.".into())),
        };
        let address = format!("{host_public} via relay");
        self.establish(conn, vec![Keep::Endpoint(tendpoint), Keep::Conn(rdv), Keep::Endpoint(endpoint)], target, password, settings, "relay", address).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn establish(
        self: &Arc<Self>,
        conn: quinn::Connection,
        keep: Vec<Keep>,
        target: &str,
        password: &str,
        mut settings: StreamSettings,
        route: &str,
        address: String,
    ) -> Result<SessionInfo> {
        let host_fp = peer_fingerprint(&conn)?;

        let (mut send, mut recv) = conn.open_bi().await?;
        send.set_priority(10).ok();
        write_msg(&mut send, &ClientMsg::Hello { version: PROTOCOL_VERSION, os: Os::current(), name: self.store.device_name() }).await?;
        let (peer_name, peer_os, peer_id, peer_mac) = match read_msg::<HostMsg>(&mut recv).await? {
            HostMsg::Hello { version, os, name, id, mac } => {
                if version != PROTOCOL_VERSION {
                    bail!("The other device runs an incompatible Prism version (protocol v{version}, this is v{PROTOCOL_VERSION}).");
                }
                (name, os, id, mac)
            }
            HostMsg::Bye { reason } => bail!(reason),
            other => bail!("unexpected reply: {other:?}"),
        };

        // ---- Trusted devices: the identity must match the one we saw before ----
        let fp_hex = hex::encode(host_fp);
        if self.store.known_host(&peer_id).is_some_and(|known| known != fp_hex) {
            conn.close(3u32.into(), b"identity changed");
            // Parsed by the UI, which asks the user before trusting the new identity.
            bail!("IDENTITY_CHANGED|{peer_id}|{fp_hex}|{peer_name}");
        }

        // ---- SPAKE2 ----
        // One exchange per password slot (one-time, permanent): we don't know
        // which one the person typed, and each SPAKE2 state is single-use.
        let (states, msgs): (Vec<_>, Vec<_>) = (0..AUTH_SLOTS).map(|slot| spake_start_slot(password, slot)).unzip();
        write_msg(&mut send, &ClientMsg::AuthSpake(msgs)).await?;
        let host_msgs = match read_msg::<HostMsg>(&mut recv).await? {
            HostMsg::AuthSpake(m) => m,
            HostMsg::Bye { reason } => bail!(reason),
            other => bail!("unexpected reply: {other:?}"),
        };
        let keys: Vec<Option<Vec<u8>>> = states.into_iter().zip(host_msgs.iter()).map(|(st, hm)| spake_finish(st, hm)).collect();
        let tags: Vec<Vec<u8>> = keys.iter().map(|k| k.as_ref().map(|k| confirm(k, ROLE_VIEWER, &host_fp)).unwrap_or_default()).collect();
        write_msg(&mut send, &ClientMsg::AuthConfirm(tags)).await?;

        let mut host_confirmed = false;
        loop {
            match read_msg::<HostMsg>(&mut recv).await? {
                HostMsg::AuthConfirm(tag) => {
                    host_confirmed = keys.iter().flatten().any(|k| verify_confirm(k, ROLE_HOST, &host_fp, &tag));
                }
                HostMsg::AuthResult { ok: true, .. } => {
                    if !host_confirmed {
                        conn.close(2u32.into(), b"host failed to prove the password");
                        bail!("The other device couldn't prove it knows the password — connection refused for your safety.");
                    }
                    // Trust on first use: remember who this ID really is.
                    self.store.remember_host(&peer_id, &fp_hex);
                    break;
                }
                HostMsg::AuthResult { ok: false, reason } => {
                    self.history(
                        Direction::Outgoing,
                        &peer_name,
                        peer_os,
                        target,
                        Some(peer_id.clone()),
                        now_secs(),
                        0,
                        false,
                        reason.clone(),
                        (peer_mac.clone(), Some(address.clone())),
                    );
                    bail!(reason.unwrap_or_else(|| "Authentication failed".into()));
                }
                HostMsg::Bye { reason } => bail!(reason),
                other => tracing::debug!("ignoring {other:?} during auth"),
            }
        }

        let displays = match read_msg::<HostMsg>(&mut recv).await? {
            HostMsg::Displays(d) => d,
            HostMsg::Bye { reason } => bail!(reason),
            other => bail!("unexpected reply: {other:?}"),
        };
        if settings.display as usize >= displays.len() {
            settings.display = 0;
        }
        let swap = self.store.settings().auto_swap_ctrl_cmd && (peer_os == Os::MacOs) != (Os::current() == Os::MacOs);
        settings.swap_ctrl_cmd = settings.swap_ctrl_cmd || swap;

        // ---- Loopback bridge for the session window ----
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let token = hex::encode(rand::random::<[u8; 24]>());
        let session_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let info = SessionInfo {
            session_id,
            ws_url: format!("ws://127.0.0.1:{port}/{token}"),
            peer_name: peer_name.clone(),
            peer_os: peer_os.as_str().into(),
            peer_id: peer_id.clone(),
            host_fingerprint: hex::encode(host_fp),
            displays: displays.clone(),
            settings,
            address: address.clone(),
            route: route.to_string(),
        };
        self.sessions.lock().insert(session_id, Live { conn: conn.clone() });
        let _ = self.events.send(CoreEvent::OutgoingStarted { session_id, peer_name: peer_name.clone() });

        let me = self.clone();
        let target = target.to_string();
        let route_owned = route.to_string();
        tokio::spawn(async move {
            let started_at = now_secs();
            let started = Instant::now();
            let files = tokio::spawn(crate::transfer::accept_files(conn.clone(), session_id, true, me.events.clone(), || None));
            let result = bridge(&me.store, conn.clone(), send, recv, listener, token, settings, displays).await;
            files.abort();
            let reason = match result {
                Ok(r) => r,
                Err(e) => format!("{e:#}"),
            };
            conn.close(0u32.into(), b"bye");
            for k in &keep {
                match k {
                    Keep::Endpoint(e) => e.wait_idle().await,
                    Keep::Conn(c) => c.close(0u32.into(), b"done"),
                }
            }
            me.sessions.lock().remove(&session_id);
            // A relayed address is the server's, not the device's: don't remember it.
            let remote = (route_owned != "relay").then(|| conn.remote_address().to_string());
            me.history(
                Direction::Outgoing,
                &peer_name,
                peer_os,
                &target,
                Some(peer_id),
                started_at,
                started.elapsed().as_secs(),
                true,
                None,
                (peer_mac, remote),
            );
            let _ = me.events.send(CoreEvent::OutgoingEnded { session_id, reason });
        });
        Ok(info)
    }

    #[allow(clippy::too_many_arguments)]
    fn history(
        &self,
        direction: Direction,
        name: &str,
        os: Os,
        target: &str,
        id: Option<String>,
        at: u64,
        dur: u64,
        ok: bool,
        note: Option<String>,
        (peer_mac, peer_addr): (Option<String>, Option<String>),
    ) {
        self.store.push_history(HistoryEntry {
            direction,
            peer_name: name.to_string(),
            peer_os: os.as_str().into(),
            target: target.to_string(),
            peer_id: id,
            started_at: at,
            duration_s: dur,
            ok,
            note,
            peer_mac,
            peer_addr,
        });
    }
}

// ErrorResponse (the WebSocket handshake rejection) is large by design.
#[allow(clippy::too_many_arguments, clippy::result_large_err)]
async fn bridge(
    store: &Arc<Store>,
    conn: quinn::Connection,
    mut ctl_send: quinn::SendStream,
    mut ctl_recv: quinn::RecvStream,
    listener: TcpListener,
    token: String,
    settings: StreamSettings,
    displays: Vec<DisplayInfo>,
) -> Result<String> {
    // Wait for the session window to connect (it must present the token).
    let ws = tokio::time::timeout(Duration::from_secs(45), async {
        loop {
            let (tcp, peer) = listener.accept().await?;
            if !peer.ip().is_loopback() {
                continue;
            }
            tcp.set_nodelay(true).ok();
            let expected = format!("/{token}");
            let check = move |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
                if req.uri().path() == expected {
                    Ok(resp)
                } else {
                    let mut err = ErrorResponse::new(Some("forbidden".into()));
                    *err.status_mut() = StatusCode::FORBIDDEN;
                    Err(err)
                }
            };
            match tokio_tungstenite::accept_hdr_async(tcp, check).await {
                Ok(ws) => return anyhow::Ok(ws),
                Err(e) => tracing::debug!("rejected loopback client: {e}"),
            }
        }
    })
    .await
    .context("session window didn't open")??;
    drop(listener);

    let (mut ws_tx, mut ws_rx) = ws.split();
    let (ui_tx, mut ui_rx) = mpsc::channel::<Message>(64);
    let ws_writer = tokio::spawn(async move {
        while let Some(m) = ui_rx.recv().await {
            if ws_tx.send(m).await.is_err() {
                break;
            }
        }
        let _ = ws_tx.close().await;
    });
    let send_json = |tx: &mpsc::Sender<Message>, v: serde_json::Value| {
        let _ = tx.try_send(Message::text(v.to_string()));
    };
    send_json(&ui_tx, json!({ "t": "displays", "d": displays }));

    // Outgoing control messages.
    let (ctl_tx, mut ctl_rx) = mpsc::unbounded_channel::<ClientMsg>();
    let ctl_writer = tokio::spawn(async move {
        while let Some(m) = ctl_rx.recv().await {
            let bye = matches!(m, ClientMsg::Bye);
            if write_msg(&mut ctl_send, &m).await.is_err() || bye {
                break;
            }
        }
        let _ = ctl_send.finish();
    });
    let _ = ctl_tx.send(ClientMsg::Settings(settings));

    // Video: QUIC uni stream → WebSocket binary frames.
    let frames = Arc::new(AtomicU64::new(0));
    let bytes = Arc::new(AtomicU64::new(0));
    let video = {
        let conn = conn.clone();
        let ui_tx = ui_tx.clone();
        let (frames, bytes) = (frames.clone(), bytes.clone());
        tokio::spawn(async move {
            let mut stream = conn.accept_uni().await?;
            let mut hdr = [0u8; VideoHeader::SIZE];
            loop {
                stream.read_exact(&mut hdr).await?;
                let h = VideoHeader::from_bytes(&hdr);
                if h.len > VideoHeader::MAX_FRAME {
                    bail!("oversized video frame");
                }
                let mut msg = Vec::with_capacity(14 + h.len as usize);
                msg.push(1u8);
                msg.push(h.flags);
                msg.extend_from_slice(&h.width.to_le_bytes());
                msg.extend_from_slice(&h.height.to_le_bytes());
                msg.extend_from_slice(&h.capture_us.to_le_bytes());
                let start = msg.len();
                msg.resize(start + h.len as usize, 0);
                stream.read_exact(&mut msg[start..]).await?;
                frames.fetch_add(1, Ordering::Relaxed);
                bytes.fetch_add(h.len as u64, Ordering::Relaxed);
                if ui_tx.send(Message::binary(msg)).await.is_err() {
                    break;
                }
            }
            anyhow::Ok(())
        })
    };

    // Local clipboard → host.
    let sync_clipboard = store.settings().sync_clipboard;
    let (clip_in_tx, clip_in_rx) = crossbeam_channel::unbounded::<String>();
    let clip_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let clip_thread = if sync_clipboard {
        let ctl = ctl_tx.clone();
        let stop = clip_stop.clone();
        Some(std::thread::spawn(move || {
            let mut cb = prism_platform::Clipboard::new();
            let mut last = cb.get_text().unwrap_or_default();
            while !stop.load(Ordering::Relaxed) {
                match clip_in_rx.recv_timeout(Duration::from_millis(400)) {
                    Ok(t) => {
                        if t != last {
                            cb.set_text(&t);
                            last = t;
                        }
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                    Err(_) => {}
                }
                if let Some(now) = cb.get_text() {
                    if now != last && now.len() <= 1_000_000 {
                        last = now.clone();
                        if ctl.send(ClientMsg::Clipboard(now)).is_err() {
                            break;
                        }
                    }
                }
            }
        }))
    } else {
        None
    };

    let mut stats_tick = tokio::time::interval(Duration::from_secs(1));
    let mut last_stats = Instant::now();
    tokio::pin!(video);

    let reason = loop {
        tokio::select! {
            msg = read_msg::<HostMsg>(&mut ctl_recv) => match msg {
                Ok(HostMsg::VideoFormat { width, height, display }) => send_json(&ui_tx, json!({"t":"format","d":{"width":width,"height":height,"display":display}})),
                Ok(HostMsg::Displays(d)) => send_json(&ui_tx, json!({"t":"displays","d":d})),
                Ok(HostMsg::Clipboard(text)) => {
                    if sync_clipboard { let _ = clip_in_tx.send(text); }
                    send_json(&ui_tx, json!({"t":"clipboard"}));
                }
                Ok(HostMsg::Notice(n)) => send_json(&ui_tx, json!({"t":"notice","d":n})),
                Ok(HostMsg::Bye { reason }) => break reason,
                Ok(HostMsg::Pong { .. }) => {}
                Ok(other) => tracing::debug!("ignoring {other:?}"),
                Err(e) => break format!("Connection lost: {e}"),
            },
            incoming = ws_rx.next() => match incoming {
                Some(Ok(Message::Text(t))) => match serde_json::from_str::<UiIn>(&t) {
                    Ok(UiIn::Input(ev)) => { let _ = ctl_tx.send(ClientMsg::Input(ev)); }
                    Ok(UiIn::Settings(s)) => { let _ = ctl_tx.send(ClientMsg::Settings(s)); }
                    Ok(UiIn::Keyframe) => { let _ = ctl_tx.send(ClientMsg::RequestKeyframe); }
                    Ok(UiIn::Bye) => { let _ = ctl_tx.send(ClientMsg::Bye); break "You disconnected".into(); }
                    Err(e) => tracing::debug!("bad UI message {t}: {e}"),
                },
                Some(Ok(Message::Close(_))) | None => { let _ = ctl_tx.send(ClientMsg::Bye); break "Session window closed".into(); }
                Some(Ok(_)) => {}
                Some(Err(e)) => break format!("Session window error: {e}"),
            },
            v = &mut video => break match v {
                Ok(Ok(())) => "Video stream ended".into(),
                Ok(Err(e)) => format!("Connection lost: {e}"),
                Err(e) => format!("Video task failed: {e}"),
            },
            e = conn.closed() => break format!("Disconnected: {e}"),
            _ = stats_tick.tick() => {
                let secs = last_stats.elapsed().as_secs_f64().max(0.001);
                last_stats = Instant::now();
                let f = frames.swap(0, Ordering::Relaxed) as f64 / secs;
                let kbps = bytes.swap(0, Ordering::Relaxed) as f64 * 8.0 / 1000.0 / secs;
                let path = conn.stats().path;
                send_json(&ui_tx, json!({"t":"stats","d":{
                    "rtt_ms": conn.rtt().as_secs_f64() * 1000.0,
                    "fps": f,
                    "kbps": kbps,
                    "lost": path.lost_packets,
                    "cwnd": path.cwnd,
                }}));
            }
        }
    };

    send_json(&ui_tx, json!({"t":"ended","d":reason}));
    clip_stop.store(true, Ordering::Relaxed);
    drop(clip_in_tx);
    drop(ctl_tx);
    let _ = tokio::time::timeout(Duration::from_millis(300), ctl_writer).await;
    drop(ui_tx);
    let _ = tokio::time::timeout(Duration::from_millis(300), ws_writer).await;
    if let Some(t) = clip_thread {
        let _ = tokio::task::spawn_blocking(move || t.join()).await;
    }
    Ok(reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets() {
        assert!(matches!(parse_target("123 456 789"), Target::Id(id) if id == "123456789"));
        assert!(matches!(parse_target("192.168.1.4"), Target::Address(_)));
        assert!(matches!(parse_target("my-mac.local"), Target::Address(_)));
    }
}
