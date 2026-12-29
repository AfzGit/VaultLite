use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

/// Commands that the web UI can perform. The identifiers are shared with
/// `assets/app.js`; the defaults are written to `commands.conf` on first run.
pub const DEFAULT_BINDINGS: &[(&str, &str)] = &[
    ("open-command-palette", "Ctrl+P"),
    ("open-quick-switcher", "Ctrl+O"),
    ("open-search", "Ctrl+Shift+F"),
    ("open-text-search", ""),
    ("show-tags", ""),
    ("toggle-left-sidebar", "Alt+Z"),
    ("toggle-right-sidebar", "Alt+X"),
    ("toggle-toc-level-one", ""),
    ("toggle-theme", "Alt+T"),
    ("collapse-folders", "Alt+C"),
    ("expand-folders", "Alt+Shift+C"),
    ("font-increase", "Alt+="),
    ("font-decrease", "Alt+-"),
    ("reset-font-size", "Alt+0"),
    ("toggle-left-wrap", "Alt+W"),
    ("toggle-right-wrap", "Alt+Shift+W"),
    ("choose-palette", "Alt+P"),
    ("go-home", "Alt+H"),
    ("open-graph", "Ctrl+G"),
    ("toggle-local-graph", "Alt+Shift+G"),
    ("toggle-edit-mode", "Ctrl+E"),
    // Obsidian-compatible defaults for matching commands.
    ("open-settings", "Ctrl+,"),
    ("create-note", "Ctrl+N"),
    ("rename-current", "F2"),
    // These commands are available from the palette and have no default
    // shortcut, so they cannot be triggered accidentally.
    ("toggle-justify", ""),
    ("copy-note", ""),
    ("print-note", ""),
    ("open-in-obsidian", ""),
    ("archive-vault", ""),
    ("archive-selected", ""),
    ("download-current", ""),
    ("edit-shortcuts", ""),
    ("toggle-android-launcher", ""),
    ("show-qr", ""),
    ("show-download-qr", ""),
    ("create-folder", ""),
    ("move-current", ""),
    ("delete-current", ""),
    ("exit-app", ""),
    ("open-config-folder", ""),
];

const COMMANDS_FILE: &str = "commands.conf";

/// Returns the platform configuration directory used by VaultLite.
pub fn config_dir() -> PathBuf {
    if let Some(override_dir) = env::var_os("VAULTLITE_CONFIG_DIR") {
        return PathBuf::from(override_dir);
    }
    #[cfg(target_os = "windows")]
    let base = env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    #[cfg(target_os = "macos")]
    let base = env::var_os("HOME")
        .map(PathBuf::from)
        .map(|path| path.join("Library").join("Application Support"))
        .unwrap_or_else(env::temp_dir);
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|path| PathBuf::from(path).join(".config")))
        .unwrap_or_else(env::temp_dir);
    base.join("vaultlite")
}

/// Path to the user-editable keyboard shortcut configuration file.
pub fn commands_path() -> PathBuf {
    env::var_os("VAULTLITE_COMMANDS_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| config_dir().join(COMMANDS_FILE))
}

fn is_reserved_quick_switcher_shortcut(shortcut: &str) -> bool {
    shortcut.eq_ignore_ascii_case("Ctrl+O")
}

/// User-editable command bindings, loaded once per server start.
#[derive(Clone, Debug)]
pub struct UiConfig {
    bindings: BTreeMap<String, String>,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            bindings: DEFAULT_BINDINGS
                .iter()
                .map(|(id, keys)| ((*id).to_string(), (*keys).to_string()))
                .collect(),
        }
    }
}

impl UiConfig {
    /// Ensure `commands.conf` exists, writing the documented default template
    /// when it is missing. Returns the path to the file.
    pub fn ensure_file() -> std::io::Result<PathBuf> {
        let path = commands_path();
        write_template_if_missing(&path)?;
        Ok(path)
    }

    /// Load `commands.conf`, creating a documented template when it is missing.
    pub fn load() -> Self {
        let path = commands_path();
        let _ = write_template_if_missing(&path);
        match fs::read_to_string(&path) {
            Ok(text) => Self::from_text(&text),
            Err(_) => Self::default(),
        }
    }

