## Unreleased

## [1.3.2] - 2026-12-29

- **UI and rendering fixes:** center standalone embedded images in the reading column; match the quick-switcher input to the command-palette search field; enforce 15 mm A4 print margins; restrict tags to Markdown notes and ignore raw HTML attributes; keep the left-sidebar search box visible while its toggle controls content results (off by default); highlight active buttons in both sidebars; batch canvas zoom/node/edge rendering for smoother zoomed-in canvases.

## [1.3.1] - 2026-12-29

- **Open ZIP archives:** `--vault` and the desktop launcher (and Android file picker/path) can open a ZIP archive. Archives are extracted safely to a private temporary folder, support stored and deflate entries, reject traversal/absolute paths, symlinks, encrypted entries, duplicates, CRC mismatches, and archives over 65,535 entries or 4 GiB, and are cleaned up on stop/quit. VaultLite opens the archive as an Obsidian vault when `.obsidian` is at the archive root or inside a single top-level folder (otherwise as a plain vault with a warning). Archived vaults open read-only, `--allow-remote-write` is disabled, and homepage paths resolve relative to the detected vault root.
- **Obsidian-compatible default shortcuts:** use Obsidian defaults for matching commands where VaultLite has them: `Ctrl+G` graph view (was `Alt+G`), `Ctrl+E` toggle edit mode (was `Alt+E`), `Ctrl+,` settings, `Ctrl+N` new note, and `F2` rename (standalone function keys are now valid shortcuts). Existing `Ctrl+P`, `Ctrl+O`, and `Ctrl+Shift+F` defaults remain.
- **Tags and sidebar controls:** move the Tags panel back into the left sidebar, hidden by default until the **Show tags** command or the `#` navigator button is used; make right-sidebar action buttons the same size as left-sidebar buttons.
- **Docker:** add a multi-stage non-root root `Dockerfile` (serves `/vault` on port `8080`, config at `/config`), root `docker-compose.yml` with localhost publishing and `./vault`/`./config` bind mounts, `scripts/docker-smoke.sh`, and the Docker CI workflow.

## [1.3.0] - 2026-12-28

- **QR codes and mobile:** remove Android's duplicate native QR dialog; QR output is LAN-only (`/qr`, `/qr.svg`, terminal `--qr`, web commands/buttons all require LAN). Startup QR is consumed once per server run for the server device only via `POST /api/startup-qr`; LAN clients and later local reloads never see it. Add **Show QR code to download current note or file**, `/qr.svg?download=<path>`, viewer **Copy download link** and **Download QR** buttons, and Unicode terminal QR output (`--qr` or interactive `--lan`).
- **UI, printing, and tables:** move Tags to the right sidebar below headings; add the A4 print options dialog with Classic and Theme-like modes and centered filename heading; stretch tables between sidebars and add large horizontal scrollbars for >2-column overflow; optimize left-sidebar search typing; mark duplicate shortcuts red and block saving; fix Alt/Option shortcut detection; reserve `Ctrl+O` for the quick switcher only.
- **Archive, config, and parsing:** add **Whole vault (without .obsidian)** archive mode; add config-folder / `commands.conf` / `launcher.conf` open/edit controls to the desktop server-start window; prevent `![[note#heading]]` wiki/Markdown fragments from being extracted or decorated as tags.

## [1.2.0] - 2026-12-28

