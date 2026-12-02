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
    /// Enable inline Typst math concealing (`typst-math` parity).
    pub typst_math_conceal_enabled: bool,
    /// Inline math concealing tier (`"off" | "basic" | "medium" | "complex"`).
    pub typst_math_conceal_mode: String,
    /// Lines above/below the active caret/selection to reveal raw Typst math source.
    pub typst_math_reveal_offset: u32,
    /// Automatically renumber Typst numeric ordered lists (`1. `, `2. `) after list edits.
    pub typst_auto_renumber_lists: bool,
    /// Preferred Typst ordered list marker style (`"numbered" | "plus"`).
    pub typst_ordered_list_marker: String,
    /// Align nested Typst sublists under their parent item's content column.
    pub typst_list_adaptive_indent: bool,
    /// Opt-in Writer-mode `Ctrl+B`/`Ctrl+I`/`Ctrl+U` prose formatting shortcuts in `.typ`/`.md`.
    pub typst_prose_shortcuts: bool,
    /// Automatically expand Typst math snippets while typing inside `$...$` math blocks.
    pub typst_auto_expand_math_snippets: bool,
    /// Render Tinymist Hover Periscope inline SVG previews inside hover tooltips.
    pub typst_hover_periscope: bool,
    /// Preserve raster images when rendering the Typst preview in Dark Mode.
    pub typst_preserve_images_in_dark: bool,
    /// Enable smooth scrolling in the editor and live preview panes.
    pub typst_smooth_scrolling: bool,
    /// Relative or template directory used when pasting clipboard images (`"$root/assets"`).
    pub typst_on_paste_dir: String,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            typst_binary_path: String::new(),
            tinymist_binary_path: String::new(),
            typst_preview_ppi: 160,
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
            typst_math_conceal_enabled: true,
            typst_math_conceal_mode: "complex".to_owned(),
            typst_math_reveal_offset: 0,
            typst_auto_renumber_lists: true,
            typst_ordered_list_marker: "numbered".to_owned(),
            typst_list_adaptive_indent: false,
            typst_prose_shortcuts: false,
            typst_auto_expand_math_snippets: false,
            typst_hover_periscope: true,
            typst_preserve_images_in_dark: true,
            typst_smooth_scrolling: true,
            typst_on_paste_dir: "$root/assets".to_owned(),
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

    /// Builds an [`ecclesia_typst::MathConcealConfig`] from the user's persisted Typst math
    /// concealing settings.
    #[must_use]
    pub fn math_conceal_config(&self) -> ecclesia_typst::MathConcealConfig {
        let mode = match self
            .typst_math_conceal_mode
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "off" => ecclesia_typst::MathConcealMode::Off,
            "basic" => ecclesia_typst::MathConcealMode::Basic,
            "medium" => ecclesia_typst::MathConcealMode::Medium,
            _ => ecclesia_typst::MathConcealMode::Complex,
        };
        ecclesia_typst::MathConcealConfig {
            enabled: self.typst_math_conceal_enabled,
            mode,
            reveal_offset: self.typst_math_reveal_offset,
            ..ecclesia_typst::MathConcealConfig::default()
        }
    }

    /// Builds an [`ecclesia_typst::ListEditConfig`] from the user's persisted smart list
    /// editing settings.
    #[must_use]
    pub fn list_edit_config(&self) -> ecclesia_typst::ListEditConfig {
        let ordered_marker = match self
            .typst_ordered_list_marker
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "plus" | "+" => ecclesia_typst::OrderedMarker::Plus,
            _ => ecclesia_typst::OrderedMarker::Numbered,
        };
        ecclesia_typst::ListEditConfig {
            auto_renumber: self.typst_auto_renumber_lists,
            ordered_marker,
            adaptive_indent: self.typst_list_adaptive_indent,
            ..ecclesia_typst::ListEditConfig::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use ecclesia_typst::{MathConcealMode, OrderedMarker};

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
            typst_math_conceal_enabled: false,
            typst_math_conceal_mode: "medium".to_owned(),
            typst_math_reveal_offset: 2,
            typst_auto_renumber_lists: false,
            typst_ordered_list_marker: "plus".to_owned(),
            typst_list_adaptive_indent: true,
            typst_prose_shortcuts: true,
            typst_auto_expand_math_snippets: true,
            typst_hover_periscope: false,
            typst_preserve_images_in_dark: false,
            typst_smooth_scrolling: false,
            typst_on_paste_dir: "$root/images".to_owned(),
        };
        settings.save(&dir).expect("save settings");
        let loaded = UserSettings::load(&dir);
        assert_eq!(loaded, settings);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_json_deserializes_new_typst_defaults() {
        let legacy = r#"{"dark_mode": false, "typst_preview_ppi": 144}"#;
        let parsed: UserSettings = serde_json::from_str(legacy).expect("parse legacy settings");
        assert!(!parsed.dark_mode);
        assert_eq!(parsed.typst_preview_ppi, 144);
        assert!(parsed.typst_math_conceal_enabled);
        assert_eq!(parsed.typst_math_conceal_mode, "complex");
        assert_eq!(parsed.typst_math_reveal_offset, 0);
        assert!(parsed.typst_auto_renumber_lists);
        assert_eq!(parsed.typst_ordered_list_marker, "numbered");
        assert!(!parsed.typst_list_adaptive_indent);
        assert!(!parsed.typst_prose_shortcuts);
        assert!(!parsed.typst_auto_expand_math_snippets);
        assert!(parsed.typst_hover_periscope);
        assert!(parsed.typst_preserve_images_in_dark);
        assert!(parsed.typst_smooth_scrolling);
        assert_eq!(parsed.typst_on_paste_dir, "$root/assets");
    }

    #[test]
    fn math_conceal_and_list_edit_config_helpers_map_fields() {
        let mut settings = UserSettings::default();
        let conceal = settings.math_conceal_config();
        assert!(conceal.enabled);
        assert_eq!(conceal.mode, MathConcealMode::Complex);
        assert_eq!(conceal.reveal_offset, 0);

        let list = settings.list_edit_config();
        assert!(list.auto_renumber);
        assert_eq!(list.ordered_marker, OrderedMarker::Numbered);
        assert!(!list.adaptive_indent);

        settings.typst_math_conceal_enabled = false;
        settings.typst_math_conceal_mode = "BASIC".to_owned();
        settings.typst_math_reveal_offset = 3;
        let conceal_basic = settings.math_conceal_config();
        assert!(!conceal_basic.enabled);
        assert_eq!(conceal_basic.mode, MathConcealMode::Basic);
        assert_eq!(conceal_basic.reveal_offset, 3);

        settings.typst_math_conceal_mode = "off".to_owned();
        assert_eq!(settings.math_conceal_config().mode, MathConcealMode::Off);
        settings.typst_math_conceal_mode = "medium".to_owned();
        assert_eq!(settings.math_conceal_config().mode, MathConcealMode::Medium);

        settings.typst_auto_renumber_lists = false;
        settings.typst_ordered_list_marker = "plus".to_owned();
        settings.typst_list_adaptive_indent = true;
        let list_plus = settings.list_edit_config();
        assert!(!list_plus.auto_renumber);
        assert_eq!(list_plus.ordered_marker, OrderedMarker::Plus);
        assert!(list_plus.adaptive_indent);
    }
}
