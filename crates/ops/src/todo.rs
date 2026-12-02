//! Task operations: one Markdown file per group, tasks are top-level list items with
//! inline `[key:: value]` fields and an optional block id (`^t-xxxxxx`).
//!
//! ```markdown
//! ---
//! type: todos
//! ---
//! # Paper: TSN scheduling
//!
//! - [ ] Re-run gPTP experiment [status:: in-progress] [scheduled:: 2026-11-29] ^t-k3x7ab
//! - [ ] Ask Max about testbed access [due:: 2026-12-03]
//!   Details on an indented continuation line move with the task.
//! - [x] Order switches [done:: 2026-11-27]
//! ```
//!
//! Every write is a one-line (or one-block) edit under compare-and-swap on the file
//! hash; lines that are not edited stay byte for byte. A task is addressed by block
//! id, or by line while the file still has the expected hash. The block id is added
//! on the first edit. Moving between groups inserts into the target (with the id)
//! and then deletes from the source: a failure leaves a duplicate, never a loss.
//!
//! Where the metadata of the task folder is not `full` (see [`crate::policy`]), no
//! block id is added and `done::` is neither set nor removed; a move then finds the
//! task by its text and fields, and refuses when another task has the same. Where it
//! is `off`, an edit that would change the inline fields is refused.

use crate::doc::{Loaded, normalize_eol};
use crate::edit::load_expect;
use crate::error::OpsError;
use crate::policy::{keys, off_error};
use crate::{Metadata, OpsCtx, Request, Response, Writes};
use std::sync::atomic::{AtomicU64, Ordering};
use yantt_core_types::{
    CivilDate, ContentHash, TodoCategory, TodoRef, TodoRemoved, TodoSettings, TodoStatus,
    TodoWrite, VaultPath, is_slug, parse_when, slugify,
};
use yantt_index::extract::{Task, TaskLine, identity};
use yantt_index::todo as view;
use yantt_vault::fs::Fs;

/// Attempts of an append or an insert that lost a race.
const RETRIES: usize = 3;

pub(crate) fn handle<F: Fs>(ctx: &OpsCtx<'_, F>, req: Request) -> Result<Response, OpsError> {
    let s = settings(ctx);
    let wrote = |w: Result<TodoWrite, OpsError>| w.map(|write| Response::TodoWritten { write });
    match req {
        Request::TodoList { query } => {
            let today = today(ctx);
            let items = view::query(&ctx.index.snapshot(), &s, &query, today);
            Ok(Response::TodoItems {
                items,
                today: today.to_string(),
            })
        }
        Request::TodoGroups => Ok(Response::TodoGroups {
            groups: view::groups(&ctx.index.snapshot(), &s),
            settings: s,
            today: today(ctx).to_string(),
        }),
        Request::TodoParseDate { input } => {
            let today = today(ctx);
            Ok(Response::TodoDate {
                date: parse_when(&input, today).ok().map(|d| d.to_string()),
                today: today.to_string(),
            })
        }
        Request::TodoAdd {
            text,
            group,
            status,
            scheduled,
            due,
            top,
        } => wrote(add(
            ctx,
            &s,
            &text,
            group.as_deref(),
            status.as_deref(),
            scheduled.as_deref(),
            due.as_deref(),
            top,
        )),
        Request::TodoSetStatus {
            target,
            expect,
            status,
        } => {
            let st = status_named(&s, &status)?.clone();
            let today = today(ctx);
            wrote(edit_task(ctx, &s, &target, expect, |tl, level| {
                Ok(apply_status(tl, &s, &st, today, level))
            }))
        }
        Request::TodoDone { target, expect } => {
            let st = s.default_status(true).clone();
            let today = today(ctx);
            wrote(edit_task(ctx, &s, &target, expect, |tl, level| {
                Ok(apply_status(tl, &s, &st, today, level))
            }))
        }
        Request::TodoSchedule {
            target,
            expect,
            scheduled,
            due,
        } => {
            let today = today(ctx);
            let sched = scheduled
                .as_deref()
                .map(|v| date_arg(v, today))
                .transpose()?;
            let due = due.as_deref().map(|v| date_arg(v, today)).transpose()?;
            if sched.is_none() && due.is_none() {
                return Err(OpsError::invalid("give scheduled and/or due"));
            }
            wrote(edit_task(ctx, &s, &target, expect, |tl, _| {
                let mut changed = false;
                for (key, v) in [(keys::SCHEDULED, sched), (keys::DUE, due)] {
                    let Some(v) = v else { continue };
                    let new = v.map(|d| d.to_string());
                    if tl.field(key) != new.as_deref() {
                        tl.set_field(key, new.as_deref());
                        changed = true;
                    }
                }
                Ok(changed)
            }))
        }
        Request::TodoEdit {
            target,
            expect,
            text,
        } => {
            let text = one_line(&text, "text")?;
            wrote(edit_task(ctx, &s, &target, expect, |tl, _| {
                let changed = tl.text != text;
                tl.text = text;
                Ok(changed)
            }))
        }
        Request::TodoDelete { target, expect } => wrote(delete(ctx, &s, &target, expect)),
        Request::CreateNotesConfig => wrote(create_config(ctx)),
        Request::TodoInsertAt {
            path,
            expect,
            line,
            block,
            after_id,
        } => wrote(insert_at(
            ctx,
            &s,
            &path,
            expect,
            line,
            &block,
            after_id.as_deref(),
        )),
        Request::TodoMove {
            target,
            expect,
            group,
            top,
        } => wrote(move_task(ctx, &s, &target, expect, &group, top)),
        Request::TodoGroupCreate { name } => wrote(group_create(ctx, &s, &name)),
        Request::TodoGroupRename {
            group,
            name,
            expect,
        } => wrote(group_rename(ctx, &s, &group, &name, expect)),
        Request::TodoGroupDelete { group } => wrote(group_delete(ctx, &s, &group)),
        _ => Err(OpsError::invalid("not a task operation")),
    }
}

