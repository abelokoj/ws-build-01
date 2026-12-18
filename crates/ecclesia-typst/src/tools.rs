//! Typst author productivity tools:
//! - Complete live Typst 0.15.1 `sym.*` symbol catalog across all 26 official Tinymist categories
//! - Pure-Rust offline Detypify-style k-NN resampled stroke handwriting classifier
//! - Smart drag-and-drop & paste asset formatting (`#image`, `#include`, `#bibliography`, `#csv`, etc.)
//! - Typst outline, `<label>` / `@ref`, and BibTeX / Hayagriva citation indexers
//! - Speedscope flamegraph JSON profiler exporter (`tinymist.profileCurrentFile`)
//! - Typst Universe (`@preview`) and `@local` package spec parser & offline cache resolver

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use ecclesia_net::{NetGate, NetGateError};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use typst::foundations::{Scope, Value};

use crate::in_process::shared_library;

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

/// Official Tinymist logical grouping of entries in the built-in Typst `sym.*` symbol catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SymbolCategory {
    /// Invisible format and control picture symbols (`wj`, `zwj`, `control.*`).
    Control,
    /// Whitespace symbols (`space`, `space.nobreak`, `space.quad`, ...).
    Space,
    /// Delimiters and brackets (`paren.*`, `brace.*`, `bracket.*`, `chevron.*`, `floor.*`, `ceil.*`, ...).
    Delimiter,
    /// Punctuation and editorial symbols (`amp`, `ast`, `colon`, `dagger`, `dash.*`, `dots.*`, `tilde.*`, ...).
    Punctuation,
    /// Accents, quotes, and primes (`acute`, `breve`, `caron`, `hat`, `diaer`, `grave`, `macron`, `quote.*`, `prime.*`).
    Accent,
    /// Arithmetic operators (`plus.*`, `minus.*`, `div.*`, `times.*`, `ratio`).
    Arithmetic,
    /// Order and equivalence relations (`eq.*`, `gt.*`, `lt.*`, `approx.*`, `prec.*`, `succ.*`, `equiv.*`, ...).
    Relation,
    /// Set theory symbols (`emptyset.*`, `nothing.*`, `without`, `complement`, `in.*`, `subset.*`, `supset.*`, `union.*`, `inter.*`).
    SetTheory,
    /// Calculus and analysis operators (`infinity.*`, `oo`, `partial`, `gradient`, `nabla`, `sum.*`, `product.*`, `integral.*`, `laplace`).
    Calculus,
    /// Logic connectives and quantifiers (`forall`, `exists.*`, `top`, `bot`, `not`, `and.*`, `or.*`, `xor.*`, `models`, `forces.*`, `therefore`, `because`, `qed`).
    Logic,
    /// Function and category theory symbols (`mapsto.*`, `mapsfrom.*`, `compose.*`, `convolve.*`, `multimap.*`).
    FunctionAndCategory,
    /// Combinatorial game theory symbols (`tiny`, `miny`).
    GameTheory,
    /// Number theory symbols (`divides.*`).
    NumberTheory,
    /// Algebra symbols (`wreath`).
    Algebra,
    /// Geometric angles and parallelism (`angle.*`, `angzarr`, `parallel.*`, `perp.*`).
    Geometry,
    /// Astronomical and planetary symbols (`earth`, `jupiter`, `mars`, `mercury`, `neptune`, `saturn`, `sun`, `uranus`, `venus`).
    Astronomical,
    /// World currency symbols (`afghani`, `baht`, `bitcoin`, `dollar`, `euro`, `naira`, `pound`, `rupee.*`, `yen`, ...).
    Currency,
    /// Musical notation symbols (`note.*`, `rest.*`, `natural.*`, `flat.*`, `sharp.*`).
    Music,
    /// Geometric shapes (`bullet.*`, `circle.*`, `ellipse.*`, `triangle.*`, `square.*`, `rect.*`, `penta.*`, `hexa.*`, `diamond.*`, `lozenge.*`, `parallelogram.*`, `star.*`).
    Shape,
    /// Arrows, harpoons, and tacks (`arrow.*`, `arrows.*`, `arrowhead.*`, `harpoon.*`, `harpoons.*`, `tack.*`).
    Arrow,
    /// Lowercase and uppercase Greek letters (`alpha`..`zeta`, `Alpha`..`Zeta`, `digamma`, `Digamma`).
    Greek,
    /// Cyrillic letters (`sha`, `Sha`).
    Cyrillic,
    /// Hebrew letters (`aleph`, `beth`, `gimel`, `daleth`).
    Hebrew,
    /// Double-struck blackboard bold letters (`AA`..`ZZ`).
    DoubleStruck,
    /// Dice, error bars, gender, and keyboard symbols (`die.*`, `errorbar.*`, `gender.*`, `spacebar`).
    Miscellany,
    /// Miscellaneous technical, editorial, letterlike, and card-suit symbols.
    Misc,
}

impl SymbolCategory {
    /// Human-readable lowercase category label used in search and UI filtering.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Space => "space",
            Self::Delimiter => "delimiter",
            Self::Punctuation => "punctuation",
            Self::Accent => "accent",
            Self::Arithmetic => "arithmetic",
            Self::Relation => "relation",
            Self::SetTheory => "set theory",
            Self::Calculus => "calculus",
            Self::Logic => "logic",
            Self::FunctionAndCategory => "function & category",
            Self::GameTheory => "game theory",
            Self::NumberTheory => "number theory",
            Self::Algebra => "algebra",
            Self::Geometry => "geometry",
            Self::Astronomical => "astronomical",
            Self::Currency => "currency",
            Self::Music => "music",
            Self::Shape => "shape",
            Self::Arrow => "arrow",
            Self::Greek => "greek",
            Self::Cyrillic => "cyrillic",
            Self::Hebrew => "hebrew",
            Self::DoubleStruck => "double struck",
            Self::Miscellany => "miscellany",
            Self::Misc => "miscellaneous",
        }
    }

    /// Canonical Tinymist UI symbol picker category name matching [`SYMBOL_CATEGORIES`].
    #[must_use]
    pub const fn ui_category(&self) -> &'static str {
        match self {
            Self::Control => "Control",
            Self::Space => "Space",
            Self::Delimiter => "Delimiters",
            Self::Punctuation => "Punctuations",
            Self::Accent => "Accents",
            Self::Arithmetic => "Arithmetic",
            Self::Relation => "Relations",
            Self::SetTheory => "Set Theory",
            Self::Calculus => "Calculus",
            Self::Logic => "Logic",
            Self::FunctionAndCategory => "Function & Category",
            Self::GameTheory => "Game Theory",
            Self::NumberTheory => "Number Theory",
            Self::Algebra => "Algebra",
            Self::Geometry => "Geometry",
            Self::Astronomical => "Astronomical",
            Self::Currency => "Currency",
            Self::Music => "Music",
            Self::Shape => "Shapes",
            Self::Arrow => "Arrows",
            Self::Greek => "Greek",
            Self::Cyrillic => "Cyrillic",
            Self::Hebrew => "Hebrew",
            Self::DoubleStruck => "Double Struck",
            Self::Miscellany => "Miscellany",
            Self::Misc => "Miscellaneous",
        }
    }
}

