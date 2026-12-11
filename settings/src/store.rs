//! Safe, comment-preserving edits to the installed zDesk configuration.

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use toml_edit::{value, DocumentMut, Item, Table, Value};

/// Theme presets understood by the widget, in the Settings list order.
pub const THEME_PRESETS: [&str; 5] = ["default", "minimal_dark", "nord", "cyberpunk", "custom"];
/// Clock formats understood by the widget.
pub const TIME_FORMATS: [&str; 2] = ["24h", "12h"];

pub struct Store {
    path: PathBuf,
    validator: PathBuf,
    original: String,
    document: DocumentMut,
}

impl Store {
    pub fn open() -> Result<Self, String> {
        let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
        let home = PathBuf::from(home);
        Self::open_at(
            home.join(".config/zdesk/config.toml"),
            home.join(".local/bin/zdesk"),
        )
    }

    fn open_at(path: PathBuf, validator: PathBuf) -> Result<Self, String> {
        let original = fs::read_to_string(&path)
            .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
        let document = original
            .parse::<DocumentMut>()
            .map_err(|error| format!("Invalid TOML in {}: {error}", path.display()))?;
        Ok(Self {
            path,
            validator,
            original,
            document,
        })
    }

    pub fn theme_preset(&self) -> Result<String, String> {
        let Some(section) = self.document.as_table().get("theme") else {
            return Ok("default".to_owned());
        };
        let table = section.as_table().ok_or("[theme] must be a TOML table")?;
        table
            .get("preset")
            .and_then(Item::as_str)
            .map(str::to_owned)
            .ok_or_else(|| "theme.preset must be text".to_owned())
    }

    pub fn clock_format(&self) -> Result<String, String> {
        let clock = self
            .document
            .as_table()
            .get("clock")
            .and_then(Item::as_table)
            .ok_or("[clock] is missing")?;
        Ok(clock
            .get("format")
            .and_then(Item::as_str)
            .unwrap_or("24h")
            .to_owned())
    }

    pub fn set_clock_format(&mut self, format: &str) -> Result<(), String> {
        if !TIME_FORMATS.contains(&format) {
            return Err("Unknown time format".into());
        }
        let clock = self
            .document
            .as_table_mut()
            .get_mut("clock")
            .and_then(Item::as_table_mut)
            .ok_or("[clock] is missing")?;
        if let Some(existing) = clock.get_mut("format") {
            let original = existing
                .as_value_mut()
                .ok_or("clock.format is not a value")?;
            *original = Value::from(format);
        } else {
            clock.insert("format", value(format));
        }
        Ok(())
    }

    pub fn set_theme_preset(&mut self, preset: &str) -> Result<(), String> {
        if !THEME_PRESETS.contains(&preset) {
            return Err("Unknown theme preset".into());
        }
        if !self.document.as_table().contains_key("theme") {
            self.document
                .as_table_mut()
                .insert("theme", Item::Table(Table::new()));
        }
        let table = self
            .document
            .as_table_mut()
            .get_mut("theme")
            .and_then(Item::as_table_mut)
            .ok_or("[theme] must be a TOML table")?;
        if let Some(existing) = table.get_mut("preset") {
            let value = existing
                .as_value_mut()
                .ok_or("theme.preset must be a value")?;
            *value = Value::from(preset);
        } else {
            table.insert("preset", value(preset));
        }
        Ok(())
    }

    /// `rings.enabled` is optional; a missing key means the rings are shown.
    pub fn rings_enabled(&self) -> Result<bool, String> {
        match self.item("rings", "enabled") {
            Ok(item) => item
                .as_bool()
                .ok_or_else(|| "rings.enabled must be true or false".to_owned()),
            Err(_) => Ok(true),
        }
    }

    pub fn set_rings_enabled(&mut self, enabled: bool) -> Result<(), String> {
        if self.item("rings", "enabled").is_ok() {
            return self.set_value("rings", "enabled", Value::from(enabled));
        }
        self.document
            .as_table_mut()
            .get_mut("rings")
            .and_then(Item::as_table_mut)
            .ok_or("[rings] is missing")?
            .insert("enabled", value(enabled));
        Ok(())
    }

    pub fn get_f64(&self, section: &str, key: &str) -> Result<f64, String> {
        self.item(section, key)?
            .as_float()
            .ok_or_else(|| format!("{section}.{key} is not a decimal number"))
    }

