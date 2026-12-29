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
  const wholeNoObsidian = vault.archiveEntries({ mode: 'whole-no-obsidian' });
  assert(wholeNoObsidian.some(entry => entry.name === 'Home.md'));
  assert(wholeNoObsidian.some(entry => entry.name === '.Hidden.md'));
  assert(wholeNoObsidian.some(entry => entry.name === 'doc.pdf'));
  assert(!wholeNoObsidian.some(entry => entry.name === '.obsidian/app.json'));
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
  assert.equal(info.lanUrl, null);
  assert.equal(info.readOnly, false);
  assert.equal((await fetch(baseUrl + 'qr.svg')).status, 404);
  assert.equal((await fetch(baseUrl + 'qr')).status, 404);
  assert.equal((await fetch(baseUrl + 'qr.svg?download=Home%2Emd')).status, 404);
  const startupOff = await fetch(baseUrl + 'api/startup-qr', {
    method: 'POST',
    headers: { 'X-VaultLite-Token': 'sim-token' },
  });
  assert.equal(startupOff.status, 200);
  assert.deepEqual(await startupOff.json(), { show: false });
  const lanServer = await startSimServer({ lanUrl: 'http://192.168.1.50:4321/' });
  try {
    const lanInfo = await (await fetch(lanServer.url + 'network-info')).json();
    assert.equal(lanInfo.lanUrl, 'http://192.168.1.50:4321/');
    const lanQr = await fetch(lanServer.url + 'qr.svg');
    assert.equal(lanQr.status, 200);
    assert(lanQr.headers.get('content-type').startsWith('image/svg+xml'));
    assert((await lanQr.text()).startsWith('<svg'));
    assert.equal((await fetch(lanServer.url + 'qr')).status, 200);
    assert.equal((await fetch(lanServer.url + 'qr.svg?download=Folder%2FDeep%2Emd')).status, 200);
    assert.equal((await fetch(lanServer.url + 'qr.svg?download=Missing%2Emd')).status, 404);
    const startupHeaders = { 'X-VaultLite-Token': 'sim-token' };
    const startupFirst = await fetch(lanServer.url + 'api/startup-qr', { method: 'POST', headers: startupHeaders });
    assert.deepEqual(await startupFirst.json(), { show: true });
    const startupSecond = await fetch(lanServer.url + 'api/startup-qr', { method: 'POST', headers: startupHeaders });
    assert.deepEqual(await startupSecond.json(), { show: false });
    const startupWrongToken = await fetch(lanServer.url + 'api/startup-qr', {
      method: 'POST',
      headers: { 'X-VaultLite-Token': 'wrong-token' },
    });
    assert.equal(startupWrongToken.status, 403);
  } finally {
    await lanServer.stop();
  }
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

  // Full-text search is off by default; the search bar stays visible, and the
  // toolbar button enables/hides the content-results panel.
  assert.equal(await page.locator('#vault-search-row').isVisible(), true);
  assert.equal(await page.locator('#vault-search-toggle').getAttribute('aria-pressed'), 'false');
  await page.fill('#vault-search', 'xylophone');
  await page.waitForFunction(() => document.getElementById('content-search-results').hidden);
  const inactiveSearchColor = await page.locator('#vault-search-toggle').evaluate(node => getComputedStyle(node).backgroundColor);
  await page.click('#vault-search-toggle');
  assert.equal(await page.locator('#vault-search-toggle').getAttribute('aria-pressed'), 'true');
  const activeSearchColor = await page.locator('#vault-search-toggle').evaluate(node => getComputedStyle(node).backgroundColor);
  assert.notEqual(activeSearchColor, inactiveSearchColor);
  await page.waitForSelector('#content-search-results .search-result');
  const firstResult = page.locator('#content-search-results .search-result').first();
  assert((await firstResult.innerText()).includes('Home'));
  assert((await firstResult.locator('mark').count()) > 0);
  await firstResult.click();
  await page.waitForFunction(() => document.querySelector('.note-title')?.textContent === 'Home');
  await page.fill('#vault-search', '');
  await page.waitForFunction(() => document.getElementById('content-search-results').hidden);

  // Tags panel hydrates from /tags-data but stays hidden until requested.
  assert.equal(await page.locator('#tag-panel').isHidden(), true);
  await page.click('#tags-toggle');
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
    '/tags-data', '/revision', '/network-info',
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
  assert(smoke['/network-info'].body.includes('"lanUrl":null'));
  assert(smoke['/graph-data'].body.includes('"nodes"'));
  assert(smoke['/backlinks/Home%2Emd'].body.includes('Target'));
  assert(server.requests.some(request => request.path.startsWith('/search?')));
});

