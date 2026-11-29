//! Conflicted files: conflict markers, the sides kept for the user, document marks.

use super::*;

pub(super) fn journal_stamp(app: &AppState, id: DocId) -> crate::journal::Stamp {
    crate::journal::Stamp {
        session: app.session,
        doc: u64::from(id.0),
        version: 0,
    }
}

/// Kinds of conflict marker lines.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Marker {
    Start,
    Base,
    Sep,
    End,
}

/// The marker a line is: exactly seven of `<`, `|`, `=` or `>` followed by a
/// space or the end of the line (longer runs and glued text are ordinary text).
fn marker(line: &str) -> Option<Marker> {
    let b = line.as_bytes();
    if b.len() < 7 || (b.len() > 7 && b[7] != b' ') {
        return None;
    }
    let kind = match b[0] {
        b'<' => Marker::Start,
        b'|' => Marker::Base,
        b'=' => Marker::Sep,
        b'>' => Marker::End,
        _ => return None,
    };
    b[..7].iter().all(|c| *c == b[0]).then_some(kind)
}

/// 1-based line of the first conflict block that is left in `text`: a `<<<<<<<`
/// line followed by a `=======` or `>>>>>>>` line (with an optional `|||||||`
/// between). A lone `=======` is a setext heading, a lone `<<<<<<<`, `|||||||`
/// or `>>>>>>>` is text.
pub(super) fn first_marker(text: &str) -> Option<usize> {
    let mut start = None;
    for (i, l) in text.lines().enumerate() {
        match marker(l) {
            Some(Marker::Start) => start = Some(i + 1),
            Some(Marker::Sep | Marker::End) if start.is_some() => return start,
            _ => {}
        }
    }
    None
}

/// Repository-relative file name -> vault path.
pub(super) fn vault_path(spec: &RepoSpec, f: &str) -> Option<VaultPath> {
    spec.path
        .join(f)
        .to_str()
        .and_then(|s| VaultPath::from_rel(s).ok())
}

/// Remembers which files conflicted and how the merge wrote them, so that an
/// abort can tell edited files from untouched ones.
pub(super) fn note_conflicts(
    app: &AppState,
    key: &str,
    root: &Path,
    spec: &RepoSpec,
    now: &[String],
    merging: bool,
) {
    let mut st = lock(&app.git.st);
    let Some(rt) = st.repos.get_mut(key) else {
        return;
    };
    if !merging {
        rt.merge_files.clear();
        rt.produced.clear();
        return;
    }
    for f in now {
        rt.merge_files.insert(f.clone());
        if let Some(vp) = vault_path(spec, f)
            && let Ok(b) = std::fs::read(vp.to_path(root))
        {
            rt.produced
                .entry(f.clone())
                .or_insert_with(|| ContentHash::of(&b));
        }
    }
}

