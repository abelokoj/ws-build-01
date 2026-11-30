//! Typst author productivity tools:
//! - Curated 340-symbol categorized Typst catalog with fuzzy search & context-aware insertion
//! - Pure-Rust offline Detypify-style k-NN resampled stroke handwriting classifier
//! - Smart drag-and-drop & paste asset formatting (`#image`, `#include`, `#bibliography`, `#csv`, etc.)
//! - Typst outline, `<label>` / `@ref`, and BibTeX / Hayagriva citation indexers
//! - Speedscope flamegraph JSON profiler exporter (`tinymist.profileCurrentFile`)
//! - Typst Universe (`@preview`) and `@local` package spec parser & offline cache resolver

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Component, Path, PathBuf};

use ecclesia_net::{NetGate, NetGateError};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Number of equidistant resampled points per stroke used by the offline stroke classifier.
const RESAMPLE_POINTS: usize = 16;

/// Editing context controlling how Typst symbols and assets are formatted on insertion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InsertContext {
    /// Standard Typst markup mode (e.g. `#sym.arrow.r`).
    #[default]
    Markup,
    /// Typst math mode inside `$ ... $` (e.g. `arrow.r`).
    Math,
}

/// Logical grouping of entries in the built-in Typst symbol catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SymbolCategory {
    /// Lowercase Greek letters (`alpha`..`omega`).
    GreekLower,
    /// Uppercase Greek letters (`Gamma`..`Omega`).
    GreekUpper,
    /// Arrows and maps (`arrow.r`, `arrow.r.double`, `arrow.r.bar`, ...).
    Arrow,
    /// Binary and unary mathematical operators (`plus.minus`, `times`, `div`, ...).
    Operator,
    /// Order and equivalence relations (`lt.eq`, `approx`, `equiv`, ...).
    Relation,
    /// Logic connectives and quantifiers (`forall`, `exists`, `and`, `or`, `not`, ...).
    Logic,
    /// Set theory symbols (`in`, `subset.eq`, `union`, `sect`, `emptyset`, ...).
    Set,
    /// Calculus and analysis operators (`integral`, `sum`, `product`, `nabla`, `partial`, ...).
    Calculus,
    /// Delimiters and brackets (`angle.l`, `floor.l`, `ceil.l`, ...).
    Delimiter,
    /// Geometric shapes, angles, and perpendicularity (`angle`, `perp`, `parallel`, `triangle.t`, ...).
    Geometry,
    /// Diacritics and math accents (`hat`, `tilde`, `macron`, `breve`, ...).
    Accent,
    /// Miscellaneous technical, musical, and editorial symbols (`degree`, `dots.h`, `qed`, ...).
    Misc,
}

impl SymbolCategory {
    /// Human-readable category name used in search and UI filtering.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::GreekLower => "greek lowercase",
            Self::GreekUpper => "greek uppercase",
            Self::Arrow => "arrow",
            Self::Operator => "operator",
            Self::Relation => "relation",
            Self::Logic => "logic",
            Self::Set => "set",
            Self::Calculus => "calculus",
            Self::Delimiter => "delimiter",
            Self::Geometry => "geometry",
            Self::Accent => "accent",
            Self::Misc => "misc",
        }
    }

    /// Canonical Tinymist UI symbol picker category name matching [`SYMBOL_CATEGORIES`].
    #[must_use]
    pub const fn ui_category(&self) -> &'static str {
        match self {
            Self::GreekLower | Self::GreekUpper => "Greek",
            Self::Operator => "Operators",
            Self::Relation => "Relations",
            Self::Arrow => "Arrows",
            Self::Set | Self::Logic => "Sets & Logic",
            Self::Delimiter => "Delimiters",
            Self::Calculus => "Calculus",
            Self::Geometry => "Geometry",
            Self::Accent => "Accents",
            Self::Misc => "Misc",
        }
    }
}

/// Ordered list of the 10 VS Code Tinymist Math & Typst symbol picker categories.
pub const SYMBOL_CATEGORIES: [&str; 10] = [
    "Greek",
    "Operators",
    "Relations",
    "Arrows",
    "Sets & Logic",
    "Delimiters",
    "Calculus",
    "Geometry",
    "Accents",
    "Misc",
];

/// Alias for [`SymbolEntry`] representing one categorized Typst symbol.
pub type TypstSymbol = SymbolEntry;

/// One symbol entry in the built-in Typst symbol catalog.
#[derive(Debug, Clone, Copy)]
pub struct SymbolEntry {
    /// Canonical Typst `sym.*` identifier (without the leading `sym.`).
    pub typst_name: &'static str,
    /// Rendered Unicode glyph string.
    pub unicode: &'static str,
    /// Symbol category.
    pub category: SymbolCategory,
    /// Human-readable description for search and tooltips.
    pub description: &'static str,
    /// Reference strokes normalized into `[0.0, 1.0] x [0.0, 1.0]` for offline handwriting recognition.
    pub reference_strokes: &'static [&'static [(f32, f32)]],
}

/// Candidate returned by [`classify_handwritten_strokes`].
#[derive(Debug, Clone, Copy)]
pub struct SymbolMatch {
    /// Matched symbol entry from [`typst_symbol_catalog`].
    pub symbol: &'static SymbolEntry,
    /// Lower distance indicates a closer geometric stroke match.
    pub distance: f32,
    /// Normalized confidence score in `(0.0, 1.0]`.
    pub confidence: f32,
}

// ---------------------------------------------------------------------------
// Reference stroke templates (normalized in [0, 1] x [0, 1])
// ---------------------------------------------------------------------------

const ST_ALPHA: &[&[(f32, f32)]] = &[&[
    (0.95, 0.25),
    (0.65, 0.65),
    (0.30, 0.80),
    (0.08, 0.55),
    (0.25, 0.22),
    (0.60, 0.45),
    (0.95, 0.78),
]];
const ST_BETA: &[&[(f32, f32)]] = &[&[
    (0.20, 0.98),
    (0.25, 0.45),
    (0.32, 0.08),
    (0.75, 0.15),
    (0.72, 0.38),
    (0.32, 0.48),
    (0.82, 0.58),
    (0.78, 0.85),
    (0.25, 0.82),
]];
const ST_GAMMA: &[&[(f32, f32)]] = &[&[
    (0.10, 0.15),
    (0.45, 0.55),
    (0.55, 0.92),
    (0.42, 0.92),
    (0.50, 0.55),
    (0.90, 0.15),
]];
const ST_DELTA: &[&[(f32, f32)]] = &[&[
    (0.70, 0.10),
    (0.30, 0.15),
    (0.42, 0.42),
    (0.78, 0.62),
    (0.68, 0.92),
    (0.22, 0.88),
    (0.25, 0.52),
    (0.65, 0.45),
]];
const ST_EPSILON: &[&[(f32, f32)]] = &[&[
    (0.85, 0.18),
    (0.30, 0.20),
    (0.15, 0.45),
    (0.72, 0.50),
    (0.15, 0.55),
    (0.30, 0.85),
    (0.85, 0.82),
]];
const ST_ZETA: &[&[(f32, f32)]] = &[&[
    (0.20, 0.12),
    (0.82, 0.15),
    (0.22, 0.52),
    (0.32, 0.78),
    (0.78, 0.80),
    (0.62, 0.96),
]];
const ST_ETA: &[&[(f32, f32)]] = &[&[
    (0.18, 0.25),
    (0.18, 0.78),
    (0.22, 0.35),
    (0.68, 0.25),
    (0.78, 0.55),
    (0.72, 0.98),
]];
const ST_THETA: &[&[(f32, f32)]] = &[
    &[
        (0.50, 0.05),
        (0.15, 0.30),
        (0.15, 0.75),
        (0.50, 0.95),
        (0.85, 0.75),
        (0.85, 0.30),
        (0.50, 0.05),
    ],
    &[(0.15, 0.50), (0.85, 0.50)],
];
const ST_IOTA: &[&[(f32, f32)]] = &[&[(0.45, 0.15), (0.45, 0.78), (0.68, 0.88)]];
const ST_KAPPA: &[&[(f32, f32)]] = &[
    &[(0.20, 0.15), (0.20, 0.88)],
    &[(0.82, 0.20), (0.22, 0.52), (0.85, 0.88)],
];
const ST_LAMBDA: &[&[(f32, f32)]] = &[
    &[(0.22, 0.12), (0.50, 0.48), (0.82, 0.92)],
    &[(0.50, 0.48), (0.18, 0.92)],
];
const ST_MU: &[&[(f32, f32)]] = &[&[
    (0.15, 0.95),
    (0.22, 0.20),
    (0.25, 0.72),
    (0.55, 0.78),
    (0.75, 0.22),
    (0.82, 0.78),
    (0.95, 0.72),
]];
const ST_NU: &[&[(f32, f32)]] = &[&[(0.15, 0.20), (0.45, 0.88), (0.88, 0.18)]];
const ST_XI: &[&[(f32, f32)]] = &[&[
    (0.25, 0.10),
    (0.78, 0.15),
    (0.22, 0.42),
    (0.75, 0.48),
    (0.20, 0.78),
    (0.75, 0.82),
    (0.55, 0.98),
]];
const ST_PI: &[&[(f32, f32)]] = &[
    &[(0.10, 0.22), (0.92, 0.22)],
    &[(0.32, 0.22), (0.28, 0.88)],
    &[(0.68, 0.22), (0.72, 0.88)],
];
const ST_RHO: &[&[(f32, f32)]] = &[&[
    (0.22, 0.96),
    (0.24, 0.40),
    (0.50, 0.14),
    (0.82, 0.32),
    (0.76, 0.62),
    (0.24, 0.62),
]];
const ST_SIGMA_LOWER: &[&[(f32, f32)]] = &[&[
    (0.92, 0.25),
    (0.45, 0.25),
    (0.15, 0.48),
    (0.20, 0.82),
    (0.55, 0.86),
    (0.75, 0.58),
    (0.52, 0.28),
]];
const ST_TAU: &[&[(f32, f32)]] = &[&[(0.12, 0.22), (0.90, 0.22)], &[(0.52, 0.22), (0.48, 0.88)]];
const ST_UPSILON: &[&[(f32, f32)]] = &[&[
    (0.15, 0.22),
    (0.22, 0.78),
    (0.55, 0.88),
    (0.82, 0.68),
    (0.85, 0.22),
]];
const ST_PHI: &[&[(f32, f32)]] = &[
    &[
        (0.50, 0.20),
        (0.18, 0.42),
        (0.20, 0.72),
        (0.50, 0.82),
        (0.82, 0.70),
        (0.80, 0.40),
        (0.50, 0.20),
    ],
    &[(0.55, 0.05), (0.45, 0.96)],
];
const ST_CHI: &[&[(f32, f32)]] = &[&[(0.15, 0.18), (0.85, 0.88)], &[(0.85, 0.18), (0.15, 0.88)]];
const ST_PSI: &[&[(f32, f32)]] = &[
    &[(0.15, 0.22), (0.28, 0.68), (0.72, 0.68), (0.85, 0.22)],
    &[(0.50, 0.08), (0.50, 0.95)],
];
const ST_OMEGA_LOWER: &[&[(f32, f32)]] = &[&[
    (0.12, 0.25),
    (0.18, 0.80),
    (0.45, 0.75),
    (0.50, 0.45),
    (0.55, 0.75),
    (0.82, 0.80),
    (0.88, 0.25),
]];

const ST_GAMMA_UPPER: &[&[(f32, f32)]] = &[&[(0.20, 0.92), (0.20, 0.12), (0.85, 0.12)]];
const ST_DELTA_UPPER: &[&[(f32, f32)]] =
    &[&[(0.50, 0.10), (0.10, 0.90), (0.90, 0.90), (0.50, 0.10)]];
const ST_THETA_UPPER: &[&[(f32, f32)]] = &[
    &[
        (0.50, 0.08),
        (0.12, 0.50),
        (0.50, 0.92),
        (0.88, 0.50),
        (0.50, 0.08),
    ],
    &[(0.28, 0.50), (0.72, 0.50)],
];
const ST_LAMBDA_UPPER: &[&[(f32, f32)]] = &[&[(0.12, 0.92), (0.50, 0.10), (0.88, 0.92)]];
const ST_XI_UPPER: &[&[(f32, f32)]] = &[
    &[(0.15, 0.15), (0.85, 0.15)],
    &[(0.25, 0.50), (0.75, 0.50)],
    &[(0.15, 0.85), (0.85, 0.85)],
];
const ST_PI_UPPER: &[&[(f32, f32)]] = &[
    &[(0.10, 0.15), (0.90, 0.15)],
    &[(0.25, 0.15), (0.25, 0.90)],
    &[(0.75, 0.15), (0.75, 0.90)],
];
const ST_SIGMA_UPPER: &[&[(f32, f32)]] = &[&[
    (0.88, 0.12),
    (0.14, 0.12),
    (0.58, 0.50),
    (0.14, 0.88),
    (0.88, 0.88),
]];
const ST_PHI_UPPER: &[&[(f32, f32)]] = &[
    &[
        (0.50, 0.25),
        (0.15, 0.50),
        (0.50, 0.75),
        (0.85, 0.50),
        (0.50, 0.25),
    ],
    &[(0.50, 0.08), (0.50, 0.92)],
];
const ST_PSI_UPPER: &[&[(f32, f32)]] = &[
    &[(0.15, 0.18), (0.20, 0.58), (0.80, 0.58), (0.85, 0.18)],
    &[(0.50, 0.10), (0.50, 0.92)],
];
const ST_OMEGA_UPPER: &[&[(f32, f32)]] = &[&[
    (0.10, 0.88),
    (0.32, 0.88),
    (0.15, 0.45),
    (0.50, 0.10),
    (0.85, 0.45),
    (0.68, 0.88),
    (0.90, 0.88),
]];

const ST_ARROW_R: &[&[(f32, f32)]] = &[
    &[(0.05, 0.50), (0.92, 0.50)],
    &[(0.66, 0.22), (0.95, 0.50), (0.66, 0.78)],
];
const ST_ARROW_L: &[&[(f32, f32)]] = &[
    &[(0.95, 0.50), (0.08, 0.50)],
    &[(0.34, 0.22), (0.05, 0.50), (0.34, 0.78)],
];
const ST_ARROW_T: &[&[(f32, f32)]] = &[
    &[(0.50, 0.95), (0.50, 0.08)],
    &[(0.22, 0.34), (0.50, 0.05), (0.78, 0.34)],
];
const ST_ARROW_B: &[&[(f32, f32)]] = &[
    &[(0.50, 0.05), (0.50, 0.92)],
    &[(0.22, 0.66), (0.50, 0.95), (0.78, 0.66)],
];
const ST_ARROW_LR: &[&[(f32, f32)]] = &[
    &[(0.08, 0.50), (0.92, 0.50)],
    &[(0.28, 0.25), (0.05, 0.50), (0.28, 0.75)],
    &[(0.72, 0.25), (0.95, 0.50), (0.72, 0.75)],
];
const ST_ARROW_R_DOUBLE: &[&[(f32, f32)]] = &[
    &[(0.05, 0.38), (0.82, 0.38)],
    &[(0.05, 0.62), (0.82, 0.62)],
    &[(0.65, 0.20), (0.95, 0.50), (0.65, 0.80)],
];
const ST_ARROW_L_DOUBLE: &[&[(f32, f32)]] = &[
    &[(0.18, 0.38), (0.95, 0.38)],
    &[(0.18, 0.62), (0.95, 0.62)],
    &[(0.35, 0.20), (0.05, 0.50), (0.35, 0.80)],
];
const ST_ARROW_LR_DOUBLE: &[&[(f32, f32)]] = &[
    &[(0.18, 0.38), (0.82, 0.38)],
    &[(0.18, 0.62), (0.82, 0.62)],
    &[(0.32, 0.22), (0.05, 0.50), (0.32, 0.78)],
    &[(0.68, 0.22), (0.95, 0.50), (0.68, 0.78)],
];
const ST_ARROW_R_BAR: &[&[(f32, f32)]] = &[
    &[(0.10, 0.25), (0.10, 0.75)],
    &[(0.10, 0.50), (0.92, 0.50)],
    &[(0.68, 0.24), (0.95, 0.50), (0.68, 0.76)],
];
const ST_ARROW_TR: &[&[(f32, f32)]] = &[
    &[(0.12, 0.88), (0.88, 0.12)],
    &[(0.52, 0.12), (0.88, 0.12), (0.88, 0.48)],
];
const ST_ARROW_BR: &[&[(f32, f32)]] = &[
    &[(0.12, 0.12), (0.88, 0.88)],
    &[(0.52, 0.88), (0.88, 0.88), (0.88, 0.52)],
];
const ST_ARROW_R_HOOK: &[&[(f32, f32)]] = &[
    &[(0.28, 0.30), (0.08, 0.40), (0.20, 0.50), (0.92, 0.50)],
    &[(0.68, 0.24), (0.95, 0.50), (0.68, 0.76)],
];

