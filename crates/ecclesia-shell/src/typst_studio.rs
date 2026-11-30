//! VS Code Tinymist Sidebar Studio UI for Ecclesia Editor.
//!
//! Implements all six Tinymist sidebar tabs inside the Typst Studio drawer:
//! - [`TypstStudioTab::Symbols`]: Clickable 220+ Math & Typst Symbol Icon Grid with live search,
//!   category pills, and recent-symbol history.
//! - [`TypstStudioTab::Outline`]: Live document metrics, clickable headings outline, `<label>` /
//!   `@ref` inspector (click any label to insert `@label`), and compiler diagnostics.
//! - [`TypstStudioTab::Docs`]: Searchable Typst command reference with signatures, summaries,
//!   examples, and one-click snippet insertion.
//! - [`TypstStudioTab::Templates`]: Curated Tinymist `@preview` template & package gallery with
//!   one-click `#import` insertion and full starter replacement.
//! - [`TypstStudioTab::Fonts`]: Live system & bundled font explorer that inserts
//!   `#set text(font: "...")` rules on click.
//! - [`TypstStudioTab::Export`]: Full Tinymist export hub (`PDF 1.7`, `PDF/A-2b`, `PDF/A-3b`,
//!   `PDF/UA-1`, `PNG`, `SVG`, `HTML`, `Markdown`, `Plain Text`), formatting, main-file pinning,
//!   cache controls, and live toolchain status.

use ecclesia_typst::{
    SYMBOL_CATEGORIES, TypstDocEntry, TypstSymbol, TypstTemplateSpec, complete_typst_prefix,
    compute_typst_document_metrics, extract_typst_labels, extract_typst_outline, search_symbols,
    symbols_by_category, typst_command_catalog, typst_symbol_catalog, typst_template_gallery,
};
use ecclesia_ui::controls::{ButtonVariant, action_button, pill_badge, search_input};
use ecclesia_ui::icons::{Icon, icon_view, icon_view_sized};
use ecclesia_ui::theme::{DEFAULT_CODE_FONT_STACK, DEFAULT_MATH_FONT_STACK};
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::typst_preview::TypstLiveState;

/// Upper bound for symbol search results so every symbol in the full catalog (`All` = 340+) renders.
const MAX_SYMBOL_TILES: usize = 1024;

/// Maximum number of recently used symbols retained in the `Recent` category.
const MAX_RECENT_SYMBOLS: usize = 16;

/// Maximum number of command documentation cards rendered per filter view.
const MAX_DOC_CARDS: usize = 16;

/// Maximum number of font rows rendered per filter view.
const MAX_FONT_ROWS: usize = 60;

/// Active sub-tab displayed inside the Tinymist Typst Studio sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypstStudioTab {
    /// Clickable 220+ Math & Typst Symbol Icon Grid.
    #[default]
    Symbols,
    /// Document outline, metrics, `<label>` / `@ref` index, and live diagnostics.
    Outline,
    /// Typst command documentation and snippet reference explorer.
    Docs,
    /// Curated Tinymist `@preview` template and package gallery.
    Templates,
    /// Live system and bundled Typst font explorer.
    Fonts,
    /// Export presets, formatting, pinning, cache management, and toolchain status.
    Export,
}

impl TypstStudioTab {
    /// Ordered list of all six studio tabs for the top icon tab strip.
    pub const ALL: [Self; 6] = [
        Self::Symbols,
        Self::Outline,
        Self::Docs,
        Self::Templates,
        Self::Fonts,
        Self::Export,
    ];

    /// Short human-readable label for this tab.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Symbols => "Symbols",
            Self::Outline => "Outline",
            Self::Docs => "Docs",
            Self::Templates => "Templates",
            Self::Fonts => "Fonts",
            Self::Export => "Export",
        }
    }

    /// Monochrome Lucide icon for this tab.
    #[must_use]
    pub const fn icon(self) -> Icon {
        match self {
            Self::Symbols => Icon::Sigma,
            Self::Outline => Icon::ListTree,
            Self::Docs => Icon::Code,
            Self::Templates => Icon::Sparkles,
            Self::Fonts => Icon::Type,
            Self::Export => Icon::Download,
        }
    }
}

/// Export targets exposed in the Tinymist Export Hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypstExportAction {
    /// Standard PDF 1.7 document.
    Pdf17,
    /// Archival PDF/A-2b document.
    PdfA2b,
    /// Archival PDF/A-3b document.
    PdfA3b,
    /// Accessible tagged PDF/UA-1 document.
    PdfUa1,
    /// Rasterized PNG page output.
    Png,
    /// Scalable SVG vector page output.
    Svg,
    /// Experimental HTML output.
    Html,
    /// Markdown export via Tinymist.
    Markdown,
    /// Plain text extraction via Tinymist.
    Text,
}