// ------------------------------------------------------------------ small helpers

fn settings<F: Fs>(ctx: &OpsCtx<'_, F>) -> TodoSettings {
    match yantt_config::notes::load(ctx.vault.root()) {
        Ok(f) => f.todo,
        Err(e) => {
            let mut d = TodoSettings::default();
            d.warnings
                .push(format!(".notes.toml: {e}; using the default task settings"));
            d
        }
    }
}

fn today<F: Fs>(ctx: &OpsCtx<'_, F>) -> CivilDate {
    let c = (ctx.now)();
    CivilDate::new(c.year, c.month, c.day).unwrap_or_else(|| CivilDate::from_days(0))
}

/// `none`, `clear`, `-` and the empty string clear a date.
fn date_arg(v: &str, today: CivilDate) -> Result<Option<CivilDate>, OpsError> {
    if matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "" | "none" | "clear" | "-"
    ) {
        return Ok(None);
    }
    parse_when(v, today).map(Some).map_err(OpsError::invalid)
}

fn one_line(text: &str, what: &str) -> Result<String, OpsError> {
    let t = text.trim();
    if t.is_empty() || t.contains(['\n', '\r']) {
        return Err(OpsError::invalid(format!(
            "{what} must be one non-empty line"
        )));
    }
    Ok(t.to_owned())
}

fn status_named<'a>(s: &'a TodoSettings, name: &str) -> Result<&'a TodoStatus, OpsError> {
    s.status(name).ok_or_else(|| {
        let known: Vec<&str> = s.statuses.iter().map(|x| x.name.as_str()).collect();
        OpsError::invalid(format!(
            "unknown status {name:?} (known: {})",
            known.join(", ")
        ))
    })
}

fn group_path(s: &TodoSettings, id: &str) -> Result<VaultPath, OpsError> {
    if !is_slug(id) {
        return Err(OpsError::invalid(format!(
            "bad group id {id:?} (use [a-z0-9-]+)"
        )));
    }
    Ok(VaultPath::from_rel(&format!("{}/{id}.md", s.dir))?)
}

fn check_group_file(s: &TodoSettings, p: &VaultPath) -> Result<(), OpsError> {
    let ok = p.parent().is_some_and(|d| d.as_str() == s.dir) && p.as_str().ends_with(".md");
    if ok {
        Ok(())
    } else {
        Err(OpsError::invalid(format!(
            "{} is not a task file (tasks live in {}/)",
            p.as_str(),
            s.dir
        )))
    }
}

