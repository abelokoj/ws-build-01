//! Conventional Commits composer, parser, 50/72-character linter, and scope extractor.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

/// Recommended maximum character length for a Git commit header line.
pub const HEADER_SOFT_LIMIT: usize = 50;

/// Recommended maximum character length for wrapped commit body lines.
pub const BODY_LINE_LIMIT: usize = 72;

/// Standard Conventional Commits type prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CommitKind {
    /// A new user-facing feature (`feat`).
    Feat,
    /// A bug fix (`fix`).
    Fix,
    /// Documentation-only changes (`docs`).
    Docs,
    /// Formatting or stylistic changes without behavior change (`style`).
    Style,
    /// Code restructuring without behavior change (`refactor`).
    Refactor,
    /// Performance improvement (`perf`).
    Perf,
    /// Adding or updating tests (`test`).
    Test,
    /// Build system or external dependency changes (`build`).
    Build,
    /// Continuous integration configuration changes (`ci`).
    Ci,
    /// Maintenance tasks not modifying source or tests (`chore`).
    Chore,
    /// Reverts a previous commit (`revert`).
    Revert,
}

impl CommitKind {
    /// All standard [`CommitKind`] variants in UI display order.
    pub const ALL: [Self; 11] = [
        Self::Feat,
        Self::Fix,
        Self::Docs,
        Self::Style,
        Self::Refactor,
        Self::Perf,
        Self::Test,
        Self::Build,
        Self::Ci,
        Self::Chore,
        Self::Revert,
    ];

    /// Returns the lowercase Conventional Commits keyword for this kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Feat => "feat",
            Self::Fix => "fix",
            Self::Docs => "docs",
            Self::Style => "style",
            Self::Refactor => "refactor",
            Self::Perf => "perf",
            Self::Test => "test",
            Self::Build => "build",
            Self::Ci => "ci",
            Self::Chore => "chore",
            Self::Revert => "revert",
        }
    }

    /// Parses a lowercase Conventional Commits type keyword.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "feat" => Some(Self::Feat),
            "fix" => Some(Self::Fix),
            "docs" => Some(Self::Docs),
            "style" => Some(Self::Style),
            "refactor" => Some(Self::Refactor),
            "perf" => Some(Self::Perf),
            "test" => Some(Self::Test),
            "build" => Some(Self::Build),
            "ci" => Some(Self::Ci),
            "chore" => Some(Self::Chore),
            "revert" => Some(Self::Revert),
            _ => None,
        }
    }
}

/// A git trailer / Conventional Commits footer (for example `Reviewed-by: Alice` or `BREAKING CHANGE: ...`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitFooter {
    /// Trailer key token (for example `"BREAKING CHANGE"`, `"Closes"`, `"Co-authored-by"`).
    pub token: String,
    /// Trailer value text.
    pub value: String,
}

/// Lint warning produced when validating a [`ConventionalCommit`] against 50/72-char and style rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommitLintWarning {
    /// The commit subject line is empty or whitespace-only.
    EmptySubject,
    /// The scope field was provided as an empty or whitespace-only string.
    EmptyScope,
    /// The formatted header (`type(scope)!: subject`) exceeds the 50-character guideline.
    HeaderExceedsSoftLimit {
        /// Actual header character length.
        len: usize,
        /// Recommended soft limit (50 characters).
        limit: usize,
    },
    /// The formatted header exceeds the 72-character hard wrap guideline.
    HeaderExceedsHardLimit {
        /// Actual header character length.
        len: usize,
        /// Hard wrap limit (72 characters).
        limit: usize,
    },
    /// A line in the commit body exceeds the 72-character wrap limit.
    BodyLineTooLong {
        /// 1-based line number within the body section.
        line: usize,
        /// Actual character count of that line.
        len: usize,
        /// Recommended maximum body line length (72 characters).
        limit: usize,
    },
    /// Subject ends with a trailing period (`.`), which Conventional Commits discourages.
    SubjectEndsWithPeriod,
}

/// Structured Conventional Commits message model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConventionalCommit {
    /// Commit type (`feat`, `fix`, etc.).
    pub kind: CommitKind,
    /// Optional component or module scope (`feat(scope): ...`).
    pub scope: Option<String>,
    /// Whether this commit introduces a breaking change (`!`).
    pub breaking: bool,
    /// Concise imperative description on the header line.
    pub subject: String,
    /// Optional multi-line explanatory body.
    pub body: Option<String>,
    /// Optional structured trailers / footers.
    pub footers: Vec<CommitFooter>,
}

impl ConventionalCommit {
    /// Formats the single-line commit header (`kind[(scope)][!]: subject`).
    #[must_use]
    pub fn header(&self) -> String {
        let mut header = String::from(self.kind.as_str());
        if let Some(scope) = self.scope.as_deref()
            && !scope.trim().is_empty()
        {
            let _ = write!(header, "({})", scope.trim());
        }
        if self.breaking {
            header.push('!');
        }
        header.push_str(": ");
        header.push_str(self.subject.trim());
        header
    }

