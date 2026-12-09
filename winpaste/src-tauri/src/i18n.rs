//! Textes du côté Rust (menu de la zone de notification). Le reste de
//! l'interface est traduit dans `src/i18n.ts`.

/// Résout le réglage de langue ("auto", "fr", "en") en une langue prise en charge.
pub fn resolve(setting: &str) -> &'static str {
    match setting {
        "fr" => "fr",
        "en" => "en",
        _ => system_language(),
    }
}

/// Langue d'affichage de Windows : français si c'est le cas, anglais sinon.
fn system_language() -> &'static str {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    let id = unsafe { GetUserDefaultUILanguage() };
    if id & 0x3ff == 0x0c {
        "fr"
    } else {
        "en"
    }
}

pub struct TrayText {
    pub show: &'static str,
    pub pause: &'static str,
    pub quit: &'static str,
    pub update_tip: &'static str,
}

pub fn tray(lang: &str) -> TrayText {
    if lang == "fr" {
        TrayText { show: "Ouvrir WinPaste", pause: "Mettre en pause", quit: "Quitter", update_tip: "WinPaste — mise à jour disponible" }
    } else {
        TrayText { show: "Open WinPaste", pause: "Pause capture", quit: "Quit", update_tip: "WinPaste — update available" }
    }
}

pub struct ToastText {
    pub copied: &'static str,
    pub cut: &'static str,
    pub pasted: &'static str,
    pub image: &'static str,
}

pub fn toast(lang: &str) -> ToastText {
    if lang == "fr" {
        ToastText { copied: "Copié", cut: "Coupé", pasted: "Collé", image: "Image" }
    } else {
        ToastText { copied: "Copied", cut: "Cut", pasted: "Pasted", image: "Image" }
    }
}
