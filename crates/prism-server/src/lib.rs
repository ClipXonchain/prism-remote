//! Prism connection server: lets viewers reach hosts by ID over the internet.
//!
//! * **Rendezvous:** hosts register their ID over QUIC, authenticated by their
//!   device certificate (the first certificate to claim an ID owns it). A
//!   viewer's lookup returns the host's public address and tells the host to
//!   punch a hole toward the viewer, so most sessions go peer-to-peer.
//! * **Relay:** when no direct path works, the server splices a stream from the
//!   viewer to a stream it opens on the host's connection. The Prism session
//!   inside keeps its own end-to-end TLS + SPAKE2, so the server only moves
//!   ciphertext.
//!

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use parking_lot::Mutex;
use quinn::crypto::rustls::QuicServerConfig;
use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use serde::de::DeserializeOwned;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use prism_proto::rdv::{self, ClientMsg, ServerMsg};

const MAX_MSG: usize = 64 * 1024;
const LOOKUPS_PER_MINUTE: u32 = 30;
const MAX_RELAYS: usize = 200;
const SESSION_TTL: Duration = Duration::from_secs(120);

struct Host {
    conn: quinn::Connection,
    tx: mpsc::UnboundedSender<ServerMsg>,
    public: SocketAddr,
    lan: Vec<SocketAddr>,
}

struct Session {
    host_id: String,
    viewer_conn: usize,
    viewer_public: SocketAddr,
    created: Instant,
}

struct State {
    data: PathBuf,
    hosts: Mutex<HashMap<String, Host>>,
    /// ID → certificate fingerprint (hex). Persisted.
    owners: Mutex<HashMap<String, String>>,
    sessions: Mutex<HashMap<u64, Session>>,
    lookups: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    relays: Mutex<usize>,
}

impl State {
    fn save_owners(&self) {
        let path = self.data.join("owners.json");
        if let Ok(json) = serde_json::to_vec_pretty(&*self.owners.lock()) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(tmp, path);
            }
        }
    }

    fn allow_lookup(&self, ip: IpAddr) -> bool {
        let mut map = self.lookups.lock();
        let e = map.entry(ip).or_insert((0, Instant::now()));
        if e.1.elapsed() > Duration::from_secs(60) {
            *e = (0, Instant::now());
        }
        e.0 += 1;
        e.0 <= LOOKUPS_PER_MINUTE
    }
}

// ---------- framing ----------

async fn write_msg<T: Serialize>(send: &mut quinn::SendStream, msg: &T) -> Result<()> {
    let body = prism_proto::encode(msg)?;
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&body);
    send.write_all(&frame).await?;
    Ok(())
}

async fn read_msg<T: DeserializeOwned>(recv: &mut quinn::RecvStream) -> Result<T> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_MSG {
        bail!("message too large");
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await?;
    prism_proto::decode::<T>(&buf)
}

/// Sends a final message and waits briefly for the client to read it before
/// the connection is dropped (dropping closes it immediately and could
/// discard the unread reply).
async fn reply_and_close(conn: &quinn::Connection, send: &mut quinn::SendStream, msg: &ServerMsg) -> Result<()> {
    write_msg(send, msg).await?;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
    Ok(())
}

// ---------- TLS ----------

/// Accepts any client certificate (devices are self-signed) but verifies the
/// handshake signature, so a host proves it owns the key behind its ID.
#[derive(Debug)]
struct AnyDeviceCert(Arc<CryptoProvider>);

impl ClientCertVerifier for AnyDeviceCert {
    fn offer_client_auth(&self) -> bool {
        true
    }
    fn client_auth_mandatory(&self) -> bool {
        false // viewers don't present one
    }
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, _end: &CertificateDer<'_>, _im: &[CertificateDer<'_>], _now: UnixTime) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn load_or_create_identity(data: &std::path::Path) -> Result<(Vec<u8>, Vec<u8>)> {
    let (c, k) = (data.join("server.cert.der"), data.join("server.key.der"));
    if let (Ok(cert), Ok(key)) = (std::fs::read(&c), std::fs::read(&k)) {
        return Ok((cert, key));
    }
    let gen = rcgen::generate_simple_self_signed(vec!["prism-server".to_string()])?;
    let (cert, key) = (gen.cert.der().to_vec(), gen.key_pair.serialize_der());
    std::fs::write(&c, &cert)?;
    std::fs::write(&k, &key)?;
    Ok((cert, key))
}

