//! Petits bruits joués à la copie et au collage (option désactivée par défaut).
//! Les sons sont synthétisés au premier usage : aucun fichier à embarquer.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Once, OnceLock};
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

const RATE: u32 = 44_100;

/// Une note : fréquence (Hz), début et durée (secondes).
struct Note {
    freq: f32,
    start: f32,
    len: f32,
}

/// Construit un fichier WAV mono 16 bits à partir de notes courtes au déclin rapide.
fn render(notes: &[Note], volume: f32) -> Vec<u8> {
    let total = notes.iter().map(|n| n.start + n.len).fold(0.0, f32::max);
    let count = (total * RATE as f32) as usize + 1;
    let mut samples = vec![0f32; count];
    for n in notes {
        let first = (n.start * RATE as f32) as usize;
        let len = (n.len * RATE as f32) as usize;
        for i in 0..len {
            let t = i as f32 / RATE as f32;
            // Attaque de 3 ms pour éviter le clic, puis déclin exponentiel.
            let attack = (t / 0.003).min(1.0);
            let decay = (-t * 6.0 / n.len).exp();
            let phase = std::f32::consts::TAU * n.freq * t;
            let v = phase.sin() + 0.12 * (2.0 * phase).sin();
            if let Some(s) = samples.get_mut(first + i) {
                *s += v * attack * decay;
            }
        }
    }
    let data_len = (count * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = (s * volume).clamp(-1.0, 1.0);
        wav.extend_from_slice(&((v * i16::MAX as f32) as i16).to_le_bytes());
    }
    wav
}

/// Copie : une note brève.
fn copy_wav() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| render(&[Note { freq: 659.0, start: 0.0, len: 0.09 }], 0.28))
}

/// Collage : deux notes montantes, plus graves.
fn paste_wav() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| {
        render(
            &[
                Note { freq: 392.0, start: 0.0, len: 0.07 },
                Note { freq: 587.0, start: 0.055, len: 0.1 },
            ],
            0.28,
        )
    })
}

fn play(wav: &'static [u8]) {
    // SND_MEMORY lit le WAV directement en mémoire ; il reste valide (statique) pendant la lecture asynchrone.
    unsafe {
        let _ = PlaySoundW(PCWSTR(wav.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

pub fn play_copy() {
    play(copy_wav());
}

pub fn play_paste() {
    play(paste_wav());
}

/// Ce que surveille le crochet clavier : le son et la notification des collages, et les
/// raccourcis « couper » (pour que la notification dise « Coupé » au lieu de « Copié »).
/// Si rien n'est activé, le crochet ne fait rien.
static PASTE_SOUND: AtomicBool = AtomicBool::new(false);
static PASTE_NOTIFY: AtomicBool = AtomicBool::new(false);
static CUT_WATCH: AtomicBool = AtomicBool::new(false);
/// Instant (ms) du dernier Ctrl+X ou Maj+Suppr.
static LAST_CUT_MS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Vrai si l'élément qui vient d'arriver dans le presse-papier suit de près un raccourci « couper ».
pub fn recent_cut() -> bool {
    now_ms().saturating_sub(LAST_CUT_MS.load(Ordering::Relaxed)) < 1500
}

/// Règle ce que surveille le crochet clavier, dans n'importe quelle application.
/// Il n'est installé qu'à la première activation.
pub fn watch_keys(paste_sound: bool, paste_notify: bool, cut: bool) {
    PASTE_SOUND.store(paste_sound, Ordering::Relaxed);
    PASTE_NOTIFY.store(paste_notify, Ordering::Relaxed);
    CUT_WATCH.store(cut, Ordering::Relaxed);
    if paste_sound || paste_notify || cut {
        static START: Once = Once::new();
        START.call_once(|| {
            std::thread::spawn(keyboard_hook_loop);
        });
    }
}

/// Repère les collages (Ctrl+V, Ctrl+Maj+V, Maj+Inser) et les coupes (Ctrl+X, Maj+Suppr).
/// Les touches envoyées par un programme (dont le collage de WinPaste, qui joue déjà son propre son
/// et affiche sa propre notification) sont ignorées, comme les répétitions quand la touche reste enfoncée.
fn keyboard_hook_loop() {
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_DELETE, VK_INSERT, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, SetWindowsHookExW, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, WH_KEYBOARD_LL,
        WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    static HELD: AtomicBool = AtomicBool::new(false);

    unsafe extern "system" fn proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let paste_on = PASTE_SOUND.load(Ordering::Relaxed) || PASTE_NOTIFY.load(Ordering::Relaxed);
        let cut_on = CUT_WATCH.load(Ordering::Relaxed);
        if code >= 0 && (paste_on || cut_on) {
            let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let msg = wparam.0 as u32;
            let is_v = k.vkCode == 0x56;
            let is_ins = k.vkCode == VK_INSERT.0 as u32;
            let is_x = k.vkCode == 0x58;
            let is_del = k.vkCode == VK_DELETE.0 as u32;
            if is_v || is_ins || is_x || is_del {
                if msg == WM_KEYUP || msg == WM_SYSKEYUP {
                    HELD.store(false, Ordering::Relaxed);
                } else if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN)
                    && (k.flags.0 & LLKHF_INJECTED.0) == 0
                    && !HELD.swap(true, Ordering::Relaxed)
                {
                    let down = |vk: u16| unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
                    let ctrl = down(VK_CONTROL.0);
                    let shift = down(VK_SHIFT.0);
                    let other = down(VK_MENU.0) || down(VK_LWIN.0) || down(VK_RWIN.0);
                    let paste = !other && ((is_v && ctrl) || (is_ins && shift && !ctrl));
                    let cut = !other && ((is_x && ctrl) || (is_del && shift && !ctrl));
                    if paste && paste_on {
                        if PASTE_SOUND.load(Ordering::Relaxed) {
                            play_paste();
                        }
                        if PASTE_NOTIFY.load(Ordering::Relaxed) {
                            // Hors du crochet, qui doit rendre la main tout de suite.
                            std::thread::spawn(|| crate::toast::show(crate::toast::Kind::Paste, String::new()));
                        }
                    }
                    if cut && cut_on {
                        LAST_CUT_MS.store(now_ms(), Ordering::Relaxed);
                    }
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    unsafe {
        if SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), None, 0).is_err() {
            return;
        }
        // Le crochet a besoin d'une boucle de messages sur son fil.
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
    }
}
