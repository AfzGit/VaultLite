#!/usr/bin/env node
// Fast interaction harness for VaultLite's real browser assets.
// Starts an in-process Node HTTP mock backend (tests/sim/server.mjs) on
// 127.0.0.1:0 and drives Chromium with Playwright. No Rust binary or cargo.

import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { performance } from 'node:perf_hooks';
import { startSimServer } from './sim/server.mjs';
import { buildZip } from './sim/zip.mjs';

const USAGE = `Usage: node tests/sim.mjs [options]

Runs the VaultLite frontend interaction suite against the in-process Node
mock backend and the real src/assets/{page.html,app.js,app.css} files.

Options:
  --headed              Launch Chromium with a visible window (runs serially)
  --filter <substring>  Only run scenarios whose name contains <substring>
  --slow-mo <ms>        Slow Playwright actions by <ms> ms (runs serially)
  --serial              Run scenarios one at a time instead of concurrently
  --jobs <n>            Limit concurrent scenarios (default: 4)
  --keep-open           Leave the browser and mock server open after the run
  --verbose, -v         Print server requests and full failure stacks
  --help, -h            Show this help

No VaultLite executable, cargo, or Playwright page.route interception is used.`;

function parseArgs(argv) {
  const options = {
    headed: false,
    filter: '',
    slowMo: 0,
    serial: false,
    jobs: 4,
    keepOpen: false,
    verbose: false,
    help: false,
  };
  for (let index = 0; index < argv.length; index++) {
    const arg = argv[index];
    if (arg === '--help' || arg === '-h') options.help = true;
    else if (arg === '--headed') options.headed = true;
    else if (arg === '--serial') options.serial = true;
    else if (arg === '--keep-open') options.keepOpen = true;
    else if (arg === '--verbose' || arg === '-v') options.verbose = true;
    else if (arg === '--filter') {
      options.filter = argv[++index] ?? '';
      if (!options.filter) throw new Error('--filter requires a substring');
    } else if (arg.startsWith('--filter=')) {
      options.filter = arg.slice('--filter='.length);
      if (!options.filter) throw new Error('--filter requires a substring');
    } else if (arg === '--slow-mo') {
      const value = Number(argv[++index]);
      if (!Number.isFinite(value) || value < 0) throw new Error('--slow-mo requires a non-negative number of milliseconds');
      options.slowMo = value;
    } else if (arg.startsWith('--slow-mo=')) {
      const value = Number(arg.slice('--slow-mo='.length));
      if (!Number.isFinite(value) || value < 0) throw new Error('--slow-mo requires a non-negative number of milliseconds');
      options.slowMo = value;
    } else if (arg === '--jobs') {
      const value = Number(argv[++index]);
      if (!Number.isInteger(value) || value < 1) throw new Error('--jobs requires a positive integer');
      options.jobs = value;
    } else if (arg.startsWith('--jobs=')) {
      const value = Number(arg.slice('--jobs='.length));
      if (!Number.isInteger(value) || value < 1) throw new Error('--jobs requires a positive integer');
      options.jobs = value;
    } else {
      throw new Error(`Unknown option: ${arg}`);
    }
  }
  return options;
}

async function launchBrowser(options) {
  const require = createRequire(import.meta.url);
  let playwright;
  try {
    playwright = require('playwright');
  } catch (_) {
    try {
      playwright = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
    } catch (error) {
      throw new Error(`Playwright is required for browser scenarios (run npm ci / npx playwright install chromium): ${error.message}`);
    }
  }
  const { chromium } = playwright;
  const cacheRoot = process.env.PLAYWRIGHT_BROWSERS_PATH || join(homedir(), '.cache', 'ms-playwright');
  const bundled = join(cacheRoot, 'chromium-1255', 'chrome-linux64', 'chrome');
  const headlessShell = join(cacheRoot, 'chromium_headless_shell-1255', 'chrome-headless-shell-linux64', 'chrome-headless-shell');
  const candidates = [];
  if (process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH) {
    candidates.push({ label: 'PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH', executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH });
  }
  if (!options.headed && existsSync(headlessShell)) {
    candidates.push({ label: 'chromium headless shell 1255', executablePath: headlessShell });
  }
  if (existsSync(bundled)) candidates.push({ label: 'chromium-1255', executablePath: bundled });
  candidates.push({ label: 'default Playwright browser', executablePath: undefined });
  let fallbackExecutable = '';
  try {
    fallbackExecutable = chromium.executablePath();
  } catch (_) { /* unavailable */ }
  if (fallbackExecutable && existsSync(fallbackExecutable) && !candidates.some(candidate => candidate.executablePath === fallbackExecutable)) {
    candidates.push({ label: 'Playwright executablePath()', executablePath: fallbackExecutable });
  }
  let lastError = null;
  for (const candidate of candidates) {
    try {
      const launchOptions = {
        headless: !options.headed,
        args: ['--no-sandbox'],
      };
      if (candidate.executablePath) launchOptions.executablePath = candidate.executablePath;
      if (options.slowMo > 0) launchOptions.slowMo = options.slowMo;
      return await chromium.launch(launchOptions);
    } catch (error) {
      lastError = error;
    }
  }
  throw new Error(`Unable to launch Chromium: ${lastError && lastError.message ? lastError.message : lastError}`);
}