scenario('search: operators, regex, tags panel and togglable search button', async ({ baseUrl, newPage }) => {
  const { page } = await newPage();
  await page.goto(baseUrl + 'note/Home%2Emd');
  await page.waitForSelector('.note-title');

  assert.equal(await page.locator('#vault-search-row').isVisible(), true);
  assert.equal(await page.locator('#vault-search-toggle').getAttribute('aria-pressed'), 'false');
  await page.click('#vault-search-toggle');
  assert.equal(await page.locator('#vault-search-toggle').getAttribute('aria-pressed'), 'true');
  await page.fill('#vault-search', 'tag:#project');
  await waitForSearchText(page, ['Tags', 'Project']);
  // Typing a new query keeps the results panel mounted (not hidden/cleared).
  await page.fill('#vault-search', 'xylophone');
  assert.equal(await page.locator('#content-search-results').isVisible(), true);
  await waitForSearchText(page, ['Home']);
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
  await page.click('#tags-toggle');
  await page.waitForSelector('#tag-list .tag-item[data-tag="project"]');
  await page.locator('#tag-list .tag-item[data-tag="project"]').click();
  await page.waitForFunction(() => document.getElementById('vault-search').value === 'tag:#project');
  await waitForSearchText(page, ['Tags', 'Project']);

  // Local tree filtering still narrows the file navigator and restores it.
  await page.fill('#vault-search', 'Deep');
  await page.waitForFunction(() => {
    const deep = document.querySelector('#vault-tree a.file[data-relative-path="Folder/Deep.md"]');
    const home = document.querySelector('#vault-tree a.file[data-relative-path="Home.md"]');
    return deep && deep.style.display !== 'none' && deep.closest('details').open &&
      home && home.style.display === 'none';
  });
  await page.fill('#vault-search', '');
  await page.waitForFunction(() => {
    const home = document.querySelector('#vault-tree a.file[data-relative-path="Home.md"]');
    return home && home.style.display !== 'none' && document.getElementById('content-search-results').hidden;
  });

  // The toolbar button toggles content results, not the search box itself.
  await page.fill('#vault-search', 'xylophone');
  await waitForSearchText(page, ['Home']);
  await page.click('#vault-search-toggle');
  await page.waitForFunction(() => document.getElementById('content-search-results').hidden);
  assert.equal(await page.locator('#vault-search-row').isVisible(), true);
  assert.equal(await page.locator('#vault-search').inputValue(), 'xylophone');
  assert.equal(await page.locator('#vault-search-toggle').getAttribute('aria-pressed'), 'false');
  await page.click('#vault-search-toggle');
  await waitForSearchText(page, ['Home']);
  assert.equal(await page.locator('#vault-search-toggle').getAttribute('aria-pressed'), 'true');
  await page.fill('#vault-search', '');
});

scenario('quick switcher: Ctrl+O file navigation and popup text-search mode', async ({ baseUrl, newPage }) => {
  const { page } = await newPage();
  await page.goto(baseUrl + 'note/Home%2Emd');
  await page.waitForSelector('.note-title');

  await page.keyboard.press('Control+o');
  await page.waitForSelector('#quick-switcher:not([hidden])');
  const quickSearchStyle = await page.evaluate(() => {
    const input = document.getElementById('quick-switcher-input');
    const commandInput = document.getElementById('command-input');
    const inputStyle = getComputedStyle(input);
    const commandStyle = getComputedStyle(commandInput);
    const dialog = input.closest('.quick-switcher-dialog');
    return {
      border: inputStyle.borderTopWidth,
      commandBorder: commandStyle.borderTopWidth,
      outline: inputStyle.outlineWidth,
      background: inputStyle.backgroundColor,
      commandBackground: commandStyle.backgroundColor,
      width: input.getBoundingClientRect().width,
      dialogWidth: dialog ? dialog.getBoundingClientRect().width : 0,
    };
  });
  assert.equal(quickSearchStyle.border, '0px');
  assert.equal(quickSearchStyle.border, quickSearchStyle.commandBorder);
  assert.equal(quickSearchStyle.outline, '0px');
  assert.equal(quickSearchStyle.background, quickSearchStyle.commandBackground);
  assert(quickSearchStyle.width > quickSearchStyle.dialogWidth * 0.7, JSON.stringify(quickSearchStyle));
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
  assert.equal(await page.locator('input[name="archive-mode"]').count(), 5);
  const wholeNoObsidianOption = page.locator('input[name="archive-mode"][value="whole-no-obsidian"]');
  assert.equal(await wholeNoObsidianOption.count(), 1);
  const wholeNoObsidianLabel = await wholeNoObsidianOption.locator('..').innerText();
  assert(wholeNoObsidianLabel.includes('Whole vault (without .obsidian)'), wholeNoObsidianLabel);
  assert(wholeNoObsidianLabel.includes('Everything except .obsidian'), wholeNoObsidianLabel);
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

  // Whole vault except .obsidian includes hidden files and skips .obsidian.
  await page.check('input[name="archive-mode"][value="whole-no-obsidian"]');
  const noObsidianDownloadPromise = page.waitForEvent('download', { timeout: 6000 });
  await page.click('#archive-start');
  const noObsidianDownload = await noObsidianDownloadPromise;
  await page.waitForFunction(() => document.getElementById('archive-stage')?.textContent === 'Archive downloaded');
  assert(noObsidianDownload.suggestedFilename().endsWith('.zip'));
  const noObsidianBytes = await readDownload(noObsidianDownload);
  assert(noObsidianBytes.includes(Buffer.from('Home.md')));
  assert(noObsidianBytes.includes(Buffer.from('.Hidden.md')));
  assert(noObsidianBytes.includes(Buffer.from('doc.pdf')));
  assert(!noObsidianBytes.includes(Buffer.from('.obsidian/app.json')));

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
    const wrapper = table.closest('.table-scroll');
    return {
      display: getComputedStyle(table).display,
      tableWidth: table.getBoundingClientRect().width,
      articleWidth: article.getBoundingClientRect().width,
      wrapped: !!wrapper && wrapper.parentElement === article &&
        wrapper.querySelectorAll(':scope > table').length === 1,
      wrapperWidth: wrapper ? wrapper.getBoundingClientRect().width : 0,
    };
  });
  assert.equal(tableLayout.display, 'table');
  assert.equal(tableLayout.wrapped, true, JSON.stringify(tableLayout));
  assert(tableLayout.tableWidth >= tableLayout.articleWidth - 2, JSON.stringify(tableLayout));
  assert(tableLayout.tableWidth >= tableLayout.wrapperWidth - 2, JSON.stringify(tableLayout));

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

  // Heading fragments in embed titles/links never become inline tag buttons.
  await page.goto(baseUrl + 'note/EmbedHeading%2Emd');
  await page.waitForSelector('.note-embed');
  assert.equal(await page.locator('.note-embed-title .tag-link').count(), 0);
  assert.equal(await page.locator('.note-embed .tag-link').count(), 0);
  assert.equal(await page.locator('article .tag-link[data-tag="real-tag"]').count(), 1);
  assert((await page.locator('.note-embed-title').first().innerText()).toLowerCase().includes('target'));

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
  assert.equal(await page.locator('.file-details [data-copy-download-link="photo%2Epng"]').count(), 1);
  assert.equal(await page.locator('.file-details [data-download-qr="photo%2Epng"]').count(), 1);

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

