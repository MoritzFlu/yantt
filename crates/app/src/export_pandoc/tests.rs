use super::*;
use crate::dispatch::dispatch;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use yantt_core_types::Cmd;
use yantt_zotero::mock::Mock;

struct Fx {
    d: tempfile::TempDir,
    root: PathBuf,
    app: Arc<AppState>,
    events: Arc<Mutex<Vec<CoreEvent>>>,
}

const FAKE: &str = "#!/bin/sh\n{ for a in \"$@\"; do echo \"$a\"; done; echo \"CWD:$(pwd)\"; } > \"$(dirname \"$0\")/argv.txt\"\nfor a in \"$@\"; do case \"$a\" in --output=*) out=\"${a#--output=}\";; esac; done\necho converted > \"$out\"\n";

fn fx(pandoc_body: &str, zotero_url: &str, extra_cfg: &str) -> Fx {
    let d = tempfile::tempdir().unwrap();
    let fake = d.path().join("fakepandoc");
    std::fs::write(&fake, pandoc_body).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cfg = d.path().join("cfg");
    std::fs::create_dir(&cfg).unwrap();
    std::fs::write(
        cfg.join("config.toml"),
        format!(
            "[zotero]\nurl = \"{zotero_url}\"\n[export]\npandoc = \"{}\"\n{extra_cfg}",
            fake.display()
        ),
    )
    .unwrap();
    let vault = d.path().join("v");
    std::fs::create_dir_all(vault.join("overleaf/paper/.git")).unwrap();
    std::fs::write(
        vault.join("overleaf/paper/.git/HEAD"),
        "ref: refs/heads/master\n",
    )
    .unwrap();
    std::fs::write(vault.join("overleaf/paper/.git/config"), "[core]\n").unwrap();
    std::fs::write(vault.join("overleaf/paper/main.tex"), "\\input{yantt/n}\n").unwrap();
    std::fs::write(
        vault.join(".notes.toml"),
        "[[repo]]\npath = \"overleaf/paper\"\nmode = \"shared\"\nkind = \"overleaf\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(vault.join("assets")).unwrap();
    std::fs::write(vault.join("assets/x.png"), b"PNGX").unwrap();
    std::fs::write(vault.join("assets/y.png"), b"PNGY").unwrap();
    std::fs::write(d.path().join("secret.png"), b"secret").unwrap();
    std::os::unix::fs::symlink(d.path().join("secret.png"), vault.join("assets/link.png")).unwrap();
    std::fs::write(
        vault.join("n.md"),
        "# N\n\nSee [@smith2020].\n\n![x](assets/x.png)\n![y](assets/y.png)\n![out](../secret.png)\n![l](assets/link.png)\n![w](https://example.com/a.png)\n",
    )
    .unwrap();
    let app = AppState::with_config_dir(d.path().join("state/state.json"), cfg);
    app.set_runtime_dir(None);
    app.set_cite_cache(Some(d.path().join("cache.json")));
    let events = Arc::new(Mutex::new(Vec::new()));
    let e2 = Arc::clone(&events);
    app.set_emit(Arc::new(move |e| e2.lock().unwrap().push(e)));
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
        d,
        app,
        events,
    }
}

fn bbt() -> Mock {
    Mock::start(|_, _, body| {
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        let r = if v["method"] == "item.export" {
            json!("@article{smith2020,\n  title = {T},\n}\n")
        } else {
            json!([])
        };
        (
            200,
            json!({"jsonrpc": "2.0", "result": r}).to_string(),
            Duration::ZERO,
        )
    })
}

impl Fx {
    fn export(&self, note: &str, format: ExportFormat, target: &str) -> Result<Reply, UiError> {
        dispatch(
            &self.app,
            Cmd::ExportPandoc {
                note: VaultPath::from_rel(note).unwrap(),
                format,
                target_dir: VaultPath::from_rel(target).unwrap(),
            },
        )
    }

    fn toast(&self, from: usize) -> String {
        let t = Instant::now();
        loop {
            let found = self
                .events
                .lock()
                .unwrap()
                .iter()
                .skip(from)
                .find_map(|e| match e {
                    CoreEvent::Toast { message } => Some(message.clone()),
                    _ => None,
                });
            if let Some(m) = found {
                return m;
            }
            assert!(
                t.elapsed() < Duration::from_secs(20),
                "export did not finish"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn run(&self, note: &str, format: ExportFormat, target: &str) -> String {
        let from = self.events.lock().unwrap().len();
        self.export(note, format, target).unwrap();
        self.toast(from)
    }
}

/// Every file below `dir` with its content, for before/after comparisons.
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut m = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                m.insert(
                    p.strip_prefix(dir).unwrap().display().to_string(),
                    std::fs::read(&p).unwrap(),
                );
            }
        }
    }
    m
}

