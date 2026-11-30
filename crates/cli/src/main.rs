//! `yantt`: agent operations on a notes folder, via the running app or directly.

mod render;
mod transport;

use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use transport::{Transport, TransportError};
use yantt_core_types::{ContentHash, Secret, TodoQuery, TodoRef, VaultPath};
use yantt_index::Index;
use yantt_ops::{MetaValue, OpsCtx, OpsError, Request, Response, handle};
use yantt_vault::Vault;
use yantt_vault::fs::RealFs;

const EXIT_NO_MATCH: u8 = 1;
const EXIT_STALE: u8 = 3;
const EXIT_UNAVAILABLE: u8 = 4;
const EXIT_IO: u8 = 5;
const EXIT_INVALID: u8 = 6;
/// A moved task is in both groups.
const EXIT_DUPLICATE: u8 = 7;

#[derive(Parser)]
#[command(
    name = "yantt",
    version,
    about = "Agent operations on a yantt notes folder"
)]
struct Cli {
    /// Notes folder (default: $YANTT_VAULT, else the folder the app opened last).
    #[arg(long, global = true, value_name = "DIR")]
    vault: Option<PathBuf>,
    /// Print the response as JSON.
    #[arg(long, global = true)]
    json: bool,
    /// Maximum search hits.
    #[arg(long, global = true, default_value_t = 20, value_name = "N")]
    limit: usize,
    /// Name shown in the app for changes made by this run (default: $YANTT_CLIENT,
    /// else the name of the parent process).
    #[arg(long = "as", global = true, value_name = "NAME")]
    client: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

/// The name this run gives itself: `--as`, else `$YANTT_CLIENT`, else the name of
/// the parent process (best effort, Linux `/proc`).
fn client_name(cli: &Cli) -> Option<String> {
    let given = cli
        .client
        .clone()
        .or_else(|| std::env::var("YANTT_CLIENT").ok());
    given
        .as_deref()
        .and_then(yantt_ops::wire::clean_client)
        .or_else(parent_name)
}

fn parent_name() -> Option<String> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let ppid: u32 = status
        .lines()
        .find_map(|l| l.strip_prefix("PPid:"))?
        .trim()
        .parse()
        .ok()?;
    let comm = std::fs::read_to_string(format!("/proc/{ppid}/comm")).ok()?;
    yantt_ops::wire::clean_client(&comm)
}

#[derive(Subcommand)]
enum Cmd {
    /// Search notes.
    Search {
        /// Query words (see the query syntax).
        #[arg(required = true)]
        query: Vec<String>,
    },
    /// List the headings of a note.
    Outline {
        #[arg(value_parser = parse_path)]
        path: VaultPath,
    },
    /// Read a note: `path`, `path#heading` or `path:a-b`.
    Get {
        target: String,
        /// Prefix each line with its line number and a tab (for `replace --lines`).
        #[arg(short = 'n', long = "line-numbers")]
        numbers: bool,
    },
    /// Replace a line range or the whole note with stdin.
    Replace {
        #[arg(value_parser = parse_path)]
        path: VaultPath,
        /// Hash the edit is based on.
        #[arg(long, value_parser = parse_hash)]
        expect: ContentHash,
        /// Lines `a-b` (1-based, inclusive) or `a`.
        #[arg(long, value_parser = parse_lines)]
        lines: Option<(u32, u32)>,
    },
    /// Append stdin to the end of a section.
    AppendSection {
        #[arg(value_parser = parse_path)]
        path: VaultPath,
        #[arg(long, value_parser = parse_hash)]
        expect: ContentHash,
        /// Heading text or slug (`## Text` creates it at that level).
        #[arg(long)]
        heading: String,
    },
    /// Set or delete a frontmatter key.
    SetMeta {
        #[arg(value_parser = parse_path)]
        path: VaultPath,
        #[arg(long, value_parser = parse_hash)]
        expect: ContentHash,
        key: String,
        /// One value is a string, several make a list.
        #[arg(conflicts_with = "null")]
        value: Vec<String>,
        /// Delete the key.
        #[arg(long)]
        null: bool,
    },
    /// Rename a note and fix the links to it.
    Move {
        #[arg(value_parser = parse_path)]
        from: VaultPath,
        #[arg(value_parser = parse_path)]
        to: VaultPath,
        #[arg(long, value_parser = parse_hash)]
        expect: Option<ContentHash>,
    },
    /// Notes linking to a note.
    Backlinks {
        #[arg(value_parser = parse_path)]
        path: VaultPath,
    },
    /// Create an inbox note (body from stdin).
    Capture {
        title: String,
        #[arg(long = "type")]
        type_: Option<String>,
        /// Topic; repeatable.
        #[arg(long = "topic")]
        topics: Vec<String>,
    },
    /// Render a template.
    Template {
        name: String,
        #[arg(long)]
        title: Option<String>,
    },
    /// Tasks: groups of Markdown task lists in `todos/` (see docs/agents.md).
    Todo {
        #[command(subcommand)]
        cmd: TodoCmd,
    },
    /// Active note and selection of the app (needs the running app).
    Context,
    /// Recent change events of the vault: your writes, and what the user did to your text
    /// (needs the running app).
    Log {
        /// Only events since then: a span back from now (`30s`, `10m`, `2h`, `1d`) or unix milliseconds.
        #[arg(long, value_name = "WHEN")]
        since: Option<String>,
    },
    /// Git status and operations on the vault's repositories.
    Git {
        #[command(subcommand)]
        cmd: GitCmd,
        /// Repository, relative to the vault (default: the only one).
        #[arg(long, global = true, value_name = "PATH")]
        repo: Option<String>,
    },
    /// Overleaf projects as shared git repositories (needs Overleaf's git integration).
    Overleaf {
        #[command(subcommand)]
        cmd: OverleafCmd,
    },
}