// Add a scenario by calling scenario(name, async ({ server, baseUrl, options }) => ...).
// Use `await newPage({ viewport, initScript, contextOptions })` to get an
// isolated { context, page, errors } pair; uncaught page errors fail the
// scenario automatically. Shared server.vault/state let scenarios inspect or
// reset fixtures; `server.requests` records every mock HTTP request.
const scenarios = [];
function scenario(name, run) {
  scenarios.push({ name, run });
}

const readDownload = async download => readFile(await download.path());
const decodePathname = url => decodeURIComponent(new URL(url).pathname);

async function waitForSearchText(page, includes, excludes = []) {
  await page.waitForFunction(({ mustInclude, mustExclude }) => {
    const panel = document.getElementById('content-search-results');
    if (!panel || panel.hidden) return false;
    const text = panel.innerText;
    return mustInclude.every(value => text.includes(value)) &&
      mustExclude.every(value => !text.includes(value));
  }, { mustInclude: includes, mustExclude: excludes }, { timeout: 3500 });
}

/* Scenarios --------------------------------------------------------------- */

scenario('unit: mock search, tags, archive filter and HTTP endpoints', async ({ server, baseUrl }) => {
  const vault = server.vault;

  const byPath = (query, path) => vault.search(query).results.some(result => result.path === path);
  assert(byPath('xylophone', 'Home.md'));
  assert(byPath('tag:#project', 'Tags.md'));
  assert(byPath('tag:#project', 'Project.md'));
  assert(byPath('file:Tags content:"operator phrase"', 'Tags.md'));
  assert(!byPath('file:Tags content:"operator phrase"', 'Project.md'));
  assert(byPath('task-todo:alpha', 'Tags.md'));
  assert(!byPath('task-done:alpha', 'Tags.md'));
  assert(byPath('task-done:beta', 'Tags.md'));
  assert(byPath('line:(linealpha linebeta)', 'SearchScope.md'));
  assert(!byPath('line:(linealpha blockalpha)', 'SearchScope.md'));
  assert(byPath('block:(blockalpha blockbeta)', 'SearchScope.md'));
  assert(byPath('section:(sectionone sectiontwo)', 'SearchScope.md'));
  assert(byPath('/2026-\\d{2}-\\d{2}/', 'RegexNote.md'));
  assert.deepEqual(vault.search('file:Tags content:"operator phrase"').terms, ['Tags', 'operator phrase']);

  const parsed = vault.search('tag:#project');
  assert.equal(parsed.query, 'tag:#project');
  assert(Array.isArray(parsed.terms) && parsed.terms.includes('project'));

  const tags = vault.tagsData().tags;
  assert(tags.find(item => item.tag === 'project').count >= 2);
  assert(tags.find(item => item.tag === 'inline-tag'));

  const notesArchive = vault.archiveEntries({ mode: 'notes' });
  assert(notesArchive.some(entry => entry.name === 'Home.md'));
  assert(!notesArchive.some(entry => entry.name === 'doc.pdf'));
  assert(!notesArchive.some(entry => entry.name === '.obsidian/app.json'));
  const custom = vault.archiveEntries({ mode: 'custom', include: 'md pdf', exclude: 'pdf' });
  assert(custom.some(entry => entry.name === 'Home.md'));
  assert(!custom.some(entry => entry.name === 'doc.pdf'));
  const zip = buildZip(custom);
  assert.equal(zip.readUInt32LE(0), 0x04034b50);

  const searchResponse = await (await fetch(baseUrl + 'search?q=' + encodeURIComponent('tag:#project'))).json();
  assert.equal(searchResponse.query, 'tag:#project');
  assert(searchResponse.results.length >= 2);
  const revision = await (await fetch(baseUrl + 'revision')).json();
  assert.equal(revision.ready, true);
  assert.equal(typeof revision.revision, 'number');
  const info = await (await fetch(baseUrl + 'network-info')).json();
  assert(info.localUrl.startsWith('http://127.0.0.1:'));
  assert.equal(info.readOnly, false);
  const qr = await fetch(baseUrl + 'qr.svg');
  assert.equal(qr.status, 200);
  assert(qr.headers.get('content-type').startsWith('image/svg+xml'));
  assert((await qr.text()).startsWith('<svg'));
  const start = await (await fetch(baseUrl + 'api/archive', {
    method: 'POST',
    headers: { 'X-VaultLite-Token': 'sim-token', 'Content-Type': 'application/json' },
    body: JSON.stringify({ mode: 'notes' }),
  })).json();
  assert(start.job);
  const cancel = await fetch(baseUrl + 'api/archive/cancel', {
    method: 'POST',
    headers: { 'X-VaultLite-Token': 'sim-token', 'Content-Type': 'application/json' },
    body: JSON.stringify({ job: start.job }),
  });
  assert.equal(cancel.status, 200);
  const tokenRejected = await fetch(baseUrl + 'api/files/create', {
    method: 'POST',
    headers: { 'X-VaultLite-Token': 'wrong-token', 'Content-Type': 'application/json' },
    body: JSON.stringify({ kind: 'note', folder: '', name: 'Nope' }),
  });
  assert.equal(tokenRejected.status, 403);

  // Exercise mutating API routes on a throwaway server so parallel scenarios
  // sharing the main mock vault never observe scratch files or revision bumps.
  const isolated = await startSimServer();
  try {
    const jsonHeaders = { 'X-VaultLite-Token': 'sim-token', 'Content-Type': 'application/json' };
    const postJson = async (path, payload, extraHeaders = {}) => {
      const response = await fetch(isolated.url + path, {
        method: 'POST',
        headers: { ...jsonHeaders, ...extraHeaders },
        body: JSON.stringify(payload),
      });
      let data = null;
      try { data = await response.json(); } catch (_) { /* plain error */ }
      return { response, data };
    };

    const created = await postJson('api/files/create', { kind: 'note', folder: '', name: 'ApiScratch' });
    assert.equal(created.response.status, 200);
    assert.equal(created.data.path, 'ApiScratch.md');
    assert.equal(isolated.vault.getText('ApiScratch.md'), '# ApiScratch\n\n');
    const folderCreated = await postJson('api/files/create', { kind: 'folder', folder: '', name: 'ScratchFolder' });
    assert.equal(folderCreated.response.status, 200);
    assert.equal(isolated.vault.isDir('ScratchFolder'), true);
    const renamed = await postJson('api/files/rename', { path: 'ApiScratch.md', name: 'ApiRenamed' });
    assert.equal(renamed.data.path, 'ApiRenamed.md');
    const moved = await postJson('api/files/move', { path: 'ApiRenamed.md', folder: 'Folder' });
    assert.equal(moved.data.path, 'Folder/ApiRenamed.md');
    assert.equal(isolated.vault.has('Folder/ApiRenamed.md'), true);
    assert.equal(isolated.vault.has('ApiRenamed.md'), false);

    const save = await fetch(isolated.url + 'api/note/Folder%2FApiRenamed%2Emd', {
      method: 'POST',
      headers: { 'X-VaultLite-Token': 'sim-token', 'Content-Type': 'text/plain; charset=utf-8' },
      body: '# Saved\n\nBody.\n',
    });
    assert.equal(save.status, 200);
    assert.equal(isolated.vault.getText('Folder/ApiRenamed.md'), '# Saved\n\nBody.\n');
    const etag = isolated.vault.etag('Folder/ApiRenamed.md');
    const conflict = await fetch(isolated.url + 'api/note/Folder%2FApiRenamed%2Emd', {
      method: 'POST',
      headers: { 'X-VaultLite-Token': 'sim-token', 'X-VaultLite-If-Match': 'stale-tag', 'Content-Type': 'text/plain' },
      body: '# Stale\n',
    });
    assert.equal(conflict.status, 409);
    const forced = await fetch(isolated.url + 'api/note/Folder%2FApiRenamed%2Emd', {
      method: 'POST',
      headers: { 'X-VaultLite-Token': 'sim-token', 'X-VaultLite-If-Match': 'stale-tag', 'X-VaultLite-Force': '1', 'Content-Type': 'text/plain' },
      body: '# Forced\n',
    });
    assert.equal(forced.status, 200);
    assert.notEqual(isolated.vault.etag('Folder/ApiRenamed.md'), etag);

    const deleted = await postJson('api/files/delete', { path: 'Folder/ApiRenamed.md' });
    assert.equal(deleted.response.status, 200);
    assert.equal(isolated.vault.has('Folder/ApiRenamed.md'), false);
    assert(isolated.vault.trash.some(item => item.path === 'Folder/ApiRenamed.md'));

    const archive = await postJson('api/archive', { mode: 'notes' });
    assert(archive.data.job);
    const status = await postJson('api/archive/status', { job: archive.data.job });
    assert.equal(status.data.stage, 'ready');
    const zipResponse = await fetch(isolated.url + 'archive-download/' + archive.data.job);
    assert.equal(zipResponse.status, 200);
    assert.equal(zipResponse.headers.get('content-type'), 'application/zip');
    assert.equal(Buffer.from(await zipResponse.arrayBuffer()).readUInt32LE(0), 0x04034b50);

    const commands = await postJson('api/commands', { bindings: { 'open-search': 'Ctrl+Alt+F' } });
    assert.equal(commands.response.status, 200);
    assert.equal(commands.data.bindings['open-search'], 'Ctrl+Alt+F');
    assert.equal(Object.keys(commands.data.bindings).length, Object.keys(server.config.bindings).length);
    const badCommand = await postJson('api/commands', { bindings: { 'no-such-command': 'Ctrl+Q' } });
    assert.equal(badCommand.response.status, 400);
  } finally {
    await isolated.stop();
  }
});