/// Ordered list of all 26 official VS Code Tinymist Symbol View categories.
pub const SYMBOL_CATEGORIES: [&str; 26] = [
    "Control",
    "Space",
    "Delimiters",
    "Punctuations",
    "Accents",
    "Arithmetic",
    "Relations",
    "Set Theory",
    "Calculus",
    "Logic",
    "Function & Category",
    "Game Theory",
    "Number Theory",
    "Algebra",
    "Geometry",
    "Astronomical",
    "Currency",
    "Music",
    "Shapes",
    "Arrows",
    "Greek",
    "Cyrillic",
    "Hebrew",
    "Double Struck",
    "Miscellany",
    "Miscellaneous",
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

static SYMBOL_CATALOG: OnceLock<Vec<SymbolEntry>> = OnceLock::new();

fn build_typst_symbol_catalog() -> Vec<SymbolEntry> {
    let lib = shared_library();
    let sym_binding = match lib.std.read() {
        Value::Module(std_mod) => std_mod.scope().get("sym"),
        _ => None,
    }
    .or_else(|| lib.global.scope().get("sym"));

    let mut entries = Vec::with_capacity(1280);
    if let Some(binding) = sym_binding
        && let Value::Module(sym_mod) = binding.read()
    {
        populate_sym_scope(sym_mod.scope(), "", None, &mut entries);
    }

    entries.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.typst_name.cmp(b.typst_name))
    });
    entries.shrink_to_fit();
    entries
}

fn populate_sym_scope(
    scope: &Scope,
    prefix: &str,
    top_level: Option<&str>,
    out: &mut Vec<SymbolEntry>,
) {
    for (name, binding) in scope.iter() {
        if binding.deprecation().is_some() {
            continue;
        }
        let full_base = if prefix.is_empty() {
            name.as_str().to_owned()
        } else {
            format!("{prefix}.{name}")
        };
        let root_ident = top_level.unwrap_or(name.as_str());

        match binding.read() {
            Value::Symbol(sym) => {
                let category = classify_symbol_category(root_ident);
                for (modifiers, value_str, deprecation) in sym.variants() {
                    if deprecation.is_some() {
                        continue;
                    }
                    let mod_str = modifiers.as_str();
                    let typst_name_owned = if mod_str.is_empty() {
                        full_base.clone()
                    } else {
                        format!("{full_base}.{mod_str}")
                    };
                    let reference_strokes = reference_strokes_for(&typst_name_owned);
                    let description: &'static str =
                        if let Some(curated) = curated_symbol_description(&typst_name_owned) {
                            curated
                        } else {
                            Box::leak(
                                synthesize_symbol_description(&typst_name_owned, category)
                                    .into_boxed_str(),
                            )
                        };
                    // One-time process-lifetime interning inside OnceLock preserves the &'static str API.
                    let typst_name: &'static str = Box::leak(typst_name_owned.into_boxed_str());
                    let unicode: &'static str = Box::leak(value_str.to_owned().into_boxed_str());
                    out.push(SymbolEntry {
                        typst_name,
                        unicode,
                        category,
                        description,
                        reference_strokes,
                    });
                }
            }
            Value::Module(sub_mod) => {
                populate_sym_scope(sub_mod.scope(), &full_base, Some(root_ident), out);
            }
            _ => {}
        }
    }
}

fn classify_symbol_category(root_ident: &str) -> SymbolCategory {
    if is_double_struck_ident(root_ident) {
        return SymbolCategory::DoubleStruck;
    }
    match root_ident {
        "wj" | "zwj" | "zwnj" | "zws" | "lrm" | "rlm" | "control" => SymbolCategory::Control,
        "space" => SymbolCategory::Space,
        "paren" | "brace" | "bracket" | "shell" | "bag" | "mustache" | "bar" | "fence"
        | "chevron" | "ceil" | "floor" | "corner" => SymbolCategory::Delimiter,
        "amp" | "ast" | "at" | "backslash" | "co" | "colon" | "comma" | "dagger" | "dash"
        | "underscore" | "dot" | "excl" | "quest" | "interrobang" | "hash" | "hyph" | "numero"
        | "percent" | "permille" | "permyriad" | "pilcrow" | "section" | "semi" | "slash"
        | "dots" | "tilde" => SymbolCategory::Punctuation,
        "acute" | "breve" | "caret" | "caron" | "hat" | "diaer" | "grave" | "macron" | "quote"
        | "prime" | "ring" | "cedilla" | "ogonek" => SymbolCategory::Accent,
        "plus" | "minus" | "div" | "times" | "ratio" => SymbolCategory::Arithmetic,
        "eq" | "gt" | "lt" | "approx" | "prec" | "succ" | "equiv" | "smt" | "lat" | "prop"
        | "original" | "image" | "asymp" => SymbolCategory::Relation,
        "emptyset" | "nothing" | "without" | "complement" | "in" | "subset" | "supset"
        | "union" | "inter" | "sect" => SymbolCategory::SetTheory,
        "infinity" | "oo" | "diff" | "partial" | "gradient" | "nabla" | "sum" | "product"
        | "integral" | "laplace" | "sqrt" | "root" => SymbolCategory::Calculus,
        "forall" | "exists" | "top" | "bot" | "not" | "and" | "or" | "xor" | "models"
        | "forces" | "therefore" | "because" | "qed" => SymbolCategory::Logic,
        "mapsto" | "mapsfrom" | "compose" | "convolve" | "multimap" => {
            SymbolCategory::FunctionAndCategory
        }
        "tiny" | "miny" => SymbolCategory::GameTheory,
        "divides" => SymbolCategory::NumberTheory,
        "wreath" => SymbolCategory::Algebra,
        "angle" | "angzarr" | "parallel" | "perp" => SymbolCategory::Geometry,
        "earth" | "jupiter" | "mars" | "mercury" | "neptune" | "saturn" | "sun" | "uranus"
        | "venus" => SymbolCategory::Astronomical,
        "afghani" | "baht" | "bitcoin" | "cedi" | "cent" | "currency" | "dollar" | "dong"
        | "dorome" | "dram" | "euro" | "franc" | "guarani" | "hryvnia" | "kip" | "lari"
        | "lira" | "manat" | "naira" | "pataca" | "peso" | "pound" | "riel" | "riyal" | "ruble"
        | "rupee" | "shekel" | "som" | "taka" | "taman" | "tenge" | "togrog" | "won" | "yen"
        | "yuan" => SymbolCategory::Currency,
        "note" | "rest" | "natural" | "flat" | "sharp" => SymbolCategory::Music,
        "bullet" | "circle" | "ellipse" | "triangle" | "square" | "rect" | "penta" | "hexa"
        | "diamond" | "lozenge" | "parallelogram" | "star" => SymbolCategory::Shape,
        "arrow" | "arrows" | "arrowhead" | "harpoon" | "harpoons" | "tack" => SymbolCategory::Arrow,
        "alpha" | "beta" | "chi" | "delta" | "digamma" | "epsilon" | "eta" | "gamma" | "iota"
        | "kappa" | "lambda" | "mu" | "nu" | "omega" | "omicron" | "phi" | "pi" | "psi" | "rho"
        | "sigma" | "tau" | "theta" | "upsilon" | "xi" | "zeta" | "kai" | "Alpha" | "Beta"
        | "Chi" | "Delta" | "Digamma" | "Epsilon" | "Eta" | "Gamma" | "Iota" | "Kappa"
        | "Lambda" | "Mu" | "Nu" | "Omega" | "Omicron" | "Phi" | "Pi" | "Psi" | "Rho" | "Sigma"
        | "Tau" | "Theta" | "Upsilon" | "Xi" | "Zeta" => SymbolCategory::Greek,
        "sha" | "Sha" => SymbolCategory::Cyrillic,
        "aleph" | "alef" | "beth" | "bet" | "gimel" | "gimmel" | "daleth" | "dalet" | "shin" => {
            SymbolCategory::Hebrew
        }
        "die" | "errorbar" | "gender" | "keyboard" | "spacebar" => SymbolCategory::Miscellany,
        _ => SymbolCategory::Misc,
    }
}

