# VaultLite architecture

VaultLite is one Rust binary: a launcher and local HTTP server for an Obsidian vault with embedded browser assets (`include_str!`) and no front-end build. Executable contracts live in `scripts/verify-docs.mjs`, `scripts/agent-context-audit.mjs`, and the Rust/browser suites; `scripts/check.sh` runs them.

## Layout

- `src/main.rs`: server, snapshots/caches, Markdown renderer, archive jobs, file viewers/management, search/tags/QR, launcher.
- `src/zip_archive.rs`: safe ZIP reader/extractor (stored + deflate, bounded entries/bytes), temp cleanup, `.obsidian` vault-root detection.
- `src/bases.rs`: Bases YAML parser, bounded expression evaluator, filters/formulas/sorting/grouping, HTML renderer.
- `src/config.rs`: command IDs, shortcut parsing/validation/persistence.
- `src/assets/{page.html,app.js,app.css}`: browser shell and UI.
- `src/property_tests.rs` + inline tests + `tests/browser.mjs` + `tests/sim.mjs`: regression, property, Playwright, and mock-frontend suites.
- `android/`: Gradle WebView app, foreground server service, SAF mirror.
- `scripts/`: checks, release helpers, `docker-smoke.sh`; `.github/workflows/`: CI, Android, release, Docker; root `Dockerfile` (multi-stage non-root) and `docker-compose.yml`.

## Runtime modes

- **Desktop launcher:** `run_gui()` remembers recent vault/archive paths and homepages in `launcher.conf`, warns on folders/archives without `.obsidian/`, extracts archives to a private temp folder, and runs the server child with `--vault` (extracted root), `--index`, optional `--lan`/`--read-only`/`--allow-remote-write`/`--https`, `--port`, `--no-open`, `VAULTLITE_HEADLESS=1`. Archives force read-only and disable remote writing.
- **CLI:** `run_cli()` accepts a vault folder or `.zip` archive via `--vault`, serves until interrupted (SIGINT/SIGTERM temp cleanup), and validates `--index` relative to the detected vault root. Default bind is `127.0.0.1`; `--lan` binds `0.0.0.0`, prints warning/LAN URL, and supports `--qr`/TTY QR output. `--read-only` embeds `"readOnly":true` and returns `403 Vault is read-only` for note/file mutations. `--allow-remote-write` lets LAN clients use note/file APIs with the page token; `--https` serves self-signed TLS. Listener sets `TCP_NODELAY`.
- **Android:** `MainActivity` hosts the WebView and JS bridge, starts `VaultLiteServerService` (foreground notification with Start/Stop actions; the web UI handles the one-time LAN QR dialog), accepts folders/SAF trees or ZIP files (copied app-privately, opened read-only), and mirrors non-local SAF trees app-privately; **Sync SAF** writes the mirror back. The service cleans stale `vaultlite-archive-*` temp folders on stop/start.
- **Docker:** entrypoint accepts CLI flags; image serves `/vault` on `8080` with `VAULTLITE_CONFIG_DIR=/config`; Compose publishes `127.0.0.1:8080:8080` and `--lan` binds `0.0.0.0` in-container. Archives stay read-only/temp-extracted.

## HTTP surface

`respond` serves read routes; `respond_api` handles state-changing routes.

| Route | Behaviour |
| --- | --- |
| `/` | Index note if present, else landing page. |
| `/note/<path>` | Markdown note page. |
| `/file/<path>` | Type-aware viewer (Markdown/Base/Canvas pages, PDF/media/code/fallback viewers). |
| `/image/<path>` | Image page. |
| `/base/<path>?view=N` | Bases view tabs with filters, formulas, properties, sorting, grouping, limits. |
| `/canvas/<path>` | Canvas shell; data from `/canvas-data/<path>`. |
| `/media/<path>` | Inline byte stream, single-range `206` support. |
| `/download/<path>` | Attachment download with safe `Content-Disposition`. |
| `/asset/<path>` | Inline image bytes. |
| `/graph` | Graph page shell. |
| `/fragment/<kind>/<path>?view=N` | Content fragment (`note`/`image`/`base`/`canvas`/`file`), preserving Base view query. |
| `/fragment/graph` | Graph fragment. |
| `/fragment/nav` | Navigator fragment. |
| `/canvas-data/<path>` | Raw canvas JSON. |
| `/graph-data` | Cached graph JSON (`202` while indexing). |
| `/local-graph/<path>?depth=1..3` | Local graph JSON, depth clamped, max 80 neighbors. |
| `/search?q=...` | JSON search (`202` while indexing): `file:`, `path:`, `tag:`, `content:`, `task:`, `task-todo:`, `task-done:`, scoped `line:`/`block:`/`section:`, `/regex/`, quotes, `-`, `OR`/`|`, parentheses, `*`/`?`, case modes; returns highlight `terms`. |
| `/tags-data` | JSON tag counts. |
| `/network-info` | JSON `{localUrl,lanUrl,readOnly,allowRemoteWrite}`. |
| `/qr.svg` | QR SVG for LAN URL only (`404` without LAN); `?download=<path>` emits a LAN download-link QR. |
| `/qr` | QR HTML page for LAN URL only (`404` without LAN). |
| `/revision` | `{revision, ready}` for live refresh. |
| `/raw/<path>` | Raw Markdown with ETag. |
| `/backlinks/<path>` | Backlink/outgoing HTML (`202` while indexing). |
| `/archive-download/<job_id>` | Loopback-only one-time archive download. |
| `/api/note/<path>` | Save existing Markdown (ETag/conflict, atomic write, backup); read-only rejects. |
| `/api/files/create` | Create note/folder from JSON `{kind,folder,name,content?}`. |
| `/api/files/rename` | Rename from JSON `{path,name}`. |
| `/api/files/move` | Move from JSON `{path,folder}`. |
| `/api/files/delete` | Move to trash (`VAULTLITE_TRASH_DIR` or `<config>/trash`). |
| `/api/archive` | Start background ZIP archive job. |
| `/api/archive/status` | Poll archive progress. |
| `/api/archive/download` | Download completed ZIP and remove job. |
| `/api/archive/cancel` | Cancel job and remove temp file. |
| `/api/commands` | Validate/save shortcut bindings, return config JSON. |
| `/api/startup-qr` | Atomically return `{show:true}` once per server run for the local device when LAN is enabled. |
| `/api/open-config-folder` | Open config directory in OS file manager. |
| `/api/quit` | Respond then exit. |

