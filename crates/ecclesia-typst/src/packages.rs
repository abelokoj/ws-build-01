//! Offline-first and live-syncing Typst Universe (`@preview`) and `@local` package autocomplete.
//!
//! Combines three package tiers behind a single cached, read-optimized registry:
//! 1. Embedded gzip-compressed snapshot of the official Typst Universe `@preview` catalog
//!    (`assets/preview_index.json.gz`, 1,853+ packages available immediately offline).
//! 2. Optional live-synced compact cache persisted on local disk
//!    (`%LOCALAPPDATA%/EcclesiaEditor/cache/typst-preview-index.json`) updated via
//!    [`sync_typst_universe_index_online`] with strict [`ecclesia_net::NetGate`] enforcement.
//! 3. Locally cached `@preview` and user-authored `@local` packages discovered from Typst's
//!    standard data and cache package directories.

#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ecclesia_net::NetGate;
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};

/// Embedded gzip-compressed snapshot of the official Typst Universe `@preview` index.
const EMBEDDED_PREVIEW_INDEX_GZ: &[u8] = include_bytes!("../assets/preview_index.json.gz");

/// Official Typst Universe package index endpoint.
const TYPST_PREVIEW_INDEX_URL: &str = "https://packages.typst.org/preview/index.json";

/// Strict host allowlist enforced through [`NetGate`] for live index syncing.
const TYPST_UNIVERSE_ALLOWLIST: [&str; 1] = ["packages.typst.org"];

/// Disk cache freshness window for live Typst Universe index refreshes (24 hours).
const ONLINE_INDEX_CACHE_TTL_SECS: u64 = 24 * 60 * 60;

/// Global HTTP timeout applied to background Typst Universe index fetches (8 seconds).
const ONLINE_FETCH_TIMEOUT_SECS: u64 = 8;

/// Upper bound on downloaded Typst Universe index response size (32 MiB).
const MAX_INDEX_BODY_BYTES: u64 = 32 * 1024 * 1024;

/// Curated list of widely used Typst Universe `@preview` packages surfaced first when
/// browsing `#import "@preview/"` or breaking ties among keyword/description matches.
const POPULAR_PREVIEW_PACKAGES: &[&str] = &[
    "cetz",
    "touying",
    "fletcher",
    "codly",
    "ctheorems",
    "polylux",
    "tablex",
    "gentle-clues",
    "showybox",
    "oxifmt",
    "glossarium",
    "lovelace",
    "cmarker",
    "mitex",
    "lilaq",
    "suiji",
    "physica",
    "tidy",
    "subpar",
    "hydra",
    "cetz-plot",
    "codly-languages",
    "diagraph",
    "pintorita",
    "algorithmic",
    "algo",
    "drafting",
    "big-todo",
    "charged-ieee",
    "clean-acmart",
    "clean-math-paper",
    "basic-resume",
    "modern-cv",
    "brilliant-cv",
    "chicv",
    "unequivocal-ams",
    "ilm",
    "slydst",
    "pinit",
    "mannot",
    "equate",
    "zero",
    "unify",
    "metro",
    "i-figured",
    "indenta",
    "outrageous",
    "rich-counters",
    "great-theorems",
    "theorion",
    "zebraw",
    "frame-it",
    "colorful-boxes",
    "cuti",
    "babel",
    "linguify",
    "roremu",
    "grayness",
    "pdfpc",
];

/// Metadata and available versions for a Typst package (`@preview` or `@local`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypstPackageEntry {
    /// Package namespace without leading `@` (`"preview"`, `"local"`, or custom local namespace).
    pub namespace: String,
    /// Package name (for example `"cetz"` or `"touying"`).
    pub name: String,
    /// All known versions sorted newest-first by semver.
    pub versions: Vec<String>,
    /// Human-readable package summary.
    pub description: String,
    /// Typst Universe categories (for example `["visualization"]`).
    pub categories: Vec<String>,
    /// Searchable manifest keywords.
    pub keywords: Vec<String>,
    /// SPDX license identifier or expression.
    pub license: String,
    /// Primary author display string.
    pub author: String,
    /// Upstream repository URL, if published.
    pub repository: String,
    /// Unix timestamp in seconds when the latest known release was published or modified.
    pub updated_at: u64,
    /// Locally installed or cached versions discovered on disk (sorted newest-first).
    pub cached_versions: Vec<String>,
}

impl TypstPackageEntry {
    /// Returns the newest known version string, or `""` when no versions are recorded.
    #[must_use]
    pub fn latest_version(&self) -> &str {
        self.versions.first().map(String::as_str).unwrap_or("")
    }

    /// Returns `true` when at least one version of this package is cached locally on disk.
    #[must_use]
    pub fn is_cached(&self) -> bool {
        !self.cached_versions.is_empty()
    }
}

/// Parsed cursor context inside a Typst `@namespace/name:version` package string literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageImportContext {
    /// Package namespace prefix without leading `@` (`"preview"`, `"local"`, or partial/empty).
    pub namespace: String,
    /// `true` once the `/` separator after `@namespace` has been typed.
    pub has_slash: bool,
    /// Package name prefix after `/` and before any `:`.
    pub name_prefix: String,
    /// Version prefix after `:` once version-picker mode is active (for example `Some("0.3")`).
    pub version_prefix: Option<String>,
    /// Full version token currently written after `:` in the document (for example `Some("0.3.2")`
    /// even when the caret sits mid-version before `.2`).
    pub current_full_version: Option<String>,
    /// Byte offset of the leading `@` in the source string.
    pub replace_start_byte: usize,
    /// Byte offset of the end of the package spec token inside the string literal
    /// (never consuming the closing `"`).
    pub replace_end_byte: usize,
    /// Whether a closing `"` already follows the package spec token on the current line.
    pub has_closing_quote: bool,
    /// Whether the string literal is immediately preceded by `#import`, `import`, `#include`,
    /// or `include`.
    pub is_import_or_include: bool,
}

/// Ranked Typst package completion candidate for namespace, package, or version selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageCompletionCandidate {
    /// Package namespace without leading `@` (`"preview"` or `"local"`).
    pub namespace: String,
    /// Package name (empty only for namespace-only suggestions such as `@preview/`).
    pub name: String,
    /// Selected version string (empty only for namespace-only suggestions).
    pub version: String,
    /// Newest known version of this package (empty for namespace-only suggestions).
    pub latest_version: String,
    /// All known versions of this package sorted newest-first.
    pub all_versions: Vec<String>,
    /// Formatted release date (`YYYY-MM-DD`) of the latest known version, if available.
    pub updated_date: Option<String>,
    /// Canonical package spec string (for example `"@preview/cetz:0.5.3"` or `"@preview/"`).
    pub spec: String,
    /// Exact replacement text for `[replace_start_byte..replace_end_byte]`.
    ///
    /// For full `@namespace/name:version` completions, this equals `spec` when
    /// `ctx.has_closing_quote` is `true`, and appends a closing `"` when `ctx.has_closing_quote`
    /// is `false` so unclosed `#import "@preview/cet` completes into a valid string literal.
    /// For namespace-only picks (`@preview/` or `@local/`), no closing quote is appended so the
    /// user can immediately continue choosing a package name.
    pub insert_text: String,
    /// Human-readable package summary.
    pub description: String,
    /// Typst Universe categories.
    pub categories: Vec<String>,
    /// Manifest search keywords.
    pub keywords: Vec<String>,
    /// SPDX license expression.
    pub license: String,
    /// Primary author display string.
    pub author: String,
    /// Upstream repository URL.
    pub repository: String,
    /// Whether this candidate (specific version or package) is cached locally on disk.
    pub cached_locally: bool,
    /// `true` when this candidate selects a specific version in `name:version` picker mode.
    pub is_version_pick: bool,
    /// `true` when this candidate selects a namespace prefix (`@preview/` or `@local/`).
    pub is_namespace_pick: bool,
    /// `true` when accepting this candidate should keep the autocomplete popup open
    /// (for example after inserting `@preview/` so packages immediately appear).
    pub keep_open_after_insert: bool,
}

/// Comparison status between the called version in a `#import "@ns/pkg:ver"` statement and the
/// newest release known in the Typst Universe / `@local` registry (VS Code Tinymist parity).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageVersionStatus {
    /// The called version matches the latest known release.
    UpToDate,
    /// A newer version is available in the registry.
    UpdateAvailable {
        /// Newest semver version available (e.g. `"0.4.2"`).
        latest: String,
    },
    /// The package exists, but the called version was not found in the registry.
    VersionNotFound {
        /// Newest known version of the package, if any.
        latest: Option<String>,
    },
    /// Package name is present without a `:version` suffix yet.
    VersionUnspecified {
        /// Newest known version of the package, if any.
        latest: Option<String>,
    },
    /// The package does not exist in Typst Universe or local disk caches.
    PackageNotFound,
}

/// Complete VS Code Tinymist-parity hover payload for a Typst `@preview` or `@local` package
/// specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageHoverInfo {
    /// Package namespace without leading `@` (`"preview"`, `"local"`, or custom local namespace).
    pub namespace: String,
    /// Package name (e.g. `"cetz"`).
    pub name: String,
    /// Exact version called in the document (empty if omitted).
    pub called_version: String,
    /// Full package spec currently written in the document (e.g. `"@preview/cetz:0.3.1"`).
    pub called_spec: String,
    /// Newest known version in the registry, if the package exists.
    pub latest_version: Option<String>,
    /// Comparison status between `called_version` and `latest_version`.
    pub status: PackageVersionStatus,
    /// Human-readable description of what the package does.
    pub description: String,
    /// Primary author display string.
    pub author: String,
    /// SPDX license identifier or expression.
    pub license: String,
    /// Typst Universe categories.
    pub categories: Vec<String>,
    /// Manifest keywords.
    pub keywords: Vec<String>,
    /// Upstream repository URL, if published.
    pub repository: Option<String>,
    /// Official Typst Universe URL (`https://typst.app/universe/package/<name>`) for `@preview`.
    pub universe_url: Option<String>,
    /// Formatted `YYYY-MM-DD` date of the latest known release, if available.
    pub updated_date: Option<String>,
    /// All known versions sorted newest-first.
    pub available_versions: Vec<String>,
    /// Locally cached or installed versions on disk.
    pub cached_versions: Vec<String>,
    /// Byte offset of the leading `@` inside the quoted string literal.
    pub replace_start_byte: usize,
    /// Byte offset immediately after the package spec inside the quoted string literal.
    pub replace_end_byte: usize,
    /// Whether a closing `"` already follows the package spec on the line.
    pub has_closing_quote: bool,
}

