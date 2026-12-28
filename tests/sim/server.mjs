// In-process Node HTTP mock backend for the real VaultLite browser assets.
// Serves the rendered shell from src/assets/page.html plus simulated API
// routes backed by an in-memory Vault. Node built-ins only; starts and stops
// inside the caller's process on 127.0.0.1:0.

import http from 'node:http';
import { readFileSync } from 'node:fs';
import { randomBytes } from 'node:crypto';
import {
  DEFAULT_BINDINGS,
  createFixtureVault,
  escapeHtml,
  isCanvasPath,
  isImagePath,
  isMarkdownPath,
  normalizeRelative,
} from './vault.mjs';
import { buildZip } from './zip.mjs';

const ASSET_ROOT = new URL('../../src/assets/', import.meta.url);
const PAGE_TEMPLATE = readFileSync(new URL('page.html', ASSET_ROOT), 'utf8');
const APP_CSS = readFileSync(new URL('app.css', ASSET_ROOT), 'utf8');
const APP_JS = readFileSync(new URL('app.js', ASSET_ROOT), 'utf8');

function mimeFor(path) {
  const name = String(path).toLowerCase();
  const ext = name.includes('.') ? name.split('.').pop() : '';
  const map = {
    html: 'text/html; charset=utf-8',
    htm: 'text/html; charset=utf-8',
    css: 'text/css; charset=utf-8',
    js: 'text/javascript; charset=utf-8',
    mjs: 'text/javascript; charset=utf-8',
    json: 'application/json; charset=utf-8',
    md: 'text/markdown; charset=utf-8',
    markdown: 'text/markdown; charset=utf-8',
    txt: 'text/plain; charset=utf-8',
    py: 'text/x-python; charset=utf-8',
    pdf: 'application/pdf',
    svg: 'image/svg+xml',
    png: 'image/png',
    jpg: 'image/jpeg',
    jpeg: 'image/jpeg',
    gif: 'image/gif',
    webp: 'image/webp',
    mp4: 'video/mp4',
    webm: 'video/webm',
    mp3: 'audio/mpeg',
    wav: 'audio/wav',
    zip: 'application/zip',
  };
  return map[ext] || 'application/octet-stream';
}

function disposition(kind, filename) {
  const safe = String(filename || 'download').replace(/["\\\r\n]/g, '_');
  return `${kind}; filename="${safe}"`;
}

function decodeRelativeSuffix(encoded) {
  let decoded;
  try {
    decoded = decodeURIComponent(encoded);
  } catch (_) {
    return null;
  }
  if (decoded.includes('\0')) return null;
  if (decoded.replace(/\\/g, '/').split('/').some(part => part === '..')) return null;
  const normalized = normalizeRelative(decoded);
  return normalized || null;
}

function readBody(req, limit = 4 * 1024 * 1024) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let size = 0;
    req.on('data', chunk => {
      size += chunk.length;
      if (size > limit) {
        const error = new Error('Request is too large');
        error.status = 413;
        reject(error);
        req.destroy();
      } else {
        chunks.push(chunk);
      }
    });
    req.on('end', () => resolve(Buffer.concat(chunks)));
    req.on('error', reject);
  });
}

function safeJson(text, fallback = null) {
  try { return JSON.parse(text); } catch (_) { return fallback; }
}

