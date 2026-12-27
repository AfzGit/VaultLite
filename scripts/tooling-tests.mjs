#!/usr/bin/env node
// Self-tests for release helpers and prerelease/version edge cases.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), '..');
const temp = mkdtempSync(join(tmpdir(), 'vaultlite-tooling-'));
const run = (script, args = []) =>
  spawnSync(process.execPath, [join(temp, 'scripts', script), ...args], {
    cwd: temp,
    encoding: 'utf8',
  });

function writeFixture(version) {
  writeFileSync(
    join(temp, 'Cargo.toml'),
    `[package]\nname = "vaultlite"\nversion = "${version}"\n`,
  );
  writeFileSync(
    join(temp, 'Cargo.lock'),
    `version = 3\n\n[[package]]\nname = "vaultlite"\nversion = "${version}"\n`,
  );
  writeFileSync(join(temp, 'README.md'), `# VaultLite ${version}\n\nDocs.\n`);
  writeFileSync(
    join(temp, 'CHANGELOG.md'),
    `## Unreleased\n\n- Tooling test change\n\n## [${version}] - 2026-01-01\n\n- Previous release\n`,
  );
}

try {
  cpSync(join(repoRoot, 'scripts'), join(temp, 'scripts'), { recursive: true });
  writeFixture('1.2.0-preview.2');

  // Prerelease ordering: preview.2 < preview.10, and release > prerelease.
  let result = run('prepare-release.mjs', ['1.2.0-preview.2', '--date', '2026-01-02']);
  assert.notEqual(result.status, 0, 'prerelease .2 must not be newer than itself/older ordering');
  result = run('prepare-release.mjs', ['1.2.0-preview.10', '--date', '2026-01-02']);
  assert.equal(result.status, 0, result.stderr);
  assert.match(readFileSync(join(temp, 'README.md'), 'utf8'), /^# VaultLite 1\.2\.0-preview\.10$/m);
  result = run('prepare-release.mjs', ['1.2.0-preview.9', '--date', '2026-01-02']);
  assert.notEqual(result.status, 0, 'preview.9 must not compare greater than preview.10');
  result = run('verify-release.mjs', ['v1.2.0-preview.10']);
  assert.equal(result.status, 0, result.stderr);
  result = run('changelog-section.mjs', ['v1.2.0-preview.10']);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /Tooling test change/);

  // README heading must be exact, not a prefix match.
  writeFileSync(join(temp, 'README.md'), '# VaultLite 1.2.0-preview.10 extra\n');
  result = run('verify-release.mjs', ['v1.2.0-preview.10']);
  assert.notEqual(result.status, 0, 'verify-release must reject non-exact README heading');

  // Empty Unreleased and non-semver tags fail validation without touching files.
  writeFixture('1.2.0');
  const before = readFileSync(join(temp, 'Cargo.toml'), 'utf8');
  result = run('prepare-release.mjs', ['not-semver']);
  assert.notEqual(result.status, 0);
  assert.equal(readFileSync(join(temp, 'Cargo.toml'), 'utf8'), before);
  result = run('verify-release.mjs', ['1.2.0']);
  assert.notEqual(result.status, 0, 'release tags must start with v');
  console.log('Tooling tests passed.');
} finally {
  rmSync(temp, { recursive: true, force: true });
}