- **Search and navigation:** add Obsidian `line:`, `block:`, and `section:` scoped operators plus `/regex/` terms (including regex values in `file:`, `path:`, `content:`, `tag:`, and task fields); fix operator queries in the sidebar tree; add the quick-switcher popup with file navigation and popup text-search mode, a togglable left-sidebar text-search button, and a dedicated command to open vault text search in the quick-switcher view.
- **Settings, archive, and rendering:** add the Settings dialog (light/dark theme, color palettes, show hidden folders/files toggle, keyboard-shortcuts button), move the command-palette button to the right toolbar, and remove the old theme toggle. Rename Archive and download vault to **Archive/Compress** and Custom extensions to **Custom**; add include/exclude folder filters with regex support across all four custom fields, selected-path archiving through the quick-switcher picker, file/folder context-menu download and archive actions, and guaranteed archive temp-file cleanup. Add the **Print note** command and print stylesheet, nested-bullet block embeds that exclude parent/sibling bullets and render in place, full-width tables with more than two columns, image-click image viewing from notes, and viewer Download/View-in-browser actions below media.
- **Networking, mobile, and tests:** add opt-in LAN remote writing (`--allow-remote-write`, desktop/Android checkboxes) that preserves loopback-only access for other local APIs; add self-signed HTTPS serving (`--https`) and HTTPS-compatible Origin checks; add Android notification Start/Stop actions and a LAN-start QR dialog; keep the Android vault-selector button in the left sidebar, hide sidebar resize controls when space is limited, and auto-show the LAN QR dialog once on web startup. Extend `tests/browser.mjs`, property tests, and self-signed HTTPS/remote-write coverage.
- **Fast frontend simulation harness:** add `tests/sim.mjs` with an in-process Node mock backend and real `src/assets/` Playwright scenarios (`npm run test:sim`, `npm run test:sim:unit`) covering search operators/regex, quick switcher, settings/hidden files, archive/dialog/downloads, context menus, note/viewer layout, mobile layout, and mock APIs without Cargo or the VaultLite binary; fix hidden-file tree CSS specificity and wire the unit check into `scripts/check.sh`.
- **Proof-driven hardening:** fixed counterexamples found by the swarm audit: bounded Bases ternary/formula/evaluation recursion and total-order sorting, BOM/frontmatter parity, stale navigator snapshots after empty-folder changes, destination-symlink overwrite protection and case-insensitive protected paths, concurrent note-cache stale insert race, missing index-page landing fallback, code-span/fence masking (multi-line inline, indented, blockquote/list fences, escaped ticks), callout interruption, nested/ordered task extraction, search wildcards/match-case/negated-group/mode-prefix semantics, and Android foreground-service start race, SAF atomic import, deletion sync, traversal checks, and WebView scheme allowlist.
- **Performance:** snapshot-backed Bases frontmatter/tags/stamps with lazy simple-view row construction (eliminating the large-vault frontmatter-cache thrash), total-order comparator, cached per-revision search queries, single-pass search occurrence counting, precomputed watch interval helper; add deterministic benchmark harness. Measured on a 5,000-note debug fixture: cold/warm default Base ~256×/~284× faster, repeated search ~217×, filtered/formula Base ~18×; sub-millisecond endpoints are already at the HTTP/syscall floor.
- **Agent-context audit and executable guardrails:** removed the stale `docs/agent-context-audit.md`; tightened `AGENTS.md` (812 B), `ARCHITECTURE.md` (11.5 KB), and contributor docs; added `scripts/agent-context-audit.mjs` with token-cost reporting, per-rule proof mapping, and 12 kill-tested `verify-docs` mutations; strengthened `verify-docs` (routes, real `#[test]` names, workflow toolchain pins, exact Playwright pin, browser watched-source completeness, `qrcode` pin).
- **Regression/property coverage:** added tests for Bases recursion/BOM/order/warnings/size caps, Markdown code/callout/task edge cases, search wildcards/modes/revision cache, directory-aware nav, sandboxed active responses, embed escaping, symlink/case file safety, watch/homepage/archive-expiry guards, raw-HTML policy, and default loopback bind.
- **Read-only mode:** add `--read-only`, the desktop launcher checkbox, and the Android launcher checkbox. The server embeds `"readOnly":true`, rejects `/api/note/*` and `/api/files/*` with `403 Vault is read-only`, and the browser hides file tools, disables edit controls, shows a **Read-only** badge, and reports blocked actions.
- **Obsidian-style search and tags:** replace implicit-token search with a bounded operator parser supporting `file:`, `path:`, `tag:`, `content:`, `task:`, `task-todo:`, `task-done:`, quoted phrases, `-` negation, `OR`/`|`, `AND`, parentheses, wildcards, and `match-case`/`ignore-case`; return highlight `terms` to the browser. Extract frontmatter `tags`/`tag` and inline `#tags` (masking code), add a **Tags** panel with counts, clickable inline tags, and `/tags-data`.
- **Complete Bases viewer:** add `src/bases.rs` with YAML filter trees/expressions, formulas with cycle guards, `file.*`/`note.*`/`formula.*` evaluation, string/list/date helpers, display names, multi-property sorting, grouping, limits, editable view tabs (`?view=N`), table/list/card/kanban rendering, and escaped warnings for invalid bases.
- **File management with safety rails:** add toolbar/command/context-menu actions and token-protected `/api/files/create|rename|move|delete` endpoints. Reject traversal, `.obsidian`/`.git`, symlinks, invalid names, and overwrites; serialize with saves; move deleted items to a timestamped trash folder (`VAULTLITE_TRASH_DIR` or `<config dir>/trash`); refresh tree/tags/view afterward.
- **QR codes and network info:** generate dependency-light QR SVGs and an HTML QR page (`/qr`, `/qr.svg`) for the LAN (or local) URL, expose `/network-info`, and add a **Show LAN QR code** dialog/command. Uses the cached `qrcode` crate without image/SVG features.
- **Android foreground server and SAF:** move server ownership to a foreground `VaultLiteServerService` with an ongoing notification, Stop action, and notification permission handling; mirror non-local Storage Access Framework trees into app-private storage with a **Sync SAF** write-back action; propagate the read-only setting to the bundled server.
- **Docs and tests:** document new routes, env vars, CLI option, commands, Android behavior, and add Rust tests for read-only guards, search operators/tags/tasks, file safety/trash/API, and Bases filters/formulas/views/escaping.

