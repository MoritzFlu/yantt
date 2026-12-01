//! Theme palettes and roles resolved to CSS variables and terminal colours.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Role names every theme must define, in canonical order.
pub const REQUIRED_ROLES: &[&str] = &[
    "ui.bg",
    "ui.bgInset",
    "ui.fg",
    "ui.fgMuted",
    "ui.border",
    "ui.selection",
    "ui.desk",
    "ui.sheet",
    "ui.shadow",
    "accent",
    "editor.bg",
    "editor.fg",
    "editor.cursor",
    "editor.selection",
    "editor.lineHl",
    "editor.gutter",
    "syn.heading",
    "syn.link",
    "syn.url",
    "syn.code",
    "syn.code-bg",
    "syn.mark-bg",
    "syn.quote",
    "syn.list-marker",
    "syn.meta",
    "syn.keyword",
    "syn.string",
    "syn.number",
    "syn.comment",
    "syn.type",
    "syn.function",
    "syn.variable",
    "text.red",
    "text.orange",
    "text.yellow",
    "text.green",
    "text.blue",
    "text.purple",
    "text.gray",
    "task.red",
    "task.orange",
    "task.yellow",
    "task.green",
    "task.teal",
    "task.blue",
    "task.purple",
    "task.gray",
    "mark.external",
    "diag.error",
    "diag.warn",
    "diag.info",
    "git.added",
    "git.modified",
    "git.conflict",
    "tab.activeBg",
    "tab.hoverBg",
    "segment.bg",
    "segment.activeBg",
    "pill.bg",
    "term.fg",
    "term.bg",
    "term.cursor",
    "term.ansi0",
    "term.ansi1",
    "term.ansi2",
    "term.ansi3",
    "term.ansi4",
    "term.ansi5",
    "term.ansi6",
    "term.ansi7",
    "term.ansi8",
    "term.ansi9",
    "term.ansi10",
    "term.ansi11",
    "term.ansi12",
    "term.ansi13",
    "term.ansi14",
    "term.ansi15",
];

/// Semantic colour roles for task statuses and groups (a status in `.notes.toml`
/// names one of these, without the `task.` prefix).
pub const TASK_ROLES: &[&str] = &[
    "task.red",
    "task.orange",
    "task.yellow",
    "task.green",
    "task.teal",
    "task.blue",
    "task.purple",
    "task.gray",
];

/// Identifiers of the built-in themes.
pub const BUILTIN_IDS: &[&str] = &["paper", "ink", "catppuccin-latte", "catppuccin-mocha"];

const PAPER_SRC: &str = include_str!("../themes/paper.toml");
const INK_SRC: &str = include_str!("../themes/ink.toml");
const LATTE_SRC: &str = include_str!("../themes/catppuccin-latte.toml");
const MOCHA_SRC: &str = include_str!("../themes/catppuccin-mocha.toml");

/// Whether a theme is light or dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    /// Light theme.
    Light,
    /// Dark theme.
    Dark,
}

/// An RGBA colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
    /// Alpha channel (255 is opaque).
    pub a: u8,
}

impl Colour {
    /// Parses `#rrggbb` or `#rrggbbaa`.
    fn from_hex(s: &str) -> Option<Self> {
        let h = s.strip_prefix('#')?;
        if !h.is_ascii() || (h.len() != 6 && h.len() != 8) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some(Self {
            r: byte(0)?,
            g: byte(2)?,
            b: byte(4)?,
            a: if h.len() == 8 { byte(6)? } else { 255 },
        })
    }

    /// Lowercase CSS hex: `#rrggbb`, or `#rrggbbaa` when not opaque.
    #[must_use]
    pub fn to_css(&self) -> String {
        if self.a == 255 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }
}

/// Errors from parsing a theme.
#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    /// The TOML is malformed or has the wrong shape.
    #[error("theme parse error: {0}")]
    Parse(String),
    /// Unsupported format version.
    #[error("unsupported theme version {0}")]
    Version(u32),
    /// A palette or role value is not a valid colour.
    #[error("bad colour {value:?} in {role_or_palette}")]
    BadColour {
        /// Palette entry or role holding the value.
        role_or_palette: String,
        /// The offending value.
        value: String,
    },
    /// A role references a palette name that does not exist.
    #[error("role {role} references unknown palette colour {name}")]
    UnknownRef {
        /// The role.
        role: String,
        /// The missing palette name.
        name: String,
    },
    /// A role name is not in [`REQUIRED_ROLES`].
    #[error("unknown role {0}")]
    UnknownRole(String),
}

#[derive(Deserialize)]
struct RawTheme {
    version: u32,
    name: String,
    appearance: Appearance,
    #[serde(default)]
    palette: BTreeMap<String, String>,
    #[serde(default)]
    roles: BTreeMap<String, String>,
}

