# VaultLite architecture

VaultLite is a single Rust binary crate: a native launcher and local HTTP server for an Obsidian vault, with a hand-written browser UI embedded at compile time via `include_str!`. There is no front-end build step. The machine-checkable contracts in this document are verified by `node scripts/verify-docs.mjs`; `scripts/check.sh` runs all repository checks.

## Repository map

| Path | Purpose |
| --- | --- |
| `src/main.rs` | Server, vault index/snapshot, renderers, archive jobs, file viewers, file-management helpers, tags/search, QR/network endpoints, CLI/GUI launcher. |
| `src/bases.rs` | Obsidian Bases YAML parser, expression evaluator, filters/formulas/sorting/grouping, and table/list/card/kanban renderer. |
| `src/config.rs` | Palette command IDs/default bindings, `commands.conf` parsing/saving/validation. |
| `src/assets/page.html` | HTML shell, SVG sprite, dialog markup, `__TITLE__`/`__CSS__`/`__NAV__`/`__CONTENT__`/`__CONFIG__`/`__JS__` placeholders. |
| `src/assets/app.js` | Browser behaviour: navigation, search, TOC, graph, editing, archive, shortcuts. |
| `src/assets/app.css` | Theme variables and responsive layout. |
| `src/property_tests.rs` + tests in `src/main.rs`/`src/config.rs` | Deterministic property and regression tests. |
| `tests/browser.mjs` | Playwright browser regression suite. |
| `scripts/check.sh` | Local/CI check entry point (Rust + JS syntax + docs contracts). |
| `scripts/verify-docs.mjs` | Executable checks for commands, env vars, routes, invariants, toolchain pins and workflow constraints. |
| `scripts/prepare-release.mjs`, `verify-release.mjs`, `changelog-section.mjs` | Dependency-free release helpers. |
| `android/` | Gradle WebView app launching the bundled Rust server binary; foreground server service and SAF mirror. |
| `.github/workflows/` | CI, Android APK, and tag/manual Release workflows. |
| `docs/agent-context-audit.md` | Context-cost inventory and prose-to-guardrail audit. |

## Runtime modes

- **No arguments:** `run_gui()` starts the eframe launcher, remembers vaults/homepages in `launcher.conf`, warns for folders without `.obsidian/`, and runs the server as a child process (`--vault`, `--index`, optional `--lan`, `--read-only`, `--port`, `--no-open`, `VAULTLITE_HEADLESS=1`). `ChildServer` kills and waits for the child on stop/drop.
- **CLI arguments:** `run_cli()` serves until interrupted. `--lan` binds `0.0.0.0`, prints `LAN_WARNING` and the detected LAN URL; the default bind is `127.0.0.1`. `--read-only` sets `AppState.read_only`, embeds `"readOnly":true` in the page config, and rejects `/api/note/*` and `/api/files/*` mutations with `403 Vault is read-only`. `TCP_NODELAY` is set on the listener.
- **Android:** CLI-only server embedded as `libvaultlite.so`. `MainActivity` shows the launcher panel (folder/port, LAN, read-only), exposes the `vaultliteAndroid.toggleLauncher()` bridge, and hands server ownership to `VaultLiteServerService`: a foreground service with a low-importance notification channel, ongoing URL notification, and Stop action that keeps the child process alive in the background. Local-storage SAF trees resolve to filesystem paths; other SAF trees are mirrored under app-private storage by `SafVault` and written back with **Sync SAF**. Relaunch reconnects if the service is active but otherwise never auto-opens the last vault.

## HTTP surface

`respond` dispatches read routes; `respond_api` handles state-changing endpoints.

