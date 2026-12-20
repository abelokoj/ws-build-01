//! Unified Problems, TODOs & References docked bottom drawer.
//!
//! Renders a `210 px` bottom drawer matching Ecclesia Editor's integrated terminal drawer
//! aesthetic, featuring live-counted filter pills (`All`, `Errors`, `Warnings`, `TODOs`,
//! `References`), Refresh & Close controls, and clickable rows that jump directly to a file,
//! line, and column.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use ecclesia_ui::controls::{ButtonVariant, action_button, bar_tooltip, close_action_button};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, theme};
use nsh_core::element::AdaptiveColor;
use nsh_core::prelude::*;

/// Category filter pill active in [`diagnostics_drawer_view`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum DiagnosticsFilter {
    /// Show every diagnostic, TODO comment, and reference entry.
    #[default]
    All,
    /// Show compiler/LSP errors only.
    Errors,
    /// Show compiler/LSP warnings only.
    Warnings,
    /// Show `TODO`, `FIXME`, `NOTE`, and `HACK` annotations.
    Todos,
    /// Show symbol reference locations.
    References,
}

impl DiagnosticsFilter {
    /// All filter pills in left-to-right header order.
    pub(crate) const ALL: [Self; 5] = [
        Self::All,
        Self::Errors,
        Self::Warnings,
        Self::Todos,
        Self::References,
    ];

    /// Short human-readable label displayed on the filter pill.
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Errors => "Errors",
            Self::Warnings => "Warnings",
            Self::Todos => "TODOs",
            Self::References => "References",
        }
    }

    /// Returns `true` when an entry of `severity` belongs in this filter bucket.
    #[must_use]
    pub(crate) const fn matches(self, severity: DiagnosticsSeverity) -> bool {
        match self {
            Self::All => true,
            Self::Errors => matches!(severity, DiagnosticsSeverity::Error),
            Self::Warnings => matches!(severity, DiagnosticsSeverity::Warning),
            Self::Todos => matches!(
                severity,
                DiagnosticsSeverity::Todo
                    | DiagnosticsSeverity::Fixme
                    | DiagnosticsSeverity::Note
                    | DiagnosticsSeverity::Hack
            ),
            Self::References => matches!(severity, DiagnosticsSeverity::Reference),
        }
    }

    /// Empty-state message shown when no entries match this filter.
    #[must_use]
    pub(crate) const fn empty_message(self) -> &'static str {
        match self {
            Self::All => "No problems, TODO comments, or references reported.",
            Self::Errors => "No errors reported.",
            Self::Warnings => "No warnings reported.",
            Self::Todos => "No TODO / FIXME / NOTE / HACK annotations found.",
            Self::References => "No references populated yet.",
        }
    }
}

/// Severity / category classification for a [`DiagnosticsItem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum DiagnosticsSeverity {
    /// Compiler or LSP error.
    Error,
    /// Compiler or LSP warning.
    Warning,
    /// `TODO` annotation comment.
    Todo,
    /// `FIXME` annotation comment.
    Fixme,
    /// `NOTE` annotation comment.
    Note,
    /// `HACK` annotation comment.
    Hack,
    /// Symbol reference entry.
    Reference,
}

impl DiagnosticsSeverity {
    /// Short uppercase badge label rendered at the start of each row.
    #[must_use]
    pub(crate) const fn badge(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warning => "WARN",
            Self::Todo => "TODO",
            Self::Fixme => "FIXME",
            Self::Note => "NOTE",
            Self::Hack => "HACK",
            Self::Reference => "REF",
        }
    }

    /// Semantic foreground/accent color resolved strictly from `nsh_base::theme()`.
    #[must_use]
    pub(crate) fn semantic_color(self) -> AdaptiveColor {
        let t = theme();
        match self {
            Self::Error | Self::Fixme => t.destructive,
            Self::Warning | Self::Hack => t.color("warning").unwrap_or(t.primary),
            Self::Todo => t.color("info").unwrap_or(t.primary),
            Self::Note => t.color("success").unwrap_or(t.secondary_foreground),
            Self::Reference => t.primary,
        }
    }

    /// Subtle translucent pill background derived from [`Self::semantic_color`].
    #[must_use]
    pub(crate) fn badge_bg(self) -> AdaptiveColor {
        self.semantic_color().opacity(0.15)
    }
}

