(() => {
  'use strict';

  const root = document.documentElement;
  const body = document.body;
  const content = document.getElementById('content');
  const search = document.getElementById('vault-search');
  const tree = document.getElementById('vault-tree');
  const searchHint = document.getElementById('search-hint');
  const config = window.__VAULTLITE_CONFIG__ || {};
  const BINDINGS = config.bindings || {};
  const vaultName = config.vaultName || '';
  const runtimeToken = config.token || '';
  const readOnly = !!config.readOnly;
  if (readOnly) body.classList.add('read-only');
  const isMac = /Mac|iPhone|iPad|iPod/i.test(navigator.platform);
  const mobileQuery = window.matchMedia('(max-width: 760px)');
  // Present only inside the Android WebView wrapper (MainActivity's JS bridge).
  const androidBridge = window.vaultliteAndroid || null;
  const androidLauncherButton = document.getElementById('android-launcher-toggle');
  if (androidBridge && androidLauncherButton) {
    androidLauncherButton.hidden = false;
    androidLauncherButton.addEventListener('click', () => {
      try { androidBridge.toggleLauncher(); } catch (_) { /* bridge unavailable */ }
    });
  }

  const store = {
    get(key) {
      try { return localStorage.getItem('vaultlite-' + key); } catch (_) { return null; }
    },
    set(key, value) {
      try { localStorage.setItem('vaultlite-' + key, value); } catch (_) { /* private mode */ }
    },
    json(key, fallback) {
      try {
        const raw = localStorage.getItem('vaultlite-' + key);
        return raw ? JSON.parse(raw) : fallback;
      } catch (_) { return fallback; }
    }
  };
  const clamp = (value, min, max) => Math.max(min, Math.min(max, value));
  const decodeFragment = value => {
    try { return decodeURIComponent(value); } catch (_) { return value; }
  };
  const serverUrlPath = value => {
    try {
      return encodeURIComponent(String(value)).replace(/[!'()*\-._~]/g, character =>
        '%' + character.charCodeAt(0).toString(16).toUpperCase());
    } catch (_) {
      return '';
    }
  };
  const safeLinkUrl = value => {
    try {
      const raw = String(value || '').trim();
      if (!raw) return null;
      const parsed = new URL(raw, location.href);
      if (!['http:', 'https:', 'mailto:'].includes(parsed.protocol)) return null;
      return parsed.href;
    } catch (_) {
      return null;
    }
  };
  const isEditing = element => element instanceof Element &&
    !!element.closest('input, textarea, select, [contenteditable="true"]');

  /* Toast feedback --------------------------------------------------------- */

  const toastElement = document.getElementById('toast');
  let toastTimer = 0;
  const showToast = (message, error = false) => {
    if (!toastElement) return;
    window.clearTimeout(toastTimer);
    toastElement.textContent = message;
    toastElement.dataset.kind = error ? 'error' : 'info';
    toastElement.hidden = false;
    toastTimer = window.setTimeout(() => { toastElement.hidden = true; }, 2800);
  };

  const rootNotePath = () => {
    if (location.pathname !== '/') return null;
    return document.querySelector('.layout[data-note-path]')?.dataset.notePath || null;
  };
  const currentNotePath = () => {
    const path = location.pathname;
    if (path.startsWith('/note/')) return path.slice('/note/'.length);
    if (path.startsWith('/file/') && path.toLowerCase().endsWith('.md')) return path.slice('/file/'.length);
    return rootNotePath();
  };

  const currentFilePath = () => {
    const path = location.pathname;
    for (const prefix of ['/note/', '/file/', '/image/', '/base/', '/canvas/']) {
      if (path.startsWith(prefix)) return path.slice(prefix.length);
    }
    return rootNotePath();
  };

  const syncDownloadButton = () => {
    const button = document.getElementById('download-current');
    if (!button) return;
    const available = !!currentFilePath();
    button.hidden = !available;
    button.disabled = !available;
    if (available) {
      button.title = 'Download current note or file';
      button.setAttribute('aria-label', button.title);
    }
  };

  const downloadCurrentFile = () => {
    const encoded = currentFilePath();
    if (!encoded) {
      showToast('Open a note or file before downloading it.', true);
      return;
    }
    const link = document.createElement('a');
    link.href = '/download/' + encoded;
    link.download = '';
    link.style.display = 'none';
    document.body.append(link);
    link.click();
    link.remove();
    showToast('Download started.');
  };

  const apiPost = (path, body) => fetch(path, {
    method: 'POST',
    headers: {
      'X-VaultLite-Token': runtimeToken,
      ...(body ? { 'Content-Type': 'application/json' } : {})
    },
    body: body ? JSON.stringify(body) : undefined
  });
  const apiJson = async (path, body) => {
    const response = await apiPost(path, body);
    let data = {};
    try { data = await response.json(); } catch (_) { /* plain error */ }
    if (!response.ok) throw new Error(data.error || ('Request failed (' + response.status + ')'));
    return data;
  };

  const copyText = async text => {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      await navigator.clipboard.writeText(text);
      return;
    }
    const area = document.createElement('textarea');
    area.value = text;
    area.setAttribute('readonly', '');
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.append(area);
    area.select();
    document.execCommand('copy');
    area.remove();
  };

  const copyNote = async () => {
    const encoded = currentNotePath();
    if (!encoded) {
      showToast('Open a Markdown note before copying it.', true);
      return;
    }
    try {
      const response = await fetch('/raw/' + encoded, { cache: 'no-store' });
      if (!response.ok) throw new Error('Unable to read note');
      await copyText(await response.text());
      showToast('Note copied to clipboard.');
    } catch (_) {
      showToast('Could not copy this note.', true);
    }
  };

  const openInObsidian = () => {
    const encoded = currentNotePath();
    if (!encoded) {
      showToast('Open a Markdown note before using Obsidian.', true);
      return;
    }
    if (!vaultName) {
      showToast('Vault name is unavailable.', true);
      return;
    }
    let file = encoded;
    try { file = decodeURIComponent(encoded); } catch (_) { /* keep encoded */ }
    file = file.replace(/\.md$/i, '');
    const uri = 'obsidian://open?vault=' + encodeURIComponent(vaultName) + '&file=' + encodeURIComponent(file);
    window.location.href = uri;
    showToast('Opening note in Obsidian…');
  };

  const exitApp = async () => {
    if (editSaving()) {
      showToast('Wait for the save to finish before exiting.', true);
      return;
    }
    if (!window.confirm('Exit VaultLite and stop the local server?')) return;
    if (editDirty() && !window.confirm('Discard unsaved changes and exit?')) return;
    try {
      const response = await apiPost('/api/quit');
      if (!response.ok) throw new Error('The server refused to exit.');
    } catch (_) {
      showToast('Could not stop the server.', true);
      return;
    }
    if (editDirty()) leaveNoteEdit(false);
    window.clearTimeout(revisionTimer);
    revisionTimer = 0;
    document.body.innerHTML = '<main class="exit-screen"><h1>VaultLite has stopped</h1><p>You can close this tab.</p></main>';
  };

  const openConfigFolder = async () => {
    try {
      const response = await apiPost('/api/open-config-folder');
      if (!response.ok) throw new Error('Unable to open folder');
      showToast('Opened the VaultLite config folder.');
    } catch (_) {
      showToast('Could not open the config folder.', true);
    }
  };

  /* Theme and color palettes ------------------------------------------------ */

  const paletteVars = ['bg', 'panel', 'fg', 'muted', 'line', 'accent', 'code', 'hover', 'bold-color', 'italic-color', 'strike-color', 'link-color', 'h1-color', 'h2-color', 'h3-color', 'h4-color', 'h5-color', 'h6-color'];
  const palettes = {
    'default': { light: ['#ffffff', '#fafafa', '#222222', '#777777', '#e7e7e7', '#526fe5', '#f3f4f6', '#f1f3f8', '#334b91', '#8a4e91', '#888888', '#365fc8', '#334b91', '#3d5fa5', '#496da8', '#607da8', '#66788d', '#77808b'], dark: ['#171819', '#1d1f21', '#e6e6e6', '#a0a0a0', '#343638', '#9aafff', '#24272a', '#282b2e', '#b9c8ff', '#e2b8e8', '#999999', '#a8bbff', '#c2d0ff', '#b4c6f5', '#a9c0e9', '#a6b7d5', '#b2bfd1', '#c0c7d0'] },
    'nord': { light: ['#eceff4', '#e5e9f0', '#2e3440', '#616e88', '#d8dee9', '#5e81ac', '#e5e9f0', '#d8dee9', '#3b4252', '#b06b9d', '#7b8498', '#4c6f91', '#3b4252', '#4c566a', '#5e6b82', '#687a96', '#7888a0', '#8895a8'], dark: ['#2e3440', '#3b4252', '#eceff4', '#aeb9cc', '#4c566a', '#88c0d0', '#434c5e', '#434c5e', '#ebcb8b', '#b48ead', '#9aa5b8', '#88c0d0', '#88c0d0', '#81a1c1', '#8fbcbb', '#a3be8c', '#d08770', '#e5e9f0'] },
    'dracula': { light: ['#f8f8f2', '#eeeeeb', '#282a36', '#666477', '#dedee5', '#7652b5', '#eeeeeb', '#e3e1ef', '#59428c', '#a14e83', '#777777', '#6441a5', '#6441a5', '#7652b5', '#8b5fbf', '#a16ac0', '#78618d', '#686078'], dark: ['#282a36', '#343746', '#f8f8f2', '#a9a6b8', '#44475a', '#bd93f9', '#343746', '#44475a', '#f1fa8c', '#ff79c6', '#a9a6b8', '#8be9fd', '#ff79c6', '#bd93f9', '#8be9fd', '#50fa7b', '#ffb86c', '#f8f8f2'] },
    'catppuccin': { light: ['#eff1f5', '#e6e9ef', '#4c4f69', '#7c7f93', '#ccd0da', '#8839ef', '#e6e9ef', '#dce0e8', '#1e66f5', '#ea76cb', '#8c8fa1', '#1e66f5', '#8839ef', '#7287fd', '#04a5e5', '#179299', '#40a02b', '#df8e1d'], dark: ['#1e1e2e', '#181825', '#cdd6f4', '#a6adc8', '#45475a', '#cba6f7', '#313244', '#313244', '#f9e2af', '#f5c2e7', '#9399b2', '#89b4fa', '#cba6f7', '#b4befe', '#89dceb', '#94e2d5', '#a6e3a1', '#f9e2af'] },
    'gruvbox': { light: ['#fbf1c7', '#f2e5bc', '#3c3836', '#7c6f64', '#d5c4a1', '#af3a03', '#f2e5bc', '#ebdbb2', '#076678', '#8f3f71', '#928374', '#076678', '#9d0006', '#b57614', '#79740e', '#427b58', '#076678', '#8f3f71'], dark: ['#282828', '#3c3836', '#ebdbb2', '#a89984', '#504945', '#fabd2f', '#3c3836', '#504945', '#fabd2f', '#d3869b', '#928374', '#83a598', '#fb4934', '#fabd2f', '#b8bb26', '#8ec07c', '#83a598', '#d3869b'] },
    'solarized': { light: ['#fdf6e3', '#eee8d5', '#586e75', '#839496', '#ddd6c1', '#268bd2', '#eee8d5', '#eee8d5', '#b58900', '#d33682', '#93a1a1', '#268bd2', '#b58900', '#cb4b16', '#859900', '#2aa198', '#268bd2', '#6c71c4'], dark: ['#002b36', '#073642', '#eee8d5', '#93a1a1', '#586e75', '#268bd2', '#073642', '#073642', '#b58900', '#d33682', '#657b83', '#268bd2', '#b58900', '#cb4b16', '#859900', '#2aa198', '#268bd2', '#6c71c4'] },
    'tokyo-night': { light: ['#e1e2e7', '#d5d6db', '#343b58', '#697098', '#c4c8da', '#34548a', '#d5d6db', '#c8cbe0', '#34548a', '#9854a6', '#777f9b', '#34548a', '#34548a', '#485eaf', '#5a6da8', '#4c7899', '#6b6fa5', '#777f9b'], dark: ['#1a1b26', '#24283b', '#c0caf5', '#9aa5ce', '#3b4261', '#7aa2f7', '#24283b', '#292e42', '#e0af68', '#bb9af7', '#7982a9', '#7dcfff', '#7aa2f7', '#bb9af7', '#7dcfff', '#9ece6a', '#e0af68', '#c0caf5'] },
    'rose-pine': { light: ['#faf4ed', '#f2e9e1', '#575279', '#797593', '#dfdad9', '#907aa9', '#f2e9e1', '#f2e9e1', '#286983', '#d7827e', '#9893a5', '#56949f', '#907aa9', '#286983', '#ea9d34', '#56949f', '#d7827e', '#797593'], dark: ['#191724', '#1f1d2e', '#e0def4', '#908caa', '#403d52', '#c4a7e7', '#26233a', '#26233a', '#f6c177', '#ebbcba', '#6e6a86', '#c4a7e7', '#c4a7e7', '#9ccfd8', '#f6c177', '#ebbcba', '#31748f', '#e0def4'] }
  };
  const settingsDialog = document.getElementById('settings-dialog');
  const settingsToggle = document.getElementById('settings-toggle');
  const settingsClose = document.getElementById('settings-close');
  const settingsDone = document.getElementById('settings-done');
  const settingsShortcuts = document.getElementById('settings-shortcuts');
  const settingsShowHidden = document.getElementById('settings-show-hidden');
  const settingsPaletteSelect = document.getElementById('settings-palette');
  const settingsThemeInputs = () => Array.from(document.querySelectorAll('input[name="settings-theme"]'));
  let settingsPreviousFocus = null;
  let showHidden = store.get('show-hidden') === '1';
  const syncShowHiddenControls = () => {
    body.classList.toggle('show-hidden', showHidden);
    if (settingsShowHidden) settingsShowHidden.checked = showHidden;
  };
  const applyShowHidden = value => {
    showHidden = !!value;
    store.set('show-hidden', showHidden ? '1' : '0');
    syncShowHiddenControls();
    document.dispatchEvent(new CustomEvent('vaultlite-show-hidden'));
  };
  syncShowHiddenControls();

  const activePalette = () => store.get('palette') || 'default';
  const applyPalette = name => {
    const chosen = palettes[name] ? name : 'default';
    const palette = palettes[chosen];
    const values = palette[root.dataset.theme === 'dark' ? 'dark' : 'light'];
    values.forEach((value, index) => root.style.setProperty('--' + paletteVars[index], value));
    store.set('palette', chosen);
    if (settingsPaletteSelect) settingsPaletteSelect.value = chosen;
    document.querySelectorAll('[data-palette]').forEach(button => {
      button.setAttribute('aria-pressed', String(button.dataset.palette === chosen));
    });
  };
  const syncThemeControls = () => {
    const theme = root.dataset.theme === 'dark' ? 'dark' : 'light';
    settingsThemeInputs().forEach(input => { input.checked = input.value === theme; });
  };
  const setTheme = theme => {
    const chosen = theme === 'light' ? 'light' : 'dark';
    root.dataset.theme = chosen;
    store.set('theme', chosen);
    syncThemeControls();
    applyPalette(activePalette());
  };
  setTheme(root.dataset.theme === 'dark' ? 'dark' : 'light');

  const openSettings = (focusPalette = false) => {
    if (!settingsDialog) return;
    const commandPaletteElement = document.getElementById('command-palette');
    if (commandPaletteElement && !commandPaletteElement.hidden) {
      commandPaletteElement.hidden = true;
      body.classList.remove('command-open');
    }
    const archiveDialog = document.getElementById('archive-dialog');
    if (archiveDialog && !archiveDialog.hidden) {
      // Archive dialog close logic is installed later in the script.
      const archiveCancel = document.getElementById('archive-cancel');
      if (archiveCancel) archiveCancel.click();
    }
    settingsPreviousFocus = document.activeElement;
    syncThemeControls();
    if (settingsShowHidden) settingsShowHidden.checked = showHidden;
    if (settingsPaletteSelect) settingsPaletteSelect.value = activePalette();
    settingsDialog.hidden = false;
    body.classList.add('settings-open');
    if (focusPalette && settingsPaletteSelect) settingsPaletteSelect.focus();
    else if (settingsClose) settingsClose.focus();
  };
  const closeSettings = () => {
    if (!settingsDialog || settingsDialog.hidden) return;
    settingsDialog.hidden = true;
    body.classList.remove('settings-open');
    if (settingsPreviousFocus && settingsPreviousFocus.isConnected) settingsPreviousFocus.focus();
    settingsPreviousFocus = null;
  };
  if (settingsClose) settingsClose.addEventListener('click', closeSettings);
  if (settingsDone) settingsDone.addEventListener('click', closeSettings);
  if (settingsDialog) {
    settingsDialog.addEventListener('mousedown', event => {
      if (event.target === settingsDialog) closeSettings();
    });
  }
  settingsThemeInputs().forEach(input => input.addEventListener('change', () => {
    if (input.checked) setTheme(input.value);
  }));
  if (settingsPaletteSelect) settingsPaletteSelect.addEventListener('change', () => {
    applyPalette(settingsPaletteSelect.value);
  });
  if (settingsShowHidden) settingsShowHidden.addEventListener('change', () => {
    applyShowHidden(settingsShowHidden.checked);
  });

  /* Sidebars --------------------------------------------------------------- */

  const navBackdrop = document.getElementById('nav-backdrop');
  const tocBackdrop = document.getElementById('toc-backdrop');
  let rightSidebar = null;
  const leftSidebar = {
    hidden() { return root.dataset.navHidden === 'true'; },
    set(hidden, persist = true) {
      if (!hidden && mobileQuery.matches && rightSidebar) rightSidebar.set(true, false);
      root.dataset.navHidden = String(hidden);
      if (persist && !mobileQuery.matches) {
        store.set('sidebar-hidden', hidden ? '1' : '0');
      }
      this.sync();
    },
    toggle() { this.set(!this.hidden()); },
    sync() {
      const drawerOpen = mobileQuery.matches && !this.hidden();
      body.classList.toggle('nav-drawer-open', drawerOpen);
      if (navBackdrop) navBackdrop.hidden = !drawerOpen;
    }
  };
  rightSidebar = {
    available() { return !!document.querySelector('.layout > aside'); },
    hidden() { return root.dataset.rightHidden === 'true'; },
    set(hidden, persist = true) {
      if (!hidden && mobileQuery.matches && !leftSidebar.hidden()) leftSidebar.set(true);
      root.dataset.rightHidden = String(hidden);
      if (persist && !mobileQuery.matches) {
        store.set('right-sidebar-hidden', hidden ? '1' : '0');
      }
      this.sync();
    },
    toggle() {
      if (!this.available()) return;
      this.set(!this.hidden());
    },
    sync() {
      const available = this.available();
      const hidden = this.hidden();
      const drawerOpen = mobileQuery.matches && available && !hidden;
      body.classList.toggle('has-toc', available);
      body.classList.toggle('toc-drawer-open', drawerOpen);
      if (tocBackdrop) tocBackdrop.hidden = !drawerOpen;
      // The far-right toolbar button toggles the panel in both directions, so
      // it stays visible wherever a table of contents exists.
      const button = document.getElementById('show-right-sidebar');
      if (button) {
        button.hidden = !available;
        button.title = hidden ? 'Show right sidebar' : 'Hide right sidebar';
        button.setAttribute('aria-label', button.title);
        button.setAttribute('aria-pressed', String(!hidden));
        const icon = button.querySelector('use');
        if (icon) icon.setAttribute('href', hidden ? '#i-panel-right' : '#i-panel-right-close');
      }
      const hide = document.getElementById('hide-right-sidebar');
      if (hide) hide.setAttribute('aria-expanded', String(!hidden));
    }
  };
  leftSidebar.sync();
  rightSidebar.sync();
  if (navBackdrop) navBackdrop.addEventListener('click', () => leftSidebar.set(true));
  if (tocBackdrop) tocBackdrop.addEventListener('click', () => rightSidebar.set(true));

  /* Right sidebar width and level-1-only mode ------------------------------- */

  let tocWidth = clamp(Number(store.get('toc-width')) || 312, 160, 520);
  const setTocWidth = value => {
    tocWidth = clamp(value, 160, 520);
    root.style.setProperty('--toc-width', tocWidth + 'px');
    store.set('toc-width', String(tocWidth));
  };
  setTocWidth(tocWidth);

  let tocLevelOne = store.get('toc-level-one') === '1';
  // Assigned by setupToc, which owns the outline's collapsed state.
  let applyTocLevelOneState = null;
  const syncTocControls = () => {
    document.querySelectorAll('.layout > aside').forEach(aside => aside.classList.toggle('toc-level-one', tocLevelOne));
    document.querySelectorAll('[data-toc-level-one]').forEach(button => {
      button.setAttribute('aria-pressed', String(tocLevelOne));
      button.title = tocLevelOne ? 'Expand all headings' : 'Collapse all headings to level 1';
      button.setAttribute('aria-label', button.title);
    });
  };
  const setTocLevelOne = value => {
    tocLevelOne = !!value;
    store.set('toc-level-one', tocLevelOne ? '1' : '0');
    syncTocControls();
    if (applyTocLevelOneState) applyTocLevelOneState();
  };
  syncTocControls();

  /* File tree: compact, persisted folders, fuzzy filter --------------------- */

  let folders = [];
  let foldersBeforeSearch = null;
  const fileLinkByPath = new Map();
  let activeFileLink = null;
  function saveFolderState() {
    if (search.value.trim()) return;
    const state = {};
    folders.forEach(folder => { state[folder.dataset.path] = folder.open; });
    store.set('folder-state', JSON.stringify(state));
  }
  const collapseFolders = () => {
    folders.forEach(folder => { folder.open = false; });
    saveFolderState();
  };
  const expandFolders = () => {
    folders.forEach(folder => { folder.open = true; });
    saveFolderState();
  };

  /* Fuzzy search: matches the whole filename, tolerates typos, and ranks the
     best matches first instead of merely filtering the tree. */

  const normalizeSearchText = value => String(value || '')
    .normalize('NFD')
    .replace(/\p{Diacritic}/gu, '')
    .toLocaleLowerCase();
  const normalizeSearchTokens = value => normalizeSearchText(value).split(/\s+/).filter(Boolean);
  const searchWords = text => text.split(/[^\p{L}\p{N}]+/u);

  const editDistanceWithin = (a, b, limit) => {
    if (a === b) return 0;
    if (Math.abs(a.length - b.length) > limit) return limit + 1;
    let previous = Array.from({ length: b.length + 1 }, (_, i) => i);
    for (let i = 1; i <= a.length; i++) {
      const current = Array(b.length + 1).fill(limit + 1);
      current[0] = i;
      const start = Math.max(1, i - limit);
      const end = Math.min(b.length, i + limit);
      let rowMin = current[0];
      for (let j = start; j <= end; j++) {
        current[j] = Math.min(current[j - 1] + 1, previous[j] + 1, previous[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
        rowMin = Math.min(rowMin, current[j]);
      }
      if (rowMin > limit) return limit + 1;
      previous = current;
    }
    return previous[b.length];
  };
  const subsequenceSpan = (needle, haystack) => {
    let at = 0;
    let start = -1;
    let end = -1;
    for (let i = 0; i < haystack.length && at < needle.length; i++) {
      if (haystack[i] === needle[at]) {
        if (start === -1) start = i;
        at++;
        end = i;
      }
    }
    return at === needle.length ? [start, end] : null;
  };
  const searchTokenScore = (token, text, words) => {
    if (!token) return 0;
    const direct = text.indexOf(token);
    if (direct !== -1) {
      const atWordStart = direct === 0 || !/[\p{L}\p{N}]/u.test(text[direct - 1]);
      return 90 + (atWordStart ? 35 : 0) + (token.length / Math.max(1, text.length)) * 50 - Math.min(direct, 40);
    }
    const span = subsequenceSpan(token, text);
    if (span) {
      const [start, end] = span;
      return 45 - (end - start - token.length) * 2.5 - start * 0.5;
    }
    const threshold = token.length < 4 ? 1 : token.length < 7 ? 2 : 3;
    let best = -Infinity;
    for (const word of words) {
      if (!word || Math.abs(word.length - token.length) > threshold) continue;
      const distance = editDistanceWithin(token, word, threshold);
      if (distance <= threshold) best = Math.max(best, 25 - distance * 8);
    }
    return best;
  };
  // Query tokens and normalized words are prepared once per search instead of
  // being recomputed for every file in the tree.
  const fuzzyScoreTokens = (tokens, name, path, nameWords, pathWords) => {
    if (!tokens.length) return 0;
    let total = 0;
    for (const token of tokens) {
      // Folder names are searchable too, but filename matches rank higher.
      const best = Math.max(searchTokenScore(token, name, nameWords), searchTokenScore(token, path, pathWords) - 15);
      if (best === -Infinity) return -Infinity;
      total += best;
    }
    return total;
  };

  const prepareTreeIndex = container => {
    const nodes = Array.from(container.children);
    container._vaultNodes = nodes;
    nodes.forEach((child, index) => {
      child._vaultOrder = index;
      if (child.matches('details.folder')) {
        const children = child.querySelector(':scope > .folder-children');
        child._vaultChildren = children || null;
        if (children) prepareTreeIndex(children);
      }
    });
  };
  const syncActiveFile = () => {
    if (activeFileLink) activeFileLink.classList.remove('active');
    let current = location.pathname;
    if (current.startsWith('/file/') && current.toLowerCase().endsWith('.md')) current = current.replace(/^\/file\//, '/note/');
    if (current === '/') {
      const rootPath = rootNotePath();
      if (rootPath) current = '/note/' + rootPath;
    }
    activeFileLink = fileLinkByPath.get(current) || null;
    if (activeFileLink) {
      activeFileLink.classList.add('active');
      activeFileLink.scrollIntoView({ block: 'nearest' });
    }
    syncDownloadButton();
  };
  const setSearchVisibility = (node, visible) => {
    const display = visible ? '' : 'none';
    if (node._searchDisplay === display) return;
    node._searchDisplay = display;
    node.style.display = display;
  };
  const sortChildren = (container, byScore) => {
    const children = container._vaultNodes || Array.from(container.children);
    const ordered = byScore
      ? children.slice().sort((a, b) => {
          const difference = (b._matchScore ?? -Infinity) - (a._matchScore ?? -Infinity);
          return difference || a._vaultOrder - b._vaultOrder;
        })
      : children;
    const current = container.children;
    let sameOrder = current.length === ordered.length;
    if (sameOrder) {
      for (let index = 0; index < ordered.length; index++) {
        if (current[index] !== ordered[index]) { sameOrder = false; break; }
      }
    }
    if (sameOrder) return;
    const fragment = document.createDocumentFragment();
    ordered.forEach(child => fragment.append(child));
    container.append(fragment);
  };
  const scoreNode = (node, query, tokens) => {
    if (node.matches('a.file')) {
      node._matchScore = query ? fuzzyScoreTokens(tokens, node._vaultName, node._vaultPath, node._vaultNameWords, node._vaultPathWords) : 0;
      setSearchVisibility(node, !query || node._matchScore !== -Infinity);
      return node._matchScore;
    }
    if (node.matches('details.folder')) {
      const children = node._vaultChildren !== undefined ? node._vaultChildren : node.querySelector(':scope > .folder-children');
      let best = query ? -Infinity : 0;
      if (children) {
        const childNodes = children._vaultNodes || Array.from(children.children);
        for (const child of childNodes) {
          const score = scoreNode(child, query, tokens);
          if (score > best) best = score;
        }
        sortChildren(children, !!query);
      }
      node._matchScore = best;
      setSearchVisibility(node, !query || best !== -Infinity);
      if (query && best !== -Infinity && !node.open) node.open = true;
      return best;
    }
    return query ? -Infinity : 0;
  };
  const isServerSearchQuery = value => {
    const query = String(value || '');
    if (/(^|\s)(?:file|path|tag|content|task|task-todo|task-done|line|block|section|match-case|ignore-case):/i.test(query)) return true;
    if (/(^|\s)(?:AND|OR)(?=\s|$)/.test(query)) return true;
    if (/(^|\s)\|(?=\s|$)/.test(query)) return true;
    if (/(^|\s)-[^\s(]/.test(query)) return true;
    if (/(^|\s)\/[^\n]+\/[a-z]*(\s|$)/i.test(query)) return true;
    return false;
  };
  const applySearch = () => {
    const rawQuery = search.value.trim();
    const query = isServerSearchQuery(rawQuery) ? '' : rawQuery;
    const tokens = normalizeSearchTokens(query);
    if (!query) {
      if (foldersBeforeSearch) {
        folders.forEach(folder => {
          if (foldersBeforeSearch.has(folder)) folder.open = foldersBeforeSearch.get(folder);
        });
      }
      foldersBeforeSearch = null;
    } else if (!foldersBeforeSearch) {
      foldersBeforeSearch = new Map(folders.map(folder => [folder, folder.open]));
    }
    const rootNodes = tree._vaultNodes || Array.from(tree.children);
    for (const node of rootNodes) scoreNode(node, query, tokens);
    sortChildren(tree, !!query);
  };

  /* Full-text note search. The server keeps an incrementally refreshed plain
     text index so queries only scan memory; filename fuzzy matching still runs
     locally in the tree at the same time. */

  const contentSearchPanel = document.getElementById('content-search-results');
  const searchRow = document.getElementById('vault-search-row');
  const searchToggle = document.getElementById('vault-search-toggle');
  let contentSearchEnabled = store.get('content-search-enabled') === '1';
  let contentSearchToken = 0;
  let contentSearchTimer = 0;
  let contentSearchResults = [];
  let contentSearchTerms = [];
  const escapeRegExp = value => value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const appendHighlighted = (parent, text, tokens) => {
    if (!tokens.length) {
      parent.append(document.createTextNode(text));
      return;
    }
    const pattern = new RegExp('(' + tokens.slice().sort((a, b) => b.length - a.length).map(escapeRegExp).join('|') + ')', 'giu');
    let last = 0;
    let match;
    while ((match = pattern.exec(text))) {
      if (match.index > last) parent.append(document.createTextNode(text.slice(last, match.index)));
      const mark = document.createElement('mark');
      mark.textContent = match[0];
      parent.append(mark);
      last = match.index + match[0].length;
      if (!match[0].length) pattern.lastIndex++;
    }
    if (last < text.length) parent.append(document.createTextNode(text.slice(last)));
  };
  const clearContentSearch = () => {
    contentSearchToken++;
    window.clearTimeout(contentSearchTimer);
    contentSearchResults = [];
    contentSearchTerms = [];
    if (contentSearchPanel) {
      contentSearchPanel.hidden = true;
      contentSearchPanel.replaceChildren();
    }
  };
  const renderContentSearch = (query, data) => {
    if (!contentSearchPanel || !contentSearchEnabled) return;
    contentSearchResults = Array.isArray(data.results) ? data.results : [];
    contentSearchTerms = Array.isArray(data.terms)
      ? data.terms.map(String).filter(Boolean)
      : normalizeSearchTokens(query);
    contentSearchPanel.replaceChildren();
    if (!contentSearchResults.length) {
      const empty = document.createElement('div');
      empty.className = 'search-results-empty';
      empty.textContent = 'No note content matches';
      contentSearchPanel.append(empty);
      contentSearchPanel.hidden = false;
      return;
    }
    const heading = document.createElement('div');
    heading.className = 'search-results-heading';
    heading.textContent = contentSearchResults.length + (contentSearchResults.length === 1 ? ' content match' : ' content matches');
    contentSearchPanel.append(heading);
    const tokens = contentSearchTerms;
    for (const result of contentSearchResults) {
      const link = document.createElement('a');
      link.className = 'search-result';
      link.href = typeof result.route === 'string' ? result.route : '/';
      const title = document.createElement('span');
      title.className = 'search-result-title';
      appendHighlighted(title, String(result.title || result.path || ''), tokens);
      const path = document.createElement('span');
      path.className = 'search-result-path';
      path.textContent = String(result.path || '');
      const snippet = document.createElement('span');
      snippet.className = 'search-result-snippet';
      appendHighlighted(snippet, String(result.snippet || ''), tokens);
      link.append(title, path, snippet);
      contentSearchPanel.append(link);
    }
    contentSearchPanel.hidden = false;
  };
  const runContentSearch = async (query, attempt = 0) => {
    if (!contentSearchEnabled) {
      clearContentSearch();
      return;
    }
    const token = ++contentSearchToken;
    if (!query) {
      clearContentSearch();
      return;
    }
    try {
      const response = await fetch('/search?q=' + encodeURIComponent(query), { cache: 'no-store' });
      if (token !== contentSearchToken || !contentSearchEnabled || search.value.trim() !== query) return;
      if (response.status === 202) {
        if (attempt < 300) {
          window.setTimeout(() => {
            if (token === contentSearchToken && contentSearchEnabled) runContentSearch(query, attempt + 1);
          }, 200);
          return;
        }
        if (token === contentSearchToken) renderContentSearch(query, { results: [] });
        return;
      }
      if (!response.ok) {
        renderContentSearch(query, { results: [] });
        return;
      }
      const data = await response.json();
      if (token !== contentSearchToken || !contentSearchEnabled) return;
      renderContentSearch(query, data);
    } catch (_) {
      if (token === contentSearchToken && contentSearchEnabled) renderContentSearch(query, { results: [] });
    }
  };
  const scheduleContentSearch = () => {
    window.clearTimeout(contentSearchTimer);
    if (!contentSearchEnabled) return;
    const query = search.value.trim();
    if (!query) {
      clearContentSearch();
      return;
    }
    contentSearchTimer = window.setTimeout(() => runContentSearch(query), 110);
  };

  let searchTimer = 0;
  let searchFrame = 0;
  const cancelScheduledTreeSearch = () => {
    window.clearTimeout(searchTimer);
    searchTimer = 0;
    if (searchFrame) {
      window.cancelAnimationFrame(searchFrame);
      searchFrame = 0;
    }
  };
  const syncContentSearchVisibility = () => {
    if (searchRow) searchRow.hidden = false;
    if (searchToggle) {
      searchToggle.setAttribute('aria-pressed', String(contentSearchEnabled));
      searchToggle.title = contentSearchEnabled
        ? 'Hide vault text search results'
        : 'Show vault text search results';
      searchToggle.setAttribute('aria-label', searchToggle.title);
    }
  };
  const setContentSearchVisible = (visible, persist = true, focus = false) => {
    contentSearchEnabled = !!visible;
    if (persist) store.set('content-search-enabled', contentSearchEnabled ? '1' : '0');
    if (!contentSearchEnabled) {
      window.clearTimeout(contentSearchTimer);
      clearContentSearch();
    } else if (search.value.trim()) {
      scheduleContentSearch();
    }
    syncContentSearchVisibility();
    if (contentSearchEnabled && focus) {
      window.requestAnimationFrame(() => {
        search.focus();
        search.select();
      });
    }
  };
  if (searchToggle) searchToggle.addEventListener('click', () => {
    setContentSearchVisible(!contentSearchEnabled, true, !contentSearchEnabled);
  });
  setContentSearchVisible(contentSearchEnabled, false, false);

  const setupTree = () => {
    folders = Array.from(tree.querySelectorAll('details.folder'));
    foldersBeforeSearch = null;
    const folderState = store.json('folder-state', {});
    folders.forEach(folder => {
      if (Object.prototype.hasOwnProperty.call(folderState, folder.dataset.path)) {
        folder.open = !!folderState[folder.dataset.path];
      }
      folder.addEventListener('toggle', saveFolderState);
    });
    prepareTreeIndex(tree);
    fileLinkByPath.clear();
    tree.querySelectorAll('a.file').forEach(node => {
      node._vaultName = normalizeSearchText(node.dataset.name);
      node._vaultPath = normalizeSearchText(node.dataset.path);
      node._vaultNameWords = searchWords(node._vaultName);
      node._vaultPathWords = searchWords(node._vaultPath);
      let path = new URL(node.href, location.href).pathname;
      if (path.startsWith('/file/') && path.toLowerCase().endsWith('.md')) path = path.replace(/^\/file\//, '/note/');
      fileLinkByPath.set(path, node);
    });
    syncActiveFile();
    if (search.value.trim()) applySearch();
  };
  const tagPanel = document.getElementById('tag-panel');
  const tagList = document.getElementById('tag-list');
  const tagsToggle = document.getElementById('tags-toggle');
  let tagsVisible = false;
  const syncTagsPanel = () => {
    if (tagPanel) tagPanel.hidden = !tagsVisible;
    if (tagsToggle) {
      tagsToggle.setAttribute('aria-pressed', String(tagsVisible));
      tagsToggle.title = tagsVisible ? 'Hide tags' : 'Show tags';
      tagsToggle.setAttribute('aria-label', tagsToggle.title);
    }
  };
  const setTagsVisible = visible => {
    tagsVisible = !!visible;
    if (tagsVisible) {
      if (tagPanel) tagPanel.open = true;
      leftSidebar.set(false);
    }
    syncTagsPanel();
  };
  const toggleTagsPanel = () => setTagsVisible(!tagsVisible);
  if (tagsToggle) tagsToggle.addEventListener('click', toggleTagsPanel);
  syncTagsPanel();
  const loadTags = async () => {
    if (!tagList) return;
    try {
      const response = await fetch('/tags-data', { cache: 'no-store' });
      if (!response.ok) throw new Error('Unable to load tags');
      const data = await response.json();
      const tags = Array.isArray(data.tags) ? data.tags : [];
      tagList.replaceChildren();
      if (!tags.length) {
        const empty = document.createElement('span');
        empty.className = 'muted';
        empty.textContent = 'No tags yet';
        tagList.append(empty);
        return;
      }
      for (const item of tags) {
        const tag = String(item.tag || '');
        if (!tag) continue;
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'tag-item';
        button.dataset.tag = tag;
        button.title = 'Search tag #' + tag;
        const label = document.createElement('span');
        label.textContent = '#' + tag;
        const count = document.createElement('span');
        count.className = 'tag-count';
        count.textContent = String(item.count || 0);
        button.append(label, count);
        tagList.append(button);
      }
    } catch (_) {
      tagList.replaceChildren();
      const empty = document.createElement('span');
      empty.className = 'muted';
      empty.textContent = 'Unable to load tags';
      tagList.append(empty);
    }
  };
  const refreshTree = async () => {
    try {
      const response = await fetch('/fragment/nav', { cache: 'no-store' });
      if (!response.ok) return;
      const html = await response.text();
      tree.innerHTML = html;
      setupTree();
      loadTags();
    } catch (_) { /* keep the current tree */ }
  };
  const enhanceTables = rootNode => {
    if (!rootNode) return;
    rootNode.querySelectorAll('article table').forEach(table => {
      if (table.dataset.enhanced === 'true') return;
      table.dataset.enhanced = 'true';
      let columns = 0;
      for (const row of Array.from(table.rows)) {
        columns = Math.max(columns, row.cells.length);
      }
      table.classList.toggle('wide-table', columns > 2);
      const parent = table.parentElement;
      if (!parent || !parent.classList.contains('table-scroll')) {
        const wrapper = document.createElement('div');
        wrapper.className = 'table-scroll';
        parent?.insertBefore(wrapper, table);
        wrapper.append(table);
      }
    });
  };
  const decorateTags = rootNode => {
    if (!rootNode) return;
    const walker = document.createTreeWalker(rootNode, NodeFilter.SHOW_TEXT, {
      acceptNode(node) {
        const parent = node.parentElement;
        if (!parent) return NodeFilter.FILTER_REJECT;
        if (parent.closest('a, code, pre, script, style, textarea, button, svg, .tag-link, .toc-label, .note-embed-title, .markdown-embed-link, .note-embed-body :is(h1, h2, h3, h4, h5, h6), .properties, .search-results')) {
          return NodeFilter.FILTER_REJECT;
        }
        return node.nodeValue && node.nodeValue.includes('#') ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT;
      }
    });
    const nodes = [];
    while (walker.nextNode()) nodes.push(walker.currentNode);
    const pattern = /(^|[\s([{>])#([\p{L}\p{N}_\-/]*[\p{L}_\-][\p{L}\p{N}_\-/]*)/gu;
    for (const node of nodes) {
      const text = node.nodeValue;
      let match;
      let last = 0;
      let changed = false;
      const fragment = document.createDocumentFragment();
      while ((match = pattern.exec(text))) {
        if (match.index > last) fragment.append(document.createTextNode(text.slice(last, match.index)));
        if (match[1]) fragment.append(document.createTextNode(match[1]));
        const tag = match[2].replace(/^\/+|\/+$/g, '');
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'tag-link';
        button.dataset.tag = tag.toLowerCase();
        button.textContent = '#' + tag;
        button.title = 'Search tag #' + tag.toLowerCase();
        fragment.append(button);
        changed = true;
        last = match.index + match[0].length;
      }
      if (!changed) continue;
      if (last < text.length) fragment.append(document.createTextNode(text.slice(last)));
      node.parentNode.replaceChild(fragment, node);
    }
  };
  setupTree();
  loadTags();

  search.addEventListener('input', () => {
    const query = search.value.trim();
    cancelScheduledTreeSearch();
    if (!query) {
      applySearch();
      clearContentSearch();
      return;
    }
    // Keep the current results panel visible while typing; only empty queries
    // hide it. Tree filtering and network content search debounce separately.
    searchTimer = window.setTimeout(() => {
      searchTimer = 0;
      searchFrame = window.requestAnimationFrame(() => {
        searchFrame = 0;
        applySearch();
      });
    }, 45);
    if (contentSearchEnabled) scheduleContentSearch();
    else clearContentSearch();
  });
  search.addEventListener('keydown', event => {
    if (event.isComposing) return;
    if (event.key === 'Escape') {
      cancelScheduledTreeSearch();
      search.value = '';
      applySearch();
      clearContentSearch();
      search.blur();
    } else if (event.key === 'Enter' && contentSearchResults.length) {
      const first = contentSearchPanel && contentSearchPanel.querySelector('a.search-result');
      if (first) {
        event.preventDefault();
        first.click();
      }
    }
  });
  const openSearch = () => {
    setContentSearchVisible(true, true, false);
    leftSidebar.set(false);
    window.requestAnimationFrame(() => {
      search.focus();
      search.select();
    });
  };

  /* Wrapping, sidebar width, note text size --------------------------------- */

  const legacyLeftWrap = store.get('left-no-wrap');
  const legacyRightWrap = store.get('right-no-wrap');
  const initialWrap = (side, legacy) => {
    const stored = store.get(side + '-wrap');
    if (stored !== null) return stored === '1';
    if (legacy !== null) return legacy === '0';
    return false;
  };
  const getWrap = side => body.classList.contains(side + '-wrap');
  const applyWrap = (side, wrap) => {
    body.classList.toggle(side + '-wrap', wrap);
    document.querySelectorAll('[data-wrap-control="' + side + '"]').forEach(button => {
      button.setAttribute('aria-pressed', String(wrap));
      button.title = (wrap ? 'Disable' : 'Enable') + ' wrapping in the ' + (side === 'left' ? 'file navigator' : 'table of contents');
      button.setAttribute('aria-label', button.title);
    });
  };
  const setWrap = (side, wrap) => {
    applyWrap(side, wrap);
    store.set(side + '-wrap', wrap ? '1' : '0');
  };
  applyWrap('left', initialWrap('left', legacyLeftWrap));
  applyWrap('right', initialWrap('right', legacyRightWrap));

  let sidebarWidth = clamp(Number(store.get('sidebar-width')) || 312, 190, 520);
  const setSidebarWidth = value => {
    sidebarWidth = clamp(value, 190, 520);
    root.style.setProperty('--sidebar-width', sidebarWidth + 'px');
    store.set('sidebar-width', String(sidebarWidth));
  };
  setSidebarWidth(sidebarWidth);

  let noteFontSize = clamp(Number(store.get('note-font-size')) || 16, 12, 24);
  const setNoteFontSize = value => {
    noteFontSize = clamp(value, 12, 24);
    root.style.setProperty('--note-font-size', noteFontSize + 'px');
    store.set('note-font-size', String(noteFontSize));
    document.getElementById('font-smaller').title = 'Decrease note text size (' + noteFontSize + 'px)';
    document.getElementById('font-larger').title = 'Increase note text size (' + noteFontSize + 'px)';
  };
  setNoteFontSize(noteFontSize);

  /* Text justification ----------------------------------------------------- */

  let justifyText = store.get('justify') === '1';
  const setJustify = value => {
    justifyText = !!value;
    body.classList.toggle('justify-text', justifyText);
    store.set('justify', justifyText ? '1' : '0');
  };
  setJustify(justifyText);

  /* Table of contents ------------------------------------------------------
     The outline supports collapsible sections, active-heading tracking while
     scrolling, and stable anchor navigation. Images and other late-loading
     content can change the document height after a heading is reached, so the
     clicked heading is re-aligned whenever observed layout changes. */
  let scrollToHeading = null;
  let cleanupToc = null;

  const setupToc = () => {
    if (cleanupToc) {
      cleanupToc();
      cleanupToc = null;
    }
    scrollToHeading = null;
    applyTocLevelOneState = null;
    const toc = document.querySelector('.toc');
    const article = document.querySelector('.layout > main > article');
    if (!toc || !article) return;
    const entries = Array.from(toc.querySelectorAll('.toc-entry'));
    if (!entries.length) return;

    const headingById = new Map();
    entries.forEach(entry => {
      const heading = document.getElementById(entry.dataset.id);
      if (heading) headingById.set(entry.dataset.id, heading);
    });

    const collapsed = new Set();
    const applyCollapsed = () => {
      let hiddenBelow = null;
      entries.forEach(entry => {
        const level = Number(entry.dataset.level) || 1;
        if (hiddenBelow !== null && level <= hiddenBelow) hiddenBelow = null;
        const hidden = hiddenBelow !== null;
        entry.classList.toggle('toc-hidden', hidden);
        const toggle = entry.querySelector('[data-toc-toggle]');
        if (toggle) {
          const isCollapsed = collapsed.has(entry.dataset.id);
          toggle.setAttribute('aria-expanded', String(!isCollapsed));
          toggle.title = isCollapsed ? 'Expand section' : 'Collapse section';
          toggle.setAttribute('aria-label', toggle.title);
        }
        if (!hidden && collapsed.has(entry.dataset.id)) hiddenBelow = level;
      });
    };

    // Collapsing a heading also collapses its whole subtree. Re-expanding it
    // then reveals only its immediate children, because the descendants are
    // still collapsed and need their own expansion step.
    const collapseSection = entry => {
      const level = Number(entry.dataset.level) || 1;
      const start = entries.indexOf(entry);
      collapsed.add(entry.dataset.id);
      for (let index = start + 1; index < entries.length; index++) {
        const next = entries[index];
        if ((Number(next.dataset.level) || 1) <= level) break;
        collapsed.add(next.dataset.id);
      }
    };

    let activeId = null;
    const setActive = id => {
      if (activeId === id) return;
      activeId = id;
      entries.forEach(entry => {
        const active = entry.dataset.id === id;
        entry.classList.toggle('active', active);
        const link = entry.querySelector('.toc-link');
        if (!link) return;
        if (active) link.setAttribute('aria-current', 'location');
        else link.removeAttribute('aria-current');
      });
    };

    const updateActiveFromScroll = () => {
      // The heading that most recently crossed the top 20% of the viewport is
      // the one being read. Before any heading crosses the line, the first one
      // stays highlighted so the outline always reflects a position.
      const threshold = window.innerHeight * 0.2;
      const visible = entries.filter(entry =>
        !entry.classList.contains('toc-hidden') &&
        entry.style.display !== 'none' &&
        headingById.has(entry.dataset.id));
      if (!visible.length) {
        setActive(null);
        return;
      }
      let current = visible[0].dataset.id;
      for (const entry of visible) {
        const heading = headingById.get(entry.dataset.id);
        if (heading.getBoundingClientRect().top <= threshold) current = entry.dataset.id;
        else break;
      }
      if (current) setActive(current);
    };

    const scrollOffset = () => {
      const rail = parseFloat(getComputedStyle(root).getPropertyValue('--top-rail'));
      return (Number.isFinite(rail) ? rail : 54) + 12;
    };
    const align = id => {
      const heading = headingById.get(id);
      if (!heading) return;
      const top = heading.getBoundingClientRect().top + window.scrollY - scrollOffset();
      window.scrollTo({ top: Math.max(0, top), behavior: 'auto' });
    };

    // Re-align while the browser settles lazy images and other async content.
    // Any deliberate user scroll cancels the lock so the page never fights the
    // reader.
    let stabilizing = null;
    let stabilizingUntil = 0;
    const stabilize = id => {
      align(id);
      stabilizing = id;
      stabilizingUntil = performance.now() + 1800;
    };
    const stopStabilizing = () => { stabilizing = null; };
    let resizeObserver = null;
    if ('ResizeObserver' in window) {
      resizeObserver = new ResizeObserver(() => {
        if (stabilizing && performance.now() < stabilizingUntil) align(stabilizing);
      });
      resizeObserver.observe(article);
    }
    const handleDocumentLoad = event => {
      if (!stabilizing || !(event.target instanceof HTMLImageElement)) return;
      // A late image can shift the target even after the initial window; keep
      // the lock alive while images are still arriving.
      align(stabilizing);
      stabilizingUntil = performance.now() + 1200;
    };
    const handleKeydown = event => {
      if (['PageDown', 'PageUp', 'ArrowDown', 'ArrowUp', 'Home', 'End', ' '].includes(event.key)) {
        stopStabilizing();
      }
    };
    let scrollQueued = false;
    const handleScroll = () => {
      if (scrollQueued) return;
      scrollQueued = true;
      requestAnimationFrame(() => {
        scrollQueued = false;
        updateActiveFromScroll();
      });
    };
    document.addEventListener('load', handleDocumentLoad, true);
    window.addEventListener('wheel', stopStabilizing, { passive: true });
    window.addEventListener('touchstart', stopStabilizing, { passive: true });
    window.addEventListener('keydown', handleKeydown);
    window.addEventListener('scroll', handleScroll, { passive: true });

    // Bind each arrow directly instead of relying on delegation. Clicks can
    // land on the SVG/Use child inside the button, and direct bindings keep the
    // expand action reliable in every browser.
    entries.forEach(entry => {
      const toggle = entry.querySelector('[data-toc-toggle]');
      if (!toggle) return;
      toggle.addEventListener('click', event => {
        event.preventDefault();
        event.stopPropagation();
        const id = entry.dataset.id;
        if (!id) return;
        if (collapsed.has(id)) collapsed.delete(id);
        else collapseSection(entry);
        applyCollapsed();
        updateActiveFromScroll();
      });
    });

    toc.addEventListener('click', event => {
      const link = event.target.closest('.toc-link');
      if (!link) return;
      event.preventDefault();
      const raw = (link.getAttribute('href') || '').slice(1);
      if (!raw) return;
      const id = decodeFragment(raw);
      // Navigating to a heading also opens its outline section, so its
      // subheadings are visible in the right sidebar.
      if (collapsed.delete(id)) applyCollapsed();
      if (history.replaceState) history.replaceState(null, '', '#' + raw);
      if (mobileQuery.matches) rightSidebar.set(true, false);
      setActive(id);
      stabilize(id);
    });

    const headingSearch = document.getElementById('heading-search');
    if (headingSearch) {
      headingSearch.addEventListener('input', () => {
        const query = headingSearch.value.trim().toLocaleLowerCase();
        entries.forEach(entry => {
          const label = entry.querySelector('.toc-label');
          const text = label ? label.textContent.toLocaleLowerCase() : '';
          entry.style.display = !query || text.includes(query) ? '' : 'none';
        });
      });
      headingSearch.addEventListener('keydown', event => {
        if (event.key === 'Escape') {
          headingSearch.value = '';
          headingSearch.dispatchEvent(new Event('input'));
          headingSearch.blur();
        }
      });
    }

    scrollToHeading = id => {
      if (!headingById.has(id)) {
        document.getElementById(id)?.scrollIntoView({ block: 'start' });
        return;
      }
      setActive(id);
      stabilize(id);
    };

    applyTocLevelOneState = () => {
      collapsed.clear();
      if (tocLevelOne) {
        entries.forEach(entry => {
          const toggle = entry.querySelector('[data-toc-toggle]');
          if (toggle && toggle.style.visibility !== 'hidden') collapsed.add(entry.dataset.id);
        });
      }
      applyCollapsed();
      updateActiveFromScroll();
    };

    applyTocLevelOneState();
    const handleWindowLoad = () => {
      if (stabilizing) align(stabilizing);
      else updateActiveFromScroll();
    };
    window.addEventListener('load', handleWindowLoad, { once: true });
    cleanupToc = () => {
      if (resizeObserver) resizeObserver.disconnect();
      document.removeEventListener('load', handleDocumentLoad, true);
      window.removeEventListener('wheel', stopStabilizing);
      window.removeEventListener('touchstart', stopStabilizing);
      window.removeEventListener('keydown', handleKeydown);
      window.removeEventListener('scroll', handleScroll);
      window.removeEventListener('load', handleWindowLoad);
    };
  };
  setupToc();

  /* Backlinks -------------------------------------------------------------- */

  let backlinkLoadToken = 0;
  const hydrateBacklinks = async encodedPath => {
    const token = ++backlinkLoadToken;
    const container = document.getElementById('backlinks');
    if (!container) return;
    const targetPath = encodedPath || container.dataset.notePath;
    if (!targetPath) return;
    const route = '/backlinks/' + targetPath;
    for (let attempt = 0; attempt < 90; attempt++) {
      try {
        const response = await fetch(route, { cache: 'no-store' });
        const html = await response.text();
        if (token !== backlinkLoadToken || !document.getElementById('backlinks')) return;
        if (response.status === 202) {
          if (attempt % 5 === 0) container.innerHTML = html;
          await new Promise(resolve => setTimeout(resolve, 650));
          continue;
        }
        if (response.ok) container.outerHTML = html;
        else container.innerHTML = '<table class="link-relations"><tbody><tr><td>Unable to load links.</td></tr></tbody></table>';
        return;
      } catch (_) {
        if (token !== backlinkLoadToken) return;
        await new Promise(resolve => setTimeout(resolve, 1000));
      }
    }
    if (token === backlinkLoadToken && document.getElementById('backlinks')) {
      container.innerHTML = '<table class="link-relations"><tbody><tr><td>Link index is still being prepared.</td></tr></tbody></table>';
    }
  };

  /* Canvas boards ---------------------------------------------------------- */

  const canvasIconFor = file => {
    const extension = (file.split('.').pop() || '').toLowerCase();
    if (['png', 'jpg', 'jpeg', 'gif', 'svg', 'webp', 'avif', 'bmp', 'ico', 'tif', 'tiff'].includes(extension)) return 'i-image';
    if (extension === 'md') return 'i-file-text';
    if (extension === 'base') return 'i-table';
    if (extension === 'canvas') return 'i-canvas';
    return 'i-file';
  };
  const canvasHref = file => {
    const extension = (file.split('.').pop() || '').toLowerCase();
    const route = extension === 'md' ? 'note' : extension === 'base' ? 'base' : extension === 'canvas' ? 'canvas' :
      ['png', 'jpg', 'jpeg', 'gif', 'svg', 'webp', 'avif', 'bmp', 'ico', 'tif', 'tiff'].includes(extension) ? 'image' : 'file';
    return '/' + route + '/' + serverUrlPath(file);
  };
  /* Canvas text nodes contain Markdown. Build DOM nodes rather than assigning
     innerHTML so note content can never inject markup. */
  const appendCanvasInline = (parent, text) => {
    const pattern = /(\*\*[^*\n]+\*\*|__[^_\n]+__|~~[^~\n]+~~|==[^=\n]+==|`[^`\n]+`|\*[^*\n]+\*|_[^_\n]+_|\[[^\]\n]+\]\([^)\n]+\))/g;
    let last = 0;
    let match;
    while ((match = pattern.exec(text))) {
      if (match.index > last) parent.append(document.createTextNode(text.slice(last, match.index)));
      const token = match[0];
      let element;
      if (token.startsWith('**') || token.startsWith('__')) {
        element = document.createElement('strong');
        element.textContent = token.slice(2, -2);
      } else if (token.startsWith('~~')) {
        element = document.createElement('del');
        element.textContent = token.slice(2, -2);
      } else if (token.startsWith('==')) {
        element = document.createElement('mark');
        element.textContent = token.slice(2, -2);
      } else if (token.startsWith('`')) {
        element = document.createElement('code');
        element.textContent = token.slice(1, -1);
      } else if (token.startsWith('[')) {
        const link = /^\[([^\]]+)\]\(([^)]+)\)$/.exec(token);
        const href = link ? safeLinkUrl(link[2]) : null;
        if (href) {
          element = document.createElement('a');
          element.textContent = link[1];
          element.href = href;
          if (/^https?:/i.test(href)) {
            element.target = '_blank';
            element.rel = 'noopener';
          }
        } else {
          element = document.createElement('span');
          element.textContent = link ? link[1] : token;
        }
      } else {
        element = document.createElement('em');
        element.textContent = token.slice(1, -1);
      }
      parent.append(element);
      last = match.index + token.length;
    }
    if (last < text.length) parent.append(document.createTextNode(text.slice(last)));
  };
  const renderCanvasMarkdown = (container, text) => {
    const lines = String(text || '').replace(/\r\n?/g, '\n').split('\n');
    let paragraph = [];
    let list = null;
    let code = null;
    const flushParagraph = () => {
      if (!paragraph.length) return;
      const element = document.createElement('p');
      appendCanvasInline(element, paragraph.join(' '));
      container.append(element);
      paragraph = [];
    };
    const flushList = () => {
      if (!list) return;
      container.append(list);
      list = null;
    };
    for (const line of lines) {
      if (code) {
        if (line.trim().startsWith('```')) {
          code.element.textContent = code.lines.join('\n');
          container.append(code.element);
          code = null;
        } else {
          code.lines.push(line);
        }
        continue;
      }
      if (line.trim().startsWith('```')) {
        flushParagraph();
        flushList();
        code = { element: document.createElement('pre'), lines: [] };
        continue;
      }
      if (!line.trim()) {
        flushParagraph();
        flushList();
        continue;
      }
      const heading = /^(#{1,6})\s+(.*)$/.exec(line);
      if (heading) {
        flushParagraph();
        flushList();
        const element = document.createElement('h' + heading[1].length);
        appendCanvasInline(element, heading[2]);
        container.append(element);
        continue;
      }
      const item = /^\s*[-*+]\s+(.*)$/.exec(line);
      if (item) {
        flushParagraph();
        if (!list) list = document.createElement('ul');
        const element = document.createElement('li');
        appendCanvasInline(element, item[1]);
        list.append(element);
        continue;
      }
      const quote = /^\s*>\s?(.*)$/.exec(line);
      if (quote) {
        flushParagraph();
        flushList();
        const element = document.createElement('blockquote');
        appendCanvasInline(element, quote[1]);
        container.append(element);
        continue;
      }
      paragraph.push(line.trim());
    }
    flushParagraph();
    flushList();
    if (code) {
      code.element.textContent = code.lines.join('\n');
      container.append(code.element);
    }
  };

  const renderCanvasBoard = (host, data) => {
    const nodes = (Array.isArray(data.nodes) ? data.nodes : []).filter(node => node && typeof node === 'object' && node.id);
    const edges = (Array.isArray(data.edges) ? data.edges : []).filter(edge => edge && typeof edge === 'object');
    host.replaceChildren();
    const positioned = nodes.filter(node => Number.isFinite(Number(node.x)) && Number.isFinite(Number(node.y)));
    if (!positioned.length) {
      const empty = document.createElement('div');
      empty.className = 'canvas-status';
      empty.textContent = 'This canvas has no nodes.';
      host.append(empty);
      return;
    }
    const padding = 60;
    const minX = Math.min(...positioned.map(node => Number(node.x)));
    const minY = Math.min(...positioned.map(node => Number(node.y)));
    const maxX = Math.max(...positioned.map(node => Number(node.x) + Math.max(80, Number(node.width) || 260)));
    const maxY = Math.max(...positioned.map(node => Number(node.y) + Math.max(60, Number(node.height) || 140)));
    const boardWidth = Math.max(320, maxX - minX + padding * 2);
    const boardHeight = Math.max(260, maxY - minY + padding * 2);
    const left = value => Number(value) - minX + padding;
    const top = value => Number(value) - minY + padding;

    const toolbar = document.createElement('div');
    toolbar.className = 'canvas-toolbar';
    const hint = document.createElement('span');
    hint.className = 'canvas-hint';
    hint.textContent = 'Drag to pan · Ctrl + scroll to zoom';
    const zoomOut = document.createElement('button');
    zoomOut.type = 'button';
    zoomOut.className = 'icon-button';
    zoomOut.textContent = '−';
    zoomOut.title = 'Zoom out';
    const fit = document.createElement('button');
    fit.type = 'button';
    fit.className = 'icon-button';
    fit.textContent = 'Fit';
    fit.title = 'Fit canvas to view';
    const zoomIn = document.createElement('button');
    zoomIn.type = 'button';
    zoomIn.className = 'icon-button';
    zoomIn.textContent = '+';
    zoomIn.title = 'Zoom in';
    const zoomLabel = document.createElement('span');
    zoomLabel.textContent = '100%';
    toolbar.append(hint, zoomOut, fit, zoomIn, zoomLabel);

    const viewport = document.createElement('div');
    viewport.className = 'canvas-viewport';
    const stage = document.createElement('div');
    stage.className = 'canvas-stage';
    const board = document.createElement('div');
    board.className = 'canvas-board';
    board.style.width = boardWidth + 'px';
    board.style.height = boardHeight + 'px';
    stage.append(board);
    viewport.append(stage);
    host.append(toolbar, viewport);

    // Reserve one viewport of free space around the board. Without it, a board
    // that fits inside the viewport has no scroll range and a cursor-centred
    // zoom would have to clamp, making the point under the pointer drift.
    let padX = Math.max(160, viewport.clientWidth);
    let padY = Math.max(160, viewport.clientHeight);
    stage.dataset.padX = String(padX);
    stage.dataset.padY = String(padY);
    board.style.left = padX + 'px';
    board.style.top = padY + 'px';

    // Drag the board with the left mouse button. Interactive nodes keep their
    // normal click behaviour; dragging anywhere else pans the viewport.
    let panning = false;
    let panStartX = 0;
    let panStartY = 0;
    let panStartLeft = 0;
    let panStartTop = 0;
    viewport.addEventListener('pointerdown', event => {
      if (event.button !== 0 || event.pointerType === 'touch') return;
      if (event.target.closest && event.target.closest('a, button')) return;
      panning = true;
      panStartX = event.clientX;
      panStartY = event.clientY;
      panStartLeft = viewport.scrollLeft;
      panStartTop = viewport.scrollTop;
      viewport.classList.add('is-panning');
      if (viewport.setPointerCapture) viewport.setPointerCapture(event.pointerId);
      event.preventDefault();
    });
    viewport.addEventListener('pointermove', event => {
      if (!panning) return;
      viewport.scrollLeft = panStartLeft - (event.clientX - panStartX);
      viewport.scrollTop = panStartTop - (event.clientY - panStartY);
    });
    const endPan = event => {
      if (!panning) return;
      panning = false;
      viewport.classList.remove('is-panning');
      if (viewport.hasPointerCapture && viewport.hasPointerCapture(event.pointerId)) viewport.releasePointerCapture(event.pointerId);
    };
    viewport.addEventListener('pointerup', endPan);
    viewport.addEventListener('pointercancel', endPan);

    let scale = 1;
    let pendingScale = 1;
    let scaleFrame = 0;
    let pendingAnchor = null;
    let pendingCenter = false;
    let zoomIdleTimer = 0;
    const markZooming = () => {
      viewport.classList.add('is-zooming');
      window.clearTimeout(zoomIdleTimer);
      zoomIdleTimer = window.setTimeout(() => {
        viewport.classList.remove('is-zooming');
      }, 180);
    };
    // Zoom around the cursor: convert the pointer to board coordinates using
    // the current scale, then restore the same board point beneath the pointer
    // after resizing the stage. Without this, the board drifts away from the
    // area the user is inspecting.
    const applyScale = (next, anchor, center) => {
      if (scaleFrame) {
        window.cancelAnimationFrame(scaleFrame);
        scaleFrame = 0;
      }
      const nextPadX = Math.max(160, viewport.clientWidth);
      const nextPadY = Math.max(160, viewport.clientHeight);
      if (nextPadX !== padX || nextPadY !== padY) {
        padX = nextPadX;
        padY = nextPadY;
        stage.dataset.padX = String(padX);
        stage.dataset.padY = String(padY);
        board.style.left = padX + 'px';
        board.style.top = padY + 'px';
      }
      const previous = scale;
      const rect = viewport.getBoundingClientRect();
      const focusX = anchor ? anchor.x - rect.left : viewport.clientWidth / 2;
      const focusY = anchor ? anchor.y - rect.top : viewport.clientHeight / 2;
      const boardX = (viewport.scrollLeft + focusX - padX) / previous;
      const boardY = (viewport.scrollTop + focusY - padY) / previous;
      scale = clamp(next, 0.2, 2.5);
      pendingScale = scale;
      board.style.transform = 'scale(' + scale + ')';
      markZooming();
      const stageWidth = (boardWidth * scale) + padX * 2;
      const stageHeight = (boardHeight * scale) + padY * 2;
      stage.style.width = stageWidth + 'px';
      stage.style.height = stageHeight + 'px';
      zoomLabel.textContent = Math.round(scale * 100) + '%';
      if (center) {
        viewport.scrollLeft = Math.max(0, (stageWidth - viewport.clientWidth) / 2);
        viewport.scrollTop = Math.max(0, (stageHeight - viewport.clientHeight) / 2);
      } else {
        viewport.scrollLeft = clamp(boardX * scale + padX - focusX, 0, Math.max(0, stageWidth - viewport.clientWidth));
        viewport.scrollTop = clamp(boardY * scale + padY - focusY, 0, Math.max(0, stageHeight - viewport.clientHeight));
      }
    };
    // Wheel/trackpad zoom emits many events per frame. Coalesce them so the
    // browser lays out and repaints the large canvas board at most once per
    // animation frame.
    const requestScale = (next, anchor = null, center = false) => {
      pendingScale = clamp(next, 0.2, 2.5);
      pendingAnchor = anchor;
      pendingCenter = center;
      if (scaleFrame) return;
      scaleFrame = window.requestAnimationFrame(() => {
        scaleFrame = 0;
        if (!host.isConnected) return;
        const target = pendingScale;
        const anchor = pendingAnchor;
        const center = pendingCenter;
        pendingAnchor = null;
        pendingCenter = false;
        applyScale(target, anchor, center);
      });
    };
    const fitToView = () => {
      if (!host.isConnected) return;
      const availableWidth = Math.max(120, viewport.clientWidth - 28);
      const availableHeight = Math.max(120, viewport.clientHeight - 28);
      applyScale(Math.min(availableWidth / boardWidth, availableHeight / boardHeight, 1), null, true);
    };
    zoomOut.addEventListener('click', () => requestScale(pendingScale - 0.1));
    zoomIn.addEventListener('click', () => requestScale(pendingScale + 0.1));
    fit.addEventListener('click', fitToView);
    viewport.addEventListener('wheel', event => {
      if (!event.ctrlKey) return;
      event.preventDefault();
      requestScale(pendingScale + (event.deltaY < 0 ? 0.1 : -0.1), { x: event.clientX, y: event.clientY });
    }, { passive: false });

    const edgeLayer = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    edgeLayer.classList.add('canvas-edges');
    edgeLayer.setAttribute('viewBox', '0 0 ' + boardWidth + ' ' + boardHeight);
    const definitions = document.createElementNS('http://www.w3.org/2000/svg', 'defs');
    const marker = document.createElementNS('http://www.w3.org/2000/svg', 'marker');
    marker.setAttribute('id', 'canvas-arrow');
    marker.setAttribute('viewBox', '0 0 10 10');
    marker.setAttribute('refX', '9');
    marker.setAttribute('refY', '5');
    marker.setAttribute('markerWidth', '7');
    marker.setAttribute('markerHeight', '7');
    marker.setAttribute('orient', 'auto-start-reverse');
    const arrow = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    arrow.setAttribute('d', 'M0 0 L10 5 L0 10 z');
    arrow.setAttribute('class', 'canvas-arrow-head');
    marker.append(arrow);
    definitions.append(marker);

    const groupNodes = positioned.filter(node => node.type === 'group');
    const contentNodes = positioned.filter(node => node.type !== 'group');
    const makeNode = node => {
      const element = document.createElement(node.type === 'file' || node.type === 'link' ? 'a' : 'div');
      element.className = 'canvas-node canvas-' + (node.type || 'text');
      if (node.color) element.dataset.color = String(node.color);
      element.style.left = left(node.x) + 'px';
      element.style.top = top(node.y) + 'px';
      element.style.width = Math.max(80, Number(node.width) || 260) + 'px';
      element.style.height = Math.max(60, Number(node.height) || 140) + 'px';
      if (node.type === 'file') {
        const file = typeof node.file === 'string' ? node.file : '';
        element.href = canvasHref(file);
        const icon = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
        icon.setAttribute('class', 'icon');
        icon.setAttribute('aria-hidden', 'true');
        const use = document.createElementNS('http://www.w3.org/2000/svg', 'use');
        use.setAttribute('href', '#' + canvasIconFor(file));
        icon.append(use);
        const label = document.createElement('span');
        label.className = 'canvas-file-label';
        label.textContent = file.split('/').pop() || file;
        element.append(icon, label);
      } else if (node.type === 'link') {
        const url = typeof node.url === 'string' ? node.url : '';
        const href = safeLinkUrl(url);
        if (href) {
          element.href = href;
          element.target = '_blank';
          element.rel = 'noopener';
        } else {
          element.removeAttribute('href');
        }
        const icon = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
        icon.setAttribute('class', 'icon');
        icon.setAttribute('aria-hidden', 'true');
        const use = document.createElementNS('http://www.w3.org/2000/svg', 'use');
        use.setAttribute('href', '#i-link');
        icon.append(use);
        const label = document.createElement('span');
        label.className = 'canvas-link-url';
        label.textContent = url;
        element.append(icon, label);
      } else if (node.type === 'group') {
        element.textContent = typeof node.label === 'string' ? node.label : '';
      } else {
        element.classList.add('canvas-text');
        renderCanvasMarkdown(element, typeof node.text === 'string' ? node.text : '');
      }
      return element;
    };
    const groupFragment = document.createDocumentFragment();
    groupNodes.forEach(node => groupFragment.append(makeNode(node)));
    const contentFragment = document.createDocumentFragment();
    contentNodes.forEach(node => contentFragment.append(makeNode(node)));

    const byId = new Map(positioned.map(node => [String(node.id), node]));
    const anchors = (node, side) => {
      const x = left(node.x), y = top(node.y);
      const width = Math.max(80, Number(node.width) || 260);
      const height = Math.max(60, Number(node.height) || 140);
      if (side === 'top') return [x + width / 2, y];
      if (side === 'bottom') return [x + width / 2, y + height];
      if (side === 'left') return [x, y + height / 2];
      return [x + width, y + height / 2];
    };
    const direction = side => side === 'top' ? [0, -1] : side === 'bottom' ? [0, 1] : side === 'left' ? [-1, 0] : [1, 0];
    const edgeFragment = document.createDocumentFragment();
    edges.forEach(edge => {
      const from = byId.get(String(edge.fromNode));
      const to = byId.get(String(edge.toNode));
      if (!from || !to) return;
      const fromSide = edge.fromSide || 'right';
      const toSide = edge.toSide || 'left';
      const [x1, y1] = anchors(from, fromSide);
      const [x2, y2] = anchors(to, toSide);
      const [dx1, dy1] = direction(fromSide);
      const [dx2, dy2] = direction(toSide);
      const bend = clamp(Math.hypot(x2 - x1, y2 - y1) * 0.4, 36, 160);
      const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
      path.setAttribute('d', 'M' + x1 + ' ' + y1 + ' C' + (x1 + dx1 * bend) + ' ' + (y1 + dy1 * bend) + ' ' +
        (x2 + dx2 * bend) + ' ' + (y2 + dy2 * bend) + ' ' + x2 + ' ' + y2);
      path.setAttribute('marker-end', 'url(#canvas-arrow)');
      edgeFragment.append(path);
      if (typeof edge.label === 'string' && edge.label.trim()) {
        const label = document.createElementNS('http://www.w3.org/2000/svg', 'text');
        label.setAttribute('class', 'canvas-edge-label');
        label.setAttribute('x', String((x1 + x2) / 2));
        label.setAttribute('y', String((y1 + y2) / 2 - 6));
        label.setAttribute('text-anchor', 'middle');
        label.textContent = edge.label;
        edgeFragment.append(label);
      }
    });
    edgeLayer.append(definitions, edgeFragment);
    board.append(groupFragment, edgeLayer, contentFragment);
    applyScale(1, null, true);
    window.requestAnimationFrame(fitToView);
  };
  const setupCanvas = () => {
    const host = document.getElementById('canvas-host');
    if (!host || host.dataset.canvasState) return;
    host.dataset.canvasState = 'loading';
    fetch(host.dataset.canvasUrl, { cache: 'no-store' })
      .then(response => {
        if (!response.ok) throw new Error('Unable to load canvas');
        return response.json();
      })
      .then(data => {
        if (!host.isConnected) return;
        host.dataset.canvasState = 'ready';
        renderCanvasBoard(host, data);
      })
      .catch(() => {
        if (!host.isConnected) return;
        host.dataset.canvasState = 'error';
        host.innerHTML = '<div class="canvas-status">Unable to load this canvas. The file may be invalid JSON.</div>';
      });
  };

  /* Graph view ------------------------------------------------------------- */

  let cleanupGraph = null;
  const graphRoute = path => {
    const name = String(path);
    const extension = name.includes('.') ? name.split('.').pop().toLowerCase() : '';
    if (extension === 'md') return 'note';
    if (extension === 'base') return 'base';
    if (extension === 'canvas') return 'canvas';
    if (['png', 'jpg', 'jpeg', 'gif', 'svg', 'webp', 'avif', 'bmp', 'ico', 'tif', 'tiff'].includes(extension)) return 'image';
    return 'file';
  };
  const graphHref = path => '/' + graphRoute(path) + '/' + serverUrlPath(path);
  const openGraphNode = path => {
    navigateNote(graphHref(path), true);
  };

  const renderGraphView = (host, data) => {
    const nodes = (Array.isArray(data.nodes) ? data.nodes : [])
      .filter(node => node && typeof node === 'object' && typeof node.path === 'string')
      .map(node => {
        const path = node.path;
        const fallback = path.split('/').pop().replace(/\.md$/i, '');
        const title = typeof node.title === 'string' && node.title ? node.title : fallback;
        return {
          title,
          path,
          folder: path.includes('/') ? path.slice(0, path.indexOf('/')) : '',
          isNote: /\.md$/i.test(path),
          search: (title + ' ' + path).toLocaleLowerCase(),
          x: 0,
          y: 0,
          vx: 0,
          vy: 0,
          degree: 0,
          matches: true,
        };
      });
    if (!nodes.length) {
      const empty = document.createElement('div');
      empty.className = 'graph-status';
      empty.textContent = 'This vault has no Markdown notes to graph.';
      host.replaceChildren(empty);
      return null;
    }
    const links = [];
    const rawLinks = Array.isArray(data.links) ? data.links : [];
    for (const link of rawLinks) {
      if (!Array.isArray(link) || link.length < 2) continue;
      const source = Number(link[0]);
      const target = Number(link[1]);
      if (!Number.isInteger(source) || !Number.isInteger(target) || source === target ||
          source < 0 || target < 0 || source >= nodes.length || target >= nodes.length) continue;
      links.push([source, target]);
      nodes[source].degree++;
      nodes[target].degree++;
    }
    for (const node of nodes) {
      // Smaller base radii keep neighbouring notes visually separated.
      node.baseRadius = 3.0 + Math.sqrt(node.degree) * 1.35;
    }
    // Deterministic golden-angle spiral: cheap, stable initial positions.
    nodes.forEach((node, index) => {
      const radius = 18 * Math.sqrt(index + 1);
      const angle = index * 2.399963229728653;
      node.x = Math.cos(angle) * radius;
      node.y = Math.sin(angle) * radius;
    });

    const shell = document.createElement('div');
    shell.className = 'graph-shell';
    const toolbar = document.createElement('div');
    toolbar.className = 'graph-toolbar';
    const stats = document.createElement('span');
    stats.className = 'graph-stats';
    stats.textContent = `${nodes.length} ${nodes.length === 1 ? 'node' : 'nodes'} · ${links.length} ${links.length === 1 ? 'link' : 'links'}`;
    const search = document.createElement('input');
    search.type = 'search';
    search.placeholder = 'Find a note in the graph…';
    search.autocomplete = 'off';
    search.spellcheck = false;
    search.setAttribute('aria-label', 'Find a note in the graph');
    const typeSelect = document.createElement('select');
    typeSelect.className = 'graph-select';
    typeSelect.setAttribute('aria-label', 'Filter graph by file type');
    for (const [value, label] of [['all', 'All files'], ['notes', 'Notes'], ['attachments', 'Attachments']]) {
      const option = document.createElement('option');
      option.value = value;
      option.textContent = label;
      typeSelect.append(option);
    }
    const folderSelect = document.createElement('select');
    folderSelect.className = 'graph-select';
    folderSelect.setAttribute('aria-label', 'Filter graph by folder');
    const allFolders = document.createElement('option');
    allFolders.value = '';
    allFolders.textContent = 'All folders';
    folderSelect.append(allFolders);
    const folderNames = Array.from(new Set(nodes.map(node => node.folder).filter(Boolean))).sort((a, b) => a.localeCompare(b));
    for (const folder of folderNames) {
      const option = document.createElement('option');
      option.value = folder;
      option.textContent = folder;
      folderSelect.append(option);
    }
    folderSelect.disabled = folderNames.length === 0;
    const orphanButton = document.createElement('button');
    orphanButton.type = 'button';
    orphanButton.className = 'graph-button';
    orphanButton.textContent = 'Orphans';
    orphanButton.title = 'Show only unlinked files';
    orphanButton.setAttribute('aria-label', 'Show only unlinked files');
    orphanButton.setAttribute('aria-pressed', 'false');
    const reheatButton = document.createElement('button');
    reheatButton.type = 'button';
    reheatButton.className = 'graph-button';
    reheatButton.textContent = 'Reheat';
    const fitButton = document.createElement('button');
    fitButton.type = 'button';
    fitButton.className = 'graph-button';
    fitButton.textContent = 'Fit';
    const zoomOutButton = document.createElement('button');
    zoomOutButton.type = 'button';
    zoomOutButton.className = 'graph-button';
    zoomOutButton.textContent = '−';
    zoomOutButton.title = 'Zoom out';
    zoomOutButton.setAttribute('aria-label', 'Zoom out');
    const zoomInButton = document.createElement('button');
    zoomInButton.type = 'button';
    zoomInButton.className = 'graph-button';
    zoomInButton.textContent = '+';
    zoomInButton.title = 'Zoom in';
    zoomInButton.setAttribute('aria-label', 'Zoom in');
    toolbar.append(stats, search, typeSelect, folderSelect, orphanButton, reheatButton, fitButton, zoomOutButton, zoomInButton);
    const viewport = document.createElement('div');
    viewport.className = 'graph-viewport';
    const canvas = document.createElement('canvas');
    canvas.setAttribute('role', 'img');
    canvas.setAttribute('aria-label', 'Vault link graph. Drag nodes or the background to pan, use the wheel to zoom, and click a node to open its note.');
    viewport.append(canvas);
    shell.append(toolbar, viewport);
    host.replaceChildren(shell);
    const context = canvas.getContext('2d');

    const controller = new AbortController();
    const { signal } = controller;
    const ALPHA_STOP = 0.022;
    const MIN_ZOOM = 0.05;
    const MAX_ZOOM = 16;
    let width = 1;
    let height = 1;
    let dpr = 1;
    let scale = 1;
    let offsetX = 0;
    let offsetY = 0;
    let alpha = 1;
    let hovered = -1;
    let dragging = -1;
    let panning = false;
    let dragMoved = false;
    let userAdjusted = false;
    let pointerStart = { x: 0, y: 0 };
    let pointerStartOffset = { x: 0, y: 0 };
    const touchPointers = new Map();
    let pinchState = null;
    let query = '';
    let typeFilter = 'all';
    let folderFilter = '';
    let orphansOnly = false;
    let layoutWorker = null;
    let workerUrl = '';
    let rafId = 0;
    let colors = null;
    const matchesFilters = node => {
      if (orphansOnly && node.degree !== 0) return false;
      if (typeFilter === 'notes' && !node.isNote) return false;
      if (typeFilter === 'attachments' && node.isNote) return false;
      if (folderFilter && node.folder !== folderFilter) return false;
      return true;
    };

    const readColors = () => {
      const style = getComputedStyle(root);
      const value = name => style.getPropertyValue(name).trim() || '#888';
      colors = {
        edge: value('--line'),
        node: value('--accent'),
        text: value('--fg'),
        muted: value('--muted'),
      };
    };
    const nodeRadius = node => clamp(node.baseRadius * scale, 2.1, 52);
    const screenToWorld = (clientX, clientY) => {
      const rect = canvas.getBoundingClientRect();
      return {
        x: (clientX - rect.left - offsetX) / scale,
        y: (clientY - rect.top - offsetY) / scale,
      };
    };
    const nodeAt = (clientX, clientY) => {
      const world = screenToWorld(clientX, clientY);
      let best = -1;
      let bestDistance = Infinity;
      for (let i = 0; i < nodes.length; i++) {
        const node = nodes[i];
        const dx = node.x - world.x;
        const dy = node.y - world.y;
        const distance = dx * dx + dy * dy;
        const pick = (nodeRadius(node) + 6) / scale;
        if (distance <= pick * pick && distance < bestDistance) {
          best = i;
          bestDistance = distance;
        }
      }
      return best;
    };

    const resize = () => {
      const rect = viewport.getBoundingClientRect();
      width = Math.max(1, Math.round(rect.width));
      height = Math.max(1, Math.round(rect.height));
      dpr = Math.min(2, window.devicePixelRatio || 1);
      canvas.width = Math.max(1, Math.round(width * dpr));
      canvas.height = Math.max(1, Math.round(height * dpr));
      requestDraw();
    };
    const fitView = () => {
      let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
      for (const node of nodes) {
        if (node.x < minX) minX = node.x;
        if (node.x > maxX) maxX = node.x;
        if (node.y < minY) minY = node.y;
        if (node.y > maxY) maxY = node.y;
      }
      const graphWidth = Math.max(1, maxX - minX);
      const graphHeight = Math.max(1, maxY - minY);
      scale = clamp(Math.min((width - 48) / graphWidth, (height - 48) / graphHeight), 0.08, 6);
      offsetX = (width - graphWidth * scale) / 2 - minX * scale;
      offsetY = (height - graphHeight * scale) / 2 - minY * scale;
      requestDraw();
    };

    // Lightweight force layout: spatial-grid repulsion is O(n) on average and
    // the simulation stops once alpha cools, leaving a single static canvas.
    // The function is self-contained so its source can also run inside a Web
    // Worker on large vaults without blocking interaction.
    const layoutTick = (nodes, links, alpha) => {
      const IDEAL_LINK = 150;
      const CELL_SIZE = 190;
      const REPULSION = 2400;
      const grid = new Map();
      for (let i = 0; i < nodes.length; i++) {
        const node = nodes[i];
        const gx = Math.floor(node.x / CELL_SIZE);
        const gy = Math.floor(node.y / CELL_SIZE);
        const key = (gx + 100000) * 200003 + (gy + 100000);
        let bucket = grid.get(key);
        if (!bucket) { bucket = []; grid.set(key, bucket); }
        bucket.push(i);
      }
      for (let i = 0; i < nodes.length; i++) {
        const node = nodes[i];
        const gx = Math.floor(node.x / CELL_SIZE);
        const gy = Math.floor(node.y / CELL_SIZE);
        for (let ox = -1; ox <= 1; ox++) {
          for (let oy = -1; oy <= 1; oy++) {
            const bucket = grid.get((gx + ox + 100000) * 200003 + (gy + oy + 100000));
            if (!bucket) continue;
            for (const j of bucket) {
              if (j <= i) continue;
              const other = nodes[j];
              let dx = other.x - node.x;
              let dy = other.y - node.y;
              let distanceSq = dx * dx + dy * dy;
              if (distanceSq < 1) {
                dx = (i - j) * 0.01 + 0.01;
                dy = (j - i) * 0.01 + 0.01;
                distanceSq = dx * dx + dy * dy;
              }
              if (distanceSq > CELL_SIZE * CELL_SIZE * 2.25) continue;
              const push = (REPULSION / Math.max(distanceSq, 49)) * alpha;
              const factor = push / Math.sqrt(distanceSq);
              const fx = dx * factor;
              const fy = dy * factor;
              node.vx -= fx;
              node.vy -= fy;
              other.vx += fx;
              other.vy += fy;
            }
          }
        }
      }
      for (const link of links) {
        const source = nodes[link[0]];
        const target = nodes[link[1]];
        let dx = target.x - source.x;
        let dy = target.y - source.y;
        let distance = Math.hypot(dx, dy);
        if (distance < 0.001) { dx = 0.01; dy = 0.01; distance = 0.014; }
        const pull = ((distance - IDEAL_LINK) / distance) * 0.014 * alpha;
        const fx = dx * pull;
        const fy = dy * pull;
        source.vx += fx;
        source.vy += fy;
        target.vx -= fx;
        target.vy -= fy;
      }
      for (const node of nodes) {
        node.vx = (node.vx - node.x * 0.0012 * alpha) * 0.86;
        node.vy = (node.vy - node.y * 0.0012 * alpha) * 0.86;
        const speed = Math.hypot(node.vx, node.vy);
        if (speed > 32) {
          node.vx = node.vx / speed * 32;
          node.vy = node.vy / speed * 32;
        }
        node.x += node.vx;
        node.y += node.vy;
      }
      return alpha * 0.975;
    };
    const stopWorker = () => {
      if (layoutWorker) {
        layoutWorker.terminate();
        layoutWorker = null;
      }
      if (workerUrl) {
        URL.revokeObjectURL(workerUrl);
        workerUrl = '';
      }
    };
    const startWorkerLayout = () => {
      if (nodes.length < 140 || typeof Worker === 'undefined' || typeof Blob === 'undefined') return false;
      stopWorker();
      const source = `const layoutTick = ${layoutTick.toString()};
        self.onmessage = event => {
          const data = event.data;
          const nodes = data.nodes;
          const links = data.links;
          let alpha = data.alpha;
          let tick = 0;
          while (alpha >= 0.022 && tick < 600) {
            alpha = layoutTick(nodes, links, alpha);
            tick++;
            if (tick % 10 === 0 || alpha < 0.022) {
              self.postMessage({ type: 'progress', alpha, nodes: nodes.map(node => [node.x, node.y, node.vx, node.vy]) });
            }
          }
          self.postMessage({ type: 'done', alpha });
        };`;
      try {
        workerUrl = URL.createObjectURL(new Blob([source], { type: 'text/javascript' }));
        layoutWorker = new Worker(workerUrl);
        const payload = {
          nodes: nodes.map(node => ({ x: node.x, y: node.y, vx: node.vx, vy: node.vy, degree: node.degree })),
          links,
          alpha,
        };
        layoutWorker.onmessage = event => {
          if (!layoutWorker) return;
          const message = event.data || {};
          if (Array.isArray(message.nodes)) {
            for (let index = 0; index < nodes.length && index < message.nodes.length; index++) {
              const point = message.nodes[index];
              nodes[index].x = point[0];
              nodes[index].y = point[1];
              nodes[index].vx = point[2];
              nodes[index].vy = point[3];
            }
          }
          if (typeof message.alpha === 'number') alpha = message.alpha;
          if (message.type === 'done' || alpha < ALPHA_STOP) {
            alpha = 0;
            if (!userAdjusted) fitView();
            stopWorker();
            requestDraw();
          } else {
            requestDraw();
          }
        };
        layoutWorker.onerror = () => {
          stopWorker();
          alpha = Math.max(alpha, 0.5);
          requestDraw();
        };
        layoutWorker.postMessage(payload);
        return true;
      } catch (_) {
        stopWorker();
        return false;
      }
    };
    const tick = () => {
      if (alpha < ALPHA_STOP) return;
      alpha = layoutTick(nodes, links, alpha);
    };

    const draw = () => {
      if (!context) return;
      if (!colors) readColors();
      context.setTransform(dpr, 0, 0, dpr, 0, 0);
      context.clearRect(0, 0, width, height);
      const hasQuery = !!query;
      const hasControls = typeFilter !== 'all' || !!folderFilter || orphansOnly;
      const filterActive = hasQuery || hasControls;
      let matchCount = 0;
      for (const node of nodes) {
        node.matches = (!hasQuery || node.search.includes(query)) && matchesFilters(node);
        if (node.matches) matchCount++;
      }
      const statsText = filterActive
        ? `${matchCount} / ${nodes.length} ${nodes.length === 1 ? 'node' : 'nodes'} · ${links.length} ${links.length === 1 ? 'link' : 'links'}`
        : `${nodes.length} ${nodes.length === 1 ? 'node' : 'nodes'} · ${links.length} ${links.length === 1 ? 'link' : 'links'}`;
      if (stats.textContent !== statsText) stats.textContent = statsText;
      context.lineWidth = Math.max(0.55, Math.min(1.4, scale * 0.85));
      context.strokeStyle = colors.edge;
      // Batch every group of edges into a single path and stroke once.
      if (filterActive) {
        context.globalAlpha = 0.07;
        context.beginPath();
        for (const link of links) {
          const source = nodes[link[0]];
          const target = nodes[link[1]];
          if (source.matches && target.matches) continue;
          context.moveTo(source.x * scale + offsetX, source.y * scale + offsetY);
          context.lineTo(target.x * scale + offsetX, target.y * scale + offsetY);
        }
        context.stroke();
        context.globalAlpha = 0.6;
        context.beginPath();
        for (const link of links) {
          const source = nodes[link[0]];
          const target = nodes[link[1]];
          if (!(source.matches && target.matches)) continue;
          context.moveTo(source.x * scale + offsetX, source.y * scale + offsetY);
          context.lineTo(target.x * scale + offsetX, target.y * scale + offsetY);
        }
        context.stroke();
      } else {
        context.globalAlpha = 0.45;
        context.beginPath();
        for (const link of links) {
          const source = nodes[link[0]];
          const target = nodes[link[1]];
          context.moveTo(source.x * scale + offsetX, source.y * scale + offsetY);
          context.lineTo(target.x * scale + offsetX, target.y * scale + offsetY);
        }
        context.stroke();
      }
      const showAllLabels = nodes.length <= 140 || scale >= 1.22;
      const showSearchLabels = filterActive && matchCount <= 220;
      // Batch node fills by colour/state instead of one fill call per node.
      const fillNodes = (isolated, matches, opacity) => {
        context.globalAlpha = opacity;
        context.fillStyle = isolated ? colors.muted : colors.node;
        context.beginPath();
        let any = false;
        for (const node of nodes) {
          if ((node.degree === 0) !== isolated) continue;
          if (filterActive && node.matches !== matches) continue;
          const x = node.x * scale + offsetX;
          const y = node.y * scale + offsetY;
          const radius = nodeRadius(node);
          if (x < -radius || y < -radius || x > width + radius || y > height + radius) continue;
          context.moveTo(x + radius, y);
          context.arc(x, y, radius, 0, Math.PI * 2);
          any = true;
        }
        if (any) context.fill();
      };
      if (filterActive) {
        fillNodes(false, true, 1);
        fillNodes(true, true, 1);
        fillNodes(false, false, 0.16);
        fillNodes(true, false, 0.16);
      } else {
        fillNodes(false, true, 1);
        fillNodes(true, true, 1);
      }
      if (hovered >= 0 && hovered < nodes.length) {
        const node = nodes[hovered];
        const x = node.x * scale + offsetX;
        const y = node.y * scale + offsetY;
        const radius = nodeRadius(node);
        if (x >= -radius && y >= -radius && x <= width + radius && y <= height + radius) {
          context.globalAlpha = 1;
          context.lineWidth = 2;
          context.strokeStyle = colors.text;
          context.beginPath();
          context.arc(x, y, radius + 1, 0, Math.PI * 2);
          context.stroke();
        }
      }
      const labelFont = clamp(11 * Math.sqrt(scale), 11, 22);
      context.textAlign = 'center';
      context.textBaseline = 'middle';
      context.font = `${labelFont}px system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`;
      context.fillStyle = colors.text;
      for (let i = 0; i < nodes.length; i++) {
        const node = nodes[i];
        const highlighted = !filterActive || node.matches;
        if (i !== hovered && !(highlighted && (showAllLabels || showSearchLabels))) continue;
        const x = node.x * scale + offsetX;
        const y = node.y * scale + offsetY;
        const radius = nodeRadius(node);
        if (x < -radius || y < -radius || x > width + radius || y > height + radius) continue;
        context.globalAlpha = i === hovered || highlighted ? 1 : 0.16;
        context.fillText(node.title, x, y - radius - 8);
      }
      context.globalAlpha = 1;
    };

    const observer = new ResizeObserver(resize);
    observer.observe(viewport);
    const themeObserver = new MutationObserver(() => {
      colors = null;
      requestDraw();
    });
    themeObserver.observe(root, { attributes: true, attributeFilter: ['data-theme', 'style'] });

    const frameLoop = () => {
      rafId = 0;
      if (!host.isConnected) {
        controller.abort();
        observer.disconnect();
        themeObserver.disconnect();
        stopWorker();
        return;
      }
      if (!layoutWorker && alpha >= ALPHA_STOP) {
        tick();
        // Fit once when the initial layout settles unless the user moved the view.
        if (alpha < ALPHA_STOP && !userAdjusted) fitView();
      }
      draw();
      if (!layoutWorker && alpha >= ALPHA_STOP) rafId = requestAnimationFrame(frameLoop);
    };
    const requestDraw = () => {
      if (!rafId && host.isConnected) rafId = requestAnimationFrame(frameLoop);
    };
    const zoomAt = (factor, clientX = null, clientY = null) => {
      userAdjusted = true;
      const rect = canvas.getBoundingClientRect();
      const focusX = clientX === null ? width / 2 : clientX - rect.left;
      const focusY = clientY === null ? height / 2 : clientY - rect.top;
      const worldX = (focusX - offsetX) / scale;
      const worldY = (focusY - offsetY) / scale;
      scale = clamp(scale * factor, MIN_ZOOM, MAX_ZOOM);
      offsetX = focusX - worldX * scale;
      offsetY = focusY - worldY * scale;
      requestDraw();
    };

    canvas.addEventListener('pointerdown', event => {
      if (event.button !== 0) return;
      stopWorker();
      userAdjusted = true;
      if (event.pointerType === 'touch') {
        touchPointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
      }
      pointerStart = { x: event.clientX, y: event.clientY };
      dragMoved = false;
      if (touchPointers.size >= 2) {
        dragging = -1;
        panning = false;
        canvas.classList.remove('is-panning');
        const [first, second] = Array.from(touchPointers.values());
        const rect = canvas.getBoundingClientRect();
        const midpointX = (first.x + second.x) / 2 - rect.left;
        const midpointY = (first.y + second.y) / 2 - rect.top;
        pinchState = {
          distance: Math.max(1, Math.hypot(first.x - second.x, first.y - second.y)),
          scale,
          worldX: (midpointX - offsetX) / scale,
          worldY: (midpointY - offsetY) / scale,
        };
        if (canvas.setPointerCapture) canvas.setPointerCapture(event.pointerId);
        event.preventDefault();
        return;
      }
      const hit = nodeAt(event.clientX, event.clientY);
      if (hit >= 0) {
        dragging = hit;
        alpha = Math.max(alpha, 0.25);
      } else {
        panning = true;
        pointerStartOffset = { x: offsetX, y: offsetY };
        canvas.classList.add('is-panning');
      }
      if (canvas.setPointerCapture) canvas.setPointerCapture(event.pointerId);
      event.preventDefault();
    }, { signal });
    window.addEventListener('pointermove', event => {
      if (!host.isConnected) return;
      if (touchPointers.has(event.pointerId)) {
        touchPointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
      }
      if (pinchState && touchPointers.size >= 2) {
        const [first, second] = Array.from(touchPointers.values());
        const distance = Math.max(1, Math.hypot(first.x - second.x, first.y - second.y));
        const rect = canvas.getBoundingClientRect();
        const midpointX = (first.x + second.x) / 2 - rect.left;
        const midpointY = (first.y + second.y) / 2 - rect.top;
        scale = clamp(
          pinchState.scale * (distance / pinchState.distance),
          MIN_ZOOM,
          MAX_ZOOM
        );
        offsetX = midpointX - pinchState.worldX * scale;
        offsetY = midpointY - pinchState.worldY * scale;
        requestDraw();
        return;
      }
      if (dragging >= 0) {
        const world = screenToWorld(event.clientX, event.clientY);
        const node = nodes[dragging];
        node.x = world.x;
        node.y = world.y;
        node.vx = 0;
        node.vy = 0;
        if (Math.hypot(event.clientX - pointerStart.x, event.clientY - pointerStart.y) > 4) dragMoved = true;
        alpha = Math.max(alpha, 0.3);
        requestDraw();
      } else if (panning) {
        offsetX = pointerStartOffset.x + event.clientX - pointerStart.x;
        offsetY = pointerStartOffset.y + event.clientY - pointerStart.y;
        if (Math.hypot(event.clientX - pointerStart.x, event.clientY - pointerStart.y) > 4) dragMoved = true;
        requestDraw();
      }
    }, { signal });
    canvas.addEventListener('pointermove', event => {
      if (pinchState || dragging >= 0 || panning) return;
      const hit = nodeAt(event.clientX, event.clientY);
      if (hit !== hovered) {
        hovered = hit;
        canvas.classList.toggle('is-node-hover', hit >= 0);
        requestDraw();
      }
    }, { signal });
    canvas.addEventListener('pointerleave', () => {
      if (dragging >= 0 || panning || hovered === -1) return;
      hovered = -1;
      canvas.classList.remove('is-node-hover');
      requestDraw();
    }, { signal });
    const endPointer = event => {
      if (touchPointers.has(event.pointerId)) {
        touchPointers.delete(event.pointerId);
        if (touchPointers.size < 2) {
          pinchState = null;
          dragging = -1;
          panning = false;
          canvas.classList.remove('is-panning');
        }
      }
      if (dragging >= 0) {
        const openIndex = dragging;
        dragging = -1;
        if (event.type === 'pointerup' && !dragMoved) {
          const node = nodes[openIndex];
          if (node) openGraphNode(node.path);
        }
      }
      if (panning) {
        panning = false;
        canvas.classList.remove('is-panning');
      }
      if (canvas.releasePointerCapture && canvas.hasPointerCapture && canvas.hasPointerCapture(event.pointerId)) {
        canvas.releasePointerCapture(event.pointerId);
      }
      requestDraw();
    };
    window.addEventListener('pointerup', endPointer, { signal });
    window.addEventListener('pointercancel', endPointer, { signal });
    canvas.addEventListener('wheel', event => {
      event.preventDefault();
      zoomAt(Math.exp(-event.deltaY * 0.0018), event.clientX, event.clientY);
    }, { passive: false, signal });
    search.addEventListener('input', () => {
      query = search.value.trim().toLocaleLowerCase();
      requestDraw();
    }, { signal });
    typeSelect.addEventListener('change', () => {
      typeFilter = typeSelect.value;
      requestDraw();
    }, { signal });
    folderSelect.addEventListener('change', () => {
      folderFilter = folderSelect.value;
      requestDraw();
    }, { signal });
    orphanButton.addEventListener('click', () => {
      orphansOnly = !orphansOnly;
      orphanButton.setAttribute('aria-pressed', String(orphansOnly));
      orphanButton.classList.toggle('is-active', orphansOnly);
      requestDraw();
    }, { signal });
    reheatButton.addEventListener('click', () => {
      stopWorker();
      alpha = 1;
      userAdjusted = false;
      startWorkerLayout();
      requestDraw();
    }, { signal });
    fitButton.addEventListener('click', () => {
      userAdjusted = true;
      fitView();
    }, { signal });
    zoomOutButton.addEventListener('click', () => zoomAt(0.8), { signal });
    zoomInButton.addEventListener('click', () => zoomAt(1.25), { signal });

    resize();
    fitView();
    startWorkerLayout();
    requestDraw();
    return () => {
      controller.abort();
      observer.disconnect();
      themeObserver.disconnect();
      stopWorker();
      if (rafId) cancelAnimationFrame(rafId);
    };
  };

  const setupGraph = () => {
    const host = document.getElementById('graph-host');
    if (!host || host.dataset.graphState) return;
    host.dataset.graphState = 'loading';
    const controller = new AbortController();
    let retryTimer = 0;
    let cleanupView = null;
    if (cleanupGraph) cleanupGraph();
    cleanupGraph = () => {
      controller.abort();
      window.clearTimeout(retryTimer);
      if (cleanupView) cleanupView();
    };
    let attempts = 0;
    const load = async () => {
      if (!host.isConnected) return;
      try {
        const response = await fetch(host.dataset.graphUrl, { cache: 'no-store', signal: controller.signal });
        if (!host.isConnected) return;
        if (response.status === 202 && attempts++ < 300) {
          retryTimer = window.setTimeout(load, 200);
          return;
        }
        if (!response.ok) throw new Error('Unable to load graph');
        const data = await response.json();
        if (!host.isConnected) return;
        host.dataset.graphState = 'ready';
        cleanupView = renderGraphView(host, data);
      } catch (error) {
        if (error.name === 'AbortError' || !host.isConnected) return;
        host.dataset.graphState = 'error';
        host.innerHTML = '<div class="graph-status">Unable to load the graph.</div>';
      }
    };
    load();
  };

  /* Local graph in right sidebar ------------------------------------------- */

  let cleanupLocalGraph = null;
  let localGraphEnabled = store.get('local-graph') === '1';

  const syncLocalGraphButtons = () => {
    const shortcut = formatShortcut(BINDINGS['toggle-local-graph'] || '');
    document.querySelectorAll('[data-local-graph-toggle]').forEach(button => {
      const label = localGraphEnabled ? 'Hide local graph' : 'Show local graph';
      button.title = shortcut ? `${label} (${shortcut})` : label;
      button.setAttribute('aria-label', button.title);
      button.setAttribute('aria-pressed', String(localGraphEnabled));
    });
  };

  const renderLocalGraphCanvas = (host, data, fitButton, zoomOutButton, zoomInButton) => {
    const nodes = (Array.isArray(data.nodes) ? data.nodes : [])
      .filter(node => node && typeof node === 'object' && typeof node.path === 'string')
      .map(node => {
        const path = node.path;
        const fallback = path.split('/').pop().replace(/\.md$/i, '');
        const title = typeof node.title === 'string' && node.title ? node.title : fallback;
        return { title, path };
      });
    const links = [];
    const rawLinks = Array.isArray(data.links) ? data.links : [];
    for (const link of rawLinks) {
      if (!Array.isArray(link) || link.length < 2) continue;
      const source = Number(link[0]);
      const target = Number(link[1]);
      if (!Number.isInteger(source) || !Number.isInteger(target) || source < 0 || target < 0 ||
          source >= nodes.length || target >= nodes.length) continue;
      links.push([source, target]);
    }
    if (nodes.length <= 1) return null;
    const worldPoints = nodes.map((_, index) => {
      if (index === 0) return { x: 0, y: 0, baseRadius: 8.5 };
      const angle = ((index - 1) / Math.max(1, nodes.length - 1)) * Math.PI * 2 - Math.PI / 2;
      return {
        x: Math.cos(angle) * 100,
        y: Math.sin(angle) * 100,
        baseRadius: nodes.length <= 14 ? 5.8 : 4.8,
      };
    });

    const canvas = document.createElement('canvas');
    canvas.setAttribute('role', 'img');
    canvas.setAttribute('aria-label', 'Local note graph. Drag to pan, use the wheel to zoom, and click a node to open its note.');
    host.append(canvas);
    const context = canvas.getContext('2d');
    const controller = new AbortController();
    const { signal } = controller;
    const MIN_ZOOM = 0.05;
    const MAX_ZOOM = 16;
    let width = 1;
    let height = 1;
    let dpr = 1;
    let scale = 1;
    let offsetX = 0;
    let offsetY = 0;
    let hovered = -1;
    let pointerActive = false;
    let pointerNode = -1;
    let dragMoved = false;
    let userAdjusted = false;
    let pointerStart = { x: 0, y: 0 };
    let pointerStartOffset = { x: 0, y: 0 };
    const touchPointers = new Map();
    let pinchState = null;
    let rafId = 0;
    let colors = null;
    const readColors = () => {
      const style = getComputedStyle(root);
      const value = name => style.getPropertyValue(name).trim() || '#888';
      colors = {
        edge: value('--line'),
        accent: value('--accent'),
        text: value('--fg'),
        muted: value('--muted'),
      };
    };

    const nodeRadius = point => clamp(point.baseRadius * scale, 2.2, 52);
    const fitLocalView = () => {
      scale = clamp(Math.min(width, height) * 0.34 / 100, 0.25, 4);
      offsetX = width / 2;
      offsetY = height / 2;
      userAdjusted = false;
    };
    const nodeAt = (clientX, clientY) => {
      const rect = canvas.getBoundingClientRect();
      const worldX = (clientX - rect.left - offsetX) / scale;
      const worldY = (clientY - rect.top - offsetY) / scale;
      let best = -1;
      let bestDistance = Infinity;
      for (let index = 0; index < worldPoints.length; index++) {
        const point = worldPoints[index];
        const dx = point.x - worldX;
        const dy = point.y - worldY;
        const distance = dx * dx + dy * dy;
        const pick = (nodeRadius(point) + 6) / scale;
        if (distance <= pick * pick && distance < bestDistance) {
          best = index;
          bestDistance = distance;
        }
      }
      return best;
    };

    const draw = () => {
      if (!context) return;
      if (!colors) readColors();
      const edgeColor = colors.edge;
      const accent = colors.accent;
      const textColor = colors.text;
      const muted = colors.muted;
      context.setTransform(dpr, 0, 0, dpr, 0, 0);
      context.clearRect(0, 0, width, height);
      const points = worldPoints.map(point => ({
        x: point.x * scale + offsetX,
        y: point.y * scale + offsetY,
        radius: nodeRadius(point),
      }));
      context.strokeStyle = edgeColor;
      context.lineWidth = clamp(scale * 1.1, 0.6, 2);
      context.globalAlpha = 0.75;
      context.beginPath();
      for (const link of links) {
        const source = points[link[0]];
        const target = points[link[1]];
        if (!source || !target) continue;
        context.moveTo(source.x, source.y);
        context.lineTo(target.x, target.y);
      }
      context.stroke();
      context.globalAlpha = 1;
      for (const center of [true, false]) {
        context.fillStyle = center ? accent : muted;
        context.beginPath();
        let any = false;
        for (let index = 0; index < points.length; index++) {
          if ((index === 0) !== center) continue;
          const point = points[index];
          if (!point) continue;
          context.moveTo(point.x + point.radius, point.y);
          context.arc(point.x, point.y, point.radius, 0, Math.PI * 2);
          any = true;
        }
        if (any) context.fill();
      }
      if (hovered >= 0 && points[hovered]) {
        const point = points[hovered];
        context.lineWidth = 2;
        context.strokeStyle = textColor;
        context.beginPath();
        context.arc(point.x, point.y, point.radius, 0, Math.PI * 2);
        context.stroke();
      }
      const showAllLabels = nodes.length <= 9;
      const labelFont = clamp(10 * Math.sqrt(scale), 10, 20);
      context.font = `${labelFont}px system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`;
      context.textAlign = 'center';
      context.textBaseline = 'middle';
      context.fillStyle = textColor;
      for (let index = 0; index < nodes.length; index++) {
        if (!showAllLabels && index !== 0 && index !== hovered) continue;
        const point = points[index];
        if (!point) continue;
        const label = nodes[index].title.length > 22 ? nodes[index].title.slice(0, 21) + '…' : nodes[index].title;
        const y = point.y - point.radius - 7 < 8 ? point.y + point.radius + 8 : point.y - point.radius - 7;
        context.fillText(label, point.x, y);
      }
    };

    const requestDraw = () => {
      if (!rafId && host.isConnected) {
        rafId = requestAnimationFrame(() => {
          rafId = 0;
          draw();
        });
      }
    };
    const resize = () => {
      const rect = host.getBoundingClientRect();
      width = Math.max(1, Math.round(rect.width));
      height = Math.max(1, Math.round(rect.height));
      dpr = Math.min(2, window.devicePixelRatio || 1);
      canvas.width = Math.max(1, Math.round(width * dpr));
      canvas.height = Math.max(1, Math.round(height * dpr));
      if (!userAdjusted) fitLocalView();
      requestDraw();
    };
    const fitToView = () => {
      fitLocalView();
      requestDraw();
    };

    const observer = new ResizeObserver(resize);
    observer.observe(host);
    const themeObserver = new MutationObserver(() => {
      colors = null;
      requestDraw();
    });
    themeObserver.observe(root, { attributes: true, attributeFilter: ['data-theme', 'style'] });
    if (fitButton) {
      fitButton.hidden = false;
      fitButton.addEventListener('click', fitToView, { signal });
    }
    const zoomLocal = factor => {
      userAdjusted = true;
      const focusX = width / 2;
      const focusY = height / 2;
      const worldX = (focusX - offsetX) / scale;
      const worldY = (focusY - offsetY) / scale;
      scale = clamp(scale * factor, MIN_ZOOM, MAX_ZOOM);
      offsetX = focusX - worldX * scale;
      offsetY = focusY - worldY * scale;
      requestDraw();
    };
    if (zoomOutButton) {
      zoomOutButton.hidden = false;
      zoomOutButton.addEventListener('click', () => zoomLocal(0.8), { signal });
    }
    if (zoomInButton) {
      zoomInButton.hidden = false;
      zoomInButton.addEventListener('click', () => zoomLocal(1.25), { signal });
    }
    canvas.addEventListener('pointerdown', event => {
      if (event.button !== 0) return;
      if (event.pointerType === 'touch') {
        touchPointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
      }
      if (touchPointers.size >= 2) {
        const [first, second] = Array.from(touchPointers.values());
        const rect = canvas.getBoundingClientRect();
        const midpointX = (first.x + second.x) / 2 - rect.left;
        const midpointY = (first.y + second.y) / 2 - rect.top;
        pinchState = {
          distance: Math.max(1, Math.hypot(first.x - second.x, first.y - second.y)),
          scale,
          worldX: (midpointX - offsetX) / scale,
          worldY: (midpointY - offsetY) / scale,
        };
        pointerActive = false;
        pointerNode = -1;
        dragMoved = true;
        canvas.classList.remove('is-panning');
        if (canvas.setPointerCapture) canvas.setPointerCapture(event.pointerId);
        event.preventDefault();
        return;
      }
      pointerActive = true;
      dragMoved = false;
      pointerNode = nodeAt(event.clientX, event.clientY);
      pointerStart = { x: event.clientX, y: event.clientY };
      pointerStartOffset = { x: offsetX, y: offsetY };
      canvas.classList.add('is-panning');
      if (canvas.setPointerCapture) canvas.setPointerCapture(event.pointerId);
      event.preventDefault();
    }, { signal });
    window.addEventListener('pointermove', event => {
      if (touchPointers.has(event.pointerId)) {
        touchPointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
      }
      if (pinchState && touchPointers.size >= 2) {
        const [first, second] = Array.from(touchPointers.values());
        const distance = Math.max(1, Math.hypot(first.x - second.x, first.y - second.y));
        const rect = canvas.getBoundingClientRect();
        const midpointX = (first.x + second.x) / 2 - rect.left;
        const midpointY = (first.y + second.y) / 2 - rect.top;
        scale = clamp(
          pinchState.scale * (distance / pinchState.distance),
          MIN_ZOOM,
          MAX_ZOOM
        );
        offsetX = midpointX - pinchState.worldX * scale;
        offsetY = midpointY - pinchState.worldY * scale;
        userAdjusted = true;
        requestDraw();
        return;
      }
      if (!pointerActive) return;
      const dx = event.clientX - pointerStart.x;
      const dy = event.clientY - pointerStart.y;
      if (Math.hypot(dx, dy) > 3) dragMoved = true;
      if (dragMoved) {
        offsetX = pointerStartOffset.x + dx;
        offsetY = pointerStartOffset.y + dy;
        userAdjusted = true;
        requestDraw();
      }
    }, { signal });
    const endPointer = event => {
      if (touchPointers.has(event.pointerId)) {
        touchPointers.delete(event.pointerId);
        if (touchPointers.size < 2) pinchState = null;
      }
      if (pointerActive) {
        if (event.type === 'pointerup' && !dragMoved && pointerNode >= 0) {
          const node = nodes[pointerNode];
          if (node) openGraphNode(node.path);
        }
        pointerActive = false;
      }
      pointerNode = -1;
      canvas.classList.remove('is-panning');
      if (canvas.releasePointerCapture && canvas.hasPointerCapture && canvas.hasPointerCapture(event.pointerId)) {
        canvas.releasePointerCapture(event.pointerId);
      }
      requestDraw();
    };
    window.addEventListener('pointerup', endPointer, { signal });
    window.addEventListener('pointercancel', endPointer, { signal });
    canvas.addEventListener('pointermove', event => {
      if (pointerActive || pinchState) return;
      const hit = nodeAt(event.clientX, event.clientY);
      if (hit !== hovered) {
        hovered = hit;
        canvas.classList.toggle('is-node-hover', hit >= 0);
        requestDraw();
      }
    }, { signal });
    canvas.addEventListener('pointerleave', () => {
      if (!pointerActive && hovered !== -1) {
        hovered = -1;
        canvas.classList.remove('is-node-hover');
        requestDraw();
      }
    }, { signal });
    canvas.addEventListener('wheel', event => {
      event.preventDefault();
      const rect = canvas.getBoundingClientRect();
      const focusX = event.clientX - rect.left;
      const focusY = event.clientY - rect.top;
      const worldX = (focusX - offsetX) / scale;
      const worldY = (focusY - offsetY) / scale;
      scale = clamp(scale * Math.exp(-event.deltaY * 0.0018), MIN_ZOOM, MAX_ZOOM);
      offsetX = focusX - worldX * scale;
      offsetY = focusY - worldY * scale;
      userAdjusted = true;
      requestDraw();
    }, { passive: false, signal });

    resize();
    requestDraw();
    return () => {
      controller.abort();
      observer.disconnect();
      themeObserver.disconnect();
      if (rafId) cancelAnimationFrame(rafId);
      if (fitButton) fitButton.hidden = true;
      if (zoomOutButton) zoomOutButton.hidden = true;
      if (zoomInButton) zoomInButton.hidden = true;
    };
  };

  const setupLocalGraph = () => {
    if (cleanupLocalGraph) {
      cleanupLocalGraph();
      cleanupLocalGraph = null;
    }
    syncLocalGraphButtons();
    const aside = document.querySelector('.layout > aside');
    if (!aside) return;
    let panel = aside.querySelector('.local-graph-panel');
    if (!localGraphEnabled) {
      if (panel) panel.remove();
      return;
    }
    if (!panel) {
      panel = document.createElement('section');
      panel.className = 'local-graph-panel';
      panel.id = 'local-graph-panel';
      const heading = document.createElement('div');
      heading.className = 'local-graph-heading';
      const title = document.createElement('b');
      title.textContent = 'Local graph';
      const status = document.createElement('span');
      status.className = 'local-graph-status';
      const depthSelect = document.createElement('select');
      depthSelect.className = 'local-graph-depth';
      depthSelect.setAttribute('aria-label', 'Local graph link depth');
      for (const [value, label] of [['1', '1 hop'], ['2', '2 hops'], ['3', '3 hops']]) {
        const option = document.createElement('option');
        option.value = value;
        option.textContent = label;
        depthSelect.append(option);
      }
      const fitButton = document.createElement('button');
      fitButton.type = 'button';
      fitButton.className = 'local-graph-fit';
      fitButton.dataset.localGraphControl = 'fit';
      fitButton.textContent = 'Fit';
      fitButton.title = 'Fit local graph to view';
      fitButton.setAttribute('aria-label', 'Fit local graph to view');
      fitButton.hidden = true;
      const zoomOutButton = document.createElement('button');
      zoomOutButton.type = 'button';
      zoomOutButton.className = 'local-graph-fit';
      zoomOutButton.dataset.localGraphControl = 'zoom-out';
      zoomOutButton.textContent = '−';
      zoomOutButton.title = 'Zoom local graph out';
      zoomOutButton.setAttribute('aria-label', 'Zoom local graph out');
      zoomOutButton.hidden = true;
      const zoomInButton = document.createElement('button');
      zoomInButton.type = 'button';
      zoomInButton.className = 'local-graph-fit';
      zoomInButton.dataset.localGraphControl = 'zoom-in';
      zoomInButton.textContent = '+';
      zoomInButton.title = 'Zoom local graph in';
      zoomInButton.setAttribute('aria-label', 'Zoom local graph in');
      zoomInButton.hidden = true;
      heading.append(title, status, depthSelect, fitButton, zoomOutButton, zoomInButton);
      const body = document.createElement('div');
      body.className = 'local-graph-body';
      panel.append(heading, body);
      aside.insertBefore(panel, aside.firstChild);
    }
    const status = panel.querySelector('.local-graph-status');
    const body = panel.querySelector('.local-graph-body');
    const fitButton = panel.querySelector('[data-local-graph-control="fit"]');
    const zoomOutButton = panel.querySelector('[data-local-graph-control="zoom-out"]');
    const zoomInButton = panel.querySelector('[data-local-graph-control="zoom-in"]');
    const depthSelect = panel.querySelector('.local-graph-depth');
    const depth = clamp(Number(store.get('local-graph-depth')) || 1, 1, 3);
    if (depthSelect) {
      depthSelect.value = String(depth);
      depthSelect.onchange = () => {
        store.set('local-graph-depth', depthSelect.value);
        setupLocalGraph();
      };
    }
    body.replaceChildren();
    if (status) status.textContent = '';
    if (fitButton) fitButton.hidden = true;
    if (zoomOutButton) zoomOutButton.hidden = true;
    if (zoomInButton) zoomInButton.hidden = true;
    const encoded = currentNotePath();
    if (!encoded) {
      const empty = document.createElement('div');
      empty.className = 'local-graph-empty';
      empty.textContent = 'Open a note to view its local graph.';
      body.append(empty);
      return;
    }
    const controller = new AbortController();
    let retryTimer = 0;
    let cleanupView = null;
    cleanupLocalGraph = () => {
      controller.abort();
      window.clearTimeout(retryTimer);
      if (cleanupView) cleanupView();
    };
    let attempts = 0;
    const load = async () => {
      if (!body.isConnected) return;
      try {
        const response = await fetch('/local-graph/' + encoded + '?depth=' + depth, { cache: 'no-store', signal: controller.signal });
        if (!body.isConnected) return;
        if (response.status === 202 && attempts++ < 300) {
          retryTimer = window.setTimeout(load, 200);
          return;
        }
        if (!response.ok) throw new Error('Unable to load local graph');
        const data = await response.json();
        if (!body.isConnected) return;
        const count = Array.isArray(data.nodes) ? Math.max(0, data.nodes.length - 1) : 0;
        if (status) status.textContent = count === 0 ? 'No linked notes' : `${count} ${count === 1 ? 'neighbor' : 'neighbors'}`;
        if (count === 0) {
          const empty = document.createElement('div');
          empty.className = 'local-graph-empty';
          empty.textContent = 'No linked notes';
          body.append(empty);
          return;
        }
        cleanupView = renderLocalGraphCanvas(body, data, fitButton, zoomOutButton, zoomInButton);
      } catch (error) {
        if (error.name === 'AbortError' || !body.isConnected) return;
        if (status) status.textContent = 'Unable to load';
      }
    };
    load();
  };

  const toggleLocalGraph = () => {
    localGraphEnabled = !localGraphEnabled;
    store.set('local-graph', localGraphEnabled ? '1' : '0');
    setupLocalGraph();
  };

  /* Note edit mode --------------------------------------------------------- */

  let editModeActive = false;
  let editModeLoading = false;
  let editSession = null;
  const editDirty = () => !!(editModeActive && editSession && editSession.dirty);
  const editSaving = () => !!(editModeActive && editSession && editSession.saving);
  const confirmDiscardEdit = () => !editDirty() || window.confirm('Discard unsaved changes?');
  window.addEventListener('beforeunload', event => {
    if (!editDirty()) return;
    event.preventDefault();
    event.returnValue = '';
  });

  const syncEditModeButtons = () => {
    const noteAvailable = !!currentNotePath() && !readOnly;
    const shortcut = formatShortcut(BINDINGS['toggle-edit-mode'] || '');
    document.querySelectorAll('[data-edit-mode-toggle]').forEach(button => {
      const label = readOnly ? 'Read-only mode' : editModeActive ? 'Stop editing' : (noteAvailable ? 'Edit note' : 'Open a note to edit');
      button.title = shortcut ? `${label} (${shortcut})` : label;
      button.setAttribute('aria-label', button.title);
      button.setAttribute('aria-pressed', String(editModeActive));
      button.disabled = readOnly || (!noteAvailable && !editModeActive);
    });
  };

  const leaveNoteEdit = restore => {
    const session = editSession;
    editSession = null;
    editModeActive = false;
    body.classList.remove('edit-mode');
    if (session) {
      if (session.cleanup) session.cleanup();
      if (session.wrapper && session.wrapper.isConnected) session.wrapper.remove();
      if (restore && session.article && session.article.isConnected) session.article.hidden = false;
    }
    syncEditModeButtons();
  };

  const enterNoteEdit = (encoded, source, etag) => {
    const article = document.querySelector('.layout > main > article');
    if (!article || !article.parentElement) {
      showToast('Open a Markdown note before editing.', true);
      return;
    }
    const main = article.parentElement;
    const wrapper = document.createElement('div');
    wrapper.className = 'note-editor';
    wrapper.id = 'note-editor';
    const toolbar = document.createElement('div');
    toolbar.className = 'note-editor-toolbar';
    const formatting = document.createElement('div');
    formatting.className = 'note-editor-formatting';
    formatting.setAttribute('role', 'toolbar');
    formatting.setAttribute('aria-label', 'Markdown formatting');
    const status = document.createElement('span');
    status.className = 'note-editor-status';
    status.textContent = 'Editing raw Markdown';
    const saveButton = document.createElement('button');
    saveButton.type = 'button';
    saveButton.className = 'note-editor-button primary';
    saveButton.textContent = 'Save';
    const cancelButton = document.createElement('button');
    cancelButton.type = 'button';
    cancelButton.className = 'note-editor-button';
    cancelButton.textContent = 'Cancel';
    toolbar.append(formatting, status, saveButton, cancelButton);
    const textarea = document.createElement('textarea');
    textarea.className = 'note-editor-textarea';
    textarea.id = 'note-editor-textarea';
    textarea.spellcheck = false;
    textarea.setAttribute('aria-label', 'Edit note Markdown');
    textarea.value = source;
    wrapper.append(toolbar, textarea);
    article.hidden = true;
    main.insertBefore(wrapper, article);
    body.classList.add('edit-mode');

    const controller = new AbortController();
    const { signal } = controller;
    const session = {
      encoded,
      article,
      wrapper,
      textarea,
      status,
      original: source,
      etag: etag || '',
      dirty: false,
      saving: false,
      cleanup: () => controller.abort(),
    };
    editSession = session;
    editModeActive = true;

    const updateDirty = () => {
      session.dirty = textarea.value !== session.original;
      if (!session.saving) status.textContent = session.dirty ? 'Unsaved changes' : 'Editing raw Markdown';
      syncEditModeButtons();
    };
    const replaceSelection = (start, end, text, selectStart, selectEnd) => {
      textarea.focus();
      textarea.setRangeText(text, start, end, 'select');
      if (typeof selectStart === 'number') {
        textarea.setSelectionRange(start + selectStart, start + (typeof selectEnd === 'number' ? selectEnd : selectStart));
      }
      updateDirty();
    };
    const wrapSelection = (before, after, placeholder) => {
      const start = textarea.selectionStart;
      const end = textarea.selectionEnd;
      const selected = textarea.value.slice(start, end);
      const inner = selected || placeholder;
      const text = before + inner + after;
      const selectStart = start + before.length;
      replaceSelection(start, end, text, selectStart, selectStart + inner.length);
    };
    const prefixLines = prefix => {
      const value = textarea.value;
      const start = value.lastIndexOf('\n', Math.max(0, textarea.selectionStart - 1)) + 1;
      let end = value.indexOf('\n', textarea.selectionEnd);
      if (end === -1) end = value.length;
      const block = value.slice(start, end);
      const lines = block.split('\n').map(line => line.startsWith(prefix) ? line.slice(prefix.length) : prefix + line);
      const replacement = lines.join('\n');
      replaceSelection(start, end, replacement, 0, replacement.length);
    };
    const formatButtons = [
      { label: 'H', title: 'Heading', run: () => prefixLines('## ') },
      { label: 'B', title: 'Bold (Ctrl+B)', run: () => wrapSelection('**', '**', 'bold text') },
      { label: 'I', title: 'Italic (Ctrl+I)', run: () => wrapSelection('*', '*', 'italic text') },
      { label: '</>', title: 'Inline code', run: () => wrapSelection('`', '`', 'code') },
      {
        label: 'Link',
        title: 'Insert link',
        run: () => {
          const start = textarea.selectionStart;
          const end = textarea.selectionEnd;
          const selected = textarea.value.slice(start, end);
          const label = selected || 'link text';
          const text = '[' + label + '](url)';
          const urlStart = start + label.length + 3;
          replaceSelection(start, end, text, urlStart, urlStart + 3);
        }
      },
      { label: 'List', title: 'Bullet list', run: () => prefixLines('- ') },
      { label: 'Quote', title: 'Quote', run: () => prefixLines('> ') }
    ];
    for (const spec of formatButtons) {
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'note-editor-button note-editor-format';
      button.textContent = spec.label;
      button.title = spec.title;
      button.setAttribute('aria-label', spec.title);
      button.addEventListener('click', spec.run, { signal });
      formatting.append(button);
    }

    const cancel = () => {
      if (session.saving) return;
      if (session.dirty && !window.confirm('Discard unsaved changes?')) return;
      leaveNoteEdit(true);
    };
    const save = async force => {
      if (session.saving) return;
      const contentToSave = textarea.value;
      session.saving = true;
      saveButton.disabled = true;
      cancelButton.disabled = true;
      textarea.readOnly = true;
      status.textContent = 'Saving…';
      try {
        const headers = {
          'X-VaultLite-Token': runtimeToken,
          'Content-Type': 'text/plain; charset=utf-8',
        };
        if (session.etag) headers['X-VaultLite-If-Match'] = session.etag;
        if (force) headers['X-VaultLite-Force'] = '1';
        const response = await fetch('/api/note/' + encoded, {
          method: 'POST',
          headers,
          body: contentToSave,
        });
        if (response.status === 409) {
          if (editSession !== session) return;
          textarea.readOnly = false;
          session.saving = false;
          saveButton.disabled = false;
          cancelButton.disabled = false;
          const allow = window.confirm('This note changed on disk since you opened it.\n\nOverwrite the version on disk with your edits?');
          if (!allow) {
            status.textContent = 'Conflict on disk — reload the note or save again to overwrite';
            return;
          }
          await save(true);
          return;
        }
        if (!response.ok) {
          const message = await response.text();
          throw new Error(message || 'Unable to save note');
        }
        let newEtag = '';
        try {
          const data = await response.json();
          if (data && typeof data.etag === 'string') newEtag = data.etag;
        } catch (_) { /* older server response */ }
        if (editSession !== session) return;
        textarea.readOnly = false;
        session.original = contentToSave;
        session.etag = newEtag;
        session.dirty = false;
        session.saving = false;
        leaveNoteEdit(false);
        showToast('Note saved.');
        await navigateNote(location.pathname + location.search + location.hash, false);
        await syncRevisionFromServer();
        loadTags();
      } catch (error) {
        if (editSession === session) {
          textarea.readOnly = false;
          session.saving = false;
          saveButton.disabled = false;
          cancelButton.disabled = false;
          status.textContent = 'Save failed';
          showToast(error.message || 'Could not save note.', true);
        }
      }
    };
    session.save = () => save(false);

    textarea.addEventListener('input', updateDirty, { signal });
    textarea.addEventListener('keydown', event => {
      if (event.isComposing) return;
      const modifier = event.ctrlKey || event.metaKey;
      if (modifier && event.key.toLowerCase() === 's') {
        event.preventDefault();
        save(false);
      } else if (event.key === 'Escape') {
        event.preventDefault();
        if (!session.saving) cancel();
      } else if (modifier && !event.shiftKey && event.key.toLowerCase() === 'b') {
        event.preventDefault();
        wrapSelection('**', '**', 'bold text');
      } else if (modifier && !event.shiftKey && event.key.toLowerCase() === 'i') {
        event.preventDefault();
        wrapSelection('*', '*', 'italic text');
      }
    }, { signal });
    saveButton.addEventListener('click', () => save(false), { signal });
    cancelButton.addEventListener('click', cancel, { signal });
    syncEditModeButtons();
    textarea.focus();
  };

  const toggleEditMode = async () => {
    if (readOnly) {
      showToast('Vault is open in read-only mode.', true);
      return;
    }
    if (editSaving()) {
      showToast('Wait for the current save to finish.', true);
      return;
    }
    if (editModeActive) {
      if (editSession && editSession.dirty && !window.confirm('Discard unsaved changes?')) return;
      leaveNoteEdit(true);
      return;
    }
    if (editModeLoading) return;
    const encoded = currentNotePath();
    if (!encoded) {
      showToast('Open a Markdown note before editing.', true);
      return;
    }
    editModeLoading = true;
    try {
      const response = await fetch('/raw/' + encoded, { cache: 'no-store' });
      if (!response.ok) throw new Error('Could not load note source');
      const source = await response.text();
      const etag = response.headers.get('ETag') || '';
      if (currentNotePath() !== encoded) return;
      if (!editModeActive) enterNoteEdit(encoded, source, etag);
    } catch (_) {
      showToast('Could not load note source.', true);
    } finally {
      editModeLoading = false;
    }
  };

  const reloadEditFromDisk = async () => {
    const session = editSession;
    if (!session || session.dirty) return false;
    try {
      const response = await fetch('/raw/' + session.encoded, { cache: 'no-store' });
      if (!response.ok) return false;
      const source = await response.text();
      if (editSession !== session || session.dirty) return false;
      session.original = source;
      session.etag = response.headers.get('ETag') || '';
      session.textarea.value = source;
      session.dirty = false;
      session.status.textContent = 'Reloaded changed note from disk';
      return true;
    } catch (_) {
      return false;
    }
  };

  /* In-page navigation ----------------------------------------------------- */

  let navigationController = null;
  let currentLocation = location.pathname + location.search + location.hash;
  const navigateNote = async (url, pushState, options = {}) => {
    if (!options.skipEditGuard && editSaving()) {
      showToast('Wait for the save to finish.', true);
      return false;
    }
    if (!options.skipEditGuard && editDirty() && !confirmDiscardEdit()) return false;
    const target = new URL(url, location.href);
    let path = target.pathname;
    if (path.startsWith('/file/') && path.toLowerCase().endsWith('.md')) path = path.replace(/^\/file\//, '/note/');
    const isGraph = path === '/graph';
    const isNote = path.startsWith('/note/');
    const isImage = path.startsWith('/image/');
    const isBase = path.startsWith('/base/');
    const isCanvas = path.startsWith('/canvas/');
    const isFile = path.startsWith('/file/');
    let rootIndexPath = null;
    let kind = isGraph ? 'graph' : isNote ? 'note' : isImage ? 'image' : isBase ? 'base' : isCanvas ? 'canvas' : isFile ? 'file' : null;
    if (!kind && path === '/') {
      rootIndexPath = rootNotePath();
      if (rootIndexPath) kind = 'note';
    }
    if (!kind) return false;
    if (navigationController) navigationController.abort();
    navigationController = new AbortController();
    content.classList.add('is-loading');
    const savedScroll = window.scrollY;
    try {
      const encodedPath = isGraph
        ? ''
        : rootIndexPath || path.replace(/^\/(note|image|base|canvas|file)\//, '');
      const fragmentUrl = isGraph
        ? '/fragment/graph'
        : '/fragment/' + kind + '/' + encodedPath + (kind === 'base' ? target.search : '');
      const response = await fetch(fragmentUrl, { signal: navigationController.signal, cache: 'default' });
      if (!response.ok) throw new Error('Unable to load view');
      if (cleanupGraph) {
        cleanupGraph();
        cleanupGraph = null;
      }
      if (cleanupLocalGraph) {
        cleanupLocalGraph();
        cleanupLocalGraph = null;
      }
      if (editModeActive) leaveNoteEdit(false);
      content.innerHTML = await response.text();
      decorateTags(content);
      enhanceTables(content);
      content.classList.remove('is-loading');
      if (pushState) history.pushState({}, '', path + target.search + target.hash);
      currentLocation = location.pathname + location.search + location.hash;
      const title = content.querySelector('.note-title')?.textContent || 'Vault';
      document.title = title + ' · VaultLite';
      applyWrap('right', getWrap('right'));
      if (mobileQuery.matches) rightSidebar.set(true, false);
      else rightSidebar.sync();
      syncTocControls();
      setupToc();
      setupCanvas();
      setupGraph();
      setupLocalGraph();
      setupCodeView();
      syncEditModeButtons();
      if (kind === 'note' || kind === 'image' || kind === 'file') hydrateBacklinks(encodedPath);
      syncActiveFile();
      if (target.hash) {
        const id = decodeFragment(target.hash.slice(1));
        requestAnimationFrame(() => {
          if (scrollToHeading) scrollToHeading(id);
          if (!scrollToHeading) document.getElementById(id)?.scrollIntoView();
        });
      } else if (options.preserveScroll) {
        requestAnimationFrame(() => window.scrollTo(0, savedScroll));
      } else {
        window.scrollTo(0, 0);
      }
      return true;
    } catch (error) {
      content.classList.remove('is-loading');
      if (error.name !== 'AbortError') location.assign(path + target.search + target.hash);
      return false;
    }
  };
  const openGraph = () => {
    if (location.pathname === '/graph') return;
    navigateNote('/graph', true);
  };
  document.addEventListener('click', event => {
    const anchor = event.target.closest && event.target.closest('a[href]');
    if (!anchor || event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || anchor.target) return;
    try {
      const target = new URL(anchor.href, location.href);
      const sameOrigin = target.origin === location.origin;
      if (sameOrigin && (target.pathname === '/graph' || target.pathname.startsWith('/note/') || target.pathname.startsWith('/image/') || target.pathname.startsWith('/base/') || target.pathname.startsWith('/canvas/') || target.pathname.startsWith('/file/'))) {
        event.preventDefault();
        if (mobileQuery.matches) leftSidebar.set(true, false);
        navigateNote(target.href, true);
      }
    } catch (_) { /* not a local URL */ }
  });
  tree.addEventListener('click', event => {
    if (mobileQuery.matches && event.target.closest && event.target.closest('a.file')) leftSidebar.set(true);
  });
  document.addEventListener('click', event => {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const image = event.target.closest && event.target.closest('article img');
    if (!image) return;
    if (image.closest('a[href]')) return;
    const src = image.getAttribute('src') || '';
    if (!src.startsWith('/asset/')) return;
    event.preventDefault();
    navigateNote('/image/' + src.slice('/asset/'.length), true);
  });
  window.addEventListener('popstate', () => {
    if (editSaving()) {
      history.pushState({}, '', currentLocation);
      showToast('Wait for the save to finish.', true);
      return;
    }
    if (editDirty()) {
      if (!confirmDiscardEdit()) {
        history.pushState({}, '', currentLocation);
        return;
      }
      leaveNoteEdit(true);
    }
    if (location.pathname === '/graph' || location.pathname.startsWith('/note/') || location.pathname.startsWith('/image/') || location.pathname.startsWith('/base/') || location.pathname.startsWith('/canvas/') || location.pathname.startsWith('/file/')) {
      navigateNote(location.href, false, { skipEditGuard: true });
    } else {
      location.reload();
    }
  });

  /* Live vault updates ----------------------------------------------------- */

  let currentRevision = null;
  let revisionTimer = 0;
  let revisionInFlight = false;
  const scrollToInitialHash = () => {
    if (!location.hash) return;
    const id = decodeFragment(location.hash.slice(1));
    requestAnimationFrame(() => {
      if (scrollToHeading) scrollToHeading(id);
      else document.getElementById(id)?.scrollIntoView({ block: 'start' });
    });
  };
  const syncRevisionFromServer = async () => {
    try {
      const response = await fetch('/revision', { cache: 'no-store' });
      if (!response.ok) return;
      const data = await response.json();
      if (typeof data.revision === 'number') currentRevision = data.revision;
    } catch (_) { /* keep polling */ }
  };
  const handleExternalChange = async () => {
    await refreshTree();
    if (editModeActive) {
      if (editSession && editSession.dirty) {
        editSession.externalChanged = true;
        editSession.status.textContent = 'Changed on disk — saving will ask before overwriting';
        showToast('Note changed on disk.');
      } else if (!(await reloadEditFromDisk())) {
        showToast('Vault files changed on disk.');
      }
      return;
    }
    showToast('Vault updated from disk.');
    await navigateNote(location.href, false, { preserveScroll: true, skipEditGuard: true });
    scheduleContentSearch();
  };
  const pollRevision = async () => {
    if (!revisionInFlight && document.visibilityState === 'visible') {
      revisionInFlight = true;
      try {
        const response = await fetch('/revision', { cache: 'no-store' });
        if (response.ok) {
          const data = await response.json();
          if (typeof data.revision === 'number') {
            if (currentRevision === null) currentRevision = data.revision;
            else if (data.revision !== currentRevision) {
              currentRevision = data.revision;
              await handleExternalChange();
            }
          }
        }
      } catch (_) { /* server may be restarting */ }
      revisionInFlight = false;
    }
    revisionTimer = window.setTimeout(pollRevision, 1500);
  };

  /* Archive/Compress ------------------------------------------------------- */

  const archiveDialog = document.getElementById('archive-dialog');
  const archiveElements = {
    dialog: archiveDialog,
    custom: document.getElementById('archive-custom-options'),
    include: document.getElementById('archive-include'),
    exclude: document.getElementById('archive-exclude'),
    includeFolders: document.getElementById('archive-include-folders'),
    excludeFolders: document.getElementById('archive-exclude-folders'),
    target: document.getElementById('archive-target'),
    progress: document.getElementById('archive-progress'),
    stage: document.getElementById('archive-stage'),
    progressbar: document.getElementById('archive-progressbar'),
    progressBar: document.getElementById('archive-progress-bar'),
    detail: document.getElementById('archive-progress-detail'),
    start: document.getElementById('archive-start'),
    cancel: document.getElementById('archive-cancel')
  };
  let archiveRunId = 0;
  let archivePollTimer = 0;
  let archiveBusy = false;
  let activeArchiveJob = null;
  let archiveTarget = null;

  const archiveModes = () => Array.from(document.querySelectorAll('input[name="archive-mode"]'));
  const archiveModeValue = () => {
    const checked = archiveModes().find(input => input.checked);
    return checked ? checked.value : 'notes';
  };
  const formatArchiveBytes = value => {
    const number = Math.max(0, Number(value) || 0);
    if (number < 1024) return Math.round(number) + ' B';
    if (number < 1024 * 1024) return (number / 1024).toFixed(1) + ' KB';
    if (number < 1024 * 1024 * 1024) return (number / (1024 * 1024)).toFixed(1) + ' MB';
    return (number / (1024 * 1024 * 1024)).toFixed(2) + ' GB';
  };
  const syncArchiveCustom = () => {
    if (archiveElements.custom) archiveElements.custom.hidden = archiveModeValue() !== 'custom';
  };
  const stopArchivePolling = () => {
    window.clearTimeout(archivePollTimer);
    archivePollTimer = 0;
  };
  const setArchiveProgress = options => {
    if (!archiveElements.progress) return;
    const label = options.label || 'Working…';
    const detail = options.detail || '';
    const indeterminate = options.indeterminate || options.percent === null || options.percent === undefined;
    const percent = indeterminate ? 0 : clamp(Math.round(options.percent), 0, 100);
    archiveElements.progress.hidden = false;
    archiveElements.progress.dataset.state = options.error ? 'error' : 'running';
    archiveElements.stage.textContent = label;
    archiveElements.detail.textContent = detail;
    archiveElements.progressbar.classList.toggle('is-indeterminate', indeterminate);
    archiveElements.progressBar.style.width = indeterminate ? '' : percent + '%';
    archiveElements.progressbar.setAttribute('aria-valuenow', String(percent));
  };
  const setArchiveControlsEnabled = enabled => {
    archiveElements.start.disabled = !enabled;
    if (archiveElements.include) archiveElements.include.disabled = !enabled;
    if (archiveElements.exclude) archiveElements.exclude.disabled = !enabled;
    if (archiveElements.includeFolders) archiveElements.includeFolders.disabled = !enabled;
    if (archiveElements.excludeFolders) archiveElements.excludeFolders.disabled = !enabled;
    archiveModes().forEach(input => { input.disabled = !enabled; });
  };
  const archiveRequest = (path, payload) => fetch(path, {
    method: 'POST',
    headers: {
      'X-VaultLite-Token': runtimeToken,
      'Content-Type': 'application/json'
    },
    body: JSON.stringify(payload)
  });
  const archiveErrorMessage = async response => {
    const text = (await response.text()).trim();
    if (!text) return 'Archive request failed (' + response.status + ')';
    try {
      const data = JSON.parse(text);
      if (data && typeof data.error === 'string') return data.error;
    } catch (_) { /* plain text error */ }
    return text;
  };
  const cancelArchiveJob = jobId => {
    if (!jobId) return;
    archiveRequest('/api/archive/cancel', { job: jobId }).catch(() => {});
  };
  const failArchive = (error, runId) => {
    if (runId !== undefined && runId !== archiveRunId) return;
    stopArchivePolling();
    const failedJob = activeArchiveJob;
    archiveBusy = false;
    activeArchiveJob = null;
    cancelArchiveJob(failedJob);
    setArchiveControlsEnabled(true);
    archiveElements.start.textContent = 'Try again';
    archiveElements.cancel.textContent = 'Close';
    setArchiveProgress({
      label: 'Archive failed',
      percent: 0,
      detail: error && error.message ? error.message : String(error || 'Unable to archive vault.'),
      error: true
    });
    showToast(error && error.message ? error.message : 'Could not archive vault.', true);
  };
  const updateArchiveProgress = progress => {
    const stage = progress.stage;
    const filesDone = Number(progress.files_done) || 0;
    const filesTotal = Number(progress.files_total) || 0;
    const bytesDone = Number(progress.bytes_done) || 0;
    const bytesTotal = Number(progress.bytes_total) || 0;
    const archiveBytes = Number(progress.archive_bytes) || 0;
    if (stage === 'scanning') {
      setArchiveProgress({
        label: 'Scanning vault…',
        indeterminate: true,
        detail: `${filesTotal} ${filesTotal === 1 ? 'file' : 'files'} · ${formatArchiveBytes(bytesTotal)}`
      });
    } else if (stage === 'archiving') {
      const fraction = bytesTotal > 0
        ? bytesDone / bytesTotal
        : filesTotal > 0 ? filesDone / filesTotal : 0;
      setArchiveProgress({
        label: 'Writing archive…',
        percent: Math.min(100, fraction * 100),
        detail: `${filesDone} / ${filesTotal} files · ${formatArchiveBytes(bytesDone)} / ${formatArchiveBytes(bytesTotal)} · archive ${formatArchiveBytes(archiveBytes)}`
      });
    } else if (stage === 'finalizing') {
      setArchiveProgress({
        label: 'Finalizing archive…',
        percent: 100,
        detail: `${filesTotal} ${filesTotal === 1 ? 'file' : 'files'} · ${formatArchiveBytes(archiveBytes)}`
      });
    } else if (stage === 'ready') {
      setArchiveProgress({
        label: 'Archive ready',
        percent: 100,
        detail: `${filesTotal} ${filesTotal === 1 ? 'file' : 'files'} · ${formatArchiveBytes(archiveBytes)}`
      });
    } else if (stage === 'error') {
      throw new Error(progress.error || 'Archive failed.');
    }
  };
  const downloadArchive = async (jobId, filename, archiveBytes, runId) => {
    if (androidBridge) {
      const downloadUrl = location.origin + '/archive-download/' + encodeURIComponent(jobId);
      if (typeof androidBridge.openArchiveDownload === 'function') {
        try { androidBridge.openArchiveDownload(downloadUrl); } catch (_) { /* fall back to link */ }
      } else {
        const link = document.createElement('a');
        link.href = downloadUrl;
        link.download = filename || 'vault-archive.zip';
        link.style.display = 'none';
        document.body.append(link);
        link.click();
        link.remove();
      }
      archiveBusy = false;
      activeArchiveJob = null;
      setArchiveControlsEnabled(true);
      archiveElements.start.textContent = 'Create another';
      archiveElements.cancel.textContent = 'Close';
      setArchiveProgress({
        label: 'Archive download opened in browser',
        percent: 100,
        detail: filename || 'vault-archive.zip'
      });
      showToast('Opening archive download in the browser.');
      return;
    }
    setArchiveProgress({
      label: 'Downloading archive…',
      percent: 0,
      detail: formatArchiveBytes(archiveBytes)
    });
    const response = await archiveRequest('/api/archive/download', { job: jobId });
    if (!response.ok) throw new Error(await archiveErrorMessage(response));
    const total = Number(response.headers.get('Content-Length')) || Number(archiveBytes) || 0;
    const chunks = [];
    let received = 0;
    if (response.body && response.body.getReader) {
      const reader = response.body.getReader();
      while (true) {
        const { done, value } = await reader.read();
        if (runId !== archiveRunId) {
          try { await reader.cancel(); } catch (_) { /* already closed */ }
          return;
        }
        if (done) break;
        chunks.push(value);
        received += value.length;
        const percent = total > 0 ? Math.min(100, (received / total) * 100) : null;
        setArchiveProgress({
          label: 'Downloading archive…',
          percent,
          indeterminate: percent === null,
          detail: total > 0
            ? `${formatArchiveBytes(received)} / ${formatArchiveBytes(total)}`
            : formatArchiveBytes(received)
        });
      }
    } else {
      const blob = await response.blob();
      chunks.push(blob);
      received = blob.size;
    }
    const blob = new Blob(chunks, { type: 'application/zip' });
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = filename || 'vault-archive.zip';
    link.style.display = 'none';
    document.body.append(link);
    link.click();
    link.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 60000);
    archiveBusy = false;
    activeArchiveJob = null;
    setArchiveControlsEnabled(true);
    archiveElements.start.textContent = 'Create another';
    archiveElements.cancel.textContent = 'Close';
    setArchiveProgress({
      label: 'Archive downloaded',
      percent: 100,
      detail: `${filename || 'vault-archive.zip'} · ${formatArchiveBytes(received)}`
    });
    showToast('Vault archive downloaded.');
  };
  const pollArchiveJob = async (jobId, runId) => {
    if (runId !== archiveRunId || activeArchiveJob !== jobId) return;
    try {
      const response = await archiveRequest('/api/archive/status', { job: jobId });
      if (!response.ok) throw new Error(await archiveErrorMessage(response));
      const progress = await response.json();
      if (runId !== archiveRunId || activeArchiveJob !== jobId) return;
      updateArchiveProgress(progress);
      if (progress.stage === 'ready') {
        await downloadArchive(jobId, progress.filename || 'vault-archive.zip', progress.archive_bytes, runId);
        return;
      }
      archivePollTimer = window.setTimeout(() => pollArchiveJob(jobId, runId), 150);
    } catch (error) {
      failArchive(error, runId);
    }
  };
  const startArchive = async () => {
    if (archiveBusy) return;
    if (palette.isOpen()) palette.close();
    archiveBusy = true;
    const runId = ++archiveRunId;
    setArchiveControlsEnabled(false);
    archiveElements.start.textContent = 'Archiving…';
    archiveElements.cancel.textContent = 'Cancel';
    setArchiveProgress({ label: 'Starting archive…', indeterminate: true, detail: '' });
    const payload = {
      mode: archiveModeValue(),
      include: archiveElements.include ? archiveElements.include.value : '',
      exclude: archiveElements.exclude ? archiveElements.exclude.value : '',
      includeFolders: archiveElements.includeFolders ? archiveElements.includeFolders.value : '',
      excludeFolders: archiveElements.excludeFolders ? archiveElements.excludeFolders.value : ''
    };
    if (archiveTarget) payload.path = archiveTarget;
    try {
      const response = await archiveRequest('/api/archive', payload);
      if (!response.ok) throw new Error(await archiveErrorMessage(response));
      const data = await response.json();
      if (runId !== archiveRunId) return;
      activeArchiveJob = data.job;
      pollArchiveJob(data.job, runId);
    } catch (error) {
      failArchive(error, runId);
    }
  };
  const closeArchiveDialog = () => {
    stopArchivePolling();
    const job = activeArchiveJob;
    archiveRunId++;
    archiveBusy = false;
    activeArchiveJob = null;
    cancelArchiveJob(job);
    if (archiveElements.dialog) archiveElements.dialog.hidden = true;
    body.classList.remove('archive-open');
  };
  const openArchiveDialog = (options = {}) => {
    if (!archiveElements.dialog) return;
    if (palette.isOpen()) palette.close();
    stopArchivePolling();
    const oldJob = activeArchiveJob;
    activeArchiveJob = null;
    cancelArchiveJob(oldJob);
    archiveRunId++;
    archiveBusy = false;
    archiveTarget = typeof options.target === 'string' && options.target ? options.target : null;
    if (archiveElements.target) {
      archiveElements.target.hidden = !archiveTarget;
      archiveElements.target.textContent = archiveTarget ? 'Selected path: ' + archiveTarget : '';
    }
    if (archiveTarget && options.mode) {
      const targetMode = archiveModes().find(input => input.value === options.mode);
      if (targetMode) targetMode.checked = true;
    }
    archiveElements.progress.hidden = true;
    archiveElements.progress.dataset.state = 'running';
    archiveElements.start.disabled = false;
    archiveElements.start.textContent = 'Create archive';
    archiveElements.cancel.textContent = 'Cancel';
    setArchiveControlsEnabled(true);
    syncArchiveCustom();
    archiveElements.dialog.hidden = false;
    body.classList.add('archive-open');
    window.requestAnimationFrame(() => {
      if (options.autoStart) {
        startArchive();
        return;
      }
      const checked = archiveModes().find(input => input.checked);
      if (checked) checked.focus();
    });
  };
  if (archiveElements.dialog) {
    archiveModes().forEach(input => input.addEventListener('change', syncArchiveCustom));
    archiveElements.start.addEventListener('click', startArchive);
    archiveElements.cancel.addEventListener('click', closeArchiveDialog);
    archiveElements.dialog.addEventListener('mousedown', event => {
      if (event.target === archiveElements.dialog) closeArchiveDialog();
    });
  }

  /* Syntax highlighting for code files ------------------------------------ */

  const CODE_KEYWORDS = [
    'abstract', 'as', 'async', 'auto', 'await', 'bool', 'boolean', 'break', 'byte', 'case', 'catch', 'chan',
    'char', 'class', 'const', 'continue', 'crate', 'def', 'default', 'defer', 'del', 'delete', 'do', 'double',
    'dyn', 'elif', 'else', 'enum', 'except', 'export', 'extends', 'extern', 'false', 'final', 'finally',
    'float', 'fn', 'for', 'from', 'func', 'function', 'global', 'go', 'goto', 'if', 'impl', 'import', 'in',
    'instanceof', 'int', 'interface', 'internal', 'is', 'lambda', 'let', 'long', 'loop', 'map', 'match', 'mod',
    'move', 'mut', 'namespace', 'new', 'nil', 'none', 'nonlocal', 'not', 'null', 'of', 'or', 'package', 'pass',
    'private', 'protected', 'pub', 'public', 'raise', 'range', 'readonly', 'record', 'ref', 'return', 'select',
    'self', 'Self', 'short', 'signed', 'static', 'struct', 'super', 'switch', 'template', 'this', 'throw',
    'trait', 'true', 'try', 'type', 'typedef', 'typename', 'typeof', 'undefined', 'union', 'unsafe',
    'unsigned', 'use', 'using', 'var', 'virtual', 'void', 'volatile', 'where', 'while', 'with', 'yield',
    'None', 'True', 'False', 'NULL', 'TRUE', 'FALSE'
  ];
  const escapeCodeRegExp = value => value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const codeKeywordPattern = '\\b(?:' + CODE_KEYWORDS.map(escapeCodeRegExp).join('|') + ')\\b';
  const codeRegexCache = new Map();

  const codeLanguageSpec = language => {
    if (codeRegexCache.has(language)) return codeRegexCache.get(language);
    const lower = language.toLowerCase();
    let spec;
    if (lower === 'json' || lower === 'jsonc' || lower === 'json5') {
      const regex = /("(?:\\.|[^"\\])*")(?=\s*:)|"(?:\\.|[^"\\])*"|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?|\b(?:true|false|null)\b|[{}[\],:]/g;
      spec = {
        regex,
        classify: match => {
          const token = match[0];
          if (token.startsWith('"')) {
            const rest = match.input.slice(regex.lastIndex);
            return /^\s*:/.test(rest) ? 'property' : 'string';
          }
          if (/^[{}[\],:]$/.test(token)) return 'punctuation';
          if (/^-?\d/.test(token)) return 'number';
          return 'keyword';
        }
      };
    } else if (['markup', 'html', 'htm', 'xml', 'svg', 'vue', 'svelte', 'astro'].includes(lower)) {
      const regex = /<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<!DOCTYPE[^>]*>|<\/?[A-Za-z][\w:-]*|[A-Za-z_:][\w:.-]*(?=\s*=)|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\/?>/g;
      spec = {
        regex,
        classify: match => {
          const token = match[0];
          if (token.startsWith('<!--') || token.startsWith('<![') || token.startsWith('<!DOCTYPE')) return 'comment';
          if (token.startsWith('</') || token.startsWith('<')) return 'tag';
          if (token.startsWith('"') || token.startsWith("'")) return 'string';
          if (token === '/>' || token === '>') return 'punctuation';
          return 'attr';
        }
      };
    } else if (['css', 'scss', 'sass', 'less'].includes(lower)) {
      const regex = /\/\*[\s\S]*?\*\/|\/\/[^\n]*|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|#[0-9a-fA-F]{3,8}\b|@[A-Za-z-]+|--?[A-Za-z][\w-]*|[A-Za-z-]+(?=\s*:)|\b\d+(?:\.\d+)?(?:px|em|rem|%|vh|vw|s|ms|deg)?\b|[{}();:,]/g;
      spec = {
        regex,
        classify: match => {
          const token = match[0];
          if (token.startsWith('/*') || token.startsWith('//')) return 'comment';
          if (token.startsWith('"') || token.startsWith("'")) return 'string';
          if (token.startsWith('@')) return 'keyword';
          if (token.startsWith('#')) return 'number';
          if (/^-?\d/.test(token)) return 'number';
          if (/^[{}();:,]$/.test(token)) return 'punctuation';
          return 'property';
        }
      };
    } else {
      const hashComments = ['python', 'py', 'bash', 'sh', 'yaml', 'yml', 'toml', 'ini', 'ruby', 'rb', 'perl', 'pl', 'r', 'powershell', 'dockerfile', 'makefile', 'cmake', 'elixir', 'graphql', 'gql'].includes(lower);
      const slashComments = ['javascript', 'js', 'typescript', 'ts', 'java', 'c', 'cpp', 'csharp', 'cs', 'go', 'rust', 'rs', 'swift', 'kotlin', 'kt', 'dart', 'scala', 'php', 'proto'].includes(lower);
      const dashComments = lower === 'sql' || lower === 'lua';
      const blockComments = slashComments || lower === 'sql' || lower === 'proto';
      const dataKeys = ['yaml', 'yml', 'toml', 'ini', 'dockerfile', 'makefile'].includes(lower);
      const backtick = ['javascript', 'js', 'typescript', 'ts', 'go'].includes(lower);
      const parts = [];
      const kinds = [];
      const add = (kind, pattern) => {
        parts.push('(' + pattern + ')');
        kinds.push(kind);
      };
      if (dataKeys) add('property', '[A-Za-z_][\\w.-]*(?=\\s*[:=])');
      if (hashComments) add('comment', '#[^\\n]*');
      if (slashComments) add('comment', '//[^\\n]*');
      if (dashComments) add('comment', '--[^\\n]*');
      if (lower === 'ini') add('comment', ';[^\\n]*');
      if (blockComments) add('comment', '/\\*[\\s\\S]*?\\*/');
      const strings = [];
      if (lower === 'python') strings.push('"""[\\s\\S]*?"""', "'''[\\s\\S]*?'''");
      strings.push('"(?:\\\\.|[^"\\\\\\n])*"');
      strings.push(lower === 'rust' ? "'(?:\\\\.|[^'\\\\\\n])'" : "'(?:\\\\.|[^'\\\\\\n])*'");
      if (backtick) strings.push('`(?:\\\\.|[^`\\\\])*`');
      add('string', strings.join('|'));
      add('number', '\\b(?:0[xX][0-9a-fA-F_]+|0[bB][01_]+|\\d[\\d_]*(?:\\.\\d+)?(?:[eE][+-]?\\d+)?)\\b');
      add('keyword', codeKeywordPattern);
      add('type', '\\b[A-Z][A-Za-z0-9_]*\\b');
      add('function', '\\b[A-Za-z_$][\\w$]*(?=\\s*\\()');
      const regex = new RegExp(parts.join('|'), 'g');
      spec = {
        regex,
        classify: match => {
          for (let index = 0; index < kinds.length; index++) {
            if (match[index + 1] !== undefined) return kinds[index];
          }
          return null;
        }
      };
    }
    codeRegexCache.set(language, spec);
    return spec;
  };

  const highlightCodeSource = (source, language) => {
    const fragment = document.createDocumentFragment();
    const spec = codeLanguageSpec(language || 'text');
    const regex = spec.regex;
    regex.lastIndex = 0;
    let position = 0;
    let match;
    while ((match = regex.exec(source))) {
      if (match.index > position) fragment.append(document.createTextNode(source.slice(position, match.index)));
      const kind = spec.classify(match);
      if (kind) {
        const span = document.createElement('span');
        span.className = 'tok-' + kind;
        span.textContent = match[0];
        fragment.append(span);
      } else {
        fragment.append(document.createTextNode(match[0]));
      }
      position = regex.lastIndex;
      if (!match[0].length) regex.lastIndex++;
    }
    if (position < source.length) fragment.append(document.createTextNode(source.slice(position)));
    return fragment;
  };

  const setupCodeView = () => {
    document.querySelectorAll('code[data-code-view]').forEach(code => {
      if (code.dataset.highlighted === 'true') return;
      code.dataset.highlighted = 'true';
      const source = code.textContent || '';
      if (source.length > 1024 * 1024) return;
      try {
        const fragment = highlightCodeSource(source, code.dataset.language || 'text');
        code.replaceChildren(fragment);
      } catch (_) {
        code.textContent = source;
      }
    });
  };

  /* Modifier tracking ------------------------------------------------------ */

  const heldModifiers = { ctrl: false, alt: false, shift: false, meta: false };
  const modifierNames = ['ctrl', 'alt', 'shift', 'meta'];
  const modifierKeyName = event => {
    const key = event.key || '';
    const code = event.code || '';
    if (key === 'Control' || /^Control(Left|Right)?$/.test(code)) return 'ctrl';
    if (key === 'Alt' || /^Alt(Left|Right)?$/.test(code)) return 'alt';
    if (key === 'Shift' || /^Shift(Left|Right)?$/.test(code)) return 'shift';
    if (key === 'Meta' || key === 'OS' || /^(Meta|OS)(Left|Right)?$/.test(code)) return 'meta';
    return null;
  };
  const modifierFlag = (event, name) => {
    if (event[name + 'Key'] === true) return true;
    try {
      if (typeof event.getModifierState === 'function') {
        const label = name === 'ctrl' ? 'Control' : name === 'alt' ? 'Alt' : name === 'shift' ? 'Shift' : 'Meta';
        if (event.getModifierState(label)) return true;
      }
    } catch (_) { /* getModifierState unavailable */ }
    return false;
  };
  const activeModifiers = event => {
    const state = {};
    for (const name of modifierNames) {
      state[name] = !!(modifierFlag(event, name) || heldModifiers[name]);
    }
    return state;
  };
  const clearHeldModifiers = () => {
    for (const name of modifierNames) heldModifiers[name] = false;
  };
  window.addEventListener('keydown', event => {
    const name = modifierKeyName(event);
    if (name) {
      heldModifiers[name] = true;
      return;
    }
    for (const modifier of modifierNames) {
      if (modifierFlag(event, modifier)) heldModifiers[modifier] = true;
    }
  }, true);
  window.addEventListener('keyup', event => {
    const name = modifierKeyName(event);
    if (name) heldModifiers[name] = false;
  }, true);
  window.addEventListener('blur', clearHeldModifiers);
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') clearHeldModifiers();
  });

  /* Keyboard shortcut editor ----------------------------------------------- */

  const shortcutsElements = {
    dialog: document.getElementById('shortcuts-dialog'),
    list: document.getElementById('shortcuts-list'),
    error: document.getElementById('shortcuts-error'),
    save: document.getElementById('shortcuts-save'),
    cancel: document.getElementById('shortcuts-cancel'),
    close: document.getElementById('shortcuts-close')
  };
  let pendingShortcuts = {};
  let recordingShortcutId = null;
  let shortcutsSaving = false;
  let shortcutsPreviousFocus = null;
  let shortcutDuplicateMessage = '';

  const showShortcutsError = message => {
    if (!shortcutsElements.error) return;
    if (!message) {
      shortcutsElements.error.hidden = true;
      shortcutsElements.error.textContent = '';
      return;
    }
    shortcutsElements.error.textContent = message;
    shortcutsElements.error.hidden = false;
  };
  const commandTitleById = id => {
    const command = commands.find(candidate => candidate.id === id);
    return command ? command.title : id;
  };
  const updateShortcutInput = input => {
    const id = input.dataset.commandId;
    const raw = pendingShortcuts[id] || '';
    input.value = formatShortcut(raw);
    input.title = raw || 'Not set';
    input.classList.remove('is-recording');
  };
  const stopShortcutRecording = input => {
    if (recordingShortcutId === input.dataset.commandId) recordingShortcutId = null;
    input.classList.remove('is-recording');
    updateShortcutInput(input);
    refreshShortcutValidation();
  };
  const beginShortcutRecording = input => {
    if (shortcutsSaving) return;
    recordingShortcutId = input.dataset.commandId;
    input.classList.add('is-recording');
    input.value = 'Press keys…';
    input.placeholder = 'Press keys…';
    showShortcutsError('');
  };
  const canonicalModifier = part => {
    const name = String(part || '').trim().toLowerCase();
    if (name === 'ctrl' || name === 'control') return 'Ctrl';
    if (name === 'alt' || name === 'option') return 'Alt';
    if (name === 'shift') return 'Shift';
    if (name === 'meta' || name === 'cmd' || name === 'command' || name === 'super') return 'Meta';
    return null;
  };
  const canonicalKey = raw => {
    const value = String(raw || '').trim();
    if (!value || /[\s\u0000-\u001f\u007f]/.test(value)) return null;
    if ([...value].length === 1) {
      return /^[a-z]$/.test(value) ? value.toUpperCase() : value;
    }
    const named = {
      space: 'Space', enter: 'Enter', escape: 'Escape', esc: 'Escape', tab: 'Tab',
      backspace: 'Backspace', delete: 'Delete', insert: 'Insert', home: 'Home', end: 'End',
      pageup: 'PageUp', pagedown: 'PageDown', arrowleft: 'ArrowLeft', arrowright: 'ArrowRight',
      arrowup: 'ArrowUp', arrowdown: 'ArrowDown'
    };
    const lower = value.toLowerCase();
    if (named[lower]) return named[lower];
    const functionKey = /^f([1-9]|1[0-9]|2[0-4])$/.exec(lower);
    return functionKey ? 'F' + functionKey[1] : null;
  };
  const functionKeyPattern = /^F([1-9]|1[0-9]|2[0-4])$/;
  const canonicalShortcut = raw => {
    const value = String(raw || '').trim();
    if (!value || ['off', 'none', 'disabled'].includes(value.toLowerCase())) return '';
    const parts = value.split('+').map(part => part.trim());
    if (parts.length === 1) {
      const key = canonicalKey(parts[0]);
      return key && functionKeyPattern.test(key) ? key : null;
    }
    if (parts.length < 2) return null;
    const key = canonicalKey(parts[parts.length - 1]);
    if (!key) return null;
    const modifiers = new Set();
    for (const part of parts.slice(0, -1)) {
      const modifier = canonicalModifier(part);
      if (!modifier || modifiers.has(modifier)) return null;
      modifiers.add(modifier);
    }
    if (!modifiers.size) return null;
    const ordered = ['Ctrl', 'Alt', 'Shift', 'Meta'].filter(name => modifiers.has(name));
    return ordered.join('+') + '+' + key;
  };
  const duplicateShortcutIds = () => {
    const groups = new Map();
    for (const [id, raw] of Object.entries(pendingShortcuts)) {
      if (!raw) continue;
      const canonical = canonicalShortcut(raw);
      if (!canonical) continue;
      if (!groups.has(canonical)) groups.set(canonical, []);
      groups.get(canonical).push(id);
    }
    const duplicates = new Set();
    for (const ids of groups.values()) {
      if (ids.length > 1) ids.forEach(id => duplicates.add(id));
    }
    return duplicates;
  };
  const refreshShortcutValidation = () => {
    const duplicates = duplicateShortcutIds();
    if (shortcutsElements.list) {
      shortcutsElements.list.querySelectorAll('.shortcut-row').forEach(row => {
        const input = row.querySelector('.shortcut-input');
        if (!input) return;
        const duplicate = duplicates.has(input.dataset.commandId);
        row.classList.toggle('duplicate', duplicate);
        input.classList.toggle('duplicate', duplicate);
        if (duplicate) {
          row.setAttribute('aria-invalid', 'true');
          input.setAttribute('aria-invalid', 'true');
        } else {
          row.removeAttribute('aria-invalid');
          input.removeAttribute('aria-invalid');
        }
      });
    }
    if (duplicates.size) {
      const message = 'Duplicate shortcuts: ' + [...duplicates].map(commandTitleById).join(', ') +
        '. Clear or change one of each duplicate pair.';
      shortcutDuplicateMessage = message;
      showShortcutsError(message);
      if (shortcutsElements.save) shortcutsElements.save.disabled = true;
    } else {
      if (shortcutDuplicateMessage) {
        shortcutDuplicateMessage = '';
        showShortcutsError('');
      }
      if (shortcutsElements.save && !shortcutsSaving) shortcutsElements.save.disabled = false;
    }
    return duplicates;
  };
  const handleShortcutKey = (event, input) => {
    const id = input.dataset.commandId;
    if (recordingShortcutId !== id) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.repeat || event.isComposing) return;
    if (event.key === 'Escape') {
      input.blur();
      return;
    }
    if (event.key === 'Backspace' || event.key === 'Delete') {
      pendingShortcuts[id] = '';
      input.blur();
      return;
    }
    if (modifierKeyName(event) || ['Control', 'Alt', 'Shift', 'Meta', 'OS'].includes(event.key)) return;
    const active = activeModifiers(event);
    const modifiers = [];
    if (active.ctrl) modifiers.push('Ctrl');
    if (active.alt) modifiers.push('Alt');
    if (active.shift) modifiers.push('Shift');
    if (active.meta) modifiers.push('Meta');
    const key = logicalKeyFromEvent(event, active);
    if (!key) {
      showShortcutsError('That key cannot be used in a shortcut.');
      return;
    }
    if (!modifiers.length && !functionKeyPattern.test(key)) {
      showShortcutsError('Shortcuts need a modifier (Ctrl, Alt, Shift, or Meta) or a function key (F1–F24).');
      return;
    }
    if (key === '+') {
      showShortcutsError('The + key cannot be used in a shortcut because it separates modifiers.');
      return;
    }
    const candidate = modifiers.length ? modifiers.join('+') + '+' + key : key;
    pendingShortcuts[id] = candidate;
    updateShortcutInput(input);
    refreshShortcutValidation();
    input.blur();
  };
  const closeShortcutsDialog = () => {
    recordingShortcutId = null;
    if (shortcutsElements.dialog) shortcutsElements.dialog.hidden = true;
    body.classList.remove('shortcuts-open');
    shortcutDuplicateMessage = '';
    showShortcutsError('');
    if (shortcutsPreviousFocus && shortcutsPreviousFocus.isConnected) {
      shortcutsPreviousFocus.focus();
    }
    shortcutsPreviousFocus = null;
  };
  const openShortcutsDialog = () => {
    if (!shortcutsElements.dialog) return;
    if (palette.isOpen()) palette.close();
    if (archiveElements.dialog && !archiveElements.dialog.hidden) closeArchiveDialog();
    shortcutsPreviousFocus = document.activeElement;
    pendingShortcuts = {};
    commands.forEach(command => {
      pendingShortcuts[command.id] = BINDINGS[command.id] || '';
    });
    shortcutsElements.list.replaceChildren();
    commands.forEach(command => {
      const row = document.createElement('div');
      row.className = 'shortcut-row';
      const info = document.createElement('div');
      info.className = 'shortcut-info';
      const title = document.createElement('b');
      title.textContent = command.title;
      const idLabel = document.createElement('small');
      idLabel.textContent = command.id;
      info.append(title, idLabel);
      const input = document.createElement('input');
      input.type = 'text';
      input.readOnly = true;
      input.className = 'shortcut-input';
      input.dataset.commandId = command.id;
      input.placeholder = 'Not set';
      input.setAttribute('aria-label', 'Shortcut for ' + command.title);
      updateShortcutInput(input);
      input.addEventListener('focus', () => beginShortcutRecording(input));
      input.addEventListener('click', () => {
        if (recordingShortcutId !== command.id) beginShortcutRecording(input);
      });
      input.addEventListener('blur', () => stopShortcutRecording(input));
      input.addEventListener('keydown', event => handleShortcutKey(event, input));
      const clear = document.createElement('button');
      clear.type = 'button';
      clear.className = 'note-editor-button shortcut-clear';
      clear.textContent = 'Clear';
      clear.setAttribute('aria-label', 'Clear shortcut for ' + command.title);
      clear.addEventListener('click', () => {
        pendingShortcuts[command.id] = '';
        shortcutDuplicateMessage = '';
        showShortcutsError('');
        updateShortcutInput(input);
        refreshShortcutValidation();
      });
      row.append(info, input, clear);
      shortcutsElements.list.append(row);
    });
    shortcutsElements.dialog.hidden = false;
    body.classList.add('shortcuts-open');
    shortcutDuplicateMessage = '';
    showShortcutsError('');
    if (shortcutsElements.save) shortcutsElements.save.disabled = false;
    refreshShortcutValidation();
    if (shortcutsElements.close) shortcutsElements.close.focus();
  };
  const applyBindings = bindings => {
    if (!bindings || typeof bindings !== 'object') return;
    for (const id of Object.keys(BINDINGS)) delete BINDINGS[id];
    Object.assign(BINDINGS, bindings);
    commands.forEach(command => {
      command.binding = BINDINGS[command.id] || '';
      command.parsed = parseBinding(command.binding);
    });
    const shortcutFor = id => formatShortcut(BINDINGS[id] || '');
    document.querySelectorAll('[data-command="open-command-palette"]').forEach(button => {
      const shortcut = shortcutFor('open-command-palette');
      button.title = shortcut ? 'Open command palette (' + shortcut + ')' : 'Open command palette';
      button.setAttribute('aria-label', button.title);
    });
    document.querySelectorAll('[data-command="open-graph"]').forEach(button => {
      const shortcut = shortcutFor('open-graph');
      button.title = shortcut ? 'Open graph view (' + shortcut + ')' : 'Open graph view';
      button.setAttribute('aria-label', button.title);
    });
    if (searchHint) {
      const shortcut = shortcutFor('open-search');
      searchHint.textContent = shortcut;
      searchHint.hidden = !shortcut;
    }
    syncDownloadButton();
    const downloadButton = document.getElementById('download-current');
    if (downloadButton && !downloadButton.hidden) {
      const shortcut = shortcutFor('download-current');
      downloadButton.title = shortcut ? 'Download current note or file (' + shortcut + ')' : 'Download current note or file';
      downloadButton.setAttribute('aria-label', downloadButton.title);
    }
    syncEditModeButtons();
    syncLocalGraphButtons();
    if (palette.isOpen()) renderPalette(paletteInput.value);
  };
  const saveShortcuts = async () => {
    if (shortcutsSaving) return;
    if (duplicateShortcutIds().size) {
      refreshShortcutValidation();
      return;
    }
    shortcutsSaving = true;
    shortcutsElements.save.disabled = true;
    shortcutsElements.cancel.disabled = true;
    showShortcutsError('');
    const bindings = { ...BINDINGS };
    commands.forEach(command => { bindings[command.id] = pendingShortcuts[command.id] || ''; });
    try {
      const response = await apiPost('/api/commands', { bindings });
      let data = {};
      try { data = await response.json(); } catch (_) { /* error text */ }
      if (!response.ok) throw new Error(data.error || 'Unable to save shortcuts.');
      applyBindings(data.bindings || bindings);
      closeShortcutsDialog();
      showToast('Keyboard shortcuts saved.');
    } catch (error) {
      showShortcutsError(error.message || 'Unable to save shortcuts.');
    } finally {
      shortcutsSaving = false;
      if (shortcutsElements.cancel) shortcutsElements.cancel.disabled = false;
      if (shortcutsElements.save) {
        shortcutsElements.save.disabled = duplicateShortcutIds().size > 0;
      }
    }
  };
  if (settingsShortcuts) settingsShortcuts.addEventListener('click', () => openShortcutsDialog());
  if (shortcutsElements.dialog) {
    shortcutsElements.dialog.addEventListener('mousedown', event => {
      if (event.target === shortcutsElements.dialog) closeShortcutsDialog();
    });
    shortcutsElements.cancel.addEventListener('click', closeShortcutsDialog);
    shortcutsElements.close.addEventListener('click', closeShortcutsDialog);
    shortcutsElements.save.addEventListener('click', saveShortcuts);
  }

  /* Network QR code ------------------------------------------------------- */

  const qrDialog = document.getElementById('qr-dialog');
  const qrTitle = document.getElementById('qr-title');
  const qrImage = document.getElementById('qr-image');
  const qrUrl = document.getElementById('qr-url');
  const qrHint = document.getElementById('qr-hint');
  const qrClose = document.getElementById('qr-close');
  let qrPreviousFocus = null;
  const closeQrDialog = () => {
    if (!qrDialog || qrDialog.hidden) return;
    qrDialog.hidden = true;
    body.classList.remove('qr-open');
    if (qrTitle) qrTitle.textContent = 'LAN QR code';
    if (qrPreviousFocus && qrPreviousFocus.isConnected) qrPreviousFocus.focus();
    qrPreviousFocus = null;
  };
  const openQrDialog = ({ title, imageSrc, url, hint }) => {
    if (!qrDialog || !qrImage) return;
    if (qrDialog.hidden) qrPreviousFocus = document.activeElement;
    if (qrTitle) qrTitle.textContent = title;
    qrImage.setAttribute('src', imageSrc);
    if (qrUrl) qrUrl.textContent = url;
    if (qrHint) qrHint.textContent = hint;
    qrDialog.hidden = false;
    body.classList.add('qr-open');
    if (qrClose) qrClose.focus();
  };
  const readNetworkInfo = async () => {
    const response = await fetch('/network-info', { cache: 'no-store' });
    if (!response.ok) throw new Error('Unable to load network information');
    return response.json();
  };
  const showQrDialog = async () => {
    if (!qrDialog || !qrImage) return;
    try {
      const info = await readNetworkInfo();
      if (!info.lanUrl) {
        showToast('LAN access is not enabled.', true);
        return;
      }
      openQrDialog({
        title: 'LAN QR code',
        imageSrc: '/qr.svg?t=' + Date.now(),
        url: String(info.lanUrl),
        hint: 'Scan this code with another device on the same LAN to open VaultLite.'
      });
    } catch (error) {
      showToast(error.message || 'Unable to show QR code.', true);
    }
  };
  const showDownloadQr = async encodedPath => {
    const encoded = typeof encodedPath === 'string' && encodedPath ? encodedPath : currentFilePath();
    if (!encoded) {
      showToast('Open a note or file before showing its download QR code.', true);
      return false;
    }
    try {
      const info = await readNetworkInfo();
      if (!info.lanUrl) {
        showToast('LAN access is not enabled.', true);
        return false;
      }
      const lanUrl = String(info.lanUrl);
      openQrDialog({
        title: 'Download QR code',
        imageSrc: '/qr.svg?download=' + encoded + '&t=' + Date.now(),
        url: lanUrl.replace(/\/$/, '') + '/download/' + encoded,
        hint: 'Scan this code on a device connected to the same LAN to download this file.'
      });
      return true;
    } catch (error) {
      showToast(error.message || 'Unable to show QR code.', true);
      return false;
    }
  };
  if (qrClose) qrClose.addEventListener('click', closeQrDialog);
  if (qrDialog) {
    qrDialog.addEventListener('mousedown', event => {
      if (event.target === qrDialog) closeQrDialog();
    });
  }
  document.addEventListener('click', event => {
    const copyButton = event.target.closest && event.target.closest('[data-copy-download-link]');
    if (copyButton) {
      event.preventDefault();
      const encoded = copyButton.dataset.copyDownloadLink || '';
      if (!encoded) {
        showToast('No file is available to copy.', true);
        return;
      }
      copyText(location.origin + '/download/' + encoded)
        .then(() => showToast('Download link copied.'))
        .catch(() => showToast('Could not copy download link.', true));
      return;
    }
    const qrButton = event.target.closest && event.target.closest('[data-download-qr]');
    if (qrButton) {
      event.preventDefault();
      showDownloadQr(qrButton.dataset.downloadQr || '');
    }
  });

  /* Print options ---------------------------------------------------------- */

  const printElements = {
    dialog: document.getElementById('print-dialog'),
    cancel: document.getElementById('print-cancel'),
    start: document.getElementById('print-start')
  };
  let printPreviousFocus = null;
  let printAfterHandler = null;
  const printModes = () => Array.from(document.querySelectorAll('input[name="print-mode"]'));
  const printModeValue = () => {
    const checked = printModes().find(input => input.checked);
    return checked && checked.value === 'theme' ? 'theme' : 'classic';
  };
  const clearPrintMode = () => {
    body.classList.remove('print-mode-classic', 'print-mode-theme');
    if (printAfterHandler) {
      window.removeEventListener('afterprint', printAfterHandler);
      printAfterHandler = null;
    }
  };
  const hidePrintDialog = () => {
    if (!printElements.dialog || printElements.dialog.hidden) return;
    printElements.dialog.hidden = true;
    body.classList.remove('print-open');
    if (printPreviousFocus && printPreviousFocus.isConnected) printPreviousFocus.focus();
    printPreviousFocus = null;
  };
  const closePrintDialog = () => {
    hidePrintDialog();
    clearPrintMode();
  };
  const openPrintDialog = () => {
    if (!printElements.dialog) return;
    if (palette.isOpen()) palette.close();
    clearPrintMode();
    printModes().forEach(input => { input.checked = input.value === 'classic'; });
    printPreviousFocus = document.activeElement;
    printElements.dialog.hidden = false;
    body.classList.add('print-open');
    const classic = printModes().find(input => input.value === 'classic') || printElements.start;
    if (classic) classic.focus();
  };
  const startPrint = () => {
    const mode = printModeValue();
    clearPrintMode();
    body.classList.add(mode === 'theme' ? 'print-mode-theme' : 'print-mode-classic');
    hidePrintDialog();
    printAfterHandler = () => {
      clearPrintMode();
    };
    window.addEventListener('afterprint', printAfterHandler, { once: true });
    window.print();
  };
  if (printElements.cancel) printElements.cancel.addEventListener('click', closePrintDialog);
  if (printElements.start) printElements.start.addEventListener('click', startPrint);
  if (printElements.dialog) {
    printElements.dialog.addEventListener('mousedown', event => {
      if (event.target === printElements.dialog) closePrintDialog();
    });
  }

  /* File management with safety rails -------------------------------------- */

  const currentRelativePath = () => {
    const encoded = currentFilePath();
    return encoded ? decodeFragment(encoded) : null;
  };
  const currentRoutePrefix = () => {
    const match = location.pathname.match(/^\/(note|image|base|canvas|file)\//);
    return match ? '/' + match[1] + '/' : '/note/';
  };
  const refreshAfterFileOperation = async () => {
    await refreshTree();
    await loadTags();
    await syncRevisionFromServer();
  };
  const navigateAfterMutation = async (oldPath, newPath, deleted) => {
    const previous = currentRelativePath();
    await refreshAfterFileOperation();
    if (!previous) return;
    const affected = previous === oldPath || previous.startsWith(oldPath + '/');
    if (!affected) return;
    if (deleted || !newPath) {
      location.assign('/');
      return;
    }
    const updated = previous === oldPath ? newPath : newPath + previous.slice(oldPath.length);
    await navigateNote(currentRoutePrefix() + serverUrlPath(updated), true);
  };
  const requireWritable = () => {
    if (readOnly) {
      showToast('Vault is open in read-only mode.', true);
      return false;
    }
    return true;
  };
  const createNoteCommand = async () => {
    if (!requireWritable()) return;
    const current = currentRelativePath();
    const defaultFolder = current && current.includes('/') ? current.slice(0, current.lastIndexOf('/')) : '';
    const folder = window.prompt('Folder for the new note (leave empty for vault root)', defaultFolder);
    if (folder === null) return;
    const name = window.prompt('New note name (Markdown extension is added automatically)', 'Untitled');
    if (name === null || !name.trim()) return;
    try {
      const data = await apiJson('/api/files/create', { kind: 'note', folder: folder.trim(), name });
      await refreshAfterFileOperation();
      await navigateNote('/note/' + serverUrlPath(data.path), true);
      showToast('Note created.');
    } catch (error) {
      showToast(error.message, true);
    }
  };
  const createFolderCommand = async () => {
    if (!requireWritable()) return;
    const current = currentRelativePath();
    const defaultFolder = current && current.includes('/') ? current.slice(0, current.lastIndexOf('/')) : '';
    const folder = window.prompt('Parent folder (leave empty for vault root)', defaultFolder);
    if (folder === null) return;
    const name = window.prompt('New folder name', 'New folder');
    if (name === null || !name.trim()) return;
    try {
      await apiJson('/api/files/create', { kind: 'folder', folder: folder.trim(), name });
      await refreshAfterFileOperation();
      showToast('Folder created.');
    } catch (error) {
      showToast(error.message, true);
    }
  };
  const renameEntry = async (path, suggestedName) => {
    if (!requireWritable()) return;
    const name = window.prompt('New name', suggestedName || path.split('/').pop() || '');
    if (name === null || !name.trim()) return;
    try {
      const data = await apiJson('/api/files/rename', { path, name });
      await navigateAfterMutation(path, data.path, false);
      showToast('Renamed.');
    } catch (error) {
      showToast(error.message, true);
    }
  };
  const moveEntry = async path => {
    if (!requireWritable()) return;
    const parent = path.includes('/') ? path.slice(0, path.lastIndexOf('/')) : '';
    const folder = window.prompt('Destination folder (leave empty for vault root)', parent);
    if (folder === null) return;
    try {
      const data = await apiJson('/api/files/move', { path, folder: folder.trim() });
      await navigateAfterMutation(path, data.path, false);
      showToast('Moved.');
    } catch (error) {
      showToast(error.message, true);
    }
  };
  const deleteEntry = async path => {
    if (!requireWritable()) return;
    if (!window.confirm('Move "' + path + '" to the VaultLite trash? You can recover it from the trash folder.')) return;
    try {
      await apiJson('/api/files/delete', { path });
      await navigateAfterMutation(path, null, true);
      showToast('Moved to trash.');
    } catch (error) {
      showToast(error.message, true);
    }
  };
  const renameCurrentCommand = async () => {
    const path = currentRelativePath();
    if (!path) { showToast('Open a note or file before renaming it.', true); return; }
    await renameEntry(path, path.split('/').pop());
  };
  const moveCurrentCommand = async () => {
    const path = currentRelativePath();
    if (!path) { showToast('Open a note or file before moving it.', true); return; }
    await moveEntry(path);
  };
  const deleteCurrentCommand = async () => {
    const path = currentRelativePath();
    if (!path) { showToast('Open a note or file before deleting it.', true); return; }
    await deleteEntry(path);
  };

  let treeMenu = document.getElementById('tree-menu');
  if (!treeMenu) {
    treeMenu = document.createElement('div');
    treeMenu.id = 'tree-menu';
    treeMenu.className = 'tree-menu';
    treeMenu.setAttribute('role', 'menu');
    treeMenu.hidden = true;
    document.body.append(treeMenu);
  }
  const hideTreeMenu = () => { treeMenu.hidden = true; };
  const downloadPath = path => {
    if (!path) return;
    const link = document.createElement('a');
    link.href = '/download/' + serverUrlPath(path);
    link.download = '';
    link.style.display = 'none';
    document.body.append(link);
    link.click();
    link.remove();
    showToast('Download started.');
  };
  const archiveTreePath = path => {
    openArchiveDialog({ target: path, mode: 'whole', autoStart: true });
  };
  const printNote = () => {
    if (!currentNotePath()) {
      showToast('Open a Markdown note before printing.', true);
      return;
    }
    if (editModeActive) {
      showToast('Stop editing before printing the rendered note.', true);
      return;
    }
    openPrintDialog();
  };
  const showTreeMenu = (x, y, path, kind) => {
    treeMenu.replaceChildren();
    const addItem = (label, action, danger = false) => {
      const button = document.createElement('button');
      button.type = 'button';
      button.setAttribute('role', 'menuitem');
      if (danger) button.className = 'danger';
      button.textContent = label;
      button.addEventListener('click', event => {
        event.stopPropagation();
        hideTreeMenu();
        action();
      });
      treeMenu.append(button);
    };
    if (kind === 'file') addItem('Download', () => downloadPath(path));
    addItem('Archive and download', () => archiveTreePath(path));
    if (!readOnly && kind === 'file') {
      addItem('Rename…', () => renameEntry(path, path.split('/').pop()));
      addItem('Move…', () => moveEntry(path));
      addItem('Delete to trash…', () => deleteEntry(path), true);
    } else if (!readOnly && kind === 'folder') {
      addItem('Rename…', () => renameEntry(path, path.split('/').pop()));
      addItem('Move…', () => moveEntry(path));
      addItem('Delete to trash…', () => deleteEntry(path), true);
    }
    treeMenu.hidden = false;
    const width = Math.max(190, treeMenu.offsetWidth || 190);
    const height = Math.max(40, treeMenu.offsetHeight || 150);
    treeMenu.style.left = Math.min(x, Math.max(4, window.innerWidth - width - 4)) + 'px';
    treeMenu.style.top = Math.min(y, Math.max(4, window.innerHeight - height - 4)) + 'px';
    treeMenu.dataset.kind = kind;
  };
  tree.addEventListener('contextmenu', event => {
    const file = event.target.closest && event.target.closest('a.file');
    const folder = event.target.closest && event.target.closest('details.folder > summary')?.parentElement;
    const entry = file || folder;
    if (!entry || !entry.dataset.relativePath) return;
    event.preventDefault();
    showTreeMenu(event.clientX, event.clientY, entry.dataset.relativePath, file ? 'file' : 'folder');
  });
  document.addEventListener('click', event => {
    if (!treeMenu.hidden && !treeMenu.contains(event.target)) hideTreeMenu();
  });
  window.addEventListener('resize', hideTreeMenu);
  tree.addEventListener('scroll', hideTreeMenu, true);

  document.addEventListener('click', event => {
    const tagButton = event.target.closest && event.target.closest('.tag-item, .tag-link');
    if (!tagButton) return;
    event.preventDefault();
    event.stopPropagation();
    const tag = tagButton.dataset.tag || '';
    if (!tag) return;
    hideTreeMenu();
    search.value = 'tag:#' + tag;
    search.dispatchEvent(new Event('input', { bubbles: true }));
    openSearch();
  });

  /* Quick switcher and text search popup ---------------------------------- */

  const quickSwitcherElement = document.getElementById('quick-switcher');
  const quickSwitcherInput = document.getElementById('quick-switcher-input');
  const quickSwitcherList = document.getElementById('quick-switcher-list');
  const quickSwitcherTabs = Array.from(document.querySelectorAll('.quick-switcher-tab'));
  const quickSwitcherDialog = quickSwitcherElement ? quickSwitcherElement.querySelector('.quick-switcher-dialog') : null;
  const quickSwitcher = {
    element: quickSwitcherElement,
    input: quickSwitcherInput,
    list: quickSwitcherList,
    mode: 'files',
    archivePicker: false,
    onSelect: null,
    previousFocus: null,
    items: [],
    index: 0,
    searchToken: 0,
    timer: 0,
    isOpen() { return !!this.element && !this.element.hidden; },
    open(options = {}) {
      if (!this.element) return;
      if (palette.isOpen()) palette.close();
      const settingsDialogElement = document.getElementById('settings-dialog');
      if (settingsDialogElement && !settingsDialogElement.hidden) closeSettings();
      const archiveDialogElement = document.getElementById('archive-dialog');
      if (archiveDialogElement && !archiveDialogElement.hidden) closeArchiveDialog();
      this.mode = options.mode === 'search' ? 'search' : 'files';
      this.archivePicker = !!options.archivePicker;
      this.onSelect = typeof options.onSelect === 'function' ? options.onSelect : null;
      this.previousFocus = document.activeElement;
      this.items = [];
      this.index = 0;
      this.input.value = '';
      if (quickSwitcherDialog) quickSwitcherDialog.classList.toggle('is-picker', this.archivePicker);
      if (this.archivePicker) {
        this.mode = 'files';
        this.input.placeholder = 'Choose a file or folder to archive…';
      } else if (this.mode === 'search') {
        this.input.placeholder = 'Search vault text (operators and /regex/ supported)…';
      } else {
        this.input.placeholder = 'Type a file name or path…';
      }
      this.syncTabs();
      this.element.hidden = false;
      body.classList.add('quick-switcher-open');
      this.update();
      window.requestAnimationFrame(() => {
        this.input.focus();
        this.input.select();
      });
    },
    close() {
      if (!this.element || this.element.hidden) return;
      window.clearTimeout(this.timer);
      this.timer = 0;
      this.searchToken++;
      this.element.hidden = true;
      body.classList.remove('quick-switcher-open');
      this.items = [];
      this.index = 0;
      if (this.list) this.list.replaceChildren();
      this.input.blur();
      const focusTarget = this.previousFocus;
      this.previousFocus = null;
      if (focusTarget && focusTarget.isConnected) focusTarget.focus();
    },
    syncTabs() {
      quickSwitcherTabs.forEach(tab => {
        const active = tab.dataset.switcherMode === this.mode;
        tab.setAttribute('aria-selected', String(active));
        tab.tabIndex = active ? 0 : -1;
      });
    },
    setMode(mode) {
      if (this.archivePicker || mode === this.mode) return;
      this.mode = mode === 'search' ? 'search' : 'files';
      this.input.value = '';
      this.input.placeholder = this.mode === 'search'
        ? 'Search vault text (operators and /regex/ supported)…'
        : 'Type a file name or path…';
      this.syncTabs();
      this.items = [];
      this.index = 0;
      this.update();
      this.input.focus();
    },
    entries() {
      const entries = [];
      tree.querySelectorAll('a.file').forEach(node => {
        const path = node.dataset.relativePath || '';
        if (!path) return;
        if (!showHidden && path.split('/').some(part => part.startsWith('.'))) return;
        const label = node.querySelector('.entry-label')?.textContent || path.split('/').pop() || path;
        entries.push({ kind: 'file', path, label, href: node.getAttribute('href') || '#' });
      });
      if (this.archivePicker) {
        tree.querySelectorAll('details.folder').forEach(folder => {
          const path = folder.dataset.relativePath || '';
          if (!path) return;
          if (!showHidden && path.split('/').some(part => part.startsWith('.'))) return;
          const label = folder.querySelector(':scope > summary .entry-label')?.textContent || path.split('/').pop() || path;
          entries.push({ kind: 'folder', path, label, href: null });
        });
      }
      return entries;
    },
    renderFiles(query) {
      const tokens = normalizeSearchTokens(query);
      const scored = [];
      for (const entry of this.entries()) {
        const label = normalizeSearchText(entry.label);
        const path = normalizeSearchText(entry.path);
        const score = tokens.length
          ? fuzzyScoreTokens(tokens, label, path, searchWords(label), searchWords(path))
          : 0;
        if (score === -Infinity) continue;
        scored.push({ ...entry, score });
      }
      scored.sort((left, right) => {
        if (tokens.length) {
          const difference = right.score - left.score;
          if (difference) return difference;
        }
        return left.path.localeCompare(right.path);
      });
      this.items = scored.slice(0, 200);
      this.index = 0;
      this.renderList();
    },
    renderSearchResults(query, data) {
      const results = Array.isArray(data.results) ? data.results : [];
      this.items = results.map(result => ({
        kind: 'search',
        title: String(result.title || result.path || ''),
        path: String(result.path || ''),
        route: typeof result.route === 'string' ? result.route : '/',
        snippet: String(result.snippet || ''),
      }));
      const terms = Array.isArray(data.terms)
        ? data.terms.map(String).filter(Boolean)
        : normalizeSearchTokens(query);
      this.index = 0;
      this.renderList(terms);
    },
    renderList(highlightTokens = []) {
      if (!this.list) return;
      this.list.replaceChildren();
      if (this.mode === 'search' && !this.input.value.trim()) {
        const empty = document.createElement('div');
        empty.className = 'command-empty';
        empty.textContent = 'Type to search note contents, e.g. line:(foo bar), tag:#project, or /regex/';
        this.list.append(empty);
        return;
      }
      if (!this.items.length) {
        const empty = document.createElement('div');
        empty.className = 'command-empty';
        empty.textContent = this.mode === 'search' ? 'No note content matches' : 'No matching files';
        this.list.append(empty);
        return;
      }
      this.items.forEach((item, index) => {
        const option = document.createElement('button');
        option.type = 'button';
        option.className = 'command-option quick-switcher-option';
        option.setAttribute('role', 'option');
        option.setAttribute('aria-selected', String(index === this.index));
        if (item.kind === 'search') {
          const info = document.createElement('span');
          info.className = 'quick-switcher-info';
          const title = document.createElement('span');
          title.className = 'search-result-title';
          appendHighlighted(title, item.title, highlightTokens);
          const path = document.createElement('span');
          path.className = 'search-result-path';
          path.textContent = item.path;
          const snippet = document.createElement('span');
          snippet.className = 'search-result-snippet';
          appendHighlighted(snippet, item.snippet, highlightTokens);
          info.append(title, path, snippet);
          option.append(info);
        } else {
          const icon = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
          icon.setAttribute('class', 'icon quick-switcher-icon');
          icon.setAttribute('aria-hidden', 'true');
          const use = document.createElementNS('http://www.w3.org/2000/svg', 'use');
          use.setAttribute('href', item.kind === 'folder' ? '#i-folder' : '#i-file-text');
          icon.append(use);
          const info = document.createElement('span');
          info.className = 'quick-switcher-info';
          const title = document.createElement('span');
          title.className = 'quick-switcher-title';
          title.textContent = item.label;
          const path = document.createElement('span');
          path.className = 'quick-switcher-path';
          path.textContent = item.path;
          info.append(title, path);
          option.append(icon, info);
        }
        option.addEventListener('click', () => this.choose(index));
        this.list.append(option);
      });
    },
    update() {
      window.clearTimeout(this.timer);
      this.timer = 0;
      if (this.mode === 'search') {
        const query = this.input.value.trim();
        this.searchToken++;
        if (!query) {
          this.items = [];
          this.index = 0;
          this.renderList();
          return;
        }
        const token = this.searchToken;
        this.items = [];
        this.index = 0;
        const loading = document.createElement('div');
        loading.className = 'command-empty';
        loading.textContent = 'Searching…';
        this.list.replaceChildren(loading);
        this.timer = window.setTimeout(() => this.runSearch(query, token), 100);
        return;
      }
      this.renderFiles(this.input.value.trim());
    },
    async runSearch(query, token, attempt = 0) {
      try {
        const response = await fetch('/search?q=' + encodeURIComponent(query), { cache: 'no-store' });
        if (token !== this.searchToken || !this.isOpen() || this.input.value.trim() !== query) return;
        if (response.status === 202) {
          if (attempt < 300) {
            this.timer = window.setTimeout(() => this.runSearch(query, token, attempt + 1), 200);
            return;
          }
          this.renderSearchResults(query, { results: [] });
          return;
        }
        if (!response.ok) {
          this.renderSearchResults(query, { results: [] });
          return;
        }
        const data = await response.json();
        if (token !== this.searchToken || !this.isOpen() || this.input.value.trim() !== query) return;
        this.renderSearchResults(query, data);
      } catch (_) {
        if (token === this.searchToken && this.isOpen()) this.renderSearchResults(query, { results: [] });
      }
    },
    move(delta) {
      if (!this.items.length) return;
      this.index = clamp(this.index + delta, 0, this.items.length - 1);
      this.list.querySelectorAll('.quick-switcher-option').forEach((option, optionIndex) => {
        option.setAttribute('aria-selected', String(optionIndex === this.index));
      });
      const selected = this.list.querySelector('.quick-switcher-option[aria-selected="true"]');
      if (selected) selected.scrollIntoView({ block: 'nearest' });
    },
    choose(index = this.index) {
      const item = this.items[index];
      if (!item) return;
      if (this.archivePicker) {
        const choose = this.onSelect;
        this.close();
        if (choose) choose(item);
        return;
      }
      this.close();
      if (item.kind === 'search') navigateNote(item.route, true);
      else if (item.kind === 'file' && item.href) navigateNote(item.href, true);
    },
  };
  const openQuickSwitcher = options => quickSwitcher.open(options || {});
  const openArchiveSelected = () => openQuickSwitcher({
    archivePicker: true,
    onSelect: entry => openArchiveDialog({ target: entry.path, mode: 'whole', autoStart: true }),
  });
  quickSwitcherTabs.forEach(tab => tab.addEventListener('click', () => quickSwitcher.setMode(tab.dataset.switcherMode)));
  if (quickSwitcherInput) {
    quickSwitcherInput.addEventListener('input', () => quickSwitcher.update());
    quickSwitcherInput.addEventListener('keydown', event => {
      if (event.isComposing) return;
      if (event.key === 'ArrowDown') {
        event.preventDefault();
        quickSwitcher.move(1);
      } else if (event.key === 'ArrowUp') {
        event.preventDefault();
        quickSwitcher.move(-1);
      } else if (event.key === 'Enter') {
        event.preventDefault();
        quickSwitcher.choose();
      } else if (event.key === 'Escape') {
        event.preventDefault();
        quickSwitcher.close();
      }
    });
  }
  if (quickSwitcherElement) {
    quickSwitcherElement.addEventListener('mousedown', event => {
      if (event.target === quickSwitcherElement) quickSwitcher.close();
    });
  }
  document.addEventListener('vaultlite-show-hidden', () => {
    if (quickSwitcher.isOpen() && quickSwitcher.mode === 'files') quickSwitcher.update();
  });

  /* Commands and keyboard shortcuts ---------------------------------------- */

  const commands = [
    { id: 'open-command-palette', title: 'Open command palette', keywords: 'commands shortcuts', run: () => palette.open() },
    { id: 'open-quick-switcher', title: 'Open quick switcher', keywords: 'files find jump go open quick', run: () => openQuickSwitcher() },
    { id: 'open-search', title: 'Search files and note text', keywords: 'find search vault content operators regex', run: openSearch },
    { id: 'open-text-search', title: 'Search vault text in quick-switcher view', keywords: 'find search content operators regex popup', run: () => openQuickSwitcher({ mode: 'search' }) },
    { id: 'show-tags', title: 'Show tags', keywords: 'tags hash labels sidebar filter', run: () => setTagsVisible(true) },
    { id: 'toggle-left-sidebar', title: 'Toggle left sidebar', keywords: 'navigator files tree', run: () => leftSidebar.toggle() },
    { id: 'toggle-right-sidebar', title: 'Toggle right sidebar', keywords: 'table of contents toc outline', run: () => rightSidebar.toggle() },
    { id: 'toggle-toc-level-one', title: 'Collapse all headings to level 1', keywords: 'table of contents toc outline collapse expand headings', run: () => setTocLevelOne(!tocLevelOne) },
    { id: 'toggle-theme', title: 'Toggle dark mode', keywords: 'theme light appearance', run: () => setTheme(root.dataset.theme === 'dark' ? 'light' : 'dark') },
    { id: 'collapse-folders', title: 'Collapse all folders', keywords: 'tree navigator', run: collapseFolders },
    { id: 'expand-folders', title: 'Expand all folders', keywords: 'tree navigator', run: expandFolders },
    { id: 'font-increase', title: 'Increase note text size', keywords: 'font zoom bigger', run: () => setNoteFontSize(noteFontSize + 1) },
    { id: 'font-decrease', title: 'Decrease note text size', keywords: 'font zoom smaller', run: () => setNoteFontSize(noteFontSize - 1) },
    { id: 'reset-font-size', title: 'Reset note text size', keywords: 'font zoom default', run: () => setNoteFontSize(16) },
    { id: 'toggle-left-wrap', title: 'Toggle file name wrapping', keywords: 'navigator tree', run: () => setWrap('left', !getWrap('left')) },
    { id: 'toggle-right-wrap', title: 'Toggle table of contents wrapping', keywords: 'toc outline', run: () => setWrap('right', !getWrap('right')) },
    { id: 'toggle-justify', title: 'Toggle justified text', keywords: 'justify alignment text layout paragraph', run: () => setJustify(!justifyText) },
    { id: 'open-settings', title: 'Open settings', keywords: 'settings preferences theme hidden shortcuts', run: () => openSettings() },
    { id: 'choose-palette', title: 'Choose color palette', keywords: 'theme colors appearance', run: () => openSettings(true) },
    { id: 'go-home', title: 'Go to vault home', keywords: 'start index home', run: () => { if (location.pathname !== '/') location.assign('/'); } },
    { id: 'open-graph', title: 'Open graph view', keywords: 'links connections network notes graph', run: openGraph },
    { id: 'toggle-local-graph', title: 'Toggle local graph', keywords: 'sidebar neighborhood connections links graph', run: toggleLocalGraph },
    { id: 'toggle-edit-mode', title: 'Toggle edit mode', keywords: 'edit write modify save markdown text note', run: toggleEditMode },
    { id: 'copy-note', title: 'Copy note', keywords: 'clipboard markdown source current', run: copyNote },
    { id: 'print-note', title: 'Print note', keywords: 'print paper pdf current note', run: printNote },
    { id: 'archive-vault', title: 'Archive/Compress', keywords: 'backup export zip compress download archive notes media vault', run: openArchiveDialog },
    { id: 'archive-selected', title: 'Archive/Compress selected file or folder…', keywords: 'backup export zip compress selected folder file picker', run: openArchiveSelected },
    { id: 'download-current', title: 'Download current note or file', keywords: 'save download export file note current', run: downloadCurrentFile },
    { id: 'edit-shortcuts', title: 'Edit keyboard shortcuts', keywords: 'shortcuts keybindings keys bindings commands edit settings', run: openShortcutsDialog },
    { id: 'open-in-obsidian', title: 'Open note in Obsidian', keywords: 'vault uri app external edit', run: openInObsidian },
    { id: 'open-config-folder', title: 'Open VaultLite config folder', keywords: 'settings commands launcher configuration', run: openConfigFolder },
    { id: 'show-qr', title: 'Show LAN QR code', keywords: 'qr code lan mobile scan share network', run: showQrDialog },
    { id: 'show-download-qr', title: 'Show QR code to download current note or file', keywords: 'qr download link share lan current file note', run: () => showDownloadQr() },
    { id: 'create-note', title: 'New note', keywords: 'create add markdown file', run: createNoteCommand },
    { id: 'create-folder', title: 'New folder', keywords: 'create add directory', run: createFolderCommand },
    { id: 'rename-current', title: 'Rename current file', keywords: 'rename move name file note', run: renameCurrentCommand },
    { id: 'move-current', title: 'Move current file', keywords: 'move relocate file note folder', run: moveCurrentCommand },
    { id: 'delete-current', title: 'Delete current file to trash', keywords: 'delete remove trash file note', run: deleteCurrentCommand },
    { id: 'exit-app', title: 'Exit VaultLite and stop server', keywords: 'quit close shutdown terminate', run: exitApp }
  ];
  if (androidBridge) {
    commands.push({
      id: 'toggle-android-launcher',
      title: 'Show or hide vault selector',
      keywords: 'android vault folder port settings launcher',
      run: () => {
        try { androidBridge.toggleLauncher(); } catch (_) { /* bridge unavailable */ }
      }
    });
  }
  commands.forEach(command => {
    command.binding = BINDINGS[command.id] || '';
    command.parsed = parseBinding(command.binding);
    command.allowInInput = true;
    command.searchText = normalizeSearchText(command.title + ' ' + (command.keywords || ''));
    command.searchWords = searchWords(command.searchText);
  });
  const runCommand = id => {
    const command = commands.find(candidate => candidate.id === id);
    if (command) command.run();
    return !!command;
  };
  document.addEventListener('click', event => {
    const target = event.target.closest && event.target.closest('[data-command]');
    if (!target) return;
    event.preventDefault();
    runCommand(target.dataset.command);
  });

  function parseBinding(binding) {
    if (!binding) return null;
    const parts = binding.split('+').map(part => part.trim()).filter(Boolean);
    if (!parts.length) return null;
    const rawKey = parts.pop();
    if (!rawKey) return null;
    const modifiers = { ctrl: false, alt: false, shift: false, meta: false };
    if (!parts.length) {
      const key = normalizeKey(rawKey);
      return functionKeyPattern.test(key) ? { key, modifiers } : null;
    }
    for (const part of parts) {
      const name = part.toLowerCase();
      if (name === 'ctrl' || name === 'control') modifiers.ctrl = true;
      else if (name === 'alt' || name === 'option') modifiers.alt = true;
      else if (name === 'shift') modifiers.shift = true;
      else if (name === 'meta' || name === 'cmd' || name === 'command' || name === 'super') modifiers.meta = true;
      else return null;
    }
    return { key: normalizeKey(rawKey), modifiers };
  }
  function normalizeKey(key) {
    if (key === ' ') return 'Space';
    if (key === 'Esc') return 'Escape';
    if (key.length === 1) return key.toUpperCase();
    return key;
  }
  function logicalKeyFromEvent(event, active) {
    const modifiers = active || activeModifiers(event);
    const code = event.code || '';
    const letter = /^Key([A-Z])$/.exec(code);
    if (letter && (isMac || modifiers.alt)) return letter[1];
    const digit = /^Digit(\d)$/.exec(code);
    if (digit && (isMac || modifiers.alt)) return digit[1];
    const named = {
      Space: 'Space', Enter: 'Enter', NumpadEnter: 'Enter', Escape: 'Escape', Tab: 'Tab',
      Backspace: 'Backspace', Delete: 'Delete', Insert: 'Insert', Home: 'Home', End: 'End',
      PageUp: 'PageUp', PageDown: 'PageDown', ArrowLeft: 'ArrowLeft', ArrowRight: 'ArrowRight',
      ArrowUp: 'ArrowUp', ArrowDown: 'ArrowDown'
    };
    if (named[code]) return named[code];
    return normalizeKey(event.key || '');
  }
  const bindingMatches = (binding, event) => {
    if (!binding) return false;
    const active = activeModifiers(event);
    const bindingKey = binding.key.toLocaleLowerCase();
    const eventKeys = new Set([
      normalizeKey(event.key || '').toLocaleLowerCase(),
      logicalKeyFromEvent(event, active).toLocaleLowerCase()
    ]);
    if (!eventKeys.has(bindingKey)) return false;
    const modifiers = binding.modifiers;
    if (modifiers.alt !== active.alt || modifiers.shift !== active.shift) return false;
    // Ctrl and Cmd are interchangeable for Ctrl-only bindings on macOS,
    // matching Obsidian's cross-platform behaviour.
    if (isMac && modifiers.ctrl && !modifiers.meta) {
      if (!(active.ctrl || active.meta)) return false;
    } else if (modifiers.ctrl !== active.ctrl || modifiers.meta !== active.meta) {
      return false;
    }
    return true;
  };
  const formatShortcut = binding => {
    if (!binding) return '';
    if (!isMac) return binding.replace(/\bMeta\b/gi, 'Win').replace(/\bCommand\b/gi, 'Win');
    return binding
      .replace(/\bCtrl\b/gi, '⌘')
      .replace(/\bMeta\b/gi, '⌘')
      .replace(/\bCommand\b/gi, '⌘')
      .replace(/\bAlt\b/gi, '⌥')
      .replace(/\bOption\b/gi, '⌥')
      .replace(/\bShift\b/gi, '⇧');
  };
  document.querySelectorAll('[data-command="open-command-palette"]').forEach(button => {
    const shortcut = formatShortcut(BINDINGS['open-command-palette'] || '');
    button.title = shortcut ? 'Open command palette (' + shortcut + ')' : 'Open command palette';
    button.setAttribute('aria-label', button.title);
  });
  document.querySelectorAll('[data-command="open-graph"]').forEach(button => {
    const shortcut = formatShortcut(BINDINGS['open-graph'] || '');
    button.title = shortcut ? 'Open graph view (' + shortcut + ')' : 'Open graph view';
    button.setAttribute('aria-label', button.title);
  });

  /* Command palette -------------------------------------------------------- */

  const paletteElement = document.getElementById('command-palette');
  const paletteInput = document.getElementById('command-input');
  const paletteList = document.getElementById('command-list');
  let paletteItems = [];
  let paletteIndex = 0;
  let palettePreviousFocus = null;

  const renderPalette = query => {
    const tokens = normalizeSearchTokens(query);
    paletteItems = commands
      .map(command => ({ command, score: fuzzyScoreTokens(tokens, command.searchText, '', command.searchWords, []) }))
      .filter(entry => entry.score !== -Infinity)
      .sort((a, b) => b.score - a.score)
      .map(entry => entry.command);
    paletteIndex = clamp(paletteIndex, 0, Math.max(0, paletteItems.length - 1));
    paletteList.replaceChildren();
    if (!paletteItems.length) {
      const empty = document.createElement('div');
      empty.className = 'command-empty';
      empty.textContent = 'No matching commands';
      paletteList.append(empty);
      return;
    }
    paletteItems.forEach((command, index) => {
      const option = document.createElement('button');
      option.type = 'button';
      option.className = 'command-option';
      option.dataset.commandId = command.id;
      option.setAttribute('role', 'option');
      option.setAttribute('aria-selected', String(index === paletteIndex));
      const label = document.createElement('span');
      label.className = 'command-label';
      label.textContent = command.title;
      option.append(label);
      const shortcut = formatShortcut(command.binding);
      if (shortcut) {
        const key = document.createElement('span');
        key.className = 'command-key';
        key.textContent = shortcut;
        option.append(key);
      }
      paletteList.append(option);
    });
  };
  const selectPaletteIndex = index => {
    paletteIndex = clamp(index, 0, Math.max(0, paletteItems.length - 1));
    paletteList.querySelectorAll('.command-option').forEach((option, optionIndex) => {
      option.setAttribute('aria-selected', String(optionIndex === paletteIndex));
    });
    const selected = paletteList.querySelector('.command-option[aria-selected="true"]');
    if (selected) selected.scrollIntoView({ block: 'nearest' });
  };
  const palette = {
    isOpen() { return !paletteElement.hidden; },
    open() {
      if (this.isOpen()) return;
      palettePreviousFocus = document.activeElement;
      paletteInput.value = '';
      paletteIndex = 0;
      renderPalette('');
      paletteElement.hidden = false;
      body.classList.add('command-open');
      paletteInput.focus();
    },
    close() {
      paletteElement.hidden = true;
      body.classList.remove('command-open');
      paletteInput.blur();
      if (palettePreviousFocus && palettePreviousFocus.isConnected) {
        palettePreviousFocus.focus();
      }
      palettePreviousFocus = null;
    },
    run(command) {
      this.close();
      command.run();
    }
  };
  paletteInput.addEventListener('input', () => {
    paletteIndex = 0;
    renderPalette(paletteInput.value);
  });
  paletteInput.addEventListener('keydown', event => {
    if (event.isComposing) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      palette.close();
    } else if (event.key === 'ArrowDown') {
      event.preventDefault();
      selectPaletteIndex(paletteIndex + 1);
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      selectPaletteIndex(paletteIndex - 1);
    } else if (event.key === 'Enter') {
      event.preventDefault();
      const command = paletteItems[paletteIndex];
      if (command) palette.run(command);
    }
  });
  paletteList.addEventListener('click', event => {
    const option = event.target.closest('.command-option');
    if (!option) return;
    const command = commands.find(candidate => candidate.id === option.dataset.commandId);
    if (command) palette.run(command);
  });
  paletteElement.addEventListener('mousedown', event => {
    if (event.target === paletteElement) palette.close();
  });

  /* Global shortcut dispatch ----------------------------------------------- */

  if (searchHint) {
    const shortcut = formatShortcut(BINDINGS['open-search'] || '');
    searchHint.textContent = shortcut;
    searchHint.hidden = !shortcut;
  }
  document.addEventListener('keydown', event => {
    if (event.defaultPrevented || event.isComposing) return;
    if (shortcutsElements.dialog && !shortcutsElements.dialog.hidden) {
      if (event.key === 'Escape') {
        event.preventDefault();
        closeShortcutsDialog();
      }
      return;
    }
    if (archiveElements.dialog && !archiveElements.dialog.hidden) {
      if (event.key === 'Escape') {
        event.preventDefault();
        closeArchiveDialog();
      }
      return;
    }
    if (printElements.dialog && !printElements.dialog.hidden) {
      if (event.key === 'Escape') {
        event.preventDefault();
        closePrintDialog();
      }
      return;
    }
    if (quickSwitcher.isOpen()) {
      if (event.key === 'Escape') {
        event.preventDefault();
        quickSwitcher.close();
      }
      return;
    }
    if (settingsDialog && !settingsDialog.hidden) {
      if (event.key === 'Escape') {
        event.preventDefault();
        closeSettings();
      }
      return;
    }
    if (palette.isOpen()) {
      if (event.key === 'Escape') {
        event.preventDefault();
        palette.close();
      }
      return;
    }
    if (editModeActive && editSession && (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
      event.preventDefault();
      editSession.save();
      return;
    }
    if (qrDialog && !qrDialog.hidden) {
      if (event.key === 'Escape') {
        event.preventDefault();
        closeQrDialog();
      }
      return;
    }
    if (event.key === 'Escape' && treeMenu && !treeMenu.hidden) {
      hideTreeMenu();
      return;
    }
    if (event.key === '/' && !isEditing(event.target)) {
      event.preventDefault();
      openSearch();
      return;
    }
    for (const command of commands) {
      if (!command.parsed) continue;
      if (isEditing(event.target) && !command.allowInInput) continue;
      if (bindingMatches(command.parsed, event)) {
        event.preventDefault();
        runCommand(command.id);
        return;
      }
    }
  });

  /* Direct view controls --------------------------------------------------- */

  document.getElementById('sidebar-smaller').addEventListener('click', () => setSidebarWidth(sidebarWidth - 30));
  document.getElementById('sidebar-larger').addEventListener('click', () => setSidebarWidth(sidebarWidth + 30));
  document.getElementById('font-smaller').addEventListener('click', () => setNoteFontSize(noteFontSize - 1));
  document.getElementById('font-larger').addEventListener('click', () => setNoteFontSize(noteFontSize + 1));
  document.addEventListener('click', event => {
    const resize = event.target.closest && event.target.closest('[data-toc-resize]');
    if (resize) {
      setTocWidth(tocWidth + (resize.dataset.tocResize === 'larger' ? 30 : -30));
      return;
    }
    const level = event.target.closest && event.target.closest('[data-toc-level-one]');
    if (level) {
      setTocLevelOne(!tocLevelOne);
      return;
    }
    const control = event.target.closest && event.target.closest('[data-wrap-control]');
    if (!control) return;
    const side = control.dataset.wrapControl;
    setWrap(side, !getWrap(side));
  });
  mobileQuery.addEventListener('change', () => {
    if (mobileQuery.matches) {
      leftSidebar.set(true, false);
      rightSidebar.set(true, false);
    } else {
      root.dataset.navHidden = String(store.get('sidebar-hidden') === '1');
      root.dataset.rightHidden = String(store.get('right-sidebar-hidden') === '1');
    }
    leftSidebar.sync();
    rightSidebar.sync();
  });

  /* Initial view ----------------------------------------------------------- */

  if (readOnly) {
    const badge = document.getElementById('read-only-badge');
    if (badge) badge.hidden = false;
    document.querySelectorAll('.file-manage-tool').forEach(button => { button.hidden = true; });
  }
  syncActiveFile();
  decorateTags(content);
  enhanceTables(content);
  setupCanvas();
  setupGraph();
  setupLocalGraph();
  setupCodeView();
  syncEditModeButtons();
  scrollToInitialHash();
  const initialBacklinks = document.getElementById('backlinks');
  if (initialBacklinks) hydrateBacklinks(initialBacklinks.dataset.notePath || null);
  syncRevisionFromServer().finally(() => {
    if (!revisionTimer) revisionTimer = window.setTimeout(pollRevision, 1500);
  });
  const maybeShowStartupQr = async () => {
    try {
      const response = await apiPost('/api/startup-qr');
      if (!response.ok) return;
      const data = await response.json();
      if (data && data.show === true) await showQrDialog();
    } catch (_) { /* startup QR is best-effort and never noisy */ }
  };
  maybeShowStartupQr();
})();
