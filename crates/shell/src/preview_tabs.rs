#![forbid(unsafe_code)]
//! Tabbed right-side Preview Area (`Ctrl+K V` / `Ctrl+K Ctrl+V` / `Ctrl+Shift+V`) supporting
//! simultaneous per-tab Typst (incremental `typst watch`) and Markdown (`nsh_base::text_view`)
//! previews with 0 ms cached tab switching and per-tab close controls.

use std::collections::{HashMap, HashSet};

use ecclesia_ui::controls::close_x_button;
use ecclesia_ui::icons::{Icon, icon_view};
use nsh_base::{TooltipElement, button, theme, tooltip};
use nsh_core::element::BorderCurve;
use nsh_core::prelude::*;

use crate::markdown::is_markdown_language;
use crate::typst_preview::TypstLiveState;
use crate::workbench::{TabId, WorkspaceId};

/// Renderer backing an individual preview tab in the right-side Preview Area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreviewKind {
    /// Incremental Typst live preview (`typst watch` + Tinymist LSP sync).
    Typst,
    /// Native NSH `TextView` GFM + KaTeX Markdown live preview.
    Markdown,
}

impl PreviewKind {
    /// Short human-readable engine label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Typst => "Typst",
            Self::Markdown => "Markdown",
        }
    }
}

/// One open preview tab linked 1:1 to a source editor [`TabId`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewTab {
    /// Editor tab ID whose contents drive this preview.
    pub source_tab_id: TabId,
    /// Source document filename / tab title (e.g. `"paper.typ"` or `"guide.md"`).
    pub title: String,
    /// Preview renderer kind (Typst or Markdown).
    pub kind: PreviewKind,
}

/// Reactive state of the tabbed right-side Preview Area.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PreviewAreaState {
    /// Open preview tabs belonging ONLY to the currently active workspace, in left-to-right order.
    pub tabs: Vec<PreviewTab>,
    /// Currently visible preview tab (`source_tab_id`) inside the active workspace.
    pub active_source_id: Option<TabId>,
    /// Per-tab rendered Typst preview cache strictly scoped to the active workspace (0 ms tab
    /// switches inside the active workspace; dropped completely when a workspace hibernates).
    pub typst_states: HashMap<TabId, TypstLiveState>,
    /// Lightweight preview tab descriptors remembered for hibernated workspaces (tab ID, title,
    /// and preview kind ONLY; zero RGBA page buffers, zero text layers, zero active watches).
    pub suspended_workspace_tabs: HashMap<WorkspaceId, (Vec<PreviewTab>, Option<TabId>)>,
}