    pub fn get_i64(&self, section: &str, key: &str) -> Result<i64, String> {
        self.item(section, key)?
            .as_integer()
            .ok_or_else(|| format!("{section}.{key} is not an integer"))
    }

    pub fn get_text(&self, section: &str, key: &str) -> Result<String, String> {
        self.item(section, key)?
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{section}.{key} is not text"))
    }

    pub fn set_f64(&mut self, section: &str, key: &str, value: f64) -> Result<(), String> {
        if !value.is_finite() {
            return Err(format!("{section}.{key} must be a finite number"));
        }
        self.set_value(section, key, Value::from(value))
    }

    pub fn set_i64(&mut self, section: &str, key: &str, value: i64) -> Result<(), String> {
        self.set_value(section, key, Value::from(value))
    }

    pub fn set_text(&mut self, section: &str, key: &str, value: &str) -> Result<(), String> {
        self.set_value(section, key, Value::from(value.to_owned()))
    }

    /// Begin each save attempt from the last successfully saved content.
    pub fn reset_draft(&mut self) -> Result<(), String> {
        self.document = self
            .original
            .parse::<DocumentMut>()
            .map_err(|error| format!("Cannot reopen configuration draft: {error}"))?;
        Ok(())
    }

    /// Validate a draft with the actual widget binary, then back up and atomically save it.
    /// The returned path is the backup of the previous configuration.
    pub fn save(&mut self) -> Result<PathBuf, String> {
        let current = fs::read_to_string(&self.path)
            .map_err(|error| format!("Cannot reread {}: {error}", self.path.display()))?;
        if current != self.original {
            return Err(
                "Configuration changed outside this window. Reopen settings before saving.".into(),
            );
        }
        let metadata = fs::symlink_metadata(&self.path)
            .map_err(|error| format!("Cannot inspect {}: {error}", self.path.display()))?;
        if !metadata.file_type().is_file() {
            return Err("Configuration path must be a regular file.".into());
        }

        let candidate = self.document.to_string();
        candidate
            .parse::<DocumentMut>()
            .map_err(|error| format!("Generated TOML is invalid: {error}"))?;
        let parent = self
            .path
            .parent()
            .ok_or("Configuration has no parent directory")?;
        let temp = write_unique_file(
            parent,
            ".config.toml.new",
            candidate.as_bytes(),
            &metadata.permissions(),
        )?;

        let output = Command::new(&self.validator)
            .arg("--check-config")
            .arg(&temp.path)
            .output()
            .map_err(|error| format!("Cannot run {}: {error}", self.validator.display()))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            let detail = detail.trim();
            return Err(if detail.is_empty() {
                format!("Configuration validation failed ({})", output.status)
            } else {
                format!("Configuration validation failed: {detail}")
            });
        }

        // A text editor might have changed the file while validation was running.
        let latest = fs::read_to_string(&self.path)
            .map_err(|error| format!("Cannot reread {}: {error}", self.path.display()))?;
        if latest != self.original {
            return Err(
                "Configuration changed outside this window. Reopen settings before saving.".into(),
            );
        }

        let backup = write_unique_file(
            parent,
            "config.toml.bak",
            self.original.as_bytes(),
            &metadata.permissions(),
        )?;
        let backup_path = backup.keep();

        fs::rename(&temp.path, &self.path)
            .map_err(|error| format!("Cannot replace {}: {error}", self.path.display()))?;
        self.original = candidate;
        prune_old_backups(parent, 5);
        File::open(parent)
            .and_then(|dir| dir.sync_all())
            .map_err(|error| {
                format!("Configuration was saved, but directory sync failed: {error}")
            })?;
        Ok(backup_path)
    }

    fn item(&self, section: &str, key: &str) -> Result<&Item, String> {
        validate_address(section, key)?;
        let mut item = self.document.as_item();
        for segment in section.split('.') {
            item = item
                .get(segment)
                .ok_or_else(|| format!("Missing section [{section}]"))?;
        }
        item.get(key)
            .ok_or_else(|| format!("Missing setting {section}.{key}"))
    }

    fn item_mut(&mut self, section: &str, key: &str) -> Result<&mut Item, String> {
        validate_address(section, key)?;
        let mut item = self.document.as_item_mut();
        for segment in section.split('.') {
            item = item
                .get_mut(segment)
                .ok_or_else(|| format!("Missing section [{section}]"))?;
        }
        item.get_mut(key)
            .ok_or_else(|| format!("Missing setting {section}.{key}"))
    }

    fn set_value(&mut self, section: &str, key: &str, new_value: Value) -> Result<(), String> {
        let value = self
            .item_mut(section, key)?
            .as_value_mut()
            .ok_or_else(|| format!("{section}.{key} is not a value"))?;
        let decor = value.decor().clone();
        *value = new_value;
        *value.decor_mut() = decor;
        Ok(())
    }
}

