# Contributing to Prism

Thanks for helping make Prism better. Bug reports, ideas, documentation fixes and code are all welcome.

## Reporting a bug

[Open a bug report](https://github.com/ClipXonchain/prism-remote/issues/new?template=bug_report.yml) and include:

- the operating system and version on **both** computers, and which one was controlling
- the Prism version (Settings → Device & about)
- what you expected, what happened, and any message shown in the session window

For security problems, **don't open a public issue**. Follow [SECURITY.md](SECURITY.md) instead.

## Suggesting a feature

[Open a feature request](https://github.com/ClipXonchain/prism-remote/issues/new?template=feature_request.yml). Describe the problem you want solved, not just the solution. That helps find the simplest design.

## Making changes

1. Read [Building from source](docs/building.md) and [Architecture](docs/architecture.md).
2. Fork the repository and create a branch from `main`.
3. Keep each pull request focused on one change.
4. Before opening a pull request, run:
   ```sh
   cargo fmt --all
   cargo clippy --workspace -- -D warnings
   cargo test --workspace
   ```
   If you changed the session, network or input code, also run the relevant end-to-end tests in `crates/prism-core/tests`.
5. Describe what you changed, why, and how you tested it, including which operating systems you tried.

### Guidelines

- **Latency first.** Changes to the video or input path should explain their effect on delay.
- **Cross-platform.** Code in `prism-platform` must compile for both Windows and macOS. Check the other platform with `cargo check --target aarch64-apple-darwin` or `x86_64-pc-windows-msvc`.
- **Security.** Don't weaken authentication or encryption, or add a way to connect without the user's knowledge.
- **UI.** Follow the existing design tokens in `app/ui/styles.css`, keep motion short and purposeful, and check both light and dark themes.
- **User-facing text.** Write plain, specific messages that say what happened and what to do next.

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).