const ST_PLUS_MINUS: &[&[(f32, f32)]] = &[
    &[(0.50, 0.10), (0.50, 0.62)],
    &[(0.18, 0.36), (0.82, 0.36)],
    &[(0.18, 0.82), (0.82, 0.82)],
];
const ST_MINUS_PLUS: &[&[(f32, f32)]] = &[
    &[(0.18, 0.18), (0.82, 0.18)],
    &[(0.50, 0.38), (0.50, 0.90)],
    &[(0.18, 0.64), (0.82, 0.64)],
];
const ST_TIMES: &[&[(f32, f32)]] = &[&[(0.18, 0.18), (0.82, 0.82)], &[(0.82, 0.18), (0.18, 0.82)]];
const ST_DIV: &[&[(f32, f32)]] = &[
    &[(0.48, 0.20), (0.52, 0.22)],
    &[(0.12, 0.50), (0.88, 0.50)],
    &[(0.48, 0.80), (0.52, 0.82)],
];
const ST_DOT_OP: &[&[(f32, f32)]] = &[&[(0.42, 0.45), (0.58, 0.45), (0.58, 0.55), (0.42, 0.55)]];
const ST_PLUS_CIRCLE: &[&[(f32, f32)]] = &[
    &[
        (0.50, 0.10),
        (0.10, 0.50),
        (0.50, 0.90),
        (0.90, 0.50),
        (0.50, 0.10),
    ],
    &[(0.50, 0.14), (0.50, 0.86)],
    &[(0.14, 0.50), (0.86, 0.50)],
];
const ST_TIMES_CIRCLE: &[&[(f32, f32)]] = &[
    &[
        (0.50, 0.10),
        (0.10, 0.50),
        (0.50, 0.90),
        (0.90, 0.50),
        (0.50, 0.10),
    ],
    &[(0.22, 0.22), (0.78, 0.78)],
    &[(0.78, 0.22), (0.22, 0.78)],
];
const ST_STAR_OP: &[&[(f32, f32)]] = &[
    &[(0.50, 0.12), (0.50, 0.88)],
    &[(0.18, 0.30), (0.82, 0.70)],
    &[(0.82, 0.30), (0.18, 0.70)],
];
const ST_COMPOSE: &[&[(f32, f32)]] = &[&[
    (0.50, 0.25),
    (0.25, 0.50),
    (0.50, 0.75),
    (0.75, 0.50),
    (0.50, 0.25),
]];

const ST_LT_EQ: &[&[(f32, f32)]] = &[
    &[(0.84, 0.14), (0.16, 0.44), (0.84, 0.70)],
    &[(0.16, 0.86), (0.84, 0.86)],
];
const ST_GT_EQ: &[&[(f32, f32)]] = &[
    &[(0.16, 0.14), (0.84, 0.44), (0.16, 0.70)],
    &[(0.16, 0.86), (0.84, 0.86)],
];
const ST_EQ_NOT: &[&[(f32, f32)]] = &[
    &[(0.12, 0.35), (0.88, 0.35)],
    &[(0.12, 0.65), (0.88, 0.65)],
    &[(0.75, 0.10), (0.25, 0.90)],
];
const ST_APPROX: &[&[(f32, f32)]] = &[
    &[(0.10, 0.38), (0.35, 0.22), (0.65, 0.44), (0.90, 0.28)],
    &[(0.10, 0.72), (0.35, 0.56), (0.65, 0.78), (0.90, 0.62)],
];
const ST_EQUIV: &[&[(f32, f32)]] = &[
    &[(0.12, 0.24), (0.88, 0.24)],
    &[(0.12, 0.50), (0.88, 0.50)],
    &[(0.12, 0.76), (0.88, 0.76)],
];
const ST_TILDE_OP: &[&[(f32, f32)]] = &[&[(0.08, 0.58), (0.35, 0.35), (0.65, 0.65), (0.92, 0.42)]];
const ST_TILDE_EQ: &[&[(f32, f32)]] = &[
    &[(0.10, 0.36), (0.35, 0.18), (0.65, 0.42), (0.90, 0.24)],
    &[(0.10, 0.62), (0.90, 0.62)],
    &[(0.10, 0.82), (0.90, 0.82)],
];
const ST_PROP: &[&[(f32, f32)]] = &[&[
    (0.92, 0.25),
    (0.55, 0.68),
    (0.22, 0.78),
    (0.08, 0.50),
    (0.22, 0.22),
    (0.55, 0.32),
    (0.92, 0.75),
]];
const ST_PREC: &[&[(f32, f32)]] = &[&[
    (0.84, 0.15),
    (0.45, 0.42),
    (0.16, 0.50),
    (0.45, 0.58),
    (0.84, 0.85),
]];
const ST_SUCC: &[&[(f32, f32)]] = &[&[
    (0.16, 0.15),
    (0.55, 0.42),
    (0.84, 0.50),
    (0.55, 0.58),
    (0.16, 0.85),
]];

const ST_FORALL: &[&[(f32, f32)]] = &[
    &[(0.12, 0.10), (0.50, 0.92), (0.88, 0.10)],
    &[(0.24, 0.42), (0.76, 0.42)],
];
const ST_EXISTS: &[&[(f32, f32)]] = &[
    &[(0.18, 0.14), (0.82, 0.14), (0.82, 0.86), (0.18, 0.86)],
    &[(0.24, 0.50), (0.82, 0.50)],
];
const ST_AND: &[&[(f32, f32)]] = &[&[(0.14, 0.86), (0.50, 0.14), (0.86, 0.86)]];
const ST_OR: &[&[(f32, f32)]] = &[&[(0.14, 0.14), (0.50, 0.86), (0.86, 0.14)]];
const ST_NOT: &[&[(f32, f32)]] = &[&[(0.12, 0.35), (0.86, 0.35), (0.86, 0.75)]];
const ST_TACK_R: &[&[(f32, f32)]] = &[&[(0.22, 0.12), (0.22, 0.88)], &[(0.22, 0.50), (0.86, 0.50)]];
const ST_MODELS: &[&[(f32, f32)]] = &[
    &[(0.20, 0.12), (0.20, 0.88)],
    &[(0.20, 0.38), (0.86, 0.38)],
    &[(0.20, 0.62), (0.86, 0.62)],
];
const ST_BOT: &[&[(f32, f32)]] = &[&[(0.50, 0.12), (0.50, 0.85)], &[(0.12, 0.85), (0.88, 0.85)]];
const ST_TOP: &[&[(f32, f32)]] = &[&[(0.12, 0.15), (0.88, 0.15)], &[(0.50, 0.15), (0.50, 0.88)]];

const ST_IN: &[&[(f32, f32)]] = &[
    &[
        (0.84, 0.18),
        (0.30, 0.22),
        (0.14, 0.50),
        (0.30, 0.78),
        (0.84, 0.82),
    ],
    &[(0.16, 0.50), (0.82, 0.50)],
];
const ST_IN_NOT: &[&[(f32, f32)]] = &[
    &[
        (0.84, 0.18),
        (0.30, 0.22),
        (0.14, 0.50),
        (0.30, 0.78),
        (0.84, 0.82),
    ],
    &[(0.16, 0.50), (0.82, 0.50)],
    &[(0.74, 0.08), (0.26, 0.92)],
];
const ST_SUBSET: &[&[(f32, f32)]] = &[&[
    (0.84, 0.20),
    (0.32, 0.22),
    (0.14, 0.50),
    (0.32, 0.78),
    (0.84, 0.80),
]];
const ST_SUBSET_EQ: &[&[(f32, f32)]] = &[
    &[
        (0.84, 0.14),
        (0.30, 0.18),
        (0.14, 0.42),
        (0.30, 0.66),
        (0.84, 0.68),
    ],
    &[(0.16, 0.86), (0.84, 0.86)],
];
const ST_SUPSET: &[&[(f32, f32)]] = &[&[
    (0.16, 0.20),
    (0.68, 0.22),
    (0.86, 0.50),
    (0.68, 0.78),
    (0.16, 0.80),
]];
const ST_UNION: &[&[(f32, f32)]] = &[&[
    (0.16, 0.14),
    (0.18, 0.72),
    (0.50, 0.88),
    (0.82, 0.72),
    (0.84, 0.14),
]];
const ST_SECT: &[&[(f32, f32)]] = &[&[
    (0.16, 0.86),
    (0.18, 0.28),
    (0.50, 0.12),
    (0.82, 0.28),
    (0.84, 0.86),
]];
const ST_EMPTYSET: &[&[(f32, f32)]] = &[
    &[
        (0.50, 0.14),
        (0.14, 0.50),
        (0.50, 0.86),
        (0.86, 0.50),
        (0.50, 0.14),
    ],
    &[(0.82, 0.10), (0.18, 0.90)],
];

const ST_INTEGRAL: &[&[(f32, f32)]] = &[&[
    (0.76, 0.08),
    (0.58, 0.06),
    (0.50, 0.28),
    (0.50, 0.72),
    (0.42, 0.94),
    (0.24, 0.92),
]];
const ST_INTEGRAL_CONT: &[&[(f32, f32)]] = &[
    &[
        (0.76, 0.08),
        (0.58, 0.06),
        (0.50, 0.28),
        (0.50, 0.72),
        (0.42, 0.94),
        (0.24, 0.92),
    ],
    &[
        (0.50, 0.34),
        (0.32, 0.50),
        (0.50, 0.66),
        (0.68, 0.50),
        (0.50, 0.34),
    ],
];
const ST_SUM: &[&[(f32, f32)]] = &[&[
    (0.86, 0.14),
    (0.16, 0.14),
    (0.56, 0.50),
    (0.16, 0.86),
    (0.86, 0.86),
]];
const ST_PRODUCT: &[&[(f32, f32)]] = &[
    &[(0.12, 0.16), (0.88, 0.16)],
    &[(0.28, 0.16), (0.28, 0.88)],
    &[(0.72, 0.16), (0.72, 0.88)],
];
const ST_PARTIAL: &[&[(f32, f32)]] = &[&[
    (0.28, 0.16),
    (0.62, 0.10),
    (0.80, 0.38),
    (0.74, 0.78),
    (0.42, 0.90),
    (0.18, 0.72),
    (0.28, 0.46),
    (0.74, 0.48),
]];
const ST_NABLA: &[&[(f32, f32)]] = &[&[(0.10, 0.14), (0.90, 0.14), (0.50, 0.90), (0.10, 0.14)]];
const ST_INFINITY: &[&[(f32, f32)]] = &[&[
    (0.50, 0.50),
    (0.76, 0.22),
    (0.94, 0.50),
    (0.76, 0.78),
    (0.50, 0.50),
    (0.24, 0.22),
    (0.06, 0.50),
    (0.24, 0.78),
    (0.50, 0.50),
]];
const ST_SQRT: &[&[(f32, f32)]] = &[&[(0.06, 0.58), (0.22, 0.88), (0.46, 0.14), (0.94, 0.14)]];

const ST_ANGLE_L: &[&[(f32, f32)]] = &[&[(0.76, 0.10), (0.24, 0.50), (0.76, 0.90)]];
const ST_ANGLE_R: &[&[(f32, f32)]] = &[&[(0.24, 0.10), (0.76, 0.50), (0.24, 0.90)]];
const ST_FLOOR_L: &[&[(f32, f32)]] = &[&[(0.34, 0.10), (0.34, 0.90), (0.76, 0.90)]];
const ST_CEIL_L: &[&[(f32, f32)]] = &[&[(0.76, 0.10), (0.34, 0.10), (0.34, 0.90)]];

const ST_DEGREE: &[&[(f32, f32)]] = &[&[
    (0.50, 0.14),
    (0.28, 0.34),
    (0.50, 0.54),
    (0.72, 0.34),
    (0.50, 0.14),
]];
const ST_ANGLE: &[&[(f32, f32)]] = &[&[(0.82, 0.18), (0.14, 0.84), (0.88, 0.84)]];
const ST_PERP: &[&[(f32, f32)]] = &[&[(0.50, 0.14), (0.50, 0.84)], &[(0.14, 0.84), (0.86, 0.84)]];
const ST_PARALLEL: &[&[(f32, f32)]] =
    &[&[(0.34, 0.10), (0.34, 0.90)], &[(0.66, 0.10), (0.66, 0.90)]];
const ST_DOTS_H: &[&[(f32, f32)]] = &[
    &[(0.14, 0.50), (0.18, 0.50)],
    &[(0.48, 0.50), (0.52, 0.50)],
    &[(0.82, 0.50), (0.86, 0.50)],
];
const ST_DOTS_V: &[&[(f32, f32)]] = &[
    &[(0.50, 0.14), (0.50, 0.18)],
    &[(0.50, 0.48), (0.50, 0.52)],
    &[(0.50, 0.82), (0.50, 0.86)],
];
const ST_THEREFORE: &[&[(f32, f32)]] = &[
    &[(0.50, 0.22), (0.52, 0.24)],
    &[(0.22, 0.76), (0.24, 0.78)],
    &[(0.76, 0.76), (0.78, 0.78)],
];
const ST_BECAUSE: &[&[(f32, f32)]] = &[
    &[(0.22, 0.22), (0.24, 0.24)],
    &[(0.76, 0.22), (0.78, 0.24)],
    &[(0.50, 0.76), (0.52, 0.78)],
];
const ST_QED: &[&[(f32, f32)]] = &[&[
    (0.18, 0.18),
    (0.82, 0.18),
    (0.82, 0.82),
    (0.18, 0.82),
    (0.18, 0.18),
]];
const ST_PLANCK: &[&[(f32, f32)]] = &[
    &[
        (0.26, 0.10),
        (0.26, 0.90),
        (0.30, 0.54),
        (0.72, 0.48),
        (0.76, 0.90),
    ],
    &[(0.14, 0.26), (0.64, 0.16)],
];

const fn sym(
    typst_name: &'static str,
    unicode: &'static str,
    category: SymbolCategory,
    description: &'static str,
) -> SymbolEntry {
    SymbolEntry {
        typst_name,
        unicode,
        category,
        description,
        reference_strokes: &[],
    }
}