## [1.1.3] - 2026-12-27

- **Security and hardening audit fixes:** validate `Host` (and `Origin` for API calls) to block DNS rebinding; escape block-reference embed fragments; sandbox active HTML/SVG responses; add private `0600` archive temp files with cancel/expiry cleanup; reject `javascript:`/`data:` canvas links; guard archive downloads through a loopback one-time route for Android; enforce safe homepage paths and cross-platform atomic saves; add serialized note saves and content-hash ETags.
- **Markdown and search fixes:** preserve code spans/fences during link rewriting and indexing; keep `.markdown` notes supported; fix code-fenced callouts and bound callout recursion; decode heading entities and percent-encoded fragments; make heading IDs globally unique; fix angle-bracket destinations, localhost routes, extensionless image/link handling, frontmatter parsing, and Unicode search snippets.
- **Frontend and platform fixes:** prevent typing during save from being discarded; fix popstate double prompts, malformed hash handling, stale/mobile drawer and search states, macOS Option shortcuts, shortcut validation/duplicates/quote round-trips, canvas resize padding, graph hover/zoom controls, Android 10 storage permissions, and Android archive downloads.
- **Tooling and test fixes:** install Clippy with the pinned toolchain; make Android NDK detection portable to macOS; fix prerelease release comparison and release README verification; check all invariant-table tests; pin browser-test dependency resolution; harden browser/property tests for Windows, macOS, launch failures, listener identity, stale binaries, and range rejection.

## [1.1.2] - 2026-12-27

