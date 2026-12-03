//! Client and library against a mock server on an ephemeral port (never a real Zotero).

use serde_json::json;
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use yantt_zotero::mock::Mock;
use yantt_zotero::{Client, Library, LibraryConfig, Source, ZError};

const RPC: &str = "/better-bibtex/json-rpc";

fn rpc_ok(result: serde_json::Value) -> (u16, String, Duration) {
    (
        200,
        json!({"jsonrpc": "2.0", "id": null, "result": result}).to_string(),
        Duration::ZERO,
    )
}

fn items() -> serde_json::Value {
    json!([
        {"id": "http://zotero.org/users/1/items/ABCD1234", "citekey": "smith2020tsn", "title": "Time-Sensitive Networking in Practice",
         "author": [{"family": "Smith", "given": "Ann"}, {"family": "Jones", "given": "Bob"}, {"family": "Lee"}],
         "issued": {"date-parts": [[2020, 5]]}, "library": "My Library", "unknownField": [1, 2, 3]},
        {"id": 7, "citekey": "doe1999ebpf", "title": "Extended Berkeley Packet Filters", "author": [{"literal": "Doe Corp"}], "issued": {"raw": "March 1999"}},
        {"id": 8, "citekey": "", "title": "No key"},
        "garbage"
    ])
}

fn client(m: &Mock) -> Client {
    Client::with_timeouts(
        &m.url,
        Duration::from_millis(300),
        Duration::from_millis(600),
    )
}

fn cfg(m: &Mock, dir: &std::path::Path) -> LibraryConfig {
    let mut c = LibraryConfig::new(&m.url, None);
    c.cache_path = Some(dir.join("cache/zotero.json"));
    c.timeout = Duration::from_millis(300);
    c.bulk_timeout = Duration::from_millis(600);
    c
}

#[test]
fn search_parses_items_and_sends_json_rpc() {
    let seen = Arc::new(std::sync::Mutex::new(String::new()));
    let s2 = seen.clone();
    let m = Mock::start(move |method, path, body| {
        assert_eq!((method, path), ("POST", RPC));
        *s2.lock().unwrap() = body.to_owned();
        rpc_ok(items())
    });
    let e = client(&m).search("tsn").unwrap();
    let sent: serde_json::Value = serde_json::from_str(&seen.lock().unwrap()).unwrap();
    assert_eq!(
        sent,
        json!({"jsonrpc": "2.0", "method": "item.search", "params": ["tsn"]})
    );
    assert_eq!(e.len(), 2);
    assert_eq!(e[0].citekey, "smith2020tsn");
    assert_eq!(e[0].short_authors, "Smith et al.");
    assert_eq!(e[0].authors, ["Ann Smith", "Bob Jones", "Lee"]);
    assert_eq!(e[0].year.as_deref(), Some("2020"));
    assert_eq!(e[0].key.as_deref(), Some("ABCD1234"));
    assert_eq!(e[1].year.as_deref(), Some("1999"));
    assert_eq!(e[1].short_authors, "Doe Corp");
}

#[test]
fn ping_and_attachments() {
    let m = Mock::start(|method, path, _| match (method, path) {
        ("GET", "/connector/ping") => {
            (200, "<html>Zotero is running</html>".into(), Duration::ZERO)
        }
        ("POST", RPC) => rpc_ok(json!([
            {"open": "zotero://open-pdf/library/items/ATTACH01", "path": "/home/u/Zotero/storage/ATTACH01/p.pdf", "annotations": []},
            {"open": "zotero://open-pdf/library/items/ATTACH02", "path": "/home/u/s/notes.html"},
            {"open": "zotero://open-pdf/groups/55/items/GRPATT03", "path": null}
        ])),
        _ => (404, String::new(), Duration::ZERO),
    });
    let c = client(&m);
    assert!(c.ping());
    let a = c.attachments("smith2020tsn").unwrap();
    assert_eq!(a.len(), 3);
    assert_eq!(a[0].key, "ATTACH01");
    assert!(a[0].is_pdf() && !a[1].is_pdf());
    assert_eq!(
        a[2].open_uri(Some(3)).unwrap(),
        "zotero://open-pdf/groups/55/items/GRPATT03?page=3"
    );
    assert_eq!(
        a[0].open_uri(None).unwrap(),
        "zotero://open-pdf/library/items/ATTACH01"
    );
    let lib = Library::new(cfg(&m, tempfile::tempdir().unwrap().path()));
    assert_eq!(lib.pdf_attachments("x").unwrap().len(), 2);
}

