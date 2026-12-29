#!/usr/bin/env node
// Machine-checkable repository contracts. Anything that can drift between
// docs, workflows, source, and tests is asserted here instead of repeated as
// agent prose. Run from repo root: node scripts/verify-docs.mjs
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const read = file => readFileSync(join(root, file), 'utf8');
const readDir = dir => readdirSync(join(root, dir));
const errors = [];

function check(condition, message) {
  if (!condition) errors.push(message);
}

function unique(values) {
  return [...new Set(values)].sort();
}

function extractDefaultBindings() {
  const config = read('src/config.rs');
  const match = config.match(/pub const DEFAULT_BINDINGS[^=]*= &\[([\s\S]*?)\n\];/);
  check(Boolean(match), 'src/config.rs: DEFAULT_BINDINGS array not found');
  if (!match) return [];
  return [...match[1].matchAll(/\("([a-z0-9-]+)",\s*"([^"]*)"\)/g)].map(match => ({
    id: match[1],
    keys: match[2],
  }));
}

function extractAppCommandIds() {
  const app = read('src/assets/app.js');
  const start = app.indexOf('const commands = [');
  const end = app.indexOf('const runCommand', start);
  check(start >= 0 && end > start, 'src/assets/app.js: commands array not found');
  if (start < 0 || end <= start) return [];
  return [...app.slice(start, end).matchAll(/\bid:\s*'([a-z0-9-]+)'/g)].map(match => match[1]);
}

function documentPathIn(file, sectionStart, sectionEnd) {
  const text = read(file);
  const start = text.indexOf(sectionStart);
  const end = sectionEnd ? text.indexOf(sectionEnd, start) : -1;
  check(start >= 0, `${file}: missing section ${JSON.stringify(sectionStart)}`);
  if (start < 0) return '';
  check(!sectionEnd || end > start, `${file}: missing section ${JSON.stringify(sectionEnd)}`);
  return sectionEnd && end > start ? text.slice(start, end) : text.slice(start);
}

function checkCommands(bindings) {
  const ids = bindings.map(binding => binding.id);
  check(unique(ids).length === ids.length, 'DEFAULT_BINDINGS contains duplicate command IDs');
  const appIds = extractAppCommandIds();
  check(
    JSON.stringify(unique(ids)) === JSON.stringify(unique(appIds)),
    `command IDs differ between DEFAULT_BINDINGS and app.js:\n  config only: ${unique(ids).filter(id => !appIds.includes(id)).join(', ') || '(none)'}\n  app only: ${unique(appIds).filter(id => !ids.includes(id)).join(', ') || '(none)'}`,
  );

  const readmeSection = documentPathIn(
    'README.md',
    '## Command palette and keyboard shortcuts',
    '## Command-line mode',
  );
  const documented = unique(
    [...readmeSection.matchAll(/`([a-z][a-z0-9]*(?:-[a-z0-9]+)+)`/g)]
      .map(match => match[1])
      .filter(id => ids.includes(id) || /^[a-z]+(?:-[a-z]+)+$/.test(id)),
  );
  check(
    JSON.stringify(unique(ids)) === JSON.stringify(documented),
    `README.md command section is out of sync with DEFAULT_BINDINGS:\n  missing: ${unique(ids).filter(id => !documented.includes(id)).join(', ') || '(none)'}\n  undocumented IDs: ${documented.filter(id => !ids.includes(id)).join(', ') || '(none)'}`,
  );

  const configSource = read('src/config.rs');
  check(
    configSource.includes('fn render_template(bindings: &BTreeMap<String, String>) -> String'),
    'src/config.rs: render_template missing',
  );
  check(
    !configSource.includes('#   open-command-palette, open-search'),
    'src/config.rs: template command list must be derived from DEFAULT_BINDINGS, not hand-maintained',
  );
}

function checkEnvironmentVariables() {
  const source = read('src/main.rs') + read('src/config.rs');
  const variables = unique([...source.matchAll(/"(VAULTLITE_[A-Z0-9_]+)"/g)].map(match => match[1]));
  const readmeSection = documentPathIn('README.md', '### Environment variables', '## Build from source');
  for (const variable of variables) {
    check(readmeSection.includes(`\`${variable}\``), `README.md environment table is missing ${variable}`);
  }
  const documented = unique(
    [...readmeSection.matchAll(/`(VAULTLITE_[A-Z0-9_]+)`/g)].map(match => match[1]),
  );
  check(
    documented.every(variable => variables.includes(variable)),
    `README.md documents env vars not read by the server: ${documented.filter(variable => !variables.includes(variable)).join(', ')}`,
  );
}

