//! Tabbed right-side Preview Area (`Ctrl+K V` / `Ctrl+K Ctrl+V` / `Ctrl+Shift+V`) supporting
//! simultaneous per-tab Typst (incremental `typst watch`) and Markdown (`nsh_base::text_view`)
//! previews with 0 ms cached tab switching and per-tab close controls.

use std::collections::HashMap;

use ecclesia_ui::icons::{Icon, icon_view};
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::markdown::is_markdown_language;
use crate::typst_preview::TypstLiveState;
use crate::workbench::TabId;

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
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PreviewAreaState {
    /// Open preview tabs in left-to-right display order.
    pub tabs: Vec<PreviewTab>,
    /// Currently visible preview tab (`source_tab_id`).
    pub active_source_id: Option<TabId>,
    /// Per-tab rendered Typst preview cache so switching preview tabs is instant (0 ms).
    pub typst_states: HashMap<TabId, TypstLiveState>,
}

impl PreviewAreaState {
    /// Returns `true` when at least one preview tab is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        !self.tabs.is_empty()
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

    /// Closes the preview tab for `source_tab_id` and releases its cached Typst pages.
    pub fn close_tab(&mut self, source_tab_id: TabId) -> bool {
        let Some(pos) = self
            .tabs
            .iter()
            .position(|t| t.source_tab_id == source_tab_id)
        else {
            return false;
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

/// Renders the horizontal tab bar at the top of the right-side Preview Area so each previewed
/// editor tab has its own switchable, closeable preview tab.
pub(crate) fn preview_tab_bar_view(
    preview_area: Signal<PreviewAreaState>,
    on_select: impl Fn(TabId) + Copy + 'static,
    on_close: impl Fn(TabId) + Copy + 'static,
) -> impl IntoElement {
    view()
        .test_id("preview-tab-bar")
        .h(px(30.0))
        .px(px(6.0))
        .flex_row()
        .items_center()
        .gap_1()
        .bg(move || theme().sidebar)
        .border_b_1()
        .border_color(move || theme().border)
        .overflow_hidden()
        .child(each(
            move || preview_area.with(|p| p.tabs.clone()),
            |t| t.source_tab_id,
            move |tab_sig, _idx| {
                let source_id = tab_sig.get_untracked().source_tab_id;
                let kind = tab_sig.get_untracked().kind;
                let is_active =
                    move || preview_area.with(|p| p.active_source_id == Some(source_id));
                view()
                    .h(px(24.0))
                    .flex_row()
                    .items_center()
                    .rounded(px(5.0))
                    .bg(move || {
                        if is_active() {
                            theme().background
                        } else {
                            theme().sidebar
                        }
                    })
                    .border_1()
                    .border_color(move || {
                        if is_active() {
                            theme().border
                        } else {
                            theme().sidebar
                        }
                    })
                    .child(
                        button()
                            .on_press(move || on_select(source_id))
                            .h(px(24.0))
                            .pl(px(8.0))
                            .pr(px(5.0))
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .hover(|s| s.bg(move || theme().accent))
                            .child(icon_view(
                                match kind {
                                    PreviewKind::Typst => Icon::BookOpen,
                                    PreviewKind::Markdown => Icon::FileText,
                                },
                                11.0,
                            ))
                            .child(
                                text(move || format!("Preview {}", tab_sig.get().title))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().foreground),
                            ),
                    )
                    .child(
                        button()
                            .accessibility_label(format!(
                                "Close Preview {}",
                                tab_sig.get_untracked().title
                            ))
                            .on_press(move || on_close(source_id))
                            .w(px(18.0))
                            .h(px(18.0))
                            .mr(px(3.0))
                            .rounded(px(4.0))
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(move || theme().accent))
                            .child(icon_view(Icon::Close, 10.0)),
                    )
            },
        ))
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
}