#[test]
fn rpc_error_and_http_errors() {
    let m = Mock::start(|_, _, _| {
        (
            200,
            json!({"jsonrpc": "2.0", "error": {"code": -32602, "message": "no such key"}})
                .to_string(),
            Duration::ZERO,
        )
    });
    assert_eq!(
        client(&m).attachments("zz"),
        Err(ZError::Rpc {
            code: -32602,
            message: "no such key".into()
        })
    );
    let m = Mock::start(|_, _, _| (404, String::new(), Duration::ZERO));
    assert_eq!(client(&m).search("x"), Err(ZError::Http(404)));
    assert!(!client(&m).ping());
}

#[test]
fn timeout_is_reported_quickly() {
    let m = Mock::start(|_, _, _| (200, "{}".into(), Duration::from_secs(3)));
    let t = std::time::Instant::now();
    assert_eq!(client(&m).search("x"), Err(ZError::Timeout));
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn malformed_json_is_a_protocol_error() {
    for body in ["not json", "{\"jsonrpc\":\"2.0\"}", "{\"result\": 5}"] {
        let m = Mock::start(move |_, _, _| (200, body.to_owned(), Duration::ZERO));
        assert!(
            matches!(client(&m).search("x"), Err(ZError::Protocol(_))),
            "{body}"
        );
    }
}

#[test]
fn unreachable_server() {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let c = Client::with_timeouts(
        &format!("http://127.0.0.1:{port}"),
        Duration::from_millis(300),
        Duration::from_millis(300),
    );
    assert!(matches!(c.search("x"), Err(ZError::Unreachable(_))));
    assert!(!c.ping());
}

#[test]
fn refresh_fills_cache_and_cache_serves_next_start_offline() {
    let dir = tempfile::tempdir().unwrap();
    let m = Mock::start(|_, _, _| rpc_ok(items()));
    let lib = Library::new(cfg(&m, dir.path()));
    assert!(!lib.has_data());
    assert_eq!(lib.refresh().unwrap(), 2);
    let a = lib.query("berkeley", 10);
    assert_eq!(
        (a.source, a.offline, a.entries.len()),
        (Source::Zotero, false, 1)
    );
    assert_eq!(a.entries[0].citekey, "doe1999ebpf");

    // A new process: server gone, only the cache file is left.
    let dead = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let lib2 = Library::new(cfg(
        &Mock {
            url: format!("http://127.0.0.1:{dead}"),
            hits: Arc::default(),
        },
        dir.path(),
    ));
    let a = lib2.query("tsn", 10);
    assert_eq!((a.source, a.entries.len()), (Source::Cache, 1));
    assert!(lib2.refresh().is_err());
    let a = lib2.query("tsn", 10);
    assert!(a.offline);
    assert_eq!(a.source, Source::Cache);
    assert_eq!(
        lib2.lookup("smith2020tsn").unwrap().title,
        "Time-Sensitive Networking in Practice"
    );
}

#[test]
fn cache_hit_needs_no_request_and_refresh_is_throttled() {
    let dir = tempfile::tempdir().unwrap();
    let m = Mock::start(|_, _, _| rpc_ok(items()));
    Library::new(cfg(&m, dir.path())).refresh().unwrap();
    let before = m.hits.load(Ordering::SeqCst);
    let lib = Arc::new(Library::new(cfg(&m, dir.path())));
    assert_eq!(lib.query("smith", 5).entries.len(), 1);
    assert_eq!(m.hits.load(Ordering::SeqCst), before);
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(lib.refresh_once(move |ok| tx.send(ok).unwrap()));
    assert!(rx.recv_timeout(Duration::from_secs(3)).unwrap());
    assert!(!lib.refresh_once(|_| {}), "once per session");
    assert_eq!(m.hits.load(Ordering::SeqCst), before + 1);
    assert_eq!(lib.query("", 5).source, Source::Zotero);
}

#[test]
fn offline_fallback_from_export_files() {
    let dir = tempfile::tempdir().unwrap();
    let dead = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let dead = Mock {
        url: format!("http://127.0.0.1:{dead}"),
        hits: Arc::default(),
    };
    // CSL-JSON
    let csl = dir.path().join("lib.json");
    std::fs::write(&csl, json!([{"id": "key1", "title": "A Title", "author": [{"family": "Doe", "given": "J."}], "issued": {"date-parts": [["2001"]]}}]).to_string()).unwrap();
    let mut c = cfg(&dead, &dir.path().join("c1"));
    c.export_path = Some(csl);
    let lib = Library::new(c);
    let a = lib.query("doe", 5);
    assert_eq!(
        (
            a.source,
            a.entries[0].citekey.as_str(),
            a.entries[0].year.as_deref()
        ),
        (Source::Export, "key1", Some("2001"))
    );
    assert!(lib.refresh().is_err());
    assert!(lib.query("doe", 5).offline);
    // BibTeX
    let bib = dir.path().join("lib.bib");
    std::fs::write(&bib, "@comment{x}\n@article{Smith:2020a,\n  author = {Smith, Ann and Jones, Bob and {ACME Labs}},\n  title = {Deep {TSN} \\& more},\n  year = 2020,\n  journal = \"J\",\n}\n@book{b2, author = \"Plain Name\", title = \"T\", date = {2019-04-01}}\n@string{x = \"y\"}\n").unwrap();
    let mut c = cfg(&dead, &dir.path().join("c2"));
    c.export_path = Some(bib);
    let e = Library::new(c).query("", 10).entries;
    assert_eq!(e.len(), 2);
    assert_eq!(e[0].citekey, "Smith:2020a");
    assert_eq!(e[0].title, "Deep TSN & more");
    assert_eq!(e[0].authors, ["Ann Smith", "Bob Jones", "ACME Labs"]);
    assert_eq!(e[0].short_authors, "Smith et al.");
    assert_eq!(e[0].year.as_deref(), Some("2020"));
    assert_eq!(
        (e[1].short_authors.as_str(), e[1].year.as_deref()),
        ("Name", Some("2019"))
    );
}

#[test]
fn fuzzy_ranks_and_limits() {
    let mk = |k: &str, t: &str| yantt_zotero::Entry {
        citekey: k.into(),
        title: t.into(),
        ..Default::default()
    };
    let v = vec![
        mk("a1", "Networks of time"),
        mk("b2", "Time-sensitive networking"),
        mk("c3", "Cooking"),
    ];
    let r = yantt_zotero::fuzzy(&v, "tsn", 5);
    assert_eq!(r.first().map(|e| e.citekey.as_str()), Some("b2"));
    assert!(r.iter().all(|e| e.citekey != "c3"));
    assert_eq!(yantt_zotero::fuzzy(&v, "", 2).len(), 2);
    assert!(yantt_zotero::fuzzy(&v, "zzzzq", 5).is_empty());
}

#[test]
fn corrupt_cache_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let m = Mock::start(|_, _, _| rpc_ok(items()));
    let c = cfg(&m, dir.path());
    std::fs::create_dir_all(dir.path().join("cache")).unwrap();
    std::fs::write(c.cache_path.as_ref().unwrap(), "{broken").unwrap();
    let lib = Library::new(c);
    assert!(!lib.has_data());
    assert_eq!(lib.refresh().unwrap(), 2);
}

