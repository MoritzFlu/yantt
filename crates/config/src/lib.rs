//! User configuration: `config.toml`, `keymap.toml`, `themes/*.toml` and `user.css`
//! in the config directory.
//!
//! [`load_with`] never fails. A file that does not parse keeps its last good
//! content (when the previous snapshot is passed) and adds a warning with
//! `file:line:col`. Unknown keys are reported as warnings and otherwise ignored.

pub mod lint;
pub mod m6;
pub mod notes;
pub mod settings;

use serde::Deserialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use yantt_core_types::{
    ConfigFileKind, ConfigPayload, EditorSettings, KeyBind, OutputMode, ThemeSummary,
    UserCommandInfo,
};
use yantt_theme::{Appearance, Theme};

/// Ids of themes (for settings validation).
pub type ThemeIds = Vec<String>;

/// Name of the main settings file.
pub const CONFIG_FILE: &str = "config.toml";
/// Name of the keymap file.
pub const KEYMAP_FILE: &str = "keymap.toml";
/// Name of the user stylesheet.
pub const USER_CSS_FILE: &str = "user.css";
/// Directory of user themes.
pub const THEMES_DIR: &str = "themes";

const DEFAULT_FONT_SIZE: u16 = 17;
const DEFAULT_LINE_WIDTH: u16 = 72;
const DEFAULT_TIMEOUT_S: u64 = 30;

/// Picks the config directory: `YANTT_CONFIG_DIR`, else `$XDG_CONFIG_HOME/yantt`,
/// else `~/.config/yantt`. Empty values count as unset.
#[must_use]
pub fn resolve_dir(
    override_dir: Option<OsString>,
    xdg: Option<OsString>,
    home: Option<PathBuf>,
) -> PathBuf {
    let set = |v: Option<OsString>| v.filter(|s| !s.is_empty()).map(PathBuf::from);
    if let Some(d) = set(override_dir) {
        return d;
    }
    if let Some(d) = set(xdg) {
        return d.join("yantt");
    }
    home.unwrap_or_else(|| PathBuf::from("."))
        .join(".config/yantt")
}

/// The config directory of this process (see [`resolve_dir`]).
#[must_use]
pub fn config_dir() -> PathBuf {
    resolve_dir(
        std::env::var_os("YANTT_CONFIG_DIR"),
        std::env::var_os("XDG_CONFIG_HOME"),
        dirs::home_dir(),
    )
}

/// Editor section of `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct EditorConfig {
    /// Font size in px.
    pub font_size: u16,
    /// Text column width in characters.
    pub line_width_ch: u16,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            font_size: DEFAULT_FONT_SIZE,
            line_width_ch: DEFAULT_LINE_WIDTH,
        }
    }
}

/// Corner style of the UI (`appearance.corners`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Corners {
    /// Rounded corners (default).
    #[default]
    Rounded,
    /// Square corners; small pills, chips and dots stay round.
    Square,
}

impl Corners {
    /// The value as written in `config.toml`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rounded => "rounded",
            Self::Square => "square",
        }
    }
}

/// Appearance section of `config.toml` (`[appearance]`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AppearanceConfig {
    /// Corner style.
    pub corners: Corners,
}

/// Zotero section of `config.toml` (`[zotero]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ZoteroConfig {
    /// Base URL of Zotero's local server (Better BibTeX JSON-RPC lives under it).
    pub url: String,
    /// Better BibTeX auto-export file (CSL-JSON or BibTeX) read when Zotero is not running.
    pub export_path: Option<String>,
    /// Vault folder of literature notes.
    pub literature_dir: String,
    /// Allow a `url` that is not on this machine (default: loopback only).
    pub allow_remote: bool,
    /// Set by the loader when Zotero is switched off (not a loopback `url`
    /// without `allow_remote`); the message says why.
    #[serde(skip)]
    pub disabled: Option<String>,
}

/// Whether `url` points at this machine: host `localhost`, an address in
/// `127.0.0.0/8` or `::1`. Anything unparseable is not loopback.
#[must_use]
pub fn is_loopback_url(url: &str) -> bool {
    let u = url.trim();
    let Some(rest) = u
        .strip_prefix("http://")
        .or_else(|| u.strip_prefix("https://"))
    else {
        return false;
    };
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    // Userinfo ends at the last '@': the host is what follows.
    let hostport = auth.rsplit('@').next().unwrap_or("");
    let host = if let Some(h) = hostport.strip_prefix('[') {
        match h.split_once(']') {
            Some((h, tail)) if tail.is_empty() || tail.starts_with(':') => h,
            _ => return false,
        }
    } else {
        hostport.split(':').next().unwrap_or("")
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => false,
    }
}

impl Default for ZoteroConfig {
    fn default() -> Self {
        Self {
            url: "http://localhost:23119".to_owned(),
            export_path: None,
            literature_dir: "lit".to_owned(),
            allow_remote: false,
            disabled: None,
        }
    }
}