/// Curated catalog of 340 Typst standard-library symbols (`sym.*`) across all 10 Tinymist categories.
const SYMBOL_CATALOG: &[SymbolEntry] = &[
    // Greek Lowercase (23)
    SymbolEntry {
        typst_name: "alpha",
        unicode: "α",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter alpha",
        reference_strokes: ST_ALPHA,
    },
    SymbolEntry {
        typst_name: "beta",
        unicode: "β",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter beta",
        reference_strokes: ST_BETA,
    },
    SymbolEntry {
        typst_name: "gamma",
        unicode: "γ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter gamma",
        reference_strokes: ST_GAMMA,
    },
    SymbolEntry {
        typst_name: "delta",
        unicode: "δ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter delta",
        reference_strokes: ST_DELTA,
    },
    SymbolEntry {
        typst_name: "epsilon",
        unicode: "ϵ",
        category: SymbolCategory::GreekLower,
        description: "Greek lunate epsilon",
        reference_strokes: ST_EPSILON,
    },
    SymbolEntry {
        typst_name: "zeta",
        unicode: "ζ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter zeta",
        reference_strokes: ST_ZETA,
    },
    SymbolEntry {
        typst_name: "eta",
        unicode: "η",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter eta",
        reference_strokes: ST_ETA,
    },
    SymbolEntry {
        typst_name: "theta",
        unicode: "θ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter theta",
        reference_strokes: ST_THETA,
    },
    SymbolEntry {
        typst_name: "iota",
        unicode: "ι",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter iota",
        reference_strokes: ST_IOTA,
    },
    SymbolEntry {
        typst_name: "kappa",
        unicode: "κ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter kappa",
        reference_strokes: ST_KAPPA,
    },
    SymbolEntry {
        typst_name: "lambda",
        unicode: "λ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter lambda",
        reference_strokes: ST_LAMBDA,
    },
    SymbolEntry {
        typst_name: "mu",
        unicode: "μ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter mu",
        reference_strokes: ST_MU,
    },
    SymbolEntry {
        typst_name: "nu",
        unicode: "ν",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter nu",
        reference_strokes: ST_NU,
    },
    SymbolEntry {
        typst_name: "xi",
        unicode: "ξ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter xi",
        reference_strokes: ST_XI,
    },
    SymbolEntry {
        typst_name: "pi",
        unicode: "π",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter pi",
        reference_strokes: ST_PI,
    },
    SymbolEntry {
        typst_name: "rho",
        unicode: "ρ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter rho",
        reference_strokes: ST_RHO,
    },
    SymbolEntry {
        typst_name: "sigma",
        unicode: "σ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter sigma",
        reference_strokes: ST_SIGMA_LOWER,
    },
    SymbolEntry {
        typst_name: "tau",
        unicode: "τ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter tau",
        reference_strokes: ST_TAU,
    },
    SymbolEntry {
        typst_name: "upsilon",
        unicode: "υ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter upsilon",
        reference_strokes: ST_UPSILON,
    },
    SymbolEntry {
        typst_name: "phi",
        unicode: "ϕ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter phi",
        reference_strokes: ST_PHI,
    },
    SymbolEntry {
        typst_name: "chi",
        unicode: "χ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter chi",
        reference_strokes: ST_CHI,
    },
    SymbolEntry {
        typst_name: "psi",
        unicode: "ψ",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter psi",
        reference_strokes: ST_PSI,
    },
    SymbolEntry {
        typst_name: "omega",
        unicode: "ω",
        category: SymbolCategory::GreekLower,
        description: "Greek small letter omega",
        reference_strokes: ST_OMEGA_LOWER,
    },
    // Greek Uppercase (10)
    SymbolEntry {
        typst_name: "Gamma",
        unicode: "Γ",
        category: SymbolCategory::GreekUpper,
        description: "Greek capital letter Gamma",
        reference_strokes: ST_GAMMA_UPPER,
    },
    SymbolEntry {
        typst_name: "Delta",
        unicode: "Δ",
        category: SymbolCategory::GreekUpper,
        description: "Greek capital letter Delta",
        reference_strokes: ST_DELTA_UPPER,
    },
    SymbolEntry {
        typst_name: "Theta",
        unicode: "Θ",
        category: SymbolCategory::GreekUpper,
        description: "Greek capital letter Theta",
        reference_strokes: ST_THETA_UPPER,
    },
    SymbolEntry {
        typst_name: "Lambda",
        unicode: "Λ",
        category: SymbolCategory::GreekUpper,
        description: "Greek capital letter Lambda",
        reference_strokes: ST_LAMBDA_UPPER,
    },
    SymbolEntry {
        typst_name: "Xi",
        unicode: "Ξ",
        category: SymbolCategory::GreekUpper,
        description: "Greek capital letter Xi",
        reference_strokes: ST_XI_UPPER,
    },
    SymbolEntry {
        typst_name: "Pi",
        unicode: "Π",
        category: SymbolCategory::GreekUpper,
        description: "Greek capital letter Pi",
        reference_strokes: ST_PI_UPPER,
    },
    SymbolEntry {
        typst_name: "Sigma",
        unicode: "Σ",
        category: SymbolCategory::GreekUpper,
        description: "Greek capital letter Sigma",
        reference_strokes: ST_SIGMA_UPPER,
    },
    SymbolEntry {
        typst_name: "Phi",
        unicode: "Φ",
        category: SymbolCategory::GreekUpper,
        description: "Greek capital letter Phi",
        reference_strokes: ST_PHI_UPPER,
    },
    SymbolEntry {
        typst_name: "Psi",
        unicode: "Ψ",
        category: SymbolCategory::GreekUpper,
        description: "Greek capital letter Psi",
        reference_strokes: ST_PSI_UPPER,
    },
    SymbolEntry {
        typst_name: "Omega",
        unicode: "Ω",
        category: SymbolCategory::GreekUpper,
        description: "Greek capital letter Omega",
        reference_strokes: ST_OMEGA_UPPER,
    },
    // Arrows (12)
    SymbolEntry {
        typst_name: "arrow.r",
        unicode: "→",
        category: SymbolCategory::Arrow,
        description: "Rightwards arrow",
        reference_strokes: ST_ARROW_R,
    },
    SymbolEntry {
        typst_name: "arrow.l",
        unicode: "←",
        category: SymbolCategory::Arrow,
        description: "Leftwards arrow",
        reference_strokes: ST_ARROW_L,
    },
    SymbolEntry {
        typst_name: "arrow.t",
        unicode: "↑",
        category: SymbolCategory::Arrow,
        description: "Upwards arrow",
        reference_strokes: ST_ARROW_T,
    },
    SymbolEntry {
        typst_name: "arrow.b",
        unicode: "↓",
        category: SymbolCategory::Arrow,
        description: "Downwards arrow",
        reference_strokes: ST_ARROW_B,
    },
    SymbolEntry {
        typst_name: "arrow.l.r",
        unicode: "↔",
        category: SymbolCategory::Arrow,
        description: "Left right arrow",
        reference_strokes: ST_ARROW_LR,
    },
    SymbolEntry {
        typst_name: "arrow.r.double",
        unicode: "⇒",
        category: SymbolCategory::Arrow,
        description: "Rightwards double arrow implies",
        reference_strokes: ST_ARROW_R_DOUBLE,
    },
    SymbolEntry {
        typst_name: "arrow.l.double",
        unicode: "⇐",
        category: SymbolCategory::Arrow,
        description: "Leftwards double arrow",
        reference_strokes: ST_ARROW_L_DOUBLE,
    },
    SymbolEntry {
        typst_name: "arrow.l.r.double",
        unicode: "⇔",
        category: SymbolCategory::Arrow,
        description: "Left right double arrow iff",
        reference_strokes: ST_ARROW_LR_DOUBLE,
    },
    SymbolEntry {
        typst_name: "arrow.r.bar",
        unicode: "↦",
        category: SymbolCategory::Arrow,
        description: "Rightwards arrow from bar mapsto",
        reference_strokes: ST_ARROW_R_BAR,
    },
    SymbolEntry {
        typst_name: "arrow.tr",
        unicode: "↗",
        category: SymbolCategory::Arrow,
        description: "North east arrow",
        reference_strokes: ST_ARROW_TR,
    },
    SymbolEntry {
        typst_name: "arrow.br",
        unicode: "↘",
        category: SymbolCategory::Arrow,
        description: "South east arrow",
        reference_strokes: ST_ARROW_BR,
    },
    SymbolEntry {
        typst_name: "arrow.r.hook",
        unicode: "↪",
        category: SymbolCategory::Arrow,
        description: "Rightwards arrow with hook",
        reference_strokes: ST_ARROW_R_HOOK,
    },
    // Operators (9)
    SymbolEntry {
        typst_name: "plus.minus",
        unicode: "±",
        category: SymbolCategory::Operator,
        description: "Plus-minus sign",
        reference_strokes: ST_PLUS_MINUS,
    },
    SymbolEntry {
        typst_name: "minus.plus",
        unicode: "∓",
        category: SymbolCategory::Operator,
        description: "Minus-plus sign",
        reference_strokes: ST_MINUS_PLUS,
    },
    SymbolEntry {
        typst_name: "times",
        unicode: "×",
        category: SymbolCategory::Operator,
        description: "Multiplication cross sign",
        reference_strokes: ST_TIMES,
    },
    SymbolEntry {
        typst_name: "div",
        unicode: "÷",
        category: SymbolCategory::Operator,
        description: "Division sign",
        reference_strokes: ST_DIV,
    },
    SymbolEntry {
        typst_name: "dot.op",
        unicode: "⋅",
        category: SymbolCategory::Operator,
        description: "Dot multiplication operator",
        reference_strokes: ST_DOT_OP,
    },
    SymbolEntry {
        typst_name: "plus.circle",
        unicode: "⊕",
        category: SymbolCategory::Operator,
        description: "Circled plus direct sum",
        reference_strokes: ST_PLUS_CIRCLE,
    },
    SymbolEntry {
        typst_name: "times.circle",
        unicode: "⊗",
        category: SymbolCategory::Operator,
        description: "Circled times tensor product",
        reference_strokes: ST_TIMES_CIRCLE,
    },
    SymbolEntry {
        typst_name: "star.op",
        unicode: "⋆",
        category: SymbolCategory::Operator,
        description: "Star operator",
        reference_strokes: ST_STAR_OP,
    },
    SymbolEntry {
        typst_name: "compose",
        unicode: "∘",
        category: SymbolCategory::Operator,
        description: "Function composition ring operator",
        reference_strokes: ST_COMPOSE,
    },
    // Relations (10)
    SymbolEntry {
        typst_name: "lt.eq",
        unicode: "≤",
        category: SymbolCategory::Relation,
        description: "Less-than or equal to",
        reference_strokes: ST_LT_EQ,
    },
    SymbolEntry {
        typst_name: "gt.eq",
        unicode: "≥",
        category: SymbolCategory::Relation,
        description: "Greater-than or equal to",
        reference_strokes: ST_GT_EQ,
    },
    SymbolEntry {
        typst_name: "eq.not",
        unicode: "≠",
        category: SymbolCategory::Relation,
        description: "Not equal to",
        reference_strokes: ST_EQ_NOT,
    },
    SymbolEntry {
        typst_name: "approx",
        unicode: "≈",
        category: SymbolCategory::Relation,
        description: "Almost equal to approximately",
        reference_strokes: ST_APPROX,
    },
    SymbolEntry {
        typst_name: "equiv",
        unicode: "≡",
        category: SymbolCategory::Relation,
        description: "Identical to equivalent",
        reference_strokes: ST_EQUIV,
    },
    SymbolEntry {
        typst_name: "tilde.op",
        unicode: "∼",
        category: SymbolCategory::Relation,
        description: "Tilde similarity operator",
        reference_strokes: ST_TILDE_OP,
    },
    SymbolEntry {
        typst_name: "tilde.equiv",
        unicode: "≅",
        category: SymbolCategory::Relation,
        description: "Approximately equal congruent",
        reference_strokes: ST_TILDE_EQ,
    },
    SymbolEntry {
        typst_name: "prop",
        unicode: "∝",
        category: SymbolCategory::Relation,
        description: "Proportional to",
        reference_strokes: ST_PROP,
    },
    SymbolEntry {
        typst_name: "prec",
        unicode: "≺",
        category: SymbolCategory::Relation,
        description: "Precedes",
        reference_strokes: ST_PREC,
    },
    SymbolEntry {
        typst_name: "succ",
        unicode: "≻",
        category: SymbolCategory::Relation,
        description: "Succeeds",
        reference_strokes: ST_SUCC,
    },
    // Logic (9)
    SymbolEntry {
        typst_name: "forall",
        unicode: "∀",
        category: SymbolCategory::Logic,
        description: "For all universal quantifier",
        reference_strokes: ST_FORALL,
    },
    SymbolEntry {
        typst_name: "exists",
        unicode: "∃",
        category: SymbolCategory::Logic,
        description: "There exists existential quantifier",
        reference_strokes: ST_EXISTS,
    },
    SymbolEntry {
        typst_name: "and",
        unicode: "∧",
        category: SymbolCategory::Logic,
        description: "Logical and conjunction",
        reference_strokes: ST_AND,
    },
    SymbolEntry {
        typst_name: "or",
        unicode: "∨",
        category: SymbolCategory::Logic,
        description: "Logical or disjunction",
        reference_strokes: ST_OR,
    },
    SymbolEntry {
        typst_name: "not",
        unicode: "¬",
        category: SymbolCategory::Logic,
        description: "Logical not negation",
        reference_strokes: ST_NOT,
    },
    SymbolEntry {
        typst_name: "tack.r",
        unicode: "⊢",
        category: SymbolCategory::Logic,
        description: "Right tack proves turnstile",
        reference_strokes: ST_TACK_R,
    },
    SymbolEntry {
        typst_name: "models",
        unicode: "⊨",
        category: SymbolCategory::Logic,
        description: "Models semantic entailment",
        reference_strokes: ST_MODELS,
    },
    SymbolEntry {
        typst_name: "bot",
        unicode: "⊥",
        category: SymbolCategory::Logic,
        description: "Bottom falsum contradiction",
        reference_strokes: ST_BOT,
    },
    SymbolEntry {
        typst_name: "top",
        unicode: "⊤",
        category: SymbolCategory::Logic,
        description: "Top verum tautology",
        reference_strokes: ST_TOP,
    },
    // Sets (8)
    SymbolEntry {
        typst_name: "in",
        unicode: "∈",
        category: SymbolCategory::Set,
        description: "Element of set membership",
        reference_strokes: ST_IN,
    },
    SymbolEntry {
        typst_name: "in.not",
        unicode: "∉",
        category: SymbolCategory::Set,
        description: "Not an element of",
        reference_strokes: ST_IN_NOT,
    },
    SymbolEntry {
        typst_name: "subset",
        unicode: "⊂",
        category: SymbolCategory::Set,
        description: "Strict subset of",
        reference_strokes: ST_SUBSET,
    },
    SymbolEntry {
        typst_name: "subset.eq",
        unicode: "⊆",
        category: SymbolCategory::Set,
        description: "Subset of or equal to",
        reference_strokes: ST_SUBSET_EQ,
    },
    SymbolEntry {
        typst_name: "supset",
        unicode: "⊃",
        category: SymbolCategory::Set,
        description: "Superset of",
        reference_strokes: ST_SUPSET,
    },
    SymbolEntry {
        typst_name: "union",
        unicode: "∪",
        category: SymbolCategory::Set,
        description: "Set union cup",
        reference_strokes: ST_UNION,
    },
    SymbolEntry {
        typst_name: "sect",
        unicode: "∩",
        category: SymbolCategory::Set,
        description: "Set intersection cap",
        reference_strokes: ST_SECT,
    },
    SymbolEntry {
        typst_name: "emptyset",
        unicode: "∅",
        category: SymbolCategory::Set,
        description: "Empty set",
        reference_strokes: ST_EMPTYSET,
    },
    // Calculus (8)
    SymbolEntry {
        typst_name: "integral",
        unicode: "∫",
        category: SymbolCategory::Calculus,
        description: "Integral",
        reference_strokes: ST_INTEGRAL,
    },
    SymbolEntry {
        typst_name: "integral.cont",
        unicode: "∮",
        category: SymbolCategory::Calculus,
        description: "Contour integral",
        reference_strokes: ST_INTEGRAL_CONT,
    },
    SymbolEntry {
        typst_name: "sum",
        unicode: "∑",
        category: SymbolCategory::Calculus,
        description: "N-ary summation",
        reference_strokes: ST_SUM,
    },
    SymbolEntry {
        typst_name: "product",
        unicode: "∏",
        category: SymbolCategory::Calculus,
        description: "N-ary product",
        reference_strokes: ST_PRODUCT,
    },
    SymbolEntry {
        typst_name: "partial",
        unicode: "∂",
        category: SymbolCategory::Calculus,
        description: "Partial differential",
        reference_strokes: ST_PARTIAL,
    },
    SymbolEntry {
        typst_name: "nabla",
        unicode: "∇",
        category: SymbolCategory::Calculus,
        description: "Nabla gradient del operator",
        reference_strokes: ST_NABLA,
    },
    SymbolEntry {
        typst_name: "infinity",
        unicode: "∞",
        category: SymbolCategory::Calculus,
        description: "Infinity",
        reference_strokes: ST_INFINITY,
    },
    SymbolEntry {
        typst_name: "sqrt",
        unicode: "√",
        category: SymbolCategory::Calculus,
        description: "Square root radical",
        reference_strokes: ST_SQRT,
    },
    // Delimiters (4)
    SymbolEntry {
        typst_name: "angle.l",
        unicode: "⟨",
        category: SymbolCategory::Delimiter,
        description: "Left angle bracket",
        reference_strokes: ST_ANGLE_L,
    },
    SymbolEntry {
        typst_name: "angle.r",
        unicode: "⟩",
        category: SymbolCategory::Delimiter,
        description: "Right angle bracket",
        reference_strokes: ST_ANGLE_R,
    },
    SymbolEntry {
        typst_name: "floor.l",
        unicode: "⌊",
        category: SymbolCategory::Delimiter,
        description: "Left floor bracket",
        reference_strokes: ST_FLOOR_L,
    },
    SymbolEntry {
        typst_name: "ceil.l",
        unicode: "⌈",
        category: SymbolCategory::Delimiter,
        description: "Left ceiling bracket",
        reference_strokes: ST_CEIL_L,
    },
    // Geometry (3 stroke-calibrated + 18 extended)
    SymbolEntry {
        typst_name: "angle",
        unicode: "∠",
        category: SymbolCategory::Geometry,
        description: "Geometric angle",
        reference_strokes: ST_ANGLE,
    },
    SymbolEntry {
        typst_name: "perp",
        unicode: "⟂",
        category: SymbolCategory::Geometry,
        description: "Perpendicular orthogonal",
        reference_strokes: ST_PERP,
    },
    SymbolEntry {
        typst_name: "parallel",
        unicode: "∥",
        category: SymbolCategory::Geometry,
        description: "Parallel to norm",
        reference_strokes: ST_PARALLEL,
    },
    // Misc (7 stroke-calibrated + 32 extended)
    SymbolEntry {
        typst_name: "degree",
        unicode: "°",
        category: SymbolCategory::Misc,
        description: "Degree sign",
        reference_strokes: ST_DEGREE,
    },
    SymbolEntry {
        typst_name: "dots.h",
        unicode: "…",
        category: SymbolCategory::Misc,
        description: "Horizontal ellipsis dots",
        reference_strokes: ST_DOTS_H,
    },
    SymbolEntry {
        typst_name: "dots.v",
        unicode: "⋮",
        category: SymbolCategory::Misc,
        description: "Vertical ellipsis dots",
        reference_strokes: ST_DOTS_V,
    },
    SymbolEntry {
        typst_name: "therefore",
        unicode: "∴",
        category: SymbolCategory::Misc,
        description: "Therefore three dots",
        reference_strokes: ST_THEREFORE,
    },
    SymbolEntry {
        typst_name: "because",
        unicode: "∵",
        category: SymbolCategory::Misc,
        description: "Because three dots",
        reference_strokes: ST_BECAUSE,
    },
    SymbolEntry {
        typst_name: "qed",
        unicode: "∎",
        category: SymbolCategory::Misc,
        description: "End of proof tombstone",
        reference_strokes: ST_QED,
    },
    SymbolEntry {
        typst_name: "planck.reduce",
        unicode: "ℏ",
        category: SymbolCategory::Misc,
        description: "Reduced Planck constant h-bar",
        reference_strokes: ST_PLANCK,
    },
    // -----------------------------------------------------------------------
    // Extended Greek (25)
    // -----------------------------------------------------------------------
    sym(
        "omicron",
        "ο",
        SymbolCategory::GreekLower,
        "Greek small letter omicron",
    ),
    sym(
        "epsilon.alt",
        "ε",
        SymbolCategory::GreekLower,
        "Greek small letter varepsilon",
    ),
    sym(
        "theta.alt",
        "ϑ",
        SymbolCategory::GreekLower,
        "Greek theta symbol vartheta",
    ),
    sym(
        "kappa.alt",
        "ϰ",
        SymbolCategory::GreekLower,
        "Greek kappa symbol varkappa",
    ),
    sym(
        "phi.alt",
        "φ",
        SymbolCategory::GreekLower,
        "Greek small letter varphi",
    ),
    sym(
        "pi.alt",
        "ϖ",
        SymbolCategory::GreekLower,
        "Greek pi symbol varpi",
    ),
    sym(
        "rho.alt",
        "ϱ",
        SymbolCategory::GreekLower,
        "Greek rho symbol varrho",
    ),
    sym(
        "sigma.alt",
        "ς",
        SymbolCategory::GreekLower,
        "Greek small letter final sigma",
    ),
    sym(
        "beta.alt",
        "ϐ",
        SymbolCategory::GreekLower,
        "Greek beta symbol varbeta",
    ),
    sym(
        "digamma",
        "ϝ",
        SymbolCategory::GreekLower,
        "Greek small letter digamma",
    ),
    sym("kai", "ϗ", SymbolCategory::GreekLower, "Greek kai symbol"),
    sym(
        "Alpha",
        "Α",
        SymbolCategory::GreekUpper,
        "Greek capital letter Alpha",
    ),
    sym(
        "Beta",
        "Β",
        SymbolCategory::GreekUpper,
        "Greek capital letter Beta",
    ),
    sym(
        "Epsilon",
        "Ε",
        SymbolCategory::GreekUpper,
        "Greek capital letter Epsilon",
    ),
    sym(
        "Zeta",
        "Ζ",
        SymbolCategory::GreekUpper,
        "Greek capital letter Zeta",
    ),
    sym(
        "Eta",
        "Η",
        SymbolCategory::GreekUpper,
        "Greek capital letter Eta",
    ),
    sym(
        "Iota",
        "Ι",
        SymbolCategory::GreekUpper,
        "Greek capital letter Iota",
    ),
    sym(
        "Kappa",
        "Κ",
        SymbolCategory::GreekUpper,
        "Greek capital letter Kappa",
    ),
    sym(
        "Mu",
        "Μ",
        SymbolCategory::GreekUpper,
        "Greek capital letter Mu",
    ),
    sym(
        "Nu",
        "Ν",
        SymbolCategory::GreekUpper,
        "Greek capital letter Nu",
    ),
    sym(
        "Omicron",
        "Ο",
        SymbolCategory::GreekUpper,
        "Greek capital letter Omicron",
    ),
    sym(
        "Rho",
        "Ρ",
        SymbolCategory::GreekUpper,
        "Greek capital letter Rho",
    ),
    sym(
        "Tau",
        "Τ",
        SymbolCategory::GreekUpper,
        "Greek capital letter Tau",
    ),
    sym(
        "Upsilon",
        "Υ",
        SymbolCategory::GreekUpper,
        "Greek capital letter Upsilon",
    ),
    sym(
        "Chi",
        "Χ",
        SymbolCategory::GreekUpper,
        "Greek capital letter Chi",
    ),
    // -----------------------------------------------------------------------
    // Extended Operators (27)
    // -----------------------------------------------------------------------
    sym("plus", "+", SymbolCategory::Operator, "Plus sign"),
    sym("minus", "−", SymbolCategory::Operator, "Minus sign"),
    sym(
        "ast.op",
        "∗",
        SymbolCategory::Operator,
        "Asterisk convolution operator",
    ),
    sym("dot.c", "·", SymbolCategory::Operator, "Middle dot"),
    sym("bullet", "•", SymbolCategory::Operator, "Bullet operator"),
    sym(
        "dot.circle",
        "⊙",
        SymbolCategory::Operator,
        "Circled dot Hadamard product",
    ),
    sym(
        "minus.circle",
        "⊖",
        SymbolCategory::Operator,
        "Circled minus",
    ),
    sym(
        "div.circle",
        "⊘",
        SymbolCategory::Operator,
        "Circled division slash",
    ),
    sym("eq.circle", "⊜", SymbolCategory::Operator, "Circled equals"),
    sym("plus.square", "⊞", SymbolCategory::Operator, "Squared plus"),
    sym(
        "minus.square",
        "⊟",
        SymbolCategory::Operator,
        "Squared minus",
    ),
    sym(
        "times.square",
        "⊠",
        SymbolCategory::Operator,
        "Squared times",
    ),
    sym(
        "dot.square",
        "⊡",
        SymbolCategory::Operator,
        "Squared dot operator",
    ),
    sym(
        "times.l",
        "⋉",
        SymbolCategory::Operator,
        "Left normal factor semidirect product",
    ),
    sym(
        "times.r",
        "⋊",
        SymbolCategory::Operator,
        "Right normal factor semidirect product",
    ),
    sym(
        "times.three.l",
        "⋋",
        SymbolCategory::Operator,
        "Left semidirect product",
    ),
    sym(
        "times.three.r",
        "⋌",
        SymbolCategory::Operator,
        "Right semidirect product",
    ),
    sym("wreath", "≀", SymbolCategory::Operator, "Wreath product"),
    sym(
        "diamond.op",
        "⋄",
        SymbolCategory::Operator,
        "Diamond operator",
    ),
    sym("plus.dot", "∔", SymbolCategory::Operator, "Dot plus"),
    sym("minus.dot", "∸", SymbolCategory::Operator, "Dot minus"),
    sym("dagger", "†", SymbolCategory::Operator, "Dagger adjoint"),
    sym(
        "dagger.double",
        "‡",
        SymbolCategory::Operator,
        "Double dagger",
    ),
    sym("div.slash", "∕", SymbolCategory::Operator, "Division slash"),
    sym(
        "without",
        "∖",
        SymbolCategory::Operator,
        "Set minus backslash",
    ),
    sym("xor", "⊻", SymbolCategory::Operator, "Logical exclusive or"),
    sym(
        "interleave",
        "⫴",
        SymbolCategory::Operator,
        "Triple vertical bar binary relation",
    ),
    // -----------------------------------------------------------------------
    // Extended Relations (30)
    // -----------------------------------------------------------------------
    sym(
        "lt.eq.slant",
        "⩽",
        SymbolCategory::Relation,
        "Less-than or slanted equal to",
    ),
    sym(
        "gt.eq.slant",
        "⩾",
        SymbolCategory::Relation,
        "Greater-than or slanted equal to",
    ),
    sym("lt.double", "≪", SymbolCategory::Relation, "Much less-than"),
    sym(
        "gt.double",
        "≫",
        SymbolCategory::Relation,
        "Much greater-than",
    ),
    sym(
        "lt.triple",
        "⋘",
        SymbolCategory::Relation,
        "Very much less-than",
    ),
    sym(
        "gt.triple",
        "⋙",
        SymbolCategory::Relation,
        "Very much greater-than",
    ),
    sym("lt.not", "≮", SymbolCategory::Relation, "Not less-than"),
    sym("gt.not", "≯", SymbolCategory::Relation, "Not greater-than"),
    sym(
        "lt.eq.not",
        "≰",
        SymbolCategory::Relation,
        "Neither less-than nor equal to",
    ),
    sym(
        "gt.eq.not",
        "≱",
        SymbolCategory::Relation,
        "Neither greater-than nor equal to",
    ),
    sym(
        "approx.not",
        "≉",
        SymbolCategory::Relation,
        "Not almost equal to",
    ),
    sym(
        "equiv.not",
        "≢",
        SymbolCategory::Relation,
        "Not identical to",
    ),
    sym(
        "tilde.eq",
        "≃",
        SymbolCategory::Relation,
        "Asymptotically equal to",
    ),
    sym(
        "tilde.eq.not",
        "≄",
        SymbolCategory::Relation,
        "Not asymptotically equal to",
    ),
    sym(
        "tilde.equiv.not",
        "≇",
        SymbolCategory::Relation,
        "Neither approximately nor actually equal",
    ),
    sym(
        "eq.def",
        "≝",
        SymbolCategory::Relation,
        "Equal to by definition",
    ),
    sym(
        "eq.delta",
        "≜",
        SymbolCategory::Relation,
        "Delta equal to defined as",
    ),
    sym(
        "eq.quest",
        "≟",
        SymbolCategory::Relation,
        "Questioned equal to",
    ),
    sym("eq.colon", "≕", SymbolCategory::Relation, "Equals colon"),
    sym(
        "colon.eq",
        "≔",
        SymbolCategory::Relation,
        "Colon equals definition",
    ),
    sym(
        "prec.eq",
        "≼",
        SymbolCategory::Relation,
        "Precedes or equal to",
    ),
    sym(
        "succ.eq",
        "≽",
        SymbolCategory::Relation,
        "Succeeds or equal to",
    ),
    sym(
        "prec.not",
        "⊀",
        SymbolCategory::Relation,
        "Does not precede",
    ),
    sym(
        "succ.not",
        "⊁",
        SymbolCategory::Relation,
        "Does not succeed",
    ),
    sym(
        "asymp",
        "≍",
        SymbolCategory::Relation,
        "Equivalent to asymptotic",
    ),
    sym(
        "divides",
        "∣",
        SymbolCategory::Relation,
        "Divides vertical bar",
    ),
    sym(
        "divides.not",
        "∤",
        SymbolCategory::Relation,
        "Does not divide",
    ),
    sym(
        "bowtie",
        "⋈",
        SymbolCategory::Relation,
        "Bowtie natural join",
    ),
    sym("smile", "⌣", SymbolCategory::Relation, "Smile curve"),
    sym("frown", "⌢", SymbolCategory::Relation, "Frown curve"),
    // -----------------------------------------------------------------------
    // Extended Arrows (24)
    // -----------------------------------------------------------------------
    sym("arrow.t.b", "↕", SymbolCategory::Arrow, "Up down arrow"),
    sym(
        "arrow.t.double",
        "⇑",
        SymbolCategory::Arrow,
        "Upwards double arrow",
    ),
    sym(
        "arrow.b.double",
        "⇓",
        SymbolCategory::Arrow,
        "Downwards double arrow",
    ),
    sym(
        "arrow.t.b.double",
        "⇕",
        SymbolCategory::Arrow,
        "Up down double arrow",
    ),
    sym("arrow.tl", "↖", SymbolCategory::Arrow, "North west arrow"),
    sym("arrow.bl", "↙", SymbolCategory::Arrow, "South west arrow"),
    sym(
        "arrow.r.long",
        "⟶",
        SymbolCategory::Arrow,
        "Long rightwards arrow",
    ),
    sym(
        "arrow.l.long",
        "⟵",
        SymbolCategory::Arrow,
        "Long leftwards arrow",
    ),
    sym(
        "arrow.l.r.long",
        "⟷",
        SymbolCategory::Arrow,
        "Long left right arrow",
    ),
    sym(
        "arrow.r.double.long",
        "⟹",
        SymbolCategory::Arrow,
        "Long rightwards double arrow",
    ),
    sym(
        "arrow.l.double.long",
        "⟸",
        SymbolCategory::Arrow,
        "Long leftwards double arrow",
    ),
    sym(
        "arrow.l.r.double.long",
        "⟺",
        SymbolCategory::Arrow,
        "Long left right double arrow",
    ),
    sym(
        "arrow.r.long.bar",
        "⟼",
        SymbolCategory::Arrow,
        "Long rightwards arrow from bar",
    ),
    sym(
        "arrow.l.hook",
        "↩",
        SymbolCategory::Arrow,
        "Leftwards arrow with hook",
    ),
    sym(
        "arrow.r.twohead",
        "↠",
        SymbolCategory::Arrow,
        "Rightwards two headed arrow surjection",
    ),
    sym(
        "arrow.r.tail",
        "↣",
        SymbolCategory::Arrow,
        "Rightwards arrow with tail injection",
    ),
    sym(
        "arrow.r.squiggly",
        "⇝",
        SymbolCategory::Arrow,
        "Rightwards squiggle arrow",
    ),
    sym(
        "arrow.r.dashed",
        "⇢",
        SymbolCategory::Arrow,
        "Rightwards dashed arrow",
    ),
    sym(
        "harpoon.rt",
        "⇀",
        SymbolCategory::Arrow,
        "Rightwards harpoon with barb upwards",
    ),
    sym(
        "harpoon.rb",
        "⇁",
        SymbolCategory::Arrow,
        "Rightwards harpoon with barb downwards",
    ),
    sym(
        "harpoon.lt",
        "↼",
        SymbolCategory::Arrow,
        "Leftwards harpoon with barb upwards",
    ),
    sym(
        "harpoon.lb",
        "↽",
        SymbolCategory::Arrow,
        "Leftwards harpoon with barb downwards",
    ),
    sym(
        "harpoons.rtlb",
        "⇌",
        SymbolCategory::Arrow,
        "Rightwards harpoon over leftwards harpoon equilibrium",
    ),
    sym(
        "arrows.rl",
        "⇄",
        SymbolCategory::Arrow,
        "Rightwards arrow over leftwards arrow",
    ),
    // -----------------------------------------------------------------------
    // Extended Sets & Logic (31)
    // -----------------------------------------------------------------------
    sym(
        "exists.not",
        "∄",
        SymbolCategory::Logic,
        "There does not exist",
    ),
    sym("and.big", "⋀", SymbolCategory::Logic, "N-ary logical and"),
    sym("or.big", "⋁", SymbolCategory::Logic, "N-ary logical or"),
    sym("tack.l", "⊣", SymbolCategory::Logic, "Left tack adjoint"),
    sym("tack.r.not", "⊬", SymbolCategory::Logic, "Does not prove"),
    sym(
        "models.not",
        "⊭",
        SymbolCategory::Logic,
        "Not true does not model",
    ),
    sym(
        "tack.r.double",
        "⊨",
        SymbolCategory::Logic,
        "Double right tack",
    ),
    sym(
        "tack.l.double",
        "⫤",
        SymbolCategory::Logic,
        "Double left tack",
    ),
    sym("in.rev", "∋", SymbolCategory::Set, "Contains as member"),
    sym(
        "in.rev.not",
        "∌",
        SymbolCategory::Set,
        "Does not contain as member",
    ),
    sym("subset.not", "⊄", SymbolCategory::Set, "Not a subset of"),
    sym(
        "subset.eq.not",
        "⊈",
        SymbolCategory::Set,
        "Neither a subset of nor equal to",
    ),
    sym(
        "supset.eq",
        "⊇",
        SymbolCategory::Set,
        "Superset of or equal to",
    ),
    sym("supset.not", "⊅", SymbolCategory::Set, "Not a superset of"),
    sym(
        "supset.eq.not",
        "⊉",
        SymbolCategory::Set,
        "Neither a superset of nor equal to",
    ),
    sym("subset.sq", "⊏", SymbolCategory::Set, "Square image of"),
    sym(
        "subset.eq.sq",
        "⊑",
        SymbolCategory::Set,
        "Square image of or equal to",
    ),
    sym("supset.sq", "⊐", SymbolCategory::Set, "Square original of"),
    sym(
        "supset.eq.sq",
        "⊒",
        SymbolCategory::Set,
        "Square original of or equal to",
    ),
    sym("union.sq", "⊔", SymbolCategory::Set, "Square cup join"),
    sym("sect.sq", "⊓", SymbolCategory::Set, "Square cap meet"),
    sym("union.plus", "⊎", SymbolCategory::Set, "Multiset union"),
    sym("union.big", "⋃", SymbolCategory::Set, "N-ary union"),
    sym("sect.big", "⋂", SymbolCategory::Set, "N-ary intersection"),
    sym("aleph", "ℵ", SymbolCategory::Set, "Aleph cardinal symbol"),
    sym("beth", "ℶ", SymbolCategory::Set, "Beth cardinal symbol"),
    sym(
        "NN",
        "ℕ",
        SymbolCategory::Set,
        "Natural numbers blackboard bold N",
    ),
    sym("ZZ", "ℤ", SymbolCategory::Set, "Integers blackboard bold Z"),
    sym(
        "QQ",
        "ℚ",
        SymbolCategory::Set,
        "Rational numbers blackboard bold Q",
    ),
    sym(
        "RR",
        "ℝ",
        SymbolCategory::Set,
        "Real numbers blackboard bold R",
    ),
    sym(
        "CC",
        "ℂ",
        SymbolCategory::Set,
        "Complex numbers blackboard bold C",
    ),
    // -----------------------------------------------------------------------
    // Extended Delimiters (19)
    // -----------------------------------------------------------------------
    sym(
        "floor.r",
        "⌋",
        SymbolCategory::Delimiter,
        "Right floor bracket",
    ),
    sym(
        "ceil.r",
        "⌉",
        SymbolCategory::Delimiter,
        "Right ceiling bracket",
    ),
    sym(
        "angle.l.double",
        "⟪",
        SymbolCategory::Delimiter,
        "Mathematical left double angle bracket",
    ),
    sym(
        "angle.r.double",
        "⟫",
        SymbolCategory::Delimiter,
        "Mathematical right double angle bracket",
    ),
    sym(
        "bracket.l.double",
        "⟦",
        SymbolCategory::Delimiter,
        "Mathematical left white square bracket",
    ),
    sym(
        "bracket.r.double",
        "⟧",
        SymbolCategory::Delimiter,
        "Mathematical right white square bracket",
    ),
    sym(
        "brace.l.double",
        "⦃",
        SymbolCategory::Delimiter,
        "Left white curly bracket",
    ),
    sym(
        "brace.r.double",
        "⦄",
        SymbolCategory::Delimiter,
        "Right white curly bracket",
    ),
    sym(
        "paren.l.double",
        "⦅",
        SymbolCategory::Delimiter,
        "Left white parenthesis",
    ),
    sym(
        "paren.r.double",
        "⦆",
        SymbolCategory::Delimiter,
        "Right white parenthesis",
    ),
    sym(
        "bar.v",
        "|",
        SymbolCategory::Delimiter,
        "Vertical bar delimiter",
    ),
    sym(
        "bar.v.double",
        "‖",
        SymbolCategory::Delimiter,
        "Double vertical line norm delimiter",
    ),
    sym(
        "bar.v.triple",
        "⦀",
        SymbolCategory::Delimiter,
        "Triple vertical bar delimiter",
    ),
    sym(
        "shell.l",
        "〔",
        SymbolCategory::Delimiter,
        "Left tortoise shell bracket",
    ),
    sym(
        "shell.r",
        "〕",
        SymbolCategory::Delimiter,
        "Right tortoise shell bracket",
    ),
    sym(
        "corner.tl",
        "⌜",
        SymbolCategory::Delimiter,
        "Top left corner Quine quote",
    ),
    sym(
        "corner.tr",
        "⌝",
        SymbolCategory::Delimiter,
        "Top right corner Quine quote",
    ),
    sym(
        "corner.bl",
        "⌞",
        SymbolCategory::Delimiter,
        "Bottom left corner",
    ),
    sym(
        "corner.br",
        "⌟",
        SymbolCategory::Delimiter,
        "Bottom right corner",
    ),
    // -----------------------------------------------------------------------
    // Extended Calculus (17)
    // -----------------------------------------------------------------------
    sym(
        "integral.double",
        "∬",
        SymbolCategory::Calculus,
        "Double integral",
    ),
    sym(
        "integral.triple",
        "∭",
        SymbolCategory::Calculus,
        "Triple integral",
    ),
    sym(
        "integral.quad",
        "⨌",
        SymbolCategory::Calculus,
        "Quadruple integral",
    ),
    sym(
        "integral.surf",
        "∯",
        SymbolCategory::Calculus,
        "Surface integral",
    ),
    sym(
        "integral.vol",
        "∰",
        SymbolCategory::Calculus,
        "Volume integral",
    ),
    sym(
        "integral.cw",
        "∱",
        SymbolCategory::Calculus,
        "Clockwise integral",
    ),
    sym(
        "integral.ccw",
        "⨑",
        SymbolCategory::Calculus,
        "Anticlockwise integration",
    ),
    sym(
        "product.co",
        "∐",
        SymbolCategory::Calculus,
        "N-ary coproduct",
    ),
    sym("root.three", "∛", SymbolCategory::Calculus, "Cube root"),
    sym("root.four", "∜", SymbolCategory::Calculus, "Fourth root"),
    sym(
        "laplace",
        "∆",
        SymbolCategory::Calculus,
        "Laplace increment operator",
    ),
    sym(
        "prime",
        "′",
        SymbolCategory::Calculus,
        "Prime first derivative",
    ),
    sym(
        "prime.double",
        "″",
        SymbolCategory::Calculus,
        "Double prime second derivative",
    ),
    sym(
        "prime.triple",
        "‴",
        SymbolCategory::Calculus,
        "Triple prime third derivative",
    ),
    sym(
        "plus.circle.big",
        "⨁",
        SymbolCategory::Calculus,
        "N-ary circled plus direct sum",
    ),
    sym(
        "times.circle.big",
        "⨂",
        SymbolCategory::Calculus,
        "N-ary circled times tensor product",
    ),
    sym(
        "dot.circle.big",
        "⨀",
        SymbolCategory::Calculus,
        "N-ary circled dot operator",
    ),
    // -----------------------------------------------------------------------
    // Extended Geometry (18)
    // -----------------------------------------------------------------------
    sym("angle.acute", "⦟", SymbolCategory::Geometry, "Acute angle"),
    sym("angle.arc", "∡", SymbolCategory::Geometry, "Measured angle"),
    sym("angle.right", "∟", SymbolCategory::Geometry, "Right angle"),
    sym(
        "angle.spheric",
        "∢",
        SymbolCategory::Geometry,
        "Spherical angle",
    ),
    sym(
        "parallel.not",
        "∦",
        SymbolCategory::Geometry,
        "Not parallel to",
    ),
    sym(
        "triangle.t",
        "△",
        SymbolCategory::Geometry,
        "White up-pointing triangle",
    ),
    sym(
        "triangle.b",
        "▽",
        SymbolCategory::Geometry,
        "White down-pointing triangle",
    ),
    sym(
        "triangle.l",
        "◁",
        SymbolCategory::Geometry,
        "White left-pointing triangle",
    ),
    sym(
        "triangle.r",
        "▷",
        SymbolCategory::Geometry,
        "White right-pointing triangle",
    ),
    sym(
        "triangle.filled.t",
        "▲",
        SymbolCategory::Geometry,
        "Black up-pointing triangle",
    ),
    sym(
        "square.stroked",
        "□",
        SymbolCategory::Geometry,
        "White square d'Alembertian",
    ),
    sym(
        "square.filled",
        "■",
        SymbolCategory::Geometry,
        "Black square",
    ),
    sym(
        "circle.stroked",
        "○",
        SymbolCategory::Geometry,
        "White circle",
    ),
    sym(
        "circle.filled",
        "●",
        SymbolCategory::Geometry,
        "Black circle",
    ),
    sym(
        "diamond.stroked",
        "◇",
        SymbolCategory::Geometry,
        "White diamond",
    ),
    sym(
        "lozenge",
        "◊",
        SymbolCategory::Geometry,
        "Lozenge modal possibility",
    ),
    sym(
        "pentagon.stroked",
        "⬠",
        SymbolCategory::Geometry,
        "White pentagon",
    ),
    sym(
        "hexagon.stroked",
        "⬡",
        SymbolCategory::Geometry,
        "White hexagon",
    ),
    // -----------------------------------------------------------------------
    // Accents & Diacritics (14)
    // -----------------------------------------------------------------------
    sym("hat", "^", SymbolCategory::Accent, "Circumflex hat accent"),
    sym("tilde", "~", SymbolCategory::Accent, "Tilde accent"),
    sym("macron", "¯", SymbolCategory::Accent, "Macron bar accent"),
    sym("breve", "˘", SymbolCategory::Accent, "Breve accent"),
    sym("caron", "ˇ", SymbolCategory::Accent, "Caron hacek accent"),
    sym("acute", "´", SymbolCategory::Accent, "Acute accent"),
    sym(
        "acute.double",
        "˝",
        SymbolCategory::Accent,
        "Double acute accent",
    ),
    sym("grave", "`", SymbolCategory::Accent, "Grave accent"),
    sym(
        "diaer",
        "¨",
        SymbolCategory::Accent,
        "Diaeresis umlaut accent",
    ),
    sym("dot", "˙", SymbolCategory::Accent, "Dot above accent"),
    sym(
        "dot.double",
        "̈",
        SymbolCategory::Accent,
        "Double dot above combining accent",
    ),
    sym("ring", "˚", SymbolCategory::Accent, "Ring above accent"),
    sym("cedilla", "¸", SymbolCategory::Accent, "Cedilla diacritic"),
    sym("ogonek", "˛", SymbolCategory::Accent, "Ogonek diacritic"),
    // -----------------------------------------------------------------------
    // Extended Misc (32)
    // -----------------------------------------------------------------------
    sym(
        "dots.c",
        "⋯",
        SymbolCategory::Misc,
        "Midline horizontal ellipsis",
    ),
    sym(
        "dots.down",
        "⋱",
        SymbolCategory::Misc,
        "Down right diagonal ellipsis",
    ),
    sym(
        "dots.up",
        "⋰",
        SymbolCategory::Misc,
        "Up right diagonal ellipsis",
    ),
    sym("planck", "ℎ", SymbolCategory::Misc, "Planck constant h"),
    sym("ell", "ℓ", SymbolCategory::Misc, "Script small letter ell"),
    sym(
        "Re",
        "ℜ",
        SymbolCategory::Misc,
        "Black-letter capital R real part",
    ),
    sym(
        "Im",
        "ℑ",
        SymbolCategory::Misc,
        "Black-letter capital I imaginary part",
    ),
    sym(
        "wp",
        "℘",
        SymbolCategory::Misc,
        "Weierstrass elliptic function p",
    ),
    sym("angstrom", "Å", SymbolCategory::Misc, "Angstrom sign"),
    sym(
        "ohm.inv",
        "℧",
        SymbolCategory::Misc,
        "Inverted ohm sign mho",
    ),
    sym(
        "kelvin",
        "K",
        SymbolCategory::Misc,
        "Kelvin temperature sign",
    ),
    sym("celsius", "℃", SymbolCategory::Misc, "Degree Celsius"),
    sym("fahrenheit", "℉", SymbolCategory::Misc, "Degree Fahrenheit"),
    sym("section", "§", SymbolCategory::Misc, "Section sign"),
    sym(
        "pilcrow",
        "¶",
        SymbolCategory::Misc,
        "Pilcrow paragraph sign",
    ),
    sym("copyright", "©", SymbolCategory::Misc, "Copyright sign"),
    sym(
        "registered",
        "®",
        SymbolCategory::Misc,
        "Registered trade mark sign",
    ),
    sym("trademark", "™", SymbolCategory::Misc, "Trade mark sign"),
    sym("checkmark", "✓", SymbolCategory::Misc, "Check mark"),
    sym(
        "crossmark",
        "✗",
        SymbolCategory::Misc,
        "Ballot X cross mark",
    ),
    sym("maltese", "✠", SymbolCategory::Misc, "Maltese cross"),
    sym("star.filled", "★", SymbolCategory::Misc, "Black star"),
    sym("star.stroked", "☆", SymbolCategory::Misc, "White star"),
    sym(
        "suit.spade.filled",
        "♠",
        SymbolCategory::Misc,
        "Black spade suit",
    ),
    sym(
        "suit.heart.filled",
        "♥",
        SymbolCategory::Misc,
        "Black heart suit",
    ),
    sym(
        "suit.diamond.filled",
        "♦",
        SymbolCategory::Misc,
        "Black diamond suit",
    ),
    sym(
        "suit.club.filled",
        "♣",
        SymbolCategory::Misc,
        "Black club suit",
    ),
    sym(
        "note.quarter",
        "♩",
        SymbolCategory::Misc,
        "Musical quarter note",
    ),
    sym(
        "note.eighth",
        "♪",
        SymbolCategory::Misc,
        "Musical eighth note",
    ),
    sym("flat", "♭", SymbolCategory::Misc, "Music flat sign"),
    sym("natural", "♮", SymbolCategory::Misc, "Music natural sign"),
    sym("sharp", "♯", SymbolCategory::Misc, "Music sharp sign"),
];

