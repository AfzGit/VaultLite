# Contributing

Install Rust 1.87.0 (`rust-toolchain.toml` selects it with rustup) and the native prerequisites in `README.md`.

Run `./scripts/check.sh` before opening a pull request. Browser regression tests require `cargo build --locked` and Playwright dependencies as described in `README.md`.

Keep the viewer focused and dependency-light, preserve Rust 1.87 compatibility, and avoid adding front-end runtimes. Include reproduction steps for fixes and screenshots for visible UI changes. Never commit personal vault data; use temporary directories or files under `tests/`.