scenario('tags: hidden in left sidebar until Show tags or # button', async ({ baseUrl, newPage }) => {
  const { page } = await newPage();
  await page.goto(baseUrl + 'note/Home%2Emd');
  await page.waitForSelector('.note-title');
  await page.waitForSelector('#tag-list .tag-item[data-tag="project"]', { state: 'attached' });
  const initial = await page.evaluate(() => {
    const panel = document.getElementById('tag-panel');
    const results = document.getElementById('content-search-results');
    const tree = document.getElementById('vault-tree');
    const toggle = document.getElementById('tags-toggle');
    return {
      hidden: panel ? panel.hidden : false,
      open: panel ? panel.open : false,
      inNav: !!panel && !!panel.closest('nav'),
      inAside: !!panel && !!panel.closest('.layout > aside'),
      between: !!(results && panel && tree && results.nextElementSibling === panel && panel.nextElementSibling === tree),
      toggleInNav: !!toggle && !!toggle.closest('.nav-tools'),
      toggleHashIcon: toggle?.querySelector('use')?.getAttribute('href') === '#i-hash',
      pressed: toggle?.getAttribute('aria-pressed'),
    };
  });
  assert.deepEqual(initial, {
    hidden: true,
    open: false,
    inNav: true,
    inAside: false,
    between: true,
    toggleInNav: true,
    toggleHashIcon: true,
    pressed: 'false',
  });
  const sidebarButtonSizes = await page.evaluate(() => {
    const size = node => {
      const rect = node.getBoundingClientRect();
      return { width: rect.width, height: rect.height };
    };
    return {
      left: size(document.querySelector('.nav-tools .icon-button')),
      right: size(document.querySelector('.toc-actions .icon-button')),
    };
  });
  assert.deepEqual(sidebarButtonSizes.right, sidebarButtonSizes.left);
  const inactiveTagColor = await page.locator('#tags-toggle').evaluate(node => getComputedStyle(node).backgroundColor);
  const inactiveRightButtonColor = await page.locator('[data-toc-level-one]').evaluate(node => getComputedStyle(node).backgroundColor);

  // Hide the left sidebar first: "Show tags" must reopen it and reveal the panel.
  await page.click('.nav-top [data-command="toggle-left-sidebar"]');
  await page.waitForFunction(() => document.documentElement.dataset.navHidden === 'true');
  assert.equal(await page.locator('nav').isVisible(), false);
  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'show tags');
  await page.waitForSelector('.command-option');
  await page.locator('.command-option', { hasText: 'Show tags' }).click();
  await page.waitForSelector('#tag-panel:not([hidden])');
  assert.equal(await page.evaluate(() => document.documentElement.dataset.navHidden), 'false');
  assert.equal(await page.locator('#tag-panel').isVisible(), true);
  assert.equal(await page.locator('#tag-panel').evaluate(node => node.open), true);
  assert.equal(await page.locator('#tags-toggle').getAttribute('aria-pressed'), 'true');
  const activeTagColor = await page.locator('#tags-toggle').evaluate(node => getComputedStyle(node).backgroundColor);
  assert.notEqual(activeTagColor, inactiveTagColor, 'active tags button should be highlighted');
  await page.click('[data-toc-level-one]');
  const activeRightButtonColor = await page.locator('[data-toc-level-one]').evaluate(node => getComputedStyle(node).backgroundColor);
  assert.notEqual(activeRightButtonColor, inactiveRightButtonColor, 'active right-sidebar button should be highlighted');
  await page.click('[data-toc-level-one]');
  await page.waitForSelector('#tag-list .tag-item[data-tag="project"]');

  // The # button hides and shows the panel.
  await page.click('#tags-toggle');
  await page.waitForFunction(() => document.getElementById('tag-panel').hidden);
  assert.equal(await page.locator('#tags-toggle').getAttribute('aria-pressed'), 'false');
  await page.click('#tags-toggle');
  await page.waitForSelector('#tag-panel:not([hidden])');
  assert.equal(await page.locator('#tags-toggle').getAttribute('aria-pressed'), 'true');

  // In-page navigation keeps the panel in the left nav and visible.
  await page.locator('#vault-tree a.file[data-relative-path="NoHeadings.md"]').click();
  await page.waitForFunction(() => document.querySelector('.note-title')?.textContent === 'NoHeadings');
  assert(await page.locator('#tag-panel').isVisible());
  assert.equal(await page.locator('#tag-panel').evaluate(node => !!node.closest('nav')), true);

  // Hydrated tag buttons still drive tag search.
  await page.locator('#tag-list .tag-item[data-tag="project"]').click();
  await page.waitForFunction(() => document.getElementById('vault-search').value === 'tag:#project');
  await waitForSearchText(page, ['Tags', 'Project']);

  // Mobile: tags stay hidden in the left drawer until the # button is pressed.
  const { page: mobile } = await newPage({ viewport: { width: 390, height: 844 } });
  await mobile.goto(baseUrl + 'note/Home%2Emd');
  await mobile.waitForSelector('.note-title');
  await mobile.waitForSelector('#tag-list .tag-item[data-tag="project"]', { state: 'attached' });
  assert.equal(await mobile.locator('#tag-panel').isHidden(), true);
  await mobile.click('#show-sidebar');
  await mobile.waitForSelector('body.nav-drawer-open');
  await mobile.locator('#tags-toggle').waitFor({ state: 'visible' });
  await mobile.click('#tags-toggle');
  await mobile.waitForSelector('#tag-panel:not([hidden])');
  assert.equal(await mobile.locator('#tag-panel').isVisible(), true);
  assert.equal(await mobile.locator('#tag-panel').evaluate(node => !!node.closest('nav')), true);
  await mobile.locator('#tag-list .tag-item[data-tag="project"]').click();
  await mobile.waitForFunction(() => document.getElementById('vault-search').value === 'tag:#project');
  await mobile.waitForSelector('#content-search-results .search-result');

  // Mobile reload: the drawer starts closed; "Show tags" opens both the drawer and the panel.
  await mobile.goto(baseUrl + 'note/Home%2Emd');
  await mobile.waitForSelector('.note-title');
  assert.equal(await mobile.evaluate(() => document.documentElement.dataset.navHidden), 'true');
  await mobile.click('#open-command-palette');
  await mobile.waitForSelector('#command-palette:not([hidden])');
  await mobile.fill('#command-input', 'show tags');
  await mobile.waitForSelector('.command-option');
  await mobile.locator('.command-option', { hasText: 'Show tags' }).click();
  await mobile.waitForSelector('#tag-panel:not([hidden])');
  await mobile.waitForSelector('body.nav-drawer-open');
  assert.equal(await mobile.locator('#tag-panel').isVisible(), true);
});

