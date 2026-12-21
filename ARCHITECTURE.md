# VaultLite architecture

VaultLite is a small, dependency-light browser for an Obsidian vault. A native
launcher (or a CLI flag) starts a local HTTP server; the browser UI is a single
HTML shell with hand-written CSS and JavaScript. There is no build step for the
front end — the assets are compiled into the executable with `include_str!`.

This document describes how the pieces fit together, the main request and
rendering workflows, and the quirks worth knowing before changing the code.

## Repository map

| Path | Purpose |
| --- | --- |
| `src/main.rs` | Native launcher, HTTP server, vault index, Markdown renderer, navigation and page shell. |
| `src/config.rs` | Registration of palette commands, keyboard bindings, `commands.conf` creation and parsing. |
| `src/assets/page.html` | HTML skeleton, SVG icon sprite, placeholders for CSS/JS/content/config. |
| `src/assets/app.js` | All browser behaviour: navigation, search, TOC, command palette, canvas, preferences. |
| `src/assets/app.css` | Theme variables, reading layout, sidebar/TOC, canvas, palette, responsive rules. |
| `README.md` | User-facing feature and configuration documentation. |
| `CHANGELOG.md` | Per-release change log; the release workflow promotes `Unreleased` entries. |
| `scripts/` | Dependency-free Node helpers for version bumps, changelog extraction, and tag verification, plus `build-android.sh` for cross-compiling the Android server binaries. |
| `android/` | Gradle Android project: a WebView `MainActivity` that launches the bundled Rust server and opens its localhost URL. |
| `.github/workflows/` | `ci.yml` (checks), `android.yml` (debug APK artifact), and `release.yml` (version bump, desktop + Android build matrix, publish). |

`main.rs` is intentionally a single binary crate. Most server-side helpers are
free functions; shared state lives in `AppState`. The file is large but divided
into clearly commented sections (index, rendering, routes, launcher, tests).

## Runtime modes

`main()` chooses a mode based on arguments:

- **No arguments** → `run_gui()` opens the native eframe launcher. It remembers
  the last vault in the platform config directory (`preferences_path`), checks
  that the folder is a directory (`is_valid_vault`), warns via
  `message_box_ok_cancel` when a picked folder has no `.obsidian` directory
  (`is_obsidian_vault`), and starts the HTTP server **as a child process**
  (`start_server_process`, running the same executable with `--vault`,
  `--index`, `--port`, optional `--lan`, `--no-open`, and
  `VAULTLITE_HEADLESS=1`). The launcher reads the child's printed URL and LAN
  link, warns on LAN mode, and kills/waits for the child on Stop/close. Keeping
  server parsing, caches, and watcher state in a child process isolates the GUI
  shell and makes shutdown deterministic.
- **Any CLI argument** → `run_cli()` parses `--vault`, `--port`, `--index`,
  `--lan`, `--no-open`, and related flags, then serves until interrupted.
  `--lan` binds `0.0.0.0`, prints a warning on stderr, and prints the LAN link
  with the detected device IP on stdout. `--no-open`/`VAULTLITE_NO_OPEN` skips
  launching the default browser. On Windows a console is attached first unless
  `VAULTLITE_HEADLESS` is set (`attach_cli_console`). On Android the CLI is the
  only runtime mode: the APK's `MainActivity` starts the bundled binary with
  `--vault` and the chosen `--port` (default `0`), warns before opening folders
  without `.obsidian`, reads the printed localhost URL, and loads it in a
  WebView. The desktop GUI dependencies (`eframe`, `tinyfiledialogs`) are
  excluded from Android builds, and Android is treated as a CLI-only target.
  The Android activity also offers a document-tree folder picker that resolves
  local-storage tree URIs to filesystem paths, an **Open in browser** button,
  and a **Share LAN link** action when LAN mode is active. Launcher controls
  live in a `launcherPanel` that is hidden (and the WebView shown) as soon as
  the server URL is ready; a `vaultliteAndroid` JavaScript bridge lets the web
  UI toggle it back from an Android-only left-side button or the
  `toggle-android-launcher` command. Relaunching the activity shows the
  selector again and never auto-starts the last vault.

`start_server_for_vault` remains a test-only in-process server helper used by
the Rust HTTP integration test; it returns a `RunningServer` whose `Drop`
stops the server thread. The HTTP integration test uses it to exercise routes,
search, static assets, and API token/method checks without spawning a process.

## HTTP server

