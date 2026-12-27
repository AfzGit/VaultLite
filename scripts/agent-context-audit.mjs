#!/usr/bin/env node
// Executable audit of agent-facing prose: token cost, guard coverage, and
// mutation-tested proof that each retained rule is backed by a failing guard.
import { spawnSync } from 'node:child_process';
import {
  cpSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const read = file => readFileSync(join(root, file), 'utf8');
const tokens = bytes => Math.ceil(bytes / 4);
const errors = [];
const check = (condition, message) => {
  if (!condition) errors.push(message);
};

// v1.1.3 base (`c2b7994`) measurements, before this audit.
const BASELINE = {
  'AGENTS.md': 1637,
  'ARCHITECTURE.md': 19468,
  'CONTRIBUTING.md': 724,
  'SECURITY.md': 720,
  '.github/PULL_REQUEST_TEMPLATE.md': 339,
  '.github/RELEASE_CHECKLIST.md': 894,
};
const DOCS = [
  ['AGENTS.md', 1500],
  ['ARCHITECTURE.md', 14000],
  ['CONTRIBUTING.md', 800],
  ['SECURITY.md', 900],
  ['.github/PULL_REQUEST_TEMPLATE.md', 400],
  ['.github/RELEASE_CHECKLIST.md', 650],
];
const MAX_TOTAL_BYTES = 18000;

const current = {};
let totalBytes = 0;
for (const [file, maxBytes] of DOCS) {
  const text = read(file);
  const bytes = Buffer.byteLength(text);
  current[file] = bytes;
  totalBytes += bytes;
  check(bytes <= maxBytes, `${file}: ${bytes} bytes exceeds context budget ${maxBytes}`);
}
const baselineTotal = Object.values(BASELINE).reduce((sum, value) => sum + value, 0);
const baselineTokens = Object.values(BASELINE).reduce((sum, value) => sum + tokens(value), 0);
const currentTokens = Object.values(current).reduce((sum, value) => sum + tokens(value), 0);
check(totalBytes < baselineTotal, 'agent-facing docs did not shrink from the baseline');
check(totalBytes <= MAX_TOTAL_BYTES, `agent docs total ${totalBytes} bytes exceeds ${MAX_TOTAL_BYTES}`);
check(
  !existsSync(join(root, 'docs/agent-context-audit.md')),
  'stale docs/agent-context-audit.md must stay deleted (replaced by this script)',
);

// Mutation probes: each must make scripts/verify-docs.mjs fail in a temp copy.
const MUTATIONS = {
  'ci-check': {
    file: '.github/workflows/ci.yml',
    apply: text => text.replace('bash scripts/check.sh', 'true'),
  },
  'command-drift': {
    file: 'README.md',
    apply: text => text.replace('`open-search`', '`open-search-drift`'),
  },
  'env-drift': {
    file: 'src/main.rs',
    apply: text => `${text}\nconst _AUDIT_ENV: &str = "VAULTLITE_AUDIT_MUTATION";\n`,
  },
  'route-drift': {
    file: 'src/main.rs',
    apply: text =>
      text.replace(
        'fn respond(request: tiny_http::Request, state: &Arc<AppState>) {',
        'fn respond(request: tiny_http::Request, state: &Arc<AppState>) {\n    if url == "/audit-route-missing" {}\n',
      ),
  },
  'toolchain-drift': {
    file: 'rust-toolchain.toml',
    apply: text => text.replace('1.87.0', '1.88.0'),
  },
  'invariant-test-missing': {
    file: 'src/property_tests.rs',
    apply: text =>
      text.replace(
        'fn property_search_wildcards_modes_and_cache',
        'fn property_search_wildcards_modes_and_cache_missing',
      ),
  },
  'browser-source-missing': {
    file: 'tests/browser.mjs',
    apply: text => text.replace("  'src/bases.rs',\n", ''),
  },
  'workflow-toolchain': {
    file: '.github/workflows/ci.yml',
    apply: text => text.replace('toolchain: 1.87.0', 'toolchain: 1.88.0'),
  },
  'context-budget': {
    file: 'AGENTS.md',
    apply: text => `${text}\n${'x'.repeat(4000)}\n`,
  },
  'config-isolation': {
    file: 'tests/browser.mjs',
    apply: text => text.replaceAll('VAULTLITE_CONFIG_DIR', 'VAULTLITE_OTHER_DIR'),
  },
  'qrcode-pin': {
    file: 'Cargo.toml',
    apply: text => text.replace('=0.14.1', '=0.14.2'),
  },
  'android-ndk-pin': {
    file: '.github/workflows/android.yml',
    apply: text => text.replaceAll('ndk;27.0.12077973', 'ndk;26.0.0.0'),
  },
};

function copyRepo(temp) {
  const listed = spawnSync('git', ['ls-files', '--cached', '--others', '--exclude-standard', '-z'], {
    cwd: root,
    encoding: 'utf8',
  });
  if (listed.status !== 0) throw new Error('git ls-files failed: ' + listed.stderr);
  for (const relative of listed.stdout.split('\0').filter(Boolean)) {
    const source = join(root, relative);
    if (!existsSync(source)) continue;
    const destination = join(temp, relative);
    cpSync(source, destination, { recursive: true, force: true });
  }
}

const temp = mkdtempSync(join(tmpdir(), 'vaultlite-context-audit-'));
const killed = new Set();
try {
  copyRepo(temp);
  const verifyScript = join(temp, 'scripts/verify-docs.mjs');
  const runVerify = () =>
    spawnSync(process.execPath, [verifyScript], { cwd: temp, encoding: 'utf8' });
  const baseline = runVerify();
  check(baseline.status === 0, `baseline verify-docs failed in temp copy: ${baseline.stderr}`);
  if (baseline.status === 0) {
    for (const [name, mutation] of Object.entries(MUTATIONS)) {
      const target = join(temp, mutation.file);
      const original = readFileSync(target, 'utf8');
      const mutated = mutation.apply(original);
      check(mutated !== original, `mutation ${name} did not change ${mutation.file}`);
      if (mutated === original) continue;
      try {
        writeFileSync(target, mutated);
        const result = runVerify();
        if (result.status !== 0) {
          killed.add(name);
        } else {
          errors.push(`mutation survived verify-docs: ${name} (${mutation.file})`);
        }
      } finally {
        writeFileSync(target, original);
      }
    }
  }
} finally {
  rmSync(temp, { recursive: true, force: true });
}

const sourceTests = new Set(
  [
    ...(read('src/main.rs') +
      read('src/config.rs') +
      read('src/property_tests.rs') +
      read('src/bases.rs')).matchAll(
      /#\[test\]\s*(?:#\[[^\]]*\]\s*)*fn\s+([a-z][a-z0-9_]*)\s*\(/g,
    ),
  ].map(match => match[1]),
);

const RULE_PROOFS = [
  {
    id: 'checks-and-run',
    matches: text => text.includes('scripts/check.sh') && text.includes('npm test'),
    mutations: ['ci-check', 'browser-source-missing', 'workflow-toolchain'],
    structural: () => {
      const packageJson = JSON.parse(read('package.json'));
      check(packageJson.scripts?.test === 'node tests/browser.mjs', 'npm test script drifted');
      check(read('src/main.rs').includes('"--vault"') && read('src/main.rs').includes('"--port"'), 'CLI flags changed');
      check(read('README.md').includes('### Android build'), 'README Android steps pointer missing');
    },
    evidence: 'CI + browser freshness mutations; package/CLI/README structure checks',
  },
  {
    id: 'config-isolation',
    matches: text => text.includes('VAULTLITE_CONFIG_DIR') && text.includes('VAULTLITE_COMMANDS_FILE'),
    mutations: ['config-isolation'],
    structural: () => {
      const browser = read('tests/browser.mjs');
      check(browser.includes('VAULTLITE_CONFIG_DIR') && browser.includes('VAULTLITE_COMMANDS_FILE'), 'browser env isolation missing');
    },
    evidence: 'browser test env mutation killed by verify-docs',
  },
  {
    id: 'untrusted-content-policy',
    matches: text => text.includes('raw Markdown HTML') && text.includes('DOM text APIs'),
    mutations: ['invariant-test-missing'],
    tests: [
      'property_raw_html_pass_through_and_generated_fields_escape',
      'property_html_and_json_escaping_round_trip_without_raw_markup',
    ],
    structural: () => {
      const app = read('src/assets/app.js');
      check(app.includes('textContent') && app.includes('innerHTML'), 'client rendering policy changed');
    },
    evidence: 'raw-HTML/escaping property tests referenced by invariant table mutation',
  },
];

const bullets = read('AGENTS.md')
  .split('\n')
  .filter(line => line.startsWith('- '));
check(bullets.length > 0, 'AGENTS.md has no retained rules');
const ruleRows = [];
for (const bullet of bullets) {
  const rule = RULE_PROOFS.find(candidate => candidate.matches(bullet));
  if (!rule) {
    errors.push(`AGENTS.md bullet lacks executable proof mapping: ${bullet}`);
    continue;
  }
  for (const name of rule.mutations || []) {
    check(killed.has(name), `rule ${rule.id} mutation did not fail: ${name}`);
  }
  for (const name of rule.tests || []) {
    check(sourceTests.has(name), `rule ${rule.id} references missing test: ${name}`);
  }
  if (rule.structural) {
    try {
      rule.structural();
    } catch (error) {
      errors.push(`rule ${rule.id} structural guard threw: ${error.message}`);
    }
  }
  ruleRows.push({
    rule: rule.id,
    tokens: tokens(Buffer.byteLength(bullet)),
    mutations: (rule.mutations || []).join(', ') || '-',
    evidence: rule.evidence,
  });
}

if (errors.length) {
  for (const error of errors) console.error(`agent-context-audit: ${error}`);
  process.exit(1);
}

console.log('\nAgent-facing context cost (before -> after):');
for (const [file] of DOCS) {
  const before = BASELINE[file];
  const after = current[file];
  console.log(
    `  ${file}: ${before} B / ${tokens(before)} tok -> ${after} B / ${tokens(after)} tok`,
  );
}
console.log(
  `  TOTAL: ${baselineTotal} B / ${baselineTokens} tok -> ${totalBytes} B / ${currentTokens} tok ` +
    `(-${baselineTotal - totalBytes} B / -${baselineTokens - currentTokens} tok)`,
);
console.log('\nRetained AGENTS rules (token cost vs. mutation-tested evidence):');
for (const row of ruleRows) {
  console.log(`  ${row.rule}: ${row.tokens} tok | mutations: ${row.mutations} | ${row.evidence}`);
}
console.log(
  `\nContext audit passed: ${killed.size}/${Object.keys(MUTATIONS).length} guard mutations killed; ` +
    `${ruleRows.length}/${bullets.length} retained rules backed by executable evidence.`,
);