scenario('tables: stretch between sidebars and scroll wide content', async ({ baseUrl, newPage }) => {
  const { page } = await newPage();
  await page.goto(baseUrl + 'note/Wide%2Emd');
  await page.waitForSelector('article table.wide-table');
  const measure = () => page.evaluate(() => {
    const table = document.querySelector('article table');
    const wrapper = table.closest('.table-scroll');
    const main = document.querySelector('.layout > main');
    return {
      table: table.getBoundingClientRect().width,
      wrapper: wrapper.clientWidth,
      main: main.clientWidth,
      scrollWidth: wrapper.scrollWidth,
    };
  });
  const both = await measure();
  assert(both.table >= both.wrapper - 2, JSON.stringify(both));
  await page.click('#show-right-sidebar');
  await page.waitForFunction(() => document.documentElement.dataset.rightHidden === 'true');
  const noRight = await measure();
  assert(noRight.table > both.table + 50, JSON.stringify({ both, noRight }));
  await page.click('nav [data-command="toggle-left-sidebar"]');
  await page.waitForFunction(() => document.documentElement.dataset.navHidden === 'true');
  const noSidebars = await measure();
  assert(noSidebars.table > noRight.table + 100, JSON.stringify({ noRight, noSidebars }));
  await page.click('#show-right-sidebar');
  await page.waitForFunction(() => document.documentElement.dataset.rightHidden === 'false');
  const rightBack = await measure();
  assert(rightBack.table < noSidebars.table - 100, JSON.stringify({ noSidebars, rightBack }));

  await page.goto(baseUrl + 'note/WideLong%2Emd');
  await page.waitForSelector('.table-scroll table.wide-table');
  const wide = await page.evaluate(() => {
    const table = document.querySelector('article table.wide-table');
    const wrapper = table.closest('.table-scroll');
    const article = document.querySelector('article');
    const style = getComputedStyle(wrapper);
    wrapper.scrollLeft = 240;
    return {
      columns: table.rows[0].cells.length,
      display: getComputedStyle(table).display,
      wrapperWidth: wrapper.clientWidth,
      scrollWidth: wrapper.scrollWidth,
      scrollLeft: wrapper.scrollLeft,
      overflowX: style.overflowX,
      wrappedOnce: wrapper.parentElement === article &&
        wrapper.querySelectorAll(':scope > table').length === 1,
      tableWidth: table.getBoundingClientRect().width,
    };
  });
  assert.equal(wide.columns, 6);
  assert.equal(wide.display, 'table');
  assert(wide.wrappedOnce, JSON.stringify(wide));
  assert.equal(wide.overflowX, 'auto');
  assert(wide.scrollWidth > wide.wrapperWidth + 200, JSON.stringify(wide));
  assert(wide.tableWidth > wide.wrapperWidth + 200, JSON.stringify(wide));
  assert(wide.scrollLeft > 0, JSON.stringify(wide));
});