impl PackageHoverInfo {
    /// Returns the replacement spec text for switching to `target_version` inside the document.
    #[must_use]
    pub fn replacement_for_version(&self, target_version: &str) -> String {
        let spec = format!("@{}/{}:{target_version}", self.namespace, self.name);
        if self.has_closing_quote {
            spec
        } else {
            format!("{spec}\"")
        }
    }

    /// Returns `true` when `version` is cached or installed locally on disk.
    #[must_use]
    pub fn is_version_cached(&self, version: &str) -> bool {
        self.cached_versions.iter().any(|v| v == version)
    }
}

/// Formats a Unix timestamp in seconds as an ISO `YYYY-MM-DD` UTC calendar date.
#[must_use]
pub fn format_unix_date_ymd(ts_secs: u64) -> Option<String> {
    if ts_secs == 0 {
        return None;
    }
    let z = (ts_secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    if !(1970..=9999).contains(&year) {
        return None;
    }
    Some(format!("{year:04}-{m:02}-{d:02}"))
}

/// Compact on-disk and embedded JSON record schema (`assets/preview_index.json.gz`).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CompactPackageRecord {
    n: String,
    #[serde(default)]
    v: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    d: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    c: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    k: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    l: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    a: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    r: String,
    #[serde(default)]
    u: u64,
}

/// Official upstream Typst Universe `index.json` element schema (one element per version).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpstreamPackageManifest {
    name: String,
    version: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default, alias = "updated_at")]
    updated_at: Option<u64>,
}

/// Pre-lowercased search index entry enabling allocation-free sub-millisecond ranking.
#[derive(Debug, Clone)]
struct IndexedPackage {
    entry: TypstPackageEntry,
    name_lower: String,
    desc_lower: String,
    keywords_lower: Vec<String>,
    categories_lower: Vec<String>,
    popularity_rank: Option<usize>,
}

impl IndexedPackage {
    fn from_entry(entry: TypstPackageEntry) -> Self {
        let name_lower = entry.name.to_ascii_lowercase();
        let desc_lower = entry.description.to_ascii_lowercase();
        let keywords_lower = entry
            .keywords
            .iter()
            .map(|k| k.to_ascii_lowercase())
            .collect();
        let categories_lower = entry
            .categories
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let popularity_rank = if entry.namespace.eq_ignore_ascii_case("preview") {
            POPULAR_PREVIEW_PACKAGES
                .iter()
                .position(|&p| p == name_lower)
        } else {
            None
        };
        Self {
            entry,
            name_lower,
            desc_lower,
            keywords_lower,
            categories_lower,
            popularity_rank,
        }
    }
}

/// Cached in-memory package registry storing merged Tier 1 + Tier 2 + Tier 3 data.
#[derive(Debug, Default)]
struct PackageRegistryState {
    /// Base `@preview` records merged from embedded snapshot + optional live disk/online cache.
    preview_base: BTreeMap<String, CompactPackageRecord>,
    /// Flattened, pre-lowercased package index ready for instant search.
    indexed: Vec<IndexedPackage>,
    /// Total number of unique `@preview` packages currently indexed.
    preview_count: usize,
    /// Total number of unique `@local` packages currently discovered on disk.
    local_count: usize,
}

impl PackageRegistryState {
    fn load_initial() -> Self {
        let mut preview_base = load_embedded_preview_records();
        if let Some(cache_path) = live_index_cache_path()
            && let Ok(cached_records) = load_preview_records_from_file(&cache_path)
        {
            merge_compact_records(&mut preview_base, cached_records);
        }
        let disk_packages = scan_local_package_roots(&discover_local_package_roots());
        let mut state = Self {
            preview_base,
            indexed: Vec::new(),
            preview_count: 0,
            local_count: 0,
        };
        state.rebuild_index(&disk_packages);
        state
    }

    fn rebuild_index(&mut self, disk_packages: &BTreeMap<(String, String), DiskPackageScan>) {
        let mut merged: BTreeMap<(String, String), TypstPackageEntry> = BTreeMap::new();

        for record in self.preview_base.values() {
            let mut versions = record.v.clone();
            sort_and_dedup_versions(&mut versions);
            merged.insert(
                ("preview".to_owned(), record.n.clone()),
                TypstPackageEntry {
                    namespace: "preview".to_owned(),
                    name: record.n.clone(),
                    versions,
                    description: record.d.clone(),
                    categories: record.c.clone(),
                    keywords: record.k.clone(),
                    license: record.l.clone(),
                    author: record.a.clone(),
                    repository: record.r.clone(),
                    updated_at: record.u,
                    cached_versions: Vec::new(),
                },
            );
        }

        for ((ns, name), scanned) in disk_packages {
            let mut cached_versions: Vec<String> = scanned.versions.iter().cloned().collect();
            sort_and_dedup_versions(&mut cached_versions);

            if let Some(existing) = merged.get_mut(&(ns.clone(), name.clone())) {
                existing.cached_versions = cached_versions.clone();
                existing.versions.extend(cached_versions);
                sort_and_dedup_versions(&mut existing.versions);
                if existing.description.is_empty() && !scanned.meta.description.is_empty() {
                    existing.description = scanned.meta.description.clone();
                }
                if existing.license.is_empty() && !scanned.meta.license.is_empty() {
                    existing.license = scanned.meta.license.clone();
                }
                if existing.author.is_empty() && !scanned.meta.author.is_empty() {
                    existing.author = scanned.meta.author.clone();
                }
                if existing.repository.is_empty() && !scanned.meta.repository.is_empty() {
                    existing.repository = scanned.meta.repository.clone();
                }
                if existing.categories.is_empty() && !scanned.meta.categories.is_empty() {
                    existing.categories = scanned.meta.categories.clone();
                }
                if existing.keywords.is_empty() && !scanned.meta.keywords.is_empty() {
                    existing.keywords = scanned.meta.keywords.clone();
                }
                existing.updated_at = existing.updated_at.max(scanned.updated_at);
            } else {
                merged.insert(
                    (ns.clone(), name.clone()),
                    TypstPackageEntry {
                        namespace: ns.clone(),
                        name: name.clone(),
                        versions: cached_versions.clone(),
                        description: scanned.meta.description.clone(),
                        categories: scanned.meta.categories.clone(),
                        keywords: scanned.meta.keywords.clone(),
                        license: scanned.meta.license.clone(),
                        author: scanned.meta.author.clone(),
                        repository: scanned.meta.repository.clone(),
                        updated_at: scanned.updated_at,
                        cached_versions,
                    },
                );
            }
        }

        let mut preview_count = 0usize;
        let mut local_count = 0usize;
        let mut indexed = Vec::with_capacity(merged.len());
        for entry in merged.into_values() {
            if entry.namespace.eq_ignore_ascii_case("preview") {
                preview_count += 1;
            } else if entry.namespace.eq_ignore_ascii_case("local") {
                local_count += 1;
            }
            indexed.push(IndexedPackage::from_entry(entry));
        }

        self.indexed = indexed;
        self.preview_count = preview_count;
        self.local_count = local_count;
    }
}

static PACKAGE_REGISTRY: OnceLock<RwLock<PackageRegistryState>> = OnceLock::new();

fn registry_lock() -> &'static RwLock<PackageRegistryState> {
    PACKAGE_REGISTRY.get_or_init(|| RwLock::new(PackageRegistryState::load_initial()))
}

/// Detects whether `cursor_byte` lies inside a Typst `@namespace/name:version` package string
/// literal on the current line and parses its replacement span and prefix components.
///
/// Matches any string literal starting with `@` that is immediately preceded by `#import`,
/// `import`, `#include`, or `include`, as well as any string literal explicitly beginning with
/// `"@preview/` or `"@local/`. Returns `None` outside string literals, after a closed quote,
/// inside comments or raw backticks, or for non-package strings.
#[must_use]
pub fn detect_package_import_context(
    source: &str,
    cursor_byte: usize,
) -> Option<PackageImportContext> {
    let mut cursor = cursor_byte.min(source.len());
    while cursor > 0 && !source.is_char_boundary(cursor) {
        cursor -= 1;
    }

    let bytes = source.as_bytes();
    let line_start = bytes[..cursor]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |pos| pos + 1);
    let line_end = bytes[cursor..]
        .iter()
        .position(|&b| b == b'\n' || b == b'\r')
        .map_or(source.len(), |rel| cursor + rel);

    let line = &source[line_start..line_end];
    let rel_cursor = cursor - line_start;
    let line_bytes = line.as_bytes();

    // Scan current line up to `rel_cursor` to locate the enclosing string literal, skipping
    // escaped quotes, line comments (`//`), and inline raw backtick spans.
    let mut open_quote_rel: Option<usize> = None;
    let mut raw_ticks: usize = 0;
    let mut i = 0usize;
    while i < rel_cursor {
        let b = line_bytes[i];
        if let Some(_open) = open_quote_rel {
            if b == b'\\' {
                i = (i + 2).min(rel_cursor);
                continue;
            }
            if b == b'"' {
                open_quote_rel = None;
            }
            i += 1;
            continue;
        }

        if raw_ticks > 0 {
            if b == b'`' {
                let mut count = 0usize;
                while i + count < rel_cursor && line_bytes[i + count] == b'`' {
                    count += 1;
                }
                if count == raw_ticks {
                    raw_ticks = 0;
                }
                i += count;
            } else {
                i += 1;
            }
            continue;
        }

        if b == b'/' && i + 1 < rel_cursor && line_bytes[i + 1] == b'/' {
            return None;
        }
        if b == b'`' {
            let mut count = 0usize;
            while i + count < rel_cursor && line_bytes[i + count] == b'`' {
                count += 1;
            }
            raw_ticks = count;
            i += count;
            continue;
        }
        if b == b'"' {
            open_quote_rel = Some(i);
        }
        i += 1;
    }

    let open_quote_rel = open_quote_rel?;
    let content_start_rel = open_quote_rel + 1;
    let typed_spec = &line[content_start_rel..rel_cursor];

    if !typed_spec.starts_with('@') || typed_spec.chars().any(char::is_whitespace) {
        return None;
    }

    let before_quote = &line[..open_quote_rel];
    let is_import_or_include = is_preceded_by_import_or_include(before_quote);

    let typed_lower = typed_spec.to_ascii_lowercase();
    let explicit_known_ns =
        typed_lower.starts_with("@preview/") || typed_lower.starts_with("@local/");
    if !is_import_or_include && !explicit_known_ns {
        return None;
    }

    // Parse `@<namespace>[/<name>[:<version>]]` up to the caret.
    let after_at = &typed_spec[1..];
    let (namespace, has_slash, name_prefix, version_prefix) =
        if let Some((raw_ns, after_slash)) = after_at.split_once('/') {
            if raw_ns.contains(':') || after_slash.contains('/') {
                return None;
            }
            if let Some((raw_name, raw_ver)) = after_slash.split_once(':') {
                if raw_ver.contains(':') {
                    return None;
                }
                (
                    raw_ns.to_ascii_lowercase(),
                    true,
                    raw_name.to_owned(),
                    Some(raw_ver.to_owned()),
                )
            } else {
                (
                    raw_ns.to_ascii_lowercase(),
                    true,
                    after_slash.to_owned(),
                    None,
                )
            }
        } else {
            if after_at.contains(':') {
                return None;
            }
            (after_at.to_ascii_lowercase(), false, String::new(), None)
        };

    // Extend `replace_end_byte` through any remaining package spec token characters after caret,
    // never consuming a closing `"` or whitespace.
    let mut tail_len = 0usize;
    while rel_cursor + tail_len < line_bytes.len()
        && is_package_spec_byte(line_bytes[rel_cursor + tail_len])
    {
        tail_len += 1;
    }

    let replace_start_byte = line_start + content_start_rel;
    let replace_end_byte = line_start + rel_cursor + tail_len;
    let has_closing_quote = line_bytes.get(rel_cursor + tail_len) == Some(&b'"');
    let full_spec = &source[replace_start_byte..replace_end_byte];
    let current_full_version = full_spec
        .strip_prefix('@')
        .and_then(|rest| rest.split_once('/'))
        .and_then(|(_, after_slash)| after_slash.split_once(':'))
        .map(|(_, ver)| ver.trim().to_owned())
        .filter(|ver| !ver.is_empty());

    Some(PackageImportContext {
        namespace,
        has_slash,
        name_prefix,
        version_prefix,
        current_full_version,
        replace_start_byte,
        replace_end_byte,
        has_closing_quote,
        is_import_or_include,
    })
}

