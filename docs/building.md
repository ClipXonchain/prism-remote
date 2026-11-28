# Building from source

## Requirements

| | Windows | macOS (12.3+) |
|---|---|---|
| Rust (stable) | [rustup.rs](https://rustup.rs) | [rustup.rs](https://rustup.rs) |
| C/C++ toolchain | Visual Studio 2022 Build Tools, "Desktop development with C++" | `xcode-select --install` |
| NASM (fast H.264 encoding) | `winget install NASM.NASM` | `brew install nasm` |
| WebView | WebView2, included with Windows 10/11 | built in |

Without NASM, OpenH264 builds without its SIMD code and encoding is about 6× slower.

## Run

```sh
git clone https://github.com/ClipXonchain/prism-remote.git
cd prism-remote
cargo run --release -p prism-app
```

The connection server:

```sh
cargo run --release -p prism-server -- --listen 0.0.0.0:47801
```

## Test

```sh
cargo test --workspace
```

These end-to-end tests use the real screen and network, so they're marked `#[ignore]`. Run them explicitly:

```sh
# capture → encode → QUIC → viewer, with wrong-password, permanent-password and busy checks
cargo test --release -p prism-core --test loopback -- --ignored --nocapture

# connect by ID through prism-server: direct path, forced relay, and wrong password through the relay
cargo test --release -p prism-core --test internet -- --ignored --nocapture

# viewer input reaches the host (Windows; reports why if the OS blocks it)
cargo test --release -p prism-core --test input -- --ignored --nocapture

# encoder and colour-conversion speed
cargo test --release -p prism-codec --test bench -- --ignored --nocapture
```

Set `PRISM_FORCE_RELAY=1` to skip the direct path and always use the relay. This is useful for testing.

## Build installers

```sh
cargo install tauri-cli --version "^2" --locked
cd app
cargo tauri build                                      # Windows: .msi + .exe
cargo tauri build --target universal-apple-darwin      # macOS: universal .dmg
```

The macOS universal build needs both targets installed:

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
```

## Work on the UI

The UI in `app/ui` is plain HTML, CSS and JavaScript. Served outside the app, it runs with built-in demo data:

```sh
python -m http.server 5173 --directory app/ui
```

Then open <http://localhost:5173>.

## Continuous integration

`.github/workflows/build.yml` runs on every push:

| Job | Runs on | Produces |
|---|---|---|
| `build` | `windows-latest`, `macos-latest` | Tests, then the Windows `.msi` / `.exe` and a universal macOS `.dmg` |
| `server` | Ubuntu x64, Ubuntu arm64, Windows | `prism-server` archives |

Pushing a tag like `v1.2.3`, or publishing a release for it, attaches every file to that GitHub Release.

## Releasing

1. Update the version in `Cargo.toml` (`[workspace.package]`) and `app/tauri.conf.json`.
2. Add the changes to [CHANGELOG.md](../CHANGELOG.md).
3. Commit, push, and create a release tagged `vX.Y.Z`. CI attaches the installers about 15 minutes later.
