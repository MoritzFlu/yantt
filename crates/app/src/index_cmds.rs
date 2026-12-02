//! UI commands backed by the index: search, quick-open list, facets, backlinks,
//! capture, templates and `[[` completion.
//!
//! While the first build runs, read commands answer with empty results and
//! `indexing: true` (the UI shows "indexing..." and refreshes on `indexChanged`);
//! commands that go through the operations layer and write or render (capture,
//! templates) fail with `UiErrorKind::Busy`. Where the CLI has an operation the
//! command runs the very same [`yantt_ops`] request.

use crate::context::ContextInfo;
use crate::indexer::IndexHost;
use crate::socket::Caller;
use crate::state::AppState;
use std::collections::HashMap;
use std::sync::Arc;
use yantt_core_types::{
    BacklinkItem, Candidate, Cmd, CompleteKind, FacetCount, MetaInput, NoteSummary, Reply,
    SearchHit, UiError, UiErrorKind,
};
use yantt_index::{FacetKey, Index, link_norm, norm};
use yantt_ops::{LinkKind, MetaValue, OpsError, Request, Response};

/// Candidates returned by [`Cmd::Complete`].
const MAX_CANDIDATES: usize = 50;

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

pub(crate) fn map_ops(e: OpsError) -> UiError {
    let kind = match &e {
        OpsError::NotFound { .. } => UiErrorKind::NotFound,
        OpsError::Invalid { .. } => UiErrorKind::Command,
        OpsError::Stale { .. } | OpsError::Io { .. } | OpsError::Conflict { .. } => UiErrorKind::Io,
        OpsError::Duplicate { .. } => UiErrorKind::Duplicate,
    };
    err(kind, e.to_string())
}

pub(crate) fn busy() -> UiError {
    err(UiErrorKind::Busy, "indexing...")
}

pub(crate) fn unexpected() -> UiError {
    err(UiErrorKind::Internal, "unexpected operation response")
}

/// Runs `req` through the operations layer.
fn op(host: &IndexHost, index: &Index, req: Request) -> Result<Response, UiError> {
    host.run_op(index, req).map_err(map_ops)
}

/// Runs a writing operation and reports the written paths like the socket backend
/// does, so open documents and the index see the change before the reply.
pub(crate) fn run_write(
    app: &AppState,
    host: &IndexHost,
    index: &Index,
    req: Request,
) -> Result<Response, UiError> {
    run_write_ops(app, host, index, req).map_err(map_ops)
}

/// [`run_write`] with the operation's own error, for callers that tell its kinds apart.
fn run_write_ops(
    app: &AppState,
    host: &IndexHost,
    index: &Index,
    req: Request,
) -> Result<Response, OpsError> {
    let resp = host.run_op(index, req)?;
    // The user's own action: announced as `local`, so open notes apply it unmarked.
    crate::socket::after_write(Some(app), host, index, &resp, Some(&Caller::local()));
    Ok(resp)
}

