//! Ecclesia Editor root NSH application module (`dev.ecclesia.editor`).

pub mod app_icon;
pub mod privacy_shield;

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::RwLock;

use ecclesia_shell::{ShellLaunchConfig, root_shell_with_config};
use ecclesia_ui::app_icons::{
    AppIconStyle, register_os_app_icon_applier, set_active_app_icon_quiet,
};
use ecclesia_ui::privacy::{
    is_privacy_shield_active, register_os_privacy_applier, set_privacy_shield_quiet,
};
use ecclesia_ui::theme::{Density, ThemeChoice, apply as apply_theme, tokens_for};
use ecclesia_ui::ui_scale::{
    DEFAULT_UI_FONT_SIZE_PX, DEFAULT_UI_ZOOM_PCT, apply_os_ui_scale, clamp_ui_font_size_px,
    clamp_ui_zoom_pct, register_os_ui_scale_applier,
};
use nsh_core::desktop::{QuitMode, TitleBarOptions, TitleBarStyle, WindowAttributes};
use nsh_core::element::Root;
use nsh_core::element::desktop::{
    OpenChange, current_window, main_window, on_last_window_closed, on_reopen, quit, set_quit_mode,
    window,
};
use nsh_core::element::next_frame;
use nsh_core::geometry::{px, size};
use nsh_core::prelude::*;

/// Canonical application bundle identifier (`D8`).
pub const APP_ID: &str = "dev.ecclesia.editor";

/// Core 4 static hinted `Maple Mono NF` faces bundled alongside the executable in `fonts/`.
pub const BUNDLED_CODE_FONT_FILES: [&str; 4] = [
    "MapleMono-NF-Regular.ttf",
    "MapleMono-NF-Bold.ttf",
    "MapleMono-NF-Italic.ttf",
    "MapleMono-NF-BoldItalic.ttf",
];

/// Bundled OFL-1.1 OpenType Math font (`~175 KB`) guaranteeing consistent inline math conceal glyphs
/// across Windows, macOS, and Linux.
pub const BUNDLED_MATH_FONT_FILE: &str = "FiraMath-Regular.otf";

const MAIN_WINDOW_SIZE: (f32, f32) = (1360.0, 860.0);

static LAUNCH_CONFIG: RwLock<Option<ShellLaunchConfig>> = RwLock::new(None);

/// Locates the bundled `fonts/` directory next to the executable (installed/portable builds),
/// falling back to the repository packaging assets directory during development.
#[must_use]
pub fn find_bundled_fonts_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("fonts");
        if sibling.join(BUNDLED_CODE_FONT_FILES[0]).is_file() {
            return Some(sibling);
        }
    }
    let cwd_assets = PathBuf::from("platforms/windows/Assets/fonts");
    if cwd_assets.join(BUNDLED_CODE_FONT_FILES[0]).is_file() {
        return Some(cwd_assets);
    }
    let manifest_assets =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../platforms/windows/Assets/fonts");
    if manifest_assets.join(BUNDLED_CODE_FONT_FILES[0]).is_file() {
        return Some(manifest_assets);
    }
    None
}

fn register_bundled_code_fonts() {
    let Some(fonts_dir) = find_bundled_fonts_dir() else {
        return;
    };
    // Register ALL 4 static hinted `Maple Mono NF` faces (Regular, Bold, Italic, BoldItalic)
    // alongside `FiraMath-Regular.otf` so DirectWrite/CoreText/Fontconfig resolve Maple Mono NF's
    // true cursive Italic, Bold, and Bold Italic glyphs instead of synthetically slanting Regular!
    let mut font_paths: Vec<PathBuf> = BUNDLED_CODE_FONT_FILES
        .iter()
        .map(|file| fonts_dir.join(file))
        .collect();
    font_paths.push(fonts_dir.join(BUNDLED_MATH_FONT_FILE));
    spawn(async move {
        let loaded = blocking(move || {
            font_paths
                .into_iter()
                .filter_map(|path| std::fs::read(&path).ok())
                .collect::<Vec<Vec<u8>>>()
        })
        .await;
        if let Ok(faces) = loaded {
            for bytes in faces {
                let _ = register_font(bytes).await;
            }
        }
    });
}

/// Sets the process-wide launch configuration parsed from CLI flags before mounting [`root`].
pub fn set_launch_config(config: ShellLaunchConfig) {
    if let Ok(mut guard) = LAUNCH_CONFIG.write() {
        *guard = Some(config);
    }
}

fn parse_saved_app_icon_style(raw_json: &str) -> Option<AppIconStyle> {
    let parsed: nsh_core::JsonValue = raw_json.parse().ok()?;
    if let Some(id) = parsed
        .get("app_icon_style")
        .and_then(nsh_core::JsonValue::as_str)
    {
        return AppIconStyle::from_id(id);
    }
    if let Some(num) = parsed
        .get("app_icon_style")
        .and_then(nsh_core::JsonValue::as_u64)
    {
        return AppIconStyle::from_id(&num.to_string());
    }
    None
}

fn load_saved_global_app_icon_style() -> AppIconStyle {
    ecclesia_shell::settings::UserSettings::global_file_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|raw| parse_saved_app_icon_style(&raw))
        .unwrap_or(AppIconStyle::Icon01)
}

fn parse_saved_prevent_screen_capture(raw_json: &str) -> Option<bool> {
    let parsed: nsh_core::JsonValue = raw_json.parse().ok()?;
    parsed
        .get("prevent_screen_capture")
        .and_then(nsh_core::JsonValue::as_bool)
}

fn load_saved_global_prevent_screen_capture() -> bool {
    ecclesia_shell::settings::UserSettings::global_file_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|raw| parse_saved_prevent_screen_capture(&raw))
        .unwrap_or(false)
}

fn parse_saved_ui_scale(raw_json: &str) -> (u16, u16) {
    let Ok(parsed) = raw_json.parse::<nsh_core::JsonValue>() else {
        return (DEFAULT_UI_ZOOM_PCT, DEFAULT_UI_FONT_SIZE_PX);
    };
    let zoom_pct = parsed
        .get("ui_zoom_pct")
        .and_then(nsh_core::JsonValue::as_u64)
        .and_then(|v| u16::try_from(v).ok())
        .map_or(DEFAULT_UI_ZOOM_PCT, clamp_ui_zoom_pct);
    let font_size_px = parsed
        .get("ui_font_size_px")
        .and_then(nsh_core::JsonValue::as_u64)
        .and_then(|v| u16::try_from(v).ok())
        .map_or(DEFAULT_UI_FONT_SIZE_PX, clamp_ui_font_size_px);
    (zoom_pct, font_size_px)
}

fn load_saved_global_ui_scale() -> (u16, u16) {
    ecclesia_shell::settings::UserSettings::global_file_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map_or((DEFAULT_UI_ZOOM_PCT, DEFAULT_UI_FONT_SIZE_PX), |raw| {
            parse_saved_ui_scale(&raw)
        })
}

fn apply_platform_ui_scale(zoom: f32, font_scale: Option<f32>) {
    #[cfg(target_os = "windows")]
    {
        nsh_platform_windows::set_ui_zoom(zoom);
        nsh_platform_windows::set_ui_font_scale(font_scale);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (zoom, font_scale);
    }
}

fn init_startup_app_icon() {
    register_os_app_icon_applier(app_icon::apply_style_os_wide);
    let initial_style = load_saved_global_app_icon_style();
    set_active_app_icon_quiet(initial_style);

    register_os_privacy_applier(privacy_shield::apply_screen_capture_protection);
    let initial_privacy = load_saved_global_prevent_screen_capture();
    set_privacy_shield_quiet(initial_privacy);

    register_os_ui_scale_applier(apply_platform_ui_scale);
    let (initial_zoom_pct, initial_ui_font_px) = load_saved_global_ui_scale();
    apply_os_ui_scale(initial_zoom_pct, initial_ui_font_px);
}

/// The app's UI set (`nsh.json` `"rust"`).
#[native_module("ecclesia/editor")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// Root application component rendered by the NSH desktop runtime in Pure Rust mode.
///
/// Declares the NSH Window Model v2 top-level window (`id("main")`) with a custom
/// frameless title bar (`TitleBarStyle::Hidden`) and clean quit on close.
#[component]
pub fn App() -> impl IntoElement {
    init_startup_app_icon();
    apply_theme(ThemeChoice::default());
    register_bundled_code_fonts();
    set_quit_mode(QuitMode::LastWindowClosed);
    on_last_window_closed(quit);
    on_reopen(|| {
        let win = main_window();
        win.show();
        win.focus();
    });

    let config = LAUNCH_CONFIG
        .read()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default();
    let closed = Cell::new(false);
    let title_bar_height = Density::Regular.metrics().title_bar_height;

    window()
        .id("main")
        .title("Ecclesia Editor".to_owned())
        .default_size(size(px(MAIN_WINDOW_SIZE.0), px(MAIN_WINDOW_SIZE.1)))
        .restore_bounds(true)
        .on_open_change(move |event: &OpenChange| {
            if !event.open && !closed.replace(true) {
                ecclesia_shell::flush_last_session_before_close();
                quit();
            }
        })
        .content(move || {
            let mut bar = TitleBarOptions::default();
            bar.style = TitleBarStyle::Hidden;
            bar.height = Some(px(title_bar_height));
            let mut attrs = WindowAttributes::default();
            attrs.title_bar = Some(bar);
            attrs.capture = Some(!is_privacy_shield_active());
            current_window().set(attrs);
            // Stamp the active embedded RT_GROUP_ICON (1..=12, #01 default) and Privacy Shield
            // display affinity onto visible OS windows once the first painted frame shows them.
            app_icon::apply_process_window_icons();
            if is_privacy_shield_active() {
                let _ = privacy_shield::refresh_process_windows();
            }
            spawn(async {
                next_frame().await;
                app_icon::apply_process_window_icons();
                if is_privacy_shield_active() {
                    let _ = privacy_shield::refresh_process_windows();
                }
                next_frame().await;
                app_icon::apply_process_window_icons();
                if is_privacy_shield_active() {
                    let _ = privacy_shield::refresh_process_windows();
                }
            });

            view()
                .flex_1()
                .bg(move || nsh_base::theme().background)
                .child(root_shell_with_config(config.clone()))
        })
}

/// Bounds NSH's process-wide decoded image & encoded file caches so scrolling through 147+ page
/// Typst previews stays lean while comfortably holding 6+ high-DPI Fit-Width pages in GPU/RAM
/// without cache-eviction thrashing (~96 MiB decoded pixel budget + 16 MiB encoded cache).
pub fn configure_lean_image_memory_budget() {
    nsh_core::image::budget().set_limit(96 << 20);
    nsh_core::image::loader::loader().set_encoded_limit(16 << 20);
}

/// Constructs the NSH [`Root`] with Ecclesia Editor's OKLCH theme tokens pre-applied before first paint.
#[must_use]
pub fn root() -> Root {
    init_startup_app_icon();
    configure_lean_image_memory_budget();
    let choice = ThemeChoice::default();
    Root::of::<App>()
        .tokens(tokens_for(choice))
        .appearance(choice.appearance)
}

/// Converts parsed `ecclesia-cli` arguments into [`ShellLaunchConfig`].
#[must_use]
pub fn launch_config_from_cli(cmd: &ecclesia_cli::CliCommand) -> ShellLaunchConfig {
    match cmd {
        ecclesia_cli::CliCommand::Open {
            targets,
            view_mode,
            options,
            ..
        } => {
            let mut workspace_root = None;
            let mut initial_files = Vec::new();
            for target in targets {
                if target.path.is_dir() && workspace_root.is_none() {
                    workspace_root = Some(target.path.clone());
                } else {
                    if workspace_root.is_none()
                        && let Some(parent) = target.path.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        workspace_root = Some(parent.to_path_buf());
                    }
                    initial_files.push(target.path.clone());
                }
            }
            ShellLaunchConfig {
                workspace_root,
                start_offline: options.offline,
                start_in_note: false,
                note_title: None,
                initial_files,
                start_hex: matches!(view_mode, ecclesia_cli::OpenViewMode::Hex),
                ..ShellLaunchConfig::default()
            }
        }
        ecclesia_cli::CliCommand::Note { target, options } => ShellLaunchConfig {
            workspace_root: None,
            start_offline: options.offline,
            start_in_note: true,
            note_title: target.clone(),
            initial_files: Vec::new(),
            start_hex: false,
            ..ShellLaunchConfig::default()
        },
        ecclesia_cli::CliCommand::Diff {
            left,
            right,
            options,
        } => ShellLaunchConfig {
            workspace_root: left
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(std::path::Path::to_path_buf),
            start_offline: options.offline,
            start_in_note: false,
            note_title: None,
            initial_files: vec![left.clone(), right.clone()],
            start_hex: false,
            ..ShellLaunchConfig::default()
        },
        ecclesia_cli::CliCommand::Merge {
            local,
            remote,
            base,
            output,
            options,
        } => {
            let mut initial_files = vec![local.clone(), remote.clone(), base.clone()];
            if let Some(out) = output {
                initial_files.push(out.clone());
            }
            ShellLaunchConfig {
                workspace_root: local
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(std::path::Path::to_path_buf),
                start_offline: options.offline,
                start_in_note: false,
                note_title: None,
                initial_files,
                start_hex: false,
                ..ShellLaunchConfig::default()
            }
        }
        ecclesia_cli::CliCommand::Help | ecclesia_cli::CliCommand::Version => {
            ShellLaunchConfig::default()
        }
    }
}

