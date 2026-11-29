//! Plots: a marker comment in a note names a Python script; "Plot: Run" runs it and
//! stores the PNG under `assets/`.
//!
//! ```markdown
//! <!-- plot: script=plots/fig1.py out=fig1.png args="--n 3" inputs=data/a.csv,data/b.csv -->
//! ![Figure 1](assets/fig1.png)
//! ```
//!
//! The script writes `$NOTES_OUT/<out>`; `NOTES_OUT` is a fresh temporary folder chosen
//! by YANTT. The result is checked (canonical path inside that folder, a PNG, size
//! cap) and moved atomically to `assets/<out>` through the vault's path guard.
//!
//! Trust (D89): a script runs only after the user confirmed its exact content. The
//! decision covers the script and every `*.py` below the script's folder (hashed
//! together); it is stored per machine in `$STATE/plot-trust.json`, so a pulled script
//! change asks again. The hash is re-checked on the worker right before the spawn. It does NOT cover files that
//! are not `.py` (extension modules, data), the virtual environment, installed packages or the environment. The interpreter is run as `python -I -B` (isolated mode: no
//! user site, no `PYTHON*` variables, no script-directory import path, no bytecode).
//! There is no sandbox (D83): a trusted script can do what the user can do.
//!
//! Staleness: the sidecar `assets/<out>.plot.json` stores a hash of (script tree,
//! interpreter, arguments, declared inputs) taken before the run; a block is stale
//! when the current hash differs. Modification times are never used.

use crate::state::{AppState, lock};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use yantt_core_types::{
    ChangeOrigin, ContentHash, CoreEvent, OriginKind, PlotBlockInfo, PlotConfirm, PlotFile,
    PlotState, Reply, UiError, UiErrorKind, VaultPath,
};
use yantt_runner::{JobEnd, JobSpec};
use yantt_vault::fs::{Fs, RealFs};

/// Largest image taken from a script.
const MAX_IMAGE: u64 = 50 * 1024 * 1024;
/// Most `*.py` files hashed for one script.
const MAX_TREE_FILES: usize = 5000;
/// Largest source file hashed.
const MAX_SOURCE: u64 = 8 * 1024 * 1024;
const NOT_COVERED: &str = "Not covered: only .py files in the script's folder are checked. Everything else is not: \
files that are not .py (compiled extension modules such as .so, data files, and anything the script runs or loads), \
the Python virtual environment and installed packages (site-packages), and the environment \
(variables, PATH, interpreter). Python runs with the same rights as you; there is no sandbox.";

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

/// One plot marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    /// 0-based among the markers of the note.
    pub index: usize,
    /// 1-based line of the comment.
    pub line: u32,
    /// Vault path of the script.
    pub script: String,
    /// File name of the PNG (stored as `assets/<out>`).
    pub out: String,
    /// Arguments after the script.
    pub args: Vec<String>,
    /// Declared inputs (vault paths) that make the plot stale when they change.
    pub inputs: Vec<String>,
    /// Why the marker is unusable.
    pub error: Option<String>,
}