/// A mock that counts full-library requests (`item.search` with `""`) and per-query ones.
fn counting(
    bulk_delay: Duration,
) -> (
    Mock,
    Arc<std::sync::atomic::AtomicUsize>,
    Arc<std::sync::Mutex<Vec<String>>>,
) {
    let bulk = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let queries = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (b2, q2) = (bulk.clone(), queries.clone());
    let m = Mock::start(move |_, _, body| {
        let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
        let q = v["params"][0].as_str().unwrap_or("?").to_owned();
        if q.is_empty() {
            b2.fetch_add(1, Ordering::SeqCst);
            let (st, out, _) = rpc_ok(items());
            return (st, out, bulk_delay);
        }
        q2.lock().unwrap().push(q);
        rpc_ok(items())
    });
    (m, bulk, queries)
}

#[test]
fn typing_queries_never_asks_for_the_whole_library() {
    let dir = tempfile::tempdir().unwrap();
    let (m, bulk, queries) = counting(Duration::ZERO);
    let lib = Library::new(cfg(&m, dir.path()));
    for i in 0..20 {
        let q = format!("q{i}");
        let a = lib.search(&q, 5);
        assert!(!a.offline);
    }
    assert_eq!(
        bulk.load(Ordering::SeqCst),
        0,
        "no full refresh while typing"
    );
    assert_eq!(queries.lock().unwrap().len(), 20);
    // The hits of the live queries are known now.
    assert!(lib.lookup("smith2020tsn").is_some());
    // An empty query is answered locally.
    let _ = lib.search("", 5);
    assert_eq!(m.hits.load(Ordering::SeqCst), 20);
}

#[test]
fn bulk_timeout_pauses_automatic_refreshes() {
    let dir = tempfile::tempdir().unwrap();
    let (m, bulk, _) = counting(Duration::from_millis(1500));
    let lib = Arc::new(Library::new(cfg(&m, dir.path())));
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(lib.refresh_once(move |ok| tx.send(ok).unwrap()));
    assert!(
        !rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        "timed out"
    );
    assert!(lib.bulk_paused());
    assert_eq!(bulk.load(Ordering::SeqCst), 1);
    // No retry: not by the session refresh, not by searching.
    assert!(!lib.refresh_once(|_| {}));
    let _ = lib.search("abc", 5);
    assert_eq!(bulk.load(Ordering::SeqCst), 1);
    // The user's explicit request goes through and ends the pause.
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(lib.refresh_now(move |ok| tx.send(ok).unwrap()));
    let _ = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(bulk.load(Ordering::SeqCst), 2);
}