#[test]
fn argv_never_contains_forbidden_options() {
    let cfg = ExportConfig {
        pandoc: "pandoc".into(),
        lua_filters: vec!["--shell-escape".into(), "f.lua".into()],
        defaults: Some("--pdf-engine-opt=-shell-escape".into()),
        subfolder: "yantt".into(),
    };
    for format in [ExportFormat::Tex, ExportFormat::Pdf, ExportFormat::Docx] {
        for biblatex in [false, true] {
            let argv = build_argv(&ArgvIn {
                cfg: &cfg,
                format,
                output: Path::new("/tmp/o/n.out"),
                root: Path::new("/v"),
                note: Path::new("/v/-n.md"),
                bib: Some(Path::new("/tmp/o/references.bib")),
                biblatex,
            });
            for a in &argv[1..] {
                assert!(a.starts_with("--") || a == "/v/-n.md", "{a}");
                assert!(
                    !a.starts_with("--shell-escape")
                        && !a.starts_with("--pdf-engine-opt")
                        && !a.starts_with("--extract-media"),
                    "{a}"
                );
            }
            // User values only appear in the joined form.
            assert!(argv.contains(&"--lua-filter=--shell-escape".to_owned()));
            assert!(argv.contains(&"--defaults=--pdf-engine-opt=-shell-escape".to_owned()));
            assert!(argv.contains(&"--data-dir=/v/templates/export".to_owned()));
            assert!(argv.contains(&"--resource-path=.:/v".to_owned()));
            assert_eq!(argv.last().unwrap(), "/v/-n.md");
            assert_eq!(argv.contains(&"--biblatex".to_owned()), biblatex);
            assert_eq!(argv.contains(&"--citeproc".to_owned()), !biblatex);
        }
    }
    // Without user settings there is no -L or -d.
    let argv = build_argv(&ArgvIn {
        cfg: &ExportConfig::default(),
        format: ExportFormat::Docx,
        output: Path::new("/o/n.docx"),
        root: Path::new("/v"),
        note: Path::new("/v/n.md"),
        bib: None,
        biblatex: false,
    });
    assert!(
        !argv
            .iter()
            .any(|a| a.contains("filter") || a.contains("defaults") || a == "-L" || a == "-d")
    );
    assert!(!argv.contains(&"--citeproc".to_owned()));
}

#[test]
fn finds_local_image_links() {
    let t = "![a](assets/a.png) ![b](<assets/b c.png>) ![c](https://x/y.png) ![d](../e.png) ![e](/abs.png)\n![f](assets/a.png \"t\") ![g](data:image/png;base64,AA)\n![h](x%20y.png)";
    assert_eq!(image_links(t), ["assets/a.png", "assets/b", "x y.png"]);
}

#[test]
fn lists_overleaf_targets() {
    let f = fx(FAKE, "http://127.0.0.1:9", "subfolder = \"gen\"\n");
    let Reply::ExportTargets { targets } = dispatch(&f.app, Cmd::ExportTargets).unwrap() else {
        panic!()
    };
    assert_eq!(targets.overleaf, ["overleaf/paper"]);
    assert_eq!(targets.subfolder, "gen");
    assert_eq!(targets.pandoc_missing, None);
}

#[test]
fn reports_a_missing_pandoc_with_the_targets() {
    let f = fx(FAKE, "http://127.0.0.1:9", "");
    std::fs::remove_file(f.d.path().join("fakepandoc")).unwrap();
    let Reply::ExportTargets { targets } = dispatch(&f.app, Cmd::ExportTargets).unwrap() else {
        panic!()
    };
    assert!(
        targets
            .pandoc_missing
            .is_some_and(|p| p.contains("fakepandoc"))
    );
}

