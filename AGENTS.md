# AGENTS.md

VaultLite is one Rust binary with embedded browser assets and no front-end build. `ARCHITECTURE.md` is the design reference; executable contracts live in `scripts/check.sh`, `scripts/verify-docs.mjs`, `scripts/agent-context-audit.mjs`, and the Rust/browser test suites.

- Run `./scripts/check.sh`; run the Playwright suite with `npm test` (rebuild with `cargo build --locked` first if assets changed); run the app with `cargo run -- --vault <dir> --port <port>`. Android toolchain steps are in `README.md`.
- Isolate tests with `VAULTLITE_CONFIG_DIR` and `VAULTLITE_COMMANDS_FILE`.
- Treat vault content as untrusted: preserve raw Markdown HTML pass-through unless the security model is deliberately changed, escape every new server-rendered field, and use DOM text APIs for untrusted client text.