impl TypstExportAction {
    /// Ordered list of all export actions rendered in the Export Hub.
    pub const ALL: [Self; 9] = [
        Self::Pdf17,
        Self::PdfA2b,
        Self::PdfA3b,
        Self::PdfUa1,
        Self::Png,
        Self::Svg,
        Self::Html,
        Self::Markdown,
        Self::Text,
    ];

    /// Compact button label for this export format.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pdf17 => "PDF 1.7",
            Self::PdfA2b => "PDF/A-2b",
            Self::PdfA3b => "PDF/A-3b",
            Self::PdfUa1 => "PDF/UA-1",
            Self::Png => "PNG",
            Self::Svg => "SVG",
            Self::Html => "HTML",
            Self::Markdown => "Markdown",
            Self::Text => "Plain Text",
        }
    }
}

/// Shared reactive state handles passed into [`typst_studio_view`].
#[derive(Clone, Copy)]
pub(crate) struct TypstStudioContext {
    pub buffer_text: Signal<String>,
    pub sym_query: Signal<String>,
    pub sym_category: Signal<SharedString>,
    pub recent_symbols: Signal<Vec<String>>,
    pub studio_tab: Signal<TypstStudioTab>,
    pub docs_query: Signal<String>,
    pub fonts_query: Signal<String>,
    pub available_fonts: Signal<Vec<String>>,
    pub pinned_main: Signal<Option<String>>,
    pub preview_dark: Signal<bool>,
    pub slide_mode: Signal<bool>,
    pub icon_size_px: Signal<u16>,
    pub live_state: Signal<TypstLiveState>,
}

/// Compact owned view model for one rendered symbol tile.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SymbolTileItem {
    unicode: String,
    typst_name: String,
    short_name: String,
    description: String,
}

impl SymbolTileItem {
    fn from_symbol(s: &TypstSymbol) -> Self {
        Self {
            unicode: s.unicode.to_owned(),
            typst_name: s.typst_name.to_owned(),
            short_name: truncate_label(s.typst_name, 7),
            description: s.description.to_owned(),
        }
    }
}

/// Compact owned view model for one command documentation card.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DocCardItem {
    name: String,
    kind: String,
    signature: String,
    summary: String,
    example: String,
    insert_text: String,
}

impl DocCardItem {
    fn from_entry(entry: &TypstDocEntry) -> Self {
        Self {
            name: entry.name.to_owned(),
            kind: entry.kind.to_owned(),
            signature: entry.signature.to_owned(),
            summary: entry.summary.to_owned(),
            example: entry.example.to_owned(),
            insert_text: entry.insert_text.to_owned(),
        }
    }
}

/// Compact owned view model for one template card in the gallery.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TemplateCardItem {
    id: String,
    name: String,
    category: String,
    package_spec: String,
    description: String,
    import_snippet: String,
    starter_document: String,
}

impl TemplateCardItem {
    fn from_spec(spec: &TypstTemplateSpec) -> Self {
        Self {
            id: spec.id.to_owned(),
            name: spec.name.to_owned(),
            category: spec.category.to_owned(),
            package_spec: spec.package_spec.to_owned(),
            description: spec.description.to_owned(),
            import_snippet: spec.import_snippet.to_owned(),
            starter_document: spec.starter_document.to_owned(),
        }
    }
}

