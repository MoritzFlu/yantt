//! Citations: bibliography search (Zotero through Better BibTeX), entry info,
//! "Open PDF" and literature notes.
//!
//! Invariant 22: Zotero is reached from this process only; the UI never opens a
//! connection to it. "Open PDF" starts `xdg-open zotero://open-pdf/...` as one argv
//! element (never through a shell); `YANTT_OPENER=none` disables launching.

use crate::state::{AppState, lock};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use yantt_core_types::protocol::{CiteItem, CiteSource};
use yantt_core_types::{Cmd, CoreEvent, Reply, UiError, UiErrorKind, VaultPath};
use yantt_ops::{Request, Response};
use yantt_zotero::{Entry, Library, LibraryConfig, Source, ZError};

/// The bibliography state of the app.
pub(crate) struct CiteHost {
    lib: Arc<Library>,
    /// `None` keeps the result in memory only; the default is the XDG cache file.
    cache_path: Mutex<Option<PathBuf>>,
}

impl Default for CiteHost {
    fn default() -> Self {
        let cache = yantt_zotero::default_cache_path();
        let mut cfg = LibraryConfig::new(yantt_zotero::DEFAULT_URL, None);
        cfg.cache_path.clone_from(&cache);
        Self {
            lib: Arc::new(Library::new(cfg)),
            cache_path: Mutex::new(cache),
        }
    }
}

impl AppState {
    /// Replaces the file the bibliography cache is kept in (`None`: memory only).
    /// For tests, which must not write to the user's cache.
    pub fn set_cite_cache(&self, path: Option<PathBuf>) {
        *lock(&self.cite.cache_path) = path;
    }
}

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().map_or_else(|| PathBuf::from(p), |h| h.join(rest)),
        None => PathBuf::from(p),
    }
}

/// The library, configured from the current `[zotero]` settings.
fn library(app: &AppState) -> Result<Arc<Library>, UiError> {
    let z = lock(&app.config).config.zotero.clone();
    if let Some(why) = z.disabled {
        return Err(err(UiErrorKind::Command, why));
    }
    let mut cfg = LibraryConfig::new(&z.url, z.export_path.as_deref().map(expand_home));
    cfg.cache_path = lock(&app.cite.cache_path).clone();
    app.cite.lib.configure(cfg);
    Ok(Arc::clone(&app.cite.lib))
}

fn item(e: Entry) -> CiteItem {
    CiteItem {
        citekey: e.citekey,
        title: e.title,
        authors: e.authors,
        short_authors: e.short_authors,
        year: e.year,
        key: e.key,
        has_pdf: e.has_pdf,
    }
}

fn source(s: Source) -> CiteSource {
    match s {
        Source::Zotero => CiteSource::Zotero,
        Source::Export => CiteSource::Export,
        Source::Cache => CiteSource::Cache,
    }
}

fn zerr(e: &ZError) -> UiError {
    err(UiErrorKind::Io, e.to_string())
}

/// Starts the full-library refresh (`explicit`: the user asked; else only the first
/// one of the session). A timeout is reported once with a toast.
fn start_refresh(app: &AppState, lib: &Arc<Library>, explicit: bool) -> bool {
    let emit = app.emitter();
    let l2 = Arc::clone(lib);
    let done = move |ok: bool| {
        if !ok && l2.bulk_paused() {
            emit(CoreEvent::Toast {
                message: "Zotero is slow \u{2014} library refresh paused".to_owned(),
            });
        }
    };
    if explicit {
        lib.refresh_now(done)
    } else {
        lib.refresh_once(done)
    }
}