/// Returns the full built-in Typst symbol catalog.
#[must_use]
pub fn typst_symbol_catalog() -> &'static [SymbolEntry] {
    SYMBOL_CATALOG
}

/// Returns all symbols belonging to `category` (one of [`SYMBOL_CATEGORIES`], or `"All"` to
/// return the entire catalog). Matches both UI category names (`"Sets & Logic"`, `"Greek"`)
/// and fine-grained [`SymbolCategory::label`] values case-insensitively.
#[must_use]
pub fn symbols_by_category(category: &str) -> Vec<&'static TypstSymbol> {
    let trimmed = category.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("All") {
        return SYMBOL_CATALOG.iter().collect();
    }
    SYMBOL_CATALOG
        .iter()
        .filter(|sym| {
            sym.category.ui_category().eq_ignore_ascii_case(trimmed)
                || sym.category.label().eq_ignore_ascii_case(trimmed)
        })
        .collect()
}

/// Formats a [`SymbolEntry`] for context-aware insertion into Typst source:
/// - [`InsertContext::Math`][]: `arrow.r`
/// - [`InsertContext::Markup`][]: `#sym.arrow.r`
#[must_use]
pub fn format_symbol_insert(sym: &SymbolEntry, context: InsertContext) -> String {
    match context {
        InsertContext::Math => sym.typst_name.to_owned(),
        InsertContext::Markup => format!("#sym.{}", sym.typst_name),
    }
}