/// Renders the complete VS Code Tinymist Sidebar Studio inside the Typst Studio drawer.
#[allow(clippy::too_many_arguments)]
pub(crate) fn typst_studio_view(
    cx: TypstStudioContext,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_replace_buffer: impl Fn(String, &'static str) + Copy + 'static,
    on_export: impl Fn(TypstExportAction) + Copy + 'static,
    on_format_doc: impl Fn() + Copy + 'static,
    on_toggle_pin_main: impl Fn() + Copy + 'static,
    on_refresh_fonts: impl Fn() + Copy + 'static,
    on_clear_cache: impl Fn() + Copy + 'static,
    on_compile_now: impl Fn() + Copy + 'static,
    on_open_preview: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
    on_decrease_icon_size: impl Fn() + Copy + 'static,
    on_reset_icon_size: impl Fn() + Copy + 'static,
    on_increase_icon_size: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_col()
        .gap_2()
        .w_full()
        .child(studio_tab_strip(
            cx,
            on_decrease_icon_size,
            on_reset_icon_size,
            on_increase_icon_size,
        ))
        .child(quick_action_bar(
            cx,
            on_open_preview,
            on_format_doc,
            on_toggle_pin_main,
            on_open_settings,
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Symbols,
            move || symbols_tab_view(cx, on_insert_snippet),
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Outline,
            move || outline_tab_view(cx, on_insert_snippet, on_open_preview),
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Docs,
            move || docs_tab_view(cx, on_insert_snippet),
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Templates,
            move || templates_tab_view(on_insert_snippet, on_replace_buffer),
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Fonts,
            move || fonts_tab_view(cx, on_insert_snippet, on_refresh_fonts),
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Export,
            move || {
                export_tab_view(
                    cx,
                    on_export,
                    on_format_doc,
                    on_toggle_pin_main,
                    on_clear_cache,
                    on_compile_now,
                    on_open_settings,
                )
            },
        ))
}

/// Top 6-tab accessible icon strip highlighting the active tab with `theme().accent`,
/// accompanied by inline `-` / `size` / `+` Typst icon size controls.
fn studio_tab_strip(
    cx: TypstStudioContext,
    on_decrease_icon_size: impl Fn() + Copy + 'static,
    on_reset_icon_size: impl Fn() + Copy + 'static,
    on_increase_icon_size: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let tab_icon_px = move || (f32::from(cx.icon_size_px.get()) * 0.85).clamp(12.0, 24.0);
    let mut strip = view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_1()
        .p_1()
        .rounded(move || theme().radius * 0.75)
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().border);

    for tab in TypstStudioTab::ALL {
        strip = strip.child(
            button()
                .on_press(move || cx.studio_tab.set(tab))
                .accessibility_label(tab.label())
                .selected(move || cx.studio_tab.get() == tab)
                .flex_1()
                .h(move || px((tab_icon_px() + 12.0).clamp(24.0, 38.0)))
                .items_center()
                .justify_center()
                .rounded(move || theme().radius * 0.55)
                .hover(|s| s.bg(move || theme().accent))
                .selected_style(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(icon_view_sized(tab.icon(), tab_icon_px)),
        );
    }

    view()
        .flex_col()
        .gap_1()
        .child(strip)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text(move || cx.studio_tab.get().label())
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(view().flex_1())
                .child(
                    button()
                        .on_press(on_decrease_icon_size)
                        .accessibility_label("Decrease Typst Icon Size")
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(move || theme().radius * 0.5)
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.82))
                        .child(text("−").text_xs().text_color(move || theme().foreground)),
                )
                .child(
                    button()
                        .on_press(on_reset_icon_size)
                        .accessibility_label("Reset Typst Icon Size")
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(move || theme().radius * 0.5)
                        .bg(move || theme().muted)
                        .hover(|s| s.bg(move || theme().accent))
                        .child(
                            text(move || format!("{}px", cx.icon_size_px.get()))
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    button()
                        .on_press(on_increase_icon_size)
                        .accessibility_label("Increase Typst Icon Size")
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(move || theme().radius * 0.5)
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.82))
                        .child(text("+").text_xs().text_color(move || theme().foreground)),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("Icon size")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(pill_badge(move || {
                    cx.live_state.with(|s| {
                        if s.compiling {
                            "Compiling...".to_owned()
                        } else if !s.pages.is_empty() {
                            format!("{}p · {}ms", s.pages.len(), s.compile_time_ms)
                        } else if s.detected_typst.is_some() {
                            "Tinymist Ready".to_owned()
                        } else {
                            "Setup Paths".to_owned()
                        }
                    })
                })),
        )
}