- **Agent-facing audit and executable safeguards:** shrink `AGENTS.md` (~62%) and `ARCHITECTURE.md` (~61%) by moving checklists and policies into `scripts/check.sh`, `scripts/verify-docs.mjs` (command IDs, env vars, routes, invariant test names, toolchain pins, workflow constraints, context budgets), `tests/browser.mjs` (stale-binary and listener-leak guards), and `src/property_tests.rs`; add `docs/agent-context-audit.md` and point README command tables at their command IDs.
- **Property tests for historical bugs and invariants:** deterministic property suites cover URL encoding/escaping, spaced/dotted targets, heading/block/PDF fragments, Obsidian code/comment/highlight handling, callout/embed ordering, search ranking/truncation, snapshot/save rebuild equivalence, cache invalidation/bounds, range/download headers, archive filters/ZIP integrity, preferences/ports/backups/atomic writes, shortcut config, and API guards.
- **Fixes found by the invariant audit:** `safe_join` now rejects decoded absolute paths; the rendered-note cache is cleared when the vault file set changes so links/embeds cannot go stale; TOC window/document/ResizeObserver listeners are removed on fragment navigation; backup filenames use nanosecond timestamps with a collision suffix; embed placeholders use a per-render nonce checked against source text; the launcher drops an invalid saved `last_vault`.
- **Search performance:** cache lowercased note bodies, scan each body once for the first/capped match count, and build snippets/JSON only for the top 60 results. On a 2,001-note/3.2 MB synthetic vault, broad/repeated search is ~2.5–5× faster than `v1.1.1` with ~3 MB additional RSS (see README benchmarks).

## [1.1.1] - 2026-12-21

- **Android vault selector:** hide the native vault/port launcher controls once the bundled server opens in the WebView, and expose them again from an Android-only left-side folder button or the **Show or hide vault selector** command palette command via a `vaultliteAndroid` JavaScript bridge. Relaunching the app shows the selector again and never auto-opens the last vault.
- **Archive and download vault:** add an `Archive and download vault` command with **Notes only**, **All media & attachments**, **Whole vault (including .obsidian)**, and **Custom extensions** options. Custom mode shows include/exclude extension fields (space/comma separated; empty include/exclude means whole vault; excludes override includes). Archives are built in the background as standard stored ZIPs with scanning/archiving/finalizing/downloading progress, token-protected POST endpoints, and automatic cleanup.
- **Built-in file viewers:** add a file fallback page for unsupported files with **Download** and **View in browser** actions; render PDF viewer pages, inline video/audio players with Range-request media streaming, and a code/text viewer with lightweight dependency-free syntax highlighting for common languages. Add `/media/<path>` inline streaming and `/download/<path>` attachment downloads.
- **Download current file/note:** add a toolbar download button and `Download current note or file` command palette command; viewer pages also include direct Download and View in browser buttons.
- **Rendering/indexing micro-optimizations:** stream full-page HTML from shared static/dynamic chunks instead of concatenating the entire CSS/JS/nav/page into a new allocation, cache lowercase note titles/paths in the parsed-note cache, and deduplicate link targets with sorted vectors instead of allocating a `HashSet` per note.
- **Interactive shortcut editor:** add an `Edit keyboard shortcuts` command that opens an overlay to record or clear key bindings, validates chords and duplicates, saves `commands.conf` via `POST /api/commands`, and applies changes live without restarting.

## [1.1.0-preview.1] - 2026-12-21

