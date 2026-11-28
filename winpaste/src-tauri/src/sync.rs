//! Synchronisation entre ordinateurs via un dossier partagé (OneDrive, Google Drive…).
//!
//! Chaque appareil est le seul à écrire son propre fichier `devices/<id>.wps`
//! (un instantané chiffré de ses données) et lit ceux des autres appareils.
//! Aucun fichier n'est écrit par deux machines à la fois, donc le service cloud
//! ne crée jamais de copies en conflit. En cas de modification des deux côtés,
//! la plus récente gagne, élément par élément.

use crate::settings::{Settings, SyncedSettings};
use crate::{clip, db, AppState};
use argon2::Argon2;
use base64::Engine;
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    XChaCha20Poly1305, XNonce,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tauri::{AppHandle, Emitter, Manager};

const FOLDER: &str = "WinPaste-Sync";
const CHECK: &[u8] = b"winpaste-sync-v1";
const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

#[derive(Default)]
pub struct Runtime {
    pub key: Option<[u8; 32]>,
    pub last_hash: String,
    pub last_sync: i64,
    pub error: String,
    pub devices: usize,
    pub busy: bool,
    /// Anciens réglages, quand un autre PC en a imposé de plus récents (à appliquer par l'appelant).
    pub settings_changed: Option<Settings>,
}

#[derive(Serialize)]
pub struct Status {
    enabled: bool,
    dir: String,
    last_sync: i64,
    error: String,
    devices: usize,
    busy: bool,
}

#[derive(Serialize, Deserialize)]
struct SItem {
    id: String,
    kind: String,
    text: String,
    meta: String,
    hash: String,
    source: String,
    folder_id: Option<String>,
    pinned: bool,
    created_at: i64,
    updated_at: i64,
    deleted: bool,
    #[serde(default)]
    html: String,
    #[serde(default)]
    title: String,
}

#[derive(Serialize, Deserialize)]
struct SFolder {
    id: String,
    name: String,
    color: String,
    created_at: i64,
    updated_at: i64,
    deleted: bool,
    /// Sous-dossier : identifiant du dossier parent (anciens instantanés : absent).
    #[serde(default)]
    parent_id: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    v: u32,
    device: String,
    items: Vec<SItem>,
    folders: Vec<SFolder>,
    #[serde(default)]
    settings: Option<SyncedSettings>,
}

#[derive(Serialize, Deserialize)]
struct Meta {
    v: u32,
    salt: String,
    check: String,
}

// ---------- Chiffrement ----------

fn derive_key(pass: &str, salt: &[u8]) -> Result<[u8; 32], String> {
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(pass.as_bytes(), salt, &mut key)
        .map_err(|e| e.to_string())?;
    Ok(key)
}

fn encrypt(key: &[u8; 32], data: &[u8]) -> Result<Vec<u8>, String> {
    let mut nonce = [0u8; 24];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let cipher = XChaCha20Poly1305::new(&(*key).into());
    let ct = cipher
        .encrypt(&XNonce::from(nonce), data)
        .map_err(|_| "chiffrement impossible".to_string())?;
    let mut out = nonce.to_vec();
    out.extend(ct);
    Ok(out)
}

fn decrypt(key: &[u8; 32], data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 24 + 16 {
        return Err("E:decrypt".into());
    }
    let (nonce, ct) = data.split_at(24);
    let nonce: [u8; 24] = nonce.try_into().map_err(|_| "nonce invalide".to_string())?;
    let cipher = XChaCha20Poly1305::new(&(*key).into());
    cipher
        .decrypt(&XNonce::from(nonce), ct)
        .map_err(|_| "E:decrypt".to_string())
}

// ---------- Stockage de la clé (protégée par Windows, liée à votre session) ----------

fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
    };
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if protect {
            CryptProtectData(&input, None, None, None, None, 0, &mut out).ok()?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, 0, &mut out).ok()?;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
        Some(v)
    }
}

fn save_key(app_dir: &Path, key: &[u8; 32]) -> Result<(), String> {
    let blob = dpapi(key, true).ok_or("impossible de protéger la clé")?;
    fs::write(app_dir.join("sync.key"), blob).map_err(|e| e.to_string())
}

pub fn load_key(app_dir: &Path) -> Option<[u8; 32]> {
    let blob = fs::read(app_dir.join("sync.key")).ok()?;
    dpapi(&blob, false)?.try_into().ok()
}

// ---------- Fichiers ----------

