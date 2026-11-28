//! Length-prefixed message framing on QUIC streams.

use anyhow::{bail, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;

use prism_proto::{decode, encode, MAX_CONTROL_MSG};

pub async fn write_msg<T: Serialize>(send: &mut quinn::SendStream, msg: &T) -> Result<()> {
    let body = encode(msg)?;
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&body);
    send.write_all(&frame).await?;
    Ok(())
}

pub async fn read_msg<T: DeserializeOwned>(recv: &mut quinn::RecvStream) -> Result<T> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_CONTROL_MSG {
        bail!("control message too large ({len} bytes)");
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await?;
    decode::<T>(&buf)
}
