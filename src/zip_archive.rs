use flate2::read::DeflateDecoder;
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{crc32_update, is_obsidian_vault};

pub(crate) const MAX_ARCHIVE_ENTRIES: usize = 65_535;
pub(crate) const MAX_ARCHIVE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

const EOCD_SIGNATURE: u32 = 0x0605_4b50;
const ZIP64_EOCD_SIGNATURE: u32 = 0x0606_4b50;
const ZIP64_LOCATOR_SIGNATURE: u32 = 0x0706_4b50;
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50;
const LOCAL_SIGNATURE: u32 = 0x0403_4b50;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn active_temp_dirs() -> &'static Mutex<HashSet<PathBuf>> {
    static DIRS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    DIRS.get_or_init(|| Mutex::new(HashSet::new()))
}

pub(crate) fn cleanup_active_archive_temps() {
    let paths: Vec<PathBuf> = active_temp_dirs()
        .lock()
        .map(|mut dirs| dirs.drain().collect())
        .unwrap_or_default();
    for path in paths {
        let _ = fs::remove_dir_all(path);
    }
}

pub(crate) fn is_zip_archive_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ArchiveLayout {
    Root,
    SingleFolder(String),
    Plain,
}

pub(crate) struct ArchiveInfo {
    pub(crate) layout: ArchiveLayout,
    pub(crate) is_obsidian_vault: bool,
    #[cfg(test)]
    pub(crate) extract_parent: PathBuf,
    #[cfg(test)]
    pub(crate) extract_root: PathBuf,
}

pub(crate) struct PreparedVault {
    pub(crate) input: PathBuf,
    pub(crate) root: PathBuf,
    pub(crate) archive: Option<ArchiveInfo>,
    _temp: Option<TempArchiveDir>,
}

impl PreparedVault {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        let input = path
            .canonicalize()
            .map_err(|error| format!("Cannot open vault: {error}"))?;
        let metadata =
            fs::metadata(&input).map_err(|error| format!("Cannot open vault: {error}"))?;
        if metadata.is_dir() {
            return Ok(Self {
                root: input.clone(),
                input,
                archive: None,
                _temp: None,
            });
        }
        if !metadata.is_file() || !is_zip_archive_path(&input) {
            return Err("Vault path is not a directory or ZIP archive".into());
        }
        if metadata.len() > MAX_ARCHIVE_BYTES {
            return Err(format!(
                "Archive is too large (maximum {} GiB)",
                MAX_ARCHIVE_BYTES / (1024 * 1024 * 1024)
            ));
        }
        let entries = parse_zip(&input, metadata.len())
            .map_err(|error| format!("Cannot open archive {}: {error}", input.display()))?;
        let temp = TempArchiveDir::create()?;
        let extract_parent = temp.path().to_path_buf();
        let extract_root = extract_parent.join(archive_root_name(&input));
        create_private_dir(&extract_root)
            .map_err(|error| format!("Unable to create archive extraction folder: {error}"))?;
        extract_entries(&input, &entries, &extract_root, metadata.len())
            .map_err(|error| format!("Cannot extract archive {}: {error}", input.display()))?;
        if crate::shutdown_requested() {
            return Err("Archive extraction interrupted".into());
        }
        let extract_root = extract_root
            .canonicalize()
            .map_err(|error| format!("Unable to access extracted archive: {error}"))?;
        #[cfg(test)]
        let extract_parent = extract_parent.canonicalize().unwrap_or(extract_parent);
        let layout = detect_archive_layout(&extract_root);
        let root = match &layout {
            ArchiveLayout::SingleFolder(folder) => {
                let candidate = extract_root.join(folder);
                candidate
                    .canonicalize()
                    .map_err(|error| format!("Unable to open archive vault folder: {error}"))?
            }
            ArchiveLayout::Root | ArchiveLayout::Plain => extract_root.clone(),
        };
        let is_obsidian_vault = is_obsidian_vault(&root);
        Ok(Self {
            input,
            root,
            archive: Some(ArchiveInfo {
                layout,
                is_obsidian_vault,
                #[cfg(test)]
                extract_parent,
                #[cfg(test)]
                extract_root,
            }),
            _temp: Some(temp),
        })
    }

    pub(crate) fn is_archive(&self) -> bool {
        self.archive.is_some()
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn is_obsidian_vault(&self) -> bool {
        self.archive
            .as_ref()
            .map(|archive| archive.is_obsidian_vault)
            .unwrap_or_else(|| is_obsidian_vault(&self.root))
    }
}

