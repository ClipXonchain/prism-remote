# Prism

A free, open-source remote desktop for **Windows ⇄ macOS**, written in Rust for low latency.

- **Fast path end to end:** native screen capture (DXGI Desktop Duplication / ScreenCaptureKit), H.264 encoding (OpenH264 with SIMD), QUIC transport with BBR congestion control, and GPU decoding in the viewer through WebCodecs.
- **Feels native across platforms:** Ctrl ⇄ ⌘ swap between Windows and Mac, physical-key mapping (your partner's keyboard layout decides the character), double-click and drag on macOS, two-way text clipboard sync.
- **Secure by default:** TLS 1.3 on every connection, and passwords checked with SPAKE2, so a password never crosses the network and a captured handshake can't be brute-forced offline. One-time passwords rotate after each session, and the person at the computer approves each one-time-password session.
- **Polished desktop app:** in-app title bar, light and dark themes, LAN discovery, a live session banner with *Block control* and *End session*, a tray icon so the device stays reachable, and a session log.

## Measured on a Windows 11 PC (2560×1440 → 1080p, release build)

| Stage | Time |
|---|---|
| Colour conversion, RGBA → I420 (parallel) | 3.7 ms / frame |
| H.264 encode (OpenH264 + NASM SIMD, screen-content mode) | 7.1 ms / frame |
| Hardware decode in the viewer (WebCodecs) | ≈ 1 ms / frame |
| Password authentication (SPAKE2 + TLS 1.3) | ≈ 5 ms on LAN |
| Frame rate, idle desktop to busy desktop | 50–60 fps (lower while a game is using the CPU) |

## Features

**Host (being controlled)**
- One-time password, plus an optional permanent password for unattended access
- An approval prompt with a 30-second timeout for one-time-password sessions (*Ask before someone connects*)
- A live session banner with **Block control** (view-only) and **End session**
- Lock-out after 5 wrong passwords from one address (60 s)
- Tray icon: closing the window keeps the device reachable
- mDNS/Bonjour discovery: nearby devices show up by name and ID

**Viewer (controlling)**
- Connect by 9-digit ID (same network), IP address or hostname
- Speed / Balanced / Sharp quality and 30 / 60 / 120 fps, changeable during a session
- Multi-monitor picker; fit to window or 1:1 actual size; full screen with keyboard lock
- Copy a screenshot of the remote screen, and send Task Manager / Force Quit
- Live latency, fps, bitrate and decode-time readouts
- Recent connections with one-click reconnect

## Architecture

```
crates/
  prism-proto     wire protocol: control messages (postcard) + 24-byte video frame header
  prism-platform  capture (xcap: DXGI / ScreenCaptureKit), input injection (SendInput / CGEvent),
                  key mapping, clipboard, macOS permission checks
  prism-codec     RGBA→I420 (parallel, BT.709) + OpenH264 encoder tuned for screen content
  prism-core      QUIC endpoint, TLS + SPAKE2, host & viewer sessions, mDNS discovery, config
app/              Tauri 2 desktop app (Rust shell + HTML/CSS/JS UI in app/ui, no bundler)
```

A session is one QUIC connection:
- a **control stream** (bidirectional) carries the handshake, authentication, input and clipboard;
- a **video stream** (unidirectional) carries `VideoHeader` + Annex-B access units.

Input and video run on separate streams, so a large keyframe never delays a click.

Under congestion, the host drops frames *before* encoding. The encoder waits on a one-slot channel, so latency stays at about one frame instead of building a queue.

The viewer's Rust side only forwards bytes. It bridges QUIC to the session window over a loopback WebSocket protected by a token, and the window decodes with `VideoDecoder` on the GPU.

## Building

Install for all platforms:
- Rust (stable) — https://rustup.rs
- **NASM** — OpenH264's SIMD code needs it. Without it encoding is about 6× slower.

On Windows, also install:
- Visual Studio 2022 Build Tools with the "Desktop development with C++" workload
- NASM: `winget install NASM.NASM`
- WebView2, which ships with Windows 10 and 11

On macOS (12.3 or later), also install:
- Xcode Command Line Tools: `xcode-select --install`
- NASM: `brew install nasm`

Run Prism:

```sh
cargo run --release -p prism-app
```

Run the tests:

```sh
cargo test --workspace
cargo test -p prism-core --test loopback -- --ignored --nocapture   # real capture → QUIC → viewer
cargo test --release -p prism-codec --test bench -- --ignored --nocapture
```

Build installers (`.msi`/`.exe` on Windows, `.dmg` on macOS):

```sh
cargo install tauri-cli --version "^2" --locked
cd app && cargo tauri build
```

GitHub Actions (`.github/workflows/build.yml`) builds and tests on Windows x64, macOS arm64 and macOS x64, and uploads the installers.

## Sleep and wake

A sleeping computer has its network switched off, so no remote-desktop app can reach it without help. Prism handles this in three layers:

1. **Stays awake while it's reachable.** With *Keep this device awake* on (the default), the host blocks idle sleep while it accepts connections. On Windows this uses `SetThreadExecutionState`; on macOS, `caffeinate` tied to Prism's process.
2. **Screen on during a session.** When a session starts, a sleeping display is woken, and it's kept on until the session ends, so the viewer never sees a black screen.
3. **Wakes devices that already went to sleep.** Hosts share their network card's MAC address in the handshake and over mDNS. If a device you've connected to before doesn't answer, the viewer broadcasts a Wake-on-LAN magic packet and keeps retrying for 45 seconds. Recent devices also have a **Wake** button.

For step 3, allow wake-up on the host:
- **Windows:** Device Manager → your network adapter → Power Management → *Allow this device to wake the computer*. Enable Wake-on-LAN in the BIOS/UEFI if it's off.
- **macOS:** System Settings → Battery (laptops) or Energy (desktops) → Options → *Wake for network access*.

Limits: Wake-on-LAN works on the local network, and Ethernet is the most reliable. Many laptops on Wi‑Fi can't be woken, and a closed MacBook lid sleeps unless it's on power with an external display.

## Platform notes

- **macOS** asks for **Screen Recording** and **Accessibility** access the first time this Mac is controlled. *Settings → Permissions* opens the right pages. Unsigned builds lose these grants when the binary changes, so sign release builds with a Developer ID.
- **Windows** asks once to allow Prism through the firewall (UDP 47800). Windows doesn't let a normal app inject input into elevated windows (UAC prompts, apps run as administrator) or into the lock screen. Doing that needs a system service, which is on the roadmap.
- **Over the internet:** forward UDP 47800 to the host, or use a VPN such as Tailscale or WireGuard and connect by IP. A rendezvous/relay server for NAT traversal is on the roadmap.
- **H.264 licensing:** OpenH264 is built from source (BSD-2-Clause). Cisco's royalty coverage applies only to Cisco's own prebuilt binaries. If you distribute builds, check your obligations, or switch to OS hardware encoders, which are licensed with the OS.

## Roadmap

- Hardware encoding (Media Foundation / NVENC / Quick Sync on Windows, VideoToolbox on macOS) for single-digit-millisecond encode and lower CPU use
- Rendezvous and relay server, plus UDP hole punching, so you can connect by ID across the internet
- Windows service mode for the lock screen and UAC prompts
- Audio, file transfer, and an onscreen chat/annotation layer
- Linux host and viewer

## License

MIT — see [LICENSE](LICENSE).