fn is_double_struck_ident(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_uppercase() && bytes[0] == bytes[1]
}

fn reference_strokes_for(typst_name: &str) -> &'static [&'static [(f32, f32)]] {
    match typst_name {
        "alpha" => ST_ALPHA,
        "beta" => ST_BETA,
        "gamma" => ST_GAMMA,
        "delta" => ST_DELTA,
        "epsilon" => ST_EPSILON,
        "zeta" => ST_ZETA,
        "eta" => ST_ETA,
        "theta" => ST_THETA,
        "iota" => ST_IOTA,
        "kappa" => ST_KAPPA,
        "lambda" => ST_LAMBDA,
        "mu" => ST_MU,
        "nu" => ST_NU,
        "xi" => ST_XI,
        "pi" => ST_PI,
        "rho" => ST_RHO,
        "sigma" => ST_SIGMA_LOWER,
        "tau" => ST_TAU,
        "upsilon" => ST_UPSILON,
        "phi" => ST_PHI,
        "chi" => ST_CHI,
        "psi" => ST_PSI,
        "omega" => ST_OMEGA_LOWER,
        "Gamma" => ST_GAMMA_UPPER,
        "Delta" => ST_DELTA_UPPER,
        "Theta" => ST_THETA_UPPER,
        "Lambda" => ST_LAMBDA_UPPER,
        "Xi" => ST_XI_UPPER,
        "Pi" => ST_PI_UPPER,
        "Sigma" => ST_SIGMA_UPPER,
        "Phi" => ST_PHI_UPPER,
        "Psi" => ST_PSI_UPPER,
        "Omega" => ST_OMEGA_UPPER,
        "arrow.r" => ST_ARROW_R,
        "arrow.l" => ST_ARROW_L,
        "arrow.t" => ST_ARROW_T,
        "arrow.b" => ST_ARROW_B,
        "arrow.l.r" => ST_ARROW_LR,
        "arrow.r.double" => ST_ARROW_R_DOUBLE,
        "arrow.l.double" => ST_ARROW_L_DOUBLE,
        "arrow.l.r.double" => ST_ARROW_LR_DOUBLE,
        "arrow.r.bar" => ST_ARROW_R_BAR,
        "arrow.tr" => ST_ARROW_TR,
        "arrow.br" => ST_ARROW_BR,
        "arrow.r.hook" => ST_ARROW_R_HOOK,
        "plus.minus" => ST_PLUS_MINUS,
        "minus.plus" => ST_MINUS_PLUS,
        "times" => ST_TIMES,
        "div" => ST_DIV,
        "dot.op" => ST_DOT_OP,
        "plus.o" => ST_PLUS_CIRCLE,
        "times.o" => ST_TIMES_CIRCLE,
        "star.op" => ST_STAR_OP,
        "compose" => ST_COMPOSE,
        "lt.eq" => ST_LT_EQ,
        "gt.eq" => ST_GT_EQ,
        "eq.not" => ST_EQ_NOT,
        "approx" => ST_APPROX,
        "equiv" => ST_EQUIV,
        "tilde.op" => ST_TILDE_OP,
        "tilde.equiv" => ST_TILDE_EQ,
        "prop" => ST_PROP,
        "prec" => ST_PREC,
        "succ" => ST_SUCC,
        "forall" => ST_FORALL,
        "exists" => ST_EXISTS,
        "and" => ST_AND,
        "or" => ST_OR,
        "not" => ST_NOT,
        "tack.r" => ST_TACK_R,
        "models" => ST_MODELS,
        "bot" => ST_BOT,
        "top" => ST_TOP,
        "in" => ST_IN,
        "in.not" => ST_IN_NOT,
        "subset" => ST_SUBSET,
        "subset.eq" => ST_SUBSET_EQ,
        "supset" => ST_SUPSET,
        "union" => ST_UNION,
        "inter" => ST_SECT,
        "emptyset" => ST_EMPTYSET,
        "integral" => ST_INTEGRAL,
        "integral.cont" => ST_INTEGRAL_CONT,
        "sum" => ST_SUM,
        "product" => ST_PRODUCT,
        "partial" => ST_PARTIAL,
        "nabla" => ST_NABLA,
        "infinity" => ST_INFINITY,
        "chevron.l" => ST_ANGLE_L,
        "chevron.r" => ST_ANGLE_R,
        "floor.l" => ST_FLOOR_L,
        "ceil.l" => ST_CEIL_L,
        "angle" => ST_ANGLE,
        "perp" => ST_PERP,
        "parallel" => ST_PARALLEL,
        "degree" => ST_DEGREE,
        "dots.h" => ST_DOTS_H,
        "dots.v" => ST_DOTS_V,
        "therefore" => ST_THEREFORE,
        "because" => ST_BECAUSE,
        "qed" => ST_QED,
        "planck" => ST_PLANCK,
        _ => &[],
    }
}