/// Fuzzy-searches [`typst_symbol_catalog`] across `typst_name`, `unicode`, `description`,
/// and [`SymbolCategory`] label, returning up to `limit` ranked matches.
#[must_use]
pub fn search_symbols(query: &str, limit: usize) -> Vec<&'static SymbolEntry> {
    if limit == 0 {
        return Vec::new();
    }
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return SYMBOL_CATALOG.iter().take(limit).collect();
    }

    let mut scored: Vec<(i32, &'static SymbolEntry)> = SYMBOL_CATALOG
        .iter()
        .filter_map(|sym| {
            let name = sym.typst_name.to_ascii_lowercase();
            let desc = sym.description.to_ascii_lowercase();
            let cat = sym.category.label();
            let ui_cat = sym.category.ui_category().to_ascii_lowercase();
            let trimmed = query.trim();
            let score = if sym.typst_name == trimmed || sym.unicode == trimmed {
                1100
            } else if name == needle {
                1000
            } else if name.starts_with(&needle) {
                800 - (name.len() as i32)
            } else if name.contains(&needle) {
                600 - (name.len() as i32)
            } else if desc.contains(&needle) {
                400
            } else if cat.contains(&needle) || ui_cat.contains(&needle) {
                300
            } else if is_subsequence(&needle, &name) {
                250 - (name.len() as i32)
            } else if is_subsequence(&needle, &desc) {
                100
            } else {
                return None;
            };
            Some((score, sym))
        })
        .collect();

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.typst_name.cmp(b.1.typst_name))
    });
    scored.into_iter().take(limit).map(|(_, s)| s).collect()
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut h_chars = haystack.chars();
    for nc in needle.chars() {
        if !h_chars.any(|hc| hc == nc) {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------
// Pure-Rust Offline Detypify k-NN Resampled Stroke Classifier
// ---------------------------------------------------------------------------

struct NormalizedDrawing {
    strokes: Vec<[(f32, f32); RESAMPLE_POINTS]>,
    combined: [(f32, f32); RESAMPLE_POINTS],
    aspect_w: f32,
    aspect_h: f32,
}

/// Classifies handwritten strokes offline against the built-in Typst symbol catalog using
/// a pure-Rust k-NN resampled stroke recognizer (< 1 ms, zero external dependencies).
#[must_use]
pub fn classify_handwritten_strokes(strokes: &[Vec<(f32, f32)>], top_k: usize) -> Vec<SymbolMatch> {
    if top_k == 0 {
        return Vec::new();
    }
    let slice_refs: Vec<&[(f32, f32)]> = strokes
        .iter()
        .filter(|s| !s.is_empty())
        .map(Vec::as_slice)
        .collect();
    if slice_refs.is_empty() {
        return Vec::new();
    }

    let query = normalize_drawing(&slice_refs);
    let mut matches: Vec<SymbolMatch> = SYMBOL_CATALOG
        .iter()
        .filter(|symbol| !symbol.reference_strokes.is_empty())
        .map(|symbol| {
            let candidate = normalize_drawing(symbol.reference_strokes);
            let distance = drawing_distance(&query, &candidate);
            let confidence = (-distance * 1.4).exp().clamp(0.0, 1.0);
            SymbolMatch {
                symbol,
                distance,
                confidence,
            }
        })
        .collect();

    matches.sort_by(|a, b| {
        a.distance
            .total_cmp(&b.distance)
            .then_with(|| a.symbol.typst_name.cmp(b.symbol.typst_name))
    });
    matches.truncate(top_k);
    matches
}

fn normalize_drawing(strokes: &[&[(f32, f32)]]) -> NormalizedDrawing {
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for stroke in strokes {
        for &(x, y) in *stroke {
            if x.is_finite() && y.is_finite() {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }

    if !min_x.is_finite() {
        let zero = [(0.5, 0.5); RESAMPLE_POINTS];
        return NormalizedDrawing {
            strokes: vec![zero],
            combined: zero,
            aspect_w: 1.0,
            aspect_h: 1.0,
        };
    }

    let w = (max_x - min_x).max(0.0);
    let h = (max_y - min_y).max(0.0);
    let scale = w.max(h).max(1e-4);
    let offset_x = (1.0 - w / scale) * 0.5;
    let offset_y = (1.0 - h / scale) * 0.5;

    let mut norm_strokes = Vec::with_capacity(strokes.len());
    let mut flattened = Vec::new();
    for stroke in strokes {
        let mut pts = Vec::with_capacity(stroke.len());
        for &(x, y) in *stroke {
            if x.is_finite() && y.is_finite() {
                let nx = (x - min_x) / scale + offset_x;
                let ny = (y - min_y) / scale + offset_y;
                pts.push((nx, ny));
                flattened.push((nx, ny));
            }
        }
        if !pts.is_empty() {
            norm_strokes.push(resample_polyline(&pts));
        }
    }

    if norm_strokes.is_empty() {
        norm_strokes.push([(0.5, 0.5); RESAMPLE_POINTS]);
    }
    let combined = resample_polyline(&flattened);

    NormalizedDrawing {
        strokes: norm_strokes,
        combined,
        aspect_w: (w / scale).clamp(0.0, 1.0),
        aspect_h: (h / scale).clamp(0.0, 1.0),
    }
}

fn resample_polyline(points: &[(f32, f32)]) -> [(f32, f32); RESAMPLE_POINTS] {
    let mut out = [(0.5, 0.5); RESAMPLE_POINTS];
    let Some(&first) = points.first() else {
        return out;
    };
    if points.len() == 1 {
        out.fill(first);
        return out;
    }

    let mut cum_len = Vec::with_capacity(points.len());
    cum_len.push(0.0f32);
    let mut total = 0.0f32;
    for pair in points.windows(2) {
        let dx = pair[1].0 - pair[0].0;
        let dy = pair[1].1 - pair[0].1;
        total += (dx * dx + dy * dy).sqrt();
        cum_len.push(total);
    }

    if total <= 1e-6 {
        out.fill(first);
        return out;
    }

    out[0] = first;
    let step = total / (RESAMPLE_POINTS - 1) as f32;
    let mut seg = 0usize;

    for (k, slot) in out.iter_mut().enumerate().skip(1) {
        let target = step * k as f32;
        while seg + 1 < cum_len.len() - 1 && cum_len[seg + 1] < target {
            seg += 1;
        }
        let seg_start = cum_len[seg];
        let seg_end = cum_len[seg + 1];
        let denom = (seg_end - seg_start).max(1e-6);
        let t = ((target - seg_start) / denom).clamp(0.0, 1.0);
        let p0 = points[seg];
        let p1 = points[seg + 1];
        *slot = (p0.0 + (p1.0 - p0.0) * t, p0.1 + (p1.1 - p0.1) * t);
    }
    out
}

fn polyline_distance(a: &[(f32, f32); RESAMPLE_POINTS], b: &[(f32, f32); RESAMPLE_POINTS]) -> f32 {
    let mut pos_sum = 0.0f32;
    for i in 0..RESAMPLE_POINTS {
        let dx = a[i].0 - b[i].0;
        let dy = a[i].1 - b[i].1;
        pos_sum += (dx * dx + dy * dy).sqrt();
    }
    let pos_avg = pos_sum / RESAMPLE_POINTS as f32;

    let mut dir_sum = 0.0f32;
    let segs = RESAMPLE_POINTS - 1;
    for i in 0..segs {
        let adx = a[i + 1].0 - a[i].0;
        let ady = a[i + 1].1 - a[i].1;
        let alen = (adx * adx + ady * ady).sqrt().max(1e-5);
        let bdx = b[i + 1].0 - b[i].0;
        let bdy = b[i + 1].1 - b[i].1;
        let blen = (bdx * bdx + bdy * bdy).sqrt().max(1e-5);
        let dot = ((adx / alen) * (bdx / blen) + (ady / alen) * (bdy / blen)).clamp(-1.0, 1.0);
        dir_sum += (1.0 - dot) * 0.5;
    }
    let dir_avg = dir_sum / segs as f32;

    pos_avg * 0.72 + dir_avg * 0.28
}

fn stroke_pair_distance(
    a: &[(f32, f32); RESAMPLE_POINTS],
    b: &[(f32, f32); RESAMPLE_POINTS],
) -> f32 {
    let fwd = polyline_distance(a, b);
    let mut b_rev = *b;
    b_rev.reverse();
    let rev = polyline_distance(a, &b_rev) + 0.04;
    fwd.min(rev)
}

fn drawing_distance(q: &NormalizedDrawing, c: &NormalizedDrawing) -> f32 {
    let aspect_diff =
        ((q.aspect_w - c.aspect_w).powi(2) + (q.aspect_h - c.aspect_h).powi(2)).sqrt();
    let stroke_count_diff = (q.strokes.len() as i32 - c.strokes.len() as i32).unsigned_abs() as f32;

    // Symmetric chamfer-style matching across individual strokes (order-invariant).
    let mut q_to_c = 0.0f32;
    for qs in &q.strokes {
        let best = c
            .strokes
            .iter()
            .map(|cs| stroke_pair_distance(qs, cs))
            .fold(f32::INFINITY, f32::min);
        q_to_c += best;
    }
    q_to_c /= q.strokes.len().max(1) as f32;

    let mut c_to_q = 0.0f32;
    for cs in &c.strokes {
        let best = q
            .strokes
            .iter()
            .map(|qs| stroke_pair_distance(qs, cs))
            .fold(f32::INFINITY, f32::min);
        c_to_q += best;
    }
    c_to_q /= c.strokes.len().max(1) as f32;

    let per_stroke = (q_to_c + c_to_q) * 0.5;
    let combined = stroke_pair_distance(&q.combined, &c.combined);

    per_stroke * 0.65 + combined * 0.25 + aspect_diff * 0.15 + stroke_count_diff * 0.22
}

// ---------------------------------------------------------------------------
// Smart Paste & Drag-and-Drop Asset Helper
// ---------------------------------------------------------------------------

/// Generates an idiomatic Typst snippet when dropping an asset file into a document.
///
/// Computes a normalized forward-slash relative path from `doc_dir` to `dropped_path`:
/// - Images (`.png`, `.jpg`, `.jpeg`, `.svg`, `.webp`, `.gif`) -> `#image("rel/path")`
/// - Typst modules (`.typ`) -> `#include "rel/path"`
/// - Bibliographies (`.bib`, `.yml`, `.yaml`) -> `#bibliography("rel/path")`
/// - Data files (`.csv`, `.json`, `.toml`, `.xml`, `.cbor`) -> `#csv("rel/path")` / `#json(...)` / etc.
#[must_use]
pub fn format_dropped_asset(dropped_path: &Path, doc_dir: &Path, context: InsertContext) -> String {
    let rel = compute_relative_typst_path(doc_dir, dropped_path);
    let escaped = escape_typst_string(&rel);
    let ext = dropped_path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    let prefix = match context {
        InsertContext::Markup => "#",
        InsertContext::Math => "#",
    };

    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "svg" | "webp" | "gif" => {
            format!("{prefix}image(\"{escaped}\")")
        }
        "typ" => format!("{prefix}include \"{escaped}\""),
        "bib" | "yml" | "yaml" => format!("{prefix}bibliography(\"{escaped}\")"),
        "csv" => format!("{prefix}csv(\"{escaped}\")"),
        "json" => format!("{prefix}json(\"{escaped}\")"),
        "toml" => format!("{prefix}toml(\"{escaped}\")"),
        "xml" => format!("{prefix}xml(\"{escaped}\")"),
        "cbor" => format!("{prefix}cbor(\"{escaped}\")"),
        _ => format!("{prefix}read(\"{escaped}\")"),
    }
}

fn compute_relative_typst_path(base_dir: &Path, target: &Path) -> String {
    let norm_base = crate::project::normalize_lexical(base_dir);
    let norm_target = crate::project::normalize_lexical(target);

    let base_comps: Vec<Component<'_>> = norm_base.components().collect();
    let target_comps: Vec<Component<'_>> = norm_target.components().collect();

    let mut common = 0usize;
    while common < base_comps.len()
        && common < target_comps.len()
        && component_eq(&base_comps[common], &target_comps[common])
    {
        common += 1;
    }

    // Different roots (e.g. different Windows drive letters): fall back to full forward-slash path.
    if common == 0 && norm_base.is_absolute() && norm_target.is_absolute() {
        return crate::project::path_to_forward_slashes(&norm_target);
    }

    let mut rel = PathBuf::new();
    for _ in common..base_comps.len() {
        rel.push("..");
    }
    for comp in &target_comps[common..] {
        rel.push(comp.as_os_str());
    }

    if rel.as_os_str().is_empty() {
        ".".to_owned()
    } else {
        crate::project::path_to_forward_slashes(&rel)
    }
}

fn component_eq(a: &Component<'_>, b: &Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    } else {
        a == b
    }
}

fn escape_typst_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

// ---------------------------------------------------------------------------
// Outline, <label> / @ref, and BibTeX / Hayagriva Indexers
// ---------------------------------------------------------------------------

/// One heading extracted from a Typst source document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutlineHeading {
    /// Heading depth (`1` for `=`, `2` for `==`, etc.).
    pub level: usize,
    /// Heading title text (with trailing `<label>` stripped).
    pub title: String,
    /// 1-based source line number.
    pub line: usize,
    /// 0-based UTF-8 byte offset of the heading line.
    pub byte_offset: usize,
}

/// Extracts Typst markup headings (`=`, `==`, `===`, ...) while skipping fenced code blocks
/// and line comments.
#[must_use]
pub fn extract_typst_outline(source: &str) -> Vec<OutlineHeading> {
    let mut headings = Vec::new();
    let mut in_raw_block = false;
    let mut byte_offset = 0usize;

    for (idx, line) in source.split_inclusive('\n').enumerate() {
        let line_no = idx + 1;
        let trimmed = line.trim();

        if trimmed.starts_with("```") {
            let fence_count = trimmed.matches("```").count();
            if fence_count % 2 == 1 {
                in_raw_block = !in_raw_block;
            }
            byte_offset += line.len();
            continue;
        }

        if !in_raw_block && !trimmed.starts_with("//") {
            let eq_count = trimmed.bytes().take_while(|&b| b == b'=').count();
            if eq_count > 0 {
                let rest = &trimmed[eq_count..];
                if rest.starts_with(char::is_whitespace) {
                    let clean_title = strip_trailing_label(rest.trim());
                    if !clean_title.is_empty() {
                        headings.push(OutlineHeading {
                            level: eq_count,
                            title: clean_title,
                            line: line_no,
                            byte_offset,
                        });
                    }
                }
            }
        }

        byte_offset += line.len();
    }

    headings
}

fn strip_trailing_label(title: &str) -> String {
    let trimmed = title.trim();
    if let Some(open) = trimmed.rfind('<')
        && trimmed.ends_with('>')
    {
        let candidate = &trimmed[open + 1..trimmed.len() - 1];
        if is_valid_typst_label_name(candidate) {
            return trimmed[..open].trim().to_owned();
        }
    }
    trimmed.to_owned()
}

/// A `<label-name>` definition inside a Typst document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypstLabelDef {
    /// Label identifier without `<` and `>`.
    pub name: String,
    /// 1-based line number.
    pub line: usize,
    /// 0-based byte offset of `<`.
    pub byte_offset: usize,
}

