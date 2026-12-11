//! Customizable Date, Time & ISO Week Number formatter and interactive insertion modal.
//!
//! Supports two complementary, zero-panic formatting syntaxes side by side:
//! - **Human-friendly tokens (Day.js / Moment / ISO style):** `YYYY`, `YY`, `GGGG` (ISO week-year),
//!   `MMMM`, `MMM`, `MM`, `M`, `DD`, `D`, `DDD` (day of year), `dddd`, `ddd`, `E` (ISO weekday
//!   `1–7`), `WW` (ISO 8601 week `01–53`), `W` (`1–53`), `Q` (quarter `1–4`), `HH`, `H`, `hh`,
//!   `h`, `mm`, `ss`, `A`, `a`, `Z`, `ZZ`, `X` (Unix seconds), plus `[escaped literal]` brackets.
//! - **Classic `strftime` percent tokens:** `%Y`, `%y`, `%m`, `%d`, `%H`, `%I`, `%M`, `%S`, `%p`,
//!   `%V` (ISO week), `%G` (ISO week-year), `%W` (Monday-based week), `%U` (Sunday-based week),
//!   `%A`, `%a`, `%B`, `%b`, `%j`, `%u`, `%z`, `%:z`, `%s`, `%%`.

use chrono::{DateTime, Datelike, FixedOffset, Local, Timelike, Utc};
use ecclesia_ui::controls::{
    ButtonVariant, action_button, close_action_button, pill_badge, search_input,
};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};

use crate::mini_animate::{MotionMode, modal_enter_motion};

/// Default quick-insert format pattern combining ISO date, ISO 8601 week number, and 24-hour time.
pub const DEFAULT_DATETIME_FORMAT: &str = "YYYY-MM-DD ([W]WW) HH:mm";

/// Clock source used when formatting and inserting date/time strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TimeZoneMode {
    /// Use the host OS's local timezone (`chrono::Local::now()`).
    #[default]
    Local,
    /// Use Coordinated Universal Time (`chrono::Utc::now()`).
    Utc,
}

impl TimeZoneMode {
    /// Human-readable label shown on toggle pills.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Local => "Local Time",
            Self::Utc => "UTC",
        }
    }

    /// Returns the current timestamp in this timezone mode as a [`DateTime<FixedOffset>`].
    #[must_use]
    pub fn now(self) -> DateTime<FixedOffset> {
        match self {
            Self::Local => Local::now().fixed_offset(),
            Self::Utc => Utc::now().fixed_offset(),
        }
    }
}

/// Built-in static preset entry rendered in the Insert Date & Time modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTimePreset {
    /// Stable identifier.
    pub id: &'static str,
    /// Short display title.
    pub label: &'static str,
    /// Category badge (`ISO`, `Week`, `Prose`, `Time`, `Typst`, `File`).
    pub category: &'static str,
    /// Format pattern evaluated by [`format_datetime`].
    pub pattern: &'static str,
}

/// User-saved custom date/time format persisted in `UserSettings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedDateTimePreset {
    /// User-facing label (e.g., `"Meeting Note"`).
    pub label: String,
    /// Custom format pattern evaluated by [`format_datetime`].
    pub pattern: String,
}

/// Curated built-in presets covering ISO 8601 dates, ISO week numbers, prose, timestamps,
/// filenames, RFC 3339, and Typst `#datetime(...)` literals.
pub const BUILTIN_PRESETS: &[DateTimePreset] = &[
    DateTimePreset {
        id: "iso_date",
        label: "ISO Date",
        category: "ISO",
        pattern: "YYYY-MM-DD",
    },
    DateTimePreset {
        id: "iso_date_week",
        label: "Date + ISO Week",
        category: "Week",
        pattern: "YYYY-MM-DD ([W]WW)",
    },
    DateTimePreset {
        id: "iso_week_date",
        label: "ISO 8601 Week Date",
        category: "Week",
        pattern: "GGGG-[W]WW-E",
    },
    DateTimePreset {
        id: "week_header",
        label: "Weekly Note Header",
        category: "Week",
        pattern: "[Week] WW, GGGG · ddd, MMM DD",
    },
    DateTimePreset {
        id: "iso_datetime",
        label: "ISO Date & Time",
        category: "ISO",
        pattern: "YYYY-MM-DD HH:mm",
    },
    DateTimePreset {
        id: "iso_datetime_week",
        label: "Date, Week & Time",
        category: "Week",
        pattern: "YYYY-MM-DD ([W]WW) HH:mm",
    },
    DateTimePreset {
        id: "iso_datetime_sec",
        label: "ISO Full Timestamp",
        category: "ISO",
        pattern: "YYYY-MM-DD HH:mm:ss",
    },
    DateTimePreset {
        id: "rfc3339",
        label: "RFC 3339 / Offset",
        category: "ISO",
        pattern: "YYYY-MM-DD[T]HH:mm:ssZ",
    },
    DateTimePreset {
        id: "prose_long",
        label: "Long Prose Date",
        category: "Prose",
        pattern: "dddd, MMMM DD, YYYY",
    },
    DateTimePreset {
        id: "us_12h",
        label: "US Date & 12h Time",
        category: "Prose",
        pattern: "MM/DD/YYYY hh:mm A",
    },
    DateTimePreset {
        id: "time_24h",
        label: "Time Only (24h)",
        category: "Time",
        pattern: "HH:mm:ss",
    },
    DateTimePreset {
        id: "filename_stamp",
        label: "Filename Stamp",
        category: "File",
        pattern: "YYYY-MM-DD_HH-mm-ss",
    },
    DateTimePreset {
        id: "typst_datetime",
        label: "Typst #datetime(...)",
        category: "Typst",
        pattern: "[#datetime(year: ]YYYY[, month: ]M[, day: ]D[)]",
    },
    DateTimePreset {
        id: "quarter_week",
        label: "Quarter & Week",
        category: "Week",
        pattern: "YYYY-[Q]Q · [W]WW",
    },
];