- **Live vault watching and incremental indexing:** poll vault metadata (`VAULTLITE_WATCH_MS`, default 1000 ms), reuse parsed links/search text for unchanged Markdown files (and reuse the vault index/navigator cache when only file contents changed), use a single-file fast path for saves, atomically swap coherent vault snapshots, and expose `/revision` plus `/fragment/nav`. The browser refreshes the tree and current view automatically when files are edited, added, or removed, and reloads/marks the editor appropriately.
- **Full-text note search:** add `/search?q=...` over the incrementally maintained in-memory text index with title/path/body ranking, Unicode case-insensitive matching, and snippets. The navigator search box now shows highlighted content matches alongside fuzzy filename filtering (`Enter` opens the first match).
- **Hardened edit mode:** dirty-edit confirmation for in-page navigation, popstate, tab close, and exit; `Ctrl/Cmd+S` works from anywhere while editing; atomic writes (temp + rename, preserving permissions; optional fsync via `VAULTLITE_FSYNC_SAVES`); ETag conflict detection with overwrite confirmation; pre-save backups in `<config>/backups/` (newest 50); and a Markdown formatting toolbar (heading/bold/italic/code/link/list/quote, plus `Ctrl+B`/`Ctrl+I`).
- **Obsidian syntax coverage:** support `[[Note#^block-id]]` links and `![[Note#^block-id]]` embeds via inline `^block-id` anchors; nested heading paths (`[[Note#Parent#Child]]`) and setext headings; `==highlight==` to `<mark>`; `%%comments%%` hidden outside code; and PDF `#page=` fragments with inline `![[doc.pdf#page=3]]` iframe embeds.
- **Graph scalability and controls:** move large-graph force layout (>140 nodes) to a Web Worker with main-thread fallback; add file-type, folder, and **Orphans** filters; add a persisted 1–3 hop depth selector for the local graph; cache local-graph theme colors and batch node drawing.
- **Performance and memory:** skip per-file canonicalization while indexing, reuse parsed note cache across live refreshes, build link/search indexes off the request path, and make note/frontmatter cache limits configurable with `VAULTLITE_NOTE_CACHE_MB` and `VAULTLITE_FRONTMATTER_CACHE_MB`; add `VAULTLITE_CONFIG_DIR` override.
- **Desktop launcher process split:** run the vault server as a child process (`--no-open`, `VAULTLITE_HEADLESS`) with deterministic kill/wait shutdown, keeping server parsing, caches, and watcher state isolated from the GUI process.
- **Android polish:** add a document-tree folder picker (`Pick…`) that resolves local storage paths, **Open in browser** and **Share LAN link** buttons, a vector launcher icon, and optional release signing via keystore environment variables/secrets; the Release workflow signs with a base64 keystore secret when configured and otherwise builds the debug APK.
- **Engineering quality:** add Rust HTTP route integration tests, search/incremental-refresh/conflict-save tests, Obsidian syntax regression tests, and path-traversal/invalid-path/symlink-escape tests; add `tests/browser.mjs` Playwright coverage (search, editing, live refresh, graph filters, local graph depth, media backlinks, mobile drawers, accessible names) and run it in CI.

## [1.0.2] - 2026-12-19

- Fix Obsidian heading syntax: `![[Note#Heading]]` now embeds only that heading section (including nested subheadings), `[[Note#Heading]]` and `[[#Heading]]` links use slug anchors with readable labels, and Markdown `#Heading` fragments normalize to matching anchor ids.
- Include images, PDFs, canvases, Bases, and other media in backlink/outgoing lists, full graph nodes/edges, local graphs, and image-view backlinks; graph node clicks route by file type.

## [1.0.1] - 2026-12-19

- Add optional raw Markdown edit mode: toggle from the right-sidebar pencil button, **Toggle edit mode** palette command, or `Alt+E`; edit in the reading pane with Save/Cancel, `Ctrl/Cmd+S` save, `Escape` cancel, cache invalidation, and background backlink/graph refresh via token-protected loopback-only `POST /api/note/<path>`.
- Fix Obsidian callouts whose body uses lazy continuation lines (unquoted text following the callout header until a blank line), keeping that text inside the callout box.

## [1.0.0] - 2026-12-19

- **VaultLite 1.0:** add the interactive full-vault graph view with grid-accelerated force layout, batched canvas rendering, pan/zoom up to 16×, draggable nodes, search highlighting, click-to-open, toolbar button, and `Alt+G`.
- Add the right-sidebar **Local graph** panel above the TOC with wheel zoom up to 16×, drag-to-pan, a **Fit** reset, hover labels, click-to-open, and `Alt+Shift+G`; it stays available on every view with a placeholder when no note is open.
- Keep the TOC sidebar and its toggle button visible on every view (Canvas, Bases, images, graph, landing), and fix the mobile right-sidebar drawer, custom port selection, and non-Obsidian folder confirmation warning.
- Fix Markdown links after wiki embeds inside callouts and other adjacent lines by deferring embedded HTML until after Markdown rendering.
- Improve performance and memory: compact file indices for vault/backlink maps, bounded 1 MiB frontmatter and 8 MiB note caches, faster keep-alive responses, batched graph drawing, opt-in LAN access with warning and LAN link, Android APK packaging, and benchmark documentation.

