//! Native NSH Markdown preview (`nsh_base::text_view`) with GFM tables, alerts, footnotes,
//! KaTeX math (`$...$` / `$$...$$`), copyable code blocks, and live two-way task checkbox toggling.

use std::time::Duration;

use ecclesia_ui::controls::{ButtonVariant, action_button};
use ecclesia_ui::icons::{Icon, icon_view};
use nsh_base::text_view::{CodeBlock, CustomNode};
use nsh_base::{
    MarkdownOptions, MarkdownPlugins, TextViewContextMenuSelectEvent, TextViewMenuItem,
    TextViewTaskPressEvent, text_view, theme,
};
use nsh_core::geometry::Percentage;
use nsh_core::prelude::*;

use crate::markdown_blocks::{
    ECCLESIA_TABLE_NODE, EcclesiaMarkdownPlugin, MarkdownCardMemory,
    build_markdown_pygments_highlighter, render_markdown_code_block_card,
    render_markdown_table_card,
};
use crate::smooth_motion::{
    GPU_ZOOM_COMMIT_RATIO_HIGH, GPU_ZOOM_COMMIT_RATIO_LOW, GPU_ZOOM_SETTLE_DEBOUNCE_MS,
    compute_anchored_scroll_y, gpu_zoom_spring, wheel_delta_to_zoom_notches,
};

/// Starter Markdown showcase demonstrating GFM tables, interactive tasks, alerts, code, and math.
pub const MARKDOWN_SAMPLE: &str = r#"# Ecclesia Editor: Native Markdown Studio

Ecclesia renders **GitHub Flavored Markdown** and **KaTeX math** natively through NSH `TextView` | zero WebView, zero browser overhead.

> [!TIP]
> Click any task checkbox in the rendered preview on the right to toggle `- [ ]` ↔ `- [x]` directly inside your Markdown source!

## Interactive Checklist

- [x] Real-time O(log N) word count + syntax-aware prose word count
- [x] Native GFM tables, alerts, footnotes, and code block copy actions
- [ ] Write your next note or research paper in Ecclesia Editor

## Native KaTeX Math

Inline energy-mass equivalence $E = mc^2$ and Gaussian integral:

$$
\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}
$$

## Feature Comparison

| Feature | Engine | Overhead |
| :--- | :--- | :--- |
| Markdown Preview | NSH `TextView` + RaTeX | Native GPU |
| Syntax Highlighting | `pygments-rs` (597 languages) | Incremental |
| Buffer Notes | SQLite WAL + FTS5 + CRC32C | Zero-nag |

```rust
fn greet(editor: &str) {
    println!("Blazingly fast Markdown & code editing in {editor}!");
}
```
"#;

/// Display mode when editing a Markdown document or Buffer Note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MarkdownViewMode {
    /// Split view: source editor on the left, live NSH `TextView` preview on the right.
    #[default]
    Split,
    /// Full-width rich reading preview rendered by NSH `TextView`.
    PreviewOnly,
    /// Source-only editing without the preview pane.
    SourceOnly,
}

impl MarkdownViewMode {
    /// Cycles through `Split -> PreviewOnly -> SourceOnly -> Split`.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Split => Self::PreviewOnly,
            Self::PreviewOnly => Self::SourceOnly,
            Self::SourceOnly => Self::Split,
        }
    }

    /// Short UI badge label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Split => "MD: Split",
            Self::PreviewOnly => "MD: Preview",
            Self::SourceOnly => "MD: Source",
        }
    }
}

/// Returns `true` when `lang` is a Markdown language alias.
#[must_use]
pub fn is_markdown_language(lang: &str) -> bool {
    matches!(
        lang.to_ascii_lowercase().as_str(),
        "markdown" | "md" | "mdx" | "gfm"
    )
}

/// Toggles the `task_index`-th GFM task list item (`- [ ]` / `* [ ]` / `+ [ ]` / `1. [ ]`)
/// in `source` to `checked`, safely skipping fenced code blocks.
#[must_use]
pub fn toggle_markdown_task(source: &str, task_index: u32, checked: bool) -> String {
    let mut out = String::with_capacity(source.len());
    let mut in_fence = false;
    let mut fence_char = '`';
    let mut seen: u32 = 0;

    for segment in source.split_inclusive('\n') {
        let (line, eol) = if let Some(stripped) = segment.strip_suffix("\r\n") {
            (stripped, "\r\n")
        } else if let Some(stripped) = segment.strip_suffix('\n') {
            (stripped, "\n")
        } else {
            (segment, "")
        };

        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fc = trimmed.chars().next().unwrap_or('`');
            if !in_fence {
                in_fence = true;
                fence_char = fc;
            } else if fc == fence_char {
                in_fence = false;
            }
            out.push_str(line);
            out.push_str(eol);
            continue;
        }

        if !in_fence && let Some(box_pos) = find_task_checkbox_byte_offset(line) {
            if seen == task_index {
                let mark = if checked { 'x' } else { ' ' };
                out.push_str(&line[..box_pos + 1]);
                out.push(mark);
                out.push_str(&line[box_pos + 2..]);
                out.push_str(eol);
                seen += 1;
                continue;
            }
            seen += 1;
        }

        out.push_str(line);
        out.push_str(eol);
    }

    out
}