/// Compact quick-action bar directly below the studio tab strip.
fn quick_action_bar(
    cx: TypstStudioContext,
    on_open_preview: impl Fn() + Copy + 'static,
    on_format_doc: impl Fn() + Copy + 'static,
    on_toggle_pin_main: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1()
        .pb_2()
        .border_b_1()
        .border_color(move || theme().border)
        .child(compact_icon_action(
            Icon::BookOpen,
            "Preview",
            "Open Live Typst Preview",
            || false,
            on_open_preview,
        ))
        .child(
            button()
                .on_press(move || cx.preview_dark.update(|v| *v = !*v))
                .accessibility_label("Toggle Dark or Light Typst Preview")
                .selected(move || cx.preview_dark.get())
                .h(px(26.0))
                .px(px(6.0))
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(move || theme().radius * 0.6)
                .bg(move || theme().secondary)
                .border_1()
                .border_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .selected_style(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(when(
                    move || cx.preview_dark.get(),
                    move || icon_view(Icon::Sun, 13.0),
                ))
                .child(when(
                    move || !cx.preview_dark.get(),
                    move || icon_view(Icon::Moon, 13.0),
                ))
                .child(
                    text(move || {
                        if cx.preview_dark.get() {
                            "Light"
                        } else {
                            "Dark"
                        }
                    })
                    .text_xs()
                    .text_color(move || theme().secondary_foreground),
                ),
        )
        .child(compact_icon_action(
            Icon::Wand,
            "Format",
            "Format Typst document via typstyle",
            || false,
            on_format_doc,
        ))
        .child(compact_icon_action(
            Icon::Pin,
            "Pin",
            "Pin or unpin main Typst file",
            move || cx.pinned_main.with(Option::is_some),
            on_toggle_pin_main,
        ))
        .child(compact_icon_action(
            Icon::Settings,
            "Paths",
            "Configure Typst and Tinymist paths",
            || false,
            on_open_settings,
        ))
}

/// Tab 1 — VS Code Tinymist Math & Typst Symbol Icon Grid.
fn symbols_tab_view(
    cx: TypstStudioContext,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
) -> impl IntoElement {
    let total_catalog = typst_symbol_catalog().len();

    let filtered_tiles = computed(move || {
        let query = cx.sym_query.get();
        let trimmed = query.trim();
        if !trimmed.is_empty() {
            let matches = search_symbols(trimmed, MAX_SYMBOL_TILES);
            let total = matches.len();
            let items: Vec<SymbolTileItem> = matches
                .into_iter()
                .take(MAX_SYMBOL_TILES)
                .map(SymbolTileItem::from_symbol)
                .collect();
            return (items, total);
        }

        let category = cx.sym_category.get();
        let cat_str = category.as_str();

        if cat_str.is_empty() || cat_str.eq_ignore_ascii_case("All") {
            let catalog = typst_symbol_catalog();
            let total = catalog.len();
            let items: Vec<SymbolTileItem> =
                catalog.iter().map(SymbolTileItem::from_symbol).collect();
            return (items, total);
        }

        if cat_str.eq_ignore_ascii_case("Recent") {
            let recents = cx.recent_symbols.get();
            let catalog = typst_symbol_catalog();
            let mut items = Vec::new();
            for name in recents.iter().take(MAX_RECENT_SYMBOLS) {
                if let Some(found) = catalog.iter().find(|s| s.typst_name == name.as_str()) {
                    items.push(SymbolTileItem::from_symbol(found));
                }
            }
            let total = items.len();
            return (items, total);
        }

        let cat_matches = symbols_by_category(cat_str);
        let total = cat_matches.len();
        let items: Vec<SymbolTileItem> = cat_matches
            .into_iter()
            .take(MAX_SYMBOL_TILES)
            .map(SymbolTileItem::from_symbol)
            .collect();
        (items, total)
    });

    // Build ordered, deduplicated category pill list starting with All & Recent.
    let mut categories: Vec<&'static str> = vec!["All", "Recent"];
    for cat in SYMBOL_CATEGORIES {
        if !categories
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(cat))
        {
            categories.push(cat);
        }
    }

    let mut category_bar = view().flex_row().flex_wrap().gap_1();
    for cat in categories {
        category_bar = category_bar.child(
            button()
                .on_press(move || {
                    cx.sym_category.set(SharedString::from(cat));
                    cx.sym_query.set(String::new());
                })
                .accessibility_label(format!("Filter symbols by {cat}"))
                .selected(move || {
                    let active = cx.sym_category.get();
                    if active.is_empty() {
                        cat == "All"
                    } else {
                        active.as_str().eq_ignore_ascii_case(cat)
                    }
                })
                .px(px(7.0))
                .py(px(3.0))
                .rounded(move || theme().radius * 0.5)
                .bg(move || theme().secondary)
                .border_1()
                .border_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .selected_style(|s| {
                    s.bg(move || theme().primary)
                        .border_color(move || theme().primary)
                })
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(text(cat).text_xs().text_color(move || {
                    let active = cx.sym_category.get();
                    let is_active = if active.is_empty() {
                        cat == "All"
                    } else {
                        active.as_str().eq_ignore_ascii_case(cat)
                    };
                    if is_active {
                        theme().primary_foreground
                    } else {
                        theme().secondary_foreground
                    }
                })),
        );
    }

    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("MATH & TYPST SYMBOLS"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    let q = cx.sym_query.get();
                    let (items, total) = filtered_tiles.get();
                    if q.trim().is_empty()
                        && (cx.sym_category.get().is_empty()
                            || cx.sym_category.get().as_str().eq_ignore_ascii_case("All"))
                    {
                        format!("{total_catalog} symbols")
                    } else if items.len() < total {
                        format!("{}/{} shown", items.len(), total)
                    } else {
                        format!("{total} match(es)")
                    }
                })),
        )
        .child(search_input(
            "Search all 340 Typst & math symbols...",
            cx.sym_query,
            move |_| {},
        ))
        .child(category_bar)
        .child(when(
            move || filtered_tiles.with(|(items, _)| items.is_empty()),
            move || {
                view()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text(move || {
                            if cx
                                .sym_category
                                .get()
                                .as_str()
                                .eq_ignore_ascii_case("Recent")
                                && cx.sym_query.get().trim().is_empty()
                            {
                                "Click any math symbol to build your Recent history."
                            } else {
                                "No matching Typst symbols found."
                            }
                        })
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        .child(view().flex_row().flex_wrap().gap_1().child(each(
            move || filtered_tiles.get().0,
            |item| item.typst_name.clone(),
            move |sym_sig, _idx| {
                let tile = sym_sig.get_untracked();
                let a11y = format!("Insert {} ({})", tile.typst_name, tile.description);
                let ident_for_click = tile.typst_name;

                button()
                    .on_press(move || {
                        let ident = ident_for_click.clone();
                        cx.recent_symbols.update(|list| {
                            list.retain(|existing| existing != &ident);
                            list.insert(0, ident.clone());
                            list.truncate(MAX_RECENT_SYMBOLS);
                        });
                        on_insert_snippet(ident, "Inserted Typst symbol");
                    })
                    .accessibility_label(a11y)
                    .w(move || px((f32::from(cx.icon_size_px.get()) * 2.95).max(48.0)))
                    .h(move || px((f32::from(cx.icon_size_px.get()) * 2.85).max(46.0)))
                    .px(px(3.0))
                    .py(px(3.0))
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(1.0))
                    .overflow_hidden()
                    .rounded(move || theme().radius * 0.6)
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.82))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        view()
                            .w_full()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .child(
                                text(move || display_symbol_glyph(&sym_sig.get().unicode))
                                    .w_full()
                                    .text_center()
                                    .font_family(DEFAULT_MATH_FONT_STACK)
                                    .text_size(move || px(f32::from(cx.icon_size_px.get())))
                                    .line_height(move || {
                                        px((f32::from(cx.icon_size_px.get()) * 1.15).ceil())
                                    })
                                    .text_color(move || theme().foreground),
                            ),
                    )
                    .child(
                        text(move || sym_sig.get().short_name)
                            .w_full()
                            .text_center()
                            .text_size(px(9.5))
                            .line_height(px(12.0))
                            .text_color(move || theme().muted_foreground),
                    )
            },
        )))
}