fn written(
    path: &VaultPath,
    hash: ContentHash,
    line: u32,
    id: Option<String>,
    changed: bool,
) -> TodoWrite {
    TodoWrite {
        path: path.clone(),
        hash,
        line,
        id,
        changed,
        written: if changed { vec![path.clone()] } else { vec![] },
        removed: vec![],
        removed_block: None,
    }
}

fn new_id(seed: &str, taken: &dyn Fn(&str) -> bool) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    loop {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let h = ContentHash::of(format!("{seed}|{nanos}|{n}|{}", std::process::id()).as_bytes());
        let hex = h.to_hex();
        let mut bits = u32::from_str_radix(&hex[..8], 16).unwrap_or(0);
        let mut id = String::from(keys::TASK_ID_PREFIX);
        for _ in 0..6 {
            id.push(char::from(ALPHABET[(bits & 31) as usize]));
            bits >>= 5;
        }
        if !taken(&id) {
            return id;
        }
    }
}

fn ids_of(n: &Loaded) -> Vec<&str> {
    n.facts
        .tasks
        .iter()
        .filter_map(|t| t.id.as_deref())
        .collect()
}

fn key_of(t: &Task) -> ContentHash {
    ContentHash::of(identity(&t.text, &t.fields).as_bytes())
}

// ------------------------------------------------------------------ line model

/// Byte offsets of 1-based line `k`: start, end of the content, start of the next line.
fn bounds(n: &Loaded, k: u32) -> (usize, usize, usize) {
    let a = n.line_start(k);
    let next = n.line_start(k + 1);
    let content = n.text()[a..next].trim_end_matches(['\n', '\r']);
    (a, a + content.len(), next)
}

fn line_text(n: &Loaded, k: u32) -> &str {
    let (a, ce, _) = bounds(n, k);
    &n.text()[a..ce]
}

/// Last line of the task starting at `line`: the indented lines below it.
fn block_end(n: &Loaded, line: u32) -> u32 {
    let mut e = line;
    while e < n.line_count() {
        let l = line_text(n, e + 1);
        if l.trim().is_empty()
            || !l.starts_with([' ', '\t'])
            || TaskLine::parse(l).is_some_and(|t| t.indent < 2)
        {
            break;
        }
        e += 1;
    }
    e
}

/// The block's lines, each without its line terminator.
fn block_lines(n: &Loaded, line: u32, end: u32) -> Vec<String> {
    (line..=end).map(|k| line_text(n, k).to_owned()).collect()
}

enum Find {
    /// By the line if given (the file has the expected hash), else by key.
    Exact,
    /// The file changed: by key only.
    Relocate,
}

fn locate(n: &Loaded, r: &TodoRef, how: &Find) -> Result<u32, OpsError> {
    let tops: Vec<&Task> = n.facts.tasks.iter().filter(|t| t.top_level()).collect();
    if let Some(id) = &r.id {
        let hits: Vec<&&Task> = tops
            .iter()
            .filter(|t| t.id.as_deref() == Some(id))
            .collect();
        return match hits.as_slice() {
            [one] => Ok(one.line),
            [] => Err(OpsError::not_found(format!("no task with id {id}"))),
            _ => Err(OpsError::Conflict {
                msg: format!("id {id} is used by {} tasks in this file", hits.len()),
            }),
        };
    }
    if let (Find::Exact, Some(line)) = (how, r.line) {
        let t = tops
            .iter()
            .find(|t| t.line == line)
            .ok_or_else(|| OpsError::not_found(format!("no task at line {line}")))?;
        if r.key.is_some_and(|k| key_of(t) != k) {
            return Err(OpsError::Stale {
                current: Some(n.hash),
            });
        }
        return Ok(line);
    }
    let key = r
        .key
        .ok_or_else(|| OpsError::invalid("address a task by id, or by line (and key)"))?;
    let hits: Vec<&&Task> = tops.iter().filter(|t| key_of(t) == key).collect();
    match hits.as_slice() {
        [one] => Ok(one.line),
        [] => Err(OpsError::not_found("the task is gone from the file")),
        _ => Err(OpsError::Conflict {
            msg: format!(
                "{} tasks have the same text and fields; use the line or add an id",
                hits.len()
            ),
        }),
    }
}