fn curated_symbol_description(typst_name: &str) -> Option<&'static str> {
    let desc = match typst_name {
        // Control & Space
        "wj" => "Word joiner (zero-width no-break)",
        "zwj" => "Zero-width joiner",
        "zwnj" => "Zero-width non-joiner",
        "zws" => "Zero-width space (zwsp)",
        "lrm" => "Left-to-right mark",
        "rlm" => "Right-to-left mark",
        "control.nul" => "Control picture NULL (NUL)",
        "control.soh" => "Control picture Start of Heading (SOH)",
        "control.stx" => "Control picture Start of Text (STX)",
        "control.etx" => "Control picture End of Text (ETX)",
        "control.eot" => "Control picture End of Transmission (EOT)",
        "control.enq" => "Control picture Enquiry (ENQ)",
        "control.ack" => "Control picture Acknowledge (ACK)",
        "control.bel" => "Control picture Bell (BEL)",
        "control.bs" => "Control picture Backspace (BS)",
        "control.ht" => "Control picture Horizontal Tabulation (HT)",
        "control.lf" => "Control picture Line Feed (LF)",
        "control.vt" => "Control picture Vertical Tabulation (VT)",
        "control.ff" => "Control picture Form Feed (FF)",
        "control.cr" => "Control picture Carriage Return (CR)",
        "control.so" => "Control picture Shift Out (SO)",
        "control.si" => "Control picture Shift In (SI)",
        "control.dle" => "Control picture Data Link Escape (DLE)",
        "control.dc.one" => "Control picture Device Control One (DC1)",
        "control.dc.two" => "Control picture Device Control Two (DC2)",
        "control.dc.three" => "Control picture Device Control Three (DC3)",
        "control.dc.four" => "Control picture Device Control Four (DC4)",
        "control.nak" => "Control picture Negative Acknowledge (NAK)",
        "control.syn" => "Control picture Synchronous Idle (SYN)",
        "control.etb" => "Control picture End of Transmission Block (ETB)",
        "control.can" => "Control picture Cancel (CAN)",
        "control.em" => "Control picture End of Medium (EM)",
        "control.sub" => "Control picture Substitute (SUB)",
        "control.esc" => "Control picture Escape (ESC)",
        "control.fs" => "Control picture File Separator (FS)",
        "control.gs" => "Control picture Group Separator (GS)",
        "control.rs" => "Control picture Record Separator (RS)",
        "control.us" => "Control picture Unit Separator (US)",
        "control.sp" => "Control picture Space (SP)",
        "control.del" => "Control picture Delete (DEL)",
        "control.nl" => "Control picture New Line (NL)",
        "space" => "Regular space",
        "space.nobreak" => "No-break space (nbsp)",
        "space.nobreak.narrow" => "Narrow no-break space (nnbsp)",
        "space.en" => "En quad space (ensp)",
        "space.quad" => "Em quad space (emsp)",
        "space.third" => "Three-per-em space",
        "space.quarter" => "Four-per-em space",
        "space.sixth" => "Six-per-em space",
        "space.med" => "Medium mathematical space (mmsp)",
        "space.fig" => "Figure space (numsp)",
        "space.punct" => "Punctuation space (punctsp)",
        "space.thin" => "Thin space (thinsp)",
        "space.hair" => "Hair space (hairsp)",
        // Greek
        "alpha" => "Greek small letter alpha",
        "beta" => "Greek small letter beta",
        "beta.alt" => "Greek beta symbol varbeta",
        "gamma" => "Greek small letter gamma",
        "delta" => "Greek small letter delta",
        "digamma" => "Greek small letter digamma",
        "epsilon" => "Greek small letter epsilon varepsilon",
        "epsilon.alt" => "Greek lunate epsilon",
        "epsilon.alt.rev" => "Greek reversed lunate epsilon",
        "zeta" => "Greek small letter zeta",
        "eta" => "Greek small letter eta",
        "theta" => "Greek small letter theta",
        "theta.alt" => "Greek theta symbol vartheta",
        "iota" => "Greek small letter iota",
        "iota.inv" => "Turned Greek small letter iota",
        "kappa" => "Greek small letter kappa",
        "kappa.alt" => "Greek kappa symbol varkappa",
        "lambda" => "Greek small letter lambda",
        "mu" => "Greek small letter mu",
        "nu" => "Greek small letter nu",
        "xi" => "Greek small letter xi",
        "omicron" => "Greek small letter omicron",
        "pi" => "Greek small letter pi",
        "pi.alt" => "Greek pi symbol varpi",
        "rho" => "Greek small letter rho",
        "rho.alt" => "Greek rho symbol varrho",
        "sigma" => "Greek small letter sigma",
        "sigma.alt" => "Greek small letter final sigma",
        "tau" => "Greek small letter tau",
        "upsilon" => "Greek small letter upsilon",
        "phi" => "Greek small letter phi varphi",
        "phi.alt" => "Greek phi symbol",
        "chi" => "Greek small letter chi",
        "psi" => "Greek small letter psi",
        "omega" => "Greek small letter omega",
        "Alpha" => "Greek capital letter Alpha",
        "Beta" => "Greek capital letter Beta",
        "Gamma" => "Greek capital letter Gamma",
        "Delta" => "Greek capital letter Delta",
        "Digamma" => "Greek capital letter Digamma",
        "Epsilon" => "Greek capital letter Epsilon",
        "Zeta" => "Greek capital letter Zeta",
        "Eta" => "Greek capital letter Eta",
        "Theta" => "Greek capital letter Theta",
        "Theta.alt" => "Greek capital theta symbol",
        "Iota" => "Greek capital letter Iota",
        "Kappa" => "Greek capital letter Kappa",
        "Lambda" => "Greek capital letter Lambda",
        "Mu" => "Greek capital letter Mu",
        "Nu" => "Greek capital letter Nu",
        "Xi" => "Greek capital letter Xi",
        "Omicron" => "Greek capital letter Omicron",
        "Pi" => "Greek capital letter Pi",
        "Rho" => "Greek capital letter Rho",
        "Sigma" => "Greek capital letter Sigma",
        "Tau" => "Greek capital letter Tau",
        "Upsilon" => "Greek capital letter Upsilon",
        "Phi" => "Greek capital letter Phi",
        "Chi" => "Greek capital letter Chi",
        "Psi" => "Greek capital letter Psi",
        "Omega" => "Greek capital letter Omega",
        "Omega.inv" => "Inverted ohm sign mho",
        // Arithmetic & Operators
        "plus" => "Plus sign",
        "plus.minus" => "Plus-minus sign",
        "plus.o" => "Circled plus direct sum",
        "plus.o.big" => "N-ary circled plus direct sum",
        "plus.dot" => "Dot plus",
        "plus.square" => "Squared plus",
        "minus" => "Minus sign",
        "minus.plus" => "Minus-plus sign",
        "minus.o" => "Circled minus",
        "minus.dot" => "Dot minus",
        "minus.square" => "Squared minus",
        "times" => "Multiplication cross sign",
        "times.o" => "Circled times tensor product",
        "times.o.big" => "N-ary circled times tensor product",
        "times.square" => "Squared times",
        "times.l" => "Left normal factor semidirect product",
        "times.r" => "Right normal factor semidirect product",
        "times.three.l" => "Left semidirect product",
        "times.three.r" => "Right semidirect product",
        "div" => "Division sign",
        "div.o" => "Circled division sign",
        "ratio" => "Mathematical ratio colon",
        // Punctuations & Dots
        "ast.op" => "Asterisk convolution operator",
        "dot.op" => "Dot multiplication operator",
        "dot.c" => "Middle dot",
        "dot.o" => "Circled dot Hadamard product",
        "dot.o.big" => "N-ary circled dot operator",
        "dot.square" => "Squared dot operator",
        "dot.double" => "Double dot above diaeresis",
        "dot.triple" => "Combining three dots above",
        "dot.quad" => "Combining four dots above",
        "dots.h" => "Horizontal ellipsis dots",
        "dots.h.c" => "Midline horizontal ellipsis",
        "dots.v" => "Vertical ellipsis dots",
        "dots.down" => "Down right diagonal ellipsis",
        "dots.up" => "Up right diagonal ellipsis",
        "colon.eq" => "Colon equals definition",
        "dagger" => "Dagger adjoint",
        "dagger.double" => "Double dagger",
        "hyph.soft" => "Soft hyphen (shy)",
        "pilcrow" => "Pilcrow paragraph sign",
        "section" => "Section sign",
        "slash" => "Division slash solidus",
        "tilde.op" => "Tilde similarity operator",
        "tilde.eq" => "Asymptotically equal to",
        "tilde.eq.not" => "Not asymptotically equal to",
        "tilde.equiv" => "Approximately equal congruent",
        "tilde.equiv.not" => "Neither approximately nor actually equal",
        // Accents, Quotes, Primes
        "acute" => "Acute accent",
        "acute.double" => "Double acute accent",
        "breve" => "Breve accent",
        "caret" => "Insertion caret",
        "caron" => "Caron hacek accent",
        "hat" => "Circumflex hat accent",
        "diaer" => "Diaeresis umlaut accent",
        "grave" => "Grave accent",
        "macron" => "Macron bar accent",
        "prime" => "Prime first derivative",
        "prime.double" => "Double prime second derivative",
        "prime.triple" => "Triple prime third derivative",
        "prime.quad" => "Quadruple prime fourth derivative",
        // Relations
        "eq" => "Equals sign",
        "eq.not" => "Not equal to",
        "eq.o" => "Circled equals",
        "eq.def" => "Equal to by definition",
        "eq.delta" => "Delta equal to defined as",
        "eq.quest" => "Questioned equal to",
        "eq.colon" => "Equals colon",
        "lt" => "Less-than sign",
        "lt.eq" => "Less-than or equal to",
        "lt.eq.slant" => "Less-than or slanted equal to",
        "lt.double" => "Much less-than",
        "lt.triple" => "Very much less-than",
        "lt.not" => "Not less-than",
        "lt.eq.not" => "Neither less-than nor equal to",
        "gt" => "Greater-than sign",
        "gt.eq" => "Greater-than or equal to",
        "gt.eq.slant" => "Greater-than or slanted equal to",
        "gt.double" => "Much greater-than",
        "gt.triple" => "Very much greater-than",
        "gt.not" => "Not greater-than",
        "gt.eq.not" => "Neither greater-than nor equal to",
        "approx" => "Almost equal to approximately",
        "approx.not" => "Not almost equal to",
        "equiv" => "Identical to equivalent",
        "equiv.not" => "Not identical to",
        "prop" => "Proportional to",
        "prec" => "Precedes",
        "prec.eq" => "Precedes or equal to",
        "prec.not" => "Does not precede",
        "succ" => "Succeeds",
        "succ.eq" => "Succeeds or equal to",
        "succ.not" => "Does not succeed",
        "asymp" => "Equivalent to asymptotic",
        // Set Theory
        "emptyset" => "Empty set",
        "nothing" => "Empty set nothing",
        "without" => "Set minus backslash",
        "complement" => "Set complement",
        "in" => "Element of set membership",
        "in.not" => "Not an element of",
        "in.rev" => "Contains as member",
        "in.rev.not" => "Does not contain as member",
        "subset" => "Strict subset of",
        "subset.eq" => "Subset of or equal to",
        "subset.not" => "Not a subset of",
        "subset.eq.not" => "Neither a subset of nor equal to",
        "subset.sq" => "Square image of",
        "subset.eq.sq" => "Square image of or equal to",
        "supset" => "Superset of",
        "supset.eq" => "Superset of or equal to",
        "supset.not" => "Not a superset of",
        "supset.eq.not" => "Neither a superset of nor equal to",
        "supset.sq" => "Square original of",
        "supset.eq.sq" => "Square original of or equal to",
        "union" => "Set union cup",
        "union.sq" => "Square cup join",
        "union.plus" => "Multiset union",
        "union.big" => "N-ary union",
        "inter" => "Set intersection cap (sect)",
        "inter.sq" => "Square cap meet (sect.sq)",
        "inter.big" => "N-ary intersection (sect.big)",
        // Calculus
        "infinity" => "Infinity",
        "oo" => "Infinity shorthand",
        "partial" => "Partial differential",
        "gradient" => "Nabla gradient del operator",
        "nabla" => "Nabla gradient del operator",
        "sum" => "N-ary summation",
        "product" => "N-ary product",
        "product.co" => "N-ary coproduct",
        "integral" => "Integral",
        "integral.cont" => "Contour integral",
        "integral.double" => "Double integral",
        "integral.triple" => "Triple integral",
        "integral.quad" => "Quadruple integral",
        "integral.surf" => "Surface integral",
        "integral.vol" => "Volume integral",
        "integral.cw" => "Clockwise integral",
        "integral.ccw" => "Anticlockwise integration",
        "laplace" => "Laplace increment operator",
        // Logic
        "forall" => "For all universal quantifier",
        "exists" => "There exists existential quantifier",
        "exists.not" => "There does not exist",
        "top" => "Top verum tautology",
        "bot" => "Bottom falsum contradiction",
        "not" => "Logical not negation",
        "and" => "Logical and conjunction",
        "and.big" => "N-ary logical and",
        "or" => "Logical or disjunction",
        "or.big" => "N-ary logical or",
        "xor" => "Logical exclusive or circled plus",
        "models" => "Models semantic entailment",
        "forces" => "Forces relation",
        "therefore" => "Therefore three dots",
        "because" => "Because three dots",
        "qed" => "End of proof tombstone",
        // Function & Category / Number Theory / Algebra / Geometry
        "mapsto" => "Maps to arrow from bar",
        "mapsfrom" => "Maps from left arrow from bar",
        "compose" => "Function composition ring operator",
        "convolve" => "Convolution asterisk operator",
        "multimap" => "Linear implication multimap",
        "divides" => "Divides vertical bar",
        "divides.not" => "Does not divide",
        "wreath" => "Wreath product",
        "angle" => "Geometric angle",
        "angle.acute" => "Acute angle",
        "angle.arc" => "Measured angle",
        "angle.right" => "Right angle",
        "angle.spheric" => "Spherical angle",
        "parallel" => "Parallel to norm",
        "parallel.not" => "Not parallel to",
        "perp" => "Perpendicular orthogonal",
        // Delimiters
        "chevron.l" => "Left angle chevron bracket (angle.l)",
        "chevron.r" => "Right angle chevron bracket (angle.r)",
        "chevron.l.double" => "Left double angle chevron bracket (angle.l.double)",
        "chevron.r.double" => "Right double angle chevron bracket (angle.r.double)",
        "floor.l" => "Left floor bracket",
        "floor.r" => "Right floor bracket",
        "ceil.l" => "Left ceiling bracket",
        "ceil.r" => "Right ceiling bracket",
        "bracket.l.stroked" => "Left white square bracket (double bracket)",
        "bracket.r.stroked" => "Right white square bracket (double bracket)",
        "brace.l.stroked" => "Left white curly bracket (double brace)",
        "brace.r.stroked" => "Right white curly bracket (double brace)",
        "paren.l.stroked" => "Left white parenthesis (double paren)",
        "paren.r.stroked" => "Right white parenthesis (double paren)",
        "bar.v" => "Vertical bar delimiter",
        "bar.v.double" => "Double vertical line norm delimiter",
        "bar.v.triple" => "Triple vertical bar delimiter",
        "shell.l" => "Left tortoise shell bracket",
        "shell.r" => "Right tortoise shell bracket",
        "corner.l.t" => "Top left corner Quine quote",
        "corner.r.t" => "Top right corner Quine quote",
        "corner.l.b" => "Bottom left corner",
        "corner.r.b" => "Bottom right corner",
        // Arrows & Tacks
        "arrow.r" => "Rightwards arrow",
        "arrow.l" => "Leftwards arrow",
        "arrow.t" => "Upwards arrow",
        "arrow.b" => "Downwards arrow",
        "arrow.l.r" => "Left right arrow",
        "arrow.t.b" => "Up down arrow",
        "arrow.r.double" => "Rightwards double arrow implies",
        "arrow.l.double" => "Leftwards double arrow",
        "arrow.t.double" => "Upwards double arrow",
        "arrow.b.double" => "Downwards double arrow",
        "arrow.l.r.double" => "Left right double arrow iff",
        "arrow.t.b.double" => "Up down double arrow",
        "arrow.r.bar" => "Rightwards arrow from bar mapsto",
        "arrow.r.long" => "Long rightwards arrow",
        "arrow.l.long" => "Long leftwards arrow",
        "arrow.l.r.long" => "Long left right arrow",
        "arrow.r.double.long" => "Long rightwards double arrow",
        "arrow.l.double.long" => "Long leftwards double arrow",
        "arrow.l.r.double.long" => "Long left right double arrow",
        "arrow.r.long.bar" => "Long rightwards arrow from bar",
        "arrow.r.hook" => "Rightwards arrow with hook",
        "arrow.l.hook" => "Leftwards arrow with hook",
        "arrow.r.twohead" => "Rightwards two headed arrow surjection",
        "arrow.r.tail" => "Rightwards arrow with tail injection",
        "arrow.r.squiggly" => "Rightwards squiggle arrow",
        "arrow.r.dashed" => "Rightwards dashed arrow",
        "arrow.tr" => "North east arrow",
        "arrow.br" => "South east arrow",
        "arrow.tl" => "North west arrow",
        "arrow.bl" => "South west arrow",
        "harpoons.rtlb" => "Rightwards harpoon over leftwards harpoon equilibrium",
        "arrows.rl" => "Rightwards arrow over leftwards arrow",
        "tack.r" => "Right tack proves turnstile",
        "tack.l" => "Left tack adjoint",
        "tack.r.not" => "Does not prove",
        "tack.rr" => "Double right tack models",
        "tack.rr.not" => "Not true does not model",
        "tack.ll" => "Double left tack",
        // Shapes
        "bullet" => "Bullet operator",
        "square.stroked" => "White square d'Alembertian",
        "square.filled" => "Black square",
        "circle.stroked" => "White circle",
        "circle.filled" => "Black circle",
        "diamond.stroked" => "White diamond",
        "diamond.stroked.small" => "Small diamond operator",
        "lozenge.stroked" => "White lozenge modal possibility",
        "penta.stroked" => "White pentagon",
        "hexa.stroked" => "White hexagon",
        "star.op" => "Star operator",
        "star.filled" => "Black star",
        "star.stroked" => "White star",
        // Hebrew & Double Struck & Misc
        "aleph" => "Aleph Hebrew cardinal symbol",
        "beth" => "Beth Hebrew cardinal symbol",
        "gimel" => "Gimel Hebrew cardinal symbol",
        "daleth" => "Daleth Hebrew cardinal symbol",
        "NN" => "Natural numbers blackboard bold N",
        "ZZ" => "Integers blackboard bold Z",
        "QQ" => "Rational numbers blackboard bold Q",
        "RR" => "Real numbers blackboard bold R",
        "CC" => "Complex numbers blackboard bold C",
        "HH" => "Quaternions blackboard bold H",
        "PP" => "Probability or projective space blackboard bold P",
        "EE" => "Expectation blackboard bold E",
        "FF" => "Field blackboard bold F",
        "degree" => "Degree sign",
        "planck" => "Reduced Planck constant h-bar",
        "ell" => "Script small letter ell",
        "pee" => "Weierstrass elliptic function p (wp)",
        "Re" => "Black-letter capital R real part",
        "Im" => "Black-letter capital I imaginary part",
        "angstrom" => "Angstrom sign",
        "bowtie.stroked" => "Bowtie natural join",
        "interleave" => "Triple vertical bar binary relation",
        "copyright" => "Copyright sign",
        "trademark" => "Trade mark sign",
        "trademark.registered" => "Registered trade mark sign",
        "checkmark" => "Check mark",
        "crossmark" => "Ballot X cross mark",
        "maltese" => "Maltese cross",
        "suit.spade.filled" => "Black spade suit",
        "suit.heart.filled" => "Black heart suit",
        "suit.diamond.filled" => "Black diamond suit",
        "suit.club.filled" => "Black club suit",
        "note.quarter" => "Musical quarter note",
        "note.eighth" => "Musical eighth note",
        "flat" => "Music flat sign",
        "natural" => "Music natural sign",
        "sharp" => "Music sharp sign",
        "smile" => "Smile curve",
        "frown" => "Frown curve",
        _ => return None,
    };
    Some(desc)
}

