use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn sha_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Serialize, Clone)]
pub struct Item {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub preview: String,
    pub meta: String,
    pub hash: String,
    pub source: String,
    pub folder_id: Option<String>,
    pub pinned: bool,
    pub created_at: i64,
    pub has_html: bool,
    /// Titre donné par l'utilisateur ; remplace l'aperçu quand il n'est pas vide.
    pub title: String,
}

#[derive(Serialize, Clone)]
pub struct Folder {
    pub id: String,
    pub name: String,
    /// Couleur effective (celle du dossier parent pour un sous-dossier qui n'a pas la sienne).
    pub color: String,
    pub count: i64,
    /// Dossier parent, pour un sous-dossier (un seul niveau).
    pub parent_id: Option<String>,
    /// Sous-dossier qui reprend la couleur de son parent.
    pub inherits: bool,
}

pub const DEFAULT_FOLDER_COLOR: &str = "#0F766E";

#[derive(Serialize)]
pub struct Overview {
    pub history: i64,
    pub pinned: i64,
    pub folders: Vec<Folder>,
}

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA foreign_keys=ON;
         CREATE TABLE IF NOT EXISTS items(
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            text TEXT NOT NULL DEFAULT '',
            preview TEXT NOT NULL DEFAULT '',
            meta TEXT NOT NULL DEFAULT '',
            hash TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT '',
            folder_id TEXT,
            pinned INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            deleted INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX IF NOT EXISTS idx_items_hash ON items(hash);
         CREATE INDEX IF NOT EXISTS idx_items_created ON items(created_at);
         CREATE TABLE IF NOT EXISTS folders(
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            color TEXT NOT NULL DEFAULT '#0F766E',
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            deleted INTEGER NOT NULL DEFAULT 0
         );
         CREATE VIRTUAL TABLE IF NOT EXISTS items_fts USING fts5(text, content='items', content_rowid='rowid');
         CREATE TRIGGER IF NOT EXISTS items_ai AFTER INSERT ON items BEGIN
            INSERT INTO items_fts(rowid, text) VALUES (new.rowid, new.text);
         END;
         CREATE TRIGGER IF NOT EXISTS items_ad AFTER DELETE ON items BEGIN
            INSERT INTO items_fts(items_fts, rowid, text) VALUES ('delete', old.rowid, old.text);
         END;
         CREATE TRIGGER IF NOT EXISTS items_au AFTER UPDATE OF text ON items BEGIN
            INSERT INTO items_fts(items_fts, rowid, text) VALUES ('delete', old.rowid, old.text);
            INSERT INTO items_fts(rowid, text) VALUES (new.rowid, new.text);
         END;",
    )?;
    let has_html: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('items') WHERE name='html'")?
        .exists([])?;
    if !has_html {
        conn.execute("ALTER TABLE items ADD COLUMN html TEXT NOT NULL DEFAULT ''", [])?;
    }
    let has_title: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('items') WHERE name='title'")?
        .exists([])?;
    if !has_title {
        conn.execute("ALTER TABLE items ADD COLUMN title TEXT NOT NULL DEFAULT ''", [])?;
    }
    let has_parent: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('folders') WHERE name='parent_id'")?
        .exists([])?;
    if !has_parent {
        conn.execute("ALTER TABLE folders ADD COLUMN parent_id TEXT", [])?;
    }
    Ok(conn)
}

pub struct NewItem<'a> {
    pub kind: &'a str,
    pub text: &'a str,
    pub preview: &'a str,
    pub meta: &'a str,
    pub hash: &'a str,
    pub source: &'a str,
    pub html: &'a str,
}

/// Insère un élément, ou le remonte en tête s'il existe déjà.
pub fn upsert_item(conn: &Connection, n: NewItem) -> rusqlite::Result<()> {
    let now = now_ms();
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM items WHERE hash=?1 AND deleted=0 LIMIT 1",
            params![n.hash],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        conn.execute(
            "UPDATE items SET created_at=?1, updated_at=?1 WHERE id=?2",
            params![now, id],
        )?;
    } else {
        conn.execute(
            "INSERT INTO items(id,kind,text,preview,meta,hash,source,created_at,updated_at,html)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?8,?9)",
            params![
                uuid::Uuid::new_v4().to_string(),
                n.kind,
                n.text,
                n.preview,
                n.meta,
                n.hash,
                n.source,
                now,
                n.html
            ],
        )?;
    }
    Ok(())
}

