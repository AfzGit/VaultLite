#!/usr/bin/env bash
# Local checks mirrored by .github/workflows/ci.yml. Browser tests run
# separately with `npm test` after building the debug binary.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
cargo build --locked
node --check src/assets/app.js
for file in scripts/*.mjs tests/browser.mjs tests/sim.mjs tests/sim/*.mjs; do
  node --check "$file"
done
node tests/sim.mjs --filter unit
node scripts/verify-docs.mjs
node scripts/tooling-tests.mjs
node scripts/agent-context-audit.mjs
