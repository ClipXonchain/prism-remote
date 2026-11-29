//! The host side: accepts viewers, authenticates them and streams the screen.
//!
//! Threads per session:
//! * **video** – capture → colour convert → encode, blocking on a 1-slot
//!   channel so the encoder only works when the network can take a frame.
//!   That drops frames *before* encoding under congestion, keeping latency
//!   bounded at roughly one frame instead of building a queue.
//! * **input** – injects viewer input (blocking OS calls stay off the runtime).
//! * **clipboard** – optional two-way text clipboard sync.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::{broadcast, mpsc};

use prism_codec::{fit_dimensions, suggested_bitrate, to_i420, EncoderSettings, OpenH264Encoder, PixelOrder, Source, VideoEncoder, I420};
use prism_platform::{Capture, DisplayRect, Injector, NextFrame};
use prism_proto::{ClientMsg, HostMsg, InputEvent, Os, Quality, StreamSettings, VideoHeader, AUTH_SLOTS, PROTOCOL_VERSION};

use crate::config::{generate_password, now_secs, Direction, HistoryEntry, Store};
use crate::security::{confirm, fingerprint, spake_finish, spake_start_slot, verify_confirm, ROLE_HOST, ROLE_VIEWER};
use crate::wire::{read_msg, write_msg};
use crate::CoreEvent;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(60);

#[derive(Serialize, Debug, Clone)]
pub struct ActiveInfo {
    pub session_id: u64,
    pub peer_name: String,
    pub peer_os: String,
    pub addr: String,
    pub started_at: u64,
    /// Connected with the permanent password (no approval was asked).
    pub unattended: bool,
}

/// Reachability through the connection server (internet access by ID).
#[derive(Serialize, Debug, Clone, Default)]
pub struct InternetStatus {
    /// "off", "connecting", "online" or "error".
    pub state: String,
    pub server: Option<String>,
    /// Public address the server sees for this device.
    pub public_addr: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Debug, Clone)]
pub struct HostStatus {
    pub input_blocked: bool,
    pub internet: InternetStatus,
    pub listening: bool,
    pub port: u16,
    pub error: Option<String>,
    pub active: Option<ActiveInfo>,
}

struct Active {
    info: ActiveInfo,
    conn: quinn::Connection,
}

pub struct Host {
    store: Arc<Store>,
    events: broadcast::Sender<CoreEvent>,
    otp: Mutex<String>,
    active: Mutex<Option<Active>>,
    endpoint: Mutex<Option<quinn::Endpoint>>,
    last_error: Mutex<Option<String>>,
    failures: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    next_id: AtomicU64,
    approvals: Mutex<HashMap<u64, tokio::sync::oneshot::Sender<bool>>>,
    input_blocked: AtomicBool,
    /// Endpoint that receives relayed sessions through the connection server.
    tunnel: Mutex<Option<(Arc<crate::tunnel::TunnelSocket>, quinn::Endpoint)>>,
    rendezvous: Mutex<Option<tokio::task::JoinHandle<()>>>,
    internet: Mutex<InternetStatus>,
}

impl Host {
    pub fn new(store: Arc<Store>, events: broadcast::Sender<CoreEvent>) -> Arc<Self> {
        Arc::new(Self {
            store,
            events,
            otp: Mutex::new(generate_password()),
            active: Mutex::new(None),
            endpoint: Mutex::new(None),
            last_error: Mutex::new(None),
            failures: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            approvals: Mutex::new(HashMap::new()),
            input_blocked: AtomicBool::new(false),
            tunnel: Mutex::new(None),
            rendezvous: Mutex::new(None),
            internet: Mutex::new(InternetStatus { state: "off".into(), ..Default::default() }),
        })
    }

    pub fn otp(&self) -> String {
        self.otp.lock().clone()
    }

    pub fn regenerate_otp(&self) -> String {
        let pw = generate_password();
        *self.otp.lock() = pw.clone();
        let _ = self.events.send(CoreEvent::PasswordChanged);
        pw
    }

    pub fn status(&self) -> HostStatus {
        HostStatus {
            input_blocked: self.input_blocked.load(Ordering::Relaxed),
            internet: self.internet.lock().clone(),
            listening: self.endpoint.lock().is_some(),
            port: self.store.settings().port,
            error: self.last_error.lock().clone(),
            active: self.active.lock().as_ref().map(|a| a.info.clone()),
        }
    }

    fn emit_status(&self) {
        let _ = self.events.send(CoreEvent::HostStatus(self.status()));
    }