scenario('boot: real shell renders, title/tree/search work without page errors', async ({ server, baseUrl, newPage }) => {
  const { page } = await newPage();
  await page.goto(baseUrl + 'note/Home%2Emd');
  await page.waitForSelector('.note-title');
  assert.equal(await page.locator('.note-title').innerText(), 'Home');
  assert.equal(await page.title(), 'Home · VaultLite');
  assert.equal(await page.locator('#vault-tree a.file[data-relative-path="Home.md"]').count(), 1);
  assert.equal(await page.locator('#vault-tree details.folder[data-relative-path="Folder"]').evaluate(node => node.open), false);
  assert.equal(await page.locator('#android-launcher-toggle').isVisible(), false);

  // Tree navigation expands the folder and loads the real note fragment.
  await page.locator('#vault-tree details.folder[data-relative-path="Folder"] > summary').click();
  await page.waitForFunction(() => document.querySelector('#vault-tree details.folder[data-relative-path="Folder"]').open);
  await page.locator('#vault-tree a.file[data-relative-path="Folder/Deep.md"]').click();
  await page.waitForFunction(() => document.querySelector('.note-title')?.textContent === 'Deep');
  assert(decodePathname(page.url()).endsWith('/note/Folder/Deep.md'));

  // Full-text search returns highlighted results and navigates.
  await page.fill('#vault-search', 'xylophone');
  await page.waitForSelector('#content-search-results .search-result');
  const firstResult = page.locator('#content-search-results .search-result').first();
  assert((await firstResult.innerText()).includes('Home'));
  assert((await firstResult.locator('mark').count()) > 0);
  await firstResult.click();
  await page.waitForFunction(() => document.querySelector('.note-title')?.textContent === 'Home');
  await page.fill('#vault-search', '');
  await page.waitForFunction(() => document.getElementById('content-search-results').hidden);

  // Tags panel hydrates from /tags-data; revision polling answered immediately.
  await page.click('#tag-panel > summary');
  await page.waitForSelector('#tag-list .tag-item[data-tag="project"]');
  assert(server.requests.some(request => request.path === '/tags-data' && request.status === 200));
  assert(server.requests.some(request => request.path === '/revision' && request.status === 200));
  assert.equal(server.requests.filter(request => request.status >= 500).length, 0);

  // Mock server route smoke coverage, all via real browser fetch requests.
  const routes = [
    '/fragment/nav', '/fragment/note/Tags%2Emd', '/fragment/file/unsupported%2Ebin',
    '/fragment/image/photo%2Epng', '/fragment/base/Work%2Ebase',
    '/fragment/canvas/Links%2Ecanvas', '/fragment/graph', '/graph-data',
    '/local-graph/Target%2Emd?depth=2', '/canvas-data/Links%2Ecanvas',
    '/tags-data', '/revision', '/network-info', '/qr.svg',
    '/backlinks/Home%2Emd', '/raw/Home%2Emd',
  ];
  const smoke = await page.evaluate(async urls => {
    const result = {};
    await Promise.all(urls.map(async url => {
      const response = await fetch(url);
      result[url] = {
        status: response.status,
        type: response.headers.get('content-type') || '',
        body: await response.text(),
      };
    }));
    return result;
  }, routes);
  for (const url of routes) assert.equal(smoke[url].status, 200, url);
  assert(smoke['/revision'].body.includes('"ready":true'));
  assert(smoke['/qr.svg'].type.startsWith('image/svg+xml'));
  assert(smoke['/qr.svg'].body.startsWith('<svg'));
  assert(smoke['/graph-data'].body.includes('"nodes"'));
  assert(smoke['/backlinks/Home%2Emd'].body.includes('Target'));
  assert(server.requests.some(request => request.path.startsWith('/search?')));
});