The server is deliberately synchronous and stateless per request. A single
`bind_local_server(port, allow_lan)` helper binds `127.0.0.1` by default, or
`0.0.0.0` when LAN access is explicitly enabled, enables `TCP_NODELAY` on the
listening socket (accepted sockets inherit it, avoiding Nagle/delayed-ACK stalls
on keep-alive responses) and hands the listener to `tiny_http`. In LAN mode
`detect_lan_ip` probes the outbound route with a UDP socket to find the device's
LAN IPv4 address, and `lan_url` formats the shareable `http://<ip>:<port>/` link.
`respond` dispatches on the URL prefix:

| Route | Behaviour |
| --- | --- |
| `/` | Configured index note, or an empty landing page. |
| `/note/<path>` | Full page shell with the rendered note. |
| `/file/<path>` | Raw file; Markdown renders as a note, images inline, PDFs inline. |
| `/image/<path>` | Standalone image preview fragment/page. |
| `/file/<path>` | Type-aware file viewer: Markdown/Base/Canvas as before; PDF/video/audio/code viewer pages; unsupported-file fallback with Download and View in browser. |
| `/media/<path>` | Raw inline file stream with Range support (used by PDF/video/audio embeds and viewer iframes). |
| `/download/<path>` | Forced download with `Content-Disposition: attachment` and a safe UTF-8 filename. |
| `/base/<path>` | Obsidian Bases table view. |
| `/canvas/<path>` | Canvas board page. |
| `/graph` | Full page shell for the interactive vault link graph. |
| `/fragment/<kind>/<path>` | Content-only fragment used for in-page navigation. |
| `/fragment/graph` | Content-only graph view fragment. |
| `/fragment/nav` | Content-only navigator tree fragment used for live refresh. |
| `/canvas-data/<path>` | Raw `.canvas` JSON for the client renderer. |
| `/graph-data` | Compact JSON of all indexed vault files as nodes and resolved links, cached lazily from the backlink index (`202` while indexing). |
| `/local-graph/<path>` | Local graph JSON for one Markdown note: center node plus incoming/outgoing neighbors up to `?depth=1..3` (clamped, default 1, max 80 neighbors; `202` while indexing). |
| `/search?q=...` | JSON full-text search results from the incrementally maintained in-memory text index (`202` while indexing). |
| `/revision` | JSON `{revision, ready}` used by the browser to detect live vault changes. |
| `/asset/<path>` | Image bytes referenced by notes. |
| `/raw/<path>` | Raw Markdown used by “Copy note” and edit mode; includes an `ETag` header for optimistic concurrency. |
| `/backlinks/<path>` | Backlink/outgoing-link HTML, possibly `202` while indexing. |
| `/api/archive` | Start a background ZIP archive job from a JSON mode/include/exclude request. |
| `/api/archive/status` | Poll archive job stage (`scanning`, `archiving`, `finalizing`, `ready`, `error`) and byte/file progress. |
| `/api/archive/download` | Stream the completed archive with attachment headers and remove the job/temp file afterward. |
| `/api/commands` | Validate and persist updated keyboard shortcut bindings to `commands.conf`, returning fresh runtime config JSON. |
| `/api/*` | Token-protected POST endpoints for editing, archiving, shortcuts, launcher/commands/exit. |

All filesystem paths pass through `safe_join`, which percent-decodes, rejects
absolute paths and `..` components, and canonicalizes the result under the vault
root. Path components in links use `url_path`, which percent-encodes with
`NON_ALPHANUMERIC`; as a result even `.` becomes `%2E` (for example
`/note/B%2Emd`). Tests assert these encoded forms. Raw `/file/` and `/asset/`
responses stream bytes from disk with `Response::from_file` rather than loading
whole files into memory.

### Session token and APIs

`session_token()` generates a random token embedded in the page as
`window.__VAULTLITE_CONFIG__.token`. `/api/*` requests are POST-only and checked
by `api_authorized`; they are used by note saving, “open config folder”, and
“exit”. They also reject non-loopback clients, so LAN visitors cannot trigger
host actions even though they receive the page token. Note saving additionally
requires an existing Markdown file under the vault, a size limit, and optional
optimistic concurrency via `X-VaultLite-If-Match: <ETag>` (returning `409` on
mismatch unless `X-VaultLite-Force: 1`). Archive creation/status/download use
the same POST-only loopback + token rules; archive jobs are stored in memory
with temp files and cleaned up after download or after one hour. Never move
these actions to unauthenticated GET routes.