impl PreviewAreaState {
    /// Returns `true` when at least one preview tab is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        !self.tabs.is_empty()
    }

    /// Updates the displayed title of any active or suspended preview tab linked to `source_tab_id`.
    pub fn rename_tab(&mut self, source_tab_id: TabId, new_title: &str) {
        for tab in &mut self.tabs {
            if tab.source_tab_id == source_tab_id {
                tab.title = new_title.to_owned();
            }
        }
        for (ws_tabs, _) in self.suspended_workspace_tabs.values_mut() {
            for tab in ws_tabs {
                if tab.source_tab_id == source_tab_id {
                    tab.title = new_title.to_owned();
                }
            }
        }
    }

    /// Returns the currently focused preview tab, if any.
    #[must_use]
    pub fn active_tab(&self) -> Option<&PreviewTab> {
        let id = self.active_source_id?;
        self.tabs
            .iter()
            .find(|t| t.source_tab_id == id)
            .or_else(|| self.tabs.first())
    }

    /// Returns `true` if `source_tab_id` currently has an open preview tab.
    #[must_use]
    pub fn has_tab(&self, source_tab_id: TabId) -> bool {
        self.tabs.iter().any(|t| t.source_tab_id == source_tab_id)
    }

    /// Opens a preview tab for `source_tab_id` (or focuses & updates it if already open).
    /// Returns `true` if a brand-new preview tab was added.
    pub fn open_or_focus(
        &mut self,
        source_tab_id: TabId,
        title: String,
        kind: PreviewKind,
    ) -> bool {
        if let Some(existing) = self
            .tabs
            .iter_mut()
            .find(|t| t.source_tab_id == source_tab_id)
        {
            existing.title = title;
            existing.kind = kind;
            self.active_source_id = Some(source_tab_id);
            false
        } else {
            self.tabs.push(PreviewTab {
                source_tab_id,
                title,
                kind,
            });
            self.active_source_id = Some(source_tab_id);
            true
        }
    }

    /// If `source_tab_id` already has an open preview tab, focuses it automatically.
    pub fn focus_if_open(&mut self, source_tab_id: TabId) {
        if self.has_tab(source_tab_id) {
            self.active_source_id = Some(source_tab_id);
        }
    }

    /// Closes the preview tab for `source_tab_id` (both active and suspended) and releases its
    /// cached Typst pages.
    pub fn close_tab(&mut self, source_tab_id: TabId) -> bool {
        let mut removed_any = false;
        self.suspended_workspace_tabs
            .retain(|_, (tabs, active_id)| {
                let before = tabs.len();
                tabs.retain(|t| t.source_tab_id != source_tab_id);
                if tabs.len() != before {
                    removed_any = true;
                }
                if *active_id == Some(source_tab_id) {
                    *active_id = tabs.first().map(|t| t.source_tab_id);
                }
                !tabs.is_empty()
            });

        let Some(pos) = self
            .tabs
            .iter()
            .position(|t| t.source_tab_id == source_tab_id)
        else {
            self.typst_states.remove(&source_tab_id);
            return removed_any;
        };
        self.tabs.remove(pos);
        self.typst_states.remove(&source_tab_id);
        if self.active_source_id == Some(source_tab_id) {
            self.active_source_id = self
                .tabs
                .get(pos)
                .or_else(|| pos.checked_sub(1).and_then(|i| self.tabs.get(i)))
                .map(|t| t.source_tab_id);
        }
        true
    }

    /// Closes all preview tabs and releases all cached Typst preview bitmaps.
    pub fn close_all(&mut self) {
        self.tabs.clear();
        self.active_source_id = None;
        self.typst_states.clear();
        self.suspended_workspace_tabs.clear();
    }

    /// Drops any remembered suspended preview metadata for deleted workspace `ws_id`.
    pub fn purge_workspace(&mut self, ws_id: WorkspaceId) {
        self.suspended_workspace_tabs.remove(&ws_id);
    }

    /// Transitions the preview area from `prev_ws` to `next_ws` under strict single-active
    /// workspace hibernation:
    /// - Moves `prev_ws`'s open preview tab metadata into [`Self::suspended_workspace_tabs`]
    ///   (zero RGBA buffers or watchers retained).
    /// - Purges 100% of [`Self::typst_states`] belonging to tabs outside `next_active_tab_ids`.
    /// - Restores any remembered preview tabs for `next_ws` whose source tabs still exist in
    ///   `next_active_tab_ids`, returning the newly active preview tab ID if any.
    pub fn switch_workspace(
        &mut self,
        prev_ws: WorkspaceId,
        next_ws: WorkspaceId,
        next_active_tab_ids: &HashSet<TabId>,
    ) -> Option<TabId> {
        if prev_ws != next_ws {
            let mut to_suspend = Vec::new();
            let mut still_active = Vec::new();
            for tab in self.tabs.drain(..) {
                if next_active_tab_ids.contains(&tab.source_tab_id) {
                    still_active.push(tab);
                } else {
                    to_suspend.push(tab);
                }
            }
            if to_suspend.is_empty() {
                self.suspended_workspace_tabs.remove(&prev_ws);
            } else {
                let saved_active = self
                    .active_source_id
                    .filter(|id| to_suspend.iter().any(|t| t.source_tab_id == *id))
                    .or_else(|| to_suspend.first().map(|t| t.source_tab_id));
                self.suspended_workspace_tabs
                    .insert(prev_ws, (to_suspend, saved_active));
            }
            self.tabs = still_active;
        } else {
            self.tabs
                .retain(|t| next_active_tab_ids.contains(&t.source_tab_id));
        }

        // Release 100% of rendered RGBA pages, text layers, and Typst state for hibernated tabs.
        self.typst_states
            .retain(|tid, _| next_active_tab_ids.contains(tid));

        // Restore lightweight preview tab descriptors for the newly active workspace if any.
        let mut restored_active = None;
        if let Some((saved_tabs, saved_active)) = self.suspended_workspace_tabs.remove(&next_ws) {
            for tab in saved_tabs {
                if next_active_tab_ids.contains(&tab.source_tab_id)
                    && !self
                        .tabs
                        .iter()
                        .any(|t| t.source_tab_id == tab.source_tab_id)
                {
                    self.tabs.push(tab);
                }
            }
            restored_active =
                saved_active.filter(|id| self.tabs.iter().any(|t| t.source_tab_id == *id));
        }

        self.active_source_id = restored_active
            .or_else(|| {
                self.active_source_id
                    .filter(|id| self.tabs.iter().any(|t| t.source_tab_id == *id))
            })
            .or_else(|| self.tabs.first().map(|t| t.source_tab_id));
        self.active_source_id
    }

    /// Returns `true` if any active preview tab or cached [`TypstLiveState`] belongs to a tab
    /// outside `active_tab_ids` (used to assert strictly 0 leaked inactive preview state).
    #[must_use]
    pub fn has_inactive_preview_state(&self, active_tab_ids: &HashSet<TabId>) -> bool {
        self.tabs
            .iter()
            .any(|t| !active_tab_ids.contains(&t.source_tab_id))
            || self
                .typst_states
                .keys()
                .any(|tid| !active_tab_ids.contains(tid))
            || self
                .active_source_id
                .is_some_and(|id| !active_tab_ids.contains(&id))
    }

    /// Updates a preview tab's displayed title (e.g. after Save As).
    pub fn update_title(&mut self, source_tab_id: TabId, new_title: &str) {
        if let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|t| t.source_tab_id == source_tab_id)
        {
            tab.title = new_title.to_owned();
        }
    }

    /// Returns a cloned [`TypstLiveState`] for `source_tab_id` (or default).
    #[must_use]
    pub fn typst_state_for(&self, source_tab_id: TabId) -> TypstLiveState {
        self.typst_states
            .get(&source_tab_id)
            .cloned()
            .unwrap_or_default()
    }
}

