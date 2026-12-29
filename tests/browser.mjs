import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdir, mkdtemp, readdir, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { buildZip } from './sim/zip.mjs';

const require = createRequire(import.meta.url);
let playwright;
try {
  playwright = require('playwright');
} catch (_) {
  playwright = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
}
const { chromium } = playwright;

function resolveBinary() {
  if (process.env.VAULTLITE_BIN) return path.resolve(process.env.VAULTLITE_BIN);
  const names = process.platform === 'win32'
    ? ['vaultlite.exe', 'vaultlite']
    : ['vaultlite', 'vaultlite.exe'];
  for (const dir of ['target/debug', 'target/release']) {
    for (const name of names) {
      const candidate = path.join(dir, name);
      if (existsSync(candidate)) return path.resolve(candidate);
    }
  }
  throw new Error('VaultLite binary not found; run cargo build first');
}

const binaryPath = resolveBinary();
const watchedSources = [
  'src/main.rs',
  'src/bases.rs',
  'src/config.rs',
  'src/zip_archive.rs',
  'src/assets/page.html',
  'src/assets/app.js',
  'src/assets/app.css',
  'Cargo.toml',
  'Cargo.lock',
];
const binaryMtime = (await stat(binaryPath)).mtimeMs;
const latestSourceMtime = Math.max(
  ...(await Promise.all(watchedSources.map(async file => (await stat(path.resolve(file))).mtimeMs))),
);
if (binaryMtime < latestSourceMtime) {
  throw new Error(
    'VaultLite binary is older than the embedded assets/source; run cargo build --locked before browser tests',
  );
}

async function waitForSearchText(page, includes, excludes = []) {
  await page.waitForFunction(({ mustInclude, mustExclude }) => {
    const panel = document.getElementById('content-search-results');
    if (!panel || panel.hidden) return false;
    const text = panel.innerText;
    return mustInclude.every(value => text.includes(value)) &&
      mustExclude.every(value => !text.includes(value));
  }, { mustInclude: includes, mustExclude: excludes }, { timeout: 10000 });
}

const base = await mkdtemp(path.join(tmpdir(), 'vaultlite-browser-'));
const vault = path.join(base, 'vault');
const configDir = path.join(base, 'config');
const backupsDir = path.join(base, 'backups');
await mkdir(vault, { recursive: true });
await mkdir(path.join(vault, 'Folder'), { recursive: true });
await mkdir(path.join(vault, '.obsidian'), { recursive: true });
await mkdir(configDir, { recursive: true });
await writeFile(path.join(vault, '.obsidian', 'app.json'), '{"theme":"obsidian"}');
const homePath = path.join(vault, 'Home.md');
const targetPath = path.join(vault, 'Target.md');
await writeFile(homePath, '# Home\n\nWelcome to the **vault** with token xylophone.\n\n[[Target]]\n');
await writeFile(targetPath, '# Target\n\n## Part\n\nTarget body with [[Home]].\n\nBlock text. ^block-1\n');
await writeFile(path.join(vault, 'Other.md'), '# Other\n\nAnother note here.\n');
await writeFile(path.join(vault, 'Folder', 'Deep.md'), '# Deep\n\nNested folder note.\n');
await writeFile(path.join(vault, 'Media.md'), '# Media\n\n![[photo.png]]\n');
await writeFile(path.join(vault, 'OutlineA.md'), '# Outline A\n\nIntro.\n\n## Child A\n\nBody A.\n\n### Grandchild A\n\nDeep A.\n');
await writeFile(path.join(vault, 'OutlineB.md'), '# Outline B\n\nIntro B.\n\n## Child B\n\nBody B.\n');
await writeFile(path.join(vault, 'Tags.md'), '---\ntags: [Project, Alpha]\nstatus: active\npriority: 2\n---\n# Tags\n\nOperator phrase lives here. #inline-tag\n\n- [ ] Open task alpha\n- [x] Done task beta\n');
await writeFile(path.join(vault, 'Project.md'), '---\ntags: [project]\nstatus: done\npriority: 1\ntitle: Project One\n---\n# Project\n\nAnother operator phrase note.\n');
await writeFile(path.join(vault, 'HtmlTag.md'), '<p color=#fff>Styled #visible-tag</p>\n\n<div data-color=#abc></div>\n');
await writeFile(path.join(vault, 'Work.base'), 'filters:\n  and:\n    - file.ext == "md"\nformulas:\n  score: priority * 10\nviews:\n  - type: table\n    name: All notes\n    filters: status == "active"\n    order: [file.name, note.status, formula.score]\n    sort:\n      - property: formula.score\n        direction: DESC\n  - type: list\n    name: Grouped\n    filters: file.hasTag("project")\n    order: [file.name, note.status]\n    sort: file.name\n    groupBy: status\n');
await writeFile(path.join(vault, 'Links.canvas'), JSON.stringify({
  nodes: [
    { id: 't1', type: 'text', text: 'Canvas text', x: 0, y: 0, width: 200, height: 80 },
    { id: 'l1', type: 'link', url: 'javascript:alert(1)', x: 0, y: 100, width: 200, height: 60 },
    { id: 'l2', type: 'link', url: 'JaVaScRiPt:alert(2)', x: 0, y: 180, width: 200, height: 60 },
    { id: 'l3', type: 'link', url: 'data:text/html,<script>alert(3)</script>', x: 0, y: 260, width: 200, height: 60 },
    { id: 'l4', type: 'link', url: 'https://example.com/safe', x: 0, y: 340, width: 200, height: 60 },
  ],
  edges: [],
}));
await writeFile(path.join(vault, 'excluded.pdf'), 'PDFSENTINEL-EXCLUDED');
const scriptContent = '# greeting module\ndef greet(name):\n    """Say hello."""\n    return "Hello, " + name\n';
await writeFile(path.join(vault, 'script.py'), scriptContent);
await writeFile(path.join(vault, 'watch.mp4'), Buffer.from('fake-mp4-bytes'));
await writeFile(path.join(vault, 'unsupported.bin'), Buffer.from([0, 1, 2, 3]));
await writeFile(path.join(vault, 'doc.pdf'), Buffer.from('%PDF-1.4 fake pdf'));
await writeFile(
  path.join(vault, 'photo.png'),
  Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Wl2nG0AAAAASUVORK5CYII=', 'base64'),
);
await writeFile(
  path.join(vault, 'Nested.md'),
  '# Nested\n\n- ROOTBULLET item\n  - PARENTBULLET item\n    - TARGETBULLET item ^nested\n      - CHILDONEBULLET\n      - CHILDTWOBULLET\n    - SIBLINGSAMEBULLET\n- ROOTSIBLINGBULLET\n',
);
await writeFile(path.join(vault, 'EmbedRef.md'), 'BEFOREMARK paragraph.\n\n![[Nested#^nested]]\n\nAFTERMARK paragraph.\n');
await writeFile(path.join(vault, 'Wide.md'), '# Wide\n\n| A | B | C | D |\n| --- | --- | --- | --- |\n| 1 | 2 | 3 | 4 |\n');
await writeFile(
  path.join(vault, 'WideLong.md'),
  '# WideLong\n\n| Column one | Column two | Column three | Column four | Column five | Column six |\n| --- | --- | --- | --- | --- | --- |\n| First cell with a long descriptive phrase that needs plenty of room to stay readable | Second cell with a long descriptive phrase that needs plenty of room to stay readable | Third cell with a long descriptive phrase that needs plenty of room to stay readable | Fourth cell with a long descriptive phrase that needs plenty of room to stay readable | Fifth cell with a long descriptive phrase that needs plenty of room to stay readable | Sixth cell with a long descriptive phrase that needs plenty of room to stay readable |\n| Alpha detail | Beta detail | Gamma detail | Delta detail | Epsilon detail | Zeta detail |\n',
);
await writeFile(
  path.join(vault, 'EmbedHeading.md'),
  '# Embed Heading\n\n![[Target#Part]]\n\nOutside #embed-outside tag.\n',
);
await writeFile(
  path.join(vault, 'SearchScope.md'),
  '# Scope\n\nlinealpha linebeta\n\nblockalpha\nblockbeta\n\n# Next\n\nsectionone\n\nsectiontwo\n',
);
await writeFile(path.join(vault, 'RegexNote.md'), '# Regex\n\nOrder 2026-12-28 with Cat and foo bar.\n');
await writeFile(path.join(vault, '.Hidden.md'), '# Hidden\n\nhidden secret.\n');

