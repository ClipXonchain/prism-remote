//! Viewer input reaches the host's OS. Moves the real cursor (then restores
//! it), so it's ignored by default:
//! `cargo test -p prism-core --test input -- --ignored --nocapture`

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use prism_core::{Host, Store, Viewers};
use prism_proto::StreamSettings;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

#[cfg(windows)]
fn cursor() -> (i32, i32) {
    #[repr(C)]
    struct P {
        x: i32,
        y: i32,
    }
    extern "system" {
        fn GetCursorPos(p: *mut P) -> i32;
        fn SetProcessDPIAware() -> i32;
    }
    let mut p = P { x: 0, y: 0 };
    unsafe {
        SetProcessDPIAware();
        GetCursorPos(&mut p)
    };
    (p.x, p.y)
}

#[cfg(windows)]
fn set_cursor(x: i32, y: i32) {
    extern "system" {
        fn SetCursorPos(x: i32, y: i32) -> i32;
    }
    unsafe { SetCursorPos(x, y) };
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn viewer_input_moves_host_cursor() {
    let _ = tracing_subscriber::fmt().with_env_filter("prism_core=trace,prism_platform=trace").try_init();
    prism_core::platform_init();
    let port = 47_917;
    let mk = |tag: &str, port: u16| {
        let dir = std::env::temp_dir().join(format!("prism-input-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Store::open(dir).unwrap();
        s.update_settings(|s| {
            s.port = port;
            s.sync_clipboard = false;
        })
        .unwrap();
        std::sync::Arc::new(s)
    };
    let (events, mut rx) = broadcast::channel(64);
    let host = Host::new(mk("host", port), events.clone());
    host.start().unwrap();
    // Approve the one-time-password session like the person at the host would.
    let h2 = host.clone();
    tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if let prism_core::CoreEvent::IncomingRequest { request_id, .. } = ev {
                h2.respond(request_id, true);
            }
        }
    });
    let viewers = Viewers::new(mk("viewer", 0), None, events.clone());
    let info = viewers.connect(&format!("127.0.0.1:{port}"), &host.otp(), StreamSettings::default()).await.unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(&info.ws_url).await.unwrap();
    // Wait for the first frame so the session is fully up.
    loop {
        if let Some(Ok(Message::Binary(_))) = ws.next().await {
            break;
        }
    }
    let before = cursor();
    // If the OS refuses injection (anti-cheat / elevated window in front),
    // the viewer must be told instead of failing silently.
    let mut notices = Vec::new();
    let d = &info.displays[0];
    for (nx, ny) in [(0.05f32, 0.05f32), (0.97, 0.03)] {
        let msg = format!(r#"{{"t":"input","d":{{"MouseMove":{{"x":{nx},"y":{ny}}}}}}}"#);
        ws.send(Message::text(msg)).await.unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(400);
        while let Ok(Some(Ok(m))) = tokio::time::timeout_at(deadline, ws.next()).await {
            if let Message::Text(t) = m {
                if t.contains("\"notice\"") {
                    notices.push(t.to_string());
                }
            }
        }
        let (x, y) = cursor();
        if !notices.is_empty() {
            println!("host reported: {}", notices[0]);
            println!("input is blocked by the OS right now; the viewer was told why");
            set_cursor(before.0, before.1);
            host.stop();
            return;
        }
        let (ex, ey) = ((nx * (d.width - 1) as f32) as i32, (ny * (d.height - 1) as f32) as i32);
        println!("sent ({nx},{ny}) -> cursor ({x},{y}), expected about ({ex},{ey})");
        assert!((x - ex).abs() <= 2 && (y - ey).abs() <= 2, "cursor didn't move to the target");
    }
    set_cursor(before.0, before.1);
    host.stop();
}