    fn from_text(text: &str) -> Self {
        let mut config = Self::default();
        let mut in_commands = true;
        for (index, raw_line) in text.lines().enumerate() {
            let line = raw_line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') {
                let section = line
                    .trim_matches(|character| character == '[' || character == ']')
                    .trim();
                in_commands = section.is_empty() || section.eq_ignore_ascii_case("commands");
                continue;
            }
            if !in_commands {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                eprintln!(
                    "commands.conf: expected `command = shortcut` on line {}",
                    index + 1
                );
                continue;
            };
            let id = key
                .trim()
                .strip_prefix("command.")
                .unwrap_or(key.trim())
                .to_ascii_lowercase();
            if !DEFAULT_BINDINGS.iter().any(|(known, _)| *known == id) {
                eprintln!(
                    "commands.conf: unknown command `{id}` on line {}",
                    index + 1
                );
                continue;
            }
            let value = value.trim();
            let value = if value.len() >= 2
                && ((value.starts_with('"') && value.ends_with('"'))
                    || (value.starts_with('\'') && value.ends_with('\'')))
            {
                &value[1..value.len() - 1]
            } else {
                value
            };
            if is_disabled(value) {
                config.bindings.insert(id, String::new());
                continue;
            }
            match normalized_shortcut(value) {
                Some(shortcut) => {
                    if id != "open-quick-switcher"
                        && is_reserved_quick_switcher_shortcut(&shortcut)
                    {
                        eprintln!(
                            "commands.conf: Ctrl+O is reserved for `open-quick-switcher`; ignoring `{id}` on line {} and keeping its previous binding",
                            index + 1
                        );
                        continue;
                    }
                    config.bindings.insert(id, shortcut);
                }
                None => eprintln!(
                    "commands.conf: invalid shortcut `{value}` for `{id}` on line {}; keeping the default",
                    index + 1
                ),
            }
        }
        config
    }

    /// Validate a complete map of command bindings from the shortcut editor.
    /// Missing commands keep their defaults; unknown IDs or invalid chords are
    /// rejected before the config file is written.
    pub fn validate_bindings(
        raw: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, String> {
        let mut bindings: BTreeMap<String, String> = DEFAULT_BINDINGS
            .iter()
            .map(|(id, keys)| ((*id).to_string(), (*keys).to_string()))
            .collect();
        for id in raw.keys() {
            if !DEFAULT_BINDINGS.iter().any(|(known, _)| *known == id) {
                return Err(format!("Unknown command: {id}"));
            }
        }
        for (id, value) in raw {
            match normalized_shortcut(value) {
                Some(shortcut) => {
                    if id != "open-quick-switcher" && is_reserved_quick_switcher_shortcut(&shortcut)
                    {
                        return Err(format!(
                            "Shortcut Ctrl+O is reserved for open-quick-switcher and cannot be assigned to {id}."
                        ));
                    }
                    bindings.insert(id.clone(), shortcut);
                }
                None => return Err(format!("Invalid shortcut for {id}: {value}")),
            }
        }
        let mut assigned: BTreeMap<String, String> = BTreeMap::new();
        for (id, shortcut) in &bindings {
            if shortcut.is_empty() {
                continue;
            }
            let key = shortcut.to_ascii_lowercase();
            if let Some(existing) = assigned.insert(key, id.clone()) {
                return Err(format!(
                    "Shortcut {} is already assigned to {} (conflicts with {}).",
                    shortcut, existing, id
                ));
            }
        }
        Ok(bindings)
    }

    pub fn from_bindings(bindings: BTreeMap<String, String>) -> Self {
        Self { bindings }
    }

    /// JSON consumed by the browser module. Values are re-escaped even though
    /// this module validates the structure, so manually edited files stay safe.
    #[cfg(test)]
    pub fn to_json(&self) -> String {
        self.to_json_with("", "")
    }

    /// Runtime configuration contains the shortcut bindings plus the vault
    /// name used by Obsidian URIs and the per-session token required by
    /// state-changing local endpoints.
    #[cfg(test)]
    pub fn to_json_with(&self, vault_name: &str, token: &str) -> String {
        self.to_json_with_options(vault_name, token, false)
    }

    #[cfg(test)]
    pub fn to_json_with_options(&self, vault_name: &str, token: &str, read_only: bool) -> String {
        self.to_json_with_options_full(vault_name, token, read_only, false)
    }

    pub fn to_json_with_options_full(
        &self,
        vault_name: &str,
        token: &str,
        read_only: bool,
        allow_remote_write: bool,
    ) -> String {
        let mut output = String::from("{\"vaultName\":\"");
        output.push_str(&json_escape(vault_name));
        output.push_str("\",\"token\":\"");
        output.push_str(&json_escape(token));
        output.push_str("\",\"readOnly\":");
        output.push_str(if read_only { "true" } else { "false" });
        output.push_str(",\"allowRemoteWrite\":");
        output.push_str(if allow_remote_write { "true" } else { "false" });
        output.push_str(",\"bindings\":{");
        for (index, (id, shortcut)) in self.bindings.iter().enumerate() {
            if index > 0 {
                output.push(',');
            }
            output.push('"');
            output.push_str(&json_escape(id));
            output.push_str("\":\"");
            output.push_str(&json_escape(shortcut));
            output.push('"');
        }
        output.push_str("}}");
        output
    }
}