fn valid_out(name: &str) -> bool {
    name.ends_with(".png")
        && name.len() > 4
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn parse_marker(inner: &str, index: usize, line: u32) -> Marker {
    let mut m = Marker {
        index,
        line,
        script: String::new(),
        out: String::new(),
        args: Vec::new(),
        inputs: Vec::new(),
        error: None,
    };
    let toks = match shell_words::split(inner) {
        Ok(t) => t,
        Err(e) => {
            m.error = Some(format!("cannot read the marker: {e}"));
            return m;
        }
    };
    for t in toks {
        let Some((k, v)) = t.split_once('=') else {
            m.error = Some(format!("expected key=value, found {t:?}"));
            return m;
        };
        match k {
            "script" => m.script = v.to_owned(),
            "out" => m.out = v.to_owned(),
            "args" => match shell_words::split(v) {
                Ok(a) => m.args = a,
                Err(e) => m.error = Some(format!("args: {e}")),
            },
            "inputs" => {
                m.inputs = v
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            other => m.error = Some(format!("unknown key {other:?}")),
        }
    }
    if m.error.is_some() {
        return m;
    }
    if m.script.is_empty() {
        m.error = Some("script= is missing".to_owned());
    } else if !Path::new(&m.script)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("py"))
        || VaultPath::from_rel(&m.script).is_err()
    {
        m.error = Some("script must be a .py file inside the notes folder".to_owned());
    }
    if m.error.is_none() && m.out.is_empty() {
        let stem = Path::new(&m.script)
            .file_stem()
            .map_or(String::new(), |s| s.to_string_lossy().into_owned());
        m.out = format!("{stem}.png");
    }
    if m.error.is_none() && !valid_out(&m.out) {
        m.error = Some("out must be a plain file name ending in .png".to_owned());
    }
    if m.error.is_none() && m.inputs.iter().any(|i| VaultPath::from_rel(i).is_err()) {
        m.error = Some("inputs must be paths inside the notes folder".to_owned());
    }
    m
}

/// Plot markers of a note text: lines of the form `<!-- plot: ... -->` outside code
/// fences.
#[must_use]
pub fn parse(text: &str) -> Vec<Marker> {
    let mut out = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let ticks = line.chars().take_while(|c| *c == '`' || *c == '~').count();
        if ticks >= 3 {
            let c = line.chars().next().unwrap_or('`');
            match fence {
                None => fence = Some((c, ticks)),
                Some((fc, n)) if fc == c && ticks >= n && line[ticks..].trim().is_empty() => {
                    fence = None;
                }
                _ => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        let Some(rest) = line.strip_prefix("<!--") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix("plot:") else {
            continue;
        };
        let Some(inner) = rest.strip_suffix("-->") else {
            continue;
        };
        let line_no = u32::try_from(i + 1).unwrap_or(u32::MAX);
        out.push(parse_marker(inner.trim(), out.len(), line_no));
    }
    out
}

/// A file of the script tree with its content hash.
struct TreeFile {
    rel: String,
    hash: ContentHash,
}

/// The script and every `*.py` below its folder. Symlinks, virtual environments
/// (folders with `pyvenv.cfg`), hidden folders and `__pycache__` are not entered; a
/// symlinked `*.py` is an error because Python would follow it.
fn script_tree(root: &Path, script: &str) -> Result<Vec<TreeFile>, String> {
    let sp = VaultPath::from_rel(script).map_err(|e| e.to_string())?;
    let abs = RealFs.guard(root, &sp).map_err(|e| e.to_string())?;
    if !abs.is_file() {
        return Err(format!("script {script} not found"));
    }
    let dir = abs.parent().ok_or("script has no folder")?.to_path_buf();
    let mut files = Vec::new();
    let mut stack = vec![dir];
    while let Some(d) = stack.pop() {
        let rd = std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        for ent in rd {
            let ent = ent.map_err(|e| e.to_string())?;
            let name = ent.file_name().to_string_lossy().into_owned();
            let p = ent.path();
            let ft = ent.file_type().map_err(|e| e.to_string())?;
            let is_py = Path::new(&name).extension().is_some_and(|e| e == "py");
            if ft.is_symlink() {
                if is_py {
                    return Err(format!(
                        "{} is a symbolic link; scripts must be plain files",
                        p.display()
                    ));
                }
            } else if ft.is_dir() {
                if name.starts_with('.') || name == "__pycache__" || p.join("pyvenv.cfg").exists() {
                    continue;
                }
                stack.push(p);
            } else if is_py {
                if files.len() >= MAX_TREE_FILES {
                    return Err(format!(
                        "more than {MAX_TREE_FILES} Python files next to the script"
                    ));
                }
                let meta = ent.metadata().map_err(|e| e.to_string())?;
                if meta.len() > MAX_SOURCE {
                    return Err(format!("{} is larger than 8 MiB", p.display()));
                }
                let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                let rel = p.strip_prefix(root).map_or_else(
                    |_| p.display().to_string(),
                    |r| r.to_string_lossy().into_owned(),
                );
                files.push(TreeFile {
                    rel,
                    hash: ContentHash::of(&bytes),
                });
            }
        }
    }
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(files)
}

fn tree_hash(files: &[TreeFile]) -> ContentHash {
    let mut buf = String::new();
    for f in files {
        buf.push_str(&format!("{}\0{}\n", f.rel, f.hash));
    }
    ContentHash::of(buf.as_bytes())
}

/// Hash that decides staleness (see the module docs).
fn stale_hash(root: &Path, m: &Marker, python: &str, tree: ContentHash) -> ContentHash {
    let mut buf = format!("{tree}\n{python}\n{:?}\n{}\n", m.args, m.script);
    for i in &m.inputs {
        let h = VaultPath::from_rel(i)
            .ok()
            .and_then(|p| RealFs.guard(root, &p).ok())
            .and_then(|p| std::fs::read(p).ok())
            .map_or_else(|| "missing".to_owned(), |b| ContentHash::of(&b).to_hex());
        buf.push_str(&format!("{i}\0{h}\n"));
    }
    ContentHash::of(buf.as_bytes())
}

#[derive(Serialize, Deserialize)]
struct Sidecar {
    version: u32,
    hash: String,
    script: String,
    ran_at: u64,
}

fn out_path(m: &Marker) -> Result<VaultPath, String> {
    VaultPath::from_rel(&format!("assets/{}", m.out)).map_err(|e| e.to_string())
}

fn sidecar_path(m: &Marker) -> Result<VaultPath, String> {
    VaultPath::from_rel(&format!("assets/{}.plot.json", m.out)).map_err(|e| e.to_string())
}

fn python_of(app: &AppState) -> String {
    lock(&app.config).config.plot.interpreter()
}

fn state_of(root: &Path, m: &Marker, python: &str) -> (PlotState, Option<String>) {
    if let Some(e) = &m.error {
        return (PlotState::Invalid, Some(e.clone()));
    }
    let tree = match script_tree(root, &m.script) {
        Ok(t) => tree_hash(&t),
        Err(e) => return (PlotState::Invalid, Some(e)),
    };
    let now = stale_hash(root, m, python, tree).to_hex();
    let read = |p: Result<VaultPath, String>| {
        let abs = RealFs.guard(root, &p.ok()?).ok()?;
        std::fs::read(abs).ok()
    };
    let (Some(_png), Some(side)) = (read(out_path(m)), read(sidecar_path(m))) else {
        return (PlotState::NeverRun, None);
    };
    match serde_json::from_slice::<Sidecar>(&side) {
        Ok(s) if s.hash == now => (PlotState::Fresh, None),
        Ok(_) => (PlotState::Stale, None),
        Err(_) => (PlotState::Stale, Some("unreadable sidecar".to_owned())),
    }
}

/// The state of every marker of `text`.
pub(crate) fn status(app: &AppState, text: &str) -> Result<Reply, UiError> {
    let root = vault_root(app)?;
    let python = python_of(app);
    let blocks = parse(text)
        .iter()
        .map(|m| {
            let (state, message) = state_of(&root, m, &python);
            PlotBlockInfo {
                index: u32::try_from(m.index).unwrap_or(u32::MAX),
                line: m.line,
                script: m.script.clone(),
                out: m.out.clone(),
                state,
                message,
            }
        })
        .collect();
    Ok(Reply::PlotStatus { blocks })
}

fn vault_root(app: &AppState) -> Result<PathBuf, UiError> {
    lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().to_path_buf())
        .ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))
}