fn synthesize_symbol_description(typst_name: &str, category: SymbolCategory) -> String {
    if category == SymbolCategory::DoubleStruck && is_double_struck_ident(typst_name) {
        return format!("Double-struck capital {}", &typst_name[..1]);
    }

    let mut parts = typst_name.split('.');
    let Some(root) = parts.next() else {
        return typst_name.to_owned();
    };

    let mut words: Vec<String> = Vec::new();
    let root_word = match root {
        "lt" => "Less-than".to_owned(),
        "gt" => "Greater-than".to_owned(),
        "eq" => "Equals".to_owned(),
        "smt" => "Smaller than".to_owned(),
        "lat" => "Larger than".to_owned(),
        "amp" => "Ampersand".to_owned(),
        "ast" => "Asterisk".to_owned(),
        "co" => "Care of".to_owned(),
        "excl" => "Exclamation mark".to_owned(),
        "quest" => "Question mark".to_owned(),
        "hyph" => "Hyphen".to_owned(),
        "semi" => "Semicolon".to_owned(),
        "paren" => "Parenthesis".to_owned(),
        "penta" => "Pentagon".to_owned(),
        "hexa" => "Hexagon".to_owned(),
        "rect" => "Rectangle".to_owned(),
        "cc" => "Creative Commons".to_owned(),
        "angzarr" => "Right angle with downwards zigzag arrow".to_owned(),
        "refmark" => "Reference mark".to_owned(),
        "errorbar" => "Error bar".to_owned(),
        "spacebar" => "Spacebar".to_owned(),
        "dotless" => "Dotless".to_owned(),
        "sha" => "Cyrillic small letter sha".to_owned(),
        "Sha" => "Cyrillic capital letter Sha".to_owned(),
        "die" => "Die face".to_owned(),
        other => capitalize_ascii_first(other),
    };
    words.push(root_word);

    for modifier in parts {
        let expanded = match (root, modifier) {
            ("harpoon" | "harpoons", "rt") => "right-up",
            ("harpoon" | "harpoons", "rb") => "right-down",
            ("harpoon" | "harpoons", "lt") => "left-up",
            ("harpoon" | "harpoons", "lb") => "left-down",
            ("harpoon" | "harpoons", "tl") => "up-left",
            ("harpoon" | "harpoons", "tr") => "up-right",
            ("harpoon" | "harpoons", "bl") => "down-left",
            ("harpoon" | "harpoons", "br") => "down-right",
            ("harpoons", "rtrb") => "right-up over right-down",
            ("harpoons", "blbr") => "down-left beside down-right",
            ("harpoons", "bltr") => "down-left beside up-right",
            ("harpoons", "lbrb") => "left-down over right-down",
            ("harpoons", "ltlb") => "left-up over left-down",
            ("harpoons", "ltrb") => "left-up over right-down",
            ("harpoons", "ltrt") => "left-up over right-up",
            ("harpoons", "rblb") => "right-down over left-down",
            ("harpoons", "rtlb") => "right-up over left-down",
            ("harpoons", "rtlt") => "right-up over left-up",
            ("harpoons", "tlbr") => "up-left beside down-right",
            ("harpoons", "tltr") => "up-left beside up-right",
            ("arrows", "rr") => "paired right",
            ("arrows", "ll") => "paired left",
            ("arrows", "tt") => "paired up",
            ("arrows", "bb") => "paired down",
            ("arrows", "lr") => "left over right",
            ("arrows", "rl") => "right over left",
            ("arrows", "tb") => "up beside down",
            ("arrows", "bt") => "down beside up",
            ("arrows", "rrr") => "triple right",
            ("arrows", "lll") => "triple left",
            (_, "l") => "left",
            (_, "r") => "right",
            (_, "t") => "up",
            (_, "b") => "down",
            (_, "tl") => "top-left",
            (_, "tr") => "top-right",
            (_, "bl") => "bottom-left",
            (_, "br") => "bottom-right",
            (_, "h") => "horizontal",
            (_, "v") => "vertical",
            (_, "o") => "circled",
            (_, "sq") => "square",
            (_, "c") => "centered",
            (_, "alt") => "alternate",
            (_, "rev") => "reversed",
            (_, "inv") => "inverted",
            (_, "not") => "negated",
            (_, "eq") => "equal",
            (_, "neq") => "not equal",
            (_, "equiv") => "equivalent",
            (_, "nequiv") => "not equivalent",
            (_, "napprox") => "not approximately",
            (_, "ntilde") => "not tilde",
            (_, "lt") => "less-than",
            (_, "gt") => "greater-than",
            (_, "cw") => "clockwise",
            (_, "ccw") => "counterclockwise",
            (_, "dstruck") => "double-struck",
            (_, "tri") => "triple",
            (_, "rr") => "double right",
            (_, "ll") => "double left",
            (_, "tt") => "double up",
            (_, "bb") => "double down",
            (_, "rrr") => "triple right",
            (_, "cont") => "contour",
            (_, "surf") => "surface",
            (_, "vol") => "volume",
            (_, "def") => "by definition",
            (_, "est") => "estimates",
            (_, "equi") => "equiangular",
            (_, "quest") => "questioned",
            (_, "m") => "measured",
            (_, "hyph") => "hyphen",
            (_, "excl") => "exclamation",
            (_, "nobreak") => "no-break",
            (_, "fig") => "figure",
            (_, "punct") => "punctuation",
            (_, "med") => "medium",
            (_, "nc") => "non-commercial",
            (_, "nd") => "no derivatives",
            (_, "sa") => "share-alike",
            (_, "by") => "attribution",
            (_, "dc") => "device control",
            (_, other) => other,
        };
        words.push(expanded.to_owned());
    }

    words.join(" ")
}

