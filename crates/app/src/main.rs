//! YANTT desktop application.
//!
//! Run: `cd crates/app && npx --prefix ../../ui tauri dev` (builds the UI first;
//! there is no dev server). Build without bundling:
//! `cd crates/app && npx --prefix ../../ui tauri build --no-bundle`.
//! Set `YANTT_STATE_FILE` to use another state file and `YANTT_CONFIG_DIR` to use
//! another config directory.

#[cfg(all(feature = "devhook", debug_assertions))]
mod devhook;

use std::sync::Arc;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, Manager};
use yantt_app::assets::ScopeOp;
use yantt_app::{dispatch, state, terminal};
use yantt_core_types::{Cmd, CoreEvent, Reply, UiError, UiErrorKind};

/// Emits a core event to the UI.
fn emit_core(app: &AppHandle, ev: &CoreEvent) {
    if let Err(e) = app.emit("core", ev) {
        eprintln!("yantt: cannot emit event: {e}");
    }
}

mod commands {
    use super::*;

    /// The single IPC command; the UI calls it as `dispatch`.
    #[tauri::command]
    pub async fn dispatch(
        app: AppHandle,
        state: tauri::State<'_, Arc<state::AppState>>,
        cmd: Cmd,
    ) -> Result<Reply, UiError> {
        let st = Arc::clone(state.inner());
        let reply = tauri::async_runtime::spawn_blocking(move || dispatch::dispatch(&st, cmd))
            .await
            .map_err(|e| UiError {
                kind: UiErrorKind::Internal,
                message: e.to_string(),
            })??;
        if let Reply::Theme { theme } = &reply {
            emit_core(
                &app,
                &CoreEvent::ThemeChanged {
                    theme: theme.clone(),
                },
            );
        }
        Ok(reply)
    }

    fn app_err(e: impl std::fmt::Display) -> UiError {
        UiError {
            kind: UiErrorKind::Internal,
            message: e.to_string(),
        }
    }

    /// Opens a terminal; its raw output goes to `on_data` (an ArrayBuffer per message).
    /// `Channel` is not part of `Cmd`, hence a command of its own. The terminal
    /// commands below are synchronous on purpose: they only queue work, and Tauri
    /// runs synchronous commands in invocation order (keystrokes must not reorder).
    #[tauri::command]
    pub async fn term_open(
        state: tauri::State<'_, Arc<state::AppState>>,
        argv: Option<Vec<String>>,
        cols: u16,
        rows: u16,
        on_data: Channel<InvokeResponseBody>,
    ) -> Result<u32, UiError> {
        let st = Arc::clone(state.inner());
        tauri::async_runtime::spawn_blocking(move || {
            terminal::open(
                &st,
                argv,
                cols,
                rows,
                Box::new(move |bytes| {
                    if let Err(e) = on_data.send(InvokeResponseBody::Raw(bytes)) {
                        eprintln!("yantt: cannot send terminal output: {e}");
                    }
                }),
            )
        })
        .await
        .map_err(app_err)?
    }

    #[tauri::command]
    pub fn term_write(
        state: tauri::State<'_, Arc<state::AppState>>,
        id: u32,
        data: String,
        binary: bool,
    ) -> Result<(), UiError> {
        terminal::write(&state, id, &data, binary)
    }

    #[tauri::command]
    pub fn term_resize(
        state: tauri::State<'_, Arc<state::AppState>>,
        id: u32,
        cols: u16,
        rows: u16,
    ) -> Result<(), UiError> {
        terminal::resize(&state, id, cols, rows)
    }

    #[tauri::command]
    pub fn term_ack(
        state: tauri::State<'_, Arc<state::AppState>>,
        id: u32,
        bytes: usize,
    ) -> Result<(), UiError> {
        terminal::ack(&state, id, bytes)
    }

    /// A new output channel for a running terminal (resets flow control).
    #[tauri::command]
    pub fn term_attach(
        state: tauri::State<'_, Arc<state::AppState>>,
        id: u32,
        on_data: Channel<InvokeResponseBody>,
    ) -> Result<(), UiError> {
        terminal::attach(
            &state,
            id,
            Box::new(move |bytes| {
                if let Err(e) = on_data.send(InvokeResponseBody::Raw(bytes)) {
                    eprintln!("yantt: cannot send terminal output: {e}");
                }
            }),
        )
    }

