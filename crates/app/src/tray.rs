//! Tray icon: a menu with "Show", the commands of `[[tray.items]]` and "Quit".
//!
//! The icon exists only when the desktop has a StatusNotifier host: without one,
//! closing the window quits as before. Everything that decides something is
//! a pure function; the tauri and D-Bus parts are thin.

use crate::state::{AppState, lock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::menu::{IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Runtime};
use yantt_config::TrayConfig;
use yantt_core_types::CoreEvent;

/// Id of the tray icon.
const TRAY_ID: &str = "main";
/// Label of the main window.
const MAIN_WINDOW: &str = "main";
/// Menu id of "Show".
const ID_SHOW: &str = "show";
/// Menu id of "Quit".
const ID_QUIT: &str = "quit";
/// Prefix of the menu id of a configured item; the rest is its index.
const ID_ITEM: &str = "item:";

/// D-Bus name of the StatusNotifier watcher (the tray host announces itself there).
const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";

// ---- pure decisions -----------------------------------------------------------------

/// One row of the tray menu.
#[derive(Debug, Clone, PartialEq, Eq)]
enum MenuEntry {
    /// A clickable entry.
    Item {
        /// Menu id (see [`action_for`]).
        id: String,
        /// Shown text.
        label: String,
    },
    /// A separator line.
    Separator,
}

/// What a menu entry does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    /// Bring the main window to the front.
    Show,
    /// Show the window and run the palette command with this id.
    Run(String),
    /// Quit through the window's close handler.
    Quit,
}

/// The menu for `cfg`: Show, the configured items in order, a separator, Quit.
/// The config loader has already dropped items without a command or label.
fn menu_entries(cfg: &TrayConfig) -> Vec<MenuEntry> {
    let mut v = vec![MenuEntry::Item {
        id: ID_SHOW.to_owned(),
        label: "Show YANTT".to_owned(),
    }];
    for (i, it) in cfg.items.iter().enumerate() {
        v.push(MenuEntry::Item {
            id: format!("{ID_ITEM}{i}"),
            label: it.label.trim().to_owned(),
        });
    }
    v.push(MenuEntry::Separator);
    v.push(MenuEntry::Item {
        id: ID_QUIT.to_owned(),
        label: "Quit".to_owned(),
    });
    v
}

/// The action of menu id `id` under `cfg`; `None` for an id that is not ours or
/// an item that a config change has removed since the menu was built.
fn action_for(id: &str, cfg: &TrayConfig) -> Option<Action> {
    match id {
        ID_SHOW => Some(Action::Show),
        ID_QUIT => Some(Action::Quit),
        _ => {
            let i: usize = id.strip_prefix(ID_ITEM)?.parse().ok()?;
            Some(Action::Run(cfg.items.get(i)?.command.trim().to_owned()))
        }
    }
}

/// Whether a tray icon should exist.
fn wanted(cfg: &TrayConfig, host_present: bool) -> bool {
    cfg.enabled && host_present
}

/// Whether closing the window hides it (instead of quitting).
fn hides_on_close(cfg: &TrayConfig, tray_shown: bool) -> bool {
    cfg.close_to_tray && tray_shown
}

// ---- state shared with the UI -------------------------------------------------------

/// Tray state kept in [`AppState`].
#[derive(Default)]
pub struct TrayState {
    hide_on_close: AtomicBool,
    pending: Mutex<Vec<String>>,
    on_config: Mutex<Option<ConfigHook>>,
}

/// Called after the config was reloaded.
type ConfigHook = Arc<dyn Fn() + Send + Sync>;

/// Installs the function that [`config_reloaded`] calls (the tauri side).
fn set_config_hook(app: &AppState, hook: ConfigHook) {
    *lock(&app.tray.on_config) = Some(hook);
}

/// The config was reloaded: update the tray icon.
pub fn config_reloaded(app: &AppState) {
    let hook = lock(&app.tray.on_config).clone();
    if let Some(h) = hook {
        h();
    }
}

impl TrayState {
    /// Whether closing the window hides it right now.
    #[must_use]
    pub fn hide_on_close(&self) -> bool {
        self.hide_on_close.load(Ordering::SeqCst)
    }

    /// Stores the flag; true if it changed.
    fn set_hide_on_close(&self, v: bool) -> bool {
        self.hide_on_close.swap(v, Ordering::SeqCst) != v
    }

    /// Queues a command id until the UI takes it.
    fn push_command(&self, id: String) {
        lock(&self.pending).push(id);
    }

    /// Takes the queued command ids, oldest first.
    pub fn take_commands(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.pending))
    }
}

