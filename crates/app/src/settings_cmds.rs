//! The Settings view: schema and values, validated format-preserving writes to
//! `config.toml`, `keymap.toml` and `.notes.toml`, plain-text access to those files and
//! "Test connection" for Zotero. The config watcher applies a written file live; the
//! reload is also triggered here so the UI does not wait for the debounce.

use crate::state::{AppState, lock};
use std::path::PathBuf;
use yantt_config::settings::{self, Change, Ctx};
use yantt_core_types::{
    Cmd, ConnectionTest, Reply, SettingEdit, SettingsFile, SettingsWritten, UiError, UiErrorKind,
};

pub(crate) fn is_settings_cmd(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::GetSettings
            | Cmd::SetSettings { .. }
            | Cmd::ReadConfigText { .. }
            | Cmd::WriteConfigText { .. }
            | Cmd::TestZotero
            | Cmd::ClearThemeOverride
    )
}

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

fn vault_root(app: &AppState) -> Option<PathBuf> {
    lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().to_path_buf())
}

fn path_of(app: &AppState, file: SettingsFile) -> Result<PathBuf, UiError> {
    match file {
        SettingsFile::Notes => vault_root(app)
            .map(|r| r.join(settings::file_name(file)))
            .ok_or_else(|| err(UiErrorKind::NotFound, "No notes folder is open")),
        _ => Ok(app.config_dir.join(settings::file_name(file))),
    }
}

fn written(result: SettingsWritten) -> Reply {
    Reply::SettingsWritten { result }
}

/// After a successful write: apply the change at once.
fn applied(app: &AppState, file: SettingsFile, edits: &[SettingEdit]) {
    if file == SettingsFile::Notes {
        return;
    }
    // Choosing a theme in Settings replaces the session's quick-toggle override.
    let sets_theme = edits.iter().any(|e| {
        matches!(e, SettingEdit::Set { key, .. } | SettingEdit::Reset { key } if key == "theme")
    });
    if sets_theme {
        let mut inner = lock(&app.inner);
        if inner.persisted.theme.take().is_some() {
            crate::dispatch::persist(app, &inner);
        }
    }
    crate::config_watch::config_changed(app);
}

pub(crate) fn handle(app: &AppState, cmd: Cmd) -> Result<Reply, UiError> {
    match cmd {
        Cmd::GetSettings => {
            let cfg = lock(&app.config).clone();
            let theme_override = lock(&app.inner).persisted.theme.clone();
            let vault = vault_root(app);
            Ok(Reply::Settings {
                settings: settings::snapshot(
                    &app.config_dir,
                    vault.as_deref(),
                    &cfg,
                    theme_override,
                ),
            })
        }
        Cmd::SetSettings {
            file,
            expect,
            edits,
        } => {
            let path = path_of(app, file)?;
            let themes = settings::theme_ids(&lock(&app.config));
            let ctx = Ctx { themes: &themes };
            let w = settings::write_file(&path, file, &expect, &Change::Edits(&edits), &ctx);
            if w.ok {
                applied(app, file, &edits);
            }
            Ok(written(w))
        }
        Cmd::ReadConfigText { file } => {
            let path = path_of(app, file)?;
            let (text, hash) = settings::read_file(&path).map_err(|e| err(UiErrorKind::Io, e))?;
            Ok(Reply::ConfigText {
                path: std::path::absolute(&path)
                    .unwrap_or(path)
                    .display()
                    .to_string(),
                exists: text.is_some(),
                text: text.unwrap_or_else(|| settings::template(file).to_owned()),
                hash,
            })
        }
        Cmd::WriteConfigText { file, expect, text } => {
            let path = path_of(app, file)?;
            let themes = settings::theme_ids(&lock(&app.config));
            let ctx = Ctx { themes: &themes };
            let w = settings::write_file(&path, file, &expect, &Change::Text(&text), &ctx);
            if w.ok {
                applied(app, file, &[]);
            }
            Ok(written(w))
        }
        Cmd::ClearThemeOverride => {
            {
                let mut inner = lock(&app.inner);
                if inner.persisted.theme.take().is_some() {
                    crate::dispatch::persist(app, &inner);
                }
            }
            crate::config_watch::config_changed(app);
            Ok(Reply::Ok)
        }
        Cmd::TestZotero => {
            let z = lock(&app.config).config.zotero.clone();
            let result = if let Some(why) = z.disabled {
                ConnectionTest {
                    ok: false,
                    message: why,
                }
            } else {
                test_zotero(&z.url)
            };
            Ok(Reply::ConnectionTest { result })
        }
        _ => Err(err(UiErrorKind::Internal, "not a settings command")),
    }
}