scenario('qr: startup one-time, download QR, copy link and LAN-off guards', async ({ server, baseUrl, newPage }) => {
  const { page: offPage } = await newPage();
  await offPage.goto(baseUrl + 'file/unsupported%2Ebin');
  await offPage.waitForSelector('.file-fallback');
  assert.equal(await offPage.locator('#qr-dialog').isVisible(), false);
  await offPage.locator('[data-download-qr="unsupported%2Ebin"]').click();
  await offPage.waitForFunction(() => {
    const toast = document.getElementById('toast');
    return toast && !toast.hidden && toast.textContent.includes('LAN access is not enabled.');
  });
  assert.equal(await offPage.locator('#qr-dialog').isVisible(), false);

  await offPage.evaluate(() => {
    const toast = document.getElementById('toast');
    toast.hidden = true;
    toast.textContent = '';
  });
  await offPage.click('#open-command-palette');
  await offPage.waitForSelector('#command-palette:not([hidden])');
  await offPage.fill('#command-input', 'download qr');
  await offPage.waitForSelector('.command-option');
  assert((await offPage.locator('.command-option').first().innerText()).includes('Show QR code to download current note or file'));
  await offPage.locator('.command-option').first().click();
  await offPage.waitForFunction(() => {
    const toast = document.getElementById('toast');
    return toast && !toast.hidden && toast.textContent.includes('LAN access is not enabled.');
  });
  assert.equal(await offPage.locator('#qr-dialog').isVisible(), false);
  const offStartup = await fetch(baseUrl + 'api/startup-qr', {
    method: 'POST',
    headers: { 'X-VaultLite-Token': 'sim-token' },
  });
  assert.deepEqual(await offStartup.json(), { show: false });

  const lanUrl = 'http://192.168.1.50:4321/';
  const lanServer = await startSimServer({ lanUrl });
  try {
    const { page } = await newPage({
      initScript: () => {
        window.__copiedText = null;
        Object.defineProperty(navigator, 'clipboard', {
          configurable: true,
          value: { writeText: async text => { window.__copiedText = text; } },
        });
      },
    });
    await page.goto(lanServer.url + 'note/Home%2Emd');
    await page.waitForSelector('#qr-dialog:not([hidden])');
    assert.equal(await page.locator('#qr-title').innerText(), 'LAN QR code');
    assert((await page.locator('#qr-image').getAttribute('src')).startsWith('/qr.svg?t='));
    assert.equal(await page.locator('#qr-url').innerText(), lanUrl);
    assert((await page.locator('#qr-hint').innerText()).includes('LAN'));
    const storageKeys = await page.evaluate(() => ({
      local: Object.keys(localStorage).filter(key => key.includes('startup-qr')),
      session: Object.keys(sessionStorage).filter(key => key.includes('startup-qr')),
    }));
    assert.deepEqual(storageKeys, { local: [], session: [] });
    await page.click('#qr-close');
    await page.waitForFunction(() => document.getElementById('qr-dialog').hidden);
    assert.equal(lanServer.state.startupQrShown, true);

    // Second load: startup QR is served false and no modal appears.
    await page.goto(lanServer.url + 'file/unsupported%2Ebin');
    await page.waitForSelector('.file-fallback');
    await page.waitForTimeout(200);
    assert.equal(await page.locator('#qr-dialog').isVisible(), false);
    assert(lanServer.requests.filter(request => request.path === '/api/startup-qr').length >= 2);
    const secondStartup = await fetch(lanServer.url + 'api/startup-qr', {
      method: 'POST',
      headers: { 'X-VaultLite-Token': 'sim-token' },
    });
    assert.deepEqual(await secondStartup.json(), { show: false });

    // Viewer buttons copy the absolute link and open the download QR dialog.
    assert.equal(await page.locator('[data-copy-download-link="unsupported%2Ebin"]').count(), 1);
    await page.locator('[data-copy-download-link="unsupported%2Ebin"]').click();
    await page.waitForFunction(() => window.__copiedText === location.origin + '/download/unsupported%2Ebin');
    assert((await page.locator('#toast').innerText()).toLowerCase().includes('copied'));
    const qrResponsePromise = page.waitForResponse(response =>
      response.url().includes('/qr.svg?download=unsupported%2Ebin'));
    await page.locator('[data-download-qr="unsupported%2Ebin"]').click();
    const qrResponse = await qrResponsePromise;
    assert.equal(qrResponse.status(), 200);
    await page.waitForSelector('#qr-dialog:not([hidden])');
    assert.equal(await page.locator('#qr-title').innerText(), 'Download QR code');
    const qrSrc = await page.locator('#qr-image').getAttribute('src');
    assert(qrSrc.startsWith('/qr.svg?download=unsupported%2Ebin&t='), qrSrc);
    assert.equal(await page.locator('#qr-url').innerText(), 'http://192.168.1.50:4321/download/unsupported%2Ebin');
    assert((await page.locator('#qr-hint').innerText()).toLowerCase().includes('download'));
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => document.getElementById('qr-dialog').hidden);
    assert.equal(await page.locator('#qr-title').innerText(), 'LAN QR code');

    // The download QR command works from a note and keeps the encoded path.
    await page.goto(lanServer.url + 'note/Folder%2FDeep%2Emd');
    await page.waitForSelector('.note-title');
    await page.waitForTimeout(150);
    await page.click('#open-command-palette');
    await page.waitForSelector('#command-palette:not([hidden])');
    await page.fill('#command-input', 'download qr');
    await page.waitForSelector('.command-option');
    await page.locator('.command-option').first().click();
    await page.waitForSelector('#qr-dialog:not([hidden])');
    assert.equal(await page.locator('#qr-title').innerText(), 'Download QR code');
    assert.equal(
      await page.locator('#qr-url').innerText(),
      'http://192.168.1.50:4321/download/Folder%2FDeep%2Emd',
    );
    assert((await page.locator('#qr-image').getAttribute('src'))
      .startsWith('/qr.svg?download=Folder%2FDeep%2Emd&t='));
    await page.click('#qr-close');
  } finally {
    await lanServer.stop();
  }

  const forbiddenServer = await startSimServer({ lanUrl, startupQrForbidden: true });
  try {
    const { page } = await newPage();
    await page.goto(forbiddenServer.url + 'note/Home%2Emd');
    await page.waitForSelector('.note-title');
    await page.waitForTimeout(250);
    assert.equal(await page.locator('#qr-dialog').isVisible(), false);
    assert.equal(await page.evaluate(() => {
      const toast = document.getElementById('toast');
      return !toast || toast.hidden;
    }), true);
  } finally {
    await forbiddenServer.stop();
  }
});