    /// Starts listening, or applies changed settings to a running host.
    /// Keeps the existing socket when the port is unchanged (re-binding right
    /// after closing can fail while the old socket is still being released).
    /// Must be called inside a Tokio runtime.
    pub fn start(self: &Arc<Self>) -> Result<()> {
        let settings = self.store.settings();
        if !settings.hosting_enabled {
            self.stop();
            return Ok(());
        }
        let reusable = self.endpoint.lock().clone().filter(|ep| ep.local_addr().map(|a| a.port()).ok() == Some(settings.port));
        let endpoint = match reusable {
            Some(ep) => {
                if let Some(task) = self.rendezvous.lock().take() {
                    task.abort();
                }
                ep
            }
            None => {
                self.stop();
                let addr = SocketAddr::from(([0, 0, 0, 0], settings.port));
                let mut attempt = 0;
                let endpoint = loop {
                    let cfg = crate::security::server_config(&self.store.cert_der, &self.store.key_der)?;
                    match quinn::Endpoint::server(cfg, addr) {
                        Ok(ep) => break ep,
                        // A just-closed socket can take a moment to be released.
                        Err(_) if attempt < 15 => {
                            attempt += 1;
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        Err(e) => {
                            let msg = format!("Port {} is unavailable: {e}", settings.port);
                            *self.last_error.lock() = Some(msg.clone());
                            self.emit_status();
                            bail!(msg);
                        }
                    }
                };
                *self.last_error.lock() = None;
                *self.endpoint.lock() = Some(endpoint.clone());
                self.spawn_accept(endpoint.clone());

                // Relayed sessions arrive on a second endpoint that runs over tunnels.
                let tunnel = crate::tunnel::TunnelSocket::new(SocketAddr::from(([10, 77, 0, 1], settings.port)));
                let tcfg = crate::security::server_config(&self.store.cert_der, &self.store.key_der)?;
                let tendpoint = crate::tunnel::endpoint(tunnel.clone(), Some(tcfg))?;
                self.spawn_accept(tendpoint.clone());
                *self.tunnel.lock() = Some((tunnel, tendpoint));
                endpoint
            }
        };

        match settings.relay_server.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(server) => {
                let me = self.clone();
                let server = server.to_string();
                *self.internet.lock() = InternetStatus { state: "connecting".into(), server: Some(server.clone()), ..Default::default() };
                *self.rendezvous.lock() = Some(tokio::spawn(async move { me.rendezvous_loop(endpoint, server).await }));
            }
            None => *self.internet.lock() = InternetStatus { state: "off".into(), ..Default::default() },
        }
        tracing::info!("hosting on udp/{}", settings.port);
        self.emit_status();
        Ok(())
    }

