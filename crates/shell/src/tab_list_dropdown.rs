#![forbid(unsafe_code)]
//! Top-right Tab List dropdown trigger and searchable, resizable
//! accordion overlay (`Ctrl+Shift+A`) with Home quick-jump, overflow actions menu, and four
//! counted collapsible sections (**Open Tabs**, **Inactive Tabs**, **Duplicate Tabs**, and
//! **Recently Closed Tabs**).

use std::sync::OnceLock;

use ecclesia_search::{Base64Variant, base64_encode};
use ecclesia_ui::controls::{bar_tooltip, close_x_button};
use ecclesia_ui::file_icons::{FileTypeIcon, file_type_icon_view};
use ecclesia_ui::icons::{Icon, bold_chevron_down_view, icon_view_tinted};
use nsh_base::{MenuEvent, MenuItemElement, button, input, menu, menu_item, menu_separator, theme};
use nsh_core::EllipsizeMode;
use nsh_core::element::{AdaptiveColor, BorderCurve};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::tab_context_menu::stack_color_hsla;
use crate::workbench::{
    ClosedItem, EditorTab, StackColor, TabId, TabKind, WorkbenchState, WorkspaceId,
};

/// Fixed 2 cm (~76 logical px at 96 DPI) draggable titlebar spacer kept to the left of the
/// top-right Tab List dropdown icon so dragging the window never accidentally opens the list.
pub const TITLEBAR_DROPDOWN_LEFT_SPACER_PX: f32 = 76.0;

/// Breathing margin (in logical points) kept clear of the fading edge when auto-scrolling
/// an active tab into view inside the horizontal titlebar tab strip.
const TAB_STRIP_REVEAL_MARGIN_PX: f32 = 12.0;

/// Computes `(can_scroll_left, can_scroll_right, max_scroll_x)` for the horizontal open-file
/// tab strip from its live scroll offset, viewport width, and total content width.
#[must_use]
pub fn compute_tab_strip_overflow(
    scroll_x: f32,
    viewport_w: f32,
    content_w: f32,
) -> (bool, bool, f32) {
    if !viewport_w.is_finite() || !content_w.is_finite() || viewport_w <= 0.0 || content_w <= 0.0 {
        return (false, false, 0.0);
    }
    let max_scroll_x = (content_w - viewport_w).max(0.0);
    if max_scroll_x <= 1.0 {
        return (false, false, 0.0);
    }
    let sx = if scroll_x.is_finite() {
        scroll_x.clamp(0.0, max_scroll_x)
    } else {
        0.0
    };
    (sx > 1.0, sx < max_scroll_x - 1.0, max_scroll_x)
}

/// Computes the next horizontal scroll offset when clicking the left (`direction < 0`) or
/// right (`direction > 0`) tab-strip overflow arrow button.
#[must_use]
pub fn compute_tab_strip_step_target(
    scroll_x: f32,
    viewport_w: f32,
    content_w: f32,
    direction: i8,
) -> f32 {
    let (_, _, max_scroll_x) = compute_tab_strip_overflow(scroll_x, viewport_w, content_w);
    if max_scroll_x <= 0.0 {
        return 0.0;
    }
    let sx = if scroll_x.is_finite() {
        scroll_x.clamp(0.0, max_scroll_x)
    } else {
        0.0
    };
    let step = (viewport_w * 0.65).clamp(160.0, 360.0);
    let sign = if direction < 0 {
        -1.0
    } else if direction > 0 {
        1.0
    } else {
        0.0
    };
    (sx + sign * step).clamp(0.0, max_scroll_x)
}

/// Computes the minimal horizontal scroll offset needed to bring an active tab at
/// `[tab_left, tab_left + tab_w]` cleanly inside the visible tab-strip viewport, or `None`
/// if it is already fully visible.
#[must_use]
pub fn compute_tab_scroll_into_view_x(
    scroll_x: f32,
    viewport_w: f32,
    content_w: f32,
    tab_left: f32,
    tab_w: f32,
) -> Option<f32> {
    if !tab_left.is_finite() || !tab_w.is_finite() || tab_w <= 0.0 {
        return None;
    }
    let (_, _, max_scroll_x) = compute_tab_strip_overflow(scroll_x, viewport_w, content_w);
    if max_scroll_x <= 0.5 {
        return None;
    }
    let sx = if scroll_x.is_finite() {
        scroll_x.clamp(0.0, max_scroll_x)
    } else {
        0.0
    };
    let tab_right = tab_left + tab_w;
    let margin = TAB_STRIP_REVEAL_MARGIN_PX.min(viewport_w * 0.25);
    let target = if tab_left < sx + margin {
        (tab_left - margin).clamp(0.0, max_scroll_x)
    } else if tab_right > sx + viewport_w - margin {
        (tab_right + margin - viewport_w).clamp(0.0, max_scroll_x)
    } else {
        return None;
    };
    if (target - sx).abs() < 1.0 {
        None
    } else {
        Some(target)
    }
}

/// Default width of the top-right tab-list dropdown in logical points.
const DEFAULT_WIDTH: f32 = 384.0;
/// Minimum user-resized width of the tab-list dropdown in logical points.
const MIN_WIDTH: f32 = 280.0;
/// Maximum user-resized width of the tab-list dropdown in logical points.
const MAX_WIDTH: f32 = 580.0;
/// Width delta applied by the overflow menu's Narrower / Wider actions.
const WIDTH_STEP: f32 = 40.0;
/// Width of the left-edge interactive drag handle in logical points.
const HANDLE_WIDTH: f32 = 8.0;

const TAB_OPEN_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 256 256"><path fill="#ffffff" d="M216 40H72a16 16 0 0 0-16 16v16H40a16 16 0 0 0-16 16v112a16 16 0 0 0 16 16h144a16 16 0 0 0 16-16v-16h16a16 16 0 0 0 16-16V56a16 16 0 0 0-16-16m-32 48v16H40V88Zm0 112H40v-80h144zm32-32h-16V88a16 16 0 0 0-16-16H72V56h144Z"/></svg>"##;
const TAB_INACTIVE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 256 256"><path fill="#ffffff" d="M240 96a8 8 0 0 1-8 8h-16v16a8 8 0 0 1-16 0v-16h-16a8 8 0 0 1 0-16h16V72a8 8 0 0 1 16 0v16h16a8 8 0 0 1 8 8m-96-40h8v8a8 8 0 0 0 16 0v-8h8a8 8 0 0 0 0-16h-8v-8a8 8 0 0 0-16 0v8h-8a8 8 0 0 0 0 16m72.77 97a8 8 0 0 1 1.43 8A96 96 0 1 1 95.07 37.8a8 8 0 0 1 10.6 9.06a88.07 88.07 0 0 0 103.47 103.47a8 8 0 0 1 7.63 2.67m-19.39 14.88c-1.79.09-3.59.14-5.38.14A104.11 104.11 0 0 1 88 64c0-1.79 0-3.59.14-5.38a80 80 0 1 0 109.24 109.24Z"/></svg>"##;
const TAB_DUPLICATE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 256 256"><path fill="#ffffff" d="M184 64H40a8 8 0 0 0-8 8v144a8 8 0 0 0 8 8h144a8 8 0 0 0 8-8V72a8 8 0 0 0-8-8m-8 144H48V80h128Zm48-168v144a8 8 0 0 1-16 0V48H72a8 8 0 0 1 0-16h144a8 8 0 0 1 8 8"/></svg>"##;
const DOTS_THREE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 256 256"><path fill="#ffffff" d="M140 128a12 12 0 1 1-12-12a12 12 0 0 1 12 12m56-12a12 12 0 1 0 12 12a12 12 0 0 0-12-12m-136 0a12 12 0 1 0 12 12a12 12 0 0 0-12-12"/></svg>"##;
const TRIANGLE_RIGHT_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="18" height="24" viewBox="0 0 18 24"><path fill="#ffffff" d="M7.2 4.3Q2.9 1 2.9 7.6L2.9 16.4Q2.9 23 7.2 19.7L12.94 15.3Q17.24 12 12.94 8.7Z"/></svg>"##;
const TRIANGLE_DOWN_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="18" viewBox="0 0 24 18"><path fill="#ffffff" d="M4.3 7.2Q1 2.9 7.6 2.9L16.4 2.9Q23 2.9 19.7 7.2L15.3 12.94Q12 17.24 8.7 12.94Z"/></svg>"##;

