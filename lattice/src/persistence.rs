//! Native SQLite file adapter. Loading never executes Virel.
use crate::{grid::snapshot::SheetSnapshot, Document};
use rusqlite::{params, Connection, OpenFlags, Transaction, TransactionBehavior};
use std::{error::Error, io, path::Path};

const APPLICATION_ID: i32 = 0x4C415454; // LATT
const VERSION: i32 = 2;
const MAX_SHEET_BYTES: usize = 64 * 1024 * 1024;

pub type PersistenceResult<T> = Result<T, Box<dyn Error>>;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn header(db: &Connection) -> rusqlite::Result<(i32, i32)> {
    Ok((
        db.pragma_query_value(None, "application_id", |row| row.get(0))?,
        db.pragma_query_value(None, "user_version", |row| row.get(0))?,
    ))
}

fn ensure_format(db: &Transaction<'_>, create: bool) -> PersistenceResult<()> {
    match header(db)? {
        (APPLICATION_ID, VERSION) => Ok(()),
        (APPLICATION_ID, 1) if !create => Ok(()),
        (APPLICATION_ID, 1) => {
            db.execute_batch(
                "ALTER TABLE sheets ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
                CREATE TABLE document_meta (high_water INTEGER NOT NULL)",
            )?;
            db.pragma_update(None, "user_version", VERSION)?;
            Ok(())
        }
        (0, 0) if create => {
            let entries: i64 =
                db.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))?;
            if entries != 0 {
                return Err(invalid("refusing to overwrite an unrelated SQLite database").into());
            }
            db.execute_batch("CREATE TABLE sheets (id INTEGER PRIMARY KEY CHECK(id BETWEEN 1 AND 4294967295), name TEXT NOT NULL, snapshot BLOB NOT NULL, position INTEGER NOT NULL);
                CREATE TABLE document_meta (high_water INTEGER NOT NULL)")?;
            db.pragma_update(None, "application_id", APPLICATION_ID)?;
            db.pragma_update(None, "user_version", VERSION)?;
            Ok(())
        }
        (APPLICATION_ID, _) => Err(invalid("unsupported Lattice file version").into()),
        _ => Err(invalid("file is not a Lattice workbook").into()),
    }
}

pub fn save(path: impl AsRef<Path>, document: &Document) -> PersistenceResult<()> {
    let mut db = Connection::open(path)?;
    let transaction = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure_format(&transaction, true)?;
    transaction.execute("DELETE FROM sheets", [])?;
    transaction.execute("DELETE FROM document_meta", [])?;
    transaction.execute(
        "INSERT INTO document_meta VALUES (?1)",
        [document.high_water],
    )?;
    {
        let mut insert = transaction
            .prepare("INSERT INTO sheets (id, name, snapshot, position) VALUES (?1, ?2, ?3, ?4)")?;
        for (position, (id, sheet)) in document.sheets().enumerate() {
            let snapshot = serde_json::to_vec(&SheetSnapshot::capture(document.grid(), id)?)?;
            if snapshot.len() > MAX_SHEET_BYTES {
                return Err(invalid("sheet snapshot exceeds 64 MiB").into());
            }
            insert.execute(params![id, sheet.name(), snapshot, position])?;
        }
    }
    transaction.commit()?;
    Ok(())
}

pub fn load(path: impl AsRef<Path>) -> PersistenceResult<Document> {
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let transaction = db.transaction()?;
    ensure_format(&transaction, false)?;
    let mut document = Document::default();
    {
        let (_, version) = header(&transaction)?;
        let sql = if version == 1 {
            "SELECT id, name, length(snapshot), snapshot FROM sheets ORDER BY id"
        } else {
            document.high_water =
                transaction
                    .query_row("SELECT high_water FROM document_meta", [], |row| row.get(0))?;
            "SELECT id, name, length(snapshot), snapshot FROM sheets ORDER BY position, id"
        };
        let mut query = transaction.prepare(sql)?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let size: usize = row.get(2)?;
            if size > MAX_SHEET_BYTES {
                return Err(invalid("sheet snapshot exceeds 64 MiB").into());
            }
            let snapshot: SheetSnapshot = serde_json::from_slice(row.get_ref(3)?.as_blob()?)?;
            let id = row.get(0)?;
            document.insert_sheet(id, row.get(1)?)?;
            snapshot.restore_into(document.grid_mut(), id)?;
        }
    }
    SheetSnapshot::finish_restore(document.grid_mut())?;
    transaction.commit()?;
    Ok(document)
}