/// Interactive token documentation item rendered in the customization cheatsheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenDoc {
    /// Group heading (`Date`, `Week & Calendar`, `Time`, `Zone & Escape`).
    pub group: &'static str,
    /// Insertable token string.
    pub token: &'static str,
    /// Plain-English description.
    pub description: &'static str,
}

/// Complete clickable token reference displayed inside the Insert Date & Time modal.
pub const TOKEN_REFERENCE: &[TokenDoc] = &[
    TokenDoc {
        group: "Date",
        token: "YYYY",
        description: "4-digit year",
    },
    TokenDoc {
        group: "Date",
        token: "YY",
        description: "2-digit year",
    },
    TokenDoc {
        group: "Date",
        token: "MMMM",
        description: "Full month",
    },
    TokenDoc {
        group: "Date",
        token: "MMM",
        description: "Short month",
    },
    TokenDoc {
        group: "Date",
        token: "MM",
        description: "Month (01–12)",
    },
    TokenDoc {
        group: "Date",
        token: "DD",
        description: "Day (01–31)",
    },
    TokenDoc {
        group: "Date",
        token: "dddd",
        description: "Full weekday",
    },
    TokenDoc {
        group: "Date",
        token: "ddd",
        description: "Short weekday",
    },
    TokenDoc {
        group: "Week & Calendar",
        token: "WW",
        description: "ISO week (01–53)",
    },
    TokenDoc {
        group: "Week & Calendar",
        token: "W",
        description: "ISO week (1–53)",
    },
    TokenDoc {
        group: "Week & Calendar",
        token: "GGGG",
        description: "ISO week-year",
    },
    TokenDoc {
        group: "Week & Calendar",
        token: "E",
        description: "ISO weekday (1=Mon)",
    },
    TokenDoc {
        group: "Week & Calendar",
        token: "Q",
        description: "Quarter (1–4)",
    },
    TokenDoc {
        group: "Week & Calendar",
        token: "DDD",
        description: "Day of year (001–366)",
    },
    TokenDoc {
        group: "Time",
        token: "HH",
        description: "Hour 24h (00–23)",
    },
    TokenDoc {
        group: "Time",
        token: "hh",
        description: "Hour 12h (01–12)",
    },
    TokenDoc {
        group: "Time",
        token: "mm",
        description: "Minute (00–59)",
    },
    TokenDoc {
        group: "Time",
        token: "ss",
        description: "Second (00–59)",
    },
    TokenDoc {
        group: "Time",
        token: "A",
        description: "AM / PM",
    },
    TokenDoc {
        group: "Zone & Escape",
        token: "Z",
        description: "UTC offset (+HH:MM)",
    },
    TokenDoc {
        group: "Zone & Escape",
        token: "X",
        description: "Unix seconds",
    },
    TokenDoc {
        group: "Zone & Escape",
        token: "[text]",
        description: "Literal text escape",
    },
];

/// Outcome of formatting a custom pattern, including non-fatal syntax hints so live typing
/// stays helpful without ever panicking or blanking the preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedDateTime {
    /// Rendered date/time string ready to insert into the editor.
    pub rendered: String,
    /// Optional gentle warning (e.g., unclosed `[` escape bracket or unrecognized `%` specifier).
    pub warning: Option<String>,
}

/// Detects whether `pattern` uses classic `strftime` syntax (`%Y`, `%V`, `%:z`, `%%`, etc.)
/// rather than Day.js / ISO tokens (`YYYY`, `WW`, `[literal]`).
///
/// Keeping the two syntaxes mutually exclusive prevents plain English text inside a `strftime`
/// template (such as `Date: %Y-%m-%d (%G-W%V)`) from having bare letters like `D`, `a`, or `W`
/// accidentally expanded as Day.js tokens, and lets `[%Y-%m-%d]` keep literal square brackets.
fn uses_strftime_syntax(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    bytes
        .windows(2)
        .any(|w| w[0] == b'%' && (w[1].is_ascii_alphabetic() || w[1] == b':' || w[1] == b'%'))
}