fn is_disabled(value: &str) -> bool {
    value.is_empty()
        || value.eq_ignore_ascii_case("off")
        || value.eq_ignore_ascii_case("none")
        || value.eq_ignore_ascii_case("disabled")
}

/// Accept the modifier names users expect and reject typos early. `=` is used
/// for the plus key because `+` is the chord separator.
fn canonical_shortcut_key(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().any(char::is_control) || raw.chars().any(char::is_whitespace) {
        return None;
    }
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() == 1 {
        let character = chars[0];
        return Some(if character.is_ascii_lowercase() {
            character.to_ascii_uppercase().to_string()
        } else {
            character.to_string()
        });
    }
    let lower = raw.to_ascii_lowercase();
    let named = match lower.as_str() {
        "space" => "Space",
        "enter" => "Enter",
        "escape" | "esc" => "Escape",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "insert" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "arrowleft" => "ArrowLeft",
        "arrowright" => "ArrowRight",
        "arrowup" => "ArrowUp",
        "arrowdown" => "ArrowDown",
        _ => {
            if let Some(number) = lower.strip_prefix('f') {
                let value = number.parse::<u8>().ok()?;
                if (1..=24).contains(&value) {
                    return Some(format!("F{}", value));
                }
            }
            return None;
        }
    };
    Some(named.to_string())
}

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('F')
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|number| (1..=24).contains(&number))
}

fn normalized_shortcut(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if is_disabled(raw) {
        return Some(String::new());
    }
    let parts = raw.split('+').map(str::trim).collect::<Vec<_>>();
    if parts.is_empty() {
        return None;
    }
    let key = canonical_shortcut_key(parts[parts.len() - 1])?;
    if parts.len() == 1 {
        return is_function_key(&key).then_some(key);
    }
    let mut modifiers = [false; 4];
    for modifier in &parts[..parts.len() - 1] {
        let slot = match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => 0,
            "alt" | "option" => 1,
            "shift" => 2,
            "meta" | "cmd" | "command" | "super" => 3,
            _ => return None,
        };
        if modifiers[slot] {
            return None;
        }
        modifiers[slot] = true;
    }
    let names = ["Ctrl", "Alt", "Shift", "Meta"];
    let mut output = Vec::new();
    for (index, name) in names.iter().enumerate() {
        if modifiers[index] {
            output.push(*name);
        }
    }
    if output.is_empty() {
        return None;
    }
    Some(format!("{}+{}", output.join("+"), key))
}

pub(crate) fn json_escape(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '<' => output.push_str("\\u003c"),
            '>' => output.push_str("\\u003e"),
            '&' => output.push_str("\\u0026"),
            character if character.is_control() => {
                output.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => output.push(character),
        }
    }
    output
}