fn svg_data_uri(bytes: &[u8]) -> String {
    format!(
        "data:image/svg+xml;base64,{}",
        base64_encode(bytes, Base64Variant::Standard)
    )
}

fn tab_open_icon_src() -> String {
    static SRC: OnceLock<String> = OnceLock::new();
    SRC.get_or_init(|| svg_data_uri(TAB_OPEN_SVG)).clone()
}

fn tab_inactive_icon_src() -> String {
    static SRC: OnceLock<String> = OnceLock::new();
    SRC.get_or_init(|| svg_data_uri(TAB_INACTIVE_SVG)).clone()
}

fn tab_duplicate_icon_src() -> String {
    static SRC: OnceLock<String> = OnceLock::new();
    SRC.get_or_init(|| svg_data_uri(TAB_DUPLICATE_SVG)).clone()
}

fn dots_icon_src() -> String {
    static SRC: OnceLock<String> = OnceLock::new();
    SRC.get_or_init(|| svg_data_uri(DOTS_THREE_SVG)).clone()
}

fn disclosure_right_src() -> String {
    static SRC: OnceLock<String> = OnceLock::new();
    SRC.get_or_init(|| svg_data_uri(TRIANGLE_RIGHT_SVG)).clone()
}

fn disclosure_down_src() -> String {
    static SRC: OnceLock<String> = OnceLock::new();
    SRC.get_or_init(|| svg_data_uri(TRIANGLE_DOWN_SVG)).clone()
}

/// Compact rounded-square top-right Tab List dropdown trigger (`24 x 22 px`, `6px` continuous
/// radius, recessed tonal fill, crisp `1.5px` outline border, bold rounded-cap downward chevron).
///
/// Positioned immediately next to the 3 native Windows caption buttons on the right (forming a
/// crisp 4-icon right cluster) with a fixed `2 cm` draggable buffer to its left.
pub fn tab_list_trigger_button(
    is_open: Signal<bool>,
    on_toggle: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view().window_drag(false).flex_shrink(0.0).child(
        button()
            .test_id("titlebar-tab-list-btn")
            .accessibility_label("Open Tab List (Ctrl+Shift+A)")
            .tooltip(bar_tooltip("Open Tabs & Recently Closed (Ctrl+Shift+A)"))
            .has_popup(true)
            .expanded(move || Some(is_open.get()))
            .on_press(on_toggle)
            .cursor(Cursor::Pointer)
            .w(px(24.0))
            .h(px(22.0))
            .rounded(px(6.0))
            .border_curve(BorderCurve::Continuous)
            .border(px(1.5))
            .border_color(move || {
                if is_open.get() {
                    theme().foreground.opacity(0.58)
                } else {
                    theme().foreground.opacity(0.36)
                }
            })
            .bg(move || {
                if is_open.get() {
                    theme().foreground.opacity(0.18)
                } else {
                    theme().foreground.opacity(0.095)
                }
            })
            .items_center()
            .justify_center()
            .hover(|s| {
                s.bg(move || theme().foreground.opacity(0.16))
                    .border_color(move || theme().foreground.opacity(0.58))
            })
            .active(|s| s.bg(move || theme().foreground.opacity(0.22)))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .child(bold_chevron_down_view(13.5, move || theme().foreground)),
    )
}

/// Which of the four collapsible accordion section cards a header belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Open = 0,
    Inactive = 1,
    Duplicates = 2,
    Closed = 3,
}

impl Section {
    const fn test_id(self) -> &'static str {
        match self {
            Self::Open => "tab-list-section-open",
            Self::Inactive => "tab-list-section-inactive",
            Self::Duplicates => "tab-list-section-duplicates",
            Self::Closed => "tab-list-section-closed",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Open => "Open Tabs",
            Self::Inactive => "Inactive Tabs",
            Self::Duplicates => "Duplicate Tabs",
            Self::Closed => "Recently Closed Tabs",
        }
    }
}

/// Action performed when activating a row inside the Tab List dropdown.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RowAction {
    /// Switch to `workspace_id` and focus `tab_id`.
    Activate {
        workspace_id: WorkspaceId,
        tab_id: TabId,
    },
    /// Activate the primary copy and close the redundant duplicate copies in this group.
    CloseCopies {
        primary_ws: WorkspaceId,
        primary_id: TabId,
        extra_ids: Vec<TabId>,
    },
    /// Restore the closed item at `index` inside `WorkbenchState::closed_trash`.
    RestoreClosed(usize),
}

/// Target closed when pressing the hover-revealed close button on a row.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CloseTarget {
    Single(TabId),
    Duplicates(Vec<TabId>),
}

/// One displayed entry inside any of the four collapsible section cards.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TabEntry {
    key: String,
    title: String,
    search_blob: String,
    workspace_badge: String,
    active: bool,
    pinned: bool,
    tab_color: Option<StackColor>,
    action: RowAction,
}