/// Inspects a Typst source buffer at `byte_offset` and returns rich VS Code Tinymist-parity
/// [`PackageHoverInfo`] whenever the cursor or mouse hovers anywhere over a quoted
/// `"@preview/name:version"` or `"@local/name:version"` package specification.
#[must_use]
pub fn inspect_package_spec_at_cursor(
    source: &str,
    byte_offset: usize,
) -> Option<PackageHoverInfo> {
    let parsed = find_quoted_package_spec_at_byte(source, byte_offset)?;
    let guard = registry_lock()
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    Some(build_package_hover_info(&guard.indexed, parsed))
}

#[derive(Debug, Clone)]
struct ParsedPackageSpecSpan {
    namespace: String,
    name: String,
    called_version: String,
    called_spec: String,
    replace_start_byte: usize,
    replace_end_byte: usize,
    has_closing_quote: bool,
}

fn find_quoted_package_spec_at_byte(
    source: &str,
    byte_offset: usize,
) -> Option<ParsedPackageSpecSpan> {
    let mut cursor = byte_offset.min(source.len());
    while cursor > 0 && !source.is_char_boundary(cursor) {
        cursor -= 1;
    }

    let bytes = source.as_bytes();
    let line_start = bytes[..cursor]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |pos| pos + 1);
    let line_end = bytes[cursor..]
        .iter()
        .position(|&b| b == b'\n' || b == b'\r')
        .map_or(source.len(), |rel| cursor + rel);

    let line = &source[line_start..line_end];
    let rel_cursor = cursor - line_start;
    let line_bytes = line.as_bytes();

    // Scan string literals on this line (skipping `//` comments and inline raw backticks) and find
    // any quoted `@namespace/name[:version]` literal enclosing `rel_cursor`.
    let mut i = 0usize;
    let mut raw_ticks = 0usize;
    while i < line_bytes.len() {
        let b = line_bytes[i];
        if raw_ticks > 0 {
            if b == b'`' {
                let mut count = 0usize;
                while i + count < line_bytes.len() && line_bytes[i + count] == b'`' {
                    count += 1;
                }
                if count == raw_ticks {
                    raw_ticks = 0;
                }
                i += count;
            } else {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < line_bytes.len() && line_bytes[i + 1] == b'/' {
            break;
        }
        if b == b'`' {
            let mut count = 0usize;
            while i + count < line_bytes.len() && line_bytes[i + count] == b'`' {
                count += 1;
            }
            raw_ticks = count;
            i += count;
            continue;
        }
        if b == b'"' {
            let open_rel = i;
            let content_start_rel = open_rel + 1;
            i += 1;
            let mut close_rel: Option<usize> = None;
            while i < line_bytes.len() {
                if line_bytes[i] == b'\\' {
                    i = (i + 2).min(line_bytes.len());
                    continue;
                }
                if line_bytes[i] == b'"' {
                    close_rel = Some(i);
                    i += 1;
                    break;
                }
                i += 1;
            }
            let content_end_rel = close_rel.unwrap_or(line_bytes.len());
            let span_end_inclusive = close_rel.unwrap_or(line_bytes.len());
            if rel_cursor >= open_rel && rel_cursor <= span_end_inclusive {
                let raw_content = &line[content_start_rel..content_end_rel];
                if let Some(after_at) = raw_content.strip_prefix('@')
                    && !raw_content.chars().any(char::is_whitespace)
                    && let Some((raw_ns, after_slash)) = after_at.split_once('/')
                {
                    let ns = raw_ns.trim().to_ascii_lowercase();
                    if ns.is_empty() || after_slash.contains('/') {
                        return None;
                    }
                    let is_import = is_preceded_by_import_or_include(&line[..open_rel]);
                    if !is_import && ns != "preview" && ns != "local" {
                        return None;
                    }
                    let (raw_name, called_version) =
                        if let Some((n, v)) = after_slash.split_once(':') {
                            if v.contains(':') {
                                return None;
                            }
                            (n.trim(), v.trim().to_owned())
                        } else {
                            (after_slash.trim(), String::new())
                        };
                    if raw_name.is_empty() {
                        return None;
                    }
                    return Some(ParsedPackageSpecSpan {
                        namespace: ns,
                        name: raw_name.to_owned(),
                        called_version,
                        called_spec: raw_content.to_owned(),
                        replace_start_byte: line_start + content_start_rel,
                        replace_end_byte: line_start + content_end_rel,
                        has_closing_quote: close_rel.is_some(),
                    });
                }
            }
            continue;
        }
        i += 1;
    }

    None
}

fn build_package_hover_info(
    indexed: &[IndexedPackage],
    parsed: ParsedPackageSpecSpan,
) -> PackageHoverInfo {
    let target_name_lower = parsed.name.to_ascii_lowercase();
    let universe_url = if parsed.namespace.eq_ignore_ascii_case("preview") {
        Some(format!(
            "https://typst.app/universe/package/{}",
            parsed.name
        ))
    } else {
        None
    };

    let found = indexed.iter().find(|item| {
        item.entry.namespace.eq_ignore_ascii_case(&parsed.namespace)
            && item.name_lower == target_name_lower
    });

    if let Some(pkg) = found {
        let entry = &pkg.entry;
        let latest = entry.versions.first().cloned();
        let status = if parsed.called_version.is_empty() {
            PackageVersionStatus::VersionUnspecified {
                latest: latest.clone(),
            }
        } else if let Some(ref latest_ver) = latest {
            if latest_ver == &parsed.called_version {
                PackageVersionStatus::UpToDate
            } else if entry.versions.iter().any(|v| v == &parsed.called_version) {
                if compare_semver_desc(latest_ver, &parsed.called_version) == Ordering::Less {
                    PackageVersionStatus::UpdateAvailable {
                        latest: latest_ver.clone(),
                    }
                } else {
                    PackageVersionStatus::UpToDate
                }
            } else {
                PackageVersionStatus::VersionNotFound {
                    latest: Some(latest_ver.clone()),
                }
            }
        } else {
            PackageVersionStatus::VersionNotFound { latest: None }
        };

        PackageHoverInfo {
            namespace: entry.namespace.clone(),
            name: entry.name.clone(),
            called_version: parsed.called_version,
            called_spec: parsed.called_spec,
            latest_version: latest,
            status,
            description: entry.description.clone(),
            author: entry.author.clone(),
            license: entry.license.clone(),
            categories: entry.categories.clone(),
            keywords: entry.keywords.clone(),
            repository: (!entry.repository.trim().is_empty())
                .then(|| entry.repository.trim().to_owned()),
            universe_url,
            updated_date: format_unix_date_ymd(entry.updated_at),
            available_versions: entry.versions.clone(),
            cached_versions: entry.cached_versions.clone(),
            replace_start_byte: parsed.replace_start_byte,
            replace_end_byte: parsed.replace_end_byte,
            has_closing_quote: parsed.has_closing_quote,
        }
    } else {
        PackageHoverInfo {
            namespace: parsed.namespace,
            name: parsed.name,
            called_version: parsed.called_version,
            called_spec: parsed.called_spec,
            latest_version: None,
            status: PackageVersionStatus::PackageNotFound,
            description: String::new(),
            author: String::new(),
            license: String::new(),
            categories: Vec::new(),
            keywords: Vec::new(),
            repository: None,
            universe_url,
            updated_date: None,
            available_versions: Vec::new(),
            cached_versions: Vec::new(),
            replace_start_byte: parsed.replace_start_byte,
            replace_end_byte: parsed.replace_end_byte,
            has_closing_quote: parsed.has_closing_quote,
        }
    }
}

/// Formats a [`PackageHoverInfo`] into clean Markdown matching VS Code Tinymist's package hover
/// documentation (for clipboard copy and plain-text documentation fallback).
#[must_use]
pub fn format_package_hover_markdown(info: &PackageHoverInfo) -> String {
    let mut lines = Vec::new();
    lines.push(format!("# @{}/{}", info.namespace, info.name));
    lines.push(String::new());

    match &info.status {
        PackageVersionStatus::UpToDate => {
            lines.push(format!(
                "Called version: `{}` | Latest version: `{}` (Up to date)",
                info.called_version,
                info.latest_version
                    .as_deref()
                    .unwrap_or(&info.called_version)
            ));
        }
        PackageVersionStatus::UpdateAvailable { latest } => {
            lines.push(format!(
                "Called version: `{}` | Latest version: `{latest}` (Newer version available)",
                info.called_version
            ));
        }
        PackageVersionStatus::VersionNotFound { latest } => {
            if let Some(latest_ver) = latest {
                lines.push(format!(
                    "Called version: `{}` (not found) | Latest version: `{latest_ver}`",
                    info.called_version
                ));
            } else {
                lines.push(format!(
                    "Called version: `{}` (not found)",
                    info.called_version
                ));
            }
        }
        PackageVersionStatus::VersionUnspecified { latest } => {
            if let Some(latest_ver) = latest {
                lines.push(format!(
                    "Version not specified | Latest version: `{latest_ver}`"
                ));
            } else {
                lines.push("Version not specified".to_owned());
            }
        }
        PackageVersionStatus::PackageNotFound => {
            lines.push(format!(
                "Package `@{}/{}` was not found in the local or Typst Universe registry.",
                info.namespace, info.name
            ));
        }
    }

    if !info.description.trim().is_empty() {
        lines.push(String::new());
        lines.push(info.description.trim().to_owned());
    }

    let mut meta_lines = Vec::new();
    if !info.author.trim().is_empty() {
        meta_lines.push(format!("- Author: {}", info.author.trim()));
    }
    if !info.license.trim().is_empty() {
        meta_lines.push(format!("- License: {}", info.license.trim()));
    }
    if let Some(ref updated) = info.updated_date {
        meta_lines.push(format!("- Updated: {updated}"));
    }
    if !info.categories.is_empty() {
        meta_lines.push(format!("- Categories: {}", info.categories.join(", ")));
    }
    if !info.cached_versions.is_empty() {
        meta_lines.push(format!(
            "- Cached locally: {}",
            info.cached_versions.join(", ")
        ));
    }
    if let Some(ref url) = info.universe_url {
        meta_lines.push(format!("- Typst Universe: {url}"));
    }
    if let Some(ref repo) = info.repository {
        meta_lines.push(format!("- Repository: {repo}"));
    }
    if !meta_lines.is_empty() {
        lines.push(String::new());
        lines.extend(meta_lines);
    }

    if !info.available_versions.is_empty() {
        let preview: Vec<&str> = info
            .available_versions
            .iter()
            .take(12)
            .map(String::as_str)
            .collect();
        lines.push(String::new());
        lines.push(format!("Available versions: {}", preview.join(", ")));
    }

    lines.join("\n")
}

fn is_preceded_by_import_or_include(before_quote: &str) -> bool {
    let trimmed = before_quote.trim_end();
    for kw in ["import", "include"] {
        if let Some(prefix) = trimmed.strip_suffix(kw) {
            let boundary_ok = match prefix.chars().next_back() {
                None => true,
                Some(ch) => !ch.is_ascii_alphanumeric() && ch != '_' && ch != '-',
            };
            if boundary_ok {
                return true;
            }
        }
    }
    false
}

const fn is_package_spec_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'/')
}

