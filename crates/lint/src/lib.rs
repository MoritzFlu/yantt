//! Lint of a saved note: regex rules, Vale and LanguageTool.
//!
//! Offsets in the returned items are UTF-16 code units of the saved text.

pub mod lt;
pub mod offsets;
pub mod rules;
pub mod runner;
pub mod vale;

use std::path::Path;
use yantt_config::lint::{LintConfig, ToolKind};
use yantt_core_types::DiagItem;

pub use runner::{LintRunner, ProcOutput, ProcSpec, StdRunner};

/// At most this many items are reported per document.
pub const MAX_ITEMS: usize = 2000;

/// The saved note.
pub struct LintInput<'a> {
    /// The saved text (what offsets refer to).
    pub text: &'a str,
    /// Absolute path of the saved file (Vale reads it).
    pub file: &'a Path,
    /// Working directory of external tools (the notes folder).
    pub cwd: &'a Path,
}

/// Findings and the problems of tools that failed (one message per tool).
#[derive(Debug, Default)]
pub struct Report {
    pub items: Vec<DiagItem>,
    pub errors: Vec<String>,
}

/// True when there is anything to run.
#[must_use]
pub fn is_active(cfg: &LintConfig) -> bool {
    !cfg.rules.is_empty() || cfg.tools.iter().any(|t| t.disabled.is_none())
}

/// Runs every rule and enabled tool. A failing tool never hides the other findings.
#[must_use]
pub fn lint(cfg: &LintConfig, input: &LintInput<'_>, runner: &dyn LintRunner) -> Report {
    let mut rep = Report::default();
    let map = offsets::Utf16Map::new(input.text);
    rep.items = rules::run(&cfg.rules, input.text, &map);
    for t in cfg.tools.iter().filter(|t| t.disabled.is_none()) {
        let r = match t.kind {
            ToolKind::Vale => vale::run(t, runner, input.cwd, input.file, input.text),
            ToolKind::LanguageTool => lt::check(t, input.text),
        };
        match r {
            Ok(mut v) => rep.items.append(&mut v),
            Err(e) => rep.errors.push(format!("{}: {e}", t.name)),
        }
    }
    rep.items.sort_by_key(|i| (i.from, i.to));
    rep.items.truncate(MAX_ITEMS);
    rep
}

#[cfg(test)]
mod tests;