/// The "Test connection" verdict for the Zotero at `url`.
fn test_zotero(url: &str) -> ConnectionTest {
    use yantt_zotero::Probe;
    let (ok, message) = match yantt_zotero::Client::new(url).probe() {
        Probe::Ready => (true, format!("Zotero answers at {url}")),
        Probe::BbtMissing => (
            false,
            "Zotero is running, but Better BibTeX is not installed or enabled (Zotero \u{2192} Tools \u{2192} Plugins)."
                .to_owned(),
        ),
        Probe::Down => (
            false,
            format!("No answer from {url}. Zotero is not running, or the URL is wrong."),
        ),
    };
    ConnectionTest { ok, message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::dispatch;
    use serde_json::json;
    use yantt_core_types::ContentHash;

    fn app(d: &std::path::Path) -> std::sync::Arc<AppState> {
        AppState::with_config_dir(d.join("s.json"), d.join("cfg"))
    }

    fn snapshot(a: &AppState) -> yantt_core_types::SettingsSnapshot {
        let Reply::Settings { settings } = dispatch(a, Cmd::GetSettings).unwrap() else {
            panic!()
        };
        settings
    }

    fn hash_of(s: &yantt_core_types::SettingsSnapshot, f: SettingsFile) -> ContentHash {
        s.files.iter().find(|x| x.file == f).unwrap().hash
    }

    #[test]
    fn set_applies_live_and_keeps_the_file_documented() {
        let d = tempfile::tempdir().unwrap();
        let a = app(d.path());
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let l = std::sync::Arc::clone(&log);
        a.set_emit(std::sync::Arc::new(move |e| l.lock().unwrap().push(e)));
        let s = snapshot(&a);
        let Reply::SettingsWritten { result } = dispatch(
            &a,
            Cmd::SetSettings {
                file: SettingsFile::Config,
                expect: hash_of(&s, SettingsFile::Config),
                edits: vec![SettingEdit::Set {
                    key: "editor.font_size".into(),
                    value: json!(21),
                }],
            },
        )
        .unwrap() else {
            panic!()
        };
        assert!(result.ok, "{result:?}");
        assert_eq!(lock(&a.config).config.editor.font_size, 21);
        assert!(log.lock().unwrap().iter().any(|e| matches!(
            e,
            yantt_core_types::CoreEvent::ConfigChanged { config } if config.editor.font_size == 21
        )));
        let text = std::fs::read_to_string(d.path().join("cfg/config.toml")).unwrap();
        assert!(text.contains("font_size = 21") && text.contains("# Zotero:"));
        // The old hash is now stale.
        let Reply::SettingsWritten { result } = dispatch(
            &a,
            Cmd::SetSettings {
                file: SettingsFile::Config,
                expect: hash_of(&s, SettingsFile::Config),
                edits: vec![],
            },
        )
        .unwrap() else {
            panic!()
        };
        assert!(result.stale && !result.ok);
    }

    #[test]
    fn theme_choice_clears_the_quick_toggle_override() {
        let d = tempfile::tempdir().unwrap();
        let a = app(d.path());
        lock(&a.inner).persisted.theme = Some("ink".into());
        let s = snapshot(&a);
        assert_eq!(s.theme_override.as_deref(), Some("ink"));
        dispatch(
            &a,
            Cmd::SetSettings {
                file: SettingsFile::Config,
                expect: hash_of(&s, SettingsFile::Config),
                edits: vec![SettingEdit::Set {
                    key: "theme".into(),
                    value: json!("catppuccin-latte"),
                }],
            },
        )
        .unwrap();
        assert!(lock(&a.inner).persisted.theme.is_none());
        assert_eq!(snapshot(&a).theme_override, None);
        assert_eq!(
            lock(&a.config).config.theme.as_deref(),
            Some("catppuccin-latte")
        );
    }

    #[test]
    fn notes_settings_need_a_vault_and_text_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let a = app(d.path());
        assert!(
            dispatch(
                &a,
                Cmd::ReadConfigText {
                    file: SettingsFile::Notes
                }
            )
            .is_err()
        );
        let Reply::ConfigText {
            text, hash, exists, ..
        } = dispatch(
            &a,
            Cmd::ReadConfigText {
                file: SettingsFile::Keymap,
            },
        )
        .unwrap()
        else {
            panic!()
        };
        assert!(!exists && text.contains("[[bind]]"));
        let Reply::SettingsWritten { result } = dispatch(
            &a,
            Cmd::WriteConfigText {
                file: SettingsFile::Keymap,
                expect: hash,
                text: "[[bind]]\nkey = \"Ctrl+Alt+Y\"\ncommand = \"x.y\"\n".into(),
            },
        )
        .unwrap() else {
            panic!()
        };
        assert!(result.ok);
        assert_eq!(lock(&a.config).keymap.bind[0].key, "Ctrl+Alt+Y");
        let Reply::SettingsWritten { result } = dispatch(
            &a,
            Cmd::WriteConfigText {
                file: SettingsFile::Keymap,
                expect: result.hash.unwrap(),
                text: "[[bind]\n".into(),
            },
        )
        .unwrap() else {
            panic!()
        };
        assert!(!result.ok);
        assert_eq!(lock(&a.config).keymap.bind[0].key, "Ctrl+Alt+Y");
    }

    #[test]
    fn zotero_test_reports_an_unreachable_server() {
        let d = tempfile::tempdir().unwrap();
        let a = app(d.path());
        std::fs::create_dir_all(d.path().join("cfg")).unwrap();
        std::fs::write(
            d.path().join("cfg/config.toml"),
            "[zotero]\nurl = \"http://127.0.0.1:9\"\n",
        )
        .unwrap();
        crate::config_watch::config_changed(&a);
        let Reply::ConnectionTest { result } = dispatch(&a, Cmd::TestZotero).unwrap() else {
            panic!()
        };
        assert!(!result.ok);
        assert!(result.message.contains("127.0.0.1:9"));
    }

    #[test]
    fn zotero_test_names_a_missing_better_bibtex() {
        let m = yantt_zotero::mock::Mock::start(|_, path, _| {
            if path == "/connector/ping" {
                (200, "ok".into(), std::time::Duration::ZERO)
            } else {
                (404, "No endpoint found".into(), std::time::Duration::ZERO)
            }
        });
        let r = test_zotero(&m.url);
        assert!(!r.ok);
        assert!(
            r.message.contains("Better BibTeX is not installed"),
            "{}",
            r.message
        );
    }
}