struct TempArchiveDir {
    path: PathBuf,
}

impl TempArchiveDir {
    fn create() -> Result<Self, String> {
        let parent = std::env::temp_dir();
        for _ in 0..100 {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate = parent.join(format!(
                "vaultlite-archive-{}-{nanos:x}-{sequence:x}",
                std::process::id()
            ));
            match create_private_dir(&candidate) {
                Ok(()) => {
                    if let Ok(mut dirs) = active_temp_dirs().lock() {
                        dirs.insert(candidate.clone());
                    }
                    return Ok(Self { path: candidate });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(format!(
                        "Unable to create temporary archive folder: {error}"
                    ))
                }
            }
        }
        Err("Unable to create a unique temporary archive folder".into())
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempArchiveDir {
    fn drop(&mut self) {
        if let Ok(mut dirs) = active_temp_dirs().lock() {
            dirs.remove(&self.path);
        }
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    builder.create(path)
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir(path)
}

fn archive_root_name(archive_path: &Path) -> String {
    let raw = archive_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("vault");
    let cleaned: String = raw
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '"' | '|' | '?' | '*' | '<' | '>'
                )
            {
                '_'
            } else {
                character
            }
        })
        .collect();
    let cleaned = cleaned
        .trim_matches(|character: char| character == '.' || character.is_whitespace())
        .trim();
    if cleaned.is_empty() {
        "vault".into()
    } else {
        cleaned.chars().take(80).collect()
    }
}

fn detect_archive_layout(extract_root: &Path) -> ArchiveLayout {
    if extract_root.join(".obsidian").is_dir() {
        return ArchiveLayout::Root;
    }
    let Ok(entries) = fs::read_dir(extract_root) else {
        return ArchiveLayout::Plain;
    };
    let mut folders = Vec::new();
    let mut has_other_entries = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(name.as_ref(), "__MACOSX" | ".DS_Store") {
            continue;
        }
        match entry.file_type() {
            Ok(file_type) if file_type.is_dir() => folders.push(entry.path()),
            _ => has_other_entries = true,
        }
    }
    if !has_other_entries && folders.len() == 1 {
        let candidate = &folders[0];
        if candidate.join(".obsidian").is_dir() {
            let folder = candidate
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            return ArchiveLayout::SingleFolder(folder);
        }
    }
    ArchiveLayout::Plain
}

struct ZipEntry {
    name: String,
    relative: PathBuf,
    is_dir: bool,
    method: u16,
    crc: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    local_offset: u64,
}

fn le_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn le_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(offset..offset + 8)?.try_into().ok()?,
    ))
}

fn read_exact_at(
    file: &mut File,
    offset: u64,
    buffer: &mut [u8],
    archive_len: u64,
) -> Result<(), String> {
    let end = offset
        .checked_add(buffer.len() as u64)
        .ok_or_else(|| "ZIP offset overflow".to_string())?;
    if end > archive_len {
        return Err("Truncated ZIP archive".into());
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| format!("Unable to read ZIP archive: {error}"))?;
    file.read_exact(buffer)
        .map_err(|_| "Truncated ZIP archive".to_string())
}

struct ZipDirectory {
    entry_count: u64,
    central_size: u64,
    central_offset: u64,
}

