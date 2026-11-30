use super::*;
use crate::dispatch::dispatch;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use yantt_core_types::Cmd;
use yantt_zotero::mock::Mock;

struct Fx {
    _d: tempfile::TempDir,
    root: PathBuf,
    app: Arc<AppState>,
}

fn fx(zotero_url: &str, extra: &str) -> Fx {
    let d = tempfile::tempdir().unwrap();
    let cfg = d.path().join("cfg");
    std::fs::create_dir(&cfg).unwrap();
    std::fs::write(
        cfg.join("config.toml"),
        format!("[zotero]\nurl = \"{zotero_url}\"\n{extra}"),
    )
    .unwrap();
    let vault = d.path().join("v");
    std::fs::create_dir_all(vault.join("papers")).unwrap();
    std::fs::write(
        vault.join("a.md"),
        "# A\n\nSee [@smith2020; @ghost] and @doe1999.\n",
    )
    .unwrap();
    std::fs::write(
        vault.join("papers/b.md"),
        "# B\n\nOnly @doe1999 and `@code`.\n",
    )
    .unwrap();
    std::fs::write(vault.join("papers/c.md"), "# C\n\nNothing cited.\n").unwrap();
    let app = AppState::with_config_dir(d.path().join("state/state.json"), cfg);
    app.set_runtime_dir(None);
    app.set_cite_cache(Some(d.path().join("cache.json")));
    dispatch(
        &app,
        Cmd::OpenVault {
            path: vault.display().to_string(),
        },
    )
    .unwrap();
    app.index_host()
        .unwrap()
        .wait_index(Duration::from_secs(20))
        .expect("index");
    Fx {
        root: vault.canonicalize().unwrap(),
        _d: d,
        app,
    }
}

fn bbt(requests: Arc<Mutex<Vec<Value>>>) -> Mock {
    Mock::start(move |_, _, body| {
        let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        requests.lock().unwrap().push(v.clone());
        let keys: Vec<String> = v["params"][0]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|k| k.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let unknown: Vec<&String> = keys
            .iter()
            .filter(|k| !["smith2020", "doe1999"].contains(&k.as_str()))
            .collect();
        let reply = if v["method"] != "item.export" {
            json!({"jsonrpc": "2.0", "result": []})
        } else if unknown.is_empty() {
            let text: String = keys
                .iter()
                .map(|k| format!("@article{{{k},\n  title = {{T {k}}},\n}}\n\n"))
                .collect();
            json!({"jsonrpc": "2.0", "result": text})
        } else {
            let list = unknown
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            json!({"jsonrpc": "2.0", "error": {"code": -32602, "message": format!("not found: {list}")}})
        };
        (200, reply.to_string(), Duration::ZERO)
    })
}

fn export(f: &Fx, scope: &str, target: &str) -> Result<BibExported, UiError> {
    match dispatch(
        &f.app,
        Cmd::ExportBib {
            scope: VaultPath::from_rel(scope).unwrap(),
            target: VaultPath::from_rel(target).unwrap(),
        },
    )? {
        Reply::BibExported { result } => Ok(result),
        r => panic!("{r:?}"),
    }
}

#[test]
fn note_export_reports_missing_keys_and_uses_the_guid() {
    let reqs = Arc::new(Mutex::new(Vec::new()));
    let m = bbt(Arc::clone(&reqs));
    let f = fx(&m.url, "");
    let r = export(&f, "a.md", "refs.bib").unwrap();
    assert_eq!(
        (r.written, r.missing.as_slice()),
        (2, ["ghost".to_owned()].as_slice())
    );
    let bib = std::fs::read_to_string(f.root.join("refs.bib")).unwrap();
    assert!(bib.contains("@article{smith2020,") && bib.contains("@article{doe1999,"));
    assert!(!bib.contains("ghost"));
    let reqs = reqs.lock().unwrap();
    // First try with all three keys (sorted), then without the unknown one.
    assert_eq!(
        reqs[0]["params"][0],
        json!(["doe1999", "ghost", "smith2020"])
    );
    assert_eq!(reqs[0]["params"][1], BETTER_BIBLATEX_GUID);
    assert_eq!(reqs[1]["params"][0], json!(["doe1999", "smith2020"]));
}

