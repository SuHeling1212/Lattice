//! Native SQLite workbook files with transactionally applied cell changes.
use crate::{
    grid::snapshot::{CellRecord, SheetSnapshot},
    Document,
};
use rusqlite::{params, Connection, OpenFlags, Transaction, TransactionBehavior};
use std::{
    collections::BTreeSet,
    error::Error,
    io,
    path::{Path, PathBuf},
};

const APPLICATION_ID: i32 = 0x4C415454;
const VERSION: i32 = 3;
const MAX_RECORD_BYTES: usize = 64 * 1024 * 1024;
pub type PersistenceResult<T> = Result<T, Box<dyn Error>>;

pub(crate) struct SavePoint {
    path: PathBuf,
    identity: Vec<u8>,
    revision: i64,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn version(db: &Connection, create: bool) -> PersistenceResult<i32> {
    let application: i32 = db.pragma_query_value(None, "application_id", |row| row.get(0))?;
    let version: i32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    match (application, version) {
        (APPLICATION_ID, 1..=VERSION) => Ok(version),
        (APPLICATION_ID, _) => Err(invalid("unsupported Lattice file version").into()),
        (0, 0) if create => {
            let entries: i64 =
                db.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
            if entries != 0 {
                return Err(invalid("refusing to overwrite an unrelated SQLite database").into());
            }
            Ok(0)
        }
        _ => Err(invalid("file is not a Lattice workbook").into()),
    }
}

fn create_schema(db: &Transaction<'_>, old: i32) -> PersistenceResult<()> {
    if old == 2 {
        db.execute("DROP TABLE document_meta", [])?;
    }
    if old != 0 {
        db.execute("DROP TABLE sheets", [])?;
    }
    db.execute_batch("
        CREATE TABLE document_meta (identity BLOB NOT NULL, revision INTEGER NOT NULL, high_water INTEGER NOT NULL);
        INSERT INTO document_meta VALUES (randomblob(16), 0, 0);
        CREATE TABLE sheets (
            id INTEGER PRIMARY KEY CHECK(id BETWEEN 1 AND 4294967295), name TEXT NOT NULL, position INTEGER NOT NULL
        );
        CREATE TABLE cells (
            sheet INTEGER NOT NULL REFERENCES sheets(id) ON DELETE CASCADE,
            x INTEGER NOT NULL CHECK(x BETWEEN 1 AND 4294967295),
            y INTEGER NOT NULL CHECK(y BETWEEN 1 AND 4294967295),
            snapshot BLOB NOT NULL, PRIMARY KEY(sheet,y,x)
        ) WITHOUT ROWID;")?;
    db.pragma_update(None, "application_id", APPLICATION_ID)?;
    db.pragma_update(None, "user_version", VERSION)?;
    Ok(())
}

pub fn save(path: impl AsRef<Path>, document: &Document) -> PersistenceResult<()> {
    let path = path.as_ref();
    SheetSnapshot::ensure_saveable(document.grid())?;
    let mut db = Connection::open(path)?;
    db.pragma_update(None, "foreign_keys", true)?;
    let canonical = path.canonicalize()?;
    let transaction = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let old = version(&transaction, true)?;
    if old != VERSION {
        create_schema(&transaction, old)?;
    }
    let (identity, revision): (Vec<u8>, i64) =
        transaction.query_row("SELECT identity,revision FROM document_meta", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let saved = document.saved.borrow();
    let incremental = match saved.as_ref().filter(|saved| saved.path == canonical) {
        Some(saved) if saved.identity == identity && saved.revision == revision => true,
        Some(_) => {
            return Err(invalid(
                "workbook file changed after it was opened; save to a different path",
            )
            .into())
        }
        None => false,
    };
    drop(saved);
    if !incremental {
        transaction.execute("DELETE FROM sheets", [])?;
    }
    let old_ids: BTreeSet<u32> = {
        let mut statement = transaction.prepare("SELECT id FROM sheets")?;
        let rows = statement.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let live: BTreeSet<_> = document.sheets().map(|(id, _)| id).collect();
    for id in old_ids.difference(&live) {
        transaction.execute("DELETE FROM sheets WHERE id=?1", [id])?;
    }
    {
        let mut metadata = transaction.prepare(
            "INSERT INTO sheets VALUES (?1,?2,?3) ON CONFLICT(id) DO UPDATE SET name=excluded.name,position=excluded.position
             WHERE name<>excluded.name OR position<>excluded.position")?;
        for (position, (id, sheet)) in document.sheets().enumerate() {
            metadata.execute(params![id, sheet.name(), position])?;
        }
    }
    let grid = document.grid();
    {
        let mut put = transaction.prepare(
            "INSERT INTO cells(sheet,x,y,snapshot) VALUES (?1,?2,?3,?4)
             ON CONFLICT(sheet,y,x) DO UPDATE SET snapshot=excluded.snapshot",
        )?;
        let mut delete =
            transaction.prepare("DELETE FROM cells WHERE sheet=?1 AND x=?2 AND y=?3")?;
        let mut apply = |cell: crate::Cell| -> PersistenceResult<()> {
            if !live.contains(&cell.sheet()) {
                return Ok(());
            }
            match CellRecord::capture(grid, cell)? {
                Some(record) => {
                    let bytes = serde_json::to_vec(&record)?;
                    if bytes.len() > MAX_RECORD_BYTES {
                        return Err(invalid("cell record exceeds 64 MiB").into());
                    }
                    put.execute(params![cell.sheet(), cell.x(), cell.y(), bytes])?;
                }
                None => {
                    delete.execute(params![cell.sheet(), cell.x(), cell.y()])?;
                }
            }
            Ok(())
        };
        if incremental {
            if let Some(dirty) = &grid.dirty {
                for &cell in dirty.borrow().iter() {
                    apply(cell)?;
                }
            }
        } else {
            for (cell, _) in grid.occupied_cells() {
                apply(cell)?;
            }
        }
    }
    let revision = revision
        .checked_add(1)
        .ok_or_else(|| invalid("workbook revision exhausted"))?;
    transaction.execute(
        "UPDATE document_meta SET revision=?1,high_water=?2",
        params![revision, document.high_water],
    )?;
    transaction.commit()?;
    document.saved.replace(Some(SavePoint {
        path: canonical,
        identity,
        revision,
    }));
    if let Some(dirty) = &grid.dirty {
        dirty.borrow_mut().clear();
    }
    Ok(())
}

pub fn load(path: impl AsRef<Path>) -> PersistenceResult<Document> {
    let path = path.as_ref();
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let transaction = db.transaction()?;
    let version = version(&transaction, false)?;
    let mut document = Document::default();
    if version == VERSION {
        let (identity, revision, high_water) = transaction.query_row(
            "SELECT identity,revision,high_water FROM document_meta",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        document.high_water = high_water;
        {
            let mut query =
                transaction.prepare("SELECT id,name FROM sheets ORDER BY position,id")?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                document.insert_sheet(row.get(0)?, row.get(1)?)?;
            }
        }
        {
            let mut query = transaction.prepare(
                "SELECT sheet,x,y,length(snapshot),snapshot FROM cells ORDER BY sheet,y,x",
            )?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                if row.get::<_, usize>(3)? > MAX_RECORD_BYTES {
                    return Err(invalid("cell record exceeds 64 MiB").into());
                }
                let record: CellRecord = serde_json::from_slice(row.get_ref(4)?.as_blob()?)?;
                if record.at != [row.get::<_, u32>(1)?, row.get::<_, u32>(2)?] {
                    return Err(invalid("cell coordinate disagrees with key").into());
                }
                record.restore(document.grid_mut(), row.get(0)?)?;
            }
        }
        document.saved.replace(Some(SavePoint {
            path: path.canonicalize()?,
            identity,
            revision,
        }));
    } else {
        let sql = if version == 1 {
            "SELECT id,name,length(snapshot),snapshot FROM sheets ORDER BY id"
        } else {
            document.high_water =
                transaction.query_row("SELECT high_water FROM document_meta", [], |r| r.get(0))?;
            "SELECT id,name,length(snapshot),snapshot FROM sheets ORDER BY position,id"
        };
        let mut query = transaction.prepare(sql)?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            if row.get::<_, usize>(2)? > MAX_RECORD_BYTES {
                return Err(invalid("legacy sheet exceeds 64 MiB").into());
            }
            let snapshot: SheetSnapshot = serde_json::from_slice(row.get_ref(3)?.as_blob()?)?;
            let id = row.get(0)?;
            document.insert_sheet(id, row.get(1)?)?;
            snapshot.restore_into(document.grid_mut(), id)?;
        }
    }
    SheetSnapshot::finish_restore(document.grid_mut())?;
    transaction.commit()?;
    if let Some(dirty) = &document.grid().dirty {
        dirty.borrow_mut().clear();
    }
    Ok(document)
}
