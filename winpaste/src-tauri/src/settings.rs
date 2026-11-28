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
        self
    }
}