/// A `@ref-name` reference usage inside a Typst document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypstRefUsage {
    /// Referenced label or citation key without `@`.
    pub name: String,
    /// 1-based line number.
    pub line: usize,
    /// 0-based byte offset of `@`.
    pub byte_offset: usize,
}

/// Indexed `<label>` definitions and `@ref` usages for a Typst document.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TypstLabelIndex {
    /// All `<label>` definitions discovered in source order.
    pub definitions: Vec<TypstLabelDef>,
    /// All `@ref` usages discovered in source order.
    pub references: Vec<TypstRefUsage>,
}

/// Extracts `<label-name>` definitions and `@ref` usages from Typst source while ignoring
/// line comments, quoted strings, and fenced raw code blocks.
#[must_use]
pub fn extract_typst_labels(source: &str) -> TypstLabelIndex {
    let mut index = TypstLabelIndex::default();
    let mut in_raw_block = false;
    let mut line_start_offset = 0usize;

    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            if trimmed.matches("```").count() % 2 == 1 {
                in_raw_block = !in_raw_block;
            }
            line_start_offset += raw_line.len();
            continue;
        }
        if in_raw_block {
            line_start_offset += raw_line.len();
            continue;
        }

        let bytes = raw_line.as_bytes();
        let mut i = 0usize;
        let mut in_str = false;
        let mut escaped = false;

        while i < bytes.len() {
            let b = bytes[i];
            if in_str {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_str = false;
                }
                i += 1;
                continue;
            }

            if b == b'"' {
                in_str = true;
                i += 1;
                continue;
            }
            if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                break;
            }

            if b == b'<' {
                let start = i + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'>' && !bytes[end].is_ascii_whitespace() {
                    end += 1;
                }
                if end < bytes.len()
                    && bytes[end] == b'>'
                    && let Ok(name) = std::str::from_utf8(&bytes[start..end])
                    && is_valid_typst_label_name(name)
                {
                    index.definitions.push(TypstLabelDef {
                        name: name.to_owned(),
                        line: line_no,
                        byte_offset: line_start_offset + i,
                    });
                    i = end + 1;
                    continue;
                }
            }

            if b == b'@' {
                let preceded_by_ident = i > 0
                    && (bytes[i - 1].is_ascii_alphanumeric()
                        || bytes[i - 1] == b'_'
                        || bytes[i - 1] == b'.');
                if !preceded_by_ident {
                    let start = i + 1;
                    let mut end = start;
                    while end < bytes.len() && is_typst_label_byte(bytes[end]) {
                        end += 1;
                    }
                    // Strip trailing sentence punctuation like `.` or `:`.
                    while end > start && matches!(bytes[end - 1], b'.' | b':') {
                        end -= 1;
                    }
                    if end > start
                        && let Ok(name) = std::str::from_utf8(&bytes[start..end])
                        && is_valid_typst_label_name(name)
                    {
                        index.references.push(TypstRefUsage {
                            name: name.to_owned(),
                            line: line_no,
                            byte_offset: line_start_offset + i,
                        });
                        i = end;
                        continue;
                    }
                }
            }

            i += 1;
        }

        line_start_offset += raw_line.len();
    }

    index
}

