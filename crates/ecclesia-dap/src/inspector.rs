//! Variable inspection, multi-radix integer formatting, stack frames, and Memory View → Hex Editor bridge.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;

/// Numeric display base used by the debugger variable inspector and watch pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum DisplayRadix {
    /// Base 10 (`42`, `-42`).
    #[default]
    Decimal,
    /// Base 16 with `0x` prefix (`0x2a`, `-0x2a`).
    Hex,
    /// Base 8 with `0o` prefix (`0o52`, `-0o52`).
    Octal,
    /// Base 2 with `0b` prefix (`0b101010`, `-0b101010`).
    Binary,
}

/// Formats a signed 128-bit integer according to [`DisplayRadix`].
///
/// Handles negative numbers including `i128::MIN` safely without overflow.
#[must_use]
pub fn format_integer_radix(value: i128, radix: DisplayRadix) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let mag = value.unsigned_abs();
    match radix {
        DisplayRadix::Decimal => format!("{sign}{mag}"),
        DisplayRadix::Hex => format!("{sign}0x{mag:x}"),
        DisplayRadix::Octal => format!("{sign}0o{mag:o}"),
        DisplayRadix::Binary => format!("{sign}0b{mag:b}"),
    }
}

/// One variable or expression entry rendered in the debugger Variables / Watch tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugVariable {
    /// Variable identifier or watch expression name.
    pub name: String,
    /// Raw string representation reported by the debug adapter.
    pub value: String,
    /// Optional static or runtime type name (e.g., `"usize"`, `"&str"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_name: Option<String>,
    /// Non-zero DAP `variablesReference` handle when this variable has expandable children.
    #[serde(default)]
    pub variables_reference: u64,
    /// Optional DAP `memoryReference` address for opening in the Memory View / Hex Editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_reference: Option<String>,
    /// Optional expression suitable for copying into a watch or evaluation prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluate_name: Option<String>,
    /// Optional parsed integer value enabling live radix switching without re-querying the adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integer_value: Option<i128>,
}

impl DebugVariable {
    /// Returns `true` if this variable has child members that can be expanded via `variables`.
    #[must_use]
    pub const fn is_expandable(&self) -> bool {
        self.variables_reference > 0
    }

    /// Formats the variable's value using `radix` when an [`Self::integer_value`] is known,
    /// falling back to the raw adapter [`Self::value`] otherwise.
    #[must_use]
    pub fn formatted_value(&self, radix: DisplayRadix) -> String {
        match self.integer_value {
            Some(int_val) => format_integer_radix(int_val, radix),
            None => self.value.clone(),
        }
    }
}

/// Call-stack frame displayed in the debugger Call Stack view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackFrame {
    /// Adapter-assigned frame identifier used for `scopes` and `evaluate`.
    pub id: u64,
    /// Function or symbol display name.
    pub name: String,
    /// Source file path, if debug symbols provide one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<PathBuf>,
    /// One-based source line number (`0` when unknown).
    pub line: u32,
    /// One-based source column number (`0` when unknown).
    pub column: u32,
    /// Optional binary/crate/module name containing this frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module_name: Option<String>,
    /// Optional instruction pointer address for disassembly navigation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction_pointer_reference: Option<String>,
}

/// Request descriptor bridging the DAP Memory View (`readMemory`) directly to Ecclesia's Hex Editor.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryRangeRequest {
    /// Adapter-issued memory reference string (e.g., `"0x7ffde400"`).
    pub memory_reference: String,
    /// Signed byte offset relative to `memory_reference`.
    pub offset: i64,
    /// Number of bytes to read from target memory.
    pub count: usize,
}

impl MemoryRangeRequest {
    /// Creates a new [`MemoryRangeRequest`].
    #[must_use]
    pub fn new(memory_reference: impl Into<String>, offset: i64, count: usize) -> Self {
        Self {
            memory_reference: memory_reference.into(),
            offset,
            count,
        }
    }

    /// Builds a [`MemoryRangeRequest`] targeting a [`DebugVariable`]'s `memory_reference`, if present.
    #[must_use]
    pub fn from_variable(variable: &DebugVariable, count: usize) -> Option<Self> {
        variable
            .memory_reference
            .as_ref()
            .map(|mem_ref| Self::new(mem_ref.clone(), 0, count))
    }

    /// Serializes this request into standard DAP `readMemory` command arguments.
    #[must_use]
    pub fn to_dap_arguments(&self) -> serde_json::Value {
        json!({
            "memoryReference": self.memory_reference,
            "offset": self.offset,
            "count": self.count,
        })
    }
}
