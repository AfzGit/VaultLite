# VaultLite 1.3.2

**VaultLite** is a lightweight local browser for [Obsidian](https://obsidian.md) vaults. It serves a vault locally at `127.0.0.1` and opens it in your default browser—without uploading your notes or exposing the server to your local network. VaultLite can open an Obsidian vault folder or a ZIP archive.

The desktop launcher lets you choose a vault folder or ZIP archive, optionally select a homepage note, and start or stop the local server. For scripts and headless workflows, VaultLite also provides a command-line mode.

- **CLI memory usage:** around `8 MB` for typical vaults; see [Benchmarks](#benchmarks) for large-vault tradeoffs
- **Desktop launcher memory usage:** approximately `70 MB` for the eframe GUI process; the vault server runs as a separate lightweight child process
- **Access:** local machine only by default (`127.0.0.1`); opt-in LAN mode (`--lan` or **Allow LAN access**) binds `0.0.0.0` and prints the LAN link
- **Mode:** read-only vault viewing by default, with optional raw Markdown edit mode, live refresh, full-text note search, tags, and Obsidian-style search operators; add `--read-only` (or the launcher checkbox) to disable all vault edits and file changes

![VaultLite screenshot](https://github.com/user-attachments/assets/450f3c16-a64e-45bc-aee8-c884c14b8fd2)

## Getting started

### Desktop application (recommended)

1. Open the [GitHub Releases](../../releases) page.
2. Download the archive for your operating system.
3. Extract the archive and run `vaultlite` (`vaultlite.exe` on Windows).
4. Choose a vault folder or ZIP archive and, optionally, a homepage note.
5. Optionally set a custom port (`0` picks a free port automatically) and select **Start server** to open the vault in your default browser.

If the selected folder or extracted archive does not contain an `.obsidian` directory at its vault root, the launcher warns you once and asks whether you are sure before adding it to Recent vaults. Non-Obsidian folders and archives can still be browsed as plain Markdown/files.

ZIP archives are extracted to a private temporary folder when selected or started, and the temporary copy is removed when the launcher closes. VaultLite detects the Obsidian vault root from `.obsidian` at the archive root, or from `.obsidian` inside a single top-level folder; otherwise it opens the extracted archive as a plain vault. Archives always open read-only, and homepage paths are resolved relative to the detected vault root.

The launcher includes the following controls:

| Control | Description |
| --- | --- |
| **Folder…** | Select a vault folder with the native folder picker. Folders without `.obsidian` require confirmation. It starts in the last-used location. |
| **Archive…** | Select a ZIP archive. `.obsidian` is detected at the archive root or inside a single top-level folder; archives are extracted temporarily and open read-only. |
| **Recent vaults** | Reopen any of the last eight selected vault folders or ZIP archives. |
| **Homepage picker** | Choose a Markdown homepage from the selected vault (for archives, relative to the detected vault root). |
| **Recent homepages** | Reuse any of the last eight selected homepage entries. |
| **Homepage note** | Optionally enter a path relative to the vault, such as `Home.md`. |
| **Port** | Optional server port; `0` selects a free port automatically. |
| **Start server** | Start the local vault server and open the vault in your default browser. |
| **Allow LAN access (0.0.0.0)** | Opt in to serving the vault to other devices on the local network. Shows a warning while enabled. |
| **Read-only mode** | Disable editing, file creation/rename/move/delete, and other vault mutations while serving. ZIP archives are always read-only. |
| **Allow remote writing** | With LAN access enabled, let devices on the local network save edits and file changes. Off by default; only use on trusted networks. Disabled for read-only ZIP archives. |
| **Serve over HTTPS** | Start the server with HTTPS using an automatically generated self-signed certificate. |
| **Open browser** | Reopen the current VaultLite URL if you closed the browser tab. |
| **Stop server** | Stop serving the vault. Closing the launcher also stops the server. |
| **Open config folder** | Open the VaultLite configuration directory directly from the launcher. |
| **Edit commands.conf** | Open `commands.conf` in the OS default editor from the launcher (creating the template if needed). |
| **Edit launcher.conf** | Open `launcher.conf` in the OS default editor from the launcher. |

The desktop launcher starts the vault server as a separate child process (the same executable with CLI flags) and stops it when you press **Stop server** or close the launcher. This keeps vault parsing, caches, and file watching isolated from the GUI process.

By default the server binds only to `127.0.0.1` and is not accessible from other devices on your LAN. If you enable **Allow LAN access (0.0.0.0)** or pass `--lan` on the CLI, VaultLite binds `0.0.0.0`, prints a warning, and shows the LAN link using this device's IP address (for example `http://192.168.1.25:8080/`). Anyone on that network can read the vault while LAN access is active, so only use it on trusted networks. Vault contents are never uploaded anywhere.

### Android APK

The Android package embeds the same Rust server binary and displays the VaultLite web UI in a WebView, so all rendering, search, Bases, Canvas, and embeds behave like the desktop CLI server.

1. Install the `android` APK from the release assets, or build it locally.
2. Launch **VaultLite** and grant all-files access when prompted so the app can read an existing Obsidian vault from shared storage.
3. Tap **Pick…** to choose a folder from Android’s Storage Access Framework document picker, or **ZIP…** to choose a ZIP archive. Local-storage folders are resolved to their filesystem path; other providers (cloud drives, third-party document providers) are imported into an app-private mirror under the VaultLite files directory and can be written back with the **Sync SAF** button. Picked archives are copied to app-private storage, extracted temporarily by the server, and opened read-only; `.obsidian` is detected at the archive root or inside a single top-level folder. You can also enter a path manually, for example `/storage/emulated/0/Documents/Obsidian` or `/storage/emulated/0/Download/Vault.zip`. Then tap **Open vault**. Folders or archives without an `.obsidian` directory show a confirmation warning before opening.
4. Optionally set a custom port (`0` picks a free port automatically), enable **Read-only mode** to disable all vault edits, and/or enable **Allow remote writing** to let LAN devices edit notes. The app starts the bundled server in a foreground service with an ongoing notification (URL plus **Start** and **Stop** actions) so the server keeps running when the WebView is backgrounded. The vault/port launcher controls are hidden and the vault loads full-screen in the WebView. **Open in browser** launches the same local URL in an external browser.
5. After opening a vault, open the left sidebar and use the Android-only folder button in its controls, or run the **Show or hide vault selector** command, to bring the vault/port controls back at any time.
6. Enable **Allow LAN access (0.0.0.0)** to start the server with `--lan`; the app shows the device LAN link and a **Share LAN link** button. The VaultLite web UI opens the LAN QR dialog once on the server device the first time it loads after startup (Android no longer shows a duplicate native dialog), and the **Show LAN QR code** / **Show QR code to download current note or file** commands work there too. Stop or restart the server from the notification’s **Stop** / **Start** actions.

On relaunch, the Android app always shows the vault selector again, but if the foreground service is still active it reconnects to the running server. The last vault path and port are remembered in the input fields for convenience. For SAF-imported folders, edits made in VaultLite update the local mirror immediately; tap **Sync SAF** to write the mirror back to the selected document tree (deletions are not propagated to the provider).

The APK includes `arm64-v8a` and `x86_64` server binaries. The Android build does not include the desktop eframe launcher. Release builds can be signed by setting `VAULTLITE_KEYSTORE_FILE`, `VAULTLITE_KEYSTORE_PASSWORD`, `VAULTLITE_KEY_ALIAS`, and `VAULTLITE_KEY_PASSWORD` (the Release workflow accepts a base64-encoded keystore in the `VAULTLITE_KEYSTORE_BASE64` secret plus the other values as secrets). Without a keystore the workflow builds the debug APK.

## Features

### Notes and links

- Renders CommonMark Markdown, including tables, strikethrough, task lists, and footnotes. Tables stretch to the available space between the sidebars, while grids with more than two columns that do not fit scroll horizontally with a large scrollbar at the bottom of the table.
- Supports Obsidian wiki links: `[[Note]]`, `[[folder/Note]]`, `[[Note|Alias]]`, heading links such as `[[Note#Heading]]`, nested heading paths such as `[[Note#Parent#Child]]`, `[[#Heading]]`, and normalized heading anchors (spaces/Unicode become matching slug ids). Setext headings are supported too.
- Supports block references: `[[Note#^block-id]]` links to `^block-id` markers and `![[Note#^block-id]]` embeds only that block. Bullet block embeds include the target bullet and its nested sub-bullets (not parent/sibling bullets) and render in place in the note.
- Renders `==highlighted text==` as `<mark>` and hides `%%comments%%`, including multi-line comments, without touching fenced or inline code.
- Resolves wiki links relative to the current note first, then relative to the vault. A case-insensitive filename fallback is also supported.
- Opens `[[document.pdf]]` in a new browser tab using the built-in PDF viewer page; `#page=` fragments are preserved.
- Embeds PDFs with `![[document.pdf]]` or `![[document.pdf#page=3]]` using the browser's PDF viewer inline.
- Resolves other local file links within the vault. Image links open in the VaultLite reading pane.
- Supports Markdown image and file links relative to the current note, including destinations with spaces, angle-bracket destinations, and optional Markdown link titles.
- Supports image embeds such as `![[image.png]]`, `![[image.png|Alt text]]`, and width hints such as `![[image.png|320]]`.
- Resolves extensionless image embeds by attachment filename stem, including dotted titles such as `1.04) Wudu (Ablution)`.
- Supports note embeds with `![[Note]]` and `![[Note.md]]`, heading-section embeds such as `![[Note#Heading]]` (only that section, including nested subheadings, is rendered), nested heading embeds, and block embeds. Embedded notes render inline as Markdown and include a control for opening the source note.
- Detects direct and indirect recursive note embeds and displays a **Recursive embed stopped** notice instead of entering an infinite loop. Depth and total-size limits protect against very large embed graphs.
- Re-renders embedded notes on each request so edits to their source files appear immediately.

### File viewers and downloads

- **PDF** files open in a VaultLite viewer page with an embedded PDF viewer, Download, View in browser, **Copy download link**, and **Download QR** actions.
- **Video and audio** files (`.mp4`, `.webm`, `.mov`, `.m4v`, `.ogv`, `.mp3`, `.wav`, `.ogg`, `.m4a`, `.flac`, and similar) play inside VaultLite with inline media controls. Media serving supports HTTP Range requests for seeking.
- **Code and text** files (`.js`, `.ts`, `.json`, `.html`, `.css`, `.py`, `.rs`, `.go`, `.c`, `.cpp`, `.java`, `.sh`, `.sql`, `.yaml`, `.toml`, `.ini`, `.txt`, `.csv`, and many more) open in a code viewer with lightweight dependency-free syntax highlighting, line count, file size, Download, and View in browser actions.
- **Unsupported/binary files** open in a VaultLite page saying the file cannot be displayed, with **Download**, **View in browser**, **Copy download link**, and **Download QR** options instead of replacing the app or forcing a raw download.
- **Download current note or file** is available from the toolbar download button and command palette (raw Markdown for notes, original file bytes for other files). Viewer pages place Download, **View in browser**, **Copy download link**, and **Download QR** buttons on their own line below the embedded media/code; QR actions require LAN access. Clicking an image inside a note opens the VaultLite image viewer. In the Android app, direct download links hand off to the system browser via a WebView `DownloadListener`, and vault archives use a loopback one-time download link handed to the system browser.
- Raw inline files are served from `/media/<path>`; forced downloads use `/download/<path>` with an attachment filename.

### Bases and Canvas

- Opens `.base` files as in-browser previews rather than downloads, with view tabs for every configured view (`?view=N`). Renders table, list, card, and kanban-style views with optional limits and `groupBy` sections.
- Evaluates Bases filters (`and`/`or`/`not`, expression strings, `file.ext`, `file.hasTag`, `file.inFolder`, `file.hasLink`, `file.name`/`path`/`folder`/`tags`/`links`, `note.<property>`, `note["property"]`, and `formula.<name>`) and formulas with arithmetic, comparisons, boolean logic, string/list methods, `if()`, and date helpers. Cycle detection reports recursive formulas as warnings.
- Supports property `displayName` mappings, multi-property sorting (`ASC`/`DESC`), grouping, expression columns, and safe HTML escaping of cell values; invalid filters or formulas render warnings without breaking the page.
- Opens `.canvas` files in a read-only board viewer. Text, group, file, and link nodes are drawn at their saved coordinates, with connecting edges.
- Supports Canvas board dragging, zooming, and fit-to-window controls. `Ctrl` + scroll zooms around the point beneath the cursor.
- Renders basic Markdown in Canvas text nodes, including headings, lists, **bold**, *italic*, `code`, strikethrough, and highlights.

### Navigation and search

- Provides a compact, nested file navigator with icons for folders, Markdown notes, Bases, canvases, images, and other files.
- Uses fuzzy filename search in the left sidebar with typo tolerance, subsequence matching, and multi-word queries. Closer filename matches rank higher than folder-name matches, and matching files remain visible in their folder hierarchy.
- Provides an Obsidian-style **quick switcher** popup (`Ctrl+O`) for jumping to files by name or path. The **Search vault text in quick-switcher view** command opens the same popup in text-search mode with live snippet results.
- Keeps the left-sidebar search box visible while its toolbar button toggles the server content-search results panel (off by default). Typing still filters files locally; enabling content search queries the server's in-memory full-text index, shows highlighted snippets with server-provided highlight terms, and lets you press `Enter` to open the first match.
- Supports Obsidian-style search operators: `file:`, `path:`, `tag:`, `content:`, `task:`, `task-todo:` / `task-done:`, `line:`, `block:`, `section:`, regular expressions such as `/\d{4}-\d{2}-\d{2}/` (also with fields, e.g. `path:/^Daily\//`), quoted phrases, `-` negation, `OR` / `|`, `AND`, parentheses, wildcards `*`/`?`, and `match-case`/`ignore-case` (global flags or `match-case:term`).
- Extracts YAML frontmatter `tags`/`tag` values and inline `#tags` from Markdown notes only (ignoring code spans/fences, raw HTML markup/attributes such as `<p color=#fff>`, and heading fragments inside wiki/Markdown links such as `![[Note#Heading]]`) into a **Tags** panel in the left sidebar. The panel is hidden by default and opens via the **Show tags** command or the `#` button in the navigator toolbar; it can be hidden again with the `#` button. Clicking a tag or an inline tag searches `tag:#name`; tag counts come from the live snapshot.
- Watches the vault for external changes and refreshes the file tree, current view, backlinks, local graph, and search index automatically. Edits made outside VaultLite appear without restarting the server.
- Includes a separate search field for headings in the current note.
- Press `/` or `Ctrl+Shift+F` to open/focus the left-sidebar vault search, or `Ctrl+O` for the quick switcher. Press `Escape` to clear the active search.
- Opens a **Settings** dialog from the right-side toolbar with light/dark theme selection, color palette selection, a **Show hidden folders and files** toggle, and a button to open the existing keyboard-shortcuts editor. The old main-view theme toggle is removed.
- The command-palette button lives in the right-side toolbar.
- Includes a right-hand table of contents (TOC) with expandable and collapsible sections. The current heading is highlighted while scrolling.
- Clicking a TOC heading scrolls it to the top and expands its subheadings. Collapsing and reopening a section reveals the next heading level.
- Keeps the TOC and file navigator in separate, full-height sidebars. Both sidebars can be resized independently.
- Provides a toolbar control to collapse all TOC headings to level 1.
- Displays inbound backlinks and outgoing links in a two-column section at the bottom of notes and image views. Links to images, PDFs, canvases, Bases, and other media are included too.

### Graph view

- Opens an interactive vault link graph from the toolbar, the **Open graph view** command, or `Ctrl+G` (`Cmd+G` on macOS).
- Shows every indexed vault file as a node (notes, images, PDFs, canvases, Bases, and other attachments, including isolated files) and every wiki/Markdown link as an edge, reusing the background backlink index and lazily cached compact JSON.
- Drawn on a single canvas with a spatial-grid force layout that stops once stable; large graphs run layout in a Web Worker so the UI stays responsive. Supports pan/zoom around the cursor, draggable nodes, search highlighting, type/folder filters, an **Orphans** toggle, **Fit**, **Reheat**, and click-to-open-note navigation.
- Works with in-page fragment navigation and Back/Forward history, and keeps its styling in sync with theme/palette changes.
- Includes a compact **Local graph** panel above the table of contents: toggle it from the sidebar button, the **Toggle local graph** command, or `Alt+Shift+G`. It shows the open note and its incoming/outgoing links (up to 80 neighbors) as a lightweight radial canvas with wheel zoom (up to 16×), drag-to-pan, **Fit**, hover labels, click-to-open, and a 1–3 hop depth selector; the selection and depth persist across views.

### Editing

- Toggle edit mode from the pencil button in the right sidebar, the **Toggle edit mode** command, or `Ctrl+E` (`Cmd+E` on macOS).
- Prefer **Print note** from the command palette to print the current rendered note on A4 with 15 mm page margins and a centered filename heading. Choose **Classic** (clean black-and-white) or **Theme-like** (current theme background, colors, sizes, bold/italic styles) before printing.
- Opens the current Markdown note as raw text in the reading pane, with a formatting toolbar for headings, bold, italic, inline code, links, lists, and quotes (`Ctrl+B` / `Ctrl+I` also work).
- **Save** writes atomically (temporary file + rename on Unix, preserving permissions; set `VAULTLITE_FSYNC_SAVES=1` to force an fsync before rename); **Cancel** restores the rendered view.
- `Ctrl+S` / `Cmd+S` saves from anywhere while edit mode is active; `Escape` cancels. Navigating away, closing the tab, or exiting with unsaved edits asks for confirmation first.
- Detects external modifications with an ETag from `/raw/`: if the file changed on disk, saving asks before overwriting the newer version.
- Saves a backup of the previous content to the VaultLite config directory under `backups/` (overridable with `VAULTLITE_BACKUP_DIR`) before overwriting, keeping the newest 50 backups.
- Saving refreshes the rendered note, frontmatter cache, backlinks, local graph, full graph data, navigator, and search index automatically.
- Only existing Markdown files inside the vault can be edited. Use the file-management commands or right-click a navigator item to create notes/folders, rename, move, or delete to trash.

### File management, tags, and QR codes

- Create notes and folders from the navigator toolbar, command palette (`New note`, `New folder`), or right-click menu. Rename, move, and delete current files or right-click a navigator item; actions refresh the tree, tags, and current view.
- The navigator right-click menu offers **Download** and **Archive and download** for files, **Archive and download** for folders, and rename/move/delete-to-trash when the vault is writable. Use **Archive/Compress selected file or folder…** to pick a path through the quick switcher and compress/download it immediately.
- File operations validate vault-relative paths, reject `.obsidian`, `.git`, symlinks, traversal, and overwrites, and serialize with note saves. Deleting moves items to `<config dir>/trash/` (or `VAULTLITE_TRASH_DIR`) with a timestamped folder instead of permanently removing them.
- In read-only mode (`--read-only`, launcher checkbox, Android checkbox), the server rejects note saves and file mutations with `403 Vault is read-only`; the UI hides file tools and edit buttons, shows a **Read-only** badge, and reports a toast when a guarded action is attempted.
- By default all `/api/*` routes are local-only. Enable **Allow remote writing** (CLI: `--allow-remote-write`, desktop launcher checkbox, or Android checkbox) to let LAN clients with the page URL/session token use note saves and file-management endpoints; other local APIs such as quit, archive jobs, and shortcut editing remain loopback-only.
- QR codes are available only when LAN access is enabled. The **Show LAN QR code** command or `/qr` / `/qr.svg` shows the LAN root URL; **Show QR code to download current note or file** (and the viewer **Download QR** button) shows both the QR and link for the LAN download URL (`/qr.svg?download=<path>`). When the server starts with LAN access enabled, the web app opens the startup QR dialog only once for the server device (never for LAN clients); reopening the page on that device does not show it again. `/network-info` returns the active URLs, read-only flag, and remote-write flag.
- The navigator right-click menu and file-management commands offer rename/move/delete-to-trash with confirmation; mobile users can use the command palette commands (`create-note`, `create-folder`, `rename-current`, `move-current`, `delete-current`).

### Reading and layout

- Includes dark and light themes selected in the Settings dialog. Dark mode is the default for new visitors, and the selected theme is saved in the browser.
- Provides responsive layouts: below 1024 px, the TOC moves below the note and sidebar resize buttons are hidden; below 760 px, both the file navigator and TOC become touch-friendly slide-in drawers with backdrops.
- On Android, the vault-selector folder button lives inside the left sidebar controls instead of floating over the note.
- Keeps the right-sidebar toggle visible in the top-right rail whether the TOC is open or closed.
- Provides icon-only controls with tooltips for folder expansion, sidebar visibility and resizing (hidden when space is limited), independent wrapping of the file tree and TOC, and note-body text size.
- Keeps note font-size changes separate from sidebar text sizes.
- Supports optional filename and TOC wrapping, as well as justified note text.
- Tables stretch across the available width between the sidebars, expanding as sidebars close and shrinking as they open; tables with more than two columns that do not fit scroll horizontally with a large bottom scrollbar.
- Keyboard-shortcut recording handles Alt/Option modifiers reliably; duplicate bindings are marked in red and block saving. `Ctrl+O` is reserved for the quick switcher only.
- Preserves the application shell and file tree when navigating between notes, image previews, Bases, and Canvas views. These view changes fetch only the content fragment.
- Supports browser Back and Forward navigation between views.

### Archive and download

- Run **Archive/Compress** from the command palette to create and download a ZIP backup of the vault currently being served.
- Choose a preset: **Notes only** (`.md`, `.markdown`), **All media & attachments** (non-note files outside hidden folders), **Whole vault** (everything, including `.obsidian`), **Whole vault (without .obsidian)**, or **Custom**.
- The presets also include **Whole vault (without .obsidian)**: everything except the `.obsidian` directory (other hidden files are included).
- **Custom** reveals four inputs: **Include extensions**, **Exclude extensions**, **Include folders**, and **Exclude folders**, with short examples shown in the dialog. Entries are comma/space separated; plain extensions omit the dot (`md png`), plain folders match relative paths/components (`Notes Projects/2026`), and regular expressions can be wrapped in slashes (`/^(jpe?g|webp)$/`, `/^Archive\/.*/`) or used directly (`md|pdf`). Excludes override includes. Leaving all four empty archives the whole vault, including `.obsidian`.
- Use **Archive/Compress selected file or folder…** or the navigator right-click menu to archive just a selected path via the quick-switcher picker. The selected path is preserved inside the ZIP.
- Progress is shown from scanning, writing the archive, finalizing, and downloading through completion. Archives are built in the background on the server and downloaded through token-protected local endpoints (POST-only, loopback-only).
- Temporary ZIP files are always removed after download, cancellation, archive errors, server quit, or after the one-hour job expiry.
- ZIP files are built with the standard stored (uncompressed) method, so no external compression tool is required. Archives are limited to 4 GiB and 65,535 files.
- **Open ZIP archive:** pass a `.zip` path to `--vault` or choose **Archive…** in the desktop launcher. Both stored and deflate entries are extracted to a private temporary folder; traversal, absolute paths, symlinks, encrypted entries, duplicates, unsupported compression, CRC mismatches, and archives over 65,535 entries or 4 GiB are rejected before serving. The vault root is `.obsidian` at the archive root or inside a single top-level folder. Extracted archives are cleaned up on quit/stop and always served read-only so edits are never silently lost.

### Performance and file handling

- Indexes the vault once at startup for constant-time path, filename, and stem lookups; files are scanned without per-file canonicalization syscalls.
- Parses link targets and search text once per file into an incremental cache. Live refreshes only re-read changed or new Markdown files, then rebuild compact index maps.
- Runs the backlink, graph, and search index build off the request path at startup and swaps a coherent snapshot atomically when ready.
- Caches rendered notes in memory, bounded to approximately 8 MiB by default (`VAULTLITE_NOTE_CACHE_MB`), and parsed frontmatter to 1 MiB (`VAULTLITE_FRONTMATTER_CACHE_MB`). Cached entries refresh when their file size or modification time changes.
- Polls file metadata for external changes (default 1000 ms, `VAULTLITE_WATCH_MS`, values below 100 ms are clamped to 100 ms) and exposes a lightweight `/revision` endpoint polled by the browser.
- Serves images as raw bytes through a dedicated `/asset/` endpoint for embeds and standalone image previews. Legacy `/file/` image URLs remain compatible.
- Adds browser cache headers to images and other static files.
- Redirects previously generated `127.0.0.1:<port>/file/...` links into the current viewer. `.md` files are always rendered as notes.

## Benchmarks

Measured on 2026-12-21 with release builds (`cargo build --release --locked`, Rust 1.87.0) on Linux x86_64, comparing the previous `v1.0.2` binary with the current release. The main synthetic vault has 762 files: 600 Markdown notes, 100 project notes, 10 embed-heavy notes, 50 small PNGs, one 200-row `.base` table, and one canvas. Requests used one persistent HTTP/1.1 connection to `127.0.0.1` from a Python standard-library client; timings vary with machine load.

| Operation | v1.0.2 | Current release |
| --- | ---: | ---: |
| Startup to serving | 68–71 ms | 13 ms (≈5× faster) |
| Backlink index ready | 93–96 ms | 47–50 ms (≈2× faster) |
| Warm note fragment (`/fragment/note/...`) | 0.46–0.56 ms | 0.46–0.54 ms |
| Warm full note page (`/note/...`) | 1.9–2.2 ms | 2.1–2.6 ms |
| Embedded note fragment | 1.4–1.5 ms | 1.4–1.7 ms |
| Bases fragment | 1.8–2.0 ms | 1.8–2.1 ms |
| Image asset (`/asset/...`) | 0.53 ms | 0.54–0.65 ms |
| Backlinks (`/backlinks/...`) | 0.46–0.52 ms | 0.44–0.55 ms |
| Graph data (`/graph-data`) | 0.54–0.80 ms | 0.56–0.69 ms |
| Full-text search (`/search?q=...`) | — (not available) | 0.8–1.3 ms |
| Edit save until note and backlinks visible | 21–28 ms | 11–20 ms |
| CLI RSS, 762-file vault | 7.2–7.5 MB | 8.1–8.2 MB |
| CLI RSS, 10,000-file vault | 16.1–16.2 MB | 23.7 MB |
| 10,000-file vault: startup to serving | 0.85–2.0 s | 0.13–0.25 s (≈6–8× faster) |
| 10,000-file vault: index ready | 4.5–5.9 s | 0.6–0.75 s (≈6× faster) |

Startup and memory were measured from the printed URL and Linux `/proc/<pid>/status` `VmRSS` after the index was ready. The extra memory on large vaults is the in-memory search/parsed-note cache required for incremental refresh and full-text search (only Markdown note bodies are indexed; non-Markdown attachments are not). Rendered-note and frontmatter caches remain separately configurable with `VAULTLITE_NOTE_CACHE_MB` and `VAULTLITE_FRONTMATTER_CACHE_MB`.

A literal “100× faster everywhere” is not physically achievable for the interactive paths: localhost responses are already 0.4–2 ms, and a 100× reduction would be a few microseconds, below HTTP and filesystem syscall overhead. The work focused on the operations that actually scaled badly: startup/indexing (5–8× faster via one-pass scanning and cached parsing), save-to-index round trips (incremental single-file refresh), full-text search (new, about 1 ms via an in-memory index), and large-vault graph layout (moved off the main thread into a Web Worker). Hot note rendering, embeds, Bases, and assets remain in the same sub-millisecond-to-few-millisecond range.

### Search follow-up (2026-12-26)

Measured with release builds on a synthetic 2,001-note / 3.2 MB Markdown vault, alternating the `v1.1.1` binary with `v1.1.2` on the same host (machine load varied, so ratios are the useful comparison). The change caches lowercased bodies, scans each body once per token (first match plus count capped at 25), and builds snippets/JSON only for the top 60 ranked results.

| Query shape | `v1.1.1` median | Current median | Speedup |
| --- | ---: | ---: | ---: |
| One unique term | 4.3–15 ms | 4.0–8.8 ms | ~1.1–1.8× |
| Repeated terms matching many notes | 25–74 ms | 11–27 ms | ~2.3–3× |
| Common term matching every note | 17–65 ms | 4.2–9.5 ms | ~4–7× |
| Term matching every note title | 19–56 ms | 6.7–17.5 ms | ~2.8–3.4× |

CLI RSS on this vault rose from ~14–15 MB to ~17–18 MB because lowercased note bodies are retained for search. Interactive note/navigation endpoints stayed within run-to-run noise (roughly 0.4–4 ms).

### Bases/search follow-up (2026-12-27)

Measured on the same host with debug binaries (baseline `c2b7994` vs. current working tree) and a deterministic 5,000-note synthetic vault, 3 measured runs after readiness/warm-up (`python3 scripts/bench_vault.py --vault <fixture> --notes 5000 --runs 3`):

| Path | Baseline median | Current median | Speedup |
| --- | ---: | ---: | ---: |
| Cold default Base (`simple.base`) | 1207.1 ms | 4.7 ms | **~256×** |
| Warm default Base | 1180.7 ms | 4.2 ms | **~284×** |
| Warm filtered/formula Base (`rich.base`) | 1278.7 ms | 71.2 ms | **~18×** |
| Repeated 5-term search query | 232.9 ms | 1.1 ms | **~217×** |

The default Base path now uses snapshot frontmatter/tags/stamps and lazy row construction; repeated searches hit a per-revision query cache. Already-sub-millisecond endpoints remain at the HTTP/syscall floor.

## Command palette and keyboard shortcuts

Press `Ctrl+P` (`Cmd+P` on macOS) to open the command palette. Type to filter commands, use `↑` and `↓` to navigate, press `Enter` to run a command, and press `Escape` to close the palette.

Press `Ctrl+O` to open the quick switcher and `Ctrl+Shift+F` to open vault text search in the left sidebar.

| Command | ID | Default shortcut |
| --- | --- | --- |
| Open command palette | `open-command-palette` | `Ctrl+P` (`Cmd+P` on macOS) |
| Open quick switcher | `open-quick-switcher` | `Ctrl+O` |
| Search files and note text | `open-search` | `Ctrl+Shift+F` |
| Search vault text in quick-switcher view | `open-text-search` | — |
| Open settings | `open-settings` | `Ctrl+,` (`Cmd+,` on macOS) |
| New note | `create-note` | `Ctrl+N` (`Cmd+N` on macOS) |
| Rename current file | `rename-current` | `F2` |
| Toggle left sidebar | `toggle-left-sidebar` | `Alt+Z` |
| Toggle right sidebar | `toggle-right-sidebar` | `Alt+X` |
| Toggle dark mode | `toggle-theme` | `Alt+T` |
| Collapse all folders | `collapse-folders` | `Alt+C` |
| Expand all folders | `expand-folders` | `Alt+Shift+C` |
| Increase note text size | `font-increase` | `Alt+=` |
| Decrease note text size | `font-decrease` | `Alt+-` |
| Reset note text size | `reset-font-size` | `Alt+0` |
| Toggle file-name wrapping | `toggle-left-wrap` | `Alt+W` |
| Toggle TOC wrapping | `toggle-right-wrap` | `Alt+Shift+W` |
| Choose colour palette | `choose-palette` | `Alt+P` |
| Go to vault home | `go-home` | `Alt+H` |
| Open graph view | `open-graph` | `Ctrl+G` (`Cmd+G` on macOS) |
| Toggle local graph | `toggle-local-graph` | `Alt+Shift+G` |
| Toggle edit mode | `toggle-edit-mode` | `Ctrl+E` (`Cmd+E` on macOS) |

The following commands are available from the palette and have no default shortcut:

- Collapse all headings to level 1 — `toggle-toc-level-one`
- Toggle justified text — `toggle-justify`
- Copy the current note — `copy-note`
- Print note — `print-note`
- Download current note or file — `download-current`
- Open the current note in Obsidian — `open-in-obsidian`
- Archive/Compress — `archive-vault`
- Archive/Compress selected file or folder — `archive-selected`
- Edit keyboard shortcuts — `edit-shortcuts`
- Show or hide vault selector (Android app only) — `toggle-android-launcher`
- Show tags — `show-tags`
- Show LAN QR code — `show-qr`
- Show QR code to download current note or file — `show-download-qr`
- New folder — `create-folder`
- Move current file — `move-current`
- Delete current file to trash — `delete-current`
- Open the VaultLite configuration folder — `open-config-folder`
- Exit VaultLite and stop the server — `exit-app`

You can assign shortcuts to these commands in `commands.conf`. This also lets you change or disable existing bindings.

### Shortcut configuration

`commands.conf` is stored next to `launcher.conf`:

| Platform | Location |
| --- | --- |
| Windows | `%APPDATA%\vaultlite\commands.conf` |
| macOS | `~/Library/Application Support/vaultlite/commands.conf` |
| Linux | `$XDG_CONFIG_HOME/vaultlite/commands.conf`, or `~/.config/vaultlite/commands.conf` |

The file is created with documented defaults on first run. Defaults use Obsidian's shortcuts for matching commands (`Ctrl+P` command palette, `Ctrl+O` quick switcher, `Ctrl+Shift+F` search, `Ctrl+G` graph view, `Ctrl+E` edit mode, `Ctrl+,` settings, `Ctrl+N` new note, and `F2` rename); remaining defaults are VaultLite-specific. Edit the `[commands]` section and restart VaultLite to apply changes, run the **Edit keyboard shortcuts** command in the app, or use **Open config folder** / **Edit commands.conf** / **Edit launcher.conf** in the desktop server-start window. The shortcut editor lets you click a shortcut field, press the new key combination (including Alt/Option chords or a standalone function key such as `F2`), clear bindings with Backspace/Delete, marks duplicate bindings in red and prevents saving them, saves `commands.conf`, and applies changes immediately without a restart. `Ctrl+O` is reserved for the quick switcher; legacy `open-search = Ctrl+O` entries are migrated to `Ctrl+Shift+F`.

Example:

```ini
[commands]
toggle-left-sidebar = Ctrl+Shift+L
toggle-right-sidebar = Alt+X
open-command-palette = Ctrl+P
open-search = Ctrl+Shift+F
open-quick-switcher = Ctrl+O

# Use "off" to disable a command's shortcut.
choose-palette = off

# Palette-only commands can also be assigned shortcuts.
copy-note = Alt+Shift+C
open-in-obsidian = Alt+Shift+O
```

Set `VAULTLITE_COMMANDS_FILE` to load the configuration from a different location, for example when running from a portable directory or in tests.

## Command-line mode

The CLI remains available for scripts and headless workflows:

```sh
vaultlite --vault /path/to/vault
```

### Options

| Option | Description |
| --- | --- |
| `--vault <path>` | Path to an Obsidian vault folder or a `.zip` archive. Archives are extracted temporarily and served read-only. |
| `--index <path>` | Optional homepage note path relative to the vault (for archives, relative to the detected vault root), such as `Home.md`. |
| `--port <port>` | Use a fixed port, for example `8080`. The default `0` selects an available local port. |
| `--lan` | Bind `0.0.0.0` instead of `127.0.0.1`, print a security warning, and print the LAN link using the device IP address. |
| `--qr` | Print a Unicode QR code for the LAN URL in the terminal; requires `--lan`. A QR is also printed automatically when `--lan` detects an interactive terminal. |
| `--read-only` | Disable editing and file-management mutations; matching `/api/note/*` and `/api/files/*` requests return `403`. |
| `--allow-remote-write` | Allow LAN clients to save notes and use file-management endpoints (`/api/note/*`, `/api/files/*`) when they have the page token. Off by default; all other local APIs remain loopback-only. |
| `--https` | Serve HTTPS using an automatically generated self-signed certificate (browser warning expected). Also accepts `--tls`. |
| `--no-open` | Do not launch the default browser automatically (also controlled by `VAULTLITE_NO_OPEN=1`). Used by the desktop launcher's child server process. |
| `--help` | Display command-line usage. |

### Environment variables

| Variable | Effect |
| --- | --- |
| `VAULTLITE_CONFIG_DIR` | Override the VaultLite configuration directory (also where default backups are stored). |
| `VAULTLITE_COMMANDS_FILE` | Load command shortcuts from a specific file instead of `commands.conf`. |
| `VAULTLITE_NOTE_CACHE_MB` | Rendered-note cache limit in MiB (default `8`; `0` disables the cache). |
| `VAULTLITE_FRONTMATTER_CACHE_MB` | Frontmatter cache limit in MiB (default `1`; `0` disables the cache). |
| `VAULTLITE_WATCH_MS` | File-watch polling interval in milliseconds (minimum `100`, default `1000`). |
| `VAULTLITE_BACKUP_DIR` | Directory for pre-save note backups (default: `<config dir>/backups`). |
| `VAULTLITE_TRASH_DIR` | Directory for deleted files/folders (default: `<config dir>/trash`). |
| `VAULTLITE_FSYNC_SAVES` | Set to any value to fsync the temporary file before the atomic rename on save (durable against power loss, slower on some filesystems). |
| `VAULTLITE_NO_OPEN` | Set to skip automatic browser launch. |
| `VAULTLITE_HEADLESS` | Internal flag used by the desktop launcher so its child server does not attach a console on Windows. |

Running `vaultlite` without arguments opens the desktop launcher.

## Build from source

VaultLite pins Rust `1.87.0` in `rust-toolchain.toml`. Install that toolchain and the native build prerequisites for your operating system, then run:

```sh
cargo build --release
```

The executable is written to:

- Linux and macOS: `target/release/vaultlite`
- Windows: `target/release/vaultlite.exe`

### Linux prerequisites

On Debian or Ubuntu, install the required packages:

```sh
sudo apt-get install pkg-config libxkbcommon-dev libwayland-dev libx11-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libgl1-mesa-dev
```

### Fast simulation tests (no build required)

For quick frontend debugging without compiling or running the Rust server, `tests/sim.mjs` serves the real `src/assets/` page/CSS/JS against an in-process Node mock backend and drives Chromium with Playwright:

```sh
npm run test:sim:unit   # pure Node mock/API checks, no Playwright needed (~0.2s)
npm run test:sim        # mocked backend interaction suite (~5-7s)
node tests/sim.mjs --filter archive --headed --slow-mo 50   # focused debugging
node tests/sim.mjs --filter settings --keep-open            # leave mock app open
```

The simulation mock implements the fixture subset (search operators/regex, tags, fragments, embedded notes, archive filtering/ZIP downloads, file APIs, commands, QR/network/revision, downloads) for fast UI iteration. See `tests/sim/README.md` for flags, extension points, and limitations. It does not replace the real-binary suite below.

### Browser tests

Run repository checks with `./scripts/check.sh` (formatting, Clippy, Rust/property tests, build, JS syntax, mock simulation unit checks, and `scripts/verify-docs.mjs` contracts). The Playwright regression suite (`tests/browser.mjs`) covers full-text search and operators (including line/block/section/regex), quick switcher, settings, hidden files, tags, editing, read-only mode, remote-write UI, file management, Bases, QR, HTTP and HTTPS, live refresh, graph controls, media viewers, archive filters/cleanup, shortcut editing, mobile drawers, listener cleanup, and accessibility names. It is run by CI against the debug binary and fails if the binary is older than the source/assets:

```sh
cargo build --locked
npm ci
npx playwright install chromium
VAULTLITE_BIN=target/debug/vaultlite npm test
```

Set `PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH` to use an existing Chromium binary.

For a reproducible synthetic Bases/search microbenchmark, run `python3 scripts/bench_vault.py --binary target/release/vaultlite` (optional `--notes`, `--runs`, `--json`).

### Android build

Install JDK 17, Gradle 8.9, Android SDK platform 35, build-tools 35.0.0, and NDK 27.0.12077973. Then run:

```sh
export ANDROID_HOME=/path/to/android-sdk
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.0.12077973"
bash scripts/build-android.sh --native-only
gradle -p android assembleDebug
```

`scripts/build-android.sh` cross-compiles the CLI server for `aarch64-linux-android` and `x86_64-linux-android` and places each binary as `libvaultlite.so` under `android/app/src/main/jniLibs/`. The APK is written to `android/app/build/outputs/apk/debug/app-debug.apk`. Omit `--native-only` to build the native libraries and APK in one step when Gradle is on `PATH`.

## Docker

The root `Dockerfile` builds a multi-stage, non-root runtime image that serves `/vault` on container port `8080`, keeps configuration at `/config` (`VAULTLITE_CONFIG_DIR=/config`), and accepts the standard CLI flags through its entrypoint. Build it locally from the repository root:

```sh
docker build -t vaultlite:local .
```

Run it with the vault and config directories bind-mounted and the port published on localhost (using your host UID/GID so the mounted directories are writable):

```sh
mkdir -p vault config
docker run --rm \
  --user "$(id -u):$(id -g)" \
  -p 127.0.0.1:8080:8080 \
  -v "$PWD/vault:/vault" \
  -v "$PWD/config:/config" \
  vaultlite:local --vault /vault --port 8080 --lan --no-open
```

Alternatively, use the root `docker-compose.yml`, which defines the `vaultlite` service (`build: .`, image `vaultlite:local`, port `127.0.0.1:8080:8080`, and the `./vault:/vault` / `./config:/config` bind mounts):

```sh
mkdir -p vault config
VAULTLITE_UID="$(id -u)" VAULTLITE_GID="$(id -g)" docker compose up --build
```

Open `http://127.0.0.1:8080/`.

The container runs with `--lan` so the server binds `0.0.0.0` inside the container, which Docker port publishing requires; the Compose file still publishes the host port on `127.0.0.1` only. The direct `docker run` default leaves `--allow-remote-write` off, so it is a read-only viewer from the published port; the Compose service opts into `--allow-remote-write` because it is bound to localhost, enabling local editing. Only enable `--allow-remote-write` on a trusted host/port because it lets browser-token clients save notes and mutate files. For a viewer-only container, add `--read-only` (and/or mount the vault with `:ro`; remove `--allow-remote-write` in Compose).

The image runs as non-root UID/GID `10001` by default. The bind-mounted `vault` and `config` directories must be readable (and writable for edits, backups, trash, and configuration) by that user. Either build the image with matching host IDs via the Compose build arguments shown above, override the runtime user with `--user "$(id -u):$(id -g)"` in `docker run`, or add a Compose override such as:

```yaml
services:
  vaultlite:
    user: "1000:1000"
```

ZIP archives passed to `--vault` are extracted to a private temporary folder and served read-only, with `--allow-remote-write` disabled.

`scripts/docker-smoke.sh` runs the automated Docker build-and-smoke test locally; CI runs the same script in `.github/workflows/docker.yml`.

## Cross-platform releases

GitHub Actions builds release archives for:

- Linux x86_64
- Windows x86_64
- macOS Intel (x86_64)
- macOS Apple Silicon (aarch64)
- Android APK (`arm64-v8a` and `x86_64`)

### Release process

Releases follow semantic versioning (`MAJOR.MINOR.PATCH`) and use tags in the form `vX.Y.Z`.

1. CI runs on every pull request and every push to `main`. It checks formatting, runs Clippy with warnings denied and the test suite, performs a debug build, and checks JavaScript and release-script syntax.
2. Add release notes under `## Unreleased` in `CHANGELOG.md` as changes are merged.
3. In GitHub, open **Actions → Release → Run workflow** and enter the release version, such as `0.9.1`.
4. The workflow then:
   - promotes the `Unreleased` entries into a dated version section in `CHANGELOG.md`;
   - updates `Cargo.toml`, `Cargo.lock`, and the README version heading;
   - commits the release as `chore(release): vX.Y.Z` and creates the matching annotated tag;
   - verifies that the tag, Cargo version, README, and changelog agree;
   - builds archives for all four desktop targets and the Android APK; and
   - publishes a GitHub Release using that version's changelog section as the release notes, with all archives and the APK attached.

The workflow fails if `Unreleased` is empty, ensuring that each release has documented changes.

To prepare a release locally instead, run:

```sh
node scripts/prepare-release.mjs 0.9.1
```

Commit the version bump and push the `v0.9.1` tag. The tag-triggered workflow performs the same verification, build, and publishing steps.

The workflows use the repository's default `GITHUB_TOKEN`; no third-party secrets are required. If your organization restricts workflow permissions, enable permission for GitHub Actions to create and approve releases under **Settings → Actions → General**.

### Windows behavior

The Windows executable is built with the GUI subsystem, so starting it normally does not open a terminal window. When CLI arguments are supplied, VaultLite attaches to the invoking PowerShell or Command Prompt session. When launched directly with CLI arguments, it opens a console so command-line diagnostics remain available.

## Launcher preferences

The desktop launcher remembers the last selected vault, up to eight recent vault folders, the last homepage entry, and up to eight recent homepage entries. These settings are stored locally in `launcher.conf`:

| Platform | Location |
| --- | --- |
| Windows | `%APPDATA%\vaultlite\launcher.conf` |
| macOS | `~/Library/Application Support/vaultlite/launcher.conf` |
| Linux | `$XDG_CONFIG_HOME/vaultlite/launcher.conf`, or `~/.config/vaultlite/launcher.conf` |

Only vault folder/ZIP archive paths and homepage paths are stored. Vault contents are not copied or uploaded. Missing recent folders or archives are ignored at startup. ZIP archives are re-extracted to a temporary folder when restored and are not modified.

Folders or archives without an `.obsidian` directory are allowed after a one-time warning/confirmation and remain in the recent list like regular vaults. Missing folders are ignored at startup, and saved entries are revalidated when the launcher starts.

Keyboard shortcut overrides are stored separately in `commands.conf` in the same configuration directory. See [Shortcut configuration](#shortcut-configuration).

## Known limitations

VaultLite is designed to be a lightweight local viewer, not a complete Obsidian replacement. The following are not implemented:

- Rich-text/WYSIWYG editing (edit mode edits raw Markdown only)
- Obsidian plugins
- Dataview
- Full Obsidian Bases feature parity (map views, embeddings/HTML in expressions, and every plugin-specific function are not implemented)
- Graph groups/color rules and force-tuning sliders (type/folder/orphan filters and local-graph depth are supported)
- Dedicated tag pages (tags are navigable through the tags panel and `tag:` search)
- LaTeX math typesetting and Mermaid diagram rendering (code blocks are shown as code)
- OS-event filesystem watching (changes are detected by polling metadata; default interval 1 second)
- Writing changes back into ZIP archives (archives open read-only from a temporary extraction)

Live refresh updates the navigator, search index, backlinks, and current view after external file edits or new files. Renames and deletions are picked up by the same refresh cycle; the editor warns if its note changed on disk.

## Architecture

See [ARCHITECTURE.md](ARCHITECTURE.md) for details about the server, rendering pipeline, front-end modules, configuration flow, security model, and implementation notes.

## Dependencies and build notes

- The local server is based on `tiny_http`.
- The desktop launcher uses `eframe` 0.30 with the OpenGL renderer and X11 integration enabled.
- The folder picker uses `tinyfiledialogs` to avoid a heavier asynchronous dialog stack.
- Both desktop-only dependencies are excluded from Android builds via Cargo target configuration; the APK runs the CLI server binary inside `jniLibs`.
- Optional `eframe` integrations, including the Wayland renderer, web screen reader, and persistence, are disabled.
- Release builds strip symbols and use thin LTO with a single codegen unit to reduce executable size.
- The unused direct URL, IDNA, and image dependencies have been removed.
- Playwright is a development-only dependency for `tests/browser.mjs`; the application itself has no JavaScript runtime dependencies.
- `.cargo/config.toml` asks Cargo to prefer dependency versions compatible with the package MSRV when resolving a fresh lockfile. CI builds with the pinned Rust 1.87.0 toolchain.
- On Windows, the launcher uses the GUI subsystem for normal startup while preserving console diagnostics for CLI use.

## Reporting issues

When opening a bug report, include:

- Your operating system
- Your VaultLite version
- Your Rust version, if you built from source
- The steps needed to reproduce the issue

Do not attach private vault contents. Use a minimal sample vault to demonstrate the problem.

## License

VaultLite is licensed under the [MIT License](LICENSE).

