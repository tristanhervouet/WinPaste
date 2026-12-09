use crate::db::{self, NewItem};
use crate::AppState;
use base64::Engine;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

const MAX_TEXT: usize = 2_000_000;
const MAX_IMAGE_BYTES: usize = 40_000_000;

fn sha(bytes: &[u8]) -> String {
    db::sha_hex(bytes)
}

fn is_excluded() -> bool {
    // Formats utilisés par les gestionnaires de mots de passe pour demander
    // qu'une copie ne soit pas enregistrée.
    for name in [
        "ExcludeClipboardContentFromMonitorProcessing",
        "Clipboard Viewer Ignore",
    ] {
        if let Some(id) = clipboard_win::register_format(name) {
            if clipboard_win::is_format_avail(id.get()) {
                return true;
            }
        }
    }
    false
}

fn foreground_app() -> String {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return String::new();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        std::path::Path::new(&path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

fn png_bytes(rgba: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let img = image::RgbaImage::from_raw(w, h, rgba.to_vec())?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

pub fn thumb_data_url(rgba: &[u8], w: u32, h: u32) -> Option<String> {
    let img = image::RgbaImage::from_raw(w, h, rgba.to_vec())?;
    let t = image::imageops::thumbnail(&img, 96, (96 * h / w.max(1)).clamp(1, 96));
    let mut out = std::io::Cursor::new(Vec::new());
    t.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(out.into_inner())
    ))
}

fn capture(app: &AppHandle, state: &AppState) {
    if !state.settings.lock().unwrap().capture_protected && is_excluded() {
        return;
    }
    let mut cb = match arboard::Clipboard::new() {
        Ok(c) => c,
        Err(_) => return,
    };
    let source = foreground_app();

    // Fichiers copiés depuis l'Explorateur (format CF_HDROP).
    if clipboard_win::is_format_avail(clipboard_win::formats::CF_HDROP) {
        drop(cb);
        let files: Vec<String> =
            clipboard_win::get_clipboard(clipboard_win::formats::FileList).unwrap_or_default();
        if files.is_empty() {
            return;
        }
        let text = files.join("\n");
        let names: Vec<String> = files
            .iter()
            .map(|p| {
                std::path::Path::new(p)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.clone())
            })
            .collect();
        let preview: String = names.join("\n").chars().take(600).collect();
        // La méta ne contient que des chiffres : l'interface la formate dans la langue choisie.
        let meta = files.len().to_string();
        let hash = sha(text.as_bytes());
        let conn = state.db.lock().unwrap();
        let _ = db::upsert_item(
            &conn,
            NewItem { kind: "files", text: &text, preview: &preview, meta: &meta, hash: &hash, source: &source, html: "" },
        );
        let detail = match names.len() {
            1 => names[0].clone(),
            n => format!("{} +{}", names[0], n - 1),
        };
        finish(app, state, &conn, &crate::toast::snippet(&detail));
        return;
    }

    if let Ok(text) = cb.get_text() {
        let trimmed = text.trim();
        if trimmed.is_empty() || text.len() > MAX_TEXT {
            return;
        }
        let kind = if (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
            && !trimmed.contains(char::is_whitespace)
        {
            "link"
        } else {
            "text"
        };
        let preview: String = text.chars().take(600).collect();
        let meta = text.chars().count().to_string();
        // Version enrichie (HTML) si l'application source en fournit une.
        let html = clipboard_win::formats::Html::new()
            .filter(|h| clipboard_win::is_format_avail(h.code()))
            .and_then(|h| clipboard_win::get_clipboard::<String, _>(h).ok())
            .unwrap_or_default();
        let html = if html.len() > MAX_TEXT || kind == "link" { String::new() } else { html };
        let hash = db::content_hash(&text, &html);
        let conn = state.db.lock().unwrap();
        let _ = db::upsert_item(
            &conn,
            NewItem { kind, text: &text, preview: &preview, meta: &meta, hash: &hash, source: &source, html: &html },
        );
        finish(app, state, &conn, &crate::toast::snippet(&text));
        return;
    }

    if let Ok(img) = cb.get_image() {
        let (w, h) = (img.width as u32, img.height as u32);
        if img.bytes.len() > MAX_IMAGE_BYTES || w == 0 || h == 0 {
            return;
        }
        let hash = sha(&img.bytes);
        let path = state.dir.join("images").join(format!("{hash}.png"));
        if !path.exists() {
            let Some(png) = png_bytes(&img.bytes, w, h) else { return };
            if std::fs::write(&path, png).is_err() {
                return;
            }
        }
        let preview = thumb_data_url(&img.bytes, w, h).unwrap_or_default();
        let meta = format!("{w} × {h}");
        let conn = state.db.lock().unwrap();
        let _ = db::upsert_item(
            &conn,
            NewItem { kind: "image", text: "", preview: &preview, meta: &meta, hash: &hash, source: &source, html: "" },
        );
        let lang = crate::i18n::resolve(&state.settings.lock().unwrap().language);
        finish(app, state, &conn, &format!("{} {meta}", crate::i18n::toast(lang).image));
    }
}

fn finish(app: &AppHandle, state: &AppState, conn: &rusqlite::Connection, detail: &str) {
    let (keep, syncing, sounds, notify) = {
        let s = state.settings.lock().unwrap();
        (s.max_items, s.sync_enabled, s.sound_copy, s.notify_copy)
    };
    if sounds {
        crate::sound::play_copy();
    }
    if notify {
        let detail = detail.to_string();
        let kind = if crate::sound::recent_cut() { crate::toast::Kind::Cut } else { crate::toast::Kind::Copy };
        std::thread::spawn(move || crate::toast::show(kind, detail));
    }
    if !syncing {
        let _ = db::purge_deleted(conn);
    }
    if let Ok(images) = db::prune(conn, keep) {
        for hash in images {
            let _ = std::fs::remove_file(state.dir.join("images").join(format!("{hash}.png")));
        }
    }
    clean_old(state, conn);
    let _ = app.emit("clipboard-changed", ());
}

/// Nettoyage automatique : supprime l'historique plus ancien que le délai choisi.
fn clean_old(state: &AppState, conn: &rusqlite::Connection) {
    let months = state.settings.lock().unwrap().auto_clean_months;
    if let Ok(images) = db::prune_older(conn, months) {
        for hash in images {
            let _ = std::fs::remove_file(state.dir.join("images").join(format!("{hash}.png")));
        }
    }
}

pub fn start_listener(app: AppHandle, state: Arc<AppState>) {
    // Nettoyage au démarrage puis toutes les heures.
    {
        let (app, state) = (app.clone(), state.clone());
        std::thread::spawn(move || loop {
            {
                let conn = state.db.lock().unwrap();
                clean_old(&state, &conn);
            }
            let _ = app.emit("clipboard-changed", ());
            std::thread::sleep(Duration::from_secs(3600));
        });
    }
    std::thread::spawn(move || {
        let mut last = clipboard_win::seq_num().map(|n| n.get()).unwrap_or(0);
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let Some(seq) = clipboard_win::seq_num().map(|n| n.get()) else { continue };
            if seq == last {
                continue;
            }
            last = seq;
            if state.paused.load(Ordering::Relaxed) {
                continue;
            }
            if state.ignore_seq.swap(0, Ordering::Relaxed) == seq {
                continue;
            }
            // Laisse l'application source finir d'écrire tous ses formats.
            std::thread::sleep(Duration::from_millis(60));
            capture(&app, &state);
        }
    });
}