/// Ensures standalone Unicode combining diacritic marks (e.g. `hat`, `tilde`, `vec`, `dot`)
/// render centered on a dotted-circle base (`◌`) instead of drifting outside their symbol tile.
fn display_symbol_glyph(unicode: &str) -> String {
    let trimmed = unicode.trim();
    if let Some(first) = trimmed.chars().next()
        && is_combining_mark(first)
    {
        return format!("\u{25CC}{trimmed}");
    }
    trimmed.to_owned()
}

const fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

/// Tab 2 — Document Metrics, Outline Headings, `<label>` / `@ref` Index & Diagnostics.
fn outline_tab_view(
    cx: TypstStudioContext,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_open_preview: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let metrics = computed(move || {
        let src = cx.buffer_text.get();
        let page_count = cx.live_state.with(|s| s.pages.len());
        compute_typst_document_metrics(&src, page_count)
    });
    let headings = computed(move || extract_typst_outline(&cx.buffer_text.get()));
    let labels_index = computed(move || extract_typst_labels(&cx.buffer_text.get()));

    view()
        .flex_col()
        .gap_2()
        .child(section_label("DOCUMENT METRICS"))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .child(metric_tile("Words", move || {
                    metrics.get().word_count.to_string()
                }))
                .child(metric_tile("Pages", move || {
                    metrics.get().page_count.to_string()
                }))
                .child(metric_tile("Headings", move || {
                    metrics.get().heading_count.to_string()
                }))
                .child(metric_tile("Labels", move || {
                    metrics.get().label_count.to_string()
                }))
                .child(metric_tile("Refs", move || {
                    metrics.get().reference_count.to_string()
                }))
                .child(metric_tile("Compile ms", move || {
                    cx.live_state.with(|s| s.compile_time_ms.to_string())
                })),
        )
        .child(section_label("HEADINGS OUTLINE"))
        .child(when(
            move || headings.with(Vec::is_empty),
            move || {
                text("No Typst headings (`= Title`) in active buffer.")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || headings.get().into_iter().enumerate().collect::<Vec<_>>(),
            |(idx, h)| (*idx, h.line, h.title.clone()),
            move |entry_sig, _idx| {
                let (_, heading) = entry_sig.get_untracked();
                let indent_px = ((heading.level.saturating_sub(1)).min(4) as f32) * 10.0;
                let level_marker = "=".repeat(heading.level.min(4));
                let line_badge = format!("L{}", heading.line);
                let title_display = heading.title;
                let a11y = format!("Jump to heading {title_display} at {line_badge}");

                button()
                    .on_press(on_open_preview)
                    .accessibility_label(a11y)
                    .w_full()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(view().w(px(indent_px)))
                    .child(
                        text(level_marker)
                            .text_xs()
                            .font_family(DEFAULT_CODE_FONT_STACK)
                            .text_color(move || theme().primary),
                    )
                    .child(
                        text(title_display)
                            .text_xs()
                            .text_color(move || theme().foreground)
                            .min_w(px(0.0))
                            .flex_1(),
                    )
                    .child(pill_badge(line_badge))
            },
        )))
        .child(section_label("LABELS (<label>) — CLICK TO INSERT @ref"))
        .child(when(
            move || labels_index.with(|idx| idx.definitions.is_empty()),
            move || {
                text("No `<label>` definitions found.")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || {
                labels_index
                    .get()
                    .definitions
                    .into_iter()
                    .enumerate()
                    .collect::<Vec<_>>()
            },
            |(idx, def)| (*idx, def.name.clone(), def.line),
            move |def_sig, _idx| {
                let (_, def) = def_sig.get_untracked();
                let insert_ref = format!("@{}", def.name);
                let display = format!("<{}>", def.name);
                let line_label = format!("L{}", def.line);

                button()
                    .on_press(move || {
                        on_insert_snippet(insert_ref.clone(), "Inserted @label reference");
                    })
                    .accessibility_label(format!("Insert reference @{}", def.name))
                    .w_full()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        text(display)
                            .text_xs()
                            .font_family(DEFAULT_CODE_FONT_STACK)
                            .text_color(move || theme().foreground)
                            .min_w(px(0.0))
                            .flex_1(),
                    )
                    .child(pill_badge(line_label))
            },
        )))
        .child(section_label("REFERENCES (@ref)"))
        .child(when(
            move || labels_index.with(|idx| idx.references.is_empty()),
            move || {
                text("No `@ref` usages found.")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || {
                labels_index
                    .get()
                    .references
                    .into_iter()
                    .enumerate()
                    .collect::<Vec<_>>()
            },
            |(idx, r)| (*idx, r.name.clone(), r.line),
            move |ref_sig, _idx| {
                let (_, usage) = ref_sig.get_untracked();
                view()
                    .px(px(6.0))
                    .py(px(3.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        text(format!("@{}", usage.name))
                            .text_xs()
                            .font_family(DEFAULT_CODE_FONT_STACK)
                            .text_color(move || theme().muted_foreground)
                            .min_w(px(0.0))
                            .flex_1(),
                    )
                    .child(pill_badge(format!("L{}", usage.line)))
            },
        )))
        .child(section_label("DIAGNOSTICS"))
        .child(
            view()
                .p_2()
                .gap_1()
                .rounded(px(8.0))
                .bg(move || theme().background)
                .border_1()
                .border_color(move || {
                    cx.live_state.with(|s| {
                        if s.error_text.is_some() || !s.diagnostic_lines.is_empty() {
                            theme().destructive
                        } else {
                            theme().border
                        }
                    })
                })
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(when(
                            move || {
                                cx.live_state.with(|s| {
                                    s.error_text.is_none() && s.diagnostic_lines.is_empty()
                                })
                            },
                            move || icon_view(Icon::FileCheck, 14.0),
                        ))
                        .child(when(
                            move || {
                                cx.live_state.with(|s| {
                                    s.error_text.is_some() || !s.diagnostic_lines.is_empty()
                                })
                            },
                            move || icon_view(Icon::AlertTriangle, 14.0),
                        ))
                        .child(
                            text(move || {
                                cx.live_state.with(|s| {
                                    if !s.diagnostic_lines.is_empty() {
                                        format!("{} diagnostic(s)", s.diagnostic_lines.len())
                                    } else if s.error_text.is_some() {
                                        "Compilation error".to_owned()
                                    } else {
                                        "No diagnostics — clean build".to_owned()
                                    }
                                })
                            })
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                        ),
                )
                .child(when(
                    move || {
                        cx.live_state
                            .with(|s| s.error_text.is_some() || !s.diagnostic_lines.is_empty())
                    },
                    move || {
                        text(move || {
                            cx.live_state.with(|s| {
                                if !s.diagnostic_lines.is_empty() {
                                    s.diagnostic_lines
                                        .iter()
                                        .take(6)
                                        .cloned()
                                        .collect::<Vec<_>>()
                                        .join("\n")
                                } else {
                                    s.error_text.clone().unwrap_or_default()
                                }
                            })
                        })
                        .text_xs()
                        .font_family(DEFAULT_CODE_FONT_STACK)
                        .text_color(move || theme().destructive)
                    },
                )),
        )
}