scenario('shortcuts: Alt+Q recording, dropped altKey dispatch and duplicate rows', async ({ newPage }) => {
  const server = await startSimServer();
  try {
    const { page } = await newPage();
    await page.goto(server.url + 'note/Home%2Emd');
    await page.waitForSelector('.note-title');
    await page.click('#settings-toggle');
    await page.waitForSelector('#settings-dialog:not([hidden])');
    await page.click('#settings-shortcuts');
    await page.waitForSelector('#shortcuts-dialog:not([hidden])');

    // Option/special-character key with altKey missing still records Alt+Q.
    const copyInput = page.locator('.shortcut-input[data-command-id="copy-note"]');
    await copyInput.click();
    await page.keyboard.down('Alt');
    await copyInput.evaluate(input => {
      input.dispatchEvent(new KeyboardEvent('keydown', {
        key: 'œ',
        code: 'KeyQ',
        altKey: false,
        bubbles: true,
        cancelable: true,
      }));
    });
    await page.keyboard.up('Alt');
    await page.waitForFunction(() => document.querySelector('.shortcut-input[data-command-id="copy-note"]')?.value === 'Alt+Q');
    await page.locator('.shortcut-row').filter({ has: copyInput }).locator('.shortcut-clear').click();
    await page.waitForFunction(() => document.querySelector('.shortcut-input[data-command-id="copy-note"]')?.value === '');

    // Normal Alt+q press records Alt+Q in the editor.
    const justifyInput = page.locator('.shortcut-input[data-command-id="toggle-justify"]');
    await justifyInput.click();
    await page.keyboard.press('Alt+q');
    await page.waitForFunction(() => document.querySelector('.shortcut-input[data-command-id="toggle-justify"]')?.value === 'Alt+Q');
    assert.equal(await page.locator('.shortcut-row.duplicate').count(), 0);

    await page.click('#shortcuts-save');
    await page.waitForFunction(() => document.getElementById('shortcuts-dialog').hidden);
    assert.equal(server.config.bindings['toggle-justify'], 'Alt+Q');
    await page.click('#settings-done');
    await page.waitForSelector('#settings-dialog', { state: 'hidden' });

    // Global dispatch works with real Alt+q and with dropped altKey/special key.
    assert.equal(await page.evaluate(() => document.body.classList.contains('justify-text')), false);
    await page.keyboard.press('Alt+q');
    await page.waitForFunction(() => document.body.classList.contains('justify-text'));
    await page.keyboard.down('Alt');
    await page.evaluate(() => {
      document.dispatchEvent(new KeyboardEvent('keydown', {
        key: 'œ',
        code: 'KeyQ',
        altKey: false,
        bubbles: true,
        cancelable: true,
      }));
    });
    await page.keyboard.up('Alt');
    await page.waitForFunction(() => !document.body.classList.contains('justify-text'));

    // Duplicate attempt marks both rows/inputs red and blocks saving.
    await page.click('#settings-toggle');
    await page.waitForSelector('#settings-dialog:not([hidden])');
    await page.click('#settings-shortcuts');
    await page.waitForSelector('#shortcuts-dialog:not([hidden])');
    const copyInput2 = page.locator('.shortcut-input[data-command-id="copy-note"]');
    await copyInput2.click();
    await page.keyboard.press('Alt+q');
    await page.waitForFunction(() => document.querySelectorAll('.shortcut-row.duplicate').length === 2);
    assert.equal(await page.locator('.shortcut-row.duplicate[aria-invalid="true"]').count(), 2);
    assert.equal(await page.locator('.shortcut-input.duplicate[aria-invalid="true"]').count(), 2);
    assert.equal(await page.locator('#shortcuts-error').isVisible(), true);
    assert((await page.locator('#shortcuts-error').innerText()).includes('Duplicate'));
    assert.equal(await page.locator('#shortcuts-save').isDisabled(), true);

    await page.locator('.shortcut-row').filter({ has: copyInput2 }).locator('.shortcut-clear').click();
    await page.waitForFunction(() => document.querySelectorAll('.shortcut-row.duplicate').length === 0);
    assert.equal(await page.locator('.shortcut-input.duplicate').count(), 0);
    assert.equal(await page.locator('.shortcut-input[aria-invalid="true"]').count(), 0);
    assert.equal(await page.locator('#shortcuts-error').isVisible(), false);
    assert.equal(await page.locator('#shortcuts-save').isEnabled(), true);

    // Loaded duplicate bindings are marked red immediately on open.
    await page.click('#shortcuts-cancel');
    await page.click('#settings-done');
    server.config.bindings['copy-note'] = 'Alt+Q';
    await page.reload();
    await page.waitForSelector('.note-title');
    await page.click('#settings-toggle');
    await page.waitForSelector('#settings-dialog:not([hidden])');
    await page.click('#settings-shortcuts');
    await page.waitForFunction(() => document.querySelectorAll('.shortcut-row.duplicate').length === 2);
    assert.equal(await page.locator('.shortcut-input.duplicate[aria-invalid="true"]').count(), 2);
    assert.equal(await page.locator('#shortcuts-save').isDisabled(), true);
    assert.equal(await page.locator('#shortcuts-error').isVisible(), true);
    await page.click('#shortcuts-close');
  } finally {
    await server.stop();
  }
});

