//! Petite notification temporaire affichée à côté de l'endroit où l'on copie ou colle
//! (option désactivée par défaut). Une fenêtre transparente, qui ne prend jamais le focus
//! et laisse passer les clics, est créée une fois puis réutilisée.

use crate::AppState;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

const LABEL: &str = "toast";
/// Taille de la fenêtre en pixels logiques (la pastille occupe le coin haut gauche).
const W: f64 = 320.0;
const H: f64 = 60.0;
const SHOW_MS: u64 = 1600;

static APP: OnceLock<AppHandle> = OnceLock::new();
/// Numéro de la dernière notification : seule la plus récente se masque à la fin de son délai.
static GEN: AtomicU64 = AtomicU64::new(0);

pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

/// Crée la fenêtre de notification si une option en a besoin et qu'elle n'existe pas encore.
pub fn prepare(app: &AppHandle, needed: bool) {
    if !needed || app.get_webview_window(LABEL).is_some() {
        return;
    }
    let handle = app.clone();
    // Sur un fil à part : créer une fenêtre depuis une commande (exécutée sur le fil principal)
    // bloque l'application sous Windows. Tauri transmet la création au fil principal et attend.
    std::thread::spawn(move || {
        if handle.get_webview_window(LABEL).is_some() {
            return;
        }
        let built = WebviewWindowBuilder::new(&handle, LABEL, WebviewUrl::App("toast.html".into()))
            .title("WinPaste")
            .inner_size(W, H)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .resizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .visible(false)
            .build();
        if let Ok(w) = built {
            let _ = w.set_ignore_cursor_events(true);
            if let Ok(hwnd) = w.hwnd() {
                use windows::Win32::UI::WindowsAndMessaging::{
                    GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
                };
                unsafe {
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize);
                }
            }
        }
    });
}

/// Point d'ancrage : sous le point d'insertion du texte si l'application le signale,
/// sinon sous la souris. Renvoie (x, haut, bas) en pixels physiques.
fn anchor(app: &AppHandle) -> Option<(i32, i32, i32)> {
    if let Some(c) = crate::text_caret() {
        return Some(c);
    }
    let p = app.cursor_position().ok()?;
    let (x, y) = (p.x as i32, p.y as i32);
    // Décalé pour ne pas cacher la pointe de la souris.
    Some((x + 14, y, y + 20))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Copy,
    Cut,
    Paste,
}

/// Affiche la notification « Copié », « Coupé » ou « Collé », avec un aperçu facultatif.
pub fn show(kind: Kind, detail: String) {
    let Some(app) = APP.get() else { return };
    let Some(w) = app.get_webview_window(LABEL) else { return };
    let Some((ax, top, bottom)) = anchor(app) else { return };
    let Some(mon) = app
        .monitor_from_point(ax as f64, top as f64)
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten())
    else {
        return;
    };

    let (lang, appearance) = {
        let state = app.state::<Arc<AppState>>();
        let s = state.settings.lock().unwrap();
        (crate::i18n::resolve(&s.language), s.appearance.clone())
    };
    let t = crate::i18n::toast(lang);
    let payload = serde_json::json!({
        "kind": match kind { Kind::Copy => "copy", Kind::Cut => "cut", Kind::Paste => "paste" },
        "label": match kind { Kind::Copy => t.copied, Kind::Cut => t.cut, Kind::Paste => t.pasted },
        "detail": detail,
        "theme": appearance,
    });
    let _ = w.eval(format!("window.__toast && window.__toast({payload})"));

    let sf = mon.scale_factor();
    let wa = mon.work_area();
    let (pw, ph) = ((W * sf) as i32, (H * sf) as i32);
    let gap = (6.0 * sf) as i32;
    let (left, right) = (wa.position.x, wa.position.x + wa.size.width as i32);
    let (up, down) = (wa.position.y, wa.position.y + wa.size.height as i32);
    let x = (ax - gap).clamp(left, (right - pw).max(left));
    // Sous la ligne ; au-dessus si la place manque en bas de l'écran.
    let mut y = bottom + gap;
    if y + ph > down {
        y = top - ph - gap;
    }
    let y = y.clamp(up, (down - ph).max(up));

    if let Ok(hwnd) = w.hwnd() {
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW};
        unsafe {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, pw, ph, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    let id = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(SHOW_MS));
        if GEN.load(Ordering::Relaxed) == id {
            if let Some(w) = APP.get().and_then(|a| a.get_webview_window(LABEL)) {
                let _ = w.hide();
            }
        }
    });
}

/// Aperçu d'une ligne pour la notification de copie.
pub fn snippet(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut out: String = line.chars().take(48).collect();
    if line.chars().count() > 48 {
        out.push('…');
    }
    out
}