/// Returns the total number of unique `@preview` Typst Universe packages currently indexed.
#[must_use]
pub fn typst_universe_package_count() -> usize {
    let guard = registry_lock()
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    guard.preview_count
}

/// Returns a cloned snapshot of all known `@preview`, `@local`, and custom local Typst packages.
#[must_use]
pub fn all_typst_packages() -> Vec<TypstPackageEntry> {
    let guard = registry_lock()
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    guard.indexed.iter().map(|p| p.entry.clone()).collect()
}

/// Re-scans local Typst package cache and data directories on disk and updates the in-memory
/// registry without performing any network activity.
pub fn refresh_typst_packages_from_disk() {
    let disk_packages = scan_local_package_roots(&discover_local_package_roots());
    let mut guard = registry_lock()
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    guard.rebuild_index(&disk_packages);
}

/// Synchronizes the official Typst Universe `@preview` package index online when permitted by
/// [`NetGate`] and persists a compact cache under `%LOCALAPPDATA%/EcclesiaEditor/cache`.
///
/// # Errors
///
/// Returns an error string when [`NetGate`] blocks outbound access (for example under Air-Gapped
/// Offline Mode), when the HTTP request fails or times out, or when the upstream index JSON
/// cannot be parsed.
pub fn sync_typst_universe_index_online(gate: &NetGate) -> Result<usize, String> {
    // Enforce NetGate FIRST so Air-Gapped Offline Mode is always strictly respected.
    gate.check_url(
        TYPST_PREVIEW_INDEX_URL,
        "typst:universe",
        Some(&TYPST_UNIVERSE_ALLOWLIST),
    )
    .map_err(|err| err.to_string())?;

    let cache_path = live_index_cache_path();

    // Fast path: reuse on-disk live cache if younger than 24 hours.
    if let Some(ref path) = cache_path
        && is_cache_file_fresh(path, ONLINE_INDEX_CACHE_TTL_SECS)
        && let Ok(cached_records) = load_preview_records_from_file(path)
        && !cached_records.is_empty()
    {
        return Ok(merge_preview_records_into_registry(cached_records));
    }

    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(ONLINE_FETCH_TIMEOUT_SECS)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut response = agent
        .get(TYPST_PREVIEW_INDEX_URL)
        .header(
            "User-Agent",
            "EcclesiaEditor/0.1 (Typst Universe Package Index)",
        )
        .header("Accept", "application/json")
        .call()
        .map_err(|err| format!("failed to fetch Typst Universe index: {err}"))?;

    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_INDEX_BODY_BYTES)
        .read_to_string()
        .map_err(|err| format!("failed to read Typst Universe index body: {err}"))?;

    let records = parse_upstream_preview_index_json(&body)?;
    if records.is_empty() {
        return Err("Typst Universe index response contained zero packages".to_owned());
    }

    if let Some(ref path) = cache_path {
        let _ = write_compact_cache_atomic(path, &records);
    }

    Ok(merge_preview_records_into_registry(records))
}

fn merge_preview_records_into_registry(records: Vec<CompactPackageRecord>) -> usize {
    let disk_packages = scan_local_package_roots(&discover_local_package_roots());
    let mut guard = registry_lock()
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    merge_compact_records(&mut guard.preview_base, records);
    guard.rebuild_index(&disk_packages);
    guard.indexed.len()
}

/// Ranks Typst package completions for `ctx` across namespace selection, package search, and
/// version-picker modes.
#[must_use]
pub fn search_typst_packages(
    ctx: &PackageImportContext,
    limit: usize,
) -> Vec<PackageCompletionCandidate> {
    if limit == 0 {
        return Vec::new();
    }
    let guard = registry_lock()
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    search_indexed_packages(
        &guard.indexed,
        guard.preview_count,
        guard.local_count,
        ctx,
        limit,
    )
}

fn search_indexed_packages(
    indexed: &[IndexedPackage],
    preview_count: usize,
    local_count: usize,
    ctx: &PackageImportContext,
    limit: usize,
) -> Vec<PackageCompletionCandidate> {
    if limit == 0 {
        return Vec::new();
    }

    if !ctx.has_slash {
        return search_namespace_mode(indexed, preview_count, local_count, ctx, limit);
    }

    if let Some(ref ver_prefix) = ctx.version_prefix {
        return search_version_mode(indexed, ctx, ver_prefix, limit);
    }

    search_package_mode(indexed, ctx, limit)
}

fn search_namespace_mode(
    indexed: &[IndexedPackage],
    preview_count: usize,
    local_count: usize,
    ctx: &PackageImportContext,
    limit: usize,
) -> Vec<PackageCompletionCandidate> {
    let ns_query = ctx.namespace.trim().to_ascii_lowercase();
    let mut out = Vec::new();

    if namespace_matches(&ns_query, "preview") {
        out.push(PackageCompletionCandidate {
            namespace: "preview".to_owned(),
            name: String::new(),
            version: String::new(),
            latest_version: String::new(),
            all_versions: Vec::new(),
            updated_date: None,
            spec: "@preview/".to_owned(),
            insert_text: "@preview/".to_owned(),
            description: format!(
                "Official Typst Universe registry ({preview_count} packages available offline)"
            ),
            categories: vec!["registry".to_owned()],
            keywords: vec!["preview".to_owned(), "universe".to_owned()],
            license: String::new(),
            author: "Typst Universe".to_owned(),
            repository: "https://typst.app/universe".to_owned(),
            cached_locally: false,
            is_version_pick: false,
            is_namespace_pick: true,
            keep_open_after_insert: true,
        });
    }

    if out.len() < limit && namespace_matches(&ns_query, "local") {
        let local_desc = if local_count == 0 {
            "Local machine Typst packages (@local)".to_owned()
        } else if local_count == 1 {
            "Local machine Typst packages (1 package discovered on disk)".to_owned()
        } else {
            format!("Local machine Typst packages ({local_count} packages discovered on disk)")
        };
        out.push(PackageCompletionCandidate {
            namespace: "local".to_owned(),
            name: String::new(),
            version: String::new(),
            latest_version: String::new(),
            all_versions: Vec::new(),
            updated_date: None,
            spec: "@local/".to_owned(),
            insert_text: "@local/".to_owned(),
            description: local_desc,
            categories: vec!["local".to_owned()],
            keywords: vec!["local".to_owned()],
            license: String::new(),
            author: "Local Disk".to_owned(),
            repository: String::new(),
            cached_locally: local_count > 0,
            is_version_pick: false,
            is_namespace_pick: true,
            keep_open_after_insert: true,
        });
    }

    // Surface any custom local namespaces discovered on disk.
    let mut custom_namespaces: BTreeMap<String, usize> = BTreeMap::new();
    for item in indexed {
        let ns_lower = item.entry.namespace.to_ascii_lowercase();
        if ns_lower != "preview" && ns_lower != "local" && namespace_matches(&ns_query, &ns_lower) {
            *custom_namespaces.entry(ns_lower).or_insert(0) += 1;
        }
    }
    for (custom_ns, count) in custom_namespaces {
        if out.len() >= limit {
            break;
        }
        let spec = format!("@{custom_ns}/");
        out.push(PackageCompletionCandidate {
            namespace: custom_ns,
            name: String::new(),
            version: String::new(),
            latest_version: String::new(),
            all_versions: Vec::new(),
            updated_date: None,
            spec: spec.clone(),
            insert_text: spec,
            description: format!("Custom local namespace ({count} package(s) on disk)"),
            categories: vec!["local".to_owned()],
            keywords: Vec::new(),
            license: String::new(),
            author: "Local Disk".to_owned(),
            repository: String::new(),
            cached_locally: true,
            is_version_pick: false,
            is_namespace_pick: true,
            keep_open_after_insert: true,
        });
    }

    // Follow namespace picks with top locally cached packages matching `ns_query`.
    if out.len() < limit {
        let mut cached: Vec<&IndexedPackage> = indexed
            .iter()
            .filter(|item| {
                item.entry.is_cached()
                    && (ns_query.is_empty()
                        || namespace_matches(&ns_query, &item.entry.namespace.to_ascii_lowercase()))
            })
            .collect();
        cached.sort_by(|a, b| {
            let a_local = a.entry.namespace.eq_ignore_ascii_case("local");
            let b_local = b.entry.namespace.eq_ignore_ascii_case("local");
            b_local
                .cmp(&a_local)
                .then_with(|| {
                    a.popularity_rank
                        .unwrap_or(usize::MAX)
                        .cmp(&b.popularity_rank.unwrap_or(usize::MAX))
                })
                .then_with(|| b.entry.updated_at.cmp(&a.entry.updated_at))
                .then_with(|| a.name_lower.cmp(&b.name_lower))
        });

        for item in cached {
            if out.len() >= limit {
                break;
            }
            let ver = item
                .entry
                .cached_versions
                .first()
                .map(String::as_str)
                .unwrap_or_else(|| item.entry.latest_version());
            out.push(candidate_from_entry(
                &item.entry,
                ver,
                ctx.has_closing_quote,
                true,
                false,
            ));
        }
    }

    out
}

