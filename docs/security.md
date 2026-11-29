# Security

This page explains how a Prism connection is protected, what risks remain, and the current limits. To report a vulnerability privately, see [SECURITY.md](../SECURITY.md).

## How a connection is protected

| Layer | What it does |
|---|---|
| **TLS 1.3 over QUIC** | Everything is encrypted: video, input and clipboard. Each device generates its own key pair on first run. |
| **SPAKE2 passwords** | A password-authenticated key exchange: the password itself never crosses the network, and a recorded handshake gives an attacker nothing to brute-force offline. Both sides must prove they know the password, so a fake host can't pretend to accept you. |
| **Certificate binding** | The password proof is tied to the host's certificate fingerprint, so a man-in-the-middle presenting a different key fails. Compare fingerprints in **Settings → Security**. |
| **Two password slots** | **One-time password:** 8 characters, not case-sensitive, changes after every session, approved by the person at the computer by default. **Permanent password:** optional, case-sensitive, no approval, for unattended access. The viewer can't tell whether a permanent password is set. |
| **Approval prompt** | One-time-password sessions must be accepted on the host within 30 seconds (Settings → Security → *Ask before someone connects*). |
| **Trusted devices** | After the first successful connection, Prism remembers the device's identity (its certificate fingerprint). If a later connection presents a different one, Prism stops before sending any password proof and asks you. |
| **Signed updates** | In-app updates are signed with the project's key and verified before installing, so a tampered download is rejected. |
| **Rate limiting** | 5 wrong passwords from one address block it for one minute. The connection server also limits ID lookups. |
| **Local bridge** | The viewer hands video to its window over a loopback-only WebSocket protected by a random token, so other local apps can't attach to it. |

## Risks to be aware of

- **A permanent password gives full control without anyone approving.** Use 12 or more characters, don't reuse it, and remove it when you don't need unattended access.
- **Your connection server sees metadata,** such as which IDs are online, public IP addresses and when connections happen, but never session content or passwords. Run your own. See [Connect from anywhere](connection-server.md).
- **Opening the Prism port on your router** exposes it to the whole internet. Password checks and rate limits still apply, but a connection server or a VPN (Tailscale, WireGuard) is safer.
- **Trust on first use.** Prism remembers each device's identity the first time you connect and refuses to continue if it ever changes, asking you first. The very first connection can't be checked this way, so for sensitive machines compare fingerprints by hand once.
- **Received files are saved without asking.** Anyone in a session with you can drop files into **Downloads › Prism**. Prism never opens them, but treat them like any download. Files are encrypted in transit like the rest of the session.
- **Clipboard sync sends text both ways,** including any password you copy during a session. Turn it off in **Settings → Sessions** if that matters.
- **The installers aren't code-signed or notarized yet.** Download them only from this repository's [Releases](https://github.com/ClipXonchain/prism-remote/releases).
- **Keep-awake uses more power.** On battery, a laptop won't idle-sleep while Prism accepts connections.

## Current limits

- **Connecting by ID over the internet needs a connection server** that you run. Without one, IDs work only on the same network.
- **The Windows lock screen and UAC prompts can't be controlled.** Windows only allows that from a system service, which is planned. Windows running as administrator also ignore remote input, unless Prism itself runs as administrator.
- **Games with kernel anti-cheat** (for example Riot Vanguard) block remote input while they run.
- **macOS needs Screen Recording and Accessibility permission,** granted once by someone at the Mac, and again after each update while builds are unsigned.
- **No audio or multi-viewer sessions yet.** Folders can't be sent as one item yet; send the files inside, or a zip. One viewer at a time.
- **Software encoding (OpenH264).** That's fine for 1080p60 on modern CPUs, but heavy CPU load lowers the frame rate. Hardware encoding is planned.
- **Both devices must run the same protocol version.**

## Data Prism stores

On each device, in the app's config folder (`%APPDATA%\Prism\Prism\config` on Windows, `~/Library/Application Support/dev.Prism.Prism` on macOS):

| File | Contents |
|---|---|
| `config.json` | Device ID, settings (including the permanent password, if set) and the session log |
| `identity.cert.der`, `identity.key.der` | This device's TLS certificate and private key |

Nothing is sent anywhere except to the devices you connect to and, if configured, your own connection server.

## H.264 licensing

OpenH264 is built from source (BSD-2-Clause). Cisco's royalty coverage applies only to Cisco's own prebuilt binaries. If you distribute Prism builds commercially, check your obligations, or use the operating system's hardware encoders, which are licensed with the OS.
