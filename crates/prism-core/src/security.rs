//! Transport security and password authentication.
//!
//! * QUIC is always encrypted with TLS 1.3. Each device has a self-signed
//!   certificate; the viewer verifies the handshake signature but cannot rely
//!   on a CA, so the certificate fingerprint is bound into the SPAKE2 key
//!   confirmation below.
//! * Passwords are checked with SPAKE2 (a PAKE): the password never crosses
//!   the network and a captured handshake gives an attacker nothing to brute
//!   force offline. A man-in-the-middle presenting a different certificate
//!   fails confirmation because the fingerprints differ.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use hmac::{Hmac, Mac};
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Identity, Password, Spake2};

use prism_proto::ALPN;

type HmacSha256 = Hmac<Sha256>;

const SPAKE_ID: &[u8] = b"prism-remote-desktop/spake2/v1";

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

pub fn fingerprint(cert_der: &[u8]) -> [u8; 32] {
    Sha256::digest(cert_der).into()
}

pub fn fingerprint_hex(cert_der: &[u8]) -> String {
    hex::encode(fingerprint(cert_der))
}

/// Transport tuned for interactive streaming: BBR congestion control (keeps
/// queues short, so latency stays low under load), generous flow-control
/// windows for 4K keyframes, and fast loss detection on LANs.
pub fn transport() -> Arc<quinn::TransportConfig> {
    let mut t = quinn::TransportConfig::default();
    t.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    t.initial_rtt(Duration::from_millis(20));
    t.keep_alive_interval(Some(Duration::from_secs(2)));
    t.max_idle_timeout(Some(Duration::from_secs(12).try_into().expect("valid idle timeout")));
    t.stream_receive_window((16u32 * 1024 * 1024).into());
    t.receive_window((32u32 * 1024 * 1024).into());
    t.send_window(32 * 1024 * 1024);
    t.max_concurrent_uni_streams(8u32.into());
    t.max_concurrent_bidi_streams(4u32.into());
    Arc::new(t)
}

pub fn server_config(cert_der: &[u8], key_der: &[u8]) -> Result<quinn::ServerConfig> {
    let cert = CertificateDer::from(cert_der.to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der.to_vec()));
    let mut tls = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    tls.max_early_data_size = 0;
    let mut cfg = quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls)?));
    cfg.transport_config(transport());
    Ok(cfg)
}

pub fn client_config() -> Result<quinn::ClientConfig> {
    let provider = provider();
    let mut tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PeerKeyVerifier(provider)))
        .with_no_client_auth();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let mut cfg = quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?));
    cfg.transport_config(transport());
    Ok(cfg)
}

/// Client config for the connection server. Hosts present their device
/// certificate so the server can tie their ID to it; viewers don't.
pub fn rdv_client_config(identity: Option<(&[u8], &[u8])>) -> Result<quinn::ClientConfig> {
    let provider = provider();
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PeerKeyVerifier(provider)));
    let mut tls = match identity {
        Some((cert, key)) => builder.with_client_auth_cert(
            vec![CertificateDer::from(cert.to_vec())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_vec())),
        )?,
        None => builder.with_no_client_auth(),
    };
    tls.alpn_protocols = vec![prism_proto::rdv::ALPN.to_vec()];
    let mut cfg = quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?));
    let mut t = quinn::TransportConfig::default();
    // Frequent enough to keep home-router NAT mappings open.
    t.keep_alive_interval(Some(Duration::from_secs(10)));
    t.max_idle_timeout(Some(Duration::from_secs(40).try_into().expect("valid idle timeout")));
    t.stream_receive_window((16u32 * 1024 * 1024).into());
    t.receive_window((32u32 * 1024 * 1024).into());
    t.send_window(32 * 1024 * 1024);
    t.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    cfg.transport_config(Arc::new(t));
    Ok(cfg)
}

/// Accepts any (self-signed) certificate but still checks the handshake
/// signature, proving the peer owns the key whose fingerprint we bind into
/// password confirmation.
#[derive(Debug)]
struct PeerKeyVerifier(Arc<CryptoProvider>);

impl ServerCertVerifier for PeerKeyVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Fingerprint of the certificate the remote side presented.
pub fn peer_fingerprint(conn: &quinn::Connection) -> Result<[u8; 32]> {
    let identity = conn.peer_identity().ok_or_else(|| anyhow!("peer presented no certificate"))?;
    let certs = identity
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| anyhow!("unexpected peer identity type"))?;
    let first = certs.first().ok_or_else(|| anyhow!("empty certificate chain"))?;
    Ok(fingerprint(first.as_ref()))
}

pub struct SpakeState(Spake2<Ed25519Group>);

/// Starts SPAKE2 for a password slot: slot 0 (one-time password) ignores
/// case and surrounding spaces; other slots (permanent password) only trim.
pub fn spake_start_slot(password: &str, slot: usize) -> (SpakeState, Vec<u8>) {
    if slot == 0 {
        spake_start(password)
    } else {
        start_normalized(password.trim())
    }
}

pub fn spake_start(password: &str) -> (SpakeState, Vec<u8>) {
    start_normalized(&password.trim().to_lowercase())
}

fn start_normalized(normalized: &str) -> (SpakeState, Vec<u8>) {
    let (state, msg) = Spake2::<Ed25519Group>::start_symmetric(&Password::new(normalized.as_bytes()), &Identity::new(SPAKE_ID));
    (SpakeState(state), msg)
}

pub fn spake_finish(state: SpakeState, peer_msg: &[u8]) -> Option<Vec<u8>> {
    state.0.finish(peer_msg).ok()
}

fn confirm_mac(key: &[u8], role: &[u8], host_fp: &[u8; 32]) -> HmacSha256 {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(b"prism-confirm/v1/");
    mac.update(role);
    mac.update(host_fp);
    mac
}

pub fn confirm(key: &[u8], role: &[u8], host_fp: &[u8; 32]) -> Vec<u8> {
    confirm_mac(key, role, host_fp).finalize().into_bytes().to_vec()
}

/// Constant-time check of a confirmation tag.
pub fn verify_confirm(key: &[u8], role: &[u8], host_fp: &[u8; 32], tag: &[u8]) -> bool {
    confirm_mac(key, role, host_fp).verify_slice(tag).is_ok()
}

pub const ROLE_VIEWER: &[u8] = b"viewer";
pub const ROLE_HOST: &[u8] = b"host";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spake_roundtrip_and_mismatch() {
        let fp = [7u8; 32];
        let (h, hm) = spake_start("abcd2345");
        let (v, vm) = spake_start(" ABCD2345 ");
        let hk = spake_finish(h, &vm).unwrap();
        let vk = spake_finish(v, &hm).unwrap();
        assert_eq!(hk, vk);
        let tag = confirm(&vk, ROLE_VIEWER, &fp);
        assert!(verify_confirm(&hk, ROLE_VIEWER, &fp, &tag));
        assert!(!verify_confirm(&hk, ROLE_VIEWER, &[8u8; 32], &tag));

        let (h2, hm2) = spake_start("right-one");
        let (v2, vm2) = spake_start("wrong-one");
        let hk2 = spake_finish(h2, &vm2).unwrap();
        let vk2 = spake_finish(v2, &hm2).unwrap();
        assert_ne!(hk2, vk2);
    }
}
