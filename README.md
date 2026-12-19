# VaultLite 1.0.2

**VaultLite** is a lightweight local browser for [Obsidian](https://obsidian.md) vaults. It serves a vault locally at `127.0.0.1` and opens it in your default browser—without uploading your notes or exposing the server to your local network.

The desktop launcher lets you choose a vault, optionally select a homepage note, and start or stop the local server. For scripts and headless workflows, VaultLite also provides a command-line mode.

- **CLI memory usage:** less than `8 MB`
- **Desktop launcher memory usage:** approximately `70 MB`
- **Access:** local machine only by default (`127.0.0.1`); opt-in LAN mode (`--lan` or **Allow LAN access**) binds `0.0.0.0` and prints the LAN link
- **Mode:** read-only by default, with optional raw Markdown edit mode

![VaultLite screenshot](https://github.com/user-attachments/assets/450f3c16-a64e-45bc-aee8-c884c14b8fd2)

## Getting started

### Desktop application (recommended)

1. Open the [GitHub Releases](../../releases) page.
2. Download the archive for your operating system.
3. Extract the archive and run `vaultlite` (`vaultlite.exe` on Windows).
4. Choose a vault folder and, optionally, a homepage note.
5. Optionally set a custom port (`0` picks a free port automatically) and select **Start server** to open the vault in your default browser.

If the selected folder does not contain an `.obsidian` directory, the launcher warns you once and asks whether you are sure before adding it to Recent vaults. Non-Obsidian folders can still be browsed as plain Markdown/files.

The launcher includes the following controls:

| Control | Description |
| --- | --- |
| **Choose vault** | Select a folder with the native folder picker. Folders without `.obsidian` require confirmation. It starts in the last-used location. |
| **Recent vaults** | Reopen any of the last eight selected vault or folder paths. |
| **Homepage picker** | Choose a Markdown homepage from the selected vault. |
| **Recent homepages** | Reuse any of the last eight selected homepage entries. |
| **Homepage note** | Optionally enter a path relative to the vault, such as `Home.md`. |
| **Port** | Optional server port; `0` selects a free port automatically. |
| **Start server** | Start the local vault server and open the vault in your default browser. |
| **Allow LAN access (0.0.0.0)** | Opt in to serving the vault to other devices on the local network. Shows a warning while enabled. |
| **Open browser** | Reopen the current VaultLite URL if you closed the browser tab. |
| **Stop server** | Stop serving the vault. Closing the launcher also stops the server. |

By default the server binds only to `127.0.0.1` and is not accessible from other devices on your LAN. If you enable **Allow LAN access (0.0.0.0)** or pass `--lan` on the CLI, VaultLite binds `0.0.0.0`, prints a warning, and shows the LAN link using this device's IP address (for example `http://192.168.1.25:8080/`). Anyone on that network can read the vault while LAN access is active, so only use it on trusted networks. Vault contents are never uploaded anywhere.

### Android APK

The Android package embeds the same Rust server binary and displays the VaultLite web UI in a WebView, so all rendering, search, Bases, Canvas, and embeds behave like the desktop CLI server.

1. Install the `android` APK from the release assets, or build it locally.
2. Launch **VaultLite** and grant all-files access when prompted so the app can read an existing Obsidian vault from shared storage.
3. Enter the vault folder path, for example `/storage/emulated/0/Documents/Obsidian`, and tap **Open vault**. Folders without an `.obsidian` directory show a confirmation warning before opening.
4. Optionally set a custom port (`0` picks a free port automatically). The app starts the bundled server and loads it in the WebView.

The APK includes `arm64-v8a` and `x86_64` server binaries. The Android build does not include the desktop eframe launcher or native folder picker. Enable **Allow LAN access (0.0.0.0)** on the Android screen to start the server with `--lan` and show the LAN link using the device's IP address.

## Features

### Notes and links

- Renders CommonMark Markdown, including tables, strikethrough, task lists, and footnotes.
- Supports Obsidian wiki links: `[[Note]]`, `[[folder/Note]]`, `[[Note|Alias]]`, heading links such as `[[Note#Heading]]` and `[[#Heading]]`, and normalized heading anchors (spaces/Unicode become matching slug ids).
- Resolves wiki links relative to the current note first, then relative to the vault. A case-insensitive filename fallback is also supported.
- Opens `[[document.pdf]]` in a new browser tab. PDF responses are served inline so the browser's PDF viewer can display them.
- Resolves other local file links within the vault. Image links open in the VaultLite reading pane.
- Supports Markdown image and file links relative to the current note, including destinations with spaces, angle-bracket destinations, and optional Markdown link titles.
- Supports image embeds such as `![[image.png]]`, `![[image.png|Alt text]]`, and width hints such as `![[image.png|320]]`.
- Resolves extensionless image embeds by attachment filename stem, including dotted titles such as `1.04) Wudu (Ablution)`.
- Supports note embeds with `![[Note]]` and `![[Note.md]]`, plus heading-section embeds such as `![[Note#Heading]]` (only that section, including nested subheadings, is rendered). Embedded notes render inline as Markdown and include a control for opening the source note.
- Detects direct and indirect recursive note embeds and displays a **Recursive embed stopped** notice instead of entering an infinite loop. Depth and total-size limits protect against very large embed graphs.
- Re-renders embedded notes on each request so edits to their source files appear immediately.

### Bases and Canvas

- Opens `.base` files as in-browser previews rather than downloads. The first configured view is displayed as a table, list, or card grid.
- Supports common file fields and simple `note.<property>` frontmatter columns in Bases previews.
- Opens `.canvas` files in a read-only board viewer. Text, group, file, and link nodes are drawn at their saved coordinates, with connecting edges.
- Supports Canvas board dragging, zooming, and fit-to-window controls. `Ctrl` + scroll zooms around the point beneath the cursor.
- Renders basic Markdown in Canvas text nodes, including headings, lists, **bold**, *italic*, `code`, strikethrough, and highlights.

### Navigation and search

- Provides a compact, nested file navigator with icons for folders, Markdown notes, Bases, canvases, images, and other files.
- Uses fuzzy filename search by default, with typo tolerance, subsequence matching, and multi-word queries. Closer filename matches rank higher than folder-name matches.
- Shows matching files in their folder hierarchy. Folder names are searchable, but filename matches receive higher priority.
- Includes a separate search field for headings in the current note.
- Press `/` or `Ctrl+O` to focus file search. Press `Escape` to clear the active search.
- Includes a right-hand table of contents (TOC) with expandable and collapsible sections. The current heading is highlighted while scrolling.
- Clicking a TOC heading scrolls it to the top and expands its subheadings. Collapsing and reopening a section reveals the next heading level.
- Keeps the TOC and file navigator in separate, full-height sidebars. Both sidebars can be resized independently.
- Provides a toolbar control to collapse all TOC headings to level 1.
- Displays inbound backlinks and outgoing links in a two-column section at the bottom of notes and image views. Links to images, PDFs, canvases, Bases, and other media are included too.

### Graph view

- Opens an interactive vault link graph from the toolbar, the **Open graph view** command, or `Alt+G`.
- Shows every indexed vault file as a node (notes, images, PDFs, canvases, Bases, and other attachments, including isolated files) and every wiki/Markdown link as an edge, reusing the background backlink index and lazily cached compact JSON.
- Drawn on a single canvas with a spatial-grid force layout that stops once stable, pan/zoom around the cursor, draggable nodes, search highlighting, **Fit**, **Reheat**, and click-to-open-note navigation.
- Works with in-page fragment navigation and Back/Forward history, and keeps its styling in sync with theme/palette changes.
- Includes a compact **Local graph** panel above the table of contents: toggle it from the sidebar button, the **Toggle local graph** command, or `Alt+Shift+G`. It shows the open note and its direct incoming/outgoing links (up to 80 neighbors) as a lightweight radial canvas with wheel zoom (up to 16×), drag-to-pan, **Fit**, hover labels, and click-to-open; the selection persists across views.

### Editing

- Toggle edit mode from the pencil button in the right sidebar, the **Toggle edit mode** command, or `Alt+E`.
- Opens the current Markdown note as raw text in the reading pane; **Save** writes it back to the vault, while **Cancel** restores the rendered view (and asks before discarding unsaved changes).
- `Ctrl+S` / `Cmd+S` saves while editing; `Escape` cancels.
- Saving refreshes the rendered note, frontmatter cache, backlinks, local graph, and full graph data automatically.
- Only existing Markdown files inside the vault can be edited; creating, renaming, or deleting files is not supported.

### Reading and layout

- Includes dark and light themes. Dark mode is the default for new visitors, and the selected theme is saved in the browser.
- Provides responsive layouts: below 1024 px, the TOC moves below the note; below 760 px, both the file navigator and TOC become touch-friendly slide-in drawers with backdrops.
- Keeps the right-sidebar toggle visible in the top-right rail whether the TOC is open or closed.
- Provides icon-only controls with tooltips for folder expansion, sidebar visibility and resizing, independent wrapping of the file tree and TOC, and note-body text size.
- Keeps note font-size changes separate from sidebar text sizes.
- Supports optional filename and TOC wrapping, as well as justified note text.
- Preserves the application shell and file tree when navigating between notes, image previews, Bases, and Canvas views. These view changes fetch only the content fragment.
- Supports browser Back and Forward navigation between views.

### Performance and file handling

- Indexes the vault once at startup for constant-time path, filename, and stem lookups.
- Caches rendered notes in memory, bounded to approximately 8 MiB. Cached notes are refreshed when their file size or modification time changes.
- Serves images as raw bytes through a dedicated `/asset/` endpoint for embeds and standalone image previews. Legacy `/file/` image URLs remain compatible.
- Adds browser cache headers to images and other static files.
- Redirects previously generated `127.0.0.1:<port>/file/...` links into the current viewer. `.md` files are always rendered as notes.

## Benchmarks

Measured on 2026-12-19 with a release build (`cargo build --release --locked`, Rust 1.87.0) on Linux 5.15 x86_64, Intel Core i5-4210U, using a synthetic vault of 762 files: 600 Markdown notes, 100 project notes, 10 embed-heavy notes, 50 synthetic PNG attachments, one 200-row `.base` table, and one canvas. Requests used one persistent HTTP/1.1 connection to `127.0.0.1` from a Python standard-library client.

| Request | Median | p95 |
| --- | ---: | ---: |
| Warm note fragment (`/fragment/note/...`) | 0.38 ms | 0.48 ms |
| Cold note fragment | 0.64 ms | 0.75 ms |
| Warm full note page (`/note/...`) | 0.99 ms | 1.23 ms |
| Cold full note page | 1.58 ms | 2.05 ms |
| Embedded note fragment | 0.97 ms | 1.06 ms |
| Embedded note full page | 1.57 ms | 1.88 ms |
| Bases fragment | 1.59 ms | 1.70 ms |
| Bases full page | 2.37 ms | 2.60 ms |
| Image asset (`/asset/...`) | 0.40 ms | 0.58 ms |
| Backlinks (`/backlinks/...`) | 0.33 ms | 0.35 ms |

Startup and memory for the same release build:

| Metric | Result |
| --- | ---: |
| Startup to serving | 39.7 ms |
| First page response after launch | 42.6 ms |
| Backlink index ready | 43.4 ms |
| CLI RSS, 1-file vault | 6.0 MiB |
| CLI RSS, 762-file vault | 6.8 MiB |
| CLI RSS, 10,000-file vault | 15.8 MiB |

Latency covers localhost request/response with no artificial network delay; actual browser rendering and network transfer are separate. Memory is Linux `/proc/<pid>/status` `VmRSS` after the vault and backlink index were ready.

## Command palette and keyboard shortcuts

Press `Ctrl+P` (`Cmd+P` on macOS) to open the command palette. Type to filter commands, use `↑` and `↓` to navigate, press `Enter` to run a command, and press `Escape` to close the palette.

Press `Ctrl+O` to open file search.

| Command | Default shortcut |
| --- | --- |
| Open command palette | `Ctrl+P` (`Cmd+P` on macOS) |
| Search files | `Ctrl+O` |
| Toggle left sidebar | `Alt+Z` |
| Toggle right sidebar | `Alt+X` |
| Toggle dark mode | `Alt+T` |
| Collapse all folders | `Alt+C` |
| Expand all folders | `Alt+Shift+C` |
| Increase note text size | `Alt+=` |
| Decrease note text size | `Alt+-` |
| Reset note text size | `Alt+0` |
| Toggle file-name wrapping | `Alt+W` |
| Toggle TOC wrapping | `Alt+Shift+W` |
| Choose colour palette | `Alt+P` |
| Go to vault home | `Alt+H` |
| Open graph view | `Alt+G` |
| Toggle local graph | `Alt+Shift+G` |
| Toggle edit mode | `Alt+E` |

The following commands are available from the palette and have no default shortcut:

- Collapse all headings to level 1
- Toggle justified text
- Copy the current note
- Open the current note in Obsidian
- Open the VaultLite configuration folder
- Exit VaultLite and stop the server

You can assign shortcuts to these commands in `commands.conf`. This also lets you change or disable existing bindings.

### Shortcut configuration

`commands.conf` is stored next to `launcher.conf`:

| Platform | Location |
| --- | --- |
| Windows | `%APPDATA%\vaultlite\commands.conf` |
| macOS | `~/Library/Application Support/vaultlite/commands.conf` |
| Linux | `$XDG_CONFIG_HOME/vaultlite/commands.conf`, or `~/.config/vaultlite/commands.conf` |

The file is created with documented defaults on first run. Edit the `[commands]` section and restart VaultLite to apply changes.

Example:

```ini
[commands]
toggle-left-sidebar = Ctrl+Shift+L
toggle-right-sidebar = Alt+X
open-command-palette = Ctrl+P
open-search = Ctrl+O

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
| `--vault <path>` | Path to the Obsidian vault. |
| `--index <path>` | Optional homepage note path relative to the vault, such as `Home.md`. |
| `--port <port>` | Use a fixed port, for example `8080`. The default `0` selects an available local port. |
| `--lan` | Bind `0.0.0.0` instead of `127.0.0.1`, print a security warning, and print the LAN link using the device IP address. |
| `--help` | Display command-line usage. |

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

### Android build

Install JDK 17, Gradle 8.9, Android SDK platform 35, build-tools 35.0.0, and NDK 27.0.12077973. Then run:

```sh
export ANDROID_HOME=/path/to/android-sdk
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.0.12077973"
bash scripts/build-android.sh --native-only
gradle -p android assembleDebug
```

`scripts/build-android.sh` cross-compiles the CLI server for `aarch64-linux-android` and `x86_64-linux-android` and places each binary as `libvaultlite.so` under `android/app/src/main/jniLibs/`. The APK is written to `android/app/build/outputs/apk/debug/app-debug.apk`. Omit `--native-only` to build the native libraries and APK in one step when Gradle is on `PATH`.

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

Only vault folder paths and homepage paths are stored. Vault contents are not copied or uploaded. Missing recent folders are ignored at startup.

Folders without an `.obsidian` directory are allowed after a one-time warning/confirmation and remain in the recent list like regular vaults. Missing folders are ignored at startup, and saved entries are revalidated when the launcher starts.

Keyboard shortcut overrides are stored separately in `commands.conf` in the same configuration directory. See [Shortcut configuration](#shortcut-configuration).

## Known limitations

VaultLite is designed to be a lightweight local viewer, not a complete Obsidian replacement. The following are not implemented:

- Rich-text/WYSIWYG editing (edit mode edits raw Markdown only)
- Creating, renaming, or deleting vault files and folders
- Obsidian plugins
- Dataview
- Full Obsidian Bases expression evaluation, including filters, formulas, grouping, and sorting
- Advanced graph controls such as filters, groups, and force-tuning sliders
- Live reload

The vault directory index is built at startup. Restart VaultLite after adding or renaming files so the navigator and link index can be refreshed.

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