    fn spawn_accept(self: &Arc<Self>, endpoint: quinn::Endpoint) {
        let me = self.clone();
        tokio::spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                let me = me.clone();
                tokio::spawn(async move {
                    if let Err(e) = me.handle(incoming).await {
                        tracing::info!("incoming connection ended: {e:#}");
                    }
                });
            }
        });
    }

    fn set_internet(&self, f: impl FnOnce(&mut InternetStatus)) {
        f(&mut self.internet.lock());
        self.emit_status();
    }

    /// Stays registered with the connection server, reconnecting with backoff.
    async fn rendezvous_loop(self: Arc<Self>, endpoint: quinn::Endpoint, server: String) {
        let mut backoff = Duration::from_secs(2);
        loop {
            self.set_internet(|s| {
                s.state = "connecting".into();
                s.error = None;
            });
            let started = Instant::now();
            match self.rendezvous_once(&endpoint, &server).await {
                Ok(()) => tracing::info!("connection server closed the connection"),
                Err(e) => {
                    tracing::warn!("connection server: {e:#}");
                    self.set_internet(|s| {
                        s.state = "error".into();
                        s.public_addr = None;
                        s.error = Some(format!("{e:#}"));
                    });
                }
            }
            if started.elapsed() > Duration::from_secs(60) {
                backoff = Duration::from_secs(2);
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    }

    async fn rendezvous_once(self: &Arc<Self>, endpoint: &quinn::Endpoint, server: &str) -> Result<()> {
        use prism_proto::rdv::{ClientMsg as RdvClient, ServerMsg as RdvServer, VERSION};
        let addr = crate::viewer::resolve_server(server).await?;
        let cfg = crate::security::rdv_client_config(Some((&self.store.cert_der, &self.store.key_der)))?;
        let conn = tokio::time::timeout(Duration::from_secs(10), endpoint.connect_with(cfg, addr, "prism-server")?)
            .await
            .context("the connection server didn't answer")??;
        let (mut send, mut recv) = conn.open_bi().await?;
        let port = self.store.settings().port;
        let lan: Vec<SocketAddr> = crate::viewer::local_ipv4().map(|ip| SocketAddr::new(ip, port)).into_iter().collect();
        write_msg(&mut send, &RdvClient::Register { version: VERSION, id: self.store.device_id(), lan }).await?;
        match read_msg::<RdvServer>(&mut recv).await? {
            RdvServer::Registered { public } => {
                tracing::info!("reachable over the internet via {server} as {public}");
                self.set_internet(|s| {
                    s.state = "online".into();
                    s.public_addr = Some(public.to_string());
                    s.error = None;
                });
            }
            RdvServer::Rejected { reason } => bail!(reason),
            other => bail!("unexpected reply {other:?}"),
        }
        loop {
            tokio::select! {
                msg = read_msg::<RdvServer>(&mut recv) => match msg? {
                    RdvServer::Punch { viewer_public, .. } => {
                        // Outgoing packets open our NAT for the viewer's address;
                        // the attempt itself is expected to fail.
                        let ep = endpoint.clone();
                        tokio::spawn(async move {
                            if let Ok(cfg) = crate::security::client_config() {
                                if let Ok(c) = ep.connect_with(cfg, viewer_public, "punch") {
                                    let _ = tokio::time::timeout(Duration::from_secs(4), c).await;
                                }
                            }
                        });
                    }
                    other => tracing::debug!("connection server: {other:?}"),
                },
                stream = conn.accept_bi() => {
                    let (rsend, mut rrecv) = stream?;
                    let me = self.clone();
                    tokio::spawn(async move {
                        match read_msg::<RdvServer>(&mut rrecv).await {
                            Ok(RdvServer::RelayIncoming { session, viewer_public }) => {
                                // Unique per session, but keeps the viewer's real IP
                                // so lock-outs and the session log still work.
                                let fake = SocketAddr::new(viewer_public.ip(), 1024 + (session % 60_000) as u16);
                                if let Some((tunnel, _)) = me.tunnel.lock().as_ref() {
                                    tunnel.add_route(fake, rsend, rrecv);
                                }
                            }
                            other => tracing::debug!("unexpected relay header: {other:?}"),
                        }
                    });
                }
                e = conn.closed() => bail!("disconnected from the connection server: {e}"),
            }
        }
    }

    pub fn stop(&self) {
        self.kick();
        if let Some(task) = self.rendezvous.lock().take() {
            task.abort();
        }
        if let Some((_, ep)) = self.tunnel.lock().take() {
            ep.close(0u32.into(), b"host stopped");
        }
        *self.internet.lock() = InternetStatus { state: "off".into(), ..Default::default() };
        if let Some(ep) = self.endpoint.lock().take() {
            ep.close(0u32.into(), b"host stopped");
        }
        self.emit_status();
    }

    /// Applies the keep-awake policy: display + system during a session,
    /// system only while accepting connections (if enabled), otherwise off.
    pub fn refresh_power(&self) {
        use prism_platform::power::{set_awake, AwakeMode};
        let s = self.store.settings();
        let mode = if self.active.lock().is_some() {
            AwakeMode::SystemAndDisplay
        } else if s.hosting_enabled && s.keep_awake && self.endpoint.lock().is_some() {
            AwakeMode::System
        } else {
            AwakeMode::Off
        };
        set_awake(mode);
    }

    /// Answers a pending [`CoreEvent::IncomingRequest`].
    pub fn respond(&self, request_id: u64, allow: bool) {
        if let Some(tx) = self.approvals.lock().remove(&request_id) {
            let _ = tx.send(allow);
        }
    }

    /// Temporarily ignore the viewer's mouse and keyboard (they can still watch).
    pub fn set_input_blocked(&self, blocked: bool) {
        self.input_blocked.store(blocked, Ordering::Relaxed);
        self.emit_status();
    }

    /// Ends the current incoming session, if any.
    /// Sends files to the connected viewer, one after another; progress arrives as events.
    pub fn send_files(&self, paths: Vec<std::path::PathBuf>) -> Result<()> {
        let (conn, session_id) = self.active.lock().as_ref().map(|a| (a.conn.clone(), a.info.session_id)).context("No one is connected.")?;
        let events = self.events.clone();
        tokio::spawn(async move {
            for path in paths {
                crate::transfer::send_file(&conn, &path, session_id, false, &events).await;
            }
        });
        Ok(())
    }

    pub fn kick(&self) {
        if let Some(a) = self.active.lock().as_ref() {
            a.conn.close(1u32.into(), b"disconnected by host");
        }
    }

    /// Seconds left in a lock-out for this address, if any.
    fn lockout_remaining(&self, ip: IpAddr) -> Option<u64> {
        let mut f = self.failures.lock();
        match f.get(&ip) {
            Some((n, at)) if *n >= MAX_FAILURES && at.elapsed() < LOCKOUT => Some((LOCKOUT - at.elapsed()).as_secs().max(1)),
            Some((_, at)) if at.elapsed() >= LOCKOUT => {
                f.remove(&ip);
                None
            }
            _ => None,
        }
    }

    /// Records a wrong password; returns how many attempts are left.
    fn record_failure(&self, ip: IpAddr) -> u32 {
        let mut f = self.failures.lock();
        let e = f.entry(ip).or_insert((0, Instant::now()));
        e.0 += 1;
        e.1 = Instant::now();
        MAX_FAILURES.saturating_sub(e.0)
    }

    async fn handle(self: Arc<Self>, incoming: quinn::Incoming) -> Result<()> {
        let addr = incoming.remote_address();
        let conn = tokio::time::timeout(HANDSHAKE_TIMEOUT, incoming).await.context("handshake timeout")??;
        let (mut send, mut recv) = tokio::time::timeout(HANDSHAKE_TIMEOUT, conn.accept_bi()).await.context("no control stream")??;
        send.set_priority(10).ok();

        let (peer_name, peer_os) = match tokio::time::timeout(HANDSHAKE_TIMEOUT, read_msg::<ClientMsg>(&mut recv)).await?? {
            ClientMsg::Hello { version, os, name } => {
                write_msg(
                    &mut send,
                    &HostMsg::Hello {
                        version: PROTOCOL_VERSION,
                        os: Os::current(),
                        name: self.store.device_name(),
                        id: self.store.device_id(),
                        mac: crate::wol::local_mac(),
                    },
                )
                .await?;
                if version != PROTOCOL_VERSION {
                    let reason = format!("Version mismatch (host v{PROTOCOL_VERSION}, viewer v{version}). Please update Prism.");
                    write_msg(&mut send, &HostMsg::Bye { reason }).await?;
                    bail!("protocol version mismatch");
                }
                (name.chars().take(64).collect::<String>(), os)
            }
            other => bail!("expected Hello, got {other:?}"),
        };

        // Tell a locked-out viewer why, instead of silently refusing.
        if let Some(secs) = self.lockout_remaining(addr.ip()) {
            let reason = format!("Too many wrong passwords from your network. Try again in {secs} seconds.");
            write_msg(&mut send, &HostMsg::Bye { reason }).await?;
            let _ = send.finish();
            tokio::time::sleep(Duration::from_millis(200)).await;
            bail!("{addr} is locked out for {secs}s");
        }

        if self.active.lock().is_some() {
            write_msg(&mut send, &HostMsg::Bye { reason: "This device is already in a session.".into() }).await?;
            let _ = send.finish();
            tokio::time::sleep(Duration::from_millis(200)).await;
            bail!("busy");
        }

        // ---- Password authentication (SPAKE2, mutual) ----
        let viewer_msgs = match tokio::time::timeout(HANDSHAKE_TIMEOUT, read_msg::<ClientMsg>(&mut recv)).await?? {
            ClientMsg::AuthSpake(m) => m,
            other => bail!("expected AuthSpake, got {other:?}"),
        };
        // Slot 0: one-time password. Slot 1: permanent password, if set. An
        // unset slot still runs SPAKE2 with a random secret so the viewer
        // can't tell whether unattended access is configured.
        let permanent = self.store.settings().permanent_password.filter(|p| !p.is_empty());
        let passwords = [self.otp(), permanent.clone().unwrap_or_else(|| hex::encode(rand::random::<[u8; 32]>()))];
        let mut states = Vec::new();
        let mut outs = Vec::new();
        for (slot, pw) in passwords.iter().enumerate().take(AUTH_SLOTS) {
            let (s, m) = spake_start_slot(pw, slot);
            states.push(s);
            outs.push(m);
        }
        write_msg(&mut send, &HostMsg::AuthSpake(outs)).await?;
        let tags = match tokio::time::timeout(HANDSHAKE_TIMEOUT, read_msg::<ClientMsg>(&mut recv)).await?? {
            ClientMsg::AuthConfirm(t) => t,
            other => bail!("expected AuthConfirm, got {other:?}"),
        };
        let fp = fingerprint(&self.store.cert_der);
        // Each slot pairs the host's state with the viewer's message for the same slot.
        let matched = states
            .into_iter()
            .zip(viewer_msgs.iter())
            .zip(tags.iter())
            .enumerate()
            .filter(|(slot, _)| *slot == 0 || permanent.is_some())
            .filter_map(|(slot, ((s, vm), tag))| spake_finish(s, vm).filter(|k| verify_confirm(k, ROLE_VIEWER, &fp, tag)).map(|k| (slot, k)))
            .next();
        let Some((matched_index, key)) = matched else {
            let left = self.record_failure(addr.ip());
            let reason = if left == 0 {
                "Wrong password. Too many attempts: this device won't accept you for 1 minute.".to_string()
            } else {
                format!(
                    "Wrong password. Use the one-time password shown on {} right now, or its permanent password (case-sensitive). {left} {} left.",
                    self.store.device_name(),
                    if left == 1 { "attempt" } else { "attempts" }
                )
            };
            write_msg(&mut send, &HostMsg::AuthResult { ok: false, reason: Some(reason) }).await?;
            let _ = self.events.send(CoreEvent::AuthFailed { addr: addr.ip().to_string(), peer_name: peer_name.clone(), attempts_left: left });
            self.store.push_history(HistoryEntry {
                direction: Direction::Incoming,
                peer_name,
                peer_os: peer_os.as_str().into(),
                target: addr.ip().to_string(),
                peer_id: None,
                started_at: now_secs(),
                duration_s: 0,
                ok: false,
                note: Some("Wrong password".into()),
                peer_mac: None,
                peer_addr: Some(addr.ip().to_string()),
            });
            tokio::time::sleep(Duration::from_millis(300)).await;
            bail!("authentication failed from {addr}");
        };
        self.failures.lock().remove(&addr.ip());

        // Claim the session slot atomically (another viewer may have raced us).
        let session_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let info = ActiveInfo {
            session_id,
            peer_name: peer_name.clone(),
            peer_os: peer_os.as_str().into(),
            addr: addr.ip().to_string(),
            started_at: now_secs(),
            unattended: matched_index == 1,
        };
        let claimed = {
            let mut active = self.active.lock();
            if active.is_some() {
                false
            } else {
                *active = Some(Active { info: info.clone(), conn: conn.clone() });
                true
            }
        };
        if !claimed {
            write_msg(&mut send, &HostMsg::AuthResult { ok: false, reason: Some("This device is already in a session.".into()) }).await?;
            bail!("busy");
        }
        // One-time-password sessions need a "yes" from the person at this
        // computer (unless turned off). The permanent password is for
        // unattended access, so it never asks.
        if matched_index == 0 && self.store.settings().ask_before_accept {
            let (tx, rx) = tokio::sync::oneshot::channel();
            let request_id = session_id;
            self.approvals.lock().insert(request_id, tx);
            let _ = self.events.send(CoreEvent::IncomingRequest {
                request_id,
                peer_name: peer_name.clone(),
                peer_os: peer_os.as_str().into(),
                addr: addr.ip().to_string(),
            });
            let decision = tokio::select! {
                r = tokio::time::timeout(Duration::from_secs(30), rx) => matches!(r, Ok(Ok(true))),
                _ = conn.closed() => false,
            };
            self.approvals.lock().remove(&request_id);
            let _ = self.events.send(CoreEvent::IncomingRequestClosed { request_id });
            if !decision {
                *self.active.lock() = None;
                write_msg(&mut send, &HostMsg::AuthResult { ok: false, reason: Some("The other person didn't accept the connection.".into()) }).await.ok();
                tokio::time::sleep(Duration::from_millis(200)).await;
                bail!("declined by local user");
            }
        }
        self.input_blocked.store(false, Ordering::Relaxed);
        write_msg(&mut send, &HostMsg::AuthConfirm(confirm(&key, ROLE_HOST, &fp))).await?;
        write_msg(&mut send, &HostMsg::AuthResult { ok: true, reason: None }).await?;
        let _ = self.events.send(CoreEvent::IncomingStarted(info.clone()));
        // Screen on and staying on for the whole session.
        prism_platform::power::wake_display();
        self.refresh_power();
        self.emit_status();

        let started = Instant::now();
        let result = self.run_session(conn.clone(), send, recv).await;
        let reason = match &result {
            Ok(r) => r.clone(),
            Err(e) => format!("{e:#}"),
        };
        conn.close(0u32.into(), b"session ended");
        *self.active.lock() = None;
        self.refresh_power();

        self.store.push_history(HistoryEntry {
            direction: Direction::Incoming,
            peer_name,
            peer_os: peer_os.as_str().into(),
            target: addr.ip().to_string(),
            peer_id: None,
            started_at: info.started_at,
            duration_s: started.elapsed().as_secs(),
            ok: true,
            note: None,
            peer_mac: None,
            peer_addr: Some(addr.ip().to_string()),
        });
        let _ = self.events.send(CoreEvent::IncomingEnded { session_id, reason });
        if self.store.settings().rotate_password {
            self.regenerate_otp();
        }
        self.emit_status();
        Ok(())
    }

    async fn run_session(self: &Arc<Self>, conn: quinn::Connection, mut send: quinn::SendStream, mut recv: quinn::RecvStream) -> Result<String> {
        let displays = tokio::task::spawn_blocking(prism_platform::displays).await??;
        if displays.is_empty() {
            write_msg(&mut send, &HostMsg::Bye { reason: "No display available to share.".into() }).await?;
            bail!("no displays");
        }
        write_msg(&mut send, &HostMsg::Displays(displays.iter().map(|(d, _)| d.clone()).collect())).await?;

        // The viewer sends its settings once its window is ready to render.
        let settings = match tokio::time::timeout(Duration::from_secs(60), read_msg::<ClientMsg>(&mut recv)).await?? {
            ClientMsg::Settings(s) => s,
            ClientMsg::Bye => return Ok("Viewer left".into()),
            other => bail!("expected Settings, got {other:?}"),
        };

        let shared =
            Arc::new(Shared { settings: Mutex::new(settings), generation: AtomicU64::new(1), keyframe: AtomicBool::new(true), stop: AtomicBool::new(false) });

        // Outgoing control messages are funnelled through one writer task.
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<HostMsg>();
        let writer = tokio::spawn(async move {
            while let Some(msg) = out_rx.recv().await {
                if write_msg(&mut send, &msg).await.is_err() {
                    break;
                }
            }
            let _ = send.finish();
        });

        // macOS drops injected input silently without Accessibility access:
        // prompt the person at the Mac and tell the viewer what's going on.
        let control_notice = format!(
            "{} hasn't allowed Prism to control it yet, so your clicks and typing are ignored. Someone at that Mac needs to open System Settings › Privacy & Security › Accessibility and switch Prism on (if it's already on, remove it with − and add it again), then reopen Prism.",
            self.store.device_name()
        );
        let mut can_control = prism_platform::prompt_accessibility();
        if !can_control {
            let _ = out_tx.send(HostMsg::Notice(control_notice.clone()));
        }
        let mut last_control_check = Instant::now();

        // Input thread.
        let (input_tx, input_rx) = crossbeam_channel::unbounded::<InputCmd>();
        let first_rect = displays.get(settings.display as usize).or(displays.first()).map(|(_, r)| *r).unwrap_or_default();
        let input_out = out_tx.clone();
        let host_name = self.store.device_name();
        let input_thread = std::thread::Builder::new().name("prism-input".into()).spawn(move || input_loop(input_rx, first_rect, input_out, host_name))?;
        let _ = input_tx.send(InputCmd::Swap(settings.swap_ctrl_cmd));

        // Clipboard thread.
        let (clip_tx, clip_rx) = crossbeam_channel::unbounded::<String>();
        let clipboard_thread = if self.store.settings().sync_clipboard {
            let out = out_tx.clone();
            let shared = shared.clone();
            Some(
                std::thread::Builder::new()
                    .name("prism-clipboard".into())
                    .spawn(move || clipboard_loop(clip_rx, shared, move |t| out.send(HostMsg::Clipboard(t)).is_ok()))?,
            )
        } else {
            None
        };

        // Video: pipeline thread → 1-slot channel → QUIC uni stream.
        let (video_tx, mut video_rx) = mpsc::channel::<Vec<u8>>(1);
        let pipeline = {
            let shared = shared.clone();
            let out = out_tx.clone();
            let input_tx = input_tx.clone();
            std::thread::Builder::new().name("prism-video".into()).spawn(move || video_loop(shared, video_tx, out, input_tx))?
        };
        let video_conn = conn.clone();
        let video_writer = tokio::spawn(async move {
            let mut stream = video_conn.open_uni().await?;
            stream.set_priority(0).ok();
            while let Some(packet) = video_rx.recv().await {
                stream.write_all(&packet).await?;
            }
            anyhow::Ok(())
        });

        // Files from the viewer, each on its own stream.
        let files = {
            let me = self.clone();
            let session_id = self.active.lock().as_ref().map_or(0, |a| a.info.session_id);
            tokio::spawn(crate::transfer::accept_files(conn.clone(), session_id, false, self.events.clone(), move || {
                me.input_blocked.load(Ordering::Relaxed).then(|| "Control is blocked on the other device, so it isn't accepting files.".to_string())
            }))
        };

        // Control loop: runs until the viewer leaves or the connection drops.
        let reason = loop {
            let msg = tokio::select! {
                m = read_msg::<ClientMsg>(&mut recv) => m,
                e = conn.closed() => break format!("Connection closed: {e}"),
            };
            match msg {
                Ok(ClientMsg::Input(ev)) => {
                    tracing::trace!("input {ev:?}");
                    if !can_control && last_control_check.elapsed() > Duration::from_secs(5) {
                        last_control_check = Instant::now();
                        can_control = prism_platform::permissions().accessibility;
                        let _ =
                            out_tx.send(HostMsg::Notice(if can_control { "Control is now allowed on the Mac.".to_string() } else { control_notice.clone() }));
                    }
                    if shared.settings.lock().allow_input && !self.input_blocked.load(Ordering::Relaxed) {
                        let _ = input_tx.send(InputCmd::Event(ev));
                    }
                }
                Ok(ClientMsg::Settings(s)) => {
                    let old = std::mem::replace(&mut *shared.settings.lock(), s);
                    if old.swap_ctrl_cmd != s.swap_ctrl_cmd {
                        let _ = input_tx.send(InputCmd::Swap(s.swap_ctrl_cmd));
                    }
                    if old.display != s.display || old.quality != s.quality || old.max_fps != s.max_fps {
                        shared.generation.fetch_add(1, Ordering::SeqCst);
                    }
                }
                Ok(ClientMsg::RequestKeyframe) => shared.keyframe.store(true, Ordering::SeqCst),
                Ok(ClientMsg::Clipboard(text)) => {
                    let _ = clip_tx.send(text);
                }
                Ok(ClientMsg::Ping { t_us }) => {
                    let _ = out_tx.send(HostMsg::Pong { t_us });
                }
                Ok(ClientMsg::Bye) => break "Viewer disconnected".to_string(),
                Ok(other) => tracing::debug!("ignoring unexpected {other:?}"),
                Err(e) => break format!("Connection lost: {e}"),
            }
        };

        shared.stop.store(true, Ordering::SeqCst);
        let _ = input_tx.send(InputCmd::Stop);
        drop(clip_tx);
        drop(out_tx);
        video_writer.abort();
        writer.abort();
        files.abort();
        // Join off the async runtime: these threads may sit in blocking calls briefly.
        tokio::task::spawn_blocking(move || {
            let _ = pipeline.join();
            let _ = input_thread.join();
            if let Some(t) = clipboard_thread {
                let _ = t.join();
            }
        })
        .await
        .ok();
        Ok(reason)
    }
}

struct Shared {
    settings: Mutex<StreamSettings>,
    generation: AtomicU64,
    keyframe: AtomicBool,
    stop: AtomicBool,
}

enum InputCmd {
    Event(InputEvent),
    Swap(bool),
    Target(DisplayRect),
    Stop,
}

fn input_loop(rx: crossbeam_channel::Receiver<InputCmd>, rect: DisplayRect, out: mpsc::UnboundedSender<HostMsg>, host_name: String) {
    let mut injector = match Injector::new(rect) {
        Ok(i) => i,
        Err(e) => {
            tracing::error!("input injection unavailable: {e:#}");
            return;
        }
    };
    // Tell the viewer when the OS refuses input (and when it works again),
    // at most every 15 s, instead of failing silently.
    let mut blocked_since: Option<Instant> = None;
    let mut last_notice: Option<Instant> = None;
    while let Ok(cmd) = rx.recv() {
        match cmd {
            InputCmd::Event(ev) => {
                tracing::trace!("inject {ev:?}");
                if injector.handle(&ev) {
                    if blocked_since.take().is_some() && last_notice.is_some() {
                        let _ = out.send(HostMsg::Notice("Control is now allowed again.".into()));
                        last_notice = None;
                    }
                } else {
                    blocked_since.get_or_insert_with(Instant::now);
                    if last_notice.is_none_or(|t| t.elapsed() > Duration::from_secs(15)) {
                        last_notice = Some(Instant::now());
                        let _ = out.send(HostMsg::Notice(format!(
                            "{host_name} is blocking remote mouse and keyboard input. This happens when a window that runs as administrator, a game with anti-cheat (for example Riot Vanguard / VALORANT), the lock screen or a UAC prompt is in front. Switch to another window or close the game on {host_name}, or run Prism as administrator there for admin windows."
                        )));
                    }
                }
            }
            InputCmd::Swap(s) => injector.set_swap_ctrl_meta(s),
            InputCmd::Target(r) => injector.set_target(r),
            InputCmd::Stop => break,
        }
    }
    injector.release_all();
}

fn clipboard_loop(rx: crossbeam_channel::Receiver<String>, shared: Arc<Shared>, send: impl Fn(String) -> bool) {
    let mut cb = prism_platform::Clipboard::new();
    let mut last = cb.get_text().unwrap_or_default();
    loop {
        match rx.recv_timeout(Duration::from_millis(400)) {
            Ok(text) => {
                if text != last {
                    cb.set_text(&text);
                    last = text;
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }
        if shared.stop.load(Ordering::Relaxed) {
            break;
        }
        if let Some(now) = cb.get_text() {
            if now != last && now.len() <= 1_000_000 {
                last = now.clone();
                if !send(now) {
                    break;
                }
            }
        }
    }
}

/// Resolution cap, bits-per-pixel budget and encoder speed for a preset.
pub fn quality_profile(q: Quality) -> (usize, usize, f32, bool) {
    match q {
        Quality::Speed => (1600, 1000, 0.05, true),
        Quality::Balanced => (1920, 1200, 0.08, true),
        Quality::Sharp => (3840, 2400, 0.11, false),
    }
}

fn video_loop(shared: Arc<Shared>, video_tx: mpsc::Sender<Vec<u8>>, out: mpsc::UnboundedSender<HostMsg>, input_tx: crossbeam_channel::Sender<InputCmd>) {
    let started = Instant::now();
    let mut seen_generation = 0u64;
    let mut capture: Option<Capture> = None;
    let mut encoder: Option<OpenH264Encoder> = None;
    let mut image = I420::default();
    let mut have_image = false;
    let mut force_key = true;
    let mut seq = 0u32;
    let mut capture_failures = 0u32;

    while !shared.stop.load(Ordering::Relaxed) {
        let generation = shared.generation.load(Ordering::SeqCst);
        let settings = *shared.settings.lock();
        if generation != seen_generation || capture.is_none() {
            if capture.as_ref().map(|c| c.display) != Some(settings.display) || capture.is_none() {
                capture = None;
                match Capture::start(settings.display, settings.max_fps as u32) {
                    Ok(c) => {
                        let _ = input_tx.send(InputCmd::Target(c.rect));
                        capture = Some(c);
                        have_image = false;
                        capture_failures = 0;
                    }
                    Err(e) => {
                        capture_failures += 1;
                        if capture_failures == 1 {
                            let _ = out.send(HostMsg::Notice(format!("Screen capture failed: {e:#}")));
                        }
                        tracing::warn!("capture start failed: {e:#}");
                        std::thread::sleep(Duration::from_millis(500));
                        continue;
                    }
                }
            }
            encoder = None;
            seen_generation = generation;
        }
        let Some(cap) = capture.as_mut() else { continue };

        let frame = match cap.next(Duration::from_millis(if have_image { 200 } else { 120 })) {
            Ok(NextFrame::Frame(f)) => Some(f),
            Ok(NextFrame::Idle) if !have_image => cap.snapshot().ok(),
            Ok(NextFrame::Idle) => None,
            Err(e) => {
                tracing::info!("capture interrupted ({e:#}); restarting");
                capture = None;
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
        };
        let key_requested = shared.keyframe.swap(false, Ordering::SeqCst);

        let (max_w, max_h, bpp, fast) = quality_profile(settings.quality);
        if let Some(f) = frame {
            if f.width < 2 || f.height < 2 || f.rgba.len() < (f.width * f.height * 4) as usize {
                continue;
            }
            let (dw, dh) = fit_dimensions(f.width as usize, f.height as usize, max_w, max_h);
            if (dw, dh) != (image.width, image.height) {
                image.resize(dw, dh);
                encoder = None;
                let _ = out.send(HostMsg::VideoFormat { width: dw as u32, height: dh as u32, display: cap.display });
            }
            let src = Source { data: &f.rgba, width: f.width as usize, height: f.height as usize, stride: f.width as usize * 4, order: PixelOrder::Rgba };
            to_i420(&src, &mut image);
            have_image = true;
        } else if !(key_requested && have_image) {
            if key_requested {
                shared.keyframe.store(true, Ordering::SeqCst);
            }
            continue;
        }

        if encoder.is_none() {
            let fps = settings.max_fps.clamp(5, 120) as u32;
            let es = EncoderSettings {
                width: image.width as u32,
                height: image.height as u32,
                fps,
                bitrate_bps: suggested_bitrate(image.width as u32, image.height as u32, fps, bpp),
                fast,
            };
            match OpenH264Encoder::new(es) {
                Ok(e) => {
                    tracing::info!("encoder: {} {}x{} @{}fps {} kbps", e.name(), es.width, es.height, fps, es.bitrate_bps / 1000);
                    encoder = Some(e);
                    force_key = true;
                }
                Err(e) => {
                    let _ = out.send(HostMsg::Notice(format!("Video encoder failed: {e:#}")));
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            }
        }
        let enc = encoder.as_mut().expect("created above");
        match enc.encode(&image, force_key || key_requested) {
            Ok(Some(ef)) => {
                force_key = false;
                seq = seq.wrapping_add(1);
                let header = VideoHeader {
                    seq,
                    flags: if ef.keyframe { VideoHeader::FLAG_KEYFRAME } else { 0 },
                    width: image.width as u16,
                    height: image.height as u16,
                    capture_us: started.elapsed().as_micros() as u64,
                    len: ef.data.len() as u32,
                };
                let mut packet = Vec::with_capacity(VideoHeader::SIZE + ef.data.len());
                packet.extend_from_slice(&header.to_bytes());
                packet.extend_from_slice(&ef.data);
                // Blocks while the previous frame is still being sent: natural
                // back-pressure that skips frames instead of queueing them.
                if video_tx.blocking_send(packet).is_err() {
                    break;
                }
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!("encode failed: {e:#}");
                encoder = None;
            }
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Some(ep) = self.endpoint.lock().take() {
            ep.close(0u32.into(), b"bye");
        }
    }
}