pub fn prune(conn: &Connection, keep: i64) -> rusqlite::Result<Vec<String>> {
    // Renvoie les hachages d'images supprimées pour effacer les fichiers.
    let mut stmt = conn.prepare(
        "SELECT id, kind, hash FROM items
         WHERE deleted=0 AND pinned=0 AND folder_id IS NULL
         ORDER BY created_at DESC LIMIT -1 OFFSET ?1",
    )?;
    let rows: Vec<(String, String, String)> = stmt
        .query_map(params![keep], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut images = vec![];
    let now = now_ms();
    for (id, kind, hash) in rows {
        // Suppression logique : la synchronisation doit pouvoir la propager.
        conn.execute("UPDATE items SET deleted=1, updated_at=?2 WHERE id=?1", params![id, now])?;
        if kind == "image" {
            images.push(hash);
        }
    }
    Ok(images)
}

/// Supprime (logiquement) l'historique plus vieux que `months` mois. Les éléments épinglés
/// ou rangés dans un dossier sont conservés. Renvoie les hachages d'images à effacer.
pub fn prune_older(conn: &Connection, months: u32) -> rusqlite::Result<Vec<String>> {
    if months == 0 {
        return Ok(vec![]);
    }
    let limit = now_ms() - months as i64 * 30 * 24 * 3600 * 1000;
    let mut stmt = conn.prepare(
        "SELECT id, kind, hash FROM items
         WHERE deleted=0 AND pinned=0 AND folder_id IS NULL AND created_at<?1",
    )?;
    let rows: Vec<(String, String, String)> = stmt
        .query_map(params![limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let now = now_ms();
    let mut images = vec![];
    for (id, kind, hash) in rows {
        conn.execute("UPDATE items SET deleted=1, updated_at=?2 WHERE id=?1", params![id, now])?;
        if kind == "image" {
            images.push(hash);
        }
    }
    Ok(images)
}

/// Sans synchronisation, les éléments supprimés depuis plus de 30 jours
/// n'ont plus besoin d'être gardés.
pub fn purge_deleted(conn: &Connection) -> rusqlite::Result<()> {
    let limit = now_ms() - 30 * 24 * 3600 * 1000;
    conn.execute("DELETE FROM items WHERE deleted=1 AND updated_at<?1", params![limit])?;
    Ok(())
}

fn fts_query(q: &str) -> String {
    q.split_whitespace()
        .map(|w| format!("\"{}\"*", w.replace('"', "")))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn list_items(
    conn: &Connection,
    query: &str,
    scope: &str,
    limit: i64,
) -> rusqlite::Result<Vec<Item>> {
    let mut sql = String::from(
        "SELECT i.id,i.kind,i.text,i.preview,i.meta,i.source,i.folder_id,i.pinned,i.created_at,i.hash,(i.html!=''),i.title
         FROM items i WHERE i.deleted=0",
    );
    let mut args: Vec<rusqlite::types::Value> = vec![];
    if scope == "pinned" {
        sql.push_str(" AND i.pinned=1");
    } else if let Some(fid) = scope.strip_prefix("folder:") {
        // Un dossier affiche aussi le contenu de ses sous-dossiers.
        sql.push_str(
            " AND (i.folder_id=? OR i.folder_id IN (SELECT id FROM folders WHERE parent_id=? AND deleted=0))",
        );
        args.push(fid.to_string().into());
        args.push(fid.to_string().into());
    }
    let q = fts_query(query);
    if !q.is_empty() {
        // La recherche porte sur le texte et sur le titre.
        sql.push_str(
            " AND (i.rowid IN (SELECT rowid FROM items_fts WHERE items_fts MATCH ?) OR i.title LIKE ? ESCAPE '\\')",
        );
        args.push(q.into());
        let like = query.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        args.push(format!("%{like}%").into());
    }
    sql.push_str(" ORDER BY i.pinned DESC, i.created_at DESC LIMIT ?");
    args.push(limit.into());

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
        Ok(Item {
            id: r.get(0)?,
            kind: r.get(1)?,
            text: r.get(2)?,
            preview: r.get(3)?,
            meta: r.get(4)?,
            source: r.get(5)?,
            folder_id: r.get(6)?,
            pinned: r.get::<_, i64>(7)? != 0,
            created_at: r.get(8)?,
            hash: r.get(9)?,
            has_html: r.get::<_, i64>(10)? != 0,
            title: r.get(11)?,
        })
    })?;
    rows.collect()
}

pub fn overview(conn: &Connection) -> rusqlite::Result<Overview> {
    let history = conn.query_row("SELECT COUNT(*) FROM items WHERE deleted=0", [], |r| r.get(0))?;
    let pinned = conn.query_row(
        "SELECT COUNT(*) FROM items WHERE deleted=0 AND pinned=1",
        [],
        |r| r.get(0),
    )?;
    let mut stmt = conn.prepare(
        "SELECT id,name,color,parent_id FROM folders WHERE deleted=0 ORDER BY created_at,id",
    )?;
    let raws: Vec<(String, String, String, Option<String>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut stmt = conn.prepare(
        "SELECT folder_id, COUNT(*) FROM items WHERE deleted=0 AND folder_id IS NOT NULL GROUP BY folder_id",
    )?;
    let counts: std::collections::HashMap<String, i64> = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<_, _>>()?;

    // Un seul niveau : un sous-dossier dont le parent a disparu (ou est lui-même un
    // sous-dossier, après une modification simultanée sur deux PC) redevient un dossier.
    let top_ids: std::collections::HashSet<&str> =
        raws.iter().filter(|f| f.3.is_none()).map(|f| f.0.as_str()).collect();
    let parent_of = |f: &(String, String, String, Option<String>)| -> Option<String> {
        f.3.clone().filter(|p| top_ids.contains(p.as_str()))
    };
    let own = |id: &str| counts.get(id).copied().unwrap_or(0);

    let mut folders = vec![];
    for top in raws.iter().filter(|f| parent_of(f).is_none()) {
        let color = if top.2.is_empty() { DEFAULT_FOLDER_COLOR.to_string() } else { top.2.clone() };
        let kids: Vec<_> = raws.iter().filter(|f| parent_of(f).as_deref() == Some(top.0.as_str())).collect();
        let total = own(&top.0) + kids.iter().map(|k| own(&k.0)).sum::<i64>();
        folders.push(Folder {
            id: top.0.clone(),
            name: top.1.clone(),
            color: color.clone(),
            count: total,
            parent_id: None,
            inherits: false,
        });
        for k in kids {
            folders.push(Folder {
                id: k.0.clone(),
                name: k.1.clone(),
                color: if k.2.is_empty() { color.clone() } else { k.2.clone() },
                count: own(&k.0),
                parent_id: Some(top.0.clone()),
                inherits: k.2.is_empty(),
            });
        }
    }
    Ok(Overview { history, pinned, folders })
}

/// (type, texte, empreinte, html)
pub fn get_item(
    conn: &Connection,
    id: &str,
) -> rusqlite::Result<Option<(String, String, String, String)>> {
    conn.query_row(
        "SELECT kind,text,hash,html FROM items WHERE id=?1 AND deleted=0",
        params![id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .optional()
}

/// Empreinte d'un contenu : le texte et sa version enrichie comptent tous les deux.
pub fn content_hash(text: &str, html: &str) -> String {
    if html.is_empty() {
        sha_hex(text.as_bytes())
    } else {
        sha_hex(format!("{text}\0{html}").as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_database_gets_html_column() {
        let path = std::env::temp_dir().join(format!("winpaste-mig-{}.db", uuid::Uuid::new_v4()));
        {
            // Base créée par une version précédente, sans colonne html.
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE items(id TEXT PRIMARY KEY, kind TEXT NOT NULL, text TEXT NOT NULL DEFAULT '',
                 preview TEXT NOT NULL DEFAULT '', meta TEXT NOT NULL DEFAULT '', hash TEXT NOT NULL,
                 source TEXT NOT NULL DEFAULT '', folder_id TEXT, pinned INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO items(id,kind,text,hash,created_at,updated_at) VALUES('1','text','ancien','h',1,1);",
            )
            .unwrap();
        }
        let conn = open(&path).unwrap();
        let items = list_items(&conn, "", "history", 10).unwrap();
        assert_eq!(items.len(), 1);
        assert!(!items[0].has_html);
        // Une seconde ouverture ne doit pas échouer (colonne déjà présente).
        drop(conn);
        assert!(open(&path).is_ok());
    }

    #[test]
    fn auto_clean_spares_pinned_and_foldered_items() {
        let path = std::env::temp_dir().join(format!("winpaste-clean-{}.db", uuid::Uuid::new_v4()));
        let conn = open(&path).unwrap();
        let old = now_ms() - 7 * 30 * 24 * 3600 * 1000;
        let ins = |id: &str, pinned: i64, folder: Option<&str>, t: i64| {
            conn.execute(
                "INSERT INTO items(id,kind,text,hash,created_at,updated_at,pinned,folder_id) VALUES(?1,'text',?1,?1,?2,?2,?3,?4)",
                params![id, t, pinned, folder],
            )
            .unwrap();
        };
        ins("old", 0, None, old);
        ins("pinned", 1, None, old);
        ins("foldered", 0, Some("f"), old);
        ins("recent", 0, None, now_ms());
        assert_eq!(prune_older(&conn, 0).unwrap().len(), 0);
        prune_older(&conn, 6).unwrap();
        let ids: Vec<String> = list_items(&conn, "", "history", 10).unwrap().into_iter().map(|i| i.id).collect();
        assert!(!ids.contains(&"old".to_string()));
        for keep in ["pinned", "foldered", "recent"] {
            assert!(ids.contains(&keep.to_string()), "{keep}");
        }
    }

    #[test]
    fn subfolders_one_level_with_inherited_color() {
        let path = std::env::temp_dir().join(format!("winpaste-sub-{}.db", uuid::Uuid::new_v4()));
        let conn = open(&path).unwrap();
        let ins = |id: &str, color: &str, parent: Option<&str>, t: i64| {
            conn.execute(
                "INSERT INTO folders(id,name,color,created_at,updated_at,parent_id) VALUES(?1,?1,?2,?3,?3,?4)",
                params![id, color, t, parent],
            )
            .unwrap();
        };
        ins("p", "#112233", None, 1);
        ins("a", "", Some("p"), 2);
        ins("b", "#445566", Some("p"), 3);
        ins("orphan", "", Some("gone"), 4); // parent introuvable
        ins("deep", "", Some("a"), 5); // petit-enfant : un seul niveau autorisé
        for (id, folder) in [("i1", "p"), ("i2", "a"), ("i3", "b")] {
            conn.execute(
                "INSERT INTO items(id,kind,hash,created_at,updated_at,folder_id) VALUES(?1,'text',?1,1,1,?2)",
                params![id, folder],
            )
            .unwrap();
        }
        let ov = overview(&conn).unwrap();
        let get = |id: &str| ov.folders.iter().find(|f| f.id == id).unwrap();
        assert_eq!(get("a").color, "#112233");
        assert!(get("a").inherits);
        assert_eq!(get("b").color, "#445566");
        assert!(!get("b").inherits);
        assert_eq!(get("p").count, 3, "le parent compte aussi ses sous-dossiers");
        assert_eq!(get("a").count, 1);
        assert_eq!(get("orphan").parent_id, None);
        assert_eq!(get("orphan").color, DEFAULT_FOLDER_COLOR);
        assert_eq!(get("deep").parent_id, None);
        // Ordre : chaque parent suivi de ses sous-dossiers.
        let order: Vec<&str> = ov.folders.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(&order[..3], ["p", "a", "b"]);
        // Ouvrir le parent affiche aussi le contenu de ses sous-dossiers.
        assert_eq!(list_items(&conn, "", "folder:p", 10).unwrap().len(), 3);
        assert_eq!(list_items(&conn, "", "folder:a", 10).unwrap().len(), 1);
    }

    #[test]
    fn html_changes_the_hash() {
        assert_eq!(content_hash("a", ""), sha_hex(b"a"));
        assert_ne!(content_hash("a", "<b>a</b>"), content_hash("a", ""));
    }
}