// ---- trust store ----

#[derive(Serialize, Deserialize, Default)]
struct TrustFile {
    trusted: Vec<TrustEntry>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
struct TrustEntry {
    vault: String,
    script: String,
    hash: String,
}

static TRUST_IO: Mutex<()> = Mutex::new(());

fn trust_file(app: &AppState) -> PathBuf {
    app.state_file
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("plot-trust.json")
}

fn trust_entry(root: &Path, script: &str, hash: ContentHash) -> TrustEntry {
    TrustEntry {
        vault: root.display().to_string(),
        script: script.to_owned(),
        hash: hash.to_hex(),
    }
}

fn is_trusted(app: &AppState, root: &Path, script: &str, hash: ContentHash) -> bool {
    let _g = TRUST_IO
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let want = trust_entry(root, script, hash);
    std::fs::read(trust_file(app))
        .ok()
        .and_then(|b| serde_json::from_slice::<TrustFile>(&b).ok())
        .is_some_and(|t| t.trusted.contains(&want))
}

fn trust(app: &AppState, root: &Path, script: &str, hash: ContentHash) -> std::io::Result<()> {
    let _g = TRUST_IO
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = trust_file(app);
    let mut t = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<TrustFile>(&b).ok())
        .unwrap_or_default();
    // One decision per script: a changed script replaces the old hash.
    t.trusted
        .retain(|e| !(e.vault == root.display().to_string() && e.script == script));
    t.trusted.push(trust_entry(root, script, hash));
    if let Some(dir) = path.parent() {
        RealFs.create_dir_all(dir)?;
    }
    let data = serde_json::to_vec_pretty(&t).map_err(std::io::Error::other)?;
    RealFs.write_atomic(&path, &data)
}