fn parse_zip_directory(file: &mut File, archive_len: u64) -> Result<ZipDirectory, String> {
    if archive_len < 22 {
        return Err("File is not a valid ZIP archive".into());
    }
    let tail_len = archive_len.min(22 + u16::MAX as u64) as usize;
    let tail_start = archive_len - tail_len as u64;
    let mut tail = vec![0u8; tail_len];
    read_exact_at(file, tail_start, &mut tail, archive_len)?;
    let mut eocd_index = None;
    if tail.len() >= 22 {
        for index in (0..=tail.len() - 22).rev() {
            if tail[index..index + 4] == EOCD_SIGNATURE.to_le_bytes() {
                let comment_len = le_u16(&tail, index + 20).unwrap_or(0) as usize;
                if index + 22 + comment_len == tail.len() {
                    eocd_index = Some(index);
                    break;
                }
            }
        }
    }
    let eocd_index = eocd_index.ok_or_else(|| "File is not a valid ZIP archive".to_string())?;
    let eocd = &tail[eocd_index..];
    let eocd_abs = tail_start + eocd_index as u64;
    let disk = le_u16(eocd, 4).unwrap_or(0);
    let central_disk = le_u16(eocd, 6).unwrap_or(0);
    let entries_on_disk = le_u16(eocd, 8).unwrap_or(0);
    let entry_count_32 = le_u16(eocd, 10).unwrap_or(0);
    let central_size_32 = le_u32(eocd, 12).unwrap_or(0);
    let central_offset_32 = le_u32(eocd, 16).unwrap_or(0);
    let needs_zip64 = entries_on_disk == u16::MAX
        || entry_count_32 == u16::MAX
        || central_size_32 == u32::MAX
        || central_offset_32 == u32::MAX
        || disk == u16::MAX
        || central_disk == u16::MAX;
    if needs_zip64 {
        let locator_offset = eocd_abs
            .checked_sub(20)
            .ok_or_else(|| "Invalid ZIP64 end record".to_string())?;
        let mut locator = [0u8; 20];
        read_exact_at(file, locator_offset, &mut locator, archive_len)?;
        if le_u32(&locator, 0) != Some(ZIP64_LOCATOR_SIGNATURE) {
            return Err("Invalid ZIP64 locator".into());
        }
        if le_u32(&locator, 4) != Some(0) || le_u32(&locator, 16) != Some(1) {
            return Err("Multi-volume ZIP archives are not supported".into());
        }
        let zip64_offset = le_u64(&locator, 8).unwrap_or(u64::MAX);
        if zip64_offset >= locator_offset {
            return Err("Invalid ZIP64 end record offset".into());
        }
        let mut record = [0u8; 56];
        read_exact_at(file, zip64_offset, &mut record, archive_len)?;
        if le_u32(&record, 0) != Some(ZIP64_EOCD_SIGNATURE) {
            return Err("Invalid ZIP64 end record".into());
        }
        if le_u64(&record, 4).unwrap_or(0) < 44 {
            return Err("Invalid ZIP64 end record size".into());
        }
        if le_u32(&record, 16) != Some(0) || le_u32(&record, 20) != Some(0) {
            return Err("Multi-volume ZIP archives are not supported".into());
        }
        let entries_disk = le_u64(&record, 24).unwrap_or(u64::MAX);
        let entries_total = le_u64(&record, 32).unwrap_or(u64::MAX);
        if entries_disk != entries_total {
            return Err("Multi-volume ZIP archives are not supported".into());
        }
        return Ok(ZipDirectory {
            entry_count: entries_total,
            central_size: le_u64(&record, 40).unwrap_or(0),
            central_offset: le_u64(&record, 48).unwrap_or(0),
        });
    }
    if disk != 0 || central_disk != 0 || entries_on_disk != entry_count_32 {
        return Err("Multi-volume ZIP archives are not supported".into());
    }
    Ok(ZipDirectory {
        entry_count: entry_count_32 as u64,
        central_size: central_size_32 as u64,
        central_offset: central_offset_32 as u64,
    })
}