| Route | Behaviour |
| --- | --- |
| `/` | Configured index note, or empty landing page. |
| `/note/<path>` | Full note page (Markdown only). |
| `/file/<path>` | Type-aware viewer: Markdown/Base/Canvas pages; PDF/video/audio/code viewers; unsupported-file fallback with Download/View in browser. |
| `/image/<path>` | Standalone image page. |
| `/base/<path>?view=N` | Obsidian Bases viewer with view tabs (`?view=N`), filters, formulas, properties/display names, sorting, grouping, limits, and table/list/card/kanban rendering. |
| `/canvas/<path>` | Canvas board shell; board data comes from `/canvas-data/<path>`. |
| `/media/<path>` | Raw inline file stream with `Content-Disposition: inline` and single-range `206` support. |
| `/download/<path>` | Attachment download with a safe UTF-8 `Content-Disposition` filename. |
| `/asset/<path>` | Inline image bytes for embeds and previews. |
| `/graph` | Full graph page shell. |
| `/fragment/<kind>/<path>?view=N` | Content-only fragment for in-page navigation (`kind` is note/image/base/canvas/file); Bases fragments preserve `?view=N`. |
| `/fragment/graph` | Content-only graph fragment. |
| `/fragment/nav` | Content-only navigator tree for live refresh. |
| `/canvas-data/<path>` | Raw `.canvas` JSON. |
| `/graph-data` | Cached full graph JSON (`202` while indexing). |
| `/local-graph/<path>?depth=1..3` | Local graph JSON, clamped depth, max 80 neighbors (`202` while indexing). |
| `/search?q=...` | JSON search (`202` while indexing) with operators (`file:`, `path:`, `tag:`, `content:`, `task:`, `task-todo:`, `task-done:`, quotes, `-`, `OR`/`|`, `AND`, parentheses, `*`/`?`, `match-case`/`ignore-case`) and highlight `terms`. |
| `/tags-data` | JSON `{tags:[{tag,count}]}` from the live snapshot. |
| `/network-info` | JSON `{localUrl,lanUrl,readOnly}` for the active server. |
| `/qr.svg` | SVG QR code for the LAN URL when LAN is enabled, otherwise the local URL. |
| `/qr` | HTML page showing the QR code and target URL. |
| `/revision` | JSON `{revision, ready}` for live refresh polling. |
| `/raw/<path>` | Raw Markdown with `ETag` (used by Copy note and edit mode). |
| `/backlinks/<path>` | Backlink/outgoing-link HTML (`202` while indexing). |
| `/archive-download/<job_id>` | Loopback-only one-time archive download for Android/system-browser handoff. |
| `/api/note/<path>` | Save existing Markdown (ETag/`If-Match` conflict checks, atomic write, backup, snapshot refresh); rejected in read-only mode. |
| `/api/files/create` | JSON `{kind:"note"\|"folder",folder,name,content?}`; creates a Markdown note or folder. |
| `/api/files/rename` | JSON `{path,name}`; renames a vault file or folder. |
| `/api/files/move` | JSON `{path,folder}`; moves a vault file or folder. |
| `/api/files/delete` | JSON `{path}`; moves a file or folder to the trash (`VAULTLITE_TRASH_DIR` or `<config dir>/trash`). |
| `/api/archive` | Start background ZIP archive job. |
| `/api/archive/status` | Poll archive stage/progress (`scanning`/`archiving`/`finalizing`/`ready`/`error`). |
| `/api/archive/download` | Stream completed ZIP and remove the job/temp file. |
| `/api/archive/cancel` | Cancel an archive job and remove its temp file. |
| `/api/commands` | Validate and save shortcut bindings to `commands.conf`, return fresh config JSON. |
| `/api/open-config-folder` | Open the config directory in the OS file manager. |
| `/api/quit` | Respond, then exit the server process. |

All vault paths pass through `safe_join`: decode percent escapes, reject absolute paths and `..` components, canonicalize, and require the result to stay under the canonical vault root. Links are built with `url_path` (`NON_ALPHANUMERIC`, so even `.` is `%2E`). Raw `/file/` and `/asset/` responses stream from disk; full pages stream chunks through `PageReader` instead of copying the whole shell.

### API safety