    /// Formats the full commit message including optional body and footers.
    #[must_use]
    pub fn format(&self) -> String {
        let mut out = self.header();
        if let Some(body) = self.body.as_deref() {
            let trimmed = body.trim_end();
            if !trimmed.is_empty() {
                out.push_str("\n\n");
                out.push_str(trimmed);
            }
        }
        if !self.footers.is_empty() {
            out.push_str("\n\n");
            for (idx, footer) in self.footers.iter().enumerate() {
                if idx > 0 {
                    out.push('\n');
                }
                let _ = write!(out, "{}: {}", footer.token.trim(), footer.value.trim());
            }
        }
        out
    }

    /// Validates this commit against Conventional Commits and 50/72-character Git guidelines.
    #[must_use]
    pub fn validate(&self) -> Vec<CommitLintWarning> {
        let mut warnings = Vec::new();
        let trimmed_subject = self.subject.trim();

        if trimmed_subject.is_empty() {
            warnings.push(CommitLintWarning::EmptySubject);
        } else if trimmed_subject.ends_with('.') {
            warnings.push(CommitLintWarning::SubjectEndsWithPeriod);
        }

        if let Some(scope) = self.scope.as_deref()
            && scope.trim().is_empty()
        {
            warnings.push(CommitLintWarning::EmptyScope);
        }

        let header_len = self.header().chars().count();
        if header_len > BODY_LINE_LIMIT {
            warnings.push(CommitLintWarning::HeaderExceedsHardLimit {
                len: header_len,
                limit: BODY_LINE_LIMIT,
            });
        } else if header_len > HEADER_SOFT_LIMIT {
            warnings.push(CommitLintWarning::HeaderExceedsSoftLimit {
                len: header_len,
                limit: HEADER_SOFT_LIMIT,
            });
        }

        if let Some(body) = self.body.as_deref() {
            for (idx, line) in body.lines().enumerate() {
                let len = line.chars().count();
                if len > BODY_LINE_LIMIT {
                    warnings.push(CommitLintWarning::BodyLineTooLong {
                        line: idx + 1,
                        len,
                        limit: BODY_LINE_LIMIT,
                    });
                }
            }
        }

        warnings
    }

    /// Parses a Conventional Commits message string into a [`ConventionalCommit`].
    ///
    /// Returns `None` if the first line does not conform to `<type>[(<scope>)][!]: <subject>`.
    #[must_use]
    pub fn parse(message: &str) -> Option<Self> {
        let mut lines = message.lines();
        let header_line = lines.next()?.trim();
        let (kind, scope, breaking, subject) = parse_header_line(header_line)?;

        let remainder: Vec<&str> = lines.collect();
        let mut body_lines = Vec::new();
        let mut footers = Vec::new();
        let mut in_footers = false;

        // Skip leading blank lines between header and body/footers.
        let mut start = 0;
        while start < remainder.len() && remainder[start].trim().is_empty() {
            start += 1;
        }

        for &line in &remainder[start..] {
            if let Some(footer) = parse_footer_line(line) {
                in_footers = true;
                footers.push(footer);
            } else if in_footers && line.trim().is_empty() {
                continue;
            } else {
                body_lines.push(line);
            }
        }

        while body_lines.last().is_some_and(|l| l.trim().is_empty()) {
            body_lines.pop();
        }

        let body = if body_lines.is_empty() {
            None
        } else {
            Some(body_lines.join("\n"))
        };

        let has_breaking_footer = footers
            .iter()
            .any(|f| f.token == "BREAKING CHANGE" || f.token == "BREAKING-CHANGE");

        Some(Self {
            kind,
            scope,
            breaking: breaking || has_breaking_footer,
            subject: subject.to_owned(),
            body,
            footers,
        })
    }
}

/// Extracts unique, alphabetically sorted scopes from an iterator of commit subject lines.
///
/// Useful for populating autocomplete suggestions in the Commit Composer from local Git history.
#[must_use]
pub fn extract_scopes_from_subjects<'a>(
    subjects: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let mut scopes = BTreeSet::new();
    for subject in subjects {
        if let Some((_, Some(scope), _, _)) = parse_header_line(subject.trim()) {
            scopes.insert(scope);
        }
    }
    scopes.into_iter().collect()
}

fn parse_header_line(line: &str) -> Option<(CommitKind, Option<String>, bool, &str)> {
    let (prefix, subject) = line.split_once(": ")?;
    let (prefix, breaking) = match prefix.strip_suffix('!') {
        Some(stripped) => (stripped, true),
        None => (prefix, false),
    };

    let (kind_str, scope) = if let Some(open_paren) = prefix.find('(') {
        let close_paren = prefix.strip_suffix(')')?;
        let scope_str = &close_paren[open_paren + 1..];
        let trimmed_scope = scope_str.trim();
        let scope = if trimmed_scope.is_empty() {
            None
        } else {
            Some(trimmed_scope.to_owned())
        };
        (&prefix[..open_paren], scope)
    } else {
        (prefix, None)
    };

    let kind = CommitKind::parse(kind_str)?;
    Some((kind, scope, breaking, subject))
}

fn parse_footer_line(line: &str) -> Option<CommitFooter> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("BREAKING CHANGE: ") {
        return Some(CommitFooter {
            token: "BREAKING CHANGE".to_owned(),
            value: rest.trim().to_owned(),
        });
    }
    let (token, value) = trimmed.split_once(": ")?;
    if token.is_empty()
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return None;
    }
    Some(CommitFooter {
        token: token.to_owned(),
        value: value.trim().to_owned(),
    })
}