fn validate_address(section: &str, key: &str) -> Result<(), String> {
    if section.is_empty() || section.split('.').any(str::is_empty) || key.is_empty() {
        return Err("Invalid configuration section or key".into());
    }
    Ok(())
}

struct TemporaryFile {
    path: PathBuf,
    remove_on_drop: bool,
}

impl TemporaryFile {
    fn keep(mut self) -> PathBuf {
        self.remove_on_drop = false;
        self.path.clone()
    }
}

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        if self.remove_on_drop {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn write_unique_file(
    parent: &Path,
    prefix: &str,
    contents: &[u8],
    permissions: &Permissions,
) -> Result<TemporaryFile, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("System clock error: {error}"))?
        .as_nanos();
    for attempt in 0..100 {
        let name = format!("{prefix}-{}-{stamp}-{attempt}", std::process::id());
        let path = parent.join(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(mut file) => {
                let guard = TemporaryFile {
                    path,
                    remove_on_drop: true,
                };
                file.write_all(contents)
                    .and_then(|_| file.set_permissions(permissions.clone()))
                    .and_then(|_| file.sync_all())
                    .map_err(|error| format!("Cannot write {}: {error}", guard.path.display()))?;
                return Ok(guard);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("Cannot create {}: {error}", path.display())),
        }
    }
    Err(format!(
        "Cannot create a unique file in {}",
        parent.display()
    ))
}

