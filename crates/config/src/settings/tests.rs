use super::*;
use yantt_core_types::OutputMode;

fn set(key: &str, v: Json) -> SettingEdit {
    SettingEdit::Set {
        key: key.to_owned(),
        value: v,
    }
}

fn reset(key: &str) -> SettingEdit {
    SettingEdit::Reset {
        key: key.to_owned(),
    }
}

fn apply(file: SettingsFile, text: Option<&str>, edits: &[SettingEdit]) -> String {
    edit(file, text, edits, &Ctx::default()).unwrap()
}

/// Lines that differ between `a` and `b` (same line count expected).
fn changed_lines(a: &str, b: &str) -> Vec<(String, String)> {
    let (a, b): (Vec<_>, Vec<_>) = (a.lines().collect(), b.lines().collect());
    assert_eq!(a.len(), b.len(), "line count changed");
    a.iter()
        .zip(&b)
        .filter(|(x, y)| x != y)
        .map(|(x, y)| ((*x).to_owned(), (*y).to_owned()))
        .collect()
}

#[test]
fn schema_defaults_match_the_loader() {
    let c = Config::default();
    let t = yantt_core_types::TodoSettings::default();
    let get = |k: &str| find(k).unwrap().default;
    assert_eq!(get("editor.font_size"), json!(c.editor.font_size));
    assert_eq!(get("editor.line_width_ch"), json!(c.editor.line_width_ch));
    assert_eq!(
        get("appearance.corners"),
        json!(c.appearance.corners.as_str())
    );
    assert_eq!(get("tray.enabled"), json!(c.tray.enabled));
    assert_eq!(get("tray.close_to_tray"), json!(c.tray.close_to_tray));
    assert_eq!(get("zotero.url"), json!(c.zotero.url));
    assert_eq!(get("zotero.allow_remote"), json!(c.zotero.allow_remote));
    assert_eq!(get("zotero.literature_dir"), json!(c.zotero.literature_dir));
    assert_eq!(get("plot.timeout_s"), json!(c.plot.timeout_s));
    assert_eq!(get("export.subfolder"), json!(c.export.subfolder));
    assert_eq!(get("export.pandoc"), json!(c.export.pandoc));
    assert_eq!(get("todo.dir"), json!(t.dir));
    assert_eq!(get("todo.default_group"), json!(t.default_group));
    assert_eq!(get("todo.show_note_tasks"), json!(t.show_note_tasks));
    let keys: std::collections::HashSet<_> = schema().into_iter().map(|d| d.key).collect();
    assert_eq!(keys.len(), schema().len(), "duplicate keys");
}

#[test]
fn commented_default_is_replaced_in_place() {
    let base = template(SettingsFile::Config);
    let out = apply(
        SettingsFile::Config,
        None,
        &[set("editor.font_size", json!(20))],
    );
    assert_eq!(
        changed_lines(base, &out),
        vec![
            ("# [editor]".to_owned(), "[editor]".to_owned()),
            ("# font_size = 17".to_owned(), "font_size = 20".to_owned())
        ]
    );
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("config.toml"), &out).unwrap();
    let s = crate::load(d.path());
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    assert_eq!(s.config.editor.font_size, 20);
    assert_eq!(s.config.editor.line_width_ch, 72);
}

#[test]
fn second_key_of_an_uncommented_table_goes_in_place_too() {
    let a = apply(
        SettingsFile::Config,
        None,
        &[set("editor.font_size", json!(20))],
    );
    let b = apply(
        SettingsFile::Config,
        Some(&a),
        &[set("editor.line_width_ch", json!(80))],
    );
    assert_eq!(
        changed_lines(&a, &b),
        vec![(
            "# line_width_ch = 72".to_owned(),
            "line_width_ch = 80".to_owned()
        )]
    );
}

#[test]
fn top_level_key_in_place_and_reset_recomments() {
    let base = template(SettingsFile::Config);
    let out = apply(SettingsFile::Config, None, &[set("theme", json!("ink"))]);
    assert_eq!(
        changed_lines(base, &out),
        vec![(
            "# theme = \"paper\"".to_owned(),
            "theme = \"ink\"".to_owned()
        )]
    );
    let back = apply(SettingsFile::Config, Some(&out), &[reset("theme")]);
    assert_eq!(back, base);
}