### Archive writer

`ArchiveFilter` implements the presets and custom extension filters shared by
the HTTP API and UI:

- `notes`: Markdown files (`.md`, `.markdown`) outside hidden folders.
- `media`: non-Markdown files with extensions outside hidden folders.
- `whole`: every non-symlink file, including `.obsidian` and other dotfiles.
- `custom`: extension include/exclude sets parsed from space/comma-separated
  input. Include empty means all files (including hidden entries); excludes
  override includes; both empty equals a whole-vault archive.

`build_archive` scans files (updating `scanning` progress), writes a standard
stored ZIP with CRC32 checksums, local headers, data descriptors, central
directory, and EOCD to a temp file, and updates progress through `archiving`,
`finalizing`, and `ready`/`error`. No compression dependency is required. The
frontend archive dialog polls status every 150 ms, displays each stage and
byte/file counts, streams the download with a progress bar, and saves via an
object URL. The Android WebView bridge (`vaultliteAndroid.toggleLauncher`)
backs the Android-only left-side button and command; the bridge does not exist
in normal browsers, so those controls stay hidden outside the APK.

## Vault index and link resolution

`VaultIndex::build` walks the vault once at startup (`collect_files`), skipping
dotfiles and symlinks, and records:

- normalized relative path → file index (`by_relative_path`),
- lowercase file name → file indices (`by_name`),
- lowercase stem without the extension → file indices (`by_stem`).

File paths are stored once in `VaultIndex::files`; the maps hold compact indices
instead of cloned `PathBuf`s. This keeps index and backlink memory much smaller
for large vaults.

This enables Obsidian-style resolution:

- exact/relative paths first (`resolve_file`),
- case-insensitive fallback (`find_case_insensitive`),
- Markdown targets with or without `.md`, including dotted note names
  (`resolve_markdown_target`),
- attachment/image fallback by stem (`resolve_embed_target`).

When adding a new file type, update the `is_*` helpers, `content_type`,
`file_icon`, and the route dispatch together.

### Snapshot state, live watching, and search

`AppState` holds a single `RwLock<Arc<VaultSnapshot>>`. A snapshot bundles the
`VaultIndex`, navigator HTML, file stamps (`len` + mtime), backlink maps,
search entries, lazily cached graph JSON, a `ready` flag, and a monotonically
increasing `revision`. Replacing the whole snapshot keeps index, backlink, and
search data consistent for each request.

`rebuild_snapshot` rescans file metadata/index/nav, then reuses `ParsedNote`
entries (raw links + lowercased body text) from `AppState::parsed_notes` for
files whose stamp is unchanged. Only changed/new Markdown files are re-read and
re-parsed. It then resolves all cached raw links against the new index to build
`by_target`/`by_source` and search entries. Initial indexing runs off the
request path at startup; while `ready == false`, backlink/graph/search routes
return `202` and the client retries.

A background watcher (`spawn_vault_watcher`) polls metadata on an interval
(`VAULTLITE_WATCH_MS`, default 1000 ms) and calls `rebuild_snapshot` once per
poll; the rebuild reuses the index Arc, navigator HTML, and parsed cache when
the file set is unchanged, re-reading only changed stamps. Saving a note uses
`refresh_after_save`, an even tighter fast path that re-parses only the saved
file and reuses the index, navigator, and every other cached note, then swaps
the snapshot with a new revision. Set `VAULTLITE_FSYNC_SAVES` to fsync the
temporary file before rename; by default rename alone gives atomic
replacement. The browser polls `/revision` every 1.5 s when
visible; on change it refreshes the navigator (`/fragment/nav`) and reloads the
current fragment (or updates/guards the editor). This gives live refresh for
external edits/additions without restarting.

### Backlinks and graph data

`build_snapshot_links` resolves cached raw wiki/Markdown targets into
source→target and target→source maps keyed by compact indices into
`VaultIndex::files` rather than cloned paths. Targets include all indexed vault
files (Markdown, images, PDFs, canvases, Bases, and other attachments), not only
notes. `build_graph_json` reuses this index on first `/graph-data` request and
stores the compact result in `VaultSnapshot::graph_json` (`OnceLock`), so graph
payloads cost nothing until viewed and are then served as shared `Arc<str>`
JSON. `build_local_graph_json_depth` performs an undirected BFS over both link
directions up to the requested 1–3 hop depth, capped at 80 neighbors, and emits
edges between any selected nodes.