scenario('search: operators, regex, tags panel and togglable search button', async ({ baseUrl, newPage }) => {
  const { page } = await newPage();
  await page.goto(baseUrl + 'note/Home%2Emd');
  await page.waitForSelector('.note-title');

  await page.fill('#vault-search', 'tag:#project');
  await waitForSearchText(page, ['Tags', 'Project']);
  await page.fill('#vault-search', 'file:Tags content:"operator phrase"');
  await waitForSearchText(page, ['Tags'], ['Project']);
  await page.fill('#vault-search', 'line:(linealpha linebeta)');
  await waitForSearchText(page, ['SearchScope']);
  await page.fill('#vault-search', 'line:(linealpha blockalpha)');
  await page.waitForSelector('#content-search-results .search-results-empty', { timeout: 3500 });
  assert.equal(await page.locator('#content-search-results .search-result').count(), 0);
  await page.fill('#vault-search', '/2026-\\d{2}-\\d{2}/');
  await waitForSearchText(page, ['RegexNote']);

  // Tag panel button fills the search box and runs the tag query.
  await page.fill('#vault-search', '');
  await page.click('#tag-panel > summary');
  await page.waitForSelector('#tag-list .tag-item[data-tag="project"]');
  await page.locator('#tag-list .tag-item[data-tag="project"]').click();
  await page.waitForFunction(() => document.getElementById('vault-search').value === 'tag:#project');
  await waitForSearchText(page, ['Tags', 'Project']);

  // Search row toggles via the toolbar button.
  await page.click('#vault-search-toggle');
  assert.equal(await page.locator('#vault-search-row').isVisible(), false);
  await page.click('#vault-search-toggle');
  await page.waitForSelector('#vault-search-row:not([hidden])');
});