fn parse_zip(path: &Path, archive_len: u64) -> Result<Vec<ZipEntry>, String> {
    let mut file =
        File::open(path).map_err(|error| format!("Unable to open ZIP archive: {error}"))?;
    let directory = parse_zip_directory(&mut file, archive_len)?;
    if directory.entry_count > MAX_ARCHIVE_ENTRIES as u64 {
        return Err(format!(
            "Archive contains too many entries (maximum {MAX_ARCHIVE_ENTRIES})"
        ));
    }
    let central_end = directory
        .central_offset
        .checked_add(directory.central_size)
        .filter(|&end| end <= archive_len)
        .ok_or_else(|| "Invalid ZIP central directory".to_string())?;
    let mut reader = BufReader::new(file);
    reader
        .seek(SeekFrom::Start(directory.central_offset))
        .map_err(|error| format!("Unable to seek ZIP central directory: {error}"))?;
    let mut position = directory.central_offset;
    let mut entries = Vec::with_capacity(directory.entry_count as usize);
    let mut seen = HashSet::new();
    let mut total_uncompressed = 0u64;
    for _ in 0..directory.entry_count {
        if crate::shutdown_requested() {
            return Err("Archive extraction interrupted".into());
        }
        if position
            .checked_add(46)
            .filter(|&end| end <= central_end)
            .is_none()
        {
            return Err("Truncated ZIP central directory".into());
        }
        let mut header = [0u8; 46];
        reader
            .read_exact(&mut header)
            .map_err(|_| "Truncated ZIP central directory".to_string())?;
        if le_u32(&header, 0) != Some(CENTRAL_SIGNATURE) {
            return Err("Invalid ZIP central directory entry".into());
        }
        let flags = le_u16(&header, 8).unwrap_or(0);
        if flags & 0x0001 != 0 || flags & 0x0040 != 0 {
            return Err("Encrypted ZIP archives are not supported".into());
        }
        let method = le_u16(&header, 10).unwrap_or(0);
        let crc = le_u32(&header, 16).unwrap_or(0);
        let compressed_32 = le_u32(&header, 20).unwrap_or(0);
        let uncompressed_32 = le_u32(&header, 24).unwrap_or(0);
        let name_len = le_u16(&header, 28).unwrap_or(0) as usize;
        let extra_len = le_u16(&header, 30).unwrap_or(0) as usize;
        let comment_len = le_u16(&header, 32).unwrap_or(0) as usize;
        let disk_start_16 = le_u16(&header, 34).unwrap_or(0);
        let external_attrs = le_u32(&header, 38).unwrap_or(0);
        let local_offset_32 = le_u32(&header, 42).unwrap_or(0);
        let record_len = 46u64
            .checked_add(name_len as u64)
            .and_then(|value| value.checked_add(extra_len as u64))
            .and_then(|value| value.checked_add(comment_len as u64))
            .ok_or_else(|| "Invalid ZIP central directory entry".to_string())?;
        let next_position = position
            .checked_add(record_len)
            .filter(|&end| end <= central_end)
            .ok_or_else(|| "Truncated ZIP central directory".to_string())?;
        let mut name_bytes = vec![0u8; name_len];
        reader
            .read_exact(&mut name_bytes)
            .map_err(|_| "Truncated ZIP central directory".to_string())?;
        let mut extra = vec![0u8; extra_len];
        reader
            .read_exact(&mut extra)
            .map_err(|_| "Truncated ZIP central directory".to_string())?;
        let mut comment = vec![0u8; comment_len];
        reader
            .read_exact(&mut comment)
            .map_err(|_| "Truncated ZIP central directory".to_string())?;
        position = next_position;
        let name = decode_zip_name(&name_bytes, flags & 0x0800 != 0)?;
        let (uncompressed_size, compressed_size, local_offset, disk_start) = resolve_zip64(
            &extra,
            uncompressed_32,
            compressed_32,
            local_offset_32,
            disk_start_16,
            &name,
        )?;
        if disk_start != 0 {
            return Err("Multi-volume ZIP archives are not supported".into());
        }
        let unix_mode = ((external_attrs >> 16) & 0xFFFF) as u16;
        let file_type = unix_mode & 0o170000;
        if file_type == 0o120000 {
            return Err(format!("Archive contains a symlink entry: {name}"));
        }
        if !matches!(file_type, 0 | 0o040000 | 0o100000) {
            return Err(format!("Unsupported ZIP entry type: {name}"));
        }
        let trailing_separator = name.ends_with('/') || name.ends_with('\\');
        let is_dir = trailing_separator || (external_attrs & 0x10 != 0) || file_type == 0o040000;
        if is_dir && !trailing_separator && file_type == 0o100000 {
            return Err(format!("Invalid ZIP directory entry: {name}"));
        }
        if method != 0 && method != 8 {
            return Err(format!(
                "Unsupported ZIP compression method {method} for {name}"
            ));
        }
        if is_dir && (compressed_size != 0 || uncompressed_size != 0) {
            return Err(format!("ZIP directory entry contains data: {name}"));
        }
        if !is_dir {
            total_uncompressed = total_uncompressed
                .checked_add(uncompressed_size)
                .filter(|&total| total <= MAX_ARCHIVE_BYTES)
                .ok_or_else(|| {
                    format!(
                        "Archive expands beyond the {} GiB extraction limit",
                        MAX_ARCHIVE_BYTES / (1024 * 1024 * 1024)
                    )
                })?;
        }
        let Some(relative) = normalize_zip_entry_name(&name)? else {
            if is_dir {
                continue;
            }
            return Err("Archive contains an entry with an empty name".into());
        };
        let key = relative_key(&relative);
        if !seen.insert(key) {
            return Err(format!("Archive contains a duplicate entry: {name}"));
        }
        let _ = comment;
        entries.push(ZipEntry {
            name,
            relative,
            is_dir,
            method,
            crc,
            compressed_size,
            uncompressed_size,
            local_offset,
        });
    }
    let file_keys: HashSet<String> = entries
        .iter()
        .filter(|entry| !entry.is_dir)
        .map(|entry| relative_key(&entry.relative))
        .collect();
    for entry in &entries {
        let key = relative_key(&entry.relative);
        let components: Vec<&str> = key.split('/').collect();
        let mut prefix = String::new();
        for component in components.iter().take(components.len().saturating_sub(1)) {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(component);
            if file_keys.contains(&prefix) {
                return Err(format!(
                    "Archive entry conflicts with a file: {}",
                    entry.name
                ));
            }
        }
    }
    Ok(entries)
}