Every `/api/*` route is POST-only, accepts only loopback remote addresses, requires the per-session `X-VaultLite-Token` matching `session_token()`, rejects cross-origin `Origin` headers, and every request requires a valid `Host` header (loopback name or IP literal) to block DNS rebinding. Read-only mode rejects note and file mutations with `403`. Note saves enforce an existing Markdown path inside the vault, `MAX_EDIT_BYTES`, optional ETag match, and `X-VaultLite-Force: 1` override; saves are serialized in-process with file operations through `save_lock`. File management validates vault-relative JSON paths, rejects `.obsidian`, `.git`, symlinks, traversal, NUL/control/forbidden name characters, protected destinations, and overwrites, and rebuilds the snapshot after each change. Archive jobs stay in memory with process-unique `0600` temp ZIP files, stop cooperatively on cancel, and are removed on download/cancel/one-hour expiry. QR SVG generation uses only static module paths derived from the configured URL.

### Archive writer

`ArchiveFilter` presets: `notes` (`.md`/`.markdown`, hidden skipped), `media` (non-note files with non-empty extensions, hidden skipped), `whole` (all non-symlink files including dotfiles), `custom` (case-insensitive include/exclude extension sets; empty include means all files including dotfiles; excludes win). The writer emits stored ZIP entries with CRC32, data descriptors, UTF-8 name flag, central directory and EOCD, rejecting archives over 4 GiB or 65,535 files. Markdown rendering treats `.md` and `.markdown` files alike, masks code spans/fences from link rewriting, decodes heading entities for slugs, bounds callout recursion, and substitutes callout/embed HTML after Markdown parsing.

## Vault snapshots, caches, and search

`AppState` owns one `RwLock<Arc<VaultSnapshot>>`. A snapshot bundles the `VaultIndex`, prebuilt navigator HTML, file stamps (length + mtime), compact backlink maps keyed by file indices, search entries, lazy `OnceLock` graph JSON, readiness flag and monotonic revision. Requests use one snapshot so indices never mix across file-set changes.

- `rebuild_snapshot` scans metadata once, reuses `ParsedNote` entries (links, body, lowercased body/title/path, extracted frontmatter/inline tags, and task items) for unchanged stamps, then rebuilds maps/search/tags from the cache. It reuses the index/nav data when the file set is unchanged. A file-set change invalidates `NoteCache` because cached HTML can contain links/embeds that resolve differently after additions/removals/renames.
- `refresh_after_save` is the save fast path: parse only the saved note, update its stamp and rebuild the link/search/tag maps with a new revision. Tags mask fenced/inline code and skip markdown link fragments; frontmatter `tags`/`tag` values and inline `#tag` values are normalized lowercase and counted into `VaultSnapshot.tags`.
- The watcher polls every `VAULTLITE_WATCH_MS` (clamped minimum 100 ms, default 1000 ms) and calls `rebuild_snapshot`. The browser polls `/revision` and refreshes nav/current view.
- `NoteCache` (default 8 MiB, `VAULTLITE_NOTE_CACHE_MB`, FIFO) stores shared title/html `Arc<str>` entries keyed by path+stamp. Notes with Markdown embeds bypass the cache. `FrontmatterCache` (default 1 MiB, `VAULTLITE_FRONTMATTER_CACHE_MB`, FIFO) caches parsed frontmatter. Setting a limit to `0` disables that cache.
- Search parses a bounded AST with implicit/`AND`, `OR`/`|`, `-` negation, parentheses, quoted phrases, field operators (`file`, `path`, `tag`, `content`, `task`, `task-todo`, `task-done`), wildcards, and case flags. It ranks matches, truncates to 60 results before building snippets/JSON, and returns escaped JSON with match `terms`. Frontmatter YAML is cached as both rendered properties and parsed mappings (`cached_frontmatter_data`) for Bases.

## Rendering pipeline

`render_note` order matters:

