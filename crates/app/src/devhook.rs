//! Dev-only automation hook (Cargo feature `devhook`, debug builds only).
//!
//! Never compiled into release builds. Used by `scripts/gui/` so a CLI agent
//! can drive the app headlessly. When `YANTT_DEVHOOK_SOCK` is set, the app
//! listens on that Unix socket. Each connection sends one JS snippet (the body
//! of an async function) and closes its write side; the hook evaluates it in
//! the main webview and writes back one JSON line `{"ok":bool,"value":...}`.
//! An init script also buffers console output and uncaught errors in
//! `window.__devlog` (read it with `return window.__devlog`).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// JS run before any page script: captures console output and errors.
pub const INIT_SCRIPT: &str = r"
(() => {
  if (window.__devlog) return;
  const log = (window.__devlog = []);
  const fmt = (a) => { try { return typeof a === 'string' ? a : (a instanceof Error ? String(a) + (a.stack ? '\n' + a.stack : '') : JSON.stringify(a)); } catch { return String(a); } };
  for (const level of ['log', 'info', 'warn', 'error', 'debug']) {
    const orig = console[level].bind(console);
    console[level] = (...args) => { log.push({ t: Date.now(), level, msg: args.map(fmt).join(' ') }); orig(...args); };
  }
  window.addEventListener('error', (e) => log.push({ t: Date.now(), level: 'uncaught', msg: e.message + (e.error && e.error.stack ? '\n' + e.error.stack : '') + ' @' + e.filename + ':' + e.lineno }));
  window.addEventListener('unhandledrejection', (e) => log.push({ t: Date.now(), level: 'unhandledrejection', msg: fmt(e.reason) }));
})();
";

type Pending = Mutex<HashMap<u64, Sender<String>>>;

fn pending() -> &'static Pending {
    static P: OnceLock<Pending> = OnceLock::new();
    P.get_or_init(Pending::default)
}

/// Receives the result of an evaluated snippet (called from the injected JS).
#[tauri::command]
pub fn devhook_result(id: u64, payload: String) {
    if let Some(tx) = pending().lock().unwrap().remove(&id) {
        let _ = tx.send(payload);
    }
}

/// Plugin that injects [`INIT_SCRIPT`] and starts the listener.
pub fn plugin<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("devhook")
        .js_init_script(INIT_SCRIPT.to_string())
        .setup(|app, _| {
            start(app.clone());
            Ok(())
        })
        .build()
}

/// Starts the socket listener if `YANTT_DEVHOOK_SOCK` is set.
fn start<R: tauri::Runtime>(app: AppHandle<R>) {
    let Some(path) = std::env::var_os("YANTT_DEVHOOK_SOCK") else {
        return;
    };
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("yantt devhook: cannot bind socket: {e}");
            return;
        }
    };
    eprintln!("yantt devhook: listening");
    std::thread::spawn(move || {
        let mut next_id = 0u64;
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            next_id += 1;
            let id = next_id;
            let app = app.clone();
            std::thread::spawn(move || {
                let mut js = String::new();
                if conn.read_to_string(&mut js).is_err() {
                    return;
                }
                let reply = eval(&app, id, &js);
                let _ = conn.write_all(reply.as_bytes());
                let _ = conn.write_all(b"\n");
            });
        }
    });
}

fn eval<R: tauri::Runtime>(app: &AppHandle<R>, id: u64, js: &str) -> String {
    let Some(win) = app.get_webview_window("main") else {
        return r#"{"ok":false,"value":"no main window"}"#.into();
    };
    let (tx, rx) = channel();
    pending().lock().unwrap().insert(id, tx);
    let wrapped = format!(
        r"(async () => {{
  let out;
  try {{
    const v = await (async () => {{
{js}
}})();
    out = {{ ok: true, value: v === undefined ? null : v }};
  }} catch (e) {{ out = {{ ok: false, value: String(e) + (e && e.stack ? '\n' + e.stack : '') }}; }}
  let payload;
  try {{ payload = JSON.stringify(out); }} catch (e) {{ payload = JSON.stringify({{ ok: out.ok, value: String(out.value) }}); }}
  window.__TAURI_INTERNALS__.invoke('devhook_result', {{ id: {id}, payload }});
}})();"
    );
    if let Err(e) = win.eval(&wrapped) {
        pending().lock().unwrap().remove(&id);
        return serde_json::json!({"ok": false, "value": e.to_string()}).to_string();
    }
    rx.recv_timeout(Duration::from_secs(30))
        .unwrap_or_else(|_| {
            pending().lock().unwrap().remove(&id);
            r#"{"ok":false,"value":"timeout (30 s) or JS syntax error"}"#.into()
        })
}