/// A user command from `[[commands]]`. `run` is split into arguments by the app
/// (shell-words syntax) and never passed to a shell.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UserCommand {
    /// Name shown as `Run: <name>`.
    pub name: String,
    /// Program and arguments; may use `{file}`, `{selection}` and `{vault}`.
    pub run: String,
    /// Optional key binding, e.g. `Ctrl+Alt+T`.
    #[serde(default)]
    pub key: Option<String>,
    /// Where the output goes.
    #[serde(default)]
    pub output: OutputMode,
    /// Seconds before the process is killed.
    #[serde(default = "default_timeout")]
    pub timeout_s: u64,
}

fn default_timeout() -> u64 {
    DEFAULT_TIMEOUT_S
}

fn default_version() -> u32 {
    1
}

/// Terminal section of `config.toml` (`[terminal]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TerminalConfig {
    /// The `claude` program started by "Claude: Send Selection" (an absolute path;
    /// default: looked up on `PATH`).
    pub claude: Option<String>,
}

/// One entry of the tray menu (`[[tray.items]]`): a command shown under `label`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TrayItem {
    /// Id of a palette command, e.g. `notes.capture`.
    pub command: String,
    /// Menu text.
    pub label: String,
}

/// Tray section of `config.toml` (`[tray]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TrayConfig {
    /// Show a tray icon (only when the desktop has a tray host).
    pub enabled: bool,
    /// Closing the window hides it to the tray (only while the tray icon is shown).
    pub close_to_tray: bool,
    /// Commands in the tray menu, between "Show" and "Quit".
    pub items: Vec<TrayItem>,
}

impl Default for TrayConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            close_to_tray: true,
            items: vec![
                TrayItem {
                    command: "notes.capture".to_owned(),
                    label: "Quick Note".to_owned(),
                },
                TrayItem {
                    command: "tasks.add".to_owned(),
                    label: "New Task".to_owned(),
                },
            ],
        }
    }
}

/// Parsed `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Config {
    /// Format version (1).
    #[serde(default = "default_version")]
    pub version: u32,
    /// Editor settings.
    #[serde(default)]
    pub editor: EditorConfig,
    /// Preferred theme id.
    #[serde(default)]
    pub theme: Option<String>,
    /// Corner style.
    #[serde(default)]
    pub appearance: AppearanceConfig,
    /// Zotero integration.
    #[serde(default)]
    pub zotero: ZoteroConfig,
    /// User commands.
    #[serde(default)]
    pub commands: Vec<UserCommand>,
    /// Lint tools and rules.
    #[serde(default)]
    pub lint: lint::LintConfig,
    /// Plot scripts.
    #[serde(default)]
    pub plot: m6::PlotConfig,
    /// Exports.
    #[serde(default)]
    pub export: m6::ExportConfig,
    /// Integrated terminal.
    #[serde(default)]
    pub terminal: TerminalConfig,
    /// Tray icon and its menu.
    #[serde(default)]
    pub tray: TrayConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            editor: EditorConfig::default(),
            theme: None,
            appearance: AppearanceConfig::default(),
            zotero: ZoteroConfig::default(),
            commands: Vec::new(),
            lint: lint::LintConfig::default(),
            plot: m6::PlotConfig::default(),
            export: m6::ExportConfig::default(),
            terminal: TerminalConfig::default(),
            tray: TrayConfig::default(),
        }
    }
}

/// Parsed `keymap.toml`: overrides in file order (a later bind of the same key wins).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct Keymap {
    /// `[[bind]]` entries; an empty `command` unbinds the key.
    #[serde(default)]
    pub bind: Vec<KeyBind>,
}

/// Everything read from the config directory.
#[derive(Debug, Clone, Default)]
pub struct ConfigSnapshot {
    /// Settings and user commands.
    pub config: Config,
    /// Key overrides.
    pub keymap: Keymap,
    /// Contents of `user.css`.
    pub user_css: Option<String>,
    /// Builtin and user themes (a user theme replaces a builtin with the same id).
    pub themes: Vec<ThemeSummary>,
    /// Problems found while loading.
    pub warnings: Vec<String>,
    user_themes: BTreeMap<String, Theme>,
}

impl ConfigSnapshot {
    /// A user theme by id (builtins are in `yantt_theme`).
    #[must_use]
    pub fn user_theme(&self, id: &str) -> Option<&Theme> {
        self.user_themes.get(id)
    }

    /// The user command called `name`.
    #[must_use]
    pub fn command(&self, name: &str) -> Option<&UserCommand> {
        self.config.commands.iter().find(|c| c.name == name)
    }