    /// Pastes into a terminal if its foreground process is still `claude`.
    #[tauri::command]
    pub fn term_paste(
        state: tauri::State<'_, Arc<state::AppState>>,
        id: u32,
        text: String,
        bracketed: bool,
    ) -> Result<(), UiError> {
        terminal::paste(&state, id, &text, bracketed)
    }

    #[tauri::command]
    pub fn term_close(
        state: tauri::State<'_, Arc<state::AppState>>,
        id: u32,
    ) -> Result<(), UiError> {
        terminal::close(&state, id)
    }

    /// Name of the terminal's foreground process (for "Claude: Send Selection").
    #[tauri::command]
    pub fn term_foreground(
        state: tauri::State<'_, Arc<state::AppState>>,
        id: u32,
    ) -> Result<Option<String>, UiError> {
        terminal::foreground(&state, id)
    }
}

macro_rules! handlers {
    ($($extra:path),*) => {
        tauri::generate_handler![
            commands::dispatch,
            commands::term_open,
            commands::term_write,
            commands::term_resize,
            commands::term_ack,
            commands::term_attach,
            commands::term_paste,
            commands::term_close,
            commands::term_foreground
            $(, $extra)*
        ]
    };
}

fn main() {
    // First thing: `AppState::new` records the start `Instant`.
    let app_state = state::AppState::new(
        std::env::var_os("YANTT_STATE_FILE")
            .map_or_else(state::default_state_file, std::path::PathBuf::from),
    );
    let for_setup = Arc::clone(&app_state);
    let for_exit = Arc::clone(&app_state);
    let builder = tauri::Builder::default()
        // First, so that a second launch hands over to the running instance before
        // anything else starts: the running instance shows its window (it may be
        // hidden to the tray) and the new process exits.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            yantt_app::tray::on_second_launch(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(app_state)
        .setup(move |app| {
            let handle = app.handle().clone();
            for_setup.set_emit(Arc::new(move |ev| emit_core(&handle, &ev)));
            yantt_app::config_watch::install(&for_setup);
            let scope_app = app.handle().clone();
            yantt_app::assets::set_hook(
                &for_setup,
                Arc::new(move |op| {
                    let scope = scope_app.asset_protocol_scope();
                    let ScopeOp::Allow(p) = &op;
                    if let Err(e) = scope.allow_directory(p, true) {
                        eprintln!("yantt: cannot update the asset scope for {op:?}: {e}");
                    }
                }),
            );
            // The tray icon exists only when the desktop has a tray host (T2). The
            // host appearing or going away, and a changed config, update it.
            let (tray_app, tray_state) = (app.handle().clone(), Arc::clone(&for_setup));
            let host = Arc::new(yantt_app::tray::DbusHost::start(move |now| {
                let probe = Arc::new(yantt_app::tray::Fixed(now));
                yantt_app::tray::sync_later(&tray_app, &tray_state, probe);
            }));
            yantt_app::tray::sync(app.handle(), &for_setup, &*host);
            let (tray_app, tray_state, tray_host) = (
                app.handle().clone(),
                Arc::clone(&for_setup),
                Arc::clone(&host),
            );
            yantt_app::tray::set_config_hook(
                &for_setup,
                Arc::new(move || {
                    yantt_app::tray::sync_later(&tray_app, &tray_state, tray_host.clone());
                }),
            );
            app.manage(host);
            // SIGTERM/SIGHUP: the UI flushes unsaved notes, then the app exits (T1).
            let exit_app = app.handle().clone();
            if let Err(e) = yantt_app::session::install_signals(&for_setup, move || {
                exit_app.exit(0);
                // Should the event loop not stop, do not hang on.
                std::thread::sleep(std::time::Duration::from_secs(3));
                std::process::exit(0);
            }) {
                eprintln!("yantt: cannot handle SIGTERM and SIGHUP: {e}");
            }
            Ok(())
        });
    // Dev-only automation hook for scripts/gui (never in release builds).
    #[cfg(all(feature = "devhook", debug_assertions))]
    let builder = builder
        .plugin(devhook::plugin())
        .invoke_handler(handlers![devhook::devhook_result]);
    #[cfg(not(all(feature = "devhook", debug_assertions)))]
    let builder = builder.invoke_handler(handlers![]);
    let app = builder
        .build(tauri::generate_context!())
        .expect("error while building YANTT");
    app.run(move |_, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            // Unlink the socket and release the lock.
            yantt_app::indexer::shutdown(&for_exit);
            // SIGHUP, then SIGKILL after 2 s, for every terminal's process group.
            for_exit.terminals.shutdown();
        }
    });
}
