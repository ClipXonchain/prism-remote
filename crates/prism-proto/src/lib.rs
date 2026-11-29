//! Prism wire protocol.
//!
//! A Prism session runs over a single QUIC connection:
//!
//! * **Control stream** (bidirectional, opened by the viewer): length-prefixed
//!   [`postcard`] messages — handshake, authentication, input and clipboard.
//! * **Video stream** (unidirectional, opened by the host after auth): a
//!   sequence of [`VideoHeader`] + H.264 Annex-B access units.
//!
//! Keeping input on its own stream means a large keyframe never delays a
//! click or keystroke (no head-of-line blocking between the two).

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u16 = 2;
/// Password slots checked in every handshake: 0 = one-time password
/// (case-insensitive), 1 = permanent password (case-sensitive). The viewer
/// doesn't know which one the person typed, so it runs SPAKE2 for each slot.
pub const AUTH_SLOTS: usize = 2;
/// ALPN identifier negotiated during the QUIC/TLS handshake.
pub const ALPN: &[u8] = b"prism/1";
/// Default UDP port the host listens on.
pub const DEFAULT_PORT: u16 = 47_800;
/// mDNS service type used for LAN discovery.
pub const MDNS_SERVICE: &str = "_prism-rd._udp.local.";
/// Upper bound for a single control message, to bound memory use.
pub const MAX_CONTROL_MSG: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    Linux,
    Other,
}

impl Os {
    pub const fn current() -> Self {
        if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(target_os = "linux") {
            Os::Linux
        } else {
            Os::Other
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Os::Windows => "windows",
            Os::MacOs => "macos",
            Os::Linux => "linux",
            Os::Other => "other",
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    pub index: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// Picture/latency trade-off chosen by the viewer.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    /// Lowest latency: lower resolution cap and bitrate, fastest encoder preset.
    Speed,
    Balanced,
    /// Sharpest text: native resolution, higher bitrate.
    Sharp,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamSettings {
    pub display: u32,
    pub max_fps: u8,
    pub quality: Quality,
    /// Swap Ctrl and Cmd/Win so shortcuts feel native when the viewer and
    /// host run different operating systems.
    pub swap_ctrl_cmd: bool,
    /// When false the viewer can watch but its input is ignored.
    pub allow_input: bool,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self { display: 0, max_fps: 60, quality: Quality::Balanced, swap_ctrl_cmd: false, allow_input: true }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum InputEvent {
    /// Absolute position, normalised to `0.0..=1.0` over the streamed display.
    MouseMove {
        x: f32,
        y: f32,
    },
    MouseButton {
        button: MouseButton,
        down: bool,
    },
    /// Scroll delta in pixels; positive `dy` scrolls content down.
    Wheel {
        dx: f32,
        dy: f32,
    },
    /// `code` is a W3C `KeyboardEvent.code` value (physical key), e.g. `"KeyA"`.
    Key {
        code: String,
        down: bool,
    },
    /// Release every key and button the host believes is held.
    ReleaseAll,
    /// Open the host's task manager (Ctrl+Shift+Esc on Windows, the Force
    /// Quit window on macOS). A real Ctrl+Alt+Del needs a system service.
    TaskManager,
}

/// Messages sent from the viewer to the host on the control stream.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum ClientMsg {
    Hello {
        version: u16,
        os: Os,
        name: String,
    },
    /// One SPAKE2 message per password slot (see [`AUTH_SLOTS`]). The
    /// password itself never crosses the wire, and a recorded handshake
    /// can't be brute-forced offline.
    AuthSpake(Vec<Vec<u8>>),
    /// One HMAC per host SPAKE message, proving which key the viewer derived.
    AuthConfirm(Vec<Vec<u8>>),
    Settings(StreamSettings),
    Input(InputEvent),
    RequestKeyframe,
    Clipboard(String),
    Ping {
        t_us: u64,
    },
    Bye,
}

/// Messages sent from the host to the viewer on the control stream.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum HostMsg {
    /// `mac` lets the viewer wake this host with Wake-on-LAN later.
    Hello {
        version: u16,
        os: Os,
        name: String,
        id: String,
        mac: Option<String>,
    },
    /// One SPAKE2 message per password the host accepts (one-time and,
    /// optionally, a permanent password for unattended access).
    AuthSpake(Vec<Vec<u8>>),
    /// HMAC proving the host derived the matching key (mutual authentication).
    AuthConfirm(Vec<u8>),
    AuthResult {
        ok: bool,
        reason: Option<String>,
    },
    Displays(Vec<DisplayInfo>),
    VideoFormat {
        width: u32,
        height: u32,
        display: u32,
    },
    Clipboard(String),
    Pong {
        t_us: u64,
    },
    Notice(String),
    Bye {
        reason: String,
    },
}

pub fn encode<T: Serialize>(msg: &T) -> anyhow::Result<Vec<u8>> {
    Ok(postcard::to_stdvec(msg)?)
}

pub fn decode<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> anyhow::Result<T> {
    Ok(postcard::from_bytes(bytes)?)
}

/// Fixed 24-byte header that precedes every encoded video frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoHeader {
    pub seq: u32,
    pub flags: u8,
    pub width: u16,
    pub height: u16,
    /// Host capture timestamp in microseconds (host clock).
    pub capture_us: u64,
    pub len: u32,
}

impl VideoHeader {
    pub const SIZE: usize = 4 + 1 + 1 + 2 + 2 + 8 + 4 + 2;
    pub const FLAG_KEYFRAME: u8 = 0b0000_0001;
    pub const MAX_FRAME: u32 = 32 * 1024 * 1024;