fn is_typst_label_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.')
}

fn is_valid_typst_label_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes.all(is_typst_label_byte)
}

/// One parsed citation entry from BibTeX (`.bib`) or Hayagriva (`.yml`/`.yaml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibEntry {
    /// Citation key (e.g. `"knuth1984"`).
    pub key: String,
    /// Entry type normalized to lowercase (e.g. `"article"`, `"book"`, `"inproceedings"`).
    pub entry_type: String,
    /// Parsed title field, if present.
    pub title: Option<String>,
    /// Parsed author list split on `" and "` / YAML list items.
    pub authors: Vec<String>,
    /// Publication year or date string, if present.
    pub year: Option<String>,
    /// All raw normalized fields keyed by lowercase field name.
    pub fields: BTreeMap<String, String>,
}

/// Parses BibTeX entries (`@article{key, title={...}, author={...}, year={...}}`) offline
/// for instant citation completion and hover previews.
#[must_use]
pub fn parse_bibtex_entries(bib_source: &str) -> Vec<BibEntry> {
    let mut entries = Vec::new();
    let bytes = bib_source.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'%' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i] != b'@' {
            i += 1;
            continue;
        }
        i += 1;
        let type_start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        let entry_type = bib_source[type_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || !matches!(bytes[i], b'{' | b'(') {
            continue;
        }
        let open_delim = bytes[i];
        let close_delim = if open_delim == b'{' { b'}' } else { b')' };
        i += 1;

        let body_start = i;
        let mut depth = 1usize;
        while i < bytes.len() && depth > 0 {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == open_delim {
                depth += 1;
            } else if bytes[i] == close_delim {
                depth -= 1;
            }
            i += 1;
        }
        if depth != 0 {
            break;
        }
        let body = &bib_source[body_start..i - 1];
        if matches!(entry_type.as_str(), "comment" | "preamble" | "string") || entry_type.is_empty()
        {
            continue;
        }

        let Some((raw_key, raw_fields)) = body.split_once(',') else {
            continue;
        };
        let key = raw_key.trim().to_owned();
        if key.is_empty() {
            continue;
        }

        let fields = parse_bibtex_fields(raw_fields);
        let title = fields.get("title").cloned();
        let authors = fields
            .get("author")
            .map(|a| split_bibtex_authors(a))
            .unwrap_or_default();
        let year = fields.get("year").or_else(|| fields.get("date")).cloned();

        entries.push(BibEntry {
            key,
            entry_type,
            title,
            authors,
            year,
            fields,
        });
    }

    entries
}

fn parse_bibtex_fields(input: &str) -> BTreeMap<String, String> {
    let mut fields = BTreeMap::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-'))
        {
            i += 1;
        }
        let field_name = input[key_start..i].trim().to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            continue;
        }
        i += 1; // skip `=`
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        let value = if bytes[i] == b'{' {
            i += 1;
            let val_start = i;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'{' {
                    depth += 1;
                } else if bytes[i] == b'}' {
                    depth -= 1;
                }
                i += 1;
            }
            let end = if depth == 0 { i - 1 } else { i };
            clean_bibtex_value(&input[val_start..end])
        } else if bytes[i] == b'"' {
            i += 1;
            let val_start = i;
            let mut escaped = false;
            while i < bytes.len() {
                if escaped {
                    escaped = false;
                } else if bytes[i] == b'\\' {
                    escaped = true;
                } else if bytes[i] == b'"' {
                    break;
                }
                i += 1;
            }
            let val = clean_bibtex_value(&input[val_start..i]);
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
            }
            val
        } else {
            let val_start = i;
            while i < bytes.len() && bytes[i] != b',' && bytes[i] != b'}' {
                i += 1;
            }
            clean_bibtex_value(&input[val_start..i])
        };

        if !field_name.is_empty() {
            fields.insert(field_name, value);
        }
    }

    fields
}

fn split_bibtex_authors(raw: &str) -> Vec<String> {
    let lower = raw.to_ascii_lowercase();
    let mut authors = Vec::new();
    let mut start = 0usize;
    while let Some(rel) = lower[start..].find(" and ") {
        let end = start + rel;
        let part = raw[start..end].trim();
        if !part.is_empty() {
            authors.push(part.to_owned());
        }
        start = end + " and ".len();
    }
    let tail = raw[start..].trim();
    if !tail.is_empty() {
        authors.push(tail.to_owned());
    }
    authors
}

fn clean_bibtex_value(raw: &str) -> String {
    let mut unescaped = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('{') => unescaped.push('{'),
                Some('}') => unescaped.push('}'),
                Some(other) => {
                    unescaped.push('\\');
                    unescaped.push(other);
                }
                None => unescaped.push('\\'),
            }
        } else if ch == '{' || ch == '}' {
            // Strip unescaped BibTeX grouping braces.
        } else {
            unescaped.push(ch);
        }
    }
    unescaped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn unquote_yaml_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    if (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
        || (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
    {
        trimmed[1..trimmed.len() - 1].to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn parse_yaml_flow_list(raw: &str) -> Option<Vec<String>> {
    let trimmed = raw.trim();
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?;
    let mut items = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in inner.chars() {
        if let Some(q) = quote {
            if escaped {
                current.push(ch);
                escaped = false;
            } else if q == '"' && ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
        } else {
            match ch {
                '"' | '\'' if current.trim().is_empty() => {
                    current.clear();
                    quote = Some(ch);
                }
                ',' => {
                    let item = current.trim().to_owned();
                    if !item.is_empty() {
                        items.push(item);
                    }
                    current.clear();
                }
                other => current.push(other),
            }
        }
    }

    let last = current.trim().to_owned();
    if !last.is_empty() {
        items.push(last);
    }
    Some(items)
}

/// Parses Hayagriva YAML bibliography entries (`.yml` / `.yaml`) offline for Typst citation lookup.
#[must_use]
pub fn parse_hayagriva_entries(yaml_source: &str) -> Vec<BibEntry> {
    let mut entries: Vec<BibEntry> = Vec::new();
    let mut current: Option<BibEntry> = None;
    let mut field_indent: Option<usize> = None;
    let mut collecting_authors = false;
    let mut author_indent = 0usize;

    for raw_line in yaml_source.lines() {
        let line = raw_line.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        let indent = line.len() - line.trim_start().len();
        if indent == 0 && trimmed.ends_with(':') {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            let key = trimmed
                .trim_end_matches(':')
                .trim()
                .trim_matches('"')
                .to_owned();
            if !key.is_empty() {
                current = Some(BibEntry {
                    key,
                    entry_type: "misc".to_owned(),
                    title: None,
                    authors: Vec::new(),
                    year: None,
                    fields: BTreeMap::new(),
                });
            }
            field_indent = None;
            collecting_authors = false;
            author_indent = 0;
            continue;
        }

        let Some(entry) = current.as_mut() else {
            continue;
        };

        if collecting_authors {
            if indent >= author_indent
                && let Some(item) = trimmed.strip_prefix("- ")
            {
                let author = unquote_yaml_scalar(item);
                if !author.is_empty() {
                    entry.authors.push(author);
                }
                continue;
            }
            if indent <= author_indent {
                collecting_authors = false;
            }
        }

        let top_indent = *field_indent.get_or_insert(indent);
        if indent > top_indent {
            // Nested block (for example `parent:` metadata or structured author maps):
            // do not overwrite top-level `type`, `title`, or `date`.
            continue;
        }

        if let Some((raw_k, raw_v)) = trimmed.split_once(':') {
            let k = raw_k.trim().to_ascii_lowercase();
            let raw_val = raw_v.trim();

            if k == "author" {
                if raw_val.is_empty() {
                    collecting_authors = true;
                    author_indent = indent;
                } else if let Some(list) = parse_yaml_flow_list(raw_val) {
                    collecting_authors = false;
                    if !list.is_empty() {
                        entry.authors.extend(list.iter().cloned());
                        entry.fields.insert(k, list.join(" and "));
                    }
                } else {
                    collecting_authors = false;
                    let v = unquote_yaml_scalar(raw_val);
                    if !v.is_empty() {
                        entry.authors.push(v.clone());
                        entry.fields.insert(k, v);
                    }
                }
                continue;
            }

            collecting_authors = false;
            let v = unquote_yaml_scalar(raw_val);
            match k.as_str() {
                "type" if !v.is_empty() => entry.entry_type = v.to_ascii_lowercase(),
                "title" if !v.is_empty() => {
                    entry.title = Some(v.clone());
                    entry.fields.insert(k, v);
                }
                "date" | "year" if !v.is_empty() => {
                    entry.year = Some(v.clone());
                    entry.fields.insert(k, v);
                }
                _ if !v.is_empty() => {
                    entry.fields.insert(k, v);
                }
                _ => {}
            }
        }
    }

    if let Some(entry) = current {
        entries.push(entry);
    }

    entries
}

// ---------------------------------------------------------------------------
// Speedscope Flamegraph Profiler Exporter
// ---------------------------------------------------------------------------

/// One timed compiler or function evaluation span recorded for `tinymist.profileCurrentFile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileSample {
    /// Frame or function name (e.g. `"typst::layout::page"`).
    pub name: String,
    /// Optional source file path.
    pub file: Option<String>,
    /// Optional 1-based line number.
    pub line: Option<usize>,
    /// Optional 1-based column number.
    pub col: Option<usize>,
    /// Start timestamp in microseconds.
    pub start_us: u64,
    /// End timestamp in microseconds (`end_us >= start_us`).
    pub end_us: u64,
}

#[derive(Serialize)]
struct SpeedscopeFile<'a> {
    #[serde(rename = "$schema")]
    schema: &'static str,
    version: &'static str,
    #[serde(rename = "exporter")]
    exporter: &'static str,
    name: &'a str,
    #[serde(rename = "activeProfileIndex")]
    active_profile_index: usize,
    shared: SpeedscopeShared,
    profiles: Vec<SpeedscopeProfile<'a>>,
}

#[derive(Serialize)]
struct SpeedscopeShared {
    frames: Vec<SpeedscopeFrame>,
}

#[derive(Serialize)]
struct SpeedscopeFrame {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    col: Option<usize>,
}

#[derive(Serialize)]
struct SpeedscopeProfile<'a> {
    #[serde(rename = "type")]
    profile_type: &'static str,
    name: &'a str,
    unit: &'static str,
    #[serde(rename = "startValue")]
    start_value: u64,
    #[serde(rename = "endValue")]
    end_value: u64,
    events: Vec<SpeedscopeEvent>,
}

#[derive(Serialize)]
struct SpeedscopeEvent {
    #[serde(rename = "type")]
    event_type: &'static str,
    frame: usize,
    at: u64,
}

/// Serializes [`ProfileSample`] spans into a valid Speedscope evented flamegraph JSON document.
pub fn export_speedscope_json(
    profile_name: &str,
    samples: &[ProfileSample],
) -> Result<String, serde_json::Error> {
    type FrameKey = (String, Option<String>, Option<usize>, Option<usize>);
    let mut frames: Vec<SpeedscopeFrame> = Vec::new();
    let mut frame_ids: HashMap<FrameKey, usize> = HashMap::new();

    // Tuple: (timestamp, phase, dur_key, sample_order_key, sub_order, event_type, frame_idx)
    // At the same timestamp:
    // - phase 0: close ("C") non-zero spans (shorter duration first, then reverse sample order -> LIFO)
    // - phase 1: open  ("O") non-zero spans (longer duration first, then forward sample order)
    // - phase 2: zero-duration spans emit ("O", sub_order=0) immediately followed by ("C", sub_order=1)
    let mut raw_events: Vec<(u64, u8, u64, usize, u8, &'static str, usize)> =
        Vec::with_capacity(samples.len() * 2);

    let mut min_ts = u64::MAX;
    let mut max_ts = 0u64;

    for (sample_idx, sample) in samples.iter().enumerate() {
        let start = sample.start_us;
        let end = sample.end_us.max(start);
        min_ts = min_ts.min(start);
        max_ts = max_ts.max(end);

        let key = (
            sample.name.clone(),
            sample.file.clone(),
            sample.line,
            sample.col,
        );
        let frame_idx = *frame_ids.entry(key).or_insert_with(|| {
            let idx = frames.len();
            frames.push(SpeedscopeFrame {
                name: sample.name.clone(),
                file: sample.file.clone(),
                line: sample.line,
                col: sample.col,
            });
            idx
        });

        let duration = end - start;
        if duration == 0 {
            raw_events.push((start, 2, 0, sample_idx, 0, "O", frame_idx));
            raw_events.push((end, 2, 0, sample_idx, 1, "C", frame_idx));
        } else {
            // Open: longer spans sort first; ties preserve sample order.
            raw_events.push((start, 1, u64::MAX - duration, sample_idx, 0, "O", frame_idx));
            // Close: shorter spans sort first; ties close in exact reverse open order (LIFO).
            raw_events.push((end, 0, duration, usize::MAX - sample_idx, 0, "C", frame_idx));
        }
    }

    raw_events.sort_by_key(|&(ts, phase, dur_key, order_key, sub_order, _, _)| {
        (ts, phase, dur_key, order_key, sub_order)
    });

    let events: Vec<SpeedscopeEvent> = raw_events
        .into_iter()
        .map(|(at, _, _, _, _, event_type, frame)| SpeedscopeEvent {
            event_type,
            frame,
            at,
        })
        .collect();

    let start_value = if samples.is_empty() { 0 } else { min_ts };
    let end_value = if samples.is_empty() { 0 } else { max_ts };

    let doc = SpeedscopeFile {
        schema: "https://www.speedscope.app/file-format-schema.json",
        version: "0.0.1",
        exporter: "ecclesia-typst",
        name: profile_name,
        active_profile_index: 0,
        shared: SpeedscopeShared { frames },
        profiles: vec![SpeedscopeProfile {
            profile_type: "evented",
            name: profile_name,
            unit: "microseconds",
            start_value,
            end_value,
            events,
        }],
    };

    serde_json::to_string_pretty(&doc)
}

// ---------------------------------------------------------------------------
// Typst Universe & @local Package Spec Parser + Offline Cache Resolver
// ---------------------------------------------------------------------------

/// Errors returned when parsing a Typst `@namespace/name:major.minor.patch` package spec.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PackageSpecError {
    /// Package spec did not start with `@`.
    #[error("package spec must start with `@`: `{0}`")]
    MissingAtPrefix(String),
    /// Package spec was missing `/` separating namespace and package name.
    #[error("package spec missing `/` namespace separator: `{0}`")]
    MissingNamespaceSeparator(String),
    /// Package spec was missing `:version`.
    #[error("package spec missing `:version` suffix: `{0}`")]
    MissingVersionSeparator(String),
    /// Namespace or package name contained invalid characters.
    #[error("invalid package identifier `{0}`")]
    InvalidIdentifier(String),
    /// Version was not valid `major.minor.patch`.
    #[error("invalid semantic version `{0}` (expected major.minor.patch)")]
    InvalidVersion(String),
}