### Search index

Each `ParsedNote` stores the body and a lowercased copy. Search splits the query
on whitespace, requires every term to match title, path, or body, scores title
and path matches higher plus repeated body hits, and returns up to 60 results
with a whitespace-collapsed snippet around the earliest body match. JSON is
escaped with `config::json_escape`. The browser renders results with DOM APIs
(`textContent`/`createElement`) and highlights query tokens with `<mark>`;
it never uses `innerHTML` for search snippets.

## Note rendering pipeline

`render_note` is the core server-side workflow. The order is important:

1. **Frontmatter** — `split_frontmatter` separates YAML-ish properties from the
   body and renders a compact property list.
2. **Obsidian preprocessing** — `preprocess_obsidian` strips `%%comments%%`,
   converts `==highlights==` to `<mark>`, and turns trailing `^block-id`
   markers into inline `<span id="^block-id">` anchors. It tracks fenced code
   blocks and inline code spans so code is never rewritten.
3. **Wikilinks and embeds** — `rewrite_wikilinks` replaces `[[target]]` with
   anchors and `![[target]]` with either an image/attachment or an embedded note.
   Heading links normalize `#Heading` fragments to slug ids and support nested
   paths (`#Parent#Child`); heading embeds use `extract_heading_section` to
   render only the matched heading through its nested subheadings (ATX and
   setext). Block links/embeds preserve `#^block-id` and use
   `extract_block_section` for embeds. PDF links preserve raw fragments such as
   `#page=3`, and `![[doc.pdf#page=3]]` emits an inline `<iframe class="pdf-embed">`.
   Markdown embeds are represented by a token
   (`EmbedScope::token`) and substituted after the surrounding Markdown renders,
   so embedded headings do not appear in the outer TOC and raw HTML cannot
   swallow following lines.
4. **Markdown path rewriting** — `rewrite_markdown_paths` resolves relative
   image and file links without breaking ordinary web links.
5. **Markdown rendering** — `render_markdown_fragment` uses `pulldown-cmark`
   with tables, footnotes, strike-through, task lists, and smart punctuation,
   then post-processes headings, callouts, and image width hints.
6. **Heading ids and TOC** — headings are collected while ids are injected.
   The TOC is built afterwards so each entry knows whether it has child
   headings; entries carry `data-level` and `data-id` for the client.
7. **Embed substitution** — `apply_embeds` replaces tokens with the rendered
   `<section class="note-embed">` HTML after the heading/TOC pass.
8. **Page shell** — the article, backlink placeholder, and TOC are inserted into
   `page.html` with the CSS/JS assets and runtime config JSON.

### Embeds and recursion guards

`EmbedScope` tracks:

- a stack of canonical paths currently being rendered (direct and indirect
  recursion),
- `depth` with `MAX_EMBED_DEPTH` (8),
- a shared `budget` of `MAX_EMBED_BYTES` (4 MiB),
- a token counter.

Notes that embed other Markdown are not cached (`has_markdown_embed`), so edits
to the embedded note appear on the next request. Image-only embeds remain
cacheable. If an embed cannot be expanded, `embed_notice` emits a linked notice
such as “Recursive embed stopped.” rather than failing the page.

Every embed section starts with `embed_open_link`, an `<a class="markdown-embed-link">`
that points at the source note and contains an inline Lucide `maximize-2` icon.
The stylesheet positions it at the card's top-right corner, reveals it on hover or
keyboard focus, and reserves title padding so it cannot cover the label. Because
it is a normal link, the global click handler routes it through in-page
navigation, while modifier/middle clicks retain browser behaviour.

### Cache

Full-page responses use `page_chunks`/`PageReader`: the static CSS/JS/template slices, shared navigator/config `Arc<str>` values, and page content are streamed as chunks with a precomputed length instead of copying the entire page shell into one allocation. `ParsedNote` caches lowercase title/path strings so snapshot rebuilds do not reallocate them for every note, and link deduplication uses a sorted `Vec` rather than a per-note `HashSet`.

`cached_note` reads a note, renders it, and stores the HTML in `NoteCache`
bounded to `VAULTLITE_NOTE_CACHE_MB` (default 8 MiB); oversized notes are
rendered without being cached. Entries are validated by size and mtime and
invalidated explicitly on save; removed/renamed files are ignored by routing.
Because render output for an embedding note depends on other files, those notes
bypass the cache. The cache stores final article HTML, not the full page shell.
Cached title and HTML are held as `Arc<str>` values, so cache hits and
`/fragment/` responses share them without copying; `page()` assembles the shell
from pre-split template segments in a single allocation.