fn namespace_matches(query: &str, namespace: &str) -> bool {
    query.is_empty() || namespace.starts_with(query) || is_ordered_subsequence(query, namespace)
}

fn search_version_mode(
    indexed: &[IndexedPackage],
    ctx: &PackageImportContext,
    ver_prefix: &str,
    limit: usize,
) -> Vec<PackageCompletionCandidate> {
    let target_ns = if ctx.namespace.is_empty() {
        "preview"
    } else {
        ctx.namespace.as_str()
    };
    let target_name = ctx.name_prefix.trim().to_ascii_lowercase();
    if target_name.is_empty() {
        return Vec::new();
    }

    let Some(pkg) = indexed.iter().find(|item| {
        item.entry.namespace.eq_ignore_ascii_case(target_ns) && item.name_lower == target_name
    }) else {
        return Vec::new();
    };

    let needle = ver_prefix.trim().to_ascii_lowercase();
    let mut ranked: Vec<(u8, bool, usize, &str)> = Vec::new();

    for (idx, ver) in pkg.entry.versions.iter().enumerate() {
        let ver_lower = ver.to_ascii_lowercase();
        let match_tier = if needle.is_empty() || ver_lower.starts_with(&needle) {
            0u8
        } else if ver_lower.contains(&needle) {
            1u8
        } else {
            continue;
        };
        let is_cached = pkg.entry.cached_versions.iter().any(|cv| cv == ver);
        ranked.push((match_tier, !is_cached, idx, ver.as_str()));
    }

    // Prefix matches first, then locally cached versions (newest-first), then newest registry versions.
    ranked.sort_by_key(|&(tier, not_cached, idx, _)| (tier, not_cached, idx));
    ranked.truncate(limit);

    ranked
        .into_iter()
        .map(|(_, not_cached, _, ver)| {
            candidate_from_entry(&pkg.entry, ver, ctx.has_closing_quote, !not_cached, true)
        })
        .collect()
}

fn search_package_mode(
    indexed: &[IndexedPackage],
    ctx: &PackageImportContext,
    limit: usize,
) -> Vec<PackageCompletionCandidate> {
    let target_ns = if ctx.namespace.is_empty() {
        "preview"
    } else {
        ctx.namespace.as_str()
    };
    let query = ctx.name_prefix.trim().to_ascii_lowercase();

    let mut scored: Vec<(i64, &IndexedPackage)> = Vec::new();

    if query.is_empty() {
        for item in indexed {
            if !item.entry.namespace.eq_ignore_ascii_case(target_ns) {
                continue;
            }
            let mut score: i64 = 0;
            if item.entry.is_cached() {
                score += 1_000_000;
            }
            if let Some(rank) = item.popularity_rank {
                score += 500_000 - (rank as i64 * 1_000);
            }
            // Gentle recency ordering among non-curated packages.
            score += (item.entry.updated_at / 86_400).min(100_000) as i64;
            scored.push((score, item));
        }
    } else {
        for item in indexed {
            if !item.entry.namespace.eq_ignore_ascii_case(target_ns) {
                continue;
            }
            let Some(base_score) = score_package_match(item, &query) else {
                continue;
            };
            let mut score = base_score;
            if item.entry.is_cached() {
                score += 3_500;
            }
            if let Some(rank) = item.popularity_rank {
                let total_pop = POPULAR_PREVIEW_PACKAGES.len() as i64;
                score += (total_pop - rank as i64).max(1) * 60;
            }
            score += ((item.entry.updated_at / 86_400).min(25_000) as i64) / 25;
            scored.push((score, item));
        }
    }

    scored.sort_by(|(score_a, a), (score_b, b)| {
        score_b
            .cmp(score_a)
            .then_with(|| a.name_lower.cmp(&b.name_lower))
    });
    scored.truncate(limit);

    scored
        .into_iter()
        .map(|(_, item)| {
            candidate_from_entry(
                &item.entry,
                item.entry.latest_version(),
                ctx.has_closing_quote,
                item.entry.is_cached(),
                false,
            )
        })
        .collect()
}

fn score_package_match(item: &IndexedPackage, query: &str) -> Option<i64> {
    let name = item.name_lower.as_str();

    // 1. Exact package name match.
    if name == query {
        return Some(100_000);
    }

    // 2. Package name prefix match (prefer shorter / closer names).
    if name.starts_with(query) {
        let extra = name.len().saturating_sub(query.len()) as i64;
        return Some(80_000 - extra * 20);
    }

    // 3. Hyphen word-boundary prefix match (for example `"math"` -> `clean-math-paper`).
    if name
        .split(['-', '_'])
        .skip(1)
        .any(|segment| segment.starts_with(query))
    {
        return Some(65_000 - (name.len() as i64 * 10));
    }

    // 4. Package name substring match.
    if let Some(pos) = name.find(query) {
        return Some(50_000 - (pos as i64 * 10) - (name.len() as i64 * 5));
    }

    // 5. Exact or prefix match against manifest keywords or categories.
    let mut kw_best: Option<i64> = None;
    for kw in item
        .keywords_lower
        .iter()
        .chain(item.categories_lower.iter())
    {
        if kw == query {
            kw_best = Some(40_000);
            break;
        }
        if kw.starts_with(query) {
            kw_best = Some(kw_best.map_or(34_000, |prev| prev.max(34_000)));
        }
    }
    if let Some(score) = kw_best {
        return Some(score);
    }

    // 6. Fuzzy ordered subsequence match on package name (e.g. `"ctz"` -> `cetz`, `"tyng"` -> `touying`).
    if query.len() >= 2
        && let Some(fuzzy_bonus) = fuzzy_subsequence_score(query, name)
    {
        return Some(25_000 + fuzzy_bonus);
    }

    // 7. Keyword/category substring match or description match.
    if item
        .keywords_lower
        .iter()
        .chain(item.categories_lower.iter())
        .any(|kw| kw.contains(query))
    {
        return Some(18_000);
    }

    if let Some(pos) = item.desc_lower.find(query) {
        let word_boundary = pos == 0
            || item
                .desc_lower
                .as_bytes()
                .get(pos - 1)
                .is_some_and(|b| !b.is_ascii_alphanumeric());
        let bonus = if word_boundary { 4_000 } else { 0 };
        return Some(12_000 + bonus - (pos.min(200) as i64));
    }

    None
}

fn is_ordered_subsequence(needle: &str, haystack: &str) -> bool {
    let mut h_bytes = haystack.bytes();
    for nb in needle.bytes() {
        if !h_bytes.any(|hb| hb == nb) {
            return false;
        }
    }
    true
}

/// Computes a bounded fuzzy subsequence score for ASCII lowercase `needle` in `haystack`.
/// Rewards leading-char match, consecutive runs, word boundaries, and compact spans.
fn fuzzy_subsequence_score(needle: &str, haystack: &str) -> Option<i64> {
    let n = needle.as_bytes();
    let h = haystack.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return None;
    }

    let mut hi = 0usize;
    let mut prev_match: Option<usize> = None;
    let mut first_match = 0usize;
    let mut last_match = 0usize;
    let mut bonus: i64 = 0;

    for (ni, &nb) in n.iter().enumerate() {
        let mut found = None;
        while hi < h.len() {
            if h[hi] == nb {
                found = Some(hi);
                hi += 1;
                break;
            }
            hi += 1;
        }
        let pos = found?;
        if ni == 0 {
            first_match = pos;
            if pos == 0 {
                bonus += 600;
            }
        }
        last_match = pos;
        if let Some(prev) = prev_match {
            if pos == prev + 1 {
                bonus += 350;
            } else {
                bonus -= ((pos - prev - 1) as i64).min(12) * 25;
            }
        }
        if pos > 0 && matches!(h[pos - 1], b'-' | b'_') {
            bonus += 400;
        }
        prev_match = Some(pos);
    }

    let span_penalty = (last_match.saturating_sub(first_match) as i64) * 20;
    let len_penalty = (h.len().saturating_sub(n.len()) as i64) * 15;
    Some((bonus - span_penalty - len_penalty).clamp(-2_000, 4_000))
}

fn candidate_from_entry(
    entry: &TypstPackageEntry,
    version: &str,
    has_closing_quote: bool,
    cached_locally: bool,
    is_version_pick: bool,
) -> PackageCompletionCandidate {
    let spec = if version.is_empty() {
        format!("@{}/{}", entry.namespace, entry.name)
    } else {
        format!("@{}/{}:{version}", entry.namespace, entry.name)
    };
    let insert_text = if has_closing_quote {
        spec.clone()
    } else {
        format!("{spec}\"")
    };
    PackageCompletionCandidate {
        namespace: entry.namespace.clone(),
        name: entry.name.clone(),
        version: version.to_owned(),
        latest_version: entry.latest_version().to_owned(),
        all_versions: entry.versions.clone(),
        updated_date: format_unix_date_ymd(entry.updated_at),
        spec,
        insert_text,
        description: entry.description.clone(),
        categories: entry.categories.clone(),
        keywords: entry.keywords.clone(),
        license: entry.license.clone(),
        author: entry.author.clone(),
        repository: entry.repository.clone(),
        cached_locally,
        is_version_pick,
        is_namespace_pick: false,
        keep_open_after_insert: false,
    }
}

// =============================================================================
// Snapshot Decompression, Live Index Parsing & Local Disk Discovery
// =============================================================================

fn load_embedded_preview_records() -> BTreeMap<String, CompactPackageRecord> {
    let mut decoder = GzDecoder::new(EMBEDDED_PREVIEW_INDEX_GZ);
    let mut json_bytes = Vec::with_capacity(1024 * 1024);
    if decoder.read_to_end(&mut json_bytes).is_err() {
        return BTreeMap::new();
    }
    let records: Vec<CompactPackageRecord> = match serde_json::from_slice(&json_bytes) {
        Ok(list) => list,
        Err(_) => return BTreeMap::new(),
    };
    let mut map = BTreeMap::new();
    merge_compact_records(&mut map, records);
    map
}