// ---- tray host detection ------------------------------------------------------------

/// Answers whether the desktop has a tray host. Never blocks (the answer is cached).
trait HostProbe: Send + Sync {
    /// A StatusNotifier watcher is on the session bus.
    fn present(&self) -> bool;
}

/// A host answer known by the caller (the new answer of a change notification).
struct Fixed(bool);

impl HostProbe for Fixed {
    fn present(&self) -> bool {
        self.0
    }
}

/// Cached ownership of [`WATCHER_NAME`] on the session bus, kept current by a
/// thread that follows `NameOwnerChanged`.
struct DbusHost {
    present: Arc<AtomicBool>,
}

impl HostProbe for DbusHost {
    fn present(&self) -> bool {
        self.present.load(Ordering::SeqCst)
    }
}

impl DbusHost {
    /// Connects to the session bus and starts following the watcher. `on_change`
    /// runs on the watcher thread whenever the answer changes. Without a session
    /// bus the host is reported absent.
    fn start(on_change: impl Fn(bool) + Send + Sync + 'static) -> Self {
        let present = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&present);
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("tray-host".to_owned())
            .spawn(move || watch_bus(&flag, &tx, Arc::new(on_change)));
        if spawned.is_ok() {
            // The first answer arrives within milliseconds; a stuck bus counts as absent.
            let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
        }
        Self { present }
    }
}

fn watch_bus(
    flag: &Arc<AtomicBool>,
    first: &std::sync::mpsc::Sender<()>,
    on_change: Arc<dyn Fn(bool) + Send + Sync>,
) {
    use dbus::blocking::Connection;
    use dbus::message::MatchRule;
    use std::time::Duration;
    let Ok(conn) = Connection::new_session() else {
        let _ = first.send(());
        return;
    };
    let seen = Arc::clone(flag);
    // Subscribe before asking, so that no change in between is lost.
    let rule = MatchRule::new_signal("org.freedesktop.DBus", "NameOwnerChanged")
        .with_sender("org.freedesktop.DBus");
    let sub = conn.add_match(
        rule,
        move |(name, _old, new): (String, String, String), _, _| {
            if name == WATCHER_NAME {
                let now = !new.is_empty();
                if seen.swap(now, Ordering::SeqCst) != now {
                    on_change(now);
                }
            }
            true
        },
    );
    if sub.is_err() {
        let _ = first.send(());
        return;
    }
    let proxy = conn.with_proxy(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        Duration::from_secs(1),
    );
    let owned: Result<(bool,), _> =
        proxy.method_call("org.freedesktop.DBus", "NameHasOwner", (WATCHER_NAME,));
    if let Ok((now,)) = owned {
        flag.store(now, Ordering::SeqCst);
    }
    let _ = first.send(());
    while conn.process(Duration::from_secs(60)).is_ok() {}
}

// ---- tauri side ---------------------------------------------------------------------

/// Brings the main window to the front (KWin may only flash it). Does nothing
/// without a window (not created yet, or already gone).
pub fn show_main<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Runs a menu action: Show raises the window, Run queues the command for the UI,
/// Quit asks the UI to close the way the close button does.
fn perform<R: Runtime>(app: &AppHandle<R>, state: &Arc<AppState>, action: Action) {
    let emit = state.emitter();
    match action {
        Action::Show => {
            show_main(app);
        }
        Action::Run(id) => {
            show_main(app);
            state.tray.push_command(id);
            emit(CoreEvent::TrayCommands);
        }
        Action::Quit => {
            // Whenever the window exists, the UI quits: only it can flush and ask
            // about unsaved notes, even if showing the window failed.
            if app.get_webview_window(MAIN_WINDOW).is_some() {
                show_main(app);
                emit(CoreEvent::QuitRequested);
            } else {
                // Off the main thread: the flush waits for an answer.
                let (app, state) = (app.clone(), Arc::clone(state));
                std::thread::spawn(move || {
                    crate::session::end_session_flush(&state, crate::session::FLUSH_TIMEOUT);
                    app.exit(0);
                });
            }
        }
    }
}

fn menu_items<R: Runtime>(
    app: &AppHandle<R>,
    entries: &[MenuEntry],
) -> tauri::Result<Vec<Box<dyn IsMenuItem<R>>>> {
    let mut items: Vec<Box<dyn IsMenuItem<R>>> = Vec::new();
    for e in entries {
        match e {
            MenuEntry::Item { id, label } => {
                items.push(Box::new(MenuItem::with_id(
                    app,
                    id.as_str(),
                    label,
                    true,
                    None::<&str>,
                )?));
            }
            MenuEntry::Separator => items.push(Box::new(PredefinedMenuItem::separator(app)?)),
        }
    }
    Ok(items)
}

