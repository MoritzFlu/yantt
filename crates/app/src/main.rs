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
use tauri::{AppHandle, Emitter, Manager};
use yantt_app::assets::ScopeOp;
use yantt_app::{dispatch, state};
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
            Ok(())
        });
    // Dev-only automation hook for scripts/gui (never in release builds).
    #[cfg(all(feature = "devhook", debug_assertions))]
    let builder = builder
        .plugin(devhook::plugin())
        .invoke_handler(tauri::generate_handler![
            commands::dispatch,
            devhook::devhook_result
        ]);
    #[cfg(not(all(feature = "devhook", debug_assertions)))]
    let builder = builder.invoke_handler(tauri::generate_handler![commands::dispatch]);
    let app = builder
        .build(tauri::generate_context!())
        .expect("error while building YANTT");
    app.run(move |_, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            // Unlink the socket and release the lock.
            yantt_app::indexer::shutdown(&for_exit);
        }
    });
}