    pub fn is_keyframe(&self) -> bool {
        self.flags & Self::FLAG_KEYFRAME != 0
    }

    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut b = [0u8; Self::SIZE];
        b[0..4].copy_from_slice(&self.seq.to_le_bytes());
        b[4] = self.flags;
        b[5] = 0; // reserved
        b[6..8].copy_from_slice(&self.width.to_le_bytes());
        b[8..10].copy_from_slice(&self.height.to_le_bytes());
        b[10..18].copy_from_slice(&self.capture_us.to_le_bytes());
        b[18..22].copy_from_slice(&self.len.to_le_bytes());
        // b[22..24] reserved
        b
    }

    pub fn from_bytes(b: &[u8; Self::SIZE]) -> Self {
        Self {
            seq: u32::from_le_bytes(b[0..4].try_into().unwrap()),
            flags: b[4],
            width: u16::from_le_bytes(b[6..8].try_into().unwrap()),
            height: u16::from_le_bytes(b[8..10].try_into().unwrap()),
            capture_us: u64::from_le_bytes(b[10..18].try_into().unwrap()),
            len: u32::from_le_bytes(b[18..22].try_into().unwrap()),
        }
    }
}

/// File transfer: each file travels on its own bidirectional stream, opened
/// by whichever side sends it, after the control stream. Sender writes a
/// length-prefixed [`file::Header`], then exactly `size` raw bytes; the
/// receiver answers with a [`file::Done`].
pub mod file {
    use serde::{Deserialize, Serialize};

    /// Refuse anything bigger, so a bad header can't promise endless data.
    pub const MAX_SIZE: u64 = 64 * 1024 * 1024 * 1024;

    #[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
    pub struct Header {
        pub name: String,
        pub size: u64,
    }

    #[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
    pub struct Done {
        pub ok: bool,
        /// Saved file name on success, or the reason it was refused.
        pub message: String,
    }
}

/// Messages for the connection server (rendezvous + relay), which lets a
/// viewer reach a host by ID across the internet.
///
/// * Hosts keep one QUIC connection to the server from the **same UDP socket**
///   they accept viewers on, so the server learns the host's public address
///   and keeps its NAT mapping open. Hosts present their device certificate:
///   the server binds each ID to the first certificate that registered it.
/// * A viewer looks an ID up; the server tells both sides each other's public
///   address so they can open a direct path (UDP hole punching).
/// * If no direct path works, the viewer opens a relay stream; the server
///   splices it to a stream on the host's connection. The Prism session runs
///   *inside* that tunnel with its own TLS, so the server only ever forwards
///   ciphertext and never sees passwords, video or input.
pub mod rdv {
    use std::net::SocketAddr;

    use serde::{Deserialize, Serialize};

    pub const ALPN: &[u8] = b"prism-rdv/1";
    pub const DEFAULT_PORT: u16 = 47_801;
    pub const VERSION: u16 = 1;

    #[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
    pub enum ClientMsg {
        /// From a host: announce this device ID (authenticated by the TLS client certificate).
        Register { version: u16, id: String, lan: Vec<SocketAddr> },
        /// From a viewer: find a host by ID.
        Lookup { version: u16, id: String },
        /// First message on a viewer's relay stream.
        RelayOpen { session: u64 },
    }

    #[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
    pub enum ServerMsg {
        Registered {
            public: SocketAddr,
        },
        Rejected {
            reason: String,
        },
        /// Answer to `Lookup`.
        Peer {
            session: u64,
            host_public: SocketAddr,
            host_lan: Vec<SocketAddr>,
            viewer_public: SocketAddr,
        },
        NotFound {
            reason: String,
        },
        /// To a host: a viewer is about to connect from this address; send
        /// packets toward it so the host's NAT lets the viewer in.
        Punch {
            session: u64,
            viewer_public: SocketAddr,
        },
        /// First message on a relay stream the server opens to a host.
        RelayIncoming {
            session: u64,
            viewer_public: SocketAddr,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_roundtrip() {
        let h = VideoHeader { seq: 7, flags: 1, width: 1920, height: 1080, capture_us: 123456789, len: 4242 };
        assert_eq!(VideoHeader::from_bytes(&h.to_bytes()), h);
        assert!(h.is_keyframe());
    }

    #[test]
    fn msg_roundtrip() {
        let m = ClientMsg::Input(InputEvent::Key { code: "KeyA".into(), down: true });
        let b = encode(&m).unwrap();
        assert_eq!(decode::<ClientMsg>(&b).unwrap(), m);
    }
}
