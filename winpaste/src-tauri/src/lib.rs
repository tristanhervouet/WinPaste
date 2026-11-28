mod clip;
mod db;
mod i18n;
mod settings;
mod sync;

use rusqlite::{params, Connection};
use settings::Settings;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WindowEvent, Wry,
};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

/// Position et taille (en pixels physiques) de la fenêtre en mode « Fenêtre ».
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

pub struct AppState {
    pub db: Mutex<Connection>,
    pub dir: PathBuf,
    pub paused: AtomicBool,
    pub ignore_seq: AtomicU32,
    pub settings: Mutex<Settings>,
    /// Vrai pendant la saisie d'un nouveau raccourci dans les réglages.
    pub capturing: AtomicBool,
    pub sync: Mutex<sync::Runtime>,
    /// Vrai après un lancement par l'installateur, jusqu'au premier clic dans la fenêtre :
    /// elle ne se cache pas toute seule pour que la première ouverture soit visible.
    pub first_run: AtomicBool,
    /// Vrai tant que des réglages modifiés ne sont pas enregistrés : la fenêtre ne se ferme pas.
    pub hold_open: AtomicBool,
    /// Vrai quand l'écran des réglages est affiché (la fenêtre garde alors la taille d'une fenêtre classique).
    pub settings_open: AtomicBool,
    /// Dernière fenêtre active qui n'est pas WinPaste : c'est là que le collage doit aller.
    pub prev_hwnd: AtomicIsize,
    /// Dernière position/taille choisie par l'utilisateur pour la fenêtre (conservée jusqu'à la fermeture de WinPaste).
    pub popup_rect: Mutex<Option<Rect>>,
}

struct TrayItems {
    show: MenuItem<Wry>,
    pause: CheckMenuItem<Wry>,
    quit: MenuItem<Wry>,
}

type St<'a> = State<'a, Arc<AppState>>;

fn err<E: ToString>(e: E) -> String {
    e.to_string()
}

#[tauri::command]
fn list_items(state: St, query: String, scope: String) -> Result<Vec<db::Item>, String> {
    let conn = state.db.lock().unwrap();
    db::list_items(&conn, &query, &scope, 200).map_err(err)
}

#[tauri::command]
fn overview(state: St) -> Result<db::Overview, String> {
    let conn = state.db.lock().unwrap();
    db::overview(&conn).map_err(err)
}

/// `mode` : "plain" (texte brut), "rich" (texte enrichi) ou "default" (réglage de l'utilisateur).
#[tauri::command]
fn paste_item(app: AppHandle, state: St, id: String, mode: String) -> Result<(), String> {
    let (keep_open, default_plain) = {
        let s = state.settings.lock().unwrap();
        (s.keep_open_after_paste, s.default_paste == "plain")
    };
    let plain = match mode.as_str() {
        "plain" => true,
        "rich" => false,
        _ => default_plain,
    };
    clip::write_item(&state, &id, plain)?;
    if !keep_open {
        clip::hide_main(&app);
    }
    let prev = state.prev_hwnd.load(Ordering::Relaxed);
    std::thread::spawn(move || {
        // Rend le focus à l'application où coller, puis envoie Ctrl+V.
        std::thread::sleep(std::time::Duration::from_millis(60));
        clip::focus_window(prev);
        std::thread::sleep(std::time::Duration::from_millis(90));
        clip::send_ctrl_v();
    });
    let _ = app.emit("clipboard-changed", ());
    Ok(())
}

#[tauri::command]
fn toggle_pin(state: St, id: String) -> Result<(), String> {
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE items SET pinned=1-pinned, updated_at=?1 WHERE id=?2",
        params![db::now_ms(), id],
    )
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
fn delete_item(state: St, id: String) -> Result<(), String> {
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE items SET deleted=1, updated_at=?1 WHERE id=?2",
        params![db::now_ms(), id],
    )
    .map_err(err)?;
    Ok(())
}

/// Version enrichie (HTML nettoyé par l'interface) d'un élément, pour l'éditeur.
#[tauri::command]
fn get_item_html(state: St, id: String) -> Result<String, String> {
    let conn = state.db.lock().unwrap();
    Ok(db::get_item(&conn, &id).map_err(err)?.map(|i| i.3).unwrap_or_default())
}

