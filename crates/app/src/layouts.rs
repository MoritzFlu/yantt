//! Window layouts, saved per vault in `<state dir>/layouts.json`.

use crate::state::EmitFn;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use yantt_core_types::{Cmd, CoreEvent, Reply, UiError, UiErrorKind};
use yantt_vault::fs::{Fs, RealFs};

const VERSION: u32 = 1;
/// Largest accepted serialised layout.
pub const MAX_LAYOUT_BYTES: usize = 1 << 20;
const MAX_NAME_CHARS: usize = 100;

/// Location of the layouts file, next to the state file.
pub fn layouts_file(state_file: &Path) -> PathBuf {
    state_file
        .parent()
        .unwrap_or(Path::new("."))
        .join("layouts.json")
}

#[derive(Debug, Serialize, Deserialize, Default)]
struct VaultLayouts {
    #[serde(default)]
    current: Option<Value>,
    #[serde(default)]
    named: BTreeMap<String, Value>,
}

#[derive(Debug, Serialize, Deserialize)]
struct File {
    version: u32,
    #[serde(default)]
    vaults: BTreeMap<String, VaultLayouts>,
}

/// A layout operation on one vault.
#[derive(Debug)]
pub enum Op {
    Get,
    Save { name: Option<String>, layout: Value },
    Load { name: String },
    Delete { name: String },
}

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

impl Op {
    /// Converts a layout command, validating names and the size cap.
    pub fn from_cmd(cmd: Cmd) -> Result<Op, UiError> {
        let name = |n: String| -> Result<String, UiError> {
            let n = n.trim().to_owned();
            if n.is_empty() || n.chars().count() > MAX_NAME_CHARS {
                return Err(err(
                    UiErrorKind::Internal,
                    format!("layout name must be 1 to {MAX_NAME_CHARS} characters"),
                ));
            }
            Ok(n)
        };
        Ok(match cmd {
            Cmd::GetLayouts => Op::Get,
            Cmd::SaveLayout { name: n, layout } => {
                let size = serde_json::to_vec(&layout).map_or(usize::MAX, |b| b.len());
                if size > MAX_LAYOUT_BYTES {
                    return Err(err(
                        UiErrorKind::Internal,
                        format!("layout is too large ({size} bytes, limit {MAX_LAYOUT_BYTES})"),
                    ));
                }
                Op::Save {
                    name: n.map(name).transpose()?,
                    layout,
                }
            }
            Cmd::LoadLayout { name: n } => Op::Load { name: name(n)? },
            Cmd::DeleteLayout { name: n } => Op::Delete { name: name(n)? },
            _ => return Err(err(UiErrorKind::Internal, "not a layout command")),
        })
    }
}

/// Reads the layouts file. A file that cannot be parsed or has another version
/// is moved aside (once) to `layouts.json.bad-<unix ts>` and announced with a
/// toast, so a later save never overwrites it.
fn read(path: &Path, emit: &EmitFn) -> Result<File, UiError> {
    let fresh = File {
        version: VERSION,
        vaults: BTreeMap::new(),
    };
    let Ok(b) = std::fs::read(path) else {
        return Ok(fresh);
    };
    let why = match serde_json::from_slice::<File>(&b) {
        Ok(f) if f.version == VERSION => return Ok(f),
        Ok(f) => format!("unknown version {}", f.version),
        Err(e) => format!("unreadable ({e})"),
    };
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".bad-{}", crate::journal::now_secs()));
    let bad = PathBuf::from(name);
    std::fs::rename(path, &bad).map_err(|e| {
        err(
            UiErrorKind::Io,
            format!("layouts file is {why} and cannot be moved aside: {e}"),
        )
    })?;
    emit(CoreEvent::Toast {
        message: format!(
            "Layouts file was {why}; kept as {} and started fresh",
            bad.display()
        ),
    });
    Ok(fresh)
}

fn write(path: &Path, f: &File) -> Result<(), UiError> {
    let io = |e: std::io::Error| err(UiErrorKind::Io, format!("cannot write layouts: {e}"));
    if let Some(parent) = path.parent() {
        RealFs.create_dir_all(parent).map_err(io)?;
    }
    let data = serde_json::to_vec_pretty(f)
        .map_err(std::io::Error::other)
        .map_err(io)?;
    RealFs.write_atomic(path, &data).map_err(io)
}

/// Runs `op` for the vault `root` against the layouts file. The caller
/// serialises calls (the file is read, changed and replaced).
pub fn run(path: &Path, root: &Path, op: Op, emit: &EmitFn) -> Result<Reply, UiError> {
    let key = root.display().to_string();
    let mut file = read(path, emit)?;
    let missing = |n: &str| err(UiErrorKind::NotFound, format!("no layout named {n}"));
    match op {
        Op::Get => {
            let v = file.vaults.get(&key);
            Ok(Reply::Layouts {
                current: v.and_then(|v| v.current.clone()),
                names: v
                    .map(|v| v.named.keys().cloned().collect())
                    .unwrap_or_default(),
            })
        }
        Op::Load { name } => file
            .vaults
            .get(&key)
            .and_then(|v| v.named.get(&name))
            .map(|l| Reply::Layout { layout: l.clone() })
            .ok_or_else(|| missing(&name)),
        Op::Save { name, layout } => {
            let v = file.vaults.entry(key).or_default();
            match name {
                Some(n) => drop(v.named.insert(n, layout)),
                None => v.current = Some(layout),
            }
            write(path, &file)?;
            Ok(Reply::Ok)
        }
        Op::Delete { name } => {
            let removed = file
                .vaults
                .get_mut(&key)
                .and_then(|v| v.named.remove(&name))
                .is_some();
            if !removed {
                return Err(missing(&name));
            }
            write(path, &file)?;
            Ok(Reply::Ok)
        }
    }
}
