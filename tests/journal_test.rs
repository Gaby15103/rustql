use rustql::storage::Database;
use rustql::vm::StatementResult;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_TEST_ID: AtomicUsize = AtomicUsize::new(0);

fn test_paths(name: &str) -> (PathBuf, PathBuf) {
    let id = NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed);

    let database = std::env::temp_dir().join(format!(
        "rustql_{name}_{}_{}.db",
        std::process::id(),
        id
    ));

    let journal = PathBuf::from(format!("{}.journal", database.display()));

    let _ = std::fs::remove_file(&database);
    let _ = std::fs::remove_file(&journal);

    (database, journal)
}

fn row_count(database: &mut Database, sql: &str) -> usize {
    database
        .execute(sql)
        .unwrap()
        .into_iter()
        .find_map(|result| match result {
            StatementResult::Query(query) => Some(query.rows.len()),
            _ => None,
        })
        .unwrap_or(0)
}

#[test]
fn incomplete_journal_is_not_replayed() {
    let (database_path, journal_path) = test_paths("incomplete_journal");

    std::fs::write(&journal_path, b"incomplete journal").unwrap();

    {
        let mut db = Database::open(database_path.to_str().unwrap()).unwrap();

        db.execute("CREATE TABLE items (id INT PRIMARY KEY)")
            .unwrap();
        assert_eq!(row_count(&mut db, "SELECT id FROM items"), 0);

        db.close().unwrap();
    }

    let _ = std::fs::remove_file(database_path);
    let _ = std::fs::remove_file(journal_path);
}

#[test]
fn committed_transaction_survives_reopen() {
    let (database, journal) = test_paths("committed_transaction");

    {
        let mut db = Database::open(database.to_str().unwrap()).unwrap();

        db.execute(
            "CREATE TABLE items (id INT PRIMARY KEY, name TEXT)",
        )
            .unwrap();

        db.execute("BEGIN").unwrap();
        db.execute("INSERT INTO items VALUES (1, 'committed')").unwrap();
        db.execute("COMMIT").unwrap();
    }

    {
        let mut db = Database::open(database.to_str().unwrap()).unwrap();
        assert_eq!(
            row_count(&mut db, "SELECT id, name FROM items"),
            1
        );
    }

    let _ = std::fs::remove_file(database);
    let _ = std::fs::remove_file(journal);
}

#[test]
fn rollback_does_not_leave_rows() {
    let (database, journal) = test_paths("rollback");

    {
        let mut db = Database::open(database.to_str().unwrap()).unwrap();

        db.execute(
            "CREATE TABLE items (id INT PRIMARY KEY, name TEXT)",
        )
            .unwrap();

        db.execute("BEGIN").unwrap();
        db.execute("INSERT INTO items VALUES (1, 'temporary')").unwrap();
        db.execute("ROLLBACK").unwrap();
    }

    {
        let mut db = Database::open(database.to_str().unwrap()).unwrap();
        assert_eq!(
            row_count(&mut db, "SELECT id, name FROM items"),
            0
        );
    }

    let _ = std::fs::remove_file(database);
    let _ = std::fs::remove_file(journal);
}