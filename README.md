<p align="center">
  <img src="docs/assets/banner.png" alt="Prism: fast, free and open-source remote desktop for Windows and macOS" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/ClipXonchain/prism-remote/releases/latest"><img src="https://img.shields.io/github/v/release/ClipXonchain/prism-remote?style=flat-square&color=5b49ff&label=release" alt="Latest release" /></a>
  <a href="https://github.com/ClipXonchain/prism-remote/actions/workflows/build.yml"><img src="https://img.shields.io/github/actions/workflow/status/ClipXonchain/prism-remote/build.yml?branch=main&style=flat-square&label=build" alt="Build status" /></a>
  <a href="https://github.com/ClipXonchain/prism-remote/releases"><img src="https://img.shields.io/github/downloads/ClipXonchain/prism-remote/total?style=flat-square&color=13a065" alt="Downloads" /></a>
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS-2b2d42?style=flat-square" alt="Platforms: Windows and macOS" />
  <img src="https://img.shields.io/badge/built%20with-Rust-b7410e?style=flat-square" alt="Built with Rust" />
  <a href="LICENSE"><img src="https://img.shields.io/github/license/ClipXonchain/prism-remote?style=flat-square&color=6b7280" alt="MIT license" /></a>
</p>

<p align="center">
  <a href="https://github.com/ClipXonchain/prism-remote/releases/latest"><img src="https://img.shields.io/badge/Download_for-Windows-5b49ff?style=for-the-badge" alt="Download for Windows" /></a>
  &nbsp;
  <a href="https://github.com/ClipXonchain/prism-remote/releases/latest"><img src="https://img.shields.io/badge/Download_for-macOS-15172c?style=for-the-badge" alt="Download for macOS" /></a>
</p>

<p align="center">
  <a href="https://clipxonchain.github.io/prism-remote/"><b>Website</b></a> ·
  <a href="#features">Features</a> ·
  <a href="#install">Install</a> ·
  <a href="docs/getting-started.md">Getting started</a> ·
  <a href="docs/connection-server.md">Connect from anywhere</a> ·
  <a href="docs/security.md">Security</a> ·
  <a href="docs/troubleshooting.md">Troubleshooting</a> ·
  <a href="docs/building.md">Build from source</a>
</p>

---

**Prism** lets you see and control another computer, Windows to Mac, Mac to Windows, or same to same, with very little delay. It's a single small app with no account, no subscription and no cloud you have to trust: connections are encrypted end to end, and the code is open for anyone to read.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/home-dark.png" />
  <img src="docs/assets/home-light.png" alt="Prism home screen: this device's ID and one-time password, a form to control another device, nearby devices, live session quality and unattended access" width="100%" />
</picture>

## Features

<table>
  <tr>
    <td width="33%" valign="top">
      <h3>Low latency</h3>
      Native screen capture (DXGI, ScreenCaptureKit), H.264 tuned for screen content, QUIC with BBR congestion control, and GPU decoding in the viewer. Frames are dropped <i>before</i> encoding under load, so delay never piles up.
    </td>
    <td width="33%" valign="top">
      <h3>Windows ⇄ macOS</h3>
      Ctrl and ⌘ swap automatically between platforms. Keys follow the physical layout, and double-click, drag, scroll and the clipboard all work as you'd expect on either side.
    </td>
    <td width="33%" valign="top">
      <h3>Private by design</h3>
      TLS 1.3 on every connection. Passwords are checked with SPAKE2, so they never cross the network and can't be brute-forced from a recording. You approve every one-time-password session.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <h3>Connect from anywhere</h3>
      Run the small, self-hosted <code>prism-server</code> and connect by 9-digit ID across the internet with no port forwarding: peer-to-peer when possible, an encrypted relay when not.
    </td>
    <td valign="top">
      <h3>Unattended access</h3>
      Set a permanent password to reach your own machines when nobody's there. Prism keeps the host awake, wakes the screen when you connect, and can wake sleeping devices with Wake-on-LAN.
    </td>
    <td valign="top">
      <h3>Always in control</h3>
      A live banner shows who's connected, with <b>Block control</b> and <b>End session</b> one click away. If something blocks remote input, both sides are told exactly why.
    </td>
  </tr>
</table>

### Session window

<img src="docs/assets/session.png" alt="A Prism session controlling a Mac from Windows: floating toolbar with latency, frame rate, bitrate and decode time, quality presets, Ctrl/Cmd swap, view-only, screenshot, full screen and End" width="100%" />

The floating toolbar hides itself while you work. It shows live latency, frame rate, bitrate and decode time, plus quality presets (Speed, Balanced, Sharp), a display picker, Ctrl ⇄ ⌘ swap, view-only mode, actual-size view, copy screenshot, Task Manager / Force Quit, and full screen with keyboard capture.

### More screens