/// Returns `true` when `lang` or `title` identifies a Typst document (`.typ`).
#[must_use]
pub fn is_typst_document(lang: &str, title: &str) -> bool {
    if matches!(lang.to_ascii_lowercase().as_str(), "typst" | "typ") {
        return true;
    }
    std::path::Path::new(title)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("typ"))
}

/// Returns `true` when `lang`, `title`, or `is_buffer_note` identifies a Markdown document.
#[must_use]
pub fn is_markdown_document(lang: &str, title: &str, is_buffer_note: bool) -> bool {
    if is_buffer_note || is_markdown_language(lang) {
        return true;
    }
    std::path::Path::new(title)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "md" | "markdown" | "mdx" | "mkd" | "mkdn"
            )
        })
}

/// Resolves whether a document supports live side-by-side preview (`Typst` or `Markdown`).
#[must_use]
pub fn detect_preview_kind(lang: &str, title: &str, is_buffer_note: bool) -> Option<PreviewKind> {
    if is_typst_document(lang, title) {
        Some(PreviewKind::Typst)
    } else if is_markdown_document(lang, title, is_buffer_note) {
        Some(PreviewKind::Markdown)
    } else {
        None
    }
}

fn reactive_bar_tooltip(label: impl IntoReactive<SharedString>) -> TooltipElement {
    tooltip()
        .placement(Placement::Bottom)
        .delay(180.0)
        .offset(px(6.0))
        .px_2()
        .py_1()
        .rounded(move || px((theme().radius.0 * 0.75).clamp(0.0, 8.0)))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().border)
        .shadow_md()
        .child(
            text(label)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().popover_foreground),
        )
}