#[test]
fn reset_of_a_table_key_recomments_the_line() {
    let a = apply(
        SettingsFile::Config,
        None,
        &[set("zotero.literature_dir", json!("refs"))],
    );
    assert!(a.contains("\n[zotero]\n"));
    assert!(a.contains("\nliterature_dir = \"refs\"\n"));
    let b = apply(
        SettingsFile::Config,
        Some(&a),
        &[reset("zotero.literature_dir")],
    );
    assert!(b.contains("# literature_dir = \"lit\""), "{b}");
    assert!(!b.contains("\nliterature_dir ="));
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("config.toml"), &b).unwrap();
    assert_eq!(crate::load(d.path()).config, Config::default());
}

#[test]
fn existing_keys_keep_comments_and_formatting() {
    let src = "# my notes\ntheme = \"ink\"   # dark\n\n[editor]\n# size\nfont_size = 20 # px\nline_width_ch   =   80\n\n[[commands]]\nname = \"a\"\nrun = \"true\"\n";
    let out = apply(
        SettingsFile::Config,
        Some(src),
        &[set("editor.font_size", json!(22))],
    );
    assert_eq!(
        changed_lines(src, &out),
        vec![(
            "font_size = 20 # px".to_owned(),
            "font_size = 22 # px".to_owned()
        )]
    );
    let out = apply(
        SettingsFile::Config,
        Some(src),
        &[set("theme", json!("paper"))],
    );
    assert_eq!(
        changed_lines(src, &out),
        vec![(
            "theme = \"ink\"   # dark".to_owned(),
            "theme = \"paper\"   # dark".to_owned()
        )]
    );
    // Reset of a real key without commented default: the line becomes a comment.
    let out = apply(
        SettingsFile::Config,
        Some(src),
        &[reset("editor.line_width_ch")],
    );
    assert!(out.contains("# line_width_ch = 72"), "{out}");
    assert!(out.contains("font_size = 20 # px"));
}

#[test]
fn comment_after_a_real_table_is_not_used_for_another_table() {
    // `# [plot]` sits below the real [zotero]: a plain in-place replacement would put
    // python into [zotero]. The result must still be right.
    let src = "[zotero]\nurl = \"http://localhost:1\"\n\n# [plot]\n# python = \"python3\"\n";
    let out = apply(
        SettingsFile::Config,
        Some(src),
        &[set("plot.python", json!("/usr/bin/python3"))],
    );
    let t = parse_table(&out).unwrap();
    assert_eq!(
        lookup(&t, &["plot", "python"]).and_then(toml::Value::as_str),
        Some("/usr/bin/python3")
    );
    assert_eq!(lookup(&t, &["zotero", "python"]), None);
    assert!(out.contains("url = \"http://localhost:1\""));
}

#[test]
fn keymap_binds_keep_the_commented_template() {
    let binds = vec![
        KeyBind {
            key: "Ctrl+Alt+T".into(),
            command: "view.toggle.panel".into(),
        },
        KeyBind {
            key: "Ctrl+B".into(),
            command: String::new(),
        },
    ];
    let out = apply(
        SettingsFile::Keymap,
        None,
        &[SettingEdit::SetBinds {
            binds: binds.clone(),
        }],
    );
    assert!(out.starts_with(template(SettingsFile::Keymap)), "{out}");
    let k: Keymap = toml::from_str(&out).unwrap();
    assert_eq!(k.bind, binds);
    // Replace: the comment above the first real bind survives.
    let src = "# mine\n[[bind]]\nkey = \"A\"\ncommand = \"x\"\n";
    let out = apply(
        SettingsFile::Keymap,
        Some(src),
        &[SettingEdit::SetBinds {
            binds: binds[..1].to_vec(),
        }],
    );
    assert!(out.starts_with("# mine\n"), "{out}");
    let k: Keymap = toml::from_str(&out).unwrap();
    assert_eq!(k.bind, binds[..1]);
    let out = apply(
        SettingsFile::Keymap,
        Some(src),
        &[SettingEdit::SetBinds { binds: vec![] }],
    );
    assert_eq!(toml::from_str::<Keymap>(&out).unwrap().bind, vec![]);
    assert!(out.contains("# mine"));
}