    /// The subset the UI needs.
    #[must_use]
    pub fn to_payload(&self) -> ConfigPayload {
        ConfigPayload {
            editor: EditorSettings {
                font_size: self.config.editor.font_size,
                line_width_ch: self.config.editor.line_width_ch,
            },
            theme: self.config.theme.clone(),
            corners: self.config.appearance.corners.as_str().to_owned(),
            keymap: self.keymap.bind.clone(),
            user_css: self.user_css.clone(),
            themes: self.themes.clone(),
            commands: self
                .config
                .commands
                .iter()
                .map(|c| UserCommandInfo {
                    name: c.name.clone(),
                    key: c.key.clone(),
                    output: c.output,
                })
                .collect(),
            warnings: self.warnings.clone(),
        }
    }
}

/// Path of a configuration file inside `dir`.
#[must_use]
pub fn file_path(dir: &Path, which: ConfigFileKind) -> PathBuf {
    dir.join(match which {
        ConfigFileKind::Config => CONFIG_FILE,
        ConfigFileKind::Keymap => KEYMAP_FILE,
        ConfigFileKind::UserCss => USER_CSS_FILE,
    })
}

/// Commented default content of a configuration file: every option documented,
/// all of them commented out.
#[must_use]
pub fn default_file_text(which: ConfigFileKind) -> &'static str {
    match which {
        ConfigFileKind::Config => DEFAULT_CONFIG,
        ConfigFileKind::Keymap => DEFAULT_KEYMAP,
        ConfigFileKind::UserCss => DEFAULT_USER_CSS,
    }
}

/// Creates the file with its commented default if it does not exist; returns its path.
///
/// # Errors
/// Fails if the directory or the file cannot be created.
pub fn ensure_file(dir: &Path, which: ConfigFileKind) -> io::Result<PathBuf> {
    let path = file_path(dir, which);
    std::fs::create_dir_all(dir)?;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut f) => {
            io::Write::write_all(&mut f, default_file_text(which).as_bytes())?;
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    Ok(path)
}

const DEFAULT_CONFIG: &str = r##"# YANTT settings. Every option is shown with its default; remove the leading
# "#" to change one. The file is reloaded when you save it.

# Format version of this file.
# version = 1

# Id of the theme to use when none was picked from the command palette.
# Builtin ids: "paper", "ink", "catppuccin-latte", "catppuccin-mocha".
# Your own themes go to themes/<id>.toml next to this file.
# theme = "paper"

# [editor]
# Font size of the editor text in px.
# font_size = 17
# Width of the text column in characters.
# line_width_ch = 72

# Zotero: citations (`@` completion, [@key] pills, hover card). YANTT talks to
# the Better BibTeX plug-in of the running Zotero on this machine; no API key.
# [zotero]
# url = "http://localhost:23119"
# Only this machine is accepted unless you set: allow_remote = true
# Better BibTeX auto-export (CSL JSON or BibTeX) used when Zotero is not running:
# export_path = "/home/me/Zotero/library.json"
# Folder of literature notes created from the citation card:
# literature_dir = "lit"

# Integrated terminal. "Claude: Send Selection" starts the program found on PATH
# as `claude`, after asking once for each program path; set an absolute path to
# use a specific one:
# [terminal]
# claude = "/usr/local/bin/claude"

# Tray icon. Closing the window hides it to the tray; left-click the icon
# (or use "Show") to bring it back; right-click opens the menu. Only used when
# the desktop has a tray; without one, closing the window quits as usual. The
# menu entries run palette commands (such as notes.capture, tasks.add,
# notes.newDaily, notes.newFromTemplate); the defaults are the two below, and
# listing any [[tray.items]] replaces them:
# [tray]
# enabled = true
# close_to_tray = true
#
# [[tray.items]]
# command = "notes.capture"
# label = "Quick Note"
#
# [[tray.items]]
# command = "tasks.add"
# label = "New Task"

# Lint runs after a note is saved (never while typing) and underlines findings;
# F8 / Shift+F8 jump between them, Ctrl+. offers the quick fixes.
# Regex rules (per line; "replace" adds a quick fix, $1 refers to groups):
#
# [[lint.rule]]
# name = "double-space"
# pattern = "  +"
# message = "Use a single space"
# severity = "warning"    # "error", "warning", "info" or "hint"
# replace = " "
#
# External checkers. Vale runs as a command (never through a shell); a
# LanguageTool server must be on this machine unless allow_remote = true.
#
# [[lint.tool]]
# name = "vale"
# kind = "vale"
# command = "vale"
#
# [[lint.tool]]
# name = "languagetool"
# kind = "languagetool"
# url = "http://localhost:8081"
# language = "en-US"      # default "auto"

# User commands appear in the command palette as "Run: <name>".
# `run` is split into arguments like a shell would split it (quotes work), but
# it is never run by a shell: no pipes, redirects, variables or globbing.
# Inside an argument, {file} is the absolute path of the active note,
# {selection} the selected text (one single argument, whatever it contains) and
# {vault} the notes folder. The command runs in the notes folder.
# A selection that starts with "-" would be taken as an option, so a command
# that begins an argument with {selection} must have -- before it
# (run = "grep -n -- {selection} {file}"); otherwise the command is refused
# when the selection starts with "-". On timeout the whole process group is killed.
#
# [[commands]]
# name = "Word count"
# run = "wc -w {file}"
# key = "Ctrl+Alt+W"      # optional key binding
# output = "notify"       # "notify" (toast), "buffer" ("Command output" panel) or
#                         # "terminal" (a read-only tab in the terminal panel; no shell)
# timeout_s = 30          # the process is killed after this many seconds

