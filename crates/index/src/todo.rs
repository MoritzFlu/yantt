//! The task tracker's view of the index: groups and tasks of the todo files
//! (`todos/*.md`) and, on request, the tasks of ordinary notes. Served from the
//! snapshot; nothing is read from disk.
//!
//! Today (D65) is, for a task that is not done: `scheduled <= today or due <= today`, or
//! its status is of category `active` and it has no scheduled date in the future. Overdue is `due < today or scheduled < today`, not done.
//! `today` is a parameter: the caller supplies the local date from its clock.

use crate::extract::{Task, identity};
use crate::store::{IndexSnap, NoteEntry};
use yantt_core_types::{
    CivilDate, ContentHash, TodoCategory, TodoGroup, TodoItem, TodoQuery, TodoSettings,
    normalize_color,
};

fn is_group_file(n: &NoteEntry, s: &TodoSettings) -> bool {
    n.is_todo_file() || n.path.parent().is_some_and(|p| p.as_str() == s.dir)
}

fn stem(n: &NoteEntry) -> &str {
    let f = n.path.file_name();
    f.rsplit_once('.').map_or(f, |(s, _)| s)
}

/// The group files, inbox (the default group) first, then by id.
fn group_files<'a>(snap: &'a IndexSnap, s: &TodoSettings) -> Vec<&'a NoteEntry> {
    let mut v: Vec<&NoteEntry> = snap
        .notes
        .iter()
        .map(AsRef::as_ref)
        .filter(|n| is_group_file(n, s) && n.path.as_str().ends_with(".md"))
        .collect();
    v.sort_by(|a, b| {
        let key = |n: &NoteEntry| (stem(n) != s.default_group, n.path.as_str().to_owned());
        key(a).cmp(&key(b))
    });
    v
}

/// All groups with their counts.
#[must_use]
pub fn groups(snap: &IndexSnap, s: &TodoSettings) -> Vec<TodoGroup> {
    group_files(snap, s)
        .into_iter()
        .map(|n| {
            let (mut open, mut done) = (0, 0);
            for t in n.tasks.iter().filter(|t| t.top_level()) {
                if t.done {
                    done += 1;
                } else {
                    open += 1;
                }
            }
            TodoGroup {
                id: stem(n).to_owned(),
                name: n
                    .headings
                    .iter()
                    .find(|h| h.level == 1)
                    .map_or_else(|| stem(n).to_owned(), |h| h.text.clone()),
                path: n.path.clone(),
                color: n
                    .meta
                    .extra
                    .get("color")
                    .and_then(|c| normalize_color(c).ok()),
                open,
                done,
                hash: n.hash,
            }
        })
        .collect()
}

/// The status of a task line: its `status` field if that is known and agrees with the
/// checkbox (`done` role iff `[x]`), else the default for the checkbox.
#[must_use]
pub fn status_of<'a>(
    s: &'a TodoSettings,
    done: bool,
    field: Option<&str>,
) -> (&'a str, TodoCategory) {
    if let Some(st) = field.and_then(|f| s.status(f))
        && (st.category == TodoCategory::Done) == done
    {
        return (&st.name, st.category);
    }
    let d = s.default_status(done);
    (&d.name, d.category)
}

fn date(v: Option<&str>) -> Option<CivilDate> {
    v.and_then(CivilDate::parse_iso)
}

/// Builds the item of the task at index `i` of `n.tasks`.
fn item(n: &NoteEntry, i: usize, group: &str, s: &TodoSettings, today: CivilDate) -> TodoItem {
    let t: &Task = &n.tasks[i];
    let note_task = !n.is_todo_file() && !is_group_file(n, s);
    let (status, category) = if note_task {
        let d = s.default_status(t.done);
        (d.name.as_str(), d.category)
    } else {
        status_of(s, t.done, t.field("status"))
    };
    let scheduled = date(t.field("scheduled"));
    let due = date(t.field("due"));
    let done_date = date(t.field("done"));
    let is_date_key =
        |k: &str, d: Option<CivilDate>| d.is_some() && ["scheduled", "due", "done"].contains(&k);
    let fields = t
        .fields
        .iter()
        .filter(|(k, v)| k != "status" && !is_date_key(k, date(Some(v))))
        .cloned()
        .collect();
    let open = category != TodoCategory::Done;
    let overdue = open && (due.is_some_and(|d| d < today) || scheduled.is_some_and(|d| d < today));
    let today_flag = open
        && (scheduled.is_some_and(|d| d <= today)
            || due.is_some_and(|d| d <= today)
            || (category == TodoCategory::Active && !scheduled.is_some_and(|d| d > today)));
    let sub: Vec<&Task> = n.tasks[i + 1..]
        .iter()
        .take_while(|x| !x.top_level())
        .collect();
    let subtasks = (!sub.is_empty()).then(|| {
        let done = u32::try_from(sub.iter().filter(|x| x.done).count()).unwrap_or(u32::MAX);
        (done, u32::try_from(sub.len()).unwrap_or(u32::MAX))
    });
    let subtask_items =
        (!sub.is_empty()).then(|| sub.iter().map(|x| (x.done, x.text.clone())).collect());
    TodoItem {
        path: n.path.clone(),
        line: t.line,
        group: group.to_owned(),
        text: t.text.clone(),
        status: status.to_owned(),
        category,
        id: t.id.clone(),
        scheduled: scheduled.map(|d| d.to_string()),
        due: due.map(|d| d.to_string()),
        done_date: done_date.map(|d| d.to_string()),
        fields,
        subtasks,
        subtask_items,
        today: today_flag,
        overdue,
        file_hash: n.hash,
        key: ContentHash::of(identity(&t.text, &t.fields).as_bytes()),
        note_task,
    }
}

