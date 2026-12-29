// In-memory simulated VaultLite vault: fixtures, lightweight HTML rendering,
// backlinks/tags, archive filtering, and an Observable-style search engine
// mirroring the Rust server's operators for frontend interaction tests.
// This is a test double, not a production renderer.

export const DEFAULT_BINDINGS = {
  'open-command-palette': 'Ctrl+P',
  'open-quick-switcher': 'Ctrl+O',
  'open-search': 'Ctrl+Shift+F',
  'open-text-search': '',
  'show-tags': '',
  'toggle-left-sidebar': 'Alt+Z',
  'toggle-right-sidebar': 'Alt+X',
  'toggle-toc-level-one': '',
  'toggle-theme': 'Alt+T',
  'collapse-folders': 'Alt+C',
  'expand-folders': 'Alt+Shift+C',
  'font-increase': 'Alt+=',
  'font-decrease': 'Alt+-',
  'reset-font-size': 'Alt+0',
  'toggle-left-wrap': 'Alt+W',
  'toggle-right-wrap': 'Alt+Shift+W',
  'choose-palette': 'Alt+P',
  'go-home': 'Alt+H',
  'open-graph': 'Ctrl+G',
  'toggle-local-graph': 'Alt+Shift+G',
  'toggle-edit-mode': 'Ctrl+E',
  'toggle-justify': '',
  'copy-note': '',
  'print-note': '',
  'open-in-obsidian': '',
  'open-settings': 'Ctrl+,',
  'archive-vault': '',
  'archive-selected': '',
  'download-current': '',
  'edit-shortcuts': '',
  'toggle-android-launcher': '',
  'show-qr': '',
  'show-download-qr': '',
  'create-note': 'Ctrl+N',
  'create-folder': '',
  'rename-current': 'F2',
  'move-current': '',
  'delete-current': '',
  'exit-app': '',
  'open-config-folder': '',
};

