# Changelog

All notable changes to Prism are listed here. Versions follow [Semantic Versioning](https://semver.org).

## 0.4.0

### Added
- **File transfer, both ways:** drop files on the session window, or use the upload button, to send them to the other computer. The host can send files back with **Send files** in the session banner, or by dropping them on the Prism window. Files arrive in **Downloads › Prism**, with live progress and a **Show** button. They are encrypted end to end like the rest of the session and never slow the picture down.
- A file with the same name as one already received is saved as "name (1)" instead of replacing it. Interrupted transfers leave no partial files behind.
- While control is blocked, the host refuses incoming files.

### Changed
- **New look:** the grid background and rainbow edges are gone. Dark mode moves to a neutral graphite palette with solid panels and calmer device cards.

## 0.3.0

### Added
- **One-click updates:** Prism checks for updates at startup; *Update now* downloads the signed update, verifies it, installs it and reopens Prism, with no browser involved.
- **Open on startup:** *Settings → Connections → Open Prism when this computer starts*. Prism launches hidden in the tray after sign-in, already accepting connections.
- **Trusted devices:** Prism remembers each device's identity after the first connection and asks before continuing if it changes.

### Fixed
- The status dot during a live session was drawn as a large purple blob.
- Avatars for names with an apostrophe (for example "Maya's MacBook Pro") showed the wrong initials.

## 0.2.1

### Added
- **macOS:** Prism asks for Accessibility access at launch and when someone connects, and shows a warning on its home screen until it's granted.
- **Windows:** Prism detects when Windows blocks remote input (administrator windows, the lock screen, UAC prompts, kernel anti-cheat) and tells the viewer why, then confirms when control works again.
- Problems stay on screen in the session window instead of disappearing after a few seconds.

## 0.2.0

### Added
- **Connect from anywhere:** the self-hosted connection server `prism-server` lets devices connect by ID over the internet with no port forwarding. Sessions run peer-to-peer through UDP hole punching when possible, and through an end-to-end encrypted relay when not.
- IDs are tied to the certificate of the device that first registered them.
- *Settings → Connections → Connection server*, with live status. The session window shows **Direct** or **Relay**.
- Prebuilt server downloads for Linux x64, Linux arm64 and Windows, plus a Dockerfile and a systemd unit.

### Fixed
- Changing connection settings could fail with "Port 47800 is unavailable".

## 0.1.1

### Fixed
- **Unattended access with a permanent password always failed with "wrong password".**

### Changed
- Permanent passwords are case-sensitive.
- A wrong password now says how many attempts are left, and a blocked viewer is told when it can retry.
- The password handshake changed (protocol v2), so both devices need 0.1.1 or later.

## 0.1.0

First release.

- Windows and macOS host and viewer with low-latency H.264 over QUIC.
- TLS 1.3 encryption, SPAKE2 passwords, an approval prompt and unattended access.
- Ctrl ⇄ ⌘ swap, clipboard sync, multi-monitor, view-only mode, screenshot and full screen.
- LAN discovery, tray mode, keep-awake, screen wake and Wake-on-LAN.