<table>
  <tr>
    <td width="50%"><img src="docs/assets/request.png" alt="Approval prompt: Office-Laptop wants to connect, with Accept and Decline and a 30-second countdown" /></td>
    <td width="50%"><img src="docs/assets/live.png" alt="Live session banner: Maya's MacBook Pro is controlling this device, with Block control and End session" /></td>
  </tr>
  <tr>
    <td><b>Approve every session.</b> Someone using your one-time password has to be accepted by you within 30 seconds.</td>
    <td><b>See who's connected.</b> Block their mouse and keyboard, or end the session, at any time.</td>
  </tr>
  <tr>
    <td><img src="docs/assets/devices.png" alt="Devices view: nearby Prism devices and recent connections with Wake and Reconnect" /></td>
    <td><img src="docs/assets/settings.png" alt="Connection settings: incoming connections, keep awake, wake from sleep, tray mode and the connection server status" /></td>
  </tr>
  <tr>
    <td><b>Find devices automatically</b> on your network, and reconnect or wake recent ones in one click.</td>
    <td><b>Clear, honest settings,</b> including live status for internet access through your connection server.</td>
  </tr>
</table>

## Install

| Platform | Download | Requirements |
|---|---|---|
| **Windows** | [`Prism_x.y.z_x64-setup.exe`](https://github.com/ClipXonchain/prism-remote/releases/latest) (or the `.msi`) | Windows 10 or 11, 64-bit |
| **macOS** | [`Prism_x.y.z_universal.dmg`](https://github.com/ClipXonchain/prism-remote/releases/latest) | macOS 12.3 or later, Apple Silicon or Intel |
| **Connection server** *(optional)* | [`prism-server-*`](https://github.com/ClipXonchain/prism-remote/releases/latest) | Any Linux or Windows machine with a public IP |

The installers aren't code-signed yet, so on first launch:

- **Windows:** if SmartScreen appears, choose **More info → Run anyway**, then allow Prism through the firewall.
- **macOS:** right-click Prism → **Open**. When asked, allow **Screen Recording** and **Accessibility** in System Settings → Privacy & Security.

Then read **[Getting started](docs/getting-started.md)**. It takes about two minutes.

## How it works

```mermaid
flowchart LR
    subgraph Host["Host · being controlled"]
        direction TB
        C["Screen capture"] --> E["H.264 encode"]
        I["Input injection"]
    end
    subgraph Viewer["Viewer · controlling"]
        direction TB
        D["GPU decode"] --> S["Session window"]
        K["Mouse and keyboard"]
    end
    E -- "video" --> D
    K -- "input" --> I
```

Every session is a single encrypted QUIC connection with two streams: one for video, one for input and control, so a large video frame never delays a click. For the full design, see **[Architecture](docs/architecture.md)**.

### Measured performance

On a Windows 11 PC, streaming a 2560×1440 desktop at 1080p with a release build:

| Stage | Time per frame |
|---|---|
| Colour conversion (RGBA → I420, parallel) | 3.7 ms |
| H.264 encode (OpenH264 + SIMD, screen-content mode) | 7.1 ms |
| GPU decode in the viewer (WebCodecs) | about 1 ms |
| Password check (SPAKE2 + TLS 1.3, local network) | about 5 ms per connection |
| Frame rate | 50–60 fps (lower while a game is using the CPU) |

## Documentation

| Guide | What's in it |
|---|---|
| [Getting started](docs/getting-started.md) | Install, first connection, unattended access, permissions |
| [Connect from anywhere](docs/connection-server.md) | Run `prism-server` (binary, systemd or Docker) and connect by ID over the internet |
| [Sleep and wake](docs/sleep-and-wake.md) | Keep-awake, screen wake and Wake-on-LAN |
| [Security](docs/security.md) | How connections are protected, risks and current limits |
| [Troubleshooting](docs/troubleshooting.md) | "I can see but can't control", connection problems, permissions |
| [Architecture](docs/architecture.md) | Crates, protocol, pipeline and design decisions |
| [Building from source](docs/building.md) | Toolchain, tests, installers and CI |

## Roadmap

- [x] Windows and macOS host and viewer
- [x] End-to-end encryption with SPAKE2 passwords and approval prompts
- [x] Connect by ID over the internet (hole punching + encrypted relay)
- [x] Keep-awake, screen wake and Wake-on-LAN
- [x] Trusted devices: remember each device's identity and warn if it changes
- [x] One-click in-app updates (signed)
- [x] Open on startup, quietly in the tray
- [ ] Hardware encoding (Media Foundation, NVENC, Quick Sync, VideoToolbox): lower delay and CPU use
- [ ] Windows service mode: control the lock screen and UAC prompts, and reach a PC before anyone signs in
- [x] File transfer both ways (drag and drop, saved to Downloads › Prism)
- [ ] Remote audio
- [ ] Code-signed and notarized installers: needs an Apple Developer account and a Windows signing certificate
- [ ] Linux host and viewer

Have an idea? [Open a feature request](https://github.com/ClipXonchain/prism-remote/issues/new/choose).

## Contributing

Bug reports, ideas and pull requests are welcome. Start with **[CONTRIBUTING.md](CONTRIBUTING.md)**. To report a security problem privately, see **[SECURITY.md](SECURITY.md)**.

## License

Prism is released under the [MIT License](LICENSE). It builds on excellent open-source work, including [Tauri](https://tauri.app), [quinn](https://github.com/quinn-rs/quinn), [rustls](https://github.com/rustls/rustls), [OpenH264](https://github.com/cisco/openh264) and [xcap](https://github.com/nashaofu/xcap).