`VAULTLITE_FRONTMATTER_CACHE_MB` controls the frontmatter cache (default 1 MiB).
Both caches skip caching when configured to `0`.

## Other renderers

- `render_base` reads an Obsidian `.base` YAML definition and renders a table,
  resolving note properties (`BaseFile`). Each file's metadata is read once per
  render, and parsed frontmatter is cached in `AppState::frontmatter_cache`
  (bounded to 1 MiB with FIFO eviction) keyed by size and modification time, so
  unchanged notes are not reparsed on every view without letting the cache grow
  without limit across large vaults.
- `render_canvas` emits a host element plus a data URL; `renderCanvasBoard` in
  `app.js` draws the board client-side. Canvas rendering is read-only.
- `render_image` produces a standalone preview with Download/View actions.
- `render_file_view` dispatches `/file/<path>` to `render_pdf`, `render_video`,
  `render_audio`, `render_image`, `render_code`, or `render_unsupported`.
  `render_code` reads UTF-8 files up to 2 MiB and emits escaped source in a
  `code[data-code-view]` element; the client performs dependency-free lexical
  syntax highlighting for Rust, JS/TS, Python, JSON, markup, CSS, YAML/TOML/INI,
  C-family, Go, Java, Ruby, PHP, SQL, shell, and other languages. Unsupported or
  binary files render a fallback card with **Download** (`/download/...`) and
  **View in browser** (`/media/...`) links.
- `send_file_with_disposition` serves `/media/`, `/download/`, and `/asset/`
  with `Content-Disposition` control and single-range HTTP `206` responses for
  media seeking.
- `nav` builds the folder tree, with persisted open/closed state handled on the
  client.

## Front-end architecture

`app.js` is an IIFE with no framework. It is organized into comment-delimited
sections:

1. **Storage and theme** — `store` wraps `localStorage` with a `vaultlite-`
   prefix. Theme (`dark` by default via `data-theme="dark"` in `page.html`),
   palette, sidebar widths, font size, wrapping, and justification are persisted.
2. **Sidebars and TOC controls** — left/right sidebar visibility, left-sidebar
   and right-sidebar widths (`--sidebar-width` 190–520 px / `--toc-width`
   160–520 px, both defaulting to 312 px), the far-right right-sidebar toggle, and
   the collapse-all-to-level-1 mode. On mobile (`<= 760px`) both sidebars are
   fixed slide-in drawers with backdrops; opening one closes the other. The
   toggle stays visible wherever a TOC exists; every content view (notes,
   Canvas, Bases, images, graph, landing) renders the aside shell with a
   “No headings” placeholder so the sidebar and its button never disappear.
3. **File tree and search** — `setupTree` owns folder persistence, active-file
   tracking, and fuzzy file matching (substring, subsequence, bounded typo
   distance). `refreshTree` swaps `/fragment/nav` HTML and re-binds state for
   live updates. The same input drives server-side full-text search
   (`runContentSearch`) with a DOM-built results panel. The command palette
   reuses `fuzzyScoreTokens`.
4. **Backlinks** — polls `/backlinks/` until the server index is ready, then
   replaces the placeholder table.
5. **Canvas** — `renderCanvasBoard` builds DOM nodes (no `innerHTML` for note
   content), renders basic Markdown in text nodes, supports drag-to-pan, and
   scales around the cursor while zooming.
- **Note editing:** edit mode loads `/raw/<path>` (capturing its `ETag`) into a textarea with a formatting toolbar. `Ctrl/Cmd+S` saves from anywhere, `Escape` cancels, and dirty navigation/unload is confirmed. Saving posts to `/api/note/<path>` with `X-VaultLite-If-Match`; a `409` asks before retrying with `X-VaultLite-Force`. The server writes atomically (temp + rename, preserving permissions; optional fsync with `VAULTLITE_FSYNC_SAVES`), backs up the prior content, invalidates caches, and updates the snapshot synchronously via the fast path so backlinks/search/current view are immediately consistent. External changes polled via `/revision` reload a clean editor or mark a dirty one as changed on disk.
6. **Graph** — `setupGraph` polls `/graph-data`, then `renderGraphView` draws
   all nodes and resolved links on one canvas. The self-contained
   `layoutTick` spatial-grid force simulation runs on the main thread for small
   graphs and in a Blob Web Worker for graphs over ~140 nodes (dragging cancels
   the worker and continues interactively on the main thread). Toolbar controls
   filter by type/folder and toggle orphans; labels are limited on large graphs,
   device pixel ratio is capped at 2, and an `AbortController` + observers clean
   up listeners and terminate workers on navigation. The local graph panel
   offers 1–3 hop depth and caches theme colors instead of reading computed
   styles every frame.