scenario('Obsidian defaults: Ctrl+, opens settings and standalone F2 shortcut dispatches', async ({ newPage }) => {
  const server = await startSimServer();
  try {
    const { page } = await newPage();
    await page.goto(server.url + 'note/Home%2Emd');
    await page.waitForSelector('.note-title');
    assert.equal(server.config.bindings['open-graph'], 'Ctrl+G');
    assert.equal(server.config.bindings['toggle-edit-mode'], 'Ctrl+E');
    assert.equal(server.config.bindings['open-settings'], 'Ctrl+,');
    assert.equal(server.config.bindings['create-note'], 'Ctrl+N');
    assert.equal(server.config.bindings['rename-current'], 'F2');
    await page.keyboard.press('Control+,');
    await page.waitForSelector('#settings-dialog:not([hidden])');
    await page.click('#settings-shortcuts');
    await page.waitForSelector('#shortcuts-dialog:not([hidden])');
    const renameInput = page.locator('.shortcut-input[data-command-id="rename-current"]');
    assert.equal(await renameInput.inputValue(), 'F2');
    await renameInput.click();
    await page.keyboard.press('Backspace');
    await page.waitForFunction(() => document.querySelector('.shortcut-input[data-command-id="rename-current"]')?.value === '');
    const justifyInput = page.locator('.shortcut-input[data-command-id="toggle-justify"]');
    await justifyInput.click();
    await page.keyboard.press('F2');
    await page.waitForFunction(() => document.querySelector('.shortcut-input[data-command-id="toggle-justify"]')?.value === 'F2');
    assert.equal(await page.locator('.shortcut-row.duplicate').count(), 0);
    await page.click('#shortcuts-save');
    await page.waitForFunction(() => document.getElementById('shortcuts-dialog').hidden);
    await page.click('#settings-done');
    await page.waitForSelector('#settings-dialog', { state: 'hidden' });
    assert.equal(server.config.bindings['toggle-justify'], 'F2');
    assert.equal(await page.evaluate(() => document.body.classList.contains('justify-text')), false);
    await page.keyboard.press('F2');
    await page.waitForFunction(() => document.body.classList.contains('justify-text'));
    await page.keyboard.press('F2');
    await page.waitForFunction(() => !document.body.classList.contains('justify-text'));
  } finally {
    await server.stop();
  }
});