1. `split_frontmatter` separates YAML-ish properties from the body.
2. `preprocess_obsidian` removes `%%comments%%` (including multiline), turns `==highlights==` into `<mark>`, and converts trailing `^block-id` markers into inline `<span id="^block-id">` anchors, leaving fenced/inline code intact.
3. `rewrite_wikilinks` resolves wiki links and embeds. Heading links use slug anchors and nested `#Parent#Child` paths; block refs preserve `#^id`; PDF fragments like `#page=3` stay raw. Markdown embeds become placeholders keyed by a per-render nonce so embedded HTML is substituted later without polluting the TOC or swallowing following Markdown.
4. `rewrite_markdown_paths` resolves relative Markdown links/images and local `/file/`/`/note/` URLs without altering ordinary web links.
5. `render_markdown_fragment` uses pulldown-cmark (tables, strikethrough, task lists, footnotes), converts callouts (including unquoted lazy continuation lines until a blank line), and renders headings/images.
6. Headings get deduplicated slug ids and feed the TOC; `apply_embeds` then substitutes embed HTML.
7. `page_chunks` streams template/static/shared/owned chunks with known length; `PageReader` copies chunks into the HTTP response without joining the shell.

`EmbedScope` enforces canonical-path recursion detection, `MAX_EMBED_DEPTH = 8`, and shared `MAX_EMBED_BYTES = 4 MiB`; failures render notices such as “Recursive embed stopped.” / “Embed depth limit reached.” / “Embed size limit reached.”.

`bases.rs` parses `.base` YAML views/formulas/properties/filters and evaluates a small expression language over `file`, `note`, and `formula` roots (comparisons, arithmetic, booleans, `if`, string/list methods, date helpers) with formula cycle/depth guards. Invalid YAML/filters/formulas render warnings instead of failing the request; every cell is escaped.

## Front-end architecture

`app.js` is a single IIFE organized by sections: storage/theme, sidebars/TOC controls, tree/fuzzy search + server content search (server `terms` highlighting), tags panel/clickable inline tags, read-only UI guards, QR dialog, file-management context menu/commands, backlinks, canvas, graph (main-thread layout or Web Worker for larger graphs, filters, cleanups via `AbortController`/observers), local graph, edit mode (formatting toolbar, ETag conflicts, dirty guards, live refresh), archive dialog, code highlighting, shortcut editor, command palette/shortcuts, in-page navigation and live updates.

- `setupToc` owns outline collapse/active-heading state and removes its window/document/ResizeObserver listeners on every re-run; fragment navigation must keep listener counts bounded.
- Graph/local-graph initializers clean up observers/workers/listeners; note/search/canvas snippets are built with DOM text APIs, not `innerHTML`.
- Command IDs are declared in `DEFAULT_BINDINGS` and handled in `app.js`; `render_template` derives the template command list from `DEFAULT_BINDINGS`.

## Commands, configuration, and releases

`commands.conf` (path overridable with `VAULTLITE_COMMANDS_FILE`) is read at startup; unknown command IDs are ignored and invalid shortcuts keep defaults. The shortcut editor and `POST /api/commands` validate bindings through `UiConfig::validate_bindings`, save via `config::save_bindings`, and apply config JSON live.

Releases use semantic tags `vX.Y.Z`. `scripts/prepare-release.mjs <version>` atomically updates `Cargo.toml`, `Cargo.lock`, README heading and promotes non-empty `## Unreleased` changelog entries; `verify-release.mjs <tag>` checks agreement and `changelog-section.mjs` prints release notes. The Release workflow supports manual dispatch and tag pushes, builds Linux/Windows/macOS Intel/macOS Apple Silicon + Android artifacts, and publishes them. Toolchain pins, CI invocation of `scripts/check.sh`, and non-retired runner images are asserted by `scripts/verify-docs.mjs`.

## Enforced invariants