/// A resolved theme: every required role has a colour.
#[derive(Clone, Debug)]
pub struct Theme {
    /// Theme identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Light or dark.
    pub appearance: Appearance,
    colours: BTreeMap<String, Colour>,
}

/// Parses a theme; missing roles are taken from `fallback` or the built-in default.
///
/// # Errors
/// Returns a [`ThemeError`] for malformed input, wrong version, bad colours,
/// unknown palette references or unknown roles.
pub fn parse(id: &str, toml_src: &str, fallback: Option<&Theme>) -> Result<Theme, ThemeError> {
    let raw: RawTheme = toml::from_str(toml_src).map_err(|e| ThemeError::Parse(e.to_string()))?;
    if raw.version != 1 {
        return Err(ThemeError::Version(raw.version));
    }
    let mut palette = BTreeMap::new();
    for (k, v) in &raw.palette {
        let c = Colour::from_hex(v).ok_or_else(|| ThemeError::BadColour {
            role_or_palette: k.clone(),
            value: v.clone(),
        })?;
        palette.insert(k.as_str(), c);
    }
    let mut colours = BTreeMap::new();
    for (role, value) in &raw.roles {
        if !REQUIRED_ROLES.contains(&role.as_str()) {
            return Err(ThemeError::UnknownRole(role.clone()));
        }
        let c = if let Some(name) = value.strip_prefix('@') {
            *palette.get(name).ok_or_else(|| ThemeError::UnknownRef {
                role: role.clone(),
                name: name.to_owned(),
            })?
        } else {
            Colour::from_hex(value).ok_or_else(|| ThemeError::BadColour {
                role_or_palette: role.clone(),
                value: value.clone(),
            })?
        };
        colours.insert(role.clone(), c);
    }
    if REQUIRED_ROLES.iter().any(|r| !colours.contains_key(*r)) {
        let default;
        let fb = match fallback {
            Some(t) => t,
            None => {
                default = parse_default()?;
                &default
            }
        };
        for r in REQUIRED_ROLES {
            if !colours.contains_key(*r)
                && let Some(c) = fb.colours.get(*r)
            {
                colours.insert((*r).to_owned(), *c);
            }
        }
    }
    // The editor draws the selection behind the text: an opaque current-line
    // colour would hide it on the line being edited.
    if let Some(c) = colours.get_mut("editor.lineHl")
        && c.a == 255
    {
        c.a = LINE_HL_ALPHA;
    }
    Ok(Theme {
        id: id.to_owned(),
        name: raw.name,
        appearance: raw.appearance,
        colours,
    })
}

/// Alpha given to an opaque `editor.lineHl`, so the selection stays visible.
const LINE_HL_ALPHA: u8 = 0x80;

fn parse_default() -> Result<Theme, ThemeError> {
    // The built-in default defines every role, so no fallback is needed
    // (and none is consulted); an incomplete default would fail the tests.
    let raw_roles_complete = parse_complete("ink", INK_SRC)?;
    Ok(raw_roles_complete)
}

fn parse_complete(id: &str, src: &str) -> Result<Theme, ThemeError> {
    // Resolve against an empty fallback by parsing with a dummy that has nothing.
    let empty = Theme {
        id: String::new(),
        name: String::new(),
        appearance: Appearance::Dark,
        colours: BTreeMap::new(),
    };
    parse(id, src, Some(&empty))
}

/// Returns a built-in theme by id (see [`BUILTIN_IDS`]).
#[must_use]
pub fn builtin(id: &str) -> Option<Theme> {
    let src = match id {
        "paper" => PAPER_SRC,
        "ink" => INK_SRC,
        "catppuccin-latte" => LATTE_SRC,
        "catppuccin-mocha" => MOCHA_SRC,
        _ => return None,
    };
    parse_complete(id, src).ok()
}

const DOCKVIEW_MAP: &[(&str, &str)] = &[
    ("--dv-background-color", "ui.desk"),
    ("--dv-group-view-background-color", "ui.sheet"),
    (
        "--dv-tabs-and-actions-container-background-color",
        "ui.sheet",
    ),
    (
        "--dv-activegroup-visiblepanel-tab-background-color",
        "tab.activeBg",
    ),
    (
        "--dv-inactivegroup-visiblepanel-tab-background-color",
        "tab.activeBg",
    ),
    ("--dv-activegroup-visiblepanel-tab-color", "ui.fg"),
    ("--dv-inactivegroup-visiblepanel-tab-color", "ui.fgMuted"),
    ("--dv-separator-border", "ui.desk"),
    ("--dv-paneview-header-border-color", "ui.border"),
    ("--dv-drag-over-background-color", "ui.selection"),
];