/// Handles one of the index commands. The caller made sure the vault is open.
pub(crate) fn handle(app: &AppState, cmd: Cmd) -> Result<Reply, UiError> {
    if let Cmd::ContextReply {
        id,
        path,
        selection,
        cursor_line,
    } = cmd
    {
        app.context.reply(
            id,
            ContextInfo {
                path,
                selection,
                cursor_line,
                events: Vec::new(),
            },
        );
        return Ok(Reply::Ok);
    }
    let host = app
        .index_host()
        .ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    let index = host.index();
    match cmd {
        Cmd::Search { query, limit } => {
            let Some(index) = index else {
                return Ok(Reply::SearchResults {
                    hits: vec![],
                    total: 0,
                    partial: false,
                    indexing: true,
                });
            };
            let req = Request::Search {
                query,
                limit: Some(limit as usize),
            };
            match op(&host, &index, req)? {
                Response::Search {
                    hits,
                    total,
                    partial,
                } => Ok(Reply::SearchResults {
                    hits: hits
                        .into_iter()
                        .map(|h| SearchHit {
                            path: h.path,
                            title: h.title,
                            type_: h.type_,
                            topics: h.topics,
                            line: h.line,
                            snippet: h.snippet,
                        })
                        .collect(),
                    total: total as u64,
                    partial,
                    indexing: false,
                }),
                _ => Err(unexpected()),
            }
        }
        Cmd::ListNotes => Ok(index.map_or(
            Reply::Notes {
                notes: vec![],
                indexing: true,
            },
            |i| Reply::Notes {
                notes: list_notes(
                    &i,
                    &crate::git::created_dates(app, host.root(), |app| {
                        if let Some(i) = app.index_host().and_then(|h| h.index()) {
                            (app.emitter())(yantt_core_types::CoreEvent::IndexChanged {
                                generation: i.generation(),
                            });
                        }
                    }),
                ),
                indexing: false,
            },
        )),
        Cmd::Facets => Ok(index.map_or(
            Reply::Facets {
                types: vec![],
                topics: vec![],
                inbox: 0,
                indexing: true,
            },
            |i| facets(&i),
        )),
        Cmd::Backlinks { path } => {
            let Some(index) = index else {
                return Ok(Reply::Backlinks {
                    backlinks: vec![],
                    indexing: true,
                });
            };
            match op(&host, &index, Request::Backlinks { path })? {
                Response::Backlinks { backlinks } => Ok(Reply::Backlinks {
                    backlinks: backlinks
                        .into_iter()
                        .map(|b| BacklinkItem {
                            path: b.path,
                            line: b.line,
                            wiki: b.kind == LinkKind::Wiki,
                            snippet: b.snippet,
                        })
                        .collect(),
                    indexing: false,
                }),
                _ => Err(unexpected()),
            }
        }
        Cmd::Headings { path } => {
            let Some(index) = index else {
                return Err(busy());
            };
            match op(&host, &index, Request::Outline { path })? {
                Response::Outline { headings, .. } => Ok(Reply::Headings {
                    headings: headings
                        .into_iter()
                        .map(|h| yantt_core_types::HeadingItem {
                            level: h.level,
                            text: h.text,
                            line: h.from_line,
                        })
                        .collect(),
                }),
                _ => Err(unexpected()),
            }
        }
        Cmd::Capture {
            title,
            type_,
            topics,
            body,
        } => {
            let index = index.ok_or_else(busy)?;
            let req = Request::Capture {
                title,
                type_,
                topics: (!topics.is_empty()).then_some(topics),
                body,
            };
            match run_write(app, &host, &index, req)? {
                Response::Capture { path, .. } => {
                    crate::dispatch::dispatch(app, Cmd::Open { path })
                }
                _ => Err(unexpected()),
            }
        }
        Cmd::StripPreview { scope, kinds } => {
            let index = index.ok_or_else(busy)?;
            match op(&host, &index, Request::StripPreview { scope, kinds })? {
                Response::StripPreview {
                    files,
                    skipped,
                    kept,
                } => Ok(Reply::StripPreview {
                    files,
                    skipped,
                    kept,
                }),
                _ => Err(unexpected()),
            }
        }
        Cmd::StripApply { files, kinds } => {
            let index = index.ok_or_else(busy)?;
            let (mut written, mut skipped) = (Vec::new(), Vec::new());
            for f in files {
                let req = Request::StripFile {
                    path: f.path.clone(),
                    expect: f.expect,
                    kinds,
                };
                match run_write_ops(app, &host, &index, req) {
                    Ok(Response::Written { changed: true, .. }) => written.push(f.path),
                    Ok(_) => {}
                    Err(OpsError::Stale { .. }) => {
                        skipped.push(format!("{}: changed since the preview", f.path.as_str()))
                    }
                    Err(e) => skipped.push(format!("{}: {e}", f.path.as_str())),
                }
            }
            Ok(Reply::StripApplied { written, skipped })
        }
        Cmd::SetMeta {
            path,
            expect,
            key,
            value,
        } => {
            let index = index.ok_or_else(busy)?;
            let value = value.map(|v| match v {
                MetaInput::Str(s) => MetaValue::Str(s),
                MetaInput::List(l) => MetaValue::List(l),
            });
            let req = Request::SetMeta {
                path,
                expect,
                key,
                value,
            };
            match run_write(app, &host, &index, req)? {
                Response::Written {
                    path,
                    hash,
                    changed,
                } => Ok(Reply::Written {
                    path,
                    hash,
                    changed,
                }),
                _ => Err(unexpected()),
            }
        }
        Cmd::Move { from, to, expect } => {
            let index = index.ok_or_else(busy)?;
            match run_write(app, &host, &index, Request::Move { from, to, expect })? {
                Response::Move {
                    moved,
                    updated,
                    skipped,
                } => Ok(Reply::Moved {
                    from: moved.from,
                    to: moved.to,
                    updated,
                    skipped: skipped
                        .into_iter()
                        .map(|s| format!("{}: {}", s.path.as_str(), s.reason))
                        .collect(),
                }),
                _ => Err(unexpected()),
            }
        }
        Cmd::CreateNote {
            path,
            template,
            title,
        } => {
            let index = index.ok_or_else(busy)?;
            let req = Request::Create {
                path,
                template,
                title,
            };
            match run_write(app, &host, &index, req)? {
                Response::Capture { path, hash } => Ok(Reply::Created { path, hash }),
                _ => Err(unexpected()),
            }
        }
        Cmd::ChangedNotes => Ok(index.map_or(
            Reply::ChangedNotes {
                notes: vec![],
                indexing: true,
            },
            |i| Reply::ChangedNotes {
                notes: crate::origin::changed_since_seen(app, host.root(), &i),
                indexing: false,
            },
        )),
        Cmd::MarkSeen { path } => {
            crate::origin::mark_seen(app, host.root(), &path).map_err(|e| {
                err(
                    UiErrorKind::Io,
                    format!("cannot mark {} as seen: {e}", path.as_str()),
                )
            })?;
            Ok(Reply::Ok)
        }
        Cmd::RenderTemplate { name, title } => {
            let index = index.ok_or_else(busy)?;
            match op(&host, &index, Request::Template { name, title })? {
                Response::Template { text, cursor } => Ok(Reply::Template {
                    text,
                    cursor: cursor.and_then(|c| u32::try_from(c).ok()),
                }),
                _ => Err(unexpected()),
            }
        }
        Cmd::Complete { kind, prefix } => {
            let CompleteKind::WikiLink = kind;
            Ok(index.map_or(
                Reply::Candidates {
                    items: vec![],
                    indexing: true,
                },
                |i| Reply::Candidates {
                    items: complete_wikilink(&i, &prefix),
                    indexing: false,
                },
            ))
        }
        _ => Err(err(UiErrorKind::Internal, "not an index command")),
    }
}