/// Formats `dt` according to `pattern`, supporting both human-friendly tokens (`YYYY`, `WW`,
/// `GGGG`, `HH`, `[literal]`, etc.) and classic `strftime` (`%Y`, `%V`, `%G`, `%H`, `%M`, `%S`).
#[must_use]
pub fn format_datetime(dt: DateTime<FixedOffset>, pattern: &str) -> FormattedDateTime {
    let mut out = String::with_capacity(pattern.len().saturating_add(16));
    let mut warning: Option<String> = None;
    let bytes = pattern.as_bytes();
    let len = bytes.len();
    let mut i = 0_usize;
    let strftime_mode = uses_strftime_syntax(pattern);

    let iso = dt.iso_week();
    let month_idx = dt.month0() as usize;
    let weekday_idx = dt.weekday().num_days_from_monday() as usize;

    while i < len {
        let rest = &pattern[i..];

        // 1. Bracket-escaped literal text (Day.js mode): `[Week]` -> `Week`
        if !strftime_mode && bytes[i] == b'[' {
            if let Some(close_rel) = rest[1..].find(']') {
                out.push_str(&rest[1..1 + close_rel]);
                i += close_rel + 2;
                continue;
            }
            if warning.is_none() {
                warning = Some("Unclosed `[` literal escape — add `]` to finish".to_owned());
            }
            out.push('[');
            i += 1;
            continue;
        }

        // 2. Classic `strftime` `%` specifiers (`%V` ISO week, `%G` ISO week-year, `%Y`, etc.)
        if strftime_mode && bytes[i] == b'%' {
            if i + 1 < len {
                if rest.starts_with("%:z") {
                    out.push_str(&format_offset_colon(dt.offset()));
                    i += 3;
                    continue;
                }
                let code = bytes[i + 1];
                let matched = match code {
                    b'%' => {
                        out.push('%');
                        true
                    }
                    b'Y' => {
                        out.push_str(&format!("{:04}", dt.year()));
                        true
                    }
                    b'y' => {
                        out.push_str(&format!("{:02}", dt.year().rem_euclid(100)));
                        true
                    }
                    b'm' => {
                        out.push_str(&format!("{:02}", dt.month()));
                        true
                    }
                    b'd' => {
                        out.push_str(&format!("{:02}", dt.day()));
                        true
                    }
                    b'H' => {
                        out.push_str(&format!("{:02}", dt.hour()));
                        true
                    }
                    b'I' => {
                        let (_, h12) = dt.hour12();
                        out.push_str(&format!("{h12:02}"));
                        true
                    }
                    b'M' => {
                        out.push_str(&format!("{:02}", dt.minute()));
                        true
                    }
                    b'S' => {
                        out.push_str(&format!("{:02}", dt.second()));
                        true
                    }
                    b'p' => {
                        let (is_pm, _) = dt.hour12();
                        out.push_str(if is_pm { "PM" } else { "AM" });
                        true
                    }
                    b'V' => {
                        out.push_str(&format!("{:02}", iso.week()));
                        true
                    }
                    b'G' => {
                        out.push_str(&format!("{:04}", iso.year()));
                        true
                    }
                    b'W' => {
                        out.push_str(&dt.format("%W").to_string());
                        true
                    }
                    b'U' => {
                        out.push_str(&dt.format("%U").to_string());
                        true
                    }
                    b'A' => {
                        out.push_str(WEEKDAY_FULL[weekday_idx]);
                        true
                    }
                    b'a' => {
                        out.push_str(WEEKDAY_SHORT[weekday_idx]);
                        true
                    }
                    b'B' => {
                        out.push_str(MONTH_FULL[month_idx]);
                        true
                    }
                    b'b' => {
                        out.push_str(MONTH_SHORT[month_idx]);
                        true
                    }
                    b'j' => {
                        out.push_str(&format!("{:03}", dt.ordinal()));
                        true
                    }
                    b'u' => {
                        out.push_str(&dt.weekday().number_from_monday().to_string());
                        true
                    }
                    b'z' => {
                        out.push_str(&format_offset_compact(dt.offset()));
                        true
                    }
                    b's' => {
                        out.push_str(&dt.timestamp().to_string());
                        true
                    }
                    _ => false,
                };
                if matched {
                    i += 2;
                    continue;
                }
                if warning.is_none() {
                    warning = Some(format!(
                        "Unknown strftime specifier `%{}` — kept literally",
                        char::from(code)
                    ));
                }
            }
            out.push('%');
            i += 1;
            continue;
        }

        // 3. Human-friendly Day.js / ISO tokens (longest match first, Day.js mode only)
        if !strftime_mode
            && let Some((advance, value)) = match_human_token(rest, dt, iso, month_idx, weekday_idx)
        {
            out.push_str(&value);
            i += advance;
            continue;
        }

        // 4. Plain literal character (UTF-8 safe)
        if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    FormattedDateTime {
        rendered: out,
        warning,
    }
}

/// Convenience helper formatting the current clock time in `tz` with `pattern`.
#[must_use]
pub fn format_now(pattern: &str, tz: TimeZoneMode) -> FormattedDateTime {
    let effective = if pattern.trim().is_empty() {
        DEFAULT_DATETIME_FORMAT
    } else {
        pattern
    };
    format_datetime(tz.now(), effective)
}

const MONTH_FULL: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const MONTH_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

const WEEKDAY_FULL: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

const WEEKDAY_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

fn format_offset_colon(offset: &FixedOffset) -> String {
    let secs = offset.local_minus_utc();
    let sign = if secs < 0 { '-' } else { '+' };
    let abs = secs.unsigned_abs();
    let hours = abs / 3600;
    let mins = (abs % 3600) / 60;
    format!("{sign}{hours:02}:{mins:02}")
}

fn format_offset_compact(offset: &FixedOffset) -> String {
    let secs = offset.local_minus_utc();
    let sign = if secs < 0 { '-' } else { '+' };
    let abs = secs.unsigned_abs();
    let hours = abs / 3600;
    let mins = (abs % 3600) / 60;
    format!("{sign}{hours:02}{mins:02}")
}

fn match_human_token(
    rest: &str,
    dt: DateTime<FixedOffset>,
    iso: chrono::IsoWeek,
    month_idx: usize,
    weekday_idx: usize,
) -> Option<(usize, String)> {
    let (is_pm, h12) = dt.hour12();
    let quarter = (dt.month0() / 3) + 1;

    // Ordered longest-first to guarantee unambiguous greedy matching.
    if rest.starts_with("YYYY") {
        Some((4, format!("{:04}", dt.year())))
    } else if rest.starts_with("GGGG") {
        Some((4, format!("{:04}", iso.year())))
    } else if rest.starts_with("MMMM") {
        Some((4, MONTH_FULL[month_idx].to_owned()))
    } else if rest.starts_with("dddd") {
        Some((4, WEEKDAY_FULL[weekday_idx].to_owned()))
    } else if rest.starts_with("MMM") {
        Some((3, MONTH_SHORT[month_idx].to_owned()))
    } else if rest.starts_with("ddd") {
        Some((3, WEEKDAY_SHORT[weekday_idx].to_owned()))
    } else if rest.starts_with("DDD") {
        Some((3, format!("{:03}", dt.ordinal())))
    } else if rest.starts_with("YY") {
        Some((2, format!("{:02}", dt.year().rem_euclid(100))))
    } else if rest.starts_with("GG") {
        Some((2, format!("{:02}", iso.year().rem_euclid(100))))
    } else if rest.starts_with("MM") {
        Some((2, format!("{:02}", dt.month())))
    } else if rest.starts_with("DD") {
        Some((2, format!("{:02}", dt.day())))
    } else if rest.starts_with("WW") {
        Some((2, format!("{:02}", iso.week())))
    } else if rest.starts_with("HH") {
        Some((2, format!("{:02}", dt.hour())))
    } else if rest.starts_with("hh") {
        Some((2, format!("{h12:02}")))
    } else if rest.starts_with("mm") {
        Some((2, format!("{:02}", dt.minute())))
    } else if rest.starts_with("ss") {
        Some((2, format!("{:02}", dt.second())))
    } else if rest.starts_with("ZZ") {
        Some((2, format_offset_compact(dt.offset())))
    } else if rest.starts_with('M') {
        Some((1, dt.month().to_string()))
    } else if rest.starts_with('D') {
        Some((1, dt.day().to_string()))
    } else if rest.starts_with('W') {
        Some((1, iso.week().to_string()))
    } else if rest.starts_with('E') {
        Some((1, dt.weekday().number_from_monday().to_string()))
    } else if rest.starts_with('Q') {
        Some((1, quarter.to_string()))
    } else if rest.starts_with('H') {
        Some((1, dt.hour().to_string()))
    } else if rest.starts_with('h') {
        Some((1, h12.to_string()))
    } else if rest.starts_with('A') {
        Some((1, if is_pm { "PM" } else { "AM" }.to_owned()))
    } else if rest.starts_with('a') {
        Some((1, if is_pm { "pm" } else { "am" }.to_owned()))
    } else if rest.starts_with('Z') {
        Some((1, format_offset_colon(dt.offset())))
    } else if rest.starts_with('X') {
        Some((1, dt.timestamp().to_string()))
    } else {
        None
    }
}

/// Reactive state bundle for the Insert Date & Time modal.
#[derive(Clone, Copy)]
pub(crate) struct DateTimeModalState {
    /// Editable custom format string currently previewed in the modal.
    pub pattern_input: Signal<String>,
    /// Optional label input when saving a new custom user preset.
    pub custom_label_input: Signal<String>,
    /// Selected timezone mode (`Local` vs `Utc`).
    pub tz_mode: Signal<TimeZoneMode>,
    /// Saved custom user presets persisted in `UserSettings`.
    pub custom_presets: Signal<Vec<SavedDateTimePreset>>,
    /// Persisted quick-insert default format pattern.
    pub default_format: Signal<String>,
    /// Whether `mini.animate` entrance transitions are enabled.
    pub mini_animate_enabled: Signal<bool>,
}

/// Renders the interactive **Insert Date, Time & Week Number** modal with live preview,
/// 14 curated built-in presets, user-saved custom presets, Local/UTC toggle, and a clickable
/// token cheatsheet showing live values right now.
#[allow(clippy::too_many_arguments)]
pub(crate) fn datetime_modal_view(
    state: DateTimeModalState,
    on_insert_text: impl Fn(String) + Copy + 'static,
    on_set_default: impl Fn(String, TimeZoneMode) + Copy + 'static,
    on_save_custom_preset: impl Fn(SavedDateTimePreset) + Copy + 'static,
    on_delete_custom_preset: impl Fn(usize) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let modal_mode = MotionMode::resolve(
        state.mini_animate_enabled.get_untracked(),
        false,
        reduce_motion(),
    );
    let modal_motion = modal_enter_motion(modal_mode);
    let pattern_sig = state.pattern_input;
    let label_sig = state.custom_label_input;
    let tz_sig = state.tz_mode;
    let custom_presets_sig = state.custom_presets;
    let default_fmt_sig = state.default_format;

    let insert_current = move || {
        let pat = pattern_sig.get_untracked();
        let tz = tz_sig.get_untracked();
        let res = format_now(&pat, tz);
        on_insert_text(res.rendered);
    };

    view()
        .absolute()
        .inset_0()
        .bg(hsla(0.0, 0.0, 0.0, 0.42))
        .items_center()
        .justify_center()
        .child(
            button()
                .accessibility_label("Dismiss Insert Date and Time Modal")
                .on_press(on_close)
                .absolute()
                .inset_0(),
        )
        .child(
            view()
                .bind_motion(&modal_motion)
                .test_id("datetime-insert-modal")
                .w(px(740.0))
                .h(px(620.0))
                .rounded(px(12.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                .overflow_hidden()
                // 1. Header
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px(px(14.0))
                        .py(px(10.0))
                        .bg(move || theme().sidebar)
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::Clock, 16.0))
                        .child(
                            text("Insert Date, Time & Week Number")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(pill_badge(move || {
                            let now = tz_sig.get().now();
                            format!("ISO Week {:02}", now.iso_week().week())
                        }))
                        .child(view().flex_1())
                        // Segmented Local / UTC Switch
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(tz_toggle_button(TimeZoneMode::Local, tz_sig))
                                .child(tz_toggle_button(TimeZoneMode::Utc, tz_sig)),
                        )
                        .child(close_action_button(
                            "Close",
                            "Close Insert Date & Time (Esc)",
                            on_close,
                        )),
                )
                // 2. Live Preview Banner + Custom Pattern Bar
                .child(
                    view()
                        .flex_col()
                        .gap_2()
                        .px(px(14.0))
                        .py(px(10.0))
                        .bg(move || theme().background)
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(
                                    view()
                                        .flex_col()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .child(
                                            text("LIVE PREVIEW")
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().muted_foreground),
                                        )
                                        .child(
                                            text(move || {
                                                let pat = pattern_sig.get();
                                                let tz = tz_sig.get();
                                                format_now(&pat, tz).rendered
                                            })
                                            .text_sm()
                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().foreground),
                                        ),
                                )
                                .child(action_button(
                                    "Insert Now",
                                    ButtonVariant::Primary,
                                    insert_current,
                                )),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    view().flex_1().child(search_input(
                                        "Custom format (e.g. YYYY-MM-DD ([W]WW) HH:mm or %Y-%m-%d W%V)...",
                                        pattern_sig,
                                        move |_| insert_current(),
                                    )),
                                )
                                .child(action_button(
                                    "Set as Default",
                                    ButtonVariant::Secondary,
                                    move || {
                                        let pat = pattern_sig.get_untracked();
                                        let tz = tz_sig.get_untracked();
                                        on_set_default(pat, tz);
                                    },
                                )),
                        )
                        .child(when(
                            move || {
                                let pat = pattern_sig.get();
                                let tz = tz_sig.get();
                                format_now(&pat, tz).warning.is_some()
                            },
                            move || {
                                text(move || {
                                    let pat = pattern_sig.get();
                                    let tz = tz_sig.get();
                                    format_now(&pat, tz).warning.unwrap_or_default()
                                })
                                .text_xs()
                                .text_color(move || theme().destructive)
                            },
                        )),
                )
                // 3. Scrollable Body: Presets + Saved Custom Presets + Interactive Token Cheatsheet
                .child(
                    scroll().smooth_wheel(true).flex_1().min_h(px(0.0)).child(
                        view()
                            .flex_col()
                            .gap_3()
                            .p(px(14.0))
                            .pr(px(18.0))
                            // 3a. Built-in Presets (Click to insert immediately; right-side button loads into customizer)
                            .child(
                                view()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                text("PRESETS — CLICK TO INSERT IMMEDIATELY")
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().muted_foreground),
                                            )
                                            .child(view().flex_1())
                                            .child(
                                                text(move || {
                                                    format!(
                                                        "Quick Default: {}",
                                                        default_fmt_sig.get()
                                                    )
                                                })
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child({
                                        let mut grid = view().flex_row().flex_wrap().gap(px(6.0));
                                        for preset in BUILTIN_PRESETS {
                                            let pat = preset.pattern;
                                            let is_selected = move || {
                                                pattern_sig.with(|cur| cur.trim() == pat)
                                            };
                                            grid = grid.child(
                                                view()
                                                    .w(px(338.0))
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .p(px(6.0))
                                                    .rounded(px(7.0))
                                                    .border_1()
                                                    .border_color(move || {
                                                        if is_selected() {
                                                            theme().primary
                                                        } else {
                                                            theme().border
                                                        }
                                                    })
                                                    .bg(move || theme().card)
                                                    .child(
                                                        button()
                                                            .accessibility_label(format!(
                                                                "Insert Preset: {}",
                                                                preset.label
                                                            ))
                                                            .cursor(Cursor::Pointer)
                                                            .on_press(move || {
                                                                pattern_sig.set(pat.to_owned());
                                                                let tz = tz_sig.get_untracked();
                                                                on_insert_text(
                                                                    format_now(pat, tz).rendered,
                                                                );
                                                            })
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .flex_col()
                                                            .items_start()
                                                            .px(px(4.0))
                                                            .py(px(2.0))
                                                            .rounded(px(5.0))
                                                            .hover(|s| s.bg(move || theme().accent))
                                                            .child(
                                                                view()
                                                                    .flex_row()
                                                                    .items_center()
                                                                    .gap_1()
                                                                    .child(
                                                                        text(preset.label)
                                                                            .text_xs()
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(move || {
                                                                                theme()
                                                                                    .popover_foreground
                                                                            }),
                                                                    )
                                                                    .child(pill_badge(
                                                                        preset.category,
                                                                    )),
                                                            )
                                                            .child(
                                                                text(move || {
                                                                    format_now(pat, tz_sig.get())
                                                                        .rendered
                                                                })
                                                                .text_xs()
                                                                .font_family(
                                                                    DEFAULT_CODE_FONT_STACK,
                                                                )
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                            ),
                                                    )
                                                    .child(
                                                        button()
                                                            .accessibility_label(format!(
                                                                "Customize Preset: {}",
                                                                preset.label
                                                            ))
                                                            .cursor(Cursor::Pointer)
                                                            .on_press(move || {
                                                                pattern_sig.set(pat.to_owned());
                                                            })
                                                            .px(px(6.0))
                                                            .py(px(4.0))
                                                            .rounded(px(5.0))
                                                            .bg(move || theme().secondary)
                                                            .hover(|s| s.bg(move || theme().accent))
                                                            .child(
                                                                text("Edit")
                                                                    .text_xs()
                                                                    .text_color(move || {
                                                                        theme()
                                                                            .secondary_foreground
                                                                    }),
                                                            ),
                                                    ),
                                            );
                                        }
                                        grid
                                    }),
                            )
                            // 3b. Saved Custom User Presets
                            .child(
                                view()
                                    .flex_col()
                                    .gap_2()
                                    .pt_2()
                                    .border_t_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        text("YOUR CUSTOM PRESETS (SAVED PERSISTENTLY)")
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(view().flex_1().child(search_input(
                                                "Preset name (e.g. Lab Log, Standup Header)...",
                                                label_sig,
                                                |_| {},
                                            )))
                                            .child(action_button(
                                                "Save Current Format",
                                                ButtonVariant::Secondary,
                                                move || {
                                                    let pat =
                                                        pattern_sig.get_untracked().trim().to_owned();
                                                    if pat.is_empty() {
                                                        return;
                                                    }
                                                    let raw_label =
                                                        label_sig.get_untracked().trim().to_owned();
                                                    let label = if raw_label.is_empty() {
                                                        pat.clone()
                                                    } else {
                                                        raw_label
                                                    };
                                                    on_save_custom_preset(SavedDateTimePreset {
                                                        label,
                                                        pattern: pat,
                                                    });
                                                    label_sig.set(String::new());
                                                },
                                            )),
                                    )
                                    .child(each(
                                        move || {
                                            custom_presets_sig.with(|list| {
                                                list.iter()
                                                    .cloned()
                                                    .enumerate()
                                                    .collect::<Vec<_>>()
                                            })
                                        },
                                        |(idx, item)| format!("{idx}:{}:{}", item.label, item.pattern),
                                        move |item_sig, _| {
                                            let (idx, item) = item_sig.get_untracked();
                                            let pat_for_insert = item.pattern.clone();
                                            let pat_for_preview = item.pattern.clone();
                                            let pat_for_edit = item.pattern.clone();
                                            let label_text = item.label;
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .px(px(8.0))
                                                .py(px(5.0))
                                                .rounded(px(6.0))
                                                .bg(move || theme().card)
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .child(
                                                    button()
                                                        .cursor(Cursor::Pointer)
                                                        .on_press(move || {
                                                            pattern_sig.set(pat_for_edit.clone());
                                                            let tz = tz_sig.get_untracked();
                                                            on_insert_text(
                                                                format_now(&pat_for_insert, tz)
                                                                    .rendered,
                                                            );
                                                        })
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            text(label_text)
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(move || {
                                                                    theme().popover_foreground
                                                                }),
                                                        )
                                                        .child(
                                                            text(move || {
                                                                format_now(
                                                                    &pat_for_preview,
                                                                    tz_sig.get(),
                                                                )
                                                                .rendered
                                                            })
                                                            .text_xs()
                                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                        ),
                                                )
                                                .child(
                                                    button()
                                                        .accessibility_label("Delete Custom Preset")
                                                        .cursor(Cursor::Pointer)
                                                        .on_press(move || {
                                                            on_delete_custom_preset(idx);
                                                        })
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(4.0))
                                                        .bg(move || theme().secondary)
                                                        .hover(|s| {
                                                            s.bg(move || theme().destructive)
                                                        })
                                                        .child(
                                                            text("Remove")
                                                                .text_xs()
                                                                .text_color(move || {
                                                                    theme().secondary_foreground
                                                                }),
                                                        ),
                                                )
                                        },
                                    )),
                            )
                            // 3c. Interactive Token Reference Cheatsheet (Click any token to append!)
                            .child(
                                view()
                                    .flex_col()
                                    .gap_2()
                                    .pt_2()
                                    .border_t_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        text("CUSTOMIZATION GUIDE — CLICK ANY TOKEN TO APPEND (ALSO SUPPORTS %Y, %m, %d, %V, %G, %H, %M, %S)")
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(
                                        text("Wrap fixed words in square brackets like [Week] WW or YYYY-MM-DD[T]HH:mm:ssZ so letters aren't expanded as tokens.")
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child({
                                        let mut chips =
                                            view().flex_row().flex_wrap().items_center().gap(px(5.0));
                                        for doc in TOKEN_REFERENCE {
                                            let tok = doc.token;
                                            let append_tok = if tok == "[text]" {
                                                "[Week ]"
                                            } else {
                                                tok
                                            };
                                            chips = chips.child(
                                                button()
                                                    .accessibility_label(format!(
                                                        "Append token {tok}: {}",
                                                        doc.description
                                                    ))
                                                    .cursor(Cursor::Pointer)
                                                    .on_press(move || {
                                                        pattern_sig.update(|s| {
                                                            s.push_str(append_tok);
                                                        });
                                                    })
                                                    .px(px(7.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .bg(move || theme().secondary)
                                                    .hover(|s| s.bg(move || theme().accent))
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .child(
                                                        text(tok)
                                                            .text_xs()
                                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(move || theme().primary),
                                                    )
                                                    .child(
                                                        text(move || {
                                                            if tok == "[text]" {
                                                                doc.description.to_owned()
                                                            } else {
                                                                let ex =
                                                                    format_now(tok, tz_sig.get())
                                                                        .rendered;
                                                                format!("{} ({ex})", doc.description)
                                                            }
                                                        })
                                                        .text_xs()
                                                        .text_color(move || {
                                                            theme().secondary_foreground
                                                        }),
                                                    ),
                                            );
                                        }
                                        chips
                                    }),
                            ),
                    ),
                )
                // 4. Footer
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px(px(14.0))
                        .py(px(8.0))
                        .bg(move || theme().sidebar)
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(
                            text("Shortcuts: Alt+Shift+D (Open Picker) · Ctrl+Shift+Alt+D (Quick Insert Default)")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(view().flex_1())
                        .child(action_button("Insert", ButtonVariant::Primary, insert_current)),
                ),
        )
}

