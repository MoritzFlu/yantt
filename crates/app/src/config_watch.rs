//! Watches the config directory and pushes reloaded configuration to the UI.

use crate::state::{AppState, lock};
use notify_debouncer_full::notify::{EventKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};
use std::sync::{Arc, Weak};
use std::time::Duration;
use yantt_core_types::CoreEvent;

/// Debounce timeout for config file events.
const DEBOUNCE: Duration = Duration::from_millis(200);

/// Guard that keeps the config watcher running; dropping it stops the watcher.
pub struct ConfigWatcher {
    _debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
}

/// Reloads the config, emits `ConfigChanged` (plus one toast with all warnings)
/// and, if the active theme is a user theme, pushes its current colours.
pub fn config_changed(app: &AppState) {
    let config = app.reload_config();
    let emit = app.emitter();
    if !config.warnings.is_empty() {
        emit(CoreEvent::Toast {
            message: format!("Config: {}", config.warnings.join("; ")),
        });
    }
    emit(CoreEvent::ConfigChanged { config });
    crate::tray::config_reloaded(app);
    // A quick-toggle override of this session wins over `theme` in config.toml.
    let active = lock(&app.inner)
        .persisted
        .theme
        .clone()
        .or_else(|| lock(&app.config).config.theme.clone());
    if let Some(id) = active
        && let Some(theme) = crate::dispatch::theme_payload(app, &id)
    {
        emit(CoreEvent::ThemeChanged { theme });
    }
}

/// Starts watching the config directory (created if missing). Handlers run on the
/// debouncer thread and hold only a weak reference to `app`.
///
/// # Errors
/// Fails if the directory cannot be created or watched.
pub fn start(app: &Arc<AppState>) -> Result<ConfigWatcher, String> {
    let dir = app.config_dir.clone();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let weak: Weak<AppState> = Arc::downgrade(app);
    let mut debouncer = new_debouncer(DEBOUNCE, None, move |res: DebounceEventResult| {
        let Some(app) = weak.upgrade() else { return };
        // Errors and access-only batches do not change files.
        let changed = match res {
            Ok(events) => events
                .iter()
                .any(|e| !matches!(e.event.kind, EventKind::Access(_))),
            Err(_) => true,
        };
        if changed {
            config_changed(&app);
        }
    })
    .map_err(|e| e.to_string())?;
    debouncer
        .watch(&dir, RecursiveMode::Recursive)
        .map_err(|e| e.to_string())?;
    Ok(ConfigWatcher {
        _debouncer: debouncer,
    })
}

/// Starts the watcher and stores it in `app`; failures only cost live reload.
pub fn install(app: &Arc<AppState>) {
    match start(app) {
        Ok(w) => *lock(&app.config_watcher) = Some(w),
        Err(e) => eprintln!("yantt: cannot watch the config directory: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Instant;

    fn capture(app: &AppState) -> Arc<Mutex<Vec<CoreEvent>>> {
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = Arc::clone(&log);
        app.set_emit(Arc::new(move |e| l.lock().unwrap().push(e)));
        log
    }

    #[test]
    fn reload_emits_config_and_one_joined_toast() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        std::fs::create_dir(&cfg).unwrap();
        let app = AppState::with_config_dir(d.path().join("s.json"), cfg.clone());
        let log = capture(&app);
        std::fs::write(
            cfg.join("config.toml"),
            "[editor]\nfont_size = 20\nbogus = 1\n",
        )
        .unwrap();
        std::fs::write(cfg.join("user.css"), "a{}").unwrap();
        config_changed(&app);
        let ev = log.lock().unwrap().clone();
        assert_eq!(ev.len(), 2, "{ev:?}");
        assert!(matches!(&ev[0], CoreEvent::Toast { message } if message.contains("bogus")));
        let CoreEvent::ConfigChanged { config } = &ev[1] else {
            panic!("{ev:?}")
        };
        assert_eq!(config.editor.font_size, 20);
        assert_eq!(config.user_css.as_deref(), Some("a{}"));
        // A broken file keeps the last good value.
        std::fs::write(cfg.join("config.toml"), "[editor\n").unwrap();
        config_changed(&app);
        assert_eq!(lock(&app.config).config.editor.font_size, 20);
    }

    #[test]
    fn user_theme_is_selectable_and_repushed() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        std::fs::create_dir_all(cfg.join("themes")).unwrap();
        std::fs::write(
            cfg.join("themes/mine.toml"),
            "version = 1\nname = \"Mine\"\nappearance = \"light\"\n[roles]\n\"editor.bg\" = \"#010203\"\n",
        )
        .unwrap();
        let app = AppState::with_config_dir(d.path().join("s.json"), cfg);
        let r =
            crate::dispatch::dispatch(&app, yantt_core_types::Cmd::SetTheme { id: "mine".into() })
                .unwrap();
        let yantt_core_types::Reply::Theme { theme } = r else {
            panic!()
        };
        assert_eq!(theme.appearance, "light");
        assert!(
            theme
                .css_vars
                .iter()
                .any(|(k, v)| k == "--y-editor-bg" && v == "#010203")
        );
        let yantt_core_types::Reply::Themes { themes } =
            crate::dispatch::dispatch(&app, yantt_core_types::Cmd::ListThemes).unwrap()
        else {
            panic!()
        };
        assert_eq!(themes.len(), 5);
        let log = capture(&app);
        config_changed(&app);
        assert!(
            log.lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, CoreEvent::ThemeChanged { theme } if theme.id == "mine"))
        );
    }

    #[test]
    fn open_config_file_creates_commented_default() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        let app = AppState::with_config_dir(d.path().join("s.json"), cfg.clone());
        let r = crate::dispatch::dispatch(
            &app,
            yantt_core_types::Cmd::OpenConfigFile {
                which: yantt_core_types::ConfigFileKind::Keymap,
            },
        )
        .unwrap();
        let yantt_core_types::Reply::Path { path } = r else {
            panic!()
        };
        assert_eq!(std::path::PathBuf::from(path), cfg.join("keymap.toml"));
        assert!(
            std::fs::read_to_string(cfg.join("keymap.toml"))
                .unwrap()
                .contains("[[bind]]")
        );
    }

    #[test]
    fn real_watcher_reloads_on_file_change() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        let app = AppState::with_config_dir(d.path().join("s.json"), cfg.clone());
        let log = capture(&app);
        let w = start(&app).unwrap();
        std::fs::write(cfg.join("config.toml"), "[editor]\nfont_size = 22\n").unwrap();
        let t = Instant::now();
        loop {
            let seen = log.lock().unwrap().iter().any(|e| {
                matches!(e, CoreEvent::ConfigChanged { config } if config.editor.font_size == 22)
            });
            if seen {
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(10), "no ConfigChanged");
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(w);
    }
}