7. **In-page navigation and live updates** — intercepts local links, fetches
   `/fragment/<kind>/<path>`, swaps the content, and updates history without a
   full reload. `navigateNote` enforces the dirty-edit guard, supports
   scroll-preserving fragment refreshes, falls back to `getElementById` for
   block-id anchors, and polls `/revision` to refresh the tree/view when the
   vault changes. Keyboard modifiers and external links fall through to the
   browser.
8. **Archive dialog** — `openArchiveDialog` shows preset/custom extension
   options, toggles the custom inputs, polls `/api/archive/status`, and streams
   `/api/archive/download` while rendering scanning/archiving/finalizing/
   downloading progress before saving the blob. Escape or Cancel closes it.
9. **Code highlighting and downloads** — `setupCodeView` runs after each view
   load and rewrites `code[data-code-view]` textContent into safe `tok-*`
   spans (no innerHTML). `downloadCurrentFile`/the toolbar button and viewer
   action links use `/download/<path>`; `currentFilePath` covers note, file,
   image, base, and canvas routes.
10. **Shortcut editor** — `openShortcutsDialog` builds rows for the active
    commands, records key chords on the readonly shortcut inputs, rejects
    duplicates/invalid chords, saves via `POST /api/commands`, then
    `applyBindings` updates `BINDINGS`, parsed command bindings, tooltips, and
    the search hint live. `config::validate_bindings` validates server-side and
    `config::save_bindings` rewrites `commands.conf`.
11. **Commands and shortcuts** — commands are declared in one array; their
    bindings come from `window.__VAULTLITE_CONFIG__.bindings` (generated from
    `commands.conf`). `bindingMatches` handles platform modifiers. The Android
    launcher command is appended only when `window.vaultliteAndroid` exists.
    `openGraphNode` routes all graph node clicks through in-page navigation,
    including `/file/` viewers.
12. **Initial view** — syncs the active file, initializes the canvas and graph,
    hydrates backlinks, and highlights code views.

### Table of contents behaviour

The TOC is rendered flat but each entry has `.toc-entry`, `data-level`,
`data-id`, and a toggle button. `setupToc` is the single owner of outline state:

- **Collapse** — the `collapsed` set hides entries deeper than a collapsed
  heading. Collapsing a heading cascades to its whole subtree; expanding it
  deletes only that heading, so the next expansion reveals just the immediate
  child level. “Collapse all headings to level 1” collapses every parent, and
  turning it off clears the set so all headings are expanded again. Arrow
  buttons reflect `aria-expanded` and rotate via CSS.
- **Active heading** — on a throttled scroll handler, the last heading whose top
  passed the top 20% of the viewport is highlighted and marked
  `aria-current="location"`. Clicking a heading updates the highlight first.
- **Stable navigation** — clicking a TOC link scrolls the heading below the top
  rail. A short-lived stabilization window re-aligns the same heading when a
  `ResizeObserver` sees layout changes or an image finishes loading, so lazy
  images cannot push the target away. User scroll input cancels the lock.
- **Heading search** — filters `.toc-entry` elements by label text.

`setupToc` runs on initial load and after every fragment navigation; the old TOC
is removed with the replaced content, so listeners do not accumulate.

### Preference keys

| Key | Meaning |
| --- | --- |
| `vaultlite-theme` / `vaultlite-palette` | Appearance |
| `vaultlite-sidebar-width`, `vaultlite-toc-width` | Panel widths |
| `vaultlite-sidebar-hidden`, `vaultlite-right-sidebar-hidden` | Sidebar visibility |
| `vaultlite-note-font-size` | Reading text size |
| `vaultlite-justify` | Justified paragraph text |
| `vaultlite-folder-state` | Open/closed folders |
| `vaultlite-toc-level-one` | TOC collapsed-to-level-1 mode |
| `vaultlite-left-wrap`, `vaultlite-right-wrap` | Text wrapping modes |
| `vaultlite-local-graph` | Local graph panel visibility |
| `vaultlite-local-graph-depth` | Local graph hop depth (1–3) |