fn css_name(role: &str) -> String {
    let mut s = String::from("--y-");
    for ch in role.chars() {
        if ch == '.' {
            s.push('-');
        } else if ch.is_ascii_uppercase() {
            s.push('-');
            s.push(ch.to_ascii_lowercase());
        } else {
            s.push(ch);
        }
    }
    s
}

impl Theme {
    /// Resolved colour of a role.
    #[must_use]
    pub fn colour(&self, role: &str) -> Option<Colour> {
        self.colours.get(role).copied()
    }

    fn hex(&self, role: &str) -> String {
        self.colour(role).map(|c| c.to_css()).unwrap_or_default()
    }

    /// CSS custom properties: `--y-*` per role (in [`REQUIRED_ROLES`] order),
    /// followed by the dockview `--dv-*` mappings.
    #[must_use]
    pub fn css_vars(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = REQUIRED_ROLES
            .iter()
            .map(|r| (css_name(r), self.hex(r)))
            .collect();
        v.extend(
            DOCKVIEW_MAP
                .iter()
                .map(|(n, r)| ((*n).to_owned(), self.hex(r))),
        );
        v
    }

    /// A `:root{...}` rule declaring all CSS variables.
    #[must_use]
    pub fn css_text(&self) -> String {
        let mut s = String::from(":root{");
        for (k, v) in self.css_vars() {
            s.push_str(&k);
            s.push(':');
            s.push_str(&v);
            s.push(';');
        }
        s.push('}');
        s
    }

    /// The xterm.js theme object for this theme.
    #[must_use]
    pub fn xterm(&self) -> XtermTheme {
        let a = |i: usize| self.hex(&format!("term.ansi{i}"));
        XtermTheme {
            foreground: self.hex("term.fg"),
            background: self.hex("term.bg"),
            cursor: self.hex("term.cursor"),
            selection_background: self.hex("editor.selection"),
            black: a(0),
            red: a(1),
            green: a(2),
            yellow: a(3),
            blue: a(4),
            magenta: a(5),
            cyan: a(6),
            white: a(7),
            bright_black: a(8),
            bright_red: a(9),
            bright_green: a(10),
            bright_yellow: a(11),
            bright_blue: a(12),
            bright_magenta: a(13),
            bright_cyan: a(14),
            bright_white: a(15),
        }
    }
}