Vault paths use `safe_join`: percent-decode, reject absolute/`..`/NUL/symlink escapes, canonicalize, confine under root. Links use `url_path` (`NON_ALPHANUMERIC`, including `.` → `%2E`). Raw `/media/`, `/download/`, and `/asset/` responses stream from disk; full pages stream through `PageReader`.

### API safety

Every `/api/*` route is POST-only, token/Origin/Host checked, and loopback-only except `/api/note/*` and `/api/files/*` with `--allow-remote-write`. `/api/startup-qr` is loopback-only/token-protected with a one-time startup flag. Read-only blocks note/file mutations. File management validates vault-relative paths, rejects `.obsidian`/`.git` (case-insensitively), symlinks, traversal, forbidden names, destination overwrites/symlinks, and serializes saves via `save_lock`; mirror/path operations rebuild directory-aware snapshots. Archive filters support extension/folder regexes and selected paths; jobs use private `0600` temp files deleted on download/cancel/error/expiry. QR SVG paths are static.

## Vault snapshots, caches, search, Bases

- `AppState` holds one `RwLock<Arc<VaultSnapshot>>`. A snapshot bundles the `VaultIndex`, directory list, nav HTML, file stamps, link maps, search entries, tag counts, per-file frontmatter/tags, lazy graph JSON, readiness, and revision.
- `rebuild_snapshot` reuses parsed notes for unchanged stamps and reuses index/nav only when files **and directories** match; file-set changes clear `NoteCache`. `refresh_after_save` reparses one note and rebuilds maps with a new revision.
- Watcher polls `VAULTLITE_WATCH_MS` (minimum 100 ms, default 1000 ms). `NoteCache` (`VAULTLITE_NOTE_CACHE_MB`, default 8 MiB, FIFO) skips notes with Markdown embeds and rejects stale snapshot inserts. `FrontmatterCache` (`VAULTLITE_FRONTMATTER_CACHE_MB`, default 1 MiB, FIFO) accounts for nested YAML values.
- Search parses a bounded AST and returns escaped JSON; per-revision query results are cached. Tags/tasks extract frontmatter and inline values while masking all code blocks/spans; tags ignore HTML, Markdown links, and wiki-link/embed heading fragments.
- `bases.rs` reads the `.base` file with a size cap, bounds parser/evaluator/formula recursion, uses a strict total-order comparator, reuses snapshot frontmatter/stamps/tags, lazily builds rows for simple views, and emits warnings for invalid YAML/filters/formulas/cells with all cell HTML escaped.

## Rendering and frontend

`render_note`: split frontmatter → `preprocess_obsidian` (comments, highlights, block ids, code-aware) → link/embed rewrite (nonce placeholders; code masked) → Markdown/callout rendering → heading slug ids/TOC → embed substitution. `EmbedScope` bounds depth 8, cycles, and 4 MiB shared bytes; callout recursion bounded; lazy continuation stops at blank quoted lines/block boundaries.

`app.js` is one IIFE: storage/theme/settings modal, hidden-file toggle, sidebars/TOC (listener cleanup on re-run), tree/fuzzy + server search and quick switcher, left-nav tags, read-only guards, LAN/startup-once/download QR, A4 print dialog, file-management context menu/commands, table stretch/scroll, backlinks, canvas, graph/local graph (AbortController/observer cleanup; DOM text APIs for untrusted text), edit mode, archive, syntax highlighting, shortcut editor (Alt tracking/duplicate highlight), palette, in-page navigation. Trusted server-rendered fragments use `innerHTML` only at explicit server-template sinks.

## Commands, releases, constraints

