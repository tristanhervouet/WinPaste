mod clip;
mod db;
mod i18n;
mod settings;
mod sound;
mod toast;
mod sync;

use rusqlite::{params, Connection, OptionalExtension};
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
    let (keep_open, default_plain, sounds, notify) = {
        let s = state.settings.lock().unwrap();
        (s.keep_open_after_paste, s.default_paste == "plain", s.sound_paste, s.notify_paste)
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
        if sounds {
            sound::play_paste();
        }
        if notify {
            std::thread::sleep(std::time::Duration::from_millis(40));
            toast::show(toast::Kind::Paste, String::new());
        }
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
fn update_item(state: St, id: String, text: String, html: String, title: String) -> Result<(), String> {
    let title = clean_title(&title);
    let hash = db::content_hash(&text, &html);
    let preview: String = text.chars().take(600).collect();
    let meta = text.chars().count().to_string();
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE items SET text=?1, html=?2, preview=?3, meta=?4, hash=?5, title=?6, updated_at=?7
         WHERE id=?8 AND kind IN ('text','link')",
        params![text, html, preview, meta, hash, title, db::now_ms(), id],
    )
    .map_err(err)?;
    Ok(())
}

fn clean_title(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

/// Donne (ou retire, si vide) un titre à n'importe quel élément : texte, lien, image ou fichiers.
#[tauri::command]
fn set_item_title(state: St, id: String, title: String) -> Result<(), String> {
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE items SET title=?1, updated_at=?2 WHERE id=?3",
        params![clean_title(&title), db::now_ms(), id],
    )
    .map_err(err)?;
    Ok(())
}