// ---- run ----

fn first_lines(s: &str, n: usize) -> String {
    let t: Vec<&str> = s.trim().lines().rev().take(n).collect();
    t.into_iter().rev().collect::<Vec<_>>().join("\n")
}

/// Runs plot marker `index` of `text`. See the module docs for the trust rules.
pub(crate) fn run(
    app: &AppState,
    note: &VaultPath,
    text: &str,
    index: u32,
    confirm: Option<&str>,
) -> Result<Reply, UiError> {
    let root = vault_root(app)?;
    let markers = parse(text);
    let m = markers
        .get(index as usize)
        .ok_or_else(|| err(UiErrorKind::NotFound, "there is no such plot marker"))?
        .clone();
    if let Some(e) = &m.error {
        return Err(err(UiErrorKind::Command, format!("plot marker: {e}")));
    }
    let tree = script_tree(&root, &m.script).map_err(|e| err(UiErrorKind::Command, e))?;
    let th = tree_hash(&tree);
    let sp =
        VaultPath::from_rel(&m.script).map_err(|e| err(UiErrorKind::InvalidPath, e.to_string()))?;
    let script_abs = RealFs
        .guard(&root, &sp)
        .map_err(|e| err(UiErrorKind::InvalidPath, e.to_string()))?;
    let python = python_of(app);
    if !is_trusted(app, &root, &m.script, th) {
        if confirm == Some(th.to_hex().as_str()) {
            trust(app, &root, &m.script, th)
                .map_err(|e| err(UiErrorKind::Io, format!("cannot store the decision: {e}")))?;
        } else {
            let script_text = std::fs::read_to_string(&script_abs)
                .map_err(|e| err(UiErrorKind::Io, format!("{}: {e}", m.script)))?;
            return Ok(Reply::PlotNeedsConfirm {
                confirm: PlotConfirm {
                    script: m.script,
                    script_text,
                    files: tree
                        .iter()
                        .map(|f| PlotFile {
                            path: f.rel.clone(),
                            hash: f.hash.to_hex()[..12].to_owned(),
                        })
                        .collect(),
                    hash: th.to_hex(),
                    python,
                    not_covered: NOT_COVERED.to_owned(),
                },
            });
        }
    }
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let script_dir = script_abs
        .parent()
        .map_or_else(|| root.clone(), Path::to_path_buf);
    if !yantt_runner::program_exists(&python, &path_var, &script_dir) {
        return Err(err(
            UiErrorKind::Command,
            format!("Python not found: {python} (set [plot] python or venv in config.toml)"),
        ));
    }
    let tmp = tempfile::Builder::new()
        .prefix("yantt-plot-")
        .tempdir()
        .map_err(|e| {
            err(
                UiErrorKind::Io,
                format!("cannot create a temporary folder: {e}"),
            )
        })?;
    let before = stale_hash(&root, &m, &python, th).to_hex();
    let mut argv = vec![
        python.clone(),
        "-I".to_owned(),
        "-B".to_owned(),
        script_abs.display().to_string(),
    ];
    argv.extend(m.args.iter().cloned());
    let mut spec = JobSpec::new("plot", &format!("Plot {}", m.out), argv, script_dir);
    spec.env
        .push(("NOTES_OUT".into(), tmp.path().display().to_string()));
    // A plot never opens a window.
    spec.env.push(("MPLBACKEND".into(), "Agg".into()));
    spec.env_remove = vec!["DISPLAY".into(), "WAYLAND_DISPLAY".into()];
    spec.timeout = Duration::from_secs(lock(&app.config).config.plot.timeout_s.clamp(1, 3600));
    // The confirmed tree is checked again on the worker right before the spawn, so a
    // script changed while the job waited in the queue is not run. (Running a private
    // copy was rejected: relative data-file reads would then resolve in the copy.)
    {
        let (root3, script3) = (root.clone(), m.script.clone());
        spec.pre_spawn = Some(yantt_runner::PreSpawn(std::sync::Arc::new(move || {
            verify_tree(&root3, &script3, th)
        })));
    }
    let emit = app.emitter();
    let weak = app.self_ref.clone();
    let (note, root2, script) = (note.clone(), root.clone(), m.script.clone());
    let id = app
        .runner
        .submit(
            spec,
            Box::new(move |end| {
                let msg = match end {
                    JobEnd::Finished(o) if o.status == Some(0) => {
                        finish_plot(&weak, &root2, tmp.path(), &m, &script, &before)
                            .err()
                            .map(|e| format!("Plot {}: {e}", m.out))
                    }
                    JobEnd::Finished(o) => Some(format!(
                        "Plot {} failed ({}):\n{}",
                        m.out,
                        o.status
                            .map_or("killed or timed out".to_owned(), |s| format!(
                                "exit status {s}"
                            )),
                        first_lines(&o.output, 12)
                    )),
                    JobEnd::Cancelled => Some(format!("Plot {} cancelled", m.out)),
                    JobEnd::StartFailed(e) => Some(format!("Plot {}: {e}", m.out)),
                };
                if let Some(message) = msg {
                    emit(CoreEvent::Toast { message });
                }
                emit(CoreEvent::PlotsChanged { note });
            }),
        )
        .map_err(|e| err(UiErrorKind::Busy, e.to_string()))?;
    Ok(Reply::JobStarted { id })
}