fn st(name: &str, cat: TodoCategory, color: &str, key: Option<&str>) -> TodoStatus {
    TodoStatus {
        name: name.into(),
        category: cat,
        color: color.into(),
        key: key.map(Into::into),
    }
}

#[test]
fn statuses_round_trip_and_keep_the_template() {
    let list = vec![
        st("open", TodoCategory::Open, "gray", Some("o")),
        st("waiting", TodoCategory::Active, "orange", None),
        st("done", TodoCategory::Done, "green", Some("d")),
    ];
    let out = apply(
        SettingsFile::Notes,
        None,
        &[SettingEdit::SetStatuses {
            statuses: list.clone(),
        }],
    );
    assert!(out.starts_with(template(SettingsFile::Notes)), "{out}");
    assert!(out.contains("[[todo.status]]\nname = \"waiting\""), "{out}");
    assert!(!out.contains("\n[todo]\n"), "{out}");
    let f = notes::parse(&out).unwrap();
    assert!(f.warnings.is_empty(), "{:?}", f.warnings);
    assert_eq!(f.todo.statuses, list);
    // An empty list restores the defaults.
    let back = apply(
        SettingsFile::Notes,
        Some(&out),
        &[SettingEdit::SetStatuses { statuses: vec![] }],
    );
    assert_eq!(
        notes::parse(&back).unwrap().todo.statuses,
        TodoSettings::default().statuses
    );
    // Scalar todo keys and statuses coexist.
    let both = apply(
        SettingsFile::Notes,
        Some(&out),
        &[set("todo.dir", json!("tasks"))],
    );
    let f = notes::parse(&both).unwrap();
    assert_eq!(f.todo.dir, "tasks");
    assert_eq!(f.todo.statuses, list);
}

use yantt_core_types::TodoSettings;

#[test]
fn status_validation_names_the_row() {
    let list = vec![
        st("open", TodoCategory::Open, "gray", Some("o")),
        st("Open", TodoCategory::Open, "purple", Some("o")),
        st("x", TodoCategory::Active, "#ff0000", Some("ab")),
    ];
    let errs = validate_statuses(&list);
    let keys: Vec<_> = errs.iter().map(|e| e.key.as_str()).collect();
    assert!(keys.contains(&"todo.status[1].name"), "{keys:?}");
    assert!(keys.contains(&"todo.status[1].key"), "{keys:?}");
    assert!(keys.contains(&"todo.status[2].color"), "{keys:?}");
    assert!(keys.contains(&"todo.status[2].key"), "{keys:?}");
    assert!(keys.contains(&"todo.status"), "no done status: {keys:?}");
    let err = edit(
        SettingsFile::Notes,
        None,
        &[SettingEdit::SetStatuses { statuses: list }],
        &Ctx::default(),
    )
    .unwrap_err();
    assert!(!err.is_empty());
}

#[test]
fn validation_errors_are_per_field() {
    let ctx = Ctx::default();
    let errs = edit(
        SettingsFile::Config,
        None,
        &[
            set("editor.font_size", json!(5)),
            set("editor.line_width_ch", json!("wide")),
            set("zotero.url", json!("ftp://x")),
            set("nope.key", json!(1)),
            set("editor.font_size", json!(18)),
        ],
        &ctx,
    )
    .unwrap_err();
    let by: std::collections::HashMap<_, _> = errs
        .iter()
        .map(|e| (e.key.as_str(), e.message.as_str()))
        .collect();
    assert!(by["editor.font_size"].contains("between 8 and 48"));
    assert!(by["editor.line_width_ch"].contains("whole number"));
    assert!(by["zotero.url"].contains("http"));
    assert_eq!(by["nope.key"], "unknown setting");
    // A remote URL needs allow_remote; with it set first (same batch) it is fine.
    let remote = json!("http://zotero.example.org:23119");
    assert!(
        edit(
            SettingsFile::Config,
            None,
            &[set("zotero.url", remote.clone())],
            &ctx
        )
        .is_err()
    );
    let ok = apply(
        SettingsFile::Config,
        None,
        &[
            set("zotero.allow_remote", json!(true)),
            set("zotero.url", remote),
        ],
    );
    assert!(ok.contains("allow_remote = true"));
    // Notes keys.
    let errs = edit(
        SettingsFile::Notes,
        None,
        &[set("todo.default_group", json!("Bad Group"))],
        &ctx,
    )
    .unwrap_err();
    assert_eq!(errs[0].key, "todo.default_group");
    let errs = edit(
        SettingsFile::Notes,
        None,
        &[set("todo.dir", json!("../x"))],
        &ctx,
    )
    .unwrap_err();
    assert_eq!(errs[0].key, "todo.dir");
    // Theme must exist when the list is known.
    let themes = vec!["paper".to_owned()];
    let c = Ctx { themes: &themes };
    assert!(
        edit(
            SettingsFile::Config,
            None,
            &[set("theme", json!("nope"))],
            &c
        )
        .is_err()
    );
    assert!(
        edit(
            SettingsFile::Config,
            None,
            &[set("theme", json!("paper"))],
            &c
        )
        .is_ok()
    );
}