/// Enregistre le texte brut et, s'il y en a une, la version enrichie.
#[tauri::command]
fn update_item(state: St, id: String, text: String, html: String) -> Result<(), String> {
    let hash = db::content_hash(&text, &html);
    let preview: String = text.chars().take(600).collect();
    let meta = text.chars().count().to_string();
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE items SET text=?1, html=?2, preview=?3, meta=?4, hash=?5, updated_at=?6
         WHERE id=?7 AND kind IN ('text','link')",
        params![text, html, preview, meta, hash, db::now_ms(), id],
    )
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
fn move_item(state: St, id: String, folder_id: Option<String>) -> Result<(), String> {
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE items SET folder_id=?1, updated_at=?2 WHERE id=?3",
        params![folder_id, db::now_ms(), id],
    )
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
fn create_folder(state: St, name: String, color: String) -> Result<(), String> {
    let conn = state.db.lock().unwrap();
    let now = db::now_ms();
    conn.execute(
        "INSERT INTO folders(id,name,color,created_at,updated_at) VALUES(?1,?2,?3,?4,?4)",
        params![uuid::Uuid::new_v4().to_string(), name.trim(), color, now],
    )
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
fn rename_folder(state: St, id: String, name: String) -> Result<(), String> {
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE folders SET name=?1, updated_at=?2 WHERE id=?3",
        params![name.trim(), db::now_ms(), id],
    )
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
fn set_folder_color(state: St, id: String, color: String) -> Result<(), String> {
    // N'accepte que #RRGGBB : la couleur est ensuite utilisée dans des styles de l'interface.
    let valid = color.len() == 7
        && color.starts_with('#')
        && color[1..].chars().all(|c| c.is_ascii_hexdigit());
    if !valid {
        return Err("E:color_invalid".into());
    }
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE folders SET color=?1, updated_at=?2 WHERE id=?3",
        params![color, db::now_ms(), id],
    )
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
fn delete_folder(state: St, id: String) -> Result<(), String> {
    let conn = state.db.lock().unwrap();
    let now = db::now_ms();
    conn.execute("UPDATE items SET folder_id=NULL, updated_at=?1 WHERE folder_id=?2", params![now, id])
        .map_err(err)?;
    conn.execute("UPDATE folders SET deleted=1, updated_at=?1 WHERE id=?2", params![now, id])
        .map_err(err)?;
    Ok(())
}

#[tauri::command]
fn clear_history(state: St) -> Result<(), String> {
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE items SET deleted=1, updated_at=?1 WHERE pinned=0 AND folder_id IS NULL AND deleted=0",
        params![db::now_ms()],
    )
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
fn set_paused(state: St, paused: bool) {
    state.paused.store(paused, Ordering::Relaxed);
}

#[tauri::command]
fn is_paused(state: St) -> bool {
    state.paused.load(Ordering::Relaxed)
}

#[tauri::command]
fn hide_window(app: AppHandle) {
    clip::hide_main(&app);
}

#[derive(serde::Serialize)]
struct SettingsView {
    settings: Settings,
    images_dir: String,
    /// Langue réellement utilisée ("fr" ou "en"), après résolution de "auto".
    language: String,
}

#[tauri::command]
fn get_settings(state: St) -> SettingsView {
    let settings = state.settings.lock().unwrap().clone();
    let language = i18n::resolve(&settings.language).to_string();
    SettingsView {
        settings,
        images_dir: state.dir.join("images").to_string_lossy().into_owned(),
        language,
    }
}

fn apply_tray_language(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>();
    let lang = i18n::resolve(&state.settings.lock().unwrap().language);
    let t = i18n::tray(lang);
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.show.set_text(t.show);
        let _ = items.pause.set_text(t.pause);
        let _ = items.quit.set_text(t.quit);
    }
}