/// Écrit l'élément dans le presse-papier. Renvoie le numéro de séquence pour
/// que l'écouteur ignore notre propre écriture.
pub fn write_item(state: &AppState, id: &str, plain: bool) -> Result<(), String> {
    let (kind, text, hash, html) = {
        let conn = state.db.lock().unwrap();
        db::get_item(&conn, id)
            .map_err(|e| e.to_string())?
            .ok_or("E:item_missing")?
    };
    if kind == "files" {
        let files: Vec<&str> = text.lines().collect();
        {
            let _clip = clipboard_win::Clipboard::new_attempts(10).map_err(|e| e.to_string())?;
            clipboard_win::raw::empty().map_err(|e| e.to_string())?;
            clipboard_win::raw::set_file_list(&files).map_err(|e| e.to_string())?;
        }
        if let Some(n) = clipboard_win::seq_num() {
            state.ignore_seq.store(n.get(), Ordering::Relaxed);
        }
        let conn = state.db.lock().unwrap();
        let now = db::now_ms();
        let _ = conn.execute(
            "UPDATE items SET created_at=?1, updated_at=?1 WHERE id=?2",
            rusqlite::params![now, id],
        );
        return Ok(());
    }
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    if kind == "image" {
        let path = state.dir.join("images").join(format!("{hash}.png"));
        let img = image::open(path).map_err(|e| e.to_string())?.to_rgba8();
        let (w, h) = img.dimensions();
        cb.set_image(arboard::ImageData {
            width: w as usize,
            height: h as usize,
            bytes: std::borrow::Cow::Owned(img.into_raw()),
        })
        .map_err(|e| e.to_string())?;
    } else if !plain && !html.is_empty() {
        // Texte enrichi : HTML pour les éditeurs, texte brut en secours pour les autres.
        cb.set_html(&html, Some(&text)).map_err(|e| e.to_string())?;
    } else {
        let value = if plain { text.trim().to_string() } else { text };
        cb.set_text(value).map_err(|e| e.to_string())?;
    }
    if let Some(n) = clipboard_win::seq_num() {
        state.ignore_seq.store(n.get(), Ordering::Relaxed);
    }
    let conn = state.db.lock().unwrap();
    let now = db::now_ms();
    let _ = conn.execute(
        "UPDATE items SET created_at=?1, updated_at=?1 WHERE id=?2",
        rusqlite::params![now, id],
    );
    Ok(())
}

pub fn send_ctrl_v() {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    fn key(vk: u16, up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    wScan: 0,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }
    let inputs = [key(0x11, false), key(0x56, false), key(0x56, true), key(0x11, true)];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Mémorise la dernière fenêtre active qui n'est pas WinPaste, pour pouvoir lui
/// rendre le focus avant de coller (utile quand la fenêtre reste affichée).
pub fn start_focus_tracker(state: Arc<AppState>) {
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId};
    let own = std::process::id();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(120));
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_invalid() {
                continue;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == own {
                continue;
            }
            let mut buf = [0u16; 64];
            let n = GetClassNameW(hwnd, &mut buf) as usize;
            let class = String::from_utf16_lossy(&buf[..n.min(64)]);
            // Barre des tâches et bureau : pas de champ de saisie où coller.
            if ["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Progman", "WorkerW"].contains(&class.as_str()) {
                continue;
            }
            state.prev_hwnd.store(hwnd.0 as isize, Ordering::Relaxed);
        }
    });
}

pub fn focus_window(handle: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{IsWindow, SetForegroundWindow};
    if handle == 0 {
        return;
    }
    unsafe {
        let hwnd = HWND(handle as *mut _);
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

pub fn hide_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
}