#[test]
fn syntax_error_in_the_file_refuses_edits() {
    let errs = edit(
        SettingsFile::Config,
        Some("[editor\n"),
        &[set("editor.font_size", json!(20))],
        &Ctx::default(),
    )
    .unwrap_err();
    assert_eq!(errs[0].key, "");
    assert!(errs[0].message.contains("syntax error"));
}

#[test]
fn write_file_cas_and_atomic() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("cfg/config.toml");
    let ctx = Ctx::default();
    // Missing file: expect the hash of nothing; the template is the base.
    let none = ContentHash::of(b"");
    let w = write_file(
        &p,
        SettingsFile::Config,
        &none,
        &Change::Edits(&[set("editor.font_size", json!(20))]),
        &ctx,
    );
    assert!(w.ok, "{w:?}");
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(text.contains("font_size = 20") && text.contains("# Zotero:"));
    assert_eq!(w.hash, Some(ContentHash::of(text.as_bytes())));
    assert!(
        std::fs::read_dir(p.parent().unwrap()).unwrap().count() == 1,
        "temp file left behind"
    );
    // Stale hash: refused, file untouched.
    let w2 = write_file(
        &p,
        SettingsFile::Config,
        &none,
        &Change::Edits(&[set("editor.font_size", json!(21))]),
        &ctx,
    );
    assert!(!w2.ok && w2.stale);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
    // Validation failure: file untouched.
    let h = w.hash.unwrap();
    let w3 = write_file(
        &p,
        SettingsFile::Config,
        &h,
        &Change::Edits(&[set("editor.font_size", json!(1))]),
        &ctx,
    );
    assert!(!w3.ok && !w3.stale);
    assert_eq!(w3.errors[0].key, "editor.font_size");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
    // No-op write keeps the hash.
    let w4 = write_file(
        &p,
        SettingsFile::Config,
        &h,
        &Change::Edits(&[set("editor.font_size", json!(20))]),
        &ctx,
    );
    assert!(w4.ok);
    assert_eq!(w4.hash, Some(h));
}

#[test]
fn write_text_validates_syntax_and_types() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("keymap.toml");
    let none = ContentHash::of(b"");
    let ctx = Ctx::default();
    let w = write_file(
        &p,
        SettingsFile::Keymap,
        &none,
        &Change::Text("[[bind]\n"),
        &ctx,
    );
    assert!(!w.ok && w.errors[0].message.contains("line 1"), "{w:?}");
    assert!(!p.exists());
    let w = write_file(
        &p,
        SettingsFile::Keymap,
        &none,
        &Change::Text("[[bind]]\nkey = \"A\"\ncommand = \"x\"\n"),
        &ctx,
    );
    assert!(w.ok);
    let w = write_file(
        &d.path().join("config.toml"),
        SettingsFile::Config,
        &none,
        &Change::Text("[editor]\nfont_size = \"x\"\n"),
        &ctx,
    );
    assert!(!w.ok);
}