/// Tab 3 — Searchable Typst Command Reference & Help Explorer.
fn docs_tab_view(
    cx: TypstStudioContext,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
) -> impl IntoElement {
    let entries = computed(move || {
        let query = cx.docs_query.get();
        let trimmed = query.trim();
        if trimmed.is_empty() {
            typst_command_catalog()
                .iter()
                .take(MAX_DOC_CARDS)
                .map(DocCardItem::from_entry)
                .collect::<Vec<_>>()
        } else {
            complete_typst_prefix(trimmed, MAX_DOC_CARDS)
                .into_iter()
                .map(DocCardItem::from_entry)
                .collect::<Vec<_>>()
        }
    });

    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("TYPST COMMAND DOCS"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    format!("{} shown", entries.with(Vec::len))
                })),
        )
        .child(search_input(
            "Search commands (#set, #table, #figure)...",
            cx.docs_query,
            move |_| {},
        ))
        .child(when(
            move || entries.with(Vec::is_empty),
            move || {
                text("No matching Typst commands found.")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(view().flex_col().gap_2().child(each(
            move || entries.get(),
            |item| item.name.clone(),
            move |doc_sig, _idx| {
                let doc = doc_sig.get_untracked();
                let insert_text = if doc.insert_text.is_empty() {
                    doc.example.clone()
                } else {
                    doc.insert_text.clone()
                };

                view()
                    .p_2()
                    .gap_1()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                text(doc.name)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(pill_badge(doc.kind))
                            .child(view().flex_1())
                            .child(action_button(
                                "Insert",
                                ButtonVariant::Secondary,
                                move || {
                                    on_insert_snippet(
                                        insert_text.clone(),
                                        "Inserted Typst command",
                                    );
                                },
                            )),
                    )
                    .child(
                        view()
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(move || theme().muted)
                            .child(
                                text(doc.signature)
                                    .text_xs()
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .text_color(move || theme().foreground),
                            ),
                    )
                    .child(
                        text(doc.summary)
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(move || theme().secondary)
                            .border_1()
                            .border_color(move || theme().border)
                            .child(
                                text(doc.example)
                                    .text_xs()
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .text_color(move || theme().secondary_foreground),
                            ),
                    )
            },
        )))
}

/// Tab 4 — Curated Tinymist Template & `@preview` Package Gallery.
fn templates_tab_view(
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_replace_buffer: impl Fn(String, &'static str) + Copy + 'static,
) -> impl IntoElement {
    let gallery: Vec<TemplateCardItem> = typst_template_gallery()
        .iter()
        .map(TemplateCardItem::from_spec)
        .collect();
    let count = gallery.len();

    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("TEMPLATE & PACKAGE GALLERY"))
                .child(view().flex_1())
                .child(pill_badge(format!("{count} templates"))),
        )
        .child(view().flex_col().gap_2().child(each(
            move || gallery.clone(),
            |tpl| tpl.id.clone(),
            move |tpl_sig, _idx| {
                let tpl = tpl_sig.get_untracked();
                let import_snippet = tpl.import_snippet;
                let starter_document = tpl.starter_document;

                view()
                    .p_2()
                    .gap_1()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(tpl.name)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                            .child(pill_badge(tpl.category)),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(icon_view(Icon::Package, 12.0))
                            .child(
                                text(tpl.package_spec)
                                    .text_xs()
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .text_color(move || theme().primary),
                            ),
                    )
                    .child(
                        text(tpl.description)
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .pt_1()
                            .child(action_button(
                                "Insert #import",
                                ButtonVariant::Secondary,
                                move || {
                                    on_insert_snippet(
                                        import_snippet.clone(),
                                        "Inserted Typst package #import",
                                    );
                                },
                            ))
                            .child(action_button(
                                "Use Starter",
                                ButtonVariant::Primary,
                                move || {
                                    on_replace_buffer(
                                        starter_document.clone(),
                                        "Loaded Typst starter template",
                                    );
                                },
                            )),
                    )
            },
        )))
}

