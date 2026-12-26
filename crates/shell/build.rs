//! Compile-time build metadata for `ecclesia-shell`'s Settings > About screen.
//!
//! Pure `std` with zero build dependencies. Emits:
//! - `ECCLESIA_RELEASE_DATE_ISO` (`YYYY-MM-DD`, honoring `ECCLESIA_RELEASE_DATE` override)
//! - `ECCLESIA_RELEASE_DATE_DISPLAY` (e.g. `December 26, 2026`)
//! - `ECCLESIA_GIT_SHA` (7-char commit SHA or `dev`)
//! - `ECCLESIA_NSH_VERSION` (parsed from workspace `Cargo.toml`)
//! - `ECCLESIA_TYPST_VERSION` (parsed from workspace `Cargo.toml`)
//! - `ECCLESIA_BUILD_PROFILE` (`Release` or `Debug`)

use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const MONTH_NAMES: [&str; 12] = [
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

fn main() {
    println!("cargo:rerun-if-env-changed=ECCLESIA_RELEASE_DATE");
    println!("cargo:rerun-if-changed=../../Cargo.toml");
    println!("cargo:rerun-if-changed=../../.git/HEAD");

    let git_head = Path::new("../../.git/HEAD");
    if let Ok(head_contents) = fs::read_to_string(git_head)
        && let Some(ref_path) = head_contents.trim().strip_prefix("ref: ")
    {
        println!("cargo:rerun-if-changed=../../.git/{ref_path}");
    }

    let (iso_date, display_date) = resolve_release_date();
    let git_sha = resolve_git_sha();
    let cargo_toml = fs::read_to_string("../../Cargo.toml").unwrap_or_default();
    let nsh_version = extract_quoted_value(&cargo_toml, "nsh-core", "tag = \"")
        .map(|tag| tag.trim_start_matches('v').to_owned())
        .unwrap_or_else(|| "0.11.1".to_owned());
    let typst_version =
        extract_direct_version(&cargo_toml, "typst").unwrap_or_else(|| "0.15.1".to_owned());
    let raw_profile = env::var("PROFILE").unwrap_or_default();
    let profile = match raw_profile.as_str() {
        "release" => "Release",
        "debug" => "Debug",
        other if !other.is_empty() => other,
        _ => "Release",
    };

    println!("cargo:rustc-env=ECCLESIA_RELEASE_DATE_ISO={iso_date}");
    println!("cargo:rustc-env=ECCLESIA_RELEASE_DATE_DISPLAY={display_date}");
    println!("cargo:rustc-env=ECCLESIA_GIT_SHA={git_sha}");
    println!("cargo:rustc-env=ECCLESIA_NSH_VERSION={nsh_version}");
    println!("cargo:rustc-env=ECCLESIA_TYPST_VERSION={typst_version}");
    println!("cargo:rustc-env=ECCLESIA_BUILD_PROFILE={profile}");
}

fn resolve_release_date() -> (String, String) {
    if let Ok(raw) = env::var("ECCLESIA_RELEASE_DATE") {
        let trimmed = raw.trim();
        if let Some((y, m, d)) = parse_iso_date(trimmed) {
            return (format_iso(y, m, d), format_display(y, m, d));
        }
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let (y, m, d) = civil_from_days(days);
    (format_iso(y, m, d), format_display(y, m, d))
}

fn parse_iso_date(raw: &str) -> Option<(i32, u32, u32)> {
    let mut parts = raw.split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((y, m, d))
}

fn format_iso(year: i32, month: u32, day: u32) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

fn format_display(year: i32, month: u32, day: u32) -> String {
    let month_name = MONTH_NAMES
        .get(month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("Unknown");
    format!("{month_name} {day}, {year}")
}

/// Howard Hinnant's civil-from-days algorithm converting Unix epoch days to `(year, month, day)`.
fn civil_from_days(days_since_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u32, d as u32)
}

fn resolve_git_sha() -> String {
    let output = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .current_dir("../..")
        .output();
    match output {
        Ok(out) if out.status.success() => {
            let sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if sha.is_empty() {
                "dev".to_owned()
            } else {
                sha
            }
        }
        _ => "dev".to_owned(),
    }
}

fn extract_quoted_value(toml_text: &str, line_prefix: &str, key_prefix: &str) -> Option<String> {
    for line in toml_text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with(line_prefix)
            && let Some(after) = trimmed.split(key_prefix).nth(1)
            && let Some(value) = after.split('"').next()
            && !value.is_empty()
        {
            return Some(value.to_owned());
        }
    }
    None
}

fn extract_direct_version(toml_text: &str, crate_name: &str) -> Option<String> {
    let prefix = format!("{crate_name} = \"");
    for line in toml_text.lines() {
        let trimmed = line.trim();
        if let Some(after) = trimmed.strip_prefix(&prefix)
            && let Some(value) = after.split('"').next()
            && !value.is_empty()
        {
            return Some(value.to_owned());
        }
    }
    None
}