# Plots: `<!-- plot: script=plots/fig.py out=fig.png -->` blocks run on demand
# ("Plot: Run"), after you confirmed the exact script. Python comes from here.
# [plot]
# python = "/home/me/venvs/notes/bin/python"
# venv = "/home/me/venvs/notes"
# timeout_s = 60

# Pandoc export ("Export: Pandoc...") and .bib export. Exports only write files:
# they never run git. Templates and filters under templates/export/ are trusted code.
# [export]
# subfolder = "yantt-export"
# pandoc = "pandoc"
# lua_filters = []
# defaults = "/home/me/pandoc/defaults.yaml"
"##;

const DEFAULT_KEYMAP: &str = r#"# YANTT key bindings. Each [[bind]] gives a command (see the command palette;
# ids such as "view.toggle.sidebar") a key, replacing its default key.
# An empty command removes whatever is bound to the key.
# The file is reloaded when you save it.
#
# [[bind]]
# key = "Ctrl+Alt+T"
# command = "view.toggle.panel"
#
# [[bind]]
# key = "Ctrl+B"
# command = ""
"#;

const DEFAULT_USER_CSS: &str = "/* YANTT user stylesheet: applied after the theme and reloaded when saved.\n   Colours are CSS variables such as --y-editor-bg and --y-ui-fg; override them\n   or style any element. Example:\n\n   :root { --y-editor-bg: #fdf6e3; }\n*/\n";

/// Loads the config directory without a previous snapshot.
#[must_use]
pub fn load(dir: &Path) -> ConfigSnapshot {
    load_with(dir, None)
}

/// Loads the config directory. Files that fail to parse keep their content from
/// `prev` and add a warning.
#[must_use]
pub fn load_with(dir: &Path, prev: Option<&ConfigSnapshot>) -> ConfigSnapshot {
    let mut warnings = Vec::new();
    let mut config = load_toml::<Config>(
        &dir.join(CONFIG_FILE),
        CONFIG_FILE,
        prev.map(|p| &p.config),
        &mut warnings,
        check_config,
    );
    let keymap = load_toml::<Keymap>(
        &dir.join(KEYMAP_FILE),
        KEYMAP_FILE,
        prev.map(|p| &p.keymap),
        &mut warnings,
        check_keymap,
    );
    let user_css = match read_text(&dir.join(USER_CSS_FILE)) {
        Ok(t) => t,
        Err(e) => {
            warnings.push(format!("{USER_CSS_FILE}: {e}"));
            prev.and_then(|p| p.user_css.clone())
        }
    };
    let (themes, user_themes) = load_themes(&dir.join(THEMES_DIR), prev, &mut warnings);
    dedupe_commands(&mut config, &mut warnings);
    validate_tray(&mut config.tray, &mut warnings);
    lint::validate(&mut config.lint, &mut warnings);
    let z = &mut config.zotero;
    if !z.allow_remote && !is_loopback_url(&z.url) {
        let m = format!(
            "zotero.url {:?} is not on this machine; Zotero is disabled (use localhost, or set zotero.allow_remote = true)",
            z.url
        );
        warnings.push(format!("{CONFIG_FILE}: {m}"));
        z.disabled = Some(m);
    }
    ConfigSnapshot {
        config,
        keymap,
        user_css,
        themes,
        warnings,
        user_themes,
    }
}