fn live_index_cache_path() -> Option<PathBuf> {
    dirs::data_local_dir().or_else(dirs::cache_dir).map(|base| {
        base.join("EcclesiaEditor")
            .join("cache")
            .join("typst-preview-index.json")
    })
}

fn is_cache_file_fresh(path: &Path, ttl_secs: u64) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    let Ok(elapsed) = SystemTime::now().duration_since(modified) else {
        return false;
    };
    elapsed.as_secs() < ttl_secs
}

fn load_preview_records_from_file(path: &Path) -> Result<Vec<CompactPackageRecord>, String> {
    let raw = fs::read_to_string(path).map_err(|err| err.to_string())?;
    if let Ok(compact) = serde_json::from_str::<Vec<CompactPackageRecord>>(&raw) {
        return Ok(compact);
    }
    parse_upstream_preview_index_json(&raw)
}

fn write_compact_cache_atomic(path: &Path, records: &[CompactPackageRecord]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let json = serde_json::to_vec(records).map_err(|err| err.to_string())?;
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, &json).map_err(|err| err.to_string())?;
    if fs::rename(&tmp_path, path).is_err() {
        // Windows `rename` can fail if target exists and is momentarily read; fall back directly.
        fs::write(path, &json).map_err(|err| err.to_string())?;
        let _ = fs::remove_file(&tmp_path);
    }
    Ok(())
}

/// Parses the official Typst Universe `https://packages.typst.org/preview/index.json` array
/// (one manifest object per version) into deduplicated compact package records sorted newest-first.
fn parse_upstream_preview_index_json(raw: &str) -> Result<Vec<CompactPackageRecord>, String> {
    let manifests: Vec<UpstreamPackageManifest> = serde_json::from_str(raw)
        .map_err(|err| format!("invalid Typst Universe index JSON: {err}"))?;

    struct Acc {
        versions: Vec<String>,
        best_version: String,
        record: CompactPackageRecord,
    }

    let mut grouped: HashMap<String, Acc> = HashMap::new();
    for m in manifests {
        let name = m.name.trim().to_owned();
        let version = m.version.trim().to_owned();
        if name.is_empty() || version.is_empty() {
            continue;
        }
        let author = m
            .authors
            .first()
            .map(|a| strip_author_contact(a))
            .unwrap_or_default();
        let updated_at = m.updated_at.unwrap_or(0);

        if let Some(acc) = grouped.get_mut(&name) {
            acc.versions.push(version.clone());
            acc.record.u = acc.record.u.max(updated_at);
            if compare_semver_desc(&version, &acc.best_version) == Ordering::Less {
                acc.best_version = version;
                if let Some(desc) = m.description.filter(|s| !s.trim().is_empty()) {
                    acc.record.d = desc;
                }
                if !m.categories.is_empty() {
                    acc.record.c = m.categories;
                }
                if !m.keywords.is_empty() {
                    acc.record.k = m.keywords;
                }
                if let Some(lic) = m.license.filter(|s| !s.trim().is_empty()) {
                    acc.record.l = lic;
                }
                if !author.is_empty() {
                    acc.record.a = author;
                }
                if let Some(repo) = m.repository.filter(|s| !s.trim().is_empty()) {
                    acc.record.r = repo;
                }
            }
        } else {
            grouped.insert(
                name.clone(),
                Acc {
                    versions: vec![version.clone()],
                    best_version: version,
                    record: CompactPackageRecord {
                        n: name,
                        v: Vec::new(),
                        d: m.description.unwrap_or_default(),
                        c: m.categories,
                        k: m.keywords,
                        l: m.license.unwrap_or_default(),
                        a: author,
                        r: m.repository.unwrap_or_default(),
                        u: updated_at,
                    },
                },
            );
        }
    }

    let mut out: Vec<CompactPackageRecord> = grouped
        .into_values()
        .map(|mut acc| {
            sort_and_dedup_versions(&mut acc.versions);
            acc.record.v = acc.versions;
            acc.record
        })
        .collect();
    out.sort_by(|a, b| a.n.cmp(&b.n));
    Ok(out)
}

fn merge_compact_records(
    target: &mut BTreeMap<String, CompactPackageRecord>,
    incoming: Vec<CompactPackageRecord>,
) {
    for mut rec in incoming {
        if rec.n.is_empty() {
            continue;
        }
        sort_and_dedup_versions(&mut rec.v);
        if let Some(existing) = target.get_mut(&rec.n) {
            let incoming_newer = rec.u >= existing.u
                || (rec
                    .v
                    .first()
                    .zip(existing.v.first())
                    .is_some_and(|(a, b)| compare_semver_desc(a, b) == Ordering::Less));
            existing.v.extend(rec.v);
            sort_and_dedup_versions(&mut existing.v);
            existing.u = existing.u.max(rec.u);
            if incoming_newer {
                if !rec.d.is_empty() {
                    existing.d = rec.d;
                }
                if !rec.c.is_empty() {
                    existing.c = rec.c;
                }
                if !rec.k.is_empty() {
                    existing.k = rec.k;
                }
                if !rec.l.is_empty() {
                    existing.l = rec.l;
                }
                if !rec.a.is_empty() {
                    existing.a = rec.a;
                }
                if !rec.r.is_empty() {
                    existing.r = rec.r;
                }
            }
        } else {
            target.insert(rec.n.clone(), rec);
        }
    }
}

fn discover_local_package_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut push_unique = |path: PathBuf| {
        if !roots.contains(&path) {
            roots.push(path);
        }
    };

    for env_key in ["TYPST_PACKAGE_PATH", "TYPST_PACKAGE_CACHE_PATH"] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                push_unique(PathBuf::from(trimmed));
            }
        }
    }
    if let Some(data_dir) = dirs::data_dir() {
        push_unique(data_dir.join("typst").join("packages"));
    }
    if let Some(cache_dir) = dirs::cache_dir() {
        push_unique(cache_dir.join("typst").join("packages"));
    }
    if let Some(local_dir) = dirs::data_local_dir() {
        push_unique(local_dir.join("typst").join("packages"));
    }
    roots
}

#[derive(Debug, Default)]
struct LocalManifestMeta {
    description: String,
    categories: Vec<String>,
    keywords: Vec<String>,
    license: String,
    author: String,
    repository: String,
}

#[derive(Debug, Default)]
struct DiskPackageScan {
    versions: BTreeSet<String>,
    best_version: String,
    meta: LocalManifestMeta,
    updated_at: u64,
}

fn scan_local_package_roots(roots: &[PathBuf]) -> BTreeMap<(String, String), DiskPackageScan> {
    let mut found: BTreeMap<(String, String), DiskPackageScan> = BTreeMap::new();

    for root in roots {
        let Ok(ns_entries) = fs::read_dir(root) else {
            continue;
        };
        for ns_entry in ns_entries.flatten() {
            let ns_path = ns_entry.path();
            if !ns_path.is_dir() {
                continue;
            }
            let Some(ns_name) = ns_entry.file_name().to_str().map(str::to_ascii_lowercase) else {
                continue;
            };
            if ns_name.is_empty() || ns_name.starts_with('.') {
                continue;
            }

            let Ok(pkg_entries) = fs::read_dir(&ns_path) else {
                continue;
            };
            for pkg_entry in pkg_entries.flatten() {
                let pkg_path = pkg_entry.path();
                if !pkg_path.is_dir() {
                    continue;
                }
                let Some(pkg_name) = pkg_entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if pkg_name.is_empty() || pkg_name.starts_with('.') {
                    continue;
                }

                let Ok(ver_entries) = fs::read_dir(&pkg_path) else {
                    continue;
                };
                for ver_entry in ver_entries.flatten() {
                    let ver_path = ver_entry.path();
                    if !ver_path.is_dir() {
                        continue;
                    }
                    let Some(ver_name) = ver_entry.file_name().to_str().map(str::to_owned) else {
                        continue;
                    };
                    if ver_name.is_empty() || ver_name.starts_with('.') {
                        continue;
                    }
                    let manifest_path = ver_path.join("typst.toml");
                    let has_manifest = manifest_path.is_file();
                    if !has_manifest && parse_semver_tuple(&ver_name).is_none() {
                        continue;
                    }

                    let mtime_secs = fs::metadata(&manifest_path)
                        .or_else(|_| fs::metadata(&ver_path))
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs());

                    let scan = found
                        .entry((ns_name.clone(), pkg_name.clone()))
                        .or_default();
                    scan.versions.insert(ver_name.clone());
                    scan.updated_at = scan.updated_at.max(mtime_secs);

                    let should_read_meta = scan.best_version.is_empty()
                        || compare_semver_desc(&ver_name, &scan.best_version) == Ordering::Less;
                    if should_read_meta && has_manifest {
                        if let Ok(toml_text) = fs::read_to_string(&manifest_path) {
                            scan.meta = parse_typst_toml_metadata(&toml_text);
                            scan.best_version = ver_name;
                        }
                    } else if scan.best_version.is_empty() {
                        scan.best_version = ver_name;
                    }
                }
            }
        }
    }

    found
}

/// Lightweight parser for `[package]` metadata fields in local `typst.toml` manifests.
fn parse_typst_toml_metadata(toml_text: &str) -> LocalManifestMeta {
    let mut meta = LocalManifestMeta::default();
    let mut in_package = false;
    let lines: Vec<&str> = toml_text.lines().collect();
    let mut idx = 0usize;

    while idx < lines.len() {
        let trimmed = strip_toml_comment(lines[idx]).trim();
        idx += 1;
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_package = trimmed == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some((raw_key, raw_val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        let mut val = raw_val.trim().to_owned();

        // Support multi-line TOML string arrays (`authors = [\n  "...",\n]`).
        if val.starts_with('[') && !val.contains(']') {
            while idx < lines.len() {
                let next_part = strip_toml_comment(lines[idx]).trim();
                idx += 1;
                val.push(' ');
                val.push_str(next_part);
                if next_part.contains(']') {
                    break;
                }
            }
        }

        match key {
            "description" => {
                if let Some(s) = parse_toml_string(&val) {
                    meta.description = s;
                }
            }
            "license" => {
                if let Some(s) = parse_toml_string(&val) {
                    meta.license = s;
                }
            }
            "repository" => {
                if let Some(s) = parse_toml_string(&val) {
                    meta.repository = s;
                }
            }
            "authors" => {
                let authors = parse_toml_string_array(&val);
                if let Some(first) = authors.first() {
                    meta.author = strip_author_contact(first);
                }
            }
            "categories" => {
                meta.categories = parse_toml_string_array(&val);
            }
            "keywords" => {
                meta.keywords = parse_toml_string_array(&val);
            }
            _ => {}
        }
    }

    meta
}

fn strip_toml_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_double = false;
    let mut in_single = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_double {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
        } else if in_single {
            if b == b'\'' {
                in_single = false;
            }
        } else if b == b'"' {
            in_double = true;
        } else if b == b'\'' {
            in_single = true;
        } else if b == b'#' {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn parse_toml_string(val: &str) -> Option<String> {
    let trimmed = val.trim();
    if let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return Some(unescape_toml_basic_string(inner));
    }
    if let Some(inner) = trimmed
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    {
        return Some(inner.to_owned());
    }
    None
}

fn unescape_toml_basic_string(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => break,
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn parse_toml_string_array(val: &str) -> Vec<String> {
    let trimmed = val.trim();
    let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i + 1;
            i += 1;
            while i < bytes.len() {
                if quote == b'"' && bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    break;
                }
                i += 1;
            }
            if i <= bytes.len() {
                let raw_item = &inner[start..i.min(bytes.len())];
                let item = if quote == b'"' {
                    unescape_toml_basic_string(raw_item)
                } else {
                    raw_item.to_owned()
                };
                if !item.trim().is_empty() {
                    out.push(item);
                }
            }
        }
        i += 1;
    }
    out
}