#[test]
fn tex_export_into_an_overleaf_repo_only_writes_files() {
    let m = bbt();
    let f = fx(FAKE, &m.url, "");
    let repo = f.root.join("overleaf/paper");
    // Loading the repository map writes the managed exclude block; after that the
    // export must not touch the git directory.
    crate::git::reload_map(&f.app);
    let git_before = snapshot(&repo.join(".git"));
    let msg = f.run("n.md", ExportFormat::Tex, "overleaf/paper/yantt");
    assert!(
        msg.starts_with("Exported n.tex to overleaf/paper/yantt (4 files)"),
        "{msg}"
    );
    let t = repo.join("yantt");
    assert_eq!(
        std::fs::read_to_string(t.join("n.tex")).unwrap(),
        "converted\n"
    );
    assert!(
        std::fs::read_to_string(t.join("references.bib"))
            .unwrap()
            .contains("@article{smith2020")
    );
    assert_eq!(std::fs::read(t.join("assets/x.png")).unwrap(), b"PNGX");
    assert_eq!(std::fs::read(t.join("assets/y.png")).unwrap(), b"PNGY");
    // Links that leave the vault (relative `..`, symlink) or are remote are not copied.
    assert!(!t.join("assets/link.png").exists() && !t.join("secret.png").exists());
    // The argument vector pandoc saw.
    let argv = std::fs::read_to_string(f.d.path().join("argv.txt")).unwrap();
    let lines: Vec<&str> = argv.lines().collect();
    assert_eq!(lines[0], "--from=markdown");
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("--output=") && l.ends_with("/n.tex"))
    );
    assert!(lines.contains(&"--biblatex") && lines.contains(&"--to=latex"));
    assert!(lines.contains(&format!("--data-dir={}/templates/export", f.root.display()).as_str()));
    assert!(lines.contains(&format!("CWD:{}", f.root.display()).as_str()));
    assert!(!argv.contains("shell-escape"));
    // Nothing but the target folder changed in the repository; the git directory is
    // byte-identical (no add, commit, push).
    assert_eq!(snapshot(&repo.join(".git")), git_before);
    let after = snapshot(&repo);
    assert!(
        after
            .keys()
            .all(|k| k.starts_with(".git/") || k.starts_with("yantt/") || k == "main.tex"),
        "{:?}",
        after.keys()
    );
    // Re-export after the note dropped an image: that image is removed again.
    std::fs::write(
        f.root.join("n.md"),
        "# N\n\nSee [@smith2020].\n\n![x](assets/x.png)\n",
    )
    .unwrap();
    // Wait for the index to see the edit is not needed (keys are unchanged).
    let msg = f.run("n.md", ExportFormat::Tex, "overleaf/paper/yantt");
    assert!(msg.contains("(3 files)"), "{msg}");
    assert!(t.join("assets/x.png").exists() && !t.join("assets/y.png").exists());
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(t.join(MANIFEST)).unwrap()).unwrap();
    let keys: Vec<&String> = manifest["files"]["n.md"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(keys, ["assets/x.png", "n.tex", "references.bib"]);
    assert_eq!(
        manifest["files"]["n.md"]["n.tex"],
        blake3::hash(&std::fs::read(t.join("n.tex")).unwrap())
            .to_hex()
            .as_str()
    );
    assert_eq!(snapshot(&repo.join(".git")), git_before);
}

#[test]
fn manifest_cleanup_keeps_files_other_notes_use() {
    let f = fx(FAKE, "http://127.0.0.1:9", "");
    std::fs::write(f.root.join("m.md"), "# M\n\n![y](assets/y.png)\n").unwrap();
    f.run("n.md", ExportFormat::Tex, "overleaf/paper/yantt");
    f.run("m.md", ExportFormat::Tex, "overleaf/paper/yantt");
    let t = f.root.join("overleaf/paper/yantt");
    assert!(t.join("m.tex").exists() && t.join("n.tex").exists());
    // n no longer uses y.png, but m does: it stays.
    std::fs::write(f.root.join("n.md"), "# N\n\n![x](assets/x.png)\n").unwrap();
    f.run("n.md", ExportFormat::Tex, "overleaf/paper/yantt");
    assert!(t.join("assets/y.png").exists() && t.join("assets/x.png").exists());
    // Files the manifest does not list are never removed.
    std::fs::write(t.join("mine.txt"), "keep").unwrap();
    std::fs::write(f.root.join("n.md"), "# N\n").unwrap();
    f.run("n.md", ExportFormat::Tex, "overleaf/paper/yantt");
    assert!(
        t.join("mine.txt").exists()
            && t.join("assets/y.png").exists()
            && !t.join("assets/x.png").exists()
    );
}

