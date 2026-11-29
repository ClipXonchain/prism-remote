//! End-to-end: host + viewer in one process over 127.0.0.1.
//! Needs a real desktop session (it captures the screen), so it's ignored by
//! default. Run with `cargo test -p prism-core --test loopback -- --ignored --nocapture`.

use std::time::{Duration, Instant};

use futures_util::StreamExt;
use prism_core::transfer::Transfer;
use prism_core::{CoreEvent, Host, Store, Viewers};
use prism_proto::StreamSettings;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

fn temp_store(tag: &str, port: u16) -> std::sync::Arc<Store> {
    let dir = std::env::temp_dir().join(format!("prism-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store::open(dir).unwrap();
    store
        .update_settings(|s| {
            s.port = port;
            s.sync_clipboard = false;
            s.ask_before_accept = false;
        })
        .unwrap();
    std::sync::Arc::new(store)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn stream_reaches_viewer() {
    let _ = tracing_subscriber_init();
    let port = 47_913;
    let (events, _) = broadcast::channel(64);
    let host_store = temp_store("host", port);
    let host = Host::new(host_store.clone(), events.clone());
    host.start().unwrap();

    let viewer_store = temp_store("viewer", 0);
    let viewers = Viewers::new(viewer_store.clone(), None, events.clone());

    // Wrong password is rejected, with attempts left in the message.
    let err = viewers.connect(&format!("127.0.0.1:{port}"), "wrongpass", StreamSettings::default()).await.unwrap_err();
    assert!(format!("{err:#}").contains("Wrong password"), "{err:#}");
    assert!(format!("{err:#}").contains("4 attempts left"), "{err:#}");

    // Permanent (unattended) password works and is case-sensitive.
    host_store.update_settings(|s| s.permanent_password = Some("Unattended-Pass9".into())).unwrap();
    let ok = viewers.connect(&format!("127.0.0.1:{port}"), "Unattended-Pass9", StreamSettings::default()).await;
    assert!(ok.is_ok(), "permanent password should work: {:?}", ok.err());
    let active = host.status().active.expect("session should be active");
    assert!(active.unattended, "session should be marked unattended");
    host.kick();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let wrong_case = viewers.connect(&format!("127.0.0.1:{port}"), "unattended-pass9", StreamSettings::default()).await;
    assert!(wrong_case.is_err(), "permanent password must be case-sensitive");
    println!("permanent password: ok (and case-sensitive)");

    // Trusted devices: the successful login remembered the host's identity;
    // a different identity under the same ID is refused before any password check.
    let id = host_store.device_id();
    let real_fp = viewer_store.known_host(&id).expect("host identity remembered after login");
    viewer_store.remember_host(&id, &"00".repeat(32));
    let changed = viewers.connect(&format!("127.0.0.1:{port}"), "Unattended-Pass9", StreamSettings::default()).await.unwrap_err();
    assert!(format!("{changed:#}").starts_with(&format!("IDENTITY_CHANGED|{id}|{real_fp}|")), "{changed:#}");
    viewer_store.remember_host(&id, &real_fp);
    println!("trusted devices: changed identity refused");

    // Right password streams video.
    let t0 = Instant::now();
    let info = viewers.connect(&format!("127.0.0.1:{port}"), &host.otp(), StreamSettings::default()).await.unwrap();
    println!("authenticated in {:?}; peer {} ({}) fp {}", t0.elapsed(), info.peer_name, info.peer_os, &info.host_fingerprint[..16]);
    assert!(!info.displays.is_empty());

    let (mut ws, _) = tokio_tungstenite::connect_async(&info.ws_url).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut got_key = false;
    let mut frames = 0;
    while Instant::now() < deadline && frames < 5 {
        let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_secs(5), ws.next()).await else { break };
        match msg {
            Message::Binary(b) => {
                assert_eq!(b[0], 1);
                let key = b[1] & 1 == 1;
                let w = u16::from_le_bytes([b[2], b[3]]);
                let h = u16::from_le_bytes([b[4], b[5]]);
                if frames == 0 {
                    println!("first frame after {:?}: {}x{} key={} {} bytes", t0.elapsed(), w, h, key, b.len() - 14);
                    assert!(key, "first frame must be a keyframe");
                    // SPS NAL in the keyframe.
                    assert!(b[14..].windows(5).any(|w| w[..4] == [0, 0, 0, 1] && w[4] & 0x1f == 7));
                }
                got_key |= key;
                frames += 1;
            }
            Message::Text(t) => println!("ui msg: {t}"),
            _ => {}
        }
    }
    assert!(got_key, "no keyframe received");
    println!("received {frames} frame(s)");

    // Files both ways, and refused while the host has blocked control.
    let downloads = std::env::temp_dir().join(format!("prism-test-downloads-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&downloads);
    std::env::set_var("PRISM_DOWNLOAD_DIR", &downloads);
    let src = std::env::temp_dir().join(format!("prism-test-src-{}", std::process::id()));
    std::fs::create_dir_all(&src).unwrap();
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
    std::fs::write(src.join("to-host.bin"), &big).unwrap();
    std::fs::write(src.join("to-viewer.txt"), b"hello viewer").unwrap();
    let mut rx = events.subscribe();
    let t1 = Instant::now();
    viewers.send_files(info.session_id, vec![src.join("to-host.bin")]).unwrap();
    let sent = wait_transfer(&mut rx, "to-host.bin", false).await;
    assert!(sent.error.is_none(), "{:?}", sent.error);
    println!("sent 3 MB to host in {:?}", t1.elapsed());
    host.send_files(vec![src.join("to-viewer.txt")]).unwrap();
    assert!(wait_transfer(&mut rx, "to-viewer.txt", false).await.error.is_none());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(std::fs::read(downloads.join("to-host.bin")).unwrap(), big);
    assert_eq!(std::fs::read(downloads.join("to-viewer.txt")).unwrap(), b"hello viewer");
    // Same name again gets a new name instead of overwriting.
    viewers.send_files(info.session_id, vec![src.join("to-viewer.txt")]).unwrap();
    assert!(wait_transfer(&mut rx, "to-viewer.txt", false).await.error.is_none());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(downloads.join("to-viewer (1).txt").exists());
    host.set_input_blocked(true);
    viewers.send_files(info.session_id, vec![src.join("to-host.bin")]).unwrap();
    let refused = wait_transfer(&mut rx, "to-host.bin", false).await;
    assert!(refused.error.as_deref().unwrap_or("").contains("blocked"), "{:?}", refused.error);
    host.set_input_blocked(false);
    assert!(!std::fs::read_dir(&downloads).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".part")));
    println!("file transfer: both ways, no overwrite, refused while blocked");
    let _ = std::fs::remove_dir_all(&downloads);
    let _ = std::fs::remove_dir_all(&src);

    // Wrong-password attempts above must not have locked us out, and the
    // session slot is exclusive while this one runs.
    let busy = viewers.connect(&format!("127.0.0.1:{port}"), &host.otp(), StreamSettings::default()).await;
    assert!(busy.is_err());

    drop(ws);
    tokio::time::sleep(Duration::from_millis(500)).await;
    host.stop();
}

/// Waits for the finished transfer of `name` in the given direction.
async fn wait_transfer(rx: &mut broadcast::Receiver<CoreEvent>, name: &str, incoming: bool) -> Transfer {
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(20), rx.recv()).await.expect("transfer timed out").unwrap();
        if let CoreEvent::Transfer(t) = ev {
            if t.done && t.incoming == incoming && t.name == name {
                return t;
            }
        }
    }
}

fn tracing_subscriber_init() -> Option<()> {
    None
}