scenario('print: options dialog, classic/theme modes and cleanup', async ({ baseUrl, newPage }) => {
  const { page } = await newPage();
  await page.goto(baseUrl + 'note/Home%2Emd');
  await page.waitForSelector('.note-title');
  await page.evaluate(() => {
    window.__printCalls = [];
    window.print = () => {
      window.__printCalls.push(
        document.body.classList.contains('print-mode-theme') ? 'theme' :
        document.body.classList.contains('print-mode-classic') ? 'classic' : 'none'
      );
    };
  });
  assert.equal(await page.evaluate(() => Array.from(document.querySelectorAll('style'))
    .some(style => style.textContent.includes('@page') && style.textContent.includes('A4'))), true);
  await page.emulateMedia({ media: 'print' });
  const printMargins = await page.evaluate(() => {
    const layout = document.querySelector('.layout');
    const style = layout ? getComputedStyle(layout) : null;
    return {
      left: style ? parseFloat(style.paddingLeft) : 0,
      right: style ? parseFloat(style.paddingRight) : 0,
      pageRule: Array.from(document.querySelectorAll('style'))
        .some(style => style.textContent.includes('@page') && style.textContent.includes('margin: 15mm 0')),
    };
  });
  assert(printMargins.left >= 50 && printMargins.right >= 50, JSON.stringify(printMargins));
  assert.equal(printMargins.left, printMargins.right);
  assert.equal(printMargins.pageRule, true);
  await page.emulateMedia({ media: 'screen' });

  const openPrint = async () => {
    await page.click('#open-command-palette');
    await page.waitForSelector('#command-palette:not([hidden])');
    await page.fill('#command-input', 'print note');
    await page.waitForSelector('.command-option');
    await page.locator('.command-option', { hasText: 'Print note' }).click();
    await page.waitForSelector('#print-dialog:not([hidden])');
  };

  await openPrint();
  assert.equal(await page.locator('input[name="print-mode"]').count(), 2);
  assert.equal(await page.locator('input[name="print-mode"][value="classic"]').isChecked(), true);
  assert.equal(await page.locator('input[name="print-mode"][value="theme"]').count(), 1);
  await page.click('#print-cancel');
  await page.waitForSelector('#print-dialog', { state: 'hidden' });
  assert.deepEqual(await page.evaluate(() => window.__printCalls), []);

  await openPrint();
  await page.click('#print-start');
  await page.waitForSelector('#print-dialog', { state: 'hidden' });
  assert.deepEqual(await page.evaluate(() => window.__printCalls), ['classic']);
  assert.equal(await page.evaluate(() => document.body.classList.contains('print-mode-classic')), true);
  await page.evaluate(() => window.dispatchEvent(new Event('afterprint')));
  await page.waitForFunction(() => !document.body.classList.contains('print-mode-classic'));

  await openPrint();
  await page.check('input[name="print-mode"][value="theme"]');
  await page.click('#print-start');
  await page.waitForSelector('#print-dialog', { state: 'hidden' });
  assert.deepEqual(await page.evaluate(() => window.__printCalls), ['classic', 'theme']);
  assert.equal(await page.evaluate(() => document.body.classList.contains('print-mode-theme')), true);
  await openPrint();
  assert.equal(await page.evaluate(() => document.body.classList.contains('print-mode-theme')), false);
  assert.equal(await page.locator('input[name="print-mode"][value="classic"]').isChecked(), true);
  await page.click('#print-cancel');

  await page.goto(baseUrl + 'graph');
  await page.waitForSelector('.note-title');
  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'print note');
  await page.waitForSelector('.command-option');
  await page.locator('.command-option', { hasText: 'Print note' }).click();
  assert.equal(await page.locator('#print-dialog').isVisible(), false);
  await page.waitForFunction(() => {
    const toast = document.getElementById('toast');
    return toast && !toast.hidden && toast.textContent.includes('Open a Markdown note before printing.');
  });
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