/// Before an abort throws the work tree back: the current text of every file
/// that conflicted in this merge and differs from what git would restore (and
/// from the merge's own markers) is copied to the conflicts directory and
/// journaled, so edits made while resolving are never lost. Returns the copies.
pub(super) fn keep_edits(
    app: &AppState,
    key: &str,
    root: &Path,
    spec: &RepoSpec,
    repo: &Repo,
) -> Vec<(String, PathBuf)> {
    let (mut files, produced) = {
        let st = lock(&app.git.st);
        st.repos.get(key).map_or_else(Default::default, |rt| {
            (rt.merge_files.clone(), rt.produced.clone())
        })
    };
    files.extend(repo.list_unmerged().unwrap_or_default());
    let mut kept = Vec::new();
    for f in files {
        let Some(vp) = vault_path(spec, &f) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(vp.to_path(root)) else {
            continue;
        };
        let head = repo
            .git()
            .exec(&["show", &format!("HEAD:{f}")], RunKind::Local, None)
            .ok()
            .filter(|o| o.code == 0)
            .map(|o| o.stdout);
        let hash = ContentHash::of(&bytes);
        if head.as_deref() == Some(bytes.as_slice()) || produced.get(&f) == Some(&hash) {
            continue;
        }
        let dir = app.conflicts_dir();
        let name = format!(
            "git-abort-{}-{}",
            vp.as_str().replace('/', "_"),
            crate::journal::now_secs()
        );
        let copy = dir.join(name);
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&copy, &bytes)) {
            eprintln!("yantt: cannot copy {} before the abort: {e}", vp.as_str());
        } else {
            kept.push((vp.as_str().to_owned(), copy));
        }
        if let Ok(text) = String::from_utf8(bytes) {
            // The journal's base is the disk text after the abort.
            let base = ContentHash::of(&head.unwrap_or_default());
            let ids: Vec<DocId> = lock(&app.inner)
                .vault
                .as_ref()
                .map(|v| v.docs_at(&vp))
                .unwrap_or_default();
            let ids = if ids.is_empty() { vec![DocId(0)] } else { ids };
            let _io = lock(&app.journal_io);
            for id in ids {
                if let Err(e) = crate::journal::write(
                    &app.journal_dir(),
                    root,
                    &vp,
                    base,
                    &text,
                    journal_stamp(app, id),
                ) {
                    eprintln!("yantt: cannot journal {}: {e}", vp.as_str());
                }
            }
            if let Some(rt) = lock(&app.git.st).repos.get_mut(key) {
                rt.keep.insert(f);
            }
        }
    }
    kept
}

/// Keeps both sides of the conflicted files that are open in the editor: the
/// local text goes to the journal (recovered like any unsaved text), the remote
/// text to a file in the conflicts directory.
pub(super) fn save_sides(
    app: &AppState,
    root: &Path,
    spec: &RepoSpec,
    repo: &Repo,
    files: &[String],
) {
    for f in files {
        let rel = spec.path.join(f);
        let Some(vp) = rel.to_str().and_then(|s| VaultPath::from_rel(s).ok()) else {
            continue;
        };
        let ids: Vec<DocId> = lock(&app.inner)
            .vault
            .as_ref()
            .map(|v| v.docs_at(&vp))
            .unwrap_or_default();
        if ids.is_empty() {
            continue;
        }
        let show = |stage: u8| {
            let spec = format!(":{stage}:{f}");
            repo.git()
                .exec(&["show", &spec], RunKind::Local, None)
                .ok()
                .filter(|o| o.code == 0)
                .map(|o| o.stdout)
        };
        let base =
            std::fs::read(vp.to_path(root)).map_or(ContentHash::of(b""), |b| ContentHash::of(&b));
        if let Some(ours) = show(2).and_then(|b| String::from_utf8(b).ok()) {
            let _io = lock(&app.journal_io);
            for id in &ids {
                if let Err(e) = crate::journal::write(
                    &app.journal_dir(),
                    root,
                    &vp,
                    base,
                    &ours,
                    journal_stamp(app, *id),
                ) {
                    eprintln!("yantt: cannot journal local text of {}: {e}", vp.as_str());
                }
            }
        }
        if let Some(theirs) = show(3) {
            let dir = app.conflicts_dir();
            let name = format!(
                "git-theirs-{}-{}",
                vp.as_str().replace('/', "_"),
                crate::journal::now_secs()
            );
            if std::fs::create_dir_all(&dir).is_ok()
                && let Err(e) = std::fs::write(dir.join(name), theirs)
            {
                eprintln!("yantt: cannot keep the remote text of {}: {e}", vp.as_str());
            }
        }
    }
}

/// Marks the open documents of conflicted files (and clears the mark of the rest).
pub(super) fn sync_markers(app: &AppState, key: &str, spec: &RepoSpec, conflicts: &[String]) {
    let docs = open_docs_under(app, key);
    let mut g = lock(&app.inner);
    let Some(v) = g.vault.as_mut() else { return };
    for (id, p) in docs {
        let inside = Path::new(p.as_str()).strip_prefix(&spec.path).ok();
        let conflicted = inside.is_some_and(|i| conflicts.iter().any(|c| Path::new(c) == i));
        v.set_markers(id, conflicted);
    }
}
