# Troubleshooting

- [I can see the screen but can't control it](#i-can-see-the-screen-but-cant-control-it)
- [The other side sees a black or frozen screen](#the-other-side-sees-a-black-or-frozen-screen)
- ["Wrong password"](#wrong-password)
- [The device isn't found, or the connection times out](#the-device-isnt-found-or-the-connection-times-out)
- [The connection server stays red](#the-connection-server-stays-red)
- [It's slow or laggy](#its-slow-or-laggy)
- [Keys or shortcuts do the wrong thing](#keys-or-shortcuts-do-the-wrong-thing)

Prism tells both sides when something blocks control. Read the notice at the bottom of the session window first.

## I can see the screen but can't control it

**Controlling a Mac**

macOS silently ignores injected clicks and keys until Prism is allowed under **System Settings → Privacy & Security → Accessibility**. Prism asks for it at launch, and the Mac's home screen shows a red warning until it's granted.

After **updating** Prism, macOS treats the new build as a different app (builds aren't signed yet). The switch can look "on" but no longer applies. To fix it:

1. In **Accessibility**, select Prism and remove it with **−**.
2. Add it again with **+**, or reopen Prism and accept the prompt.
3. Repeat in **Screen Recording**.
4. Quit Prism completely (from the tray or menu bar) and reopen it.

**Controlling a Windows PC**

Windows refuses software input in these cases:

| What's in front on the PC | Fix |
|---|---|
| A window running **as administrator** | Switch away from it, or run Prism as administrator on the PC |
| The **lock screen** or a **UAC prompt** | Unlock or answer it locally. Service mode is planned. |
| A game with kernel **anti-cheat** (for example VALORANT / Riot Vanguard) | Close the game |

**View-only mode** is on if the pointer button in the toolbar isn't highlighted. The host can also have pressed **Block control**.

## The other side sees a black or frozen screen

- **macOS:** allow **Screen Recording** for Prism (and remove and re-add it after updates), then reopen Prism.
- **Display asleep:** Prism wakes the display when a session starts. If it stays black, turn on **Keep this device awake**.
- **Protected content:** some video players and DRM windows show black in any screen capture.
- If the picture freezes, switch the quality preset in the toolbar. That restarts the video stream.

## "Wrong password"

- The **one-time password changes after every session.** Use the one shown on the host right now.
- **Permanent passwords are case-sensitive.** One-time passwords aren't.
- After **5 wrong tries**, your address is blocked for one minute. The message tells you how long to wait.
- Both devices must run the **same Prism version**. An update changed the password check, and a version mismatch says so.

## The device isn't found, or the connection times out

- **Same network:** both devices need Prism open, with **Allow incoming connections** on. Some networks (guest Wi-Fi, many offices) block device discovery. Connect by IP address instead; it's shown on the host next to its name.
- **Firewall:** allow Prism through the firewall on the host (UDP 47800).
- **Different networks:** set up a [connection server](connection-server.md) and enter it on both devices.
- **Asleep:** see [Sleep and wake](sleep-and-wake.md). Prism wakes known devices with Wake-on-LAN.

## The connection server stays red

- Check that the server is running: `systemctl status prism-server`.
- **UDP 47801** must be open on the server **and** in your cloud provider's firewall (security group).
- Make sure the address in Settings is reachable. Try the plain IP address instead of a domain.
- *"This ID is registered to a different device"* means the device was reinstalled and has a new key. See [Moving an ID](connection-server.md#operating-the-server).

## It's slow or laggy

- Choose **Speed** in the session toolbar to lower the resolution.
- Check the toolbar: high **latency** points to the network, while a low **fps** with low latency points to the host's CPU.
- Heavy CPU use on the host (games, renders) slows encoding. Hardware encoding is planned.
- **Relay** sessions go through your connection server, so a server far away adds delay. **Direct** is always faster.

## Keys or shortcuts do the wrong thing

- Between Windows and Mac, Ctrl and ⌘ are swapped automatically. Toggle it with the **⇄** button.
- Shortcuts like Alt+Tab or ⌘Tab only reach the host in **full screen** (F11), where the keyboard is captured.
- Characters follow the **host's** keyboard layout, as with a keyboard plugged into that computer.

Still stuck? [Open an issue](https://github.com/ClipXonchain/prism-remote/issues/new/choose) and include both operating systems, the Prism version, and the message shown in the session window.
