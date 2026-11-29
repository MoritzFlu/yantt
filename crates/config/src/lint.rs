//! `[[lint.tool]]` and `[[lint.rule]]` of `config.toml`.

use crate::{CONFIG_FILE, is_loopback_url};
use serde::Deserialize;
use yantt_core_types::DiagSeverity;

/// Which kind of external checker a tool entry runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    /// The Vale command-line linter (JSON output).
    Vale,
    /// A LanguageTool server (`/v2/check`).
    #[serde(rename = "languagetool")]
    LanguageTool,
}

/// A `[[lint.tool]]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LintTool {
    /// Name shown as the source of its diagnostics.
    pub name: String,
    pub kind: ToolKind,
    /// Vale: program (default `vale`). Never run by a shell.
    #[serde(default)]
    pub command: Option<String>,
    /// LanguageTool: base URL (default `http://localhost:8081`).
    #[serde(default)]
    pub url: Option<String>,
    /// LanguageTool: language code (default `auto`).
    #[serde(default)]
    pub language: Option<String>,
    /// LanguageTool: accept a `url` that is not on this machine.
    #[serde(default)]
    pub allow_remote: bool,
    /// Seconds before the tool is given up on.
    #[serde(default = "default_tool_timeout")]
    pub timeout_s: u64,
    /// Set by the loader when the tool is switched off; the message says why.
    #[serde(skip)]
    pub disabled: Option<String>,
}

fn default_tool_timeout() -> u64 {
    20
}

/// Severity in `config.toml` (`error`, `warning`, `info`, `hint`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleSeverity {
    Error,
    #[default]
    Warning,
    Info,
    Hint,
}

impl From<RuleSeverity> for DiagSeverity {
    fn from(s: RuleSeverity) -> Self {
        match s {
            RuleSeverity::Error => Self::Error,
            RuleSeverity::Warning => Self::Warning,
            RuleSeverity::Info => Self::Info,
            RuleSeverity::Hint => Self::Hint,
        }
    }
}

/// A `[[lint.rule]]` entry: a regular expression applied to the text of a note.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LintRule {
    pub name: String,
    /// Rust `regex` syntax, matched per line (no match crosses a line break).
    pub pattern: String,
    pub message: String,
    #[serde(default)]
    pub severity: RuleSeverity,
    /// Optional quick fix: replacement text (`$1`, `${name}` refer to groups).
    #[serde(default)]
    pub replace: Option<String>,
    #[serde(default)]
    pub ignore_case: bool,
}

/// The `[lint]` section.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct LintConfig {
    #[serde(rename = "tool")]
    pub tools: Vec<LintTool>,
    #[serde(rename = "rule")]
    pub rules: Vec<LintRule>,
}

/// Checks the section: drops rules with a bad pattern or a duplicate name, switches off
/// remote LanguageTool servers without `allow_remote` and duplicate tools.
pub fn validate(l: &mut LintConfig, warnings: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    l.rules.retain(|r| {
        if r.name.trim().is_empty() || !seen.insert(r.name.clone()) {
            warnings.push(format!(
                "{CONFIG_FILE}: lint.rule {:?}: empty or duplicate name (ignored)",
                r.name
            ));
            return false;
        }
        match regex::RegexBuilder::new(&r.pattern)
            .size_limit(1 << 20)
            .build()
        {
            Ok(_) => true,
            Err(e) => {
                warnings.push(format!(
                    "{CONFIG_FILE}: lint.rule {:?}: bad pattern, rule ignored: {}",
                    r.name,
                    e.to_string().lines().last().unwrap_or("")
                ));
                false
            }
        }
    });
    let mut seen = std::collections::HashSet::new();
    for t in &mut l.tools {
        if t.name.trim().is_empty() || !seen.insert(t.name.clone()) {
            let m = "empty or duplicate name".to_owned();
            warnings.push(format!(
                "{CONFIG_FILE}: lint.tool {:?}: {m} (disabled)",
                t.name
            ));
            t.disabled = Some(m);
            continue;
        }
        if t.kind == ToolKind::LanguageTool {
            let url = t.url.as_deref().unwrap_or(DEFAULT_LT_URL);
            if !t.allow_remote && !is_loopback_url(url) {
                let m = format!(
                    "lint.tool {:?}: url {url:?} is not on this machine; the tool is disabled (use localhost, or set allow_remote = true)",
                    t.name
                );
                warnings.push(format!("{CONFIG_FILE}: {m}"));
                t.disabled = Some(m);
            }
        }
    }
}

/// Default LanguageTool server.
pub const DEFAULT_LT_URL: &str = "http://localhost:8081";

/// Keys accepted in `[[lint.tool]]` and `[[lint.rule]]`.
pub const TOOL_KEYS: &[&str] = &[
    "name",
    "kind",
    "command",
    "url",
    "language",
    "allow_remote",
    "timeout_s",
];
/// Keys accepted in `[[lint.rule]]`.
pub const RULE_KEYS: &[&str] = &[
    "name",
    "pattern",
    "message",
    "severity",
    "replace",
    "ignore_case",
];

#[cfg(test)]
mod tests {
    use crate::{CONFIG_FILE, load};

    fn cfg(text: &str) -> crate::ConfigSnapshot {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(CONFIG_FILE), text).unwrap();
        load(d.path())
    }

    #[test]
    fn parses_tools_and_rules() {
        let s = cfg(r#"
[[lint.rule]]
name = "dbl"
pattern = "  +"
message = "m"
severity = "hint"
replace = " "
[[lint.tool]]
name = "vale"
kind = "vale"
[[lint.tool]]
name = "lt"
kind = "languagetool"
url = "http://127.0.0.1:8081"
language = "de-DE"
"#);
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        assert_eq!(s.config.lint.rules.len(), 1);
        assert_eq!(s.config.lint.tools.len(), 2);
        assert!(s.config.lint.tools.iter().all(|t| t.disabled.is_none()));
    }

    #[test]
    fn warns_about_bad_input() {
        let s = cfg(r#"
[[lint.rule]]
name = "bad"
pattern = "("
message = "m"
[[lint.rule]]
name = "ok"
pattern = "x"
message = "m"
colour = "red"
[[lint.tool]]
name = "lt"
kind = "languagetool"
url = "http://example.com"
[[lint.tool]]
name = "lt2"
kind = "languagetool"
url = "http://example.com"
allow_remote = true
"#);
        let w = s.warnings.join("\n");
        assert!(w.contains("lint.rule \"bad\""), "{w}");
        assert!(w.contains("unknown key lint.rule.colour"), "{w}");
        assert!(w.contains("not on this machine"), "{w}");
        assert_eq!(s.config.lint.rules.len(), 1);
        assert!(s.config.lint.tools[0].disabled.is_some());
        assert!(s.config.lint.tools[1].disabled.is_none());
    }
}