export async function startSimServer(options = {}) {
  const vault = options.vault || createFixtureVault();
  const state = {
    config: {
      vaultName: options.vaultName ?? 'SimVault',
      token: options.token ?? 'sim-token',
      readOnly: !!options.readOnly,
      allowRemoteWrite: !!options.allowRemoteWrite,
      bindings: { ...DEFAULT_BINDINGS, ...(options.bindings || {}) },
    },
    lanUrl: typeof options.lanUrl === 'string' && options.lanUrl ? options.lanUrl : null,
    startupQrShown: false,
    startupQrForbidden: !!options.startupQrForbidden,
    archiveJobs: new Map(),
    savedCommands: [],
    saves: [],
    archiveCancels: [],
  };
  const requests = [];
  let baseUrl = '';

  const configJson = () => JSON.stringify(state.config)
    .replace(/</g, '\\u003c')
    .replace(/\u2028/g, '\\u2028')
    .replace(/\u2029/g, '\\u2029');

  const renderShell = ({ title, content, currentPath = '' }) => {
    const nav = vault.navHtml(currentPath);
    const cfg = configJson();
    let html = PAGE_TEMPLATE;
    html = html.replace('__TITLE__', () => escapeHtml(title));
    html = html.replace('__CSS__', () => APP_CSS);
    html = html.replace('__NAV__', () => nav);
    html = html.replace('__CONTENT__', () => content);
    html = html.replace('__CONFIG__', () => cfg);
    html = html.replace('__JS__', () => APP_JS);
    return html;
  };

  const send = (res, status, body, headers = {}) => {
    const buffer = Buffer.isBuffer(body) ? body : Buffer.from(String(body ?? ''), 'utf8');
    res.writeHead(status, {
      'Content-Length': buffer.length,
      'Cache-Control': 'no-store',
      ...headers,
    });
    res.end(buffer);
  };
  const sendText = (res, status, body, contentType = 'text/plain; charset=utf-8', headers = {}) =>
    send(res, status, body, { 'Content-Type': contentType, ...headers });
  const sendJson = (res, status, data, headers = {}) =>
    sendText(res, status, JSON.stringify(data), 'application/json; charset=utf-8', headers);
  const sendHtml = (res, status, html, headers = {}) =>
    sendText(res, status, html, 'text/html; charset=utf-8', headers);
  const sendError = (res, status, message) => sendText(res, status, message);
  const sendApiError = (res, status, message) => sendJson(res, status, { ok: false, error: message });
  const notFound = res => sendError(res, 404, 'Not found');

  /* File management helpers (mirroring the Rust safety rails) -------------- */

  const protectedPath = relative =>
    relative.split('/').some(part => part.toLowerCase() === '.obsidian' || part.toLowerCase() === '.git');

  const payloadRelative = raw => {
    const trimmed = String(raw ?? '').trim();
    if (!trimmed) return { error: 'Path is empty' };
    if (trimmed.startsWith('/') || trimmed.includes('\\') || trimmed.replace(/\\/g, '/').split('/').some(part => part === '..')) {
      return { error: 'Path must stay inside the vault' };
    }
    const normalized = normalizeRelative(trimmed);
    if (!normalized) return { error: 'Path is empty' };
    if (protectedPath(normalized)) return { error: 'VaultLite protects .obsidian and .git directories' };
    return { path: normalized };
  };

  const validateName = raw => {
    const value = String(raw ?? '').trim();
    if (!value || value === '.' || value === '..') return { error: 'Name is empty or invalid' };
    if (value.startsWith('.') || value.endsWith('.') || value.endsWith(' ')) {
      return { error: 'Name cannot start or end with a dot or end with a space' };
    }
    if (/[\/\\<>:"|?*\u0000-\u001f\u007f]/.test(value)) return { error: 'Name contains characters that are not allowed' };
    if (value.length > 200) return { error: 'Name is too long' };
    return { name: value };
  };

  const existingPath = raw => {
    const parsed = payloadRelative(raw);
    if (parsed.error) return parsed;
    const relative = parsed.path;
    if (!vault.has(relative) && !vault.isDir(relative)) return { error: 'File or folder not found' };
    return { path: relative, isDir: vault.isDir(relative) };
  };

  const folderPath = raw => {
    const trimmed = String(raw ?? '').trim();
    if (!trimmed || trimmed === '.') return { path: '' };
    const parsed = payloadRelative(trimmed);
    if (parsed.error) return parsed;
    if (!vault.isDir(parsed.path)) return { error: 'Destination folder does not exist' };
    return { path: parsed.path };
  };

  const joinPath = (folder, name) => folder ? `${folder}/${name}` : name;

  const ensureFree = destination => {
    if (vault.has(destination) || vault.isDir(destination)) return { error: 'A file or folder with that name already exists' };
    return {};
  };

  const markdownName = name => /\.(md|markdown)$/i.test(name) ? name : `${name}.md`;

  const moveEntryData = (source, destination, isDirectory) => {
    if (source === destination) return;
    if (isDirectory) {
      const prefix = source + '/';
      for (const [path, entry] of [...vault.files.entries()]) {
        if (path === source || path.startsWith(prefix)) {
          vault.files.set(destination + path.slice(source.length), entry);
          vault.files.delete(path);
        }
      }
      for (const dir of [...vault.dirs]) {
        if (dir === source || dir.startsWith(prefix)) {
          vault.dirs.delete(dir);
          vault.dirs.add(destination + dir.slice(source.length));
        }
      }
    } else {
      const entry = vault.files.get(source);
      if (entry) {
        vault.files.set(destination, entry);
        vault.files.delete(source);
      }
    }
  };

  /* API handlers ---------------------------------------------------------- */

  const requireApi = (req, res, writable = true) => {
    if (req.method !== 'POST') {
      sendError(res, 405, 'Method not allowed');
      return false;
    }
    if (req.headers['x-vaultlite-token'] !== state.config.token) {
      sendError(res, 403, 'Invalid session token');
      return false;
    }
    if (writable && state.config.readOnly) {
      sendError(res, 403, 'Vault is read-only');
      return false;
    }
    return true;
  };

  const archiveJobJson = job => ({
    job: job.id,
    stage: 'ready',
    files_done: job.files_done,
    files_total: job.files_total,
    bytes_done: job.bytes_done,
    bytes_total: job.bytes_total,
    archive_bytes: job.archive_bytes,
    filename: job.filename,
    error: null,
  });

  const handleApi = async (req, res, pathname) => {
    if (pathname.startsWith('/api/note/')) {
      if (!requireApi(req, res, true)) return;
      const relative = decodeRelativeSuffix(pathname.slice('/api/note/'.length));
      if (!relative || !vault.has(relative) || !isMarkdownPath(relative)) return notFound(res);
      const buffer = await readBody(req, 8 * 1024 * 1024);
      const content = buffer.toString('utf8');
      const currentEtag = vault.etag(relative);
      const baseEtag = req.headers['x-vaultlite-if-match'];
      const force = String(req.headers['x-vaultlite-force'] || '').trim() === '1';
      if (!force && baseEtag && baseEtag !== currentEtag) {
        return sendJson(res, 409, {
          ok: false,
          error: 'Note changed on disk since it was opened',
          etag: currentEtag,
        }, { 'X-VaultLite-Etag': currentEtag });
      }
      vault.setFile(relative, content);
      vault.touch();
      const etag = vault.etag(relative);
      state.saves.push({ path: relative, bytes: buffer.length, at: Date.now() });
      return sendJson(res, 200, { ok: true, etag });
    }

    if (pathname === '/api/commands') {
      if (!requireApi(req, res, false)) return;
      const body = safeJson((await readBody(req)).toString('utf8'));
      if (!body || typeof body.bindings !== 'object' || body.bindings === null || Array.isArray(body.bindings)) {
        return sendApiError(res, 400, 'Missing bindings');
      }
      for (const [id, value] of Object.entries(body.bindings)) {
        if (!Object.prototype.hasOwnProperty.call(DEFAULT_BINDINGS, id)) {
          return sendApiError(res, 400, `Unknown command: ${id}`);
        }
        if (typeof value !== 'string') return sendApiError(res, 400, `Invalid shortcut for ${id}: ${String(value)}`);
      }
      state.config.bindings = { ...DEFAULT_BINDINGS, ...body.bindings };
      state.savedCommands.push({ ...body.bindings });
      return sendJson(res, 200, state.config);
    }

    if (pathname === '/api/files/create') {
      if (!requireApi(req, res, true)) return;
      const body = safeJson((await readBody(req)).toString('utf8')) || {};
      const kind = typeof body.kind === 'string' ? body.kind : 'note';
      if (kind !== 'note' && kind !== 'folder') return sendApiError(res, 400, 'Unknown entry kind');
      const folder = folderPath(body.folder ?? '');
      if (folder.error) return sendApiError(res, 400, folder.error);
      const name = validateName(body.name ?? '');
      if (name.error) return sendApiError(res, 400, name.error);
      const finalName = kind === 'folder' ? name.name : markdownName(name.name);
      const destination = joinPath(folder.path, finalName);
      const free = ensureFree(destination);
      if (free.error) return sendApiError(res, 409, free.error);
      if (kind === 'folder') {
        vault.dirs.add(destination);
      } else {
        const title = finalName.replace(/\.(md|markdown)$/i, '');
        vault.setFile(destination, typeof body.content === 'string' ? body.content : `# ${title}\n\n`);
      }
      vault.touch();
      return sendJson(res, 200, { ok: true, path: destination });
    }

    if (pathname === '/api/files/rename') {
      if (!requireApi(req, res, true)) return;
      const body = safeJson((await readBody(req)).toString('utf8')) || {};
      const source = existingPath(body.path ?? '');
      if (source.error) return sendApiError(res, /not found/.test(source.error) ? 404 : 400, source.error);
      const name = validateName(body.name ?? '');
      if (name.error) return sendApiError(res, 400, name.error);
      const parent = source.path.includes('/') ? source.path.slice(0, source.path.lastIndexOf('/')) : '';
      let finalName = name.name;
      if (!source.isDir) {
        if (isMarkdownPath(source.path)) finalName = markdownName(finalName);
        else if (!/\.[^./]+$/.test(finalName)) {
          const dot = source.path.lastIndexOf('.');
          if (dot > source.path.lastIndexOf('/')) finalName += source.path.slice(dot);
        }
      }
      const destination = joinPath(parent, finalName);
      if (destination !== source.path) {
        const free = ensureFree(destination);
        if (free.error) return sendApiError(res, 409, free.error);
        moveEntryData(source.path, destination, source.isDir);
        vault.touch();
      }
      return sendJson(res, 200, { ok: true, path: destination });
    }

    if (pathname === '/api/files/move') {
      if (!requireApi(req, res, true)) return;
      const body = safeJson((await readBody(req)).toString('utf8')) || {};
      const source = existingPath(body.path ?? '');
      if (source.error) return sendApiError(res, /not found/.test(source.error) ? 404 : 400, source.error);
      const folder = folderPath(body.folder ?? '');
      if (folder.error) return sendApiError(res, 400, folder.error);
      if (source.isDir && (folder.path === source.path || folder.path.startsWith(source.path + '/'))) {
        return sendApiError(res, 400, 'Cannot move a folder inside itself');
      }
      const destination = joinPath(folder.path, source.path.split('/').pop());
      if (destination !== source.path) {
        const free = ensureFree(destination);
        if (free.error) return sendApiError(res, 409, free.error);
        moveEntryData(source.path, destination, source.isDir);
        vault.touch();
      }
      return sendJson(res, 200, { ok: true, path: destination });
    }

    if (pathname === '/api/files/delete') {
      if (!requireApi(req, res, true)) return;
      const body = safeJson((await readBody(req)).toString('utf8')) || {};
      const source = existingPath(body.path ?? '');
      if (source.error) return sendApiError(res, /not found/.test(source.error) ? 404 : 400, source.error);
      if (source.isDir) {
        const prefix = source.path + '/';
        for (const path of [...vault.files.keys()]) {
          if (path === source.path || path.startsWith(prefix)) vault.files.delete(path);
        }
        for (const dir of [...vault.dirs]) {
          if (dir === source.path || dir.startsWith(prefix)) vault.dirs.delete(dir);
        }
      } else {
        vault.files.delete(source.path);
      }
      vault.trash.push({ path: source.path, at: Date.now() });
      vault.touch();
      return sendJson(res, 200, { ok: true, trashed: true });
    }

    if (pathname === '/api/archive') {
      if (!requireApi(req, res, true)) return;
      const body = safeJson((await readBody(req)).toString('utf8')) || {};
      const mode = typeof body.mode === 'string' ? body.mode : 'notes';
      if (!['notes', 'media', 'whole', 'whole-no-obsidian', 'custom'].includes(mode)) {
        return sendJson(res, 400, { error: 'Unknown archive mode' });
      }
      let entries;
      try {
        entries = vault.archiveEntries(body);
      } catch (error) {
        return sendJson(res, 400, { error: error.message || 'Unable to archive vault' });
      }
      const zip = buildZip(entries);
      const jobId = randomBytes(8).toString('hex');
      const totalBytes = entries.reduce((sum, entry) => sum + entry.data.length, 0);
      const targetRaw = typeof body.path === 'string' ? body.path : '';
      const targetName = targetRaw ? normalizeRelative(targetRaw).split('/').filter(Boolean).pop() : '';
      const baseName = targetName || String(state.config.vaultName || 'vault').toLowerCase().replace(/[^a-z0-9._-]+/g, '-') || 'vault';
      const filename = `${baseName}-${mode}.zip`;
      state.archiveJobs.set(jobId, {
        id: jobId,
        filename,
        zip,
        files_done: entries.length,
        files_total: entries.length,
        bytes_done: totalBytes,
        bytes_total: totalBytes,
        archive_bytes: zip.length,
        downloads: 0,
      });
      return sendJson(res, 200, { job: jobId, filename });
    }

    if (pathname === '/api/archive/status') {
      if (!requireApi(req, res, false)) return;
      const body = safeJson((await readBody(req)).toString('utf8')) || {};
      const job = state.archiveJobs.get(String(body.job || ''));
      if (!job) return sendJson(res, 404, { error: 'Archive job not found' });
      return sendJson(res, 200, archiveJobJson(job));
    }

    if (pathname === '/api/archive/download') {
      if (!requireApi(req, res, false)) return;
      const body = safeJson((await readBody(req)).toString('utf8')) || {};
      const job = state.archiveJobs.get(String(body.job || ''));
      if (!job) return sendJson(res, 404, { error: 'Archive job not found' });
      job.downloads++;
      return send(res, 200, job.zip, {
        'Content-Type': 'application/zip',
        'Content-Disposition': disposition('attachment', job.filename),
        'X-Content-Type-Options': 'nosniff',
      });
    }

    if (pathname === '/api/archive/cancel') {
      if (!requireApi(req, res, false)) return;
      const body = safeJson((await readBody(req)).toString('utf8')) || {};
      const jobId = String(body.job || '');
      if (!state.archiveJobs.has(jobId)) return sendJson(res, 404, { error: 'Archive job not found' });
      state.archiveJobs.delete(jobId);
      state.archiveCancels.push(jobId);
      return sendJson(res, 200, { ok: true });
    }

    if (pathname === '/api/startup-qr') {
      if (state.startupQrForbidden) {
        return sendError(res, 403, 'Startup QR is not available for remote clients');
      }
      if (!requireApi(req, res, false)) return;
      let show = false;
      if (!state.startupQrShown && state.lanUrl) {
        show = true;
        state.startupQrShown = true;
      }
      return sendJson(res, 200, { show });
    }
    if (pathname === '/api/open-config-folder') {
      if (!requireApi(req, res, false)) return;
      return sendJson(res, 200, { ok: true });
    }
    if (pathname === '/api/quit') {
      if (!requireApi(req, res, false)) return;
      return sendJson(res, 200, { ok: true });
    }
    return sendError(res, 404, 'Not found');
  };

  /* Request router -------------------------------------------------------- */

  const handler = async (req, res) => {
    const entry = {
      method: req.method,
      path: req.url || '/',
      started: Date.now(),
      status: null,
    };
    requests.push(entry);
    res.on('finish', () => { entry.status = res.statusCode; });
    try {
      const parsedUrl = new URL(req.url || '/', 'http://127.0.0.1');
      const pathname = parsedUrl.pathname;
      const query = parsedUrl.searchParams;

      if (pathname === '/favicon.ico') {
        res.writeHead(204);
        res.end();
        return;
      }
      if (pathname === '/assets/app.js') {
        return sendText(res, 200, APP_JS, 'text/javascript; charset=utf-8');
      }
      if (pathname === '/assets/app.css') {
        return sendText(res, 200, APP_CSS, 'text/css; charset=utf-8');
      }
      if (pathname === '/assets/page.html') {
        return sendText(res, 200, PAGE_TEMPLATE, 'text/html; charset=utf-8');
      }

      if (pathname.startsWith('/api/')) {
        await handleApi(req, res, pathname);
        return;
      }

      if (req.method !== 'GET' && req.method !== 'HEAD') {
        return sendError(res, 405, 'Method not allowed');
      }

      if (pathname === '/revision') {
        return sendJson(res, 200, { revision: vault.revision, ready: true });
      }
      if (pathname === '/network-info') {
        return sendJson(res, 200, {
          localUrl: baseUrl,
          lanUrl: state.lanUrl,
          readOnly: state.config.readOnly,
          allowRemoteWrite: state.config.allowRemoteWrite,
        });
      }
      if (pathname === '/tags-data') {
        return sendJson(res, 200, vault.tagsData());
      }
      if (pathname === '/qr.svg' || pathname === '/qr') {
        if (!state.lanUrl) return notFound(res);
        const download = query.get('download');
        if (download !== null) {
          const relative = decodeRelativeSuffix(download);
          if (!relative || !vault.has(relative)) return notFound(res);
        }
        return sendText(
          res,
          200,
          '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 21 21" shape-rendering="crispEdges" role="img" aria-label="Mock QR code"><rect width="21" height="21" fill="#fff"/><path d="M1 1h7v7H1zM13 1h7v7h-7zM1 13h7v7H1zM10 10h2v2h-2zM14 14h4v4h-4z" fill="#000"/></svg>',
          'image/svg+xml; charset=utf-8',
        );
      }
      if (pathname === '/search') {
        const queryText = query.get('q') || '';
        return sendJson(res, 200, vault.search(queryText));
      }

      if (pathname.startsWith('/raw/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/raw/'.length));
        if (!relative || !vault.has(relative) || !isMarkdownPath(relative)) return notFound(res);
        return sendText(res, 200, vault.getText(relative), 'text/plain; charset=utf-8', {
          ETag: vault.etag(relative),
        });
      }

      if (pathname.startsWith('/backlinks/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/backlinks/'.length));
        if (!relative || !vault.has(relative)) return notFound(res);
        return sendHtml(res, 200, vault.backlinksHtml(relative));
      }

      if (pathname.startsWith('/local-graph/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/local-graph/'.length));
        if (!relative || !vault.has(relative)) return notFound(res);
        const files = [...vault.files.keys()].sort();
        const nodes = files.map(path => ({ path, title: isMarkdownPath(path) ? path.split('/').pop().replace(/\.md$/i, '') : path.split('/').pop() }));
        const links = [];
        const indexByPath = new Map(files.map((path, index) => [path, index]));
        for (const path of files) {
          for (const target of vault.linksFrom(path)) {
            if (indexByPath.has(target)) links.push([indexByPath.get(path), indexByPath.get(target)]);
          }
        }
        return sendJson(res, 200, { nodes, links });
      }

      if (pathname === '/graph-data') {
        return sendJson(res, 200, vault.graphData());
      }

      if (pathname.startsWith('/canvas-data/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/canvas-data/'.length));
        if (!relative || !vault.has(relative) || !isCanvasPath(relative)) return notFound(res);
        return sendText(res, 200, vault.getData(relative).toString('utf8'), 'application/json; charset=utf-8');
      }

      if (pathname.startsWith('/fragment/')) {
        const fragment = pathname.slice('/fragment/'.length);
        if (fragment === 'graph') return sendHtml(res, 200, vault.renderGraphFragment());
        if (fragment === 'nav') return sendHtml(res, 200, vault.navHtml());
        const slash = fragment.indexOf('/');
        if (slash === -1) return notFound(res);
        const kind = fragment.slice(0, slash);
        const relative = decodeRelativeSuffix(fragment.slice(slash + 1));
        if (!relative) return notFound(res);
        if (kind === 'note') {
          if (!isMarkdownPath(relative)) return notFound(res);
          const html = vault.renderNoteFragment(relative);
          return html === null ? notFound(res) : sendHtml(res, 200, html);
        }
        if (kind === 'image') {
          const html = vault.renderImageFragment(relative);
          return html === null ? notFound(res) : sendHtml(res, 200, html);
        }
        if (kind === 'base') {
          const html = vault.renderBaseFragment(relative);
          return html === null ? notFound(res) : sendHtml(res, 200, html);
        }
        if (kind === 'canvas') {
          const html = vault.renderCanvasFragment(relative);
          return html === null ? notFound(res) : sendHtml(res, 200, html);
        }
        if (kind === 'file') {
          const html = vault.renderFileFragment(relative);
          return html === null ? notFound(res) : sendHtml(res, 200, html);
        }
        return notFound(res);
      }

      if (pathname.startsWith('/archive-download/')) {
        const jobId = pathname.slice('/archive-download/'.length);
        if (!/^[0-9a-f]+$/.test(jobId)) return notFound(res);
        const job = state.archiveJobs.get(jobId);
        if (!job) return sendError(res, 404, 'Archive job not found');
        return send(res, 200, job.zip, {
          'Content-Type': 'application/zip',
          'Content-Disposition': disposition('attachment', job.filename),
          'X-Content-Type-Options': 'nosniff',
        });
      }

      if (pathname.startsWith('/download/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/download/'.length));
        if (!relative || !vault.has(relative)) return notFound(res);
        const data = vault.getData(relative);
        return send(res, 200, data, {
          'Content-Type': mimeFor(relative),
          'Content-Disposition': disposition('attachment', relative.split('/').pop()),
        });
      }
      if (pathname.startsWith('/media/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/media/'.length));
        if (!relative || !vault.has(relative)) return notFound(res);
        const data = vault.getData(relative);
        return send(res, 200, data, {
          'Content-Type': mimeFor(relative),
          'Content-Disposition': disposition('inline', relative.split('/').pop()),
        });
      }
      if (pathname.startsWith('/asset/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/asset/'.length));
        if (!relative || !vault.has(relative) || !isImagePath(relative)) return sendError(res, 404, 'Not an image');
        return send(res, 200, vault.getData(relative), {
          'Content-Type': mimeFor(relative),
          'Cache-Control': 'no-cache',
        });
      }

      const sendShell = (title, content, currentPath) => sendHtml(res, 200, renderShell({ title, content, currentPath }));

      if (pathname === '/') {
        if (vault.has('Home.md') && isMarkdownPath('Home.md')) {
          return sendShell('Home', vault.renderNoteFragment('Home.md'), 'Home.md');
        }
        const content = `<div class="layout"><main><h1 class="note-title">Vault</h1><p class="empty">Browse folders and files from the navigator, or search above. Press Ctrl+P for commands or Ctrl+O to search.</p></main>${vault.tocAside([])}</div>`;
        return sendShell('Vault', content, '');
      }
      if (pathname === '/graph') {
        return sendShell('Graph', vault.renderGraphFragment(), '');
      }
      if (pathname.startsWith('/note/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/note/'.length));
        if (!relative || !vault.has(relative) || !isMarkdownPath(relative)) return notFound(res);
        const title = relative.split('/').pop().replace(/\.(md|markdown)$/i, '');
        return sendShell(title, vault.renderNoteFragment(relative), relative);
      }
      if (pathname.startsWith('/image/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/image/'.length));
        if (!relative || !vault.has(relative)) return notFound(res);
        if (!isImagePath(relative)) return sendError(res, 404, 'Not an image');
        return sendShell(relative.split('/').pop(), vault.renderImageFragment(relative), relative);
      }
      if (pathname.startsWith('/base/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/base/'.length));
        if (!relative || !vault.has(relative)) return notFound(res);
        return sendShell(relative.split('/').pop().replace(/\.[^.]+$/, ''), vault.renderBaseFragment(relative), relative);
      }
      if (pathname.startsWith('/canvas/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/canvas/'.length));
        if (!relative || !vault.has(relative)) return notFound(res);
        return sendShell(relative.split('/').pop().replace(/\.[^.]+$/, ''), vault.renderCanvasFragment(relative), relative);
      }
      if (pathname.startsWith('/file/')) {
        const relative = decodeRelativeSuffix(pathname.slice('/file/'.length));
        if (!relative || !vault.has(relative)) return notFound(res);
        if (isMarkdownPath(relative)) {
          const title = relative.split('/').pop().replace(/\.(md|markdown)$/i, '');
          return sendShell(title, vault.renderNoteFragment(relative), relative);
        }
        if (isCanvasPath(relative)) {
          return sendShell(relative.split('/').pop().replace(/\.[^.]+$/, ''), vault.renderCanvasFragment(relative), relative);
        }
        if (relative.toLowerCase().endsWith('.base')) {
          return sendShell(relative.split('/').pop().replace(/\.[^.]+$/, ''), vault.renderBaseFragment(relative), relative);
        }
        return sendShell(relative.split('/').pop(), vault.renderFileFragment(relative), relative);
      }

      return notFound(res);
    } catch (error) {
      if (error && error.status === 413) {
        if (!res.headersSent) sendError(res, 413, 'Request is too large');
        return;
      }
      if (!res.headersSent) {
        sendError(res, 500, `Sim server error: ${error && error.message ? error.message : error}`);
      } else {
        res.end();
      }
    }
  };

  const server = http.createServer(handler);
  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  const address = server.address();
  baseUrl = `http://127.0.0.1:${address.port}/`;

  return {
    url: baseUrl,
    port: address.port,
    server,
    vault,
    state,
    config: state.config,
    requests,
    async stop() {
      await new Promise(resolve => {
        server.close(() => resolve());
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
      });
    },
  };
}