fn read_text(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read(path) {
        Ok(b) => String::from_utf8(b)
            .map(Some)
            .map_err(|_| "not UTF-8 text".to_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn line_col(src: &str, offset: usize) -> (usize, usize) {
    let end = offset.min(src.len());
    let before = src.get(..end).unwrap_or("");
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, col)
}

fn toml_error(name: &str, src: &str, e: &toml::de::Error) -> String {
    match e.span() {
        Some(span) => {
            let (l, c) = line_col(src, span.start);
            format!("{name}:{l}:{c}: {}", e.message())
        }
        None => format!("{name}: {}", e.message()),
    }
}

/// Parses one TOML file into `T`; on any problem returns `prev` (or the default).
fn load_toml<T: for<'de> Deserialize<'de> + Default + Clone>(
    path: &Path,
    name: &str,
    prev: Option<&T>,
    warnings: &mut Vec<String>,
    check: fn(&toml::Table, &mut Vec<String>, &str),
) -> T {
    let fallback = || prev.cloned().unwrap_or_default();
    let src = match read_text(path) {
        Ok(Some(s)) => s,
        Ok(None) => return T::default(),
        Err(e) => {
            warnings.push(format!("{name}: {e}"));
            return fallback();
        }
    };
    match toml::from_str::<T>(&src) {
        Ok(v) => {
            if let Ok(table) = toml::from_str::<toml::Table>(&src) {
                check(&table, warnings, name);
            }
            v
        }
        Err(e) => {
            warnings.push(toml_error(name, &src, &e));
            fallback()
        }
    }
}

fn unknown_keys(
    table: &toml::Table,
    known: &[&str],
    path: &str,
    name: &str,
    out: &mut Vec<String>,
) {
    for k in table.keys() {
        if !known.contains(&k.as_str()) {
            out.push(format!("{name}: unknown key {path}{k} (ignored)"));
        }
    }
}

fn check_config(t: &toml::Table, out: &mut Vec<String>, name: &str) {
    unknown_keys(
        t,
        &[
            "version",
            "editor",
            "theme",
            "appearance",
            "zotero",
            "commands",
            "lint",
            "plot",
            "export",
            "terminal",
            "tray",
        ],
        "",
        name,
        out,
    );
    if let Some(toml::Value::Table(e)) = t.get("editor") {
        unknown_keys(e, &["font_size", "line_width_ch"], "editor.", name, out);
    }
    if let Some(toml::Value::Table(a)) = t.get("appearance") {
        unknown_keys(a, &["corners"], "appearance.", name, out);
    }
    if let Some(toml::Value::Table(e)) = t.get("terminal") {
        unknown_keys(e, &["claude"], "terminal.", name, out);
    }
    if let Some(toml::Value::Table(e)) = t.get("tray") {
        unknown_keys(
            e,
            &["enabled", "close_to_tray", "items"],
            "tray.",
            name,
            out,
        );
        if let Some(toml::Value::Array(items)) = e.get("items") {
            for i in items.iter().filter_map(toml::Value::as_table) {
                unknown_keys(i, &["command", "label"], "tray.items.", name, out);
            }
        }
    }
    if let Some(toml::Value::Table(z)) = t.get("zotero") {
        unknown_keys(
            z,
            &["url", "export_path", "literature_dir", "allow_remote"],
            "zotero.",
            name,
            out,
        );
    }
    if let Some(toml::Value::Array(cmds)) = t.get("commands") {
        for c in cmds.iter().filter_map(toml::Value::as_table) {
            unknown_keys(
                c,
                &["name", "run", "key", "output", "timeout_s"],
                "commands.",
                name,
                out,
            );
        }
    }
    for (key, known) in [("plot", m6::PLOT_KEYS), ("export", m6::EXPORT_KEYS)] {
        if let Some(toml::Value::Table(e)) = t.get(key) {
            unknown_keys(e, known, &format!("{key}."), name, out);
        }
    }
    if let Some(toml::Value::Table(l)) = t.get("lint") {
        unknown_keys(l, &["tool", "rule"], "lint.", name, out);
        for (key, known) in [("tool", lint::TOOL_KEYS), ("rule", lint::RULE_KEYS)] {
            if let Some(toml::Value::Array(a)) = l.get(key) {
                for e in a.iter().filter_map(toml::Value::as_table) {
                    unknown_keys(e, known, &format!("lint.{key}."), name, out);
                }
            }
        }
    }
    if let Some(v) = t.get("version").and_then(toml::Value::as_integer)
        && v != 1
    {
        out.push(format!(
            "{name}: unsupported version {v}; reading it as version 1"
        ));
    }
}

fn check_keymap(t: &toml::Table, out: &mut Vec<String>, name: &str) {
    unknown_keys(t, &["version", "bind"], "", name, out);
    if let Some(toml::Value::Array(binds)) = t.get("bind") {
        for b in binds.iter().filter_map(toml::Value::as_table) {
            unknown_keys(b, &["key", "command"], "bind.", name, out);
        }
    }
}

fn dedupe_commands(config: &mut Config, warnings: &mut Vec<String>) {
    let mut seen = std::collections::BTreeSet::new();
    config.commands.retain(|c| {
        if c.name.trim().is_empty() || c.run.trim().is_empty() {
            warnings.push(format!(
                "{CONFIG_FILE}: command {:?} needs a name and a run line (ignored)",
                c.name
            ));
            return false;
        }
        if !seen.insert(c.name.clone()) {
            warnings.push(format!(
                "{CONFIG_FILE}: duplicate command {:?} (ignored)",
                c.name
            ));
            return false;
        }
        true
    });
}

fn validate_tray(tray: &mut TrayConfig, warnings: &mut Vec<String>) {
    tray.items.retain(|i| {
        if i.command.trim().is_empty() || i.label.trim().is_empty() {
            warnings.push(format!(
                "{CONFIG_FILE}: tray item {:?} needs a command and a label (ignored)",
                i.label
            ));
            return false;
        }
        true
    });
}

fn summary(id: &str, t: &Theme, builtin: bool) -> ThemeSummary {
    ThemeSummary {
        id: id.to_owned(),
        title: t.name.clone(),
        appearance: match t.appearance {
            Appearance::Light => "light",
            Appearance::Dark => "dark",
        }
        .to_owned(),
        builtin,
        swatches: [
            "editor.bg",
            "editor.fg",
            "accent",
            "syn.heading",
            "syn.link",
            "syn.code-bg",
        ]
        .iter()
        .filter_map(|r| t.colour(r).map(|c| c.to_css()))
        .collect(),
    }
}

type Themes = (Vec<ThemeSummary>, BTreeMap<String, Theme>);

fn load_themes(dir: &Path, prev: Option<&ConfigSnapshot>, warnings: &mut Vec<String>) -> Themes {
    let mut user: BTreeMap<String, Theme> = BTreeMap::new();
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    match std::fs::read_dir(dir) {
        Ok(rd) => {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.extension().is_some_and(|e| e == "toml")
                    && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                {
                    files.push((stem.to_owned(), p));
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => warnings.push(format!("{THEMES_DIR}: {e}")),
    }
    files.sort();
    for (id, path) in files {
        let name = format!("{THEMES_DIR}/{id}.toml");
        let parsed = read_text(&path)
            .and_then(|t| t.ok_or_else(|| "file vanished".to_owned()))
            .and_then(|t| yantt_theme::parse(&id, &t, None).map_err(|e| e.to_string()));
        match parsed {
            Ok(t) => {
                user.insert(id, t);
            }
            Err(e) => {
                warnings.push(format!("{name}: {e}"));
                if let Some(old) = prev.and_then(|p| p.user_themes.get(&id)) {
                    user.insert(id, old.clone());
                }
            }
        }
    }
    let mut list = Vec::new();
    for id in yantt_theme::BUILTIN_IDS {
        if let Some(u) = user.get(*id) {
            warnings.push(format!(
                "{THEMES_DIR}/{id}.toml: replaces the builtin theme {id:?}"
            ));
            list.push(summary(id, u, false));
        } else if let Some(t) = yantt_theme::builtin(id) {
            list.push(summary(id, &t, true));
        }
    }
    for (id, t) in &user {
        if !yantt_theme::BUILTIN_IDS.contains(&id.as_str()) {
            list.push(summary(id, t, false));
        }
    }
    (list, user)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    const THEME: &str = r##"
version = 1
name = "Mine"
appearance = "light"
[roles]
"editor.bg" = "#ffffff"
"##;

    #[test]
    fn command_output_terminal_mode() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            CONFIG_FILE,
            "[[commands]]\nname = \"T\"\nrun = \"true\"\noutput = \"terminal\"\n",
        );
        let s = load(d.path());
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        assert_eq!(s.config.commands[0].output, OutputMode::Terminal);
    }

    #[test]
    fn tray_defaults_and_parse() {
        let d = tempfile::tempdir().unwrap();
        let s = load(d.path());
        assert!(s.config.tray.enabled && s.config.tray.close_to_tray);
        let cmds: Vec<_> = s
            .config
            .tray
            .items
            .iter()
            .map(|i| i.command.as_str())
            .collect();
        assert_eq!(cmds, ["notes.capture", "tasks.add"]);
        write(
            d.path(),
            CONFIG_FILE,
            "[tray]\nclose_to_tray = false\n[[tray.items]]\ncommand = \"notes.newDaily\"\nlabel = \"Daily\"\n",
        );
        let s = load(d.path());
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        assert!(s.config.tray.enabled && !s.config.tray.close_to_tray);
        assert_eq!(s.config.tray.items.len(), 1);
        assert_eq!(s.config.tray.items[0].label, "Daily");
        write(d.path(), CONFIG_FILE, "[tray]\nitems = []\n");
        assert!(load(d.path()).config.tray.items.is_empty());
    }

    #[test]
    fn tray_rejects_bad_entries() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            CONFIG_FILE,
            "[tray]\nbogus = 1\n[[tray.items]]\ncommand = \"\"\nlabel = \"X\"\n[[tray.items]]\ncommand = \"a\"\nlabel = \"A\"\nargs = 1\n",
        );
        let s = load(d.path());
        assert_eq!(s.config.tray.items.len(), 1);
        let w = s.warnings.join("\n");
        assert!(w.contains("unknown key tray.bogus"), "{w}");
        assert!(w.contains("unknown key tray.items.args"), "{w}");
        assert!(w.contains("needs a command and a label"), "{w}");
        write(d.path(), CONFIG_FILE, "[tray]\nenabled = \"yes\"\n");
        let s = load(d.path());
        assert!(!s.warnings.is_empty());
        assert!(s.config.tray.enabled);
    }

    #[test]
    fn defaults_when_missing() {
        let d = tempfile::tempdir().unwrap();
        let s = load(&d.path().join("nope"));
        assert_eq!(s.config, Config::default());
        assert_eq!(s.config.editor.font_size, 17);
        assert_eq!(s.config.editor.line_width_ch, 72);
        assert!(s.keymap.bind.is_empty());
        assert!(s.user_css.is_none());
        assert!(s.warnings.is_empty());
        let ids: Vec<_> = s.themes.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            ["paper", "ink", "catppuccin-latte", "catppuccin-mocha"]
        );
        assert!(s.themes.iter().all(|t| t.builtin));
    }

    #[test]
    fn zotero_section_defaults_and_overrides() {
        let d = tempfile::tempdir().unwrap();
        let s = load(d.path());
        assert_eq!(s.config.zotero.url, "http://localhost:23119");
        assert_eq!(s.config.zotero.literature_dir, "lit");
        assert!(s.config.zotero.export_path.is_none());
        write(
            d.path(),
            CONFIG_FILE,
            "[zotero]\nurl = \"http://127.0.0.1:9\"\nexport_path = \"/x/lib.json\"\nliterature_dir = \"refs\"\nbogus = 1\n",
        );
        let s = load(d.path());
        assert_eq!(s.config.zotero.url, "http://127.0.0.1:9");
        assert_eq!(s.config.zotero.export_path.as_deref(), Some("/x/lib.json"));
        assert_eq!(s.config.zotero.literature_dir, "refs");
        assert_eq!(s.warnings.len(), 1, "{:?}", s.warnings);
        assert!(s.warnings[0].contains("zotero.bogus"));
    }

    #[test]
    fn loopback_urls() {
        for u in [
            "http://localhost:23119",
            "http://LOCALHOST",
            "https://127.0.0.1:1/x",
            "http://127.9.9.9",
            "http://[::1]:23119/",
            "http://user@localhost/",
        ] {
            assert!(is_loopback_url(u), "{u}");
        }
        for u in [
            "http://example.com",
            "http://localhost.evil.com",
            "http://localhost@evil.com/",
            "http://10.0.0.1",
            "http://[::2]",
            "http://0.0.0.0",
            "ftp://localhost",
            "localhost:23119",
            "",
        ] {
            assert!(!is_loopback_url(u), "{u}");
        }
    }

    #[test]
    fn remote_zotero_url_is_disabled_unless_allowed() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            CONFIG_FILE,
            "[zotero]\nurl = \"http://zotero.example.org:23119\"\n",
        );
        let s = load(d.path());
        assert!(s.config.zotero.disabled.is_some());
        assert_eq!(s.warnings.len(), 1, "{:?}", s.warnings);
        assert!(s.warnings[0].contains("Zotero is disabled"));
        write(
            d.path(),
            CONFIG_FILE,
            "[zotero]\nurl = \"http://zotero.example.org:23119\"\nallow_remote = true\n",
        );
        let s = load(d.path());
        assert!(s.config.zotero.disabled.is_none());
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    }

    #[test]
    fn parses_full_example() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            CONFIG_FILE,
            r#"