fn build_menu<R: Runtime>(app: &AppHandle<R>, entries: &[MenuEntry]) -> tauri::Result<Menu<R>> {
    let items = menu_items(app, entries)?;
    let refs: Vec<&dyn IsMenuItem<R>> = items.iter().map(|b| &**b).collect();
    Menu::with_items(app, &refs)
}

/// What [`sync`] does about the icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    /// No icon wanted and none shown.
    Nothing,
    /// Wanted, not shown yet.
    Create,
    /// Shown but no longer wanted (disabled, or the host is gone).
    Remove,
    /// Shown and wanted: bring the menu up to date.
    Refresh,
}

/// What to do about the icon, given the config, the host and whether it exists.
fn plan(cfg: &TrayConfig, host_present: bool, exists: bool) -> Plan {
    match (wanted(cfg, host_present), exists) {
        (true, false) => Plan::Create,
        (true, true) => Plan::Refresh,
        (false, true) => Plan::Remove,
        (false, false) => Plan::Nothing,
    }
}

/// The menu of the icon, kept to change its items in place (the Linux backend
/// cannot replace a menu once set) and to register the menu handler only once.
struct TrayMenu<R: Runtime> {
    built: Mutex<Option<(Menu<R>, Vec<MenuEntry>)>>,
}

impl<R: Runtime> Default for TrayMenu<R> {
    fn default() -> Self {
        Self {
            built: Mutex::new(None),
        }
    }
}

/// Registers the menu handler (once per app: handlers of menu events cannot be removed,
/// and the icon may be created again later).
fn ensure_handler<R: Runtime>(app: &AppHandle<R>, state: &Arc<AppState>) {
    if !app.manage(TrayMenu::<R>::default()) {
        return;
    }
    let weak = Arc::downgrade(state);
    app.on_menu_event(move |app: &AppHandle<R>, ev: MenuEvent| {
        let Some(state) = weak.upgrade() else { return };
        let cfg = lock(&state.config).config.tray.clone();
        if let Some(a) = action_for(ev.id().as_ref(), &cfg) {
            perform(app, &state, a);
        }
    });
}

fn window_visible<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.get_webview_window(MAIN_WINDOW)
        .is_none_or(|w| w.is_visible().unwrap_or(true))
}

/// Brings the icon in line with the config and the host: creates it, removes it
/// (showing a hidden window first) or updates its menu, and tells the UI whether
/// closing hides. Call it on the main thread (see [`sync_later`]). Failing to create
/// the icon is not an error: the app then behaves as without a tray.
fn sync<R: Runtime>(app: &AppHandle<R>, state: &Arc<AppState>, host: &dyn HostProbe) -> Plan {
    ensure_handler(app, state);
    let cfg = lock(&state.config).config.tray.clone();
    let exists = app.tray_by_id(TRAY_ID).is_some();
    let plan = plan(&cfg, host.present(), exists);
    let mut shown = exists;
    match plan {
        Plan::Nothing => {}
        Plan::Create => match create(app, &cfg) {
            Ok(()) => shown = true,
            Err(e) => eprintln!("yantt: cannot create the tray icon: {e}"),
        },
        Plan::Remove => {
            // Show the window before the icon goes: nothing else could bring it back.
            if !window_visible(app) {
                show_main(app);
            }
            app.remove_tray_by_id(TRAY_ID);
            shown = false;
        }
        Plan::Refresh => {
            if let Err(e) = refresh(app, &cfg) {
                eprintln!("yantt: cannot update the tray menu: {e}");
            }
        }
    }
    let hide = hides_on_close(&cfg, shown);
    if state.tray.set_hide_on_close(hide) {
        (state.emitter())(CoreEvent::TrayChanged {
            hide_on_close: hide,
        });
    }
    plan
}

/// [`sync`] on the main thread, without waiting. Every `sync` runs there, so two
/// of them (host change and config change at once) never interleave.
fn sync_later<R: Runtime>(app: &AppHandle<R>, state: &Arc<AppState>, host: Arc<dyn HostProbe>) {
    let (a, s) = (app.clone(), Arc::clone(state));
    if let Err(e) = app.run_on_main_thread(move || {
        sync(&a, &s, &*host);
    }) {
        eprintln!("yantt: cannot update the tray icon: {e}");
    }
}