/// Theme in the shape expected by xterm.js (serialises with camelCase keys).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct XtermTheme {
    pub foreground: String,
    pub background: String,
    pub cursor: String,
    pub selection_background: String,
    pub black: String,
    pub red: String,
    pub green: String,
    pub yellow: String,
    pub blue: String,
    pub magenta: String,
    pub cyan: String,
    pub white: String,
    pub bright_black: String,
    pub bright_red: String,
    pub bright_green: String,
    pub bright_yellow: String,
    pub bright_blue: String,
    pub bright_magenta: String,
    pub bright_cyan: String,
    pub bright_white: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str =
        "version = 1\nname = \"T\"\nappearance = \"light\"\n[palette]\nx = \"#010203\"\n";

    fn with_roles(roles: &str) -> String {
        format!("{MINIMAL}[roles]\n{roles}\n")
    }

    #[test]
    fn line_highlight_lets_the_selection_show_through() {
        for id in BUILTIN_IDS {
            let t = builtin(id).unwrap();
            let c = t.colour("editor.lineHl").unwrap();
            assert!(c.a < 255, "{id}: opaque editor.lineHl hides the selection");
        }
        // A user theme with an opaque value is made translucent too.
        let t = parse("u", &with_roles("\"editor.lineHl\" = \"#ccd0da\""), None).unwrap();
        assert_eq!(t.colour("editor.lineHl").unwrap().a, LINE_HL_ALPHA);
    }

    #[test]
    fn builtins_complete() {
        for id in BUILTIN_IDS {
            let t = builtin(id).unwrap_or_else(|| panic!("{id} fails to parse"));
            for r in REQUIRED_ROLES {
                assert!(t.colour(r).is_some(), "{id} lacks {r}");
            }
        }
        assert!(builtin("nope").is_none());
    }

    #[test]
    fn task_roles_complete_in_every_theme_file() {
        for (id, src) in [
            ("paper", PAPER_SRC),
            ("ink", INK_SRC),
            ("catppuccin-latte", LATTE_SRC),
            ("catppuccin-mocha", MOCHA_SRC),
        ] {
            let raw: RawTheme = toml::from_str(src).unwrap();
            for r in TASK_ROLES {
                assert!(REQUIRED_ROLES.contains(r), "{r} not required");
                assert!(raw.roles.contains_key(*r), "{id} file lacks {r}");
                assert!(builtin(id).unwrap().colour(r).is_some());
            }
        }
    }

    #[test]
    fn palette_spot_checks() {
        let m = builtin("catppuccin-mocha").unwrap();
        assert_eq!(m.colour("editor.bg").unwrap().to_css(), "#1e1e2e");
        assert_eq!(m.colour("accent").unwrap().to_css(), "#cba6f7");
        let l = builtin("catppuccin-latte").unwrap();
        assert_eq!(l.colour("editor.bg").unwrap().to_css(), "#eff1f5");
        assert_eq!(l.appearance, Appearance::Light);
    }

    #[test]
    fn paper_and_ink_palettes() {
        let p = builtin("paper").unwrap();
        assert_eq!(p.appearance, Appearance::Light);
        assert_eq!(p.colour("ui.desk").unwrap().to_css(), "#ece6da");
        assert_eq!(p.colour("ui.sheet").unwrap().to_css(), "#faf7f0");
        assert_eq!(p.colour("accent").unwrap().to_css(), "#b4532a");
        let i = builtin("ink").unwrap();
        assert_eq!(i.appearance, Appearance::Dark);
        assert_eq!(i.colour("ui.desk").unwrap().to_css(), "#14130f");
        assert_eq!(i.colour("ui.sheet").unwrap().to_css(), "#1f1d18");
        assert_eq!(i.colour("accent").unwrap().to_css(), "#e08a5c");
    }

    #[test]
    fn errors() {
        assert!(matches!(
            parse("t", &with_roles("accent = \"@nope\""), None),
            Err(ThemeError::UnknownRef { .. })
        ));
        assert!(matches!(
            parse("t", &with_roles("accent = \"#12345\""), None),
            Err(ThemeError::BadColour { .. })
        ));
        assert!(matches!(
            parse("t", &with_roles("bogus = \"@x\""), None),
            Err(ThemeError::UnknownRole(_))
        ));
        assert!(matches!(
            parse("t", &MINIMAL.replace("version = 1", "version = 2"), None),
            Err(ThemeError::Version(2))
        ));
        assert!(matches!(
            parse("t", "not toml [", None),
            Err(ThemeError::Parse(_))
        ));
    }

    #[test]
    fn partial_theme_uses_fallback() {
        let mocha = builtin("catppuccin-mocha").unwrap();
        let src =
            with_roles("accent = \"@x\"\n\"ui.bg\" = \"#ff000080\"\n\"editor.fg\" = \"#ffffff\"");
        let t = parse("p", &src, Some(&mocha)).unwrap();
        for r in REQUIRED_ROLES {
            assert!(t.colour(r).is_some());
        }
        assert_eq!(t.colour("accent").unwrap().to_css(), "#010203");
        assert_eq!(t.colour("ui.bg").unwrap().to_css(), "#ff000080");
        assert_eq!(t.colour("editor.fg").unwrap().to_css(), "#ffffff");
        assert_eq!(t.colour("ui.fg"), mocha.colour("ui.fg"));
        // No fallback: built-in default fills the rest.
        let t = parse("p", &src, None).unwrap();
        assert_eq!(t.colour("ui.fg"), builtin("ink").unwrap().colour("ui.fg"));
    }

    #[test]
    fn css_vars_and_text() {
        let t = builtin("catppuccin-mocha").unwrap();
        let v = t.css_vars();
        let get = |k: &str| v.iter().find(|(n, _)| n == k).map(|(_, c)| c.as_str());
        assert_eq!(get("--y-editor-bg"), Some("#1e1e2e"));
        assert_eq!(get("--y-ui-desk"), Some("#11111b"));
        assert_eq!(get("--y-ui-sheet"), Some("#1e1e2e"));
        assert_eq!(get("--y-term-ansi15"), Some("#a6adc8"));
        assert_eq!(get("--y-syn-code-bg"), Some("#313244"));
        assert!(get("--y-syn-list-marker").is_some());
        assert!(get("--y-text-purple").is_some());
        assert_eq!(v.iter().filter(|(n, _)| n.starts_with("--dv-")).count(), 10);
        assert_eq!(get("--dv-background-color"), get("--y-ui-desk"));
        assert_eq!(
            get("--dv-drag-over-background-color"),
            get("--y-ui-selection")
        );
        assert_eq!(t.css_text(), t.css_text());
        assert!(t.css_text().starts_with(":root{--y-ui-bg:#181825;"));
        assert!(t.css_text().ends_with(";}"));
    }

    #[test]
    fn xterm_serialises() {
        let x = builtin("catppuccin-mocha").unwrap().xterm();
        assert_eq!(x.background, "#1e1e2e");
        let j = serde_json::to_value(&x).unwrap();
        assert!(j.get("foreground").is_some());
        assert!(j.get("brightWhite").is_some());
        assert!(j.get("selectionBackground").is_some());
    }
}