scenario('quick switcher: Ctrl+O file navigation and popup text-search mode', async ({ baseUrl, newPage }) => {
  const { page } = await newPage();
  await page.goto(baseUrl + 'note/Home%2Emd');
  await page.waitForSelector('.note-title');

  await page.keyboard.press('Control+o');
  await page.waitForSelector('#quick-switcher:not([hidden])');
  await page.fill('#quick-switcher-input', 'Deep');
  await page.waitForSelector('#quick-switcher .quick-switcher-option');
  assert((await page.locator('#quick-switcher .quick-switcher-option').first().innerText()).includes('Deep'));
  await page.keyboard.press('Enter');
  await page.waitForSelector('#quick-switcher', { state: 'hidden' });
  await page.waitForFunction(() => document.querySelector('.note-title')?.textContent === 'Deep');
  assert(decodePathname(page.url()).endsWith('/note/Folder/Deep.md'));

  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'quick-switcher view');
  await page.waitForSelector('.command-option');
  await page.locator('.command-option', { hasText: 'Search vault text in quick-switcher view' }).click();
  await page.waitForSelector('#quick-switcher:not([hidden])');
  assert.equal(await page.locator('.quick-switcher-tab[data-switcher-mode="search"]').getAttribute('aria-selected'), 'true');
  await page.fill('#quick-switcher-input', 'xylophone');
  await page.waitForSelector('#quick-switcher .search-result-title');
  assert((await page.locator('#quick-switcher .quick-switcher-option').first().innerText()).includes('Home'));
  await page.locator('#quick-switcher .quick-switcher-option').first().click();
  await page.waitForSelector('#quick-switcher', { state: 'hidden' });
  await page.waitForFunction(() => document.querySelector('.note-title')?.textContent === 'Home');
});

scenario('settings modal: theme, hidden files visibility, shortcuts dialog', async ({ baseUrl, newPage }) => {
  const { page } = await newPage();
  await page.goto(baseUrl + 'note/Home%2Emd');
  await page.waitForSelector('.note-title');
  assert.equal(await page.locator('#theme-toggle').count(), 0);

  await page.click('#settings-toggle');
  await page.waitForSelector('#settings-dialog:not([hidden])');
  await page.check('input[name="settings-theme"][value="light"]');
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), 'light');
  await page.check('input[name="settings-theme"][value="dark"]');
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), 'dark');

  const hiddenFolder = page.locator('#vault-tree details.folder[data-relative-path=".obsidian"]');
  const hiddenFile = page.locator('#vault-tree a.file[data-relative-path=".Hidden.md"]');
  assert.equal(await hiddenFolder.isVisible(), false);
  assert.equal(await hiddenFile.isVisible(), false);
  assert.equal(await hiddenFile.evaluate(node => node.classList.contains('hidden-entry')), true);
  await page.check('#settings-show-hidden');
  await page.waitForSelector('body.show-hidden');
  assert.equal(await hiddenFolder.isVisible(), true);
  assert.equal(await hiddenFile.isVisible(), true);
  await page.uncheck('#settings-show-hidden');
  await page.waitForFunction(() => !document.body.classList.contains('show-hidden'));
  assert.equal(await hiddenFolder.isVisible(), false);
  assert.equal(await hiddenFile.isVisible(), false);

  await page.click('#settings-shortcuts');
  await page.waitForSelector('#shortcuts-dialog:not([hidden])');
  assert((await page.locator('#shortcuts-title').innerText()).includes('Keyboard shortcuts'));
  assert((await page.locator('#shortcuts-list .shortcut-row').count()) > 10);
  await page.click('#shortcuts-close');
  await page.waitForSelector('#shortcuts-dialog', { state: 'hidden' });
  assert(await page.locator('#settings-dialog').isVisible());
  await page.click('#settings-done');
  await page.waitForSelector('#settings-dialog', { state: 'hidden' });
});