fn resolve_zip64(
    extra: &[u8],
    uncompressed_32: u32,
    compressed_32: u32,
    local_offset_32: u32,
    disk_start_16: u16,
    name: &str,
) -> Result<(u64, u64, u64, u32), String> {
    let needs_uncompressed = uncompressed_32 == u32::MAX;
    let needs_compressed = compressed_32 == u32::MAX;
    let needs_offset = local_offset_32 == u32::MAX;
    let needs_disk = disk_start_16 == u16::MAX;
    if !needs_uncompressed && !needs_compressed && !needs_offset && !needs_disk {
        return Ok((
            uncompressed_32 as u64,
            compressed_32 as u64,
            local_offset_32 as u64,
            disk_start_16 as u32,
        ));
    }
    let mut position = 0usize;
    let mut zip64_data = None;
    while position + 4 <= extra.len() {
        let id = le_u16(extra, position).unwrap_or(0);
        let size = le_u16(extra, position + 2).unwrap_or(0) as usize;
        position += 4;
        let Some(end) = position.checked_add(size).filter(|&end| end <= extra.len()) else {
            return Err(format!("Truncated ZIP extra field for {name}"));
        };
        if id == 0x0001 {
            zip64_data = Some(&extra[position..end]);
        }
        position = end;
    }
    let mut data = zip64_data.ok_or_else(|| format!("Missing ZIP64 extra field for {name}"))?;
    let uncompressed = if needs_uncompressed {
        take_u64(&mut data).ok_or_else(|| format!("Truncated ZIP64 extra field for {name}"))?
    } else {
        uncompressed_32 as u64
    };
    let compressed = if needs_compressed {
        take_u64(&mut data).ok_or_else(|| format!("Truncated ZIP64 extra field for {name}"))?
    } else {
        compressed_32 as u64
    };
    let offset = if needs_offset {
        take_u64(&mut data).ok_or_else(|| format!("Truncated ZIP64 extra field for {name}"))?
    } else {
        local_offset_32 as u64
    };
    let disk = if needs_disk {
        take_u32(&mut data).ok_or_else(|| format!("Truncated ZIP64 extra field for {name}"))?
    } else {
        disk_start_16 as u32
    };
    Ok((uncompressed, compressed, offset, disk))
}

fn take_u32(data: &mut &[u8]) -> Option<u32> {
    let value = le_u32(data, 0)?;
    *data = &data[4..];
    Some(value)
}

fn take_u64(data: &mut &[u8]) -> Option<u64> {
    let value = le_u64(data, 0)?;
    *data = &data[8..];
    Some(value)
}