fn tz_toggle_button(mode: TimeZoneMode, tz_sig: Signal<TimeZoneMode>) -> impl IntoElement {
    let is_sel = move || tz_sig.get() == mode;
    button()
        .accessibility_label(mode.label())
        .cursor(Cursor::Pointer)
        .selected(is_sel)
        .on_press(move || tz_sig.set(mode))
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(move || {
            if is_sel() {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || {
            if is_sel() {
                theme().primary
            } else {
                theme().secondary
            }
        })
        .hover(|s| s.bg(move || theme().accent))
        .child(
            text(mode.label())
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if is_sel() {
                        theme().primary_foreground
                    } else {
                        theme().secondary_foreground
                    }
                }),
        )
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn sample_dt(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        min: u32,
        sec: u32,
        offset_hours: i32,
    ) -> DateTime<FixedOffset> {
        let offset = FixedOffset::east_opt(offset_hours * 3600).expect("valid offset");
        offset
            .with_ymd_and_hms(year, month, day, hour, min, sec)
            .single()
            .expect("valid datetime")
    }

    #[test]
    fn formats_iso_date_time_week_number_and_brackets() {
        // 2026-12-10 is Thursday, ISO week 50 of 2026, day 344, Q4.
        let dt = sample_dt(2026, 12, 10, 20, 38, 13, -5);

        assert_eq!(format_datetime(dt, "YYYY-MM-DD").rendered, "2026-12-10");
        assert_eq!(
            format_datetime(dt, "YYYY-MM-DD ([W]WW) HH:mm").rendered,
            "2026-12-10 (W50) 20:38"
        );
        assert_eq!(format_datetime(dt, "GGGG-[W]WW-E").rendered, "2026-W50-4");
        assert_eq!(
            format_datetime(dt, "[Week] WW, GGGG · ddd, MMM DD").rendered,
            "Week 50, 2026 · Thu, Dec 10"
        );
        assert_eq!(
            format_datetime(dt, "dddd, MMMM DD, YYYY").rendered,
            "Thursday, December 10, 2026"
        );
        assert_eq!(
            format_datetime(dt, "MM/DD/YYYY hh:mm A").rendered,
            "12/10/2026 08:38 PM"
        );
        assert_eq!(
            format_datetime(dt, "YYYY-MM-DD[T]HH:mm:ssZ").rendered,
            "2026-12-10T20:38:13-05:00"
        );
        assert_eq!(
            format_datetime(dt, "[#datetime(year: ]YYYY[, month: ]M[, day: ]D[)]").rendered,
            "#datetime(year: 2026, month: 12, day: 10)"
        );
        assert_eq!(
            format_datetime(dt, "YYYY-[Q]Q · DDD").rendered,
            "2026-Q4 · 344"
        );
    }

    #[test]
    fn handles_iso_week_year_boundary_and_strftime_tokens() {
        // 2025-12-29 is Monday of ISO Week 01 of ISO week-year 2026!
        let boundary = sample_dt(2025, 12, 29, 0, 5, 9, 0);
        assert_eq!(
            format_datetime(boundary, "YYYY-MM-DD · GGGG-[W]WW-E").rendered,
            "2025-12-29 · 2026-W01-1"
        );
        assert_eq!(
            format_datetime(boundary, "%Y-%m-%d (%G-W%V) %I:%M %p %:z").rendered,
            "2025-12-29 (2026-W01) 12:05 AM +00:00"
        );
        assert_eq!(
            format_datetime(boundary, "[%Y-%m-%d %H:%M:%S] Date Week %V").rendered,
            "[2025-12-29 00:05:09] Date Week 01"
        );
    }

    #[test]
    fn malformed_patterns_never_panic_and_emit_helpful_warnings() {
        let dt = sample_dt(2026, 12, 10, 9, 0, 0, 0);
        let unclosed = format_datetime(dt, "YYYY-[Week");
        assert!(unclosed.warning.is_some());
        assert!(unclosed.rendered.starts_with("2026-"));

        let unknown_pct = format_datetime(dt, "%Y-%q");
        assert!(unknown_pct.warning.is_some());
        assert_eq!(unknown_pct.rendered, "2026-%q");
    }

    #[test]
    fn all_builtin_presets_render_cleanly_without_warnings() {
        let dt = sample_dt(2026, 12, 10, 20, 38, 13, -5);
        for preset in BUILTIN_PRESETS {
            let res = format_datetime(dt, preset.pattern);
            assert!(
                res.warning.is_none(),
                "preset `{}` emitted warning: {:?}",
                preset.id,
                res.warning
            );
            assert!(
                !res.rendered.trim().is_empty(),
                "preset `{}` rendered empty output",
                preset.id
            );
        }
    }
}