/// Single diagnostic, TODO annotation, or reference row displayed in [`diagnostics_drawer_view`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiagnosticsItem {
    /// Stable unique identifier used as the NSH list reconciliation key.
    pub id: String,
    /// Item severity or annotation kind.
    pub severity: DiagnosticsSeverity,
    /// Short display filename or workspace-relative path (e.g. `"paper.typ"`).
    pub file_label: String,
    /// Optional absolute path on disk (when `None`, jumps inside the active buffer).
    pub file_path: Option<PathBuf>,
    /// 1-based line number to jump to.
    pub line_1based: u32,
    /// 1-based column number to jump to.
    pub col_1based: u32,
    /// Diagnostic message, annotation body, or reference line snippet.
    pub message: String,
}

/// Renders the `210 px` docked bottom drawer for unified Problems, TODOs, and References.
///
/// Clicking any row invokes `on_jump(item)` to focus the target file and move the caret to
/// `(line_1based, col_1based)`.
pub(crate) fn diagnostics_drawer_view(
    items: Signal<Vec<DiagnosticsItem>>,
    active_filter: Signal<DiagnosticsFilter>,
    on_jump: impl Fn(DiagnosticsItem) + Copy + 'static,
    on_refresh: impl Fn() + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .test_id("diagnostics-drawer")
        .h(px(210.0))
        .w_full()
        .flex_col()
        .bg(move || theme().sidebar)
        .border_t_1()
        .border_color(move || theme().border)
        // 1. Header Strip: Title + Live-Counted Filter Pills + Refresh & Close
        .child(
            view()
                .px(px(10.0))
                .py(px(4.0))
                .flex_row()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(move || theme().border)
                .child(icon_view(Icon::AlertTriangle, 13.0))
                .child(
                    text("Problems, TODOs & References")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(diagnostics_filter_pills(items, active_filter))
                .child(view().flex_1())
                .child({
                    let refresh_hovered = signal(false);
                    button()
                        .accessibility_label("Refresh Problems and TODOs")
                        .tooltip(bar_tooltip("Refresh Problems and TODOs"))
                        .on_mouse_enter(move |_: &MouseEvent| refresh_hovered.set(true))
                        .on_mouse_leave(move |_: &MouseEvent| refresh_hovered.set(false))
                        .on_press(on_refresh)
                        .cursor(Cursor::Pointer)
                        .h(px(28.0))
                        .px(px(8.0))
                        .rounded(move || theme().radius * 0.7)
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().secondary)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .child(icon_view(Icon::RefreshCw, 12.0))
                        .child(text("Refresh").text_xs().text_color(move || {
                            if refresh_hovered.get() {
                                theme().accent_foreground
                            } else {
                                theme().secondary_foreground
                            }
                        }))
                })
                .child(close_action_button(
                    "Close",
                    "Close Problems & TODOs Drawer",
                    on_close,
                )),
        )
        // 2. Scrollable Clickable Diagnostics / TODOs / References List
        .child(
            scroll().smooth_wheel(true).flex_1().child(
                view()
                    .flex_col()
                    .p_2()
                    .gap(px(2.0))
                    .child(when(
                        move || {
                            let filter = active_filter.get();
                            items
                                .with(|list| !list.iter().any(|item| filter.matches(item.severity)))
                        },
                        move || {
                            view()
                                .px(px(8.0))
                                .py(px(10.0))
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text(move || active_filter.get().empty_message())
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(when(
                                    move || active_filter.get() != DiagnosticsFilter::All,
                                    move || {
                                        action_button(
                                            "Show All",
                                            ButtonVariant::Secondary,
                                            move || {
                                                active_filter.set(DiagnosticsFilter::All);
                                            },
                                        )
                                    },
                                ))
                        },
                    ))
                    .child(each(
                        move || {
                            let filter = active_filter.get();
                            items.with(|list| {
                                list.iter()
                                    .filter(|item| filter.matches(item.severity))
                                    .cloned()
                                    .collect::<Vec<DiagnosticsItem>>()
                            })
                        },
                        |item| {
                            format!(
                                "{}:{}:{}:{}:{}:{}",
                                item.id,
                                item.severity.badge(),
                                item.file_label,
                                item.line_1based,
                                item.col_1based,
                                item.message
                            )
                        },
                        move |row_sig, _| {
                            let item = row_sig.get_untracked();
                            let item_click = item.clone();
                            let severity = item.severity;
                            let loc_label = if item.col_1based > 1 {
                                format!(
                                    "{}:{}:{}",
                                    item.file_label, item.line_1based, item.col_1based
                                )
                            } else {
                                format!("{}:{}", item.file_label, item.line_1based)
                            };

                            let row_a11y =
                                format!("{} at {}: {}", severity.badge(), loc_label, item.message);

                            button()
                                .accessibility_label(row_a11y)
                                .cursor(Cursor::Pointer)
                                .on_press(move || on_jump(item_click.clone()))
                                .w_full()
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .hover(|s| s.bg(move || theme().accent))
                                .active(|s| s.opacity(0.84))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(
                                    view()
                                        .w(px(52.0))
                                        .flex_shrink(0.0)
                                        .px(px(5.0))
                                        .py(px(1.5))
                                        .rounded(px(4.0))
                                        .border_1()
                                        .border_color(move || severity.semantic_color())
                                        .bg(move || severity.badge_bg())
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            text(severity.badge())
                                                .text_size(px(10.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || severity.semantic_color()),
                                        ),
                                )
                                .child(
                                    view()
                                        .min_w(px(0.0))
                                        .max_w(px(220.0))
                                        .flex_shrink(0.0)
                                        .overflow_hidden()
                                        .child(
                                            text(loc_label)
                                                .text_xs()
                                                .number_of_lines(1)
                                                .font_family(DEFAULT_CODE_FONT_STACK)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().primary),
                                        ),
                                )
                                .child(
                                    view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                                        text(item.message)
                                            .text_xs()
                                            .number_of_lines(1)
                                            .text_color(move || theme().foreground),
                                    ),
                                )
                        },
                    )),
            ),
        )
}

