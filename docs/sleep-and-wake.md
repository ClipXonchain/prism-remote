# Sleep and wake

A sleeping computer switches its network off, so no remote-desktop app can reach it without help. Prism handles sleep in three layers.

## 1. Stay awake while reachable

With **Settings → Connections → Keep this device awake** on (the default), the host doesn't idle-sleep while it accepts connections.

| Platform | How |
|---|---|
| Windows | `SetThreadExecutionState` with `ES_SYSTEM_REQUIRED` |
| macOS | `caffeinate -i`, tied to Prism's process, so it stops automatically if Prism quits |

The display may still turn off; only system sleep is blocked. On a laptop running on battery, this uses more power. Turn it off if that matters.

## 2. Screen on during a session

When a session starts, Prism wakes a sleeping display and keeps it on until the session ends, so the viewer never sees a black screen.

## 3. Wake devices that are already asleep

Each host shares its network card's MAC address with viewers, in the connection handshake and over local discovery. If a device you've connected to before doesn't answer, the viewer:

1. shows *"The device seems to be asleep. Sending a wake-up signal and retrying…"*
2. broadcasts a Wake-on-LAN "magic packet" every 8 seconds
3. keeps trying to connect for 45 seconds

Recent devices under **Devices** also have a **Wake** button.

### Allow wake-up on the sleeping computer

| Platform | Setting |
|---|---|
| Windows | Device Manager → your network adapter → **Power Management** → *Allow this device to wake the computer* (and *Only allow a magic packet*). Enable Wake-on-LAN in the BIOS/UEFI if it's off. |
| macOS | System Settings → **Battery** (laptops) or **Energy** (desktops) → Options → *Wake for network access* |

### Limits

- Wake-on-LAN works on the **local network**. It doesn't cross the internet or the connection server.
- **Ethernet is the most reliable.** Many laptops on Wi-Fi can't be woken.
- A **closed MacBook lid** sleeps unless the Mac is on power with an external display.
- A machine that is **shut down** (not sleeping) usually can't be woken this way unless its firmware supports Wake-on-LAN from S5.