/// A task: `t-xxxxxx` (block id) or `todos/group.md:LINE` (needs `--expect`).
#[derive(Subcommand)]
enum TodoCmd {
    /// Append a task (default group: inbox); no `--expect` needed.
    Add {
        /// Text of the task (one line).
        text: String,
        /// Group id.
        #[arg(long, short)]
        group: Option<String>,
        /// Status name.
        #[arg(long, short = 's')]
        status: Option<String>,
        /// Scheduled date: today, tomorrow, fri, +3d, 12-03, 2026-12-03.
        #[arg(long)]
        scheduled: Option<String>,
        /// Due date (same syntax).
        #[arg(long)]
        due: Option<String>,
        /// Insert before the first task.
        #[arg(long)]
        top: bool,
    },
    /// List tasks: path, line, id, group, status, scheduled, due, file hash, text.
    List {
        /// The Today view: scheduled or due up to today, or in progress.
        #[arg(long)]
        today: bool,
        /// Only this group.
        #[arg(long)]
        group: Vec<String>,
        /// Only this status.
        #[arg(long)]
        status: Vec<String>,
        /// Only tasks that are not done.
        #[arg(long)]
        open: bool,
        /// Include the tasks of ordinary notes.
        #[arg(long)]
        notes: bool,
    },
    /// List groups: id, name, open, done, colour, path.
    Groups,
    /// Set the status of a task.
    Status {
        target: String,
        status: String,
        #[arg(long, value_parser = parse_hash)]
        expect: ContentHash,
    },
    /// Set the first done status (no-op on a done task).
    Done {
        target: String,
        #[arg(long, value_parser = parse_hash)]
        expect: ContentHash,
    },
    /// Schedule a task (`none` clears); with `--due` set the due date instead.
    Schedule {
        target: String,
        /// today, tomorrow, fri, +3d, 12-03, 2026-12-03 or none.
        when: String,
        #[arg(long)]
        due: bool,
        #[arg(long, value_parser = parse_hash)]
        expect: ContentHash,
    },
    /// Replace the text of a task.
    Edit {
        target: String,
        text: String,
        #[arg(long, value_parser = parse_hash)]
        expect: ContentHash,
    },
    /// Delete a task and its continuation lines.
    Rm {
        target: String,
        #[arg(long, value_parser = parse_hash)]
        expect: ContentHash,
    },
    /// Move a task to another group (insert there, then delete here).
    Move {
        target: String,
        /// Target group id.
        group: String,
        #[arg(long, value_parser = parse_hash)]
        expect: ContentHash,
        /// Insert before the first task.
        #[arg(long)]
        top: bool,
    },
    /// Create, rename or delete groups.
    Group {
        #[command(subcommand)]
        cmd: GroupCmd,
    },
}

