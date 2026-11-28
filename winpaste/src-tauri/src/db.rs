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
}

#[derive(Serialize, Clone)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub color: String,
    pub count: i64,
}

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
        "SELECT i.id,i.kind,i.text,i.preview,i.meta,i.source,i.folder_id,i.pinned,i.created_at,i.hash,(i.html!='')
         FROM items i WHERE i.deleted=0",
    );
    let mut args: Vec<rusqlite::types::Value> = vec![];
    if scope == "pinned" {
        sql.push_str(" AND i.pinned=1");
    } else if let Some(fid) = scope.strip_prefix("folder:") {
        sql.push_str(" AND i.folder_id=?");
        args.push(fid.to_string().into());
    }
    let q = fts_query(query);
    if !q.is_empty() {
        sql.push_str(" AND i.rowid IN (SELECT rowid FROM items_fts WHERE items_fts MATCH ?)");
        args.push(q.into());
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
        "SELECT f.id,f.name,f.color,
                (SELECT COUNT(*) FROM items i WHERE i.folder_id=f.id AND i.deleted=0)
         FROM folders f WHERE f.deleted=0 ORDER BY f.created_at",
    )?;
    let folders = stmt
        .query_map([], |r| {
            Ok(Folder {
                id: r.get(0)?,
                name: r.get(1)?,
                color: r.get(2)?,
                count: r.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?;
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
    fn html_changes_the_hash() {
        assert_eq!(content_hash("a", ""), sha_hex(b"a"));
        assert_ne!(content_hash("a", "<b>a</b>"), content_hash("a", ""));
    }
}