/// Errors returned when checking outbound Typst Universe download permissions via [`NetGate`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PackageDownloadError {
    /// Outbound download was blocked by [`NetGate`] (for example, Air-Gapped Offline Mode).
    #[error("package download blocked by NetGate: {0}")]
    GateBlocked(#[from] NetGateError),
}

/// Namespace of a Typst package specification.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PackageNamespace {
    /// Official Typst Universe registry (`@preview`).
    Preview,
    /// User-local offline package directory (`@local`).
    Local,
    /// Custom enterprise or self-hosted namespace.
    Custom(String),
}

impl PackageNamespace {
    /// Canonical lowercase namespace string (e.g. `"preview"`, `"local"`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Preview => "preview",
            Self::Local => "local",
            Self::Custom(s) => s.as_str(),
        }
    }
}

/// Strict three-component semantic version (`major.minor.patch`) required by Typst packages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PackageVersion {
    /// Major version component.
    pub major: u32,
    /// Minor version component.
    pub minor: u32,
    /// Patch version component.
    pub patch: u32,
}

impl fmt::Display for PackageVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Parsed Typst package specification (e.g. `@preview/touying:0.6.1`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PackageSpec {
    /// Package namespace (`@preview`, `@local`, or custom).
    pub namespace: PackageNamespace,
    /// Package name (e.g. `"touying"`).
    pub name: String,
    /// Exact semantic version.
    pub version: PackageVersion,
}

impl PackageSpec {
    /// Parses a Typst package specification such as `"@preview/touying:0.6.1"`.
    pub fn parse(spec: &str) -> Result<Self, PackageSpecError> {
        let trimmed = spec.trim();
        let Some(rest) = trimmed.strip_prefix('@') else {
            return Err(PackageSpecError::MissingAtPrefix(trimmed.to_owned()));
        };
        let Some((raw_ns, name_and_ver)) = rest.split_once('/') else {
            return Err(PackageSpecError::MissingNamespaceSeparator(
                trimmed.to_owned(),
            ));
        };
        let Some((raw_name, raw_ver)) = name_and_ver.split_once(':') else {
            return Err(PackageSpecError::MissingVersionSeparator(
                trimmed.to_owned(),
            ));
        };

        if !is_valid_pkg_ident(raw_ns) {
            return Err(PackageSpecError::InvalidIdentifier(raw_ns.to_owned()));
        }
        if !is_valid_pkg_ident(raw_name) {
            return Err(PackageSpecError::InvalidIdentifier(raw_name.to_owned()));
        }

        let mut parts = raw_ver.split('.');
        let major = parts
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(|| PackageSpecError::InvalidVersion(raw_ver.to_owned()))?;
        let minor = parts
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(|| PackageSpecError::InvalidVersion(raw_ver.to_owned()))?;
        let patch = parts
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(|| PackageSpecError::InvalidVersion(raw_ver.to_owned()))?;
        if parts.next().is_some() {
            return Err(PackageSpecError::InvalidVersion(raw_ver.to_owned()));
        }

        let namespace = match raw_ns {
            "preview" => PackageNamespace::Preview,
            "local" => PackageNamespace::Local,
            other => PackageNamespace::Custom(other.to_owned()),
        };

        Ok(Self {
            namespace,
            name: raw_name.to_owned(),
            version: PackageVersion {
                major,
                minor,
                patch,
            },
        })
    }

    /// Relative cache directory layout used by Typst (`<namespace>/<name>/<version>`).
    #[must_use]
    pub fn relative_cache_path(&self) -> PathBuf {
        PathBuf::from(self.namespace.as_str())
            .join(&self.name)
            .join(self.version.to_string())
    }

    /// Resolves this package inside a local offline package cache root directory.
    #[must_use]
    pub fn resolve_in_cache(&self, cache_root: &Path) -> PathBuf {
        cache_root.join(self.relative_cache_path())
    }

    /// Returns the official Typst Universe tarball download URL for `@preview` packages,
    /// or `None` for `@local` / custom offline namespaces.
    #[must_use]
    pub fn universe_tarball_url(&self) -> Option<String> {
        match self.namespace {
            PackageNamespace::Preview => Some(format!(
                "https://packages.typst.org/preview/{}-{}.tar.gz",
                self.name, self.version
            )),
            PackageNamespace::Local | PackageNamespace::Custom(_) => None,
        }
    }

    /// Checks whether downloading this package from Typst Universe is permitted by [`NetGate`].
    ///
    /// Returns `Ok(None)` for `@local` packages (never requires network access) and
    /// `Err(PackageDownloadError::GateBlocked(_))` when Air-Gapped Offline Mode blocks `@preview`.
    pub fn check_download_allowed(
        &self,
        gate: &NetGate,
    ) -> Result<Option<String>, PackageDownloadError> {
        let Some(url) = self.universe_tarball_url() else {
            return Ok(None);
        };
        let allowlist = ["packages.typst.org"];
        gate.check_url(&url, "typst:universe", Some(&allowlist))?;
        Ok(Some(url))
    }
}

impl fmt::Display for PackageSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "@{}/{}:{}",
            self.namespace.as_str(),
            self.name,
            self.version
        )
    }
}

fn is_valid_pkg_ident(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
mod tests {
    use ecclesia_net::NetworkMode;

    use super::*;

    #[test]
    fn symbol_catalog_has_over_80_symbols_and_context_aware_insert() {
        let catalog = typst_symbol_catalog();
        assert!(catalog.len() >= 80);

        let hits = search_symbols("arrow.r", 5);
        assert_eq!(hits[0].typst_name, "arrow.r");
        assert_eq!(
            format_symbol_insert(hits[0], InsertContext::Math),
            "arrow.r"
        );
        assert_eq!(
            format_symbol_insert(hits[0], InsertContext::Markup),
            "#sym.arrow.r"
        );
    }

    #[test]
    fn expanded_symbol_catalog_covers_all_10_categories_with_unique_names() {
        let catalog = typst_symbol_catalog();
        assert!(
            catalog.len() >= 240,
            "expected >= 240 Typst symbols, got {}",
            catalog.len()
        );

        let mut seen = std::collections::HashSet::new();
        for sym in catalog {
            assert!(
                seen.insert(sym.typst_name),
                "duplicate symbol typst_name: `{}`",
                sym.typst_name
            );
            assert!(!sym.unicode.is_empty());
            assert!(!sym.description.is_empty());
        }

        assert_eq!(SYMBOL_CATEGORIES.len(), 10);
        assert_eq!(symbols_by_category("All").len(), catalog.len());

        let mut category_sum = 0usize;
        for category in SYMBOL_CATEGORIES {
            let group = symbols_by_category(category);
            assert!(
                !group.is_empty(),
                "expected non-empty symbol list for category `{category}`"
            );
            category_sum += group.len();
        }
        assert_eq!(category_sum, catalog.len());
    }

    #[test]
    fn offline_stroke_classifier_recognizes_drawn_symbols() {
        // Draw a right arrow (horizontal shaft + right chevron).
        let drawn_arrow = vec![
            vec![(10.0, 50.0), (50.0, 50.0), (92.0, 50.0)],
            vec![(68.0, 22.0), (95.0, 50.0), (68.0, 78.0)],
        ];
        let arrow_matches = classify_handwritten_strokes(&drawn_arrow, 3);
        assert_eq!(arrow_matches.len(), 3);
        assert_eq!(arrow_matches[0].symbol.typst_name, "arrow.r");
        assert!(arrow_matches[0].confidence > 0.7);

        // Draw an integral S-curve.
        let drawn_integral = vec![vec![
            (78.0, 10.0),
            (58.0, 8.0),
            (50.0, 32.0),
            (50.0, 70.0),
            (40.0, 92.0),
            (22.0, 90.0),
        ]];
        let int_matches = classify_handwritten_strokes(&drawn_integral, 3);
        assert_eq!(int_matches[0].symbol.typst_name, "integral");
    }

    #[test]
    fn formats_dropped_assets_by_extension_with_relative_paths() {
        let doc_dir = Path::new("/proj/chapters");
        assert_eq!(
            format_dropped_asset(
                Path::new("/proj/assets/fig1.png"),
                doc_dir,
                InsertContext::Markup
            ),
            r#"#image("../assets/fig1.png")"#
        );
        assert_eq!(
            format_dropped_asset(
                Path::new("/proj/chapters/sub.typ"),
                doc_dir,
                InsertContext::Markup
            ),
            r#"#include "sub.typ""#
        );
        assert_eq!(
            format_dropped_asset(Path::new("/proj/refs.bib"), doc_dir, InsertContext::Markup),
            r#"#bibliography("../refs.bib")"#
        );
        assert_eq!(
            format_dropped_asset(
                Path::new("/proj/data/results.csv"),
                doc_dir,
                InsertContext::Markup
            ),
            r#"#csv("../data/results.csv")"#
        );
        assert_eq!(
            format_dropped_asset(
                Path::new("/proj/data/meta.json"),
                doc_dir,
                InsertContext::Markup
            ),
            r#"#json("../data/meta.json")"#
        );
    }

    #[test]
    fn extracts_outline_labels_bibtex_and_hayagriva() {
        let doc = r#"
= Introduction <sec:intro>
See @sec:intro and @knuth1984 for details. Email user@example.com is ignored.
```typst
= Ignored Heading <ignored>
```
== Methodology <sec:method>
"#;
        let outline = extract_typst_outline(doc);
        assert_eq!(outline.len(), 2);
        assert_eq!(outline[0].level, 1);
        assert_eq!(outline[0].title, "Introduction");
        assert_eq!(outline[1].level, 2);
        assert_eq!(outline[1].title, "Methodology");

        let labels = extract_typst_labels(doc);
        assert_eq!(labels.definitions.len(), 2);
        assert_eq!(labels.definitions[0].name, "sec:intro");
        assert_eq!(labels.references.len(), 2);
        assert_eq!(labels.references[0].name, "sec:intro");
        assert_eq!(labels.references[1].name, "knuth1984");

        let bib = r#"
@book{knuth1984,
  title = {The {TeX}book},
  author = {Donald E. Knuth and Co Author},
  year = {1984},
}
"#;
        let parsed_bib = parse_bibtex_entries(bib);
        assert_eq!(parsed_bib.len(), 1);
        assert_eq!(parsed_bib[0].key, "knuth1984");
        assert_eq!(parsed_bib[0].title.as_deref(), Some("The TeXbook"));
        assert_eq!(parsed_bib[0].authors, vec!["Donald E. Knuth", "Co Author"]);
        assert_eq!(parsed_bib[0].year.as_deref(), Some("1984"));

        let hayagriva = r#"
typst-paper:
  type: article
  title: "Composable Typesetting"
  author:
    - "Laurenz Mädje"
  date: 2022
"#;
        let parsed_yaml = parse_hayagriva_entries(hayagriva);
        assert_eq!(parsed_yaml.len(), 1);
        assert_eq!(parsed_yaml[0].key, "typst-paper");
        assert_eq!(
            parsed_yaml[0].title.as_deref(),
            Some("Composable Typesetting")
        );
    }

    #[test]
    fn exports_valid_speedscope_json_and_resolves_package_specs() {
        let samples = vec![
            ProfileSample {
                name: "compile".to_owned(),
                file: Some("main.typ".to_owned()),
                line: Some(1),
                col: Some(1),
                start_us: 0,
                end_us: 1000,
            },
            ProfileSample {
                name: "layout".to_owned(),
                file: Some("main.typ".to_owned()),
                line: Some(10),
                col: Some(1),
                start_us: 200,
                end_us: 800,
            },
        ];
        let json = export_speedscope_json("main.typ", &samples).unwrap();
        let val: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(val["version"], "0.0.1");
        assert_eq!(val["profiles"][0]["type"], "evented");
        assert_eq!(val["profiles"][0]["events"].as_array().unwrap().len(), 4);

        let spec = PackageSpec::parse("@preview/touying:0.6.1").unwrap();
        assert_eq!(
            spec.relative_cache_path(),
            PathBuf::from("preview").join("touying").join("0.6.1")
        );
        assert_eq!(
            spec.resolve_in_cache(Path::new("/cache")),
            PathBuf::from("/cache/preview/touying/0.6.1")
        );

        let offline_gate = NetGate::new(NetworkMode::Offline);
        assert!(spec.check_download_allowed(&offline_gate).is_err());

        let online_gate = NetGate::new(NetworkMode::Online);
        assert_eq!(
            spec.check_download_allowed(&online_gate)
                .unwrap()
                .as_deref(),
            Some("https://packages.typst.org/preview/touying-0.6.1.tar.gz")
        );

        let local = PackageSpec::parse("@local/my-pkg:1.0.0").unwrap();
        assert_eq!(local.check_download_allowed(&offline_gate).unwrap(), None);
    }

    #[test]
    fn speedscope_emits_valid_lifo_stack_for_zero_duration_and_equal_boundaries() {
        let samples = vec![
            ProfileSample {
                name: "outer".to_owned(),
                file: None,
                line: None,
                col: None,
                start_us: 0,
                end_us: 100,
            },
            ProfileSample {
                name: "same_bounds_inner".to_owned(),
                file: None,
                line: None,
                col: None,
                start_us: 0,
                end_us: 100,
            },
            ProfileSample {
                name: "instant".to_owned(),
                file: None,
                line: None,
                col: None,
                start_us: 50,
                end_us: 50,
            },
            ProfileSample {
                name: "instant_at_end".to_owned(),
                file: None,
                line: None,
                col: None,
                start_us: 100,
                end_us: 100,
            },
        ];
        let json = export_speedscope_json("lifo-test", &samples).unwrap();
        let val: serde_json::Value = serde_json::from_str(&json).unwrap();
        let events = val["profiles"][0]["events"].as_array().unwrap();
        assert_eq!(events.len(), 8);

        // Verify strict LIFO stack discipline and monotonic timestamps.
        let mut stack: Vec<u64> = Vec::new();
        let mut last_at = 0u64;
        for ev in events {
            let at = ev["at"].as_u64().unwrap();
            assert!(at >= last_at);
            last_at = at;
            let frame = ev["frame"].as_u64().unwrap();
            match ev["type"].as_str().unwrap() {
                "O" => stack.push(frame),
                "C" => assert_eq!(
                    stack.pop(),
                    Some(frame),
                    "speedscope close event violated LIFO stack order"
                ),
                other => panic!("unexpected event type `{other}`"),
            }
        }
        assert!(stack.is_empty());
    }

    #[test]
    fn hayagriva_preserves_top_level_fields_with_nested_parent_and_flow_authors() {
        let yaml = r#"
paper2024:
  type: article
  title: "Primary Article Title"
  author: ["Alice Smith", "Bob, Jr."]
  date: 2024
  parent:
    type: periodical
    title: "Journal of Something"
    date: 1999
"#;
        let parsed = parse_hayagriva_entries(yaml);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].key, "paper2024");
        assert_eq!(parsed[0].entry_type, "article");
        assert_eq!(parsed[0].title.as_deref(), Some("Primary Article Title"));
        assert_eq!(parsed[0].year.as_deref(), Some("2024"));
        assert_eq!(parsed[0].authors, vec!["Alice Smith", "Bob, Jr."]);
    }

    #[test]
    fn bibtex_skips_comments_respects_escaped_braces_and_splits_authors_case_insensitively() {
        let bib = r#"
% @article{commented_out, title = {Should Be Ignored}, author = {Nobody}, year = {2000}}
@inproceedings{smith2025,
  title = {Sets \{1, 2\} and {TeX} Escapes},
  author = {Alice Smith AND Bob Jones And Carol Lee},
  year = {2025},
}
"#;
        let parsed = parse_bibtex_entries(bib);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].key, "smith2025");
        assert_eq!(
            parsed[0].title.as_deref(),
            Some("Sets {1, 2} and TeX Escapes")
        );
        assert_eq!(
            parsed[0].authors,
            vec!["Alice Smith", "Bob Jones", "Carol Lee"]
        );
        assert_eq!(parsed[0].year.as_deref(), Some("2025"));
    }
}
