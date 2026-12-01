//! Remplace Win + V (historique du presse-papier de Windows) par WinPaste.
//!
//! Windows réserve Win + V : `RegisterHotKey` échoue. On installe donc un hook clavier
//! bas niveau qui avale la touche V quand la touche Windows est enfoncée.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once, OnceLock};
use tauri::{AppHandle, Manager};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage, KBDLLHOOKSTRUCT, MSG,
    WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

const VK_V: u32 = 0x56;
/// Touche sans fonction : l'envoyer pendant que Windows est enfoncée empêche l'ouverture du menu Démarrer.
const VK_NOOP: u16 = 0xFF;

static ENABLED: AtomicBool = AtomicBool::new(false);
/// Vrai entre l'appui sur V que l'on a avalé et son relâchement (que l'on avale aussi).
static SWALLOWED: AtomicBool = AtomicBool::new(false);
static APP: OnceLock<AppHandle> = OnceLock::new();
static START: Once = Once::new();

fn held(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000 != 0 }
}

fn send_noop_key() {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(VK_NOOP), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && ENABLED.load(Ordering::Relaxed) {
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if kb.vkCode == VK_V {
            let msg = wparam.0 as u32;
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
            if down {
                let win = held(VK_LWIN) || held(VK_RWIN);
                let others = held(VK_CONTROL) || held(VK_MENU) || held(VK_SHIFT);
                if win && !others {
                    // Répétition automatique de la touche : on avale sans rouvrir.
                    if !SWALLOWED.swap(true, Ordering::Relaxed) {
                        if let Some(app) = APP.get() {
                            let app = app.clone();
                            // Le hook doit rendre la main vite (et SendInput y bloquerait) : on travaille dans un autre thread.
                            std::thread::spawn(move || {
                                send_noop_key();
                                let capturing = app
                                    .state::<Arc<crate::AppState>>()
                                    .capturing
                                    .load(Ordering::Relaxed);
                                if !capturing {
                                    crate::toggle_main(&app);
                                }
                            });
                        }
                    }
                    return LRESULT(1);
                }
            } else if up && SWALLOWED.swap(false, Ordering::Relaxed) {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Active ou désactive le remplacement de Win + V. Le hook n'est installé qu'au premier appel avec `true`.
pub fn set_enabled(app: &AppHandle, on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
    if !on {
        SWALLOWED.store(false, Ordering::Relaxed);
        return;
    }
    let _ = APP.set(app.clone());
    START.call_once(|| {
        std::thread::spawn(|| unsafe {
            if SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0).is_err() {
                eprintln!("Win+V: could not install the keyboard hook");
                return;
            }
            // Un hook bas niveau a besoin d'une boucle de messages dans son thread.
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
    });
}