scenario('archive dialog: title, Custom 4 inputs, progress/ZIP download, cancel closes', async ({ server, baseUrl, newPage }) => {
  const { page } = await newPage();
  await page.goto(baseUrl + 'note/Home%2Emd');
  await page.waitForSelector('.note-title');

  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'archive');
  await page.waitForSelector('.command-option');
  assert((await page.locator('.command-option').first().innerText()).includes('Archive/Compress'));
  await page.locator('.command-option').first().click();
  await page.waitForSelector('#archive-dialog:not([hidden])');
  assert.equal(await page.locator('#archive-title').innerText(), 'Archive/Compress');
  assert.equal(await page.locator('input[name="archive-mode"]').count(), 4);
  assert.equal(await page.locator('#archive-custom-options').isVisible(), false);

  await page.check('input[name="archive-mode"][value="custom"]');
  await page.waitForSelector('#archive-custom-options:not([hidden])');
  const customInputs = page.locator('#archive-custom-options input[type="text"]');
  assert.equal(await customInputs.count(), 4);
  for (let index = 0; index < 4; index++) assert(await customInputs.nth(index).isVisible());

  await page.fill('#archive-include', 'md pdf');
  await page.fill('#archive-exclude', 'pdf');
  const downloadPromise = page.waitForEvent('download', { timeout: 6000 });
  await page.click('#archive-start');
  await page.waitForSelector('#archive-progress:not([hidden])');
  const download = await downloadPromise;
  await page.waitForFunction(() => document.getElementById('archive-stage')?.textContent === 'Archive downloaded');
  assert(download.suggestedFilename().endsWith('.zip'));
  const bytes = await readDownload(download);
  assert(bytes.includes(Buffer.from('Home.md')));
  assert(bytes.includes(Buffer.from('Target.md')));
  assert(!bytes.includes(Buffer.from('doc.pdf')));
  assert(!bytes.includes(Buffer.from('.obsidian/app.json')));
  assert(server.requests.some(request => request.path === '/api/archive' && request.status === 200));
  assert(server.requests.some(request => request.path === '/api/archive/status' && request.status === 200));
  assert(server.requests.some(request => request.path === '/api/archive/download' && request.status === 200));

  await page.click('#archive-cancel');
  await page.waitForFunction(() => document.getElementById('archive-dialog').hidden);
});

scenario('context menu: file Download/Archive and folder Archive download', async ({ baseUrl, newPage }) => {
  const { page } = await newPage();
  await page.goto(baseUrl + 'note/Other%2Emd');
  await page.waitForSelector('.note-title');

  const otherLink = page.locator('#vault-tree a.file', { hasText: 'Other' }).first();
  await otherLink.click({ button: 'right' });
  await page.waitForSelector('#tree-menu:not([hidden])');
  const fileMenu = await page.locator('#tree-menu').innerText();
  assert(fileMenu.includes('Download'));
  assert(fileMenu.includes('Archive and download'));
  const fileDownloadPromise = page.waitForEvent('download');
  await page.locator('#tree-menu button', { hasText: /^Download$/ }).click();
  const fileDownload = await fileDownloadPromise;
  assert.equal(fileDownload.suggestedFilename(), 'Other.md');
  assert((await readDownload(fileDownload)).toString('utf8').includes('# Other'));

  const folderSummary = page.locator('#vault-tree details.folder[data-relative-path="Folder"] > summary').first();
  await folderSummary.click({ button: 'right' });
  await page.waitForSelector('#tree-menu:not([hidden])');
  assert.equal(await page.locator('#tree-menu button', { hasText: /^Download$/ }).count(), 0);
  assert((await page.locator('#tree-menu').innerText()).includes('Archive and download'));
  const folderDownloadPromise = page.waitForEvent('download', { timeout: 6000 });
  await page.locator('#tree-menu button', { hasText: 'Archive and download' }).click();
  await page.waitForSelector('#archive-dialog:not([hidden])');
  assert((await page.locator('#archive-target').innerText()).includes('Folder'));
  const folderDownload = await folderDownloadPromise;
  await page.waitForFunction(() => document.getElementById('archive-stage')?.textContent === 'Archive downloaded');
  const zip = await readDownload(folderDownload);
  assert(zip.includes(Buffer.from('Folder/Deep.md')));
  assert(!zip.includes(Buffer.from('Home.md')));
  await page.click('#archive-cancel');
  await page.waitForSelector('#archive-dialog', { state: 'hidden' });
});