fn strip_author_contact(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((name_part, _)) = trimmed.split_once('<') {
        let clean = name_part.trim();
        if !clean.is_empty() {
            return clean.to_owned();
        }
    }
    trimmed.to_owned()
}

fn parse_semver_tuple(ver: &str) -> Option<(u32, u32, u32, bool)> {
    let trimmed = ver.trim().strip_prefix('v').unwrap_or_else(|| ver.trim());
    let (core, is_prerelease) = match trimmed.split_once('-') {
        Some((c, _)) => (c, true),
        None => (trimmed.split_once('+').map_or(trimmed, |(c, _)| c), false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, is_prerelease))
}

/// Orders semver version strings newest-first (higher version compares `Ordering::Less`).
fn compare_semver_desc(a: &str, b: &str) -> Ordering {
    match (parse_semver_tuple(a), parse_semver_tuple(b)) {
        (Some((a_maj, a_min, a_pat, a_pre)), Some((b_maj, b_min, b_pat, b_pre))) => b_maj
            .cmp(&a_maj)
            .then_with(|| b_min.cmp(&a_min))
            .then_with(|| b_pat.cmp(&a_pat))
            // Stable release outranks pre-release of the same core tuple.
            .then_with(|| a_pre.cmp(&b_pre))
            .then_with(|| b.cmp(a)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => b.cmp(a),
    }
}

fn sort_and_dedup_versions(versions: &mut Vec<String>) {
    versions.retain(|v| !v.trim().is_empty());
    versions.sort_by(|a, b| compare_semver_desc(a, b));
    versions.dedup();
}

#[cfg(test)]
mod tests {
    use ecclesia_net::{GateDecision, NetworkMode};

    use super::*;

    #[test]
    fn embedded_snapshot_decompresses_with_official_packages() {
        let count = typst_universe_package_count();
        assert!(
            count >= 1500,
            "expected >= 1500 official @preview packages, got {count}"
        );

        let all = all_typst_packages();
        for required in ["cetz", "touying", "fletcher", "codly"] {
            let entry = all
                .iter()
                .find(|p| p.namespace == "preview" && p.name == required)
                .unwrap_or_else(|| panic!("expected embedded package `{required}`"));
            assert!(
                !entry.versions.is_empty(),
                "expected versions for `{required}`"
            );
            assert_eq!(entry.latest_version(), entry.versions[0].as_str());
            assert!(
                !entry.description.is_empty(),
                "expected description for `{required}`"
            );
            // Verify versions are sorted newest-first.
            for win in entry.versions.windows(2) {
                assert_ne!(
                    compare_semver_desc(&win[0], &win[1]),
                    Ordering::Greater,
                    "versions for `{required}` not newest-first: {:?}",
                    entry.versions
                );
            }
        }
    }

    #[test]
    fn detect_context_parses_import_include_namespaces_versions_and_quotes() {
        // 1. `#import "@preview/"` with closing quote
        let src1 = "#import \"@preview/\"";
        let ctx1 = detect_package_import_context(src1, src1.len() - 1)
            .expect("expected context for #import \"@preview/\"");
        assert_eq!(ctx1.namespace, "preview");
        assert!(ctx1.has_slash);
        assert_eq!(ctx1.name_prefix, "");
        assert_eq!(ctx1.version_prefix, None);
        assert!(ctx1.has_closing_quote);
        assert!(ctx1.is_import_or_include);
        assert_eq!(
            &src1[ctx1.replace_start_byte..ctx1.replace_end_byte],
            "@preview/"
        );

        // 2. `#import "@preview/cet` without closing quote
        let src2 = "#import \"@preview/cet";
        let ctx2 = detect_package_import_context(src2, src2.len())
            .expect("expected context for unclosed #import \"@preview/cet");
        assert_eq!(ctx2.namespace, "preview");
        assert!(ctx2.has_slash);
        assert_eq!(ctx2.name_prefix, "cet");
        assert_eq!(ctx2.version_prefix, None);
        assert!(!ctx2.has_closing_quote);
        assert!(ctx2.is_import_or_include);
        assert_eq!(
            &src2[ctx2.replace_start_byte..ctx2.replace_end_byte],
            "@preview/cet"
        );

        // 3. `#import "@preview/cetz:0."` version-picker mode
        let src3 = "#import \"@preview/cetz:0.\"";
        let ctx3 = detect_package_import_context(src3, src3.len() - 1)
            .expect("expected version-picker context");
        assert_eq!(ctx3.namespace, "preview");
        assert!(ctx3.has_slash);
        assert_eq!(ctx3.name_prefix, "cetz");
        assert_eq!(ctx3.version_prefix.as_deref(), Some("0."));
        assert!(ctx3.has_closing_quote);
        assert_eq!(
            &src3[ctx3.replace_start_byte..ctx3.replace_end_byte],
            "@preview/cetz:0."
        );

        // 4. Editing mid-version preserves full replacement span up to closing quote
        let src4 = "#import \"@preview/cetz:0.3.2\": *";
        let caret4 = src4.find(".2").expect("version tail");
        let ctx4 =
            detect_package_import_context(src4, caret4).expect("expected mid-version context");
        assert_eq!(ctx4.name_prefix, "cetz");
        assert_eq!(ctx4.version_prefix.as_deref(), Some("0.3"));
        assert!(ctx4.has_closing_quote);
        assert_eq!(
            &src4[ctx4.replace_start_byte..ctx4.replace_end_byte],
            "@preview/cetz:0.3.2"
        );

        // 5. `#import "@local/my"` and `#include "@preview/foo"`
        let src5 = "#import \"@local/my\"";
        let ctx5 =
            detect_package_import_context(src5, src5.len() - 1).expect("expected @local context");
        assert_eq!(ctx5.namespace, "local");
        assert!(ctx5.has_slash);
        assert_eq!(ctx5.name_prefix, "my");
        assert!(ctx5.is_import_or_include);

        let src6 = "#include \"@preview/foo\"";
        let ctx6 =
            detect_package_import_context(src6, src6.len() - 1).expect("expected #include context");
        assert_eq!(ctx6.namespace, "preview");
        assert_eq!(ctx6.name_prefix, "foo");
        assert!(ctx6.is_import_or_include);

        // 6. Namespace-only `#import "@pre"` and bare string literal `"@preview/cet"`
        let src7 = "#import \"@pre\"";
        let ctx7 = detect_package_import_context(src7, src7.len() - 1)
            .expect("expected namespace prefix context");
        assert_eq!(ctx7.namespace, "pre");
        assert!(!ctx7.has_slash);
        assert!(ctx7.is_import_or_include);

        let src8 = "#let spec = \"@preview/cet\"";
        let ctx8 = detect_package_import_context(src8, src8.len() - 1)
            .expect("expected explicit @preview/ string context");
        assert_eq!(ctx8.namespace, "preview");
        assert_eq!(ctx8.name_prefix, "cet");
        assert!(!ctx8.is_import_or_include);
    }

    #[test]
    fn detect_context_rejects_regular_strings_prose_comments_and_closed_imports() {
        // Regular relative import string
        let rel = "#import \"helpers.typ\"";
        assert!(detect_package_import_context(rel, rel.len() - 1).is_none());

        // Cursor after closing quote
        let after = "#import \"@preview/cetz:0.3.4\": *";
        assert!(detect_package_import_context(after, after.len()).is_none());

        // Non-import string with `@` that isn't `@preview/` or `@local/`
        let email = "#let contact = \"@support\"";
        assert!(detect_package_import_context(email, email.len() - 1).is_none());

        // Plain prose citation
        let prose = "See @knuth1984 for details.";
        assert!(detect_package_import_context(prose, 10).is_none());

        // Line comment
        let comment = "// #import \"@preview/cet";
        assert!(detect_package_import_context(comment, comment.len()).is_none());

        // Inline raw code
        let raw = "`#import \"@preview/cet`";
        assert!(detect_package_import_context(raw, raw.len() - 1).is_none());
    }

    #[test]
    fn search_ranks_namespaces_prefixes_fuzzy_keywords_and_versions() {
        // Namespace mode (`#import "@"`): suggests `@preview/` and `@local/` with keep_open.
        let ns_src = "#import \"@\"";
        let ns_ctx = detect_package_import_context(ns_src, ns_src.len() - 1).unwrap();
        let ns_hits = search_typst_packages(&ns_ctx, 10);
        assert!(ns_hits.len() >= 2);
        assert_eq!(ns_hits[0].spec, "@preview/");
        assert!(ns_hits[0].is_namespace_pick);
        assert!(ns_hits[0].keep_open_after_insert);
        assert_eq!(ns_hits[0].insert_text, "@preview/");
        assert!(
            ns_hits
                .iter()
                .any(|c| c.spec == "@local/" && c.is_namespace_pick && c.keep_open_after_insert)
        );

        // Prefix match (`"cet"`): `cetz` is #1, `cetz-plot` is near the top.
        let cet_closed = "#import \"@preview/cet\"";
        let cet_ctx = detect_package_import_context(cet_closed, cet_closed.len() - 1).unwrap();
        let cet_hits = search_typst_packages(&cet_ctx, 10);
        assert_eq!(cet_hits[0].name, "cetz");
        assert!(!cet_hits[0].insert_text.ends_with('"'));
        assert!(
            cet_hits.iter().take(6).any(|c| c.name == "cetz-plot"),
            "expected cetz-plot near top: {:?}",
            cet_hits.iter().take(6).map(|c| &c.name).collect::<Vec<_>>()
        );

        // Unclosed quote appends closing `"` on full package insertion.
        let cet_open = "#import \"@preview/cet";
        let cet_open_ctx = detect_package_import_context(cet_open, cet_open.len()).unwrap();
        let cet_open_hits = search_typst_packages(&cet_open_ctx, 5);
        assert_eq!(cet_open_hits[0].name, "cetz");
        assert!(
            cet_open_hits[0].insert_text.ends_with('"'),
            "expected closing quote for unclosed import, got {}",
            cet_open_hits[0].insert_text
        );
        let mut applied = cet_open.to_owned();
        applied.replace_range(
            cet_open_ctx.replace_start_byte..cet_open_ctx.replace_end_byte,
            &cet_open_hits[0].insert_text,
        );
        assert!(applied.starts_with("#import \"@preview/cetz:"));
        assert!(applied.ends_with('"'));

        // Fuzzy ordered subsequence (`"ctz"` -> `cetz`, `"tyng"` -> `touying`).
        let ctz_src = "#import \"@preview/ctz\"";
        let ctz_ctx = detect_package_import_context(ctz_src, ctz_src.len() - 1).unwrap();
        let ctz_hits = search_typst_packages(&ctz_ctx, 10);
        assert!(
            ctz_hits.iter().take(5).any(|c| c.name == "cetz"),
            "expected fuzzy `ctz` to match `cetz`: {:?}",
            ctz_hits.iter().take(5).map(|c| &c.name).collect::<Vec<_>>()
        );

        let tyng_src = "#import \"@preview/tyng\"";
        let tyng_ctx = detect_package_import_context(tyng_src, tyng_src.len() - 1).unwrap();
        let tyng_hits = search_typst_packages(&tyng_ctx, 10);
        assert!(
            tyng_hits.iter().take(5).any(|c| c.name == "touying"),
            "expected fuzzy `tyng` to match `touying`: {:?}",
            tyng_hits
                .iter()
                .take(5)
                .map(|c| &c.name)
                .collect::<Vec<_>>()
        );

        // Keyword / description search (`"slide"` -> `touying`/`polylux`, `"diagram"` -> `fletcher`).
        let slide_src = "#import \"@preview/slide\"";
        let slide_ctx = detect_package_import_context(slide_src, slide_src.len() - 1).unwrap();
        let slide_hits = search_typst_packages(&slide_ctx, 25);
        assert!(
            slide_hits
                .iter()
                .any(|c| c.name == "touying" || c.name == "polylux"),
            "expected `slide` query to surface touying or polylux"
        );

        let diag_src = "#import \"@preview/diagram\"";
        let diag_ctx = detect_package_import_context(diag_src, diag_src.len() - 1).unwrap();
        let diag_hits = search_typst_packages(&diag_ctx, 25);
        assert!(
            diag_hits.iter().any(|c| c.name == "fletcher"),
            "expected `diagram` query to surface fletcher"
        );

        // Version-picker mode (`#import "@preview/cetz:0.3"`).
        let ver_src = "#import \"@preview/cetz:0.3\"";
        let ver_ctx = detect_package_import_context(ver_src, ver_src.len() - 1).unwrap();
        let ver_hits = search_typst_packages(&ver_ctx, 10);
        assert!(!ver_hits.is_empty());
        assert!(ver_hits.iter().all(|c| c.is_version_pick));
        assert!(ver_hits.iter().all(|c| c.version.starts_with("0.3")));
        assert!(
            ver_hits
                .iter()
                .all(|c| c.spec.starts_with("@preview/cetz:0.3"))
        );
    }

    #[test]
    fn upstream_index_parser_toml_parser_and_cached_ranking_work() {
        let upstream_json = r#"[
            {
                "name": "demo-pkg",
                "version": "0.1.0",
                "description": "Old summary",
                "authors": ["Ada Lovelace <ada@example.org>"],
                "license": "MIT",
                "updatedAt": 1700000000
            },
            {
                "name": "demo-pkg",
                "version": "0.2.1",
                "description": "Latest summary",
                "categories": ["visualization"],
                "keywords": ["graph", "chart"],
                "authors": ["Ada Lovelace <https://example.org>"],
                "license": "Apache-2.0",
                "repository": "https://github.com/example/demo-pkg",
                "updatedAt": 1750000000
            }
        ]"#;
        let parsed = parse_upstream_preview_index_json(upstream_json).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].n, "demo-pkg");
        assert_eq!(parsed[0].v, vec!["0.2.1", "0.1.0"]);
        assert_eq!(parsed[0].d, "Latest summary");
        assert_eq!(parsed[0].a, "Ada Lovelace");
        assert_eq!(parsed[0].l, "Apache-2.0");

        let toml = r#"