#[test]
fn probe_tells_a_missing_better_bibtex_from_a_stopped_zotero() {
    use yantt_zotero::Probe;
    let ping = |p: &str| p == "/connector/ping";
    // Zotero runs, the Better BibTeX endpoint answers "No endpoint found".
    let m = Mock::start(move |_, path, _| {
        if ping(path) {
            (200, "ok".into(), Duration::ZERO)
        } else {
            (404, "No endpoint found".into(), Duration::ZERO)
        }
    });
    assert_eq!(client(&m).probe(), Probe::BbtMissing);
    // Both answer; an RPC error still proves the endpoint exists.
    let m = Mock::start(move |_, path, _| {
        if ping(path) {
            (200, "ok".into(), Duration::ZERO)
        } else {
            (
                200,
                json!({"jsonrpc": "2.0", "error": {"code": -32601, "message": "no method"}})
                    .to_string(),
                Duration::ZERO,
            )
        }
    });
    assert_eq!(client(&m).probe(), Probe::Ready);
    // Nothing listens.
    let dead = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", dead.local_addr().unwrap());
    drop(dead);
    assert_eq!(Client::new(&url).probe(), Probe::Down);
}

#[test]
fn a_404_of_the_endpoint_marks_the_library_bbt_missing() {
    let m = Mock::start(|_, _, _| (404, "No endpoint found".into(), Duration::ZERO));
    let lib = Library::new(cfg(&m, tempfile::tempdir().unwrap().path()));
    assert!(lib.refresh().is_err());
    let a = lib.query("", 0);
    assert!(a.offline && a.bbt_missing);
}

/// Zotero started late: the session refresh and a live query fail, "Refresh
/// Library" ends the live back-off at once, and a live query that works again
/// lets the session refresh run once more.
#[test]
fn a_zotero_started_late_is_picked_up() {
    let dir = tempfile::tempdir().unwrap();
    let up = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let bulk = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (u2, b2) = (up.clone(), bulk.clone());
    let m = Mock::start(move |_, _, body| {
        if !u2.load(Ordering::SeqCst) {
            return (503, String::new(), Duration::ZERO);
        }
        let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
        if v["params"][0].as_str() == Some("") {
            b2.fetch_add(1, Ordering::SeqCst);
        }
        rpc_ok(items())
    });
    let lib = Arc::new(Library::new(cfg(&m, dir.path())));
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(lib.refresh_once(move |ok| tx.send(ok).unwrap()));
    assert!(!rx.recv_timeout(Duration::from_secs(5)).unwrap());
    assert!(lib.search("smith", 5).offline);
    up.store(true, Ordering::SeqCst);
    // Still within the back-off: no request.
    assert!(lib.search("smith", 5).offline);
    // A refresh failing while Zotero is down again still ends the back-off.
    up.store(false, Ordering::SeqCst);
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(lib.refresh_now(move |ok| tx.send(ok).unwrap()));
    assert!(!rx.recv_timeout(Duration::from_secs(5)).unwrap());
    up.store(true, Ordering::SeqCst);
    let a = lib.search("smith", 5);
    assert!(!a.offline);
    // The full library is fetched again once.
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(lib.refresh_once(move |ok| tx.send(ok).unwrap()));
    assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
    assert_eq!(bulk.load(Ordering::SeqCst), 1);
    assert!(!lib.refresh_once(|_| {}));
}

/// "Refresh Library" while a slow full refresh still runs: no second refresh, but
/// the next query asks Zotero again.
#[test]
fn reconnect_during_a_refresh_ends_the_live_back_off() {
    let dir = tempfile::tempdir().unwrap();
    let up = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let u2 = up.clone();
    let m = Mock::start(move |_, _, body| {
        let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
        if v["params"][0].as_str() == Some("") {
            let (st, out, _) = rpc_ok(items());
            return (st, out, Duration::from_millis(400));
        }
        if !u2.load(Ordering::SeqCst) {
            return (503, String::new(), Duration::ZERO);
        }
        rpc_ok(items())
    });
    let lib = Arc::new(Library::new(cfg(&m, dir.path())));
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(lib.refresh_once(move |ok| tx.send(ok).unwrap()));
    assert!(lib.search("smith", 5).offline);
    up.store(true, Ordering::SeqCst);
    assert!(!lib.refresh_now(|_| {}), "one refresh at a time");
    assert!(!lib.search("smith", 5).offline);
    let _ = rx.recv_timeout(Duration::from_secs(5)).unwrap();
}