fn resolve_path<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    s: &TodoSettings,
    r: &TodoRef,
) -> Result<VaultPath, OpsError> {
    let p = match (&r.path, &r.id) {
        (Some(p), _) => p.clone(),
        (None, Some(id)) => {
            let mut hits = view::find_id(&ctx.index.snapshot(), s, id);
            match hits.len() {
                1 => hits.remove(0),
                0 => return Err(OpsError::not_found(format!("no task with id {id}"))),
                _ => {
                    return Err(OpsError::Conflict {
                        msg: format!("id {id} is in several files; give the path"),
                    });
                }
            }
        }
        (None, None) => return Err(OpsError::invalid("address a task by path or id")),
    };
    check_group_file(s, &p)?;
    Ok(p)
}

fn write_text<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    path: &VaultPath,
    n: &Loaded,
    new_text: &str,
) -> Result<ContentHash, OpsError> {
    let mut w = Writes::default();
    let r = w.write(ctx, path, Some(n.hash), &n.bytes_for(new_text));
    w.settle(ctx);
    r
}

/// Removes lines `line..=end`. A block that ends the file without a terminator takes
/// the terminator of the line before it along.
fn without_block(n: &Loaded, line: u32, end: u32) -> String {
    let t = n.text();
    let (mut a, b) = (n.line_start(line), n.line_start(end + 1));
    if b == t.len() && !t[a..b].ends_with('\n') && a > 0 {
        a -= if t[..a].ends_with("\r\n") { 2 } else { 1 };
    }
    format!("{}{}", &t[..a], &t[b..])
}

/// Inserts `lines` (no terminators) at the end of the file, or before the first
/// top-level task. Returns the new text and the line of the first inserted line.
fn with_block(n: &Loaded, lines: &[String], top: bool) -> (String, u32) {
    let eol = n.eol();
    let t = n.text();
    let mut ins = normalize_eol(&lines.join("\n"), eol);
    ins.push_str(eol);
    let first = top
        .then(|| n.facts.tasks.iter().find(|x| x.top_level()).map(|x| x.line))
        .flatten();
    if let Some(l) = first {
        let at = n.line_start(l);
        return (format!("{}{ins}{}", &t[..at], &t[at..]), l);
    }
    let mut out = t.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    let line = u32::try_from(out.matches('\n').count()).unwrap_or(u32::MAX - 1) + 1;
    out.push_str(&ins);
    (out, line)
}

/// A new group file; the frontmatter only where metadata is full.
fn new_group_text(name: &str, level: Metadata) -> String {
    if level == Metadata::Full {
        format!("---\ntype: todos\n---\n# {name}\n\n")
    } else {
        format!("# {name}\n\n")
    }
}

// ------------------------------------------------------------------ status logic

/// Sets `st` on the line. The `[x]` mark follows the category; the `status` field is
/// written only when it differs from the default of that mark; `done::` is set on
/// entering a done status and removed on leaving it, both only where metadata is
/// full. `false` if nothing changes.
fn apply_status(
    tl: &mut TaskLine,
    s: &TodoSettings,
    st: &TodoStatus,
    today: CivilDate,
    level: Metadata,
) -> bool {
    let (cur, cur_cat) = view::status_of(s, tl.done, tl.field(keys::STATUS));
    if cur == st.name {
        return false;
    }
    tl.done = st.category == TodoCategory::Done;
    let default = s.default_status(tl.done);
    tl.set_field(
        keys::STATUS,
        (st.name != default.name).then_some(st.name.as_str()),
    );
    if level != Metadata::Full {
        return true;
    }
    if tl.done {
        if cur_cat != TodoCategory::Done || tl.field(keys::DONE).is_none() {
            tl.set_field(keys::DONE, Some(&today.to_string()));
        }
    } else {
        tl.set_field(keys::DONE, None);
    }
    true
}

// ------------------------------------------------------------------ task operations