/// Keep the newest `keep` config.toml.bak-* files so backups do not accumulate.
fn prune_old_backups(parent: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let mut backups: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            if !name.starts_with("config.toml.bak-") {
                return None;
            }
            let modified = entry.metadata().ok()?.modified().unwrap_or(UNIX_EPOCH);
            Some((modified, entry.path()))
        })
        .collect();
    if backups.len() <= keep {
        return;
    }
    backups.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, path) in backups.into_iter().skip(keep) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Fixture {
        dir: PathBuf,
        config: PathBuf,
        validator: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir()
                .join(format!("zdesk-store-test-{}-{stamp}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            let config = dir.join("config.toml");
            fs::write(
                &config,
                "# user's comment\n[clock]\nfont_size = 180.0 # keep this\nname = 'custom'\n\n[rings.cpu]\ncenter_x = 100\n",
            )
            .unwrap();
            fs::set_permissions(&config, Permissions::from_mode(0o640)).unwrap();
            let validator = dir.join("validator");
            fs::write(
                &validator,
                "#!/bin/sh\n[ \"$1\" = '--check-config' ] || exit 2\ncase \"$(cat \"$2\")\" in *reject*) echo rejected >&2; exit 1;; esac\nexit 0\n",
            )
            .unwrap();
            fs::set_permissions(&validator, Permissions::from_mode(0o700)).unwrap();
            Self {
                dir,
                config,
                validator,
            }
        }

        fn store(&self) -> Store {
            Store::open_at(self.config.clone(), self.validator.clone()).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn clock_format_defaults_to_24h_and_can_be_saved_as_12h() {
        let fixture = Fixture::new();
        let mut store = fixture.store();
        assert_eq!(store.clock_format().unwrap(), "24h");
        store.set_clock_format("12h").unwrap();
        store.save().unwrap();
        assert_eq!(fixture.store().clock_format().unwrap(), "12h");
        assert!(fs::read_to_string(&fixture.config)
            .unwrap()
            .contains("# user's comment"));
    }

    #[test]
    fn missing_theme_can_be_added_without_losing_comments() {
        let fixture = Fixture::new();
        let mut store = fixture.store();
        assert_eq!(store.theme_preset().unwrap(), "default");
        store.set_theme_preset("nord").unwrap();
        store.save().unwrap();
        let saved = fs::read_to_string(&fixture.config).unwrap();
        assert!(saved.contains("# user's comment"));
        assert!(saved.contains("[theme]"));
        assert!(saved.contains(r#"preset = "nord""#));
        assert_eq!(fixture.store().theme_preset().unwrap(), "nord");
    }

    #[test]
    fn edits_keep_comments_and_create_backup() {
        let fixture = Fixture::new();
        let mut store = fixture.store();
        assert_eq!(store.get_f64("clock", "font_size").unwrap(), 180.0);
        assert_eq!(store.get_text("clock", "name").unwrap(), "custom");
        assert_eq!(store.get_i64("rings.cpu", "center_x").unwrap(), 100);
        store.set_f64("clock", "font_size", 150.0).unwrap();
        store.set_text("clock", "name", "new name").unwrap();
        store.set_i64("rings.cpu", "center_x", 110).unwrap();
        let backup = store.save().unwrap();
        let saved = fs::read_to_string(&fixture.config).unwrap();
        assert!(saved.contains("# user's comment"));
        assert!(saved.contains("150.0 # keep this"));
        assert!(saved.contains("name = \"new name\""));
        assert!(saved.contains("center_x = 110"));
        assert!(fs::read_to_string(backup)
            .unwrap()
            .contains("font_size = 180.0"));
        assert_eq!(
            fs::metadata(&fixture.config).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    #[test]
    fn rings_enabled_is_saved_without_losing_comments_or_ring_settings() {
        let fixture = Fixture::new();
        fs::write(
            &fixture.config,
            "[clock]\nfont_size = 180.0\n\n# ring comment\n[rings]\nrefresh_ms = 2000 # keep this\nradius = 42.0\n\n[rings.cpu]\ncenter_x = 100\n",
        )
        .unwrap();
        let mut store = fixture.store();
        assert!(store.rings_enabled().unwrap());
        store.set_rings_enabled(false).unwrap();
        store.save().unwrap();
        let saved = fs::read_to_string(&fixture.config).unwrap();
        assert!(saved.contains("# ring comment"));
        assert!(saved.contains("refresh_ms = 2000 # keep this"));
        assert!(saved.contains("radius = 42.0"));
        assert!(saved.contains("[rings.cpu]\ncenter_x = 100"));
        let rings = saved.find("[rings]\n").unwrap();
        let enabled = saved.find("enabled = false").unwrap();
        assert!(rings < enabled && enabled < saved.find("[rings.cpu]").unwrap());

        let mut store = fixture.store();
        assert!(!store.rings_enabled().unwrap());
        store.set_rings_enabled(true).unwrap();
        store.save().unwrap();
        assert!(fixture.store().rings_enabled().unwrap());
        assert_eq!(
            fs::read_to_string(&fixture.config)
                .unwrap()
                .matches("enabled")
                .count(),
            1
        );
    }

    #[test]
    fn external_edit_prevents_overwrite() {
        let fixture = Fixture::new();
        let mut store = fixture.store();
        store.set_f64("clock", "font_size", 150.0).unwrap();
        fs::write(&fixture.config, "[clock]\nfont_size = 200.0\n").unwrap();
        assert!(store.save().unwrap_err().contains("changed outside"));
        assert!(fs::read_to_string(&fixture.config)
            .unwrap()
            .contains("200.0"));
    }

    #[test]
    fn rejected_draft_does_not_replace_config() {
        let fixture = Fixture::new();
        let mut store = fixture.store();
        let original = fs::read_to_string(&fixture.config).unwrap();
        store.set_text("clock", "name", "reject").unwrap();
        assert!(store.save().unwrap_err().contains("rejected"));
        assert_eq!(fs::read_to_string(&fixture.config).unwrap(), original);
    }

    #[test]
    fn repeated_saves_keep_at_most_five_backups() {
        let fixture = Fixture::new();
        let mut store = fixture.store();
        for step in 1..=7 {
            store
                .set_f64("clock", "font_size", 100.0 + step as f64)
                .unwrap();
            store.save().unwrap();
        }
        let backups: Vec<_> = fs::read_dir(&fixture.dir)
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with("config.toml.bak-"))
            })
            .collect();
        assert_eq!(backups.len(), 5);
    }
}