impl TabEntry {
    fn matches(&self, needle: &str) -> bool {
        needle.is_empty() || self.search_blob.contains(needle)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DuplicateKey {
    DiskPath(String),
    WorkspaceTitle(WorkspaceId, String),
}

/// Shared reactive state and callbacks passed into each collapsible section card.
#[derive(Clone, Copy)]
struct TabListCx<FA, FC, FR, FX> {
    expanded: Signal<[bool; 4]>,
    query: Signal<String>,
    on_activate_tab: FA,
    on_close_tab: FC,
    on_restore_closed_index: FR,
    on_close: FX,
}

/// Clamps a candidate dropdown width to `[MIN_WIDTH, MAX_WIDTH]`, falling back to
/// [`DEFAULT_WIDTH`] for non-finite inputs.
fn clamp_dropdown_width(width: f32) -> f32 {
    if !width.is_finite() {
        return DEFAULT_WIDTH;
    }
    width.clamp(MIN_WIDTH, MAX_WIDTH)
}

/// Steps the dropdown width by `delta` and clamps the result to `[MIN_WIDTH, MAX_WIDTH]`.
fn step_dropdown_width(current: f32, delta: f32) -> f32 {
    clamp_dropdown_width(current + delta)
}

/// Normalizes a disk path for duplicate comparison (`\` -> `/`, collapsed slashes, trimmed
/// trailing slash, and case-folded on Windows or drive-letter paths).
fn normalize_disk_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let replaced = trimmed.replace('\\', "/");
    let mut collapsed = String::with_capacity(replaced.len());
    let mut prev_slash = false;
    for ch in replaced.chars() {
        if ch == '/' {
            if !prev_slash {
                collapsed.push('/');
            }
            prev_slash = true;
        } else {
            collapsed.push(ch);
            prev_slash = false;
        }
    }
    let bytes = collapsed.as_bytes();
    let is_drive_root = bytes.len() == 3 && bytes[1] == b':' && bytes[2] == b'/';
    let stripped = if collapsed.len() > 1 && !is_drive_root {
        collapsed.trim_end_matches('/')
    } else {
        collapsed.as_str()
    };
    let is_windows_drive = stripped.as_bytes().get(1) == Some(&b':');
    if cfg!(target_os = "windows") || is_windows_drive {
        Some(stripped.to_lowercase())
    } else {
        Some(stripped.to_owned())
    }
}

fn duplicate_key_for_tab(tab: &EditorTab) -> Option<DuplicateKey> {
    if let TabKind::File { path: Some(raw) } = &tab.kind
        && let Some(normalized) = normalize_disk_path(raw)
    {
        return Some(DuplicateKey::DiskPath(normalized));
    }
    let title = tab.title.trim().to_ascii_lowercase();
    if title.is_empty() {
        None
    } else {
        Some(DuplicateKey::WorkspaceTitle(tab.workspace_id, title))
    }
}

fn tab_path_text(tab: &EditorTab) -> &str {
    match &tab.kind {
        TabKind::File { path: Some(p) } => p.as_str(),
        TabKind::DirectoryBuffer { dir_path } => dir_path.as_str(),
        _ => "",
    }
}

fn workspace_name_for(wb: &WorkbenchState, ws_id: WorkspaceId) -> String {
    wb.workspaces
        .iter()
        .find(|ws| ws.id == ws_id)
        .map(|ws| {
            let trimmed = ws.name.trim();
            if trimmed.is_empty() {
                "Workspace".to_owned()
            } else {
                trimmed.to_owned()
            }
        })
        .unwrap_or_else(|| "Workspace".to_owned())
}

/// Orders every open tab across all workspaces with the active workspace first and each
/// workspace's tabs in visual strip order (pinned first).
fn ordered_open_tabs(wb: &WorkbenchState) -> Vec<&EditorTab> {
    let mut ordered_ws_ids = Vec::with_capacity(wb.workspaces.len());
    if wb.workspaces.iter().any(|w| w.id == wb.active_workspace) {
        ordered_ws_ids.push(wb.active_workspace);
    }
    for ws in &wb.workspaces {
        if ws.id != wb.active_workspace {
            ordered_ws_ids.push(ws.id);
        }
    }

    let mut tabs = Vec::with_capacity(wb.tabs.len());
    for ws_id in &ordered_ws_ids {
        tabs.extend(wb.workspace_tabs(*ws_id));
    }
    for tab in &wb.tabs {
        if !ordered_ws_ids.contains(&tab.workspace_id) {
            tabs.push(tab);
        }
    }
    tabs
}

fn collect_duplicate_groups(wb: &WorkbenchState) -> Vec<(&EditorTab, Vec<&EditorTab>)> {
    let active_id = wb.active_tab().map(|t| t.id);
    let mut groups: Vec<(DuplicateKey, Vec<&EditorTab>)> = Vec::new();
    for tab in ordered_open_tabs(wb) {
        let Some(key) = duplicate_key_for_tab(tab) else {
            continue;
        };
        if let Some((_, members)) = groups.iter_mut().find(|(k, _)| *k == key) {
            members.push(tab);
        } else {
            groups.push((key, vec![tab]));
        }
    }
    groups
        .into_iter()
        .filter(|(_, members)| members.len() > 1)
        .map(|(_, members)| {
            // Keep one primary copy per group: prefer pinned active tab, then any pinned tab
            // (pinned tabs resist close), then the active tab of the active workspace, else first.
            let primary_pos = members
                .iter()
                .position(|t| t.pinned && Some(t.id) == active_id)
                .or_else(|| members.iter().position(|t| t.pinned))
                .or_else(|| members.iter().position(|t| Some(t.id) == active_id))
                .unwrap_or(0);
            let primary = members[primary_pos];
            (primary, members)
        })
        .collect()
}

/// Returns the [`TabId`]s of redundant duplicate tabs that can be closed while retaining one
/// primary copy per duplicate group (never returning pinned tabs).
///
/// Tabs are grouped as duplicates when they share the same normalized disk path
/// (`TabKind::File { path: Some(..) }`) or, for untitled and non-file tabs, when they share an
/// identical title within the same workspace.
#[must_use]
pub fn duplicate_tab_ids_to_close(wb: &WorkbenchState) -> Vec<TabId> {
    let mut to_close = Vec::new();
    for (primary, members) in collect_duplicate_groups(wb) {
        for tab in members {
            if tab.id != primary.id && !tab.pinned {
                to_close.push(tab.id);
            }
        }
    }
    to_close
}

/// Collects all open tabs across all workspaces (active workspace first) matching `query`.
fn collect_open_entries(wb: &WorkbenchState, query: &str) -> Vec<TabEntry> {
    let needle = query.trim().to_ascii_lowercase();
    let active_id = wb.active_tab().map(|t| t.id);

    ordered_open_tabs(wb)
        .into_iter()
        .map(|tab| {
            let ws_name = workspace_name_for(wb, tab.workspace_id);
            let is_active = Some(tab.id) == active_id && tab.workspace_id == wb.active_workspace;
            TabEntry {
                key: format!("open:{}", tab.id.0),
                search_blob: format!(
                    "{} {} {}",
                    tab.title.to_ascii_lowercase(),
                    tab_path_text(tab).to_ascii_lowercase(),
                    ws_name.to_ascii_lowercase()
                ),
                title: tab.title.clone(),
                workspace_badge: ws_name,
                active: is_active,
                pinned: tab.pinned,
                tab_color: tab.tab_color,
                action: RowAction::Activate {
                    workspace_id: tab.workspace_id,
                    tab_id: tab.id,
                },
            }
        })
        .filter(|entry| entry.matches(&needle))
        .collect()
}

/// Collects all open tabs that are not the active tab of the active workspace (or are hibernated
/// or located in another workspace), filtered by `query`.
fn collect_inactive_entries(wb: &WorkbenchState, query: &str) -> Vec<TabEntry> {
    let needle = query.trim().to_ascii_lowercase();
    let active_id = wb.active_tab().map(|t| t.id);

    ordered_open_tabs(wb)
        .into_iter()
        .filter(|tab| {
            Some(tab.id) != active_id || tab.workspace_id != wb.active_workspace || tab.hibernated
        })
        .map(|tab| {
            let ws_name = workspace_name_for(wb, tab.workspace_id);
            TabEntry {
                key: format!("inactive:{}", tab.id.0),
                search_blob: format!(
                    "{} {} {}",
                    tab.title.to_ascii_lowercase(),
                    tab_path_text(tab).to_ascii_lowercase(),
                    ws_name.to_ascii_lowercase()
                ),
                title: tab.title.clone(),
                workspace_badge: ws_name,
                active: false,
                pinned: tab.pinned,
                tab_color: tab.tab_color,
                action: RowAction::Activate {
                    workspace_id: tab.workspace_id,
                    tab_id: tab.id,
                },
            }
        })
        .filter(|entry| entry.matches(&needle))
        .collect()
}

/// Collects duplicate tab groups matching `query`, keeping one primary copy per group.
fn collect_duplicate_entries(wb: &WorkbenchState, query: &str) -> Vec<TabEntry> {
    let needle = query.trim().to_ascii_lowercase();

    collect_duplicate_groups(wb)
        .into_iter()
        .map(|(primary, members)| {
            let ws_name = workspace_name_for(wb, primary.workspace_id);
            let title = format!("Keep one of {} tabs of {}", members.len(), primary.title);
            let mut search_blob = format!(
                "{} {} {}",
                title.to_ascii_lowercase(),
                tab_path_text(primary).to_ascii_lowercase(),
                ws_name.to_ascii_lowercase()
            );
            for tab in &members {
                let member_ws = workspace_name_for(wb, tab.workspace_id);
                search_blob.push(' ');
                search_blob.push_str(&tab.title.to_ascii_lowercase());
                let path_str = tab_path_text(tab);
                if !path_str.is_empty() {
                    search_blob.push(' ');
                    search_blob.push_str(&path_str.to_ascii_lowercase());
                }
                search_blob.push(' ');
                search_blob.push_str(&member_ws.to_ascii_lowercase());
            }
            let extra_ids: Vec<TabId> = members
                .iter()
                .filter(|t| t.id != primary.id && !t.pinned)
                .map(|t| t.id)
                .collect();
            TabEntry {
                key: format!("dup:{}", primary.id.0),
                title,
                search_blob,
                workspace_badge: ws_name,
                active: false,
                pinned: primary.pinned,
                tab_color: primary.tab_color,
                action: RowAction::CloseCopies {
                    primary_ws: primary.workspace_id,
                    primary_id: primary.id,
                    extra_ids,
                },
            }
        })
        .filter(|entry| entry.matches(&needle))
        .collect()
}

/// Collects recently closed tabs and stacks from `WorkbenchState::closed_trash` in reverse
/// chronological order (most recently closed first), preserving each entry's original trash index.
fn collect_closed_entries(wb: &WorkbenchState, query: &str) -> Vec<TabEntry> {
    let needle = query.trim().to_ascii_lowercase();

    wb.closed_trash
        .iter()
        .enumerate()
        .rev()
        .map(|(idx, item)| match item {
            ClosedItem::SingleTab(tab) => {
                let ws_name = workspace_name_for(wb, tab.workspace_id);
                TabEntry {
                    key: format!("closed:{idx}:{}", tab.id.0),
                    search_blob: format!(
                        "{} {} {}",
                        tab.title.to_ascii_lowercase(),
                        tab_path_text(tab).to_ascii_lowercase(),
                        ws_name.to_ascii_lowercase()
                    ),
                    title: tab.title.clone(),
                    workspace_badge: ws_name,
                    active: false,
                    pinned: false,
                    tab_color: tab.tab_color,
                    action: RowAction::RestoreClosed(idx),
                }
            }
            ClosedItem::Stack { stack, tabs } => {
                let ws_name = workspace_name_for(wb, stack.workspace_id);
                let tab_word = if tabs.len() == 1 { "tab" } else { "tabs" };
                let title = format!("Stack: {} ({} {tab_word})", stack.name, tabs.len());
                let mut search_blob = format!(
                    "{} {} {}",
                    title.to_ascii_lowercase(),
                    stack.name.to_ascii_lowercase(),
                    ws_name.to_ascii_lowercase()
                );
                for tab in tabs {
                    search_blob.push(' ');
                    search_blob.push_str(&tab.title.to_ascii_lowercase());
                    let path_str = tab_path_text(tab);
                    if !path_str.is_empty() {
                        search_blob.push(' ');
                        search_blob.push_str(&path_str.to_ascii_lowercase());
                    }
                }
                TabEntry {
                    key: format!("closed:{idx}:stack:{}", stack.id.0),
                    title,
                    search_blob,
                    workspace_badge: ws_name,
                    active: false,
                    pinned: false,
                    tab_color: Some(stack.color),
                    action: RowAction::RestoreClosed(idx),
                }
            }
        })
        .filter(|entry| entry.matches(&needle))
        .collect()
}

/// Renders the top-right anchored, resizable, searchable Tab List dropdown overlay when `open`
/// is `true`.
#[allow(clippy::too_many_arguments)]
pub fn tab_list_dropdown_overlay(
    open: Signal<bool>,
    wb: Signal<WorkbenchState>,
    home_open: Signal<bool>,
    title_bar_height: f32,
    on_open_home: impl Fn() + Copy + 'static,
    on_activate_tab: impl Fn(WorkspaceId, TabId) + Copy + 'static,
    on_close_tab: impl Fn(TabId) + Copy + 'static,
    on_close_duplicates: impl Fn() + Copy + 'static,
    on_restore_closed_index: impl Fn(usize) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let width = signal(DEFAULT_WIDTH);

    when(
        move || open.get(),
        move || {
            let query = signal(String::new());
            // Open Tabs starts expanded; clicking any section card header toggles it.
            let expanded = signal([true, false, false, false]);
            let drag_start = signal(None::<(f32, f32)>);
            let overflow_open = signal(false);

            let esc_opts = KeyOptions {
                scope: KeyScope::App,
                when: When::Always,
                repeat: false,
                pass_through: false,
                for_focus: false,
                over_focused: OverFocused::Always,
            };
            on_key_with("escape", esc_opts, move |_| {
                if overflow_open.get_untracked() {
                    overflow_open.set(false);
                } else if !query.with_untracked(String::is_empty) {
                    query.set(String::new());
                } else {
                    on_close();
                }
            });

            let open_entries = move || {
                let q = query.get();
                wb.with(|w| collect_open_entries(w, &q))
            };
            let inactive_entries = move || {
                let q = query.get();
                wb.with(|w| collect_inactive_entries(w, &q))
            };
            let duplicate_entries = move || {
                let q = query.get();
                wb.with(|w| collect_duplicate_entries(w, &q))
            };
            let closed_entries = move || {
                let q = query.get();
                wb.with(|w| collect_closed_entries(w, &q))
            };

            let has_duplicates = move || wb.with(|w| !duplicate_tab_ids_to_close(w).is_empty());

            let overflow_menu = menu()
                .open(move || Some(overflow_open.get()))
                .on_open_change(move |ev: &MenuEvent| {
                    if let MenuEvent::OpenChange(next, _) = ev {
                        overflow_open.set(*next);
                    }
                })
                .align(Align::End)
                .offset(px(4.0))
                .popup_class("p-1 rounded-xl border border-border bg-popover shadow-lg")
                .popup_style(|s| s.min_w(px(216.0)).max_w(px(320.0)))
                .trigger(
                    view()
                        .test_id("tab-list-overflow-btn")
                        .label("Tab list options")
                        .tooltip(bar_tooltip("Tab list options"))
                        .cursor(Cursor::Pointer)
                        .w(px(30.0))
                        .h(px(30.0))
                        .flex_shrink(0.0)
                        .rounded(px(6.0))
                        .border_curve(BorderCurve::Continuous)
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(
                            image(dots_icon_src())
                                .w(px(18.0))
                                .h(px(18.0))
                                .object_fit(ResizeMode::Contain)
                                .tint_color(move || theme().popover_foreground),
                        ),
                )
                .child(overflow_item("Expand All", move || {
                    expanded.set([true, true, true, true]);
                }))
                .child(overflow_item("Collapse All", move || {
                    expanded.set([false, false, false, false]);
                }))
                .child(
                    menu_separator()
                        .h(px(1.0))
                        .my(px(4.0))
                        .bg(move || theme().border),
                )
                .child(
                    overflow_item("Close All Duplicates", move || {
                        on_close_duplicates();
                    })
                    .disabled(move || !has_duplicates()),
                )
                .child(
                    menu_separator()
                        .h(px(1.0))
                        .my(px(4.0))
                        .bg(move || theme().border),
                )
                .child(
                    overflow_item("Narrower", move || {
                        width.update(|w| *w = step_dropdown_width(*w, -WIDTH_STEP));
                    })
                    .disabled(move || width.get() <= MIN_WIDTH),
                )
                .child(
                    overflow_item("Wider", move || {
                        width.update(|w| *w = step_dropdown_width(*w, WIDTH_STEP));
                    })
                    .disabled(move || width.get() >= MAX_WIDTH),
                );

            let home_btn = button()
                .test_id("tab-list-home-btn")
                .accessibility_label("Home")
                .tooltip(bar_tooltip("Home"))
                .cursor(Cursor::Pointer)
                .on_press(move || {
                    on_open_home();
                    on_close();
                })
                .w(px(36.0))
                .h(px(36.0))
                .flex_shrink(0.0)
                .rounded(px(8.0))
                .border_curve(BorderCurve::Continuous)
                .items_center()
                .justify_center()
                .border_1()
                .border_color(move || {
                    if home_open.get() {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .bg(move || {
                    if home_open.get() {
                        theme().accent
                    } else {
                        theme().background
                    }
                })
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.8))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(icon_view_tinted(Icon::Home, 18.0, move || {
                    if home_open.get() {
                        theme().primary
                    } else {
                        theme().foreground
                    }
                }));

            let search_bar = view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(12.0))
                .pt(px(12.0))
                .pb(px(10.0))
                .child(home_btn)
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(36.0))
                        .px(px(10.0))
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(8.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().background)
                        .border_1()
                        .border_color(move || theme().border)
                        .focus_within(|s| s.border_color(move || theme().primary))
                        .child(icon_view_tinted(Icon::Search, 16.0, move || {
                            theme().foreground
                        }))
                        .child(
                            input()
                                .test_id("tab-list-search-input")
                                .flex_1()
                                .min_w(px(0.0))
                                .value(move || query.get())
                                .placeholder("Search all tabs")
                                .label("Search all tabs")
                                .auto_correct(false)
                                .auto_focus(true)
                                .on_change(move |next: &str| query.set(next.to_owned()))
                                .text_size(px(13.5))
                                .text_color(move || theme().foreground)
                                .placeholder_color(move || color(theme().muted_foreground))
                                .caret_color(move || color(theme().foreground)),
                        )
                        .child(when(
                            move || query.with(|q| !q.is_empty()),
                            move || {
                                close_x_button("Clear search", 20.0, 10.0, 10.0, move || {
                                    query.set(String::new());
                                })
                            },
                        )),
                )
                .child(overflow_menu);

            let cx = TabListCx {
                expanded,
                query,
                on_activate_tab,
                on_close_tab,
                on_restore_closed_index,
                on_close,
            };

            let sections = scroll()
                .smooth_wheel(true)
                .fading_edge_length(|| nsh_core::FadingEdge::both(px(12.0)))
                .max_h(px(540.0))
                .child(
                    view()
                        .w_full()
                        .flex_col()
                        .pb(px(6.0))
                        .child(section_card(Section::Open, cx, open_entries))
                        .child(section_card(Section::Inactive, cx, inactive_entries))
                        .child(section_card(Section::Duplicates, cx, duplicate_entries))
                        .child(section_card(Section::Closed, cx, closed_entries)),
                );

            let resize_handle = view()
                .test_id("tab-list-resize-handle")
                .w(px(HANDLE_WIDTH))
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .cursor(Cursor::ColResize)
                .hover(|s| s.bg(move || theme().accent))
                .style_when(
                    move || drag_start.with(Option::is_some),
                    |s| s.bg(move || theme().accent),
                )
                .on_press_down(move |event: &PressEvent| {
                    drag_start.set(Some((event.page_position.x.0, width.get_untracked())));
                })
                .on_press_up(move |_: &PressEvent| drag_start.set(None))
                .on_mouse_up(move |_: &MouseEvent| drag_start.set(None))
                .child(
                    view()
                        .w(px(2.0))
                        .h(px(32.0))
                        .rounded_full()
                        .bg(move || theme().border),
                );

            let right_offset = if cfg!(target_os = "windows") {
                142.0
            } else {
                8.0
            };

            let card = view()
                .absolute()
                .top(px(title_bar_height + 4.0))
                .right(px(right_offset))
                .w(move || px(width.get()))
                .flex_row()
                .rounded(px(12.0))
                .border_curve(BorderCurve::Continuous)
                .overflow_hidden()
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(resize_handle)
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_col()
                        .child(search_bar)
                        .child(sections),
                );