#[test]
fn folder_export_replaces_an_existing_file_and_ignores_code() {
    let reqs = Arc::new(Mutex::new(Vec::new()));
    let m = bbt(Arc::clone(&reqs));
    let f = fx(&m.url, "");
    std::fs::write(f.root.join("papers/refs.bib"), "old\n").unwrap();
    let r = export(&f, "papers", "papers/refs.bib").unwrap();
    assert_eq!((r.written, r.missing.len()), (1, 0));
    let bib = std::fs::read_to_string(f.root.join("papers/refs.bib")).unwrap();
    assert!(bib.starts_with("@article{doe1999,") && !bib.contains("old"));
    assert_eq!(reqs.lock().unwrap()[0]["params"][0], json!(["doe1999"]));
}

#[test]
fn offline_filters_the_bibtex_export_file() {
    let dead = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let d = tempfile::tempdir().unwrap();
    let exp = d.path().join("lib.bib");
    std::fs::write(
        &exp,
        "@comment{x}\n@article{smith2020,\n  title = {A {Nested} \"Title\"},\n  note = {has } brace {x}},\n}\n\n@book{other,\n  title = {O},\n}\n\n@article{doe1999,\n  title = {D},\n}\n",
    )
    .unwrap();
    let f = fx(
        &format!("http://127.0.0.1:{dead}"),
        &format!("export_path = \"{}\"\n", exp.display()),
    );
    let r = export(&f, "a.md", "out.bib").unwrap();
    assert_eq!(
        (r.written, r.missing.as_slice()),
        (2, ["ghost".to_owned()].as_slice())
    );
    let bib = std::fs::read_to_string(f.root.join("out.bib")).unwrap();
    assert!(bib.contains("A {Nested}") && bib.contains("has } brace") && !bib.contains("@book"));
}

#[test]
fn offline_without_a_file_and_bad_requests_fail() {
    let dead = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let f = fx(&format!("http://127.0.0.1:{dead}"), "");
    let e = export(&f, "a.md", "out.bib").unwrap_err();
    assert!(e.message.contains("export_path"), "{e:?}");
    // Readable: Zotero's state in words, no operating-system text.
    assert!(e.message.starts_with("Zotero is not reachable"), "{e:?}");
    assert!(
        !e.message.contains("os error") && !e.message.contains("io:"),
        "{e:?}"
    );
    assert_eq!(
        export(&f, "a.md", "out.txt").unwrap_err().kind,
        UiErrorKind::InvalidPath
    );
    assert_eq!(
        export(&f, "papers/c.md", "out.bib").unwrap_err().kind,
        UiErrorKind::NotFound
    );
    assert!(!f.root.join("out.bib").exists());
}

#[test]
fn bib_blocks_split() {
    let t = "@string{x = {y}}\n@article{a,\n title={q}}\n  @book{b,t={ {z} }}\ntext @inline{no, not at line start}\n";
    let b = bib_blocks(t);
    assert_eq!(
        b.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert!(b[1].1.ends_with("}}"));
}

#[test]
fn unknown_keys_in_the_final_round_are_missing_not_a_fallback() {
    // Zotero reports one unknown key per round, so the last round still reports one.
    let n = Arc::new(Mutex::new(0usize));
    let m = Mock::start(move |_, _, body| {
        let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let keys: Vec<String> = v["params"][0]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|k| k.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let mut c = n.lock().unwrap();
        *c += 1;
        let reply = if v["method"] != "item.export" {
            json!({"jsonrpc": "2.0", "result": []})
        } else {
            json!({"jsonrpc": "2.0", "error": {"code": -32602, "message": format!("not found: {}", keys[0])}})
        };
        (200, reply.to_string(), Duration::ZERO)
    });
    let f = fx(&m.url, "");
    let r = export(&f, "a.md", "refs.bib").unwrap();
    assert_eq!(r.written, 0);
    assert_eq!(r.missing, ["doe1999", "ghost", "smith2020"]);
}

#[test]
fn an_unreadable_export_file_is_explained_without_os_text() {
    let dead = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let f = fx(
        &format!("http://127.0.0.1:{dead}"),
        "export_path = \"/nonexistent/lib.bib\"\n",
    );
    let e = export(&f, "a.md", "out.bib").unwrap_err();
    assert!(e.message.contains("does not exist"), "{e:?}");
    assert!(!e.message.contains("os error"), "{e:?}");
}
