# Getting started

This guide takes you from download to your first remote session in a couple of minutes.

- [1. Install Prism on both computers](#1-install-prism-on-both-computers)
- [2. Allow permissions (macOS only)](#2-allow-permissions-macos-only)
- [3. Connect](#3-connect)
- [4. During a session](#4-during-a-session)
- [5. Unattended access](#5-unattended-access)
- [6. Start automatically and stay up to date](#6-start-automatically-and-stay-up-to-date)
- [7. Connect from anywhere](#7-connect-from-anywhere)

## 1. Install Prism on both computers

Download the installer for each computer from the [latest release](https://github.com/ClipXonchain/prism-remote/releases/latest).

| Computer | File | First launch |
|---|---|---|
| Windows 10/11 | `Prism_x.y.z_x64-setup.exe` | If SmartScreen warns, choose **More info → Run anyway**. Allow Prism through the firewall when asked. |
| macOS 12.3+ | `Prism_x.y.z_universal.dmg` | Drag Prism to Applications, then right-click it → **Open** the first time. |

Both computers need the same Prism version.

## 2. Allow permissions (macOS only)

A Mac must allow two things before it can be controlled:

| Permission | Why | Where |
|---|---|---|
| **Screen Recording** | So the other side can see the screen | System Settings → Privacy & Security → Screen Recording |
| **Accessibility** | So the other side's clicks and typing work | System Settings → Privacy & Security → Accessibility |

Prism asks for both when it starts. Until they're granted, its home screen shows a red warning with an **Open settings** button. After allowing them, quit Prism completely and reopen it.

> **After every update,** remove Prism from both lists with **−**, add it again with **+**, and reopen Prism. The builds aren't code-signed yet, so macOS treats each version as a new app.

Windows needs no extra permissions.

## 3. Connect

On the computer you want to **control** (the *viewer*), you need the other computer's **ID** and **password**. Both are on the other computer's home screen under **This device**.

1. On the computer being controlled (the *host*), click **Copy invite** and send it to the viewer, or read out the ID and one-time password.
2. On the viewer, enter them under **Control a device** and click **Connect**. Devices on the same network also appear under **Nearby**: click **Connect** on a card and type only the password.
3. On the host, click **Accept** in the prompt. It disappears after 30 seconds.

A session window opens on the viewer, showing the host's screen.

Good to know:

- **One-time passwords change after every session**, so an old one can't be reused.
- **5 wrong passwords** from the same address block it for one minute. The viewer sees how many attempts are left.
- You can also connect by **IP address or hostname**, for example `192.168.1.40` or `studio-pc.local`.

## 4. During a session

**In the session window (viewer):** move to the top edge to reveal the toolbar.

| Control | What it does |
|---|---|
| Latency · fps · Mbps · decode | Live connection quality |
| Speed / Balanced / Sharp | Lower resolution for less delay, or full resolution for crisp text |
| Display picker | Switch between the host's monitors (shown when there's more than one) |
| ⇄ | Swap Ctrl and ⌘. It's on automatically between Windows and Mac. |
| Pointer | Switch between control and view-only |
| Keyboard | Open Task Manager (Windows) or Force Quit (macOS) on the host |
| Actual size | Show the host's pixels 1:1 instead of fitting the window |
| Upload | Send files to the host. You can also drop files on the window. |
| Camera | Copy a screenshot of the host's screen |
| Full screen (F11) | Full screen with keyboard capture, so shortcuts go to the host |
| **End** | Disconnect |

**On the host:** a banner shows who's connected and for how long.

- **Block control** keeps them watching but ignores their mouse and keyboard.
- **Send files** sends files to the viewer. You can also drop files on the Prism window.
- **End session** disconnects them immediately.

**Files** arrive in **Downloads › Prism** on the receiving computer, with **Show** to open the folder. A file with the same name as one already there is saved as "name (1)" instead of replacing it. While control is blocked, the host refuses incoming files.

## 5. Unattended access

To reach your own computer when nobody's there to accept a prompt:

1. On that computer, open **Settings → Security → Permanent password → Set**. Use 12 or more characters and don't reuse it anywhere else.
2. From another computer, connect with that password instead of the one-time password. No approval is needed.

Also on that computer:

- Leave **Keep running in the tray** on, so closing the window doesn't make the device unreachable.
- Leave **Keep this device awake** on, so it doesn't go to sleep. See [Sleep and wake](sleep-and-wake.md).

Remove the permanent password when you no longer need unattended access. Anyone who knows it, and can reach the computer, can control it.

## 6. Start automatically and stay up to date

- **Settings → Connections → Open Prism when this computer starts:** Prism starts quietly in the tray after you sign in, so the device is reachable without opening it. Together with *Keep this device awake*, a computer you leave on stays reachable.
- **Updates:** Prism checks for a new version when it starts. When one is ready, click **Update now** on the home screen (or in *Settings → Device & about*). It downloads, verifies the signature, installs and reopens by itself.

> Open on startup runs after you **sign in**. To reach a Windows PC that's sitting at the sign-in screen after a restart, Windows needs a background service, which is on the roadmap. Until then, enable automatic sign-in on that PC, or keep it from restarting.

## 7. Connect from anywhere

Without extra setup, connecting by ID works on the same network. To connect by ID across the internet, run the small [connection server](connection-server.md) and enter its address on both computers under **Settings → Connections → Connection server**.

Still stuck? See [Troubleshooting](troubleshooting.md).