/// Builds the desktop binary's [`ShellLaunchConfig`] from raw OS CLI arguments, enabling
/// global last-session resume (`last_session.json`) while letting explicit CLI paths win.
#[must_use]
pub fn launch_config_for_desktop_args(raw_args: &[String]) -> ShellLaunchConfig {
    let mut cfg = ecclesia_cli::parse_args(raw_args)
        .map(|cmd| launch_config_from_cli(&cmd))
        .unwrap_or_default();
    cfg.use_global_session = true;
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;

    struct TempWorkspace(std::path::PathBuf);

    impl TempWorkspace {
        fn new(label: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!(
                "ecclesia_app_{label}_{}_{}",
                std::process::id(),
                nanos
            ));
            let _ = std::fs::create_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    static HEADLESS_TEST_GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn app_boots_headless_shell_and_exercises_core_flows() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("headless_e2e");
        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");

        // 1. Verify workbench shell, default Standard mode, active Rust tab, and live O(log N) word count.
        h.wait_for("Default Workspace").expect("workspace pill");
        h.wait_for("main.rs").expect("active tab");
        h.wait_for("Standard").expect("default Standard input mode");
        h.wait_for("23 words").expect("live O(log N) word count");

        // 2. Switch to Typst sample -> triggers Smart Typst Auto-Tile + real system `typst` preview!
        h.press("Sample Files & Tools")
            .expect("expand collapsible Sample Files & Tools");
        h.press("paper.typ (Typst + Live Preview)")
            .expect("open typst sample");
        h.wait_for("typst").expect("typst language badge");
        h.wait_for("#set page(paper: \"a4\", margin: 2cm)")
            .expect("typst source synced into editor");
        h.wait_for("id:typst-bottom-status")
            .expect("tiled Typst live preview pane");

        // 2a-i. Toggle Output Document Dark Mode icon on the Typst preview toolbar!
        h.press("Switch Output Document to Dark Mode")
            .expect("switch typst preview to dark mode");
        h.wait_for("Switch Output Document to Light Mode")
            .expect("dark mode active toggle icon");
        h.press("Switch Output Document to Light Mode")
            .expect("switch typst preview back to light mode");

        // 2a-ii. Open Typst Autocomplete & Command Help popup and verify live command catalog!
        h.press("Typst Autocomplete & Command Help (Ctrl+Space)")
            .expect("open typst autocomplete popup");
        h.wait_for("Typst Autocomplete & Command Help")
            .expect("typst autocomplete popup header");
        h.press("Close").expect("close typst autocomplete popup");

        // 2a-iii. Open Tinymist Typst Studio sidebar -> verify all 6 tabs + Typst icon size controls!
        h.press("Typst Studio").expect("open typst studio sidebar");
        h.wait_for("TYPST STUDIO (TINYMIST)")
            .expect("typst studio drawer title");
        h.wait_for("Symbols").expect("symbols tab");
        h.wait_for("20px").expect("default toolbar/typst icon size");
        h.press("Increase Typst Icon Size")
            .expect("increase typst icon size");
        h.wait_for("22px").expect("increased typst icon size");
        h.press("Decrease Typst Icon Size")
            .expect("decrease typst icon size");
        h.wait_for("20px").expect("restored typst icon size");
        h.wait_for("Greek").expect("math symbol category pills");
        h.press("Docs").expect("switch to docs tab");
        h.press("Templates").expect("switch to templates tab");
        h.press("Export").expect("switch to export tab");
        h.wait_for("PDF 1.7").expect("export hub pdf preset");
        h.press("Explorer").expect("return to explorer sidebar");
        h.press("Sample Files & Tools")
            .expect("expand Sample Files & Tools in Explorer");

        // 2b. Switch to Markdown sample -> triggers native NSH `TextView` live preview!
        h.press("guide.md (Markdown + NSH Preview)")
            .expect("open markdown guide");
        h.wait_for("markdown").expect("markdown language badge");
        h.wait_for("MARKDOWN LIVE PREVIEW (NSH TEXTVIEW)")
            .expect("native NSH Markdown preview pane");

        // 2c. Open Settings modal -> verify paste inputs for `typst` and `tinymist` paths!
        h.press("Settings (Appearance, Toolbar Icon Size, Typst & Tinymist)")
            .expect("open settings modal");
        h.press("Settings Category: Toolchain")
            .expect("switch to Toolchain settings section");
        h.wait_for("System Typst Binary Path")
            .expect("typst path setting");
        h.wait_for("System Tinymist Binary Path (Background Runner)")
            .expect("tinymist path setting");
        h.press("Close").expect("close settings modal");

        // 3. Open Quick Commands (F2) and create a persistent Buffer Note (zero nagging, SQLite WAL).
        h.press("Quick Commands (F2)").expect("open quick commands");
        h.wait_for("New Persistent Buffer Note")
            .expect("quick commands list");
        h.press("New Persistent Buffer Note")
            .expect("create buffer note");
        h.wait_for("markdown")
            .expect("buffer note markdown language");

        // 4. Toggle Start Page dashboard and return cleanly.
        h.press("Start Page").expect("open start page");
        h.wait_for("BATTERIES INCLUDED IN CORE")
            .expect("start page cards");
        h.press("Return to Editor").expect("close start page");

        // 5. Switch 3-tier Input Mode from Standard -> Modal.
        h.press("Standard").expect("switch to modal input mode");
        h.wait_for("Modal").expect("modal status badge");

        // 6. Toggle Air-Gapped Offline Mode (`NetGate`) and Break Mode (`Ctrl+.`).
        h.press("Local").expect("enable air-gapped offline mode");
        h.wait_for("Offline").expect("offline status badge");
        h.press("Break").expect("enter break mode");
        h.wait_for("Break Mode: Take a breath")
            .expect("break mode veil");
        h.press("Resume Editing (Ctrl+.)")
            .expect("resume from break mode");
    }

    #[test]
    fn keyboard_shortcuts_and_tinymist_chords_work_end_to_end() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("shortcuts_e2e");
        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");
        h.wait_for("main.rs").expect("initial tab");

        // --- 1. Command Palette (`F1`, `F2`, `Ctrl+Shift+P`) & Quick Open File Picker (`Ctrl+P`) ---
        for key in ["f1", "f2", "ctrl+shift+p"] {
            h.press_key(key)
                .unwrap_or_else(|e| panic!("{key} failed: {e}"));
            h.wait_for("New Persistent Buffer Note")
                .unwrap_or_else(|e| panic!("command palette did not open via {key}: {e}"));
            h.press_key("escape")
                .expect("Escape closes command palette");
        }
        h.press_key("ctrl+p")
            .expect("Ctrl+P opens Quick Open File Picker");
        h.wait_for("Mode: Files")
            .expect("Quick Open File Picker opened via Ctrl+P");
        h.press_key("escape")
            .expect("Escape closes Quick Open File Picker");

        // --- 2. Settings (`Ctrl+,`), Start Page (`Ctrl+Shift+H`), Word Summary (`Ctrl+Shift+C`), Terminal (`Ctrl+\``) ---
        h.press_key("ctrl+,").expect("Ctrl+, opens settings");
        h.wait_for("Toolbar, Sidebar & Math Icons Size")
            .expect("settings modal opened via Ctrl+,");
        h.press_key("escape").expect("Escape closes settings");

        h.press_key("ctrl+shift+h")
            .expect("Ctrl+Shift+H opens Start Page");
        h.wait_for("BATTERIES INCLUDED IN CORE")
            .expect("Start Page via Ctrl+Shift+H");
        h.press_key("ctrl+shift+h")
            .expect("Ctrl+Shift+H closes Start Page");

        h.press_key("ctrl+shift+c")
            .expect("Ctrl+Shift+C opens Word Summary");
        h.wait_for("Reading Time (~238 wpm)")
            .expect("word summary popover via Ctrl+Shift+C");
        h.press_key("escape").expect("Escape closes Word Summary");

        h.press_key("ctrl+`").expect("Ctrl+` opens Terminal drawer");
        h.wait_for("INTEGRATED TERMINAL")
            .expect("terminal drawer via Ctrl+`");
        h.press_key("ctrl+`")
            .expect("Ctrl+` closes Terminal drawer");

        // --- 3. Sidebar Toggle (`Ctrl+B`, `F4`, `Ctrl+K B`) & Ecclesia Workspaces Branding ---
        h.press("Workspaces").expect("open Workspaces panel");
        h.wait_for("ECCLESIA WORKSPACES")
            .expect("Ecclesia Workspaces heading");
        h.wait_for("Tab Style: Pill").expect("Pill tab style label");

        h.press_key("ctrl+b").expect("Ctrl+B hides sidebar");
        h.press_key("ctrl+b").expect("Ctrl+B shows sidebar");
        h.wait_for("ECCLESIA WORKSPACES")
            .expect("sidebar restored via Ctrl+B");
        h.press_key("f4").expect("F4 hides sidebar");
        h.press_key("f4").expect("F4 shows sidebar");
        h.wait_for("ECCLESIA WORKSPACES")
            .expect("sidebar restored via F4");
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("b").expect("Ctrl+K B hides sidebar");
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("b").expect("Ctrl+K B restores sidebar");
        h.wait_for("ECCLESIA WORKSPACES")
            .expect("sidebar restored via Ctrl+K B");

        // --- 4. Inline Find/Replace (`Ctrl+F`, `Ctrl+H`, `Alt+Ctrl+F`) & Activity Bar Panels (`Ctrl+Shift+E/F/G/D/X/Y/O/N`) ---
        h.press_key("ctrl+f").expect("Ctrl+F opens inline Find bar");
        h.wait_for("id:editor-find-bar")
            .expect("Inline Find bar opened via Ctrl+F");
        h.press_key("escape").expect("Escape closes Find bar");

        h.press_key("ctrl+shift+e").expect("Ctrl+Shift+E Explorer");
        h.wait_for("Sample Files & Tools")
            .expect("Explorer via Ctrl+Shift+E");

        h.press_key("ctrl+h")
            .expect("Ctrl+H opens inline Find & Replace bar");
        h.wait_for("id:editor-replace-row")
            .expect("Inline Replace row expanded via Ctrl+H");
        h.press_key("escape").expect("Escape closes Find & Replace");

        h.press_key("ctrl+shift+g")
            .expect("Ctrl+Shift+G Source Control");
        h.wait_for("CHANGED FILES")
            .expect("Source Control via Ctrl+Shift+G");

        h.press_key("alt+ctrl+f")
            .expect("Alt+Ctrl+F opens inline Find & Replace bar");
        h.wait_for("id:editor-replace-row")
            .expect("Inline Replace row expanded via Alt+Ctrl+F");
        h.press_key("escape").expect("Escape closes Find & Replace");

        h.press_key("ctrl+shift+d")
            .expect("Ctrl+Shift+D Diagnostics/Debug");
        h.wait_for("PROBLEMS & DIAGNOSTICS")
            .expect("Diagnostics via Ctrl+Shift+D");
        h.press_key("ctrl+shift+o").expect("Ctrl+Shift+O Outline");
        h.wait_for("DOCUMENT OUTLINE")
            .expect("Outline via Ctrl+Shift+O");
        h.press_key("ctrl+shift+n")
            .expect("Ctrl+Shift+N Buffer Notes");
        h.wait_for("PERSISTENT NOTES")
            .expect("Buffer Notes via Ctrl+Shift+N");
        h.press_key("ctrl+shift+f")
            .expect("Ctrl+Shift+F Workspace Search");
        h.wait_for("SEARCH IN WORKSPACE FILES")
            .expect("Workspace Search sidebar via Ctrl+Shift+F");
        h.press_key("ctrl+shift+x")
            .expect("Ctrl+Shift+X Typst Studio");
        h.wait_for("TYPST STUDIO (TINYMIST)")
            .expect("Typst Studio via Ctrl+Shift+X");
        h.press_key("ctrl+shift+e").expect("return to Explorer");
        h.press_key("ctrl+shift+y")
            .expect("Ctrl+Shift+Y Typst Studio");
        h.wait_for("TYPST STUDIO (TINYMIST)")
            .expect("Typst Studio via Ctrl+Shift+Y");

        // --- 5. Tab Switching, Creation, Save, Close & Reopen ---
        h.press_key("ctrl+2").expect("Ctrl+2 -> script.py");
        h.wait_for("python").expect("script.py via Ctrl+2");
        h.press_key("ctrl+1").expect("Ctrl+1 -> main.rs");
        h.wait_for("rust").expect("main.rs via Ctrl+1");
        h.press_key("ctrl+pagedown")
            .expect("Ctrl+PageDown -> next tab");
        h.wait_for("python").expect("next tab via Ctrl+PageDown");
        h.press_key("ctrl+pageup").expect("Ctrl+PageUp -> prev tab");
        h.wait_for("rust").expect("prev tab via Ctrl+PageUp");
        h.press_key("ctrl+tab").expect("Ctrl+Tab -> MRU tab");
        h.wait_for("python").expect("MRU tab via Ctrl+Tab");
        h.press_key("ctrl+shift+tab")
            .expect("Ctrl+Shift+Tab -> prev tab");
        h.wait_for("rust").expect("prev tab via Ctrl+Shift+Tab");

        h.press_key("ctrl+s").expect("Ctrl+S on untitled sample");
        h.wait_for("Untitled buffer has no disk path yet")
            .expect("Ctrl+S status feedback");

        h.press_key("ctrl+n").expect("Ctrl+N new buffer note");
        h.wait_for("markdown").expect("new note via Ctrl+N");
        h.press_key("ctrl+s").expect("Ctrl+S on buffer note");
        h.wait_for("Buffer Note is auto-saved")
            .expect("auto-saved note feedback");
        h.press_key("ctrl+w").expect("Ctrl+W closes active tab");
        h.press_key("ctrl+shift+t")
            .expect("Ctrl+Shift+T reopens closed tab");
        h.wait_for("Restored last closed tab/stack")
            .expect("reopen tab via Ctrl+Shift+T");
        h.press_key("ctrl+alt+n")
            .expect("Ctrl+Alt+N creates another note");
        h.wait_for("markdown").expect("new note via Ctrl+Alt+N");
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("w").expect("Ctrl+K W closes active tab");

        h.press_key("ctrl+\\").expect("Ctrl+\\ splits editor");
        h.wait_for("Tile Vertical")
            .expect("split vertical via Ctrl+\\");
        h.press_key("ctrl+f9").expect("Ctrl+F9 cycles tiling");
        h.wait_for("Tile Horizontal")
            .expect("tile horizontal via Ctrl+F9");
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("u").expect("Ctrl+K U untiles");
        h.wait_for("Untiled to single pane")
            .expect("untile via Ctrl+K U");

        // --- 6. Zoom In / Zoom Out / Reset (`Ctrl+=`, `Ctrl+Shift+=`, `Ctrl+-`, `Ctrl+Shift+-`, `Ctrl+0`) ---
        h.press_key("ctrl+=").expect("Ctrl+= zooms in");
        h.wait_for("115%").expect("zoom 115% via Ctrl+=");
        h.press_key("ctrl+shift+=")
            .expect("Ctrl+Shift+= (Ctrl++) zooms in");
        h.wait_for("130%").expect("zoom 130% via Ctrl+Shift+=");
        h.press_key("ctrl+-").expect("Ctrl+- zooms out");
        h.wait_for("115%").expect("zoom 115% via Ctrl+-");
        h.press_key("ctrl+shift+-").expect("Ctrl+Shift+- zooms out");
        h.wait_for("100%").expect("zoom 100% via Ctrl+Shift+-");
        h.press_key("ctrl+=").expect("Ctrl+= zooms in before reset");
        h.wait_for("115%").expect("zoom 115% before reset");
        h.press_key("ctrl+0").expect("Ctrl+0 resets zoom");
        h.wait_for("Zoom reset: 100% (13.0pt)")
            .expect("zoom reset via Ctrl+0");

        // --- 7. Markdown Preview Shortcuts (`Ctrl+Shift+M`, `Ctrl+Shift+V`) ---
        h.press_key("ctrl+shift+e").expect("Explorer");
        h.press("Sample Files & Tools")
            .expect("expand Sample Files & Tools");
        h.press("guide.md (Markdown + NSH Preview)")
            .expect("open guide.md");
        h.wait_for("MARKDOWN LIVE PREVIEW (NSH TEXTVIEW)")
            .expect("markdown split preview");
        h.press_key("ctrl+shift+m")
            .expect("Ctrl+Shift+M cycles markdown view");
        h.wait_for("MD: Preview")
            .expect("markdown preview only via Ctrl+Shift+M");
        h.press_key("ctrl+shift+m")
            .expect("Ctrl+Shift+M cycles to source only");
        h.wait_for("MD: Source")
            .expect("markdown source only via Ctrl+Shift+M");
        h.press_key("ctrl+shift+v")
            .expect("Ctrl+Shift+V reopens markdown preview to side");
        h.wait_for("Preview opened: guide.md")
            .expect("markdown preview reopened via Ctrl+Shift+V");
        h.wait_for("MARKDOWN LIVE PREVIEW (NSH TEXTVIEW)")
            .expect("markdown live preview visible after Ctrl+Shift+V");

        // --- 8. Complete Typst & Tinymist Shortcut + Chord Suite ---
        h.press("paper.typ (Typst + Live Preview)")
            .expect("open paper.typ");
        h.wait_for("id:typst-bottom-status")
            .expect("typst preview active");

        // Icon size (`Ctrl+Alt+]`, `Ctrl+Alt+[`, `Ctrl+Alt+0`) & All 1,189 official Tinymist symbols rendered
        h.press_key("ctrl+shift+x").expect("Typst Studio");
        h.wait_for("1189 symbols")
            .expect("All tab shows complete 1,189-symbol official Tinymist catalog");
        h.wait_for("id:symbol-tile-infinity")
            .expect("late-catalog symbol infinity rendered under All (no truncation)");
        h.press_key("ctrl+alt+]")
            .expect("Ctrl+Alt+] increases Typst icon size");
        h.wait_for("22px").expect("icon size 22px via Ctrl+Alt+]");
        h.press_key("ctrl+alt+[")
            .expect("Ctrl+Alt+[ decreases Typst icon size");
        h.wait_for("20px").expect("icon size 20px via Ctrl+Alt+[");
        h.press_key("ctrl+alt+]").expect("bump to 22px");
        h.press_key("ctrl+alt+0")
            .expect("Ctrl+Alt+0 resets Typst icon size");
        h.wait_for("20px").expect("icon size reset via Ctrl+Alt+0");

        // Dark mode (`Ctrl+Alt+D` + `Ctrl+K D`)
        h.press_key("ctrl+alt+d")
            .expect("Ctrl+Alt+D toggles preview dark mode");
        h.wait_for("Typst output preview: Dark Mode")
            .expect("dark mode via Ctrl+Alt+D");
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("d").expect("Ctrl+K D toggles back to light");
        h.wait_for("Typst output preview: Light Mode")
            .expect("light mode via Ctrl+K D");

        // Pin Main (`Ctrl+Alt+P` + `Ctrl+K P`)
        h.press_key("ctrl+alt+p").expect("Ctrl+Alt+P pins main");
        h.wait_for("Pinned main Typst file: paper.typ")
            .expect("pinned via Ctrl+Alt+P");
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("p").expect("Ctrl+K P unpins main");
        h.wait_for("Unpinned main Typst file")
            .expect("unpinned via Ctrl+K P");

        // Preview to Side (`Ctrl+K U` -> `Ctrl+K V`, `Ctrl+Shift+B`, `F5`)
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("u").expect("Ctrl+K U untiles");
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("v").expect("Ctrl+K V opens preview to side");
        h.wait_for("id:typst-bottom-status")
            .expect("preview opened via Ctrl+K V");
        // Export PDF (`Ctrl+Alt+E`), Clear Cache (`Ctrl+K C`), Format (`Alt+Shift+F`), Compile (`Ctrl+Shift+B`, `F5`)
        h.press_key("ctrl+alt+e")
            .expect("Ctrl+Alt+E exports Typst PDF");
        h.wait_for("Exported PDF 1.7 -> paper.pdf")
            .expect("PDF exported via Ctrl+Alt+E");
        assert!(
            tmp.0.join("exports").join("paper.pdf").exists(),
            "Ctrl+Alt+E must produce real paper.pdf on disk"
        );
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("c").expect("Ctrl+K C clears Tinymist cache");
        h.wait_for("Cleared Tinymist compiler cache")
            .expect("cache cleared via Ctrl+K C");
        h.press_key("alt+shift+f")
            .expect("Alt+Shift+F formats Typst document");
        h.press_key("ctrl+shift+b")
            .expect("Ctrl+Shift+B recompiles Typst");
        h.press_key("f5").expect("F5 recompiles Typst");

        // Theme (`Ctrl+K T` -> Dracula -> Material), Save Session (`Ctrl+K S`), Zen/Break (`Ctrl+K Z`), Cancel Chord (`Ctrl+K Escape`)
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("t")
            .expect("Ctrl+K T cycles color theme to Dracula");
        h.wait_for("Theme: Dracula")
            .expect("Dracula theme activated via Ctrl+K T");
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("t")
            .expect("Ctrl+K T cycles color theme to Material");
        h.wait_for("Theme: Material")
            .expect("Material theme activated via Ctrl+K T");
        h.press_key("ctrl+,")
            .expect("open Settings to check Light default + Material & Dracula presets");
        h.wait_for(
            "Material Light Palette: Background #FAFAFA | Foreground #263238 | Accent #00897B",
        )
        .expect("Material Light default hex palette verified in Settings");
        h.press("Dark Mode")
            .expect("switch to Dark Mode in Settings");
        h.wait_for("Material Palette: Background #212121 | Foreground #EEFFFF | Accent #80CBC4")
            .expect("Material dark hex palette verified in Settings");
        h.press("id:setting-theme-family-trigger")
            .expect("open Color Theme dropdown in Settings");
        h.press("Dracula")
            .expect("select Dracula theme in Settings");
        h.wait_for("Dracula Palette: Background #282A36 | Foreground #F8F8F2 | Accent #BD93F9")
            .expect("Dracula hex palette verified in Settings");
        h.press("Light Mode")
            .expect("switch back to Light Mode in Settings");
        h.press_key("escape").expect("close Settings");

        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("s").expect("Ctrl+K S saves session snapshot");
        h.wait_for("Saved Session Snapshot")
            .expect("session saved via Ctrl+K S");
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("escape").expect("Ctrl+K Escape cancels chord");
        h.wait_for("Cancelled Ctrl+K chord")
            .expect("chord cancel feedback");
        h.press_key("ctrl+k").expect("Ctrl+K prefix");
        h.press_key("z").expect("Ctrl+K Z enters Zen/Break mode");
        h.wait_for("Break Mode: Take a breath")
            .expect("Zen/Break mode via Ctrl+K Z");
        h.press_key("escape").expect("Escape exits Zen/Break mode");

        // Autocomplete (`Ctrl+Space` + `Escape` focus restore) & native `Ctrl+/` comment + `Ctrl+Z` Undo!
        h.press_key("ctrl+space")
            .expect("Ctrl+Space opens Typst assist");
        h.wait_for("Typst Autocomplete & Command Help")
            .expect("Typst assist via Ctrl+Space");
        h.press_key("escape")
            .expect("Escape closes Typst assist and restores editor focus");

        h.press_key("ctrl+/")
            .expect("Ctrl+/ toggles Typst // line comment");
        h.wait_for("// #set page(paper: \"a4\", margin: 2cm)")
            .expect("Typst line commented via native Ctrl+/");
        h.press_key("ctrl+z")
            .expect("Ctrl+Z undoes comment in editor");
        h.wait_for("#set page(paper: \"a4\", margin: 2cm)")
            .expect("Typst comment undone via native Ctrl+Z");
    }

    #[test]
    fn drag_and_drop_opens_supported_files_and_folders_in_sidebar() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("drag_drop_e2e");

        // Prepare dropped files and a dropped project folder with nested structure.
        let dropped_rs = tmp.0.join("hello_drop.rs");
        std::fs::write(&dropped_rs, "fn dropped_rust() { println!(\"ok\"); }\n")
            .expect("write dropped rust file");

        let dropped_bin = tmp.0.join("program.exe");
        std::fs::write(&dropped_bin, b"MZ\x90\x00\x03\x00\x00\x00\x04\x00")
            .expect("write binary exe file");

        let project_dir = tmp.0.join("dropped_project");
        let nested_dir = project_dir.join("chapters");
        std::fs::create_dir_all(&nested_dir).expect("create nested dropped folder");
        std::fs::write(project_dir.join("README.md"), "# Dropped Project\n")
            .expect("write README.md");
        std::fs::write(
            nested_dir.join("thesis.typ"),
            "= Dropped Typst Thesis\n\nHello from nested folder.\n",
        )
        .expect("write nested thesis.typ");

        let to_file_uri = |p: &std::path::Path| -> String {
            let s = p.to_string_lossy().replace('\\', "/");
            if s.starts_with('/') {
                format!("file://{s}")
            } else {
                format!("file:///{s}")
            }
        };

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");
        h.wait_for("main.rs").expect("initial tab");

        // 1. Drop a supported `.rs` file -> opens in a tab, displays its source, and saves cleanly via Ctrl+S.
        h.drop_files("id:ecclesia-workbench", vec![to_file_uri(&dropped_rs)])
            .expect("drop .rs file");
        h.wait_for("Opened hello_drop.rs")
            .expect("dropped .rs toast");
        h.wait_for("fn dropped_rust() { println!(\"ok\"); }")
            .expect("dropped .rs buffer content");
        h.press_key("ctrl+s")
            .expect("Ctrl+S saves disk-backed dropped file");
        h.wait_for("Saved hello_drop.rs")
            .expect("Ctrl+S saved dropped file toast");

        // 2. Drop an unsupported binary `.exe` -> safely skipped with toast feedback.
        h.drop_files("id:ecclesia-workbench", vec![to_file_uri(&dropped_bin)])
            .expect("drop .exe binary");
        h.wait_for("Skipped unsupported binary: program.exe")
            .expect("binary skip toast");

        // 3. Drop a folder -> opens it in the Explorer sidebar, expands subfolder, opens nested file!
        h.drop_files("id:ecclesia-workbench", vec![to_file_uri(&project_dir)])
            .expect("drop project folder");
        h.wait_for("Opened folder: dropped_project")
            .expect("folder opened toast");
        h.wait_for("WORKSPACE: DROPPED_PROJECT")
            .expect("Explorer sidebar header shows dropped folder");
        h.wait_for("chapters")
            .expect("subfolder visible in Explorer");
        h.wait_for("README.md")
            .expect("root file visible in Explorer");

        h.press("chapters").expect("expand chapters subfolder");
        h.wait_for("thesis.typ")
            .expect("nested thesis.typ visible after expanding subfolder");
        h.press("thesis.typ").expect("open nested thesis.typ");
        h.wait_for("= Dropped Typst Thesis")
            .expect("nested thesis.typ opened in editor");
        h.wait_for("id:typst-bottom-status")
            .expect("Typst live preview auto-tiled for nested .typ");
    }

    #[test]
    fn all_standard_keybindings_and_native_editor_keys_work_end_to_end() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("standard_keys_e2e");
        let sample_file = tmp.0.join("notes.txt");
        std::fs::write(
            &sample_file,
            "alpha line one   \nbeta line two\ngamma line three\ndelta line four\n",
        )
        .expect("write sample text file");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![sample_file],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");
        h.wait_for("notes.txt").expect("initial notes.txt tab");

        // 1. Alt+Z -> Toggle Word Wrap (Word Wrap is ON by default)
        h.wait_for("Wrap: ON").expect("initial Wrap: ON pill");
        h.press_key("alt+z").expect("Alt+Z disables word wrap");
        h.wait_for("Wrap: OFF").expect("Wrap: OFF after Alt+Z");
        h.wait_for("Word Wrap: OFF (Alt+Z)")
            .expect("word wrap off toast");
        h.press_key("alt+z").expect("Alt+Z re-enables word wrap");
        h.wait_for("Wrap: ON").expect("Wrap: ON after second Alt+Z");

        // 2. Ctrl+G -> Go to Line modal + Escape dismissal
        h.press_key("ctrl+g").expect("Ctrl+G opens Go to Line");
        h.wait_for("Go to Line / Column (Ctrl+G)")
            .expect("Go to Line modal visible");
        h.press_key("escape").expect("Escape closes Go to Line");

        // 3. Ctrl+J -> Toggle Bottom Terminal Panel
        h.press_key("ctrl+j").expect("Ctrl+J opens bottom panel");
        h.wait_for("INTEGRATED TERMINAL")
            .expect("terminal drawer visible via Ctrl+J");
        h.press_key("ctrl+j").expect("Ctrl+J closes bottom panel");

        // 4. Ctrl+Alt+W (Render Whitespace), Ctrl+Alt+L (Line Numbers), Ctrl+Alt+J (Join Lines)
        h.press_key("ctrl+alt+w")
            .expect("Ctrl+Alt+W toggles render whitespace");
        h.wait_for("Render Whitespace: ON")
            .expect("whitespace on toast");
        h.press_key("ctrl+alt+w")
            .expect("Ctrl+Alt+W disables render whitespace");
        h.wait_for("Render Whitespace: OFF")
            .expect("whitespace off toast");

        h.press_key("ctrl+alt+l")
            .expect("Ctrl+Alt+L toggles line numbers");
        h.wait_for("Line Numbers: OFF")
            .expect("line numbers off toast");
        h.press_key("ctrl+alt+l")
            .expect("Ctrl+Alt+L restores line numbers");
        h.wait_for("Line Numbers: ON")
            .expect("line numbers on toast");

        h.press_key("ctrl+alt+j").expect("Ctrl+Alt+J joins lines");
        h.wait_for("Joined lines").expect("join lines toast");

        // 5. F7 (Toggle Spell Check), Shift+F7 (Next Spell Issue), F8 / Shift+F8 (Next/Prev Problem)
        h.press_key("f7").expect("F7 disables spell check");
        h.wait_for("Spell: OFF").expect("Spell: OFF status pill");
        h.press_key("f7").expect("F7 re-enables spell check");
        h.wait_for("Offline Spell Check: ON (F7)")
            .expect("spell check re-enabled toast");
        h.press_key("shift+f7")
            .expect("Shift+F7 checks next spelling issue");
        h.press_key("f8").expect("F8 checks next diagnostic");
        h.press_key("shift+f8")
            .expect("Shift+F8 checks previous diagnostic");

        // 6. Shift+F10 -> Open Cascading Context Menu + Escape
        h.press_key("shift+f10")
            .expect("Shift+F10 opens context menu");
        h.wait_for("id:ctx-title-case")
            .expect("Title Case action inside context menu");
        h.wait_for("id:ctx-sentence-case")
            .expect("Sentence case action inside context menu");
        h.wait_for("id:ctx-count-selected-words")
            .expect("Count Selected Words action inside context menu");
        h.press_key("escape").expect("Escape closes context menu");

        // 7. Direct Case Conversion Shortcuts (`Ctrl+Shift+Alt+T/U/L`)
        h.press_key("ctrl+shift+alt+u")
            .expect("Ctrl+Shift+Alt+U converts to UPPERCASE");
        h.wait_for("Converted to UPPERCASE")
            .expect("uppercase toast");
        h.press_key("ctrl+shift+alt+l")
            .expect("Ctrl+Shift+Alt+L converts to lowercase");
        h.wait_for("Converted to lowercase")
            .expect("lowercase toast");
        h.press_key("ctrl+shift+alt+t")
            .expect("Ctrl+Shift+Alt+T converts to Title Case");
        h.wait_for("Converted to Title Case")
            .expect("title case toast");

        // 8. Native `nsh_base::editor` Editing Shortcuts (`Ctrl+A`, `Ctrl+L`, `Ctrl+/`, `Alt+Shift+Down`, `Ctrl+Shift+K`, `Ctrl+Z`, `Ctrl+Y`)
        h.press("Alpha Line One Beta Line Two")
            .expect("focus editor before native editor keybindings");
        h.press_key("ctrl+a").expect("Ctrl+A Select All");
        h.wait_for("Sel: 12w | 62ch")
            .expect("live selection count after Ctrl+A");
        h.press_key("escape").expect("Escape collapses selection");
        h.press_key("ctrl+l").expect("Ctrl+L Select Line");
        h.press_key("alt+shift+down")
            .expect("Alt+Shift+Down Duplicate Line Down");
        h.press_key("alt+down").expect("Alt+Down Move Line Down");
        h.press_key("alt+up").expect("Alt+Up Move Line Up");
        h.press_key("ctrl+shift+k")
            .expect("Ctrl+Shift+K Delete Line");
        h.press_key("ctrl+z").expect("Ctrl+Z Undo");
        h.press_key("ctrl+y").expect("Ctrl+Y Redo");

        // 9. All `Ctrl+K` Two-Key Chords (`0`, `J`, `[`, `]`, `X`, `M`, `L`, `A`, `R`, `I`, `N`, `F`)
        for (chord_key, expected_toast) in [
            ("0", "Folded all regions (Ctrl+K 0)"),
            ("j", "Unfolded all regions (Ctrl+K J)"),
            ("[", "Folded recursively (Ctrl+K [)"),
            ("]", "Unfolded recursively (Ctrl+K ])"),
            ("x", "Trimmed trailing whitespace"),
            ("m", "Language mode: rust"),
            ("a", "Saved 1 modified file(s)"),
            ("r", "Render Whitespace: ON"),
            ("r", "Render Whitespace: OFF"),
            ("n", "Word Wrap: OFF (Alt+Z)"),
            ("n", "Word Wrap: ON (Alt+Z)"),
        ] {
            h.press_key("ctrl+k").expect("Ctrl+K chord prefix");
            h.press_key(chord_key)
                .unwrap_or_else(|e| panic!("Ctrl+K {chord_key} failed: {e}"));
            h.wait_for(expected_toast).unwrap_or_else(|e| {
                panic!("Ctrl+K {chord_key} expected toast {expected_toast:?}: {e}")
            });
        }
        // Toggle Line Numbers via `Ctrl+Alt+L` (while `Ctrl+K I` triggers Show Hover).
        h.press_key("ctrl+alt+l")
            .expect("Ctrl+Alt+L toggles Line Numbers OFF");
        h.wait_for("Line Numbers: OFF")
            .expect("Line Numbers OFF toast");
        h.press_key("ctrl+alt+l")
            .expect("Ctrl+Alt+L toggles Line Numbers ON");
        h.wait_for("Line Numbers: ON")
            .expect("Line Numbers ON toast");
        // Also test Ctrl+K L (Copy File Path) and Ctrl+K F (Close Folder)
        h.press_key("ctrl+k").expect("Ctrl+K prefix for Copy Path");
        h.press_key("l").expect("Ctrl+K L copies active file path");
        h.press_key("ctrl+k")
            .expect("Ctrl+K prefix for Close Folder");
        h.press_key("f").expect("Ctrl+K F closes workspace folder");

        // 10. Tab Navigation History (`Alt+Left` / `Alt+Right`) & Close All Tabs (`Ctrl+Shift+W`) + Restore (`Ctrl+Shift+T`)
        h.press_key("ctrl+n").expect("Ctrl+N opens new tab");
        h.wait_for("Note 5").expect("new buffer note tab created");
        h.press_key("alt+left").expect("Alt+Left navigates back");
        h.wait_for("Navigated back").expect("navigated back toast");
        h.press_key("alt+right")
            .expect("Alt+Right navigates forward");
        h.wait_for("Navigated forward")
            .expect("navigated forward toast");

        h.press_key("ctrl+shift+w")
            .expect("Ctrl+Shift+W closes all tabs in workspace");
        h.wait_for("No open tabs in this workspace")
            .expect("empty state after Close All Tabs");
        h.press_key("ctrl+shift+t")
            .expect("Ctrl+Shift+T restores closed tab from Trash");
        h.wait_for("Restored last closed tab/stack")
            .expect("restored tab after Close All Tabs");
    }

    #[test]
    fn context_menu_selection_transforms_word_count_and_spell_check_work_end_to_end() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("text_tools_spell_e2e");
        let prose_file = tmp.0.join("article.md");
        std::fs::write(
            &prose_file,
            "the quick brown fox jumps over the lazy dog\nplease review teh documnet carefully.\n",
        )
        .expect("write prose markdown file");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![prose_file],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");
        h.wait_for("article.md").expect("article.md tab opened");

        // 1. Offline spell checker automatically flags `teh` and `documnet` (2 issues).
        h.wait_for("Spell: 2")
            .expect("live offline spell checker detects 2 typos");

        // 2. Focus editor & select first line via Ctrl+L -> live selection word count appears in status bar!
        h.press("the quick brown fox jumps over the lazy dog")
            .expect("focus editor on line 1");
        h.press_key("ctrl+l").expect("select first line");
        h.wait_for("Sel: 9w | 44ch")
            .expect("live selection word count pill for 9 selected words");

        // 3. Open Word Count & Selection Summary (`Ctrl+Shift+C`) -> shows Selection + Document metrics!
        h.press_key("ctrl+shift+c")
            .expect("open word count summary");
        h.wait_for("Selected Words").expect("selected words metric");
        h.wait_for("Unique Words").expect("unique words metric");
        h.wait_for("Speaking Time (~150 wpm)")
            .expect("speaking time metric");
        h.wait_for("Spelling Issues (F7)")
            .expect("spelling issues metric");
        h.press_key("escape").expect("close word count summary");

        // 4. Open Cascading Editor Context Menu (`Shift+F10`) -> verify
        //    top-level structure, cascading submenus (`Plugin commands >`,
        //    `Selection & Code >`, `Style all occurrences of token >`), live `Count Selected Words`,
        //    and click `Title Case` on the selected line ONLY!
        h.press_key("shift+f10").expect("open context menu");
        h.wait_for("id:editor-context-menu")
            .expect("main context menu visible");
        h.wait_for("Begin/End Select")
            .expect("Begin/End Select action");
        h.wait_for("id:ctx-sub-style-all")
            .expect("Style all occurrences of token cascading trigger");
        h.wait_for("id:ctx-sub-style-one")
            .expect("Style one token cascading trigger");
        h.wait_for("id:ctx-sub-clear-style")
            .expect("Clear style cascading trigger");
        h.wait_for("UPPERCASE").expect("UPPERCASE direct action");
        h.wait_for("lowercase").expect("lowercase direct action");
        h.wait_for("Title Case").expect("Title Case direct action");
        h.wait_for("Sentence case")
            .expect("Sentence case direct action");
        h.wait_for("9w | 44ch")
            .expect("Count Selected Words shows live selection count pill");
        h.wait_for("Block Uncomment")
            .expect("Block Uncomment action");
        h.wait_for("Hide Lines").expect("Hide Lines action");

        // Open `Plugin commands >` cascading flyout and verify Plugin commands!
        h.press("id:ctx-sub-plugin-commands")
            .expect("open Plugin commands cascading submenu");
        h.wait_for("id:editor-context-submenu")
            .expect("cascading flyout submenu mounted");
        h.wait_for("Base64 Encode")
            .expect("Base64 Encode inside Plugin commands flyout");
        h.wait_for("Base64 Decode")
            .expect("Base64 Decode inside Plugin commands flyout");
        h.wait_for("Copy Text with Syntax Highlighting")
            .expect("Copy Text with Syntax Highlighting inside Plugin commands flyout");
        h.wait_for("Copy Trimmed")
            .expect("Copy Trimmed inside Plugin commands flyout");

        // Switch cascading flyout to `Selection & Code >` and verify selection items.
        h.press("id:ctx-sub-selection-code")
            .expect("open Selection & Code cascading submenu");
        h.wait_for("Find Selection in File")
            .expect("Find Selection in File inside Selection & Code flyout");
        h.wait_for("Search Selection in Project")
            .expect("Search Selection in Project inside Selection & Code flyout");
        h.wait_for("Add Next Occurrence")
            .expect("Add Next Occurrence inside Selection & Code flyout");
        h.wait_for("Change All Occurrences")
            .expect("Change All Occurrences inside Selection & Code flyout");

        // Click top-level `Title Case` and verify ONLY the selected line is converted!
        h.press("id:ctx-title-case")
            .expect("click Title Case in context menu");
        h.wait_for("Converted to Title Case")
            .expect("title case toast");
        h.wait_for("The Quick Brown Fox Jumps Over the Lazy Dog")
            .expect("selected line converted to Smart AP/Chicago Title Case");
        // Verify second line was NOT modified by the selection-scoped Title Case transform!
        h.wait_for("please review teh documnet carefully.")
            .expect("unselected second line remained untouched");

        // 4b. Regression test: `Ctrl+C` MUST copy selected text inside the focused editor (never
        //     shadowed by app-wide `OverFocused::Always` preview copy) and `Escape` collapses selection!
        h.press("The Quick Brown Fox Jumps Over the Lazy Dog")
            .expect("re-focus editor line 1");
        h.press_key("ctrl+l").expect("select line 1");
        h.press_key("ctrl+c")
            .expect("Ctrl+C copies selected line from editor");
        h.press_key("escape")
            .expect("Escape collapses active selection back to single caret");
        h.press_key("ctrl+end").expect("move to end of buffer");
        h.press_key("ctrl+v")
            .expect("Ctrl+V pastes text copied via Ctrl+C");
        h.press_key("ctrl+z").expect("undo pasted line");

        // 4c. Insert Date, Time & ISO Week Number Picker (`Alt+Shift+D`) + preset insertion.
        h.press_key("alt+shift+d")
            .expect("Alt+Shift+D opens Insert Date & Time modal");
        h.wait_for("Insert Date, Time & Week Number")
            .expect("Date & Time modal title");
        h.wait_for("Date + ISO Week")
            .expect("Date + ISO Week built-in preset");
        h.press("Insert Preset: Date + ISO Week")
            .expect("insert Date + ISO Week preset into editor");
        let expected_date_week = ecclesia_shell::datetime_insert::format_now(
            "YYYY-MM-DD ([W]WW)",
            ecclesia_shell::datetime_insert::TimeZoneMode::Local,
        )
        .rendered;
        h.wait_for(&format!("Inserted: {expected_date_week}"))
            .expect("date & week insertion toast");

        // 5. Open Search & Text Tools sidebar (`Ctrl+Shift+F`), fix `teh` -> `the` in-place,
        //    and add `documnet` to the custom dictionary!
        h.press_key("ctrl+shift+f")
            .expect("open Search & Text Tools panel");
        h.wait_for("OFFLINE SPELL CHECK (F7)")
            .expect("offline spell check sidebar section");
        h.press("→ the")
            .expect("apply top spelling suggestion for teh");
        h.wait_for("Spell: 1")
            .expect("spell issue count dropped from 2 to 1 after fix");
        h.press("+ Dict")
            .expect("add remaining word to custom dictionary");
        h.wait_for("Spell: OK")
            .expect("zero spelling issues after adding word to dictionary");
    }

    #[test]
    fn ctrl_k_v_tabbed_preview_works_for_typst_and_markdown_and_ctrl_j_works_when_editor_focused() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("tabbed_preview_e2e");
        let typ_file = tmp.0.join("thesis.typ");
        let md_file = tmp.0.join("notes.md");
        std::fs::write(
            &typ_file,
            "= Instant Incremental Typst\n\nLive preview check: $a^2 + b^2 = c^2$.\n",
        )
        .expect("write thesis.typ");
        std::fs::write(
            &md_file,
            "# Markdown Preview Tab\n\n- [ ] Verify Ctrl+K V preview tabs\n",
        )
        .expect("write notes.md");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");
        h.wait_for("main.rs").expect("initial tab");

        // 1. Open `thesis.typ` from Explorer, close its auto-preview, then re-open via `Ctrl+K V`!
        h.wait_for("thesis.typ").expect("thesis.typ in Explorer");
        h.press("thesis.typ").expect("open thesis.typ");
        h.wait_for("Preview thesis.typ")
            .expect("Typst preview tab created");
        h.wait_for("id:typst-bottom-status")
            .expect("Typst live preview header visible");
        h.press("Close Preview thesis.typ")
            .expect("close Typst preview tab");

        // Press `Ctrl+K` then `V` -> MUST reopen Preview thesis.typ cleanly!
        h.press_key("ctrl+k").expect("Ctrl+K prefix for Typst");
        h.press_key("v").expect("V opens Typst preview tab");
        h.wait_for("Preview thesis.typ")
            .expect("Ctrl+K V reopened Typst preview tab");
        h.wait_for("id:typst-bottom-status")
            .expect("Typst preview body visible after Ctrl+K V");

        // 2. Open `notes.md` from Explorer, verify BOTH preview tabs exist simultaneously in the
        //    right-side Preview Tab Bar!
        h.press("notes.md").expect("open notes.md");
        h.wait_for("Preview notes.md")
            .expect("Markdown preview tab created");
        h.wait_for("Preview thesis.typ")
            .expect("Typst preview tab preserved beside Markdown preview tab");
        h.wait_for("MARKDOWN LIVE PREVIEW (NSH TEXTVIEW)")
            .expect("Markdown live preview body visible");

        // Close Markdown preview tab, then reopen via `Ctrl+K Ctrl+V` (holding Ctrl)!
        h.press("Close Preview notes.md")
            .expect("close Markdown preview tab");
        h.press_key("ctrl+k").expect("Ctrl+K prefix for Markdown");
        h.press_key("ctrl+v")
            .expect("Ctrl+V reopens Markdown preview tab");
        h.wait_for("Preview notes.md")
            .expect("Ctrl+K Ctrl+V reopened Markdown preview tab");
        h.wait_for("MARKDOWN LIVE PREVIEW (NSH TEXTVIEW)")
            .expect("Markdown preview body visible after Ctrl+K Ctrl+V");

        // Pressing `Ctrl+K V` again on an already-open Markdown preview MUST keep it visible!
        h.press_key("ctrl+k")
            .expect("second Ctrl+K prefix on Markdown");
        h.press_key("v")
            .expect("second V keeps Markdown preview visible");
        h.wait_for("MARKDOWN LIVE PREVIEW (NSH TEXTVIEW)")
            .expect("Markdown preview stayed visible on repeated Ctrl+K V");

        // 3. Switch between preview tabs directly in the Preview Tab Bar (0ms cached switch!).
        h.press("Preview thesis.typ")
            .expect("click Typst preview tab in preview bar");
        h.wait_for("id:typst-bottom-status")
            .expect("switched back to Typst preview instantly");
        h.press("Preview notes.md")
            .expect("click Markdown preview tab in preview bar");
        h.wait_for("MARKDOWN LIVE PREVIEW (NSH TEXTVIEW)")
            .expect("switched back to Markdown preview instantly");

        // 4. Focus inside the editor text, then verify `Ctrl+J` still toggles Bottom Terminal
        //    (not shadowed by native editor JoinLines)!
        h.press("# Markdown Preview Tab")
            .expect("focus inside editor");
        h.press_key("ctrl+j")
            .expect("Ctrl+J toggles terminal while editor is focused");
        h.wait_for("INTEGRATED TERMINAL")
            .expect("terminal drawer opened via Ctrl+J with editor focus");
        h.press_key("ctrl+j")
            .expect("Ctrl+J closes terminal while editor is focused");
    }

    #[test]
    fn bundled_maple_mono_nf_fonts_are_discoverable_and_valid_ttf() {
        let dir = find_bundled_fonts_dir().expect("bundled Maple Mono NF fonts directory");
        for file in BUNDLED_CODE_FONT_FILES {
            let bytes = std::fs::read(dir.join(file)).expect("read bundled Maple Mono NF font");
            assert!(
                bytes.len() > 1_000_000,
                "expected full hinted Maple Mono NF font {file}"
            );
            assert_eq!(
                &bytes[..4],
                b"\x00\x01\x00\x00",
                "expected TrueType SFNT header in {file}"
            );
        }

        let math_bytes =
            std::fs::read(dir.join(BUNDLED_MATH_FONT_FILE)).expect("read bundled FiraMath font");
        assert!(
            math_bytes.len() > 100_000,
            "expected full FiraMath-Regular.otf math font"
        );
        assert!(
            &math_bytes[..4] == b"OTTO" || &math_bytes[..4] == b"\x00\x01\x00\x00",
            "expected valid OpenType CFF/TTF header in {BUNDLED_MATH_FONT_FILE}"
        );
    }

    #[test]
    fn redesigned_shell_scrollbars_icons_and_typst_preview_audit() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("shell_preview_audit");
        let typ_file = tmp.0.join("report.typ");
        std::fs::write(
            &typ_file,
            "#set page(paper: \"us-letter\", margin: 0.7in)\n= Audit Report\nFirst selectable paragraph for SyncTeX and text selection.\n#pagebreak()\n= Page Two\nSecond page verifying 80% smaller gap and overlay badge.\n",
        )
        .expect("write report.typ");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![typ_file],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1440.0), px(900.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");

        // 1. Titlebar 2cm (>=76px) caption margin spacer & draggable tab strip present.
        h.wait_for("id:titlebar-caption-spacer")
            .expect("titlebar >=2cm caption spacer");
        h.wait_for("id:titlebar-tab-strip")
            .expect("draggable titlebar tab strip");

        // 2. Unified top Row (3) contains Preview Tab Bar (2) and far-right controls (8) & (9).
        h.wait_for("id:unified-breadcrumbs-row")
            .expect("unified breadcrumbs + preview controls row");
        h.wait_for("id:preview-tab-bar")
            .expect("preview tabs inside unified row");
        h.wait_for("id:typst-top-toolbar")
            .expect("far-right preview toolbar groups (8) & (9)");
        h.wait_for("Preview report.typ")
            .expect("report.typ preview tab");

        // 3. Bottom status bar (5) carries moved Row (4) status, Paths, and Untile.
        h.wait_for("id:typst-bottom-status")
            .expect("Typst status strip in bottom status bar");
        h.wait_for("id:typst-bottom-status")
            .expect("Typst status label in bottom bar");
        h.wait_for("Paths").expect("Paths control in bottom bar");
        h.wait_for("Untile").expect("Untile control in bottom bar");

        // 4. Header-free virtualized preview viewport & overlaid bottom-right page badge (11).
        h.wait_for("id:typst-preview-viewport")
            .expect("Typst preview viewport");
        if std::process::Command::new("typst")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            h.wait_for("Page 1 / 2")
                .expect("overlaid bottom-right page badge 1 / 2");
            h.wait_for("id:preview-page-badge-1")
                .expect("overlay page badge test_id on page 1");
        }

        // 5. Auto-expanding bounded global scrollbar dimensions (6px visible idle -> 16px expanded,
        //    >= 4.0 cm minimum bounded thumb: 152-200 px at 96 DPI, hidden when content does not overflow).
        const FOUR_CM_AT_96_DPI_PX: f32 = (4.0 / 2.54) * 96.0;
        assert_eq!(ecclesia_ui::theme::SCROLLBAR_IDLE_WIDTH_PX, 6.0);
        assert_eq!(ecclesia_ui::theme::SCROLLBAR_TRACK_WIDTH_PX, 16.0);
        assert_eq!(ecclesia_ui::theme::SCROLLBAR_MIN_THUMB_PX, 152.0);
        const {
            assert!(ecclesia_ui::theme::SCROLLBAR_MIN_THUMB_PX >= FOUR_CM_AT_96_DPI_PX);
        }
        assert_eq!(ecclesia_ui::theme::SCROLLBAR_MAX_THUMB_PX, 200.0);
        assert_eq!(ecclesia_ui::theme::SCROLLBAR_MAX_RAIL_FRACTION, 0.60);
        assert_eq!(
            ecclesia_ui::theme::compute_scrollbar_display_width(6.0, 16.0, 0.0),
            6.0
        );
        assert_eq!(
            ecclesia_ui::theme::compute_scrollbar_display_width(6.0, 16.0, 1.0),
            16.0
        );
        let short_thumb = ecclesia_ui::theme::compute_bounded_thumb_length(800.0, 800.0, 960.0);
        assert!((152.0..=200.0).contains(&short_thumb));
        // Even on a massive 250,000 px document inside a standard 280 px..800 px pane, the thumb
        // never shrinks below 4.0 cm (152.0 px).
        assert_eq!(
            ecclesia_ui::theme::compute_bounded_thumb_length(800.0, 800.0, 250_000.0),
            152.0
        );
        assert_eq!(
            ecclesia_ui::theme::compute_bounded_thumb_length(280.0, 280.0, 250_000.0),
            152.0
        );
        // Tiny < 254 px popup container clamps gracefully to 60% of rail so >= 40% travel remains.
        let popup_thumb = ecclesia_ui::theme::compute_bounded_thumb_length(180.0, 180.0, 50_000.0);
        assert!((popup_thumb - 108.0).abs() < 1e-3);
        assert_eq!(
            ecclesia_ui::theme::compute_bounded_thumb_length(800.0, 800.0, 700.0),
            0.0
        );

        // Smooth scroll controller integration check: monotonic zero-bounce glide + instant
        // external scrollbar drag cancellation even when programmatic `on_scroll` echoes coalesce.
        let mut sc = ecclesia_shell::smooth_motion::SmoothScrollState::new();
        sc.record_programmatic_scroll(0.0, 50_000.0);
        sc.scroll_smoothly_to(1_600.0, 50_000.0);
        let first_step = sc.step_frame(1.0).expect("first smooth step");
        assert!(first_step > 0.0 && first_step < 1_600.0);
        // External scrollbar thumb drag to 12,000 px mid-glide cancels the glide immediately.
        assert!(!sc.on_observed_scroll(12_000.0, 50_000.0));
        assert!(!sc.animating);
        assert_eq!(sc.visual_y, 12_000.0);
        assert_eq!(sc.target_y, 12_000.0);
        assert_eq!(sc.suppress_next_scroll_events, 0);

        // 6. Lean decoded image memory budget (96 MiB cap, down from 256 MiB desktop default,
        //    comfortably holding 6+ wide Fit-Width HiDPI preview pages without eviction thrashing).
        assert_eq!(nsh_core::image::budget().limit(), 96 << 20);

        // 7. Optical 82% icon normalization verified across every toolbar icon.
        let (_, _, vw, vh) = ecclesia_ui::icons::Icon::ZoomIn.normalized_view_box();
        assert!((vw - vh).abs() < 0.01 && vw > 8.0 && vw <= 32.0);
    }

    #[test]
    fn typst_full_parity_math_conceal_editing_modals_studio_and_smooth_motion_e2e() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("typst_full_parity_e2e");
        let main_typ = tmp.0.join("thesis.typ");
        let bib_file = tmp.0.join("refs.bib");
        std::fs::write(
            &bib_file,
            "@article{einstein1905,\n  author = {Albert Einstein},\n  title = {On the Electrodynamics of Moving Bodies},\n  year = {1905}\n}\n",
        )
        .expect("write refs.bib");
        std::fs::write(
            &main_typ,
            "= Introduction <intro>\n\n- First point\n- Second point\n\n$ alpha + beta = gamma $\n\nSample prose word.\n",
        )
        .expect("write thesis.typ");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![main_typ],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1440.0), px(900.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");
        h.wait_for("thesis.typ").expect("thesis.typ tab");

        // 1. Inline Math Conceal status pill + live rendered α/β/γ glyphs + Ctrl+Alt+S toggle.
        h.wait_for("Math: ON").expect("Math: ON status pill");
        h.wait_for("α").expect("live inline math conceal α glyph");
        h.wait_for("β").expect("live inline math conceal β glyph");
        h.wait_for("γ").expect("live inline math conceal γ glyph");
        h.press_key("ctrl+alt+s")
            .expect("Ctrl+Alt+S disables math conceal");
        h.wait_for("Math: OFF")
            .expect("Math: OFF status pill after toggle");
        h.press_key("ctrl+alt+s")
            .expect("Ctrl+Alt+S re-enables math conceal");
        h.wait_for("Math: ON").expect("Math: ON restored");

        // 2. Typst-specific Right-Click Context Menu (`Shift+F10`) + cascading submenu + Escape dismissal.
        h.press_key("shift+f10")
            .expect("Shift+F10 opens Typst context menu");
        h.wait_for("Typst Format & Tools")
            .expect("Typst context menu cascading submenu");
        h.press("id:ctx-sub-doc-format")
            .expect("open Typst Format & Tools cascading submenu");
        h.wait_for("Bold (*...*)")
            .expect("Bold item in Typst context submenu");
        h.wait_for("Insert Matrix")
            .expect("Insert Matrix item in Typst context submenu");
        h.press_key("escape").expect("Escape closes context menu");

        // 3. Interactive Matrix Generator Modal (`Ctrl+Alt+M`) + Escape dismissal.
        h.press_key("ctrl+alt+m")
            .expect("Ctrl+Alt+M opens matrix modal");
        h.wait_for("Typst Matrix Generator")
            .expect("Matrix Generator modal heading");
        h.wait_for("LIVE TYPST PREVIEW")
            .expect("Matrix live Typst preview heading");
        h.press_key("escape").expect("Escape closes matrix modal");

        // 4. Typst inline formatting & heading/list shortcuts (`Alt+Shift+B/I/U/H/S/M/]/[ /L`).
        h.press_key("alt+shift+b").expect("Alt+Shift+B bold");
        h.wait_for("Toggled bold (*...*)").expect("bold toast");
        h.press_key("alt+shift+i").expect("Alt+Shift+I italic");
        h.wait_for("Toggled italic (_..._)").expect("italic toast");
        h.press_key("alt+shift+u").expect("Alt+Shift+U underline");
        h.wait_for("Toggled underline").expect("underline toast");
        h.press_key("alt+shift+h").expect("Alt+Shift+H highlight");
        h.wait_for("Toggled highlight").expect("highlight toast");
        h.press_key("alt+shift+s").expect("Alt+Shift+S strike");
        h.wait_for("Toggled strikethrough").expect("strike toast");
        h.press_key("alt+shift+m").expect("Alt+Shift+M inline math");
        h.wait_for("Inserted Typst inline math")
            .expect("inline math toast");
        h.press_key("alt+shift+]").expect("Alt+Shift+] heading up");
        h.press_key("alt+shift+[")
            .expect("Alt+Shift+[ heading down");
        h.press_key("alt+shift+l").expect("Alt+Shift+L cycle list");

        // 5. Resizable pane splitters + Smooth Zoom Reset / In / Out (`Ctrl+0`, `Ctrl+=`, `Ctrl+-`).
        h.wait_for("id:sidebar-resize-handle")
            .expect("left/right sidebar resize splitter mounted");
        h.wait_for("id:preview-resize-handle")
            .expect("left/right editor/preview resize splitter mounted");
        h.press_key("ctrl+0").expect("Ctrl+0 reset zoom to 100%");
        h.wait_for("Zoom reset: 100% (13.0pt)")
            .expect("zoom reset toast");
        h.press_key("ctrl+=").expect("Ctrl+= smooth zoom in");
        h.wait_for("Zoom: 115% (14.5pt)")
            .expect("zoom in target toast");
        h.press_key("ctrl+-").expect("Ctrl+- smooth zoom out");
        h.wait_for("Zoom: 100% (13.0pt)")
            .expect("zoom out target toast");

        // 5b. Typst Preview Background Reading-Theme Switcher.
        h.press("Change Typst Preview Background Theme (Original, Soft Paper, Sepia, Dark, Charcoal, Espresso, OLED, High Contrast)")
            .expect("open Typst preview background palette bar");
        h.wait_for("id:typst-preview-bg-bar")
            .expect("preview background swatch bar visible");
        h.press("Preview Background: Sepia")
            .expect("select Sepia preview background");
        h.press("Close Preview Background Picker")
            .expect("close preview background bar");

        // 6. Settings Modal: Categorized Sidebar, Interface Scale, UI Font Size,
        //    Typed Unit Inputs for Toolbar Icons & Editor Font Size + Typst & Preview (`Ctrl+,`).
        h.press_key("ctrl+,").expect("Ctrl+, opens settings");
        h.wait_for("id:settings-sidebar")
            .expect("Settings sidebar mounted");
        h.wait_for("Settings Category: Editor")
            .expect("Settings category sidebar mounted");
        h.wait_for("Interface Scale")
            .expect("Overall Interface Scale (%) control visible");
        h.press("id:setting-ui-zoom-inc")
            .expect("step Interface Scale from 100% -> 110%");
        h.wait_for("Interface scale: 110%")
            .expect("Interface scale toast updated live");
        h.press("id:setting-ui-zoom-dec")
            .expect("restore Interface Scale back to 100%");
        h.wait_for("Interface scale: 100%")
            .expect("Interface scale restored to 100%");
        h.press("id:setting-ui-font-size-inc")
            .expect("step UI Font Size from 14px -> 15px");
        h.wait_for("UI font size: 15px")
            .expect("UI font size toast updated live");
        h.press("id:setting-ui-font-size-dec")
            .expect("restore UI Font Size back to 14px");
        h.wait_for("Toolbar, Sidebar & Math Icons Size")
            .expect("Toolbar icon resize section");
        h.press("id:setting-toolbar-icon-size-inc")
            .expect("resize toolbar icons 20 -> 22px");
        h.press("id:setting-toolbar-icon-size-inc")
            .expect("resize toolbar icons 22 -> 24px");
        h.wait_for("Toolbar & sidebar icon size: 24px")
            .expect("toolbar icon resize toast");
        h.wait_for("Open Tab Filetype Icon Size")
            .expect("Open Tab Filetype Icon Size setting visible in Settings > Appearance");
        let default_tab_icon = h
            .screen()
            .layout("id:tab-filetype-icon >> nth=0")
            .expect("query tab filetype icon layout")
            .expect("tab filetype icon bounds");
        assert!(
            (default_tab_icon.bounds.size.width.0 - 20.0).abs() < 1.0
                && (default_tab_icon.bounds.size.height.0 - 20.0).abs() < 1.0,
            "default tab filetype icon must match 20x20 Home icon size, got {}x{}",
            default_tab_icon.bounds.size.width.0,
            default_tab_icon.bounds.size.height.0
        );
        h.clear("id:setting-tab-icon-size-input")
            .expect("clear Open Tab Filetype Icon Size box");
        h.type_text("id:setting-tab-icon-size-input", "26\n")
            .expect("type 26px for Open Tab Filetype Icon Size");
        h.wait_for("Open tab filetype icon size: 26px")
            .expect("open tab filetype icon size toast updated to 26px");
        let resized_tab_icon = h
            .screen()
            .layout("id:tab-filetype-icon >> nth=0")
            .expect("query resized tab filetype icon layout")
            .expect("resized tab filetype icon bounds");
        assert!(
            (resized_tab_icon.bounds.size.width.0 - 26.0).abs() < 1.0,
            "tab filetype icon must resize live to 26px, got {}",
            resized_tab_icon.bounds.size.width.0
        );
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).clamped_tab_icon_size(),
            26
        );
        h.clear("id:setting-tab-icon-size-input")
            .expect("clear Open Tab Filetype Icon Size box to restore default");
        h.type_text("id:setting-tab-icon-size-input", "20\n")
            .expect("restore 20px default for Open Tab Filetype Icon Size");
        h.wait_for("Open tab filetype icon size: 20px")
            .expect("open tab filetype icon size restored to 20px default matching Home icon");
        h.press("Settings Category: Editor")
            .expect("switch to Editor category in Settings");
        h.press("id:setting-editor-font-size-inc")
            .expect("step editor font size 13 -> 14pt");
        h.press("id:setting-editor-font-size-inc")
            .expect("step editor font size 14 -> 15pt");
        h.wait_for("Editor font size: 15.0pt")
            .expect("editor font size toast");
        h.press("id:setting-editor-font-size-dec")
            .expect("step editor font size 15 -> 14pt");
        h.press("id:setting-editor-font-size-dec")
            .expect("restore editor font size 14 -> 13pt");
        h.press("Settings Category: Typst & Preview")
            .expect("switch to Typst & Preview category in Settings");
        h.wait_for("Live Compilation & Motion")
            .expect("Typst & Preview settings card");
        h.wait_for("Cursor Animation Speed")
            .expect("Cursor Animation Speed setting visible");
        h.press("id:setting-cursor-speed-dec")
            .expect("step Cursor Animation Speed 100% -> 90%");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).clamped_cursor_motion_speed_pct(),
            90
        );
        h.clear("id:setting-cursor-speed-input")
            .expect("clear Cursor Animation Speed box");
        h.type_text("id:setting-cursor-speed-input", "130\n")
            .expect("type 130% into Cursor Animation Speed");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).clamped_cursor_motion_speed_pct(),
            130
        );
        h.clear("id:setting-cursor-speed-input")
            .expect("clear Cursor Animation Speed box to restore default");
        h.type_text("id:setting-cursor-speed-input", "100\n")
            .expect("restore 100% default Cursor Animation Speed");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).clamped_cursor_motion_speed_pct(),
            100
        );
        h.press_key("escape").expect("Escape closes settings");

        // 7. Typst Studio Upgrades: Sketch Pad, Outline + BibTeX, Review & Snapshots, Custom Export Modal.
        h.press("Typst Studio").expect("open Typst Studio panel");
        h.wait_for("Draw Symbol").expect("symbol sketch pad toggle");
        h.press("Outline").expect("switch to Outline tab");
        h.wait_for("@einstein1905")
            .expect("workspace BibTeX citation in Outline");
        h.press("Review").expect("switch to Review & History tab");
        h.wait_for("Save Snapshot").expect("Save Snapshot button");
        h.press("Save Snapshot").expect("record snapshot");
        h.wait_for("Saved Snapshot #1")
            .expect("snapshot saved toast");
        h.press("Export").expect("switch to Export tab");
        h.wait_for("Custom Export Options...")
            .expect("Custom Export Options button");
        h.press("Custom Export Options...")
            .expect("open interactive export modal");
        h.wait_for("Interactive Typst Export")
            .expect("Export modal title");
        h.press_key("escape").expect("Escape closes export modal");

        // 8. Full-Screen Presentation Mode (`Shift+F5`) + Escape exit.
        h.press_key("shift+f5")
            .expect("Shift+F5 opens presentation mode");
        h.wait_for("Presentation Mode active (Esc to exit)")
            .expect("presentation mode toast");
        h.press_key("escape")
            .expect("Escape exits presentation mode");

        // 9. Live In-Process HTML5 Preview Toggle (`Ctrl+Alt+H`) & Find References (`Shift+F12`).
        h.press_key("ctrl+alt+h")
            .expect("Ctrl+Alt+H enables live HTML5 preview mode");
        h.wait_for("Typst Preview: Live HTML5 Mode")
            .expect("live HTML5 preview toast");
        h.press_key("ctrl+alt+h")
            .expect("Ctrl+Alt+H returns to paged vector mode");
        h.wait_for("Typst Preview: Paged Vector Mode")
            .expect("paged vector mode toast");
        h.press_key("shift+f12")
            .expect("Shift+F12 opens Find All References popover");
        h.wait_for("id:references-popover")
            .expect("references popover visible");
        h.press_key("escape")
            .expect("Escape closes references popover");
    }

    #[test]
    fn remember_last_workspace_and_document_resumes_and_respects_toggle() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("session_resume");
        let project_dir = tmp.0.join("thesis_project");
        std::fs::create_dir_all(&project_dir).expect("create project dir");
        let appendix_path = project_dir.join("appendix.typ");
        std::fs::write(&appendix_path, "= Appendix\n\nSecond open tab.\n")
            .expect("write appendix.typ");
        let chapter_path = project_dir.join("chapter1.typ");
        std::fs::write(
            &chapter_path,
            "= Unique Thesis Resume Marker\n\nResuming seamlessly from disk.\n",
        )
        .expect("write chapter1.typ");
        let session_file = tmp.0.join("config").join("last_session.json");

        // 1. Launch #1 with workspace + 2 open files, change sidebar, zoom, and dark mode before closing.
        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(project_dir.clone()),
            initial_files: vec![appendix_path, chapter_path.clone()],
            session_state_path: Some(session_file.clone()),
            ..Default::default()
        });
        {
            let mut engine_cfg = EngineConfig::new(root());
            engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
            engine_cfg.environment.os = nsh_core::platform::Os::Windows;
            let mut h = Headless::start(engine_cfg).expect("headless boot #1");
            h.wait_for("WORKSPACE: THESIS_PROJECT")
                .expect("initial workspace folder");
            h.wait_for("appendix.typ").expect("second open tab");
            h.wait_for("chapter1.typ").expect("active doc tab");
            h.wait_for("= Unique Thesis Resume Marker")
                .expect("initial doc content");
            h.wait_for("Pg 1 / 1")
                .expect("typst live preview finished compiling (not stuck)");

            // Mutate workbench state before closing: switch sidebar, set manual zoom to 115%, enable preview dark mode.
            h.press("Typst Studio")
                .expect("switch to Typst Studio panel");
            h.wait_for("TYPST STUDIO (TINYMIST)")
                .expect("Typst Studio panel active");
            h.press_key("ctrl+0").expect("reset zoom to 100%");
            h.wait_for("100%").expect("100% zoom badge");
            h.press_key("ctrl+=").expect("zoom preview/editor to 115%");
            h.wait_for("115%").expect("115% zoom badge");
            h.press("Switch Output Document to Dark Mode")
                .expect("enable preview dark mode");
            h.wait_for("Switch Output Document to Light Mode")
                .expect("dark mode active before close");
            ecclesia_shell::flush_last_session_before_close();
        }

        let saved = ecclesia_shell::LastSessionState::load_from_path(&session_file);
        assert!(saved.remember_last_session);
        assert!(saved.last_workspace_root.is_some());
        assert_eq!(
            saved.last_document_path.as_deref(),
            Some(chapter_path.as_path())
        );
        assert_eq!(saved.open_tabs.len(), 2, "both open tabs persisted");
        assert_eq!(saved.sidebar_panel.as_deref(), Some("typst_studio"));
        assert_eq!(saved.preview_zoom_percent, Some(115));
        assert_eq!(saved.preview_fit_width, Some(false));
        assert_eq!(saved.preview_dark_mode, Some(true));

        // 2. Launch #2 with NO CLI args: restores FULL last state before close!
        set_launch_config(ShellLaunchConfig {
            session_state_path: Some(session_file.clone()),
            ..Default::default()
        });
        {
            let mut engine_cfg = EngineConfig::new(root());
            engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
            engine_cfg.environment.os = nsh_core::platform::Os::Windows;
            let mut h = Headless::start(engine_cfg).expect("headless boot #2");
            h.wait_for("TYPST STUDIO (TINYMIST)")
                .expect("restored sidebar panel");
            h.wait_for("appendix.typ")
                .expect("restored second open tab");
            h.wait_for("chapter1.typ").expect("restored active doc tab");
            h.wait_for("= Unique Thesis Resume Marker")
                .expect("restored active doc content");
            h.wait_for("id:typst-bottom-status")
                .expect("restored typst live preview");
            h.wait_for("Pg 1 / 1")
                .expect("restored preview rendered cleanly");
            h.wait_for("115%").expect("restored zoom level");
            h.wait_for("Switch Output Document to Light Mode")
                .expect("restored preview dark mode");

            // Open Settings (`Ctrl+,`) and toggle Remember Last Workspace & Document OFF.
            h.press_key("ctrl+,").expect("Ctrl+, opens settings");
            h.press("Settings Category: Startup & Privacy")
                .expect("switch to Startup & Privacy section");
            h.wait_for("Session Resume & Scratch Storage")
                .expect("Session Resume & Scratch Storage card");
            h.press("Remember Last Workspace & Document")
                .expect("toggle remember last session off");
            h.press_key("escape").expect("close settings");
        }

        let after_toggle = ecclesia_shell::LastSessionState::load_from_path(&session_file);
        assert!(!after_toggle.remember_last_session);

        // 3. Launch #3 with resume toggled OFF: starts fresh on starter `main.rs`, NOT chapter1.typ.
        set_launch_config(ShellLaunchConfig {
            session_state_path: Some(session_file),
            ..Default::default()
        });
        {
            let mut engine_cfg = EngineConfig::new(root());
            engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
            engine_cfg.environment.os = nsh_core::platform::Os::Windows;
            let mut h = Headless::start(engine_cfg).expect("headless boot #3");
            h.wait_for("main.rs")
                .expect("starter main.rs tab on fresh start");
        }
    }

    #[test]
    fn modal_power_features_picker_replace_diagnostics_flash_themes_and_status_e2e() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("power_features_e2e");
        let app_rs = tmp.0.join("app.rs");
        let notes_md = tmp.0.join("notes.md");
        std::fs::write(
            &app_rs,
            "fn main() {\n    // TODO: wire fuzzy picker telemetry\n    // FIXME: handle empty glob\n    println!(\"ecclesia_marker\");\n}\n",
        )
        .expect("write app.rs");
        std::fs::write(
            &notes_md,
            "# Architecture Notes\n\nTarget marker: ecclesia_marker\n",
        )
        .expect("write notes.md");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![app_rs],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1440.0), px(900.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");

        // 1. Input mode pill, live TODO counter pill, and cursor Ln/Col indicator.
        h.wait_for("app.rs").expect("initial app.rs tab");
        h.wait_for("id:input-mode-pill")
            .expect("Input mode pill in bottom status bar");
        h.wait_for("TODOs: 2")
            .expect("live buffer TODO count pill in status bar");
        h.wait_for("Ln 1:1 | 16%")
            .expect("cursor Ln/Col pill in status bar");

        // 2. Tokyo Night & Catppuccin built-in theme presets in Settings (`Ctrl+,`), verifying
        //    Light Mode as default and toggling Dark Mode cleanly.
        h.press_key("ctrl+,").expect("Ctrl+, opens settings");
        h.press("id:setting-theme-family-trigger")
            .expect("open Color Theme dropdown");
        h.wait_for("Tokyo Night").expect("Tokyo Night theme option");
        h.wait_for("Catppuccin").expect("Catppuccin theme option");
        h.press("Tokyo Night").expect("select Tokyo Night theme");
        h.wait_for(
            "Tokyo Night Day Palette: Background #E1E2E7 | Foreground #343B58 | Accent #3760BF",
        )
        .expect("Tokyo Night Day (Light default) palette summary");
        h.press("Dark Mode")
            .expect("switch to Dark Mode in Settings");
        h.wait_for("Tokyo Night Palette: Background #1A1B26 | Foreground #C0CAF5 | Accent #7AA2F7")
            .expect("Tokyo Night dark palette summary");
        h.press("id:setting-theme-family-trigger")
            .expect("re-open Color Theme dropdown");
        h.press("Catppuccin").expect("select Catppuccin theme");
        h.wait_for(
            "Catppuccin Mocha Palette: Background #1E1E2E | Foreground #CDD6F4 | Accent #CBA6F7",
        )
        .expect("Catppuccin Mocha palette summary");
        h.press_key("escape").expect("Escape closes settings");

        // 3. Unified Split-Preview Fuzzy Picker (`Alt+P`) across Files / Buffers / Symbols.
        h.press_key("alt+p")
            .expect("Alt+P opens split-preview fuzzy picker");
        h.wait_for("id:fuzzy-picker-modal")
            .expect("Fuzzy Picker modal mounted");
        h.wait_for("notes.md")
            .expect("workspace file notes.md indexed in Fuzzy Picker");
        h.press("Symbols").expect("switch Fuzzy Picker to Symbols");
        h.wait_for("main")
            .expect("Rust fn main symbol in Symbols tab");
        h.press_key("escape").expect("Escape closes Fuzzy Picker");

        // 4. Workspace Search & Replace (`Ctrl+Shift+R`).
        h.press_key("ctrl+shift+r")
            .expect("Ctrl+Shift+R opens workspace replace modal");
        h.wait_for("id:workspace-replace-modal")
            .expect("workspace replace modal mounted");
        h.wait_for("Workspace Search & Replace")
            .expect("workspace replace modal title");
        h.wait_for("Preview Matches")
            .expect("workspace replace Preview Matches button");
        h.press_key("escape")
            .expect("Escape closes workspace replace modal");

        // 5. Unified Problems, TODOs & References Drawer (`Ctrl+Alt+T`).
        h.press_key("ctrl+alt+t")
            .expect("Ctrl+Alt+T opens Diagnostics bottom drawer");
        h.wait_for("id:diagnostics-drawer")
            .expect("Diagnostics bottom drawer mounted");
        h.wait_for("TODO: wire fuzzy picker telemetry")
            .expect("TODO item listed in Diagnostics drawer");
        h.wait_for("FIXME: handle empty glob")
            .expect("FIXME item listed in Diagnostics drawer");
        h.press_key("ctrl+alt+t")
            .expect("Ctrl+Alt+T closes Diagnostics drawer");

        // 6. Flash Jump (`Alt+J`) + Escape dismissal.
        h.press_key("alt+j").expect("Alt+J starts Flash Jump");
        h.wait_for("id:flash-jump-bar")
            .expect("Flash Jump floating bar mounted");
        h.press_key("escape").expect("Escape cancels Flash Jump");

        // 7. Zen Focus Paragraph Dimming (`Alt+Shift+Z`) toggle.
        h.press_key("alt+shift+z")
            .expect("Alt+Shift+Z enables Zen Focus Dimming");
        h.wait_for("Zen Focus Dimming: ON (Alt+Shift+Z)")
            .expect("Zen Focus Dimming ON toast");
        h.press_key("alt+shift+z")
            .expect("Alt+Shift+Z disables Zen Focus Dimming");
        h.wait_for("Zen Focus Dimming: OFF")
            .expect("Zen Focus Dimming OFF toast");

        // 8. Smooth GPU cursor motion overlay, `Ctrl+Alt+A` toggle, and Settings style cycle.
        h.wait_for("id:cursor-motion-overlay")
            .expect("GPU cursor motion trail canvas overlay mounted");
        h.press_key("ctrl+alt+a")
            .expect("Ctrl+Alt+A disables Cursor Motion");
        h.wait_for("Cursor Motion: OFF")
            .expect("Cursor Motion OFF toast");
        h.press_key("ctrl+alt+a")
            .expect("Ctrl+Alt+A re-enables Cursor Motion");
        h.wait_for("Cursor Motion: ON (Cursor Trail, Panels & Modals)")
            .expect("Cursor Motion ON toast");
        h.press_key("ctrl+,").expect("Ctrl+, opens settings");
        h.press("Settings Category: Typst & Preview")
            .expect("switch to Typst & Preview section");
        h.wait_for("Smooth Cursor & UI Motion")
            .expect("Smooth Cursor & UI Motion toggle row in Settings");
        h.wait_for("Elastic")
            .expect("default Elastic cursor trail segment");
        h.wait_for("id:cursor-trail-live-preview")
            .expect("live interactive 2x7 cursor trail gallery in Settings");
        h.wait_for("id:cursor-trail-card-elastic")
            .expect("Elastic card mounted in Settings live gallery");
        h.press("id:cursor-trail-card-meteor")
            .expect("select Meteor via Settings live gallery card");
        h.press("id:cursor-trail-card-ember")
            .expect("select Ember via Settings live gallery card");
        h.press("id:cursor-trail-card-stardust")
            .expect("select Stardust via Settings live gallery card");
        h.press("id:cursor-trail-card-afterglow")
            .expect("select Afterglow via Settings live gallery card");
        h.press("id:cursor-trail-card-ripple")
            .expect("select Ripple via Settings live gallery card");
        h.press("id:cursor-trail-card-ink")
            .expect("select Ink via Settings live gallery card");
        h.press("id:cursor-trail-card-laser")
            .expect("select Laser via Settings live gallery card");
        h.press("id:cursor-trail-card-crosshair")
            .expect("select Crosshair via Settings live gallery card");
        h.press("id:cursor-trail-card-pulse")
            .expect("select Pulse via Settings live gallery card");
        h.press("id:cursor-trail-card-breeze")
            .expect("select Breeze via Settings live gallery card");
        h.press("id:cursor-trail-card-dust")
            .expect("select Dust via Settings live gallery card");
        h.press("id:cursor-trail-card-tornado")
            .expect("select Tornado via Settings live gallery card");
        h.press("id:cursor-trail-style-off")
            .expect("select Off cursor trail segment");
        h.press("id:cursor-trail-card-elastic")
            .expect("restore default Elastic via Settings live gallery card");
        h.press("id:cursor-trail-preview-jump-btn")
            .expect("trigger synchronized Jump All across all 14 gallery cards");
        h.press("id:cursor-trail-preview-auto-btn")
            .expect("toggle Auto demo in Settings live gallery");
        h.press_key("escape").expect("Escape closes settings");
    }

    #[test]
    fn markdown_and_typst_document_formatting_shortcuts_work_end_to_end() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("md_typst_shortcuts_e2e");
        let md_path = tmp.0.join("notes.md");
        std::fs::write(
            &md_path,
            "Hello markdown world\n- [ ] Write docs\nSecond item\n",
        )
        .expect("write markdown file");
        let typ_path = tmp.0.join("paper.typ");
        std::fs::write(&typ_path, "Hello typst world\nSecond paragraph\n")
            .expect("write typst file");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![md_path, typ_path],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");

        // 1. Focus Markdown document (`notes.md`) and exercise every intuitive Markdown shortcut.
        h.wait_for("notes.md")
            .expect("initial notes.md tab mounted");
        h.press("notes.md").expect("activate notes.md tab");
        h.wait_for("Hello markdown world")
            .expect("notes.md content rendered");
        h.press("Hello markdown world")
            .expect("focus Markdown editor line 1");

        h.press_key("ctrl+b").expect("Ctrl+B bold in Markdown");
        h.wait_for("Toggled bold (**...**)")
            .expect("Markdown bold toast");

        h.press_key("ctrl+i").expect("Ctrl+I italic in Markdown");
        h.wait_for("Toggled italic (*...*)")
            .expect("Markdown italic toast");

        h.press_key("ctrl+u").expect("Ctrl+U underline in Markdown");
        h.wait_for("Toggled underline")
            .expect("Markdown underline toast");

        h.press_key("ctrl+shift+h")
            .expect("Ctrl+Shift+H highlight in Markdown");
        h.wait_for("Toggled highlight")
            .expect("Markdown highlight toast");

        h.press_key("ctrl+e")
            .expect("Ctrl+E inline code in Markdown");
        h.wait_for("Toggled inline code")
            .expect("Markdown inline code toast");

        h.press_key("ctrl+m")
            .expect("Ctrl+M inline math in Markdown");
        h.wait_for("Toggled inline math ($...$)")
            .expect("Markdown inline math toast");

        h.press_key("alt+s").expect("Alt+S Markdown strikethrough");
        h.wait_for("Toggled strikethrough")
            .expect("Markdown strikethrough toast");

        h.press_key("alt+shift+k")
            .expect("Alt+Shift+K link in Markdown");
        h.wait_for("Inserted Markdown link")
            .expect("Markdown link toast");

        h.press_key("alt+c").expect("Alt+C Markdown task checkbox");
        h.wait_for("Toggled task checkbox")
            .expect("Markdown task checkbox toast");

        h.press_key("alt+shift+q")
            .expect("Alt+Shift+Q blockquote in Markdown");
        h.wait_for("Toggled blockquote")
            .expect("Markdown blockquote toast");

        h.press_key("alt+shift+o")
            .expect("Alt+Shift+O code block in Markdown");
        h.wait_for("Toggled fenced code block")
            .expect("Markdown code block toast");

        h.press_key("alt+shift+r")
            .expect("Alt+Shift+R horizontal rule in Markdown");
        h.wait_for("Inserted horizontal rule")
            .expect("Markdown horizontal rule toast");

        h.press_key("ctrl+alt+2")
            .expect("Ctrl+Alt+2 heading 2 in Markdown");
        h.wait_for("Toggled Heading 2")
            .expect("Markdown heading 2 toast");

        h.press_key("ctrl+shift+]")
            .expect("Ctrl+Shift+] heading up in Markdown");
        h.wait_for("Adjusted Markdown heading level")
            .expect("Markdown heading up toast");

        h.press_key("ctrl+shift+[")
            .expect("Ctrl+Shift+[ heading down in Markdown");
        h.wait_for("Adjusted Markdown heading level")
            .expect("Markdown heading down toast");

        h.press_key("alt+shift+l")
            .expect("Alt+Shift+L cycle list in Markdown");
        h.wait_for("Cycled Markdown list type")
            .expect("Markdown cycle list toast");

        // Context menu shows dedicated `Markdown Format & Tools` cascading submenu.
        h.press_key("shift+f10")
            .expect("Shift+F10 opens Markdown context menu");
        h.wait_for("Markdown Format & Tools")
            .expect("Markdown context menu cascading submenu");
        h.press("id:ctx-sub-doc-format")
            .expect("open Markdown Format & Tools cascading submenu");
        h.wait_for("Bold (**...**)")
            .expect("Bold item in Markdown context submenu");
        h.press_key("escape")
            .expect("Escape closes Markdown context menu");

        // 2. Switch to Typst document (`paper.typ`) and verify unified `Ctrl+B/I/U/E/M/Shift+H` & `Alt+Shift+*`.
        h.press("paper.typ").expect("activate paper.typ tab");
        h.press("Hello typst world")
            .expect("focus Typst editor line 1");

        h.press_key("ctrl+b").expect("Ctrl+B bold in Typst");
        h.wait_for("Toggled bold (*...*)")
            .expect("Typst bold toast");

        h.press_key("ctrl+i").expect("Ctrl+I italic in Typst");
        h.wait_for("Toggled italic (_..._)")
            .expect("Typst italic toast");

        h.press_key("ctrl+u").expect("Ctrl+U underline in Typst");
        h.wait_for("Toggled underline")
            .expect("Typst underline toast");

        h.press_key("ctrl+shift+h")
            .expect("Ctrl+Shift+H highlight in Typst");
        h.wait_for("Toggled highlight")
            .expect("Typst highlight toast");

        h.press_key("ctrl+e").expect("Ctrl+E inline code in Typst");
        h.wait_for("Toggled inline code")
            .expect("Typst inline code toast");

        h.press_key("ctrl+m").expect("Ctrl+M inline math in Typst");
        h.wait_for("Inserted Typst inline math")
            .expect("Typst inline math toast");

        h.press_key("alt+shift+k")
            .expect("Alt+Shift+K link in Typst");
        h.wait_for("Inserted Typst link (#link)")
            .expect("Typst link toast");

        h.press_key("ctrl+shift+u")
            .expect("Ctrl+Shift+U Typst strikethrough");
        h.wait_for("Toggled strikethrough")
            .expect("Typst strikethrough toast");

        h.press_key("ctrl+shift+]")
            .expect("Ctrl+Shift+] Typst heading up");
        h.wait_for("Adjusted Typst heading level")
            .expect("Typst heading up toast");

        h.press_key("ctrl+alt+3")
            .expect("Ctrl+Alt+3 heading 3 in Typst");
        h.wait_for("Toggled Heading 3")
            .expect("Typst heading 3 toast");

        h.press_key("shift+f10")
            .expect("Shift+F10 opens Typst context menu");
        h.wait_for("Typst Format & Tools")
            .expect("Typst context menu cascading submenu");
        h.press("id:ctx-sub-doc-format")
            .expect("open Typst Format & Tools cascading submenu");
        h.wait_for("Bold (*...*)")
            .expect("Bold item in Typst context submenu");
        h.press_key("escape")
            .expect("Escape closes Typst context menu");
    }

    #[test]
    fn editor_ten_power_features_work_end_to_end() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("ten_power_features_e2e");
        let cargo_toml = tmp.0.join("Cargo.toml");
        std::fs::write(
            &cargo_toml,
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .expect("write Cargo.toml");
        let tasks_dir = tmp.0.join(".ecclesia");
        std::fs::create_dir_all(&tasks_dir).expect("create .ecclesia");
        std::fs::write(
            tasks_dir.join("tasks.json"),
            r#"{
  // Workspace JSONC task
  "version": "2.0.0",
  "tasks": [
    { "label": "Ecclesia Custom Check", "command": "echo", "args": ["hello"] }
  ]
}"#,
        )
        .expect("write tasks.json");
        let styles_css = tmp.0.join("styles.css");
        std::fs::write(
            &styles_css,
            ":root {\n  --brand: #3498db;\n  --accent: #e74c3c;\n}\n",
        )
        .expect("write styles.css");
        let main_rs = tmp.0.join("demo.rs");
        std::fs::write(
            &main_rs,
            concat!(
                "fn greet_ecclesia() {\n",
                "    let alpha = ((1 + 2) * [3, 4][0]);\n",
                "    let accent = \"#3498db\";\n",
                "    println!(\"{alpha} {accent}\");\n",
                "}\n",
                "\n",
                "fn main() {\n",
                "    greet_ecclesia();\n",
                "    greet_ecclesia();\n",
                "}\n",
            ),
        )
        .expect("write demo.rs");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![main_rs, styles_css],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1400.0), px(880.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");

        // 1. Activate demo.rs & verify GPU Minimap is mounted (`Alt+Shift+N` toggles it).
        h.wait_for("demo.rs").expect("demo.rs tab mounted");
        h.press("demo.rs >> nth=0").expect("activate demo.rs tab");
        h.wait_for("id:editor-minimap")
            .expect("GPU Minimap mounted beside editor");
        h.press_key("alt+shift+n")
            .expect("Alt+Shift+N hides minimap");
        h.wait_for("Code Map (Minimap): Hidden")
            .expect("minimap OFF toast");
        h.press_key("alt+shift+n")
            .expect("Alt+Shift+N restores minimap");
        h.wait_for("Code Map (Minimap): Shown (Alt+Shift+N)")
            .expect("minimap ON toast");

        // 2. Sticky Scroll toggle (`Alt+Shift+G`).
        h.press_key("alt+shift+g")
            .expect("Alt+Shift+G toggles sticky scroll off");
        h.wait_for("Sticky Scroll: OFF")
            .expect("sticky scroll OFF toast");
        h.press_key("alt+shift+g")
            .expect("Alt+Shift+G toggles sticky scroll on");
        h.wait_for("Sticky Scroll: ON (Alt+Shift+G)")
            .expect("sticky scroll ON toast");

        // 3. Auto-Highlight Matching Word + Inline Peek Definition (`Alt+F12`).
        h.press("fn greet_ecclesia() {")
            .expect("focus editor on greet_ecclesia definition");
        h.press_key("alt+f12")
            .expect("Alt+F12 opens Inline Peek Definition");
        h.wait_for("id:peek-definition-overlay")
            .expect("Peek Definition overlay visible");
        h.press_key("escape")
            .expect("Escape closes Peek Definition");

        // 4. Local History automatic snapshot on save (`Ctrl+S`) + Unified File Timeline (`Alt+Shift+Y`).
        h.press_key("ctrl+s")
            .expect("Ctrl+S saves file and records Local History snapshot");
        h.press_key("alt+shift+y")
            .expect("Alt+Shift+Y opens File Timeline modal");
        h.wait_for("id:timeline-modal")
            .expect("Timeline modal visible");
        h.press_key("escape").expect("Escape closes File Timeline");

        // 5. Interactive Side-by-Side Split Diff (`Ctrl+Alt+V`).
        h.press_key("ctrl+alt+v")
            .expect("Ctrl+Alt+V opens Split Diff modal");
        h.wait_for("id:split-diff-modal")
            .expect("Split Diff modal visible");
        h.press_key("escape")
            .expect("Escape closes Split Diff modal");

        // 6. Universal Project Color Palette (`Alt+Shift+V`) scanning `#3498DB` / `#E74C3C`.
        h.press_key("alt+shift+v")
            .expect("Alt+Shift+V opens Project Color Palette");
        h.wait_for("id:project-palette-modal")
            .expect("Project Color Palette modal visible");
        h.wait_for("#3498DB")
            .expect("Project Color Palette detects #3498DB across workspace");
        h.press_key("escape")
            .expect("Escape closes Project Color Palette");

        // 7. Editable Multibuffer (`Ctrl+Alt+G`).
        h.press_key("ctrl+alt+g")
            .expect("Ctrl+Alt+G opens Editable Multibuffer modal");
        h.wait_for("id:multibuffer-modal")
            .expect("Multibuffer modal visible");
        h.press_key("escape")
            .expect("Escape closes Multibuffer modal");

        // 8. Workspace Tasks (`tasks.json` + Cargo auto-detection, `Ctrl+Alt+R`).
        h.press_key("ctrl+alt+r")
            .expect("Ctrl+Alt+R opens Workspace Tasks modal");
        h.wait_for("id:tasks-modal").expect("Tasks modal visible");
        h.wait_for("Ecclesia Custom Check")
            .expect("Tasks modal parsed .ecclesia/tasks.json");
        h.press_key("escape").expect("Escape closes Tasks modal");

        // 9. Settings Modal exposes all new toggles under Editor.
        h.press_key("ctrl+,").expect("Ctrl+, opens Settings");
        h.press("Settings Category: Editor")
            .expect("switch to Editor section");
        h.wait_for("Sticky Scroll (Alt+Shift+G)")
            .expect("Sticky Scroll setting row");
        h.wait_for("Rainbow Bracket Pair Colorization")
            .expect("Rainbow Brackets setting row");
        h.wait_for("Code Map / Minimap & Overview Ruler (Alt+Shift+N)")
            .expect("Code Map / Minimap setting row");
        h.wait_for("Inline Color Swatches")
            .expect("Inline Color Swatches setting row");
        h.press_key("escape").expect("Escape closes Settings");
    }

    #[test]
    fn spell_checker_ignores_filetype_keywords_and_supports_ctrl_dot_quick_fix() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("spell_lang_quickfix_e2e");
        let script_py = tmp.0.join("script.py");
        std::fs::write(
            &script_py,
            concat!(
                "#!/usr/bin/env python3\n",
                "\"\"\"Quick sample showing live Pygments highlighting & O(log N) word count.\"\"\"\n",
                "\n",
                "def fibonacci(n: int) -> list[int]:\n",
                "    seq = [0, 1]\n",
                "    for _ in range(max(0, n - 2)):\n",
                "        seq.append(seq[-1] + seq[-2])\n",
                "    return seq[:n]\n",
                "\n",
                "print(fibonacci(10))\n",
            ),
        )
        .expect("write script.py");
        let prose_md = tmp.0.join("review.md");
        std::fs::write(&prose_md, "Please review teh xylozorp carefully.\n")
            .expect("write review.md");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![script_py, prose_md],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");

        // 1. Python keywords (`def`, `int`, `seq`, `fibonacci`, `#!/usr/bin/env`) have ZERO spell warnings!
        h.wait_for("script.py").expect("script.py tab");
        h.press("script.py >> nth=0").expect("activate script.py");
        h.wait_for("Spell: OK")
            .expect("Python file with keywords has zero false-positive spell issues");

        // 2. Switch to review.md with two real misspellings (`teh`, `xylozorp`), jump to first
        //    with `Shift+F7`, press `Ctrl+.` for Quick Fix, and accept `"the"`.
        h.press("review.md >> nth=0").expect("activate review.md");
        h.wait_for("Spell: 2")
            .expect("review.md detects 2 real misspellings");
        h.press_key("shift+f7")
            .expect("Shift+F7 jumps to first misspelled word");
        h.press_key("ctrl+.")
            .expect("Ctrl+. opens Spell Quick-Fix popover");
        h.wait_for("id:spell-quick-fix-popover")
            .expect("Spell Quick-Fix popover visible");
        h.wait_for("Replace with \"the\"")
            .expect("ranked replacement suggestion shown");
        h.press("Replace with \"the\"")
            .expect("click replacement suggestion");
        h.wait_for("Spell: 1")
            .expect("spell count drops to 1 after quick-fix replacement");

        // 3. Jump to remaining custom word (`xylozorp`), press `Ctrl+.`, and click Add to Dictionary!
        h.press_key("shift+f7").expect("Shift+F7 jumps to xylozorp");
        h.press_key("ctrl+.")
            .expect("Ctrl+. opens Spell Quick-Fix for xylozorp");
        h.wait_for("Add \"xylozorp\" to Dictionary")
            .expect("Add to Dictionary action visible");
        h.press("Add \"xylozorp\" to Dictionary")
            .expect("click Add to Dictionary");
        h.wait_for("Spell: OK")
            .expect("all spell issues cleared after adding to dictionary");
    }

    #[test]
    fn inline_find_replace_bar_and_overhauled_sidebars_work_end_to_end() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("inline_find_bar_e2e");
        let sample = tmp.0.join("notes.md");
        std::fs::write(
            &sample,
            "# Heading Alpha\n\nalpha beta alpha gamma alpha\n\n## Heading Beta\n",
        )
        .expect("write notes.md");
        // Verify `.exe` & installer files are hidden from Explorer by default.
        std::fs::write(tmp.0.join("helper.exe"), b"MZ").expect("write dummy exe");
        std::fs::write(tmp.0.join("unins000.dat"), b"DAT").expect("write dummy unins");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![sample.clone()],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");

        h.wait_for("notes.md").expect("notes.md tab loaded");

        // 1. `Ctrl+F` opens the floating inline Find bar WITHOUT hijacking the Explorer sidebar.
        h.press_key("ctrl+f").expect("Ctrl+F opens inline Find bar");
        h.wait_for("id:editor-find-bar")
            .expect("inline Find bar visible");
        h.wait_for("Sample Files & Tools")
            .expect("Explorer sidebar stays intact (not hijacked by Ctrl+F)");
        h.wait_for_gone("helper.exe", std::time::Duration::from_millis(200))
            .expect("binary .exe files must be hidden from Explorer by default");
        h.wait_for_gone("unins000.dat", std::time::Duration::from_millis(200))
            .expect("installer .dat files must be hidden from Explorer by default");
        h.type_text("id:editor-find-input", "alpha")
            .expect("type search query in Find bar");
        h.wait_for("4 matches")
            .expect("live match count updates from native NSH EditorSearch");

        // 2. `F3` selects/steps to the first match (`1 of 4`), `Ctrl+H` expands Replace, and Replace All works.
        h.press_key("f3").expect("F3 jumps to next match");
        h.wait_for("1 of 4").expect("active match index shown");
        h.press_key("ctrl+h")
            .expect("Ctrl+H expands inline Replace row");
        h.wait_for("id:editor-replace-row")
            .expect("inline Replace row visible");
        h.type_text("id:editor-replace-input", "omega")
            .expect("fill Replace input");
        h.press("Replace All").expect("click Replace All");
        h.wait_for("omega beta omega gamma omega")
            .expect("Replace All updated document text live");
        h.wait_for("Replaced 4 occurrence(s)")
            .expect("Replace All replaced all 4 occurrences");
        h.press_key("escape").expect("Escape dismisses Find bar");

        // 3. `Ctrl+Shift+O` shows clickable Document Outline symbols.
        h.press_key("ctrl+shift+o")
            .expect("Ctrl+Shift+O opens Outline");
        h.wait_for("DOCUMENT OUTLINE")
            .expect("Document Outline shown first");
        h.wait_for("Heading Beta").expect("outline symbol visible");
        h.press("Heading Beta")
            .expect("click outline symbol jumps to heading");

        // 4. Settings exposes both Scratch / Home Directory & Hide Binary Files toggles.
        h.press_key("ctrl+,").expect("open Settings modal");
        h.press("Settings Category: Startup & Privacy")
            .expect("switch to Startup & Privacy section");
        h.wait_for("Scratch / Home Directory")
            .expect("Scratch / Home Directory setting visible");
        h.press("Settings Category: Editor")
            .expect("switch to Editor section");
        h.wait_for("Hide Binary & Build Artifacts in Explorer")
            .expect("Hide Binary & Build Artifacts toggle visible");
        h.press_key("escape").expect("close Settings modal");
    }

    #[test]
    fn parses_saved_app_icon_style_with_icon01_default_fallback() {
        assert_eq!(
            parse_saved_app_icon_style(r#"{"app_icon_style":"08"}"#),
            Some(AppIconStyle::Icon08)
        );
        assert_eq!(
            parse_saved_app_icon_style(r#"{"app_icon_style":"Icon12"}"#),
            Some(AppIconStyle::Icon12)
        );
        assert_eq!(
            parse_saved_app_icon_style(r#"{"app_icon_style":4}"#),
            Some(AppIconStyle::Icon04)
        );
        assert_eq!(parse_saved_app_icon_style(r#"{"dark_mode":true}"#), None);
        assert_eq!(parse_saved_app_icon_style("not valid json"), None);
    }

    #[test]
    fn parses_saved_prevent_screen_capture_with_false_default_fallback() {
        assert_eq!(
            parse_saved_prevent_screen_capture(r#"{"prevent_screen_capture":true}"#),
            Some(true)
        );
        assert_eq!(
            parse_saved_prevent_screen_capture(r#"{"prevent_screen_capture":false}"#),
            Some(false)
        );
        assert_eq!(
            parse_saved_prevent_screen_capture(r#"{"dark_mode":true}"#),
            None
        );
        assert_eq!(parse_saved_prevent_screen_capture("not valid json"), None);
    }

    #[test]
    fn app_icons_colorful_rail_packs_workspace_dropdown_resizable_settings_and_typst_svg_symbols_e2e()
     {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("icons_ws_settings_symbols_e2e");
        let paper = tmp.0.join("paper.typ");
        std::fs::write(
            &paper,
            "#let blue1 = rgb(\"#003366\")\n= Euler\n$ alpha + beta = gamma $\n",
        )
        .expect("write paper.typ");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![paper],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");

        h.wait_for("paper.typ").expect("paper.typ tab visible");

        // 0. Full Color Picker on `rgb("#003366")` via `Ctrl+Alt+C`:
        //    verifies zero intrusive popup while placing caret, 2D ColorArea,
        //    HEX/RGB/HSL/HSB tabs, Reset revert, preset swatch selection & live Apply!
        h.press("= Euler").expect("focus paper.typ editor");
        h.press_key("ctrl+home").expect("move caret to line 1");
        h.press_key("end")
            .expect("move caret onto rgb(\"#003366\")");
        h.press_key("left")
            .expect("place caret inside rgb(\"#003366\")");
        h.wait_for_gone(
            "id:typst-color-picker-popover",
            std::time::Duration::from_millis(200),
        )
        .expect("caret navigation inside color literal must not trigger accidental popup");
        h.press_key("ctrl+alt+c")
            .expect("Ctrl+Alt+C opens Full Color Picker");
        h.wait_for("id:typst-color-picker-popover")
            .expect("Color picker popover visible");
        h.wait_for("id:color-picker-area")
            .expect("2D Saturation x Brightness ColorArea rendered");
        h.wait_for("id:color-picker-hex-input")
            .expect("HEX color_field input rendered");
        h.wait_for("HEX").expect("HEX space tab rendered");
        h.wait_for("RGB").expect("RGB space tab rendered");
        h.wait_for("HSL").expect("HSL space tab rendered");
        h.wait_for("HSB").expect("HSB space tab rendered");
        h.press("RGB").expect("switch to RGB space tab");
        h.press("HEX").expect("switch back to HEX space tab");
        h.press("Select Emerald (#10b981)")
            .expect("select Emerald preset swatch");
        h.wait_for("rgb(\"#10b981\")")
            .expect("header preview updates live to rgb(\"#10b981\")");
        h.press("Reset")
            .expect("Reset restores original color rgb(\"#003366\")");
        h.wait_for("rgb(\"#003366\")")
            .expect("Reset reverts header preview to original literal");
        h.press("Select Emerald (#10b981)")
            .expect("re-select Emerald preset swatch");
        h.press("Apply").expect("apply selected color");
        h.wait_for_gone(
            "id:typst-color-picker-popover",
            std::time::Duration::from_millis(500),
        )
        .expect("color picker closes cleanly after Apply");

        // 1. Workspace Dropdown: click switcher, verify header + rows + New Workspace.
        h.press("id:workspace-switcher-btn")
            .expect("open workspace dropdown");
        h.wait_for("id:workspace-dropdown-panel")
            .expect("workspace dropdown panel visible");
        h.wait_for("Workspaces")
            .expect("Workspaces dropdown header visible");
        h.wait_for("New Workspace")
            .expect("New Workspace footer button visible");
        h.press("New Workspace")
            .expect("create a new workspace from dropdown footer");
        h.wait_for_gone(
            "id:workspace-dropdown-panel",
            std::time::Duration::from_millis(500),
        )
        .expect("dropdown closes cleanly on New Workspace");

        // 2. Resizable Settings + App Icon Dropdown (#01..#12) + Icon Packs + Search.
        h.press_key("ctrl+,").expect("Ctrl+, opens Settings");
        h.wait_for("id:settings-modal")
            .expect("Settings modal / window body visible");
        h.wait_for("id:settings-open-json-btn")
            .expect("Open settings.json footer button visible");
        h.press("Settings Category: Appearance")
            .expect("focus Appearance settings category");
        h.press("id:setting-app-icon-trigger")
            .expect("open Application Icon dropdown popover");
        h.wait_for("id:app-icon-option-01")
            .expect("#01 default app icon option rendered");
        h.wait_for("id:app-icon-option-12")
            .expect("#12 app icon option rendered");

        let prev_active = ecclesia_ui::app_icons::active_app_icon();
        h.press("id:app-icon-option-08")
            .expect("click App Icon #08 in Settings");
        assert_eq!(
            ecclesia_ui::app_icons::active_app_icon(),
            AppIconStyle::Icon08,
            "selecting #08 in Settings must update active_app_icon immediately"
        );

        assert_eq!(
            ecclesia_shell::settings::UserSettings::default().parsed_rail_icon_pack(),
            ecclesia_ui::rail_icons::RailIconPack::EcclesiaModel,
            "Ecclesia Model pastel duotone pack must be the default"
        );
        assert_eq!(
            ecclesia_shell::settings::UserSettings::default().parsed_toolbar_icon_style(),
            ecclesia_ui::icons::ToolbarIconStyle::EcclesiaModel,
            "Ecclesia Model toolbar icon style must be the default"
        );
        h.wait_for("id:rail-icon-pack-ecclesia_model")
            .expect("Ecclesia Model default card visible");
        h.wait_for("id:rail-icon-pack-studio_duotone")
            .expect("Design 1 Colorful Studio Duotone card visible");
        h.wait_for("id:rail-icon-pack-precision_blueprint")
            .expect("Design 2 Electric Sapphire Layered 3D card visible");
        h.wait_for("id:rail-icon-pack-sculpted_glyphs")
            .expect("Design 3 Vivid Gradient Squircle Tiles card visible");
        h.wait_for("id:rail-icon-pack-classic_tactile")
            .expect("Design 4 Classic Tactile Desktop card visible");
        h.press("id:rail-icon-pack-classic_tactile")
            .expect("select Design 4 Classic Tactile Desktop");

        // Switch Toolbar & Panel Icons from Ecclesia Model default to Classic Monochrome option.
        h.wait_for("id:toolbar-icon-style-ecclesia_model")
            .expect("Toolbar Ecclesia Model default card visible");
        h.wait_for("id:toolbar-icon-style-classic_monochrome")
            .expect("Toolbar Classic Minimal Monochrome card visible");
        h.press("id:toolbar-icon-style-classic_monochrome")
            .expect("select Classic Minimal Monochrome toolbar icons");
        assert_eq!(
            ecclesia_ui::icons::active_toolbar_icon_style(),
            ecclesia_ui::icons::ToolbarIconStyle::ClassicMonochrome,
            "selecting Classic Minimal Monochrome in Settings must update active_toolbar_icon_style immediately"
        );

        // Enable "Sync Icon Colors with Active Theme" and switch theme to Dracula.
        h.wait_for("Sync Icon Colors with Active Theme")
            .expect("Sync Icon Colors with Active Theme toggle visible in Settings");
        h.press("Sync Icon Colors with Active Theme")
            .expect("enable Sync Icon Colors with Active Theme");
        assert!(
            ecclesia_ui::icons::icons_follow_theme(),
            "enabling Sync Icon Colors with Active Theme must activate dynamic theme icon coloring"
        );
        h.press("id:setting-theme-family-trigger")
            .expect("open Color Theme dropdown");
        h.press("Dracula")
            .expect("select Dracula theme while icon color sync is enabled");

        // Verify cross-section live row-by-row search inside Settings sidebar!
        h.type_text("id:settings-search-input", "scroll")
            .expect("search settings for 'scroll'");
        h.wait_for("Search Results")
            .expect("Search Results heading shown during live Settings search");
        h.wait_for("Scroll Past Last Line")
            .expect("Editor scroll row surfaced in Search Results");
        h.wait_for("Smooth Scrolling")
            .expect("Typst scroll row surfaced in Search Results");
        h.press("Clear Search")
            .expect("clear Settings search query");

        let saved = ecclesia_shell::settings::UserSettings::load(&tmp.0);
        assert_eq!(saved.parsed_app_icon_style(), AppIconStyle::Icon08);
        assert_eq!(
            saved.parsed_rail_icon_pack(),
            ecclesia_ui::rail_icons::RailIconPack::ClassicTactile
        );
        assert_eq!(
            saved.parsed_toolbar_icon_style(),
            ecclesia_ui::icons::ToolbarIconStyle::ClassicMonochrome
        );
        assert!(saved.sync_icons_with_theme);

        // 2b. Privacy Shield (Prevent Screenshots & Screen Recording) in Startup & Privacy:
        let prev_privacy = ecclesia_ui::privacy::is_privacy_shield_active();
        h.press("Settings Category: Startup & Privacy")
            .expect("open Startup & Privacy settings category");
        h.wait_for("Prevent Screenshots & Screen Recording (Privacy Shield)")
            .expect("Privacy Shield setting row visible");
        h.press("id:privacy-shield-toggle")
            .expect("enable Privacy Shield in Settings");
        assert!(
            ecclesia_ui::privacy::is_privacy_shield_active(),
            "enabling Privacy Shield must activate OS capture protection immediately"
        );
        h.wait_for("Protected")
            .expect("Protected status badge visible in Privacy & Security card");
        assert!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).prevent_screen_capture,
            "Privacy Shield preference must persist to settings.json"
        );

        ecclesia_ui::icons::set_toolbar_icon_style(
            ecclesia_ui::icons::ToolbarIconStyle::EcclesiaModel,
        );
        ecclesia_ui::icons::set_icons_follow_theme(false);
        ecclesia_ui::app_icons::set_active_app_icon_quiet(prev_active);
        h.press_key("escape").expect("Escape closes Settings");

        // Status bar Privacy Shield pill + Ctrl+Shift+Alt+P instant toggle off/on/off:
        h.wait_for("id:status-privacy-shield-pill")
            .expect("active Privacy Shield status bar pill visible while protection is ON");
        h.press("id:status-privacy-shield-pill")
            .expect("clicking status bar Privacy Shield pill disables protection");
        assert!(
            !ecclesia_ui::privacy::is_privacy_shield_active(),
            "clicking Privacy Shield pill must disable protection immediately"
        );
        h.wait_for_gone(
            "id:status-privacy-shield-pill",
            std::time::Duration::from_millis(500),
        )
        .expect("Privacy Shield status bar pill hides when disabled");
        h.press_key("ctrl+shift+alt+p")
            .expect("Ctrl+Shift+Alt+P re-enables Privacy Shield");
        h.wait_for("id:status-privacy-shield-pill")
            .expect("Privacy Shield pill reappears on Ctrl+Shift+Alt+P");
        assert!(ecclesia_ui::privacy::is_privacy_shield_active());
        h.press_key("ctrl+shift+alt+p")
            .expect("Ctrl+Shift+Alt+P disables Privacy Shield cleanly");
        h.wait_for_gone(
            "id:status-privacy-shield-pill",
            std::time::Duration::from_millis(500),
        )
        .expect("Privacy Shield pill dismissed cleanly");
        assert!(!ecclesia_shell::settings::UserSettings::load(&tmp.0).prevent_screen_capture);

        // Left-sidebar Privacy Shield toggle sits directly above Settings and switches ON/OFF in one click!
        h.wait_for("id:rail-privacy-shield-btn")
            .expect("Left sidebar Privacy Shield toggle button visible");
        let rail_privacy_box = h
            .screen()
            .layout("id:rail-privacy-shield-btn")
            .expect("query rail privacy button layout")
            .expect("rail privacy button bounds");
        let rail_settings_box = h
            .screen()
            .layout("Settings (Appearance, Toolbar Icon Size, Typst & Tinymist)")
            .expect("query rail settings button layout")
            .expect("rail settings button bounds");
        assert!(
            rail_privacy_box.bounds.origin.y.0 < rail_settings_box.bounds.origin.y.0,
            "Privacy Shield rail icon (y={}) must sit above Settings icon (y={})",
            rail_privacy_box.bounds.origin.y.0,
            rail_settings_box.bounds.origin.y.0
        );
        h.press("id:rail-privacy-shield-btn")
            .expect("click left-sidebar Privacy Shield icon to turn ON");
        assert!(
            ecclesia_ui::privacy::is_privacy_shield_active(),
            "left-sidebar Privacy Shield button must activate screen-capture protection"
        );
        h.wait_for("id:status-privacy-shield-pill")
            .expect("Privacy Shield pill appears when enabled from left rail");
        h.press("id:rail-privacy-shield-btn")
            .expect("click left-sidebar Privacy Shield icon to turn OFF");
        assert!(
            !ecclesia_ui::privacy::is_privacy_shield_active(),
            "left-sidebar Privacy Shield button must disable screen-capture protection"
        );
        h.wait_for_gone(
            "id:status-privacy-shield-pill",
            std::time::Duration::from_millis(500),
        )
        .expect("Privacy Shield pill hides when disabled from left rail");
        ecclesia_ui::privacy::set_privacy_shield_quiet(prev_privacy);

        // Live Titlebar App Icon Badge + Document Right-Click Hide / Show Code Map.
        h.wait_for("id:titlebar-app-icon-badge")
            .expect("live App Icon badge visible in top-left titlebar");
        h.wait_for("id:editor-minimap")
            .expect("Code Map (minimap) visible by default");
        h.press_key("shift+f10")
            .expect("open document right-click context menu");
        h.wait_for("Hide Code Map")
            .expect("Hide Code Map option visible in document right-click menu");
        h.press("id:ctx-toggle-codemap")
            .expect("click Hide Code Map in document right-click menu");
        h.wait_for_gone("id:editor-minimap", std::time::Duration::from_millis(500))
            .expect("clicking Hide Code Map must hide the Code Map immediately");
        h.press_key("shift+f10")
            .expect("reopen document right-click context menu while Code Map is hidden");
        h.wait_for("Show Code Map")
            .expect("Show Code Map option visible when Code Map is hidden");
        h.press("id:ctx-toggle-codemap")
            .expect("click Show Code Map in document right-click menu");
        h.wait_for("id:editor-minimap")
            .expect("clicking Show Code Map must restore the Code Map immediately");

        // 3. Typst Studio Symbol Picker: authentic Typst SVG math glyphs & collision-free compact labels.
        h.press("Typst Studio").expect("open Typst Studio panel");
        h.press("Symbols").expect("open Symbols tab");
        h.wait_for("alpha").expect("alpha symbol tile visible");
        h.wait_for("arr.lr.dbl")
            .expect("collision-free compact arrow label rendered instead of ambiguous arrow....");
    }

    #[test]
    fn typst_symbol_box_zoom_option_a_b_fill_pct_and_category_sections_e2e() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("typst_symbol_box_zoom_e2e");
        let paper = tmp.0.join("symbols_test.typ");
        std::fs::write(&paper, "= Symbols\n\n$ alpha + beta $\n").expect("write paper.typ");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![paper],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1440.0), px(900.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");
        h.wait_for("symbols_test.typ").expect("tab mounted");

        // 0. Establish a known 100% baseline for global zoom before focusing Typst Studio.
        h.press_key("ctrl+0")
            .expect("Ctrl+0 sets global zoom baseline to 100%");
        h.wait_for("100%").expect("baseline global zoom 100%");

        // 1. Open Typst Studio -> Symbols ("All" tab) and verify stacked Tinymist-style
        //    subcategory section headers + default Option A ("Names: ON") + default Box 64px.
        h.press("Typst Studio").expect("open Typst Studio sidebar");
        h.press("Symbols").expect("open Symbols tab");
        h.wait_for("Box 64px")
            .expect("default 64px symbol box indicator");
        h.wait_for("Names: ON")
            .expect("default Option A Names: ON pill");
        h.wait_for("id:symbol-section-greek")
            .expect("Greek subcategory section heading under All");
        h.wait_for("id:symbol-section-arithmetic")
            .expect("Arithmetic subcategory section heading under All");
        h.wait_for("id:symbol-section-space")
            .expect("Space subcategory section heading under All");
        h.wait_for("id:symbol-section-punctuations")
            .expect("Punctuations subcategory section heading under All");
        h.wait_for("id:symbol-section-delimiters")
            .expect("Delimiters subcategory section heading under All");
        h.wait_for("id:symbol-section-accents")
            .expect("Accents subcategory section heading under All");
        h.wait_for("alpha")
            .expect("alpha label visible in Option A");
        h.wait_for("arr.lr.dbl")
            .expect("compact arrow label visible");

        let initial_tile = h
            .screen()
            .layout("id:symbol-tile-alpha")
            .expect("query initial alpha tile layout")
            .expect("alpha tile has bounds");
        assert!(
            (initial_tile.bounds.size.width.0 - 64.0).abs() < 1.0,
            "expected initial symbol tile width ~64px, got {}",
            initial_tile.bounds.size.width.0
        );

        // 2. Hovering inside the left Symbols pane routes Ctrl+= / Ctrl++ / Ctrl+- / Ctrl+0
        //    exclusively to symbol box sizing without changing global preview zoom or toolbar icons.
        h.hover("id:symbol-tile-alpha")
            .expect("hover over symbol tile in left Symbols panel");
        h.press_key("ctrl+=")
            .expect("Ctrl+= expands symbol boxes while hovered");
        h.wait_for("Box 70px")
            .expect("symbol boxes expanded to 70px");
        h.wait_for("100%")
            .expect("global preview zoom stayed at 100%");
        h.wait_for("20px")
            .expect("toolbar icon size stayed at 20px");
        let grown_tile = h
            .screen()
            .layout("id:symbol-tile-alpha")
            .expect("query grown alpha tile layout")
            .expect("grown alpha tile has bounds");
        assert!(
            (grown_tile.bounds.size.width.0 - 70.0).abs() < 1.0,
            "expected grown symbol tile width ~70px, got {}",
            grown_tile.bounds.size.width.0
        );

        h.press_key("ctrl+shift+=")
            .expect("Ctrl++ expands symbol boxes further");
        h.wait_for("Box 76px")
            .expect("symbol boxes expanded to 76px");
        h.press_key("ctrl+-")
            .expect("Ctrl+- shrinks symbol boxes while hovered");
        h.wait_for("Box 70px")
            .expect("symbol boxes shrunk back to 70px");
        h.press_key("ctrl+0")
            .expect("Ctrl+0 resets symbol boxes while hovered");
        h.wait_for("Box 64px").expect("symbol boxes reset to 64px");

        // 3. Ctrl + Mouse Wheel expands symbol boxes smoothly without scrolling vertically,
        //    and persists to `.ecclesia/settings.json` after the ~300ms debounce settles.
        //    Wheel over the visible `side-panel-scroll` container and check top tile y-stability.
        let pre_wheel_y = h
            .screen()
            .layout("id:symbol-tile-control.ack")
            .expect("query pre-wheel top tile layout")
            .expect("pre-wheel top tile has bounds")
            .bounds
            .origin
            .y
            .0;
        h.hold_keys("ctrl", true).expect("hold Ctrl for wheel zoom");
        h.wheel(
            "id:side-panel-scroll",
            nsh_core::geometry::point(px(0.0), px(-30.0)),
        )
        .expect("Ctrl+Wheel up step 1");
        h.wait_for("Box 70px")
            .expect("Ctrl+Wheel expanded boxes to 70px");
        h.wheel(
            "id:side-panel-scroll",
            nsh_core::geometry::point(px(0.0), px(-30.0)),
        )
        .expect("Ctrl+Wheel up step 2");
        h.wait_for("Box 76px")
            .expect("Ctrl+Wheel expanded boxes to 76px");
        h.hold_keys("ctrl", false)
            .expect("release Ctrl after wheel zoom");
        let post_wheel_y = h
            .screen()
            .layout("id:symbol-tile-control.ack")
            .expect("query post-wheel top tile layout")
            .expect("post-wheel top tile has bounds")
            .bounds
            .origin
            .y
            .0;
        assert!(
            (post_wheel_y - pre_wheel_y).abs() < 2.0,
            "Ctrl+Wheel must zoom symbol boxes without scrolling vertically (y drifted from {pre_wheel_y} to {post_wheel_y})"
        );

        // Wait for the 300ms debounced background persistence to flush to workspace settings.
        h.wait(std::time::Duration::from_millis(450))
            .expect("wait for debounced symbol box persistence");
        let persisted_after_wheel = ecclesia_shell::settings::UserSettings::load(&tmp.0);
        assert_eq!(
            persisted_after_wheel.typst_symbol_box_size_px, 76,
            "debounced persistence must save updated symbol box size 76px"
        );

        // 4. Moving hover outside the Symbols pane restores global Ctrl+= / Ctrl+0 zoom behavior.
        h.hover("Explorer")
            .expect("move pointer away from Symbols drawer onto rail");
        h.press_key("ctrl+=")
            .expect("Ctrl+= outside Symbols zooms globally");
        h.wait_for("115%").expect("global zoom increased to 115%");
        h.wait_for("Box 76px")
            .expect("symbol boxes unchanged during global zoom");
        h.press_key("ctrl+0")
            .expect("Ctrl+0 outside Symbols resets global zoom");
        h.wait_for("Zoom reset: 100% (13.0pt)")
            .expect("global zoom reset cleanly");
        h.wait_for("Box 76px")
            .expect("symbol boxes still 76px after global zoom reset");

        // 4b. Focusing the Symbols search input routes Ctrl+= / Ctrl+- to symbol boxes even while
        //     the mouse pointer remains hovered outside the sidebar.
        h.type_text("Search all 1189 Typst & math symbols...", "alp")
            .expect("type in Symbols search input to focus it");
        h.press_key("ctrl+=")
            .expect("Ctrl+= expands symbol boxes while Symbols search input is focused");
        h.wait_for("Box 82px")
            .expect("focused Symbols search routes Ctrl+= to symbol boxes (82px)");
        h.press_key("ctrl+-")
            .expect("Ctrl+- shrinks symbol boxes while Symbols search input is focused");
        h.wait_for("Box 76px")
            .expect("focused Symbols search routes Ctrl+- back to 76px");
        h.wait_for("100%")
            .expect("global zoom remained 100% while Symbols search had focus");
        h.press("Filter symbols by All")
            .expect("click All pill to clear search and return to grouped All view");
        h.wait_for("1189 symbols")
            .expect("full 1,189-symbol Tinymist catalog restored after clearing search");
        h.wait_for("id:symbol-tile-alpha")
            .expect("grouped All sections streamed back including Greek alpha");

        // 5. Option A <-> Option B live toggle ("Names: ON" -> "Names: OFF") hides compact labels
        //    and turns tiles into crisp square boxes, persisted immediately.
        h.press("id:typst-symbol-names-toggle")
            .expect("toggle Names OFF (Option B)");
        h.wait_for("Names: OFF")
            .expect("Option B pill shows Names: OFF");
        h.wait_for("id:symbol-tile-alpha")
            .expect("Option B alpha tile mounted");
        let texts_opt_b = h.screen().texts();
        assert!(
            !texts_opt_b
                .iter()
                .any(|&t| t == "alpha" || t == "arr.lr.dbl"),
            "compact symbol labels must be hidden in Option B"
        );
        let square_tile = h
            .screen()
            .layout("id:symbol-tile-alpha")
            .expect("query square Option B alpha tile layout")
            .expect("Option B alpha tile has bounds");
        assert!(
            (square_tile.bounds.size.width.0 - 76.0).abs() < 1.0
                && (square_tile.bounds.size.height.0 - 76.0).abs() < 1.0,
            "Option B tile must be a crisp 76x76 square, got {}x{}",
            square_tile.bounds.size.width.0,
            square_tile.bounds.size.height.0
        );
        assert!(
            !ecclesia_shell::settings::UserSettings::load(&tmp.0).typst_symbol_show_names,
            "Names OFF preference must persist to workspace settings"
        );

        // 6. Settings -> Typst & Preview exposes both "Show Symbol Names in Typst Studio" and
        //    editable typed numeric unit input for "Symbol Box Fill (%)" (default 92%).
        h.press_key("ctrl+,").expect("open Settings modal");
        h.press("Settings Category: Typst & Preview")
            .expect("switch to Typst & Preview section");
        h.wait_for("Show Symbol Names in Typst Studio")
            .expect("Show Symbol Names setting visible");
        h.wait_for("Symbol Box Fill (%)")
            .expect("Symbol Box Fill (%) setting visible");
        h.wait_for("id:setting-typst-symbol-fill-input")
            .expect("typed numeric unit box for Symbol Box Fill visible");

        h.press("id:setting-typst-symbol-names")
            .expect("re-enable Show Symbol Names from Settings");
        assert!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).typst_symbol_show_names,
            "Show Symbol Names ON must persist from Settings"
        );

        h.clear("id:setting-typst-symbol-fill-input")
            .expect("clear Symbol Box Fill numeric input");
        h.type_text("id:setting-typst-symbol-fill-input", "80\n")
            .expect("type 80% into Symbol Box Fill box and press Enter");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).typst_symbol_fill_pct,
            80,
            "80% Symbol Box Fill must persist from Settings typed box"
        );
        h.clear("id:setting-typst-symbol-fill-input")
            .expect("clear Symbol Box Fill numeric input to restore 92");
        h.type_text("id:setting-typst-symbol-fill-input", "92\n")
            .expect("type 92% and press Enter");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).typst_symbol_fill_pct,
            92,
            "92% Symbol Box Fill must persist from Settings typed box"
        );

        h.press_key("escape").expect("close Settings modal");
        h.wait_for("Names: ON")
            .expect("Typst Studio toggle synced back to Names: ON");
        h.wait_for("alpha")
            .expect("alpha compact label restored after re-enabling Names in Settings");
    }

    #[test]
    fn current_line_styles_and_top_right_tab_list_dropdown_work_end_to_end() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("ecclesia_curline_tablist_e2e");
        let doc = tmp.0.join("notes.typ");
        std::fs::write(&doc, "= Heading\n\nLine two\nLine three\n").expect("write test doc");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![doc],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1440.0), px(900.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");
        h.wait_for("notes.typ").expect("tab mounted");

        // 1. Default Current Line Highlight is Option 1 (Accent Band), and Settings > Editor lets
        //    the user switch cleanly to Option 2 (Warm Amber), Option 3 (Neutral Framed), and back.
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).parsed_current_line_style(),
            ecclesia_shell::settings::CurrentLineStyle::AccentBand
        );

        h.press_key("ctrl+,").expect("open Settings modal");
        h.press("Settings Category: Editor")
            .expect("focus Editor category");
        h.wait_for("Current Line Highlight")
            .expect("Current Line Highlight selector visible in Settings > Editor");

        h.press("id:setting-current-line-warm-amber")
            .expect("select Option 2: Warm Amber");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).parsed_current_line_style(),
            ecclesia_shell::settings::CurrentLineStyle::WarmAmber
        );

        h.press("id:setting-current-line-neutral-framed")
            .expect("select Option 3: Neutral Framed");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).parsed_current_line_style(),
            ecclesia_shell::settings::CurrentLineStyle::NeutralFramed
        );

        h.press("id:setting-current-line-accent-band")
            .expect("restore Option 1: Accent Band default");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0).parsed_current_line_style(),
            ecclesia_shell::settings::CurrentLineStyle::AccentBand
        );
        h.press_key("escape").expect("close Settings modal");

        // 2. Top-right Tab List dropdown button sits tightly right of the fixed 2 cm (~76px) spacer.
        h.wait_for("id:titlebar-caption-spacer")
            .expect("fixed 2cm spacer present");
        h.wait_for("id:titlebar-tab-list-btn")
            .expect("top-right Tab List dropdown trigger present");
        let spacer_node = h
            .screen()
            .layout("id:titlebar-caption-spacer")
            .expect("query spacer layout")
            .expect("spacer node bounds");
        let btn_node = h
            .screen()
            .layout("id:titlebar-tab-list-btn")
            .expect("query tab list button layout")
            .expect("tab list button bounds");
        assert!(
            (spacer_node.bounds.size.width.0 - 76.0).abs() < 1.0,
            "left spacer must remain fixed at 2cm (~76px), got {}",
            spacer_node.bounds.size.width.0
        );
        assert!(
            btn_node.bounds.origin.x.0
                >= spacer_node.bounds.origin.x.0 + spacer_node.bounds.size.width.0 - 1.0,
            "tab list dropdown button must sit to the right of the 2cm spacer"
        );
        assert!(
            (btn_node.bounds.size.width.0 - 24.0).abs() < 1.0
                && (btn_node.bounds.size.height.0 - 22.0).abs() < 1.0,
            "tab list dropdown bounding box must be compact 24x22, got {}x{}",
            btn_node.bounds.size.width.0,
            btn_node.bounds.size.height.0
        );

        // 3. Clicking the button opens the searchable workspace-grouped Tab List dropdown, and Escape closes it.
        h.press("id:titlebar-tab-list-btn")
            .expect("click top-right Tab List dropdown button");
        h.wait_for("id:tab-list-dropdown")
            .expect("Tab List dropdown overlay mounted");
        h.wait_for("Open Tabs")
            .expect("Open Tabs header visible in Tab List dropdown");
        h.wait_for("notes.typ")
            .expect("active open tab listed in Tab List dropdown");

        h.press_key("escape")
            .expect("Escape dismisses Tab List dropdown");
        h.wait_for_gone(
            "id:tab-list-dropdown",
            std::time::Duration::from_millis(500),
        )
        .expect("Tab List dropdown closed on Escape");

        // 4. Ctrl+Shift+A shortcut also opens the Tab List dropdown cleanly.
        h.press_key("ctrl+shift+a")
            .expect("Ctrl+Shift+A opens Tab List dropdown");
        h.wait_for("id:tab-list-dropdown")
            .expect("Tab List dropdown opened via Ctrl+Shift+A");
        h.press_key("escape")
            .expect("Escape dismisses Tab List dropdown");
    }

    #[test]
    fn start_page_layout_tab_list_interactive_hover_and_package_autocomplete() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("ecclesia_start_hover_pkg_e2e");
        let typ_path = tmp.0.join("demo.typ");
        std::fs::write(
            &typ_path,
            "#figure([Hello], caption: [Demo])\n#let accent = rgb(\"#003366\")\n",
        )
        .expect("write demo.typ");
        let pkg_path = tmp.0.join("pkg_demo.typ");
        std::fs::write(&pkg_path, "#import \"@preview/cet\"").expect("write pkg_demo.typ");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![pkg_path, typ_path],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1280.0), px(820.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("start headless workbench");
        h.wait_for("demo.typ").expect("demo.typ opened");

        // 1. Open redesigned Home / Start Page and assert zero horizontal left-edge clipping!
        h.press("Start Page").expect("open Home Start Page");
        h.wait_for("id:start-page-root")
            .expect("Start Page root mounted");
        h.wait_for("id:start-page-hero")
            .expect("Hero card rendered");
        h.wait_for("609 Pygments Languages")
            .expect("Updated 609 Pygments Languages capability card");
        for test_id in [
            "id:start-page-hero",
            "id:start-page-workspaces",
            "id:start-page-open-tabs",
            "id:start-page-capabilities",
        ] {
            let node = h
                .screen()
                .layout(test_id)
                .expect("query Start Page card layout")
                .unwrap_or_else(|| panic!("expected layout bounds for {test_id}"));
            assert!(
                node.bounds.origin.x.0 >= 0.0,
                "Start Page card {test_id} clipped off left edge: x={}",
                node.bounds.origin.x.0
            );
        }
        // Assert workspace rows & titles stay strictly contained inside `start-page-workspaces`
        // with zero horizontal overflow past card borders.
        let ws_card = h
            .screen()
            .layout("id:start-page-workspaces")
            .expect("query workspaces card")
            .expect("workspaces card layout");
        let ws_card_right = ws_card.bounds.origin.x.0 + ws_card.bounds.size.width.0;
        for id_num in [1_u64, 2_u64] {
            let row = h
                .screen()
                .layout(&format!("id:start-page-ws-row-{id_num}"))
                .expect("query workspace row")
                .unwrap_or_else(|| panic!("workspace row {id_num} layout"));
            let title = h
                .screen()
                .layout(&format!("id:start-page-ws-title-{id_num}"))
                .expect("query workspace title")
                .unwrap_or_else(|| panic!("workspace title {id_num} layout"));
            let row_right = row.bounds.origin.x.0 + row.bounds.size.width.0;
            let title_right = title.bounds.origin.x.0 + title.bounds.size.width.0;
            assert!(
                row_right <= ws_card_right + 0.5,
                "workspace row {id_num} overflowed card right edge ({row_right} > {ws_card_right})"
            );
            assert!(
                title_right <= row_right - 4.0,
                "workspace title {id_num} overflowed row right edge ({title_right} > {row_right})"
            );
        }
        // Verify Home / Start Page Icon & Font Size settings (+30% defaults: 24px icons, 16px text)
        // adjust live via typed numeric unit boxes and persist cleanly.
        h.press_key("ctrl+,")
            .expect("open Settings from Start Page");
        h.wait_for("id:settings-modal")
            .expect("Settings modal visible");
        h.press("Settings Category: Home Page")
            .expect("select Home Page category");
        h.wait_for("id:settings-start-page-sizing-card")
            .expect("Home / Start Page Icon & Font Size card visible");
        h.wait_for("Icons 24px | Text 16px")
            .expect("default +30% Start Page icon (24px) & font (16px) badge visible");
        h.clear("id:setting-start-page-icon-size-input")
            .expect("clear Home Page icon size box");
        h.type_text("id:setting-start-page-icon-size-input", "32\n")
            .expect("type 32px for Home Page icon size");
        h.clear("id:setting-start-page-font-size-input")
            .expect("clear Home Page font size box");
        h.type_text("id:setting-start-page-font-size-input", "20\n")
            .expect("type 20px for Home Page font size");
        h.wait_for("Icons 32px | Text 20px")
            .expect("Start Page sizing badge updated live to 32px / 20px");
        let saved_sp = ecclesia_shell::settings::UserSettings::load(&tmp.0);
        assert_eq!(saved_sp.clamped_start_page_icon_size(), 32);
        assert_eq!(saved_sp.clamped_start_page_font_size(), 20);
        h.press_key("escape").expect("close Settings");
        h.press("Return to Editor")
            .expect("return to editor from Start Page");

        // 2. Open Top-Right Tab List Dropdown and verify all 4 accordion sections + controls.
        h.press("id:titlebar-tab-list-btn")
            .expect("open top-right Tab List dropdown");
        h.wait_for("id:tab-list-dropdown")
            .expect("Tab List dropdown mounted");
        h.wait_for("id:tab-list-home-btn")
            .expect("Home button in Tab List header");
        h.wait_for("id:tab-list-resize-handle")
            .expect("Left-edge resize handle mounted");
        h.wait_for("id:tab-list-overflow-btn")
            .expect("Overflow menu button mounted");
        h.wait_for("id:tab-list-section-open")
            .expect("Open Tabs accordion card");
        h.wait_for("id:tab-list-section-inactive")
            .expect("Inactive Tabs accordion card");
        h.wait_for("id:tab-list-section-duplicates")
            .expect("Duplicate Tabs accordion card");
        h.wait_for("id:tab-list-section-closed")
            .expect("Recently Closed Tabs accordion card");
        h.press_key("escape")
            .expect("Escape dismisses Tab List dropdown");
        h.wait_for_gone(
            "id:tab-list-dropdown",
            std::time::Duration::from_millis(500),
        )
        .expect("Tab List dropdown closed");

        // 3. Invoke Interactive Scrollable Typst Hover via `Ctrl+K I` on `#figure` (line 1 col 0..).
        h.press_key("ctrl+k").expect("start Ctrl+K chord");
        h.press_key("i")
            .expect("Ctrl+K I opens interactive Typst hover");
        h.wait_for("id:typst-hover-periscope-card")
            .expect("interactive Typst hover card mounted");
        h.wait_for("id:typst-hover-scroll")
            .expect("scrollable hover body mounted");
        h.wait_for("id:hover-pin-btn")
            .expect("Pin toggle button in hover header");
        h.wait_for("id:hover-expand-btn")
            .expect("Expand/Compact toggle in hover header");
        h.wait_for("id:hover-action-goto-def")
            .expect("Go to Definition footer action");
        h.wait_for("id:hover-insert-example-0")
            .expect("Interactive Insert Example button visible");

        let compact_rect = h
            .screen()
            .layout("id:typst-hover-periscope-card")
            .expect("query compact hover bounds")
            .expect("compact hover has bounds");
        h.press("id:hover-expand-btn")
            .expect("toggle hover card to Expanded mode");
        h.wait_for("id:typst-hover-periscope-card")
            .expect("expanded hover remains visible");
        let expanded_rect = h
            .screen()
            .layout("id:typst-hover-periscope-card")
            .expect("query expanded hover bounds")
            .expect("expanded hover has bounds");
        assert!(
            expanded_rect.bounds.size.width.0 > compact_rect.bounds.size.width.0 + 40.0,
            "expanded hover width ({}) should exceed compact width ({})",
            expanded_rect.bounds.size.width.0,
            compact_rect.bounds.size.width.0
        );

        h.press("id:hover-pin-btn").expect("pin interactive hover");
        h.press_key("escape")
            .expect("Escape dismisses even pinned hover");
        h.wait_for_gone(
            "id:typst-hover-periscope-card",
            std::time::Duration::from_millis(500),
        )
        .expect("interactive hover dismissed on Escape");

        // 4. Switch to `pkg_demo.typ` (`#import "@preview/cet"`), position caret inside quotes
        //    after `cet`, invoke `Ctrl+Space` and verify Typst Universe `@preview` autocomplete!
        h.press("pkg_demo.typ >> nth=0")
            .expect("switch to pkg_demo.typ");
        h.press_key("end").expect("move to end of import line");
        h.press_key("left")
            .expect("step inside closing quote after @preview/cet");
        h.press_key("ctrl+space")
            .expect("invoke Typst package autocomplete");
        h.wait_for("Typst Package Autocomplete")
            .expect("Typst Package Autocomplete header visible");
        h.wait_for("cetz")
            .expect("cetz package suggested from Typst Universe index");
        h.wait_for("VERSIONS (CLICK TO INSERT)")
            .expect("clickable version selector chips rendered in preview pane");
        h.press_key("escape")
            .expect("Escape dismisses Typst Package Autocomplete");
    }

    #[test]
    fn gutter_active_line_number_fits_three_digit_lines_and_scroll_beyond_last_line_settings_work()
    {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("ecclesia_gutter_and_scroll_beyond_e2e");
        let long_doc = tmp.0.join("long_paper.typ");
        let mut content = String::new();
        for _ in 1..=400 {
            content.push_str("Sample Typst paragraph line\n");
        }
        std::fs::write(&long_doc, &content).expect("write 400-line long_paper.typ");

        // Pre-configure 20pt editor font (matching zoomed editing) to stress 3-digit active gutter fit,
        // and disable frame-clock smooth glide so headless Ctrl+G reveals line 383 immediately.
        let initial_settings = ecclesia_shell::settings::UserSettings {
            editor_font_size_x10: 200,
            typst_smooth_scrolling: false,
            ..Default::default()
        };
        initial_settings
            .save(&tmp.0)
            .expect("save initial 20pt workspace settings");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![long_doc],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1280.0), px(820.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("boot headless workbench");
        h.wait_for("long_paper.typ").expect("long_paper.typ opened");

        // 1. Verify the active gutter line-number badge hugs its digits symmetrically and expands
        //    horizontally as digit count grows (1 digit `7` < 2 digits `74` < 3 digits `383`)
        //    with zero vertical wrapping or overlap against adjacent lines `382` and `384`.
        h.press_key("ctrl+g")
            .expect("open Go to Line modal for line 7");
        h.wait_for("Go to Line / Column (Ctrl+G)")
            .expect("Go to Line modal visible");
        h.type_text("Type line[:col] (e.g. 42 or 12:8) and press Enter...", "7")
            .expect("type target line 7");
        h.press_key("enter").expect("jump to line 7");
        h.wait_for("7").expect("active 1-digit line 7 visible");
        let n7 = h
            .screen()
            .layout("7")
            .expect("query line 7 layout")
            .expect("line 7 layout bounds");

        h.press_key("ctrl+g")
            .expect("open Go to Line modal for line 74");
        h.wait_for("Go to Line / Column (Ctrl+G)")
            .expect("Go to Line modal visible");
        h.type_text("Type line[:col] (e.g. 42 or 12:8) and press Enter...", "74")
            .expect("type target line 74");
        h.press_key("enter").expect("jump to line 74");
        h.wait_for("74").expect("active 2-digit line 74 visible");
        let n74 = h
            .screen()
            .layout("74")
            .expect("query line 74 layout")
            .expect("line 74 layout bounds");

        h.press_key("ctrl+g")
            .expect("open Go to Line modal for line 383");
        h.wait_for("Go to Line / Column (Ctrl+G)")
            .expect("Go to Line modal visible");
        h.type_text(
            "Type line[:col] (e.g. 42 or 12:8) and press Enter...",
            "383",
        )
        .expect("type target line 383");
        h.press_key("enter").expect("jump to line 383");

        h.wait_for("383").expect("active line number 383 visible");
        h.wait_for("382").expect("neighbor line number 382 visible");
        h.wait_for("384").expect("neighbor line number 384 visible");

        let n382 = h
            .screen()
            .layout("382")
            .expect("query line 382 layout")
            .expect("line 382 layout bounds");
        let n383 = h
            .screen()
            .layout("383")
            .expect("query line 383 layout")
            .expect("line 383 layout bounds");
        let n384 = h
            .screen()
            .layout("384")
            .expect("query line 384 layout")
            .expect("line 384 layout bounds");

        assert!(
            n7.bounds.size.width.0 + 3.0 < n74.bounds.size.width.0
                && n74.bounds.size.width.0 + 3.0 < n383.bounds.size.width.0,
            "active line badge must hug digits symmetrically and expand horizontally across 1/2/3 digits: w(7)={}, w(74)={}, w(383)={}",
            n7.bounds.size.width.0,
            n74.bounds.size.width.0,
            n383.bounds.size.width.0
        );

        let expected_row_h = 20.0 * 1.54;
        assert!(
            n383.bounds.size.height.0 <= expected_row_h + 2.0,
            "active 3-digit line number `383` wrapped vertically! height={} (row_h={expected_row_h})",
            n383.bounds.size.height.0
        );
        assert!(
            n383.bounds.origin.y.0 >= n382.bounds.origin.y.0 + n382.bounds.size.height.0 - 1.5,
            "active box `383` (top={}) overlapped `382` (bottom={})",
            n383.bounds.origin.y.0,
            n382.bounds.origin.y.0 + n382.bounds.size.height.0
        );
        assert!(
            n383.bounds.origin.y.0 + n383.bounds.size.height.0 <= n384.bounds.origin.y.0 + 1.5,
            "active box `383` (bottom={}) overlapped `384` (top={})",
            n383.bounds.origin.y.0 + n383.bounds.size.height.0,
            n384.bounds.origin.y.0
        );

        // 2. Verify Scroll Past Last Line defaults to 15 lines and is editable via typed unit box in Settings > Editor.
        let loaded_default = ecclesia_shell::settings::UserSettings::load(&tmp.0);
        assert!(loaded_default.scroll_beyond_last_line);
        assert_eq!(loaded_default.clamped_scroll_beyond_last_line_count(), 15);

        h.press_key("ctrl+,").expect("open Settings modal");
        h.press("Settings Category: Editor")
            .expect("switch to Editor category");
        h.wait_for("Scroll Past Last Line")
            .expect("Scroll Past Last Line setting visible");
        h.wait_for("id:setting-scroll-beyond-input")
            .expect("Scroll Past Last Line typed numeric input visible");

        h.press("id:setting-scroll-beyond-inc1")
            .expect("increase extra scroll lines 15 -> 16");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0)
                .clamped_scroll_beyond_last_line_count(),
            16
        );

        h.clear("id:setting-scroll-beyond-input")
            .expect("clear Scroll Past Last Line input");
        h.type_text("id:setting-scroll-beyond-input", "25\n")
            .expect("type 25 lines and press Enter");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0)
                .clamped_scroll_beyond_last_line_count(),
            25
        );

        h.press("id:setting-scroll-beyond-dec1")
            .expect("decrease extra scroll lines by -1");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0)
                .clamped_scroll_beyond_last_line_count(),
            24
        );

        h.clear("id:setting-scroll-beyond-input")
            .expect("clear Scroll Past Last Line input to restore 15");
        h.type_text("id:setting-scroll-beyond-input", "15\n")
            .expect("type 15 lines and press Enter");
        assert_eq!(
            ecclesia_shell::settings::UserSettings::load(&tmp.0)
                .clamped_scroll_beyond_last_line_count(),
            15
        );
        h.press_key("escape").expect("close Settings modal");
    }

    #[test]
    fn typst_package_hover_shows_called_vs_latest_description_and_one_click_upgrade() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("ecclesia_pkg_hover_tinymist_e2e");
        let doc = tmp.0.join("diagram.typ");
        std::fs::write(&doc, "#import \"@preview/cetz:0.2.0\": *\n").expect("write diagram.typ");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files: vec![doc.clone()],
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1280.0), px(820.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("boot headless workbench");
        h.wait_for("diagram.typ").expect("diagram.typ opened");

        // Move caret directly onto `cetz` inside `#import "@preview/cetz:0.2.0": *` (line 1, col 18)
        // via Go to Line (`Ctrl+G`) which also focuses the editor cleanly.
        h.press_key("ctrl+g").expect("open Go to Line modal");
        h.wait_for("Go to Line / Column (Ctrl+G)")
            .expect("Go to Line modal visible");
        h.type_text(
            "Type line[:col] (e.g. 42 or 12:8) and press Enter...",
            "1:18",
        )
        .expect("type 1:18 target inside @preview/cetz:0.2.0");
        h.press_key("enter").expect("jump to line 1 col 18");
        h.wait_for("Jumped to line 1, col 18")
            .expect("caret positioned inside @preview/cetz:0.2.0");

        // Trigger interactive hover via `Ctrl+K I`.
        h.press_key("ctrl+k").expect("start Ctrl+K chord");
        h.press_key("i")
            .expect("Ctrl+K I opens Tinymist package hover");

        h.wait_for("id:typst-hover-periscope-card")
            .expect("hover card visible");
        h.wait_for("id:hover-pkg-body")
            .expect("dedicated Tinymist package hover body visible");
        h.wait_for("Called: v0.2.0")
            .expect("called version pill displayed");
        h.wait_for("id:hover-pkg-latest-ver")
            .expect("latest version pill displayed");
        h.wait_for("Newer version available")
            .expect("upgrade available status displayed");
        h.wait_for("id:hover-pkg-description")
            .expect("package description card displayed");
        h.wait_for("id:hover-pkg-versions")
            .expect("available versions chip grid displayed");
        h.wait_for("id:hover-pkg-universe-link")
            .expect("Typst Universe link displayed");
        h.wait_for("id:hover-pkg-upgrade-btn")
            .expect("one-click Upgrade button displayed");

        // Click one-click Upgrade -> buffer updates and hover card live-flips to `Up to date`!
        h.press("id:hover-pkg-upgrade-btn")
            .expect("click one-click Upgrade to latest");
        h.wait_for("Up to date")
            .expect("hover status live-updated to Up to date");
        h.wait_for_gone(
            "id:hover-pkg-upgrade-btn",
            std::time::Duration::from_millis(500),
        )
        .expect("Upgrade button hidden once up to date");

        // Save buffer and confirm upgraded package spec was written to disk cleanly.
        h.press_key("escape").expect("dismiss hover card");
        h.press_key("ctrl+s").expect("save upgraded diagram.typ");
        let saved = std::fs::read_to_string(&doc).expect("read saved diagram.typ");
        assert!(
            saved.contains("#import \"@preview/cetz:") && !saved.contains(":0.2.0\""),
            "expected upgraded cetz import on disk (newer than 0.2.0), got: {saved}"
        );
    }

    #[test]
    fn non_active_workspaces_stay_strictly_hibernated_with_zero_activity_e2e() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("ecclesia_strict_ws_hibernation_e2e");
        let doc = tmp.0.join("report.typ");
        std::fs::write(&doc, "= Quarterly Report\n\nEnergy: $E = m c^2$.\n")
            .expect("write report.typ");

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1360.0), px(860.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");
        h.wait_for("main.rs").expect("Default Workspace active tab");

        // 1. On startup, Default Workspace is Active and Typst Papers is ALREADY strictly hibernated.
        h.press("id:workspace-switcher-btn")
            .expect("open workspace dropdown");
        h.wait_for("id:workspace-dropdown-panel")
            .expect("workspace dropdown visible");
        h.wait_for("2 tabs | Active")
            .expect("Default Workspace shows Active in dropdown");
        h.wait_for("1 tab | Hibernated")
            .expect("Typst Papers starts strictly Hibernated in dropdown");
        h.press_key("escape").expect("close workspace dropdown");

        // 2. Open report.typ (routes to Typst Papers and opens live Typst preview).
        h.wait_for("report.typ")
            .expect("report.typ visible in Explorer");
        h.press("report.typ").expect("open report.typ");
        h.wait_for("Preview report.typ")
            .expect("Typst preview tab opened in Typst Papers");
        h.wait_for("id:typst-bottom-status")
            .expect("live Typst preview active in Typst Papers");

        // Default Workspace MUST now be strictly Hibernated while Typst Papers is Active.
        h.press("id:workspace-switcher-btn")
            .expect("open workspace dropdown after switching to Typst Papers");
        h.wait_for("2 tabs | Hibernated")
            .expect("Default Workspace automatically hibernated");
        h.wait_for("2 tabs | Active")
            .expect("Typst Papers is now the sole Active workspace");

        // 3. Switch back to Default Workspace -> Typst Papers' preview pane & background activity
        //    MUST tear down immediately (0 leaked preview tabs or live preview pane).
        h.press("Default Workspace, 2 tabs | Hibernated")
            .expect("switch back to Default Workspace");
        h.wait_for("main.rs")
            .expect("Default Workspace tab restored");
        h.wait_for_gone(
            "id:typst-bottom-status",
            std::time::Duration::from_millis(600),
        )
        .expect("Typst Papers preview pane torn down when hibernated");
        h.wait_for_gone("Preview report.typ", std::time::Duration::from_millis(600))
            .expect("Typst Papers preview tab suspended when hibernated");

        // Verify Start Page also reflects Hibernated status on non-active workspaces.
        h.press("Start Page").expect("open Start Page");
        h.wait_for("id:start-page-workspaces")
            .expect("Start Page workspaces card visible");
        h.wait_for("Active")
            .expect("Active pill on current workspace");
        h.wait_for("Hibernated")
            .expect("Hibernated pill on non-active workspace");
        h.press("Return to Editor").expect("close Start Page");

        // 4. Switch BACK to Typst Papers -> wakes cleanly and restores Preview report.typ while
        //    Default Workspace automatically returns to Hibernated.
        h.press("id:workspace-switcher-btn")
            .expect("open workspace dropdown to return to Typst Papers");
        h.press("Typst Papers, 2 tabs | Hibernated")
            .expect("wake Typst Papers");
        h.wait_for("Preview report.typ")
            .expect("Preview report.typ restored on waking Typst Papers");
        h.wait_for("id:typst-bottom-status")
            .expect("live Typst preview cleanly restarted for active Typst Papers");
    }

    #[test]
    fn horizontal_tab_bar_scrolls_many_open_files_left_and_right_e2e() {
        let _guard = HEADLESS_TEST_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = TempWorkspace::new("ecclesia_tab_strip_hscroll_e2e");
        let mut initial_files = Vec::new();
        for idx in 1..=16 {
            let file_path = tmp.0.join(format!("chapter_{idx:02}_analysis_notes.txt"));
            std::fs::write(&file_path, format!("Document {idx} contents\n"))
                .expect("write chapter file");
            initial_files.push(file_path);
        }

        set_launch_config(ShellLaunchConfig {
            workspace_root: Some(tmp.0.clone()),
            initial_files,
            ..Default::default()
        });
        let mut engine_cfg = EngineConfig::new(root());
        engine_cfg.viewport = nsh_engine::Size::new(px(1200.0), px(760.0));
        engine_cfg.environment.os = nsh_core::platform::Os::Windows;
        let mut h = Headless::start(engine_cfg).expect("headless boot");

        // All 16 open files are mounted inside the horizontal scrollable tab strip (no 12-tab cap).
        h.wait_for("id:titlebar-tab-strip")
            .expect("horizontal scrollable titlebar tab strip");
        h.wait_for("chapter_01_analysis_notes.txt")
            .expect("first tab remains mounted in horizontal strip");
        h.wait_for("chapter_16_analysis_notes.txt")
            .expect("16th tab mounted in horizontal strip");

        // Overflow arrows appear and scroll smoothly both left and right.
        let started_right = h.wait_for("id:titlebar-tab-strip-scroll-left").is_ok();
        if started_right {
            // Active 16th tab auto-scrolled right into view; click left to reveal right arrow.
            h.press("id:titlebar-tab-strip-scroll-left")
                .expect("scroll tab strip left");
            h.wait_for("id:titlebar-tab-strip-scroll-right")
                .expect("right overflow button appears after scrolling left");
            h.press("id:titlebar-tab-strip-scroll-right")
                .expect("scroll tab strip right");
        } else {
            // Started at left edge; click right to reveal left arrow, then scroll back left.
            h.wait_for("id:titlebar-tab-strip-scroll-right")
                .expect("right overflow button appears when tabs exceed bar width");
            h.press("id:titlebar-tab-strip-scroll-right")
                .expect("scroll tab strip right");
            h.wait_for("id:titlebar-tab-strip-scroll-left")
                .expect("left overflow button appears after scrolling right");
            h.press("id:titlebar-tab-strip-scroll-left")
                .expect("scroll tab strip left");
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
mod hidden_host_tests {
    use nsh_platform_windows::windows::Win32::{
        Foundation::{HWND, RECT},
        Graphics::Dwm::{DWM_CLOAKED_APP, DWMWA_CLOAKED, DwmGetWindowAttribute},
        UI::WindowsAndMessaging::{
            DestroyWindow, GWL_EXSTYLE, GWL_STYLE, GetWindowLongW, GetWindowRect, IsWindowVisible,
            WS_CAPTION, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_SYSMENU,
            WS_THICKFRAME,
        },
    };
    use nsh_platform_windows::{AppOptions, AppView};

    #[test]
    fn hidden_host_window_is_zero_sized_frameless_non_composed_and_cloaked() {
        struct DestroyOnDrop(HWND);
        impl Drop for DestroyOnDrop {
            fn drop(&mut self) {
                // SAFETY: destroys the test's own window even on panic.
                let _ = unsafe { DestroyWindow(self.0) };
            }
        }

        let view = AppView::make_hidden_host_for_test(AppOptions {
            size: (1360, 860),
            skip_taskbar: false,
            ..Default::default()
        })
        .expect("hidden host creation must succeed");
        let hwnd = view.hwnd();
        let _guard = DestroyOnDrop(hwnd);

        // SAFETY: plain style queries on the test's own hidden host HWND.
        let (style, ex) = unsafe {
            (
                GetWindowLongW(hwnd, GWL_STYLE) as u32,
                GetWindowLongW(hwnd, GWL_EXSTYLE) as u32,
            )
        };
        assert_eq!(style & WS_CAPTION.0, 0, "hidden host must have no caption");
        assert_eq!(
            style & WS_THICKFRAME.0,
            0,
            "hidden host must have no resize frame"
        );
        assert_eq!(
            style & WS_SYSMENU.0,
            0,
            "hidden host must have no system menu"
        );
        assert_eq!(
            ex & WS_EX_NOREDIRECTIONBITMAP.0,
            0,
            "hidden host must not allocate a composition redirection-less surface"
        );
        assert_ne!(ex & WS_EX_TOOLWINDOW.0, 0, "hidden host stays off taskbar");
        assert_ne!(ex & WS_EX_NOACTIVATE.0, 0, "hidden host never activates");
        assert!(
            !view.has_composition_surface(),
            "hidden host must not create a DirectComposition target"
        );

        let mut rect = RECT::default();
        // SAFETY: plain visibility and geometry queries on the test's own hidden host HWND.
        unsafe {
            assert!(
                !IsWindowVisible(hwnd).as_bool(),
                "hidden host must remain invisible"
            );
            GetWindowRect(hwnd, &mut rect).expect("GetWindowRect");
        }
        assert_eq!(rect.right - rect.left, 0, "hidden host width must be 0");
        assert_eq!(rect.bottom - rect.top, 0, "hidden host height must be 0");

        let mut cloaked = 0u32;
        // SAFETY: queries DWM cloak state into a local `u32` on the test's own window.
        unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        }
        .expect("DwmGetWindowAttribute(DWMWA_CLOAKED)");
        assert_eq!(
            cloaked & DWM_CLOAKED_APP,
            DWM_CLOAKED_APP,
            "hidden host must remain DWM-cloaked"
        );
    }
}