function checkRoutes() {
  const source = read('src/main.rs');
  const architecture = read('ARCHITECTURE.md');
  const surface = documentPathIn('ARCHITECTURE.md', '## HTTP surface', '## Vault snapshots');
  const respondStart = source.indexOf('fn respond(request:');
  const respondEnd = source.indexOf('fn set_listener_nodelay', respondStart);
  const apiStart = source.indexOf('fn respond_api(');
  const apiEnd = source.indexOf('fn send_html', apiStart);
  check(respondStart >= 0 && respondEnd > respondStart, 'src/main.rs: respond function not found');
  check(apiStart >= 0 && apiEnd > apiStart, 'src/main.rs: respond_api function not found');
  if (respondStart < 0 || apiStart < 0) return;
  const respond = source.slice(respondStart, respondEnd);
  const api = source.slice(apiStart, apiEnd);
  const routes = unique([
    ...[...respond.matchAll(/(?:\.(?:strip_prefix|starts_with)|==)\s*"(\/[^"{}]*)/g)].map(match => match[1]),
    ...[...api.matchAll(/"(\/api\/[^"]*)"/g)].map(match => match[1]),
  ]);
  for (const route of routes) {
    if (route === '/api/') continue; // covered by /api/* in the route table
    check(surface.includes(route), `ARCHITECTURE.md HTTP surface does not mention ${route}`);
  }
  for (const route of [
    '/revision',
    '/search',
    '/raw/',
    '/backlinks/',
    '/graph-data',
    '/local-graph/',
    '/canvas-data/',
    '/fragment/',
    '/media/',
    '/download/',
    '/asset/',
    '/file/',
    '/graph',
    '/image/',
    '/base/',
    '/canvas/',
    '/note/',
    '/api/archive',
    '/api/archive/status',
    '/api/archive/download',
    '/api/commands',
    '/api/note/',
    '/api/open-config-folder',
    '/api/quit',
  ]) {
    check(architecture.includes(route), `ARCHITECTURE.md route section is missing ${route}`);
  }
}