fn server_config(cert: Vec<u8>, key: Vec<u8>) -> Result<quinn::ServerConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(Arc::new(AnyDeviceCert(provider)))
        .with_single_cert(vec![CertificateDer::from(cert)], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)))?;
    tls.alpn_protocols = vec![rdv::ALPN.to_vec()];
    let mut cfg = quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls)?));
    let mut t = quinn::TransportConfig::default();
    t.max_idle_timeout(Some(Duration::from_secs(45).try_into()?));
    t.max_concurrent_bidi_streams(64u32.into());
    t.stream_receive_window((8u32 * 1024 * 1024).into());
    t.receive_window((64u32 * 1024 * 1024).into());
    t.send_window(64 * 1024 * 1024);
    t.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    cfg.transport_config(Arc::new(t));
    Ok(cfg)
}

fn peer_fingerprint(conn: &quinn::Connection) -> Option<String> {
    let certs = conn.peer_identity()?.downcast::<Vec<CertificateDer<'static>>>().ok()?;
    Some(hex::encode(Sha256::digest(certs.first()?.as_ref())))
}

// ---------- connection handling ----------

async fn handle(state: Arc<State>, incoming: quinn::Incoming) -> Result<()> {
    let conn = tokio::time::timeout(Duration::from_secs(10), incoming).await??;
    let (mut send, mut recv) = tokio::time::timeout(Duration::from_secs(10), conn.accept_bi()).await??;
    match tokio::time::timeout(Duration::from_secs(10), read_msg::<ClientMsg>(&mut recv)).await?? {
        ClientMsg::Register { version, id, lan } => host_session(state, conn, send, recv, version, id, lan).await,
        ClientMsg::Lookup { version, id } => viewer_session(state, conn, send, version, id).await,
        ClientMsg::RelayOpen { .. } => reply_and_close(&conn, &mut send, &ServerMsg::Rejected { reason: "look the device up first".into() }).await,
    }
}

async fn host_session(
    state: Arc<State>,
    conn: quinn::Connection,
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
    version: u16,
    id: String,
    lan: Vec<SocketAddr>,
) -> Result<()> {
    if version != rdv::VERSION {
        return reply_and_close(&conn, &mut send, &ServerMsg::Rejected { reason: "Please update Prism.".into() }).await;
    }
    if id.len() != 9 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return reply_and_close(&conn, &mut send, &ServerMsg::Rejected { reason: "invalid device ID".into() }).await;
    }
    let Some(fp) = peer_fingerprint(&conn) else {
        return reply_and_close(&conn, &mut send, &ServerMsg::Rejected { reason: "a device certificate is required to register".into() }).await;
    };
    // First certificate to register an ID owns it.
    let (owned_by_other, newly_bound) = {
        let mut owners = state.owners.lock();
        match owners.get(&id) {
            Some(owner) => (*owner != fp, false),
            None => {
                owners.insert(id.clone(), fp);
                (false, true)
            }
        }
    };
    if newly_bound {
        state.save_owners();
    }
    if owned_by_other {
        tracing::warn!("rejected {id}: certificate mismatch");
        return reply_and_close(&conn, &mut send, &ServerMsg::Rejected { reason: "This ID is registered to a different device.".into() }).await;
    }

    let public = conn.remote_address();
    let (tx, mut rx) = mpsc::unbounded_channel::<ServerMsg>();
    let lan: Vec<SocketAddr> = lan.into_iter().take(8).collect();
    if let Some(old) = state.hosts.lock().insert(id.clone(), Host { conn: conn.clone(), tx, public, lan }) {
        if old.conn.stable_id() != conn.stable_id() {
            old.conn.close(0u32.into(), b"replaced by a newer connection");
        }
    }
    write_msg(&mut send, &ServerMsg::Registered { public }).await?;
    tracing::info!("host {id} online at {public}");

    // Forward control messages (punch requests) until the host goes away.
    let reason = loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Some(m) => if write_msg(&mut send, &m).await.is_err() { break "write failed".to_string() },
                None => break "replaced".to_string(),
            },
            r = read_msg::<ClientMsg>(&mut recv) => if r.is_err() { break "control stream closed".to_string() },
            e = conn.closed() => break e.to_string(),
        }
    };
    let mut hosts = state.hosts.lock();
    if hosts.get(&id).is_some_and(|h| h.conn.stable_id() == conn.stable_id()) {
        hosts.remove(&id);
    }
    tracing::info!("host {id} offline ({reason})");
    Ok(())
}