/// Ajoute à la main un élément (texte, éventuellement enrichi), directement dans un dossier.
#[tauri::command]
fn add_item(
    state: St,
    text: String,
    html: String,
    title: String,
    folder_id: Option<String>,
) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("E:item_empty".into());
    }
    let conn = state.db.lock().unwrap();
    if let Some(f) = &folder_id {
        let exists: bool = conn
            .query_row("SELECT 1 FROM folders WHERE id=?1 AND deleted=0", params![f], |_| Ok(true))
            .optional()
            .map_err(err)?
            .unwrap_or(false);
        if !exists {
            return Err("E:folder_invalid".into());
        }
    }
    let kind = if (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && !trimmed.contains(char::is_whitespace)
    {
        "link"
    } else {
        "text"
    };
    let html = if kind == "link" { String::new() } else { html };
    let hash = db::content_hash(&text, &html);
    let preview: String = text.chars().take(600).collect();
    let meta = text.chars().count().to_string();
    let now = db::now_ms();
    conn.execute(
        "INSERT INTO items(id,kind,text,preview,meta,hash,source,folder_id,created_at,updated_at,html,title)
         VALUES(?1,?2,?3,?4,?5,?6,'',?7,?8,?8,?9,?10)",
        params![
            uuid::Uuid::new_v4().to_string(), kind, text, preview, meta, hash, folder_id, now, html,
            clean_title(&title)
        ],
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
fn create_folder(state: St, name: String, color: String, parent_id: Option<String>) -> Result<(), String> {
    let conn = state.db.lock().unwrap();
    let now = db::now_ms();
    // Un sous-dossier reprend la couleur de son parent (couleur vide = héritée).
    let color = match &parent_id {
        Some(p) => {
            check_parent(&conn, p, None)?;
            String::new()
        }
        None => color,
    };
    conn.execute(
        "INSERT INTO folders(id,name,color,created_at,updated_at,parent_id) VALUES(?1,?2,?3,?4,?4,?5)",
        params![uuid::Uuid::new_v4().to_string(), name.trim(), color, now, parent_id],
    )
    .map_err(err)?;
    Ok(())
}

/// Le parent doit être un dossier de premier niveau ; un dossier qui a des sous-dossiers
/// ne peut pas devenir lui-même un sous-dossier.
fn check_parent(conn: &Connection, parent: &str, child: Option<&str>) -> Result<(), String> {
    if child == Some(parent) {
        return Err("E:folder_invalid".into());
    }
    let p: Option<Option<String>> = conn
        .query_row("SELECT parent_id FROM folders WHERE id=?1 AND deleted=0", params![parent], |r| r.get(0))
        .optional()
        .map_err(err)?;
    match p {
        None => return Err("E:folder_invalid".into()),
        Some(Some(_)) => return Err("E:folder_depth".into()),
        Some(None) => {}
    }
    if let Some(c) = child {
        let has_kids: bool = conn
            .query_row("SELECT 1 FROM folders WHERE parent_id=?1 AND deleted=0 LIMIT 1", params![c], |_| Ok(true))
            .optional()
            .map_err(err)?
            .unwrap_or(false);
        if has_kids {
            return Err("E:folder_depth".into());
        }
    }
    Ok(())
}

/// Place un dossier sous un autre (un seul niveau), ou le remet au premier niveau.
#[tauri::command]
fn move_folder(state: St, id: String, parent_id: Option<String>) -> Result<(), String> {
    let conn = state.db.lock().unwrap();
    let now = db::now_ms();
    let current: Option<(String, Option<String>)> = conn
        .query_row("SELECT color,parent_id FROM folders WHERE id=?1 AND deleted=0", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .map_err(err)?;
    let Some((color, old_parent)) = current else { return Err("E:folder_invalid".into()) };
    let color = match &parent_id {
        Some(p) => {
            check_parent(&conn, p, Some(&id))?;
            color
        }
        None if color.is_empty() => {
            // Le dossier garde la couleur qu'il héritait jusque-là.
            old_parent
                .and_then(|p| {
                    conn.query_row("SELECT color FROM folders WHERE id=?1", params![p], |r| r.get::<_, String>(0)).ok()
                })
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| db::DEFAULT_FOLDER_COLOR.to_string())
        }
        None => color,
    };
    conn.execute(
        "UPDATE folders SET parent_id=?1, color=?2, updated_at=?3 WHERE id=?4",
        params![parent_id, color, now, id],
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
    // Une couleur vide (reprendre celle du parent) n'est permise que pour un sous-dossier.
    let valid = color.len() == 7
        && color.starts_with('#')
        && color[1..].chars().all(|c| c.is_ascii_hexdigit());
    let conn = state.db.lock().unwrap();
    if color.is_empty() {
        let is_sub: bool = conn
            .query_row("SELECT parent_id IS NOT NULL FROM folders WHERE id=?1", params![id], |r| r.get(0))
            .map_err(err)?;
        if !is_sub {
            return Err("E:color_invalid".into());
        }
    } else if !valid {
        return Err("E:color_invalid".into());
    }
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
    // Le dossier et ses sous-dossiers disparaissent ; leurs éléments retournent dans l'historique.
    let ids = "(SELECT id FROM folders WHERE id=?2 OR parent_id=?2)";
    conn.execute(&format!("UPDATE items SET folder_id=NULL, updated_at=?1 WHERE folder_id IN {ids}"), params![now, id])
        .map_err(err)?;
    conn.execute(&format!("UPDATE folders SET deleted=1, updated_at=?1 WHERE id IN {ids}"), params![now, id])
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

impl AppState {
    /// Vrai si la fenêtre ne doit pas se cacher toute seule à cause des réglages : écran affiché
    /// (le choix du dossier de synchronisation fait perdre le focus) ou modifications non enregistrées.
    fn settings_hold(&self) -> bool {
        self.settings_open.load(Ordering::Relaxed) || self.hold_open.load(Ordering::Relaxed)
    }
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
    apply_feedback(&app, &new);
    *state.settings.lock().unwrap() = new;
    apply_tray_language(&app);
    apply_taskbar(&app);
    let _ = app.emit("settings-changed", ());
    Ok(())
}

/// Met en route ce qu'exigent les options de son et de notification
/// (crochet clavier pour les collages et les coupes, fenêtre de notification).
fn apply_feedback(app: &AppHandle, s: &Settings) {
    sound::watch_keys(s.sound_paste, s.notify_paste, s.notify_copy);
    toast::prepare(app, s.notify_copy || s.notify_paste);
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
    let current = state.settings.lock().unwrap().clone();
    apply_feedback(app, &current);
    apply_tray_language(app);
    apply_taskbar(app);
    let _ = app.emit("settings-changed", ());
}

/// Relance l'application après l'installation d'une mise à jour.
/// Dessine un point orange (avec un liseré clair) dans le coin bas droit de l'icône.
fn badged_icon(base: &tauri::image::Image<'_>) -> tauri::image::Image<'static> {
    let (w, h) = (base.width(), base.height());
    let mut px = base.rgba().to_vec();
    let size = w.min(h) as f32;
    let r = size * 0.27;
    let (cx, cy) = (w as f32 - r - size * 0.02, h as f32 - r - size * 0.02);
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            // Anneau blanc puis disque orange, avec un bord adouci d'un pixel.
            let ring = (r + 0.5 - d).clamp(0.0, 1.0);
            if ring <= 0.0 {
                continue;
            }
            let dot = (r - size * 0.07 + 0.5 - d).clamp(0.0, 1.0);
            let i = ((y * w + x) * 4) as usize;
            let mix = |a: u8, b: u8, t: f32| (a as f32 * (1.0 - t) + b as f32 * t) as u8;
            for (k, c) in [255u8, 255, 255].iter().enumerate() {
                px[i + k] = mix(px[i + k], mix(*c, [245u8, 124, 0][k], dot), ring);
            }
            px[i + 3] = mix(px[i + 3], 255, ring);
        }
    }
    tauri::image::Image::new_owned(px, w, h)
}

/// Affiche ou retire le point orange « mise à jour disponible » sur l'icône de la zone de notification.
#[tauri::command]
fn set_update_badge(app: AppHandle, on: bool) {
    let Some(tray) = app.tray_by_id("main") else { return };
    let Some(base) = app.default_window_icon() else { return };
    let lang = i18n::resolve(&app.state::<Arc<AppState>>().settings.lock().unwrap().language);
    let t = i18n::tray(lang);
    let _ = tray.set_icon(Some(if on { badged_icon(base) } else { base.clone().to_owned() }));
    let _ = tray.set_tooltip(Some(if on { t.update_tip } else { "WinPaste" }));
}

#[tauri::command]
fn restart_app(app: AppHandle) {
    app.restart();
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

/// Si la fenêtre reste affichée après un collage, elle se comporte comme une fenêtre normale :
/// présente dans la barre des tâches (pour la réduire et la rouvrir) et pouvant passer derrière
/// les autres. Sinon elle reste au premier plan, hors de la barre des tâches.
/// Les réglages y sont toujours présents : leur barre de titre a un bouton « Réduire ».
fn apply_taskbar(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let state = app.state::<Arc<AppState>>();
        let keep = state.settings.lock().unwrap().keep_open_after_paste;
        let _ = w.set_skip_taskbar(!keep && !state.settings_open.load(Ordering::Relaxed));
        let _ = w.set_always_on_top(!keep);
    }
}

/// Ouvre ou ferme la vue des réglages : la fenêtre prend la taille d'une
/// fenêtre classique pendant les réglages, puis revient à la barre.
#[tauri::command]
fn set_window_mode(app: AppHandle, state: St, popup: bool) {
    state.settings_open.store(popup, Ordering::Relaxed);
    apply_taskbar(&app);
    apply_geometry(&app);
}

/// Position écran du point d'insertion du texte de la fenêtre active : (x, haut, bas).
/// Beaucoup d'applications (navigateurs, éditeurs maison) ne le signalent pas : on renvoie alors None.
pub(crate) fn text_caret() -> Option<(i32, i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
    };
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return None;
        }
        let tid = GetWindowThreadProcessId(fg, None);
        let mut gi = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(tid, &mut gi).ok()?;
        let r = gi.rcCaret;
        if gi.hwndCaret.is_invalid() || (r.right <= r.left && r.bottom <= r.top) {
            return None;
        }
        let mut top = POINT { x: r.left, y: r.top };
        let mut bottom = POINT { x: r.left, y: r.bottom };
        if !ClientToScreen(gi.hwndCaret, &mut top).as_bool() || !ClientToScreen(gi.hwndCaret, &mut bottom).as_bool() {
            return None;
        }
        // (0, 0) : ce que renvoient les applications qui n'ont pas de vrai point d'insertion.
        if top.x == 0 && top.y == 0 {
            return None;
        }
        Some((top.x, top.y, bottom.y))
    }
}