function checkInvariantTable() {
  const source =
    read('src/main.rs') + read('src/config.rs') + read('src/property_tests.rs') + read('src/bases.rs');
  const architecture = read('ARCHITECTURE.md');
  const start = architecture.indexOf('## Enforced invariants');
  const end = architecture.indexOf('\n## ', start + 3);
  check(start >= 0, 'ARCHITECTURE.md: missing "## Enforced invariants" section');
  if (start < 0) return;
  const section = architecture.slice(start, end < 0 ? undefined : end);
  const actualTests = new Set(
    [...source.matchAll(/#\[test\]\s*(?:#\[[^\]]*\]\s*)*fn\s+([a-z][a-z0-9_]*)\s*\(/g)].map(
      match => match[1],
    ),
  );
  const tableTestNames = [];
  for (const line of section.split('\n')) {
    if (!line.startsWith('|') || line.startsWith('| ---') || line.includes('Tests |')) continue;
    const cells = line.split('|').map(cell => cell.trim());
    const cell = cells[cells.length - 2] || '';
    for (const match of cell.matchAll(/`([a-z][a-z0-9_]*)`/g)) {
      tableTestNames.push(match[1]);
    }
  }
  check(tableTestNames.length > 0, 'ARCHITECTURE.md: invariant table has no test names');
  for (const name of unique(tableTestNames)) {
    check(actualTests.has(name), `ARCHITECTURE.md: invariant table references missing #[test] ${name}`);
  }
  const required = [
    'property_encoded_paths_round_trip_and_safe_join_confines_paths',
    'property_html_and_json_escaping_round_trip_without_raw_markup',
    'property_markdown_destinations_and_rewriting_preserve_spaced_paths',
    'property_dotted_and_spaced_targets_resolve_case_insensitively',
    'property_embed_depth_cycles_budget_and_token_text_are_bounded',
    'property_heading_sections_slugs_and_toc_ids_are_consistent',
    'property_block_references_and_pdf_fragments_render',
    'property_obsidian_preprocess_never_rewrites_code_or_panics',
    'property_callouts_and_embeds_keep_following_markdown',
    'property_search_ranking_casefold_snippets_and_limits_hold',
    'property_snapshot_and_save_refresh_match_full_rebuild',
    'property_note_and_frontmatter_caches_invalidate_and_stay_bounded',
    'property_range_parser_and_disposition_headers_are_safe',
    'property_archive_filters_and_stored_zip_round_trip',
    'property_preferences_ports_backups_and_atomic_writes',
    'property_shortcuts_and_template_round_trip',
    'property_api_routes_reject_non_post_and_missing_tokens',
  ];
  for (const name of required) {
    check(actualTests.has(name), `required property test missing #[test]: ${name}`);
    check(section.includes(`\`${name}\``), `ARCHITECTURE.md invariant table omits ${name}`);
  }
}

function checkToolchainAndWorkflows() {
  const toolchain = read('rust-toolchain.toml');
  check(/channel\s*=\s*"1\.87\.0"/.test(toolchain), 'rust-toolchain.toml must stay pinned to 1.87.0');
  check(
    /components\s*=\s*\[[^\]]*"rustfmt"[^\]]*\]/.test(toolchain)
      && /components\s*=\s*\[[^\]]*"clippy"[^\]]*\]/.test(toolchain),
    'rust-toolchain.toml must include rustfmt and clippy',
  );
  const cargo = read('Cargo.toml');
  check(/rust-version\s*=\s*"1\.87"/.test(cargo), 'Cargo.toml rust-version must stay 1.87');
  for (const pin of [
    ['eframe', '=0.30.0'],
    ['tinyfiledialogs', '=3.9.1'],
    ['windows-sys', '=0.59.0'],
    ['qrcode', '=0.14.1'],
  ]) {
    const escaped = pin[1].replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const direct = new RegExp(`^${pin[0]}\\s*=\\s*"${escaped}"`, 'm');
    const table = new RegExp(`${pin[0]}\\s*=\\s*\\{[^}]*version\\s*=\\s*"${escaped}"`);
    check(
      direct.test(cargo) || table.test(cargo),
      `Cargo.toml: ${pin[0]} must stay pinned to ${pin[1]} for Rust 1.87 compatibility`,
    );
  }
  const cargoConfig = read('.cargo/config.toml');
  check(
    /incompatible-rust-versions\s*=\s*"fallback"/.test(cargoConfig),
    '.cargo/config.toml must keep incompatible-rust-versions = "fallback"',
  );
  check(existsSync(join(root, 'Cargo.lock')), 'Cargo.lock must stay tracked');

  const ci = read('.github/workflows/ci.yml');
  check(ci.includes('bash scripts/check.sh'), '.github/workflows/ci.yml must run scripts/check.sh');
  check(ci.includes('npm test'), '.github/workflows/ci.yml must run the browser suite');
  check(ci.includes('toolchain: 1.87.0'), '.github/workflows/ci.yml must pin Rust 1.87.0');
  check(/node-version:\s*20/.test(ci), '.github/workflows/ci.yml must pin Node 20');
  check(ci.includes('npm ci'), '.github/workflows/ci.yml must use npm ci');

  const android = read('.github/workflows/android.yml');
  for (const needle of [
    'toolchain: 1.87.0',
    "java-version: '17'",
    'platforms;android-35',
    'build-tools;35.0.0',
    'ndk;27.0.12077973',
    "gradle-version: '8.9'",
  ]) {
    check(android.includes(needle), `.github/workflows/android.yml must include ${needle}`);
  }

  const release = read('.github/workflows/release.yml');
  check(
    !/^concurrency\s*:/m.test(release),
    '.github/workflows/release.yml must not add a workflow-level concurrency group',
  );
  check(release.includes('macos-15-intel'), 'release workflow must keep macos-15-intel');
  check(release.includes('aarch64-apple-darwin'), 'release workflow must keep the macOS arm64 target');
  for (const retired of ['macos-12', 'macos-13', 'macos-14', 'ubuntu-20.04']) {
    check(!release.includes(retired), `release workflow uses retired runner image ${retired}`);
  }
  for (const needle of [
    'toolchain: 1.87.0',
    'node-version: 20',
    "java-version: '17'",
    'platforms;android-35',
    'build-tools;35.0.0',
    'ndk;27.0.12077973',
    "gradle-version: '8.9'",
  ]) {
    check(release.includes(needle), `.github/workflows/release.yml must include ${needle}`);
  }

  const packageJson = JSON.parse(read('package.json'));
  check(
    /^\d+\.\d+\.\d+$/.test(packageJson.devDependencies?.playwright || ''),
    'package.json must pin an exact Playwright version',
  );
  check(existsSync(join(root, 'package-lock.json')), 'package-lock.json must stay tracked');
  const browser = read('tests/browser.mjs');
  check(
    browser.includes('VAULTLITE_CONFIG_DIR') && browser.includes('VAULTLITE_COMMANDS_FILE'),
    'tests/browser.mjs must isolate config with VAULTLITE_CONFIG_DIR and VAULTLITE_COMMANDS_FILE',
  );
  const watchedMatch = browser.match(/const watchedSources = \[([\s\S]*?)\];/);
  check(Boolean(watchedMatch), 'tests/browser.mjs: watchedSources array not found');
  if (watchedMatch) {
    const watched = new Set([...watchedMatch[1].matchAll(/'([^']+)'/g)].map(match => match[1]));
    const expected = [
      ...readDir('src').filter(name => name.endsWith('.rs') && name !== 'property_tests.rs').map(name => `src/${name}`),
      'src/assets/page.html',
      'src/assets/app.js',
      'src/assets/app.css',
      'Cargo.toml',
      'Cargo.lock',
    ];
    for (const file of expected) {
      check(watched.has(file), `tests/browser.mjs watchedSources must include ${file}`);
    }
  }
}