/// Finds the byte offset of `[` in a GFM task item marker (`- [ ] `, `* [x] `, `1. [ ] `).
fn find_task_checkbox_byte_offset(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = 0;

    // Skip leading indentation and optional blockquote `>` prefixes.
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'>') {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }

    // Match unordered bullet (`-`, `*`, `+`) or ordered list (`1.`, `1)`).
    if matches!(bytes[i], b'-' | b'*' | b'+') {
        i += 1;
    } else if bytes[i].is_ascii_digit() {
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i < bytes.len() && matches!(bytes[i], b'.' | b')') {
            i += 1;
        } else {
            return None;
        }
    } else {
        return None;
    }

    // Require at least one space/tab after list marker.
    let ws_start = i;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    if i == ws_start || i + 3 > bytes.len() {
        return None;
    }

    if bytes[i] == b'['
        && matches!(bytes[i + 1], b' ' | b'x' | b'X')
        && bytes[i + 2] == b']'
        && (i + 3 == bytes.len() || matches!(bytes[i + 3], b' ' | b'\t'))
    {
        Some(i)
    } else {
        None
    }
}

/// Renders the native NSH `TextView` Markdown preview pane with interactive code block and table
/// cards (`pygments-rs` highlighting, searchable language/format dropdowns, wrap/unwrap toggle,
/// and one-click copy), live two-way task toggling, KaTeX math, smooth wheel scrolling, and
/// independent `Ctrl + Mouse Wheel` preview-only zoom.
#[allow(clippy::too_many_arguments)]
pub(crate) fn markdown_preview_pane(
    markdown_source: Memo<String>,
    prose_metrics: Memo<ecclesia_syntax::ProseMetrics>,
    md_mode: Signal<MarkdownViewMode>,
    preview_zoom: Signal<u32>,
    preview_zoom_f32: Signal<f32>,
    smooth_scrolling: Signal<bool>,
    on_toggle_task: impl Fn(u32, bool) + Copy + 'static,
    on_change_code_language: impl Fn(usize, String) + Copy + 'static,
) -> impl IntoElement {
    provide_context(MarkdownPlugins::new().with(EcclesiaMarkdownPlugin));
    provide_context(build_markdown_pygments_highlighter());

    let card_memory = MarkdownCardMemory::default();
    let code_memory = card_memory.clone();
    let table_memory = card_memory;

    let md_scroll_ref = element_ref();
    let md_scroll_y = signal(0.0_f32);
    let md_viewport_h = signal(640.0_f32);
    let md_zoom_target = signal(preview_zoom_f32.get_untracked().clamp(50.0, 300.0));
    let md_zoom_seq = signal(0_u64);
    let md_zoom_active = signal(false);
    let md_gpu_scale = animated_value(1.0_f32);
    let md_gpu_neg_anchor_cy = animated_value(0.0_f32);
    let md_gpu_ty = md_gpu_scale.sub(1.0_f32).mul(&md_gpu_neg_anchor_cy);

    let commit_md_zoom = move |final_pct: f32| {
        let clamped = final_pct.clamp(50.0, 300.0);
        let prev_pct = preview_zoom_f32.get_untracked();
        md_gpu_scale.set(1.0);
        if (clamped - prev_pct).abs() >= 0.05 {
            let cur_y = md_scroll_y.get_untracked();
            let vh = md_viewport_h.get_untracked();
            let anchored_y = compute_anchored_scroll_y(cur_y, prev_pct, clamped, vh);
            preview_zoom_f32.set(clamped);
            preview_zoom.set(clamped.round() as u32);
            md_scroll_y.set(anchored_y);
            md_scroll_ref.scroll_to(point(px(0.0), px(anchored_y)), false);
        }
        md_zoom_active.set(false);
    };

    view()
        .flex_1()
        .flex_col()
        .bg(move || theme().background)
        .on_wheel(move |e: &WheelEvent| {
            if e.modifiers.ctrl || e.modifiers.cmd {
                let notches = wheel_delta_to_zoom_notches(e.delta);
                if notches.abs() > 0.001 {
                    let cur_y = md_scroll_y.get_untracked();
                    let vh = md_viewport_h.get_untracked();
                    // Cross-platform safety hold (Windows consumes Ctrl+Wheel before wheel_input).
                    md_scroll_ref.scroll_to(point(px(0.0), px(cur_y)), false);
                    let was_active = md_zoom_active.get_untracked();
                    let base = if was_active {
                        md_zoom_target.get_untracked()
                    } else {
                        md_gpu_neg_anchor_cy.set(-(cur_y + vh * 0.5).max(0.0));
                        md_zoom_active.set(true);
                        preview_zoom_f32.get_untracked()
                    };
                    let next = (base + notches * 10.0).clamp(50.0, 300.0);
                    md_zoom_target.set(next);
                    preview_zoom.set(next.round() as u32);
                    let committed = preview_zoom_f32.get_untracked().max(1.0);
                    let ratio = (next / committed).clamp(0.45, 2.25);
                    let seq = md_zoom_seq.get_untracked().wrapping_add(1);
                    md_zoom_seq.set(seq);
                    if ratio >= GPU_ZOOM_COMMIT_RATIO_HIGH || ratio <= GPU_ZOOM_COMMIT_RATIO_LOW {
                        commit_md_zoom(next);
                    } else {
                        let _ = md_gpu_scale.spring(ratio, gpu_zoom_spring());
                        spawn(async move {
                            timer(Duration::from_millis(GPU_ZOOM_SETTLE_DEBOUNCE_MS)).await;
                            if md_zoom_seq.get_untracked() != seq {
                                return;
                            }
                            commit_md_zoom(md_zoom_target.get_untracked());
                        });
                    }
                }
            } else if md_zoom_active.get_untracked() {
                md_zoom_seq.update(|v| *v = v.wrapping_add(1));
                commit_md_zoom(md_zoom_target.get_untracked());
            }
        })
        .child(
            view()
                .px(px(12.0))
                .py(px(6.0))
                .flex_row()
                .items_center()
                .gap_2()
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .child(icon_view(Icon::FileText, 14.0))
                .child(
                    text("MARKDOWN LIVE PREVIEW (NSH TEXTVIEW)")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(
                    text(move || {
                        let m = prose_metrics.get();
                        format!(
                            "{} prose words | {}s read | {}%",
                            m.prose_words,
                            m.reading_seconds,
                            preview_zoom.get()
                        )
                    })
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
                )
                .child(action_button(
                    move || md_mode.get().label(),
                    ButtonVariant::Ghost,
                    move || md_mode.update(|m| *m = m.next()),
                )),
        )
        .child(
            scroll()
                .element_ref(&md_scroll_ref)
                .smooth_wheel(move || smooth_scrolling.get())
                .flex_1()
                .on_scroll(move |e: &ScrollEvent| {
                    if !md_zoom_active.get_untracked() {
                        md_scroll_y.set(e.offset.y.0);
                    }
                    if e.size.height.0 > 0.0 {
                        md_viewport_h.set(e.size.height.0);
                    }
                })
                .child(
                    view()
                        .p_5()
                        .flex_col()
                        .transform_origin(nsh_core::TransformOrigin {
                            x: DefiniteLength::Fraction(Percentage(0.5)),
                            y: DefiniteLength::Fraction(Percentage(0.0)),
                            z: px(0.0),
                        })
                        .bind_translate_y(&md_gpu_ty)
                        .bind_scale(&md_gpu_scale)
                        .text_size(move || {
                            px((14.0 * (preview_zoom_f32.get() / 100.0)).clamp(9.0, 42.0))
                        })
                        .child(
                            text_view()
                                .markdown(move || Some(SharedString::from(markdown_source.get())))
                                .options(MarkdownOptions::default())
                                .selectable(true)
                                .render_code_block(move |code: &CodeBlock| {
                                    render_markdown_code_block_card(
                                        code,
                                        code_memory.clone(),
                                        on_change_code_language,
                                    )
                                })
                                .render_custom(move |node: &CustomNode| {
                                    if node.name == ECCLESIA_TABLE_NODE {
                                        render_markdown_table_card(node, table_memory.clone())
                                    } else {
                                        view()
                                            .child(text(node.text.clone()).select_text())
                                            .into_element()
                                    }
                                })
                                .context_menu(vec![
                                    TextViewMenuItem::new(TextViewMenuItem::OPEN_LINK),
                                    TextViewMenuItem::new(TextViewMenuItem::COPY_LINK),
                                    TextViewMenuItem::new(TextViewMenuItem::COPY),
                                    TextViewMenuItem::new("copyMarkdown")
                                        .with_label("Copy Markdown Source"),
                                ])
                                .on_context_menu_select(
                                    move |ev: &TextViewContextMenuSelectEvent| {
                                        if ev.id.as_str() == "copyMarkdown" {
                                            let src = markdown_source.get_untracked();
                                            drop(set_clipboard_text(src));
                                        }
                                    },
                                )
                                .on_task_press(move |ev: &TextViewTaskPressEvent| {
                                    on_toggle_task(ev.index, ev.checked);
                                }),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_markdown_task_items_skipping_code_fences() {
        let src = concat!(
            "# Tasks\n",
            "- [ ] First item\n",
            "```md\n",
            "- [ ] Ignored inside fence\n",
            "```\n",
            "1. [x] Second item\n",
            "> * [ ] Quoted task\n",
        );

        let toggled0 = toggle_markdown_task(src, 0, true);
        assert!(toggled0.contains("- [x] First item"));
        assert!(toggled0.contains("- [ ] Ignored inside fence"));

        let toggled1 = toggle_markdown_task(&toggled0, 1, false);
        assert!(toggled1.contains("1. [ ] Second item"));

        let toggled2 = toggle_markdown_task(&toggled1, 2, true);
        assert!(toggled2.contains("> * [x] Quoted task"));
    }
}