export function escapeHtml(value) {
  return String(value ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

// Matches app.js serverUrlPath(): encodeURIComponent plus honestly encoding the
// characters encodeURIComponent leaves alone (including dot and dash).
export function encodeVaultPath(value) {
  return encodeURIComponent(String(value)).replace(/[!'()*\-._~]/g, character =>
    '%' + character.charCodeAt(0).toString(16).toUpperCase());
}

export function normalizeRelative(raw) {
  return String(raw || '')
    .replace(/\\/g, '/')
    .replace(/^\/+/, '')
    .split('/')
    .filter(part => part && part !== '.')
    .join('/');
}

function extension(path) {
  const name = String(path).split('/').pop() || '';
  const dot = name.lastIndexOf('.');
  return dot <= 0 ? '' : name.slice(dot + 1).toLowerCase();
}

export function isMarkdownPath(path) {
  const ext = extension(path);
  return ext === 'md' || ext === 'markdown';
}

export function isImagePath(path) {
  return ['png', 'jpg', 'jpeg', 'gif', 'svg', 'webp', 'avif', 'bmp', 'ico', 'tif', 'tiff'].includes(extension(path));
}

export function isPdfPath(path) {
  return extension(path) === 'pdf';
}

export function isVideoPath(path) {
  return ['mp4', 'webm', 'mov', 'm4v', 'ogv', 'mkv'].includes(extension(path));
}

export function isAudioPath(path) {
  return ['mp3', 'wav', 'ogg', 'oga', 'm4a', 'aac', 'flac', 'opus'].includes(extension(path));
}

export function isCanvasPath(path) {
  return extension(path) === 'canvas';
}

export function isBasePath(path) {
  return extension(path) === 'base';
}

export function contentRoute(path) {
  if (isMarkdownPath(path)) return 'note';
  if (isBasePath(path)) return 'base';
  if (isCanvasPath(path)) return 'canvas';
  if (isImagePath(path)) return 'image';
  return 'file';
}

export function fileIcon(path) {
  if (isImagePath(path)) return 'i-image';
  if (isMarkdownPath(path)) return 'i-file-text';
  if (isBasePath(path)) return 'i-table';
  if (isCanvasPath(path)) return 'i-canvas';
  if (isPdfPath(path)) return 'i-file-text';
  if (isVideoPath(path)) return 'i-video';
  if (isAudioPath(path)) return 'i-audio';
  if (codeLanguage(path) !== 'text' || ['txt', 'text', 'log', 'csv', 'tsv', 'rst', 'tex', 'adoc'].includes(extension(path))) return 'i-code';
  return 'i-file';
}

export function codeLanguage(path) {
  const name = String(path).split('/').pop() || '';
  const lower = name.toLowerCase();
  if (lower === 'dockerfile') return 'dockerfile';
  if (lower === 'makefile' || lower === 'gnumakefile') return 'makefile';
  const ext = extension(path);
  const map = {
    rs: 'rust', js: 'javascript', mjs: 'javascript', cjs: 'javascript', jsx: 'javascript',
    ts: 'typescript', tsx: 'typescript', py: 'python', pyw: 'python', json: 'json',
    html: 'markup', htm: 'markup', xml: 'markup', css: 'css', scss: 'css', sh: 'bash',
    bash: 'bash', zsh: 'bash', yaml: 'yaml', yml: 'yaml', toml: 'toml', c: 'c',
    h: 'c', cpp: 'cpp', cc: 'cpp', go: 'go', rb: 'ruby', php: 'php', sql: 'sql',
    lua: 'lua', java: 'java', kt: 'java', swift: 'swift', dart: 'dart',
    txt: 'text', text: 'text', log: 'text', csv: 'text', tsv: 'text', md: 'markdown',
  };
  return map[ext] || 'text';
}

function basename(path) {
  return String(path).split('/').pop() || '';
}

function stemTitle(path) {
  return basename(path).replace(/\.(md|markdown)$/i, '');
}

function splitFrontmatter(source) {
  const text = String(source || '');
  const match = /^---\r?\n([\s\S]*?)\r?\n(?:---|\.\.\.)\s*(?:\r?\n|$)/.exec(text);
  if (!match) return { frontmatter: '', body: text, tags: [], properties: [] };
  const block = match[1];
  const tags = [];
  const properties = [];
  const lines = block.split(/\r?\n/);
  for (let index = 0; index < lines.length; index++) {
    const line = lines[index];
    const pair = /^([A-Za-z0-9_.-]+)\s*:\s*(.*)$/.exec(line);
    if (!pair) continue;
    const key = pair[1].toLowerCase();
    const raw = pair[2].trim();
    properties.push([pair[1], raw]);
    if (key === 'tags' || key === 'tag') {
      if (raw.startsWith('[') && raw.endsWith(']')) {
        for (const item of raw.slice(1, -1).split(',')) {
          const value = item.trim().replace(/^['"]|['"]$/g, '');
          if (value) tags.push(value);
        }
      } else if (raw) {
        for (const item of raw.split(/[,\s]+/)) {
          const value = item.trim().replace(/^#/, '').replace(/^['"]|['"]$/g, '');
          if (value) tags.push(value);
        }
      } else {
        while (index + 1 < lines.length && /^\s*-\s+/.test(lines[index + 1])) {
          index++;
          const value = lines[index].replace(/^\s*-\s+/, '').trim().replace(/^['"]|['"]$/g, '');
          if (value) tags.push(value);
        }
      }
    }
  }
  return { frontmatter: block, body: text.slice(match[0].length), tags, properties };
}

function inlineTags(body) {
  const tags = [];
  let fenced = false;
  for (const line of String(body).split(/\r?\n/)) {
    if (/^\s*```/.test(line)) { fenced = !fenced; continue; }
    if (fenced) continue;
    // Heading/block fragments inside wiki embeds and links are not tags.
    const scanLine = line.replace(/!?\[\[[^\]]*\]\]/g, ' ');
    const pattern = /(^|[\s([{>])#([\p{L}\p{N}_\-/]*[\p{L}_\-][\p{L}\p{N}_\-/]*)/gu;
    for (const match of scanLine.matchAll(pattern)) {
      const tag = match[2].replace(/^\/+|\/+$/g, '').toLowerCase();
      if (tag) tags.push(tag);
    }
  }
  return tags;
}

function extractTasks(body) {
  const tasks = [];
  for (const line of String(body).split(/\r?\n/)) {
    const match = /^\s*(?:[-*+]|\d+\.)\s+\[([ xX])\]\s+(.*)$/.exec(line);
    if (!match) continue;
    const text = match[2].trim();
    tasks.push({ done: match[1].toLowerCase() === 'x', text, textLower: text.toLowerCase() });
  }
  return tasks;
}

function bytesToText(entry) {
  return entry.text !== null ? entry.text : entry.data.toString('utf8');
}

function humanSize(size) {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${(size / (1024 * 1024)).toFixed(1)} MB`;
}

function indentWidth(text) {
  let width = 0;
  for (const character of String(text)) {
    if (character === ' ') width++;
    else if (character === '\t') width += 4;
    else break;
  }
  return width;
}

function stripIndentChars(text, width) {
  let removed = 0;
  let index = 0;
  while (index < text.length && removed < width) {
    if (text[index] === ' ') removed++;
    else if (text[index] === '\t') removed += 4;
    else break;
    index++;
  }
  return text.slice(index);
}

function plainInline(text) {
  return String(text || '')
    .replace(/!?\[\[([^\]|]+)(?:\|([^\]]*))?\]\]/g, (_, target, label) => label || String(target).replace(/#.*$/, ''))
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/[`*_~=]/g, '')
    .replace(/\s+/g, ' ')
    .trim();
}

function slugify(text) {
  return plainInline(text)
    .toLowerCase()
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .replace(/[^\p{L}\p{N}\s-]/gu, '')
    .trim()
    .replace(/\s+/g, '-')
    .replace(/-+/g, '-') || 'section';
}

function extractBlockSection(body, marker) {
  const lines = String(body).split(/\r?\n/);
  for (let index = 0; index < lines.length; index++) {
    if (!lines[index].includes(marker)) continue;
    const baseIndent = indentWidth(lines[index]);
    let end = index + 1;
    while (end < lines.length) {
      const line = lines[end];
      if (!line.trim()) {
        let next = end + 1;
        while (next < lines.length && !lines[next].trim()) next++;
        if (next < lines.length && indentWidth(lines[next]) > baseIndent) { end = next; continue; }
        break;
      }
      if (indentWidth(line) > baseIndent) { end++; continue; }
      break;
    }
    return lines.slice(index, end).map(line => {
      const dedented = stripIndentChars(line, baseIndent);
      return dedented.replace(marker, '').replace(/\s+$/, '');
    }).join('\n');
  }
  return null;
}

function extractHeadingSection(body, headingText) {
  const lines = String(body).split(/\r?\n/);
  let fenced = false;
  let start = -1;
  let level = 0;
  let end = lines.length;
  for (let index = 0; index < lines.length; index++) {
    const line = lines[index];
    if (/^\s*```/.test(line)) { fenced = !fenced; continue; }
    if (fenced) continue;
    const match = /^(#{1,6})\s+(.*)$/.exec(line);
    if (!match) continue;
    if (start === -1) {
      if (plainInline(match[2]).toLowerCase() === headingText.toLowerCase()) {
        start = index;
        level = match[1].length;
      }
    } else if (match[1].length <= level) {
      end = index;
      break;
    }
  }
  if (start === -1) return null;
  return lines.slice(start, end).join('\n');
}

/* Search ------------------------------------------------------------------ */

function regexLiteralScan(chars, start) {
  if (chars[start] !== '/') return null;
  let index = start + 1;
  let escaped = false;
  let inClass = false;
  while (index < chars.length) {
    const character = chars[index];
    if (escaped) { escaped = false; index++; continue; }
    if (character === '\\') { escaped = true; index++; continue; }
    if (character === '[' && !inClass) { inClass = true; index++; continue; }
    if (character === ']' && inClass) { inClass = false; index++; continue; }
    if (character === '/' && !inClass) {
      index++;
      while (index < chars.length && /[A-Za-z]/.test(chars[index])) index++;
      return index;
    }
    index++;
  }
  return null;
}

function regexLiteralParts(value) {
  const chars = [...String(value)];
  const end = regexLiteralScan(chars, 0);
  if (end === null || end !== chars.length) return null;
  let pattern = '';
  let index = 1;
  let inClass = false;
  while (index < chars.length) {
    const character = chars[index];
    if (character === '\\' && index + 1 < chars.length) {
      if (chars[index + 1] === '/') pattern += '/';
      else pattern += character + chars[index + 1];
      index += 2;
      continue;
    }
    if (character === '[' && !inClass) inClass = true;
    else if (character === ']' && inClass) inClass = false;
    else if (character === '/' && !inClass) {
      const flags = chars.slice(index + 1).join('');
      if (!pattern) return null;
      return { pattern, flags };
    }
    pattern += character;
    index++;
  }
  return null;
}

function isRegexLiteral(value) {
  const chars = [...String(value)];
  const end = regexLiteralScan(chars, 0);
  return end !== null && end === chars.length && chars.length > 2;
}

function regexForToken(value, matchCase) {
  if (!String(value).startsWith('/')) return null;
  const parts = regexLiteralParts(value);
  if (!parts) return null;
  let flags = '';
  if (!matchCase || parts.flags.includes('i')) flags += 'i';
  if (parts.flags.includes('m')) flags += 'm';
  if (parts.flags.includes('s')) flags += 's';
  try {
    return new RegExp(parts.pattern, flags);
  } catch (_) {
    return null;
  }
}

function tokenizeSearchQuery(query) {
  const chars = [...String(query)];
  const tokens = [];
  let index = 0;
  while (index < chars.length) {
    const character = chars[index];
    if (/\s/.test(character)) { index++; continue; }
    if (character === '(') { tokens.push({ kind: 'lparen' }); index++; continue; }
    if (character === ')') { tokens.push({ kind: 'rparen' }); index++; continue; }
    let negated = false;
    if (character === '-' && chars[index + 1] === '(') {
      tokens.push({ kind: 'not' });
      index++;
      continue;
    }
    if (character === '-' && index + 1 < chars.length && !/\s/.test(chars[index + 1]) && chars[index + 1] !== '(' && chars[index + 1] !== ')') {
      negated = true;
      index++;
    }
    let text = '';
    let quoted = false;
    while (index < chars.length && !/\s/.test(chars[index]) && chars[index] !== '(' && chars[index] !== ')') {
      const current = chars[index];
      if (current === '"') {
        quoted = true;
        index++;
        while (index < chars.length) {
          if (chars[index] === '\\' && index + 1 < chars.length) {
            text += chars[index + 1];
            index += 2;
          } else if (chars[index] === '"') {
            index++;
            break;
          } else {
            text += chars[index];
            index++;
          }
        }
      } else if (current === '/' && (text.length === 0 || text.endsWith(':') ||
        text.toLowerCase() === 'match-case:' || text.toLowerCase() === 'ignore-case:')) {
        const end = regexLiteralScan(chars, index);
        if (end !== null) {
          text += chars.slice(index, end).join('');
          index = end;
          continue;
        }
        text += current;
        index++;
      } else if (current === '\\' && index + 1 < chars.length) {
        text += chars[index + 1];
        index += 2;
      } else {
        text += current;
        index++;
      }
    }
    if (text) tokens.push({ kind: 'word', text, quoted, negated });
  }
  return tokens;
}

class SearchParser {
  constructor(tokens) {
    this.tokens = tokens;
    this.index = 0;
  }
  peek() { return this.tokens[this.index]; }
  next() { return this.tokens[this.index++]; }
  parseOr(depth) {
    if (depth > 32) return null;
    const first = this.parseAnd(depth + 1);
    if (!first) return null;
    const branches = [first];
    while (true) {
      const token = this.peek();
      if (token && token.kind === 'word' && !token.quoted && !token.negated &&
        (token.text.toLowerCase() === 'or' || token.text === '|')) {
        this.next();
      } else break;
      const next = this.parseAnd(depth + 1);
      if (!next) return null;
      branches.push(next);
    }
    return branches.length === 1 ? branches[0] : { type: 'or', items: branches };
  }
  parseAnd(depth) {
    if (depth > 32) return null;
    const branches = [];
    while (true) {
      const token = this.peek();
      if (!token || token.kind === 'rparen') break;
      if (token.kind === 'word' && !token.quoted && !token.negated &&
        (token.text.toLowerCase() === 'or' || token.text === '|')) break;
      if (token.kind === 'word' && !token.quoted && !token.negated && token.text.toLowerCase() === 'and') {
        this.next();
        continue;
      }
      const branch = this.parseUnary(depth + 1);
      if (!branch) return null;
      branches.push(branch);
    }
    if (!branches.length) return null;
    return branches.length === 1 ? branches[0] : { type: 'and', items: branches };
  }
  parseUnary(depth) {
    if (depth > 32) return null;
    const token = this.next();
    if (!token) return null;
    if (token.kind === 'lparen') {
      const inner = this.parseOr(depth + 1);
      if (!inner) return null;
      const close = this.next();
      if (!close || close.kind !== 'rparen') return null;
      return inner;
    }
    if (token.kind === 'rparen') return null;
    if (token.kind === 'not') {
      const inner = this.parseUnary(depth + 1);
      return inner ? { type: 'not', inner } : null;
    }
    let field = 'any';
    let value = token.text;
    let scope = null;
    const colon = value.indexOf(':');
    if (colon >= 0) {
      const prefix = value.slice(0, colon).toLowerCase();
      const rest = value.slice(colon + 1);
      const scopes = { line: 'line', block: 'block', section: 'section' };
      if (scopes[prefix]) {
        if (rest === '' && this.peek()?.kind === 'lparen') {
          this.next();
          const inner = this.parseOr(depth + 1);
          if (!inner) return null;
          const close = this.next();
          if (!close || close.kind !== 'rparen') return null;
          const term = { type: 'scoped', scope: scopes[prefix], inner: scopeTermsToContent(inner) };
          return token.negated ? { type: 'not', inner: term } : term;
        }
        if (rest === '') {
          const term = { type: 'term', field: 'any', value };
          return token.negated ? { type: 'not', inner: term } : term;
        }
        scope = scopes[prefix];
        value = rest;
      }
      const fields = {
        file: 'file', path: 'path', tag: 'tag', content: 'content',
        task: 'task', 'task-todo': 'task-todo', 'task-done': 'task-done',
      };
      if (fields[prefix]) {
        field = fields[prefix];
        value = rest;
      }
    }
    if (scope) {
      const term = { type: 'scoped', scope, inner: { type: 'term', field: 'content', value } };
      return token.negated ? { type: 'not', inner: term } : term;
    }
    if (field === 'tag' && !isRegexLiteral(value)) value = value.replace(/^#+/, '').toLowerCase();
    if (token.quoted && !value) return null;
    const term = { type: 'term', field, value };
    return token.negated ? { type: 'not', inner: term } : term;
  }
}

function scopeTermsToContent(expr) {
  if (expr.type === 'and' || expr.type === 'or') {
    return { type: expr.type, items: expr.items.map(scopeTermsToContent) };
  }
  if (expr.type === 'not') return { type: 'not', inner: scopeTermsToContent(expr.inner) };
  if (expr.type === 'scoped') return { type: 'scoped', scope: expr.scope, inner: scopeTermsToContent(expr.inner) };
  if (expr.type === 'term' && expr.field === 'any') return { ...expr, field: 'content' };
  return expr;
}

function collectSearchTerms(expr, terms) {
  if (!expr) return;
  if (expr.type === 'and' || expr.type === 'or') {
    for (const item of expr.items) collectSearchTerms(item, terms);
    return;
  }
  if (expr.type === 'not' || expr.type === 'scoped') {
    collectSearchTerms(expr.inner, terms);
    return;
  }
  if (expr.type === 'term') {
    const { field, value } = expr;
    if (!value || isRegexLiteral(value)) return;
    if (!terms.includes(value)) terms.push(value);
  }
}

export function parseSearchQuery(query) {
  const tokens = tokenizeSearchQuery(query);
  const filtered = [];
  let matchCase = false;
  let hadMode = false;
  for (const token of tokens) {
    if (token.kind === 'word' && !token.negated) {
      const lower = token.text.toLowerCase();
      if (!token.quoted && (lower === 'match-case' || lower === 'ignore-case')) {
        hadMode = true;
        matchCase = lower === 'match-case';
        continue;
      }
      const colon = lower.indexOf(':');
      if (colon >= 0) {
        const name = lower.slice(0, colon);
        if (name === 'match-case' || name === 'ignore-case') {
          const raw = token.text.slice(colon + 1);
          const truth = {
            '': true, true: true, yes: true, on: true, 1: true,
            false: false, no: false, off: false, 0: false,
          };
          const key = raw.trim().toLowerCase();
          if (Object.prototype.hasOwnProperty.call(truth, key)) {
            if (!token.quoted) {
              hadMode = true;
              matchCase = name === 'match-case' ? truth[key] : !truth[key];
              continue;
            }
          } else {
            hadMode = true;
            matchCase = name === 'match-case';
            if (raw) filtered.push({ kind: 'word', text: raw, quoted: false, negated: false });
            continue;
          }
        }
      }
    }
    filtered.push(token);
  }
  const parser = new SearchParser(filtered);
  let expr = parser.parseOr(0);
  if (parser.index < parser.tokens.length) expr = null;
  if (!expr && String(query).trim() && !hadMode) {
    expr = { type: 'term', field: 'any', value: String(query).trim() };
  }
  const terms = [];
  collectSearchTerms(expr, terms);
  return { expr, matchCase, terms };
}

function wildcardMatch(pattern, text) {
  if (!/[*?]/.test(pattern)) return text.includes(pattern);
  const source = pattern
    .replace(/[.+^${}()|[\]\\]/g, '\\$&')
    .replace(/\*/g, '.*')
    .replace(/\?/g, '.');
  return new RegExp('^' + source + '$', 's').test(text);
}

function wildcardContains(pattern, text) {
  return wildcardMatch('*' + pattern + '*', text);
}

function findTermHits(haystack, needle, limit) {
  if (!needle || limit === 0) return null;
  let first = -1;
  let count = 0;
  let from = 0;
  while (count < limit) {
    const found = haystack.indexOf(needle, from);
    if (found === -1) break;
    if (first === -1) first = found;
    count++;
    from = found + Math.max(1, needle.length);
  }
  return first === -1 ? null : { first, count };
}

function findRegexHits(regex, haystack, limit) {
  if (limit === 0) return null;
  const flags = regex.flags.includes('g') ? regex.flags : regex.flags + 'g';
  const global = new RegExp(regex.source, flags);
  let first = -1;
  let count = 0;
  let match;
  while (count < limit && (match = global.exec(haystack))) {
    if (first === -1) first = match.index;
    count++;
    if (match[0].length === 0) global.lastIndex++;
  }
  return first === -1 ? null : { first, count };
}

function lineEntries(body) {
  const lines = [];
  let offset = 0;
  while (offset < body.length) {
    const newline = body.indexOf('\n', offset);
    const end = newline === -1 ? body.length : newline + 1;
    const raw = body.slice(offset, end);
    lines.push({ offset, raw, content: raw.replace(/\r?\n$/, '') });
    offset = end;
  }
  return lines;
}

function isHeadingLine(line) {
  return /^\s{0,3}#{1,6}(?:\s|$)/.test(line);
}

function isListItemLine(line) {
  return /^\s*(?:[-*+]|\d+\.)\s+/.test(line);
}

function scopeChunks(body, scope) {
  const lines = lineEntries(body);
  if (scope === 'line') {
    return lines
      .filter(line => line.content.trim())
      .map(line => ({ offset: line.offset, text: line.content.replace(/\s+$/, '') }));
  }
  if (scope === 'section') {
    const chunks = [];
    const boundaries = [];
    let fenced = false;
    for (const line of lines) {
      if (/^\s*```/.test(line.content)) { fenced = !fenced; continue; }
      if (!fenced && isHeadingLine(line.content)) boundaries.push(line.offset);
    }
    let start = 0;
    for (const boundary of [...boundaries, body.length]) {
      if (boundary > start) {
        const slice = body.slice(start, boundary).trimEnd();
        if (slice.trim()) chunks.push({ offset: start, text: slice });
      }
      start = boundary;
    }
    return chunks;
  }
  // block: paragraphs and list items (including nested children)
  const chunks = [];
  let index = 0;
  while (index < lines.length) {
    const line = lines[index];
    if (!line.content.trim() || isHeadingLine(line.content) || isListItemLine(line.content)) {
      index++;
      continue;
    }
    const start = line.offset;
    let end = index + 1;
    while (end < lines.length) {
      const next = lines[end].content;
      if (!next.trim() || isHeadingLine(next) || isListItemLine(next)) break;
      end++;
    }
    const endOffset = end < lines.length ? lines[end].offset : body.length;
    const text = body.slice(start, endOffset).trimEnd();
    if (text.trim()) chunks.push({ offset: start, text });
    index = end;
  }
  for (let itemIndex = 0; itemIndex < lines.length; itemIndex++) {
    if (!isListItemLine(lines[itemIndex].content)) continue;
    const indent = indentWidth((lines[itemIndex].content.match(/^\s*/) || [''])[0]);
    const start = lines[itemIndex].offset;
    let end = itemIndex + 1;
    while (end < lines.length) {
      const current = lines[end].content;
      if (!current.trim()) {
        let next = end + 1;
        while (next < lines.length && !lines[next].content.trim()) next++;
        if (next < lines.length && indentWidth((lines[next].content.match(/^\s*/) || [''])[0]) > indent) {
          end = next;
          continue;
        }
        break;
      }
      const currentIndent = indentWidth((current.match(/^\s*/) || [''])[0]);
      if (currentIndent > indent) { end++; continue; }
      break;
    }
    const endOffset = end < lines.length ? lines[end].offset : body.length;
    const text = body.slice(start, endOffset).trimEnd();
    if (text.trim()) chunks.push({ offset: start, text });
  }
  chunks.sort((a, b) => a.offset - b.offset || a.text.length - b.text.length);
  const deduped = [];
  for (const chunk of chunks) {
    const previous = deduped[deduped.length - 1];
    if (previous && previous.offset === chunk.offset && previous.text.length === chunk.text.length) continue;
    deduped.push(chunk);
  }
  return deduped;
}

function evaluateTerm(entry, field, value, matchCase, body, bodyOffset) {
  const title = matchCase ? entry.title : entry.titleLower;
  const path = matchCase ? entry.path : entry.pathLower;
  let score = 0;
  let matched = false;
  let earliestBody = null;

  const regex = regexForToken(value, matchCase);
  if (regex) {
    if (['any', 'content', 'file', 'path'].includes(field)) {
      if ((field === 'any' || field === 'file') && regex.test(title)) { score += 140; matched = true; }
      if ((field === 'any' || field === 'path' || field === 'file') && regex.test(path)) { score += 45; matched = true; }
      if (field === 'any' || field === 'content') {
        const hits = findRegexHits(regex, body, 25);
        if (hits) {
          score += 12 + hits.count * 4;
          earliestBody = bodyOffset + hits.first;
          matched = true;
        }
      }
    } else if (field === 'tag') {
      if (entry.tags.some(tag => regex.test(tag))) { score += 60; matched = true; }
    } else if (['task', 'task-todo', 'task-done'].includes(field)) {
      let hits = 0;
      for (const task of entry.tasks) {
        if (field === 'task-todo' && task.done) continue;
        if (field === 'task-done' && !task.done) continue;
        const text = matchCase ? task.text : task.textLower;
        if (regex.test(text)) hits++;
      }
      if (hits > 0) { score += 35 + Math.min(25, hits) * 4; matched = true; }
    }
    return matched ? { score, earliestBody } : null;
  }

  const needle = matchCase ? String(value) : String(value).toLowerCase();
  const wildcard = /[*?]/.test(needle);
  if (['any', 'content', 'file', 'path'].includes(field)) {
    if ((field === 'any' || field === 'file') &&
      ((wildcard && wildcardMatch(needle, title)) || (!wildcard && needle && title.includes(needle)))) {
      score += 140; matched = true;
    }
    if ((field === 'any' || field === 'path' || field === 'file') &&
      ((wildcard && wildcardMatch(needle, path)) || (!wildcard && needle && path.includes(needle)))) {
      score += 45; matched = true;
    }
    if (field === 'any' || field === 'content') {
      if (wildcard) {
        if (wildcardContains(needle, body)) { score += 16; matched = true; }
      } else {
        const hits = findTermHits(body, needle, 25);
        if (hits) {
          score += 12 + hits.count * 4;
          earliestBody = bodyOffset + hits.first;
          matched = true;
        }
      }
    }
  } else if (field === 'tag') {
    if (value === '') {
      if (entry.tags.length) { score += 60; matched = true; }
    } else {
      const tagNeedle = String(value).replace(/^#+/, '').toLowerCase();
      let hits = 0;
      for (const tag of entry.tags) {
        const hit = wildcard ? wildcardMatch(tagNeedle, tag) : (tag === tagNeedle || tag.startsWith(tagNeedle + '/'));
        if (hit) hits++;
      }
      if (hits > 0) { score += 60 + Math.min(25, hits) * 4; matched = true; }
    }
  } else if (['task', 'task-todo', 'task-done'].includes(field)) {
    let hits = 0;
    for (const task of entry.tasks) {
      if (field === 'task-todo' && task.done) continue;
      if (field === 'task-done' && !task.done) continue;
      const text = matchCase ? task.text : task.textLower;
      const hit = needle === '' ? true
        : wildcard ? wildcardContains(needle, text)
          : text.includes(needle);
      if (hit) hits++;
    }
    if (hits > 0) { score += 35 + Math.min(25, hits) * 4; matched = true; }
  }
  return matched ? { score, earliestBody } : null;
}

function evaluateExpr(entry, expr, matchCase, body = entry.body, bodyOffset = 0) {
  if (!expr) return null;
  if (expr.type === 'and') {
    let score = 0;
    let earliestBody = null;
    for (const item of expr.items) {
      const result = evaluateExpr(entry, item, matchCase, body, bodyOffset);
      if (!result) return null;
      score += result.score;
      if (result.earliestBody !== null) {
        earliestBody = earliestBody === null ? result.earliestBody : Math.min(earliestBody, result.earliestBody);
      }
    }
    return { score, earliestBody };
  }
  if (expr.type === 'or') {
    let best = null;
    for (const item of expr.items) {
      const result = evaluateExpr(entry, item, matchCase, body, bodyOffset);
      if (result && (!best || result.score > best.score)) best = result;
    }
    return best;
  }
  if (expr.type === 'not') {
    return evaluateExpr(entry, expr.inner, matchCase, body, bodyOffset) ? null : { score: 0, earliestBody: null };
  }
  if (expr.type === 'scoped') {
    let best = null;
    for (const chunk of scopeChunks(body, expr.scope)) {
      const result = evaluateExpr(entry, expr.inner, matchCase, chunk.text, bodyOffset + chunk.offset);
      if (result && (!best || result.score > best.score)) best = result;
    }
    return best;
  }
  if (expr.type === 'term') {
    return evaluateTerm(entry, expr.field, expr.value, matchCase, body, bodyOffset);
  }
  return null;
}

function snippetAround(body, position) {
  if (position === null || position === undefined || position < 0) return '';
  const text = String(body);
  const start = Math.max(0, position - 60);
  const end = Math.min(text.length, position + 100);
  let snippet = text.slice(start, end).replace(/\s+/g, ' ').trim();
  if (start > 0) snippet = '…' + snippet;
  if (end < text.length) snippet = snippet + '…';
  return snippet;
}

/* Vault ------------------------------------------------------------------- */

export class Vault {
  constructor() {
    this.files = new Map();
    this.dirs = new Set();
    this.revision = 1;
    this.trash = [];
  }

  setFile(path, content) {
    const relative = normalizeRelative(path);
    if (Buffer.isBuffer(content)) {
      this.files.set(relative, { data: Buffer.from(content), text: null });
    } else {
      const text = String(content);
      this.files.set(relative, { data: Buffer.from(text, 'utf8'), text });
    }
    return this;
  }

  touch() {
    this.revision++;
  }

  has(path) {
    return this.files.has(normalizeRelative(path));
  }

  get(path) {
    return this.files.get(normalizeRelative(path));
  }

  getText(path) {
    const entry = this.get(path);
    return entry ? bytesToText(entry) : null;
  }

  getData(path) {
    const entry = this.get(path);
    return entry ? Buffer.from(entry.data) : null;
  }

  isDir(path) {
    const normalized = normalizeRelative(path);
    if (!normalized) return true;
    const prefix = normalized + '/';
    for (const key of this.files.keys()) if (key.startsWith(prefix)) return true;
    if (this.dirs.has(normalized)) return true;
    for (const dir of this.dirs) if (dir.startsWith(prefix)) return true;
    return false;
  }

  etag(path) {
    const entry = this.get(path);
    if (!entry) return '';
    // Lightweight deterministic content tag.
    let hash = 2166136261;
    for (const byte of entry.data) {
      hash ^= byte;
      hash = Math.imul(hash, 16777619) >>> 0;
    }
    return hash.toString(16).padStart(8, '0');
  }

  navHtml(currentPath = '') {
    const tree = {};
    const ensureDir = parts => {
      let dir = tree;
      for (const part of parts) {
        if (!dir[part]) dir[part] = { kind: 'dir', name: part, children: {} };
        dir = dir[part].children;
      }
    };
    for (const dirPath of [...this.dirs].sort()) {
      if (dirPath) ensureDir(dirPath.split('/'));
    }
    for (const path of [...this.files.keys()].sort()) {
      const parts = path.split('/');
      ensureDir(parts.slice(0, -1));
      let dir = tree;
      for (let index = 0; index < parts.length - 1; index++) dir = dir[parts[index]].children;
      dir[parts[parts.length - 1]] = { kind: 'file', name: parts[parts.length - 1], path };
    }
    const renderDir = (node, prefix) => {
      const entries = Object.values(node).sort((left, right) => {
        if (left.kind !== right.kind) return left.kind === 'dir' ? -1 : 1;
        return left.name.localeCompare(right.name, 'en', { sensitivity: 'base' });
      });
      return entries.map(entry => {
        const relative = prefix ? prefix + '/' + entry.name : entry.name;
        const hidden = entry.name.startsWith('.');
        if (entry.kind === 'dir') {
          return `<details class="folder${hidden ? ' hidden-entry' : ''}" data-name="${escapeHtml(entry.name.toLowerCase())}" data-path="${escapeHtml(relative.toLowerCase())}" data-relative-path="${escapeHtml(relative)}"><summary><span class="entry-icon"><svg class="icon folder-closed" aria-hidden="true"><use href="#i-folder"/></svg><svg class="icon folder-open" aria-hidden="true"><use href="#i-folder-open"/></svg></span><span class="entry-label">${escapeHtml(entry.name)}</span></summary><div class="folder-children">${renderDir(entry.children, relative)}</div></details>`;
        }
        const markdown = isMarkdownPath(entry.path);
        const canvas = isCanvasPath(entry.path);
        const label = markdown || canvas ? basename(entry.path).replace(/\.[^.]+$/, '') : entry.name;
        const destination = `/${contentRoute(entry.path)}/${encodeVaultPath(relative)}`;
        const target = isPdfPath(entry.path) ? ' target="_blank" rel="noopener"' : '';
        const current = relative === currentPath ? ' active' : '';
        return `<a class="file${current} ${hidden ? 'hidden-entry' : 'visible-entry'}" data-name="${escapeHtml(label.toLowerCase())}" data-path="${escapeHtml(relative.toLowerCase())}" data-relative-path="${escapeHtml(relative)}" href="${destination}"${target}><span class="entry-icon"><svg class="icon" aria-hidden="true"><use href="#${fileIcon(entry.path)}"/></svg></span><span class="entry-label">${escapeHtml(label)}</span></a>`;
      }).join('');
    };
    return renderDir(tree, '');
  }

  /* Tags and links -------------------------------------------------------- */

  tagsFor(path) {
    const text = this.getText(path);
    if (text === null) return [];
    const { body, tags } = splitFrontmatter(text);
    const all = [...tags, ...inlineTags(body)].map(tag => String(tag).replace(/^#+/, '').replace(/^\/+|\/+$/g, '').toLowerCase()).filter(Boolean);
    return [...new Set(all)];
  }

  tagsData() {
    const counts = new Map();
    for (const path of this.files.keys()) {
      if (!isMarkdownPath(path)) continue;
      for (const tag of this.tagsFor(path)) counts.set(tag, (counts.get(tag) || 0) + 1);
    }
    const tags = [...counts.entries()]
      .sort((left, right) => left[0].localeCompare(right[0]))
      .map(([tag, count]) => ({ tag, count }));
    return { tags };
  }

  resolveWikiTarget(rawTarget, fromPath = '') {
    const target = String(rawTarget || '').split('|')[0].split('#')[0].trim();
    if (!target) return normalizeRelative(fromPath) || null;
    const dir = fromPath.includes('/') ? fromPath.slice(0, fromPath.lastIndexOf('/')) : '';
    const bases = [normalizeRelative(target)];
    if (dir) bases.push(normalizeRelative(dir + '/' + target));
    for (const base of bases) {
      if (!base) continue;
      if (this.files.has(base)) return base;
      if (!/\.[^/]+$/.test(base)) {
        for (const suffix of ['.md', '.markdown']) if (this.files.has(base + suffix)) return base + suffix;
      } else if (!base.toLowerCase().endsWith('.md')) {
        // exact only unless basename matching below
      }
    }
    for (const path of this.files.keys()) {
      const lower = path.toLowerCase();
      for (const base of bases) {
        const wanted = base.toLowerCase();
        if (!wanted) continue;
        const last = wanted.split('/').pop();
        if (lower === wanted || lower.endsWith('/' + wanted) ||
          lower.endsWith('/' + last + '.md') || lower.endsWith('/' + last + '.markdown') ||
          (last.includes('.') && lower.endsWith('/' + last))) {
          return path;
        }
      }
    }
    return null;
  }

  linksFrom(path) {
    const text = this.getText(path);
    if (text === null) return [];
    const { body } = splitFrontmatter(text);
    const targets = [];
    const add = raw => {
      const resolved = this.resolveWikiTarget(raw, path);
      if (resolved && !targets.includes(resolved)) targets.push(resolved);
    };
    let fenced = false;
    for (const line of body.split(/\r?\n/)) {
      if (/^\s*```/.test(line)) { fenced = !fenced; continue; }
      if (fenced) continue;
      for (const match of line.matchAll(/!?\[\[([^\]]+)\]\]/g)) add(match[1]);
      for (const match of line.matchAll(/!\[[^\]]*\]\(([^)]+)\)/g)) {
        const url = match[1].split(/[?#]/)[0].trim();
        if (url && !/^[a-z][a-z0-9+.-]*:/i.test(url)) add(decodeURIComponentSafe(url));
      }
      for (const match of line.matchAll(/(?<!!)\[[^\]]+\]\(([^)]+)\)/g)) {
        const url = match[1].split(/[?#]/)[0].trim();
        if (url && !/^[a-z][a-z0-9+.-]*:/i.test(url)) add(decodeURIComponentSafe(url));
      }
    }
    return targets.sort();
  }

  renderLinkList(paths, empty) {
    if (!paths.length) return `<span class="muted">${escapeHtml(empty)}</span>`;
    const items = paths.map(path => {
      const label = isMarkdownPath(path) ? stemTitle(path) : basename(path);
      const encoded = encodeVaultPath(path);
      const target = isPdfPath(path) ? ' target="_blank" rel="noopener"' : '';
      return `<a class="backlink-item" href="/${contentRoute(path)}/${encoded}"${target} title="Open ${escapeHtml(label)}">${escapeHtml(label)}</a>`;
    }).join('');
    return `<div class="backlink-list">${items}</div>`;
  }

  backlinksHtml(relativePath) {
    const target = normalizeRelative(relativePath);
    const backlinks = [...this.files.keys()]
      .filter(path => this.linksFrom(path).includes(target))
      .sort();
    const outgoing = this.linksFrom(target);
    return `<section id="backlinks" class="backlinks"><table class="link-relations"><thead><tr><th>Backlinks</th><th>Outgoing links</th></tr></thead><tbody><tr><td>${this.renderLinkList(backlinks, 'No backlinks')}</td><td>${this.renderLinkList(outgoing, 'No outgoing links')}</td></tr></tbody></table></section>`;
  }

  backlinksPlaceholder(encoded) {
    return `<section id="backlinks" class="backlinks" data-note-path="${escapeHtml(encoded)}"><table class="link-relations"><thead><tr><th>Backlinks</th><th>Outgoing links</th></tr></thead><tbody><tr><td class="muted">Loading…</td><td class="muted">Loading…</td></tr></tbody></table></section>`;
  }

  /* Search --------------------------------------------------------------- */

  searchEntries() {
    return [...this.files.keys()]
      .filter(isMarkdownPath)
      .sort()
      .map((path, index) => {
        const source = this.getText(path) ?? '';
        const { body } = splitFrontmatter(source);
        const title = stemTitle(path);
        const tags = this.tagsFor(path);
        return {
          index,
          path,
          title,
          titleLower: title.toLowerCase(),
          pathLower: path.toLowerCase(),
          body,
          bodyLower: body.toLowerCase(),
          tags,
          tasks: extractTasks(body),
        };
      });
  }

  search(query) {
    const text = String(query ?? '');
    const parsed = parseSearchQuery(text);
    const ranked = [];
    if (parsed.expr) {
      for (const entry of this.searchEntries()) {
        const body = parsed.matchCase ? entry.body : entry.bodyLower;
        const result = evaluateExpr(entry, parsed.expr, parsed.matchCase, body);
        if (result) ranked.push({ entry, result });
      }
    }
    ranked.sort((left, right) => right.result.score - left.result.score || left.entry.index - right.entry.index);
    const results = ranked.slice(0, 60).map(({ entry, result }) => {
      const snippet = snippetAround(entry.body, result.earliestBody) || entry.path;
      return {
        title: entry.title,
        path: entry.path,
        route: '/note/' + encodeVaultPath(entry.path),
        snippet,
      };
    });
    return { query: text, terms: parsed.terms, results };
  }

  /* Lightweight Markdown rendering --------------------------------------- */

  renderInline(text, ctx) {
    const source = String(text ?? '');
    const pattern = /(`[^`\n]+`|!\[\[[^\]]+\]\]|\[\[[^\]]+\]\]|!\[[^\]\n]*\]\([^)\n]+\)|\[[^\]\n]+\]\([^)\n]+\)|\*\*[^*\n]+\*\*|__[^_\n]+__|==[^=\n]+==|\*[^*\n]+\*)/g;
    let output = '';
    let last = 0;
    let match;
    while ((match = pattern.exec(source))) {
      if (match.index > last) output += escapeHtml(source.slice(last, match.index));
      const token = match[0];
      if (token.startsWith('`')) {
        output += `<code>${escapeHtml(token.slice(1, -1))}</code>`;
      } else if (token.startsWith('![[')) {
        output += this.renderEmbedHtml(token.slice(3, -2), ctx);
      } else if (token.startsWith('[[')) {
        const inner = token.slice(2, -2);
        const pipe = inner.indexOf('|');
        const target = (pipe === -1 ? inner : inner.slice(0, pipe)).trim();
        const alias = pipe === -1 ? '' : inner.slice(pipe + 1).trim();
        if (target.startsWith('#')) {
          const fragment = target.slice(1);
          output += `<a href="#${escapeHtml(slugify(fragment))}">${escapeHtml(alias || fragment)}</a>`;
        } else {
          const resolved = this.resolveWikiTarget(target, ctx.currentPath);
          if (resolved) {
            const label = alias || basename(resolved).replace(/\.(md|markdown)$/i, '');
            output += `<a href="/${contentRoute(resolved)}/${encodeVaultPath(resolved)}">${escapeHtml(label)}</a>`;
          } else {
            output += `<span class="missing">${escapeHtml(inner)}</span>`;
          }
        }
      } else if (token.startsWith('![')) {
        const matchImage = /^!\[([^\]]*)\]\(([^)]+)\)$/.exec(token);
        if (matchImage) {
          const alt = matchImage[1];
          const url = matchImage[2].trim();
          const resolved = /^[a-z][a-z0-9+.-]*:/i.test(url) ? null : this.resolveWikiTarget(url, ctx.currentPath);
          const src = resolved && isImagePath(resolved) ? '/asset/' + encodeVaultPath(resolved) : url;
          output += `<img src="${escapeHtml(src)}" alt="${escapeHtml(alt)}">`;
        }
      } else if (token.startsWith('[')) {
        const link = /^\[([^\]]+)\]\(([^)]+)\)$/.exec(token);
        if (link) {
          const label = link[1];
          const url = link[2].trim();
          if (/^(https?:|mailto:)/i.test(url)) {
            output += `<a href="${escapeHtml(url)}" target="_blank" rel="noopener">${this.renderInline(label, ctx)}</a>`;
          } else {
            const resolved = this.resolveWikiTarget(url, ctx.currentPath);
            const href = resolved ? `/${contentRoute(resolved)}/${encodeVaultPath(resolved)}` : url;
            output += `<a href="${escapeHtml(href)}">${this.renderInline(label, ctx)}</a>`;
          }
        }
      } else if (token.startsWith('**') || token.startsWith('__')) {
        output += `<strong>${this.renderInline(token.slice(2, -2), ctx)}</strong>`;
      } else if (token.startsWith('==')) {
        output += `<mark>${this.renderInline(token.slice(2, -2), ctx)}</mark>`;
      } else if (token.startsWith('*')) {
        output += `<em>${this.renderInline(token.slice(1, -1), ctx)}</em>`;
      }
      last = match.index + token.length;
    }
    if (last < source.length) output += escapeHtml(source.slice(last));
    return output;
  }

  renderEmbedHtml(inner, ctx) {
    const pipe = inner.indexOf('|');
    const targetFull = (pipe === -1 ? inner : inner.slice(0, pipe)).trim();
    const alias = pipe === -1 ? '' : inner.slice(pipe + 1).trim();
    const filePart = targetFull.split('#')[0].trim();
    const resolved = filePart ? this.resolveWikiTarget(filePart, ctx.currentPath) : ctx.currentPath;
    if (resolved && isImagePath(resolved)) {
      const encoded = encodeVaultPath(resolved);
      const alt = alias || basename(resolved);
      return `<a class="vault-image-link" href="/image/${encoded}"><img class="vault-image" src="/asset/${encoded}" alt="${escapeHtml(alt)}" loading="lazy"></a>`;
    }
    if (resolved && isMarkdownPath(resolved)) {
      const hash = targetFull.indexOf('#');
      const heading = hash === -1 ? null : targetFull.slice(hash + 1).trim();
      return this.renderNoteEmbed(resolved, heading, alias, ctx);
    }
    if (resolved) {
      return `<a href="/${contentRoute(resolved)}/${encodeVaultPath(resolved)}">${escapeHtml(alias || targetFull)}</a>`;
    }
    return `<span class="missing">${escapeHtml(inner)}</span>`;
  }

  renderNoteEmbed(resolvedPath, heading, alias, ctx) {
    const encoded = encodeVaultPath(resolvedPath);
    const title = stemTitle(resolvedPath);
    const display = alias || (heading ? `${title} > ${heading}` : title);
    const error = message => `<section class="note-embed note-embed-error"><a class="markdown-embed-link" href="/note/${encoded}" aria-label="Open ${escapeHtml(display)}" title="Open ${escapeHtml(display)}"></a><div class="note-embed-title"><a href="/note/${encoded}">${escapeHtml(display)}</a></div><p>${escapeHtml(message)}</p></section>`;
    if ((ctx.embedDepth || 0) >= 5) return error('Embed depth limit reached.');
    const sourceText = this.getText(resolvedPath);
    if (sourceText === null) return error('Unable to read embedded note.');
    const { body } = splitFrontmatter(sourceText);
    let section = body;
    if (heading) {
      if (heading.startsWith('^')) {
        const block = extractBlockSection(body, heading);
        if (block === null) return error('Block not found.');
        section = block;
      } else {
        const headingSection = extractHeadingSection(body, heading);
        if (headingSection === null) return error('Heading not found.');
        section = headingSection;
      }
    }
    const embedCtx = {
      currentPath: resolvedPath,
      headings: null,
      slugCounts: new Map(),
      usedIds: new Set(),
      collectHeadings: false,
      embedDepth: (ctx.embedDepth || 0) + 1,
    };
    const innerHtml = this.renderBlocks(section.split(/\r?\n/), embedCtx);
    const fragment = heading ? '#' + encodeURIComponent(heading.toLowerCase()) : '';
    return `<section class="note-embed"><a class="markdown-embed-link" href="/note/${encoded}${escapeHtml(fragment)}" aria-label="Open ${escapeHtml(display)}" title="Open ${escapeHtml(display)}"><svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="svg-icon lucide-maximize-2"><path d="M15 3h6v6"></path><path d="m21 3-7 7"></path><path d="m3 21 7-7"></path><path d="M9 21H3v-6"></path></svg></a><div class="note-embed-title"><a href="/note/${encoded}${escapeHtml(fragment)}">${escapeHtml(display)}</a></div><div class="note-embed-body">${innerHtml}</div></section>`;
  }

  renderHeadingId(rawText, ctx) {
    const base = slugify(rawText);
    let count = ctx.slugCounts.get(base) || 0;
    let id;
    do {
      count++;
      id = count === 1 ? base : `${base}-${count}`;
    } while (ctx.usedIds.has(id));
    ctx.slugCounts.set(base, count);
    ctx.usedIds.add(id);
    return id;
  }

  isTableSeparator(line) {
    if (!line || !line.includes('-')) return false;
    const cells = this.splitTableRow(line);
    return cells.length > 0 && cells.every(cell => /^:?-{3,}:?$/.test(cell.trim()));
  }

  splitTableRow(line) {
    let text = String(line).trim();
    if (text.startsWith('|')) text = text.slice(1);
    if (text.endsWith('|')) text = text.slice(0, -1);
    return text.split('|').map(cell => cell.trim());
  }

  isBlockStart(lines, index) {
    const line = lines[index];
    if (!line.trim()) return true;
    if (/^\s*```/.test(line)) return true;
    if (/^\s*!\[\[[^\]]+\]\]\s*$/.test(line)) return true;
    if (/^(#{1,6})\s+/.test(line)) return true;
    if (/^\s*>/.test(line)) return true;
    if (isListItemLine(line)) return true;
    if (line.includes('|') && index + 1 < lines.length && this.isTableSeparator(lines[index + 1])) return true;
    return false;
  }

  renderListItemContent(content, ctx) {
    let text = content;
    let marker = '';
    const task = /^\[([ xX])\]\s+(.*)$/.exec(text);
    if (task) {
      const checked = task[1].toLowerCase() === 'x';
      marker = `<input type="checkbox" disabled${checked ? ' checked' : ''}> `;
      text = task[2];
    }
    let anchor = '';
    const block = /\s+\^([A-Za-z0-9-]+)\s*$/.exec(text);
    if (block) {
      text = text.slice(0, block.index);
      anchor = `<span id="${escapeHtml(block[1])}" class="block-ref"></span>`;
    }
    return marker + this.renderInline(text, ctx) + anchor;
  }

  renderList(lines, start, ctx) {
    const baseIndent = indentWidth((lines[start].match(/^\s*/) || [''])[0]);
    let listTag = null;
    let html = '';
    let index = start;
    while (index < lines.length) {
      const line = lines[index];
      if (!line.trim()) break;
      const match = /^(\s*)([-*+]|\d+\.)\s+(.*)$/.exec(line);
      if (!match) break;
      const indent = indentWidth(match[1]);
      if (indent < baseIndent) break;
      if (indent > baseIndent) break;
      if (!listTag) listTag = /\d+\./.test(match[2]) ? 'ol' : 'ul';
      const childLines = [];
      let next = index + 1;
      while (next < lines.length) {
        const child = lines[next];
        if (!child.trim()) {
          let probe = next + 1;
          while (probe < lines.length && !lines[probe].trim()) probe++;
          if (probe < lines.length && indentWidth((lines[probe].match(/^\s*/) || [''])[0]) > baseIndent) {
            childLines.push('');
            next++;
            continue;
          }
          break;
        }
        const childIndent = indentWidth((child.match(/^\s*/) || [''])[0]);
        if (childIndent > baseIndent) {
          childLines.push(child);
          next++;
          continue;
        }
        break;
      }
      let childHtml = '';
      if (childLines.length) {
        const nonBlank = childLines.filter(item => item.trim());
        const minIndent = Math.min(...nonBlank.map(item => indentWidth((item.match(/^\s*/) || [''])[0])));
        const dedented = childLines.map(item => item.trim() ? stripIndentChars(item, minIndent) : '');
        if (dedented.some(item => isListItemLine(item))) {
          childHtml = this.renderList(dedented, 0, ctx).html;
        } else {
          childHtml = this.renderBlocks(dedented, ctx);
        }
      }
      html += `<li>${this.renderListItemContent(match[3], ctx)}${childHtml}</li>`;
      index = next;
    }
    return { html: `<${listTag || 'ul'}>${html}</${listTag || 'ul'}>`, next: index };
  }

  renderBlocks(lines, ctx) {
    const output = [];
    let index = 0;
    while (index < lines.length) {
      const line = lines[index];
      if (!line.trim()) { index++; continue; }
      if (/^\s*```/.test(line)) {
        const code = [];
        index++;
        while (index < lines.length && !/^\s*```/.test(lines[index])) {
          code.push(lines[index]);
          index++;
        }
        if (index < lines.length) index++;
        output.push(`<pre><code>${escapeHtml(code.join('\n'))}</code></pre>`);
        continue;
      }
      const embed = /^\s*!\[\[([^\]]+)\]\]\s*$/.exec(line);
      if (embed) {
        output.push(this.renderEmbedHtml(embed[1], ctx));
        index++;
        continue;
      }
      const heading = /^(#{1,6})\s+(.*?)\s*#*\s*$/.exec(line);
      if (heading) {
        const level = heading[1].length;
        const rawText = heading[2];
        const id = this.renderHeadingId(rawText, ctx);
        const plain = plainInline(rawText);
        if (ctx.collectHeadings && ctx.headings) ctx.headings.push({ level, id, text: plain });
        output.push(`<h${level} id="${escapeHtml(id)}">${this.renderInline(rawText, ctx)}</h${level}>`);
        index++;
        continue;
      }
      if (line.includes('|') && index + 1 < lines.length && this.isTableSeparator(lines[index + 1])) {
        const header = this.splitTableRow(line);
        index += 2;
        const rows = [];
        while (index < lines.length && lines[index].trim() && lines[index].includes('|')) {
          rows.push(this.splitTableRow(lines[index]));
          index++;
        }
        const head = header.map(cell => `<th>${this.renderInline(cell, ctx)}</th>`).join('');
        const body = rows.map(row => `<tr>${row.map(cell => `<td>${this.renderInline(cell, ctx)}</td>`).join('')}</tr>`).join('');
        output.push(`<table><thead><tr>${head}</tr></thead><tbody>${body}</tbody></table>`);
        continue;
      }
      if (/^\s*>/.test(line)) {
        const inner = [];
        while (index < lines.length && /^\s*>/.test(lines[index])) {
          inner.push(lines[index].replace(/^\s*>\s?/, ''));
          index++;
        }
        output.push(`<blockquote>${this.renderBlocks(inner, ctx)}</blockquote>`);
        continue;
      }
      if (isListItemLine(line)) {
        const rendered = this.renderList(lines, index, ctx);
        output.push(rendered.html);
        index = rendered.next > index ? rendered.next : index + 1;
        continue;
      }
      const paragraph = [];
      while (index < lines.length && lines[index].trim() && !this.isBlockStart(lines, index)) {
        paragraph.push(lines[index].trim());
        index++;
      }
      if (paragraph.length) output.push(`<p>${this.renderInline(paragraph.join(' '), ctx)}</p>`);
      else index++;
    }
    return output.join('\n');
  }

  tocAside(headings) {
    const entries = headings.map((heading, position) => {
      const hasChildren = position + 1 < headings.length && headings[position + 1].level > heading.level;
      const guides = '<i></i>'.repeat(Math.max(0, heading.level - 1));
      return `<div class="toc-entry toc-level-${heading.level}" data-level="${heading.level}" data-id="${escapeHtml(heading.id)}"><button class="toc-toggle" type="button" data-toc-toggle aria-expanded="true" aria-label="Collapse section" style="visibility:${hasChildren ? 'visible' : 'hidden'}"><svg class="icon" aria-hidden="true"><use href="#i-chevron-right"/></svg></button><a class="toc-link" href="#${escapeHtml(heading.id)}"><span class="toc-guides" aria-hidden="true">${guides}</span><span class="toc-label">${escapeHtml(heading.text)}</span></a></div>`;
    }).join('');
    const tocContent = entries || '<p class="toc-empty muted">No headings</p>';
    return `<aside aria-label="Table of contents"><div class="toc-heading"><b>On this page</b><div class="toc-actions"><button class="icon-button" data-toc-resize="larger" type="button" title="Increase right sidebar width" aria-label="Increase right sidebar width"><svg class="icon" aria-hidden="true"><use href="#i-chevron-left"/></svg></button><button class="icon-button" data-toc-resize="smaller" type="button" title="Decrease right sidebar width" aria-label="Decrease right sidebar width"><svg class="icon" aria-hidden="true"><use href="#i-chevron-right"/></svg></button><button class="icon-button" data-toc-level-one="true" type="button" title="Collapse all headings to level 1" aria-label="Collapse all headings to level 1" aria-pressed="false"><svg class="icon" aria-hidden="true"><use href="#i-levels"/></svg></button><button class="icon-button" data-wrap-control="right" type="button" title="Toggle wrapping in table of contents" aria-label="Toggle wrapping in table of contents" aria-pressed="false"><svg class="icon" aria-hidden="true"><use href="#i-wrap"/></svg></button><button class="icon-button" data-command="toggle-local-graph" data-local-graph-toggle type="button" title="Show local graph" aria-label="Show local graph" aria-pressed="false"><svg class="icon" aria-hidden="true"><use href="#i-graph"/></svg></button><button class="icon-button" data-command="toggle-edit-mode" data-edit-mode-toggle type="button" title="Edit note" aria-label="Edit note" aria-pressed="false"><svg class="icon" aria-hidden="true"><use href="#i-edit"/></svg></button><button class="icon-button" id="hide-right-sidebar" type="button" title="Hide right sidebar" aria-label="Hide right sidebar" data-command="toggle-right-sidebar"><svg class="icon" aria-hidden="true"><use href="#i-panel-right-close"/></svg></button></div></div><input id="heading-search" type="search" placeholder="Find headings…" autocomplete="off" aria-label="Search headings in this note"><div class="toc">${tocContent}</div></aside>`;
  }

  fileActionsHtml(encoded, meta) {
    const attr = escapeHtml(encoded);
    return `<div class="file-details"><span class="file-meta">${escapeHtml(meta)}</span><div class="file-actions"><a class="note-editor-button" href="/download/${encoded}" download>Download</a><a class="note-editor-button" href="/media/${encoded}" target="_blank" rel="noopener">View in browser</a><button type="button" class="note-editor-button" data-copy-download-link="${attr}">Copy download link</button><button type="button" class="note-editor-button" data-download-qr="${attr}">Download QR</button></div></div>`;
  }

  singlePage(title, body) {
    return `<div class="layout"><main><h1 class="note-title">${escapeHtml(title)}</h1>${body}</main>${this.tocAside([])}</div>`;
  }

  renderNoteFragment(relativePath) {
    const path = normalizeRelative(relativePath);
    const source = this.getText(path);
    if (source === null) return null;
    const encoded = encodeVaultPath(path);
    const { body } = splitFrontmatter(source);
    const headings = [];
    const ctx = {
      currentPath: path,
      headings,
      slugCounts: new Map(),
      usedIds: new Set(),
      collectHeadings: true,
      embedDepth: 0,
    };
    const article = this.renderBlocks(body.split(/\r?\n/), ctx);
    return `<div class="layout" data-note-path="${escapeHtml(encoded)}"><main><h1 class="note-title">${escapeHtml(stemTitle(path))}</h1><article>${article}</article>${this.backlinksPlaceholder(encoded)}</main>${this.tocAside(headings)}</div>`;
  }

  renderImageFragment(relativePath) {
    const path = normalizeRelative(relativePath);
    const entry = this.get(path);
    if (!entry) return null;
    const encoded = encodeVaultPath(path);
    const title = basename(path);
    const actions = this.fileActionsHtml(encoded, `${humanSize(entry.data.length)} · image`);
    return this.singlePage(title, `<article class="file-preview"><img src="/asset/${encoded}" alt="${escapeHtml(title)}" decoding="async">${actions}</article>${this.backlinksPlaceholder(encoded)}`);
  }

  renderFileFragment(relativePath) {
    const path = normalizeRelative(relativePath);
    const entry = this.get(path);
    if (!entry) return null;
    if (isImagePath(path)) return this.renderImageFragment(path);
    const encoded = encodeVaultPath(path);
    const title = basename(path);
    const meta = humanSize(entry.data.length);
    if (isPdfPath(path)) {
      return this.singlePage(title, `<article class="file-preview pdf-viewer"><iframe class="pdf-embed" src="/media/${encoded}" title="${escapeHtml(title)}" loading="eager"></iframe>${this.fileActionsHtml(encoded, meta)}</article>${this.backlinksPlaceholder(encoded)}`);
    }
    if (isVideoPath(path)) {
      return this.singlePage(title, `<article class="file-preview media-viewer"><video class="media-player" controls preload="metadata" playsinline src="/media/${encoded}">Your browser cannot play this video. <a href="/download/${encoded}">Download it instead.</a></video>${this.fileActionsHtml(encoded, meta)}</article>${this.backlinksPlaceholder(encoded)}`);
    }
    if (isAudioPath(path)) {
      return this.singlePage(title, `<article class="file-preview media-viewer"><audio class="media-player audio-player" controls preload="metadata" src="/media/${encoded}">Your browser cannot play this audio. <a href="/download/${encoded}">Download it instead.</a></audio>${this.fileActionsHtml(encoded, meta)}</article>${this.backlinksPlaceholder(encoded)}`);
    }
    const text = bytesToText(entry);
    const ext = extension(path);
    const codeLike = codeLanguage(path) !== 'text' || ['txt', 'text', 'log', 'csv', 'tsv', 'rst', 'tex', 'adoc'].includes(ext);
    if (codeLike && !entry.data.includes(0)) {
      const language = codeLanguage(path);
      const lines = text.split(/\r?\n/).length || 1;
      return this.singlePage(title, `<article class="file-preview code-preview"><pre class="code-view" tabindex="0"><code data-code-view="true" data-language="${escapeHtml(language)}" data-raw-url="/media/${encoded}">${escapeHtml(text)}</code></pre>${this.fileActionsHtml(encoded, `${language} · ${lines} lines · ${meta}`)}</article>${this.backlinksPlaceholder(encoded)}`);
    }
    return this.singlePage(title, `<article class="file-fallback"><div class="file-fallback-icon"><svg class="icon" aria-hidden="true"><use href="#i-file"/></svg></div><h2>This file cannot be displayed in VaultLite</h2><p class="file-fallback-name">${escapeHtml(title)}</p><p class="file-fallback-message">This file type is not supported by VaultLite's built-in viewers. You can download it or open the raw file in your browser.</p>${this.fileActionsHtml(encoded, meta)}</article>${this.backlinksPlaceholder(encoded)}`);
  }

  renderBaseFragment(relativePath) {
    const path = normalizeRelative(relativePath);
    if (!this.has(path)) return null;
    const notes = [...this.files.keys()].filter(isMarkdownPath).sort();
    const rows = notes.map(note => `<tr><td><a href="/note/${encodeVaultPath(note)}">${escapeHtml(stemTitle(note))}</a></td><td>${escapeHtml(note)}</td></tr>`).join('');
    return `<div class="layout"><main><h1 class="note-title">${escapeHtml(stemTitle(path))}</h1><div class="base-view"><div class="base-views"><a class="active" href="/base/${encodeVaultPath(path)}">All notes</a></div><table class="base-table"><thead><tr><th>Name</th><th>Path</th></tr></thead><tbody>${rows}</tbody></table></div></main>${this.tocAside([])}</div>`;
  }

  renderCanvasFragment(relativePath) {
    const path = normalizeRelative(relativePath);
    if (!this.has(path)) return null;
    const encoded = encodeVaultPath(path);
    return `<div class="layout"><main><h1 class="note-title">${escapeHtml(stemTitle(path))}</h1><div class="canvas-host" id="canvas-host" data-canvas-url="/canvas-data/${encoded}"><div class="canvas-status">Loading canvas…</div></div></main>${this.tocAside([])}</div>`;
  }

  renderGraphFragment() {
    return `<div class="layout graph-layout"><main><h1 class="note-title">Graph</h1><div class="graph-host" id="graph-host" data-graph-url="/graph-data"><div class="graph-status">Loading graph…</div></div></main>${this.tocAside([])}</div>`;
  }

  graphData() {
    const paths = [...this.files.keys()].sort();
    const indices = new Map(paths.map((path, index) => [path, index]));
    const nodes = paths.map(path => ({ path, title: isMarkdownPath(path) ? stemTitle(path) : basename(path) }));
    const links = [];
    for (const path of paths) {
      for (const target of this.linksFrom(path)) {
        if (indices.has(target)) links.push([indices.get(path), indices.get(target)]);
      }
    }
    return { nodes, links };
  }

  /* Archive filtering ----------------------------------------------------- */

  archiveEntries(payload = {}) {
    const mode = String(payload.mode || 'notes');
    const targetRaw = String(payload.path || payload.target || '').trim();
    const includeExt = this.archiveTokens(payload.include);
    const excludeExt = this.archiveTokens(payload.exclude);
    const includeFolders = this.archiveTokens(payload.includeFolders ?? payload.include_folders);
    const excludeFolders = this.archiveTokens(payload.excludeFolders ?? payload.exclude_folders);

    let paths = [...this.files.keys()].sort();
    if (targetRaw) {
      const target = normalizeRelative(targetRaw);
      if (this.files.has(target)) paths = paths.filter(path => path === target);
      else paths = paths.filter(path => path === target || path.startsWith(target + '/'));
    }

    const selected = paths.filter(path => {
      const parts = path.split('/');
      const name = parts[parts.length - 1];
      const folder = parts.slice(0, -1).join('/');
      const ext = extension(path);
      if (mode === 'notes') return isMarkdownPath(path) && !parts.some(part => part.startsWith('.'));
      if (mode === 'media') return !isMarkdownPath(path) && !parts.some(part => part.startsWith('.'));
      if (mode === 'whole') return true;
      if (mode === 'whole-no-obsidian') return !parts.some(part => part.toLowerCase() === '.obsidian');
      if (mode === 'custom') {
        if (includeExt.length && !this.tokenMatchesAny(includeExt, ext, false)) return false;
        if (excludeExt.length && this.tokenMatchesAny(excludeExt, ext, false)) return false;
        if (includeFolders.length && !this.archiveFolderMatches(includeFolders, folder, path, true)) return false;
        if (excludeFolders.length && this.archiveFolderMatches(excludeFolders, folder, path, false)) return false;
        return true;
      }
      return false;
    });
    return selected.map(path => ({ name: path, data: Buffer.from(this.get(path).data) }));
  }

  archiveTokens(value) {
    return String(value || '').split(/[\s,]+/).map(token => token.trim()).filter(Boolean);
  }

  archiveTokenRegex(token) {
    if (token.startsWith('/') && token.lastIndexOf('/') > 0) {
      const last = token.lastIndexOf('/');
      const pattern = token.slice(1, last);
      const flags = token.slice(last + 1).replace(/[^ims]/g, '');
      try { return new RegExp(pattern, flags); } catch (_) { return null; }
    }
    if (/[|^$*+?()[\]{}\\]/.test(token)) {
      try { return new RegExp('^(?:' + token + ')$', 'i'); } catch (_) { return null; }
    }
    return null;
  }

  tokenMatchesAny(tokens, value, folderMode) {
    for (const token of tokens) {
      const regex = this.archiveTokenRegex(token);
      if (regex) {
        if (regex.test(value)) return true;
      } else {
        const needle = token.replace(/^\./, '').toLowerCase();
        if (folderMode) {
          if (value.toLowerCase() === needle || value.toLowerCase().startsWith(needle + '/')) return true;
        } else if (value.toLowerCase() === needle) {
          return true;
        }
      }
    }
    return false;
  }

  archiveFolderMatches(tokens, folder, path, includeMode) {
    for (const token of tokens) {
      const regex = this.archiveTokenRegex(token);
      if (regex) {
        const parts = folder ? folder.split('/') : [];
        const prefixes = parts.map((_, index) => parts.slice(0, index + 1).join('/'));
        if (regex.test(folder) || regex.test(path) || prefixes.some(prefix => regex.test(prefix))) return true;
        continue;
      }
      const needle = token.replace(/^\/+|\/+$/g, '').toLowerCase();
      if (!needle) continue;
      const lowerFolder = folder.toLowerCase();
      const lowerPath = path.toLowerCase();
      if (lowerFolder === needle || lowerFolder.startsWith(needle + '/') ||
        lowerPath.startsWith(needle + '/') || lowerFolder.split('/').includes(needle)) {
        return true;
      }
    }
    return false;
  }
}

function decodeURIComponentSafe(value) {
  try { return decodeURIComponent(value); } catch (_) { return value; }
}

/* Fixtures ---------------------------------------------------------------- */

const PNG_1X1 = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Wl2nG0AAAAASUVORK5CYII=',
  'base64',
);

export function createFixtureVault() {
  const vault = new Vault();
  vault
    .setFile('Home.md', [
      '---',
      'tags: [home]',
      '---',
      '# Home',
      '',
      'Welcome to the **Home** note with token xylophone.',
      '',
      '[[Target]] and [[Folder/Deep|Deep link]].',
      '',
      '#inline-tag lives here.',
      '',
    ].join('\n'))
    .setFile('Target.md', [
      '# Target',
      '',
      'Target body with [[Home]].',
      '',
      'Block text. ^block-1',
      '',
      '## Target Section',
      '',
      'Some target details.',
      '',
    ].join('\n'))
    .setFile('Other.md', '# Other\n\nAnother note here.\n')
    .setFile('Folder/Deep.md', '# Deep\n\nNested folder note with deepcontent.\n')
    .setFile('Media.md', '# Media\n\n![[photo.png]]\n\nPhoto backlink source.\n')
    .setFile('Wide.md', '# Wide\n\n| A | B | C | D |\n| --- | --- | --- | --- |\n| 1 | 2 | 3 | 4 |\n')
    .setFile('EmbedRef.md', '# EmbedRef\n\nBEFOREMARK paragraph.\n\n![[Nested#^nested]]\n\nAFTERMARK paragraph.\n')
    .setFile('Nested.md', [
      '# Nested',
      '',
      '- ROOTBULLET item',
      '  - PARENTBULLET item',
      '    - TARGETBULLET item ^nested',
      '      - CHILDONEBULLET',
      '      - CHILDTWOBULLET',
      '    - SIBLINGSAMEBULLET',
      '- ROOTSIBLINGBULLET',
      '',
    ].join('\n'))
    .setFile('SearchScope.md', [
      '# Scope',
      '',
      'linealpha linebeta',
      '',
      'blockalpha',
      'blockbeta',
      '',
      '# Next',
      '',
      'sectionone',
      '',
      'sectiontwo',
      '',
    ].join('\n'))
    .setFile('RegexNote.md', '# Regex\n\nOrder 2026-12-28 with Cat and foo bar.\n')
    .setFile('Tags.md', [
      '---',
      'tags: [Project, Alpha]',
      'status: active',
      'priority: 2',
      '---',
      '# Tags',
      '',
      'Operator phrase lives here. #inline-tag',
      '',
      '- [ ] Open task alpha',
      '- [x] Done task beta',
      '',
    ].join('\n'))
    .setFile('Project.md', [
      '---',
      'tags: [project]',
      'status: done',
      'priority: 1',
      'title: Project One',
      '---',
      '# Project',
      '',
      'Another operator phrase note.',
      '',
      '- [ ] project todo gamma',
      '',
    ].join('\n'))
    .setFile('.Hidden.md', '# Hidden\n\nhidden secret.\n')
    .setFile('.obsidian/app.json', '{"theme":"obsidian"}')
    .setFile('NoHeadings.md', 'Just a paragraph without a heading.\n')
    .setFile('WideLong.md', [
      '# WideLong',
      '',
      '| Column one | Column two | Column three | Column four | Column five | Column six |',
      '| --- | --- | --- | --- | --- | --- |',
      '| First cell with a long descriptive phrase that needs plenty of horizontal room to stay readable | Second cell with a long descriptive phrase that needs plenty of horizontal room to stay readable | Third cell with a long descriptive phrase that needs plenty of horizontal room to stay readable | Fourth cell with a long descriptive phrase that needs plenty of horizontal room to stay readable | Fifth cell with a long descriptive phrase that needs plenty of horizontal room to stay readable | Sixth cell with a long descriptive phrase that needs plenty of horizontal room to stay readable |',
      '| Alpha detail | Beta detail | Gamma detail | Delta detail | Epsilon detail | Zeta detail |',
      '',
    ].join('\n'))
    .setFile('EmbedHeading.md', [
      '# EmbedHeading',
      '',
      '![[Target#Target Section]]',
      '',
      '![[Target#Target Section|Target #Heading]]',
      '',
      'Outside #real-tag appears here.',
      '',
    ].join('\n'))
    .setFile('Links.canvas', JSON.stringify({
      nodes: [
        { id: 't1', type: 'text', text: 'Canvas text', x: 0, y: 0, width: 200, height: 80 },
        { id: 'l1', type: 'link', url: 'javascript:alert(1)', x: 0, y: 100, width: 200, height: 60 },
        { id: 'l2', type: 'link', url: 'https://example.com/safe', x: 0, y: 180, width: 200, height: 60 },
      ],
      edges: [],
    }))
    .setFile('Work.base', 'filters:\n  and:\n    - file.ext == "md"\nviews:\n  - type: table\n    name: All notes\n')
    .setFile('photo.png', PNG_1X1)
    .setFile('doc.pdf', Buffer.from('%PDF-1.4 fake pdf'))
    .setFile('unsupported.bin', Buffer.from([0, 1, 2, 3]))
    .setFile('script.py', '# greeting module\ndef greet(name):\n    """Say hello."""\n    return "Hello, " + name\n');
  vault.revision = 1;
  return vault;
}