/// Handles the `cite*` commands.
pub(crate) fn handle(app: &AppState, cmd: Cmd) -> Result<Reply, UiError> {
    match cmd {
        Cmd::CiteSearch { query, limit } => {
            let Ok(lib) = library(app) else {
                return Ok(Reply::CiteResults {
                    items: Vec::new(),
                    source: CiteSource::Zotero,
                    offline: true,
                    bbt_missing: false,
                });
            };
            // The full library is fetched once per session (never per search).
            start_refresh(app, &lib, false);
            let a = lib.search(&query, limit.clamp(1, 200) as usize);
            Ok(Reply::CiteResults {
                items: a.entries.into_iter().map(item).collect(),
                source: source(a.source),
                offline: a.offline,
                bbt_missing: a.bbt_missing,
            })
        }
        Cmd::CiteRefreshLibrary => {
            let lib = library(app)?;
            if start_refresh(app, &lib, true) {
                (app.emitter())(CoreEvent::Toast {
                    message: "Refreshing the Zotero library".to_owned(),
                });
            }
            Ok(Reply::Ok)
        }
        Cmd::CiteInfo { citekey } => {
            let Ok(lib) = library(app) else {
                return Ok(Reply::CiteInfo {
                    item: None,
                    offline: true,
                    bbt_missing: false,
                });
            };
            let found = lib.info(&citekey);
            let a = lib.query("", 0);
            Ok(Reply::CiteInfo {
                item: found.map(item),
                offline: a.offline,
                bbt_missing: a.bbt_missing,
            })
        }
        Cmd::CiteOpenPdf { citekey } => open_pdf(app, &citekey),
        Cmd::CiteLiteratureNote { citekey } => literature_note(app, &citekey),
        _ => Err(err(UiErrorKind::Internal, "not a citation command")),
    }
}

/// Whether `cmd` is a citation command.
pub(crate) fn is_cite_cmd(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::CiteSearch { .. }
            | Cmd::CiteInfo { .. }
            | Cmd::CiteRefreshLibrary
            | Cmd::CiteOpenPdf { .. }
            | Cmd::CiteLiteratureNote { .. }
    )
}

fn open_pdf(app: &AppState, citekey: &str) -> Result<Reply, UiError> {
    let lib = library(app)?;
    let atts = lib.pdf_attachments(citekey).map_err(|e| zerr(&e))?;
    let uri = atts.iter().find_map(|a| a.open_uri(None)).ok_or_else(|| {
        err(
            UiErrorKind::NotFound,
            format!("{citekey} has no PDF in Zotero"),
        )
    })?;
    let runner = Arc::clone(&lock(&app.opener));
    runner
        .run(&["xdg-open".to_owned(), uri], crate::reveal::TIMEOUT)
        .map_err(|m| {
            if m.contains("No such file") {
                err(UiErrorKind::Command, "xdg-open is not installed")
            } else {
                err(UiErrorKind::Command, m)
            }
        })?;
    Ok(Reply::Ok)
}

/// A file name for a citation key: letters, digits and `._+-`; anything else is `_`.
fn note_name(citekey: &str) -> Option<String> {
    let s: String = citekey
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    (!s.is_empty() && !s.starts_with('.') && s.len() <= 120).then_some(s)
}

/// A YAML double-quoted scalar.
fn yaml_quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' | '\r' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn yaml_plain_or_quoted(s: &str) -> String {
    let plain = s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        && !matches!(
            s.to_ascii_lowercase().as_str(),
            "true" | "false" | "yes" | "no" | "on" | "off" | "null"
        );
    if plain { s.to_owned() } else { yaml_quoted(s) }
}

/// The text of a new literature note; the frontmatter only where the folder's
/// metadata is full.
fn literature_text(e: &Entry, created: &str, frontmatter: bool) -> String {
    let title = if e.title.trim().is_empty() {
        e.citekey.as_str()
    } else {
        e.title.trim()
    };
    let mut t = String::new();
    if frontmatter {
        t.push_str("---\ntype: literature\n");
        t.push_str(&format!("citekey: {}\n", yaml_plain_or_quoted(&e.citekey)));
        t.push_str(&format!("title: {}\n", yaml_quoted(title)));
        if e.authors.is_empty() {
            t.push_str("authors: []\n");
        } else {
            t.push_str("authors:\n");
            for a in &e.authors {
                t.push_str(&format!("  - {}\n", yaml_quoted(a)));
            }
        }
        if let Some(y) = &e.year {
            t.push_str(&format!("year: {}\n", yaml_quoted(y)));
        }
        t.push_str(&format!("created: {created}\ntopics: []\n---\n\n"));
    }
    t.push_str(&format!("# {}\n\n", title.replace(['\n', '\r'], " ")));
    let by = match (e.short_authors.is_empty(), &e.year) {
        (true, None) => String::new(),
        (true, Some(y)) => format!("({y})"),
        (false, None) => e.short_authors.clone(),
        (false, Some(y)) => format!("{} ({y})", e.short_authors),
    };
    if !by.is_empty() {
        t.push_str(&format!("{by}, cite as [@{}]\n\n", e.citekey));
    } else {
        t.push_str(&format!("Cite as [@{}]\n\n", e.citekey));
    }
    t.push_str(
        "## Summary\n\n\n## Key points\n\n\n## Quotes and passages\n\n\n## Relevance to my work\n\n",
    );
    t
}