## [0.12.0-preview.1] - 2026-12-19

- Keep the right sidebar (table of contents) and its toggle button visible on every view, including Canvas, Bases, images, graph, and the landing page, showing a “No headings” placeholder when there is no outline.
- Fix Markdown links after wiki embeds inside callouts (and other adjacent lines) by keeping embedded image/asset HTML behind post-render tokens instead of starting a raw HTML block that swallowed following Markdown.
- Add the Local graph panel above the right-sidebar TOC: toggle from the sidebar button, palette command, or `Alt+Shift+G`; shows up to 80 direct neighbors on a lightweight static radial canvas with click-to-open; selection persists across views.
- Speed up graph rendering with batched canvas paths and faster layout settling, increase maximum zoom to 16×, and space graph nodes further apart.

## [0.11.0-preview.1] - 2026-12-19

- Add the interactive graph view: canvas-rendered notes/links with grid-accelerated force layout, pan/zoom, node dragging, search highlighting, click-to-open, graph icon button, `open-graph` palette command (`Alt+G`), and lazily cached `/graph-data` JSON built from the backlink index.
- Add a custom port field to the desktop launcher and Android app (`0` keeps automatic free-port selection).
- Allow non-Obsidian folders (no `.obsidian` directory) in the desktop launcher and Android app after a one-time warning/confirmation dialog.
- Fix the mobile right sidebar: the table of contents now opens as a slide-in drawer with a backdrop from the toolbar button or palette command, mutually exclusive with the left navigator drawer.
- Reduce memory usage: store file indices instead of cloned paths in the vault index and backlink maps, cap the frontmatter cache at 1 MiB with FIFO eviction, and lower the rendered-note cache cap from 32 MiB to 8 MiB.

## [0.10.0] - 2026-12-19

- Add opt-in LAN access via `--lan` or the desktop launcher's **Allow LAN access (0.0.0.0)** checkbox: binds `0.0.0.0`, shows a security warning, prints the LAN link with the detected device IP, and keeps `/api/*` controls loopback-only.
- Add Android APK packaging: a WebView app (`android/`) launches the bundled Rust CLI server for a selected vault folder, with `scripts/build-android.sh`, an Android CI workflow, and APK release assets for `arm64-v8a` and `x86_64`.
- Enable `TCP_NODELAY` on the local listener so keep-alive responses no longer stall ~40 ms on delayed ACKs; bind the server listener directly instead of probing a port first.
- Assemble the page shell in one pass instead of repeated full-document placeholder replacements, stream `/file/` and `/asset/` downloads from disk, and share cached note HTML/title via `Arc` without cloning.
- Cache parsed Bases frontmatter by file size and mtime and read each file's metadata once per render instead of per cell; escape HTML in a single pass.
- Precompute normalised search words and query tokens once per file search instead of recomputing them for every file on each keystroke.

## [0.9.0] - 2026-11-12