fn decode_zip_name(bytes: &[u8], utf8: bool) -> Result<String, String> {
    if utf8 {
        return String::from_utf8(bytes.to_vec())
            .map_err(|_| "ZIP entry name is not valid UTF-8".to_string());
    }
    if let Ok(name) = std::str::from_utf8(bytes) {
        return Ok(name.to_string());
    }
    Ok(cp437_name(bytes))
}

fn cp437_name(bytes: &[u8]) -> String {
    const HIGH: [char; 128] = [
        'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ',
        'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú',
        'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡',
        '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟',
        '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘',
        '┌', '█', '▄', '▌', '▐', '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ',
        '∞', 'φ', 'ε', '∩', '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²',
        '■', '\u{00a0}',
    ];
    bytes
        .iter()
        .map(|&byte| {
            if byte < 0x80 {
                byte as char
            } else {
                HIGH[(byte - 0x80) as usize]
            }
        })
        .collect()
}

fn normalize_zip_entry_name(raw: &str) -> Result<Option<PathBuf>, String> {
    if raw.contains('\0') {
        return Err("Archive entry name contains a NUL byte".into());
    }
    let replaced = raw.replace('\\', "/");
    if replaced.starts_with('/') {
        return Err(format!("Archive entry uses an absolute path: {raw}"));
    }
    let mut relative = PathBuf::new();
    let mut count = 0usize;
    for component in replaced.split('/') {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".." {
            return Err(format!(
                "Archive entry escapes the extraction folder: {raw}"
            ));
        }
        validate_zip_component(component, raw)?;
        relative.push(component);
        count += 1;
    }
    if count == 0 {
        Ok(None)
    } else {
        Ok(Some(relative))
    }
}

fn validate_zip_component(component: &str, raw: &str) -> Result<(), String> {
    if component.len() > 255 {
        return Err(format!("Archive entry name is too long: {raw}"));
    }
    if component.chars().any(|character| {
        character.is_control()
            || matches!(
                character,
                '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*'
            )
    }) {
        return Err(format!("Archive entry has an invalid name: {raw}"));
    }
    if component.ends_with(' ') || component.ends_with('.') {
        return Err(format!("Archive entry has an invalid name: {raw}"));
    }
    if is_windows_reserved_name(component) {
        return Err(format!("Archive entry has a reserved name: {raw}"));
    }
    Ok(())
}

fn is_windows_reserved_name(component: &str) -> bool {
    let base = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches([' ', '.'])
        .to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && matches!(base.as_bytes()[3], b'1'..=b'9'))
}

fn relative_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn extract_entries(
    archive_path: &Path,
    entries: &[ZipEntry],
    destination: &Path,
    archive_len: u64,
) -> Result<(), String> {
    let mut source =
        File::open(archive_path).map_err(|error| format!("Unable to read archive: {error}"))?;
    let mut total_written = 0u64;
    for entry in entries {
        if crate::shutdown_requested() {
            return Err("Archive extraction interrupted".into());
        }
        let target = destination.join(&entry.relative);
        if !target.starts_with(destination) {
            return Err(format!(
                "Archive entry escapes the extraction folder: {}",
                entry.name
            ));
        }
        if entry.is_dir {
            ensure_directory_chain(destination, &target)?;
            continue;
        }
        let parent = target
            .parent()
            .ok_or_else(|| format!("Invalid archive entry path: {}", entry.name))?;
        ensure_directory_chain(destination, parent)?;
        let data_start = local_data_offset(&mut source, entry, archive_len)?;
        source
            .seek(SeekFrom::Start(data_start))
            .map_err(|error| format!("Unable to seek archive entry {}: {error}", entry.name))?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|error| format!("Unable to create archived file {}: {error}", entry.name))?;
        let (written, crc) = match entry.method {
            0 => {
                if entry.compressed_size != entry.uncompressed_size {
                    return Err(format!(
                        "Stored archive entry has mismatched sizes: {}",
                        entry.name
                    ));
                }
                let reader = (&mut source).take(entry.compressed_size);
                copy_entry_data(reader, &mut output, entry.uncompressed_size, &entry.name)?
            }
            8 => {
                let reader = DeflateDecoder::new((&mut source).take(entry.compressed_size));
                copy_entry_data(reader, &mut output, entry.uncompressed_size, &entry.name)?
            }
            method => {
                return Err(format!(
                    "Unsupported ZIP compression method {method} for {}",
                    entry.name
                ))
            }
        };
        output
            .flush()
            .map_err(|error| format!("Unable to write archive entry {}: {error}", entry.name))?;
        if written != entry.uncompressed_size {
            return Err(format!("Truncated ZIP entry: {}", entry.name));
        }
        if crc != entry.crc {
            return Err(format!("CRC mismatch for archive entry: {}", entry.name));
        }
        total_written = total_written
            .checked_add(written)
            .filter(|&total| total <= MAX_ARCHIVE_BYTES)
            .ok_or_else(|| "Archive expands beyond the 4 GiB extraction limit".to_string())?;
    }
    Ok(())
}