## Command configuration

`src/config.rs` owns the command IDs and default bindings. At startup,
`UiConfig::load` reads `%APPDATA%\vaultlite\commands.conf` (or the path in
`VAULTLITE_COMMANDS_FILE`), writes a commented template on first run, then
merges user overrides. Unknown commands are ignored and invalid shortcuts keep
the default. The resulting map is serialized into the page as JSON.

When adding a command:

1. Add the ID and default binding (use `""` for palette-only) to
   `DEFAULT_BINDINGS`.
2. Add the handler to the `commands` array in `app.js` with the same ID.
3. Update the template comment and `README.md`.
4. If the command needs state, persist it through `store` and expose a UI
   indicator when appropriate.

## Security model

VaultLite is a local-first reader that still treats vault content as untrusted:

- All user/vault text is HTML-escaped with `esc` before being inserted into
  server-rendered HTML.
- `safe_join` prevents directory traversal; symlinks are skipped while indexing.
- Canvas note text is rendered with DOM APIs, never `innerHTML`.
- Mutating APIs are POST-only, require the session token, are rejected for
  non-loopback clients, and note saves validate existing Markdown paths through
  `safe_join` plus ETag conflict checks.
- Search snippets are rendered with DOM text nodes on the client, never raw
  `innerHTML`; note HTML escapes user text with `esc` (raw HTML in Markdown keeps
  existing pass-through behavior).
- Responses for arbitrary files include `X-Content-Type-Options: nosniff`.

The default bind address is loopback (`127.0.0.1`). LAN access (`0.0.0.0`) is an
explicit opt-in via `--lan` or the launcher checkbox, shows a warning, and still
leaves read routes unauthenticated: anyone on the local network can read the
vault while it is enabled. Never expose the port to a public network.

## Android packaging

`scripts/build-android.sh` cross-compiles the same `vaultlite` binary for
`aarch64-linux-android` (`arm64-v8a`) and `x86_64-linux-android` (`x86_64`) with
the NDK, copying each stripped PIE executable to
`android/app/src/main/jniLibs/<abi>/libvaultlite.so`. The Gradle project packages
those libraries with `useLegacyPackaging = true`, so the app can execute
`libvaultlite.so` from `ApplicationInfo.nativeLibraryDir`.

`MainActivity` keeps path, optional port, and LAN-access controls, requests
all-files access when the path is under shared external storage, confirms
folders missing `.obsidian`, and starts the bundled server with the chosen
`--port` (default `0`) and optional `--lan`. A **Pick…** button opens
Android's document-tree picker and resolves local-storage tree URIs
(`primary:`/volume IDs) back to filesystem paths; unsupported providers fall
back to manual path entry. **Open in browser** launches the localhost URL
externally, and **Share LAN link** shares the LAN URL when active. `HOME`,
`XDG_CONFIG_HOME`, and `TMPDIR` are pointed at app-writable directories.
Servers bind localhost (or `0.0.0.0` in LAN mode); the activity parses the
localhost URL from server output and hands it to a WebView with JavaScript and
DOM storage enabled (needed for preferences and in-page navigation). WebView
links to non-localhost hosts open in the system browser. The selector UI lives in a panel that is hidden once the WebView loads the
served vault. A `vaultliteAndroid` JavaScript bridge exposes `toggleLauncher()`
for the web UI's Android-only button and command; the panel is shown again on
errors/stop or on demand. A WebView `DownloadListener` hands direct
`http://127.0.0.1` download links to the system browser so file and note
downloads work from the APK. Relaunching shows the selector and never auto-opens
the last vault. The app ships a vector
launcher icon, and Gradle reads optional release signing settings from
`VAULTLITE_KEYSTORE_FILE`, `VAULTLITE_KEYSTORE_PASSWORD`,
`VAULTLITE_KEY_ALIAS`, and `VAULTLITE_KEY_PASSWORD` (the Release workflow
decodes an optional base64 keystore secret, otherwise building debug). The
Gradle `versionName`/`versionCode` are derived from `Cargo.toml`, so release
bumps stay in sync automatically.

## Development workflow

```powershell
cargo fmt --all
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
node --check src/assets/app.js
node --check scripts/prepare-release.mjs
node --check tests/browser.mjs
cargo build
```

Because the assets are compiled in, any change to `app.js`, `app.css`, or
`page.html` requires a rebuild before the browser sees it. If `cargo build` fails
with `Access is denied` on Windows, stop the running VaultLite process first —
the executable is still in use.