async fn viewer_session(state: Arc<State>, conn: quinn::Connection, mut send: quinn::SendStream, version: u16, id: String) -> Result<()> {
    let viewer_public = conn.remote_address();
    if version != rdv::VERSION {
        return reply_and_close(&conn, &mut send, &ServerMsg::NotFound { reason: "Please update Prism.".into() }).await;
    }
    if !state.allow_lookup(viewer_public.ip()) {
        return reply_and_close(&conn, &mut send, &ServerMsg::NotFound { reason: "Too many lookups from your network. Try again in a minute.".into() }).await;
    }
    let session: u64 = rand::random();
    let found = {
        let hosts = state.hosts.lock();
        hosts.get(&id).map(|h| {
            let _ = h.tx.send(ServerMsg::Punch { session, viewer_public });
            (h.public, h.lan.clone())
        })
    };
    let Some((host_public, host_lan)) = found else {
        return reply_and_close(
            &conn,
            &mut send,
            &ServerMsg::NotFound { reason: "That device isn't online. Make sure Prism is running on it with the same connection server.".into() },
        )
        .await;
    };
    state.sessions.lock().insert(session, Session { host_id: id.clone(), viewer_conn: conn.stable_id(), viewer_public, created: Instant::now() });
    write_msg(&mut send, &ServerMsg::Peer { session, host_public, host_lan, viewer_public }).await?;
    tracing::info!("lookup {id} from {viewer_public} → session {session:016x}");

    // The viewer may now ask for a relay on this connection.
    loop {
        let (vsend, mut vrecv) = tokio::select! {
            s = conn.accept_bi() => match s { Ok(s) => s, Err(_) => break },
        };
        let st = state.clone();
        let conn_id = conn.stable_id();
        tokio::spawn(async move {
            if let Err(e) = relay(st, conn_id, vsend, &mut vrecv).await {
                tracing::info!("relay ended: {e:#}");
            }
        });
    }
    state.sessions.lock().remove(&session);
    Ok(())
}

async fn relay(state: Arc<State>, viewer_conn: usize, mut vsend: quinn::SendStream, vrecv: &mut quinn::RecvStream) -> Result<()> {
    let ClientMsg::RelayOpen { session } = read_msg::<ClientMsg>(vrecv).await? else { bail!("expected RelayOpen") };
    let (host_id, viewer_public) = {
        let mut sessions = state.sessions.lock();
        sessions.retain(|_, s| s.created.elapsed() < SESSION_TTL);
        let s = sessions.get(&session).ok_or_else(|| anyhow!("unknown session"))?;
        if s.viewer_conn != viewer_conn {
            bail!("session belongs to another connection");
        }
        (s.host_id.clone(), s.viewer_public)
    };
    let host_conn = state.hosts.lock().get(&host_id).map(|h| h.conn.clone()).ok_or_else(|| anyhow!("host went offline"))?;
    {
        let mut n = state.relays.lock();
        if *n >= MAX_RELAYS {
            bail!("relay capacity reached");
        }
        *n += 1;
    }
    struct Slot(Arc<State>);
    impl Drop for Slot {
        fn drop(&mut self) {
            *self.0.relays.lock() -= 1;
        }
    }
    let _slot = Slot(state.clone());

    let (mut hsend, mut hrecv) = host_conn.open_bi().await?;
    write_msg(&mut hsend, &ServerMsg::RelayIncoming { session, viewer_public }).await?;
    tracing::info!("relaying session {session:016x} for {host_id}");

    let up = pipe(vrecv, &mut hsend);
    let down = pipe(&mut hrecv, &mut vsend);
    tokio::select! {
        _ = up => {},
        _ = down => {},
    }
    let _ = hsend.finish();
    let _ = vsend.finish();
    Ok(())
}

async fn pipe(from: &mut quinn::RecvStream, to: &mut quinn::SendStream) -> Result<()> {
    let mut buf = vec![0u8; 64 * 1024];
    while let Some(n) = from.read(&mut buf).await? {
        to.write_all(&buf[..n]).await?;
    }
    Ok(())
}

/// A running connection server.
pub struct Server {
    pub addr: SocketAddr,
    pub fingerprint: String,
    endpoint: quinn::Endpoint,
    task: tokio::task::JoinHandle<()>,
}

impl Server {
    /// Binds `listen`, loads (or creates) the identity in `data`, and starts serving.
    pub async fn start(listen: SocketAddr, data: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&data)?;
        let owners: HashMap<String, String> = std::fs::read(data.join("owners.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let (cert, key) = load_or_create_identity(&data)?;
        let fingerprint = hex::encode(Sha256::digest(&cert));
        let endpoint = quinn::Endpoint::server(server_config(cert, key)?, listen)?;
        let addr = endpoint.local_addr()?;
        let state = Arc::new(State {
            data,
            hosts: Mutex::new(HashMap::new()),
            owners: Mutex::new(owners),
            sessions: Mutex::new(HashMap::new()),
            lookups: Mutex::new(HashMap::new()),
            relays: Mutex::new(0),
        });
        let ep = endpoint.clone();
        let task = tokio::spawn(async move {
            while let Some(incoming) = ep.accept().await {
                let st = state.clone();
                tokio::spawn(async move {
                    if let Err(e) = handle(st, incoming).await {
                        tracing::debug!("connection: {e:#}");
                    }
                });
            }
        });
        Ok(Self { addr, fingerprint, endpoint, task })
    }

    pub fn stop(&self) {
        self.endpoint.close(0u32.into(), b"server shutting down");
        self.task.abort();
    }
}