version = 1
theme = "mine"
[editor]
font_size = 18
line_width_ch = 80
[[commands]]
name = "Count"
run = "wc -w {file}"
key = "Ctrl+Alt+W"
output = "buffer"
timeout_s = 5
[[commands]]
name = "Plain"
run = "true"
"#,
        );
        write(
            d.path(),
            KEYMAP_FILE,
            "[[bind]]\nkey = \"Ctrl+Alt+T\"\ncommand = \"x.y\"\n[[bind]]\nkey = \"Ctrl+B\"\ncommand = \"\"\n",
        );
        write(d.path(), USER_CSS_FILE, "body{}");
        let s = load(d.path());
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        assert_eq!(s.config.editor.font_size, 18);
        assert_eq!(s.config.editor.line_width_ch, 80);
        assert_eq!(s.config.theme.as_deref(), Some("mine"));
        assert_eq!(s.config.commands.len(), 2);
        assert_eq!(s.config.commands[0].output, OutputMode::Buffer);
        assert_eq!(s.config.commands[0].timeout_s, 5);
        assert_eq!(s.config.commands[1].output, OutputMode::Notify);
        assert_eq!(s.config.commands[1].timeout_s, 30);
        assert_eq!(s.keymap.bind.len(), 2);
        assert_eq!(s.keymap.bind[1].command, "");
        assert_eq!(s.user_css.as_deref(), Some("body{}"));
        let p = s.to_payload();
        assert_eq!(p.commands[0].key.as_deref(), Some("Ctrl+Alt+W"));
        assert_eq!(p.editor.font_size, 18);
    }

    #[test]
    fn error_keeps_last_good_and_warns_with_position() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), CONFIG_FILE, "[editor]\nfont_size = 20\n");
        write(d.path(), USER_CSS_FILE, "a{}");
        let good = load(d.path());
        assert_eq!(good.config.editor.font_size, 20);
        write(
            d.path(),
            CONFIG_FILE,
            "[editor]\nfont_size = 20\nline_width_ch = \"wide\"\n",
        );
        let s = load_with(d.path(), Some(&good));
        assert_eq!(s.config.editor.font_size, 20);
        assert_eq!(s.warnings.len(), 1);
        assert!(
            s.warnings[0].starts_with("config.toml:3:"),
            "{:?}",
            s.warnings
        );
        // Syntax error too; and without a previous snapshot the defaults apply.
        write(d.path(), CONFIG_FILE, "[editor\n");
        let s = load_with(d.path(), Some(&good));
        assert_eq!(s.config.editor.font_size, 20);
        assert!(
            s.warnings[0].starts_with("config.toml:1:"),
            "{:?}",
            s.warnings
        );
        assert_eq!(load(d.path()).config, Config::default());
        // user.css was untouched.
        assert_eq!(s.user_css.as_deref(), Some("a{}"));
    }

    #[test]
    fn broken_theme_keeps_last_good() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "themes/mine.toml", THEME);
        let good = load(d.path());
        write(d.path(), "themes/mine.toml", "version = 9\n");
        let s = load_with(d.path(), Some(&good));
        assert!(s.user_theme("mine").is_some());
        assert!(s.warnings.iter().any(|w| w.starts_with("themes/mine.toml")));
        std::fs::remove_file(d.path().join("themes/mine.toml")).unwrap();
        assert!(
            load_with(d.path(), Some(&good))
                .user_theme("mine")
                .is_none()
        );
    }

    #[test]
    fn user_theme_listed_and_overrides_builtin() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "themes/mine.toml", THEME);
        write(d.path(), "themes/ink.toml", THEME);
        let s = load(d.path());
        let mine = s.themes.iter().find(|t| t.id == "mine").unwrap();
        assert!(!mine.builtin);
        assert_eq!(mine.title, "Mine");
        assert_eq!(mine.appearance, "light");
        let def = s.themes.iter().find(|t| t.id == "ink").unwrap();
        assert!(!def.builtin);
        assert_eq!(def.title, "Mine");
        assert_eq!(s.themes.len(), 5);
        assert_eq!(s.warnings.len(), 1);
        assert!(s.warnings[0].contains("replaces the builtin"));
        assert_eq!(
            s.user_theme("mine")
                .unwrap()
                .colour("editor.bg")
                .unwrap()
                .to_css(),
            "#ffffff"
        );
    }

    #[test]
    fn unknown_keys_warn() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            CONFIG_FILE,
            "colour = 1\n[editor]\nfont = 3\n[[commands]]\nname=\"a\"\nrun=\"b\"\nshell=true\n",
        );
        write(
            d.path(),
            KEYMAP_FILE,
            "[[bind]]\nkey=\"A\"\ncommand=\"c\"\nwhen=\"x\"\n",
        );
        let s = load(d.path());
        let w = s.warnings.join("\n");
        assert!(w.contains("unknown key colour"), "{w}");
        assert!(w.contains("unknown key editor.font"), "{w}");
        assert!(w.contains("unknown key commands.shell"), "{w}");
        assert!(w.contains("keymap.toml: unknown key bind.when"), "{w}");
        assert_eq!(s.warnings.len(), 4);
        assert_eq!(s.config.commands.len(), 1);
    }

    #[test]
    fn invalid_commands_dropped() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            CONFIG_FILE,
            "[[commands]]\nname=\"a\"\nrun=\"x\"\n[[commands]]\nname=\"a\"\nrun=\"y\"\n[[commands]]\nname=\"\"\nrun=\"y\"\n",
        );
        let s = load(d.path());
        assert_eq!(s.config.commands.len(), 1);
        assert_eq!(s.config.commands[0].run, "x");
        assert_eq!(s.warnings.len(), 2);
    }

    #[test]
    fn dir_resolution_order() {
        let os = |s: &str| Some(OsString::from(s));
        assert_eq!(
            resolve_dir(os("/o"), os("/x"), Some("/h".into())),
            PathBuf::from("/o")
        );
        assert_eq!(
            resolve_dir(os(""), os("/x"), Some("/h".into())),
            PathBuf::from("/x/yantt")
        );
        assert_eq!(
            resolve_dir(None, None, Some("/h".into())),
            PathBuf::from("/h/.config/yantt")
        );
    }

    #[test]
    fn ensure_file_writes_commented_default_once() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("cfg");
        let p = ensure_file(&dir, ConfigFileKind::Config).unwrap();
        assert_eq!(p, dir.join("config.toml"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), DEFAULT_CONFIG);
        std::fs::write(&p, "[editor]\nfont_size = 9\n").unwrap();
        ensure_file(&dir, ConfigFileKind::Config).unwrap();
        assert!(
            std::fs::read_to_string(&p)
                .unwrap()
                .contains("font_size = 9")
        );
        // The shipped defaults parse and change nothing.
        std::fs::remove_file(&p).unwrap();
        for k in [
            ConfigFileKind::Config,
            ConfigFileKind::Keymap,
            ConfigFileKind::UserCss,
        ] {
            ensure_file(&dir, k).unwrap();
        }
        let s = load(&dir);
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        assert_eq!(s.config, Config::default());
        assert!(s.keymap.bind.is_empty());
    }
}
