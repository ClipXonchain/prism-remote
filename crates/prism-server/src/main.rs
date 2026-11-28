//! Prism connection server binary.
//!
//! Usage: `prism-server [--listen 0.0.0.0:47801] [--data ./prism-server-data]`

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use prism_proto::rdv;
use prism_server::Server;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,quinn=warn".into()))
        .init();

    let mut listen: SocketAddr = SocketAddr::from(([0, 0, 0, 0], rdv::DEFAULT_PORT));
    let mut data = PathBuf::from("prism-server-data");
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--listen" => listen = args.next().context("--listen needs an address")?.parse().context("bad --listen address")?,
            "--data" => data = PathBuf::from(args.next().context("--data needs a directory")?),
            "-h" | "--help" => {
                println!("prism-server [--listen 0.0.0.0:{}] [--data ./prism-server-data]", rdv::DEFAULT_PORT);
                return Ok(());
            }
            other => bail!("unknown argument {other}"),
        }
    }
    let server = Server::start(listen, data).await?;
    tracing::info!("Prism connection server listening on udp/{} (fingerprint {}…)", server.addr, &server.fingerprint[..16]);
    tokio::signal::ctrl_c().await?;
    server.stop();
    Ok(())
}