#[tauri::command]
fn set_settings(app: AppHandle, state: St, settings: Settings) -> Result<(), String> {
    let old = state.settings.lock().unwrap().clone();
    let mut new = settings;
    // Ces champs sont gérés par le moteur de synchronisation, pas par l'écran de réglages.
    new.device_id = old.device_id.clone();
    new.sync_enabled = old.sync_enabled;
    new.sync_dir = old.sync_dir.clone();
    new.settings_updated_at = old.settings_updated_at;
    let mut new = new.sanitize();
    if new.synced() != old.synced() {
        new.settings_updated_at = db::now_ms();
    }

    if new.shortcut != old.shortcut {
        let sc: Shortcut = new.shortcut.parse().map_err(|_| "E:shortcut_invalid".to_string())?;
        if sc.mods.is_empty() {
            return Err("E:shortcut_mods".into());
        }
        let gs = app.global_shortcut();
        if let Ok(old_sc) = old.shortcut.parse::<Shortcut>() {
            let _ = gs.unregister(old_sc);
        }
        if gs.register(sc).is_err() {
            if let Ok(old_sc) = old.shortcut.parse::<Shortcut>() {
                let _ = gs.register(old_sc);
            }
            return Err("E:shortcut_taken".into());
        }
    }

    if new.autostart != old.autostart {
        let al = app.autolaunch();
        let r = if new.autostart { al.enable() } else { al.disable() };
        r.map_err(|_| "E:autostart".to_string())?;
    }

    new.save(&state.dir.join("settings.json")).map_err(err)?;
    *state.settings.lock().unwrap() = new;
    apply_tray_language(&app);
    apply_taskbar(&app);
    let _ = app.emit("settings-changed", ());
    Ok(())
}

/// Applique à chaud des réglages venus d'un autre PC par la synchronisation (déjà enregistrés).
pub(crate) fn apply_synced_settings(app: &AppHandle, old: &Settings) {
    let state = app.state::<Arc<AppState>>();
    let new_shortcut = state.settings.lock().unwrap().shortcut.clone();
    if new_shortcut != old.shortcut {
        let gs = app.global_shortcut();
        if let Ok(old_sc) = old.shortcut.parse::<Shortcut>() {
            let _ = gs.unregister(old_sc);
        }
        let ok = new_shortcut
            .parse::<Shortcut>()
            .ok()
            .filter(|sc| !sc.mods.is_empty())
            .map(|sc| gs.register(sc).is_ok())
            .unwrap_or(false);
        if !ok {
            // Raccourci indisponible sur ce PC : on garde l'ancien.
            if let Ok(old_sc) = old.shortcut.parse::<Shortcut>() {
                let _ = gs.register(old_sc);
            }
            let mut s = state.settings.lock().unwrap();
            s.shortcut = old.shortcut.clone();
            let _ = s.save(&state.dir.join("settings.json"));
        }
    }
    apply_tray_language(app);
    apply_taskbar(app);
    let _ = app.emit("settings-changed", ());
}

#[tauri::command]
fn ack_interaction(state: St) {
    state.first_run.store(false, Ordering::Relaxed);
}

#[tauri::command]
fn set_capturing(state: St, on: bool) {
    state.capturing.store(on, Ordering::Relaxed);
}

/// Appelé par l'écran des réglages tant que des modifications ne sont pas enregistrées.
#[tauri::command]
fn set_hold_open(state: St, on: bool) {
    state.hold_open.store(on, Ordering::Relaxed);
}

/// Réduit la fenêtre dans la barre des tâches (quand elle reste affichée après un collage).
#[tauri::command]
fn minimize_window(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.minimize();
    }
}

/// La fenêtre n'apparaît dans la barre des tâches que si elle reste affichée après un collage :
/// c'est ce qui permet alors de la réduire et de la rouvrir.
fn apply_taskbar(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let keep = app.state::<Arc<AppState>>().settings.lock().unwrap().keep_open_after_paste;
        let _ = w.set_skip_taskbar(!keep);
    }
}

/// Ouvre ou ferme la vue des réglages : la fenêtre prend la taille d'une
/// fenêtre classique pendant les réglages, puis revient à la barre.
#[tauri::command]
fn set_window_mode(app: AppHandle, state: St, popup: bool) {
    state.settings_open.store(popup, Ordering::Relaxed);
    apply_geometry(&app);
}

