# Architecture

Prism is a Cargo workspace: four library crates, a connection server, and a Tauri desktop app.

```
crates/
  prism-proto      wire protocol: control messages (postcard), video frame header, connection-server messages
  prism-platform   screen capture, input injection, key mapping, clipboard, power and permissions
  prism-codec      RGBA → I420 colour conversion and the H.264 encoder
  prism-core       QUIC endpoints, TLS + SPAKE2, host and viewer sessions, LAN discovery, tunnels, config
  prism-server     connection server: rendezvous and encrypted-traffic relay
app/               Tauri 2 desktop app: Rust shell + plain HTML/CSS/JS UI in app/ui (no bundler)
deploy/            Dockerfile and systemd unit for prism-server
```

## The video pipeline

```mermaid
flowchart LR
    A[Capture<br/>DXGI Desktop Duplication<br/>ScreenCaptureKit] -->|RGBA| B[Convert<br/>RGBA → I420, BT.709<br/>parallel bands]
    B --> C[Encode<br/>OpenH264, baseline<br/>screen-content mode]
    C -->|1-slot channel| D[QUIC video stream]
    D --> E[Viewer bridge<br/>loopback WebSocket]
    E --> F[Decode<br/>WebCodecs VideoDecoder<br/>GPU]
    F --> G[Canvas]
```

- **Change-driven capture.** DXGI and ScreenCaptureKit only deliver a frame when the screen changes, so an idle desktop costs almost nothing.
- **Backpressure before the encoder.** The encoder hands frames to the network through a one-slot channel. When the network is busy, the next frame waits there, and newer captures replace it. Frames are dropped *before* encoding, so delay stays around one frame instead of building a queue.
- **On-demand keyframes.** There are no B-frames and the keyframe interval is long. The viewer asks for a keyframe when it joins, when the format changes, or when its decoder falls behind, and then it skips straight to that keyframe.
- **Rust only forwards bytes on the viewer.** Compressed frames go from QUIC to a token-protected loopback WebSocket, and the window decodes them on the GPU with WebCodecs (hardware H.264 in WebView2 and WKWebView).

## The session protocol

Each session is a single QUIC connection (TLS 1.3, ALPN `prism/1`, BBR congestion control) with two streams:

| Stream | Direction | Carries |
|---|---|---|
| Control | bidirectional, opened by the viewer | Hello, SPAKE2 authentication, settings, input events, clipboard, keyframe requests, notices |
| Video | unidirectional, opened by the host | `VideoHeader` (24 bytes) + an H.264 Annex-B access unit, repeated |

Input and video travel on separate streams, so a large keyframe never delays a click.

### Authentication

```mermaid
sequenceDiagram
    participant V as Viewer
    participant H as Host
    V->>H: Hello (version, OS, name)
    H-->>V: Hello (version, OS, name, ID, MAC)
    V->>H: SPAKE2 message × 2 (one-time slot, permanent slot)
    H-->>V: SPAKE2 message × 2
    V->>H: HMAC proof per slot (bound to the host's certificate fingerprint)
    Note over H: Find the slot that matches.<br/>One-time password? Ask the person at the host.
    H-->>V: HMAC proof (host knows the password too)
    H-->>V: AuthResult ok
```

- The viewer doesn't know which password the person typed, so it runs one SPAKE2 exchange per slot. An unset permanent slot uses a random secret, so it never matches and the viewer can't tell whether unattended access is configured.
- Each proof includes the host certificate's SHA-256 fingerprint, which defeats a man-in-the-middle with a different key.

## Connecting over the internet

```mermaid
flowchart TB
    H[Host] -- "register ID (client certificate)<br/>same UDP socket as the listener" --> S[prism-server]
    V[Viewer] -- "lookup ID" --> S
    S -- "punch request" --> H
    V <-. "direct QUIC (hole punched)" .-> H
    V -- "relay stream" --> S -- "relay stream" --> H
```

- The host registers from the **same UDP socket** it accepts viewers on. The server sees its public address, and the keep-alive holds its NAT mapping open.
- For **relayed** sessions, both sides run a normal Prism QUIC endpoint on a virtual socket (`prism_core::tunnel::TunnelSocket`) whose packets travel inside a stream to the server. The server splices the two streams together, so the inner session keeps its own TLS and SPAKE2, and the server only ever forwards ciphertext.

## Input

The viewer sends W3C `KeyboardEvent.code` values (physical keys) and normalised mouse coordinates. The host maps them as follows:

| | Windows | macOS |
|---|---|---|
| Keys | Scan codes via `SendInput` (layout-independent) | `kVK_*` codes via `CGEvent` |
| Mouse | Absolute coordinates across the virtual desktop | Global display coordinates, with click counts for double-click |
| Blocked input | Detected when `SendInput` refuses it, and reported to the viewer | Accessibility permission checked, and reported to the viewer |

A held-key tracker releases everything when a session ends, so a dropped connection never leaves a stuck modifier key.

## The desktop app

- **Tauri 2** with a frameless window and an in-app title bar on Windows, and an overlay title bar with native traffic lights on macOS.
- The UI is plain HTML, CSS and JavaScript in `app/ui` with no build step. Open `app/ui/index.html` through any static server to work on the design with built-in demo data.
- `prism-core` reports state to the UI through a broadcast channel of `CoreEvent`s.