scenario('notes/views: wide table, block embed bullets, image click/viewer layout, fallback links', async ({ baseUrl, newPage }) => {
  const { page } = await newPage();

  await page.goto(baseUrl + 'note/Wide%2Emd');
  await page.waitForSelector('article table.wide-table');
  const tableLayout = await page.evaluate(() => {
    const table = document.querySelector('article table.wide-table');
    const article = document.querySelector('article');
    return {
      display: getComputedStyle(table).display,
      tableWidth: table.getBoundingClientRect().width,
      articleWidth: article.getBoundingClientRect().width,
    };
  });
  assert.equal(tableLayout.display, 'table');
  assert(tableLayout.tableWidth >= tableLayout.articleWidth - 2, JSON.stringify(tableLayout));

  await page.goto(baseUrl + 'note/EmbedRef%2Emd');
  await page.waitForSelector('.note-embed');
  const embedText = await page.locator('.note-embed').innerText();
  assert(embedText.includes('TARGETBULLET'));
  assert(embedText.includes('CHILDONEBULLET'));
  assert(embedText.includes('CHILDTWOBULLET'));
  assert(!embedText.includes('ROOTBULLET'));
  assert(!embedText.includes('PARENTBULLET'));
  assert(!embedText.includes('SIBLINGSAMEBULLET'));
  assert((await page.locator('.note-embed ul ul li').count()) >= 2, 'nested bullets expected in block embed');
  const articleText = await page.locator('.layout article').innerText();
  assert(articleText.indexOf('BEFOREMARK') < articleText.indexOf('TARGETBULLET'));
  assert(articleText.indexOf('TARGETBULLET') < articleText.indexOf('AFTERMARK'));

  await page.goto(baseUrl + 'note/Media%2Emd');
  await page.waitForSelector('article .vault-image');
  await page.locator('article .vault-image').click();
  await page.waitForFunction(() => decodeURIComponent(location.pathname).includes('/image/photo.png'));
  await page.waitForSelector('.file-preview img');
  await page.waitForFunction(() => document.getElementById('backlinks')?.textContent.includes('Media'));
  const viewerLayout = await page.evaluate(() => {
    const img = document.querySelector('.file-preview img');
    const details = document.querySelector('.file-details');
    const imageBox = img.getBoundingClientRect();
    const detailsBox = details.getBoundingClientRect();
    return { imageBottom: imageBox.bottom, detailsTop: detailsBox.top };
  });
  assert(viewerLayout.detailsTop >= viewerLayout.imageBottom - 1, JSON.stringify(viewerLayout));
  const viewerActions = page.locator('.file-details .file-actions a');
  assert.equal(await viewerActions.filter({ hasText: 'Download' }).count(), 1);
  assert.equal(await viewerActions.filter({ hasText: 'View in browser' }).count(), 1);

  await page.goto(baseUrl + 'file/unsupported%2Ebin');
  await page.waitForSelector('.file-fallback');
  assert((await page.locator('.file-fallback').innerText()).includes('This file cannot be displayed in VaultLite'));
  const fallbackDownload = page.locator('.file-fallback a[href*="/download/"]');
  const fallbackView = page.locator('.file-fallback a[href*="/media/"]');
  assert((await fallbackDownload.getAttribute('href')).includes('/download/unsupported%2Ebin'));
  assert((await fallbackView.getAttribute('href')).includes('/media/unsupported%2Ebin'));
  assert.equal(await fallbackView.getAttribute('target'), '_blank');
  const fallbackPromise = page.waitForEvent('download');
  await fallbackDownload.click();
  const fallbackFile = await fallbackPromise;
  assert.deepEqual(await readDownload(fallbackFile), Buffer.from([0, 1, 2, 3]));
});

scenario('mobile layout: drawers, hidden resize controls, Android launcher in nav', async ({ baseUrl, newPage }) => {
  const { page } = await newPage({ viewport: { width: 390, height: 844 } });
  await page.goto(baseUrl + 'note/Home%2Emd');
  await page.waitForSelector('.note-title');
  assert.equal(await page.evaluate(() => document.documentElement.dataset.navHidden), 'true');
  assert.equal(await page.locator('#sidebar-smaller').isVisible(), false);
  assert.equal(await page.locator('#sidebar-larger').isVisible(), false);
  assert.equal(await page.locator('[data-toc-resize]').first().isVisible(), false);
  await page.click('#show-sidebar');
  await page.waitForSelector('body.nav-drawer-open');
  assert(await page.locator('#nav-backdrop').isVisible());
  await page.mouse.click(380, 400);
  await page.waitForFunction(() => !document.body.classList.contains('nav-drawer-open'));

  const { page: androidPage } = await newPage({
    viewport: { width: 390, height: 844 },
    initScript: () => {
      window.__androidToggles = 0;
      window.vaultliteAndroid = {
        toggleLauncher() { window.__androidToggles += 1; },
      };
    },
  });
  await androidPage.goto(baseUrl + 'note/Home%2Emd');
  await androidPage.waitForSelector('.note-title');
  assert.equal(
    await androidPage.locator('#android-launcher-toggle').evaluate(node => !!node.closest('nav')),
    true,
  );
  assert.equal(await androidPage.locator('#android-launcher-toggle').isVisible(), false);
  await androidPage.click('#show-sidebar');
  await androidPage.locator('#android-launcher-toggle').waitFor({ state: 'visible' });
  await androidPage.click('#android-launcher-toggle');
  assert.equal(await androidPage.evaluate(() => window.__androidToggles), 1);
});