#[derive(Subcommand)]
enum GroupCmd {
    /// Create a group from its display name.
    Add { name: String },
    /// Rename a group (file, then heading).
    Rename {
        /// Group id.
        group: String,
        /// New display name.
        name: String,
    },
    /// Delete an empty group (not the inbox).
    Rm {
        /// Group id.
        group: String,
    },
}

/// `t-xxxxxx` or `path:line`.
fn parse_target(s: &str) -> Result<TodoRef, Fail> {
    let bad = || {
        Fail(
            format!("bad task {s:?}: use an id like t-k3x7ab or path:line like todos/inbox.md:5"),
            EXIT_INVALID,
        )
    };
    if s.starts_with("t-") && !s.contains(['/', ':']) {
        return Ok(TodoRef {
            id: Some(s.to_owned()),
            ..TodoRef::default()
        });
    }
    let (p, l) = s.rsplit_once(':').ok_or_else(bad)?;
    let line: u32 = l.parse().map_err(|_| bad())?;
    Ok(TodoRef {
        path: Some(parse_path(p).map_err(|_| bad())?),
        line: Some(line),
        ..TodoRef::default()
    })
}

fn todo_request(cmd: &TodoCmd) -> Result<Request, Fail> {
    Ok(match cmd {
        TodoCmd::Add {
            text,
            group,
            status,
            scheduled,
            due,
            top,
        } => Request::TodoAdd {
            text: text.clone(),
            group: group.clone(),
            status: status.clone(),
            scheduled: scheduled.clone(),
            due: due.clone(),
            top: *top,
        },
        TodoCmd::List {
            today,
            group,
            status,
            open,
            notes,
        } => Request::TodoList {
            query: TodoQuery {
                groups: group.clone(),
                statuses: status.clone(),
                today: *today,
                open: *open,
                include_notes: *notes,
                ..TodoQuery::default()
            },
        },
        TodoCmd::Groups => Request::TodoGroups,
        TodoCmd::Status {
            target,
            status,
            expect,
        } => Request::TodoSetStatus {
            target: parse_target(target)?,
            expect: *expect,
            status: status.clone(),
        },
        TodoCmd::Done { target, expect } => Request::TodoDone {
            target: parse_target(target)?,
            expect: *expect,
        },
        TodoCmd::Schedule {
            target,
            when,
            due,
            expect,
        } => Request::TodoSchedule {
            target: parse_target(target)?,
            expect: *expect,
            scheduled: (!due).then(|| when.clone()),
            due: due.then(|| when.clone()),
        },
        TodoCmd::Edit {
            target,
            text,
            expect,
        } => Request::TodoEdit {
            target: parse_target(target)?,
            expect: *expect,
            text: text.clone(),
        },
        TodoCmd::Rm { target, expect } => Request::TodoDelete {
            target: parse_target(target)?,
            expect: *expect,
        },
        TodoCmd::Move {
            target,
            group,
            expect,
            top,
        } => Request::TodoMove {
            target: parse_target(target)?,
            expect: *expect,
            group: group.clone(),
            top: *top,
        },
        TodoCmd::Group { cmd } => match cmd {
            GroupCmd::Add { name } => Request::TodoGroupCreate { name: name.clone() },
            GroupCmd::Rename { group, name } => Request::TodoGroupRename {
                group: group.clone(),
                name: name.clone(),
                expect: None,
            },
            GroupCmd::Rm { group } => Request::TodoGroupDelete {
                group: group.clone(),
            },
        },
    })
}

#[derive(Subcommand)]
enum OverleafCmd {
    /// Clone an Overleaf project into overleaf/<name>. The authentication token
    /// is read from stdin, or asked for without echo on a terminal.
    Add {
        /// https://git.overleaf.com/<project id>
        url: String,
        /// Directory name (default: the project id).
        #[arg(long)]
        name: Option<String>,
    },
    /// Pull, commit all changes of an Overleaf repository and push.
    Push {
        /// Repository, relative to the vault (default: the only Overleaf one).
        root: Option<String>,
        /// Commit message.
        #[arg(short, long)]
        message: String,
    },
}