/// Fails unless the script tree still hashes to `want`.
fn verify_tree(root: &Path, script: &str, want: ContentHash) -> Result<(), String> {
    let now = script_tree(root, script).map(|t| tree_hash(&t))?;
    if now == want {
        Ok(())
    } else {
        Err("the script changed after it was confirmed; run the plot again".to_owned())
    }
}

/// Opens `path` read-only without following a final symlink.
fn open_nofollow(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)
}

/// True for PNG or SVG content (leading bytes).
fn is_image_head(head: &[u8]) -> bool {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return true;
    }
    let t = String::from_utf8_lossy(head);
    let t = t.trim_start_matches('\u{feff}').trim_start();
    t.starts_with("<svg") || (t.starts_with("<?xml") && t.contains("<svg"))
}

/// Checks the produced image and moves it into `assets/`, then writes the sidecar.
fn finish_plot(
    app: &std::sync::Weak<AppState>,
    root: &Path,
    tmp: &Path,
    m: &Marker,
    script: &str,
    hash: &str,
) -> Result<(), String> {
    use std::io::Read;
    let produced = tmp.join(&m.out);
    // Open once without following a symlink; every check below uses this handle.
    let mut file = open_nofollow(&produced).map_err(|_| {
        format!(
            "the script did not write {} to $NOTES_OUT, or it is not a plain file",
            m.out
        )
    })?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("the script's output is not a plain file inside $NOTES_OUT".to_owned());
    }
    if meta.len() > MAX_IMAGE {
        return Err("the image is larger than 50 MiB".to_owned());
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_IMAGE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_IMAGE {
        return Err("the image is larger than 50 MiB".to_owned());
    }
    if !is_image_head(&bytes[..bytes.len().min(512)]) {
        return Err("the output is not a PNG or SVG image".to_owned());
    }
    let dir = VaultPath::from_rel("assets").map_err(|e| e.to_string())?;
    let dir_abs = RealFs
        .guard(root, &dir)
        .map_err(|e| format!("assets: {e}"))?;
    RealFs.create_dir_all(&dir_abs).map_err(|e| e.to_string())?;
    let target = out_path(m)?;
    let side = sidecar_path(m)?;
    let target_abs = RealFs.guard(root, &target).map_err(|e| e.to_string())?;
    let side_abs = RealFs.guard(root, &side).map_err(|e| e.to_string())?;
    RealFs
        .write_atomic(&target_abs, &bytes)
        .map_err(|e| e.to_string())?;
    let at = crate::origin::now_ms();
    let json = serde_json::to_vec_pretty(&Sidecar {
        version: 1,
        hash: hash.to_owned(),
        script: script.to_owned(),
        ran_at: at,
    })
    .map_err(|e| e.to_string())?;
    RealFs
        .write_atomic(&side_abs, &json)
        .map_err(|e| e.to_string())?;
    if let Some(app) = app.upgrade() {
        // Provenance: the image was written by a plot run.
        crate::origin::record_origin(
            &app,
            root,
            &[target],
            &ChangeOrigin {
                kind: OriginKind::Local,
                op: Some("plot run".to_owned()),
                client: None,
                at,
            },
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