/* Runner ------------------------------------------------------------------ */

async function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    console.error(`Error: ${error.message}`);
    console.error(USAGE);
    process.exitCode = 2;
    return;
  }
  if (options.help) {
    console.log(USAGE);
    return;
  }

  const selected = options.filter
    ? scenarios.filter(item => item.name.toLowerCase().includes(options.filter.toLowerCase()))
    : scenarios;
  if (!selected.length) {
    console.error(`No scenario name contains ${JSON.stringify(options.filter)}`);
    console.error('Available scenarios:\n' + scenarios.map(item => `  - ${item.name}`).join('\n'));
    process.exitCode = 1;
    return;
  }

  const server = await startSimServer();
  let browserPromise = null;
  let passed = 0;
  let failed = 0;
  const totalStart = performance.now();

  // Launch Chromium lazily so pure Node checks do not pay for a browser.
  const getBrowser = () => {
    if (!browserPromise) browserPromise = launchBrowser(options);
    return browserPromise;
  };

  const runScenario = async current => {
    const contexts = [];
    const pageErrors = [];
    const start = performance.now();
    let failure = null;

    const newPage = async (pageOptions = {}) => {
      const activeBrowser = await getBrowser();
      const context = await activeBrowser.newContext({
        viewport: pageOptions.viewport || { width: 1280, height: 900 },
        acceptDownloads: true,
        ...(pageOptions.contextOptions || {}),
      });
      if (pageOptions.initScript) {
        const scripts = Array.isArray(pageOptions.initScript) ? pageOptions.initScript : [pageOptions.initScript];
        for (const script of scripts) await context.addInitScript(script);
      }
      contexts.push(context);
      const page = await context.newPage();
      page.on('pageerror', error => {
        pageErrors.push(String(error && error.stack ? error.stack : error));
      });
      return { context, page, errors: pageErrors };
    };

    try {
      await current.run({
        server,
        baseUrl: server.url,
        options,
        newPage,
      });
      if (pageErrors.length) throw new Error(`Uncaught page error(s):\n${pageErrors.join('\n')}`);
    } catch (error) {
      failure = error;
    } finally {
      for (const context of contexts) {
        try { await context.close(); } catch (_) { /* already closed */ }
      }
    }
    return { name: current.name, failure, elapsed: performance.now() - start };
  };

  const printResult = result => {
    const { name, failure, elapsed } = result;
    if (failure) {
      failed++;
      const message = failure && failure.message ? failure.message : String(failure);
      console.log(`FAIL  ${name} (${elapsed.toFixed(0)}ms)`);
      for (const line of String(message).split('\n').slice(0, options.verbose ? 100 : 8)) {
        console.log(`      ${line}`);
      }
      if (options.verbose && failure.stack) console.log(failure.stack);
    } else {
      passed++;
      console.log(`PASS  ${name} (${elapsed.toFixed(0)}ms)`);
    }
  };

  try {
    const serial = options.serial || options.slowMo > 0 || options.headed;
    if (serial) {
      for (const current of selected) printResult(await runScenario(current));
    } else {
      const results = new Array(selected.length);
      let next = 0;
      const limit = Math.min(options.jobs, selected.length);
      const workers = Array.from({ length: limit }, async () => {
        while (true) {
          const index = next++;
          if (index >= selected.length) return;
          results[index] = await runScenario(selected[index]);
        }
      });
      await Promise.all(workers);
      results.forEach(printResult);
    }
  } finally {
    if (options.keepOpen) {
      try {
        const browser = await getBrowser();
        const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
        const page = await context.newPage();
        await page.goto(server.url + 'note/Home%2Emd');
        console.log(`Keeping mock server and browser open at ${server.url} — press Ctrl+C to stop.`);
        await new Promise(resolve => {
          process.once('SIGINT', resolve);
          process.once('SIGTERM', resolve);
        });
      } catch (error) {
        console.error(`Keep-open failed: ${error.message}`);
      }
    }
    if (browserPromise) {
      try {
        const browser = await browserPromise;
        await browser.close();
      } catch (_) { /* launch or close failed */ }
    }
    await server.stop();
  }

  const totalMs = performance.now() - totalStart;
  console.log(`\n${passed} passed, ${failed} failed in ${(totalMs / 1000).toFixed(2)}s`);
  if (options.verbose) {
    const counts = new Map();
    for (const request of server.requests) counts.set(request.status, (counts.get(request.status) || 0) + 1);
    console.log(`Mock server handled ${server.requests.length} requests: ${[...counts.entries()].map(([status, count]) => `${status}×${count}`).join(', ')}`);
  }
  if (failed > 0) {
    process.exitCode = 1;
  }
}

main().catch(error => {
  console.error(error && error.stack ? error.stack : error);
  process.exitCode = 1;
});