/// Tab 5 — Live System & Bundled Font Explorer.
fn fonts_tab_view(
    cx: TypstStudioContext,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_refresh_fonts: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let filtered_fonts = computed(move || {
        let query = cx.fonts_query.get().trim().to_ascii_lowercase();
        cx.available_fonts.with(|fonts| {
            let matches: Vec<String> = fonts
                .iter()
                .filter(|f| query.is_empty() || f.to_ascii_lowercase().contains(&query))
                .take(MAX_FONT_ROWS)
                .cloned()
                .collect();
            (matches, fonts.len())
        })
    });

    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("FONTS EXPLORER"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    let (shown, total) = filtered_fonts.get();
                    if shown.len() < total {
                        format!("{}/{}", shown.len(), total)
                    } else {
                        format!("{total} font(s)")
                    }
                })),
        )
        .child(action_button(
            "Refresh Fonts",
            ButtonVariant::Secondary,
            on_refresh_fonts,
        ))
        .child(search_input(
            "Filter system & bundled fonts...",
            cx.fonts_query,
            move |_| {},
        ))
        .child(when(
            move || filtered_fonts.with(|(list, _)| list.is_empty()),
            move || {
                view()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text("No fonts loaded yet. Click Refresh Fonts to query `typst fonts`.")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || filtered_fonts.get().0,
            |font_name| font_name.clone(),
            move |font_sig, _idx| {
                let font_name = font_sig.get_untracked();
                let click_name = font_name.clone();

                button()
                    .on_press(move || {
                        let snippet = format!("#set text(font: \"{click_name}\")\n");
                        on_insert_snippet(snippet, "Inserted Typst font rule");
                    })
                    .accessibility_label(format!("Insert #set text(font: \"{font_name}\")"))
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(icon_view(Icon::Type, 13.0))
                    .child(
                        text(font_name)
                            .text_xs()
                            .text_color(move || theme().foreground)
                            .min_w(px(0.0))
                            .flex_1(),
                    )
                    .child(
                        text("Apply")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
            },
        )))
}