/// Renders the compact inline preview tab pills inside the unified top breadcrumbs row `(3)`
/// (moved from `(2)` so preview pages begin immediately beneath the top strip).
pub(crate) fn preview_tab_bar_view(
    preview_area: Signal<PreviewAreaState>,
    on_select: impl Fn(TabId) + Copy + 'static,
    on_close: impl Fn(TabId) + Copy + 'static,
) -> impl IntoElement {
    scroll()
        .horizontal()
        .scrollbar(false)
        .smooth_wheel(true)
        .fading_edge_length(move || nsh_core::FadingEdge::both(px(14.0)))
        .test_id("preview-tab-bar")
        .h(px(26.0))
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .h_full()
                .flex_shrink(0.0)
                .child(each(
                    move || preview_area.with(|p| p.tabs.clone()),
                    |t| t.source_tab_id,
                    move |tab_sig, _idx| {
                        let source_id = tab_sig.get_untracked().source_tab_id;
                        let is_active =
                            move || preview_area.with(|p| p.active_source_id == Some(source_id));
                        view()
                            .h(px(22.0))
                            .flex_shrink(0.0)
                            .max_w(px(210.0))
                            .overflow_hidden()
                            .flex_row()
                            .items_center()
                            .rounded(px(5.0))
                            .border_curve(BorderCurve::Continuous)
                            .bg(move || {
                                if is_active() {
                                    theme().secondary
                                } else {
                                    theme().background
                                }
                            })
                            .border_1()
                            .border_color(move || {
                                if is_active() {
                                    theme().border
                                } else {
                                    theme().background
                                }
                            })
                            .child(
                                button()
                                    .accessibility_label(move || {
                                        Some(SharedString::from(format!(
                                            "Focus preview {}",
                                            tab_sig.get().title
                                        )))
                                    })
                                    .tooltip(reactive_bar_tooltip(move || {
                                        format!("Switch to preview {}", tab_sig.get().title)
                                    }))
                                    .cursor(Cursor::Pointer)
                                    .selected(is_active)
                                    .on_press(move || on_select(source_id))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .h(px(22.0))
                                    .pl(px(7.0))
                                    .pr(px(4.0))
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .hover(|s| s.bg(move || theme().accent))
                                    .active(|s| s.opacity(0.84))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .child(view().flex_shrink(0.0).child(dynamic(move || {
                                        let icon = match tab_sig.get().kind {
                                            PreviewKind::Typst => Icon::BookOpen,
                                            PreviewKind::Markdown => Icon::FileText,
                                        };
                                        icon_view(icon, 12.0).into_element()
                                    })))
                                    .child(
                                        text(move || format!("Preview {}", tab_sig.get().title))
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_xs()
                                            .font_weight(FontWeight::NORMAL)
                                            .style_when(is_active, |s| {
                                                s.font_weight(FontWeight::SEMIBOLD)
                                            })
                                            .text_color(move || {
                                                if is_active() {
                                                    theme().foreground
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                    ),
                            )
                            .child(view().mr(px(2.0)).flex_shrink(0.0).child(dynamic(move || {
                                close_x_button(
                                    format!("Close Preview {}", tab_sig.get().title),
                                    17.0,
                                    10.0,
                                    4.0,
                                    move || on_close(source_id),
                                )
                                .into_element()
                            })))
                    },
                )),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_area_opens_switches_and_closes_independent_tabs() {
        let mut area = PreviewAreaState::default();
        assert!(!area.is_open());

        assert!(area.open_or_focus(TabId(1), "paper.typ".to_owned(), PreviewKind::Typst));
        assert!(area.open_or_focus(TabId(2), "guide.md".to_owned(), PreviewKind::Markdown));
        assert_eq!(area.tabs.len(), 2);
        assert_eq!(area.active_source_id, Some(TabId(2)));

        // Opening an already-open tab focuses it without duplicating.
        assert!(!area.open_or_focus(TabId(1), "paper.typ".to_owned(), PreviewKind::Typst));
        assert_eq!(area.tabs.len(), 2);
        assert_eq!(area.active_source_id, Some(TabId(1)));

        // Closing active tab selects the remaining tab.
        assert!(area.close_tab(TabId(1)));
        assert_eq!(area.tabs.len(), 1);
        assert_eq!(area.active_source_id, Some(TabId(2)));

        // Closing last tab closes the preview area.
        assert!(area.close_tab(TabId(2)));
        assert!(!area.is_open());
        assert_eq!(area.active_source_id, None);
    }

    #[test]
    fn detects_typst_and_markdown_by_language_or_extension() {
        assert_eq!(
            detect_preview_kind("text", "thesis.typ", false),
            Some(PreviewKind::Typst)
        );
        assert_eq!(
            detect_preview_kind("typst", "Untitled", false),
            Some(PreviewKind::Typst)
        );
        assert_eq!(
            detect_preview_kind("text", "README.md", false),
            Some(PreviewKind::Markdown)
        );
        assert_eq!(
            detect_preview_kind("text", "Note 1", true),
            Some(PreviewKind::Markdown)
        );
        assert_eq!(detect_preview_kind("rust", "main.rs", false), None);
    }

    #[test]
    fn switch_workspace_drops_inactive_typst_buffers_and_restores_tab_descriptors_on_return() {
        let ws1 = WorkspaceId(1);
        let ws2 = WorkspaceId(2);
        let tab_rust = TabId(100);
        let tab_typst = TabId(200);
        let ws1_tabs: HashSet<TabId> = [tab_rust].into_iter().collect();
        let ws2_tabs: HashSet<TabId> = [tab_typst].into_iter().collect();

        let mut area = PreviewAreaState::default();
        area.open_or_focus(tab_typst, "paper.typ".to_owned(), PreviewKind::Typst);
        area.typst_states.insert(
            tab_typst,
            TypstLiveState {
                in_process_active: true,
                compiling: true,
                ..Default::default()
            },
        );
        assert!(area.is_open());

        // Switching from WS 2 -> WS 1 suspends paper.typ's descriptor, drops its TypstLiveState
        // (and all RGBA buffers), and closes the preview area for WS 1.
        let active_in_ws1 = area.switch_workspace(ws2, ws1, &ws1_tabs);
        assert_eq!(active_in_ws1, None);
        assert!(!area.is_open());
        assert!(area.typst_states.is_empty());
        assert!(!area.has_inactive_preview_state(&ws1_tabs));

        // Returning from WS 1 -> WS 2 restores paper.typ's preview descriptor cleanly so the
        // active workspace can lazily compile it on demand.
        let active_in_ws2 = area.switch_workspace(ws1, ws2, &ws2_tabs);
        assert_eq!(active_in_ws2, Some(tab_typst));
        assert!(area.has_tab(tab_typst));
        assert!(!area.has_inactive_preview_state(&ws2_tabs));
    }
}
