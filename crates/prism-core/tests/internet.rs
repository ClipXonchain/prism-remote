//! Connect by ID through the connection server: direct (hole-punched) and
//! relayed paths. Captures the real screen, so it's ignored by default:
//! `cargo test -p prism-core --test internet -- --ignored --nocapture`

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use prism_core::{Host, Store, Viewers};
use prism_proto::StreamSettings;
use prism_server::Server;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

fn store(tag: &str, port: u16, server: &str) -> Arc<Store> {
    let dir = std::env::temp_dir().join(format!("prism-net-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = Store::open(dir).unwrap();
    s.update_settings(|s| {
        s.port = port;
        s.sync_clipboard = false;
        s.ask_before_accept = false;
        s.relay_server = Some(server.to_string());
    })
    .unwrap();
    Arc::new(s)
}

async fn first_keyframe(ws_url: &str) -> (u16, u16) {
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_url).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_secs(10), ws.next()).await else { break };
        if let Message::Binary(b) = msg {
            if b[1] & 1 == 1 {
                return (u16::from_le_bytes([b[2], b[3]]), u16::from_le_bytes([b[4], b[5]]));
            }
        }
    }
    panic!("no keyframe received");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn connect_by_id_direct_and_relay() {
    let data = std::env::temp_dir().join(format!("prism-net-server-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let server = Server::start("127.0.0.1:0".parse().unwrap(), data).await.unwrap();
    let server_addr = server.addr.to_string();
    println!("server on {server_addr}");

    let (events, _) = broadcast::channel(64);
    let host_store = store("host", 47_931, &server_addr);
    let host = Host::new(host_store.clone(), events.clone());
    host.start().unwrap();
    // Wait until the host is registered.
    let deadline = Instant::now() + Duration::from_secs(10);
    while host.status().internet.state != "online" {
        assert!(Instant::now() < deadline, "host never registered: {:?}", host.status().internet);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!("host online as {:?}", host.status().internet.public_addr);

    let viewers = Viewers::new(store("viewer", 0, &server_addr), None, events.clone());
    let id = host_store.device_id();

    // Unknown ID: clear message from the server.
    let err = viewers.connect("999999999", "x", StreamSettings::default()).await.unwrap_err();
    assert!(format!("{err:#}").contains("isn't online"), "{err:#}");

    // 1) Direct path (hole punching is trivial on loopback).
    let t0 = Instant::now();
    let info = viewers.connect(&id, &host.otp(), StreamSettings::default()).await.unwrap();
    assert_eq!(info.route, "direct");
    let (w, h) = first_keyframe(&info.ws_url).await;
    println!("direct: authenticated + first keyframe {w}x{h} in {:?}", t0.elapsed());
    host.kick();
    tokio::time::sleep(Duration::from_secs(1)).await;

    // 2) Forced relay: the session runs inside a tunnel through the server.
    std::env::set_var("PRISM_FORCE_RELAY", "1");
    let t0 = Instant::now();
    let info = viewers.connect(&id, &host.otp(), StreamSettings::default()).await.unwrap();
    std::env::remove_var("PRISM_FORCE_RELAY");
    assert_eq!(info.route, "relay");
    assert!(info.address.contains("via relay"));
    let (w, h) = first_keyframe(&info.ws_url).await;
    println!("relay: authenticated + first keyframe {w}x{h} in {:?}", t0.elapsed());

    // Wrong password through the relay is still rejected end to end.
    host.kick();
    tokio::time::sleep(Duration::from_secs(1)).await;
    std::env::set_var("PRISM_FORCE_RELAY", "1");
    let err = viewers.connect(&id, "wrongpass", StreamSettings::default()).await.unwrap_err();
    std::env::remove_var("PRISM_FORCE_RELAY");
    assert!(format!("{err:#}").contains("Wrong password"), "{err:#}");
    println!("relay: wrong password rejected");

    host.stop();
    server.stop();
}
