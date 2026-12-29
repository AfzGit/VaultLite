#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#![cfg_attr(target_os = "android", allow(dead_code))]

mod bases;
mod config;
#[cfg(test)]
mod property_tests;
mod zip_archive;

use config::UiConfig;
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use pulldown_cmark::{html, Options, Parser};
use regex::{Regex, RegexBuilder};
use std::fmt::Write as _;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    io::{self, BufWriter, IsTerminal, Read, Seek, SeekFrom, Write},
};
use std::{
    env, fs,
    net::{IpAddr, SocketAddr, TcpListener, UdpSocket},
    path::{Component, Path, PathBuf},
    process,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock, RwLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime},
};
use tiny_http::{Header, Response, Server, StatusCode};
use zip_archive::{ArchiveLayout, PreparedVault};

fn wikilink_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"!\[\[([^\]]+)\]\]|\[\[([^\]]+)\]\]").unwrap())
}
fn markdown_image_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r#"!\[([^\]]*)\]\((<[^>]+>|[^)]+)\)"#).unwrap())
}
fn markdown_link_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r#"\[([^\]]+)\]\((<[^>]+>|[^)]+)\)"#).unwrap())
}

fn markdown_destination(raw: &str) -> String {
    let value = raw.trim();
    if value.starts_with('<') {
        if let Some(close) = value.find('>') {
            let tail = value[close + 1..].trim_start();
            if tail.is_empty()
                || tail.starts_with('"')
                || tail.starts_with('\'')
                || tail.starts_with('(')
            {
                return value[1..close].to_string();
            }
        }
    }
    // Optional Markdown titles follow the destination after whitespace.
    // Ordinary spaces inside filenames remain part of the destination.
    let bytes = value.as_bytes();
    for i in 1..bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            let tail = value[i..].trim_start();
            if tail.starts_with('"') || tail.starts_with('\'') || tail.starts_with('(') {
                return value[..i].trim().to_string();
            }
        }
    }
    value.to_string()
}

fn heading_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?is)<h([1-6])>(.*?)</h[1-6]>").unwrap())
}
fn html_tag_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"<[^>]+>").unwrap())
}

fn open_default_browser(url: &str) {
    #[cfg(target_os = "android")]
    let _ = url;
    #[cfg(not(target_os = "android"))]
    {
        #[cfg(target_os = "windows")]
        let result = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
        #[cfg(target_os = "macos")]
        let result = std::process::Command::new("open").arg(url).spawn();
        #[cfg(all(unix, not(target_os = "macos")))]
        let result = std::process::Command::new("xdg-open").arg(url).spawn();
        if let Err(error) = result {
            eprintln!("Could not open the default browser automatically: {error}");
        }
    }
}

fn esc(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            _ => output.push(character),
        }
    }
    output
}

fn url_path(value: &str) -> String {
    utf8_percent_encode(value, NON_ALPHANUMERIC).to_string()
}

fn normalized_rel(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn safe_join(root: &Path, encoded_rel: &str) -> Option<PathBuf> {
    let decoded = percent_decode_str(encoded_rel).decode_utf8().ok()?;
    // Reject absolute paths before joining so encoded leading slashes cannot
    // silently turn into vault-relative paths.
    if decoded.starts_with('/') || decoded.starts_with('\\') {
        return None;
    }
    let relative = Path::new(decoded.as_ref());
    if relative.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return None;
    }
    let full = root.join(relative);
    let canonical = full.canonicalize().ok()?;
    if canonical.starts_with(root) {
        Some(canonical)
    } else {
        None
    }
}

fn collect_vault_entries(
    root: &Path,
    dir: &Path,
    files: &mut Vec<PathBuf>,
    dirs: &mut Vec<PathBuf>,
) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let hidden = entry
                .file_name()
                .to_str()
                .map(|name| name.starts_with('.'))
                .unwrap_or(false);
            if hidden {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                if path.strip_prefix(root).is_ok() {
                    dirs.push(path.clone());
                }
                collect_vault_entries(root, &path, files, dirs);
            } else if file_type.is_file() && path.strip_prefix(root).is_ok() {
                files.push(path);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl FileStamp {
    fn from_metadata(metadata: &fs::Metadata) -> Self {
        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        }
    }
}

#[derive(Default)]
struct VaultIndex {
    files: Vec<PathBuf>,
    // Store indices into `files` instead of cloning full paths into every map.
    by_relative_path: HashMap<String, usize>,
    by_name: HashMap<String, Vec<usize>>,
    by_stem: HashMap<String, Vec<usize>>,
}

impl VaultIndex {
    #[cfg(test)]
    fn build(root: &Path) -> Self {
        Self::build_with_stamps(root).0
    }

    fn from_files(root: &Path, files: &[PathBuf]) -> Self {
        let mut index = Self {
            files: files.to_vec(),
            ..Self::default()
        };
        index.by_relative_path.reserve(files.len());
        for (file_index, candidate) in files.iter().enumerate() {
            let Some(relative) = candidate.strip_prefix(root).ok() else {
                continue;
            };
            let relative_key = normalized_rel(relative).to_lowercase();
            let name_key = candidate
                .file_name()
                .map(|v| v.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let stem_key = candidate
                .file_stem()
                .map(|v| v.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            index.by_relative_path.insert(relative_key, file_index);
            index.by_name.entry(name_key).or_default().push(file_index);
            index.by_stem.entry(stem_key).or_default().push(file_index);
        }
        index
    }

    #[cfg(test)]
    fn build_with_stamps(root: &Path) -> (Self, Vec<FileStamp>) {
        let (files, stamps) = scan_vault_files(root);
        let index = Self::from_files(root, &files);
        (index, stamps)
    }
}

/// Walk the vault once and collect sorted file paths plus parallel metadata
/// stamps. `collect_files` skips symlinks/hidden entries and callers canonicalize
/// `root`, so no per-file canonicalize syscall is needed on the hot path.
fn scan_vault_tree(root: &Path) -> (Vec<PathBuf>, Vec<FileStamp>, Vec<PathBuf>) {
    let mut discovered = Vec::new();
    let mut dirs = Vec::new();
    collect_vault_entries(root, root, &mut discovered, &mut dirs);
    discovered.sort();
    dirs.sort();
    let mut files = Vec::with_capacity(discovered.len());
    let mut stamps = Vec::with_capacity(discovered.len());
    for candidate in discovered {
        let Ok(metadata) = fs::metadata(&candidate) else {
            continue;
        };
        if !metadata.is_file() || !candidate.starts_with(root) {
            continue;
        }
        stamps.push(FileStamp::from_metadata(&metadata));
        files.push(candidate);
    }
    (files, stamps, dirs)
}

#[cfg(test)]
fn scan_vault_files(root: &Path) -> (Vec<PathBuf>, Vec<FileStamp>) {
    let (files, stamps, _) = scan_vault_tree(root);
    (files, stamps)
}

struct CachedNote {
    modified: Option<SystemTime>,
    len: u64,
    title: Arc<str>,
    html: Arc<str>,
}

// FIFO eviction keeps inserts O(1) amortized. The previous implementation
// summed every cached entry and cleared the entire cache when it reached the
// limit, which caused avoidable rescans and re-renders while browsing large vaults.
#[derive(Default)]
struct NoteCache {
    entries: HashMap<PathBuf, CachedNote>,
    oldest: VecDeque<PathBuf>,
    bytes: usize,
}

struct CachedFrontmatter {
    len: u64,
    modified: Option<SystemTime>,
    properties: Arc<Vec<(String, String)>>,
    values: Arc<serde_yaml::Mapping>,
    bytes: usize,
}

const FRONTMATTER_CACHE_LIMIT: usize = 1024 * 1024;

struct FrontmatterCache {
    entries: HashMap<PathBuf, CachedFrontmatter>,
    oldest: VecDeque<PathBuf>,
    bytes: usize,
    limit: usize,
}

impl Default for FrontmatterCache {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            oldest: VecDeque::new(),
            bytes: 0,
            limit: FRONTMATTER_CACHE_LIMIT,
        }
    }
}

#[derive(Clone)]
enum RawLink {
    Wiki(String),
    Markdown(String),
}

#[derive(Clone)]
struct TaskItem {
    done: bool,
    text: String,
    text_lower: String,
}

struct ParsedNote {
    stamp: FileStamp,
    links: Vec<RawLink>,
    body: Arc<str>,
    body_lower: Arc<str>,
    title_lower: Arc<str>,
    path_lower: Arc<str>,
    tags: Arc<Vec<String>>,
    tasks: Arc<Vec<TaskItem>>,
    frontmatter: Arc<serde_yaml::Mapping>,
}

struct SearchEntry {
    file_index: usize,
    title: Arc<str>,
    path: Arc<str>,
    title_lower: Arc<str>,
    path_lower: Arc<str>,
    body: Arc<str>,
    body_lower: Arc<str>,
    tags: Arc<Vec<String>>,
    tasks: Arc<Vec<TaskItem>>,
}

struct VaultSnapshot {
    index: Arc<VaultIndex>,
    nav_html: Arc<str>,
    stamps: Vec<FileStamp>,
    dirs: Vec<PathBuf>,
    by_target: HashMap<usize, Vec<usize>>,
    by_source: HashMap<usize, Vec<usize>>,
    search: Vec<SearchEntry>,
    tags: Vec<(String, usize)>,
    frontmatter: Vec<Option<Arc<serde_yaml::Mapping>>>,
    file_tags: Vec<Arc<Vec<String>>>,
    graph_json: OnceLock<Arc<str>>,
    ready: bool,
    revision: u64,
}

impl VaultSnapshot {
    fn empty(
        index: VaultIndex,
        nav_html: String,
        stamps: Vec<FileStamp>,
        dirs: Vec<PathBuf>,
    ) -> Self {
        let file_count = index.files.len();
        Self {
            index: Arc::new(index),
            nav_html: Arc::from(nav_html),
            stamps,
            dirs,
            by_target: HashMap::new(),
            by_source: HashMap::new(),
            search: Vec::new(),
            tags: Vec::new(),
            frontmatter: vec![None; file_count],
            file_tags: {
                let empty = Arc::new(Vec::new());
                vec![empty; file_count]
            },
            graph_json: OnceLock::new(),
            ready: false,
            revision: 0,
        }
    }
}

struct AppState {
    root: PathBuf,
    vault: RwLock<Arc<VaultSnapshot>>,
    index_page: Option<PathBuf>,
    read_only: bool,
    allow_remote_write: bool,
    note_cache: Mutex<NoteCache>,
    note_cache_limit: usize,
    frontmatter_cache: Mutex<FrontmatterCache>,
    parsed_notes: Mutex<HashMap<PathBuf, ParsedNote>>,
    archive_jobs: Mutex<HashMap<String, Arc<Mutex<ArchiveJob>>>>,
    search_cache: Mutex<HashMap<(u64, String), String>>,
    refresh_lock: Mutex<()>,
    save_lock: Mutex<()>,
    revision: AtomicU64,
    config_json: RwLock<Arc<str>>,
    local_url: RwLock<String>,
    lan_url: RwLock<Option<String>>,
    startup_qr_shown: AtomicBool,
    token: String,
}

impl AppState {
    fn snapshot(&self) -> Arc<VaultSnapshot> {
        self.vault
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }
}

fn env_cache_limit(variable: &str, default: usize) -> usize {
    env::var(variable)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .map(|megabytes| megabytes.saturating_mul(1024 * 1024))
        .unwrap_or(default)
}

/// Name Obsidian uses for a vault, which is normally the folder name.
fn vault_name(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Vault".into())
}

/// A short unguessable value injected into the page and required by endpoints
/// that can change local state or terminate the process.
fn session_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{:x}{:x}{:x}", nanos, process::id(), nanos >> 32)
}

fn cached_note(state: &AppState, path: &Path) -> io::Result<(Arc<str>, Arc<str>)> {
    let metadata = fs::metadata(path)?;
    let modified = metadata.modified().ok();
    let len = metadata.len();

    if let Ok(cache) = state.note_cache.lock() {
        if let Some(entry) = cache.entries.get(path) {
            if entry.len == len && entry.modified == modified {
                return Ok((entry.title.clone(), entry.html.clone()));
            }
        }
    }

    let snapshot = state.snapshot();
    let title: Arc<str> = stem_title(path).into();
    let source = fs::read_to_string(path)?;
    let relative = path.strip_prefix(&state.root).unwrap_or(path);
    let html: Arc<str> =
        render_note(&state.root, &snapshot.index, relative, &title, &source).into();

    // Notes that embed other Markdown are rendered on every request so changes
    // in the embedded note show up without restarting. Other notes are safe to
    // cache because their output only depends on their own file.
    let has_embeds = has_markdown_embed(&state.root, &snapshot.index, relative, &source);
    let cache_limit = state.note_cache_limit;
    // Keep the most recently inserted rendered notes up to a configurable cap.
    // Oversized notes still render normally but do not displace useful cache entries.
    if !has_embeds && cache_limit > 0 && html.len() <= cache_limit {
        if let Ok(mut cache) = state.note_cache.lock() {
            if !Arc::ptr_eq(&state.snapshot(), &snapshot) {
                return Ok((title, html));
            }
            if let Some(previous) = cache.entries.remove(path) {
                cache.bytes = cache.bytes.saturating_sub(previous.html.len());
                cache.oldest.retain(|candidate| candidate != path);
            }
            while cache.bytes.saturating_add(html.len()) > cache_limit {
                let Some(oldest_path) = cache.oldest.pop_front() else {
                    break;
                };
                if let Some(evicted) = cache.entries.remove(&oldest_path) {
                    cache.bytes = cache.bytes.saturating_sub(evicted.html.len());
                }
            }
            cache.bytes = cache.bytes.saturating_add(html.len());
            cache.oldest.push_back(path.to_path_buf());
            cache.entries.insert(
                path.to_path_buf(),
                CachedNote {
                    modified,
                    len,
                    title: title.clone(),
                    html: html.clone(),
                },
            );
        }
    }
    Ok((title, html))
}

fn clean_relative(base: &Path, target: &Path) -> Option<String> {
    let joined = if target.is_absolute() {
        return None;
    } else {
        base.join(target)
    };
    let mut parts: Vec<String> = Vec::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(value) => parts.push(value.to_string_lossy().to_string()),
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.join("/"))
}

fn find_case_insensitive(index: &VaultIndex, target: &str) -> Option<PathBuf> {
    let normalized_target = target.replace('\\', "/");
    if let Some(&found) = index
        .by_relative_path
        .get(&normalized_target.to_lowercase())
    {
        if let Some(path) = index.files.get(found) {
            return Some(path.clone());
        }
    }
    let target_name = Path::new(&normalized_target)
        .file_name()?
        .to_string_lossy()
        .to_lowercase();
    index
        .by_name
        .get(&target_name)
        .and_then(|matches| matches.first())
        .and_then(|&file_index| index.files.get(file_index))
        .cloned()
}

fn resolve_file(root: &Path, from: &Path, target: &str, index: &VaultIndex) -> Option<PathBuf> {
    let target = target.trim();
    let path_part = target
        .split('#')
        .next()
        .unwrap_or(target)
        .split('?')
        .next()
        .unwrap_or("")
        .trim();
    if path_part.is_empty() {
        return None;
    }
    let decoded = percent_decode_str(path_part).decode_utf8().ok()?;
    let normalized = decoded.replace('\\', "/");
    let target_path = Path::new(&normalized);

    // First resolve relative to the current note, then from the vault root.
    let from_parent = from.parent().unwrap_or(Path::new(""));
    for base in [from_parent, Path::new("")] {
        if let Some(key) = clean_relative(base, target_path) {
            if let Some(&found) = index.by_relative_path.get(&key.to_lowercase()) {
                if let Some(path) = index.files.get(found) {
                    if path.starts_with(root) {
                        return Some(path.clone());
                    }
                }
            }
        }
    }
    find_case_insensitive(index, &normalized).filter(|found| found.starts_with(root))
}

fn resolve_markdown_target(
    root: &Path,
    from: &Path,
    target: &str,
    index: &VaultIndex,
) -> Option<PathBuf> {
    if let Some(found) = resolve_file(root, from, target, index) {
        return Some(found);
    }

    // In Obsidian, periods are allowed in note names. A target such as
    // "Project.v2" may therefore refer to "Project.v2.md", not an extension.
    let path_part = target
        .split('#')
        .next()
        .unwrap_or(target)
        .split('?')
        .next()
        .unwrap_or(target)
        .trim();
    let lower = path_part.to_ascii_lowercase();
    if path_part.is_empty() || lower.ends_with(".md") || lower.ends_with(".markdown") {
        return None;
    }
    for extension in ["md", "markdown"] {
        let with_extension = format!("{}.{}", path_part, extension);
        if let Some(found) = resolve_file(root, from, &with_extension, index) {
            return Some(found);
        }
    }
    None
}

fn resolve_embed_target(
    root: &Path,
    from: &Path,
    target: &str,
    index: &VaultIndex,
) -> Option<PathBuf> {
    if let Some(found) = resolve_file(root, from, target, index) {
        return Some(found);
    }
    // Also allow embedded notes whose names contain periods, including
    // names that happen to end in a familiar suffix such as ".pdf".
    if let Some(found) = resolve_markdown_target(root, from, target, index) {
        return Some(found);
    }
    let path_part = target.split('#').next().unwrap_or(target).trim();
    let decoded = percent_decode_str(path_part).decode_utf8().ok()?;
    let normalized = decoded.replace('\\', "/");
    let requested = Path::new(&normalized);
    let known_extension = requested
        .extension()
        .and_then(|value| value.to_str())
        .map(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "png"
                    | "jpg"
                    | "jpeg"
                    | "gif"
                    | "svg"
                    | "webp"
                    | "avif"
                    | "bmp"
                    | "ico"
                    | "tif"
                    | "tiff"
                    | "pdf"
                    | "md"
                    | "txt"
                    | "html"
                    | "htm"
                    | "css"
                    | "js"
                    | "mp3"
                    | "wav"
                    | "ogg"
                    | "mp4"
                    | "webm"
                    | "mov"
                    | "json"
                    | "xml"
            )
        })
        .unwrap_or(false);
    if known_extension {
        return None;
    }

    let requested_name = requested.file_name()?.to_string_lossy().to_lowercase();
    let requested_parent = requested.parent().unwrap_or(Path::new(""));
    let note_parent = from.parent().unwrap_or(Path::new(""));
    let preferred_parent = if requested_parent.as_os_str().is_empty() {
        note_parent
    } else {
        requested_parent
    };
    let matches: Vec<&PathBuf> = index
        .by_stem
        .get(&requested_name)?
        .iter()
        .filter_map(|&file_index| index.files.get(file_index))
        .collect();
    if matches.is_empty() {
        return None;
    }
    let same_folder = matches.iter().copied().find(|candidate| {
        let relative = candidate.strip_prefix(root).unwrap_or(candidate);
        relative
            .parent()
            .map(|parent| {
                normalized_rel(parent).eq_ignore_ascii_case(&normalized_rel(preferred_parent))
            })
            .unwrap_or(false)
    });
    same_folder
        .and_then(|candidate| {
            matches
                .iter()
                .copied()
                .find(|path| is_image(path) && path.parent() == candidate.parent())
                .cloned()
        })
        .or_else(|| same_folder.cloned())
        .or_else(|| matches.iter().copied().find(|path| is_image(path)).cloned())
        .or_else(|| matches.first().copied().cloned())
}

fn resolve_wiki_target(
    root: &Path,
    from: &Path,
    target: &str,
    index: &VaultIndex,
) -> Option<PathBuf> {
    resolve_markdown_target(root, from, target, index)
}

fn index_of_path(root: &Path, index: &VaultIndex, path: &Path) -> Option<usize> {
    let relative = path.strip_prefix(root).ok()?;
    index
        .by_relative_path
        .get(&normalized_rel(relative).to_lowercase())
        .copied()
}

fn strip_quote_prefix(mut line: &str) -> &str {
    loop {
        let trimmed = line.trim_start_matches(' ');
        if let Some(rest) = trimmed.strip_prefix('>') {
            line = rest.strip_prefix(' ').unwrap_or(rest);
        } else {
            return line;
        }
    }
}

fn strip_list_marker(line: &str) -> Option<&str> {
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some(rest);
        }
    }
    let digits = line
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits > 0 && digits <= 9 {
        let rest = &line[digits..];
        if let Some(stripped) = rest.strip_prefix(". ") {
            return Some(stripped);
        }
        if let Some(stripped) = rest.strip_prefix(") ") {
            return Some(stripped);
        }
    }
    None
}

fn fence_candidate(line: &str) -> &str {
    let mut candidate = line;
    loop {
        let stripped = strip_quote_prefix(candidate);
        if stripped.len() != candidate.len() {
            candidate = stripped;
            continue;
        }
        if let Some(rest) = strip_list_marker(candidate.trim_start_matches(' ')) {
            candidate = rest;
            continue;
        }
        return candidate;
    }
}

fn fence_opening(line: &str) -> Option<(char, usize)> {
    let trimmed = fence_candidate(line).trim_end_matches(['\r', '\n']);
    let spaces = trimmed.bytes().take_while(|byte| *byte == b' ').count();
    if spaces > 3 {
        return None;
    }
    let rest = &trimmed[spaces..];
    let character = rest.chars().next()?;
    if character != '`' && character != '~' {
        return None;
    }
    let run = rest.chars().take_while(|value| *value == character).count();
    if run < 3 {
        return None;
    }
    if character == '`' && rest[run..].contains('`') {
        return None;
    }
    Some((character, run))
}

fn fence_closing(line: &str, character: char, length: usize) -> bool {
    let trimmed = fence_candidate(line).trim_end_matches(['\r', '\n']);
    let spaces = trimmed.bytes().take_while(|byte| *byte == b' ').count();
    if spaces > 3 {
        return false;
    }
    let rest = &trimmed[spaces..];
    let run = rest.chars().take_while(|value| *value == character).count();
    run >= length && rest[run..].trim().is_empty()
}

fn line_is_blank(line: &str) -> bool {
    line.trim_matches([' ', '\t', '\r', '\n']).is_empty()
}

fn is_escaped_at(bytes: &[u8], index: usize) -> bool {
    let mut cursor = index;
    let mut backslashes = 0usize;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        backslashes += 1;
        cursor -= 1;
    }
    backslashes % 2 == 1
}

fn has_paragraph_break(bytes: &[u8], from: usize, to: usize) -> bool {
    let end = to.min(bytes.len());
    let mut index = from;
    while index < end {
        if bytes[index] == b'\n' {
            let mut next = index + 1;
            while next < bytes.len() && matches!(bytes[next], b' ' | b'\t' | b'\r') {
                next += 1;
            }
            if next >= end || bytes[next] == b'\n' {
                return true;
            }
        }
        index += 1;
    }
    false
}

fn next_mask_token(
    source: &str,
    tokens: &[(String, String)],
    sequence: u64,
    counter: &mut u64,
) -> String {
    loop {
        *counter += 1;
        let token = format!("VLXCODE{:x}N{}X", sequence, *counter);
        if !source.contains(&token) && !tokens.iter().any(|(existing, _)| existing == &token) {
            return token;
        }
    }
}

fn mask_inline_code(
    segment: &str,
    source: &str,
    sequence: u64,
    counter: &mut u64,
    tokens: &mut Vec<(String, String)>,
    output: &mut String,
) {
    let bytes = segment.as_bytes();
    let mut index = 0usize;
    let mut copied = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'`' || is_escaped_at(bytes, index) {
            index += 1;
            continue;
        }
        let mut run = 1usize;
        while index + run < bytes.len() && bytes[index + run] == b'`' {
            run += 1;
        }
        let mut cursor = index + run;
        let mut close = None;
        while cursor < bytes.len() {
            if bytes[cursor] == b'\\' && cursor + 1 < bytes.len() {
                cursor += 2;
                continue;
            }
            if bytes[cursor] == b'`' && !is_escaped_at(bytes, cursor) {
                let mut other_run = 1usize;
                while cursor + other_run < bytes.len() && bytes[cursor + other_run] == b'`' {
                    other_run += 1;
                }
                if other_run == run {
                    close = Some(cursor + other_run);
                    break;
                }
                cursor += other_run;
            } else {
                cursor += 1;
            }
        }
        if let Some(close) = close {
            if !has_paragraph_break(bytes, index + run, close) {
                output.push_str(&segment[copied..index]);
                let token = next_mask_token(source, tokens, sequence, counter);
                output.push_str(&token);
                tokens.push((token, segment[index..close].to_string()));
                index = close;
                copied = close;
                continue;
            }
        }
        index += run;
    }
    output.push_str(&segment[copied..]);
}

/// Replace fenced, indented, and inline code spans with nonce placeholders so
/// regex-based link rewriting and link indexing cannot see or modify code.
fn mask_markdown_code(source: &str) -> (Cow<'_, str>, Vec<(String, String)>) {
    if !source.contains('`')
        && !source.contains("~~~")
        && !source.contains("    ")
        && !source.contains('\t')
    {
        return (Cow::Borrowed(source), Vec::new());
    }
    let sequence = EMBED_RENDER_SEQUENCE.fetch_add(1, Ordering::Relaxed) ^ 0xC0DE_5A17_0000_0000;
    let mut counter = 0u64;
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut fence: Option<(char, usize, usize)> = None;
    let mut indented = false;
    let mut previous_blank = true;
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let content = line.trim_end_matches(['\r', '\n']);
        if let Some((character, length, start)) = fence {
            previous_blank = line_is_blank(content);
            if fence_closing(line, character, length) {
                ranges.push((start, offset));
                fence = None;
                indented = false;
            }
            continue;
        }
        if let Some((character, length)) = fence_opening(line) {
            fence = Some((character, length, line_start));
            indented = false;
            previous_blank = false;
            continue;
        }
        let blank = line_is_blank(content);
        let spaces = content.bytes().take_while(|byte| *byte == b' ').count();
        let indented_line =
            content.starts_with('\t') || content[spaces..].starts_with('\t') || spaces >= 4;
        if !blank && indented_line && (indented || previous_blank) {
            indented = true;
            ranges.push((line_start, offset));
        } else if !blank {
            indented = false;
        }
        previous_blank = blank;
    }
    if let Some((_, _, start)) = fence {
        ranges.push((start, source.len()));
    }
    ranges.sort_by_key(|(start, _)| *start);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    if merged.is_empty() && !source.contains('`') {
        return (Cow::Borrowed(source), Vec::new());
    }

    let mut output = String::with_capacity(source.len());
    let mut tokens: Vec<(String, String)> = Vec::new();
    let mut cursor = 0usize;
    for (start, end) in merged {
        if start > cursor {
            mask_inline_code(
                &source[cursor..start],
                source,
                sequence,
                &mut counter,
                &mut tokens,
                &mut output,
            );
        }
        let token = next_mask_token(source, &tokens, sequence, &mut counter);
        output.push_str(&token);
        tokens.push((token, source[start..end].to_string()));
        cursor = end;
    }
    if cursor < source.len() {
        mask_inline_code(
            &source[cursor..],
            source,
            sequence,
            &mut counter,
            &mut tokens,
            &mut output,
        );
    }
    if tokens.is_empty() {
        (Cow::Borrowed(source), Vec::new())
    } else {
        (Cow::Owned(output), tokens)
    }
}

fn restore_markdown_code(text: String, tokens: &[(String, String)]) -> String {
    if tokens.is_empty() {
        return text;
    }
    let map: HashMap<&str, &str> = tokens
        .iter()
        .map(|(token, original)| (token.as_str(), original.as_str()))
        .collect();
    let mut output = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < text.len() {
        if text[index..].starts_with("VLXCODE") {
            if let Some(relative) = text[index + 7..].find('X') {
                let end = index + 7 + relative + 1;
                let candidate = &text[index..end];
                if let Some(original) = map.get(candidate) {
                    output.push_str(original);
                    index = end;
                    continue;
                }
            }
        }
        let character = text[index..].chars().next().unwrap();
        output.push(character);
        index += character.len_utf8();
    }
    output
}

fn parse_raw_links(source: &str) -> Vec<RawLink> {
    let (masked, _) = mask_markdown_code(source);
    let mut links = Vec::new();
    for captures in wikilink_regex().captures_iter(masked.as_ref()) {
        let raw = captures
            .get(1)
            .or_else(|| captures.get(2))
            .map(|m| m.as_str())
            .unwrap_or("");
        let target = raw.split('|').next().unwrap_or("").trim();
        if !target.is_empty() && !target.starts_with('#') {
            links.push(RawLink::Wiki(target.to_string()));
        }
    }
    for captures in markdown_link_regex().captures_iter(masked.as_ref()) {
        let raw = captures.get(2).map(|m| m.as_str()).unwrap_or("");
        let target = markdown_destination(raw);
        if target.is_empty()
            || target.starts_with("mailto:")
            || target.starts_with("data:")
            || target.starts_with('#')
        {
            continue;
        }
        if let Some((_, local_path)) = local_vault_route(&target) {
            links.push(RawLink::Markdown(local_path));
            continue;
        }
        if target.starts_with("http://")
            || target.starts_with("https://")
            || target.starts_with('/')
        {
            continue;
        }
        links.push(RawLink::Markdown(target));
    }
    links
}

fn parse_frontmatter_mapping(source: &str) -> Option<serde_yaml::Mapping> {
    let normalized = source.trim_start_matches('\u{feff}');
    let mut lines = normalized.split_inclusive('\n');
    let first = lines.next()?;
    if first.trim() != "---" {
        return None;
    }
    let mut raw = String::new();
    let mut closed = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            closed = true;
            break;
        }
        raw.push_str(line);
    }
    if !closed {
        return None;
    }
    let value: serde_yaml::Value = serde_yaml::from_str(&raw).ok()?;
    value.as_mapping().cloned()
}

fn yaml_get_ci<'a>(
    mapping: &'a serde_yaml::Mapping,
    wanted: &str,
) -> Option<&'a serde_yaml::Value> {
    mapping.iter().find_map(|(key, value)| {
        key.as_str()
            .filter(|key| key.eq_ignore_ascii_case(wanted))
            .map(|_| value)
    })
}

fn normalize_tag(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('#').trim_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed
        .chars()
        .all(|character| character.is_alphanumeric() || matches!(character, '_' | '-' | '/'))
    {
        return None;
    }
    if trimmed.chars().all(|character| character.is_numeric()) {
        return None;
    }
    Some(trimmed.to_lowercase())
}

fn frontmatter_tags(mapping: Option<&serde_yaml::Mapping>) -> Vec<String> {
    let mut output = BTreeSet::new();
    let Some(mapping) = mapping else {
        return Vec::new();
    };
    for key in ["tags", "tag"] {
        let Some(value) = yaml_get_ci(mapping, key) else {
            continue;
        };
        match value {
            serde_yaml::Value::Sequence(items) => {
                for item in items {
                    if let Some(text) = item.as_str() {
                        if let Some(tag) = normalize_tag(text) {
                            output.insert(tag);
                        }
                    }
                }
            }
            serde_yaml::Value::String(text) => {
                for part in
                    text.split(|character: char| character.is_whitespace() || character == ',')
                {
                    if let Some(tag) = normalize_tag(part) {
                        output.insert(tag);
                    }
                }
            }
            _ => {}
        }
    }
    output.into_iter().collect()
}

/// Replace wiki links/embeds, Markdown links, autolinks, and reference link
/// definitions with spaces so `#heading` fragments inside them are never
/// mistaken for inline tags. Byte offsets are preserved for the tag scanner.
fn mask_note_link_fragments(source: &str) -> Option<String> {
    let bytes = source.as_bytes();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut index = 0usize;
    while index + 1 < bytes.len() {
        if bytes[index] == b'[' && bytes[index + 1] == b'[' {
            let mut cursor = index + 2;
            let mut close = None;
            while cursor + 1 < bytes.len() {
                if bytes[cursor] == b'\n' {
                    break;
                }
                if bytes[cursor] == b']' && bytes[cursor + 1] == b']' {
                    close = Some(cursor + 2);
                    break;
                }
                cursor += 1;
            }
            if let Some(end) = close {
                let start = if index > 0 && bytes[index - 1] == b'!' {
                    index - 1
                } else {
                    index
                };
                ranges.push((start, end));
                index = end;
                continue;
            }
        }
        index += 1;
    }
    index = 0;
    while index < bytes.len() {
        if bytes[index] == b'[' {
            let mut label_end = None;
            let mut cursor = index + 1;
            while cursor < bytes.len() {
                match bytes[cursor] {
                    b'\n' => break,
                    b'\\' => cursor += 1,
                    b']' => {
                        label_end = Some(cursor);
                        break;
                    }
                    _ => {}
                }
                cursor += 1;
            }
            if let Some(close_bracket) = label_end.filter(|&end| bytes.get(end + 1) == Some(&b'('))
            {
                let mut cursor = close_bracket + 2;
                let mut depth = 1usize;
                let mut in_angle = false;
                let mut close_paren = None;
                while cursor < bytes.len() {
                    match bytes[cursor] {
                        b'\n' => break,
                        b'\\' => cursor += 1,
                        b'<' if !in_angle && depth == 1 => in_angle = true,
                        b'>' if in_angle => in_angle = false,
                        b'(' if !in_angle => depth += 1,
                        b')' if !in_angle => {
                            depth -= 1;
                            if depth == 0 {
                                close_paren = Some(cursor + 1);
                                break;
                            }
                        }
                        _ => {}
                    }
                    cursor += 1;
                }
                if let Some(end) = close_paren {
                    let start = if index > 0 && bytes[index - 1] == b'!' {
                        index - 1
                    } else {
                        index
                    };
                    ranges.push((start, end));
                    index = end;
                    continue;
                }
            }
        }
        index += 1;
    }
    // Autolinks such as `<https://example.com/#section>` without whitespace.
    index = 0;
    while index < bytes.len() {
        if bytes[index] == b'<' {
            let mut cursor = index + 1;
            let mut close = None;
            let mut valid = true;
            while cursor < bytes.len() {
                match bytes[cursor] {
                    b'\n' | b'\r' | b' ' | b'\t' => {
                        valid = false;
                        break;
                    }
                    b'>' => {
                        close = Some(cursor + 1);
                        break;
                    }
                    _ => {}
                }
                cursor += 1;
            }
            if let Some(end) = close.filter(|_| valid) {
                ranges.push((index, end));
                index = end;
                continue;
            }
        }
        index += 1;
    }
    // Raw HTML tags/comments: attributes such as `<p color=#fff>` are markup,
    // not Obsidian tag occurrences.
    index = 0;
    while index < bytes.len() {
        if bytes[index] == b'<' {
            let rest = &source[index..];
            let html_like =
                rest.starts_with("<!--") || rest.starts_with("<!") || rest.starts_with("<?") || {
                    let next = bytes.get(index + 1).copied();
                    let name_start = if next == Some(b'/') {
                        bytes.get(index + 2).copied()
                    } else {
                        next
                    };
                    name_start.is_some_and(|byte| byte.is_ascii_alphabetic())
                };
            if html_like {
                let close = if rest.starts_with("<!--") {
                    source[index + 4..]
                        .find("-->")
                        .map(|offset| index + 4 + offset + 3)
                } else {
                    source[index + 1..]
                        .find('>')
                        .map(|offset| index + 1 + offset + 1)
                };
                if let Some(end) = close {
                    ranges.push((index, end));
                    index = end;
                    continue;
                }
            }
        }
        index += 1;
    }
    // Markdown reference link definitions, e.g. `[ref]: Note.md#heading`.
    let mut line_start = 0usize;
    for line in source.split_inclusive('\n') {
        let line_end = line_start + line.len();
        let trimmed = line.trim_start();
        let leading = line.len() - trimmed.len();
        let reference_after = trimmed
            .strip_prefix('[')
            .and_then(|rest| rest.find("]:"))
            .map(|close| leading + close + 3);
        if reference_after.is_some_and(|after| !line[after..].trim().is_empty()) {
            ranges.push((line_start, line_end));
        }
        line_start = line_end;
    }
    if ranges.is_empty() {
        return None;
    }
    let mut bytes = source.as_bytes().to_vec();
    for (start, end) in ranges {
        let end = end.min(bytes.len());
        if start < end {
            bytes[start..end].fill(b' ');
        }
    }
    String::from_utf8(bytes).ok()
}

fn extract_note_tags(body: &str, mapping: Option<&serde_yaml::Mapping>) -> Vec<String> {
    let mut tags: BTreeSet<String> = frontmatter_tags(mapping).into_iter().collect();
    let cleaned = preprocess_obsidian(body);
    let (code_masked, _) = mask_markdown_code(&cleaned);
    if !code_masked.contains('#') {
        return tags.into_iter().collect();
    }
    let link_masked = mask_note_link_fragments(code_masked.as_ref());
    let masked = link_masked.as_deref().unwrap_or(code_masked.as_ref());
    let chars: Vec<(usize, char)> = masked.char_indices().collect();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index].1 != '#' {
            index += 1;
            continue;
        }
        let previous = index.checked_sub(1).map(|value| chars[value].1);
        let allowed_previous = previous.is_none_or(|character| {
            !character.is_alphanumeric()
                && !matches!(
                    character,
                    '#' | '/' | '\\' | '&' | ':' | '=' | '$' | '"' | '\''
                )
        });
        let markdown_target = index >= 2 && chars[index - 1].1 == '(' && chars[index - 2].1 == ']';
        if !allowed_previous || markdown_target {
            index += 1;
            continue;
        }
        let start = chars[index].0 + 1;
        let mut end_index = index + 1;
        while end_index < chars.len() {
            let character = chars[end_index].1;
            if character.is_alphanumeric() || matches!(character, '_' | '-' | '/') {
                end_index += 1;
            } else {
                break;
            }
        }
        if end_index > index + 1 {
            let end = chars
                .get(end_index)
                .map(|(offset, _)| *offset)
                .unwrap_or(masked.len());
            if let Some(tag) = normalize_tag(&masked[start..end]) {
                tags.insert(tag);
            }
        }
        index = end_index.max(index + 1);
    }
    tags.into_iter().collect()
}

fn task_from_line(line: &str) -> Option<(bool, &str)> {
    let trimmed = line.trim_start();
    let rest = if let Some(value) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        value
    } else {
        let delimiter = trimmed.find(['.', ')'])?;
        if delimiter == 0
            || !trimmed[..delimiter]
                .chars()
                .all(|character| character.is_ascii_digit())
        {
            return None;
        }
        let after = &trimmed[delimiter + 1..];
        if !after.starts_with(char::is_whitespace) {
            return None;
        }
        after.trim_start()
    };
    let bytes = rest.as_bytes();
    if bytes.len() < 4 || bytes[0] != b'[' || bytes[2] != b']' || !bytes[3].is_ascii_whitespace() {
        return None;
    }
    let done = match bytes[1] {
        b' ' => false,
        b'x' | b'X' => true,
        _ => return None,
    };
    Some((done, rest[4..].trim()))
}

fn ordered_list_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    let digits = trimmed
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 || digits > 9 {
        return false;
    }
    let rest = &trimmed[digits..];
    rest.starts_with(". ") || rest.starts_with(") ")
}

fn list_item_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
        || ordered_list_line(trimmed)
}

fn starts_block_interrupt(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.starts_with('>') || list_item_line(line) {
        return true;
    }
    if trimmed.chars().all(|character| character == '-') && trimmed.len() >= 3 {
        return true;
    }
    if trimmed.chars().all(|character| character == '*') && trimmed.len() >= 3 {
        return true;
    }
    if trimmed.chars().all(|character| character == '_') && trimmed.len() >= 3 {
        return true;
    }
    false
}

fn extract_note_tasks(body: &str) -> Vec<TaskItem> {
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let mut tasks = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut previous_nonblank: Option<&str> = None;
    for line in lines {
        if let Some((character, length)) = fence {
            if fence_closing(line, character, length) {
                fence = None;
            }
            if !line_is_blank(line) {
                previous_nonblank = Some(line);
            }
            continue;
        }
        if let Some((character, length)) = fence_opening(line) {
            fence = Some((character, length));
            previous_nonblank = Some(line);
            continue;
        }
        let content = line.trim_end_matches(['\r', '\n']);
        if line_is_blank(line) {
            previous_nonblank = None;
            continue;
        }
        let spaces = content.bytes().take_while(|byte| *byte == b' ').count();
        let indented =
            content.starts_with('\t') || content[spaces..].starts_with('\t') || spaces >= 4;
        if indented {
            let indent = spaces;
            let previous_indent = previous_nonblank
                .map(|previous| previous.bytes().take_while(|byte| *byte == b' ').count())
                .unwrap_or(0);
            let nested_list_task = task_from_line(line).is_some()
                && previous_nonblank.is_some_and(list_item_line)
                && indent > previous_indent;
            if !nested_list_task {
                if !line_is_blank(line) {
                    previous_nonblank = Some(line);
                }
                continue;
            }
        }
        if let Some((done, text)) = task_from_line(line) {
            tasks.push(TaskItem {
                done,
                text: text.to_string(),
                text_lower: text.to_lowercase(),
            });
        }
        if !line_is_blank(line) {
            previous_nonblank = Some(line);
        }
    }
    tasks
}

fn build_tag_index(search: &[SearchEntry]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for entry in search {
        for tag in entry.tags.iter() {
            *counts.entry(tag.clone()).or_insert(0) += 1;
        }
    }
    let mut tags: Vec<(String, usize)> = counts.into_iter().collect();
    tags.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    tags
}

fn parse_note(root: &Path, path: &Path, stamp: FileStamp, source: &str) -> ParsedNote {
    let (_properties, body) = split_frontmatter(source);
    let frontmatter = Arc::new(parse_frontmatter_mapping(source).unwrap_or_default());
    let cleaned = preprocess_obsidian(body);
    let title = stem_title(path);
    let relative = path
        .strip_prefix(root)
        .map(normalized_rel)
        .unwrap_or_default();
    let body_lower = body.to_lowercase();
    let tags = Arc::new(extract_note_tags(body, Some(frontmatter.as_ref())));
    let tasks = Arc::new(extract_note_tasks(body));
    ParsedNote {
        stamp,
        links: parse_raw_links(&cleaned),
        body: Arc::from(body),
        body_lower: Arc::from(body_lower),
        title_lower: Arc::from(title.to_lowercase()),
        path_lower: Arc::from(relative.to_lowercase()),
        tags,
        tasks,
        frontmatter,
    }
}

type LinkMap = HashMap<usize, Vec<usize>>;
type SnapshotLinkData = (
    LinkMap,
    LinkMap,
    Vec<SearchEntry>,
    Vec<Option<Arc<serde_yaml::Mapping>>>,
    Vec<Arc<Vec<String>>>,
);

fn build_snapshot_links(
    root: &Path,
    index: &VaultIndex,
    parsed: &HashMap<PathBuf, ParsedNote>,
) -> SnapshotLinkData {
    let mut by_target: HashMap<usize, Vec<usize>> = HashMap::with_capacity(parsed.len());
    let mut by_source: HashMap<usize, Vec<usize>> = HashMap::with_capacity(parsed.len());
    let mut search = Vec::with_capacity(parsed.len());
    let mut frontmatter: Vec<Option<Arc<serde_yaml::Mapping>>> = vec![None; index.files.len()];
    let mut file_tags: Vec<Arc<Vec<String>>> = {
        let empty = Arc::new(Vec::new());
        vec![empty; index.files.len()]
    };
    for (source_index, source_path) in index.files.iter().enumerate() {
        if !is_markdown(source_path) {
            continue;
        }
        let Some(note) = parsed.get(source_path) else {
            continue;
        };
        let relative_source = source_path.strip_prefix(root).unwrap_or(source_path);
        let title = stem_title(source_path);
        let relative_text = normalized_rel(relative_source);
        frontmatter[source_index] = Some(note.frontmatter.clone());
        file_tags[source_index] = note.tags.clone();
        search.push(SearchEntry {
            file_index: source_index,
            title: Arc::from(title.as_str()),
            path: Arc::from(relative_text.as_str()),
            title_lower: note.title_lower.clone(),
            path_lower: note.path_lower.clone(),
            body: note.body.clone(),
            body_lower: note.body_lower.clone(),
            tags: note.tags.clone(),
            tasks: note.tasks.clone(),
        });

        let mut targets: Vec<usize> = Vec::with_capacity(note.links.len());
        for raw in &note.links {
            let target_path = match raw {
                RawLink::Wiki(target) => resolve_wiki_target(root, relative_source, target, index),
                RawLink::Markdown(target) => {
                    resolve_markdown_target(root, relative_source, target, index)
                }
            };
            if let Some(target_path) = target_path {
                if let Some(target_index) = index_of_path(root, index, &target_path) {
                    if target_index != source_index {
                        targets.push(target_index);
                    }
                }
            }
        }
        targets.sort_unstable();
        targets.dedup();
        for &target_index in &targets {
            by_target
                .entry(target_index)
                .or_default()
                .push(source_index);
        }
        if !targets.is_empty() {
            by_source.insert(source_index, targets);
        }
    }
    for sources in by_target.values_mut() {
        sources.sort_unstable();
        sources.dedup();
    }
    (by_target, by_source, search, frontmatter, file_tags)
}

#[cfg(test)]
fn build_backlink_index(
    root: &Path,
    index: &VaultIndex,
) -> (HashMap<usize, Vec<usize>>, HashMap<usize, Vec<usize>>) {
    let mut parsed = HashMap::new();
    for path in &index.files {
        if !is_markdown(path) {
            continue;
        }
        let Ok(metadata) = fs::metadata(path) else {
            continue;
        };
        let Ok(source) = fs::read_to_string(path) else {
            continue;
        };
        parsed.insert(
            path.clone(),
            parse_note(root, path, FileStamp::from_metadata(&metadata), &source),
        );
    }
    let (by_target, by_source, _, _, _) = build_snapshot_links(root, index, &parsed);
    (by_target, by_source)
}

fn build_graph_json(
    root: &Path,
    index: &VaultIndex,
    by_source: &HashMap<usize, Vec<usize>>,
) -> Arc<str> {
    let file_indices: Vec<usize> = (0..index.files.len()).collect();
    let mut node_ids = HashMap::with_capacity(file_indices.len());
    for (node_id, &file_index) in file_indices.iter().enumerate() {
        node_ids.insert(file_index, node_id);
    }

    let mut output = String::with_capacity(file_indices.len() * 96);
    output.push_str("{\"nodes\":[");
    for (node_id, &file_index) in file_indices.iter().enumerate() {
        if node_id > 0 {
            output.push(',');
        }
        write_graph_node(&mut output, &index.files[file_index], root);
    }
    output.push_str("],\"links\":[");
    let mut first_link = true;
    for (source_node, &source_file_index) in file_indices.iter().enumerate() {
        let Some(targets) = by_source.get(&source_file_index) else {
            continue;
        };
        for &target_file_index in targets {
            let Some(&target_node) = node_ids.get(&target_file_index) else {
                continue;
            };
            if !first_link {
                output.push(',');
            }
            first_link = false;
            let _ = write!(output, "[{},{}]", source_node, target_node);
        }
    }
    output.push_str("]}");
    output.into()
}

fn json_string(value: &str) -> String {
    format!("\"{}\"", config::json_escape(value))
}

fn snippet_around_mode(body: &str, match_byte: Option<usize>, lower_offsets: bool) -> String {
    const BEFORE: usize = 48;
    const AFTER: usize = 160;
    if body.is_empty() {
        return String::new();
    }
    let match_char = match_byte.map(|byte| {
        if !lower_offsets {
            let mut boundary = byte.min(body.len());
            while boundary > 0 && !body.is_char_boundary(boundary) {
                boundary -= 1;
            }
            return body[..boundary].chars().count();
        }
        let mut lower_offset = 0usize;
        let mut original_chars = 0usize;
        for character in body.chars() {
            if lower_offset >= byte {
                break;
            }
            let next_offset =
                lower_offset + character.to_lowercase().map(char::len_utf8).sum::<usize>();
            if byte < next_offset {
                break;
            }
            lower_offset = next_offset;
            original_chars += 1;
        }
        original_chars
    });
    let body_len = body.chars().count();
    let start_char = match_char
        .map(|index| index.saturating_sub(BEFORE))
        .unwrap_or(0);
    let end_char = match_char
        .map(|index| (index + AFTER).min(body_len))
        .unwrap_or_else(|| body_len.min(BEFORE + AFTER));
    let raw: String = body
        .chars()
        .skip(start_char)
        .take(end_char.saturating_sub(start_char))
        .collect();
    let mut cleaned = String::with_capacity(raw.len());
    let mut last_space = false;
    for character in raw.chars() {
        if character.is_whitespace() {
            if !last_space && !cleaned.is_empty() {
                cleaned.push(' ');
            }
            last_space = true;
        } else {
            cleaned.push(character);
            last_space = false;
        }
    }
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return String::new();
    }
    let mut output = String::with_capacity(cleaned.len() + 2);
    if start_char > 0 {
        output.push('…');
    }
    output.push_str(cleaned);
    if end_char < body_len {
        output.push('…');
    }
    output
}

#[cfg(test)]
fn snippet_around(body: &str, match_byte: Option<usize>) -> String {
    snippet_around_mode(body, match_byte, true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchField {
    Any,
    Content,
    File,
    Path,
    Tag,
    Task,
    TaskTodo,
    TaskDone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchScope {
    Line,
    Block,
    Section,
}

#[derive(Clone, Debug)]
enum SearchExpr {
    And(Vec<SearchExpr>),
    Or(Vec<SearchExpr>),
    Not(Box<SearchExpr>),
    Scoped(SearchScope, Box<SearchExpr>),
    Term(SearchField, String),
}

#[derive(Clone, Debug)]
enum SearchTokenKind {
    LParen,
    RParen,
    Not,
    Word {
        text: String,
        quoted: bool,
        negated: bool,
    },
}

#[derive(Clone, Debug)]
struct SearchToken {
    kind: SearchTokenKind,
}

#[derive(Debug)]
struct ParsedSearch {
    expr: Option<SearchExpr>,
    match_case: bool,
    terms: Vec<String>,
}

/// Scan a `/pattern/flags` literal starting at `start` (which must be a slash).
/// Slashes inside character classes or escaped with a backslash do not close
/// the literal. Whitespace inside a regex is preserved as part of the token.
fn regex_literal_scan(chars: &[char], start: usize) -> Option<usize> {
    if chars.get(start) != Some(&'/') {
        return None;
    }
    let mut index = start + 1;
    let mut escaped = false;
    let mut in_class = false;
    let mut closed = false;
    while index < chars.len() {
        let character = chars[index];
        if escaped {
            escaped = false;
            index += 1;
            continue;
        }
        if character == '\\' {
            escaped = true;
            index += 1;
            continue;
        }
        if character == '[' && !in_class {
            in_class = true;
            index += 1;
            continue;
        }
        if character == ']' && in_class {
            in_class = false;
            index += 1;
            continue;
        }
        if character == '/' && !in_class {
            index += 1;
            while index < chars.len() && chars[index].is_ascii_alphabetic() {
                index += 1;
            }
            closed = true;
            break;
        }
        index += 1;
    }
    if closed && index > start + 1 {
        Some(index)
    } else {
        None
    }
}

fn tokenize_search_query(query: &str) -> Vec<SearchToken> {
    let chars: Vec<char> = query.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index].is_whitespace() {
            index += 1;
            continue;
        }
        if chars[index] == '(' {
            tokens.push(SearchToken {
                kind: SearchTokenKind::LParen,
            });
            index += 1;
            continue;
        }
        if chars[index] == ')' {
            tokens.push(SearchToken {
                kind: SearchTokenKind::RParen,
            });
            index += 1;
            continue;
        }
        let mut negated = false;
        if chars[index] == '-' && index + 1 < chars.len() && chars[index + 1] == '(' {
            tokens.push(SearchToken {
                kind: SearchTokenKind::Not,
            });
            index += 1;
            continue;
        }
        if chars[index] == '-'
            && index + 1 < chars.len()
            && !chars[index + 1].is_whitespace()
            && chars[index + 1] != '('
            && chars[index + 1] != ')'
        {
            negated = true;
            index += 1;
        }
        let mut text = String::new();
        let mut quoted = false;
        while index < chars.len()
            && !chars[index].is_whitespace()
            && chars[index] != '('
            && chars[index] != ')'
        {
            if chars[index] == '"' {
                quoted = true;
                index += 1;
                while index < chars.len() {
                    if chars[index] == '\\' && index + 1 < chars.len() {
                        text.push(chars[index + 1]);
                        index += 2;
                    } else if chars[index] == '"' {
                        index += 1;
                        break;
                    } else {
                        text.push(chars[index]);
                        index += 1;
                    }
                }
            } else if chars[index] == '/'
                && (text.is_empty()
                    || text.ends_with(':')
                    || text.eq_ignore_ascii_case("match-case:")
                    || text.eq_ignore_ascii_case("ignore-case:"))
            {
                if let Some(end) = regex_literal_scan(&chars, index) {
                    text.extend(chars[index..end].iter());
                    index = end;
                    continue;
                }
                text.push(chars[index]);
                index += 1;
            } else if chars[index] == '\\' && index + 1 < chars.len() {
                text.push(chars[index + 1]);
                index += 2;
            } else {
                text.push(chars[index]);
                index += 1;
            }
        }
        if !text.is_empty() {
            tokens.push(SearchToken {
                kind: SearchTokenKind::Word {
                    text,
                    quoted,
                    negated,
                },
            });
        }
    }
    tokens
}

fn regex_literal_parts(value: &str) -> Option<(String, String)> {
    let chars: Vec<char> = value.chars().collect();
    let end = regex_literal_scan(&chars, 0)?;
    if end != chars.len() {
        return None;
    }
    let mut pattern = String::new();
    let mut index = 1usize;
    let mut in_class = false;
    while index < chars.len() {
        let character = chars[index];
        if character == '\\' && index + 1 < chars.len() {
            if chars[index + 1] == '/' {
                pattern.push('/');
            } else {
                pattern.push(character);
                pattern.push(chars[index + 1]);
            }
            index += 2;
            continue;
        }
        if character == '[' && !in_class {
            in_class = true;
        } else if character == ']' && in_class {
            in_class = false;
        } else if character == '/' && !in_class {
            let flags: String = chars[index + 1..].iter().collect();
            if pattern.is_empty() {
                return None;
            }
            return Some((pattern, flags));
        }
        pattern.push(character);
        index += 1;
    }
    None
}

type SearchRegexCache = Mutex<HashMap<(String, bool), Option<Regex>>>;

fn regex_for_token(value: &str, match_case: bool) -> Option<Regex> {
    if !value.starts_with('/') {
        return None;
    }
    static CACHE: OnceLock<SearchRegexCache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (value.to_string(), match_case);
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(&key) {
            return cached.clone();
        }
    }
    let compiled = regex_literal_parts(value).and_then(|(pattern, flags)| {
        let mut builder = regex::RegexBuilder::new(&pattern);
        builder
            .case_insensitive(!match_case || flags.contains('i'))
            .multi_line(flags.contains('m'))
            .dot_matches_new_line(flags.contains('s'))
            .ignore_whitespace(flags.contains('x'))
            .swap_greed(flags.contains('U'))
            .size_limit(2 * 1024 * 1024);
        builder.build().ok()
    });
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 128 {
            guard.clear();
        }
        guard.insert(key, compiled.clone());
    }
    compiled
}

fn is_regex_literal(value: &str) -> bool {
    if !value.starts_with('/') {
        return false;
    }
    let chars: Vec<char> = value.chars().collect();
    regex_literal_scan(&chars, 0).is_some_and(|end| end == chars.len())
}

struct SearchParser {
    tokens: Vec<SearchToken>,
    index: usize,
}

impl SearchParser {
    fn peek(&self) -> Option<&SearchTokenKind> {
        self.tokens.get(self.index).map(|token| &token.kind)
    }

    fn next(&mut self) -> Option<SearchTokenKind> {
        let token = self.tokens.get(self.index).map(|token| token.kind.clone());
        if token.is_some() {
            self.index += 1;
        }
        token
    }

    fn parse_or(&mut self, depth: usize) -> Option<SearchExpr> {
        if depth > 32 {
            return None;
        }
        let mut branches = vec![self.parse_and(depth + 1)?];
        loop {
            match self.peek() {
                Some(SearchTokenKind::Word {
                    text,
                    quoted: false,
                    negated: false,
                }) if text.eq_ignore_ascii_case("or") || text == "|" => {
                    self.next();
                }
                _ => break,
            }
            branches.push(self.parse_and(depth + 1)?);
        }
        if branches.len() == 1 {
            Some(
                branches
                    .pop()
                    .unwrap_or_else(|| SearchExpr::And(Vec::new())),
            )
        } else {
            Some(SearchExpr::Or(branches))
        }
    }

    fn parse_and(&mut self, depth: usize) -> Option<SearchExpr> {
        let mut branches = Vec::new();
        loop {
            match self.peek() {
                None | Some(SearchTokenKind::RParen) => break,
                Some(SearchTokenKind::Word {
                    text,
                    quoted: false,
                    negated: false,
                }) if text.eq_ignore_ascii_case("or") || text == "|" => break,
                Some(SearchTokenKind::Word {
                    text,
                    quoted: false,
                    negated: false,
                }) if text.eq_ignore_ascii_case("and") => {
                    self.next();
                    continue;
                }
                _ => {}
            }
            branches.push(self.parse_unary(depth + 1)?);
        }
        if branches.is_empty() {
            None
        } else if branches.len() == 1 {
            branches.pop()
        } else {
            Some(SearchExpr::And(branches))
        }
    }

    fn parse_unary(&mut self, depth: usize) -> Option<SearchExpr> {
        if depth > 32 {
            return None;
        }
        match self.next()? {
            SearchTokenKind::LParen => {
                let expr = self.parse_or(depth + 1)?;
                match self.next()? {
                    SearchTokenKind::RParen => Some(expr),
                    _ => None,
                }
            }
            SearchTokenKind::RParen => None,
            SearchTokenKind::Not => Some(SearchExpr::Not(Box::new(self.parse_unary(depth + 1)?))),
            SearchTokenKind::Word {
                text,
                quoted,
                negated,
            } => {
                let mut field = SearchField::Any;
                let mut value = text;
                let mut scope = None;
                let split_value = value.clone();
                if let Some((prefix, rest)) = split_value.split_once(':') {
                    let lower_prefix = prefix.to_ascii_lowercase();
                    let mapped_scope = match lower_prefix.as_str() {
                        "line" => Some(SearchScope::Line),
                        "block" => Some(SearchScope::Block),
                        "section" => Some(SearchScope::Section),
                        _ => None,
                    };
                    if let Some(mapped_scope) = mapped_scope {
                        if rest.is_empty() && matches!(self.peek(), Some(SearchTokenKind::LParen)) {
                            self.next();
                            let inner = self.parse_or(depth + 1)?;
                            match self.next()? {
                                SearchTokenKind::RParen => {}
                                _ => return None,
                            }
                            let term = SearchExpr::Scoped(
                                mapped_scope,
                                Box::new(scope_terms_to_content(inner)),
                            );
                            return Some(if negated {
                                SearchExpr::Not(Box::new(term))
                            } else {
                                term
                            });
                        }
                        if rest.is_empty() {
                            // Keep a lone `line:` harmless instead of consuming
                            // the rest of the query as a malformed group.
                            let term = SearchExpr::Term(field, value);
                            return Some(if negated {
                                SearchExpr::Not(Box::new(term))
                            } else {
                                term
                            });
                        }
                        scope = Some(mapped_scope);
                        value = rest.to_string();
                    }
                    let mapped = match lower_prefix.as_str() {
                        "file" => Some(SearchField::File),
                        "path" => Some(SearchField::Path),
                        "tag" => Some(SearchField::Tag),
                        "content" => Some(SearchField::Content),
                        "task" => Some(SearchField::Task),
                        "task-todo" => Some(SearchField::TaskTodo),
                        "task-done" => Some(SearchField::TaskDone),
                        _ => None,
                    };
                    if let Some(mapped) = mapped {
                        field = mapped;
                        value = rest.to_string();
                    }
                }
                if let Some(scope) = scope {
                    let term = SearchExpr::Scoped(
                        scope,
                        Box::new(SearchExpr::Term(SearchField::Content, value)),
                    );
                    return Some(if negated {
                        SearchExpr::Not(Box::new(term))
                    } else {
                        term
                    });
                }
                if field == SearchField::Tag && !is_regex_literal(&value) {
                    value = value.trim_start_matches('#').to_lowercase();
                }
                if quoted && value.is_empty() {
                    return None;
                }
                let term = SearchExpr::Term(field, value);
                if negated {
                    Some(SearchExpr::Not(Box::new(term)))
                } else {
                    Some(term)
                }
            }
        }
    }
}

fn scope_terms_to_content(expr: SearchExpr) -> SearchExpr {
    match expr {
        SearchExpr::And(items) => {
            SearchExpr::And(items.into_iter().map(scope_terms_to_content).collect())
        }
        SearchExpr::Or(items) => {
            SearchExpr::Or(items.into_iter().map(scope_terms_to_content).collect())
        }
        SearchExpr::Not(inner) => SearchExpr::Not(Box::new(scope_terms_to_content(*inner))),
        SearchExpr::Scoped(scope, inner) => {
            SearchExpr::Scoped(scope, Box::new(scope_terms_to_content(*inner)))
        }
        SearchExpr::Term(SearchField::Any, value) => SearchExpr::Term(SearchField::Content, value),
        other => other,
    }
}

fn collect_search_terms(expr: &SearchExpr, terms: &mut Vec<String>) {
    match expr {
        SearchExpr::And(items) | SearchExpr::Or(items) => {
            for item in items {
                collect_search_terms(item, terms);
            }
        }
        SearchExpr::Not(inner) => collect_search_terms(inner, terms),
        SearchExpr::Scoped(_, inner) => collect_search_terms(inner, terms),
        SearchExpr::Term(field, value) => {
            if value.is_empty() || is_regex_literal(value) {
                return;
            }
            if *field == SearchField::Tag {
                if !terms.iter().any(|existing| existing == value) {
                    terms.push(value.clone());
                }
                return;
            }
            if !terms.iter().any(|existing| existing == value) {
                terms.push(value.clone());
            }
        }
    }
}

fn parse_search_query(query: &str) -> ParsedSearch {
    let tokens = tokenize_search_query(query);
    let mut filtered = Vec::new();
    let mut match_case = false;
    let mut had_mode = false;
    for token in tokens {
        if let SearchTokenKind::Word {
            text,
            quoted,
            negated: false,
        } = &token.kind
        {
            let lower = text.to_ascii_lowercase();
            if !*quoted && (lower == "match-case" || lower == "ignore-case") {
                had_mode = true;
                match_case = lower == "match-case";
                continue;
            }
            if let Some((name, _)) = lower.split_once(':') {
                if name == "match-case" || name == "ignore-case" {
                    let (_, raw_value) = text.split_once(':').unwrap_or(("", ""));
                    let truth = match raw_value.trim().to_ascii_lowercase().as_str() {
                        "" | "true" | "yes" | "on" | "1" => Some(true),
                        "false" | "no" | "off" | "0" => Some(false),
                        _ => None,
                    };
                    if let Some(truth) = truth {
                        if !*quoted {
                            had_mode = true;
                            match_case = if name == "match-case" { truth } else { !truth };
                            continue;
                        }
                    } else {
                        had_mode = true;
                        match_case = name == "match-case";
                        if !raw_value.is_empty() {
                            filtered.push(SearchToken {
                                kind: SearchTokenKind::Word {
                                    text: raw_value.to_string(),
                                    quoted: false,
                                    negated: false,
                                },
                            });
                        }
                        continue;
                    }
                }
            }
        }
        filtered.push(token);
    }
    let mut parser = SearchParser {
        tokens: filtered,
        index: 0,
    };
    let mut expr = parser.parse_or(0);
    if parser.index < parser.tokens.len() {
        expr = None;
    }
    if expr.is_none() && !query.trim().is_empty() && !had_mode {
        expr = Some(SearchExpr::Term(SearchField::Any, query.trim().to_string()));
    }
    let mut terms = Vec::new();
    if let Some(expr) = &expr {
        collect_search_terms(expr, &mut terms);
    }
    ParsedSearch {
        expr,
        match_case,
        terms,
    }
}
fn wildcard_match(pattern: &str, text: &str, match_case: bool) -> bool {
    if !pattern.contains(['*', '?']) {
        return text.contains(pattern);
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let mut previous = vec![false; text.len() + 1];
    previous[0] = true;
    for token in pattern {
        let mut current = vec![false; text.len() + 1];
        if token == '*' {
            current[0] = previous[0];
            for index in 1..=text.len() {
                current[index] = previous[index] || current[index - 1];
            }
        } else {
            for index in 1..=text.len() {
                current[index] = previous[index - 1]
                    && (token == '?'
                        || if match_case {
                            token == text[index - 1]
                        } else {
                            token.eq_ignore_ascii_case(&text[index - 1])
                        });
            }
        }
        previous = current;
    }
    previous[text.len()]
}

fn wildcard_contains(pattern: &str, text: &str, match_case: bool) -> bool {
    let wrapped = format!("*{}*", pattern);
    wildcard_match(&wrapped, text, match_case)
}

fn find_term_hits(haystack: &str, needle: &str, limit: usize) -> Option<(Option<usize>, i64)> {
    if needle.is_empty() || limit == 0 {
        return None;
    }
    let mut matches = haystack.match_indices(needle);
    let (first, _) = matches.next()?;
    let mut count = 1i64;
    for _ in matches.take(limit.saturating_sub(1)) {
        count += 1;
    }
    Some((Some(first), count))
}

#[derive(Clone, Copy)]
struct SearchMatch {
    score: i64,
    earliest_body: Option<usize>,
}

fn evaluate_search_term_in(
    entry: &SearchEntry,
    field: SearchField,
    value: &str,
    match_case: bool,
    body: &str,
    body_offset: usize,
) -> Option<SearchMatch> {
    let title = if match_case {
        entry.title.as_ref()
    } else {
        entry.title_lower.as_ref()
    };
    let path = if match_case {
        entry.path.as_ref()
    } else {
        entry.path_lower.as_ref()
    };
    let mut score = 0i64;
    let mut matched = false;
    let mut earliest_body = None;

    if let Some(regex) = regex_for_token(value, match_case) {
        match field {
            SearchField::Any | SearchField::Content | SearchField::File | SearchField::Path => {
                if (field == SearchField::Any || field == SearchField::File)
                    && regex.is_match(title)
                {
                    score += 140;
                    matched = true;
                }
                if (field == SearchField::Any
                    || field == SearchField::Path
                    || field == SearchField::File)
                    && regex.is_match(path)
                {
                    score += 45;
                    matched = true;
                }
                if field == SearchField::Any || field == SearchField::Content {
                    if let Some((position, count)) = find_regex_hits(&regex, body, 25) {
                        score += 12 + count * 4;
                        earliest_body = position.map(|offset| body_offset + offset);
                        matched = true;
                    }
                }
            }
            SearchField::Tag => {
                if entry.tags.iter().any(|tag| regex.is_match(tag)) {
                    score += 60;
                    matched = true;
                }
            }
            SearchField::Task | SearchField::TaskTodo | SearchField::TaskDone => {
                let mut hits = 0i64;
                for task in entry.tasks.iter() {
                    if field == SearchField::TaskTodo && task.done {
                        continue;
                    }
                    if field == SearchField::TaskDone && !task.done {
                        continue;
                    }
                    let task_text = if match_case {
                        task.text.as_str()
                    } else {
                        task.text_lower.as_str()
                    };
                    if regex.is_match(task_text) {
                        hits += 1;
                    }
                }
                if hits > 0 {
                    score += 35 + hits.min(25) * 4;
                    matched = true;
                }
            }
        }
        return matched.then_some(SearchMatch {
            score,
            earliest_body,
        });
    }

    let needle = if match_case {
        value.to_string()
    } else {
        value.to_lowercase()
    };
    match field {
        SearchField::Any | SearchField::Content | SearchField::File | SearchField::Path => {
            let wildcard = needle.contains(['*', '?']);
            if (field == SearchField::Any || field == SearchField::File)
                && ((wildcard && wildcard_match(&needle, title, match_case))
                    || (!wildcard && !needle.is_empty() && title.contains(&needle)))
            {
                score += 140;
                matched = true;
            }
            if (field == SearchField::Any
                || field == SearchField::Path
                || field == SearchField::File)
                && ((wildcard && wildcard_match(&needle, path, match_case))
                    || (!wildcard && !needle.is_empty() && path.contains(&needle)))
            {
                score += 45;
                matched = true;
            }
            if field == SearchField::Any || field == SearchField::Content {
                if wildcard {
                    if wildcard_contains(&needle, body, match_case) {
                        score += 16;
                        matched = true;
                    }
                } else if let Some((position, count)) = find_term_hits(body, &needle, 25) {
                    score += 12 + count * 4;
                    earliest_body = position.map(|offset| body_offset + offset);
                    matched = true;
                }
            }
        }
        SearchField::Tag => {
            if value.is_empty() {
                if !entry.tags.is_empty() {
                    score += 60;
                    matched = true;
                }
            } else {
                let needle = value.trim_start_matches('#').to_lowercase();
                let mut hits = 0i64;
                for tag in entry.tags.iter() {
                    let hit = if needle.contains(['*', '?']) {
                        wildcard_match(&needle, tag, match_case)
                    } else {
                        tag == &needle || tag.starts_with(&format!("{}/", needle))
                    };
                    if hit {
                        hits += 1;
                    }
                }
                if hits > 0 {
                    score += 60 + hits.min(25) * 4;
                    matched = true;
                }
            }
        }
        SearchField::Task | SearchField::TaskTodo | SearchField::TaskDone => {
            let mut hits = 0i64;
            let needle = if match_case {
                value.to_string()
            } else {
                value.to_lowercase()
            };
            for task in entry.tasks.iter() {
                if field == SearchField::TaskTodo && task.done {
                    continue;
                }
                if field == SearchField::TaskDone && !task.done {
                    continue;
                }
                let task_text = if match_case {
                    task.text.as_str()
                } else {
                    task.text_lower.as_str()
                };
                let hit = if needle.is_empty() {
                    true
                } else if needle.contains(['*', '?']) {
                    wildcard_contains(&needle, task_text, match_case)
                } else {
                    task_text.contains(&needle)
                };
                if hit {
                    hits += 1;
                }
            }
            if hits > 0 {
                score += 35 + hits.min(25) * 4;
                matched = true;
            }
        }
    }
    if matched {
        Some(SearchMatch {
            score,
            earliest_body,
        })
    } else {
        None
    }
}

fn find_regex_hits(regex: &Regex, haystack: &str, limit: usize) -> Option<(Option<usize>, i64)> {
    if limit == 0 {
        return None;
    }
    let mut matches = regex.find_iter(haystack);
    let first = matches.next()?;
    let mut count = 1i64;
    for _ in matches.take(limit.saturating_sub(1)) {
        count += 1;
    }
    Some((Some(first.start()), count))
}

fn search_line_entries(body: &str) -> Vec<(usize, &str)> {
    let mut lines = Vec::new();
    let mut offset = 0usize;
    for raw in body.split_inclusive('\n') {
        let content = raw.trim_end_matches(['\r', '\n']);
        lines.push((offset, content));
        offset += raw.len();
    }
    lines
}

fn push_search_chunk<'a>(
    chunks: &mut Vec<(usize, &'a str)>,
    body: &'a str,
    start: usize,
    end: usize,
) {
    let end = end.min(body.len());
    if start >= end {
        return;
    }
    let slice = body[start..end].trim_end();
    if slice.trim().is_empty() {
        return;
    }
    chunks.push((start, slice));
}

fn line_indent(line: &str) -> usize {
    let mut indent = 0usize;
    for character in line.chars() {
        match character {
            ' ' => indent += 1,
            '\t' => indent += 4,
            _ => break,
        }
    }
    indent
}

fn setext_heading_at(lines: &[(usize, &str)], code_flags: &[bool], index: usize) -> bool {
    if index + 1 >= lines.len()
        || code_flags.get(index).copied().unwrap_or(false)
        || code_flags.get(index + 1).copied().unwrap_or(false)
    {
        return false;
    }
    let text = lines[index].1.trim();
    if text.is_empty() || text.starts_with('>') || list_item_line(text) {
        return false;
    }
    let underline = lines[index + 1].1.trim();
    (!underline.is_empty() && underline.chars().all(|character| character == '='))
        || (underline.len() >= 3 && underline.chars().all(|character| character == '-'))
}

fn scope_chunks(body: &str, scope: SearchScope) -> Vec<(usize, &str)> {
    let lines = search_line_entries(body);
    let code_flags = code_line_flags(body);
    let mut chunks: Vec<(usize, &str)> = Vec::new();
    match scope {
        SearchScope::Line => {
            for (offset, line) in &lines {
                if line.is_empty() {
                    continue;
                }
                chunks.push((*offset, *line));
            }
        }
        SearchScope::Section => {
            let mut start = 0usize;
            let mut index = 0usize;
            while index < lines.len() {
                if code_flags.get(index).copied().unwrap_or(false) {
                    index += 1;
                    continue;
                }
                let is_atx = heading_line(lines[index].1).is_some();
                let is_setext = setext_heading_at(&lines, &code_flags, index);
                if is_atx || is_setext {
                    let boundary = lines[index].0;
                    if boundary > start {
                        push_search_chunk(&mut chunks, body, start, boundary);
                    }
                    start = boundary;
                    index += if is_setext { 2 } else { 1 };
                } else {
                    index += 1;
                }
            }
            if start < body.len() {
                push_search_chunk(&mut chunks, body, start, body.len());
            }
        }
        SearchScope::Block => {
            // Fenced/indented code blocks stay intact.
            let mut index = 0usize;
            while index < lines.len() {
                if code_flags.get(index).copied().unwrap_or(false) {
                    let start_line = lines[index].0;
                    let mut end_index = index + 1;
                    while end_index < lines.len()
                        && code_flags.get(end_index).copied().unwrap_or(false)
                    {
                        end_index += 1;
                    }
                    let end = if end_index < lines.len() {
                        lines[end_index].0
                    } else {
                        body.len()
                    };
                    push_search_chunk(&mut chunks, body, start_line, end);
                    index = end_index;
                } else {
                    index += 1;
                }
            }
            // Headings are standalone blocks.
            let mut index = 0usize;
            while index < lines.len() {
                if code_flags.get(index).copied().unwrap_or(false) {
                    index += 1;
                    continue;
                }
                if heading_line(lines[index].1).is_some() {
                    let start = lines[index].0;
                    let end = if index + 1 < lines.len() {
                        lines[index + 1].0
                    } else {
                        body.len()
                    };
                    push_search_chunk(&mut chunks, body, start, end);
                    index += 1;
                    continue;
                }
                if setext_heading_at(&lines, &code_flags, index) {
                    let start = lines[index].0;
                    let end = if index + 2 < lines.len() {
                        lines[index + 2].0
                    } else {
                        body.len()
                    };
                    push_search_chunk(&mut chunks, body, start, end);
                    index += 2;
                    continue;
                }
                index += 1;
            }
            // Paragraphs separated by blank lines and block interrupts.
            let mut index = 0usize;
            while index < lines.len() {
                if code_flags.get(index).copied().unwrap_or(false)
                    || (index > 0 && setext_heading_at(&lines, &code_flags, index - 1))
                {
                    index += 1;
                    continue;
                }
                let line = lines[index].1;
                if line.trim().is_empty()
                    || heading_line(line).is_some()
                    || list_item_line(line)
                    || setext_heading_at(&lines, &code_flags, index)
                {
                    index += 1;
                    continue;
                }
                let start = lines[index].0;
                let mut end_index = index + 1;
                while end_index < lines.len() {
                    if code_flags.get(end_index).copied().unwrap_or(false) {
                        break;
                    }
                    let next = lines[end_index].1;
                    if next.trim().is_empty()
                        || heading_line(next).is_some()
                        || list_item_line(next)
                        || setext_heading_at(&lines, &code_flags, end_index)
                    {
                        break;
                    }
                    end_index += 1;
                }
                let end = if end_index < lines.len() {
                    lines[end_index].0
                } else {
                    body.len()
                };
                push_search_chunk(&mut chunks, body, start, end);
                index = end_index;
            }
            // Every list item is a block including its nested children.
            for item_index in 0..lines.len() {
                if code_flags.get(item_index).copied().unwrap_or(false)
                    || !list_item_line(lines[item_index].1)
                {
                    continue;
                }
                let indent = line_indent(lines[item_index].1);
                let start = lines[item_index].0;
                let mut end_index = item_index + 1;
                while end_index < lines.len() {
                    let current = lines[end_index].1;
                    if current.trim().is_empty() {
                        let mut next_nonblank = end_index + 1;
                        while next_nonblank < lines.len()
                            && lines[next_nonblank].1.trim().is_empty()
                        {
                            next_nonblank += 1;
                        }
                        if next_nonblank < lines.len()
                            && line_indent(lines[next_nonblank].1) > indent
                        {
                            end_index = next_nonblank;
                            continue;
                        }
                        break;
                    }
                    if code_flags.get(end_index).copied().unwrap_or(false) {
                        if line_indent(current) > indent {
                            end_index += 1;
                            continue;
                        }
                        break;
                    }
                    if heading_line(current).is_some() && line_indent(current) <= indent {
                        break;
                    }
                    if list_item_line(current) && line_indent(current) <= indent {
                        break;
                    }
                    if line_indent(current) <= indent && starts_block_interrupt(current) {
                        break;
                    }
                    end_index += 1;
                }
                let end = if end_index < lines.len() {
                    lines[end_index].0
                } else {
                    body.len()
                };
                push_search_chunk(&mut chunks, body, start, end);
            }
        }
    }
    chunks.sort_by_key(|(offset, text)| (*offset, text.len()));
    chunks.dedup_by(|left, right| left.0 == right.0 && left.1.len() == right.1.len());
    chunks
}

fn entry_body(entry: &SearchEntry, match_case: bool) -> &str {
    if match_case {
        entry.body.as_ref()
    } else {
        entry.body_lower.as_ref()
    }
}

fn evaluate_search_expr_in(
    entry: &SearchEntry,
    expr: &SearchExpr,
    match_case: bool,
    body: &str,
    body_offset: usize,
) -> Option<SearchMatch> {
    match expr {
        SearchExpr::And(items) => {
            let mut score = 0i64;
            let mut earliest_body = None;
            for item in items {
                let result = evaluate_search_expr_in(entry, item, match_case, body, body_offset)?;
                score += result.score;
                if let Some(position) = result.earliest_body {
                    earliest_body =
                        Some(earliest_body.map_or(position, |old: usize| old.min(position)));
                }
            }
            Some(SearchMatch {
                score,
                earliest_body,
            })
        }
        SearchExpr::Or(items) => {
            let mut best: Option<SearchMatch> = None;
            for item in items {
                if let Some(result) =
                    evaluate_search_expr_in(entry, item, match_case, body, body_offset)
                {
                    let replace = best.is_none_or(|current| result.score > current.score);
                    if replace {
                        best = Some(result);
                    }
                }
            }
            best
        }
        SearchExpr::Not(inner) => {
            if evaluate_search_expr_in(entry, inner, match_case, body, body_offset).is_some() {
                None
            } else {
                Some(SearchMatch {
                    score: 0,
                    earliest_body: None,
                })
            }
        }
        SearchExpr::Scoped(scope, inner) => {
            let mut best: Option<SearchMatch> = None;
            for (offset, chunk) in scope_chunks(body, *scope) {
                if let Some(result) =
                    evaluate_search_expr_in(entry, inner, match_case, chunk, body_offset + offset)
                {
                    let replace = best
                        .as_ref()
                        .is_none_or(|current| result.score > current.score);
                    if replace {
                        best = Some(result);
                    }
                }
            }
            best
        }
        SearchExpr::Term(field, value) => {
            evaluate_search_term_in(entry, *field, value, match_case, body, body_offset)
        }
    }
}

fn evaluate_search_expr(
    entry: &SearchEntry,
    expr: &SearchExpr,
    match_case: bool,
) -> Option<SearchMatch> {
    let body = entry_body(entry, match_case);
    evaluate_search_expr_in(entry, expr, match_case, body, 0)
}

fn search_snapshot_json(root: &Path, snapshot: &VaultSnapshot, query: &str) -> String {
    let parsed_query = parse_search_query(query);
    let mut ranked: Vec<(i64, usize, Option<usize>, usize)> = Vec::new();
    if let Some(expr) = &parsed_query.expr {
        for (entry_index, entry) in snapshot.search.iter().enumerate() {
            if let Some(result) = evaluate_search_expr(entry, expr, parsed_query.match_case) {
                ranked.push((
                    result.score,
                    entry.file_index,
                    result.earliest_body,
                    entry_index,
                ));
            }
        }
    }
    // Rank before formatting snippets/JSON so broad queries only build the
    // 60 result objects that are actually returned.
    ranked.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    ranked.truncate(60);
    let mut results = Vec::with_capacity(ranked.len());
    for &(_, file_index, earliest_body, entry_index) in &ranked {
        let Some(entry) = snapshot.search.get(entry_index) else {
            continue;
        };
        let Some(path) = snapshot.index.files.get(file_index) else {
            continue;
        };
        let relative = path
            .strip_prefix(root)
            .map(normalized_rel)
            .unwrap_or_default();
        let title = stem_title(path);
        let mut snippet = snippet_around_mode(&entry.body, earliest_body, !parsed_query.match_case);
        if snippet.is_empty() {
            snippet = relative.clone();
        }
        results.push(format!(
            "{{\"title\":{},\"path\":{},\"route\":{},\"snippet\":{}}}",
            json_string(&title),
            json_string(&relative),
            json_string(&format!("/note/{}", url_path(&relative))),
            json_string(&snippet)
        ));
    }
    let mut output = String::from("{\"query\":");
    output.push_str(&json_string(query));
    output.push_str(",\"terms\":[");
    for (index, term) in parsed_query.terms.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str(&json_string(term));
    }
    output.push_str("],\"results\":[");
    for (index, item) in results.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str(item);
    }
    output.push_str("]}");
    output
}
fn qr_svg_for(text: &str) -> Option<String> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M)
        .or_else(|_| QrCode::new(text.as_bytes()))
        .ok()?;
    let width = code.width();
    let quiet = 4usize;
    let size = width + quiet * 2;
    let mut path = String::new();
    for (index, color) in code.to_colors().into_iter().enumerate() {
        if color == Color::Dark {
            let x = index % width + quiet;
            let y = index / width + quiet;
            let _ = write!(path, "M{x} {y}h1v1h-1z");
        }
    }
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" shape-rendering=\"crispEdges\" role=\"img\" aria-label=\"QR code\"><rect width=\"{size}\" height=\"{size}\" fill=\"#fff\"/><path d=\"{path}\" fill=\"#000\"/></svg>"
    ))
}

fn qr_terminal_for(text: &str) -> Option<String> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M)
        .or_else(|_| QrCode::new(text.as_bytes()))
        .ok()?;
    let width = code.width();
    let quiet = 4usize;
    let size = width + quiet * 2;
    let colors = code.to_colors();
    let is_dark = |x: usize, y: usize| -> bool {
        if x < quiet || y < quiet || x >= quiet + width || y >= quiet + width {
            return false;
        }
        colors[(y - quiet) * width + (x - quiet)] == Color::Dark
    };
    let rows = size.div_ceil(2);
    let mut output = String::new();
    for row in 0..rows {
        if row > 0 {
            output.push('\n');
        }
        let top_y = row * 2;
        let bottom_y = top_y + 1;
        for x in 0..size {
            let top = top_y < size && is_dark(x, top_y);
            let bottom = bottom_y < size && is_dark(x, bottom_y);
            output.push(match (top, bottom) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
    }
    Some(output)
}

fn terminal_qr_error(qr_requested: bool, allow_lan: bool) -> Option<&'static str> {
    (qr_requested && !allow_lan)
        .then_some("Error: --qr requires --lan so a LAN URL is available for the QR code.")
}

fn should_print_terminal_qr(
    lan_available: bool,
    qr_requested: bool,
    stdout_is_terminal: bool,
) -> bool {
    lan_available && (qr_requested || stdout_is_terminal)
}

fn network_info_json(state: &AppState) -> String {
    let local = state
        .local_url
        .read()
        .map(|value| value.clone())
        .unwrap_or_default();
    let lan = state.lan_url.read().ok().and_then(|value| value.clone());
    format!(
        "{{\"localUrl\":{},\"lanUrl\":{},\"readOnly\":{},\"allowRemoteWrite\":{}}}",
        json_string(&local),
        lan.as_deref()
            .map(json_string)
            .unwrap_or_else(|| "null".into()),
        if state.read_only { "true" } else { "false" },
        if state.allow_remote_write {
            "true"
        } else {
            "false"
        }
    )
}

fn qr_target(state: &AppState) -> Option<String> {
    state
        .lan_url
        .read()
        .ok()
        .and_then(|value| value.clone())
        .filter(|value| !value.is_empty())
}

fn claim_startup_qr(state: &AppState) -> bool {
    if qr_target(state).is_none() {
        return false;
    }
    !state.startup_qr_shown.swap(true, Ordering::AcqRel)
}

fn startup_qr_json(state: &AppState) -> &'static str {
    if claim_startup_qr(state) {
        "{\"show\":true}"
    } else {
        "{\"show\":false}"
    }
}

fn query_parameter_present(query: &str, wanted: &str) -> bool {
    query
        .split('&')
        .any(|pair| pair.split_once('=').map(|(key, _)| key).unwrap_or(pair) == wanted)
}

fn qr_download_relative(root: &Path, decoded: &str) -> Option<String> {
    if decoded.is_empty() || decoded.starts_with('/') || decoded.starts_with('\\') {
        return None;
    }
    let relative = Path::new(decoded);
    if relative.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return None;
    }
    let mut clean = PathBuf::new();
    for component in relative.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(value) => clean.push(value),
            _ => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        return None;
    }
    let canonical_root = root.canonicalize().ok()?;
    let canonical = root.join(&clean).canonicalize().ok()?;
    if !canonical.starts_with(&canonical_root) || canonical == canonical_root {
        return None;
    }
    if !canonical.is_file() {
        return None;
    }
    Some(normalized_rel(&clean))
}

fn qr_svg_target(state: &AppState, query: &str) -> Option<String> {
    let lan = qr_target(state)?;
    if !query_parameter_present(query, "download") {
        return Some(lan);
    }
    let decoded = parse_query_parameter(query, "download")?;
    let relative = qr_download_relative(&state.root, &decoded)?;
    Some(format!("{lan}download/{}", url_path(&relative)))
}

fn tags_snapshot_json(snapshot: &VaultSnapshot) -> String {
    let mut output = String::from("{\"tags\":[");
    for (index, (tag, count)) in snapshot.tags.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        let _ = write!(
            output,
            "{{\"tag\":{},\"count\":{}}}",
            json_string(tag),
            count
        );
    }
    output.push_str("]}");
    output
}

fn parse_query_parameter(query: &str, wanted: &str) -> Option<String> {
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key == wanted {
            let replaced = value.replace('+', " ");
            let decoded = percent_decode_str(&replaced).decode_utf8().ok()?;
            return Some(decoded.into_owned());
        }
    }
    None
}

fn clear_note_cache(state: &AppState) {
    if let Ok(mut cache) = state.note_cache.lock() {
        cache.entries.clear();
        cache.oldest.clear();
        cache.bytes = 0;
    }
}

fn clear_archive_jobs(state: &AppState) {
    if let Ok(mut jobs) = state.archive_jobs.lock() {
        let removed: Vec<_> = jobs.drain().map(|(_, job)| job).collect();
        for job in removed {
            if let Ok(mut progress) = job.lock() {
                progress.cancel_requested = true;
                let _ = fs::remove_file(&progress.path);
            }
        }
    }
}

fn rebuild_snapshot(state: &AppState, bump_revision: bool, force: bool) -> bool {
    let _guard = state
        .refresh_lock
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let previous = state.snapshot();
    let (files, stamps, dirs) = scan_vault_tree(&state.root);
    if !force
        && previous.ready
        && previous.stamps == stamps
        && previous.index.files == files
        && previous.dirs == dirs
    {
        return false;
    }
    let file_set_same = previous.index.files == files;
    let tree_same = file_set_same && previous.dirs == dirs;
    if !file_set_same {
        // Rendered notes can contain resolved wikilinks/embeds whose targets
        // depend on the file set, so adding/removing files must invalidate the
        // note cache even when the cached note itself is unchanged.
        clear_note_cache(state);
    }
    let index = if file_set_same {
        Arc::clone(&previous.index)
    } else {
        Arc::new(VaultIndex::from_files(&state.root, &files))
    };
    let nav_html = if tree_same {
        Arc::clone(&previous.nav_html)
    } else {
        Arc::from(nav(&state.root, Path::new("")))
    };
    let (by_target, by_source, search, frontmatter, file_tags) = {
        let mut cache = state
            .parsed_notes
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut next = HashMap::with_capacity(files.len());
        for (path, &stamp) in files.iter().zip(stamps.iter()) {
            if !is_markdown(path) {
                continue;
            }
            if let Some(existing) = cache.remove(path) {
                if existing.stamp == stamp {
                    next.insert(path.clone(), existing);
                    continue;
                }
            }
            let Ok(source) = fs::read_to_string(path) else {
                continue;
            };
            next.insert(path.clone(), parse_note(&state.root, path, stamp, &source));
        }
        *cache = next;
        build_snapshot_links(&state.root, &index, &cache)
    };
    let tags = build_tag_index(&search);
    let revision = if bump_revision {
        previous.revision.saturating_add(1)
    } else {
        previous.revision
    };
    let snapshot = Arc::new(VaultSnapshot {
        index,
        nav_html,
        stamps,
        dirs,
        by_target,
        by_source,
        search,
        tags,
        frontmatter,
        file_tags,
        graph_json: OnceLock::new(),
        ready: true,
        revision,
    });
    *state
        .vault
        .write()
        .unwrap_or_else(|error| error.into_inner()) = snapshot;
    if !file_set_same {
        // Catch any render that started with the previous snapshot and
        // inserted into the cache while the replacement was being built.
        clear_note_cache(state);
    }
    state.revision.store(revision, Ordering::Release);
    true
}

/// Fast path for saving an existing note: update only that note's parsed links
/// and search text, reusing the vault index, navigator HTML, and all other
/// parsed note cache entries without rescanning the filesystem.
fn refresh_after_save(state: &AppState, path: &Path) {
    let guard = state
        .refresh_lock
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let previous = state.snapshot();
    let Some(file_index) = index_of_path(&state.root, &previous.index, path) else {
        drop(guard);
        rebuild_snapshot(state, true, true);
        return;
    };
    if !previous.ready {
        drop(guard);
        rebuild_snapshot(state, true, true);
        return;
    }
    let Ok(metadata) = fs::metadata(path) else {
        drop(guard);
        rebuild_snapshot(state, true, true);
        return;
    };
    let Ok(source) = fs::read_to_string(path) else {
        drop(guard);
        rebuild_snapshot(state, true, true);
        return;
    };
    let stamp = FileStamp::from_metadata(&metadata);
    {
        let mut cache = state
            .parsed_notes
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        cache.insert(
            path.to_path_buf(),
            parse_note(&state.root, path, stamp, &source),
        );
    }
    let mut stamps = previous.stamps.clone();
    if let Some(slot) = stamps.get_mut(file_index) {
        *slot = stamp;
    }
    let (by_target, by_source, search, frontmatter, file_tags) = {
        let cache = state
            .parsed_notes
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        build_snapshot_links(&state.root, &previous.index, &cache)
    };
    let tags = build_tag_index(&search);
    let revision = previous.revision.saturating_add(1);
    let snapshot = Arc::new(VaultSnapshot {
        index: Arc::clone(&previous.index),
        nav_html: Arc::clone(&previous.nav_html),
        stamps,
        dirs: previous.dirs.clone(),
        by_target,
        by_source,
        search,
        tags,
        frontmatter,
        file_tags,
        graph_json: OnceLock::new(),
        ready: true,
        revision,
    });
    *state
        .vault
        .write()
        .unwrap_or_else(|error| error.into_inner()) = snapshot;
    state.revision.store(revision, Ordering::Release);
}

fn parse_watch_interval(value: Option<&str>) -> u64 {
    value
        .and_then(|text| text.trim().parse::<u64>().ok())
        .map(|milliseconds| milliseconds.max(100))
        .unwrap_or(1000)
}

fn spawn_vault_watcher(state: &Arc<AppState>) {
    let weak = Arc::downgrade(state);
    let interval = parse_watch_interval(env::var("VAULTLITE_WATCH_MS").ok().as_deref());
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(interval));
        let Some(state) = weak.upgrade() else {
            break;
        };
        cleanup_archive_jobs(&state);
        if !state.snapshot().ready {
            continue;
        }
        if rebuild_snapshot(&state, true, false) {
            eprintln!("Vault changes detected; index updated");
        }
    });
}

fn build_app_state(
    root: PathBuf,
    index_page: Option<PathBuf>,
    read_only: bool,
    allow_remote_write: bool,
) -> Arc<AppState> {
    let token = session_token();
    let config_json = UiConfig::load().to_json_with_options_full(
        &vault_name(&root),
        &token,
        read_only,
        allow_remote_write,
    );
    build_app_state_with_full_options(
        root,
        index_page,
        token,
        config_json,
        read_only,
        allow_remote_write,
    )
}

#[cfg(test)]
fn empty_app_state(
    root: PathBuf,
    index_page: Option<PathBuf>,
    token: String,
    config_json: String,
) -> Arc<AppState> {
    empty_app_state_with_options(root, index_page, token, config_json, false)
}

#[cfg(test)]
fn empty_app_state_with_options(
    root: PathBuf,
    index_page: Option<PathBuf>,
    token: String,
    config_json: String,
    read_only: bool,
) -> Arc<AppState> {
    empty_app_state_with_full_options(root, index_page, token, config_json, read_only, false)
}

fn empty_app_state_with_full_options(
    root: PathBuf,
    index_page: Option<PathBuf>,
    token: String,
    config_json: String,
    read_only: bool,
    allow_remote_write: bool,
) -> Arc<AppState> {
    let (files, stamps, dirs) = scan_vault_tree(&root);
    let index = VaultIndex::from_files(&root, &files);
    let nav_html = nav(&root, Path::new(""));
    let snapshot = Arc::new(VaultSnapshot::empty(index, nav_html, stamps, dirs));
    let frontmatter_cache = FrontmatterCache {
        limit: env_cache_limit("VAULTLITE_FRONTMATTER_CACHE_MB", FRONTMATTER_CACHE_LIMIT),
        ..FrontmatterCache::default()
    };
    Arc::new(AppState {
        root,
        vault: RwLock::new(snapshot),
        index_page,
        read_only,
        allow_remote_write,
        note_cache: Mutex::new(NoteCache::default()),
        note_cache_limit: env_cache_limit("VAULTLITE_NOTE_CACHE_MB", 8 * 1024 * 1024),
        frontmatter_cache: Mutex::new(frontmatter_cache),
        parsed_notes: Mutex::new(HashMap::new()),
        archive_jobs: Mutex::new(HashMap::new()),
        search_cache: Mutex::new(HashMap::new()),
        refresh_lock: Mutex::new(()),
        save_lock: Mutex::new(()),
        revision: AtomicU64::new(0),
        config_json: RwLock::new(Arc::from(config_json)),
        local_url: RwLock::new(String::new()),
        lan_url: RwLock::new(None),
        startup_qr_shown: AtomicBool::new(false),
        token,
    })
}

fn build_app_state_with_full_options(
    root: PathBuf,
    index_page: Option<PathBuf>,
    token: String,
    config_json: String,
    read_only: bool,
    allow_remote_write: bool,
) -> Arc<AppState> {
    let state = empty_app_state_with_full_options(
        root,
        index_page,
        token,
        config_json,
        read_only,
        allow_remote_write,
    );
    let initial = Arc::clone(&state);
    thread::spawn(move || {
        if rebuild_snapshot(&initial, false, true) {
            eprintln!("Backlink index ready");
        }
    });
    spawn_vault_watcher(&state);
    state
}

fn set_server_urls(state: &AppState, local_url: String, lan_url: Option<String>) {
    if let Ok(mut local) = state.local_url.write() {
        *local = local_url;
    }
    if let Ok(mut lan) = state.lan_url.write() {
        *lan = lan_url;
    }
}

const LOCAL_GRAPH_MAX_NEIGHBORS: usize = 80;

fn write_graph_node(output: &mut String, path: &Path, root: &Path) {
    let relative = path
        .strip_prefix(root)
        .map(normalized_rel)
        .unwrap_or_default();
    let title = if is_markdown(path) {
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let _ = write!(
        output,
        "{{\"title\":\"{}\",\"path\":\"{}\"}}",
        config::json_escape(&title),
        config::json_escape(&relative)
    );
}

#[cfg(test)]
fn build_local_graph_json(
    root: &Path,
    index: &VaultIndex,
    by_target: &HashMap<usize, Vec<usize>>,
    by_source: &HashMap<usize, Vec<usize>>,
    path: &Path,
) -> String {
    build_local_graph_json_depth(root, index, by_target, by_source, path, 1)
}

fn build_local_graph_json_depth(
    root: &Path,
    index: &VaultIndex,
    by_target: &HashMap<usize, Vec<usize>>,
    by_source: &HashMap<usize, Vec<usize>>,
    path: &Path,
    depth: usize,
) -> String {
    let center_index = index_of_path(root, index, path);
    let depth = depth.clamp(1, 3);
    let mut neighbor_indices = Vec::new();
    let mut seen = HashSet::new();
    if let Some(center) = center_index {
        seen.insert(center);
        let mut queue: VecDeque<(usize, usize)> = VecDeque::new();
        queue.push_back((center, 0));
        while let Some((current, current_depth)) = queue.pop_front() {
            if current_depth >= depth || neighbor_indices.len() >= LOCAL_GRAPH_MAX_NEIGHBORS {
                continue;
            }
            let mut connected: Vec<usize> = Vec::new();
            if let Some(targets) = by_source.get(&current) {
                connected.extend(targets.iter().copied());
            }
            if let Some(sources) = by_target.get(&current) {
                connected.extend(sources.iter().copied());
            }
            for neighbor in connected {
                if neighbor == center || !seen.insert(neighbor) {
                    continue;
                }
                neighbor_indices.push(neighbor);
                queue.push_back((neighbor, current_depth + 1));
                if neighbor_indices.len() >= LOCAL_GRAPH_MAX_NEIGHBORS {
                    break;
                }
            }
        }
    }
    let mut node_ids = HashMap::new();
    let mut output = String::with_capacity(128 + neighbor_indices.len() * 96);
    output.push_str("{\"nodes\":[");
    write_graph_node(&mut output, path, root);
    if let Some(center) = center_index {
        node_ids.insert(center, 0usize);
    }
    for (position, &file_index) in neighbor_indices.iter().enumerate() {
        let Some(file_path) = index.files.get(file_index) else {
            continue;
        };
        node_ids.insert(file_index, position + 1);
        output.push(',');
        write_graph_node(&mut output, file_path, root);
    }
    output.push_str("],\"links\":[");
    let mut first_link = true;
    let ordered: Vec<usize> = center_index
        .into_iter()
        .chain(neighbor_indices.iter().copied())
        .collect();
    for source in ordered {
        let Some(&source_node) = node_ids.get(&source) else {
            continue;
        };
        let Some(targets) = by_source.get(&source) else {
            continue;
        };
        for &target in targets {
            let Some(&target_node) = node_ids.get(&target) else {
                continue;
            };
            if !first_link {
                output.push(',');
            }
            first_link = false;
            let _ = write!(output, "[{},{}]", source_node, target_node);
        }
    }
    output.push_str("]}");
    output
}

fn render_link_list(root: &Path, index: &VaultIndex, links: &[usize], empty: &str) -> String {
    if links.is_empty() {
        return format!("<span class=\"muted\">{}</span>", empty);
    }
    let mut output = String::from("<div class=\"backlink-list\">");
    for file_index in links {
        let Some(path) = index.files.get(*file_index) else {
            continue;
        };
        let relative = path
            .strip_prefix(root)
            .map(normalized_rel)
            .unwrap_or_default();
        let encoded = url_path(&relative);
        let label = if is_markdown(path) {
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        let target_attr = if is_pdf(path) {
            " target=\"_blank\" rel=\"noopener\""
        } else {
            ""
        };
        output.push_str(&format!(
            "<a class=\"backlink-item\" href=\"/{}/{}\"{} title=\"Open {}\">{}</a>",
            content_route(path),
            encoded,
            target_attr,
            esc(&label),
            esc(&label)
        ));
    }
    output.push_str("</div>");
    output
}

fn content_route(path: &Path) -> &'static str {
    if is_markdown(path) {
        "note"
    } else if is_base(path) {
        "base"
    } else if is_canvas(path) {
        "canvas"
    } else if is_image(path) {
        "image"
    } else {
        "file"
    }
}

fn render_backlinks(
    root: &Path,
    index: &VaultIndex,
    backlinks: &[usize],
    outgoing: &[usize],
) -> String {
    format!(
        "<section id=\"backlinks\" class=\"backlinks\"><table class=\"link-relations\"><thead><tr><th>Backlinks</th><th>Outgoing links</th></tr></thead><tbody><tr><td>{}</td><td>{}</td></tr></tbody></table></section>",
        render_link_list(root, index, backlinks, "No backlinks"),
        render_link_list(root, index, outgoing, "No outgoing links")
    )
}

fn is_video_target(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    lower.starts_with("https://www.youtube.com/")
        || lower.starts_with("https://youtube.com/")
        || lower.starts_with("https://youtu.be/")
        || lower.starts_with("https://vimeo.com/")
        || [".mp4", ".webm", ".mov", ".m4v", ".ogv"].iter().any(|ext| {
            lower
                .split(['?', '#'])
                .next()
                .unwrap_or(&lower)
                .ends_with(ext)
        })
}

fn relative_url(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    Some(url_path(&normalized_rel(relative)))
}

fn is_image(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "avif" | "bmp" | "ico" | "tif" | "tiff"
    )
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .map(|value| value.eq_ignore_ascii_case("md") || value.eq_ignore_ascii_case("markdown"))
        .unwrap_or(false)
}

fn is_base(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .map(|value| value.eq_ignore_ascii_case("base"))
        .unwrap_or(false)
}

fn is_canvas(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .map(|value| value.eq_ignore_ascii_case("canvas"))
        .unwrap_or(false)
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .map(|value| value.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false)
}

fn extension_lower(path: &Path) -> String {
    path.extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn is_video(path: &Path) -> bool {
    matches!(
        extension_lower(path).as_str(),
        "mp4" | "webm" | "mov" | "m4v" | "ogv" | "mkv"
    )
}

fn is_audio(path: &Path) -> bool {
    matches!(
        extension_lower(path).as_str(),
        "mp3" | "wav" | "ogg" | "oga" | "m4a" | "aac" | "flac" | "opus"
    )
}

fn is_code_file(path: &Path) -> bool {
    code_language(path) != "text"
        || matches!(
            extension_lower(path).as_str(),
            "txt" | "text" | "log" | "csv" | "tsv" | "rst" | "tex" | "adoc"
        )
}

fn code_language(path: &Path) -> &'static str {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match name.as_str() {
        "dockerfile" => return "dockerfile",
        "makefile" | "gnumakefile" => return "makefile",
        "cmakelists.txt" => return "cmake",
        "cargo.lock" => return "toml",
        "gemfile" | "rakefile" => return "ruby",
        "justfile" => return "makefile",
        ".gitignore" | ".dockerignore" | ".npmignore" | ".editorconfig" => return "ini",
        ".env" => return "ini",
        _ => {}
    }
    match extension_lower(path).as_str() {
        "rs" => "rust",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "tsx" => "typescript",
        "py" | "pyw" => "python",
        "json" | "jsonc" | "json5" => "json",
        "html" | "htm" | "xhtml" | "xml" | "vue" | "svelte" | "astro" => "markup",
        "css" | "scss" | "sass" | "less" => "css",
        "sh" | "bash" | "zsh" | "fish" | "ksh" => "bash",
        "bat" | "cmd" | "ps1" | "psm1" => "powershell",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "ini" | "cfg" | "conf" | "properties" | "gradle" | "groovy" | "env" => "ini",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => "cpp",
        "cs" => "csharp",
        "java" | "kt" | "kts" | "scala" => "java",
        "go" => "go",
        "rb" => "ruby",
        "php" => "php",
        "sql" => "sql",
        "lua" => "lua",
        "r" => "r",
        "graphql" | "gql" => "graphql",
        "proto" => "proto",
        "dart" => "dart",
        "swift" => "swift",
        "pl" | "pm" => "perl",
        "ex" | "exs" => "elixir",
        "mdx" => "markup",
        "txt" | "text" | "log" | "csv" | "tsv" | "rst" | "tex" | "adoc" => "text",
        _ => "text",
    }
}

fn human_file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

/// Guards against pathological notes that embed themselves, each other, or
/// form very large diamond-shaped embed graphs.
const MAX_EMBED_DEPTH: usize = 8;
const MAX_EMBED_BYTES: usize = 4 * 1024 * 1024;
static EMBED_RENDER_SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct EmbedScope {
    /// Canonical paths that are currently being rendered, used to stop direct
    /// and indirect recursion.
    stack: Vec<PathBuf>,
    depth: usize,
    /// Total embedded source bytes allowed for one top-level note.
    budget: usize,
    next_token: usize,
    token_nonce: u64,
}

impl EmbedScope {
    fn new(root: &Path, relative_note: &Path) -> Self {
        let mut stack = Vec::new();
        if let Ok(canonical) = root.join(relative_note).canonicalize() {
            stack.push(canonical);
        }
        let sequence = EMBED_RENDER_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0);
        Self {
            stack,
            depth: 0,
            budget: MAX_EMBED_BYTES,
            next_token: 0,
            token_nonce: nanos.rotate_left(17) ^ sequence.wrapping_mul(0x9E37_79B9_7F4A_7C15),
        }
    }

    /// Tokens are per-render, checked against the current source, and include
    /// a nonce so ordinary note text that happens to start with `VLXEMBED`
    /// cannot be mistaken for an embed placeholder during substitution.
    fn token(&mut self, source: &str) -> String {
        loop {
            self.next_token += 1;
            let token = format!("VLXEMBED{:016x}X{}X", self.token_nonce, self.next_token);
            if !source.contains(&token) {
                return token;
            }
        }
    }
}

/// Lucide `maximize-2` icon used by the open control in embedded notes.
const EMBED_OPEN_ICON: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-maximize-2\"><path d=\"M15 3h6v6\"></path><path d=\"m21 3-7 7\"></path><path d=\"m3 21 7-7\"></path><path d=\"M9 21H3v-6\"></path></svg>";

/// Obsidian-style control in the top-right corner of an embedded note. It is a
/// regular link, so middle-click and keyboard activation also open the source
/// note alongside the current one.
fn embed_open_link(encoded: &str, title: &str, fragment: &str) -> String {
    format!(
        "<a class=\"markdown-embed-link\" href=\"/note/{}{}\" aria-label=\"Open {}\" title=\"Open {}\">{}</a>",
        encoded,
        esc(fragment),
        esc(title),
        esc(title),
        EMBED_OPEN_ICON
    )
}

/// Short, safe explanation inserted in place of an embed that cannot be expanded.
fn embed_notice(root: &Path, path: &Path, title: &str, message: &str) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let encoded = url_path(&normalized_rel(relative));
    format!(
        "<section class=\"note-embed note-embed-error\">{}<div class=\"note-embed-title\"><a href=\"/note/{}\">{}</a></div><p>{}</p></section>",
        embed_open_link(&encoded, title, ""),
        encoded,
        esc(title),
        esc(message)
    )
}

fn code_line_flags(body: &str) -> Vec<bool> {
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let mut flags = vec![false; lines.len()];
    let mut fence: Option<(char, usize)> = None;
    for (index, line) in lines.iter().enumerate() {
        if let Some((character, length)) = fence {
            flags[index] = true;
            if fence_closing(line, character, length) {
                fence = None;
            }
            continue;
        }
        if let Some((character, length)) = fence_opening(line) {
            flags[index] = true;
            fence = Some((character, length));
            continue;
        }
        let content = line.trim_end_matches(['\r', '\n']);
        let spaces = content.bytes().take_while(|byte| *byte == b' ').count();
        if (content.starts_with('\t') || content[spaces..].starts_with('\t') || spaces >= 4)
            && !list_item_line(content)
        {
            flags[index] = true;
        }
    }
    flags
}

fn heading_line(line: &str) -> Option<(usize, &str)> {
    let content = line.trim_end_matches(['\r', '\n']);
    let spaces = content.bytes().take_while(|byte| *byte == b' ').count();
    if spaces > 3 || content[spaces..].starts_with('\t') {
        return None;
    }
    let trimmed = &content[spaces..];
    let level = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = &trimmed[level..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim();
    Some((level, text))
}

fn extract_heading_section<'a>(body: &'a str, heading: &str) -> Option<&'a str> {
    struct RawHeading<'a> {
        start: usize,
        level: usize,
        text: &'a str,
    }
    let wanted = heading.trim().trim_start_matches('#').trim();
    let parts: Vec<&str> = wanted
        .split('#')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return Some(body);
    }
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let code_flags = code_line_flags(body);
    let mut headings = Vec::new();
    let mut offset = 0usize;
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index];
        if code_flags.get(index).copied().unwrap_or(false) {
            offset += line.len();
            index += 1;
            continue;
        }
        if let Some((level, text)) = heading_line(line) {
            headings.push(RawHeading {
                start: offset,
                level,
                text,
            });
        } else if index + 1 < lines.len() && !code_flags.get(index + 1).copied().unwrap_or(false) {
            let text = line.trim();
            let underline = lines[index + 1].trim();
            let setext_level = if !text.is_empty()
                && !underline.is_empty()
                && underline.chars().all(|character| character == '=')
            {
                Some(1)
            } else if !text.is_empty()
                && underline.len() >= 3
                && underline.chars().all(|character| character == '-')
            {
                Some(2)
            } else {
                None
            };
            if let Some(level) = setext_level {
                headings.push(RawHeading {
                    start: offset,
                    level,
                    text,
                });
                offset += lines[index + 1].len();
                index += 1;
            }
        }
        offset += line.len();
        index += 1;
    }
    for (heading_index, candidate) in headings.iter().enumerate() {
        if !candidate.text.eq_ignore_ascii_case(parts[0]) {
            continue;
        }
        if parts.len() == 1 {
            let end = headings[heading_index + 1..]
                .iter()
                .find(|next| next.level <= candidate.level)
                .map(|next| next.start)
                .unwrap_or(body.len());
            return Some(&body[candidate.start..end]);
        }
        let mut previous_level = candidate.level;
        let mut matched = 1usize;
        for next in &headings[heading_index + 1..] {
            if next.level <= candidate.level {
                break;
            }
            if next.level > previous_level && next.text.eq_ignore_ascii_case(parts[matched]) {
                matched += 1;
                previous_level = next.level;
                if matched == parts.len() {
                    let end = headings[heading_index + 1..]
                        .iter()
                        .find(|later| later.start > next.start && later.level <= next.level)
                        .map(|later| later.start)
                        .unwrap_or(body.len());
                    return Some(&body[next.start..end]);
                }
            }
        }
    }
    None
}

/// Remove Obsidian comments, convert `==highlight==` to `<mark>` and attach
/// `^block-id` markers as inline anchors. Fenced code and inline code spans are
/// left untouched. Returns a borrowed slice when nothing changed.
fn preprocess_obsidian(source: &str) -> Cow<'_, str> {
    if !source.contains("==") && !source.contains("%%") && !source.contains('^') {
        return Cow::Borrowed(source);
    }
    let mut output = String::with_capacity(source.len() + 64);
    let mut changed = false;
    let mut in_fence: Option<(char, usize)> = None;
    let mut in_comment = false;
    let mut inline_code_ticks = 0usize;
    for line in source.split_inclusive('\n') {
        let content = line.trim_end_matches(&['\r', '\n'][..]);
        let ending = &line[content.len()..];
        if content.trim().is_empty() {
            inline_code_ticks = 0;
        }
        if let Some((open_char, open_len)) = in_fence {
            inline_code_ticks = 0;
            if fence_closing(line, open_char, open_len) {
                in_fence = None;
            }
            output.push_str(line);
            continue;
        }
        if !in_comment && inline_code_ticks == 0 {
            let spaces = content.bytes().take_while(|byte| *byte == b' ').count();
            if (content.starts_with('\t') || content[spaces..].starts_with('\t') || spaces >= 4)
                && !list_item_line(content)
            {
                output.push_str(line);
                continue;
            }
            if let Some((fence_char, fence_len)) = fence_opening(line) {
                in_fence = Some((fence_char, fence_len));
                output.push_str(line);
                continue;
            }
        }

        let chars: Vec<char> = content.chars().collect();
        let mut processed = String::with_capacity(content.len());
        let mut index = 0usize;
        while index < chars.len() {
            if in_comment {
                if chars[index] == '%' && index + 1 < chars.len() && chars[index + 1] == '%' {
                    in_comment = false;
                    changed = true;
                    index += 2;
                } else {
                    index += 1;
                }
                continue;
            }
            if chars[index] == '`' {
                let mut run = 1usize;
                while index + run < chars.len() && chars[index + run] == '`' {
                    run += 1;
                }
                if inline_code_ticks == 0 {
                    inline_code_ticks = run;
                } else if run == inline_code_ticks {
                    inline_code_ticks = 0;
                }
                for _ in 0..run {
                    processed.push('`');
                }
                index += run;
                continue;
            }
            if inline_code_ticks > 0 {
                processed.push(chars[index]);
                index += 1;
                continue;
            }
            if chars[index] == '%' && index + 1 < chars.len() && chars[index + 1] == '%' {
                in_comment = true;
                changed = true;
                index += 2;
                continue;
            }
            if chars[index] == '=' && index + 1 < chars.len() && chars[index + 1] == '=' {
                let mut close = None;
                let mut cursor = index + 2;
                while cursor + 1 < chars.len() {
                    if chars[cursor] == '=' && chars[cursor + 1] == '=' {
                        close = Some(cursor);
                        break;
                    }
                    cursor += 1;
                }
                if let Some(close) = close {
                    let inner: String = chars[index + 2..close].iter().collect();
                    let starts_space = inner
                        .chars()
                        .next()
                        .map(char::is_whitespace)
                        .unwrap_or(true);
                    let ends_space = inner
                        .chars()
                        .last()
                        .map(char::is_whitespace)
                        .unwrap_or(true);
                    if !inner.is_empty() && !starts_space && !ends_space {
                        processed.push_str("<mark>");
                        processed.push_str(&inner);
                        processed.push_str("</mark>");
                        changed = true;
                        index = close + 2;
                        continue;
                    }
                }
            }
            processed.push(chars[index]);
            index += 1;
        }

        if !in_comment {
            if let Some((prefix, id)) = split_block_id(&processed) {
                let mut with_marker = prefix.to_string();
                let _ = write!(with_marker, "<span id=\"^{}\"></span>", id);
                processed = with_marker;
                changed = true;
            }
        }
        if !processed.is_empty() {
            output.push_str(&processed);
        }
        if !in_comment || !processed.is_empty() {
            output.push_str(ending);
        }
    }
    if changed {
        Cow::Owned(output)
    } else {
        Cow::Borrowed(source)
    }
}

fn split_block_id(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim_end_matches([' ', '\t']);
    let marker = trimmed.rfind('^')?;
    let id = &trimmed[marker + 1..];
    if id.is_empty()
        || !id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return None;
    }
    let before = &trimmed[..marker];
    if before.is_empty() || before.ends_with(' ') || before.ends_with('\t') {
        Some((before.trim_end_matches([' ', '\t']), id))
    } else {
        None
    }
}

fn extract_block_section<'a>(body: &'a str, block_id: &str) -> Option<&'a str> {
    let id = block_id.trim().trim_start_matches('^').trim();
    if id.is_empty() {
        return Some(body);
    }
    if !id
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return None;
    }
    let marker = format!("^{}", id);
    let lines = search_line_entries(body);
    let code_flags = code_line_flags(body);
    let marker_index = lines.iter().enumerate().find_map(|(index, (_, line))| {
        if code_flags.get(index).copied().unwrap_or(false) {
            return None;
        }
        let trimmed = line.trim_end_matches([' ', '\t']);
        let position = trimmed.rfind(&marker)?;
        if !trimmed[position + marker.len()..].is_empty() {
            return None;
        }
        let before = &trimmed[..position];
        if before.is_empty() || before.ends_with(' ') || before.ends_with('\t') {
            Some(index)
        } else {
            None
        }
    })?;

    let slice_between = |start_index: usize, end_index: usize| -> &'a str {
        let start = lines[start_index].0;
        let end = if end_index < lines.len() {
            lines[end_index].0
        } else {
            body.len()
        };
        body[start..end.min(body.len())].trim_end()
    };
    let list_block_end = |start_index: usize, indent: usize| -> usize {
        let mut end_index = start_index + 1;
        while end_index < lines.len() {
            let current = lines[end_index].1;
            if current.trim().is_empty() {
                let mut next_nonblank = end_index + 1;
                while next_nonblank < lines.len() && lines[next_nonblank].1.trim().is_empty() {
                    next_nonblank += 1;
                }
                if next_nonblank < lines.len()
                    && line_indent(lines[next_nonblank].1) > indent
                    && !code_flags.get(next_nonblank).copied().unwrap_or(false)
                {
                    end_index = next_nonblank;
                    continue;
                }
                break;
            }
            if code_flags.get(end_index).copied().unwrap_or(false) {
                if line_indent(current) > indent {
                    end_index += 1;
                    continue;
                }
                break;
            }
            let current_indent = line_indent(current);
            if heading_line(current).is_some() && current_indent <= indent {
                break;
            }
            if list_item_line(current) && current_indent <= indent {
                break;
            }
            if current_indent <= indent
                && (starts_block_interrupt(current) || fence_opening(current).is_some())
            {
                break;
            }
            end_index += 1;
        }
        end_index
    };

    let marker_line = lines[marker_index].1;
    if list_item_line(marker_line) {
        let end_index = list_block_end(marker_index, line_indent(marker_line));
        return Some(slice_between(marker_index, end_index));
    }
    let marker_indent = line_indent(marker_line);
    if marker_indent > 0 {
        let mut scan = marker_index;
        while scan > 0 {
            scan -= 1;
            let candidate = lines[scan].1;
            if candidate.trim().is_empty()
                || code_flags.get(scan).copied().unwrap_or(false)
                || heading_line(candidate).is_some()
            {
                break;
            }
            if list_item_line(candidate) {
                let indent = line_indent(candidate);
                if indent < marker_indent {
                    let end_index = list_block_end(scan, indent);
                    return Some(slice_between(scan, end_index));
                }
                if indent == 0 {
                    break;
                }
                break;
            }
        }
    }
    if heading_line(marker_line).is_some() {
        return Some(slice_between(marker_index, marker_index + 1));
    }
    if blockquote_content(marker_line).is_some() {
        let mut start_index = marker_index;
        while start_index > 0
            && !code_flags.get(start_index - 1).copied().unwrap_or(false)
            && blockquote_content(lines[start_index - 1].1).is_some()
        {
            start_index -= 1;
        }
        let mut end_index = marker_index + 1;
        while end_index < lines.len()
            && !code_flags.get(end_index).copied().unwrap_or(false)
            && blockquote_content(lines[end_index].1).is_some()
        {
            end_index += 1;
        }
        return Some(slice_between(start_index, end_index));
    }
    let mut start_index = marker_index;
    while start_index > 0 {
        let previous_index = start_index - 1;
        let previous = lines[previous_index].1;
        if previous.trim().is_empty()
            || code_flags.get(previous_index).copied().unwrap_or(false)
            || heading_line(previous).is_some()
            || list_item_line(previous)
            || starts_block_interrupt(previous)
            || fence_opening(previous).is_some()
            || blockquote_content(previous).is_some()
            || setext_heading_at(&lines, &code_flags, previous_index)
        {
            break;
        }
        start_index = previous_index;
    }
    Some(slice_between(start_index, marker_index + 1))
}

fn normalize_embedded_block(section: &str, block_id: &str) -> String {
    let id = block_id.trim().trim_start_matches('^').trim();
    let marker = format!("^{}", id);
    let first_line = section.split('\n').next().unwrap_or("");
    let indent = first_line.len() - first_line.trim_start_matches([' ', '\t']).len();
    let mut output = String::with_capacity(section.len());
    for line in section.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        let ending = &line[content.len()..];
        let mut consumed = 0usize;
        let mut start = 0usize;
        for (index, character) in content.char_indices() {
            if consumed >= indent || !matches!(character, ' ' | '\t') {
                start = index;
                break;
            }
            consumed += character.len_utf8();
            start = index + character.len_utf8();
        }
        let dedented = &content[start..];
        let trimmed = dedented.trim_end_matches([' ', '\t']);
        let cleaned = if !id.is_empty() && trimmed.ends_with(&marker) {
            let before = &trimmed[..trimmed.len() - marker.len()];
            if before.is_empty() || before.ends_with(' ') || before.ends_with('\t') {
                before.trim_end_matches([' ', '\t'])
            } else {
                dedented
            }
        } else {
            dedented
        };
        output.push_str(cleaned);
        output.push_str(ending);
    }
    output
}

fn heading_anchor(fragment: &str) -> String {
    let decoded = percent_decode_str(fragment.trim())
        .decode_utf8()
        .map(|value| value.into_owned())
        .unwrap_or_else(|_| fragment.trim().to_string());
    let raw = decoded.trim();
    if let Some(block) = raw.strip_prefix('^') {
        let block = block.trim();
        if !block.is_empty()
            && block
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
        {
            return format!("#^{}", block);
        }
        return format!("#{}", slug(block));
    }
    let last = raw.rsplit('#').next().unwrap_or(raw).trim();
    format!("#{}", slug(last))
}

fn link_fragment(target: &str) -> String {
    target
        .find('#')
        .map(|index| heading_anchor(&target[index + 1..]))
        .unwrap_or_default()
}

fn raw_target_fragment(target: &str) -> String {
    target
        .find('#')
        .map(|index| format!("#{}", target[index + 1..].trim()))
        .unwrap_or_default()
}

/// Render the body of an embedded Markdown note. The calling scope keeps the
/// chain of notes being expanded, so a note can never embed itself directly or
/// through another note. An optional heading embeds only that heading section.
fn embed_note(
    root: &Path,
    index: &VaultIndex,
    path: &Path,
    scope: &mut EmbedScope,
    heading: Option<&str>,
) -> String {
    let title = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let display_title = match heading {
        Some(heading) => format!("{} > {}", title, heading),
        None => title.clone(),
    };
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if scope.depth >= MAX_EMBED_DEPTH {
        return embed_notice(root, path, &display_title, "Embed depth limit reached.");
    }
    if scope.stack.iter().any(|entry| entry == &canonical) {
        return embed_notice(root, path, &display_title, "Recursive embed stopped.");
    }
    let Ok(metadata) = fs::metadata(path) else {
        return embed_notice(root, path, &display_title, "Unable to read embedded note.");
    };
    if metadata.len() > scope.budget as u64 {
        return embed_notice(root, path, &display_title, "Embed size limit reached.");
    }
    let Ok(source) = fs::read_to_string(path) else {
        return embed_notice(root, path, &display_title, "Unable to read embedded note.");
    };
    if source.len() > scope.budget {
        return embed_notice(root, path, &display_title, "Embed size limit reached.");
    }
    let relative = path.strip_prefix(root).unwrap_or(path);
    let (_properties, body) = split_frontmatter(&source);
    let normalized_block = heading
        .filter(|value| value.starts_with('^'))
        .and_then(|value| {
            extract_block_section(body, value)
                .map(|section| normalize_embedded_block(section, value))
        });
    let body = match heading {
        Some(heading) if heading.starts_with('^') => match normalized_block.as_deref() {
            Some(section) => section,
            None => return embed_notice(root, path, &display_title, "Block not found."),
        },
        Some(heading) => match extract_heading_section(body, heading) {
            Some(section) => section,
            None => return embed_notice(root, path, &display_title, "Heading not found."),
        },
        None => body,
    };
    scope.budget = scope.budget.saturating_sub(source.len());
    scope.stack.push(canonical);
    scope.depth += 1;

    let content = render_body_with_embeds(root, index, relative, body, scope);

    scope.depth -= 1;
    scope.stack.pop();
    let encoded = url_path(&normalized_rel(relative));
    let fragment = heading.map(heading_anchor).unwrap_or_default();
    format!(
        "<section class=\"note-embed\">{}<div class=\"note-embed-title\"><a href=\"/note/{}{}\">{}</a></div><div class=\"note-embed-body\">{}</div></section>",
        embed_open_link(&encoded, &display_title, &fragment),
        encoded,
        esc(&fragment),
        esc(&display_title),
        content
    )
}

/// True when a note embeds another Markdown note. Such notes are not cached
/// because their rendered HTML depends on other files. Image-only embeds do
/// not reference changeable content, so they can still be cached.
fn has_markdown_embed(root: &Path, index: &VaultIndex, relative_note: &Path, source: &str) -> bool {
    let (_properties, body) = split_frontmatter(source);
    if !body.contains("![[") {
        return false;
    }
    let cleaned = preprocess_obsidian(body);
    let (masked, _) = mask_markdown_code(&cleaned);
    wikilink_regex()
        .captures_iter(masked.as_ref())
        .any(|captures| {
            let Some(embedded) = captures.get(1) else {
                return false;
            };
            let target = embedded.as_str().split('|').next().unwrap_or("").trim();
            resolve_embed_target(root, relative_note, target, index)
                .map(|path| is_markdown(&path))
                .unwrap_or(false)
        })
}

fn rewrite_wikilinks<'a>(
    source: &'a str,
    root: &Path,
    index: &VaultIndex,
    relative_note: &Path,
    scope: &mut EmbedScope,
    embeds: &mut Vec<(String, String)>,
) -> Cow<'a, str> {
    if !source.contains("[[") {
        return Cow::Borrowed(source);
    }
    let (masked, code_tokens) = mask_markdown_code(source);
    let replaced = wikilink_regex()
        .replace_all(masked.as_ref(), |captures: &regex::Captures| {
            let embedded = captures.get(1).is_some();
            let raw = captures
                .get(1)
                .or_else(|| captures.get(2))
                .unwrap()
                .as_str();
            let mut parts = raw.splitn(2, '|');
            let target = parts.next().unwrap_or("").trim();
            let option = parts.next().unwrap_or("").trim();
            let heading = target
                .find('#')
                .map(|index| target[index + 1..].trim())
                .filter(|value| !value.is_empty());
            let fragment = link_fragment(target);
            let default_label = if !option.is_empty() {
                option.to_string()
            } else if target.starts_with('#') {
                heading
                    .unwrap_or(target)
                    .rsplit('#')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string()
            } else if heading.is_some() {
                target.replace('#', " > ")
            } else {
                target.to_string()
            };
            let resolved = if target.starts_with('#') {
                root.join(relative_note)
                    .canonicalize()
                    .ok()
                    .filter(|path| path.is_file())
            } else if embedded {
                resolve_embed_target(root, relative_note, target, index)
            } else {
                resolve_wiki_target(root, relative_note, target, index)
            };
            if let Some(path) = resolved {
                // Embedded content is represented by a token until the
                // surrounding Markdown has rendered. This keeps raw HTML from
                // starting an HTML block that would swallow following lines
                // (for example a Markdown link immediately after an image
                // embed inside a callout), and keeps embedded note headings
                // out of the outer TOC.
                if embedded {
                    let html = if is_markdown(&path) {
                        embed_note(root, index, &path, scope, heading)
                    } else {
                        let Some(encoded) = relative_url(root, &path) else {
                            return format!("<span class=\"missing\">{}</span>", esc(target));
                        };
                        if is_image(&path) {
                            let filename = path
                                .file_name()
                                .map(|name| name.to_string_lossy().to_string())
                                .unwrap_or_else(|| target.to_string());
                            let (alt, width) = if option.is_empty() {
                                (filename, None)
                            } else if option.chars().all(|ch| ch.is_ascii_digit()) {
                                (filename, Some(option.to_string()))
                            } else {
                                (option.to_string(), None)
                            };
                            let style = width
                                .map(|value| format!(" style=\"width:{}px;max-width:100%\"", value))
                                .unwrap_or_default();
                            format!(
                                "<a class=\"vault-image-link\" href=\"/image/{encoded}\"><img class=\"vault-image\" src=\"/asset/{}\" alt=\"{}\" loading=\"lazy\"{}></a>",
                                encoded,
                                esc(&alt),
                                style
                            )
                        } else if is_base(&path) {
                            format!("<a href=\"/base/{}\">{}</a>", encoded, esc(&default_label))
                        } else if is_canvas(&path) {
                            format!("<a href=\"/canvas/{}\">{}</a>", encoded, esc(&default_label))
                        } else if is_pdf(&path) {
                            let fragment = raw_target_fragment(target);
                            let pdf_label = if !option.is_empty() {
                                option.to_string()
                            } else {
                                path.file_name()
                                    .map(|name| name.to_string_lossy().to_string())
                                    .unwrap_or_else(|| default_label.clone())
                            };
                            format!(
                                "<iframe class=\"pdf-embed\" src=\"/media/{}{}\" title=\"{}\" loading=\"lazy\"></iframe>",
                                encoded,
                                esc(&fragment),
                                esc(&pdf_label)
                            )
                        } else {
                            format!(
                                "<a href=\"/file/{}\">{}</a>",
                                encoded,
                                esc(&default_label)
                            )
                        }
                    };
                    let token = scope.token(source);
                    embeds.push((token.clone(), html));
                    return token;
                }
                let Some(encoded) = relative_url(root, &path) else {
                    return format!("<span class=\"missing\">{}</span>", esc(target));
                };
                if is_markdown(&path) {
                    format!(
                        "[{}](/note/{}{})",
                        esc(&default_label),
                        encoded,
                        fragment
                    )
                } else if is_pdf(&path) {
                    let pdf_label = if !option.is_empty() {
                        option.to_string()
                    } else {
                        path.file_name()
                            .map(|name| name.to_string_lossy().to_string())
                            .unwrap_or_else(|| default_label.clone())
                    };
                    format!(
                        "<a href=\"/file/{}{}\" target=\"_blank\" rel=\"noopener\">{}</a>",
                        encoded,
                        esc(&raw_target_fragment(target)),
                        esc(&pdf_label)
                    )
                } else if is_base(&path) {
                    format!("[{}](/base/{})", esc(&default_label), encoded)
                } else if is_canvas(&path) {
                    format!("[{}](/canvas/{})", esc(&default_label), encoded)
                } else if is_image(&path) {
                    format!("[{}](/image/{})", esc(&default_label), encoded)
                } else {
                    format!(
                        "[{}](/file/{}{})",
                        esc(&default_label),
                        encoded,
                        fragment
                    )
                }
            } else {
                format!(
                    "<span class=\"missing\">{}</span>",
                    esc(&default_label)
                )
            }
        })
        .into_owned();
    let restored = restore_markdown_code(replaced, &code_tokens);
    if restored == source {
        Cow::Borrowed(source)
    } else {
        Cow::Owned(restored)
    }
}

fn local_vault_route(target: &str) -> Option<(String, String)> {
    let target = target.trim();
    let remainder = if let Some(value) = target.strip_prefix("http://") {
        value
    } else if let Some(value) = target.strip_prefix("https://") {
        value
    } else {
        return None;
    };
    let slash = remainder.find('/')?;
    let authority = &remainder[..slash];
    if authority.contains('@') {
        return None;
    }
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let close = rest.find(']')?;
        let host = &rest[..close];
        let after = &rest[close + 1..];
        let port = if after.is_empty() {
            None
        } else {
            let value = after.strip_prefix(':')?;
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            Some(value)
        };
        (host, port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if host.contains(':') {
            return None;
        }
        if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        (host, Some(port))
    } else {
        (authority, None)
    };
    if let Some(port) = port {
        let value = port.parse::<u16>().ok()?;
        if value == 0 {
            return None;
        }
    }
    if !(host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1") {
        return None;
    }
    let route = &remainder[slash..];
    let (kind, encoded) = if let Some(value) = route.strip_prefix("/file/") {
        ("file", value)
    } else if let Some(value) = route.strip_prefix("/note/") {
        ("note", value)
    } else {
        return None;
    };
    let without_query = encoded.split('?').next().unwrap_or(encoded);
    let local_path = match without_query.split_once('#') {
        Some((path, fragment)) => format!("{}#{}", path, fragment),
        None => without_query.to_string(),
    };
    Some((kind.to_string(), local_path))
}

fn resolved_markdown_reference(
    label: &str,
    path: &Path,
    target: &str,
    encoded: &str,
    allow_image: bool,
) -> String {
    if is_image(path) {
        if allow_image {
            return format!("[![{}](/asset/{})](/image/{})", label, encoded, encoded);
        }
        return format!("[{}](/image/{})", label, encoded);
    }
    if is_markdown(path) {
        return format!("[{}](/note/{}{})", label, encoded, link_fragment(target));
    }
    if is_base(path) {
        return format!("[{}](/base/{})", label, encoded);
    }
    if is_canvas(path) {
        return format!("[{}](/canvas/{})", label, encoded);
    }
    if is_pdf(path) {
        return format!(
            "<a href=\"/file/{}{}\" target=\"_blank\" rel=\"noopener\">{}</a>",
            encoded,
            esc(&raw_target_fragment(target)),
            esc(label)
        );
    }
    format!(
        "[{}](/file/{}{})",
        label,
        encoded,
        raw_target_fragment(target)
    )
}

fn rewrite_markdown_paths<'a>(
    source: &'a str,
    root: &Path,
    index: &VaultIndex,
    relative_note: &Path,
) -> Cow<'a, str> {
    if !source.contains("![") && !source.contains("](") {
        return Cow::Borrowed(source);
    }
    let (masked, code_tokens) = mask_markdown_code(source);
    let with_images = if masked.contains("![") {
        markdown_image_regex().replace_all(masked.as_ref(), |captures: &regex::Captures| {
            let alt = captures.get(1).map(|value| value.as_str()).unwrap_or("");
            let raw_target = captures.get(2).map(|value| value.as_str()).unwrap_or("");
            let target = markdown_destination(raw_target);
            // Markdown image syntax is sometimes used for video embeds. Browsers do
            // not render YouTube/Vimeo URLs (or video files) as <img>; make these
            // ordinary links so the target opens naturally instead of showing a
            // broken image placeholder.
            if is_video_target(&target) {
                return format!("[{}]({})", alt, target);
            }
            if let Some((_kind, local_path)) = local_vault_route(&target) {
                if let Some(path) = resolve_file(root, relative_note, &local_path, index) {
                    if let Some(encoded) = relative_url(root, &path) {
                        return resolved_markdown_reference(alt, &path, &target, &encoded, true);
                    }
                }
            }
            if target.starts_with("http://")
                || target.starts_with("https://")
                || target.starts_with("data:")
                || target.starts_with('/')
                || target.starts_with('#')
            {
                return captures.get(0).unwrap().as_str().to_string();
            }
            if let Some(path) = resolve_file(root, relative_note, &target, index) {
                if let Some(encoded) = relative_url(root, &path) {
                    return resolved_markdown_reference(alt, &path, &target, &encoded, true);
                }
            }
            captures.get(0).unwrap().as_str().to_string()
        })
    } else {
        masked.clone()
    };

    let linked = if with_images.contains("](") {
        markdown_link_regex().replace_all(with_images.as_ref(), |captures: &regex::Captures| {
            let label = captures.get(1).map(|value| value.as_str()).unwrap_or("");
            let raw_target = captures.get(2).map(|value| value.as_str()).unwrap_or("");
            let target = markdown_destination(raw_target);
            if let Some((_kind, local_path)) = local_vault_route(&target) {
                if let Some(path) = resolve_file(root, relative_note, &local_path, index) {
                    if let Some(encoded) = relative_url(root, &path) {
                        let display = if label == target {
                            path.file_stem()
                                .or_else(|| path.file_name())
                                .map(|value| value.to_string_lossy().to_string())
                                .unwrap_or_else(|| label.to_string())
                        } else {
                            label.to_string()
                        };
                        return resolved_markdown_reference(
                            &display,
                            &path,
                            &local_path,
                            &encoded,
                            false,
                        );
                    }
                }
            }
            if target.starts_with("http://")
                || target.starts_with("https://")
                || target.starts_with("mailto:")
                || target.starts_with("data:")
                || target.starts_with('/')
                || target.starts_with('#')
            {
                return captures.get(0).unwrap().as_str().to_string();
            }
            if let Some(path) = resolve_markdown_target(root, relative_note, &target, index) {
                if let Some(encoded) = relative_url(root, &path) {
                    return resolved_markdown_reference(label, &path, &target, &encoded, false);
                }
            }
            captures.get(0).unwrap().as_str().to_string()
        })
    } else {
        with_images
    };
    let restored = restore_markdown_code(linked.into_owned(), &code_tokens);
    if restored == source {
        Cow::Borrowed(source)
    } else {
        Cow::Owned(restored)
    }
}

fn parse_frontmatter_source(normalized: &str) -> Option<(Vec<(String, String)>, &str)> {
    let mut lines = normalized.split_inclusive('\n');
    let first_line = lines.next()?;
    if first_line.trim() != "---" {
        return None;
    }
    let mut properties = Vec::new();
    let mut body_start = first_line.len();
    let mut found_end = false;
    for line in lines {
        body_start += line.len();
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            found_end = true;
            break;
        }
        let content = line.trim_end_matches(['\r', '\n']);
        if content.trim().is_empty()
            || content.trim_start().starts_with('#')
            || content
                .chars()
                .next()
                .map(char::is_whitespace)
                .unwrap_or(false)
            || content.trim_start().starts_with('-')
        {
            continue;
        }
        if let Some((key, value)) = content.trim().split_once(':') {
            let key = key.trim();
            if !key.is_empty() {
                properties.push((
                    key.to_string(),
                    value.trim().trim_matches(&['"', '\''][..]).to_string(),
                ));
            }
        }
    }
    if !found_end {
        return None;
    }
    Some((properties, &normalized[body_start..]))
}

fn split_frontmatter(source: &str) -> (String, &str) {
    let normalized = source.trim_start_matches('\u{feff}');
    let Some((properties, body)) = parse_frontmatter_source(normalized) else {
        return (String::new(), source);
    };
    if properties.is_empty() {
        return (String::new(), body);
    }
    let mut rendered = String::new();
    for (key, value) in &properties {
        let short_value: String = value.chars().take(500).collect();
        rendered.push_str(&format!(
            "<div class=\"property\"><dt>{}</dt><dd>{}</dd></div>",
            esc(key),
            esc(&short_value)
        ));
    }
    (
        format!(
            "<details class=\"properties\"><summary>Properties <span>{}</span></summary><dl>{}</dl></details>",
            properties.len(),
            rendered
        ),
        body,
    )
}

fn slug(value: &str) -> String {
    let mut output = String::new();
    let mut dash = false;
    for character in value.to_lowercase().chars() {
        if character.is_alphanumeric() {
            output.push(character);
            dash = false;
        } else if !dash && !output.is_empty() {
            output.push('-');
            dash = true;
        }
    }
    output.trim_end_matches('-').to_string()
}

fn decode_html_entities(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(position) = rest.find('&') {
        output.push_str(&rest[..position]);
        let after = &rest[position + 1..];
        if let Some(semicolon) = after.find(';') {
            let entity = &after[..semicolon];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(character) = decoded {
                output.push(character);
                rest = &after[semicolon + 1..];
                continue;
            }
        }
        output.push('&');
        rest = after;
    }
    output.push_str(rest);
    output
}

fn markdown_options() -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options
}

const MAX_CALLOUT_DEPTH: usize = 16;
const MAX_CALLOUT_BYTES: usize = 4 * 1024 * 1024;

struct CalloutBudget {
    depth: usize,
    bytes: usize,
    token: u64,
    nonce: u64,
}

fn render_plain_markdown(source: &str) -> String {
    let parser = Parser::new_ext(source, markdown_options());
    let mut rendered = String::with_capacity(source.len().saturating_add(source.len() / 3));
    html::push_html(&mut rendered, parser);
    rendered
}

fn blockquote_content(line: &str) -> Option<&str> {
    let content = line.trim_end_matches(['\r', '\n']);
    let spaces = content.bytes().take_while(|byte| *byte == b' ').count();
    if spaces > 3 || content[spaces..].starts_with('\t') {
        return None;
    }
    let after = content[spaces..].strip_prefix('>')?;
    Some(after.strip_prefix(' ').unwrap_or(after))
}

fn next_callout_token(
    source: &str,
    budget: &mut CalloutBudget,
    existing: &[(String, String)],
) -> String {
    loop {
        budget.token += 1;
        let token = format!("VLXCALLOUT{:x}X{}X", budget.nonce, budget.token);
        if !source.contains(&token) && !existing.iter().any(|(value, _)| value == &token) {
            return token;
        }
    }
}

fn match_placeholder_at(text: &str, index: usize) -> Option<(&str, usize)> {
    let rest = &text[index..];
    let prefix_len = if rest.starts_with("VLXEMBED") {
        8
    } else if rest.starts_with("VLXCALLOUT") {
        10
    } else {
        return None;
    };
    let after_prefix = index + prefix_len;
    let first_x = after_prefix + text[after_prefix..].find('X')?;
    if first_x == after_prefix {
        return None;
    }
    let after_first = first_x + 1;
    let second_rel = text[after_first..].find('X')?;
    let second_x = after_first + second_rel;
    if second_x == after_first
        || !text[after_first..second_x]
            .bytes()
            .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some((&text[index..second_x + 1], second_x + 1))
}

fn apply_placeholders(rendered: String, entries: Vec<(String, String)>) -> String {
    if entries.is_empty() {
        return rendered;
    }
    let map: HashMap<String, String> = entries.into_iter().collect();
    let mut output = String::with_capacity(rendered.len());
    let mut index = 0usize;
    while index < rendered.len() {
        if rendered[index..].starts_with("<p>") {
            if let Some((token, end)) = match_placeholder_at(&rendered, index + 3) {
                if rendered[end..].starts_with("</p>") {
                    if let Some(html) = map.get(token) {
                        output.push_str(html);
                        index = end + 4;
                        continue;
                    }
                }
            }
        }
        if let Some((token, end)) = match_placeholder_at(&rendered, index) {
            if let Some(html) = map.get(token) {
                output.push_str(html);
                index = end;
                continue;
            }
        }
        let character = rendered[index..].chars().next().unwrap();
        output.push(character);
        index += character.len_utf8();
    }
    output
}

fn render_markdown_fragment(source: &str) -> String {
    if !source.contains("[!") {
        return render_plain_markdown(source);
    }
    let sequence = EMBED_RENDER_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let mut budget = CalloutBudget {
        depth: 0,
        bytes: source.len(),
        token: 0,
        nonce: nanos.rotate_left(13) ^ sequence.wrapping_mul(0x9E37_79B9_7F4A_7C15),
    };
    render_markdown_fragment_scoped(source, &mut budget)
}

fn render_markdown_fragment_scoped(source: &str, budget: &mut CalloutBudget) -> String {
    if !source.contains("[!")
        || budget.depth >= MAX_CALLOUT_DEPTH
        || budget.bytes > MAX_CALLOUT_BYTES
    {
        return render_plain_markdown(source);
    }
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut transformed = String::with_capacity(source.len() + 128);
    let mut callouts: Vec<(String, String)> = Vec::new();
    let mut i = 0usize;
    let mut fence: Option<(char, usize)> = None;
    while i < lines.len() {
        let line = lines[i];
        if let Some((character, length)) = fence {
            transformed.push_str(line);
            if fence_closing(line, character, length) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if let Some((character, length)) = fence_opening(line) {
            transformed.push_str(line);
            fence = Some((character, length));
            i += 1;
            continue;
        }
        if blockquote_content(line).is_none() {
            transformed.push_str(line);
            i += 1;
            continue;
        }

        let start = i;
        let mut quoted = Vec::new();
        while i < lines.len() {
            let Some(content) = blockquote_content(lines[i]) else {
                break;
            };
            quoted.push(content.trim_end_matches(['\r', '\n']));
            i += 1;
        }

        let first = quoted.iter().position(|line| !line.trim().is_empty());
        let callout_info = first.and_then(|idx| {
            let line = quoted[idx].trim();
            let rest = line.strip_prefix("[!")?;
            let close = rest.find(']')?;
            let kind = rest[..close].trim().to_ascii_lowercase();
            if kind.is_empty() {
                return None;
            }
            let mut tail = rest[close + 1..].trim().to_string();
            let fold = if let Some(value) = tail.strip_prefix('-') {
                tail = value.trim().to_string();
                Some(false)
            } else if let Some(value) = tail.strip_prefix('+') {
                tail = value.trim().to_string();
                Some(true)
            } else {
                None
            };
            let title = if tail.is_empty() {
                kind.split('-')
                    .map(|part| {
                        let mut chars = part.chars();
                        chars
                            .next()
                            .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                tail
            };
            Some((idx, kind, title, fold))
        });

        if let Some((header_idx, kind, title, fold)) = callout_info {
            // Obsidian allows the callout body to continue on unquoted lines
            // after the header until a blank line. Treat those lazy
            // continuation lines as quoted content so they stay inside the
            // callout instead of becoming separate paragraphs.
            let quoted_ends_blank = quoted.last().is_some_and(|line| line.trim().is_empty());
            while !quoted_ends_blank && i < lines.len() {
                let raw_line = lines[i];
                let current = raw_line.trim_start();
                if current.trim().is_empty() {
                    break;
                }
                if heading_line(raw_line).is_some()
                    || fence_opening(raw_line).is_some()
                    || starts_block_interrupt(raw_line)
                {
                    break;
                }
                let content = if let Some(rest) = current.strip_prefix('>') {
                    rest.strip_prefix(' ').unwrap_or(rest)
                } else {
                    raw_line.trim_end_matches(['\r', '\n'])
                };
                quoted.push(content);
                i += 1;
            }
            let body_lines = quoted
                .iter()
                .enumerate()
                .filter(|(idx, _)| *idx != header_idx)
                .map(|(_, line)| *line)
                .collect::<Vec<_>>();
            let body_source = body_lines.join("\n");
            let body_html = if budget.depth + 1 >= MAX_CALLOUT_DEPTH
                || budget.bytes.saturating_add(body_source.len()) > MAX_CALLOUT_BYTES
            {
                render_plain_markdown(&body_source)
            } else {
                budget.depth += 1;
                budget.bytes = budget.bytes.saturating_add(body_source.len());
                let rendered = render_markdown_fragment_scoped(&body_source, budget);
                budget.depth -= 1;
                rendered
            };
            let title_rendered = render_plain_markdown(&title);
            let trimmed = title_rendered.trim();
            let trimmed = trimmed.strip_prefix("<p>").unwrap_or(trimmed);
            let trimmed = trimmed.strip_suffix("</p>").unwrap_or(trimmed);
            let title_html = format!(
                "<div class=\"callout-title\"><span class=\"callout-icon\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#{}\"/></svg></span><span class=\"callout-label\">{}</span></div>",
                callout_icon(&kind),
                trimmed
            );
            let html = if let Some(open) = fold {
                let open_attr = if open { " open" } else { "" };
                format!(
                    "<details class=\"callout callout-{}\"{}>\n<summary>{}</summary>\n<div class=\"callout-content\">\n{}\n</div>\n</details>",
                    esc(&kind),
                    open_attr,
                    title_html,
                    body_html
                )
            } else {
                format!(
                    "<div class=\"callout callout-{}\">\n{}\n<div class=\"callout-content\">\n{}\n</div>\n</div>",
                    esc(&kind),
                    title_html,
                    body_html
                )
            };
            let token = next_callout_token(source, budget, &callouts);
            callouts.push((token.clone(), html));
            transformed.push_str(&token);
            transformed.push_str("\n\n");
        } else {
            for line in &lines[start..i] {
                transformed.push_str(line);
            }
        }
    }
    let rendered = render_plain_markdown(&transformed);
    apply_placeholders(rendered, callouts)
}

/// Symbol identifiers from the inline SVG sprite in `assets/page.html`.
fn callout_icon(kind: &str) -> &'static str {
    match kind.split('-').next().unwrap_or(kind) {
        "note" => "i-file-text",
        "abstract" | "summary" | "tldr" => "i-list",
        "info" => "i-info",
        "todo" => "i-check",
        "tip" | "hint" | "important" => "i-bulb",
        "success" | "check" | "done" => "i-check",
        "question" | "help" | "faq" => "i-help",
        "warning" | "caution" | "attention" => "i-alert",
        "failure" | "fail" | "missing" | "danger" | "error" => "i-x",
        "bug" => "i-bug",
        "example" => "i-list",
        "quote" | "cite" => "i-quote",
        _ => "i-info",
    }
}

/// Render a note body to HTML and collect any Markdown embeds that still need
/// to be substituted. Callers decide when to expand them so embedded headings
/// do not leak into the top-level table of contents.
fn render_body(
    root: &Path,
    index: &VaultIndex,
    relative_note: &Path,
    body: &str,
    scope: &mut EmbedScope,
) -> (String, Vec<(String, String)>) {
    let mut embeds = Vec::new();
    let preprocessed = preprocess_obsidian(body);
    let rewritten_wiki = rewrite_wikilinks(
        &preprocessed,
        root,
        index,
        relative_note,
        scope,
        &mut embeds,
    );
    let rewritten = rewrite_markdown_paths(&rewritten_wiki, root, index, relative_note);
    let rendered = render_markdown_fragment(&rewritten);
    (rendered, embeds)
}

fn apply_embeds(rendered: String, embeds: Vec<(String, String)>) -> String {
    apply_placeholders(rendered, embeds)
}

fn render_body_with_embeds(
    root: &Path,
    index: &VaultIndex,
    relative_note: &Path,
    body: &str,
    scope: &mut EmbedScope,
) -> String {
    let (rendered, embeds) = render_body(root, index, relative_note, body, scope);
    apply_embeds(rendered, embeds)
}

fn toc_aside(toc: &str) -> String {
    let content = if toc.is_empty() {
        "<span class=\"muted\">No headings</span>"
    } else {
        toc
    };
    format!(
        "<aside aria-label=\"Table of contents\"><div class=\"toc-heading\"><b>On this page</b><div class=\"toc-actions\"><button class=\"icon-button\" data-toc-resize=\"larger\" type=\"button\" title=\"Increase right sidebar width\" aria-label=\"Increase right sidebar width\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#i-chevron-left\"/></svg></button><button class=\"icon-button\" data-toc-resize=\"smaller\" type=\"button\" title=\"Decrease right sidebar width\" aria-label=\"Decrease right sidebar width\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#i-chevron-right\"/></svg></button><button class=\"icon-button\" data-toc-level-one=\"true\" type=\"button\" title=\"Collapse all headings to level 1\" aria-label=\"Collapse all headings to level 1\" aria-pressed=\"false\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#i-levels\"/></svg></button><button class=\"icon-button\" data-wrap-control=\"right\" type=\"button\" title=\"Toggle wrapping in table of contents\" aria-label=\"Toggle wrapping in table of contents\" aria-pressed=\"false\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#i-wrap\"/></svg></button><button class=\"icon-button\" data-command=\"toggle-local-graph\" data-local-graph-toggle type=\"button\" title=\"Show local graph\" aria-label=\"Show local graph\" aria-pressed=\"false\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#i-graph\"/></svg></button><button class=\"icon-button\" data-command=\"toggle-edit-mode\" data-edit-mode-toggle type=\"button\" title=\"Edit note\" aria-label=\"Edit note\" aria-pressed=\"false\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#i-edit\"/></svg></button><button class=\"icon-button\" id=\"hide-right-sidebar\" type=\"button\" title=\"Hide right sidebar\" aria-label=\"Hide right sidebar\" data-command=\"toggle-right-sidebar\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#i-panel-right-close\"/></svg></button></div></div><input id=\"heading-search\" type=\"search\" placeholder=\"Find headings…\" autocomplete=\"off\" aria-label=\"Search headings in this note\"><div class=\"toc\">{}</div></aside>",
        content
    )
}

fn render_note(
    root: &Path,
    index: &VaultIndex,
    relative_note: &Path,
    title: &str,
    source: &str,
) -> String {
    let (properties, body) = split_frontmatter(source);
    let mut scope = EmbedScope::new(root, relative_note);
    let (rendered, embeds) = render_body(root, index, relative_note, body, &mut scope);

    let heading_pattern = heading_regex();
    let tag_pattern = html_tag_regex();
    struct TocHeading {
        level: usize,
        id: String,
        text: String,
    }
    let mut headings = Vec::<TocHeading>::new();
    let mut slug_counts = std::collections::HashMap::<String, usize>::new();
    let mut used_ids = HashSet::<String>::new();
    let with_ids = heading_pattern
        .replace_all(&rendered, |captures: &regex::Captures| {
            let heading_text = decode_html_entities(&tag_pattern.replace_all(&captures[2], ""));
            let base = slug(&heading_text);
            let count = slug_counts.entry(base.clone()).or_insert(0);
            let id = loop {
                *count += 1;
                let candidate = if *count == 1 {
                    base.clone()
                } else {
                    format!("{}-{}", base, count)
                };
                if used_ids.insert(candidate.clone()) {
                    break candidate;
                }
            };
            let level = captures[1].parse::<usize>().unwrap_or(1).clamp(1, 6);
            headings.push(TocHeading {
                level,
                id: id.clone(),
                text: heading_text,
            });
            format!(
                "<h{} id=\"{}\">{}</h{}>",
                &captures[1], id, &captures[2], &captures[1]
            )
        })
        .to_string();
    let with_ids = apply_embeds(with_ids, embeds);

    // The table of contents is built after the article so each entry knows
    // whether it has nested headings. Entries carry their level and id so the
    // client can collapse sections and highlight the heading in view.
    let mut toc = String::new();
    for (position, heading) in headings.iter().enumerate() {
        let has_children = headings
            .get(position + 1)
            .map(|next| next.level > heading.level)
            .unwrap_or(false);
        let guides = (1..heading.level).map(|_| "<i></i>").collect::<String>();
        toc.push_str(&format!(
            "<div class=\"toc-entry toc-level-{level}\" data-level=\"{level}\" data-id=\"{id}\"><button class=\"toc-toggle\" type=\"button\" data-toc-toggle aria-expanded=\"true\" aria-label=\"Collapse section\" style=\"visibility:{visibility}\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#i-chevron-right\"/></svg></button><a class=\"toc-link\" href=\"#{id}\"><span class=\"toc-guides\" aria-hidden=\"true\">{guides}</span><span class=\"toc-label\">{text}</span></a></div>",
            level = heading.level,
            id = esc(&heading.id),
            visibility = if has_children { "visible" } else { "hidden" },
            guides = guides,
            text = esc(&heading.text)
        ));
    }

    let backlink_route = url_path(&normalized_rel(relative_note));
    let mut output = String::with_capacity(with_ids.len() + toc.len() + 1400);
    output.push_str(&format!(
        "<div class=\"layout\" data-note-path=\"{}\"><main><h1 class=\"note-title\">",
        esc(&backlink_route)
    ));
    output.push_str(&esc(title));
    output.push_str("</h1>");
    output.push_str(&properties);
    output.push_str("<article>");
    output.push_str(&with_ids);
    output.push_str("</article>");
    output.push_str(&backlinks_placeholder(&backlink_route));
    output.push_str("</main>");
    output.push_str(&toc_aside(&toc));
    output.push_str("</div>");
    output
}

fn frontmatter_properties(path: &Path) -> Vec<(String, String)> {
    if !is_markdown(path) {
        return Vec::new();
    }
    let Ok(file) = fs::File::open(path) else {
        return Vec::new();
    };
    let mut source = String::new();
    if file.take(256 * 1024).read_to_string(&mut source).is_err() {
        return Vec::new();
    }
    let source = source.trim_start_matches('\u{feff}');
    if let Some((properties, _)) = parse_frontmatter_source(source) {
        properties
    } else {
        Vec::new()
    }
}

fn frontmatter_values_from_file(path: &Path) -> serde_yaml::Mapping {
    let Ok(source) = fs::read_to_string(path) else {
        return serde_yaml::Mapping::new();
    };
    parse_frontmatter_mapping(&source).unwrap_or_default()
}

fn yaml_value_size(value: &serde_yaml::Value) -> usize {
    match value {
        serde_yaml::Value::Null => 4,
        serde_yaml::Value::Bool(_) => 5,
        serde_yaml::Value::Number(_) => 8,
        serde_yaml::Value::String(text) => text.len().saturating_add(8),
        serde_yaml::Value::Sequence(items) => items
            .iter()
            .map(yaml_value_size)
            .sum::<usize>()
            .saturating_add(items.len().saturating_mul(8)),
        serde_yaml::Value::Mapping(map) => map
            .iter()
            .map(|(key, value)| {
                key.as_str()
                    .map_or(16, |text| text.len().saturating_add(16))
                    .saturating_add(yaml_value_size(value))
            })
            .sum::<usize>()
            .saturating_add(map.len().saturating_mul(16)),
        serde_yaml::Value::Tagged(_) => 24,
    }
}

fn cached_frontmatter_data(
    path: &Path,
    cache: &Mutex<FrontmatterCache>,
    len: u64,
    modified: Option<SystemTime>,
) -> (Arc<Vec<(String, String)>>, Arc<serde_yaml::Mapping>) {
    if let Ok(cache) = cache.lock() {
        if let Some(entry) = cache.entries.get(path) {
            if entry.len == len && entry.modified == modified {
                return (entry.properties.clone(), entry.values.clone());
            }
        }
    }
    let properties = Arc::new(frontmatter_properties(path));
    let values = Arc::new(frontmatter_values_from_file(path));
    let limit = cache
        .lock()
        .map(|guard| guard.limit)
        .unwrap_or(FRONTMATTER_CACHE_LIMIT);
    let size = path.as_os_str().len()
        + properties
            .iter()
            .map(|(key, value)| key.len() + value.len() + 32)
            .sum::<usize>()
        + values
            .iter()
            .map(|(key, value)| {
                key.as_str()
                    .map_or(16, |text| text.len().saturating_add(16))
                    .saturating_add(yaml_value_size(value))
            })
            .sum::<usize>()
        + 64;
    if limit > 0 && size <= limit {
        if let Ok(mut cache) = cache.lock() {
            if let Some(previous) = cache.entries.remove(path) {
                cache.bytes = cache.bytes.saturating_sub(previous.bytes);
                cache.oldest.retain(|candidate| candidate != path);
            }
            while cache.bytes.saturating_add(size) > limit {
                let Some(oldest) = cache.oldest.pop_front() else {
                    break;
                };
                if let Some(evicted) = cache.entries.remove(&oldest) {
                    cache.bytes = cache.bytes.saturating_sub(evicted.bytes);
                }
            }
            cache.bytes = cache.bytes.saturating_add(size);
            cache.oldest.push_back(path.to_path_buf());
            cache.entries.insert(
                path.to_path_buf(),
                CachedFrontmatter {
                    len,
                    modified,
                    properties: properties.clone(),
                    values: values.clone(),
                    bytes: size,
                },
            );
        }
    }
    (properties, values)
}

#[cfg(test)]
fn cached_frontmatter(
    path: &Path,
    cache: &Mutex<FrontmatterCache>,
    len: u64,
    modified: Option<SystemTime>,
) -> Arc<Vec<(String, String)>> {
    cached_frontmatter_data(path, cache, len, modified).0
}

fn render_base_view(state: &AppState, path: &Path, query: &str) -> String {
    let view = parse_query_parameter(query, "view").and_then(|value| value.parse::<usize>().ok());
    bases::render_base(state, path, view)
}

fn backlinks_placeholder(route: &str) -> String {
    format!(
        "<section id=\"backlinks\" class=\"backlinks\" data-note-path=\"{}\"><table class=\"link-relations\"><thead><tr><th>Backlinks</th><th>Outgoing links</th></tr></thead><tbody><tr><td class=\"muted\">Loading…</td><td class=\"muted\">Loading…</td></tr></tbody></table></section>",
        esc(route)
    )
}

fn single_page(title: &str, body: &str) -> String {
    format!(
        "<div class=\"layout\"><main><h1 class=\"note-title\">{}</h1>{}</main>{}</div>",
        esc(title),
        body,
        toc_aside("")
    )
}

fn file_encoded(root: &Path, path: &Path) -> String {
    let relative = path
        .strip_prefix(root)
        .map(normalized_rel)
        .unwrap_or_default();
    url_path(&relative)
}

fn file_actions_html(encoded: &str, meta: &str) -> String {
    format!(
        "<div class=\"file-details\"><span class=\"file-meta\">{}</span><div class=\"file-actions\"><a class=\"note-editor-button\" href=\"/download/{encoded}\" download>Download</a><a class=\"note-editor-button\" href=\"/media/{encoded}\" target=\"_blank\" rel=\"noopener\">View in browser</a><button type=\"button\" class=\"note-editor-button\" data-copy-download-link=\"{encoded}\">Copy download link</button><button type=\"button\" class=\"note-editor-button\" data-download-qr=\"{encoded}\">Download QR</button></div></div>",
        esc(meta)
    )
}

fn render_image(root: &Path, path: &Path) -> String {
    let title = file_title(path);
    let encoded = file_encoded(root, path);
    let backlinks = backlinks_placeholder(&encoded);
    let size = fs::metadata(path)
        .map(|metadata| human_file_size(metadata.len()))
        .unwrap_or_default();
    let actions = file_actions_html(&encoded, &size);
    single_page(
        &title,
        &format!(
            "<article class=\"file-preview\"><img src=\"/asset/{encoded}\" alt=\"{}\" decoding=\"async\">{actions}</article>{backlinks}",
            esc(&title)
        ),
    )
}

fn render_pdf(root: &Path, path: &Path) -> String {
    let title = file_title(path);
    let encoded = file_encoded(root, path);
    let backlinks = backlinks_placeholder(&encoded);
    let size = fs::metadata(path)
        .map(|metadata| human_file_size(metadata.len()))
        .unwrap_or_default();
    let actions = file_actions_html(&encoded, &size);
    single_page(
        &title,
        &format!(
            "<article class=\"file-preview pdf-viewer\"><iframe class=\"pdf-embed\" src=\"/media/{encoded}\" title=\"{}\" loading=\"eager\"></iframe>{actions}</article>{backlinks}",
            esc(&title)
        ),
    )
}

fn render_video(root: &Path, path: &Path) -> String {
    let title = file_title(path);
    let encoded = file_encoded(root, path);
    let backlinks = backlinks_placeholder(&encoded);
    let size = fs::metadata(path)
        .map(|metadata| human_file_size(metadata.len()))
        .unwrap_or_default();
    let actions = file_actions_html(&encoded, &size);
    single_page(
        &title,
        &format!(
            "<article class=\"file-preview media-viewer\"><video class=\"media-player\" controls preload=\"metadata\" playsinline src=\"/media/{encoded}\">Your browser cannot play this video. <a href=\"/download/{encoded}\">Download it instead.</a></video>{actions}</article>{backlinks}"
        ),
    )
}

fn render_audio(root: &Path, path: &Path) -> String {
    let title = file_title(path);
    let encoded = file_encoded(root, path);
    let backlinks = backlinks_placeholder(&encoded);
    let size = fs::metadata(path)
        .map(|metadata| human_file_size(metadata.len()))
        .unwrap_or_default();
    let actions = file_actions_html(&encoded, &size);
    single_page(
        &title,
        &format!(
            "<article class=\"file-preview media-viewer\"><audio class=\"media-player audio-player\" controls preload=\"metadata\" src=\"/media/{encoded}\">Your browser cannot play this audio. <a href=\"/download/{encoded}\">Download it instead.</a></audio>{actions}</article>{backlinks}"
        ),
    )
}

const MAX_CODE_VIEW_BYTES: usize = 2 * 1024 * 1024;

fn render_code(root: &Path, path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_CODE_VIEW_BYTES as u64 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    let source = String::from_utf8(bytes).ok()?;
    let title = file_title(path);
    let encoded = file_encoded(root, path);
    let backlinks = backlinks_placeholder(&encoded);
    let language = code_language(path);
    let lines = source.lines().count().max(1);
    let meta = format!(
        "{language} · {lines} {} · {}",
        if lines == 1 { "line" } else { "lines" },
        human_file_size(source.len() as u64)
    );
    let actions = file_actions_html(&encoded, &meta);
    Some(single_page(
        &title,
        &format!(
            "<article class=\"file-preview code-preview\"><pre class=\"code-view\" tabindex=\"0\"><code data-code-view=\"true\" data-language=\"{}\" data-raw-url=\"/media/{encoded}\">{}</code></pre>{actions}</article>{backlinks}",
            esc(language),
            esc(&source)
        ),
    ))
}

fn render_unsupported(root: &Path, path: &Path, reason: &str) -> String {
    let title = file_title(path);
    let encoded = file_encoded(root, path);
    let backlinks = backlinks_placeholder(&encoded);
    let size = fs::metadata(path)
        .map(|metadata| human_file_size(metadata.len()))
        .unwrap_or_default();
    let actions = file_actions_html(&encoded, &size);
    single_page(
        &title,
        &format!(
            "<article class=\"file-fallback\"><div class=\"file-fallback-icon\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#i-file\"/></svg></div><h2>This file cannot be displayed in VaultLite</h2><p class=\"file-fallback-name\">{}</p><p class=\"file-fallback-message\">{}</p>{actions}</article>{backlinks}",
            esc(&title),
            esc(reason)
        ),
    )
}

fn render_file_view(root: &Path, path: &Path) -> String {
    if is_pdf(path) {
        render_pdf(root, path)
    } else if is_video(path) {
        render_video(root, path)
    } else if is_audio(path) {
        render_audio(root, path)
    } else if is_image(path) {
        render_image(root, path)
    } else if is_code_file(path) {
        render_code(root, path).unwrap_or_else(|| {
            render_unsupported(
                root,
                path,
                "This file is too large or not valid UTF-8 to display as text.",
            )
        })
    } else {
        render_unsupported(
            root,
            path,
            "This file type is not supported by VaultLite's built-in viewers. You can download it or open the raw file in your browser.",
        )
    }
}

/// Canvas files are rendered client-side from their JSON source so the board
/// can be panned and zoomed without shipping a large HTML tree from Rust.
fn render_canvas(root: &Path, path: &Path) -> String {
    let relative = path
        .strip_prefix(root)
        .map(normalized_rel)
        .unwrap_or_default();
    let encoded = url_path(&relative);
    single_page(
        &stem_title(path),
        &format!(
            "<div class=\"canvas-host\" id=\"canvas-host\" data-canvas-url=\"/canvas-data/{}\"><div class=\"canvas-status\">Loading canvas…</div></div>",
            encoded
        ),
    )
}

/// Graph view shell. Nodes and links arrive as compact cached JSON from
/// `/graph-data` and are laid out and drawn client-side on a single canvas.
fn render_graph() -> String {
    format!(
        "<div class=\"layout graph-layout\"><main><h1 class=\"note-title\">Graph</h1><div class=\"graph-host\" id=\"graph-host\" data-graph-url=\"/graph-data\"><div class=\"graph-status\">Loading graph…</div></div></main>{}</div>",
        toc_aside("")
    )
}

/// Symbol identifiers from the inline SVG sprite in `assets/page.html`.
fn file_icon(path: &Path) -> &'static str {
    if is_image(path) {
        "i-image"
    } else if is_markdown(path) {
        "i-file-text"
    } else if is_base(path) {
        "i-table"
    } else if is_canvas(path) {
        "i-canvas"
    } else if is_pdf(path) {
        "i-file-text"
    } else if is_video(path) {
        "i-video"
    } else if is_audio(path) {
        "i-audio"
    } else if is_code_file(path) {
        "i-code"
    } else {
        "i-file"
    }
}

fn nav(root: &Path, current: &Path) -> String {
    fn walk(root: &Path, dir: &Path, current: &Path, output: &mut String) {
        if let Ok(entries) = fs::read_dir(dir) {
            let mut entries: Vec<(std::fs::DirEntry, std::fs::FileType, String)> = entries
                .flatten()
                .filter_map(|entry| {
                    let file_type = entry.file_type().ok()?;
                    if file_type.is_symlink() {
                        return None;
                    }
                    let name = entry.file_name().to_string_lossy().to_string();
                    Some((entry, file_type, name))
                })
                .collect();
            entries.sort_by(|left, right| {
                (!left.1.is_dir(), &left.2).cmp(&(!right.1.is_dir(), &right.2))
            });
            for (entry, file_type, name) in entries {
                let path = entry.path();
                let relative = path.strip_prefix(root).unwrap_or(&path);
                let relative_text = normalized_rel(relative);
                let hidden_entry = name.starts_with('.');
                if file_type.is_dir() {
                    output.push_str(&format!(
                        "<details class=\"folder{}\" data-name=\"{}\" data-path=\"{}\" data-relative-path=\"{}\"><summary><span class=\"entry-icon\"><svg class=\"icon folder-closed\" aria-hidden=\"true\"><use href=\"#i-folder\"/></svg><svg class=\"icon folder-open\" aria-hidden=\"true\"><use href=\"#i-folder-open\"/></svg></span><span class=\"entry-label\">{}</span></summary><div class=\"folder-children\">",
                        if hidden_entry { " hidden-entry" } else { "" },
                        esc(&name.to_lowercase()),
                        esc(&relative_text.to_lowercase()),
                        esc(&relative_text),
                        esc(&name)
                    ));
                    walk(root, &path, current, output);
                    output.push_str("</div></details>");
                } else if file_type.is_file() {
                    let markdown_file = is_markdown(&path);
                    let canvas_file = is_canvas(&path);
                    let is_current = (markdown_file || canvas_file) && relative == current;
                    let destination =
                        format!("/{}/{}", content_route(&path), url_path(&relative_text));
                    let target_attr = if is_pdf(&path) {
                        " target=\"_blank\" rel=\"noopener\""
                    } else {
                        ""
                    };
                    let label = if markdown_file || canvas_file {
                        path.file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string()
                    } else {
                        name.clone()
                    };
                    output.push_str(&format!(
                        "<a class=\"file{} {}\" data-name=\"{}\" data-path=\"{}\" data-relative-path=\"{}\" href=\"{}\"{}><span class=\"entry-icon\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#{}\"/></svg></span><span class=\"entry-label\">{}</span></a>",
                        if is_current { "active" } else { "" },
                        if hidden_entry { "hidden-entry" } else { "visible-entry" },
                        esc(&label.to_lowercase()),
                        esc(&relative_text.to_lowercase()),
                        esc(&relative_text),
                        destination,
                        target_attr,
                        file_icon(&path),
                        esc(&label)
                    ));
                }
            }
        }
    }

    let mut output = String::new();
    walk(root, root, current, &mut output);
    output
}

const PAGE_TEMPLATE: &str = include_str!("assets/page.html");
const APP_CSS: &str = include_str!("assets/app.css");
const APP_JS: &str = include_str!("assets/app.js");

struct PageTemplate {
    before_title: &'static str,
    after_title: &'static str,
    after_css: &'static str,
    after_nav: &'static str,
    after_content: &'static str,
    after_config: &'static str,
    after_js: &'static str,
}

fn page_template() -> &'static PageTemplate {
    static TEMPLATE: OnceLock<PageTemplate> = OnceLock::new();
    TEMPLATE.get_or_init(|| {
        let (before_title, rest) = PAGE_TEMPLATE.split_once("__TITLE__").unwrap();
        let (after_title, rest) = rest.split_once("__CSS__").unwrap();
        let (after_css, rest) = rest.split_once("__NAV__").unwrap();
        let (after_nav, rest) = rest.split_once("__CONTENT__").unwrap();
        let (after_content, rest) = rest.split_once("__CONFIG__").unwrap();
        let (after_config, after_js) = rest.split_once("__JS__").unwrap();
        PageTemplate {
            before_title,
            after_title,
            after_css,
            after_nav,
            after_content,
            after_config,
            after_js,
        }
    })
}

enum PageChunk {
    Static(&'static str),
    Shared(Arc<str>),
    Owned(String),
}

impl PageChunk {
    fn len(&self) -> usize {
        match self {
            PageChunk::Static(value) => value.len(),
            PageChunk::Shared(value) => value.len(),
            PageChunk::Owned(value) => value.len(),
        }
    }

    fn as_bytes(&self) -> &[u8] {
        match self {
            PageChunk::Static(value) => value.as_bytes(),
            PageChunk::Shared(value) => value.as_bytes(),
            PageChunk::Owned(value) => value.as_bytes(),
        }
    }

    #[cfg(test)]
    fn push_to(&self, output: &mut String) {
        match self {
            PageChunk::Static(value) => output.push_str(value),
            PageChunk::Shared(value) => output.push_str(value),
            PageChunk::Owned(value) => output.push_str(value),
        }
    }
}

struct PageReader {
    chunks: Vec<PageChunk>,
    chunk_index: usize,
    offset: usize,
}

impl Read for PageReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        while self.chunk_index < self.chunks.len() {
            let chunk = self.chunks[self.chunk_index].as_bytes();
            if self.offset >= chunk.len() {
                self.chunk_index += 1;
                self.offset = 0;
                continue;
            }
            let count = buffer.len().min(chunk.len() - self.offset);
            buffer[..count].copy_from_slice(&chunk[self.offset..self.offset + count]);
            self.offset += count;
            return Ok(count);
        }
        Ok(0)
    }
}

fn page_chunks(
    title: &str,
    content: PageChunk,
    nav_html: Arc<str>,
    config_json: Arc<str>,
) -> Vec<PageChunk> {
    let template = page_template();
    vec![
        PageChunk::Static(template.before_title),
        PageChunk::Owned(esc(title)),
        PageChunk::Static(template.after_title),
        PageChunk::Static(APP_CSS),
        PageChunk::Static(template.after_css),
        PageChunk::Shared(nav_html),
        PageChunk::Static(template.after_nav),
        content,
        PageChunk::Static(template.after_content),
        PageChunk::Shared(config_json),
        PageChunk::Static(template.after_config),
        PageChunk::Static(APP_JS),
        PageChunk::Static(template.after_js),
    ]
}

#[cfg(test)]
fn page(title: &str, content: &str, nav_html: &str, config_json: &str) -> String {
    let chunks = page_chunks(
        title,
        PageChunk::Owned(content.to_string()),
        Arc::from(nav_html),
        Arc::from(config_json),
    );
    let capacity = chunks.iter().map(PageChunk::len).sum();
    let mut output = String::with_capacity(capacity);
    for chunk in &chunks {
        chunk.push_to(&mut output);
    }
    output
}

fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" | "xhtml" => "text/html; charset=utf-8",
        "css" | "scss" | "sass" | "less" => "text/css; charset=utf-8",
        "js" | "mjs" | "cjs" | "jsx" => "text/javascript; charset=utf-8",
        "ts" | "tsx" | "txt" | "text" | "log" | "rst" | "tex" | "adoc" | "py" | "pyw" | "rs"
        | "go" | "java" | "kt" | "kts" | "scala" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp"
        | "hh" | "cs" | "rb" | "php" | "pl" | "pm" | "lua" | "r" | "swift" | "dart" | "sh"
        | "bash" | "zsh" | "fish" | "ksh" | "bat" | "cmd" | "ps1" | "psm1" | "sql" | "toml"
        | "yaml" | "yml" | "ini" | "cfg" | "conf" | "properties" | "gradle" | "groovy" | "env"
        | "graphql" | "gql" | "proto" | "vue" | "svelte" | "astro" | "mdx" | "jsonc" | "json5"
        | "dockerfile" | "makefile" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "tsv" => "text/tab-separated-values; charset=utf-8",
        "md" | "markdown" => "text/markdown; charset=utf-8",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "tif" | "tiff" => "image/tiff",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "ogv" => "video/ogg",
        "mkv" => "video/x-matroska",
        "json" => "application/json; charset=utf-8",
        "canvas" => "application/json; charset=utf-8",
        "xml" => "application/xml",
        _ => "application/octet-stream",
    }
}

fn send_text_with_headers(
    request: tiny_http::Request,
    status: u16,
    body: String,
    mime: &str,
    headers: &[(&str, &str)],
) {
    let mut response = Response::from_string(body).with_status_code(StatusCode(status));
    if let Ok(header) = Header::from_bytes("Content-Type", mime) {
        response = response.with_header(header);
    }
    for (name, value) in headers {
        if let Ok(header) = Header::from_bytes(*name, *value) {
            response = response.with_header(header);
        }
    }
    let _ = request.respond(response);
}

fn send_text(request: tiny_http::Request, status: u16, body: String, mime: &str) {
    send_text_with_headers(request, status, body, mime, &[]);
}

struct SharedReader {
    data: Arc<str>,
    position: usize,
}

impl Read for SharedReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let bytes = self.data.as_bytes();
        if self.position >= bytes.len() {
            return Ok(0);
        }
        let count = buffer.len().min(bytes.len() - self.position);
        buffer[..count].copy_from_slice(&bytes[self.position..self.position + count]);
        self.position += count;
        Ok(count)
    }
}

fn send_shared_text(request: tiny_http::Request, status: u16, body: Arc<str>, mime: &str) {
    let mut headers = Vec::with_capacity(1);
    if let Ok(header) = Header::from_bytes("Content-Type", mime) {
        headers.push(header);
    }
    let length = body.len();
    let reader = SharedReader {
        data: body,
        position: 0,
    };
    let response = Response::new(StatusCode(status), headers, reader, Some(length), None);
    let _ = request.respond(response);
}

fn send_file(request: tiny_http::Request, path: &Path, inline: bool) {
    let disposition = if inline {
        Some("inline".to_string())
    } else {
        None
    };
    send_file_with_disposition(request, path, disposition);
}

fn parse_range_header(value: &str, total: u64) -> Option<(u64, u64)> {
    let range = value.trim().strip_prefix("bytes=")?;
    let (start_text, end_text) = range.split_once('-')?;
    if total == 0 {
        return None;
    }
    if start_text.trim().is_empty() {
        let suffix: u64 = end_text.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        Some((start, total - 1))
    } else {
        let start: u64 = start_text.trim().parse().ok()?;
        let end = if end_text.trim().is_empty() {
            total - 1
        } else {
            end_text.trim().parse::<u64>().ok()?.min(total - 1)
        };
        if start <= end && start < total {
            Some((start, end))
        } else {
            None
        }
    }
}

fn attachment_disposition(path: &Path) -> String {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let fallback: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    let fallback = if fallback.trim_matches('_').is_empty() {
        "download".to_string()
    } else {
        fallback
    };
    format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        fallback,
        utf8_percent_encode(&name, NON_ALPHANUMERIC)
    )
}

fn send_file_with_disposition(
    request: tiny_http::Request,
    path: &Path,
    disposition: Option<String>,
) {
    let Ok(mut file) = fs::File::open(path) else {
        send_text(
            request,
            500,
            if is_image(path) {
                "Unable to read image".into()
            } else {
                "Unable to read file".into()
            },
            "text/plain; charset=utf-8",
        );
        return;
    };
    let metadata = file.metadata().ok();
    let total = metadata
        .as_ref()
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    let etag = metadata
        .as_ref()
        .map(|metadata| format!("\"{}\"", file_etag(metadata)))
        .unwrap_or_else(String::new);
    let mime = content_type(path);
    let range_header = request_header(&request, "range").map(str::to_string);
    let partial = range_header
        .as_deref()
        .and_then(|value| parse_range_header(value, total));
    let make_headers = |partial_length: Option<(u64, u64)>| {
        let mut headers = Vec::new();
        let mut push = |name: &str, value: &str| {
            if let Ok(header) = Header::from_bytes(name, value) {
                headers.push(header);
            }
        };
        push("Content-Type", mime);
        push("X-Content-Type-Options", "nosniff");
        push("Cache-Control", "no-cache");
        push("Accept-Ranges", "bytes");
        if !etag.is_empty() {
            push("ETag", &etag);
        }
        if mime.starts_with("text/html") || mime == "image/svg+xml" || mime == "application/xml" {
            push(
                "Content-Security-Policy",
                "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:",
            );
        }
        if let Some(disposition) = &disposition {
            push("Content-Disposition", disposition);
        }
        if let Some((start, end)) = partial_length {
            push("Content-Range", &format!("bytes {start}-{end}/{total}"));
        }
        headers
    };
    if let Some((start, end)) = partial {
        let length = end - start + 1;
        if length <= usize::MAX as u64 && file.seek(SeekFrom::Start(start)).is_ok() {
            let headers = make_headers(Some((start, end)));
            let reader = file.take(length);
            let response = Response::new(
                StatusCode(206),
                headers,
                reader,
                Some(length as usize),
                None,
            );
            let _ = request.respond(response);
            return;
        }
    }
    let headers = make_headers(None);
    let mut response = Response::from_file(file);
    for header in headers {
        response = response.with_header(header);
    }
    let _ = request.respond(response);
}

fn valid_host_authority(authority: &str) -> bool {
    let authority = authority.trim();
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let Some(close) = rest.find(']') else {
            return false;
        };
        let after = &rest[close + 1..];
        let port = if after.is_empty() {
            None
        } else {
            let Some(value) = after.strip_prefix(':') else {
                return false;
            };
            Some(value)
        };
        (&rest[..close], port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if host.contains(':') {
            return false;
        }
        (host, Some(port))
    } else {
        (authority, None)
    };
    if let Some(port) = port {
        if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        if !port.parse::<u16>().is_ok_and(|value| value != 0) {
            return false;
        }
    }
    host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok()
}

fn host_header_allowed(request: &tiny_http::Request) -> bool {
    request_header(request, "host")
        .map(valid_host_authority)
        .unwrap_or(false)
}

fn api_origin_allowed(request: &tiny_http::Request) -> bool {
    let Some(origin) = request_header(request, "origin") else {
        return true;
    };
    let Some(host) = request_header(request, "host") else {
        return false;
    };
    let origin = origin.trim();
    let authority = if let Some(value) = origin.strip_prefix("http://") {
        value
    } else if let Some(value) = origin.strip_prefix("https://") {
        value
    } else {
        return false;
    };
    !authority.contains('/')
        && !authority.contains('@')
        && authority.eq_ignore_ascii_case(host.trim())
}

fn remote_write_route(route: &str) -> bool {
    route.starts_with("/api/note/") || route.starts_with("/api/files/")
}

fn api_remote_access_allowed(from_loopback: bool, allow_remote_write: bool, route: &str) -> bool {
    from_loopback || (allow_remote_write && remote_write_route(route))
}

fn api_authorized(request: &tiny_http::Request, state: &AppState) -> bool {
    request.headers().iter().any(|header| {
        header
            .field
            .as_str()
            .as_str()
            .eq_ignore_ascii_case("x-vaultlite-token")
            && header.value.as_str() == state.token
    })
}

fn open_path(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "android")]
    {
        let _ = path;
        Ok(())
    }
    #[cfg(not(target_os = "android"))]
    {
        #[cfg(target_os = "windows")]
        let child = process::Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .spawn();
        #[cfg(target_os = "macos")]
        let child = process::Command::new("open").arg(path).spawn();
        #[cfg(all(unix, not(target_os = "macos")))]
        let child = process::Command::new("xdg-open").arg(path).spawn();
        child.map(|_| ())
    }
}

fn open_folder(path: &Path) -> std::io::Result<()> {
    open_path(path)
}

const MAX_EDIT_BYTES: usize = 16 * 1024 * 1024;

fn invalidate_note_caches(state: &AppState, path: &Path) {
    if let Ok(mut cache) = state.note_cache.lock() {
        if let Some(previous) = cache.entries.remove(path) {
            cache.bytes = cache.bytes.saturating_sub(previous.html.len());
            cache.oldest.retain(|candidate| candidate != path);
        }
    }
    if let Ok(mut cache) = state.frontmatter_cache.lock() {
        if let Some(previous) = cache.entries.remove(path) {
            cache.bytes = cache.bytes.saturating_sub(previous.bytes);
            cache.oldest.retain(|candidate| candidate != path);
        }
    }
}

enum BodyReadError {
    TooLarge,
    Invalid,
}

fn read_limited_body(
    request: &mut tiny_http::Request,
    limit: usize,
) -> Result<String, BodyReadError> {
    let mut bytes = Vec::new();
    request
        .as_reader()
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| BodyReadError::Invalid)?;
    if bytes.len() > limit {
        return Err(BodyReadError::TooLarge);
    }
    String::from_utf8(bytes).map_err(|_| BodyReadError::Invalid)
}

fn file_etag(metadata: &fs::Metadata) -> String {
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{:x}-{:x}", metadata.len(), modified)
}

fn content_etag(bytes: &[u8]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:x}-{:x}", bytes.len(), hash)
}

fn etag_for_path(path: &Path) -> Option<String> {
    fs::read(path).ok().map(|bytes| content_etag(&bytes))
}

fn request_header<'a>(request: &'a tiny_http::Request, wanted: &str) -> Option<&'a str> {
    request.headers().iter().find_map(|header| {
        if header.field.as_str().as_str().eq_ignore_ascii_case(wanted) {
            Some(header.value.as_str())
        } else {
            None
        }
    })
}

fn backup_note_to(directory: &Path, root: &Path, path: &Path, content: &[u8]) {
    if fs::create_dir_all(directory).is_err() {
        return;
    }
    let relative = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace(['/', '\\'], "__");
    let safe_name: String = relative
        .chars()
        .filter(|character| !character.is_control())
        .take(120)
        .collect();
    let safe_name = if safe_name.is_empty() {
        "note"
    } else {
        safe_name.as_str()
    };
    let stamp = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let mut sequence = 0u64;
    let target = loop {
        let name = format!("{stamp:020}-{sequence:06}-{safe_name}.md");
        let candidate = directory.join(name);
        if !candidate.exists() {
            break candidate;
        }
        sequence += 1;
    };
    if fs::write(&target, content).is_err() {
        return;
    }
    // Keep the newest 50 backups; timestamps prefix each filename so lexical
    // order is chronological.
    if let Ok(entries) = fs::read_dir(directory) {
        let mut names: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if path.extension().and_then(|value| value.to_str()) == Some("md") {
                    Some(path)
                } else {
                    None
                }
            })
            .collect();
        if names.len() > 50 {
            names.sort();
            let remove_count = names.len() - 50;
            for path in names.into_iter().take(remove_count) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn backup_note(root: &Path, path: &Path, content: &[u8]) {
    if cfg!(test) && env::var_os("VAULTLITE_BACKUP_DIR").is_none() {
        return;
    }
    let directory = env::var_os("VAULTLITE_BACKUP_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| config::config_dir().join("backups"));
    backup_note_to(&directory, root, path, content);
}

fn write_note_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Note has no parent directory"))?;
    let stamp = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temporary = parent.join(format!(".vaultlite-tmp-{}-{}", process::id(), stamp));
    let result = (|| -> std::io::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        let mut file = options.open(&temporary)?;
        file.write_all(content.as_bytes())?;
        let fsync = env::var_os("VAULTLITE_FSYNC_SAVES").is_some();
        if fsync {
            file.sync_all()?;
        }
        if let Ok(metadata) = fs::metadata(path) {
            let _ = file.set_permissions(metadata.permissions());
        }
        drop(file);
        fs::rename(&temporary, path)?;
        if fsync {
            if let Ok(directory) = fs::File::open(parent) {
                let _ = directory.sync_all();
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

const ARCHIVE_JOB_MAX_AGE: Duration = Duration::from_secs(3600);

struct ArchiveJob {
    filename: String,
    path: PathBuf,
    stage: String,
    files_done: u64,
    files_total: u64,
    bytes_done: u64,
    bytes_total: u64,
    archive_bytes: u64,
    error: Option<String>,
    created: SystemTime,
    cancel_requested: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArchiveMode {
    Notes,
    Media,
    Whole,
    WholeNoObsidian,
    Custom,
}

impl ArchiveMode {
    fn as_str(self) -> &'static str {
        match self {
            ArchiveMode::Notes => "notes",
            ArchiveMode::Media => "media",
            ArchiveMode::Whole => "whole",
            ArchiveMode::WholeNoObsidian => "whole-no-obsidian",
            ArchiveMode::Custom => "custom",
        }
    }
}

#[derive(Clone)]
enum ArchivePattern {
    Plain(String),
    Regex(Regex),
}

impl ArchivePattern {
    fn matches_extension(&self, extension: &str) -> bool {
        match self {
            ArchivePattern::Plain(value) => extension.eq_ignore_ascii_case(value),
            ArchivePattern::Regex(regex) => {
                regex.is_match(extension) || regex.is_match(&format!(".{extension}"))
            }
        }
    }

    fn matches_folder(&self, relative: &Path) -> bool {
        let rel = normalized_rel(relative).replace('\\', "/").to_lowercase();
        if rel.is_empty() {
            return false;
        }
        match self {
            ArchivePattern::Plain(value) => {
                let value = value.trim_matches('/').to_lowercase();
                if value.is_empty() {
                    return false;
                }
                if value.contains('/') {
                    rel == value
                        || rel.starts_with(&format!("{value}/"))
                        || rel.contains(&format!("/{value}/"))
                        || rel.ends_with(&format!("/{value}"))
                } else {
                    rel.split('/').any(|part| part == value)
                }
            }
            ArchivePattern::Regex(regex) => {
                if regex.is_match(&rel) {
                    return true;
                }
                let parts: Vec<&str> = rel.split('/').collect();
                let mut joined = String::new();
                for part in parts.iter().take(parts.len().saturating_sub(1)) {
                    if !joined.is_empty() {
                        joined.push('/');
                    }
                    joined.push_str(part);
                    if regex.is_match(&joined) || regex.is_match(&format!("{joined}/")) {
                        return true;
                    }
                }
                false
            }
        }
    }
}

fn split_archive_patterns(raw: &str) -> Vec<String> {
    let chars: Vec<char> = raw.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        while index < chars.len() && (chars[index].is_whitespace() || chars[index] == ',') {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        if chars[index] == '/' {
            if let Some(end) = regex_literal_scan(&chars, index) {
                let after = end;
                if after >= chars.len() || chars[after].is_whitespace() || chars[after] == ',' {
                    tokens.push(chars[index..end].iter().collect());
                    index = end;
                    continue;
                }
            }
        }
        let mut token = String::new();
        while index < chars.len() && !chars[index].is_whitespace() && chars[index] != ',' {
            if chars[index] == '\\' && index + 1 < chars.len() {
                token.push(chars[index]);
                token.push(chars[index + 1]);
                index += 2;
            } else {
                token.push(chars[index]);
                index += 1;
            }
        }
        if !token.is_empty() {
            tokens.push(token);
        }
    }
    tokens
}

fn parse_archive_patterns(raw: &str, extension_mode: bool) -> Result<Vec<ArchivePattern>, String> {
    let mut patterns = Vec::new();
    for token in split_archive_patterns(raw) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        if let Some((pattern, flags)) = regex_literal_parts(token) {
            let regex = archive_regex(&pattern, &flags, token)?;
            patterns.push(ArchivePattern::Regex(regex));
            continue;
        }
        if extension_mode && token.starts_with('*') && !token.trim_start_matches('*').contains('*')
        {
            let normalized = token
                .trim_start_matches('*')
                .trim_start_matches('.')
                .to_ascii_lowercase();
            if !normalized.is_empty() {
                patterns.push(ArchivePattern::Plain(normalized));
            }
            continue;
        }
        let regex_like = token
            .contains(['|', '^', '$', '[', ']', '(', ')', '{', '}', '+', '?', '\\'])
            || (token.contains('*') && !token.starts_with("*."));
        if regex_like {
            let regex = archive_regex(token, "", token)?;
            patterns.push(ArchivePattern::Regex(regex));
            continue;
        }
        if extension_mode {
            let normalized = token
                .trim()
                .trim_start_matches('*')
                .trim_start_matches('.')
                .to_ascii_lowercase();
            if !normalized.is_empty() {
                patterns.push(ArchivePattern::Plain(normalized));
            }
        } else {
            let normalized = token.trim_matches('/').replace('\\', "/");
            if !normalized.is_empty() {
                patterns.push(ArchivePattern::Plain(normalized));
            }
        }
    }
    Ok(patterns)
}

fn archive_regex(pattern: &str, flags: &str, source: &str) -> Result<Regex, String> {
    if pattern.is_empty() {
        return Err(format!("Archive regex is empty: {source}"));
    }
    let mut builder = RegexBuilder::new(pattern);
    builder
        .case_insensitive(true)
        .multi_line(flags.contains('m'))
        .dot_matches_new_line(flags.contains('s'))
        .ignore_whitespace(flags.contains('x'))
        .swap_greed(flags.contains('U'))
        .size_limit(2 * 1024 * 1024);
    builder
        .build()
        .map_err(|error| format!("Invalid archive regex {source:?}: {error}"))
}

fn archive_target_relative(raw: &str) -> Result<Option<PathBuf>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "." {
        return Ok(None);
    }
    let path = Path::new(trimmed);
    if path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err("Archive path must stay inside the vault".into());
    }
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(value) => clean.push(value),
            _ => return Err("Archive path must stay inside the vault".into()),
        }
    }
    if clean.as_os_str().is_empty() {
        Ok(None)
    } else {
        Ok(Some(clean))
    }
}

fn resolve_archive_target(root: &Path, raw: &str) -> Result<Option<PathBuf>, String> {
    let Some(relative) = archive_target_relative(raw)? else {
        return Ok(None);
    };
    let joined = root.join(&relative);
    let metadata = fs::symlink_metadata(&joined)
        .map_err(|_| "Selected archive file or folder was not found".to_string())?;
    if metadata.file_type().is_symlink() {
        return Err("Selected archive path cannot be a symlink".into());
    }
    let canonical = joined
        .canonicalize()
        .map_err(|_| "Selected archive file or folder was not found".to_string())?;
    if !canonical.starts_with(root) || canonical == root {
        return Err("Archive path must stay inside the vault".into());
    }
    if !metadata.is_file() && !metadata.is_dir() {
        return Err("Selected archive path must be a file or folder".into());
    }
    Ok(Some(relative))
}

struct ArchiveFilter {
    mode: ArchiveMode,
    include: Vec<ArchivePattern>,
    exclude: Vec<ArchivePattern>,
    include_folders: Vec<ArchivePattern>,
    exclude_folders: Vec<ArchivePattern>,
    target: Option<PathBuf>,
}

impl ArchiveFilter {
    #[cfg(test)]
    fn from_request(mode: &str, include: &str, exclude: &str) -> Result<Self, String> {
        Self::from_request_full(mode, include, exclude, "", "", None)
    }

    fn from_request_full(
        mode: &str,
        include: &str,
        exclude: &str,
        include_folders: &str,
        exclude_folders: &str,
        target: Option<&str>,
    ) -> Result<Self, String> {
        let mode = match mode.trim().to_ascii_lowercase().as_str() {
            "notes" => ArchiveMode::Notes,
            "media" => ArchiveMode::Media,
            "whole" | "vault" | "all" => ArchiveMode::Whole,
            "whole-no-obsidian"
            | "whole_without_obsidian"
            | "whole-without-obsidian"
            | "no-obsidian" => ArchiveMode::WholeNoObsidian,
            "custom" => ArchiveMode::Custom,
            other => return Err(format!("Unknown archive mode: {other}")),
        };
        Ok(Self {
            mode,
            include: parse_archive_patterns(include, true)?,
            exclude: parse_archive_patterns(exclude, true)?,
            include_folders: parse_archive_patterns(include_folders, false)?,
            exclude_folders: parse_archive_patterns(exclude_folders, false)?,
            target: match target {
                Some(value) => archive_target_relative(value)?,
                None => None,
            },
        })
    }

    /// Whole-vault backups and custom archives with no positive filters keep
    /// hidden entries such as `.obsidian`. Notes/media presets skip dotfiles.
    fn include_hidden(&self) -> bool {
        matches!(self.mode, ArchiveMode::Whole | ArchiveMode::WholeNoObsidian)
            || (self.mode == ArchiveMode::Custom
                && self.include.is_empty()
                && self.include_folders.is_empty())
    }

    fn explicitly_includes_hidden(&self, relative: &Path) -> bool {
        !self.include_folders.is_empty()
            && self
                .include_folders
                .iter()
                .any(|pattern| pattern.matches_folder(relative))
    }

    fn matches(&self, relative: &Path) -> bool {
        if self.mode == ArchiveMode::WholeNoObsidian && has_obsidian_component(relative) {
            return false;
        }
        if self
            .exclude_folders
            .iter()
            .any(|pattern| pattern.matches_folder(relative))
        {
            return false;
        }
        if !self.include_folders.is_empty()
            && !self
                .include_folders
                .iter()
                .any(|pattern| pattern.matches_folder(relative))
        {
            return false;
        }
        let extension = archive_extension(relative);
        let extension_included = self.include.is_empty()
            || self
                .include
                .iter()
                .any(|pattern| pattern.matches_extension(&extension));
        let extension_excluded = self
            .exclude
            .iter()
            .any(|pattern| pattern.matches_extension(&extension));
        if !extension_included || extension_excluded {
            return false;
        }
        match self.mode {
            ArchiveMode::Notes => matches!(extension.as_str(), "md" | "markdown"),
            ArchiveMode::Media => {
                !extension.is_empty() && !matches!(extension.as_str(), "md" | "markdown")
            }
            ArchiveMode::Whole => true,
            ArchiveMode::WholeNoObsidian => true,
            ArchiveMode::Custom => true,
        }
    }
}

fn has_obsidian_component(relative: &Path) -> bool {
    relative.components().any(|component| match component {
        Component::Normal(value) => value
            .to_str()
            .is_some_and(|part| part.eq_ignore_ascii_case(".obsidian")),
        _ => false,
    })
}

fn archive_extension(path: &Path) -> String {
    path.extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

struct ArchiveEntry {
    path: PathBuf,
    name: String,
    size: u64,
}

struct CentralEntry {
    name: String,
    crc: u32,
    size: u64,
    offset: u64,
    time: u16,
    date: u16,
}

fn update_archive_job(job: &Arc<Mutex<ArchiveJob>>, update: impl FnOnce(&mut ArchiveJob)) {
    if let Ok(mut guard) = job.lock() {
        update(&mut guard);
    }
}

fn archive_canceled(job: &Arc<Mutex<ArchiveJob>>) -> bool {
    job.lock()
        .map(|progress| progress.cancel_requested)
        .unwrap_or(true)
}

fn create_archive_output(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn collect_archive_files(
    root: &Path,
    dir: &Path,
    filter: &ArchiveFilter,
    include_hidden: bool,
    entries: &mut Vec<ArchiveEntry>,
    total_bytes: &mut u64,
    job: &Arc<Mutex<ArchiveJob>>,
) -> Result<(), String> {
    if archive_canceled(job) {
        return Err("Archive canceled".into());
    }
    let read_dir =
        fs::read_dir(dir).map_err(|error| format!("Unable to read {}: {error}", dir.display()))?;
    let mut children: Vec<_> = read_dir.flatten().collect();
    children.sort_by_key(|entry| entry.file_name());
    for entry in children {
        if archive_canceled(job) {
            return Err("Archive canceled".into());
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let name_os = entry.file_name();
        let name_text = name_os.to_string_lossy();
        let path = entry.path();
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        if !include_hidden
            && name_text.starts_with('.')
            && !filter.explicitly_includes_hidden(relative)
        {
            continue;
        }
        if file_type.is_dir() {
            collect_archive_files(
                root,
                &path,
                filter,
                include_hidden,
                entries,
                total_bytes,
                job,
            )?;
        } else if file_type.is_file() {
            if name_text.contains(".vaultlite-tmp-") {
                continue;
            }
            if !filter.matches(relative) {
                continue;
            }
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            let name = normalized_rel(relative);
            entries.push(ArchiveEntry {
                path,
                name,
                size: metadata.len(),
            });
            *total_bytes = total_bytes.saturating_add(metadata.len());
            if entries.len() % 32 == 0 {
                let files_total = entries.len() as u64;
                let bytes_total = *total_bytes;
                update_archive_job(job, |progress| {
                    progress.files_total = files_total;
                    progress.bytes_total = bytes_total;
                });
            }
        }
    }
    Ok(())
}

fn crc32_table() -> &'static [u32; 256] {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (index, slot) in table.iter_mut().enumerate() {
            let mut value = index as u32;
            for _ in 0..8 {
                value = if value & 1 != 0 {
                    0xEDB8_8320 ^ (value >> 1)
                } else {
                    value >> 1
                };
            }
            *slot = value;
        }
        table
    })
}

fn crc32_update(crc: u32, bytes: &[u8]) -> u32 {
    let table = crc32_table();
    let mut value = !crc;
    for &byte in bytes {
        value = table[((value ^ byte as u32) & 0xFF) as usize] ^ (value >> 8);
    }
    !value
}

fn push_le16(buffer: &mut Vec<u8>, value: u16) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_le32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn utc_datetime(seconds: u64) -> (i32, u32, u32, u32, u32, u32) {
    let days = (seconds / 86_400) as i64;
    let remainder = (seconds % 86_400) as u32;
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    (
        year as i32,
        month as u32,
        day as u32,
        remainder / 3600,
        (remainder % 3600) / 60,
        remainder % 60,
    )
}

fn dos_datetime(time: SystemTime) -> (u16, u16) {
    let seconds = time
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let (year, month, day, hour, minute, second) = utc_datetime(seconds);
    let year = year.clamp(1980, 2107) as u16;
    let date = ((year - 1980) << 9) | ((month as u16) << 5) | day as u16;
    let time = ((hour as u16) << 11) | ((minute as u16) << 5) | (second as u16 / 2);
    (time, date)
}

fn write_zip_bytes<W: Write>(writer: &mut W, offset: &mut u64, bytes: &[u8]) -> Result<(), String> {
    writer
        .write_all(bytes)
        .map_err(|error| format!("Unable to write archive: {error}"))?;
    *offset += bytes.len() as u64;
    Ok(())
}

fn build_archive(
    root: &Path,
    filter: &ArchiveFilter,
    output_path: &Path,
    job: &Arc<Mutex<ArchiveJob>>,
) -> Result<(), String> {
    let existed = output_path.exists();
    let result = build_archive_inner(root, filter, output_path, job);
    if result.is_err() && !existed {
        let _ = fs::remove_file(output_path);
    }
    result
}

fn build_archive_inner(
    root: &Path,
    filter: &ArchiveFilter,
    output_path: &Path,
    job: &Arc<Mutex<ArchiveJob>>,
) -> Result<(), String> {
    let mut entries = Vec::new();
    let mut total_bytes = 0u64;
    if let Some(target) = filter.target.as_deref() {
        let target_path = root.join(target);
        let metadata = fs::symlink_metadata(&target_path)
            .map_err(|_| "Selected archive path was not found".to_string())?;
        if metadata.file_type().is_symlink() {
            return Err("Selected archive path cannot be a symlink".into());
        }
        let canonical = target_path
            .canonicalize()
            .map_err(|_| "Selected archive path was not found".to_string())?;
        if !canonical.starts_with(root) || canonical == root {
            return Err("Archive path must stay inside the vault".into());
        }
        if metadata.is_file() {
            let file_name = target
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_default();
            if !file_name.contains(".vaultlite-tmp-") && filter.matches(target) {
                entries.push(ArchiveEntry {
                    path: target_path,
                    name: normalized_rel(target),
                    size: metadata.len(),
                });
                total_bytes = metadata.len();
            }
        } else if metadata.is_dir() {
            let target_hidden = target
                .components()
                .any(|component| component.as_os_str().to_string_lossy().starts_with('.'));
            collect_archive_files(
                root,
                &target_path,
                filter,
                filter.include_hidden() || target_hidden,
                &mut entries,
                &mut total_bytes,
                job,
            )?;
        } else {
            return Err("Selected archive path must be a file or folder".into());
        }
    } else {
        collect_archive_files(
            root,
            root,
            filter,
            filter.include_hidden(),
            &mut entries,
            &mut total_bytes,
            job,
        )?;
    }
    let files_total = entries.len() as u64;
    update_archive_job(job, |progress| {
        progress.stage = "archiving".into();
        progress.files_total = files_total;
        progress.bytes_total = total_bytes;
        progress.files_done = 0;
        progress.bytes_done = 0;
        progress.archive_bytes = 0;
        progress.error = None;
    });
    if files_total > u16::MAX as u64 {
        return Err("Vault has too many files for the ZIP format (maximum 65535)".into());
    }
    if archive_canceled(job) {
        return Err("Archive canceled".into());
    }

    let file = create_archive_output(output_path)
        .map_err(|error| format!("Unable to create archive file: {error}"))?;
    let mut writer = BufWriter::with_capacity(128 * 1024, file);
    let mut offset = 0u64;
    let mut central = Vec::with_capacity(entries.len());
    let (dos_time, dos_date) = dos_datetime(SystemTime::now());
    let mut written_bytes = 0u64;

    for (completed_index, entry) in entries.iter().enumerate() {
        if archive_canceled(job) {
            return Err("Archive canceled".into());
        }
        if entry.size > u32::MAX as u64 {
            return Err(format!(
                "File is too large for the ZIP format: {}",
                entry.name
            ));
        }
        let name_bytes = entry.name.as_bytes();
        let name_len = u16::try_from(name_bytes.len())
            .map_err(|_| format!("File name is too long for the ZIP format: {}", entry.name))?;
        if offset > u32::MAX as u64 {
            return Err("Archive exceeds the 4 GiB ZIP format limit".into());
        }
        let local_offset = offset;
        let mut local_header = Vec::with_capacity(30);
        push_le32(&mut local_header, 0x0403_4b50);
        push_le16(&mut local_header, 20);
        push_le16(&mut local_header, 0x0808);
        push_le16(&mut local_header, 0);
        push_le16(&mut local_header, dos_time);
        push_le16(&mut local_header, dos_date);
        push_le32(&mut local_header, 0);
        push_le32(&mut local_header, 0);
        push_le32(&mut local_header, 0);
        push_le16(&mut local_header, name_len);
        push_le16(&mut local_header, 0);
        write_zip_bytes(&mut writer, &mut offset, &local_header)?;
        write_zip_bytes(&mut writer, &mut offset, name_bytes)?;

        let mut source = fs::File::open(&entry.path)
            .map_err(|error| format!("Unable to read {}: {error}", entry.name))?;
        let mut crc = 0u32;
        let mut size = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            if archive_canceled(job) {
                return Err("Archive canceled".into());
            }
            let count = source
                .read(&mut buffer)
                .map_err(|error| format!("Unable to read {}: {error}", entry.name))?;
            if count == 0 {
                break;
            }
            let chunk = &buffer[..count];
            crc = crc32_update(crc, chunk);
            write_zip_bytes(&mut writer, &mut offset, chunk)?;
            size += count as u64;
            if size > u32::MAX as u64 {
                return Err(format!(
                    "File is too large for the ZIP format: {}",
                    entry.name
                ));
            }
            let done_bytes = written_bytes + size;
            let archive_bytes = offset;
            update_archive_job(job, |progress| {
                progress.bytes_done = done_bytes;
                progress.archive_bytes = archive_bytes;
            });
        }
        let mut descriptor = Vec::with_capacity(16);
        push_le32(&mut descriptor, 0x0807_4b50);
        push_le32(&mut descriptor, crc);
        push_le32(&mut descriptor, size as u32);
        push_le32(&mut descriptor, size as u32);
        write_zip_bytes(&mut writer, &mut offset, &descriptor)?;
        central.push(CentralEntry {
            name: entry.name.clone(),
            crc,
            size,
            offset: local_offset,
            time: dos_time,
            date: dos_date,
        });
        written_bytes += size;
        let completed_files = completed_index as u64 + 1;
        let archive_bytes = offset;
        update_archive_job(job, |progress| {
            progress.files_done = completed_files;
            progress.bytes_done = written_bytes;
            progress.archive_bytes = archive_bytes;
        });
    }

    update_archive_job(job, |progress| {
        progress.stage = "finalizing".into();
    });
    if offset > u32::MAX as u64 {
        return Err("Archive exceeds the 4 GiB ZIP format limit".into());
    }
    let central_offset = offset;
    for entry in &central {
        let name_bytes = entry.name.as_bytes();
        let name_len = u16::try_from(name_bytes.len())
            .map_err(|_| format!("File name is too long for the ZIP format: {}", entry.name))?;
        let local_offset = u32::try_from(entry.offset)
            .map_err(|_| "Archive exceeds the 4 GiB ZIP format limit".to_string())?;
        let size = u32::try_from(entry.size)
            .map_err(|_| format!("File is too large for the ZIP format: {}", entry.name))?;
        let mut header = Vec::with_capacity(46);
        push_le32(&mut header, 0x0201_4b50);
        push_le16(&mut header, 20);
        push_le16(&mut header, 20);
        push_le16(&mut header, 0x0808);
        push_le16(&mut header, 0);
        push_le16(&mut header, entry.time);
        push_le16(&mut header, entry.date);
        push_le32(&mut header, entry.crc);
        push_le32(&mut header, size);
        push_le32(&mut header, size);
        push_le16(&mut header, name_len);
        push_le16(&mut header, 0);
        push_le16(&mut header, 0);
        push_le16(&mut header, 0);
        push_le16(&mut header, 0);
        push_le32(&mut header, 0);
        push_le32(&mut header, local_offset);
        write_zip_bytes(&mut writer, &mut offset, &header)?;
        write_zip_bytes(&mut writer, &mut offset, name_bytes)?;
    }
    let central_size = offset - central_offset;
    let entry_count = u16::try_from(central.len())
        .map_err(|_| "Vault has too many files for the ZIP format (maximum 65535)".to_string())?;
    let central_offset_u32 = u32::try_from(central_offset)
        .map_err(|_| "Archive exceeds the 4 GiB ZIP format limit".to_string())?;
    let central_size_u32 = u32::try_from(central_size)
        .map_err(|_| "Archive exceeds the 4 GiB ZIP format limit".to_string())?;
    let mut eocd = Vec::with_capacity(22);
    push_le32(&mut eocd, 0x0605_4b50);
    push_le16(&mut eocd, 0);
    push_le16(&mut eocd, 0);
    push_le16(&mut eocd, entry_count);
    push_le16(&mut eocd, entry_count);
    push_le32(&mut eocd, central_size_u32);
    push_le32(&mut eocd, central_offset_u32);
    push_le16(&mut eocd, 0);
    write_zip_bytes(&mut writer, &mut offset, &eocd)?;
    writer
        .flush()
        .map_err(|error| format!("Unable to finalize archive: {error}"))?;
    drop(writer);
    let archive_bytes = fs::metadata(output_path)
        .map(|metadata| metadata.len())
        .unwrap_or(offset);
    update_archive_job(job, |progress| {
        progress.stage = "ready".into();
        progress.files_done = progress.files_total;
        progress.bytes_done = progress.bytes_total;
        progress.archive_bytes = archive_bytes;
        progress.error = None;
    });
    Ok(())
}

fn archive_timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let (year, month, day, hour, minute, _) = utc_datetime(seconds);
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}")
}

fn sanitize_archive_name_part(value: &str) -> String {
    let sanitized: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = sanitized.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "vault".into()
    } else {
        trimmed
    }
}

fn archive_filename_for(root: &Path, mode: &str, target: Option<&Path>) -> String {
    let base = sanitize_archive_name_part(&vault_name(root));
    if let Some(target) = target {
        let target_name = target
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_default();
        if !target_name.is_empty() {
            let part = sanitize_archive_name_part(&target_name);
            return format!("{base}-{part}-{}.zip", archive_timestamp());
        }
    }
    format!("{base}-{mode}-{}.zip", archive_timestamp())
}

fn archive_job_json(job_id: &str, job: &ArchiveJob) -> String {
    format!(
        "{{\"job\":{},\"filename\":{},\"stage\":{},\"files_done\":{},\"files_total\":{},\"bytes_done\":{},\"bytes_total\":{},\"archive_bytes\":{},\"error\":{}}}",
        json_string(job_id),
        json_string(&job.filename),
        json_string(&job.stage),
        job.files_done,
        job.files_total,
        job.bytes_done,
        job.bytes_total,
        job.archive_bytes,
        job.error
            .as_deref()
            .map(json_string)
            .unwrap_or_else(|| "null".to_string())
    )
}

fn cleanup_archive_jobs(state: &AppState) {
    let Ok(mut jobs) = state.archive_jobs.lock() else {
        return;
    };
    let mut expired = Vec::new();
    for (job_id, job) in jobs.iter() {
        let old = job
            .lock()
            .ok()
            .and_then(|progress| progress.created.elapsed().ok())
            .map(|age| age > ARCHIVE_JOB_MAX_AGE)
            .unwrap_or(false);
        if old {
            expired.push(job_id.clone());
        }
    }
    for job_id in expired {
        if let Some(job) = jobs.remove(&job_id) {
            if let Ok(mut progress) = job.lock() {
                progress.cancel_requested = true;
                let _ = fs::remove_file(&progress.path);
            }
        }
    }
}

fn read_archive_job_request(request: &mut tiny_http::Request) -> Option<String> {
    let body = read_limited_body(request, 4096).ok()?;
    let value: serde_yaml::Value = serde_yaml::from_str(&body).ok()?;
    let job = value.get("job")?.as_str()?.trim().to_string();
    if job.is_empty()
        || job.len() > 128
        || !job.chars().all(|character| character.is_ascii_hexdigit())
    {
        return None;
    }
    Some(job)
}

fn start_archive_job(mut request: tiny_http::Request, state: &Arc<AppState>) {
    let body = match read_limited_body(&mut request, 64 * 1024) {
        Ok(body) => body,
        Err(BodyReadError::TooLarge) => {
            send_text(
                request,
                413,
                "Archive request is too large".into(),
                "text/plain; charset=utf-8",
            );
            return;
        }
        Err(BodyReadError::Invalid) => {
            send_text(
                request,
                400,
                "Invalid archive request".into(),
                "text/plain; charset=utf-8",
            );
            return;
        }
    };
    let value: serde_yaml::Value = serde_yaml::from_str(&body).unwrap_or(serde_yaml::Value::Null);
    let mode = value
        .get("mode")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("notes");
    let include = value
        .get("include")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let exclude = value
        .get("exclude")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let include_folders = value
        .get("includeFolders")
        .or_else(|| value.get("include_folders"))
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let exclude_folders = value
        .get("excludeFolders")
        .or_else(|| value.get("exclude_folders"))
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let target_raw = value
        .get("path")
        .or_else(|| value.get("target"))
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let target = match resolve_archive_target(&state.root, target_raw) {
        Ok(target) => target,
        Err(error) => {
            send_text(
                request,
                400,
                format!("{{\"error\":{}}}", json_string(&error)),
                "application/json; charset=utf-8",
            );
            return;
        }
    };
    let target_text = target.as_deref().map(normalized_rel);
    let filter = match ArchiveFilter::from_request_full(
        mode,
        include,
        exclude,
        include_folders,
        exclude_folders,
        target_text.as_deref(),
    ) {
        Ok(filter) => filter,
        Err(error) => {
            send_text(
                request,
                400,
                format!("{{\"error\":{}}}", json_string(&error)),
                "application/json; charset=utf-8",
            );
            return;
        }
    };
    cleanup_archive_jobs(state);
    let job_id = session_token();
    let filename =
        archive_filename_for(&state.root, filter.mode.as_str(), filter.target.as_deref());
    let path = env::temp_dir().join(format!(
        "vaultlite-archive-{}-{}.zip",
        process::id(),
        job_id
    ));
    let job = Arc::new(Mutex::new(ArchiveJob {
        filename: filename.clone(),
        path: path.clone(),
        stage: "scanning".into(),
        files_done: 0,
        files_total: 0,
        bytes_done: 0,
        bytes_total: 0,
        archive_bytes: 0,
        error: None,
        created: SystemTime::now(),
        cancel_requested: false,
    }));
    if let Ok(mut jobs) = state.archive_jobs.lock() {
        jobs.insert(job_id.clone(), Arc::clone(&job));
    }
    let root = state.root.clone();
    let output_path = path.clone();
    thread::spawn(move || {
        if let Err(error) = build_archive(&root, &filter, &output_path, &job) {
            let _ = fs::remove_file(&output_path);
            update_archive_job(&job, |progress| {
                progress.stage = if progress.cancel_requested {
                    "canceled".into()
                } else {
                    "error".into()
                };
                progress.error = Some(error);
            });
        }
    });
    send_text(
        request,
        200,
        format!(
            "{{\"job\":{},\"filename\":{}}}",
            json_string(&job_id),
            json_string(&filename)
        ),
        "application/json; charset=utf-8",
    );
}

fn archive_status_request(mut request: tiny_http::Request, state: &Arc<AppState>) {
    let Some(job_id) = read_archive_job_request(&mut request) else {
        send_text(
            request,
            400,
            "Invalid archive job".into(),
            "text/plain; charset=utf-8",
        );
        return;
    };
    let job = state
        .archive_jobs
        .lock()
        .ok()
        .and_then(|jobs| jobs.get(&job_id).cloned());
    let Some(job) = job else {
        send_text(
            request,
            404,
            "Archive job not found".into(),
            "text/plain; charset=utf-8",
        );
        return;
    };
    let body = match job.lock() {
        Ok(progress) => archive_job_json(&job_id, &progress),
        Err(_) => {
            send_text(
                request,
                500,
                "Unable to read archive progress".into(),
                "text/plain; charset=utf-8",
            );
            return;
        }
    };
    send_text(request, 200, body, "application/json; charset=utf-8");
}

fn send_archive_job(request: tiny_http::Request, state: &Arc<AppState>, job_id: &str) {
    let job = state
        .archive_jobs
        .lock()
        .ok()
        .and_then(|jobs| jobs.get(job_id).cloned());
    let Some(job) = job else {
        send_text(
            request,
            404,
            "Archive job not found".into(),
            "text/plain; charset=utf-8",
        );
        return;
    };
    let (path, ready, filename) = match job.lock() {
        Ok(progress) => (
            progress.path.clone(),
            progress.stage == "ready",
            progress.filename.clone(),
        ),
        Err(_) => {
            send_text(
                request,
                500,
                "Unable to read archive".into(),
                "text/plain; charset=utf-8",
            );
            return;
        }
    };
    if !ready {
        send_text(
            request,
            409,
            "Archive is not ready yet".into(),
            "text/plain; charset=utf-8",
        );
        return;
    }
    let Ok(file) = fs::File::open(&path) else {
        if let Ok(mut jobs) = state.archive_jobs.lock() {
            jobs.remove(job_id);
        }
        if let Ok(mut progress) = job.lock() {
            progress.cancel_requested = true;
            let _ = fs::remove_file(&progress.path);
        }
        send_text(
            request,
            500,
            "Unable to open archive".into(),
            "text/plain; charset=utf-8",
        );
        return;
    };
    let disposition = attachment_disposition(Path::new(&filename));
    let mut response = Response::from_file(file);
    for (name, value) in [
        ("Content-Type", "application/zip"),
        ("Content-Disposition", disposition.as_str()),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
    ] {
        if let Ok(header) = Header::from_bytes(name, value) {
            response = response.with_header(header);
        }
    }
    let _ = request.respond(response);
    if let Ok(mut jobs) = state.archive_jobs.lock() {
        jobs.remove(job_id);
    }
    let _ = fs::remove_file(&path);
}

fn archive_download_request(mut request: tiny_http::Request, state: &Arc<AppState>) {
    let Some(job_id) = read_archive_job_request(&mut request) else {
        send_text(
            request,
            400,
            "Invalid archive job".into(),
            "text/plain; charset=utf-8",
        );
        return;
    };
    send_archive_job(request, state, &job_id);
}

fn archive_cancel_request(mut request: tiny_http::Request, state: &Arc<AppState>) {
    let Some(job_id) = read_archive_job_request(&mut request) else {
        send_text(
            request,
            400,
            "Invalid archive job".into(),
            "text/plain; charset=utf-8",
        );
        return;
    };
    let job = state
        .archive_jobs
        .lock()
        .ok()
        .and_then(|mut jobs| jobs.remove(&job_id));
    let Some(job) = job else {
        send_text(
            request,
            404,
            "Archive job not found".into(),
            "text/plain; charset=utf-8",
        );
        return;
    };
    if let Ok(mut progress) = job.lock() {
        progress.cancel_requested = true;
        let _ = fs::remove_file(&progress.path);
    }
    send_text(
        request,
        200,
        "{\"ok\":true}".into(),
        "application/json; charset=utf-8",
    );
}

fn is_protected_relative(relative: &Path) -> bool {
    relative.components().any(|component| {
        component.as_os_str().to_str().is_some_and(|name| {
            name.eq_ignore_ascii_case(".obsidian") || name.eq_ignore_ascii_case(".git")
        })
    })
}

fn payload_relative(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Path is empty".into());
    }
    let path = Path::new(trimmed);
    if path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err("Path must stay inside the vault".into());
    }
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(value) => clean.push(value),
            _ => return Err("Path must stay inside the vault".into()),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("Path is empty".into());
    }
    if is_protected_relative(&clean) {
        return Err("VaultLite protects .obsidian and .git directories".into());
    }
    Ok(clean)
}

fn validate_entry_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err("Name is empty or invalid".into());
    }
    if trimmed.starts_with('.') || trimmed.ends_with('.') || trimmed.ends_with(' ') {
        return Err("Name cannot start or end with a dot or end with a space".into());
    }
    if trimmed.chars().any(|character| {
        character.is_control()
            || matches!(
                character,
                '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*'
            )
    }) {
        return Err("Name contains characters that are not allowed".into());
    }
    if trimmed.len() > 200 {
        return Err("Name is too long".into());
    }
    Ok(trimmed.to_string())
}

fn markdown_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        name.to_string()
    } else {
        format!("{name}.md")
    }
}

fn vault_existing_path(root: &Path, raw: &str) -> Result<(PathBuf, PathBuf), String> {
    let relative = payload_relative(raw)?;
    let joined = root.join(&relative);
    let metadata =
        fs::symlink_metadata(&joined).map_err(|_| "File or folder not found".to_string())?;
    if metadata.file_type().is_symlink() {
        return Err("Symlinks cannot be managed here".into());
    }
    let canonical = joined
        .canonicalize()
        .map_err(|_| "File or folder not found".to_string())?;
    if !canonical.starts_with(root) || canonical == root {
        return Err("Path must stay inside the vault".into());
    }
    Ok((canonical, relative))
}

fn vault_folder_path(root: &Path, raw: &str) -> Result<PathBuf, String> {
    if raw.trim().is_empty() || raw.trim() == "." {
        return Ok(root.to_path_buf());
    }
    let (canonical, _) = vault_existing_path(root, raw)?;
    if !canonical.is_dir() {
        return Err("Destination folder does not exist".into());
    }
    Ok(canonical)
}

fn ensure_destination_free(source: &Path, destination: &Path) -> Result<(), String> {
    match fs::symlink_metadata(destination) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                return Err("Destination cannot be a symlink".into());
            }
            let same = source
                .canonicalize()
                .ok()
                .zip(destination.canonicalize().ok())
                .map(|(left, right)| left == right)
                .unwrap_or(false);
            if !same {
                Err("A file or folder with that name already exists".into())
            } else {
                Ok(())
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Cannot check the destination".into()),
    }
}

fn create_vault_entry(
    root: &Path,
    kind: &str,
    folder_raw: &str,
    name_raw: &str,
    content: Option<&str>,
) -> Result<PathBuf, String> {
    let folder = vault_folder_path(root, folder_raw)?;
    let name = validate_entry_name(name_raw)?;
    match kind {
        "folder" => {
            let destination = folder.join(&name);
            ensure_destination_free(&folder, &destination)?;
            fs::create_dir(&destination)
                .map_err(|error| format!("Unable to create folder: {error}"))?;
            Ok(destination)
        }
        "note" => {
            let name = markdown_name(&name);
            let destination = folder.join(&name);
            ensure_destination_free(&folder, &destination)?;
            let text = content.map(str::to_string).unwrap_or_else(|| {
                let title = Path::new(&name)
                    .file_stem()
                    .map(|value| value.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Untitled".into());
                format!("# {title}\n\n")
            });
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            let mut file = options
                .open(&destination)
                .map_err(|error| format!("Unable to create note: {error}"))?;
            if let Err(error) = file.write_all(text.as_bytes()) {
                drop(file);
                let _ = fs::remove_file(&destination);
                return Err(format!("Unable to write note: {error}"));
            }
            Ok(destination)
        }
        _ => Err("Unknown entry kind".into()),
    }
}

fn rename_vault_entry(root: &Path, raw_path: &str, new_name_raw: &str) -> Result<PathBuf, String> {
    let (source, relative) = vault_existing_path(root, raw_path)?;
    let new_name = validate_entry_name(new_name_raw)?;
    let parent = source
        .parent()
        .ok_or_else(|| "Cannot rename the vault root".to_string())?;
    let final_name = if source.is_dir() {
        new_name
    } else if is_markdown(&source) {
        markdown_name(&new_name)
    } else if Path::new(&new_name).extension().is_some() {
        new_name
    } else if let Some(extension) = source.extension().and_then(|value| value.to_str()) {
        format!("{new_name}.{extension}")
    } else {
        new_name
    };
    let destination = parent.join(final_name);
    ensure_destination_free(&source, &destination)?;
    if destination == source {
        return Ok(source);
    }
    fs::rename(&source, &destination)
        .map_err(|error| format!("Unable to rename {}: {error}", relative.display()))?;
    Ok(destination.canonicalize().unwrap_or(destination))
}

fn move_vault_entry(root: &Path, raw_path: &str, folder_raw: &str) -> Result<PathBuf, String> {
    let (source, relative) = vault_existing_path(root, raw_path)?;
    let folder = vault_folder_path(root, folder_raw)?;
    let name = source
        .file_name()
        .ok_or_else(|| "Cannot move the vault root".to_string())?;
    let destination = folder.join(name);
    if source.is_dir() && folder.starts_with(&source) {
        return Err("Cannot move a folder inside itself".into());
    }
    ensure_destination_free(&source, &destination)?;
    if destination == source {
        return Ok(source);
    }
    fs::rename(&source, &destination)
        .map_err(|error| format!("Unable to move {}: {error}", relative.display()))?;
    Ok(destination.canonicalize().unwrap_or(destination))
}

fn copy_entry_recursive(source: &Path, destination: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if metadata.file_type().is_symlink() {
        return Ok(());
    }
    if metadata.is_dir() {
        fs::create_dir_all(destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_entry_recursive(&entry.path(), &destination.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, destination)?;
        Ok(())
    }
}

fn trash_vault_entry(root: &Path, raw_path: &str, trash_root: &Path) -> Result<PathBuf, String> {
    let (source, relative) = vault_existing_path(root, raw_path)?;
    let stamp = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let mut sequence = 0u64;
    let destination = loop {
        let base = trash_root.join(if sequence == 0 {
            format!("{stamp:020}")
        } else {
            format!("{stamp:020}-{sequence:04}")
        });
        let candidate = base.join(&relative);
        if !candidate.exists() {
            break candidate;
        }
        sequence += 1;
    };
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("Unable to prepare trash: {error}"))?;
    }
    if fs::rename(&source, &destination).is_err() {
        copy_entry_recursive(&source, &destination)
            .map_err(|error| format!("Unable to move to trash: {error}"))?;
        if source.is_dir() {
            fs::remove_dir_all(&source)
                .map_err(|error| format!("Unable to remove folder after trash copy: {error}"))?;
        } else {
            fs::remove_file(&source)
                .map_err(|error| format!("Unable to remove file after trash copy: {error}"))?;
        }
    }
    Ok(destination)
}

fn trash_directory() -> PathBuf {
    env::var_os("VAULTLITE_TRASH_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| config::config_dir().join("trash"))
}

fn send_api_error(request: tiny_http::Request, status: u16, message: &str) {
    send_text(
        request,
        status,
        format!("{{\"ok\":false,\"error\":{}}}", json_string(message)),
        "application/json; charset=utf-8",
    );
}

fn read_file_request(request: &mut tiny_http::Request) -> Result<serde_yaml::Value, (u16, String)> {
    let body = match read_limited_body(request, 256 * 1024) {
        Ok(body) => body,
        Err(BodyReadError::TooLarge) => {
            return Err((413, "Request is too large".into()));
        }
        Err(BodyReadError::Invalid) => {
            return Err((400, "Invalid request".into()));
        }
    };
    serde_yaml::from_str(&body).map_err(|_| (400, "Invalid JSON request".into()))
}

fn relative_result(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(normalized_rel)
        .unwrap_or_else(|_| normalized_rel(path))
}

fn file_create_request(mut request: tiny_http::Request, state: &Arc<AppState>) {
    let value = match read_file_request(&mut request) {
        Ok(value) => value,
        Err((status, message)) => {
            send_api_error(request, status, &message);
            return;
        }
    };
    let kind = value
        .get("kind")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("note");
    let folder = value
        .get("folder")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let name = value
        .get("name")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let content = value.get("content").and_then(serde_yaml::Value::as_str);
    let _guard = state
        .save_lock
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    match create_vault_entry(&state.root, kind, folder, name, content) {
        Ok(path) => {
            let relative = relative_result(&state.root, &path);
            rebuild_snapshot(state, true, true);
            send_text(
                request,
                200,
                format!("{{\"ok\":true,\"path\":{}}}", json_string(&relative)),
                "application/json; charset=utf-8",
            );
        }
        Err(error) => {
            let status = if error.contains("already exists") {
                409
            } else {
                400
            };
            send_api_error(request, status, &error);
        }
    }
}

fn file_rename_request(mut request: tiny_http::Request, state: &Arc<AppState>) {
    let value = match read_file_request(&mut request) {
        Ok(value) => value,
        Err((status, message)) => {
            send_api_error(request, status, &message);
            return;
        }
    };
    let path = value
        .get("path")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let name = value
        .get("name")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let _guard = state
        .save_lock
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    match rename_vault_entry(&state.root, path, name) {
        Ok(path) => {
            let relative = relative_result(&state.root, &path);
            rebuild_snapshot(state, true, true);
            send_text(
                request,
                200,
                format!("{{\"ok\":true,\"path\":{}}}", json_string(&relative)),
                "application/json; charset=utf-8",
            );
        }
        Err(error) => {
            let status = if error.contains("already exists") {
                409
            } else if error.contains("not found") {
                404
            } else {
                400
            };
            send_api_error(request, status, &error);
        }
    }
}

fn file_move_request(mut request: tiny_http::Request, state: &Arc<AppState>) {
    let value = match read_file_request(&mut request) {
        Ok(value) => value,
        Err((status, message)) => {
            send_api_error(request, status, &message);
            return;
        }
    };
    let path = value
        .get("path")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let folder = value
        .get("folder")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let _guard = state
        .save_lock
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    match move_vault_entry(&state.root, path, folder) {
        Ok(path) => {
            let relative = relative_result(&state.root, &path);
            rebuild_snapshot(state, true, true);
            send_text(
                request,
                200,
                format!("{{\"ok\":true,\"path\":{}}}", json_string(&relative)),
                "application/json; charset=utf-8",
            );
        }
        Err(error) => {
            let status = if error.contains("already exists") {
                409
            } else if error.contains("not found") {
                404
            } else {
                400
            };
            send_api_error(request, status, &error);
        }
    }
}

fn file_delete_request(mut request: tiny_http::Request, state: &Arc<AppState>) {
    let value = match read_file_request(&mut request) {
        Ok(value) => value,
        Err((status, message)) => {
            send_api_error(request, status, &message);
            return;
        }
    };
    let path = value
        .get("path")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or("");
    let _guard = state
        .save_lock
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    match trash_vault_entry(&state.root, path, &trash_directory()) {
        Ok(_) => {
            rebuild_snapshot(state, true, true);
            send_text(
                request,
                200,
                "{\"ok\":true,\"trashed\":true}".into(),
                "application/json; charset=utf-8",
            );
        }
        Err(error) => {
            let status = if error.contains("not found") {
                404
            } else {
                400
            };
            send_api_error(request, status, &error);
        }
    }
}

/// Result of saving an edited note, separated from HTTP handling for tests.
enum SaveOutcome {
    Saved { etag: String },
    Conflict { etag: String },
    NotFound,
    IoError,
}

fn save_note_file(
    state: &AppState,
    path: &Path,
    content: &str,
    base_etag: Option<&str>,
    force: bool,
) -> SaveOutcome {
    let _save_guard = state
        .save_lock
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if content.len() > MAX_EDIT_BYTES {
        return SaveOutcome::IoError;
    }
    if !path.is_file() || !is_markdown(path) {
        return SaveOutcome::NotFound;
    }
    let current_etag = etag_for_path(path);
    if !force {
        if let (Some(expected), Some(actual)) = (
            base_etag.filter(|value| !value.is_empty()),
            current_etag.as_deref(),
        ) {
            if expected != actual {
                return SaveOutcome::Conflict {
                    etag: actual.to_string(),
                };
            }
        }
    }
    if let Ok(previous) = fs::read_to_string(path) {
        if previous != content {
            backup_note(&state.root, path, previous.as_bytes());
        }
    }
    if write_note_atomic(path, content).is_err() {
        return SaveOutcome::IoError;
    }
    invalidate_note_caches(state, path);
    refresh_after_save(state, path);
    SaveOutcome::Saved {
        etag: content_etag(content.as_bytes()),
    }
}

fn save_note_content(mut request: tiny_http::Request, state: &Arc<AppState>, encoded_path: &str) {
    if request
        .body_length()
        .is_some_and(|length| length > MAX_EDIT_BYTES)
    {
        send_text(
            request,
            413,
            "Note is too large to save".into(),
            "text/plain; charset=utf-8",
        );
        return;
    }
    let Some(path) =
        safe_join(&state.root, encoded_path).filter(|path| path.is_file() && is_markdown(path))
    else {
        send_not_found(request);
        return;
    };
    let content = match read_limited_body(&mut request, MAX_EDIT_BYTES) {
        Ok(content) => content,
        Err(BodyReadError::TooLarge) => {
            send_text(
                request,
                413,
                "Note is too large to save".into(),
                "text/plain; charset=utf-8",
            );
            return;
        }
        Err(BodyReadError::Invalid) => {
            send_text(
                request,
                400,
                "Note content must be valid UTF-8".into(),
                "text/plain; charset=utf-8",
            );
            return;
        }
    };
    let base_etag = request_header(&request, "x-vaultlite-if-match").map(str::to_string);
    let force = request_header(&request, "x-vaultlite-force")
        .map(|value| value.trim() == "1")
        .unwrap_or(false);
    match save_note_file(state, &path, &content, base_etag.as_deref(), force) {
        SaveOutcome::Saved { etag } => send_text(
            request,
            200,
            format!("{{\"ok\":true,\"etag\":{}}}", json_string(&etag)),
            "application/json; charset=utf-8",
        ),
        SaveOutcome::Conflict { etag } => send_text_with_headers(
            request,
            409,
            format!(
                "{{\"ok\":false,\"error\":\"Note changed on disk since it was opened\",\"etag\":{}}}",
                json_string(&etag)
            ),
            "application/json; charset=utf-8",
            &[("X-VaultLite-Etag", etag.as_str())],
        ),
        SaveOutcome::NotFound => send_not_found(request),
        SaveOutcome::IoError => send_text(
            request,
            500,
            "Unable to save note".into(),
            "text/plain; charset=utf-8",
        ),
    }
}

fn update_commands_request(mut request: tiny_http::Request, state: &Arc<AppState>) {
    let body = match read_limited_body(&mut request, 128 * 1024) {
        Ok(body) => body,
        Err(BodyReadError::TooLarge) => {
            send_text(
                request,
                413,
                "{\"ok\":false,\"error\":\"Shortcut request is too large\"}".into(),
                "application/json; charset=utf-8",
            );
            return;
        }
        Err(BodyReadError::Invalid) => {
            send_text(
                request,
                400,
                "{\"ok\":false,\"error\":\"Invalid shortcut request\"}".into(),
                "application/json; charset=utf-8",
            );
            return;
        }
    };
    let value: serde_yaml::Value = match serde_yaml::from_str(&body) {
        Ok(value) => value,
        Err(_) => {
            send_text(
                request,
                400,
                "{\"ok\":false,\"error\":\"Invalid shortcut JSON\"}".into(),
                "application/json; charset=utf-8",
            );
            return;
        }
    };
    let Some(mapping) = value
        .get("bindings")
        .and_then(serde_yaml::Value::as_mapping)
    else {
        send_text(
            request,
            400,
            "{\"ok\":false,\"error\":\"Missing bindings\"}".into(),
            "application/json; charset=utf-8",
        );
        return;
    };
    let mut raw = BTreeMap::new();
    for (key, binding) in mapping {
        let Some(id) = key.as_str() else {
            send_text(
                request,
                400,
                "{\"ok\":false,\"error\":\"Invalid command id\"}".into(),
                "application/json; charset=utf-8",
            );
            return;
        };
        let Some(text) = binding.as_str() else {
            send_text(
                request,
                400,
                "{\"ok\":false,\"error\":\"Shortcut values must be strings\"}".into(),
                "application/json; charset=utf-8",
            );
            return;
        };
        raw.insert(id.to_string(), text.to_string());
    }
    let bindings = match UiConfig::validate_bindings(&raw) {
        Ok(bindings) => bindings,
        Err(error) => {
            send_text(
                request,
                400,
                format!("{{\"ok\":false,\"error\":{}}}", json_string(&error)),
                "application/json; charset=utf-8",
            );
            return;
        }
    };
    if let Err(error) = config::save_bindings(&bindings) {
        send_text(
            request,
            500,
            format!(
                "{{\"ok\":false,\"error\":{}}}",
                json_string(&format!("Unable to save shortcuts: {error}"))
            ),
            "application/json; charset=utf-8",
        );
        return;
    }
    let ui = UiConfig::from_bindings(bindings);
    let config_json = ui.to_json_with_options_full(
        &vault_name(&state.root),
        &state.token,
        state.read_only,
        state.allow_remote_write,
    );
    if let Ok(mut guard) = state.config_json.write() {
        *guard = Arc::from(config_json.clone());
    }
    send_text(request, 200, config_json, "application/json; charset=utf-8");
}

/// Local endpoints for actions that require filesystem or process access.
/// They are POST-only and require the per-session token embedded in the page,
/// which keeps other websites from triggering them through the localhost port.
fn respond_api(request: tiny_http::Request, state: &Arc<AppState>, route: &str) {
    if !matches!(request.method(), tiny_http::Method::Post) {
        send_text(
            request,
            405,
            "Method not allowed".into(),
            "text/plain; charset=utf-8",
        );
        return;
    }
    if !api_origin_allowed(&request) {
        send_text(
            request,
            403,
            "Cross-origin request denied".into(),
            "text/plain; charset=utf-8",
        );
        return;
    }
    let from_loopback = request
        .remote_addr()
        .map(|address| address.ip().is_loopback())
        .unwrap_or(false);
    if !api_remote_access_allowed(from_loopback, state.allow_remote_write, route) {
        send_text(
            request,
            403,
            if !from_loopback && state.allow_remote_write {
                "Remote writing is disabled for this action".into()
            } else {
                "Local access only".into()
            },
            "text/plain; charset=utf-8",
        );
        return;
    }
    if !api_authorized(&request, state) {
        send_text(
            request,
            403,
            "Invalid session token".into(),
            "text/plain; charset=utf-8",
        );
        return;
    }
    if state.read_only && remote_write_route(route) {
        send_text(
            request,
            403,
            "Vault is read-only".into(),
            "text/plain; charset=utf-8",
        );
        return;
    }
    if let Some(encoded_path) = route.strip_prefix("/api/note/") {
        save_note_content(request, state, encoded_path);
        return;
    }
    match route {
        "/api/archive" => start_archive_job(request, state),
        "/api/commands" => update_commands_request(request, state),
        "/api/startup-qr" => send_text(
            request,
            200,
            startup_qr_json(state).into(),
            "application/json; charset=utf-8",
        ),
        "/api/archive/status" => archive_status_request(request, state),
        "/api/archive/download" => archive_download_request(request, state),
        "/api/archive/cancel" => archive_cancel_request(request, state),
        "/api/files/create" => file_create_request(request, state),
        "/api/files/rename" => file_rename_request(request, state),
        "/api/files/move" => file_move_request(request, state),
        "/api/files/delete" => file_delete_request(request, state),
        "/api/open-config-folder" => {
            let folder = config::config_dir();
            let result = fs::create_dir_all(&folder).and_then(|_| open_folder(&folder));
            match result {
                Ok(()) => send_text(
                    request,
                    200,
                    "{\"ok\":true}".into(),
                    "application/json; charset=utf-8",
                ),
                Err(error) => send_text(
                    request,
                    500,
                    format!(
                        "{{\"ok\":false,\"error\":{}}}",
                        json_string(&error.to_string())
                    ),
                    "application/json; charset=utf-8",
                ),
            }
        }
        "/api/quit" => {
            send_text(
                request,
                200,
                "{\"ok\":true}".into(),
                "application/json; charset=utf-8",
            );
            clear_archive_jobs(state);
            // Let the response reach the browser before the process exits.
            thread::spawn(|| {
                thread::sleep(Duration::from_millis(150));
                zip_archive::cleanup_active_archive_temps();
                process::exit(0);
            });
        }
        _ => send_text(
            request,
            404,
            "Not found".into(),
            "text/plain; charset=utf-8",
        ),
    }
}

fn send_html(request: tiny_http::Request, content: String) {
    send_text(request, 200, content, "text/html; charset=utf-8");
}

fn send_not_found(request: tiny_http::Request) {
    send_text(
        request,
        404,
        "Not found".into(),
        "text/plain; charset=utf-8",
    );
}

fn send_error(request: tiny_http::Request, status: u16, message: &str) {
    send_text(request, status, message.into(), "text/plain; charset=utf-8");
}

fn stem_title(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn file_title(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn send_page_chunks(
    request: tiny_http::Request,
    state: &AppState,
    title: &str,
    content: PageChunk,
) {
    let snapshot = state.snapshot();
    let config_json = state
        .config_json
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    let chunks = page_chunks(title, content, Arc::clone(&snapshot.nav_html), config_json);
    let total: usize = chunks.iter().map(PageChunk::len).sum();
    let mut headers = Vec::with_capacity(1);
    if let Ok(header) = Header::from_bytes("Content-Type", "text/html; charset=utf-8") {
        headers.push(header);
    }
    let reader = PageReader {
        chunks,
        chunk_index: 0,
        offset: 0,
    };
    let response = Response::new(StatusCode(200), headers, reader, Some(total), None);
    let _ = request.respond(response);
}

fn send_page(request: tiny_http::Request, state: &AppState, title: &str, content: &str) {
    send_page_chunks(request, state, title, PageChunk::Owned(content.to_string()));
}

fn send_note_page(request: tiny_http::Request, state: &AppState, path: &Path) {
    match cached_note(state, path) {
        Ok((title, content)) => {
            send_page_chunks(request, state, &title, PageChunk::Shared(content))
        }
        Err(_) => send_error(request, 500, "Unable to render note"),
    }
}

fn send_base_page(request: tiny_http::Request, state: &AppState, path: &Path, query: &str) {
    let content = render_base_view(state, path, query);
    send_page(request, state, &stem_title(path), &content);
}

fn send_canvas_page(request: tiny_http::Request, state: &AppState, path: &Path) {
    send_page(
        request,
        state,
        &stem_title(path),
        &render_canvas(&state.root, path),
    );
}

fn send_image_page(request: tiny_http::Request, state: &AppState, path: &Path) {
    send_page(
        request,
        state,
        &file_title(path),
        &render_image(&state.root, path),
    );
}

fn respond(request: tiny_http::Request, state: &Arc<AppState>) {
    if !host_header_allowed(&request) {
        send_error(request, 403, "Invalid Host header");
        return;
    }
    let raw_url = request.url().to_string();
    let (url, query) = raw_url
        .split_once('?')
        .map(|(path, query)| (path.to_string(), query.to_string()))
        .unwrap_or((raw_url, String::new()));

    if url.starts_with("/api/") {
        respond_api(request, state, &url);
        return;
    }

    if url == "/revision" {
        let snapshot = state.snapshot();
        send_text(
            request,
            200,
            format!(
                "{{\"revision\":{},\"ready\":{}}}",
                snapshot.revision,
                if snapshot.ready { "true" } else { "false" }
            ),
            "application/json; charset=utf-8",
        );
        return;
    }

    if url == "/network-info" {
        send_text(
            request,
            200,
            network_info_json(state),
            "application/json; charset=utf-8",
        );
        return;
    }

    if url == "/tags-data" {
        let snapshot = state.snapshot();
        send_text(
            request,
            200,
            tags_snapshot_json(&snapshot),
            "application/json; charset=utf-8",
        );
        return;
    }

    if url == "/qr.svg" {
        if qr_target(state).is_none() {
            send_error(request, 404, "LAN access is not enabled");
            return;
        }
        let Some(target) = qr_svg_target(state, &query) else {
            send_error(request, 404, "File not found");
            return;
        };
        match qr_svg_for(&target) {
            Some(svg) => send_text(request, 200, svg, "image/svg+xml; charset=utf-8"),
            None => send_error(request, 500, "Unable to generate QR code"),
        }
        return;
    }

    if url == "/qr" {
        let Some(target) = qr_target(state) else {
            send_error(request, 404, "LAN access is not enabled");
            return;
        };
        let html = format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>VaultLite QR</title><style>body{{font-family:system-ui,sans-serif;background:#171819;color:#e6e6e6;display:grid;place-items:center;min-height:100vh;margin:0}}main{{text-align:center;padding:24px}}img{{width:min(78vw,320px);height:auto;background:#fff;padding:12px;border-radius:12px}}a{{color:#9aafff;word-break:break-all}}</style></head><body><main><h1>Scan to open VaultLite</h1><img src=\"/qr.svg\" alt=\"QR code for vault URL\"><p><a href=\"{}\">{}</a></p></main></body></html>",
            esc(&target),
            esc(&target)
        );
        send_html(request, html);
        return;
    }

    if url == "/search" {
        let snapshot = state.snapshot();
        if !snapshot.ready {
            send_text(
                request,
                202,
                "Preparing search index".into(),
                "text/plain; charset=utf-8",
            );
            return;
        }
        let query_text = parse_query_parameter(&query, "q").unwrap_or_default();
        let cache_key = (snapshot.revision, query_text.clone());
        if let Ok(cache) = state.search_cache.lock() {
            if let Some(cached) = cache.get(&cache_key) {
                send_text(
                    request,
                    200,
                    cached.clone(),
                    "application/json; charset=utf-8",
                );
                return;
            }
        }
        let body = search_snapshot_json(&state.root, &snapshot, &query_text);
        if let Ok(mut cache) = state.search_cache.lock() {
            if cache.len() >= 64 {
                cache.clear();
            }
            cache.insert(cache_key, body.clone());
        }
        send_text(request, 200, body, "application/json; charset=utf-8");
        return;
    }

    // Raw Markdown is used by the "Copy note" command and by edit mode.
    if let Some(encoded_path) = url.strip_prefix("/raw/") {
        let Some(path) =
            safe_join(&state.root, encoded_path).filter(|path| path.is_file() && is_markdown(path))
        else {
            send_not_found(request);
            return;
        };
        match fs::read_to_string(&path) {
            Ok(source) => {
                let etag = etag_for_path(&path).unwrap_or_default();
                send_text_with_headers(
                    request,
                    200,
                    source,
                    "text/plain; charset=utf-8",
                    &[("ETag", etag.as_str()), ("Cache-Control", "no-store")],
                )
            }
            Err(_) => send_error(request, 500, "Unable to read note"),
        }
        return;
    }

    if let Some(encoded_path) = url.strip_prefix("/backlinks/") {
        let Some(path) = safe_join(&state.root, encoded_path) else {
            send_not_found(request);
            return;
        };
        let snapshot = state.snapshot();
        if !snapshot.ready {
            send_text(
                request,
                202,
                "<table class=\"link-relations\"><thead><tr><th>Backlinks</th><th>Outgoing links</th></tr></thead><tbody><tr><td class=\"muted\">Preparing index…</td><td class=\"muted\">Preparing index…</td></tr></tbody></table>".into(),
                "text/html; charset=utf-8",
            );
            return;
        }
        let file_index = index_of_path(&state.root, &snapshot.index, &path);
        let sources = file_index
            .and_then(|file_index| snapshot.by_target.get(&file_index))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let outgoing = file_index
            .and_then(|file_index| snapshot.by_source.get(&file_index))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        send_html(
            request,
            render_backlinks(&state.root, &snapshot.index, sources, outgoing),
        );
        return;
    }

    if url == "/graph-data" {
        let snapshot = state.snapshot();
        if !snapshot.ready {
            send_text(
                request,
                202,
                "Preparing graph".into(),
                "text/plain; charset=utf-8",
            );
            return;
        }
        let graph_json = snapshot
            .graph_json
            .get_or_init(|| build_graph_json(&state.root, &snapshot.index, &snapshot.by_source));
        send_shared_text(
            request,
            200,
            Arc::clone(graph_json),
            "application/json; charset=utf-8",
        );
        return;
    }

    if let Some(encoded_path) = url.strip_prefix("/local-graph/") {
        let Some(path) =
            safe_join(&state.root, encoded_path).filter(|path| path.is_file() && is_markdown(path))
        else {
            send_not_found(request);
            return;
        };
        let snapshot = state.snapshot();
        if !snapshot.ready {
            send_text(
                request,
                202,
                "Preparing local graph".into(),
                "text/plain; charset=utf-8",
            );
            return;
        }
        let depth = parse_query_parameter(&query, "depth")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(1);
        let json = build_local_graph_json_depth(
            &state.root,
            &snapshot.index,
            &snapshot.by_target,
            &snapshot.by_source,
            &path,
            depth,
        );
        send_text(request, 200, json, "application/json; charset=utf-8");
        return;
    }

    // Canvas JSON is fetched by the client-side board renderer.
    if let Some(encoded_path) = url.strip_prefix("/canvas-data/") {
        let Some(path) =
            safe_join(&state.root, encoded_path).filter(|path| path.is_file() && is_canvas(path))
        else {
            send_not_found(request);
            return;
        };
        match fs::read_to_string(&path) {
            Ok(source) => send_text(request, 200, source, "application/json; charset=utf-8"),
            Err(_) => send_error(request, 500, "Unable to read canvas"),
        }
        return;
    }

    // Fragment responses preserve the app shell and are used for quick in-page
    // navigation among notes, images, Bases views, canvases, and the graph.
    if let Some(fragment_route) = url.strip_prefix("/fragment/") {
        if fragment_route == "graph" {
            send_html(request, render_graph());
            return;
        }
        if fragment_route == "nav" {
            let snapshot = state.snapshot();
            send_html(request, snapshot.nav_html.to_string());
            return;
        }
        let Some((kind, encoded_path)) = fragment_route.split_once('/') else {
            send_not_found(request);
            return;
        };
        let Some(path) = safe_join(&state.root, encoded_path).filter(|path| path.is_file()) else {
            send_not_found(request);
            return;
        };
        match kind {
            "note" if is_markdown(&path) => match cached_note(state, &path) {
                Ok((_title, content)) => {
                    send_shared_text(request, 200, content, "text/html; charset=utf-8")
                }
                Err(_) => send_error(request, 500, "Unable to render note"),
            },
            "image" if is_image(&path) => send_html(request, render_image(&state.root, &path)),
            "base" if is_base(&path) => send_html(request, render_base_view(state, &path, &query)),
            "canvas" if is_canvas(&path) => send_html(request, render_canvas(&state.root, &path)),
            "file" => send_html(request, render_file_view(&state.root, &path)),
            _ => send_not_found(request),
        }
        return;
    }

    if let Some(job_id) = url.strip_prefix("/archive-download/") {
        let from_loopback = request
            .remote_addr()
            .map(|address| address.ip().is_loopback())
            .unwrap_or(false);
        if !from_loopback {
            send_error(request, 403, "Local access only");
            return;
        }
        let job_id = job_id.trim();
        if job_id.is_empty()
            || job_id.len() > 128
            || !job_id
                .chars()
                .all(|character| character.is_ascii_hexdigit())
        {
            send_not_found(request);
            return;
        }
        send_archive_job(request, state, job_id);
        return;
    }

    if let Some(encoded_path) = url.strip_prefix("/media/") {
        let Some(path) = safe_join(&state.root, encoded_path).filter(|path| path.is_file()) else {
            send_not_found(request);
            return;
        };
        send_file_with_disposition(request, &path, Some("inline".into()));
        return;
    }

    if let Some(encoded_path) = url.strip_prefix("/download/") {
        let Some(path) = safe_join(&state.root, encoded_path).filter(|path| path.is_file()) else {
            send_not_found(request);
            return;
        };
        let disposition = attachment_disposition(&path);
        send_file_with_disposition(request, &path, Some(disposition));
        return;
    }

    if let Some(encoded_path) = url.strip_prefix("/asset/") {
        match safe_join(&state.root, encoded_path) {
            Some(path) if path.is_file() && is_image(&path) => send_file(request, &path, true),
            Some(_) => send_error(request, 404, "Not an image"),
            None => send_not_found(request),
        }
        return;
    }

    if let Some(encoded_path) = url.strip_prefix("/file/") {
        let Some(path) = safe_join(&state.root, encoded_path).filter(|path| path.is_file()) else {
            send_not_found(request);
            return;
        };
        if is_markdown(&path) {
            send_note_page(request, state, &path);
        } else if is_base(&path) {
            send_base_page(request, state, &path, &query);
        } else if is_canvas(&path) {
            send_canvas_page(request, state, &path);
        } else {
            let content = render_file_view(&state.root, &path);
            send_page(request, state, &file_title(&path), &content);
        }
        return;
    }

    if url == "/graph" {
        send_page(request, state, "Graph", &render_graph());
        return;
    }

    if url == "/" {
        if let Some(index_path) = &state.index_page {
            let path = state.root.join(index_path);
            if is_markdown(&path) && path.is_file() {
                send_note_page(request, state, &path);
                return;
            }
        }
        let content = format!(
            "<div class=\"layout\"><main><h1 class=\"note-title\">Vault</h1><p class=\"empty\">Browse folders and files from the navigator, or search above. Press Ctrl+P for commands or Ctrl+O to search.</p></main>{}</div>",
            toc_aside("")
        );
        send_page(request, state, "Vault", &content);
        return;
    }

    if let Some(encoded_path) = url.strip_prefix("/image/") {
        match safe_join(&state.root, encoded_path) {
            Some(path) if is_image(&path) => send_image_page(request, state, &path),
            Some(_) => send_error(request, 404, "Not an image"),
            None => send_not_found(request),
        }
        return;
    }

    if let Some(encoded_path) = url.strip_prefix("/base/") {
        match safe_join(&state.root, encoded_path) {
            Some(path) if is_base(&path) => send_base_page(request, state, &path, &query),
            Some(_) => send_error(request, 404, "Not a Bases file"),
            None => send_not_found(request),
        }
        return;
    }

    if let Some(encoded_path) = url.strip_prefix("/canvas/") {
        match safe_join(&state.root, encoded_path) {
            Some(path) if is_canvas(&path) => send_canvas_page(request, state, &path),
            Some(_) => send_error(request, 404, "Not a canvas file"),
            None => send_not_found(request),
        }
        return;
    }

    if let Some(encoded_path) = url.strip_prefix("/note/") {
        let Some(path) =
            safe_join(&state.root, encoded_path).filter(|path| path.is_file() && is_markdown(path))
        else {
            send_not_found(request);
            return;
        };
        send_note_page(request, state, &path);
        return;
    }

    send_not_found(request);
}

fn set_listener_nodelay(listener: &TcpListener) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let value: libc::c_int = 1;
        // Accepted sockets inherit TCP_NODELAY from the listener on Unix.
        let result = unsafe {
            libc::setsockopt(
                listener.as_raw_fd(),
                libc::IPPROTO_TCP,
                libc::TCP_NODELAY,
                &value as *const libc::c_int as *const libc::c_void,
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{
            setsockopt, IPPROTO_TCP, SOCKET_ERROR, TCP_NODELAY,
        };
        let value: i32 = 1;
        let result = unsafe {
            setsockopt(
                listener.as_raw_socket() as _,
                IPPROTO_TCP,
                TCP_NODELAY,
                &value as *const i32 as *const u8,
                std::mem::size_of::<i32>() as i32,
            )
        };
        if result != SOCKET_ERROR {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

const LAN_WARNING: &str = "Warning: LAN access is enabled (binding 0.0.0.0). Anyone on your local network can read this vault. Only use this on trusted networks.";

fn detect_lan_ip() -> Option<IpAddr> {
    for destination in [
        "8.8.8.8:80",
        "192.168.1.1:80",
        "10.0.0.1:80",
        "172.16.0.1:80",
    ] {
        let Ok(socket) = UdpSocket::bind(("0.0.0.0", 0)) else {
            continue;
        };
        if socket.connect(destination).is_err() {
            continue;
        }
        let Ok(address) = socket.local_addr() else {
            continue;
        };
        let ip = address.ip();
        if !ip.is_loopback() && !ip.is_unspecified() {
            return Some(ip);
        }
    }
    None
}

#[cfg(test)]
fn lan_url(ip: IpAddr, port: u16) -> String {
    lan_url_scheme(ip, port, "http")
}

fn lan_url_scheme(ip: IpAddr, port: u16, scheme: &str) -> String {
    format!("{scheme}://{}/", SocketAddr::new(ip, port))
}

fn bind_host(allow_lan: bool) -> &'static str {
    if allow_lan {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    }
}

fn generate_https_config() -> Result<tiny_http::SslConfig, String> {
    let generated =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .map_err(|error| format!("Cannot generate self-signed HTTPS certificate: {error}"))?;
    Ok(tiny_http::SslConfig {
        certificate: generated.cert.pem().into_bytes(),
        private_key: generated.signing_key.serialize_pem().into_bytes(),
    })
}

fn bind_local_server_with_tls(
    port: u16,
    allow_lan: bool,
    use_https: bool,
) -> Result<(Server, u16, Option<IpAddr>), String> {
    let bind_address = bind_host(allow_lan);
    let listener = TcpListener::bind((bind_address, port))
        .map_err(|error| format!("Cannot bind {bind_address}: {error}"))?;
    let address = listener.local_addr().map_err(|error| error.to_string())?;
    // tiny_http flushes headers and body in separate writes. Without TCP_NODELAY,
    // keep-alive responses can stall ~40 ms waiting for delayed ACKs.
    set_listener_nodelay(&listener).map_err(|error| error.to_string())?;
    let ssl = if use_https {
        Some(generate_https_config()?)
    } else {
        None
    };
    let server = Server::from_listener(listener, ssl)
        .map_err(|error| format!("Cannot start local server: {error}"))?;
    let lan_ip = if allow_lan { detect_lan_ip() } else { None };
    Ok((server, address.port(), lan_ip))
}

fn vault_relative_markdown(root: &Path, path: &Path) -> Option<PathBuf> {
    let canonical_root = root.canonicalize().ok()?;
    let canonical = path.canonicalize().ok()?;
    if !canonical.starts_with(&canonical_root) || !canonical.is_file() || !is_markdown(&canonical) {
        return None;
    }
    canonical
        .strip_prefix(&canonical_root)
        .ok()
        .map(PathBuf::from)
}

fn validate_index_arg(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Index note path is empty".into());
    }
    let relative = Path::new(trimmed);
    if relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err("Homepage must be a path inside the selected vault".into());
    }
    if is_protected_relative(relative) {
        return Err("Homepage cannot be inside a protected directory".into());
    }
    vault_relative_markdown(root, &root.join(relative))
        .ok_or_else(|| format!("Homepage note not found or not Markdown: {trimmed}"))
}

static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
fn install_shutdown_signal_handlers() {
    extern "C" fn request_shutdown(_: libc::c_int) {
        SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
    }
    unsafe {
        libc::signal(libc::SIGINT, request_shutdown as libc::sighandler_t);
        libc::signal(libc::SIGTERM, request_shutdown as libc::sighandler_t);
    }
}

#[cfg(not(unix))]
fn install_shutdown_signal_handlers() {}

fn shutdown_requested() -> bool {
    SHUTDOWN_REQUESTED.load(Ordering::Acquire)
}

fn run_cli() {
    install_shutdown_signal_handlers();
    let mut arguments = env::args().skip(1);
    let mut vault = PathBuf::from(".");
    let mut index_arg: Option<String> = None;
    let mut port = 0u16;
    let mut allow_lan = false;
    let mut qr_requested = false;
    let mut read_only = false;
    let mut allow_remote_write = false;
    let mut use_https = false;
    let mut open_browser = env::var_os("VAULTLITE_NO_OPEN").is_none();

    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--vault" | "-v" => {
                if let Some(value) = arguments.next() {
                    vault = PathBuf::from(value);
                }
            }
            "--index" | "-i" => {
                if let Some(value) = arguments.next() {
                    index_arg = Some(value);
                }
            }
            "--port" | "-p" => {
                if let Some(value) = arguments.next() {
                    match parse_port(&value) {
                        Ok(value) => port = value,
                        Err(error) => {
                            eprintln!("{error}");
                            process::exit(2);
                        }
                    }
                }
            }
            "--lan" => allow_lan = true,
            "--qr" => qr_requested = true,
            "--read-only" => read_only = true,
            "--allow-remote-write" | "--remote-write" => allow_remote_write = true,
            "--https" | "--tls" => use_https = true,
            "--no-open" => open_browser = false,
            "--help" | "-h" => {
                println!(
                    "vaultlite [--vault PATH|ARCHIVE.zip] [--index NOTE.md] [--port PORT] [--lan] [--qr] [--read-only] [--allow-remote-write] [--https] [--no-open]"
                );
                return;
            }
            _ => {
                eprintln!("Unknown argument: {argument}");
                process::exit(2);
            }
        }
    }

    if let Some(error) = terminal_qr_error(qr_requested, allow_lan) {
        eprintln!("{error}");
        process::exit(2);
    }

    if shutdown_requested() {
        return;
    }
    let prepared = match PreparedVault::open(&vault) {
        Ok(prepared) => prepared,
        Err(error) => {
            if shutdown_requested() {
                zip_archive::cleanup_active_archive_temps();
                return;
            }
            eprintln!("{error}");
            process::exit(1);
        }
    };
    if shutdown_requested() {
        drop(prepared);
        return;
    }
    let root = prepared.root.clone();
    if let Some(archive) = prepared.archive.as_ref() {
        match &archive.layout {
            ArchiveLayout::Root => eprintln!(
                "Opened archive {} (Obsidian vault root: .obsidian at archive root)",
                prepared.input.display()
            ),
            ArchiveLayout::SingleFolder(folder) => eprintln!(
                "Opened archive {} (Obsidian vault root: {folder}/)",
                prepared.input.display()
            ),
            ArchiveLayout::Plain => {
                eprintln!(
                    "Opened archive {} (no .obsidian at the archive root or in a single top-level folder)",
                    prepared.input.display()
                );
                eprintln!(
                    "Warning: browsing the extracted archive as a plain vault; it may not be an Obsidian vault."
                );
            }
        }
        if allow_remote_write {
            eprintln!("Note: ZIP archives are opened read-only; --allow-remote-write is disabled.");
            allow_remote_write = false;
        }
        read_only = true;
    } else if allow_remote_write && read_only {
        eprintln!("Note: --allow-remote-write has no effect while --read-only is active.");
    }
    let index = match index_arg.as_deref() {
        Some(value) => match validate_index_arg(&root, value) {
            Ok(path) => Some(path),
            Err(error) => {
                eprintln!("{error}");
                zip_archive::cleanup_active_archive_temps();
                process::exit(1);
            }
        },
        None => None,
    };

    if shutdown_requested() {
        drop(prepared);
        return;
    }
    let state = build_app_state(root.clone(), index, read_only, allow_remote_write);
    eprintln!("Indexed {} vault files", state.snapshot().index.files.len());

    if shutdown_requested() {
        drop(state);
        drop(prepared);
        return;
    }
    let (server, bound_port, lan_ip) = bind_local_server_with_tls(port, allow_lan, use_https)
        .unwrap_or_else(|error| {
            eprintln!("{error}");
            zip_archive::cleanup_active_archive_temps();
            process::exit(1);
        });
    let scheme = if use_https { "https" } else { "http" };
    let url = format!("{scheme}://127.0.0.1:{}/", bound_port);
    let lan_link = lan_ip.map(|ip| lan_url_scheme(ip, bound_port, scheme));
    if use_https {
        eprintln!("HTTPS uses an automatically generated self-signed certificate; your browser will show a certificate warning.");
    }
    set_server_urls(&state, url.clone(), lan_link.clone());
    if allow_lan {
        eprintln!("{LAN_WARNING}");
        if lan_link.is_none() {
            eprintln!("LAN access is enabled, but no LAN IP address could be detected.");
        }
    }
    println!("VaultLite serving {} at {}", root.display(), url);
    if let Some(link) = &lan_link {
        println!("LAN link (device IP): {}", link);
    }
    let _ = io::stdout().flush();
    if should_print_terminal_qr(lan_link.is_some(), qr_requested, io::stdout().is_terminal()) {
        if let Some(link) = &lan_link {
            if let Some(qr) = qr_terminal_for(link) {
                println!("Scan this QR code with VaultLite on your phone:");
                println!("{qr}");
            } else {
                eprintln!("Unable to generate a terminal QR code for the LAN link.");
            }
        }
    }
    if open_browser {
        open_default_browser(&url);
    }

    let (sender, receiver) = std::sync::mpsc::sync_channel::<tiny_http::Request>(128);
    let receiver = Arc::new(Mutex::new(receiver));
    let worker_count = std::thread::available_parallelism()
        .map(|count| count.get().clamp(4, 32))
        .unwrap_or(8);
    for _ in 0..worker_count {
        let receiver = Arc::clone(&receiver);
        let state = Arc::clone(&state);
        thread::spawn(move || loop {
            let request = {
                let guard = receiver.lock().unwrap_or_else(|error| error.into_inner());
                guard.recv()
            };
            let Ok(request) = request else {
                break;
            };
            respond(request, &state);
        });
    }
    while !shutdown_requested() {
        match server.recv_timeout(Duration::from_millis(100)) {
            Ok(Some(request)) => {
                if sender.send(request).is_err() {
                    break;
                }
            }
            Ok(None) => {}
            Err(_) => break,
        }
    }
    drop(prepared);
}

#[cfg(test)]
struct RunningServer {
    url: String,
    lan_url: Option<String>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

#[cfg(test)]
impl RunningServer {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
impl Drop for RunningServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
fn start_server_for_vault(
    vault: &Path,
    index_page: Option<&str>,
    allow_lan: bool,
    port: u16,
) -> Result<RunningServer, String> {
    start_server_for_vault_with_options(vault, index_page, allow_lan, port, false)
}

#[cfg(test)]
fn start_server_for_vault_with_options(
    vault: &Path,
    index_page: Option<&str>,
    allow_lan: bool,
    port: u16,
    read_only: bool,
) -> Result<RunningServer, String> {
    start_server_for_vault_full_options(vault, index_page, allow_lan, port, read_only, false, false)
}

#[cfg(test)]
fn start_server_for_vault_full_options(
    vault: &Path,
    index_page: Option<&str>,
    allow_lan: bool,
    port: u16,
    read_only: bool,
    allow_remote_write: bool,
    use_https: bool,
) -> Result<RunningServer, String> {
    let root = vault
        .canonicalize()
        .map_err(|e| format!("Cannot open vault: {e}"))?;
    if !root.is_dir() {
        return Err("Selected path is not a folder".into());
    }
    let index = if let Some(value) = index_page.filter(|value| !value.trim().is_empty()) {
        Some(validate_index_arg(&root, value)?)
    } else {
        None
    };

    let token = "test-token".to_string();
    let config_json = UiConfig::default().to_json_with_options_full(
        &vault_name(&root),
        &token,
        read_only,
        allow_remote_write,
    );
    let state = build_app_state_with_full_options(
        root.clone(),
        index,
        token,
        config_json,
        read_only,
        allow_remote_write,
    );

    // Bind the requested port; zero lets the OS choose a free port.
    let (server, bound_port, lan_ip) = bind_local_server_with_tls(port, allow_lan, use_https)?;
    let scheme = if use_https { "https" } else { "http" };
    let url = format!("{scheme}://127.0.0.1:{}/", bound_port);
    let lan_url = lan_ip.map(|ip| lan_url_scheme(ip, bound_port, scheme));
    set_server_urls(&state, url.clone(), lan_url.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let stop_worker = Arc::clone(&stop);
    let worker = thread::spawn(move || {
        while !stop_worker.load(Ordering::Acquire) {
            match server.recv_timeout(Duration::from_millis(150)) {
                Ok(Some(request)) => {
                    let request_state = Arc::clone(&state);
                    thread::spawn(move || respond(request, &request_state));
                }
                Ok(None) => {}
                Err(_) if stop_worker.load(Ordering::Acquire) => break,
                Err(_) => thread::sleep(Duration::from_millis(50)),
            }
        }
    });
    Ok(RunningServer {
        url,
        lan_url,
        stop,
        worker: Some(worker),
    })
}

fn preferences_path() -> PathBuf {
    config::config_dir().join("launcher.conf")
}

fn is_valid_vault(path: &Path) -> bool {
    path.is_dir() || is_zip_archive_file(path)
}

fn is_zip_archive_file(path: &Path) -> bool {
    zip_archive::is_zip_archive_path(path) && path.is_file()
}

fn is_obsidian_vault(path: &Path) -> bool {
    path.join(".obsidian").is_dir()
}

#[cfg(not(target_os = "android"))]
fn selected_vault_status(prepared: &PreparedVault) -> String {
    if let Some(archive) = prepared.archive.as_ref() {
        let root = match &archive.layout {
            ArchiveLayout::Root => ".obsidian at the archive root".to_string(),
            ArchiveLayout::SingleFolder(folder) => format!("single top-level folder {folder}/"),
            ArchiveLayout::Plain => "no .obsidian folder found".to_string(),
        };
        return format!(
            "ZIP archive selected ({root}). Archives open read-only; start the server when ready."
        );
    }
    if prepared.is_obsidian_vault() {
        "Vault selected. Start the server when ready.".into()
    } else {
        "Folder selected without an .obsidian folder. Start the server when ready.".into()
    }
}

fn parse_port(value: &str) -> Result<u16, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    trimmed
        .parse::<u16>()
        .map_err(|_| "Port must be a number between 0 and 65535 (0 picks a free port).".into())
}

#[derive(Default)]
struct LauncherPreferences {
    recent_vaults: Vec<PathBuf>,
    recent_homepages: Vec<String>,
    last_vault: Option<PathBuf>,
    last_homepage: String,
}
impl LauncherPreferences {
    fn from_text(text: &str) -> Self {
        let mut p = Self::default();
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("vault=") {
                p.last_vault = Some(PathBuf::from(v));
            } else if let Some(v) = line.strip_prefix("homepage=") {
                p.last_homepage = v.to_string();
            } else if let Some(v) = line.strip_prefix("recent_vault=") {
                let path = PathBuf::from(v);
                if is_valid_vault(&path) && !p.recent_vaults.contains(&path) {
                    p.recent_vaults.push(path);
                }
            } else if let Some(v) = line.strip_prefix("recent_homepage=") {
                if !v.is_empty() && !p.recent_homepages.iter().any(|x| x == v) {
                    p.recent_homepages.push(v.to_string());
                }
            }
        }
        if let Some(v) = p.last_vault.clone() {
            if is_valid_vault(&v) {
                p.recent_vaults.retain(|x| x != &v);
                p.recent_vaults.insert(0, v);
            } else {
                p.last_vault = None;
            }
        }
        if !p.last_homepage.is_empty() {
            let v = p.last_homepage.clone();
            p.recent_homepages.retain(|x| x != &v);
            p.recent_homepages.insert(0, v);
        }
        p.recent_vaults.truncate(8);
        p.recent_homepages.truncate(8);
        p
    }
    fn render(&self) -> String {
        let mut out = String::new();
        if let Some(v) = &self.last_vault {
            out.push_str(&format!("vault={}\n", v.display()));
        }
        out.push_str(&format!("homepage={}\n", self.last_homepage));
        for v in &self.recent_vaults {
            out.push_str(&format!("recent_vault={}\n", v.display()));
        }
        for v in &self.recent_homepages {
            out.push_str(&format!("recent_homepage={}\n", v));
        }
        out
    }
    fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .map(|text| Self::from_text(&text))
            .unwrap_or_default()
    }
    fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.render())
    }
    fn load() -> Self {
        Self::load_from(&preferences_path())
    }
    fn save(&self) {
        let _ = self.save_to(&preferences_path());
    }
    fn remember_vault(&mut self, path: PathBuf) {
        self.recent_vaults.retain(|v| v != &path);
        self.recent_vaults.insert(0, path.clone());
        self.recent_vaults.truncate(8);
        self.last_vault = Some(path);
        self.save();
    }
    fn remember_homepage(&mut self, value: String) {
        self.recent_homepages.retain(|v| v != &value);
        if !value.is_empty() {
            self.recent_homepages.insert(0, value.clone());
            self.recent_homepages.truncate(8);
        }
        self.last_homepage = value;
        self.save();
    }
}

fn ensure_launcher_config_file_at(path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        LauncherPreferences::default().save_to(path)?;
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
struct ChildServer {
    child: process::Child,
    url: String,
    lan_url: Option<String>,
    stdout_reader: Option<JoinHandle<()>>,
    stderr_reader: Option<JoinHandle<()>>,
}

#[cfg(not(target_os = "android"))]
impl Drop for ChildServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.stdout_reader.take() {
            let _ = reader.join();
        }
        if let Some(reader) = self.stderr_reader.take() {
            let _ = reader.join();
        }
    }
}

#[cfg(not(target_os = "android"))]
fn extract_url_after(line: &str, marker: &str) -> Option<String> {
    let marker_at = line.find(marker)?;
    let rest = &line[marker_at + marker.len()..];
    let https_at = rest.find("https://");
    let http_at = rest.find("http://");
    let url_at = match (https_at, http_at) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(left), None) => Some(left),
        (None, Some(right)) => Some(right),
        (None, None) => None,
    }?;
    let url_rest = &rest[url_at..];
    let end = url_rest
        .find(|character: char| character.is_whitespace())
        .unwrap_or(url_rest.len());
    Some(url_rest[..end].to_string())
}

#[cfg(not(target_os = "android"))]
fn start_server_process(
    vault: &Path,
    index_page: Option<&str>,
    allow_lan: bool,
    read_only: bool,
    allow_remote_write: bool,
    use_https: bool,
    port: u16,
) -> Result<ChildServer, String> {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Instant;

    let executable =
        env::current_exe().map_err(|error| format!("Cannot locate VaultLite: {error}"))?;
    let mut command = process::Command::new(executable);
    command.arg("--vault").arg(vault);
    if let Some(page) = index_page.filter(|value| !value.trim().is_empty()) {
        command.arg("--index").arg(page.trim());
    }
    command.arg("--port").arg(port.to_string());
    if allow_lan {
        command.arg("--lan");
    }
    if read_only {
        command.arg("--read-only");
    }
    if allow_remote_write {
        command.arg("--allow-remote-write");
    }
    if use_https {
        command.arg("--https");
    }
    command.arg("--no-open");
    command.env("VAULTLITE_HEADLESS", "1");
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Unable to start server process: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Server process stdout unavailable".to_string())?;
    let stderr = child.stderr.take();
    let stderr_tail = Arc::new(Mutex::new(String::new()));
    let stderr_tail_clone = Arc::clone(&stderr_tail);
    let stderr_reader = stderr.map(|stderr| {
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(mut tail) = stderr_tail_clone.lock() {
                    if tail.len() < 4000 {
                        tail.push_str(&line);
                        tail.push('\n');
                    }
                }
            }
        })
    });
    let (sender, receiver) = mpsc::channel::<String>();
    let stdout_reader = thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if (line.contains("VaultLite serving") || line.contains("LAN link"))
                && sender.send(line).is_err()
            {
                break;
            }
        }
    });

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut lan_grace_deadline: Option<Instant> = None;
    let mut url: Option<String> = None;
    let mut lan_url: Option<String> = None;
    loop {
        let now = Instant::now();
        let remaining = deadline.saturating_duration_since(now);
        if remaining.is_zero() {
            break;
        }
        let wait = match lan_grace_deadline {
            Some(grace) => remaining.min(grace.saturating_duration_since(now)),
            None => remaining,
        };
        if wait.is_zero() {
            break;
        }
        match receiver.recv_timeout(wait) {
            Ok(line) => {
                if let Some(found) = extract_url_after(&line, "VaultLite serving") {
                    url = Some(found);
                    if allow_lan && lan_url.is_none() {
                        lan_grace_deadline = Some(Instant::now() + Duration::from_millis(250));
                    }
                } else if let Some(found) = extract_url_after(&line, "LAN link") {
                    lan_url = Some(found);
                }
                if url.is_some() && (!allow_lan || lan_url.is_some()) {
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => break,
        }
    }
    if url.is_none() {
        let _ = child.kill();
        let _ = child.wait();
        let _ = stdout_reader.join();
        if let Some(reader) = stderr_reader {
            let _ = reader.join();
        }
        let tail = stderr_tail
            .lock()
            .map(|guard| guard.trim().to_string())
            .unwrap_or_default();
        return Err(if tail.is_empty() {
            "Server process did not report its local URL".into()
        } else {
            format!("Server failed to start: {tail}")
        });
    }
    Ok(ChildServer {
        child,
        url: url.unwrap_or_default(),
        lan_url,
        stdout_reader: Some(stdout_reader),
        stderr_reader,
    })
}

#[cfg(not(target_os = "android"))]
struct VaultLiteDesktop {
    vault: Option<PathBuf>,
    homepage: String,
    port: String,
    allow_lan: bool,
    read_only: bool,
    allow_remote_write: bool,
    use_https: bool,
    server: Option<ChildServer>,
    // Keep the extracted archive alive until after the child server is killed
    // (server is declared before prepared_vault so it drops first).
    prepared_vault: Option<PreparedVault>,
    status: String,
    preferences: LauncherPreferences,
}
#[cfg(not(target_os = "android"))]
impl Default for VaultLiteDesktop {
    fn default() -> Self {
        let preferences = LauncherPreferences::load();
        let mut vault = preferences.last_vault.clone().filter(|p| is_valid_vault(p));
        let homepage = preferences.last_homepage.clone();
        let mut prepared_vault = None;
        let mut read_only = false;
        let mut status =
            "Choose an Obsidian vault folder or ZIP archive, or select a recent one.".into();
        if let Some(path) = vault.clone() {
            match PreparedVault::open(&path) {
                Ok(prepared) => {
                    read_only = prepared.is_archive();
                    status = selected_vault_status(&prepared);
                    vault = Some(prepared.input.clone());
                    prepared_vault = Some(prepared);
                }
                Err(error) => {
                    vault = None;
                    status = format!("Unable to restore last vault: {error}");
                }
            }
        }
        Self {
            vault,
            homepage,
            port: "0".into(),
            allow_lan: false,
            read_only,
            allow_remote_write: false,
            use_https: false,
            server: None,
            prepared_vault,
            status,
            preferences,
        }
    }
}
#[cfg(not(target_os = "android"))]
impl VaultLiteDesktop {
    fn ensure_config_files(&self) -> std::io::Result<(PathBuf, PathBuf, PathBuf)> {
        let folder = config::config_dir();
        fs::create_dir_all(&folder)?;
        let commands = UiConfig::ensure_file()?;
        let launcher = preferences_path();
        ensure_launcher_config_file_at(&launcher)?;
        self.preferences.save_to(&launcher)?;
        Ok((folder, commands, launcher))
    }
    fn open_config_folder(&mut self) {
        let folder = config::config_dir();
        match self.ensure_config_files().and_then(|_| open_path(&folder)) {
            Ok(()) => self.status = format!("Opened config folder: {}", folder.display()),
            Err(error) => {
                self.status = format!("Could not open config folder {}: {error}", folder.display())
            }
        }
    }
    fn open_commands_config(&mut self) {
        let path = config::commands_path();
        match self.ensure_config_files().and_then(|(_, commands, _)| {
            open_path(&commands)?;
            Ok(commands)
        }) {
            Ok(path) => self.status = format!("Opened commands.conf: {}", path.display()),
            Err(error) => {
                self.status = format!("Could not open commands.conf {}: {error}", path.display())
            }
        }
    }
    fn open_launcher_config(&mut self) {
        let path = preferences_path();
        match self.ensure_config_files().and_then(|(_, _, launcher)| {
            open_path(&launcher)?;
            Ok(launcher)
        }) {
            Ok(path) => self.status = format!("Opened launcher.conf: {}", path.display()),
            Err(error) => {
                self.status = format!("Could not open launcher.conf {}: {error}", path.display())
            }
        }
    }
    fn ensure_prepared(&mut self) -> Result<(), String> {
        if self.prepared_vault.is_some() {
            return Ok(());
        }
        let Some(path) = self.vault.clone() else {
            return Err("Select a vault folder or ZIP archive first.".into());
        };
        let prepared = PreparedVault::open(&path)?;
        self.vault = Some(prepared.input.clone());
        self.prepared_vault = Some(prepared);
        Ok(())
    }
    fn select_vault_path(&mut self, path: &Path, confirm_non_obsidian: bool) -> bool {
        let prepared = match PreparedVault::open(path) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.status = error;
                return false;
            }
        };
        if confirm_non_obsidian && !prepared.is_obsidian_vault() {
            let (title, message) = if prepared.is_archive() {
                (
                    "Archive is not an Obsidian vault",
                    "This archive does not contain an .obsidian folder at its root or inside a single top-level folder.\n\nVaultLite can still browse its extracted Markdown and other files, but it may not be an Obsidian vault. Are you sure you want to open this archive?",
                )
            } else {
                (
                    "Folder is not an Obsidian vault",
                    "This folder does not contain an .obsidian folder.\n\nVaultLite can still browse Markdown and other files in it, but it may not be an Obsidian vault. Are you sure you want to use this folder?",
                )
            };
            let choice = tinyfiledialogs::message_box_ok_cancel(
                title,
                message,
                tinyfiledialogs::MessageBoxIcon::Warning,
                tinyfiledialogs::OkCancel::Cancel,
            );
            if choice != tinyfiledialogs::OkCancel::Ok {
                self.status = "Selection was not added because it is not an Obsidian vault.".into();
                return false;
            }
        }
        let is_archive = prepared.is_archive();
        let input = prepared.input.clone();
        if is_archive {
            self.read_only = true;
        }
        self.status = selected_vault_status(&prepared);
        self.vault = Some(input.clone());
        self.prepared_vault = Some(prepared);
        self.preferences.remember_vault(input);
        true
    }
    fn choose_vault(&mut self) {
        let start = self
            .vault
            .as_ref()
            .or(self.preferences.last_vault.as_ref())
            .and_then(|p| p.to_str())
            .unwrap_or("");
        if let Some(selected) =
            tinyfiledialogs::select_folder_dialog("Select Obsidian vault folder", start)
        {
            self.select_vault_path(Path::new(&selected), true);
        }
    }
    fn choose_archive(&mut self) {
        let start = self
            .vault
            .as_ref()
            .map(|path| {
                if path.is_dir() {
                    path.as_path()
                } else {
                    path.parent().unwrap_or(path)
                }
            })
            .or(self.preferences.last_vault.as_ref().map(|path| {
                if path.is_dir() {
                    path.as_path()
                } else {
                    path.parent().unwrap_or(path)
                }
            }))
            .and_then(|path| path.to_str())
            .unwrap_or("");
        if let Some(selected) = tinyfiledialogs::open_file_dialog(
            "Select Obsidian vault ZIP archive",
            start,
            Some((&["*.zip", "*.ZIP"], "ZIP archives")),
        ) {
            self.select_vault_path(Path::new(&selected), true);
        }
    }
    fn choose_homepage(&mut self) {
        if let Err(error) = self.ensure_prepared() {
            self.status = error;
            return;
        }
        let Some(vault) = self
            .prepared_vault
            .as_ref()
            .map(|prepared| prepared.root.clone())
        else {
            self.status = "Select a vault before choosing a homepage.".into();
            return;
        };
        let start = vault.to_str().unwrap_or("");
        if let Some(selected) = tinyfiledialogs::open_file_dialog(
            "Select homepage Markdown file",
            start,
            Some((&["*.md", "*.markdown"], "Markdown files")),
        ) {
            let path = PathBuf::from(selected);
            let Some(relative) = vault_relative_markdown(&vault, &path) else {
                self.status = "Homepage must be a Markdown note inside the selected vault.".into();
                return;
            };
            let value = normalized_rel(&relative);
            self.homepage = value.clone();
            self.preferences.remember_homepage(value);
            self.status = "Homepage selected.".into();
        }
    }
}
#[cfg(not(target_os = "android"))]
impl eframe::App for VaultLiteDesktop {
    fn update(&mut self, ctx: &eframe::egui::Context, _frame: &mut eframe::Frame) {
        use eframe::egui;
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.heading("VaultLite");
                ui.label("A minimal, read-only browser for your Obsidian vault");
            });
            ui.add_space(14.0);
            let running = self.server.is_some();
            ui.label("Vault folder or ZIP archive");
            ui.horizontal(|ui| {
                let display = self.vault.as_ref().map(|p| p.display().to_string())
                    .unwrap_or_else(|| "No vault selected".into());
                ui.add_sized([(ui.available_width() - 168.0).max(80.0), 30.0], egui::Label::new(display).truncate());
                if ui.add_enabled(!running, egui::Button::new("Folder…"))
                    .on_hover_text("Choose a vault folder; recent selections are remembered").clicked() {
                    self.choose_vault();
                }
                if ui.add_enabled(!running, egui::Button::new("Archive…"))
                    .on_hover_text("Choose a ZIP archive; .obsidian is detected at the archive root or in a single top-level folder").clicked() {
                    self.choose_archive();
                }
            });
            if !self.preferences.recent_vaults.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("Recent vaults:").small().weak());
                    for path in self.preferences.recent_vaults.clone() {
                        let label = path.file_name().unwrap_or_default().to_string_lossy().to_string();
                        if ui.add_enabled(!running, egui::Button::new(label))
                            .on_hover_text(path.display().to_string()).clicked() {
                            self.select_vault_path(&path, false);
                        }
                    }
                });
            }
            ui.add_space(10.0);
            ui.label("Homepage note (optional)");
            ui.horizontal(|ui| {
                ui.add_enabled(!running, egui::TextEdit::singleline(&mut self.homepage)
                    .desired_width(ui.available_width() - 105.0).hint_text("Home.md"));
                if ui.add_enabled(!running && self.vault.is_some(), egui::Button::new("Browse…"))
                    .on_hover_text("Choose a Markdown homepage from the selected vault").clicked() {
                    self.choose_homepage();
                }
            });
            if !self.preferences.recent_homepages.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("Recent pages:").small().weak());
                    for entry in self.preferences.recent_homepages.clone() {
                        if ui.add_enabled(!running, egui::Button::new(entry.clone()))
                            .on_hover_text("Reuse a previously selected homepage").clicked() {
                            self.homepage = entry.clone(); self.preferences.remember_homepage(entry);
                        }
                    }
                });
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label("Port");
                ui.add_enabled(
                    !running,
                    egui::TextEdit::singleline(&mut self.port)
                        .desired_width(90.0)
                        .hint_text("0"),
                );
                ui.label(egui::RichText::new("0 = automatic").small().weak());
            });
            ui.add_space(10.0);
            let archive_selected = self.prepared_vault.as_ref().is_some_and(|p| p.is_archive())
                || self.vault.as_ref().is_some_and(|path| is_zip_archive_file(path));
            ui.add_enabled(
                !running,
                egui::Checkbox::new(&mut self.allow_lan, "Allow LAN access (0.0.0.0)"),
            );
            ui.add_enabled(
                !running && !archive_selected,
                egui::Checkbox::new(&mut self.read_only, "Read-only mode (disable editing and file changes)"),
            );
            if archive_selected {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new("ZIP archives are extracted to a temporary folder and opened read-only.")
                            .small()
                            .weak(),
                    )
                    .wrap(),
                );
            }
            ui.add_enabled(
                !running && !archive_selected,
                egui::Checkbox::new(
                    &mut self.allow_remote_write,
                    "Allow remote writing (LAN devices can edit notes and files)",
                ),
            );
            ui.add_enabled(
                !running,
                egui::Checkbox::new(&mut self.use_https, "Serve over HTTPS (self-signed certificate)"),
            );
            if self.allow_lan {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(LAN_WARNING)
                            .color(egui::Color32::from_rgb(200, 80, 50)),
                    )
                    .wrap(),
                );
            }
            if self.allow_remote_write && !archive_selected {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "Remote writing is enabled: devices on your LAN can edit this vault when they have the page URL/token. Only use this on trusted networks.",
                        )
                        .color(egui::Color32::from_rgb(200, 80, 50)),
                    )
                    .wrap(),
                );
            }
            ui.add_space(10.0);
            ui.separator();
            ui.label("Configuration");
            let config_folder = config::config_dir();
            ui.add(
                egui::Label::new(
                    egui::RichText::new(config_folder.display().to_string())
                        .small()
                        .weak(),
                )
                .truncate(),
            );
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Open config folder")
                    .on_hover_text("Open the VaultLite configuration folder in your file manager")
                    .clicked()
                {
                    self.open_config_folder();
                }
                if ui
                    .button("Edit commands.conf")
                    .on_hover_text("Open commands.conf with the default text editor")
                    .clicked()
                {
                    self.open_commands_config();
                }
                if ui
                    .button("Edit launcher.conf")
                    .on_hover_text("Open launcher.conf with the default text editor")
                    .clicked()
                {
                    self.open_launcher_config();
                }
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(!running && self.vault.is_some(), egui::Button::new("▶  Start server")).clicked() {
                    if let Err(error) = self.ensure_prepared() {
                        self.status = error;
                    } else if let Some((root, input, is_archive)) = self.prepared_vault.as_ref()
                        .map(|prepared| (prepared.root.clone(), prepared.input.clone(), prepared.is_archive()))
                    {
                        match parse_port(&self.port) {
                            Ok(port) => {
                                self.preferences.remember_vault(input);
                                self.preferences.remember_homepage(self.homepage.clone());
                                let read_only = self.read_only || is_archive;
                                let allow_remote_write = self.allow_remote_write && !is_archive;
                                match start_server_process(
                                    &root,
                                    Some(&self.homepage),
                                    self.allow_lan,
                                    read_only,
                                    allow_remote_write,
                                    self.use_https,
                                    port,
                                ) {
                                    Ok(server) => {
                                        open_default_browser(&server.url);
                                        let base = match &server.lan_url {
                                            Some(link) => format!("Running at {} · LAN link: {}", server.url, link),
                                            None if self.allow_lan => format!("Running at {} · LAN enabled, but no LAN IP was detected", server.url),
                                            None => format!("Running at {}", server.url),
                                        };
                                        self.status = if is_archive {
                                            format!("{base} · ZIP archive (read-only)")
                                        } else {
                                            base
                                        };
                                        self.server = Some(server);
                                    }
                                    Err(error) => self.status = error,
                                }
                            }
                            Err(error) => self.status = error,
                        }
                    }
                }
                if ui.add_enabled(running, egui::Button::new("■  Stop server")).clicked() {
                    self.server.take();
                    let temporary_archive = self.prepared_vault.take().is_some_and(|prepared| prepared.is_archive());
                    self.status = if temporary_archive {
                        "Server stopped. Temporary archive extraction removed.".into()
                    } else {
                        "Server stopped.".into()
                    };
                }
                if let Some(server) = self.server.as_ref() {
                    if ui.button("Open browser").clicked() { open_default_browser(&server.url); }
                }
            });
            ui.add_space(12.0); ui.separator();
            ui.add(egui::Label::new(self.status.as_str()).selectable(true).wrap());
            ui.add_space(6.0);
            let footer = if self.server.is_some() && self.allow_lan && self.allow_remote_write && !archive_selected {
                "LAN access and remote writing are active: devices on your local network can read and edit this vault. Your vault is not uploaded anywhere."
            } else if self.server.is_some() && self.allow_lan {
                "LAN access is active: devices on your local network can read this vault. Your vault is not uploaded anywhere."
            } else {
                "By default the server is available only on this computer (127.0.0.1). Your vault is not uploaded anywhere."
            };
            ui.add(egui::Label::new(egui::RichText::new(footer).small().weak()).wrap());
        });
    }
}

#[cfg(not(target_os = "android"))]
fn run_gui() {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([640.0, 620.0])
            .with_min_inner_size([540.0, 560.0]),
        ..Default::default()
    };
    if let Err(error) = eframe::run_native(
        "VaultLite",
        options,
        Box::new(|_creation_context| Ok(Box::new(VaultLiteDesktop::default()))),
    ) {
        eprintln!("Unable to start VaultLite window: {error}");
    }
}

#[cfg(target_os = "windows")]
fn attach_cli_console() {
    use windows_sys::Win32::System::Console::{AllocConsole, AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        // A GUI-subsystem executable has no console by default. Reattach to the
        // invoking terminal for CLI use, or allocate one when launched directly.
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            let _ = AllocConsole();
        }
    }
}

fn main() {
    // No arguments opens the desktop launcher. Passing CLI flags keeps the
    // original terminal workflow available for scripts and power users.
    if env::args_os().len() > 1 {
        #[cfg(target_os = "windows")]
        if env::var_os("VAULTLITE_HEADLESS").is_none() {
            attach_cli_console();
        }
        run_cli();
    } else {
        #[cfg(not(target_os = "android"))]
        run_gui();
        #[cfg(target_os = "android")]
        {
            eprintln!("Usage: vaultlite --vault PATH [--index NOTE] [--port PORT] [--lan] [--qr]");
            process::exit(2);
        }
    }
}

#[cfg(test)]
mod page_tests {
    use super::*;

    #[test]
    fn page_injects_assets_navigation_content_and_bindings() {
        let config_json = UiConfig::default().to_json();
        let html = page("Note", "<p>body</p>", "<div>nav</div>", &config_json);
        assert!(html.contains("<style>"));
        assert!(html.contains("<svg class=\"icon-sprite\""));
        assert!(html.contains("\"toggle-right-sidebar\":\"Alt+X\""));
        assert!(html.contains("<div>nav</div>"));
        assert!(html.contains("<p>body</p>"));
        // The right-sidebar toggle is the far-right control, after the palette.
        let palette = html.find("id=\"open-command-palette\"").unwrap();
        let right_toggle = html.find("id=\"show-right-sidebar\"").unwrap();
        assert!(palette < right_toggle);
        assert!(html.contains("id=\"open-command-palette\""));
        // The outline starts below the fixed control rail.
        assert!(html.contains("calc(var(--top-rail) + 14px)"));
        for placeholder in [
            "__TITLE__",
            "__NAV__",
            "__CONTENT__",
            "__CONFIG__",
            "__CSS__",
            "__JS__",
        ] {
            assert!(!html.contains(placeholder), "unreplaced {placeholder}");
        }
    }

    #[test]
    fn canvas_files_have_a_dedicated_icon() {
        assert!(is_canvas(Path::new("Board.canvas")));
        assert!(is_canvas(Path::new("FOLDER/BOARD.CANVAS")));
        assert_eq!(file_icon(Path::new("Board.canvas")), "i-canvas");
        assert!(!is_canvas(Path::new("Board.md")));
    }

    #[test]
    fn toc_entries_carry_collapse_metadata_and_width_buttons_are_ordered() {
        let dir = std::env::temp_dir().join(format!("vaultlite-toc-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Toc.md"), "# A\n\n## B\n\n### C\n\n## D\n").unwrap();

        let root = dir.canonicalize().unwrap();
        let index = VaultIndex::build(&root);
        let source = fs::read_to_string(root.join("Toc.md")).unwrap();
        let html = render_note(&root, &index, Path::new("Toc.md"), "Toc", &source);

        assert!(html.contains("class=\"toc-entry toc-level-1\" data-level=\"1\" data-id=\"a\""));
        assert!(html.contains("class=\"toc-entry toc-level-2\" data-level=\"2\" data-id=\"b\""));
        assert!(html.contains("class=\"toc-entry toc-level-3\" data-level=\"3\" data-id=\"c\""));
        assert!(html.contains("data-toc-toggle"));
        assert!(html.contains("title=\"Collapse all headings to level 1\""));
        // The wider button comes first now, followed by the narrower button.
        // A right-docked panel grows leftward, so the widen button points left.
        let larger = html.find("data-toc-resize=\"larger\"").unwrap();
        let smaller = html.find("data-toc-resize=\"smaller\"").unwrap();
        assert!(larger < smaller);
        assert!(html.contains(
            "data-toc-resize=\"larger\" type=\"button\" title=\"Increase right sidebar width\" aria-label=\"Increase right sidebar width\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#i-chevron-left\"/>"
        ));
        assert!(html.contains(
            "data-toc-resize=\"smaller\" type=\"button\" title=\"Decrease right sidebar width\" aria-label=\"Decrease right sidebar width\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#i-chevron-right\"/>"
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn page_defaults_to_dark_theme() {
        let config_json = UiConfig::default().to_json();
        let html = page("Note", "", "", &config_json);
        assert!(html.contains("<html lang=\"en\" data-theme=\"dark\">"));
    }

    #[test]
    fn parse_port_accepts_auto_and_valid_ports() {
        assert_eq!(parse_port("").unwrap(), 0);
        assert_eq!(parse_port(" 0 ").unwrap(), 0);
        assert_eq!(parse_port("8080").unwrap(), 8080);
        assert_eq!(parse_port("65535").unwrap(), 65535);
        assert!(parse_port("65536").is_err());
        assert!(parse_port("http").is_err());
    }

    #[test]
    fn single_page_and_graph_keep_the_toc_sidebar_visible() {
        let page = single_page("Board", "<div>body</div>");
        assert!(page.contains("<div class=\"layout\"><main>"));
        assert!(page.contains("<aside aria-label=\"Table of contents\""));
        assert!(page.contains("No headings"));
        let graph = render_graph();
        assert!(graph.contains("<div class=\"layout graph-layout\">"));
        assert!(graph.contains("<aside aria-label=\"Table of contents\""));
        assert!(graph.contains("No headings"));
    }

    #[test]
    fn lan_url_uses_device_ip_and_port() {
        use std::net::{Ipv4Addr, Ipv6Addr};
        assert_eq!(
            lan_url(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 25)), 8080),
            "http://192.168.1.25:8080/"
        );
        assert_eq!(
            lan_url(IpAddr::V6(Ipv6Addr::LOCALHOST), 8080),
            "http://[::1]:8080/"
        );
    }

    #[test]
    fn markdown_link_after_embed_in_callout_renders() {
        let dir =
            std::env::temp_dir().join(format!("vaultlite-callout-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("dua.webp"), b"fake").unwrap();
        fs::write(
            dir.join("Dua.md"),
            ">[!Dua]\n>![[dua.webp]]\n>[The Difference\\~ Link](https://www.youtube.com/shorts/UTFsRfCY2-4)\n",
        )
        .unwrap();
        let root = dir.canonicalize().unwrap();
        let index = VaultIndex::build(&root);
        let source = fs::read_to_string(root.join("Dua.md")).unwrap();
        let html = render_note(&root, &index, Path::new("Dua.md"), "Dua", &source);
        assert!(html.contains("class=\"vault-image\""));
        assert!(html.contains("href=\"https://www.youtube.com/shorts/UTFsRfCY2-4\""));
        assert!(html.contains(">The Difference~ Link</a>"));
        assert!(!html.contains("[The Difference"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn obsidian_heading_embeds_and_links_render_sections_and_anchors() {
        let dir =
            std::env::temp_dir().join(format!("vaultlite-heading-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("Target.md"),
            "# Intro\n\nIntro text\n\n## Part One\n\nPart one **body**.\n\n### Child\n\nChild text.\n\n## Part Two\n\nPart two text.\n",
        )
        .unwrap();
        fs::write(
            dir.join("Ref.md"),
            "# Heading\n\n[[#Heading]]\n\n[[Target#Part One|see part]]\n\n[Part](Target.md#Part One)\n\n![[Target#Part One]]\n",
        )
        .unwrap();
        fs::write(
            dir.join("Self.md"),
            "# Top\n\n## Section\n\nSection text.\n\n## Next\n\nNext text.\n\n[[#Section]]\n",
        )
        .unwrap();
        let root = dir.canonicalize().unwrap();
        let index = VaultIndex::build(&root);
        let ref_source = fs::read_to_string(root.join("Ref.md")).unwrap();
        let ref_html = render_note(&root, &index, Path::new("Ref.md"), "Ref", &ref_source);
        assert!(ref_html.contains("href=\"/note/Ref%2Emd#heading\">Heading</a>"));
        assert!(ref_html.contains("href=\"/note/Target%2Emd#part-one\">see part</a>"));
        assert!(ref_html.contains("href=\"/note/Target%2Emd#part-one\">Part</a>"));
        assert!(ref_html.contains("Part one <strong>body</strong>."));
        assert!(ref_html.contains("Child text."));
        assert!(!ref_html.contains("Part two text."));
        assert!(!ref_html.contains("Intro text"));

        let self_source = fs::read_to_string(root.join("Self.md")).unwrap();
        let self_html = render_note(&root, &index, Path::new("Self.md"), "Self", &self_source);
        assert!(self_html.contains("href=\"/note/Self%2Emd#section\">Section</a>"));
        assert!(self_html.contains("Section text."));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn media_files_participate_in_backlinks_graph_and_local_graph() {
        let dir = std::env::temp_dir().join(format!("vaultlite-media-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Note.md"), "![[photo.png]] and [[doc.pdf]]\n").unwrap();
        fs::write(dir.join("photo.png"), b"png").unwrap();
        fs::write(dir.join("doc.pdf"), b"%PDF").unwrap();
        let root = dir.canonicalize().unwrap();
        let index = VaultIndex::build(&root);
        let (by_target, by_source) = build_backlink_index(&root, &index);
        let note = index_of_path(&root, &index, &root.join("Note.md")).unwrap();
        let photo = index_of_path(&root, &index, &root.join("photo.png")).unwrap();
        let doc = index_of_path(&root, &index, &root.join("doc.pdf")).unwrap();

        assert_eq!(by_target.get(&photo), Some(&vec![note]));
        assert_eq!(by_target.get(&doc), Some(&vec![note]));
        assert!(by_source.get(&note).unwrap().contains(&photo));
        assert!(by_source.get(&note).unwrap().contains(&doc));

        let backlinks = render_backlinks(
            &root,
            &index,
            by_target.get(&photo).map(Vec::as_slice).unwrap_or(&[]),
            &[],
        );
        assert!(backlinks.contains("href=\"/note/Note%2Emd\""));
        let outgoing = render_backlinks(
            &root,
            &index,
            &[],
            by_source.get(&note).map(Vec::as_slice).unwrap_or(&[]),
        );
        assert!(outgoing.contains("href=\"/image/photo%2Epng\""));
        assert!(outgoing.contains("href=\"/file/doc%2Epdf\" target=\"_blank\" rel=\"noopener\""));
        assert!(outgoing.contains(">doc.pdf</a>"));
        assert!(outgoing.contains(">photo.png</a>"));

        let graph = build_graph_json(&root, &index, &by_source);
        assert!(graph.contains("{\"title\":\"photo.png\",\"path\":\"photo.png\"}"));
        assert!(graph.contains("{\"title\":\"doc.pdf\",\"path\":\"doc.pdf\"}"));
        assert!(graph.contains("\"links\":[[0,1],[0,2]]"));

        let local = build_local_graph_json(
            &root,
            &index,
            &by_target,
            &by_source,
            &root.join("photo.png"),
        );
        assert!(local.contains("{\"title\":\"photo.png\",\"path\":\"photo.png\"}"));
        assert!(local.contains("{\"title\":\"Note\",\"path\":\"Note.md\"}"));
        assert!(local.contains("\"links\":[[1,0]]"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_graph_json_contains_center_neighbors_and_edges() {
        let dir =
            std::env::temp_dir().join(format!("vaultlite-local-graph-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("A.md"), "[[B]] [[C]]\n").unwrap();
        fs::write(dir.join("B.md"), "[[A]]\n").unwrap();
        fs::write(dir.join("C.md"), "# C\n").unwrap();
        fs::write(dir.join("D.md"), "# isolated\n").unwrap();
        let root = dir.canonicalize().unwrap();
        let index = VaultIndex::build(&root);
        let (by_target, by_source) = build_backlink_index(&root, &index);
        let json =
            build_local_graph_json(&root, &index, &by_target, &by_source, &root.join("A.md"));
        assert!(json.contains("{\"title\":\"A\",\"path\":\"A.md\"}"));
        assert!(json.contains("{\"title\":\"B\",\"path\":\"B.md\"}"));
        assert!(json.contains("{\"title\":\"C\",\"path\":\"C.md\"}"));
        assert!(!json.contains("D.md"));
        assert!(json.contains("\"links\":[[0,1],[0,2],[1,0]]"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backlink_index_resolves_links_via_file_indices() {
        let dir =
            std::env::temp_dir().join(format!("vaultlite-backlink-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("A.md"), "See [[B]].\n").unwrap();
        fs::write(dir.join("B.md"), "See [C](C.md).\n").unwrap();
        fs::write(dir.join("C.md"), "# C\n").unwrap();

        let root = dir.canonicalize().unwrap();
        let index = VaultIndex::build(&root);
        let (by_target, by_source) = build_backlink_index(&root, &index);
        let a = index_of_path(&root, &index, &root.join("A.md")).unwrap();
        let b = index_of_path(&root, &index, &root.join("B.md")).unwrap();
        let c = index_of_path(&root, &index, &root.join("C.md")).unwrap();

        assert_eq!(by_source.get(&a), Some(&vec![b]));
        assert_eq!(by_target.get(&b), Some(&vec![a]));
        assert_eq!(by_source.get(&b), Some(&vec![c]));
        assert_eq!(by_target.get(&c), Some(&vec![b]));

        let html = render_backlinks(
            &root,
            &index,
            by_target.get(&b).map(Vec::as_slice).unwrap_or(&[]),
            by_source.get(&b).map(Vec::as_slice).unwrap_or(&[]),
        );
        assert!(html.contains("href=\"/note/A%2Emd\""));
        assert!(html.contains("href=\"/note/C%2Emd\""));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn callout_lazy_continuation_lines_stay_inside_callout() {
        let source = ">[!Note] Arabic\nنص عربي\n\n>[!Warning] Transliteration\nLatin text\n\n>[!tip] English\nEnglish text\n\n>1 \"Footnote quote\"\n";
        let html = render_markdown_fragment(source);

        let note_start = html.find("callout-note").expect("note callout missing");
        let warning_start = html
            .find("callout-warning")
            .expect("warning callout missing");
        let tip_start = html.find("callout-tip").expect("tip callout missing");
        let quote_start = html.find("<blockquote>").expect("standalone quote missing");

        assert!(html[note_start..warning_start].contains("نص عربي"));
        assert!(html[note_start..warning_start].contains("callout-content"));
        assert!(html[warning_start..tip_start].contains("Latin text"));
        assert!(html[warning_start..tip_start].contains("callout-content"));
        assert!(html[tip_start..quote_start].contains("English text"));
        assert!(html[tip_start..quote_start].contains("callout-content"));
        assert!(html[quote_start..].contains("Footnote quote"));
    }

    #[test]
    fn graph_json_lists_markdown_nodes_and_links() {
        let dir = std::env::temp_dir().join(format!("vaultlite-graph-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("A.md"), "[[B]] and [[C]] and ![[photo.png]]\n").unwrap();
        fs::write(dir.join("B.md"), "[C](C.md)\n").unwrap();
        fs::write(dir.join("C.md"), "# C\n").unwrap();
        fs::write(dir.join("D.md"), "# D isolated\n").unwrap();
        fs::write(dir.join("photo.png"), [0u8; 4]).unwrap();

        let root = dir.canonicalize().unwrap();
        let index = VaultIndex::build(&root);
        let (_, by_source) = build_backlink_index(&root, &index);
        let json = build_graph_json(&root, &index, &by_source);

        assert!(json.contains("{\"title\":\"A\",\"path\":\"A.md\"}"));
        assert!(json.contains("{\"title\":\"D\",\"path\":\"D.md\"}"));
        assert!(json.contains("{\"title\":\"photo.png\",\"path\":\"photo.png\"}"));
        assert!(json.contains("\"links\":[[0,1],[0,2],[0,4],[1,2]]"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn embedded_notes_render_and_stop_recursion() {
        let dir = std::env::temp_dir().join(format!("vaultlite-embed-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("A.md"), "# A\n\n![[B.md]]\n\n![[A.md]]\n").unwrap();
        fs::write(
            dir.join("B.md"),
            "# B\n\nSome **bold** text.\n\n![[A.md]]\n",
        )
        .unwrap();

        let root = dir.canonicalize().unwrap();
        let index = VaultIndex::build(&root);
        let source = fs::read_to_string(root.join("A.md")).unwrap();
        let html = render_note(&root, &index, Path::new("A.md"), "A", &source);

        assert!(
            html.contains("class=\"note-embed\""),
            "embed was not rendered"
        );
        assert!(
            html.contains("href=\"/note/B%2Emd\""),
            "embed title is missing"
        );
        assert!(
            html.contains("class=\"markdown-embed-link\" href=\"/note/B%2Emd\""),
            "embed open control is missing"
        );
        assert!(
            html.contains("class=\"svg-icon lucide-maximize-2\""),
            "embed open control is missing its icon"
        );
        assert!(
            html.contains("<strong>bold</strong>"),
            "embed Markdown was not rendered"
        );
        // One notice for A embedding itself, one for B embedding A.
        assert_eq!(html.matches("Recursive embed stopped").count(), 2);
        // Embedded headings must not leak into the top-level table of contents.
        assert!(html.contains("href=\"#a\""));
        assert!(!html.contains("href=\"#b\""));

        let _ = fs::remove_dir_all(&dir);
    }

    fn temp_vault(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vaultlite-{}-{}-{}",
            name,
            process::id(),
            session_token()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    fn ready_test_state(root: &Path) -> Arc<AppState> {
        let token = "test-token".to_string();
        let config_json = UiConfig::default().to_json_with("Test", &token);
        let state = empty_app_state(root.to_path_buf(), None, token, config_json);
        assert!(rebuild_snapshot(&state, false, true));
        state
    }

    #[test]
    fn block_refs_nested_headings_and_setext_embeds_render() {
        let root = temp_vault("blockrefs");
        fs::write(
            root.join("Target.md"),
            "# Top\n\n## Outer\n\n### Inner\n\nInner **body**.\n\n## Next\n\nNext text.\n\nParagraph block. ^block-1\n\nTail text.\n",
        )
        .unwrap();
        fs::write(
            root.join("Ref.md"),
            "[[Target#Outer#Inner]]\n\n![[Target#Outer#Inner]]\n\n[[Target#^block-1]]\n\n![[Target#^block-1]]\n",
        )
        .unwrap();
        let index = VaultIndex::build(&root);
        let target_source = fs::read_to_string(root.join("Target.md")).unwrap();
        let target_html = render_note(
            &root,
            &index,
            Path::new("Target.md"),
            "Target",
            &target_source,
        );
        assert!(target_html.contains("id=\"^block-1\""));
        assert!(target_html.contains("Paragraph block."));
        let ref_source = fs::read_to_string(root.join("Ref.md")).unwrap();
        let ref_html = render_note(&root, &index, Path::new("Ref.md"), "Ref", &ref_source);
        assert!(ref_html.contains("href=\"/note/Target%2Emd#inner\""));
        assert!(ref_html.contains("href=\"/note/Target%2Emd#^block-1\""));
        assert!(ref_html.contains("Inner <strong>body</strong>."));
        assert!(ref_html.contains("Paragraph block."));
        assert!(ref_html.contains("class=\"note-embed\""));
        assert!(!ref_html.contains("Next text."));
        assert!(!ref_html.contains("Tail text."));

        let setext = "Setext Title\n============\n\nSetext body.\n\nOther\n=====\n\nOther body.\n";
        fs::write(root.join("Setext.md"), setext).unwrap();
        let index = VaultIndex::build(&root);
        let html = render_note(&root, &index, Path::new("Setext.md"), "Setext", setext);
        assert!(html.contains(">Setext Title</h1>"));
        let section = extract_heading_section(setext, "Setext Title").unwrap();
        assert!(section.contains("Setext body."));
        assert!(!section.contains("Other body."));
        let nested = extract_heading_section(
            "# Root\n\n## One\n\n### Two\n\nTwo body.\n\n## Again\n\nAgain body.\n",
            "Root#One#Two",
        )
        .unwrap();
        assert!(nested.contains("Two body."));
        assert!(!nested.contains("Again body."));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn highlights_comments_block_ids_and_pdf_fragments_work() {
        let root = temp_vault("syntax");
        fs::write(root.join("doc.pdf"), b"%PDF-1.4").unwrap();
        let source = "==highlighted **text**== and %%hidden comment%% end\n\n`==code==`\n\n```\n%%keep%% ==keep==\n```\n\nPDF ![[doc.pdf#page=3]] and [[doc.pdf#page=2|Page 2]]\n\nLine ^my-block\n";
        let index = VaultIndex::build(&root);
        let html = render_note(&root, &index, Path::new("Note.md"), "Note", source);
        assert!(html.contains("<mark>"));
        assert!(html.contains("highlighted"));
        assert!(!html.contains("hidden comment"));
        assert!(html.contains("<code>==code==</code>"));
        assert!(html.contains("%%keep%% ==keep=="));
        assert!(html.contains("id=\"^my-block\""));
        assert!(html.contains(
            "<iframe class=\"pdf-embed\" src=\"/media/doc%2Epdf#page=3\" title=\"doc.pdf\""
        ));
        assert!(html.contains("href=\"/file/doc%2Epdf#page=2\""));
        assert!(html.contains(">Page 2</a>"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn content_search_matches_case_insensitive_unicode_and_snippets() {
        let root = temp_vault("search");
        fs::write(root.join("Alpha.md"), "# Alpha\n\nThe needle is here.\n").unwrap();
        fs::write(
            root.join("Beta.md"),
            "Another note with needle and needle again.\n",
        )
        .unwrap();
        fs::write(root.join("Cafe.md"), "A note about café culture.\n").unwrap();
        let state = ready_test_state(&root);
        let snapshot = state.snapshot();
        let json = search_snapshot_json(&root, &snapshot, "needle");
        assert!(json.contains("\"path\":\"Alpha.md\""));
        assert!(json.contains("\"path\":\"Beta.md\""));
        assert!(!json.contains("Cafe.md"));
        assert!(json.contains("needle"));
        let unicode = search_snapshot_json(&root, &snapshot, "CAFÉ");
        assert!(unicode.contains("Cafe.md"));
        assert!(!unicode.contains("Alpha.md"));
        let title = search_snapshot_json(&root, &snapshot, "alpha");
        assert!(title.contains("\"title\":\"Alpha\""));
        assert_eq!(
            parse_query_parameter("q=hello+world&x=1", "q").as_deref(),
            Some("hello world")
        );
        assert_eq!(
            parse_query_parameter("q=needle%20here", "q").as_deref(),
            Some("needle here")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn vault_refresh_updates_links_search_and_revision() {
        let root = temp_vault("refresh");
        fs::write(root.join("A.md"), "[[B]] oldword\n").unwrap();
        fs::write(root.join("B.md"), "# B\n").unwrap();
        fs::write(root.join("C.md"), "# C\n").unwrap();
        let state = ready_test_state(&root);
        let initial = state.snapshot();
        assert_eq!(initial.revision, 0);
        assert_eq!(initial.search.len(), 3);
        let a_index = index_of_path(&root, &initial.index, &root.join("A.md")).unwrap();
        let b_index = index_of_path(&root, &initial.index, &root.join("B.md")).unwrap();
        let c_index = index_of_path(&root, &initial.index, &root.join("C.md")).unwrap();
        assert_eq!(initial.by_source.get(&a_index), Some(&vec![b_index]));

        fs::write(root.join("A.md"), "[[C]] brand new word\n").unwrap();
        assert!(rebuild_snapshot(&state, true, false));
        let updated = state.snapshot();
        assert_eq!(updated.revision, 1);
        assert_eq!(updated.by_source.get(&a_index), Some(&vec![c_index]));
        assert!(search_snapshot_json(&root, &updated, "brand").contains("A.md"));
        assert!(!search_snapshot_json(&root, &updated, "oldword").contains("A.md"));
        assert!(!rebuild_snapshot(&state, true, false));

        fs::write(root.join("D.md"), "# D\n").unwrap();
        assert!(rebuild_snapshot(&state, true, false));
        let added = state.snapshot();
        assert_eq!(added.revision, 2);
        assert!(search_snapshot_json(&root, &added, "D").contains("D.md"));
        assert!(added.nav_html.contains("data-path=\"d.md\""));

        fs::remove_file(root.join("D.md")).unwrap();
        assert!(rebuild_snapshot(&state, true, false));
        let removed = state.snapshot();
        assert_eq!(removed.revision, 3);
        assert!(removed
            .index
            .files
            .iter()
            .all(|path| path.file_name() != Some(std::ffi::OsStr::new("D.md"))));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_detects_conflicts_and_returns_new_etag() {
        let root = temp_vault("save");
        fs::write(root.join("Note.md"), "Original\n").unwrap();
        let state = ready_test_state(&root);
        let path = root.join("Note.md");
        let initial_etag = etag_for_path(&path).unwrap();
        fs::write(&path, "Changed elsewhere\n").unwrap();
        let outcome = save_note_file(&state, &path, "My edit\n", Some(&initial_etag), false);
        assert!(matches!(outcome, SaveOutcome::Conflict { .. }));
        assert_eq!(fs::read_to_string(&path).unwrap(), "Changed elsewhere\n");

        let outcome = save_note_file(&state, &path, "My edit\n", Some(&initial_etag), true);
        let new_etag = match outcome {
            SaveOutcome::Saved { etag } => etag,
            _ => panic!("forced save failed"),
        };
        assert_eq!(fs::read_to_string(&path).unwrap(), "My edit\n");
        assert_ne!(new_etag, initial_etag);
        assert!(matches!(
            save_note_file(&state, &path, "Second\n", Some(&new_etag), false),
            SaveOutcome::Saved { .. }
        ));
        assert!(fs::read_dir(&root).unwrap().flatten().all(|entry| {
            !entry
                .file_name()
                .to_string_lossy()
                .contains("vaultlite-tmp")
        }));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn safe_join_rejects_traversal_invalid_paths_and_symlink_escapes() {
        let root = temp_vault("safejoin");
        fs::write(root.join("Inside.md"), "ok").unwrap();
        assert!(safe_join(&root, "Inside.md").is_some());
        for bad in [
            "../secret.txt",
            "%2e%2e%2fsecret.txt",
            "..%2F..%2Fetc%2Fpasswd",
            "%2e%2e/%2e%2e/x",
            "%FF",
            "a%00b",
            "%2Fetc%2Fpasswd",
        ] {
            assert!(safe_join(&root, bad).is_none(), "accepted {bad}");
        }
        let outside = temp_vault("outside");
        fs::write(outside.join("secret.txt"), "secret").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("link.txt")).unwrap();
            assert!(safe_join(&root, "link.txt").is_none());
        }
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn local_graph_depth_expands_neighbors() {
        let root = temp_vault("depth");
        fs::write(root.join("A.md"), "[[B]]\n").unwrap();
        fs::write(root.join("B.md"), "[[C]]\n").unwrap();
        fs::write(root.join("C.md"), "[[D]]\n").unwrap();
        fs::write(root.join("D.md"), "# end\n").unwrap();
        let index = VaultIndex::build(&root);
        let (by_target, by_source) = build_backlink_index(&root, &index);
        let one = build_local_graph_json_depth(
            &root,
            &index,
            &by_target,
            &by_source,
            &root.join("A.md"),
            1,
        );
        assert!(one.contains("B.md"));
        assert!(!one.contains("C.md"));
        let two = build_local_graph_json_depth(
            &root,
            &index,
            &by_target,
            &by_source,
            &root.join("A.md"),
            2,
        );
        assert!(two.contains("B.md"));
        assert!(two.contains("C.md"));
        assert!(!two.contains("D.md"));
        let _ = fs::remove_dir_all(&root);
    }

    fn http_request(
        port: u16,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (u16, HashMap<String, String>, String) {
        use std::net::TcpStream;
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut request =
            format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        if !body.is_empty() || method == "POST" {
            request.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        request.push_str("\r\n");
        request.push_str(body);
        stream.write_all(request.as_bytes()).unwrap();
        let mut response_bytes = Vec::new();
        stream.read_to_end(&mut response_bytes).unwrap();
        let response = String::from_utf8_lossy(&response_bytes);
        let (head, response_body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
        let status = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|value| value.parse::<u16>().ok())
            .unwrap_or(0);
        let mut parsed_headers = HashMap::new();
        for line in head.lines().skip(1) {
            if let Some((name, value)) = line.split_once(':') {
                parsed_headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
            }
        }
        (status, parsed_headers, response_body.to_string())
    }

    fn read_zip_entries(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
        let eocd = (0..=bytes.len().saturating_sub(4))
            .rev()
            .find(|&index| bytes[index..index + 4] == [0x50, 0x4b, 0x05, 0x06])
            .expect("ZIP EOCD");
        let count = u16::from_le_bytes([bytes[eocd + 10], bytes[eocd + 11]]) as usize;
        let central_offset =
            u32::from_le_bytes(bytes[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
        let mut position = central_offset;
        let mut entries = Vec::new();
        for _ in 0..count {
            assert_eq!(&bytes[position..position + 4], &[0x50, 0x4b, 0x01, 0x02]);
            let size = u32::from_le_bytes(bytes[position + 24..position + 28].try_into().unwrap())
                as usize;
            let name_len =
                u16::from_le_bytes([bytes[position + 28], bytes[position + 29]]) as usize;
            let extra_len =
                u16::from_le_bytes([bytes[position + 30], bytes[position + 31]]) as usize;
            let comment_len =
                u16::from_le_bytes([bytes[position + 32], bytes[position + 33]]) as usize;
            let local_offset =
                u32::from_le_bytes(bytes[position + 42..position + 46].try_into().unwrap())
                    as usize;
            let name =
                String::from_utf8(bytes[position + 46..position + 46 + name_len].to_vec()).unwrap();
            assert_eq!(
                &bytes[local_offset..local_offset + 4],
                &[0x50, 0x4b, 0x03, 0x04]
            );
            let local_name_len =
                u16::from_le_bytes([bytes[local_offset + 26], bytes[local_offset + 27]]) as usize;
            let local_extra_len =
                u16::from_le_bytes([bytes[local_offset + 28], bytes[local_offset + 29]]) as usize;
            let data_start = local_offset + 30 + local_name_len + local_extra_len;
            entries.push((name, bytes[data_start..data_start + size].to_vec()));
            position += 46 + name_len + extra_len + comment_len;
        }
        entries
    }

    #[test]
    fn file_viewers_render_media_code_pdf_and_fallback_pages() {
        let root = temp_vault("viewers");
        fs::write(root.join("clip.mp4"), b"not-a-real-video").unwrap();
        fs::write(root.join("song.mp3"), b"audio-bytes").unwrap();
        fs::write(root.join("doc.pdf"), b"%PDF-1.4").unwrap();
        fs::write(
            root.join("script.rs"),
            "fn main() {\n    println!(\"<hi>\");\n}\n",
        )
        .unwrap();
        fs::write(root.join("blob.bin"), [0u8, 1, 2, 3]).unwrap();

        let video = render_file_view(&root, &root.join("clip.mp4"));
        assert!(video.contains("<video class=\"media-player\""));
        assert!(video.contains("src=\"/media/clip%2Emp4\""));
        assert!(video.contains("href=\"/download/clip%2Emp4\""));
        let audio = render_file_view(&root, &root.join("song.mp3"));
        assert!(audio.contains("<audio class=\"media-player audio-player\""));
        assert!(audio.contains("src=\"/media/song%2Emp3\""));
        let pdf = render_file_view(&root, &root.join("doc.pdf"));
        assert!(pdf.contains("<iframe class=\"pdf-embed\" src=\"/media/doc%2Epdf\""));
        assert!(pdf.contains("href=\"/download/doc%2Epdf\""));
        let code = render_file_view(&root, &root.join("script.rs"));
        assert!(code.contains("data-code-view=\"true\" data-language=\"rust\""));
        assert!(code.contains("fn main()"));
        assert!(code.contains("&lt;hi&gt;"));
        assert!(code.contains("href=\"/download/script%2Ers\""));
        assert!(code.contains("href=\"/media/script%2Ers\""));
        let fallback = render_file_view(&root, &root.join("blob.bin"));
        assert!(fallback.contains("This file cannot be displayed in VaultLite"));
        assert!(fallback.contains("href=\"/download/blob%2Ebin\""));
        assert!(fallback.contains("href=\"/media/blob%2Ebin\""));
        assert!(fallback.contains("target=\"_blank\" rel=\"noopener\""));
        for page in [&video, &audio, &pdf, &code, &fallback] {
            assert!(page.contains(
                "<button type=\"button\" class=\"note-editor-button\" data-copy-download-link="
            ));
            assert!(page.contains(">Copy download link</button>"));
            assert!(page.contains(">Download QR</button>"));
        }
        assert_eq!(
            file_actions_html("Folder%2FDeep%2Emd", "meta"),
            "<div class=\"file-details\"><span class=\"file-meta\">meta</span><div class=\"file-actions\"><a class=\"note-editor-button\" href=\"/download/Folder%2FDeep%2Emd\" download>Download</a><a class=\"note-editor-button\" href=\"/media/Folder%2FDeep%2Emd\" target=\"_blank\" rel=\"noopener\">View in browser</a><button type=\"button\" class=\"note-editor-button\" data-copy-download-link=\"Folder%2FDeep%2Emd\">Copy download link</button><button type=\"button\" class=\"note-editor-button\" data-download-qr=\"Folder%2FDeep%2Emd\">Download QR</button></div></div>"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn archive_filters_cover_presets_custom_and_whole_vault() {
        let root = temp_vault("archive");
        fs::write(root.join("Note.md"), "# Note\n").unwrap();
        fs::write(root.join("Other.markdown"), "other").unwrap();
        fs::write(root.join("image.png"), b"pngdata").unwrap();
        fs::write(root.join("doc.pdf"), b"%PDF").unwrap();
        fs::write(root.join("secret.txt"), b"text").unwrap();
        fs::create_dir_all(root.join(".obsidian")).unwrap();
        fs::write(root.join(".obsidian/app.json"), "{}").unwrap();
        fs::create_dir_all(root.join("Folder/.Obsidian")).unwrap();
        fs::write(root.join("Folder/.Obsidian/nested.json"), "{}").unwrap();
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::write(root.join(".hidden/secret.txt"), b"hidden").unwrap();

        let build = |mode: &str, include: &str, exclude: &str| -> Vec<(String, Vec<u8>)> {
            let filter = ArchiveFilter::from_request(mode, include, exclude).unwrap();
            let out_dir = temp_vault("archive-out");
            let output = out_dir.join("out.zip");
            let job = Arc::new(Mutex::new(ArchiveJob {
                filename: "out.zip".into(),
                path: output.clone(),
                stage: "scanning".into(),
                files_done: 0,
                files_total: 0,
                bytes_done: 0,
                bytes_total: 0,
                archive_bytes: 0,
                error: None,
                created: SystemTime::now(),
                cancel_requested: false,
            }));
            build_archive(&root, &filter, &output, &job).unwrap();
            let bytes = fs::read(&output).unwrap();
            let entries = read_zip_entries(&bytes);
            let progress = job.lock().unwrap();
            assert_eq!(progress.stage, "ready");
            assert_eq!(progress.files_done, entries.len() as u64);
            assert_eq!(progress.error, None);
            let _ = fs::remove_dir_all(&out_dir);
            entries
        };
        let names = |entries: &[(String, Vec<u8>)]| -> Vec<String> {
            entries.iter().map(|(name, _)| name.clone()).collect()
        };

        let notes = build("notes", "", "");
        assert_eq!(names(&notes), vec!["Note.md", "Other.markdown"]);
        assert_eq!(
            notes
                .iter()
                .find(|(name, _)| name == "Note.md")
                .map(|(_, bytes)| bytes.as_slice()),
            Some(b"# Note\n".as_slice())
        );

        let media = names(&build("media", "", ""));
        assert!(!media.contains(&"Note.md".to_string()));
        assert!(media.contains(&"image.png".to_string()));
        assert!(media.contains(&"doc.pdf".to_string()));
        assert!(media.contains(&"secret.txt".to_string()));
        assert!(!media.iter().any(|name| name.starts_with(".obsidian")));

        let whole = names(&build("whole", "", ""));
        assert!(whole.iter().any(|name| name == ".obsidian/app.json"));
        assert!(whole
            .iter()
            .any(|name| name == "Folder/.Obsidian/nested.json"));
        assert!(whole.contains(&"Note.md".to_string()));
        assert!(whole.contains(&"secret.txt".to_string()));
        assert!(whole.contains(&".hidden/secret.txt".to_string()));

        let whole_no_obsidian = names(&build("whole-no-obsidian", "", ""));
        assert!(!whole_no_obsidian.iter().any(|name| name
            .to_ascii_lowercase()
            .split('/')
            .any(|part| part == ".obsidian")));
        assert!(whole_no_obsidian.contains(&"Note.md".to_string()));
        assert!(whole_no_obsidian.contains(&"secret.txt".to_string()));
        assert!(whole_no_obsidian.contains(&".hidden/secret.txt".to_string()));
        assert!(!whole_no_obsidian.contains(&"Folder/.Obsidian/nested.json".to_string()));
        for alias in [
            "whole-no-obsidian",
            "whole_without_obsidian",
            "whole-without-obsidian",
            "no-obsidian",
        ] {
            let filter = ArchiveFilter::from_request(alias, "", "").unwrap();
            assert_eq!(filter.mode.as_str(), "whole-no-obsidian");
        }

        let custom = names(&build("custom", "MD, .PNG", "png"));
        assert_eq!(custom, vec!["Note.md"]);
        let custom_exclude = names(&build("custom", "", "pdf"));
        assert!(!custom_exclude.contains(&"doc.pdf".to_string()));
        assert!(custom_exclude.contains(&"Note.md".to_string()));
        assert!(custom_exclude
            .iter()
            .any(|name| name == ".obsidian/app.json"));
        assert!(custom_exclude
            .iter()
            .any(|name| name == "Folder/.Obsidian/nested.json"));
        let custom_empty = names(&build("custom", "", ""));
        assert_eq!(custom_empty, whole);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn http_routes_serve_search_refresh_and_protect_editing_api() {
        let root = temp_vault("http");
        fs::write(root.join("Note.md"), "# Title\n\nneedle content\n").unwrap();
        fs::write(root.join("watch.mp4"), b"abcdef").unwrap();
        fs::write(root.join("script.py"), "print('hello')\n").unwrap();
        fs::write(root.join("blob.bin"), [0u8, 1, 2]).unwrap();
        let server = start_server_for_vault(&root, None, false, 0).unwrap();
        assert!(server.lan_url.is_none());
        let port: u16 = server
            .url
            .trim_start_matches("http://127.0.0.1:")
            .trim_end_matches('/')
            .parse()
            .unwrap();
        for _ in 0..200 {
            let (status, _, body) = http_request(port, "GET", "/revision", &[], "");
            if status == 200 && body.contains("\"ready\":true") {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }

        let (status, _, body) = http_request(port, "GET", "/", &[], "");
        assert_eq!(status, 200);
        assert!(body.contains("<!doctype html>"));
        let (status, _, body) = http_request(port, "GET", "/note/Note%2Emd", &[], "");
        assert_eq!(status, 200);
        assert!(body.contains("needle content"));
        let (status, _, body) = http_request(port, "GET", "/fragment/note/Note%2Emd", &[], "");
        assert_eq!(status, 200);
        assert!(body.contains("needle content"));
        assert!(!body.contains("<!doctype html>"));
        let (status, _, body) = http_request(port, "GET", "/fragment/nav", &[], "");
        assert_eq!(status, 200);
        assert!(body.contains("data-path=\"note.md\""));
        let (status, _, body) = http_request(port, "GET", "/search?q=needle", &[], "");
        assert_eq!(status, 200);
        assert!(body.contains("\"path\":\"Note.md\""));
        let (status, headers, raw_source) = http_request(port, "GET", "/raw/Note%2Emd", &[], "");
        assert_eq!(status, 200);
        assert!(raw_source.contains("needle content"));
        let etag = headers.get("etag").cloned().expect("raw note ETag");

        let (status, _, _) = http_request(
            port,
            "POST",
            "/api/note/Note%2Emd",
            &[("Content-Type", "text/plain")],
            "no token",
        );
        assert_eq!(status, 403);
        let (status, _, _) = http_request(port, "GET", "/api/quit", &[], "");
        assert_eq!(status, 405);
        let (status, _, _) = http_request(port, "POST", "/api/quit", &[], "");
        assert_eq!(status, 403);
        let (status, _, body) = http_request(
            port,
            "POST",
            "/api/note/Note%2Emd",
            &[
                ("X-VaultLite-Token", "test-token"),
                ("X-VaultLite-If-Match", etag.as_str()),
                ("Content-Type", "text/plain"),
            ],
            "# Title\n\nupdated content\n",
        );
        assert_eq!(status, 200, "save failed: {body}");
        assert!(fs::read_to_string(root.join("Note.md"))
            .unwrap()
            .contains("updated content"));
        let (status, _, body) = http_request(port, "GET", "/fragment/note/Note%2Emd", &[], "");
        assert_eq!(status, 200);
        assert!(body.contains("updated content"));
        let (status, _, _) = http_request(
            port,
            "POST",
            "/api/note/Note%2Emd",
            &[
                ("X-VaultLite-Token", "test-token"),
                ("X-VaultLite-If-Match", etag.as_str()),
            ],
            "stale edit",
        );
        assert_eq!(status, 409);
        assert!(fs::read_to_string(root.join("Note.md"))
            .unwrap()
            .contains("updated content"));

        let (status, _, _) = http_request(
            port,
            "POST",
            "/api/archive",
            &[("Content-Type", "application/json")],
            "{\"mode\":\"notes\"}",
        );
        assert_eq!(status, 403);
        let (status, _, body) = http_request(
            port,
            "POST",
            "/api/archive",
            &[
                ("X-VaultLite-Token", "test-token"),
                ("Content-Type", "application/json"),
            ],
            "{\"mode\":\"notes\"}",
        );
        assert_eq!(status, 200);
        let job = body
            .split("\"job\":\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("archive job id")
            .to_string();
        let status_body = format!("{{\"job\":\"{job}\"}}");
        let mut ready = false;
        for _ in 0..300 {
            let (status, _, body) = http_request(
                port,
                "POST",
                "/api/archive/status",
                &[
                    ("X-VaultLite-Token", "test-token"),
                    ("Content-Type", "application/json"),
                ],
                &status_body,
            );
            assert_eq!(status, 200);
            if body.contains("\"stage\":\"error\"") {
                panic!("archive failed: {body}");
            }
            if body.contains("\"stage\":\"ready\"") {
                ready = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(ready, "archive did not become ready");
        let (status, headers, body) = http_request(
            port,
            "POST",
            "/api/archive/download",
            &[
                ("X-VaultLite-Token", "test-token"),
                ("Content-Type", "application/json"),
            ],
            &status_body,
        );
        assert_eq!(status, 200);
        assert_eq!(
            headers.get("content-type").map(String::as_str),
            Some("application/zip")
        );
        assert!(body.starts_with("PK"));
        assert!(body.contains("Note.md"));
        let (status, _, _) = http_request(
            port,
            "POST",
            "/api/archive/status",
            &[
                ("X-VaultLite-Token", "test-token"),
                ("Content-Type", "application/json"),
            ],
            &status_body,
        );
        assert_eq!(status, 404);

        let (status, _, body) = http_request(port, "GET", "/file/blob%2Ebin", &[], "");
        assert_eq!(status, 200);
        assert!(body.contains("This file cannot be displayed in VaultLite"));
        assert!(body.contains("href=\"/download/blob%2Ebin\""));
        assert!(body.contains("href=\"/media/blob%2Ebin\""));
        let (status, _, body) = http_request(port, "GET", "/file/script%2Epy", &[], "");
        assert_eq!(status, 200);
        assert!(body.contains("data-code-view=\"true\" data-language=\"python\""));
        assert!(body.contains("print('hello')"));
        let (status, _, body) = http_request(port, "GET", "/file/watch%2Emp4", &[], "");
        assert_eq!(status, 200);
        assert!(body.contains("<video class=\"media-player\""));
        assert!(body.contains("src=\"/media/watch%2Emp4\""));
        let (status, headers, body) = http_request(port, "GET", "/media/watch%2Emp4", &[], "");
        assert_eq!(status, 200);
        assert_eq!(
            headers.get("content-type").map(String::as_str),
            Some("video/mp4")
        );
        assert_eq!(
            headers.get("accept-ranges").map(String::as_str),
            Some("bytes")
        );
        assert_eq!(body, "abcdef");
        let (status, headers, body) = http_request(
            port,
            "GET",
            "/media/watch%2Emp4",
            &[("Range", "bytes=1-3")],
            "",
        );
        assert_eq!(status, 206);
        assert_eq!(body, "bcd");
        assert_eq!(
            headers.get("content-range").map(String::as_str),
            Some("bytes 1-3/6")
        );
        let (status, headers, body) = http_request(port, "GET", "/download/script%2Epy", &[], "");
        assert_eq!(status, 200);
        assert!(headers
            .get("content-disposition")
            .unwrap()
            .starts_with("attachment;"));
        assert_eq!(body, "print('hello')\n");
        let (status, _, _) = http_request(
            port,
            "POST",
            "/api/commands",
            &[("Content-Type", "application/json")],
            "{\"bindings\":{\"open-search\":\"Ctrl+F\"}}",
        );
        assert_eq!(status, 403);
        let (status, _, body) = http_request(
            port,
            "POST",
            "/api/commands",
            &[
                ("X-VaultLite-Token", "test-token"),
                ("Content-Type", "application/json"),
            ],
            "{\"bindings\":{\"open-search\":\"F\"}}",
        );
        assert_eq!(status, 400);
        assert!(body.contains("Invalid shortcut"));
        let (status, _, _) = http_request(port, "GET", "/note/..%2F..%2Fetc%2Fpasswd", &[], "");
        assert_eq!(status, 404);
        let (status, _, _) = http_request(port, "GET", "/note/Missing%2Emd", &[], "");
        assert_eq!(status, 404);
        drop(server);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn terminal_qr_uses_half_blocks_with_quiet_zone() {
        let qr = qr_terminal_for("http://192.168.1.25:8080/").expect("terminal QR");
        let lines: Vec<&str> = qr.lines().collect();
        assert!(lines.len() > 10);
        let width = lines[0].chars().count();
        assert!(width > 20);
        assert!(lines.iter().all(|line| line.chars().count() == width));
        assert!(lines[0].chars().all(|character| character == ' '));
        assert!(lines[lines.len() - 1]
            .chars()
            .all(|character| character == ' '));
        for line in &lines {
            assert!(line.chars().take(4).all(|character| character == ' '));
            assert!(line.chars().rev().take(4).all(|character| character == ' '));
        }
        assert!(qr
            .chars()
            .any(|character| matches!(character, '█' | '▀' | '▄')));
        assert!(qr_svg_for("http://192.168.1.25:8080/").is_some());

        assert!(terminal_qr_error(true, false).is_some());
        assert!(terminal_qr_error(true, true).is_none());
        assert!(terminal_qr_error(false, false).is_none());
        assert!(should_print_terminal_qr(true, false, true));
        assert!(should_print_terminal_qr(true, true, false));
        assert!(!should_print_terminal_qr(true, false, false));
        assert!(!should_print_terminal_qr(false, true, true));
    }

    #[test]
    fn launcher_preferences_and_launcher_file_helpers_round_trip() {
        let dir = temp_vault("launcher-config");
        let path = dir.join("launcher.conf");
        ensure_launcher_config_file_at(&path).unwrap();
        assert!(path.exists());
        let defaults = LauncherPreferences::load_from(&path);
        assert!(defaults.last_vault.is_none());
        assert_eq!(defaults.last_homepage, "");

        fs::write(&path, "homepage=Keep.md\n").unwrap();
        ensure_launcher_config_file_at(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "homepage=Keep.md\n");

        let preferences = LauncherPreferences {
            last_vault: Some(dir.clone()),
            last_homepage: "Home.md".into(),
            recent_vaults: vec![dir.clone()],
            recent_homepages: vec!["Home.md".into()],
        };
        preferences.save_to(&path).unwrap();
        let loaded = LauncherPreferences::load_from(&path);
        assert_eq!(loaded.last_vault.as_deref(), Some(dir.as_path()));
        assert_eq!(loaded.last_homepage, "Home.md");
        assert_eq!(loaded.recent_vaults, vec![dir.clone()]);
        assert_eq!(loaded.recent_homepages, vec!["Home.md"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
