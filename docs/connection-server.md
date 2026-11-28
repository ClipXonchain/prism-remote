# Connect from anywhere

On the same network, Prism finds devices by ID automatically. To connect by ID **across the internet**, with no port forwarding on either side, run Prism's small **connection server**, `prism-server`, on any machine with a public IP address.

- [How it works](#how-it-works)
- [What the server can and can't see](#what-the-server-can-and-cant-see)
- [Requirements](#requirements)
- [Install](#install)
- [Connect your devices](#connect-your-devices)
- [Operating the server](#operating-the-server)

## How it works

```mermaid
sequenceDiagram
    participant H as Host
    participant S as prism-server
    participant V as Viewer
    H->>S: Register ID (signed with the host's device key)
    Note over H,S: Stays connected, keeping the host's router open
    V->>S: Where is 482 913 075?
    S-->>V: Host's public address
    S-->>H: A viewer is coming from this address
    H->>V: Hole punch
    V->>H: Direct, peer-to-peer session
    Note over V,H: If no direct path works:
    V->>S: Relay
    S->>H: Forward the encrypted session
```

1. **Register.** Each host keeps a light connection to the server, registered under its 9-digit ID. The server ties the ID to the certificate of the device that first registered it, so another machine can't take over that ID.
2. **Introduce.** When a viewer asks for an ID, the server tells both sides each other's public address.
3. **Direct first.** Both sides send packets toward each other (UDP hole punching). This works through most home routers, so the session runs peer-to-peer at full speed.
4. **Relay if needed.** Behind strict networks (some mobile carriers and offices), the session goes through the server instead. The session window then shows **Relay** instead of **Direct**.

## What the server can and can't see

The Prism session keeps its own TLS 1.3 encryption and SPAKE2 password check **between the two devices**, inside the relay tunnel. The server only forwards ciphertext.

| The server can see | The server can't see |
|---|---|
| Which device IDs are online | Your screen, input or clipboard |
| Public IP addresses of devices | Passwords: they never cross the network at all |
| When a viewer looks up an ID, and how much data a relayed session uses | Which password was used, or whether it was correct |

Run your own server, and don't share it with people you don't trust.

## Requirements

- Any small Linux VPS or always-on machine with a **public IP address**. Windows works too.
- **UDP port 47801** open to the internet.
- Very little CPU and memory. Relayed sessions use about 2–10 Mbit/s each, so prefer a host with generous traffic allowance.

## Install

### Option 1: prebuilt binary with systemd (Linux)

Download `prism-server-linux-x64.tar.gz` (or `-linux-arm64`) from the [latest release](https://github.com/ClipXonchain/prism-remote/releases/latest), then:

```sh
tar xzf prism-server-linux-x64.tar.gz
sudo cp prism-server /usr/local/bin/
sudo cp prism-server.service /etc/systemd/system/
sudo systemctl enable --now prism-server
sudo ufw allow 47801/udp     # if you use ufw
```

Check that it's running:

```sh
systemctl status prism-server
journalctl -u prism-server -f
```

### Option 2: Docker

```sh
git clone https://github.com/ClipXonchain/prism-remote.git
cd prism-remote
docker build -f deploy/Dockerfile -t prism-server .
docker run -d --name prism-server --restart unless-stopped \
  -p 47801:47801/udp -v prism-data:/data prism-server
```

### Option 3: run it directly (any OS)

```sh
prism-server --listen 0.0.0.0:47801 --data ./prism-server-data
```

| Option | Default | Meaning |
|---|---|---|
| `--listen` | `0.0.0.0:47801` | UDP address and port to listen on |
| `--data` | `./prism-server-data` | Where the server keeps its key and the ID ownership list |

> **Cloud firewalls:** providers such as AWS, Google Cloud, Azure, Oracle and Hetzner also have a firewall in their web console (often called a *security group*). Allow **UDP 47801** there as well as on the machine itself.

## Connect your devices

On **every** device, both the ones you connect from and the ones you connect to:

1. Open **Settings → Connections → Connection server**.
2. Enter your server's address, for example `relay.example.com` or `203.0.113.24`. Add `:port` if you changed it from 47801.
3. Wait for the status line to turn green: **Online: reachable from anywhere by ID**. The home screen also shows **Internet on**.

Then connect by typing the other device's ID, as usual. Prism tries the local network first, then the connection server.

## Operating the server

- **Updating:** replace the binary and restart. Devices reconnect on their own, retrying with increasing delays up to 30 seconds.
- **Backups:** the data folder holds the server's key (`server.cert.der`, `server.key.der`) and `owners.json`, which records which device owns each ID. Back it up. If you lose it, devices simply register again.
- **Moving an ID to a new device:** if a device is reinstalled, it gets a new key, and the server refuses it until its old ownership entry is removed. Stop the server, delete that ID's line from `owners.json`, and start the server again.
- **Limits:** 30 ID lookups per minute per IP address, and 200 simultaneous relayed sessions.
- **Logs:** set `RUST_LOG=debug` for more detail.
