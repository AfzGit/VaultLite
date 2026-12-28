# VaultLite frontend simulation harness

Fast frontend/interaction debugging and tests for the **real** browser assets
(`src/assets/page.html`, `app.css`, `app.js`) against an in-memory mock backend.
No Rust binary, Cargo build, or VaultLite server process is used: an in-process
Node `http.createServer` on `127.0.0.1:0` serves the shell and simulated API
routes, and Playwright drives Chromium.

Use it for quick UI iteration, then run `npm test` (the real-binary browser
suite) before merging.

## Files

| File | Purpose |
| --- | --- |
| `tests/sim.mjs` | Scenario runner/CLI (`--headed`, `--filter`, `--slow-mo`, `--keep-open`, `--jobs`, `--serial`, `--verbose`, `--help`) |
| `tests/sim/server.mjs` | In-process HTTP mock: shell rendering, static assets, fragments, search/tags/revision/network/QR/raw/backlinks, downloads, note/file APIs, archive jobs, commands |
| `tests/sim/vault.mjs` | In-memory fixture vault, lightweight Markdown/embed renderer, search parser/evaluator, tags/tasks/frontmatter/backlinks, archive filtering |
| `tests/sim/zip.mjs` | Minimal stored ZIP writer for real archive download bytes |

## Run

```bash
# Pure Node/API mock checks: no Playwright/Chromium needed (~0.2s)
npm run test:sim:unit

# Full interaction scenarios against the mocked backend (~5-7s)
npm run test:sim

# Focused interactive debugging
node tests/sim.mjs --filter archive --headed --slow-mo 50
node tests/sim.mjs --filter settings --keep-open
node tests/sim.mjs --jobs 2 --verbose
```

`--headed` requires a display. `PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH` overrides
the Chromium executable; the runner otherwise tries Playwright's default and
the cached Chromium paths used by this repository.

## Adding scenarios

Add a `scenario('name', async ({ server, baseUrl, newPage, options }) => { ... })`
block in `tests/sim.mjs`. Each scenario gets the shared mock server, its base
URL, and isolated Playwright contexts/pages via
`await newPage({ viewport, initScript, contextOptions })`. The runner fails a
scenario on uncaught page errors and prints the failing assertion and runtime.

Useful handles:

- `server.vault` — fixture files and search/archive helpers; `server.requests`
  records every mock request; `server.state` tracks saves, commands, archive jobs.
- `server.config` — mock runtime config (`vaultName`, `token`, bindings, flags).
- `page` — real `app.js` interactions; downloads use actual mock response bytes.
- `startSimServer(options)` — start an isolated throwaway mock server in a
  scenario when exercising mutating APIs.

## Coverage

The default suite covers shell boot and route smoke tests; sidebar search
operators (`tag:`, `file:`, `content:`, `task-todo:`, `line:`, `block:`,
`section:`, `/regex/`) and the search toggle; quick switcher file navigation
and popup text search; settings theme/hidden-files/shortcut dialog; archive
dialog, four Custom inputs, progress/download/cancel and filtering; context
menu download/archive; wide tables, nested block embeds, image click/viewer
layout/backlinks and fallback links; mobile drawers, hidden resize controls and
Android launcher placement; plus pure Node checks for search, archive filters,
ZIP bytes and mutating mock APIs.

The mock Markdown renderer and search engine are lightweight test doubles for
the fixture subset, not full Rust/Obsidian parity. Use `npm test` for
end-to-end coverage against the real compiled server.