const server = spawn(binaryPath, ['--vault', vault, '--port', '0', '--no-open'], {
  env: {
    ...process.env,
    VAULTLITE_COMMANDS_FILE: path.join(configDir, 'commands.conf'),
    VAULTLITE_CONFIG_DIR: configDir,
    VAULTLITE_BACKUP_DIR: backupsDir,
    VAULTLITE_WATCH_MS: '150',
  },
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverUrl = null;
let serverLog = '';
server.stdout.on('data', chunk => {
  const match = chunk.toString().match(/http:\/\/127\.0\.0\.1:\d+\//);
  if (match) serverUrl = match[0];
});
server.stderr.on('data', chunk => { serverLog += chunk.toString(); });

let browser = null;
try {
  browser = await chromium.launch({
    headless: true,
    executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH || undefined,
    args: ['--no-sandbox'],
  });
  const deadline = Date.now() + 15000;
  while (!serverUrl && Date.now() < deadline) {
    if (server.exitCode !== null || server.signalCode !== null) throw new Error('server exited early: ' + serverLog);
    await sleep(40);
  }
  if (!serverUrl) throw new Error('server did not print its URL: ' + serverLog);

  const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  await context.addInitScript(() => {
    const add = EventTarget.prototype.addEventListener;
    const remove = EventTarget.prototype.removeEventListener;
    let nextId = 1;
    const ids = new WeakMap();
    const active = new Map();
    const listenerId = listener => {
      if ((typeof listener !== 'function' && typeof listener !== 'object') || listener === null) return 0;
      if (!ids.has(listener)) ids.set(listener, nextId++);
      return ids.get(listener);
    };
    const capture = options => typeof options === 'boolean' ? options : !!(options && options.capture);
    const keyFor = (target, type, listener, options) => `${type}|${capture(options)}|${listenerId(listener)}`;
    EventTarget.prototype.addEventListener = function (type, listener, options) {
      if (this === window || this === document) {
        const signal = options && typeof options === 'object' ? options.signal : null;
        if (!(signal && signal.aborted)) {
          if (!active.has(this)) active.set(this, new Set());
          const key = keyFor(this, String(type), listener, options);
          active.get(this).add(key);
          if (signal) {
            signal.addEventListener('abort', () => {
              active.get(this)?.delete(key);
            }, { once: true });
          }
        }
      }
      return add.call(this, type, listener, options);
    };
    EventTarget.prototype.removeEventListener = function (type, listener, options) {
      if (this === window || this === document) {
        const set = active.get(this);
        if (set) set.delete(keyFor(this, String(type), listener, options));
      }
      return remove.call(this, type, listener, options);
    };
    window.__listenerBalance = () =>
      (active.get(window)?.size || 0) + (active.get(document)?.size || 0);
  });
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', error => errors.push(String(error)));

  await page.goto(serverUrl + 'note/Other%2Emd');
  await page.waitForSelector('.note-title');
  assert.equal(await page.locator('.note-title').innerText(), 'Other');
  assert(await page.locator('aside[aria-label="Table of contents"]').isVisible());
  assert(await page.locator('#show-right-sidebar').isVisible());
  const sidebarButtonSizes = await page.evaluate(() => {
    const size = node => {
      const rect = node.getBoundingClientRect();
      return { width: rect.width, height: rect.height };
    };
    const left = document.querySelector('.nav-tools .icon-button');
    const right = document.querySelector('.toc-actions .icon-button');
    return {
      left: left ? size(left) : null,
      right: right ? size(right) : null,
      rightCount: document.querySelectorAll('.toc-actions .icon-button').length,
    };
  });
  assert(sidebarButtonSizes.rightCount > 0, 'right sidebar action buttons missing');
  assert.deepEqual(sidebarButtonSizes.right, sidebarButtonSizes.left, 'right sidebar buttons must match left sidebar button size');
  const unnamedButtons = await page.evaluate(() => Array.from(document.querySelectorAll('button'))
    .filter(button => button.offsetParent !== null && !(button.getAttribute('aria-label') || button.title || button.textContent.trim()))
    .map(button => button.outerHTML.slice(0, 120)));
  assert.deepEqual(unnamedButtons, [], 'all visible buttons need an accessible name');
  assert.equal(await page.locator('#android-launcher-toggle').isVisible(), false);
  assert.equal(await page.locator('#vault-tree details.folder').first().evaluate(node => node.open), false);

  // Search bar stays visible; content results are off by default and toggled
  // by the search button.
  assert.equal(await page.locator('#vault-search-row').isVisible(), true);
  assert.equal(await page.locator('#vault-search-toggle').getAttribute('aria-pressed'), 'false');
  await page.fill('#vault-search', 'xylophone');
  await page.waitForFunction(() => document.getElementById('content-search-results').hidden);
  await page.click('#vault-search-toggle');
  assert.equal(await page.locator('#vault-search-toggle').getAttribute('aria-pressed'), 'true');
  await page.waitForSelector('#content-search-results .search-result');
  const firstResult = page.locator('#content-search-results .search-result').first();
  assert((await firstResult.innerText()).includes('Home'));
  assert((await firstResult.locator('mark').count()) > 0);
  await firstResult.click();
  await page.waitForFunction(() => location.pathname.includes('Home'));
  await page.waitForFunction(() => document.querySelector('.layout > main > article')?.textContent.includes('xylophone'));
  await page.fill('#vault-search', '');
  await page.waitForFunction(() => document.getElementById('content-search-results').hidden);

  // Search operators, tags panel, and clickable inline tags.
  await page.fill('#vault-search', 'tag:#project');
  await waitForSearchText(page, ['Tags', 'Project']);
  await page.fill('#vault-search', 'file:Tags content:"operator phrase"');
  await waitForSearchText(page, ['Tags'], ['Project']);
  await page.fill('#vault-search', 'task-todo:alpha');
  await waitForSearchText(page, ['Tags']);
  await page.fill('#vault-search', '');
  await page.waitForFunction(() => document.getElementById('content-search-results').hidden);
  const tagPanelPlacement = await page.evaluate(() => {
    const panel = document.getElementById('tag-panel');
    const results = document.getElementById('content-search-results');
    const tree = document.getElementById('vault-tree');
    const toggle = document.getElementById('tags-toggle');
    return {
      hidden: panel?.hidden === true,
      inNav: !!panel?.closest('nav'),
      inAside: !!panel?.closest('.layout > aside'),
      betweenResultsAndTree: !!(results && panel && tree && results.nextElementSibling === panel && panel.nextElementSibling === tree),
      toggleInNav: !!toggle?.closest('.nav-tools'),
      togglePressed: toggle?.getAttribute('aria-pressed'),
    };
  });
  assert.deepEqual(tagPanelPlacement, {
    hidden: true,
    inNav: true,
    inAside: false,
    betweenResultsAndTree: true,
    toggleInNav: true,
    togglePressed: 'false',
  });
  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'show tags');
  await page.waitForSelector('.command-option');
  await page.locator('.command-option', { hasText: 'Show tags' }).click();
  await page.waitForSelector('#tag-panel:not([hidden])');
  assert.equal(await page.locator('#tags-toggle').getAttribute('aria-pressed'), 'true');
  await page.click('#tags-toggle');
  await page.waitForFunction(() => document.getElementById('tag-panel').hidden);
  assert.equal(await page.locator('#tags-toggle').getAttribute('aria-pressed'), 'false');
  await page.click('#tags-toggle');
  await page.waitForSelector('#tag-panel:not([hidden])');
  assert.equal(await page.locator('#tags-toggle').getAttribute('aria-pressed'), 'true');
  await page.waitForSelector('#tag-list .tag-item[data-tag="project"]');
  await page.locator('#tag-list .tag-item[data-tag="project"]').click();
  await page.waitForFunction(() => document.getElementById('vault-search').value === 'tag:#project');
  await waitForSearchText(page, ['Tags', 'Project']);

  // QR is unavailable unless LAN access is enabled.
  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'show qr');
  await page.waitForSelector('.command-option');
  await page.locator('.command-option', { hasText: 'Show LAN QR code' }).click();
  await page.waitForFunction(() => document.getElementById('toast')?.textContent.includes('LAN access is not enabled'));
  assert.equal(await page.locator('#qr-dialog').isHidden(), true);
  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'show qr code to download');
  await page.waitForSelector('.command-option');
  await page.locator('.command-option', { hasText: 'Show QR code to download' }).click();
  await page.waitForFunction(() => document.getElementById('toast')?.textContent.includes('LAN access is not enabled'));
  assert.equal(await page.locator('#qr-dialog').isHidden(), true);
  const qrStatus = await page.evaluate(async () => {
    const results = {};
    for (const path of ['/qr.svg', '/qr', '/qr.svg?download=Other.md']) {
      const response = await fetch(path);
      results[path] = { status: response.status, type: response.headers.get('content-type') || '', body: await response.text() };
    }
    return results;
  });
  assert.equal(qrStatus['/qr.svg'].status, 404);
  assert.equal(qrStatus['/qr'].status, 404);
  assert.equal(qrStatus['/qr.svg?download=Other.md'].status, 404);
  await page.fill('#vault-search', '');
  await page.waitForFunction(() => document.getElementById('content-search-results').hidden);

  // Clickable inline tags on a note update search.
  await page.goto(serverUrl + 'note/Tags%2Emd');
  await page.waitForSelector('.layout article .tag-link');
  const inlineTag = page.locator('.layout article .tag-link', { hasText: '#inline-tag' }).first();
  await inlineTag.click();
  await page.waitForFunction(() => document.getElementById('vault-search').value === 'tag:#inline-tag');
  await page.waitForSelector('#content-search-results .search-result');
  await page.fill('#vault-search', '');
  await page.waitForFunction(() => document.getElementById('content-search-results').hidden);

  // Embedded heading fragments are not tags; outside tags still work.
  const tagData = await page.evaluate(async () => (await fetch('/tags-data')).json());
  assert(!tagData.tags.some(item => item.tag === 'part'), 'embedded heading fragment became a tag');
  assert(!tagData.tags.some(item => item.tag === 'fff' || item.tag === 'abc'), 'HTML attributes became tags');
  assert(tagData.tags.some(item => item.tag === 'visible-tag'));
  assert(tagData.tags.some(item => item.tag === 'embed-outside'));
  await page.goto(serverUrl + 'note/EmbedHeading%2Emd');
  await page.waitForSelector('.note-embed-title');
  assert.equal(await page.locator('.note-embed-title .tag-link').count(), 0);

  // New Obsidian search operators and regular expressions.
  await page.fill('#vault-search', 'line:(linealpha linebeta)');
  await waitForSearchText(page, ['SearchScope']);
  await page.fill('#vault-search', 'block:(blockalpha blockbeta)');
  await waitForSearchText(page, ['SearchScope']);
  await page.fill('#vault-search', 'section:(sectionone sectiontwo)');
  await waitForSearchText(page, ['SearchScope']);
  await page.fill('#vault-search', '/2026-\\d{2}-\\d{2}/');
  await waitForSearchText(page, ['RegexNote']);
  await page.fill('#vault-search', '');
  await page.waitForFunction(() => document.getElementById('content-search-results').hidden);

  // Left-sidebar text search button toggles content results, not the search box.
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
  await page.waitForFunction(() => document.getElementById('content-search-results').hidden);

  // Quick switcher popup (Ctrl+O) navigates by fuzzy path/file name.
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
  assert((await page.evaluate(() => decodeURIComponent(location.pathname))).includes('/note/Folder/Deep.md'));

  // Text search inside the quick-switcher view.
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

  // Settings modal: theme selection, hidden files toggle, shortcut editor link.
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
  await page.check('#settings-show-hidden');
  await page.waitForSelector('body.show-hidden');
  assert.equal(await hiddenFolder.isVisible(), true);
  assert.equal(await hiddenFile.isVisible(), true);
  await page.uncheck('#settings-show-hidden');
  assert.equal(await hiddenFolder.isVisible(), false);
  await page.click('#settings-shortcuts');
  await page.waitForSelector('#shortcuts-dialog:not([hidden])');
  await page.click('#shortcuts-close');
  await page.waitForSelector('#shortcuts-dialog', { state: 'hidden' });
  assert(await page.locator('#settings-dialog').isVisible());
  await page.click('#settings-done');
  await page.waitForSelector('#settings-dialog', { state: 'hidden' });

  // Print note command opens A4 classic/theme options before printing.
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
  await page.evaluate(() => {
    window.__printCalls = 0;
    window.__printModes = [];
    window.print = () => {
      window.__printCalls += 1;
      window.__printModes.push(document.body.classList.contains('print-mode-theme') ? 'theme' : 'classic');
    };
  });
  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'print note');
  await page.waitForSelector('.command-option');
  await page.locator('.command-option', { hasText: 'Print note' }).click();
  await page.waitForSelector('#print-dialog:not([hidden])');
  assert.equal(await page.locator('input[name="print-mode"]').count(), 2);
  assert.equal(await page.locator('input[name="print-mode"][value="classic"]').isChecked(), true);
  await page.click('#print-start');
  await page.waitForFunction(() => document.getElementById('print-dialog').hidden);
  assert.deepEqual(await page.evaluate(() => ({ calls: window.__printCalls, modes: window.__printModes })), { calls: 1, modes: ['classic'] });
  assert(await page.evaluate(() => document.body.classList.contains('print-mode-classic')));
  await page.evaluate(() => window.dispatchEvent(new Event('afterprint')));
  await page.waitForFunction(() => !document.body.classList.contains('print-mode-classic'));
  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'print note');
  await page.waitForSelector('.command-option');
  await page.locator('.command-option', { hasText: 'Print note' }).click();
  await page.waitForSelector('#print-dialog:not([hidden])');
  await page.check('input[name="print-mode"][value="theme"]');
  await page.click('#print-start');
  assert.deepEqual(await page.evaluate(() => ({ calls: window.__printCalls, modes: window.__printModes })), { calls: 2, modes: ['classic', 'theme'] });
  assert(await page.evaluate(() => document.body.classList.contains('print-mode-theme')));
  await page.evaluate(() => window.dispatchEvent(new Event('afterprint')));

  // Bases views, filters, formulas, sorting, and view links.
  await page.goto(serverUrl + 'base/Work%2Ebase');
  await page.waitForSelector('.base-table');
  assert((await page.locator('.base-view').innerText()).includes('Tags'));
  assert(!(await page.locator('.base-view').innerText()).includes('Project One'));
  await page.click('.base-views a[href*="view=1"]');
  await page.waitForFunction(() => location.search.includes('view=1'));
  await page.waitForSelector('.base-list');
  assert((await page.locator('.base-view').innerText()).includes('Project'));
  assert((await page.locator('.base-view').innerText()).includes('Grouped'));

  // Canvas link safety and malformed hash navigation.
  await page.goto(serverUrl + 'canvas/Links%2Ecanvas');
  await page.waitForSelector('.canvas-link');
  const linkState = await page.evaluate(() => Array.from(document.querySelectorAll('.canvas-link')).map(node => ({
    href: node.getAttribute('href'),
    text: node.textContent,
  })));
  assert.equal(linkState.length, 4);
  assert.equal(linkState[0].href, null);
  assert.equal(linkState[1].href, null);
  assert.equal(linkState[2].href, null);
  assert(linkState[3].href.startsWith('https://example.com/safe'));
  assert(linkState[0].text.includes('javascript:alert(1)'));
  await page.waitForTimeout(120);
  const zoomBefore = await page.locator('.canvas-board').evaluate(node => node.style.transform);
  await page.evaluate(() => {
    const viewport = document.querySelector('.canvas-viewport');
    const rect = viewport.getBoundingClientRect();
    viewport.dispatchEvent(new WheelEvent('wheel', {
      deltaY: -120,
      ctrlKey: true,
      clientX: rect.left + rect.width / 2,
      clientY: rect.top + rect.height / 2,
      bubbles: true,
      cancelable: true,
    }));
  });
  await page.waitForFunction(before => document.querySelector('.canvas-board')?.style.transform !== before, zoomBefore);
  const zoomAfter = await page.locator('.canvas-board').evaluate(node => node.style.transform);
  assert.notEqual(zoomAfter, zoomBefore);
  assert((await page.locator('.canvas-toolbar').innerText()).includes('%'));
  await page.goto(serverUrl + 'note/Tags%2Emd#%E0%A4%A');
  await page.waitForSelector('.note-title');
  assert.equal(await page.locator('.note-title').innerText(), 'Tags');

  // File management via commands and context menu: create, rename, delete to trash.
  const runPromptDialogs = async (answers, action) => {
    const queue = [...answers];
    const handler = async dialog => {
      if (dialog.type() === 'prompt') {
        await dialog.accept(queue.shift() ?? '');
      } else {
        await dialog.accept();
      }
    };
    page.on('dialog', handler);
    try {
      await action();
    } finally {
      page.off('dialog', handler);
    }
  };
  await page.goto(serverUrl + 'note/Other%2Emd');
  await page.waitForSelector('.note-title');
  await runPromptDialogs(['', 'BrowserNote'], async () => {
    await page.click('[data-command="create-note"]');
    await page.waitForSelector('#vault-tree a.file[href*="BrowserNote"]');
  });
  await page.waitForFunction(() => location.pathname.includes('BrowserNote'));
  assert((await readFile(path.join(vault, 'BrowserNote.md'), 'utf8')).startsWith('# BrowserNote'));
  const createdLink = page.locator('#vault-tree a.file', { hasText: 'BrowserNote' }).first();
  await createdLink.click({ button: 'right' });
  await page.waitForSelector('#tree-menu:not([hidden])');
  await runPromptDialogs(['BrowserRenamed'], async () => {
    await page.locator('#tree-menu button', { hasText: 'Rename' }).click();
    await page.waitForSelector('#vault-tree a.file[href*="BrowserRenamed"]');
  });
  await page.waitForFunction(() => location.pathname.includes('BrowserRenamed'));
  assert(existsSync(path.join(vault, 'BrowserRenamed.md')));
  assert(!existsSync(path.join(vault, 'BrowserNote.md')));
  const renamedLink = page.locator('#vault-tree a.file', { hasText: 'BrowserRenamed' }).first();
  await renamedLink.click({ button: 'right' });
  await page.waitForSelector('#tree-menu:not([hidden])');
  await runPromptDialogs([], async () => {
    await page.locator('#tree-menu button', { hasText: 'Delete' }).click();
    await page.waitForFunction(() => !document.querySelector('#vault-tree a.file[href*="BrowserRenamed"]'));
  });
  assert(!existsSync(path.join(vault, 'BrowserRenamed.md')));
  assert(existsSync(path.join(configDir, 'trash')));
  await page.waitForFunction(() => location.pathname === '/');
  await page.goto(serverUrl + 'note/Home%2Emd');
  await page.waitForSelector('.note-title');

  // Edit mode: formatting toolbar, atomic save, and conflict confirmation.
  await page.click('[data-edit-mode-toggle]');
  await page.waitForSelector('#note-editor-textarea');
  await page.evaluate(() => {
    const textarea = document.getElementById('note-editor-textarea');
    textarea.focus();
    textarea.setSelectionRange(0, 0);
  });
  await page.click('.note-editor-format[title^="Heading"]');
  assert((await page.inputValue('#note-editor-textarea')).startsWith('## '));
  await page.fill('#note-editor-textarea', '# Saved title\n\nSaved body with [[Target]].\n');
  await writeFile(homePath, '# External\n\nExternal change.\n');
  const conflictDialog = page.waitForEvent('dialog').then(async dialog => {
    assert.equal(dialog.type(), 'confirm');
    await dialog.accept();
  });
  await page.click('.note-editor-button.primary');
  await conflictDialog;
  await page.waitForSelector('#note-editor', { state: 'detached' });
  await page.waitForFunction(() => document.querySelector('.layout > main > article')?.textContent.includes('Saved body'));
  assert((await readFile(homePath, 'utf8')).includes('Saved body with [[Target]].'));

  // Ctrl+S works when focus leaves the textarea.
  await page.click('[data-edit-mode-toggle]');
  await page.waitForSelector('#note-editor-textarea');
  await page.fill('#note-editor-textarea', '# Shortcut save\n\nSaved with Ctrl+S.\n');
  await page.locator('.note-editor-status').click();
  await page.keyboard.press('Control+s');
  await page.waitForSelector('#note-editor', { state: 'detached' });
  assert((await readFile(homePath, 'utf8')).includes('Saved with Ctrl+S.'));

  // Unsaved edits guard in-page navigation.
  await page.click('[data-edit-mode-toggle]');
  await page.waitForSelector('#note-editor-textarea');
  await page.fill('#note-editor-textarea', '# Unsaved\n');
  page.once('dialog', dialog => dialog.dismiss());
  await page.locator('#vault-tree a.file[href*="Other"]').click();
  await sleep(150);
  assert(await page.locator('#note-editor-textarea').isVisible(), 'dismissed navigation guard should keep editor open');
  assert((await page.evaluate(() => location.pathname)).includes('Home'));
  const acceptDialog = page.waitForEvent('dialog').then(dialog => dialog.accept());
  await page.locator('#vault-tree a.file[href*="Other"]').click();
  await acceptDialog;
  await page.waitForSelector('#note-editor', { state: 'detached' });
  await page.waitForFunction(() => document.querySelector('.note-title')?.textContent === 'Other');

  // Block reference link and anchor exist, and external live changes refresh.
  await writeFile(targetPath, '# Target\n\nUpdated externally zzz with [[Other]].\n\nBlock text. ^block-1\n');
  await page.goto(serverUrl + 'note/Target%2Emd');
  await page.waitForFunction(() => document.querySelector('.layout > main > article')?.textContent.includes('Updated externally zzz'));
  await writeFile(targetPath, '# Target\n\nUpdated externally again with [[Other]].\n\nBlock text. ^block-1\n');
  await page.waitForFunction(() => document.querySelector('.layout > main > article')?.textContent.includes('Updated externally again'), null, { timeout: 7000 });
  await writeFile(path.join(vault, 'MadeLater.md'), '# Made later\n\nFresh file.\n');
  await page.waitForSelector('#vault-tree a.file[href*="MadeLater"]', { timeout: 7000 });

  // Graph filters and local graph depth controls.
  await page.click('#open-graph');
  await page.waitForSelector('#graph-host[data-graph-state="ready"]');
  assert.equal(await page.locator('.graph-select').count(), 2);
  await page.selectOption('.graph-select[aria-label="Filter graph by file type"]', 'notes');
  await page.click('.graph-button[title="Show only unlinked files"]');
  assert.equal(await page.locator('.graph-button[title="Show only unlinked files"]').getAttribute('aria-pressed'), 'true');
  await page.goto(serverUrl + 'note/Target%2Emd');
  await page.waitForSelector('[data-local-graph-toggle]');
  await page.click('[data-local-graph-toggle]');
  await page.waitForSelector('.local-graph-panel .local-graph-depth');
  await page.selectOption('.local-graph-depth', '2');
  await page.waitForSelector('.local-graph-body canvas');

  // Block embeds include only the target bullet and nested sub-bullets in place.
  await page.goto(serverUrl + 'note/EmbedRef%2Emd');
  await page.waitForSelector('.note-embed');
  const embedText = await page.locator('.note-embed').innerText();
  assert(embedText.includes('TARGETBULLET'));
  assert(embedText.includes('CHILDONEBULLET'));
  assert(embedText.includes('CHILDTWOBULLET'));
  assert(!embedText.includes('ROOTBULLET'));
  assert(!embedText.includes('PARENTBULLET'));
  assert(!embedText.includes('SIBLINGSAMEBULLET'));
  const articleText = await page.locator('.layout article').innerText();
  assert(articleText.indexOf('BEFOREMARK') < articleText.indexOf('TARGETBULLET'));
  assert(articleText.indexOf('TARGETBULLET') < articleText.indexOf('AFTERMARK'));
  await page.goto(serverUrl + 'note/Wide%2Emd');
  await page.waitForSelector('article .table-scroll table.wide-table');
  const tableLayout = await page.evaluate(() => {
    const table = document.querySelector('article table.wide-table');
    const scroll = document.querySelector('article .table-scroll');
    const article = document.querySelector('article');
    return {
      display: getComputedStyle(table).display,
      tableWidth: table.getBoundingClientRect().width,
      containerWidth: scroll.getBoundingClientRect().width,
      articleWidth: article.getBoundingClientRect().width,
      overflowX: getComputedStyle(scroll).overflowX,
    };
  });
  assert.equal(tableLayout.display, 'table');
  assert.equal(tableLayout.overflowX, 'auto');
  assert(tableLayout.tableWidth >= tableLayout.containerWidth - 2, JSON.stringify(tableLayout));
  assert(tableLayout.containerWidth >= tableLayout.articleWidth - 2, JSON.stringify(tableLayout));
  const widthWithBoth = tableLayout.containerWidth;
  await page.click('#show-right-sidebar');
  await page.waitForFunction(() => document.documentElement.dataset.rightHidden === 'true');
  const widthWithoutRight = await page.locator('article .table-scroll').evaluate(node => node.getBoundingClientRect().width);
  assert(widthWithoutRight > widthWithBoth + 10, `expected wider table without right sidebar: ${widthWithBoth} -> ${widthWithoutRight}`);
  await page.click('#show-right-sidebar');
  await page.waitForFunction(() => document.documentElement.dataset.rightHidden === 'false');
  const navToggle = page.locator('.nav-top [data-command="toggle-left-sidebar"]');
  await navToggle.click();
  await page.waitForFunction(() => document.documentElement.dataset.navHidden === 'true');
  const widthWithoutLeft = await page.locator('article .table-scroll').evaluate(node => node.getBoundingClientRect().width);
  assert(widthWithoutLeft > widthWithBoth + 10, `expected wider table without left sidebar: ${widthWithBoth} -> ${widthWithoutLeft}`);
  await page.click('#show-sidebar');
  await page.waitForFunction(() => document.documentElement.dataset.navHidden === 'false');
  await page.goto(serverUrl + 'note/WideLong%2Emd');
  await page.waitForSelector('article .table-scroll table.wide-table');
  const wideScroll = await page.evaluate(() => {
    const scroll = document.querySelector('article .table-scroll');
    const table = scroll.querySelector('table');
    const style = getComputedStyle(scroll);
    return {
      scrollWidth: scroll.scrollWidth,
      clientWidth: scroll.clientWidth,
      tableWidth: table.getBoundingClientRect().width,
      webkitScrollbar: !!document.querySelector('.table-scroll') && style.overflowX === 'auto',
    };
  });
  assert(wideScroll.scrollWidth > wideScroll.clientWidth + 10, JSON.stringify(wideScroll));
  assert(wideScroll.tableWidth > wideScroll.clientWidth, JSON.stringify(wideScroll));

  // Images inside notes open the VaultLite image viewer.
  await page.goto(serverUrl + 'note/Media%2Emd');
  await page.waitForSelector('article .vault-image');
  const imageAlignment = await page.evaluate(() => {
    const link = document.querySelector('article > .vault-image-link');
    const article = document.querySelector('article');
    if (!link || !article) return null;
    const linkRect = link.getBoundingClientRect();
    const articleRect = article.getBoundingClientRect();
    return {
      directChild: link.parentElement === article,
      leftGap: linkRect.left - articleRect.left,
      rightGap: articleRect.right - linkRect.right,
      width: linkRect.width,
    };
  });
  assert(imageAlignment && imageAlignment.directChild, 'embedded image should be a direct article child');
  assert(Math.abs(imageAlignment.leftGap - imageAlignment.rightGap) < 4, JSON.stringify(imageAlignment));
  assert(imageAlignment.width < 760);
  await page.locator('article .vault-image').click();
  await page.waitForFunction(() => decodeURIComponent(location.pathname).includes('/image/photo.png'));
  await page.waitForSelector('.file-preview img');

  // Image view hydrates backlinks and puts actions below the image.
  await page.goto(serverUrl + 'image/photo%2Epng');
  await page.waitForFunction(() => document.getElementById('backlinks')?.textContent.includes('Media'));
  const viewerLayout = await page.evaluate(() => {
    const img = document.querySelector('.file-preview img');
    const details = document.querySelector('.file-details');
    const imageBox = img.getBoundingClientRect();
    const detailsBox = details.getBoundingClientRect();
    return { imageBottom: imageBox.bottom, detailsTop: detailsBox.top };
  });
  assert(viewerLayout.detailsTop >= viewerLayout.imageBottom - 1, JSON.stringify(viewerLayout));
  assert.equal(await page.locator('.file-details .file-actions a', { hasText: 'Download' }).count(), 1);
  assert.equal(await page.locator('.file-details .file-actions a', { hasText: 'View in browser' }).count(), 1);
  assert.equal(await page.locator('.file-details .file-actions [data-copy-download-link]').count(), 1);
  assert.equal(await page.locator('.file-details .file-actions [data-download-qr]').count(), 1);
  await page.evaluate(() => {
    window.__copied = null;
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: async text => { window.__copied = text; } },
    });
  });
  await page.locator('.file-details [data-copy-download-link]').click();
  await page.waitForFunction(() => typeof window.__copied === 'string');
  assert.equal(await page.evaluate(() => window.__copied), new URL('/download/photo%2Epng', serverUrl).href);
  await page.locator('.file-details [data-download-qr]').click();
  await page.waitForFunction(() => document.getElementById('toast')?.textContent.includes('LAN access is not enabled'));
  assert.equal(await page.locator('#qr-dialog').isHidden(), true);

  // Unsupported file fallback page with Download and View in browser.
  await page.goto(serverUrl + 'file/unsupported%2Ebin');
  await page.waitForSelector('.file-fallback');
  assert((await page.locator('.file-fallback').innerText()).includes('This file cannot be displayed in VaultLite'));
  const fallbackDownload = page.locator('.file-fallback a[href*="/download/"]');
  assert((await fallbackDownload.getAttribute('href')).includes('/download/unsupported%2Ebin'));
  const fallbackView = page.locator('.file-fallback a[href*="/media/"]');
  assert((await fallbackView.getAttribute('href')).includes('/media/unsupported%2Ebin'));
  assert.equal(await fallbackView.getAttribute('target'), '_blank');
  const fallbackDownloadPromise = page.waitForEvent('download');
  await fallbackDownload.click();
  const fallbackDownloaded = await fallbackDownloadPromise;
  assert.deepEqual(await readFile(await fallbackDownloaded.path()), Buffer.from([0, 1, 2, 3]));

  // Code files render with syntax highlighting and download-current works.
  await page.goto(serverUrl + 'note/Other%2Emd');
  await page.waitForSelector('.note-title');
  await page.locator('#vault-tree a.file[href*="script"]').click();
  await page.waitForSelector('code[data-code-view] .tok-keyword');
  assert((await page.locator('code[data-code-view]').innerText()).includes('def greet(name):'));
  assert((await page.locator('.tok-comment').count()) > 0);
  assert((await page.locator('.tok-string').count()) > 0);
  assert((await page.evaluate(() => location.pathname)).includes('/file/script%2Epy'));
  const scriptDownloadPromise = page.waitForEvent('download');
  await page.click('#download-current');
  const scriptDownloaded = await scriptDownloadPromise;
  assert.equal(scriptDownloaded.suggestedFilename(), 'script.py');
  assert.equal(await readFile(await scriptDownloaded.path(), 'utf8'), scriptContent);

  // Video and PDF viewers use the media route.
  await page.goto(serverUrl + 'file/watch%2Emp4');
  await page.waitForSelector('video.media-player');
  assert.equal(await page.locator('video.media-player').getAttribute('src'), '/media/watch%2Emp4');
  await page.goto(serverUrl + 'file/doc%2Epdf');
  await page.waitForSelector('iframe.pdf-embed');
  assert.equal(await page.locator('iframe.pdf-embed').getAttribute('src'), '/media/doc%2Epdf');

  // Edit keyboard shortcuts overlay records keys, persists, and applies live.
  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'edit keyboard shortcuts');
  await page.waitForSelector('.command-option');
  await page.locator('.command-option', { hasText: 'Edit keyboard shortcuts' }).click();
  await page.waitForSelector('#shortcuts-dialog:not([hidden])');
  assert((await page.locator('#shortcuts-list .shortcut-row').count()) > 10);
  const altQ = process.platform === 'darwin' ? '⌥+Q' : 'Alt+Q';
  const primaryModifier = process.platform === 'darwin' ? '⌘' : 'Ctrl';
  const settingsShortcutInput = page.locator('.shortcut-input[data-command-id="open-settings"]');
  assert.equal(await settingsShortcutInput.inputValue(), primaryModifier + '+,');
  assert.equal(await page.locator('.shortcut-input[data-command-id="open-graph"]').inputValue(), primaryModifier + '+G');
  assert.equal(await page.locator('.shortcut-input[data-command-id="toggle-edit-mode"]').inputValue(), primaryModifier + '+E');
  assert.equal(await page.locator('.shortcut-input[data-command-id="create-note"]').inputValue(), primaryModifier + '+N');
  assert.equal(await page.locator('.shortcut-input[data-command-id="rename-current"]').inputValue(), 'F2');
  await settingsShortcutInput.click();
  await page.keyboard.press('Alt+q');
  assert.equal(await settingsShortcutInput.inputValue(), altQ);
  const copyShortcutInput = page.locator('.shortcut-input[data-command-id="copy-note"]');
  await copyShortcutInput.click();
  await page.keyboard.press('Alt+q');
  assert(await settingsShortcutInput.evaluate(node => node.classList.contains('duplicate')));
  assert(await copyShortcutInput.evaluate(node => node.classList.contains('duplicate')));
  assert(await settingsShortcutInput.evaluate(node => node.getAttribute('aria-invalid') === 'true'));
  assert.equal(await page.locator('#shortcuts-save').isDisabled(), true);
  assert((await page.locator('#shortcuts-error').innerText()).includes('Duplicate shortcuts'));
  const copyRow = page.locator('.shortcut-row', { has: page.locator('.shortcut-input[data-command-id="copy-note"]') });
  await copyRow.locator('.shortcut-clear').click();
  assert.equal(await copyShortcutInput.evaluate(node => node.classList.contains('duplicate')), false);
  assert.equal(await settingsShortcutInput.evaluate(node => node.classList.contains('duplicate')), false);
  assert.equal(await page.locator('#shortcuts-save').isEnabled(), true);
  const settingsRow = page.locator('.shortcut-row', { has: settingsShortcutInput });
  await settingsRow.locator('.shortcut-clear').click();
  assert.equal(await settingsShortcutInput.inputValue(), '');
  const searchShortcutInput = page.locator('.shortcut-input[data-command-id="open-search"]');
  await searchShortcutInput.click();
  await page.keyboard.press('Control+Shift+F');
  const expectedShortcut = process.platform === 'darwin' ? '⌘+⇧+F' : 'Ctrl+Shift+F';
  assert.equal(await searchShortcutInput.inputValue(), expectedShortcut);
  await page.click('#shortcuts-save');
  await page.waitForFunction(() => document.getElementById('shortcuts-dialog').hidden);
  const commandsConfig = await readFile(path.join(configDir, 'commands.conf'), 'utf8');
  assert(commandsConfig.includes('open-search = Ctrl+Shift+F'));
  assert(commandsConfig.includes('open-quick-switcher = Ctrl+O'));
  assert(!/open-search = Ctrl\+O(?:\s|$)/.test(commandsConfig));
  assert.equal(await page.locator('#search-hint').innerText(), expectedShortcut);
  await page.keyboard.press('Control+Shift+F');
  await page.waitForFunction(() => document.activeElement?.id === 'vault-search');
  await page.keyboard.press('Control+o');
  await page.waitForSelector('#quick-switcher:not([hidden])');
  await page.keyboard.press('Escape');
  await page.waitForSelector('#quick-switcher', { state: 'hidden' });

  // Archive vault command: custom extensions, progress, and download.
  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'archive');
  await page.waitForSelector('.command-option');
  assert((await page.locator('.command-option').first().innerText()).includes('Archive/Compress'));
  await page.locator('.command-option').first().click();
  await page.waitForSelector('#archive-dialog:not([hidden])');
  assert.equal(await page.locator('#archive-title').innerText(), 'Archive/Compress');
  assert.equal(await page.locator('input[name="archive-mode"]').count(), 5);
  assert.equal(await page.locator('input[name="archive-mode"][value="whole-no-obsidian"]').count(), 1);
  assert((await page.locator('#archive-dialog').innerText()).includes('Whole vault (without .obsidian)'));
  assert.equal(await page.locator('#archive-include-folders').count(), 1);
  assert.equal(await page.locator('#archive-exclude-folders').count(), 1);
  assert.equal(await page.locator('#archive-custom-options').isVisible(), false);
  await page.check('input[name="archive-mode"][value="custom"]');
  await page.waitForSelector('#archive-custom-options:not([hidden])');
  await page.fill('#archive-include', 'md pdf');
  await page.fill('#archive-exclude', 'pdf');
  const downloadPromise = page.waitForEvent('download', { timeout: 15000 });
  await page.click('#archive-start');
  await page.waitForSelector('#archive-progress:not([hidden])');
  const download = await downloadPromise;
  await page.waitForFunction(() => document.getElementById('archive-stage')?.textContent === 'Archive downloaded');
  assert(download.suggestedFilename().endsWith('.zip'));
  const archiveBytes = await readFile(await download.path());
  assert(archiveBytes.includes(Buffer.from('Home.md')));
  assert(archiveBytes.includes(Buffer.from('Target.md')));
  assert(!archiveBytes.includes(Buffer.from('excluded.pdf')));
  assert(!archiveBytes.includes(Buffer.from('PDFSENTINEL-EXCLUDED')));
  assert(!archiveBytes.includes(Buffer.from('.obsidian/app.json')));
  await page.click('#archive-cancel');
  await page.waitForFunction(() => document.getElementById('archive-dialog').hidden);

  // Whole vault without .obsidian keeps other hidden files but skips .obsidian.
  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'archive');
  await page.waitForSelector('.command-option');
  await page.locator('.command-option').first().click();
  await page.waitForSelector('#archive-dialog:not([hidden])');
  await page.check('input[name="archive-mode"][value="whole-no-obsidian"]');
  const noObsidianDownloadPromise = page.waitForEvent('download', { timeout: 15000 });
  await page.click('#archive-start');
  const noObsidianDownload = await noObsidianDownloadPromise;
  await page.waitForFunction(() => document.getElementById('archive-stage')?.textContent === 'Archive downloaded');
  const noObsidianBytes = await readFile(await noObsidianDownload.path());
  assert(noObsidianBytes.includes(Buffer.from('Home.md')));
  assert(noObsidianBytes.includes(Buffer.from('.Hidden.md')));
  assert(!noObsidianBytes.includes(Buffer.from('.obsidian/app.json')));
  await page.click('#archive-cancel');
  await page.waitForFunction(() => document.getElementById('archive-dialog').hidden);

  // Folder/file context menu download and archive actions.
  await page.goto(serverUrl + 'note/Other%2Emd');
  await page.waitForSelector('.note-title');
  const otherLink = page.locator('#vault-tree a.file', { hasText: 'Other' }).first();
  await otherLink.click({ button: 'right' });
  await page.waitForSelector('#tree-menu:not([hidden])');
  assert((await page.locator('#tree-menu').innerText()).includes('Download'));
  assert((await page.locator('#tree-menu').innerText()).includes('Archive and download'));
  const contextDownloadPromise = page.waitForEvent('download');
  await page.locator('#tree-menu button', { hasText: /^Download$/ }).click();
  const contextDownload = await contextDownloadPromise;
  assert.equal(contextDownload.suggestedFilename(), 'Other.md');
  const folderSummary = page.locator('#vault-tree details.folder[data-relative-path="Folder"] > summary').first();
  await folderSummary.click({ button: 'right' });
  await page.waitForSelector('#tree-menu:not([hidden])');
  assert(!(await page.locator('#tree-menu').innerText()).split('\n').includes('Download'));
  assert((await page.locator('#tree-menu').innerText()).includes('Archive and download'));
  const folderArchivePromise = page.waitForEvent('download', { timeout: 15000 });
  await page.locator('#tree-menu button', { hasText: 'Archive and download' }).click();
  await page.waitForSelector('#archive-dialog:not([hidden])');
  assert((await page.locator('#archive-target').innerText()).includes('Folder'));
  const folderArchive = await folderArchivePromise;
  await page.waitForFunction(() => document.getElementById('archive-stage')?.textContent === 'Archive downloaded');
  const folderZip = await readFile(await folderArchive.path());
  assert(folderZip.includes(Buffer.from('Folder/Deep.md')));
  assert(!folderZip.includes(Buffer.from('Home.md')));
  await page.click('#archive-cancel');
  await page.waitForFunction(() => document.getElementById('archive-dialog').hidden);

  // Archive selected command uses the quick-switcher path picker.
  await page.click('#open-command-palette');
  await page.waitForSelector('#command-palette:not([hidden])');
  await page.fill('#command-input', 'selected file or folder');
  await page.waitForSelector('.command-option');
  await page.locator('.command-option', { hasText: 'Archive/Compress selected file or folder' }).click();
  await page.waitForSelector('#quick-switcher:not([hidden]) .quick-switcher-dialog.is-picker');
  await page.fill('#quick-switcher-input', 'Deep');
  await page.waitForSelector('#quick-switcher .quick-switcher-option');
  const pickerArchivePromise = page.waitForEvent('download', { timeout: 15000 });
  await page.keyboard.press('Enter');
  await page.waitForSelector('#archive-dialog:not([hidden])');
  assert((await page.locator('#archive-target').innerText()).includes('Folder/Deep.md'));
  const pickerArchive = await pickerArchivePromise;
  await page.waitForFunction(() => document.getElementById('archive-stage')?.textContent === 'Archive downloaded');
  const pickerZip = await readFile(await pickerArchive.path());
  assert(pickerZip.includes(Buffer.from('Folder/Deep.md')));
  await page.click('#archive-cancel');
  await page.waitForFunction(() => document.getElementById('archive-dialog').hidden);

  // TOC arrows work from clicks on the SVG child and fragment navigation does not leak listeners.
  await page.goto(serverUrl + 'note/OutlineA%2Emd');
  await page.waitForSelector('.toc-entry[data-id="outline-a"] [data-toc-toggle]');
  const tocToggle = page.locator('.toc-entry[data-id="outline-a"] [data-toc-toggle]');
  assert.equal(await tocToggle.getAttribute('aria-expanded'), 'true');
  await tocToggle.locator('use').dispatchEvent('click');
  await page.waitForFunction(() => document.querySelector('.toc-entry[data-id="child-a"]')?.classList.contains('toc-hidden'));
  assert.equal(await tocToggle.getAttribute('aria-expanded'), 'false');
  await tocToggle.locator('use').dispatchEvent('click');
  await page.waitForFunction(() => !document.querySelector('.toc-entry[data-id="child-a"]')?.classList.contains('toc-hidden'));
  assert.equal(await tocToggle.getAttribute('aria-expanded'), 'true');
  const navigateTo = async (label, title) => {
    await page.locator(`#vault-tree a.file[href*="${label}"]`).click();
    await page.waitForFunction(expected => document.querySelector('.note-title')?.textContent === expected, title);
  };
  await navigateTo('OutlineB', 'OutlineB');
  await navigateTo('OutlineA', 'OutlineA');
  const listenerBalance = await page.evaluate(() => window.__listenerBalance());
  for (let round = 0; round < 4; round++) {
    await navigateTo('OutlineB', 'OutlineB');
    await navigateTo('OutlineA', 'OutlineA');
  }
  assert.equal(await page.evaluate(() => window.__listenerBalance()), listenerBalance, 'TOC navigation leaked window/document listeners');

  // Android-only vault selector button and command require the WebView bridge.
  const androidContext = await browser.newContext({ viewport: { width: 390, height: 844 } });
  await androidContext.addInitScript(() => {
    window.__androidToggles = 0;
    window.vaultliteAndroid = {
      toggleLauncher() { window.__androidToggles += 1; }
    };
  });
  const androidPage = await androidContext.newPage();
  androidPage.on('pageerror', error => errors.push(String(error)));
  await androidPage.goto(serverUrl + 'note/Home%2Emd');
  await androidPage.waitForSelector('#android-launcher-toggle:not([hidden])', { state: 'attached' });
  assert.equal(await androidPage.locator('#android-launcher-toggle').evaluate(node => !!node.closest('nav')), true);
  assert.equal(await androidPage.locator('#android-launcher-toggle').isVisible(), false);
  await androidPage.click('#show-sidebar');
  await androidPage.waitForSelector('body.nav-drawer-open');
  await androidPage.locator('#android-launcher-toggle').waitFor({ state: 'visible' });
  assert(await androidPage.locator('#android-launcher-toggle').isVisible());
  await androidPage.click('#android-launcher-toggle');
  assert.equal(await androidPage.evaluate(() => window.__androidToggles), 1);
  await androidPage.mouse.click(380, 400);
  await androidPage.waitForFunction(() => !document.body.classList.contains('nav-drawer-open'));
  await androidPage.click('#open-command-palette');
  await androidPage.waitForSelector('#command-palette:not([hidden])');
  await androidPage.fill('#command-input', 'vault selector');
  await androidPage.waitForSelector('.command-option');
  assert((await androidPage.locator('.command-option').first().innerText()).includes('Show or hide vault selector'));
  await androidPage.locator('.command-option').first().click();
  await androidPage.waitForFunction(() => window.__androidToggles === 2);
  await androidContext.close();

  // Mobile drawers and backdrops.
  const mobileContext = await browser.newContext({ viewport: { width: 390, height: 844 } });
  const mobile = await mobileContext.newPage();
  mobile.on('pageerror', error => errors.push(String(error)));
  await mobile.goto(serverUrl + 'note/Home%2Emd');
  await mobile.waitForSelector('.note-title');
  assert.equal(await mobile.evaluate(() => document.documentElement.dataset.navHidden), 'true');
  assert.equal(await mobile.locator('#sidebar-smaller').isVisible(), false);
  assert.equal(await mobile.locator('#sidebar-larger').isVisible(), false);
  assert.equal(await mobile.locator('[data-toc-resize]').first().isVisible(), false);
  await mobile.click('#show-sidebar');
  await mobile.waitForSelector('body.nav-drawer-open');
  assert(await mobile.locator('#nav-backdrop').isVisible());
  await mobile.mouse.click(380, 400);
  await mobile.waitForFunction(() => !document.body.classList.contains('nav-drawer-open'));
  await mobile.click('#show-right-sidebar');
  await mobile.waitForSelector('body.toc-drawer-open');
  await mobile.mouse.click(10, 400);
  await mobile.waitForFunction(() => !document.body.classList.contains('toc-drawer-open'));
  await mobile.click('#show-sidebar');
  await mobile.waitForSelector('body.nav-drawer-open');
  await mobile.keyboard.press('Alt+x');
  await mobile.waitForSelector('body.toc-drawer-open');
  assert.equal(await mobile.evaluate(() => document.body.classList.contains('nav-drawer-open')), false);
  await mobile.mouse.click(10, 400);
  await mobile.waitForFunction(() => !document.body.classList.contains('toc-drawer-open'));
  await mobile.click('#show-sidebar');
  await mobile.waitForSelector('body.nav-drawer-open');
  assert.equal(await mobile.locator('#vault-search-toggle').getAttribute('aria-pressed'), 'false');
  await mobile.click('#vault-search-toggle');
  await mobile.fill('#vault-search', 'Shortcut');
  await mobile.waitForSelector('#content-search-results .search-result');
  await mobile.locator('#content-search-results .search-result').first().click();
  await mobile.waitForFunction(() => !document.body.classList.contains('nav-drawer-open'));
  await mobile.click('#show-right-sidebar');
  await mobile.waitForSelector('body.toc-drawer-open');
  await mobile.locator('.toc-link').first().click();
  await mobile.waitForFunction(() => !document.body.classList.contains('toc-drawer-open'));
  await mobileContext.close();

  // Blocked localStorage must not break boot.
  const blockedStorageContext = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  await blockedStorageContext.addInitScript(() => {
    Object.defineProperty(window, 'localStorage', {
      configurable: true,
      get() { throw new Error('storage blocked'); },
    });
  });
  const blockedStoragePage = await blockedStorageContext.newPage();
  blockedStoragePage.on('pageerror', error => errors.push(String(error)));
  await blockedStoragePage.goto(serverUrl + 'note/Tags%2Emd');
  await blockedStoragePage.waitForSelector('.note-title');
  assert.equal(await blockedStoragePage.locator('.note-title').innerText(), 'Tags');
  await blockedStorageContext.close();

  // Read-only mode disables editing and file tools and rejects guarded actions.
  const readOnlyServer = spawn(binaryPath, ['--vault', vault, '--port', '0', '--no-open', '--read-only'], {
    env: {
      ...process.env,
      VAULTLITE_COMMANDS_FILE: path.join(configDir, 'commands.conf'),
      VAULTLITE_CONFIG_DIR: configDir,
      VAULTLITE_BACKUP_DIR: backupsDir,
      VAULTLITE_WATCH_MS: '150',
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let readOnlyUrl = null;
  let readOnlyLog = '';
  readOnlyServer.stdout.on('data', chunk => {
    const match = chunk.toString().match(/http:\/\/127\.0\.0\.1:\d+\//);
    if (match) readOnlyUrl = match[0];
  });
  readOnlyServer.stderr.on('data', chunk => { readOnlyLog += chunk.toString(); });
  try {
    const deadline = Date.now() + 15000;
    while (!readOnlyUrl && Date.now() < deadline) {
      if (readOnlyServer.exitCode !== null || readOnlyServer.signalCode !== null) {
        throw new Error('read-only server exited early (code ' + readOnlyServer.exitCode + ', signal ' + readOnlyServer.signalCode + '): ' + readOnlyLog);
      }
      await sleep(40);
    }
    if (!readOnlyUrl) throw new Error('read-only server did not print its URL: ' + readOnlyLog);
    const readOnlyContext = await browser.newContext({ viewport: { width: 1280, height: 900 } });
    const readOnlyPage = await readOnlyContext.newPage();
    readOnlyPage.on('pageerror', error => errors.push(String(error)));
    await readOnlyPage.goto(readOnlyUrl + 'note/Tags%2Emd');
    await readOnlyPage.waitForSelector('.note-title');
    assert(await readOnlyPage.locator('#read-only-badge').isVisible());
    assert.equal(await readOnlyPage.locator('.file-manage-tool').first().isVisible(), false);
    assert(await readOnlyPage.locator('[data-edit-mode-toggle]').first().isDisabled());
    const pageConfig = await readOnlyPage.evaluate(() => window.__VAULTLITE_CONFIG__);
    assert.equal(pageConfig.readOnly, true);
    const readOnlyInfo = await readOnlyPage.evaluate(async () => {
      const response = await fetch('/network-info');
      return response.json();
    });
    assert.equal(readOnlyInfo.readOnly, true);
    await readOnlyPage.goto(readOnlyUrl + 'note/Tags%2Emd');
    await readOnlyPage.click('#open-command-palette');
    await readOnlyPage.waitForSelector('#command-palette:not([hidden])');
    await readOnlyPage.fill('#command-input', 'new note');
    await readOnlyPage.waitForSelector('.command-option');
    await readOnlyPage.locator('.command-option').first().click();
    await readOnlyPage.waitForSelector('.toast');
    assert((await readOnlyPage.locator('.toast').innerText()).includes('read-only'));
    await readOnlyContext.close();
  } finally {
    readOnlyServer.kill();
  }

  // HTTPS server mode: page loads, API save works with a matching HTTPS Origin, and LAN settings report remote-write flag.
  const httpsServer = spawn(binaryPath, [
    '--vault', vault,
    '--port', '0',
    '--no-open',
    '--https',
    '--lan',
    '--allow-remote-write',
  ], {
    env: {
      ...process.env,
      VAULTLITE_COMMANDS_FILE: path.join(configDir, 'commands.conf'),
      VAULTLITE_CONFIG_DIR: configDir,
      VAULTLITE_BACKUP_DIR: backupsDir,
      VAULTLITE_WATCH_MS: '150',
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let httpsUrl = null;
  let httpsLog = '';
  httpsServer.stdout.on('data', chunk => {
    const match = chunk.toString().match(/https:\/\/127\.0\.0\.1:\d+\//);
    if (match) httpsUrl = match[0];
  });
  httpsServer.stderr.on('data', chunk => { httpsLog += chunk.toString(); });
  try {
    const deadline = Date.now() + 15000;
    while (!httpsUrl && Date.now() < deadline) {
      if (httpsServer.exitCode !== null || httpsServer.signalCode !== null) {
        throw new Error('HTTPS server exited early: ' + httpsLog);
      }
      await sleep(40);
    }
    if (!httpsUrl) throw new Error('HTTPS server did not print its URL: ' + httpsLog);
    const httpsContext = await browser.newContext({ viewport: { width: 1280, height: 900 }, ignoreHTTPSErrors: true });
    const httpsPage = await httpsContext.newPage();
    httpsPage.on('pageerror', error => errors.push(String(error)));
    await httpsPage.goto(httpsUrl + 'note/Other%2Emd');
    await httpsPage.waitForSelector('.note-title');
    await httpsPage.waitForSelector('#qr-dialog:not([hidden])');
    const httpsInfo = await httpsPage.evaluate(async () => {
      const info = await (await fetch('/network-info')).json();
      const token = window.__VAULTLITE_CONFIG__.token;
      const response = await fetch('/api/note/Other%2Emd', {
        method: 'POST',
        headers: { 'X-VaultLite-Token': token, 'Content-Type': 'text/plain' },
        body: '# Other\n\nSaved over HTTPS.\n',
      });
      return { info, status: response.status };
    });
    assert(httpsInfo.info.localUrl.startsWith('https://127.0.0.1:'));
    assert(httpsInfo.info.lanUrl && httpsInfo.info.lanUrl.startsWith('https://'));
    assert.equal(httpsInfo.info.allowRemoteWrite, true);
    assert.equal(httpsInfo.status, 200);
    assert((await readFile(path.join(vault, 'Other.md'), 'utf8')).includes('Saved over HTTPS.'));
    assert.equal(await httpsPage.locator('#qr-title').innerText(), 'LAN QR code');
    assert.equal(await httpsPage.locator('#qr-url').innerText(), httpsInfo.info.lanUrl);
    assert((await httpsPage.locator('#qr-image').getAttribute('src')).startsWith('/qr.svg'));
    await httpsPage.click('#qr-close');
    await httpsPage.waitForFunction(() => document.getElementById('qr-dialog').hidden);
    await httpsPage.reload();
    await httpsPage.waitForSelector('.note-title');
    await httpsPage.waitForTimeout(350);
    assert.equal(await httpsPage.locator('#qr-dialog').isHidden(), true, 'startup QR must only show once');
    // Download QR command for the current note.
    await httpsPage.click('#open-command-palette');
    await httpsPage.waitForSelector('#command-palette:not([hidden])');
    await httpsPage.fill('#command-input', 'show qr code to download');
    await httpsPage.waitForSelector('.command-option');
    await httpsPage.locator('.command-option', { hasText: 'Show QR code to download' }).click();
    await httpsPage.waitForSelector('#qr-dialog:not([hidden])');
    assert.equal(await httpsPage.locator('#qr-title').innerText(), 'Download QR code');
    assert((await httpsPage.locator('#qr-image').getAttribute('src')).includes('download=Other%2Emd'));
    assert.equal(await httpsPage.locator('#qr-url').innerText(), httpsInfo.info.lanUrl.replace(/\/$/, '') + '/download/Other%2Emd');
    await httpsPage.keyboard.press('Escape');
    await httpsPage.waitForFunction(() => document.getElementById('qr-dialog').hidden);
    const qrDownloadCheck = await httpsPage.evaluate(async () => {
      const ok = await fetch('/qr.svg?download=Other%2Emd');
      const missing = await fetch('/qr.svg?download=Missing.md');
      return { okStatus: ok.status, okType: ok.headers.get('content-type') || '', okBody: await ok.text(), missingStatus: missing.status };
    });
    assert.equal(qrDownloadCheck.okStatus, 200);
    assert(qrDownloadCheck.okType.startsWith('image/svg+xml'));
    assert(qrDownloadCheck.okBody.startsWith('<svg'));
    assert.equal(qrDownloadCheck.missingStatus, 404);
    // Viewer buttons: copy download link and download QR on a file page.
    await httpsPage.goto(httpsUrl + 'file/script%2Epy');
    await httpsPage.waitForSelector('.file-details');
    await httpsPage.evaluate(() => {
      window.__copied = null;
      Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: { writeText: async text => { window.__copied = text; } },
      });
    });
    await httpsPage.locator('.file-details [data-copy-download-link]').click();
    await httpsPage.waitForFunction(() => typeof window.__copied === 'string');
    assert.equal(await httpsPage.evaluate(() => window.__copied), httpsUrl + 'download/script%2Epy');
    await httpsPage.locator('.file-details [data-download-qr]').click();
    await httpsPage.waitForSelector('#qr-dialog:not([hidden])');
    assert.equal(await httpsPage.locator('#qr-title').innerText(), 'Download QR code');
    assert((await httpsPage.locator('#qr-image').getAttribute('src')).includes('download=script%2Epy'));
    assert.equal(await httpsPage.locator('#qr-url').innerText(), httpsInfo.info.lanUrl.replace(/\/$/, '') + '/download/script%2Epy');
    await httpsPage.click('#qr-close');
    await httpsPage.waitForFunction(() => document.getElementById('qr-dialog').hidden);
    await httpsContext.close();
  } finally {
    httpsServer.kill();
  }

  // CLI ZIP archive opening: single top-level folder vault detection, read-only mode,
  // homepage resolution relative to the detected root, and temp cleanup on SIGTERM.
  const archiveTmp = path.join(base, 'archive-tmp');
  await mkdir(archiveTmp, { recursive: true });
  const archivePath = path.join(base, 'wrapped-vault.zip');
  await writeFile(archivePath, buildZip([
    { name: 'WrappedVault/.obsidian/app.json', data: '{}' },
    { name: 'WrappedVault/Home.md', data: '# Archived Home\n\nArchive marker from ZIP.\n' },
    { name: 'WrappedVault/Note.md', data: '# Archived Note\n\nNested note.\n' },
  ]));
  const archiveServer = spawn(binaryPath, [
    '--vault', archivePath,
    '--index', 'Home.md',
    '--port', '0',
    '--no-open',
  ], {
    env: {
      ...process.env,
      TMPDIR: archiveTmp,
      VAULTLITE_COMMANDS_FILE: path.join(configDir, 'commands.conf'),
      VAULTLITE_CONFIG_DIR: configDir,
      VAULTLITE_BACKUP_DIR: backupsDir,
      VAULTLITE_WATCH_MS: '150',
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let archiveUrl = null;
  let archiveLog = '';
  archiveServer.stdout.on('data', chunk => {
    const match = chunk.toString().match(/http:\/\/127\.0\.0\.1:\d+\//);
    if (match) archiveUrl = match[0];
  });
  archiveServer.stderr.on('data', chunk => { archiveLog += chunk.toString(); });
  try {
    const deadline = Date.now() + 15000;
    while (!archiveUrl && Date.now() < deadline) {
      if (archiveServer.exitCode !== null || archiveServer.signalCode !== null) {
        throw new Error('archive server exited early: ' + archiveLog);
      }
      await sleep(40);
    }
    if (!archiveUrl) throw new Error('archive server did not print its URL: ' + archiveLog);
    assert(archiveLog.includes('Obsidian vault root: WrappedVault/'), 'archive wrapper folder not detected: ' + archiveLog);
    const archiveContext = await browser.newContext({ viewport: { width: 1280, height: 900 } });
    const archivePage = await archiveContext.newPage();
    archivePage.on('pageerror', error => errors.push(String(error)));
    await archivePage.goto(archiveUrl);
    await archivePage.waitForSelector('.note-title');
    assert.equal(await archivePage.locator('.note-title').innerText(), 'Home');
    assert((await archivePage.locator('.layout article').innerText()).includes('Archive marker from ZIP.'));
    assert.equal(await archivePage.locator('#vault-tree details.folder[data-relative-path="WrappedVault"]').count(), 0);
    const archiveState = await archivePage.evaluate(async () => {
      const info = await (await fetch('/network-info')).json();
      const token = window.__VAULTLITE_CONFIG__.token;
      const save = await fetch('/api/note/Home%2Emd', {
        method: 'POST',
        headers: { 'X-VaultLite-Token': token, 'Content-Type': 'text/plain' },
        body: '# Changed\n',
      });
      return { info, saveStatus: save.status, saveBody: await save.text() };
    });
    assert.equal(archiveState.info.readOnly, true);
    assert.equal(archiveState.saveStatus, 403);
    assert(archiveState.saveBody.includes('Vault is read-only'));
    await archiveContext.close();
  } finally {
    if (archiveServer.exitCode === null && archiveServer.signalCode === null) {
      await new Promise(resolve => {
        archiveServer.once('exit', resolve);
        archiveServer.kill('SIGTERM');
        setTimeout(() => {
          archiveServer.kill('SIGKILL');
          resolve();
        }, 3000).unref?.();
      });
    }
  }
  await sleep(100);
  const archiveLeftovers = (await readdir(archiveTmp)).filter(name => name.startsWith('vaultlite-archive-'));
  assert.deepEqual(archiveLeftovers, [], 'archive temp extraction should be cleaned up on SIGTERM');
  assert(existsSync(archivePath), 'original ZIP archive must not be removed');

  assert.deepEqual(errors, [], 'no uncaught page errors');
  console.log('Browser tests passed.');
} finally {
  if (browser) await browser.close();
  server.kill();
  await sleep(150);
  await rm(base, { recursive: true, force: true });
}