#[allow(clippy::too_many_arguments)]
fn add<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    s: &TodoSettings,
    text: &str,
    group: Option<&str>,
    status: Option<&str>,
    scheduled: Option<&str>,
    due: Option<&str>,
    top: bool,
) -> Result<TodoWrite, OpsError> {
    let text = one_line(text, "text")?;
    let group = group.unwrap_or(&s.default_group);
    let path = group_path(s, group)?;
    let level = ctx.metadata(&path);
    let today = today(ctx);
    let mut tl = TaskLine::parse("- [ ] x").expect("literal task line");
    tl.text = text;
    if let Some(name) = status {
        let st = status_named(s, name)?;
        apply_status(&mut tl, s, st, today, level);
    }
    for (key, v) in [(keys::SCHEDULED, scheduled), (keys::DUE, due)] {
        if let Some(d) = v.map(|v| date_arg(v, today)).transpose()?.flatten() {
            tl.set_field(key, Some(&d.to_string()));
        }
    }
    if level == Metadata::Off && !tl.fields.is_empty() {
        return Err(off_error(&path, "an inline task field"));
    }
    let line = tl.render();
    let mut last = OpsError::Stale { current: None };
    for _ in 0..RETRIES {
        match append_once(ctx, s, &path, group, &line, top) {
            Err(e @ OpsError::Stale { .. }) => last = e,
            other => return other,
        }
    }
    Err(last)
}

fn append_once<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    s: &TodoSettings,
    path: &VaultPath,
    group: &str,
    line: &str,
    top: bool,
) -> Result<TodoWrite, OpsError> {
    let lines = [line.to_owned()];
    let mut w = Writes::default();
    let result = match ctx.load(path) {
        Ok(n) => {
            let (text, at) = with_block(&n, &lines, top);
            w.write(ctx, path, Some(n.hash), &n.bytes_for(&text))
                .map(|h| (h, at))
        }
        Err(OpsError::NotFound { .. }) if group == s.default_group => {
            // The default group is the place for tasks without a home (D102).
            let mut name = if group == "inbox" {
                "unsorted".to_owned()
            } else {
                group.to_owned()
            };
            if let Some(c) = name.get_mut(..1) {
                c.make_ascii_uppercase();
            }
            let mut text = new_group_text(&name, ctx.metadata(path));
            let at = u32::try_from(text.matches('\n').count()).unwrap_or(0) + 1;
            text.push_str(line);
            text.push('\n');
            w.write(ctx, path, None, text.as_bytes()).map(|h| (h, at))
        }
        Err(OpsError::NotFound { .. }) => Err(OpsError::not_found(format!(
            "no group {group:?} (create it first)"
        ))),
        Err(e) => Err(e),
    };
    w.settle(ctx);
    let (hash, at) = result?;
    Ok(written(path, hash, at, None, true))
}

fn edit_task<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    s: &TodoSettings,
    r: &TodoRef,
    expect: ContentHash,
    f: impl FnOnce(&mut TaskLine, Metadata) -> Result<bool, OpsError>,
) -> Result<TodoWrite, OpsError> {
    let path = resolve_path(ctx, s, r)?;
    let level = ctx.metadata(&path);
    let n = load_expect(ctx, &path, expect)?;
    let line = locate(&n, r, &Find::Exact)?;
    let (a, ce, _) = bounds(&n, line);
    let orig = &n.text()[a..ce];
    let mut tl = TaskLine::parse(orig)
        .ok_or_else(|| OpsError::invalid(format!("line {line} is not a task")))?;
    let orig_fields = tl.fields.clone();
    if !f(&mut tl, level)? {
        return Ok(written(&path, n.hash, line, tl.id, false));
    }
    if level == Metadata::Off && tl.fields != orig_fields {
        return Err(off_error(&path, "an inline task field"));
    }
    if tl.id.is_none() && level == Metadata::Full {
        let taken = ids_of(&n);
        tl.id = Some(new_id(&format!("{}:{line}", path.as_str()), &|c| {
            taken.contains(&c)
        }));
    }
    let new_text = format!("{}{}{}", &n.text()[..a], tl.render(), &n.text()[ce..]);
    let hash = write_text(ctx, &path, &n, &new_text)?;
    Ok(written(&path, hash, line, tl.id, true))
}

fn delete<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    s: &TodoSettings,
    r: &TodoRef,
    expect: ContentHash,
) -> Result<TodoWrite, OpsError> {
    let path = resolve_path(ctx, s, r)?;
    let n = load_expect(ctx, &path, expect)?;
    let line = locate(&n, r, &Find::Exact)?;
    let id = n
        .facts
        .tasks
        .iter()
        .find(|t| t.line == line)
        .and_then(|t| t.id.clone());
    let end = block_end(&n, line);
    let removed = TodoRemoved {
        line,
        block: block_lines(&n, line, end),
        after_id: n
            .facts
            .tasks
            .iter()
            .rev()
            .find(|t| t.top_level() && t.line < line)
            .and_then(|t| t.id.clone()),
    };
    let new_text = without_block(&n, line, end);
    let hash = write_text(ctx, &path, &n, &new_text)?;
    let mut w = written(&path, hash, 0, id, true);
    w.removed_block = Some(removed);
    Ok(w)
}