fn apply_geometry(app: &AppHandle) {
    let Some(w) = app.get_webview_window("main") else { return };
    let state = app.state::<Arc<AppState>>();
    let s = state.settings.lock().unwrap().clone();
    let force_popup = state.settings_open.load(Ordering::Relaxed);
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(mon) = monitor else {
        let _ = w.center();
        return;
    };
    let wa = mon.work_area();
    let sf = mon.scale_factor();
    let (px, py) = (wa.position.x, wa.position.y);
    let (pw, ph) = (wa.size.width as i32, wa.size.height as i32);
    let layout = if force_popup { "popup" } else { s.layout.as_str() };
    let t = (s.strip_size as f64 * sf) as i32;
    let (x, y, wd, ht) = match layout {
        "compact" => {
            let ww = ((400.0 * sf) as i32).min(pw);
            let hh = ((560.0 * sf) as i32).min(ph);
            let (cx, cy) = app
                .cursor_position()
                .map(|p| (p.x as i32, p.y as i32))
                .unwrap_or((px + pw / 2, py + ph / 2));
            let gap = (14.0 * sf) as i32;
            let x = (cx + gap).clamp(px, px + pw - ww);
            // Sous le curseur si la place suffit, sinon au-dessus.
            let y = if cy + gap + hh <= py + ph { cy + gap } else { (cy - gap - hh).max(py) };
            (x, y, ww, hh)
        }
        "bottom" => (px, py + ph - t, pw, t),
        "top" => (px, py, pw, t),
        "left" => (px, py, t, ph),
        "right" => (px + pw - t, py, t, ph),
        _ => match saved_rect_if_visible(app, &state) {
            // Position et taille choisies par l'utilisateur, tant qu'elles sont encore sur un écran.
            Some(r) => (r.x, r.y, r.w as i32, r.h as i32),
            None => {
                let ww = ((820.0 * sf) as i32).min(pw);
                let hh = ((560.0 * sf) as i32).min(ph);
                (px + (pw - ww) / 2, py + (ph - hh) / 2, ww, hh)
            }
        },
    };
    // L'ombre de Windows ajoute une bordure invisible qui ferait déborder la barre.
    let _ = w.set_shadow(layout == "popup" || layout == "compact");
    // Seule la fenêtre classique se redimensionne ; les barres occupent toute la largeur ou la hauteur.
    let resizable = layout == "popup";
    let _ = w.set_resizable(resizable);
    let min = resizable.then(|| PhysicalSize::new((520.0 * sf) as u32, (360.0 * sf) as u32));
    let _ = w.set_min_size(min);
    let _ = w.set_size(PhysicalSize::new(wd.max(1) as u32, ht.max(1) as u32));
    let _ = w.set_position(PhysicalPosition::new(x, y));
}

/// Renvoie la position mémorisée si elle est encore (au moins en partie) sur un écran.
fn saved_rect_if_visible(app: &AppHandle, state: &AppState) -> Option<Rect> {
    let r = (*state.popup_rect.lock().unwrap())?;
    let (cx, cy) = (r.x + (r.w as i32) / 2, r.y + (r.h as i32) / 2);
    let on_screen = app.available_monitors().ok()?.iter().any(|m| {
        let wa = m.work_area();
        cx >= wa.position.x
            && cx < wa.position.x + wa.size.width as i32
            && cy >= wa.position.y
            && cy < wa.position.y + wa.size.height as i32
    });
    on_screen.then_some(r)
}

/// Mémorise la position et la taille quand l'utilisateur déplace ou redimensionne la fenêtre.
fn remember_popup_rect(win: &tauri::WebviewWindow) {
    let state = win.app_handle().state::<Arc<AppState>>();
    let popup_like = state.settings_open.load(Ordering::Relaxed)
        || state.settings.lock().unwrap().layout == "popup";
    if !popup_like || !win.is_visible().unwrap_or(false) || win.is_minimized().unwrap_or(false) {
        return;
    }
    let (Ok(p), Ok(s)) = (win.outer_position(), win.inner_size()) else { return };
    // Ignore les états transitoires (fenêtre minimisée ou en cours de création).
    if s.width < 300 || s.height < 200 || p.x < -10_000 || p.y < -10_000 {
        return;
    }
    *state.popup_rect.lock().unwrap() = Some(Rect { x: p.x, y: p.y, w: s.width, h: s.height });
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        apply_taskbar(app);
        let _ = w.unminimize();
        apply_geometry(app);
        let _ = w.show();
        let _ = w.set_focus();
        let _ = app.emit("popup-shown", ());
    }
}