fn apply_geometry(app: &AppHandle) {
    let Some(w) = app.get_webview_window("main") else { return };
    // Une fenêtre agrandie ne prend pas la taille demandée : on la restaure d'abord.
    if w.is_maximized().unwrap_or(false) {
        let _ = w.unmaximize();
    }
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
            let gap = (6.0 * sf) as i32;
            // Près du point d'insertion du texte si l'application le signale, sinon près de la souris.
            let (x, top, bottom) = match text_caret() {
                Some(c) => c,
                None => {
                    let (mx, my) = app
                        .cursor_position()
                        .map(|p| (p.x as i32, p.y as i32))
                        .unwrap_or((px + pw / 2, py + ph / 2));
                    (mx, my, my + (14.0 * sf) as i32)
                }
            };
            let x = x.clamp(px, (px + pw - ww).max(px));
            // Sous la ligne de saisie si la place suffit, sinon au-dessus.
            let y = if bottom + gap + hh <= py + ph { bottom + gap } else { (top - gap - hh).max(py) };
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
    if !popup_like || !win.is_visible().unwrap_or(false) || win.is_minimized().unwrap_or(false) || win.is_maximized().unwrap_or(false) {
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
        // Réglages déjà à l'écran : on y revient sans les fermer ni perdre la saisie en cours.
        if app.state::<Arc<AppState>>().settings_hold() && w.is_visible().unwrap_or(false) {
            let _ = w.unminimize();
            let _ = w.set_focus();
            return;
        }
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
        let hold = app.state::<Arc<AppState>>().settings_hold();
        // Les réglages se ferment à la main, pas avec le raccourci.
        if !hold && w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) {
            let _ = w.hide();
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
        .plugin(tauri_plugin_updater::Builder::new().build())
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
            // WINPASTE_DATA_DIR : données séparées (démos, captures d'écran, tests).
            let dir = match std::env::var_os("WINPASTE_DATA_DIR") {
                Some(d) => std::path::PathBuf::from(d),
                None => app.path().app_data_dir()?,
            };
            std::fs::create_dir_all(dir.join("images"))?;
            let conn = db::open(&dir.join("winpaste.db"))?;
            let settings = Settings::load(&dir.join("settings.json")).sanitize();
            toast::init(app.handle());
            apply_feedback(app.handle(), &settings);
            let shortcut_str = settings.shortcut.clone();
            // Une mise à jour (désinstallation de l'ancienne version) peut effacer l'entrée de
            // démarrage de Windows : on la recrée si l'option est cochée.
            if settings.autostart && !app.autolaunch().is_enabled().unwrap_or(false) {
                let _ = app.autolaunch().enable();
            }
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
            TrayIconBuilder::with_id("main")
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
                        // tant que les réglages sont affichés, ou si l'utilisateur l'a demandé.
                        let keep = state.first_run.load(Ordering::Relaxed)
                            || state.settings_hold()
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
            update_item, set_item_title, add_item, move_item, create_folder, move_folder, rename_folder, set_folder_color, delete_folder,
            clear_history, set_paused, is_paused, hide_window, get_settings, set_settings,
            set_capturing, set_hold_open, set_window_mode, ack_interaction, minimize_window, restart_app, set_update_badge,
            sync::sync_status, sync::sync_enable, sync::sync_disable, sync::sync_now,
            sync::suggest_sync_dirs
        ])
        .run(tauri::generate_context!())
        .expect("error while running WinPaste");
}