function checkContextBudget() {
  for (const [file, maxBytes] of [
    ['AGENTS.md', 1500],
    ['ARCHITECTURE.md', 14000],
  ]) {
    const text = read(file);
    const bytes = Buffer.byteLength(text);
    check(bytes <= maxBytes, `${file} exceeds the agent context budget (${bytes} > ${maxBytes} bytes)`);
  }
}

function checkAssetFreshnessGuard() {
  const browser = read('tests/browser.mjs');
  check(
    browser.includes('embedded assets'),
    'tests/browser.mjs must guard against testing a stale binary',
  );
}

function checkDockerSupport() {
  for (const file of [
    'Dockerfile',
    '.dockerignore',
    'docker-compose.yml',
    'scripts/docker-smoke.sh',
    '.github/workflows/docker.yml',
  ]) {
    check(existsSync(join(root, file)), `Docker support file missing: ${file}`);
  }
  if (!existsSync(join(root, 'Dockerfile'))) return;
  const dockerfile = read('Dockerfile');
  for (const needle of [
    'cargo build --release --locked',
    'VAULTLITE_CONFIG_DIR=/config',
    'EXPOSE 8080',
    'USER vaultlite',
  ]) {
    check(dockerfile.includes(needle), `Dockerfile must include ${needle}`);
  }
  const compose = read('docker-compose.yml');
  for (const needle of ['127.0.0.1:8080:8080', './vault:/vault', './config:/config']) {
    check(compose.includes(needle), `docker-compose.yml must include ${needle}`);
  }
  const smoke = read('scripts/docker-smoke.sh');
  check(
    smoke.includes('docker build') && smoke.includes('/network-info'),
    'scripts/docker-smoke.sh must build the image and check the HTTP server',
  );
  check(
    (statSync(join(root, 'scripts/docker-smoke.sh')).mode & 0o111) !== 0,
    'scripts/docker-smoke.sh must be executable',
  );
  const workflow = read('.github/workflows/docker.yml');
  check(
    workflow.includes('scripts/docker-smoke.sh'),
    '.github/workflows/docker.yml must run scripts/docker-smoke.sh',
  );
  const readme = read('README.md');
  check(
    readme.includes('## Docker') && readme.includes('docker compose up --build'),
    'README.md must document building and running the Docker image',
  );
}

const bindings = extractDefaultBindings();
checkCommands(bindings);
checkEnvironmentVariables();
checkRoutes();
checkInvariantTable();
checkToolchainAndWorkflows();
checkContextBudget();
checkAssetFreshnessGuard();
checkDockerSupport();

if (errors.length) {
  for (const error of errors) console.error(`verify-docs: ${error}`);
  process.exit(1);
}

const tokens = file => Math.ceil(statSync(join(root, file)).size / 4);
console.log(
  `Docs/contracts verified: ${bindings.length} commands, AGENTS.md ${tokens('AGENTS.md')} est. tokens, ARCHITECTURE.md ${tokens('ARCHITECTURE.md')} est. tokens.`,
);