fn toggle_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let hold = app.state::<Arc<AppState>>().hold_open.load(Ordering::Relaxed);
        // Des réglages non enregistrés empêchent de fermer la fenêtre.
        if !hold && w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) {
            let _ = w.hide();
        } else if hold && w.is_visible().unwrap_or(false) {
            let _ = w.set_focus();
        } else {
            show_main(app);
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Un seul WinPaste à la fois : relancer l'application ouvre la fenêtre existante.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed
                        && !app.state::<Arc<AppState>>().capturing.load(Ordering::Relaxed)
                    {
                        toggle_main(app);
                    }
                })
                .build(),
        )
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(dir.join("images"))?;
            let conn = db::open(&dir.join("winpaste.db"))?;
            let settings = Settings::load(&dir.join("settings.json")).sanitize();
            let shortcut_str = settings.shortcut.clone();
            // Garde l'identifiant de cet ordinateur d'un lancement à l'autre.
            let _ = settings.save(&dir.join("settings.json"));
            let sync_rt = sync::Runtime {
                key: if settings.sync_enabled { sync::load_key(&dir) } else { None },
                ..Default::default()
            };
            let lang = i18n::resolve(&settings.language);
            let state = Arc::new(AppState {
                db: Mutex::new(conn),
                dir,
                paused: AtomicBool::new(false),
                ignore_seq: AtomicU32::new(0),
                settings: Mutex::new(settings),
                capturing: AtomicBool::new(false),
                sync: Mutex::new(sync_rt),
                first_run: AtomicBool::new(std::env::args().any(|a| a == "--show")),
                hold_open: AtomicBool::new(false),
                settings_open: AtomicBool::new(false),
                prev_hwnd: AtomicIsize::new(0),
                popup_rect: Mutex::new(None),
            });
            app.manage(state.clone());
            clip::start_listener(app.handle().clone(), state.clone());
            clip::start_focus_tracker(state.clone());
            sync::start_loop(app.handle().clone(), state.clone());

            match shortcut_str.parse::<Shortcut>() {
                Ok(sc) => {
                    if let Err(e) = app.global_shortcut().register(sc) {
                        eprintln!("Shortcut {shortcut_str} unavailable: {e}");
                    }
                }
                Err(e) => eprintln!("Shortcut {shortcut_str} invalid: {e}"),
            }

            let t = i18n::tray(lang);
            let show = MenuItem::with_id(app, "show", t.show, true, None::<&str>)?;
            let pause = CheckMenuItem::with_id(app, "pause", t.pause, true, false, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", t.quit, true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &pause, &quit])?;
            let pause_item = pause.clone();
            app.manage(TrayItems { show, pause, quit });
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("WinPaste")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "show" => show_main(app),
                    "pause" => {
                        let paused = pause_item.is_checked().unwrap_or(false);
                        app.state::<Arc<AppState>>().paused.store(paused, Ordering::Relaxed);
                        let _ = app.emit("paused-changed", paused);
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;

            apply_taskbar(app.handle());
            if let Some(w) = app.get_webview_window("main") {
                let win = w.clone();
                w.on_window_event(move |e| match e {
                    WindowEvent::Focused(false) => {
                        let state = win.app_handle().state::<Arc<AppState>>();
                        // La fenêtre reste affichée : après l'installation (jusqu'au premier clic),
                        // avec des réglages non enregistrés, ou si l'utilisateur l'a demandé.
                        let keep = state.first_run.load(Ordering::Relaxed)
                            || state.hold_open.load(Ordering::Relaxed)
                            || state.settings.lock().unwrap().keep_open_after_paste;
                        if !keep {
                            let _ = win.hide();
                        }
                    }
                    WindowEvent::Moved(_) | WindowEvent::Resized(_) => remember_popup_rect(&win),
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        let _ = win.hide();
                    }
                    _ => {}
                });
            }
            // Lancé par l'installateur : montre la fenêtre une première fois.
            if std::env::args().any(|a| a == "--show") {
                show_main(app.handle());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_items, overview, paste_item, toggle_pin, delete_item, get_item_html,
            update_item, move_item, create_folder, rename_folder, set_folder_color, delete_folder,
            clear_history, set_paused, is_paused, hide_window, get_settings, set_settings,
            set_capturing, set_hold_open, set_window_mode, ack_interaction, minimize_window,
            sync::sync_status, sync::sync_enable, sync::sync_disable, sync::sync_now,
            sync::suggest_sync_dirs
        ])
        .run(tauri::generate_context!())
        .expect("error while running WinPaste");
}