fn ensure_directory_chain(destination: &Path, target: &Path) -> Result<(), String> {
    let relative = target
        .strip_prefix(destination)
        .map_err(|_| "Archive entry escapes the extraction folder".to_string())?;
    let mut current = destination.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err("Invalid archive extraction path".into());
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() || !metadata.is_dir() {
                    return Err(format!(
                        "Archive path conflicts with an existing item: {}",
                        current.display()
                    ));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&current)
                    .map_err(|error| format!("Unable to create archive folder: {error}"))?;
            }
            Err(error) => {
                return Err(format!("Unable to inspect extraction folder: {error}"));
            }
        }
    }
    Ok(())
}

fn local_data_offset(source: &mut File, entry: &ZipEntry, archive_len: u64) -> Result<u64, String> {
    let mut header = [0u8; 30];
    read_exact_at(source, entry.local_offset, &mut header, archive_len)
        .map_err(|_| format!("Invalid local ZIP header for {}", entry.name))?;
    if le_u32(&header, 0) != Some(LOCAL_SIGNATURE) {
        return Err(format!("Invalid local ZIP header for {}", entry.name));
    }
    let flags = le_u16(&header, 6).unwrap_or(0);
    if flags & 0x0001 != 0 || flags & 0x0040 != 0 {
        return Err("Encrypted ZIP archives are not supported".into());
    }
    if le_u16(&header, 8).unwrap_or(0) != entry.method {
        return Err(format!(
            "ZIP compression method mismatch for {}",
            entry.name
        ));
    }
    let name_len = le_u16(&header, 26).unwrap_or(0) as u64;
    let extra_len = le_u16(&header, 28).unwrap_or(0) as u64;
    let data_start = entry
        .local_offset
        .checked_add(30)
        .and_then(|value| value.checked_add(name_len))
        .and_then(|value| value.checked_add(extra_len))
        .ok_or_else(|| "ZIP offset overflow".to_string())?;
    let data_end = data_start
        .checked_add(entry.compressed_size)
        .ok_or_else(|| "ZIP offset overflow".to_string())?;
    if data_end > archive_len {
        return Err(format!("Truncated ZIP data for {}", entry.name));
    }
    Ok(data_start)
}

fn copy_entry_data<R: Read>(
    mut reader: R,
    output: &mut File,
    expected: u64,
    name: &str,
) -> Result<(u64, u32), String> {
    let mut buffer = [0u8; 64 * 1024];
    let mut written = 0u64;
    let mut crc = 0u32;
    loop {
        if crate::shutdown_requested() {
            return Err("Archive extraction interrupted".into());
        }
        let count = reader
            .read(&mut buffer)
            .map_err(|error| format!("Unable to decompress {name}: {error}"))?;
        if count == 0 {
            break;
        }
        let next = written
            .checked_add(count as u64)
            .ok_or_else(|| format!("Archive entry is too large: {name}"))?;
        if next > expected {
            return Err(format!(
                "Archive entry expands beyond its declared size: {name}"
            ));
        }
        crc = crc32_update(crc, &buffer[..count]);
        output
            .write_all(&buffer[..count])
            .map_err(|error| format!("Unable to write archive entry {name}: {error}"))?;
        written = next;
    }
    Ok((written, crc))
}