#[test]
fn pdf_and_docx_use_citeproc_and_copy_no_images() {
    let m = bbt();
    let f = fx(FAKE, &m.url, "");
    let msg = f.run("n.md", ExportFormat::Docx, "out");
    assert!(msg.starts_with("Exported n.docx to out (1 file)"), "{msg}");
    let argv = std::fs::read_to_string(f.d.path().join("argv.txt")).unwrap();
    assert!(
        argv.contains("--citeproc")
            && argv.contains("--bibliography=")
            && argv.contains("--to=docx")
    );
    assert!(!f.root.join("out/assets").exists());
    let msg = f.run("n.md", ExportFormat::Pdf, "out");
    assert!(msg.contains("n.pdf"), "{msg}");
    assert!(
        !std::fs::read_to_string(f.d.path().join("argv.txt"))
            .unwrap()
            .contains("--to=")
    );
}

#[test]
fn failures_leave_the_target_untouched() {
    let f = fx(
        "#!/bin/sh\necho 'boom: bad template' >&2\nexit 2\n",
        "http://127.0.0.1:9",
        "",
    );
    let msg = f.run("n.md", ExportFormat::Tex, "overleaf/paper/yantt");
    assert!(
        msg.contains("exit status 2") && msg.contains("boom"),
        "{msg}"
    );
    assert!(!f.root.join("overleaf/paper/yantt").exists());
    let f = fx("#!/bin/sh\ntrue\n", "http://127.0.0.1:9", "");
    let msg = f.run("n.md", ExportFormat::Tex, "out");
    assert!(msg.contains("did not produce"), "{msg}");
    assert!(!f.root.join("out/n.tex").exists());
}

#[test]
fn refuses_git_targets_and_missing_pandoc() {
    let f = fx(FAKE, "http://127.0.0.1:9", "");
    let e = f
        .export("n.md", ExportFormat::Tex, "overleaf/paper/.git/hooks")
        .unwrap_err();
    assert_eq!(e.kind, UiErrorKind::InvalidPath);
    assert_eq!(
        f.export("nope.md", ExportFormat::Tex, "out")
            .unwrap_err()
            .kind,
        UiErrorKind::NotFound
    );
    std::fs::remove_file(f.d.path().join("fakepandoc")).unwrap();
    let e = f.export("n.md", ExportFormat::Tex, "out").unwrap_err();
    assert!(e.message.contains("pandoc not found"), "{e:?}");
}

#[test]
fn a_symlinked_target_cannot_leave_the_vault() {
    let f = fx(FAKE, "http://127.0.0.1:9", "");
    let outside = f.d.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, f.root.join("link")).unwrap();
    let e = f.export("n.md", ExportFormat::Tex, "link/x");
    // Either refused at once or reported as failed; nothing is written outside.
    if e.is_ok() {
        let _ = f.toast(0);
    }
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn cleanup_never_deletes_files_it_did_not_write() {
    let f = fx(FAKE, "http://127.0.0.1:9", "");
    std::fs::create_dir_all(f.root.join("notes")).unwrap();
    std::fs::write(f.root.join("notes/thesis.md"), "precious").unwrap();
    f.run("n.md", ExportFormat::Tex, "out");
    let mf = f.root.join("out").join(MANIFEST);
    // Crafted manifest naming a file outside the target, and a modified exported file.
    let mut m: serde_json::Value = serde_json::from_slice(&std::fs::read(&mf).unwrap()).unwrap();
    m["files"]["n.md"]["../notes/thesis.md"] = json!("00");
    std::fs::write(&mf, serde_json::to_vec(&m).unwrap()).unwrap();
    std::fs::write(f.root.join("out/n.tex"), "edited by hand").unwrap();
    std::fs::write(f.root.join("n.md"), "# N\n").unwrap();
    f.run("n.md", ExportFormat::Docx, "out");
    assert_eq!(
        std::fs::read_to_string(f.root.join("notes/thesis.md")).unwrap(),
        "precious"
    );
    assert!(f.root.join("out/n.tex").exists(), "modified file survives");
}

#[test]
fn the_notes_folder_is_not_an_export_target() {
    let f = fx(FAKE, "http://127.0.0.1:9", "");
    let _ = &f;
    assert!(VaultPath::from_rel("").is_err() && VaultPath::from_rel(".").is_err());
    assert_eq!(ExportConfig::default().subfolder, "yantt-export");
}