/// Renders the filter pill group (`All | Errors | Warnings | TODOs | References`) with live counts.
fn diagnostics_filter_pills(
    items: Signal<Vec<DiagnosticsItem>>,
    active_filter: Signal<DiagnosticsFilter>,
) -> impl IntoElement {
    let mut row = view().flex_row().items_center().gap_1();
    for filter in DiagnosticsFilter::ALL {
        let hovered = signal(false);
        let is_active = move || active_filter.get() == filter;
        row = row.child(
            button()
                .accessibility_label(format!("Filter problems: {}", filter.label()))
                .tooltip(bar_tooltip(format!("Show {}", filter.label())))
                .selected(is_active)
                .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
                .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
                .on_press(move || active_filter.set(filter))
                .cursor(Cursor::Pointer)
                .h(px(24.0))
                .px(px(8.0))
                .rounded(move || theme().radius * 0.65)
                .border_1()
                .border_color(move || {
                    if is_active() {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .bg(move || {
                    if is_active() {
                        theme().primary
                    } else {
                        theme().secondary
                    }
                })
                .hover(move |s| {
                    s.bg(move || {
                        if is_active() {
                            theme().primary.opacity(0.88)
                        } else {
                            theme().accent
                        }
                    })
                })
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .items_center()
                .justify_center()
                .child(
                    text(move || {
                        let count = items.with(|list| {
                            list.iter()
                                .filter(|item| filter.matches(item.severity))
                                .count()
                        });
                        format!("{} ({count})", filter.label())
                    })
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || {
                        if is_active() {
                            theme().primary_foreground
                        } else if hovered.get() {
                            theme().accent_foreground
                        } else {
                            theme().secondary_foreground
                        }
                    }),
                ),
        );
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_bucket_severities_accurately() {
        assert_eq!(DiagnosticsFilter::ALL.len(), 5);
        assert!(DiagnosticsFilter::All.matches(DiagnosticsSeverity::Error));
        assert!(DiagnosticsFilter::All.matches(DiagnosticsSeverity::Reference));

        assert!(DiagnosticsFilter::Errors.matches(DiagnosticsSeverity::Error));
        assert!(!DiagnosticsFilter::Errors.matches(DiagnosticsSeverity::Warning));

        assert!(DiagnosticsFilter::Warnings.matches(DiagnosticsSeverity::Warning));
        assert!(!DiagnosticsFilter::Warnings.matches(DiagnosticsSeverity::Todo));

        for sev in [
            DiagnosticsSeverity::Todo,
            DiagnosticsSeverity::Fixme,
            DiagnosticsSeverity::Note,
            DiagnosticsSeverity::Hack,
        ] {
            assert!(DiagnosticsFilter::Todos.matches(sev));
            assert!(!DiagnosticsFilter::References.matches(sev));
        }

        assert!(DiagnosticsFilter::References.matches(DiagnosticsSeverity::Reference));
        assert!(!DiagnosticsFilter::Todos.matches(DiagnosticsSeverity::Reference));
    }

    #[test]
    fn severity_badges_are_non_empty() {
        for sev in [
            DiagnosticsSeverity::Error,
            DiagnosticsSeverity::Warning,
            DiagnosticsSeverity::Todo,
            DiagnosticsSeverity::Fixme,
            DiagnosticsSeverity::Note,
            DiagnosticsSeverity::Hack,
            DiagnosticsSeverity::Reference,
        ] {
            assert!(!sev.badge().is_empty());
        }
    }
}