/// Creates `.notes.toml` (the settings file) with the commented defaults. A create under
/// compare-and-swap: a file that exists, however it got there, is never touched.
fn create_config<F: Fs>(ctx: &OpsCtx<'_, F>) -> Result<TodoWrite, OpsError> {
    let path = VaultPath::from_rel(yantt_config::notes::NOTES_FILE)
        .map_err(|e| OpsError::invalid(e.to_string()))?;
    let mut w = Writes::default();
    let r = w.write(
        ctx,
        &path,
        None,
        yantt_config::notes::DEFAULT_FILE.as_bytes(),
    );
    w.settle(ctx);
    match r {
        Ok(hash) => Ok(written(&path, hash, 0, None, true)),
        Err(OpsError::Stale { .. }) => Err(OpsError::Conflict {
            msg: format!("{} exists", path.as_str()),
        }),
        Err(e) => Err(e),
    }
}

/// The undo of a delete: puts `block` back before `line` if the file is as the delete
/// left it. If it changed, after the task `after_id` (below its continuation lines), or at
/// the end of the file; the returned line tells where it went.
fn insert_at<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    s: &TodoSettings,
    path: &VaultPath,
    expect: ContentHash,
    line: u32,
    block: &[String],
    after_id: Option<&str>,
) -> Result<TodoWrite, OpsError> {
    check_group_file(s, path)?;
    if block.is_empty() || block.iter().any(|l| l.contains(['\n', '\r'])) {
        return Err(OpsError::invalid("the block must be non-empty lines"));
    }
    for _ in 0..RETRIES {
        let n = ctx.load(path)?;
        let exact = n.hash == expect && line >= 1 && line <= n.line_count();
        let at = if exact {
            Some(line)
        } else {
            after_id
                .and_then(|id| {
                    n.facts
                        .tasks
                        .iter()
                        .find(|t| t.top_level() && t.id.as_deref() == Some(id))
                })
                .map(|t| block_end(&n, t.line) + 1)
                .filter(|&k| k <= n.line_count())
        };
        let (text, placed) = match at {
            Some(k) => {
                let eol = n.eol();
                let mut ins = normalize_eol(&block.join("\n"), eol);
                ins.push_str(eol);
                let a = n.line_start(k);
                (format!("{}{ins}{}", &n.text()[..a], &n.text()[a..]), k)
            }
            None => with_block(&n, block, false),
        };
        match write_text(ctx, path, &n, &text) {
            Ok(hash) => {
                let id = TaskLine::parse(&block[0]).and_then(|t| t.id);
                return Ok(written(path, hash, placed, id, true));
            }
            Err(OpsError::Stale { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Err(OpsError::Stale { current: None })
}

fn move_task<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    s: &TodoSettings,
    r: &TodoRef,
    expect: ContentHash,
    group: &str,
    top: bool,
) -> Result<TodoWrite, OpsError> {
    let to_path = group_path(s, group)?;
    let from_path = resolve_path(ctx, s, r)?;
    if from_path == to_path {
        return Err(OpsError::invalid(format!("the task is already in {group}")));
    }
    let mut src = load_expect(ctx, &from_path, expect)?;
    let line = locate(&src, r, &Find::Exact)?;
    let end = block_end(&src, line);
    let mut head = TaskLine::parse(line_text(&src, line))
        .ok_or_else(|| OpsError::invalid(format!("line {line} is not a task")))?;
    // The target must exist before anything is written.
    let tgt0 = ctx.load(&to_path).map_err(|e| match e {
        OpsError::NotFound { .. } => OpsError::not_found(format!("no group {group:?}")),
        e => e,
    })?;
    // Ids are added only where both groups have full metadata; else the task is
    // found by its text and fields, which must then be unique on both sides.
    let use_ids =
        ctx.metadata(&from_path) == Metadata::Full && ctx.metadata(&to_path) == Metadata::Full;
    if head.id.is_none() && !use_ids {
        let key = ContentHash::of(identity(&head.text, &head.fields).as_bytes());
        let same = |n: &Loaded| {
            n.facts
                .tasks
                .iter()
                .filter(|t| t.top_level() && key_of(t) == key)
                .count()
        };
        if same(&src) > 1 {
            return Err(OpsError::Conflict {
                msg: "another task in this group has the same text and fields".into(),
            });
        }
        if same(&tgt0) > 0 {
            return Err(OpsError::Conflict {
                msg: format!("{group} already has a task with the same text and fields"),
            });
        }
    }
    // 0. A task without an id gets one in the source first (CAS), so that every later
    // step, and a retry after a crash, finds the task by id on both sides.
    if head.id.is_none() && use_ids {
        let (a, b) = (ids_of(&src), ids_of(&tgt0));
        let id = new_id(&format!("{}:{line}", from_path.as_str()), &|c| {
            a.contains(&c) || b.contains(&c)
        });
        let mut with_id = head.clone();
        with_id.id = Some(id);
        let (ls, ce, _) = bounds(&src, line);
        let text = format!(
            "{}{}{}",
            &src.text()[..ls],
            with_id.render(),
            &src.text()[ce..]
        );
        write_text(ctx, &from_path, &src, &text)?;
        if let Some(h) = ctx.todo_hook {
            h("move: id written");
        }
        src = ctx.load(&from_path)?;
        head = with_id;
    }
    let orig_head = head.clone();
    let orig_rest: Vec<String> = block_lines(&src, line, end).split_off(1);
    let id = head.id.clone();
    let mut lines = vec![head.render()];
    lines.extend(orig_rest.iter().cloned());

    // 1. Insert into the target (a second run finds the id there and skips this).
    let mut inserted = None;
    for _ in 0..RETRIES {
        let t = ctx.load(&to_path)?;
        if let Some(x) = t.facts.tasks.iter().find(|x| id.is_some() && x.id == id) {
            inserted = Some((t.hash, x.line));
            break;
        }
        if id.is_none() && t.hash != tgt0.hash {
            // Changed since the check above: check again that the text is unique.
            let key = ContentHash::of(identity(&head.text, &head.fields).as_bytes());
            if t.facts
                .tasks
                .iter()
                .any(|x| x.top_level() && key_of(x) == key)
            {
                return Err(OpsError::Conflict {
                    msg: format!("{group} already has a task with the same text and fields"),
                });
            }
        }
        let (text, at) = with_block(&t, &lines, top);
        match write_text(ctx, &to_path, &t, &text) {
            Ok(h) => {
                inserted = Some((h, at));
                break;
            }
            Err(OpsError::Stale { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    let (to_hash, to_line) = inserted.ok_or(OpsError::Stale { current: None })?;
    if let Some(h) = ctx.todo_hook {
        h("move: inserted");
    }

    // 2. Delete from the source; a source that changed is re-located by id (else by
    // text and fields) and only deleted if the task there is still what we copied.
    let dup = || OpsError::Duplicate {
        group: group.to_owned(),
        path: to_path.as_str().to_owned(),
        id: id.clone().unwrap_or_default(),
    };
    for _ in 0..2 {
        let cur = ctx.load(&from_path).map_err(|_| dup())?;
        let at = if cur.hash == src.hash {
            line
        } else {
            let by = TodoRef {
                id: orig_head.id.clone(),
                key: Some(ContentHash::of(
                    identity(&orig_head.text, &orig_head.fields).as_bytes(),
                )),
                ..TodoRef::default()
            };
            locate(&cur, &by, &Find::Relocate).map_err(|_| dup())?
        };
        let cur_end = block_end(&cur, at);
        let same = TaskLine::parse(line_text(&cur, at)).is_some_and(|t| {
            t.text == orig_head.text && t.fields == orig_head.fields && t.done == orig_head.done
        }) && block_lines(&cur, at, cur_end).split_off(1) == orig_rest;
        if !same {
            return Err(dup());
        }
        match write_text(ctx, &from_path, &cur, &without_block(&cur, at, cur_end)) {
            Ok(_) => {
                return Ok(TodoWrite {
                    path: to_path.clone(),
                    hash: to_hash,
                    line: to_line,
                    id,
                    changed: true,
                    written: vec![to_path, from_path],
                    removed: vec![],
                    removed_block: None,
                });
            }
            Err(OpsError::Stale { .. }) => {}
            Err(_) => return Err(dup()),
        }
    }
    Err(dup())
}

// ------------------------------------------------------------------ groups

fn group_create<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    s: &TodoSettings,
    name: &str,
) -> Result<TodoWrite, OpsError> {
    let name = one_line(name, "name")?;
    let id = slugify(&name)
        .ok_or_else(|| OpsError::invalid("the name needs at least one letter or digit"))?;
    let path = group_path(s, &id)?;
    let text = new_group_text(&name, ctx.metadata(&path));
    let mut w = Writes::default();
    let r = w.write(ctx, &path, None, text.as_bytes());
    w.settle(ctx);
    match r {
        Ok(hash) => Ok(written(&path, hash, 0, None, true)),
        Err(OpsError::Stale { .. }) => Err(OpsError::Conflict {
            msg: format!("group {id} exists"),
        }),
        Err(e) => Err(e),
    }
}

fn group_rename<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    s: &TodoSettings,
    group: &str,
    name: &str,
    expect: Option<ContentHash>,
) -> Result<TodoWrite, OpsError> {
    if group == s.default_group {
        return Err(OpsError::invalid(format!(
            "the {group} group cannot be renamed"
        )));
    }
    let name = one_line(name, "name")?;
    let new_id = slugify(&name)
        .ok_or_else(|| OpsError::invalid("the name needs at least one letter or digit"))?;
    let from = group_path(s, group)?;
    let to = group_path(s, &new_id)?;
    let n = ctx.load(&from)?;
    if let Some(e) = expect
        && e != n.hash
    {
        return Err(OpsError::Stale {
            current: Some(n.hash),
        });
    }
    let mut out = vec![];
    let mut removed = vec![];
    let (path, n) = if new_id == group {
        (from, n)
    } else {
        if new_id == s.default_group {
            return Err(OpsError::invalid(format!(
                "{new_id} is reserved for the default group"
            )));
        }
        let crate::Response::Move { updated, .. } =
            crate::mv::move_note(ctx, &from, &to, Some(n.hash))?
        else {
            return Err(OpsError::invalid("unexpected move result"));
        };
        out.extend(updated);
        removed.push(from);
        (to.clone(), ctx.load(&to)?)
    };
    // The heading: replace the first `# ` line, or add one below the frontmatter.
    let t = n.text();
    let h1 = n
        .facts
        .headings
        .iter()
        .find(|h| h.level == 1)
        .map(|h| h.line);
    let new_text = match h1.filter(|&l| line_text(&n, l).starts_with('#')) {
        Some(l) => {
            let (a, ce, _) = bounds(&n, l);
            format!("{}# {name}{}", &t[..a], &t[ce..])
        }
        None => {
            let at = n.note.body_start;
            format!("{}# {name}{}{}", &t[..at], n.eol(), &t[at..])
        }
    };
    let (hash, changed) = if new_text == t {
        (n.hash, false)
    } else {
        (write_text(ctx, &path, &n, &new_text)?, true)
    };
    out.push(path.clone());
    Ok(TodoWrite {
        path,
        hash,
        line: 0,
        id: None,
        changed: changed || !removed.is_empty(),
        written: out,
        removed,
        removed_block: None,
    })
}

fn group_delete<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    s: &TodoSettings,
    group: &str,
) -> Result<TodoWrite, OpsError> {
    if group == s.default_group {
        return Err(OpsError::invalid(format!(
            "the {group} group cannot be deleted"
        )));
    }
    let path = group_path(s, group)?;
    let n = ctx.load(&path)?;
    if !n.facts.tasks.is_empty() {
        return Err(OpsError::Conflict {
            msg: format!("group {group} still has {} task lines", n.facts.tasks.len()),
        });
    }
    let fs = ctx.vault.fs();
    let abs = fs.guard(ctx.vault.root(), &path)?;
    // Not a compare-and-swap: the file is removed if it still has the bytes we read.
    if ContentHash::of(&ctx.read_bytes(&path)?) != n.hash {
        return Err(OpsError::Stale {
            current: Some(n.hash),
        });
    }
    fs.remove(&abs).map_err(|e| OpsError::Io {
        msg: format!("{}: {e}", path.as_str()),
    })?;
    Ok(TodoWrite {
        path: path.clone(),
        hash: n.hash,
        line: 0,
        id: None,
        changed: true,
        written: vec![],
        removed: vec![path],
        removed_block: None,
    })
}