/// Tasks matching `q`: group files in group order (inbox first), then, with
/// `include_notes`, ordinary notes by path.
#[must_use]
pub fn query(snap: &IndexSnap, s: &TodoSettings, q: &TodoQuery, today: CivilDate) -> Vec<TodoItem> {
    let sched = date(q.scheduled_before.as_deref());
    let due = date(q.due_before.as_deref());
    let text = q.text.as_ref().map(|t| t.to_lowercase());
    let keep = |it: &TodoItem| {
        (q.groups.is_empty() || q.groups.contains(&it.group))
            && (q.statuses.is_empty() || q.statuses.contains(&it.status))
            && (!q.today || it.today)
            && (!q.open || it.category != TodoCategory::Done)
            && text
                .as_ref()
                .is_none_or(|t| it.text.to_lowercase().contains(t))
            && sched.is_none_or(|d| date(it.scheduled.as_deref()).is_some_and(|x| x <= d))
            && due.is_none_or(|d| date(it.due.as_deref()).is_some_and(|x| x <= d))
    };
    let mut out = Vec::new();
    for n in group_files(snap, s) {
        for i in 0..n.tasks.len() {
            if n.tasks[i].top_level() {
                let it = item(n, i, stem(n), s, today);
                if keep(&it) {
                    out.push(it);
                }
            }
        }
    }
    if q.include_notes {
        for n in snap
            .notes
            .iter()
            .filter(|n| !is_group_file(n, s) && !n.path.as_str().starts_with("templates/"))
        {
            for i in 0..n.tasks.len() {
                let it = item(n, i, n.path.as_str(), s, today);
                if keep(&it) {
                    out.push(it);
                }
            }
        }
    }
    out
}

