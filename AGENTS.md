# AGENTS.md

VaultLite is a single Rust binary crate: a native launcher + local HTTP server for an Obsidian vault, with a hand-written browser UI compiled into the binary via `include_str!`. There is no front-end build step. `ARCHITECTURE.md` is the detailed reference; keep it updated when behaviour changes.

## Commands (repo root)

- Checks matching CI: `cargo fmt --all -- --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --all-targets --locked`, `node --check src/assets/app.js`, and `node --check` on each `scripts/*.mjs` file.
- Single test: `cargo test --all-targets <name>` (e.g. `cargo test --all-targets embedded_notes_render_and_stop_recursion`). Tests live only in `src/main.rs` (`page_tests`) and `src/config.rs`.
- Run against a vault: `cargo run -- --vault <vault-dir> --port <port>` (optional `--index <note>`). No arguments starts the eframe GUI, which requires `<vault>/.obsidian/`; the CLI only requires a directory.
- Android: `bash scripts/build-android.sh --native-only` builds both ABI server binaries with the NDK/rustup targets; `gradle -p android assembleDebug` builds the APK (needs JDK 17, Android SDK 35, NDK 27.0.12077973, Gradle 8.9).
- Isolate command config in tests/dev with `VAULTLITE_COMMANDS_FILE=<path>` instead of writing `%APPDATA%\vaultlite\commands.conf`.

## Toolchain constraints

- Rust 1.87.0 is the MSRV, pinned in `rust-toolchain.toml`. `Cargo.lock` is tracked and must stay in sync. `Cargo.toml` pins eframe `=0.30.0`, tinyfiledialogs `=3.9.1`, windows-sys `=0.59.0` for 1.87 compatibility — don't bump casually. `.cargo/config.toml` sets `incompatible-rust-versions = "fallback"`.
- `clippy` is not listed in `rust-toolchain.toml` components; install locally with `rustup component add clippy`.
- UI assets (`src/assets/page.html`, `app.css`, `app.js`) are embedded at compile time. Rebuild (`cargo build`) and restart the server before browser testing; restart also required after adding files to the test vault (`VaultIndex::build` runs once at startup).

## Gotchas

- On Windows a running VaultLite process locks `target/debug/vaultlite.exe` and `cargo build` fails with `Access is denied`. Stop only the process you started (and any background test server) before rebuilding.
- `url_path` encodes with `NON_ALPHANUMERIC`, so `.` becomes `%2E` (e.g. `/note/B%2Emd`). Build vault links with `url_path`/`relative_url`; tests assert these encoded forms.
- `render_note` builds the TOC before `apply_embeds` substitutes embedded notes; do not move embed substitution earlier or embedded headings leak into the outline. Notes with Markdown embeds bypass the note cache (`has_markdown_embed`).
- Embed recursion guards: canonical-path stack, `MAX_EMBED_DEPTH = 8`, shared `MAX_EMBED_BYTES = 4 MiB`.
- Adding a palette command requires the ID in `DEFAULT_BINDINGS` (`src/config.rs`), a matching handler in the `commands` array (`src/assets/app.js`), plus template/README updates.
- `setupToc` in `app.js` owns outline state and re-runs after every fragment navigation; bindings on replaced content must be per-element (delegation can miss clicks on SVG children).
- UI regressions are verified with headless Chrome/CDP scripts against a temporary vault; keep those scripts outside the repo.
- Treat vault content as untrusted: escape server HTML with `esc`, never use `innerHTML` for note text, keep `/api/*` POST-only and token-checked.

## Releases

- Semantic version tags `vX.Y.Z`. Never hand-edit the version: run `node scripts/prepare-release.mjs <version>` (atomically updates `Cargo.toml`, `Cargo.lock`, README heading and promotes `CHANGELOG.md` `## Unreleased` to `## [X.Y.Z] - date`; fails on empty/duplicate). `scripts/verify-release.mjs <tag>` checks they agree.
- Add notes under `## Unreleased` in `CHANGELOG.md`; the Release workflow uses that section (via `scripts/changelog-section.mjs`) as the GitHub Release body and fails if it is empty.
- `.github/workflows/release.yml` runs on tag push or manual dispatch with a version. Do not reintroduce a workflow-level `concurrency` group (a stuck queued run blocks later releases) or retired runner images — macOS uses `macos-15-intel` and `macos-15`.