/// Tab 6 — Full Tinymist Export & Build Hub.
#[allow(clippy::too_many_arguments)]
fn export_tab_view(
    cx: TypstStudioContext,
    on_export: impl Fn(TypstExportAction) + Copy + 'static,
    on_format_doc: impl Fn() + Copy + 'static,
    on_toggle_pin_main: impl Fn() + Copy + 'static,
    on_clear_cache: impl Fn() + Copy + 'static,
    on_compile_now: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let mut export_grid = view().flex_row().flex_wrap().gap_1();
    for action in TypstExportAction::ALL {
        export_grid = export_grid.child(action_button(
            action.label(),
            ButtonVariant::Secondary,
            move || on_export(action),
        ));
    }

    view()
        .flex_col()
        .gap_2()
        .child(section_label("EXPORT DOCUMENT (TINYMIST)"))
        .child(export_grid)
        .child(section_label("BUILD & WORKSPACE ACTIONS"))
        .child(action_button(
            "Compile Now",
            ButtonVariant::Primary,
            on_compile_now,
        ))
        .child(action_button(
            "Format Document (typstyle)",
            ButtonVariant::Secondary,
            on_format_doc,
        ))
        .child(action_button(
            move || {
                if cx.pinned_main.with(Option::is_some) {
                    "Unpin Main File"
                } else {
                    "Pin / Unpin Main File"
                }
            },
            ButtonVariant::Secondary,
            on_toggle_pin_main,
        ))
        .child(action_button(
            "Clear Tinymist Cache",
            ButtonVariant::Ghost,
            on_clear_cache,
        ))
        .child(action_button(
            "Configure Typst / Tinymist Paths",
            ButtonVariant::Ghost,
            on_open_settings,
        ))
        .child(section_label("PREVIEW MODE"))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .child(compact_icon_action(
                    Icon::Moon,
                    "Dark Preview",
                    "Toggle Dark Mode Preview",
                    move || cx.preview_dark.get(),
                    move || cx.preview_dark.update(|v| *v = !*v),
                ))
                .child(compact_icon_action(
                    Icon::Presentation,
                    "Slide Mode",
                    "Toggle Slide Preview Mode",
                    move || cx.slide_mode.get(),
                    move || cx.slide_mode.update(|v| *v = !*v),
                )),
        )
        .child(section_label("TOOLCHAIN STATUS"))
        .child(
            view()
                .p_2()
                .gap_1()
                .rounded(px(8.0))
                .bg(move || theme().background)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                .child(kv_row("typst", move || {
                    cx.live_state.with(|s| {
                        s.detected_typst.as_ref().map_or_else(
                            || "Not detected".to_owned(),
                            |t| t.version.clone().unwrap_or_else(|| "Detected".to_owned()),
                        )
                    })
                }))
                .child(kv_row("tinymist lsp", move || {
                    cx.live_state
                        .with(|s| match (&s.detected_tinymist, s.tinymist_pid) {
                            (Some(_), Some(pid)) => format!("PID {pid}"),
                            (Some(t), None) => {
                                t.version.clone().unwrap_or_else(|| "Detected".to_owned())
                            }
                            (None, _) => "Not detected".to_owned(),
                        })
                }))
                .child(kv_row("Pinned Main", move || {
                    cx.pinned_main
                        .get()
                        .unwrap_or_else(|| "Auto (active file)".to_owned())
                })),
        )
}

fn section_label(label: &'static str) -> impl IntoElement {
    text(label)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().muted_foreground)
}

fn kv_row(label: &'static str, value: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(view().flex_1())
        .child(
            text(value)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
}

fn metric_tile(label: &'static str, value: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .w(px(72.0))
        .p_2()
        .rounded(px(6.0))
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().border)
        .flex_col()
        .items_start()
        .child(
            text(value)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

fn compact_icon_action(
    icon: Icon,
    label: &'static str,
    a11y_label: &'static str,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .selected(selected)
        .h(px(26.0))
        .px(px(6.0))
        .flex_row()
        .items_center()
        .gap_1()
        .rounded(move || theme().radius * 0.6)
        .bg(move || theme().secondary)
        .border_1()
        .border_color(move || theme().border)
        .hover(|s| s.bg(move || theme().accent))
        .selected_style(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon_view(icon, 13.0))
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().secondary_foreground),
        )
}

/// Cleanly truncates a Typst identifier to `max_chars` characters for compact symbol tiles.
fn truncate_label(raw: &str, max_chars: usize) -> String {
    let count = raw.chars().count();
    if count <= max_chars {
        return raw.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = raw.chars().take(keep).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combining_marks_are_centered_with_dotted_circle_base() {
        assert_eq!(display_symbol_glyph("\u{0302}"), "\u{25CC}\u{0302}");
        assert_eq!(display_symbol_glyph("\u{20D7}"), "\u{25CC}\u{20D7}");
        assert_eq!(display_symbol_glyph("α"), "α");
        assert_eq!(display_symbol_glyph("∑"), "∑");
    }

    #[test]
    fn all_symbols_limit_covers_entire_catalog() {
        assert!(MAX_SYMBOL_TILES >= typst_symbol_catalog().len());
    }
}