            view()
                .test_id("tab-list-dropdown")
                .absolute()
                .inset_0()
                .on_mouse_move(move |event: &MouseEvent| {
                    let Some((start_x, start_w)) = drag_start.get_untracked() else {
                        return;
                    };
                    if event.pressed_button.is_none() {
                        drag_start.set(None);
                        return;
                    }
                    let next = clamp_dropdown_width(start_w + (start_x - event.page_position.x.0));
                    width.set(next);
                })
                .on_mouse_up(move |_: &MouseEvent| {
                    if drag_start.get_untracked().is_some() {
                        drag_start.set(None);
                    }
                })
                .on_mouse_leave(move |_: &MouseEvent| {
                    if drag_start.get_untracked().is_some() {
                        drag_start.set(None);
                    }
                })
                // Click-outside dismiss backdrop
                .child(
                    button()
                        .accessibility_label("Dismiss Tab List")
                        .on_press(move || {
                            if drag_start.get_untracked().is_none() {
                                on_close();
                            }
                        })
                        .absolute()
                        .inset_0(),
                )
                .child(card)
        },
    )
}

fn section_icon_view(
    section: Section,
    tint: impl Fn() -> AdaptiveColor + Copy + 'static,
) -> AnyElement {
    let src = match section {
        Section::Open => tab_open_icon_src(),
        Section::Inactive => tab_inactive_icon_src(),
        Section::Duplicates => tab_duplicate_icon_src(),
        Section::Closed => return icon_view_tinted(Icon::Trash, 16.0, tint).into_element(),
    };
    image(src)
        .w(px(16.0))
        .h(px(16.0))
        .object_fit(ResizeMode::Contain)
        .tint_color(tint)
        .into_element()
}

