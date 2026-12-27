# Agent context audit

This records the audit of instruction/prose files that agents load. Machine-checkable contracts were moved into code/tests/scripts; only judgment calls remain in `AGENTS.md`.

## Inventory and measured context cost

Token estimate = `ceil(bytes / 4)`; before values are from `v1.1.1` (`2c3a7f9`), after values are from `v1.1.2`.

| File | Before (bytes / est. tokens) | After (bytes / est. tokens) | Disposition |
| --- | ---: | ---: | --- |
| `AGENTS.md` | 4195 / 1048 | 1637 / 410 | Trimmed to pointers + non-automated judgment calls. |
| `ARCHITECTURE.md` | 36956 / 9214 | 15791 / 3948 | Removed duplicated inventories; kept request flows, security/routing contracts, and invariant table. |
| `CONTRIBUTING.md` | 900 / 225 | 724 / 181 | Points at `scripts/check.sh`/browser suite instead of copying checks. |
| `SECURITY.md` | 731 / 183 | 720 / 180 | Kept trust-boundary policy; current guards are tested. |
| `.github/PULL_REQUEST_TEMPLATE.md` | 266 / 66 | 339 / 85 | Points at check scripts; added escaping reminder. |
| `.github/RELEASE_CHECKLIST.md` | 1057 / 263 | 894 / 224 | Trimmed duplicated workflow/build details. |
| Total agent instruction docs | 44105 / 10999 | 20105 / 5028 | 54% fewer bytes / ~5970 fewer est. tokens. |

No `skills/`, `.cursor/`, `.cursorrules`, `.opencode/`, or `.claude/` instruction files exist in the repository. `README.md` is user documentation; it grew slightly to add command IDs so `scripts/verify-docs.mjs` can check it mechanically, but it is not part of the checked agent-instruction budget.

## Converted from prose to executable safeguards

| Former prose rule | Safeguard |
| --- | --- |
| CI commands, single-test invocation | `scripts/check.sh` is the single local/CI entry point; CI calls it. |
| Toolchain/dependency pins and MSRV | `scripts/verify-docs.mjs` checks Rust 1.87, exact eframe/tinyfiledialogs/windows-sys pins, `.cargo` fallback, and pinned workflow toolchain. |
| Release workflow concurrency/runner policy | `scripts/verify-docs.mjs` rejects workflow-level `concurrency` and retired runner images, and requires `macos-15-intel`/`macos-15`. |
| Command IDs match handlers/template/README | `verify-docs.mjs` compares `DEFAULT_BINDINGS`, `app.js`, and README IDs; `render_template` derives its list from `DEFAULT_BINDINGS`; config property tests round-trip parse/save. |
| Environment variables documented | `verify-docs.mjs` extracts `VAULTLITE_*` string literals from Rust source and checks README. |
| Route table matches server | `verify-docs.mjs` extracts route literals from `respond`/`respond_api` and checks `ARCHITECTURE.md`. |
| Invariant table references real tests | `verify-docs.mjs` checks every named invariant test exists. |
| Rebuild embedded assets before browser tests | `tests/browser.mjs` compares binary mtime with source/assets and fails with a rebuild message. |
| URL encoding, escaping, path traversal, symlink escape | Property tests in `property_tests.rs`; existing path/HTTP tests. |
| TOC ordering vs embeds, recursion limits, callout continuations, link parsing | Property/regression tests covering every historical bug category. |
| Note cache correctness across file-set changes | New file-set invalidation in `rebuild_snapshot`, property test comparing cached output after add/remove. |
| TOC arrow clicks + listener cleanup | Direct SVG-child click test and window/document listener-balance test in `tests/browser.mjs`; `setupToc` now removes prior listeners/observer. |
| `/api/*` POST-only/token checks | Property test loops all API routes for GET/PUT/no-token/wrong-token rejection plus existing HTTP integration test. |
| Vault archive filter/ZIP rules, range headers, download headers, preferences, atomic writes, backup rotation | Property tests in `property_tests.rs`. |

## What remains in `AGENTS.md` and why it earns the tokens

- **Check pointers** (`scripts/check.sh`, `npm test`, app run, config isolation): executable names supersede copied flags; config isolation prevents user-profile writes.
- **Android pointer:** platform toolchain is not runnable in the normal Rust/JS check path; README owns the detailed steps.
- **`url_path` reminder:** tests catch wrong encodings after the fact, but cannot choose the helper for a newly written link; one line avoids a recurring mistake.
- **Untrusted-content and raw-HTML policy:** current server/client fields and APIs are tested, but future UI code could still add a raw `innerHTML` sink; the security model is a product decision that static tests cannot infer.
- **Windows executable lock:** OS-specific build lock is not reproducible on Linux CI.

Everything else removed from `AGENTS.md` is either enforced by the scripts/tests above or duplicated by a pointer/file, so it did not justify its context cost.