#[derive(Subcommand)]
enum GitCmd {
    /// Branch, ahead/behind and changed files of every repository.
    Status,
    /// Commit all changes (completes a merge in progress).
    Commit {
        /// Commit message.
        #[arg(short, long)]
        message: String,
    },
    /// Fetch and merge the upstream (fast-forward when possible).
    Pull,
    /// Push the current branch.
    Push,
}

fn parse_path(s: &str) -> Result<VaultPath, String> {
    VaultPath::from_rel(s).map_err(|e| e.to_string())
}

fn parse_hash(s: &str) -> Result<ContentHash, String> {
    ContentHash::from_hex(s).ok_or_else(|| "expected a 64-digit hex hash".to_owned())
}

fn parse_lines(s: &str) -> Result<(u32, u32), String> {
    let bad = || "expected a-b or a (1-based line numbers)".to_owned();
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    let a: u32 = a.parse().map_err(|_| bad())?;
    let b: u32 = b.parse().map_err(|_| bad())?;
    if a == 0 || b < a {
        return Err(bad());
    }
    Ok((a, b))
}

/// A failed run: message for stderr and exit code.
struct Fail(String, u8);

impl From<TransportError> for Fail {
    fn from(e: TransportError) -> Self {
        match e {
            TransportError::Unavailable(m) => Fail(m, EXIT_UNAVAILABLE),
            TransportError::Io(m) => Fail(m, EXIT_IO),
        }
    }
}

impl From<OpsError> for Fail {
    fn from(e: OpsError) -> Self {
        let code = match e {
            OpsError::Stale { .. } => EXIT_STALE,
            OpsError::Io { .. } => EXIT_IO,
            OpsError::Duplicate { .. } => EXIT_DUPLICATE,
            _ => EXIT_INVALID,
        };
        let msg = match &e {
            OpsError::Stale { current } => match current {
                Some(h) => format!("stale: current={h}"),
                None => "stale: current=none".to_owned(),
            },
            other => other.to_string(),
        };
        Fail(msg, code)
    }
}

fn state_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/state")))?;
    Some(base.join("yantt/state.json"))
}

/// The vault of the app's state file (only the `vault` field is read).
fn persisted_vault() -> Option<PathBuf> {
    let v: Value = serde_json::from_slice(&std::fs::read(state_file()?).ok()?).ok()?;
    v.get("vault")?.as_str().map(PathBuf::from)
}