/// The group file holding the task with block id `id`.
#[must_use]
pub fn find_id(snap: &IndexSnap, s: &TodoSettings, id: &str) -> Vec<yantt_core_types::VaultPath> {
    group_files(snap, s)
        .into_iter()
        .filter(|n| n.tasks.iter().any(|t| t.id.as_deref() == Some(id)))
        .map(|n| n.path.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::Extractors;
    use std::sync::Arc;
    use yantt_core_types::VaultPath;

    fn snap(files: &[(&str, &str)]) -> IndexSnap {
        let ex = Extractors::default();
        let notes = files
            .iter()
            .map(|(p, t)| {
                let (e, _) =
                    crate::store::make_entry(VaultPath::from_rel(p).unwrap(), t.as_bytes(), 0, &ex);
                Arc::new(e)
            })
            .collect();
        IndexSnap::derive(notes, Arc::new(crate::store::TermDict::default()))
    }

    const INBOX: &str = "---\ntype: todos\n---\n# Inbox\n\n- [ ] bare\n- [ ] sched [scheduled:: 2026-11-29]\n- [ ] late [due:: 2026-11-20] [k:: v]\n- [ ] busy [status:: in-progress]\n- [x] finished [status:: done] [done:: 2026-11-27]\n  - [ ] nested\n  - [x] nested2\n- [ ] later [scheduled:: 2026-12-24]\n";

    fn d(s: &str) -> CivilDate {
        CivilDate::parse_iso(s).unwrap()
    }

    #[test]
    fn groups_items_and_today() {
        let s = TodoSettings::default();
        let sn = snap(&[
            (
                "todos/paper.md",
                "---\ncolor: blue\n---\n# Paper: TSN\n- [x] a\n",
            ),
            ("todos/inbox.md", INBOX),
            ("note.md", "- [ ] in a note\n"),
        ]);
        let g = groups(&sn, &s);
        assert_eq!(
            g.iter()
                .map(|g| (g.id.as_str(), g.name.as_str(), g.open, g.done))
                .collect::<Vec<_>>(),
            [("inbox", "Inbox", 5, 1), ("paper", "Paper: TSN", 0, 1)]
        );
        assert_eq!(g[1].color.as_deref(), Some("blue"));
        let q = |q: TodoQuery| query(&sn, &s, &q, d("2026-11-29"));
        let all = q(TodoQuery::default());
        assert_eq!(all.len(), 7, "no note tasks; nested not items");
        assert_eq!(all[2].text, "late");
        assert_eq!(all[2].fields, [("k".to_owned(), "v".to_owned())]);
        assert!(all[2].overdue && all[2].today);
        assert_eq!(all[3].status, "in-progress");
        assert_eq!(all[4].category, TodoCategory::Done);
        assert_eq!(all[4].subtasks, Some((1, 2)));
        assert_eq!(all[4].subtask_items.as_ref().map(Vec::len), Some(2));
        assert_eq!(all[4].done_date.as_deref(), Some("2026-11-27"));
        let today: Vec<_> = q(TodoQuery {
            today: true,
            ..Default::default()
        })
        .into_iter()
        .map(|i| i.text)
        .collect();
        assert_eq!(today, ["sched", "late", "busy"]);
        // Midnight: the same snapshot, a day later.
        let next = query(
            &sn,
            &s,
            &TodoQuery {
                today: true,
                ..Default::default()
            },
            d("2026-11-30"),
        );
        assert!(next.iter().find(|i| i.text == "sched").unwrap().overdue);
        let open = q(TodoQuery {
            open: true,
            groups: vec!["inbox".into()],
            ..Default::default()
        });
        assert_eq!(open.len(), 5);
        let with_notes = q(TodoQuery {
            include_notes: true,
            ..Default::default()
        });
        assert!(with_notes.last().unwrap().note_task);
        assert_eq!(with_notes.last().unwrap().group, "note.md");
    }

    #[test]
    fn today_is_scheduled_or_due_or_active_without_a_future_schedule() {
        let s = TodoSettings::default();
        let sn = snap(&[(
            "todos/a.md",
            "# A\n- [ ] active [status:: in-progress]\n- [ ] parked [status:: in-progress] [scheduled:: 2026-12-24]\n- [ ] due-later-active [status:: in-progress] [due:: 2026-12-24]\n- [ ] sched-past-active [status:: in-progress] [scheduled:: 2026-11-01]\n- [ ] future-only [scheduled:: 2026-12-24]\n- [ ] due-today [due:: 2026-11-29]\n- [x] done-active [status:: in-progress] [scheduled:: 2026-11-01]\n",
        )]);
        let today: Vec<_> = query(
            &sn,
            &s,
            &TodoQuery {
                today: true,
                ..Default::default()
            },
            d("2026-11-29"),
        )
        .into_iter()
        .map(|i| i.text)
        .collect();
        assert_eq!(
            today,
            [
                "active",
                "due-later-active",
                "sched-past-active",
                "due-today"
            ]
        );
        // The schedule date arrives: the parked task is Today.
        let later = query(
            &sn,
            &s,
            &TodoQuery {
                today: true,
                ..Default::default()
            },
            d("2026-12-24"),
        );
        assert!(later.iter().any(|i| i.text == "parked"));
    }

    #[test]
    fn done_checkbox_wins_over_status_field() {
        let s = TodoSettings::default();
        let sn = snap(&[(
            "todos/a.md",
            "# A\n- [ ] x [status:: done]\n- [x] y [status:: open]\n- [ ] z [status:: nope]\n",
        )]);
        let v = query(&sn, &s, &TodoQuery::default(), d("2026-01-01"));
        let st: Vec<_> = v.iter().map(|i| i.status.as_str()).collect();
        assert_eq!(st, ["open", "done", "open"]);
    }

    #[test]
    fn todo_files_are_a_facet_and_not_has_tasks() {
        let sn = snap(&[
            ("todos/a.md", "- [ ] x\n"),
            ("other/b.md", "---\ntype: todos\n---\n- [ ] x\n"),
            ("n.md", "- [ ] x\n"),
        ]);
        use crate::store::FacetKey;
        assert_eq!(sn.facet(FacetKey::In, "todos").len(), 2);
        assert_eq!(sn.facet(FacetKey::Has, "tasks").len(), 1);
    }
}