fn render_template(bindings: &BTreeMap<String, String>) -> String {
    let mut output = String::from(
        "# VaultLite keyboard shortcuts\n\
         #\n\
         # Edit this file and restart VaultLite, or use the Edit keyboard shortcuts\n\
         # command in the app to apply changes immediately.\n\
         # Format: command-id = modifiers+key (or a function key such as F2)\n\
         # Modifiers: Ctrl, Alt, Shift, Meta. Use `=` for the plus key.\n\
         # Set a command to `off` to disable its shortcut.\n\
         #\n\
         # Available commands:\n",
    );
    let mut line = String::from("#  ");
    for (id, _) in DEFAULT_BINDINGS {
        let addition = format!(" {id},");
        if line.len() + addition.len() > 78 {
            output.push_str(line.trim_end_matches(','));
            output.push('\n');
            line.clear();
            line.push_str("#  ");
        }
        line.push_str(&addition);
    }
    if line.len() > 3 {
        output.push_str(line.trim_end_matches(','));
        output.push('\n');
    }
    output.push_str("\n[commands]\n");
    for (id, keys) in DEFAULT_BINDINGS {
        let value = bindings.get(*id).map(String::as_str).unwrap_or(keys);
        output.push_str(id);
        output.push_str(" = ");
        // Empty defaults mean palette-only commands.
        output.push_str(if value.is_empty() { "off" } else { value });
        output.push('\n');
    }
    output
}

pub fn save_bindings_to(path: &Path, bindings: &BTreeMap<String, String>) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, render_template(bindings))
}

pub fn save_bindings(bindings: &BTreeMap<String, String>) -> std::io::Result<()> {
    save_bindings_to(&commands_path(), bindings)
}

fn write_template(path: &Path) -> std::io::Result<()> {
    save_bindings_to(path, &UiConfig::default().bindings)
}