fn vault_dir(cli: &Cli) -> Result<PathBuf, Fail> {
    cli.vault
        .clone()
        .or_else(|| {
            std::env::var_os("YANTT_VAULT")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .or_else(persisted_vault)
        .ok_or_else(|| {
            Fail(
                "no vault: use --vault, set YANTT_VAULT or open one in the app".into(),
                2,
            )
        })
}

fn read_stdin() -> Result<String, Fail> {
    let mut s = String::new();
    std::io::stdin()
        .read_to_string(&mut s)
        .map_err(|e| Fail(format!("stdin: {e}"), EXIT_IO))?;
    Ok(s)
}

/// The Overleaf token: one line from stdin; on a terminal asked without echo.
fn read_token() -> Result<yantt_core_types::Secret, Fail> {
    use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
    let stdin = std::io::stdin();
    let saved = stdin
        .is_terminal()
        .then(|| tcgetattr(&stdin).ok())
        .flatten();
    if let Some(t) = &saved {
        eprint!("Overleaf git authentication token (hidden): ");
        let mut quiet = t.clone();
        quiet.local_modes.remove(LocalModes::ECHO);
        let _ = tcsetattr(&stdin, OptionalActions::Flush, &quiet);
    }
    let mut line = String::new();
    let read = stdin.lock().read_line(&mut line);
    if let Some(t) = &saved {
        let _ = tcsetattr(&stdin, OptionalActions::Flush, t);
        eprintln!();
    }
    read.map_err(|e| Fail(format!("stdin: {e}"), EXIT_IO))?;
    let token = Secret::new(line.trim());
    wipe(line);
    if token.expose().is_empty() {
        return Err(Fail(
            "no token given (read from stdin)".into(),
            EXIT_INVALID,
        ));
    }
    Ok(token)
}

fn wipe(s: String) {
    let mut b = s.into_bytes();
    b.fill(0);
    std::hint::black_box(&b);
}

fn build_request(cli: &Cli) -> Result<Option<Request>, Fail> {
    Ok(Some(match &cli.cmd {
        Cmd::Search { query } => Request::Search {
            query: query.join(" "),
            limit: Some(cli.limit),
        },
        Cmd::Outline { path } => Request::Outline { path: path.clone() },
        Cmd::Get { target, .. } => Request::Get {
            target: target.clone(),
        },
        Cmd::Replace {
            path,
            expect,
            lines,
        } => Request::Replace {
            path: path.clone(),
            expect: *expect,
            from_line: lines.map(|l| l.0),
            to_line: lines.map(|l| l.1),
            text: read_stdin()?,
        },
        Cmd::AppendSection {
            path,
            expect,
            heading,
        } => Request::AppendSection {
            path: path.clone(),
            expect: *expect,
            heading: heading.clone(),
            text: read_stdin()?,
        },
        Cmd::SetMeta {
            path,
            expect,
            key,
            value,
            null,
        } => {
            let value = match (value.as_slice(), null) {
                (_, true) => None,
                ([], false) => {
                    return Err(Fail("set-meta needs a value or --null".into(), 2));
                }
                ([one], false) => Some(MetaValue::Str(one.clone())),
                (many, false) => Some(MetaValue::List(many.to_vec())),
            };
            Request::SetMeta {
                path: path.clone(),
                expect: *expect,
                key: key.clone(),
                value,
            }
        }
        Cmd::Move { from, to, expect } => Request::Move {
            from: from.clone(),
            to: to.clone(),
            expect: *expect,
        },
        Cmd::Backlinks { path } => Request::Backlinks { path: path.clone() },
        Cmd::Capture {
            title,
            type_,
            topics,
        } => {
            let body = if std::io::stdin().is_terminal() {
                None
            } else {
                Some(read_stdin()?).filter(|b| !b.trim().is_empty())
            };
            Request::Capture {
                title: title.clone(),
                type_: type_.clone(),
                topics: (!topics.is_empty()).then(|| topics.clone()),
                body,
            }
        }
        Cmd::Template { name, title } => Request::Template {
            name: name.clone(),
            title: title.clone(),
        },
        Cmd::Context | Cmd::Log { .. } => return Ok(None),
        Cmd::Todo { cmd } => todo_request(cmd)?,
        Cmd::Overleaf { cmd } => match cmd {
            OverleafCmd::Add { url, name } => Request::OverleafAdd {
                url: url.clone(),
                name: name.clone(),
                token: read_token()?,
            },
            OverleafCmd::Push { root, message } => Request::OverleafPush {
                repo: root.clone(),
                message: message.clone(),
            },
        },
        Cmd::Git { cmd, repo } => match cmd {
            GitCmd::Status => Request::GitStatus,
            GitCmd::Commit { message } => Request::GitCommit {
                repo: repo.clone(),
                message: message.clone(),
            },
            GitCmd::Pull => Request::GitPull { repo: repo.clone() },
            GitCmd::Push => Request::GitPush { repo: repo.clone() },
        },
    }))
}

/// `YANTT_TODAY=YYYY-MM-DD` fixes the local date of direct runs (a testing hook; a
/// run through the app uses the app's clock).
fn fixed_today() -> Option<yantt_ops::Civil> {
    let v = std::env::var("YANTT_TODAY").ok()?;
    let d = yantt_core_types::CivilDate::parse_iso(v.trim())?;
    Some(yantt_ops::Civil::from_epoch(
        d.to_days() * 86_400 + 12 * 3600,
    ))
}

/// `--since` as unix milliseconds (0: everything).
fn since_ms(s: Option<&str>) -> Result<u64, Fail> {
    let Some(s) = s else { return Ok(0) };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    parse_span(s, now).ok_or_else(|| {
        Fail(
            format!("bad --since {s:?}: use a span like 10m, 2h, 1d or unix milliseconds"),
            2,
        )
    })
}

fn parse_span(s: &str, now: u64) -> Option<u64> {
    let s = s.trim();
    if let Ok(n) = s.parse::<u64>() {
        return Some(n);
    }
    let (num, unit) = s.split_at(s.len().checked_sub(1)?);
    let n: u64 = num.parse().ok()?;
    let ms: u64 = match unit {
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };
    Some(now.saturating_sub(n.saturating_mul(ms)))
}

fn run(cli: &Cli) -> Result<ExitCode, Fail> {
    let root = vault_dir(cli)?
        .canonicalize()
        .map_err(|e| Fail(format!("vault: {e}"), EXIT_IO))?;
    let req = build_request(cli)?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let mut transport = transport::connect(&root, runtime.as_deref(), client_name(cli))?;

    let (resp, raw): (Option<Response>, Value) = match (&mut transport, req) {
        (Transport::Direct(_), None) => {
            let what = if matches!(cli.cmd, Cmd::Log { .. }) {
                "log"
            } else {
                "context"
            };
            return Err(Fail(
                format!("{what} needs the running app"),
                EXIT_UNAVAILABLE,
            ));
        }
        (Transport::Direct(_), Some(req)) if req.is_git() => {
            // No index needed: do not build one.
            let r = yantt_ops::git::direct(&root, req)?;
            let raw = serde_json::to_value(&r).expect("response serialises");
            (Some(r), raw)
        }
        (Transport::Direct(_), Some(req)) => {
            let vault = Vault::new(root.clone(), RealFs);
            let index = Index::build(root, Arc::new(RealFs));
            let mut ctx = OpsCtx::new(&vault, &index);
            if let Some(c) = fixed_today() {
                ctx = ctx.with_clock(move || c);
            }
            let r = handle(&ctx, req)?;
            let raw = serde_json::to_value(&r).expect("response serialises");
            (Some(r), raw)
        }
        (Transport::Socket(c), req) => {
            let wire = match &req {
                Some(r) => serde_json::to_value(r).expect("request serialises"),
                None => match &cli.cmd {
                    Cmd::Log { since } => {
                        json!({ "op": "log", "since": since_ms(since.as_deref())? })
                    }
                    _ => json!({ "op": "context" }),
                },
            };
            let raw = c.call(&wire)??;
            if matches!(cli.cmd, Cmd::Log { .. }) && !cli.json {
                let mut out = std::io::stdout().lock();
                let events = raw
                    .get("events")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for e in &events {
                    let f = |k: &str| {
                        e.get(k)
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .replace(['\t', '\n'], " ")
                    };
                    let _ = writeln!(
                        out,
                        "{}\t{}\t{}\t{}\t{}",
                        e.get("at").and_then(Value::as_u64).unwrap_or(0),
                        f("origin"),
                        f("path"),
                        f("kind"),
                        f("detail")
                    );
                }
                return Ok(ExitCode::from(if events.is_empty() {
                    EXIT_NO_MATCH
                } else {
                    0
                }));
            }
            let resp = req.and_then(|_| serde_json::from_value::<Response>(raw.clone()).ok());
            (resp, raw)
        }
    };

    let mut out = std::io::stdout().lock();
    let mut code = 0;
    if cli.json {
        let _ = writeln!(out, "{raw}");
        if let Some(Response::Search { hits, .. }) = &resp {
            if hits.is_empty() {
                code = EXIT_NO_MATCH;
            }
        } else if let Some(Response::Backlinks { backlinks }) = &resp
            && backlinks.is_empty()
        {
            code = EXIT_NO_MATCH;
        } else if let Some(Response::TodoItems { items, .. }) = &resp
            && items.is_empty()
        {
            code = EXIT_NO_MATCH;
        }
    } else if let Some(r) = &resp {
        let (text, empty) = render::render(r, matches!(cli.cmd, Cmd::Get { numbers: true, .. }));
        let _ = out.write_all(text.as_bytes());
        if empty {
            code = EXIT_NO_MATCH;
        }
    } else {
        let _ = writeln!(out, "{raw}");
    }
    if let Some(Response::Search { partial: true, .. }) = resp {
        eprintln!("partial: search hit its time cap, results are incomplete");
    }
    Ok(ExitCode::from(code))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(c) => c,
        Err(Fail(msg, code)) => {
            eprintln!("{msg}");
            ExitCode::from(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_span;

    #[test]
    fn since_parses_spans_and_numbers() {
        assert_eq!(parse_span("10m", 1_000_000), Some(400_000));
        assert_eq!(parse_span("90s", 100_000), Some(10_000));
        assert_eq!(parse_span("1234", 5), Some(1234));
        assert_eq!(parse_span("5x", 5), None);
        assert_eq!(parse_span("", 5), None);
    }
}