Tests live in `src/main.rs` (`page_tests`, including HTTP route integration
tests over a real loopback socket, path-traversal/symlink checks, incremental
refresh, conflict saves, search, and Obsidian syntax) and `src/config.rs`.
Front-end regression tests live in `tests/browser.mjs` (Playwright) and run in
CI against the debug binary; they cover editing, search, live refresh, graph
filters/local depth, media backlinks, mobile drawers, and accessible names.
One-off exploratory browser scripts should stay outside the repository.

## Release automation

Releases are tag-driven and use semantic versions (`MAJOR.MINOR.PATCH`, tag
`vX.Y.Z`). The helpers in `scripts/` use only Node built-ins so they run on any
runner and locally:

- `prepare-release.mjs <version>` validates the version, bumps `Cargo.toml`,
  `Cargo.lock`, and the README heading, and promotes every `## Unreleased` entry
  into `## [X.Y.Z] - YYYY-MM-DD`. It fails when `Unreleased` is empty or the
  version already exists, so every release has a changelog section.
- `verify-release.mjs <tag>` asserts that the tag, Cargo version, README heading,
  and changelog section agree.
- `changelog-section.mjs <tag>` prints one version's notes for the GitHub
  Release body.

`.github/workflows/ci.yml` runs formatting, Clippy with warnings denied, Rust
tests, a debug build, JavaScript/script syntax checks, and the Playwright
browser suite.

`.github/workflows/release.yml` supports two entry points:

1. **Manual dispatch** with a version: a prepare job runs the bump, commits as
   `chore(release): vX.Y.Z`, creates an annotated tag, and pushes both.
2. **Tag push** (`v*.*.*`): a verify job checks the already-committed version
   files.

Both then run the four-target build matrix (Linux x86_64, Windows x86_64, macOS
Intel, macOS Apple Silicon), package versioned archives with `README.md`,
`LICENSE`, and `CHANGELOG.md`, and a single publish job creates the GitHub
Release from `changelog-section.mjs` output. The default `GITHUB_TOKEN` is the
only credential required.

## Quirks and pitfalls

- **Percent encoding**: `url_path` encodes `.` as `%2E`. Build links with
  `url_path`/`relative_url` rather than `format!` if you want matching tests.
- **TOC ordering**: the TOC is generated after headings are collected, but
  before embeds are substituted. Do not move `apply_embeds` earlier or embedded
  headings will pollute the outline.
- **Cache correctness**: any feature that makes a note depend on another file
  must also bypass or invalidate the note cache (`has_markdown_embed` is the
  existing example). Parsed note cache entries are keyed by `FileStamp`; save
  paths must call `invalidate_note_caches` and `rebuild_snapshot`.
- **Snapshot coherence**: requests should grab one `state.snapshot()` and use
  its index/backlink/search maps together; never mix indices from two
  snapshots because file indices can shift when files are added/removed.
- **Block anchors**: block ids are inline `<span id="^id">` elements; client
  hash navigation must try `scrollToHeading` and then `getElementById` so block
  refs work when a note has no TOC entries.
- **Backlink latency**: `202` responses are normal during startup; the client is
  designed to poll, so avoid treating them as failures.
- **Sticky TOC**: the right sidebar is a sticky, full-height panel. Resizing it
  changes a grid column, so any new floating control must reserve the top rail
  (`--top-rail`) to avoid overlap.
- **Fragment navigation**: `navigateNote` replaces `#content` and re-runs the
  per-page initializers (including `setupGraph`). New UI that binds to
  document-wide elements must either be idempotent or scoped to the replaced
  content; graph instances clean up through `cleanupGraph`.
- **Zoom anchoring**: the canvas stage is scaled but the board's layout size is
  not; scroll offsets are in scaled stage pixels. Cursor-centred zoom converts
  through `scale` before and after the change. The stage reserves one viewport
  of padding around the board (`data-pad-x`/`data-pad-y`) so a fitted board
  still has scroll range to anchor against; remove that padding and zooming a
  small board will clamp and drift.
- **Windows file locks**: the running executable blocks rebuilds; stop the
  server/launcher you started rather than killing all VaultLite processes.
- **Release versions**: `Cargo.toml`, `Cargo.lock`, the README heading, and
  `CHANGELOG.md` must agree. Always release through
  `scripts/prepare-release.mjs` (or the Release workflow) instead of editing one
  version by hand; the tag path rejects mismatches.