- Fix the right sidebar layout so the table of contents always occupies its own grid column and cannot overlap the note or the top control rail.
- Dock the heading sidebar to the right viewport edge as a full-height panel, matching the file navigator's positioning.
- Keep the right-sidebar reopen button in the top-right control rail when the sidebar is hidden.
- Add a read-only `.canvas` board viewer with text, group, file, and link nodes plus curved edges, zoom, and fit-to-view controls.
- Render basic Markdown in canvas text nodes and allow dragging the board with the left mouse button to pan.
- Support `![[Note]]` and `![[Note.md]]` embeds with depth, size, and direct/indirect recursion guards.
- Let the right sidebar be widened or narrowed like the left sidebar, and add a toggle that collapses the table of contents to level 1 headings.
- Make dark theme the default for new visitors.
- Replace the filename filter with ranked fuzzy search: subsequence matching across the full name, typo tolerance, multi-word and folder-path matching, and best-match ordering. The command palette uses the same ranking.
- Highlight the active table-of-contents heading while scrolling, and keep the clicked heading pinned below the top rail while lazy images settle.
- Add expand/collapse arrows to table-of-contents sections.
- Swap the right-sidebar width buttons so the wider control comes first.
- Make canvas zoom keep the point beneath the cursor fixed.
- Add a palette command to toggle justified paragraph text.
- Add `ARCHITECTURE.md` documenting the server, rendering pipeline, front-end modules, workflows, and implementation quirks.
- Expand a heading's outline section when the heading itself is clicked.
- Fix outline arrows so collapsed sections reliably expand again, including clicks on the arrow icon.
- Swap the arrow icons on the right-sidebar width buttons and widen the sidebar's default width by 30%.
- Give both sidebars the same default width, and keep the right-sidebar reopen button visible just left of the command palette button while the sidebar is hidden.
- Rename the outline option to “Collapse all headings to level 1”. Collapsing a heading now cascades to its subtree so each expansion reveals only the next level, while all headings stay expanded by default.
- Add palette commands to copy the current note, open it in Obsidian, open the VaultLite config folder, and exit VaultLite while stopping the server.
- Add a configurable command palette (`Ctrl+P`) and file search shortcut (`Ctrl+O`).
- Add editable keyboard bindings in `commands.conf`, with `Alt+Z` for the left sidebar and `Alt+X` for the right sidebar by default.
- Add responsive mobile support: off-canvas navigator with backdrop, stacked TOC and backlinks, touch-sized controls, and no horizontal overflow.
- Make the file tree more compact and replace emoji icons with an inline SVG icon set.
- Split the browser assets out of `main.rs` and add command-line tests for shortcut configuration.
- Add an Obsidian-style open control to the top-right corner of every embedded note, with the Lucide `maximize-2` icon, that opens the source note.
- Keep the outline clear of the fixed top-right controls by reserving extra space below the control rail.
- Make the right-sidebar toggle the far-right control in the global toolbar, so the command palette is no longer rightmost, and let it open and close the panel in one place.
- Add a `Release` GitHub Actions workflow that bumps the version, promotes the unreleased changelog, tags the commit, builds all platform archives, and publishes a GitHub Release using that version's changelog section.
- Test the release helper scripts in CI, run Clippy with warnings denied, and validate the browser JavaScript syntax.

## 0.8.9

- Resolve Obsidian note links when the note name itself contains periods (for example, `[[Project.v2]]` → `Project.v2.md`).

# Changelog

## 0.8.3

- Refine callout layout: vertically center icons and reduce the oversized left accent stripe.


## 0.8.2

- Build the Windows desktop launcher with the GUI subsystem to avoid an unwanted terminal window.
- Reattach or allocate a console for explicit Windows CLI mode.
- Use Eframe 0.30 to avoid the newer dependency set requiring Rust 1.88.
- Remove unused direct URL, IDNA, and image dependencies.
- Pin the Rust toolchain to 1.87.0 and prefer MSRV-compatible dependency resolution.
- Add GitHub Actions CI for pull requests and main-branch pushes.
- Improve cross-platform release packaging and generated release notes.

## 0.8.4

- Fix native homepage file picker filter argument for tinyfiledialogs.

- Added native Markdown homepage file selection.
- Added one-click recent vault and homepage selections.
- Remember the last vault, homepage, and up to eight recent entries across launches.
- Start the native folder picker in the last-used vault location.

## 0.8.5

- Resolve Markdown links and image embeds whose filenames contain spaces.
- Start all file-tree folders collapsed by default.

## 0.8.6

- Fixed launcher preference serialization to write real line breaks, restoring recent-vault persistence.
- Validate selected folders by requiring a `.obsidian` directory before accepting or remembering them.
- Revalidate saved recent vaults on startup and when selected.

## 0.8.7

- Fix Rust character literal syntax in Markdown destination parsing.

## 0.8.8

- Fix `Default` derive placement for launcher preferences.
- Pass owned Markdown link destinations by reference to resolver helpers.
