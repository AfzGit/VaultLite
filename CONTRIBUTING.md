# Contributing

Install Rust 1.87.0; `rust-toolchain.toml` selects it with rustup. On Debian/Ubuntu install the native GUI prerequisites listed in `README.md` (or run the `apt-get` line from `.github/workflows/ci.yml`).

Run checks before opening a pull request:

```sh
./scripts/check.sh
cargo build --locked
npm test   # Playwright browser suite; install dependencies as in README.md
```

Keep the viewer focused and dependency-light, preserve Rust 1.87 compatibility, and avoid adding large front-end runtimes. Include a concise description, reproduction steps for fixes, and screenshots for visible UI changes. Never include personal vault data in commits or fixtures; use files under `tests/` or temporary directories.