| Area | Invariant | Tests |
| --- | --- | --- |
| Paths | Percent encoding round-trips; `safe_join` rejects absolute/traversal/NUL/symlink escapes and never leaves the vault root. | `property_encoded_paths_round_trip_and_safe_join_confines_paths`, `safe_join_rejects_traversal_invalid_paths_and_symlink_escapes` |
| Escaping | `esc`/`json_escape` round-trip arbitrary text without raw markup or control characters. | `property_html_and_json_escaping_round_trip_without_raw_markup`, `json_escapes_html_script_delimiters` |
| Markdown paths | Destinations with spaces/angle brackets/titles parse safely; dotted and spaced note/image targets resolve case-insensitively. | `property_markdown_destinations_and_rewriting_preserve_spaced_paths`, `property_dotted_and_spaced_targets_resolve_case_insensitively` |
| Embeds | Depth, cycle and byte budgets stop expansion; literal token-like text is not substituted. | `property_embed_depth_cycles_budget_and_token_text_are_bounded`, `embedded_notes_render_and_stop_recursion` |
| Headings/blocks | Heading sections include nested subheadings only; TOC ids match unique heading slugs; block refs and PDF fragments render. | `property_heading_sections_slugs_and_toc_ids_are_consistent`, `property_block_references_and_pdf_fragments_render`, `obsidian_heading_embeds_and_links_render_sections_and_anchors` |
| Obsidian syntax | Code spans/fences are not rewritten; comments/highlights/block ids transform correctly; callout continuations stay inside callouts and following Markdown survives embeds. | `property_obsidian_preprocess_never_rewrites_code_or_panics`, `property_callouts_and_embeds_keep_following_markdown`, `callout_lazy_continuation_lines_stay_inside_callout`, `markdown_link_after_embed_in_callout_renders` |
| Search | Ranking, Unicode case folding, snippet boundaries, top-60 truncation and escaping hold; incremental save refresh equals a full rebuild. | `property_search_ranking_casefold_snippets_and_limits_hold`, `property_snapshot_and_save_refresh_match_full_rebuild`, `content_search_matches_case_insensitive_unicode_and_snippets` |
| Caches | File-set changes invalidate rendered notes; caches stay within configured byte limits; stamp changes reload entries. | `property_note_and_frontmatter_caches_invalidate_and_stay_bounded`, `vault_refresh_updates_links_search_and_revision` |
| Files/API | Range requests stay in bounds; download headers contain no raw CR/LF/quotes; archive ZIPs and filters round-trip; preferences/ports/backups/atomic writes are safe; all API routes reject non-POST/missing tokens. | `property_range_parser_and_disposition_headers_are_safe`, `property_archive_filters_and_stored_zip_round_trip`, `property_preferences_ports_backups_and_atomic_writes`, `property_shortcuts_and_template_round_trip`, `property_api_routes_reject_non_post_and_missing_tokens`, `http_routes_serve_search_refresh_and_protect_editing_api` |
| Hardening | Code spans/fences stay literal; headings/fragments/entities stay consistent; `.markdown` links work; callout nesting is bounded; snippets, host validation, archive cancellation, and host/origin checks hold. | `property_markdown_code_masking_headings_and_fragments_hold`, `property_markdown_extension_links_and_frontmatter_hold`, `property_callouts_ignore_code_and_bound_recursion`, `property_snippets_host_validation_and_archive_cancel_are_safe`, `property_http_host_origin_and_archive_get_routes` |
| Workflow tools | Read-only mode blocks mutations/config; search operators, tags, tasks, file-management safeguards/trash, and Bases expressions/views/sorting/escaping hold. | `read_only_mode_blocks_vault_mutations_and_reports_config`, `search_operators_tags_and_tasks_filter_correctly`, `file_management_safety_and_trash_round_trip`, `file_management_api_create_rename_move_and_conflicts`, `bases_filters_formulas_views_sorting_and_escaping` |

## Remaining manual constraints

- Browser tests require a rebuilt debug binary (the suite checks asset/source freshness) and a Playwright Chromium install.
- Android native libraries/APK builds require JDK 17, Android SDK 35, NDK 27.0.12077973 and Gradle 8.9; CI runs that toolchain separately from `scripts/check.sh`.
- On Windows, a running `vaultlite.exe` locks the build output; stop the process you started before rebuilding.