fn section_card<FA, FC, FR, FX>(
    section: Section,
    cx: TabListCx<FA, FC, FR, FX>,
    entries: impl Fn() -> Vec<TabEntry> + Copy + 'static,
) -> View
where
    FA: Fn(WorkspaceId, TabId) + Copy + 'static,
    FC: Fn(TabId) + Copy + 'static,
    FR: Fn(usize) + Copy + 'static,
    FX: Fn() + Copy + 'static,
{
    let expanded = cx.expanded;
    let query = cx.query;
    let idx = section as usize;
    let title = section.title();

    let is_open = move || {
        let filtering = query.with(|q| !q.trim().is_empty());
        if filtering {
            !entries().is_empty()
        } else {
            expanded.with(|arr| arr[idx])
        }
    };
    let count = move || entries().len();

    let header_fg = move || {
        if is_open() {
            theme().foreground
        } else {
            theme().popover_foreground
        }
    };

    let section_icon = dynamic(move || section_icon_view(section, header_fg));

    let disclosure = dynamic(move || {
        let src = if is_open() {
            disclosure_down_src()
        } else {
            disclosure_right_src()
        };
        let (w, h) = if is_open() { (9.0, 7.0) } else { (7.0, 9.0) };
        image(src)
            .w(px(w))
            .h(px(h))
            .object_fit(ResizeMode::Contain)
            .tint_color(move || {
                if is_open() {
                    theme().foreground
                } else {
                    theme().muted_foreground
                }
            })
            .into_element()
    });

    let count_badge = view()
        .h(px(22.0))
        .min_w(px(24.0))
        .px(px(7.0))
        .rounded(px(5.0))
        .border_curve(BorderCurve::Continuous)
        .items_center()
        .justify_center()
        .bg(move || theme().muted)
        .child(
            text(move || count().to_string())
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .tabular_nums()
                .text_color(move || theme().foreground),
        );

    let header = button()
        .accessibility_label(title)
        .expanded(move || Some(is_open()))
        .cursor(Cursor::Pointer)
        .on_press(move || {
            expanded.update(|arr| arr[idx] = !arr[idx]);
        })
        .w_full()
        .h(px(36.0))
        .px(px(12.0))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .bg(move || {
            if is_open() {
                theme().secondary
            } else {
                theme().popover
            }
        })
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .w(px(12.0))
                .items_center()
                .justify_center()
                .child(disclosure),
        )
        .child(section_icon)
        .child(
            text(title)
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(header_fg),
        )
        .child(count_badge);

    let body = when(is_open, move || {
        let rows = each(
            entries,
            |entry: &TabEntry| entry.key.clone(),
            move |entry, _| tab_entry_row(entry, cx),
        );
        scroll()
            .smooth_wheel(true)
            .fading_edge_length(|| nsh_core::FadingEdge::both(px(12.0)))
            .max_h(px(360.0))
            .child(
                view()
                    .w_full()
                    .flex_col()
                    .py(px(4.0))
                    .child(rows)
                    .child(when(
                        move || entries().is_empty(),
                        move || {
                            view().px(px(14.0)).py(px(10.0)).child(
                                text("No tabs in this section")
                                    .text_size(px(12.0))
                                    .text_color(move || theme().muted_foreground),
                            )
                        },
                    )),
            )
    });

    view()
        .test_id(section.test_id())
        .w_full()
        .flex_col()
        .border_t_1()
        .border_color(move || theme().border)
        .bg(move || theme().popover)
        .child(header)
        .child(body)
}