/// Dossier de synchronisation réel. Si l'utilisateur choisit directement le
/// dossier `WinPaste-Sync` d'un autre PC (ou un dossier qui contient déjà une
/// synchro), on le rejoint tel quel au lieu d'imbriquer un second `WinPaste-Sync`.
fn root_of(dir: &str) -> PathBuf {
    // `components()` supprime les séparateurs finaux (« …\WinPaste-Sync\ »).
    let p: PathBuf = PathBuf::from(dir.trim()).components().collect();
    let is_named = p
        .file_name()
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case(FOLDER))
        .unwrap_or(false);
    if is_named || (p.join("meta.json").is_file() && p.join("devices").is_dir()) {
        p
    } else {
        p.join(FOLDER)
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// Crée le dossier de synchronisation, ou rejoint un dossier existant en
/// vérifiant la phrase secrète. Renvoie la clé.
fn setup(dir: &str, passphrase: &str) -> Result<[u8; 32], String> {
    if passphrase.chars().count() < 8 {
        return Err("E:pass_short".into());
    }
    let root = root_of(dir);
    fs::create_dir_all(root.join("devices")).map_err(|e| e.to_string())?;
    fs::create_dir_all(root.join("blobs")).map_err(|e| e.to_string())?;
    let meta_path = root.join("meta.json");
    if meta_path.exists() {
        let meta: Meta = serde_json::from_slice(&fs::read(&meta_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let salt = B64.decode(&meta.salt).map_err(|e| e.to_string())?;
        let key = derive_key(passphrase, &salt)?;
        let check = B64.decode(&meta.check).map_err(|e| e.to_string())?;
        match decrypt(&key, &check) {
            Ok(v) if v == CHECK => Ok(key),
            _ => Err("E:pass_wrong".into()),
        }
    } else {
        let mut salt = [0u8; 16];
        getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
        let key = derive_key(passphrase, &salt)?;
        let meta = Meta { v: 1, salt: B64.encode(salt), check: B64.encode(encrypt(&key, CHECK)?) };
        atomic_write(&meta_path, &serde_json::to_vec_pretty(&meta).map_err(|e| e.to_string())?)?;
        Ok(key)
    }
}

// ---------- Instantané local ----------

fn build_snapshot(state: &AppState, device: &str) -> Result<Snapshot, String> {
    let settings = state.settings.lock().unwrap().synced();
    let conn = state.db.lock().unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT id,kind,text,meta,hash,source,folder_id,pinned,created_at,updated_at,deleted,html,title
             FROM items WHERE kind!='files' ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let items = stmt
        .query_map([], |r| {
            Ok(SItem {
                id: r.get(0)?,
                kind: r.get(1)?,
                text: r.get(2)?,
                meta: r.get(3)?,
                hash: r.get(4)?,
                source: r.get(5)?,
                folder_id: r.get(6)?,
                pinned: r.get::<_, i64>(7)? != 0,
                created_at: r.get(8)?,
                updated_at: r.get(9)?,
                deleted: r.get::<_, i64>(10)? != 0,
                html: r.get(11)?,
                title: r.get(12)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT id,name,color,created_at,updated_at,deleted,parent_id FROM folders ORDER BY id")
        .map_err(|e| e.to_string())?;
    let folders = stmt
        .query_map([], |r| {
            Ok(SFolder {
                id: r.get(0)?,
                name: r.get(1)?,
                color: r.get(2)?,
                created_at: r.get(3)?,
                updated_at: r.get(4)?,
                deleted: r.get::<_, i64>(5)? != 0,
                parent_id: r.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(Snapshot { v: 2, device: device.to_string(), items, folders, settings: Some(settings) })
}

fn image_path(state: &AppState, hash: &str) -> PathBuf {
    state.dir.join("images").join(format!("{hash}.png"))
}

fn image_preview(state: &AppState, hash: &str) -> String {
    let Ok(img) = image::open(image_path(state, hash)) else { return String::new() };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    clip::thumb_data_url(rgba.as_raw(), w, h).unwrap_or_default()
}

// ---------- Cycle de synchronisation ----------

fn sync_cycle(state: &AppState, key: &[u8; 32]) -> Result<(usize, bool), String> {
    let (dir, device) = {
        let s = state.settings.lock().unwrap();
        (s.sync_dir.clone(), s.device_id.clone())
    };
    let root = root_of(&dir);
    if !root.join("meta.json").exists() {
        return Err("E:no_sync_folder".into());
    }
    fs::create_dir_all(root.join("devices")).map_err(|e| e.to_string())?;
    fs::create_dir_all(root.join("blobs")).map_err(|e| e.to_string())?;

    // 1. Envoi : notre instantané et les images manquantes.
    let snap = build_snapshot(state, &device)?;
    let bytes = serde_json::to_vec(&snap).map_err(|e| e.to_string())?;
    let hash = db::sha_hex(&bytes);
    let own = root.join("devices").join(format!("{device}.wps"));
    let last = state.sync.lock().unwrap().last_hash.clone();
    if hash != last || !own.exists() {
        atomic_write(&own, &encrypt(key, &bytes)?)?;
        state.sync.lock().unwrap().last_hash = hash;
    }
    for it in snap.items.iter().filter(|i| i.kind == "image" && !i.deleted) {
        let blob = root.join("blobs").join(format!("{}.png.enc", it.hash));
        let local = image_path(state, &it.hash);
        if !blob.exists() && local.exists() {
            let png = fs::read(&local).map_err(|e| e.to_string())?;
            atomic_write(&blob, &encrypt(key, &png)?)?;
        }
    }

    // 2. Réception : instantanés des autres appareils.
    let mut remotes: Vec<Snapshot> = vec![];
    let mut first_error = None;
    for entry in fs::read_dir(root.join("devices")).map_err(|e| e.to_string())?.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("wps") || path == own {
            continue;
        }
        let res = fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|b| decrypt(key, &b))
            .and_then(|b| serde_json::from_slice::<Snapshot>(&b).map_err(|e| e.to_string()));
        match res {
            Ok(s) => remotes.push(s),
            Err(e) => first_error = first_error.or(Some(e)),
        }
    }
    let device_count = remotes.len();

    // Images distantes à rapatrier avant de fusionner.
    for r in &remotes {
        for it in r.items.iter().filter(|i| i.kind == "image" && !i.deleted) {
            let local = image_path(state, &it.hash);
            let blob = root.join("blobs").join(format!("{}.png.enc", it.hash));
            if !local.exists() && blob.exists() {
                if let Ok(png) = fs::read(&blob).map_err(|e| e.to_string()).and_then(|b| decrypt(key, &b)) {
                    let _ = fs::write(&local, png);
                }
            }
        }
    }

    // 3. Fusion : la modification la plus récente gagne.
    let mut changed = false;
    {
        let mut conn = state.db.lock().unwrap();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for r in &remotes {
            // Les versions < 2 ignorent les titres et les sous-dossiers : leur silence sur ces
            // champs ne doit pas les effacer ici.
            let modern = r.v >= 2;
            for f in &r.folders {
                let local: Option<i64> = tx
                    .query_row("SELECT updated_at FROM folders WHERE id=?1", params![f.id], |x| x.get(0))
                    .ok();
                match local {
                    None => {
                        tx.execute(
                            "INSERT INTO folders(id,name,color,created_at,updated_at,deleted,parent_id) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                            params![f.id, f.name, f.color, f.created_at, f.updated_at, f.deleted as i64, f.parent_id],
                        )
                        .map_err(|e| e.to_string())?;
                        changed = true;
                    }
                    Some(t) if f.updated_at > t => {
                        tx.execute(
                            "UPDATE folders SET name=?2,color=?3,created_at=?4,updated_at=?5,deleted=?6,
                                parent_id=CASE WHEN ?8 THEN ?7 ELSE parent_id END WHERE id=?1",
                            params![f.id, f.name, f.color, f.created_at, f.updated_at, f.deleted as i64, f.parent_id, modern],
                        )
                        .map_err(|e| e.to_string())?;
                        changed = true;
                    }
                    _ => {}
                }
            }
            for it in &r.items {
                if it.kind == "image" && !it.deleted && !image_path(state, &it.hash).exists() {
                    continue; // l'image arrivera au prochain passage
                }
                let local: Option<i64> = tx
                    .query_row("SELECT updated_at FROM items WHERE id=?1", params![it.id], |x| x.get(0))
                    .ok();
                let preview = if it.kind == "image" {
                    image_preview(state, &it.hash)
                } else {
                    it.text.chars().take(600).collect()
                };
                match local {
                    None => {
                        // Même contenu déjà copié ici : inutile de créer un doublon.
                        if !it.deleted && it.folder_id.is_none() && !it.pinned {
                            let dup: bool = tx
                                .query_row(
                                    "SELECT 1 FROM items WHERE hash=?1 AND deleted=0 LIMIT 1",
                                    params![it.hash],
                                    |_| Ok(true),
                                )
                                .unwrap_or(false);
                            if dup {
                                continue;
                            }
                        }
                        tx.execute(
                            "INSERT INTO items(id,kind,text,preview,meta,hash,source,folder_id,pinned,created_at,updated_at,deleted,html,title)
                             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
                            params![
                                it.id, it.kind, it.text, preview, it.meta, it.hash, it.source,
                                it.folder_id, it.pinned as i64, it.created_at, it.updated_at, it.deleted as i64, it.html, it.title
                            ],
                        )
                        .map_err(|e| e.to_string())?;
                        changed = true;
                    }
                    Some(t) if it.updated_at > t => {
                        tx.execute(
                            "UPDATE items SET kind=?2,text=?3,preview=?4,meta=?5,hash=?6,source=?7,folder_id=?8,
                                              pinned=?9,created_at=?10,updated_at=?11,deleted=?12,html=?13,
                                              title=CASE WHEN ?15 THEN ?14 ELSE title END WHERE id=?1",
                            params![
                                it.id, it.kind, it.text, preview, it.meta, it.hash, it.source,
                                it.folder_id, it.pinned as i64, it.created_at, it.updated_at, it.deleted as i64, it.html, it.title, modern
                            ],
                        )
                        .map_err(|e| e.to_string())?;
                        changed = true;
                    }
                    _ => {}
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }

    // 4. Réglages : on adopte ceux de l'appareil qui les a modifiés en dernier.
    let newest = remotes.iter().filter_map(|r| r.settings.as_ref()).max_by_key(|s| s.updated_at);
    if let Some(r) = newest {
        let old = {
            let mut s = state.settings.lock().unwrap();
            if r.updated_at > s.settings_updated_at {
                let old = s.clone();
                s.apply_synced(r);
                *s = s.clone().sanitize();
                let _ = s.save(&state.dir.join("settings.json"));
                Some(old)
            } else {
                None
            }
        };
        if let Some(old) = old {
            state.sync.lock().unwrap().settings_changed = Some(old);
        }
    }

    match first_error {
        Some(e) if device_count == 0 => Err(e),
        _ => Ok((device_count, changed)),
    }
}

fn run_guarded(app: &AppHandle, state: &Arc<AppState>) -> Result<(), String> {
    let key = {
        let mut rt = state.sync.lock().unwrap();
        if rt.busy {
            return Ok(());
        }
        rt.busy = true;
        rt.key
    };
    let result = match key {
        Some(k) => sync_cycle(state, &k),
        None => Err("E:no_key".into()),
    };
    let mut rt = state.sync.lock().unwrap();
    rt.busy = false;
    let out = match result {
        Ok((devices, changed)) => {
            rt.devices = devices;
            rt.error.clear();
            rt.last_sync = db::now_ms();
            let old_settings = rt.settings_changed.take();
            drop(rt);
            if let Some(old) = old_settings {
                crate::apply_synced_settings(app, &old);
            }
            if changed {
                let _ = app.emit("clipboard-changed", ());
            }
            Ok(())
        }
        Err(e) => {
            rt.error = e.clone();
            drop(rt);
            Err(e)
        }
    };
    let _ = app.emit("sync-status", ());
    out
}

/// Mis à `true` par l'observateur de fichiers quand le dossier partagé reçoit une modification
/// venant d'un autre appareil (le client Drive/OneDrive vient de déposer un fichier).
static REMOTE_EVENT: AtomicBool = AtomicBool::new(false);

/// Surveille `WinPaste-Sync` pour réagir dès qu'un fichier change, sans attendre le passage régulier.
fn watch(root: &Path, device: &str) -> Option<RecommendedWatcher> {
    let own = format!("{device}.wps");
    let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        if matches!(ev.kind, EventKind::Access(_)) {
            return;
        }
        // Nos propres écritures (fichier de l'appareil et son temporaire) ne comptent pas.
        let foreign = ev.paths.iter().any(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name != own && !name.ends_with(".tmp")
        });
        if foreign {
            REMOTE_EVENT.store(true, Ordering::Relaxed);
        }
    })
    .ok()?;
    w.watch(root, RecursiveMode::Recursive).ok()?;
    Some(w)
}

fn local_changes(state: &AppState) -> u64 {
    state.db.lock().unwrap().total_changes()
}

/// Boucle de synchronisation : réagit aux modifications locales (envoi après ~2 s),
/// aux fichiers déposés par l'autre PC (réception après ~1 s) et, au minimum, toutes les 30 s.
pub fn start_loop(app: AppHandle, state: Arc<AppState>) {
    std::thread::spawn(move || {
        let mut watcher: Option<(PathBuf, RecommendedWatcher)> = None;
        let mut seen = local_changes(&state);
        let mut due: Option<Instant> = None;
        let mut last_run = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let (enabled, dir, device) = {
                let s = state.settings.lock().unwrap();
                (s.sync_enabled, s.sync_dir.clone(), s.device_id.clone())
            };
            if !enabled {
                watcher = None;
                due = None;
                REMOTE_EVENT.store(false, Ordering::Relaxed);
                seen = local_changes(&state);
                continue;
            }
            let root = root_of(&dir);
            if watcher.as_ref().map(|(p, _)| p != &root).unwrap_or(true) && root.join("meta.json").exists() {
                watcher = watch(&root, &device).map(|w| (root.clone(), w));
            }

            let now = Instant::now();
            let changes = local_changes(&state);
            if changes != seen {
                seen = changes;
                due = due.or(Some(now + Duration::from_secs(2)));
            }
            if REMOTE_EVENT.swap(false, Ordering::Relaxed) {
                let soon = now + Duration::from_secs(1);
                due = Some(due.map_or(soon, |d| d.min(soon)));
            }
            if due.is_some_and(|d| now >= d) || last_run.elapsed() >= Duration::from_secs(30) {
                due = None;
                last_run = Instant::now();
                seen = local_changes(&state);
                let _ = run_guarded(&app, &state);
            }
        }
    });
}

// ---------- Commandes ----------

#[tauri::command]
pub fn sync_status(state: tauri::State<Arc<AppState>>) -> Status {
    let s = state.settings.lock().unwrap();
    let rt = state.sync.lock().unwrap();
    Status {
        enabled: s.sync_enabled,
        // Dossier réellement utilisé (peut différer du dossier choisi).
        dir: if s.sync_dir.is_empty() { String::new() } else { root_of(&s.sync_dir).to_string_lossy().into_owned() },
        last_sync: rt.last_sync,
        error: rt.error.clone(),
        devices: rt.devices,
        busy: rt.busy,
    }
}

#[tauri::command]
pub async fn sync_enable(app: AppHandle, dir: String, passphrase: String) -> Result<(), String> {
    let st = app.state::<Arc<AppState>>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        if !Path::new(&dir).is_dir() {
            return Err("E:dir_missing".into());
        }
        let key = setup(&dir, &passphrase)?;
        save_key(&st.dir, &key)?;
        st.sync.lock().unwrap().key = Some(key);
        {
            let mut s = st.settings.lock().unwrap();
            s.sync_enabled = true;
            s.sync_dir = dir;
            s.save(&st.dir.join("settings.json")).map_err(|e| e.to_string())?;
        }
        run_guarded(&app, &st)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn sync_disable(app: AppHandle, state: tauri::State<Arc<AppState>>) -> Result<(), String> {
    {
        let mut s = state.settings.lock().unwrap();
        s.sync_enabled = false;
        s.save(&state.dir.join("settings.json")).map_err(|e| e.to_string())?;
    }
    state.sync.lock().unwrap().key = None;
    let _ = fs::remove_file(state.dir.join("sync.key"));
    let _ = app.emit("sync-status", ());
    Ok(())
}

#[tauri::command]
pub async fn sync_now(app: AppHandle) -> Result<(), String> {
    let st = app.state::<Arc<AppState>>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || run_guarded(&app, &st))
        .await
        .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
pub struct DirSuggestion {
    label: String,
    path: String,
}

#[tauri::command]
pub fn suggest_sync_dirs() -> Vec<DirSuggestion> {
    let mut out = vec![];
    for var in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Ok(p) = std::env::var(var) {
            if Path::new(&p).is_dir() && !out.iter().any(|d: &DirSuggestion| d.path == p) {
                out.push(DirSuggestion { label: "OneDrive".into(), path: p });
            }
        }
    }
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let mut candidates = vec![
        PathBuf::from(&home).join("Google Drive"),
        PathBuf::from(&home).join("Google Drive").join("My Drive"),
        PathBuf::from(&home).join("Mon Drive"),
        PathBuf::from(&home).join("Dropbox"),
    ];
    for letter in ['G', 'H', 'I'] {
        candidates.push(PathBuf::from(format!("{letter}:\\My Drive")));
        candidates.push(PathBuf::from(format!("{letter}:\\Mon Drive")));
    }
    for c in candidates {
        if c.is_dir() {
            let label = if c.to_string_lossy().contains("Dropbox") { "Dropbox" } else { "Google Drive" };
            out.push(DirSuggestion { label: label.into(), path: c.to_string_lossy().into_owned() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use std::sync::atomic::{AtomicBool, AtomicU32};
    use std::sync::Mutex;

    #[test]
    fn root_of_does_not_nest_the_sync_folder() {
        // Dossier parent : on ajoute WinPaste-Sync.
        assert_eq!(root_of(r"C:\cloud"), PathBuf::from(r"C:\cloud").join(FOLDER));
        // Séparateur final (comme saisi dans les réglages) : même résultat, sans imbrication.
        assert_eq!(root_of(r"C:\cloud\WinPaste-Sync\"), PathBuf::from(r"C:\cloud\WinPaste-Sync"));
        // Le dossier WinPaste-Sync lui-même (casse ignorée) est rejoint tel quel.
        assert_eq!(root_of(r"C:\cloud\WinPaste-Sync"), PathBuf::from(r"C:\cloud\WinPaste-Sync"));
        assert_eq!(root_of(r"C:\cloud\winpaste-sync"), PathBuf::from(r"C:\cloud\winpaste-sync"));
        // Un dossier renommé qui contient déjà meta.json + devices est rejoint tel quel.
        let d = std::env::temp_dir().join(format!("winpaste-root-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(d.join("devices")).unwrap();
        fs::write(d.join("meta.json"), "{}").unwrap();
        assert_eq!(root_of(d.to_str().unwrap()), d);
        fs::remove_dir_all(&d).ok();
    }

    fn device(shared: &Path) -> (Arc<AppState>, [u8; 32]) {
        let dir = std::env::temp_dir().join(format!("winpaste-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("images")).unwrap();
        let conn = db::open(&dir.join("winpaste.db")).unwrap();
        let mut s = Settings::default().sanitize();
        s.sync_enabled = true;
        s.sync_dir = shared.to_string_lossy().into_owned();
        let key = setup(&s.sync_dir, "phrase-secrete-test").unwrap();
        let st = Arc::new(AppState {
            db: Mutex::new(conn),
            dir,
            paused: AtomicBool::new(false),
            ignore_seq: AtomicU32::new(0),
            settings: Mutex::new(s),
            capturing: AtomicBool::new(false),
            sync: Mutex::new(Runtime::default()),
            first_run: AtomicBool::new(false),
            hold_open: AtomicBool::new(false),
            settings_open: AtomicBool::new(false),
            prev_hwnd: std::sync::atomic::AtomicIsize::new(0),
            popup_rect: Mutex::new(None),
        });
        (st, key)
    }

    fn add(st: &AppState, kind: &str, text: &str, hash: &str) {
        let conn = st.db.lock().unwrap();
        db::upsert_item(
            &conn,
            db::NewItem { kind, text, preview: text, meta: "", hash, source: "test", html: "" },
        )
        .unwrap();
    }

    fn live(st: &AppState) -> Vec<String> {
        let conn = st.db.lock().unwrap();
        db::list_items(&conn, "", "history", 100).unwrap().into_iter().map(|i| i.text).collect()
    }

    #[test]
    fn two_devices_converge() {
        let shared = std::env::temp_dir().join(format!("winpaste-shared-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&shared).unwrap();
        let (a, ka) = device(&shared);
        let (b, kb) = device(&shared);

        add(&a, "text", "depuis A", "h-a");
        sync_cycle(&a, &ka).unwrap();
        let (n, changed) = sync_cycle(&b, &kb).unwrap();
        assert_eq!(n, 1);
        assert!(changed);
        assert_eq!(live(&b), vec!["depuis A".to_string()]);

        // B épingle l'élément, A récupère la modification.
        let id = {
            let conn = b.db.lock().unwrap();
            let id: String = conn.query_row("SELECT id FROM items", [], |r| r.get(0)).unwrap();
            std::thread::sleep(Duration::from_millis(5));
            conn.execute("UPDATE items SET pinned=1, updated_at=?1 WHERE id=?2", params![db::now_ms(), id]).unwrap();
            id
        };
        sync_cycle(&b, &kb).unwrap();
        sync_cycle(&a, &ka).unwrap();
        let pinned: i64 = a.db.lock().unwrap().query_row("SELECT pinned FROM items WHERE id=?1", params![id], |r| r.get(0)).unwrap();
        assert_eq!(pinned, 1);

        // A supprime, B voit la suppression.
        std::thread::sleep(Duration::from_millis(5));
        a.db.lock().unwrap().execute("UPDATE items SET deleted=1, updated_at=?1", params![db::now_ms()]).unwrap();
        sync_cycle(&a, &ka).unwrap();
        sync_cycle(&b, &kb).unwrap();
        assert!(live(&b).is_empty());

        // Une image traverse aussi, avec son aperçu.
        let img = image::RgbaImage::from_pixel(64, 40, image::Rgba([200, 30, 30, 255]));
        let p = image_path(&a, "img-hash");
        img.save(&p).unwrap();
        a.db.lock().unwrap().execute(
            "INSERT INTO items(id,kind,hash,created_at,updated_at,meta) VALUES('img1','image','img-hash',?1,?1,'64 x 40')",
            params![db::now_ms()],
        ).unwrap();
        sync_cycle(&a, &ka).unwrap();
        sync_cycle(&b, &kb).unwrap();
        assert!(image_path(&b, "img-hash").exists());
        let preview: String = b.db.lock().unwrap().query_row("SELECT preview FROM items WHERE id='img1'", [], |r| r.get(0)).unwrap();
        assert!(preview.starts_with("data:image/png;base64,"));
    }

    #[test]
    fn rich_text_travels_between_devices() {
        let shared = std::env::temp_dir().join(format!("winpaste-shared-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&shared).unwrap();
        let (a, ka) = device(&shared);
        let (b, kb) = device(&shared);
        {
            let conn = a.db.lock().unwrap();
            db::upsert_item(
                &conn,
                db::NewItem { kind: "text", text: "Bonjour", preview: "Bonjour", meta: "7", hash: "h-rich", source: "t", html: "<b>Bonjour</b>" },
            )
            .unwrap();
        }
        sync_cycle(&a, &ka).unwrap();
        sync_cycle(&b, &kb).unwrap();
        let html: String = b.db.lock().unwrap().query_row("SELECT html FROM items", [], |r| r.get(0)).unwrap();
        assert_eq!(html, "<b>Bonjour</b>");
    }

    #[test]
    fn old_version_peer_does_not_erase_titles_or_subfolders() {
        let shared = std::env::temp_dir().join(format!("winpaste-shared-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&shared).unwrap();
        let (a, ka) = device(&shared);
        add(&a, "text", "contenu", "h-old");
        {
            let c = a.db.lock().unwrap();
            c.execute("UPDATE items SET title='Mon titre'", []).unwrap();
            c.execute("INSERT INTO folders(id,name,color,created_at,updated_at) VALUES('p','Parent','#112233',1,1)", []).unwrap();
            c.execute("INSERT INTO folders(id,name,color,created_at,updated_at,parent_id) VALUES('c','Enfant','',2,2,'p')", []).unwrap();
        }
        sync_cycle(&a, &ka).unwrap();
        // Un autre PC en version 1 modifie l'élément et le dossier (plus récent), sans connaître titres ni parents.
        let own = fs::read_dir(shared.join(FOLDER).join("devices")).unwrap().flatten().next().unwrap().path();
        let mut v: serde_json::Value = serde_json::from_slice(&decrypt(&ka, &fs::read(&own).unwrap()).unwrap()).unwrap();
        v["v"] = 1.into();
        v["device"] = "ancien-pc".into();
        v.as_object_mut().unwrap().remove("settings");
        let future = db::now_ms() + 100_000;
        for it in v["items"].as_array_mut().unwrap() {
            it.as_object_mut().unwrap().remove("title");
            it["pinned"] = true.into();
            it["updated_at"] = future.into();
        }
        for f in v["folders"].as_array_mut().unwrap() {
            f.as_object_mut().unwrap().remove("parent_id");
            f["name"] = format!("{}!", f["name"].as_str().unwrap()).into();
            f["updated_at"] = future.into();
        }
        let old = shared.join(FOLDER).join("devices").join("ancien-pc.wps");
        fs::write(&old, encrypt(&ka, &serde_json::to_vec(&v).unwrap()).unwrap()).unwrap();
        sync_cycle(&a, &ka).unwrap();
        let c = a.db.lock().unwrap();
        let (title, pinned): (String, i64) = c.query_row("SELECT title,pinned FROM items", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(title, "Mon titre", "le titre doit survivre à une version ancienne");
        assert_eq!(pinned, 1, "les autres modifications sont bien reprises");
        let (name, parent): (String, Option<String>) =
            c.query_row("SELECT name,parent_id FROM folders WHERE id='c'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(name, "Enfant!");
        assert_eq!(parent.as_deref(), Some("p"), "le sous-dossier doit rester sous son parent");
    }

    #[test]
    fn titles_are_synced() {
        let shared = std::env::temp_dir().join(format!("winpaste-shared-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&shared).unwrap();
        let (a, ka) = device(&shared);
        let (b, kb) = device(&shared);
        add(&a, "text", "contenu", "h-t");
        a.db.lock().unwrap().execute("UPDATE items SET title='Mon titre'", []).unwrap();
        sync_cycle(&a, &ka).unwrap();
        sync_cycle(&b, &kb).unwrap();
        let t: String = b.db.lock().unwrap().query_row("SELECT title FROM items", [], |r| r.get(0)).unwrap();
        assert_eq!(t, "Mon titre");
        // Le titre est aussi trouvé par la recherche.
        let found = db::list_items(&b.db.lock().unwrap(), "titre", "history", 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Mon titre");
        assert!(db::list_items(&b.db.lock().unwrap(), "absent", "history", 10).unwrap().is_empty());
    }

    #[test]
    fn folder_tree_is_synced() {
        let shared = std::env::temp_dir().join(format!("winpaste-shared-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&shared).unwrap();
        let (a, ka) = device(&shared);
        let (b, kb) = device(&shared);
        {
            let c = a.db.lock().unwrap();
            c.execute("INSERT INTO folders(id,name,color,created_at,updated_at) VALUES('p','Parent','#112233',1,1)", []).unwrap();
            c.execute("INSERT INTO folders(id,name,color,created_at,updated_at,parent_id) VALUES('c','Enfant','',2,2,'p')", []).unwrap();
        }
        sync_cycle(&a, &ka).unwrap();
        sync_cycle(&b, &kb).unwrap();
        let ov = db::overview(&b.db.lock().unwrap()).unwrap();
        assert_eq!(ov.folders.len(), 2);
        assert_eq!(ov.folders[0].id, "p");
        assert_eq!(ov.folders[1].parent_id.as_deref(), Some("p"));
        assert_eq!(ov.folders[1].color, "#112233");
        assert!(ov.folders[1].inherits);

        // Le parent change de couleur : l'enfant qui hérite suit, sur les deux PC.
        std::thread::sleep(Duration::from_millis(5));
        a.db.lock().unwrap().execute("UPDATE folders SET color='#AABBCC', updated_at=?1 WHERE id='p'", params![db::now_ms()]).unwrap();
        sync_cycle(&a, &ka).unwrap();
        sync_cycle(&b, &kb).unwrap();
        let ov = db::overview(&b.db.lock().unwrap()).unwrap();
        assert_eq!(ov.folders[1].color, "#AABBCC");

        // Parent supprimé sur A : l'enfant disparaît aussi chez B (supprimé en même temps).
        std::thread::sleep(Duration::from_millis(5));
        a.db.lock().unwrap().execute("UPDATE folders SET deleted=1, updated_at=?1", params![db::now_ms()]).unwrap();
        sync_cycle(&a, &ka).unwrap();
        sync_cycle(&b, &kb).unwrap();
        assert!(db::overview(&b.db.lock().unwrap()).unwrap().folders.is_empty());
    }

    #[test]
    fn settings_follow_the_most_recent_change() {
        let shared = std::env::temp_dir().join(format!("winpaste-shared-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&shared).unwrap();
        let (a, ka) = device(&shared);
        let (b, kb) = device(&shared);
        let b_id = b.settings.lock().unwrap().device_id.clone();

        // A modifie sa configuration : B la reprend, sans toucher à ses réglages propres.
        {
            let mut s = a.settings.lock().unwrap();
            s.layout = "bottom".into();
            s.shortcut = "Alt+C".into();
            s.autostart = true;
            s.settings_updated_at = 1000;
        }
        sync_cycle(&a, &ka).unwrap();
        sync_cycle(&b, &kb).unwrap();
        {
            let s = b.settings.lock().unwrap();
            assert_eq!(s.layout, "bottom");
            assert_eq!(s.shortcut, "Alt+C");
            assert_eq!(s.settings_updated_at, 1000);
            assert!(!s.autostart, "le démarrage avec Windows reste propre à chaque PC");
            assert_eq!(s.device_id, b_id);
            assert!(s.sync_enabled);
        }
        assert!(b.sync.lock().unwrap().settings_changed.is_some());

        // Une modification plus ancienne ne l'emporte pas.
        {
            let mut s = a.settings.lock().unwrap();
            s.layout = "top".into();
            s.settings_updated_at = 500;
        }
        sync_cycle(&a, &ka).unwrap();
        sync_cycle(&b, &kb).unwrap();
        assert_eq!(b.settings.lock().unwrap().layout, "bottom");

        // B modifie ensuite : A suit.
        {
            let mut s = b.settings.lock().unwrap();
            s.appearance = "dark".into();
            s.settings_updated_at = 2000;
        }
        sync_cycle(&b, &kb).unwrap();
        sync_cycle(&a, &ka).unwrap();
        let s = a.settings.lock().unwrap();
        assert_eq!(s.appearance, "dark");
        assert_eq!(s.layout, "bottom");
    }

    #[test]
    fn wrong_passphrase_is_rejected() {
        let shared = std::env::temp_dir().join(format!("winpaste-shared-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&shared).unwrap();
        let dir = shared.to_string_lossy().into_owned();
        setup(&dir, "bonne-phrase-secrete").unwrap();
        assert!(setup(&dir, "mauvaise-phrase-x").is_err());
        assert!(setup(&dir, "bonne-phrase-secrete").is_ok());
    }

    #[test]
    fn data_on_disk_is_encrypted() {
        let shared = std::env::temp_dir().join(format!("winpaste-shared-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&shared).unwrap();
        let (a, ka) = device(&shared);
        add(&a, "text", "secret-tres-confidentiel", "h-s");
        sync_cycle(&a, &ka).unwrap();
        for e in fs::read_dir(shared.join(FOLDER).join("devices")).unwrap().flatten() {
            let raw = fs::read(e.path()).unwrap();
            assert!(!String::from_utf8_lossy(&raw).contains("secret-tres-confidentiel"));
        }
    }
}
