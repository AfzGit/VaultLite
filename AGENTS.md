# AGENTS.md

VaultLite is a single Rust binary crate with embedded browser assets (no front-end build). `ARCHITECTURE.md` is the design reference; `scripts/verify-docs.mjs` enforces command/env/route/toolchain/workflow/invariant contracts so they do not drift in prose; `docs/agent-context-audit.md` records the prose/guardrail audit.

## Checks

- `./scripts/check.sh` — format, Clippy (`-D warnings`), Rust tests (including `src/property_tests.rs`), debug build, JS syntax, and documentation contracts. CI runs this exact script.
- `npm test` — Playwright browser suite (`tests/browser.mjs`). It fails if the binary predates the source/assets; run `cargo build --locked` first when needed.
- Run app: `cargo run -- --vault <dir> --port <port>` (no arguments opens the eframe launcher). Android/APK toolchain steps are in `README.md`; they are not part of `check.sh`.
- Isolate dev/test config with `VAULTLITE_CONFIG_DIR` and `VAULTLITE_COMMANDS_FILE` rather than writing `%APPDATA%/vaultlite` or `~/.config/vaultlite`.

## Constraints that still need human judgment

- Build vault links with `url_path` / `relative_url`; tests assert `NON_ALPHANUMERIC` encoding (even `.` → `%2E`).
- Treat vault content as untrusted: server-generated HTML uses `esc`, client note/search/canvas text uses DOM text APIs, and `/api/*` remains POST-only, loopback-only, and token-checked.
- On Windows a running VaultLite process locks `target/debug/vaultlite.exe`; stop the process you started before rebuilding.
- Keep raw Markdown HTML pass-through behavior unless deliberately changing the security model; escape all new server-rendered fields.
