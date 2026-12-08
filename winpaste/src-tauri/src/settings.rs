use serde::{Deserialize, Serialize};
use std::path::Path;

/// Ctrl+Maj+V est déjà « coller en texte brut » dans la plupart des applications.
pub const DEFAULT_SHORTCUT: &str = "Alt+V";
const OLD_DEFAULT_SHORTCUTS: [&str; 2] = ["Ctrl+Shift+V", "Alt+Shift+V"];

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    /// popup | bottom | top | left | right
    pub layout: String,
    pub shortcut: String,
    pub autostart: bool,
    pub max_items: i64,
    /// Épaisseur de la barre en pixels logiques.
    pub strip_size: u32,
    /// auto | light | dark
    pub appearance: String,
    /// Identifiant de cet ordinateur dans la synchronisation.
    pub device_id: String,
    pub sync_enabled: bool,
    /// Dossier synchronisé par OneDrive, Google Drive ou autre.
    pub sync_dir: String,
    /// Garde la fenêtre affichée après un collage et quand on clique ailleurs.
    pub keep_open_after_paste: bool,
    /// rich | plain : ce que fait Entrée.
    pub default_paste: String,
    /// auto | fr | en
    pub language: String,
    /// Affiche dans la fenêtre l'icône On/Off de la capture du presse-papier.
    pub show_capture_toggle: bool,
    /// Affiche une vignette agrandie quand la souris survole une image de la liste.
    #[serde(default = "default_true")]
    pub image_preview: bool,
    /// Copie aussi les contenus que l'application source demande de ne pas enregistrer (mots de passe).
    #[serde(default)]
    pub capture_protected: bool,
    /// Supprime automatiquement l'historique plus ancien que ce nombre de mois (0 = jamais).
    #[serde(default = "default_clean_months")]
    pub auto_clean_months: u32,
    /// Joue un petit bruit à la copie et un autre au collage.
    #[serde(default)]
    pub sounds: bool,
    /// Date de la dernière modification des réglages synchronisés (la plus récente gagne).
    pub settings_updated_at: i64,
}

/// Les réglages qui voyagent d'un ordinateur à l'autre. Restent propres à chaque PC :
/// l'identifiant d'appareil, le dossier de synchronisation et le démarrage avec Windows.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SyncedSettings {
    pub layout: String,
    pub shortcut: String,
    pub max_items: i64,
    pub strip_size: u32,
    pub appearance: String,
    pub keep_open_after_paste: bool,
    pub default_paste: String,
    pub language: String,
    #[serde(default)]
    pub show_capture_toggle: bool,
    #[serde(default = "default_true")]
    pub image_preview: bool,
    #[serde(default)]
    pub capture_protected: bool,
    #[serde(default = "default_clean_months")]
    pub auto_clean_months: u32,
    #[serde(default)]
    pub sounds: bool,
    pub updated_at: i64,
}

fn default_true() -> bool {
    true
}

fn default_clean_months() -> u32 {
    6
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            layout: "popup".into(),
            shortcut: DEFAULT_SHORTCUT.into(),
            autostart: false,
            max_items: 1000,
            strip_size: 340,
            appearance: "auto".into(),
            device_id: String::new(),
            sync_enabled: false,
            sync_dir: String::new(),
            keep_open_after_paste: false,
            default_paste: "rich".into(),
            language: "auto".into(),
            show_capture_toggle: false,
            image_preview: true,
            capture_protected: false,
            auto_clean_months: default_clean_months(),
            sounds: false,
            settings_updated_at: 0,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let mut s: Self = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        // Migration : les anciens raccourcis par défaut (Ctrl+Maj+V, en conflit avec le collage en texte brut, puis Alt+Maj+V) passent à Alt+V.
        if OLD_DEFAULT_SHORTCUTS.contains(&s.shortcut.as_str()) {
            s.shortcut = DEFAULT_SHORTCUT.into();
        }
        s
    }

    pub fn synced(&self) -> SyncedSettings {
        SyncedSettings {
            layout: self.layout.clone(),
            shortcut: self.shortcut.clone(),
            max_items: self.max_items,
            strip_size: self.strip_size,
            appearance: self.appearance.clone(),
            keep_open_after_paste: self.keep_open_after_paste,
            default_paste: self.default_paste.clone(),
            language: self.language.clone(),
            show_capture_toggle: self.show_capture_toggle,
            image_preview: self.image_preview,
            capture_protected: self.capture_protected,
            auto_clean_months: self.auto_clean_months,
            sounds: self.sounds,
            updated_at: self.settings_updated_at,
        }
    }

    pub fn apply_synced(&mut self, r: &SyncedSettings) {
        self.layout = r.layout.clone();
        self.shortcut = r.shortcut.clone();
        self.max_items = r.max_items;
        self.strip_size = r.strip_size;
        self.appearance = r.appearance.clone();
        self.keep_open_after_paste = r.keep_open_after_paste;
        self.default_paste = r.default_paste.clone();
        self.language = r.language.clone();
        self.show_capture_toggle = r.show_capture_toggle;
        self.image_preview = r.image_preview;
        self.capture_protected = r.capture_protected;
        self.auto_clean_months = r.auto_clean_months;
        self.sounds = r.sounds;
        self.settings_updated_at = r.updated_at;
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, serde_json::to_string_pretty(self).unwrap_or_default())
    }

    pub fn sanitize(mut self) -> Self {
        if self.device_id.is_empty() {
            self.device_id = uuid::Uuid::new_v4().to_string();
        }
        if !["popup", "compact", "bottom", "top", "left", "right"].contains(&self.layout.as_str()) {
            self.layout = "popup".into();
        }
        if !["auto", "light", "dark"].contains(&self.appearance.as_str()) {
            self.appearance = "auto".into();
        }
        if !["rich", "plain"].contains(&self.default_paste.as_str()) {
            self.default_paste = "rich".into();
        }
        if !["auto", "fr", "en"].contains(&self.language.as_str()) {
            self.language = "auto".into();
        }
        self.max_items = self.max_items.clamp(50, 10_000);
        self.strip_size = self.strip_size.clamp(220, 700);
        self.auto_clean_months = self.auto_clean_months.min(120);
        self
    }
}