/// Whether `cmd` is handled by [`handle`].
pub(crate) fn is_index_cmd(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::Search { .. }
            | Cmd::ListNotes
            | Cmd::Facets
            | Cmd::Backlinks { .. }
            | Cmd::Headings { .. }
            | Cmd::Capture { .. }
            | Cmd::RenderTemplate { .. }
            | Cmd::SetMeta { .. }
            | Cmd::StripPreview { .. }
            | Cmd::StripApply { .. }
            | Cmd::Move { .. }
            | Cmd::CreateNote { .. }
            | Cmd::ChangedNotes
            | Cmd::MarkSeen { .. }
            | Cmd::Complete { .. }
    )
}

/// The notes of the index. A note without a `created:` in its frontmatter gets the
/// date from `git_created` (vault path → date), marked as estimated.
fn list_notes(index: &Index, git_created: &HashMap<String, String>) -> Vec<NoteSummary> {
    index
        .snapshot()
        .notes
        .iter()
        .map(|n| {
            let (created, created_estimated) = match n.meta.created {
                Some(d) => (Some(d.to_string()), false),
                None => match git_created.get(n.path.as_str()) {
                    Some(d) => (Some(d.clone()), true),
                    None => (None, false),
                },
            };
            NoteSummary {
                path: n.path.clone(),
                title: n.title.clone(),
                type_: n.meta.type_.clone(),
                topics: n.meta.topics.clone(),
                mtime: i64::try_from(n.mtime_ns / 1_000_000).unwrap_or(0),
                hash: n.hash,
                created,
                created_estimated,
            }
        })
        .collect()
}

/// Counts by the spelling first seen (values are compared case-insensitively),
/// most frequent first, then by name.
fn counts<'a>(values: impl Iterator<Item = &'a str>) -> Vec<FacetCount> {
    let mut by: HashMap<String, (String, u32)> = HashMap::new();
    for v in values {
        by.entry(norm(v)).or_insert_with(|| (v.to_owned(), 0)).1 += 1;
    }
    let mut out: Vec<FacetCount> = by
        .into_values()
        .map(|(name, count)| FacetCount { name, count })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Task files and templates are infrastructure: they stay out of the type and topic
/// lists (ux3#13, D105).
fn is_infra(n: &yantt_index::NoteEntry) -> bool {
    n.is_todo_file() || n.path.as_str().starts_with("templates/")
}

fn facets(index: &Index) -> Reply {
    let snap = index.snapshot();
    let notes = || snap.notes.iter().filter(|n| !is_infra(n));
    let types = counts(notes().filter_map(|n| n.meta.type_.as_deref()));
    let topics = counts(notes().flat_map(|n| n.meta.topics.iter().map(String::as_str)));
    Reply::Facets {
        types,
        topics,
        inbox: u32::try_from(snap.facet(FacetKey::Folder, "inbox").len()).unwrap_or(u32::MAX),
        indexing: false,
    }
}

fn stem(file: &str) -> &str {
    file.rsplit_once('.').map_or(file, |(s, _)| s)
}

/// Notes whose file stem or title starts with (then contains) `prefix`, best first.
fn complete_wikilink(index: &Index, prefix: &str) -> Vec<Candidate> {
    let p = link_norm(prefix.trim());
    let snap = index.snapshot();
    let mut ranked: Vec<(u8, usize, &Arc<yantt_index::NoteEntry>)> = Vec::new();
    for n in &snap.notes {
        let s = link_norm(stem(n.path.file_name()));
        let title = link_norm(&n.title_lc);
        let rank = if s.starts_with(&p) {
            0
        } else if title.starts_with(&p) {
            1
        } else if s.contains(&p) || title.contains(&p) {
            2
        } else {
            continue;
        };
        ranked.push((rank, n.path.as_str().len(), n));
    }
    ranked.sort_by(|a, b| (a.0, a.1, a.2.path.as_str()).cmp(&(b.0, b.1, b.2.path.as_str())));
    ranked
        .into_iter()
        .take(MAX_CANDIDATES)
        .map(|(_, _, n)| Candidate {
            stem: stem(n.path.file_name()).to_owned(),
            title: n.title.clone(),
            path: n.path.clone(),
        })
        .collect()
}
