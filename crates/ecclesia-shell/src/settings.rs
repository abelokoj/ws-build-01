//! Persistent user settings stored locally at `.ecclesia/settings.json`.
//!
//! Includes explicit path overrides for system-installed `typst` and `tinymist` binaries when
//! they are not on the user's `PATH` (or when the user prefers a specific build).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Minimum user-selectable size (in px) for Typst sidebar & math symbol icons.
pub const TYPST_ICON_SIZE_MIN: u16 = 12;
/// Maximum user-selectable size (in px) for Typst sidebar & math symbol icons.
pub const TYPST_ICON_SIZE_MAX: u16 = 36;
/// Default size (in px) for Typst sidebar & math symbol icons.
pub const TYPST_ICON_SIZE_DEFAULT: u16 = 18;
/// Increment/decrement step (in px) for Typst icon size controls.
pub const TYPST_ICON_SIZE_STEP: u16 = 2;

/// Persisted user configuration for Ecclesia Editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserSettings {
    /// Optional custom path pasted by the user to the `typst` executable.
    /// Empty string means auto-detect from system `PATH` and common install locations.
    pub typst_binary_path: String,
    /// Optional custom path pasted by the user to the `tinymist` executable.
    /// Empty string means auto-detect from system `PATH` and common install locations.
    pub tinymist_binary_path: String,
    /// Preview rasterization resolution in PPI (clamped to `72..=300`, default `144`).
    pub typst_preview_ppi: u32,
    /// Automatically recompile Typst preview when editing `.typ` files.
    pub typst_auto_compile: bool,
    /// Render the Typst output preview document in hue-preserving Dark Mode.
    pub typst_preview_dark_mode: bool,
    /// User-configurable size in pixels (`12..=36`, default `18`) for Typst math symbols and
    /// Typst Studio / Preview toolbar icons.
    pub typst_icon_size_px: u16,
    /// Automatically open side-by-side NSH Markdown preview when opening `.md` files.
    pub markdown_auto_preview: bool,
    /// Selected built-in theme family ID (e.g. `"ecclesia-neutral"`, `"dracula"`).
    pub theme_family_id: String,
    /// `true` for Dark appearance, `false` for Light appearance.
    pub dark_mode: bool,
    /// Soft-wrap long lines at the editor viewport width (`Alt+Z`).
    pub word_wrap: bool,
    /// Enable offline live spell checking with editor squiggles (`F7`).
    pub spell_check_enabled: bool,
    /// Render visible whitespace glyphs (`·` and `→`).
    pub show_whitespaces: bool,
    /// Show gutter line numbers.
    pub show_line_numbers: bool,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            typst_binary_path: String::new(),
            tinymist_binary_path: String::new(),
            typst_preview_ppi: 110,
            typst_auto_compile: true,
            typst_preview_dark_mode: false,
            typst_icon_size_px: TYPST_ICON_SIZE_DEFAULT,
            markdown_auto_preview: true,
            theme_family_id: "ecclesia-neutral".to_owned(),
            dark_mode: true,
            word_wrap: false,
            spell_check_enabled: true,
            show_whitespaces: false,
            show_line_numbers: true,
        }
    }
}

impl UserSettings {
    /// Returns the settings file path for `workspace_root`.
    #[must_use]
    pub fn file_path(workspace_root: &Path) -> PathBuf {
        workspace_root.join(".ecclesia").join("settings.json")
    }

    /// Loads user settings from `workspace_root/.ecclesia/settings.json`, falling back to
    /// [`UserSettings::default`] if the file does not exist or cannot be parsed.
    #[must_use]
    pub fn load(workspace_root: &Path) -> Self {
        let path = Self::file_path(workspace_root);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    /// Atomically saves user settings to `workspace_root/.ecclesia/settings.json`.
    pub fn save(&self, workspace_root: &Path) -> std::io::Result<()> {
        let path = Self::file_path(workspace_root);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// Returns `Some(&str)` when the user explicitly pasted a non-empty `typst` binary path.
    #[must_use]
    pub fn configured_typst_path(&self) -> Option<&str> {
        let trimmed = self.typst_binary_path.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    /// Returns `Some(&str)` when the user explicitly pasted a non-empty `tinymist` binary path.
    #[must_use]
    pub fn configured_tinymist_path(&self) -> Option<&str> {
        let trimmed = self.tinymist_binary_path.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    /// Returns the user's Typst icon & math symbol size clamped to the supported pixel range.
    #[must_use]
    pub fn clamped_typst_icon_size(&self) -> u16 {
        self.typst_icon_size_px
            .clamp(TYPST_ICON_SIZE_MIN, TYPST_ICON_SIZE_MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_on_disk() {
        let dir =
            std::env::temp_dir().join(format!("ecclesia_settings_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let settings = UserSettings {
            typst_binary_path: r"C:\Program Files\typst\typst.exe".to_owned(),
            tinymist_binary_path: r"C:\Program Files\tinymist\tinymist.exe".to_owned(),
            typst_preview_ppi: 192,
            typst_auto_compile: true,
            typst_preview_dark_mode: true,
            typst_icon_size_px: 24,
            markdown_auto_preview: true,
            theme_family_id: "material".to_owned(),
            dark_mode: true,
            word_wrap: true,
            spell_check_enabled: true,
            show_whitespaces: true,
            show_line_numbers: true,
        };
        settings.save(&dir).expect("save settings");
        let loaded = UserSettings::load(&dir);
        assert_eq!(loaded, settings);
        let _ = fs::remove_dir_all(&dir);
    }
}
