#![cfg(not(target_arch = "wasm32"))]

use lattice::{persistence, Document, ProgramMode, ProgramStatus, Value};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lattice-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("workbook.lattice")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn sqlite_restores_two_sheets_exact_values_and_dependency_state() {
    let fixture = Fixture::new();
    let mut document = Document::default();
    document.create_sheet("读数").unwrap();
    let notes = document.create_sheet("说明").unwrap();
    let grid = document.grid_mut();
    let [a, b, c, d, e, f] = [1, 2, 3, 4, 5, 6].map(|x| grid.cell(x, 1).unwrap());
    grid.set_many([(a, 10.into()), (b, 20.into())]).unwrap();
    grid.create_program(c, "return math.sum(grid.select({[1,1],[2,1]}).values())")
        .unwrap();
    grid.create_program(d, "return grid.cell(3,1).get() / 7")
        .unwrap();
    grid.create_program(
        e,
        "grid.cell(6,1).set(grid.cell(4,1).get())\nreturn grid.cell(6,1).fontSize()",
    )
    .unwrap();
    for cell in [c, d] {
        grid.set_program_mode(cell, ProgramMode::Reactive).unwrap();
    }
    let format = grid.dispatch_gui(br##"{"action":"set_colors","selected":[6,1],"origin":[6,1],"width":1,"height":1,"colors":{"background":"#ffee00","font_size":18}}"##);
    assert!(format["error"].is_null(), "{format}");
    assert_eq!(grid.run(e).unwrap(), 18.into());
    assert_eq!(grid.get(f).unwrap().to_string(), "30/7");
    let other = document.grid_mut();
    assert_eq!(other.get(a).unwrap(), 10.into());
    other
        .set(
            other.cell_on(notes, 1, 1).unwrap(),
            Value::Text("样本".into()),
        )
        .unwrap();

    persistence::save(fixture.file(), &document).unwrap();
    drop(document);
    let mut reopened = persistence::load(fixture.file()).unwrap();
    assert_eq!(reopened.sheet(notes).unwrap().name(), "说明");
    let note_cell = reopened.grid().cell_on(notes, 1, 1).unwrap();
    assert_eq!(
        reopened.grid().get(note_cell).unwrap(),
        Value::Text("样本".into())
    );
    let grid = reopened.grid_mut();
    let [a, b, c, d, e, f] = [1, 2, 3, 4, 5, 6].map(|x| grid.cell(x, 1).unwrap());
    assert!(grid.run_events().is_empty());
    assert_eq!(
        grid.program_dependencies(c).unwrap().collect::<Vec<_>>(),
        [a, b]
    );
    assert_eq!(grid.program_selection(c).unwrap().size(), 2);
    assert_eq!(grid.get(c).unwrap(), 30.into());
    assert_eq!(grid.get(d).unwrap().to_string(), "30/7");
    grid.set(a, 30.into()).unwrap();
    assert_eq!(grid.get(c).unwrap(), 50.into());
    assert_eq!(grid.get(d).unwrap().to_string(), "50/7");
    assert_eq!(
        grid.run_events()
            .iter()
            .map(|r| r.program)
            .collect::<Vec<_>>(),
        [c, d]
    );
    assert_eq!(grid.program_status(e).unwrap(), ProgramStatus::Pending);
    assert_eq!(grid.get(f).unwrap().to_string(), "30/7");
    assert_eq!(grid.run(e).unwrap(), 18.into());
    assert_eq!(grid.get(f).unwrap().to_string(), "50/7");
}

#[test]
fn failed_write_rolls_back_and_unknown_database_is_preserved() {
    let fixture = Fixture::new();
    let file = fixture.file();
    let mut document = Document::default();
    document.create_sheet("First").unwrap();
    let second = document.create_sheet("Second").unwrap();
    persistence::save(&file, &document).unwrap();
    let grid = document.grid_mut();
    grid.set(grid.cell(1, 1).unwrap(), 42.into()).unwrap();
    let grid = document.grid_mut();
    let p = grid.cell_on(second, 1, 1).unwrap();
    grid.create_program(p, "return grid.self()").unwrap();
    grid.run(p).unwrap();
    assert!(persistence::save(&file, &document)
        .unwrap_err()
        .to_string()
        .contains("grid handle"));
    let reopened = persistence::load(&file).unwrap();
    let grid = reopened.grid();
    assert_eq!(grid.get(grid.cell(1, 1).unwrap()).unwrap(), Value::Null);

    let unrelated = fixture.0.join("other.sqlite");
    let db = rusqlite::Connection::open(&unrelated).unwrap();
    db.execute_batch(
        "CREATE TABLE unrelated (data TEXT); INSERT INTO unrelated VALUES ('untouched')",
    )
    .unwrap();
    assert!(persistence::save(&unrelated, &Document::default()).is_err());
    assert_eq!(
        db.query_row("SELECT data FROM unrelated", [], |row| row
            .get::<_, String>(0))
            .unwrap(),
        "untouched"
    );
    let db = rusqlite::Connection::open(&file).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    assert!(persistence::load(&file)
        .err()
        .unwrap()
        .to_string()
        .contains("unsupported"));
    assert!(persistence::save(&file, &Document::default()).is_err());
}

#[test]
fn command_line_reopens_and_recalculates_in_separate_processes() {
    use std::process::Command;
    let fixture = Fixture::new();
    let workbook = fixture.file();
    let source = fixture.0.join("sum.virel");
    fs::write(
        &source,
        "return grid.cell(1,1).get() + grid.cell(2,1).get()",
    )
    .unwrap();
    let command = |action: &str, args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_lattice"))
            .args(["workbook", action, workbook.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    command("new", &[]);
    assert_eq!(command("sheet", &["Inputs"]).trim(), "1");
    assert_eq!(command("sheet", &["Notes"]).trim(), "2");
    command("set", &["1", "1", "1", "10"]);
    command("set", &["1", "2", "1", "20"]);
    command(
        "program",
        &["1", "3", "1", "auto", source.to_str().unwrap()],
    );
    assert_eq!(command("get", &["1", "3", "1"]).trim(), "30");
    command("set", &["1", "1", "1", "30"]);
    assert_eq!(command("get", &["1", "3", "1"]).trim(), "50");
    assert_eq!(command("get", &["2", "3", "1"]).trim(), "null");
}

#[test]
fn sqlite_recovers_an_interrupted_transaction_on_open() {
    let fixture = Fixture::new();
    let file = fixture.file();
    let mut document = Document::default();
    document.create_sheet("Committed").unwrap();
    let grid = document.grid_mut();
    let cell = grid.cell(1, 1).unwrap();
    grid.set(cell, 42.into()).unwrap();
    persistence::save(&file, &document).unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "interrupted_sqlite_writer_fixture"])
        .env("LATTICE_TEST_INTERRUPTED_DB", &file)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73));
    assert!(file.with_extension("lattice-journal").exists());
    let reopened = persistence::load(&file).unwrap();
    let grid = reopened.grid();
    assert_eq!(grid.get(grid.cell(1, 1).unwrap()).unwrap(), 42.into());
    assert!(!file.with_extension("lattice-journal").exists());
}