#[test]
fn snapshot_reports_values_files_and_lists() {
    let d = tempfile::tempdir().unwrap();
    let cfgdir = d.path().join("cfg");
    let vault = d.path().join("v");
    std::fs::create_dir_all(&vault).unwrap();
    std::fs::create_dir_all(&cfgdir).unwrap();
    std::fs::write(
        cfgdir.join("config.toml"),
        "theme = \"ink\"\n[editor]\nfont_size = 19\n[[commands]]\nname = \"c\"\nrun = \"true\"\noutput = \"buffer\"\n[[lint.rule]]\nname = \"r\"\npattern = \"x\"\nmessage = \"m\"\n",
    )
    .unwrap();
    std::fs::write(
        cfgdir.join("keymap.toml"),
        "[[bind]]\nkey = \"A\"\ncommand = \"x\"\n",
    )
    .unwrap();
    std::fs::write(vault.join(".notes.toml"), "[todo]\ndir = \"tasks\"\n").unwrap();
    let cfg = crate::load(&cfgdir);
    let s = snapshot(&cfgdir, Some(&vault), &cfg, Some("paper".into()));
    let v = |k: &str| s.values.iter().find(|v| v.key == k).unwrap();
    assert_eq!(v("editor.font_size").value, json!(19));
    assert_eq!(v("editor.line_width_ch").value, Json::Null);
    assert_eq!(v("editor.line_width_ch").effective, json!(72));
    assert_eq!(v("theme").effective, json!("ink"));
    assert_eq!(v("todo.dir").value, json!("tasks"));
    assert_eq!(s.binds.len(), 1);
    assert_eq!(s.commands[0].output, OutputMode::Buffer);
    assert_eq!(s.lint[0].kind, "rule");
    assert_eq!(s.theme_override.as_deref(), Some("paper"));
    assert!(!s.statuses_explicit);
    assert_eq!(s.statuses.len(), 3);
    let f = |k| s.files.iter().find(|f| f.file == k).unwrap();
    assert!(f(SettingsFile::Config).exists && f(SettingsFile::Config).problem.is_none());
    assert!(!f(SettingsFile::UserCss).exists);
    // No vault: notes settings are unavailable.
    let s = snapshot(&cfgdir, None, &cfg, None);
    assert!(
        s.files
            .iter()
            .find(|f| f.file == SettingsFile::Notes)
            .unwrap()
            .problem
            .is_some()
    );
    // A syntax error is reported as the file's problem.
    std::fs::write(cfgdir.join("config.toml"), "[editor\n").unwrap();
    let s = snapshot(&cfgdir, None, &crate::load(&cfgdir), None);
    assert!(
        s.files[0]
            .problem
            .as_deref()
            .unwrap()
            .contains("syntax error")
    );
}

#[test]
fn syntax_errors_are_one_line_with_a_position() {
    for file in [
        SettingsFile::Config,
        SettingsFile::Keymap,
        SettingsFile::Notes,
    ] {
        let e = validate_text(file, "# c\n[[todo.status\n").unwrap_err();
        assert!(
            e.message.starts_with("line 2, column"),
            "{file:?}: {}",
            e.message
        );
        assert!(!e.message.contains('\n'), "{}", e.message);
    }
    let errs = edit(
        SettingsFile::Config,
        Some("[editor\n"),
        &[],
        &Ctx::default(),
    )
    .unwrap_err();
    assert!(errs[0].message.contains("line 1"), "{}", errs[0].message);
}

#[test]
fn corners_round_trip_and_validate() {
    let text = apply(
        SettingsFile::Config,
        None,
        &[set("appearance.corners", json!("square"))],
    );
    assert!(text.contains("[appearance]") && text.contains("corners = \"square\""));
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("config.toml"), &text).unwrap();
    let snap = crate::load(d.path());
    assert_eq!(snap.config.appearance.corners, crate::Corners::Square);
    assert!(snap.warnings.is_empty(), "{:?}", snap.warnings);
    assert_eq!(snap.to_payload().corners, "square");
    assert_eq!(
        crate::Config::default().appearance.corners,
        crate::Corners::Rounded
    );
    let errs = edit(
        SettingsFile::Config,
        None,
        &[set("appearance.corners", json!("round"))],
        &Ctx::default(),
    )
    .unwrap_err();
    assert_eq!(errs[0].key, "appearance.corners");
}