`commands.conf` (`VAULTLITE_COMMANDS_FILE`) loads command IDs; unknown IDs are ignored and invalid shortcuts keep defaults. Matching commands default to Obsidian hotkeys (Ctrl+P/O/Shift+F/G/E/,, Ctrl+N, F2). `POST /api/commands` validates via `UiConfig::validate_bindings`, saves, and updates config JSON. `prepare-release.mjs` validates all inputs before writing `Cargo.toml`, `Cargo.lock`, README, and CHANGELOG; `verify-release.mjs` checks tag/version/changelog agreement.

Browser tests require a rebuilt debug binary (mtime-checked vs binary sources/assets) and Playwright Chromium; `tests/sim.mjs` runs mock-frontend scenarios without a binary, and `check.sh` runs its pure-Node mock/API check. Android builds require JDK 17, SDK 35, NDK 27.0.12077973, Gradle 8.9 and are not part of `check.sh`. Docker builds/smoke run via `scripts/docker-smoke.sh` in `.github/workflows/docker.yml`. On Windows, stop a running VaultLite process before rebuilding (file lock).

## Enforced invariants

| Area | Invariant | Tests |
| --- | --- | --- |
| Paths/escaping | Encoding round-trips; safe join confinement; HTML/JSON escaping; raw HTML pass-through policy. | `property_encoded_paths_round_trip_and_safe_join_confines_paths`, `safe_join_rejects_traversal_invalid_paths_and_symlink_escapes`, `property_html_and_json_escaping_round_trip_without_raw_markup`, `json_escapes_html_script_delimiters`, `property_raw_html_pass_through_and_generated_fields_escape`, `property_default_bind_is_loopback_and_api_remote_guard` |
| Markdown | Path destinations, dotted/spaced targets, embeds/cycles/bounds, nested block embeds, heading slugs/blocks, code masking, callouts, frontmatter. | `property_block_embed_includes_nested_bullets_in_place`,  `property_markdown_destinations_and_rewriting_preserve_spaced_paths`, `property_dotted_and_spaced_targets_resolve_case_insensitively`, `property_embed_depth_cycles_budget_and_token_text_are_bounded`, `property_heading_sections_slugs_and_toc_ids_are_consistent`, `property_block_references_and_pdf_fragments_render`, `property_obsidian_preprocess_never_rewrites_code_or_panics`, `property_callouts_and_embeds_keep_following_markdown`, `property_markdown_code_callout_and_task_edge_cases` |
| Search | Ranking/casefold/snippets/limits; scoped/regex operators, tags, tasks, wildcards, modes, revision cache. | `property_search_ranking_casefold_snippets_and_limits_hold`, `property_search_wildcards_modes_and_cache`, `property_search_line_block_section_and_regex_operators`, `search_operators_tags_and_tasks_filter_correctly`, `content_search_matches_case_insensitive_unicode_and_snippets` |
| Snapshots/caches | Save refresh equals rebuild; cache invalidation/bounds; dir-aware nav; response sandbox. | `property_snapshot_and_save_refresh_match_full_rebuild`, `property_note_and_frontmatter_caches_invalidate_and_stay_bounded`, `property_nav_empty_folders_and_file_response_sandbox`, `vault_refresh_updates_links_search_and_revision` |
| Files/API | Ranges/headers; archive folder/regex/target filters and cleanup; ZIP opening/root detection/safety limits; remote-write guard; preferences/writes; shortcuts; API guards; file safety/trash; watch/index validation. | `property_range_parser_and_disposition_headers_are_safe`, `property_archive_filters_and_stored_zip_round_trip`, `property_archive_folders_targets_regex_and_cleanup`, `archive_open_extracts_and_detects_vault_roots`, `archive_open_rejects_unsafe_entries_and_limits`, `property_remote_write_guard_and_config_flags`, `property_preferences_ports_backups_and_atomic_writes`, `property_shortcuts_and_template_round_trip`, `property_api_routes_reject_non_post_and_missing_tokens`, `http_routes_serve_search_refresh_and_protect_editing_api`, `property_file_management_rejects_destination_symlinks_and_case_protected`, `property_watch_interval_homepage_validation_and_archive_expiry`, `file_management_safety_and_trash_round_trip`, `file_management_api_create_rename_move_and_conflicts` |
| Hardening | Code/HTML edge cases, host/origin/API checks. | `property_markdown_code_masking_headings_and_fragments_hold`, `property_markdown_extension_links_and_frontmatter_hold`, `property_callouts_ignore_code_and_bound_recursion`, `property_snippets_host_validation_and_archive_cancel_are_safe`, `property_http_host_origin_and_archive_get_routes` |
| Bases/workflow | Read-only blocks note/file mutations; Bases limits/order/BOM/warnings; file tools; read-only/browser coverage. | `read_only_mode_blocks_vault_mutations_and_reports_config`, `property_bases_recursion_bom_warnings_and_size_caps`, `basis_compare_values_is_a_strict_total_order`, `bases_filters_formulas_views_sorting_and_escaping` |