[package]
name = "my-local"
version = "0.1.0"
description = "Custom department template"
license = "MIT"
authors = [
  "Grace Hopper <grace@example.org>",
]
categories = ["report"]
keywords = ["internal", "memo"]
"#;
        let meta = parse_typst_toml_metadata(toml);
        assert_eq!(meta.description, "Custom department template");
        assert_eq!(meta.license, "MIT");
        assert_eq!(meta.author, "Grace Hopper");
        assert_eq!(meta.categories, vec!["report"]);
        assert_eq!(meta.keywords, vec!["internal", "memo"]);

        // Verify locally cached versions rank first in version-picker mode deterministically.
        let synthetic = vec![IndexedPackage::from_entry(TypstPackageEntry {
            namespace: "preview".to_owned(),
            name: "demo-pkg".to_owned(),
            versions: vec!["0.5.0".to_owned(), "0.4.0".to_owned(), "0.3.0".to_owned()],
            description: "Synthetic test package".to_owned(),
            categories: Vec::new(),
            keywords: Vec::new(),
            license: "MIT".to_owned(),
            author: "Tester".to_owned(),
            repository: String::new(),
            updated_at: 1_750_000_000,
            cached_versions: vec!["0.4.0".to_owned()],
        })];
        let ctx = PackageImportContext {
            namespace: "preview".to_owned(),
            has_slash: true,
            name_prefix: "demo-pkg".to_owned(),
            version_prefix: Some(String::new()),
            current_full_version: None,
            replace_start_byte: 9,
            replace_end_byte: 27,
            has_closing_quote: true,
            is_import_or_include: true,
        };
        let picks = search_indexed_packages(&synthetic, 1, 0, &ctx, 5);
        assert_eq!(picks.len(), 3);
        assert_eq!(picks[0].version, "0.4.0");
        assert!(picks[0].cached_locally);
        assert_eq!(picks[1].version, "0.5.0");
        assert!(!picks[1].cached_locally);
        assert_eq!(picks[2].version, "0.3.0");
    }

    #[test]
    fn online_sync_refuses_cleanly_in_offline_mode() {
        let gate = NetGate::new(NetworkMode::Offline);
        let err = sync_typst_universe_index_online(&gate)
            .expect_err("offline NetGate must reject online Typst Universe sync");
        assert!(
            err.to_ascii_lowercase().contains("offline"),
            "expected offline refusal error, got: {err}"
        );
        let activity = gate.recent_activity();
        assert_eq!(activity.len(), 1);
        assert_eq!(activity[0].decision, GateDecision::Blocked);
        assert_eq!(activity[0].target, "packages.typst.org");
    }

    #[test]
    fn package_hover_detects_called_vs_latest_upgrade_up_to_date_not_found_and_dates() {
        assert_eq!(format_unix_date_ymd(0), None);
        assert_eq!(format_unix_date_ymd(86_400).as_deref(), Some("1970-01-02"));
        assert_eq!(
            format_unix_date_ymd(1_700_000_000).as_deref(),
            Some("2023-11-14")
        );
        assert_eq!(
            format_unix_date_ymd(1_709_164_800).as_deref(),
            Some("2024-02-29")
        );

        // 1. Outdated version -> UpdateAvailable with latest version & description.
        let src_old = "#import \"@preview/cetz:0.2.0\": *";
        for probe in [
            src_old.find("@preview").unwrap(),
            src_old.find("cetz").unwrap(),
            src_old.find("0.2.0").unwrap(),
        ] {
            let info = inspect_package_spec_at_cursor(src_old, probe)
                .expect("hover on outdated @preview/cetz:0.2.0");
            assert_eq!(info.namespace, "preview");
            assert_eq!(info.name, "cetz");
            assert_eq!(info.called_version, "0.2.0");
            assert_eq!(info.called_spec, "@preview/cetz:0.2.0");
            assert!(!info.description.is_empty());
            assert_eq!(
                info.universe_url.as_deref(),
                Some("https://typst.app/universe/package/cetz")
            );
            assert_eq!(
                &src_old[info.replace_start_byte..info.replace_end_byte],
                "@preview/cetz:0.2.0"
            );
            assert!(
                matches!(info.status, PackageVersionStatus::UpdateAvailable { ref latest } if latest != "0.2.0"),
                "expected UpdateAvailable for cetz:0.2.0, got {:?}",
                info.status
            );
            let latest = info.latest_version.as_deref().unwrap();
            assert_eq!(
                info.replacement_for_version(latest),
                format!("@preview/cetz:{latest}")
            );
            let md = format_package_hover_markdown(&info);
            assert!(md.contains("Called version: `0.2.0`"));
            assert!(md.contains("Newer version available"));
        }

        // 2. Latest version -> UpToDate.
        let latest_cetz = inspect_package_spec_at_cursor(src_old, src_old.find("cetz").unwrap())
            .unwrap()
            .latest_version
            .unwrap();
        let src_latest = format!("#import \"@preview/cetz:{latest_cetz}\": *");
        let latest_info =
            inspect_package_spec_at_cursor(&src_latest, 14).expect("hover on latest @preview/cetz");
        assert_eq!(latest_info.status, PackageVersionStatus::UpToDate);
        assert_eq!(latest_info.called_version, latest_cetz);
        assert!(format_package_hover_markdown(&latest_info).contains("Up to date"));

        // 3. Non-existent version -> VersionNotFound with latest version suggested.
        let src_missing_ver = "#import \"@preview/cetz:99.9.9\": *";
        let missing_ver =
            inspect_package_spec_at_cursor(src_missing_ver, 16).expect("hover on missing version");
        assert!(matches!(
            missing_ver.status,
            PackageVersionStatus::VersionNotFound { latest: Some(_) }
        ));

        // 4. Unknown package -> PackageNotFound.
        let src_unknown = "#import \"@preview/definitely-not-a-real-package-xyz:0.1.0\": *";
        let unknown =
            inspect_package_spec_at_cursor(src_unknown, 20).expect("hover on unknown package");
        assert_eq!(unknown.status, PackageVersionStatus::PackageNotFound);

        // 5. Regular non-package string returns None.
        let src_plain = "#import \"helpers.typ\": *";
        assert!(inspect_package_spec_at_cursor(src_plain, 12).is_none());
    }
}
