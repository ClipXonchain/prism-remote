//! A virtual UDP socket that carries QUIC packets over reliable streams.
//!
//! Used for relayed sessions: the viewer and host each run a normal Prism
//! QUIC endpoint on top of a [`TunnelSocket`], whose packets travel through a
//! stream on their connection to the connection server. The server splices
//! the two streams together, so the inner session keeps its own end-to-end
//! TLS and the server only moves ciphertext.
//!
//! Inside a stream each packet is framed as `[len: u16 LE][packet]`.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::io::{self, IoSliceMut};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use parking_lot::Mutex;
use quinn::udp::{RecvMeta, Transmit};
use quinn::{AsyncUdpSocket, UdpPoller};
use tokio::sync::mpsc;

/// Packets queued for delivery to the inner endpoint (bounded to keep memory in check).
const INBOX_LIMIT: usize = 4096;

pub struct TunnelSocket {
    local: SocketAddr,
    inbox: Mutex<VecDeque<(SocketAddr, Vec<u8>)>>,
    waker: Mutex<Option<Waker>>,
    routes: Mutex<HashMap<SocketAddr, mpsc::UnboundedSender<Vec<u8>>>>,
}

impl fmt::Debug for TunnelSocket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TunnelSocket").field("local", &self.local).finish()
    }
}

impl TunnelSocket {
    pub fn new(local: SocketAddr) -> Arc<Self> {
        Arc::new(Self { local, inbox: Mutex::new(VecDeque::new()), waker: Mutex::new(None), routes: Mutex::new(HashMap::new()) })
    }

    /// Connects a stream pair: packets the endpoint sends to `peer` go out on
    /// `send`, and packets read from `recv` arrive as if sent by `peer`.
    pub fn add_route(self: &Arc<Self>, peer: SocketAddr, mut send: quinn::SendStream, mut recv: quinn::RecvStream) {
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        self.routes.lock().insert(peer, tx);

        tokio::spawn(async move {
            let mut frame = Vec::with_capacity(2048);
            while let Some(pkt) = rx.recv().await {
                frame.clear();
                frame.extend_from_slice(&(pkt.len() as u16).to_le_bytes());
                frame.extend_from_slice(&pkt);
                // Coalesce whatever else is already queued into one write.
                while let Ok(more) = rx.try_recv() {
                    frame.extend_from_slice(&(more.len() as u16).to_le_bytes());
                    frame.extend_from_slice(&more);
                    if frame.len() > 64 * 1024 {
                        break;
                    }
                }
                if send.write_all(&frame).await.is_err() {
                    break;
                }
            }
            let _ = send.finish();
        });

        let me = self.clone();
        tokio::spawn(async move {
            let mut len = [0u8; 2];
            loop {
                if recv.read_exact(&mut len).await.is_err() {
                    break;
                }
                let n = u16::from_le_bytes(len) as usize;
                let mut pkt = vec![0u8; n];
                if recv.read_exact(&mut pkt).await.is_err() {
                    break;
                }
                me.deliver(peer, pkt);
            }
            me.routes.lock().remove(&peer);
        });
    }

    pub fn remove_route(&self, peer: &SocketAddr) {
        self.routes.lock().remove(peer);
    }

    fn deliver(&self, from: SocketAddr, pkt: Vec<u8>) {
        {
            let mut inbox = self.inbox.lock();
            if inbox.len() >= INBOX_LIMIT {
                return; // behave like a full socket buffer: drop
            }
            inbox.push_back((from, pkt));
        }
        if let Some(w) = self.waker.lock().take() {
            w.wake();
        }
    }
}

#[derive(Debug)]
struct AlwaysWritable;

impl UdpPoller for AlwaysWritable {
    fn poll_writable(self: Pin<&mut Self>, _cx: &mut Context) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

impl AsyncUdpSocket for TunnelSocket {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        Box::pin(AlwaysWritable)
    }

    fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
        let routes = self.routes.lock();
        let Some(tx) = routes.get(&transmit.destination) else {
            return Ok(()); // unknown destination: drop like UDP would
        };
        match transmit.segment_size {
            Some(seg) if seg > 0 && seg < transmit.contents.len() => {
                for chunk in transmit.contents.chunks(seg) {
                    let _ = tx.send(chunk.to_vec());
                }
            }
            _ => {
                let _ = tx.send(transmit.contents.to_vec());
            }
        }
        Ok(())
    }

    // RecvMeta is #[non_exhaustive], so it can't be built with a struct literal.
    #[allow(clippy::field_reassign_with_default)]
    fn poll_recv(&self, cx: &mut Context, bufs: &mut [IoSliceMut<'_>], meta: &mut [RecvMeta]) -> Poll<io::Result<usize>> {
        let mut inbox = self.inbox.lock();
        if inbox.is_empty() {
            *self.waker.lock() = Some(cx.waker().clone());
            // Re-check: a packet may have arrived between the check and storing the waker.
            if inbox.is_empty() {
                return Poll::Pending;
            }
        }
        let mut n = 0;
        while n < bufs.len() && n < meta.len() {
            let Some((from, pkt)) = inbox.pop_front() else { break };
            let len = pkt.len().min(bufs[n].len());
            bufs[n][..len].copy_from_slice(&pkt[..len]);
            let mut m = RecvMeta::default();
            m.addr = from;
            m.len = len;
            m.stride = len;
            meta[n] = m;
            n += 1;
        }
        Poll::Ready(Ok(n))
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.local)
    }

    fn max_transmit_segments(&self) -> usize {
        1
    }

    fn may_fragment(&self) -> bool {
        // Keeps the inner endpoint at the 1200-byte minimum MTU (no path MTU
        // discovery through the tunnel).
        true
    }
}

/// Creates a QUIC endpoint that runs over a [`TunnelSocket`].
pub fn endpoint(socket: Arc<TunnelSocket>, server: Option<quinn::ServerConfig>) -> io::Result<quinn::Endpoint> {
    quinn::Endpoint::new_with_abstract_socket(quinn::EndpointConfig::default(), server, socket, Arc::new(quinn::TokioRuntime))
}
