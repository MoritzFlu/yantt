//! UI commands of the task tracker. They run the very same [`yantt_ops`] requests as
//! `yantt todo` (the user's own writes are announced as `local`, so open notes apply
//! them unmarked; a CLI or agent write over the socket is attributed to its client).
//!
//! While the first index build runs, reads answer empty with `indexing: true`
//! and writes fail with `UiErrorKind::Busy`.

use crate::index_cmds::{busy, map_ops, run_write, unexpected};
use crate::state::AppState;
use yantt_core_types::{Cmd, Reply, UiError, UiErrorKind, parse_when};
use yantt_ops::{Request, Response};

/// Whether `cmd` is handled by [`handle`].
pub(crate) fn is_todo_cmd(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::TodoList { .. }
            | Cmd::TodoGroups
            | Cmd::TodoParseDate { .. }
            | Cmd::TodoAdd { .. }
            | Cmd::TodoSetStatus { .. }
            | Cmd::TodoSchedule { .. }
            | Cmd::TodoEdit { .. }
            | Cmd::TodoDelete { .. }
            | Cmd::CreateNotesConfig
            | Cmd::TodoInsertAt { .. }
            | Cmd::TodoMove { .. }
            | Cmd::TodoGroupCreate { .. }
            | Cmd::TodoGroupRename { .. }
            | Cmd::TodoGroupDelete { .. }
    )
}

fn today() -> yantt_core_types::CivilDate {
    let c = yantt_ops::now_local();
    yantt_core_types::CivilDate::new(c.year, c.month, c.day)
        .unwrap_or_else(|| yantt_core_types::CivilDate::from_days(0))
}

/// Handles one of the task commands. The caller made sure the vault is open.
pub(crate) fn handle(app: &AppState, cmd: Cmd) -> Result<Reply, UiError> {
    if let Cmd::TodoParseDate { input } = &cmd {
        let t = today();
        return Ok(Reply::TodoDate {
            date: parse_when(input, t).ok().map(|d| d.to_string()),
            today: t.to_string(),
        });
    }
    let host = app.index_host().ok_or_else(|| UiError {
        kind: UiErrorKind::NoVault,
        message: "no notes folder is open".into(),
    })?;
    let Some(index) = host.index() else {
        return match cmd {
            Cmd::TodoList { .. } => Ok(Reply::Todos {
                items: vec![],
                today: today().to_string(),
                indexing: true,
            }),
            Cmd::TodoGroups => Ok(Reply::TodoGroups {
                groups: vec![],
                settings: yantt_core_types::TodoSettings::default(),
                today: today().to_string(),
                indexing: true,
            }),
            _ => Err(busy()),
        };
    };
    let req = match cmd {
        Cmd::TodoList { query } => {
            return match host
                .run_op(&index, Request::TodoList { query })
                .map_err(map_ops)?
            {
                Response::TodoItems { items, today } => Ok(Reply::Todos {
                    items,
                    today,
                    indexing: false,
                }),
                _ => Err(unexpected()),
            };
        }
        Cmd::TodoGroups => {
            return match host.run_op(&index, Request::TodoGroups).map_err(map_ops)? {
                Response::TodoGroups {
                    groups,
                    settings,
                    today,
                } => Ok(Reply::TodoGroups {
                    groups,
                    settings,
                    today,
                    indexing: false,
                }),
                _ => Err(unexpected()),
            };
        }
        Cmd::TodoAdd {
            text,
            group,
            status,
            scheduled,
            due,
            top,
        } => Request::TodoAdd {
            text,
            group,
            status,
            scheduled,
            due,
            top,
        },
        Cmd::TodoSetStatus {
            target,
            expect,
            status,
        } => Request::TodoSetStatus {
            target,
            expect,
            status,
        },
        Cmd::TodoSchedule {
            target,
            expect,
            scheduled,
            due,
        } => Request::TodoSchedule {
            target,
            expect,
            scheduled,
            due,
        },
        Cmd::TodoEdit {
            target,
            expect,
            text,
        } => Request::TodoEdit {
            target,
            expect,
            text,
        },
        Cmd::TodoDelete { target, expect } => Request::TodoDelete { target, expect },
        Cmd::CreateNotesConfig => Request::CreateNotesConfig,
        Cmd::TodoInsertAt {
            path,
            expect,
            line,
            block,
            after_id,
        } => Request::TodoInsertAt {
            path,
            expect,
            line,
            block,
            after_id,
        },
        Cmd::TodoMove {
            target,
            expect,
            group,
            top,
        } => Request::TodoMove {
            target,
            expect,
            group,
            top,
        },
        Cmd::TodoGroupCreate { name } => Request::TodoGroupCreate { name },
        Cmd::TodoGroupRename {
            group,
            name,
            expect,
        } => Request::TodoGroupRename {
            group,
            name,
            expect,
        },
        Cmd::TodoGroupDelete { group } => Request::TodoGroupDelete { group },
        _ => return Err(unexpected()),
    };
    match run_write(app, &host, &index, req)? {
        Response::TodoWritten { write } => Ok(Reply::TodoWritten { write }),
        _ => Err(unexpected()),
    }
}