fn tab_entry_row<FA, FC, FR, FX>(
    entry: ReadSignal<TabEntry>,
    cx: TabListCx<FA, FC, FR, FX>,
) -> impl IntoElement
where
    FA: Fn(WorkspaceId, TabId) + Copy + 'static,
    FC: Fn(TabId) + Copy + 'static,
    FR: Fn(usize) + Copy + 'static,
    FX: Fn() + Copy + 'static,
{
    let TabListCx {
        on_activate_tab,
        on_close_tab,
        on_restore_closed_index,
        on_close,
        ..
    } = cx;

    let title = move || entry.with(|e| e.title.clone());
    let badge = move || entry.with(|e| e.workspace_badge.clone());
    let active = move || entry.with(|e| e.active);
    let tab_color = move || entry.with(|e| e.tab_color);
    let pinned = move || entry.with(|e| e.pinned);
    let close_target = move || {
        entry.with(|e| match &e.action {
            RowAction::Activate { tab_id, .. } if !e.pinned => Some(CloseTarget::Single(*tab_id)),
            RowAction::CloseCopies { extra_ids, .. } if !extra_ids.is_empty() => {
                Some(CloseTarget::Duplicates(extra_ids.clone()))
            }
            RowAction::Activate { .. }
            | RowAction::CloseCopies { .. }
            | RowAction::RestoreClosed(_) => None,
        })
    };

    let main_btn = button()
        .accessibility_label(move || Some(SharedString::from(title())))
        .cursor(Cursor::Pointer)
        .on_press(move || {
            let action = entry.with_untracked(|e| e.action.clone());
            match action {
                RowAction::Activate {
                    workspace_id,
                    tab_id,
                } => {
                    on_activate_tab(workspace_id, tab_id);
                    on_close();
                }
                RowAction::CloseCopies {
                    primary_ws,
                    primary_id,
                    extra_ids,
                } => {
                    on_activate_tab(primary_ws, primary_id);
                    if extra_ids.is_empty() {
                        on_close();
                    } else {
                        for dup_id in extra_ids {
                            on_close_tab(dup_id);
                        }
                    }
                }
                RowAction::RestoreClosed(idx) => {
                    on_restore_closed_index(idx);
                    on_close();
                }
            }
        })
        .flex_1()
        .min_w(px(0.0))
        .h(px(34.0))
        .pl(px(10.0))
        .pr(px(4.0))
        .flex_row()
        .items_center()
        .gap(px(9.0))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(dynamic(move || {
            let kind = entry.with(|e| FileTypeIcon::from_filename(&e.title));
            file_type_icon_view(kind, || 18.0).into_element()
        }))
        .child(when(
            move || tab_color().is_some(),
            move || {
                view()
                    .w(px(7.0))
                    .h(px(7.0))
                    .rounded_full()
                    .flex_shrink(0.0)
                    .bg(move || {
                        tab_color().map_or_else(|| theme().primary, |c| stack_color_hsla(c).into())
                    })
            },
        ))
        .child(when(pinned, move || {
            icon_view_tinted(Icon::Pin, 14.0, move || theme().primary)
        }))
        .child(
            text(title)
                .flex_1()
                .min_w(px(0.0))
                .number_of_lines(1_u32)
                .text_overflow(EllipsizeMode::Middle)
                .text_size(px(13.0))
                .font_weight(FontWeight::NORMAL)
                .style_when(active, |s| s.font_weight(FontWeight::SEMIBOLD))
                .text_color(move || theme().foreground),
        )
        .child(
            view()
                .h(px(22.0))
                .min_w(px(0.0))
                .max_w(px(104.0))
                .overflow_hidden()
                .px(px(9.0))
                .flex_shrink(0.0)
                .rounded(px(5.0))
                .border_curve(BorderCurve::Continuous)
                .items_center()
                .justify_center()
                .bg(move || theme().muted)
                .child(
                    text(badge)
                        .min_w(px(0.0))
                        .number_of_lines(1_u32)
                        .text_overflow(EllipsizeMode::Middle)
                        .text_size(px(11.5))
                        .text_color(move || theme().muted_foreground),
                ),
        );

    view()
        .group()
        .w_full()
        .flex_row()
        .items_center()
        .pr(px(6.0))
        .hover(|s| s.bg(move || theme().accent))
        .focus_within(|s| s.bg(move || theme().accent))
        .child(main_btn)
        .child(when(
            move || close_target().is_some(),
            move || {
                let close_label = format!("Close {}", entry.with_untracked(|e| e.title.clone()));
                view()
                    .flex_shrink(0.0)
                    .opacity(0.0_f32)
                    .group_hover(|s| s.opacity(1.0_f32))
                    .group_focus_within(|s| s.opacity(1.0_f32))
                    .focus_within(|s| s.opacity(1.0_f32))
                    .child(close_x_button(close_label, 24.0, 12.5, 5.0, move || {
                        if let Some(target) = close_target() {
                            match target {
                                CloseTarget::Single(tid) => on_close_tab(tid),
                                CloseTarget::Duplicates(ids) => {
                                    for tid in ids {
                                        on_close_tab(tid);
                                    }
                                }
                            }
                        }
                    }))
            },
        ))
}