fn write_template_if_missing(path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        write_template(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_include_required_shortcuts() {
        let config = UiConfig::default();
        assert_eq!(
            config
                .bindings
                .get("open-command-palette")
                .map(String::as_str),
            Some("Ctrl+P")
        );
        assert_eq!(
            config
                .bindings
                .get("open-quick-switcher")
                .map(String::as_str),
            Some("Ctrl+O")
        );
        assert_eq!(
            config.bindings.get("open-search").map(String::as_str),
            Some("Ctrl+Shift+F")
        );
        assert_eq!(
            config
                .bindings
                .get("toggle-left-sidebar")
                .map(String::as_str),
            Some("Alt+Z")
        );
        assert_eq!(
            config
                .bindings
                .get("toggle-right-sidebar")
                .map(String::as_str),
            Some("Alt+X")
        );
        for (id, expected) in [
            ("open-graph", "Ctrl+G"),
            ("toggle-edit-mode", "Ctrl+E"),
            ("open-settings", "Ctrl+,"),
            ("create-note", "Ctrl+N"),
            ("rename-current", "F2"),
        ] {
            assert_eq!(
                config.bindings.get(id).map(String::as_str),
                Some(expected),
                "Obsidian-compatible default for {id}"
            );
        }
    }

    #[test]
    fn overrides_and_disabling_are_supported() {
        let config = UiConfig::from_text(
            "[commands]\n\
             toggle-left-sidebar = Ctrl+Shift+L\n\
             toggle-right-sidebar = off\n",
        );
        assert_eq!(
            config
                .bindings
                .get("toggle-left-sidebar")
                .map(String::as_str),
            Some("Ctrl+Shift+L")
        );
        assert_eq!(
            config
                .bindings
                .get("toggle-right-sidebar")
                .map(String::as_str),
            Some("")
        );
    }

    #[test]
    fn unknown_and_invalid_entries_keep_defaults() {
        let config = UiConfig::from_text(
            "[commands]\n\
             unknown-command = Ctrl+U\n\
             toggle-theme = NotARealModifier+T\n",
        );
        assert!(!config.bindings.contains_key("unknown-command"));
        assert_eq!(
            config.bindings.get("toggle-theme").map(String::as_str),
            Some("Alt+T")
        );
    }

    #[test]
    fn json_output_is_escaped() {
        let mut config = UiConfig::default();
        config
            .bindings
            .insert("toggle-theme".into(), "Ctrl+\"".into());
        let json = config.to_json();
        assert!(json.contains("Ctrl+\\\""));
    }

    #[test]
    fn runtime_json_includes_vault_and_token() {
        let config = UiConfig::default();
        let json = config.to_json_with("My \"Vault\"", "abc123");
        assert!(json.starts_with("{\"vaultName\":\"My \\\"Vault\\\"\""));
        assert!(json.contains("\"token\":\"abc123\""));
        assert!(json.contains("\"copy-note\":\"\""));
        assert!(json.contains("\"open-in-obsidian\":\"\""));
        assert!(json.contains("\"exit-app\":\"\""));
        assert!(json.contains("\"open-config-folder\":\"\""));
        assert!(json.contains("\"archive-vault\":\"\""));
        assert!(json.contains("\"download-current\":\"\""));
        assert!(json.contains("\"edit-shortcuts\":\"\""));
        assert!(json.contains("\"toggle-android-launcher\":\"\""));
    }

    #[test]
    fn shortcut_validation_and_persistence_work() {
        let mut raw = BTreeMap::new();
        raw.insert("open-search".into(), "Ctrl+Shift+F".into());
        raw.insert("copy-note".into(), "off".into());
        let validated = UiConfig::validate_bindings(&raw).unwrap();
        assert_eq!(
            validated.get("open-search").map(String::as_str),
            Some("Ctrl+Shift+F")
        );
        assert_eq!(validated.get("copy-note").map(String::as_str), Some(""));
        assert_eq!(
            validated.get("toggle-theme").map(String::as_str),
            Some("Alt+T")
        );
        let mut invalid = BTreeMap::new();
        invalid.insert("toggle-theme".into(), "T".into());
        assert!(UiConfig::validate_bindings(&invalid).is_err());
        let mut unknown = BTreeMap::new();
        unknown.insert("no-such-command".into(), "Ctrl+X".into());
        assert!(UiConfig::validate_bindings(&unknown).is_err());

        let dir =
            std::env::temp_dir().join(format!("vaultlite-commands-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("commands.conf");
        save_bindings_to(&path, &validated).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("open-search = Ctrl+Shift+F"));
        assert!(text.contains("copy-note = off"));
        let loaded = UiConfig::from_text(&text);
        assert_eq!(
            loaded.bindings.get("open-search").map(String::as_str),
            Some("Ctrl+Shift+F")
        );
        assert_eq!(
            loaded.bindings.get("copy-note").map(String::as_str),
            Some("")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_escapes_html_script_delimiters() {
        let config = UiConfig::default();
        let json = config.to_json_with("</script><script>", "a&b");
        assert!(!json.contains("</script>"));
        assert!(json.contains("\\u003c/script\\u003e\\u003cscript\\u003e"));
        assert!(json.contains("a\\u0026b"));
    }

    #[test]
    fn ctrl_o_is_reserved_for_quick_switcher() {
        let defaults = UiConfig::default();
        let ctrl_o_commands: Vec<&str> = defaults
            .bindings
            .iter()
            .filter(|(_, shortcut)| shortcut.eq_ignore_ascii_case("Ctrl+O"))
            .map(|(id, _)| id.as_str())
            .collect();
        assert_eq!(ctrl_o_commands, vec!["open-quick-switcher"]);
        assert_eq!(
            defaults.bindings.get("open-search").map(String::as_str),
            Some("Ctrl+Shift+F")
        );

        let legacy = UiConfig::from_text("[commands]\nopen-search = Ctrl+O\n");
        assert_eq!(
            legacy.bindings.get("open-search").map(String::as_str),
            Some("Ctrl+Shift+F")
        );
        assert_eq!(
            legacy
                .bindings
                .get("open-quick-switcher")
                .map(String::as_str),
            Some("Ctrl+O")
        );

        let legacy_off = UiConfig::from_text(
            "[commands]\n             open-quick-switcher = off\n             open-search = Ctrl+O\n             toggle-theme = control+o\n",
        );
        assert_eq!(
            legacy_off
                .bindings
                .get("open-quick-switcher")
                .map(String::as_str),
            Some("")
        );
        assert_eq!(
            legacy_off.bindings.get("open-search").map(String::as_str),
            Some("Ctrl+Shift+F")
        );
        assert_eq!(
            legacy_off.bindings.get("toggle-theme").map(String::as_str),
            Some("Alt+T")
        );

        let mut rebounded = BTreeMap::new();
        rebounded.insert("open-quick-switcher".into(), "Alt+Q".into());
        rebounded.insert("open-search".into(), "Ctrl+O".into());
        let error = UiConfig::validate_bindings(&rebounded).unwrap_err();
        assert!(error.contains("Ctrl+O"));
        assert!(error.contains("open-quick-switcher"));
        assert!(error.contains("open-search"));

        let mut disabled = BTreeMap::new();
        disabled.insert("open-quick-switcher".into(), "off".into());
        disabled.insert("toggle-theme".into(), "Control+O".into());
        let error = UiConfig::validate_bindings(&disabled).unwrap_err();
        assert!(error.contains("Ctrl+O"));
        assert!(error.contains("open-quick-switcher"));

        let mut allowed = BTreeMap::new();
        allowed.insert("open-quick-switcher".into(), "Ctrl+O".into());
        let validated = UiConfig::validate_bindings(&allowed).unwrap();
        assert_eq!(
            validated.get("open-quick-switcher").map(String::as_str),
            Some("Ctrl+O")
        );

        let mut legacy_override = BTreeMap::new();
        legacy_override.insert("open-quick-switcher".into(), "Ctrl+O".into());
        assert!(UiConfig::validate_bindings(&legacy_override).is_ok());
    }

    #[test]
    fn template_helper_creates_and_preserves_commands_file() {
        let dir = std::env::temp_dir().join(format!(
            "vaultlite-commands-template-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("commands.conf");
        write_template_if_missing(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[commands]"));
        assert!(text.contains("open-quick-switcher = Ctrl+O"));
        assert!(text.contains("open-search = Ctrl+Shift+F"));
        fs::write(&path, "open-search = Ctrl+F\n").unwrap();
        write_template_if_missing(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "open-search = Ctrl+F\n");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod property_tests {
    use super::*;

    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed | 1)
        }

        fn next(&mut self) -> u64 {
            let mut value = self.0;
            value ^= value << 13;
            value ^= value >> 7;
            value ^= value << 17;
            self.0 = value;
            value
        }

        fn below(&mut self, limit: usize) -> usize {
            (self.next() % limit as u64) as usize
        }
    }

    #[test]
    fn property_shortcuts_and_template_round_trip() {
        let mut rng = Rng::new(0x5A07_1234);
        let modifier_groups: [(&str, &[&str]); 4] = [
            ("Ctrl", &["Ctrl", "Control"]),
            ("Alt", &["Alt", "Option"]),
            ("Shift", &["Shift"]),
            ("Meta", &["Meta", "Cmd", "Command", "Super"]),
        ];
        let keys = ["A", "F", "Space", "ArrowLeft", "K"];
        for _ in 0..256 {
            let mut parts = Vec::new();
            let mut expected_modifiers = Vec::new();
            for (canonical, aliases) in modifier_groups {
                if rng.below(2) == 1 {
                    expected_modifiers.push(canonical);
                    parts.push(aliases[rng.below(aliases.len())].to_string());
                }
            }
            if expected_modifiers.is_empty() {
                expected_modifiers.push("Ctrl");
                parts.push("Control".to_string());
            }
            let key = keys[rng.below(keys.len())];
            parts.push(key.to_string());
            let shortcut = parts.join("+");
            let expected = format!("{}+{}", expected_modifiers.join("+"), key);
            let normalized = normalized_shortcut(&shortcut).expect("valid shortcut");
            assert_eq!(normalized, expected);
            let mut raw = BTreeMap::new();
            raw.insert("open-search".into(), shortcut);
            let validated = UiConfig::validate_bindings(&raw).unwrap();
            assert_eq!(
                validated.get("open-search").map(String::as_str),
                Some(normalized.as_str())
            );
            assert_eq!(
                validated.len(),
                DEFAULT_BINDINGS.len(),
                "missing defaults after validation"
            );
        }
        for disabled in ["", "off", "OFF", "none", "disabled", "  off  "] {
            assert_eq!(normalized_shortcut(disabled), Some(String::new()));
        }
        assert_eq!(normalized_shortcut("F2"), Some("F2".into()));
        assert_eq!(normalized_shortcut("f12"), Some("F12".into()));
        assert_eq!(normalized_shortcut("Shift+F2"), Some("Shift+F2".into()));
        for invalid in [
            "T",
            "F",
            "F0",
            "F25",
            "Hyper+T",
            "Ctrl+",
            "Ctrl+NotAReal+T",
            "Ctrl+T+",
            "+",
            "Ctrl++",
            "Ctrl+Control",
            "Ctrl+Shift",
            "Ctrl+A\ninjected",
            "Ctrl+Ctrl+A",
        ] {
            assert_eq!(normalized_shortcut(invalid), None, "{invalid:?}");
        }
        let mut duplicate = BTreeMap::new();
        duplicate.insert("open-search".into(), "Ctrl+P".into());
        assert!(UiConfig::validate_bindings(&duplicate).is_err());
        let mut quote_bindings = BTreeMap::new();
        quote_bindings.insert("open-search".into(), "Ctrl+'".into());
        let validated = UiConfig::validate_bindings(&quote_bindings).unwrap();
        let rendered = render_template(&validated);
        assert_eq!(
            UiConfig::from_text(&rendered)
                .bindings
                .get("open-search")
                .map(String::as_str),
            Some("Ctrl+'")
        );
        let mut rng = Rng::new(0xC0DE_1234);
        let alphabet: Vec<char> = "abcXYZ019+-_=/\\\"' \t\n#;é中".chars().collect();
        for _ in 0..256 {
            let length = rng.below(40);
            let random: String = (0..length)
                .map(|_| alphabet[rng.below(alphabet.len())])
                .collect();
            if let Some(value) = normalized_shortcut(&random) {
                assert!(!value.is_empty() || is_disabled(random.trim()));
            }
            let _ = UiConfig::from_text(&random);
        }

        let defaults = UiConfig::default();
        let template = render_template(&defaults.bindings);
        assert_eq!(DEFAULT_BINDINGS.len(), defaults.bindings.len());
        for (id, keys) in DEFAULT_BINDINGS {
            assert!(template.contains(id), "template missing command id {id}");
            let expected = if keys.is_empty() {
                format!("{id} = off")
            } else {
                format!("{id} = {keys}")
            };
            assert!(template.contains(&expected), "template line {expected:?}");
        }
        assert_eq!(UiConfig::from_text(&template).bindings, defaults.bindings);

        let mut overrides = BTreeMap::new();
        overrides.insert("open-search".into(), "Ctrl+Shift+F".into());
        overrides.insert("copy-note".into(), "off".into());
        let validated = UiConfig::validate_bindings(&overrides).unwrap();
        let rendered = render_template(&validated);
        let loaded = UiConfig::from_text(&rendered);
        assert_eq!(loaded.bindings, validated);
        assert_eq!(
            loaded.bindings.get("open-search").map(String::as_str),
            Some("Ctrl+Shift+F")
        );
        assert_eq!(
            loaded.bindings.get("copy-note").map(String::as_str),
            Some("")
        );

        let mut raw = BTreeMap::new();
        raw.insert("open-search".into(), "Ctrl+Q".into());
        let json = UiConfig::from_bindings(UiConfig::validate_bindings(&raw).unwrap())
            .to_json_with("Vault <x>", "token&y");
        let parsed: serde_yaml::Value = serde_yaml::from_str(&json).unwrap();
        assert_eq!(
            parsed
                .get("bindings")
                .and_then(|value| value.get("open-search"))
                .and_then(serde_yaml::Value::as_str),
            Some("Ctrl+Q")
        );
        assert!(!json.contains("</script"));
    }
}