/// Creates the tray icon when the desktop has a tray host and keeps it current:
/// the host appearing or going away and a reloaded config update it. Call once
/// in the app's setup.
pub fn install<R: Runtime>(app: &AppHandle<R>, state: &Arc<AppState>) {
    let (a, s) = (app.clone(), Arc::clone(state));
    let host = Arc::new(DbusHost::start(move |now| {
        sync_later(&a, &s, Arc::new(Fixed(now)));
    }));
    sync(app, state, &*host);
    let (a, s, h) = (app.clone(), Arc::clone(state), Arc::clone(&host));
    set_config_hook(state, Arc::new(move || sync_later(&a, &s, h.clone())));
    app.manage(host);
}

fn create<R: Runtime>(app: &AppHandle<R>, cfg: &TrayConfig) -> tauri::Result<()> {
    let entries = menu_entries(cfg);
    let menu = build_menu(app, &entries)?;
    let mut b = TrayIconBuilder::<R>::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("YANTT")
        // Where the platform supports it, a left click shows the window and the
        // menu is for the right click. The Linux backend ignores both.
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.build(app)?;
    if let Some(m) = app.try_state::<TrayMenu<R>>() {
        *lock(&m.built) = Some((menu, entries));
    }
    Ok(())
}

/// Changes the items of the shown menu when the config's entries differ.
fn refresh<R: Runtime>(app: &AppHandle<R>, cfg: &TrayConfig) -> tauri::Result<()> {
    let Some(m) = app.try_state::<TrayMenu<R>>() else {
        return Ok(());
    };
    let mut g = lock(&m.built);
    let Some((menu, shown)) = g.as_mut() else {
        return Ok(());
    };
    let entries = menu_entries(cfg);
    if *shown == entries {
        return Ok(());
    }
    while !menu.items()?.is_empty() {
        menu.remove_at(0)?;
    }
    let items = menu_items(app, &entries)?;
    let refs: Vec<&dyn IsMenuItem<R>> = items.iter().map(|b| &**b).collect();
    menu.append_items(&refs)?;
    *shown = entries;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use yantt_config::TrayItem;

    fn item(command: &str, label: &str) -> TrayItem {
        TrayItem {
            command: command.to_owned(),
            label: label.to_owned(),
        }
    }

    fn ids(v: &[MenuEntry]) -> Vec<String> {
        v.iter()
            .map(|e| match e {
                MenuEntry::Item { id, .. } => id.clone(),
                MenuEntry::Separator => "-".to_owned(),
            })
            .collect()
    }

    #[test]
    fn default_menu_has_show_items_separator_quit() {
        let m = menu_entries(&TrayConfig::default());
        assert_eq!(ids(&m), ["show", "item:0", "item:1", "-", "quit"]);
        assert!(matches!(&m[1], MenuEntry::Item { label, .. } if label == "Quick Note"));
        assert!(matches!(&m[2], MenuEntry::Item { label, .. } if label == "New Task"));
    }

    #[test]
    fn empty_item_list_leaves_show_and_quit() {
        let cfg = TrayConfig {
            items: vec![],
            ..TrayConfig::default()
        };
        assert_eq!(ids(&menu_entries(&cfg)), ["show", "-", "quit"]);
    }

    #[test]
    fn duplicates_keep_their_own_entries() {
        let cfg = TrayConfig {
            items: vec![item("notes.capture", "A"), item("notes.capture", "A")],
            ..TrayConfig::default()
        };
        let m = menu_entries(&cfg);
        assert_eq!(ids(&m), ["show", "item:0", "item:1", "-", "quit"]);
        assert_eq!(
            action_for("item:0", &cfg),
            Some(Action::Run("notes.capture".to_owned()))
        );
        assert_eq!(
            action_for("item:1", &cfg),
            Some(Action::Run("notes.capture".to_owned()))
        );
    }

    #[test]
    fn menu_ids_map_to_actions() {
        let cfg = TrayConfig::default();
        assert_eq!(action_for("show", &cfg), Some(Action::Show));
        assert_eq!(action_for("quit", &cfg), Some(Action::Quit));
        assert_eq!(
            action_for("item:1", &cfg),
            Some(Action::Run("tasks.add".to_owned()))
        );
        // Stale or foreign ids do nothing.
        assert_eq!(action_for("item:9", &cfg), None);
        assert_eq!(action_for("item:x", &cfg), None);
        assert_eq!(action_for("other", &cfg), None);
    }

    #[test]
    fn tray_needs_the_config_and_a_host() {
        let on = TrayConfig::default();
        let off = TrayConfig {
            enabled: false,
            ..TrayConfig::default()
        };
        assert!(wanted(&on, true));
        assert!(!wanted(&on, false));
        assert!(!wanted(&off, true));
    }

    #[test]
    fn plan_follows_config_and_host() {
        let on = TrayConfig::default();
        let off = TrayConfig {
            enabled: false,
            ..TrayConfig::default()
        };
        assert_eq!(plan(&on, true, false), Plan::Create);
        assert_eq!(plan(&on, true, true), Plan::Refresh);
        assert_eq!(plan(&on, false, false), Plan::Nothing);
        // The host goes away, or the tray is switched off: the icon goes.
        assert_eq!(plan(&on, false, true), Plan::Remove);
        assert_eq!(plan(&off, true, true), Plan::Remove);
        assert_eq!(plan(&off, true, false), Plan::Nothing);
    }

    #[test]
    fn close_hides_only_with_a_tray_and_the_option() {
        let on = TrayConfig::default();
        let no_close = TrayConfig {
            close_to_tray: false,
            ..TrayConfig::default()
        };
        assert!(hides_on_close(&on, true));
        assert!(!hides_on_close(&on, false), "without a tray, close quits");
        assert!(!hides_on_close(&no_close, true));
    }

    #[test]
    fn commands_queue_until_taken() {
        let s = TrayState::default();
        s.push_command("a".into());
        s.push_command("b".into());
        assert_eq!(s.take_commands(), ["a", "b"]);
        assert!(s.take_commands().is_empty());
        assert!(s.set_hide_on_close(true));
        assert!(!s.set_hide_on_close(true));
        assert!(s.hide_on_close());
    }

    #[test]
    fn dbus_host_start_returns_with_or_without_a_bus() {
        let t = std::time::Instant::now();
        // Whether a tray host is present depends on the machine; only that
        // start never hangs (a missing or stuck bus counts as no host) is checked.
        let _ = DbusHost::start(|_| {});
        assert!(t.elapsed() < std::time::Duration::from_secs(5));
    }

    fn app_state() -> (tempfile::TempDir, Arc<AppState>) {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        std::fs::create_dir(&cfg).unwrap();
        let st = AppState::with_config_dir(d.path().join("s.json"), cfg);
        (d, st)
    }

    #[test]
    fn no_host_means_no_tray_and_close_quits() {
        let (_d, st) = app_state();
        let app = tauri::test::mock_app();
        assert_eq!(sync(app.handle(), &st, &Fixed(false)), Plan::Nothing);
        assert!(app.handle().tray_by_id(TRAY_ID).is_none());
        assert!(!st.tray.hide_on_close());
    }

    fn events(st: &AppState) -> Arc<Mutex<Vec<CoreEvent>>> {
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = Arc::clone(&log);
        st.set_emit(Arc::new(move |e| lock(&l).push(e)));
        log
    }

    #[test]
    fn quit_with_a_window_lets_the_ui_quit() {
        let (_d, st) = app_state();
        let app = tauri::test::mock_app();
        tauri::WebviewWindowBuilder::new(&app, MAIN_WINDOW, tauri::WebviewUrl::default())
            .build()
            .unwrap();
        let log = events(&st);
        perform(app.handle(), &st, Action::Quit);
        assert!(matches!(lock(&log).as_slice(), [CoreEvent::QuitRequested]));
    }

    #[test]
    fn quit_without_a_window_flushes_before_exiting() {
        let (_d, st) = app_state();
        let app = tauri::test::mock_app();
        let log = events(&st);
        perform(app.handle(), &st, Action::Quit);
        let t = std::time::Instant::now();
        while lock(&log).is_empty() && t.elapsed() < std::time::Duration::from_secs(5) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let ev = lock(&log).clone();
        assert!(
            matches!(ev.as_slice(), [CoreEvent::FlushRequested { .. }]),
            "{ev:?}"
        );
        if let CoreEvent::FlushRequested { id } = ev[0] {
            crate::session::flush_done(&st, id);
        }
    }

    #[test]
    fn a_reloaded_config_calls_the_hook() {
        let (_d, st) = app_state();
        config_reloaded(&st); // no hook: nothing happens
        let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = Arc::clone(&n);
        set_config_hook(
            &st,
            Arc::new(move || {
                c.fetch_add(1, Ordering::SeqCst);
            }),
        );
        crate::config_watch::config_changed(&st);
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn running_an_item_queues_it_and_tells_the_ui() {
        let (_d, st) = app_state();
        let app = tauri::test::mock_app();
        let log = events(&st);
        // No window: the command is still queued for when the UI is there.
        perform(app.handle(), &st, Action::Run("tasks.add".into()));
        assert_eq!(st.tray.take_commands(), ["tasks.add"]);
        assert!(matches!(lock(&log).as_slice(), [CoreEvent::TrayCommands]));
    }
}