fn capitalize_ascii_first(s: &str) -> String {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(s.len());
    out.push(first.to_ascii_uppercase());
    out.push_str(chars.as_str());
    out
}

/// Returns the complete live Typst 0.15.1 `sym.*` symbol catalog across all 26 Tinymist categories.
#[must_use]
pub fn typst_symbol_catalog() -> &'static [SymbolEntry] {
    SYMBOL_CATALOG
        .get_or_init(build_typst_symbol_catalog)
        .as_slice()
}

/// Returns all symbols belonging to `category` (one of [`SYMBOL_CATEGORIES`], or `"All"` to
/// return the entire catalog). Matches official Tinymist UI category names (`"Set Theory"`,
/// `"Arithmetic"`, `"Greek"`), fine-grained [`SymbolCategory::label`] values, and backward-compatible
/// legacy aliases (`"Operators"`, `"Arithmetic operators"`, `"Sets & Logic"`, `"Misc"`) case-insensitively.
#[must_use]
pub fn symbols_by_category(category: &str) -> Vec<&'static TypstSymbol> {
    let catalog = typst_symbol_catalog();
    let trimmed = category.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("All") {
        return catalog.iter().collect();
    }
    let lower = trimmed.to_ascii_lowercase();
    catalog
        .iter()
        .filter(|sym| {
            sym.category.ui_category().eq_ignore_ascii_case(trimmed)
                || sym.category.label().eq_ignore_ascii_case(trimmed)
                || match lower.as_str() {
                    "operators" | "operator" | "arithmetic operators" => {
                        sym.category == SymbolCategory::Arithmetic
                    }
                    "sets & logic" | "sets and logic" => {
                        matches!(
                            sym.category,
                            SymbolCategory::SetTheory | SymbolCategory::Logic
                        )
                    }
                    "set" | "sets" => sym.category == SymbolCategory::SetTheory,
                    "misc" => sym.category == SymbolCategory::Misc,
                    "greek lowercase" => {
                        sym.category == SymbolCategory::Greek
                            && sym
                                .typst_name
                                .chars()
                                .next()
                                .is_some_and(|c| c.is_ascii_lowercase())
                    }
                    "greek uppercase" => {
                        sym.category == SymbolCategory::Greek
                            && sym
                                .typst_name
                                .chars()
                                .next()
                                .is_some_and(|c| c.is_ascii_uppercase())
                    }
                    _ => false,
                }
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
    let catalog = typst_symbol_catalog();
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return catalog.iter().take(limit).collect();
    }

    let mut scored: Vec<(i32, &'static SymbolEntry)> = catalog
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
    let mut matches: Vec<SymbolMatch> = typst_symbol_catalog()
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
    fn expanded_symbol_catalog_covers_all_26_tinymist_categories_with_unique_names() {
        let catalog = typst_symbol_catalog();
        assert!(
            catalog.len() >= 1000,
            "expected >= 1000 official Typst 0.15.1 symbols, got {}",
            catalog.len()
        );

        let mut seen = std::collections::HashSet::with_capacity(catalog.len());
        for sym in catalog {
            assert!(
                seen.insert(sym.typst_name),
                "duplicate symbol typst_name: `{}`",
                sym.typst_name
            );
            assert!(!sym.unicode.is_empty());
            assert!(!sym.description.is_empty());
            assert!(
                !sym.description.contains('\u{00B7}') && !sym.description.contains('\u{2014}'),
                "description `{}` for `{}` must not contain centered dots or em dashes",
                sym.description,
                sym.typst_name
            );
        }

        assert_eq!(SYMBOL_CATEGORIES.len(), 26);
        assert_eq!(symbols_by_category("All").len(), catalog.len());

        let mut category_sum = 0usize;
        for category in SYMBOL_CATEGORIES {
            let group = symbols_by_category(category);
            assert!(
                !group.is_empty(),
                "expected non-empty symbol list for Tinymist category `{category}`"
            );
            for window in group.windows(2) {
                assert!(
                    window[0].typst_name < window[1].typst_name,
                    "category `{category}` not sorted: `{}` >= `{}`",
                    window[0].typst_name,
                    window[1].typst_name
                );
            }
            category_sum += group.len();
        }
        assert_eq!(category_sum, catalog.len());

        // Legacy category aliases remain backward-compatible.
        assert_eq!(
            symbols_by_category("Operators").len(),
            symbols_by_category("Arithmetic").len()
        );
        assert_eq!(
            symbols_by_category("Sets & Logic").len(),
            symbols_by_category("Set Theory").len() + symbols_by_category("Logic").len()
        );
        assert_eq!(
            symbols_by_category("Misc").len(),
            symbols_by_category("Miscellaneous").len()
        );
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

        // Verify Typst 0.15.1 canonical names (inter, chevron.l, plus.o, planck) carry stroke templates.
        for expected in ["inter", "chevron.l", "plus.o", "planck"] {
            let entry = typst_symbol_catalog()
                .iter()
                .find(|s| s.typst_name == expected)
                .unwrap_or_else(|| panic!("missing expected symbol `{expected}`"));
            assert!(
                !entry.reference_strokes.is_empty(),
                "expected Detypify reference strokes for `{expected}`"
            );
        }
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