fn overflow_item(label: &'static str, select: impl Fn() + 'static) -> MenuItemElement {
    menu_item()
        .on_select(select)
        .accessibility_label(label)
        .cursor(Cursor::Pointer)
        .flex_row()
        .items_center()
        .min_h(px(30.0))
        .py(px(5.0))
        .px_2p5()
        .rounded(px(6.0))
        .hover(|s| s.bg(move || theme().accent))
        .focus(|s| s.bg(move || theme().accent))
        .disabled_style(|s| s.opacity(0.45))
        .child(
            text(label)
                .flex_auto()
                .min_w(px(0.0))
                .text_size(px(13.0))
                .text_color(move || theme().popover_foreground),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn starter_workbench() -> WorkbenchState {
        WorkbenchState::starter("fn main() {}", "= Demo", "print(1)")
    }

    #[test]
    fn titlebar_left_spacer_enforces_two_cm_buffer() {
        // 2.0 cm at 96 logical DPI = 75.59 logical px -> fixed 76.0 px.
        assert!((TITLEBAR_DROPDOWN_LEFT_SPACER_PX - 76.0).abs() < f32::EPSILON);
    }

    #[test]
    fn open_tabs_collector_orders_active_workspace_first_and_marks_active_tab() {
        let mut wb = starter_workbench();
        let research_ws = wb.create_workspace("Research Notes", StackColor::Blue);
        wb.switch_workspace(research_ws);
        let quantum_id = wb.open_tab(
            "quantum.typ",
            "typst",
            "= Quantum Notes\n",
            TabKind::File {
                path: Some("C:/notes/quantum.typ".to_owned()),
            },
            false,
        );

        let open = collect_open_entries(&wb, "");
        assert_eq!(open.len(), 4);
        assert_eq!(open[0].title, "quantum.typ");
        assert_eq!(open[0].workspace_badge, "Research Notes");
        assert!(open[0].active);
        assert_eq!(
            open[0].action,
            RowAction::Activate {
                workspace_id: research_ws,
                tab_id: quantum_id,
            }
        );
        // Only the active tab of the active workspace is marked active.
        assert_eq!(open.iter().filter(|e| e.active).count(), 1);
    }

    #[test]
    fn inactive_tabs_collector_excludes_active_tab_and_includes_other_workspaces_and_hibernated() {
        let mut wb = starter_workbench();
        let open = collect_open_entries(&wb, "");
        let inactive = collect_inactive_entries(&wb, "");

        assert_eq!(open.len(), 3);
        assert_eq!(inactive.len(), 2);
        assert!(inactive.iter().all(|e| !e.active));
        let titles: Vec<&str> = inactive.iter().map(|e| e.title.as_str()).collect();
        assert!(!titles.contains(&"main.rs"));
        assert!(titles.contains(&"script.py"));
        assert!(titles.contains(&"paper.typ"));

        // If the active tab itself is marked hibernated, it also surfaces under Inactive Tabs.
        let active_id = wb.active_tab().expect("active tab").id;
        if let Some(tab) = wb.tabs.iter_mut().find(|t| t.id == active_id) {
            tab.hibernated = true;
        }
        let inactive_with_hibernated = collect_inactive_entries(&wb, "");
        assert_eq!(inactive_with_hibernated.len(), 3);
    }

    #[test]
    fn duplicate_tabs_match_normalized_disk_paths_and_preserve_primary_copy() {
        let mut wb = starter_workbench();
        let ws1 = wb.active_workspace;
        let ws2 = wb.workspaces[1].id;

        let first_id = wb.open_tab(
            "thesis.typ",
            "typst",
            "= Thesis",
            TabKind::File {
                path: Some(r"C:\Papers\Thesis\thesis.typ".to_owned()),
            },
            false,
        );
        wb.switch_workspace(ws2);
        let second_id = wb.open_tab(
            "thesis.typ",
            "typst",
            "= Thesis",
            TabKind::File {
                path: Some("c:/papers/thesis/thesis.typ/".to_owned()),
            },
            false,
        );
        // Distinct disk path with identical filename must NOT be flagged as duplicate.
        let distinct_id = wb.open_tab(
            "thesis.typ",
            "typst",
            "= Other Thesis",
            TabKind::File {
                path: Some("C:/Other/thesis.typ".to_owned()),
            },
            false,
        );
        wb.switch_workspace(ws1);
        wb.activate_tab(first_id);

        let dup_entries = collect_duplicate_entries(&wb, "");
        assert_eq!(dup_entries.len(), 1);
        assert_eq!(dup_entries[0].title, "Keep one of 2 tabs of thesis.typ");
        assert_eq!(
            dup_entries[0].action,
            RowAction::CloseCopies {
                primary_ws: ws1,
                primary_id: first_id,
                extra_ids: vec![second_id],
            }
        );

        let to_close = duplicate_tab_ids_to_close(&wb);
        assert_eq!(to_close, vec![second_id]);
        assert!(!to_close.contains(&distinct_id));
    }

    #[test]
    fn duplicate_tabs_match_identical_untitled_titles_only_within_same_workspace() {
        let mut wb = starter_workbench();
        let ws1 = wb.active_workspace;
        let ws2 = wb.workspaces[1].id;

        let a1 = wb.open_tab(
            "scratch.md",
            "markdown",
            "a1",
            TabKind::File { path: None },
            false,
        );
        let a2 = wb.open_tab(
            "scratch.md",
            "markdown",
            "a2",
            TabKind::File { path: None },
            false,
        );
        // Same untitled title in a different workspace is not a duplicate.
        wb.switch_workspace(ws2);
        let other_ws_copy = wb.open_tab(
            "scratch.md",
            "markdown",
            "other",
            TabKind::File { path: None },
            false,
        );
        wb.switch_workspace(ws1);
        wb.activate_tab(a1);

        let dup_entries = collect_duplicate_entries(&wb, "");
        assert_eq!(dup_entries.len(), 1);
        assert_eq!(duplicate_tab_ids_to_close(&wb), vec![a2]);
        assert!(!duplicate_tab_ids_to_close(&wb).contains(&other_ws_copy));

        // Pinning the duplicate copy prevents it from being queued for close.
        wb.toggle_pin(a2);
        assert_eq!(duplicate_tab_ids_to_close(&wb), vec![a1]);
        wb.toggle_pin(a1);
        assert!(duplicate_tab_ids_to_close(&wb).is_empty());
    }

    #[test]
    fn recently_closed_collector_orders_reverse_chronologically_with_trash_indices() {
        let mut wb = starter_workbench();
        let first = wb.open_tab(
            "alpha.rs",
            "rust",
            "fn a() {}",
            TabKind::File {
                path: Some("C:/src/alpha.rs".to_owned()),
            },
            false,
        );
        let second = wb.open_tab(
            "beta.rs",
            "rust",
            "fn b() {}",
            TabKind::File { path: None },
            false,
        );
        let stack_tab = wb.open_tab(
            "gamma.rs",
            "rust",
            "fn g() {}",
            TabKind::File { path: None },
            false,
        );
        let stack_id = wb.create_stack("Algorithms", StackColor::Emerald, &[stack_tab]);

        assert!(wb.close_tab(first));
        assert!(wb.close_tab(second));
        assert!(wb.close_stack(stack_id));

        let closed = collect_closed_entries(&wb, "");
        assert_eq!(closed.len(), 3);
        // Most recent (index 2: Algorithms stack) comes first.
        assert_eq!(closed[0].title, "Stack: Algorithms (1 tab)");
        assert_eq!(closed[0].action, RowAction::RestoreClosed(2));
        assert_eq!(closed[0].tab_color, Some(StackColor::Emerald));

        assert_eq!(closed[1].title, "beta.rs");
        assert_eq!(closed[1].action, RowAction::RestoreClosed(1));

        assert_eq!(closed[2].title, "alpha.rs");
        assert_eq!(closed[2].action, RowAction::RestoreClosed(0));
        assert_eq!(closed[2].workspace_badge, "Default Workspace");
    }

    #[test]
    fn search_filtering_matches_title_path_and_workspace_across_all_sections() {
        let mut wb = starter_workbench();
        let dup_a = wb.open_tab(
            "draft.typ",
            "typst",
            "= Draft",
            TabKind::File {
                path: Some("C:/archive/draft.typ".to_owned()),
            },
            false,
        );
        let _dup_b = wb.open_tab(
            "draft.typ",
            "typst",
            "= Draft",
            TabKind::File {
                path: Some("C:/archive/draft.typ".to_owned()),
            },
            false,
        );
        let closed_tab = wb.open_tab(
            "legacy.py",
            "python",
            "pass",
            TabKind::File {
                path: Some("C:/archive/legacy.py".to_owned()),
            },
            false,
        );
        assert!(wb.close_tab(closed_tab));
        wb.activate_tab(dup_a);

        // Filter by disk path directory substring matches open, inactive, duplicate, and closed.
        assert_eq!(collect_open_entries(&wb, "ARCHIVE").len(), 2);
        assert_eq!(collect_inactive_entries(&wb, "archive").len(), 1);
        assert_eq!(collect_duplicate_entries(&wb, "archive").len(), 1);
        assert_eq!(collect_closed_entries(&wb, "archive").len(), 1);

        // Filter by workspace name matches tabs in Typst Papers.
        let typst_open = collect_open_entries(&wb, "typst papers");
        assert_eq!(typst_open.len(), 1);
        assert_eq!(typst_open[0].title, "paper.typ");

        // Unmatched query empties every section.
        assert!(collect_open_entries(&wb, "no-such-tab-xyz").is_empty());
        assert!(collect_inactive_entries(&wb, "no-such-tab-xyz").is_empty());
        assert!(collect_duplicate_entries(&wb, "no-such-tab-xyz").is_empty());
        assert!(collect_closed_entries(&wb, "no-such-tab-xyz").is_empty());
    }

    #[test]
    fn width_clamping_and_stepping_respect_bounds_and_non_finite_values() {
        assert!((DEFAULT_WIDTH - 384.0).abs() < f32::EPSILON);
        assert!((MIN_WIDTH - 280.0).abs() < f32::EPSILON);
        assert!((MAX_WIDTH - 580.0).abs() < f32::EPSILON);
        assert!((WIDTH_STEP - 40.0).abs() < f32::EPSILON);
        assert!((HANDLE_WIDTH - 8.0).abs() < f32::EPSILON);

        assert!((clamp_dropdown_width(120.0) - MIN_WIDTH).abs() < f32::EPSILON);
        assert!((clamp_dropdown_width(999.0) - MAX_WIDTH).abs() < f32::EPSILON);
        assert!((clamp_dropdown_width(420.0) - 420.0).abs() < f32::EPSILON);
        assert!((clamp_dropdown_width(f32::NAN) - DEFAULT_WIDTH).abs() < f32::EPSILON);
        assert!((clamp_dropdown_width(f32::INFINITY) - DEFAULT_WIDTH).abs() < f32::EPSILON);
        assert!((clamp_dropdown_width(f32::NEG_INFINITY) - DEFAULT_WIDTH).abs() < f32::EPSILON);

        assert!(
            (step_dropdown_width(DEFAULT_WIDTH, -WIDTH_STEP) - (DEFAULT_WIDTH - WIDTH_STEP)).abs()
                < f32::EPSILON
        );
        assert!(
            (step_dropdown_width(DEFAULT_WIDTH, WIDTH_STEP) - (DEFAULT_WIDTH + WIDTH_STEP)).abs()
                < f32::EPSILON
        );
        assert!((step_dropdown_width(MIN_WIDTH, -WIDTH_STEP) - MIN_WIDTH).abs() < f32::EPSILON);
        assert!((step_dropdown_width(MAX_WIDTH, WIDTH_STEP) - MAX_WIDTH).abs() < f32::EPSILON);
    }

    #[test]
    fn embedded_section_and_ui_svgs_parse_cleanly() {
        for bytes in [
            TAB_OPEN_SVG,
            TAB_INACTIVE_SVG,
            TAB_DUPLICATE_SVG,
            DOTS_THREE_SVG,
            TRIANGLE_RIGHT_SVG,
            TRIANGLE_DOWN_SVG,
        ] {
            let markup = std::str::from_utf8(bytes).expect("utf-8 svg");
            let drawing = nsh_core::svg::drawing(markup).expect("valid svg drawing");
            assert!(!drawing.ops.is_empty());
            assert!(svg_data_uri(bytes).starts_with("data:image/svg+xml;base64,"));
        }
    }

    #[test]
    fn horizontal_tab_strip_overflow_stepping_and_auto_reveal_work_accurately() {
        // Fits comfortably: neither scroll button shows.
        assert_eq!(
            compute_tab_strip_overflow(0.0, 600.0, 420.0),
            (false, false, 0.0)
        );
        assert_eq!(
            compute_tab_strip_overflow(0.0, f32::NAN, 800.0),
            (false, false, 0.0)
        );

        // Overflows right when at start (`scroll_x == 0`), both in middle, left at end.
        assert_eq!(
            compute_tab_strip_overflow(0.0, 400.0, 1200.0),
            (false, true, 800.0)
        );
        assert_eq!(
            compute_tab_strip_overflow(250.0, 400.0, 1200.0),
            (true, true, 800.0)
        );
        assert_eq!(
            compute_tab_strip_overflow(800.0, 400.0, 1200.0),
            (true, false, 800.0)
        );

        // Stepping clamps within `[0, max_scroll_x]` using 65% viewport width (clamped 160..=360).
        assert!((compute_tab_strip_step_target(0.0, 400.0, 1200.0, 1) - 260.0).abs() < 0.01);
        assert!((compute_tab_strip_step_target(700.0, 400.0, 1200.0, 1) - 800.0).abs() < 0.01);
        assert!((compute_tab_strip_step_target(100.0, 400.0, 1200.0, -1) - 0.0).abs() < 0.01);

        // Auto-reveal: already visible tab produces None; off-screen right/left tabs scroll cleanly.
        assert_eq!(
            compute_tab_scroll_into_view_x(100.0, 400.0, 1200.0, 180.0, 120.0),
            None
        );
        let reveal_right = compute_tab_scroll_into_view_x(0.0, 400.0, 1200.0, 900.0, 140.0)
            .expect("off-screen right tab scrolls into view");
        assert!((reveal_right - (900.0 + 140.0 + 12.0 - 400.0)).abs() < 0.01);
        let reveal_left = compute_tab_scroll_into_view_x(500.0, 400.0, 1200.0, 120.0, 110.0)
            .expect("off-screen left tab scrolls into view");
        assert!((reveal_left - (120.0 - 12.0)).abs() < 0.01);
    }
}
