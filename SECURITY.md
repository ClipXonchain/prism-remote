# Security policy

Prism controls computers remotely, so security reports are taken seriously.

## Supported versions

Only the [latest release](https://github.com/ClipXonchain/prism-remote/releases/latest) receives security fixes.

## Reporting a vulnerability

Please **don't open a public issue.** Report it privately through GitHub:

1. Go to the repository's **Security** tab.
2. Click **Report a vulnerability**.

Include what's affected, how to reproduce it, and the impact you expect. You'll get a reply within a few days. Once a fix is released, the report is credited to you, if you'd like.

## Scope

In scope:

- the desktop app, the session protocol, authentication and encryption
- `prism-server` (rendezvous and relay)
- input injection and permission handling

Out of scope:

- attacks that need an already-compromised computer
- social engineering, such as someone being tricked into accepting a session or sharing a password
- denial of service through high traffic volume

How Prism protects connections, and its known limits, are described in [docs/security.md](docs/security.md).