#[test]
fn interrupted_sqlite_writer_fixture() {
    let Some(file) = std::env::var_os("LATTICE_TEST_INTERRUPTED_DB") else {
        return;
    };
    let db = rusqlite::Connection::open(file).unwrap();
    db.execute_batch(
        "PRAGMA cache_size=1; BEGIN IMMEDIATE; UPDATE cells SET snapshot=zeroblob(1048576);",
    )
    .unwrap();
    // Skip destructors and leave the database in the middle of a write.
    std::process::exit(73);
}

#[test]
fn saving_a_pending_wave_preserves_the_prior_file() {
    use lattice::{CancellationToken, ScheduleState};

    let fixture = Fixture::new();
    let file = fixture.file();
    let mut document = Document::default();
    document.create_sheet("Inputs").unwrap();
    let grid = document.grid_mut();
    let input = grid.cell(1, 1).unwrap();
    let output = grid.cell(2, 1).unwrap();
    grid.set(input, 1.into()).unwrap();
    grid.create_program(output, "return grid.cell(1,1).get()")
        .unwrap();
    grid.set_program_mode(output, ProgramMode::Reactive)
        .unwrap();
    persistence::save(&file, &document).unwrap();

    let grid = document.grid_mut();
    grid.set_many_deferred([(input, 2.into())]).unwrap();
    assert!(persistence::save(&file, &document)
        .unwrap_err()
        .to_string()
        .contains("queued programs"));
    let old = persistence::load(&file).unwrap();
    let old = old.grid();
    assert_eq!(old.get(old.cell(2, 1).unwrap()).unwrap(), 1.into());

    let grid = document.grid_mut();
    assert_eq!(
        grid.drain_schedule(&CancellationToken::default()).state,
        ScheduleState::Drained
    );
    persistence::save(&file, &document).unwrap();
    let new = persistence::load(&file).unwrap();
    let new = new.grid();
    assert_eq!(new.get(new.cell(2, 1).unwrap()).unwrap(), 2.into());
}

#[test]
fn legacy_v1_migrates_and_incremental_saves_touch_only_changed_cells() {
    let fixture = Fixture::new();
    let file = fixture.file();
    let db = rusqlite::Connection::open(&file).unwrap();
    db.execute_batch(
        "PRAGMA application_id=1279349844; PRAGMA user_version=1;
        CREATE TABLE sheets(id INTEGER PRIMARY KEY, name TEXT, snapshot BLOB);",
    )
    .unwrap();
    let legacy = br#"{"cells":[{"at":[1,1],"style":null,"content":{"type":"value","data":{"type":"number","data":["7","1"]}}},{"at":[2,1],"style":null,"content":{"type":"value","data":{"type":"number","data":["8","1"]}}}]}"#;
    db.execute(
        "INSERT INTO sheets VALUES (4,'Old',?1)",
        [legacy.as_slice()],
    )
    .unwrap();
    let mut doc = persistence::load(&file).unwrap();
    let old = doc.grid().cell_on(4, 1, 1).unwrap();
    assert_eq!(doc.grid().get(old).unwrap(), 7.into());
    persistence::save(&file, &doc).unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        3
    );
    db.execute_batch("CREATE TABLE count_updates(n INTEGER);
        CREATE TRIGGER track AFTER UPDATE ON cells BEGIN INSERT INTO count_updates VALUES (new.x); END;").unwrap();
    let stale = persistence::load(&file).unwrap();
    doc.grid_mut().set(old, 12.into()).unwrap();
    persistence::save(&file, &doc).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM count_updates", [], |r| r
            .get::<_, u32>(0))
            .unwrap(),
        1
    );
    assert!(persistence::save(&file, &stale)
        .unwrap_err()
        .to_string()
        .contains("changed"));
    let reopened = persistence::load(&file).unwrap();
    assert_eq!(
        reopened
            .grid()
            .get(reopened.grid().cell_on(4, 1, 1).unwrap())
            .unwrap(),
        12.into()
    );
}
