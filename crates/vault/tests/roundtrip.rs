use tempfile::TempDir;
use yantt_core_types::{ContentHash, Eol, VaultPath};
use yantt_vault::fs::RealFs;
use yantt_vault::{SaveOutcome, SaveRequest, Vault, VaultError};

fn req(version: u64, base: ContentHash, text: &str) -> SaveRequest<'_> {
    SaveRequest {
        version,
        base,
        text,
        force: false,
    }
}

fn corpus() -> Vec<(&'static str, Vec<u8>)> {
    let mut big = String::new();
    for i in 0..5000 {
        big.push_str(&format!("line {i}\n"));
    }
    vec![
        ("lf", b"a\nb\nc\n".to_vec()),
        ("crlf", b"a\r\nb\r\nc\r\n".to_vec()),
        ("cr", b"a\rb\rc\r".to_vec()),
        ("mixed", b"a\nb\r\nc\rd\n".to_vec()),
        ("bom_lf", b"\xEF\xBB\xBFa\nb\n".to_vec()),
        ("bom_crlf", b"\xEF\xBB\xBFa\r\nb\r\n".to_vec()),
        ("no_final_newline", b"a\nb".to_vec()),
        ("empty", Vec::new()),
        ("only_nl", b"\n".to_vec()),
        ("non_ascii", "Grüße ✓ 日本\n".as_bytes().to_vec()),
        ("trailing_ws", b"a  \nb\t\n \t \n".to_vec()),
        ("big", big.into_bytes()),
        ("cr_cr_lf", b"a\r\r\nb\n".to_vec()),
    ]
}

fn setup(name: &str, bytes: &[u8]) -> (TempDir, Vault<RealFs>, VaultPath) {
    let d = TempDir::new().unwrap();
    std::fs::write(d.path().join(name), bytes).unwrap();
    let v = Vault::new(d.path().to_path_buf(), RealFs);
    let p = VaultPath::from_rel(name).unwrap();
    (d, v, p)
}

#[test]
fn corpus_round_trips_byte_exact() {
    for (name, bytes) in corpus() {
        let file = format!("{name}.md");
        let (d, mut v, p) = setup(&file, &bytes);
        let o = v.open(&p).unwrap();
        assert_eq!(o.hash, ContentHash::of(&bytes), "{name}");
        assert_eq!(o.meta.bom, bytes.starts_with(b"\xEF\xBB\xBF"), "{name}");
        let want_eol = match name {
            "crlf" | "bom_crlf" => Eol::Crlf,
            "cr" => Eol::Cr,
            "mixed" | "cr_cr_lf" => Eol::Mixed,
            _ => Eol::Lf,
        };
        assert_eq!(o.meta.eol, want_eol, "{name}");
        assert!(!o.text.starts_with('\u{feff}'), "{name}");
        let r = v.save(o.id, req(1, o.hash, &o.text)).unwrap();
        assert!(matches!(r, SaveOutcome::Saved { .. }), "{name}");
        assert_eq!(
            std::fs::read(d.path().join(&file)).unwrap(),
            bytes,
            "{name}"
        );
    }
}

#[test]
fn crlf_edit_line_two() {
    let (d, mut v, p) = setup("a.md", b"one\r\ntwo\r\nthree\r\n");
    let o = v.open(&p).unwrap();
    let sep = o.meta.eol.separator();
    let mut lines: Vec<String> = o.text.split(sep).map(str::to_owned).collect();
    lines[1].insert(0, 'X');
    let text = lines.join(sep);
    v.save(o.id, req(1, o.hash, &text)).unwrap();
    assert_eq!(
        std::fs::read(d.path().join("a.md")).unwrap(),
        b"one\r\nXtwo\r\nthree\r\n"
    );
}

#[test]
fn mixed_edit_changes_one_byte() {
    let orig = b"aaa\nbbb\r\nccc\rddd\n".to_vec();
    let (d, mut v, p) = setup("a.md", &orig);
    let o = v.open(&p).unwrap();
    let mut text = o.text.clone();
    text.insert(text.find("bbb").unwrap() + 1, 'X');
    v.save(o.id, req(1, o.hash, &text)).unwrap();
    let got = std::fs::read(d.path().join("a.md")).unwrap();
    let mut want = orig.clone();
    want.insert(5, b'X');
    assert_eq!(got, want);
}

#[test]
fn bom_edit_at_start() {
    let (d, mut v, p) = setup("a.md", b"\xEF\xBB\xBFhello\n");
    let o = v.open(&p).unwrap();
    v.save(o.id, req(1, o.hash, &format!("X{}", o.text)))
        .unwrap();
    assert_eq!(
        std::fs::read(d.path().join("a.md")).unwrap(),
        b"\xEF\xBB\xBFXhello\n"
    );
}

#[test]
fn external_change_conflicts() {
    let (d, mut v, p) = setup("a.md", b"orig\n");
    let o = v.open(&p).unwrap();
    std::fs::write(d.path().join("a.md"), b"external\n").unwrap();
    let r = v.save(o.id, req(1, o.hash, "mine\n")).unwrap();
    let disk = ContentHash::of(b"external\n");
    assert!(
        matches!(&r, SaveOutcome::Conflict { disk: d, disk_text: Some(t), .. } if *d == disk && t == "external\n")
    );
    assert_eq!(
        v.doc(o.id).map(|d| d.disk()),
        Some(ContentHash::of(b"orig\n"))
    );
    assert_eq!(std::fs::read(d.path().join("a.md")).unwrap(), b"external\n");
    let r = v.save(o.id, req(2, o.hash, "mine2\n")).unwrap();
    assert!(
        matches!(&r, SaveOutcome::Conflict { disk: d, disk_text: Some(t), .. } if *d == disk && t == "external\n")
    );
    assert_eq!(std::fs::read(d.path().join("a.md")).unwrap(), b"external\n");
}

#[test]
fn stale_version_rejected() {
    let (d, mut v, p) = setup("a.md", b"orig\n");
    let o = v.open(&p).unwrap();
    v.save(o.id, req(2, o.hash, "two\n")).unwrap();
    let e = v.save(o.id, req(1, o.hash, "one\n")).unwrap_err();
    assert!(matches!(e, VaultError::StaleVersion(..)));
    assert_eq!(std::fs::read(d.path().join("a.md")).unwrap(), b"two\n");
}

#[test]
fn non_utf8_not_opened() {
    let bytes = [0xff, 0xfe, 0x00];
    let (d, mut v, p) = setup("a.md", &bytes);
    assert!(matches!(v.open(&p), Err(VaultError::NotUtf8(_))));
    assert_eq!(std::fs::read(d.path().join("a.md")).unwrap(), bytes);
}

#[test]
fn deleted_file_is_recreated() {
    let (d, mut v, p) = setup("a.md", b"orig\n");
    let o = v.open(&p).unwrap();
    std::fs::remove_file(d.path().join("a.md")).unwrap();
    let r = v.save(o.id, req(1, o.hash, "back\n")).unwrap();
    assert!(matches!(r, SaveOutcome::Saved { .. }));
    assert_eq!(std::fs::read(d.path().join("a.md")).unwrap(), b"back\n");
}