fn today() -> String {
    let (y, m, d, ..) = crate::clock::now_local();
    format!("{y:04}-{m:02}-{d:02}")
}

fn literature_note(app: &AppState, citekey: &str) -> Result<Reply, UiError> {
    let host = app
        .index_host()
        .ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    let dir = lock(&app.config).config.zotero.literature_dir.clone();
    let name = note_name(citekey).ok_or_else(|| {
        err(
            UiErrorKind::InvalidPath,
            format!("bad citation key {citekey:?}"),
        )
    })?;
    let path =
        VaultPath::from_rel(&format!("{}/{name}.md", dir.trim_matches('/'))).map_err(|e| {
            err(
                UiErrorKind::InvalidPath,
                format!("zotero.literature_dir: {e}"),
            )
        })?;
    let exists = |p: &VaultPath| p.resolve(host.root()).is_ok_and(|a| a.exists());
    if exists(&path) {
        return Ok(Reply::LiteratureNote {
            path,
            created: false,
        });
    }
    let entry = library(app)?.info(citekey).ok_or_else(|| {
        err(
            UiErrorKind::NotFound,
            format!("unknown citation key {citekey}"),
        )
    })?;
    let index = host
        .index()
        .ok_or_else(|| err(UiErrorKind::Busy, "indexing..."))?;
    let create = Request::Create {
        path: path.clone(),
        template: None,
        title: Some(entry.title.clone())
            .filter(|t| !t.trim().is_empty() && !t.contains(['\n', '\r'])),
    };
    let hash = match crate::index_cmds::run_write(app, &host, &index, create) {
        Ok(Response::Capture { hash, .. }) => hash,
        Ok(_) => return Err(err(UiErrorKind::Internal, "unexpected operation response")),
        // Somebody created it meanwhile: open theirs.
        Err(_) if exists(&path) => {
            return Ok(Reply::LiteratureNote {
                path,
                created: false,
            });
        }
        Err(e) => return Err(e),
    };
    let full = yantt_ops::Policy::load(host.root()).for_path(&path) == yantt_ops::Metadata::Full;
    let text = literature_text(&entry, &today(), full);
    let replace = Request::Replace {
        path: path.clone(),
        expect: hash,
        from_line: None,
        to_line: None,
        text,
    };
    crate::index_cmds::run_write(app, &host, &index, replace)?;
    Ok(Reply::LiteratureNote {
        path,
        created: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reveal::Runner;
    use serde_json::json;
    use std::time::Duration;
    use yantt_core_types::UiErrorKind;
    use yantt_zotero::mock::Mock;

    fn entry() -> Entry {
        Entry {
            citekey: "smith:2020".into(),
            title: "A \"quoted\" title: with colon".into(),
            authors: vec!["Ann Smith".into(), "Bob Jones".into()],
            short_authors: "Smith & Jones".into(),
            year: Some("2020".into()),
            ..Entry::default()
        }
    }

    #[test]
    fn note_names_are_safe() {
        assert_eq!(note_name("smith2020").as_deref(), Some("smith2020"));
        assert_eq!(note_name("a:b/c d").as_deref(), Some("a_b_c_d"));
        assert_eq!(note_name("../x").as_deref(), None);
        assert_eq!(note_name("  ").as_deref(), None);
    }

    #[test]
    fn literature_text_is_valid_frontmatter() {
        let t = literature_text(&entry(), "2030-01-02", true);
        assert!(t.starts_with("---\ntype: literature\ncitekey: \"smith:2020\"\n"));
        assert!(t.contains("title: \"A \\\"quoted\\\" title: with colon\"\n"));
        assert!(t.contains("authors:\n  - \"Ann Smith\"\n  - \"Bob Jones\"\n"));
        assert!(t.contains("year: \"2020\"\ncreated: 2030-01-02\n"));
        assert!(t.contains("Smith & Jones (2020), cite as [@smith:2020]"));
        let parsed =
            yantt_index::note::ParsedNote::new(VaultPath::from_rel("lit/x.md").unwrap(), &t);
        assert_eq!(parsed.frontmatter.meta.type_.as_deref(), Some("literature"));
    }

    #[test]
    fn literature_text_without_frontmatter_keeps_the_body() {
        let full = literature_text(&entry(), "2030-01-02", true);
        let bare = literature_text(&entry(), "2030-01-02", false);
        assert!(
            bare.starts_with("# A \"quoted\" title: with colon\n"),
            "{bare}"
        );
        assert!(full.ends_with(&bare));
    }

    struct Rec(Mutex<Vec<Vec<String>>>, Result<(), String>);
    impl Runner for Rec {
        fn run(&self, argv: &[String], _t: Duration) -> Result<(), String> {
            lock(&self.0).push(argv.to_vec());
            self.1.clone()
        }
    }

    struct Fx {
        _dir: tempfile::TempDir,
        root: PathBuf,
        app: Arc<AppState>,
        rec: Arc<Rec>,
    }

    fn fx(url: &str, extra: &str, opener: Result<(), String>) -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(
            cfg.join("config.toml"),
            format!("[zotero]\nurl = \"{url}\"\n{extra}"),
        )
        .unwrap();
        let vault = dir.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let app = AppState::with_config_dir(dir.path().join("state/state.json"), cfg);
        app.set_runtime_dir(None);
        app.set_cite_cache(Some(dir.path().join("cache.json")));
        let rec = Arc::new(Rec(Mutex::default(), opener));
        *lock(&app.opener) = rec.clone();
        crate::dispatch::dispatch(
            &app,
            Cmd::OpenVault {
                path: vault.display().to_string(),
            },
        )
        .unwrap();
        let root = vault.canonicalize().unwrap();
        Fx {
            _dir: dir,
            root,
            app,
            rec,
        }
    }

    fn zotero() -> Mock {
        Mock::start(|_, _, body| {
            let r = if body.contains("item.attachments") {
                if body.contains("nopdf") {
                    json!([{"open": "zotero://open-pdf/library/items/HTMLATT1", "path": "/x/s.html"}])
                } else {
                    json!([
                        {"open": "zotero://open-pdf/library/items/PDFATT001", "path": "/x/p.pdf"}
                    ])
                }
            } else {
                json!([
                    {"id": "http://zotero.org/users/1/items/ITEMKEY1", "citekey": "smith2020", "title": "Time-Sensitive Networking",
                     "author": [{"family": "Smith", "given": "Ann"}], "issued": {"date-parts": [[2020]]}},
                    {"id": 2, "citekey": "nopdf", "title": "Berkeley Packet Filters", "author": [{"family": "Doe", "given": "J"}], "issued": {"date-parts": [[1999]]}}
                ])
            };
            (
                200,
                json!({"jsonrpc": "2.0", "result": r}).to_string(),
                Duration::ZERO,
            )
        })
    }

    fn search(app: &AppState, q: &str) -> (Vec<String>, CiteSource, bool) {
        let Ok(Reply::CiteResults {
            items,
            source,
            offline,
            ..
        }) = crate::dispatch::dispatch(
            app,
            Cmd::CiteSearch {
                query: q.into(),
                limit: 10,
            },
        )
        else {
            panic!("no results")
        };
        (
            items.into_iter().map(|i| i.citekey).collect(),
            source,
            offline,
        )
    }

    #[test]
    fn typing_twenty_queries_makes_at_most_the_session_refresh() {
        let bulk = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let b2 = bulk.clone();
        let m = Mock::start(move |_, _, body| {
            if body.contains("\"params\":[\"\"]") {
                b2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            (
                200,
                json!({"jsonrpc": "2.0", "result": []}).to_string(),
                Duration::ZERO,
            )
        });
        let f = fx(&m.url, "", Ok(()));
        for i in 0..20 {
            search(&f.app, &format!("query{i}"));
        }
        std::thread::sleep(Duration::from_millis(300));
        for i in 20..40 {
            search(&f.app, &format!("query{i}"));
        }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(bulk.load(std::sync::atomic::Ordering::SeqCst), 1);
        // The explicit command fetches once more.
        crate::dispatch::dispatch(&f.app, Cmd::CiteRefreshLibrary).unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while bulk.load(std::sync::atomic::Ordering::SeqCst) < 2 {
            assert!(std::time::Instant::now() < end, "no explicit refresh");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn search_from_zotero_then_cache_and_fuzzy() {
        let m = zotero();
        let f = fx(&m.url, "", Ok(()));
        let (keys, src, off) = search(&f.app, "berkeley");
        assert_eq!(
            (keys, src, off),
            (vec!["nopdf".into()], CiteSource::Zotero, false)
        );
        let (keys, ..) = search(&f.app, "networking");
        assert_eq!(keys, ["smith2020"]);
        let Ok(Reply::CiteInfo { item: Some(i), .. }) = crate::dispatch::dispatch(
            &f.app,
            Cmd::CiteInfo {
                citekey: "smith2020".into(),
            },
        ) else {
            panic!()
        };
        assert_eq!(
            (
                i.short_authors.as_str(),
                i.year.as_deref(),
                i.key.as_deref()
            ),
            ("Smith", Some("2020"), Some("ITEMKEY1"))
        );
    }

    #[test]
    fn offline_uses_export_file() {
        let dead = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let dir = tempfile::tempdir().unwrap();
        let exp = dir.path().join("lib.json");
        std::fs::write(
            &exp,
            json!([{"id": "k1", "title": "Exported", "author": [{"family": "Roe"}]}]).to_string(),
        )
        .unwrap();
        let f = fx(
            &format!("http://127.0.0.1:{dead}"),
            &format!("export_path = \"{}\"\n", exp.display()),
            Ok(()),
        );
        // The first answer comes from the export file at once; the background attempt
        // to reach Zotero then marks the library offline.
        let first = search(&f.app, "roe");
        assert_eq!((first.0, first.1), (vec!["k1".into()], CiteSource::Export));
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !search(&f.app, "roe").2 {
            assert!(std::time::Instant::now() < end, "never reported offline");
            std::thread::sleep(Duration::from_millis(20));
        }
        let r = crate::dispatch::dispatch(
            &f.app,
            Cmd::CiteOpenPdf {
                citekey: "k1".into(),
            },
        );
        assert_eq!(r.unwrap_err().kind, UiErrorKind::Io);
        assert!(lock(&f.rec.0).is_empty());
    }

    #[test]
    fn missing_better_bibtex_is_reported_apart_from_offline() {
        let m = Mock::start(|_, _, _| (404, "No endpoint found".into(), Duration::ZERO));
        let f = fx(&m.url, "", Ok(()));
        let end = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let Ok(Reply::CiteResults {
                offline,
                bbt_missing,
                ..
            }) = crate::dispatch::dispatch(
                &f.app,
                Cmd::CiteSearch {
                    query: "x".into(),
                    limit: 10,
                },
            )
            else {
                panic!()
            };
            if offline {
                assert!(bbt_missing);
                break;
            }
            assert!(std::time::Instant::now() < end, "never reported offline");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn open_pdf_passes_one_argv_to_xdg_open() {
        let m = zotero();
        let f = fx(&m.url, "", Ok(()));
        crate::dispatch::dispatch(
            &f.app,
            Cmd::CiteOpenPdf {
                citekey: "smith2020".into(),
            },
        )
        .unwrap();
        assert_eq!(
            *lock(&f.rec.0),
            [["xdg-open", "zotero://open-pdf/library/items/PDFATT001"]]
        );
        let e = crate::dispatch::dispatch(
            &f.app,
            Cmd::CiteOpenPdf {
                citekey: "nopdf".into(),
            },
        )
        .unwrap_err();
        assert_eq!(e.kind, UiErrorKind::NotFound);
        assert_eq!(lock(&f.rec.0).len(), 1);
    }

    #[test]
    fn missing_xdg_open_is_an_error() {
        let m = zotero();
        let f = fx(
            &m.url,
            "",
            Err("xdg-open: No such file or directory (os error 2)".into()),
        );
        let e = crate::dispatch::dispatch(
            &f.app,
            Cmd::CiteOpenPdf {
                citekey: "smith2020".into(),
            },
        )
        .unwrap_err();
        assert_eq!(e.kind, UiErrorKind::Command);
        assert!(
            e.message.contains("xdg-open is not installed"),
            "{}",
            e.message
        );
    }

    #[test]
    fn literature_note_is_created_once_and_never_overwritten() {
        let m = zotero();
        let f = fx(&m.url, "literature_dir = \"refs/lit\"\n", Ok(()));
        f.app
            .index_host()
            .unwrap()
            .wait_index(Duration::from_secs(20))
            .expect("index");
        search(&f.app, "");
        let run = || {
            crate::dispatch::dispatch(
                &f.app,
                Cmd::CiteLiteratureNote {
                    citekey: "smith2020".into(),
                },
            )
        };
        let Ok(Reply::LiteratureNote { path, created }) = run() else {
            panic!("no note")
        };
        assert_eq!((path.as_str(), created), ("refs/lit/smith2020.md", true));
        let file = f.root.join("refs/lit/smith2020.md");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.starts_with(
                "---\ntype: literature\ncitekey: smith2020\ntitle: \"Time-Sensitive Networking\"\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("  - \"Ann Smith\"")
                && text.contains("year: \"2020\"")
                && text.contains("[@smith2020]")
        );
        std::fs::write(&file, "mine\n").unwrap();
        let Ok(Reply::LiteratureNote { created, .. }) = run() else {
            panic!()
        };
        assert!(!created);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
        let e = crate::dispatch::dispatch(
            &f.app,
            Cmd::CiteLiteratureNote {
                citekey: "zzz".into(),
            },
        )
        .unwrap_err();
        assert_eq!(e.kind, UiErrorKind::NotFound);
        let e = crate::dispatch::dispatch(
            &f.app,
            Cmd::CiteLiteratureNote {
                citekey: "../x".into(),
            },
        )
        .unwrap_err();
        assert_eq!(e.kind, UiErrorKind::InvalidPath);
    }

    #[test]
    fn literature_notes_have_no_frontmatter_where_metadata_is_not_full() {
        let m = zotero();
        let f = fx(&m.url, "literature_dir = \"paper/lit\"\n", Ok(()));
        std::fs::write(
            f.root.join(".notes.toml"),
            "[[repo]]\npath = \"paper\"\nmode = \"shared\"\nkind = \"overleaf\"\n",
        )
        .unwrap();
        f.app
            .index_host()
            .unwrap()
            .wait_index(Duration::from_secs(20))
            .expect("index");
        search(&f.app, "");
        let r = crate::dispatch::dispatch(
            &f.app,
            Cmd::CiteLiteratureNote {
                citekey: "smith2020".into(),
            },
        );
        let Ok(Reply::LiteratureNote { created: true, .. }) = r else {
            panic!("{r:?}")
        };
        let text = std::fs::read_to_string(f.root.join("paper/lit/smith2020.md")).unwrap();
        assert!(
            text.starts_with("# Time-Sensitive Networking\n") && text.contains("[@smith2020]"),
            "{text}"
        );
    }
}
